"""Compare complete reports from separate MCP sessions, plus sign NBT."""
import os
from pathlib import Path
import sys
from unittest.mock import patch

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
import terrain_scan
from combine import read_nbt, write_nbt

WORKER = TOOL / 'terrain/target/release/rng-terrain'


def schematic(width=1, height=1, length=1, block=1, *, sign_text='Player Spot'):
    size = width * height * length
    sign = {'id': (8, 'minecraft:sign'), 'Text1': (8, '{"text":"' + sign_text + '"}'),
            'x': (3, 0), 'y': (3, 0), 'z': (3, 0)}
    return write_nbt({'Width': (2, width), 'Length': (2, length), 'Height': (2, height),
                      'Blocks': (7, bytes([block]) * size), 'Data': (7, bytes(size)),
                      'Entities': (9, (10, [])), 'TileEntities': (9, (10, [sign]))})


def sample(worker):
    results = []
    with patch.dict(os.environ, RNG_TERRAIN_WORKER=worker), terrain_scan.session():
        def check(y, limit=0, extra='', raw=None, x=2582, z=1100):
            plan = (f'Combined schematic minimum corner: {x}, {y}, {z}\n'
                    'World seed: 7480190280633614536\n' + extra)
            results.append(terrain_scan.scan(raw or schematic(), plan, limit))

        check(33)
        check(62, 1)
        check(0, 1000)
        check(256, 1000)
        check(33, 1, raw=schematic(height=2))
        check(33, 2, raw=schematic(height=2))
        check(100, extra='Height control block (stone): 2582, 60, 1100\n')
        golem = 'Modeled first golem spawn block: 2582, 33, 1100\n'
        check(100, extra=golem)
        check(33, extra=golem, raw=schematic(2, 4, 2, 90), x=2581, z=1099)
        check(33, 100, extra=golem + 'Height control block (stone): 2582, 32, 1100\n',
              raw=schematic(2, 4, 2, 90), x=2581, z=1099)
        check(180, x=-17, z=-1)
        check(180, extra='Target: slime\nModeled spawn-attempt positions:\n1. 2582, 180, 1100\n\n')
        check(180, extra='Target: slime (modeled)\nModeled spawn-attempt positions:\n1. 2582, 180, 1100\n\n')
        check(180, extra=('Target: spider\nModeled spawn-attempt positions:\n1. 2583, 181, 1101\n\n'
                          'Mob roof bounds: 2582, 184, 1100 to 2584, 184, 1102\n'),
              raw=schematic(3, 5, 3, 0))
        check(33)
        assert results[0] == results[-1]
        structures = ['Woodland Mansion', 'Ocean Monument', 'Swamp Hut', 'Igloo']
        for count in range(5):
            report = '\n'.join(f'  {label}: -1, 10, 5 to 5, 18, 10' for label in structures[:count])
            raw = schematic()
            marked = terrain_scan.mark_structures(raw, report)
            if count == 0:
                assert marked == raw
            results.append(read_nbt(marked))
        raw = schematic(sign_text='Other Sign')
        assert terrain_scan.mark_structures(raw, report) == raw
    return results


expected = sample('')
actual = sample(str(WORKER))
for index, (old, new) in enumerate(zip(expected, actual, strict=True)):
    assert old == new, (index, old, new)
print('15 complete terrain reports and 5 sign NBT comparisons matched, including unchanged schematics')
