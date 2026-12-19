"""Check an existing Iron seed blueprint in native 1.12.2 block ticking, without world generation."""
from array import array
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import read_nbt
from fresh_cleanup import footprint
from native_memory import probe
from populated_farm import snapshot
from test_seed_cleanup import voxels
import generated_runtime


def canonical(state):
    properties = state.get('Properties', (10, {}))[1]
    return state['Name'][1] + ('[' + ','.join(k+'='+v[1] for k, v in sorted(properties.items())) + ']'
                              if properties else '')


def fixture(capture, export, output):
    plan = (export/'rng-finder-plan.txt').read_text()
    raw = (export/'rng-combined.litematic').read_bytes()
    inventory = json.loads(plan.split('Finite populated inventory JSON:\n', 1)[1].split('\n\n', 1)[0])
    assert hashlib.sha256(raw).hexdigest() == inventory['artifact_sha256']
    assert json.loads((capture/'outcome.json').read_text())['status'] == 'validated'
    request = json.loads((capture/'input.json').read_text())
    terrain = snapshot((capture/'request/native/snapshot.bin').read_bytes(), request['columns'])
    columns = footprint('Iron', plan)
    assert len(columns) == 200 and set(columns) == set(tuple(row) for row in request['columns'])
    corner = tuple(map(int, re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)', plan).groups()))
    palette = [row['state'] for row in terrain['palette']]
    lookup = {state: i for i, state in enumerate(palette)}

    def state_index(state):
        if state not in lookup:
            lookup[state] = len(palette)
            palette.append(state)
        return lookup[state]

    cells = {(x, z): array('H', terrain['columns'][2, x, z]['states']) for x, _, z in columns}
    air = state_index('minecraft:air')
    root = read_nbt(raw, root_name=None)
    # Placing a build subregion includes its reserved air. Never clear cleanup-region air.
    for name, (_, region) in root['Regions'][1].items():
        if not name.startswith('RNG_Build_'):
            continue
        low = tuple(corner[i]+region['Position'][1][axis][1] for i, axis in enumerate(('x', 'y', 'z')))
        size = tuple(region['Size'][1][axis][1] for axis in ('x', 'y', 'z'))
        for (cx, cz), states in cells.items():
            x0, x1 = max(low[0], cx*16), min(low[0]+size[0], cx*16+16)
            z0, z1 = max(low[2], cz*16), min(low[2]+size[2], cz*16+16)
            if x0 >= x1 or z0 >= z1:
                continue
            for y in range(low[1], low[1]+size[1]):
                for z in range(z0, z1):
                    start = (y*16+z%16)*16+x0%16
                    states[start:start+x1-x0] = array('H', [air])*(x1-x0)
    build = voxels(raw, 'RNG_Build_')
    for point, state in build.items():
        x, y, z = (point[i]+corner[i] for i in range(3))
        if (x//16, z//16) in cells:
            cells[x//16, z//16][(y*16+z%16)*16+x%16] = state_index(canonical(state))
    replacements = {tuple(row['position']): row['state'] for row in
                    inventory['direct_random_tick_removals']+inventory['connected_fluid_replacements']}
    markers = voxels(raw, 'Seed_Cleanup_')
    assert {tuple(p[i]+corner[i] for i in range(3)) for p in markers} == set(replacements)
    red = state_index('minecraft:concrete[color=red]')
    for (x, y, z), expected in replacements.items():
        if (x//16, z//16) in cells:
            at = (y*16+z%16)*16+x%16
            assert palette[cells[x//16, z//16][at]] == expected, (x, y, z)
            cells[x//16, z//16][at] = red
    player = tuple(map(float, re.search(r'^Player position: ([\d.-]+), ([\d.-]+), ([\d.-]+)', plan, re.M).groups()))
    region = tuple(map(int, re.search(r'^Mansion region: (-?\d+), (-?\d+)', plan, re.M).groups()))
    offset = tuple(map(int, re.search(r'Modeled first spawn offset from village center: (-?\d+), (-?\d+), (-?\d+)', plan).groups()))
    seed = int(re.search(r'^World seed: (-?\d+)', plan, re.M)[1])
    with output.open('wb') as stream:
        stream.write(struct.pack('>Iqii3d3ii', 0x49524e01, seed, *region, *player, *offset, len(palette)))
        for state in palette:
            text = state.encode('ascii')
            stream.write(struct.pack('>H', len(text))+text)
        stream.write(struct.pack('>i', len(cells)))
        for (cx, cz), states in sorted(cells.items()):
            stream.write(struct.pack('>ii', cx, cz))
            if sys.byteorder == 'little':
                states.byteswap()
            stream.write(states.tobytes())
    return dict(artifact_sha256=hashlib.sha256(raw).hexdigest(), markers=len(markers),
                snapshot_sha256=hashlib.sha256((capture/'request/native/snapshot.bin').read_bytes()).hexdigest(),
                chunks=len(cells), seed=seed, region=region, expected_offset=offset)


def main():
    parser = argparse.ArgumentParser(__doc__)
    parser.add_argument('capture', type=Path)
    parser.add_argument('export', type=Path)
    args = parser.parse_args()
    runs = TOOL/'target/iron-cleanup-tick-checks'
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix='check-', dir=runs))
    print('RESULT_DIRECTORY', directory, flush=True)
    result = fixture(args.capture, args.export, directory/'cleaned.bin')
    profile = generated_runtime.selected()
    if profile is None:
        raise RuntimeError('Reviewed native runtime unavailable')
    profile = generated_runtime.require(profile)
    cp = profile['jar']
    jar = Path(cp)
    result['mapped_jar_sha256'] = hashlib.sha256(jar.read_bytes()).hexdigest()
    java = Path('/usr/lib/jvm/java-8-openjdk/bin')
    compiled = subprocess.run([str(java/'javac'), '-proc:none', '-cp', cp, '-d', str(directory),
        str(TOOL/'tests/PortalTickProbe.java'), str(TOOL/'tests/IronCleanupTickProbe.java')],
        capture_output=True, text=True, timeout=20)
    (directory/'compiler.log').write_text(compiled.stdout+compiled.stderr)
    if compiled.returncode:
        raise RuntimeError(compiled.stderr)
    admission = probe(0)
    (directory/'memory-admission.json').write_text(json.dumps(admission, indent=2)+'\n')
    if not admission['admitted']:
        raise RuntimeError('Native memory admission refused; no test JVM started')
    for name, extra in [('IronCleanupTickProbe', [str(directory/'cleaned.bin')]), ('PortalTickProbe', [])]:
        command = [str(java/'java'), '-Xmx512m', '-cp', str(directory)+os.pathsep+cp, name]+extra
        checked = subprocess.run(command, capture_output=True, text=True, timeout=60)
        (directory/(name+'.log')).write_text(checked.stdout+checked.stderr)
        if checked.returncode:
            raise RuntimeError(checked.stdout+checked.stderr)
        print(checked.stdout.strip(), flush=True)
        result[name] = checked.stdout.strip()
    result['scope'] = 'Native updateBlocks with controlled lighting/chunk callbacks; village draws checked independently; no scheduled/entity ticks or complete farm trial'
    (directory/'result.json').write_text(json.dumps(result, indent=2)+'\n')


if __name__ == '__main__':
    main()
