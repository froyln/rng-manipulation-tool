"""Finite conditional general-biome Witch comparison over the registered cursor."""
import copy
import json
import os
import platform
import resource
import shutil
import signal
import re
import math
import struct
import subprocess
import time
from pathlib import Path

import quad_scene as model
import quad_perimeter as files
import quad_perimeter_search as resets

REGISTRATION=model.REPO/'tools/rng_finder/target/advanced.json'


def identity():
    model.identity()
    registration=model.loads(REGISTRATION.read_text())
    if registration['parent_registration_sha256']!=model.digest(model.REGISTRATION):raise ValueError('Advanced Witch parent registration changed.')
    for name,expected in registration['files'].items():
        if model.digest(model.REPO/name)!=expected:raise ValueError('Advanced Witch registered input changed: '+name)
    return model.digest(REGISTRATION)


def validate_snapshot(source):
    model.validate_snapshot(source)
    snapshot=model.loads((Path(source)/'advanced-snapshot.json').read_text())
    if snapshot['registration_sha256']!=identity():raise ValueError('Advanced Witch registration changed; run again.')
    with (Path(source)/'pass-result.json').open('rb') as stream:raw=stream.read(16*1024*1024+1)
    if len(raw)>16*1024*1024:raise ValueError('Advanced Witch result exceeds16MiB.')
    result=model.loads(raw);validate(result['request'])
    if result['advanced_registration_sha256']!=identity():raise ValueError('Advanced Witch result registration changed.')


DEPENDENCIES = {
    'dark_portal': 'unavailable: no measured persistent legitimate dark portal construction',
    'recurring_reset': 'unavailable: no measured ordinary late-load/unload cycle',
    'transport_cap_kill_collection': 'unavailable: no measured complete cycle',
    'live_state_recovery': 'unavailable: supplied states only',
}


