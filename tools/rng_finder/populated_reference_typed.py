"""Compact P01 evidence. Digests preserve order, not reconstructible per-read history."""
from collections import Counter
from typed_storage import CanonicalStream, header as storage_header
import hashlib
import io
import json
from pathlib import Path
import struct

import populated_reference_v3 as prior

CAPS = dict(prior.CAPS, dependencies=16_000_000, writes=2_000_000, callbacks=131072, binary_bytes=768 * 1024**2)
PROFILE = prior.PROFILE
snapshot = prior.snapshot
side_effects = prior.side_effects
canonical_entities = prior.canonical_entities


class Reader(prior.Reader):
    def text(self):
        size = self.count(1024 * 1024)
        raw = self.take(size)
        value = raw.decode('utf-8')
        if value.encode('utf-8') != raw:
            raise ValueError('Noncanonical UTF-8')
        return value

    def value(self):
        tag, = self.unpack('B')
        value = self.text()
        expected = (0 if value == 'null' else 1 if value in ('true', 'false') else
                    2 if _integers(value, 0) else 3 if _integers(value, 2) else
                    4 if value.startswith('minecraft:') else 5)
        if tag != expected:
            raise ValueError('Noncanonical compact value tag')
        return value


def _integers(value, commas):
    parts = value.split(',')
    return len(parts) == commas + 1 and all(p.lstrip('-').isascii() and
           p.lstrip('-').isdigit() and not p.startswith('--') for p in parts)


def trace_file(path, target_columns=None, *, stream=None):
    diagnostic = dict(retained_index=0, sequence=None, token=None, kind=None)
    try:
        return _trace_file(path, target_columns, stream=stream, diagnostic=diagnostic)
    except ValueError as error:
        raise ValueError(str(error) + ' [context=' + json.dumps(diagnostic, sort_keys=True)[:600] + ']') from error


