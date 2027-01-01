//! Buffers that a real card can show, by libgbm ([why it is kept](../../../docs/rules/independence.md)).

#![expect(
    unsafe_code,
    reason = "libgbm is a C library: its calls that take and give pointers"
)]

use std::ffi::{c_int, c_void};
use std::fmt;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;
use std::rc::Rc;

use rustix::fs::{Mode, OFlags};
use yuna_output::Refused;

use crate::card::leave_display;
use crate::display::{Buffer, Buffers};
use crate::library::{Function, library};

/// `struct gbm_device` and `struct gbm_bo`, which Yuna only points to.
type Device = c_void;
type Object = c_void;
/// `union gbm_bo_handle`, of 64 bits. A buffer's is a number, its first 32; what the others hold is not said.
type Handle = u64;

/// `GBM_FORMAT_XRGB8888`: every card shows it.
const XRGB8888: u32 = 0x3432_5258;
/// A display shows it, a GPU draws in it.
const SHOWN_AND_DRAWN: u32 = GBM_BO_USE_SCANOUT | GBM_BO_USE_RENDERING;
const GBM_BO_USE_SCANOUT: u32 = 1 << 0;
const GBM_BO_USE_RENDERING: u32 = 1 << 2;
const GBM_BO_TRANSFER_WRITE: u32 = 1 << 1;
/// Only the driver knows how the pixels lie.
const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// The numbers above, for `references/kms` to compare with the header's.
pub const GBM_NUMBERS: &[(&str, u64)] = &[
    ("GBM_FORMAT_XRGB8888", XRGB8888 as u64),
    ("GBM_BO_USE_SCANOUT", GBM_BO_USE_SCANOUT as u64),
    ("GBM_BO_USE_RENDERING", GBM_BO_USE_RENDERING as u64),
    ("GBM_BO_TRANSFER_WRITE", GBM_BO_TRANSFER_WRITE as u64),
    ("DRM_FORMAT_MOD_INVALID", DRM_FORMAT_MOD_INVALID),
];
/// The functions below, for the same.
pub const GBM_FUNCTIONS: &[Function] = Gbm::FUNCTIONS;
/// How many bytes one pixel of [`XRGB8888`] has.
const PIXEL: usize = 4;

library! {
    /// What Yuna calls of libgbm.
    struct Gbm = "libgbm.so.1" {
        create_device: "gbm_create_device" = unsafe extern "C" fn(c_int) -> *mut Device,
        destroy_device: "gbm_device_destroy" = unsafe extern "C" fn(*mut Device),
        create: "gbm_bo_create" = unsafe extern "C" fn(*mut Device, u32, u32, u32, u32) -> *mut Object,
        destroy: "gbm_bo_destroy" = unsafe extern "C" fn(*mut Object),
        plane_count: "gbm_bo_get_plane_count" = unsafe extern "C" fn(*mut Object) -> c_int,
        handle: "gbm_bo_get_handle_for_plane" = unsafe extern "C" fn(*mut Object, c_int) -> Handle,
        stride: "gbm_bo_get_stride_for_plane" = unsafe extern "C" fn(*mut Object, c_int) -> u32,
        offset: "gbm_bo_get_offset" = unsafe extern "C" fn(*mut Object, c_int) -> u32,
        modifier: "gbm_bo_get_modifier" = unsafe extern "C" fn(*mut Object) -> u64,
        file: "gbm_bo_get_fd" = unsafe extern "C" fn(*mut Object) -> c_int,
        map: "gbm_bo_map" = unsafe extern "C" fn(*mut Object, u32, u32, u32, u32, u32, *mut u32, *mut *mut c_void) -> *mut c_void,
        unmap: "gbm_bo_unmap" = unsafe extern "C" fn(*mut Object, *mut c_void),
    }
}

/// Makes buffers in the memory of a card.
pub struct CardBuffers {
    gbm: Rc<Gbm>,
    /// libgbm's side of `file`, destroyed with this.
    device: NonNull<Device>,
    /// The file that `device` works on: it stays open for as long.
    _file: OwnedFd,
}

impl fmt::Debug for CardBuffers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CardBuffers").finish_non_exhaustive()
    }
}

impl CardBuffers {
    /// Those of the card whose display device is `display`: on its render node, or on the display device opened anew where
    /// there is none. Never on `display` itself, which would keep the driver's memory for as long as someone holds it.
    pub fn of(display: BorrowedFd<'_>) -> Result<CardBuffers, Refused> {
        let why = |why: rustix::io::Errno| Refused(format!("the card's memory: {why}"));
        let number = rustix::fs::fstat(display).map_err(why)?.st_rdev;
        let (major, minor) = (rustix::fs::major(number), rustix::fs::minor(number));
        let drm = format!("/sys/dev/char/{major}:{minor}/device/drm");
        let siblings = std::fs::read_dir(drm).into_iter().flatten().flatten();
        let mut names = siblings.filter_map(|entry| entry.file_name().into_string().ok());
        let render = names.find(|name| name.starts_with("renderD"));
        let path = match &render {
            Some(render) => format!("/dev/dri/{render}"),
            None => format!("/proc/self/fd/{}", display.as_raw_fd()),
        };
        let file = rustix::fs::open(&path, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty());
        let file = file.map_err(|why| Refused(format!("the card's memory, {path}: {why}")))?;
        if render.is_none() {
            leave_display(file.as_fd());
        }
        CardBuffers::on(file)
    }

