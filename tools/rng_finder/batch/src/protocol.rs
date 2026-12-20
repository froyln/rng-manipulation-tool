use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

type InputError = (Option<String>, String);

const COMMON_LIMITS: &[(&str, i64, i64)] = &[
    ("x", -29_000_000, 29_000_000),
    ("z", -29_000_000, 29_000_000),
    ("radius", 0, 128),
    ("view", 3, 32),
    ("skip", 0, 1_000_000),
    ("max_clearance", 0, 1_000_000),
];
const MOB_LIMITS: &[(&str, i64, i64)] = &[
    ("bound", 16, 256),
    ("players_min", 1, 100),
    ("players_max", 1, 100),
];
const FORTUNE_LIMITS: &[(&str, i64, i64)] =
    &[("level", 0, 3), ("target", 1, 32), ("advances", 0, 1000)];
const MOB_KEYS: &[&str] = &[
    "seed",
    "mob",
    "x",
    "z",
    "radius",
    "bound",
    "view",
    "players_min",
    "players_max",
];
const FORTUNE_KEYS: &[&str] = &[
    "seed", "ore", "level", "target", "x", "z", "radius", "advances", "view",
];

fn field(key: &str, message: impl Into<String>) -> InputError {
    (Some(key.into()), message.into())
}

fn python_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

static DECIMAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Nd}$").unwrap());
static INTEGER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]?\d(?:_?\d)*$").unwrap());
static CLEANUP_SEED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A-?(?:0|[1-9][0-9]*)\z").unwrap());

fn decimal(c: char) -> i64 {
    if let Some(digit) = c.to_digit(10) {
        return i64::from(digit);
    }
    // Unicode decimal digit sets store values 0–9 in consecutive code points.
    let offset = (0..c as u32)
        .rev()
        .map_while(char::from_u32)
        .take_while(|c| DECIMAL.is_match(c.encode_utf8(&mut [0; 4])))
        .count();
    (offset % 10) as i64
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(value) => Some(i64::from(*value)),
        Value::Number(value) => value.as_i64().or_else(|| value.as_f64().map(|n| n as i64)),
        Value::String(value) => {
            let value = value.trim();
            if !INTEGER.is_match(value) {
                return None;
            }
            let digits = value.chars().filter(|c| !matches!(c, '+' | '-' | '_'));
            let amount = digits.fold(0_i64, |n, digit| {
                n.saturating_mul(10).saturating_add(decimal(digit))
            });
            Some(if value.starts_with('-') {
                -amount
            } else {
                amount
            })
        }
        _ => None,
    }
}

pub fn domain() -> Value {
    json!({"version":"1.12.2","generator":"DEFAULT","dimension":"Overworld","generator_options":"","structures":true})
}

pub fn validate(mode: &str, values: &Value) -> Result<Value, InputError> {
    let (key, choices, choice_error, mode_limits) = match mode {
        "Mob" => (
            "mob",
            &[
                "witch", "creeper", "skeleton", "zombie", "spider", "enderman", "slime",
            ][..],
            "Choose a supported mob.",
            MOB_LIMITS,
        ),
        "Fortune" => (
            "ore",
            &["diamond", "coal", "emerald", "quartz", "lapis", "redstone"][..],
            "Choose a supported ore.",
            FORTUNE_LIMITS,
        ),
        "Iron" => ("", &[][..], "", &[][..]),
        "Gold" => (
            "successes",
            &["1/3", "2/3", "3/3"][..],
            "Choose 1/3, 2/3 or 3/3 passing checks.",
            &[("difficulty", 1, 3), ("advances", 0, 1000)][..],
        ),
        _ => return Err((None, "Choose Mob, Fortune, Iron or Gold.".into())),
    };
    let mut values = values
        .as_object()
        .cloned()
        .ok_or_else(|| (None, "Provide search settings as an object.".into()))?;
    let seed = values
        .get("seed")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_matches(python_space);
    if seed.is_empty() || seed.contains(['\n', '\r']) {
        return Err(field("seed", "Enter a world creation seed on one line."));
    }
    values.insert("seed".into(), json!(seed));
    if !choices.is_empty()
        && !values
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| choices.contains(&value))
    {
        return Err(field(key, choice_error));
    }

    if mode == "Gold" {
        if values.get("exact").is_some_and(|v| !v.is_boolean()) {
            return Err((None, "Trace mode must be true or false.".into()));
        }
        if values.get("exact") != Some(&Value::Bool(true)) {
            values.insert("advances".into(), json!("0"));
        }
    }
    values
        .entry("max_clearance")
        .or_insert_with(|| json!("1000"));
    values.entry("skip").or_insert_with(|| json!("0"));
    for &(key, low, high) in COMMON_LIMITS.iter().chain(mode_limits) {
        let number = values
            .get(key)
            .and_then(integer)
            .ok_or_else(|| field(key, format!("{key}: enter a whole number.")))?;
        if !(low..=high).contains(&number) {
            return Err(field(key, format!("{key} must be {low}–{high}.")));
        }
        values.insert(key.into(), json!(number.to_string()));
    }
    if mode == "Mob" {
        let invalid_bound = integer(&values["bound"]).unwrap() % 16 != 0;
        let invalid_players = integer(&values["players_min"]) > integer(&values["players_max"]);
        if invalid_bound || invalid_players {
            return Err(field(
                if invalid_bound {
                    "bound"
                } else {
                    "players_min"
                },
                "Y bound must be a multiple of 16; minimum players must not exceed maximum.",
            ));
        }
    }
    Ok(Value::Object(values))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

