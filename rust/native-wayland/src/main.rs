mod dmenu;
mod files;
mod icons;
mod render;
mod repeat;
mod transport;

use dmenu::Menu;
use files::Files;
use render::{Painter, Rows, View, physical_size};
use repeat::Repeat;
use rofi_rs::{
    Catalog, CatalogSettings, file_search, profile,
    results::{PAGE_ROWS, Results},
};
use std::{env, ffi::CString, io, process::ExitCode, time::Instant};
use transport::{Connection, Image, cursor_step};

const WIDTH: i32 = 420;
const HEIGHT: i32 = 318;
// text-input-v3 limits submitted surrounding text to 4000 bytes.
const QUERY_BYTES: usize = 4000;

#[derive(Default)]
struct Query {
    text: String,
    cursor: usize,
}

impl Query {
    fn insert(&mut self, value: &str) -> bool {
        let mut inserted = false;
        for ch in value.chars().filter(|ch| !ch.is_control()) {
            if self.text.len() + ch.len_utf8() > QUERY_BYTES {
                break;
            }
            self.text.insert(self.cursor, ch);
            self.cursor += ch.len_utf8();
            inserted = true;
        }
        inserted
    }

    fn backspace(&mut self) -> bool {
        let previous = cursor_step(&self.text, self.cursor, -1);
        self.delete(self.cursor - previous, 0)
    }

    fn delete(&mut self, before: usize, after: usize) -> bool {
        let Some(start) = self.cursor.checked_sub(before) else {
            return false;
        };
        let Some(end) = self.cursor.checked_add(after) else {
            return false;
        };
        if start == end || !self.text.is_char_boundary(start) || !self.text.is_char_boundary(end) {
            return false;
        }
        self.text.replace_range(start..end, "");
        self.cursor = start;
        true
    }

    fn step(&mut self, direction: i32) -> bool {
        let cursor = cursor_step(&self.text, self.cursor, direction);
        cursor != std::mem::replace(&mut self.cursor, cursor)
    }
}

#[derive(Default)]
struct Slot {
    image: Option<Image>,
    busy: bool,
}

#[derive(Default)]
struct Buffers([Slot; 3]);

impl Buffers {
    fn free(&self) -> Option<usize> {
        self.0.iter().position(|slot| !slot.busy)
    }

    fn release(&mut self, slot: usize) -> io::Result<()> {
        let slot = self
            .0
            .get_mut(slot)
            .filter(|s| s.busy)
            .ok_or_else(|| io::Error::other("unexpected buffer release"))?;
        slot.busy = false;
        Ok(())
    }

    fn image(
        &mut self,
        connection: &Connection,
        slot: usize,
        width: i32,
        height: i32,
    ) -> io::Result<&mut Image> {
        let state = &mut self.0[slot];
        assert!(!state.busy);
        let fits = state
            .image
            .as_ref()
            .is_some_and(|image| (image.width, image.height) == (width, height));
        if !fits {
            let image = Image::new(width, height)?;
            connection.register(slot, &image)?;
            state.image = Some(image);
        }
        Ok(state.image.as_mut().expect("registered buffer"))
    }
}

enum Mode {
    Drun(Catalog),
    Files(Files),
    Menu(Menu),
}

struct Launcher {
    mode: Mode,
    query: Query,
    preedit: String,
    preedit_cursor: Option<usize>,
    results: Results,
    launch_error: Option<String>,
    focus: bool,
    configured: bool,
    width: i32,
    height: i32,
    scale: i32,
    dirty: bool,
    serial: u32,
    feedback_clock: Option<u32>,
    requested_rows: usize,
}

impl Launcher {
    fn new(mode: Mode, height: i32) -> Self {
        let requested_rows = match &mode {
            Mode::Menu(menu) => menu.options.lines.get(),
            _ => PAGE_ROWS,
        };
        let mut query = Query::default();
        if let Mode::Menu(menu) = &mode {
            query.insert(&menu.options.filter);
        }
        let mut launcher = Self {
            mode,
            query,
            preedit: String::new(),
            preedit_cursor: None,
            results: Results::with_page_rows(requested_rows),
            launch_error: None,
            focus: false,
            configured: false,
            width: WIDTH,
            height,
            scale: 120,
            dirty: true,
            serial: 0,
            feedback_clock: None,
            requested_rows,
        };
        launcher.refilter();
        if let Mode::Menu(menu) = &launcher.mode {
            launcher.results.select_row(menu.options.selected);
        }
        launcher
    }

