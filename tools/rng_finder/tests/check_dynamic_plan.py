"""Compare annotated Rust and Python plans from recorded dynamic captures."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch

from check_dynamic_replay import WORKER, create_guard, python_reference, read_request
from check_rust_populated_plan import build_schematic
from combine import read_nbt
import fresh_cleanup
import populated_cleanup


FINGERPRINT = 'fixture-dynamic-replay'


def iron_plan(columns, header):
    xs, _, zs = zip(*columns)

    def candidate_positions(chunks):
        # Both extreme chunk centers must be strictly within horizontal tick range.
        low = max(chunks) * 16 + 8 - 128
        high = min(chunks) * 16 + 8 + 128
        return range(2 * low + 1, 2 * high)

    for x in candidate_positions(xs):
        for z in candidate_positions(zs):
            plan = (header + 'Server view distance: 10\n'
                    f'Player position: {x / 2:.1f}, 64, {z / 2:.1f}\n')
            if fresh_cleanup.footprint('Iron', plan) == columns:
                return plan
    raise ValueError('No Iron player position reproduces the recorded footprint')


def build_plan(request):
    columns = request['columns']
    x, _, z = columns[0]
    header = (f'World seed: {request["seed"]}\n'
              f'Combined schematic minimum corner: {x * 16}, 0, {z * 16}\n')
    partial = [row for row in columns if row[1] != 256]
    if not partial:
        return 'Iron', iron_plan(columns, header)
    if len(partial) != 1 or partial[0][1] % 16:
        raise ValueError('Recorded columns do not form a Gold tick prefix')
    target = partial[0]
    height = target[1]
    ordered = [row for row in columns if row != target] + [target]
    rows = ''.join(f'Tick #{rank}; list index {rank - 1}; chunk ({x}, {z})'
                   + (' PORTAL\n' if rank == len(ordered) else '\n')
                   for rank, (x, _, z) in enumerate(ordered, 1))
    return 'Gold', header + f'portal blocks: y={height}..{height + 15}\n' + rows


def normalized_plan_digest(plan, artifact):
    _, tail = plan.split(populated_cleanup.MARKER, 1)
    metadata = json.loads(tail.split('\n\n', 1)[0])
    digest = hashlib.sha256(artifact).hexdigest()
    if metadata['artifact_sha256'] != digest or metadata['binding_fingerprint'] != FINGERPRINT:
        raise ValueError('Invalid artifact digest or fixture fingerprint')
    normalized = plan.replace(f'"artifact_sha256":"{digest}"', '"artifact_sha256":"verified"', 1)
    return hashlib.sha256(normalized.encode()).digest()


def inspect_python(directory, guard, request, mode, plan, schematic):
    reference = python_reference(directory, guard, request)
    with patch.object(populated_cleanup, 'fingerprint', return_value=FINGERPRINT), \
            patch.dict(os.environ, RNG_LITEMATIC_WORKER=''):
        artifact, report = populated_cleanup.annotate(mode, {'seed': request['seed']},
                                                       schematic, plan, reference=reference)
    root_name = 'Schematic' if artifact == schematic else ''
    return root_name, read_nbt(artifact, root_name=root_name), normalized_plan_digest(report, artifact)


def inspect_rust(directory, schematic, mode, plan, *, incomplete=False):
    request = dict(format='replay-plan', path=str(directory), schematic=str(schematic),
                   mode=mode, plan=plan)
    with tempfile.TemporaryFile(dir=schematic.parent) as stdout:
        result = subprocess.run([WORKER.resolve()], input=json.dumps(request).encode() + b'\n',
                                stdout=stdout, stderr=subprocess.PIPE, timeout=180,
                                cwd=schematic.parent)
        if incomplete:
            if (result.returncode != 1 or stdout.tell() != 0 or
                    b'Native generation reported incomplete coverage' not in result.stderr):
                raise RuntimeError('Expected a coverage rejection without an artifact')
            return
        if result.returncode != 0:
            raise RuntimeError('Rust replay rejected the plan')
        stdout.seek(0)
        response = json.load(stdout)
    if response['receipt_verified'] is not False:
        raise ValueError('Replay unexpectedly claimed receipt verification')
    return base64.b64decode(response['artifact'], validate=True), response['plan']


def compare(index, snapshot, guard, schematic, source):
    directory = snapshot.parent.parent
    request = read_request(directory)
    mode, plan = build_plan(request)
    root, expected_nbt, expected_plan = inspect_python(directory, guard, request, mode, plan, schematic)
    artifact, report = inspect_rust(directory, source, mode, plan)
    if normalized_plan_digest(report, artifact) != expected_plan:
        print(f'Capture {index} ({mode}) error: plan mismatch')
        return False
    if read_nbt(artifact, root_name=root) != expected_nbt:
        print(f'Capture {index} ({mode}) error: decoded NBT mismatch')
        return False
    print(f'Capture {index} ({mode}) matched')
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--limit', type=int)
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error('--limit must be positive')
    paths = sorted(args.root.resolve().rglob('native/snapshot.bin'))
    selected = paths[:args.limit]
    matched = rejected = 0
    with tempfile.TemporaryDirectory() as directory:
        guard = create_guard(directory)
        source = guard.parent / 'build.schematic'
        schematic = build_schematic()
        source.write_bytes(schematic)
        for index, path in enumerate(selected, 1):
            try:
                if (path.parent / 'coverage-failure.txt').is_file():
                    attempt = path.parent.parent
                    mode, plan = build_plan(read_request(attempt))
                    inspect_rust(attempt, source, mode, plan, incomplete=True)
                    print(f'Capture {index} rejected (incomplete coverage)')
                    rejected += 1
                else:
                    matched += compare(index, path, guard, schematic, source)
            except Exception as error:
                # Never print paths or captured values from exception messages.
                print(f'Capture {index} error: {type(error).__name__}')
    errors = len(selected) - matched - rejected
    print(f'{matched} matched, {rejected} incomplete rejected, {errors} errors')
    return int(not selected or bool(errors))


if __name__ == '__main__':
    raise SystemExit(main())