pub fn validate_cleanup(values: &Value) -> Result<(), InputError> {
    if !values["seed"]
        .as_str()
        .is_some_and(|seed| CLEANUP_SEED.is_match(seed) && seed.parse::<i64>().is_ok())
    {
        return Err(field(
            "seed",
            "Enter a numeric world seed from −9223372036854775808 to 9223372036854775807.",
        ));
    }
    for (key, expected) in domain().as_object().unwrap() {
        if values.get(key).is_some_and(|actual| {
            actual != expected && !(key == "structures" && actual.as_f64() == Some(1.0))
        }) {
            return Err(field("seed", "Seed cleanup supports Java 1.12.2, default Overworld terrain, empty generator options and structures enabled."));
        }
    }
    if truthy(&values["mods"])
        || values
            .get("history")
            .is_some_and(|history| history != "fresh" && history != "unknown")
    {
        return Err(field("seed", "Modified generation or unknown edits cannot be reconstructed from a seed. Use a saved-block inspection."));
    }
    Ok(())
}

#[cfg(test)]
pub fn fingerprint(mode: &str, values: &Value) -> crate::Result<String> {
    fingerprint_for(mode, values, None)
}

pub fn fingerprint_for(
    mode: &str,
    values: &Value,
    registered: Option<&str>,
) -> crate::Result<String> {
    let keys = match mode {
        "Mob" => MOB_KEYS,
        "Iron" => &["seed", "x", "z", "radius", "view", "world"],
        "Gold" => &[
            "seed",
            "difficulty",
            "x",
            "z",
            "radius",
            "advances",
            "view",
            "exact",
            "successes",
            "world",
        ],
        _ => FORTUNE_KEYS,
    };
    let mut settings = Map::new();
    for &key in keys {
        settings.insert(key.into(), values.get(key).cloned().unwrap_or(json!("")));
    }
    if mode != "Mob" {
        settings.insert("mode".into(), json!(mode));
    }
    if matches!(mode, "Iron" | "Gold") {
        for (key, default) in domain().as_object().unwrap() {
            settings.insert(key.clone(), values.get(key).unwrap_or(default).clone());
        }
        settings.insert(
            "history".into(),
            values.get("history").cloned().unwrap_or(json!("unknown")),
        );
        settings.insert(
            "mods".into(),
            values.get("mods").cloned().unwrap_or(json!("")),
        );
        settings.insert(
            "populated_binding".into(),
            Value::String(match registered {
                Some(pin) => pin.to_owned(),
                None => crate::populated_plan::fingerprint(crate::tool_dir())?,
            }),
        );
        if mode == "Iron" {
            settings.insert("random_tick_speed".into(), json!(3));
        }
    }
    settings.insert(
        "max_clearance".into(),
        json!(integer(&values["max_clearance"])
            .unwrap_or(1000)
            .to_string()),
    );
    let encoded = crate::populated::canonical_json(&Value::Object(settings), true);
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

const REQUIREMENTS: &[&str] = &[
    "Mob roof",
    "Roof ",
    "Villager design:",
    "Water transport:",
    "RNG RED REPLACEMENTS:",
    "RNG cleanup markers were not",
    "Startup:",
    "Start interaction:",
    "Nether portal",
    "Required ",
    "Clear ",
    "Height control",
    "Placement:",
    "Leave the single AFK lever",
    "Suggested Nether portal search center:",
    "Slime variant:",
    "Start lever:",
    "Original grid portal strip:",
    "Modeled output estimate:",
    "Terrain clearance required:",
    "Terrain removal overlay:",
    "Terrain_Clearance subregions",
];
static POSITION_LABELS: LazyLock<[(&str, Regex); 5]> = LazyLock::new(|| {
    [
        ("Placement minimum", r"(?m)^(?:Litematic placement origin|Combined schematic minimum corner):\s*([^\n]+)"),
        ("Player / AFK", r"(?m)^(?:Suggested mining/player position|Suggested player position|Player position):\s*([^\n]+)"),
        ("Start platform", r"control platform at\s*([^\n]+)"),
        ("Village center", r"(?m)^Suggested village center:\s*([^\n]+)"),
        ("First golem spawn", r"(?m)^Modeled first golem spawn block:\s*([^\n]+)"),
    ].map(|(label, pattern)| (label, Regex::new(pattern).unwrap()))
});
static XYZ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?),\s*(-?\d+(?:\.\d+)?)").unwrap()
});
static REGION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Mansion region:\s*(-?\d+),\s*(-?\d+)").unwrap());
static INDEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Terrain candidate index: (\d+)").unwrap());

