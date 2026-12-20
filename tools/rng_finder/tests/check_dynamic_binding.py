"""Compare synthetic dynamic request coverage with Python's binding validator."""

import json
import subprocess
import sys
import unittest
from unittest.mock import patch

from check_rust_snapshot import WORKER
import populated_cleanup

if sys.platform.startswith('linux'):
    import populated_dynamic


SEED = -(1 << 63)
CAPTURED = ((0, 96, -1), (-1, 32, 0))
SUBSET = ((0, 48, -1),)
DIGEST = 'a' * 64
PROFILE = dict(reference='P01-dynamic-final-v1', package_sha256=DIGEST, farm=None,
               context_sha256=DIGEST, entity_policy='synthetic entity policy',
               runtime_profile_sha256=DIGEST, settings={'name': 'synthetic café'},
               observer='synthetic observer', validator=DIGEST, facade=DIGEST,
               decoder=DIGEST, farm_decoder=DIGEST, memory_gate=DIGEST,
               cleanup_ready=False, target_influence_closed=False, rng_sync_proven=False)
FARM = dict(PROFILE, farm={'target_cap': 208, 'snapshot_scope': 'all-loaded-v2',
                           'fluid_closure': 'native-frontier-v1', 'fluid_cell_cap': 100_000})
FRONTIER = [[0, 3, 0], [0, 3, 1], [15, 4, 0]]


def fixture(profile, frontier=()):
    request = populated_cleanup.request(SEED, CAPTURED, profile)
    binding = dict(profile, producer={'seed': SEED}, request_key=populated_cleanup.request_key(request),
                   target_columns=len(request['columns']), columns=request['columns'],
                   loaded_columns=len(request['external_requests']) + len(frontier),
                   frontier_requests=list(frontier),
                   observation='Final arrays, side effects and loaded coverage. Incoming influence unknown.')
    return request, binding


def inspect_python(profile, binding, targets):
    package = {'fixture': True}
    with patch.object(populated_dynamic, 'identity', return_value=profile), \
            patch.object(populated_dynamic, 'load_package', return_value=package), \
            patch.object(populated_dynamic, 'verify') as verify:
        populated_dynamic.validate(binding, targets)
        verify.assert_called_once_with(package)
    return {'receipt_verified': False, 'coverage_valid': True}


def inspect_rust(profile, binding, targets):
    request = dict(format='dynamic-binding', profile=profile, binding=binding, targets=targets)
    return subprocess.run([WORKER], input=json.dumps(request) + '\n', text=True,
                          capture_output=True, timeout=30, check=False)


@unittest.skipUnless(sys.platform.startswith('linux'), 'Dynamic binding inspection requires Linux')
class DynamicBindingTests(unittest.TestCase):
    def compare(self, profile, binding, targets):
        result = inspect_rust(profile, binding, targets)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), inspect_python(profile, binding, targets))

    def reject_rust(self, profile, binding, targets):
        result = inspect_rust(profile, binding, targets)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertEqual(result.stdout, '')

    def test_coverage_accepts_subsets_and_preserves_height_limits(self):
        for profile, frontier in ((PROFILE, ()), (FARM, FRONTIER)):
            _, binding = fixture(profile, frontier)
            for targets in (SUBSET, CAPTURED, ((-1, 0, 0),)):
                with self.subTest(farm=bool(profile['farm']), targets=targets):
                    self.compare(profile, binding, targets)

    def test_shared_rejections(self):
        _, binding = fixture(PROFILE)
        for case, value, targets, error in (
            ('stale request key', dict(binding, request_key='0' * 64), SUBSET, 'Stale population request'),
            ('changed seed', dict(binding, producer={'seed': SEED + 1}), SUBSET, 'Stale population request'),
            ('over-height', binding, ((0, 97, -1),), 'exceeds validated request coverage'),
            ('unknown column', binding, ((0, 1, 0),), 'exceeds validated request coverage'),
        ):
            with self.subTest(case=case):
                with self.assertRaisesRegex(populated_cleanup.Unavailable, error):
                    inspect_python(PROFILE, value, targets)
                self.reject_rust(PROFILE, value, targets)

    def test_rejects_changed_profile_fields_and_fabricated_loaded_counts(self):
        request, binding = fixture(PROFILE)
        for case, changes in (
            ('context digest', {'context_sha256': 'b' * 64}),
            ('settings', {'settings': {'name': 'changed'}}),
            ('below required loaded count', {'loaded_columns': len(request['external_requests']) - 1}),
            ('above loaded cap', {'loaded_columns': 513}),
        ):
            with self.subTest(case=case):
                self.reject_rust(PROFILE, dict(binding, **changes), SUBSET)

    def test_rejects_invalid_or_uncovered_frontier(self):
        request, binding = fixture(FARM, FRONTIER)
        x, z = request['external_requests'][0]
        for case, changes in (
            ('out of order', {'frontier_requests': list(reversed(FRONTIER))}),
            ('same chunk at different steps', {'frontier_requests': [[0, 3, 0], [1, 3, 0]]}),
            ('inside external requests', {'frontier_requests': [[0, x, z]]}),
            ('out of bounds step', {'frontier_requests': [[16, 3, 0]]}),
            ('underreported loaded count', {'loaded_columns': binding['loaded_columns'] - 1}),
        ):
            with self.subTest(case=case):
                self.reject_rust(FARM, dict(binding, **changes), SUBSET)

        unsupported = dict(FARM, farm={'target_cap': 208, 'snapshot_scope': 'all-loaded-v2'})
        _, binding = fixture(unsupported, FRONTIER)
        self.reject_rust(unsupported, binding, SUBSET)


if __name__ == '__main__':
    unittest.main()
