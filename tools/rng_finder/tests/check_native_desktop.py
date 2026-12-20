"""Prepare and export fixed desktop candidates with only the JDK on PATH."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import sys
import threading
import subprocess
import tempfile
import time
from unittest.mock import patch

from check_rust_batch import TOOL as CHECKOUT, MOB, FORTUNE
from check_rust_inventory import make_save, snapshot
import backend
import candidate_batch
import mob_batch

DESKTOP = Path(os.environ.get('RNG_TEST_DESKTOP', CHECKOUT / 'desktop/target/release/rng-finder-desktop')).resolve()
DESKTOP_TOOL = (DESKTOP.parents[3] if DESKTOP.parts[-4:-1] in
                (('desktop', 'target', 'release'), ('desktop', 'target', 'debug')) else CHECKOUT)
TOOL = Path(os.environ.get('RNG_TEST_TOOL', DESKTOP_TOOL)).resolve()
CASES = [
    ('Mob', MOB, '2:1:144'),
    ('Fortune', FORTUNE, '0:-1:64'),
    ('Iron', dict(seed='12345', x='-23040', z='51200', view='10', radius='0',
                  max_clearance='0', world=''), '-18:40:96'),
    ('Gold', dict(seed='12345', x='7680', z='8960', view='10', radius='0', world='',
                  max_clearance='0', difficulty='3', successes='1/3', advances='0', exact=False),
     '6:7:96'),
]


def worker_environment(root):
    env = {key: value for key, value in os.environ.items()
           if not key.startswith('RNG_PYTHON_')}
    env['PATH'] = str(root / 'jdk')
    return env


def invoke(root, flag, **request):
    result = subprocess.run([DESKTOP, flag], cwd=root,
                            env=worker_environment(root),
                            input=json.dumps(request) + '\n', timeout=240,
                            text=True, capture_output=True)
    assert result.returncode == 0, (result.stdout[-500:], result.stderr[-500:])
    events = [json.loads(line) for line in result.stdout.splitlines()]
    if request["action"] == "search":
        assert len(events) > 1 and all(event["kind"] == "progress" for event in events[:-1])
    else:
        assert len(events) == 1
    return events[-1]


def cancel_search(root):
    """Exercise the actual desktop process group without Python on its PATH."""
    output = root / 'cancelled'
    request = dict(action='mob_batch', mode='Fortune', batch='cancel', values=FORTUNE, output=str(output))
    with subprocess.Popen([DESKTOP, '--batch-worker'], cwd=root, env=worker_environment(root),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, start_new_session=True,
                          text=True) as process:
        def stop_group(sig):
            try:
                os.killpg(process.pid, sig)
            except ProcessLookupError:
                pass
        watchdog = threading.Timer(60, stop_group, args=(signal.SIGKILL,))
        watchdog.start()
        try:
            process.stdin.write(json.dumps(request) + '\n')
            process.stdin.close()
            events = []
            for line in process.stdout:
                event = json.loads(line)
                events.append(event)
                if event.get('candidate', {}).get('status') == 'checking':
                    stop_group(signal.SIGTERM)
            assert process.wait() == 0, events[-1:]
        finally:
            watchdog.cancel()
            if process.poll() is None:
                stop_group(signal.SIGKILL)
    assert events[-1] == dict(kind='cancelled', batch='cancel'), events[-1:]
    assert not output.exists()


def cancel_stalled_java(root, mode, values, selected):
    """Cancel only the worker while its terrain or palette JVM is stopped."""
    scratch = root / f'stalled-{mode.lower()}-tmp'
    scratch.mkdir()
    output = root / f'stalled-{mode.lower()}-cancelled'
    request = dict(mode=mode, batch='stalled-java', values=values, output=str(output))
    if mode in ('Iron', 'Gold'):
        request.update(action='mob_prepare', id=selected,
                       fingerprint=candidate_batch.fingerprint(mode, values))
    else:
        request.update(action='mob_batch')
    if mode == 'Gold':
        pattern, source, result = '*', 'states.bin', 'palette.nbt'
        world = Path(values['world'])
        before = snapshot(world)
    elif mode == 'Iron':
        pattern, source, result = 'rng-inventory-*', 'chunks.bin', 'inventory.bin'
    else:
        pattern, source, result = 'rng-terrain-*', 'points.bin', 'result.bin'
    env = dict(worker_environment(root), TMPDIR=str(scratch))

    def wait_for(check, seconds, error):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            data = check()
            if data:
                return data
            time.sleep(0.002)
        raise TimeoutError(error)

    with tempfile.TemporaryFile(mode='w+t', dir=scratch) as stdin:
        stdin.write(json.dumps(request) + '\n')
        stdin.seek(0)
        with subprocess.Popen([DESKTOP, '--batch-worker'], cwd=root, env=env, stdin=stdin,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              start_new_session=True, text=True) as process:
            def kill_group():
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass

            def active_session():
                assert process.poll() is None, 'Worker exited before starting the expected JVM'
                pending = next((path for path in scratch.glob(pattern)
                                if (path / source).is_file() and not (path / result).exists()), None)
                if pending is None:
                    return None
                if mode == 'Gold':
                    signature = [b'LegacyPalette', os.fsencode(pending / source),
                                 os.fsencode(pending / result), b'']
                else:
                    signature = [b'TerrainScan', b'--session', b'']
                children = Path(f'/proc/{process.pid}/task/{process.pid}/children')
                for pid in children.read_text().split():
                    try:
                        argv = (Path('/proc') / pid / 'cmdline').read_bytes().split(b'\0')
                    except (FileNotFoundError, ProcessLookupError):
                        continue
                    if (os.path.basename(argv[0]) == b'java'
                            and argv[-len(signature):] == signature):
                        return int(pid), pending
                return None

            watchdog = threading.Timer(60, kill_group)
            watchdog.daemon = True
            watchdog.start()
            try:
                jvm, pending = wait_for(active_session, 50, 'No active Java request was observed')
                os.kill(jvm, signal.SIGSTOP)
                proc = Path(f'/proc/{jvm}')
                wait_for(lambda: any(line.startswith('State:\tT')
                                     for line in (proc / 'status').read_text().splitlines()),
                         2, 'JVM did not stop')
                assert (pending / source).is_file() and not (pending / result).exists()
                process.send_signal(signal.SIGTERM)
                stdout, stderr = process.communicate(timeout=2)
                events = [json.loads(line) for line in stdout.splitlines()]
                assert process.returncode == 0, (events[-1:], stderr[-500:])
                assert events[-1:] == [dict(kind='cancelled', batch=request['batch'])], events[-1:]
                assert not proc.exists(), 'JVM was not reaped before worker exit'
                assert not pending.exists(), 'Active Java request directory leaked'
                assert not any((path / source).exists() for path in scratch.glob(pattern)), 'Java request leaked'
                assert not output.exists()
            finally:
                watchdog.cancel()
                kill_group()
                process.wait(timeout=5)
    if mode == 'Gold':
        assert snapshot(world) == before


def section(plan, marker):
    assert plan.count(marker) == 1, marker
    return json.loads(plan.split(marker, 1)[1].split('\n\n', 1)[0])


def prepare_and_export(root, mode, values, selected, name):
    token = (mob_batch.fingerprint(values) if mode == 'Mob'
             else candidate_batch.fingerprint(mode, values))
    start = time.monotonic()
    event = invoke(root, '--batch-worker', action='mob_prepare', mode=mode,
                   id=selected, batch=mode, fingerprint=token,
                   values=values, output=str(root / name))
    assert event['id'] == selected and event['fingerprint'] == token, event
    export = root / f'{name}-export'
    export.mkdir()
    saved = invoke(root, '--export-worker', action='export', source=event['directory'],
                   destination=str(export), expected_sha256=event['expected_sha256'])
    assert saved['kind'] == 'exported', saved
    assert {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
            for p in export.iterdir()} == event['expected_sha256']
    assert (export / 'rng-finder-plan.txt').read_text(encoding='utf-8') == event['plan']
    print(f'{mode} {selected} {name} prepared and exported in {time.monotonic() - start:.2f}s', flush=True)
    return event


def run(mode, values, selected):
    with tempfile.TemporaryDirectory(prefix='rng-native-') as temp:
        root = Path(temp)
        (root / 'jdk').mkdir()
        for name in ('java', 'javac'):
            (root / 'jdk' / name).symlink_to(shutil.which(name))
        if sys.platform.startswith('linux') and mode in ('Fortune', 'Iron'):
            cancel_stalled_java(root, mode, values, selected)
        if mode == 'Fortune':
            cancel_search(root)
            direct = root / 'direct'
            result = invoke(root, '--batch-worker', action='search', mode=mode,
                            values=values, output=str(direct))
            assert result['kind'] == 'result' and result['region'] == ['0', '-1']
            assert {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                    for p in direct.iterdir()} == result['expected_sha256']
        if mode in ('Gold', 'Iron'):
            generated_event = prepare_and_export(root, mode, values, selected, 'generated')
            generated_plan = generated_event['plan']
            generated = section(generated_plan, 'Generated cleanup inventory JSON:\n')
            assert generated['schema'] == 'generated-cleanup-v1'
            assert generated['seed'] == values['seed']
            assert generated['complete'] is False and generated['footprint']
            assert 'Saved census JSON:\n' not in generated_plan
            assert 'Populated reference UNAVAILABLE:' in generated_plan
            assert 'rng-combined.schematic' in generated_event['expected_sha256']

            with patch.object(backend, 'BINARY', TOOL / 'target/release/rng-finder'), \
                    patch.dict(os.environ, worker_environment(root), clear=True):
                world = make_save(root, mode, values, int(selected.rsplit(':', 1)[1]))
            before = snapshot(world)
            inspected = invoke(root, '--world-worker', action='world', path=str(world))
            assert inspected['seed'] == values['seed']
            values = dict(values, world=inspected['path'])
            if sys.platform.startswith('linux') and mode == 'Gold':
                cancel_stalled_java(root, mode, values, selected)
            saved_event = prepare_and_export(root, mode, values, selected, 'saved')
            saved_plan = saved_event['plan']
            saved = section(saved_plan, 'Saved census JSON:\n')
            assert saved['schema'] == 'saved-census-v1' and saved['mode'] == mode
            assert saved['seed'] == values['seed'] and saved['save'] == inspected['path']
            assert saved['saved_time'] == 123 and saved['complete'] is False
            assert section(saved_plan, 'Generated cleanup inventory JSON:\n') == generated
            assert 'Populated reference UNAVAILABLE:' not in saved_plan
            artifact = 'rng-combined.litematic' if mode == 'Gold' else 'rng-combined.schematic'
            assert artifact in saved_event['expected_sha256']
            assert before == snapshot(world)
        else:
            prepare_and_export(root, mode, values, selected, 'selected')


if __name__ == '__main__':
    for case in CASES:
        run(*case)