    fn on(file: OwnedFd) -> Result<CardBuffers, Refused> {
        let gbm = Rc::new(Gbm::load()?);
        // SAFETY: the file is open, and stays so: `_file` goes after `device`.
        let device = unsafe { (gbm.create_device)(file.as_raw_fd()) };
        let device = NonNull::new(device)
            .ok_or_else(|| Refused("libgbm has no driver for the card".to_owned()))?;
        Ok(CardBuffers {
            gbm,
            device,
            _file: file,
        })
    }
}

impl Drop for CardBuffers {
    fn drop(&mut self) {
        // SAFETY: it is libgbm's own, destroyed once, and none of its objects outlives the call that made it.
        unsafe { (self.gbm.destroy_device)(self.device.as_ptr()) };
    }
}

/// The number that `handle` holds; none when the driver gave none, -1.
fn number(handle: Handle) -> Option<u32> {
    let number = handle.to_ne_bytes();
    let number = u32::from_ne_bytes([number[0], number[1], number[2], number[3]]);
    (number != u32::MAX).then_some(number)
}

/// One of libgbm's buffers, whose memory outlives it in a file.
struct Made {
    gbm: Rc<Gbm>,
    object: NonNull<Object>,
}

impl Drop for Made {
    fn drop(&mut self) {
        // SAFETY: it is libgbm's own, destroyed once.
        unsafe { (self.gbm.destroy)(self.object.as_ptr()) };
    }
}

impl Made {
    /// Fills it, of `size`, with zeros: a card may give memory that holds what was there before.
    fn blacken(&self, (width, height): (u32, u32)) -> Result<(), Refused> {
        let object = self.object.as_ptr();
        let (mut stride, mut mapping) = (0, std::ptr::null_mut());
        // SAFETY: the object is alive, the part asked is the whole of it, and the two addresses are of variables that
        // libgbm writes before it returns.
        let pixels = unsafe {
            (self.gbm.map)(
                object,
                0,
                0,
                width,
                height,
                GBM_BO_TRANSFER_WRITE,
                &mut stride,
                &mut mapping,
            )
        };
        let Some(pixels) = NonNull::new(pixels.cast::<u8>()) else {
            return Err(Refused("a buffer's memory is not reached".to_owned()));
        };
        let row = width as usize * PIXEL;
        for y in 0..height as usize {
            // SAFETY: libgbm gives `height` rows, `stride` bytes apart, each of `width` pixels, until it is unmapped.
            unsafe { pixels.add(y * stride as usize).write_bytes(0, row) };
        }
        // SAFETY: it is the mapping that the call above gave, given back once.
        unsafe { (self.gbm.unmap)(object, mapping) };
        Ok(())
    }

    /// Where its pixels lie, all its planes in one file: every way that a card shows [`XRGB8888`] has them so.
    fn buffer(&self) -> Result<Buffer, Refused> {
        let (gbm, object) = (&self.gbm, self.object.as_ptr());
        // SAFETY: the object is alive, here and in each call below, whose planes are fewer than it says.
        let count = unsafe { (gbm.plane_count)(object) };
        let mut planes = Vec::new();
        for plane in 0..count {
            // SAFETY: as above.
            let (handle, first) = unsafe { ((gbm.handle)(object, plane), (gbm.handle)(object, 0)) };
            if number(handle).is_none() || number(handle) != number(first) {
                return Err(Refused("a buffer's planes are in several files".to_owned()));
            }
            // SAFETY: as above.
            planes.push(unsafe { ((gbm.stride)(object, plane), (gbm.offset)(object, plane)) });
        }
        if planes.is_empty() {
            return Err(Refused("a buffer has no plane".to_owned()));
        }
        // SAFETY: as above.
        let (modifier, file) = unsafe { ((gbm.modifier)(object), (gbm.file)(object)) };
        if file < 0 {
            return Err(Refused("a buffer's memory has no file".to_owned()));
        }
        Ok(Buffer {
            // SAFETY: it is a new file, that the call gives to its caller.
            file: unsafe { OwnedFd::from_raw_fd(file) },
            format: XRGB8888,
            modifier: (modifier != DRM_FORMAT_MOD_INVALID).then_some(modifier),
            planes,
        })
    }
}

impl Buffers for CardBuffers {
    fn make(&mut self, size: (u32, u32)) -> Result<Buffer, Refused> {
        let (width, height) = size;
        let device = self.device.as_ptr();
        // SAFETY: the device is alive.
        let object = unsafe { (self.gbm.create)(device, width, height, XRGB8888, SHOWN_AND_DRAWN) };
        let object = NonNull::new(object).ok_or_else(|| {
            let why = std::io::Error::last_os_error();
            Refused(format!("no buffer of {width}x{height}: {why}"))
        })?;
        let made = Made {
            gbm: Rc::clone(&self.gbm),
            object,
        };
        made.blacken(size)?;
        made.buffer()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mesa writes the number alone, and leaves the union's other half as it was.
    #[test]
    fn a_handle_is_its_number_alone() {
        let handle = |number: u32, rest: u32| {
            let mut both = [0; 8];
            both[..4].copy_from_slice(&number.to_ne_bytes());
            both[4..].copy_from_slice(&rest.to_ne_bytes());
            u64::from_ne_bytes(both)
        };
        assert_eq!(number(handle(7, 0)), Some(7));
        assert_eq!(number(handle(7, 0xdead_beef)), Some(7));
        assert_eq!(number(handle(u32::MAX, 0)), None);
    }
}
