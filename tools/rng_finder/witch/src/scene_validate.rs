//! Validate the explicitly supplied Java 1.12.2 Overworld scene profile.

use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

const MAX_INTERNAL_STATE: u64 = (1 << 48) - 1;
const WORLD_LIMIT: i64 = 30_000_000;
const CHUNK_LIMIT: i128 = 1_875_000;
const REQUIRED_SCENE_KEYS: &[&str] = &[
    "biomes",
    "blocks",
    "border",
    "category",
    "chunk_policy",
    "chunks",
    "collision",
    "columns",
    "difficulty",
    "dimension",
    "entity_policy",
    "global_state",
    "huts",
    "interpretation",
    "lighting",
    "living_support",
    "minecraft_version",
    "players",
    "population",
    "provenance",
    "reference",
    "runtime_policy",
    "scene_domain",
    "schema",
    "spawn",
    "species_lists",
    "thunder",
    "world_state",
];

/// Validate the scene structure and any facts required before the first engine query.
pub fn validate(scene: &Value) -> crate::Result<()> {
    if object(
        scene,
        REQUIRED_SCENE_KEYS,
        &["insertion_policy", "initialization"],
    )
    .is_none()
    {
        return Err(format!("Scene requires exactly: {}", REQUIRED_SCENE_KEYS.join(",")).into());
    }
    if scene["schema"] != "quad-explicit-scene-v1"
        || !one_of(
            &scene["interpretation"],
            &["declared_scene_model", "oracle_replay"],
        )
        || scene["reference"] != "MWR-REF-02"
    {
        return Err("Unsupported explicit experimental scene/interpretation/reference.".into());
    }
    if scene["minecraft_version"] != "1.12.2" || scene["dimension"].as_i64() != Some(0) {
        return Err("Only the explicit Java1.12.2 Overworld scene profile is supported.".into());
    }
    if !one_of(
        &scene["scene_domain"],
        &[
            "synthetic_property_fixture",
            "declared_vanilla_scene",
            "captured_oracle",
        ],
    ) || (scene["scene_domain"] == "captured_oracle"
        && scene["interpretation"] != "oracle_replay")
    {
        return Err("Declare scene domain; captured oracle data cannot be presented as prospective prediction.".into());
    }
    if !nonempty_text(&scene["provenance"]) {
        return Err(
            "Declare scene provenance; oracle replay never validates prospective outcomes.".into(),
        );
    }
    if scene["runtime_policy"]
        != json!({
            "class_initialization": "complete_before_entry", "external_consumers": "none_during_invocation",
            "existing_entity_player_rng": "not_ticked", "population_update_lcg": "not_used_in_supported_prefix",
        })
    {
        return Err("Explicit initialized-class/no-external-consumer/unticked-entity/player/populated-only runtime policy required.".into());
    }
    for name in ["world_state", "global_state"] {
        if !internal_state(&scene[name]) {
            return Err(format!("Explicit internal48 state required: {name}").into());
        }
    }

    let chunk_error =
        "Supply1..225 unique ordered chunk pairs; a subset is a prefix fixture, not a full pass.";
    let chunks = scene["chunks"]
        .as_array()
        .filter(|chunks| (1..=225).contains(&chunks.len()))
        .ok_or(chunk_error)?;
    let ordered: Option<Vec<_>> = chunks.iter().map(chunk_pair).collect();
    let ordered = ordered.ok_or(chunk_error)?;
    let eligible: HashSet<_> = ordered.iter().copied().collect();
    if eligible.len() != ordered.len()
        || ordered
            .iter()
            .flatten()
            .any(|&value| !(-CHUNK_LIMIT..=CHUNK_LIMIT).contains(&value))
    {
        return Err(chunk_error.into());
    }
    let policy = &scene["chunk_policy"];
    if object(
        policy,
        &["order_origin", "loaded_and_sent", "counting_provenance"],
        &[],
    )
    .is_none()
        || !one_of(
            &policy["order_origin"],
            &["captured", "declared", "synthetic"],
        )
        || !nonempty_text(&policy["counting_provenance"])
    {
        return Err(
            "Explicit order origin, loaded/sent chunks and native chunk-count provenance required."
                .into(),
        );
    }
    let loaded_error = "Every declared eligible chunk must be explicitly loaded and sent.";
    let loaded = policy["loaded_and_sent"]
        .as_array()
        .filter(|chunks| chunks.len() <= 10_000)
        .ok_or(loaded_error)?;
    let loaded: Option<HashSet<_>> = loaded.iter().map(chunk_pair).collect();
    if !eligible.is_subset(&loaded.ok_or(loaded_error)?) {
        return Err(loaded_error.into());
    }

    if !one_of(
        &scene["difficulty"],
        &["PEACEFUL", "EASY", "NORMAL", "HARD"],
    ) || !scene["thunder"].is_boolean()
    {
        return Err("Explicit difficulty/thunder required.".into());
    }
    let category = &scene["category"];
    if object(
        category,
        &["flags", "counted_chunks", "initial_monsters"],
        &[],
    )
    .is_none()
    {
        return Err(
            "Explicit category flags, counted chunk total and initial monster count required."
                .into(),
        );
    }
    if !matches!(
        category["flags"].as_array().map(Vec::as_slice),
        Some([Value::Bool(_), Value::Bool(false), Value::Bool(false)])
    ) {
        return Err("Only hostile-only or disabled category profiles are supported; other categories are unavailable.".into());
    }
    if ["counted_chunks", "initial_monsters"].iter().any(|name| {
        !category[*name]
            .as_u64()
            .is_some_and(|value| value <= 100_000)
    }) {
        return Err("Invalid supplied native counted-chunk or monster count.".into());
    }

    if !scene["players"].as_array().is_some_and(|players| {
        players.iter().all(|player| {
            object(player, &["position", "spectator"], &[]).is_some()
                && player["spectator"].is_boolean()
                && player["position"].as_array().is_some_and(|pos| {
                    pos.len() == 3
                        && pos.iter().all(|value| {
                            value
                                .as_f64()
                                .is_some_and(|value| value.abs() <= WORLD_LIMIT as f64)
                        })
                })
        })
    }) {
        return Err("Players require explicit positions and spectator flags.".into());
    }
    bounded_vector::<3>(&scene["spawn"]).ok_or("Invalid spawn")?;
    let [x1, z1, x2, z2] = bounded_vector::<4>(&scene["border"]).ok_or("Invalid border")?;
    if x1 > x2 || z1 > z2 {
        return Err("Border minima exceed maxima.".into());
    }
    for name in [
        "population",
        "columns",
        "blocks",
        "biomes",
        "species_lists",
        "lighting",
        "collision",
        "living_support",
    ] {
        if !scene[name]
            .as_object()
            .is_some_and(|map| map.len() <= 100_000)
        {
            return Err(format!("Explicit finite scene map required: {name}").into());
        }
    }
    for [x, z] in ordered {
        if scene["population"][format!("{x},{z}")] != Value::Bool(true) {
            return Err("All declared chunks require explicit populated=true evidence; no base-generation fallback.".into());
        }
    }

    let huts = scene["huts"]
        .as_array()
        .filter(|huts| huts.len() <= 4)
        .ok_or("Supply actual oriented hut boxes (maximum4).")?;
    for hut in huts {
        if object(hut, &["box", "facing", "list_id", "provenance"], &[]).is_none()
            || !one_of(&hut["facing"], &["north", "south", "east", "west"])
            || !nonempty_text(&hut["provenance"])
            || identity(&hut["list_id"]).is_none()
        {
            return Err("Huts require box, facing, spawn-list identity and provenance.".into());
        }
        let box_error = "Invalid actual hut box.";
        let [x1, y1, z1, x2, y2, z2] = bounded_vector::<6>(&hut["box"]).ok_or(box_error)?;
        if x1 > x2 || z1 > z2 || y1 > y2 || y1 < 0 || y2 > 255 {
            return Err(box_error.into());
        }
    }

    validate_entity_policy(&scene["entity_policy"])?;
    let species_lists = scene["species_lists"]
        .as_object()
        .expect("scene maps already validated");
    validate_species_lists(species_lists)?;
    if scene["scene_domain"] != "synthetic_property_fixture" {
        for hut in huts {
            let id = identity(&hut["list_id"]).expect("hut list identifier already validated");
            let entries = species_lists
                .get(id)
                .and_then(Value::as_array)
                .map(Vec::as_slice);
            if !matches!(entries, Some([entry]) if entry["species"] == "Witch" && entry["weight"].as_u64() == Some(1))
            {
                return Err("Native hut lists require the singleton Witch weight1; abstract alternatives must be labeled synthetic.".into());
            }
        }
    }
    if scene["biomes"]
        .as_object()
        .expect("scene maps already validated")
        .values()
        .any(|value| identity(value).is_none())
    {
        return Err("Biome positions require explicit stable spawn-list identities.".into());
    }
    Ok(())
}

