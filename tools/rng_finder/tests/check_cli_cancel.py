"""Interrupt Linux CLI assembly after its first component is created."""

import ctypes
import os
from pathlib import Path
import select
import signal
import struct
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager


CLI = Path(os.environ.get('RNG_TEST_TOOL', Path(__file__).resolve().parents[1])).resolve() / 'target/release/rng-finder'
# The Iron fixture in check_native_processes.py still has village generation
# and combined assembly ahead of it when the grid is first created.
COMMAND = [CLI, '--golem', '12345', '0', '0', '128', '10', 'out']
FIRST_COMPONENT = 'bullet-hopper-grid.schematic'
COMBINED = 'rng-combined.schematic'
OUTPUTS = {FIRST_COMPONENT, 'golem-village.schematic', COMBINED,
           'rng-finder-plan.txt', 'rng-combined-plan.txt',
           *(f'rng-combined-plan-{height}.txt' for height in range(32, 161, 32))}
IN_CREATE = 0x100
EVENT = struct.Struct('iIII')


@contextmanager
def watch_creations(directory):
    libc = ctypes.CDLL(None, use_errno=True)
    libc.inotify_init1.argtypes = [ctypes.c_int]
    libc.inotify_add_watch.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_uint32]
    fd = libc.inotify_init1(os.O_CLOEXEC)
    if fd < 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))
    try:
        if libc.inotify_add_watch(fd, os.fsencode(directory), IN_CREATE) < 0:
            error = ctypes.get_errno()
            raise OSError(error, os.strerror(error))
        yield fd
    finally:
        os.close(fd)


def wait_for_grid(fd, child):
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        if select.select([fd], [], [], 0.25)[0]:
            events = os.read(fd, 4096)
            offset = 0
            while offset < len(events):
                _, mask, _, length = EVENT.unpack_from(events, offset)
                offset += EVENT.size
                name = events[offset:offset + length].split(b'\0', 1)[0]
                if mask & IN_CREATE and name == os.fsencode(FIRST_COMPONENT):
                    child.send_signal(signal.SIGSTOP)
                    return
                offset += length
        if child.poll() is not None:
            raise AssertionError('CLI exited before creating the first component')
    raise TimeoutError('CLI did not create the first component')


def wait_for_stop(child):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        pid, status = os.waitpid(child.pid, os.WNOHANG | os.WUNTRACED)
        if pid:
            if os.WIFSTOPPED(status) and os.WSTOPSIG(status) == signal.SIGSTOP:
                return
            if os.WIFEXITED(status) or os.WIFSIGNALED(status):
                child.returncode = os.waitstatus_to_exitcode(status)
            raise AssertionError('CLI did not stop for cancellation')
        time.sleep(0.001)
    raise TimeoutError('CLI did not report the requested stop')


def check_cancel(signum):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        output = root / 'out'
        output.mkdir()
        keep = output / 'keep.schematic'
        original = b'unrelated file\n'
        keep.write_bytes(original)
        metadata = keep.stat()
        env = dict(os.environ, PATH='', RNG_DESKTOP_PLANS='1')
        env.pop('RNG_PYTHON_ASSEMBLY', None)

        with watch_creations(output) as watcher, \
                subprocess.Popen(COMMAND, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            try:
                wait_for_grid(watcher, child)
                wait_for_stop(child)
                assert (output / FIRST_COMPONENT).is_file()
                assert not (output / COMBINED).exists(), 'Combined assembly finished before the stop'
                child.send_signal(signum)
                child.send_signal(signal.SIGCONT)
                _, stderr = child.communicate(timeout=15)
                assert child.returncode != 0, stderr.decode(errors='replace')
            finally:
                if child.poll() is None:
                    child.kill()
                    child.communicate(timeout=15)

        assert set(output.iterdir()) == {keep}, sorted(p.name for p in output.iterdir())
        assert keep.read_bytes() == original
        retry = subprocess.run(COMMAND, cwd=root, env=env, stdin=subprocess.DEVNULL,
                               capture_output=True, timeout=120)
        assert retry.returncode == 0, retry.stderr.decode(errors='replace')
        assert {file.name for file in output.iterdir()} == OUTPUTS | {keep.name}
        assert keep.read_bytes() == original
        assert keep.stat().st_ino == metadata.st_ino
        assert keep.stat().st_mtime_ns == metadata.st_mtime_ns
        print(f'{signum.name} rolled back assembly, preserved the unrelated file and allowed retry')


if __name__ == '__main__':
    if sys.platform != 'linux':
        raise SystemExit('CLI cancellation check requires Linux inotify')
    for signum in (signal.SIGINT, signal.SIGTERM):
        check_cancel(signum)
