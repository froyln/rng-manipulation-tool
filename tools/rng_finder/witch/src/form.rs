//! Apply desktop form fields and build declared Advanced Witch laboratory requests.

use crate::{
    arithmetic::read_json, java_random::JavaRandom, schedule, tool_dir,
    validate::normalize_csv_number, Result,
};
use serde_json::{json, Value};
use std::fs;

const WORLD_LIMIT: i64 = 30_000_000;
const COORDINATE_ERROR: &str = "Invalid finite coordinate list.";
const LAYER_ERROR: &str =
    "Layer feet need support/head clearance and separation>=3; use none for no platforms.";
const ENSEMBLE_PROVENANCE: &str = "User-selected equal-weight joint global-state trajectories from desktop form; not a representative or exact probability law.";
const RECORDED_PROVENANCE: &str = "Retrospective recorded no-hut LAB A/B reconstruction with an RNG-equivalent reset seed and supplied global/entity states; selected favorable example, not natural acquisition or a random probability sample.";

/// Apply the shared search and ensemble fields to a request. A null form leaves
/// the supplied request intact.
pub fn apply_form(request: &Value, values: &Value) -> Result<Value> {
    let mut request = request.clone();
    if values.is_null() {
        return Ok(request);
    }
    let center_error = "Reset center requires block X,Z within world bounds.";
    let center: [i64; 2] = coordinates(text(values, "quad_center")?).map_err(|_| center_error)?;
    let search = request
        .get_mut("search")
        .and_then(Value::as_object_mut)
        .ok_or("Declare seed, region, radius and inclusive raw advance_start/end.")?;
    search.insert("seed".into(), json!(text(values, "quad_seed")?));
    search.insert(
        "region".into(),
        json!(center.map(|value| value.div_euclid(1280))),
    );
    for (key, field) in [
        ("radius", "quad_radius"),
        ("advance_start", "quad_low"),
        ("advance_end", "quad_high"),
    ] {
        search.insert(key.into(), json!(integer(text(values, field)?)?));
    }
    request["global_states"] = json!(text(values, "advanced_globals")?
        .split(',')
        .map(trim)
        .collect::<Vec<_>>());
    request["ensemble_provenance"] = json!(ENSEMBLE_PROVENANCE);
    Ok(request)
}

