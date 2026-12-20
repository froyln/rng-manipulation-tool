"""Trace release CLI assembly and desktop workers on Linux without Python on PATH."""

import argparse
from collections import Counter
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import tempfile
import time

from check_rust_batch import FORTUNE, TOOL as CHECKOUT
from combine import read_nbt, write_nbt
from test_quad_schedule import values as schedule_values

TOOL = Path(os.environ.get('RNG_TEST_TOOL', CHECKOUT)).resolve()
DESKTOP = Path(os.environ.get('RNG_TEST_DESKTOP', TOOL / 'desktop/target/release/rng-finder-desktop')).resolve()
CALCULATOR = (TOOL / 'target/release/rng-finder').resolve()
ARITHMETIC = (TOOL / 'target/debug/examples/mwr_arithmetic').resolve()
QUAD_PASS = (TOOL / 'target/debug/examples/quad_pass').resolve()
ADVANCED_PASS = (TOOL / 'target/debug/examples/advanced_pass').resolve()

TRACEME, CONT, SETOPTIONS, GETEVENTMSG = 0, 7, 0x4200, 0x4201
FORK, VFORK, CLONE, EXEC = 1, 2, 3, 4
OPTIONS = sum(1 << event for event in (FORK, VFORK, CLONE, EXEC)) | (1 << 20)  # EXITKILL
WAIT_ALL = 0x40000000  # Linux __WALL, including clone threads.


def ptrace(request, pid=0, data=0):
    libc = ptrace.libc
    if libc.ptrace(request, pid, 0, data) == -1:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def kill_group(pid, sig):
    try:
        os.killpg(pid, sig)
    except ProcessLookupError:
        pass


def trace(root, env, command, data=b'', *, cancel_at=None, hold_child=False, timeout=120,
          single_process=False):
    """Return stdout and actual exec paths, optionally cancelling at a child's exec stop."""
    label = ' '.join(map(str, command))
    with tempfile.TemporaryFile() as stdin, tempfile.TemporaryFile() as stdout, \
            tempfile.TemporaryFile() as stderr:
        stdin.write(data)
        stdin.seek(0)
        leader = os.fork()
        if leader == 0:
            try:
                os.setsid()
                os.chdir(root)
                for fd, stream in enumerate((stdin, stdout, stderr)):
                    os.dup2(stream.fileno(), fd)
                ptrace(TRACEME)
                os.kill(os.getpid(), signal.SIGSTOP)
                os.execve(command[0], command, env)
            except BaseException as error:
                os.write(2, f'{error}\n'.encode())
                os._exit(125)

        live = {leader}
        pending_stops = set()
        executions = []
        cancelled = False
        held = None
        leader_status = None
        deadline = time.monotonic() + timeout
        try:
            _, status = os.waitpid(leader, 0)
            if not os.WIFSTOPPED(status):
                live.remove(leader)
                stderr.seek(0)
                raise RuntimeError(f'Trace setup failed: {stderr.read().decode(errors="replace").strip()}')
            ptrace(SETOPTIONS, leader, OPTIONS)
            ptrace(CONT, leader)
            while live:
                if time.monotonic() >= deadline:
                    raise TimeoutError(f'{label}: processes still active {sorted(live)}')
                pid, status = os.waitpid(-1, os.WNOHANG | WAIT_ALL)
                if pid == 0:
                    time.sleep(.002)
                    continue
                if os.WIFEXITED(status) or os.WIFSIGNALED(status):
                    live.discard(pid)
                    if pid == leader:
                        leader_status = os.waitstatus_to_exitcode(status)
                    continue
                if not os.WIFSTOPPED(status):
                    raise RuntimeError(f'Unexpected trace status {status} for {pid}')
                event = status >> 16
                if pid not in live and event != EXEC:
                    # The initial stop may be reported before the parent's fork event.
                    pending_stops.add(pid)
                    continue
                if event in (FORK, VFORK, CLONE):
                    spawned = ctypes.c_ulong()
                    ptrace(GETEVENTMSG, pid, ctypes.byref(spawned))
                    live.add(spawned.value)
                    if single_process:
                        raise AssertionError(f'{label}: launched task {spawned.value}')
                    if spawned.value in pending_stops:
                        pending_stops.remove(spawned.value)
                        ptrace(CONT, spawned.value)
                elif event == EXEC:
                    former_tid = ctypes.c_ulong()
                    ptrace(GETEVENTMSG, pid, ctypes.byref(former_tid))
                    live.discard(former_tid.value)
                    live.add(pid)
                    path = Path(os.readlink(f'/proc/{pid}/exe'))
                    executions.append(path)
                    if path == cancel_at and not cancelled:
                        cancelled = True
                        if hold_child:
                            assert pid != leader
                            held = pid
                            os.kill(leader, signal.SIGTERM)
                            deadline = min(deadline, time.monotonic() + 2)
                            # Leave the child at its exec stop. Only the worker receives SIGTERM.
                            continue
                        kill_group(leader, signal.SIGTERM)
                        deadline = min(deadline, time.monotonic() + 15)
                stopped = os.WSTOPSIG(status)
                ptrace(CONT, pid, 0 if event or stopped == signal.SIGSTOP else stopped)
        finally:
            if live or pending_stops:
                kill_group(leader, signal.SIGKILL)
                for pid in live | pending_stops:
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                cleanup_deadline = time.monotonic() + 5
                while time.monotonic() < cleanup_deadline:
                    try:
                        pid, status = os.waitpid(-1, os.WNOHANG | WAIT_ALL)
                    except ChildProcessError:
                        break
                    if pid == 0:
                        time.sleep(.002)
                    elif os.WIFSTOPPED(status):
                        try:
                            os.kill(pid, signal.SIGKILL)
                        except ProcessLookupError:
                            pass
                else:
                    raise TimeoutError(f'{label}: timed out reaping traced descendants')

        try:
            os.killpg(leader, 0)
        except ProcessLookupError:
            pass
        else:
            kill_group(leader, signal.SIGKILL)
            raise AssertionError(f'{label}: orphan descendants remained in process group {leader}')
        if held is not None and Path(f'/proc/{held}').exists():
            raise AssertionError(f'{label}: held child was not reaped')
        stdout.seek(0)
        stderr.seek(0)
        result = stdout.read().decode()
        if leader_status != 0:
            raise AssertionError((label, leader_status, result[-1600:], stderr.read().decode(errors='replace')[-1600:]))
        if cancel_at is not None and not cancelled:
            raise AssertionError(f'{label}: never reached the child to cancel: {cancel_at}')
        return result, executions


