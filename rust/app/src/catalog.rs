use crate::{desktop, history::History, profile};
use catalog_rs::port::{DesktopFile, Visibility};
use drun_rs::port::SearchIndex;
use std::{
    collections::HashSet,
    env,
    ffi::{CStr, OsStr, OsString},
    fs,
    io::{self, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone)]
pub struct CatalogSettings {
    pub roots: Vec<PathBuf>,
    pub desktop: Option<OsString>,
    pub cache: PathBuf,
}

impl CatalogSettings {
    pub fn from_env() -> io::Result<Self> {
        let home = || {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME non disponibile"))
        };
        let data_home = match absolute_env("XDG_DATA_HOME") {
            Some(path) => path,
            None => home()?.join(".local/share"),
        };
        let cache = match absolute_env("XDG_CACHE_HOME") {
            Some(path) => path,
            None => home()?.join(".cache"),
        };
        let data_dirs = env::var_os("XDG_DATA_DIRS")
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let roots = std::iter::once(data_home)
            .chain(env::split_paths(&data_dirs).filter(|path| path.is_absolute()))
            .map(|path| path.join("applications"))
            .collect();
        Ok(Self {
            roots,
            desktop: env::var_os("XDG_CURRENT_DESKTOP"),
            cache,
        })
    }
}

fn absolute_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[derive(PartialEq, Eq)]
pub struct Application {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub path: PathBuf,
    fields: String,
}

pub struct Catalog {
    apps: Vec<Application>,
    search: SearchIndex,
    history: History,
    desktop: Option<OsString>,
}

impl Catalog {
    pub fn load(settings: &CatalogSettings) -> Self {
        let history = History::new(&settings.cache);
        let apps = Self::scan(settings, &history, true);
        profile::event("index-start");
        let search = SearchIndex::new(
            apps.iter()
                .map(|app| (app.name.as_str(), app.fields.as_str())),
        );
        profile::event("index-end");
        Self {
            apps,
            search,
            history,
            desktop: settings.desktop.clone(),
        }
    }

    /// Read and sort the listing without parsing search-only fields or building an index.
    pub fn list(settings: &CatalogSettings) -> Vec<Application> {
        let history = History::new(&settings.cache);
        Self::scan(settings, &history, false)
    }

    fn scan(settings: &CatalogSettings, history: &History, searchable: bool) -> Vec<Application> {
        profile::event("history-start");
        let history_order = history.order();
        profile::event("history-end");
        let _locale = desktop::ThreadLocale::from_environment();
        let mut apps = Vec::new();
        let mut seen = HashSet::new();
        let mut ancestors = HashSet::new();
        let desktop = settings
            .desktop
            .as_ref()
            .map(|value| value.as_encoded_bytes());
        profile::event("desktop-scan-start");
        for root in &settings.roots {
            visit(root, &mut ancestors, &mut |path| {
                let Some(id) = path
                    .strip_prefix(root)
                    .ok()
                    .and_then(Path::to_str)
                    .map(|path| path.replace('/', "-"))
                else {
                    return;
                };
                if seen.contains(&id) {
                    return;
                }
                let Some(file) = read_file(path) else { return };
                match file.classify(desktop) {
                    Visibility::Skip => return,
                    Visibility::Mask => {}
                    _ => {
                        let Some(name) = file.text(c"Name", true) else {
                            return;
                        };
                        let fields = if searchable {
                            file.text(c"GenericName", true)
                                .into_iter()
                                .chain(file.text(c"Exec", false))
                                .chain(file.list(c"Categories", true))
                                .chain(file.list(c"Keywords", true))
                                .collect::<Vec<_>>()
                                .join("\u{1f}")
                        } else {
                            String::new()
                        };
                        apps.push(Application {
                            id: id.clone(),
                            name,
                            icon: file.text(c"Icon", true),
                            path: path.to_owned(),
                            fields,
                        });
                    }
                }
                seen.insert(id);
            });
        }
        profile::event("desktop-scan-end");
        apps.sort_by_cached_key(|app| {
            (
                history_order.get(&app.id).copied().unwrap_or(usize::MAX),
                desktop::collate_key(&app.name),
            )
        });
        profile::event("catalog-sort-end");
        apps
    }

    pub fn apps(&self) -> &[Application] {
        &self.apps
    }

    pub fn rank(&self, query: &str) -> Vec<usize> {
        self.search.rank(query)
    }

    pub fn same_entries(&self, other: &Self) -> bool {
        self.apps == other.apps
    }

    /// A successful launch may separately report a history write error.
    pub fn launch(&self, row: usize) -> io::Result<Option<io::Error>> {
        self.launch_without_env(row, &[])
    }

