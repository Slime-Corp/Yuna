//! What C makes of the kernel's headers and of libdrm's, and what libdrm answers, to compare with `yuna-kms`.

use std::ffi::{CStr, c_char};

unsafe extern "C" {
    static yuna_kernel_account: u64;
    static yuna_kernel_count: usize;
    static yuna_libdrm_account: u64;
    static yuna_libdrm_count: usize;

    safe fn drmModeGetConnectorTypeName(kind: u32) -> *const c_char;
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
