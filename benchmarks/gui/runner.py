#!/usr/bin/env python3
"""Run paired or three-way launcher comparisons in a live Wayland session."""

import argparse
import ctypes
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import select
import socket
import statistics
import struct
import subprocess as sp
import sys
import tempfile
import time
import zlib
from collections import deque

from report import save

HERE = Path(__file__).resolve().parent
BASELINE = HERE.parent / 'results.json'
ROFI = Path('/usr/bin/rofi')
RUST = Path.home() / '.local/bin/rofi-rs'
MONOTONIC = time.CLOCK_MONOTONIC
MAX_PRESENTATION_LEAD_NS = 1_000_000
MAX_PRESENTATION_LEAD_PERCENT = 5
PRESENTATION_VALIDATION = {
    'clock': 'CLOCK_MONOTONIC',
    'max_callback_lead_ns': MAX_PRESENTATION_LEAD_NS,
    'max_callback_lead_fraction_of_refresh': MAX_PRESENTATION_LEAD_PERCENT / 100,
    'positive_lead_requires_hardware_clock_and_completion': True,
}
KEYS = {'z': 44, 'b': 14, 'e': 28}
KEY_NAMES = {44: 'KEY_Z', 14: 'KEY_BACKSPACE', 28: 'KEY_ENTER', 108: 'KEY_DOWN'}
ICONS = {'normal.png': (1, 249, 153), 'selected.png': (251, 0, 173)}
MEASURED = (('first_present_ms', 'First presented launcher content', 'ms'),
            ('catalog_present_ms', 'First presented catalog marker', 'ms'),
            ('focus_ms', 'Wayland keyboard focus delivered', 'ms'),
            ('interactive_ms', 'First visibly successful probe since spawn', 'ms'),
            ('first_input_ms', 'First injected key to presented result', 'ms'),
            ('search_ms', 'Steady-state search key to presented result', 'ms'),
            ('clear_ms', 'Backspace to presented default results', 'ms'),
            ('key_transport_ms', 'Search key send to launcher key delivery', 'ms'),
            ('idle_rss_kib', 'Idle RSS', 'KiB'), ('idle_pss_kib', 'Idle PSS', 'KiB'),
            ('search_rss_kib', 'Search RSS at sampled result boundaries', 'KiB'),
            ('search_pss_kib', 'Search PSS at sampled result boundaries', 'KiB'),
            ('peak_rss_kib', 'Startup through search high-water RSS', 'KiB'),
            ('startup_cpu_ms', 'CPU through first presentation callback', 'ms CPU'),
            ('startup_cpu_pct', 'CPU utilization through first presentation callback', '% of one core'),
            ('idle_cpu_pct', 'Idle CPU utilization', '% of one core'),
            ('search_cpu_pct', 'Frame-paced search CPU utilization', '% of one core'),
            ('search_cpu_ms', 'CPU for the fixed search sequence', 'ms CPU'),
            ('launch_ms', 'Enter dispatch to first clock read in the fixture process', 'ms'),
            ('launch_client_ms', 'Enter delivery to first clock read in the fixture process', 'ms'))


class SampleError(Exception):
    pass


def now():
    return time.clock_gettime_ns(MONOTONIC)


def ms(ns):
    return ns / 1e6


def run(command, **kwargs):
    return sp.run([str(x) for x in command], check=True, stdout=sp.PIPE, stderr=sp.PIPE,
                  text=True, timeout=20, **kwargs).stdout.strip()


def optional(command):
    try:
        return run(command)
    except (OSError, sp.SubprocessError):
        return None


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def metadata(args):
    machine = {'kernel': os.uname().release, 'cpu': optional(['lscpu', '-J']),
               'hyprland': optional(['Hyprland', '--version']), 'rofi_version': optional([ROFI, '-version']),
               'font': optional(['fc-match', 'Iosevka']), 'system_load_start': os.getloadavg(),
               'monitors': None, 'gtk4': optional(['pkg-config', '--modversion', 'gtk4']),
               'wayland': optional(['pkg-config', '--modversion', 'wayland-client'])}
    for tag, path in {'model': '/sys/class/dmi/id/product_version', 'os': '/etc/os-release',
                      'governor': '/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor',
                      'power_profile': '/sys/firmware/acpi/platform_profile'}.items():
        try:
            machine[tag] = Path(path).read_text().strip()
        except OSError:
            machine[tag] = None
    binaries = {}
    paths = [('rofi', args.reference_rust or ROFI), ('rofi-rs', args.rust_bin),
             ('rofi-rs-gui', args.rust_bin.resolve().with_name('rofi-rs-drun'))]
    if args.reference_rust:
        paths.append(('reference-rust-gui', args.reference_rust.resolve().with_name('rofi-rs-drun')))
    if args.native_bin:
        paths.append(('native', args.native_bin))
    for name, path in paths:
        if path.is_file():
            binaries[name] = {'requested_path': str(path), 'path': str(path.resolve()), 'sha256': digest(path),
                              'bytes': path.stat().st_size}
    return machine, binaries


def probe_display():
    display = os.environ.get('WAYLAND_DISPLAY')
    runtime = os.environ.get('XDG_RUNTIME_DIR')
    if not display or (not runtime and not os.path.isabs(display)):
        raise SampleError('Wayland display environment is missing')
    address = display if os.path.isabs(display) else str(Path(runtime) / display)
    try:
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(1)
            sock.connect(address)
    except OSError as exc:
        raise SampleError(f'Wayland socket unavailable ({exc})') from exc
    text = optional(['hyprctl', '-j', 'monitors'])
    if not text:
        raise SampleError('Hyprland monitor metadata could not be obtained')
    monitors = json.loads(text)
    active = [monitor for monitor in monitors if not monitor.get('disabled') and monitor.get('focused')]
    if len(active) != 1:
        raise SampleError('Could not establish one focused Hyprland output for the comparison')
    return monitors, active[0]['name']


