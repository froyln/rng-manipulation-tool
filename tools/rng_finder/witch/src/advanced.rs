//! Equal-weight comparisons of explicitly declared joint geometry and RNG states.
use super::*;
use perimeter::Perimeter;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

fn identity() -> Result<String> {
    let (parent, hash) = scene::identity()?;
    identity_with_parent(tool_dir(), &parent, &hash)
}

pub(crate) fn identity_with_parent(tool: &Path, parent: &Value, hash: &str) -> Result<String> {
    let raw = read_registered(
        &tool.join("target/advanced.json"),
        "Advanced Witch registration missing",
    )?;
    let record = arithmetic::read_json(&raw)?;
    if record["parent_registration_sha256"] != hash {
        return Err("Advanced Witch parent registration changed.".into());
    }
    if parent["files"] != record["files"] {
        return Err("Advanced Witch registered input changed.".into());
    }
    Ok(digest(raw))
}
pub fn read_result(source: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(source.join("pass-result.json"))?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("Advanced Witch result exceeds 16 MiB.".into());
    }
    Ok(bytes)
}

pub fn validate_snapshot(source: &Path, bytes: &[u8]) -> Result<()> {
    let snapshot: Value =
        serde_json::from_slice(&fs::read(source.join("advanced-snapshot.json"))?)?;
    let hash = identity()?;
    if snapshot["registration_sha256"] != hash {
        return Err("Advanced Witch registration changed; run again.".into());
    }
    validate_report(bytes, &hash, false)
}

