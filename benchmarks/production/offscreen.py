#!/usr/bin/env python3
"""Measure fresh native processes rendering the matched fixture offscreen."""

import argparse
import csv
import json
import os
from pathlib import Path
import statistics
import subprocess as sp
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gui"))
from runner import digest, fixture, run

PHASES = (
    ("native-main", "native-draw-end", "entry_to_paint"),
    ("native-main", "native-config-ready", "xdg_settings"),
    ("native-config-ready", "native-catalog-ready", "catalog_total"),
    ("history-start", "history-end", "history"),
    ("desktop-scan-start", "desktop-scan-end", "scan_parse"),
    ("desktop-scan-end", "catalog-sort-end", "catalog_sort"),
    ("index-start", "index-end", "index"),
    ("native-catalog-ready", "native-ranked", "first_rank"),
    ("native-ranked", "native-painter-ready", "painter_setup"),
    ("native-painter-ready", "native-buffer-allocated", "shm_alloc"),
    ("native-draw-start", "native-draw-end", "paint"),
    ("native-layout-start", "native-header-ready", "header_layout_and_paint"),
    ("native-icon-start", "native-icon-end", "first_icon"),
)


def sample(binary, env):
    # A temporary file avoids a pipe capacity constraint on the profiled process.
    with tempfile.TemporaryFile() as trace:
        current_env = dict(env, ROFI_RS_PROFILE_FD=str(trace.fileno()))
        sp.run([binary, "--profile-offscreen"], env=current_env, pass_fds=(trace.fileno(),),
               timeout=10, check=True)
        trace.seek(0)
        events = {}
        for line in trace.read().decode().splitlines():
            prefix, name, *clocks = line.split()
            if prefix != "STAGE" or len(clocks) != 3:
                raise ValueError(f"Unexpected trace line: {line}")
            events.setdefault(name, tuple(map(int, clocks)))
    return [
        (label, *((end - start) / 1e6 for start, end in zip(events[begin], events[finish])))
        for begin, finish, label in PHASES
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-bin", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    binary = args.native_bin.resolve(strict=True)
    font = run(["fc-match", "--format=%{family[0]}", "Iosevka"])
    values = {label: [] for _, _, label in PHASES}
    with tempfile.TemporaryDirectory(prefix="rofi-offscreen-") as directory:
        work = Path(directory)
        env, _, _, _ = fixture(work, matched=True, font=font)
        for iteration in range(-5, 61):
            with tempfile.TemporaryDirectory(dir=work) as cache:
                rows = sample(binary, dict(env, XDG_CACHE_HOME=cache))
            if iteration > 0:
                for label, *clocks in rows:
                    values[label].append(clocks)

    summary = {}
    report = ["# Native offscreen phase timings", "",
              f"Median of 60 fresh processes after six warm-ups, with {font} 12 pt "
              "and the same synthetic 257-entry catalog and PNG assets as the matched GUI benchmark. "
              "Each process has an empty application cache. The OS page cache is warm. "
              "Intervals overlap and exclude loader time, Wayland configuration and presentation.", "",
              "| Interval | Median wall ms | P95 wall ms | Median CPU ms |",
              "| --- | ---: | ---: | ---: |"]
    for phase, rows in values.items():
        wall, cpu, _ = zip(*rows)
        stats = dict(median_ms=statistics.median(wall),
                     p95_ms=statistics.quantiles(wall, n=100, method="inclusive")[94],
                     median_cpu_ms=statistics.median(cpu))
        summary[phase] = stats
        report.append(f"| {phase} | {stats['median_ms']:.3f} | {stats['p95_ms']:.3f} | {stats['median_cpu_ms']:.3f} |")
    (args.output / "REPORT.md").write_text("\n".join(report) + "\n")
    (args.output / "results.json").write_text(json.dumps(dict(
        iterations=60, warmups=6, font=font, binary_sha256=digest(binary),
        fixture_entries=257, summary=summary, samples=values,
    ), indent=2) + "\n")
    with (args.output / "results.csv").open("w", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["iteration", "phase", "wall_ms", "cpu_ms", "thread_cpu_ms"])
        for phase, rows in values.items():
            writer.writerows((iteration, phase, *clocks) for iteration, clocks in enumerate(rows, 1))


if __name__ == "__main__":
    main()
