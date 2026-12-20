"""Measure fresh Linux worker processes and verify save, export and Witch parity."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time

from check_export_worker import NATIVE, PLAN, PYTHON, TOOL

DESKTOP = Path(os.environ.get('RNG_TEST_DESKTOP', TOOL / 'desktop/target/release/rng-finder-desktop')).resolve()


def measure(command, request, cwd, *, env=None, timeout=240):
    """Return a text CompletedProcess, wall seconds and Linux wait4 peak RSS in KiB."""
    with tempfile.TemporaryFile() as stdin, tempfile.TemporaryFile() as stdout, \
            tempfile.TemporaryFile() as stderr:
        stdin.write((json.dumps(request) + '\n').encode())
        stdin.seek(0)
        start = time.perf_counter_ns()
        child = subprocess.Popen(command, cwd=cwd, env=env, stdin=stdin, stdout=stdout,
                                 stderr=stderr, start_new_session=True)
        timed_out = threading.Event()

        def stop():
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

        def expire():
            timed_out.set()
            stop()

        watchdog = threading.Timer(timeout, expire)
        watchdog.start()
        try:
            _, status, usage = os.wait4(child.pid, 0)
            seconds = (time.perf_counter_ns() - start) / 1_000_000_000
            child.returncode = os.waitstatus_to_exitcode(status)
        finally:
            watchdog.cancel()
            watchdog.join()
            if child.returncode is None:
                stop()
                child.wait()

        stdout.seek(0)
        stderr.seek(0)
        output, errors = (stream.read().decode('utf-8', errors='replace').replace('\r\n', '\n').replace('\r', '\n')
                          for stream in (stdout, stderr))
        if timed_out.is_set():
            raise subprocess.TimeoutExpired(command, timeout, output=output, stderr=errors)
        return subprocess.CompletedProcess(command, child.returncode, output, errors), seconds, usage.ru_maxrss


def measure_isolated(command, request, cwd, *, env=None, timeout=240):
    """Keep previously decoded NBT out of the wait4 parent's RSS high-water mark."""
    args = [sys.executable, str(Path(__file__).resolve()), '--measure-one', str(timeout), *command]
    raw = subprocess.run(args, cwd=cwd, env=env, input=json.dumps(request), text=True,
                         stdout=subprocess.PIPE, check=True)
    code, stdout, stderr, seconds, rss = json.loads(raw.stdout)
    return subprocess.CompletedProcess(command, code, stdout, stderr), seconds, rss


def export_fixture(root):
    source = root / 'source'
    source.mkdir()
    files = {NATIVE: b'\x00\xffsynthetic', PLAN: b'Player position: -1, 2, 3\r\n'}
    for name, data in files.items():
        (source / name).write_bytes(data)
    (root / 'result').mkdir()
    hashes = {name: hashlib.sha256(data).hexdigest() for name, data in files.items()}
    return dict(action='export', source='source', destination='result', expected_sha256=hashes), files


def world_fixture(root):
    from check_rust_world import write_nbt

    world = root / 'Test save 🌲'
    region = world / 'region'
    region.mkdir(parents=True)
    level = world / 'level.dat'
    seed = -12345
    raw = write_nbt({'Data': (10, {'DataVersion': (3, 1343), 'RandomSeed': (4, seed),
                                  'Time': (4, 12)})}, root_name='Level')
    level.write_bytes(raw)
    request = dict(action='world', path=world.name)
    event = dict(kind='world', path=str(world.resolve()), seed=str(seed))
    mtimes = tuple(path.stat().st_mtime_ns for path in (world, region, level))
    return request, (event, raw, mtimes)


def verify_world(root, events, expected):
    event, raw, mtimes = expected
    if events != [event]:
        raise AssertionError('World event differs from the fixture')
    world = root / Path(event['path']).name
    region, level = world / 'region', world / 'level.dat'
    if (set(world.iterdir()) != {region, level} or any(region.iterdir()) or level.read_bytes() != raw
            or tuple(path.stat().st_mtime_ns for path in (world, region, level)) != mtimes):
        raise AssertionError('World seed inspection modified the save')
    return [dict(kind=event['kind'], seed=event['seed'])]


def arithmetic_fixture(_root):
    return dict(action='arithmetic', request_path=str(TOOL / 'examples/arithmetic.json'), output='result'), None


def cases():
    from test_quad_schedule import values

    yield 'world', '--world-worker', world_fixture
    yield 'export', '--export-worker', export_fixture
    yield 'arithmetic', '--witch-worker', arithmetic_fixture
    examples = TOOL / 'examples'
    perimeter = examples / 'example-request.json'
    advanced = examples / 'advanced-witch.json'
    lab = json.loads((examples / 'advanced-witch-general-positive-form.json').read_text())
    for name, request in [
        ('schedule', dict(action='quad_schedule', values=values())),
        ('scene', dict(action='quad_scene', scene=json.loads(perimeter.read_text())['scene'])),
        ('perimeter', dict(action='quad_perimeter', request_path=str(perimeter))),
        ('search', dict(action='quad_perimeter_search', request_path=str(examples / 'example-positive-search.json'))),
        ('advanced', dict(action='advanced_witch', request_path=str(advanced))),
        ('laboratory', dict(action='advanced_witch', request_path=str(advanced), values=lab)),
    ]:
        yield name, '--witch-worker', lambda _, req=request: (dict(req, output='result'), None)


