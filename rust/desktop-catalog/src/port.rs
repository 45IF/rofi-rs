//! Rofi-compatible visibility rules for freedesktop desktop entries.
//! Based on upstream Rofi behavior. See rust/reference/drun/LICENSE.rofi for attribution.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::ptr::{NonNull, null, null_mut};

const GROUP: &CStr = c"Desktop Entry";

#[link(name = "glib-2.0")]
// SAFETY: the declarations mirror GLib gkeyfile.h, gfileutils.h, gutils.h and gmem.h.
unsafe extern "C" {
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_unref(file: *mut c_void);
    fn g_key_file_load_from_data(
        file: *mut c_void,
        data: *const c_char,
        size: usize,
        flags: c_uint,
        error: *mut *mut c_void,
    ) -> c_int;
    fn g_key_file_has_key(
        file: *mut c_void,
        group: *const c_char,
        key: *const c_char,
        error: *mut *mut c_void,
    ) -> c_int;
    fn g_key_file_get_boolean(
        file: *mut c_void,
        group: *const c_char,
        key: *const c_char,
        error: *mut *mut c_void,
    ) -> c_int;
    fn g_key_file_get_string(
        file: *mut c_void,
        group: *const c_char,
        key: *const c_char,
        error: *mut *mut c_void,
    ) -> *mut c_char;
    fn g_key_file_get_locale_string(
        file: *mut c_void,
        group: *const c_char,
        key: *const c_char,
        locale: *const c_char,
        error: *mut *mut c_void,
    ) -> *mut c_char;
    fn g_key_file_get_string_list(
        file: *mut c_void,
        group: *const c_char,
        key: *const c_char,
        count: *mut usize,
        error: *mut *mut c_void,
    ) -> *mut *mut c_char;
    fn g_key_file_get_locale_string_list(
        file: *mut c_void,
        group: *const c_char,
        key: *const c_char,
        locale: *const c_char,
        count: *mut usize,
        error: *mut *mut c_void,
    ) -> *mut *mut c_char;
    fn g_free(memory: *mut c_void);
    fn g_strfreev(strings: *mut *mut c_char);
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_file_test(filename: *const c_char, tests: c_uint) -> c_int;
}

pub struct DesktopFile(NonNull<c_void>);

impl DesktopFile {
    pub fn parse(contents: &[u8]) -> Option<Self> {
        // SAFETY: GLib returns an owned key file whose reference we hold in Self.
        let file = Self(NonNull::new(unsafe { g_key_file_new() })?);
        // SAFETY: GLib reads exactly the given byte length and retains its own parsed copy.
        let loaded = unsafe {
            g_key_file_load_from_data(
                file.0.as_ptr(),
                contents.as_ptr().cast(),
                contents.len(),
                0,
                null_mut(),
            )
        };
        (loaded != 0).then_some(file)
    }

    pub fn has(&self, key: &CStr) -> bool {
        // SAFETY: self and both strings live through the call, with no error out parameter.
        unsafe {
            g_key_file_has_key(self.0.as_ptr(), GROUP.as_ptr(), key.as_ptr(), null_mut()) != 0
        }
    }

    pub fn flag(&self, key: &CStr) -> bool {
        // SAFETY: self and both strings live through the call, with no error out parameter.
        unsafe {
            g_key_file_get_boolean(self.0.as_ptr(), GROUP.as_ptr(), key.as_ptr(), null_mut()) != 0
        }
    }

    pub fn text(&self, key: &CStr, translated: bool) -> Option<String> {
        let (file, group, key) = (self.0.as_ptr(), GROUP.as_ptr(), key.as_ptr());
        // SAFETY: the file and strings are live. The optional locale and error pointers are null.
        let value = unsafe {
            if translated {
                g_key_file_get_locale_string(file, group, key, null(), null_mut())
            } else {
                g_key_file_get_string(file, group, key, null_mut())
            }
        };
        if value.is_null() {
            return None;
        }
        // SAFETY: GLib transfers an owned NUL-terminated string. Copy before freeing it.
        unsafe {
            let text = CStr::from_ptr(value).to_str().ok().map(str::to_owned);
            g_free(value.cast());
            text
        }
    }

