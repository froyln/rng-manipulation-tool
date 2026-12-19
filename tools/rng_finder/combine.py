"""Combine the legacy 1.12 schematics without dropping the grid's tile entities."""
import gzip
import math
import re
import struct


def read_nbt(data, *, root_name='Schematic', compressed=True):
    data = gzip.decompress(data) if compressed else data
    offset = 0
    def take(n):
        nonlocal offset
        if n < 0 or offset + n > len(data):
            raise ValueError('Invalid schematic NBT length')
        value = data[offset:offset+n]
        offset += n
        return value
    def unpack(fmt):
        return struct.unpack('>' + fmt, take(struct.calcsize(fmt)))[0]
    def name():
        value = take(unpack('H')).replace(b'\xc0\x80', b'\0').decode('utf-8', 'surrogatepass')
        return value.encode('utf-16-be', 'surrogatepass').decode('utf-16-be', 'surrogatepass')
    def payload(kind):
        if kind in (1, 2, 3, 4, 5, 6):
            return unpack({1:'b', 2:'h', 3:'i', 4:'q', 5:'f', 6:'d'}[kind])
        if kind == 7:
            return take(unpack('i'))
        if kind == 8:
            return name()
        if kind == 9:
            child = unpack('B')
            return (child, [payload(child) for _ in range(unpack('i'))])
        if kind == 10:
            result = {}
            while True:
                child = unpack('B')
                if child == 0:
                    return result
                key = name()
                result[key] = (child, payload(child))
        if kind in (11, 12):
            count = unpack('i')
            return take(count * (4 if kind == 11 else 8))
        raise ValueError(f'Unsupported NBT tag {kind}')
    if unpack('B') != 10:
        raise ValueError('Expected a legacy schematic')
    actual_name = name()
    if root_name is not None and actual_name != root_name:
        raise ValueError('Expected a legacy schematic')
    result = payload(10)
    if offset != len(data):
        raise ValueError('Trailing NBT data')
    return result


