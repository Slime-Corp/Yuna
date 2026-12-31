//! `linux-dmabuf-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the formats offered, and what clients say
//! of their buffers until they make them.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};

use rustc_hash::FxHashMap;
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use yuna_wayland::linux_dmabuf::{
    Feedback, FormatEvent, Image, MOST_PLANES, ParamsError, ParamsRequest, SAMPLING,
};
use yuna_wayland::{ClientId, ObjectHandle, ObjectId, ProtocolError};

use super::file_size;

/// The modifier of an image laid out row by row, DRM's `DRM_FORMAT_MOD_LINEAR`.
const LINEAR: u64 = 0;

/// The version from which a client is told modifiers.
const MODIFIERS_SINCE: u32 = 3;
/// The version from which a client asks its feedback, and is told no format as it binds.
const FEEDBACK_SINCE: u32 = 4;
/// The version from which planes of several modifiers are an error.
const ONE_MODIFIER_SINCE: u32 = 5;
/// The version from which a tranche says what its device is for, and none is the main one.
const SAMPLING_SINCE: u32 = 6;

/// The most planes that a client describes at once, of buffers that it did not make yet. Each keeps a
/// descriptor of Yuna's open: past it a buffer fails, and what was given of it is closed. A program
/// describes a buffer and makes it at once, so holds four at most; 256 is 64 such buffers.
const MAX_PLANES_DESCRIBED_PER_CLIENT: usize = 256;

/// A buffer as its client describes it: its planes lie in their files, and nothing else of it is
/// checked.
#[derive(Debug)]
pub(crate) struct Described {
    /// Its width and height, above 0.
    pub size: (i32, i32),
    /// Its format, an offered one.
    pub format: u32,
    pub modifier: u64,
    /// The bits of the protocol's `flags`, any.
    pub flags: u32,
    /// The device that is to read it, a `dev_t`; none if its client names none.
    pub device: Option<u64>,
    /// In order. None for a client that describes too many buffers at once
    /// ([`MAX_PLANES_DESCRIBED_PER_CLIENT`]): this one is refused.
    pub planes: Vec<Plane>,
}

/// A plane of a buffer.
#[derive(Debug)]
pub(crate) struct Plane {
    pub file: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// What a client said of a buffer it did not make yet.
#[derive(Debug)]
struct Params {
    client: ClientId,
    planes: [Option<Plane>; MOST_PLANES],
    /// The modifier of the first plane given.
    modifier: Option<u64>,
    device: Option<u64>,
    /// Whether it made its buffer, or was refused it.
    used: bool,
    /// Whether its client had described too many planes: its buffer is to fail, and no plane is kept.
    is_past_bound: bool,
}

/// What is offered, and every client's descriptions, by object. Bounded by the objects alive.
#[derive(Debug)]
pub(crate) struct LinuxDmabuf {
    /// Each format offered, by DRM's code, with its modifier.
    formats: Vec<(u32, u64)>,
    /// The same, as clients read them ([`Feedback::table`]), sealed: they all map this one.
    table: File,
    /// The device that reads the buffers, as a `dev_t`.
    device: u64,
    params: FxHashMap<ObjectId, Params>,
    /// How many planes `params` holds of each client that has some.
    planes: FxHashMap<ClientId, usize>,
}

impl LinuxDmabuf {
    /// One that offers `formats`, 65,535 at most, for `device`.
    pub(crate) fn new(formats: Vec<(u32, u64)>, device: u64) -> io::Result<LinuxDmabuf> {
        Ok(LinuxDmabuf {
            table: table_of(&formats)?,
            formats,
            device,
            params: FxHashMap::default(),
            planes: FxHashMap::default(),
        })
    }

    /// What a client that binds the global at `version` is told at once.
    pub(crate) fn told_at_bind(&self, version: u32) -> Vec<FormatEvent> {
        let formats = self.formats.iter();
        if version >= FEEDBACK_SINCE {
            Vec::new()
        } else if version >= MODIFIERS_SINCE {
            formats
                .map(|&(format, modifier)| FormatEvent::Modifier(format, modifier))
                .collect()
        } else {
            formats
                .filter(|&&(_, modifier)| modifier == LINEAR)
                .map(|&(format, _)| FormatEvent::Format(format))
                .collect()
        }
    }

