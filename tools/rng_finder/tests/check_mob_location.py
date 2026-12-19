"""Keep the previous first witch for the reported seed; adapt the template instead of moving the search."""
from pathlib import Path
import re
import sys

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import backend
from combine import combine,read_nbt,placement

backend.scan_terrain=lambda *_, **kwargs:(True,'Location regression: terrain omitted')
for bound in ('16','64'):
    raw,plan=backend.calculate(dict(seed='7480190280633614536',mob='witch',x='0',z='0',radius='25',bound=bound,view='10',players_min='1',players_max='1'))
    assert 'Terrain candidate index: 0' in plan
    assert 'Mansion region: 2, 1\n' in plan
    assert 'Assumed Y bound: 224\n' in plan
    assert 'Player position: 2616.5, 175, 1032.5\n' in plan
    assert 'First eligible chunk: 161, 68\n' in plan
    assert 'Initial random block: 2585, 174, 1100\n' in plan
    assert '1. 2582, 174, 1100\n2. 2585, 174, 1105\n3. 2585, 174, 1104\n4. 2584, 174, 1103\n' in plan
    assert 'The original Mob AFK position is 2616.5, 175, 1032.5' in plan
    assert 'control platform at 3321.5, 175, 1479.5' in plan
    assert 'Original grid portal strip: X=3324, Y=175, Z=1478..1480.' in plan
    assert 'Grid type: bullet hopper anchored' in plan
    assert 'Start lever: 3320, 176, 1479.' in plan
    assert len(read_nbt(raw)['TileEntities'][1][1])==1845
    print('bound',bound,'original region/player column/first chunk/Y bound and all four attempts restored')
# Low historical candidates remain eligible without putting any source circuitry below Y0.
plan='Grid schematic: bullet-hopper-grid.schematic\nPlacement minimum corner (local 0,0,0): 0, 0, 0\nGrid type: bullet hopper anchored\nPlayer position: 168.5, 6, -167.5\nServer view distance: 10\n'
raw,_=combine((backend.TOOL_DIR/'reference/bullet-hopper-grid.schematic').read_bytes(),plan)
r=read_nbt(raw);w,d=r['Width'][1],r['Length'][1]
origin=tuple(map(int,re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)',_).groups()))
x,z=168-origin[0],-168-origin[2]
assert r['Blocks'][1][((5-origin[1])*d+z)*w+x]==251
assert r['Blocks'][1][((6-origin[1])*d+z)*w+x]==0
print('Low player support adapts above Y0 without skipping the candidate')
