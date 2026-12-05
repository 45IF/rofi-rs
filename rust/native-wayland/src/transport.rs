use std::{
    ffi::{CStr, CString, c_char, c_void},
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr::{NonNull, null_mut},
};

#[repr(C)]
#[derive(Default)]
pub struct Event {
    pub kind: u32,
    pub a: u32,
    pub b: u32,
    pub ns: u64,
    text: *mut c_char,
}

impl Event {
    pub fn text(&self) -> &str {
        if self.text.is_null() {
            return "";
        }
        // SAFETY: the protocol bridge owns a NUL-terminated strdup for this event.
        unsafe { CStr::from_ptr(self.text) }.to_str().unwrap_or("")
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the bridge transfers the strdup allocation, or a null pointer.
        unsafe { libc::free(self.text.cast()) };
    }
}

unsafe extern "C" {
    fn native_new(measure: i32) -> *mut c_void;
    fn native_compose(connection: *mut c_void, locale: *const c_char);
    fn native_discover(connection: *mut c_void) -> i32;
    fn native_repeat(connection: *mut c_void, key: u32);
    fn native_open(connection: *mut c_void, width: u32, height: u32) -> i32;
    fn native_next(connection: *mut c_void, event: *mut Event) -> i32;
    fn native_set_text(
        connection: *mut c_void,
        text: *const c_char,
        cursor: i32,
        external: i32,
    ) -> i32;
    fn native_flush_text(connection: *mut c_void);
    fn native_buffer(
        connection: *mut c_void,
        slot: u32,
        fd: i32,
        size: i32,
        width: i32,
        height: i32,
        stride: i32,
    ) -> i32;
    fn native_commit(
        connection: *mut c_void,
        slot: u32,
        scale: i32,
        width: i32,
        height: i32,
        serial: u32,
    );
    fn native_dispatch(connection: *mut c_void, wake: i32, timeout: i32) -> i32;
    fn native_close(connection: *mut c_void);
    fn native_cursor_step(text: *const c_char, bytes: i32, cursor: i32, direction: i32) -> i32;
}

pub fn cursor_step(text: &str, cursor: usize, direction: i32) -> usize {
    // SAFETY: Pango consumes the explicit UTF-8 byte length. The query enforces a
    // small size and a cursor on a char boundary. Direction is -1 or +1.
    unsafe {
        native_cursor_step(
            text.as_ptr().cast(),
            text.len() as i32,
            cursor as i32,
            direction,
        ) as usize
    }
}

pub struct Connection(NonNull<c_void>);

impl Connection {
    pub fn connect(measure: bool) -> io::Result<Self> {
        // SAFETY: the constructor returns a new owned connection or null.
        NonNull::new(unsafe { native_new(i32::from(measure)) })
            .map(Self)
            .ok_or_else(io::Error::last_os_error)
    }

    pub fn compose(&self, locale: &CStr) {
        // SAFETY: the live connection reads the NUL-terminated locale during the call.
        unsafe { native_compose(self.0.as_ptr(), locale.as_ptr()) };
    }

    pub fn discover(&self) -> io::Result<()> {
        // SAFETY: registry dispatch runs on the sole owner of this connection.
        match unsafe { native_discover(self.0.as_ptr()) } {
            0 => Ok(()),
            -2 => Err(io::Error::other(
                "Wayland requires layer-shell, wl_shm and a seat",
            )),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn open(&self, width: i32, height: i32) -> io::Result<()> {
        // SAFETY: only called once after discovery, with positive sizes.
        if unsafe { native_open(self.0.as_ptr(), width as u32, height as u32) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn repeat(&self, key: u32) {
        // SAFETY: the bridge resolves this evdev code using the current keymap.
        unsafe { native_repeat(self.0.as_ptr(), key) };
    }

    pub fn next_event(&self) -> io::Result<Option<Event>> {
        let mut event = Event::default();
        // SAFETY: destination matches the C event ABI and is writable.
        match unsafe { native_next(self.0.as_ptr(), &mut event) } {
            1 => Ok(Some(event)),
            0 => Ok(None),
            _ => Err(io::Error::other("Wayland event queue exhausted")),
        }
    }

    pub fn set_text(&self, text: &str, cursor: usize, external: bool) -> io::Result<()> {
        let text = CString::new(text).map_err(io::Error::other)?;
        // SAFETY: the bridge copies the UTF-8 text and cursor within the protocol limit.
        if unsafe {
            native_set_text(
                self.0.as_ptr(),
                text.as_ptr(),
                cursor as i32,
                i32::from(external),
            )
        } < 0
        {
            return Err(io::Error::other("could not publish surrounding text"));
        }
        Ok(())
    }

    pub fn flush_text(&self) {
        // SAFETY: this sends pending state on the same thread that handled the IME events.
        unsafe { native_flush_text(self.0.as_ptr()) };
    }

    pub fn register(&self, slot: usize, image: &Image) -> io::Result<()> {
        // SAFETY: the descriptor backs the whole mapped region. A slot may be
        // registered only before first use or after the compositor releases it.
        if unsafe {
            native_buffer(
                self.0.as_ptr(),
                slot as u32,
                image.fd.as_raw_fd(),
                image.len as i32,
                image.width,
                image.height,
                image.width * 4,
            )
        } < 0
        {
            return Err(io::Error::other("could not register Wayland buffer"));
        }
        Ok(())
    }

    pub fn submit(&self, slot: usize, scale: i32, width: i32, height: i32, serial: u32) {
        // SAFETY: the slot has just been painted and is registered and available.
        unsafe { native_commit(self.0.as_ptr(), slot as u32, scale, width, height, serial) };
    }

    pub fn dispatch(&self, wake: Option<i32>, timeout_ms: i32) -> io::Result<()> {
        // SAFETY: dispatch and poll run on the connection's owning thread.
        if unsafe { native_dispatch(self.0.as_ptr(), wake.unwrap_or(-1), timeout_ms) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(());
        }
        Err(error)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: the pointer is unique and the bridge cleans up all owned objects.
        unsafe { native_close(self.0.as_ptr()) };
    }
}

pub struct Image {
    fd: OwnedFd,
    data: NonNull<u8>,
    len: usize,
    pub width: i32,
    pub height: i32,
}

impl Image {
    pub fn new(width: i32, height: i32) -> io::Result<Self> {
        if width <= 0 || height <= 0 {
            return Err(io::Error::other("invalid buffer dimensions"));
        }
        let len = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n > 0 && n <= 64 * 1024 * 1024)
            .ok_or_else(|| io::Error::other("invalid buffer dimensions"))?;
        // SAFETY: memfd_create returns a new descriptor and uses the provided static name.
        let raw = unsafe { libc::memfd_create(c"rofi-rs-native".as_ptr(), libc::MFD_CLOEXEC) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: raw is valid and uniquely owned here.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        // SAFETY: the descriptor is live and the selected length fits in off_t.
        if unsafe { libc::ftruncate(fd.as_raw_fd(), i64::from(len)) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: request one shared map of precisely the file length.
        let map = unsafe {
            libc::mmap(
                null_mut(),
                len as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let data =
            NonNull::new(map.cast()).ok_or_else(|| io::Error::other("unexpected null mmap"))?;
        Ok(Self {
            fd,
            data,
            len: len as usize,
            width,
            height,
        })
    }

    pub fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the buffer lease ensures the compositor no longer owns these bytes.
        unsafe { std::slice::from_raw_parts_mut(self.data.as_ptr(), self.len) }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: data and len are the exact mapping created in new().
        unsafe { libc::munmap(self.data.as_ptr().cast(), self.len) };
    }
}
