//! Stream the canonical bytes of a bounded P01 V3 storage file.

use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    fs::File,
    io::{self, BufReader, Cursor, Read},
    path::Path,
};

pub const EXPECTED_TABLES_SHA256: &str =
    "7c47dd83555ebc80480d64603d402bb4f219a454680d22e7d9e19df8519e652d";
const MAX_TEXT: usize = 1024 * 1024;
const MAX_TABLE: usize = 16 * MAX_TEXT;
const MAX_EVENT: usize = 17 * MAX_TEXT + 4096;
const STORAGE_MAGIC: i32 = 0x50305403;
const TABLE_MAGIC: i32 = 0x50304403;
const PALETTE_MAGIC: i32 = 0x50305301;
const CANONICAL_MAGIC: i32 = 0x50304302;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn bounded(size: i32, max: usize, message: &str) -> io::Result<usize> {
    usize::try_from(size)
        .ok()
        .filter(|&size| size <= max)
        .ok_or_else(|| invalid(message))
}

fn read_bytes(source: &mut impl Read, bytes: &mut [u8]) -> io::Result<()> {
    source.read_exact(bytes).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            invalid("Truncated storage record")
        } else {
            error
        }
    })
}

fn read_array<const N: usize>(source: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    read_bytes(source, &mut bytes)?;
    Ok(bytes)
}

fn read_int(source: &mut impl Read) -> io::Result<i32> {
    Ok(i32::from_be_bytes(read_array(source)?))
}

fn read_vec(source: &mut impl Read, size: i32, max: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; bounded(size, max, "Storage length bound")?];
    read_bytes(source, &mut bytes)?;
    Ok(bytes)
}

struct Record<'a>(&'a [u8]);

