"""Explicit target sets and final-only native output for ordinary farm footprints."""
from array import array
import json
from pathlib import Path
import sys

from populated_reference_v3 import Reader
from runtime_assets import installed

TOOL = Path(__file__).resolve().parent
BINDING = TOOL / 'populated-farm-runtime-binding.json'
BINDING_SHA = '2c5c6bb91b461c64b6fd3acafd600e61b53b1401c259d4c70306d4dda34c2fd5'
CONTEXT_BINDING = TOOL / 'populated-context-runtime-binding.json'
CONTEXT_BINDING_SHA = 'b9a3c4f6be56a732db96bd2b83be1460faa7538bbc4f70b1843c425187f254cf'
TARGET_CAP = 208
CHUNK_CAP = 512
TRACE_CAP = 32 * 1024**2
REFERENCE_CAP = 128 * 1024**2


def registration(check):
    context=CONTEXT_BINDING.exists() or CONTEXT_BINDING.is_symlink()
    binding,binding_digest=(CONTEXT_BINDING,CONTEXT_BINDING_SHA) if context else (BINDING,BINDING_SHA)
    if not binding.exists() and not binding.is_symlink():
        return None
    if binding_digest is None:
        raise ValueError('Expanded native farm helper is awaiting a reviewed compiled seal')
    profile = json.loads(check(binding,binding_digest).read_text())
    if profile['schema'] != ('p01-farm-runtime-v2' if context else 'p01-farm-runtime-v1'):
        raise ValueError('Unknown expanded population runtime')
    if context:
        receipt=json.loads(check(profile['compiled_receipt'],profile['compiled_seal_sha256']).read_text())
        if receipt['class_sha256']!=profile['class_sha256'] or profile['snapshot_scope']!='all-loaded-v2':
            raise ValueError('Context writer receipt or scope mismatch')
        cap=profile.get('fluid_cell_cap')
        if cap is not None and (cap!=100000 or receipt.get('fluid_cell_cap')!=cap):
            raise ValueError('Fluid frontier cell bound is not sealed')
    classes = installed(profile['classes'])
    expected = classes / 'P01FarmRun.class'
    auxiliary=profile.get('auxiliary_classes',{})
    if bool(auxiliary)!=(profile.get('fluid_closure')=='native-frontier-v1'):
        raise ValueError('Fluid frontier helper closure missing')
    if auxiliary and (not context or set(auxiliary)!={'FluidFrontier.class','FluidFrontier$Blocks.class'}
                      or profile.get('fluid_closure')!='native-frontier-v1'
                      or auxiliary!=receipt.get('auxiliary_class_sha256')):
        raise ValueError('Unsupported fluid frontier class closure')
    if classes.is_symlink() or set(classes.iterdir()) != {expected,*[classes/name for name in auxiliary]}:
        raise ValueError('Expanded population classpath membership changed')
    if check(expected,profile['class_sha256']).stat().st_mode & 0o777 != 0o444:
        raise ValueError('Expanded population class must be read-only')
    for name,digest in auxiliary.items():
        if check(classes/name,digest).stat().st_mode & 0o777 != 0o444:
            raise ValueError('Fluid frontier class must be read-only')
    return dict(profile, classes=str(classes), binding_sha256=binding_digest, target_cap=TARGET_CAP)


def snapshot(raw, targets):
    if len(raw)>REFERENCE_CAP:
        raise ValueError('Farm snapshot byte cap')
    reader = Reader(raw)
    magic,=reader.unpack('I')
    if magic not in (0x50305301,0x50305302):
        raise ValueError('Unknown farm snapshot format')
    palette = []
    for _ in range(reader.count(65535)):
        state = reader.text()
        block, tick = reader.unpack('i?')
        if not 0 <= block <= 4095 or (palette and state <= palette[-1]['state']):
            raise ValueError('Invalid farm palette')
        palette.append(dict(state=state,block_id=block,tick_randomly=tick))
    if not palette:
        raise ValueError('Empty farm palette')
    columns = {}
    required={(x,z) for x,_,z in targets}
    count=reader.count(CHUNK_CAP) if magic==0x50305302 else len(targets)
    previous=None
    for ordinal in range(count):
        phase,x,z,populated,light = reader.unpack('Bii??')
        if phase!=2 or not(-1875000<=x<1875000 and -1875000<=z<1875000):
            raise ValueError('Farm snapshot phase or coordinates invalid')
        if magic==0x50305301 and (x,z)!=(targets[ordinal][0],targets[ordinal][2]):
            raise ValueError('Farm snapshot target order or population coverage changed')
        if previous is not None and (x,z)<=previous:
            raise ValueError('Farm snapshot context order or uniqueness changed')
        previous=(x,z)
        if (x,z) in required and not populated:
            raise ValueError('Farm snapshot target population incomplete')
        states = array('H')
        states.frombytes(reader.take(65536 * 2))
        if sys.byteorder == 'little':
            states.byteswap()
        if max(states) >= len(palette):
            raise ValueError('Farm snapshot has an unregistered state')
        biomes = reader.take(256)
        heights = reader.unpack('256i')
        if any(not 0 <= height <= 256 for height in heights):
            raise ValueError('Farm snapshot invalid native heightmap')
        lights = [reader.take(4096) if reader.unpack('?')[0] else None for _ in range(16)]
        columns[2,x,z] = dict(states=states,biomes=biomes,heights=heights,lights=lights,
                              populated=populated,light_populated=light)
    if reader.unpack('B') != (127,):
        raise ValueError('Farm snapshot has extra target columns')
    reader.end()
    if not required<={(x,z) for _,x,z in columns}:
        raise ValueError('Farm snapshot missing required target')
    return dict(palette=palette,columns=columns,scope='all-loaded-v2' if magic==0x50305302 else 'targets-v1')
