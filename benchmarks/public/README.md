# Matched GUI benchmark data

The [December 5 follow-up](production/README.md) measures the revised frontend. This dataset records the native Wayland prototype, system Rofi 2.1.2 and GTK rofi-rs. The historical comparison used a ThinkPad T14 Gen 1 with an Intel Core i5-10210U, Arch Linux, kernel 7.3.6-arch1-2, Hyprland 0.57.2, GTK 4.24.2 and Wayland 1.26.0. The display ran at 60 Hz with scale 1. The power profile was balanced with the powersave governor.

There were 60 measured triplets after six warm-up triplets. All six client orders occurred ten times. Each process searched the same isolated catalog of 257 synthetic desktop entries with the same Noto Sans 12 pt font and icon assets. Each launcher’s populated and filtered frames were checked for the expected six and one visible icon bands in 420×318 buffers. A keyboard probe was sent after catalog visibility and focus. The launch test measured Enter to the fixture application’s first clock read.

The presentation observer associates each buffer commit with Wayland presentation feedback. A present counts only when the compositor reports that frame and the buffer passes the fixture check. Search uses the same workload and measurement boundaries across the three implementations. The measurements cover a matched workload on one system and do not establish native compatibility on other compositors or in other modes.

The 3,600 per-sample values in the CSV are the original numerical records. The companion JSON preserves per-implementation distributions, paired deltas, executable hashes and fixture configuration. It excludes local paths, command arguments, compositor instance details and raw process traces. [Raw CSV](results.csv) · [Aggregate JSON](results.json) · [Startup](charts/rofi-vs-native-startup.svg) · [Interaction](charts/rofi-vs-native-interaction.svg) · [Resources](charts/rofi-vs-native-resources.svg)

Repeat from an active Hyprland terminal using the [build and benchmark commands](../production/REPORT.md#build-and-run-from-an-active-hyprland-terminal). For the exact historical binaries, use the hashes in the JSON to distinguish them from new builds.