def build(work):
    present = Path(run(['pkg-config', '--variable=pkgdatadir', 'wayland-protocols'])) / 'stable/presentation-time/presentation-time.xml'
    run(['pkg-config', '--atleast-version=1.26', 'wayland-client'])
    for prefix, xml in [('presentation-time', present), ('virtual-keyboard', HERE / 'virtual-keyboard.xml')]:
        run(['wayland-scanner', 'client-header', xml, work / f'{prefix}-client.h'])
        run(['wayland-scanner', 'private-code', xml, work / f'{prefix}.c'])
    compiler = ['cc', '-std=gnu11', '-O2', '-Wall', '-Wextra', '-Werror', '-I', work]
    run([*compiler, '-fPIC', '-shared', HERE / 'presentation.c', work / 'presentation-time.c',
         '-lwayland-client', '-ldl', '-o', work / 'presentation.so'])
    run([*compiler, HERE / 'keyboard.c', work / 'virtual-keyboard.c', '-lwayland-client', '-lxkbcommon', '-o', work / 'keyboard'])
    run([*compiler, HERE / 'sentinel.c', '-o', work / 'sentinel'])
    return {'wayland_protocol_sha256': digest(present), 'probe_sha256': digest(work / 'presentation.so'),
            'keyboard_helper_sha256': digest(work / 'keyboard'),
            'compiler': run(['cc', '--version']).splitlines()[0]}


def write_icon(path, rgb):
    def chunk(tag, data):
        return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag + data))
    header = struct.pack('>IIBBBBB', 32, 32, 8, 2, 0, 0, 0)
    pixels = (b'\0' + bytes(rgb) * 32) * 32
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header) + chunk(b'IDAT', zlib.compress(pixels)) + chunk(b'IEND', b''))


def icon_assets(work):
    # Keep application discovery private while making the system PNG decoder's
    # MIME database and loader registrations available to both clients.
    resources = {}
    for name in ('mime', 'glycin-loaders'):
        source = Path('/usr/share') / name
        if source.is_dir():
            (work / 'system' / name).symlink_to(source, target_is_directory=True)
            resources[name] = str(source)
    for name, rgb in ICONS.items():
        write_icon(work / name, rgb)
    return resources


def check_icon_decode(paths, env):
    # Use a subprocess so GIO reads the same XDG settings as the launchers.
    check = '''
import ctypes as c
import os
import sys

class GError(c.Structure):
    _fields_ = [('domain', c.c_uint), ('code', c.c_int), ('message', c.c_char_p)]

pixbuf = c.CDLL('libgdk_pixbuf-2.0.so.0')
load = pixbuf.gdk_pixbuf_new_from_file_at_scale
load.argtypes = [c.c_char_p, c.c_int, c.c_int, c.c_int, c.POINTER(c.POINTER(GError))]
load.restype = c.c_void_p
pixels = pixbuf.gdk_pixbuf_get_pixels
pixels.argtypes = [c.c_void_p]
pixels.restype = c.POINTER(c.c_ubyte)
for index in range(1, len(sys.argv), 4):
    path = sys.argv[index]
    rgb = tuple(map(int, sys.argv[index + 1:index + 4]))
    error = c.POINTER(GError)()
    image = load(os.fsencode(path), 26, 26, 1, c.byref(error))
    if not image:
        message = os.fsdecode(error.contents.message) if error else 'decoder returned no image'
        sys.exit(f'{path}: {message}')
    if tuple(pixels(image)[:3]) != rgb:
        sys.exit(f'{path}: decoded marker pixels differ from the fixture')
'''
    icon_args = [str(item) for path in paths for item in (path, *ICONS[path.name])]
    try:
        run([sys.executable, '-B', '-c', check, *icon_args], env=env)
    except sp.CalledProcessError as exc:
        raise SampleError(f'GdkPixbuf icon preflight failed under the benchmark XDG environment. {exc.stderr.strip()}') from exc


def write_theme(path, width=420, matched=False, font='Iosevka'):
    height = 'height: 318px;' if matched else ''
    path.write_text(f'''* {{
    font: "{font} 12";
    text-color: #e3e2e2;
    background-color: transparent;
}}
window {{ location: center; anchor: center; width: {width}px; {height} border: 1px; border-color: #b9c9cf; border-radius: 10px; padding: 10px; background-color: #0d0e0fe8; }}
mainbox {{ children: [ inputbar, listview ]; spacing: 5px; }}
inputbar {{ children: [ entry ]; padding: 4px 12px; border: 1px; border-radius: 8px; border-color: #62676b; }}
entry {{ placeholder: "Cerca applicazioni"; }}
listview {{ lines: 6; fixed-height: false; spacing: 5px; scrollbar: false; }}
element {{ children: [ element-icon, element-text ]; padding: 3px 11px; spacing: 12px; border: 1px; border-radius: 8px; }}
element-icon {{ size: 26px; }}
element-text {{ vertical-align: 0.5; }}
element selected.normal {{ background-color: #bfc8cb33; border-color: #b9c9cf; }}
''')


def fixture(work, matched=False, font=None):
    apps = work / 'data/applications'
    apps.mkdir(parents=True)
    (work / 'system/applications').mkdir(parents=True)
    (work / 'config/rofi').mkdir(parents=True)
    (work / 'preflight-cache').mkdir()
    theme = work / 'bench.rasi'
    write_theme(theme, matched=matched, font=font or 'Iosevka')
    (work / 'config/rofi/colors.rasi').write_text('''* {
    bg: #0d0e0fe8;
    border-color: #b9c9cf;
    bg-hover: #292a2a;
    fg: #e3e2e2;
    fg-muted: #919091;
    accent-soft: #bfc8cb33;
}
''')
    resources = icon_assets(work)
    normal, selected = work / 'normal.png', work / 'selected.png'
    sentinel_output = work / 'launched'
    families = ('Archive Manager', 'Browser', 'Code Editor', 'Document Viewer', 'Media Player', 'Settings Panel',
                'Terminal', 'Utilities')
    for family_index, name in enumerate(families):
        for item in range(32):
            body = f'[Desktop Entry]\nType=Application\nName={name} {item:02}\nGenericName=Demo Application\nCategories=Utility;\nKeywords=sample;desktop;\nExec=/usr/bin/true\nIcon={normal}\n'
            (apps / f'entry-{family_index}-{item:02}.desktop').write_text(body)
    exec_line = f'/usr/bin/env -u LD_PRELOAD {work / "sentinel"} {sentinel_output}'
    (apps / 'target.desktop').write_text(f'[Desktop Entry]\nType=Application\nName=Zebra Benchmark Target\nExec={exec_line}\nIcon={selected}\n')
    env = os.environ.copy()
    for key in ('WAYLAND_SOCKET', 'WAYLAND_DEBUG', 'LANGUAGE', 'GDK_DEBUG', 'GDK_BACKEND', 'LD_PRELOAD', 'LD_AUDIT',
                'ROFI_CONFIG', 'ROFI_CACHE_DIR', 'ROFI_RS_BENCH_FONT', 'ROFI_RS_BACKEND'):
        env.pop(key, None)
    env.update(XDG_DATA_HOME=str(work / 'data'), XDG_DATA_DIRS=str(work / 'system'),
               XDG_CONFIG_HOME=str(work / 'config'), XDG_CONFIG_DIRS=str(work / 'config'),
               XDG_CACHE_HOME=str(work / 'preflight-cache'),
               LC_ALL='C.UTF-8', XDG_CURRENT_DESKTOP='Hyprland', GSK_RENDERER='cairo', GTK_THEME='Adwaita',
               GSETTINGS_BACKEND='memory', GDK_BACKEND='wayland')
    if font:
        env['ROFI_RS_BENCH_FONT'] = font
    return env, theme, sentinel_output, resources


