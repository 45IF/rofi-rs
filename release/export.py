#!/usr/bin/env python3
"""Stage an allowlisted GitHub source candidate outside the private Git history."""

import argparse
import csv
import hashlib
import json
from pathlib import Path
import re
import shutil

ROOT = Path(__file__).resolve().parents[1]
SCRIPT_FILES = (
    "benchmarks/gui/keyboard.c", "benchmarks/gui/presentation.c",
    "benchmarks/gui/report.py", "benchmarks/gui/run.sh", "benchmarks/gui/runner.py",
    "benchmarks/gui/sentinel.c", "benchmarks/gui/test_runner.py", "benchmarks/gui/virtual-keyboard.xml",
    "benchmarks/optimization/phases.py", "benchmarks/production/offscreen.py",
    "benchmarks/production/native_protocol_test.py", "benchmarks/render.py",
)
SENSITIVE = re.compile(
    r"/(?:home|Users)/[\w.-]+/|/(?:run/user|mnt|media)/\d+/|"
    r"/tmp/(?:(?:tmp|rofi-[^ /]+)\.[A-Za-z0-9]{6,}|[^ /]+/[^ \"]+\.sock)|"
    r"HYPRLAND_INSTANCE_SIGNATURE[^\n]*=[A-Za-z0-9_]{20,}|"
    r"-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----|\b(?:AKIA|ASIA)[A-Z0-9]{16}\b|"
    r"\b(?:gh[pousr]_|github_pat_|xox[baprs]-)[A-Za-z0-9_-]{20,}\b|"
    r"https?://[^/\s:@]+:[^/\s@]+@"
)


def sha256(contents):
    return hashlib.sha256(contents).hexdigest()


def public_data(source, description):
    state_bytes = (source / "results.json").read_bytes()
    state = json.loads(state_bytes)
    records = state["samples"]
    if (state["status"] != "complete" or len(records) != 180
            or not state["settings"]["matched"] or state["settings"]["trace"]):
        raise ValueError("Expected 60 complete untraced matched triplets")
    expected = {
        (sample["iteration"], sample["order"], sample["implementation"], metric): value
        for sample in records for metric, value in sample["metrics"].items()
    }
    observed = {}
    with (source / "results.csv").open(newline="") as stream:
        for record in csv.DictReader(stream):
            key = (int(record["iteration"]), int(record["order"]),
                   record["implementation"], record["metric"])
            if key in observed:
                raise ValueError(f"Duplicate measurement key {key}")
            observed[key] = float(record["value"])
    if len(expected) != 3600 or expected != observed:
        raise ValueError("CSV and JSON measurements disagree")
    return {
        "dataset": description,
        "original_json_sha256": sha256(state_bytes),
        "csv_sha256": sha256((source / "results.csv").read_bytes()),
        "iterations": 60,
        "warmups": state["settings"]["warmups"],
        "fixture_entries": state["fixture_entries"],
        "dimensions": state["buffer_dimensions"],
        "font": state["font_profile"],
        "search_cycles": state["settings"]["search_cycles"],
        "icon_hashes": state["icons"]["hashes"],
        "binary_hashes": {name: info["sha256"] for name, info in state["binaries"].items()},
        "metrics": state["metrics"],
        "summary": state["summary"],
    }


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")


def update_public_data(source, target, description, production=False):
    data = public_data(source, description)
    result = target / "results.json"
    if result.exists() and json.loads(result.read_text())["original_json_sha256"] != data["original_json_sha256"]:
        raise ValueError(f"Existing benchmark archive has a different source: {target.relative_to(ROOT)}")
    if production:
        data["presentation_validation"] = json.loads((source / "results.json").read_text())["presentation_validation"]
    target.mkdir(parents=True, exist_ok=True)
    write_json(result, data)
    shutil.copyfile(source / "results.csv", target / "results.csv")
    charts = target / "charts"
    charts.mkdir(exist_ok=True)
    for chart in sorted((source / "charts").glob("*.svg")):
        shutil.copyfile(chart, charts / chart.name)


