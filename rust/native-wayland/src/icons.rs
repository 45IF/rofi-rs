use std::{
    collections::{HashSet, VecDeque},
    env,
    ffi::{CString, c_char, c_void},
    fs,
    path::{Path, PathBuf},
    ptr::null_mut,
};

const CACHE_ENTRIES: usize = 12;

pub struct Icon {
    pub pixels: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

unsafe extern "C" {
    fn gdk_pixbuf_new_from_file_at_scale(
        path: *const c_char,
        width: i32,
        height: i32,
        preserve_aspect: i32,
        error: *mut *mut c_void,
    ) -> *mut c_void;
    fn gdk_pixbuf_get_width(pixbuf: *mut c_void) -> i32;
    fn gdk_pixbuf_get_height(pixbuf: *mut c_void) -> i32;
    fn gdk_pixbuf_get_n_channels(pixbuf: *mut c_void) -> i32;
    fn gdk_pixbuf_get_rowstride(pixbuf: *mut c_void) -> i32;
    fn gdk_pixbuf_read_pixels(pixbuf: *mut c_void) -> *const u8;
    fn g_object_unref(object: *mut c_void);
}

fn decode(path: &Path, size: i32) -> Option<Icon> {
    let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: path is a NUL-terminated native file name, and the Pixbuf owns
    // the source pixels until the conversion below completes.
    unsafe {
        let pixbuf = gdk_pixbuf_new_from_file_at_scale(path.as_ptr(), size, size, 1, null_mut());
        if pixbuf.is_null() {
            return None;
        }
        let width = gdk_pixbuf_get_width(pixbuf);
        let height = gdk_pixbuf_get_height(pixbuf);
        let channels = gdk_pixbuf_get_n_channels(pixbuf) as usize;
        let stride = gdk_pixbuf_get_rowstride(pixbuf) as usize;
        let start = gdk_pixbuf_read_pixels(pixbuf);
        let icon = if (1..=size).contains(&width)
            && (1..=size).contains(&height)
            && matches!(channels, 3 | 4)
            && stride >= width as usize * channels
            && !start.is_null()
        {
            let mut pixels = Vec::with_capacity((width * height * 4) as usize);
            for row in 0..height as usize {
                // The final row is guaranteed to contain the pixels, not padding.
                let pixels_in_row =
                    std::slice::from_raw_parts(start.add(row * stride), width as usize * channels);
                for color in pixels_in_row.chunks_exact(channels) {
                    let alpha = color.get(3).copied().unwrap_or(255);
                    let premultiply =
                        |value| ((u32::from(value) * u32::from(alpha) + 127) / 255) as u8;
                    let pixel = u32::from_be_bytes([
                        alpha,
                        premultiply(color[0]),
                        premultiply(color[1]),
                        premultiply(color[2]),
                    ]);
                    pixels.extend_from_slice(&pixel.to_ne_bytes());
                }
            }
            Some(Icon {
                pixels,
                width,
                height,
            })
        } else {
            None
        };
        g_object_unref(pixbuf);
        icon
    }
}

fn theme_dirs(size: i32) -> Vec<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    let user_config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|p| p.join(".config")));
    let settings =
        user_config.and_then(|p| fs::read_to_string(p.join("gtk-4.0/settings.ini")).ok());
    let theme = settings.as_deref().and_then(|ini| {
        ini.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "gtk-icon-theme-name").then_some(value.trim())
        })
    });
    let user_data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|p| p.join(".local/share")));
    let system_data =
        env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let roots: Vec<_> = user_data
        .into_iter()
        .map(|p| p.join("icons"))
        .chain(home.map(|p| p.join(".icons")))
        .chain(
            env::split_paths(&system_data)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("icons")),
        )
        .collect();
    let mut names: VecDeque<String> = theme
        .into_iter()
        .chain(["Adwaita", "hicolor"])
        .map(str::to_owned)
        .collect();
    let mut seen = HashSet::new();
    let mut dirs = Vec::new();
    while let Some(name) = names.pop_front() {
        if name.is_empty() || name.contains('/') || name == ".." || !seen.insert(name.clone()) {
            continue;
        }
        for root in &roots {
            let current = root.join(&name);
            let Ok(index) = fs::read_to_string(current.join("index.theme")) else {
                continue;
            };
            let mut next = Vec::new();
            for line in index.lines().filter_map(|line| line.split_once('=')) {
                let values = line.1.split(',').map(str::trim).filter(|v| !v.is_empty());
                match line.0.trim() {
                    "Directories" | "ScaledDirectories" => next.extend(
                        values
                            .filter(|v| {
                                Path::new(v)
                                    .components()
                                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                            })
                            .map(|v| current.join(v)),
                    ),
                    "Inherits" => {
                        for value in values {
                            names.push_back(value.to_owned());
                        }
                    }
                    _ => {}
                }
            }
            // Prefer a fixed size close to the rendered icon and retain scalable fallbacks.
            next.sort_by_key(|path| {
                path.strip_prefix(&current)
                    .ok()
                    .and_then(|p| p.components().next())
                    .and_then(|size| size.as_os_str().to_str())
                    .and_then(|size| size.split('x').next()?.parse::<i32>().ok())
                    .map_or(128, |folder_size| folder_size.abs_diff(size))
            });
            dirs.extend(next);
        }
    }
    dirs.push(PathBuf::from("/usr/share/pixmaps"));
    dirs
}

#[derive(Default)]
pub struct Icons {
    dirs: Option<Vec<PathBuf>>,
    size: i32,
    entries: VecDeque<(String, Option<Icon>)>,
}

impl Icons {
    #[cfg(test)]
    pub fn seed_marker(&mut self, name: &str, color: u32) {
        self.set_size(26);
        self.entries.push_front((
            name.into(),
            Some(Icon {
                pixels: color.to_ne_bytes().repeat(26 * 26),
                width: 26,
                height: 26,
            }),
        ));
    }

    pub fn set_size(&mut self, size: i32) {
        if self.size != size {
            self.size = size;
            self.entries.clear();
            self.dirs = None;
        }
    }

    pub fn get(&mut self, name: &str) -> Option<&mut Icon> {
        if let Some(position) = self.entries.iter().position(|(key, _)| key == name) {
            let entry = self.entries.remove(position)?;
            self.entries.push_front(entry);
        } else {
            rofi_rs::profile::event("native-icon-start");
            let path = Path::new(name);
            let icon = if path.is_absolute() {
                decode(path, self.size)
            } else if !name.contains('/') && name != ".." {
                self.dirs
                    .get_or_insert_with(|| theme_dirs(self.size))
                    .iter()
                    .find_map(|dir| {
                        ["png", "svg", "xpm"].into_iter().find_map(|ext| {
                            let path = dir.join(format!("{name}.{ext}"));
                            path.is_file().then(|| decode(&path, self.size)).flatten()
                        })
                    })
            } else {
                None
            };
            rofi_rs::profile::event("native-icon-end");
            self.entries.push_front((name.to_owned(), icon));
            if self.entries.len() > CACHE_ENTRIES {
                self.entries.pop_back();
            }
        }
        self.entries.front_mut()?.1.as_mut()
    }
}
