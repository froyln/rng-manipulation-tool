#!/usr/bin/env python3
"""One JSON request on stdin; JSON-line progress/result events on stdout.

Local trusted desktop protocol. Calculations remain in backend.py; no Tk imports.
"""
import contextlib
import hashlib
import json
import re
import threading
import signal
import sys
from pathlib import Path

import backend


PROTOCOL = sys.stdout


class InputError(ValueError):
    def __init__(self, field, message):
        super().__init__(message)
        self.field = field


class Cancelled(BaseException):
    pass


def emit(kind, **fields):
    print(json.dumps(dict(kind=kind, **fields)), file=PROTOCOL, flush=True)


def validate(mode, values):
    if mode not in ('Mob', 'Fortune', 'Iron', 'Gold'):
        raise ValueError('Choose Mob, Fortune, Iron or Gold.')
    values = dict(values)
    seed = values.get('seed', '').strip()
    if not seed or '\n' in seed or '\r' in seed:
        raise InputError('seed', 'Enter a world creation seed on one line.')
    values['seed'] = seed
    limits = {'x': (-29_000_000, 29_000_000), 'z': (-29_000_000, 29_000_000),
              'radius': (0, 128), 'view': (3, 32), 'skip': (0, 1_000_000)}
    values.setdefault('max_clearance', '1000')
    limits['max_clearance'] = (0, 1_000_000)
    if mode == 'Mob':
        limits.update(bound=(16, 256), players_min=(1, 100), players_max=(1, 100), max_clearance=(0, 1_000_000))
        if values.get('mob') not in ('witch', 'creeper', 'skeleton', 'zombie', 'spider', 'enderman', 'slime'):
            raise InputError('mob', 'Choose a supported mob.')
    if mode == 'Fortune':
        limits.update(level=(0, 3), target=(1, 32), advances=(0, 1000))
        if values.get('ore') not in ('diamond', 'coal', 'emerald', 'quartz', 'lapis', 'redstone'):
            raise InputError('ore', 'Choose a supported ore.')
    if mode == 'Gold':
        limits.update(difficulty=(1, 3), advances=(0, 1000))
        if values.get('successes') not in ('1/3', '2/3', '3/3'):
            raise InputError('successes', 'Choose 1/3, 2/3 or 3/3 passing checks.')
        if not isinstance(values.get('exact', False), bool):
            raise ValueError('Trace mode must be true or false.')
        if not values.get('exact', False):
            values['advances'] = '0'
    for key, (low, high) in limits.items():
        try:
            number = int(values.get(key, '0' if key == 'skip' else ''))
        except (ValueError, TypeError):
            raise InputError(key, f'{key}: enter a whole number.') from None
        if not low <= number <= high:
            raise InputError(key, f'{key} must be {low}–{high}.')
        values[key] = str(number)
    if mode == 'Mob' and (int(values['bound']) % 16 or int(values['players_min']) > int(values['players_max'])):
        raise InputError('bound' if int(values['bound']) % 16 else 'players_min', 'Y bound must be a multiple of 16; minimum players must not exceed maximum.')
    if values.get("exclude_region"):
        values["exclude_region"] = tuple(values["exclude_region"])
    return values


def summary(plan):
    """Adapt the existing machine-generated plan at the legacy backend boundary.

    UI receives named coordinate fields, never parses displayed labels itself.
    Raw plan remains authoritative; omit unrecognized fields instead of guessing.
    """
    coordinates = []
    patterns = [
        ('Placement minimum', r'^(?:Litematic placement origin|Combined schematic minimum corner):\s*([^\n]+)'),
        ('Player / AFK', r'^(?:Suggested mining/player position|Suggested player position|Player position):\s*([^\n]+)'),
        ('Village center', r'^Suggested village center:\s*([^\n]+)'),
        ('First golem spawn', r'^Modeled first golem spawn block:\s*([^\n]+)'),
    ]
    if 'Grid type: bullet hopper anchored' in plan:
        patterns.insert(2, ('Start platform', r'control platform at\s*([^\n]+)'))
    for label, pattern in patterns:
        match = re.search(pattern, plan, re.M)
        if match:
            xyz = re.match(r'(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?)', match[1])
            if xyz:
                coordinates.append(dict(label=label, xyz=list(xyz.groups())))
    region = re.search(r'^Mansion region:\s*(-?\d+),\s*(-?\d+)', plan, re.M)
    index = re.search(r'^Terrain candidate index: (\d+)', plan, re.M)
    requirements = [line for line in plan.splitlines() if line.startswith((
        'Mob roof', 'Roof ', 'Villager design:', 'Water transport:', 'RNG RED REPLACEMENTS:',
        'RNG cleanup markers were not', 'Startup:', 'Start interaction:', 'Nether portal',
        'Required ', 'Clear ', 'Height control', 'Placement:', 'Leave the single AFK lever',
        'Suggested Nether portal search center:', 'Slime variant:', 'Start lever:', 'Original grid portal strip:', 'Modeled output estimate:', 'Terrain clearance required:', 'Terrain removal overlay:', 'Terrain_Clearance subregions'))]
    return dict(coordinates=coordinates, region=list(region.groups()) if region else [],
                index=int(index[1]) if index else 0, requirements=requirements)


