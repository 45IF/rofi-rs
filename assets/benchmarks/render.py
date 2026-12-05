#!/usr/bin/env python3
"""Regenerate the README charts from the verified December 5 matched run."""

import csv
from collections import defaultdict
from hashlib import sha256
from html import escape
import json
from pathlib import Path
from statistics import median, quantiles

HERE = Path(__file__).resolve().parent
DATA = HERE.parents[1] / "benchmarks/public/production"
IMPLEMENTATIONS = ("rofi", "rofi-rs", "native")
LABELS = ("System Rofi", "GTK rofi-rs", "Native Wayland")
METRICS = ("catalog_present_ms", "search_cpu_ms", "idle_pss_kib", "search_ms")
PALETTES = {
    "light": {
        "canvas": "#FFFCF7", "border": "#E7DDD0", "text": "#28221C",
        "muted": "#635A51", "grid": "#E7DBCD", "panel": "#FFFFFF",
        "target": "#93601E", "colors": ("#64748B", "#877D74", "#B9690A"),
    },
    "dark": {
        "canvas": "#201A15", "border": "#47392E", "text": "#FFF4E6",
        "muted": "#CEBBA9", "grid": "#4C3D30", "panel": "#271E17",
        "target": "#E3B572", "colors": ("#96ADC8", "#B6A69A", "#F59E0B"),
    },
}


def load_samples():
    summary = json.loads((DATA / "results.json").read_text())
    path = DATA / "results.csv"
    if sha256(path.read_bytes()).hexdigest() != summary["csv_sha256"]:
        raise ValueError("The benchmark CSV differs from its published checksum")
    samples = defaultdict(dict)
    with path.open(newline="") as stream:
        for record in csv.DictReader(stream):
            metric = record["metric"]
            if metric not in METRICS:
                continue
            key = metric, record["implementation"]
            iteration = int(record["iteration"])
            if iteration in samples[key]:
                raise ValueError(f"Duplicate measurement for {key} at {iteration}")
            samples[key][iteration] = float(record["value"])
    for metric in summary["summary"]:
        if metric["key"] not in METRICS:
            continue
        for implementation in IMPLEMENTATIONS:
            rows = samples[metric["key"], implementation]
            aggregate = metric["measurements"][implementation]
            if (set(rows) != set(range(1, 61))
                    or median(rows.values()) != aggregate["median"]):
                raise ValueError(f"Measurement coverage or median differs for {metric['key']}")
    return samples


class Chart:
    def __init__(self, height, palette, title, description):
        self.palette = palette
        self.lines = [
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 920 {height}" role="img" aria-labelledby="title description">',
            f'<title id="title">{escape(title)}</title>',
            f'<desc id="description">{escape(description)}</desc>',
            f'<rect x="1" y="1" width="918" height="{height-2}" rx="16" fill="{palette["canvas"]}" stroke="{palette["border"]}" stroke-width="2"/>',
            '<g font-family="system-ui, DejaVu Sans, sans-serif">',
        ]

    def text(self, x, y, value, size=15, color="text", weight=400, align="start"):
        fill = self.palette.get(color, color)
        self.lines.append(
            f'<text x="{x}" y="{y}" fill="{fill}" font-size="{size}" '
            f'font-weight="{weight}" text-anchor="{align}">{escape(value)}</text>'
        )

    def save(self, name):
        (HERE / name).write_text("\n".join([*self.lines, "</g>", "</svg>", ""]))


