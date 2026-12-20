//! Validation for the bounded Quad Witch input schedule form.

use regex::Regex;
use serde_json::{json, value::RawValue, Value};
use std::{cmp::Ordering, collections::BTreeSet, sync::LazyLock};

type FieldError = (Option<String>, String);

const WORLD_BORDER: i64 = 30_000_000;
const CHUNK_BORDER: i64 = WORLD_BORDER / 16;
const ELIGIBLE_RADIUS: i64 = 7;
const ELIGIBLE_CHUNKS: usize = 225;
const CAPTURED_ORDER_ERROR: &str =
    "Supply a captured JSON array containing each of the225 eligible chunks exactly once.";

static DECIMAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\p{Nd}\z").unwrap());

fn field(key: &str, message: impl Into<String>) -> FieldError {
    (Some(key.into()), message.into())
}

fn python_trim(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\x1c'..='\x1f'))
}

fn integer(value: &str, key: &str, low: i64, high: i64) -> Result<i64, FieldError> {
    let trimmed = value.trim();
    trimmed
        .parse::<i64>()
        .ok()
        .filter(|number| (low..=high).contains(number) && number.to_string() == trimmed)
        .ok_or_else(|| field(key, format!("Enter an integer from {low} to {high}.")))
}

fn is_decimal(c: char) -> bool {
    c.is_ascii_digit() || (!c.is_ascii() && DECIMAL.is_match(c.encode_utf8(&mut [0; 4])))
}

fn decimal(c: char) -> char {
    if c.is_ascii_digit() {
        return c;
    }
    // Unicode decimal digits are assigned in consecutive sets of ten.
    let index = (0..c as u32)
        .rev()
        .map_while(char::from_u32)
        .take_while(|&previous| is_decimal(previous))
        .count();
    char::from(b'0' + (index % 10) as u8)
}

pub(crate) fn normalize_csv_number(value: &str) -> Option<String> {
    let value = python_trim(value);
    let mut normalized = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    let mut last_was_digit = false;
    while let Some(c) = chars.next() {
        if c == '_' {
            if !last_was_digit || !chars.peek().copied().is_some_and(is_decimal) {
                return None;
            }
            continue;
        }
        last_was_digit = is_decimal(c);
        normalized.push(if last_was_digit { decimal(c) } else { c });
    }
    Some(normalized)
}

/// Keep wide coordinates until geometric validation so oversized minima and
/// maxima fail at the same field and check as Python's arbitrary integers.
struct Coordinate(String);

