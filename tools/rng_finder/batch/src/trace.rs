//! Decode P01 ordered native population callbacks.

use crate::{snapshot::Reader, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

const BYTE_CAP: usize = 128 * 1024 * 1024;
const DEPTH_CAP: usize = 256;
const MAGIC: i32 = 0x50303102;
const RANDOM_STATE_LIMIT: i64 = 1 << 48;

pub type RandomCheckpoint = (i64, bool, f64);

#[derive(Debug)]
pub struct EntityContext {
    pub ordinal: i64,
    pub internal_state: i64,
    pub owner_type: String,
    pub parent_event: i64,
    pub population_anchor: Option<Arc<[String]>>,
}

#[derive(Debug)]
pub struct Trace {
    pub sha256: String,
    pub counts: BTreeMap<&'static str, i64>,
    pub cross_anchor_writes: usize,
    pub initial_world_random: RandomCheckpoint,
    pub final_world_random: RandomCheckpoint,
    pub provenance: Vec<(String, String, String)>,
    pub last_target_writes: HashMap<(i32, i32, i32), (i64, String)>,
    pub entity_context_policy: &'static str,
    pub entity_context_owner_facts: Vec<EntityContext>,
}

struct Event<'a> {
    token: i64,
    name: &'a str,
    args: Vec<&'a str>,
    population_anchor: Option<Arc<[String]>>,
}

