"""Strict experimental arithmetic CLI. No accepted-birth or full-pass forecast."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
MASK = (1 << 48) - 1


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def pairs(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError('duplicate JSON key: ' + key)
        result[key] = value
    return result


def loads(data):
    return json.loads(data, object_pairs_hook=pairs, parse_constant=lambda s: (_ for _ in ()).throw(ValueError('nonfinite JSON: ' + s)))


def fields(value, required, optional=()):
    if type(value) is not dict or not set(required) <= value.keys() or value.keys() - set(required) - set(optional):
        raise ValueError('missing or unknown fields; required: ' + ','.join(required))


def number(value, low, high):
    if type(value) is not int or not low <= value <= high:
        raise ValueError('integer outside declared bounds')
    return value


def decimal(value, low, high):
    if type(value) is not str or not re.fullmatch(r'-?(0|[1-9][0-9]{0,19})', value) or str(int(value)) != value or not low <= int(value) <= high:
        raise ValueError('invalid decimal state/seed')
    return value


def profile_identity(identity):
    import quad_scene
    if identity != 'standalone-local-build-v1':
        raise ValueError('Expected the standalone calculator profile')
    _, fingerprint = quad_scene.identity()
    record = loads(quad_scene.REGISTRATION.read_text())
    return dict(engine=str(REPO / record['arithmetic_engine']), fingerprint=fingerprint)


def validate_events(events):
    if type(events) is not list or not 1 <= len(events) <= 1000:
        raise ValueError('event count outside bounds')
    seen = set()
    flattened = []
    for e in events:
        if type(e) is not dict or type(e.get('id')) is not str or not re.fullmatch('[A-Za-z0-9_-]{1,80}', e['id']) or e['id'] in seen:
            raise ValueError('invalid/duplicate event ID')
        seen.add(e['id'])
        kind = e.get('type')
        common = ('id', 'type', 'owner')
        owner = e.get('owner')
        if owner not in ('world', 'global'):
            raise ValueError('Standalone arithmetic accepts world and global draws only')
        if kind == 'seed':
            fields(e, common + ('external_seed',))
            seed = decimal(e['external_seed'], -(1 << 63), (1 << 63)-1)
            line = 'seed ' + seed
        else:
            extra = {'next_bits': ('bits',), 'next_int': ('bound',), 'next_int_unbounded': (),
                     'pack_length': (), 'pack_walk': ('position',)}
            if kind not in extra:
                raise ValueError('Unsupported event type')
            fields(e, common + ('entry_state',) + extra[kind], ('continues',))
            state = decimal(e['entry_state'], 0, MASK)
            if 'continues' in e and (type(e['continues']) is not str or e['continues'] not in seen or e['continues'] == e['id']):
                raise ValueError('invalid continuity reference')
            if kind == 'next_bits':
                line = 'bits ' + state + ' ' + str(number(e['bits'], 1, 32))
            elif kind == 'next_int':
                line = 'int ' + state + ' ' + str(number(e['bound'], 1, (1 << 31)-1))
            elif kind == 'next_int_unbounded':
                line = 'unbounded ' + state
            elif kind == 'pack_length':
                if owner != 'global': raise ValueError('pack owner must be global')
                line = 'pack ' + state
            elif kind == 'pack_walk':
                if owner != 'world' or type(e['position']) is not list or len(e['position']) != 3: raise ValueError('invalid walk owner/position')
                line = 'walk ' + state + ' ' + ' '.join(str(number(n, -(1 << 31), (1 << 31)-1)) for n in e['position'])
        flattened.append((e, line))
    return flattened


def run(request):
    fields(request, ('schema', 'mode', 'profile', 'events', 'limits'))
    if request['schema'] != 'mwr-arithmetic-v1' or request['mode'] != 'arithmetic':
        raise ValueError('unknown schema/mode')
    fields(request['limits'], ('max_raw_draws',))
    budget = number(request['limits']['max_raw_draws'], 1, 100000)
    profile = profile_identity(request['profile'])
    events = validate_events(request['events'])
    unsupported = None
    lines = [line for _, line in events]
    protocol = str(budget) + '\n' + '\n'.join(lines) + '\n'
    if len(protocol.encode()) > 4 * 1024 * 1024: raise ValueError('engine input limit')
    raw_results = []
    if lines:
        output = subprocess.run([profile['engine']], input=protocol, text=True, capture_output=True, timeout=30, check=True)
        if len(output.stdout) > 4 * 1024 * 1024: raise ValueError('engine output limit')
        raw_results = [loads(line) for line in output.stdout.splitlines()]
    result = {'schema': request['schema'], 'mode': request['mode'], 'profile': request['profile'],
              'input_sha256': hashlib.sha256(json.dumps(request, sort_keys=True, separators=(',', ':')).encode()).hexdigest(),
              'status': 'arithmetic_ok', 'events': []}
    result['local_build'] = profile['fingerprint']
    previous = {}
    consumed = 0
    for e, line in events:
        if not raw_results: raise ValueError('missing engine event result')
        value = raw_results.pop(0)
        if 'error' in value:
            if value['error'].startswith('unavailable:'):
                unsupported = {'event_id': e['id'], 'reason': value['error'].split(':', 1)[1]}
                break
            raise ValueError('engine: ' + value['error'])
        if e.get('continues'):
            prior = previous.get(e['continues'])
            if not prior or prior.get('owner') != e['owner'] or prior.get('state_after') != e['entry_state']:
                raise ValueError('continuity state/owner mismatch')
        consumed += value['raw_draws']
        item = {'id': e['id'], 'type': e['type'], 'owner': e['owner'], 'interpretation': 'declared_entry_arithmetic', **value}
        previous[e['id']] = item
        result['events'].append(item)
    if unsupported:
        result.update(status='unavailable', unavailable=unsupported)
    result['completed_raw_draws'] = consumed
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--input', type=Path)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--format', choices=('json', 'text'), default='json')
    args = parser.parse_args()
    try:
        if args.input and args.input.stat().st_size > 4*1024*1024: raise ValueError('request size limit')
        raw = args.input.read_bytes() if args.input else sys.stdin.buffer.read(4*1024*1024+1)
        if len(raw) > 4*1024*1024: raise ValueError('request size limit')
        result = run(loads(raw))
    except (ValueError, KeyError, TypeError, RecursionError, OSError, subprocess.SubprocessError) as failure:
        result = {'schema': 'mwr-arithmetic-v1', 'status': 'invalid', 'reason': str(failure)}
    text = json.dumps(result, sort_keys=True, separators=(',', ':')) + '\n'
    if args.format == 'text':
        text = result['status'] + '\n' + '\n'.join(json.dumps(e, sort_keys=True) for e in result.get('events', [])) + '\n'
        if result.get('reason') or result.get('unavailable'): text += json.dumps(result.get('unavailable', result.get('reason'))) + '\n'
    if args.output:
        try:
            with args.output.open('x') as stream: stream.write(text)
        except OSError as failure:
            sys.stdout.write(json.dumps({'schema':'mwr-arithmetic-v1','status':'invalid','reason':'export: '+str(failure)},sort_keys=True)+'\n')
            return 2
    else:
        sys.stdout.write(text)
    return 2 if result['status'] == 'invalid' else 3 if result['status'] == 'unavailable' else 0


if __name__ == '__main__':
    raise SystemExit(main())
