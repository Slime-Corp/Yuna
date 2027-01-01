//! What C makes of the kernel's headers and of libdrm's, what libdrm answers, and what libdisplay-info reads of an EDID,
//! to compare with `yuna-kms`.

use std::ffi::{CStr, c_char, c_void};

use yuna_kms::Monitor;

/// `struct di_info` and `struct di_edid`, which the library alone looks into.
#[repr(C)]
struct DisplayInfo([u8; 0]);
#[repr(C)]
struct Edid([u8; 0]);

/// The beginning of `struct di_edid_vendor_product`.
#[derive(Clone, Copy)]
#[repr(C)]
struct VendorProduct {
    manufacturer: [u8; 3],
    product: u16,
}

unsafe extern "C" {
    static yuna_kernel_account: u64;
    static yuna_kernel_count: usize;
    static yuna_libdrm_account: u64;
    static yuna_libdrm_count: usize;

    safe fn drmModeGetConnectorTypeName(kind: u32) -> *const c_char;

    fn di_info_parse_edid(data: *const c_void, size: usize) -> *mut DisplayInfo;
    fn di_info_destroy(info: *mut DisplayInfo);
    fn di_info_get_edid(info: *const DisplayInfo) -> *const Edid;
    fn di_info_get_model(info: *const DisplayInfo) -> *mut c_char;
    fn di_info_get_serial(info: *const DisplayInfo) -> *mut c_char;
    fn di_edid_get_vendor_product(edid: *const Edid) -> *const VendorProduct;
    fn free(memory: *mut c_void);
}

/// C's account of the kernel's headers, in the order of `build.rs`.
pub fn of_the_kernel() -> &'static [u64] {
    // SAFETY: `build.rs` writes an array of 64-bit numbers, never changed, and its length.
    unsafe { std::slice::from_raw_parts(&raw const yuna_kernel_account, yuna_kernel_count) }
}

/// C's account of libdrm's copy of them.
pub fn of_libdrm() -> &'static [u64] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts(&raw const yuna_libdrm_account, yuna_libdrm_count) }
}

/// What libdrm calls a connector of the kernel's `kind`; none for one it does not know.
pub fn connector_kind(kind: u32) -> Option<&'static str> {
    let name = drmModeGetConnectorTypeName(kind);
    if name.is_null() {
        return None;
    }
    // SAFETY: libdrm gives null or a constant of its own, which ends with a zero.
    let name = unsafe { CStr::from_ptr(name) };
    Some(name.to_str().expect("ASCII"))
}

/// What libdisplay-info reads of `edid`, in Yuna's type; none where it refuses it.
pub fn monitor(edid: &[u8]) -> Option<Monitor> {
    // SAFETY: the array is as long as said; the library copies what it keeps.
    let info = unsafe { di_info_parse_edid(edid.as_ptr().cast(), edid.len()) };
    if info.is_null() {
        return None;
    }
    // SAFETY: `info` is the library's own until it is destroyed, and holds an EDID, since one was read.
    let VendorProduct {
        manufacturer,
        product,
    } = unsafe { *di_edid_get_vendor_product(di_info_get_edid(info)) };
    // SAFETY: each gives null or a text that ends with a zero, its caller's.
    let (model, serial) = unsafe {
        (
            taken(di_info_get_model(info)),
            taken(di_info_get_serial(info)),
        )
    };
    // SAFETY: destroyed once, and not used again.
    unsafe { di_info_destroy(info) };
    Some(Monitor {
        maker: manufacturer.map(char::from).iter().collect(),
        product,
        model: model.expect("a model is always told"),
        serial,
    })
}

/// Copies a text of the library's, then frees it.
///
/// # Safety
///
/// `text` is null, or a text that ends with a zero, which `free` may free.
unsafe fn taken(text: *mut c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller says that it ends with a zero.
    let copied = unsafe { CStr::from_ptr(text) }
        .to_str()
        .expect("ASCII")
        .to_owned();
    // SAFETY: the caller says that it may be freed, and it is not used again.
    unsafe { free(text.cast()) };
    Some(copied)
}
