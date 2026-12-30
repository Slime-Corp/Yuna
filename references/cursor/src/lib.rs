//! libXcursor's reading of a cursor's file and its search in the themes, given in the types of `yuna-cursor`, to compare
//! both.

use std::ffi::{CString, c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use yuna_cursor::Picture;

/// `XcursorImage`, of `X11/Xcursor/Xcursor.h`.
#[repr(C)]
struct Image {
    version: u32,
    size: u32,
    width: u32,
    height: u32,
    xhot: u32,
    yhot: u32,
    delay: u32,
    pixels: *const u32,
}

/// `XcursorImages`.
#[repr(C)]
struct Images {
    nimage: c_int,
    images: *const *const Image,
    name: *const c_char,
}

unsafe extern "C" {
    fn XcursorFilenameLoadImages(file: *const c_char, size: c_int) -> *mut Images;
    fn XcursorLibraryLoadImages(
        name: *const c_char,
        theme: *const c_char,
        size: c_int,
    ) -> *mut Images;
    fn XcursorImagesDestroy(images: *mut Images);
}

/// What libXcursor reads of `file`; none where it refuses it.
pub fn read(file: &Path, size: u32) -> Option<Vec<Picture>> {
    let file = text(file.as_os_str().as_bytes());
    // SAFETY: the name is a C string that lives through the call.
    let images = unsafe { XcursorFilenameLoadImages(file.as_ptr(), number(size)) };
    taken(images)
}

/// What libXcursor finds for the cursor `name` of `theme`, in the folders of the `XCURSOR_PATH` that it saw first.
pub fn find(theme: &str, name: &str, size: u32) -> Option<Vec<Picture>> {
    let (theme, name) = (text(theme.as_bytes()), text(name.as_bytes()));
    // SAFETY: both names are C strings that live through the call.
    let images = unsafe { XcursorLibraryLoadImages(name.as_ptr(), theme.as_ptr(), number(size)) };
    taken(images)
}

fn text(bytes: &[u8]) -> CString {
    CString::new(bytes).expect("no byte 0 in a name")
}

fn number(size: u32) -> c_int {
    size.try_into().expect("a size of the tests")
}

/// Copies the pictures, then frees libXcursor's.
fn taken(images: *mut Images) -> Option<Vec<Picture>> {
    // SAFETY: libXcursor returns null, or a pointer to what is its caller's until `XcursorImagesDestroy`.
    let its = unsafe { images.as_ref() }?;
    let pictures = (0..its.nimage as usize).map(|at| {
        // SAFETY: `images` holds `nimage` pointers, each to a picture of its own, which nothing changes meanwhile.
        let image = unsafe { &**its.images.add(at) };
        let length = image.width as usize * image.height as usize;
        // SAFETY: libXcursor gives a picture `width * height` pixels, all written, aligned as its numbers are.
        let pixels = unsafe { std::slice::from_raw_parts(image.pixels, length) };
        Picture {
            width: image.width,
            height: image.height,
            hotspot: (image.xhot, image.yhot),
            delay_ms: image.delay,
            pixels: pixels
                .iter()
                .flat_map(|pixel| pixel.to_le_bytes())
                .collect(),
        }
    });
    let pictures = pictures.collect();
    // SAFETY: it is libXcursor's, whole, freed once; what was read of it is copied, and `its` is not used again.
    unsafe { XcursorImagesDestroy(images) };
    Some(pictures)
}