    fn refilter(&mut self) {
        self.launch_error = None;
        let rows = match &mut self.mode {
            Mode::Drun(catalog) => catalog.rank(&self.query.text),
            Mode::Files(files) => {
                files.update(&self.query.text, Instant::now());
                Vec::new()
            }
            Mode::Menu(menu) => menu.rank(&self.query.text),
        };
        self.results.replace(rows);
        profile::event("native-ranked");
        self.dirty = true;
    }

    fn confirm(&mut self, custom: bool) -> bool {
        let row = self.results.selected();
        let launch = match &self.mode {
            Mode::Drun(catalog) => row.map(|row| catalog.launch(row)),
            Mode::Files(files) => {
                row.map(|row| file_search::open(&files.rows[row].path, &[]).map(|()| None))
            }
            Mode::Menu(menu) => {
                let row = if menu.use_custom(custom) { None } else { row };
                menu.accepts(row).then(|| {
                    menu.write(io::stdout().lock(), row, &self.query.text)
                        .map(|()| None)
                })
            }
        };
        match launch {
            Some(Ok(warning)) => {
                if let Some(error) = warning {
                    eprintln!("cronologia: {error}");
                }
                true
            }
            Some(Err(error)) => {
                self.launch_error = Some(format!("Operazione non riuscita · {error}"));
                self.dirty = true;
                false
            }
            None => false,
        }
    }

    fn key(&mut self, key: u32, shift: bool, text_changed: &mut bool) -> Option<bool> {
        let previous_selection = self.results.selected();
        let previous_cursor = self.query.cursor;
        match key {
            0xff1b => return Some(false), // Escape
            0xff0d | 0xff8d => return self.confirm(shift).then_some(true),
            0xff08 => {
                if self.query.backspace() {
                    *text_changed = true;
                    self.refilter();
                }
            }
            0xff52 | 0xff97 => self.results.move_by(-1, true),
            0xff54 | 0xff99 => self.results.move_by(1, true),
            0xff55 | 0xff9a => self
                .results
                .move_by(-(self.results.page_rows() as isize), false),
            0xff56 | 0xff9b => self
                .results
                .move_by(self.results.page_rows() as isize, false),
            0xff51 | 0xff96 => {
                self.query.step(-1);
            }
            0xff53 | 0xff98 => {
                self.query.step(1);
            }
            0xff50 => self.query.cursor = 0,
            0xff57 => self.query.cursor = self.query.text.len(),
            _ => return None,
        }
        let moved_cursor = self.query.cursor != previous_cursor;
        *text_changed |= moved_cursor;
        self.dirty |= moved_cursor || previous_selection != self.results.selected();
        None
    }

    fn draw(&self, pixels: &mut [u8], painter: &mut Painter) -> io::Result<()> {
        let text = if self.preedit.is_empty() {
            std::borrow::Cow::Borrowed(self.query.text.as_str())
        } else {
            let (before, after) = self.query.text.split_at(self.query.cursor);
            std::borrow::Cow::Owned(format!("{before}{}{after}", self.preedit))
        };
        let (rows, hint, prompt, status) = match &self.mode {
            Mode::Drun(catalog) => (
                Rows::Applications(catalog),
                "Cerca applicazioni",
                None,
                self.results
                    .selected()
                    .is_none()
                    .then_some("Nessuna applicazione trovata"),
            ),
            Mode::Files(files) => (
                Rows::Files(&files.rows),
                "Cerca file",
                None,
                files.status.as_deref(),
            ),
            Mode::Menu(menu) => (
                Rows::Menu(&menu.rows),
                "",
                Some(menu.options.prompt.as_str()),
                None,
            ),
        };
        let status = self.launch_error.as_deref().or(status);
        let cursor = if !self.focus {
            None
        } else if self.preedit.is_empty() {
            Some(self.query.cursor)
        } else {
            self.preedit_cursor
                .map(|position| self.query.cursor + position)
        };
        profile::event("native-draw-start");
        painter.paint(
            pixels,
            self.width,
            self.height,
            self.scale,
            View {
                text: &text,
                cursor,
                rows,
                hint,
                prompt,
                results: &self.results,
                status,
            },
        )?;
        profile::event("native-draw-end");
        Ok(())
    }