def allowlist():
    paths = [ROOT / path for path in (
        ".gitignore", "README.md", "LICENSE", "CHANGELOG.md", "CONTRIBUTING.md", "THIRD_PARTY_NOTICES.md",
        ".github/ISSUE_TEMPLATE/bug_report.yml", ".github/ISSUE_TEMPLATE/feature_request.yml",
        ".github/pull_request_template.md", ".github/workflows/ci.yml", ".github/workflows/release-build.yml",
        "docs/compatibility.md", "docs/audit.md",
        "release/export.py", "release/check.sh", "release/package.sh", "release/v0.1.0.md",
        "benchmarks/gui/README.md", "benchmarks/public/README.md",
        "benchmarks/public/results.csv", "benchmarks/public/results.json",
        "benchmarks/production/REPORT.md", "rust/reference/drun/LICENSE.rofi",
        "rust/reference/drun/search.c", "rust/reference/catalog/visibility.c",
        *SCRIPT_FILES,
    )]
    paths.extend(sorted((ROOT / "benchmarks/public/charts").glob("*.svg")))
    production = ROOT / "benchmarks/public/production"
    if production.is_dir():
        paths.extend(production / name for name in ("README.md", "results.csv", "results.json", "phases.csv"))
        paths.extend(sorted((production / "charts").glob("*.svg")))
    paths.extend(ROOT / "benchmarks/production/offscreen" / name
                 for name in ("REPORT.md", "results.csv", "results.json"))
    for name in ("app", "native-wayland", "desktop-catalog", "drun-search"):
        crate = ROOT / "rust" / name
        paths.extend(crate / file for file in ("Cargo.toml", "Cargo.lock", ".gitignore"))
        for directory in ("src", "tests", "examples", "include", "protocols"):
            paths.extend(sorted(p for p in (crate / directory).rglob("*")
                                if p.suffix in {".rs", ".c", ".h", ".css", ".xml"}))
    paths.append(ROOT / "rust/native-wayland/build.rs")
    return paths


def export(destination):
    baseline = ROOT / "benchmarks/results.json"
    baseline_bytes = baseline.read_bytes()
    baseline_digest = json.loads(baseline_bytes).get("archived_results_sha256", sha256(baseline_bytes))
    if not re.fullmatch(r"[a-f0-9]{64}", baseline_digest):
        raise ValueError("Invalid benchmark provenance checksum")
    # The runner anchors resumed runs to this file's bytes. Publish provenance,
    # leaving private headless measurements and paths in the development archive.
    anchor = {"description": "Historical headless benchmark provenance",
              "archived_results_sha256": baseline_digest}
    sources = []
    for path in allowlist():
        relative = path.relative_to(ROOT)
        if path.is_symlink() or path.resolve().relative_to(ROOT) != relative:
            raise ValueError(f"Symlink in allowlist: {relative}")
        content = path.read_text()
        if SENSITIVE.search(content):
            raise ValueError(f"Potential machine-specific path in {relative}")
        sources.append((path, relative))
    destination.mkdir(parents=True, exist_ok=False)
    for source, relative in sources:
        target = destination / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        target.chmod(0o755 if source.stat().st_mode & 0o111 else 0o644)
    write_json(destination / "benchmarks/results.json", anchor)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, nargs="?")
    parser.add_argument("--refresh-benchmark-data", action="store_true")
    parser.add_argument("--production-run", type=Path, help="directory containing the verified matched run")
    args = parser.parse_args()
    if args.refresh_benchmark_data:
        update_public_data(ROOT / "benchmarks/native-wayland/results", ROOT / "benchmarks/public",
                           "60 matched Hyprland triplets on the native Wayland prototype")
    if args.production_run is not None:
        update_public_data(args.production_run, ROOT / "benchmarks/public/production",
                           "60 matched Hyprland triplets on the revised native Wayland backend",
                           production=True)
    if args.destination is not None:
        export(args.destination)
    elif not args.refresh_benchmark_data and args.production_run is None:
        parser.error("Specify a new destination, --refresh-benchmark-data or --production-run")


if __name__ == "__main__":
    main()
