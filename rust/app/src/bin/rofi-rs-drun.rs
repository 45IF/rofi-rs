#[path = "wayland/ffi.rs"]
mod ffi;
#[path = "wayland/theme.rs"]
mod theme;

use ffi::*;
use rofi_rs::file_search::{self, DEBOUNCE_MS, FileMatch, Query, Worker};
use rofi_rs::{
    Catalog, CatalogSettings,
    instance::{Endpoint, Instance},
    profile,
    results::{PAGE_ROWS, Results},
};
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_int, c_uint, c_ulong},
    io::{self, Write},
    mem,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::fs::MetadataExt,
    path::Path,
    process::ExitCode,
    ptr::null_mut,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Instant,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Drun,
    Files,
}

impl Mode {
    fn placeholder(self) -> &'static CStr {
        match self {
            Self::Drun => c"Cerca applicazioni",
            Self::Files => c"Cerca file e cartelle",
        }
    }
}

struct Row {
    name: String,
    parent: Option<String>,
    icon: Option<String>,
}

struct ResultsArea {
    overlay: Object,
    spacer: Object,
    content: Object,
    fixed_drun: bool,
}

impl ResultsArea {
    fn set_mode(&self, window: Object, mode: Mode) {
        let files = mode == Mode::Files;
        let fixed = !files && self.fixed_drun;
        // SAFETY: all three widgets are part of the window and accessed on the GTK thread.
        // In files mode a fixed area fits six two-line rows. Changes to labels or row
        // visibility are laid out inside that area without resizing the layer surface.
        unsafe {
            gtk_window_set_default_size(
                window,
                420,
                if files {
                    360
                } else if fixed {
                    318
                } else {
                    285
                },
            );
            gtk_widget_set_size_request(self.spacer, -1, if files { 288 } else { -1 });
            gtk_widget_set_vexpand(self.overlay, i32::from(fixed));
            gtk_overlay_set_measure_overlay(
                self.overlay,
                self.content,
                i32::from(!files && !fixed),
            );
            gtk_overlay_set_clip_overlay(self.overlay, self.content, i32::from(files));
        }
    }
}

#[derive(Default)]
struct FileSearch {
    rows: Vec<FileMatch>,
    worker: Option<Worker>,
    debounce: Option<c_uint>,
    poll: Option<c_uint>,
    entered: Option<Instant>,
    generation: u64,
    message: String,
}

struct Slot {
    button: Object,
    label: Object,
    parent: Object,
    image: Object,
    app: Cell<Option<usize>>,
    file_icon: Cell<Option<FileIcon>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIcon {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<std::fs::Metadata> for FileIcon {
    fn from(file: std::fs::Metadata) -> Self {
        Self {
            device: file.dev(),
            inode: file.ino(),
            size: file.len(),
            modified: (file.mtime(), file.mtime_nsec()),
            changed: (file.ctime(), file.ctime_nsec()),
        }
    }
}

struct Refresh {
    result: Receiver<(Catalog, String)>,
    source: c_uint,
}

struct CatalogJob {
    ready: OwnedFd,
    result: Receiver<Catalog>,
}

impl CatalogJob {
    fn start(settings: CatalogSettings) -> io::Result<Self> {
        // SAFETY: eventfd returns an owned descriptor on success.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let ready = unsafe { OwnedFd::from_raw_fd(fd) };
        let notify = ready.try_clone()?;
        let (send, result) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("desktop-catalog".into())
            .spawn(move || {
                if let Ok(catalog) = std::panic::catch_unwind(|| Catalog::load(&settings)) {
                    let _ = send.send(catalog);
                }
                drop(send);
                let value = 1u64;
                // SAFETY: eventfd requires a pointer to eight readable bytes.
                unsafe { libc::write(notify.as_raw_fd(), (&raw const value).cast(), 8) };
            })?;
        Ok(Self { ready, result })
    }
}

struct Ui {
    mode: Cell<Mode>,
    catalog: RefCell<Option<Catalog>>,
    initial_catalog: RefCell<Option<CatalogJob>>,
    initial_source: Cell<Option<c_uint>>,
    settings: Option<CatalogSettings>,
    files: RefCell<FileSearch>,
    files_instance: Option<Instance>,
    window: Object,
    entry: Object,
    provider: Object,
    stylesheet: RefCell<String>,
    refresh: RefCell<Option<Refresh>>,
    instance: Option<Instance>,
    main_loop: Object,
    results_area: ResultsArea,
    slots: [Slot; PAGE_ROWS],
    icon_theme: Object,
    share_file_icons: bool,
    status: Object,
    results: RefCell<Results>,
    launch_error: RefCell<Option<String>>,
    timing: Option<Instant>,
    launch_env_remove: &'static [&'static CStr],
    reported: Cell<bool>,
    clock_handlers: RefCell<Option<(Object, Vec<c_ulong>)>>,
}

impl Ui {
    fn filter(&self, query: &str) {
        self.launch_error.borrow_mut().take();
        let rows = match self.mode.get() {
            Mode::Drun => self
                .catalog
                .borrow()
                .as_ref()
                .map_or_else(Vec::new, |catalog| catalog.rank(query)),
            Mode::Files => {
                self.schedule_file_search(!query.trim().is_empty());
                Vec::new()
            }
        };
        profile::event("rank-complete");
        self.results.borrow_mut().replace(rows);
        self.render();
    }

