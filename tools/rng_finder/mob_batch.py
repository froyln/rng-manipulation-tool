"""Progressive Mob metadata and one-at-a-time base-terrain checks.

Only the current selection retains assembled bytes on disk. Candidate IDs encode
original region/bound geometry; the batch fingerprint binds all search settings.
"""
import hashlib
import heapq
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

import backend
from combined_litematic import mark_mob_clearance

PLACEMENT_ERRORS = ('Generated component at', 'Schematic components overlap', 'Height control',
                    'Combined schematic exceeds', 'Player is above the startup piston',
                    'Player height leaves too little room', 'Bullet grid player position')

KEYS = ('seed', 'mob', 'x', 'z', 'radius', 'bound', 'view', 'players_min', 'players_max')


def fingerprint(values):
    settings = {k: values[k] for k in KEYS}
    settings['max_clearance'] = str(int(values.get('max_clearance', '1000')))
    return hashlib.sha256(json.dumps(settings, sort_keys=True).encode()).hexdigest()


def prepare(values, candidate_id):
    """Export this exact ID, without skipping/re-enumerating earlier matches."""
    backend.check_binary()
    with tempfile.TemporaryDirectory(prefix='rng-mob-check-') as temp:
        output = Path(temp) / 'component'
        args = [str(backend.BINARY), '--auto-height', '--view-distance', values['view'],
                '--players-min', values['players_min'], '--players-max', values['players_max'],
                '--mob-id', candidate_id]
        inputs = '\n'.join([values[k] for k in ('seed', 'mob', 'x', 'z', 'radius', 'bound')] + [str(output), ''])
        result = subprocess.run(args, input=inputs, capture_output=True, text=True, timeout=120)
        if result.returncode:
            reason = result.stderr.strip() or result.stdout.strip()
            if 'Shared detector export failed:' in reason and any(message in reason for message in PLACEMENT_ERRORS):
                raise PlacementRejected(reason)
            raise RuntimeError(reason)
        try:
            data, plan = backend.prepared_files(output)
        except ValueError as error:
            if str(error).startswith(PLACEMENT_ERRORS):
                raise PlacementRejected(str(error)) from error
            raise
        clear, report = backend.scan_terrain(data, plan, int(values.get('max_clearance', '1000')), generated_only=True)
        if not clear:
            raise PlacementRejected(report)
        plan = (f'Mob candidate ID: {candidate_id}\nSearch settings fingerprint: {fingerprint(values)}\n'
                f"Maximum terrain clearance: {values.get('max_clearance', '1000')} blocks\n"
                'Total farm production/hour not estimated. Conditional first-chunk output, when available, is listed in the plan. Base-generation terrain acceptance excludes population and live-world history.\n'
                + report + '\n\n' + plan)
        data = backend.mark_structures(data, report)
        if re.search(r'^Terrain clearance blocks: [1-9]\d*$', report, re.M):
            return mark_mob_clearance(data, plan)
        return data, plan


class PlacementRejected(ValueError):
    pass


def artifact_hashes(name, data, plan):
    """Bind export to the bytes prepared for the selected candidate."""
    return {name: hashlib.sha256(data).hexdigest(),
            backend.PLAN_NAME: hashlib.sha256(plan.encode('utf-8')).hexdigest()}


def save_artifact(data, plan, directory):
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=False)
    try:
        native = 'Regions' in backend.read_nbt(data, root_name=None)
        name = 'rng-combined.litematic' if native else backend.COMBINED_NAME
        (directory / name).write_bytes(data)
        (directory / backend.PLAN_NAME).write_text(plan, encoding='utf-8')
        import populated_cleanup
        populated_cleanup.validate_plan(plan, data)
        return artifact_hashes(name, data, plan)
    except BaseException:
        shutil.rmtree(directory)
        raise


def rank_key(item):
    output = item.get('output_spawn_units')
    return (item.get('clearance_blocks', 0) > 0, output is None, -(output or 0), item['distance_squared_quarters'],
            *item['region'], item['bound'], item['id'])


def run(values, batch, output, emit, selection, driver=None, *, finalize_selected=None):
    from terrain_scan import session
    with session():
        return _run(values, batch, output, emit, selection, driver, finalize_selected=finalize_selected)


