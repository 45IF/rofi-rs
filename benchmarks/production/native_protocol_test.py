#!/usr/bin/env python3
"""Exercise native files and dmenu against an isolated Wayland wire fixture."""

import argparse
import array
import ctypes as c
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import tempfile
import time


def words(*values):
    return struct.pack(f"={len(values)}I", *values)


def string(value):
    data = value.encode() + b"\0"
    return words(len(data)) + data + b"\0" * (-len(data) % 4)


def message(object_id, opcode, body=b""):
    return words(object_id, ((8 + len(body)) << 16) | opcode) + body


GLOBALS = {
    # Use wl_compositor 4 to exercise the fractional protocol independently
    # of the v6 preferred integer-scale event.
    1: ("wl_compositor", 4),
    2: ("wl_shm", 1),
    3: ("wl_seat", 7),
    4: ("zwlr_layer_shell_v1", 4),
    5: ("wp_viewporter", 1),
    6: ("wp_fractional_scale_manager_v1", 1),
    7: ("zwp_text_input_manager_v3", 1),
}


def keymap(international=False):
    library = c.CDLL("libxkbcommon.so.0")
    libc = c.CDLL(None)

    def bind(symbol, result, *arguments, obj=library):
        function = getattr(obj, symbol)
        function.restype = result
        function.argtypes = arguments
        return function

    pointer = c.c_void_p
    context = bind("xkb_context_new", pointer, c.c_int)(0)
    context_free = bind("xkb_context_unref", None, pointer)
    keymap_free = bind("xkb_keymap_unref", None, pointer)
    free = bind("free", None, pointer, obj=libc)

    class Names(c.Structure):
        _fields_ = [(name, c.c_char_p) for name in ("rules", "model", "layout", "variant", "options")]

    names = Names(b"evdev", b"pc105", b"us", b"intl" if international else b"", b"")
    mapping = bind("xkb_keymap_new_from_names", pointer, pointer, c.POINTER(Names), c.c_int)(
        context, c.byref(names), 0)
    serialized = bind("xkb_keymap_get_as_string", pointer, pointer, c.c_int)(mapping, 1)
    assert mapping and serialized
    try:
        return c.string_at(serialized) + b"\0"
    finally:
        free(serialized)
        keymap_free(mapping)
        context_free(context)