    fn row(&self, index: usize) -> Option<Row> {
        match self.mode.get() {
            Mode::Drun => {
                let catalog = self.catalog.borrow();
                let catalog = catalog.as_ref()?;
                let app = catalog.apps().get(index)?;
                Some(Row {
                    name: app.name.clone(),
                    parent: None,
                    icon: app.icon.clone(),
                })
            }
            Mode::Files => {
                let files = self.files.borrow();
                let item = files.rows.get(index)?;
                let name = item.path.file_name().unwrap_or(item.path.as_os_str());
                let parent = item.path.parent().unwrap_or(Path::new("/"));
                Some(Row {
                    name: name.to_string_lossy().into_owned(),
                    parent: Some(parent.to_string_lossy().into_owned()),
                    icon: Some(item.icon.to_owned()),
                })
            }
        }
    }

    fn cancel_file_search(&self) {
        let mut files = self.files.borrow_mut();
        files.generation = files.generation.wrapping_add(1);
        if let Some(worker) = &files.worker {
            worker.invalidate(files.generation);
        }
        // SAFETY: both sources are registered and removed on the GTK thread.
        unsafe {
            for source in [files.debounce.take(), files.poll.take()]
                .into_iter()
                .flatten()
            {
                g_source_remove(source);
            }
        }
        files.rows.clear();
        files.entered = None;
    }

    fn schedule_file_search(&self, nonempty: bool) {
        self.cancel_file_search();
        let mut files = self.files.borrow_mut();
        files.message = if nonempty {
            "Ricerca in corso…"
        } else {
            "Digita per cercare"
        }
        .into();
        if nonempty {
            files.entered = Some(Instant::now());
            let data = std::ptr::from_ref(self).cast_mut().cast();
            // SAFETY: callbacks run on the GTK thread and are removed before Ui is dropped.
            files.debounce = Some(unsafe {
                g_timeout_add_full(PRIORITY_LOW, DEBOUNCE_MS, begin_file_search, data, None)
            });
        }
    }

    fn clear_slot_cache(&self) {
        for slot in &self.slots {
            slot.app.set(None);
        }
    }

    fn advance(&self, amount: isize, wrap: bool) {
        self.results.borrow_mut().move_by(amount, wrap);
        self.render();
    }

    fn render(&self) {
        let results = self.results.borrow();
        for (index, slot) in self.slots.iter().enumerate() {
            let visible = results.visible(index);
            // SAFETY: slot widgets are children of the live window, on the GTK thread.
            unsafe {
                gtk_widget_set_visible(slot.button, i32::from(visible.is_some()));
                let Some((row, selected)) = visible else {
                    continue;
                };
                if slot.app.replace(Some(row)) != Some(row)
                    && let Some(row) = self.row(row)
                {
                    gtk_label_set_single_line_mode(slot.label, i32::from(row.parent.is_some()));
                    gtk_label_set_text(slot.label, label_text(&row.name).as_ptr());
                    gtk_widget_set_visible(slot.parent, i32::from(row.parent.is_some()));
                    if let Some(parent) = row.parent {
                        gtk_label_set_text(slot.parent, label_text(&parent).as_ptr());
                    }
                    self.set_icon(slot, row.icon.as_deref());
                }
                if selected {
                    gtk_widget_add_css_class(slot.button, c"rofi_rs-selected".as_ptr());
                } else {
                    gtk_widget_remove_css_class(slot.button, c"rofi_rs-selected".as_ptr());
                }
            }
        }
        let error = self.launch_error.borrow();
        let files = self.files.borrow();
        let message = error.as_deref().or_else(|| {
            results
                .selected()
                .is_none()
                .then_some(match self.mode.get() {
                    Mode::Drun if self.initial_catalog.borrow().is_some() => {
                        "Caricamento applicazioni…"
                    }
                    Mode::Drun => "Nessuna applicazione trovata",
                    Mode::Files => &files.message,
                })
        });
        // SAFETY: status belongs to the window and GtkLabel copies the text.
        unsafe {
            gtk_widget_set_visible(self.status, i32::from(message.is_some()));
            if let Some(message) = message {
                gtk_label_set_text(self.status, label_text(message).as_ptr());
            }
        }
        profile::event("render-updated");
    }

