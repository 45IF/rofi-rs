# rofi-rs

rofi-rs is a Linux application launcher with a shared Rust desktop catalog and search engine. It has a GTK 4 frontend and a keyboard-driven experimental native Wayland frontend. The project is independent of upstream Rofi.

## Screenshots

| GTK application launcher | Native Wayland file search |
| --- | --- |
| Screenshot placeholder | Screenshot placeholder |

## Build and install

v0.1.0 is a source release. Build on a Linux system with Rust 1.97 or later. Both graphical frontends need a Wayland compositor with layer-shell support. Arch Linux is the tested distribution.

Install the build dependencies on Arch. The commands below assume Rust is already available through your system packages or rustup.

```sh
sudo pacman -S --needed base-devel pkgconf gtk4 gtk4-layer-shell glib2 \
  wayland wayland-protocols libxkbcommon xkeyboard-config cairo pango gdk-pixbuf2
```

Install `plocate` and `xdg-utils` for file search. Use your distribution’s normal plocate indexing service to keep its database current. The default `-dmenu` route requires Rofi at `/usr/bin/rofi`.

From the extracted source directory:

```sh
cargo build --manifest-path rust/app/Cargo.toml --release --locked --bins
cargo build --manifest-path rust/native-wayland/Cargo.toml --release --locked
prefix="$HOME/.local/opt/rofi-rs-experimental"
install -d "$prefix"
install -m 755 rust/app/target/release/rofi-rs rust/app/target/release/rofi-rs-drun \
  rust/native-wayland/target/release/rofi-rs-native "$prefix/"
"$prefix/rofi-rs" -show drun
```

The launcher locates its frontends beside the CLI executable. Use the full path in a compositor shortcut or put the installation directory on your `PATH`.

## Usage and backend selection

| Command | Behavior |
| --- | --- |
| `rofi-rs -show drun` | GTK application launcher with XDG desktop entries and launch history |
| `rofi-rs -show files` | GTK plocate file search |
| `rofi-rs --backend native -show drun` | Native Wayland application launcher |
| `rofi-rs --backend native -show files` | Native file search with filenames, parent folders and file-type icons |
| `rofi-rs --backend auto -show drun` | Try native and fall back to GTK if native startup is unavailable |
| `rofi-rs -dmenu` | Delegate to `/usr/bin/rofi` with its arguments and standard streams |
| `rofi-rs --backend native -dmenu` | Native single-selection dmenu mode |

`ROFI_RS_BACKEND=gtk|native|auto` sets the backend for an invocation or a session. An explicit `--backend` takes precedence. GTK is the default for the graphical launcher modes. Native requires a layer-shell compositor. `auto` is available for both graphical modes. Native supports one-shot windows and exits on Escape. GTK also supports resident operation.

File search waits 80 ms after the last edit and then searches the plocate database on a worker thread. It shows up to 100 matches, with filename matches before directory-path matches. Enter uses `xdg-open`. The indexed database determines which files and directories can be found.

### Native dmenu

```sh
printf '%s\n' 'Open notes' 'Open browser' |
  rofi-rs --backend native -dmenu -i -no-custom -p 'Choose an action'
```

Native dmenu reads finite UTF-8 input to EOF and writes the selected row to stdout. Enter accepts and Escape exits 1. The native subset provides formatted output, case-insensitive filtering, a prompt, custom entry control and row selection. Use system Rofi via the default `rofi-rs -dmenu` for scripts that depend on the broader upstream interface. [Supported options and output formats](docs/compatibility.md#native-dmenu-scripts)

## Known limitations

Native is experimental. It uses a built-in theme, keyboard-only navigation, one seat and compositor-controlled placement. Rasi themes, X11, explicit monitor selection, custom bindings, Rofi plugins, several built-in modes and advanced dmenu options are outside the supported interface. GTK can read six literal colors from a Rofi palette file. Live testing across IMEs, mixed-DPI displays and compositors is still in progress. [Compatibility matrix](docs/compatibility.md)

## Benchmark

Medians from the December 5 matched run on a ThinkPad T14 Gen 1 with an Intel Core i5-10210U, Arch Linux, Hyprland 0.57.2 and a 60 Hz output. The runner warmed up for six triplets and balanced execution order over 60 measured triplets. All clients used the same 257-entry catalog, Noto Sans 12 pt, icon markers and 420×318 buffers. Latencies end at compositor-confirmed Wayland presentation.

| Metric | System Rofi 2.1.2 | GTK rofi-rs | Native Wayland |
| --- | ---: | ---: | ---: |
| First presented content | 178.82 ms | 335.13 ms | 172.62 ms |
| First presented catalog | 284.59 ms | 335.13 ms | 172.62 ms |
| Subsequent input to presentation | 30.65 ms | 32.05 ms | 30.77 ms |
| Idle PSS | 10.01 MiB | 18.44 MiB | 8.83 MiB |
| Search sequence CPU time | 124.20 ms | 69.90 ms | 39.68 ms |

Native reached the populated catalog before system Rofi in 51 of 60 triplets. System Rofi displayed its first visible content before native in 47 of 60. Native had the lowest memory and search CPU medians. Native used 39.3% less median time to the populated catalog, 68.1% less median search CPU and 11.8% less median idle PSS than system Rofi in this workload. Steady-state latency was comparable. Startup had two groups, and the native catalog P95 was 224.90 ms. These measurements identify the tested builds and session. [Revised benchmark, data and charts](benchmarks/public/production/README.md) · [Prototype baseline](benchmarks/public/README.md) · [Native frontend audit](benchmarks/production/REPORT.md)

## Roadmap

1. Validate keyboard repeat, international layouts, IME, scaling, monitor changes, file search and dmenu in active compositor sessions.
2. Investigate the two observed startup groups using interleaved builds and per-sample CPU frequency telemetry. Track the 195 ms catalog target across the full distribution.
3. Expand dmenu coverage against documented upstream semantics. Reassess the default frontend with accessibility and compositor coverage in hand.

[MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Release audit](docs/audit.md)
