"""Desktop adapter for standalone declared-entry arithmetic."""
import hashlib
import json
from pathlib import Path
import shutil

import arithmetic as core


def read_request(path):
    path = Path(path).expanduser().resolve()
    if not path.is_file() or path.stat().st_size > 4 * 1024 * 1024:
        raise ValueError('Choose a request JSON file of at most 4 MiB. See README.md.')
    raw = path.read_bytes()
    try:
        request = core.loads(raw)
    except RecursionError:
        raise ValueError('Request JSON nesting is too deep.') from None
    return path, hashlib.sha256(raw).hexdigest(), request


def validate_snapshot(source):
    snapshot = core.loads((Path(source) / 'arithmetic-snapshot.json').read_text())
    _, digest, request = read_request(snapshot['path'])
    if digest != snapshot['request_sha256'] or request['profile'] != snapshot['profile']:
        raise ValueError('Request changed. Run arithmetic again before export.')
    if core.profile_identity(request['profile'])['fingerprint'] != snapshot['local_build']:
        raise ValueError('Calculator changed. Run again.')
    for name, expected in snapshot['outputs'].items():
        if core.sha(Path(source) / name) != expected:
            raise ValueError('Result changed. Run arithmetic again before export.')


def run(path, output, emit):
    emit('progress', stage='Validating explicit request and local calculator identity…')
    path, digest, request = read_request(path)
    try:
        result = core.run(request)
    except FileNotFoundError as failure:
        raise ValueError('Build the calculators with cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines. ' + str(failure)) from None
    if read_request(path)[1] != digest:
        raise ValueError('Request changed during calculation. Run arithmetic again.')
    if core.profile_identity(request['profile'])['fingerprint'] != result['local_build']:
        raise ValueError('Calculator changed during arithmetic.')
    label = 'Declared-entry arithmetic'
    plan = ('Experimental multi-hut arithmetic — ' + label + '\n'
            'No accepted births, yield or full-pass forecast. Local build profile and RNG states are explicit inputs.\n\n'
            + json.dumps(result, indent=2, sort_keys=True) + '\n')
    directory = Path(output)
    directory.mkdir(parents=True, exist_ok=False)
    try:
        (directory / 'arithmetic-result.json').write_text(json.dumps(result, indent=2, sort_keys=True) + '\n')
        (directory / 'arithmetic-result.txt').write_text(plan)
        snapshot = {'path': str(path), 'request_sha256': digest, 'profile': request['profile'],
                    'local_build': result['local_build'], 'outputs': {name: core.sha(directory / name) for name in ['arithmetic-result.json', 'arithmetic-result.txt']}}
        (directory / 'arithmetic-snapshot.json').write_text(json.dumps(snapshot, sort_keys=True))
    except BaseException:
        shutil.rmtree(directory)
        raise
    return dict(kind='result', plan=plan, coordinates=[], region=[], index=0,
                requirements=[label, 'Local calculator identity; declared entry states only.'])
