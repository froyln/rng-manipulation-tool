"""P01 storage V3 reader: stream the exact prior canonical bytes, never filter facts."""
import hashlib
import struct

EXPECTED_TABLES_SHA256 = '7c47dd83555ebc80480d64603d402bb4f219a454680d22e7d9e19df8519e652d'
MAX_TEXT = 1048576
MAX_TABLE = 16 * 1048576
MAX_EVENT = 17 * 1048576 + 4096


def take(source, size, maximum):
    if not 0 <= size <= maximum:
        raise ValueError('Storage length bound')
    raw = source.read(size)
    if len(raw) != size:
        raise ValueError('Truncated storage record')
    return raw


class Reader:
    def __init__(self, raw):
        import io
        self.stream = io.BytesIO(raw)

    def read(self, fmt):
        return struct.unpack('>' + fmt, take(self.stream, struct.calcsize('>' + fmt), MAX_EVENT))

    def text(self):
        return take(self.stream, self.read('i')[0], MAX_TEXT).decode('utf-8')

    def end(self):
        if self.stream.read(1):
            raise ValueError('Trailing storage record bytes')


def text(value):
    raw = value.encode('utf-8')
    if len(raw) > MAX_TEXT:
        raise ValueError('Storage text bound')
    return struct.pack('>i', len(raw)) + raw


def integers(value, commas):
    parts = value.split(',')
    return len(parts) == commas + 1 and all(p.lstrip('-').isascii() and p.lstrip('-').isdigit() and not p.startswith('--') for p in parts)


def tag(value):
    return (0 if value == 'null' else 1 if value in ('true', 'false') else 2 if integers(value, 0) else
            3 if integers(value, 2) else 4 if value.startswith('minecraft:') else 5)


class Tables:
    def __init__(self, raw):
        r = Reader(raw)
        if r.read('I')[0] != 0x50304403:
            raise ValueError('Storage table schema')
        parts = []
        for _ in range(3):
            size = r.read('i')[0]
            expected = take(r.stream, 32, 32)
            data = take(r.stream, size, MAX_TABLE)
            if hashlib.sha256(data).digest() != expected:
                raise ValueError('Storage table digest')
            parts.append(data)
        r.end()
        self.kinds, self.roles = [self.strings(data) for data in parts[:2]]
        self.palette_raw = parts[2]
        p = Reader(parts[2])
        if p.read('I')[0] != 0x50305301:
            raise ValueError('Native palette schema')
        count = p.read('i')[0]
        if not 0 <= count <= 65535:
            raise ValueError('Palette count')
        self.palette = []
        for _ in range(count):
            # Frozen vanilla1.12.2 registry/property names are ASCII in native writeUTF.
            name = take(p.stream, p.read('H')[0], 65535).decode('ascii')
            block, tick = p.read('iB')
            if not 0 <= block <= 4095 or tick > 1:
                raise ValueError('Native palette value')
            self.palette.append(name)
        p.end()
        if self.palette != sorted(set(self.palette)) or 'checkpoint' not in self.kinds:
            raise ValueError('Palette/table order')

    @staticmethod
    def strings(raw):
        r = Reader(raw)
        count = r.read('i')[0]
        if not 0 <= count <= 65535:
            raise ValueError('Identity count')
        values = [r.text() for _ in range(count)]
        r.end()
        if values != sorted(set(values)):
            raise ValueError('Identity order/duplicate')
        return values

    @staticmethod
    def lookup(values, index):
        if not 0 <= index < len(values):
            raise ValueError('Unknown storage ID')
        return values[index]


def header(source, expected=EXPECTED_TABLES_SHA256):
    magic, size = struct.unpack('>Ii', take(source, 8, 8))
    if magic != 0x50305403:
        raise ValueError('Typed trace schema')
    digest = take(source, 32, 32)
    raw = take(source, size, MAX_TABLE)
    if hashlib.sha256(raw).digest() != digest or digest.hex() != expected:
        raise ValueError('Frozen embedded table binding')
    return Tables(raw)


