#!/usr/bin/env python3
"""Summarize diagnostic compositor and toolkit timestamps from a trace run."""

import argparse
import csv
import json
from pathlib import Path
import statistics
from collections import defaultdict

STARTUP = (
    ('cli-main', 'cli-exec', 'CLI dispatch'),
    ('cli-exec', 'gui-main', 'Exec and GTK binary loader'),
    ('settings-start', 'settings-end', 'Read XDG catalog settings'),
    ('gtk-init-start', 'gtk-init-end', 'GTK initialization'),
    ('wayland-connect-start', 'wayland-connect-end', 'Wayland socket connection'),
    ('gtk-init-end', 'layer-shell-ready', 'Layer-shell discovery'),
    ('window-properties-ready', 'widgets-ready', 'Theme and GTK widget setup'),
    ('theme-read-start', 'theme-read-end', 'Read and build stylesheet'),
    ('theme-read-end', 'css-parse-end', 'Parse stylesheet'),
    ('history-start', 'history-end', 'Read launch history'),
    ('desktop-scan-start', 'desktop-scan-end', 'Desktop discovery and parsing'),
    ('desktop-scan-end', 'catalog-sort-end', 'Catalog collation and sorting'),
    ('index-start', 'index-end', 'Prepare index and release input fields'),
    ('widgets-ready', 'catalog-published', 'Time UI waits for catalog publication'),
    ('realize-start', 'realize-end', 'GTK window realization'),
    ('realize-end', 'measure-end', 'Preferred-size and font measurement'),
    ('present-call', 'present-returned', 'Synchronous GTK present call'),
    ('native-main', 'native-connected', 'Native connect and XKB context'),
    ('native-connected', 'native-compose-ready', 'Native locale compose table'),
    ('native-compose-ready', 'native-registry-ready', 'Native registry round trip'),
    ('native-registry-ready', 'native-role-requested', 'Native layer role requests and flush'),
    ('native-role-requested', 'native-config-ready', 'Native XDG settings'),
    ('native-config-ready', 'native-catalog-ready', 'Native complete catalog'),
    ('native-catalog-ready', 'native-ranked', 'Native first ranking'),
    ('native-ranked', 'native-painter-ready', 'Native renderer and font description'),
    ('native-role-requested', 'native-configured', 'Native role to handled configure (overlaps catalog)'),
    ('native-configured', 'native-draw-start', 'Native configure to first draw'),
    ('native-draw-start', 'native-draw-end', 'Native first paint'),
    ('native-layout-start', 'native-header-ready', 'Native Pango layout and first prompt'),
    ('native-draw-end', 'native-buffer-commit', 'Native draw end to commit request'),
    ('layer-role-created', 'layer-configure-ack', 'Wayland role to configure acknowledgement'),
)


def first(events, name):
    return next((e for e in events if e['name'] == name), None)


