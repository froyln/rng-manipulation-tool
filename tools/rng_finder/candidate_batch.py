"""Fortune, Iron and Gold adapters for the existing progressive candidate lifecycle."""
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

import backend
import mob_batch
from combined_litematic import mark_mob_clearance

KEYS = {
    'Fortune': ('seed', 'ore', 'level', 'target', 'x', 'z', 'radius', 'advances', 'view'),
    'Iron': ('seed', 'x', 'z', 'radius', 'view', 'world'),
    'Gold': ('seed', 'difficulty', 'x', 'z', 'radius', 'advances', 'view', 'exact', 'successes', 'world'),
}


def fingerprint(mode, values):
    settings = {k: values.get(k, '') for k in KEYS[mode]}
    if mode in ('Iron', 'Gold'):
        from fresh_cleanup import DOMAIN
        settings.update({key: values.get(key, default) for key, default in DOMAIN.items()})
        settings.update(history=values.get('history', 'unknown'), mods=values.get('mods', ''))
    if mode in ('Iron', 'Gold'):
        import populated_cleanup
        settings['populated_binding'] = populated_cleanup.fingerprint()
    if mode == 'Iron':
        settings['random_tick_speed'] = 3  # Retire cached plans that required disabled random ticks.
    settings.update(mode=mode, max_clearance=str(int(values.get('max_clearance', '1000'))))
    return hashlib.sha256(json.dumps(settings, sort_keys=True).encode()).hexdigest()


def command(mode, values, output):
    if mode == 'Fortune':
        return [str(backend.BINARY), '--fortune'] + [values[k] for k in KEYS[mode]] + [str(output)]
    if mode == 'Iron':
        return [str(backend.BINARY), '--golem'] + [values[k] for k in KEYS[mode] if k != 'world'] + [str(output)]
    flags = ['--exact-advances'] if values.get('exact', False) else ['--portal-tick-model']
    return ([str(backend.BINARY), '--portal'] + [values[k] for k in KEYS[mode][:7]] + [str(output)]
            + flags + ['--portal-successes', values['successes'].split('/')[0]])


def expand(mode, item):
    # Fortune quantity and Iron's offset are independent of absolute Y. Gold's
    # 32-block steps preserve complete portal sections; prior consumers remain a prerequisite.
    for shift in range(0, 129 if mode == 'Gold' else 161, 32):
        row = dict(item, id=f"{item['region'][0]}:{item['region'][1]}:{shift}", bound=shift,
                   player=[item['player'][0], item['player'][1] + shift, item['player'][2]],
                   target=[item['target'][0], item['target'][1] + shift, item['target'][2]])
        yield row


