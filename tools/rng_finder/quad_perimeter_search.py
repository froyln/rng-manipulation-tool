"""Finite conditional spawning passes in a declared opaque sealed chamber."""
import copy
import hashlib
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess

import quad_perimeter as perimeter
import quad_scene as model
import quad_worker as schedule

MAX_CASES=64

def validation_metadata():
    return dict(current_request_validated=False, universal_score_validated=False,
                fixed_conditional_cohort_metric_validated=False,
                natural_geometry_independently_verified=False)


def validate(request):
    if type(request) is not dict or set(request)!={'schema','perimeter','chamber','entity_boxes','search'} or request['schema']!='quad-perimeter-search-v1':
        raise ValueError('Expected quad-perimeter-search-v1 perimeter/chamber/entity_boxes/search.')
    base=request['perimeter'];scene=base['scene'];model.validate(scene)
    if any(scene[name] for name in ['columns','blocks','biomes','lighting','collision','living_support']):
        raise ValueError('Candidate facts must come from physical geometry, not per-position oracle tables.')
    if base['geometry']['cuboids']:raise ValueError('Search builds enclosure and platform cuboids; template cuboids must be empty.')
    chamber=perimeter.Perimeter.box(request['chamber'])
    x,y,z,X,Y,Z=chamber
    if y!=0 or X-x<4 or Z-z<4 or Y<4:raise ValueError('Sealed chamber requires floorY0 and opaque roof/walls.')
    if base['geometry']['bounds']!=[x,0,z,X,255,Z]:raise ValueError('Bounds must exactly cover chamber X/Z and Y0..255.')
    if scene['thunder']:raise ValueError('Sealed-dark profile requires explicit no-thunder condition.')
    boxes=request['entity_boxes']
    if type(boxes) is not list or len(boxes)>10000:raise ValueError('Declare complete existing entity collision boxes.')
    for box in boxes:
        if type(box) is not list or len(box)!=6 or any(type(v) not in (int,float) or not math.isfinite(v) for v in box) or any(box[i]>box[i+3] for i in range(3)):
            raise ValueError('Invalid existing entity collision box.')
    s=request['search']
    if type(s) is not dict or set(s)!={'seed','region','radius','advance_start','advance_end','heights','time','skylight_subtracted'}:
        raise ValueError('Declare reset seed/region/radius/advances, feet heights, time and skylight subtraction.')
    if type(s['seed']) is not str or str(int(s['seed']))!=s['seed'] or not -(1<<63)<=int(s['seed'])<(1<<63):raise ValueError('Signed64 reset seed required.')
    if type(s['region']) is not list or len(s['region'])!=2 or any(type(n) is not int or abs(n)>23435 for n in s['region']):raise ValueError('Explicit reset region coordinates required.')
    if any(type(s[k]) is not int for k in ['radius','advance_start','advance_end','time','skylight_subtracted']):raise ValueError('Search ranges must be integers.')
    if not 0<=s['radius']<=2 or not 0<=s['advance_start']<=s['advance_end']<=1000:raise ValueError('Radius0..2; inclusive advances0..1000.')
    heights=s['heights']
    if type(heights) is not list or not heights or len(heights)>6 or any(type(h) is not int or not 2<=h<=253 for h in heights) or len(set(heights))!=len(heights):raise ValueError('Declare1..6 unique feet heights within2..253.')
    total=(2*s['radius']+1)**2*(s['advance_end']-s['advance_start']+1)*len(heights)
    if total>MAX_CASES or total*len(scene['chunks'])>MAX_CASES*225:raise ValueError('At most64 full-pass candidates; reduce regions, advances or heights.')
    if s['time']%24000!=18000 or s['skylight_subtracted']!=15:raise ValueError('This physical profile requires time18000 modulo24000 and skylight subtraction15.')
    if len(scene['huts'])!=4:raise ValueError('Exactly four native or explicitly synthetic hut boxes required.')
    for hut in scene['huts']:
        if not hut['provenance'].strip():raise ValueError('Each hut requires nonblank supplied geometry provenance.')
        b=hut['box']
        if not x<b[0]<=b[3]<X or not z<b[2]<=b[5]<Z or any(not b[1]<=h<=b[4] or h+1.95>Y for h in heights):
            raise ValueError('All platform feet must fit hut boxes and clear the opaque roof.')
    # Validate base list identities, bounds and singleton Witch membership too.
    perimeter.Perimeter(base)
    return total


