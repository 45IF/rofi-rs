# Native offscreen phase timings

Median of 60 fresh processes after six warm-ups, with Noto Sans 12 pt and the same synthetic 257-entry catalog and PNG assets as the matched GUI benchmark. Each process has an empty application cache. The OS page cache is warm. Intervals overlap and exclude loader time, Wayland configuration and presentation.

| Interval | Median wall ms | P95 wall ms | Median CPU ms |
| --- | ---: | ---: | ---: |
| entry_to_paint | 85.976 | 114.519 | 71.956 |
| xdg_settings | 0.044 | 0.060 | 0.042 |
| catalog_total | 14.116 | 25.000 | 13.343 |
| history | 0.064 | 0.109 | 0.065 |
| scan_parse | 11.868 | 20.870 | 11.240 |
| catalog_sort | 0.465 | 0.610 | 0.456 |
| index | 1.026 | 1.142 | 1.010 |
| first_rank | 0.010 | 0.014 | 0.010 |
| painter_setup | 0.040 | 0.059 | 0.040 |
| shm_alloc | 0.042 | 0.058 | 0.041 |
| paint | 69.974 | 89.598 | 58.338 |
| header_layout_and_paint | 46.806 | 61.477 | 44.323 |
| first_icon | 17.735 | 32.952 | 10.421 |
