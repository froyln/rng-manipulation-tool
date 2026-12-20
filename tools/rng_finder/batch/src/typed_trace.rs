//! Validate compact P01 events from their canonical byte stream.

use crate::{snapshot::Reader, typed_storage::canonical_tag, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
    io::{self, Read},
};

pub const PHYSICAL_CAP: u64 = 512 * 1024 * 1024;
const MAGIC: u32 = 0x50304302;
const TEXT_CAP: i32 = 1024 * 1024;
const DEPTH_CAP: usize = 256;
const RANDOM_STATE_LIMIT: i64 = 1 << 48;

type Writes = HashMap<(i32, i32, i32), (i64, String)>;
type Targets = HashSet<(i32, i32)>;
type Checkpoint = (i64, bool, i64);

#[derive(Debug)]
pub struct CompactTrace {
    pub facts: Value,
    pub last_target_writes: Writes,
    pub cross_anchor_writes: u64,
}

struct HashingReader<R> {
    source: R,
    digest: Sha256,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(out)?;
        self.digest.update(&out[..n]);
        Ok(n)
    }
}

fn fixed<const N: usize>(reader: &mut impl Read) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn text<'a>(body: &mut Reader<'a>) -> Result<&'a str> {
    let size = body.count(TEXT_CAP)?;
    Ok(std::str::from_utf8(body.take(size)?)?)
}

fn base(name: &str) -> &str {
    name.split_once('#').map_or(name, |(base, _)| base)
}

fn hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut hex, "{byte:02x}").expect("writing to a String");
    }
    hex
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    token: i64,
    parent: i64,
    semantic_parent: i64,
}

impl Identity {
    const ROOT: Self = Self {
        token: 0,
        parent: 0,
        semantic_parent: 0,
    };
}

struct Event<'a> {
    code: u8,
    sequence: i64,
    id: Identity,
    name: &'a str,
    values: Vec<&'a str>,
}

impl<'a> Event<'a> {
    fn read(raw: &'a [u8]) -> Result<Self> {
        let mut body = Reader::new(raw);
        let code = body.byte()?;
        let sequence = body.long()?;
        let id = Identity {
            token: body.long()?,
            parent: body.long()?,
            semantic_parent: body.long()?,
        };
        let name = text(&mut body)?;
        let mut values = Vec::new();
        for _ in 0..body.count(16)? {
            let tag = body.byte()?;
            let value = text(&mut body)?;
            if tag != canonical_tag(value) {
                return Err("Noncanonical compact value tag".into());
            }
            values.push(value);
        }
        body.end()?;
        Ok(Self {
            code,
            sequence,
            id,
            name,
            values,
        })
    }
}

#[derive(Default)]
struct Diagnostic {
    retained_index: u64,
    last: Option<(i64, Identity, u8)>,
    kind: String,
}

impl Diagnostic {
    fn record(&mut self, event: &Event<'_>) {
        self.retained_index += 1;
        self.last = Some((event.sequence, event.id, event.code));
        self.kind.clear();
        self.kind.extend(event.name.chars().take(160));
    }

    fn json(&self) -> Value {
        match self.last {
            Some((sequence, id, event)) => {
                json!({"retained_index":self.retained_index,"sequence":sequence,
                "token":id.token,"kind":self.kind,"event":event,"parent":id.parent,"semantic_parent":id.semantic_parent})
            }
            None => json!({"retained_index":0,"sequence":null,"token":null,"kind":null}),
        }
    }
}

struct Frame {
    id: Identity,
    name: String,
    values: Vec<String>,
}

fn integer(value: &str, error: &'static str) -> Result<i64> {
    value.trim().parse().map_err(|_| error.into())
}

fn checkpoint(event: &Event<'_>) -> Result<Checkpoint> {
    let [state, flag @ ("true" | "false"), bits] = event.values.as_slice() else {
        return Err("Invalid World.rand checkpoint fields/boolean".into());
    };
    let error = "Invalid World.rand checkpoint state";
    let state = integer(state, error)?;
    let bits = integer(bits, error)?;
    if !(0..RANDOM_STATE_LIMIT).contains(&state) {
        return Err(error.into());
    }
    Ok((state, *flag == "true", bits))
}