/// Build a laboratory request from user-declared form inputs and the registered
/// example. The caller validates the registration and resulting request.
pub fn prepare(values: &Value) -> Result<Value> {
    if values["advanced_profile"] != "Controlled unticked laboratory" {
        return Err("Natural acquisition is unavailable: no terrain/structure/order/live-RNG recovery is implemented.".into());
    }
    let examples = tool_dir().join("examples");
    let mut template = read_json(&fs::read(examples.join("advanced-witch.json"))?)?;
    let [x, z, max_x, max_z, roof] = coordinates(text(values, "advanced_chamber")?)?;
    if x + 2 > max_x || z + 2 > max_z || !(4..=254).contains(&roof) {
        return Err("Chamber needs interior cells and roofY4..254.".into());
    }
    let player: [f64; 3] = text(values, "quad_afk")?
        .split(',')
        .map(finite_coordinate)
        .collect::<Result<Vec<_>>>()?
        .try_into()
        .map_err(|_| COORDINATE_ERROR)?;
    let spawn: [i64; 3] = coordinates(text(values, "advanced_spawn")?)?;
    if !(0.0..=255.0).contains(&player[1]) || !(0..=255).contains(&spawn[1]) {
        return Err("Player/spawn Y must be0..255.".into());
    }
    if values["advanced_biome"] != "Plains default515" {
        return Err("Only declared default Plains monster list515/Witch5 is available.".into());
    }
    let mut scene = template["scenes"][0].clone();
    scene["players"] = json!([{ "position": player, "spectator": false }]);
    scene["spawn"] = json!(spawn);
    scene["provenance"] = json!("Builder-controlled unticked laboratory: assumed prepared/populated chunks, opaque darkness, no outside consumers; not natural acquisition.");

    let (chunks, origin, provenance) = match text(values, "advanced_order")? {
        "Fresh Java8 inferred prefix" => {
            let px = (player[0] / 16.0).floor() as i32;
            let pz = (player[2] / 16.0).floor() as i32;
            let (chunks, _) =
                schedule::order(&json!({"player": [px,pz], "players": 1, "order": null}))?;
            let prefix = integer(text(values, "advanced_prefix")?)?;
            if !(1..=16).contains(&prefix) {
                return Err("Prefix length must be1..16.".into());
            }
            let chunks = chunks
                .into_iter()
                .take(prefix as usize)
                .map(|point| point.map(i64::from))
                .collect();
            (chunks, "synthetic", "Fresh Java8 capacity512/X-outer insertion inference; historical retained-set order unverified.")
        }
        "Declared ordered prefix" => {
            let chunks = text(values, "advanced_chunks")?
                .split(';')
                .map(coordinates)
                .collect::<Result<Vec<[i64; 2]>>>()?;
            (chunks, "declared", "User-declared ordered finite prefix; no independent history/acquisition validation.")
        }
        _ => return Err("Choose declared prefix or fresh Java8 inferred prefix.".into()),
    };
    if chunks.iter().any(|&[cx, cz]| {
        x > cx * 16 - 20 || cx * 16 + 35 > max_x || z > cz * 16 - 20 || cz * 16 + 35 > max_z
    }) {
        return Err(
            "Chamber must cover each sampled chunk plus the20-block maximum pack walk margin."
                .into(),
        );
    }
    let loaded: std::collections::BTreeSet<_> = chunks
        .iter()
        .flat_map(|&[x, z]| (-2..=2).flat_map(move |dx| (-2..=2).map(move |dz| [x + dx, z + dz])))
        .collect();
    let population: serde_json::Map<_, _> = loaded
        .iter()
        .map(|[x, z]| (format!("{x},{z}"), Value::Bool(true)))
        .collect();
    scene["chunks"] = json!(chunks);
    scene["chunk_policy"] = json!({
        "order_origin": origin, "loaded_and_sent": loaded,
        "counting_provenance": format!("{provenance} Counted footprint289 is a declared isolated-player laboratory assumption."),
    });
    scene["population"] = Value::Object(population);
    scene["category"] =
        json!({"flags": [true,false,false], "counted_chunks": 289, "initial_monsters": 0});
    scene["huts"] = Value::Array(huts(optional_text(values, "advanced_huts"))?);

    let controlled = match text(values, "advanced_entity")? {
        "Controlled fresh empty-cache" => true,
        "Unavailable" => false,
        _ => return Err("Choose an explicit entity RNG/cache assumption.".into()),
    };
    let base = integer(text(values, "advanced_entity_base")?)?;
    if !(0..=i64::MAX - 256).contains(&base) {
        return Err("Entity external base must be0..2^63-257.".into());
    }
    let states: Vec<_> = if controlled {
        (0..256)
            .map(|offset| JavaRandom::new(base + offset).0.to_string())
            .collect()
    } else {
        Vec::new()
    };
    let policy = &mut scene["entity_policy"];
    policy["assignment"] = json!(if controlled {
        "declared_constructor_states"
    } else {
        "unavailable"
    });
    policy["states"] = json!(states);
    policy["gaussian_cache"] = json!(if controlled { "empty" } else { "unknown" });

    let layers = text(values, "advanced_layers")?;
    if layers.chars().count() > 4096 || layers.split(';').count() > 4 {
        return Err("At most4 finite geometry alternatives,4096 layer-input characters.".into());
    }
    let difficulty = trim(optional_text(values, "advanced_local_difficulty"));
    let slime_seed = trim(optional_text(values, "advanced_slime_seed"));
    let mut scenes = Vec::new();
    let mut geometries = Vec::new();
    for raw in layers.split(';') {
        let feet = if trim(raw).eq_ignore_ascii_case("none") {
            Vec::new()
        } else {
            raw.split(',')
                .map(bounded_coordinate)
                .collect::<Result<Vec<_>>>()?
        };
        let mut sorted = feet.clone();
        sorted.sort_unstable();
        if feet.iter().any(|&y| y < 2 || y as f64 + 1.95 > roof as f64)
            || sorted.windows(2).any(|pair| pair[1] - pair[0] < 3)
        {
            return Err(LAYER_ERROR.into());
        }
        let walls = [
            [x, 0, z, max_x, 0, max_z],
            [x, roof, z, max_x, roof, max_z],
            [x, 1, z, x, roof - 1, max_z],
            [max_x, 1, z, max_x, roof - 1, max_z],
            [x + 1, 1, z, max_x - 1, roof - 1, z],
            [x + 1, 1, max_z, max_x - 1, roof - 1, max_z],
        ];
        let mut cuboids: Vec<_> = walls
            .into_iter()
            .map(|bounds| json!({"box": bounds, "material": "bedrock"}))
            .collect();
        cuboids.extend(
            feet.into_iter()
                .map(|y| json!({"box": [x+1,y-1,z+1,max_x-1,y-1,max_z-1],"material": "stone"})),
        );
        let mut geometry = json!({
            "bounds": [x,0,z,max_x,255,max_z], "chamber": [x,0,z,max_x,roof,max_z],
            "cuboids": cuboids, "entity_boxes": [], "outside_list": "general",
            "provenance": "Builder opaque-cube laboratory profile; assumed darkness and empty initial entity registry, not measured physical acquisition.",
        });
        if !difficulty.is_empty() {
            let halloween =
                match values["advanced_halloween"].as_str() {
                    Some("false") => false,
                    Some("true") => true,
                    _ => return Err(
                        "Declare Halloween as false or true; it is not inferred from game time."
                            .into(),
                    ),
                };
            let difficulty = normalize_csv_number(difficulty)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|number| number.is_finite())
                .ok_or(
                    "Initialization requires explicit difficulty0..1 and boolean Halloween state.",
                )?;
            geometry["initialization"] =
                json!({"clamped_additional_difficulty": difficulty, "halloween": halloween});
        }
        if !slime_seed.is_empty() {
            geometry["slime_context"] =
                json!({"world_seed": slime_seed, "terrain": "DEFAULT", "biome": "plains"});
        }
        scenes.push(scene.clone());
        geometries.push(geometry);
    }
    template["scenes"] = Value::Array(scenes);
    template["geometries"] = Value::Array(geometries);
    let mut result = apply_form(&template, values)?;
    let example = read_json(&fs::read(
        examples.join("advanced-witch-general-positive-form.json"),
    )?)?;
    if difficulty.is_empty()
        && slime_seed.is_empty()
        && example.as_object().is_some_and(|example| {
            example
                .iter()
                .all(|(key, value)| values.get(key) == Some(value))
        })
    {
        result["ensemble_provenance"] = json!(RECORDED_PROVENANCE);
    }
    Ok(result)
}

