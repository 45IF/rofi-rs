use rofi_rs::{Catalog, CatalogSettings, instance::Endpoint, profile};
use std::{
    ffi::OsStr,
    io,
    os::unix::process::CommandExt,
    process::{Command, ExitCode},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Gtk,
    Native,
    Auto,
}

fn backend(value: Option<&OsStr>) -> io::Result<Backend> {
    match value {
        None => Ok(Backend::Gtk),
        Some(value) if value == "gtk" => Ok(Backend::Gtk),
        Some(value) if value == "native" => Ok(Backend::Native),
        Some(value) if value == "auto" => Ok(Backend::Auto),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected --backend gtk, native or auto",
        )),
    }
}

fn run() -> io::Result<ExitCode> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("rofi-rs {}", env!("CARGO_PKG_VERSION"));
            return Ok(ExitCode::SUCCESS);
        }
        [flag] if flag == "--help" || flag == "-h" => {
            println!("Usage: rofi-rs [--backend gtk|native|auto] -show drun|files [--timings]");
            println!("       rofi-rs [--backend gtk|native|auto] -dmenu [options]");
            println!("       rofi-rs --list | --search QUERY | --launch ID | --version");
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    let frontend = if args.first().is_some_and(|arg| arg == "--backend") {
        if args.len() < 2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "missing --backend value",
            ));
        }
        let selected = backend(Some(&args[1]))?;
        args.drain(..2);
        Some(selected)
    } else {
        None
    };
    let choose_backend = || {
        frontend.map_or_else(
            || backend(std::env::var_os("ROFI_RS_BACKEND").as_deref()),
            Ok,
        )
    };
    if !args.first().is_some_and(|arg| {
        ["-show", "--list", "--search", "--launch"]
            .iter()
            .any(|mode| arg == *mode)
    }) && args.iter().any(|arg| arg == "-dmenu")
    {
        let path = if choose_backend()? == Backend::Native {
            std::env::current_exe()?.with_file_name("rofi-rs-native")
        } else {
            "/usr/bin/rofi".into()
        };
        return Err(Command::new(path).args(args).exec());
    }
    let query = match args.as_slice() {
        [show, mode, rest @ ..] if show == "-show" && (mode == "drun" || mode == "files") => {
            let selected = choose_backend()?;
            if selected != Backend::Gtk {
                let mut native =
                    Command::new(std::env::current_exe()?.with_file_name("rofi-rs-native"));
                native.args(&args);
                if selected == Backend::Native {
                    profile::event("cli-exec");
                    return Err(native.exec());
                }
                // Resident GTK-only flags remain with GTK. A native failure
                // after startup is propagated so applications cannot launch twice.
                if rest.is_empty() || rest == ["--timings"] {
                    match native.status() {
                        Ok(status) if status.code() == Some(78) => {}
                        Ok(status) => return Ok(ExitCode::from(status.code().unwrap_or(1) as u8)),
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error),
                    }
                }
            }
            let files = mode == "files";
            if files
                && rest.is_empty()
                && Endpoint::files_from_env()
                    .and_then(|endpoint| endpoint.toggle())
                    .unwrap_or(false)
            {
                return Ok(ExitCode::SUCCESS);
            }
            if !files
                && let [flag] = rest
                && flag == "--toggle"
                && Endpoint::from_env()?.toggle()?
            {
                return Ok(ExitCode::SUCCESS);
            }
            let frontend = std::env::current_exe()?.with_file_name("rofi-rs-drun");
            let mut command = Command::new(frontend);
            if std::env::var_os("GSK_RENDERER").is_none() {
                command
                    .env("GSK_RENDERER", "cairo")
                    .arg("--launcher-renderer");
            }
            if files {
                command.arg("--files-mode");
            }
            profile::event("cli-exec");
            return Err(command.args(rest).exec());
        }
        [flag] if flag == "--list" => {
            for app in Catalog::list(&CatalogSettings::from_env()?) {
                println!("{}\t{}", app.id, app.name);
            }
            return Ok(ExitCode::SUCCESS);
        }
        [flag, query] if flag == "--search" => query
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "query non UTF-8"))?,
        [flag, _] if flag == "--launch" => "",
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "uso: rofi-rs [--backend gtk|native|auto] -show drun|files [--timings] | -dmenu [opzioni] | --list | --search QUERY | --launch ID",
            ));
        }
    };
    let catalog = Catalog::load(&CatalogSettings::from_env()?);
    if let [flag, id] = args.as_slice()
        && flag == "--launch"
    {
        let row = catalog
            .apps()
            .iter()
            .position(|app| id == app.id.as_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "applicazione non trovata"))?;
        if let Some(error) = catalog.launch(row)? {
            eprintln!("cronologia: {error}");
        }
    } else {
        for row in catalog.rank(query) {
            let app = &catalog.apps()[row];
            println!("{}\t{}", app.id, app.name);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    profile::event("cli-main");
    match run() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