    fn set_icon(&self, slot: &Slot, icon: Option<&str>) {
        let image = slot.image;
        // SAFETY: image and theme belong to the live window and display. GTK copies icon names
        // and paths passed here. A valid absolute path takes precedence over a theme lookup.
        unsafe {
            if let Some((name, icon)) =
                icon.and_then(|name| CString::new(name).ok().map(|icon| (name, icon)))
            {
                let path = Path::new(name);
                if path.is_absolute()
                    && let Ok(metadata) = path.metadata()
                    && metadata.is_file()
                {
                    let key = FileIcon::from(metadata);
                    if self.share_file_icons
                        && let Some(previous) = self
                            .slots
                            .iter()
                            .find(|other| other.file_icon.get() == Some(key))
                    {
                        if previous.image != image {
                            let paintable = gtk_image_get_paintable(previous.image);
                            gtk_image_set_from_paintable(image, paintable);
                            slot.file_icon.set(Some(key));
                        }
                        profile::event("file-icon-reused");
                        return;
                    }
                    profile::event("file-icon-start");
                    gtk_image_set_from_file(image, icon.as_ptr());
                    profile::event("file-icon-end");
                    slot.file_icon.set(
                        (self.share_file_icons && !gtk_image_get_paintable(image).is_null())
                            .then_some(key),
                    );
                    return;
                }
                slot.file_icon.set(None);
                profile::event("theme-icon-start");
                let exists = gtk_icon_theme_has_icon(self.icon_theme, icon.as_ptr()) != 0;
                profile::event("theme-icon-end");
                if exists {
                    gtk_image_set_from_icon_name(image, icon.as_ptr());
                    return;
                }
            }
            slot.file_icon.set(None);
            let fallback = match self.mode.get() {
                Mode::Drun => c"application-x-executable-symbolic",
                Mode::Files => c"text-x-generic",
            };
            gtk_image_set_from_icon_name(image, fallback.as_ptr());
        }
    }

    fn activate(&self, row: usize) {
        let launch = match self.mode.get() {
            Mode::Drun => {
                let catalog = self.catalog.borrow();
                let Some(catalog) = catalog.as_ref() else {
                    return;
                };
                catalog.launch_without_env(row, self.launch_env_remove)
            }
            Mode::Files => {
                let files = self.files.borrow();
                let Some(item) = files.rows.get(row) else {
                    return;
                };
                file_search::open(&item.path, self.launch_env_remove).map(|()| None)
            }
        };
        match launch {
            Ok(warning) => {
                if let Some(error) = warning {
                    let _ = writeln!(io::stderr().lock(), "cronologia: {error}");
                }
                self.dismiss();
            }
            Err(error) => {
                let action = match self.mode.get() {
                    Mode::Drun => "Impossibile avviare l'applicazione",
                    Mode::Files => "Impossibile aprire il file",
                };
                self.launch_error
                    .replace(Some(format!("{action} · {error}")));
                self.render();
            }
        }
    }

    fn present(&self) {
        profile::event("present-call");
        // SAFETY: both widgets belong to the window and callbacks run on the GTK thread.
        unsafe {
            gtk_window_set_focus(self.window, self.entry);
            gtk_window_present(self.window);
        }
        report_timing(self.timing, "present-returned");
        profile::event("present-returned");
    }

    fn reset_input(&self) {
        // SAFETY: the editable belongs to this GTK thread and remains valid hidden.
        unsafe {
            if CStr::from_ptr(gtk_editable_get_text(self.entry))
                .to_bytes()
                .is_empty()
            {
                self.filter("");
            } else {
                // The changed handler prepares the default results.
                gtk_editable_set_text(self.entry, c"".as_ptr());
            }
        }
    }

    fn dismiss(&self) {
        if self.instance.is_some() {
            // SAFETY: the window and editable belong to this GTK thread.
            unsafe { gtk_widget_set_visible(self.window, 0) };
            self.reset_input();
        } else {
            self.quit();
        }
    }

    fn toggle(&self, mode: Mode) {
        // SAFETY: the window remains live while the instance sources are registered.
        if self.mode.get() == mode && unsafe { gtk_widget_get_visible(self.window) } != 0 {
            self.dismiss();
            return;
        }
        if self.mode.replace(mode) != mode {
            self.cancel_file_search();
            self.clear_slot_cache();
            self.results_area.set_mode(self.window, mode);
            // SAFETY: entry is a live GtkEntry, and each placeholder is static.
            unsafe { gtk_entry_set_placeholder_text(self.entry, mode.placeholder().as_ptr()) };
            self.reset_input();
        }
        self.present();
        if mode == Mode::Drun {
            self.refresh_in_background();
        }
    }

    fn refresh_in_background(&self) {
        if self.refresh.borrow().is_some() {
            return;
        }
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let (send, result) = mpsc::sync_channel(1);
        if thread::Builder::new()
            .spawn(move || {
                let _ = send.send((Catalog::load(&settings), theme::stylesheet()));
            })
            .is_err()
        {
            return;
        }
        let data = std::ptr::from_ref(self).cast_mut().cast();
        // SAFETY: callbacks run at low priority on the GTK thread and the source is removed
        // before Ui is dropped. Window mapping and input dispatch take precedence.
        let source = unsafe { g_timeout_add_full(PRIORITY_LOW, 16, finish_refresh, data, None) };
        self.refresh.replace(Some(Refresh { result, source }));
    }