fn text<'a>(values: &'a Value, key: &str) -> Result<&'a str> {
    values[key]
        .as_str()
        .ok_or_else(|| format!("Expected text input: {key}").into())
}

fn optional_text<'a>(values: &'a Value, key: &str) -> &'a str {
    values[key].as_str().unwrap_or_default()
}

fn trim(value: &str) -> &str {
    value.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '\x1c'..='\x1f'))
}

fn integer(value: &str) -> Result<i64> {
    Ok(normalize_csv_number(value)
        .ok_or("Invalid integer input.")?
        .parse()?)
}

fn bounded_coordinate(value: &str) -> Result<i64> {
    let value = integer(value).map_err(|_| COORDINATE_ERROR)?;
    if !(-WORLD_LIMIT..=WORLD_LIMIT).contains(&value) {
        return Err(COORDINATE_ERROR.into());
    }
    Ok(value)
}

fn finite_coordinate(value: &str) -> Result<f64> {
    normalize_csv_number(value)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.abs() <= WORLD_LIMIT as f64)
        .ok_or_else(|| COORDINATE_ERROR.into())
}

fn coordinates<const N: usize>(raw: &str) -> Result<[i64; N]> {
    raw.split(',')
        .map(bounded_coordinate)
        .collect::<Result<Vec<_>>>()?
        .try_into()
        .map_err(|_| COORDINATE_ERROR.into())
}