    /// What an object of `version` is told of how buffers are best made, whatever the surface: one
    /// device reads them all, for as long as Yuna runs.
    pub(crate) fn feedback(&self, version: u32) -> Feedback<'_> {
        let says_sampling = version >= SAMPLING_SINCE;
        Feedback {
            names_main_device: !says_sampling,
            table: self.table.as_fd(),
            formats: u16::try_from(self.formats.len()).unwrap_or(u16::MAX),
            device: self.device,
            flags: if says_sampling { SAMPLING } else { 0 },
        }
    }

    /// A client begins to describe a buffer.
    pub(crate) fn params_created(&mut self, params: &ObjectHandle) {
        let described = Params {
            client: params.client().clone(),
            planes: Default::default(),
            modifier: None,
            device: None,
            used: false,
            is_past_bound: false,
        };
        self.params.insert(params.id().clone(), described);
    }

    /// Handles what a client says of its buffer. The error, if any, ends it.
    pub(crate) fn handle_params_request(
        &mut self,
        object: &ObjectHandle,
        request: ParamsRequest,
    ) -> Result<Option<Described>, ProtocolError> {
        match request {
            // Told by `params_destroyed`.
            ParamsRequest::Destroy => Ok(None),
            ParamsRequest::Add {
                file,
                index,
                offset,
                stride,
                modifier,
            } => {
                let plane = Plane {
                    file,
                    offset,
                    stride,
                };
                self.add(object, index, plane, modifier).map(|()| None)
            }
            ParamsRequest::SetSamplingDevice(device) => {
                let params = self.unused(object)?;
                let device = device.try_into().map(u64::from_ne_bytes).map_err(|_| {
                    let why = "a device's number has the size of a dev_t";
                    ParamsError::InvalidDeviceSize.on(object.id().clone(), why)
                })?;
                params.device = Some(device);
                Ok(None)
            }
            ParamsRequest::Create(image) => self.described(object, image).map(Some),
        }
    }

    fn add(
        &mut self,
        object: &ObjectHandle,
        index: u32,
        plane: Plane,
        modifier: u64,
    ) -> Result<(), ProtocolError> {
        let refuse = |error: ParamsError, why| Err(error.on(object.id().clone(), why));
        let held = self.planes.get(object.client()).copied().unwrap_or(0);
        let params = self.unused(object)?;
        let Some(place) = params.planes.get_mut(index as usize) else {
            return refuse(
                ParamsError::PlaneIndex,
                "a buffer has four planes at most, from 0",
            );
        };
        if place.is_some() {
            return refuse(ParamsError::PlaneSet, "the plane was given already");
        }
        let first = *params.modifier.get_or_insert(modifier);
        if modifier != first && object.version() >= ONE_MODIFIER_SINCE {
            let why = "the planes of a buffer have one modifier";
            return refuse(ParamsError::InvalidFormat, why);
        }
        if params.is_past_bound {
            return Ok(());
        }
        if held < MAX_PLANES_DESCRIBED_PER_CLIENT {
            *place = Some(plane);
            self.planes.insert(object.client().clone(), held + 1);
            return Ok(());
        }
        tracing::debug!("a client describes too many dmabufs at once: one will fail");
        params.is_past_bound = true;
        let given = std::mem::take(&mut params.planes);
        self.planes_let_go(object.client(), &given);
        Ok(())
    }

    /// `given`, planes of a buffer that `client` described, are held no more.
    fn planes_let_go(&mut self, client: &ClientId, given: &[Option<Plane>]) {
        let count = given.iter().flatten().count();
        if let Some(held) = self.planes.get_mut(client) {
            *held = held.saturating_sub(count);
            if *held == 0 {
                self.planes.remove(client);
            }
        }
    }

