"""Compare synthetic populated cleanup previews with the Python renderer."""

import base64
import hashlib
import json
import os
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from check_rust_snapshot import CORNER, DIMENSIONS, TARGETS, V1, fixture, inspect_rust
from combine import read_nbt, write_nbt
import populated_cleanup
import populated_reference_v3


PLAN = 'Synthetic Iron fixture\nCombined schematic minimum corner: -2, 0, 2\n'
BINDING = {'reference': 'Synthetic preview 雪', 'producer': {'seed': '0'}}
FINGERPRINT = 'fixture-preview'


def build_schematic():
    width, height, length = DIMENSIONS
    return write_nbt(dict(Width=(2, width), Height=(2, height), Length=(2, length),
                          Materials=(8, 'Alpha'), Blocks=(7, b'\x01\x00\x00\x01'),
                          Data=(7, bytes(4)), Entities=(9, (10, [])),
                          TileEntities=(9, (10, []))))


def preview_python(raw, schematic, *, targets=TARGETS, plan=PLAN, require_closed=False):
    snapshot = populated_reference_v3.snapshot(raw)
    binding = dict(BINDING, farm={'fluid_closure': 'native-frontier-v1'}) if require_closed else BINDING
    with patch('fresh_cleanup.footprint', return_value=targets), \
            patch.object(populated_cleanup, 'fingerprint', return_value=FINGERPRINT), \
            patch.dict(os.environ, RNG_LITEMATIC_WORKER=''):
        return populated_cleanup.annotate('Iron', {'seed': '0'}, schematic, plan,
                                          reference=(binding, {'snapshot': snapshot}))


def preview_rust(raw, schematic, **overrides):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'build.schematic'
        path.write_bytes(schematic)
        request = dict(format='preview', schematic=str(path), targets=TARGETS, plan=PLAN,
                       binding=BINDING, fingerprint=FINGERPRINT)
        request.update(overrides)
        if request.get('require_closed'):
            request['binding'] = dict(BINDING, farm={'fluid_closure': 'native-frontier-v1'})
        return inspect_rust(raw, **request)


def marker_positions(region):
    start = [origin + region['Position'][1][axis][1] for origin, axis in zip(CORNER, 'xyz')]
    width, height, length = (region['Size'][1][axis][1] for axis in 'xyz')
    words = [word for (word,) in struct.iter_unpack('>Q', region['BlockStates'][1])]
    points = set()
    for index in range(width * height * length):
        bit = 2 * index
        if (words[bit // 64] >> (bit % 64)) & 3 == 1:
            y, remainder = divmod(index, width * length)
            z, x = divmod(remainder, width)
            points.add((start[0] + x, start[1] + y, start[2] + z))
    return points


class PopulatedPlanTests(unittest.TestCase):
    def setUp(self):
        self.snapshot = fixture('reference', V1)
        self.schematic = build_schematic()

    def normalized_plan(self, plan, artifact):
        _, metadata = plan.split(populated_cleanup.MARKER, 1)
        data = json.loads(metadata.split('\n\n', 1)[0])
        digest = hashlib.sha256(artifact).hexdigest()
        self.assertEqual(data['artifact_sha256'], digest)
        return plan.replace(f'"artifact_sha256":"{digest}"', '"artifact_sha256":"verified"', 1), data

    def compare(self, **request):
        expected_artifact, expected_plan = preview_python(self.snapshot, self.schematic, **request)
        child = preview_rust(self.snapshot, self.schematic, **request)
        self.assertEqual(child.returncode, 0, child.stderr)
        result = json.loads(child.stdout)
        self.assertIs(result['receipt_verified'], False)
        actual_artifact = base64.b64decode(result['artifact'], validate=True)
        actual, inventory = self.normalized_plan(result['plan'], actual_artifact)
        expected, _ = self.normalized_plan(expected_plan, expected_artifact)
        self.assertEqual(actual, expected)
        self.assertEqual(inventory['binding_fingerprint'], FINGERPRINT)
        self.assertEqual(inventory['binding'], BINDING)
        return actual_artifact, expected_artifact, inventory

    def reject(self, error, **request):
        artifact, plan = preview_python(self.snapshot, self.schematic, **request)
        self.assertEqual(artifact, self.schematic)
        self.assertTrue(plan.startswith('Populated reference UNAVAILABLE:'), plan)
        self.assertIn(error, plan)
        child = preview_rust(self.snapshot, self.schematic, **request)
        self.assertNotEqual(child.returncode, 0, child.stdout)
        self.assertEqual(child.stdout, '')
        self.assertIn(error, child.stderr)

    def test_litematic_and_report_from_negative_corner(self):
        actual, expected, inventory = self.compare()
        decoded = read_nbt(actual, root_name='')
        self.assertEqual(decoded, read_nbt(expected, root_name=''))
        regions = decoded['Regions'][1]
        self.assertEqual(set(regions), {'RNG_Build_Y0', 'Seed_Cleanup_Preview_01'})
        markers = regions['Seed_Cleanup_Preview_01'][1]
        self.assertEqual(markers['BlockStatePalette'][1][1][1], {
            'Name': (8, 'minecraft:concrete'), 'Properties': (10, {'color': (8, 'red')}),
        })
        self.assertEqual(marker_positions(markers), {
            (-13, 0, 20), (-8, 1, 8), (-8, 2, 8), (-1, 0, 2),
        })
        self.assertEqual([row['position'] for row in inventory['protected_build_exclusions']],
                         [[-2, 1, 3], [-2, 0, 2]])
        self.assertEqual([row['position'] for row in inventory['connected_fluid_replacements']],
                         [[-8, 2, 8]])
        self.assertEqual(inventory['fluid_groups'][1]['missing_face_preimages'], [[0, 0, 2]])
        self.assertIs(inventory['cleanup_ready'], False)
        self.assertIs(inventory['rng_sync_proven'], False)

    def test_empty_prefix_retains_original_schematic(self):
        actual, expected, inventory = self.compare(targets=((-1, 0, 0),))
        self.assertEqual(actual, expected)
        self.assertEqual(actual, self.schematic)
        self.assertEqual(inventory['direct_random_tick_removals'], [])
        self.assertEqual(inventory['connected_fluid_replacements'], [])

    def test_shared_rejections(self):
        for request, error in (
            ({'plan': 'Missing corner\n'}, 'requires exact combined schematic corner'),
            ({'targets': [TARGETS[0], TARGETS[0]]}, 'Duplicate populated target column'),
            ({'require_closed': True}, 'Native fluid frontier left missing face preimages'),
        ):
            with self.subTest(error=error):
                self.reject(error, **request)

    def test_requires_fixture_fingerprint_and_fresh_plan(self):
        for request in ({'fingerprint': 'populated-reference-unavailable'},
                        {'plan': PLAN + populated_cleanup.MARKER + '{}\n'}):
            with self.subTest(request=request):
                child = preview_rust(self.snapshot, self.schematic, **request)
                self.assertNotEqual(child.returncode, 0, child.stdout)
                self.assertEqual(child.stdout, '')
                self.assertIn('Expected a fresh plan and fixture-only fingerprint', child.stderr)


if __name__ == '__main__':
    unittest.main()