    fn apply_refresh(&self, catalog: Catalog, css: String) {
        if *self.stylesheet.borrow() != css {
            // SAFETY: GTK takes a copy and the display still owns the CSS provider.
            unsafe { gtk_css_provider_load_from_string(self.provider, label_text(&css).as_ptr()) };
            self.stylesheet.replace(css);
        }

        if self.mode.get() != Mode::Drun {
            self.catalog.replace(Some(catalog));
            return;
        }
        let keep = {
            let current = self.catalog.borrow();
            if current
                .as_ref()
                .is_some_and(|current| current.same_entries(&catalog))
            {
                return;
            }
            current.as_ref().and_then(|current| {
                self.results.borrow().navigated().and_then(|row| {
                    let id = &current.apps()[row].id;
                    catalog.apps().iter().position(|app| &app.id == id)
                })
            })
        };
        // SAFETY: the editable belongs to the window and this code does not change its text.
        let query = unsafe { CStr::from_ptr(gtk_editable_get_text(self.entry)) };
        let rows = catalog.rank(query.to_str().unwrap_or(""));
        self.results.borrow_mut().refresh(rows, keep);
        self.catalog.replace(Some(catalog));
        self.clear_slot_cache();
        self.render();
    }

    fn quit(&self) {
        // SAFETY: main_loop remains owned for the lifetime of Ui.
        unsafe { g_main_loop_quit(self.main_loop) };
    }
}

fn label_text(value: &str) -> CString {
    CString::new(value.replace('\0', "�")).unwrap_or_default()
}

fn callback_ui(data: Object) -> &'static Ui {
    // SAFETY: GTK only invokes these callbacks with the stable Ui pointer from run(), which remains
    // live until the window and any separately referenced signal handlers are destroyed.
    unsafe { &*data.cast::<Ui>() }
}

extern "C" fn changed(entry: Object, data: Object) {
    profile::event("entry-changed");
    // SAFETY: GtkEditable provides borrowed UTF-8 valid until the next text mutation.
    let text = unsafe { CStr::from_ptr(gtk_editable_get_text(entry)) };
    if let Ok(query) = text.to_str() {
        callback_ui(data).filter(query);
    }
}

extern "C" fn enter(_: Object, data: Object) {
    let ui = callback_ui(data);
    let selected = ui.results.borrow().selected();
    if let Some(row) = selected {
        ui.activate(row);
    }
}

extern "C" fn clicked(button: Object, data: Object) {
    let ui = callback_ui(data);
    if let Some(row) = ui
        .slots
        .iter()
        .find(|slot| slot.button == button)
        .and_then(|slot| slot.app.get())
    {
        ui.activate(row);
    }
}

extern "C" fn unmapped(_: Object, data: Object) {
    let ui = callback_ui(data);
    if ui.instance.is_none() {
        ui.quit();
    }
}

extern "C" fn finish_refresh(data: Object) -> c_int {
    let ui = callback_ui(data);
    let result = match ui.refresh.borrow().as_ref() {
        Some(refresh) => refresh.result.try_recv(),
        None => return 0,
    };
    match result {
        Err(TryRecvError::Empty) => 1,
        update => {
            ui.refresh.borrow_mut().take();
            if let Ok((catalog, css)) = update {
                ui.apply_refresh(catalog, css);
            }
            0
        }
    }
}

extern "C" fn begin_file_search(data: Object) -> c_int {
    let ui = callback_ui(data);
    let mut files = ui.files.borrow_mut();
    files.debounce.take();
    let Some(entered) = files.entered.take() else {
        return 0;
    };
    // SAFETY: this reads the current text on the GTK thread, before it can change again.
    let text = unsafe { CStr::from_ptr(gtk_editable_get_text(ui.entry)) };
    let query = Query {
        generation: files.generation,
        text: text.to_string_lossy().trim().to_owned(),
        entered,
        submitted: Instant::now(),
    };
    let submit = (|| {
        if files.worker.is_none() {
            files.worker = Some(Worker::start()?);
        }
        files
            .worker
            .as_ref()
            .ok_or_else(|| io::Error::other("ricerca non disponibile"))?
            .submit(query)
    })();
    match submit {
        Ok(()) => {
            // SAFETY: the source is removed on input changes and before Ui is dropped.
            files.poll = Some(unsafe {
                g_timeout_add_full(PRIORITY_LOW, 8, finish_file_search, data, None)
            });
        }
        Err(error) => {
            files.message = format!("Ricerca file: {error}");
            drop(files);
            ui.render();
        }
    }
    0
}

