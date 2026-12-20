use crate::{Result, SavedWorld};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::LazyLock;
use valence_nbt::Value as Tag;

const MAX_CONNECTED_LAVA: usize = 50_000;
const MAX_CENSUS_BLOCKS: u64 = 16_777_216;
const MAX_CENSUS_RECORDS: usize = 100_000;
const LAVA_BUDGET: &str = "Saved census incomplete: connected lava body exceeds the 50000-block cleanup limit; inspect it before exporting.";
const COORDINATE_ERROR: &str = "Saved census footprint contains unsupported block coordinates.";
const SETTINGS: [&str; 6] = [
    "generatorName",
    "generatorVersion",
    "generatorOptions",
    "MapFeatures",
    "raining",
    "thundering",
];
const SUPPLIED_SETTINGS: [&str; 5] = [
    "version",
    "dimension",
    "generator",
    "generator_options",
    "structures",
];

type Point = [i32; 3];

static SEED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"World seed: (-?[0-9]+)").unwrap());
static CORNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Combined schematic minimum corner: (-?[0-9]+), (-?[0-9]+), (-?[0-9]+)").unwrap()
});
static TICK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^Tick #([0-9]+); list index [0-9]+; chunk \((-?[0-9]+), (-?[0-9]+)\)( PORTAL)?$",
    )
    .unwrap()
});
static PORTAL_HEIGHT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"portal blocks: y=([0-9]+)\.\.([0-9]+)").unwrap());
static PLAYER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:Suggested player position|Player position): ([^\n]+)").unwrap()
});
static IRON_PLAYER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^Player position: (-?[0-9.]+), (-?[0-9.]+), (-?[0-9.]+)").unwrap()
});
static IRON_VIEW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Server view distance: ([0-9]+)").unwrap());
static VIEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:Server view distance|server view distance): ([0-9]+)").unwrap()
});

/// An identified vanilla runtime and its native random-tick flags for all
/// non-air legacy states requested by the saved material census.
pub struct TickFlagMapping {
    pub runtime_sha256: String,
    pub profile_id: String,
    pub tick_flags: BTreeMap<u16, bool>,
}

#[derive(Clone, Copy)]
struct Column {
    x: i32,
    z: i32,
    height: u32,
}

