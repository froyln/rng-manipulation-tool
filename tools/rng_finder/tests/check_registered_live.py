"""Opt-in Linux smoke test. Never install files or execute the inspected checkout."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from measure_workers import measure_isolated
from test_quad_schedule import TOOL, values

ACTIONS = ('arithmetic', 'quad_schedule', 'quad_scene', 'quad_perimeter',
           'quad_perimeter_search', 'advanced_witch')


def requests(tool, pin, scratch):
    research = tool.parents[1] / 'research/multiple-witch'
    request = research / 'arithmetic-desktop-local/request.json'
    binding = json.loads(request.read_bytes()).get('profile', {}) if request.is_file() else {}
    if binding.get('manifest') != str(request.with_name('profile.json')) or binding.get('sha256') != pin:
        request = research / 'arithmetic-ui-v2/example-request-v2.json'
    yield dict(request_path=str(request))
    yield dict(values=dict(values(), quad_search='Region radius', quad_center='-1,-1281',
                           quad_radius='1', quad_high='2'))
    examples = TOOL / 'examples'
    perimeter = examples / 'example-request.json'
    yield dict(scene=json.loads(perimeter.read_bytes())['scene'])
    yield dict(request_path=str(perimeter))
    search = json.loads((examples / 'example-positive-search.json').read_bytes())
    search['perimeter']['scene']['entity_policy']['strict_math'] = 'pinned_jdk8'
    path = scratch / 'search.json'
    path.write_text(json.dumps(search))
    yield dict(request_path=str(path))
    advanced = json.loads((examples / 'advanced-witch.json').read_bytes())
    advanced['search']['advance_end'] = advanced['search']['advance_start']
    advanced['global_states'] = advanced['global_states'][:1]
    path = scratch / 'advanced.json'
    path.write_text(json.dumps(advanced))
    yield dict(request_path=str(path), values=None)


def check(args, scratch):
    env = dict(os.environ, PATH='', TMPDIR=str(scratch))
    preflight = subprocess.run([args.desktop, '--preflight-registered-witch', args.tool, *args.pins],
                               cwd=scratch, env=env, capture_output=True, timeout=120)
    statuses = json.loads(preflight.stdout)
    if set(statuses) != {*ACTIONS, 'strict_math'}:
        raise RuntimeError('Unexpected preflight results')
    failures = []
    for key, status in statuses.items():
        if not status.startswith('ready '):
            failures.append(key)
            print(key, status)

    manifest, schedule, perimeter, advanced = args.pins
    pins = (manifest, schedule, perimeter, perimeter, perimeter, advanced)
    cases = requests(args.tool, manifest, scratch)
    for action, pin, payload in zip(ACTIONS, pins, cases, strict=True):
        if action in failures:
            continue
        command = [args.desktop, '--registered-witch-worker', action, args.tool, pin]
        if action == 'advanced_witch':
            command.append(perimeter)

        def run(message, kind, *, measure=False):
            timing = None
            if measure:
                process, seconds, rss = measure_isolated(command, message, scratch, env=env, timeout=180)
                timing = seconds, rss
            else:
                process = subprocess.run(command, input=json.dumps(message) + '\n', text=True,
                                         capture_output=True, env=env, cwd=scratch, timeout=180)
            events = process.stdout.splitlines()
            if (process.returncode != int(kind == 'error') or not events
                    or json.loads(events[-1])['kind'] != kind):
                raise RuntimeError(f'{action} failed during {message["action"]}')
            return timing

        stem = {'arithmetic': 'arithmetic-result', 'quad_schedule': 'quad-schedule'}.get(action, 'pass-result')

        def compute_and_export(output, dest, sample):
            dest.mkdir()
            compute = run(dict(payload, action=action, output=str(output)), 'result', measure=args.metrics)
            export = run(dict(action='export', source=str(output), destination=str(dest)),
                         'exported', measure=args.metrics)
            if {p.name for p in dest.iterdir()} != {stem + '.json', stem + '.txt'}:
                raise RuntimeError(f'{action} {sample} export file list changed')
            saved = {p.name: p.read_bytes() for p in dest.iterdir()}
            if any(data != (output / name).read_bytes() for name, data in saved.items()):
                raise RuntimeError(f'{action} {sample} export bytes changed')
            if args.metrics:
                for operation, (seconds, rss) in (('compute', compute), ('export', export)):
                    print(f'{action} Rust {sample} {operation} elapsed_ms={seconds * 1000:.2f} '
                          f'peak_rss_kib={rss}', flush=True)
            return saved

        output = scratch / action
        dest = scratch / (action + '-export')
        saved = compute_and_export(output, dest, 'first')
        if args.metrics:
            compute_and_export(scratch / (action + '-repeat'), scratch / (action + '-repeat-export'), 'repeat')
        run(dict(action='export', source=str(output), destination=str(dest)), 'error')
        if saved != {p.name: p.read_bytes() for p in dest.iterdir()}:
            raise RuntimeError(f'{action} collision changed exported bytes')

        rejected = scratch / (action + '-rejected')
        rejected.mkdir()
        retry = dict(action='export', source=str(output), destination=str(rejected))
        snapshots = list(output.glob('*-snapshot.json'))
        if not snapshots:
            raise RuntimeError(f'{action} produced no snapshot')
        for path in [output / name for name in saved] + snapshots:
            if path.is_symlink() or not path.is_file():
                raise RuntimeError(f'{action} unexpected staged file type')
            original = path.read_bytes()
            try:
                if path in snapshots:
                    path.unlink()
                else:
                    path.write_bytes(original + b'\n')
                run(retry, 'error')
                if any(rejected.iterdir()):
                    raise RuntimeError(f'{action} published files after {path.name} changed')
            finally:
                path.write_bytes(original)
        run(retry, 'exported')
        if saved != {p.name: p.read_bytes() for p in rejected.iterdir()}:
            raise RuntimeError(f'{action} retry changed exported bytes')
        print(action, 'calculation, export, collision, file and snapshot checks passed', flush=True)
    if failures or preflight.returncode:
        raise SystemExit('Registered preflight incomplete')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tool', type=Path)
    parser.add_argument('pins', nargs=4)
    parser.add_argument('--desktop', type=Path, default=TOOL / 'desktop/target/debug/rng-finder-desktop')
    parser.add_argument('--metrics', action='store_true',
                        help='measure first and repeat compute and export in fresh Linux worker processes')
    args = parser.parse_args()
    args.tool = args.tool.resolve(strict=True)
    args.desktop = args.desktop.resolve(strict=True)
    root = args.tool.parents[1]
    if args.desktop.is_relative_to(root) or Path('/tmp').resolve().is_relative_to(root):
        parser.error('Run the standalone desktop outside the inspected checkout')
    with tempfile.TemporaryDirectory(dir='/tmp') as temporary:
        check(args, Path(temporary))
