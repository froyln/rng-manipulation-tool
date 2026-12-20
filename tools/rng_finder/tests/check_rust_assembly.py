"""Compare default CLI assembly with the feature-enabled Python reference."""
import difflib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

TOOL = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOL))
from combine import read_nbt
import backend
from unittest.mock import patch

CASES = [
    ('Mob', '--auto-height --view-distance 10 --players-min 1 --players-max 1'),
    ('Fortune', '--fortune 12345 diamond 3 4 0 0 25 0 10 out'),
    ('Iron', '--golem 12345 0 0 128 10 out'),
    ('Gold', '--portal 12345 3 -10000 -10000 25 0 10 out --portal-tick-model'),
    ('Exact', '--portal 553 3 2560 2560 0 29 10 out --exact-advances'),
]


def build_cli(target, *options):
    subprocess.run(['cargo', 'build', '--release', '--locked', '--bin', 'rng-finder',
                    '--manifest-path', TOOL / 'Cargo.toml', '--target-dir', target, *options],
                   check=True)
    return target / 'release/rng-finder'


def run(binary, args, legacy):
    with tempfile.TemporaryDirectory() as temp:
        env = os.environ.copy()
        env['RNG_DESKTOP_PLANS'] = '1'
        if legacy:
            env['RNG_PYTHON_ASSEMBLY'] = '1'
        else:
            env.pop('RNG_PYTHON_ASSEMBLY', None)
            env['PATH'] = temp
        result = subprocess.run([binary, *args.split()], cwd=temp, env=env,
                                input='12345\nwitch\n0\n0\n128\n16\nout\n', text=True,
                                capture_output=True, timeout=120)
        assert result.returncode == 0, result.stderr
        files = {p.name: p.read_bytes() for p in (Path(temp) / 'out').iterdir()}
        files['rng-combined.schematic'] = read_nbt(files['rng-combined.schematic'])
        if '--auto-height' in args:
            with patch.dict(os.environ, env, clear=True):
                raw, plan = backend.prepared_files(Path(temp) / 'out')
                assert read_nbt(raw) == files['rng-combined.schematic']
                files['desktop-0.txt'] = plan.encode()
        else:
            # Reassemble each shift independently with the original Python geometry.
            with patch.dict(os.environ, env, clear=True):
                for shift in range(0, 129 if '--portal' in args else 161, 32):
                    raw, plan = backend.prepared_files(Path(temp) / 'out', shift)
                    assert read_nbt(raw) == files['rng-combined.schematic']
                    files[f'desktop-{shift}.txt'] = plan.encode()
                    if shift and not legacy:
                        del files[f'rng-combined-plan-{shift}.txt']
        return files


binary = build_cli(TOOL / 'target')

with tempfile.TemporaryDirectory() as temp:
    assert (TOOL / 'export_shared_detector.py').is_file()
    env = dict(os.environ, RNG_PYTHON_ASSEMBLY='1')
    args = [binary, *CASES[1][1].split()]
    failed = subprocess.run(args, cwd=temp, env=env, capture_output=True, timeout=30)
    assert failed.returncode and b'Unset RNG_PYTHON_ASSEMBLY' in failed.stderr, failed.stderr
    output = Path(temp) / 'out'
    assert not output.exists() or not any(output.iterdir())
    print('Default CLI rejected the Python override with the reference script present')

with tempfile.TemporaryDirectory() as target:
    reference = build_cli(Path(target), '--features', 'python-reference')
    for name, args in CASES:
        expected = run(reference, args, True)
        actual = run(binary, args, False)
        assert expected.keys() == actual.keys()
        for key, value in expected.items():
            if key.endswith('.txt'):
                assert actual[key] == value, ''.join(difflib.unified_diff(
                    value.decode().splitlines(True), actual[key].decode().splitlines(True)))[:1400]
            elif isinstance(value, dict):
                assert value.keys() == actual[key].keys()
                for tag in value:
                    assert actual[key][tag] == value[tag], (name, tag)
            else:
                assert actual[key] == value, key
        print(name, 'matched CLI and desktop plans at every height, components and all combined tags')
        del expected, actual, value

# Fail after both combined files have been created. Preserve unrelated bytes
# and remove every new file so a retry can use the same directory.
with tempfile.TemporaryDirectory() as temp:
    output = Path(temp) / 'out'
    output.mkdir()
    existing = output / '.rng-finder-plan.tmp'
    existing.write_bytes(b'original')
    env = dict(os.environ, PATH=temp)
    env.pop('RNG_PYTHON_ASSEMBLY', None)
    args = [binary, *CASES[1][1].split()]
    failed = subprocess.run(args, cwd=temp, env=env, capture_output=True, timeout=30)
    assert failed.returncode and b'Shared detector export failed' in failed.stderr
    assert list(output.iterdir()) == [existing] and existing.read_bytes() == b'original'
    existing.unlink()
    subprocess.run(args, cwd=temp, env=env, check=True, capture_output=True, timeout=30)
    assert (output / 'rng-combined.schematic').is_file()
    print('Late collision rolled back all new files and retry succeeded')