pub(super) fn validate_report(bytes: &[u8], hash: &str, registered: bool) -> Result<()> {
    let result = arithmetic::read_json(bytes)?;
    validate(&result["request"])?;
    if registered
        && result["request"]["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|scene| scene["entity_policy"]["strict_math"] == "pinned_jdk8u514")
    {
        return Err("Unsupported registered StrictMath policy.".into());
    }
    if result["advanced_registration_sha256"] != hash {
        return Err("Advanced Witch result registration changed.".into());
    }
    Ok(())
}
fn validate(request: &Value) -> Result<usize> {
    if request["schema"] != "advanced-witch-v1"
        || request.as_object().is_none_or(|v| {
            v.len() != 6
                || ![
                    "search",
                    "scenes",
                    "geometries",
                    "global_states",
                    "ensemble_provenance",
                ]
                .iter()
                .all(|k| v.contains_key(*k))
        })
    {
        return Err("Expected advanced-witch-v1: search, scenes, geometries, global_states, ensemble_provenance.".into());
    }
    if request["ensemble_provenance"]
        .as_str()
        .is_none_or(|v| v.trim().is_empty())
    {
        return Err("Declare how the equally weighted joint global states were selected.".into());
    }
    let bad_states="Supply 1..8 unique canonical internal48 global states: ASCII unsigned decimal, no signs or leading zeroes except 0.";
    let states = request["global_states"]
        .as_array()
        .filter(|v| (1..=8).contains(&v.len()))
        .ok_or(bad_states)?;
    let mut seen = HashSet::new();
    for state in states {
        let s = state.as_str().ok_or(bad_states)?;
        if !s
            .parse::<u64>()
            .is_ok_and(|n| n <= java_random::MASK && n.to_string() == s && seen.insert(n))
        {
            return Err(bad_states.into());
        }
    }
    let scenes = request["scenes"]
        .as_array()
        .filter(|v| (1..=4).contains(&v.len()))
        .ok_or("Supply 1..4 whole joint geometry scenes.")?;
    let geometries = request["geometries"]
        .as_array()
        .filter(|v| v.len() == scenes.len())
        .ok_or("Supply one joint geometry per scene (null uses individual query facts).")?;
    for (scene, g) in scenes.iter().zip(geometries) {
        scene_validate::validate(scene)?;
        if !g.is_null() {
            Perimeter::general(scene, g)?;
        }
        if scene["interpretation"] != "declared_scene_model" {
            return Err("Oracle replay cannot become a prospective geometry candidate.".into());
        }
        if scene["chunks"].as_array().unwrap().len() > 16 {
            return Err(
                "Experimental comparison admits at most 16 ordered chunks per scene.".into(),
            );
        }
    }
    let s = &request["search"];
    if !s.as_object().is_some_and(|v| {
        v.len() == 5
            && ["seed", "region", "radius", "advance_start", "advance_end"]
                .iter()
                .all(|k| v.contains_key(*k))
    }) {
        return Err("Declare seed, region, radius and inclusive raw advance_start/end.".into());
    }
    if !s["seed"]
        .as_str()
        .is_some_and(|v| !v.starts_with('+') && v.parse::<i64>().is_ok())
    {
        return Err("Numeric signed64 world seed required.".into());
    }
    if !serde_json::from_value::<[i32; 2]>(s["region"].clone())
        .is_ok_and(|a| a.iter().all(|n| n.unsigned_abs() <= 23437))
    {
        return Err("Supply two mansion region coordinates within world bounds.".into());
    }
    let bad = "Radius0..1 and advances0..1000 required.";
    let radius = s["radius"].as_u64().filter(|&v| v <= 1).ok_or(bad)?;
    let high = s["advance_end"]
        .as_u64()
        .filter(|&v| v <= 1000)
        .ok_or(bad)?;
    let low = s["advance_start"]
        .as_u64()
        .filter(|&v| v <= high)
        .ok_or(bad)?;
    let total = ((2 * radius + 1).pow(2) * (high - low + 1)) as usize * states.len() * scenes.len();
    if total > 32 {
        return Err("At most 32 scene/reset/global trajectories per request.".into());
    }
    Ok(total)
}
fn usage() -> Result<(f64, i64)> {
    let mut stats = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage initializes the entire struct on success.
    let stats = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, stats.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error().into());
        }
        stats.assume_init()
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    Ok((
        seconds(stats.ru_utime) + seconds(stats.ru_stime),
        stats.ru_maxrss,
    ))
}
fn calculate(request: Value, registered: Option<&scene::RegisteredPass>) -> Result<Value> {
    let current = identity()?;
    let total = validate(&request)?;
    let (local, registration) = scene::identity()?;
    if let Some(profile) = registered {
        profile.verify_reset(&local)?;
    }
    let start = Instant::now();
    let cpu = usage()?.0;
    DEADLINE
        .set(start + Duration::from_secs(60))
        .map_err(|_| "Comparison already running")?;
    let s = &request["search"];
    let resets = schedule::rows(
        s["seed"].as_str().unwrap().parse()?,
        serde_json::from_value(s["region"].clone())?,
        s["radius"].as_i64().unwrap() as i32,
        s["advance_start"].as_u64().unwrap(),
        s["advance_end"].as_u64().unwrap(),
        true,
        false,
    )?;
    let mut rows = vec![];
    let mut best = None;
    let mut score = -1.;
    let mut count = 0;
    for reset in resets {
        for (index, original) in request["scenes"].as_array().unwrap().iter().enumerate() {
            let mut samples = vec![];
            let mut sums = [0, 0];
            let mut all = true;
            for state in request["global_states"].as_array().unwrap() {
                checkpoint()?;
                let mut scene = original.clone();
                scene["world_state"] = reset["advance_state"].clone();
                scene["global_state"] = state.clone();
                let g = &request["geometries"][index];
                let mut geometry = if g.is_null() {
                    None
                } else {
                    Some(Perimeter::general(&scene, g)?)
                };
                let result = scene::calculate(&scene, geometry.as_mut(), true, false, registered)?;
                let complete = result["status"] != "unavailable";
                let inserted = result["inserted_entities"].as_array().unwrap();
                let witches = inserted.iter().filter(|e| e["species"] == "Witch").count();
                let others = inserted.len() - witches;
                sums[0] += witches;
                sums[1] += others;
                all &= complete;
                let mut sample = json!({"initial_global_state":state,"complete":complete,"witch_insertions":complete.then_some(witches),"other_insertions":complete.then_some(others),"prefix_witch_insertions":witches,"prefix_other_insertions":others});
                sample["result"] = result;
                samples.push(sample);
                count += 1;
                emit(
                    json!({"kind":"progress","stage":format!("Advanced Witch trajectory {count}/{total}")}),
                )?;
            }
            let means = sums.map(|n| all.then_some(n as f64 / samples.len() as f64));
            if let Some(mean) = means[0].filter(|&v| v > score) {
                score = mean;
                best = Some(rows.len());
            }
            let mut row = json!({"scene_index":index,"reset":reset,"ensemble_mean":means[0],"ensemble_other_mean":means[1]});
            row["samples"] = Value::Array(samples);
            rows.push(row);
        }
    }
    checkpoint()?;
    if scene::identity()?.1 != registration || identity()? != current {
        return Err("Registered engine changed during comparison.".into());
    }
    let current = registered.and_then(|p| p.advanced_pin).unwrap_or(&current);
    let registration = registered.map_or(registration.as_str(), |p| p.pin);
    let (used, peak) = usage()?;
    let mut result = json!({"schema":"advanced-witch-result-v1","best":best.map(|i|&rows[i]),
       "registration_sha256":registration,"advanced_registration_sha256":current,"current_score_validated":false,"universal_score_validated":false,
       "physical_dependencies":{
        "dark_portal":"unavailable: no measured persistent legitimate dark portal construction",
        "recurring_reset":"unavailable: no measured ordinary late-load/unload cycle",
        "transport_cap_kill_collection":"unavailable: no measured complete cycle",
        "live_state_recovery":"unavailable: supplied states only"},
       "interpretation":"Equal-weight finite joint global-state ensemble mean; not exact expectation, optimized universal score, births/tick or sustained rate. Each scene is a supplied geometry/order prefix.",
       "conditions":{"platform":std::env::consts::OS,"processor":std::env::consts::ARCH,"logical_cpus":std::thread::available_parallelism()?.get(),
        "rust_cpu_seconds":used-cpu,"elapsed_seconds":start.elapsed().as_secs_f64(),"peak_rss_kib":peak,"trajectories":total}});
    result["request"] = request;
    result["candidates"] = Value::Array(rows);
    Ok(result)
}
pub fn run(
    path: &Path,
    output: &Path,
    values: &Value,
    registered: Option<&scene::RegisteredPass>,
) -> Result<Value> {
    let lab = values["advanced_input"] == "Build laboratory inputs";
    let template = registered
        .map_or(tool_dir(), |p| p.tool)
        .join("examples/advanced-witch.json");
    let (binding, request) = scene::read_request(if lab { &template } else { path })?;
    let request = if lab {
        identity()?;
        if let Some(profile) = registered {
            for name in [
                "examples/advanced-witch.json",
                "examples/advanced-witch-general-positive-form.json",
            ] {
                if fs::read(profile.tool.join(name))? != fs::read(tool_dir().join(name))? {
                    return Err("Registered laboratory template differs from local inputs.".into());
                }
            }
        }
        form::prepare(values)?
    } else {
        form::apply_form(&request, values)?
    };
    let result = calculate(request, registered)?;
    let summaries:Vec<Value>=result["candidates"].as_array().unwrap().iter().map(|row|{
        let unavailable:Vec<_>=row["samples"].as_array().unwrap().iter().filter(|s|s["complete"]==false).map(|s|&s["result"]["unavailable_reason"]).collect();
        json!({"scene_index":row["scene_index"],"reset":row["reset"],"ensemble_mean":row["ensemble_mean"],"ensemble_other_mean":row["ensemble_other_mean"],"unavailable":unavailable})
    }).collect();
    let summary = json!({"candidates":summaries,"physical_dependencies":result["physical_dependencies"],"conditions":result["conditions"]});
    let plan=format!("Advanced Witch RNG — conditional comparison\n{}\n{}\n{}\nFull trajectories and supplied geometry are in the JSON export.\n",result["interpretation"].as_str().unwrap(),result["request"]["ensemble_provenance"].as_str().unwrap(),dumps(&summary,true,true));
    let mut requirements = vec![result["interpretation"].clone()];
    requirements.extend(
        result["physical_dependencies"]
            .as_object()
            .unwrap()
            .values()
            .cloned(),
    );
    scene::save_with_identity(
        output,
        &result,
        plan,
        Value::Array(requirements),
        Some(&binding),
        registered.and_then(|p| p.advanced_pin),
    )
}
