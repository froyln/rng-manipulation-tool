"""Replay public versioned fixtures against the Python and embedded release workers."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

TESTS = Path(__file__).resolve().parent
TOOL = TESTS.parent
BASELINE = TESTS / 'fixtures/workers_v1'
DEFAULT_DESKTOP = TOOL / 'desktop/target/release/rng-finder-desktop'
FLAGS = {'export': '--export-worker', 'world': '--world-worker', 'search': '--batch-worker'}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def contents(root):
    """Track files and directories, keeping file mtimes for read-only checks."""
    files = {}
    directories = set()
    for path in root.rglob('*'):
        name = path.relative_to(root).as_posix()
        if path.is_symlink():
            raise AssertionError(f'Unexpected symlink in fixture output: {name}')
        if path.is_dir():
            directories.add(name)
        else:
            files[name] = (digest(path), path.stat().st_mtime_ns)
    return files, directories


def prepare(root, fixture, blobs):
    for directory in fixture.get('directories', []):
        (root / directory).mkdir(parents=True, exist_ok=True)
    for relative, name in fixture.get('files', {}).items():
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(bytes.fromhex(blobs[name]))


def run_case(command, fixture, blobs):
    with tempfile.TemporaryDirectory(prefix='rng-worker-baseline-') as temporary:
        root = Path(temporary).resolve()
        prepare(root, fixture, blobs)
        files, directories = contents(root)
        result = subprocess.run(
            command,
            cwd=root,
            env={
                'HOME': str(root),
                'USERPROFILE': str(root),
                'PATH': str(root / 'no-external-tools'),
                'PYTHONDONTWRITEBYTECODE': '1',
                'PYTHONUTF8': '1',
            },
            input=json.dumps(fixture['request']) + '\n',
            encoding='utf-8',
            capture_output=True,
            timeout=15,
        )
        if result.returncode != fixture['exit']:
            raise AssertionError((result.returncode, fixture['exit'], result.stdout, result.stderr))
        actual = [json.loads(line) for line in result.stdout.splitlines()]
        expected = fixture['events']
        if any(event.get('path', '').startswith('${ROOT}/') for event in expected):
            expected = [
                dict(event, path=str(root / event['path'].removeprefix('${ROOT}/')))
                if event.get('path', '').startswith('${ROOT}/') else event
                for event in expected
            ]
        if actual != expected:
            raise AssertionError(f'Worker events differ\nexpected {expected!r}\nactual   {actual!r}')

        final_files, final_directories = contents(root)
        for name, identity in files.items():
            if final_files.pop(name, None) != identity:
                raise AssertionError(f'Worker modified fixture input {name}')
        if final_directories != directories:
            raise AssertionError((directories, final_directories))
        actual_outputs = {name: sha for name, (sha, _) in final_files.items()}
        if actual_outputs != fixture.get('outputs', {}):
            raise AssertionError(f'Worker output hashes differ: {actual_outputs!r}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--desktop', type=Path,
                        default=Path(os.environ.get('RNG_TEST_DESKTOP', DEFAULT_DESKTOP)))
    options = parser.parse_args()
    desktop = options.desktop.resolve()
    if not desktop.is_file():
        parser.error('Build the release desktop first or supply its path with --desktop.')

    cases = 0
    for path in sorted(BASELINE.glob('*.json')):
        baseline = json.loads(path.read_text(encoding='utf-8'))
        if baseline['schema'] != 'rng-desktop-worker-baseline-v1':
            raise ValueError(f'Unsupported fixture schema in {path.name}')
        for fixture in baseline['cases']:
            action = fixture['request']['action']
            for label, command in (
                ('Python', [sys.executable, TOOL / 'desktop_worker.py']),
                ('embedded Rust', [desktop, FLAGS[action]]),
            ):
                try:
                    run_case(command, fixture, baseline.get('blobs', {}))
                except (AssertionError, OSError, ValueError, subprocess.SubprocessError) as error:
                    raise SystemExit(f'{path.name} / {fixture["name"]} / {label}: {error}') from error
            cases += 1
    if not cases:
        raise SystemExit('No worker baseline cases were replayed.')
    print(f'{cases} versioned worker cases matched in Python and embedded Rust.')


if __name__ == '__main__':
    main()