def export_files(source, destination, *, deadline=None, expected_sha256=None, require_populated=False):
    source, destination = Path(source), Path(destination)
    validator = None
    if expected_sha256 is not None or require_populated:
        if any((source / f'{kind}-snapshot.json').exists()
               for kind in ('advanced', 'pass', 'quad', 'arithmetic')):
            raise ValueError('Snapshot cannot replace an ordinary candidate.')
        if not isinstance(expected_sha256, dict):
            raise ValueError('Candidate hashes missing. Find the candidate again.')
    if (source / 'advanced-snapshot.json').is_file():
        import advanced_witch
        validator = advanced_witch.validate_snapshot
        validator(source)
        names = ['pass-result.json', 'pass-result.txt']
    elif (source / 'pass-snapshot.json').is_file():
        import quad_scene
        validator = quad_scene.validate_snapshot
        if 'advanced_registration_sha256' in quad_scene.loads((source / 'pass-snapshot.json').read_text()):
            import advanced_witch
            validator = advanced_witch.validate_snapshot
        validator(source)
        names = ['pass-result.json', 'pass-result.txt']
    elif (source / 'quad-snapshot.json').is_file():
        import quad_worker
        validator = quad_worker.validate_snapshot
        validator(source)
        names = ['quad-schedule.json', 'quad-schedule.txt']
    elif (source / 'arithmetic-snapshot.json').is_file():
        import arithmetic_worker
        validator = arithmetic_worker.validate_snapshot
        validator(source)
        names = ['arithmetic-result.json', 'arithmetic-result.txt']
    else:
        # Exactly the artifact pair from a completed search, with exclusive creation.
        names = [name for name in ('rng-combined.litematic', 'rng-combined.schematic') if (source / name).is_file()]
        if len(names) != 1 or not (source / backend.PLAN_NAME).is_file():
            raise ValueError('Completed candidate files are missing. Find the candidate again.')
        names += [backend.PLAN_NAME]
        if expected_sha256 is not None and set(expected_sha256) != set(names):
            raise ValueError('Candidate changed. Find the candidate again.')
        import populated_cleanup
        populated = populated_cleanup.MARKER in (source / backend.PLAN_NAME).read_text()
        if require_populated and not populated:
            raise ValueError('Populated cleanup marker missing. Find the candidate again.')
        if populated:
            from populated_dynamic import Deadline
            deadline = deadline or Deadline()
            validator = lambda path: populated_cleanup.validate_artifact(path,deadline=deadline)
            validator(source)
    created = []
    try:
        for name in names:
            path = destination / name
            with path.open('xb') as output:
                created.append(path)
                data = (source / name).read_bytes()
                if expected_sha256 is not None and hashlib.sha256(data).hexdigest() != expected_sha256[name]:
                    raise ValueError('Candidate changed. Find the candidate again.')
                output.write(data)
        if validator:
            validator(source)
    except BaseException:
        for path in created:
            path.unlink(missing_ok=True)
        raise
    return [str(destination / name) for name in names]


