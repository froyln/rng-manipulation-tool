"""Decode and compare real P01 population output; never simulate generation."""
from array import array
from collections import Counter
import hashlib
import io
import json
from pathlib import Path
import struct
import sys

PROFILE = 'official-server-populated-reference-p01-v1'
CAPS = dict(target_chunks=64, loaded_chunks=512, full_population=512,
            callbacks=4096, depth=256, dependencies=4_000_000, writes=1_000_000,
            binary_bytes=128 * 1024**2, side_effect_bytes=16 * 1024**2)


class Reader:
    def __init__(self, data):
        self.stream = io.BytesIO(data)

    def take(self, size):
        raw = self.stream.read(size)
        if len(raw) != size:
            raise ValueError('Truncated populated-reference output')
        return raw

    def unpack(self, fmt):
        return struct.unpack('>' + fmt, self.take(struct.calcsize('>' + fmt)))

    def text(self):
        size, = self.unpack('H')
        # Protocol strings are canonical registry names, coordinates, or source identifiers.
        return self.take(size).decode('ascii')

    def count(self, maximum):
        value, = self.unpack('i')
        if not 0 <= value <= maximum:
            raise ValueError('Populated-reference count cap')
        return value

    def end(self):
        if self.stream.read(1):
            raise ValueError('Trailing populated-reference output')


def snapshot(raw):
    if len(raw) > CAPS['binary_bytes']:
        raise ValueError('Populated snapshot byte cap')
    r = Reader(raw)
    if r.unpack('I') != (0x50305301,):
        raise ValueError('Wrong populated snapshot protocol')
    palette = []
    for _ in range(r.count(65535)):
        name = r.text()
        block, tick = r.unpack('i?')
        if not 0 <= block <= 4095 or palette and name <= palette[-1]['state']:
            raise ValueError('Invalid populated palette')
        palette.append(dict(state=name, block_id=block, tick_randomly=tick))
    if not palette:
        raise ValueError('Empty populated palette')
    columns = {}
    while True:
        kind, = r.unpack('B')
        if kind == 127:
            break
        if kind not in (1, 2):
            raise ValueError('Invalid snapshot phase')
        x, z, populated, light = r.unpack('ii??')
        key = (kind, x, z)
        if key in columns or len(columns) >= CAPS['target_chunks'] * 2:
            raise ValueError('Duplicate/overlarge target snapshot')
        states = array('H')
        states.frombytes(r.take(65536 * 2))
        if sys.byteorder == 'little':
            states.byteswap()
        if max(states) >= len(palette):
            raise ValueError('Snapshot palette index out of range')
        biomes = r.take(256)
        heights = r.unpack('256i')
        if any(h < 0 or h > 256 for h in heights):
            raise ValueError('Invalid native heightmap')
        lights = []
        for _ in range(16):
            present, = r.unpack('?')
            lights.append(r.take(4096) if present else None)
        columns[key] = dict(states=states, biomes=biomes, heights=heights,
                            lights=lights, populated=populated, light_populated=light)
    r.end()
    initial = {(x, z) for phase, x, z in columns if phase == 1}
    final = {(x, z) for phase, x, z in columns if phase == 2}
    if not final or final != initial:
        raise ValueError('Missing native pre/final target pairs')
    if any(not columns[(2, x, z)]['populated'] for x, z in final):
        raise ValueError('Target native population incomplete')
    changed = sum(sum(a != b for a, b in zip(columns[(1, x, z)]['states'], columns[(2, x, z)]['states'])) for x, z in final)
    return dict(palette=palette, columns=columns, changed_cells=changed)


