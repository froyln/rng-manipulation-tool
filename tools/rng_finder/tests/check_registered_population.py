"""Live registered capture, Python replay and atomic output checks on Linux."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch

import check_dynamic_plan as oracle
from combine import read_nbt, write_nbt

TOOL = Path(__file__).resolve().parents[1]
BIN = TOOL / 'batch/target/release'
HEADER = ('World seed: 7480190280633614536\nCombined schematic minimum corner: 2582, 33, 1100\n'
          'Combined dimensions: 1 x 1 x 1\n')
PLANS = {'Iron': HEADER + 'Player position: -1, 60, -1\nServer view distance: 0\n',
         'Gold': HEADER + 'portal blocks: y=80..95\nTick #1; list index 0; chunk (-1, -1) PORTAL\n'}


def compare(tool, mode, plan, schematic, request_dir, output):
    request = oracle.read_request(request_dir)
    producer = dict(request['producer'])
    producer['seed_blueprint_sources'] = {
        name: hashlib.sha256((tool / name).read_bytes()).hexdigest()
        for name in ('seed_cleanup.py', 'combined_litematic.py')}
    fingerprint = hashlib.sha256(json.dumps(producer, sort_keys=True).encode()).hexdigest()
    with tempfile.TemporaryDirectory() as scratch, patch.object(oracle, 'FINGERPRINT', fingerprint):
        guard = oracle.create_guard(scratch)
        root, nbt, digest = oracle.inspect_python(request_dir, guard, request, mode, plan, schematic)
        name = 'rng-combined.schematic' if root else 'rng-combined.litematic'
        assert sorted(p.name for p in output.iterdir()) == [name, 'rng-finder-plan.txt']
        artifact = (output / name).read_bytes()
        report = (output / 'rng-finder-plan.txt').read_text()
        assert oracle.normalized_plan_digest(report, artifact) == digest, 'Plan mismatch'
        assert read_nbt(artifact, root_name=root) == nbt, 'Decoded NBT mismatch'
        print(mode, 'plan, fingerprint and NBT matched', flush=True)


def exercise(tool, packages, scratch):
    evidence = scratch / 'evidence'
    evidence.mkdir()
    source = scratch / 'input.schematic'
    source.write_bytes(write_nbt({'Width': (2, 1), 'Height': (2, 1), 'Length': (2, 1),
                                  'Data': (7, bytes(1)), 'Blocks': (7, bytes([1])),
                                  'Entities': (9, (10, [])), 'TileEntities': (9, (10, []))}))
    plan = scratch / 'plan'
    for mode, text in PLANS.items():
        plan.write_text(text)
        output = scratch / mode
        command = [TOOL / 'with-generated-runtime.sh', packages, tool, 'population', mode,
                   plan, source, evidence, output]
        before = set(evidence.glob('P01-*'))
        subprocess.run(command, check=True, timeout=210)
        attempt, = set(evidence.glob('P01-*')) - before
        compare(tool, mode, text, source.read_bytes(), attempt / 'request', output)
        saved = {p: p.read_bytes() for p in output.iterdir()}
        collision = subprocess.run(command, capture_output=True, timeout=30)
        assert collision.returncode and {p: p.read_bytes() for p in output.iterdir()} == saved
        assert set(evidence.glob('P01-*')) == before | {attempt}
        validator = ['bwrap', '--ro-bind', '/', '/', '--dev', '/dev', '--proc', '/proc',
                     '--unshare-net', '--overlay-src', '/usr/lib', '--overlay-src', packages / 'usr/lib',
                     '--ro-overlay', '/usr/lib']
        for file in ('usr/bin/python3.14', 'etc/ca-certificates/extracted/java-cacerts.jks'):
            validator.extend(['--ro-bind', packages / file, '/' + file])
        validator.extend(['--setenv', 'PATH', '', '--', BIN / 'validate-populated', tool, output])
        subprocess.run(validator, check=True, timeout=30)
        blueprint, = output.glob('rng-combined.*')
        blueprint.write_bytes(saved[blueprint] + b'changed')
        assert subprocess.run(validator, capture_output=True, timeout=30).returncode
        blueprint.write_bytes(saved[blueprint])
        print(mode, 'collision and altered blueprint rejected', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tool', type=Path)
    parser.add_argument('packages', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        exercise(args.tool.resolve(strict=True), args.packages.resolve(strict=True), Path(directory))
