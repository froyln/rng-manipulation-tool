"""Build optional standalone calculators and record local identities for export checks."""
import hashlib
import json
from pathlib import Path
import subprocess

TOOL = Path(__file__).resolve().parent
ROOT = TOOL.parents[1]
TARGET = TOOL / 'target'
ENGINES = ['quad_schedule', 'quad_pass', 'advanced_pass', 'mwr_arithmetic']


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build():
    subprocess.run(['cargo', 'build', '--locked', '--target-dir', str(TARGET),
                    *[arg for name in ENGINES for arg in ('--example', name)]], cwd=TOOL, check=True)
    binaries = [TARGET / 'debug/examples' / name for name in ENGINES]
    files = [*binaries, TOOL / 'Cargo.toml', TOOL / 'Cargo.lock', TOOL / 'StrictGaussian.java']
    for pattern in ('*.py', 'src/*.rs', 'examples/*.rs', 'examples/*.json'):
        files.extend(TOOL.glob(pattern))
    hashes = {str(path.relative_to(ROOT)): digest(path) for path in sorted(files)}
    reset, cursor, advanced, arithmetic = [str(p.relative_to(ROOT)) for p in binaries]
    record = dict(schema='standalone-local-build-v1', files=hashes, engine=cursor,
                  reset_engine=reset, advanced_engine=advanced, arithmetic_engine=arithmetic)
    for name, data in [('pass', record), ('schedule', dict(record, engine=reset))]:
        (TARGET / (name + '.json')).write_text(json.dumps(data, sort_keys=True))
    (TARGET / 'advanced.json').write_text(json.dumps(dict(
        parent_registration_sha256=digest(TARGET / 'pass.json'), files=hashes), sort_keys=True))


if __name__ == '__main__':
    build()
