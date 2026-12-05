"""Render the Markdown and static SVG deliverables from results.json data."""

import argparse
from html import escape
import json
from pathlib import Path
import shlex

RUST = 'rust_release'
ORIGINAL = 'system_rofi'


def number(value):
    if value is None:
        return '—'
    if value == 0:
        return '0'
    if abs(value) >= 1000:
        return f'{value:,.1f}'
    if abs(value) < .001:
        return f'{value:.2g}'
    return f'{value:.3f}'


def relative(value):
    return '—' if value is None else f'{value:+.1f}%'


def measurements(state, phase, workload):
    return next(row for row in state['summary'] if (row['phase'], row['workload']) == (phase, workload))


def chart(path, title, caption, items, names):
    width = 930
    height = 100 + 93 * len(items) if items else 170
    palette = ['#566ca0', '#16816b']
    texts = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-labelledby="title desc">',
             f'<title id="title">{escape(title)}</title><desc id="desc">{escape(caption)}</desc>',
             '<rect width="100%" height="100%" fill="#fafbfc"/>',
             '<g font-family="system-ui, sans-serif" fill="#1d2633">']

    def label(x, y, value, size=13, **attrs):
        extra = ' '.join(f'{key.replace("_", "-")}="{val}"' for key, val in attrs.items())
        texts.append(f'<text x="{x}" y="{y}" font-size="{size}" {extra}>{escape(str(value))}</text>')

    def line(x1, y1, x2, y2, color, size=1):
        texts.append(f'<line x1="{x1:.2f}" y1="{y1:.2f}" x2="{x2:.2f}" y2="{y2:.2f}" stroke="{color}" stroke-width="{size}"/>')

    label(22, 32, title, 22, font_weight='700')
    label(22, 55, caption)
    if items:
        for index, name in enumerate(names):
            x = 25 + index * 240
            texts.append(f'<rect x="{x}" y="71" width="14" height="11" fill="{palette[index]}"/>')
            label(x + 21, 81, name, 12)
    else:
        label(22, 106, 'No samples in this run.', 16, font_weight='600')
    for i, (name, data) in enumerate(items):
        top = 96 + i * 93
        origin, span = 322, 544
        maximum = max(m['p95'] for m in data['measurements'].values()) or 1
        limit = maximum * 1.12
        label(22, top + 37, name, 13, font_weight='600')
        for tick in range(5):
            x = origin + tick * span / 4
            line(x, top + 7, x, top + 57, '#d9dfe9')
            label(x, top + 74, number(limit * tick / 4), 11, text_anchor='middle')
        label(910, top + 74, data['unit'], 11, text_anchor='end')
        for j, impl in enumerate((data['baseline'], RUST)):
            y, color = top + 22 + j * 24, palette[j]
            m = data['measurements'][impl]
            x = {key: origin + span * m[key] / limit for key in ('p05', 'p25', 'median', 'p75', 'p95')}
            line(x['p05'], y, x['p95'], y, color, 2)
            line(x['p05'], y - 4, x['p05'], y + 4, color, 2)
            line(x['p95'], y - 4, x['p95'], y + 4, color, 2)
            texts.append(f'<rect x="{x["p25"]:.2f}" y="{y - 7}" width="{max(1, x["p75"] - x["p25"]):.2f}" height="14" fill="{color}" fill-opacity=".35" stroke="{color}"/>')
            line(x['median'], y - 9, x['median'], y + 9, color, 3)
    texts.append('</g></svg>')
    path.write_text('\n'.join(texts) + '\n')


def chart_files(state, output):
    output = output / 'charts'
    output.mkdir(exist_ok=True)
    entries = {
        'startup.svg': ('Live Wayland startup', ('gui_commit', 'gui_focus')),
        'catalog.svg': ('Headless catalog pipeline and isolated discovery', ('catalog', 'scan', 'parse', 'prepare')),
        'memory.svg': ('Headless memory', ('catalog_peak', 'idle_rss', 'search_rss', 'search_peak')),
        'search.svg': ('Prepared-catalog search wall time', ('search',)),
        'cpu.svg': ('Headless CPU use', ('catalog_cpu', 'idle_cpu', 'search_cpu', 'search_cpu_util')),
    }
    for filename, (title, phases) in entries.items():
        items = [(f"{state['metric_definitions'][r['phase']][0]} · {r['workload']}", r)
                 for r in state['summary'] if r['phase'] in phases]
        caption = 'Box spans P25–P75, line marks median, whiskers span P05–P95. Each row has its own scale.'
        if not items:
            caption = 'Live Hyprland measurement was unavailable. The report lists the unsupported endpoints.'
        chart(output / filename, title, caption, items,
              ['System Rofi' if filename == 'startup.svg' else 'C reference', 'Rust release'])


