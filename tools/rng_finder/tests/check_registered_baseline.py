"""Replay synthetic protocol fixtures against the exact historical Python sources and Rust."""
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

from check_worker_baseline import DEFAULT_DESKTOP, TOOL, contents
from measure_workers import measure_isolated, world_fixture

FIXTURE = TOOL / 'tests/fixtures/registered_v1/worker.json'
REVISION = 'db814349cc0ab489606688bcc5b10eee58c4632a'


def extract_reference(directory):
    # Materialize only the historical Python modules used by these requests.
    # No installed checkout, profiles, worlds or external binaries are needed.
    for name in ('desktop_worker', 'backend', 'combine', 'terrain_scan', 'rng_cleanup',
                 'populated_cleanup', 'runtime_assets'):
        raw = subprocess.check_output(['git', 'show', f'{REVISION}:tools/rng_finder/{name}.py'], cwd=TOOL)
        (directory / f'{name}.py').write_bytes(raw)
    return [sys.executable, '-B', '-s', directory / 'desktop_worker.py']


def cancel(command, root, env, case):
    with subprocess.Popen(command, cwd=root, env=env, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            child.stdin.write(case['partial'])
            child.stdin.flush()
            deadline = time.monotonic() + 10
            while child.poll() is None and time.monotonic() < deadline:
                status = Path(f'/proc/{child.pid}/status').read_text()
                caught = int(status.split('SigCgt:')[1].split()[0], 16)
                if caught & (1 << (signal.SIGTERM - 1)):
                    child.terminate()
                    break
                time.sleep(.005)
            else:
                raise AssertionError('Worker did not install its cancellation handler')
            out, err = child.communicate(timeout=5)
            assert child.returncode == case['exit'] and json.loads(out) == case['event'], (out, err)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()


def replay(case, command, native, label):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        env = dict(HOME=tmp, PATH='', PYTHONDONTWRITEBYTECODE='1', PYTHONUTF8='1')
        name = case['name']
        if name == 'cancel':
            cancel(command, root, env, case)
            assert not list(root.iterdir())
            return
        escaped_root = json.dumps(str(root))[1:-1]
        request = json.loads(json.dumps(case['request']).replace('${ROOT}', escaped_root))
        event = json.loads(json.dumps(case['event']).replace('${ROOT}', escaped_root))
        outputs = {}
        if name == 'seed':
            world_fixture(root)
        if name == 'export':
            files = {'rng-combined.schematic': b'\x00\xfffixture', 'rng-finder-plan.txt': b'Player position: -1, 5, 8\n'}
            (root / 'source').mkdir()
            (root / 'destination').mkdir()
            for filename, data in files.items():
                (root / 'source' / filename).write_bytes(data)
                outputs[f'destination/{filename}'] = hashlib.sha256(data).hexdigest()
            if native:
                request['expected_sha256'] = {Path(path).name: sha for path, sha in outputs.items()}
        before, dirs = contents(root)
        result, seconds, rss = measure_isolated(command, request, root, env=env, timeout=15)
        assert result.returncode == case['exit'], (result.stdout, result.stderr)
        assert json.loads(result.stdout) == event, result.stdout
        after, final_dirs = contents(root)
        assert dirs == final_dirs
        for path, state in before.items():
            assert after.pop(path) == state
        assert {path: state[0] for path, state in after.items()} == outputs
        print(f'{name} {label} elapsed_ms={seconds*1000:.2f} peak_rss_kib={rss}', flush=True)


def main():
    fixture = json.loads(FIXTURE.read_text())
    assert fixture['schema'] == 'registered-worker-v1' and fixture['revision'] == REVISION
    with tempfile.TemporaryDirectory(dir='/tmp') as temp:
        directory = Path(temp)
        reference = extract_reference(directory)
        tool = directory / 'tools/rng_finder'
        tool.mkdir(parents=True)
        evidence = directory / 'evidence'
        evidence.mkdir()
        desktop = Path(os.environ.get('RNG_TEST_DESKTOP', DEFAULT_DESKTOP)).resolve(strict=True)
        for case in fixture['cases']:
            flag = {'seed': ['--world-worker'], 'export': ['--registered-terrain-export', tool]}
            rust = [desktop, *flag.get(case['name'], ['--registered-terrain-worker', tool, evidence])]
            for trial in ('first', 'repeat'):
                for native, cmd in [(False, reference), (True, rust)]:
                    replay(case, cmd, native, ('Rust' if native else 'Python') + ' ' + trial)
        assert not list(evidence.iterdir())
    print('Historical seed, export, validation and interrupted input matched twice.')


if __name__ == '__main__':
    main()