class Fixture:
    def __init__(self, server, indexed, menu=False):
        self.socket = server
        self.data = b""
        self.fds = []
        self.objects = {1: "wl_display"}
        self.buffers = {}
        self.live = set()
        self.frames = []
        self.commits = []
        self.destination = None
        self.buffer_scale = None
        self.ack = None
        self.attached = None
        self.layer = None
        self.fractional = None
        self.closed = False
        self.indexed = indexed
        self.menu = menu
        self.keyboard = None
        self.surface = None
        self.text_input = None
        self.surrounding = ""
        self.change_cause = 0
        self.published_input = []

    def recv(self):
        while True:
            if len(self.data) >= 8:
                obj, header = struct.unpack_from("=II", self.data)
                length, opcode = header >> 16, header & 0xFFFF
                assert length >= 8 and length % 4 == 0
                if len(self.data) >= length:
                    payload = self.data[8:length]
                    self.data = self.data[length:]
                    return obj, opcode, payload
            data, control, flags, _ = self.socket.recvmsg(65536, socket.CMSG_SPACE(16 * 4))
            assert not (flags & socket.MSG_CTRUNC)
            if not data:
                return None
            self.data += data
            for level, kind, value in control:
                assert (level, kind) == (socket.SOL_SOCKET, socket.SCM_RIGHTS)
                descriptors = array.array("i")
                descriptors.frombytes(value)
                self.fds.extend(descriptors)

    def send(self, *messages, fd=None):
        remaining = memoryview(b"".join(messages))
        control = [] if fd is None else [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))]
        while remaining:
            sent = self.socket.sendmsg([remaining], control)
            control = []
            if not sent:
                raise BrokenPipeError("fixture socket closed")
            remaining = remaining[sent:]

    def handle(self, obj, opcode, data):
        interface = self.objects[obj]
        args = struct.unpack(f"={len(data) // 4}I", data)
        match interface, opcode:
            case "wl_display", 1:
                self.objects[args[0]] = "wl_registry"
                self.send(*(message(args[0], 0, words(name) + string(interface) + words(version))
                            for name, (interface, version) in GLOBALS.items()))
            case "wl_display", 0:
                self.send(message(args[0], 0, words(0)), message(1, 1, words(args[0])))
            case "wl_registry", 0:
                interface = GLOBALS[args[0]][0]
                self.objects[args[-1]] = interface
                if interface == "wl_seat" and (self.indexed or self.menu):
                    self.send(message(args[-1], 0, words(2)))
            case "wl_seat", 1:
                self.keyboard = args[0]
                self.objects[self.keyboard] = "wl_keyboard"
                text = keymap(self.menu)
                with tempfile.TemporaryFile() as staging:
                    staging.write(text)
                    staging.flush()
                    self.send(message(self.keyboard, 0, words(1, len(text))), fd=staging.fileno())
                if self.menu:
                    # An invalid replacement must preserve the last valid map.
                    with tempfile.TemporaryFile() as staging:
                        self.send(message(self.keyboard, 0, words(1, len(text))), fd=staging.fileno())
                self.send(message(self.keyboard, 5, words(25, 300)))
            case "wl_compositor", 0:
                self.surface = args[0]
                self.objects[self.surface] = "wl_surface"
            case "zwlr_layer_shell_v1", 0:
                self.layer = args[0]
                self.objects[self.layer] = "layer"
                assert args[2:4] == (0, 3)  # Compositor-selected output, overlay.
            case "wp_viewporter", 1:
                self.objects[args[0]] = "viewport"
            case "wp_fractional_scale_manager_v1", 1:
                self.fractional = args[0]
                self.objects[self.fractional] = "fractional"
            case "zwp_text_input_manager_v3", 1:
                self.text_input = args[0]
                self.objects[self.text_input] = "text_input"
            case "text_input", 3:
                size = args[0]
                self.surrounding = data[4:4 + size - 1].decode()
            case "text_input", 4:
                self.change_cause = args[0]
            case "text_input", 7:
                self.published_input.append((self.surrounding, self.change_cause))
                self.change_cause = 0
            case "wl_shm", 0:
                self.objects[args[0]] = "pool"
                fd = self.fds.pop(0)
                try:
                    assert os.fstat(fd).st_size == args[1]
                finally:
                    os.close(fd)
            case "pool", 0:
                buffer_id, offset, width, height, stride, format_ = args
                assert (offset, stride, format_) == (0, width * 4, 0)
                self.objects[buffer_id] = "buffer"
                self.buffers[buffer_id] = (width, height)
            case "layer", 6:
                self.ack = args[0]
            case "viewport", 2:
                self.destination = args
            case "wl_surface", 8:
                self.buffer_scale = args[0]
            case "wl_surface", 1:
                self.attached = args[0]
            case "buffer", 0:
                assert obj not in self.live or self.closed
            case "wl_surface", 6:
                self.commit()

    def commit(self):
        self.commits.append(self.attached)
        if len(self.commits) == 1:
            assert self.attached is None
            self.send(message(self.layer, 0, words(71, 420, 318)),
                      message(self.layer, 0, words(72, 421, 319)),
                      message(self.fractional, 0, words(150)))
            return
        assert self.ack == 72
        assert self.destination == (421, 319)
        assert self.buffer_scale == 1
        assert self.attached not in self.live
        self.live.add(self.attached)
        self.frames.append((self.attached, self.buffers[self.attached]))
        if len(self.frames) == 1:
            assert self.frames[0][1] == (526, 399)
            self.send(message(self.fractional, 0, words(180)))
        elif len(self.frames) == 2:
            assert self.frames[1][1] == (632, 479)
            previous = self.frames[0][0]
            self.live.remove(previous)
            self.send(message(previous, 0), message(self.fractional, 0, words(120)))
        elif len(self.frames) == 3:
            assert self.frames[2][1] == (421, 319)
            if self.indexed or self.menu:
                previous = self.frames[1][0]
                self.live.remove(previous)
                keys = (40, 18) if self.menu else (44,)  # US intl dead acute + E or Z.
                packets = []
                for key in keys:
                    packets.extend((message(self.keyboard, 3, words(91, 1, key, 1)),
                                    message(self.keyboard, 3, words(92, 1, key, 0))))
                self.send(message(previous, 0), message(self.keyboard, 1, words(90, self.surface, 0)),
                          message(self.text_input, 0, words(self.surface)), *packets)
            else:
                self.closed = True
                self.send(message(self.layer, 1))
        elif len(self.frames) == 4 and self.menu:
            assert ("é", 1) in self.published_input
            self.closed = True
            self.send(message(self.keyboard, 3, words(93, 2, 28, 1)))
        elif self.indexed and len(self.frames) == 4:
            previous = self.frames[2][0]
            self.live.remove(previous)
            self.send(message(previous, 0))
        elif self.indexed and len(self.frames) == 5:
            self.closed = True
            self.send(message(self.keyboard, 3, words(93, 2, 28, 1)),
                      message(self.keyboard, 3, words(94, 2, 28, 0)))
        else:
            raise AssertionError("Unexpected redundant buffer commit")

    def check(self):
        try:
            while request := self.recv():
                self.handle(*request)
            expected_frames = 4 if self.menu else 5 if self.indexed else 3
            assert self.closed and len(self.frames) == expected_frames
            if self.indexed:
                assert ("z", 1) in self.published_input
        finally:
            for fd in self.fds:
                os.close(fd)



