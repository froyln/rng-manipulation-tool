"""Exercise registered desktop preflight, preparation and export in a read-only Linux sandbox."""
import argparse
import hashlib
import json
import os
import re
import signal
import time
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
import candidate_batch
import populated_cleanup
import populated_dynamic
import populated_farm


def fingerprint(tool, mode, values):
    with patch.object(populated_cleanup, '__file__', str(tool / 'populated_cleanup.py')), \
            patch.object(populated_cleanup, 'REGISTRATION', tool / 'populated-reference-binding.json'), \
            patch.object(populated_dynamic, 'TOOL', tool), \
            patch.object(populated_dynamic, 'BINDING', tool / populated_dynamic.BINDING.name), \
            patch.object(populated_farm, 'BINDING', tool / populated_farm.BINDING.name), \
            patch.object(populated_farm, 'CONTEXT_BINDING', tool / populated_farm.CONTEXT_BINDING.name):
        return candidate_batch.fingerprint(mode, values)


def sandbox(packages, scratch, mount):
    (scratch / 'evidence').mkdir()
    base = ['bwrap', '--die-with-parent', '--unshare-net', '--ro-bind', '/', '/', '--dev', '/dev',
            '--proc', '/proc', '--overlay-src', '/usr/lib', '--overlay-src', packages / 'usr/lib',
            '--ro-overlay', '/usr/lib']
    for file in ('usr/bin/python3.14', 'etc/ca-certificates/extracted/java-cacerts.jks'):
        base.extend(['--ro-bind', packages / file, '/' + file])
    base.extend(['--tmpfs', '/tmp', '--bind', scratch, mount, '--setenv', 'PATH', '',
                 '--chdir', '/tmp', '--', TOOL / 'desktop/target/release/rng-finder-desktop'])
    return base


def exercise_mob(tool, packages):
    import check_rust_batch as parity

    case = parity.RustBatchTests('test_mob_batch_and_exact_preparation')
    case.setUp()
    try:
        root = case.root.resolve()
        base = sandbox(packages, root, root)
        command = base + ['--registered-terrain-worker', tool, root / 'evidence']
        # Registered workers require the desktop session parent to exist.
        (root / 'rust/reprepared').mkdir(parents=True)
        with patch.object(parity, 'RUST', command):
            case.test_mob_batch_and_exact_preparation()
        print('Mob batch events, selection, exact preparation and decoded NBT matched', flush=True)
    finally:
        case.doCleanups()


def exercise_preflight(tool, packages, legacy, scratch):
    base = sandbox(packages, scratch, '/mnt')
    index = base.index('--chdir')
    expected_modes = {'Conventional', 'Generated cleanup', 'Generated slime',
                      'Native palette', 'Dynamic population'}
    for missing_legacy in (False, True):
        runtime = '/mnt/missing-legacy' if missing_legacy else '/mnt/legacy'
        mount = [] if missing_legacy else ['--ro-bind', legacy, runtime]
        options = mount + ['--setenv', 'RNG_LEGACY_SLIME_ROOT', runtime]
        command = base[:index] + options + base[index:]
        result = subprocess.run(command + ['--preflight-registered-terrain', tool, '/mnt/evidence'],
                                check=False, capture_output=True, text=True, timeout=180)
        report = json.loads(result.stdout)
        assert set(report) == expected_modes, report
        assert result.returncode == int(missing_legacy), (report, result.stderr)
        for mode, status in report.items():
            expected = 'unavailable:' if missing_legacy and mode == 'Generated slime' else 'ready'
            assert status.startswith(expected), report
        assert not list((scratch / 'evidence').iterdir()), 'Preflight wrote to the evidence directory'
    print('Registered terrain preflight passed with all runtimes and isolated a missing Slime runtime', flush=True)


def cancel_slime(command, request):
    def descendants(pid):
        try:
            children = Path(f'/proc/{pid}/task/{pid}/children').read_text().split()
        except FileNotFoundError:
            return
        for child in map(int, children):
            yield child
            yield from descendants(child)

    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, text=True) as proc:
        proc.stdin.write(json.dumps(request) + '\n')
        proc.stdin.flush()
        deadline = time.monotonic() + 45
        worker = java = None
        while time.monotonic() < deadline and proc.poll() is None:
            for pid in [proc.pid, *descendants(proc.pid)]:
                try:
                    name = Path(f'/proc/{pid}/exe').resolve(strict=True).name
                except FileNotFoundError:
                    continue
                if name == 'rng-finder-desktop':
                    worker = pid
                if name == 'java':
                    java = pid
            if worker and java:
                os.kill(worker, signal.SIGTERM)
                break
            time.sleep(.02)
        stdout, stderr = proc.communicate(timeout=35)
        assert java and worker and proc.returncode == 0, stderr[-500:]
        assert json.loads(stdout) == dict(kind='cancelled', batch=request['batch'])
        for _ in range(100):
            if not Path(f'/proc/{java}').exists():
                break
            time.sleep(.02)
        assert not Path(f'/proc/{java}').exists(), 'Slime JVM survived cancellation'


