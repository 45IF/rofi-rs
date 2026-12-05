<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg">
    <img src="assets/banner-light.svg" alt="rofi-rs launch arrow and search result rows" width="100%">
  </picture>
</p>

<h1 align="center">rofi-rs</h1>
<p align="center"><strong>Search faster. Launch smarter.</strong></p>

<p align="center">
  <a href="https://github.com/45IF/rofi-rs/tags"><img alt="GitHub release tag" src="https://img.shields.io/github/v/tag/45IF/rofi-rs?sort=semver&amp;label=release%20tag&amp;color=9a520a"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/github/license/45IF/rofi-rs?color=555d68"></a>
  <a href="https://github.com/45IF/rofi-rs/actions/workflows/ci.yml"><img alt="CI status on main" src="https://img.shields.io/github/actions/workflow/status/45IF/rofi-rs/ci.yml?branch=main&amp;label=CI"></a>
  <a href="#installation"><img alt="Rust 1.97 or later" src="https://img.shields.io/badge/Rust-1.97%2B-9a520a?logo=rust&amp;logoColor=white"></a>
  <a href="#compatibility"><img alt="Wayland with layer-shell" src="https://img.shields.io/badge/Wayland-layer--shell-555d68"></a>
</p>

<p align="center">
  <a href="#demo">Demo</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#performance">Performance</a> ·
  <a href="#compatibility">Compatibility</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

A Linux application launcher with a shared Rust catalog and search engine. Launch desktop applications, find indexed files, or pipe choices into a menu. **GTK is the default backend. Native Wayland is experimental.**

## Demo

<p align="center">
  <img src="assets/demo.gif" alt="Moving through application results in native rofi-rs on Hyprland" width="452">
</p>

<p align="center">
  <img src="assets/screenshots/gtk-drun.png" alt="GTK rofi-rs application launcher" width="46%">
  <img src="assets/screenshots/native-files.png" alt="Native rofi-rs showing indexed file results and parent directories" width="46%">
</p>

[Capture your own screenshots or demo on Hyprland](docs/media.md)

## Quick start

