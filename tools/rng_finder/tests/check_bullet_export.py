"""Three-mode template/inventory preservation, placement and no-old-detector regression."""
from pathlib import Path
import re
import sys

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import backend
from combine import combine,placement,read_nbt

backend.scan_terrain=lambda *_,**__:(True,'Bullet export test; terrain omitted')
source=read_nbt((backend.TOOL_DIR/'reference/bullet-hopper-grid.schematic').read_bytes())
sw,sh,sd=(source[k][1] for k in ('Width','Height','Length'))
common=dict(seed='12345',x='0',z='0',radius='128',view='10')
cases=[(backend.calculate,dict(common,mob='witch',bound='16',players_min='1',players_max='1')),
       (backend.calculate_fortune,dict(common,ore='diamond',level='3',target='4',advances='0')),
       (backend.calculate_golem,common)]
for calculate,values in cases:
    raw,plan=calculate(values)
    result=read_nbt(raw)
    assert 'Grid type: bullet hopper' in plan
    assert 'Autosave detector schematic:' not in plan and 'SHARED COMMAND SAND DETECTOR' not in plan
    assert 'The blue control platform' not in plan
    origin=tuple(map(int,re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)',plan).groups()))
    grid=placement(plan,'Grid component within combined schematic:')
    player=tuple(float(v) for v in re.search(r'(?:Suggested mining/player position|Player position):\s*(-?[\d.]+),\s*(-?[\d.]+),\s*(-?[\d.]+)',plan).groups())
    expected_player=(grid[0]+168.5,grid[1]+7,grid[2]-167.5) if calculate==backend.calculate else (grid[0]+873.5,grid[1]+7,grid[2]+279.5)
    assert player==expected_player
    assert 0<=grid[1]<=241
    width,height,depth=(result[k][1] for k in ('Width','Height','Length'))
    delta=tuple(grid[i]-origin[i] for i in range(3))
    for index,block in enumerate(source['Blocks'][1]):
        if not block:continue
        y,rem=divmod(index,sw*sd);z,x=divmod(rem,sw)
        at=(((y+delta[1])*depth+z+delta[2])*width)+x+delta[0]
        assert (result['Blocks'][1][at],result['Data'][1][at])==(block,source['Data'][1][index]),(calculate.__name__,x,y,z)
    expected=[]
    for tile in source['TileEntities'][1][1]:
        moved=dict(tile,**{axis:(3,tile[axis][1]+delta[i]) for i,axis in enumerate(('x','y','z'))})
        expected.append(moved)
    assert result['TileEntities'][1][1]==expected
    assert len(expected)==1845
    assert result['Blocks'][1].count(69)==1 and result['Blocks'][1].count(12)==0
    assert all(tile['id'][1]!='minecraft:sign' for tile in expected)
    assert len(result['Entities'][1][1])==(300 if calculate==backend.calculate_golem else 0)
    if calculate==backend.calculate_golem:
        assert 'modeled ticking chunks: 200' in plan
        assert 'randomTickSpeed=3 with the seed-cleanup blueprint applied' in plan
        assert 'randomTickSpeed=0' not in plan
        assert 'doMobSpawning=false suppresses natural spawning and portal random-tick spawn draws' in plan
    print(calculate.__name__,'35931 original blocks and1845 exact relocated block entities; sole supplied lever, no extra detector')

# A stale/mis-shifted player must fail rather than export a plausible-looking wrong control position.
plan='Grid schematic: bullet-hopper-grid.schematic\nPlacement minimum corner (local 0,0,0): 0, 64, 0\nGrid type: bullet hopper\nPlayer position: 874.5, 71, 279.5\nServer view distance: 10\n'
try:
    combine((backend.TOOL_DIR/'reference/bullet-hopper-grid.schematic').read_bytes(),plan)
except ValueError as error:
    assert 'control platform' in str(error)
else:
    raise AssertionError('Mismatched bullet player placement was accepted')
print('Mismatched player/template control position rejected')
