"""Bounded populated-reference inventory within a named finite context."""
from collections import Counter
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import sys
from runtime_assets import installed

ROOT=Path(__file__).resolve().parents[2]
REGISTRATION=Path(__file__).with_name('populated-reference-binding.json')
REGISTRATION_SHA256='e41d5e1fce92ac10336dc4af00e5fc93191b0e57455645c7f91117871bd9ec8a'
SEAL_SHA='14ae8ebc41796874f91ad9d289aa2e475607104ec09f722448e4403f50f04ffa'
MARKER='Finite populated inventory JSON:\n'


class Unavailable(ValueError):
    pass


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def registration():
    if not REGISTRATION.is_file() or digest(REGISTRATION.read_bytes())!=REGISTRATION_SHA256:
        raise Unavailable('Named populated registration missing or changed')
    value=json.loads(REGISTRATION.read_text())
    if value.get('schema')!='p01-immutable-evidence-locator-v1' or value.get('cache_active') is not False:
        raise Unavailable('Populated registration schema/activation mismatch')
    return value


def identity():
    registered=registration();directory=Path(registered['evidence_directory']);path=directory/'B-seal.json'
    if not path.is_file() or digest(path.read_bytes())!=SEAL_SHA or registered['seal_sha256']!=SEAL_SHA:
        raise Unavailable('Named populated evidence missing or changed; external immutable reference required')
    seal=json.loads(path.read_text());producer=seal['producer_identity']
    if (seal['receipt_path']!=registered['receipt_path'] or seal['receipt_sha256']!=registered['receipt_sha256'] or
            producer!=registered['producer_identity'] or seal['runtime_id']!=registered['runtime_id'] or
            not (directory/'profile-complete.json').is_file() or digest((directory/'profile-complete.json').read_bytes())!=registered['runtime_profile_sha256']):
        raise Unavailable('Populated evidence receipt/runtime/profile identity mismatch')
    return dict(reference='P01-finite-populated-B',seal_sha256=SEAL_SHA,receipt_sha256=seal['receipt_sha256'],producer=producer,
                registration_sha256=REGISTRATION_SHA256,
                target_contract='Only complete target columns present in a validated immutable reference; implementation hard bound64; no automatic native generation enabled.',
                cleanup_ready=False,rng_sync_proven=False,target_influence_closed=False)


def fingerprint():
    import populated_dynamic
    try:
        value=dict(populated_dynamic.identity() or identity())
        value['seed_blueprint_sources']={name:digest(Path(__file__).with_name(name).read_bytes())
                                        for name in ('seed_cleanup.py','combined_litematic.py')}
        return digest(json.dumps(value,sort_keys=True).encode())
    except Unavailable:return 'populated-reference-unavailable'


def load_reference():
    current=identity();registered=registration();directory=Path(registered['evidence_directory'])
    seal=json.loads((directory/'B-seal.json').read_text())
    # Verify every local decoder before importing; reject foreign preloaded modules.
    for name,expected in registered['local_dependency_sha256'].items():
        path=Path(__file__).with_name(name+'.py')
        if not path.is_file() or digest(path.read_bytes())!=expected:
            raise Unavailable('Registered populated decoder dependency missing/changed: '+name)
        loaded=sys.modules.get(name)
        if loaded is not None and (Path(loaded.__file__).resolve()!=path.resolve() or digest(Path(loaded.__file__).read_bytes())!=expected):
            raise Unavailable('Foreign preloaded populated decoder: '+name)
    path=Path(registered['runtime_loader_path'])
    if not path.is_file() or path.parent!=directory or digest(path.read_bytes())!=registered['runtime_loader_sha256']:
        raise Unavailable('Registered populated loader missing/changed')
    spec=importlib.util.spec_from_file_location('accepted_populated_runtime_receipt',path);module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    try:result=module.load(seal['receipt_path'],seal['receipt_sha256'],current['producer'])
    except (ValueError,OSError) as error:raise Unavailable('Populated reference stale/unavailable: '+str(error)) from error
    return current,result


