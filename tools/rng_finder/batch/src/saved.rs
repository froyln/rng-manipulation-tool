//! Read-only Anvil verification and permanent replacement markers.
use super::*;
use rng_world::{SavedWorld, TickFlagMapping};
use std::collections::BTreeMap;
use std::fmt::Write as _;

impl Context {
    pub fn world_path(&self) -> Option<&Path> {
        self.values["world"]
            .as_str()
            .filter(|s| !s.is_empty() && matches!(self.mode.as_str(), "Gold" | "Iron"))
            .map(Path::new)
    }
}

pub fn annotate(
    path: &Path,
    mode: &str,
    values: &Value,
    data: Vec<u8>,
    plan: String,
) -> Result<(Vec<u8>, String)> {
    let mut world = SavedWorld::open(path)?;
    let root = rng_finder::decode_schematic(&data)?;
    let dimension = |key: &str| match root.get(key) {
        Some(valence_nbt::Value::Short(v)) if *v > 0 => Ok(i32::from(*v)),
        _ => Err("Saved census requires positive protected build dimensions."),
    };
    let dimensions = [
        dimension("Width")?,
        dimension("Height")?,
        dimension("Length")?,
    ];
    drop(root);
    let census = rng_world::saved_census(&mut world, mode, &plan, dimensions, values, |ids| {
        let digest = inventory::runtime()?;
        let tick_flags = if ids.is_empty() {
            BTreeMap::new()
        } else {
            rng_litematic::legacy_tick_flags(ids, &digest)?
        };
        Ok(TickFlagMapping {
            profile_id: inventory::profile(&digest).into(),
            runtime_sha256: digest,
            tick_flags,
        })
    })?;
    let mut report = rng_world::census_report(&census);
    if mode == "Iron" {
        return Ok((data, report + &plan));
    }
    let (mut positions, rank) = cleanup::cleanup_positions(&mut world, &plan)?;
    for record in census["direct_tick_removals"]
        .as_array()
        .ok_or("Missing census removals")?
    {
        positions
            .entry(serde_json::from_value(record["position"].clone())?)
            .or_insert("native random-tick flag (potential consumer)");
    }
    let corner: [i32; 3] = serde_json::from_value(census["protected_geometry"]["corner"].clone())?;
    positions.retain(|point, _| {
        !(0..3).all(|axis| {
            point[axis] >= corner[axis]
                && point[axis].abs_diff(corner[axis]) < dimensions[axis] as u32
        })
    });
    let points = positions.keys().copied().collect::<Vec<_>>();
    let build = rng_litematic::convert(&data, &plan, &points, rng_litematic::legacy_palette)?;
    let [x, y, z] = build.origin;
    let [w, h, l] = build.enclosing_size;
    writeln!(report, "RNG RED REPLACEMENTS: {} blocks.", positions.len())?;
    writeln!(report,"ONE FILE: rng-combined.litematic contains the complete RNG build AND all red-concrete replacement blocks.")?;
    writeln!(report,"Litematic placement origin: {x}, {y}, {z} (fixed farm anchor; some subregion offsets are negative)")?;
    writeln!(
        report,
        "Combined dimensions: {w} x {h} x {l} (enclosing size only; no dense air box)"
    )?;
    writeln!(
        report,
        "Subregions: {}; total allocated region volume: {}.",
        build.count, build.volume
    )?;
    writeln!(
        report,
        "Saved Overworld: {}; saved world time: {}; checked through portal rank: {rank}.",
        world.path().display(),
        world.time()
    )?;
    report.push_str(concat!(
        "Every red-concrete block occupies an actual block position to remove or safely replace. No outlines or borders are generated.\n",
        "RNG_Build subregions contain the farm. Cleanup subregions contain replacement zones. Replacements inside build bounds are included there to avoid overlapping air regions.\n",
        "Keep all relative subregion positions unchanged. Farm and AFK world coordinates are preserved.\n",
        "Replace grass/mycelium with coarse dirt, lava with inert solids, leaves with player-placed non-decaying leaves, and remove marked fire/growth/unsupported plants.\n",
        "Preview before editing. Paste with AIR IGNORED. Red concrete is nonflammable; it replaces the old cleanup wool too. Saved-block coverage does not verify later changes, scheduled updates or server mods.\n",
    ));
    let mut counts = BTreeMap::new();
    for reason in positions.values() {
        *counts.entry(reason).or_insert(0) += 1;
    }
    for (name, count) in counts {
        writeln!(report, "  {name}: {count}")?;
    }
    report.push('\n');
    report.push_str(
        &plan
            .replace(
                "Combined schematic minimum corner:",
                "Farm template minimum corner (reference only):",
            )
            .replace("Combined dimensions:", "Farm template dimensions:"),
    );
    Ok((build.bytes, report))
}
