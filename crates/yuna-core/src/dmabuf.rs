//! `linux-dmabuf`: clients' buffers in GPU memory, imported where the renderer can import them.
//! On the processor, Yuna draws with lavapipe, Mesa's Vulkan over its rasteriser llvmpipe, which maps
//! each plane's file. Clients that draw there too, with Mesa's EGL or Vulkan, fall back on `wl_shm`
//! when the compositor names no GPU: they never send a dmabuf.
//!
//! The global offers the formats the renderer imports (`Renderer::dmabuf_formats`), each a
//! fourcc code and a modifier, at version 6, whose feedback is one tranche of the formats, for one
//! device ([`protocol`]). With `--gpu`, that device is the
//! render node. On the software device, llvmpipe, it is no device, `dev_t` 0: llvmpipe reads a
//! buffer with the processor, through a mapping of its file, and no GPU's video memory is its
//! own ([ADR-0123](../../../docs/adr/0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md)).
//! A client on a GPU then finds another device than its own, and shares buffers outside its
//! video memory: Mesa's Vulkan copies each frame into a linear buffer there, which llvmpipe maps.
//! That holds for clients that compare the device's number with their GPU's, as Mesa does, which
//! the protocol tells clients not to rely on; any other may still share a buffer the processor
//! cannot map, which Yuna refuses. Without feedback, Mesa's Vulkan takes the compositor to be on
//! its own GPU, and shares buffers in video memory the processor cannot map. On llvmpipe, only
//! formats of one plane whose pixels Yuna knows the size of are offered; on any device, at most
//! [`MAX_OFFERED_FORMATS`], so that the tranche's event fits 4,096 bytes. A renderer that imports
//! no format gets no global, and Mesa's clients use `wl_shm`.
//!
//! Each buffer a client creates is imported at once, so that the client learns whether it can be
//! used. One that cannot is refused and its client lives, however it asked
//! ([the rules](../../../docs/rules/clients-dmabufs.md)): with `create_immed`, whose client has a
//! `wl_buffer` already, that buffer names no memory and is never drawn ([`shows_nothing`]). A plane
//! must lie in a file that can never shrink, a real
//! dma-buf or a file sealed against shrinking: any other fails, since a file shrunk under the
//! renderer would kill Yuna at drawing. On llvmpipe, a buffer must also lie in its file row by
//! row, and each plane's file map as llvmpipe maps it, checked before the import and the mapping
//! again after it. A buffer that fails later, at drawing, is left out of that frame, which is logged.
//!
//! The renderer lets a buffer go once its client has its answer, and imports it again while a surface
//! shows it (`scene/read.rs`,
//! [ADR-0210](../../../docs/adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md)).

#![expect(
    unsafe_code,
    reason = "a client's dmabuf mapped and unmapped at once, to check that it maps"
)]

mod protocol;

use std::fs::File;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::ptr;
use std::sync::Arc;

use drm_fourcc::{DrmFormat, DrmFourcc, DrmModifier};
use rustix::fs::{FsWord, SealFlags, SeekFrom, fcntl_get_seals, fstatfs, seek};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use smithay::backend::allocator::Buffer;
use smithay::backend::allocator::dmabuf::{Dmabuf, DmabufFlags};
use smithay::backend::allocator::format::get_bpp;
use smithay::wayland::dmabuf::get_dmabuf;
use wayland_server::DisplayHandle;
use wayland_server::Resource;
use wayland_server::protocol::wl_buffer::WlBuffer;
use yuna_render::{DmabufPlane, DmabufTarget, RenderError, Renderer};
use yuna_types::DeviceId;
use yuna_wayland::linux_dmabuf::{DmabufRequest, Image, LinuxDmabufDispatch, ParamsRequest};
use yuna_wayland::{Display, ObjectHandle, ObjectId};

use crate::dmabuf::protocol::{Described, LinuxDmabuf};
use crate::drawing::Drawing;
use crate::drawing::fences::is_unused;
use crate::state::State;