/// Inventory saved blocks for an Iron or Overworld Gold plan. Dimensions
/// come from the combined schematic in width, height, length order.
/// `lookup` supplies the active runtime identity and native tick flags for
/// the saved states. The result uses the `saved-census-v1` JSON schema.
pub fn saved_census(
    world: &mut SavedWorld,
    mode: &str,
    plan: &str,
    dimensions: [i32; 3],
    values: &Value,
    lookup: impl FnOnce(&BTreeSet<u16>) -> Result<TickFlagMapping>,
) -> Result<Value> {
    if values.get("mods").is_some_and(truthy) {
        return Err("Saved census cannot infer modified registry/tick flags; vanilla Java 1.12.2 is required.".into());
    }
    if !matches!(mode, "Gold" | "Iron") || !matches_setting(values, "dimension", "Overworld") {
        return Err("Saved census requires explicit Iron or Overworld Gold routing.".into());
    }
    if !matches_setting(values, "version", "1.12.2") {
        return Err("Saved census requires Java 1.12.2 (DataVersion 1343).".into());
    }
    if SEED.captures(plan).and_then(|seed| seed[1].parse().ok()) != Some(world.seed()) {
        return Err("The selected save has a different world seed from this plan.".into());
    }
    let columns = footprint(mode, plan)?;
    if columns
        .iter()
        .map(|column| u64::from(column.height) * 256)
        .sum::<u64>()
        > MAX_CENSUS_BLOCKS
    {
        return Err(
            "Saved census incomplete: block cap reached; no truncated census exported.".into(),
        );
    }
    let corner = CORNER
        .captures(plan)
        .ok_or("Saved census requires the combined farm/grid placement geometry.")?;
    let corner = [
        corner[1].parse::<i32>()?,
        corner[2].parse::<i32>()?,
        corner[3].parse::<i32>()?,
    ];
    if dimensions.into_iter().any(|size| size <= 0) {
        return Err("Saved census requires positive protected build dimensions.".into());
    }
    let protected = |point: &Point| {
        (0..3).all(|axis| {
            (0..i64::from(dimensions[axis]))
                .contains(&(i64::from(point[axis]) - i64::from(corner[axis])))
        })
    };

    let mut materials = BTreeMap::<u16, u32>::new();
    visit_blocks(world, &columns, |_, state| {
        if state / 16 != 0 {
            *materials.entry(state).or_default() += 1;
        }
        Ok(())
    })?;
    let states: BTreeSet<_> = materials.keys().copied().collect();
    let flags = lookup(&states)?;
    if !flags.tick_flags.keys().copied().eq(states) {
        return Err("Saved census incomplete: native tick-flag mapping missing states.".into());
    }

    let mut removals = Vec::new();
    let mut overlaps = Vec::new();
    let mut lava = Vec::new();
    visit_blocks(world, &columns, |position, state| {
        if matches!(state / 16, 10 | 11) {
            lava.push(position);
            if lava.len() > MAX_CONNECTED_LAVA {
                return Err(LAVA_BUDGET.into());
            }
        }
        if flags.tick_flags.get(&state) == Some(&true) {
            let record = json!({
                "position": position, "legacy_state": state, "tick_randomly": true,
                "action": "Review/remove or replace with nonflammable inert solid; preserve support, collision, light and fluid boundaries.",
            });
            if protected(&position) {
                overlaps.push(record);
            } else {
                removals.push(record);
            }
            if removals.len() + overlaps.len() > MAX_CENSUS_RECORDS {
                return Err("Saved census incomplete: direct tick record cap reached.".into());
            }
        }
        Ok(())
    })?;
    let lava = connected_lava(world, lava)?;
    let mut connected = Vec::new();
    let mut protected_lava = Vec::new();
    for point in lava {
        if protected(&point) {
            protected_lava.push(point);
        } else {
            connected.push(json!({
                "position": point,
                "action": "Replace connected lava with nonflammable inert solid after checking boundaries.",
            }));
        }
    }

    let mut unknowns = vec![
        "Scheduled ticks, entities, block entities and weather are excluded from synchronization analysis.",
        "No future generation, cross-boundary decoration/structure writes, edits, fluid motion or chunk-list history is simulated.",
        "Water influence and nonconnected future fluid supplies are unresolved; six-connected existing lava only.",
        "Snapshot settings and blocks do not establish future RNG synchronization, loaded set or runtime phase.",
    ];
    if world
        .inspected_chunks()
        .any(|(_, metadata)| !metadata.terrain_populated)
    {
        unknowns.push(
            "Unpopulated or missing TerrainPopulated metadata: future decoration is unresolved.",
        );
    }
    if SETTINGS
        .iter()
        .any(|key| !world.settings().contains_key(*key))
    {
        unknowns.push("Some saved generation/weather settings are missing; they remain unknown.");
    }
    if !overlaps.is_empty() {
        unknowns.push("Direct tick blocks overlap protected geometry; resolve manually without damaging machinery or housing.");
    }
    let player = PLAYER.captures(plan);
    if player.is_none() {
        unknowns.push(
            "AFK/player position is not recorded; actual ticking-footprint membership is unknown.",
        );
    }
    if mode == "Iron" {
        unknowns.push("Iron has no verified normal-world pre-village phase/order: existing model assumes randomTickSpeed=0 and doMobSpawning=false; census does not remove that limitation.");
    }
    let view = VIEW
        .captures(plan)
        .map(|m| m[1].parse::<u64>())
        .transpose()?;
    let settings = world_settings(world)?;
    let supplied_settings: Map<String, Value> = SUPPLIED_SETTINGS
        .into_iter()
        .map(|key| {
            (
                key.into(),
                values
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| json!("unspecified")),
            )
        })
        .collect();
    let footprint: Vec<_> = columns
        .iter()
        .map(|column| {
            json!({
                "chunk": [column.x, column.z], "y_max_exclusive": column.height,
            })
        })
        .collect();
    let inspected_chunks: Vec<_> = world.inspected_chunks().map(|((x, z), metadata)| json!({
        "chunk": [x, z], "terrain_populated": metadata.terrain_populated,
        "excluded_counts": {"TileTicks": metadata.tile_ticks, "Entities": metadata.entities, "TileEntities": metadata.tile_entities},
    })).collect();

    Ok(json!({
        "schema": "saved-census-v1", "complete": false, "mode": mode, "dimension": "Overworld", "version": "1.12.2",
        "tick_flag_runtime_sha256": flags.runtime_sha256, "tick_flag_profile_id": flags.profile_id,
        "save": world.path().to_string_lossy(), "seed": world.seed().to_string(), "saved_time": world.time(), "settings": settings,
        "supplied_settings": supplied_settings, "supplied_player_position": player.as_ref().map(|p| &p[1]), "supplied_view": view,
        "ticking_footprint_verification": "Derived plan footprint only; actual loaded/ticking set is unverified.",
        "players": "single non-spectator assumed by plan; actual saved online/ticking population is unknown",
        "phase": "Gold: declared pre-portal random-tick prefix after scheduled reset; Iron: all derived ticking chunks before village, runtime order unknown",
        "footprint": footprint,
        "caps": {"chunks": world.max_chunks(), "blocks": MAX_CENSUS_BLOCKS, "records": MAX_CENSUS_RECORDS, "connected_lava": MAX_CONNECTED_LAVA},
        "saved_material_counts": materials, "direct_tick_removals": removals,
        "protected_geometry": {"corner": corner, "dimensions": dimensions, "scope": "Entire combined farm/grid/portal/village volume, including reserved air, doors and entity housing"},
        "protected_direct_tick_overlaps": overlaps, "connected_lava_replacements": connected,
        "protected_connected_lava": protected_lava,
        "snapshot_hashes": world.snapshot_hashes(), "inspected_chunks": inspected_chunks,
        "unknown_operations": unknowns,
    }))
}