def inventory(seed, columns, *, cancelled=lambda:False, progress=lambda _:None, reference=None, deadline=None, accept=None):
    if cancelled():raise Unavailable('Population inventory cancelled; nothing cached')
    columns=tuple(columns)
    if len({(x,z) for x,y,z in columns})!=len(columns):raise Unavailable('Duplicate populated target column')
    progress('Validating finite populated reference')
    if reference is None:
        import populated_dynamic
        deadline=deadline or populated_dynamic.Deadline()
        profile=populated_dynamic.identity()
        if profile is not None:
            reference=populated_dynamic.inventory(seed,columns,profile,cancelled=cancelled,progress=progress,
                                                  deadline=deadline,accept=accept)
        elif len(columns)>64:
            raise Unavailable(f'Populated footprint requires {len(columns)} target columns, cap 64. The expanded runtime is awaiting validation.')
    binding,result=load_reference() if reference is None else reference
    # Availability follows a reference request identity, not a product seed whitelist.
    if str(seed)!=str(binding['producer']['seed']):raise Unavailable('No validated populated reference for this seed/request; native preparation is not activated')
    snapshot=result['snapshot'];materials=Counter();records=[]
    for x,limit,z in columns:
        if deadline:check_deadline(deadline,binding)
        if cancelled():raise Unavailable('Population inventory cancelled; nothing cached')
        if not 0<=limit<=256 or (2,x,z) not in snapshot['columns']:raise Unavailable('Footprint outside validated target columns; general farm coverage unavailable')
        column=snapshot['columns'][2,x,z]
        for cell,index in enumerate(column['states']):
            y=cell>>8
            if y>=limit:continue
            state=snapshot['palette'][index];materials[state['state']]+=1
            if state['tick_randomly']:
                records.append(dict(position=[x*16+(cell&15),y,z*16+((cell>>4)&15)],state=state['state'],block_id=state['block_id'],tick_randomly=True))
    if deadline:check_deadline(deadline,binding)
    from seed_cleanup import connected_fluids
    try:
        fluid_groups, connected = connected_fluids(snapshot, records,
            lambda: check_deadline(deadline,binding) if deadline else None,
            max_cells=binding.get('farm',{}).get('fluid_cell_cap'))
    except ValueError as error:
        raise Unavailable(str(error)) from error
    if binding.get('farm',{}).get('fluid_closure')=='native-frontier-v1' and any(not group['captured_faces_complete'] for group in fluid_groups):
        raise Unavailable('Native fluid frontier left missing face preimages; no cleanup blueprint accepted')
    return dict(binding=binding,materials=dict(sorted(materials.items())),records=records,footprint=columns,complete=True,
                fluid_groups=fluid_groups,connected_fluid_replacements=connected,
                unknowns=['Incoming trees/fluids and history not closed','Potential tick consumer does not establish a World.rand draw'],cleanup_ready=False,rng_sync_proven=False)


def check_deadline(deadline,binding):
    try:
        deadline.check()
    except TimeoutError as error:
        _CACHE.pop(binding.get('request_key'),None)
        raise Unavailable(str(error)) from error


def cleanup_checklist(data):
    records=sorted(data['direct_random_tick_removals']+data.get('connected_fluid_replacements',[]),key=lambda record:tuple(record['position']))
    lines=['Seed-derived cleanup checklist — INSPECTION ONLY',
           f'Potential consumers outside the build: {len(records)}; protected exclusions: {len(data["protected_build_exclusions"])}.',
           'These are predicted block preimages, not approved removals or replacements.',
           'Check the actual blocks before editing. Fluid supplies, updates, light and support remain unverified.',
           'Full cleanup is unavailable; cleanupReady=false. No world is edited.',
           'X, Y, Z | expected native state']
    for record in records:
        x,y,z=record['position']
        state=record.get('state',record.get('legacy_state','unavailable'))
        lines.append(f'{x}, {y}, {z} | {json.dumps(state,ensure_ascii=True)}')
    if not records:
        lines.append('No outside potential consumers found in this finite inventory; this does not certify cleanup safety.')
    return '\n'.join(lines)+'\n\n'