def value(r, tables):
    mode = r.read('B')[0]
    if mode == 0:
        original, result = 0, 'null'
    elif mode == 1:
        b = r.read('B')[0]
        if b > 1:
            raise ValueError('Typed boolean')
        original, result = 1, 'true' if b else 'false'
    elif mode == 2:
        original, result = 2, str(r.read('q')[0])
    elif mode == 3:
        original, result = 3, ','.join(map(str, r.read('3i')))
    elif mode == 4:
        original, result = 4, Tables.lookup(tables.palette, r.read('H')[0])
    elif mode == 6:
        original, result = 5, Tables.lookup(tables.roles, r.read('H')[0])
    elif mode in (5, 7, 8):
        original, result = {5: 5, 7: 2, 8: 3}[mode], r.text()
    else:
        raise ValueError('Unknown storage value mode')
    if original != tag(result):
        raise ValueError('Canonical value tag mismatch')
    return bytes([original]) + text(result)


def unpack(raw, tables, previous):
    r = Reader(raw)
    variant = r.read('B')[0]
    if variant == 1:
        if previous is None:
            raise ValueError('Checkpoint without predecessor')
        sequence, seed, b, bits = r.read('qqBq')
        if b > 1:
            raise ValueError('Checkpoint boolean')
        event, token, parent, semantic, name = 6, *previous, 'checkpoint'
        values = [bytes([2]) + text(str(seed)), bytes([1]) + text('true' if b else 'false'), bytes([2]) + text(str(bits))]
    elif variant == 0:
        event, sequence, token, parent, semantic, kind_id, count = r.read('B4qHB')
        if count > 16:
            raise ValueError('Argument count')
        name = Tables.lookup(tables.kinds, kind_id)
        values = [value(r, tables) for _ in range(count)]
    else:
        raise ValueError('Unknown typed record variant')
    r.end()
    if event not in (1, 2, 3, 5, 6, 7, 8):
        raise ValueError('Unknown canonical event')
    canonical = struct.pack('>B4q', event, sequence, token, parent, semantic) + text(name) + struct.pack('>i', len(values)) + b''.join(values)
    return canonical, (token, parent, semantic)


class HashingInput:
    def __init__(self, source, evidence):
        self.source, self.evidence = source, evidence
        self.digest = hashlib.sha256()
        self.size = 0

    def read(self, size):
        raw = self.source.read(size)
        self.digest.update(raw)
        self.size += len(raw)
        self.evidence.update(physical_sha256=self.digest.hexdigest(), physical_bytes=self.size)
        return raw


def canonical_chunks(path, *, allow_partial=False, expected=EXPECTED_TABLES_SHA256, evidence=None):
    with open(path, 'rb') as raw_source:
        evidence = {} if evidence is None else evidence
        source = HashingInput(raw_source, evidence)
        tables = header(source, expected)
        evidence['palette_raw'] = tables.palette_raw
        previous = None
        yield struct.pack('>I', 0x50304302)
        while True:
            marker = source.read(1)
            if not marker:
                if allow_partial:
                    return
                raise ValueError('Missing typed trace footer')
            size = struct.unpack('>i', take(source, 4, 4))[0]
            if marker == b'\x01':
                packed = take(source, size, MAX_EVENT)
                partition = take(source, 32, 32)
                canonical, previous = unpack(packed, tables, previous)
                yield b'\x01' + struct.pack('>i', len(canonical)) + canonical + partition
            elif marker in (b'\x7f', b'\x7e'):
                if marker == b'\x7e' and not allow_partial:
                    raise ValueError('Unsealed canonical fragment')
                if not 0 <= size <= (512 * 1048576 if marker == b'\x7f' else MAX_EVENT + 37):
                    raise ValueError('Terminal length bound')
                if marker == b'\x7f':
                    yield marker + struct.pack('>i', size)
                while size:
                    block = take(source, min(size, 65536), 65536)
                    yield block
                    size -= len(block)
                if source.read(1):
                    raise ValueError('Trailing typed trace bytes')
                return
            else:
                raise ValueError('Unknown typed trace marker')


class CanonicalStream:
    def __init__(self, path, *, allow_partial=False):
        self.evidence = {}
        self.chunks = iter(canonical_chunks(path, allow_partial=allow_partial, evidence=self.evidence))
        self.buffer = b''
        self.position = 0
        self.digest = hashlib.sha256()

    def tell(self):
        return self.position

    def read(self, size):
        if size < 0:
            raise ValueError('Unbounded canonical read forbidden')
        out = bytearray()
        while len(out) < size:
            if not self.buffer:
                self.buffer = next(self.chunks, b'')
                if not self.buffer:
                    break
            n = min(size - len(out), len(self.buffer))
            out.extend(self.buffer[:n])
            self.buffer = self.buffer[n:]
        raw = bytes(out)
        self.digest.update(raw)
        self.position += len(raw)
        return raw