def _trace_file(path, target_columns=None, *, stream=None, diagnostic):
    if Path(path).stat().st_size > 512 * 1024**2:
        raise ValueError('Compact trace byte cap')
    r = Reader.__new__(Reader)
    r.stream = CanonicalStream(path) if stream is None else stream
    if r.unpack('I') != (0x50304302,):
        raise ValueError('Wrong compact schema')
    stack, kept_counts = [], Counter()
    boundary_digest, boundary_count = hashlib.sha256(), 0
    last_sequence = 0
    previous = None
    reconstructed_ordered = hashlib.sha256()
    all_records_retained = True
    writes, cross, owner_facts = {}, 0, []
    initial, final = None, None
    while True:
        marker, = r.unpack('B')
        size = r.count(512 * 1024**2)
        body = Reader(r.take(size))
        if marker == 127:
            sequence, = body.unpack('q')
            ordered, partition = body.take(32).hex(), body.take(32).hex()
            counts = {}
            for _ in range(body.count(4096)):
                name, count = body.text(), body.unpack('q')[0]
                if name in counts or count < 0:
                    raise ValueError('Invalid compact count')
                counts[name] = count
            frontier = {}
            frontier_rows = 0
            for _ in range(body.count(4096)):
                name = body.text()
                row_count = body.count(65536 - frontier_rows)
                frontier_rows += row_count
                items = [body.text() for _ in range(row_count)]
                if name in frontier or items != sorted(set(items)):
                    raise ValueError('Invalid compact frontier')
                frontier[name] = items
            body.end()
            if sequence == last_sequence and partition != hashlib.sha256().hexdigest():
                raise ValueError('Invalid empty terminal partition digest')
            if all_records_retained and sequence == last_sequence and ordered != reconstructed_ordered.hexdigest():
                raise ValueError('Reconstructible ordered digest mismatch')
            if stack or sequence < last_sequence or sum(counts.values()) != sequence:
                raise ValueError('Incomplete compact stack/counts')
            if initial is None or final is None:
                raise ValueError('Missing compact World.rand context')
            for name, count in kept_counts.items():
                if counts.get(name) != count:
                    raise ValueError('Retained semantic count mismatch')
            break
        if marker != 1:
            raise ValueError('Unknown compact record marker')
        partition = r.take(32).hex()
        event, sequence, token, parent, semantic_parent = body.unpack('B4q')
        name = body.text()
        values = [body.value() for _ in range(body.count(16))]
        body.end()
        diagnostic.update(retained_index=diagnostic['retained_index'] + 1, sequence=sequence, token=token, kind=name[:160], event=event, parent=parent, semantic_parent=semantic_parent)
        if sequence <= last_sequence:
            raise ValueError('Compact event order')
        adjacent = sequence == last_sequence + 1
        canonical_record = struct.pack('>i', size) + body.stream.getvalue()
        if adjacent and partition != hashlib.sha256(canonical_record).hexdigest():
            raise ValueError('Reconstructible partition digest mismatch')
        all_records_retained &= adjacent
        reconstructed_ordered.update(canonical_record)
        if event in (5, 6, 7):
            if len(values) != 3 or values[1] not in ('true', 'false'):
                raise ValueError('Invalid World.rand checkpoint fields/boolean')
            if not 0 <= int(values[0]) < 1 << 48 or not -(1 << 63) <= int(values[2]) < 1 << 63:
                raise ValueError('Invalid World.rand checkpoint state')
            if event == 6:
                if name != 'checkpoint' or not adjacent or previous is None or previous[0] not in (1, 2) or (token, parent, semantic_parent) != previous[1:]:
                    raise ValueError('Invalid checkpoint boundary context')
            elif name != 'world-context' or (token, parent, semantic_parent) != (0, 0, 0):
                raise ValueError('Invalid World.rand context identity')
        previous = (event, token, parent, semantic_parent)
        last_sequence = sequence
        base = name.split('#', 1)[0]
        kept_counts[f'{event}:{name}'] += 1
        if event == 1:
            if token <= 0 or parent >= token or semantic_parent != (stack[-1][0] if stack else 0):
                raise ValueError('Compact semantic parent')
            stack.append((token, name, values, parent, semantic_parent))
            if len(stack) > CAPS['depth']:
                raise ValueError('Compact depth cap')
        elif event in (2, 3):
            if not stack or (token, name, parent, semantic_parent) != (stack[-1][0], stack[-1][1], stack[-1][3], stack[-1][4]):
                raise ValueError('Compact semantic return')
            frame = stack.pop()
            if event == 3:
                raise ValueError('Native exception in compact reference')
            if base == 'write' and values[0] != 'null':
                args = frame[2]
                x, y, z = map(int, args[0].split(','))
                anchor = next((row[2] for row in reversed(stack) if row[1].split('#', 1)[0] == 'populate'), None)
                if anchor and args[1] != values[0]:
                    cross += (x // 16, z // 16) != tuple(map(int, anchor))
                if target_columns is not None and (x // 16, z // 16) in target_columns and 0 <= y < 256:
                    previous_write = writes.get((x, y, z))
                    overlapping_write = any(row[1].split('#', 1)[0] == 'write' and row[2][0] == args[0] for row in stack)
                    if not overlapping_write and previous_write is not None and token > previous_write[0] and values[0] != previous_write[1]:
                        raise ValueError('Sequential write prior state conflicts with preceding successful write')
                    if previous_write is None or token > previous_write[0]:
                        writes[x, y, z] = token, args[1]
        elif event in (5, 7):
            value = (int(values[0]), values[1] == 'true', int(values[2]))
            if not 0 <= value[0] < 1 << 48:
                raise ValueError('Invalid compact World.rand state')
            if event == 5:
                if initial is not None:
                    raise ValueError('Duplicate initial context')
                initial = value
            else:
                if final is not None:
                    raise ValueError('Duplicate final context')
                final = value
        elif event == 8:
            if token != len(owner_facts) + 1 or not 0 <= int(values[0]) < 1 << 48 or not values[1].startswith('net.minecraft.entity.'):
                raise ValueError('Invalid compact Entity.rand owner')
            owner_facts.append(dict(ordinal=token, internal_state=int(values[0]), owner_type=values[1],
                                    parent_event=parent, semantic_parent=semantic_parent))
        elif event != 6:
            raise ValueError('Unknown compact semantic event')
        boundary_digest.update(struct.pack('>i', size))
        boundary_digest.update(body.stream.getvalue())
        boundary_digest.update(bytes.fromhex(partition))
        boundary_count += 1
    r.end()
    totals = Counter()
    for name, count in counts.items():
        if name.startswith('1:'):
            kind = name[2:].split('#', 1)[0]
            category = ('dependencies' if kind.startswith('dependency') else 'writes' if kind == 'write' else
                        'populations' if kind == 'populate' else 'callbacks' if kind.startswith('callback') else None)
            if category:
                totals[category] += count
    for category, limit in [('dependencies', 'dependencies'), ('writes', 'writes'), ('populations', 'full_population'), ('callbacks', 'callbacks')]:
        if totals[category] > CAPS[limit]:
            raise ValueError('Compact native counter cap')
    return dict(sha256=r.stream.digest.hexdigest(), ordered_sha256=ordered,
                terminal_partition_sha256=partition, ordered_independently_reconstructed=all_records_retained and sequence == last_sequence, counts=counts, totals=dict(totals),
                boundary_sha256=boundary_digest.hexdigest(), boundary_count=boundary_count, frontier=frontier, initial_world_random=initial,
                final_world_random=final, entity_context_policy='P01/entity-java-random/v1',
                entity_context_owner_facts=owner_facts, last_target_writes=writes, cross_anchor_writes=cross)


def validate(directory):
    directory = Path(directory)
    names = ('snapshot.bin', 'trace.bin', 'side-effects.bin')
    if sum((directory / n).stat().st_size for n in names) > CAPS['binary_bytes']:
        raise ValueError('Aggregate population output cap')
    snapshot_raw = (directory / names[0]).read_bytes()
    captured = snapshot(snapshot_raw)
    trace_stream = CanonicalStream(directory / names[1])
    side_raw = (directory / names[2]).read_bytes()
    targets = {(x, z) for phase, x, z in captured['columns'] if phase == 2}
    result = dict(snapshot=captured, trace=trace_file(directory / names[1], targets, stream=trace_stream),
                  side_effects=side_effects(side_raw))
    palette = trace_stream.evidence['palette_raw']
    if snapshot_raw[:len(palette)] != palette:
        raise ValueError('Runtime native palette differs from frozen storage palette')
    result['input_sha256'] = dict(zip(names, (hashlib.sha256(snapshot_raw).hexdigest(),
        trace_stream.evidence['physical_sha256'], hashlib.sha256(side_raw).hexdigest())))
    writes = result['trace'].pop('last_target_writes')
    for (x, y, z), (_, state) in writes.items():
        column = captured['columns'][2, x // 16, z // 16]
        cell = (y << 8) | ((z & 15) << 4) | (x & 15)
        if captured['palette'][column['states'][cell]]['state'] != state:
            raise ValueError('Final native cell disagrees with final effective write')
    changed = 0
    for x, z in targets:
        before, after = captured['columns'][1, x, z], captured['columns'][2, x, z]
        for cell, (a, b) in enumerate(zip(before['states'], after['states'])):
            if a != b:
                coordinate = x * 16 + (cell & 15), cell >> 8, z * 16 + ((cell >> 4) & 15)
                if coordinate not in writes:
                    raise ValueError('Changed target cell lacks native write evidence')
                changed += 1
    result['trace']['changed_target_cells_proven'] = changed
    if not changed or not result['trace']['cross_anchor_writes']:
        raise ValueError('Required population/cross-anchor positive coverage absent; no retry')
    return result


def compare(reference, candidate):
    a, b = validate(reference), validate(candidate)
    return compare_validated(a, b)


def compare_validated(a, b):
    if a['snapshot'] != b['snapshot'] or a['trace'] != b['trace']:
        raise ValueError('Compact arrays/boundaries/digests/counts/frontier/write/context mismatch')
    left, excluded_a = canonical_entities(a['side_effects'])
    right, excluded_b = canonical_entities(b['side_effects'])
    if left != right:
        raise ValueError('Compact native side-effect mismatch')
    return dict(match=True, trace_sha256=a['trace']['sha256'], changed_cells=a['snapshot']['changed_cells'],
                excluded_uuid_fields=dict(reference=excluded_a, candidate=excluded_b),
                target_influence_closed=False, cleanup_ready=False, rng_sync_proven=False)
