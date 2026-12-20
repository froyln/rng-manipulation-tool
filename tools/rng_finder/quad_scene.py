"""Experimental explicit-scene spawning cursor. No accepted-birth forecast."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess

REPO=Path(__file__).resolve().parents[2]
REGISTRATION=REPO/'tools/rng_finder/target/pass.json'
MASK=(1<<48)-1
_strict_backend=None


def loads(raw):
    def unique(items):
        result={}
        for key,value in items:
            if key in result:raise ValueError('Duplicate scene key: '+key)
            result[key]=value
        return result
    return json.loads(raw,object_pairs_hook=unique,parse_constant=lambda token:(_ for _ in ()).throw(ValueError('Nonfinite scene number: '+token)))


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def registered_bytes(name):
    expected=json.loads(REGISTRATION.read_text())['files'].get(name)
    raw=(REPO/name).read_bytes()
    if hashlib.sha256(raw).hexdigest()!=expected:
        raise Missing('Gaussian.registered_input_identity_mismatch_'+name)
    return raw


def identity():
    try:
        record=json.loads(REGISTRATION.read_text())
        for name,expected in record['files'].items():
            if digest(REPO/name)!=expected:
                raise ValueError('Experimental pass implementation changed; restore its registered version or review a new registration.')
        return REPO/record['engine'],digest(REGISTRATION)
    except FileNotFoundError as error:
        raise ValueError('Experimental pass engine/registration missing; run cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines: '+str(error)) from None


def validate(scene):
    required={'schema','minecraft_version','dimension','interpretation','scene_domain','reference','provenance','runtime_policy','world_state','global_state','entity_policy','chunks','chunk_policy','category',
              'players','spawn','border','difficulty','thunder','population','huts','columns','blocks','biomes','species_lists','lighting','collision','living_support'}
    if type(scene) is not dict or not required<=set(scene) or set(scene)-required-{'insertion_policy','initialization'}:
        raise ValueError('Scene requires exactly: '+','.join(sorted(required)))
    if scene['schema']!='quad-explicit-scene-v1' or scene['interpretation'] not in ('declared_scene_model','oracle_replay') or scene['reference']!='MWR-REF-02':
        raise ValueError('Unsupported explicit experimental scene/interpretation/reference.')
    if scene['minecraft_version']!='1.12.2' or type(scene['dimension']) is not int or scene['dimension']!=0:
        raise ValueError('Only the explicit Java1.12.2 Overworld scene profile is supported.')
    if scene['scene_domain'] not in ('synthetic_property_fixture','declared_vanilla_scene','captured_oracle') or (scene['scene_domain']=='captured_oracle' and scene['interpretation']!='oracle_replay'):
        raise ValueError('Declare scene domain; captured oracle data cannot be presented as prospective prediction.')
    if not isinstance(scene['provenance'],str) or not scene['provenance'].strip():
        raise ValueError('Declare scene provenance; oracle replay never validates prospective outcomes.')
    if scene['runtime_policy']!={'class_initialization':'complete_before_entry','external_consumers':'none_during_invocation','existing_entity_player_rng':'not_ticked','population_update_lcg':'not_used_in_supported_prefix'}:
        raise ValueError('Explicit initialized-class/no-external-consumer/unticked-entity/player/populated-only runtime policy required.')
    for name in ['world_state','global_state']:
        if type(scene[name]) is not str or not re.fullmatch(r'0|[1-9][0-9]{0,14}',scene[name]) or not 0<=int(scene[name])<=MASK:
            raise ValueError('Explicit internal48 state required: '+name)
    chunks=scene['chunks']
    if type(chunks) is not list or not 1<=len(chunks)<=225 or any(type(p) is not list or len(p)!=2 or any(type(n) is not int or abs(n)>1875000 for n in p) for p in chunks) or len({tuple(p) for p in chunks})!=len(chunks):
        raise ValueError('Supply1..225 unique ordered chunk pairs; a subset is a prefix fixture, not a full pass.')
    policy=scene['chunk_policy']
    if type(policy) is not dict or set(policy)!={'order_origin','loaded_and_sent','counting_provenance'} or policy['order_origin'] not in ('captured','declared','synthetic') or not isinstance(policy['counting_provenance'],str) or not policy['counting_provenance'].strip():
        raise ValueError('Explicit order origin, loaded/sent chunks and native chunk-count provenance required.')
    loaded=policy['loaded_and_sent']
    if type(loaded) is not list or len(loaded)>10000 or any(type(p) is not list or len(p)!=2 or any(type(n) is not int for n in p) for p in loaded) or not set(map(tuple,chunks))<=set(map(tuple,loaded)):
        raise ValueError('Every declared eligible chunk must be explicitly loaded and sent.')
    if scene['difficulty'] not in ('PEACEFUL','EASY','NORMAL','HARD') or type(scene['thunder']) is not bool:
        raise ValueError('Explicit difficulty/thunder required.')
    if type(scene['category']) is not dict or set(scene['category'])!={'flags','counted_chunks','initial_monsters'}:
        raise ValueError('Explicit category flags, counted chunk total and initial monster count required.')
    c=scene['category']
    if c['flags'] not in ([True,False,False],[False,False,False]) or any(type(n) is not bool for n in c['flags']):
        raise ValueError('Only hostile-only or disabled category profiles are supported; other categories are unavailable.')
    if any(type(c[k]) is not int or not 0<=c[k]<=100000 for k in ['counted_chunks','initial_monsters']):
        raise ValueError('Invalid supplied native counted-chunk or monster count.')
    if type(scene['players']) is not list or any(type(p) is not dict or set(p)!={'position','spectator'} or type(p['spectator']) is not bool or type(p['position']) is not list or len(p['position'])!=3 or any(type(v) not in (int,float) or not (-30000000<=v<=30000000) for v in p['position']) for p in scene['players']):
        raise ValueError('Players require explicit positions and spectator flags.')
    for name,count in [('spawn',3),('border',4)]:
        if type(scene[name]) is not list or len(scene[name])!=count or any(type(v) is not int or abs(v)>30000000 for v in scene[name]):
            raise ValueError('Invalid '+name)
    if scene['border'][0]>scene['border'][2] or scene['border'][1]>scene['border'][3]:
        raise ValueError('Border minima exceed maxima.')
    for name in ['population','columns','blocks','biomes','species_lists','lighting','collision','living_support']:
        if type(scene[name]) is not dict or len(scene[name])>100000:
            raise ValueError('Explicit finite scene map required: '+name)
    for chunk in chunks:
        if scene['population'].get(','.join(map(str,chunk))) is not True:
            raise ValueError('All declared chunks require explicit populated=true evidence; no base-generation fallback.')
    if type(scene['huts']) is not list or len(scene['huts'])>4:
        raise ValueError('Supply actual oriented hut boxes (maximum4).')
    for hut in scene['huts']:
        if type(hut) is not dict or set(hut)!={'box','facing','list_id','provenance'} or hut['facing'] not in ('north','south','east','west') or type(hut['provenance']) is not str or not hut['provenance'].strip() or type(hut['list_id']) is not str or not re.fullmatch(r'[A-Za-z0-9_-]{1,80}',hut['list_id']):
            raise ValueError('Huts require box, facing, spawn-list identity and provenance.')
        b=hut['box']
        if type(b) is not list or len(b)!=6 or any(type(n) is not int or abs(n)>30000000 for n in b) or any(b[i]>b[i+3] for i in range(3)) or not 0<=b[1]<=b[4]<=255:
            raise ValueError('Invalid actual hut box.')
    policy=scene['entity_policy']
    if type(policy) is not dict or not {'assignment','states','gaussian_cache'}<=set(policy) or set(policy)-{'assignment','states','gaussian_cache','strict_math','attribute_uuid','subclass_attribute_uuid'} or policy['assignment'] not in ('declared_constructor_states','unavailable') or not (policy['gaussian_cache'] in ('empty','unknown') or type(policy['gaussian_cache']) is str and re.fullmatch(r'[0-9a-f]{16}',policy['gaussian_cache'])) or type(policy['states']) is not list or len(policy['states'])>3000:
        raise ValueError('Declare entity constructor RNG assignment and Gaussian cache policy.')
    if any(type(s) is not str or not re.fullmatch(r'0|[1-9][0-9]{0,14}',s) or int(s)>MASK for s in policy['states']):
        raise ValueError('Invalid entity internal48 states.')
    if policy.get('strict_math','unavailable') not in ('unavailable','pinned_jdk8','pinned_jdk8u514') or policy.get('attribute_uuid','unavailable') not in ('unavailable','fresh_follow_range_noninterference'):
        raise ValueError('Unsupported Gaussian precision or separate UUID owner policy.')
    if policy['gaussian_cache'] not in ('empty','unknown'):
        import math,struct
        if not math.isfinite(struct.unpack('>d',bytes.fromhex(policy['gaussian_cache']))[0]):
            raise ValueError('Gaussian cache must be finite binary64 bits.')
    identities={}
    for key,entries in scene['species_lists'].items():
        if type(key) is not str or not re.fullmatch(r'[A-Za-z0-9_-]{1,80}',key) or type(entries) is not list or len(entries)>100:
            raise ValueError('Invalid species list identity.')
        total=0;seen=set()
        for entry in entries:
            if type(entry) is not dict or set(entry)!={'id','species','weight'} or any(type(entry[k]) is not str or not re.fullmatch(r'[A-Za-z0-9_-]{1,80}',entry[k]) for k in ['id','species']) or type(entry['weight']) is not int or entry['weight']<=0 or entry['id'] in seen:
                raise ValueError('Lists require stable unique entry identities/species and positive integer weights.')
            total+=entry['weight'];seen.add(entry['id'])
            description=(entry['species'],entry['weight'])
            if entry['id'] in identities and identities[entry['id']]!=description:
                raise ValueError('A stable spawn-entry identity cannot change class or weight between lists.')
            identities[entry['id']]=description
        if total>(1<<31)-1:
            raise ValueError('Species weight overflow.')
    if scene['scene_domain']!='synthetic_property_fixture':
        for hut in scene['huts']:
            entries=scene['species_lists'].get(hut['list_id'])
            if not entries or len(entries)!=1 or entries[0]['species']!='Witch' or entries[0]['weight']!=1:
                raise ValueError('Native hut lists require the singleton Witch weight1; abstract alternatives must be labeled synthetic.')
    if any(type(value) is not str or not re.fullmatch(r'[A-Za-z0-9_-]{1,80}',value) for value in scene['biomes'].values()):
        raise ValueError('Biome positions require explicit stable spawn-list identities.')
    return scene


class Missing(ValueError):
    pass


class Queries:
    def __init__(self,scene):
        self.scene=scene;self.ordinal=0;self.variants={};self.inserted=[];self.added_uuids=set();self.loaded=set(map(tuple,scene['chunk_policy']['loaded_and_sent']))

    def lookup(self,name,pos):
        key=','.join(map(str,pos))
        if key not in self.scene[name]:
            raise Missing(name+'.missing_at_'+key)
        return self.scene[name][key]

    def block(self,pos):
        b=self.lookup('blocks',pos)
        names={'normal_cube','block_normal_cube','power','liquid','rail','top_solid','forbidden_support','can_entity_spawn'}
        if type(b) is not dict or set(b)!=names or any(type(v) is not bool for v in b.values()):
            raise ValueError('Block requires explicit boolean native properties at '+str(pos))
        return b

    def spawn_list(self,pos):
        for hut in self.scene['huts']:
            if all(hut['box'][i]<=pos[i]<=hut['box'][i+3] for i in range(3)):
                key=hut['list_id'];break
        else:
            key=self.lookup('biomes',pos)
        if key not in self.scene['species_lists']:
            raise Missing('species_lists.missing_identity_'+str(key))
        return self.scene['species_lists'][key]

    def answer(self,query):
        s=self.scene;pos=query['position'];boundary=query['boundary'];species=query['species']
        if boundary=='placement' and (not s['border'][0]<=pos[0]<s['border'][2] or not s['border'][1]<=pos[2]<s['border'][3]):
            return 'false'
        if boundary not in ('category','distance','entity_state','gaussian_cache','gaussian_strict_multiplier','attribute_uuid','spawn_entity'):
            chunk=(pos[0]//16,pos[2]//16)
            if chunk not in self.loaded or s['population'].get(f'{chunk[0]},{chunk[1]}') is not True:
                raise Missing('world_query.requires_loaded_populated_chunk_'+str(chunk))
        if boundary=='category':
            c=s['category'];return 'open' if c['flags'][0] and c['initial_monsters']<=70*c['counted_chunks']//289 else 'closed'
        if boundary=='column_height':
            key=f'{pos[0]},{pos[2]}'
            if key not in s['columns']:raise Missing('populated_column_height.missing_at_'+key)
            height=s['columns'][key]
            if type(height) is not int or not 0<=height<=256:raise ValueError('Column height must be0..256.')
            return str(height)
        if boundary=='normal_cube':return str(self.block(pos)['normal_cube']).lower()
        if boundary=='distance':
            import struct
            def center(n):return struct.unpack('f',struct.pack('f',struct.unpack('f',struct.pack('f',float(n)))[0]+.5))[0]
            point=[center(pos[0]),pos[1],center(pos[2])]
            excluded=any(not p['spectator'] and sum((point[i]-p['position'][i])**2 for i in range(3))<576 for p in s['players'])
            return str(not excluded and sum((point[i]-s['spawn'][i])**2 for i in range(3))>=576).lower()
        if boundary=='species_list':return ' '.join(f"{e['id']} {e['species']} {e['weight']}" for e in self.spawn_list(pos))
        if boundary=='membership':return str(any(e['id']==species.split()[0] for e in self.spawn_list(pos))).lower()
        if boundary=='placement':
            kind=species.split()[1]
            if kind in ('Squid','Guardian'):raise Missing('canCreatureTypeSpawnAtLocation.IN_WATER.material_unavailable')
            ground=('Witch','Creeper','Skeleton','Zombie','Spider','CaveSpider','Enderman','Slime','MagmaCube','ZombieVillager','Husk','Stray','WitherSkeleton','Endermite','Silverfish','PigZombie','Blaze','Ghast','GiantZombie','Wither','Dragon')
            if kind not in ground:raise Missing('EntitySpawnPlacementRegistry.'+kind+'.unvalidated')
            below=self.block([pos[0],pos[1]-1,pos[2]])
            if not below['top_solid'] or below['forbidden_support']:return 'false'
            for at in [pos,[pos[0],pos[1]+1,pos[2]]]:
                b=self.block(at)
                if any(b[k] for k in ['block_normal_cube','power','liquid','rail']):return 'false'
            return 'true'
        if boundary=='gaussian_cache':
            cache=s['entity_policy']['gaussian_cache']
            if cache=='unknown':raise Missing('Entity.rand.nextGaussian.cache_unknown')
            return cache
        if boundary=='gaussian_strict_multiplier':
            if s['entity_policy'].get('strict_math') == 'pinned_jdk8u514':
                import advanced_strict_math
                try:
                    return advanced_strict_math.multiplier(species)
                except (ValueError, OSError, subprocess.SubprocessError) as exc:
                    raise Missing('Gaussian.pinned_JDK8u514_unavailable') from exc
            if s['entity_policy'].get('strict_math')!='pinned_jdk8':raise Missing('Entity.rand.nextGaussian.strict_math_policy_required')
            return strict_multiplier(species)
        if boundary=='attribute_uuid':
            if s['entity_policy'].get('attribute_uuid')!='fresh_follow_range_noninterference':raise Missing('ThreadLocalRandom.AttributeModifier.UUID.policy_required')
            return 'separate_owner_noninterference'
        if boundary=='initialization_facts':
            import struct
            values=s.get('initialization',{});value=values.get(','.join(map(str,pos)))
            if type(value) is not dict or set(value)!={'clamped_additional_difficulty','halloween'} or type(value['halloween']) is not bool or type(value['clamped_additional_difficulty']) not in (float,int) or not 0<=value['clamped_additional_difficulty']<=1:raise Missing('initialization.explicit_clamped_difficulty_and_calendar_required')
            return struct.pack('>f',value['clamped_additional_difficulty']).hex()+' '+str(value['halloween']).lower()
        if boundary=='subclass_attribute_uuid':
            if s['entity_policy'].get('subclass_attribute_uuid')!='fresh_distinct_attribute_maps':raise Missing('ThreadLocalRandom.subclass_modifier_UUID.policy_required')
            return 'separate_owner_noninterference'
        if boundary=='spawn_entity':
            policy=s.get('insertion_policy')
            fields={'existing_uuids','unloaded_uuids','callbacks','entity_ids'}
            if type(policy) is not dict or set(policy)!=fields:raise Missing('World.spawnEntity.explicit_registry_and_callbacks_required')
            if policy['callbacks']!='vanilla_tracker_only_unticked' or policy['entity_ids']!='fresh_unique':raise Missing('World.onEntityAdded.unsupported_callback_or_entity_id_policy')
            for name in ['existing_uuids','unloaded_uuids']:
                if type(policy[name]) is not list or len(policy[name])>100000 or any(type(v) is not str or not re.fullmatch(r'[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}',v) for v in policy[name]) or len(set(policy[name]))!=len(policy[name]):raise ValueError('Explicit unique canonical UUID registry required.')
            if not set(policy['unloaded_uuids'])<=set(policy['existing_uuids']):raise ValueError('Unloaded UUIDs must be in the existing registry.')
            uuid=entity_uuid(int(s['entity_policy']['states'][self.ordinal-1]))
            if uuid in policy['existing_uuids'] or uuid in self.added_uuids:
                if uuid in policy['unloaded_uuids']:raise Missing('WorldServer.canAddEntity.unloaded_duplicate_removal_unvalidated')
                return 'false'
            chunk=(pos[0]//16,pos[2]//16)
            if chunk not in self.loaded:return 'false'
            self.added_uuids.add(uuid)
            import struct
            center=lambda n:struct.unpack('f',struct.pack('f',struct.unpack('f',struct.pack('f',n))[0]+.5))[0]
            walk=getattr(self,'construct_position',pos)
            x,z=center(walk[0]),center(walk[2]);half=struct.unpack('f',struct.pack('f',.6))[0]/2
            height=struct.unpack('f',struct.pack('f',{'Witch':1.95,'Creeper':1.7,'Skeleton':1.99,'Zombie':1.95,'Spider':.9,'Slime':1.8}[species]))[0]
            if species=='Spider':half=struct.unpack('f',struct.pack('f',1.4))[0]/2
            if species=='Slime':
                size=self.variants.get(self.ordinal-1,{}).get('slime_size')
                if size not in (1,2,4):raise Missing('Slime.initialized_size_required')
                height=struct.unpack('f',struct.pack('f',struct.unpack('f',struct.pack('f',.51000005))[0]*size))[0];half=height/2
            if self.variants.get(self.ordinal-1,{}).get('child'):height/=2;half/=2
            self.inserted.append(dict(uuid=uuid,species=species,position=[x,pos[1],z],chunk=list(chunk),section=max(0,min(15,pos[1]//16)),box=[x-half,pos[1],z-half,x+half,pos[1]+height,z+half]))
            return 'true'
        if boundary=='entity_state':
            p=s['entity_policy']
            if p['assignment']=='unavailable' or self.ordinal>=len(p['states']):raise Missing('Entity.rand.constructor_assignment.unavailable_ordinal_'+str(self.ordinal))
            self.construct_position=pos.copy()
            state=p['states'][self.ordinal];self.ordinal+=1;return state
        if boundary in ('sky_light','neighbor_light'):
            l=self.lookup('lighting',pos)
            key='sky' if boundary=='sky_light' else 'neighbor_thunder_skylight10' if s['thunder'] else 'neighbor'
            if type(l) is not dict or key not in l or type(l[key]) is not int or not 0<=l[key]<=15:raise Missing('EntityMob.light.explicit_'+key+'_required')
            return str(l[key])
        if boundary=='living_support':
            if not self.block([pos[0],pos[1]-1,pos[2]])['can_entity_spawn']:return 'false'
            value=self.lookup('living_support',pos)
            if type(value) is not dict or set(value)!={'light_brightness'} or type(value['light_brightness']) not in (int,float) or not 0<=value['light_brightness']<=1:raise Missing('EntityMob.path_weight.light_brightness_required')
            import struct
            brightness=struct.unpack('f',struct.pack('f',value['light_brightness']))[0]
            return str(.5-brightness>=0).lower()
        if boundary in ('collision','collision_after_initialization'):
            key=species+'@'+','.join(map(str,pos))
            if key not in s['collision']:raise Missing('EntityLiving.isNotColliding.species_geometry_missing_'+key)
            value=s['collision'][key]
            if boundary=='collision_after_initialization':
                if type(value) is not dict or 'after_initialization' not in value:raise Missing('EntityLiving.post_initialization_collision.explicit_required')
                value=value['after_initialization']
            if type(value) is not dict or set(value)-{'liquid','block_boxes','entity_clear','after_initialization'} or not {'liquid','block_boxes','entity_clear'}<=set(value) or type(value['liquid']) is not bool or type(value['entity_clear']) is not bool or type(value['block_boxes']) is not int or value['block_boxes']<0:raise Missing('EntityLiving.isNotColliding.explicit_inputs_required')
            return str(not value['liquid'] and value['block_boxes']==0 and value['entity_clear']).lower()
        raise Missing('unsupported_scene_query.'+boundary)


def entity_uuid(state):
    import uuid
    def next32():
        nonlocal state
        state=(state*25214903917+11)&MASK
        value=state>>16
        return value if value<1<<31 else value-(1<<32)
    def long():return ((next32()<<32)+next32())&((1<<64)-1)
    most=(long()&0xffffffffffff0fff)|0x4000
    least=(long()&0x3fffffffffffffff)|0x8000000000000000
    return str(uuid.UUID(int=(most<<64)|least))


def strict_multiplier(bits):
    global _strict_backend
    import tempfile,os
    env=dict(os.environ)
    for name in ['JAVA_TOOL_OPTIONS','_JAVA_OPTIONS','JDK_JAVA_OPTIONS','CLASSPATH']:
        if env.get(name):raise Missing('Gaussian.JVM_environment_override_'+name)
    try:
        profile=json.loads(registered_bytes('tools/rng_finder/examples/ref02-native-profile.json'))
        for entry in profile['jdk_files']:
            if digest(entry['path'])!=entry['sha256']:raise Missing('Gaussian.pinned_JDK8_identity_mismatch')
        java=profile['jdk_files'][0]['path'];javac=profile['jdk_files'][1]['path']
        source=REPO/'tools/rng_finder/StrictGaussian.java'
        source_hash=hashlib.sha256(registered_bytes('tools/rng_finder/StrictGaussian.java')).hexdigest()
        if _strict_backend is None:
            directory=tempfile.TemporaryDirectory(prefix='quad-strict-')
            try:
                subprocess.run([javac,'-proc:none','-cp',directory.name,'-d',directory.name,str(source)],check=True,capture_output=True,timeout=20,env=env)
                _strict_backend=(directory,source_hash,digest(Path(directory.name)/'StrictGaussian.class'))
            except BaseException:
                directory.cleanup();raise
        directory,compiled_source,compiled_class=_strict_backend
        if source_hash!=compiled_source or digest(Path(directory.name)/'StrictGaussian.class')!=compiled_class:
            raise Missing('Gaussian.cached_backend_identity_mismatch')
        return subprocess.run([java,'-cp',directory.name,'StrictGaussian',bits],check=True,capture_output=True,text=True,timeout=5,env=env).stdout.strip()
    except (OSError,subprocess.SubprocessError) as error:
        raise Missing('Gaussian.pinned_JDK8_backend_unavailable_'+type(error).__name__) from None


def calculate(scene,emit=lambda *a,**k:None,queries=None,profile='legacy'):
    validate(scene)
    if len(json.dumps(scene,allow_nan=False).encode())>4*1024*1024:raise ValueError('Scene size limit4MiB.')
    engine,registration=identity();queries=Queries(scene) if queries is None else queries
    if profile=='advanced':engine=REPO/json.loads(REGISTRATION.read_text())['advanced_engine']
    elif profile!='legacy':raise ValueError('Unknown registered cursor profile.')
    process=subprocess.Popen([str(engine)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    events=[];done=None
    try:
        process.stdin.write(f"{scene['world_state']} {scene['global_state']} {scene['difficulty']} {len(scene['chunks'])}\n"+''.join(f'{x} {z}\n' for x,z in scene['chunks']));process.stdin.flush()
        for line in process.stdout:
            event=json.loads(line)
            if event['kind']=='query':
                try:reply=queries.answer(event)
                except Missing as error:reply='unavailable:'+str(error)
                process.stdin.write(reply+'\n');process.stdin.flush()
            elif event['kind']=='done':done=event;break
            else:
                events.append(event)
                if event['kind']=='subclass':queries.variants[event['ordinal']]=event
                if len(events)%1000==0:emit('progress',stage=f'Experimental scene cursor: {len(events)} recorded boundaries/consumers; no birth forecast.')
        process.stdin.close()
        if process.wait(timeout=5)!=0 or done is None:raise ValueError('Experimental pass engine failed: '+process.stderr.read()[-2000:])
    finally:
        if process.poll() is None:process.kill()
        process.wait();process.stdin.close();process.stdout.close();process.stderr.close()
    if identity()[1]!=registration:raise ValueError('Pass registration changed during calculation.')
    return dict(schema='quad-pass-prefix-v1',interpretation=scene['interpretation'],scene_domain=scene['scene_domain'],scene_profile=scene,declared_chunks=scene['chunks'],scope='Explicit supplied order/prefix only; eligible-set reconstruction not performed',profile_sha256=hashlib.sha256(json.dumps(scene,sort_keys=True).encode()).hexdigest(),registration_sha256=registration,
                status=done['status'],unavailable_reason=done['reason'],world_state=done['world'],global_state=done['global'],entity_states=done['entity_states'],events=events,
                prefix_admissions=done['prefix_admissions'],prefix_insertions=done['prefix_insertions'],prefix_native_return_accumulator=done['prefix_native_return_accumulator'],inserted_entities=queries.inserted,
                boundary='Supplied scene/order prefix only; counters distinguish admission, insertion and native return accumulator. No full four-hut score; oracle replay is not prospective prediction.')


def validate_snapshot(source):
    snapshot=json.loads((Path(source)/'pass-snapshot.json').read_text())
    if 'request_binding' in snapshot:
        import quad_perimeter
        quad_perimeter.validate_source(snapshot['request_binding'])
    if snapshot['registration_sha256']!=identity()[1]:raise ValueError('Pass registration changed. Run again.')
    for name,expected in snapshot['outputs'].items():
        if digest(Path(source)/name)!=expected:raise ValueError('Pass result changed. Run again.')


def run(scene,output,emit):
    result=calculate(scene,emit);directory=Path(output);directory.mkdir(parents=True,exist_ok=False)
    plan='Experimental explicit scene — '+result['interpretation']+'\n'+json.dumps(result,indent=2,sort_keys=True)+'\n'
    try:
        (directory/'pass-result.json').write_text(json.dumps(result,sort_keys=True)+'\n');(directory/'pass-result.txt').write_text(plan)
        snapshot={'registration_sha256':result['registration_sha256'],'outputs':{name:digest(directory/name) for name in ['pass-result.json','pass-result.txt']}}
        (directory/'pass-snapshot.json').write_text(json.dumps(snapshot,sort_keys=True))
    except BaseException:shutil.rmtree(directory);raise
    return dict(kind='result',plan=plan,coordinates=[],region=[],index=0,requirements=[result['boundary']])


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--input',required=True,type=Path);args=parser.parse_args()
    try:
        with args.input.open('rb') as stream:raw=stream.read(4*1024*1024+1)
        if len(raw)>4*1024*1024:raise ValueError('Scene size limit4MiB.')
        result=calculate(loads(raw));print(json.dumps(result,sort_keys=True));raise SystemExit(3 if result['status']=='unavailable' else 0)
    except (ValueError,TypeError,KeyError,RecursionError,OSError,subprocess.SubprocessError) as error:
        print(json.dumps(dict(status='invalid',reason=str(error))));raise SystemExit(2)
