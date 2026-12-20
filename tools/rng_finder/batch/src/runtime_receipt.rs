//! Producer-bound P01 receipts. A caller-supplied digest supports diagnostics
//! only. Registered reads start at the immutable locator and verify its seal.
use crate::{populated, receipt, receipt_result, Result};
use serde_json::{json, Value};
use std::path::Path;

fn producer_key(identity: &Value) -> Result<Value> {
    let fields = [
        "schema",
        "runtime_id",
        "runtime_profile_sha256",
        "role",
        "scene",
        "seed",
        "settings",
        "order",
        "context_sha256",
        "validator_identity",
    ];
    let valid = identity.as_object().is_some_and(|object| {
        let mapped = identity["role"] == "mapped-B";
        (mapped || identity["role"] == "original-A2")
            && identity["schema"] == "p01-producing-runtime-v1"
            && identity["runtime_id"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            && object.len() == fields.len() + usize::from(mapped)
            && object.contains_key("observer_revision") == mapped
            && fields.iter().all(|key| object.contains_key(*key))
    });
    if !valid {
        return Err("Missing runtime receipt binding".into());
    }
    if !identity["runtime_profile_sha256"]
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("Runtime profile identity".into());
    }
    Ok(json!({
        "active": false,
        "status": "disabled-until-scientific-and-product-clearance",
        "sha256": populated::request_key(identity)
    }))
}

/// Read a producer wrapper and validate the underlying V2 payload independently.
pub fn inspect(
    tool: &Path,
    path: &Path,
    expected: &str,
    producer: &Value,
) -> Result<receipt_result::CompactCapture> {
    let key = producer_key(producer)?;
    let wrapper = receipt::load_wrapper(path, expected)?;
    let fields = [
        "schema",
        "producer",
        "payload_path",
        "payload_sha256",
        "cache",
    ];
    if wrapper["schema"] != "p01-runtime-receipt-wrapper-v1"
        || !wrapper.as_object().is_some_and(|obj| {
            obj.len() == fields.len() && fields.iter().all(|name| obj.contains_key(*name))
        })
    {
        return Err("Runtime wrapper schema".into());
    }
    if wrapper["producer"] != *producer || wrapper["cache"] != key {
        return Err("Producing runtime/profile/role/key mismatch".into());
    }
    let payload = Path::new(
        wrapper["payload_path"]
            .as_str()
            .ok_or("Runtime payload path")?,
    );
    if !payload.is_absolute() {
        return Err("Runtime payload path must be absolute".into());
    }
    let sha = wrapper["payload_sha256"]
        .as_str()
        .ok_or("Runtime payload identity")?;
    receipt_result::decode(&receipt::load(tool, payload, sha)?)
}

/// Only the pinned static locator may supply a trusted producer and wrapper.
pub fn registered(tool: &Path) -> Result<(Value, receipt_result::CompactCapture)> {
    let binding = populated::verify_reference_sources(tool)?;
    let locator = populated::registration(tool)?;
    let path = Path::new(
        locator["receipt_path"]
            .as_str()
            .ok_or("Missing sealed receipt path")?,
    );
    let expected = binding["receipt_sha256"]
        .as_str()
        .ok_or("Missing sealed receipt hash")?;
    let capture = inspect(tool, path, expected, &binding["producer"])?;
    if populated::verify_reference_sources(tool)? != binding {
        return Err("Populated reference changed while reading".into());
    }
    Ok((binding, capture))
}

pub(crate) fn check_targets(
    snapshot: &crate::snapshot::Snapshot,
    columns: &[crate::snapshot::Column],
) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    if columns.is_empty() || columns.len() > 64 {
        return Err("Static populated footprint needs 1 to 64 target columns".into());
    }
    for &(x, limit, z) in columns {
        if !seen.insert((x, z))
            || !(0..=256).contains(&limit)
            || !snapshot.columns.contains_key(&(2, x, z))
        {
            return Err("Footprint outside validated target columns".into());
        }
    }
    Ok(())
}

pub(crate) fn check_seed(producer: &Value, seed: i64) -> Result<()> {
    let value = &producer["seed"];
    if value.as_i64() != Some(seed) && value.as_str() != Some(seed.to_string().as_str()) {
        return Err("No validated populated reference for this seed/request; native preparation is not activated".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Snapshot;

    #[test]
    fn seed_must_match_exactly() {
        for value in [json!(-7), json!("-7")] {
            check_seed(&json!({"seed":value}), -7).unwrap();
        }
        for value in [json!(-7.0), json!(" -7"), json!(-8), Value::Null] {
            assert!(check_seed(&json!({"seed":value}), -7).is_err());
        }
    }

    #[test]
    fn static_coverage_is_unique_bounded_and_final() {
        let snapshot = Snapshot {
            palette: vec![],
            columns: (0..65)
                .map(|x| ((2, x, -1), vec![]))
                .chain([((1, 65, -1), vec![])])
                .collect(),
            metadata: Default::default(),
            changed_cells: None,
            scope: None,
        };
        let targets: Vec<_> = (0..65).map(|x| (x, 256, -1)).collect();
        check_targets(&snapshot, &targets[..64]).unwrap();
        for invalid in [
            &targets[..],
            &[],
            &[(0, 1, -1), (0, 2, -1)],
            &[(0, 257, -1)],
            &[(65, 1, -1)],
        ] {
            assert!(check_targets(&snapshot, invalid).is_err());
        }
    }
}
