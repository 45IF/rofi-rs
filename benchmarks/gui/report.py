"""Summarize live GUI observations while leaving the headless baseline intact."""

import csv
import importlib.util
import json
from pathlib import Path
import statistics

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location('baseline_render', HERE.parent / 'render.py')
PLOTS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PLOTS)


def percentile(values, fraction):
    ordered = sorted(values)
    position = (len(ordered) - 1) * fraction
    low = int(position)
    return ordered[low] + (ordered[min(low + 1, len(ordered) - 1)] - ordered[low]) * (position - low)


def distribution(values):
    return dict(n=len(values), mean=statistics.mean(values), median=statistics.median(values),
                sd=statistics.stdev(values), p05=percentile(values, .05), p25=percentile(values, .25),
                p75=percentile(values, .75), p95=percentile(values, .95), p99=percentile(values, .99),
                min=min(values), max=max(values))


def aggregate(state):
    if state['status'] != 'complete' or state.get('mode') == 'smoke':
        return []
    result = []
    for key, title, unit in state['metrics']:
        left, right = [{s['iteration']: s['metrics'][key] for s in state['samples'] if s['implementation'] == impl}
                       for impl in ('rofi', 'rofi-rs')]
        if left.keys() != right.keys() or len(left) < 60:
            raise ValueError(f'Incomplete paired coverage for {key}')
        a, b = [distribution(list(group.values())) for group in (left, right)]
        delta = b['median'] - a['median']
        result.append(dict(key=key, title=title, unit=unit, baseline='rofi',
                           measurements={'rofi': a, 'rust_release': b}, median_delta=delta,
                           paired_delta=distribution([right[i] - left[i] for i in left]),
                           median_delta_pct=100 * delta / a['median'] if a['median'] else None))
    return result


def dimensions(samples):
    result = {}
    for stage in ('catalog_frame', 'first_frame', 'filtered_frame'):
        result[stage] = {}
        for impl in ('rofi', 'rofi-rs', 'native') if any(s['implementation'] == 'native' for s in samples) else ('rofi', 'rofi-rs'):
            frames = [(s['first_input']['frame'] if stage == 'filtered_frame' else s[stage])
                      for s in samples if s['implementation'] == impl]
            result[stage][impl] = sorted({f"{frame['width']}×{frame['height']} at buffer scale {frame['scale']}"
                                          for frame in frames})
    return result


def write_raw(state, output):
    (output / 'results.json').write_text(json.dumps(state, indent=2) + '\n')
    with (output / 'results.csv').open('w', newline='') as stream:
        writer = csv.writer(stream)
        writer.writerow(['iteration', 'order', 'implementation', 'metric', 'unit', 'value'])
        for sample in state['samples']:
            for key, _, unit in state['metrics']:
                writer.writerow([sample['iteration'], sample['order'], sample['implementation'], key, unit, sample['metrics'][key]])