class GeneralGeometry(resets.Physical):
    """Reuse opaque-cube queries, with explicitly assumed laboratory darkness.

    Fresh supported subclasses use their native binary32 body dimensions.
    Equipment, riders and other unsupported initialization branches still stop.
    Geometry never infers a persistent dark portal.
    """
    def answer(self, query):
        pos=query['position'];boundary=query['boundary'];species=query['species']
        if boundary in ('slime_context','slime_support'):
            chunk=pos[0]//16,pos[2]//16
            if chunk not in self.loaded or self.scene['population'].get(f'{chunk[0]},{chunk[1]}') is not True:
                raise model.Missing('Slime.requires_loaded_populated_chunk')
            if self.slime_context is None:raise model.Missing('Slime.actual_world_seed_and_DEFAULT_Plains_context_required')
            if boundary=='slime_context':return self.slime_context['world_seed']
            # Native Block.canEntitySpawn returns true for this profile's air, stone and bedrock.
            self.block([pos[0],pos[1]-1,pos[2]]) # Enforce the declared geometry boundary.
            return 'true'
        if boundary=='initialization_facts' and self.initialization is not None:
            chunk=pos[0]//16,pos[2]//16
            if chunk not in self.loaded or self.scene['population'].get(f'{chunk[0]},{chunk[1]}') is not True:
                raise model.Missing('initialization.requires_loaded_populated_chunk')
            return struct.pack('>f',self.initialization['clamped_additional_difficulty']).hex()+' '+str(self.initialization['halloween']).lower()
        if boundary in ('collision','collision_after_initialization') and species in ('Creeper','Skeleton','Zombie','Spider','Slime'):
            width,height={'Creeper':(.6,1.7),'Skeleton':(.6,1.99),'Zombie':(.6,1.95),'Spider':(1.4,.9),'Slime':(.6,1.8)}[species]
            if species=='Slime' and boundary=='collision_after_initialization':
                size=self.variants.get(self.ordinal-1,{}).get('slime_size')
                if size not in (1,2,4):raise model.Missing('Slime.initialized_size_required')
                width=height=resets.f32(resets.f32(.51000005)*size)
            half=resets.f32(width)/2;height=resets.f32(height)
            if boundary=='collision_after_initialization' and self.variants.get(self.ordinal-1,{}).get('child'):
                half/=2;height/=2
            x=resets.f32(resets.f32(pos[0])+.5);z=resets.f32(resets.f32(pos[2])+.5)
            box=[x-half,pos[1],z-half,x+half,pos[1]+height,z+half]
            for cx in range(math.floor(box[0]/16),math.floor(math.nextafter(box[3],-math.inf)/16)+1):
                for cz in range(math.floor(box[2]/16),math.floor(math.nextafter(box[5],-math.inf)/16)+1):
                    if (cx,cz) not in self.loaded or self.scene['population'].get(f'{cx},{cz}') is not True:
                        raise model.Missing('physical_collision.requires_loaded_populated_neighbor')
            border=self.scene['border']
            if box[0]<border[0] or box[3]>border[2] or box[2]<border[1] or box[5]>border[3]:
                raise model.Missing('physical_collision.world_border_entity_edge')
            cubes=([b[0],b[1],b[2],b[3]+1,b[4]+1,b[5]+1] for b,_ in self.cuboids)
            return str(not any(resets.intersects(box,b) for b in cubes) and not any(resets.intersects(box,b) for b in self.entity_boxes)).lower()
        if query['boundary']=='gaussian_strict_multiplier' and self.scene['entity_policy'].get('strict_math')=='pinned_jdk8':
            import advanced_strict_math
            try:return advanced_strict_math.multiplier(query['species'])
            except (OSError,ValueError,subprocess.SubprocessError) as error:
                raise model.Missing('Gaussian.Advanced_current_JDK_backend_unavailable_'+str(error)) from None
        return super().answer(query)

    def __init__(self, scene, geometry):
        fields={'bounds','cuboids','chamber','entity_boxes','outside_list','provenance'}
        if type(geometry) is not dict or not fields<=set(geometry) or set(geometry)-fields-{'initialization','slime_context'}:
            raise ValueError('Geometry requires bounds/cuboids/chamber/entity_boxes/outside_list/provenance.')
        self.initialization=geometry.get('initialization')
        if self.initialization is not None:
            facts=self.initialization
            if type(facts) is not dict or set(facts)!={'clamped_additional_difficulty','halloween'} or type(facts['halloween']) is not bool or type(facts['clamped_additional_difficulty']) not in (int,float) or not math.isfinite(facts['clamped_additional_difficulty']) or not 0<=facts['clamped_additional_difficulty']<=1:
                raise ValueError('Initialization requires explicit difficulty0..1 and boolean Halloween state.')
            declared=scene.get('initialization',{})
            if type(declared) is not dict or any(value!=facts for value in declared.values()):
                raise ValueError('Uniform initialization contradicts declared position facts.')
        self.slime_context=geometry.get('slime_context')
        if self.slime_context is not None:
            facts=self.slime_context
            if type(facts) is not dict or set(facts)!={'world_seed','terrain','biome'} or facts['terrain']!='DEFAULT' or facts['biome']!='plains' or type(facts['world_seed']) is not str or not re.fullmatch(r'0|-?[1-9][0-9]*',facts['world_seed']) or not -(1<<63)<=int(facts['world_seed'])<(1<<63):
                raise ValueError('Slime context requires actual signed64 world seed, DEFAULT terrain and Plains biome.')
        if not isinstance(geometry['provenance'],str) or not geometry['provenance'].strip():raise ValueError('Geometry provenance required.')
        self.bounds=files.Perimeter.box(geometry['bounds']);self.chamber=files.Perimeter.box(geometry['chamber'])
        if self.bounds[1]!=0 or self.bounds[4]!=255:raise ValueError('Complete Y0..255 geometry required.')
        if not files.contains(self.bounds,self.chamber[:3]) or not files.contains(self.bounds,self.chamber[3:]):raise ValueError('Chamber outside geometry bounds.')
        if geometry['outside_list'] not in scene['species_lists']:raise ValueError('Unknown outside biome list.')
        if type(geometry['cuboids']) is not list or len(geometry['cuboids'])>1000:raise ValueError('At most1000 opaque cuboids.')
        self.cuboids=[]
        for item in geometry['cuboids']:
            if type(item) is not dict or set(item)!={'box','material'} or item['material'] not in ('stone','bedrock'):raise ValueError('Only opaque stone/bedrock cubes; portals remain unsupported.')
            box=files.Perimeter.box(item['box'])
            if not files.contains(self.bounds,box[:3]) or not files.contains(self.bounds,box[3:]):raise ValueError('Cuboid outside bounds.')
            if any(all(box[i]<=old[i+3] and old[i]<=box[i+3] for i in range(3)) for old,_ in self.cuboids):raise ValueError('Overlapping cuboids.')
            self.cuboids.append((box,item['material']))
        self.entity_boxes=geometry['entity_boxes']
        if type(self.entity_boxes) is not list or len(self.entity_boxes)>1000 or any(type(b) is not list or len(b)!=6 or any(type(n) not in (int,float) or not -30000000<=n<=30000000 for n in b) or any(b[i]>=b[i+3] for i in range(3)) for b in self.entity_boxes):raise ValueError('Supply finite existing entity AABBs.')
        x,y,z,X,Y,Z=self.chamber
        if y!=0:raise ValueError('Laboratory chamber must start at Y0.')
        # The inherited light provider assumes an opaque enclosure. Require its
        # roof, floor and four walls to exist jointly, not separately per branch.
        walls=[[x,0,z,X,0,Z],[x,Y,z,X,Y,Z],[x,1,z,x,Y-1,Z],[X,1,z,X,Y-1,Z],[x+1,1,z,X-1,Y-1,z],[x+1,1,Z,X-1,Y-1,Z]]
        if any(not any(files.contains(b,w[:3]) and files.contains(b,w[3:]) for b,_ in self.cuboids) for w in walls):raise ValueError('Declare complete opaque laboratory floor/roof/walls.')
        model.Queries.__init__(self,copy.deepcopy(scene));self.outside_list=geometry['outside_list']


