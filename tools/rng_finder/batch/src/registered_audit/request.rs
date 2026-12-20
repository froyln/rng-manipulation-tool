//! Read-only checks on a registered arithmetic request. No calculator dispatch.
use super::{array, chunk, sha_text, string, Result, Value};
use std::collections::HashSet;

pub(super) fn exact(value: &Value, fields: &[&str]) -> Result<()> {
    if !value.as_object().is_some_and(|map| {
        map.len() == fields.len() && fields.iter().all(|field| map.contains_key(*field))
    }) {
        return Err("unexpected or missing arithmetic fields".into());
    }
    Ok(())
}

fn bounded(value: &Value, high: i64) -> Result<()> {
    if !value.as_i64().is_some_and(|n| (1..=high).contains(&n)) {
        return Err("integer outside declared bounds".into());
    }
    Ok(())
}

fn decimal(text: &str) -> Result<i64> {
    let value = text.parse::<i64>()?;
    if value.to_string() != text {
        return Err("invalid decimal state/seed".into());
    }
    Ok(value)
}

// A supported branch consumes no draws. Any other well-formed branch
// ends the replay before its calls, even when later inputs are valid.
pub(super) fn unsupported_branch(event: &Value) -> Result<Option<Value>> {
    let gate = event["gate"].as_str().ok_or("malformed oracle symbol")?;
    let native = event["native_symbol"]
        .as_str()
        .ok_or("malformed oracle symbol")?;
    let expected = match gate {
        "category" | "distance" => Some("WorldEntitySpawner.findChunksForSpawning"),
        "species_membership" => Some("WorldServer.canCreatureTypeSpawnHere"),
        "placement" => Some("WorldEntitySpawner.canCreatureTypeSpawnAtLocation"),
        _ => None,
    };
    if expected == Some(native) && array(event, "calls")?.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::json!({"event_id":event["id"],
        "reason":format!("unsupported_branch_consumption:{native}")})))
}

struct Events<'a> {
    unsupported: bool,
    profile: &'a Value,
    replay: bool,
    seen: HashSet<&'a str>,
}

