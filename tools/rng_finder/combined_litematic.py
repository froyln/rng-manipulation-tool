"""One compact native file: RNG build plus voxel-exact red-concrete replacement zones."""
import os
import json
import hashlib
import heapq
from pathlib import Path
import re
import struct
import subprocess
import tempfile
from collections import defaultdict

from combine import read_nbt, write_nbt
from terrain_scan import _classpath

REPLACEMENT_STATE = 251 * 16 + 14  # Nonflammable red concrete; wool can burn and reopen lava paths.


def legacy_properties(states, expected_runtime=None):
    import generated_runtime
    profile = generated_runtime.selected()
    if profile:
        if expected_runtime is not None and expected_runtime != profile['runtime_sha256']:
            raise ValueError('Saved census incomplete: native tick-flag runtime identity changed.')
        return generated_runtime.palette_properties(profile, states)
    tool = Path(__file__).resolve().parent
    source = tool / 'LegacyPalette.java'
    classes = tool / 'target' / 'terrain-scan'
    classes.mkdir(parents=True, exist_ok=True)
    compiled = classes / 'LegacyPalette.class'
    cp = _classpath()
    if expected_runtime is not None and hashlib.sha256(Path(cp.split(os.pathsep)[0]).read_bytes()).hexdigest() != expected_runtime:
        raise ValueError('Saved census incomplete: native tick-flag runtime identity changed.')
    if not compiled.exists() or compiled.stat().st_mtime < source.stat().st_mtime:
        result = subprocess.run(['javac', '-proc:none', '-cp', cp, '-d', str(classes), str(source)], capture_output=True, text=True, timeout=120)
        if result.returncode:
            raise RuntimeError('Could not compile native block palette converter: ' + result.stderr[-1800:])
    with tempfile.TemporaryDirectory(prefix='rng-palette-') as d:
        input_file, output_file = Path(d)/'states.bin', Path(d)/'palette.nbt'
        input_file.write_bytes(b''.join(struct.pack('>H', state) for state in sorted(states)))
        result = subprocess.run(['java', '-cp', str(classes)+os.pathsep+cp, 'LegacyPalette', str(input_file), str(output_file)], capture_output=True, text=True, timeout=90)
        if result.returncode:
            raise RuntimeError('Native block conversion failed: ' + result.stderr[-1800:])
        root = read_nbt(output_file.read_bytes(), root_name=None)
    return {entry['Legacy'][1]: dict(state=entry['State'][1], tick_randomly=bool(entry['TickRandomly'][1])) for entry in root['States'][1][1]}


def legacy_palette(states):
    return {legacy: properties['state'] for legacy, properties in legacy_properties(states).items()}


def _native_worker(*, uses_palette=True):
    worker = os.environ.get('RNG_LITEMATIC_WORKER')
    if worker and uses_palette:
        import generated_runtime
        if generated_runtime.selected():
            return None
    return worker


def _native_request(worker, *, action=None, schematic=None, plan=None, replacements=()):
    if not Path(worker).is_absolute():
        raise ValueError('RNG_LITEMATIC_WORKER must be an absolute executable path.')
    with tempfile.TemporaryDirectory(prefix='rng-native-build-') as temp:
        source, output = Path(temp) / 'input.schematic', Path(temp) / 'output.litematic'
        request = dict(output=str(output), replacements=sorted(replacements))
        if schematic is not None:
            source.write_bytes(schematic)
            request['schematic'] = str(source)
        if plan is not None:
            request['plan'] = plan
        if action is not None:
            request['action'] = action
        result = subprocess.run([worker], input=json.dumps(request) + '\n', text=True,
                                capture_output=True, timeout=240)
        if result.returncode:
            raise ValueError(result.stderr.strip() or 'Native litematic conversion failed.')
        return output.read_bytes(), json.loads(result.stdout)


def _native_cleanup_litematic(positions):
    if worker := _native_worker(uses_palette=False):
        artifact, event = _native_request(worker, action='cleanup', replacements=positions)
        return artifact, tuple(event['origin']), event['count'], event['volume'], event['largest']