def binary_totals(binaries, prefix):
    cli, gui = (binaries.get(f'{prefix}_rust_{part}') for part in ('cli', 'gui'))
    if not cli or not gui:
        return None
    libraries = {line.split('=>', 1)[0].strip() for item in (cli, gui) for line in item['ldd'] if '=>' in line}
    return {'bytes': cli['bytes'] + gui['bytes'], 'stripped_bytes': cli['stripped_bytes'] + gui['stripped_bytes'],
            'linked_so_count': len(libraries), 'needed': set(cli['needed']) | set(gui['needed'])}


def ratio_text(delta):
    if delta is None:
        return 'relative difference undefined at a zero baseline'
    trend = 'lower' if delta < 0 else 'higher' if delta > 0 else 'equal'
    return f'{abs(delta):.1f}% {trend}' if delta else trend


def generate_section(state, output):
    bins = state['binaries']
    base = bins['system_rofi']
    deployed = binary_totals(bins, 'installed')
    ref = measurements(state, 'search', 'single')
    cat = measurements(state, 'catalog', 'empty')
    report = ['## Benchmarks', '',
              f"We measured the release build on a ThinkPad T14 Gen 1. Each headless result is the median of {cat['measurements'][RUST]['n']} paired samples per implementation. The C reference reproduces the repository’s Rofi-derived `drun` stages. The installed `/usr/bin/rofi` was measured directly for binary characteristics.", '',
              '| Measurement | Baseline | Rust | Rust Δ |', '| --- | ---: | ---: | ---: |']
    if deployed:
        report.append(f"| Installed executable bytes, Rofi 2.1.2 vs Rust CLI and GUI | {base['bytes']:,} | {deployed['bytes']:,} | {relative(100 * (deployed['bytes'] / base['bytes'] - 1))} |")
    for row in (cat, ref, measurements(state, 'search', 'multi'), measurements(state, 'search', 'miss')):
        a, b = [row['measurements'][impl]['median'] for impl in (row['baseline'], RUST)]
        name = f"C reference vs Rust · {state['metric_definitions'][row['phase']][0].lower()} ({row['workload']})"
        report.append(f"| {name} | {number(a)} {row['unit']} | {number(b)} {row['unit']} | {relative(row['median_delta_pct'])} |")
    report += ['', 'The installed Rofi executable occupies less space than the combined Rust CLI and GUI. The Rust project targets application launching and its own file-search mode. Rofi’s `dmenu`, `run`, window switching, and script modes are outside this comparison.', '',
               'The current dataset has no verified visible-frame, input-to-render, or launch-on-Enter comparison between the installed launchers.', '',
               '[Methodology](benchmarks/README.md) · [Full report](benchmarks/REPORT.md) · [Raw samples](benchmarks/results.csv)']
    (output / 'README_SECTION.md').write_text('\n'.join(report) + '\n')


