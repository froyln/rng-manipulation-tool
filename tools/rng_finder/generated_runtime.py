"""Named GENERATED-only runtime; inactive until exact reviewed local binding exists."""
import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import sys
import tempfile

TOOL=Path(__file__).resolve().parent
BINDING=TOOL/'generated-runtime-binding.json'
PROFILE=TOOL/'generated-runtime-profile.json'
PROFILE_SHA='a7ee5c2f9439a2b547d3ebcc500c3e47a7b3b80b0524f6fd58c35c116663be37'
BINDING_SHA='8dcf8a3b83615d7799b8a12538d7463c487c75e10a5ed137606c5add95a74625'
PROFILE_ID='official-server-generated-s2-v1'
SLIME_PROFILE=TOOL/'generated-slime-eligibility.json'
SLIME_PROFILE_SHA='b39bc6320218fd538cc4f91c08dfcfa668fd0eb66934c521b40656afd0bfd47d'


def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def legacy_selected():
    if not BINDING.exists():
        if BINDING.is_symlink():raise ValueError('Generated runtime binding is a broken symlink.')
        return None
    if BINDING.is_symlink() or sha(BINDING)!=BINDING_SHA:raise ValueError('Generated runtime binding identity changed.')
    binding=json.loads(BINDING.read_text())
    if binding!={'schema':'generated-runtime-binding-v1','profile_id':PROFILE_ID,'profile_sha256':PROFILE_SHA}:raise ValueError('Unsupported generated runtime binding.')
    if PROFILE.is_symlink() or sha(PROFILE)!=PROFILE_SHA:raise ValueError('Generated runtime profile identity changed.')
    profile=json.loads(PROFILE.read_text())
    if profile['id']!=PROFILE_ID or profile['scope']!='GENERATED-only Java1.12.2 DEFAULT Overworld; structuresON; emptyoptions':raise ValueError('Unsupported generated runtime domain.')
    if str(Path(sys.executable).absolute())!=profile['python']['path'] or sha(sys.executable)!=profile['python']['sha256']:raise ValueError('Generated runtime Python identity changed.')
    for path,digest in profile['files'].items():
        if sha(path)!=digest:raise ValueError('Generated runtime artifact changed: '+path)
    directory=Path(profile['classes'])
    if sorted(str(p) for p in directory.rglob('*') if p.is_file())!=sorted(profile['class_files']):raise ValueError('Generated runtime helper shadow files.')
    if any(Path(p).is_symlink() or Path(p).stat().st_mode&0o777!=0o444 for p in profile['class_files']+[profile['jar']]):raise ValueError('Generated runtime artifact is not immutable/read-only.')
    profile['profile_sha256']=PROFILE_SHA
    return profile


def selected(*, slime=False):
    import generated_runtime_current
    current=None if slime else generated_runtime_current.selected()
    if current is not None:
        return current
    profile=legacy_selected()
    if profile is not None and slime:
        profile['slime']=True
    return profile


def require(profile):
    current=selected(slime=True) if profile['id']==PROFILE_ID and profile.get('slime') else selected()
    if current is None or current['profile_sha256']!=profile['profile_sha256']:raise ValueError('Reviewed generated runtime is not active.')
    return current


def inventory(profile,seed,chunks):
    profile=require(profile)
    if type(seed) is not int or not -(1<<63)<=seed<(1<<63):raise ValueError('Exact signed int64 seed required.')
    if not 1<=len(chunks)<=256 or len({(x,z) for x,_,z in chunks})!=len(chunks):raise ValueError('Generated inventory incomplete: chunk cap or duplicate chunk.')
    if any(type(v) is not int for row in chunks for v in row) or any(not(-1875000<=x<1875000 and -1875000<=z<1875000 and 0<=height<=256) for x,height,z in chunks) or sum(256*height for _,height,_ in chunks)>16777216:raise ValueError('Generated inventory incomplete: supported coordinate/height/block cap.')
    runs=TOOL/'target/generated-runtime-runs';runs.mkdir(parents=True,exist_ok=True)
    directory=Path(tempfile.mkdtemp(prefix='inventory-',dir=runs))
    source=directory/'chunks.bin';output=directory/'inventory.bin'
    source.write_bytes(b''.join(struct.pack('>iii',*row) for row in chunks))
    return _execute(profile,directory,source,output,['--inventory',str(seed),str(source),str(output)])


def slime_authority(profile):
    profile=require(profile)
    if SLIME_PROFILE.is_symlink() or sha(SLIME_PROFILE)!=SLIME_PROFILE_SHA:raise ValueError('Slime eligibility profile identity changed or unavailable.')
    authority=json.loads(SLIME_PROFILE.read_text())
    if (authority['schema']!='generated-slime-eligibility-v1' or authority['id']!='official-server-slime-list-l01-v1' or
            authority['runtime_profile_id']!=profile['id'] or authority['runtime_profile_sha256']!=profile['profile_sha256'] or
            authority['runtime_sha256']!=profile['runtime_sha256']):raise ValueError('Slime eligibility runtime/domain mismatch.')
    for path,digest in authority['files'].items():
        if sha(path)!=digest:raise ValueError('Slime eligibility evidence identity changed: '+path)
    if sha(authority['predicate_class'])!=authority['predicate_class_sha256']:raise ValueError('Slime native predicate identity changed.')
    return authority['id']


