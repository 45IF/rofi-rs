//! C ABI for `rust/reference/drun/`: drop-in replacements with the original names and signatures, generated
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

/// `int drun_score(const char *query, const char *name, const char *fields)` (`rust/reference/drun/search.c:76`).
///
/// # Safety
/// Each pointer must be null or refer to a live NUL-terminated C string for this call.
#[cfg(not(feature = "shadow"))]
// SAFETY: exported under the C name it replaces: link it instead of the original object.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn drun_score(
    query: *const c_char,
    name: *const c_char,
    fields: *const c_char,
) -> std::ffi::c_int {
    // SAFETY: each C string argument meets the caller contract.
    unsafe { port::drun_score(c_str(query), c_str(name), c_str(fields)) }
}

/// `drun_score` as `rust_anything_drun_score`, for shadow builds beside the original.
///
/// # Safety
/// Each pointer must be null or refer to a live NUL-terminated C string for this call.
// SAFETY: a name no C code defines.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_anything_drun_score(
    query: *const c_char,
    name: *const c_char,
    fields: *const c_char,
) -> std::ffi::c_int {
    // SAFETY: each C string argument meets the caller contract.
    unsafe { port::drun_score(c_str(query), c_str(name), c_str(fields)) }
}