fn write_position(position: &str) -> Result<(i64, i64, i64)> {
    let mut parts = position.split(',');
    let (Some(x), Some(y), Some(z), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("Invalid compact write coordinates".into());
    };
    let parse = |text| integer(text, "Invalid compact write coordinates");
    Ok((parse(x)?, parse(y)?, parse(z)?))
}

fn effective_write(
    frame: Frame,
    prior: &str,
    stack: &[Frame],
    targets: Option<&Targets>,
    writes: &mut Writes,
) -> Result<bool> {
    if prior == "null" {
        return Ok(false);
    }
    let [position, state, ..] = frame.values.as_slice() else {
        return Err("Missing compact write arguments".into());
    };
    let (x, y, z) = write_position(position)?;
    let chunk = (x.div_euclid(16), z.div_euclid(16));
    let mut cross = false;
    if let Some(anchor) = stack
        .iter()
        .rev()
        .find(|frame| base(&frame.name) == "populate")
    {
        if !anchor.values.is_empty() && state != prior {
            let coords = anchor
                .values
                .iter()
                .map(|arg| integer(arg, "Invalid compact population anchor"))
                .collect::<Result<Vec<_>>>()?;
            cross = coords.as_slice() != [chunk.0, chunk.1];
        }
    }
    if let (Some(targets), Ok(cx), Ok(cz)) =
        (targets, i32::try_from(chunk.0), i32::try_from(chunk.1))
    {
        if targets.contains(&(cx, cz)) && (0..256).contains(&y) {
            let cell = (i32::try_from(x)?, y as i32, i32::try_from(z)?);
            let previous = writes.get(&cell);
            if previous.is_none_or(|last| frame.id.token > last.0) {
                if previous.is_some_and(|last| prior != last.1)
                    && !stack.iter().any(|ancestor| {
                        base(&ancestor.name) == "write" && ancestor.values.first() == Some(position)
                    })
                {
                    return Err(
                        "Sequential write prior state conflicts with preceding successful write"
                            .into(),
                    );
                }
                writes.insert(cell, (frame.id.token, state.clone()));
            }
        }
    }
    Ok(cross)
}

#[derive(Default)]
struct Semantics {
    stack: Vec<Frame>,
    initial: Option<Checkpoint>,
    final_context: Option<Checkpoint>,
    previous: Option<(u8, Identity)>,
    writes: Writes,
    cross: u64,
    owner_facts: Vec<Value>,
    kept_counts: HashMap<String, i64>,
}