/// Render a census using the established plan prefix and sorted JSON keys.
pub fn census_report(census: &Value) -> String {
    let mut census = census.clone();
    census.sort_all_objects();
    let mut encoded = String::new();
    if let Some(fields) = census.as_object() {
        encoded.push('{');
        for (index, (key, value)) in fields.iter().enumerate() {
            if index != 0 {
                encoded.push(',');
            }
            write!(&mut encoded, "{}:", json!(key)).unwrap();
            if let ("saved_material_counts", Some(counts)) = (key.as_str(), value.as_object()) {
                // Python sorts the integer state keys before converting them to JSON strings.
                let mut counts: Vec<_> = counts.iter().collect();
                counts.sort_by_key(|(state, _)| state.parse::<u16>().ok());
                encoded.push('{');
                for (index, (state, count)) in counts.into_iter().enumerate() {
                    if index != 0 {
                        encoded.push(',');
                    }
                    write!(&mut encoded, "{}:{count}", json!(state)).unwrap();
                }
                encoded.push('}');
            } else {
                write!(&mut encoded, "{value}").unwrap();
            }
        }
        encoded.push('}');
    } else {
        encoded = census.to_string();
    }
    let mut report = String::from(concat!(
        "Saved material census: INCOMPLETE for future RNG synchronization. No save is edited.\n",
        "Direct native tick flags are potential consumers, not proof of a World.rand draw. ",
        "Removal/replacement coordinates exclude the protected combined build volume.\n",
        "Saved census JSON:\n",
    ));
    for ch in encoded.chars() {
        if (' '..='~').contains(&ch) {
            report.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(&mut report, "\\u{unit:04x}").expect("writing to a String cannot fail");
            }
        }
    }
    report.push_str("\n\n");
    report
}