fn huts(raw: &str) -> Result<Vec<Value>> {
    if raw.chars().count() > 4096 {
        return Err("At most4096 hut-input characters.".into());
    }
    raw.split(['|','\n','\r','\x0b','\x0c','\x1c','\x1d','\x1e','\u{85}','\u{2028}','\u{2029}'])
        .map(trim).filter(|line| !line.is_empty()).map(|line| {
            let (bounds, facing) = line.split_once(';').filter(|(_, facing)| !facing.contains(';'))
                .ok_or("Huts require box, facing, spawn-list identity and provenance.")?;
            Ok(json!({"box": coordinates::<6>(bounds)?, "facing": trim(facing), "list_id": "witch",
                "provenance": "Explicit user-declared synthetic hut component; no natural discovery."}))
        }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(name: &str) -> Value {
        read_json(&fs::read(tool_dir().join("examples").join(name)).unwrap()).unwrap()
    }

    #[test]
    fn applies_shared_fields_without_mutating_the_request() {
        let request = example("advanced-witch.json");
        assert_eq!(apply_form(&request, &Value::Null).unwrap(), request);
        let mut values = example("advanced-witch-form.json");
        values["quad_center"] = json!(" -1 , -١_٢٨١ ");
        values["quad_seed"] = json!("-123");
        values["advanced_globals"] = json!(" 0 , 1 ");
        let output = apply_form(&request, &values).unwrap();
        assert_eq!(request["search"]["region"], json!([0, 0]));
        assert_eq!(
            output["search"],
            json!({"seed":"-123", "region":[-1,-2], "radius":0, "advance_start":0, "advance_end":15})
        );
        assert_eq!(output["global_states"], json!(["0", "1"]));
        assert_eq!(output["ensemble_provenance"], ENSEMBLE_PROVENANCE);
    }

    #[test]
    fn preserves_the_recorded_ab_example_and_laboratory_geometry() {
        let values = example("advanced-witch-general-positive-form.json");
        let output = prepare(&values).unwrap();
        assert_eq!(output["ensemble_provenance"], RECORDED_PROVENANCE);
        assert_eq!(output["scenes"].as_array().unwrap().len(), 2);
        assert_eq!(output["scenes"][0], output["scenes"][1]);
        assert_eq!(output["scenes"][0]["chunks"], json!([[145, 215]]));
        assert_eq!(
            output["scenes"][0]["chunk_policy"]["loaded_and_sent"][0],
            json!([143, 213])
        );
        assert_eq!(
            output["scenes"][0]["entity_policy"]["states"][0],
            "25214882653"
        );
        assert_eq!(
            output["geometries"][0]["cuboids"].as_array().unwrap().len(),
            15
        );
        assert_eq!(
            output["geometries"][1]["cuboids"].as_array().unwrap().len(),
            6
        );
    }

    #[test]
    fn attaches_optional_facts_and_checks_geometry_inputs() {
        let mut values = example("advanced-witch-form.json");
        values["advanced_huts"] = json!("0,64,0,6,71,8;north|0,65,9,6,72,17;south");
        values["advanced_entity"] = json!("Unavailable");
        values["advanced_local_difficulty"] = json!("0.25");
        values["advanced_halloween"] = json!("true");
        values["advanced_slime_seed"] = json!(" -42 ");
        let output = prepare(&values).unwrap();
        assert_eq!(output["scenes"][0]["huts"].as_array().unwrap().len(), 2);
        assert_eq!(output["scenes"][0]["entity_policy"]["states"], json!([]));
        assert_eq!(
            output["scenes"][0]["entity_policy"]["gaussian_cache"],
            "unknown"
        );
        assert_eq!(
            output["geometries"][0]["initialization"],
            json!({"clamped_additional_difficulty": 0.25, "halloween": true})
        );
        assert_eq!(
            output["geometries"][0]["slime_context"],
            json!({"world_seed": "-42", "terrain": "DEFAULT", "biome": "plains"})
        );

        values["advanced_layers"] = json!("4,6");
        assert_eq!(prepare(&values).unwrap_err().to_string(), LAYER_ERROR);
        values["advanced_layers"] = json!("4");
        values["advanced_chamber"] = json!("-32,-32,48,48,3");
        assert_eq!(
            prepare(&values).unwrap_err().to_string(),
            "Chamber needs interior cells and roofY4..254."
        );
    }
}
