//! Structural P01 comparison. A match does not authenticate either producer.
use crate::{
    side_effects::{canonical_entities, side_effects},
    snapshot::Snapshot,
    trace::{trace, Trace},
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
};

pub struct Capture {
    pub snapshot: Snapshot,
    pub trace: Trace,
    pub side_effects: Value,
}

fn read(directory: &Path, name: &str, budget: &mut u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(directory.join(name))?
        .take(*budget + 1)
        .read_to_end(&mut bytes)?;
    *budget = budget
        .checked_sub(bytes.len() as u64)
        .ok_or("Aggregate population output cap")?;
    Ok(bytes)
}

pub fn validate(directory: &Path) -> Result<Capture> {
    let mut budget = 128 * 1024 * 1024;
    let snapshot = Snapshot::reference(&read(directory, "snapshot.bin", &mut budget)?)?;
    let targets: HashSet<_> = snapshot
        .columns
        .keys()
        .filter_map(|&(phase, x, z)| (phase == 2).then_some((x, z)))
        .collect();
    let mut trace = trace(&read(directory, "trace.bin", &mut budget)?, Some(&targets))?;
    let side_effects = side_effects(&read(directory, "side-effects.bin", &mut budget)?)?;
    let writes = std::mem::take(&mut trace.last_target_writes);
    check_writes(
        &snapshot,
        &targets,
        &writes,
        "Changed target cell lacks a native write callback",
    )?;
    if snapshot.changed_cells == Some(0) || trace.cross_anchor_writes == 0 {
        return Err("Required decoration/cross-anchor positive coverage absent; no retry".into());
    }
    Ok(Capture {
        snapshot,
        trace,
        side_effects,
    })
}

pub fn compare(reference: &Path, candidate: &Path) -> Result<Value> {
    let a = validate(reference)?;
    let b = validate(candidate)?;
    if a.snapshot != b.snapshot {
        return Err("Native per-cell/state/tick/biome/height/light/flag mismatch".into());
    }
    if a.trace.sha256 != b.trace.sha256 {
        return Err("Native ordered callback/dependency/write/context mismatch".into());
    }
    let (left, excluded_a) = canonical_entities(&a.side_effects)?;
    let (right, excluded_b) = canonical_entities(&b.side_effects)?;
    if left != right {
        return Err("Native entity/block-entity/scheduled-tick/structure mismatch".into());
    }
    Ok(
        json!({"match":true,"changed_cells":a.snapshot.changed_cells,"cross_anchor_writes":a.trace.cross_anchor_writes,
    "trace_sha256":a.trace.sha256,"excluded_uuid_fields":{"reference":excluded_a,"candidate":excluded_b},
    "target_influence_closed":false,"cleanup_ready":false,"rng_sync_proven":false}),
    )
}

pub(crate) fn check_writes(
    snapshot: &Snapshot,
    targets: &HashSet<(i32, i32)>,
    writes: &HashMap<(i32, i32, i32), (i64, String)>,
    missing: &str,
) -> Result<()> {
    for (&(x, y, z), (_, state)) in writes {
        let column = &snapshot.columns[&(2, x.div_euclid(16), z.div_euclid(16))];
        let cell = ((y << 8) | ((z & 15) << 4) | (x & 15)) as usize;
        if snapshot.palette[usize::from(column[cell])]["state"].as_str() != Some(state.as_str()) {
            return Err("Final native cell disagrees with final effective write".into());
        }
    }
    for &(x, z) in targets {
        let before = &snapshot.columns[&(1, x, z)];
        let after = &snapshot.columns[&(2, x, z)];
        for (cell, (a, b)) in before.iter().zip(after).enumerate() {
            if a == b {
                continue;
            }
            let cell = cell as i32;
            let position = (
                x.checked_mul(16).ok_or("Invalid target x")? + (cell & 15),
                cell >> 8,
                z.checked_mul(16).ok_or("Invalid target z")? + ((cell >> 4) & 15),
            );
            if !writes.contains_key(&position) {
                return Err(missing.into());
            }
        }
    }
    Ok(())
}