def save(state, output):
    if state.get('settings', {}).get('native_bin'):
        save_three_way(state, output)
        return
    summary = aggregate(state)
    labels = state.get('labels', {'rofi': 'System Rofi', 'rust_release': 'rofi-rs'})
    state['summary'] = summary
    state['buffer_dimensions'] = dimensions(state['samples'])
    write_raw(state, output)
    report = ['# Live Rofi and rofi-rs GUI benchmark', '', f"**Status** `{state['status']}`. Started {state['started_utc']}.", '']
    settings = state.get('settings', {})
    resumed = state.get('resumed_from')
    if resumed:
        report += [f"This run retained {resumed['pairs']} complete pairs from `{resumed['directory']}`. Launcher hashes, benchmark helpers, fixture and display settings must match before any additional pairs are collected.", '']
    if settings.get('trace'):
        report += ['Phase tracing was enabled. Treat latency and resource values as diagnostic and use an untraced run for performance claims.', '']
    if settings.get('matched') and state['status'] == 'complete':
        report += ['Matched geometry passed. The catalog and query frames used 420×318 scale-1 buffers and contained six default marker bands or one query marker band.', '']
    report += presentation_lead_note(state)
    if state.get('mode') == 'smoke':
        report += ['This smoke test checks the live measurement path with one warm-up pair and three measured pairs. The CSV and JSON contain diagnostic samples. Comparative statistics require a separate full run.', '']
    if state['status'] != 'complete':
        report += [state['reason'], '',
                   f"{len(state['samples']) // 2} complete pairs were recorded. Comparative statistics require at least 60 complete pairs.", '',
                   'The runner emits measured rows only after a complete pair. See the parent GUI README for the terminal command.', '']
        if (output / 'diagnostics').is_dir():
            report += ['[Failed sample and keyboard diagnostics](diagnostics/)', '']
    elif state.get('mode') == 'smoke':
        report += [f"{len(state['samples']) // 2} measured pairs completed.", '']
    else:
        environment = state['environment']
        report += [f"{len(state['samples']) // 2} complete pairs followed {state['settings']['warmups']} warm-up pairs. Each sample ran a one-shot launcher with a private empty application cache. The monitor, kernel, compiler, power profile, compositor and binary hashes are recorded in the JSON file.", '',
                   f"Measured on {environment.get('model') or 'the current host'}, kernel `{environment['kernel']}`, power profile `{environment.get('power_profile')}`.", '',
                   f"| Endpoint | Unit | {labels['rofi']} median | {labels['rust_release']} median | Absolute Δ | Δ % | Median paired Δ |",
                   '| --- | --- | ---: | ---: | ---: | ---: | ---: |']
        for item in summary:
            left, right = [item['measurements'][impl]['median'] for impl in ('rofi', 'rust_release')]
            fmt = PLOTS.number
            report.append(f"| {item['title']} | {item['unit']} | {fmt(left)} | {fmt(right)} | {fmt(item['median_delta'])} | {PLOTS.relative(item['median_delta_pct'])} | {fmt(item['paired_delta']['median'])} |")
        report += ['', '## Variability', '', '| Endpoint | Implementation | Unit | Mean | Sample SD | P95 | P99 |',
                   '| --- | --- | --- | ---: | ---: | ---: | ---: |']
        for item in summary:
            for impl, name in labels.items():
                measurements = item['measurements'][impl]
                stats = ' | '.join(PLOTS.number(measurements[k]) for k in ('mean', 'sd', 'p95', 'p99'))
                report.append(f"| {item['title']} | {name} | {item['unit']} | {stats} |")
        report += ['', '## Equivalence checks', '', f"| Frame | {labels['rofi']} buffer | {labels['rust_release']} buffer |", '| --- | --- | --- |']
        for stage, implementations in state['buffer_dimensions'].items():
            report.append(f"| {stage.replace('_', ' ')} | {', '.join(implementations['rofi'])} | {', '.join(implementations['rofi-rs'])} |")
        flags = {s['first_frame']['flags'] for s in state['samples']}
        report += ['', f"First-frame presentation flags observed were {', '.join(str(flag) for flag in sorted(flags))}. The JSON contains timing for every injected key and the compositor’s flags for its corresponding frame.", '',
                   'Search CPU covers a fixed number of settled z and Backspace transitions, including waits for presentation. CPU time records actual process CPU during that interval. Peak RSS is Linux’s high-water RSS through the search phase. The probe adds bookkeeping and transient shared-memory inspection to both launchers. A comparison of uninstrumented resource use would need an independent trace or separately controlled runs.', '']
    if resumed:
        report += ['## Segment comparison', '',
                   '| Measured pairs | Pairs collected | Reference first frame | Candidate first frame | Reference steady search | Candidate steady search |',
                   '| --- | ---: | ---: | ---: | ---: | ---: |']
        for segment in state['segments']:
            low, high = segment['first_pair'], segment['last_pair']
            samples = [s for s in state['samples'] if low <= s['iteration'] <= high]
            medians = []
            for key in ('first_present_ms', 'search_ms'):
                for impl in ('rofi', 'rofi-rs'):
                    values = [s['metrics'][key] for s in samples if s['implementation'] == impl]
                    medians.append(f'{statistics.median(values):.3f} ms' if values else '—')
            report.append(f"| {low}–{high} | {len(samples) // 2} | {' | '.join(medians)} |")
        report += ['', 'The JSON records each segment’s start time and load samples. Check the segment medians for session drift before interpreting pooled statistics.', '']
    report += ['The preserved headless baseline remains identified by SHA-256 `' + state['baseline_sha256'] + '`.', '',
               '[Raw and aggregated JSON](results.json) · [Raw CSV](results.csv) · [Startup](charts/startup.svg) · [Input and launch](charts/interaction.svg) · [Memory](charts/memory.svg) · [CPU](charts/cpu.svg)']
    (output / 'REPORT.md').write_text('\n'.join(report) + '\n')
    chart_dir = output / 'charts'
    chart_dir.mkdir(exist_ok=True)
    groups = {'startup': ('First frames and interactive readiness', lambda key: key in {'first_present_ms', 'catalog_present_ms', 'focus_ms', 'interactive_ms'}),
              'interaction': ('Input-to-presentation and application launch', lambda key: key in {'first_input_ms', 'search_ms', 'clear_ms', 'key_transport_ms', 'launch_ms', 'launch_client_ms'}),
              'memory': ('Launcher memory', lambda key: 'kib' in key),
              'cpu': ('Launcher CPU', lambda key: 'cpu' in key)}
    for name, (title, includes) in groups.items():
        values = [(item['title'], item) for item in summary if includes(item['key'])]
        caption = ('Box spans P25–P75, line marks median, whiskers span P05–P95. Each row has its own scale.'
                   if values else 'This run has no comparative distributions. See REPORT.md for run details.')
        PLOTS.chart(chart_dir / f'{name}.svg', title, caption, values, names=list(labels.values()))


