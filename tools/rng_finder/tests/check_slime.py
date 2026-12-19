"""Independent native chunk eligibility, spawn gates and generated clearance."""
import json
import os
from pathlib import Path
import re
import subprocess
import struct
import sys
import tempfile
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import backend
import mob_batch
from combine import read_nbt
from terrain_scan import _classpath

with tempfile.TemporaryDirectory() as temp:
    cp=_classpath()
    subprocess.run(['javac','-proc:none','-cp',cp,'-d',temp]+[str(Path(__file__).with_name(n)) for n in ('MobRoofProbe.java','SlimeReference.java')]+[str(backend.TOOL_DIR/'TerrainScan.java')],capture_output=True,check=True)
    result=subprocess.run(['java','-cp',temp+os.pathsep+cp,'SlimeReference'],capture_output=True,text=True,check=True,timeout=120)
    chunks=[line.split() for line in result.stdout.splitlines() if line.startswith('chunk ')]
    assert len(chunks)==25
    # Feed the native results into Rust's own eligibility function through its test fixture.
    fixture=Path(__file__).with_name('slime-chunks.tsv')
    assert fixture.read_text() == '\n'.join('\t'.join(row[1:]) for row in chunks)+'\n'
    for line in result.stdout.splitlines():
        if not line.startswith('biome '): continue
        _, variant, x, z = line.split()
        points, targets, output = [Path(temp)/name for name in ('points.bin','targets.bin','result.bin')]
        # Air-only native protocol fixture isolates the biome gate from excavation rejection.
        points.write_bytes(struct.pack('>iii',int(x),255,int(z)))
        targets.write_bytes(struct.pack('>iii',int(x),30,int(z)))
        for clearance in ([], ['1000']):
            subprocess.run(['java','-cp',temp+os.pathsep+cp,'TerrainScan','12345',str(points),str(output),str(targets)]+clearance,capture_output=True,check=True,timeout=120)
            assert struct.unpack_from('>i',output.read_bytes())[0] == (-2 if variant=='swamp' else 1)
    print(result.stdout.strip())

values=dict(seed='12345',mob='slime',x='0',z='0',radius='5',bound='16',view='10',players_min='1',players_max='1')
with __import__('unittest.mock',fromlist=['patch']).patch.object(backend,'scan_terrain',return_value=(True,'Fixture: no terrain claim')):
    data,plan=mob_batch.prepare(values,'-4:-1:64')
assert 'Slime variant: underground slime chunks only' in plan
assert 'Mob clearance: 3 blocks high, 3 x 3 horizontal cells' in plan
assert 'Total farm production/hour not estimated' in plan
root=read_nbt(data);w,h,d=[root[k][1] for k in ('Width','Height','Length')]
origin=tuple(map(int,re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)',plan).groups()))
attempts=[tuple(map(int,p[1:])) for p in re.findall(r'(\d+)\.\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)',re.search(r'Modeled spawn-attempt positions.*?:\n(.*?)\n\n',plan,re.S).group(1))]
assert all(y<40 for x,y,z in attempts)
for x,y,z in attempts:
    for dx in range(-1,2):
        for dz in range(-1,2):
            for dy in range(3):
                assert root['Blocks'][1][((y+dy-origin[1])*d+z+dz-origin[2])*w+x+dx-origin[0]]==0
assert len(root['TileEntities'][1][1])==1845
print('Slime exact ID, original controller/inventories, largest-body clearance and plan verified')