def catalog(samples, theme, palette):
    chart = Chart(
        352, palette, "Time to the populated catalog",
        "Each dot is one launch. Native Wayland median 172.62 ms and P95 224.90 ms. "
        "Native startup had two groups separated by approximately 68 ms.",
    )
    chart.text(34, 43, "Time to the populated catalog", 25, weight=700)
    chart.text(34, 70, "60 matched triplets · each dot is one launcher start", color="muted")
    maximum = 450
    left, span = 230, 482
    for tick in range(0, maximum + 1, 90):
        x = left + span * tick / maximum
        chart.lines.append(f'<path d="M{x:.2f} 107v183" stroke="{palette["grid"]}"/>')
        chart.text(f"{x:.2f}", 315, str(tick), 13, "muted", align="middle")
    target = left + span * 195 / maximum
    chart.lines.append(
        f'<path d="M{target:.2f} 107v183" stroke="{palette["target"]}" stroke-dasharray="4 5"/>'
    )
    chart.text(f"{target:.2f}", 100, "195 ms target", 13, "target", align="middle")
    chart.text(left, 336, "Milliseconds from process start", 13, "muted")
    chart.text(875, 100, "Median / P95", 13, "muted", align="end")
    for label, impl, y, color in zip(LABELS, IMPLEMENTATIONS, (139, 199, 259), palette["colors"]):
        values = samples["catalog_present_ms", impl]
        chart.text(34, y + 6, label, 17, weight=600)
        for iteration, value in values.items():
            x = left + span * value / maximum
            dot_y = y + ((iteration * 5) % 9 - 4) * 2.8
            chart.lines.append(
                f'<circle cx="{x:.2f}" cy="{dot_y:.2f}" r="2.8" fill="{color}" opacity=".72"/>'
            )
        middle = median(values.values())
        p95 = quantiles(values.values(), n=100, method="inclusive")[94]
        x = left + span * middle / maximum
        chart.lines.append(
            f'<path d="M{x:.2f} {y - 19}v38" stroke="{color}" stroke-width="2.5"/>'
        )
        chart.text(875, y + 4, f"{middle:.2f} / {p95:.2f}", 15, weight=600, align="end")
    chart.save(f"catalog-{theme}.svg")


def resources(samples, theme, palette):
    chart = Chart(
        363, palette, "Search latency, CPU and idle memory",
        "Zero-based median bars for system Rofi, GTK rofi-rs and native Wayland. "
        "Native search CPU was 39.68 ms, idle PSS 8.83 MiB and steady-state input latency 30.77 ms.",
    )
    chart.text(34, 43, "Search latency, CPU and idle memory", 25, weight=700)
    chart.text(34, 70, "Medians · same catalog, window dimensions and input sequence", color="muted")
    panels = [
        ("Search CPU", "Fixed search sequence", "search_cpu_ms", 140, 1, "ms"),
        ("Idle memory", "Proportional set size", "idle_pss_kib", 20, 1024, "MiB"),
        ("Steady-state input", "Key to visible result", "search_ms", 40, 1, "ms"),
    ]
    for x, (title, subtitle, metric, limit, divisor, unit) in zip((34, 324, 614), panels):
        chart.lines.append(
            f'<rect x="{x}" y="91" width="272" height="238" rx="9" fill="{palette["panel"]}" stroke="{palette["border"]}"/>'
        )
        chart.text(x + 16, 125, title, 19, weight=700)
        chart.text(x + 16, 148, subtitle, 14, "muted")
        for label, impl, y, color in zip(LABELS, IMPLEMENTATIONS, (180, 226, 272), palette["colors"]):
            value = median(samples[metric, impl].values()) / divisor
            chart.text(x + 16, y, label, 14, weight=600)
            chart.text(x + 256, y, f"{value:.2f} {unit}", 14, weight=600, align="end")
            chart.lines.append(
                f'<rect x="{x+16}" y="{y+9}" width="240" height="8" rx="4" fill="{palette["grid"]}"/>'
            )
            chart.lines.append(
                f'<rect x="{x+16}" y="{y+9}" width="{240*value/limit:.2f}" height="8" rx="4" fill="{color}"/>'
            )
        chart.text(x + 16, 314, "0", 12, "muted")
        chart.text(x + 256, 314, f"{limit} {unit}", 12, "muted", align="end")
    chart.text(34, 350, "Each panel starts at zero and uses its own unit and scale.", 13, "muted")
    chart.save(f"runtime-{theme}.svg")


if __name__ == "__main__":
    data = load_samples()
    for style, colors in PALETTES.items():
        catalog(data, style, colors)
        resources(data, style, colors)