/// What the `linux-dmabuf` global offers, and how the renderer reads the buffers it takes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Offer {
    /// How many formats clients are offered; 0 when there is no global.
    pub formats: usize,
    /// The device every buffer made through the global is for: the renderer's.
    pub device: DeviceId,
    /// Whether the renderer reads each plane through a mapping of its file, as llvmpipe does: a
    /// buffer is then offered and taken only in a format of one plane whose pixels Yuna knows the
    /// size of, with rows that lie in its file, and a plane only if its file maps as llvmpipe maps
    /// it.
    pub planes_mapped: bool,
    /// Whether the renderer copies an output's frames into clients' dmabufs (`wlr_screencopy.rs`).
    pub copied_into: bool,
}

/// `linux-dmabuf`: what is offered, and what clients make through it.
#[derive(Debug)]
pub(crate) struct Dmabufs {
    pub offer: Offer,
    /// None when no global is offered.
    global: Option<OfferedGlobal>,
}

#[derive(Debug)]
struct OfferedGlobal {
    protocol: LinuxDmabuf,
    /// The file of the buffers refused, `/dev/null`: there is nothing in it to map or read.
    nothing: Arc<OwnedFd>,
}

impl Dmabufs {
    /// How many buffers being described it keeps a record of.
    pub(crate) fn records(&self) -> usize {
        let global = self.global.as_ref();
        global.map_or(0, |global| global.protocol.records())
    }
}

/// The `dev_t` that names no device: Linux gives none the number 0, and DRM's nodes have major
/// 226. A client looking for a render node by it finds none, and one comparing it with its own
/// GPU finds another device.
const NO_DEVICE: u64 = 0;

/// The most formats, each a fourcc code and a modifier, the global offers: the feedback's tranche
/// lists them in one `tranche_formats` event, 2 bytes an index after an 8-byte header and the
/// array's 4-byte length, and a client of wayland-rs reads no event past 4,096 bytes, whatever
/// the server's buffer (ADR-0136). A GPU imports a few hundred; lavapipe ten.
const MAX_OFFERED_FORMATS: usize = (4_096 - 8 - 4) / 2;
const _: () = assert!(8 + 4 + 2 * MAX_OFFERED_FORMATS <= 4_096);

/// The `dev_t` by which the feedback names `device`: none for the processor, which reads buffers
/// through a mapping, on no device of the client's.
fn device_number(device: DeviceId) -> u64 {
    match device {
        DeviceId::Processor => NO_DEVICE,
        DeviceId::Gpu { major, minor } => rustix::fs::makedev(major, minor),
    }
}

/// The device that a client names by `number`, a `dev_t`: [`device_number`] turned back.
fn named_device(number: u64) -> DeviceId {
    match number {
        NO_DEVICE => DeviceId::Processor,
        _ => DeviceId::Gpu {
            major: rustix::fs::major(number),
            minor: rustix::fs::minor(number),
        },
    }
}

/// `dmabuf`, for `device`, as the renderer takes it.
pub(crate) fn described(dmabuf: &Dmabuf, device: DeviceId) -> yuna_render::Dmabuf<'_> {
    // Smithay takes sizes above 0 alone.
    let side = |value: i32| u32::try_from(value).unwrap_or(0);
    let size = dmabuf.size();
    yuna_render::Dmabuf {
        device,
        size: (side(size.w), side(size.h)),
        format: dmabuf.format(),
        planes: dmabuf
            .handles()
            .zip(dmabuf.offsets().zip(dmabuf.strides()))
            .map(|(file, (offset, stride))| DmabufPlane {
                file,
                offset,
                stride,
            })
            .collect(),
    }
}