def _run(values, batch, output, emit, selection, driver=None, *, finalize_selected=None):
    backend.check_binary()
    records, pending = {}, []
    counts = dict(visited=0, total=1 + 2 * int(values['radius']) * (int(values['radius']) + 1),
                  found=0, accepted=0, rejected=0, errors=0, pending=0)
    token = driver[0]() if driver else fingerprint(values)
    def event(kind, **fields):
        emit(kind, batch=batch, fingerprint=token, **fields)
    def progress(complete=False):
        event('batchprogress', **counts, complete=complete)
    args = driver[2] if driver else [str(backend.BINARY), '--mob-scan'] + [values[k] for k in ('seed', 'mob', 'x', 'z', 'radius', 'bound', 'view')]
    # stderr is a temporary file: draining the structured stdout cannot deadlock.
    with tempfile.TemporaryFile(mode='w+') as errors:
        process = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=errors, text=True)
        try:
            enumerated = False
            for line in process.stdout:
                item = json.loads(line)
                if item['kind'] == 'candidate':
                    item.pop('kind')
                    for row in driver[3](item) if driver else [item]:
                        row.update(status='unchecked', reason='')
                        records[row['id']] = row
                        heapq.heappush(pending, rank_key(row))
                        counts['found'] += 1
                        counts['pending'] += 1
                        event('mobcandidate', candidate=row)
                else:
                    counts['visited'] = item['visited']
                    enumerated = item['kind'] == 'enumerated'
                    progress()
            if process.wait() or not enumerated:
                errors.seek(0)
                raise RuntimeError(errors.read() or 'Mob enumeration stopped before completion.')
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait()
            process.stdout.close()
    selected = None
    prepared = None
    artifact = None
    serial = 0
    while True:
        requested = selection()
        if not pending and not (requested in records and requested != prepared and records[requested]['status'] == 'accepted'):
            break
        if requested in records:
            selected = requested
        if selected is None and records:
            selected = min(records, key=lambda key: rank_key(records[key]))
        if selected in records and selected != prepared and records[selected]['status'] in ('unchecked', 'accepted'):
            candidate_id = selected
        else:
            candidate_id = None
            while pending:
                entry = heapq.heappop(pending)
                if records[entry[-1]]['status'] == 'unchecked':
                    candidate_id = entry[-1]
                    break
            if candidate_id is None:
                break
        item = records[candidate_id]
        was_pending = item['status'] == 'unchecked'
        if item['status'] == 'accepted':
            counts['accepted'] -= 1
        item['status'] = 'checking'
        event('mobcandidate', candidate=item)
        try:
            data, plan = driver[1](candidate_id) if driver else prepare(values, candidate_id)
            requested = selection()
            if requested in records:
                selected = requested
            finalized = finalize_selected is None or candidate_id == selected
            if finalize_selected is not None and finalized:
                data, plan = finalize_selected(data, plan)
        except PlacementRejected as error:
            item.update(status='rejected', reason=str(error))
            counts['rejected'] += 1
        except Exception as error:
            item.update(status='error', reason=str(error))
            counts['errors'] += 1
        else:
            clearance = re.search(r'^Terrain clearance blocks: (\d+)$', plan, re.M)
            item['clearance_blocks'] = int(clearance[1]) if clearance else 0
            terrain = (f"Requires clearing {item['clearance_blocks']} generated terrain blocks; ranked below terrain-clear placements."
                       if item['clearance_blocks'] else 'No scanned terrain clearance required (base generation).')
            item.update(status='accepted', reason=terrain + (' Production is unknown; ordering uses horizontal distance.' if driver else ' Output is conditional; total farm production/hour is unknown.'))
            if 'Generated cleanup: INCOMPLETE' in plan:
                item['reason'] += ' Cleanup is incomplete: review predicted removals and decoration/history unknowns. This is not construction readiness.'
            counts['accepted'] += 1
            event('mobcandidate', candidate=item)
            # A selection received during a JVM check takes effect at this boundary.
            requested = selection()
            if requested in records:
                selected = requested
            if candidate_id == selected and finalized:
                serial += 1
                directory = Path(output) / f'selected-{serial}'
                hashes = save_artifact(data, plan, directory)
                event('mobartifact', id=candidate_id, directory=str(directory), plan=plan, expected_sha256=hashes)
                if artifact is not None:
                    shutil.rmtree(artifact)
                artifact, prepared = directory, candidate_id
            del data, plan
        if was_pending:
            counts['pending'] -= 1
        if item['status'] != 'accepted':
            event('mobcandidate', candidate=item)
        progress()
    progress(complete=True)
    return dict(kind='batchdone', batch=batch, fingerprint=token, **counts)
