//! The real side of [`Kernel`]: the calls, on the file of a display device.

#![expect(
    unsafe_code,
    reason = "the kernel's calls: each is given a structure, and some of them addresses that it reads or writes"
)]

use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use rustix::io::{Errno, Result};
use rustix::ioctl::{Ioctl, IoctlOutput, Opcode, ioctl};

use crate::kernel::{
    BlobId, BufferHandle, Commit, Connection, Connector, ConnectorId, CrtcId, Crtcs, EncoderId,
    Event, Framebuffer, FramebufferId, Kernel, Object, Plane, PlaneId, Property, PropertyId,
    Request, Resources, connector_name,
};
use crate::uapi::{
    Argument, Atomic, CardResources, CloseFramebuffer, CreateBlob, DRM_CAP_ADDFB2_MODIFIERS,
    DRM_CLIENT_CAP_ATOMIC, DRM_EVENT_FLIP_COMPLETE, DRM_MODE_ATOMIC_ALLOW_MODESET,
    DRM_MODE_ATOMIC_NONBLOCK, DRM_MODE_ATOMIC_TEST_ONLY, DRM_MODE_FB_MODIFIERS,
    DRM_MODE_PAGE_FLIP_EVENT, DRM_MODE_PROP_BITMASK, DRM_MODE_PROP_ENUM, DestroyBlob, EventHeader,
    EventVblank, FramebufferCommand, GemClose, GetBlob, GetCap, GetConnector, GetEncoder, GetPlane,
    GetProperty, ModeInfo, ObjectProperties, Plain, PlaneResources, PrimeHandle, PropertyEnum,
    SetClientCap, Version, text,
};

/// How many times an array is asked again because it grew meanwhile, and a call because a signal or the
/// driver cut it short. Each comes once in a while: a hundred in a row is a kernel that never answers.
const TRIES: usize = 100;

/// How many events are read at once. A card has a few CRTCs, each with one flip at a time.
const EVENTS_AT_ONCE: usize = 32;

/// A display device, by its file: `/dev/dri/card0`, opened by whoever holds the session.
///
/// The file does not wait when read: [`Card::on`] sees to it.
#[derive(Debug)]
pub struct Card {
    file: OwnedFd,
}

/// A call of `T`'s number, with `T`.
struct Call<'a, T>(&'a mut T);

// SAFETY: the number is the kernel's for `T`, which `references/kms` checks with its size; `as_ptr` gives the
// address of a whole one, which the kernel may write.
unsafe impl<T: Argument> Ioctl for Call<'_, T> {
    type Output = ();

    const IS_MUTATING: bool = true;

    fn opcode(&self) -> Opcode {
        T::OPCODE
    }

    fn as_ptr(&mut self) -> *mut std::ffi::c_void {
        std::ptr::from_mut(self.0).cast()
    }

    // SAFETY: nothing is read through the pointer: what the kernel wrote is in the structure.
    unsafe fn output_from_ptr(_: IoctlOutput, _: *mut std::ffi::c_void) -> Result<()> {
        Ok(())
    }
}

/// An address as the kernel's structures hold it.
fn address<T>(array: &mut [T]) -> u64 {
    array.as_mut_ptr().expose_provenance() as u64
}

/// As [`address`], of what the kernel only reads.
fn read_address<T>(array: &[T]) -> u64 {
    array.as_ptr().expose_provenance() as u64
}

/// An array's length, as the kernel's structures hold it.
fn count<T>(array: &[T]) -> Result<u32> {
    u32::try_from(array.len()).map_err(|_| Errno::TOOBIG)
}

/// An array as long as the kernel said.
fn room<T: Clone + Default>(count: u32) -> Vec<T> {
    vec![T::default(); count as usize]
}

/// The value that a name of a property with `flags` stands for, which the kernel gives as `told`: of a bitmask, it tells
/// the bit's place. None for a place past the last.
fn value_of(flags: u32, told: u64) -> Option<u64> {
    if flags & DRM_MODE_PROP_BITMASK == 0 {
        return Some(told);
    }
    1_u64.checked_shl(u32::try_from(told).ok()?)
}

/// Asks until the arrays that `ask` was given have the length that the kernel wants, which a monitor plugged
/// in meanwhile changes.
fn until_it_fits<T>(mut ask: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    for _ in 0..TRIES {
        if let Some(answer) = ask()? {
            return Ok(answer);
        }
    }
    Err(Errno::AGAIN)
}

impl Card {
    /// On `file`, a display device's.
    pub fn on(file: OwnedFd) -> Result<Card> {
        let flags = rustix::fs::fcntl_getfl(&file)?;
        rustix::fs::fcntl_setfl(&file, flags | rustix::fs::OFlags::NONBLOCK)?;
        Ok(Card { file })
    }