    fn paint(
        &mut self,
        connection: &Connection,
        buffers: &mut Buffers,
        painter: &mut Painter,
        timings: bool,
    ) -> io::Result<()> {
        if !(self.configured && self.dirty) {
            return Ok(());
        }
        let Some(slot) = buffers.free() else {
            return Ok(());
        };
        let image = buffers.image(
            connection,
            slot,
            physical_size(self.width, self.scale),
            physical_size(self.height, self.scale),
        )?;
        self.draw(image.pixels(), painter)?;
        self.serial = self.serial.wrapping_add(1);
        profile::event("native-buffer-commit");
        connection.submit(slot, self.scale, self.width, self.height, self.serial);
        buffers.0[slot].busy = true;
        self.dirty = false;
        if timings {
            eprintln!("rofi_rs_native commit {}", self.serial);
        }
        Ok(())
    }
}

fn run_offscreen() -> io::Result<()> {
    profile::event("native-main");
    let mut launcher = Launcher::new(Mode::Drun(load_catalog()?), HEIGHT);
    launcher.focus = true;
    let mut painter = Painter::new()?;
    profile::event("native-painter-ready");
    let mut image = Image::new(WIDTH, HEIGHT)?;
    profile::event("native-buffer-allocated");
    launcher.draw(image.pixels(), &mut painter)?;
    // Consume a pixel to retain the draw even in an optimized profiling build.
    std::hint::black_box(image.pixels());
    Ok(())
}

fn load_catalog() -> io::Result<Catalog> {
    let settings = CatalogSettings::from_env()?;
    profile::event("native-config-ready");
    let catalog = Catalog::load(&settings);
    profile::event("native-catalog-ready");
    Ok(catalog)
}

fn run(options: Options, timings: bool) -> Result<bool, RunError> {
    let files = matches!(options, Options::Files);
    let menu = match options {
        Options::Menu(options) => Some(Menu::read(options, io::stdin().lock())?),
        _ => None,
    };
    if let Some(menu) = &menu {
        if menu.options.dump {
            let mut out = io::stdout().lock();
            let rows = menu.rank(&menu.options.filter);
            for &row in &rows {
                menu.write(&mut out, Some(row), &menu.options.filter)?;
            }
            return Ok(!rows.is_empty());
        }
        if menu.rows.is_empty() && !menu.accepts(None) {
            return Ok(false);
        }
    }
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .filter_map(|name| env::var(name).ok())
        .find(|value| !value.is_empty());
    let locale = locale
        .and_then(|value| CString::new(value).ok())
        .unwrap_or_else(|| c"C.UTF-8".to_owned());
    profile::event("native-main");
    let connection = Connection::connect(timings).map_err(RunError::Unavailable)?;
    profile::event("native-connected");
    connection.compose(&locale);
    profile::event("native-compose-ready");
    connection.discover().map_err(RunError::Unavailable)?;
    profile::event("native-registry-ready");
    let height = menu.as_ref().map_or(HEIGHT, |menu| {
        (66 + 42 * menu.options.lines.get() as i32).max(110)
    });
    connection
        .open(WIDTH, height)
        .map_err(RunError::Unavailable)?;
    profile::event("native-role-requested");
    let mode = if let Some(menu) = menu {
        Mode::Menu(menu)
    } else if files {
        Mode::Files(Files::default())
    } else {
        Mode::Drun(load_catalog()?)
    };
    let mut launcher = Launcher::new(mode, height);
    let result = run_connected(&connection, &mut launcher, height, timings);
    // Disconnect before joining a possibly cancelled plocate child.
    drop(connection);
    result.map_err(RunError::Frontend)
}