/// Has the renderer import `dmabuf`, new and for `device`, and let it go, or says why it cannot. A GPU
/// that is lost says nothing of the buffer, which is taken: each frame that shows it imports it
/// again, on the GPU opened since, or draws without it.
fn try_import(drawing: &mut Drawing, dmabuf: &Dmabuf, device: DeviceId) -> Result<(), String> {
    // A flag asks for an image turned upside down or interlaced, which it does not draw.
    if !dmabuf.flags().is_empty() {
        return Err("the renderer draws no turned nor interlaced dmabuf".to_owned());
    }
    match drawing.check_dmabuf(&described(dmabuf, device)) {
        Ok(()) | Err(RenderError::DeviceLost) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// A client's buffer that is a dmabuf.
#[derive(Debug)]
pub(crate) struct ClientDmabuf {
    pub buffer: WlBuffer,
    pub dmabuf: Dmabuf,
}

impl ClientDmabuf {
    /// It, imported for one frame to be copied into, or why it cannot be.
    pub(crate) fn copy_target(
        &self,
        renderer: &Renderer,
        offer: Offer,
    ) -> Result<DmabufTarget, String> {
        if !self.buffer.is_alive() {
            return Err("its client destroyed it".to_owned());
        }
        // It was waited for (`waits.rs`), and its client may not use it until it is told.
        if self
            .dmabuf
            .handles()
            .any(|file| is_unused(file) == Ok(false))
        {
            return Err("its client uses it again".to_owned());
        }
        copy_target(renderer, &self.dmabuf, offer)
    }
}

/// `dmabuf`, a client's that the global took, for a frame to be copied into; or why it cannot be. Its
/// client may have sealed its file against writing since it was taken: it is looked at again, as then.
fn copy_target(renderer: &Renderer, dmabuf: &Dmabuf, offer: Offer) -> Result<DmabufTarget, String> {
    let unwritable = || "its file cannot be written".to_owned();
    if !planes_are_safe_to_read(dmabuf, offer.planes_mapped) {
        return Err(unwritable());
    }
    let target = renderer
        .dmabuf_target(&described(dmabuf, offer.device))
        .map_err(|error| error.to_string())?;
    if offer.planes_mapped && !dmabuf.handles().all(maps_as_llvmpipe_maps_it) {
        return Err(unwritable());
    }
    Ok(target)
}

/// The bytes the planes of `buffer` take, if it is a dmabuf: each plane's rows over the buffer's
/// height, at least what a plane of fewer rows takes.
pub(crate) fn plane_bytes(buffer: &WlBuffer) -> Option<u64> {
    let dmabuf = get_dmabuf(buffer).ok()?;
    let rows = u64::from(dmabuf.height());
    Some(
        dmabuf
            .strides()
            .map(|stride| u64::from(stride) * rows)
            .sum(),
    )
}

/// Whether `dmabuf`, a client's, is one that Yuna refused after its client had its `wl_buffer`: it has
/// a size and no memory, and is not drawn.
pub(crate) fn shows_nothing(dmabuf: &Dmabuf) -> bool {
    // No other has it: a device imports images of modifiers it knows alone.
    dmabuf.format().modifier == DrmModifier::Invalid
}

/// Creates the `linux-dmabuf` global for `renderer`, if it imports a format.
pub(crate) fn create_global(display: &DisplayHandle, renderer: &Renderer) -> Dmabufs {
    let device = renderer.device();
    let planes_mapped = device == DeviceId::Processor;
    let imported = renderer.dmabuf_formats();
    let left_out = imported.len();
    let formats = formats_to_offer(imported.into_iter(), planes_mapped);
    let count = formats.len();
    let left_out = left_out - count;
    let offer = |count| Offer {
        formats: count,
        device,
        planes_mapped,
        copied_into: count > 0 && !renderer.dmabuf_copy_formats().is_empty(),
    };
    let without = Dmabufs {
        offer: offer(0),
        global: None,
    };
    if count == 0 {
        // Lavapipe imports a file through this device alone (ADR-0210).
        let why = if planes_mapped {
            "is /dev/udmabuf open to this user?"
        } else {
            "its driver lists none"
        };
        tracing::info!(
            why,
            "the renderer imports no dmabuf Yuna can offer: no linux-dmabuf global, clients use wl_shm"
        );
        return without;
    }
    let global = match offered(&formats, device) {
        Ok(global) => global,
        Err(error) => {
            tracing::warn!(
                %error,
                "the table of the dmabuf formats cannot be written, or /dev/null opened: no \
                 linux-dmabuf global, clients use wl_shm"
            );
            return without;
        }
    };
    yuna_wayland::create_linux_dmabuf_global::<State>(display);
    tracing::info!(formats = count, left_out, ?device, "linux-dmabuf offered");
    Dmabufs {
        offer: offer(count),
        global: Some(global),
    }
}

fn offered(formats: &[DrmFormat], device: DeviceId) -> io::Result<OfferedGlobal> {
    let formats = formats
        .iter()
        .map(|format| (format.code as u32, format.modifier.into()));
    Ok(OfferedGlobal {
        protocol: LinuxDmabuf::new(formats.collect(), device_number(device))?,
        nothing: Arc::new(File::open("/dev/null")?.into()),
    })
}

/// The formats of `imported` the global offers: on a device whose planes the processor maps, only
/// those whose pixels Yuna knows the size of; [`MAX_OFFERED_FORMATS`] at most, in the renderer's
/// order, the rest left out with a warning.
fn formats_to_offer(
    imported: impl Iterator<Item = DrmFormat>,
    planes_mapped: bool,
) -> Vec<DrmFormat> {
    let mut formats: Vec<DrmFormat> = imported
        .filter(|format| !planes_mapped || bytes_per_pixel(format.code).is_some())
        .collect();
    if formats.len() > MAX_OFFERED_FORMATS {
        tracing::warn!(
            imported = formats.len(),
            offered = MAX_OFFERED_FORMATS,
            "the renderer imports more dmabuf formats than one event lists; the last are left out"
        );
        formats.truncate(MAX_OFFERED_FORMATS);
    }
    formats
}

/// `DMA_BUF_MAGIC` in `linux/magic.h`: the file system type `fstatfs` gives a real dma-buf.
const DMA_BUF_MAGIC: FsWord = 0x444d_4142;

/// `TMPFS_MAGIC` in `linux/magic.h`: the file system type of a memfd, unless it was made with
/// `MFD_HUGETLB`.
const TMPFS_MAGIC: FsWord = 0x0102_1994;

/// Whether every plane of `dmabuf` lies in a file that the renderer may always read: one that
/// never shrinks and, when the renderer maps planes (`planes_mapped`), a buffer whose rows lie
/// in its file, in a file that maps as llvmpipe maps it. A renderer may map a plane's file and
/// read it each time it draws; the plane is checked against the file's size as it is made
/// only, and catches SIGBUS for `wl_shm` alone. A file shrunk since would kill Yuna with SIGBUS
/// at drawing (ADR-0080). llvmpipe takes a plain memfd as a plane.
fn planes_are_safe_to_read(dmabuf: &Dmabuf, planes_mapped: bool) -> bool {
    dmabuf.handles().all(file_is_safe_to_read)
        && (!planes_mapped
            || (rows_lie_in_the_file(dmabuf) && dmabuf.handles().all(maps_as_llvmpipe_maps_it)))
}

/// The bytes of one pixel of `code`, for a format of one plane whose pixels Smithay knows the
/// size of; none for any other. Smithay's table also gives YUV420 and NV12, of several planes,
/// their mean bits per pixel: they are left out, as is any whose bits make no whole byte. What
/// Yuna's renderer imports passes whole today: ten formats of red, green and blue.
fn bytes_per_pixel(code: DrmFourcc) -> Option<u64> {
    if matches!(code, DrmFourcc::Yuv420 | DrmFourcc::Nv12) {
        return None;
    }
    let bits = get_bpp(code)?;
    (bits % 8 == 0).then_some(bits as u64 / 8)
}

/// Whether llvmpipe reads every pixel of `dmabuf` within its file: one plane, in a format whose
/// bytes per pixel Yuna knows, whose stride holds a row of its pixels and whose last row ends
/// within the file. Smithay checks `offset + stride × height` against the file, and Mesa 26.2 the
/// same (`dri_sw_displaytarget_create_mapped`), never the stride against a row: a shorter stride
/// makes llvmpipe read each row whole past the plane's end, past the file's mapping, where it
/// shows whatever Yuna has there or kills it with SIGSEGV.
fn rows_lie_in_the_file(dmabuf: &Dmabuf) -> bool {
    let Some(bytes_per_pixel) = bytes_per_pixel(dmabuf.format().code) else {
        return false;
    };
    if dmabuf.num_planes() != 1 {
        return false;
    }
    let (Some(fd), Some(offset), Some(stride)) = (
        dmabuf.handles().next(),
        dmabuf.offsets().next(),
        dmabuf.strides().next(),
    ) else {
        return false;
    };
    let Some(file_size) = file_size(fd) else {
        return false;
    };
    let size = dmabuf.size();
    let layout = PlaneLayout {
        width: size.w,
        height: size.h,
        bytes_per_pixel,
        offset,
        stride,
    };
    layout.rows_fit_in(file_size)
}

/// Where a plane's pixels lie in its file.
#[derive(Debug, Clone, Copy)]
struct PlaneLayout {
    width: i32,
    height: i32,
    bytes_per_pixel: u64,
    offset: u32,
    stride: u32,
}

impl PlaneLayout {
    /// Whether every row lies whole in a file of `file_size` bytes: the stride holds a row, and
    /// the last row ends within the file. A plane with no pixel fits nothing.
    fn rows_fit_in(self, file_size: u64) -> bool {
        let (Ok(width), Ok(height)) = (u64::try_from(self.width), u64::try_from(self.height))
        else {
            return false;
        };
        if width == 0 || height == 0 {
            return false;
        }
        let stride = u64::from(self.stride);
        let end = width
            .checked_mul(self.bytes_per_pixel)
            .filter(|&row| stride >= row)
            .and_then(|row| {
                stride
                    .checked_mul(height - 1)?
                    .checked_add(u64::from(self.offset))?
                    .checked_add(row)
            });
        end.is_some_and(|end| end <= file_size)
    }
}

/// The size of the file `fd` as Smithay and Mesa read it, the end `lseek` finds, the offset then
/// put back at the start as they leave it.
fn file_size(fd: BorrowedFd<'_>) -> Option<u64> {
    let end = seek(fd, SeekFrom::End(0)).ok()?;
    let _ = seek(fd, SeekFrom::Start(0));
    Some(end)
}

/// Whether the file `fd` can be read in full for as long as it lives: a real dma-buf, whose
/// size is fixed; or a tmpfs file, a memfd, sealed against shrinking (`F_SEAL_SHRINK`, which no
/// one can take off). A tmpfs file reads a hole punched in it as zeros; a hugetlbfs memfd may
/// raise SIGBUS there when its pool of huge pages is empty, so it is refused, as is a memfd its
/// client did not seal, or any other file.
fn file_is_safe_to_read(fd: BorrowedFd<'_>) -> bool {
    let Ok(file_system) = fstatfs(fd).map(|stat| stat.f_type) else {
        return false;
    };
    file_system == DMA_BUF_MAGIC
        || (file_system == TMPFS_MAGIC
            && fcntl_get_seals(fd).is_ok_and(|seals| seals.contains(SealFlags::SHRINK)))
}

/// Whether the file `fd` maps as llvmpipe maps each plane it imports: whole, from its start to
/// the end `lseek` finds, for reading and writing, shared (`llvmpipe_dmabuf_import`, Mesa 26.2).
/// Mesa does not refuse a plane it cannot map so: it takes it through another path, which
/// ignores the plane's stride and maps the file again at each drawing, and a mapping that fails
/// there gives the drawing address zero, which kills Yuna with SIGSEGV. A GPU's buffer in video
/// memory the processor cannot reach fails so (`amdgpu` answers `EPERM`), as do a descriptor
/// open for writing alone and a memfd sealed against writing. The mapping made here is never
/// read nor written, and is undone at once.
fn maps_as_llvmpipe_maps_it(fd: BorrowedFd<'_>) -> bool {
    let Some(Ok(length)) = file_size(fd).map(usize::try_from) else {
        return false;
    };
    if length == 0 {
        return false;
    }
    // SAFETY: a new shared mapping at an address the kernel chooses (no `MAP_FIXED`), so it
    // replaces no mapping of this process. Nothing reads or writes through it, so a client
    // changing or shrinking its file meanwhile cannot fault here; it is undone just below.
    let mapped = unsafe {
        mmap(
            ptr::null_mut(),
            length,
            ProtFlags::READ | ProtFlags::WRITE,
            MapFlags::SHARED,
            fd,
            0,
        )
    };
    let Ok(address) = mapped else {
        return false;
    };
    // SAFETY: `address` and `length` are the mapping made just above, which nothing else knows
    // of or uses.
    if let Err(error) = unsafe { munmap(address, length) } {
        tracing::warn!(%error, "a test mapping of a client's dmabuf could not be undone");
    }
    true
}

impl LinuxDmabufDispatch for State {
    type Buffer = Dmabuf;

    fn linux_dmabuf_bound(&mut self, object: &ObjectHandle) {
        let Some(global) = &self.dmabufs.global else {
            return;
        };
        let display = Display::from_wayland(self.display_handle.clone());
        for format in global.protocol.told_at_bind(object.version()) {
            display.send_dmabuf_format(object.id(), format);
        }
    }

    fn linux_dmabuf_request(&mut self, _object: &ObjectHandle, request: DmabufRequest) {
        let Some(global) = &mut self.dmabufs.global else {
            return;
        };
        match request {
            DmabufRequest::Destroy => {}
            DmabufRequest::CreateParams { id } => global.protocol.params_created(id.id()),
            // One device reads the buffers of every surface.
            DmabufRequest::GetDefaultFeedback { id }
            | DmabufRequest::GetSurfaceFeedback { id, .. } => {
                let feedback = global.protocol.feedback(id.version());
                Display::from_wayland(self.display_handle.clone())
                    .send_dmabuf_feedback(id.id(), &feedback);
            }
        }
    }

    fn dmabuf_params_request(&mut self, params: &ObjectHandle, request: ParamsRequest) {
        let Some(global) = &mut self.dmabufs.global else {
            return;
        };
        let described = match global.protocol.handle_params_request(params, request) {
            Ok(Some(described)) => described,
            Ok(None) => return,
            Err(error) => return self.post(&error),
        };
        let display = Display::from_wayland(self.display_handle.clone());
        match self.take_dmabuf(described) {
            Some(dmabuf) => display.send_dmabuf_created::<State>(params.id(), dmabuf),
            None => display.send_dmabuf_failed(params.id()),
        }
    }

    fn dmabuf_created_at_once(&mut self, params: &ObjectHandle, image: Image) -> Option<Dmabuf> {
        let global = self.dmabufs.global.as_mut()?;
        let nothing = Arc::clone(&global.nothing);
        let described = match global.protocol.described(params, image) {
            Ok(described) => described,
            Err(error) => {
                self.post(&error);
                return None;
            }
        };
        let (size, format) = (described.size, described.format);
        self.take_dmabuf(described).or_else(|| {
            Display::from_wayland(self.display_handle.clone()).send_dmabuf_failed(params.id());
            // No larger than any buffer drawn: what is computed from its size holds.
            let longest = i32::try_from(self.drawing.longest_side()).unwrap_or(i32::MAX);
            let size = (size.0.min(longest), size.1.min(longest));
            let planes = [(nothing, 0, 0)];
            dmabuf_of(size, format, DrmModifier::Invalid, 0, planes)
        })
    }

    fn dmabuf_params_destroyed(&mut self, params: &ObjectId) {
        if let Some(global) = &mut self.dmabufs.global {
            global.protocol.params_destroyed(params);
        }
    }
}

yuna_wayland::delegate_linux_dmabuf!(State);

impl State {
    /// The buffer that a client describes, which the renderer can read for as long as it lives; none,
    /// said in the log, for any other.
    fn take_dmabuf(&mut self, described: Described) -> Option<Dmabuf> {
        let Offer {
            device,
            planes_mapped,
            ..
        } = self.dmabufs.offer;
        // One that names no device is for any that Yuna draws on.
        let device = described.device.map_or(device, named_device);
        let planes = described
            .planes
            .into_iter()
            .map(|plane| (Arc::new(plane.file), plane.offset, plane.stride));
        let dmabuf = dmabuf_of(
            described.size,
            described.format,
            described.modifier.into(),
            described.flags,
            planes,
        )?;
        if !planes_are_safe_to_read(&dmabuf, planes_mapped) {
            tracing::debug!("a client's dmabuf lies in a file the renderer cannot always read");
            return None;
        }
        self.counters.dmabuf_imports += 1;
        if let Err(error) = try_import(&mut self.drawing, &dmabuf, device) {
            tracing::debug!(%error, "a client's dmabuf could not be imported");
            return None;
        }
        // Its client may have sealed a plane's file against writing while Mesa imported it. A seal is never
        // taken off, nor a descriptor's mode changed, and the file never shrinks: whatever
        // its client does, a file that maps now mapped when Mesa mapped it.
        if planes_mapped && !dmabuf.handles().all(maps_as_llvmpipe_maps_it) {
            tracing::debug!("a client's dmabuf stopped mapping while it was imported");
            return None;
        }
        Some(dmabuf)
    }
}

/// A buffer as Smithay holds one, which its surfaces read until the core's own store holds them
/// (M2.16); none without a plane, or of a format DRM does not know.
fn dmabuf_of(
    size: (i32, i32),
    format: u32,
    modifier: DrmModifier,
    flags: u32,
    planes: impl IntoIterator<Item = (Arc<OwnedFd>, u32, u32)>,
) -> Option<Dmabuf> {
    let format = DrmFourcc::try_from(format).ok()?;
    let flags = DmabufFlags::from_bits_retain(flags);
    let mut dmabuf = Dmabuf::builder(size, format, modifier, flags);
    for (file, offset, stride) in planes {
        dmabuf.add_plane(file, offset, stride);
    }
    dmabuf.build()
}

#[cfg(test)]
mod tests {
    use std::fs::{File, OpenOptions};
    use std::os::fd::{AsFd, AsRawFd};

    use drm_fourcc::DrmModifier;
    use rustix::fs::{MemfdFlags, fcntl_add_seals, memfd_create};
    use rustix::io::Errno;

    use super::*;

    /// A tranche's formats travel as one event, which a client of wayland-rs cannot read past
    /// 4,096 bytes whatever the server's buffer (ADR-0136).
    #[test]
    fn the_formats_offered_fit_one_event_however_many_the_renderer_imports() {
        let imported: Vec<DrmFormat> = (0..3_000u64)
            .map(|modifier| DrmFormat {
                code: DrmFourcc::Argb8888,
                modifier: DrmModifier::from(modifier),
            })
            .collect();
        let offered = formats_to_offer(imported.iter().copied(), false);
        assert_eq!(offered.len(), MAX_OFFERED_FORMATS);
        assert_eq!(offered[..], imported[..MAX_OFFERED_FORMATS]);
        let few = formats_to_offer(imported[..23].iter().copied(), false);
        assert_eq!(few.len(), 23);
    }

    #[test]
    fn feedback_names_no_device_for_the_processor_and_a_gpu_by_its_render_node() {
        assert_eq!(device_number(DeviceId::Processor), NO_DEVICE);
        let gpu = DeviceId::Gpu {
            major: 226,
            minor: 128,
        };
        // Linux's `makedev(226, 128)`.
        assert_eq!(device_number(gpu), 226 << 8 | 128);
        for device in [DeviceId::Processor, gpu] {
            assert_eq!(named_device(device_number(device)), device);
        }
    }

    /// The bytes of a pixel are known for formats of one plane alone: never for YUV, packed or
    /// of several planes, though Smithay gives NV12 and YUV420 a mean of bits per pixel.
    #[test]
    fn bytes_per_pixel_of_formats_of_one_plane_alone() {
        assert_eq!(bytes_per_pixel(DrmFourcc::R8), Some(1));
        assert_eq!(bytes_per_pixel(DrmFourcc::Rgb565), Some(2));
        assert_eq!(bytes_per_pixel(DrmFourcc::Argb8888), Some(4));
        assert_eq!(bytes_per_pixel(DrmFourcc::Abgr16161616f), Some(8));
        for code in [
            DrmFourcc::Nv12,
            DrmFourcc::Yuv420,
            DrmFourcc::Nv16,
            DrmFourcc::P010,
            DrmFourcc::Yuyv,
            DrmFourcc::Ayuv,
        ] {
            assert_eq!(bytes_per_pixel(code), None, "{code:?}");
        }
    }

    /// A plane's rows fit when its stride holds a row and its last row, which needs only its
    /// own bytes, ends within the file; a plane with no pixel never fits, and no size overflows.
    #[test]
    fn rows_fit_with_a_stride_that_holds_a_row_and_the_last_row_in_the_file() {
        let plane = PlaneLayout {
            width: 1024,
            height: 1024,
            bytes_per_pixel: 4,
            offset: 0,
            stride: 4096,
        };
        assert!(plane.rows_fit_in(4096 * 1024));
        assert!(!plane.rows_fit_in(4096 * 1024 - 1));

        let short = PlaneLayout { stride: 4, ..plane };
        assert!(!short.rows_fit_in(u64::MAX));

        let padded = PlaneLayout {
            stride: 4096 + 64,
            ..plane
        };
        assert!(padded.rows_fit_in(4160 * 1023 + 4096));
        assert!(!padded.rows_fit_in(4160 * 1023 + 4095));

        let after_a_header = PlaneLayout {
            offset: 100,
            ..plane
        };
        assert!(after_a_header.rows_fit_in(100 + 4096 * 1024));
        assert!(!after_a_header.rows_fit_in(100 + 4096 * 1024 - 1));

        for (width, height) in [(0, 1), (1, 0), (-1, 1), (1, -1)] {
            let empty = PlaneLayout {
                width,
                height,
                ..plane
            };
            assert!(!empty.rows_fit_in(u64::MAX), "{width} × {height}");
        }

        let tallest = PlaneLayout {
            width: 1,
            height: i32::MAX,
            bytes_per_pixel: 8,
            offset: u32::MAX,
            stride: u32::MAX,
        };
        let end = u64::from(u32::MAX) * (i32::MAX as u64 - 1) + u64::from(u32::MAX) + 8;
        assert!(tallest.rows_fit_in(end));
        assert!(!tallest.rows_fit_in(end - 1));
        let widest = PlaneLayout {
            width: i32::MAX,
            ..tallest
        };
        assert!(!widest.rows_fit_in(u64::MAX));
    }

    /// A memfd of 4096 bytes, made with `flags`.
    fn memfd(flags: MemfdFlags) -> File {
        let file = File::from(memfd_create("yuna-test", flags).expect("a memfd"));
        file.set_len(4096).expect("the memfd takes its size");
        file
    }

    #[test]
    fn only_a_memfd_sealed_against_shrinking_is_taken() {
        let plain = memfd(MemfdFlags::CLOEXEC);
        assert!(!file_is_safe_to_read(plain.as_fd()));
        let sealable = memfd(MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING);
        assert!(!file_is_safe_to_read(sealable.as_fd()));
        fcntl_add_seals(&sealable, SealFlags::GROW | SealFlags::SEAL).expect("sealed");
        assert!(!file_is_safe_to_read(sealable.as_fd()));
        let sealed = memfd(MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING);
        fcntl_add_seals(&sealed, SealFlags::SHRINK).expect("sealed");
        assert!(file_is_safe_to_read(sealed.as_fd()));
    }

    /// The same file as `file`, opened again through `/proc/self/fd` for `access` alone.
    fn reopened(file: &File, access: &mut OpenOptions) -> File {
        access
            .open(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .expect("a memfd opens again")
    }

    /// llvmpipe maps each plane for reading and writing: a memfd sealed against shrinking
    /// alone maps so; one sealed against writing, or against future writes, does not, nor does
    /// a descriptor open for reading alone or for writing alone, nor an empty file.
    #[test]
    fn only_a_file_that_maps_for_reading_and_writing_maps_as_llvmpipe_maps_it() {
        let sealed = memfd(MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING);
        fcntl_add_seals(&sealed, SealFlags::SHRINK).expect("sealed");
        assert!(maps_as_llvmpipe_maps_it(sealed.as_fd()));
        assert!(!maps_as_llvmpipe_maps_it(
            reopened(&sealed, OpenOptions::new().read(true)).as_fd()
        ));
        assert!(!maps_as_llvmpipe_maps_it(
            reopened(&sealed, OpenOptions::new().write(true)).as_fd()
        ));

        for seal in [SealFlags::WRITE, SealFlags::FUTURE_WRITE] {
            let file = memfd(MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING);
            fcntl_add_seals(&file, SealFlags::SHRINK | seal).expect("sealed");
            assert!(!maps_as_llvmpipe_maps_it(file.as_fd()), "{seal:?}");
        }

        let empty = File::from(memfd_create("yuna-test", MemfdFlags::CLOEXEC).expect("a memfd"));
        assert!(!maps_as_llvmpipe_maps_it(empty.as_fd()));
    }

    /// A hugetlbfs memfd may raise SIGBUS when a hole punched in it is read, sealed or not. Where
    /// the kernel has no hugetlbfs, the memfd cannot be made, and that branch is checked instead.
    #[test]
    fn a_huge_page_memfd_is_refused_even_sealed() {
        let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING | MemfdFlags::HUGETLB;
        match memfd_create("yuna-test", flags) {
            Ok(fd) => {
                let file = File::from(fd);
                fcntl_add_seals(&file, SealFlags::SHRINK).expect("sealed");
                assert!(!file_is_safe_to_read(file.as_fd()));
            }
            Err(error) => assert!(
                [Errno::INVAL, Errno::NOENT, Errno::NOSYS].contains(&error),
                "{error}"
            ),
        }
    }
}
