"""Bounded reset/advance input schedules; no spawn or yield model."""
import hashlib
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess

TOOL = Path(__file__).resolve().parent
REPO = TOOL.parents[1]
REGISTRATION = REPO / 'tools/rng_finder/target/schedule.json'


class FieldError(ValueError):
    def __init__(self, field, message):
        super().__init__(message)
        self.field = field


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def retained_distance_possible(afk, box):
    def center(n):
        rounded=struct.unpack('f',struct.pack('f',float(n)))[0]
        return struct.unpack('f',struct.pack('f',rounded+0.5))[0]
    # Native spawner uses float X/Z centers and integerY; 128 is a retention policy, not an admission gate.
    return any(576 <= (center(x)-afk[0])**2+(y-afk[1])**2+(center(z)-afk[2])**2 <= 16384
               for x in range(box[0],box[3]+1) for y in range(box[1],box[4]+1) for z in range(box[2],box[5]+1))


def identity():
    try:
        registration = json.loads(REGISTRATION.read_text())
        for name, expected in registration['files'].items():
            if digest(REPO / name) != expected:
                raise ValueError('Schedule implementation identity changed; restore the registered files or review a new registration.')
        return REPO / registration['engine'], digest(REGISTRATION)
    except FileNotFoundError as error:
        raise ValueError('Schedule engine/registration missing. Run cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines. ' + str(error)) from None


