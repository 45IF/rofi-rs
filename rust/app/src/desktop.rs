use std::{
    ffi::{CStr, CString, OsString, c_char, c_int, c_void},
    io,
    os::unix::ffi::OsStringExt,
    ptr::null_mut,
    sync::OnceLock,
};

#[link(name = "glib-2.0")]
// SAFETY: these signatures follow GLib's gunicode.h, gshell.h and gstrfuncs.h.
unsafe extern "C" {
    fn g_utf8_collate_key(text: *const c_char, length: isize) -> *mut c_char;
    fn g_shell_parse_argv(
        command: *const c_char,
        argc: *mut c_int,
        argv: *mut *mut *mut c_char,
        error: *mut *mut c_void,
    ) -> c_int;
    fn g_strfreev(strings: *mut *mut c_char);
    fn g_free(memory: *mut c_void);
}

pub fn collate_key(name: &str) -> Vec<u8> {
    let Ok(length) = isize::try_from(name.len()) else {
        return name.as_bytes().to_vec();
    };
    // SAFETY: name is valid UTF-8 and GLib reads exactly length bytes.
    unsafe {
        let key = g_utf8_collate_key(name.as_ptr().cast(), length);
        if key.is_null() {
            return name.as_bytes().to_vec();
        }
        let bytes = CStr::from_ptr(key).to_bytes().to_vec();
        g_free(key.cast());
        bytes
    }
}

pub struct ThreadLocale(libc::locale_t, libc::locale_t);

impl ThreadLocale {
    pub fn from_environment() -> Option<Self> {
        // SAFETY: the empty NUL-terminated string selects the environment locale.
        let locale = unsafe { libc::newlocale(libc::LC_ALL_MASK, c"".as_ptr(), null_mut()) };
        if locale.is_null() {
            return None;
        }
        // SAFETY: locale is live and uselocale only changes the calling thread.
        let previous = unsafe { libc::uselocale(locale) };
        if previous.is_null() {
            // SAFETY: locale is still owned here and was not installed.
            unsafe { libc::freelocale(locale) };
            return None;
        }
        Some(Self(locale, previous))
    }
}

impl Drop for ThreadLocale {
    fn drop(&mut self) {
        // SAFETY: restore the prior locale before freeing the thread's temporary locale.
        unsafe {
            libc::uselocale(self.1);
            libc::freelocale(self.0);
        }
    }
}

pub fn parse_command(command: &str) -> io::Result<Vec<OsString>> {
    let command =
        CString::new(command).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut argc = 0;
    let mut argv = null_mut();
    // SAFETY: command is NUL-terminated and both result pointers are writable.
    unsafe {
        if g_shell_parse_argv(command.as_ptr(), &mut argc, &mut argv, null_mut()) == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Exec non valido",
            ));
        }
        let args = std::slice::from_raw_parts(argv, argc as usize)
            .iter()
            .map(|&arg| OsString::from_vec(CStr::from_ptr(arg).to_bytes().to_vec()))
            .collect();
        g_strfreev(argv);
        Ok(args)
    }
}

type AppInfoNew = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type AppInfoLaunch =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> c_int;
type LaunchContextNew = unsafe extern "C" fn() -> *mut c_void;
type LaunchContextUnset = unsafe extern "C" fn(*mut c_void, *const c_char);
type ObjectUnref = unsafe extern "C" fn(*mut c_void);

struct Gio {
    new: AppInfoNew,
    launch: AppInfoLaunch,
    context_new: LaunchContextNew,
    context_unset: LaunchContextUnset,
    unref: ObjectUnref,
    _library: libloading::Library,
}

impl Gio {
    fn load() -> Option<Self> {
        // SAFETY: this loads the system GIO library, with the ABI signatures from its headers.
        // The OnceLock keeps the library loaded for the lifetime of its registered GObject types.
        unsafe {
            let library = libloading::Library::new("libgio-2.0.so.0").ok()?;
            Some(Self {
                new: *library
                    .get(b"g_desktop_app_info_new_from_filename\0")
                    .ok()?,
                launch: *library.get(b"g_app_info_launch\0").ok()?,
                context_new: *library.get(b"g_app_launch_context_new\0").ok()?,
                context_unset: *library.get(b"g_app_launch_context_unsetenv\0").ok()?,
                unref: *library.get(b"g_object_unref\0").ok()?,
                _library: library,
            })
        }
    }
}

pub fn launch(path: &std::path::Path, omit: &[&CStr]) -> bool {
    static GIO: OnceLock<Option<Gio>> = OnceLock::new();
    let Ok(path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let Some(gio) = GIO.get_or_init(Gio::load) else {
        return false;
    };
    // SAFETY: path is NUL-terminated, GDesktopAppInfo implements GAppInfo, and the other arguments
    // are optional. The returned reference, when present, is released after the synchronous call.
    unsafe {
        let info = (gio.new)(path.as_ptr());
        if info.is_null() {
            return false;
        }
        let context = if omit.is_empty() {
            null_mut()
        } else {
            let context = (gio.context_new)();
            for key in omit {
                (gio.context_unset)(context, key.as_ptr());
            }
            context
        };
        let launched = (gio.launch)(info, null_mut(), context, null_mut()) != 0;
        if !context.is_null() {
            (gio.unref)(context);
        }
        (gio.unref)(info);
        launched
    }
}
