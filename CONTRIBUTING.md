# Contributing to rofi-rs

Open an issue for a reproducible bug or a proposed change to compatibility. Include the backend and mode, launcher version, compositor and version, and any relevant locale, keyboard layout, or output scale. Use synthetic menu rows and desktop entries in reports. Remove personal paths and raw process or compositor metadata before sharing logs.

## Build and test

On Arch Linux, install the development dependencies listed in the README. Install Python and plocate to exercise the protocol fixture and indexed searches. Run the same checks as CI from the repository root.

```sh
./release/check.sh
```

The check builds both frontends with their lockfiles, runs Rust tests and exercises the native wire fixture with an isolated socket pair. Use the [active-session test matrix](benchmarks/production/REPORT.md#interactive-correctness-checks) when changing keyboard input, focus, scaling, or presentation. The fixture models protocol interactions in a test process.

## Code and benchmark changes

- Keep catalog and file-search logic shared between frontends. Keep compositor-specific operations behind the existing native bridge or GTK FFI boundary.
- Document ownership and validity assumptions where Rust calls C. Add a focused regression test for behavior changes.
- Preserve the original benchmark data. State the executable hashes, compositor, workload and tracing mode in comparisons. Share the numeric projection when the raw logs include local paths.
- Include attribution for copied or adapted code and confirm you can contribute it under the applicable license. Original contributions are distributed under the project’s MIT license.

[License](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [Baseline and methodology](benchmarks/public/README.md)
