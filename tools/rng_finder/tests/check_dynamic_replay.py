"""Compare Rust and Python inventories from recorded native population captures."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time
from unittest.mock import patch

from check_rust_snapshot import WORKER
import native_memory
import populated_cleanup
import populated_dynamic


def report_digest(report):
    digest = hashlib.sha256()
    encoder = json.JSONEncoder(sort_keys=True, separators=(',', ':'))
    for fragment in encoder.iterencode(report):
        digest.update(fragment.encode('ascii'))
    return digest.digest()


def read_request(directory):
    recorded = json.loads(populated_dynamic.read_output(directory / 'request.json', 65536))
    seed, columns, profile = int(recorded['seed']), recorded['columns'], recorded['producer']
    request = populated_cleanup.request(seed, columns, profile)
    if recorded != json.loads(json.dumps(request)):
        raise ValueError('Recorded request does not match the reconstructed request')
    return request


def create_guard(directory):
    guard = Path(directory) / 'replay_guard.py'
    guard.write_text('def tree_rss(*args):\n    return 0\n\n'
                     'def bounded(*args, **kwargs):\n    pass\n')
    return guard


def python_reference(directory, guard, request):
    read_output = populated_dynamic.read_output
    seed, columns, profile = int(request['seed']), request['columns'], request['producer']
    package = {'native_package': {'resource': {'trace_bytes': 1024, 'rss': 1024,
                                               'stdout_bytes': 1024},
                                  'process_guard_sha256': 'replay'}}

    def replay_output(path, cap):
        return read_output(directory / 'native' / path.name, cap)

    def memory(_):
        return {'admitted': True, 'sample_boot_seconds': time.clock_gettime(time.CLOCK_BOOTTIME)}

    # The guard is created by this test. The recorded request and files are only data.
    deadline = populated_dynamic.Deadline(seconds=600)
    with patch.multiple(populated_dynamic, load_package=lambda: package, identity=lambda: profile,
                        verify=lambda _: None, checked=lambda *_: guard,
                        write_evidence=lambda *_: None, read_output=replay_output), \
            patch.object(populated_cleanup, 'native_command', return_value=[]), \
            patch.object(native_memory, 'probe', side_effect=memory):
        capture, _ = populated_dynamic.execute(request, profile, lambda: False, deadline,
                                               guard.parent, guard.parent / 'guard.jsonl')

    # Reuse the production binding constructor without entering its launch/cache path.
    with patch.object(populated_cleanup, 'prepare', return_value=(capture, False)):
        return populated_dynamic.inventory(seed, columns, profile, cancelled=lambda: False,
                                           progress=lambda _: None, deadline=deadline)


def inspect_python(directory, guard):
    request = read_request(directory)
    reference = python_reference(directory, guard, request)
    inventory = populated_cleanup.inventory(int(request['seed']), request['columns'], reference=reference)
    return report_digest(dict(receipt_verified=False, inventory=inventory))


def inspect_rust(directory, scratch):
    request = dict(format='replay-dynamic', path=str(directory))
    with tempfile.TemporaryFile(dir=scratch) as stdout:
        result = subprocess.run([WORKER.resolve()], input=json.dumps(request).encode() + b'\n',
                                stdout=stdout, stderr=subprocess.DEVNULL, timeout=180,
                                cwd=scratch, env={'PATH': ''})
        stdout.seek(0)
        if result.returncode > 0 and not stdout.read(1):
            return None
        if result.returncode != 0:
            raise RuntimeError('Replay process failed without a clean rejection')
        return report_digest(json.load(stdout))


def snapshot_version(path):
    with path.open('rb') as stream:
        header = stream.read(4)
    return {b'P0S\x01': 'v1', b'P0S\x02': 'v2'}.get(header, 'unknown version')


def compare(index, snapshot, guard):
    directory = snapshot.parent.parent
    incomplete = (snapshot.parent / 'coverage-failure.txt').is_file()
    label = f'Capture {index} ({snapshot_version(snapshot)})'
    try:
        expected = inspect_python(directory, guard)
    except (OSError, ValueError, KeyError, TypeError) as error:
        expected = None
        python_error = type(error).__name__
    else:
        python_error = None
    actual = inspect_rust(directory, guard.parent)
    if incomplete and expected is None and actual is None:
        print(f'{label} rejected by both decoders (incomplete coverage)')
        return 'incomplete'
    if not incomplete and expected is not None and expected == actual:
        print(f'{label} matched')
        return 'matched'
    if incomplete:
        print(f'{label} error: expected both decoders to reject incomplete coverage')
    elif expected is None or actual is None:
        print(f'{label} error: Python {python_error or "accepted"}, '
              f'Rust {"rejected" if actual is None else "accepted"}')
    else:
        print(f'{label} error: inventory mismatch')
    return 'error'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--limit', type=int)
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error('--limit must be positive')
    paths = sorted(args.root.resolve().rglob('native/snapshot.bin'))[:args.limit]
    counts = dict(matched=0, incomplete=0, error=0)
    with tempfile.TemporaryDirectory() as directory:
        guard = create_guard(directory)
        for index, path in enumerate(paths, 1):
            try:
                outcome = compare(index, path, guard)
            except Exception as error:
                # Decoder errors may include paths or capture contents. Keep summaries private.
                print(f'Capture {index} error: {type(error).__name__}')
                outcome = 'error'
            counts[outcome] += 1
    print(f'{counts["matched"]} matched, {counts["incomplete"]} incomplete, {counts["error"]} errors')
    return int(not paths or bool(counts['error']))


if __name__ == '__main__':
    raise SystemExit(main())