def annotate(mode, values, schematic, plan, *, reference=None, protected_schematic=None, deadline=None):
    if mode not in ('Iron','Gold') or values.get('world'):return schematic,plan
    original_schematic=schematic
    import fresh_cleanup
    from populated_dynamic import Deadline
    from combine import read_nbt
    progress=values.get('_progress',lambda _:None)
    deadline=deadline or Deadline()
    try:
        if mode=='Gold' and values.get('exact'):raise Unavailable('Exact-advance Gold populated tick-prefix contract unavailable')
        chunks=fresh_cleanup.footprint(mode,plan)
        data=inventory(fresh_cleanup.validate(values),chunks,cancelled=values.get('_cancelled',lambda:False),progress=progress,reference=reference,deadline=deadline)
        root=read_nbt(schematic if protected_schematic is None else protected_schematic)
        match=re.search(r'Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)',plan)
        if not match:raise Unavailable('Protected populated projection requires exact combined schematic corner')
        corner=tuple(map(int,match.groups()));size=tuple(root[k][1] for k in ('Width','Height','Length'))
        protected=[];removals=[]
        for record in data.pop('records'):
            inside=all(0<=record['position'][i]-corner[i]<size[i] for i in range(3))
            (protected if inside else removals).append(record)
        connected=[]
        for record in data.get('connected_fluid_replacements',[]):
            inside=all(0<=record['position'][i]-corner[i]<size[i] for i in range(3))
            (protected if inside else connected).append(record)
        data.update(protected_build_exclusions=protected,direct_random_tick_removals=removals,
                    connected_fluid_replacements=connected)
        from combined_litematic import mark_seed_cleanup
        from seed_cleanup import instructions
        try:
            schematic=mark_seed_cleanup(schematic,plan,{tuple(row['position']) for row in removals+connected})
        except ValueError as error:
            raise Unavailable('Seed replacement blueprint unavailable: '+str(error)) from error
        data.update(artifact_sha256=digest(schematic),binding_fingerprint=fingerprint(),
                    blueprint='seed-predicted-replacements-v1',cleanup_ready=False,
                    protected_geometry=dict(corner=corner,dimensions=size))
        header='Finite populated reference inventory complete. Incoming influence and history unknown. cleanupReady=false. RNG sync unsupported.\n'
        report=header+MARKER+json.dumps(data,sort_keys=True,separators=(',',':'))+'\n\n'+instructions(data)+cleanup_checklist(data)+plan
        check_deadline(deadline,data['binding'])
        return schematic,report
    except Unavailable as error:
        return original_schematic,'Populated reference UNAVAILABLE: '+str(error)+'. Existing base-generation results are not populated evidence.\n\n'+plan


def validate_plan(plan, artifact):
    if MARKER not in plan:return
    data=json.loads(plan.split(MARKER,1)[1].split('\n\n',1)[0])
    if data['binding_fingerprint']!=fingerprint() or data['artifact_sha256']!=digest(artifact):raise Unavailable('Stale populated artifact/context/profile; prepare again')
    if data['binding'].get('reference')=='P01-dynamic-final-v1':
        import populated_dynamic
        populated_dynamic.validate(data['binding'],data['footprint'])
    else:
        load_reference()  # Immutable data/source identities rechecked without a trace decode.


def validate_artifact(directory, *, deadline=None):
    directory=Path(directory);names=[n for n in ('rng-combined.schematic','rng-combined.litematic') if (directory/n).is_file()]
    if len(names)!=1:raise Unavailable('Missing exact populated artifact')
    validate_plan((directory/'rng-finder-plan.txt').read_text(),(directory/names[0]).read_bytes())
    if deadline:deadline.check()