def write_nbt(root, *, root_name='Schematic'):
    def name(value):
        # Java NBT uses modified UTF-8 (UTF-16 surrogate pairs and a two-byte NUL).
        units = value.encode('utf-16-be', 'surrogatepass')
        value = b''.join(chr(unit).encode('utf-8', 'surrogatepass') for (unit,) in struct.iter_unpack('>H', units)).replace(b'\0', b'\xc0\x80')
        if len(value) > 65535:
            raise ValueError('NBT string exceeds the Java UTF length limit')
        return struct.pack('>H', len(value)) + value
    def payload(kind, value):
        if kind in (1, 2, 3, 4, 5, 6):
            return struct.pack('>' + {1:'b', 2:'h', 3:'i', 4:'q', 5:'f', 6:'d'}[kind], value)
        if kind == 7:
            return struct.pack('>i', len(value)) + value
        if kind == 8:
            return name(value)
        if kind == 9:
            child, values = value
            return bytes([child]) + struct.pack('>i', len(values)) + b''.join(payload(child, v) for v in values)
        if kind == 10:
            return b''.join(bytes([k]) + name(n) + payload(k, v) for n, (k, v) in value.items()) + b'\0'
        if kind in (11, 12):
            return struct.pack('>i', len(value) // (4 if kind == 11 else 8)) + value
        raise ValueError(f'Unsupported NBT tag {kind}')
    return gzip.compress(b'\x0a' + name(root_name) + payload(10, root), compresslevel=1)


def placement(plan, section):
    match = re.search(re.escape(section) + r'.*?minimum corner(?: \(local 0,0,0\))?:\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)', plan, re.I | re.S)
    if not match:
        raise ValueError(f'Missing {section} placement in plan')
    return tuple(map(int, match.groups()))


def startup_marks(player, grid, view):
    x, y, z = player
    gx, gy, gz = grid
    wire_y, sx, sz = gy + 7, x - 1, z
    tx, tz = gx + 188, gz - 2
    if y > wire_y:
        raise ValueError('Player is above the startup piston; lower the assumed Y bound before exporting.')
    ramp = wire_y - y
    z_ramp = min(ramp, tz - 1 - sz)
    x_ramp = ramp - z_ramp
    if x_ramp > tx - sx:
        raise ValueError('Player height leaves too little room for the startup line inside the view square; lower the Y bound or increase view distance.')

    path = [(sx, y, sz)]
    for step in range(1, z_ramp + 1):
        path.append((sx, y + step, sz + step))
    turn_z = sz + z_ramp
    for step in range(1, x_ramp + 1):
        path.append((sx + step, y + z_ramp + step, turn_z))
    for px in range(sx + x_ramp + 1, tx + 1):
        path.append((px, wire_y, turn_z))
    for pz in range(turn_z + 1, tz + 1):
        path.append((tx, wire_y, pz))

    # Lever meta 5 is floor-mounted on the AFK platform; the piston needs a base.
    marks = [(sx, y, z - 1, 69, 5), (gx + 188, gy + 6, gz - 1, 159, 11),
             (gx + 188, gy + 7, gz - 1, 33, 3)]
    for i, (px, py, pz) in enumerate(path):
        if i and not (py == y and abs(px - x) <= 1 and abs(pz - z) <= 1):
            marks.append((px, py - 1, pz, 159, 11))
        if i == len(path) - 1:
            marks.append((px, py, pz, 93, 2))
        elif i and i % 14 == 0:
            nx, _, nz = path[i + 1]
            # 1.12 repeater metadata points toward its input, opposite its output.
            facing = 2 if nz > pz else 0 if nz < pz else 1 if nx > px else 3
            marks.append((px, py, pz, 93, facing))
        else:
            marks.append((px, py, pz, 55, 0))
    pcx, pcz = x // 16, z // 16
    if any(abs(px // 16 - pcx) > view or abs(pz // 16 - pcz) > view for px, _, pz, _, _ in marks):
        raise ValueError('Startup line leaves the player view square; increase view distance before exporting.')
    return marks


def tile_startup_marks(player, grid, view):
    x, y, z = player
    gx, gy, gz = grid
    tx = gx + 202
    if y != gy + 2 or tx < x:
        raise ValueError('Tile-grid player and input heights/positions do not match')
    # Pulse the shared control line; the former completion-line input only starts one wave.
    path = ([(x - 1, y, pz) for pz in range(z, gz - 2, -1)]
            + [(x - 1 + step, y + step, gz - 1) for step in range(1, 6)]
            + [(px, y + 5, gz - 1) for px in range(x + 5, tx + 1)]
            + [(tx, y + 5, pz) for pz in range(gz, gz + 14)]
            + [(tx, y + 5 - step, gz + 13 + step) for step in range(1, 7)]
            + [(tx, y - 1, gz + 20)])
    marks = [(x - 1, y, z + 1, 69, 5)]
    last_repeater = 0
    for index, (px, py, pz) in enumerate(path):
        if not (abs(px - x) <= 1 and abs(pz - z) <= 1):
            marks.append((px, py - 1, pz, 159, 11))
        straight = False
        if 0 < index < len(path) - 1:
            before, after = path[index - 1], path[index + 1]
            straight = before[1] == py == after[1] and (px - before[0], pz - before[2]) == (after[0] - px, after[2] - pz)
        if index == len(path) - 1:
            marks.append((px, py, pz, 93, 2))
        elif straight and index - last_repeater >= 7:
            nx, _, nz = path[index + 1]
            facing = 1 if nx > px else 3 if nx < px else 0 if nz < pz else 2
            marks.append((px, py, pz, 93, facing))
            last_repeater = index
        else:
            if index - last_repeater > 13:
                raise ValueError('Tile-grid input route needs a signal refresh before its next slope')
            marks.append((px, py, pz, 55, 0))
    pcx, pcz = x // 16, z // 16
    if any(abs(px // 16 - pcx) > view or abs(pz // 16 - pcz) > view for px, _, pz, _, _ in marks):
        raise ValueError('Tile-grid input route leaves the player view square')
    return marks


def combine(grid_bytes, plan, extra=None, extra_name=None):
    parts = [(read_nbt(grid_bytes), placement(plan, 'Grid schematic:'))]
    if extra is not None:
        parts.append((read_nbt(extra), placement(plan, extra_name)))
    marks = []
    player = re.search(r'(?:Suggested mining/player position|Suggested player position|Player position):\s*(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?)', plan, re.I)
    if not player:
        raise ValueError('Player position missing from plan')
    x, y, z = (math.floor(float(value)) for value in player.groups())
    player_pos = (x, y, z)
    view = int(re.search(r'(?:Server )?view distance:\s*(\d+)', plan, re.I).group(1))
    tile_tick = 'Grid type: scheduled repeater' in plan
    bullet = 'Grid type: bullet hopper' in plan
    anchored = 'Grid type: bullet hopper anchored' in plan
    if bullet:
        gx, gy, gz = parts[0][1]
        expected = (gx + 168.5, gy + 7, gz - 23.5 + (1 - view) * 16) if anchored else (gx + 873.5, gy + 7, gz + 279.5)
        if anchored and gy == 0 and y == 6:
            expected = (gx + 168.5, 6, gz - 23.5 + (1 - view) * 16)
        if anchored:
            marks.append((x, y - 1, z, 251, 0))
        if tuple(map(float, player.groups())) != expected:
            raise ValueError('Bullet grid player position does not match its supplied control platform')
        if any(origin[1] < 0 or origin[1] + root['Height'][1] > 256 for root, origin in parts):
            raise ValueError('Generated component at bullet grid lies outside the 1.12 build height')
    if not bullet:
        from autosave import detector_component, detector_marks
        if tile_tick:
            marks.extend(tile_startup_marks(player_pos, parts[0][1], view))
        else:
            marks.append((x - 1, y, z + 1, 69, 5))
            for pz in range(z, z - 11, -1):
                marks.append((x - 1, y, pz, 93 if pz == z - 7 else 55, 0))
                if pz < z - 1:
                    marks.append((x - 1, y - 1, pz, 159, 11))
        parts.append(detector_component(player_pos, view))
        merged = {tuple(mark[:3]): tuple(mark[3:]) for mark in marks}
        for px, py, pz, block, meta in detector_marks(player_pos, parts[0][1], view, tile_tick):
            if (px, py, pz) in merged and merged[px, py, pz] != (block, meta) and block != 218:
                raise ValueError(f'Detector startup conflicts at {px}, {py}, {pz}')
            merged[px, py, pz] = block, meta
        marks = [(*position, *value) for position, value in merged.items()]
        for dx in range(-1, 2):
            for dz in range(-1, 2):
                marks.append((x + dx, y-1, z + dz, 251, 3 if dx == 0 and dz == 0 else 11))
        marks.append((x + 1, y, z + 1, 63, 0))
    mob_attempts = re.search(r'Modeled spawn-attempt positions.*?:\n(.*?)\n\n', plan, re.S)
    control = None
    if mob_attempts:
        initial = re.search(r'Initial random block:\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)', plan)
        bound = re.search(r'Assumed Y bound:\s*(\d+)', plan)
        if not initial or not bound:
            raise ValueError('Missing mob height-control information')
        ix, spawn_y, iz = map(int, initial.groups())
        control = (ix, int(bound.group(1)) - 2, iz)
        roof_y = spawn_y + 3
        if roof_y >= control[1]:
            raise ValueError('Height control: mob roof would change the modeled sampled-column bound; recalculate the candidate')
        attempts = [tuple(map(int, values[1:])) for values in re.findall(r'(\d+)\.\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)', mob_attempts.group(1))]
        if not attempts or any(ay != spawn_y for _, ay, _ in attempts):
            raise ValueError('Missing or inconsistent mob roof spawn positions')
        roof_min = (min([ix] + [p[0] for p in attempts]) - 15, min([iz] + [p[2] for p in attempts]) - 15)
        roof_max = (max([ix] + [p[0] for p in attempts]) + 15, max([iz] + [p[2] for p in attempts]) + 15)
        for rx in range(roof_min[0], roof_max[0] + 1):
            for rz in range(roof_min[1], roof_max[1] + 1):
                marks.append((rx, roof_y, rz, 44, 0))
        marks.append((*control, 1, 0))
        marks.append((ix, control[1] + 1, iz, 20, 0))
        for _, x, y, z in re.findall(r'(\d+)\.\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)', mob_attempts.group(1)):
            x, y, z = int(x), int(y), int(z)
            if (x, z) == (ix, iz) and y <= control[1] <= y + 2:
                raise ValueError('Height control block obstructs a modeled mob spawn')
            marks.append((x, y-1, z, 251, 5))

    low = [min([p[i] for _, p in parts] + [m[i] for m in marks]) for i in range(3)]
    high = [max([p[i] + root[('Width','Height','Length')[i]][1] - 1 for root, p in parts] + [m[i] for m in marks]) for i in range(3)]
    w, h, d = [high[i] - low[i] + 1 for i in range(3)]
    volume = w*h*d
    if max(w,h,d) > 32767 or volume > 150_000_000:
        raise ValueError('Combined schematic exceeds supported dimensions; reduce the Y bound or view distance.')
    blocks, metadata = bytearray(volume), bytearray(volume)
    tiles, entities = [], []
    for root, origin in parts:
        if root.get('AddBlocks'):
            raise ValueError('High block IDs are not supported in the combined schematic')
        pw, ph, pd = (root[n][1] for n in ('Width','Height','Length'))
        source, source_data = root['Blocks'][1], root['Data'][1]
        if len(source) != pw*ph*pd or len(source_data) != len(source):
            raise ValueError('Incorrect schematic array length')
        ox, oy, oz = (origin[i] - low[i] for i in range(3))
        for sy in range(ph):
            for sz in range(pd):
                src = (sy*pd+sz)*pw
                dst = ((sy+oy)*d+sz+oz)*w+ox
                for sx, block in enumerate(source[src:src+pw]):
                    if block:
                        if blocks[dst+sx] and (blocks[dst+sx], metadata[dst+sx]) != (block, source_data[src+sx]):
                            raise ValueError('Schematic components overlap with conflicting blocks')
                        blocks[dst+sx] = block
                        metadata[dst+sx] = source_data[src+sx]
        for entity in root['TileEntities'][1][1]:
            entity = dict(entity)
            for axis, delta in zip(('x','y','z'), (ox,oy,oz)):
                kind, value = entity[axis]
                entity[axis] = (kind, value + delta)
            tiles.append(entity)
        for entity in root['Entities'][1][1]:
            entity = dict(entity)
            pos = entity.get('Pos')
            if entity.get('id') != (8, 'minecraft:villager') or not pos or pos[0] != 9 or pos[1][0] != 6 or len(pos[1][1]) != 3 or any(k in entity for k in ('Passengers', 'Leash', 'UUID', 'UUIDMost', 'UUIDLeast')):
                raise ValueError('Unsupported schematic entity; cannot safely relocate it')
            entity['Pos'] = (9, (6, [value + delta for value, delta in zip(pos[1][1], (ox, oy, oz))]))
            entities.append(entity)
        if root.get('TileTicks', (9,(0,[])))[1][1]:
            raise ValueError('Scheduled ticks are not supported by combined export')
    for x,y,z,block,meta in marks:
        index = ((y-low[1])*d + z-low[2])*w + x-low[0]
        if blocks[index] and (blocks[index], metadata[index]) != (block,meta):
            raise ValueError(f'Generated component at {x}, {y}, {z} conflicts with another schematic block')
        blocks[index], metadata[index] = block, meta
    if mob_attempts:
        floors = {(ax, ay-1, az) for ax, ay, az in attempts}
        for xx in range(roof_min[0], roof_max[0]+1):
            for zz in range(roof_min[1], roof_max[1]+1):
                for yy in range(spawn_y-1, roof_y):
                    if (xx,yy,zz) in floors:
                        continue
                    if low[0] <= xx <= high[0] and low[1] <= yy <= high[1] and low[2] <= zz <= high[2] and blocks[((yy-low[1])*d+zz-low[2])*w+xx-low[0]]:
                        raise ValueError('Height control: a generated component crosses the roof interior or adds an unmodeled floor')
        mob = re.search(r'^Target: (\w+)', plan, re.M).group(1)
        headroom = 3 if mob in ('enderman', 'slime') else 1 if mob == 'spider' else 2
        radius = 1 if mob in ('spider', 'slime') else 0
        for ax, ay, az in attempts:
            for dx in range(-radius, radius + 1):
                for dz in range(-radius, radius + 1):
                    for dy in range(headroom):
                        xx, yy, zz = ax + dx, ay + dy, az + dz
                        if low[0] <= xx <= high[0] and low[1] <= yy <= high[1] and low[2] <= zz <= high[2]:
                            if blocks[((yy-low[1])*d + zz-low[2])*w + xx-low[0]]:
                                raise ValueError('Height control: generated block obstructs the mob body/headroom')
    if control:
        cx, cy, cz = control
        for yy in range(cy + 1, high[1] + 1):
            block = blocks[((yy-low[1])*d + cz-low[2])*w + cx-low[0]]
            if block and not (yy == cy + 1 and block == 20):
                raise ValueError('Height control column has a schematic block above the control block')
    if not bullet:
        sx, sy, sz = player_pos[0] + 1 - low[0], player_pos[1] - low[1], player_pos[2] + 1 - low[2]
        tiles.append({'id': (8, 'minecraft:sign'), 'x': (3, sx), 'y': (3, sy), 'z': (3, sz),
                      'Text1': (8, '{"text":"Player Spot"}'), 'Text2': (8, '{"text":""}'),
                      'Text3': (8, '{"text":""}'), 'Text4': (8, '{"text":""}')})
    root = {'Width':(2,w),'Height':(2,h),'Length':(2,d),'Materials':(8,'Alpha'),
            'Blocks':(7,bytes(blocks)), 'Data':(7,bytes(metadata)),
            'Entities':(9,(10,entities)), 'TileEntities':(9,(10,tiles))}
    x, y, z = player_pos
    label = f'Combined schematic minimum corner: {low[0]}, {low[1]}, {low[2]}\nCombined dimensions: {w} x {h} x {d}\nThe blue 3x3 platform and Player Spot sign mark where to stand. Use its lever: switch it on, then off to extend and retract the normal piston; it shifts the slime and redstone-block line one block toward +Z. Blue terracotta supports the startup line between the player and detector. Repeaters connect the lever to the piston. Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom.\nThe elevated startup route and complete grid cycle remain unverified in Minecraft. The desktop finder scans generated terrain blocks and structure bounds; population decoration and generation history remain unresolved. The schematic contains a large air volume: placing air can erase existing builds. Kill and collection mechanisms are not supplied. The portal array uses valid 16x16 apertures in each Z slice; see its plan instructions for lighting sequence and conditional RNG assumptions.\n\n'
    if tile_tick:
        label = label.replace('Use its lever: switch it on, then off to extend and retract the normal piston; it shifts the slime and redstone-block line one block toward +Z. Blue terracotta supports the startup line between the player and detector. Repeaters connect the lever to the piston.',
                              'Switch the AFK lever ON and leave it on. Its edge pulse starts the grid, its separate enable line runs the autosave detector, and the detector repeats the shared two-line input automatically. Allow the first natural autosave to synchronize. No separate button is needed.')
        label = label.replace('The elevated startup route and complete grid cycle remain unverified in Minecraft.',
                              'Detector-driven repeated cycles passed two prepared vanilla 1.12.2 Survival-mode trials at server view distance 10; see docs/VALIDATION.md. Entirely survival-built construction and modded-server compatibility remain unverified.')
    if tile_tick:
        label = label.replace('Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom. ', '')
        label = label.replace('The portal array uses valid 16x16 apertures in each Z slice; see its plan instructions for lighting sequence and conditional RNG assumptions.', 'The portal array is sliced: bottom obsidian is absent and stepped packed-ice/water floors move pigmen south through open fence gates into a dry receiving channel outside the portal chunk. Import all portal blocks without neighbor updates; normal lighting requires a temporary complete frame and update-suppressed slicing. Pigmen spawn above the lower platform. The export does not supply an update suppressor.')
    if not tile_tick and not bullet:
        label = label.replace('Use its lever: switch it on, then off to extend and retract the normal piston; it shifts the slime and redstone-block line one block toward +Z. Blue terracotta supports the startup line between the player and detector. Repeaters connect the lever to the piston.',
                              'Switch the single AFK lever ON and leave it on. Its edge primes the sand detector and pulses the original startup piston once. The separate detector output drives the preserved Xcom clock input; recurring pulses do not drive the startup piston. Allow a natural autosave for synchronization.')
        label = label.replace('The elevated startup route and complete grid cycle remain unverified in Minecraft.',
                              'Prepared vanilla1.12.2 view10 trials demonstrate repeated input cycles; mode-specific state alignment, transition failures and remaining conditional-roll limits depend on the active setup. A detector pulse does not establish the predicted RNG result.')
        gx, gy, gz = parts[0][1]
        label += (f'RETROFIT ORIGINAL XCOM GRID ONLY: a non-air paste will not erase the obsolete detector. Before placing the new connected build in a world copy, clear its old detector box X={gx+194}..{gx+206}, Y={gy+3}..{gy+7}, Z={gz+12}..{gz+17}, except the clock input at ({gx+200},{gy+3},{gz+12}). '
                  f'Also clear the old feed at Y={gy+6}, X={gx+194}..{gx+200}, Z={gz+4}; at X={gx+200}, Y={gy+6}, Z={gz+5}..{gz+11}; and at X={gx+200}, Y={gy+5}, Z={gz+7}..{gz+11}. Clear before the new paste, because replacement routes reuse part of this space. No world is edited by export.\n\n')
    if bullet:
        gx, gy, gz = parts[0][1]
        label = (f'Combined schematic minimum corner: {low[0]}, {low[1]}, {low[2]}\nCombined dimensions: {w} x {h} x {d}\n'
                 f'Stand on the supplied white control platform at {x + 0.5}, {y}, {z + 0.5}. '
                 f'Switch the supplied lever at {gx + 872}, {gy + 8}, {gz + 279} ON once and leave it ON. '
                 'The complete Slowik hopper grid includes its embedded autosave circuitry and original startup line; no second detector or adapter is added. '
                 'Preserve container contents, piston extensions, comparator output tags and captured power states. Import the captured circuit without neighbour updates and validate a world copy. Allow two natural autosaves to synchronize.\n'
                 'Check reset timing separately at each view distance. '
                 'Actual target timing, terrain history, other view distances, survival construction and rates remain conditional. '
                 'The desktop scans generated terrain and structure bounds; population decoration and generation history remain unresolved. '
                 'Placing schematic air can erase existing builds. Test a disposable world copy; a non-air paste does not remove an old grid or its detector. '
                 'Kill and collection mechanisms are not supplied. '
                 'Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom.\n\n')
    if anchored:
        label = label.replace(f'Stand on the supplied white control platform at {x + 0.5}, {y}, {z + 0.5}. ',
                              f'The original Mob AFK position is {x + 0.5}, {y}, {z + 0.5}, on the added white support. First use the separate original grid control platform at {gx + 873.5}, {gy + 7}, {gz + 279.5}. ')
        label = label.replace('Allow two natural autosaves to synchronize.', 'Then return to the Mob AFK position and allow three natural autosaves to synchronize. The start lever is not at AFK; access/travel between these positions is not supplied.')
    if bullet:
        label += f'Original grid portal strip: X={gx + 876}, Y={gy + 7}, Z={gz + 278}..{gz + 280}. Verify all three portal blocks remain after import; preserve the sliced shape and captured circuit states.\n\n'
    if any(not 0 <= m[1] <= 255 for m in marks):
        raise ValueError('Generated component at detector route lies outside the 1.12 build height')
    if extra_name == 'Village schematic:':
        label += 'The Iron component includes 300 adults in separate cells and 24 wooden doors; see the plan for the count threshold and village conditions.\n\n'
    if entities:
        label += ('The schematic contains 300 adult villagers in separate glass cells. Some importers discard entities; WorldEdit 6.1 cannot load them from legacy schematics. '
                  'If they are missing, use these commands once each or bring villagers manually:\n')
        for entity in entities:
            ex, ey, ez = (value + delta for value, delta in zip(entity['Pos'][1][1], low))
            label += f'/summon minecraft:villager {ex:g} {ey:g} {ez:g} {{Age:0}}\n'
        label += '\n'
    if mob_attempts:
        label = label.replace('Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom.', 'Green concrete marks modeled mob spawn floors. Mob body volumes are air; clear the listed species-specific headroom before a non-air paste.')
        label += (f'Mob roof bounds: {roof_min[0]}, {roof_y}, {roof_min[1]} to {roof_max[0]}, {roof_y}, {roof_max[1]}. Opaque bottom stone slabs, half=bottom; no roof-top spawning.\n'
                  f'Mob clearance: {headroom} blocks high, {radius*2+1} x {radius*2+1} horizontal cells at each reported spawn block. Clear these volumes and any old glass guards before a non-air paste.\n'
                  f'Sampled column highest opaque block: {control[1]}; heightmap={control[1]+1}; rounded Y bound={int(bound.group(1))}. Roof opacity is included below this control. Verify daytime light after placement.\n\n')
        label += (f'Roof interior clearance: X={roof_min[0]}..{roof_max[0]}, Y={spawn_y-1}..{roof_y-1}, Z={roof_min[1]}..{roof_max[1]}, except the listed green floors. Keep all other cells air; spawn-proof any existing terrain below the roof shadow. No terrain is removed by export.\n\n')
    if control:
        label += f'Height control block (stone): {control[0]}, {control[1]}, {control[2]}. Glass above it prevents spawning without changing the heightmap; keep the rest of the column clear and verify the heightmap after construction.\n\n'
    plan = re.sub(r'^Connected CLI output:.*\n?', '', plan, flags=re.M)
    plan = plan.replace('bullet-hopper-grid.schematic', 'included in combined schematic')
    plan = plan.replace('xcom-original-grid.schematic', 'included in combined schematic')
    plan = plan.replace('tile-tick-grid.schematic', 'included in combined schematic')
    plan = plan.replace('autosave-detector.schematic', 'included in combined schematic')
    plan = plan.replace('golem-village.schematic', 'included in combined schematic')
    plan = plan.replace('portal-platform.schematic', 'included in combined schematic')
    plan = plan.replace('Grid schematic:', 'Grid component within combined schematic:')
    plan = plan.replace('Village schematic:', 'Village component within combined schematic:')
    plan = plan.replace('Portal-platform schematic:', 'Portal component within combined schematic:')
    plan = plan.replace('Portal-array schematic:', 'Portal component within combined schematic:')
    plan = plan.replace('Autosave detector schematic:', 'Autosave detector component within combined schematic:')
    return write_nbt(root), label + plan
