use super::*;
use crate::{perimeter, scene, scene_validate, schedule, validate::normalize_csv_number};
use std::collections::HashSet;

const MAX_CASES: usize = 64;
const ASSUMPTIONS: &str = "Sealed opaque chamber; time18000/skylight15/no block light; declared initial cap/order/border/player/UUID states; unticked fresh unrelated Witch roots; supplied entity collision boxes complete; synthetic structures remain synthetic; not sustained production.";
const SEARCH_FIELDS: [&str; 8] = [
    "seed",
    "region",
    "radius",
    "advance_start",
    "advance_end",
    "heights",
    "time",
    "skylight_subtracted",
];

struct Search {
    chamber: [i64; 6],
    seed: i64,
    region: [i32; 2],
    radius: i32,
    low: u64,
    high: u64,
    heights: Vec<i64>,
    total: usize,
}

fn exact(value: &Value, fields: &[&str]) -> bool {
    value.as_object().is_some_and(|map| {
        map.len() == fields.len() && fields.iter().all(|&key| map.contains_key(key))
    })
}

fn validate(request: &Value) -> Result<Search> {
    if !exact(
        request,
        &["schema", "perimeter", "chamber", "entity_boxes", "search"],
    ) || request["schema"] != "quad-perimeter-search-v1"
    {
        return Err(
            "Expected quad-perimeter-search-v1 perimeter/chamber/entity_boxes/search.".into(),
        );
    }
    let base = &request["perimeter"];
    let scene = &base["scene"];
    scene_validate::validate(scene)?;
    for key in [
        "columns",
        "blocks",
        "biomes",
        "lighting",
        "collision",
        "living_support",
    ] {
        if scene[key].as_object().is_some_and(|map| !map.is_empty()) {
            return Err(
                "Candidate facts must come from physical geometry, not per-position oracle tables."
                    .into(),
            );
        }
    }
    if base["geometry"]["cuboids"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
    {
        return Err(
            "Search builds enclosure and platform cuboids; template cuboids must be empty.".into(),
        );
    }
    let chamber = perimeter::bounds(&request["chamber"])?;
    let [x, floor, z, max_x, roof, max_z] = chamber;
    if floor != 0 || max_x - x < 4 || max_z - z < 4 || roof < 4 {
        return Err("Sealed chamber requires floorY0 and opaque roof/walls.".into());
    }
    if base["geometry"]["bounds"] != json!([x, 0, z, max_x, 255, max_z]) {
        return Err("Bounds must exactly cover chamber X/Z and Y0..255.".into());
    }
    if scene["thunder"] != false {
        return Err("Sealed-dark profile requires explicit no-thunder condition.".into());
    }
    let entities = request["entity_boxes"]
        .as_array()
        .filter(|boxes| boxes.len() <= 10_000)
        .ok_or("Declare complete existing entity collision boxes.")?;
    for bounds in entities {
        let coords = bounds
            .as_array()
            .filter(|values| values.len() == 6)
            .and_then(|values| values.iter().map(Value::as_f64).collect::<Option<Vec<_>>>())
            .ok_or("Invalid existing entity collision box.")?;
        if coords.iter().any(|coord| !coord.is_finite())
            || (0..3).any(|i| coords[i] > coords[i + 3])
        {
            return Err("Invalid existing entity collision box.".into());
        }
    }
    let settings = &request["search"];
    if !exact(settings, &SEARCH_FIELDS) {
        return Err("Declare reset seed/region/radius/advances, feet heights, time and skylight subtraction.".into());
    }
    let seed = settings["seed"]
        .as_str()
        .and_then(|raw| {
            raw.parse::<i64>()
                .ok()
                .filter(|seed| seed.to_string() == raw)
        })
        .ok_or("Signed64 reset seed required.")?;
    let region = settings["region"]
        .as_array()
        .filter(|coords| coords.len() == 2)
        .and_then(|coords| {
            let block = |coord: &Value| {
                coord
                    .as_i64()
                    .filter(|c| (-23435..=23435).contains(c))
                    .map(|c| c as i32)
            };
            Some([block(&coords[0])?, block(&coords[1])?])
        })
        .ok_or("Explicit reset region coordinates required.")?;
    let [radius, low, high, time, skylight] = [
        "radius",
        "advance_start",
        "advance_end",
        "time",
        "skylight_subtracted",
    ]
    .map(|field| settings[field].as_i64());
    let [Some(radius), Some(low), Some(high), Some(time), Some(skylight)] =
        [radius, low, high, time, skylight]
    else {
        return Err("Search ranges must be integers.".into());
    };
    if !(0..=2).contains(&radius) || !(0..=1000).contains(&low) || !(low..=1000).contains(&high) {
        return Err("Radius0..2; inclusive advances0..1000.".into());
    }
    let heights = settings["heights"]
        .as_array()
        .filter(|heights| (1..=6).contains(&heights.len()))
        .and_then(|heights| {
            heights
                .iter()
                .map(|height| height.as_i64().filter(|y| (2..=253).contains(y)))
                .collect::<Option<Vec<_>>>()
        })
        .filter(|heights| heights.iter().collect::<HashSet<_>>().len() == heights.len())
        .ok_or("Declare1..6 unique feet heights within2..253.")?;
    let total = (2 * radius + 1).pow(2) as usize * (high - low + 1) as usize * heights.len();
    let chunks = scene["chunks"].as_array().ok_or("Missing scene chunks")?;
    if total > MAX_CASES || total * chunks.len() > MAX_CASES * 225 {
        return Err("At most64 full-pass candidates; reduce regions, advances or heights.".into());
    }
    if time.rem_euclid(24_000) != 18_000 || skylight != 15 {
        return Err(
            "This physical profile requires time18000 modulo24000 and skylight subtraction15."
                .into(),
        );
    }
    let huts = scene["huts"]
        .as_array()
        .filter(|huts| huts.len() == 4)
        .ok_or("Exactly four native or explicitly synthetic hut boxes required.")?;
    for hut in huts {
        if !hut["provenance"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err("Each hut requires nonblank supplied geometry provenance.".into());
        }
        let [hx, min_y, hz, high_x, high_y, high_z] = perimeter::bounds(&hut["box"])?;
        if x >= hx
            || high_x >= max_x
            || z >= hz
            || high_z >= max_z
            || heights
                .iter()
                .any(|&y| !(min_y..=high_y).contains(&y) || y as f64 + 1.95 > roof as f64)
        {
            return Err("All platform feet must fit hut boxes and clear the opaque roof.".into());
        }
    }
    perimeter::validate(base)?;
    Ok(Search {
        chamber,
        seed,
        region,
        radius: radius as i32,
        low: low as u64,
        high: high as u64,
        heights,
        total,
    })
}

fn candidate(
    request: &Value,
    [x, _, z, max_x, roof, max_z]: [i64; 6],
    height: i64,
    state: &Value,
) -> Result<Value> {
    let mut base = request["perimeter"].clone();
    base["scene"]["world_state"] = state.clone();
    let mut cubes = vec![
        [x, 0, z, max_x, 0, max_z],
        [x, roof, z, max_x, roof, max_z],
        [x, 1, z, x, roof - 1, max_z],
        [max_x, 1, z, max_x, roof - 1, max_z],
        [x + 1, 1, z, max_x - 1, roof - 1, z],
        [x + 1, 1, max_z, max_x - 1, roof - 1, max_z],
    ]
    .into_iter()
    .map(|bounds| json!({"box": bounds, "material": "bedrock"}))
    .collect::<Vec<_>>();
    for hut in base["scene"]["huts"]
        .as_array()
        .ok_or("Missing hut boxes")?
    {
        let [hx, _, hz, high_x, _, high_z] = perimeter::bounds(&hut["box"])?;
        let y = height - 1;
        cubes.push(json!({"box": [hx, y, hz, high_x, y, high_z], "material": "stone"}));
    }
    base["geometry"]["cuboids"] = json!(cubes);
    Ok(base)
}

fn form_integer(value: &str) -> Result<i64> {
    normalize_csv_number(value)
        .and_then(|raw| raw.parse().ok())
        .ok_or_else(|| format!("invalid literal for int() with base 10: {value:?}").into())
}

fn apply_form(mut request: Value, values: &Value) -> Result<Value> {
    if values.is_null() {
        return Ok(request);
    }
    let text = |key: &str| {
        values[key]
            .as_str()
            .ok_or_else(|| format!("Missing form value {key}"))
    };
    let known_region = match text("quad_search")? {
        "Known region" => true,
        "Region radius" => false,
        _ => return Err("Choose Known region or Region radius.".into()),
    };
    let center = text("quad_center")?
        .split(',')
        .map(form_integer)
        .collect::<Result<Vec<_>>>()?;
    if center.len() != 2
        || center
            .iter()
            .any(|n| !(-30_000_000..=30_000_000).contains(n))
    {
        return Err("Enter reset-center block X,Z within world bounds.".into());
    }
    let search = request["search"].as_object_mut().ok_or(
        "Declare reset seed/region/radius/advances, feet heights, time and skylight subtraction.",
    )?;
    search.insert("seed".into(), json!(text("quad_seed")?));
    search.insert(
        "region".into(),
        json!([center[0].div_euclid(1280), center[1].div_euclid(1280)]),
    );
    search.insert(
        "radius".into(),
        json!(if known_region {
            0
        } else {
            form_integer(text("quad_radius")?)?
        }),
    );
    search.insert(
        "advance_start".into(),
        json!(form_integer(text("quad_low")?)?),
    );
    search.insert(
        "advance_end".into(),
        json!(form_integer(text("quad_high")?)?),
    );
    let heights = text("quad_heights")?
        .split(',')
        .map(form_integer)
        .collect::<Result<Vec<_>>>()?;
    search.insert("heights".into(), json!(heights));
    Ok(request)
}

fn schedule_rows(search: &Search) -> Result<Vec<Value>> {
    let rows = schedule::rows(
        search.seed,
        search.region,
        search.radius,
        search.low,
        search.high,
        true,
        false,
    )?;
    if rows.len() * search.heights.len() != search.total {
        return Err("Incomplete reset schedule.".into());
    }
    Ok(rows)
}

fn hut_counts(base: &Value, result: &Value) -> Result<Vec<usize>> {
    let huts = base["scene"]["huts"]
        .as_array()
        .ok_or("Missing hut boxes")?;
    let mut counts = vec![0; huts.len()];
    let boxes = huts
        .iter()
        .map(|hut| perimeter::bounds(&hut["box"]))
        .collect::<Result<Vec<_>>>()?;
    for entity in result["inserted_entities"]
        .as_array()
        .ok_or("Missing inserted entities")?
    {
        let values = entity["position"]
            .as_array()
            .filter(|a| a.len() == 3)
            .ok_or("Invalid inserted entity position")?;
        let coords = [0, 1, 2].map(|i| values[i].as_f64().map(f64::floor));
        let [Some(x), Some(y), Some(z)] = coords else {
            return Err("Invalid inserted entity position".into());
        };
        for (count, bounds) in counts.iter_mut().zip(&boxes) {
            if [x, y, z].iter().enumerate().all(|(axis, coord)| {
                (bounds[axis] as f64..=bounds[axis + 3] as f64).contains(coord)
            }) {
                *count += 1;
            }
        }
    }
    Ok(counts)
}

fn evaluate(
    request: &Value,
    first_positive: bool,
    registered: Option<&scene::RegisteredPass>,
) -> Result<Value> {
    let search = validate(request)?;
    let (local, registration) = scene::identity()?;
    if let Some(profile) = registered {
        profile.verify_reset(&local)?;
    }
    let mut rows = Vec::new();
    let mut best = Value::Null;
    let mut best_events = None;
    let mut best_count = None;
    'schedules: for entry in schedule_rows(&search)? {
        for &height in &search.heights {
            checkpoint()?;
            let base = candidate(request, search.chamber, height, &entry["advance_state"])?;
            let (result, events) = perimeter::physical(
                &base,
                &request["chamber"],
                &request["entity_boxes"],
                registered,
            )?;
            let count = if result["status"] == "unavailable" {
                None
            } else {
                Some(
                    result["prefix_insertions"]
                        .as_u64()
                        .ok_or("Missing modeled insertion count")?,
                )
            };
            let per_hut = hut_counts(&base, &result)?;
            let row = json!({
                "schedule": entry, "height": height, "status": result["status"], "reason": result["unavailable_reason"],
                "modeled_insertions": count, "per_hut": count.map(|_| &per_hut), "prefix_per_hut": per_hut,
                "event_sha256": digest(&events),
                "world_state": result["world_state"], "global_state": result["global_state"]
            });
            if count.is_some() && count > best_count {
                best_count = count;
                best_events = Some(events);
                best = json!({"row": row, "result": null, "perimeter": null});
                best["result"] = result;
                best["perimeter"] = base;
            }
            rows.push(row);
            let display_count = count.map_or_else(|| "None".to_owned(), |n| n.to_string());
            emit(json!({
                "kind": "progress", "stage": format!("Perimeter candidate {}/{}; modeled insertions {display_count}; conditional declared scene.", rows.len(), search.total)
            }))?;
            if first_positive && count.is_some_and(|count| count > 0) {
                break 'schedules;
            }
        }
    }
    if scene::identity()?.1 != registration {
        return Err("Perimeter identity changed during candidate search. Run again.".into());
    }
    if let Some(events) = best_events {
        checkpoint()?;
        best["result"]["events"] = serde_json::from_str(&events)?;
    }
    let registration = registered.map_or(registration.as_str(), |profile| profile.pin);
    let mut report = json!({
        "schema": "quad-perimeter-candidates-v1", "request": request, "candidates": null, "best": null,
        "registration_sha256": registration, "requested_candidates": search.total, "evaluated_candidates": rows.len(),
        "selection": if first_positive { "first favorable model state" } else { "maximum modeled insertions; first tie retained" },
        "score_validated": false,
        "validation": {
            "current_request_validated": false, "universal_score_validated": false,
            "fixed_conditional_cohort_metric_validated": false, "natural_geometry_independently_verified": false
        },
        "assumptions": ASSUMPTIONS
    });
    report["candidates"] = Value::Array(rows);
    report["best"] = best;
    Ok(report)
}

