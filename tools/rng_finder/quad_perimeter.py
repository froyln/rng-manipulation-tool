"""Declared four-box perimeter geometry over the shared spawning cursor.

Opaque full cubes only. Lighting and existing-entity collisions remain explicit
scene facts: neither skylight propagation nor occupancy is guessed from geometry.
"""
import copy
import hashlib
import json
from pathlib import Path
import shutil

import quad_scene as model


def contains(box, pos):
    return all(box[i] <= pos[i] <= box[i+3] for i in range(3))


class Perimeter(model.Queries):
    def __init__(self, request):
        if type(request) is not dict or set(request) != {'schema','scene','geometry'} or request['schema'] != 'quad-perimeter-v1':
            raise ValueError('Expected quad-perimeter-v1 scene and geometry.')
        scene=copy.deepcopy(request['scene']);model.validate(scene)
        geometry=request['geometry']
        if type(geometry) is not dict or set(geometry) != {'bounds','cuboids','outside_list','provenance'}:
            raise ValueError('Declare finite bounds, opaque cuboids, outside_list and provenance.')
        if not isinstance(geometry['provenance'],str) or not geometry['provenance'].strip():
            raise ValueError('Geometry provenance required; synthetic boxes are not natural huts.')
        self.bounds=self.box(geometry['bounds'])
        if len(scene['huts']) != 4:raise ValueError('Declare exactly four structure boxes.')
        for hut in scene['huts']:
            entries=scene['species_lists'][hut['list_id']]
            if len(entries)!=1 or entries[0]['species']!='Witch' or entries[0]['weight']!=1:
                raise ValueError('Each perimeter hut requires native singleton Witch list.')
        if geometry['outside_list'] not in scene['species_lists']:raise ValueError('Declare actual outside biome list.')
        if type(geometry['cuboids']) is not list or len(geometry['cuboids'])>1000:raise ValueError('At most1000 disjoint cuboids.')
        self.cuboids=[]
        for item in geometry['cuboids']:
            if type(item) is not dict or set(item) != {'box','material'} or item['material'] not in ('stone','bedrock'):
                raise ValueError('Only explicit opaque full stone/bedrock cubes supported.')
            box=self.box(item['box'])
            if not contains(self.bounds,box[:3]) or not contains(self.bounds,box[3:]):raise ValueError('Cuboid outside geometry bounds.')
            if any(all(box[i]<=old[i+3] and old[i]<=box[i+3] for i in range(3)) for old,_ in self.cuboids):
                raise ValueError('Overlapping cuboids are ambiguous.')
            # Every non-bedrock upper face must admit feet inside a hut box.
            if item['material']=='stone' and not any(contains(h['box'],[box[0],box[4]+1,box[2]]) and contains(h['box'],[box[3],box[4]+1,box[5]]) for h in scene['huts']):
                raise ValueError('Spawnable upper face outside actual declared hut boxes; use bedrock for roofs/outside floor.')
            self.cuboids.append((box,item['material']))
        if self.bounds[1]!=0 or self.bounds[4]!=255:raise ValueError('Geometry bounds must cover Y0..255 for complete heightmaps.')
        super().__init__(scene);self.outside_list=geometry['outside_list']

    @staticmethod
    def box(value):
        if type(value) is not list or len(value)!=6 or any(type(n) is not int or abs(n)>30000000 for n in value) or any(value[i]>value[i+3] for i in range(3)):
            raise ValueError('Expected inclusive integer cuboid.')
        if not 0<=value[1]<=value[4]<=255:raise ValueError('Cuboid Y outside0..255.')
        return value

    def block(self,pos):
        if not 0<=pos[1]<=255:
            material='air'
        else:
            if not contains(self.bounds,pos):raise model.Missing('perimeter.geometry.outside_bounds_'+str(pos))
            material=next((material for box,material in self.cuboids if contains(box,pos)),'air')
        solid=material!='air'
        return dict(normal_cube=solid,block_normal_cube=solid,power=False,liquid=False,rail=False,top_solid=solid,forbidden_support=material=='bedrock',can_entity_spawn=solid)

    def lookup(self,name,pos):
        if name=='biomes' and ','.join(map(str,pos)) not in self.scene['biomes']:return self.outside_list
        return super().lookup(name,pos)

    def answer(self,query):
        if query['boundary']=='column_height':
            x,_,z=query['position']
            if not contains(self.bounds,[x,0,z]):raise model.Missing('perimeter.column.outside_bounds')
            height=max((box[4]+1 for box,_ in self.cuboids if box[0]<=x<=box[3] and box[2]<=z<=box[5]),default=0)
            self.scene['columns'][f'{x},{z}']=height
        return super().answer(query)


def calculate(request,emit=lambda *a,**k:None):
    queries=Perimeter(request)
    result=model.calculate(queries.scene,emit,queries=queries)
    result['perimeter_request']=request
    result['boundary']='Declared four-box opaque-cube perimeter; explicit lighting/collision facts required. No native membership or sustained production claim.'
    result['witch_insertions']=len(result['inserted_entities']) if result['status']!='unavailable' else None
    return result


def read_request(path):
    alias=Path(path).expanduser().absolute();resolved=alias.resolve()
    with resolved.open('rb') as stream:raw=stream.read(4*1024*1024+1)
    if len(raw)>4*1024*1024:raise ValueError('Perimeter request size limit4MiB.')
    return dict(request_path=str(alias),resolved_path=str(resolved),request_sha256=hashlib.sha256(raw).hexdigest()),model.loads(raw)


def validate_source(binding):
    current,_=read_request(binding['request_path'])
    if current!=binding:raise ValueError('Perimeter request changed. Run again before export.')


def run_path(path,output,emit):
    binding,request=read_request(path)
    return run(request,output,emit,binding)


def run(request,output,emit,binding=None):
    result=calculate(request,emit)
    if binding is not None:validate_source(binding)
    directory=Path(output);directory.mkdir(parents=True,exist_ok=False)
    plan='Quad Witch declared perimeter\n'+json.dumps(result,indent=2,sort_keys=True)+'\n'
    try:
        (directory/'pass-result.json').write_text(json.dumps(result,sort_keys=True)+'\n')
        (directory/'pass-result.txt').write_text(plan)
        snapshot=dict(registration_sha256=result['registration_sha256'],outputs={name:model.digest(directory/name) for name in ['pass-result.json','pass-result.txt']})
        if binding is not None:snapshot['request_binding']=binding
        (directory/'pass-snapshot.json').write_text(json.dumps(snapshot))
        if binding is not None:validate_source(binding)
    except BaseException:shutil.rmtree(directory);raise
    return dict(kind='result',plan=plan,coordinates=[],region=[],index=0,requirements=[result['boundary']])
