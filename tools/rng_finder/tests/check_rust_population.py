"""Compare synthetic population evidence with the Python reference."""

import json
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest

from check_rust_snapshot import WORKER, encode_column, encode_snapshot, populated_reference_v3


def text(value):
    raw = value.encode('ascii')
    return struct.pack('>H', len(raw)) + raw


def enter(token, parent, name, *args):
    return (struct.pack('>Bqq', 1, token, parent) + text(name) +
            struct.pack('>H', len(args)) + b''.join(map(text, args)))


def returned(token, result):
    return struct.pack('>Bq', 2, token) + text(result)


def trace(*, state='minecraft:leaves', position='-1,1,2', initial_random=123):
    events = struct.pack('>Bq?d', 5, initial_random, False, 0)
    events += enter(1, 0, 'populate', '0', '0')
    if position is None:
        last_token, writes = 1, 0
    else:
        events += enter(2, 1, 'write', position, state)
        events += returned(2, 'minecraft:air')
        last_token, writes = 2, 1
    events += returned(1, 'complete')
    events += struct.pack('>Bq?d', 7, 456, False, 0)
    return struct.pack('>I', 0x50303102) + events + struct.pack(
        '>B5q', 127, last_token, 0, writes, 1, 0,
    )


def nbt_compound(fields):
    return struct.pack('>Bi', 10, len(fields)) + b''.join(
        text(name) + tag for name, tag in fields.items()
    )


def nbt_list(*items):
    return struct.pack('>Bi', 9, len(items)) + b''.join(items)


def nbt_long(value):
    return struct.pack('>Biq', 4, 8, value)


def side_effects(*, raining=False, uuid_most=10, modifier_uuid=20, owner_uuid=30):
    modifier = nbt_compound({'UUIDLeast': nbt_long(modifier_uuid)})
    attribute = nbt_compound({'Modifiers': nbt_list(modifier)})
    entity = nbt_compound({
        'UUIDMost': nbt_long(uuid_most),
        'Attributes': nbt_list(attribute),
        'OwnerUUID': nbt_long(owner_uuid),
    })
    return (struct.pack('>Iqq??i', 0x50304E01, 123, 456, raining, False, 2) +
            nbt_compound({}) + struct.pack('>i', 1) + text('minecraft:wolf') + entity +
            struct.pack('>3i', 0, 0, 0))


def evidence(directory, *, snapshot_height=3, trace_options=None, side_options=None):
    directory.mkdir()
    columns = [
        encode_column(1, -1, 0),
        encode_column(2, -1, 0, (((15, 1, 2), 4),), height=snapshot_height),
    ]
    (directory / 'snapshot.bin').write_bytes(encode_snapshot(columns))
    (directory / 'trace.bin').write_bytes(trace(**(trace_options or {})))
    (directory / 'side-effects.bin').write_bytes(side_effects(**(side_options or {})))


class PopulationTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.reference = self.directory / 'reference'
        self.candidate = self.directory / 'candidate'
        evidence(self.reference)

    def inspect_rust(self):
        request = dict(format='compare', reference=str(self.reference), candidate=str(self.candidate))
        return subprocess.run([WORKER], input=json.dumps(request) + '\n',
                              text=True, capture_output=True, timeout=30, check=False)

    def reject(self, expected):
        with self.assertRaisesRegex(ValueError, expected):
            populated_reference_v3.compare(self.reference, self.candidate)
        rust = self.inspect_rust()
        self.assertNotEqual(rust.returncode, 0, rust.stdout)
        self.assertEqual(rust.stdout, '')
        self.assertRegex(rust.stderr, expected)

    def test_matches_with_exact_uuid_exclusion_paths_and_values(self):
        evidence(self.candidate, side_options=dict(uuid_most=11, modifier_uuid=21))
        python = populated_reference_v3.compare(self.reference, self.candidate)
        rust = self.inspect_rust()
        self.assertEqual(rust.returncode, 0, rust.stderr)
        result = json.loads(rust.stdout)
        self.assertEqual(result, json.loads(json.dumps(dict(python, receipt_verified=False))))
        self.assertEqual(result['changed_cells'], 1)
        self.assertEqual(result['cross_anchor_writes'], 1)
        self.assertEqual(result['excluded_uuid_fields'], {
            'reference': [
                [0, 'UUIDMost', [4, '000000000000000a']],
                [0, 'Attributes/0/Modifiers/0/UUIDLeast', [4, '0000000000000014']],
            ],
            'candidate': [
                [0, 'UUIDMost', [4, '000000000000000b']],
                [0, 'Attributes/0/Modifiers/0/UUIDLeast', [4, '0000000000000015']],
            ],
        })

    def test_rejects_changed_cell_without_native_write(self):
        evidence(self.candidate, trace_options=dict(position=None))
        self.reject('Changed target cell lacks a native write callback')

    def test_rejects_final_cell_that_disagrees_with_write(self):
        evidence(self.candidate, trace_options=dict(state='minecraft:wheat[age=1]'))
        self.reject('Final native cell disagrees with final effective write')

    def test_rejects_changed_snapshot_metadata(self):
        evidence(self.candidate, snapshot_height=4)
        self.reject('Native per-cell/state/tick/biome/height/light/flag mismatch')

    def test_rejects_changed_trace_context(self):
        evidence(self.candidate, trace_options=dict(initial_random=124))
        self.reject('Native ordered callback/dependency/write/context mismatch')

    def test_rejects_changed_world_metadata(self):
        evidence(self.candidate, side_options=dict(raining=True))
        self.reject('Native entity/block-entity/scheduled-tick/structure mismatch')

    def test_rejects_changed_entity_data_outside_uuid_exclusions(self):
        evidence(self.candidate, side_options=dict(owner_uuid=31))
        self.reject('Native entity/block-entity/scheduled-tick/structure mismatch')


if __name__ == '__main__':
    unittest.main()