def trace(raw, target_columns=None):
    if len(raw) > CAPS['binary_bytes']:
        raise ValueError('Trace byte cap')
    r = Reader(raw)
    if r.unpack('I') != (0x50303102,):
        raise ValueError('Wrong population trace protocol')
    digest, stack = hashlib.sha256(), []
    totals = Counter()
    cross = 0
    last_token = 0
    provenance, context, final_context = [], None, None
    last_writes = {}
    owner_facts = []

    while True:
        event_start = r.stream.tell()
        kind, = r.unpack('B')
        if kind == 127:
            summary = r.unpack('5q')
            expected = (last_token, totals['dependencies'], totals['writes'], totals['populations'], totals['callbacks'])
            if stack or summary != expected or context is None or final_context is None:
                raise ValueError('Incomplete native trace/summary/context')
            break
        if kind == 4:
            provenance.append((r.text(), r.text(), r.text()))
            continue
        if kind in (5, 7):
            value = r.unpack('q?d')
            if not 0 <= value[0] < (1 << 48):
                raise ValueError('Invalid World.rand context state')
            if kind == 5:
                if context is not None:
                    raise ValueError('Duplicate World.rand checkpoint')
                context = value
            else:
                if final_context is not None:
                    raise ValueError('Duplicate final World.rand checkpoint')
                final_context = value
        elif kind == 8:
            ordinal, state = r.unpack('qq')
            owner = r.text()
            totals['entity_contexts'] += 1
            if ordinal != totals['entity_contexts'] or not 0 <= state < (1 << 48):
                raise ValueError('Invalid auxiliary entity context')
            if not owner.startswith('net.minecraft.entity.'):
                raise ValueError('Invalid canonical Entity.rand owner type')
            anchor = next((row[2] for row in reversed(stack) if row[1] == 'populate'), None)
            owner_facts.append(dict(ordinal=ordinal, internal_state=state, owner_type=owner,
                                    parent_event=stack[-1][0] if stack else 0,
                                    population_anchor=anchor))
        elif kind == 1:
            token, parent = r.unpack('qq')
            name = r.text()
            size, = r.unpack('H')
            if size > 16:
                raise ValueError('Native argument bound')
            args = [r.text() for _ in range(size)]
            if token != last_token + 1 or parent != (stack[-1][0] if stack else 0):
                raise ValueError('Native callback parent/order mismatch')
            last_token = token
            if name.startswith('dependency'):
                totals['dependencies'] += 1
            elif name == 'write':
                totals['writes'] += 1
            elif name == 'populate':
                totals['populations'] += 1
            elif name.startswith('callback'):
                totals['callbacks'] += 1
            stack.append((token, name, args))
            if len(stack) > CAPS['depth']:
                raise ValueError('Native callback depth cap')
        elif kind in (2, 3):
            token, = r.unpack('q')
            result = r.text()
            if not stack or stack[-1][0] != token:
                raise ValueError('Native callback return order mismatch')
            _, name, args = stack.pop()
            if kind == 2 and name == 'write' and result != 'null':
                anchor = next((row[2] for row in reversed(stack) if row[1] == 'populate'), None)
                position = args[0].split(',')
                if anchor and len(position) == 3 and args[1] != result:
                    x, _, z = map(int, position)
                    cross += (x // 16, z // 16) != tuple(map(int, anchor))
                if len(position) == 3 and target_columns is not None:
                    cell = tuple(map(int, position))
                    x, y, z = cell
                    if (x // 16, z // 16) in target_columns and 0 <= y < 256:
                        previous = last_writes.get(cell)
                        if previous is None or token > previous[0]:
                            last_writes[cell] = (token, args[1])
        else:
            raise ValueError('Unknown native trace event')
        digest.update(raw[event_start:r.stream.tell()])
    r.end()
    for key, limit in [('dependencies', 'dependencies'), ('writes', 'writes'), ('populations', 'full_population'), ('callbacks', 'callbacks')]:
        if totals[key] > CAPS[limit]:
            raise ValueError('Native trace resource cap')
    return dict(sha256=digest.hexdigest(), counts=dict(totals), cross_anchor_writes=cross,
                initial_world_random=context, final_world_random=final_context, provenance=provenance,
                last_target_writes=last_writes, entity_context_policy='P01/entity-java-random/v1',
                entity_context_owner_facts=owner_facts)


def _nbt(r, depth=0):
    if depth > 64:
        raise ValueError('Side-effect NBT depth cap')
    kind, = r.unpack('B')
    if kind == 10:
        values = {}
        for _ in range(r.count(100000)):
            name = r.text()
            if name in values:
                raise ValueError('Duplicate native NBT key')
            values[name] = _nbt(r, depth + 1)
        return kind, values
    if kind == 9:
        return kind, [_nbt(r, depth + 1) for _ in range(r.count(100000))]
    if not 0 <= kind <= 12:
        raise ValueError('Unknown NBT type')
    return kind, r.take(r.count(CAPS['side_effect_bytes'])).hex()


def side_effects(raw):
    if len(raw) > CAPS['side_effect_bytes']:
        raise ValueError('Side-effect byte cap')
    r = Reader(raw)
    if r.unpack('I') != (0x50304E01,):
        raise ValueError('Wrong side-effect protocol')
    total_time, world_time, rain, thunder, difficulty = r.unpack('qq??i')
    rules = _nbt(r)
    entities = [(r.text(), _nbt(r)) for _ in range(r.count(100000))]
    chunks = []
    for _ in range(r.count(CAPS['loaded_chunks'])):
        coordinate = r.text()
        chunks.append((coordinate, [(r.text(), _nbt(r)) for _ in range(r.count(100000))]))
    ticks = [(r.text(), *r.unpack('iqi')) for _ in range(r.count(1000000))]
    structures = [(r.text(), _nbt(r)) for _ in range(r.count(100000))]
    r.end()
    return dict(entities=entities, chunks=chunks, ticks=ticks, structures=structures,
                metadata=dict(total_time=total_time, world_time=world_time, raining=rain,
                              thundering=thunder, difficulty=difficulty, gamerules=rules))


def canonical_entities(data):
    """Only UUID fields: retain exact excluded values and paths in the diff record."""
    # Entity.writeToNBT writes UUIDMost/UUIDLeast; SharedMonsterAttributes writes
    # modifier UUIDs. Neither affects synchronous population block work; no entity tick runs.
    result = json.loads(json.dumps(data))
    excluded = []
    for index, (name, tag) in enumerate(result['entities']):
        compound = tag[1]
        for key in ('UUIDMost', 'UUIDLeast'):
            if key in compound:
                excluded.append((index, key, compound.pop(key)))
        attributes = compound.get('Attributes')
        if attributes and attributes[0] == 9:
            for ai, attribute in enumerate(attributes[1]):
                modifiers = attribute[1].get('Modifiers') if attribute[0] == 10 else None
                if modifiers and modifiers[0] == 9:
                    for mi, modifier in enumerate(modifiers[1]):
                        if modifier[0] == 10:
                            for key in ('UUIDMost', 'UUIDLeast'):
                                if key in modifier[1]:
                                    excluded.append((index, f'Attributes/{ai}/Modifiers/{mi}/{key}', modifier[1].pop(key)))
    return result, excluded


def validate(directory):
    directory = Path(directory)
    names = ('snapshot.bin', 'trace.bin', 'side-effects.bin')
    if sum((directory / n).stat().st_size for n in names) > CAPS['binary_bytes']:
        raise ValueError('Aggregate population output cap')
    captured = snapshot((directory / names[0]).read_bytes())
    targets = {(x, z) for phase, x, z in captured['columns'] if phase == 2}
    result = dict(snapshot=captured,
                  trace=trace((directory / names[1]).read_bytes(), targets),
                  side_effects=side_effects((directory / names[2]).read_bytes()))
    writes = result['trace'].pop('last_target_writes')
    for (x, y, z), (_, state) in writes.items():
        column = captured['columns'][(2, x // 16, z // 16)]
        cell = (y << 8) | ((z & 15) << 4) | (x & 15)
        if captured['palette'][column['states'][cell]]['state'] != state:
            raise ValueError('Final native cell disagrees with final effective write')
    changed_proven = 0
    for x, z in targets:
        before, after = captured['columns'][(1, x, z)], captured['columns'][(2, x, z)]
        for cell, (a, b) in enumerate(zip(before['states'], after['states'])):
            if a != b:
                coordinate = (x * 16 + (cell & 15), cell >> 8, z * 16 + ((cell >> 4) & 15))
                if coordinate not in writes:
                    raise ValueError('Changed target cell lacks a native write callback')
                changed_proven += 1
    result['trace']['changed_target_cells_proven'] = changed_proven
    if not result['snapshot']['changed_cells'] or not result['trace']['cross_anchor_writes']:
        raise ValueError('Required decoration/cross-anchor positive coverage absent; no retry')
    return result


def compare(reference, candidate):
    a, b = validate(reference), validate(candidate)
    if a['snapshot'] != b['snapshot']:
        raise ValueError('Native per-cell/state/tick/biome/height/light/flag mismatch')
    if a['trace']['sha256'] != b['trace']['sha256']:
        raise ValueError('Native ordered callback/dependency/write/context mismatch')
    left, excluded_a = canonical_entities(a['side_effects'])
    right, excluded_b = canonical_entities(b['side_effects'])
    if left != right:
        raise ValueError('Native entity/block-entity/scheduled-tick/structure mismatch')
    return dict(match=True, changed_cells=a['snapshot']['changed_cells'],
                cross_anchor_writes=a['trace']['cross_anchor_writes'],
                trace_sha256=a['trace']['sha256'], excluded_uuid_fields=dict(reference=excluded_a, candidate=excluded_b),
                target_influence_closed=False, cleanup_ready=False, rng_sync_proven=False)