def presentation_lead_note(state):
    leads = [event['lead_ns'] for sample in state['samples'] for event in sample.get('presentation_leads', [])]
    if not leads:
        return []
    return [f"{len(leads)} hardware-confirmed presentation timestamps led the launcher callback clock read. "
            f"The largest lead was {max(leads) / 1000:.3f} µs. The reported timestamps were kept as measured.", '']


def save_three_way(state, output):
    labels = {'rofi': 'System Rofi', 'rofi-rs': 'GTK rofi-rs', 'native': 'Native Wayland rofi-rs'}
    comparisons = (('rofi', 'rofi-rs'), ('rofi', 'native'), ('rofi-rs', 'native'))
    samples = state['samples']
    summary = []
    if state['status'] == 'complete' and state['mode'] == 'full':
        for key, title, unit in state['metrics']:
            groups = {name: {s['iteration']: s['metrics'][key] for s in samples if s['implementation'] == name}
                      for name in labels}
            reference = groups['rofi']
            if len(reference) < 60 or len(samples) != 3 * len(reference) or any(set(g) != set(reference) for g in groups.values()):
                raise ValueError(f'Incomplete three-way coverage for {key}')
            summaries = {name: distribution(list(values.values())) for name, values in groups.items()}
            deltas = {}
            for left, right in comparisons:
                baseline, candidate = [summaries[name]['median'] for name in (left, right)]
                deltas[left + ':' + right] = dict(paired=distribution([groups[right][i] - groups[left][i] for i in reference]),
                                                  delta_pct=100 * (candidate - baseline) / baseline if baseline else None)
            summary.append(dict(key=key, title=title, unit=unit, measurements=summaries, deltas=deltas))
    state['summary'] = summary
    state['buffer_dimensions'] = dimensions(samples)
    write_raw(state, output)
    report = ['# System Rofi, GTK and native Wayland', '', f"**Status** `{state['status']}`. Started {state['started_utc']}.", '',
              f"Recorded {len(samples) // 3} complete triplets. The six execution orders are balanced in each full run.", '']
    if state['status'] != 'complete':
        report += [state['reason'], '']
    elif not summary:
        report += ['Smoke test data is diagnostic. A full unattended run is required for comparative distributions.', '']
    else:
        report += ['All measured catalog and query frames passed the 420×318 scale-1 and six/one marker-band checks. The clients used the same fixture, Pango font setting and Wayland presentation probe. Native uses a keyboard-only panel with flat colors. Minor text and decoration differences remain across renderers.', '',
                   '| Endpoint | Unit | System Rofi median / P95 | GTK median / P95 | Native median / P95 | Native vs system | Native vs GTK |',
                   '| --- | --- | ---: | ---: | ---: | ---: | ---: |']
        for metric in summary:
            values = [f"{PLOTS.number(m['median'])} / {PLOTS.number(m['p95'])}" for m in metric['measurements'].values()]
            for left in ('rofi', 'rofi-rs'):
                delta = metric['deltas'][left + ':native']
                values.append(f"{PLOTS.number(delta['paired']['median'])} ({PLOTS.relative(delta['delta_pct'])})")
            report.append(f"| {metric['title']} | {metric['unit']} | {' | '.join(values)} |")
        report += ['', 'Delta cells give the median within-triplet difference and the percentage difference between marginal medians. JSON includes standard deviations and tail percentiles. PSS and RSS are compared with the same probe active.', '']
    report += presentation_lead_note(state)
    if state['settings'].get('trace'):
        report += ['Phase tracing was active. Use an untraced run for performance claims.', '']
    charts = output / 'charts'
    charts.mkdir(exist_ok=True)
    for left, right in comparisons:
        for category, matches in [('startup', lambda k: k in ('first_present_ms', 'catalog_present_ms', 'interactive_ms')),
                                  ('interaction', lambda k: k in ('first_input_ms', 'search_ms', 'clear_ms', 'launch_ms')),
                                  ('resources', lambda k: k in ('idle_rss_kib', 'idle_pss_kib', 'peak_rss_kib', 'startup_cpu_ms', 'search_cpu_ms'))]:
            rows = [(m['title'], dict(unit=m['unit'], baseline=left,
                                     measurements={left: m['measurements'][left], 'rust_release': m['measurements'][right]}))
                    for m in summary if matches(m['key'])]
            PLOTS.chart(charts / f'{left}-vs-{right}-{category}.svg', category.capitalize(),
                        'Box spans P25–P75. Whiskers span P05–P95. Each row has its own scale.' if rows
                        else 'Comparative distributions require a complete full run.', rows, [labels[left], labels[right]])
    report += ['[Raw and aggregated JSON](results.json) · [Raw CSV](results.csv) · [Pairwise charts](charts/)']
    (output / 'REPORT.md').write_text('\n'.join(report) + '\n')
