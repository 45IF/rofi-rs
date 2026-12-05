use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::{
        fd::{AsRawFd, RawFd},
        unix::{
            fs::{FileTypeExt, OpenOptionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    thread,
    time::Duration,
};

pub struct Endpoint {
    socket: PathBuf,
    lock: PathBuf,
}

impl Endpoint {
    pub fn from_env() -> io::Result<Self> {
        Self::for_mode(false)
    }

    pub fn files_from_env() -> io::Result<Self> {
        Self::for_mode(true)
    }

    fn for_mode(files: bool) -> io::Result<Self> {
        let runtime = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR non disponibile"))?;
        let mut key = DefaultHasher::new();
        env::var_os("WAYLAND_DISPLAY").hash(&mut key);
        env::var_os("HYPRLAND_INSTANCE_SIGNATURE").hash(&mut key);
        if files {
            "files".hash(&mut key);
        }
        let name = format!("rofi-rs-{:016x}", key.finish());
        Ok(Self {
            socket: runtime.join(format!("{name}.sock")),
            lock: runtime.join(format!("{name}.lock")),
        })
    }

    pub fn toggle(&self) -> io::Result<bool> {
        match UnixStream::connect(&self.socket) {
            Ok(_) => Ok(true),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    pub fn listen(&self) -> io::Result<Option<Instance>> {
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.lock)?;
        if !lock.metadata()?.is_file() {
            return Err(io::Error::other("launcher lock is not a regular file"));
        }
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        match fs::symlink_metadata(&self.socket) {
            Ok(metadata) if metadata.file_type().is_socket() => fs::remove_file(&self.socket)?,
            Ok(_) => return Err(io::Error::other("il percorso del launcher è già occupato")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&self.socket)?;
        let instance = Instance {
            socket: self.socket.clone(),
            listener,
            _lock: lock,
        };
        instance.listener.set_nonblocking(true)?;
        Ok(Some(instance))
    }

    pub fn wait_for_toggle(&self) -> io::Result<()> {
        for _ in 0..10 {
            if self.toggle()? {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(io::Error::other("il launcher residente non risponde"))
    }
}

pub struct Instance {
    socket: PathBuf,
    listener: UnixListener,
    _lock: File,
}

impl Instance {
    pub fn fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }

    pub fn pending(&self) -> io::Result<usize> {
        let mut count = 0;
        loop {
            match self.listener.accept() {
                Ok(_) => count += 1,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(count),
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}
