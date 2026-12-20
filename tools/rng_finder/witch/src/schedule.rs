//! Enumerate input states only, using the same reset and hash functions as quad_schedule.
use super::*;
use java_random::JavaRandom;
use quad_mechanics::{chunk_hash, mansion_reset_counted, mansion_reset_seed};
pub fn order(request: &Value) -> Result<(Vec<[i32; 2]>, Option<u32>)> {
    if !request["order"].is_null() {
        return Ok((serde_json::from_value(request["order"].clone())?, None));
    }
    let [px, pz]: [i32; 2] = serde_json::from_value(request["player"].clone())?;
    let mut chunks: Vec<_> = (-7..=7)
        .flat_map(|x| (-7..=7).map(move |z| [px + x, pz + z]))
        .collect();
    let mut capacity = 16;
    while capacity * 3 < 255 * request["players"].as_u64().unwrap() as u32 * 4 {
        capacity *= 2
    }
    // Stable sorting keeps X-outer insertion order within a fresh Java 8 hash bucket.
    chunks.sort_by_key(|&[x, z]| chunk_hash(x, z) & (capacity - 1));
    Ok((chunks, Some(capacity)))
}
pub fn run(request: Value, values: &Value, output: &Path) -> Result<Value> {
    let registration = identity()?;
    let (staging, event) = stage(request, values, output, &registration)?;
    if identity()? != registration {
        return Err("Schedule registration changed. Run again before export.".into());
    }
    checkpoint()?;
    if output.try_exists()? {
        return Err("Schedule output already exists.".into());
    }
    fs::rename(staging.path(), output)?;
    Ok(event)
}

/// Build the same schedule for a caller that verifies its own registration.
/// The caller must recheck that registration before publishing the directory.
pub fn stage_registered_schedule(
    values: &Value,
    output: &Path,
    registration: &str,
    field: &mut Option<String>,
) -> Result<(tempfile::TempDir, Value)> {
    let request = validate::validate(values).map_err(|(key, error)| {
        *field = key;
        error
    })?;
    stage(request, values, output, registration)
}

fn stage(
    mut request: Value,
    values: &Value,
    output: &Path,
    registration: &str,
) -> Result<(tempfile::TempDir, Value)> {
    let total = request["total"].as_u64().unwrap() as usize;
    emit(
        json!({"kind":"progress","stage":format!("Preparing {total} finite input pairs; no witch forecast…")}),
    )?;
    let (order, capacity) = order(&request)?;
    let [rx, rz]: [i32; 2] = serde_json::from_value(request["region"].clone())?;
    let radius = request["radius"].as_i64().unwrap() as i32;
    let seed = request["seed"].as_i64().unwrap();
    let bounded = request["reset"] == "bounded";
    let low = request["low"].as_u64().unwrap();
    let high = request["high"].as_u64().unwrap();
    let rows = rows(seed, [rx, rz], radius, low, high, bounded, true)?;
    let mut membership = request["huts"].clone();
    for hut in membership.as_array_mut().unwrap() {
        let chunk: [i32; 2] = serde_json::from_value(hut["chunk"].clone())?;
        hut["order_index"] = json!(order
            .iter()
            .position(|&p| p == chunk)
            .ok_or("Missing hut chunk")?);
    }
    let assumptions=[
        "Input schedules only; witches, births, full-pass consumption, yield and height optimization are not predicted.",
        "Overworld Java1.12.2; boxes and populated-height provenance are declared inputs, not world validation.",
        "Advances are individual raw World.rand draws; physical devices and timing require separate calibration.",
        "World seed and reset-derived World.rand states do not establish global Math.random, entity/player RNG or updateLCG states.",
        "Known-region and radius searches use the same region/advance enumeration.",
        "Distance eligibility checks native float X/Z centers and integerY: distance24 is admitted;128 is retained. The128 limit is a retention policy, not a spawner admission gate.",
        if bounded {"Bounded reset models four nextInt(60) calls."}else{"Idealized four raw reset draws; not equivalent to bounded reset when rejection occurs."},
        if capacity.is_some() {"Max-player inference only; fresh capacity/insertion model does not establish historical resize/collision order."}else{"Captured exact order is supplied with provenance; no independent history verification."}
    ];
    let header = format!(
        "Quad Witch input schedules — witches not predicted\n{}\n",
        assumptions.join("\n")
    );
    let preview=format!("{header}{total} pairs. Hut membership: {}\nFirst20 pairs:\n{}\nExport JSON/text for the complete schedule.",dumps(&membership,false,false),dumps(&Value::Array(rows[..total.min(20)].to_vec()),false,true));
    request["seed"] = json!(seed.to_string());
    let mut result = json!({"schema":"quad-input-schedule-v1","status":"input_schedule_only","registration_sha256":registration,
        "request":request,"input_sha256":digest(dumps(values,true,false)),"order":order,"inferred_capacity":capacity,
        "hut_membership":membership,"assumptions":assumptions});
    result["schedules"] = Value::Array(rows);
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let mut snapshot = json!({"registration_sha256":registration,"outputs":{}});
    for (i, name) in NAMES.into_iter().enumerate() {
        checkpoint()?;
        let mut data = if i == 0 {
            String::new()
        } else {
            header.clone()
        };
        data.push_str(&dumps(&result, true, i == 1));
        data.push('\n');
        snapshot["outputs"][name] = json!(digest(&data));
        fs::write(staging.path().join(name), data)?;
    }
    fs::write(
        staging.path().join("quad-snapshot.json"),
        dumps(&snapshot, true, false),
    )?;
    Ok((
        staging,
        json!({"kind":"result","plan":preview,"coordinates":[],"region":[],"index":0,"requirements":assumptions}),
    ))
}

pub fn rows(
    seed: i64,
    [rx, rz]: [i32; 2],
    radius: i32,
    low: u64,
    high: u64,
    bounded: bool,
    progress: bool,
) -> Result<Vec<Value>> {
    let total = (2 * radius + 1).pow(2) as usize * (high - low + 1) as usize;
    let mut rows = Vec::with_capacity(total);
    for x in rx - radius..=rx + radius {
        for z in rz - radius..=rz + radius {
            checkpoint()?;
            let mixed = mansion_reset_seed(seed, x, z);
            let mut rng = JavaRandom::new(mixed);
            let entry = rng.0;
            let draws;
            if bounded {
                (rng, draws) = mansion_reset_counted(seed, x, z)
            } else {
                for _ in 0..4 {
                    rng.next(32);
                }
                draws = 4;
            }
            let reset = rng.0;
            for advance in 0..=high {
                if advance >= low {
                    rows.push(json!({"region":[x,z],"advance":advance,"mixed_external_seed":mixed.to_string(),"reset_entry_state":entry.to_string(),"reset_state":reset.to_string(),"reset_raw_draws":draws,"reset_rejections":draws-4,"advance_state":rng.0.to_string(),"total_raw_draws":draws+advance}));
                    if progress && (rows.len().is_multiple_of(1000) || rows.len() == total) {
                        emit(
                            json!({"kind":"progress","stage":format!("Scheduled {}/{total} input pairs; witches not predicted.",rows.len())}),
                        )?;
                    }
                }
                rng.next(32);
            }
        }
    }
    Ok(rows)
}