    /// Makes the call of `T`'s number.
    ///
    /// # Safety
    ///
    /// Each address in `argument` is null, or that of as many elements as `argument` counts beside it, alive
    /// through the call, and no one else's if the kernel writes there.
    unsafe fn call<T: Argument>(&self, argument: &mut T) -> Result<()> {
        for _ in 0..TRIES {
            // SAFETY: the number is that of `T`'s call; the caller answers for the addresses.
            match unsafe { ioctl(&self.file, Call(&mut *argument)) } {
                Err(Errno::INTR | Errno::AGAIN) => {}
                done => return done,
            }
        }
        Err(Errno::AGAIN)
    }

    /// Makes a call that holds no address.
    fn ask<T: Plain>(&self, mut argument: T) -> Result<T> {
        // SAFETY: `T` holds no address.
        unsafe { self.call(&mut argument) }?;
        Ok(argument)
    }
}

impl Kernel for Card {
    fn file(&self) -> Option<BorrowedFd<'_>> {
        Some(self.file.as_fd())
    }

    fn driver(&self) -> Result<String> {
        // Longer than any driver's: the kernel fills what there is room for.
        let mut name = [0_u8; 64];
        let mut asked = Version {
            name_len: name.len(),
            name: name.as_mut_ptr().expose_provenance(),
            ..Version::default()
        };
        // SAFETY: `name` has the room said; the two others are null, with a length of zero.
        unsafe { self.call(&mut asked) }?;
        Ok(text(&name[..asked.name_len.min(name.len())]))
    }

    fn ask_for_atomic(&self) -> Result<()> {
        let capability = DRM_CLIENT_CAP_ATOMIC;
        self.ask(SetClientCap {
            capability,
            value: 1,
        })?;
        Ok(())
    }

    fn takes_modifiers(&self) -> Result<bool> {
        let capability = DRM_CAP_ADDFB2_MODIFIERS;
        Ok(self
            .ask(GetCap {
                capability,
                value: 0,
            })?
            .value
            != 0)
    }

    fn resources(&self) -> Result<Resources> {
        let (mut crtcs, mut connectors) = (Vec::<u32>::new(), Vec::<u32>::new());
        until_it_fits(|| {
            let mut asked = CardResources {
                crtc_id_ptr: address(&mut crtcs),
                connector_id_ptr: address(&mut connectors),
                count_crtcs: count(&crtcs)?,
                count_connectors: count(&connectors)?,
                ..CardResources::default()
            };
            // SAFETY: each array is as long as said; the framebuffers' and the encoders' count zero.
            unsafe { self.call(&mut asked) }?;
            if asked.count_crtcs > count(&crtcs)? || asked.count_connectors > count(&connectors)? {
                crtcs = room(asked.count_crtcs);
                connectors = room(asked.count_connectors);
                return Ok(None);
            }
            crtcs.truncate(asked.count_crtcs as usize);
            connectors.truncate(asked.count_connectors as usize);
            Ok(Some(Resources {
                crtcs: crtcs.iter().copied().map(CrtcId).collect(),
                connectors: connectors.iter().copied().map(ConnectorId).collect(),
                largest: (asked.max_width, asked.max_height),
            }))
        })
    }

    fn connector(&self, id: ConnectorId, probe: bool) -> Result<Connector> {
        if probe {
            // No room for a mode is how the kernel is asked to look at the monitor again.
            let mut asked = GetConnector {
                connector_id: id.0,
                ..GetConnector::default()
            };
            // SAFETY: every array counts zero.
            unsafe { self.call(&mut asked) }?;
        }
        // Room for one mode at least, or the kernel would look at the monitor.
        let (mut modes, mut encoders) = (vec![ModeInfo::default()], Vec::<u32>::new());
        until_it_fits(|| {
            let mut asked = GetConnector {
                modes_ptr: address(&mut modes),
                encoders_ptr: address(&mut encoders),
                count_modes: count(&modes)?,
                count_encoders: count(&encoders)?,
                connector_id: id.0,
                ..GetConnector::default()
            };
            // SAFETY: each array is as long as said; the properties' count zero.
            unsafe { self.call(&mut asked) }?;
            if asked.count_modes > count(&modes)? || asked.count_encoders > count(&encoders)? {
                modes = room(asked.count_modes.max(1));
                encoders = room(asked.count_encoders);
                return Ok(None);
            }
            modes.truncate(asked.count_modes as usize);
            encoders.truncate(asked.count_encoders as usize);
            Ok(Some(Connector {
                name: connector_name(asked.connector_type, asked.connector_type_id),
                connection: match asked.connection {
                    1 => Connection::Connected,
                    2 => Connection::Disconnected,
                    _ => Connection::Unknown,
                },
                modes: std::mem::take(&mut modes),
                millimetres: (asked.mm_width, asked.mm_height),
                encoders: encoders.iter().copied().map(EncoderId).collect(),
            }))
        })
    }

    fn encoder(&self, id: EncoderId) -> Result<Crtcs> {
        let asked = self.ask(GetEncoder {
            encoder_id: id.0,
            ..GetEncoder::default()
        })?;
        Ok(Crtcs(asked.possible_crtcs))
    }

    fn planes(&self) -> Result<Vec<PlaneId>> {
        let mut planes = Vec::<u32>::new();
        until_it_fits(|| {
            let mut asked = PlaneResources {
                plane_id_ptr: address(&mut planes),
                count_planes: count(&planes)?,
            };
            // SAFETY: the array is as long as said.
            unsafe { self.call(&mut asked) }?;
            if asked.count_planes > count(&planes)? {
                planes = room(asked.count_planes);
                return Ok(None);
            }
            planes.truncate(asked.count_planes as usize);
            Ok(Some(planes.iter().copied().map(PlaneId).collect()))
        })
    }

    fn plane(&self, id: PlaneId) -> Result<Plane> {
        let mut formats = Vec::<u32>::new();
        until_it_fits(|| {
            let mut asked = GetPlane {
                plane_id: id.0,
                count_format_types: count(&formats)?,
                format_type_ptr: address(&mut formats),
                ..GetPlane::default()
            };
            // SAFETY: the array is as long as said.
            unsafe { self.call(&mut asked) }?;
            if asked.count_format_types > count(&formats)? {
                formats = room(asked.count_format_types);
                return Ok(None);
            }
            formats.truncate(asked.count_format_types as usize);
            Ok(Some(Plane {
                crtcs: Crtcs(asked.possible_crtcs),
                formats: std::mem::take(&mut formats),
            }))
        })
    }

    fn properties(&self, object: Object) -> Result<Vec<(PropertyId, u64)>> {
        let (mut ids, mut values) = (Vec::<u32>::new(), Vec::<u64>::new());
        until_it_fits(|| {
            let mut asked = ObjectProperties {
                props_ptr: address(&mut ids),
                prop_values_ptr: address(&mut values),
                count_props: count(&ids)?,
                obj_id: object.id(),
                obj_type: object.kind(),
            };
            // SAFETY: both arrays are as long as said, `ids` and `values` being made together below.
            unsafe { self.call(&mut asked) }?;
            if asked.count_props > count(&ids)? {
                ids = room(asked.count_props);
                values = room(asked.count_props);
                return Ok(None);
            }
            let told = ids
                .iter()
                .copied()
                .map(PropertyId)
                .zip(values.iter().copied());
            Ok(Some(told.take(asked.count_props as usize).collect()))
        })
    }

    fn property(&self, id: PropertyId) -> Result<Property> {
        let (mut values, mut names) = (Vec::<u64>::new(), Vec::<PropertyEnum>::new());
        until_it_fits(|| {
            let mut asked = GetProperty {
                values_ptr: address(&mut values),
                enum_blob_ptr: address(&mut names),
                prop_id: id.0,
                count_values: count(&values)?,
                count_enum_blobs: count(&names)?,
                ..GetProperty::default()
            };
            // SAFETY: each array is as long as said, and holds what the kernel writes there.
            unsafe { self.call(&mut asked) }?;
            // The kernel leaves this count as it was given for a property without names.
            let named = asked.flags & (DRM_MODE_PROP_ENUM | DRM_MODE_PROP_BITMASK) != 0;
            let names_told = if named { asked.count_enum_blobs } else { 0 };
            if asked.count_values > count(&values)? || names_told > count(&names)? {
                values = room(asked.count_values);
                names = room(names_told);
                return Ok(None);
            }
            values.truncate(asked.count_values as usize);
            names.truncate(names_told as usize);
            Ok(Some(Property {
                name: text(&asked.name),
                flags: asked.flags,
                values: std::mem::take(&mut values),
                names: names
                    .iter()
                    .filter_map(|named| {
                        Some((text(&named.name), value_of(asked.flags, named.value)?))
                    })
                    .collect(),
            }))
        })
    }

    fn blob(&self, id: BlobId) -> Result<Vec<u8>> {
        let mut bytes = Vec::<u8>::new();
        until_it_fits(|| {
            let mut asked = GetBlob {
                blob_id: id.0,
                length: count(&bytes)?,
                data: address(&mut bytes),
            };
            // SAFETY: the array is as long as said.
            unsafe { self.call(&mut asked) }?;
            // The kernel writes only into an array of the blob's own length.
            if asked.length != count(&bytes)? {
                bytes = room(asked.length);
                return Ok(None);
            }
            Ok(Some(std::mem::take(&mut bytes)))
        })
    }

    fn create_blob(&self, bytes: &[u8]) -> Result<BlobId> {
        let mut asked = CreateBlob {
            data: read_address(bytes),
            length: count(bytes)?,
            blob_id: 0,
        };
        // SAFETY: the array is as long as said, and the kernel only reads it.
        unsafe { self.call(&mut asked) }?;
        Ok(BlobId(asked.blob_id))
    }

    fn destroy_blob(&self, id: BlobId) -> Result<()> {
        self.ask(DestroyBlob { blob_id: id.0 })?;
        Ok(())
    }

    fn import(&self, descriptor: BorrowedFd<'_>) -> Result<BufferHandle> {
        let fd = descriptor.as_raw_fd();
        let asked = self.ask(PrimeHandle {
            fd,
            ..PrimeHandle::default()
        })?;
        Ok(BufferHandle(asked.handle))
    }

    fn close_buffer(&self, buffer: BufferHandle) -> Result<()> {
        self.ask(GemClose {
            handle: buffer.0,
            pad: 0,
        })?;
        Ok(())
    }

    fn add_framebuffer(&self, framebuffer: &Framebuffer) -> Result<FramebufferId> {
        let mut asked = FramebufferCommand {
            width: framebuffer.size.0,
            height: framebuffer.size.1,
            pixel_format: framebuffer.format,
            ..FramebufferCommand::default()
        };
        if framebuffer.modifier.is_some() {
            asked.flags = DRM_MODE_FB_MODIFIERS;
        }
        if framebuffer.layouts.len() > asked.handles.len() {
            return Err(Errno::INVAL);
        }
        for (at, layout) in framebuffer.layouts.iter().enumerate() {
            asked.handles[at] = layout.buffer.0;
            asked.pitches[at] = layout.pitch;
            asked.offsets[at] = layout.offset;
            asked.modifier[at] = framebuffer.modifier.unwrap_or(0);
        }
        Ok(FramebufferId(self.ask(asked)?.fb_id))
    }

    fn close_framebuffer(&self, id: FramebufferId) -> Result<()> {
        self.ask(CloseFramebuffer {
            fb_id: id.0,
            pad: 0,
        })?;
        Ok(())
    }

    fn commit(&self, request: &Request, commit: Commit) -> Result<()> {
        let settings = request.settings();
        let (mut objects, mut counts) = (Vec::<u32>::new(), Vec::<u32>::new());
        for of_one in settings.chunk_by(|one, next| one.0 == next.0) {
            objects.push(of_one[0].0);
            counts.push(count(of_one)?);
        }
        let properties: Vec<u32> = settings.iter().map(|(_, property, _)| property.0).collect();
        let values: Vec<u64> = settings.iter().map(|(_, _, value)| *value).collect();
        let (flags, user_data) = match commit {
            Commit::Test => (DRM_MODE_ATOMIC_TEST_ONLY | DRM_MODE_ATOMIC_ALLOW_MODESET, 0),
            Commit::Show { token, may_go_dark } => {
                let dark = if may_go_dark {
                    DRM_MODE_ATOMIC_ALLOW_MODESET
                } else {
                    0
                };
                (
                    DRM_MODE_ATOMIC_NONBLOCK | DRM_MODE_PAGE_FLIP_EVENT | dark,
                    token,
                )
            }
        };
        let mut asked = Atomic {
            flags,
            count_objs: count(&objects)?,
            objs_ptr: read_address(&objects),
            count_props_ptr: read_address(&counts),
            props_ptr: read_address(&properties),
            prop_values_ptr: read_address(&values),
            reserved: 0,
            user_data,
        };
        // SAFETY: `objects` and `counts` are as long as said, and the two others as the sum of `counts`; the
        // kernel only reads them.
        unsafe { self.call(&mut asked) }
    }

    fn events(&self) -> Result<Vec<Event>> {
        let mut bytes = [0; EVENTS_AT_ONCE * size_of::<EventVblank>()];
        let mut events = Vec::new();
        loop {
            match rustix::io::read(&self.file, &mut bytes) {
                Ok(0) | Err(Errno::AGAIN) => return Ok(events),
                Ok(read) => read_events(&bytes[..read], &mut events),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// Adds to `events` those of `bytes`, whole ones as the kernel writes them. An event of another kind is passed
/// over; what is cut short ends it.
fn read_events(mut bytes: &[u8], events: &mut Vec<Event>) {
    let long = |event: &[u8], offset: usize| {
        let field = event.get(offset..)?.first_chunk()?;
        Some(u32::from_ne_bytes(*field))
    };
    while let Some(length) = long(bytes, std::mem::offset_of!(EventHeader, length)) {
        let length = length as usize;
        if length < size_of::<EventHeader>() || length > bytes.len() {
            return;
        }
        let (event, rest) = bytes.split_at(length);
        bytes = rest;
        if long(event, std::mem::offset_of!(EventHeader, r#type)) != Some(DRM_EVENT_FLIP_COMPLETE) {
            continue;
        }
        let read = || {
            let token = event.get(std::mem::offset_of!(EventVblank, user_data)..)?;
            let seconds = long(event, std::mem::offset_of!(EventVblank, tv_sec))?;
            let micros = long(event, std::mem::offset_of!(EventVblank, tv_usec))?;
            Some(Event::Flipped {
                crtc: CrtcId(long(event, std::mem::offset_of!(EventVblank, crtc_id))?),
                token: u64::from_ne_bytes(*token.first_chunk()?),
                refresh: long(event, std::mem::offset_of!(EventVblank, sequence))?,
                at: Duration::from_secs(seconds.into()) + Duration::from_micros(micros.into()),
            })
        };
        events.extend(read());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u32, token: u64, crtc: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(kind.to_ne_bytes());
        bytes.extend((size_of::<EventVblank>() as u32).to_ne_bytes());
        bytes.extend(token.to_ne_bytes());
        for field in [12, 345_678, 99, crtc] {
            bytes.extend(u32::to_ne_bytes(field));
        }
        bytes
    }

    fn read(bytes: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        read_events(bytes, &mut events);
        events
    }

    #[test]
    fn flips_are_read_in_order_and_other_events_passed_over() {
        let flipped = |token, crtc| Event::Flipped {
            crtc: CrtcId(crtc),
            token,
            refresh: 99,
            at: Duration::from_micros(12_345_678),
        };
        let mut bytes = event(DRM_EVENT_FLIP_COMPLETE, 5, 41);
        // A driver's own event, of a length of its own.
        bytes.extend(0x8000_0000_u32.to_ne_bytes());
        bytes.extend(12_u32.to_ne_bytes());
        bytes.extend([7; 4]);
        bytes.extend(event(DRM_EVENT_FLIP_COMPLETE, u64::MAX, 42));
        assert_eq!(read(&bytes), [flipped(5, 41), flipped(u64::MAX, 42)]);
    }

    /// `rotate-0` is the bit 0, so the value 1; a range's or a list's value is itself.
    #[test]
    fn a_bit_is_told_by_its_place() {
        assert_eq!(value_of(DRM_MODE_PROP_BITMASK, 0), Some(1));
        assert_eq!(value_of(DRM_MODE_PROP_BITMASK, 63), Some(1 << 63));
        assert_eq!(value_of(DRM_MODE_PROP_BITMASK, 64), None);
        assert_eq!(value_of(DRM_MODE_PROP_ENUM, 2), Some(2));
    }

    /// None of these comes from a sound kernel: each ends the reading, without a panic nor an endless loop.
    #[test]
    fn events_cut_short_or_of_a_wrong_length_end_the_reading() {
        let whole = event(DRM_EVENT_FLIP_COMPLETE, 5, 41);
        for end in 0..whole.len() {
            assert_eq!(read(&whole[..end]), [], "{end} bytes");
        }
        for length in [0_u32, 7, 33, u32::MAX] {
            let mut wrong = whole.clone();
            wrong[4..8].copy_from_slice(&length.to_ne_bytes());
            assert_eq!(read(&wrong), [], "a length of {length}");
        }
        // Long enough for its header, too short for a flip.
        let mut short = whole[..8].to_vec();
        short[4..8].copy_from_slice(&8_u32.to_ne_bytes());
        assert_eq!(read(&short), []);
    }

    /// A file that is no display's: the kernel's own refusal comes back.
    #[test]
    fn a_file_that_is_no_display_is_refused() {
        let file = std::fs::File::open("/dev/null").expect("it is there");
        let card = Card::on(file.into()).expect("its flags are set");
        assert_eq!(card.driver(), Err(Errno::NOTTY));
        assert_eq!(card.ask_for_atomic(), Err(Errno::NOTTY));
        assert_eq!(card.resources(), Err(Errno::NOTTY));
    }
}