class Lines:
    def __init__(self, fd):
        self.fd = fd
        self.partial = b''
        self.lines = deque()
        self.closed = False

    def fill(self, timeout):
        if not select.select([self.fd], [], [], max(0, timeout))[0]:
            return False
        chunk = os.read(self.fd, 65536)
        if not chunk:
            self.closed = True
            return False
        *lines, self.partial = (self.partial + chunk).split(b'\n')
        self.lines.extend(line.decode().split() for line in lines if line)
        return True

    def next(self, timeout):
        deadline = time.monotonic() + timeout
        while not self.lines and not self.closed:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise SampleError('Timed out waiting for benchmark instrumentation')
            self.fill(remaining)
        if not self.lines:
            raise SampleError('Instrumentation pipe closed')
        return self.lines.popleft()


class Trace:
    def __init__(self, fd, start, matched=False):
        self.line = Lines(fd)
        self.start = start
        self.matched = matched
        self.clock = None
        self.pending_frames = []
        self.focus = False
        self.focus_ns = None
        self.first = None
        self.default = None
        self.frames = []
        self.pending = None
        self.last_input = None
        self.phase = 'startup'
        self.discarded = 0
        self.log = deque(maxlen=64)
        self.phases = []
        self.marker_counts = {}
        self.presentation_leads = []

    def observe(self, event):
        tag, *parts = event
        if tag in ('STAGE', 'PHASE'):
            name, timestamp, first, second = parts
            data = (dict(process_cpu_ns=int(first), thread_cpu_ns=int(second)) if tag == 'STAGE'
                    else dict(value=int(first), process_cpu_ns=int(second)))
            self.phases.append(dict(name=name, ns=int(timestamp), **data))
            return
        values = list(map(int, parts[:-1] if tag == 'FRAME' else parts))
        self.log.append(event)
        if tag == 'CLOCK':
            self.clock = values[0]
            if self.clock != MONOTONIC:
                raise SampleError(f'Compositor presentation clock {self.clock} differs from CLOCK_MONOTONIC')
            for pending in self.pending_frames:
                self.observe(pending)
            self.pending_frames.clear()
        elif tag == 'FRAME':
            if self.clock is None:
                self.pending_frames.append(event)
                return
            number, timestamp, marker, width, height, scale, flags, refresh, cpu, callback = values
            lead_ns = timestamp - callback
            # Require both hw_clock and hw_completion for a positive lead.
            # Keep the original timestamp as the measurement endpoint.
            hardware_timing = (flags & 0x6) == 0x6
            allowed_lead = 0
            if hardware_timing and refresh > 0:
                allowed_lead = min(MAX_PRESENTATION_LEAD_NS, refresh * MAX_PRESENTATION_LEAD_PERCENT // 100)
            if timestamp < self.start or callback <= self.start:
                raise SampleError(f'Presentation timestamp or callback is outside the sample: {event}')
            if lead_ns > allowed_lead:
                raise SampleError(f'Presentation timestamp leads callback by {lead_ns} ns '
                                  f'(limit {allowed_lead} ns, flags {flags:#x}, refresh {refresh} ns): {event}')
            if not marker & 8:
                raise SampleError('A launcher frame used an unrecognized buffer format, so first presentation cannot be verified')
            frame = dict(serial=number, ns=timestamp, marker=marker, width=width, height=height, scale=scale,
                         flags=flags, refresh_ns=refresh, cpu_ns=cpu, callback_ns=callback, output=parts[-1])
            if lead_ns > 0:
                frame['timestamp_lead_ns'] = lead_ns
                self.presentation_leads.append(dict(serial=number, lead_ns=lead_ns))
            self.frames.append(frame)
            # Wayland feedback for the earliest actual, alpha-bearing SHM buffer.
            if marker & 1 and self.first is None:
                self.first = frame
            if marker & 2 and not marker & 4 and self.default is None and (
                not self.matched or self.marker_counts.get(number) == (6, 0)
            ):
                self.default = frame
        elif tag == 'FOCUS':
            focused, timestamp, _ = values
            self.focus = bool(focused)
            if focused and self.focus_ns is None:
                self.focus_ns = timestamp
            if not focused and self.focus_ns is not None and not (
                self.pending and self.pending['key'] == 'e' and self.pending['press']
            ):
                raise SampleError('The benchmark launcher lost keyboard focus before verified Enter')
        elif tag == 'HELD':
            code, serial = values
            raise SampleError(f'Key {key_label(code)} was already held when the launcher acquired focus (serial {serial})')
        elif tag == 'KEY':
            self.observe_key(*values)
        elif tag == 'DISCARDED':
            self.discarded += 1
        elif tag == 'COUNTS':
            frame, normal, selected = values
            self.marker_counts[frame] = (normal, selected)
        elif tag == 'MISSED':
            raise SampleError('A launcher buffer was committed before presentation feedback could be requested')

    def observe_key(self, code, state, time_ms, serial, received):
        pending = self.pending
        detail = f'{key_label(code)}, state {state}, Wayland time {time_ms} ms, serial {serial}, received {received} ns'
        if not pending:
            raise SampleError(f'Unexpected keyboard event ({detail}). No synthetic key was in flight.')
        if (code, time_ms) != (pending['code'], pending['wayland_ms']) or received < pending['send_ns']:
            raise SampleError(f'Unexpected keyboard event ({detail}). Expected {key_label(pending["code"])} '
                              f'at Wayland time {pending["wayland_ms"]} ms for command {pending["sequence"]}.')
        event = dict(received_ns=received, serial=serial)
        if state == 1 and pending['press'] is None:
            pending['press'] = event
        elif state == 0 and pending['press'] and pending['release'] is None and received >= pending['press']['received_ns']:
            pending['release'] = event
        else:
            raise SampleError(f'Unexpected keyboard event order ({detail}) for command {pending["sequence"]}.')

    def drain(self):
        while True:
            while self.line.lines:
                self.observe(self.line.lines.popleft())
            if self.line.closed or not self.line.fill(0):
                break

    def until(self, condition, timeout):
        deadline = time.monotonic() + timeout
        while True:
            if result := condition():
                return result
            self.observe(self.line.next(deadline - time.monotonic()))


LIBC = ctypes.CDLL(None)
LIBC.clock_getcpuclockid.argtypes = [ctypes.c_int, ctypes.POINTER(ctypes.c_int)]


def cpu_clock(pid):
    clock_id = ctypes.c_int()
    if error := LIBC.clock_getcpuclockid(pid, ctypes.byref(clock_id)):
        raise OSError(error, os.strerror(error))
    return clock_id.value


def memory(pid):
    fields = {}
    for file, keys in [('smaps_rollup', ('Rss', 'Pss')), ('status', ('VmHWM',))]:
        for line in Path(f'/proc/{pid}/{file}').read_text().splitlines():
            tag, _, value = line.partition(':')
            if tag in keys:
                fields[tag] = int(value.split()[0])
    return fields['Rss'], fields['Pss'], fields['VmHWM']


def thread_cpu(pid):
    result = {}
    for task in Path(f'/proc/{pid}/task').iterdir():
        try:
            name = (task / 'comm').read_text().strip()
            cpu_ns = int((task / 'schedstat').read_text().split()[0])
        except FileNotFoundError:
            continue
        result[task.name] = (name, cpu_ns)
    return result


def memory_mappings(pid):
    result = {}
    label = '[anonymous]'
    for line in Path(f'/proc/{pid}/smaps').read_text().splitlines():
        if re.match(r'^[0-9a-f]+-[0-9a-f]+ ', line):
            pieces = line.split(maxsplit=5)
            label = pieces[5] if len(pieces) > 5 else '[anonymous]'
        elif line.startswith('Pss:'):
            result[label] = result.get(label, 0) + int(line.split()[1])
    return result


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=2)
        except sp.TimeoutExpired:
            child.kill()
            child.wait()


