"""Read a sealed reference in place. Never import its code or save its contents."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch

from check_rust_snapshot import TOOL, WORKER, inspect_python, populated_cleanup, populated_reference_v3
from combine import read_nbt
import populated_validated_receipt as receipt


def read_json(path, digest, limit):
    path = Path(path)
    if path.is_symlink() or path.stat().st_size > limit:
        raise ValueError('Invalid sealed receipt path or size')
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError('Sealed receipt changed')
    return raw


def compare_worker_export(worker, static, source, report, changed_report):
    plan = source / 'rng-finder-plan.txt'
    plan.write_bytes(report.encode())
    exported = source.with_name(source.name + '-exported')
    rejected = source.with_name(source.name + '-rejected')
    exported.mkdir()
    rejected.mkdir()

    def files(directory):
        return {path.name: path.read_bytes() for path in directory.iterdir()}

    def invoke(destination, *, corrupt_digest=False):
        pins = {name: hashlib.sha256(data).hexdigest() for name, data in files(source).items()}
        if corrupt_digest:
            pins[next(name for name in pins if name.startswith('rng-combined.'))] = '0' * 64
        request = dict(action='export', require_populated=True, source=str(source),
                       destination=str(destination), expected_sha256=pins)
        result = subprocess.run([worker], input=json.dumps(request) + '\n', text=True,
                                capture_output=True, timeout=90, cwd=source.parent,
                                env={'PATH': '', 'RNG_TEST_STATIC_TOOL': str(static)})
        assert result.stdout, result.stderr[:150]
        event = json.loads(result.stdout)
        return result, event

    def reject(destination, expected, **options):
        _, event = invoke(destination, **options)
        assert event['kind'] == 'error', event
        assert files(destination) == expected
        return event

    original = files(source)
    result, event = invoke(exported)
    assert result.returncode == 0 and event['kind'] == 'exported', event
    assert files(exported) == original
    reject(exported, original)

    plan.write_bytes(changed_report.encode())
    reject(rejected, {})
    prefix, tail = report.replace('\r\n', '\n').split(populated_cleanup.MARKER, 1)
    metadata, build = tail.split('\n\n', 1)
    inventory = json.loads(metadata)
    inventory['materials']['invented'] = 1
    changed = prefix + populated_cleanup.MARKER + json.dumps(inventory) + '\n\n' + build
    plan.write_bytes(changed.encode())
    assert 'differs from the sealed reference' in reject(rejected, {})['message']
    plan.write_bytes(original[plan.name])
    reject(rejected, {}, corrupt_digest=True)

    (static / 'populated-dynamic-binding.json').write_text('{}\n')
    reject(rejected, {})
    (static / 'populated-dynamic-binding.json').unlink()
    assert files(source) == original
    print(f'Static Rust worker exported exact {source.name} bytes and rejected re-export, '
          'changed seed, altered material counts, wrong digest and invalid dynamic binding.')


def compare_worker_preparation(worker, static, schematic, seed, fixtures):
    encoded = base64.b64encode(schematic).decode('ascii')

    def invoke(plan, value, mode='Gold'):
        request = dict(mode=mode, values={'seed': value}, plan=plan, artifact=encoded)
        return subprocess.run([worker], input=json.dumps(request) + '\n', text=True,
                              capture_output=True, timeout=90, cwd=TOOL,
                              env=dict(os.environ, RNG_TEST_STATIC_TOOL=str(static)))

    def normalized_report(report, artifact):
        _, metadata = report.split(populated_cleanup.MARKER, 1)
        data = json.loads(metadata.split('\n\n', 1)[0])
        digest = hashlib.sha256(artifact).hexdigest()
        assert data['artifact_sha256'] == digest
        return report.replace(f'"artifact_sha256":"{digest}"', '"artifact_sha256":"verified"', 1)

    for mode, plan, expected_artifact, expected_report in fixtures:
        result = invoke(plan, seed, mode)
        assert result.returncode == 0, result.stderr[:150]
        event = json.loads(result.stdout)
        assert isinstance(event['native'], bool)
        artifact = base64.b64decode(event['artifact'], validate=True)
        root_name = '' if event['native'] else 'Schematic'
        assert read_nbt(artifact, root_name=root_name) == read_nbt(expected_artifact, root_name=root_name)
        assert normalized_report(event['plan'], artifact) == normalized_report(expected_report, expected_artifact)

    plan = fixtures[0][1]
    wrong_seed = str(int(seed) ^ 1)
    bad_seed = invoke(plan.replace(f'World seed: {seed}', f'World seed: {wrong_seed}'), wrong_seed)
    assert bad_seed.returncode != 0, bad_seed.stdout[:150]

    locator = static / 'populated-dynamic-binding.json'
    locator.write_text('{}\n')
    invalid_binding = invoke(plan, seed)
    locator.unlink()
    assert invalid_binding.returncode != 0, invalid_binding.stdout[:150]
    print('Static Rust preparation matched Python for Iron and Gold heights 0 and 96 and rejected '
          'a wrong seed and an invalid dynamic binding.')


def compare_static_export(tool, registration, binding, snapshot, x, z, export_worker=None,
                          prepare_worker=None):
    """Exercise the static profile in isolation, without running any registered code."""
    from check_rust_populated_plan import build_schematic
    seed = str(binding['producer']['seed'])
    plan = (f'World seed: {seed}; difficulty: hard\nCombined schematic minimum corner: -2, 0, 2\n'
            f'Platform: y=0; portal blocks: y=0..15\nTick #1; list index 0; chunk ({x}, {z}) PORTAL\n')
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        static = root / 'static'
        static.mkdir()
        # Only expose the sealed static locator and its decoder dependencies.
        locator = static / 'populated-reference-binding.json'
        locator.symlink_to(tool / locator.name)
        decoders = {name + '.py' for name in registration['local_dependency_sha256']}
        decoders.update(('populated_validated_receipt.py', 'populated_reference_typed.py',
                         'typed_storage.py', 'populated_reference_v3.py'))
        for name in decoders:
            assert Path(name).name == name
            (static / name).symlink_to(tool / name)
        for name in ('seed_cleanup.py', 'combined_litematic.py'):
            (static / name).symlink_to(TOOL / name)
        schematic = build_schematic()

        def annotate(text, mode='Gold'):
            with patch.object(populated_cleanup, 'REGISTRATION', locator), \
                    patch('populated_dynamic.identity', return_value=None), \
                    patch.dict(os.environ, RNG_LITEMATIC_WORKER=''):
                return populated_cleanup.annotate(mode, {'seed': seed}, schematic, text,
                                                  reference=(binding, {'snapshot': snapshot}))

        artifact, report = annotate(plan)
        assert populated_cleanup.MARKER in report
        output = root / 'output'
        output.mkdir()
        pair = output / 'rng-combined.schematic'
        pair.write_bytes(artifact)
        def validate(text):
            (output / 'rng-finder-plan.txt').write_bytes(text.encode())
            return subprocess.run([WORKER.resolve().with_name('validate-populated'), static, output],
                                  capture_output=True, timeout=90, env={'PATH': ''})
        crlf = report.replace('\n', '\r\n')
        changed_seed = f'World seed: {int(seed) ^ 1}'
        result = validate(crlf)
        assert result.returncode == 0, result.stderr[:150]
        assert validate(report.replace(f'World seed: {seed}', changed_seed)).returncode
        assert validate(report.replace('y=0..15', 'y=16..31')).returncode
        pair.write_bytes(artifact + b'x')
        assert validate(report).returncode
        if export_worker is not None:
            pair.write_bytes(artifact)
            compare_worker_export(export_worker, static, output, crlf,
                                  crlf.replace(f'World seed: {seed}', changed_seed))
        if export_worker is not None or prepare_worker is not None:
            full_plan = plan.replace('y=0..15', 'y=96..111')
            full, text = annotate(full_plan)
            assert populated_cleanup.MARKER in text
            assert json.loads(text.split(populated_cleanup.MARKER)[1].split('\n\n')[0])['materials']
            if export_worker is not None:
                second = root / 'nonempty'
                second.mkdir()
                suffix = 'litematic' if full != artifact else 'schematic'
                (second / f'rng-combined.{suffix}').write_bytes(full)
                compare_worker_export(export_worker, static, second, text,
                                      text.replace(f'World seed: {seed}', changed_seed))
            if prepare_worker is not None:
                iron_plan = (f'World seed: {seed}\nCombined schematic minimum corner: -2, 0, 2\n'
                             f'Player position: {16*x+8}, 64, {16*z+8}\nServer view distance: 0\n')
                iron, iron_report = annotate(iron_plan, 'Iron')
                compare_worker_preparation(prepare_worker, static, schematic, seed, (
                    ('Gold', plan, artifact, report), ('Gold', full_plan, full, text),
                    ('Iron', iron_plan, iron, iron_report)))
    print('Static Python export passed native revalidation. Changed seed, height and bytes rejected.')


def compare(tool, export_worker=None, prepare_worker=None):
    locator = tool / 'populated-reference-binding.json'
    with patch.object(populated_cleanup, 'REGISTRATION', locator):
        registration = populated_cleanup.registration()
        binding = populated_cleanup.identity()
    wrapper = json.loads(read_json(registration['receipt_path'], binding['receipt_sha256'], 65536),
                         object_pairs_hook=receipt.unique_object)
    assert wrapper['producer'] == binding['producer']
    payload = read_json(wrapper['payload_path'], wrapper['payload_sha256'], receipt.MAX_RECEIPT_BYTES)
    assert payload.startswith(receipt.RECEIPT_HEADER)
    directory = Path(json.loads(payload[len(receipt.RECEIPT_HEADER):],
                                object_pairs_hook=receipt.unique_object)['directory'])
    raw = (directory / 'snapshot.bin').read_bytes()
    snapshot = populated_reference_v3.snapshot(raw)
    assert snapshot == receipt.load(wrapper['payload_path'], wrapper['payload_sha256'])['snapshot']
    columns = sorted((x, z) for phase, x, z in snapshot['columns'] if phase == 2)
    assert 0 < len(columns) <= 64
    x, z = columns[0]
    corner, dimensions = [x * 16, 0, z * 16], [16, 256, 16]
    request = dict(format='registered-reference', path=str(tool), seed=int(binding['producer']['seed']),
                   corner=corner, dimensions=dimensions)

    def invoke(**fields):
        return subprocess.run([WORKER.resolve()], input=json.dumps(dict(request, **fields)),
                              capture_output=True, text=True, timeout=90, env={'PATH': ''})

    for limit in (0, 64, 256):
        targets = [(cx, limit, cz) for cx, cz in columns]
        expected = inspect_python(raw, 'reference', targets, corner, dimensions, False, None)
        result = invoke(targets=targets)
        assert result.returncode == 0, 'Registered Rust inspection failed'
        actual = json.loads(result.stdout)
        assert actual == expected, [k for k in expected if actual.get(k) != expected[k]]
    for override in (dict(seed=request['seed'] ^ 1, targets=targets), dict(targets=targets * 2),
                     dict(targets=[(x, 257, z)]), dict(targets=[(x - 1, 1, z)])):
        result = invoke(**override)
        assert result.returncode != 0 and not result.stdout
    compare_static_export(tool, registration, binding, snapshot, x, z, export_worker, prepare_worker)
    print('All final columns matched at three heights. Four invalid requests rejected.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('tool', type=Path)
    parser.add_argument('--export-worker', type=Path, help='Rust test driver for static export')
    parser.add_argument('--prepare-worker', type=Path, help='Rust test driver for static preparation')
    args = parser.parse_args()
    compare(args.tool.resolve(),
            export_worker=args.export_worker.resolve() if args.export_worker else None,
            prepare_worker=args.prepare_worker.resolve() if args.prepare_worker else None)