impl<'a> Record<'a> {
    fn take(&mut self, size: usize) -> io::Result<&'a [u8]> {
        let (bytes, remainder) = self
            .0
            .split_at_checked(size)
            .ok_or_else(|| invalid("Truncated storage record"))?;
        self.0 = remainder;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("read fixed byte count"))
    }

    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn unsigned_short(&mut self) -> io::Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn int(&mut self) -> io::Result<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    fn long(&mut self) -> io::Result<i64> {
        Ok(i64::from_be_bytes(self.array()?))
    }

    fn text(&mut self) -> io::Result<&'a str> {
        let size = bounded(self.int()?, MAX_TEXT, "Storage length bound")?;
        std::str::from_utf8(self.take(size)?).map_err(|_| invalid("Invalid storage UTF-8"))
    }

    fn end(&self) -> io::Result<()> {
        if !self.0.is_empty() {
            return Err(invalid("Trailing storage record bytes"));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Tables {
    pub kinds: Vec<String>,
    pub roles: Vec<String>,
    pub palette: Vec<String>,
    pub palette_raw: Vec<u8>,
}

fn sorted_distinct(values: &[String]) -> bool {
    values.windows(2).all(|pair| pair[0] < pair[1])
}

fn strings(raw: &[u8]) -> io::Result<Vec<String>> {
    let mut record = Record(raw);
    let count = bounded(record.int()?, 65535, "Identity count")?;
    let values = (0..count)
        .map(|_| record.text().map(str::to_owned))
        .collect::<io::Result<Vec<_>>>()?;
    record.end()?;
    if !sorted_distinct(&values) {
        return Err(invalid("Identity order/duplicate"));
    }
    Ok(values)
}

fn palette(raw: &[u8]) -> io::Result<Vec<String>> {
    let mut record = Record(raw);
    if record.int()? != PALETTE_MAGIC {
        return Err(invalid("Native palette schema"));
    }
    let count = bounded(record.int()?, 65535, "Palette count")?;
    let mut palette = Vec::new();
    for _ in 0..count {
        let size = usize::from(record.unsigned_short()?);
        let name = record.take(size)?;
        if !name.is_ascii() {
            return Err(invalid("Non-ASCII native palette name"));
        }
        let block = record.int()?;
        let tick = record.byte()?;
        if !(0..=4095).contains(&block) || tick > 1 {
            return Err(invalid("Native palette value"));
        }
        palette.push(std::str::from_utf8(name).expect("ASCII palette").to_owned());
    }
    record.end()?;
    Ok(palette)
}

fn tables(raw: &[u8]) -> io::Result<Tables> {
    let mut record = Record(raw);
    if record.int()? != TABLE_MAGIC {
        return Err(invalid("Storage table schema"));
    }
    let mut parts = [&[][..]; 3];
    for part in &mut parts {
        let size = bounded(record.int()?, MAX_TABLE, "Storage length bound")?;
        let expected = record.array::<32>()?;
        *part = record.take(size)?;
        if Sha256::digest(*part)[..] != expected {
            return Err(invalid("Storage table digest"));
        }
    }
    record.end()?;
    let [kinds, roles, palette_raw] = parts;
    let kinds = strings(kinds)?;
    let roles = strings(roles)?;
    let palette = palette(palette_raw)?;
    if !sorted_distinct(&palette) || !kinds.iter().any(|kind| kind == "checkpoint") {
        return Err(invalid("Palette/table order"));
    }
    Ok(Tables {
        kinds,
        roles,
        palette,
        palette_raw: palette_raw.to_vec(),
    })
}

/// Read a typed trace header and check its embedded tables against the expected fingerprint.
pub fn header(source: &mut impl Read, expected: &str) -> io::Result<Tables> {
    let magic = read_int(source)?;
    let size = read_int(source)?;
    if magic != STORAGE_MAGIC {
        return Err(invalid("Typed trace schema"));
    }
    let embedded = read_array::<32>(source)?;
    let raw = read_vec(source, size, MAX_TABLE)?;
    let digest = Sha256::digest(&raw);
    if digest[..] != embedded || format!("{digest:x}") != expected {
        return Err(invalid("Frozen embedded table binding"));
    }
    tables(&raw)
}

fn integers(value: &str, components: usize) -> bool {
    let mut count = 0;
    for component in value.split(',') {
        let digits = component.strip_prefix('-').unwrap_or(component);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        count += 1;
    }
    count == components
}

pub fn canonical_tag(value: &str) -> u8 {
    match value {
        "null" => 0,
        "true" | "false" => 1,
        value if integers(value, 1) => 2,
        value if integers(value, 3) => 3,
        value if value.starts_with("minecraft:") => 4,
        _ => 5,
    }
}

fn push_text(buffer: &mut Vec<u8>, value: &str) -> io::Result<()> {
    if value.len() > MAX_TEXT {
        return Err(invalid("Storage text bound"));
    }
    buffer.extend_from_slice(&(value.len() as i32).to_be_bytes());
    buffer.extend_from_slice(value.as_bytes());
    Ok(())
}

fn lookup(values: &[String], index: u16) -> io::Result<&str> {
    values
        .get(usize::from(index))
        .map(String::as_str)
        .ok_or_else(|| invalid("Unknown storage ID"))
}

fn boolean(bit: u8, message: &str) -> io::Result<&'static str> {
    match bit {
        0 => Ok("false"),
        1 => Ok("true"),
        _ => Err(invalid(message)),
    }
}

fn push_value(buffer: &mut Vec<u8>, record: &mut Record<'_>, tables: &Tables) -> io::Result<()> {
    let mode = record.byte()?;
    let (tag, value): (u8, Cow<'_, str>) = match mode {
        0 => (0, "null".into()),
        1 => (1, boolean(record.byte()?, "Typed boolean")?.into()),
        2 => (2, record.long()?.to_string().into()),
        3 => (
            3,
            format!("{},{},{}", record.int()?, record.int()?, record.int()?).into(),
        ),
        4 => (4, lookup(&tables.palette, record.unsigned_short()?)?.into()),
        5 => (5, record.text()?.into()),
        6 => (5, lookup(&tables.roles, record.unsigned_short()?)?.into()),
        7 => (2, record.text()?.into()),
        8 => (3, record.text()?.into()),
        _ => return Err(invalid("Unknown storage value mode")),
    };
    if tag != canonical_tag(&value) {
        return Err(invalid("Canonical value tag mismatch"));
    }
    buffer.push(tag);
    push_text(buffer, &value)
}

fn unpack(
    raw: &[u8],
    tables: &Tables,
    previous: Option<[i64; 3]>,
    partition: [u8; 32],
) -> io::Result<(Vec<u8>, [i64; 3])> {
    let mut record = Record(raw);
    let variant = record.byte()?;
    let (event, sequence, context, name, count) = match variant {
        0 => {
            let event = record.byte()?;
            let sequence = record.long()?;
            let context = [record.long()?, record.long()?, record.long()?];
            let kind = record.unsigned_short()?;
            let count = record.byte()?;
            if count > 16 {
                return Err(invalid("Argument count"));
            }
            let name = lookup(&tables.kinds, kind)?;
            (event, sequence, context, name, count)
        }
        1 => {
            let inherited = previous.ok_or_else(|| invalid("Checkpoint without predecessor"))?;
            (6, record.long()?, inherited, "checkpoint", 3)
        }
        _ => return Err(invalid("Unknown typed record variant")),
    };
    let mut canonical = vec![1, 0, 0, 0, 0, event];
    canonical.extend_from_slice(&sequence.to_be_bytes());
    for number in context {
        canonical.extend_from_slice(&number.to_be_bytes());
    }
    push_text(&mut canonical, name)?;
    canonical.extend_from_slice(&i32::from(count).to_be_bytes());
    if variant == 1 {
        let seed = record.long()?;
        let cached = boolean(record.byte()?, "Checkpoint boolean")?;
        let bits = record.long()?;
        for (tag, value) in [
            (2, seed.to_string()),
            (1, cached.into()),
            (2, bits.to_string()),
        ] {
            canonical.push(tag);
            push_text(&mut canonical, &value)?;
        }
    } else {
        for _ in 0..count {
            push_value(&mut canonical, &mut record, tables)?;
        }
    }
    record.end()?;
    if !matches!(event, 1 | 2 | 3 | 5 | 6 | 7 | 8) {
        return Err(invalid("Unknown canonical event"));
    }
    let size = (canonical.len() - 5) as i32;
    canonical[1..5].copy_from_slice(&size.to_be_bytes());
    canonical.extend_from_slice(&partition);
    Ok((canonical, context))
}

struct HashingInput<R> {
    source: R,
    digest: Sha256,
    size: u64,
}

impl<R: Read> Read for HashingInput<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self.source.read(bytes)?;
        self.digest.update(&bytes[..count]);
        self.size += count as u64;
        Ok(count)
    }
}