def prepare(mode, values, candidate_id, *, selected=True):
    if selected and mode in ('Iron','Gold'):
        from populated_dynamic import Deadline
        values = dict(values)
        if '_population_deadline' not in values:
            values['_population_deadline'] = Deadline()
    if mode in ('Iron', 'Gold'):
        from fresh_cleanup import validate
        validate(values)
    backend.check_binary()
    try:
        rx, rz, shift = map(int, candidate_id.split(':'))
    except (ValueError, AttributeError):
        raise ValueError('Invalid candidate ID.') from None
    center = ((int(values['x']) + 128) // 1280, (int(values['z']) + 128) // 1280)
    if (abs(rx-center[0]) + abs(rz-center[1]) > int(values['radius']) or
            shift not in range(0, 129 if mode == 'Gold' else 161, 32)):
        raise ValueError('Candidate lies outside this search range.')
    exact = dict(values, x=str(rx * 1280), z=str(rz * 1280), radius='0')
    with tempfile.TemporaryDirectory(prefix='rng-candidate-') as temp:
        output = Path(temp) / 'component'
        result = subprocess.run(command(mode, exact, output), capture_output=True, text=True, timeout=120)
        if result.returncode:
            reason = result.stderr.strip() or result.stdout.strip()
            if 'Shared detector export failed:' in reason and any(s in reason for s in mob_batch.PLACEMENT_ERRORS):
                raise mob_batch.PlacementRejected(reason)
            raise RuntimeError(reason)
        plan = (output / backend.PLAN_NAME).read_text(encoding='utf-8').replace(str(output) + '/', '')
        plan = backend._shift_plan_y(plan, shift)
        grid_name = (backend.GRID_NAME if values.get('exact', False) else backend.PORTAL_GRID_NAME) if mode == 'Gold' else backend.BULLET_GRID_NAME
        grid = (output / grid_name).read_bytes()
        try:
            if mode == 'Fortune':
                data, plan = backend.combine(grid, plan)
            else:
                component, label = ((backend.PORTAL_NAME, 'Portal-array schematic:') if mode == 'Gold'
                                    else (backend.VILLAGE_NAME, 'Village schematic:'))
                data, plan = backend.combine(grid, plan, (output / component).read_bytes(), label)
        except ValueError as error:
            if str(error).startswith(mob_batch.PLACEMENT_ERRORS):
                raise mob_batch.PlacementRejected(str(error)) from error
            raise
        clear, report = backend.scan_terrain(data, plan, int(values.get('max_clearance', '1000')), generated_only=True)
        if not clear:
            raise mob_batch.PlacementRejected(report)
        plan = (f'{mode} candidate ID: {candidate_id}\nSearch settings fingerprint: {fingerprint(mode, values)}\n'
                f"Maximum terrain clearance: {values.get('max_clearance', '1000')} blocks\n"
                f"Requested search center: {values['x']}, {values['z']}; radius: {values['radius']} regions\n"
                'Ordering: terrain-clear first, then limited excavation; horizontal distance within each group. Production unknown.\n'
                + report + '\n\n' + plan)
        data = backend.mark_structures(data, report)
        if mode in ('Iron', 'Gold') and not (mode == 'Gold' and values.get('exact', False)):
            from populated_dynamic import identity
            try:
                profile = identity()
            except ValueError:
                profile = None
            if not (profile and profile.get('farm')):
                from fresh_cleanup import annotate
                data, plan = annotate(mode, values, data, plan)
        if mode == 'Gold' and values.get('world'):
            from rng_cleanup import mark_cleanup
            data, plan = mark_cleanup(data, plan, values['world'], values)
        elif mode == 'Iron' and values.get('world'):
            from rng_cleanup import SavedWorld, saved_census, census_report
            plan = census_report(saved_census(SavedWorld(values['world']), mode, plan, data, values)) + plan
        elif mode == 'Gold':
            plan = 'Saved-world verification not requested. Seed-generated cleanup predictions and their unknowns follow below; no permanent replacement overlay is verified.\n\n' + plan
        return finish(mode, values, data, plan) if selected else (data, plan)


def finish(mode, values, data, plan):
    protected_schematic = data
    if re.search(r'^Terrain clearance blocks: [1-9]\d*$', plan, re.M):
        data, plan = mark_mob_clearance(data, plan)
    if mode in ('Iron', 'Gold') and not (mode == 'Gold' and values.get('exact', False)):
        import populated_cleanup
        data, plan = populated_cleanup.annotate(mode, values, data, plan, protected_schematic=protected_schematic,
                                               deadline=values.get('_population_deadline'))
    return data, plan


def run(mode, values, batch, output, emit, selection):
    if mode in ('Iron', 'Gold'):
        from fresh_cleanup import validate
        validate(values)
    if mode in ('Iron', 'Gold') and values.get('world'):
        from rng_cleanup import SavedWorld
        SavedWorld(values['world'])
    if mode == 'Fortune':
        prepare_row = lambda candidate_id: prepare(mode, values, candidate_id)
        finalize_row = None
    else:
        prepare_row = lambda candidate_id: prepare(mode, values, candidate_id, selected=False)
        finalize_row = lambda data, plan: finish(mode, values, data, plan)
    return mob_batch.run(values, batch, output, emit, selection,
                         driver=(lambda: fingerprint(mode, values), prepare_row,
                                 command(mode, values, '-') + ['--candidate-scan'],
                                 lambda item: expand(mode, item)),
                         finalize_selected=finalize_row)