def render(state, output):
    env, build = state['environment'], state['build']
    bins = state['binaries']
    base = bins['system_rofi']
    fresh, deployed = [binary_totals(bins, v) for v in ('fresh', 'installed')]
    source = state['source']
    cpu = {item['field'].rstrip(':'): item['data'] for item in json.loads(env['cpu'])['lscpu']}
    host = env['model'] or 'unknown model'
    report = ['# Rofi and rofi-rs benchmark report', '',
              f"The `{env['system_rofi_version'].removeprefix('Version: ')}` system Rofi executable is smaller than the combined Rust launcher binaries. This run measures the Rust application catalog and both prepared search engines on a deterministic fixture. The performance of the two installed GUIs remains undetermined.", '',
              '## Environment and build', '',
              f"- {host}, {cpu.get('Model name', 'unknown CPU')}, {cpu.get('Core(s) per socket', '?')} cores per socket, {len(env['affinity_cpus'])} logical CPUs visible to the runner, {env['memory'].split(':', 1)[1].strip()} RAM reported by Linux.",
              f"- Arch Linux, kernel `{env['kernel']}`, power profile `{env['power_profile']}`, governor `{env['cpu_governor']}`, scaling policy `{env['cpu_min_khz']}–{env['cpu_max_khz']} kHz` at capture.",
              f"- Installed packages were `{(env['packages'] or '').replace(chr(10), '`, `')}`.",
              f"- Build compiler `{env['rustc'].splitlines()[0]}`, compiler Git hash `{next(line.split()[-1] for line in env['rustc'].splitlines() if line.startswith('commit-hash:'))}`, `{env['cargo']}`, C compiler `{env['cc']}`.",
              f"- Project Git commit `{source['git_commit'] or 'unavailable'}`. Project `rust/` source snapshot SHA-256 `{source['source_sha256']}` across {source['source_file_count']} files. Cargo lockfile SHA-256 `{source['lock_sha256']}`.",
              f"- The actual GUI release flags were `{', '.join(build['rustc_codegen_flags']['rofi_rs_drun'][0])}`. C reference compiler flags were `{shlex.join(build['c_flags'])}`. Exact resolved dependency versions were checked against the project lockfile.",
              f"- Run started at `{env['utc_start']}` UTC. Linux one-minute load average at measurement start and finish was {state['load_average_at_measurement_start'][0]:.2f} and {state['load_average_at_end'][0]:.2f}.", '']
    if build['patch_sources']:
        report.append('The sandbox build used existing local crate checkouts via temporary Cargo path overrides. The result file records each override’s version, Git commit and working-tree status. Both production binaries were built from a scratch copy of the current source, and the installed executables were inspected in place.')
    if not source['git_commit']:
        report.append('This source tree has no Git metadata. The snapshot digest identifies the measured source.')
    report += ['', '## Method and coverage', '',
               f"Each microbenchmark used {state['workload']['warmup_iterations']} warm-ups and {state['workload']['iterations']} measured pairs with alternating execution order. Catalog processes read the same 256 synthetic `.desktop` files. Search batches ran each query sequence {state['workload']['rounds_per_batch']} times against the same ordered rows. Every measured catalog stdout was checked byte-for-byte, and every query’s ordered row IDs were checked before timing and batch checksummed during timing.", '',
               'The empty and seeded cases differ in launch history. Both use a warmed OS page cache after repeated fixture access. The seeded case reads the same two history entries using Rofi’s `rofi3.druncache` format. A populated desktop metadata cache is a separate state. The benchmark left it disabled in the optional live command and Rust rebuilds its catalog. Running processes and OS caches were left intact.', '',
               '`results.json` contains the exact sample boundaries, machine and build metadata, SHA-256 hashes, raw rows, summary distributions, paired deltas, and medians split by execution order. `results.csv` contains the same raw sample values. Values below are sample statistics. P99 is a tail indicator based on roughly the largest measured observation at this sample size. Δ uses Rust minus the named baseline and divides by the baseline median for percentage changes.', '',
               f"**Live GUI status.** {state['live_gui']}.", '',
               '| Endpoint | Coverage |', '| --- | --- |',
               '| First physically visible or compositor-presented frame | Requires verified presentation feedback or external observation. The optional protocol probe records client buffer commit only. |',
               '| Interactive readiness and complete GUI list | Wayland focus can be probed with `--live-gui`. Input handling and list completeness require end-to-end verification. |',
               '| GUI idle/peak/search RSS and CPU | Current data covers headless catalog and search workers. Optional live sampling covers only first-commit RSS. |',
               '| Rapid key input and input-to-render | Search burst replays successive query strings in-process. GUI input injection and rendered-result observation were unavailable. |',
               '| Desktop metadata cache and resident show | Empty and seeded history profiles were measured. OS cache-cold, paired desktop-cache, and resident GUI show were unavailable. |',
               '| Confirmed selection to application spawn | Requires an isolated GUI input source and timestamping a fixture process after activation. Unmeasured. |',
               '| CPU counters | Linux child rusage, schedstat, and process CPU clocks were used. Hardware performance counters were unmeasured. |', '',
               '## Executable characteristics', '',
               '| Executable | Bytes | Stripped copy bytes | Direct ELF NEEDED | Resolved shared objects |',
               '| --- | ---: | ---: | ---: | ---: |']
    labels = {'system_rofi': 'System `/usr/bin/rofi`', 'fresh_rust_cli': 'Fresh Rust frontend',
              'fresh_rust_gui': 'Fresh Rust GTK GUI', 'installed_rust_cli': 'Installed Rust frontend',
              'installed_rust_gui': 'Installed Rust GTK GUI'}
    for name, item in bins.items():
        report.append(f"| {labels[name]} | {item['bytes']:,} | {item['stripped_bytes']:,} | {len(item['needed'])} | {item['linked_so_count']} |")
    for item, name in ((deployed, 'Installed'), (fresh, 'Fresh')):
        if item:
            change = 100 * (item['bytes'] - base['bytes']) / base['bytes']
            report.append(f"| {name} Rust pair, dependency union | {item['bytes']:,} | {item['stripped_bytes']:,} | {len(item['needed'])} | {item['linked_so_count']} |")
            report += ['', f"The {name.lower()} Rust pair occupies {item['bytes'] - base['bytes']:+,} bytes compared with system Rofi ({relative(change)}).", ''] if name == 'Fresh' else []
    if deployed:
        report += ['', f"The installed Rust pair occupies {deployed['bytes'] - base['bytes']:+,} bytes compared with system Rofi ({relative(100 * (deployed['bytes'] / base['bytes'] - 1))})."]
        stripped_delta = deployed['stripped_bytes'] - base['stripped_bytes']
        resolved_delta = deployed['linked_so_count'] - base['linked_so_count']
        report.append(f"After stripping, the difference is {stripped_delta:+,} bytes ({relative(100 * stripped_delta / base['stripped_bytes'])}). The installed Rust pair resolves {resolved_delta:+d} shared objects ({relative(100 * resolved_delta / base['linked_so_count'])}).")
        checks = [bins[f'installed_rust_{name}']['sha256'] == bins[f'fresh_rust_{name}']['sha256'] for name in ('cli', 'gui')]
        report.append(f"Installed and freshly built SHA-256 match status was frontend **{checks[0]}**, GUI **{checks[1]}**.")
    report += ['', 'Shared-object counts use `ldd` and exclude the loader and VDSO. They omit runtime loading such as the Rust launch path’s GIO lookup. Stripping ran on temporary copies. System Rofi uses a single executable that supports additional modes, while GTK and the separate frontend contribute to the Rust pair’s footprint.', '',
               '## Paired performance', '',
               '| Metric / workload | Baseline | Unit | Baseline median | Rust median | Δ | Δ % | Median paired Δ |',
               '| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |']
    for row in state['summary']:
        if row['phase'] == 'query':
            continue
        metric, baseline = state['metric_definitions'][row['phase']][0], row['baseline']
        a, b = [row['measurements'][k]['median'] for k in (baseline, RUST)]
        label = 'System Rofi' if baseline == ORIGINAL else 'C reference'
        report.append(f"| {metric} · {row['workload']} | {label} | {row['unit']} | {number(a)} | {number(b)} | {number(row['median_delta'])} | {relative(row['median_delta_pct'])} | {number(row['paired_delta']['median'])} |")
    report += ['', '### Statistical variability', '',
               '| Metric / workload | Implementation | Unit | n | Mean | Median | Sample SD | P95 | P99 |',
               '| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |']
    for row in state['summary']:
        if row['phase'] == 'query':
            continue
        metric = state['metric_definitions'][row['phase']][0]
        for impl, m in row['measurements'].items():
            numbers = ' | '.join(number(m[k]) for k in ('mean', 'median', 'sd', 'p95', 'p99'))
            report.append(f"| {metric} · {row['workload']} | {impl} | {row['unit']} | {m['n']} | {numbers} |")
    report += ['', '### Individual queries', '',
               'Values are µs/query for each position in a repeated query sequence. The JSON includes full distributions.', '',
               '| Query position | C median | C P95 | Rust median | Rust P95 | Rust Δ |',
               '| --- | ---: | ---: | ---: | ---: | ---: |']
    for row in state['summary']:
        if row['phase'] != 'query':
            continue
        a = row['measurements'][row['baseline']]
        b = row['measurements'][RUST]
        report.append(f"| {row['workload']} | {number(a['median'])} | {number(a['p95'])} | {number(b['median'])} | {number(b['p95'])} | {relative(row['median_delta_pct'])} |")
    report += ['', 'Charts show the primary run’s median, interquartile range and P05–P95 whiskers.', '',
               '[Live startup](charts/startup.svg) · [Headless catalog](charts/catalog.svg) · [Memory](charts/memory.svg) · [Search](charts/search.svg) · [CPU](charts/cpu.svg)', '',
               ]
    if 'repeat' in state:
        repeat = state['repeat']
        report += ['## Repeatability', '',
                   f"The first validation run showed an inherited RSS floor and large latency shifts affecting both implementations. The released suite uses a small native parent for catalog RSS and records CPU as well as wall time. We ran the final suite twice with the same fixture, source and sample counts. The repeat started at `{repeat['environment']['utc_start']}` UTC. Each run remains identifiable in the CSV and JSON. The primary tables and charts use the first final run.", '',
                   '| Measurement | Unit | C primary median | Rust primary median | Rust Δ | C repeat median | Rust repeat median | Rust Δ |',
                   '| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |']
        for phase, workload in (('catalog', 'empty'), ('catalog', 'seeded'), ('catalog_peak', 'empty'),
                                ('search', 'single'), ('search', 'multi'), ('search', 'miss'), ('search', 'burst')):
            first = measurements(state, phase, workload)
            second = measurements(repeat, phase, workload)
            fields = []
            for row in (first, second):
                fields.extend((number(row['measurements'][row['baseline']]['median']),
                               number(row['measurements'][RUST]['median']), relative(row['median_delta_pct'])))
            report.append(f"| {state['metric_definitions'][phase][0]} · {workload} | {first['unit']} | {' | '.join(fields)} |")
        report += ['', 'Absolute latency varied across runs, and individual series show broad tails. Catalog profiles also ran at different times. This prevents attributing their elapsed-time difference to the seeded history alone. Use the paired results and repeat when interpreting relative effects. The benchmark kept the existing power policy and scheduler, and the timing data does not identify a specific cause for the drift.', '']
    report += ['## Interpretation and next measurements', '']
    for phase, workload, description in [
        ('catalog', 'empty', 'End-to-end headless catalog wall time for the empty-history profile'),
        ('scan', 'fixture', 'Isolated directory enumeration time'),
        ('parse', 'fixture', 'In-memory desktop entry loading and visibility time'),
        ('prepare', 'fixture', 'Initial search data preparation time'),
        ('search', 'single', 'Single-character ranked search wall time'),
        ('search', 'multi', 'Multi-character ranked search wall time'),
        ('search', 'miss', 'No-match ranked search wall time'),
    ]:
        row = measurements(state, phase, workload)
        report.append(f"- {description} was {ratio_text(row['median_delta_pct'])} for Rust relative to the project’s C reference.")
    report += ['', 'The two discovery phase probes use the same GLib key-file parser and differ in directory and FFI wrapper work. The Rust catalog allocates application fields, locale collation keys and an index. Pre-folding fields and using a bit-parallel distance calculation can improve repeated searches at the cost of more setup work. These are isolated stage measurements and cannot be summed into a GUI startup cost.', '',
               'The remaining hypotheses are compositor scheduling and GTK layout or icon work during the first show, desktop I/O and allocations before catalog readiness, and search or drawing costs on much larger real catalogs. The fastest next check is to collect a paired client commit trace in a dedicated Hyprland session and add presentation feedback plus a verified input-to-render and Enter-to-sentinel-spawn probe. A separate run should vary catalog size and icon cache state and compare resident reopen with each supported Rofi mechanism.', '',
               'The prepared-search result supports continued development of the search engine. A claim of end-user performance gains, or a decision to maintain rofi-rs as an independent project on performance grounds, needs the live startup and interaction comparison. The Rust file-search workflow has a separate feature rationale and was outside the paired `drun` benchmark.', '',
               '[Methodology and architecture](README.md) · [Raw and aggregated JSON](results.json) · [Raw CSV](results.csv) · [README-ready section](README_SECTION.md)']
    (output / 'REPORT.md').write_text('\n'.join(report) + '\n')
    generate_section(state, output)
    chart_files(state, output)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path, default=Path(__file__).resolve().parent, nargs='?')
    parser.add_argument('--repeat-from', type=Path, help='attach a second run from this results.json')
    args = parser.parse_args()
    state = json.loads((args.output / 'results.json').read_text())
    if args.repeat_from:
        repeat = json.loads(args.repeat_from.read_text())
        if any(state[key] != repeat[key] for key in ('source', 'workload', 'metric_definitions', 'validation')):
            parser.error('the repeat must have the same source, fixture, workloads and metrics')
        if 'repeat' in repeat or repeat['environment']['utc_start'] == state['environment']['utc_start']:
            parser.error('provide the results.json of a separate, standalone run')
        from bench import write_data
        state['repeat'] = repeat
        write_data(state, args.output)
    render(state, args.output)