def check_cli(env):
    # The inputs match check_rust_assembly.py, whose module runs its own differential tests.
    bullet = {'bullet-hopper-grid.schematic'}
    portal = {'autosave-detector.schematic', 'portal-platform.schematic'}
    cases = (
        ('Mob', '--auto-height --view-distance 10 --players-min 1 --players-max 1',
         (0, -10), 0, bullet),
        ('Fortune', '--fortune 12345 diamond 3 4 0 0 25 0 10 out',
         (0, -1), 160, bullet),
        ('Iron', '--golem 12345 0 0 128 10 out',
         (-18, 40), 160, bullet | {'golem-village.schematic'}),
        ('Gold scheduled', '--portal 12345 3 -10000 -10000 25 0 10 out --portal-tick-model',
         (-23, -4), 128, portal | {'tile-tick-grid.schematic'}),
        ('Gold exact', '--portal 553 3 2560 2560 0 29 10 out --exact-advances',
         (2, 2), 128, portal | {'xcom-original-grid.schematic'}),
    )
    env = dict(env, PATH='', RNG_DESKTOP_PLANS='1')
    for name, arguments, region, max_shift, components in cases:
        with tempfile.TemporaryDirectory(prefix='rng-native-cli-') as directory:
            _, executions = trace(directory, env, [str(CALCULATOR), *arguments.split()],
                                  b'12345\nwitch\n0\n0\n128\n16\nout\n', single_process=True)
            assert executions == [CALCULATOR], (name, executions)
            out = Path(directory) / 'out'
            plans = {shift: out / (f'rng-combined-plan-{shift}.txt' if shift else 'rng-combined-plan.txt')
                     for shift in range(0, max_shift + 1, 32)}
            schematic = 'rng-combined.schematic'
            expected = components | {schematic, 'rng-finder-plan.txt'} | {plan.name for plan in plans.values()}
            assert {path.name for path in out.iterdir()} == expected, name
            combined = read_nbt((out / schematic).read_bytes())
            width, height, length = [combined[field][1] for field in ('Width', 'Height', 'Length')]
            assert width > 0 and height > 0 and length > 0, name
            assert len(combined['Blocks'][1]) == len(combined['Data'][1]) == width * height * length, name
            origin = re.compile(r'^Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)$', re.M)
            x, y, z = map(int, origin.search(plans[0].read_text()).groups())
            for shift, file in plans.items():
                plan = file.read_text()
                assert tuple(map(int, origin.search(plan).groups())) == (x, y + shift, z), (name, shift)
                assert f'Combined dimensions: {width} x {height} x {length}\n' in plan, (name, shift)
                assert f'Mansion region: {region[0]}, {region[1]}\n' in plan, (name, shift)
            print(f'{name} CLI: {CALCULATOR.name}, {len(plans)} placement plan(s)', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli-only', action='store_true', help='trace only the five CLI assembly fixtures')
    args = parser.parse_args()
    if os.uname().sysname != 'Linux':
        raise SystemExit('This check requires Linux ptrace')
    ptrace.libc = ctypes.CDLL(None, use_errno=True)
    ptrace.libc.ptrace.restype = ctypes.c_long
    ptrace.libc.ptrace.argtypes = [ctypes.c_uint, ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p]
    env = {key: value for key, value in os.environ.items()
           if not key.startswith('RNG_PYTHON_') and key != 'RNG_EXPORT_WORKER'}
    check_cli(env)
    if args.cli_only:
        return
    jdk = {}
    for name in ('java', 'javac'):
        executable = shutil.which(name)
        if executable is None:
            raise SystemExit(f'Configure {name} before running this check')
        jdk[name] = Path(executable).resolve()

    with tempfile.TemporaryDirectory(prefix='rng-native-processes-') as directory:
        root = Path(directory)
        path = root / 'jdk'
        path.mkdir()
        for name, executable in jdk.items():
            (path / name).symlink_to(executable)
        env['PATH'] = str(path)

        def run(flag, request=None, *, expected=(), optional=(), cancel_at=None, hold_child=False,
                tmpdir=None):
            data = (json.dumps(request) + '\n').encode() if request is not None else b''
            worker_env = env if tmpdir is None else dict(env, TMPDIR=str(tmpdir))
            stdout, executions = trace(root, worker_env, [str(DESKTOP), flag], data, cancel_at=cancel_at,
                                       hold_child=hold_child)
            allowed = {DESKTOP, *expected, *optional}
            if jdk['java'] in expected:
                allowed.add(jdk['javac'])
            unexpected = set(executions) - allowed
            assert executions and executions[0] == DESKTOP and not unexpected, (flag, executions)
            assert set(expected) <= set(executions), (flag, executions)
            label = request['action'] if request is not None else flag
            counts = Counter(path.name for path in executions)
            print(f'{label}: {", ".join(f"{name} ×{n}" if n > 1 else name for name, n in counts.items())}', flush=True)
            return stdout if request is None else [json.loads(line) for line in stdout.splitlines()]

        assert run('--version').startswith('rng-finder-desktop ')
        world = root / 'Test save 🌲'
        region = world / 'region'
        region.mkdir(parents=True)
        level = world / 'level.dat'
        seed = -12345
        raw = write_nbt({'Data': (10, {'DataVersion': (3, 1343), 'RandomSeed': (4, seed),
                                      'Time': (4, 12)})}, root_name='Level')
        level.write_bytes(raw)
        mtime = level.stat().st_mtime_ns
        cli_seed, executions = trace(root, dict(env, PATH=''), [str(CALCULATOR), '--world-seed', world.name],
                                     b'', single_process=True)
        assert executions == [CALCULATOR] and cli_seed == f'{seed}\n'
        assert run('--world-worker', dict(action='world', path=world.name)) == [
            dict(kind='world', path=str(world), seed=str(seed))]
        assert level.read_bytes() == raw and level.stat().st_mtime_ns == mtime
        assert set(world.iterdir()) == {level, region} and not list(region.iterdir())

        source = root / 'source'
        dest = root / 'export'
        dest.mkdir()
        search = dict(action='search', mode='Fortune', values=FORTUNE, output=str(source))
        terrain = (CALCULATOR, jdk['java'])
        result = run('--batch-worker', search, expected=terrain)[-1]
        assert result['kind'] == 'result' and result['region'] == ['0', '-1'], result
        event, = run('--export-worker', dict(action='export', source=str(source), destination=str(dest),
                                             expected_sha256=result['expected_sha256']))
        assert event['kind'] == 'exported', event
        actual = {file.name: hashlib.sha256(file.read_bytes()).hexdigest() for file in dest.iterdir()}
        assert actual == result['expected_sha256'], actual

        def export_snapshot(source, stem):
            target = root / (source.name + '-export')
            target.mkdir()
            event, = run('--witch-worker', dict(action='export', source=str(source), destination=str(target)))
            assert event['kind'] == 'exported', event
            expected = {f'{stem}.json', f'{stem}.txt'}
            assert {file.name for file in target.iterdir()} == expected, event
            for name in expected:
                assert (target / name).read_bytes() == (source / name).read_bytes()

        arithmetic = root / 'arithmetic'
        run('--witch-worker', dict(action='arithmetic', request_path=str(TOOL / 'examples/arithmetic.json'),
                                   output=str(arithmetic)), expected=(ARITHMETIC,))
        assert '-1155484576' in (arithmetic / 'arithmetic-result.txt').read_text()

        export_snapshot(arithmetic, 'arithmetic-result')
        examples = TOOL / 'examples'
        perimeter = examples / 'example-request.json'

        def strict_jdk(profile, home_variable):
            files = json.loads((examples / profile).read_text())['jdk_files']
            paths = [Path(file['path']) for file in files[:2]]
            if home := env.get(home_variable):
                original = Path('/usr/lib/jvm/java-8-openjdk')
                paths = [Path(home) / path.relative_to(original) for path in paths]
            return tuple(path.resolve() for path in paths)

        legacy_jdk = strict_jdk('ref02-native-profile.json', 'RNG_PINNED_JDK8_HOME')
        current_jdk = strict_jdk('strict-runtime.json', 'RNG_PINNED_JDK8U514_HOME')

        cases = (
            (dict(action='quad_schedule', values=schedule_values()), 'quad-schedule', (), ()),
            (dict(action='quad_scene', scene=json.loads(perimeter.read_text())['scene']),
             'pass-result', (QUAD_PASS,), legacy_jdk),
            (dict(action='quad_perimeter', request_path=str(perimeter)),
             'pass-result', (QUAD_PASS,), legacy_jdk),
            (dict(action='quad_perimeter_search', request_path=str(examples / 'example-positive-search.json')),
             'pass-result', (QUAD_PASS,), (*legacy_jdk, *current_jdk)),
            (dict(action='advanced_witch', request_path=str(examples / 'advanced-witch.json')),
             'pass-result', (ADVANCED_PASS,), current_jdk),
        )
        for request, artifact, children, optional in cases:
            output = root / request['action']
            command = dict(request, output=str(output))
            if request['action'] in ('quad_perimeter', 'advanced_witch'):
                interrupted = run('--witch-worker', command, expected=children, optional=optional,
                                  cancel_at=children[0], hold_child=True)
                assert interrupted[-1:] == [dict(kind='cancelled', batch=None)], interrupted[-1:]
                assert all(event['kind'] != 'result' for event in interrupted), interrupted[-1:]
                assert not output.exists(), f'{request["action"]} published partial output'
            events = run('--witch-worker', command, expected=children, optional=optional)
            event = events[-1]
            assert event['kind'] == 'result', event
            data = json.loads((output / f'{artifact}.json').read_text())
            report = (output / f'{artifact}.txt').read_text()
            if artifact == 'quad-schedule':
                assert data['status'] == 'input_schedule_only' and len(data['schedules']) == 1
                assert 'witches not predicted' in report and '1 pairs.' in event['plan']
            else:
                assert report == event['plan']
            if request['action'] == 'advanced_witch':
                assert data['conditions']['trajectories'] == len(events) - 1

            export_snapshot(output, artifact)

        cancelled = root / 'cancelled'
        calculator_tmp = root / 'calculator-cancel-tmp'
        calculator_tmp.mkdir()
        direct_request = dict(search, output=str(cancelled))
        batch_request = dict(search, action='mob_batch', batch='cancel-enumeration',
                             output=str(root / 'cancelled-enumeration'))
        for request in (direct_request, batch_request):
            events = run('--batch-worker', request, expected=(CALCULATOR,), cancel_at=CALCULATOR,
                         hold_child=True, tmpdir=calculator_tmp)
            assert events[-1:] == [dict(kind='cancelled', batch=request.get('batch'))], events[-1:]
            assert not Path(request['output']).exists()
            assert not list(calculator_tmp.iterdir()), 'Calculator cancellation left temporary files'

        events = run('--batch-worker', dict(search, output=str(cancelled)), expected=terrain,
                     cancel_at=jdk['java'])
        assert events[-1] == dict(kind='cancelled', batch=None), events[-1:]
        assert not cancelled.exists()
        retry = run('--batch-worker', direct_request, expected=terrain)[-1]
        assert retry == result
        assert {file.name: hashlib.sha256(file.read_bytes()).hexdigest()
                for file in cancelled.iterdir()} == retry['expected_sha256']


if __name__ == '__main__':
    main()
