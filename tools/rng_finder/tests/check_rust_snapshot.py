"""Compare unverified synthetic snapshot inspection with the Python reference."""

import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
import populated_cleanup
import populated_farm
import populated_reference_v3
import seed_cleanup

WORKER = Path(os.environ.get('RNG_TEST_SNAPSHOT', TOOL / 'batch/target/debug/inspect-snapshot'))
V1, V2 = 0x50305301, 0x50305302
PALETTE = (
    ('minecraft:air', 0, False),
    ('minecraft:flowing_lava[level=2]', 10, True),
    ('minecraft:flowing_water[level=1]', 8, True),
    ('minecraft:lava[level=0]', 11, False),
    ('minecraft:leaves', 18, True),
    ('minecraft:water[level=0]', 9, False),
    ('minecraft:wheat[age=1]', 59, True),
)
TARGETS = ((-1, 2, 0), (-1, 1, 1))
CORNER = (-2, 0, 2)
DIMENSIONS = (1, 2, 2)


def encode_column(phase, x, z, cells=(), *, populated=None, height=3):
    if populated is None:
        populated = phase == 2
    states = bytearray(65536 * 2)
    for (local_x, y, local_z), state in cells:
        struct.pack_into('>H', states, (y * 256 + local_z * 16 + local_x) * 2, state)
    # Unused metadata still has to round-trip the decoder's bounds and layout.
    light_flag = phase == 2 and populated
    lights = b'\x01' + bytes([0xAB]) * 4096 + bytes(15) if light_flag else bytes(16)
    return (struct.pack('>Bii??', phase, x, z, populated, light_flag) + states +
            bytes(range(256)) + struct.pack('>256i', *([height] * 256)) + lights)


def encode_snapshot(columns, *, version=V1, palette=PALETTE, count=None):
    raw = bytearray(struct.pack('>Ii', version, len(palette)))
    for name, block, tick in palette:
        name = name.encode('ascii')
        raw += struct.pack('>H', len(name)) + name + struct.pack('>i?', block, tick)
    if version == V2:
        raw += struct.pack('>i', len(columns) if count is None else count)
    return bytes(raw) + b''.join(columns) + b'\x7f'


def fixture(format, version):
    final = [encode_column(2, -1, 0, (
        ((15, 0, 2), 2),  # Water seed on the boundary of the loaded column.
        ((14, 0, 2), 5),  # Connected water inside the protected geometry.
        ((14, 1, 3), 6),  # Direct tick consumer inside the protected geometry.
        ((8, 1, 8), 1),
        ((8, 2, 8), 3),   # Connected lava above the target prefix.
        ((4, 2, 5), 4),   # Disconnected tick consumer above the target prefix.
    )), encode_column(2, -1, 1, (((3, 0, 4), 4),))]
    if format == 'reference':
        # Reference snapshots need a preimage for each final column.
        initial = [encode_column(1, -1, 0, (((14, 0, 2), 5),)), encode_column(1, -1, 1)]
        columns = initial + final
    elif version == V2:
        # The context column has no population guarantee and is outside the target set.
        columns = final + [encode_column(2, 0, 0, (((0, 0, 2), 5),), populated=False)]
    else:
        columns = final
    return encode_snapshot(columns, version=version)


def inspect_python(raw, format, targets, corner, dimensions, require_closed, max_cells):
    decoded = (populated_reference_v3.snapshot(raw) if format == 'reference'
               else populated_farm.snapshot(raw, targets))
    binding = dict(producer={'seed': '0'}, farm={'fluid_cell_cap': max_cells})
    if require_closed:
        binding['farm']['fluid_closure'] = 'native-frontier-v1'
    data = populated_cleanup.inventory(0, targets, reference=(binding, {'snapshot': decoded}))
    del data['binding']
    protected = []
    points = set()
    # Match the projection performed by populated_cleanup.annotate without generating artifacts.
    for source, field in (('records', 'direct_random_tick_removals'),
                          ('connected_fluid_replacements', 'connected_fluid_replacements')):
        outside = []
        for record in data.pop(source):
            point = tuple(record['position'])
            if all(0 <= pos - origin < size for pos, origin, size in zip(point, corner, dimensions)):
                protected.append(record)
            else:
                points.add(point)
                outside.append(record)
        data[field] = outside
    data.update(protected_build_exclusions=protected,
                protected_geometry=dict(corner=corner, dimensions=dimensions))
    result = dict(receipt_verified=False, changed_cells=decoded.get('changed_cells'),
                  scope=decoded.get('scope'), inventory=data, points=sorted(points),
                  instructions=seed_cleanup.instructions(data),
                  checklist=populated_cleanup.cleanup_checklist(data))
    return json.loads(json.dumps(result))


