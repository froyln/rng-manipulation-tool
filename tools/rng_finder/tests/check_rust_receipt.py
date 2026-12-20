"""Compare raw and producer-wrapped synthetic receipts against Python."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from check_rust_population import evidence, populated_reference_v3, WORKER
from check_rust_snapshot import inspect_python
import populated_validated_receipt as receipt


def compact_json(value):
    return json.dumps(value, separators=(',', ':'), sort_keys=True).encode()


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def producer_identity(role='mapped-B'):
    producer = dict(schema='p01-producing-runtime-v1', runtime_id='fixture-runtime',
                    runtime_profile_sha256='a' * 64, role=role, scene='disposable café', seed='-12345',
                    settings={'dimension': 0, 'features': ['fixture']}, order='ascending X then Z',
                    context_sha256='b' * 64, validator_identity=receipt.implementation())
    if role == 'mapped-B':
        producer['observer_revision'] = 'fixture-observer'
    return producer


class ReceiptTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.directory = self.root / 'capture'
        evidence(self.directory)
        self.path = self.root / 'test.receipt'
        snapshot = populated_reference_v3.snapshot((self.directory / 'snapshot.bin').read_bytes())
        effects = populated_reference_v3.side_effects((self.directory / 'side-effects.bin').read_bytes())
        self.result = dict(snapshot=snapshot, trace={}, side_effects=effects, input_sha256={})
        self.payload = dict(schema='p01-validated-receipt-v2', directory=str(self.directory),
                            inputs=receipt.inputs(self.directory), implementation=receipt.implementation(),
                            result=receipt.encode(self.result))
        self.write()

    def write(self):
        raw = receipt.RECEIPT_HEADER + compact_json(self.payload)
        self.path.write_bytes(raw)
        self.digest = sha256(raw)

    def inspect(self, direct=False, **overrides):
        request = dict(format='receipt', path=str(self.path), sha256=self.digest,
                       targets=[[-1, 2, 0]], corner=[0, 0, 0], dimensions=[1, 1, 1])
        if direct:
            request.update(format='reference', path=str(self.directory / 'snapshot.bin'))
        request.update(overrides)
        return subprocess.run([WORKER], input=json.dumps(request), capture_output=True,
                              text=True, timeout=30, check=False)

    def test_snapshot_matches_direct_decode(self):
        self.assertEqual(receipt.load(self.path, self.digest), self.result)
        capture = self.inspect()
        self.assertEqual(capture.returncode, 0, capture.stderr)
        data = json.loads(capture.stdout)
        self.assertFalse(data['receipt_verified'])
        self.assertEqual(data['changed_cells'], 1)
        self.assertEqual(data, json.loads(self.inspect(direct=True).stdout))

    def reject(self):
        with self.assertRaises(ValueError):
            receipt.load(self.path, self.digest)
        capture = self.inspect()
        self.assertNotEqual(capture.returncode, 0)
        self.assertEqual(capture.stdout, '')

    def test_wrong_digest(self):
        self.digest = '0' * 64
        self.reject()

    def test_changed_implementation(self):
        self.payload['implementation']['typed_storage.py'] = '0' * 64
        self.write()
        self.reject()

    def test_changed_inputs(self):
        (self.directory / 'trace.bin').write_bytes(b'changed')
        self.reject()

    def test_incomplete_result(self):
        del self.result['trace']
        self.payload['result'] = receipt.encode(self.result)
        self.write()
        self.reject()

    def wrap(self, producer):
        return dict(schema='p01-runtime-receipt-wrapper-v1', producer=producer,
                    payload_path=str(self.path.resolve()), payload_sha256=self.digest,
                    cache=dict(active=False, status='disabled-until-scientific-and-product-clearance',
                               sha256=sha256(compact_json(producer))))

    def inspect_wrapped(self, wrapper, producer, *, digest=None, raw=None):
        path = self.root / 'wrapper.json'
        raw = compact_json(wrapper) if raw is None else raw
        path.write_bytes(raw)
        return self.inspect(format='wrapped-receipt', path=str(path),
                            sha256=sha256(raw) if digest is None else digest, producer=producer)

    def reject_wrapper(self, wrapper, producer, **overrides):
        capture = self.inspect_wrapped(wrapper, producer, **overrides)
        self.assertNotEqual(capture.returncode, 0)
        self.assertEqual(capture.stdout, '')

    def test_wrapped_receipt_matches_python_payload_and_direct_decode(self):
        self.assertEqual(receipt.load(self.path, self.digest), self.result)
        direct = self.inspect(direct=True)
        self.assertEqual(direct.returncode, 0, direct.stderr)
        expected = json.loads(direct.stdout)
        raw_snapshot = (self.directory / 'snapshot.bin').read_bytes()
        self.assertEqual(expected, inspect_python(raw_snapshot, 'reference', [[-1, 2, 0]],
                                                  [0, 0, 0], [1, 1, 1], False, None))
        for role in ('original-A2', 'mapped-B'):
            with self.subTest(role=role):
                producer = producer_identity(role)
                result = self.inspect_wrapped(self.wrap(producer), producer)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(json.loads(result.stdout), expected)

    def test_wrapped_receipt_rejects_untrusted_wrapper_bytes_and_duplicate_keys(self):
        producer = producer_identity()
        wrapper = self.wrap(producer)
        raw = compact_json(wrapper)
        self.reject_wrapper(wrapper, producer, digest=sha256(raw), raw=raw + b'\n')
        duplicate = b'{"schema":"p01-runtime-receipt-wrapper-v1",' + raw[1:]
        self.reject_wrapper(wrapper, producer, raw=duplicate)
        self.reject_wrapper(dict(wrapper, extra='unrecognized'), producer)

    def test_wrapped_receipt_rejects_invalid_or_different_producer(self):
        producer = producer_identity()
        other = dict(producer, settings={'dimension': 1})
        self.reject_wrapper(self.wrap(other), producer)
        bad_producers = (
            dict(producer, runtime_id=''),
            dict(producer, runtime_profile_sha256='z' * 64),
            dict(producer, role='unknown'),
            dict(producer, role='original-A2'),  # An observer belongs to mapped-B only.
            {key: value for key, value in producer.items() if key != 'observer_revision'},
            dict(producer, extra='unrecognized'),
        )
        for invalid in bad_producers:
            with self.subTest(producer=invalid):
                self.reject_wrapper(self.wrap(invalid), invalid)

    def test_wrapped_receipt_rejects_cache_drift(self):
        producer = producer_identity()
        wrapper = self.wrap(producer)
        for field, value in [('active', True), ('status', 'enabled'), ('sha256', '0' * 64)]:
            with self.subTest(field=field):
                invalid = deepcopy(wrapper)
                invalid['cache'][field] = value
                self.reject_wrapper(invalid, producer)

    def test_wrapped_receipt_rejects_invalid_payload_binding_and_input_drift(self):
        producer = producer_identity()
        wrapper = self.wrap(producer)
        self.reject_wrapper(dict(wrapper, payload_path=self.path.name), producer)
        self.reject_wrapper(dict(wrapper, payload_sha256='0' * 64), producer)

        original = self.path.read_bytes()
        self.path.write_bytes(original + b'\n')
        self.reject_wrapper(wrapper, producer)

        self.path.write_bytes(original)
        (self.directory / 'trace.bin').write_bytes(b'changed')
        with self.assertRaises(ValueError):
            receipt.load(self.path, self.digest)
        self.reject_wrapper(wrapper, producer)


if __name__ == '__main__':
    unittest.main()