def validate(request):
    if type(request) is not dict or set(request) != {'schema', 'search', 'scenes', 'geometries', 'global_states', 'ensemble_provenance'} or request['schema'] != 'advanced-witch-v1':
        raise ValueError('Expected advanced-witch-v1: search, scenes, geometries, global_states, ensemble_provenance.')
    if not isinstance(request['ensemble_provenance'], str) or not request['ensemble_provenance'].strip():
        raise ValueError('Declare how the equally weighted joint global states were selected.')
    states = request['global_states']
    if type(states) is not list or not 1 <= len(states) <= 8 or any(type(s) is not str or not re.fullmatch(r'0|[1-9][0-9]{0,14}',s) or int(s)>model.MASK for s in states) or len({int(s) for s in states}) != len(states):
        raise ValueError('Supply 1..8 unique canonical internal48 global states: ASCII unsigned decimal, no signs or leading zeroes except 0.')
    scenes = request['scenes']
    if type(scenes) is not list or not 1 <= len(scenes) <= 4:
        raise ValueError('Supply 1..4 whole joint geometry scenes.')
    if type(request['geometries']) is not list or len(request['geometries'])!=len(scenes):raise ValueError('Supply one joint geometry per scene (null uses individual query facts).')
    for scene,geometry in zip(scenes,request['geometries']):
        model.validate(scene)
        if geometry is not None:GeneralGeometry(scene,geometry)
        if scene['interpretation'] != 'declared_scene_model':
            raise ValueError('Oracle replay cannot become a prospective geometry candidate.')
        if len(scene['chunks']) > 16:
            raise ValueError('Experimental comparison admits at most 16 ordered chunks per scene.')
    s=request['search']
    if type(s) is not dict or set(s) != {'seed','region','radius','advance_start','advance_end'}:
        raise ValueError('Declare seed, region, radius and inclusive raw advance_start/end.')
    if type(s['seed']) is not str or not s['seed'].lstrip('-').isdecimal() or not -(1<<63)<=int(s['seed'])<(1<<63):
        raise ValueError('Numeric signed64 world seed required.')
    if type(s['region']) is not list or len(s['region']) != 2 or any(type(n) is not int or abs(n)>23437 for n in s['region']):
        raise ValueError('Supply two mansion region coordinates within world bounds.')
    if any(type(s[k]) is not int for k in ('radius','advance_start','advance_end')) or not 0<=s['radius']<=1 or not 0<=s['advance_start']<=s['advance_end']<=1000:
        raise ValueError('Radius0..1 and advances0..1000 required.')
    total=(2*s['radius']+1)**2*(s['advance_end']-s['advance_start']+1)*len(states)*len(scenes)
    if total>32:raise ValueError('At most 32 scene/reset/global trajectories per request.')
    return total