impl Semantics {
    fn event(&mut self, event: Event<'_>, adjacent: bool, targets: Option<&Targets>) -> Result<()> {
        if matches!(event.code, 5..=7) {
            let value = checkpoint(&event)?;
            if event.code == 6 {
                if event.name != "checkpoint"
                    || !adjacent
                    || !matches!(self.previous, Some((1 | 2, id)) if id == event.id)
                {
                    return Err("Invalid checkpoint boundary context".into());
                }
            } else {
                if event.name != "world-context" || event.id != Identity::ROOT {
                    return Err("Invalid World.rand context identity".into());
                }
                let target = if event.code == 5 {
                    &mut self.initial
                } else {
                    &mut self.final_context
                };
                if target.replace(value).is_some() {
                    return Err(if event.code == 5 {
                        "Duplicate initial context"
                    } else {
                        "Duplicate final context"
                    }
                    .into());
                }
            }
        }
        self.previous = Some((event.code, event.id));
        let id = event.id;
        *self
            .kept_counts
            .entry(format!("{}:{}", event.code, event.name))
            .or_default() += 1;
        match event.code {
            1 => {
                let expected_parent = self.stack.last().map_or(0, |frame| frame.id.token);
                if id.token <= 0 || id.parent >= id.token || id.semantic_parent != expected_parent {
                    return Err("Compact semantic parent".into());
                }
                self.stack.push(Frame {
                    id,
                    name: event.name.into(),
                    values: event.values.into_iter().map(str::to_owned).collect(),
                });
                if self.stack.len() > DEPTH_CAP {
                    return Err("Compact depth cap".into());
                }
            }
            2 | 3 => {
                let frame = self
                    .stack
                    .pop()
                    .filter(|frame| frame.id == id && frame.name == event.name)
                    .ok_or("Compact semantic return")?;
                if event.code == 3 {
                    return Err("Native exception in compact reference".into());
                }
                if base(event.name) == "write" {
                    let prior = event
                        .values
                        .first()
                        .ok_or("Missing compact write return state")?;
                    self.cross += u64::from(effective_write(
                        frame,
                        prior,
                        &self.stack,
                        targets,
                        &mut self.writes,
                    )?);
                }
            }
            8 => {
                let [state, owner, ..] = event.values.as_slice() else {
                    return Err("Invalid compact Entity.rand owner".into());
                };
                let state = integer(state, "Invalid compact Entity.rand owner")?;
                if id.token != self.owner_facts.len() as i64 + 1
                    || !(0..RANDOM_STATE_LIMIT).contains(&state)
                    || !owner.starts_with("net.minecraft.entity.")
                {
                    return Err("Invalid compact Entity.rand owner".into());
                }
                self.owner_facts.push(
                    json!({"ordinal":id.token,"internal_state":state,"owner_type":owner,
                    "parent_event":id.parent,"semantic_parent":id.semantic_parent}),
                );
            }
            5..=7 => {}
            _ => return Err("Unknown compact semantic event".into()),
        }
        Ok(())
    }
}

struct Footer {
    sequence: i64,
    ordered: [u8; 32],
    partition: [u8; 32],
    counts: BTreeMap<String, i64>,
    frontier: BTreeMap<String, Vec<String>>,
}

impl Footer {
    fn read(raw: &[u8]) -> Result<Self> {
        let mut body = Reader::new(raw);
        let sequence = body.long()?;
        let ordered = body.take(32)?.try_into()?;
        let partition = body.take(32)?.try_into()?;
        let mut counts = BTreeMap::new();
        for _ in 0..body.count(4096)? {
            let name = text(&mut body)?;
            let count = body.long()?;
            if count < 0 || counts.insert(name.into(), count).is_some() {
                return Err("Invalid compact count".into());
            }
        }
        let mut frontier = BTreeMap::new();
        let mut remaining_rows = 65_536;
        for _ in 0..body.count(4096)? {
            let name = text(&mut body)?;
            let rows = body.count(remaining_rows)?;
            remaining_rows -= rows as i32;
            let mut items = Vec::<String>::new();
            for _ in 0..rows {
                let item = text(&mut body)?;
                if items
                    .last()
                    .is_some_and(|previous| item <= previous.as_str())
                {
                    return Err("Invalid compact frontier".into());
                }
                items.push(item.into());
            }
            if frontier.insert(name.into(), items).is_some() {
                return Err("Invalid compact frontier".into());
            }
        }
        body.end()?;
        Ok(Self {
            sequence,
            ordered,
            partition,
            counts,
            frontier,
        })
    }

    fn totals(&self) -> Result<BTreeMap<&'static str, i64>> {
        let mut totals = BTreeMap::new();
        for (name, &count) in &self.counts {
            let Some(name) = name.strip_prefix("1:") else {
                continue;
            };
            let (category, cap) = match base(name) {
                "write" => ("writes", 2_000_000),
                "populate" => ("populations", 512),
                name if name.starts_with("dependency") => ("dependencies", 16_000_000),
                name if name.starts_with("callback") => ("callbacks", 131_072),
                _ => continue,
            };
            let total: &mut i64 = totals.entry(category).or_default();
            *total = total
                .checked_add(count)
                .filter(|&n| n <= cap)
                .ok_or("Compact native counter cap")?;
        }
        Ok(totals)
    }
}

