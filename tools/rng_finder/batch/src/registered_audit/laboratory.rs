//! Validate the laboratory contract independently of executable freshness.
//! The caller supplies a digest-bound profile from the approved registry.
use super::{array, chunk, object, read_json, request::exact, sha_text, string, Result, Value};
use serde_json::json;
use std::{collections::HashSet, path::Path};

const RESET: &str = "after Entity.rand assignment, before UUID/subclass initialization";
const AUTHORITY: &str = "nonauthoritative reading aid; selected-method equivalence only";

fn loaded() -> Vec<[i32; 2]> {
    (137..=153)
        .flat_map(|x| (212..=228).map(move |z| [x, z]))
        .collect()
}

fn fixed_environment() -> Value {
    json!({
        "world_seed":"3","dimension":0,"world_type":"DEFAULT","generator_options":"",
        "boxes":[[2320,64,3616,2328,70,3622],[2320,68,3440,2328,74,3446]],"facings":["east","east"],
        "player":{"uuid":"00000000-0000-0000-0000-000000000003","position":[2328,80,3528],"spectator":false,"creative":false},
        "spawn":[-164,64,248],"border":{"center":[0,0],"diameter":60000000},
        "category_flags":[true,false,false],"initial_monsters":0,"lab":true,"time":18000,
        "skylight_subtracted":15,"rain":false,"thunder":false,"difficulty":"HARD",
        "interior_population":true,"loaded_and_sent":loaded()
    })
}

fn environment(research: &Path, env: &Value) -> Result<()> {
    let fixed = fixed_environment();
    let mut fields: Vec<_> = fixed
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.extend([
        "order",
        "retained_history",
        "collision_policy",
        "existing_entity_rng",
    ]);
    exact(env, &fields)?;
    if fixed.as_object().unwrap().iter().any(|(k, v)| &env[k] != v) {
        return Err("unsupported world or gate laboratory profile".into());
    }
    let manifest = read_json(&research.join("stage3-evidence/manifest.json"))?;
    let samples = array(&manifest, "samples")?;
    let order = array(env, "order")?;
    if order.len() != 225 || samples.len() != order.len() {
        return Err("incomplete laboratory chunk order".into());
    }
    let mut seen = HashSet::new();
    for (point, sample) in order.iter().zip(samples) {
        let pair: [i32; 2] = serde_json::from_value(point.clone())?;
        if !seen.insert(pair) || point != &sample["chunk"] {
            return Err("laboratory chunk order differs from evidence or repeats a chunk".into());
        }
    }
    Ok(())
}

pub(super) fn validate(research: &Path, profile: &Value) -> Result<()> {
    exact(
        profile,
        &[
            "schema",
            "reference",
            "source",
            "dependencies",
            "agent",
            "environment",
            "columns",
            "artifacts",
            "engine",
            "evidence",
        ],
    )?;
    let source = &profile["source"];
    exact(source, &["sha256", "authority"])?;
    if !sha_text(string(source, "sha256")?) || source["authority"] != AUTHORITY {
        return Err("unsupported source authority".into());
    }
    let agent = &profile["agent"];
    exact(
        agent,
        &[
            "source_sha256",
            "jar_sha256",
            "audit_policy",
            "entity_policy",
        ],
    )?;
    let policy = &agent["entity_policy"];
    exact(
        policy,
        &[
            "lab",
            "external_base",
            "ordinal_start",
            "reset_point",
            "gaussian_cache",
            "coverage",
        ],
    )?;
    if policy["lab"] != true
        || !matches!(policy["external_base"].as_i64(), Some(10000 | 20000))
        || policy["ordinal_start"] != 0
        || policy["gaussian_cache"] != "empty"
        || policy["reset_point"] != RESET
    {
        return Err("unsupported entity laboratory policy".into());
    }
    let evidence = array(profile, "evidence")?;
    if evidence.is_empty()
        || !evidence
            .iter()
            .all(|hash| hash.as_str().is_some_and(sha_text))
    {
        return Err("missing oracle evidence identity".into());
    }
    environment(research, &profile["environment"])?;
    exact(&profile["columns"], &["145,215", "145,226"])?;
    for column in object(profile, "columns")?.values() {
        exact(column, &["heights", "top_filled_segment"])?;
        chunk::validate_column(&column["heights"], &column["top_filled_segment"])?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn fixture(research: &Path) -> Value {
    let dir = research.join("stage3-evidence");
    std::fs::create_dir_all(&dir).unwrap();
    let order: Vec<_> = (138..=152)
        .flat_map(|x| (213..=227).map(move |z| [x, z]))
        .collect();
    let samples: Vec<_> = order.iter().map(|chunk| json!({"chunk":chunk})).collect();
    std::fs::write(
        dir.join("manifest.json"),
        json!({"samples":samples}).to_string(),
    )
    .unwrap();
    let mut env = fixed_environment();
    env["order"] = json!(order);
    for field in [
        "retained_history",
        "collision_policy",
        "existing_entity_rng",
    ] {
        env[field] = json!("fixture");
    }
    let column = json!({"heights":vec![64;256],"top_filled_segment":64});
    json!({
        "schema":"mwr-arithmetic-profile-v1","source":{"authority":AUTHORITY,"sha256":"a".repeat(64)},
        "agent":{"entity_policy":{"lab":true,"external_base":10000,"ordinal_start":0,"gaussian_cache":"empty",
        "reset_point":RESET,"coverage":"fixture"},"audit_policy":"fixture","source_sha256":"b".repeat(64),"jar_sha256":"c".repeat(64)},
        "columns":{"145,215":column,"145,226":column},"environment":env,"evidence":["d".repeat(64)],
        "reference":{},"dependencies":[],"artifacts":[],"engine":"fixture"
    })
}

#[cfg(test)]
mod tests;