fn matches_setting(values: &Value, key: &str, expected: &str) -> bool {
    values
        .get(key)
        .is_none_or(|value| value.as_str() == Some(expected))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::String(value) => !value.is_empty(),
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::Array(values) => !values.is_empty(),
        Value::Object(values) => !values.is_empty(),
    }
}

/// Read the generated Gold ticking prefix as `(chunk X, chunk Z, exclusive Y)`.
pub fn gold_tick_prefix(plan: &str) -> Result<Vec<(i32, i32, u32)>> {
    let rows: Vec<_> = TICK.captures_iter(plan).collect();
    let mut targets = rows.iter().filter(|row| row.get(4).is_some());
    let (Some(target), None, Some(height)) =
        (targets.next(), targets.next(), PORTAL_HEIGHT.captures(plan))
    else {
        return Err("Generated cleanup requires the derived Overworld portal tick order; manual trace cleanup is unavailable.".into());
    };
    let rank: usize = target[1].parse()?;
    let bottom: u32 = height[1].parse()?;
    let top: u32 = height[2].parse()?;
    if bottom > top || top > 255 {
        return Err("Invalid portal height range.".into());
    }
    let prefix = rows.get(..rank).ok_or("Incomplete portal tick prefix.")?;
    if prefix.last().and_then(|row| row.get(4)).is_none() {
        return Err("Incomplete portal tick prefix.".into());
    }
    let mut seen = HashSet::new();
    prefix
        .iter()
        .enumerate()
        .map(|(index, row)| {
            if row[1].parse::<usize>()? != index + 1 {
                return Err("Incomplete portal tick prefix.".into());
            }
            let max_y = if row.get(4).is_some() {
                bottom / 16 * 16
            } else {
                256
            };
            let chunk = (row[2].parse()?, row[3].parse()?);
            if !seen.insert(chunk) {
                return Err("Saved census incomplete: duplicate ticking chunks.".into());
            }
            Ok((chunk.0, chunk.1, max_y))
        })
        .collect()
}

fn footprint(mode: &str, plan: &str) -> Result<Vec<Column>> {
    if mode == "Gold" {
        return Ok(gold_tick_prefix(plan)?
            .into_iter()
            .map(|(x, z, height)| Column { x, z, height })
            .collect());
    }
    if mode != "Iron" {
        return Err("Generated cleanup supports Iron and Overworld Pigman only.".into());
    }

    let (Some(position), Some(view)) = (IRON_PLAYER.captures(plan), IRON_VIEW.captures(plan))
    else {
        return Err("Iron census footprint unknown: explicit player position and server view distance are required; seed cannot supply them.".into());
    };
    let [px, _, pz] = [
        position[1].parse::<f64>()?,
        position[2].parse::<f64>()?,
        position[3].parse::<f64>()?,
    ];
    let to_chunk = |coordinate: f64| -> Result<i32> {
        if !coordinate.is_finite()
            || coordinate < f64::from(i32::MIN)
            || coordinate > f64::from(i32::MAX)
        {
            return Err(COORDINATE_ERROR.into());
        }
        Ok((coordinate / 16.0).floor() as i32)
    };
    let (cx, cz) = (to_chunk(px)?, to_chunk(pz)?);
    // Centers more than eight chunks away can never pass the strict native radius.
    let view = view[1].parse::<u64>()?.min(8) as i32;
    let mut columns = Vec::new();
    for x in cx - view..=cx + view {
        for z in cz - view..=cz + view {
            let dx = f64::from(x) * 16.0 + 8.0 - px;
            let dz = f64::from(z) * 16.0 + 8.0 - pz;
            if dx * dx + dz * dz < 16384.0 {
                columns.push(Column { x, z, height: 256 });
            }
        }
    }
    Ok(columns)
}