extern "C" fn finish_file_search(data: Object) -> c_int {
    let ui = callback_ui(data);
    let mut files = ui.files.borrow_mut();
    let reply = loop {
        let Some(worker) = &files.worker else {
            return 0;
        };
        match worker.replies.try_recv() {
            Ok(reply) if reply.query.generation == files.generation => break Some(reply),
            Ok(_) => {}
            Err(TryRecvError::Empty) => return 1,
            Err(TryRecvError::Disconnected) => break None,
        }
    };
    files.poll.take();
    let timing = reply.map(|reply| {
        match reply.result {
            Ok(rows) => {
                files.rows = rows;
                files.message = "Nessun file trovato".into();
            }
            Err(error) => files.message = format!("Ricerca file: {error}"),
        }
        (reply.query, reply.search)
    });
    if timing.is_none() {
        files.message = "Ricerca file interrotta".into();
    }
    let count = files.rows.len();
    drop(files);
    ui.results.borrow_mut().replace((0..count).collect());
    ui.clear_slot_cache();
    ui.render();
    if ui.timing.is_some()
        && let Some((query, search)) = timing
    {
        let _ = writeln!(
            io::stderr().lock(),
            "rofi_rs files debounce={:.3} ms search={:.3} ms input-to-results={:.3} ms count={count}",
            query.submitted.duration_since(query.entered).as_secs_f64() * 1000.0,
            search.as_secs_f64() * 1000.0,
            query.entered.elapsed().as_secs_f64() * 1000.0,
        );
    }
    0
}

extern "C" fn watch_instance(fd: c_int, _: c_uint, data: Object) -> c_int {
    let ui = callback_ui(data);
    let (mode, instance) = if ui
        .files_instance
        .as_ref()
        .is_some_and(|instance| instance.fd() == fd)
    {
        (Mode::Files, ui.files_instance.as_ref())
    } else {
        (Mode::Drun, ui.instance.as_ref())
    };
    if let Some(instance) = instance {
        match instance.pending() {
            Ok(count) if count % 2 == 1 => ui.toggle(mode),
            Ok(_) => {}
            Err(error) => {
                let _ = writeln!(io::stderr().lock(), "rofi-rs-drun: {error}");
                ui.quit();
            }
        }
    }
    1
}

extern "C" fn close(_: Object, data: Object) -> c_int {
    callback_ui(data).dismiss();
    1
}

extern "C" fn key(_: Object, key: c_uint, _: c_uint, _: c_uint, data: Object) -> c_int {
    profile::event("gtk-key-pressed");
    let ui = callback_ui(data);
    // Keysyms are from gdkkeysyms.h. Printable keys and Return go to GtkEntry and its IME.
    match key {
        0xff1b => ui.dismiss(),
        0xff52 | 0xff97 => ui.advance(-1, true),
        0xff54 | 0xff99 => ui.advance(1, true),
        0xff55 | 0xff9a => ui.advance(-(PAGE_ROWS as isize), false),
        0xff56 | 0xff9b => ui.advance(PAGE_ROWS as isize, false),
        _ => return 0,
    }
    1
}

extern "C" fn scroll(_: Object, _: f64, dy: f64, data: Object) -> c_int {
    if dy == 0.0 {
        return 0;
    }
    callback_ui(data).advance(if dy.is_sign_positive() { 1 } else { -1 }, false);
    1
}

extern "C" fn map(window: Object, data: Object) {
    let ui = callback_ui(data);
    profile::event("window-mapped");
    if ui.clock_handlers.borrow().is_some() {
        return;
    }
    // SAFETY: map is emitted for the realized GtkWindow. Keep a reference to the frame clock
    // until its after-paint handler is disconnected at the end of run().
    unsafe {
        let clock = gtk_widget_get_frame_clock(window);
        if !clock.is_null() {
            g_object_ref(clock);
            let connect = |signal: &CStr, callback: ActionSignal| {
                g_signal_connect_data(
                    clock,
                    signal.as_ptr(),
                    mem::transmute::<ActionSignal, unsafe extern "C" fn()>(callback),
                    data,
                    None,
                    0,
                )
            };
            let mut handlers = vec![connect(c"after-paint", painted)];
            if profile::enabled() {
                handlers.extend([
                    connect(c"update", frame_update),
                    connect(c"layout", frame_layout),
                    connect(c"paint", frame_paint),
                ]);
            }
            ui.clock_handlers.replace(Some((clock, handlers)));
        }
    }
}

extern "C" fn painted(_: Object, data: Object) {
    profile::event("gtk-after-paint");
    let ui = callback_ui(data);
    if !ui.reported.replace(true)
        && let Some(start) = ui.timing
    {
        report_timing(Some(start), "first-frame");
    }
}

extern "C" fn frame_update(_: Object, _: Object) {
    profile::event("gtk-update");
}
extern "C" fn frame_layout(_: Object, _: Object) {
    profile::event("gtk-layout");
}
extern "C" fn frame_paint(_: Object, _: Object) {
    profile::event("gtk-paint");
}