fn run_connected(
    connection: &Connection,
    launcher: &mut Launcher,
    height: i32,
    timings: bool,
) -> io::Result<bool> {
    let mut buffers = Buffers::default();
    let mut painter = Painter::new()?;
    profile::event("native-painter-ready");
    let mut repeat = Repeat::default();
    connection.set_text(&launcher.query.text, launcher.query.cursor, true)?;
    loop {
        let mut surroundings = false;
        let mut external_edit = false;
        while let Some(event) = connection.next_event()? {
            match event.kind {
                1 => {
                    // A zero dimension lets the client choose.
                    launcher.width = bounded_size(event.a, WIDTH, 160, 2048)?;
                    launcher.height = bounded_size(event.b, height, 110, 2048)?;
                    launcher.results.set_page_rows(
                        (((launcher.height - 53) / 42).max(1) as usize)
                            .min(launcher.requested_rows),
                    );
                    launcher.configured = true;
                    launcher.dirty = true;
                    profile::event("native-configured");
                }
                2 => return Ok(false), // Closed
                3 => {
                    if !(60..=480).contains(&event.a) {
                        return Err(io::Error::other("unsupported Wayland scale"));
                    }
                    let scale = event.a as i32;
                    launcher.dirty |= scale != launcher.scale;
                    launcher.scale = scale;
                }
                4 => {
                    profile::event("native-key");
                    let mut edited = false;
                    if let Some(accepted) = launcher.key(event.a, event.b != 0, &mut edited) {
                        return Ok(accepted);
                    }
                    external_edit |= edited;
                    surroundings |= edited;
                }
                5 | 8 => {
                    // Physical/compose text and IME commit
                    profile::event("native-text");
                    if launcher.query.insert(event.text()) {
                        launcher.preedit.clear();
                        surroundings = true;
                        external_edit |= event.kind == 5;
                        launcher.refilter();
                    }
                }
                6 => buffers.release(event.a as usize)?,
                7 => {
                    let focused = event.a != 0;
                    launcher.dirty |= focused != launcher.focus;
                    launcher.focus = focused;
                    if !focused {
                        repeat.reset();
                        launcher.dirty |= !launcher.preedit.is_empty();
                        launcher.preedit.clear();
                    }
                }
                9 => {
                    // IME surrounding-text deletion, in UTF-8 bytes
                    if launcher.query.delete(event.a as usize, event.b as usize) {
                        surroundings = true;
                        launcher.refilter();
                    }
                }
                10 => {
                    // Preedit is visual only, the catalog ranks committed text.
                    let preedit: String = event
                        .text()
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(QUERY_BYTES / 4)
                        .collect();
                    let cursor = (event.a as i32 >= 0
                        && preedit.is_char_boundary(event.a as usize))
                    .then_some(event.a as usize);
                    if !preedit.is_empty() {
                        repeat.reset();
                    }
                    if preedit != launcher.preedit || cursor != launcher.preedit_cursor {
                        launcher.preedit = preedit;
                        launcher.preedit_cursor = cursor;
                        launcher.dirty = true;
                    }
                }
                11 => eprintln!(
                    "rofi_rs_native presented {} clock={:?} ns={} flags={}",
                    event.a, launcher.feedback_clock, event.ns, event.b
                ),
                12 => eprintln!("rofi_rs_native discarded {}", event.a),
                13 => launcher.feedback_clock = Some(event.a),
                14 => repeat.configure(event.a, event.b),
                15 => repeat.start(event.a, Instant::now()),
                16 => repeat.stop(event.a),
                17 => repeat.reset(),
                _ => return Err(io::Error::other("unknown Wayland event")),
            }
        }
        if surroundings {
            connection.set_text(&launcher.query.text, launcher.query.cursor, external_edit)?;
        }
        connection.flush_text();
        let (wake, deadline) = if let Mode::Files(files) = &mut launcher.mode {
            if files.tick(&launcher.query.text, Instant::now(), timings) {
                launcher.results.replace((0..files.rows.len()).collect());
                launcher.dirty = true;
            }
            (files.wake(), files.deadline())
        } else {
            (None, None)
        };
        launcher.paint(connection, &mut buffers, &mut painter, timings)?;
        let now = Instant::now();
        if let Some(key) = repeat.due(now) {
            connection.repeat(key);
            continue;
        }
        let deadline = deadline.into_iter().chain(repeat.deadline()).min();
        let timeout = deadline.map_or(-1, |deadline| {
            let millis = deadline
                .saturating_duration_since(now)
                .as_nanos()
                .div_ceil(1_000_000);
            millis.min(i32::MAX as u128) as i32
        });
        connection.dispatch(wake, timeout)?;
    }
}

enum RunError {
    Unavailable(io::Error),
    Frontend(io::Error),
}

impl From<io::Error> for RunError {
    fn from(error: io::Error) -> Self {
        Self::Frontend(error)
    }
}

fn bounded_size(value: u32, fallback: i32, min: u32, max: u32) -> io::Result<i32> {
    match value {
        0 => Ok(fallback),
        value if (min..=max).contains(&value) => Ok(value as i32),
        _ => Err(io::Error::other("unsupported layer surface dimensions")),
    }
}

enum Options {
    Drun,
    Files,
    Menu(dmenu::Options),
}

