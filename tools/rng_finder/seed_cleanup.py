"""Seed-snapshot fluid coverage. Missing columns stay explicit; never generate during traversal."""
from collections import deque

FACES = ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1))
MAX_FLUID_BLOCKS = 50_000


def connected_fluids(snapshot, records, check=lambda: None, *, max_cells=None):
    """Enumerate captured six-face fluid bodies, without claiming callback/light closure."""
    limit=MAX_FLUID_BLOCKS if max_cells is None else max_cells
    if type(limit) is not int or not 1<=limit<=100_000:
        raise ValueError('Unsupported fluid inventory cell bound')
    palette, columns = snapshot['palette'], snapshot['columns']
    seeds = {tuple(row['position']) for row in records if row['block_id'] in (8, 9, 10, 11)}
    visited, groups, extra = set(), [], {}

    def state(point):
        x, y, z = point
        if not 0 <= y < 256:
            return {'block_id': 0}
        column = columns.get((2, x // 16, z // 16))
        if column is None:
            return None
        return palette[column['states'][(y * 16 + z % 16) * 16 + x % 16]]

    for seed in sorted(seeds):
        if seed in visited:
            continue
        first = state(seed)
        if first is None or first['block_id'] not in (8, 9, 10, 11):
            raise ValueError('Fluid record contradicts its captured preimage at ' + str(seed))
        family = (8, 9) if first['block_id'] in (8, 9) else (10, 11)
        pending, body, missing = deque([seed]), [], set()
        visited.add(seed)
        while pending:
            if len(body) % 256 == 0:
                check()
            point = pending.popleft()
            value = state(point)
            body.append(point)
            if len(visited) > limit:
                raise ValueError(f'Connected seed fluid inventory exceeds {limit} blocks; no replacement export produced')
            extra[point] = dict(position=list(point), state=value['state'], block_id=value['block_id'],
                                tick_randomly=value['tick_randomly'])
            for dx, dy, dz in FACES:
                neighbor = point[0] + dx, point[1] + dy, point[2] + dz
                value = state(neighbor)
                if value is None:
                    missing.add(neighbor)
                elif value['block_id'] in family and neighbor not in visited:
                    visited.add(neighbor)
                    pending.append(neighbor)
        groups.append(dict(id=len(groups) + 1, fluid='water' if family == (8, 9) else 'lava',
                           positions=[list(point) for point in sorted(body)],
                           missing_face_preimages=[list(point) for point in sorted(missing)],
                           captured_faces_complete=not missing, callback_light_closure=False,
                           runtime_validated=False))
    return groups, [extra[point] for point in sorted(extra) if point not in seeds]


def instructions(data):
    count = len(data['direct_random_tick_removals']) + len(data.get('connected_fluid_replacements', []))
    missing = sum(len(group['missing_face_preimages']) for group in data.get('fluid_groups', []))
    text = (
        f'Predicted random-tick removal positions: {len(data["direct_random_tick_removals"])}; connected fluid supply positions: {len(data.get("connected_fluid_replacements", []))}; uncaptured fluid faces: {missing}.\n'
        f'Seed cleanup blueprint: {count} predicted red-concrete replacement positions.\n' +
        ('ONE FILE: rng-combined.litematic includes the build and separately switchable Seed_Cleanup_Preview regions.\n'
         if count else 'No outside replacement markers in this finite inventory; the original build format is retained.\n') +
        '1. Place at the original Combined schematic minimum corner; keep all subregion offsets unchanged.\n'
        '2. Inspect Seed_Cleanup_Preview against actual blocks and the expected-state checklist before editing.\n'
        '3. Resolve every missing fluid face and protected overlap before applying replacements.\n'
        '4. Replace marked fluid cells with inert solids; breaking lava into air can reopen supply paths.\n'
        '5. Disable Terrain_Clearance previews before final build placement. Never paste overlay air.\n'
        'Seed_Cleanup_Preview is a prediction, not permission to overwrite a changed player world.\n'
        f'Uncaptured fluid faces: {missing}. Even zero missing faces does not prove notification, light or future-tick safety.\n'
        'No world is edited. Full cleanupReady=false; RNG savings and synchronization remain unproven.\n\n'
    )
    for group in data.get('fluid_groups', []):
        if group['missing_face_preimages']:
            text += f'UNSUPPORTED supply boundary: {group["fluid"]} group {group["id"]}; inspect these uncaptured faces:\n'
            text += ''.join(f'  {x}, {y}, {z}\n' for x,y,z in group['missing_face_preimages'])
    if data['protected_build_exclusions']:
        text += 'Protected build positions are excluded from replacement markers; do not overwrite them:\n'
        text += ''.join(f'  Protected coordinate {row["position"]}: {row.get("state", "unknown")}\n'
                        for row in data['protected_build_exclusions'])
    return text+'\n'
