"""Compare registered Rust generation against independent standalone MCP runs."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import time
import sys
import tempfile
from unittest.mock import patch

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
import fresh_cleanup
import terrain_scan
from combine import write_nbt

WORKER = TOOL / 'batch/target/release/registered-generated'
SEED = '7480190280633614536'
PLAN = (f'World seed: {SEED}\nCombined schematic minimum corner: 2582, 33, 1100\n'
        'Combined dimensions: 1 x 1 x 1\nPlayer position: -1, 60, -1\nServer view distance: 0\n'
        'Tick #1; list index 0; chunk (-1, -1)\nTick #2; list index 1; chunk (0, -1) PORTAL\n'
        'portal blocks: y=52..55\n')


def schematic():
    return write_nbt({'Width': (2, 1), 'Height': (2, 1), 'Length': (2, 1),
                     'Data': (7, bytes(1)), 'Blocks': (7, bytes([1])),
                     'Entities': (9, (10, [])), 'TileEntities': (9, (10, []))})


def compare_slime(tool, legacy, scratch):
    source = scratch / 'input.schematic'
    source.write_bytes(schematic())
    plan = scratch / 'plan'
    command = [TOOL / 'with-generated-runtime.sh', legacy, tool, 'slime', '0', plan, source]
    with patch.dict(os.environ, RNG_TERRAIN_WORKER=''), terrain_scan.session():
        for x, expected in [(2582, True), (4096, False)]:
            text = (f'Combined schematic minimum corner: {x}, 180, 1100\nWorld seed: {SEED}\n'
                    f'Target: slime\nModeled spawn-attempt positions:\n1. {x}, 180, 1100\n\n')
            plan.write_text(text)
            accepted, report = terrain_scan.scan(source.read_bytes(), text, 0)
            assert accepted is expected and 'Slime biome check' in report, report
            result = subprocess.run(command, capture_output=True, text=True, timeout=60)
            assert result.returncode == 0, result.stderr
            assert json.loads(result.stdout) == dict(accepted=accepted, report=report)
            print('Slime biome', x, 'matched', accepted, flush=True)
    plan.write_text(text.split('Modeled spawn-attempt')[0])
    missing = subprocess.run(command, capture_output=True, text=True, timeout=30)
    assert missing.returncode and 'explicit nonempty' in missing.stderr, missing


def compare(tool, package_root, scratch):
    command = ['bwrap', '--ro-bind', '/', '/', '--dev', '/dev', '--proc', '/proc', '--unshare-net']
    if package_root:
        command.extend(['--overlay-src', '/usr/lib', '--overlay-src', package_root / 'usr/lib',
                        '--ro-overlay', '/usr/lib'])
        for path in ('usr/bin/python3.14', 'etc/ca-certificates/extracted/java-cacerts.jks'):
            command.extend(['--ro-bind', package_root / path, '/' + path])
    command.extend(['--tmpfs', '/tmp', '--bind', scratch, '/mnt', '--setenv', 'PATH', '',
                    '--', WORKER, tool, '/mnt'])
    plan = scratch / 'plan'
    source = scratch / 'test.schematic'
    raw = schematic()
    source.write_bytes(raw)
    plan.write_text(PLAN)

    def query(action, value):
        result = subprocess.run([*command, action, value, '/mnt/plan', '/mnt/test.schematic'],
                                capture_output=True, text=True, timeout=90)
        assert result.returncode == 0, result.stderr[-500:]
        assert set(scratch.iterdir()) == {plan, source}
        return json.loads(result.stdout)

    # Follow only children of this test's sandbox. Signal the Rust process
    # while its JVM is alive, then require both to exit before the rerun.
    def children(pid):
        try:
            return [int(n) for n in Path(f'/proc/{pid}/task/{pid}/children').read_text().split()]
        except FileNotFoundError:
            return []

    with subprocess.Popen([*command, 'inventory', 'Iron', '/mnt/plan', '/mnt/test.schematic'],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        deadline = time.monotonic() + 45
        worker = java = None
        while time.monotonic() < deadline and proc.poll() is None:
            for pid in [proc.pid, *children(proc.pid)]:
                try:
                    if Path(f'/proc/{pid}/exe').resolve(strict=True) == WORKER.resolve():
                        worker = pid
                        java = next(iter(children(pid)), None)
                except FileNotFoundError:
                    pass
            if java:
                os.kill(worker, signal.SIGTERM)
                break
            time.sleep(.01)
        stdout, stderr = proc.communicate(timeout=35)
        assert java and proc.returncode and not stdout, stderr[-500:]
        assert not Path(f'/proc/{java}').exists()
        assert set(scratch.iterdir()) == {plan, source}
        print('Cancellation reaped Java and removed scratch files', flush=True)

    profile = json.loads((tool / 'generated-runtime-current-profile.json').read_bytes())
    with patch.dict(os.environ, RNG_TERRAIN_WORKER=''), terrain_scan.session():
        for limit in (0, 1):
            accepted, report = terrain_scan.scan(raw, PLAN, limit)
            actual = query('clearance', str(limit))
            assert actual == dict(accepted=accepted, report=report), actual
            print('Clearance matched at limit', limit, flush=True)
        for mode in ('Iron', 'Gold'):
            actual = query('inventory', mode)
            chunks = fresh_cleanup.footprint(mode, PLAN)
            assert actual['columns'] == len(chunks)
            _, expected = fresh_cleanup.annotate(mode, {'seed': SEED}, raw, PLAN)
            digest, name = fresh_cleanup.runtime_identity()
            expected = expected.removesuffix(PLAN).replace(digest, profile['runtime_sha256']).replace(name, profile['id'])
            assert actual['report'] == expected, mode
            print(mode, 'inventory matched', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tool', type=Path)
    roots = parser.add_mutually_exclusive_group()
    roots.add_argument('--legacy-root', type=Path, help='Check Slime with the trusted legacy package root')
    roots.add_argument('--package-root', type=Path, help='Trusted system package overlay for the pinned host')
    args = parser.parse_args()
    tool = args.tool.resolve(strict=True)
    if TOOL.is_relative_to(tool.parents[1]):
        parser.error('Run from a separate standalone checkout')
    with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
        if args.legacy_root:
            compare_slime(tool, args.legacy_root.resolve(strict=True), Path(tmp))
        else:
            compare(tool, args.package_root, Path(tmp))
