"""Compare Rust litematic exports and plans with the Python oracle."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import read_nbt, write_nbt
import combined_litematic as litematic
from combined_litematic import combined_litematic, mark_mob_clearance, mark_seed_cleanup
from rng_cleanup import cleanup_litematic

WORKER = TOOL / 'litematic/target/release/rng-litematic'
PLAN = 'Combined schematic minimum corner: -64, 15, -16\n'
TERRAIN = {(-64, 15, -16), (-65, 2, -65), (-64, 3, -64), (-40, 4, -62), (64, 90, 64)}


def fixture():
    # Y=15 and 16 are separate sections. X index 21 starts at bit 63.
    blocks = bytes([[1, 2, 3, 4, 251][i % 5] for i in range(31)]
                   + [63, 0, 0, 1, 0, 1] + [0] * 27)
    metadata = bytes(11 if block == 251 else 0 for block in blocks)
    tile = dict(id=(8, 'minecraft:sign'), x=(3, 31), y=(3, 0), z=(3, 0),
                Text1=(8, '{"text":"✅😀"}'))
    villager = dict(id=(8, 'minecraft:villager'), Pos=(9, (6, [2.5, 1., 0.5])),
                    Rotation=(9, (5, [0., 0.])), Age=(3, 0))
    return dict(Width=(2, 32), Height=(2, 2), Length=(2, 1), Materials=(8, 'Alpha'),
                Blocks=(7, blocks), Data=(7, metadata),
                Entities=(9, (10, [villager])), TileEntities=(9, (10, [tile])))


def native_request(schematic=None, *, existing=False, **request):
    with tempfile.TemporaryDirectory() as directory:
        output = Path(directory) / 'result.litematic'
        request['output'] = str(output)
        if schematic is not None:
            source = Path(directory) / 'source.schematic'
            source.write_bytes(schematic)
            request['schematic'] = str(source)
        if existing:
            output.write_bytes(b'original')
        child = subprocess.run([WORKER], input=json.dumps(request) + '\n',
                               text=True, capture_output=True, timeout=240)
        if child.returncode:
            if existing:
                assert output.read_bytes() == b'original'
            else:
                assert not output.exists()
            raise ValueError(child.stderr.strip())
        return output.read_bytes(), json.loads(child.stdout)


def native(root, points, existing=False):
    data, event = native_request(write_nbt(root), existing=existing, plan=PLAN,
                                 replacements=sorted(points))
    return data, tuple(event['origin']), event['count'], event['volume']


def terrain_plan(points):
    return (f'Terrain clearance blocks: {len(points)}\n' +
            ''.join(f'  clear block ID 1 at {point}\n' for point in sorted(points)) +
            '\n' + PLAN + 'Combined dimensions: 32 x 2 x 1\n')


class NativeRegions(unittest.TestCase):
    def test_all_tags(self):
        # Replace a grass block and air inside existing boxes, plus three sparse zones.
        points = {(-63, 15, -16), (-61, 16, -16), (-65, 2, -65), (-64, 3, -64), (64, 90, 64)}
        root = fixture()
        with patch.dict(os.environ, RNG_LITEMATIC_WORKER=''), \
                patch('generated_runtime.selected', return_value=None):
            legacy = combined_litematic(write_nbt(root), PLAN, points)
        result = native(root, points)
        self.assertEqual(result[1:], legacy[1:])
        self.assertEqual(read_nbt(result[0], root_name=''), read_nbt(legacy[0], root_name=''))

    def test_rejections(self):
        root = fixture()
        for error, points in [
            ('functional build block', [(-64, 15, -16)]),
            ('overlap a build subregion', [(-63, 14, -16), (-63, 17, -16)]),
            ('original client render budget', [(64 * i, 0, 0) for i in range(33)]),
            ('original client render budget', [(0, 0, 0), (0, 16_777_216, 0)]),
        ]:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                native(root, points)
        entity = root['Entities'][1][1][0]
        entity['Pos'] = (9, (6, [2.5, 17., 0.5]))
        with self.assertRaisesRegex(ValueError, 'no owning build section'):
            native(root, [])
        entity['UUIDMost'] = (4, 1)
        with self.assertRaisesRegex(ValueError, 'Unsupported schematic entity'):
            native(root, [])

    def test_no_overwrite(self):
        with self.assertRaisesRegex(ValueError, 'File exists'):
            native(fixture(), [], existing=True)

    def test_clearance_from_schematic_and_existing_litematic(self):
        schematic = write_nbt(fixture())
        plan = terrain_plan(TERRAIN)
        fixed_plan = 'Litematic placement origin: -64, 15, -16 (fixed farm anchor)\n' + plan
        with patch.dict(os.environ, RNG_LITEMATIC_WORKER=''), \
                patch('generated_runtime.selected', return_value=None):
            # Keep a permanent Cleanup region at the same voxel as a temporary marker.
            cleaned, _, _, _ = combined_litematic(schematic, PLAN, [(-65, 2, -65)])
            for artifact, source_plan in ((schematic, plan), (cleaned, fixed_plan)):
                with self.subTest(plan=source_plan):
                    expected, expected_plan = mark_mob_clearance(artifact, source_plan)
                    result, event = native_request(artifact, action='clearance', plan=source_plan)
                    self.assertEqual(event['plan'], expected_plan)
                    self.assertEqual(read_nbt(result, root_name=''), read_nbt(expected, root_name=''))

    def test_clearance_rejections(self):
        schematic = write_nbt(fixture())
        plan = terrain_plan(TERRAIN)
        for malformed in (plan.replace('blocks: 5', 'blocks: 6'),
                          plan.replace('blocks: 5', 'blocks: 5 extra'),
                          'not a count: ' + plan,
                          terrain_plan(set())):
            with self.subTest(plan=malformed), self.assertRaisesRegex(ValueError, 'do not match'):
                native_request(schematic, action='clearance', plan=malformed)
        # Each export fits the region count separately, but the merged file exceeds it.
        positions = {(64 * i, 4, 0) for i in range(31)}
        with self.assertRaisesRegex(ValueError, 'original client render budget'):
            native_request(schematic, action='clearance', plan=terrain_plan(positions))

    @patch.dict(os.environ, RNG_LITEMATIC_WORKER='')
    def test_cleanup_markers(self):
        expected, origin, count, volume, largest = cleanup_litematic(TERRAIN)
        result, event = native_request(action='cleanup', replacements=sorted(TERRAIN))
        self.assertEqual(event, dict(origin=list(origin), count=count, volume=volume, largest=largest))
        self.assertEqual(read_nbt(result, root_name=''), read_nbt(expected, root_name=''))
        for points in ([(64 * i, 0, 0) for i in range(33)], [(0, 0, 0), (0, 16_777_216, 0)]):
            with self.subTest(points=points), self.assertRaisesRegex(ValueError, 'client render budget'):
                native_request(action='cleanup', replacements=points)

    def test_seed_cleanup_merges_markers_in_python_order(self):
        schematic = write_nbt(fixture())
        # More buckets than the client permits, with equal-cost pairs and negative offsets.
        positions = {(64 * i, 2, -65) for i in range(-17, 18)} | TERRAIN
        with patch.dict(os.environ, RNG_LITEMATIC_WORKER=''), \
                patch('generated_runtime.selected', return_value=None):
            cleaned, _, _, _ = combined_litematic(schematic, PLAN, [(-65, 2, -65)])
            root = read_nbt(cleaned, root_name='')
            root['Metadata'][1]['EnclosingSize'][1]['note'] = (8, 'preserve this tag')
            cleaned = write_nbt(root, root_name='')
            for artifact in (schematic, cleaned):
                with self.subTest(is_litematic=artifact is cleaned):
                    expected = mark_seed_cleanup(artifact, PLAN, positions)
                    result, event = native_request(artifact, action='seed_cleanup', plan=PLAN,
                                                   replacements=sorted(positions))
                    actual = read_nbt(result, root_name='')
                    self.assertEqual(actual, read_nbt(expected, root_name=''))
                    self.assertEqual(actual['Metadata'][1]['RegionCount'], (3, 32))
                    self.assertEqual(event, {'plan': PLAN})

    @patch.dict(os.environ, RNG_LITEMATIC_WORKER='')
    def test_seed_cleanup_no_markers_and_budget_rejections(self):
        standalone, _, _, _, _ = cleanup_litematic({(-64, 15, -16)})
        unchanged, event = native_request(standalone, action='seed_cleanup', plan='')
        self.assertEqual(unchanged, mark_seed_cleanup(standalone, '', set()))
        self.assertEqual(event, {'plan': ''})

        full, _, _, _, _ = cleanup_litematic({(64 * i, 0, 0) for i in range(32)})
        attached = mark_seed_cleanup(standalone, PLAN, TERRAIN)
        for artifact, plan, points, error in (
            (full, PLAN, TERRAIN, 'No client render budget remains'),
            (standalone, PLAN, {(64 * i, 0, 0) for i in range(513)}, 'bounded region planner'),
            (standalone, PLAN, {(0, 0, 0), (0, 16_777_216, 0)}, 'original client render volume'),
            (standalone, '', TERRAIN, 'original build placement anchor'),
            (attached, PLAN, TERRAIN, 'already attached'),
        ):
            with self.subTest(error=error):
                with self.assertRaisesRegex(ValueError, error):
                    mark_seed_cleanup(artifact, plan, points)
                with self.assertRaisesRegex(ValueError, error):
                    native_request(artifact, action='seed_cleanup', plan=plan,
                                   replacements=sorted(points))

    def test_worker_bridge_dispatches_overlay_actions(self):
        plan = 'Litematic placement origin: -64, 15, -16\n' + terrain_plan(TERRAIN)
        with patch.dict(os.environ, RNG_LITEMATIC_WORKER=''):
            cleanup = cleanup_litematic({(-64, 15, -16)})
            source = cleanup[0]
            clearance = mark_mob_clearance(source, plan)
            seeds = mark_seed_cleanup(source, plan, TERRAIN)
        with patch.dict(os.environ, RNG_LITEMATIC_WORKER=str(WORKER)), \
                patch('generated_runtime.selected', return_value=None), \
                patch.object(litematic, '_native_request', wraps=litematic._native_request) as request:
            native_cleanup = cleanup_litematic({(-64, 15, -16)})
            native_clearance = mark_mob_clearance(source, plan)
            native_seeds = mark_seed_cleanup(source, plan, TERRAIN)
            self.assertIs(mark_seed_cleanup(source, plan, set()), source)
        self.assertEqual([call.kwargs['action'] for call in request.call_args_list],
                         ['cleanup', 'clearance', 'seed_cleanup'])
        self.assertEqual(native_cleanup[1:], cleanup[1:])
        self.assertEqual(native_clearance[1], clearance[1])
        for actual, expected in ((native_cleanup[0], source),
                                 (native_clearance[0], clearance[0]), (native_seeds, seeds)):
            self.assertEqual(read_nbt(actual, root_name=''), read_nbt(expected, root_name=''))


if __name__ == '__main__':
    unittest.main()