def candidate(request,height,state):
    base=copy.deepcopy(request['perimeter']);base['scene']['world_state']=state
    x,y,z,X,Y,Z=request['chamber']
    cubes=[([x,0,z,X,0,Z],'bedrock'),([x,Y,z,X,Y,Z],'bedrock'),
           ([x,1,z,x,Y-1,Z],'bedrock'),([X,1,z,X,Y-1,Z],'bedrock'),
           ([x+1,1,z,X-1,Y-1,z],'bedrock'),([x+1,1,Z,X-1,Y-1,Z],'bedrock')]
    for hut in base['scene']['huts']:
        b=hut['box'];cubes.append(([b[0],height-1,b[2],b[3],height-1,b[5]],'stone'))
    base['geometry']['cuboids']=[dict(box=b,material=m) for b,m in cubes]
    return base


def f32(value):return struct.unpack('f',struct.pack('f',value))[0]
def intersects(a,b):return all(a[i]<b[i+3] and b[i]<a[i+3] for i in range(3))


class Physical(perimeter.Perimeter):
    def __init__(self,base,chamber,entity_boxes):
        super().__init__(base);self.chamber=chamber;self.entity_boxes=entity_boxes

    def lookup(self,name,pos):
        if name in ('lighting','living_support'):
            x,y,z,X,Y,Z=self.chamber
            if not x<pos[0]<X or not z<pos[2]<Z or not 0<pos[1]<Y:
                raise model.Missing('sealed_chamber.light_query_outside_dark_interior')
            return dict(sky=0,neighbor=0) if name=='lighting' else dict(light_brightness=0.0)
        return super().lookup(name,pos)

    def answer(self,query):
        if query['boundary'] in ('collision','collision_after_initialization'):
            if query['species']!='Witch':raise model.Missing('physical_collision.only_fresh_unmounted_Witch')
            p=query['position'];x=f32(f32(p[0])+.5);z=f32(f32(p[2])+.5);half=f32(.6)/2
            box=[x-half,p[1],z-half,x+half,p[1]+f32(1.95),z+half]
            for cx in range(math.floor(box[0]/16),math.floor(math.nextafter(box[3],-math.inf)/16)+1):
                for cz in range(math.floor(box[2]/16),math.floor(math.nextafter(box[5],-math.inf)/16)+1):
                    if (cx,cz) not in self.loaded or self.scene['population'].get(f'{cx},{cz}') is not True:
                        raise model.Missing('physical_collision.requires_loaded_populated_neighbor')
            b=self.scene['border']
            if box[0]<b[0] or box[3]>b[2] or box[2]<b[1] or box[5]>b[3]:raise model.Missing('physical_collision.world_border_entity_edge')
            # Full-cube intersection uses strict AABB boundaries, not feet-cell occupancy.
            cubes=([q[0],q[1],q[2],q[3]+1,q[4]+1,q[5]+1] for q,_ in self.cuboids)
            blocked=any(intersects(box,q) for q in cubes) or any(intersects(box,q) for q in self.entity_boxes)
            # Fresh unrelated riding roots do not fail checkNoEntityCollision in the pinned implementation.
            return str(not blocked).lower()
        return super().answer(query)


def schedule_rows(request):
    s=request['search'];model.identity();record=json.loads(model.REGISTRATION.read_text());engine=model.REPO/record['reset_engine']
    for x in range(s['region'][0]-s['radius'],s['region'][0]+s['radius']+1):
        for z in range(s['region'][1]-s['radius'],s['region'][1]+s['radius']+1):
            command=f"{s['seed']} {x} {z} {s['advance_start']} {s['advance_end']} bounded\n"
            output=subprocess.run([str(engine)],input=command,text=True,capture_output=True,check=True,timeout=10)
            rows=[json.loads(line) for line in output.stdout.splitlines()]
            if len(rows)!=s['advance_end']-s['advance_start']+1:raise ValueError('Incomplete reset schedule.')
            yield from rows