fn anchor<'stack>(stack: &'stack [Event<'_>]) -> Option<&'stack Arc<[String]>> {
    stack
        .iter()
        .rev()
        .find_map(|event| event.population_anchor.as_ref())
}

fn current_event(stack: &[Event<'_>]) -> i64 {
    stack.last().map_or(0, |frame| frame.token)
}

fn random_checkpoint(reader: &mut Reader<'_>) -> Result<RandomCheckpoint> {
    let state = reader.long()?;
    let gaussian_cached = reader.byte()? != 0;
    let gaussian = f64::from_bits(reader.long()? as u64);
    if !(0..RANDOM_STATE_LIMIT).contains(&state) {
        return Err("Invalid World.rand context state".into());
    }
    Ok((state, gaussian_cached, gaussian))
}

fn entity_context(
    reader: &mut Reader<'_>,
    stack: &[Event<'_>],
    ordinal: i64,
) -> Result<EntityContext> {
    let observed = reader.long()?;
    let internal_state = reader.long()?;
    let owner_type = reader.text()?;
    if observed != ordinal || !(0..RANDOM_STATE_LIMIT).contains(&internal_state) {
        return Err("Invalid auxiliary entity context".into());
    }
    if !owner_type.starts_with("net.minecraft.entity.") {
        return Err("Invalid canonical Entity.rand owner type".into());
    }
    Ok(EntityContext {
        ordinal,
        internal_state,
        owner_type: owner_type.into(),
        parent_event: current_event(stack),
        population_anchor: anchor(stack).cloned(),
    })
}

fn start_event<'a>(reader: &mut Reader<'a>, last_token: i64, parent: i64) -> Result<Event<'a>> {
    let token = reader.long()?;
    let observed_parent = reader.long()?;
    let name = reader.text()?;
    let count = u16::from_be_bytes(reader.take(2)?.try_into()?);
    if count > 16 {
        return Err("Native argument bound".into());
    }
    let args = (0..count)
        .map(|_| reader.text())
        .collect::<Result<Vec<_>>>()?;
    if token != last_token + 1 || observed_parent != parent {
        return Err("Native callback parent/order mismatch".into());
    }
    let population_anchor =
        (name == "populate").then(|| args.iter().copied().map(str::to_owned).collect());
    Ok(Event {
        token,
        name,
        args,
        population_anchor,
    })
}

fn increment_event(counts: &mut BTreeMap<&'static str, i64>, name: &str) -> Result<()> {
    let (name, cap) = match name {
        "write" => ("writes", 1_000_000),
        "populate" => ("populations", 512),
        other if other.starts_with("dependency") => ("dependencies", 4_000_000),
        other if other.starts_with("callback") => ("callbacks", 4096),
        _ => return Ok(()),
    };
    let count = counts.entry(name).or_default();
    *count += 1;
    if *count > cap {
        return Err("Native trace resource cap".into());
    }
    Ok(())
}

fn coordinate(text: &str) -> Result<i32> {
    text.trim()
        .parse()
        .map_err(|_| "Invalid native write coordinates".into())
}

fn write_position(text: &str) -> Result<Option<(i32, i32, i32)>> {
    let mut parts = text.split(',');
    let (Some(x), Some(y), Some(z), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Ok(None);
    };
    Ok(Some((coordinate(x)?, coordinate(y)?, coordinate(z)?)))
}

type Writes = HashMap<(i32, i32, i32), (i64, String)>;

fn effective_write(
    event: Event<'_>,
    result: &str,
    stack: &[Event<'_>],
    targets: Option<&HashSet<(i32, i32)>>,
    writes: &mut Writes,
) -> Result<bool> {
    let position = event.args.first().ok_or("Missing native write position")?;
    let population_anchor = anchor(stack).filter(|args| !args.is_empty());
    if population_anchor.is_none() && targets.is_none() {
        return Ok(false);
    }
    let Some((x, y, z)) = write_position(position)? else {
        return Ok(false);
    };
    let chunk = (x.div_euclid(16), z.div_euclid(16));
    let is_target =
        targets.is_some_and(|columns| columns.contains(&chunk)) && (0..256).contains(&y);
    if population_anchor.is_none() && !is_target {
        return Ok(false);
    }
    let state = event.args.get(1).ok_or("Missing native write state")?;
    let mut cross = false;
    if let Some(args) = population_anchor.filter(|_| *state != result) {
        let coords = args
            .iter()
            .map(|arg| coordinate(arg))
            .collect::<Result<Vec<_>>>()?;
        cross = coords.as_slice() != [chunk.0, chunk.1];
    }
    if is_target {
        let cell = (x, y, z);
        if writes
            .get(&cell)
            .is_none_or(|previous| event.token > previous.0)
        {
            writes.insert(cell, (event.token, (*state).to_owned()));
        }
    }
    Ok(cross)
}

/// Check native event nesting, resource limits, and the mandatory final summary.
pub fn trace(raw: &[u8], target_columns: Option<&HashSet<(i32, i32)>>) -> Result<Trace> {
    if raw.len() > BYTE_CAP {
        return Err("Trace byte cap".into());
    }
    let mut reader = Reader::new(raw);
    if reader.int()? != MAGIC {
        return Err("Wrong population trace protocol".into());
    }
    let mut digest = Sha256::new();
    let mut counts = BTreeMap::new();
    let mut stack = Vec::new();
    let mut last_token = 0;
    let mut initial = None;
    let mut final_context = None;
    let mut cross_anchor_writes = 0;
    let mut provenance = Vec::new();
    let mut writes = HashMap::new();
    let mut owner_facts = Vec::new();
    let (initial_world_random, final_world_random) = loop {
        let event_start = raw.len() - reader.remaining();
        let kind = reader.byte()?;
        match kind {
            127 => {
                let mut summary = [0; 5];
                for item in &mut summary {
                    *item = reader.long()?;
                }
                let expected = [
                    last_token,
                    *counts.get("dependencies").unwrap_or(&0),
                    *counts.get("writes").unwrap_or(&0),
                    *counts.get("populations").unwrap_or(&0),
                    *counts.get("callbacks").unwrap_or(&0),
                ];
                if let (true, Some(initial), Some(final_context)) = (
                    stack.is_empty() && summary == expected,
                    initial,
                    final_context,
                ) {
                    break (initial, final_context);
                }
                return Err("Incomplete native trace/summary/context".into());
            }
            4 => {
                provenance.push((
                    reader.text()?.into(),
                    reader.text()?.into(),
                    reader.text()?.into(),
                ));
                continue;
            }
            5 | 7 => {
                let value = random_checkpoint(&mut reader)?;
                let checkpoint = if kind == 5 {
                    &mut initial
                } else {
                    &mut final_context
                };
                if checkpoint.replace(value).is_some() {
                    return Err(if kind == 5 {
                        "Duplicate World.rand checkpoint"
                    } else {
                        "Duplicate final World.rand checkpoint"
                    }
                    .into());
                }
            }
            8 => {
                let ordinal = counts.entry("entity_contexts").or_default();
                *ordinal += 1;
                owner_facts.push(entity_context(&mut reader, &stack, *ordinal)?);
            }
            1 => {
                let event = start_event(&mut reader, last_token, current_event(&stack))?;
                last_token = event.token;
                increment_event(&mut counts, event.name)?;
                stack.push(event);
                if stack.len() > DEPTH_CAP {
                    return Err("Native callback depth cap".into());
                }
            }
            2 | 3 => {
                let token = reader.long()?;
                let result = reader.text()?;
                let event = stack
                    .pop()
                    .filter(|event| event.token == token)
                    .ok_or("Native callback return order mismatch")?;
                if kind == 2 && event.name == "write" && result != "null" {
                    cross_anchor_writes += usize::from(effective_write(
                        event,
                        result,
                        &stack,
                        target_columns,
                        &mut writes,
                    )?);
                }
            }
            _ => return Err("Unknown native trace event".into()),
        }
        digest.update(&raw[event_start..raw.len() - reader.remaining()]);
    };
    reader.end()?;
    Ok(Trace {
        sha256: format!("{:x}", digest.finalize()),
        counts,
        cross_anchor_writes,
        initial_world_random,
        final_world_random,
        provenance,
        last_target_writes: writes,
        entity_context_policy: "P01/entity-java-random/v1",
        entity_context_owner_facts: owner_facts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(Vec<u8>);
    impl Fixture {
        fn new() -> Self {
            Self(MAGIC.to_be_bytes().to_vec())
        }
        fn event(&mut self, kind: u8, values: &[i64]) {
            self.0.push(kind);
            for number in values {
                self.0.extend(number.to_be_bytes());
            }
        }
        fn text(&mut self, text: &str) {
            self.0
                .extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            self.0.extend(text.as_bytes());
        }
        fn start(&mut self, token: i64, parent: i64, name: &str, args: &[&str]) {
            self.event(1, &[token, parent]);
            self.text(name);
            self.0
                .extend(u16::try_from(args.len()).unwrap().to_be_bytes());
            for arg in args {
                self.text(arg);
            }
        }
        fn end(&mut self, kind: u8, token: i64, result: &str) {
            self.event(kind, &[token]);
            self.text(result);
        }
        fn random(&mut self, kind: u8, state: i64, cached: bool, gaussian: f64) {
            self.event(kind, &[state]);
            self.0.push(u8::from(cached));
            self.0.extend(gaussian.to_be_bytes());
        }
        fn context(&mut self, ordinal: i64, state: i64, owner: &str) {
            self.event(8, &[ordinal, state]);
            self.text(owner);
        }
        fn summary(&mut self, values: [i64; 5]) {
            self.event(127, &values);
        }
    }

    fn fixture() -> Fixture {
        let mut f = Fixture::new();
        f.event(4, &[]);
        f.text("owner");
        f.text("method");
        f.text("scope");
        f.random(5, 9842, false, -0.0);
        f.start(1, 0, "populate", &["-2", "0"]);
        f.start(2, 1, "write", &["-1,45,0", "minecraft:stone"]);
        f.start(3, 2, "write", &["-1,45,0", "minecraft:diamond_block"]);
        f.context(1, 22, "net.minecraft.entity.EntityFixture");
        f.end(2, 3, "minecraft:stone");
        f.end(2, 2, "minecraft:air");
        f.start(4, 1, "write", &["-1,300,0", "minecraft:air"]);
        f.end(2, 4, "null");
        f.start(5, 1, "dependency/load", &[]);
        f.end(3, 5, "exception");
        f.start(6, 1, "callback/feature", &[]);
        f.end(2, 6, "null");
        f.end(2, 1, "null");
        f.random(7, 4819, true, 1.25);
        f.summary([6, 1, 3, 1, 1]);
        f
    }

    #[test]
    fn decodes_callbacks_and_digest_with_python_parity() {
        let fixture = fixture();
        let targets = HashSet::from([(-1, 0)]);
        let result = trace(&fixture.0, Some(&targets)).unwrap();
        assert_eq!(
            result.sha256,
            "aa20b7046d01a689fc1c7bdd2e26a5bb31d0485b70ac77f3a119157481d6193b"
        );
        assert_eq!(
            result.counts,
            BTreeMap::from([
                ("callbacks", 1),
                ("dependencies", 1),
                ("entity_contexts", 1),
                ("populations", 1),
                ("writes", 3),
            ])
        );
        assert_eq!(result.cross_anchor_writes, 2);
        assert_eq!(result.initial_world_random, (9842, false, -0.0));
        assert!(result.initial_world_random.2.is_sign_negative());
        assert_eq!(result.final_world_random, (4819, true, 1.25));
        assert_eq!(
            result.provenance,
            [("owner".into(), "method".into(), "scope".into())]
        );
        assert_eq!(
            result.last_target_writes,
            HashMap::from([((-1, 45, 0), (3, "minecraft:diamond_block".into())),])
        );
        assert_eq!(result.entity_context_policy, "P01/entity-java-random/v1");
        let [fact] = result.entity_context_owner_facts.as_slice() else {
            panic!("Expected one entity owner fact")
        };
        assert_eq!(fact.ordinal, 1);
        assert_eq!(fact.internal_state, 22);
        assert_eq!(fact.owner_type, "net.minecraft.entity.EntityFixture");
        assert_eq!(fact.parent_event, 3);
        assert_eq!(
            fact.population_anchor.as_deref(),
            Some(&["-2".into(), "0".into()][..])
        );
        assert!(trace(&fixture.0, None)
            .unwrap()
            .last_target_writes
            .is_empty());

        // The provenance is still decoded when it changes outside the ordered digest.
        let mut modified = fixture.0;
        modified[7] = b'O';
        let modified = trace(&modified, Some(&targets)).unwrap();
        assert_eq!(modified.provenance[0].0, "Owner");
        assert_eq!(modified.sha256, result.sha256);
    }

    fn assert_error(fixture: &Fixture, expected: &str) {
        assert_eq!(trace(&fixture.0, None).unwrap_err().to_string(), expected);
    }

    #[test]
    fn rejects_unbalanced_events_and_trailer_drift() {
        let mut f = Fixture::new();
        f.start(1, 1, "populate", &[]);
        assert_error(&f, "Native callback parent/order mismatch");

        let mut f = Fixture::new();
        f.start(1, 0, "populate", &[]);
        f.end(2, 2, "null");
        assert_error(&f, "Native callback return order mismatch");

        let mut f = fixture();
        f.0.push(0);
        assert_error(&f, "Trailing populated-reference output");
        f.0.pop();
        *f.0.last_mut().unwrap() = 2;
        assert_error(&f, "Incomplete native trace/summary/context");
        f.0.pop();
        assert_error(&f, "Truncated populated-reference output");

        let mut f = Fixture::new();
        f.random(5, 0, false, 0.0);
        f.summary([0; 5]);
        assert_error(&f, "Incomplete native trace/summary/context");
    }

    #[test]
    fn rejects_context_drift_and_callback_resource_violations() {
        let mut f = Fixture::new();
        f.random(5, RANDOM_STATE_LIMIT, false, 0.0);
        assert_error(&f, "Invalid World.rand context state");

        let mut f = Fixture::new();
        f.random(7, 0, false, 0.0);
        f.random(7, 0, false, 0.0);
        assert_error(&f, "Duplicate final World.rand checkpoint");

        let mut f = Fixture::new();
        f.context(2, 0, "net.minecraft.entity.EntityFixture");
        assert_error(&f, "Invalid auxiliary entity context");

        let mut f = Fixture::new();
        f.context(1, 0, "org.example.EntityFixture");
        assert_error(&f, "Invalid canonical Entity.rand owner type");

        let mut f = Fixture::new();
        f.start(1, 0, "populate", &[""; 17]);
        assert_error(&f, "Native argument bound");

        let mut f = Fixture::new();
        for token in 1..=(DEPTH_CAP as i64 + 1) {
            f.start(token, token - 1, "callback/fixture", &[]);
        }
        assert_error(&f, "Native callback depth cap");

        let mut f = Fixture::new();
        for token in 1..=513 {
            f.start(token, 0, "populate", &[]);
            f.end(2, token, "null");
        }
        assert_error(&f, "Native trace resource cap");
    }
}