def calculate(request, emit):
    current=identity();total=validate(request); registration=model.identity()[1]; start=time.monotonic(); cpu=time.process_time(); rows=[]
    # Linux desktop worker already owns process-group cancellation; an alarm also
    # bounds a stalled cursor read and runs its existing finally/kill cleanup.
    def expired(*_):raise ValueError('Advanced Witch comparison exceeded 60 seconds; no complete result.')
    previous=signal.signal(signal.SIGALRM, expired); signal.setitimer(signal.ITIMER_REAL,60)
    try:
        for reset in resets.schedule_rows(request):
            for index, original in enumerate(request['scenes']):
                samples=[]
                for state in request['global_states']:
                    scene=copy.deepcopy(original);scene.update(world_state=reset['advance_state'],global_state=state)
                    geometry=request['geometries'][index]
                    queries=None if geometry is None else GeneralGeometry(scene,geometry)
                    result=model.calculate(scene,queries=queries,profile='advanced')
                    complete=result['status']!='unavailable'
                    witches=sum(e['species']=='Witch' for e in result['inserted_entities'])
                    others=len(result['inserted_entities'])-witches
                    samples.append(dict(initial_global_state=state,complete=complete,witch_insertions=witches if complete else None,other_insertions=others if complete else None,prefix_witch_insertions=witches,prefix_other_insertions=others,result=result))
                    emit('progress',stage=f'Advanced Witch trajectory {sum(len(r["samples"]) for r in rows)+len(samples)}/{total}')
                rows.append(dict(scene_index=index,reset=reset,samples=samples,ensemble_mean=sum(s['witch_insertions'] for s in samples)/len(samples) if all(s['complete'] for s in samples) else None,ensemble_other_mean=sum(s['other_insertions'] for s in samples)/len(samples) if all(s['complete'] for s in samples) else None))
    finally:
        signal.setitimer(signal.ITIMER_REAL,0);signal.signal(signal.SIGALRM,previous)
    if model.identity()[1]!=registration or identity()!=current:raise ValueError('Registered engine changed during comparison.')
    complete=[r for r in rows if r['ensemble_mean'] is not None]
    return dict(schema='advanced-witch-result-v1',request=request,candidates=rows,best=max(complete,key=lambda r:r['ensemble_mean']) if complete else None,
                registration_sha256=registration,physical_dependencies=DEPENDENCIES,
                advanced_registration_sha256=current,
                current_score_validated=False,universal_score_validated=False,
                interpretation='Equal-weight finite joint global-state ensemble mean; not exact expectation, optimized universal score, births/tick or sustained rate. Each scene is a supplied geometry/order prefix.',
                conditions=dict(platform=platform.platform(),processor=platform.processor(),logical_cpus=os.cpu_count(),python_cpu_seconds=time.process_time()-cpu,elapsed_seconds=time.monotonic()-start,peak_rss_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,trajectories=total))


