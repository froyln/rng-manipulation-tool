"""Compare a synthetic typed trace against Python, using a test-only table."""
from collections import Counter
from hashlib import sha256
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
from unittest.mock import patch

from check_rust_population import evidence
from check_rust_snapshot import TOOL, encode_snapshot
import populated_reference_typed as typed
import populated_validated_receipt as receipt
import typed_storage as storage


def sized(raw):
    return struct.pack('>i', len(raw)) + raw


def sealed(raw):
    return struct.pack('>i', len(raw)) + sha256(raw).digest() + raw


def compact(directory):
    kinds = ['checkpoint', 'populate', 'world-context', 'write']
    strings = struct.pack('>i', len(kinds)) + b''.join(map(storage.text, kinds))
    palette = encode_snapshot([])[:-1]
    table = struct.pack('>I', 0x50304403) + sealed(strings) + sealed(bytes(4)) + sealed(palette)
    raw = bytearray(struct.pack('>I', 0x50305403) + sealed(table))
    tables = storage.Tables(table)
    ordered = sha256()
    counts = Counter()
    def integer(n):
        return struct.pack('>Bq', 2, n)

    def context(seed):
        return (integer(seed), bytes([1, 0]), integer(0))

    events = [
        (5, 0, 0, 'world-context', context(123)),
        (1, 1, 0, 'populate', (integer(0), integer(0))),
        (1, 2, 1, 'write', (struct.pack('>Biii', 3, -1, 1, 2), struct.pack('>BH', 4, 4))),
        (2, 2, 1, 'write', (struct.pack('>BH', 4, 0),)),
        (2, 1, 0, 'populate', ()),
        (7, 0, 0, 'world-context', context(456)),
    ]
    for seq, (event, token, parent, kind, values) in enumerate(events, 1):
        counts[f'{event}:{kind}'] += 1
        packed = struct.pack('>BB4qHB', 0, event, seq, token, parent, parent,
                             kinds.index(kind), len(values)) + b''.join(values)
        record = sized(storage.unpack(packed, tables, None)[0])
        ordered.update(record)
        raw += b'\x01' + sized(packed) + sha256(record).digest()
    footer = struct.pack('>q', len(events)) + ordered.digest() + sha256().digest()
    footer += struct.pack('>i', len(counts))
    for name, count in counts.items():
        footer += storage.text(name) + struct.pack('>q', count)
    raw += b'\x7f' + sized(footer + bytes(4))
    (directory / 'trace.bin').write_bytes(raw)
    return sha256(table).hexdigest()


def main():
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        capture = root / 'capture'
        evidence(capture)
        digest = compact(capture)
        chunks = storage.canonical_chunks
        with patch.object(storage, 'canonical_chunks', lambda *args, **kwargs:
                          chunks(*args, expected=digest, **kwargs)):
            baseline = root / 'baseline.receipt'
            expected = receipt.create(capture, baseline)
            answer = typed.compare(capture, capture)
        (root / 'manifest.json').write_text(json.dumps(
            dict(digest=expected, table_digest=digest, comparison=answer)))
        subprocess.run(['cargo', 'test', '--locked', '--manifest-path', 'batch/Cargo.toml',
                        '--lib', 'compact::tests::python_compact_fixture', '--', '--ignored', '--exact'],
                       env=dict(os.environ, RNG_COMPACT_FIXTURE=str(root)), cwd=TOOL, check=True)


if __name__ == '__main__':
    main()