    /// The buffer that `object` describes, with `image` in it: once.
    pub(crate) fn described(
        &mut self,
        object: &ObjectHandle,
        image: Image,
    ) -> Result<Described, ProtocolError> {
        let refuse = |error: ParamsError, why| Err(error.on(object.id().clone(), why));
        let is_offered = self.formats.iter().any(|&(code, _)| code == image.format);
        let params = self.unused(object)?;
        params.used = true;
        let given = std::mem::take(&mut params.planes);
        let (modifier, device) = (params.modifier, params.device);
        let is_past_bound = params.is_past_bound;
        self.planes_let_go(object.client(), &given);
        if !is_offered {
            return refuse(ParamsError::InvalidFormat, "the format is not offered");
        }
        let (Ok(1..), Ok(rows @ 1..)) = (u32::try_from(image.width), u32::try_from(image.height))
        else {
            let why = "a buffer has a width and a height above 0";
            return refuse(ParamsError::InvalidDimensions, why);
        };
        if is_past_bound {
            return Ok(Described {
                size: (image.width, image.height),
                format: image.format,
                modifier: modifier.unwrap_or(LINEAR),
                flags: image.flags,
                device,
                planes: Vec::new(),
            });
        }
        let count = given.iter().flatten().count();
        let planes: Vec<Plane> = given.into_iter().map_while(|plane| plane).collect();
        let Some(modifier) = modifier.filter(|_| planes.len() == count) else {
            let why = "a buffer has a plane, and each one before its last";
            return refuse(ParamsError::Incomplete, why);
        };
        // The planes after the first may have fewer rows than the image.
        let is_within = |(index, plane): (usize, &Plane)| {
            plane.lies_in_its_file(if index == 0 { rows } else { 1 })
        };
        if !planes.iter().enumerate().all(is_within) {
            let why = "a plane ends past its file's end";
            return refuse(ParamsError::OutOfBounds, why);
        }
        Ok(Described {
            size: (image.width, image.height),
            format: image.format,
            modifier,
            flags: image.flags,
            device,
            planes,
        })
    }

    /// The description that `object` holds, unless it made its buffer already.
    fn unused(&mut self, object: &ObjectHandle) -> Result<&mut Params, ProtocolError> {
        let params = self.params.get_mut(object.id());
        params.filter(|params| !params.used).ok_or_else(|| {
            let why = "the object made its buffer already";
            ParamsError::AlreadyUsed.on(object.id().clone(), why)
        })
    }

    pub(crate) fn params_destroyed(&mut self, params: &ObjectId) {
        if let Some(described) = self.params.remove(params) {
            self.planes_let_go(&described.client, &described.planes);
        }
    }

    /// How many objects, and clients with planes, it keeps a record of.
    pub(crate) fn records(&self) -> usize {
        self.params.len() + self.planes.len()
    }
}

impl Plane {
    /// Whether its file holds `rows` of it, the padding after the last included, as the protocol counts.
    /// A file whose size is not known is left to the renderer, which refuses one that it cannot read.
    fn lies_in_its_file(&self, rows: u32) -> bool {
        // 32-bit numbers: a product and a sum hold in 64 bits.
        let end = u64::from(self.stride) * u64::from(rows) + u64::from(self.offset);
        file_size(self.file.as_fd()).is_none_or(|size| end <= size)
    }
}

/// The file that lists `formats` as clients read them, which none can change.
fn table_of(formats: &[(u32, u64)]) -> io::Result<File> {
    let entries = formats.iter().flat_map(|&(format, modifier)| {
        let mut entry = [0; 16];
        entry[..4].copy_from_slice(&format.to_ne_bytes());
        entry[8..].copy_from_slice(&modifier.to_ne_bytes());
        entry
    });
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    let mut file = File::from(memfd_create("yuna-dmabuf-formats", flags)?);
    file.write_all(&entries.collect::<Vec<u8>>())?;
    let seals = SealFlags::SEAL | SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE;
    fcntl_add_seals(&file, seals)?;
    Ok(file)
}

#[cfg(test)]
mod tests;