fn trace_inner<R: Read>(
    stream: R,
    targets: Option<&Targets>,
    diagnostic: &mut Diagnostic,
) -> Result<CompactTrace> {
    let mut reader = HashingReader {
        source: stream,
        digest: Sha256::new(),
    };
    if u32::from_be_bytes(fixed(&mut reader)?) != MAGIC {
        return Err("Wrong compact schema".into());
    }
    let mut semantics = Semantics::default();
    let mut boundary = Sha256::new();
    let mut reconstructed = Sha256::new();
    let mut last_sequence = 0;
    let mut all_records_retained = true;
    let mut body = Vec::new();
    let footer = loop {
        let [marker] = fixed(&mut reader)?;
        let length = fixed(&mut reader)?;
        let size = i32::from_be_bytes(length);
        if !(0..=PHYSICAL_CAP as i32).contains(&size) {
            return Err("Populated-reference count cap".into());
        }
        body.clear();
        reader.by_ref().take(size as u64).read_to_end(&mut body)?;
        if body.len() != size as usize {
            return Err("Truncated populated-reference output".into());
        }
        if marker == 127 {
            break Footer::read(&body)?;
        }
        if marker != 1 {
            return Err("Unknown compact record marker".into());
        }
        let partition = fixed::<32>(&mut reader)?;
        let event = Event::read(&body)?;
        diagnostic.record(&event);
        if event.sequence <= last_sequence {
            return Err("Compact event order".into());
        }
        let adjacent = event.sequence - last_sequence == 1;
        if adjacent {
            let mut digest = Sha256::new();
            digest.update(length);
            digest.update(&body);
            if digest.finalize()[..] != partition {
                return Err("Reconstructible partition digest mismatch".into());
            }
        }
        all_records_retained &= adjacent;
        reconstructed.update(length);
        reconstructed.update(&body);
        last_sequence = event.sequence;
        semantics.event(event, adjacent, targets)?;
        boundary.update(length);
        boundary.update(&body);
        boundary.update(partition);
    };

    if footer.sequence == last_sequence && Sha256::digest([])[..] != footer.partition {
        return Err("Invalid empty terminal partition digest".into());
    }
    let ordered_independently_reconstructed =
        all_records_retained && footer.sequence == last_sequence;
    if ordered_independently_reconstructed && reconstructed.finalize()[..] != footer.ordered {
        return Err("Reconstructible ordered digest mismatch".into());
    }
    if !semantics.stack.is_empty()
        || footer.sequence < last_sequence
        || footer.counts.values().map(|&n| i128::from(n)).sum::<i128>()
            != i128::from(footer.sequence)
    {
        return Err("Incomplete compact stack/counts".into());
    }
    let (Some(initial), Some(final_context)) = (semantics.initial, semantics.final_context) else {
        return Err("Missing compact World.rand context".into());
    };
    if semantics
        .kept_counts
        .iter()
        .any(|(name, count)| footer.counts.get(name) != Some(count))
    {
        return Err("Retained semantic count mismatch".into());
    }
    let mut trailing = Vec::new();
    reader.by_ref().take(1).read_to_end(&mut trailing)?;
    if !trailing.is_empty() {
        return Err("Trailing populated-reference output".into());
    }
    let totals = footer.totals()?;
    Ok(CompactTrace {
        facts: json!({
            "sha256":format!("{:x}", reader.digest.finalize()),
            "ordered_sha256":hex(&footer.ordered),
            "terminal_partition_sha256":hex(&footer.partition),
            "ordered_independently_reconstructed":ordered_independently_reconstructed,
            "counts":footer.counts,"totals":totals,
            "boundary_sha256":format!("{:x}", boundary.finalize()),
            "boundary_count":diagnostic.retained_index,"frontier":footer.frontier,
            "initial_world_random":initial,"final_world_random":final_context,
            "entity_context_policy":"P01/entity-java-random/v1",
            "entity_context_owner_facts":semantics.owner_facts,
            "cross_anchor_writes":semantics.cross,
        }),
        last_target_writes: semantics.writes,
        cross_anchor_writes: semantics.cross,
    })
}