pub fn run(
    path: &Path,
    output: &Path,
    values: &Value,
    registered: Option<(&scene::RegisteredPass, &Value)>,
) -> Result<Value> {
    let (binding, request) = scene::read_request(path)?;
    let request = apply_form(request, values)?;
    let mut result = evaluate(&request, false, registered.map(|(profile, _)| profile))?;
    let evidence = if let Some((_, validation)) = registered {
        result["validation"] = validation.clone();
        "Validated evidence: exact accepted-Witch counts and ranking in six fixed conditional synthetic cohort points; this request is not thereby validated."
    } else {
        "Local calculator build. No native validation for this request."
    };
    scene::validate_source(&binding)?;
    let mut lines = vec![
        "Conditional four-hut perimeter candidates".to_owned(),
        format!("Evaluated {}/{} finite candidates.", result["evaluated_candidates"], result["requested_candidates"]),
        "Counts describe one declared spawning invocation; current candidate scores and sustained yield are not validated.".to_owned(),
        evidence.to_owned(),
        ASSUMPTIONS.to_owned(),
    ];
    let best = &result["best"];
    if best.is_null() {
        let reason = result["candidates"][0]["reason"]
            .as_str()
            .ok_or("Missing unavailable branch")?;
        lines.push(format!(
            "No complete candidate. First unavailable branch: {reason}"
        ));
    } else {
        let row = &best["row"];
        let entry = &row["schedule"];
        lines.push(format!(
            "Best modeled insertions: {}; reset region {}; raw advance {}; platform feet Y{}.",
            row["modeled_insertions"],
            dumps(&entry["region"], false, false),
            entry["advance"],
            row["height"]
        ));
        let huts = best["perimeter"]["scene"]["huts"]
            .as_array()
            .ok_or("Missing result hut boxes")?;
        let counts = row["per_hut"]
            .as_array()
            .ok_or("Missing result hut counts")?;
        for (index, (hut, count)) in huts.iter().zip(counts).enumerate() {
            lines.push(format!(
                "Hut {}, declared box {}: {count} modeled insertions.",
                index + 1,
                dumps(&hut["box"], false, false)
            ));
        }
    }
    let provenance = request["perimeter"]["geometry"]["provenance"]
        .as_str()
        .ok_or("Missing geometry provenance")?;
    lines.push(format!("Geometry provenance: {provenance}"));
    lines.push("First20 candidate summaries; export JSON for full events and geometry.".to_owned());
    let candidates = result["candidates"].as_array().expect("candidate results");
    lines.push(dumps(
        &json!(&candidates[..candidates.len().min(20)]),
        true,
        true,
    ));
    scene::save(
        output,
        &result,
        lines.join("\n") + "\n",
        json!([ASSUMPTIONS]),
        Some(&binding),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_uses_floor_division_and_keeps_non_form_conditions() {
        let request = json!({"search": {"time": 18000, "skylight_subtracted": 15}});
        let values = json!({
            "quad_search": "Known region", "quad_center": "-١,-１_２８１",
            "quad_seed": "-9", "quad_low": "1", "quad_high": "2", "quad_heights": "10, 11",
        });
        assert_eq!(
            apply_form(request, &values).unwrap()["search"],
            json!({
                "seed": "-9", "region": [-1, -2], "radius": 0, "advance_start": 1, "advance_end": 2,
                "heights": [10, 11], "time": 18000, "skylight_subtracted": 15,
            })
        );
    }

    #[test]
    fn candidate_keeps_template_and_builds_sealed_chamber_at_requested_height() {
        let request: Value =
            serde_json::from_str(include_str!("../../examples/example-positive-search.json"))
                .unwrap();
        let search = validate(&request).unwrap();
        let rows = schedule_rows(&search).unwrap();
        assert_eq!(search.total, 2);
        assert_eq!(rows.len(), 1);
        let state = &rows[0]["advance_state"];
        let built = candidate(&request, search.chamber, 17, state).unwrap();
        assert_eq!(built["scene"]["world_state"], *state);
        let cubes = built["geometry"]["cuboids"].as_array().unwrap();
        assert_eq!(cubes.len(), 10);
        assert_eq!(
            cubes[1],
            json!({"box":[2160,23,3360,2495,23,3695],"material":"bedrock"})
        );
        assert_eq!(
            cubes[6],
            json!({"box":[2360,16,3560,2366,16,3568],"material":"stone"})
        );
        assert_eq!(request["perimeter"]["geometry"]["cuboids"], json!([]));
        perimeter::validate(&built).unwrap();
    }
}
