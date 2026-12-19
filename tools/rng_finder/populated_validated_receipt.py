"""Reuse one fully validated reference, with exact arrays and immutable file identities."""
from array import array
import base64
import hashlib
import json
import sys
from pathlib import Path

import populated_reference_typed as validator

RECEIPT_HEADER = b'P01-VALIDATED-RECEIPT-V2\n'
MAX_RECEIPT_BYTES = 96 * 1024**2
MAX_JSON_VALUES = 2_000_000


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('Duplicate receipt JSON key')
        result[key] = value
    return result


def bounded_json_shape(raw):
    # Bound allocation before JSON parsing. Arrays use base64, not millions of
    # individual Python numeric objects. Syntax itself remains JSON's job.
    depth = values = 0
    quoted = escaped = False
    for byte in raw:
        if quoted:
            if escaped:
                escaped = False
            elif byte == 92:
                escaped = True
            elif byte == 34:
                quoted = False
        elif byte == 34:
            quoted = True
            values += 1
        elif byte in (91, 123):
            depth += 1
            values += 1
        elif byte in (93, 125):
            depth -= 1
        elif byte in (44, 58):
            values += 1
        if depth < 0 or depth > 64 or values > MAX_JSON_VALUES:
            raise ValueError('Validated receipt JSON memory/count bound')
    if depth or quoted:
        raise ValueError('Incomplete validated receipt JSON')


NAMES = ('snapshot.bin', 'trace.bin', 'side-effects.bin')


def identity(path):
    s = Path(path).stat()
    return [s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns, s.st_mode]


def inputs(directory):
    return {name: identity(Path(directory) / name) for name in NAMES}


def implementation():
    root = Path(__file__).parent
    return {name: hashlib.sha256((root / name).read_bytes()).hexdigest() for name in
            ('populated_validated_receipt.py', 'populated_reference_typed.py', 'typed_storage.py', 'populated_reference_v3.py')}


def encode(value):
    if isinstance(value, array):
        return ['array', value.typecode, sys.byteorder, base64.b64encode(value.tobytes()).decode('ascii')]
    if isinstance(value, bytes):
        return ['bytes', base64.b64encode(value).decode('ascii')]
    if isinstance(value, dict):
        return ['dict', [[encode(k), encode(v)] for k, v in value.items()]]
    if isinstance(value, tuple):
        return ['tuple', [encode(v) for v in value]]
    if isinstance(value, list):
        return ['list', [encode(v) for v in value]]
    return ['scalar', value]


def decode(value):
    kind = value[0]
    if kind == 'array':
        a = array(value[1])
        a.frombytes(base64.b64decode(value[3], validate=True))
        if value[2] != sys.byteorder:
            a.byteswap()
        return a
    if kind == 'bytes':
        return base64.b64decode(value[1], validate=True)
    if kind == 'dict':
        return {decode(k): decode(v) for k, v in value[1]}
    if kind in ('tuple', 'list'):
        items = [decode(v) for v in value[1]]
        return tuple(items) if kind == 'tuple' else items
    if kind == 'scalar':
        return value[1]
    raise ValueError('Unknown validated receipt value')


def create(directory, receipt):
    """One trace decode; snapshot/side effects read once, before/after identity checked."""
    before = inputs(directory)
    result = validator.validate(directory)
    if before != inputs(directory):
        raise ValueError('Reference changed during validation')
    payload = dict(schema='p01-validated-receipt-v2', directory=str(Path(directory).resolve()),
                   inputs=before, implementation=implementation(), result=encode(result))
    raw = RECEIPT_HEADER + json.dumps(payload, separators=(',', ':'), sort_keys=True).encode()
    if len(raw) > MAX_RECEIPT_BYTES:
        raise ValueError('Validated receipt byte cap')
    path = Path(receipt)
    with path.open('xb') as stream:
        stream.write(raw)
    path.chmod(0o444)
    return hashlib.sha256(raw).hexdigest()


def load(receipt, expected_sha256):
    path = Path(receipt)
    if path.is_symlink() or path.stat().st_size > MAX_RECEIPT_BYTES:
        raise ValueError('Validated receipt size/path cap')
    with path.open('rb') as stream:
        raw = stream.read(MAX_RECEIPT_BYTES + 1)
    if len(raw) > MAX_RECEIPT_BYTES:
        raise ValueError('Validated receipt byte cap')
    if hashlib.sha256(raw).hexdigest() != expected_sha256:
        raise ValueError('Validated receipt byte change')
    if not raw.startswith(RECEIPT_HEADER):
        raise ValueError('Validated receipt preparse schema')
    body = raw[len(RECEIPT_HEADER):]
    bounded_json_shape(body)
    payload = json.loads(body, object_pairs_hook=unique_object)
    if set(payload) != {'schema', 'directory', 'inputs', 'implementation', 'result'} or payload['schema'] != 'p01-validated-receipt-v2' or payload['implementation'] != implementation():
        raise ValueError('Validated receipt implementation changed')
    if payload['inputs'] != inputs(payload['directory']):
        raise ValueError('Validated reference byte identity changed; revalidation required')
    result = decode(payload['result'])
    if set(result) != {'snapshot', 'trace', 'side_effects', 'input_sha256'}:
        raise ValueError('Validated receipt required result fields')
    return result


def compare(receipt, expected_sha256, candidate):
    baseline = load(receipt, expected_sha256)
    before = inputs(candidate)
    result = validator.validate(candidate)
    if before != inputs(candidate):
        raise ValueError('Candidate changed during validation')
    answer = validator.compare_validated(baseline, result)
    # Recheck baseline identity after candidate work, including cache/export reuse.
    load(receipt, expected_sha256)
    return answer