    /// Remove launcher-specific environment variables from the launched application.
    pub fn launch_without_env(&self, row: usize, omit: &[&CStr]) -> io::Result<Option<io::Error>> {
        let app = self
            .apps
            .get(row)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "applicazione non trovata"))?;
        let file = read_file(&app.path).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "file .desktop non disponibile")
        })?;
        let kind = file.classify(self.desktop.as_ref().map(|value| value.as_encoded_bytes()));
        match kind {
            Visibility::Application | Visibility::Service => {
                let raw = file
                    .text(c"Exec", false)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Exec mancante"))?;
                let args = expand_exec(&raw, app)?;
                if !desktop::launch(&app.path, omit) {
                    fallback(&file, app, args, omit)?;
                }
            }
            Visibility::Link => {
                let url = file
                    .text(c"URL", false)
                    .filter(|url| !url.is_empty() && !url.starts_with('-'))
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "URL non valido"))?;
                spawn(Command::new("xdg-open").arg(url), omit)?;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "applicazione non disponibile",
                ));
            }
        }
        Ok(self.history.record(&app.id).err())
    }
}

fn read_file(path: &Path) -> Option<DesktopFile> {
    const MAX_DESKTOP_BYTES: u64 = 4 * 1024 * 1024;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_DESKTOP_BYTES {
        return None;
    }
    let mut contents = Vec::new();
    file.take(MAX_DESKTOP_BYTES + 1)
        .read_to_end(&mut contents)
        .ok()?;
    if contents.len() as u64 > MAX_DESKTOP_BYTES {
        return None;
    }
    DesktopFile::parse(&contents)
}

fn visit(path: &Path, ancestors: &mut HashSet<(u64, u64)>, on_file: &mut impl FnMut(&Path)) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    let id = (metadata.dev(), metadata.ino());
    if !metadata.is_dir() || !ancestors.insert(id) {
        return;
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let metadata = kind
                .is_symlink()
                .then(|| fs::metadata(&path).ok())
                .flatten();
            if kind.is_dir() || metadata.as_ref().is_some_and(fs::Metadata::is_dir) {
                visit(&path, ancestors, on_file);
            } else if (kind.is_file() || metadata.as_ref().is_some_and(fs::Metadata::is_file))
                && path
                    .extension()
                    .is_some_and(|extension| extension == "desktop")
            {
                on_file(&path);
            }
        }
    }
    ancestors.remove(&id);
}

fn expand_exec(raw: &str, app: &Application) -> io::Result<Vec<OsString>> {
    let mut result = Vec::new();
    for arg in desktop::parse_command(raw)? {
        let Some(text) = arg.to_str() else {
            result.push(arg);
            continue;
        };
        if text == "%i" {
            if let Some(icon) = &app.icon {
                result.extend([OsString::from("--icon"), OsString::from(icon)]);
            }
            continue;
        }
        let mut chars = text.chars().peekable();
        let mut resolved = OsString::new();
        while let Some(character) = chars.next() {
            if character != '%'
                || !chars
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == '%')
            {
                resolved.push(character.encode_utf8(&mut [0; 4]));
                continue;
            }
            match chars.next() {
                Some('%') => resolved.push("%"),
                Some('c') => resolved.push(&app.name),
                Some('k') => resolved.push(&app.path),
                Some('f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm' | 'i') => {}
                Some(code) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("codice Exec non valido: %{code}"),
                    ));
                }
                None => {}
            }
        }
        if !resolved.is_empty() || text.is_empty() {
            result.push(resolved);
        }
    }
    Ok(result)
}

fn fallback(
    file: &DesktopFile,
    app: &Application,
    args: Vec<OsString>,
    omit: &[&CStr],
) -> io::Result<()> {
    let (program, rest) = args
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Exec vuoto"))?;
    let mut command = if file.flag(c"Terminal") {
        let mut terminal = Command::new("kitty");
        terminal.arg("-e").arg(program);
        terminal
    } else {
        Command::new(program)
    };
    command.args(rest);
    if let Some(cwd) = file.text(c"Path", false).filter(|cwd| !cwd.is_empty()) {
        command.current_dir(cwd);
    }
    command
        .env("DESKTOP_ENTRY_ID", &app.id)
        .env("DESKTOP_ENTRY_PATH", &app.path)
        .env("DESKTOP_ENTRY_NAME", &app.name)
        .env("DESKTOP_ENTRY_NAME_L", &app.name);
    if let Some(generic) = file.text(c"GenericName", true) {
        command.env("DESKTOP_ENTRY_GENERICNAME_L", generic);
    }
    spawn(&mut command, omit)
}

fn spawn(command: &mut Command, omit: &[&CStr]) -> io::Result<()> {
    for key in omit {
        command.env_remove(OsStr::from_bytes(key.to_bytes()));
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // A GUI process can outlive the spawned program and must reap it.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