def analyze(data):
    rows = []
    for sample in data['samples']:
        impl = sample['implementation']
        events = sorted(sample['phases'], key=lambda e: e['ns'])
        if not events:
            continue
        submits = {e['value']: e for e in events if e['name'] == 'buffer-submit'}

        def add(group, metric, before, after):
            if before is None or after is None or after['ns'] < before['ns']:
                return
            fields = dict(iteration=sample['iteration'], implementation=impl, group=group, metric=metric,
                          wall_ms=(after['ns'] - before['ns']) / 1e6)
            for clock in ('process_cpu_ns', 'thread_cpu_ns'):
                if clock in after and clock in before and after[clock] >= before[clock]:
                    fields[clock.replace('_ns', '_ms')] = (after[clock] - before[clock]) / 1e6
            rows.append(fields)

        for start, end, label in STARTUP:
            add('startup', label, first(events, start), first(events, end))
        start = {'ns': sample['start_ns']}
        add('startup', 'Spawn to first loader constructor', start, first(events, 'loader-constructor'))
        for stage in ('first_frame', 'catalog_frame'):
            frame = sample[stage]
            submit = submits.get(frame['serial'])
            add('startup', f'Spawn to {stage} submission', start, submit)
            add('startup', f'{stage} submission to presentation', submit, frame)
        startup = [e for e in events if e['ns'] <= sample['catalog_frame']['ns']]
        for name in ('file-icon', 'theme-icon', 'pango-font-load', 'native-icon'):
            starts = [e for e in startup if e['name'] == name + '-start']
            ends = [e for e in startup if e['name'] == name + '-end']
            for begin, end in zip(starts, ends):
                add('startup operations', name, begin, end)
        interactions = [('first input', sample['first_input'])]
        interactions.extend(('subsequent clear' if record['key'] == 'b' else 'subsequent search', record)
                            for record in sample['search_keys'])
        for group, record in interactions:
            key = {'ns': record['received_ns']}
            submitted = submits.get(record['frame']['serial'])
            if submitted is None:
                continue
            interval = [event for event in events if key['ns'] <= event['ns'] <= submitted['ns']]
            changed = first(interval, 'entry-changed')
            rendered = first(interval, 'render-updated')
            add(group, 'Wayland key delivery to submission', key, submitted)
            add(group, 'Submission to presentation', submitted, record['frame'])
            add(group, 'Wayland key delivery to GTK key signal', key, first(interval, 'gtk-key-pressed'))
            add(group, 'Entry change to ranking complete', changed, first(interval, 'rank-complete'))
            add(group, 'Ranking complete to widget updates complete', first(interval, 'rank-complete'), rendered)
            if rendered:
                update = first([event for event in interval if event['ns'] >= rendered['ns']], 'gtk-update')
                if update:
                    done = [event for event in interval if rendered['ns'] <= event['ns'] <= update['ns']
                            and event['name'] == 'wayland-callback-done']
                    if done:
                        completion = done[-1]
                        requests = [event for event in events if event['name'] == 'frame-callback-request'
                                    and event['value'] == completion['value'] and event['ns'] < completion['ns']]
                        if requests and requests[-1]['ns'] < key['ns']:
                            add(group, 'Widget updates to outstanding pre-key Wayland callback', rendered, completion)
                            add(group, 'Outstanding pre-key Wayland callback to GTK update', completion, update)
            for phase in ('gtk-update', 'gtk-layout', 'gtk-paint', 'frame-callback-request', 'wayland-callback-done'):
                add(group, f'Widget updates complete to {phase}', rendered,
                    first([event for event in interval if rendered is not None and event['ns'] >= rendered['ns']], phase))
            add(group, 'Widget updates complete to submission', rendered, submitted)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('results', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    data = json.loads(args.results.read_text())
    if not data['settings'].get('trace') or not data['samples']:
        parser.error('Supply a live --trace run containing complete pairs or triplets')
    args.output.mkdir(parents=True, exist_ok=False)
    labels = {'native': 'Native Wayland', **data.get('labels', {})}
    rows = analyze(data)
    with (args.output / 'phases.csv').open('w', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=['iteration','implementation','group','metric','wall_ms','process_cpu_ms','thread_cpu_ms'])
        writer.writeheader()
        writer.writerows(rows)
    groups = defaultdict(list)
    for row in rows:
        groups[row['implementation'], row['group'], row['metric']].append(row)
    report = ['# GUI diagnostic phase breakdown', '',
              'Instrumentation was enabled. These stage observations complement the untraced paired measurements. Startup stages overlap across threads. Process CPU is the sum across the launcher process and can include concurrent work. The Pango hook covers observed API calls only.', '',
              '| Implementation | Phase | Interval | Count | Median wall ms | Median process CPU ms | Median thread CPU ms |',
              '| --- | --- | --- | ---: | ---: | ---: | ---: |']
    for (impl, group, metric), samples in sorted(groups.items()):
        values = [[s[key] for s in samples if key in s] for key in ('wall_ms','process_cpu_ms','thread_cpu_ms')]
        formatted = ' | '.join(f'{statistics.median(v):.3f}' if v else '—' for v in values)
        report.append(f"| {labels.get(impl, impl)} | {group} | {metric} | {len(samples)} | {formatted} |")
    report += ['', '## Idle attribution', '', 'The largest mean per-mapping PSS contributions and thread CPU deltas are below. Mapping paths in each sample and all phase events remain in the original result file.', '']
    for impl in dict.fromkeys(sample['implementation'] for sample in data['samples']):
        samples = [s for s in data['samples'] if s['implementation'] == impl]
        report += [f"### {labels.get(impl, impl)}", '']
        for field, unit in [('idle_mappings_pss_kib', 'KiB PSS'), ('idle_threads_cpu_ns','ms CPU')]:
            totals = defaultdict(int)
            for sample in samples:
                for name, value in sample.get(field, {}).items():
                    totals[name] += value
            for name, value in sorted(totals.items(), key=lambda item: -item[1])[:8]:
                scaled = value / len(samples) / (1e6 if unit == 'ms CPU' else 1)
                report.append(f'- `{name}` averaged {scaled:.3f} {unit}.')
            report.append('')
    report += ['[Raw phase intervals](phases.csv)']
    (args.output / 'REPORT.md').write_text('\n'.join(report) + '\n')


if __name__ == '__main__':
    main()
