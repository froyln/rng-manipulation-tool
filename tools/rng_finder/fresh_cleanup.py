"""Predicted base-generation inventory shared by Iron and Overworld Pigman plans.

Population and world history are deliberately unknown. Nothing here edits a world
or establishes a complete normal-world RNG-consumer inventory.
"""
from collections import Counter
from functools import lru_cache
import hashlib
import json
import math
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile

from combine import read_nbt
import terrain_scan

PINNED_RUNTIME = '7759cd230d653a03afa13dbd9e45eabf635c4720465439ffc3b9151192c2e8c6'
DOMAIN = dict(version='1.12.2', generator='DEFAULT', dimension='Overworld',
              generator_options='', structures=True)


def runtime_identity():
    import generated_runtime
    profile = generated_runtime.selected()
    if profile:
        return profile['runtime_sha256'], profile['id']
    binary = Path(terrain_scan._classpath().split(os.pathsep)[0])
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    return digest, 'historical-7759' if digest == PINNED_RUNTIME else 'standalone-local-mcp'


class InputError(ValueError):
    def __init__(self, field, message):
        self.field = field
        super().__init__(message)


def validate(values):
    raw = values.get('seed', '')
    if not isinstance(raw, str) or not re.fullmatch(r'-?(0|[1-9][0-9]*)', raw) or not -(1 << 63) <= int(raw) < (1 << 63):
        raise InputError('seed', 'Enter a numeric world seed from −9223372036854775808 to 9223372036854775807.')
    for key, expected in DOMAIN.items():
        if values.get(key, expected) != expected:
            raise InputError('seed', 'Seed cleanup supports Java 1.12.2, default Overworld terrain, empty generator options and structures enabled.')
    if values.get('mods') or values.get('history', 'unknown') not in ('unknown', 'fresh'):
        raise InputError('seed', 'Modified generation or unknown edits cannot be reconstructed from a seed. Use a saved-block inspection.')
    return int(raw)