/// Decode a canonical trace. The caller bounds and authenticates its physical storage.
pub fn trace<R: Read>(stream: R, target_columns: Option<&Targets>) -> Result<CompactTrace> {
    let mut diagnostic = Diagnostic::default();
    trace_inner(stream, target_columns, &mut diagnostic).map_err(|error| {
        let context = crate::populated::canonical_json(&diagnostic.json(), true);
        let context = &context[..context.len().min(600)];
        format!("{error} [context={context}]").into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        raw: Vec<u8>,
        counts: BTreeMap<String, i64>,
        sequence: i64,
        ordered: Sha256,
        boundary: Sha256,
    }

    fn write_text(raw: &mut Vec<u8>, text: &str) {
        raw.extend((text.len() as i32).to_be_bytes());
        raw.extend(text.as_bytes());
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                raw: MAGIC.to_be_bytes().to_vec(),
                counts: BTreeMap::new(),
                sequence: 0,
                ordered: Sha256::new(),
                boundary: Sha256::new(),
            }
        }

        fn event(&mut self, code: u8, id: [i64; 3], name: &str, values: &[&str], gap: bool) {
            self.sequence += 1 + i64::from(gap);
            *self.counts.entry(format!("{code}:{name}")).or_default() += 1;
            if gap {
                *self
                    .counts
                    .entry("1:dependency#omitted".into())
                    .or_default() += 1;
            }
            let mut record = vec![code];
            for number in [self.sequence, id[0], id[1], id[2]] {
                record.extend(number.to_be_bytes());
            }
            write_text(&mut record, name);
            record.extend((values.len() as i32).to_be_bytes());
            for value in values {
                record.push(canonical_tag(value));
                write_text(&mut record, value);
            }
            let length = (record.len() as i32).to_be_bytes();
            let partition = if gap {
                [0x34; 32]
            } else {
                let mut digest = Sha256::new();
                digest.update(length);
                digest.update(&record);
                digest.finalize().into()
            };
            self.ordered.update(length);
            self.ordered.update(&record);
            self.boundary.update(length);
            self.boundary.update(&record);
            self.boundary.update(partition);
            self.raw.push(1);
            self.raw.extend(length);
            self.raw.extend(record);
            self.raw.extend(partition);
        }

        fn checkpoint(&mut self, code: u8) {
            self.event(
                code,
                [0, 0, 0],
                "world-context",
                &["227", "true", "-23"],
                false,
            );
        }

        fn footer(&mut self, items: &[&str]) {
            let mut footer = self.sequence.to_be_bytes().to_vec();
            footer.extend(self.ordered.clone().finalize());
            footer.extend(Sha256::digest([]));
            footer.extend((self.counts.len() as i32).to_be_bytes());
            for (name, &count) in &self.counts {
                write_text(&mut footer, name);
                footer.extend(count.to_be_bytes());
            }
            footer.extend(1_i32.to_be_bytes());
            write_text(&mut footer, "chunk");
            footer.extend((items.len() as i32).to_be_bytes());
            for item in items {
                write_text(&mut footer, item);
            }
            self.raw.push(127);
            self.raw.extend((footer.len() as i32).to_be_bytes());
            self.raw.extend(footer);
        }
    }

    fn with_write(gap: bool) -> Fixture {
        let mut f = Fixture::new();
        f.checkpoint(5);
        f.event(1, [1, 0, 0], "populate#begin", &["-1", "-1"], false);
        f.event(6, [1, 0, 0], "checkpoint", &["227", "false", "12"], false);
        f.event(
            1,
            [2, 1, 1],
            "write#state",
            &["0,127,0", "minecraft:water"],
            gap,
        );
        f.event(
            8,
            [1, 2, 2],
            "entity-context",
            &["15", "net.minecraft.entity.EntityTest"],
            false,
        );
        f.event(2, [2, 1, 1], "write#state", &["minecraft:air"], false);
        f.event(2, [1, 0, 0], "populate#begin", &[], false);
        f.checkpoint(7);
        f
    }

    #[test]
    fn validates_retained_order_boundary_hashes_and_facts() {
        let mut f = with_write(false);
        f.footer(&["-1,-1", "0,0"]);
        let trace = trace(f.raw.as_slice(), Some(&Targets::from([(0, 0)]))).unwrap();
        assert_eq!(
            trace.facts["sha256"],
            format!("{:x}", Sha256::digest(&f.raw))
        );
        assert_eq!(
            trace.facts["boundary_sha256"],
            format!("{:x}", f.boundary.finalize())
        );
        assert_eq!(
            trace.facts["ordered_sha256"],
            format!("{:x}", f.ordered.finalize())
        );
        assert_eq!(trace.facts["ordered_independently_reconstructed"], true);
        assert_eq!(trace.facts["totals"], json!({"writes":1,"populations":1}));
        assert_eq!(trace.facts["frontier"], json!({"chunk":["-1,-1","0,0"]}));
        assert_eq!(trace.facts["initial_world_random"], json!([227, true, -23]));
        assert_eq!(trace.facts["final_world_random"], json!([227, true, -23]));
        assert_eq!(
            trace.facts["entity_context_owner_facts"],
            json!([
                {"ordinal":1,"internal_state":15,"owner_type":"net.minecraft.entity.EntityTest","parent_event":2,"semantic_parent":2}
            ])
        );
        assert_eq!(trace.cross_anchor_writes, 1);
        assert_eq!(
            trace.last_target_writes,
            Writes::from([((0, 127, 0), (2, "minecraft:water".into()))])
        );
    }

    #[test]
    fn accepts_partition_commitment_for_an_omitted_record() {
        let mut f = with_write(true);
        f.footer(&[]);
        let trace = trace(f.raw.as_slice(), None).unwrap();
        assert_eq!(trace.facts["ordered_independently_reconstructed"], false);
        assert_eq!(
            trace.facts["totals"],
            json!({"dependencies":1,"writes":1,"populations":1})
        );
    }

    #[test]
    fn rejects_bad_partition_frontier_and_terminal_counts() {
        let mut f = with_write(false);
        let partition_last_byte = f.raw.len() - 1;
        f.raw[partition_last_byte] ^= 1;
        f.footer(&[]);
        let err = trace(f.raw.as_slice(), None).unwrap_err().to_string();
        assert!(
            err.starts_with("Reconstructible partition digest mismatch [context="),
            "{err}"
        );
        assert!(err.contains("\"sequence\": 8"), "{err}");

        let mut f = with_write(false);
        f.footer(&["0,0", "0,0"]);
        let err = trace(f.raw.as_slice(), None).unwrap_err().to_string();
        assert!(err.starts_with("Invalid compact frontier"), "{err}");

        let mut f = with_write(false);
        f.counts.insert("5:world-context".into(), 0);
        f.counts.insert("7:world-context".into(), 2);
        f.footer(&[]);
        let err = trace(f.raw.as_slice(), None).unwrap_err().to_string();
        assert!(err.starts_with("Retained semantic count mismatch"), "{err}");
    }

    #[test]
    fn enforces_prior_state_on_sequential_writes_but_permits_overlapping_callbacks() {
        for overlapping in [false, true] {
            let mut f = Fixture::new();
            f.checkpoint(5);
            if overlapping {
                f.event(1, [1, 0, 0], "write", &["-1,2,0", "minecraft:sand"], false);
            }
            let parent = i64::from(overlapping);
            for (token, state) in [(2, "minecraft:stone"), (3, "minecraft:dirt")] {
                f.event(
                    1,
                    [token, parent, parent],
                    "write",
                    &["-1,2,0", state],
                    false,
                );
                f.event(
                    2,
                    [token, parent, parent],
                    "write",
                    &["minecraft:air"],
                    false,
                );
            }
            if overlapping {
                f.event(2, [1, 0, 0], "write", &["minecraft:air"], false);
            }
            f.checkpoint(7);
            f.footer(&[]);
            let result = trace(f.raw.as_slice(), Some(&Targets::from([(-1, 0)])));
            if overlapping {
                assert_eq!(
                    result.unwrap().last_target_writes[&(-1, 2, 0)],
                    (3, "minecraft:dirt".into())
                );
            } else {
                let err = result.unwrap_err().to_string();
                assert!(
                    err.starts_with("Sequential write prior state conflicts"),
                    "{err}"
                );
            }
        }
    }
}
