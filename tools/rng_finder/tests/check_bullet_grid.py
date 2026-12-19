"""Faithful reference conversion; this does not establish grid placement or gameplay."""
import hashlib
from pathlib import Path
import struct
import sys

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import read_nbt
from combined_litematic import legacy_palette
from reference.prepare_bullet_grid import SOURCE, SOURCE_SHA256, DESTINATION

assert hashlib.sha256(SOURCE.read_bytes()).hexdigest() == SOURCE_SHA256
source = read_nbt(SOURCE.read_bytes(), root_name=None)
region = next(iter(source['Regions'][1].values()))[1]
converted = read_nbt(DESTINATION.read_bytes())
assert tuple(converted[k][1] for k in ('Width', 'Height', 'Length')) == (880, 15, 560)
assert converted['TileEntities'] == region['TileEntities']
assert len(converted['TileEntities'][1][1]) == 1845
assert converted['Entities'][1][1] == []
blocks, metadata = converted['Blocks'][1], converted['Data'][1]
assert sum(bool(block) for block in blocks) == 35931
palette = region['BlockStatePalette'][1][1]
bits = max(2, (len(palette) - 1).bit_length())
mask = (1 << bits) - 1
# Independent streaming decoder, rather than the converter's indexed cross-word reader.
buffer = available = index = 0
state_map = {}
for (word,) in struct.iter_unpack('>Q', region['BlockStates'][1]):
    buffer |= word << available
    available += 64
    while available >= bits and index < len(blocks):
        state = buffer & mask
        buffer >>= bits
        available -= bits
        legacy = blocks[index] * 16 + metadata[index]
        assert state_map.setdefault(state, legacy) == legacy
        index += 1
assert index == len(blocks)
canonical = legacy_palette(set(state_map.values()))
for state, legacy in state_map.items():
    original = palette[state]
    assert canonical[legacy]['Name'] == original['Name']
    properties = original.get('Properties', (10, {}))[1]
    actual = canonical[legacy].get('Properties', (10, {}))[1]
    # Wire connections are derived from neighbours, not encoded in legacy metadata.
    for name, value in properties.items():
        if original['Name'][1] == 'minecraft:redstone_wire' and name in ('east', 'west', 'north', 'south'):
            continue
        # Door halves store separate fields; Minecraft reads the other half for the rest.
        if original['Name'][1] == 'minecraft:iron_door':
            stored = ('half', 'hinge', 'powered') if properties['half'][1] == 'upper' else ('half', 'facing', 'open')
            if name not in stored:
                continue
        assert actual.get(name) == value, (original, canonical[legacy], name)
known = {
    ('minecraft:air', ()): 0,
    ('minecraft:redstone_block', ()): 152 * 16,
    ('minecraft:concrete', (('color', 'white'),)): 251 * 16,
    ('minecraft:stone_slab', (('half', 'top'), ('variant', 'quartz'))): 44 * 16 + 15,
    ('minecraft:hopper', (('enabled', 'false'), ('facing', 'south'))): 154 * 16 + 11,
    ('minecraft:lever', (('facing', 'up_x'), ('powered', 'false'))): 69 * 16 + 6,
}
seen = set()
for state, legacy in state_map.items():
    item = palette[state]
    key = item['Name'][1], tuple(sorted((k, v[1]) for k, v in item.get('Properties', (10, {}))[1].items()))
    if key in known:
        assert legacy == known[key], (key, legacy)
        seen.add(key)
assert seen == set(known)
print('35931 block states, 1845 unchanged block entities/inventories, stored palette properties and six independent known metadata values pass')