impl<'a> Events<'a> {
    fn check(&mut self, event: &'a Value, nested: bool) -> Result<()> {
        let id = string(event, "id")?;
        if id.len() > 80
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            || !self.seen.insert(id)
        {
            return Err("invalid/duplicate event ID".into());
        }
        if self.seen.len() > 1000 {
            return Err("nested event limit".into());
        }
        let kind = string(event, "type")?;
        if kind == "oracle_branch" {
            exact(
                event,
                &[
                    "id",
                    "type",
                    "native_symbol",
                    "gate",
                    "supplied_outcome",
                    "evidence_sha256",
                    "calls",
                ],
            )?;
            if nested || !self.replay || !event["supplied_outcome"].is_boolean() {
                return Err("oracle branch requires explicit replay inputs".into());
            }
            let evidence = string(event, "evidence_sha256")?;
            if !sha_text(evidence)
                || !array(self.profile, "evidence")?
                    .iter()
                    .any(|hash| hash == evidence)
            {
                return Err("unregistered oracle evidence".into());
            }
            self.unsupported |= unsupported_branch(event)?.is_some();
            for call in array(event, "calls")? {
                self.check(call, true)?;
            }
            return Ok(());
        }
        let owner = string(event, "owner")?;
        let ordinal = match owner {
            "global" | "world" => None,
            _ => {
                let suffix = owner
                    .strip_prefix("entity:")
                    .ok_or("undeclared RNG owner")?;
                let index = decimal(suffix)?;
                if !(0..=999).contains(&index) {
                    return Err("undeclared RNG owner".into());
                }
                Some(index)
            }
        };
        if kind == "seed" {
            exact(event, &["id", "type", "owner", "external_seed"])?;
            let seed = decimal(string(event, "external_seed")?)?;
            if let Some(index) = ordinal {
                let base = self.profile["agent"]["entity_policy"]["external_base"].as_i64();
                if base.and_then(|n| n.checked_add(index)) != Some(seed) {
                    return Err("entity seed violates laboratory policy".into());
                }
            }
            return Ok(());
        }
        if kind == "pack_length" && event["source"] == "oracle" {
            exact(event, &["id", "type", "owner", "source", "double_bits"])?;
            let bits = string(event, "double_bits")?;
            if !self.replay
                || owner != "global"
                || bits.len() != 16
                || !bits
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                || u64::from_str_radix(bits, 16)? >= 1.0f64.to_bits()
            {
                return Err("invalid supplied pack draw".into());
            }
            return Ok(());
        }
        let extra: &[&str] = match kind {
            "next_bits" => &["bits"],
            "next_int" => &["bound"],
            "next_int_unbounded" | "pack_length" => &[],
            "pack_walk" if !nested => &["position"],
            "chunk_proposal" if !nested => {
                &["chunk", "order_index", "heights", "top_filled_segment"]
            }
            _ => return Err("unknown/unsupported event type".into()),
        };
        let mut fields = vec!["id", "type", "owner", "entry_state"];
        fields.extend_from_slice(extra);
        if let Some(reference) = event.get("continues") {
            let prior = reference.as_str().ok_or("invalid continuity reference")?;
            if prior == id || !self.seen.contains(prior) {
                return Err("invalid continuity reference".into());
            }
            fields.push("continues");
        }
        exact(event, &fields)?;
        if !(0..1_i64 << 48).contains(&decimal(string(event, "entry_state")?)?) {
            return Err("invalid decimal state/seed".into());
        }
        match kind {
            "next_bits" => bounded(&event["bits"], 32)?,
            "next_int" => bounded(&event["bound"], i32::MAX.into())?,
            "pack_length" if owner != "global" => return Err("pack owner must be global".into()),
            "chunk_proposal" => chunk::validate(event, self.profile)?,
            "pack_walk" => {
                let pos = array(event, "position")?;
                if owner != "world"
                    || pos.len() != 3
                    || pos
                        .iter()
                        .any(|v| v.as_i64().and_then(|n| i32::try_from(n).ok()).is_none())
                {
                    return Err("invalid walk owner/position".into());
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub(super) fn validate(request: &Value, profile: &Value) -> Result<()> {
    if validate_replay(request, profile)? {
        return Err("unsupported branch consumption".into());
    }
    Ok(())
}

/// Return whether a well-formed replay contains an unsupported branch.
/// Even the suffix after the first cutoff must pass structural validation.
pub(super) fn validate_replay(request: &Value, profile: &Value) -> Result<bool> {
    exact(request, &["schema", "mode", "profile", "events", "limits"])?;
    if request["schema"] != "mwr-arithmetic-v1"
        || !matches!(
            request["mode"].as_str(),
            Some("arithmetic" | "conditional_replay")
        )
    {
        return Err("unknown schema/mode".into());
    }
    exact(&request["limits"], &["max_raw_draws"])?;
    bounded(&request["limits"]["max_raw_draws"], 100000)?;
    let events = array(request, "events")?;
    if !(1..=1000).contains(&events.len()) {
        return Err("event count outside bounds".into());
    }
    let mut checks = Events {
        unsupported: false,
        profile,
        replay: request["mode"] == "conditional_replay",
        seen: HashSet::new(),
    };
    for event in events {
        checks.check(event, false)?;
    }
    Ok(checks.unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(events: Value) -> Value {
        json!({"schema":"mwr-arithmetic-v1", "mode":"arithmetic",
            "profile": {}, "limits":{"max_raw_draws":100000}, "events":events})
    }

    #[test]
    fn owner_state_and_continuity_boundaries() {
        let profile = json!({"agent":{"entity_policy":{"external_base":-1000}}});
        let valid = input(json!([
            {"id":"start","type":"seed","owner":"entity:999","external_seed":"-1"},
            {"id":"draw","type":"next_bits","owner":"entity:999","entry_state":"281474976710655","bits":32,"continues":"start"},
            {"id":"global","type":"pack_length","owner":"global","entry_state":"0"},
            {"id":"walk","type":"pack_walk","owner":"world","entry_state":"0","position":[i32::MIN,0,i32::MAX]},
            {"id":"integer","type":"next_int","owner":"world","entry_state":"0","bound":i32::MAX}
        ]));
        validate(&valid, &profile).unwrap();
        for (index, key, value) in [
            (0, "owner", json!("entity:099")),
            (0, "owner", json!("entity:1000")),
            (0, "external_seed", json!("0")),
            (1, "id", json!("start")),
            (1, "continues", json!("draw")),
            (1, "continues", json!("walk")),
            (1, "entry_state", json!("281474976710656")),
            (1, "bits", json!(true)),
            (2, "owner", json!("world")),
            (2, "entry_state", json!("-0")),
            (3, "position", json!([0, 0, 2147483648_i64])),
            (4, "bound", json!(0)),
        ] {
            let mut bad = valid.clone();
            bad["events"][index][key] = value;
            assert!(validate(&bad, &profile).is_err(), "{key}");
        }
    }

    #[test]
    fn replay_checks_evidence_symbols_and_positive_finite_fraction() {
        let hash = "a".repeat(64);
        let profile = json!({"evidence":[hash]});
        let mut req = input(json!([
            {"id":"gate","type":"oracle_branch","native_symbol":"WorldEntitySpawner.findChunksForSpawning",
             "gate":"category","supplied_outcome":false,"calls":[],"evidence_sha256":hash},
            {"id":"draw","type":"pack_length","owner":"global","source":"oracle","double_bits":"3fefffffffffffff"}
        ]));
        assert!(validate(&req, &profile).is_err());
        req["mode"] = json!("conditional_replay");
        validate(&req, &profile).unwrap();
        assert!(validate(&req, &json!({"evidence":[]})).is_err());
        for bits in [
            "8000000000000000",
            "3ff0000000000000",
            "7ff8000000000000",
            "0",
            "3FEFFFFFFFFFFFFF",
        ] {
            req["events"][1]["double_bits"] = json!(bits);
            assert!(validate(&req, &profile).is_err());
        }
        req["events"][1]["double_bits"] = json!("0000000000000000");
        validate(&req, &profile).unwrap();
        req["events"][0]["calls"] =
            json!([{"id":"nested","type":"next_int_unbounded","owner":"world","entry_state":"1"}]);
        assert_eq!(
            validate(&req, &profile).unwrap_err().to_string(),
            "unsupported branch consumption"
        );
        assert!(validate_replay(&req, &profile).unwrap());
        let mut bad = req.clone();
        bad["events"][0]["calls"][0]["entry_state"] = json!("-1");
        assert!(validate_replay(&bad, &profile).is_err());
        bad = req.clone();
        bad["events"][1]["id"] = json!("nested");
        assert!(validate_replay(&bad, &profile).is_err());
        bad = req.clone();
        bad["events"][0]["native_symbol"] = json!(false);
        assert!(validate_replay(&bad, &profile).is_err());
        bad = req.clone();
        bad["events"][1]["double_bits"] = json!("ffffffffffffffff");
        assert!(validate_replay(&bad, &profile).is_err());
    }
}