def combined_litematic(schematic, plan, replacements):
    if worker := _native_worker():
        artifact, event = _native_request(worker, schematic=schematic, plan=plan,
                                          replacements=replacements)
        return artifact, tuple(event['origin']), event['count'], event['volume']
    root = read_nbt(schematic)
    corner = tuple(map(int, re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)', plan).groups()))
    w,h,d = [root[k][1] for k in ('Width','Height','Length')]
    farm = defaultdict(dict)
    mask = root['Blocks'][1].translate(bytes([0]+[1]*255))
    index = mask.find(b'\x01')
    while index >= 0:
        y,rem = divmod(index,w*d);z,x = divmod(rem,w)
        point = corner[0]+x,corner[1]+y,corner[2]+z
        farm[point[1]//16][point] = root['Blocks'][1][index]*16+root['Data'][1][index]
        index = mask.find(b'\x01',index+1)
    for entity in root['Entities'][1][1]:
        pos = entity.get('Pos')
        if (entity.get('id') != (8, 'minecraft:villager') or not pos or pos[0] != 9 or
                pos[1][0] != 6 or len(pos[1][1]) != 3 or
                any(k in entity for k in ('Passengers', 'Leash', 'UUID', 'UUIDMost', 'UUIDLeast'))):
            raise ValueError('Unsupported schematic entity; cannot safely relocate it')
    if any(int((e['Pos'][1][1][1] + corner[1]) // 16) not in farm for e in root['Entities'][1][1]):
        raise ValueError('Schematic entity has no owning build section')
    bounds = {sy: (tuple(min(p[a] for p in cells) for a in range(3)), tuple(max(p[a] for p in cells) for a in range(3))) for sy,cells in farm.items()}
    cleanup = defaultdict(dict)
    for p in replacements:
        box = bounds.get(p[1]//16)
        if box and all(box[0][a] <= p[a] <= box[1][a] for a in range(3)):
            old = farm[p[1]//16].get(p,0)
            if old and old//16 not in (2,6,10,11,18,31,32,37,38,39,40,51,59,104,105,106,110,115,127,141,142,161,175,200,207,212):
                raise ValueError(f'Red-concrete replacement conflicts with a functional build block at {p}')
            farm[p[1]//16][p] = REPLACEMENT_STATE
        else:
            cleanup[p[0]//64,p[2]//64][p] = REPLACEMENT_STATE
    groups = [(f'RNG_Build_Y{sy*16}',cells) for sy,cells in sorted(farm.items())]
    groups += [(f'Cleanup_{i+1:02d}',cells) for i,(_,cells) in enumerate(sorted(cleanup.items()))]
    if not groups:
        raise ValueError('No build or replacement blocks to export')
    all_points = [p for _,cells in groups for p in cells]
    low_all = tuple(min(p[a] for p in all_points) for a in range(3))
    origin = corner  # Keep placement fixed across rescans; cleanup regions may have negative offsets.
    high = tuple(max(p[a] for p in all_points) for a in range(3))
    states = legacy_palette({0}|{v for _,cells in groups for v in cells.values()})
    xyz = lambda values: (10,{a:(3,v) for a,v in zip(('x','y','z'),values)})
    regions,boxes = {},[]
    total_volume,total_blocks = 0,0
    for name,cells in groups:
        low = tuple(min(p[a] for p in cells) for a in range(3))
        size = tuple(max(p[a] for p in cells)-low[a]+1 for a in range(3))
        top = tuple(low[a]+size[a]-1 for a in range(3))
        # Overlapping air regions can erase each other's blocks when placed.
        if any(all(low[a]<=b[1][a] and top[a]>=b[0][a] for a in range(3)) for b in boxes):
            raise ValueError('Cleanup zones overlap a build subregion; inspect this placement')
        boxes.append((low,top))
        rw,rh,rd = size;volume=rw*rh*rd
        total_volume+=volume;total_blocks+=len(cells)
        if len(groups)>32 or total_volume>16_777_216:
            raise ValueError('Combined subregions exceed the original client render budget')
        ids=[0]+sorted(set(cells.values())-{0});lookup={v:i for i,v in enumerate(ids)}
        bits=max(2,(len(ids)-1).bit_length());words=[0]*((volume*bits+63)//64)
        for (x,y,z),value in cells.items():
            offset=(((y-low[1])*rd+z-low[2])*rw+x-low[0])*bits
            word,shift=divmod(offset,64);v=lookup[value]
            words[word]|=(v<<shift)&((1<<64)-1)
            if shift+bits>64:words[word+1]|=v>>(64-shift)
        tiles=[]
        if name.startswith('RNG_Build_'):
            for tile in root['TileEntities'][1][1]:
                absolute=tuple(tile[a][1]+corner[i] for i,a in enumerate(('x','y','z')))
                if all(low[i]<=absolute[i]<=top[i] for i in range(3)):
                    tiles.append(dict(tile,**{a:(3,absolute[i]-low[i]) for i,a in enumerate(('x','y','z'))}))
        entities=[]
        if name.startswith('RNG_Build_'):
            for entity in root['Entities'][1][1]:
                absolute=tuple(entity['Pos'][1][1][i]+corner[i] for i in range(3))
                # Assign each entity once by its Y section, including cell-edge positions.
                if int(absolute[1] // 16) == int(name.removeprefix('RNG_Build_Y')) // 16:
                    entities.append(dict(entity, Pos=(9,(6,[absolute[i]-low[i] for i in range(3)]))))
        regions[name]=(10,{'Position':xyz(tuple(low[a]-origin[a] for a in range(3))), 'Size':xyz(size),
            'BlockStatePalette':(9,(10,[states[v] for v in ids])),
            'BlockStates':(12,b''.join(struct.pack('>Q',v) for v in words)),
            'TileEntities':(9,(10,tiles)), 'Entities':(9,(10,entities)), 'PendingBlockTicks':(9,(10,[]))})
    result={'Version':(3,4),'MinecraftDataVersion':(3,1343),'Regions':(10,regions),
        'Metadata':(10,{'Name':(8,'Pigman RNG build and replacements'),'Author':(8,'Threadstone research'),
            'Description':(8,'Complete RNG build and voxel-exact red-concrete replacements in one file.'),
            'RegionCount':(3,len(regions)),'TotalBlocks':(4,total_blocks),'TotalVolume':(4,total_volume),
            'TimeCreated':(4,0),'TimeModified':(4,0),'EnclosingSize':xyz(tuple(high[a]-low_all[a]+1 for a in range(3)))})}
    return write_nbt(result,root_name=''),origin,len(regions),total_volume


def mark_mob_clearance(schematic, plan):
    """Keep temporary excavation overlays separate from every final build block."""
    if worker := _native_worker():
        artifact, event = _native_request(worker, action='clearance', schematic=schematic, plan=plan)
        return artifact, event['plan']
    from rng_cleanup import cleanup_litematic
    positions = {tuple(map(int, p)) for p in re.findall(
        r'^  clear block ID \d+ at \((-?\d+), (-?\d+), (-?\d+)\)$', plan, re.M)}
    count = re.search(r'^Terrain clearance blocks: (\d+)$', plan, re.M)
    if not count or not positions or len(positions) != int(count[1]):
        raise ValueError('Terrain removal coordinates do not match the scanned clearance count.')
    build = read_nbt(schematic, root_name=None)
    if 'Regions' in build:
        origin = tuple(map(int, re.search(r'Litematic placement origin: (-?\d+), (-?\d+), (-?\d+)', plan).groups()))
    else:
        raw, origin, _, _ = combined_litematic(schematic, plan, [])
        build = read_nbt(raw, root_name=None)
    overlay, overlay_origin, _, _, _ = cleanup_litematic(positions)
    regions = build['Regions'][1]
    for name, (_, region) in read_nbt(overlay, root_name=None)['Regions'][1].items():
        for axis, key in enumerate(('x', 'y', 'z')):
            region['Position'][1][key] = (3, region['Position'][1][key][1] + overlay_origin[axis] - origin[axis])
        region['BlockStatePalette'][1][1][1] = {
            'Name': (8, 'minecraft:concrete'), 'Properties': (10, {'color': (8, 'red')})}
        regions[name.replace('Cleanup_', 'Terrain_Clearance_')] = (10, region)
    metadata = build['Metadata'][1]
    volume = sum(region[1]['Size'][1]['x'][1] * region[1]['Size'][1]['y'][1] * region[1]['Size'][1]['z'][1]
                 for region in regions.values())
    if len(regions) > 32 or volume > 16_777_216:
        raise ValueError('RNG build and terrain-removal subregions exceed the original client render budget.')
    metadata.update(Name=(8, 'RNG build and terrain-removal preview'),
                    Description=(8, 'Disable Terrain_Clearance regions before placing the farm. Red concrete marks terrain to remove.'),
                    RegionCount=(3, len(regions)), TotalVolume=(4, volume),
                    TotalBlocks=(4, metadata['TotalBlocks'][1] + len(positions)))
    for key in ('x', 'y', 'z'):
        low = min(region[1]['Position'][1][key][1] for region in regions.values())
        high = max(region[1]['Position'][1][key][1] + region[1]['Size'][1][key][1] for region in regions.values())
        metadata['EnclosingSize'][1][key] = (3, high - low)
    size = tuple(metadata['EnclosingSize'][1][key][1] for key in ('x', 'y', 'z'))
    plan = plan.replace('Combined dimensions:', 'Farm template dimensions:')
    summary = [
        f'Terrain removal overlay: {len(positions)} exact red-concrete markers in separate Terrain_Clearance subregions.',
        'ONE FILE: rng-combined.litematic contains the intact RNG build and the terrain-removal preview.',
        f'Litematic placement origin: {origin[0]}, {origin[1]}, {origin[2]} (unchanged farm anchor)',
        f'Combined dimensions: {size[0]} x {size[1]} x {size[2]} (enclosing subregion size)',
        f'Subregions: {len(regions)}; total allocated region volume: {volume}.',
        'Terrain_Clearance subregions are PREVIEW ONLY. Use them to locate terrain to remove or drain, then disable them before building or pasting RNG_Build subregions. Do not paste all regions together.',
        'The preview can overlap final farm blocks. Clear the marked terrain first; keep the final farm blocks at those coordinates. Remove any temporary red-concrete markers before operating the farm.',
        'Gold Cleanup subregions contain permanent RNG-consumer replacements. Keep them separate from temporary Terrain_Clearance previews; disable only Terrain_Clearance before final farm placement. At shared coordinates, the permanent Cleanup replacement remains after excavation.',
        'Keep relative subregion offsets unchanged and paste the farm with AIR IGNORED. These markers require removal, unlike Gold\'s permanent RNG-consumer replacements. No world blocks are edited by export.',
    ]
    return write_nbt(build, root_name=''), '\n'.join(summary) + '\n\n' + plan


def seed_marker_regions(positions, origin, max_regions, volume_budget):
    """Merge the cheapest sparse groups to fit the existing client limits; retain every voxel."""
    if max_regions<1 or volume_budget<1:
        raise ValueError('No client render budget remains for seed cleanup')
    buckets=defaultdict(list)
    for point in positions:
        buckets[point[0]//64,point[2]//64].append(point)
    if len(buckets)>512:
        raise ValueError('Seed cleanup geography exceeds the bounded region planner')
    def bounds(points):
        return tuple(min(p[a] for p in points) for a in range(3)),tuple(max(p[a] for p in points) for a in range(3))
    def volume(low,high):
        return (high[0]-low[0]+1)*(high[1]-low[1]+1)*(high[2]-low[2]+1)
    groups={index:(*bounds(points),points,0) for index,(_,points) in enumerate(sorted(buckets.items()))}
    pairs=[]
    def pair(i,j):
        low,high,_,version=groups[i]
        other_low,other_high,_,other_version=groups[j]
        merged_low=tuple(min(low[a],other_low[a]) for a in range(3))
        merged_high=tuple(max(high[a],other_high[a]) for a in range(3))
        cost=volume(merged_low,merged_high)-volume(low,high)-volume(other_low,other_high)
        heapq.heappush(pairs,(cost,i,j,version,other_version,merged_low,merged_high))
    if len(groups)>max_regions:
        for i in groups:
            for j in groups:
                if i<j:pair(i,j)
    while len(groups)>max_regions:
        while True:
            _,i,j,version,other_version,low,high=heapq.heappop(pairs)
            if i in groups and j in groups and groups[i][3]==version and groups[j][3]==other_version:break
        groups[i]=(low,high,groups[i][2]+groups[j][2],version+1);del groups[j]
        for other in groups:
            if other!=i:pair(min(i,other),max(i,other))
    if sum(volume(low,high) for low,high,_,_ in groups.values())>volume_budget:
        raise ValueError('Seed cleanup and build exceed the original client render volume')
    xyz=lambda values:(10,{axis:(3,value) for axis,value in zip(('x','y','z'),values)})
    regions={}
    for index,(_, (low,high,points,_)) in enumerate(sorted(groups.items()),1):
        width,height,depth=(high[a]-low[a]+1 for a in range(3))
        words=[0]*((width*height*depth*2+63)//64)
        for x,y,z in points:
            bit=(((y-low[1])*depth+z-low[2])*width+x-low[0])*2
            words[bit//64]|=1<<(bit%64)
        regions[f'Seed_Cleanup_Preview_{index:02d}']=(10,{
            'Position':xyz(tuple(low[a]-origin[a] for a in range(3))),
            'Size':xyz((width,height,depth)),
            'BlockStatePalette':(9,(10,[{'Name':(8,'minecraft:air')},
                {'Name':(8,'minecraft:concrete'),'Properties':(10,{'color':(8,'red')})}])),
            'BlockStates':(12,b''.join(struct.pack('>Q',word) for word in words)),
            'Entities':(9,(10,[])),'TileEntities':(9,(10,[])),'PendingBlockTicks':(9,(10,[]))})
    return regions


def mark_seed_cleanup(artifact, plan, positions):
    """Add independently switchable predicted replacements without changing build regions."""
    if not positions:
        return artifact
    if worker := _native_worker():
        artifact, _ = _native_request(worker, action='seed_cleanup', schematic=artifact,
                                      plan=plan, replacements=positions)
        return artifact
    build = read_nbt(artifact, root_name=None)
    if 'Regions' not in build:
        artifact, _, _, _ = combined_litematic(artifact, plan, {})
        build = read_nbt(artifact, root_name=None)
    match = re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)', plan)
    if not match:
        raise ValueError('Seed cleanup requires the original build placement anchor')
    origin = tuple(map(int, match.groups()))
    regions = build['Regions'][1]
    if any(name.startswith('Seed_Cleanup_') for name in regions):
        raise ValueError('Seed cleanup is already attached; prepare a fresh build')
    existing_volume=sum(region[1]['Size'][1]['x'][1]*region[1]['Size'][1]['y'][1]*region[1]['Size'][1]['z'][1]
                        for region in regions.values())
    regions.update(seed_marker_regions(positions,origin,32-len(regions),16_777_216-existing_volume))
    volume = sum(region[1]['Size'][1]['x'][1] * region[1]['Size'][1]['y'][1] * region[1]['Size'][1]['z'][1]
                 for region in regions.values())
    if len(regions) > 32 or volume > 16_777_216:
        raise ValueError('Seed cleanup and build exceed the original client render budget')
    metadata = build['Metadata'][1]
    metadata.update(Name=(8, 'RNG build and seed-predicted cleanup'),
                    Description=(8, 'Seed_Cleanup_Preview regions are predicted replacements; verify preimages and unresolved boundaries before editing.'),
                    RegionCount=(3, len(regions)), TotalVolume=(4, volume),
                    TotalBlocks=(4, metadata['TotalBlocks'][1] + len(positions)))
    for key in ('x', 'y', 'z'):
        low = min(region[1]['Position'][1][key][1] for region in regions.values())
        high = max(region[1]['Position'][1][key][1] + region[1]['Size'][1][key][1] for region in regions.values())
        metadata['EnclosingSize'][1][key] = (3, high - low)
    return write_nbt(build, root_name='')
