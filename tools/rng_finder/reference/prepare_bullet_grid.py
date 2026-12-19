"""Convert Slowik's supplied grid without changing its captured circuit or inventories.

This prepares a reference asset only. Placement and reset-phase validation are separate.
"""
import gzip
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import read_nbt, write_nbt
from terrain_scan import _classpath

SOURCE = TOOL.parents[1] / 'sources/bullet-hopper-grid.litematic'
SOURCE_SHA256 = 'fe99c50bb6bbdb588979ebe1083427d220eea0ee615b1a5c0ebc55c6fa19f47d'
DESTINATION = TOOL / 'reference/bullet-hopper-grid.schematic'


def prepare():
    raw = SOURCE.read_bytes()
    if hashlib.sha256(raw).hexdigest() != SOURCE_SHA256:
        raise ValueError('Supplied bullet hopper grid differs from the inspected original')
    source = read_nbt(raw, root_name=None)
    regions = source['Regions'][1]
    if source['MinecraftDataVersion'][1] != 1343 or len(regions) != 1:
        raise ValueError('Expected one Minecraft 1.12.2 region')
    region = next(iter(regions.values()))[1]
    size = tuple(abs(region['Size'][1][axis][1]) for axis in ('x', 'y', 'z'))
    if size != (880, 15, 560):
        raise ValueError('Unexpected source dimensions')
    if region['Entities'][1][1] or region['PendingBlockTicks'][1][1]:
        raise ValueError('Cannot discard entities or scheduled ticks')
    palette = region['BlockStatePalette'][1][1]
    classes = TOOL / 'target/terrain-scan'
    classes.mkdir(parents=True, exist_ok=True)
    cp = _classpath()
    subprocess.run(['javac', '-proc:none', '-cp', cp, '-d', str(classes), str(TOOL / 'LegacyPalette.java')], check=True, capture_output=True, timeout=120)
    with tempfile.TemporaryDirectory(prefix='bullet-palette-') as temporary:
        input_file, output_file = Path(temporary) / 'input.nbt', Path(temporary) / 'output.nbt'
        input_file.write_bytes(write_nbt({'Palette': (9, (10, [{'State': (10, state)} for state in palette]))}, root_name=''))
        subprocess.run(['java', '-cp', str(classes) + os.pathsep + cp, 'LegacyPalette', '--reverse', str(input_file), str(output_file)], check=True, capture_output=True, timeout=90)
        entries = read_nbt(output_file.read_bytes(), root_name=None)['Palette'][1][1]
    values = [entry['Legacy'][1] for entry in entries]
    if any(value < 0 or value >= 4096 for value in values):
        raise ValueError('Unsupported legacy block ID')
    words = [word for (word,) in struct.iter_unpack('>Q', region['BlockStates'][1])]
    bits = max(2, (len(palette) - 1).bit_length())
    mask = (1 << bits) - 1
    volume = size[0] * size[1] * size[2]
    if len(words) != (volume * bits + 63) // 64:
        raise ValueError('Incorrect packed block-state length')
    blocks, metadata = bytearray(volume), bytearray(volume)
    for index in range(volume):
        word, shift = divmod(index * bits, 64)
        value = words[word] >> shift
        if shift + bits > 64:
            value |= words[word + 1] << (64 - shift)
        state = values[value & mask]
        blocks[index], metadata[index] = divmod(state, 16)
    # Litematica stores arrays/tiles from the region minimum, even for negative Size axes.
    tiles = region['TileEntities'][1][1]
    for tile in tiles:
        if not all(0 <= tile[axis][1] < size[i] for i, axis in enumerate(('x', 'y', 'z'))):
            raise ValueError('Block entity outside region')
    root = {name: (2, value) for name, value in zip(('Width', 'Height', 'Length'), size)}
    root.update(Materials=(8, 'Alpha'), Blocks=(7, blocks), Data=(7, metadata),
                TileEntities=(9, (10, tiles)), Entities=(9, (10, [])))
    # Stable gzip header makes regeneration byte-for-byte reproducible.
    output = gzip.compress(gzip.decompress(write_nbt(root)), compresslevel=1, mtime=0)
    DESTINATION.write_bytes(output)
    return root


if __name__ == '__main__':
    root = prepare()
    print(f'{DESTINATION}: {sum(bool(b) for b in root["Blocks"][1])} blocks, {len(root["TileEntities"][1][1])} block entities')
