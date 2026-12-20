//! Replay validated laboratory arithmetic without invoking the registered engine.
use super::{array, string, Result, Value};
use serde_json::json;
use std::collections::HashMap;

#[allow(dead_code)]
#[path = "../../../src/java_random.rs"]
mod java_random;
use java_random::JavaRandom;

#[derive(Debug)]
struct Exhausted;
impl std::fmt::Display for Exhausted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("raw_draw_budget")
    }
}
impl std::error::Error for Exhausted {}

struct Draws {
    remaining: u64,
    calls: Vec<Value>,
    rejections: u64,
}

impl Draws {
    fn bounded(&mut self, rng: &mut JavaRandom, bound: i32) -> Result<i32> {
        if bound <= 0 {
            return Err("invalid arithmetic draw bound".into());
        }
        let (value, used) = rng
            .next_int_counted(bound, self.remaining)
            .ok_or(Exhausted)?;
        self.remaining -= used;
        self.calls.push(json!([bound, value, used]));
        self.rejections += used - 1;
        Ok(value)
    }

    fn bits(&mut self, rng: &mut JavaRandom, bits: u32) -> Result<u32> {
        self.remaining = self.remaining.checked_sub(1).ok_or(Exhausted)?;
        Ok(rng.next(bits))
    }

    fn calculate(&mut self, event: &Value) -> Result<Value> {
        let kind = string(event, "type")?;
        let before = self.remaining;
        let mut row =
            json!({"state_before":null,"state_after":null,"calls":[],"raw_draws":0,"rejections":0});
        if kind == "seed" {
            let seed = JavaRandom::new(string(event, "external_seed")?.parse()?).0;
            row["state_after"] = json!(seed.to_string());
            row["value"] = row["state_after"].clone();
            return Ok(row);
        }
        if kind == "pack_length" && event["source"] == "oracle" {
            let bits = u64::from_str_radix(string(event, "double_bits")?, 16)?;
            pack(&mut row, f64::from_bits(bits));
            return Ok(row);
        }
        row["state_before"] = event["entry_state"].clone();
        let mut rng = JavaRandom(string(event, "entry_state")?.parse()?);
        match kind {
            "next_bits" => {
                row["value"] = json!(self.bits(
                    &mut rng,
                    event["bits"].as_u64().ok_or("missing bits")?.try_into()?
                )?)
            }
            "next_int_unbounded" => row["value"] = json!(self.bits(&mut rng, 32)? as i32),
            "next_int" => row["value"] = json!(self.bounded(&mut rng, integer(&event["bound"])?)?),
            "pack_length" => {
                let high = self.bits(&mut rng, 26)? as u64;
                let low = self.bits(&mut rng, 27)? as u64;
                pack(&mut row, ((high << 27) + low) as f64 / (1u64 << 53) as f64);
            }
            "pack_walk" => {
                let mut pos = [0; 3];
                for (axis, bound) in [6, 1, 6].into_iter().enumerate() {
                    let delta = self.bounded(&mut rng, bound)? - self.bounded(&mut rng, bound)?;
                    pos[axis] = integer(&event["position"][axis])?.wrapping_add(delta);
                }
                row["value"] = json!(pos);
            }
            "chunk_proposal" => {
                let x = self.bounded(&mut rng, 16)?;
                let z = self.bounded(&mut rng, 16)?;
                let height = event["heights"][(z * 16 + x) as usize]
                    .as_u64()
                    .filter(|h| *h <= 256)
                    .ok_or("missing column height")?;
                let bound = (height + 1).div_ceil(16) * 16;
                let y = self.bounded(&mut rng, bound as i32)?;
                let world = |axis: usize, delta: i32| -> Result<i32> {
                    Ok(integer(&event["chunk"][axis])?
                        .wrapping_mul(16)
                        .wrapping_add(delta))
                };
                row["value"] = json!([world(0, x)?, y, world(1, z)?]);
                row["y_bound"] = json!(bound);
            }
            _ => return Err("unsupported arithmetic draw".into()),
        }
        row["state_after"] = json!(rng.0.to_string());
        row["calls"] = Value::Array(std::mem::take(&mut self.calls));
        row["rejections"] = json!(std::mem::take(&mut self.rejections));
        row["raw_draws"] = json!(before - self.remaining);
        Ok(row)
    }
}

fn integer(value: &Value) -> Result<i32> {
    Ok(value.as_i64().ok_or("missing integer")?.try_into()?)
}

fn pack(row: &mut Value, draw: f64) {
    row["double_bits"] = json!(format!("{:016x}", draw.to_bits()));
    row["value"] = json!((draw * 4.0).ceil() as u32);
}

pub(super) struct Replay {
    pub rows: Vec<Value>,
    pub completed: u64,
    pub unavailable: Option<Value>,
}

/// The caller validates the event schema, evidence and laboratory policy first.
pub(super) fn replay(request: &Value) -> Result<Replay> {
    let limit = request["limits"]["max_raw_draws"]
        .as_u64()
        .ok_or("missing draw budget")?;
    let mut draws = Draws {
        remaining: limit,
        calls: vec![],
        rejections: 0,
    };
    let mut previous = HashMap::new();
    let mut result = Replay {
        rows: vec![],
        completed: 0,
        unavailable: None,
    };
    for event in array(request, "events")? {
        if event["type"] == "oracle_branch" {
            if let Some(reason) = super::request::unsupported_branch(event)? {
                result.unavailable = Some(reason);
                break;
            }
            result.rows.push(json!({"id":event["id"],"type":"oracle_branch","interpretation":"replay",
            "supplied_outcome":event["supplied_outcome"],"evidence_sha256":event["evidence_sha256"]}));
            continue;
        }
        let owner = string(event, "owner")?;
        let mut row = match draws.calculate(event) {
            Ok(value) => value,
            Err(error) if error.is::<Exhausted>() => {
                result.unavailable =
                    Some(json!({"event_id":event["id"],"reason":"raw_draw_budget"}));
                break;
            }
            Err(error) => return Err(error),
        };
        if let Some(prior) = event["continues"].as_str() {
            if previous.get(prior) != Some(&(owner, event["entry_state"].clone())) {
                return Err("continuity state/owner mismatch".into());
            }
        }
        previous.insert(string(event, "id")?, (owner, row["state_after"].clone()));
        row["id"] = event["id"].clone();
        row["type"] = event["type"].clone();
        row["owner"] = json!(owner);
        row["interpretation"] = json!(if request["mode"] == "conditional_replay" {
            "replay"
        } else {
            "declared_entry_arithmetic"
        });
        result.rows.push(row);
        result.completed = limit - draws.remaining;
    }
    Ok(result)
}

pub(super) fn check(request: &Value) -> Result<u64> {
    let replay = replay(request)?;
    if let Some(stop) = replay.unavailable {
        return Err(string(&stop, "reason")?.to_owned().into());
    }
    Ok(replay.completed)
}

#[cfg(test)]
mod tests;