fn validate_entity_policy(policy: &Value) -> crate::Result<()> {
    let error = "Declare entity constructor RNG assignment and Gaussian cache policy.";
    if object(
        policy,
        &["assignment", "states", "gaussian_cache"],
        &["strict_math", "attribute_uuid", "subclass_attribute_uuid"],
    )
    .is_none()
        || !one_of(
            &policy["assignment"],
            &["declared_constructor_states", "unavailable"],
        )
    {
        return Err(error.into());
    }
    let cache = policy["gaussian_cache"].as_str().ok_or(error)?;
    let cache = if matches!(cache, "empty" | "unknown") {
        None
    } else if cache.len() == 16
        && cache
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Some(u64::from_str_radix(cache, 16)?)
    } else {
        return Err(error.into());
    };
    let states = policy["states"]
        .as_array()
        .filter(|states| states.len() <= 3000)
        .ok_or(error)?;
    if states.iter().any(|state| !internal_state(state)) {
        return Err("Invalid entity internal48 states.".into());
    }
    if policy
        .get("strict_math")
        .is_some_and(|value| !one_of(value, &["unavailable", "pinned_jdk8", "pinned_jdk8u514"]))
        || policy.get("attribute_uuid").is_some_and(|value| {
            !one_of(
                value,
                &["unavailable", "fresh_follow_range_noninterference"],
            )
        })
    {
        return Err("Unsupported Gaussian precision or separate UUID owner policy.".into());
    }
    if cache.is_some_and(|bits| !f64::from_bits(bits).is_finite()) {
        return Err("Gaussian cache must be finite binary64 bits.".into());
    }
    Ok(())
}