def inspect_rust(raw, **request):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'snapshot.bin'
        path.write_bytes(raw)
        return subprocess.run([WORKER], input=json.dumps(dict(request, path=str(path))) + '\n',
                              text=True, capture_output=True, timeout=30, check=False)


class SnapshotTests(unittest.TestCase):
    def request(self, format, **overrides):
        return dict(dict(format=format, targets=TARGETS, corner=CORNER, dimensions=DIMENSIONS,
                         require_closed=False, max_cells=None), **overrides)

    def compare(self, raw, **request):
        result = inspect_rust(raw, **request)
        self.assertEqual(result.returncode, 0, result.stderr)
        actual = json.loads(result.stdout)
        self.assertEqual(actual, inspect_python(raw, **request))
        return actual

    def reject(self, raw, expected, **request):
        with self.assertRaisesRegex(ValueError, expected):
            inspect_python(raw, **request)
        result = inspect_rust(raw, **request)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual(result.stdout, '')
        self.assertRegex(result.stderr, expected)

    def test_reference_v1(self):
        result = self.compare(fixture('reference', V1), **self.request('reference'))
        self.assertEqual(result['changed_cells'], 6)
        self.assertEqual(result['points'], [[-13, 0, 20], [-8, 1, 8], [-8, 2, 8], [-1, 0, 2]])
        groups = result['inventory']['fluid_groups']
        self.assertEqual(groups[1]['missing_face_preimages'], [[0, 0, 2]])
        self.assertEqual(len(result['inventory']['protected_build_exclusions']), 2)

    def test_farm_v1(self):
        raw = fixture('farm', V1)
        result = self.compare(raw, **self.request('farm'))
        self.assertEqual(result['scope'], 'targets-v1')
        self.reject(raw, 'Native fluid frontier left missing face preimages',
                    **self.request('farm', require_closed=True))

    def test_farm_v2_context_and_closure(self):
        result = self.compare(fixture('farm', V2), **self.request('farm', require_closed=True))
        self.assertEqual(result['scope'], 'all-loaded-v2')
        groups = result['inventory']['fluid_groups']
        self.assertTrue(all(group['captured_faces_complete'] for group in groups))
        self.assertIn([0, 0, 2], result['points'])

    def test_empty_prefix(self):
        result = self.compare(fixture('reference', V1),
                              **self.request('reference', targets=((-1, 0, 0),)))
        self.assertEqual(result['points'], [])
        self.assertEqual(result['inventory']['materials'], {})

    def test_malformed_reference(self):
        raw = fixture('reference', V1)
        final = encode_column(2, -1, 0)
        initial = encode_column(1, -1, 0)
        for corrupt, error in (
            (raw[:-2], 'Truncated populated-reference output'),
            (raw + b'\x00', 'Trailing populated-reference output'),
            (encode_snapshot([final]), 'Missing native pre/final target pairs'),
            (encode_snapshot([final, initial, final]), 'Duplicate/overlarge target snapshot'),
            (encode_snapshot([initial, encode_column(2, -1, 0, populated=False)]),
             'Target native population incomplete'),
            (encode_snapshot([encode_column(2, -1, 0, (((0, 0, 0), len(PALETTE)),))]),
             'Snapshot palette index out of range'),
            (encode_snapshot([encode_column(2, -1, 0, height=257)]), 'Invalid native heightmap'),
            (encode_snapshot([final], palette=tuple(reversed(PALETTE))), 'Invalid populated palette'),
        ):
            with self.subTest(error=error):
                self.reject(corrupt, error, **self.request('reference'))

    def test_malformed_farm(self):
        first, second = encode_column(2, -1, 0), encode_column(2, -1, 1)
        for raw, error in (
            (encode_snapshot([second, first]), 'Farm snapshot target order'),
            (encode_snapshot([first, second, second]), 'Farm snapshot has extra target columns'),
            (encode_snapshot([second, first], version=V2), 'Farm snapshot context order'),
            (encode_snapshot([first], version=V2), 'Farm snapshot missing required target'),
            (encode_snapshot([], version=V2, count=513), 'Populated-reference count cap'),
        ):
            with self.subTest(error=error):
                self.reject(raw, error, **self.request('farm'))

    def test_request_and_fluid_caps(self):
        raw = fixture('reference', V1)
        for overrides, error in (
            ({'targets': (TARGETS[0], TARGETS[0])}, 'Duplicate populated target column'),
            ({'targets': ((-1, 257, 0),)}, 'Footprint outside validated target columns'),
            ({'max_cells': 0}, 'Unsupported fluid inventory cell bound'),
            ({'max_cells': 1}, 'Connected seed fluid inventory exceeds 1 blocks'),
        ):
            with self.subTest(error=error):
                self.reject(raw, error, **self.request('reference', **overrides))


if __name__ == '__main__':
    unittest.main()