pub fn summary(plan: &str) -> Value {
    let anchored = plan.contains("Grid type: bullet hopper anchored");
    let coordinates: Vec<_> = POSITION_LABELS
        .iter()
        .filter_map(|(label, pattern)| {
            if *label == "Start platform" && !anchored {
                return None;
            }
            let matched = pattern.captures(plan)?;
            let xyz = XYZ.captures(matched.get(1)?.as_str())?;
            Some(json!({"label": label, "xyz": [&xyz[1], &xyz[2], &xyz[3]]}))
        })
        .collect();
    let region = REGION
        .captures(plan)
        .map(|region| vec![region[1].to_owned(), region[2].to_owned()])
        .unwrap_or_default();
    let index = INDEX
        .captures(plan)
        .and_then(|index| integer(&json!(&index[1])))
        .unwrap_or(0);
    let requirements: Vec<_> = plan
        .split([
            '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
        ])
        .filter(|line| REQUIREMENTS.iter().any(|prefix| line.starts_with(prefix)))
        .collect();
    json!({"coordinates": coordinates, "region": region, "index": index, "requirements": requirements})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_match_python_for_normalized_settings() {
        let common = json!({"seed": " café🐈\x7f ", "x": " -0 ", "z": "+001_000", "radius": "0",
                            "view": "10", "max_clearance": "010"});
        for (mode, settings, expected) in [
            (
                "Mob",
                json!({"mob": "witch", "bound": "64", "players_min": "1", "players_max": "2"}),
                "13212551c0268aff2008d875ca8752ee3559b9e1d65fdb016810199510315b20",
            ),
            (
                "Fortune",
                json!({"ore": "lapis", "level": "3", "target": "6", "advances": "10"}),
                "c311e68144d784b6a867fb2e90eab776843c870d12d24faefd3cd6f2498c29f0",
            ),
        ] {
            let mut values = common.as_object().unwrap().clone();
            values.extend(settings.as_object().unwrap().clone());
            let validated = validate(mode, &Value::Object(values)).unwrap();
            assert_eq!(validated["x"], "0");
            assert_eq!(validated["z"], "1000");
            assert_eq!(validated["skip"], "0");
            assert_eq!(fingerprint(mode, &validated).unwrap(), expected);
        }
    }

    #[test]
    fn iron_and_gold_fingerprints_match_python() {
        let common = json!({"seed": " -9223372036854775808 ", "x": " -0 ", "z": "+001_000",
                            "radius": "0", "view": "10", "max_clearance": "010",
                            "difficulty": "03", "successes": "2/3", "advances": "999"});
        // Standalone candidate_batch.fingerprint fixtures after desktop_worker.validate.
        for (mode, settings, expected) in [
            (
                "Iron",
                json!({}),
                "dea8546b5ea1c0ac4e27a769dc335000732826567080e68a2ef3e6dccbb39c1e",
            ),
            (
                "Iron",
                json!({"world": "/tmp/café🐈\x7f", "structures": 1.0, "mods": 0, "history": "fresh"}),
                "a82b4b4c10f31f4340752fb2109bc5dcfafbb1bcea3aee523d84558aa71fc3fc",
            ),
            (
                "Gold",
                json!({}),
                "9c9837521e114f269983e5539ce6db00ef185f8096dc86b2dc63d3e8e44b8c5b",
            ),
            (
                "Gold",
                json!({"exact": false}),
                "f0b32e3a531990678f0f906dc3dca5ef811ebb05cf686acac3d0e1ab3afcd681",
            ),
            (
                "Gold",
                json!({"exact": true, "mods": [], "structures": 1}),
                "e06b4f6932094e493681586fe1c33c33bb7962017286a59c9a331b3726a89df4",
            ),
            (
                "Gold",
                json!({"exact": true, "mods": {"β": [1e-5, 1e16], "a": "ꙮ"}}),
                "4b3706c64a2ee2c5e33239bd3e005e67b4779cf032a5f1fe31adcab392dde230",
            ),
        ] {
            let mut values = common.as_object().unwrap().clone();
            values.extend(settings.as_object().unwrap().clone());
            let validated = validate(mode, &Value::Object(values)).unwrap();
            assert_eq!(
                fingerprint(mode, &validated).unwrap(),
                expected,
                "{validated}"
            );
        }
    }

    #[test]
    fn validates_gold_controls_before_cleanup_settings() {
        let mut values = json!({"seed":"text seed", "x":"0", "z":"0", "radius":"0", "view":"10",
                                "difficulty":"3", "successes":"4/3", "advances":"wrong", "exact":"false"});
        assert_eq!(
            validate("Gold", &values),
            Err(field("successes", "Choose 1/3, 2/3 or 3/3 passing checks."))
        );
        values["successes"] = json!("2/3");
        assert_eq!(
            validate("Gold", &values),
            Err((None, "Trace mode must be true or false.".into()))
        );
        values["exact"] = json!(true);
        assert_eq!(
            validate("Gold", &values),
            Err(field("advances", "advances: enter a whole number."))
        );
        values["exact"] = json!(false);
        let validated = validate("Gold", &values).unwrap();
        assert_eq!(validated["advances"], "0");
        assert_eq!(
            validate_cleanup(&validated),
            Err(field(
                "seed",
                "Enter a numeric world seed from −9223372036854775808 to 9223372036854775807."
            ))
        );
    }

    #[test]
    fn cleanup_matches_python_seed_and_generator_domain() {
        for seed in ["-9223372036854775808", "9223372036854775807", "-0", "0"] {
            assert_eq!(validate_cleanup(&json!({"seed":seed})), Ok(()));
        }
        for seed in [
            "+1",
            "01",
            "-00",
            "١",
            "9223372036854775808",
            "-9223372036854775809",
        ] {
            assert_eq!(
                validate_cleanup(&json!({"seed":seed})),
                Err(field(
                    "seed",
                    "Enter a numeric world seed from −9223372036854775808 to 9223372036854775807."
                ))
            );
        }
        for mods in [
            json!(null),
            json!(false),
            json!(0),
            json!(-0.0),
            json!(""),
            json!([]),
            json!({}),
        ] {
            assert_eq!(
                validate_cleanup(&json!({"seed":"1", "structures":1.0, "mods":mods})),
                Ok(())
            );
        }
        assert_eq!(
            validate_cleanup(&json!({"seed":"1", "structures":false, "mods":["forge"]})),
            Err(field("seed", "Seed cleanup supports Java 1.12.2, default Overworld terrain, empty generator options and structures enabled."))
        );
        for settings in [
            json!({"seed":"1", "mods":["forge"]}),
            json!({"seed":"1", "history":"edited"}),
        ] {
            assert_eq!(
                validate_cleanup(&settings),
                Err(field("seed", "Modified generation or unknown edits cannot be reconstructed from a seed. Use a saved-block inspection."))
            );
        }
    }

    #[test]
    fn validates_python_decimal_inputs_and_reports_fields_in_order() {
        let mut values = json!({"seed": "1", "x": "١_𝟘", "z": 3.8, "radius": "0", "view": "10",
                                "mob": "witch", "bound": "63", "players_min": "2", "players_max": "1"});
        assert_eq!(
            validate("Mob", &values).unwrap_err().0.as_deref(),
            Some("bound")
        );
        values["bound"] = json!("64");
        assert_eq!(
            validate("Mob", &values).unwrap_err().0.as_deref(),
            Some("players_min")
        );
        values["players_max"] = json!("3");
        let valid = validate("Mob", &values).unwrap();
        assert_eq!(valid["x"], "10");
        assert_eq!(valid["z"], "3");
        assert_eq!(valid["max_clearance"], "1000");
        values["view"] = json!("3_");
        assert_eq!(
            validate("Mob", &values),
            Err(field("view", "view: enter a whole number."))
        );
    }

    #[test]
    fn extracts_ordered_coordinates_and_preserves_requirement_lines() {
        let plan = "Grid type: bullet hopper anchored\r\n\
                    Litematic placement origin: -3, 4, 16\r\n\
                    Suggested player position: 1.5, 42, -2.25 trailing text\n\
                    Use the control platform at 2, 3, 4 to start\n\
                    Mansion region: -1, 2\nTerrain candidate index: 94\n\
                    Placement: anchor\u{2028}Terrain clearance required: 0 blocks…";
        assert_eq!(
            summary(plan),
            json!({
                "coordinates": [
                    {"label": "Placement minimum", "xyz": ["-3", "4", "16"]},
                    {"label": "Player / AFK", "xyz": ["1.5", "42", "-2.25"]},
                    {"label": "Start platform", "xyz": ["2", "3", "4"]}
                ],
                "region": ["-1", "2"], "index": 94,
                "requirements": ["Placement: anchor", "Terrain clearance required: 0 blocks…"]
            })
        );
        assert_eq!(
            summary("control platform at 2, 3, 4"),
            json!({
                "coordinates": [], "region": [], "index": 0, "requirements": []
            })
        );
    }
}