def clearance(profile,seed,points,max_clearance,*,biome_targets=()):
    profile=require(profile)
    if type(seed) is not int or not -(1<<63)<=seed<(1<<63):raise ValueError('Exact signed int64 seed required.')
    if not 1<=len(points)<=1000000 or type(max_clearance) is not int or not 0<=max_clearance<=1000000:raise ValueError('Generated clearance incomplete: point/clearance cap.')
    if any(len(p)!=3 or any(type(v) is not int for v in p) or not(-30000000<=p[0]<30000000 and 0<=p[1]<256 and -30000000<=p[2]<30000000) for p in points):raise ValueError('Generated clearance requires supported Overworld coordinates.')
    authority=None
    if biome_targets:
        authority=slime_authority(profile)
        covered={tuple(p) for p in points}
        if len(biome_targets)>1000000 or any(len(p)!=3 or any(type(v) is not int for v in p) or tuple(p) not in covered for p in biome_targets):raise ValueError('Slime biome query requires exact scanned attempt coordinates; incomplete footprint.')
    runs=TOOL/'target/generated-runtime-runs';runs.mkdir(parents=True,exist_ok=True)
    directory=Path(tempfile.mkdtemp(prefix='clearance-',dir=runs))
    source=directory/'points.bin';output=directory/'clearance.bin'
    source.write_bytes(b''.join(struct.pack('>iii',*p) for p in points))
    biome_request=None
    if biome_targets:
        biome_file=directory/'biome-targets.bin'
        biome_file.write_bytes(b''.join(struct.pack('>iii',*p) for p in biome_targets))
        biome_request=(biome_file,sha(biome_file),authority)
    arguments=[str(seed),str(source),str(output)]+([str(biome_request[0])] if biome_request else ['-'] if max_clearance else [])
    if max_clearance:arguments.append(str(max_clearance))
    return _execute(profile,directory,source,output,arguments,biome_request=biome_request)


def _execute(profile,directory,source,output,arguments,*,biome_request=None):
    process_path=TOOL/'scanner_process.py'
    if sha(process_path)!=profile['process_sha256']:raise ValueError('Generated runtime process guard changed.')
    spec=importlib.util.spec_from_file_location('generated_process_guard',process_path)
    process=importlib.util.module_from_spec(spec);spec.loader.exec_module(process)
    command=[profile['java'],'-Xmx512m','-cp',profile['classes']+':'+profile['jar'],'TerrainScan']+arguments
    def preflight():
        require(profile)
        if biome_request:
            if slime_authority(profile)!=biome_request[2] or sha(biome_request[0])!=biome_request[1]:raise ValueError('Slime biome request/evidence changed.')
        import os
        if any(os.environ.get(n) for n in ('JAVA_TOOL_OPTIONS','_JAVA_OPTIONS','JDK_JAVA_OPTIONS','CLASSPATH')):raise ValueError('Generated runtime JVM injection.')
    def verify():
        require(profile)
        if biome_request and (slime_authority(profile)!=biome_request[2] or sha(biome_request[0])!=biome_request[1]):raise ValueError('Slime biome request/evidence changed during execution.')
        if output.stat().st_size>4194304:raise ValueError('Generated scanner incomplete: output cap.')
        output.chmod(0o444)
    process.bounded(command,directory/'ledger.jsonl',directory/'process',preflight,
        wall=30,total=30,max_starts=1,rss=768*1024**2,log_cap=8*1024**2,
        output_path=output,output_cap=4194304,postflight=verify,
        binding={'profile_id':profile['id'],'profile_sha256':profile['profile_sha256'],'request_sha256':sha(source),
                 'slime_eligibility_id':biome_request[2] if biome_request else None,
                 'biome_targets_sha256':biome_request[1] if biome_request else None})
    return output.read_bytes()


def palette_properties(profile,states):
    profile=require(profile)
    facts=json.loads(Path(profile['palette']).read_text())
    rows={row['key']:row for row in facts['palette']}
    aliases={}
    for text in facts['aliases']:
        source,target=text.split('=',1);_,block,meta=source.rsplit('/',2)
        aliases[int(block)*16+int(meta)]=target
    result={}
    for legacy in states:
        if type(legacy) is not int or not 0<=legacy<=65535:raise ValueError('Unsupported legacy state input.')
        key=aliases.get(legacy)
        if key not in rows:raise ValueError('Native palette mapping incomplete/unsupported legacy state: '+str(legacy))
        name,properties=key[:-1].split('[',1)
        state={'Name':(8,name)}
        if properties:state['Properties']=(10,{k:(8,v) for k,v in (item.split('=',1) for item in properties.split(','))})
        result[legacy]={'state':state,'tick_randomly':rows[key]['tick']}
    return result