    pub fn list(&self, key: &CStr, translated: bool) -> Vec<String> {
        let (file, group, key) = (self.0.as_ptr(), GROUP.as_ptr(), key.as_ptr());
        let mut count = 0;
        // SAFETY: the file and strings are live, and count is a writable length output.
        let values = unsafe {
            if translated {
                g_key_file_get_locale_string_list(file, group, key, null(), &mut count, null_mut())
            } else {
                g_key_file_get_string_list(file, group, key, &mut count, null_mut())
            }
        };
        if values.is_null() {
            return Vec::new();
        }
        // SAFETY: GLib transfers a vector of count NUL-terminated strings. Copy before freeing.
        unsafe {
            let list = std::slice::from_raw_parts(values, count)
                .iter()
                .filter_map(|&value| CStr::from_ptr(value).to_str().ok().map(str::to_owned))
                .collect();
            g_strfreev(values);
            list
        }
    }

    pub fn classify(&self, desktop: Option<&[u8]>) -> Visibility {
        use Visibility::*;
        let kind = match self.text(c"Type", false).as_deref() {
            Some("Application") => Application,
            Some("Service") => Service,
            Some("Link") => Link,
            _ => return Skip,
        };
        if !self.has(c"Name") {
            return Skip;
        }
        if self.flag(c"Hidden")
            || self.flag(c"NoDisplay")
            || desktop.is_some_and(|desktop| !self.shown_in(desktop))
        {
            return Mask;
        }
        let required = if kind == Link { c"URL" } else { c"Exec" };
        if !self.has(required)
            || (self.has(c"TryExec")
                && !self
                    .text(c"TryExec", false)
                    .is_some_and(|value| executable(&value)))
        {
            return Skip;
        }
        kind
    }

    fn shown_in(&self, desktop: &[u8]) -> bool {
        let matches = |key| {
            self.list(key, false).iter().any(|name| {
                !desktop.is_empty()
                    && desktop
                        .split(|&byte| byte == b':')
                        .any(|d| d == name.as_bytes())
            })
        };
        (!self.has(c"OnlyShowIn") || matches(c"OnlyShowIn")) && !matches(c"NotShowIn")
    }
}

impl Drop for DesktopFile {
    fn drop(&mut self) {
        // SAFETY: self uniquely owns this reference from g_key_file_new.
        unsafe { g_key_file_unref(self.0.as_ptr()) }
    }
}

fn executable(value: &str) -> bool {
    let Ok(program) = CString::new(value) else {
        return false;
    };
    // SAFETY: program is NUL-terminated and live. g_find_program_in_path transfers ownership.
    unsafe {
        if value.starts_with('/') {
            const IS_EXECUTABLE: c_uint = 1 << 3;
            return g_file_test(program.as_ptr(), IS_EXECUTABLE) != 0;
        }
        let path = g_find_program_in_path(program.as_ptr());
        g_free(path.cast());
        !path.is_null()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Visibility {
    Mask = -1,
    Skip = 0,
    Application = 1,
    Service = 2,
    Link = 3,
}

pub fn catalog_visibility(contents: Option<&[u8]>, desktop: Option<&[u8]>) -> c_int {
    contents
        .and_then(DesktopFile::parse)
        .map_or(Visibility::Skip, |file| file.classify(desktop)) as c_int
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_invalid_files_but_masks_hidden_application_ids() {
        let hidden = b"[Desktop Entry]\nType=Application\nName=App\nHidden=true\n";
        assert_eq!(
            catalog_visibility(Some(hidden), None),
            Visibility::Mask as i32
        );
        assert_eq!(
            catalog_visibility(Some(b"invalid"), None),
            Visibility::Skip as i32
        );
    }
}
