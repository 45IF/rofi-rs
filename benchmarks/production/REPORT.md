# Native Wayland readiness audit

GTK remains the default. The native backend supports application launch, indexed file search and a single-selection dmenu subset. The matched application launcher benchmark passed on an active Hyprland session. Live qualification for international input, mixed-DPI outputs, file search and dmenu is still pending.

## Protocol and frontend audit

| Area | Implementation and remaining verification |
| --- | --- |
| Layer role | Send an empty initial commit. Keep the latest configure serial and acknowledge it before attaching the next buffer. Commit only after configuration. Terminate on the compositor’s layer-close event. |
| Buffer lifetime | Allocate up to three mmap-backed `wl_shm` slots. A submitted slot stays leased until its exact release event. Resize and repaint free slots only. A dirty frame waits for a release if every slot is leased. The connection owns the Wayland proxies and cleans them up on close. |
| Keyboard | Resolve evdev + 8 through the compositor’s xkb keymap. Honor keyboard modifier/group updates. Repeat the latest eligible key using the compositor’s rate and delay, and stop on release, focus loss or keymap replacement. Enter and Escape never repeat. |
| International text | Locale-based XKB compose and Pango text shaping are independent of text-input-v3 support. Cursor and Backspace use Pango grapheme boundaries. IME applies committed surrounding-text edits after `done`. Preedit updates the display without filtering. Test dead keys, AltGr, layout switching, CJK IME preedit/candidate placement and bidirectional text on a real session. |
| Scaling | Use fractional-scale-v1 with viewporter where both are advertised. Round physical buffer dimensions and set the viewport destination to the logical size. Use compositor preferred integer scale or entered-output scales where applicable. Scale changes trigger repaint and scale-appropriate icon decoding. Mixed-DPI output transitions need on-screen tests. [Fractional-scale protocol](https://wayland.app/protocols/fractional-scale-v1) |
| Monitors and focus | With a null layer-shell output the compositor selects the monitor. The panel asks for exclusive keyboard focus while mapped and suppresses physical input on focus loss. A removed bound seat closes the panel. Explicit output selection and simultaneous seats are outside this frontend. |
| Icons | Themed lookup tries the preferred GTK icon theme, inherited themes and fallback roots. Decode failures show a placeholder. The cache holds at most 12 successes or misses for the current pixel size. Icon theme lookup implements a subset of freedesktop theme resolution. |
| Cleanup and fallback | The UI polls the Wayland file descriptor, file worker event descriptor and repeat/debounce deadlines. Idle paths block. Before shutdown the connection drops, then the files worker invalidates and reaps its child. `--backend auto` tries GTK on missing native executable or preflight Wayland startup failure. Explicit native selection reports the failure and returns status 78. Errors after native startup stay with that invocation. |
| File search | The window can appear before any plocate request. A shared worker runs the same queries as GTK with an 80 ms debounce. Each edit invalidates outstanding work, and replies are checked against the current generation again on delivery. The worker wakes the UI on completion and bounds displayed results at 100. |
| Dmenu | Input and output have separate contracts from application launch. UTF-8 dmenu input is bounded and read to EOF. Menu options and output formats are listed in the README. Common scripts using the default backend can use the installed system Rofi for broader dmenu support. |

## Startup measurements

The prototype’s first presented frame contained its catalog in all 60 matched triplets. The median was **214.77 ms**, 19.77 ms above the 195 ms target. Four of 60 trials were below the target. In the retained data, keyboard focus preceded first presentation by a median **19.63 ms**. Focus is a different compositor event from buffer submission and cannot isolate compositor rendering time. [Original matched distributions](../public/README.md)

A separate 60-process offscreen profile of the revised renderer used the same synthetic entries and icon assets. The median native entry-to-painted-buffer interval was **85.98 ms**. First paint was the largest measured interval at **69.97 ms**. Pango’s first layout and prompt used **46.81 ms** wall time, the first icon lookup and decode **17.74 ms**, and catalog preparation **14.12 ms**. First ranking took **0.01 ms**. These measurements exclude the ELF loader, Wayland configuration and presentation. They cannot be subtracted from the live prototype timings to attribute the difference. [Offscreen data and phase table](offscreen/REPORT.md)

The revised native build completed all 60 measured live triplets. Its first presented catalog was **172.62 ms median** and **224.90 ms P95**. The first 30 ranked observations fell below 195 ms, with a 68.08 ms gap to the slower half. Comparable gaps appeared in system Rofi and GTK. The 42.15 ms difference from the prototype median spans different sessions and cannot be attributed to changes in the native frontend alone. [Revised live results](../public/production/README.md)

The traced smoke run covered three fast-startup native samples. First paint took 30.78 ms median, including 14.96 ms from Pango layout creation through drawing the prompt and 14.93 ms for the first icon lookup and decode. The complete catalog took 3.89 ms, compose setup 1.76 ms, and the registry round trip 0.18 ms. The smoke trace supports the offscreen finding that the first paint merits profiling. It does not cover the slower group. [Smoke phase intervals](../public/production/phases.csv)

## Build and run from an active Hyprland terminal

The GUI runner requires Python 3.10 or later, Wayland client 1.26 or later, the virtual-keyboard and presentation protocols, Fontconfig, and system Rofi at `/usr/bin/rofi`.

From the repository root, build isolated release binaries beside one another:

```sh
run_dir=$(mktemp -d) &&
CARGO_TARGET_DIR="$run_dir/build" cargo build --manifest-path rust/app/Cargo.toml --release --locked --bins &&
CARGO_TARGET_DIR="$run_dir/build" cargo build --manifest-path rust/native-wayland/Cargo.toml --release --locked &&
bin="$run_dir/build/release" &&
./benchmarks/gui/run.sh --smoke --trace --matched \
  --rust-bin "$bin/rofi-rs" --native-bin "$bin/rofi-rs-native" --output "$run_dir/trace" &&
./benchmarks/gui/run.sh --matched \
  --rust-bin "$bin/rofi-rs" --native-bin "$bin/rofi-rs-native" --output "$run_dir/matched"
```

The full run starts only after the smoke test completes. It uses 60 measured triplets in balanced execution order, after six warm-up triplets. Use its untraced results for the comparison. The trace smoke is for phase attribution. The runner gates results on compositor presentation feedback and recognizes the fixture’s expected icon rows.

Summarize the live phase trace separately:

```sh
python3 benchmarks/optimization/phases.py "$run_dir/trace/results.json" --output "$run_dir/phases"
```

For a separate offscreen profile of the same installed font and synthetic inputs:

```sh
python3 benchmarks/production/offscreen.py --native-bin "$bin/rofi-rs-native" --output "$run_dir/offscreen"
```

### Automated checks

```sh
cargo test --manifest-path rust/app/Cargo.toml --release --locked
cargo test --manifest-path rust/native-wayland/Cargo.toml --release --locked
cargo test --manifest-path rust/drun-search/Cargo.toml --release --locked
python3 benchmarks/production/native_protocol_test.py "$bin/rofi-rs-native"
```

The protocol test uses a private socket pair as a synthetic compositor. It checks the initial empty commit, acknowledgement of the latest configure, viewport and buffer dimensions at three scales, release of leased buffers, and compositor-driven input. With plocate installed it builds a disposable index, enters a real query and verifies the exact path passed to a fixture opener. The dmenu test checks malformed keymap recovery, a dead-key sequence, and UTF-8 output. The tests use a synthetic compositor and disposable data.

### Interactive correctness checks

- **Applications:** launch native drun and confirm that the first typed character appears. Hold Down and Backspace, check movement/scrolling, release and verify that repeat stops. Confirm an application and check Escape separately.
- **Compose and layouts:** test a configured compose sequence, AltGr and a layout change while the dialog is open. Enter multi-code-point emoji and confirm grapheme deletion. Test a configured text-input-v3 IME with candidate selection, committed text, Escape and interrupted preedit.
- **Scaling and outputs:** launch from monitors at integer and fractional scales. Verify crisp text, consistent logical window size and keyboard focus. Change the active output while the dialog is open or test output removal using your normal workflow.
- **Files:** run `"$bin/rofi-rs" --backend native -show files --timings`. Try a known indexed basename and a directory. Type and clear rapidly, confirm that older matches disappear, then check Enter and Escape. Run once with plocate unavailable in the invocation’s environment to check the error message.
- **Dmenu:** run `printf '%s\n' alpha 'Éditeur β' | "$bin/rofi-rs" --backend native -dmenu -i -no-custom -p Choose -format i:s`. Select the second row and verify `1:Éditeur β`. Repeat with Escape and check empty stdout and status 1. Check custom text with a separate run without `-no-custom`.
- **Fallback:** use `--backend gtk` if native cannot run on the compositor. Test `--backend auto` on a session that supports the GTK layer-shell frontend.