def prepare_index(root, env):
    compiler = shutil.which("plocate-build")
    executable = shutil.which("plocate")
    if not compiler or not executable:
        return None
    target = root / "Zebra file.txt"
    target.touch()
    paths = root / "paths"
    paths.write_text(str(target) + "\n")
    database = root / "database"
    subprocess.run([compiler, "--plaintext", "--require-visibility", "no", paths, database],
                   check=True, timeout=4)
    marker = root / "opened"
    env.update(ROFI_TEST_DB=str(database), ROFI_TEST_PLOCATE=executable, ROFI_TEST_MARKER=str(marker))
    plocate = root / "plocate"
    plocate.write_text('#!/bin/sh\nexec "$ROFI_TEST_PLOCATE" --database "$ROFI_TEST_DB" "$@"\n')
    opener = root / "xdg-open"
    opener.write_text('#!/bin/sh\nprintf "%s\\n" "$1" > "$ROFI_TEST_MARKER"\n')
    for command in (plocate, opener):
        command.chmod(0o700)
    return target, marker

def run_fixture(native_bin, menu=False):
    server, client = socket.socketpair()
    with server, client, tempfile.TemporaryDirectory() as isolated:
        server.settimeout(4)
        env = dict(os.environ, WAYLAND_SOCKET=str(client.fileno()), HOME=isolated,
                   XDG_CACHE_HOME=isolated, XDG_CONFIG_HOME=isolated, XDG_DATA_HOME=isolated,
                   XDG_DATA_DIRS=isolated, PATH=isolated, LC_ALL="C.UTF-8")
        for key in ("LD_PRELOAD", "ROFI_RS_PROFILE_FD", "WAYLAND_DEBUG", "XCOMPOSEFILE"):
            env.pop(key, None)
        index = None if menu else prepare_index(Path(isolated), env)
        mode = ["-dmenu", "-no-config", "-i", "-no-custom", "-format", "i:s"] if menu else ["-show", "files"]
        with subprocess.Popen([native_bin, *mode], env=env, stdin=subprocess.PIPE, pass_fds=(client.fileno(),),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as launcher:
            client.close()
            if menu:
                launcher.stdin.write("Other\nÉditeur β\n".encode())
            launcher.stdin.close()
            try:
                Fixture(server, bool(index), menu).check()
                launcher.wait(timeout=4)
                stdout, stderr = launcher.stdout.read(), launcher.stderr.read()
            except BaseException:
                launcher.kill()
                launcher.wait(timeout=4)
                stderr = launcher.stderr.read()
                if stderr:
                    print(stderr.decode(errors="replace"))
                raise
            assert launcher.returncode == 0, stderr
            assert stdout == ("1:Éditeur β\n".encode() if menu else b"")
            if menu:
                assert b"invalid keyboard map" in stderr
        if index:
            target, marker = index
            deadline = time.monotonic() + 2
            while not marker.is_file() and time.monotonic() < deadline:
                time.sleep(0.01)
            assert marker.read_text() == str(target) + "\n"
    if menu:
        print("Native dmenu protocol fixture passed dead-key compose, malformed keymap recovery and UTF-8 output")
    else:
        search = ", indexed query and selected path launch" if index else " (plocate fixture skipped)"
        print(f"Native files protocol fixture passed configure, fractional resize, buffer release{search}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native_bin", type=Path)
    args = parser.parse_args()
    native_bin = args.native_bin.resolve()
    run_fixture(native_bin)
    run_fixture(native_bin, menu=True)


if __name__ == "__main__":
    main()