fn validate_species_lists(lists: &Map<String, Value>) -> crate::Result<()> {
    let mut identities = HashMap::new();
    for (key, entries) in lists {
        let error = "Invalid species list identity.";
        if !identity_text(key) {
            return Err(error.into());
        }
        let entries = entries
            .as_array()
            .filter(|entries| entries.len() <= 100)
            .ok_or(error)?;
        let mut seen = HashSet::new();
        let mut total = 0_u128;
        for entry in entries {
            let error = "Lists require stable unique entry identities/species and positive integer weights.";
            if object(entry, &["id", "species", "weight"], &[]).is_none() {
                return Err(error.into());
            }
            let id = identity(&entry["id"]).ok_or(error)?;
            let species = identity(&entry["species"]).ok_or(error)?;
            let weight = entry["weight"]
                .as_u64()
                .filter(|&weight| weight > 0)
                .ok_or(error)?;
            if !seen.insert(id) {
                return Err(error.into());
            }
            total += u128::from(weight);
            let description = (species, weight);
            if identities
                .insert(id, description)
                .is_some_and(|previous| previous != description)
            {
                return Err(
                    "A stable spawn-entry identity cannot change class or weight between lists."
                        .into(),
                );
            }
        }
        if total > i32::MAX as u128 {
            return Err("Species weight overflow.".into());
        }
    }
    Ok(())
}