def partial_slime(tool, base, scratch):
    """Exercise a successful isolated scan, preview and export without the 880x560 controller."""
    import backend
    import terrain_scan
    from combine import read_nbt, write_nbt
    from combined_litematic import mark_mob_clearance

    component = scratch / 'component'
    component.mkdir()
    plan = ('Partial Slime fixture (no controller)\nWorld seed: 12345\nTarget: slime\n'
            'Combined schematic minimum corner: -5049, 14, -1610\nCombined dimensions: 1 x 1 x 1\n'
            'Modeled spawn-attempt positions:\n1. -5049, 15, -1610\n\n')
    raw = write_nbt(dict(Width=(2, 1), Height=(2, 1), Length=(2, 1), Data=(7, bytes(1)),
                         Blocks=(7, bytes([1])), Entities=(9, (10, [])), TileEntities=(9, (10, []))))
    (component / 'rng-combined-plan.txt').write_text(plan)
    (component / 'rng-combined.schematic').write_bytes(raw)
    build = subprocess.run(['cargo', 'test', '--manifest-path', TOOL / 'batch/Cargo.toml',
                            '--locked', '--release', '--lib', '--no-run', '--message-format=json'],
                           check=True, capture_output=True, text=True)
    binary, = [row['executable'] for row in map(json.loads, build.stdout.splitlines())
               if row.get('executable') and row['target']['name'] == 'rng_batch']
    test = base[:-2] + ['--setenv', 'RNG_TEST_REGISTERED_TOOL', tool, '--', binary, '--ignored',
                        '--exact', 'prepare::tests::partial_slime_component']
    subprocess.run(test, check=True, timeout=180)
    event = json.loads((scratch / 'event.json').read_text())
    raw, plan = backend.prepared_files(component)
    with patch.dict(os.environ, RNG_TERRAIN_WORKER='', RNG_LITEMATIC_WORKER=''):
        accepted, report = terrain_scan.scan(raw, plan, 1000, generated_only=True)
        assert accepted and 'Slime biome check: every target' in report
        header = ('Mob candidate ID: partial\nSearch settings fingerprint: partial-fixture\n'
                  'Maximum terrain clearance: 1000 blocks\nTotal farm production/hour not estimated. '
                  'Conditional first-chunk output, when available, is listed in the plan. '
                  'Base-generation terrain acceptance excludes population and live-world history.\n')
        expected, text = mark_mob_clearance(terrain_scan.mark_structures(raw, report),
                                             header + report + '\n\n' + plan)
    assert 'Terrain clearance blocks: 28' in report.splitlines()
    assert event['plan'] == text
    destination = scratch / 'export'
    destination.mkdir()
    request = dict(action='export', source='/mnt/partial', destination='/mnt/export',
                   expected_sha256=event['expected_sha256'])
    result = subprocess.run(base + ['--registered-terrain-export', tool],
                            input=json.dumps(request) + '\n', text=True, capture_output=True, timeout=60)
    assert result.returncode == 0 and json.loads(result.stdout)['kind'] == 'exported', result.stdout[:400]
    assert {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in destination.iterdir()} == event['expected_sha256']
    assert (destination / 'rng-finder-plan.txt').read_text() == text
    actual = (destination / 'rng-combined.litematic').read_bytes()
    assert read_nbt(actual, root_name='') == read_nbt(expected, root_name='')
    print('Partial Slime scan, overlay NBT, plan and exported hashes matched', flush=True)