impl Coordinate {
    fn parse(value: &str) -> Option<Self> {
        let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
        if digits.is_empty()
            || digits.len() > 4300
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
            || !value.parse::<f64>().ok()?.is_finite()
        {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        Some(Self(if digits.is_empty() {
            "0".to_owned()
        } else if value.starts_with('-') {
            format!("-{digits}")
        } else {
            digits.to_owned()
        }))
    }

    fn as_i64(&self) -> Option<i64> {
        self.0.parse().ok()
    }

    fn greater_than(&self, other: &Self) -> bool {
        let compare = |a: &str, b: &str| a.len().cmp(&b.len()).then_with(|| a.cmp(b));
        match (self.0.strip_prefix('-'), other.0.strip_prefix('-')) {
            (Some(a), Some(b)) => compare(a, b) == Ordering::Less,
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (None, None) => compare(&self.0, &other.0) == Ordering::Greater,
        }
    }
}

fn csv<T, const N: usize>(value: &str, parse: impl Fn(&str) -> Option<T>) -> Option<[T; N]> {
    value
        .split(',')
        .take(N + 1)
        .map(|item| parse(&normalize_csv_number(item)?))
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn coordinates<const N: usize>(key: &str, value: &str) -> Result<[Coordinate; N], FieldError> {
    csv(value, Coordinate::parse).ok_or_else(|| {
        field(
            key,
            format!("Enter {N} comma-separated finite numbers (integers)."),
        )
    })
}

pub fn retained_distance_possible(afk: [f64; 3], bounds: [i64; 6]) -> bool {
    // Native spawn X/Z use two binary32 operations. The Y coordinate is integral.
    let center = |block: i64| f64::from(block as f32 + 0.5_f32);
    for x in bounds[0]..=bounds[3] {
        for y in bounds[1]..=bounds[4] {
            for z in bounds[2]..=bounds[5] {
                let squared = (center(x) - afk[0]).powf(2.0)
                    + (y as f64 - afk[1]).powf(2.0)
                    + (center(z) - afk[2]).powf(2.0);
                if (576.0..=16384.0).contains(&squared) {
                    return true;
                }
            }
        }
    }
    false
}

fn captured_order(raw: &str, player: [i64; 2]) -> Option<Vec<[i64; 2]>> {
    if raw.chars().count() > 65_536 {
        return None;
    }
    let chunks: Vec<[&RawValue; 2]> = serde_json::from_str(raw).ok()?;
    if chunks.len() != ELIGIBLE_CHUNKS {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut order = Vec::with_capacity(ELIGIBLE_CHUNKS);
    for [x, z] in chunks {
        let chunk = [x.get().parse::<i64>().ok()?, z.get().parse::<i64>().ok()?];
        if chunk
            .iter()
            .zip(player)
            .any(|(actual, center)| actual.abs_diff(center) > ELIGIBLE_RADIUS as u64)
            || !seen.insert(chunk)
        {
            return None;
        }
        order.push(chunk);
    }
    Some(order)
}

fn hut_chunk(key: &str, parts: &[Coordinate; 2], player: [i64; 2]) -> Result<[i64; 2], FieldError> {
    let [x, z] = parts.each_ref().map(Coordinate::as_i64);
    x.zip(z)
        .map(|(x, z)| [x, z])
        .filter(|chunk| {
            chunk.iter().zip(player).all(|(coordinate, center)| {
                (-CHUNK_BORDER..=CHUNK_BORDER).contains(coordinate)
                    && coordinate.abs_diff(center) <= ELIGIBLE_RADIUS as u64
            })
        })
        .ok_or_else(|| {
            field(
                key,
                "Hut chunk must be in the AFK 15x15 eligible square and world range.",
            )
        })
}

fn hut_bounds(key: &str, parts: &[Coordinate; 6], chunk: [i64; 2]) -> Result<[i64; 6], FieldError> {
    let [min_x, min_y, min_z, max_x, max_y, max_z] = parts.each_ref().map(Coordinate::as_i64);
    if !min_y
        .zip(max_y)
        .is_some_and(|(min, max)| 0 <= min && min <= max && max <= 255)
        || parts[0].greater_than(&parts[3])
        || parts[2].greater_than(&parts[5])
    {
        return Err(field(
            key,
            "Box minima must not exceed maxima; Y must be0..255.",
        ));
    }
    let chunk_error = || {
        field(
            key,
            "Supply the actual terrain-adjusted hut box inside its declared chunk.",
        )
    };
    let (x, z) = (chunk[0] * 16, chunk[1] * 16);
    let x_range = x..x + 16;
    let z_range = z..z + 16;
    let bounds = [
        min_x
            .filter(|n| x_range.contains(n))
            .ok_or_else(chunk_error)?,
        min_y.unwrap(),
        min_z
            .filter(|n| z_range.contains(n))
            .ok_or_else(chunk_error)?,
        max_x
            .filter(|n| x_range.contains(n))
            .ok_or_else(chunk_error)?,
        max_y.unwrap(),
        max_z
            .filter(|n| z_range.contains(n))
            .ok_or_else(chunk_error)?,
    ];
    Ok(bounds)
}

pub fn validate(values: &Value) -> Result<Value, FieldError> {
    let values = values
        .as_object()
        .ok_or_else(|| field("quad_seed", "Expected a form object with string values."))?;
    for (key, value) in values {
        if !value.is_string() {
            return Err(field(key, "Form values must be strings."));
        }
    }
    let get = |key| values.get(key).and_then(Value::as_str).unwrap_or_default();
    let number = |key, low, high| integer(get(key), key, low, high);
    let seed = number("quad_seed", i64::MIN, i64::MAX)?;
    let radius = number("quad_radius", 0, 8)?;
    let low = number("quad_low", 0, 1000)?;
    let high = number("quad_high", low, 1000)?;
    let radius = match get("quad_search") {
        "Known region" => 0,
        "Region radius" => radius,
        _ => {
            return Err(field(
                "quad_search",
                "Choose Known region or Region radius.",
            ))
        }
    };
    let total = (2 * radius + 1).pow(2) * (high - low + 1);
    if total > 100_000 {
        return Err(field(
            "quad_high",
            "At most 100000 region/advance pairs; reduce radius or advance range.",
        ));
    }
    let reset = match get("quad_reset") {
        "Bounded nextInt(60) x4" => "bounded",
        "Idealized four raw draws" => "raw",
        _ => return Err(field("quad_reset", "Choose an explicit reset profile.")),
    };
    let afk: [f64; 3] = csv(get("quad_afk"), |value| {
        value.parse::<f64>().ok().filter(|n| n.is_finite())
    })
    .ok_or_else(|| field("quad_afk", "Enter 3 comma-separated finite numbers."))?;
    let border = -(WORLD_BORDER as f64)..WORLD_BORDER as f64;
    if !border.contains(&afk[0]) || !border.contains(&afk[2]) || !(0.0..256.0).contains(&afk[1]) {
        return Err(field(
            "quad_afk",
            "AFK must be inside the Overworld border and Y0..255.",
        ));
    }
    let player = [
        (afk[0] / 16.0).floor() as i64,
        (afk[2] / 16.0).floor() as i64,
    ];
    let center: [Coordinate; 2] = coordinates("quad_center", get("quad_center"))?;
    let [center_x, center_z] = center.each_ref().map(Coordinate::as_i64);
    let (center_x, center_z) = center_x
        .zip(center_z)
        .filter(|(x, z)| {
            (-WORLD_BORDER..WORLD_BORDER).contains(x) && (-WORLD_BORDER..WORLD_BORDER).contains(z)
        })
        .ok_or_else(|| {
            field(
                "quad_center",
                "Known/center block coordinates must be inside +/-30000000.",
            )
        })?;
    let region = [center_x.div_euclid(1280), center_z.div_euclid(1280)];
    if region
        .iter()
        .any(|coordinate| coordinate - radius < -23438 || coordinate + radius > 23437)
    {
        return Err(field(
            "quad_center",
            "Region square exceeds the supported world range.",
        ));
    }
    let provenance = python_trim(get("quad_provenance"));
    if !(1..=2000).contains(&provenance.chars().count()) {
        return Err(field("quad_provenance", "Declare box/height provenance (save/capture/source); supplied metadata is not verified terrain."));
    }
    let mut huts = Vec::new();
    let mut seen = BTreeSet::new();
    for key in ["quad_hut1", "quad_hut2", "quad_hut3", "quad_hut4"] {
        let raw = python_trim(get(key));
        if raw.is_empty() {
            continue;
        }
        let (chunk, bounds) = raw
            .split_once(';')
            .filter(|(_, bounds)| !bounds.contains(';'))
            .ok_or_else(|| {
                field(
                    key,
                    "Enter chunkX,chunkZ;minX,minY,minZ,maxX,maxY,maxZ. Leave unused huts blank.",
                )
            })?;
        let chunk_parts = coordinates(key, chunk)?;
        let bound_parts = coordinates(key, bounds)?;
        let chunk = hut_chunk(key, &chunk_parts, player)?;
        if !seen.insert(chunk) {
            return Err(field(key, "Duplicate hut chunk."));
        }
        let bounds = hut_bounds(key, &bound_parts, chunk)?;
        if !retained_distance_possible(afk, bounds) {
            return Err(field(key, "No discrete spawn center satisfies the [24,128] AFK admission/retention envelope; this is metadata eligibility, not a native spawn failure."));
        }
        huts.push(json!({"chunk":chunk,"box":bounds,"metadata":"user-supplied; not independently verified"}));
    }
    if huts.is_empty() {
        return Err(field(
            "quad_hut1",
            "Enter at least one hut; up to four are supported.",
        ));
    }
    let players = number("quad_players", 1, 100)?;
    let history = get("quad_history");
    let order_provenance = get("quad_order_provenance");
    let order = match history {
        "Infer from max players" => None,
        "Captured exact order" => {
            let order = captured_order(get("quad_order"), player)
                .ok_or_else(|| field("quad_order", CAPTURED_ORDER_ERROR))?;
            if python_trim(order_provenance).is_empty() {
                return Err(field("quad_order_provenance", "Declare the captured order source/history; this is an exact supplied order, not independently certified."));
            }
            Some(order)
        }
        _ => {
            return Err(field(
                "quad_history",
                "Choose captured order or explicit max-player inference.",
            ))
        }
    };
    Ok(
        json!({"seed":seed,"region":region,"radius":radius,"low":low,"high":high,"total":total,
              "afk":afk,"player":player,"huts":huts,"provenance":provenance,"players":players,
              "history":history,"order":order,"order_provenance":order_provenance,"reset":reset}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Value {
        json!({"quad_seed":"3","quad_afk":"2328,80,3528",
               "quad_hut1":"145,215;2320,68,3440,2328,74,3446",
               "quad_provenance":" Declared hut box ","quad_players":"1",
               "quad_history":"Infer from max players","quad_reset":"Bounded nextInt(60) x4",
               "quad_search":"Known region","quad_center":"0,0","quad_radius":"0",
               "quad_low":"0","quad_high":"0"})
    }

    #[test]
    fn matches_typed_python_output() {
        let mut values = form();
        values["quad_seed"] = json!(" -9223372036854775808 ");
        values["quad_afk"] = json!(" +2_328.0,８０,3_528.e0");
        values["quad_center"] = json!("-١,-１_２８１");
        values["quad_radius"] = json!("8");
        values["quad_high"] = json!("1000");
        values["quad_order_provenance"] = json!(" intentionally untrimmed ");
        assert_eq!(
            validate(&values).unwrap(),
            json!({
                "seed":i64::MIN, "region":[-1,-2], "radius":0, "low":0, "high":1000, "total":1001,
                "afk":[2328.0,80.0,3528.0], "player":[145,220],
                "huts":[{"chunk":[145,215],"box":[2320,68,3440,2328,74,3446],
                         "metadata":"user-supplied; not independently verified"}],
                "provenance":"Declared hut box", "players":1, "history":"Infer from max players",
                "order":null, "order_provenance":" intentionally untrimmed ", "reset":"bounded"
            })
        );
        values["quad_search"] = json!("Region radius");
        assert_eq!(
            validate(&values),
            Err(field(
                "quad_high",
                "At most 100000 region/advance pairs; reduce radius or advance range."
            ))
        );
        values["quad_radius"] = json!("1");
        values["quad_high"] = json!("2");
        values["quad_reset"] = json!("Idealized four raw draws");
        let requested = validate(&values).unwrap();
        assert_eq!(requested["total"], 27);
        assert_eq!(requested["reset"], "raw");
    }

    #[test]
    fn validates_fields_in_python_order() {
        assert_eq!(
            validate(&json!([])),
            Err(field(
                "quad_seed",
                "Expected a form object with string values."
            ))
        );
        assert_eq!(
            validate(&json!({"z":0,"a":null})),
            Err(field("z", "Form values must be strings."))
        );
        for seed in [
            "+3",
            "03",
            "-0",
            "1_000",
            "٣",
            "\x1c3",
            "9223372036854775808",
        ] {
            let mut values = form();
            values["quad_seed"] = json!(seed);
            assert_eq!(
                validate(&values).unwrap_err().0.as_deref(),
                Some("quad_seed"),
                "{seed:?}"
            );
        }
        let mut values = form();
        values["quad_low"] = json!("3");
        assert_eq!(
            validate(&values),
            Err(field("quad_high", "Enter an integer from 3 to 1000."))
        );
        values["quad_high"] = json!("3");
        values["quad_afk"] = json!("2328,8__0,3528");
        assert_eq!(
            validate(&values),
            Err(field("quad_afk", "Enter 3 comma-separated finite numbers."))
        );
        values["quad_afk"] = json!("30000000,80,3528");
        assert_eq!(
            validate(&values),
            Err(field(
                "quad_afk",
                "AFK must be inside the Overworld border and Y0..255."
            ))
        );
    }

    #[test]
    fn checks_wide_coordinates_before_box_geometry() {
        let mut values = form();
        values["quad_hut1"] =
            json!("145,215;100000000000000000001,68,3440,100000000000000000000,74,3446");
        assert_eq!(
            validate(&values),
            Err(field(
                "quad_hut1",
                "Box minima must not exceed maxima; Y must be0..255."
            ))
        );
        values["quad_hut1"] =
            json!("145,215;100000000000000000000,68,3440,100000000000000000001,74,3446");
        assert_eq!(
            validate(&values),
            Err(field(
                "quad_hut1",
                "Supply the actual terrain-adjusted hut box inside its declared chunk."
            ))
        );
        values["quad_hut1"] = json!(format!("145,215;{},68,3440,2328,74,3446", "9".repeat(400)));
        assert_eq!(
            validate(&values),
            Err(field(
                "quad_hut1",
                "Enter 6 comma-separated finite numbers (integers)."
            ))
        );
    }

    #[test]
    fn checks_discrete_native_centers_and_inclusive_envelope() {
        let bounds = [24, 64, 0, 24, 64, 0];
        assert!(retained_distance_possible([0.5, 64., 0.5], bounds));
        assert!(!retained_distance_possible([1., 64., 0.5], bounds));
        assert!(retained_distance_possible([24.5, 192., 0.5], bounds));
        assert!(!retained_distance_possible([24.5, 192.001, 0.5], bounds));
        let far = [16_777_217, 64, 0, 16_777_217, 64, 0];
        assert!(retained_distance_possible([16_777_192., 64., 0.5], far));
        assert!(!retained_distance_possible([16_777_193., 64., 0.5], far));
        let mut values = form();
        values["quad_afk"] = json!("-0.1,100,-0.1");
        values["quad_hut1"] = json!("-1,-1;-14,64,-14,-6,70,-8");
        assert_eq!(validate(&values).unwrap()["player"], json!([-1, -1]));
    }

    #[test]
    fn retains_exact_captured_chunk_order_and_provenance() {
        let mut values = form();
        values["quad_afk"] = json!("0.5,64,0.5");
        values["quad_hut1"] = json!("1,0;24,64,0,24,64,0");
        values["quad_history"] = json!("Captured exact order");
        let order: Vec<_> = (-7..=7)
            .rev()
            .flat_map(|x| (-7..=7).rev().map(move |z| [x, z]))
            .collect();
        let encoded = serde_json::to_string(&order).unwrap();
        values["quad_order"] = json!(encoded.replace("[0,0]", "[-0,0]"));
        assert_eq!(
            validate(&values).unwrap_err().0.as_deref(),
            Some("quad_order_provenance")
        );
        values["quad_order_provenance"] = json!(" captured ");
        let request = validate(&values).unwrap();
        assert_eq!(request["order"], json!(order));
        assert_eq!(request["order_provenance"], " captured ");
        for invalid_center in ["[-0.0,0]", "[0e0,0]", "[0,0.0]", "[false,0]", "[7,7]"] {
            values["quad_order"] = json!(encoded.replace("[0,0]", invalid_center));
            assert_eq!(
                validate(&values),
                Err(field("quad_order", CAPTURED_ORDER_ERROR))
            );
        }
    }
}