def advanced_result(events, outputs):
    result = json.loads(outputs['pass-result.json'])
    snapshot = json.loads(outputs['pass-snapshot.json'])
    hashes = {name: hashlib.sha256(outputs[name]).hexdigest()
              for name in ('pass-result.json', 'pass-result.txt')}
    if snapshot.pop('outputs') != hashes:
        raise AssertionError('Advanced snapshot hashes differ from the measured output')
    plan = events[-1].pop('plan')
    if plan.encode() != outputs['pass-result.txt']:
        raise AssertionError('Advanced event and exported report differ')
    # Only host and resource measurements can vary. Compare the report around
    # its JSON summary as well as all trajectories and registration identities.
    start = plan.index('\n{') + 1
    summary, end = json.JSONDecoder().raw_decode(plan, start)
    stats = result.pop('conditions')
    if (summary.pop('conditions') != stats or stats['elapsed_seconds'] <= 0
            or stats['trajectories'] != len(events) - 1):
        raise AssertionError('Advanced measurements disagree with trajectory progress')
    return (events, result, snapshot, outputs['advanced-snapshot.json'],
            plan[:start], summary, plan[end:], stats['trajectories'])


def verify(root, case, events, expected):
    if case == 'world':
        return verify_world(root, events, expected)
    outputs = {file.name: file.read_bytes() for file in (root / 'result').iterdir()}
    if case == 'export':
        if events != [dict(kind='exported', paths=[f'result/{NATIVE}', f'result/{PLAN}'])] or outputs != expected:
            raise AssertionError('Ordinary export events or bytes differ from the fixture')
    elif events[-1]['kind'] != 'result':
        raise AssertionError(f'{case} did not produce a result')
    elif case == 'arithmetic':
        if (set(outputs) != {'arithmetic-result.json', 'arithmetic-result.txt', 'arithmetic-snapshot.json'}
                or b'-1155484576' not in outputs['arithmetic-result.txt']):
            raise AssertionError('Arithmetic fixture did not produce the expected snapshot and result')
    elif case in ('advanced', 'laboratory'):
        if set(outputs) != {'pass-result.json', 'pass-result.txt', 'pass-snapshot.json', 'advanced-snapshot.json'}:
            raise AssertionError('Unexpected Advanced artifact set')
        return advanced_result(events, outputs)
    elif ('quad-schedule.json' if case == 'schedule' else 'pass-result.json') not in outputs:
        raise AssertionError(f'Missing {case} artifact')
    return events, outputs


def benchmark(repeats):
    if os.uname().sysname != 'Linux':
        raise SystemExit('The wait4 measurements require Linux')
    print('Each sample starts a fresh process. Cold means first measured run per case and route.')
    print('OS caches stay intact. Linux wait4 peak RSS in KiB can include the inherited memory before exec.')
    print(f'{"case":>10} {"route":>7} {"sample":>7} {"elapsed (ms)":>14} {"peak RSS (KiB)":>15}')
    env = {key: value for key, value in os.environ.items() if not key.startswith('RNG_PYTHON_')}
    for case, flag, fixture in cases():
        baseline = None
        for index in range(repeats):
            for route, command in [('Python', PYTHON), ('Rust', [DESKTOP, flag])]:
                with tempfile.TemporaryDirectory(prefix='rng-measure-') as directory:
                    root = Path(directory)
                    request, expected = fixture(root)
                    worker_env = dict(env, PATH='') if route == 'Rust' else env
                    result, seconds, rss = measure_isolated(command, request, root, env=worker_env, timeout=60)
                    events = [json.loads(line) for line in result.stdout.splitlines()]
                    if result.returncode or not events:
                        raise RuntimeError((command, result.returncode, str(events[-1:])[:800],
                                            result.stderr[-800:]))
                    observed = verify(root, case, events, expected)
                    if baseline is None:
                        baseline = observed
                    elif baseline != observed:
                        raise AssertionError(f'{case} {route}: events or artifacts differ')
                sample = 'cold' if index == 0 else f'warm {index}'
                print(f'{case:>10} {route:>7} {sample:>7} {seconds * 1000:14.2f} {rss:15d}', flush=True)


if __name__ == '__main__':
    if sys.argv[1:2] == ['--measure-one']:
        result, seconds, rss = measure(sys.argv[3:], json.load(sys.stdin), Path.cwd(),
                                       timeout=float(sys.argv[2]))
        print(json.dumps([result.returncode, result.stdout, result.stderr, seconds, rss]))
        sys.exit(0)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repeats', type=int, default=3, help='samples per case and route (default 3)')
    arguments = parser.parse_args()
    if arguments.repeats < 2:
        parser.error('--repeats must be at least 2 for cold and warm measurements')
    benchmark(arguments.repeats)
