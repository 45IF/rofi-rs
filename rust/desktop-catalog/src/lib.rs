//! C ABI for `rust/reference/catalog/`: drop-in replacements with the original names and signatures, generated
//! by rust-anything from `rust-anything.json`. The Rust implementation is in the `port` module.

pub mod port;

use std::ffi::c_char;

/// # Safety
/// A non-null pointer must identify a live NUL-terminated C string.
unsafe fn c_str<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees a live C string for this call.
    Some(unsafe { std::ffi::CStr::from_ptr(ptr) }.to_bytes())
}

/// `int catalog_visibility(const char *contents, const char *desktop)` (`rust/reference/catalog/visibility.c:69`).
///
/// # Safety
/// Each pointer must be null or refer to a live NUL-terminated C string for this call.
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn catalog_visibility(
    contents: *const c_char,
    desktop: *const c_char,
) -> std::ffi::c_int {
    // SAFETY: each C string argument meets the caller contract.
    unsafe { port::catalog_visibility(c_str(contents), c_str(desktop)) }
}

/// `catalog_visibility` as `rust_anything_catalog_visibility`, for shadow builds beside the original.
///
/// # Safety
/// Each pointer must be null or refer to a live NUL-terminated C string for this call.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_anything_catalog_visibility(
    contents: *const c_char,
    desktop: *const c_char,
) -> std::ffi::c_int {
    // SAFETY: each C string argument meets the caller contract.
    unsafe { port::catalog_visibility(c_str(contents), c_str(desktop)) }
}
