"""Compare offline native output inspection against populated_dynamic.execute."""

import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import time
import unittest
from unittest.mock import patch

from check_rust_population import side_effects, text
from check_rust_snapshot import V1, V2, WORKER, encode_column, encode_snapshot
import native_memory
import populated_cleanup
import populated_dynamic

SEED = -(1 << 63)
TARGETS = ((0, 1, -1), (-1, 2, 0))
FRONTIER = ((3, 0), (3, 1))
PROFILE = {'reference': 'P01-dynamic-final-v1', 'settings': {'name': 'synthetic café'}}
FARM_V1 = dict(PROFILE, farm={'target_cap': 208})
FARM_V2 = dict(PROFILE, farm={'target_cap': 208, 'snapshot_scope': 'all-loaded-v2',
                             'fluid_closure': 'native-frontier-v1'})


def loaded_effects(loaded):
    raw = side_effects(raining=True)
    chunks = struct.pack('>i', len(loaded)) + b''.join(
        text(f'{x},{z}') + struct.pack('>i', 0) for x, z in loaded
    )
    # Replace the empty chunk list and retain the trailing empty ticks and structures.
    return raw[:-12] + chunks + raw[-8:]


class DynamicTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.output = self.root / 'request' / 'native'
        self.output.mkdir(parents=True)
        self.guard = self.root / 'fixture_guard.py'
        self.guard.write_text(
            'def tree_rss(pid, known):\n'
            '    return 0\n'
            'def bounded(command, ledger, output, preflight, **limits):\n'
            '    preflight()\n'
            '    assert (output / "snapshot.bin").is_file()\n'
        )

    def fixture(self, profile, *, loaded=None, missing_snapshot=None):
        request = populated_cleanup.request(SEED, TARGETS, profile)
        targets = {(x, z) for x, _, z in request['columns']}
        external = request['external_requests']
        scope = profile.get('farm', {}).get('snapshot_scope')
        if scope == 'all-loaded-v2':
            final = set(external) | set(FRONTIER)
            version = V2
        elif 'farm' in profile:
            final = targets.copy()
            version = V1
        else:
            x0, z0, x1, z1 = request['snapshot_rectangle']
            final = {(x, z) for x in range(x0, x1 + 1) for z in range(z0, z1 + 1)}
            version = V1
        if loaded is None:
            loaded = sorted(final if version == V2 else external)
        if missing_snapshot is not None:
            final.remove(missing_snapshot)
        populated = sorted(final)
        initial = [] if 'farm' in profile else [encode_column(1, x, z) for x, z in populated]
        final_columns = [encode_column(2, x, z, (((1, 0, 1), 4),) if (x, z) in targets else (),
                                       populated=(x, z) in targets or 'farm' not in profile)
                         for x, z in populated]
        (self.output / 'snapshot.bin').write_bytes(encode_snapshot(initial + final_columns,
                                                                  version=version))
        (self.output / 'side-effects.bin').write_bytes(loaded_effects(loaded))
        (self.output / 'coverage.txt').write_text(f'0\n{len(loaded)}\n{len(targets)}\n{len(loaded)}\n')
        (self.output / 'fluid-frontier.txt').write_text('0,3,0\n1,3,1\n')
        return request

    def inspect_python(self, request, profile):
        package = {'native_package': {'resource': {'trace_bytes': 1024, 'rss': 1024,
                                                   'stdout_bytes': 1024},
                                      'process_guard_sha256': 'fixture'}}

        def mock_memory(_):
            return {'admitted': True, 'sample_boot_seconds': time.clock_gettime(time.CLOCK_BOOTTIME)}

        # Replace launch and its host/identity dependencies, then run the actual output checks.
        with tempfile.TemporaryDirectory(dir=self.root) as directory:
            attempt = Path(directory)
            shutil.copytree(self.output, attempt / 'request' / 'native')
            ledger = attempt / 'guard.jsonl'
            with patch.multiple(populated_dynamic, load_package=lambda: package, identity=lambda: profile,
                                verify=lambda _: None, checked=lambda *_: self.guard), \
                    patch.object(populated_cleanup, 'native_command', return_value=[]), \
                    patch.object(native_memory, 'probe', side_effect=mock_memory):
                result, _ = populated_dynamic.execute(request, profile, lambda: False,
                                                      populated_dynamic.Deadline(), attempt, ledger)
        snapshot = result.pop('snapshot')
        self.assertEqual(result.pop('ledger'), str(ledger))
        return json.loads(json.dumps(dict(receipt_verified=False,
                                         request_key=populated_cleanup.request_key(request),
                                         changed_cells=snapshot.get('changed_cells'),
                                         scope=snapshot.get('scope'), facts=result)))

    def inspect_rust(self, profile):
        request = dict(format='dynamic', path=str(self.output), seed=SEED, targets=TARGETS,
                       profile=profile)
        return subprocess.run([WORKER], input=json.dumps(request) + '\n', text=True,
                              capture_output=True, timeout=30, check=False)

    def compare(self, request, profile):
        expected = self.inspect_python(request, profile)
        rust = self.inspect_rust(profile)
        self.assertEqual(rust.returncode, 0, rust.stderr)
        self.assertEqual(json.loads(rust.stdout), expected)
        return expected

    def reject(self, request, profile, expected):
        with self.assertRaisesRegex(ValueError, expected):
            self.inspect_python(request, profile)
        rust = self.inspect_rust(profile)
        self.assertNotEqual(rust.returncode, 0, rust.stdout)
        self.assertEqual(rust.stdout, '')
        self.assertRegex(rust.stderr, expected)

    def test_reference_rectangle_and_canonical_entity_facts(self):
        result = self.compare(self.fixture(PROFILE), PROFILE)
        self.assertEqual(result['changed_cells'], len(TARGETS))
        self.assertEqual(result['facts']['coverage'], {})
        self.assertEqual(result['facts']['uuid_exclusions'], [
            [0, 'UUIDMost', [4, '000000000000000a']],
            [0, 'Attributes/0/Modifiers/0/UUIDLeast', [4, '0000000000000014']],
        ])

    def test_farm_v1(self):
        request = self.fixture(FARM_V1)
        result = self.compare(request, FARM_V1)
        self.assertEqual(result['scope'], 'targets-v1')
        self.assertEqual(result['facts']['frontier_requests'], [])
        self.assertEqual(result['facts']['coverage']['loaded'], len(request['external_requests']))

    def test_farm_v2(self):
        result = self.compare(self.fixture(FARM_V2), FARM_V2)
        self.assertEqual(result['scope'], 'all-loaded-v2')
        self.assertEqual(result['facts']['frontier_requests'], [[0, 3, 0], [1, 3, 1]])

    def test_rejects_uncovered_reference_rectangle(self):
        request = self.fixture(PROFILE, missing_snapshot=(-1, -1))
        self.reject(request, PROFILE, 'Native final snapshot does not cover the full requested rectangle')

    def test_rejects_farm_when_its_declared_scope_differs(self):
        self.fixture(FARM_V1)
        request = populated_cleanup.request(SEED, TARGETS, FARM_V2)
        self.reject(request, FARM_V2, 'Native context snapshot protocol mismatch')

    def test_rejects_missing_and_duplicate_loaded_chunks(self):
        request = self.fixture(FARM_V1)
        required = request['external_requests']
        for loaded in (required[1:], required + required[:1]):
            with self.subTest(loaded=len(loaded)):
                (self.output / 'side-effects.bin').write_bytes(loaded_effects(loaded))
                self.reject(request, FARM_V1, 'Native loaded coverage mismatch')

    def test_rejects_partial_context_registry_and_frontier_order(self):
        profile = FARM_V2
        request = self.fixture(profile, missing_snapshot=FRONTIER[0],
                               loaded=populated_cleanup.request(SEED, TARGETS, profile)['external_requests'] + list(FRONTIER))
        self.reject(request, profile, 'Native context arrays do not match the entire provider registry')
        request = self.fixture(profile)
        (self.output / 'fluid-frontier.txt').write_text('1,3,1\n0,3,0\n')
        self.reject(request, profile, 'Fluid-frontier receipt membership or order mismatch')

    def test_rejects_unbounded_and_inconsistent_coverage(self):
        request = self.fixture(FARM_V1)
        path = self.output / 'coverage.txt'
        path.write_bytes(b'9' * 129)
        self.reject(request, FARM_V1, 'Population output coverage.txt exceeds 128 bytes')
        path.write_text('0\n513\n2\n1\n')
        self.reject(request, FARM_V1, 'Native farm generated, populated or loaded coverage mismatch')


if __name__ == '__main__':
    unittest.main()