def evaluate(request,emit=lambda *a,**k:None,first_positive=False):
    total=validate(request);registration=model.identity()[1];rows=[];best=None;best_count=-1
    for entry in schedule_rows(request):
        for height in request['search']['heights']:
            base=candidate(request,height,entry['advance_state']);queries=Physical(base,request['chamber'],request['entity_boxes'])
            result=model.calculate(queries.scene,queries=queries)
            count=result['prefix_insertions'] if result['status']!='unavailable' else None
            per_hut=[sum(contains_entity(h['box'],e['position']) for e in result['inserted_entities']) for h in queries.scene['huts']]
            row=dict(schedule=entry,height=height,status=result['status'],reason=result['unavailable_reason'],modeled_insertions=count,per_hut=per_hut if count is not None else None,prefix_per_hut=per_hut,
                     event_sha256=hashlib.sha256(json.dumps(result['events'],sort_keys=True).encode()).hexdigest(),world_state=result['world_state'],global_state=result['global_state'])
            rows.append(row)
            if count is not None and count>best_count:
                best_count=count;best=dict(row=row,result=result,perimeter=base)
            emit('progress',stage=f"Perimeter candidate {len(rows)}/{total}; modeled insertions {count}; conditional declared scene.")
            if first_positive and count is not None and count>0:break
        if first_positive and best_count>0:break
    if model.identity()[1]!=registration:raise ValueError('Perimeter identity changed during candidate search. Run again.')
    return dict(schema='quad-perimeter-candidates-v1',request=request,candidates=rows,best=best,registration_sha256=registration,
                requested_candidates=total,evaluated_candidates=len(rows),selection='first favorable model state' if first_positive else 'maximum modeled insertions; first tie retained',
                score_validated=False,validation=validation_metadata(),assumptions='Sealed opaque chamber; time18000/skylight15/no block light; declared initial cap/order/border/player/UUID states; unticked fresh unrelated Witch roots; supplied entity collision boxes complete; synthetic structures remain synthetic; not sustained production.')


def contains_entity(box,pos):return all(box[i]<=math.floor(pos[i])<=box[i+3] for i in range(3))