def run(request):
    action = request['action']
    if action == 'advanced_witch':
        import advanced_witch
        return advanced_witch.run_path(request['request_path'],request['output'],emit,request.get('values'))
    if action == 'quad_perimeter_search':
        import quad_perimeter_search
        return quad_perimeter_search.run_path(request['request_path'],request['output'],emit,request.get('values'))
    if action == 'quad_perimeter':
        import quad_perimeter
        return quad_perimeter.run_path(request['request_path'],request['output'],emit)
    if action == 'quad_scene':
        import quad_scene
        return quad_scene.run(request['scene'], request['output'], emit)
    if action == 'quad_schedule':
        import quad_worker
        return quad_worker.run(request['values'], request['output'], emit)
    if action == 'arithmetic':
        import arithmetic_worker
        return arithmetic_worker.run(request['request_path'], request['output'], emit)
    if action == 'world':
        from rng_cleanup import SavedWorld
        world = SavedWorld(request['path'])
        return dict(kind='world', path=str(world.path), seed=str(world.seed))
    if action == 'export':
        return dict(kind='exported', paths=export_files(
            request['source'], request['destination'], expected_sha256=request.get('expected_sha256'),
            require_populated=request.get('require_populated', False)))
    if action in ('mob_batch', 'mob_prepare'):
        import mob_batch
        mode = request.get('mode', 'Mob')
        values = validate(mode, request['values'])
        if mode != 'Mob':
            import candidate_batch
        batch = request['batch']
        token = mob_batch.fingerprint(values) if mode == 'Mob' else candidate_batch.fingerprint(mode, values)
        if action == 'mob_prepare' and request['fingerprint'] != token:
            raise ValueError('Search settings no longer match this batch.')
        if action == 'mob_prepare':
            data, plan = (mob_batch.prepare(values, request['id']) if mode == 'Mob'
                          else candidate_batch.prepare(mode, values, request['id']))
            hashes = mob_batch.save_artifact(data, plan, request['output'])
            return dict(kind='mobartifact', batch=batch, fingerprint=request['fingerprint'],
                        id=request['id'], directory=request['output'], plan=plan, expected_sha256=hashes, **summary(plan))
        emit('batchstarted', batch=batch, fingerprint=token)
        def batch_emit(kind, **fields):
            if kind == 'mobartifact':
                fields.update(summary(fields['plan']))
            emit(kind, **fields)
        if mode != 'Mob':
            return candidate_batch.run(mode, values, batch, request['output'], batch_emit,
                                       request.get('_selection', lambda: None))
        return mob_batch.run(values, batch, request['output'], batch_emit,
                             request.get('_selection', lambda: None))
    if action != 'search':
        raise ValueError('Unknown desktop action.')
    mode = request['mode']
    values = validate(mode, request['values'])
    values['_progress'] = lambda stage: emit('progress', stage=stage)
    functions = dict(Mob=backend.calculate, Fortune=backend.calculate_fortune,
                     Iron=backend.calculate_golem, Gold=backend.calculate_portal)
    emit('progress', stage='Calculating candidate…')
    with contextlib.redirect_stdout(sys.stderr):
        data, plan = functions[mode](values)
    emit('progress', stage='Preparing schematic and plan…')
    directory = Path(request['output'])
    directory.mkdir(parents=True, exist_ok=False)
    native = 'Regions' in backend.read_nbt(data, root_name=None)
    name = 'rng-combined.litematic' if native else backend.COMBINED_NAME
    (directory / name).write_bytes(data)
    (directory / backend.PLAN_NAME).write_text(plan, encoding='utf-8')
    from mob_batch import artifact_hashes
    return dict(kind='result', plan=plan, expected_sha256=artifact_hashes(name, data, plan), **summary(plan))


def main():
    def cancel(*_):
        raise Cancelled()
    signal.signal(signal.SIGTERM, cancel)
    try:
        request = json.loads(sys.stdin.readline())
        if request.get('action') == 'mob_batch':
            import mob_batch
            mode = request.get('mode', 'Mob')
            values = validate(mode, request['values'])
            if mode == 'Mob':
                request['fingerprint'] = mob_batch.fingerprint(values)
            else:
                import candidate_batch
                request['fingerprint'] = candidate_batch.fingerprint(mode, values)
        selected = [None]
        def controls():
            for line in sys.stdin:
                try:
                    control = json.loads(line)
                    if control.get('batch') == request.get('batch') and control.get('fingerprint') == request.get('fingerprint'):
                        selected[0] = control.get('id')
                except (ValueError, TypeError):
                    continue
        if request.get('action') == 'mob_batch':
            threading.Thread(target=controls, daemon=True).start()
            request['_selection'] = lambda: selected[0]
        emit_result = run(request)
        print(json.dumps(emit_result), flush=True)
    except Cancelled:
        emit('cancelled', batch=locals().get('request', {}).get('batch'))
    except Exception as error:
        emit('error', message=str(error), field=getattr(error, 'field', None), batch=locals().get('request', {}).get('batch'))
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