fn object<'a>(
    value: &'a Value,
    required: &[&str],
    optional: &[&str],
) -> Option<&'a Map<String, Value>> {
    value.as_object().filter(|map| {
        required.iter().all(|key| map.contains_key(*key))
            && map
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    })
}

fn one_of(value: &Value, options: &[&str]) -> bool {
    value.as_str().is_some_and(|value| options.contains(&value))
}

fn nonempty_text(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        !text
            .trim_matches(|ch: char| ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch))
            .is_empty()
    })
}

fn internal_state(value: &Value) -> bool {
    value.as_str().is_some_and(|value| {
        value == "0"
            || (!value.starts_with('0')
                && value.len() <= 15
                && value.bytes().all(|byte| byte.is_ascii_digit())
                && value
                    .parse::<u64>()
                    .is_ok_and(|value| value <= MAX_INTERNAL_STATE))
    })
}

fn chunk_pair(value: &Value) -> Option<[i128; 2]> {
    let [x, z] = value.as_array()?.as_slice() else {
        return None;
    };
    let integer = |value: &Value| {
        value
            .as_i64()
            .map(i128::from)
            .or_else(|| value.as_u64().map(i128::from))
    };
    Some([integer(x)?, integer(z)?])
}

fn bounded_vector<const N: usize>(value: &Value) -> Option<[i64; N]> {
    let values: &[Value; N] = value.as_array()?.as_slice().try_into().ok()?;
    let mut result = [0; N];
    for (value, output) in values.iter().zip(&mut result) {
        *output = value
            .as_i64()
            .filter(|value| (-WORLD_LIMIT..=WORLD_LIMIT).contains(value))?;
    }
    Some(result)
}

fn identity(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| identity_text(value))
}