def validate(values):
    if type(values) is not dict:
        raise FieldError('quad_seed', 'Expected a form object with string values.')
    for key,value in values.items():
        if type(value) is not str:
            raise FieldError(key, 'Form values must be strings.')
    def fail(key, message):
        raise FieldError(key, message)
    def integer(key, low, high):
        try:
            value = int(values[key])
            if str(value) != values[key].strip() or not low <= value <= high:
                raise ValueError()
            return value
        except (ValueError, KeyError, TypeError):
            fail(key, f'Enter an integer from {low} to {high}.')
    seed = integer('quad_seed', -(1 << 63), (1 << 63)-1)
    radius = integer('quad_radius', 0, 8)
    low = integer('quad_low', 0, 1000)
    high = integer('quad_high', low, 1000)
    mode = values.get('quad_search')
    if mode not in ('Known region', 'Region radius'):
        fail('quad_search', 'Choose Known region or Region radius.')
    if mode == 'Known region':
        radius = 0
    total = (2*radius+1)**2*(high-low+1)
    if total > 100000:
        fail('quad_high', 'At most 100000 region/advance pairs; reduce radius or advance range.')
    reset = values.get('quad_reset')
    if reset not in ('Bounded nextInt(60) x4', 'Idealized four raw draws'):
        fail('quad_reset', 'Choose an explicit reset profile.')
    def numbers(key, raw, count, integer_only=True):
        try:
            result = [int(s.strip()) if integer_only else float(s.strip()) for s in raw.split(',')]
            if len(result) != count or any(not math.isfinite(n) for n in result):
                raise ValueError()
            return result
        except (TypeError, ValueError, OverflowError):
            fail(key, f'Enter {count} comma-separated finite numbers' + (' (integers).' if integer_only else '.'))
    afk = numbers('quad_afk', values.get('quad_afk', ''), 3, False)
    if not (-30000000 <= afk[0] < 30000000 and -30000000 <= afk[2] < 30000000 and 0 <= afk[1] < 256):
        fail('quad_afk', 'AFK must be inside the Overworld border and Y0..255.')
    player = [math.floor(afk[0]/16), math.floor(afk[2]/16)]
    center = numbers('quad_center', values.get('quad_center', ''), 2)
    if any(not -30000000 <= n < 30000000 for n in center):
        fail('quad_center', 'Known/center block coordinates must be inside +/-30000000.')
    region = [n//1280 for n in center]
    if any(not -23438 <= n-radius <= n+radius <= 23437 for n in region):
        fail('quad_center', 'Region square exceeds the supported world range.')
    provenance = values.get('quad_provenance', '').strip()
    if not 1 <= len(provenance) <= 2000:
        fail('quad_provenance', 'Declare box/height provenance (save/capture/source); supplied metadata is not verified terrain.')
    huts = []
    for i in range(1, 5):
        key = f'quad_hut{i}'
        raw = values.get(key, '').strip()
        if not raw:
            continue
        parts = raw.split(';')
        if len(parts) != 2:
            fail(key, 'Enter chunkX,chunkZ;minX,minY,minZ,maxX,maxY,maxZ. Leave unused huts blank.')
        chunk = numbers(key, parts[0], 2)
        box = numbers(key, parts[1], 6)
        if any(abs(n)>1875000 for n in chunk) or any(abs(chunk[a]-player[a])>7 for a in (0,1)):
            fail(key, 'Hut chunk must be in the AFK 15x15 eligible square and world range.')
        if any(h['chunk']==chunk for h in huts):
            fail(key, 'Duplicate hut chunk.')
        if not (0 <= box[1] <= box[4] <= 255 and box[0] <= box[3] and box[2] <= box[5]):
            fail(key, 'Box minima must not exceed maxima; Y must be0..255.')
        if any(not chunk[a]*16 <= box[b] <= box[b+3] < chunk[a]*16+16 for a,b in [(0,0),(1,2)]):
            fail(key, 'Supply the actual terrain-adjusted hut box inside its declared chunk.')
        if not retained_distance_possible(afk,box):
            fail(key, 'No discrete spawn center satisfies the [24,128] AFK admission/retention envelope; this is metadata eligibility, not a native spawn failure.')
        huts.append({'chunk':chunk,'box':box,'metadata':'user-supplied; not independently verified'})
    if not huts:
        fail('quad_hut1', 'Enter at least one hut; up to four are supported.')
    players = integer('quad_players', 1, 100)
    history = values.get('quad_history')
    order = None
    if history == 'Captured exact order':
        try:
            if len(values.get('quad_order',''))>65536:
                raise ValueError()
            order=json.loads(values.get('quad_order',''))
            expected={(player[0]+x,player[1]+z) for x in range(-7,8) for z in range(-7,8)}
            if (type(order) is not list or len(order)!=225 or any(type(p) is not list or len(p)!=2 or any(type(n) is not int for n in p) for p in order)
                    or {tuple(p) for p in order}!=expected):
                raise ValueError()
        except (ValueError, TypeError, RecursionError):
            fail('quad_order', 'Supply a captured JSON array containing each of the225 eligible chunks exactly once.')
        if not values.get('quad_order_provenance','').strip():
            fail('quad_order_provenance', 'Declare the captured order source/history; this is an exact supplied order, not independently certified.')
    elif history != 'Infer from max players':
        fail('quad_history','Choose captured order or explicit max-player inference.')
    return dict(seed=seed,region=region,radius=radius,low=low,high=high,total=total,afk=afk,player=player,
                huts=huts,provenance=provenance,players=players,history=history,order=order,
                order_provenance=values.get('quad_order_provenance',''),reset='bounded' if reset.startswith('Bounded') else 'raw')


def validate_snapshot(source):
    snapshot=json.loads((Path(source)/'quad-snapshot.json').read_text())
    if identity()[1]!=snapshot['registration_sha256']:
        raise ValueError('Schedule registration changed. Run again before export.')
    for name, expected in snapshot['outputs'].items():
        if digest(Path(source)/name)!=expected:
            raise ValueError('Schedule result changed. Run again before export.')


def run(values, output, emit):
    request=validate(values)
    engine, registration=identity()
    chunks=[(request['player'][0]+x,request['player'][1]+z) for x in range(-7,8) for z in range(-7,8)]
    regions=[(x,z) for x in range(request['region'][0]-request['radius'],request['region'][0]+request['radius']+1)
             for z in range(request['region'][1]-request['radius'],request['region'][1]+request['radius']+1)]
    emit('progress',stage=f"Preparing {request['total']} finite input pairs; no witch forecast…")
    process=subprocess.Popen([str(engine)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    rows=[]
    try:
        if request['order'] is None:
            process.stdin.write(''.join(f'hash {x} {z}\n' for x,z in chunks));process.stdin.flush()
            hashes=[int(process.stdout.readline()) for _ in chunks]
            capacity=16
            while capacity*3<255*request['players']*4:
                capacity*=2
            # shortcut: fresh Java8 bucket order with X-outer insertion; historical resize/tree bins remain unmodeled.
            order=[list(p) for _,p in sorted(zip(hashes,chunks),key=lambda item:item[0]&(capacity-1))]
        else:
            capacity=None;order=request['order']
        # Exchange one region at a time so full stdin/stdout pipes cannot deadlock.
        for x,z in regions:
            process.stdin.write(f"{request['seed']} {x} {z} {request['low']} {request['high']} {request['reset']}\n");process.stdin.flush()
            for _ in range(request['low'],request['high']+1):
                rows.append(json.loads(process.stdout.readline()))
                if len(rows)%1000==0 or len(rows)==request['total']:
                    emit('progress',stage=f"Scheduled {len(rows)}/{request['total']} input pairs; witches not predicted.")
        process.stdin.close()
        if process.wait(timeout=5)!=0 or len(rows)!=request['total']:
            raise ValueError('Schedule engine failed or returned an incomplete schedule: '+process.stderr.read()[-2000:])
    finally:
        if process.poll() is None:
            process.kill()
        process.wait()
        process.stdin.close()
        process.stdout.close();process.stderr.close()
    identity()
    membership=[{**hut,'order_index':order.index(hut['chunk'])} for hut in request['huts']]
    assumptions=['Input schedules only; witches, births, full-pass consumption, yield and height optimization are not predicted.',
                 'Overworld Java1.12.2; boxes and populated-height provenance are declared inputs, not world validation.',
                 'Advances are individual raw World.rand draws; physical devices and timing require separate calibration.',
                 'World seed and reset-derived World.rand states do not establish global Math.random, entity/player RNG or updateLCG states.',
                 'Known-region and radius searches use the same region/advance enumeration.',
                 'Distance eligibility checks native float X/Z centers and integerY: distance24 is admitted;128 is retained. The128 limit is a retention policy, not a spawner admission gate.',
                 'Bounded reset models four nextInt(60) calls.' if request['reset']=='bounded' else 'Idealized four raw reset draws; not equivalent to bounded reset when rejection occurs.']
    assumptions.append('Max-player inference only; fresh capacity/insertion model does not establish historical resize/collision order.' if capacity else 'Captured exact order is supplied with provenance; no independent history verification.')
    request['seed']=str(request['seed'])  # Preserve signed64 identity in JSON readers with binary64 numbers.
    result={'schema':'quad-input-schedule-v1','status':'input_schedule_only','registration_sha256':registration,
            'request':request,'input_sha256':hashlib.sha256(json.dumps(values,sort_keys=True).encode()).hexdigest(),
            'order':order,'inferred_capacity':capacity,'hut_membership':membership,'assumptions':assumptions,'schedules':rows}
    directory=Path(output)
    directory.mkdir(parents=True,exist_ok=False)
    try:
        (directory/'quad-schedule.json').write_text(json.dumps(result,sort_keys=True)+'\n')
        (directory/'quad-schedule.txt').write_text('Quad Witch input schedules — witches not predicted\n'+'\n'.join(assumptions)+'\n'+json.dumps(result,indent=2,sort_keys=True)+'\n')
        snapshot={'registration_sha256':registration,'outputs':{name:digest(directory/name) for name in ['quad-schedule.json','quad-schedule.txt']}}
        (directory/'quad-snapshot.json').write_text(json.dumps(snapshot,sort_keys=True))
    except BaseException:
        shutil.rmtree(directory);raise
    preview='Quad Witch input schedules — witches not predicted\n'+'\n'.join(assumptions)+f'\n{len(rows)} pairs. Hut membership: '+json.dumps(membership)+'\nFirst20 pairs:\n'+json.dumps(rows[:20],indent=2)+'\nExport JSON/text for the complete schedule.'
    return dict(kind='result',plan=preview,coordinates=[],region=[],index=0,requirements=assumptions)
