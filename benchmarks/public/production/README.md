# Revised native Wayland benchmark

The December 5, 2026 run completed six warm-up triplets and 60 untraced measured triplets. The separate traced smoke run completed one warm-up triplet and three measured triplets. The full journal, JSON and all 3,600 CSV observations agree. Each of the six execution orders occurred ten times.

The fixture matched the prototype comparison. All three launchers used 257 synthetic desktop entries, Noto Sans 12 pt, the same icon assets and 420×318 scale-1 buffers. The runner verified six catalog rows and one filtered row. Both runs used the same ThinkPad T14 Gen 1, Arch kernel, Hyprland version, 60 Hz output and configured power profile. System Rofi's hash was identical across runs. The GTK and native build hashes both changed. [Original matched benchmark and methodology](../README.md) · [Reproduction commands](../../production/REPORT.md#build-and-run-from-an-active-hyprland-terminal)

| Endpoint | System Rofi median / P95 | GTK rofi-rs median / P95 | Native median / P95 |
| --- | ---: | ---: | ---: |
| First presented content | 178.82 / 197.62 ms | 335.13 / 371.23 ms | 172.62 / 224.90 ms |
| First presented catalog | 284.59 / 319.60 ms | 335.13 / 371.23 ms | 172.62 / 224.90 ms |
| First successful search since spawn | 326.25 / 369.59 ms | 375.53 / 408.09 ms | 205.95 / 258.23 ms |
| First key to presentation | 47.02 / 47.66 ms | 32.48 / 47.62 ms | 31.12 / 32.89 ms |
| Subsequent key to presentation | 30.65 / 32.72 ms | 32.05 / 32.85 ms | 30.77 / 32.76 ms |
| Startup CPU | 165.08 / 188.73 ms | 372.54 / 412.52 ms | 129.52 / 168.77 ms |
| Search sequence CPU | 124.20 / 135.93 ms | 69.90 / 75.91 ms | 39.68 / 43.02 ms |
| Idle PSS | 10.01 / 10.08 MiB | 18.44 / 18.57 MiB | 8.83 / 8.90 MiB |
| Idle RSS | 31.99 / 32.18 MiB | 50.27 / 50.52 MiB | 29.69 / 29.85 MiB |
| Peak RSS | 31.99 / 32.21 MiB | 50.29 / 50.60 MiB | 29.70 / 29.85 MiB |
| Enter to fixture process | 14.00 / 16.48 ms | 16.28 / 18.72 ms | 13.84 / 16.32 ms |

### Paired results and targets

- **Catalog:** Native won 51 of 60 comparisons with system Rofi and 49 of 60 with GTK. Median within-triplet gains were 78.64 ms and 119.87 ms respectively. The 172.62 ms sample median met the 195 ms target. Only 30 of 60 launches met it individually, and P95 was 224.90 ms.
- **First visible content:** System Rofi won 47 of 60 comparisons with native. Its median paired lead was 18.53 ms even though its marginal median was higher. System Rofi can present visible content before its catalog. Native presented its populated catalog in the first visible frame in every trial.
- **Steady search:** Native's median of 30.77 ms was 0.32 ms above the 30.45 ms target. Its paired median was 0.07 ms slower than system Rofi and 0.24 ms faster than GTK. The approximately one-refresh-interval GTK disadvantage from the prototype comparison did not recur at the median in this run.
- **Resources:** Native used 11.8% less idle PSS than system Rofi and 52.1% less than GTK by marginal medians. It beat both in all 60 memory comparisons and met the 10.09 MiB target. Search CPU was 68.1% below system Rofi and 43.2% below GTK by marginal medians.

### Startup variability and trace

Native startup had two clearly separated groups. Thirty catalog presentations fell between 56.89 and 138.58 ms, and the other 30 fell between 206.66 and 242.38 ms. The two groups used median startup CPU of 34.75 and 161.91 ms respectively. The system Rofi and GTK catalog distributions also had separated groups. The run did not record per-sample CPU frequency or thermal state. The startup and search figures from the two dates are descriptive comparisons across sessions. A causal estimate would require interleaving the prototype and revised binaries under the same conditions.

| Native endpoint | Prototype median | Revised median | Session-to-session difference |
| --- | ---: | ---: | ---: |
| First presented catalog | 214.77 ms | 172.62 ms | -42.15 ms |
| Subsequent key to presentation | 30.34 ms | 30.77 ms | +0.43 ms |
| Startup CPU | 163.54 ms | 129.52 ms | -34.02 ms |
| Search sequence CPU | 41.92 ms | 39.68 ms | -2.24 ms |
| Idle PSS | 8.65 MiB | 8.83 MiB | +0.18 MiB |

The three traced native smoke samples all came from the faster range. Median spawn to buffer submission was 44.26 ms, and median submission to presentation was 21.57 ms. First paint took 30.78 ms, including 14.96 ms from Pango layout creation through drawing the prompt and 14.93 ms for the first icon lookup and decode. Catalog preparation took 3.89 ms, compose setup 1.76 ms, and the registry round trip 0.18 ms. The traced startup data cannot explain the slower group. [Smoke phase intervals](phases.csv)

The runner retained 655 presentation records with positive callback leads. The maximum was 357.331 µs. The hardware-clock and hardware-completion checks were enabled. The runner used each original presentation timestamp and kept the callback time separately.

The results support continued use of native as an experimental backend. The matched benchmark exercises application launching on one output. Keep GTK as default pending live validation of international input, mixed-DPI outputs, file search and dmenu.

[Original numeric CSV](results.csv) · [Summary JSON with paired distributions](results.json) · [Startup chart](charts/rofi-vs-native-startup.svg) · [Interaction chart](charts/rofi-vs-native-interaction.svg) · [Resources chart](charts/rofi-vs-native-resources.svg)