extern "C" fn initial_catalog_ready(_: c_int, _: c_uint, data: Object) -> c_int {
    let ui = callback_ui(data);
    ui.initial_source.set(None);
    let Some(job) = ui.initial_catalog.borrow_mut().take() else {
        return 0;
    };
    if let Ok(catalog) = job.result.try_recv() {
        ui.catalog.replace(Some(catalog));
        profile::event("catalog-published");
        // SAFETY: the editable is live and ranking does not modify its text.
        let query = unsafe { CStr::from_ptr(gtk_editable_get_text(ui.entry)) };
        ui.filter(query.to_str().unwrap_or(""));
    } else {
        ui.launch_error
            .replace(Some("Impossibile preparare il catalogo".into()));
        ui.render();
    }
    0
}

fn report_timing(start: Option<Instant>, stage: &str) {
    if let Some(start) = start {
        let _ = writeln!(
            io::stderr().lock(),
            "rofi_rs {stage} {:.3} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn init(timing: Option<Instant>) -> io::Result<()> {
    profile::event("gtk-init-start");
    // SAFETY: initialization runs once on the main thread, before creating GTK objects.
    unsafe {
        gdk_set_allowed_backends(c"wayland".as_ptr());
        if gtk_init_check() == 0 {
            return Err(io::Error::other("sessione Wayland non raggiungibile"));
        }
        report_timing(timing, "gtk-ready");
        profile::event("gtk-init-end");
        if gtk_layer_is_supported() == 0 {
            return Err(io::Error::other(
                "il compositor non supporta il protocollo layer shell",
            ));
        }
    }
    Ok(())
}

fn run(
    timing: Option<Instant>,
    launch_env_remove: &'static [&'static CStr],
    instance: Option<Instance>,
    show_on_start: bool,
    mode: Mode,
) -> io::Result<()> {
    let one_shot = instance.is_none();
    profile::event("settings-start");
    let settings = (mode == Mode::Drun)
        .then(CatalogSettings::from_env)
        .transpose()?;
    profile::event("settings-end");
    let files_instance = instance.as_ref().and_then(|_| {
        Endpoint::files_from_env()
            .and_then(|endpoint| endpoint.listen())
            .unwrap_or_else(|error| {
                eprintln!("rofi-rs files: {error}");
                None
            })
    });
    let early = instance.is_none()
        && std::env::var_os("ROFI_RS_EARLY_CATALOG").is_some_and(|flag| flag == "1");
    let initial_job = if early {
        settings.clone().map(CatalogJob::start).transpose()?
    } else {
        None
    };
    init(timing)?;
    profile::event("layer-shell-ready");
    report_timing(timing, "layer-shell-ready");
    thread::scope(|scope| {
        let initial_settings = if early { None } else { settings.clone() };
        let catalog =
            initial_settings.map(|settings| scope.spawn(move || Catalog::load(&settings)));
        // SAFETY: GTK is initialized on the main thread. Objects returned by GTK constructors
        // are used according to their concrete types. Widgets and controllers are owned by the
        // parent tree, the window is destroyed here, and our main loop reference is released.
        unsafe {
            let window = gtk_window_new();
            gtk_window_set_decorated(window, 0);
            gtk_window_set_resizable(window, 0);
            gtk_widget_add_css_class(window, c"rofi_rs-surface".as_ptr());
            gtk_layer_init_for_window(window);
            gtk_layer_set_namespace(window, c"rofi".as_ptr());
            gtk_layer_set_layer(window, OVERLAY);
            gtk_layer_set_keyboard_mode(window, KEYBOARD_EXCLUSIVE);
            gtk_layer_set_exclusive_zone(window, -1);
            gtk_layer_set_respect_close(window, 1);
            profile::event("window-properties-ready");

            let display = gtk_widget_get_display(window);
            let provider = gtk_css_provider_new();
            profile::event("theme-read-start");
            let stylesheet = theme::stylesheet();
            profile::event("theme-read-end");
            gtk_css_provider_load_from_string(provider, label_text(&stylesheet).as_ptr());
            profile::event("css-parse-end");
            gtk_style_context_add_provider_for_display(
                display,
                provider,
                STYLE_PRIORITY_APPLICATION,
            );
            g_object_unref(provider);

            // An unanchored layer surface is centered by the compositor at its own size.
            let panel = gtk_box_new(VERTICAL, 5);
            gtk_widget_add_css_class(panel, c"rofi_rs-panel".as_ptr());
            gtk_window_set_child(window, panel);

            let entry = gtk_entry_new();
            gtk_widget_add_css_class(entry, c"rofi_rs-query".as_ptr());
            gtk_entry_set_placeholder_text(entry, mode.placeholder().as_ptr());
            gtk_box_append(panel, entry);

            let results_area = ResultsArea {
                overlay: gtk_overlay_new(),
                spacer: gtk_box_new(VERTICAL, 0),
                content: gtk_box_new(VERTICAL, 5),
                fixed_drun: instance.is_none()
                    && std::env::var_os("ROFI_RS_BENCH_FIXED_GEOMETRY")
                        .is_some_and(|flag| flag == "1"),
            };
            gtk_overlay_set_child(results_area.overlay, results_area.spacer);
            gtk_overlay_add_overlay(results_area.overlay, results_area.content);
            gtk_box_append(panel, results_area.overlay);
            results_area.set_mode(window, mode);

            let slots = std::array::from_fn(|_| {
                let button = gtk_button_new();
                gtk_widget_add_css_class(button, c"rofi_rs-result".as_ptr());
                gtk_widget_set_focusable(button, 0);
                let row = gtk_box_new(HORIZONTAL, 12);
                let image = gtk_image_new();
                gtk_image_set_pixel_size(image, 26);
                gtk_widget_set_size_request(image, 26, -1);
                let label = gtk_label_new(null_mut());
                gtk_label_set_xalign(label, 0.0);
                gtk_label_set_ellipsize(label, ELLIPSIZE_END);
                gtk_label_set_max_width_chars(label, 35);
                let parent = gtk_label_new(null_mut());
                gtk_label_set_xalign(parent, 0.0);
                gtk_label_set_ellipsize(parent, ELLIPSIZE_END);
                gtk_label_set_max_width_chars(parent, 42);
                gtk_label_set_single_line_mode(parent, 1);
                gtk_widget_set_visible(parent, 0);
                gtk_widget_add_css_class(parent, c"rofi_rs-path".as_ptr());
                let details = gtk_box_new(VERTICAL, 0);
                gtk_widget_set_hexpand(details, 1);
                gtk_box_append(details, label);
                gtk_box_append(details, parent);
                gtk_box_append(row, image);
                gtk_box_append(row, details);
                gtk_button_set_child(button, row);
                gtk_box_append(results_area.content, button);
                Slot {
                    button,
                    image,
                    label,
                    parent,
                    app: Cell::new(None),
                    file_icon: Cell::new(None),
                }
            });

            let status = gtk_label_new(null_mut());
            gtk_label_set_ellipsize(status, ELLIPSIZE_END);
            gtk_label_set_max_width_chars(status, 45);
            gtk_widget_add_css_class(status, c"rofi_rs-status".as_ptr());
            gtk_box_append(results_area.content, status);

            profile::event("widgets-ready");
            let Ok(mut catalog) = catalog.map(thread::ScopedJoinHandle::join).transpose() else {
                gtk_window_destroy(window);
                return Err(io::Error::other("impossibile preparare il catalogo"));
            };
            let mut initial_job = initial_job;
            if let Some(job) = &initial_job {
                match job.result.try_recv() {
                    Ok(loaded) => {
                        catalog = Some(loaded);
                        initial_job = None;
                    }
                    Err(TryRecvError::Disconnected) => {
                        gtk_window_destroy(window);
                        return Err(io::Error::other("impossibile preparare il catalogo"));
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            if catalog.is_some() {
                profile::event("catalog-published");
            }
            report_timing(
                timing,
                if mode == Mode::Drun {
                    "catalog-and-widgets-ready"
                } else {
                    "widgets-ready"
                },
            );
            let main_loop = g_main_loop_new(null_mut(), 0);
            let ui = Box::new(Ui {
                mode: Cell::new(mode),
                catalog: RefCell::new(catalog),
                initial_catalog: RefCell::new(initial_job),
                initial_source: Cell::new(None),
                settings,
                files: RefCell::default(),
                files_instance,
                window,
                entry,
                provider,
                stylesheet: RefCell::new(stylesheet),
                refresh: RefCell::default(),
                instance,
                main_loop,
                results_area,
                slots,
                status,
                icon_theme: gtk_icon_theme_get_for_display(display),
                share_file_icons: mode == Mode::Drun
                    && one_shot
                    && std::env::var_os("ROFI_RS_SHARE_FILE_ICONS").is_some_and(|flag| flag == "1"),
                results: RefCell::default(),
                launch_error: RefCell::default(),
                timing,
                launch_env_remove,
                reported: Cell::new(false),
                clock_handlers: RefCell::new(None),
            });
            let data = std::ptr::from_ref(ui.as_ref()).cast_mut().cast();
            let connect = |widget, signal: &CStr, callback: ActionSignal| {
                g_signal_connect_data(
                    widget,
                    signal.as_ptr(),
                    mem::transmute::<ActionSignal, unsafe extern "C" fn()>(callback),
                    data,
                    None,
                    0,
                )
            };
            connect(entry, c"changed", changed);
            connect(entry, c"activate", enter);
            connect(window, c"unmap", unmapped);
            if timing.is_some() || profile::enabled() {
                connect(window, c"map", map);
            }
            for slot in &ui.slots {
                connect(slot.button, c"clicked", clicked);
            }

            let keyboard = gtk_event_controller_key_new();
            gtk_event_controller_set_propagation_phase(keyboard, PHASE_CAPTURE);
            g_signal_connect_data(
                keyboard,
                c"key-pressed".as_ptr(),
                mem::transmute::<KeySignal, unsafe extern "C" fn()>(key),
                data,
                None,
                0,
            );
            gtk_widget_add_controller(window, keyboard);

            let wheel = gtk_event_controller_scroll_new(VERTICAL_DISCRETE);
            g_signal_connect_data(
                wheel,
                c"scroll".as_ptr(),
                mem::transmute::<ScrollSignal, unsafe extern "C" fn()>(scroll),
                data,
                None,
                0,
            );
            gtk_widget_add_controller(panel, wheel);

            g_signal_connect_data(
                window,
                c"close-request".as_ptr(),
                mem::transmute::<CloseSignal, unsafe extern "C" fn()>(close),
                data,
                None,
                0,
            );
            ui.filter("");
            gtk_window_set_focus(window, entry);
            report_timing(timing, "icons-and-results-ready");
            profile::event("realize-start");
            gtk_widget_realize(window);
            profile::event("realize-end");
            report_timing(timing, "window-realized");
            let mut natural = Requisition::default();
            gtk_widget_get_preferred_size(panel, null_mut(), &mut natural);
            profile::event("measure-end");
            report_timing(timing, "layout-prepared");
            let watches = [&ui.instance, &ui.files_instance].map(|instance| {
                instance
                    .as_ref()
                    .map(|instance| g_unix_fd_add(instance.fd(), IO_IN, watch_instance, data))
            });
            if show_on_start {
                ui.present();
            }
            if let Some(job) = ui.initial_catalog.borrow().as_ref() {
                ui.initial_source.set(Some(g_unix_fd_add(
                    job.ready.as_raw_fd(),
                    IO_IN,
                    initial_catalog_ready,
                    data,
                )));
            }
            g_main_loop_run(main_loop);
            for source in watches.into_iter().flatten() {
                g_source_remove(source);
            }
            ui.cancel_file_search();
            if let Some(refresh) = ui.refresh.borrow_mut().take() {
                g_source_remove(refresh.source);
            }
            if let Some(source) = ui.initial_source.take() {
                g_source_remove(source);
            }

            if let Some((clock, handlers)) = ui.clock_handlers.borrow_mut().take() {
                for handler in handlers {
                    g_signal_handler_disconnect(clock, handler);
                }
                g_object_unref(clock);
            }
            gtk_window_destroy(window);
            g_main_loop_unref(main_loop);
            if let Some(worker) = ui.files.borrow_mut().worker.take() {
                worker.shutdown();
            }
        }
        Ok(())
    })
}

fn resident(toggle: bool, launch_env_remove: &'static [&'static CStr]) -> io::Result<()> {
    let endpoint = Endpoint::from_env()?;
    if toggle && endpoint.toggle()? {
        return Ok(());
    }
    match endpoint.listen()? {
        Some(instance) => run(None, launch_env_remove, Some(instance), toggle, Mode::Drun),
        None if toggle => endpoint.wait_for_toggle(),
        None => Ok(()),
    }
}

fn main() -> ExitCode {
    profile::event("gui-main");
    let start = Instant::now();
    let mut args = std::env::args_os().skip(1).peekable();
    let launch_env_remove: &[&CStr] =
        if args.next_if(|flag| flag == "--launcher-renderer").is_some() {
            &[c"GSK_RENDERER"]
        } else {
            &[]
        };
    let mode = if args.next_if(|flag| flag == "--files-mode").is_some() {
        Mode::Files
    } else {
        Mode::Drun
    };
    let result = match (args.next(), args.next()) {
        (None, None) => run(None, launch_env_remove, None, true, mode),
        (Some(flag), None) if flag == "--timings" => {
            run(Some(start), launch_env_remove, None, true, mode)
        }
        (Some(flag), None) if mode == Mode::Drun && (flag == "--toggle" || flag == "--warm") => {
            resident(flag == "--toggle", launch_env_remove)
        }
        _ => Err(io::Error::other(
            "uso: rofi-rs-drun [--timings | --toggle | --warm]",
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rofi-rs-drun: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn catalog_job_publishes_before_signalling_readable() {
        let root = tempfile::tempdir().unwrap();
        let job = CatalogJob::start(CatalogSettings {
            roots: vec![],
            desktop: None,
            cache: root.path().to_owned(),
        })
        .unwrap();
        let mut poll = libc::pollfd {
            fd: job.ready.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll is writable and the job owns the descriptor.
        assert_eq!(unsafe { libc::poll(&raw mut poll, 1, 2000) }, 1);
        assert!(job.result.try_recv().unwrap().apps().is_empty());
    }
}