enum Phase {
    Marker,
    Terminal(usize),
    Done,
    Failed,
}

/// A read-only canonical trace stream. Read through EOF before taking final digests.
pub struct CanonicalStream<R> {
    input: HashingInput<R>,
    tables: Tables,
    allow_partial: bool,
    phase: Phase,
    previous: Option<[i64; 3]>,
    buffer: Cursor<Vec<u8>>,
    digest: Sha256,
    position: u64,
}

impl CanonicalStream<BufReader<File>> {
    pub fn open(path: &Path, allow_partial: bool) -> io::Result<Self> {
        Self::new(BufReader::new(File::open(path)?), allow_partial)
    }
}

impl<R: Read> CanonicalStream<R> {
    pub fn new(source: R, allow_partial: bool) -> io::Result<Self> {
        Self::with_expected(source, allow_partial, EXPECTED_TABLES_SHA256)
    }

    pub fn with_expected(source: R, allow_partial: bool, expected: &str) -> io::Result<Self> {
        let mut input = HashingInput {
            source,
            digest: Sha256::new(),
            size: 0,
        };
        let tables = header(&mut input, expected)?;
        Ok(Self {
            input,
            tables,
            allow_partial,
            phase: Phase::Marker,
            previous: None,
            buffer: Cursor::new(CANONICAL_MAGIC.to_be_bytes().to_vec()),
            digest: Sha256::new(),
            position: 0,
        })
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    pub fn canonical_sha256(&self) -> String {
        format!("{:x}", self.digest.clone().finalize())
    }

    pub fn physical_sha256(&self) -> String {
        format!("{:x}", self.input.digest.clone().finalize())
    }

    pub fn physical_bytes(&self) -> u64 {
        self.input.size
    }

    pub fn palette_raw(&self) -> &[u8] {
        &self.tables.palette_raw
    }

    fn next_marker(&mut self) -> io::Result<Option<u8>> {
        let mut byte = [0];
        loop {
            match self.input.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => return Ok(Some(byte[0])),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn finish(&mut self) -> io::Result<Vec<u8>> {
        if self.next_marker()?.is_some() {
            return Err(invalid("Trailing typed trace bytes"));
        }
        self.phase = Phase::Done;
        Ok(Vec::new())
    }

    fn load(&mut self) -> io::Result<Vec<u8>> {
        match self.phase {
            Phase::Done => return Ok(Vec::new()),
            Phase::Failed => return Err(invalid("Canonical stream failed")),
            Phase::Terminal(0) => return self.finish(),
            Phase::Terminal(remaining) => {
                let size = remaining.min(65536);
                let block = read_vec(&mut self.input, size as i32, 65536)?;
                self.phase = Phase::Terminal(remaining - size);
                return Ok(block);
            }
            Phase::Marker => {}
        }
        let Some(marker) = self.next_marker()? else {
            if self.allow_partial {
                self.phase = Phase::Done;
                return Ok(Vec::new());
            }
            return Err(invalid("Missing typed trace footer"));
        };
        let size = read_int(&mut self.input)?;
        match marker {
            1 => {
                let packed = read_vec(&mut self.input, size, MAX_EVENT)?;
                let partition = read_array(&mut self.input)?;
                let (canonical, previous) =
                    unpack(&packed, &self.tables, self.previous, partition)?;
                self.previous = Some(previous);
                Ok(canonical)
            }
            127 => {
                let remaining = bounded(size, 512 * MAX_TEXT, "Terminal length bound")?;
                self.phase = Phase::Terminal(remaining);
                let mut prefix = vec![marker];
                prefix.extend_from_slice(&size.to_be_bytes());
                Ok(prefix)
            }
            126 if self.allow_partial => {
                let remaining = bounded(size, MAX_EVENT + 37, "Terminal length bound")?;
                self.phase = Phase::Terminal(remaining);
                self.load()
            }
            126 => Err(invalid("Unsealed canonical fragment")),
            _ => Err(invalid("Unknown typed trace marker")),
        }
    }
}

impl<R: Read> Read for CanonicalStream<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if self.buffer.position() == self.buffer.get_ref().len() as u64 {
            match self.load() {
                Ok(bytes) => self.buffer = Cursor::new(bytes),
                Err(error) => {
                    self.phase = Phase::Failed;
                    return Err(error);
                }
            }
        }
        let count = self.buffer.read(output)?;
        self.position += count as u64;
        self.digest.update(&output[..count]);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_strings(values: &[&str]) -> Vec<u8> {
        let mut bytes = (values.len() as i32).to_be_bytes().to_vec();
        for value in values {
            push_text(&mut bytes, value).unwrap();
        }
        bytes
    }

    fn encode_palette(values: &[&str]) -> Vec<u8> {
        let mut palette = PALETTE_MAGIC.to_be_bytes().to_vec();
        palette.extend_from_slice(&(values.len() as i32).to_be_bytes());
        for (block, name) in values.iter().enumerate() {
            palette.extend_from_slice(&(name.len() as u16).to_be_bytes());
            palette.extend_from_slice(name.as_bytes());
            palette.extend_from_slice(&(block as i32).to_be_bytes());
            palette.push(1);
        }
        palette
    }

    fn storage_header(kinds: &[&str], roles: &[&str], palette: &[u8]) -> (Vec<u8>, String) {
        let kinds = encode_strings(kinds);
        let roles = encode_strings(roles);
        let mut tables = TABLE_MAGIC.to_be_bytes().to_vec();
        for part in [&kinds, &roles, palette] {
            tables.extend_from_slice(&(part.len() as i32).to_be_bytes());
            tables.extend_from_slice(&Sha256::digest(part));
            tables.extend_from_slice(part);
        }
        let digest = Sha256::digest(&tables);
        let mut raw = STORAGE_MAGIC.to_be_bytes().to_vec();
        raw.extend_from_slice(&(tables.len() as i32).to_be_bytes());
        raw.extend_from_slice(&digest);
        raw.extend_from_slice(&tables);
        (raw, format!("{digest:x}"))
    }

    fn fixture_header() -> (Vec<u8>, String, Vec<u8>) {
        let palette = encode_palette(&["minecraft:air", "minecraft:stone"]);
        let (physical, expected) = storage_header(&["checkpoint", "write"], &["owner"], &palette);
        (physical, expected, palette)
    }

    fn frame(stream: &mut Vec<u8>, marker: u8, payload: &[u8]) {
        stream.push(marker);
        stream.extend_from_slice(&(payload.len() as i32).to_be_bytes());
        stream.extend_from_slice(payload);
    }

    fn physical_event(stream: &mut Vec<u8>, packed: &[u8]) {
        frame(stream, 1, packed);
        stream.extend_from_slice(&[0x21; 32]);
    }

    fn event_prefix(count: u8) -> Vec<u8> {
        let mut packed = vec![0, 1];
        for number in [17_i64, 11, 7, 6] {
            packed.extend_from_slice(&number.to_be_bytes());
        }
        packed.extend_from_slice(&1_u16.to_be_bytes()); // write kind
        packed.push(count);
        packed
    }

    fn canonical_event(
        stream: &mut Vec<u8>,
        event: u8,
        sequence: i64,
        name: &str,
        values: &[(u8, &str)],
    ) {
        let mut canonical = vec![event];
        for number in [sequence, 11, 7, 6] {
            canonical.extend_from_slice(&number.to_be_bytes());
        }
        push_text(&mut canonical, name).unwrap();
        canonical.extend_from_slice(&(values.len() as i32).to_be_bytes());
        for (tag, text) in values {
            canonical.push(*tag);
            push_text(&mut canonical, text).unwrap();
        }
        frame(stream, 1, &canonical);
        stream.extend_from_slice(&[0x21; 32]);
    }

    #[test]
    fn canonicalizes_all_value_modes_and_checkpoint_inheritance() {
        let (mut physical, expected, palette) = fixture_header();
        let mut packed = event_prefix(9);
        packed.extend_from_slice(&[0, 1, 1, 2]); // null, boolean true, signed integer
        packed.extend_from_slice(&i64::MIN.to_be_bytes());
        packed.push(3);
        for component in [-2_i32, 0, 16] {
            packed.extend_from_slice(&component.to_be_bytes());
        }
        packed.extend_from_slice(&[4, 0, 1, 5]);
        push_text(&mut packed, "Ω").unwrap();
        packed.extend_from_slice(&[6, 0, 0, 7]);
        push_text(&mut packed, "-0002").unwrap();
        packed.push(8);
        push_text(&mut packed, "-023,0,001").unwrap();
        physical_event(&mut physical, &packed);

        let mut checkpoint = vec![1];
        checkpoint.extend_from_slice(&18_i64.to_be_bytes());
        checkpoint.extend_from_slice(&7_i64.to_be_bytes());
        checkpoint.push(0);
        checkpoint.extend_from_slice(&(-9_i64).to_be_bytes());
        physical_event(&mut physical, &checkpoint);
        let footer = vec![10; 65536 + 179];
        frame(&mut physical, 127, &footer);

        let mut canonical = CANONICAL_MAGIC.to_be_bytes().to_vec();
        canonical_event(
            &mut canonical,
            1,
            17,
            "write",
            &[
                (0, "null"),
                (1, "true"),
                (2, "-9223372036854775808"),
                (3, "-2,0,16"),
                (4, "minecraft:stone"),
                (5, "Ω"),
                (5, "owner"),
                (2, "-0002"),
                (3, "-023,0,001"),
            ],
        );
        canonical_event(
            &mut canonical,
            6,
            18,
            "checkpoint",
            &[(2, "7"), (1, "false"), (2, "-9")],
        );
        frame(&mut canonical, 127, &footer);

        let mut stream =
            CanonicalStream::with_expected(Cursor::new(&physical), false, &expected).unwrap();
        assert_eq!(stream.position(), 0);
        assert_eq!(stream.palette_raw(), palette);
        assert_eq!(stream.read(&mut []).unwrap(), 0);
        let mut magic_prefix = [0; 2];
        stream.read_exact(&mut magic_prefix).unwrap();
        assert_eq!(magic_prefix, canonical[..2]);
        assert_eq!(stream.position(), 2);
        let mut remaining = Vec::new();
        stream.read_to_end(&mut remaining).unwrap();
        assert_eq!(remaining, canonical[2..]);
        assert_eq!(stream.position(), canonical.len() as u64);
        assert_eq!(stream.physical_bytes(), physical.len() as u64);
        assert_eq!(
            stream.canonical_sha256(),
            "10b968f4373918c3080f8679bcd085277c23328f1898d0c9f2c704e82492f556"
        );
        assert_eq!(
            stream.physical_sha256(),
            "d1f21565e6c21dd82da83e8ca625da2e1e610910f65d35b6a8013d0539897ba2"
        );
    }

    #[test]
    fn rejects_table_binding_inner_digest_and_order_drift() {
        let (raw, expected, expected_palette) = fixture_header();
        let mut source = raw.as_slice();
        let decoded = header(&mut source, &expected).unwrap();
        assert!(source.is_empty());
        assert_eq!(decoded.palette_raw, expected_palette);
        assert_eq!(decoded.roles, ["owner"]);
        assert_eq!(
            header(&mut raw.as_slice(), EXPECTED_TABLES_SHA256)
                .unwrap_err()
                .to_string(),
            "Frozen embedded table binding"
        );

        let mut damaged = raw;
        *damaged.last_mut().unwrap() ^= 1;
        let resigned = Sha256::digest(&damaged[40..]);
        damaged[8..40].copy_from_slice(&resigned);
        assert_eq!(
            header(&mut damaged.as_slice(), &format!("{resigned:x}"))
                .unwrap_err()
                .to_string(),
            "Storage table digest"
        );

        let (raw, expected) = storage_header(&["write", "checkpoint"], &[], &expected_palette);
        assert_eq!(
            header(&mut raw.as_slice(), &expected)
                .unwrap_err()
                .to_string(),
            "Identity order/duplicate"
        );
        let (raw, expected) = storage_header(&["checkpoint"], &[], &encode_palette(&["z", "a"]));
        assert_eq!(
            header(&mut raw.as_slice(), &expected)
                .unwrap_err()
                .to_string(),
            "Palette/table order"
        );
    }

    fn collect(raw: &[u8], expected: &str, allow_partial: bool) -> io::Result<Vec<u8>> {
        let mut source = CanonicalStream::with_expected(raw, allow_partial, expected)?;
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    #[test]
    fn checks_footer_fragment_lengths_and_eof() {
        let (raw, expected, _) = fixture_header();
        assert_eq!(
            collect(&raw, &expected, true).unwrap(),
            CANONICAL_MAGIC.to_be_bytes()
        );
        assert_eq!(
            collect(&raw, &expected, false).unwrap_err().to_string(),
            "Missing typed trace footer"
        );

        let mut fragment = raw.clone();
        frame(&mut fragment, 126, b"suffix");
        assert_eq!(
            collect(&fragment, &expected, false)
                .unwrap_err()
                .to_string(),
            "Unsealed canonical fragment"
        );
        assert_eq!(
            collect(&fragment, &expected, true).unwrap(),
            [CANONICAL_MAGIC.to_be_bytes().as_slice(), b"suffix"].concat()
        );

        let mut footer = raw.clone();
        footer.push(127);
        footer.extend_from_slice(&(-1_i32).to_be_bytes());
        assert_eq!(
            collect(&footer, &expected, false).unwrap_err().to_string(),
            "Terminal length bound"
        );
        footer.truncate(raw.len());
        frame(&mut footer, 127, b"a");
        footer.pop();
        assert_eq!(
            collect(&footer, &expected, false).unwrap_err().to_string(),
            "Truncated storage record"
        );
        footer.extend_from_slice(b"ab");
        assert_eq!(
            collect(&footer, &expected, false).unwrap_err().to_string(),
            "Trailing typed trace bytes"
        );
    }

    #[test]
    fn rejects_invalid_record_modes_and_values() {
        let (raw, expected, _) = fixture_header();
        let reject = |packed: &[u8], reason| {
            let mut bytes = raw.clone();
            physical_event(&mut bytes, packed);
            assert_eq!(
                collect(&bytes, &expected, false).unwrap_err().to_string(),
                reason
            );
        };
        reject(&[1], "Checkpoint without predecessor");
        reject(&[4], "Unknown typed record variant");
        reject(&event_prefix(17), "Argument count");
        for (data, reason) in [
            (&[255][..], "Unknown storage value mode"),
            (&[1, 2], "Typed boolean"),
            (&[4, 0xff, 0xff], "Unknown storage ID"),
            (&[5, 0, 0, 0, 1, b'1'], "Canonical value tag mismatch"),
            (
                &[7, 0, 0, 0, 3, b'-', b'-', b'1'],
                "Canonical value tag mismatch",
            ),
            (&[8, 0, 0, 0, 1, 255], "Invalid storage UTF-8"),
        ] {
            let mut packed = event_prefix(1);
            packed.extend_from_slice(data);
            reject(&packed, reason);
        }
    }
}