def request(seed, columns, producer):
    if type(seed) is not int or not -(1<<63)<=seed<1<<63:raise Unavailable('Exact signed int64 population seed required')
    columns=tuple(tuple(row) for row in columns)
    if not columns or any(len(row)!=3 or any(type(value) is not int for value in row) for row in columns):
        raise Unavailable('Nonempty integer (chunk X, Y limit, chunk Z) targets required')
    farm=producer.get('farm')
    target_cap=farm['target_cap'] if farm else 64
    if len(columns)>target_cap:
        raise Unavailable(f'Populated footprint requires {len(columns)} target columns, cap {target_cap}. Reduce the requested footprint.')
    columns=tuple(sorted(columns,key=lambda column:(column[0],column[2])))
    if len({(x,z) for x,y,z in columns})!=len(columns):raise Unavailable('Duplicate populated target column')
    if any(not 0<=y<=256 for x,y,z in columns):raise Unavailable('Unsupported Y prefix')
    xs=[c[0] for c in columns];zs=[c[2] for c in columns]
    box=(min(xs),min(zs),max(xs),max(zs))
    x0,z0,x1,z1=box
    area=(x1-x0+1)*(z1-z0+1)
    if not farm and area>64:raise Unavailable(f'{len(columns)} targets require a {area}-column native snapshot rectangle, cap 64. Reduce the target span.')
    # SPEC source-bound catalogue: lake primary writes [0..30], log callback +/-4.
    # These examined bounds seed a finite context, with east/south readiness.
    # Tree, fluid and other unresolved influence may propagate outside it.
    reach=(-4,34)
    first=- (reach[1]//16)
    last=(15-reach[0])//16+1
    if farm:
        domain=sorted({(x+dx,z+dz) for x,_,z in columns
                       for dx in range(first,last+1) for dz in range(first,last+1)})
    else:
        domain=[(x,z) for x in range(x0+first,x1+last+1) for z in range(z0+first,z1+last+1)]
    if len(domain)>512:raise Unavailable(f'Population requires {len(domain)} external chunks, cap 512. Reduce the target span.')
    if any(not(-1875000<=x<1875000 and -1875000<=z<1875000) for x,z in domain):
        raise Unavailable('Finite population domain crosses the supported Overworld coordinate border')
    return dict(schema='p01-populated-request-v3' if farm else 'p01-populated-request-v2',seed=str(seed),columns=columns,snapshot_rectangle=None if farm else box,external_requests=domain,producer=producer,
                order='ascending X then Z',cleanup_ready=False,target_influence_closed=False)


def request_key(value):
    return digest(json.dumps(value,sort_keys=True,separators=(',',':')).encode())


def native_command(value, package, output):
    """Serialize normal bounded inputs; only a separately released executor may run it."""
    output=Path(output);output.mkdir(exist_ok=False)
    (output/'request.json').write_text(json.dumps(value,sort_keys=True)+'\n')
    requests=output/'requests.csv';requests.write_text(''.join(f'{x},{z}\n' for x,z in value['external_requests']))
    # Retain exact frozen selectors/entropy/table properties; relocate fresh trace only.
    original=installed(package['output'])/'B-agent.properties'
    properties=dict(line.split('=',1) for line in original.read_text().splitlines())
    properties['trace']=str(output/'native/trace.bin')
    for key in ('context','storageTables'):
        if key in properties:
            properties[key]=str(installed(properties[key]))
    farm=value['producer'].get('farm')
    if farm:
        # Retain World.rand / entity hooks and low-volume coverage events. No feature is disabled.
        properties={key: item for key,item in properties.items()
                    if not key.startswith('observe.') or item.split('#',1)[0] in ('generate','populate')}
    props=output/'agent.properties';props.write_text(''.join(k+'='+v+'\n' for k,v in sorted(properties.items())))
    xs=[c[0] for c in value['columns']];zs=[c[2] for c in value['columns']]
    libraries=[str(installed(path)) for path in (package['class_directories']['mapped'],package['asm'],package['mapped'])]
    symbols=str(installed(package['output'])/'mapped.properties')
    if farm:
        targets=output/'targets.csv'
        targets.write_text(''.join(f'{x},{z}\n' for x,_,z in value['columns']))
        libraries.insert(0,farm['classes'])
        arguments=['P01FarmRun',symbols,str(output/'native'),value['seed'],str(requests),str(targets)]
        if farm.get('fluid_closure')=='native-frontier-v1':
            limits=output/'limits.csv'
            limits.write_text(''.join(f'{x},{y},{z}\n' for x,y,z in value['columns']))
            arguments.append(str(limits))
    else:
        arguments=['P01Run',symbols,'mapped',str(output/'native'),value['seed'],str(min(xs)),str(min(zs)),str(max(xs)),str(max(zs)),str(requests)]
    cpu='--cpu=245:245' if farm and farm.get('snapshot_scope')=='all-loaded-v2' else '--cpu=365:365'
    return ['/usr/bin/taskset','--cpu-list','0,1','/usr/bin/prlimit',cpu,'--','/usr/lib/jvm/java-8-openjdk/bin/java','-Xmx768m','-XX:+UseSerialGC','-XX:-TieredCompilation','-XX:CICompilerCount=2','-javaagent:'+str(installed(package['agent_jars']['mapped']))+'='+str(props),'-cp',':'.join(libraries)]+arguments


_CACHE={}

def prepare(value, executor, *, cancelled=lambda:False, progress=lambda _:None, check=lambda:None):
    key=request_key(value)
    check()
    if cancelled():raise Unavailable('Population preparation cancelled')
    if key in _CACHE:
        item=_CACHE[key];item['verify']();check();return item['result'],True
    progress('Preparing finite native population')
    result,verify=executor(value)  # Owned cancellation/resource guard belongs to released executor.
    if cancelled() or not result.get('complete'):raise Unavailable('Incomplete/cancelled reference cannot enter cache')
    verify()
    check()
    if len(_CACHE)>=2:_CACHE.pop(next(iter(_CACHE)))
    _CACHE[key]=dict(result=result,verify=verify)
    return result,False
