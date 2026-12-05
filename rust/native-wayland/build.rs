use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn command(program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("run {program}: {e}"));
    assert!(
        output.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 build output")
}

fn main() {
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let out = output.to_str().expect("UTF-8 OUT_DIR");
    let protocol_root = command(
        "pkg-config",
        &["--variable=pkgdatadir", "wayland-protocols"],
    );
    let root = Path::new(protocol_root.trim());
    let protocols = [
        (
            "layer-shell",
            PathBuf::from("protocols/wlr-layer-shell-unstable-v1.xml"),
        ),
        ("viewporter", root.join("stable/viewporter/viewporter.xml")),
        (
            "fractional-scale",
            root.join("staging/fractional-scale/fractional-scale-v1.xml"),
        ),
        ("xdg-shell", root.join("stable/xdg-shell/xdg-shell.xml")),
        (
            "presentation-time",
            root.join("stable/presentation-time/presentation-time.xml"),
        ),
        (
            "text-input",
            root.join("unstable/text-input/text-input-unstable-v3.xml"),
        ),
    ];
    let packages = [
        "wayland-client",
        "xkbcommon",
        "pangocairo",
        "gdk-pixbuf-2.0",
    ];
    let flags = command("pkg-config", &[&["--cflags"], packages.as_slice()].concat());
    let mut sources = vec!["src/bridge.c".to_owned()];
    for (name, xml) in protocols {
        let xml = xml.to_str().expect("UTF-8 protocol path");
        let header = format!("{out}/{name}-client.h");
        let source = format!("{out}/{name}-protocol.c");
        command("wayland-scanner", &["client-header", xml, &header]);
        command("wayland-scanner", &["private-code", xml, &source]);
        println!("cargo:rerun-if-changed={xml}");
        sources.push(source);
    }
    let mut objects = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let object = format!("{out}/native-{index}.o");
        let mut args = vec![
            "-std=gnu11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-O2",
            "-fPIC",
            "-I",
            out,
        ];
        args.extend(flags.split_whitespace());
        args.extend(["-c", source, "-o", &object]);
        command("cc", &args);
        objects.push(object);
    }
    let archive = format!("{out}/librofi_native.a");
    command(
        "ar",
        &[
            &["crs", &archive][..],
            &objects.iter().map(String::as_str).collect::<Vec<_>>(),
        ]
        .concat(),
    );
    println!("cargo:rerun-if-changed=src/bridge.c");
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=rofi_native");
    let libraries = command("pkg-config", &[&["--libs"], packages.as_slice()].concat());
    for token in libraries.split_whitespace() {
        if let Some(name) = token.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={name}");
        } else if let Some(path) = token.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={path}");
        } else {
            println!("cargo:rustc-link-arg={token}");
        }
    }
}