/// Return the Gold or Iron ticking footprint as `(chunk X, exclusive Y, chunk Z)`.
pub fn ticking_footprint(mode: &str, plan: &str) -> Result<Vec<(i32, i32, i32)>> {
    footprint(mode, plan)?
        .into_iter()
        .map(|column| Ok((column.x, i32::try_from(column.height)?, column.z)))
        .collect()
}

fn visit_blocks(
    world: &mut SavedWorld,
    columns: &[Column],
    mut visit: impl FnMut(Point, u16) -> Result<()>,
) -> Result<()> {
    for column in columns {
        let x = column.x.checked_mul(16).ok_or(COORDINATE_ERROR)?;
        let z = column.z.checked_mul(16).ok_or(COORDINATE_ERROR)?;
        let chunk = world.chunk(column.x, column.z)?;
        for (&section_y, section) in chunk.sections() {
            let y = u32::from(section_y) * 16;
            let rows = column.height.saturating_sub(y).min(16);
            for (index, (block, data)) in section.blocks().take(rows as usize * 256).enumerate() {
                let index = index as i32;
                visit(
                    [x + index % 16, y as i32 + index / 256, z + index / 16 % 16],
                    block * 16 + u16::from(data),
                )?;
            }
        }
    }
    Ok(())
}

/// Return the initial lava blocks and all saved lava connected to them by a
/// face. Initial positions must already be known lava. Missing neighboring
/// chunks and inventories above 50,000 connected blocks are errors.
pub fn connected_lava(
    world: &mut SavedWorld,
    initial: impl IntoIterator<Item = [i32; 3]>,
) -> Result<BTreeSet<[i32; 3]>> {
    let mut pending = VecDeque::new();
    let mut body = BTreeSet::new();
    for position in initial {
        if body.insert(position) {
            if body.len() > MAX_CONNECTED_LAVA {
                return Err(LAVA_BUDGET.into());
            }
            pending.push_back(position);
        }
    }
    let mut seen: HashSet<_> = pending.iter().copied().collect();
    const DIRECTIONS: [(usize, i32); 6] = [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)];
    while let Some(current) = pending.pop_front() {
        for (axis, step) in DIRECTIONS {
            let mut point = current;
            point[axis] = point[axis].checked_add(step).ok_or(COORDINATE_ERROR)?;
            let [x, y, z] = point;
            if !(0..256).contains(&y) || !seen.insert(point) {
                continue;
            }
            if matches!(world.block(x, y, z)?.0, 10 | 11) {
                body.insert(point);
                if body.len() > MAX_CONNECTED_LAVA {
                    return Err(LAVA_BUDGET.into());
                }
                pending.push_back(point);
            }
        }
    }
    Ok(body)
}

fn world_settings(world: &SavedWorld) -> Result<Map<String, Value>> {
    let mut settings: Map<_, _> = SETTINGS
        .into_iter()
        .map(|key| {
            Ok((
                key.into(),
                world
                    .settings()
                    .get(key)
                    .map(setting_value)
                    .transpose()?
                    .unwrap_or(Value::Null),
            ))
        })
        .collect::<Result<_>>()?;
    let mut rules = Map::new();
    if let Some(Tag::Compound(saved_rules)) = world.settings().get("GameRules") {
        for (key, value) in saved_rules {
            rules.insert(key.clone(), setting_value(value)?);
        }
    }
    settings.insert("GameRules".into(), Value::Object(rules));
    Ok(settings)
}

fn setting_value(value: &Tag) -> Result<Value> {
    match value {
        Tag::Byte(v) => Ok(json!(v)),
        Tag::Short(v) => Ok(json!(v)),
        Tag::Int(v) => Ok(json!(v)),
        Tag::Long(v) => Ok(json!(v)),
        Tag::String(v) => Ok(json!(v)),
        Tag::Float(v) if v.is_finite() => Ok(json!(f64::from(*v))),
        Tag::Double(v) if v.is_finite() => Ok(json!(v)),
        _ => Err("Saved census contains an unsupported world setting value.".into()),
    }
}
