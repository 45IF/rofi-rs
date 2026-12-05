# Changelog

## 0.1.0

First experimental source release.

- GTK 4 application and file modes with an optional native Wayland backend using layer-shell and shared-memory buffers.
- Shared XDG desktop catalog and prepared application search, with local launch history and import from compatible Rofi history files.
- Native plocate file search with an 80 ms debounce, cancellation of stale queries, filename-first ranking and `xdg-open` activation.
- Native single-selection dmenu subset with UTF-8 input, case-insensitive filtering, formatted output and explicit handling of unsupported options.
- Native key repeat, compose, basic text-input-v3 support and integer and fractional scaling.
- Release builds, headless protocol fixtures and reproducible matched benchmark data.
- Bounded reads of desktop entries and launch history, safer history writes, and stricter validation of compositor keymaps.

GTK remains the default. The native backend supports a subset of Rofi’s interface and has been benchmarked for application launching on one Hyprland configuration. [Compatibility](docs/compatibility.md) · [Benchmark](benchmarks/public/production/README.md)