def apply_form(request,values):
    request=copy.deepcopy(request)
    if values is None:return request
    if values['quad_search'] not in ('Known region','Region radius'):raise ValueError('Choose Known region or Region radius.')
    center=[int(n.strip()) for n in values['quad_center'].split(',')]
    if len(center)!=2 or any(abs(n)>30000000 for n in center):raise ValueError('Enter reset-center block X,Z within world bounds.')
    request['search'].update(seed=values['quad_seed'],region=[n//1280 for n in center],radius=0 if values['quad_search']=='Known region' else int(values['quad_radius']),
                             advance_start=int(values['quad_low']),advance_end=int(values['quad_high']),heights=[int(n.strip()) for n in values['quad_heights'].split(',')])
    return request


def run_path(path,output,emit,values=None):
    binding,request=perimeter.read_request(path);request=apply_form(request,values);result=evaluate(request,emit);perimeter.validate_source(binding)
    directory=Path(output);directory.mkdir(parents=True,exist_ok=False)
    lines=['Conditional four-hut perimeter candidates',f"Evaluated {result['evaluated_candidates']}/{result['requested_candidates']} finite candidates.",'Counts describe one declared spawning invocation; current candidate scores and sustained yield are not validated.','Local calculator build. No native validation for this request.',result['assumptions']]
    if result['best'] is None:
        lines.append('No complete candidate. First unavailable branch: '+result['candidates'][0]['reason'])
    else:
        best=result['best'];row=best['row'];entry=row['schedule']
        lines.append(f"Best modeled insertions: {row['modeled_insertions']}; reset region {entry['region']}; raw advance {entry['advance']}; platform feet Y{row['height']}.")
        for i,(hut,count) in enumerate(zip(best['perimeter']['scene']['huts'],row['per_hut'])):
            lines.append(f"Hut {i+1}, declared box {hut['box']}: {count} modeled insertions.")
    lines.extend(['Geometry provenance: '+request['perimeter']['geometry']['provenance'],'First20 candidate summaries; export JSON for full events and geometry.',json.dumps(result['candidates'][:20],indent=2,sort_keys=True)])
    plan='\n'.join(lines)+'\n'
    try:
        (directory/'pass-result.json').write_text(json.dumps(result,sort_keys=True)+'\n');(directory/'pass-result.txt').write_text(plan)
        snapshot=dict(registration_sha256=result['registration_sha256'],request_binding=binding,outputs={n:model.digest(directory/n) for n in ['pass-result.json','pass-result.txt']})
        (directory/'pass-snapshot.json').write_text(json.dumps(snapshot));perimeter.validate_source(binding)
    except BaseException:shutil.rmtree(directory);raise
    return dict(kind='result',plan=plan,coordinates=[],region=[],index=0,requirements=[result['assumptions']])


def prepare(declaration):
    fields={'schema','origin','provenance','scene','huts','chamber','entity_boxes','search','outside_list'}
    if type(declaration) is not dict or set(declaration)!=fields or declaration['schema']!='quad-perimeter-declaration-v1':
        raise ValueError('Expected quad-perimeter-declaration-v1 with origin/provenance/scene/huts/chamber/entity_boxes/search/outside_list.')
    if declaration['origin'] not in ('declared_natural','synthetic'):raise ValueError('Declare natural geometry or synthetic origin explicitly.')
    if type(declaration['provenance']) is not str or not declaration['provenance'].strip():raise ValueError('Declare geometry provenance.')
    scene=copy.deepcopy(declaration['scene'])
    if type(scene) is not dict or scene.get('huts')!=[]:raise ValueError('Runtime scene.huts must be empty; supply four huts separately.')
    if scene.get('interpretation')!='declared_scene_model':raise ValueError('Prepare requires declared inputs; captured oracle replays cannot become natural-geometry declarations.')
    if type(declaration['huts']) is not list:raise ValueError('Supply four hut objects.')
    scene['huts']=copy.deepcopy(declaration['huts'])
    label='USER-DECLARED NATURAL; independently unverified: ' if declaration['origin']=='declared_natural' else 'SYNTHETIC: '
    for hut in scene['huts']:
        if type(hut) is not dict or type(hut.get('provenance')) is not str or not hut['provenance'].strip():raise ValueError('Each supplied hut requires provenance.')
        hut['provenance']=label+hut['provenance']
    scene['scene_domain']='declared_vanilla_scene' if declaration['origin']=='declared_natural' else 'synthetic_property_fixture'
    chamber=perimeter.Perimeter.box(declaration['chamber'])
    x,y,z,X,Y,Z=chamber
    result=dict(schema='quad-perimeter-search-v1',perimeter=dict(schema='quad-perimeter-v1',scene=scene,geometry=dict(bounds=[x,0,z,X,255,Z],cuboids=[],outside_list=declaration['outside_list'],provenance=label+declaration['provenance'])),chamber=chamber,entity_boxes=declaration['entity_boxes'],search=declaration['search'])
    validate(result)
    return result


def main():
    import argparse
    parser=argparse.ArgumentParser(description='Conditional Java1.12.2 sealed-dark four-hut perimeter planner; no seed discovery or live-state recovery.')
    mode=parser.add_mutually_exclusive_group(required=True);mode.add_argument('--prepare',type=Path);mode.add_argument('--input',type=Path)
    parser.add_argument('--output',required=True,type=Path);args=parser.parse_args()
    try:
        if args.prepare:
            binding,declaration=perimeter.read_request(args.prepare);result=prepare(declaration);perimeter.validate_source(binding)
            created=False
            try:
                with args.output.open('x') as stream:created=True;json.dump(result,stream,indent=2,sort_keys=True);stream.write('\n')
                perimeter.validate_source(binding)
            except BaseException:
                if created:args.output.unlink(missing_ok=True)
                raise
            print(json.dumps(dict(status='prepared',request_path=str(args.output),geometry_independently_verified=False)))
        else:print(json.dumps(run_path(args.input,args.output,lambda *a,**k:None)))
    except (ValueError,TypeError,KeyError,RecursionError,OSError,subprocess.SubprocessError) as error:
        print(json.dumps(dict(status='invalid',reason=str(error))));raise SystemExit(2)

if __name__=='__main__':main()