def key_label(code):
    return f'{KEY_NAMES.get(code, "evdev")} {code}'


class Keyboard:
    def __init__(self, process):
        self.process = process
        self.lines = Lines(process.stdout.fileno())
        self.sequence = 0
        self.log = deque(maxlen=32)

    def ready(self):
        reply = self.lines.next(4)
        self.log.append({'reply': reply})
        if reply != ['READY', *(str(code) for code in KEYS.values())]:
            raise SampleError(f'Virtual keyboard mapping differs from the benchmark mapping: {reply}')

    def request(self, key):
        self.sequence += 1
        event = dict(sequence=self.sequence, request=key, requested_ns=now())
        self.log.append(event)
        self.process.stdin.write(f'{self.sequence} {key}\n'.encode())
        reply = self.lines.next(2)
        event['reply'] = reply
        return reply

    def dispatch(self, key):
        reply = self.request(key)
        if len(reply) != 5 or reply[:2] != ['SENT', str(self.sequence)]:
            raise SampleError(f'Mismatched virtual keyboard acknowledgement: {reply}')
        code, wayland_ms, dispatched = map(int, reply[2:])
        if (code != KEYS[key] or wayland_ms != (dispatched // 1_000_000) % (1 << 32)
                or not self.log[-1]['requested_ns'] <= dispatched <= now()):
            raise SampleError(f'Virtual keyboard acknowledgement has invalid code or timestamps: {reply}')
        return dict(key=key, sequence=self.sequence, code=code, wayland_ms=wayland_ms, send_ns=dispatched,
                    press=None, release=None)

    def sync(self):
        reply = self.request('s')
        if reply != ['SYNC', str(self.sequence)]:
            raise SampleError(f'Mismatched compositor synchronization acknowledgement: {reply}')


def issue(keyboard, trace, key):
    trace.drain()
    if not trace.focus:
        raise SampleError('The benchmark launcher lost keyboard focus')
    if trace.pending is not None:
        raise SampleError('Previous synthetic key is still in flight')
    # Launcher notifications can arrive before the helper acknowledgement. They
    # remain queued until the expected code and Wayland timestamp are known.
    trace.pending = keyboard.dispatch(key)
    return trace.pending


def wait_for_presentation(timestamp):
    # The next action depends on this frame already being on screen.
    remaining = timestamp - now()
    if remaining > 0:
        time.sleep(remaining / 1e9)


def key_frame(keyboard, trace, key, timeout):
    marker = 4 if key == 'z' else 2
    other = 2 if key == 'z' else 4
    dispatch = issue(keyboard, trace, key)

    def updated():
        if dispatch['release'] is None:
            return None
        received = dispatch['press']['received_ns']
        counts = (0, 1) if key == 'z' else (6, 0)
        return next((frame for frame in trace.frames
                     if frame['marker'] & marker and not frame['marker'] & other and frame['ns'] >= received
                     and (not trace.matched or trace.marker_counts.get(frame['serial']) == counts)), None)

    frame = trace.until(updated, timeout)
    wait_for_presentation(frame['ns'])
    trace.last_input = dispatch
    trace.pending = None
    return {**dispatch, 'received_ns': dispatch['press']['received_ns'], 'frame': frame,
            'latency_ms': ms(frame['ns'] - dispatch['send_ns'])}


def launch(keyboard, trace, sentinel, timeout):
    dispatch = issue(keyboard, trace, 'e')
    press = trace.until(lambda: dispatch['press'], timeout)
    dispatched, received = dispatch['send_ns'], press['received_ns']
    limit = time.monotonic() + timeout
    while time.monotonic() < limit:
        trace.drain()
        if sentinel.is_file():
            data = sentinel.read_text()
            if data.endswith('\n'):
                timestamp = int(data)
                if dispatched <= received <= timestamp <= now():
                    return {'send_ns': dispatched, 'received_ns': received, 'sentinel_ns': timestamp}
                raise SampleError('Fixture spawn timestamps are unordered')
        time.sleep(.002)
    raise SampleError('Selected fixture did not run')


def sample(work, args, impl, keyboard, env, theme, sentinel, iteration, order, monitor, multi_monitor, out):
    sentinel.unlink(missing_ok=True)
    with tempfile.TemporaryDirectory(prefix='sample-', dir=work) as profile:
        cache = Path(profile) / 'cache'
        cache.mkdir()
        rust_executable = {'rofi-rs': args.rust_bin, 'native': args.native_bin, 'rofi': args.reference_rust}[impl]
        if impl == 'native':
            cmd = [rust_executable]
        elif rust_executable is None:
            cmd = [ROFI, '-no-config', '-pid', Path(profile) / 'rofi.pid', '-cache-dir', cache,
                   '-theme', theme, '-monitor', monitor, '-wayland-layer', 'overlay', '-no-click-to-exit', '-modes', 'drun',
                   '-show', 'drun', '-show-icons', '-matching', 'prefix', '-sort',
                   '-sorting-method', 'normal', '-no-case-sensitive', '-no-case-smart', '-no-normalize-match',
                   '-drun-match-fields', 'name,generic,exec,categories,keywords', '-no-drun-use-desktop-cache',
                   '-drun-display-format', '{name}']
        elif impl == 'rofi-rs' and args.direct_gui:
            cmd = [rust_executable.resolve().with_name('rofi-rs-drun')]
        else:
            cmd = [rust_executable, '-show', 'drun']
        reader, writer = os.pipe()
        try:
            with tempfile.TemporaryFile() as stderr:
                environment = dict(env, XDG_CACHE_HOME=str(cache), LD_PRELOAD=str(work / 'presentation.so'),
                                   ROFI_GUI_BENCH_FD=str(writer), ROFI_GUI_BENCH_ID=impl)
                for key in ('ROFI_RS_PROFILE_FD', 'ROFI_GUI_BENCH_TRACE', 'ROFI_GUI_BENCH_COUNTS', 'ROFI_RS_EARLY_CATALOG',
                            'ROFI_RS_SHARE_FILE_ICONS', 'ROFI_RS_BENCH_FIXED_GEOMETRY'):
                    environment.pop(key, None)
                if args.trace:
                    environment['ROFI_GUI_BENCH_TRACE'] = '1'
                    if rust_executable is not None:
                        environment['ROFI_RS_PROFILE_FD'] = str(writer)
                if args.matched and rust_executable is not None:
                    environment['ROFI_RS_BENCH_FIXED_GEOMETRY'] = '1'
                if args.matched:
                    environment['ROFI_GUI_BENCH_COUNTS'] = '1'
                if impl == 'rofi-rs' and args.early_catalog:
                    environment['ROFI_RS_EARLY_CATALOG'] = '1'
                if impl == 'rofi-rs' and args.share_file_icons:
                    environment['ROFI_RS_SHARE_FILE_ICONS'] = '1'
                start = now()
                child = sp.Popen(cmd, env=environment, stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=stderr,
                                 pass_fds=(writer,), start_new_session=True)
                os.close(writer)
                writer = None
                trace = Trace(reader, start, args.matched)
                try:
                    clock = cpu_clock(child.pid)
                    trace.until(lambda: trace.first and trace.default and trace.focus, args.timeout)
                    reported = (trace.first['output'], trace.default['output'])
                    if any(display not in ('-', monitor) for display in reported) or (multi_monitor and '-' in reported):
                        raise SampleError(f'Presentation feedback could not verify the focused output {monitor}: {reported}')
                    wait_for_presentation(max(trace.first['ns'], trace.default['ns']))
                    trace.phase = 'first search'
                    first_input = key_frame(keyboard, trace, 'z', args.timeout)
                    trace.phase = 'clear first search'
                    key_frame(keyboard, trace, 'b', args.timeout)
                    trace.phase = 'idle'
                    idle_threads_before = thread_cpu(child.pid) if args.trace else {}
                    idle_start = now()
                    idle_cpu_start = time.clock_gettime_ns(clock)
                    time.sleep(args.idle_seconds)
                    idle_cpu_end = time.clock_gettime_ns(clock)
                    idle_elapsed = now() - idle_start
                    rss_idle, pss_idle, hwm_idle = memory(child.pid)
                    idle_threads = {}
                    idle_mappings = {}
                    if args.trace:
                        for tid, (name, cpu) in thread_cpu(child.pid).items():
                            if tid in idle_threads_before:
                                idle_threads[name] = idle_threads.get(name, 0) + cpu - idle_threads_before[tid][1]
                        idle_mappings = memory_mappings(child.pid)
                    active_start = now()
                    active_cpu_start = time.clock_gettime_ns(clock)
                    keys = []
                    rss_active, pss_active, hwm_active = [], [], []
                    for cycle in range(1, args.search_cycles + 1):
                        trace.phase = f'search cycle {cycle}, query'
                        keys.append(key_frame(keyboard, trace, 'z', args.timeout))
                        rss, pss, hwm = memory(child.pid)
                        rss_active.append(rss)
                        pss_active.append(pss)
                        hwm_active.append(hwm)
                        trace.phase = f'search cycle {cycle}, clear'
                        keys.append(key_frame(keyboard, trace, 'b', args.timeout))
                    active_cpu = time.clock_gettime_ns(clock) - active_cpu_start
                    active_elapsed = now() - active_start
                    trace.phase = 'select launch fixture'
                    last = key_frame(keyboard, trace, 'z', args.timeout)
                    hwm_before_launch = memory(child.pid)[2]
                    trace.phase = 'launch fixture'
                    action = launch(keyboard, trace, sentinel, args.timeout)
                    first = trace.first
                    first_cpu = first['cpu_ns']
                    search_values = [k for k in keys if k['key'] == 'z']
                    clear_values = [k for k in keys if k['key'] == 'b']
                    metrics = dict(first_present_ms=ms(first['ns'] - start),
                                   catalog_present_ms=ms(trace.default['ns'] - start), focus_ms=ms(trace.focus_ns - start),
                                   interactive_ms=ms(first_input['frame']['ns'] - start), first_input_ms=first_input['latency_ms'],
                                   search_ms=statistics.median(k['latency_ms'] for k in search_values),
                                   clear_ms=statistics.median(k['latency_ms'] for k in clear_values),
                                   key_transport_ms=ms(statistics.median(k['received_ns'] - k['send_ns'] for k in search_values)),
                                   idle_rss_kib=rss_idle, idle_pss_kib=pss_idle,
                                   search_rss_kib=max(rss_active), search_pss_kib=max(pss_active),
                                   peak_rss_kib=max([hwm_idle, hwm_before_launch, *hwm_active]),
                                   startup_cpu_ms=ms(first_cpu), startup_cpu_pct=100 * first_cpu / (first['callback_ns'] - start),
                                   idle_cpu_pct=100 * (idle_cpu_end - idle_cpu_start) / idle_elapsed,
                                   search_cpu_pct=100 * active_cpu / active_elapsed, search_cpu_ms=ms(active_cpu),
                                   launch_ms=ms(action['sentinel_ns'] - action['send_ns']),
                                   launch_client_ms=ms(action['sentinel_ns'] - action['received_ns']))
                    if child.poll() is None:
                        try:
                            child.wait(timeout=2)
                        except sp.TimeoutExpired as exc:
                            raise SampleError('Launcher remained open after the fixture launched') from exc
                    if child.returncode:
                        raise SampleError(f'Launcher exited with status {child.returncode}')
                    trace.drain()
                    action.update(trace.pending)
                    if args.matched:
                        for frame in [trace.default, first_input['frame'], *(key['frame'] for key in keys)]:
                            if (frame['width'], frame['height'], frame['scale']) != (420, 318, 1):
                                raise SampleError(f'Expected a matched 420×318 scale-1 buffer, observed {frame}')
                            expected = (6, 0) if frame['marker'] & 2 else (0, 1)
                            if trace.marker_counts.get(frame['serial']) != expected:
                                raise SampleError(f'Expected {expected} icon bands in matched frame {frame["serial"]}, observed {trace.marker_counts.get(frame["serial"])}')
                    trace.phase = 'between-sample keyboard sync'
                    keyboard.sync()
                    return dict(iteration=iteration, order=order, implementation=impl, command=list(map(str, cmd)),
                                start_ns=start, metrics=metrics, first_frame=first, catalog_frame=trace.default,
                                first_input=first_input, search_keys=keys, launch_key=last, launch=action,
                                discarded_frames=trace.discarded, phases=trace.phases, marker_counts=trace.marker_counts,
                                presentation_leads=trace.presentation_leads,
                                idle_threads_cpu_ns=idle_threads, idle_mappings_pss_kib=idle_mappings)
                except (SampleError, OSError, ValueError, KeyError) as exc:
                    stderr.seek(0, os.SEEK_END)
                    size = stderr.tell()
                    stderr.seek(max(0, size - 48 * 1024))
                    diagnostics = out / 'diagnostics'
                    diagnostics.mkdir(exist_ok=True)
                    path = diagnostics / f'{iteration}-{order}-{impl}.json'
                    path.write_text(json.dumps(dict(error=str(exc), phase=trace.phase, implementation=impl,
                                                    iteration=iteration, order=order, pid=child.pid,
                                                    exit_status=child.poll(), start_ns=start, failure_ns=now(),
                                                    command=list(map(str, cmd)), focused=trace.focus,
                                                    focus_ns=trace.focus_ns, first_frame=trace.first,
                                                    presentation_clock=trace.clock,
                                                    presentation_validation=PRESENTATION_VALIDATION,
                                                    presentation_leads=trace.presentation_leads,
                                                    catalog_frame=trace.default, discarded_frames=trace.discarded,
                                                    pending_key=trace.pending, last_input=trace.last_input,
                                                    helper=list(keyboard.log), trace=list(trace.log),
                                                    phases=trace.phases[-128:],
                                                    buffered_trace=list(trace.line.lines),
                                                    launcher_stderr_bytes=size,
                                                    launcher_stderr_tail=stderr.read().decode(errors='replace')),
                                               indent=2) + '\n')
                    raise SampleError(f'{impl} sample {iteration} during {trace.phase}. {exc} '
                                      f'Diagnostics in {path.relative_to(out)}') from exc
                finally:
                    stop(child)
        finally:
            os.close(reader)
            if writer is not None:
                os.close(writer)


def pair_order(iteration, native=False):
    if native:
        orders = (('rofi', 'rofi-rs', 'native'), ('rofi-rs', 'native', 'rofi'), ('native', 'rofi', 'rofi-rs'),
                  ('rofi', 'native', 'rofi-rs'), ('native', 'rofi-rs', 'rofi'), ('rofi-rs', 'rofi', 'native'))
        return orders[(iteration - 1) % len(orders)]
    return ('rofi', 'rofi-rs') if iteration % 2 else ('rofi-rs', 'rofi')


def load_resume(directory):
    previous = json.loads((directory / 'results.json').read_text())
    if previous.get('schema_version') not in (3, 4) or previous.get('mode') != 'full' or previous.get('status') != 'incomplete':
        raise SampleError('Resume requires an incomplete full run with a supported results format')
    if previous.get('baseline_sha256') != digest(BASELINE) or [tuple(metric) for metric in previous['metrics']] != list(MEASURED):
        raise SampleError('The baseline or metric definitions changed since the interrupted run')
    with (directory / 'journal.jsonl').open() as journal:
        pairs = [json.loads(line) for line in journal]
    native = bool(previous['settings'].get('native_bin'))
    size = 3 if native else 2
    if not 0 < len(pairs) < previous['settings']['iterations'] or not all(len(pair) == size for pair in pairs):
        raise SampleError('Resume requires a nonempty prefix of complete measured pairs')
    if [sample for pair in pairs for sample in pair] != previous['samples']:
        raise SampleError('The pair journal does not agree with the saved results')
    for iteration, pair in enumerate(pairs, 1):
        keys = [(sample['iteration'], sample['order'], sample['implementation']) for sample in pair]
        expected = [(iteration, index, impl) for index, impl in enumerate(pair_order(iteration, native), 1)]
        if keys != expected or any(set(sample['metrics']) != {key for key, _, _ in MEASURED} for sample in pair):
            raise SampleError(f'Pair {iteration} has invalid order, identity or metric coverage')
    return previous, len(pairs)


def verify_resumed_environment(state, previous):
    if state['binaries'] != previous['binaries']:
        raise SampleError('Launcher paths or binary fingerprints changed since the interrupted run')
    current, old = state['environment'], previous['environment']
    for key in ('model', 'os', 'kernel', 'hyprland', 'rofi_version', 'gtk4', 'wayland', 'font',
                'power_profile', 'governor', 'target_output'):
        if current.get(key) != old.get(key):
            raise SampleError(f'Cannot resume after an environment change in {key}')
    fields = ('name', 'width', 'height', 'refreshRate', 'scale', 'transform', 'currentFormat',
              'dpmsStatus', 'vrr', 'reserved', 'disabled', 'mirrorOf', 'colorManagementPreset')
    def monitor_modes(environment):
        return {monitor['name']: {key: monitor.get(key) for key in fields} for monitor in environment['monitors']}
    if monitor_modes(current) != monitor_modes(old):
        raise SampleError('Cannot resume after a display configuration change')


def execute(args, out, state, previous=None):
    machine, binaries = metadata(args)
    if not previous:
        state.update(environment=machine, binaries=binaries)
    monitors, output_name = probe_display()
    machine.update(monitors=monitors, target_output=output_name)
    multi_monitor = sum(not m.get('disabled') for m in monitors) > 1
    required = {'rofi', 'rofi-rs', 'rofi-rs-gui'} | ({'reference-rust-gui'} if args.reference_rust else set())
    if args.native_bin:
        required.add('native')
    if set(binaries) != required:
        raise SampleError('The selected launcher executables and the GTK sibling are required')
    configuration = dict(environment=machine, binaries=binaries)
    if previous:
        verify_resumed_environment(configuration, previous)
    first_pair = len(state['samples']) // (3 if args.native_bin else 2) + 1
    with tempfile.TemporaryDirectory(prefix='rofi-live-', dir='/tmp') as name:
        work = Path(name)
        configuration['build'] = build(work)
        font = None
        if args.native_bin:
            font = run(['fc-match', '--format=%{family[0]}', 'Iosevka'])
            if not re.fullmatch(r'[A-Za-z0-9 \-]{1,80}', font):
                raise SampleError(f'Could not resolve a concrete benchmark font: {font!r}')
            configuration['font_profile'] = {'family': font, 'points': 12}
        env, theme, sentinel, resources = fixture(work, args.matched, font)
        paths = [work / name for name in ICONS]
        configuration['icons'] = dict(resources=resources, hashes={p.name: digest(p) for p in paths}, decode_validated=False)
        configuration['theme'] = theme.read_text()
        check_icon_decode(paths, env)
        configuration['icons']['decode_validated'] = True
        if previous:
            for key in ('build', 'icons', 'theme'):
                if configuration[key] != previous[key]:
                    raise SampleError(f'Cannot resume after a benchmark change in {key}')
        state.update(configuration)
        segment = dict(started_utc=state['started_utc'], first_pair=first_pair, last_pair=first_pair - 1,
                       warmups=args.warmups, warmup_frames=[], load_start=machine['system_load_start'],
                       presentation_validation=PRESENTATION_VALIDATION)
        state['segments'].append(segment)
        with tempfile.TemporaryFile() as helper_stderr:
            helper = sp.Popen([work / 'keyboard'], env=env, stdin=sp.PIPE, stdout=sp.PIPE,
                              stderr=helper_stderr, bufsize=0)
            keyboard = Keyboard(helper)
            try:
                keyboard.ready()
                print('Release all keys and leave focus and the pointer alone until the run finishes.', flush=True)
                # Let the key used to submit the terminal command go up before
                # the first focus transfer. This wait is outside all samples.
                time.sleep(1)
                iterations = [*range(-args.warmups + 1, 1), *range(first_pair, args.iterations + 1)]
                for i in iterations:
                    order = pair_order(i, bool(args.native_bin))
                    pair = [sample(work, args, impl, keyboard, env, theme, sentinel, i, position,
                                   output_name, multi_monitor, out) for position, impl in enumerate(order, 1)]
                    if i <= 0:
                        frames = [dict(implementation=p['implementation'], frame=p['catalog_frame']) for p in pair]
                        segment['warmup_frames'].extend(frames)
                        if not previous:
                            state['warmup_frames'].extend(frames)
                    else:
                        state['samples'].extend(pair)
                        with out.joinpath('journal.jsonl').open('a') as journal:
                            journal.write(json.dumps(pair) + '\n')
                        segment['last_pair'] = i
                        if i % 5 == 0 or i in (first_pair, args.iterations):
                            unit = 'triplets' if args.native_bin else 'pairs'
                            print(f'{i}/{args.iterations} measured {unit} complete', flush=True)
                    time.sleep(.06)
            except (SampleError, OSError, ValueError, KeyboardInterrupt):
                diagnostics = out / 'diagnostics'
                diagnostics.mkdir(exist_ok=True)
                helper_stderr.seek(0, os.SEEK_END)
                helper_stderr.seek(max(0, helper_stderr.tell() - 48 * 1024))
                (diagnostics / 'keyboard.json').write_text(json.dumps(dict(commands=list(keyboard.log),
                                                                           exit_status=helper.poll(),
                                                                           stderr_tail=helper_stderr.read().decode(errors='replace')),
                                                                      indent=2) + '\n')
                raise
            finally:
                stop(helper)
                helper.stdin.close()
                helper.stdout.close()
                segment['load_end'] = os.getloadavg()
    state['environment']['system_load_end'] = os.getloadavg()
    state['status'] = 'complete'


def create_output(requested):
    output = requested
    suffix = 2
    while True:
        try:
            output.mkdir(parents=True, exist_ok=False)
            return output
        except FileExistsError:
            if not (output.exists() or output.is_symlink()):
                raise
            output = requested.with_name(f'{requested.name}-{suffix}')
            suffix += 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=None)
    parser.add_argument('--resume', type=Path, help='finish an incomplete full run in a new output directory')
    parser.add_argument('--smoke', action='store_true', help='run one warm-up pair and three diagnostic measured pairs')
    parser.add_argument('--rust-bin', type=Path, default=RUST, help='candidate frontend with a sibling rofi-rs-drun')
    parser.add_argument('--native-bin', type=Path, help='include the native Wayland binary in a matched three-way run')
    parser.add_argument('--reference-rust', type=Path, help='compare against a second Rust release instead of system Rofi')
    parser.add_argument('--trace', action='store_true', help='record phase details for a separate diagnostic run')
    parser.add_argument('--matched', action='store_true', help='require 420×318 buffers at scale 1 in the compared states')
    parser.add_argument('--early-catalog', action='store_true', help='candidate opens without waiting for unfinished catalog work')
    parser.add_argument('--share-file-icons', action='store_true', help='candidate reuses decoded file icons within live slots')
    parser.add_argument('--direct-gui', action='store_true', help='candidate starts the GTK binary directly for an exec overhead control')
    parser.add_argument('--iterations', type=int)
    parser.add_argument('--warmups', type=int)
    parser.add_argument('--search-cycles', type=int, default=8)
    parser.add_argument('--idle-seconds', type=float, default=.45)
    parser.add_argument('--timeout', type=float, default=8)
    args = parser.parse_args()
    previous = None
    completed = 0
    if args.resume:
        directory = args.resume.resolve()
        try:
            previous, completed = load_resume(directory)
        except (OSError, ValueError, KeyError, SampleError) as exc:
            parser.error(str(exc))
        defaults = parser.parse_args([])
        for key, value in previous['settings'].items():
            if getattr(args, key) != getattr(defaults, key):
                parser.error('Resume restores the saved benchmark settings. Pass only --resume and optionally --output.')
            setattr(args, key, Path(value) if value and key in ('rust_bin', 'reference_rust', 'native_bin') else value)
    args.rust_bin = args.rust_bin.absolute()
    if args.reference_rust:
        args.reference_rust = args.reference_rust.absolute()
    if args.native_bin:
        args.native_bin = args.native_bin.absolute()
        if not args.matched or args.reference_rust or args.direct_gui or args.early_catalog or args.share_file_icons:
            parser.error('--native-bin requires --matched and the ordinary one-shot GTK frontend')
    if args.rust_bin == RUST and (args.early_catalog or args.share_file_icons or args.matched):
        parser.error('Pass the newly built release via --rust-bin for candidate options')
    if args.smoke:
        if args.iterations not in (None, 3) or args.warmups not in (None, 1):
            parser.error('--smoke runs exactly three measured pairs and one warm-up pair')
        args.iterations, args.warmups = 3, 1
    else:
        args.iterations = 60 if args.iterations is None else args.iterations
        args.warmups = 6 if args.warmups is None else args.warmups
        if args.iterations < 60 or args.warmups < 1:
            parser.error('The full benchmark requires at least 60 measured pairs and one warm-up pair')
    if args.search_cycles < 2 or not (0 < args.idle_seconds <= 10) or not (0 < args.timeout <= 60):
        parser.error('Require at least two search cycles and finite positive waits')
    if args.native_bin and not args.smoke and args.iterations % 6:
        parser.error('Three-way full runs require complete six-order blocks. Use 60 or a larger multiple of six.')
    started = datetime.now(timezone.utc)
    mode = 'smoke' if args.smoke else 'full'
    requested = args.output or (directory.with_name(directory.name + '-resumed') if previous else HERE / f'{mode}-{started:%Y%m%dT%H%M%SZ}')
    output = create_output(requested)
    print(f'Writing {mode} run to {output.resolve()}', flush=True)
    state = dict(schema_version=4, started_utc=started.isoformat(), baseline_sha256=digest(BASELINE), fixture_entries=257,
                 mode=mode, requested_output=str(requested.resolve()), output=str(output.resolve()),
                 labels={'rofi': 'Reference Rust' if args.reference_rust else 'System Rofi', 'rust_release': 'Candidate Rust'},
                 settings={k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items() if k not in ('output', 'resume')},
                 samples=[], warmup_frames=[], segments=[], status='pending',
                 presentation_validation=PRESENTATION_VALIDATION,
                 metrics=MEASURED, artifacts=['results.json', 'results.csv', 'REPORT.md', 'charts/'])
    if previous:
        state.update({key: previous[key] for key in ('environment', 'binaries', 'build', 'icons', 'theme')})
        state.update(samples=list(previous['samples']), warmup_frames=previous['warmup_frames'],
                     segments=previous.get('segments') or [dict(started_utc=previous['started_utc'], first_pair=1,
                                                               last_pair=completed, warmups=previous['settings']['warmups'],
                                                               load_start=previous['environment'].get('system_load_start'))],
                     resumed_from={'directory': str(directory), 'pairs': completed, 'results_sha256': digest(directory / 'results.json'),
                                   'journal_sha256': digest(directory / 'journal.jsonl')})
        for segment in state['segments']:
            segment.setdefault('presentation_validation', previous.get('presentation_validation'))
        (output / 'journal.jsonl').write_bytes((directory / 'journal.jsonl').read_bytes())
        unit = 'triplet' if args.native_bin else 'pair'
        print(f'Retaining {completed} {unit}s and starting measured work at {unit} {completed + 1} after warm-up.', flush=True)
    try:
        execute(args, output, state, previous)
    except (SampleError, OSError, sp.SubprocessError, ValueError, KeyboardInterrupt) as exc:
        state['status'] = 'incomplete' if state['samples'] else 'unavailable'
        state['reason'] = str(exc) or type(exc).__name__
        if isinstance(exc, sp.CalledProcessError) and exc.stderr:
            state['reason'] += '\n' + exc.stderr
    save(state, output)
    print(f"GUI benchmark {state['status']}. Results at {output.resolve()}", flush=True)
    if state['status'] != 'complete':
        print(state['reason'])
        return 2
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
