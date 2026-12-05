# v0.1.0 release audit

## Source review

| Area | Result |
| --- | --- |
| CLI and GTK | The CLI routes fixed modes and backend names to sibling executables. Upstream dmenu options go to system Rofi through its normal CLI. Native preflight error status 78 can trigger GTK fallback in auto mode. The GTK frontend retains its own palette, signals, catalog refresh and resident socket. |
| Desktop catalog and state | The catalog preserves XDG precedence and tracks symlink directory ancestors to avoid cycles. Desktop files are opened without blocking on pipes and read only if regular, up to 4 MiB. History reads are capped at 1 MiB. Locks do not follow final-component symlinks. History writes use exclusive temporary files and an atomic rename. |
| Search and external programs | Prepared application search is shared. Both file modes debounce, invalidate old generations, and discard stale replies. The indexed workload is capped at 100 unique paths. User queries and paths are passed as separate arguments to plocate and xdg-open. Desktop entries are executable launch instructions from the user’s XDG application directories. Import entries from trusted sources. |
| FFI | The retained Rust/C reference adapters now expose their string pointer contracts as unsafe Rust APIs. Their C ABI is unchanged. The native bridge validates keymap descriptor size and retains the old map if it cannot load a replacement. Rust only paints a shared buffer slot once its release is observed. |
| Native frontend | Reviewed configure acknowledgement, buffer reuse and cleanup, event ordering, key repeat, compose, text-input-v3, optional scaling protocols, focus and seat removal. Automated wire tests cover fractional resize and release, a real indexed query, malformed keyboard-map recovery, dead-key compose and dmenu output. Only real sessions can validate compositor-specific placement, IME candidate positioning and accessibility. |
| Benchmarks and release | Checked the public numeric CSV against the complete benchmark datasets. Both benchmark generations and the traced phases are included. The export validates an allowlist and rejects common credential formats and personal paths. It excludes machine-local configuration, original run metadata, binaries and Git history. |
| Licenses | MIT for original work. The upstream Rofi reference notice matches the checked upstream revision. Vendored Wayland XML preserves its notices. The source archive includes no compiled dependency or system binary. |

## Rofi configuration review

The GTK parser was reviewed against an existing setup containing a Rasi configuration block, includes and a separate palette. The six recognized palette colors can carry over. Layout, imports, bindings and other configuration keys need upstream Rofi. The native frontend has a built-in theme. Regression tests exercise palette parsing, CLI dispatch, UTF-8 dmenu matching and explicit rejection of incompatible options. [Compatibility matrix](compatibility.md)

## Qualification scope

The published performance results cover matched application launching and a fixed synthetic search workload on one Hyprland session type. Startup had two distinct groups. The release work adds correctness and packaging checks. The benchmark records identify the exact tested builds and are retained as historical measurements.

The archived fixture and automated tests cover parts of the native protocol without opening a desktop window. Live validation of alternate compositors, mixed-DPI monitor changes, advanced IME workflows and end-to-end file and dmenu interaction remains pending. GTK is the default in this release. [Benchmark report](../benchmarks/public/production/README.md) · [Interactive matrix](../benchmarks/production/REPORT.md#interactive-correctness-checks) · [Third-party notices](../THIRD_PARTY_NOTICES.md)