def exercise_slime(tool, packages, legacy, scratch):
    import mob_batch
    import backend
    import terrain_scan

    base = sandbox(packages, scratch, '/mnt')
    index = base.index('--chdir')
    base[index:index] = ['--ro-bind', legacy, '/mnt/legacy', '--setenv', 'RNG_LEGACY_SLIME_ROOT', '/mnt/legacy']
    partial_slime(tool, base, scratch)
    worker = base + ['--registered-terrain-worker', tool, '/mnt/evidence']
    values = dict(seed='12345', mob='slime', x='0', z='0', radius='16', bound='16', view='3',
                  players_min='1', players_max='1', max_clearance='1000000')
    request = dict(action='mob_prepare', mode='Mob', values=values, id='9:4:64', batch='slime',
                   fingerprint=mob_batch.fingerprint(values), output='/mnt/selected')
    cancel_slime(worker, request)
    assert not (scratch / 'selected').exists()
    result = subprocess.run(worker, input=json.dumps(request) + '\n', capture_output=True,
                            text=True, timeout=180)
    # The structure-sign oracle scans across newlines. Exclude the many
    # clearance rows from that one regex only. Keep all rows for the overlay.
    def signs(raw, report):
        markers = re.findall(r'^  clear block ID \d+ at \((-?\d+), (-?\d+), (-?\d+)\)$', report, re.M)
        assert len(markers) == 38_798
        assert len({(int(x) // 64, int(z) // 64) for x, _, z in markers}) == 93
        return terrain_scan.mark_structures(raw, '\n'.join(
            line for line in report.splitlines() if not line.startswith('  clear block ID ')))

    with patch.object(backend, 'mark_structures', signs):
        try:
            mob_batch.prepare(values, request['id'])
        except ValueError as exc:
            expected = str(exc)
        else:
            raise AssertionError('Expected the underground fixture to exceed the render budget')
    assert 'client render budget' in expected, expected
    assert result.returncode == 1, result.stderr[-400:]
    event = json.loads(result.stdout)
    assert event['kind'] == 'error' and event['message'] == expected, event.get('message')
    assert not (scratch / 'selected').exists()
    print('Slime legacy scan and current palette matched the reference render-budget rejection', flush=True)


def exercise(tool, packages, scratch):
    base = sandbox(packages, scratch, '/mnt')
    prepare = base + ['--registered-terrain-worker', tool, '/mnt/evidence']
    export = base + ['--registered-terrain-export', tool]

    def run(command, request, kind):
        result = subprocess.run(command, input=json.dumps(request) + '\n', capture_output=True,
                                text=True, timeout=300)
        assert result.stdout, (result.returncode, result.stderr[-500:])
        event = json.loads(result.stdout)
        assert event['kind'] == kind and result.returncode == int(kind == 'error'), result.stdout[:500]
        return event

    for mode, x, z in [('Iron', -18, 40), ('Gold', 6, 7)]:
        values = dict(seed='12345', x=str(x * 1280), z=str(z * 1280), radius='0', view='10',
                      world='', max_clearance='0')
        if mode == 'Gold':
            values.update(difficulty='3', successes='1/3', advances='0', exact=False)
        request = dict(action='mob_prepare', batch='inventory', mode=mode, values=values,
                       id=f'{x}:{z}:96', output='/mnt/' + mode,
                       fingerprint=fingerprint(tool, mode, values))
        stale = run(prepare, dict(request, fingerprint='0' * 64), 'error')
        assert 'no longer match' in stale['message']
        # Trigger cleanup validation after batchstarted, before any expensive scans.
        invalid = dict(values, mods='modded')
        batch = dict(request, action='mob_batch', values=invalid)
        result = subprocess.run(prepare, input=json.dumps(batch) + '\n', capture_output=True,
                                text=True, timeout=30)
        start, error = map(json.loads, result.stdout.splitlines())
        assert start['kind'] == 'batchstarted'
        assert start['fingerprint'] == fingerprint(tool, mode, invalid)
        assert error['kind'] == 'error' and error['field'] == 'seed'
        source = scratch / mode
        assert not source.exists()
        event = run(prepare, request, 'mobartifact')
        plan = (source / 'rng-finder-plan.txt').read_text()
        assert plan == event['plan'] and 'Generated cleanup: INCOMPLETE' in plan
        metadata = json.loads(plan.split('Finite populated inventory JSON:\n')[1].splitlines()[0])
        assert metadata['cleanup_ready'] is False and metadata['rng_sync_proven'] is False
        dest = scratch / (mode + '-export')
        dest.mkdir()
        hashes = event['expected_sha256']
        def snapshot(directory):
            return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in directory.iterdir()}
        assert snapshot(source) == hashes
        copy = dict(action='export', source=request['output'], destination='/mnt/' + dest.name,
                    expected_sha256=hashes, require_populated=True)
        run(export, dict(copy, expected_sha256=dict.fromkeys(hashes, '0' * 64)), 'error')
        assert not list(dest.iterdir())
        run(export, copy, 'exported')
        run(export, copy, 'error')
        assert snapshot(dest) == hashes
        print(mode, 'selection, inventory, export and rejection checks passed', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tool', type=Path)
    parser.add_argument('packages', type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument('--preflight-root', type=Path, metavar='LEGACY_ROOT',
                       help='Check registered terrain readiness with and without the legacy Slime runtime')
    modes.add_argument('--slime-root', type=Path, help='Compare Slime excavation with isolated legacy generation')
    modes.add_argument('--mob', action='store_true', help='Compare the registered Mob batch with standalone MCP')
    args = parser.parse_args()
    if args.mob:
        exercise_mob(args.tool.resolve(), args.packages.resolve())
        sys.exit(0)
    with tempfile.TemporaryDirectory() as tmp:
        if args.preflight_root:
            exercise_preflight(args.tool.resolve(), args.packages.resolve(), args.preflight_root.resolve(), Path(tmp))
        elif args.slime_root:
            exercise_slime(args.tool.resolve(), args.packages.resolve(), args.slime_root.resolve(), Path(tmp))
        else:
            exercise(args.tool.resolve(), args.packages.resolve(), Path(tmp))
