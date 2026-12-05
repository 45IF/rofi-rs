use std::{
    fs, io,
    os::unix::fs::symlink,
    path::Path,
    process::{Command, Output},
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct Fixture(TempDir);

impl Fixture {
    fn new() -> Self {
        Self(TempDir::new().unwrap())
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let root = self.0.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_rofi-rs"));
        command
            .args(args)
            .env("XDG_DATA_HOME", root.join("user"))
            .env("XDG_DATA_DIRS", root.join("system"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env("XDG_CURRENT_DESKTOP", "Hyprland")
            .env("LC_ALL", "C.UTF-8")
            .env("LANGUAGE", "fr");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn results(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

fn application(name: &str) -> String {
    format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n")
}

fn eventually_exists(path: &Path) -> io::Result<()> {
    let start = Instant::now();
    while !path.exists() {
        if start.elapsed() > Duration::from_secs(3) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("missing {path:?}"),
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
fn discovers_masks_localizes_and_searches() {
    let fixture = Fixture::new();
    for (id, name) in [
        ("masked", "System Masked"),
        ("duplicate", "System Duplicate"),
        ("nested-editor", "System Nested"),
        ("broken", "System Fallback"),
        ("excluded", "System Excluded"),
    ] {
        fixture.write(
            &format!("system/applications/{id}.desktop"),
            &application(name),
        );
    }
    fixture.write(
        "user/applications/masked.desktop",
        &(application("Hidden") + "Hidden=true\n"),
    );
    fixture.write(
        "user/applications/excluded.desktop",
        &(application("Excluded") + "OnlyShowIn=GNOME;\n"),
    );
    fixture.write(
        "user/applications/duplicate.desktop",
        &application("Personal Duplicate"),
    );
    fixture.write(
        "user/applications/broken.desktop",
        &(application("Invalid") + "TryExec=/does-not-exist/rofi_rs\n"),
    );
    fixture.write(
        "user/applications/nested/editor.desktop",
        &(application("Default Editor") + "Name[fr]=Éditeur\nKeywords[fr]=traitement;texte;\n"),
    );
    fixture.write(
        "user/applications/.ignored.desktop",
        &application("Dot File"),
    );
    symlink("..", fixture.0.path().join("user/applications/nested/loop")).unwrap();
    symlink(
        "duplicate.desktop",
        fixture.0.path().join("user/applications/symlink.desktop"),
    )
    .unwrap();

    let list = fixture.results(&["--list"]);
    let mut rows: Vec<_> = list.lines().collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        [
            "broken.desktop\tSystem Fallback",
            "duplicate.desktop\tPersonal Duplicate",
            "nested-editor.desktop\tÉditeur",
            "symlink.desktop\tPersonal Duplicate",
        ]
    );
    assert_eq!(
        fixture.results(&["--search", "text éd"]),
        "nested-editor.desktop\tÉditeur\n"
    );

    fixture.write("user/applications/new.desktop", &application("New Entry"));
    assert_eq!(
        fixture.results(&["--search", "new entry"]),
        "new.desktop\tNew Entry\n"
    );
}

#[test]
fn launches_the_selected_file_and_imports_history() {
    let fixture = Fixture::new();
    let cwd = fixture.0.path().join("working directory");
    fs::create_dir(&cwd).unwrap();
    fixture.write(
        "system/applications/run.desktop",
        &application("System Run"),
    );
    fixture.write("user/applications/run.desktop", &format!(
        "[Desktop Entry]\nType=Application\nName=Rofi Rust Test\nExec=/usr/bin/touch \"marker with space\" %f %%\nPath={}\n",
        cwd.display()
    ));
    fixture.write(
        "user/applications/service.desktop",
        &format!(
            "[Desktop Entry]\nType=Service\nName=Service\nExec=/usr/bin/touch %c %F\nPath={}\n",
            cwd.display()
        ),
    );
    fixture.write("user/applications/first.desktop", &application("AAA"));
    fixture.write("cache/rofi3.druncache", "8 run.desktop\n");
    assert!(
        fixture
            .results(&["--list"])
            .starts_with("run.desktop\tRofi Rust Test\n")
    );

    fixture.results(&["--launch", "run.desktop"]);
    eventually_exists(&cwd.join("marker with space")).unwrap();
    eventually_exists(&cwd.join("%")).unwrap();
    fixture.results(&["--launch", "service.desktop"]);
    eventually_exists(&cwd.join("Service")).unwrap();

    let legacy = fixture.0.path().join("cache/rofi3.druncache");
    assert_eq!(fs::read_to_string(legacy).unwrap(), "8 run.desktop\n");
    let own = fixture.0.path().join("cache/rofi-rs/history");
    assert_eq!(
        fs::read_to_string(own).unwrap(),
        "1 service.desktop\n0 run.desktop\n"
    );

    let output = fixture.run(&["--launch", "unknown.desktop"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("applicazione non trovata"));
}

#[test]
fn skips_invalid_field_codes_without_launching_or_recording() {
    let fixture = Fixture::new();
    let marker = fixture.0.path().join("marker");
    fixture.write(
        "user/applications/invalid.desktop",
        &format!(
            "[Desktop Entry]\nType=Application\nName=Invalid\nExec=/usr/bin/touch \"{}\" %z\n",
            marker.display()
        ),
    );
    let output = fixture.run(&["--launch", "invalid.desktop"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("%z"));
    assert!(!marker.exists());
    assert!(!fixture.0.path().join("cache/rofi-rs/history").exists());
}

#[test]
fn launches_terminal_services_and_links_with_separate_arguments() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let root = fixture.0.path();
    for (name, command) in [
        (
            "kitty",
            "#!/bin/sh\n[ \"$1\" = '-e' ] || exit 1\nshift\nexec \"$@\"\n",
        ),
        (
            "xdg-open",
            "#!/bin/sh\nprintf '%s' \"$1\" > \"$ROFI_RS_TEST_MARKER\"\n",
        ),
    ] {
        fixture.write(&format!("bin/{name}"), command);
        fs::set_permissions(
            root.join("bin").join(name),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let path = std::env::join_paths([root.join("bin"), "/usr/bin".into()]).unwrap();
    let terminal_marker = root.join("terminal marker");
    fixture.write("user/applications/terminal.desktop", &format!(
        "[Desktop Entry]\nType=Service\nName=Terminal Fixture\nExec=/usr/bin/touch \"{}\"\nTerminal=true\n",
        terminal_marker.display()
    ));
    assert!(
        fixture
            .command(&["--launch", "terminal.desktop"])
            .env("PATH", &path)
            .status()
            .unwrap()
            .success()
    );
    eventually_exists(&terminal_marker).unwrap();

    let url = "https://example.invalid?a=one&b=two";
    let link_marker = root.join("link marker");
    fixture.write(
        "user/applications/link.desktop",
        &format!("[Desktop Entry]\nType=Link\nName=Link Fixture\nURL={url}\n"),
    );
    assert!(
        fixture
            .command(&["--launch", "link.desktop"])
            .env("PATH", path)
            .env("ROFI_RS_TEST_MARKER", &link_marker)
            .status()
            .unwrap()
            .success()
    );
    let start = Instant::now();
    while fs::read_to_string(&link_marker).as_deref().ok() != Some(url) {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "URL not passed to xdg-open"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn uses_gio_for_regular_applications() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let root = fixture.0.path();
    fixture.write(
        "probe",
        "#!/bin/sh\nprintf '%s' \"$GIO_LAUNCHED_DESKTOP_FILE\" > \"$1\"\n",
    );
    let probe = root.join("probe");
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
    let marker = root.join("gio marker");
    let entry = "user/applications/gio.desktop";
    fixture.write(
        entry,
        &format!(
            "[Desktop Entry]\nType=Application\nName=GIO Fixture\nExec=\"{}\" \"{}\"\n",
            probe.display(),
            marker.display()
        ),
    );
    let output = fixture
        .command(&["--launch", "gio.desktop"])
        .env_remove("GIO_LAUNCHED_DESKTOP_FILE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let start = Instant::now();
    let expected = root.join(entry);
    while fs::read_to_string(&marker).as_deref().ok().map(Path::new) != Some(expected.as_path()) {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "GIO did not launch the selected file"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn show_drun_dispatches_to_the_wayland_frontend() {
    let runtime = Fixture::new();
    let output = runtime
        .command(&["-show", "drun", "--timings"])
        .env("XDG_RUNTIME_DIR", runtime.0.path())
        .env("WAYLAND_DISPLAY", "missing-test-compositor")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("rofi-rs-drun: sessione Wayland non raggiungibile")
    );
}

#[test]
fn hides_launcher_only_environment_from_gio_children() {
    use rofi_rs::{Catalog, CatalogSettings};
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let root = fixture.0.path();
    let probe = root.join("probe");
    let marker = root.join("environment");
    fixture.write(
        "probe",
        "#!/usr/bin/python3\nimport os, sys\nfrom pathlib import Path\nPath(sys.argv[1]).write_text(os.environ.get('PATH', 'removed'))\n",
    );
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
    fixture.write(
        "user/applications/probe.desktop",
        &format!(
            "[Desktop Entry]\nType=Application\nName=Probe\nExec=\"{}\" \"{}\"\n",
            probe.display(),
            marker.display()
        ),
    );
    let catalog = Catalog::load(&CatalogSettings {
        roots: vec![root.join("user/applications")],
        desktop: None,
        cache: root.join("cache"),
    });
    assert!(catalog.launch_without_env(0, &[c"PATH"]).unwrap().is_none());
    let start = Instant::now();
    while fs::read_to_string(&marker).as_deref().ok() != Some("removed") {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "launcher environment reached the app"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn show_files_starts_the_wayland_frontend_without_catalog_settings() {
    let runtime = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_rofi-rs"))
        .args(["-show", "files", "--timings"])
        .env_remove("HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CACHE_HOME")
        .env("XDG_RUNTIME_DIR", runtime.0.path())
        .env("WAYLAND_DISPLAY", "missing-test-compositor")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("sessione Wayland non raggiungibile"),
        "{stderr}"
    );
}

#[test]
fn refreshed_catalog_detects_search_field_changes_on_unchanged_display_rows() {
    use rofi_rs::{Catalog, CatalogSettings};

    let fixture = Fixture::new();
    let settings = CatalogSettings {
        roots: vec![fixture.0.path().join("user/applications")],
        desktop: Some("Hyprland".into()),
        cache: fixture.0.path().join("cache"),
    };
    fixture.write(
        "user/applications/editor.desktop",
        &(application("Editor") + "Keywords=Écriture;\n"),
    );
    let old = Catalog::load(&settings);
    assert_eq!(old.rank("écri"), [0]);
    assert!(old.same_entries(&Catalog::load(&settings)));
    fixture.write(
        "user/applications/editor.desktop",
        &(application("Editor") + "Keywords=Grammaire;\n"),
    );
    let updated = Catalog::load(&settings);
    assert_eq!(old.apps()[0].name, updated.apps()[0].name);
    assert_eq!(old.apps()[0].path, updated.apps()[0].path);
    assert!(!old.same_entries(&updated));
    assert!(updated.rank("écri").is_empty());
    assert_eq!(updated.rank("gram"), [0]);
}

#[test]
fn native_dispatch_and_auto_fallback_preserve_mode_and_exit_status() {
    use std::os::unix::fs::PermissionsExt;

    let built_cli = Path::new(env!("CARGO_BIN_EXE_rofi-rs"));
    let fixture = Fixture(tempfile::tempdir_in(built_cli.parent().unwrap()).unwrap());
    let root = fixture.0.path();
    let cli = root.join("rofi-rs");
    fs::hard_link(built_cli, &cli).unwrap();
    let backend = |name, script: &str| {
        fixture.write(name, script);
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o700)).unwrap();
    };
    backend(
        "rofi-rs-native",
        "#!/bin/sh\nprintf 'native %s\n' \"$*\"\nexit \"${NATIVE_STATUS:-0}\"\n",
    );
    backend("rofi-rs-drun", "#!/bin/sh\nprintf 'gtk %s\n' \"$*\"\n");
    let run = |selection, status| {
        Command::new(&cli)
            .args(["--backend", selection, "-show", "files", "--timings"])
            .env("ROFI_RS_BACKEND", "gtk")
            .env("GSK_RENDERER", "cairo")
            .env("NATIVE_STATUS", status)
            .output()
            .unwrap()
    };

    let explicit = run("native", "78");
    assert_eq!(explicit.status.code(), Some(78));
    assert_eq!(explicit.stdout, b"native -show files --timings\n");
    let fallback = run("auto", "78");
    assert!(fallback.status.success());
    assert_eq!(
        fallback.stdout,
        b"native -show files --timings\ngtk --files-mode --timings\n"
    );
    let runtime_error = run("auto", "2");
    assert_eq!(runtime_error.status.code(), Some(2));
    assert_eq!(runtime_error.stdout, b"native -show files --timings\n");
}