fn identity_text(value: &str) -> bool {
    (1..=80).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Value {
        json!({
            "schema": "quad-explicit-scene-v1", "minecraft_version": "1.12.2", "dimension": 0,
            "interpretation": "declared_scene_model", "scene_domain": "declared_vanilla_scene",
            "reference": "MWR-REF-02", "provenance": "synthetic test input", "runtime_policy": {
                "class_initialization": "complete_before_entry", "external_consumers": "none_during_invocation",
                "existing_entity_player_rng": "not_ticked", "population_update_lcg": "not_used_in_supported_prefix",
            },
            "world_state": "0", "global_state": "281474976710655",
            "entity_policy": { "assignment": "declared_constructor_states", "states": ["42"], "gaussian_cache": "empty" },
            "chunks": [[-1,0]], "chunk_policy": {
                "order_origin": "declared", "loaded_and_sent": [[-1,0],[0,0],[0,0]], "counting_provenance": "test",
            },
            "category": { "flags": [true,false,false], "counted_chunks": 1, "initial_monsters": 0 },
            "players": [{ "position": [-0.5,64,0], "spectator": false }],
            "spawn": [0,64,0], "border": [-30000000,-30000000,30000000,30000000],
            "difficulty": "HARD", "thunder": false, "population": { "-1,0": true },
            "huts": [{ "box": [-10,64,0,-3,70,7], "facing": "north", "list_id": "hut", "provenance": "test" }],
            "columns": {}, "blocks": {}, "biomes": { "0,64,0": "swamp" },
            "species_lists": { "hut": [{ "id": "hut_witch", "species": "Witch", "weight": 1 }] },
            "lighting": {}, "collision": {}, "living_support": {},
        })
    }

    #[test]
    fn accepts_explicit_profiles_and_optional_query_facts() {
        let mut scene = scene();
        validate(&scene).unwrap();
        scene["initialization"] = json!({ "optional facts are checked only when queried": false });
        scene["insertion_policy"] = Value::Null;
        scene["scene_domain"] = json!("captured_oracle");
        scene["interpretation"] = json!("oracle_replay");
        scene["entity_policy"]["gaussian_cache"] = json!("8000000000000000");
        scene["entity_policy"]["strict_math"] = json!("pinned_jdk8u514");
        scene["category"]["flags"] = json!([false, false, false]);
        validate(&scene).unwrap();
        scene["scene_domain"] = json!("synthetic_property_fixture");
        scene["species_lists"]["hut"][0]["species"] = json!("Creeper");
        validate(&scene).unwrap();
    }

    #[test]
    fn rejects_incomplete_and_ill_typed_scene_facts() {
        let cases = [
            ("/dimension", json!(false), "Only the explicit Java1.12.2 Overworld scene profile is supported."),
            ("/scene_domain", json!("captured_oracle"), "Declare scene domain; captured oracle data cannot be presented as prospective prediction."),
            ("/provenance", json!(" \u{1c}"), "Declare scene provenance; oracle replay never validates prospective outcomes."),
            ("/world_state", json!("01"), "Explicit internal48 state required: world_state"),
            ("/global_state", json!("281474976710656"), "Explicit internal48 state required: global_state"),
            ("/chunks", json!([[0,0],[0,0]]), "Supply1..225 unique ordered chunk pairs; a subset is a prefix fixture, not a full pass."),
            ("/chunk_policy/loaded_and_sent", json!([[0,0],[-1.0,0]]), "Every declared eligible chunk must be explicitly loaded and sent."),
            ("/category/flags", json!([1,false,false]), "Only hostile-only or disabled category profiles are supported; other categories are unavailable."),
            ("/category/counted_chunks", json!(100001), "Invalid supplied native counted-chunk or monster count."),
            ("/players/0/position/0", json!(30000000.1), "Players require explicit positions and spectator flags."),
            ("/spawn/0", json!(0.0), "Invalid spawn"),
            ("/border", json!([10,0,0,0]), "Border minima exceed maxima."),
            ("/population/-1,0", json!(1), "All declared chunks require explicit populated=true evidence; no base-generation fallback."),
            ("/huts/0/box/4", json!(256), "Invalid actual hut box."),
            ("/entity_policy/gaussian_cache", json!("7ff8000000000000"), "Gaussian cache must be finite binary64 bits."),
            ("/entity_policy/states", json!([1]), "Invalid entity internal48 states."),
            ("/biomes/0,64,0", json!("swamp/native"), "Biome positions require explicit stable spawn-list identities."),
        ];
        for (path, replacement, expected) in cases {
            let mut scene = scene();
            *scene.pointer_mut(path).unwrap() = replacement;
            assert_eq!(
                validate(&scene).unwrap_err().to_string(),
                expected,
                "{path}"
            );
        }
        let mut scene = scene();
        scene["unknown"] = Value::Null;
        assert_eq!(
            validate(&scene).unwrap_err().to_string(),
            format!("Scene requires exactly: {}", REQUIRED_SCENE_KEYS.join(","))
        );
    }

    #[test]
    fn enforces_stable_species_identity_native_huts_and_weight_budget() {
        let mut scene = scene();
        scene["species_lists"]["swamp"] =
            json!([{ "id": "hut_witch", "species": "Witch", "weight": 1 }]);
        validate(&scene).unwrap();
        scene["species_lists"]["swamp"][0]["weight"] = json!(2);
        assert_eq!(
            validate(&scene).unwrap_err().to_string(),
            "A stable spawn-entry identity cannot change class or weight between lists."
        );
        scene["species_lists"]["swamp"] =
            json!([{ "id": "overflow", "species": "Creeper", "weight": 2147483648_u64 }]);
        assert_eq!(
            validate(&scene).unwrap_err().to_string(),
            "Species weight overflow."
        );
        scene["species_lists"]["swamp"] = json!([]);
        scene["species_lists"]["hut"][0]["weight"] = json!(2);
        assert_eq!(validate(&scene).unwrap_err().to_string(), "Native hut lists require the singleton Witch weight1; abstract alternatives must be labeled synthetic.");
    }
}
