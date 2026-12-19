"""Decode the farm and independent removal overlays without merging their voxels."""
from pathlib import Path
import re
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from combine import read_nbt, write_nbt
import combined_litematic as native
import desktop_worker
import mob_batch


def decode(raw, origin):
    root = read_nbt(raw, root_name=None)
    layers, tiles = {}, []
    for name, (_, region) in root['Regions'][1].items():
        size = [region['Size'][1][key][1] for key in ('x', 'y', 'z')]
        offset = [region['Position'][1][key][1] for key in ('x', 'y', 'z')]
        palette = region['BlockStatePalette'][1][1]
        bits = max(2, (len(palette) - 1).bit_length())
        words = [v[0] for v in struct.iter_unpack('>Q', region['BlockStates'][1])]
        cells = {}
        w, h, d = size
        for index in range(w * h * d):
            word, shift = divmod(index * bits, 64)
            value = words[word] >> shift
            if shift + bits > 64:
                value |= words[word + 1] << (64 - shift)
            value &= (1 << bits) - 1
            if value:
                y, rem = divmod(index, w * d)
                z, x = divmod(rem, w)
                point = tuple(origin[a] + offset[a] + v for a, v in enumerate((x, y, z)))
                cells[point] = palette[value]
        layers[name] = cells
        for tile in region['TileEntities'][1][1]:
            absolute = dict(tile)
            for a, key in enumerate(('x', 'y', 'z')):
                absolute[key] = (3, origin[a] + offset[a] + tile[key][1])
            tiles.append(absolute)
    return root, layers, tiles


class MobClearanceLitematicTests(unittest.TestCase):
    def fixture(self):
        blocks = bytes([i % 5 + 1 for i in range(30)] + [54, 63])
        tiles = [{'id': (8, 'minecraft:chest'), 'x': (3, 30), 'y': (3, 0), 'z': (3, 0),
                  'Items': (9, (10, [{'Slot': (1, 0), 'id': (8, 'minecraft:redstone'),
                                      'Count': (1, 17), 'Damage': (2, 0)}]))},
                 {'id': (8, 'minecraft:sign'), 'x': (3, 31), 'y': (3, 0), 'z': (3, 0),
                  'Text1': (8, '{"text":"Keep me"}')}]
        schematic = write_nbt(dict(Width=(2, 32), Height=(2, 1), Length=(2, 1), Materials=(8, 'Alpha'),
                                   Blocks=(7, blocks), Data=(7, bytes(32)), Entities=(9, (10, [])),
                                   TileEntities=(9, (10, tiles))))
        # Include a final functional block, a point below/above the build and negative-zone boundaries.
        positions = {(-2, 64, -16), (-65, 2, -65), (-64, 3, -64), (64, 90, 64)}
        plan = ('Combined schematic minimum corner: -32, 64, -16\nCombined dimensions: 32 x 1 x 1\n'
                f'Terrain clearance blocks: {len(positions)}\n' +
                '\n'.join(f'  clear block ID 1 at {point}' for point in sorted(positions)))
        return schematic, plan, positions

    def test_exact_separate_overlays_preserve_every_build_state_and_inventory(self):
        schematic, plan, positions = self.fixture()
        before, anchor, _, _ = native.combined_litematic(schematic, plan, [])
        expected, expected_layers, expected_tiles = decode(before, anchor)
        raw, text = native.mark_mob_clearance(schematic, plan)
        root, layers, tiles = decode(raw, anchor)
        build = {name: cells for name, cells in layers.items() if name.startswith('RNG_Build_')}
        markers = {p: state for name, cells in layers.items() if name.startswith('Terrain_Clearance_')
                   for p, state in cells.items()}
        self.assertEqual(build, expected_layers)
        self.assertEqual(tiles, expected_tiles)
        for name, region in expected['Regions'][1].items():
            self.assertEqual(root['Regions'][1][name], region)
        self.assertEqual(set(markers), positions)
        self.assertTrue(all(state == {'Name': (8, 'minecraft:concrete'),
                                     'Properties': (10, {'color': (8, 'red')})} for state in markers.values()))
        self.assertIn((-2, 64, -16), build['RNG_Build_Y64'])
        self.assertEqual(root['Metadata'][1]['TotalBlocks'][1], 32 + len(positions))
        self.assertEqual(root['Metadata'][1]['RegionCount'][1], len(layers))
        self.assertIn('Litematic placement origin: -32, 64, -16', text)
        self.assertIn('PREVIEW ONLY', text)
        self.assertIn('Do not paste all regions together.', text)
        self.assertIn('Farm template dimensions: 32 x 1 x 1', text)
        self.assertIn('Combined dimensions: 130 x 89 x 130', text)
        self.assertIn('Terrain removal overlay:', desktop_worker.summary(text)['requirements'][0])
        with tempfile.TemporaryDirectory() as temp:
            source = Path(temp) / 'selected'
            destination = Path(temp) / 'export'
            destination.mkdir()
            mob_batch.save_artifact(raw, text, source)
            self.assertFalse((source / 'rng-combined.schematic').exists())
            desktop_worker.export_files(source, destination)
            self.assertEqual((destination / 'rng-combined.litematic').read_bytes(), raw)
            self.assertEqual((destination / mob_batch.backend.PLAN_NAME).read_text(), text)
            with self.assertRaises(FileExistsError):
                desktop_worker.export_files(source, destination)
            self.assertEqual((destination / 'rng-combined.litematic').read_bytes(), raw)

    def test_incomplete_coordinate_list_is_not_exported(self):
        schematic, plan, _ = self.fixture()
        with self.assertRaisesRegex(ValueError, 'do not match'):
            native.mark_mob_clearance(schematic, plan.replace('blocks: 4', 'blocks: 5'))
        with self.assertRaisesRegex(ValueError, 'do not match'):
            native.mark_mob_clearance(schematic, 'Terrain clearance blocks: 0\n')

    def test_combined_client_budget_is_enforced(self):
        schematic, plan, _ = self.fixture()
        overlay, _, _, _, _ = __import__('rng_cleanup').cleanup_litematic({(0, 0, 0)})
        root = read_nbt(overlay, root_name=None)
        region = next(iter(root['Regions'][1].values()))[1]
        region['Size'][1]['x'] = (3, 16_777_216)
        with patch('rng_cleanup.cleanup_litematic', return_value=(write_nbt(root, root_name=''), (0, 0, 0), 1, 16_777_216, 16_777_216)):
            with self.assertRaisesRegex(ValueError, 'render budget'):
                native.mark_mob_clearance(schematic, plan)
        region['Size'][1]['x'] = (3, 1)
        root['Regions'] = (10, {f'Cleanup_{i:02d}': (10, region) for i in range(32)})
        with patch('rng_cleanup.cleanup_litematic', return_value=(write_nbt(root, root_name=''), (0, 0, 0), 32, 32, 1)):
            with self.assertRaisesRegex(ValueError, 'render budget'):
                native.mark_mob_clearance(schematic, plan)


if __name__ == '__main__':
    unittest.main()