fn parse(mut args: Vec<String>) -> io::Result<(Options, bool)> {
    let timings = args.first().is_some_and(|arg| arg == "--timings")
        || args.last().is_some_and(|arg| arg == "--timings")
            && !args.iter().any(|arg| arg == "-dmenu");
    if timings {
        let index = if args[0] == "--timings" {
            0
        } else {
            args.len() - 1
        };
        args.remove(index);
    }
    let options = match args.as_slice() {
        [] => Options::Drun,
        [show, mode] if show == "-show" && mode == "drun" => Options::Drun,
        [show, mode] if show == "-show" && mode == "files" => Options::Files,
        _ if args.iter().any(|arg| arg == "-dmenu") => Options::Menu(dmenu::Options::parse(&args)?),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected -show drun, -show files or -dmenu",
            ));
        }
    };
    Ok((options, timings))
}

fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect();
    if args.as_ref().is_ok_and(|args| args == &["--version"]) {
        println!("rofi-rs-native {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.as_ref().is_ok_and(|args| args == &["--help"]) {
        println!("Usage: rofi-rs-native [--timings] [-show drun|files | -dmenu [options]]");
        return ExitCode::SUCCESS;
    }
    if args
        .as_ref()
        .is_ok_and(|args| args == &["--profile-offscreen"])
    {
        return match run_offscreen() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("rofi-rs-native: {error}");
                ExitCode::from(2)
            }
        };
    }
    let parsed = args
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "arguments must be UTF-8"))
        .and_then(parse);
    let (options, timings) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("rofi-rs-native: {error}");
            return ExitCode::from(2);
        }
    };
    let menu = matches!(options, Options::Menu(_));
    match run(options, timings) {
        Ok(accepted) if accepted || !menu => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(RunError::Unavailable(error)) => {
            eprintln!("rofi-rs-native: Wayland startup unavailable: {error}");
            ExitCode::from(78)
        }
        Err(RunError::Frontend(error)) => {
            eprintln!("rofi-rs-native: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_extended_graphemes_and_rejects_split_ime_deletions() {
        let mut query = Query::default();
        assert!(query.insert("é👩\u{200d}💻漢"));
        assert!(query.step(-1));
        assert!(!query.delete(1, 0));
        assert!(query.backspace());
        assert_eq!(query.text, "é漢");
        assert_eq!(query.cursor, 2);
        assert!(query.delete(2, 0));
        assert_eq!(query.text, "漢");
    }

    #[test]
    fn bounds_surrounding_text_without_splitting_utf8() {
        let mut query = Query::default();
        assert!(query.insert(&"β".repeat(3000)));
        assert_eq!(query.text.len(), QUERY_BYTES);
        assert!(!query.insert("z"));
        assert!(query.backspace());
        assert!(query.insert("z"));
        assert!(query.text.ends_with('z'));
    }

    #[test]
    fn buffer_slots_wait_for_their_exact_release() {
        let mut buffers = Buffers::default();
        for expected in 0..3 {
            let slot = buffers.free().unwrap();
            assert_eq!(slot, expected);
            buffers.0[slot].busy = true;
        }
        assert_eq!(buffers.free(), None);
        assert!(buffers.release(3).is_err());
        buffers.release(2).unwrap();
        assert_eq!(buffers.free(), Some(2));
        assert!(buffers.release(2).is_err());
    }

    #[test]
    fn paints_unicode_catalog_to_a_shared_image_without_gtk() {
        let root = env::temp_dir().join(format!("rofi-native-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("unicode.desktop"),
            "[Desktop Entry]\nType=Application\nName=Éditeur 日本語\nExec=/usr/bin/true\n",
        )
        .unwrap();
        let settings = CatalogSettings {
            roots: vec![root.clone()],
            desktop: None,
            cache: root.clone(),
        };
        let catalog = Catalog::load(&settings);
        std::fs::remove_dir_all(&root).unwrap();
        let mut results = Results::default();
        results.replace(catalog.rank("éd"));
        assert_eq!(results.selected(), Some(0));
        let mut image = Image::new(WIDTH, HEIGHT).unwrap();
        Painter::new()
            .unwrap()
            .paint(
                image.pixels(),
                WIDTH,
                HEIGHT,
                120,
                View {
                    text: "é",
                    cursor: Some(2),
                    rows: Rows::Applications(&catalog),
                    hint: "Cerca applicazioni",
                    prompt: None,
                    results: &results,
                    status: None,
                },
            )
            .unwrap();
        let pixels = image.pixels();
        assert_eq!(&pixels[..4], &[0, 0, 0, 0]);
        assert!(
            pixels
                .chunks_exact(4)
                .any(|pixel| u32::from_ne_bytes(pixel.try_into().unwrap()) == 0xffe3e2e2)
        );
    }
}