def footprint(mode, plan):
    """Y is exclusive; Gold stops below its first portal section, Iron before village tick."""
    if mode == 'Gold':
        rows = [(int(rank), int(x), int(z), bool(target)) for rank, x, z, target in re.findall(
            r'^Tick #(\d+); list index \d+; chunk \((-?\d+), (-?\d+)\)( PORTAL)?$', plan, re.M)]
        target = [row for row in rows if row[3]]
        height = re.search(r'portal blocks: y=(\d+)\.\.(\d+)', plan)
        if len(target) != 1 or not height:
            raise ValueError('Generated cleanup requires the derived Overworld portal tick order; manual trace cleanup is unavailable.')
        rank = target[0][0]
        if [row[0] for row in rows[:rank]] != list(range(1, rank + 1)):
            raise ValueError('Incomplete portal tick prefix.')
        return tuple((x, (int(height[1]) // 16) * 16 if last else 256, z)
                     for _, x, z, last in rows[:rank])
    if mode != 'Iron':
        raise ValueError('Generated cleanup supports Iron and Overworld Pigman only.')
    position = re.search(r'^Player position: (-?[\d.]+), (-?[\d.]+), (-?[\d.]+)', plan, re.M)
    view_match = re.search(r'Server view distance: (\d+)', plan)
    if not position or not view_match:
        raise ValueError('Iron census footprint unknown: explicit player position and server view distance are required; seed cannot supply them.')
    view = int(view_match[1])
    px, _, pz = map(float, position.groups())
    cx, cz = math.floor(px / 16), math.floor(pz / 16)
    # Native PlayerChunkMap ticking predicate uses chunk centers and strict <128².
    return tuple((x, 256, z) for x in range(cx-view, cx+view+1) for z in range(cz-view, cz+view+1)
                 if (x*16+8-px)**2 + (z*16+8-pz)**2 < 16384)


def decode(raw, expected):
    if len(raw) > 64 * 1024 * 1024:
        raise ValueError('Generated inventory incomplete: binary cap.')
    offset = 0
    def take(fmt):
        nonlocal offset
        if offset + struct.calcsize('>' + fmt) > len(raw):
            raise ValueError('Generated inventory incomplete: truncated record.')
        result = struct.unpack_from('>' + fmt, raw, offset)
        offset += struct.calcsize('>' + fmt)
        return result
    if take('i') != (1,):
        raise ValueError('Unknown generated inventory protocol.')
    materials, records, positions = Counter(), [], set()
    for cx, limit, cz in expected:
        if take('iii') != (cx, cz, limit):
            raise ValueError('Generated inventory footprint mismatch.')
        count, = take('i')
        if not 0 <= count <= 65536:
            raise ValueError('Generated inventory incomplete: material count cap.')
        column_states, total = set(), 0
        for _ in range(count):
            state, count = take('ii')
            if not 0 < state <= 65535 or count <= 0 or state in column_states:
                raise ValueError('Generated inventory incomplete: invalid material record.')
            column_states.add(state)
            total += count
            materials[state] += count
        if total > 256 * limit:
            raise ValueError('Generated inventory incomplete: material volume exceeded.')
        count, = take('i')
        if not 0 <= count <= 100000 - len(records):
            raise ValueError('Generated inventory incomplete: direct record cap.')
        for _ in range(count):
            x, y, z, state, ticking = take('iiiiB')
            length, = take('H')
            if length > 4096 or offset + length > len(raw):
                raise ValueError('Generated inventory incomplete: description cap/truncation.')
            description = raw[offset:offset+length].decode('ascii')
            offset += length
            if not (x//16 == cx and z//16 == cz and 0 <= y < limit) or (x,y,z) in positions or state not in column_states or ticking != 1:
                raise ValueError('Generated inventory record outside footprint.')
            positions.add((x,y,z))
            records.append(dict(position=[x,y,z], legacy_state=state, block_id=state//16,
                                metadata=state%16, tick_randomly=bool(ticking), state=description))
    if offset != len(raw):
        raise ValueError('Trailing generated inventory data.')
    return dict(materials=dict(sorted(materials.items())), records=records)


def generated(seed, chunks, runtime_digest):
    import generated_runtime
    profile = generated_runtime.selected()
    if profile:
        if runtime_digest != profile['runtime_sha256']:
            raise ValueError('Generated cleanup profile/runtime mismatch.')
        return _generated_registered(seed, chunks, runtime_digest, profile['profile_sha256'])
    cp = terrain_scan.prepare_scanner()
    if hashlib.sha256(Path(cp.split(os.pathsep)[0]).read_bytes()).hexdigest() != runtime_digest:
        raise ValueError('Generated cleanup runtime identity changed; inspect and register it before use.')
    return _generated_legacy(seed, chunks, runtime_digest, cp)


@lru_cache(maxsize=2)
def _generated_registered(seed, chunks, runtime_digest, profile_sha256):
    import generated_runtime
    profile = generated_runtime.selected()
    if not profile or profile['runtime_sha256'] != runtime_digest or profile['profile_sha256'] != profile_sha256:
        raise ValueError('Generated cleanup registration changed before execution.')
    return decode(generated_runtime.inventory(profile, seed, chunks), chunks)


@lru_cache(maxsize=2)
def _generated_legacy(seed, chunks, runtime_digest, cp):
    with tempfile.TemporaryDirectory(prefix='rng-generated-cleanup-') as temporary:
        source, output = Path(temporary)/'chunks.bin', Path(temporary)/'inventory.bin'
        source.write_bytes(b''.join(struct.pack('>iii', *chunk) for chunk in chunks))
        arguments = ['--inventory', str(seed), str(source), str(output)]
        classpath = str(terrain_scan.CLASS_DIR) + os.pathsep + cp
        scanner = terrain_scan._SESSION.get()
        if scanner is not None:
            scanner.execute(classpath, arguments)
        else:
            result = subprocess.run(['java', '-Xmx768m', '-cp', classpath, 'TerrainScan'] + arguments,
                                    text=True, capture_output=True, timeout=120)
            if result.returncode:
                raise RuntimeError('Generated cleanup scan failed: ' + result.stderr[-1800:])
        return decode(output.read_bytes(), chunks)


def annotate(mode, values, schematic, plan):
    seed = validate(values)
    chunks = footprint(mode, plan)
    runtime_digest, profile_id = runtime_identity()
    inventory = generated(seed, chunks, runtime_digest)
    root = read_nbt(schematic)
    corner = tuple(map(int, re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)', plan).groups()))
    w,h,d = [root[key][1] for key in ('Width','Height','Length')]
    removals, exclusions = [], []
    for record in inventory['records']:
        x,y,z = [record['position'][axis]-corner[axis] for axis in range(3)]
        # Protect the complete build volume, including doors, entities, air, light and supports.
        if 0 <= x < w and 0 <= y < h and 0 <= z < d:
            exclusions.append(record)
        elif record['tick_randomly']:
            removals.append(record)
    metadata = dict(schema='generated-cleanup-v1', mode='Overworld Pigman' if mode == 'Gold' else 'Iron',
                    seed=str(seed), domain=DOMAIN, runtime_sha256=runtime_digest, runtime_profile_id=profile_id,
                    source_symbols=['ChunkGeneratorOverworld.generateChunk', 'Block.getTickRandomly', 'WorldServer.updateBlocks', 'BlockPortal.updateTick', 'Village.tick'],
                    rng_boundary='Native generator RNG only; World.rand state, updateLCG and random-tick outcomes are not reconstructed.',
                    inventory_policy='Conservative potential random-tick consumers; the tick flag alone does not prove a World.rand draw.',
                    complete=False, readiness='incomplete; population and history unknown',
                    footprint=[dict(chunk=[cx,cz], y_min=0, y_max_exclusive=limit) for cx,limit,cz in chunks],
                    generated_material_counts=inventory['materials'],
                    direct_random_tick_removals=removals, protected_build_exclusions=exclusions,
                    secondary_fluid_coordinates='not enumerated; use material counts and inspect fluid supplies',
                    secondary_fluid_material_counts={state: count for state, count in inventory['materials'].items() if int(state)//16 in (8,9,10,11)},
                    unknown_operations=['Populate/decorate every footprint chunk; cross-boundary feature and structure writes are unmodeled, with no proved finite halo.',
                                        'Inspect existing edits, growth, scheduled ticks, fluid supply, weather, entities and tile consumers.',
                                        'Resolve protected build overlaps without changing machinery, villager/door/support geometry, lighting, heightmaps or collision.',
                                        'Verify the actual loaded/ticking set, order and post-reset phase before village or portal tick.'])
    report = ('Generated cleanup: INCOMPLETE — predicted default Java 1.12.2 Overworld blocks, not a populated or existing-world inventory.\n'
              f'Predicted random-tick removal positions: {len(removals)}; protected build overlaps: {len(exclusions)}. Secondary fluid coordinates were not enumerated; known generated fluid material counts are included in the inventory.\n'
              'Remove listed growth/fire/decay consumers or replace with inert blocks only after checking light, collision, fluid and support effects. Preserve all build geometry and villagers.\n'
              'Decoration and history are unknown across the entire listed footprint. Inspect a saved copy for actual blocks; saved blocks do not prove future RNG consumers absent. No world is edited.\n'
              'This inventory does not establish normal-world operation or replace the calculator’s controlled-world prerequisites.\n'
              'Generated cleanup inventory JSON:\n' + json.dumps(metadata, sort_keys=True, separators=(',', ':')) + '\n\n')
    return schematic, report + plan