After [installation](#installation), run these from your Wayland session.

```sh
rofi-rs -show drun
rofi-rs --backend native -show drun
rofi-rs --backend native -show files
```

### Features

- **Applications** uses XDG desktop entries, launch history, and prepared prefix search.
- **Files** uses plocate with an 80 ms input debounce, cancellation of stale searches, and up to 100 matches. Filename matches come first. Results show the filename, parent directory and file type icon. Enter opens the selection through `xdg-open`.
- **Menus** supports a native single-selection dmenu subset for scripts. The default `-dmenu` command delegates to system Rofi.

## Installation

Build from source with **Rust 1.97 or later**. Both frontends need a Wayland compositor with layer-shell support. Arch Linux is the tested distribution.

On Arch Linux, install the build dependencies.

```sh
sudo pacman -S --needed base-devel pkgconf gtk4 gtk4-layer-shell glib2 \
  wayland wayland-protocols libxkbcommon xkeyboard-config cairo pango gdk-pixbuf2
```

Install `plocate` and `xdg-utils` for file mode, and use your distribution’s indexing service to keep the database current. Install Rofi at `/usr/bin/rofi` for default dmenu delegation.

Clone `https://github.com/45IF/rofi-rs.git` or extract a [tagged source archive](https://github.com/45IF/rofi-rs/tags). From its root, build both frontends.

```sh
cargo build --manifest-path rust/app/Cargo.toml --release --locked --bins
cargo build --manifest-path rust/native-wayland/Cargo.toml --release --locked
prefix="$HOME/.local/opt/rofi-rs-v0.1.0"
install -d "$prefix"
install -m 755 rust/app/target/release/rofi-rs rust/app/target/release/rofi-rs-drun \
  rust/native-wayland/target/release/rofi-rs-native "$prefix/"
export PATH="$prefix:$PATH"
rofi-rs --version
```

The three executables must live together. The `PATH` export applies to the current shell. Use the full path in compositor shortcuts. Run `./release/check.sh` with Python and rustfmt installed for the release checks.

## Usage

| Command | Behavior |
| --- | --- |
| `rofi-rs -show drun` | GTK application launcher |
| `rofi-rs -show files` | GTK file search |
| `rofi-rs --backend native -show drun` | Native Wayland application launcher |
| `rofi-rs --backend native -show files` | Native Wayland file search |
| `rofi-rs --backend auto -show drun` | Try native and fall back to GTK if native startup is unavailable |
| `rofi-rs -dmenu` | Run system Rofi dmenu with the supplied arguments and streams |
| `rofi-rs --backend native -dmenu` | Run the native single-selection menu |

Set `ROFI_RS_BACKEND=gtk|native|auto` to choose a default for a shell or session. An explicit `--backend` takes precedence. Auto selection also works for file mode. Native opens one-shot windows and exits on Escape. GTK also supports resident application mode.

### Hyprland file search shortcut

Add this to a Hyprland Lua keybindings file to open native file search with **Alt+Space**.

```lua
hl.bind("ALT + Space", hl.dsp.exec_cmd([["$HOME/.local/opt/rofi-rs-v0.1.0/rofi-rs" --backend native -show files]]))
```

### Native dmenu

```sh
printf '%s\n' 'Open notes' 'Open browser' |
  rofi-rs --backend native -dmenu -i -no-custom -p 'Choose an action'
```

The native menu reads finite UTF-8 input to EOF. It supports a prompt, case-insensitive filtering, initial row selection, formatted output and custom entry control. Enter accepts the selection and writes to stdout. Escape exits 1. [Native dmenu options and output formats](docs/compatibility.md#native-dmenu-scripts)

## Performance

In the December 5 matched run, the native frontend used **39.3% less median time to the populated catalog** and **68.1% less median search CPU time** than system Rofi. Native idle PSS was **8.83 MiB**. Median steady-state key-to-presentation latency was comparable at **30.77 ms** native and **30.65 ms** system Rofi.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/benchmarks/catalog-dark.svg">
  <img src="assets/benchmarks/catalog-light.svg" alt="Catalog presentation per launch. Native Wayland median 172.62 ms and P95 224.90 ms, with a large gap between the two startup groups." width="100%">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/benchmarks/runtime-dark.svg">
  <img src="assets/benchmarks/runtime-light.svg" alt="Search CPU, idle PSS and steady-state latency medians. Native Wayland 39.68 ms CPU, 8.83 MiB PSS and 30.77 ms per subsequent input." width="100%">
</picture>

| Median | System Rofi 2.1.2 | GTK rofi-rs | Native Wayland |
| --- | ---: | ---: | ---: |
| First presented content | 178.82 ms | 335.13 ms | 172.62 ms |
| First presented catalog | 284.59 ms | 335.13 ms | 172.62 ms |
| Subsequent input to presentation | 30.65 ms | 32.05 ms | 30.77 ms |
| Idle PSS | 10.01 MiB | 18.44 MiB | 8.83 MiB |
| Search sequence CPU time | 124.20 ms | 69.90 ms | 39.68 ms |

Native showed the populated catalog sooner in **51 of 60** pairs with system Rofi. System Rofi showed first visible content sooner in **47 of 60** pairs with native. Startup split into two groups. Only **30 of 60** native launches reached the catalog within the 195 ms target, and native catalog P95 was **224.90 ms**.

These figures describe the recorded binaries on a ThinkPad T14 Gen 1 with an Intel Core i5-10210U, Arch Linux, Hyprland 0.57.2 and a 60 Hz output. Six warm-up triplets preceded 60 measured triplets in balanced execution order. Each client used the same 257-entry catalog, Noto Sans 12 pt, icon markers and 420×318 scale-1 buffers. Frame timing used compositor presentation feedback.

[Full results, raw data and limitations](benchmarks/public/production/README.md) · [Benchmark method](benchmarks/gui/README.md) · [Reproduce the matched run](benchmarks/production/REPORT.md#build-and-run-from-an-active-hyprland-terminal) · [Prototype baseline](benchmarks/public/README.md)

## Compatibility

rofi-rs is independent of upstream Rofi. GTK loads six literal colors from a Rofi palette file. Native uses a built-in theme, keyboard navigation, one seat and compositor-controlled placement. Rasi layouts, X11, explicit monitor selection, custom bindings, Rofi plugins and several built-in modes and dmenu extensions are outside the supported interface. Live testing across IMEs, mixed-DPI displays and compositors is ongoing.

[Compatibility matrix](docs/compatibility.md) · [Native frontend audit](benchmarks/production/REPORT.md)

## Roadmap

1. Validate keyboard repeat, international layouts, IME, scaling, monitor changes, file search and dmenu in more live sessions.
2. Investigate the two startup groups with interleaved builds and per-sample CPU frequency telemetry. Track the 195 ms catalog target across the distribution.
3. Expand dmenu coverage against documented upstream semantics. Reassess the default frontend with accessibility and compositor coverage in hand.

[MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Release audit](docs/audit.md)