def apply_form(request, values):
    request=copy.deepcopy(request)
    if values is None:return request
    center=[int(n.strip()) for n in values['quad_center'].split(',')]
    if len(center)!=2 or any(abs(n)>30000000 for n in center):raise ValueError('Reset center requires block X,Z within world bounds.')
    request['search'].update(seed=values['quad_seed'],region=[n//1280 for n in center],radius=int(values['quad_radius']),advance_start=int(values['quad_low']),advance_end=int(values['quad_high']))
    request['global_states']=[n.strip() for n in values['advanced_globals'].split(',')]
    request['ensemble_provenance']='User-selected equal-weight joint global-state trajectories from desktop form; not a representative or exact probability law.'
    return request


def prepare(values):
    """Build a declared laboratory request from ordinary dimensions and choices."""
    identity()
    if values.get('advanced_profile')!='Controlled unticked laboratory':
        raise ValueError('Natural acquisition is unavailable: no terrain/structure/order/live-RNG recovery is implemented.')
    template=model.loads((Path(__file__).parent/'examples/advanced-witch.json').read_text())
    def numbers(raw,count,integer=True):
        parts=raw.split(',');result=[int(s.strip()) if integer else float(s.strip()) for s in parts]
        if len(result)!=count or any(not math.isfinite(n) or abs(n)>30000000 for n in result):raise ValueError('Invalid finite coordinate list.')
        return result
    chamber=numbers(values['advanced_chamber'],5);x,z,X,Z,roof=chamber
    if not x+2<=X or not z+2<=Z or not 4<=roof<=254:raise ValueError('Chamber needs interior cells and roofY4..254.')
    player=numbers(values['quad_afk'],3,False);spawn=numbers(values['advanced_spawn'],3)
    if not 0<=player[1]<=255 or not 0<=spawn[1]<=255:raise ValueError('Player/spawn Y must be0..255.')
    if values['advanced_biome']!='Plains default515':raise ValueError('Only declared default Plains monster list515/Witch5 is available.')
    scene=copy.deepcopy(template['scenes'][0]);scene['players']=[dict(position=player,spectator=False)];scene['spawn']=spawn
    scene['provenance']='Builder-controlled unticked laboratory: assumed prepared/populated chunks, opaque darkness, no outside consumers; not natural acquisition.'
    if values['advanced_order']=='Fresh Java8 inferred prefix':
        model.identity()
        engine=model.REPO/model.loads(model.REGISTRATION.read_text())['reset_engine']
        px,pz=math.floor(player[0]/16),math.floor(player[2]/16)
        chunks=[(px+dx,pz+dz) for dx in range(-7,8) for dz in range(-7,8)]
        reply=subprocess.run([str(engine)],input=''.join(f'hash {a} {b}\n' for a,b in chunks),text=True,capture_output=True,check=True,timeout=5)
        hashes=[int(v) for v in reply.stdout.splitlines()]
        if len(hashes)!=225:raise ValueError('Incomplete registered chunk hashes.')
        count=int(values['advanced_prefix'])
        if not 1<=count<=16:raise ValueError('Prefix length must be1..16.')
        # Same fresh one-player capacity/X-outer insertion inference as quad_worker.
        scene['chunks']=[list(p) for _,p in sorted(zip(hashes,chunks),key=lambda item:item[0]&511)][:count]
        origin='synthetic';provenance='Fresh Java8 capacity512/X-outer insertion inference; historical retained-set order unverified.'
    elif values['advanced_order']=='Declared ordered prefix':
        scene['chunks']=[numbers(p,2) for p in values['advanced_chunks'].split(';')]
        origin='declared';provenance='User-declared ordered finite prefix; no independent history/acquisition validation.'
    else:raise ValueError('Choose declared prefix or fresh Java8 inferred prefix.')
    if any(not x<=a*16-20 or not a*16+35<=X or not z<=b*16-20 or not b*16+35<=Z for a,b in scene['chunks']):raise ValueError('Chamber must cover each sampled chunk plus the20-block maximum pack walk margin.')
    loaded=sorted({(a+dx,b+dz) for a,b in scene['chunks'] for dx in range(-2,3) for dz in range(-2,3)})
    scene['chunk_policy']=dict(order_origin=origin,loaded_and_sent=[list(p) for p in loaded],counting_provenance=provenance+' Counted footprint289 is a declared isolated-player laboratory assumption.')
    scene['population']={f'{a},{b}':True for a,b in loaded}
    scene['category']=dict(flags=[True,False,False],counted_chunks=289,initial_monsters=0)
    scene['huts']=[]
    if len(values.get('advanced_huts',''))>4096:raise ValueError('At most4096 hut-input characters.')
    for i,line in enumerate(values.get('advanced_huts','').replace('|','\n').splitlines()):
        if not line.strip():continue
        box,facing=line.split(';');scene['huts'].append(dict(box=numbers(box,6),facing=facing.strip(),list_id='witch',provenance='Explicit user-declared synthetic hut component; no natural discovery.'))
    policy=values['advanced_entity']
    if policy not in ('Controlled fresh empty-cache','Unavailable'):raise ValueError('Choose an explicit entity RNG/cache assumption.')
    base=int(values['advanced_entity_base'])
    if not 0<=base<(1<<63)-256:raise ValueError('Entity external base must be0..2^63-257.')
    scene['entity_policy'].update(assignment='declared_constructor_states' if policy.startswith('Controlled') else 'unavailable',states=[str(((base+i)^25214903917)&model.MASK) for i in range(256)] if policy.startswith('Controlled') else [],gaussian_cache='empty' if policy.startswith('Controlled') else 'unknown')
    template['scenes']=[];template['geometries']=[]
    if len(values['advanced_layers'])>4096 or len(values['advanced_layers'].split(';'))>4:raise ValueError('At most4 finite geometry alternatives,4096 layer-input characters.')
    for raw in values['advanced_layers'].split(';'):
        feet=[] if raw.strip().lower()=='none' else numbers(raw,len(raw.split(',')))
        if len(set(feet))!=len(feet) or any(not 2<=h or h+1.95>roof for h in feet) or any(abs(a-b)<3 for i,a in enumerate(feet) for b in feet[i+1:]):raise ValueError('Layer feet need support/head clearance and separation>=3; use none for no platforms.')
        cubes=[([x,0,z,X,0,Z],'bedrock'),([x,roof,z,X,roof,Z],'bedrock'),([x,1,z,x,roof-1,Z],'bedrock'),([X,1,z,X,roof-1,Z],'bedrock'),([x+1,1,z,X-1,roof-1,z],'bedrock'),([x+1,1,Z,X-1,roof-1,Z],'bedrock')]+[([x+1,h-1,z+1,X-1,h-1,Z-1],'stone') for h in feet]
        template['scenes'].append(copy.deepcopy(scene));template['geometries'].append(dict(bounds=[x,0,z,X,255,Z],chamber=[x,0,z,X,roof,Z],cuboids=[dict(box=b,material=m) for b,m in cubes],entity_boxes=[],outside_list='general',provenance='Builder opaque-cube laboratory profile; assumed darkness and empty initial entity registry, not measured physical acquisition.'))
        if values.get('advanced_local_difficulty','').strip():
            calendar=values.get('advanced_halloween')
            if calendar not in ('false','true'):raise ValueError('Declare Halloween as false or true; it is not inferred from game time.')
            template['geometries'][-1]['initialization']=dict(clamped_additional_difficulty=float(values['advanced_local_difficulty']),halloween=calendar=='true')
        if values.get('advanced_slime_seed','').strip():
            template['geometries'][-1]['slime_context']=dict(world_seed=values['advanced_slime_seed'].strip(),terrain='DEFAULT',biome='plains')
    result=apply_form(template,values)
    example=model.loads((Path(__file__).parent/'examples/advanced-witch-general-positive-form.json').read_text())
    if all(values.get(key)==value for key,value in example.items()) and not values.get('advanced_local_difficulty','').strip() and not values.get('advanced_slime_seed','').strip():
        result['ensemble_provenance']='Retrospective recorded no-hut LAB A/B reconstruction with an RNG-equivalent reset seed and supplied global/entity states; selected favorable example, not natural acquisition or a random probability sample.'
    validate(result);return result


def run_path(path, output, emit, values=None):
    if values is not None and values.get('advanced_input')=='Build laboratory inputs':
        path=Path(__file__).parent/'examples/advanced-witch.json'
    binding,request=files.read_request(path)
    # Apply O14's reviewed finite-number constraint; no native log parsing occurs here.
    def finite(value):
        import math
        if isinstance(value,float) and not math.isfinite(value):raise ValueError('Nonfinite Advanced Witch number.')
        if isinstance(value,dict):
            for v in value.values():finite(v)
        elif isinstance(value,list):
            for v in value:finite(v)
    finite(request)
    request=prepare(values) if values is not None and values.get('advanced_input')=='Build laboratory inputs' else apply_form(request,values)
    result=calculate(request,emit);files.validate_source(binding)
    raw=json.dumps(result,sort_keys=True,allow_nan=False)+'\n'
    if len(raw.encode())>16*1024*1024:raise ValueError('Comparison exceeds 16MiB result limit; reduce trajectories/chunks.')
    summaries=[dict(scene_index=r['scene_index'],reset=r['reset'],ensemble_mean=r['ensemble_mean'],ensemble_other_mean=r['ensemble_other_mean'],
                    unavailable=[s['result'].get('unavailable_reason') for s in r['samples'] if not s['complete']]) for r in result['candidates']]
    plan='Advanced Witch RNG — conditional comparison\n'+result['interpretation']+'\n'+request['ensemble_provenance']+'\n'+json.dumps(dict(candidates=summaries,physical_dependencies=DEPENDENCIES,conditions=result['conditions']),indent=2,sort_keys=True)+'\nFull trajectories and supplied geometry are in the JSON export.\n'
    directory=Path(output);directory.mkdir(parents=True,exist_ok=False)
    try:
        (directory/'pass-result.json').write_text(raw)
        (directory/'pass-result.txt').write_text(plan)
        snapshot=dict(registration_sha256=result['registration_sha256'],advanced_registration_sha256=result['advanced_registration_sha256'],request_binding=binding,outputs={n:model.digest(directory/n) for n in ('pass-result.json','pass-result.txt')})
        (directory/'pass-snapshot.json').write_text(json.dumps(snapshot));files.validate_source(binding)
        (directory/'advanced-snapshot.json').write_text(json.dumps(dict(registration_sha256=result['advanced_registration_sha256'])))
        validate_snapshot(directory)
    except BaseException:
        shutil.rmtree(directory);raise
    return dict(kind='result',plan=plan,coordinates=[],region=[],index=0,requirements=[result['interpretation'],*DEPENDENCIES.values()])


if __name__=='__main__':
    import argparse
    import subprocess
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--input',required=True,type=Path)
    parser.add_argument('--prepare-form',action='store_true',help='Input is ordinary builder form JSON; output is a prepared Advanced request.')
    parser.add_argument('--output',required=True,type=Path)
    args=parser.parse_args()
    try:
        if args.prepare_form:
            binding,values=files.read_request(args.input);result=prepare(values);files.validate_source(binding)
            with args.output.open('x') as stream:json.dump(result,stream,indent=2,sort_keys=True)
            print(json.dumps(dict(status='prepared',output=str(args.output))))
        else:print(json.dumps(run_path(args.input,args.output,lambda *a,**k:None)))
    except (ValueError,TypeError,KeyError,RecursionError,OSError,subprocess.SubprocessError) as error:
        print(json.dumps(dict(status='invalid',reason=str(error))));raise SystemExit(2)
