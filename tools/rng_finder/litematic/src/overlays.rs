use super::{
    build_root, difference, encode_nbt, legacy_palette, palette::registered_palette, placement,
    volume, xyz, Bounds, Cells, Palette, Point, Region, Result, AXES, MAX_REGIONS, MAX_VOLUME,
};
use flate2::read::MultiGzDecoder;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};
use valence_nbt::{compound, Compound, Value};

const CLEANUP_BUDGET: &str =
    "Cleanup regions exceed the client render budget; use a smaller validated cleanup area.";
const CLEARANCE_BUDGET: &str =
    "RNG build and terrain-removal subregions exceed the original client render budget.";
const INCOMPLETE: &str = "Terrain removal coordinates do not match the scanned clearance count.";

struct Overlay {
    regions: Compound,
    volume: i64,
    largest: i64,
}

pub(super) fn marker_palette(block: &str) -> Palette {
    Palette::from([
        (0, compound! {"Name" => "minecraft:air"}),
        (
            1,
            compound! {
                "Name" => block,
                "Properties" => compound! {"color" => "red"},
            },
        ),
    ])
}

pub(super) fn marker_zones(positions: &BTreeSet<Point>) -> BTreeMap<(i32, i32), Cells> {
    let mut zones = BTreeMap::<(i32, i32), Cells>::new();
    for &p in positions {
        zones
            .entry((p[0].div_euclid(64), p[2].div_euclid(64)))
            .or_default()
            .insert(p, 1);
    }
    zones
}

fn overlay(
    positions: &BTreeSet<Point>,
    origin: Point,
    block: &str,
    prefix: &str,
) -> Result<Overlay> {
    let palette = marker_palette(block);
    let zones = marker_zones(positions);
    if zones.len() > MAX_REGIONS {
        return Err(CLEANUP_BUDGET.into());
    }
    let mut regions = Compound::new();
    let mut total_volume = 0i64;
    let mut largest = 0i64;
    for (index, cells) in zones.into_values().enumerate() {
        let name = format!("{prefix}_{:02}", index + 1);
        let region = Region::new(name.clone(), cells);
        let size = region.bounds.size().map_err(|_| CLEANUP_BUDGET)?;
        let v = volume(size).ok_or(CLEANUP_BUDGET)?;
        if v > MAX_VOLUME - total_volume {
            return Err(CLEANUP_BUDGET.into());
        }
        total_volume += v;
        largest = largest.max(v);
        let position = difference(region.bounds.low, origin)?;
        regions.insert(name, region.encode(position, size, v as usize, &palette)?);
    }
    Ok(Overlay {
        regions,
        volume: total_volume,
        largest,
    })
}

/// Write standalone red-wool cleanup markers and return the largest allocated region volume.
pub fn cleanup_litematic(positions: &BTreeSet<Point>) -> Result<(super::Build, i64)> {
    if positions.is_empty() {
        return Err("No cleanup positions to export".into());
    }
    let bounds = Bounds::of(positions.iter().copied());
    let origin = bounds.low;
    let Overlay {
        regions,
        volume,
        largest,
    } = overlay(positions, origin, "minecraft:wool", "Cleanup")?;
    let count = regions.len();
    let enclosing_size = bounds.size()?;
    let metadata = compound! {
        "Name" => "RNG cleanup markers",
        "Author" => "Threadstone research",
        "Description" => "Red wool cleanup preview; farm is a separate schematic.",
        "RegionCount" => count as i32,
        "TimeCreated" => 0_i64,
        "TimeModified" => 0_i64,
        "TotalBlocks" => positions.len() as i64,
        "TotalVolume" => volume,
        "EnclosingSize" => xyz(enclosing_size),
    };
    let root = compound! {"Version" => 4, "MinecraftDataVersion" => 1343, "Metadata" => metadata, "Regions" => regions};
    Ok((
        super::Build {
            bytes: encode_nbt(&root)?,
            origin,
            count,
            volume,
            enclosing_size,
        },
        largest,
    ))
}

fn parse_plan(plan: &str) -> Result<BTreeSet<Point>> {
    let point = Regex::new(r"(?m)^  clear block ID \d+ at \((-?\d+), (-?\d+), (-?\d+)\)$")?;
    let count = Regex::new(r"(?m)^Terrain clearance blocks: (\d+)$")?;
    let count = count.captures(plan).and_then(|entry| entry.get(1));
    let count = count.ok_or(INCOMPLETE)?.as_str().parse::<usize>()?;
    let positions = point
        .captures_iter(plan)
        .map(|c| Ok([c[1].parse()?, c[2].parse()?, c[3].parse()?]))
        .collect::<Result<BTreeSet<_>>>()?;
    if positions.is_empty() || positions.len() != count {
        return Err(INCOMPLETE.into());
    }
    Ok(positions)
}

pub(super) fn read_nbt(schematic: &[u8]) -> Result<(Compound, String)> {
    const MAX_NBT: usize = 320_000_000;
    let mut raw = Vec::new();
    MultiGzDecoder::new(schematic)
        .take(MAX_NBT as u64 + 1)
        .read_to_end(&mut raw)?;
    if raw.len() > MAX_NBT {
        return Err("Schematic exceeds supported size".into());
    }
    let mut data = raw.as_slice();
    let result = valence_nbt::from_binary(&mut data)?;
    if !data.is_empty() {
        return Err("Trailing NBT data".into());
    }
    Ok(result)
}

fn coordinate(region: &Compound, key: &str) -> Result<Point> {
    let Some(Value::Compound(coords)) = region.get(key) else {
        return Err(format!("Invalid litematic region {key}").into());
    };
    let mut point = [0; 3];
    for (i, axis) in AXES.into_iter().enumerate() {
        let Some(Value::Int(coord)) = coords.get(axis) else {
            return Err(format!("Invalid litematic region {key}").into());
        };
        point[i] = *coord;
    }
    Ok(point)
}

pub(super) fn measure(regions: &Compound, budget: &str) -> Result<(i64, Point)> {
    if regions.len() > MAX_REGIONS {
        return Err(budget.into());
    }
    if regions.is_empty() {
        return Ok((0, [0; 3]));
    }
    let mut total = 0i64;
    let mut low = [i64::MAX; 3];
    let mut high = [i64::MIN; 3];
    for (_, value) in regions {
        let Value::Compound(region) = value else {
            return Err("Invalid litematic region".into());
        };
        let size = coordinate(region, "Size")?;
        if size.iter().any(|&n| n <= 0) {
            return Err("Invalid litematic region size".into());
        }
        let position = coordinate(region, "Position")?;
        let v = volume(size).ok_or(budget)?;
        if v > MAX_VOLUME - total {
            return Err(budget.into());
        }
        total += v;
        for i in 0..3 {
            low[i] = low[i].min(i64::from(position[i]));
            high[i] = high[i].max(i64::from(position[i]) + i64::from(size[i]));
        }
    }
    let mut size = [0; 3];
    for i in 0..3 {
        size[i] = (high[i] - low[i]).try_into()?;
    }
    Ok((total, size))
}

pub(super) fn update_preview_metadata(
    build: &mut Compound,
    name: &str,
    description: &str,
    added_blocks: usize,
    count: usize,
    volume: i64,
    size: Point,
) -> Result<()> {
    let Some(Value::Compound(metadata)) = build.get_mut("Metadata") else {
        return Err("Missing litematic metadata".into());
    };
    let blocks = match metadata.get("TotalBlocks") {
        Some(Value::Long(blocks)) => *blocks,
        Some(Value::Int(blocks)) => i64::from(*blocks),
        _ => return Err("Missing litematic block count".into()),
    };
    let blocks = blocks
        .checked_add(added_blocks as i64)
        .ok_or("Invalid litematic block count")?;
    let Some(Value::Compound(enclosing)) = metadata.get_mut("EnclosingSize") else {
        return Err("Missing litematic enclosing size".into());
    };
    for (axis, dimension) in AXES.into_iter().zip(size) {
        enclosing.insert(axis, dimension);
    }
    metadata.insert("Name", name);
    metadata.insert("Description", description);
    metadata.insert("RegionCount", count as i32);
    metadata.insert("TotalBlocks", blocks);
    metadata.insert("TotalVolume", volume);
    Ok(())
}

/// Add the exact terrain-removal voxels as independently switchable concrete regions.
pub fn mark_clearance(schematic: &[u8], plan: &str) -> Result<(Vec<u8>, String)> {
    mark_clearance_with_palette(schematic, plan, legacy_palette)
}

/// Add terrain-removal preview regions using the supplied tool's reviewed runtime palette.
pub fn mark_registered_clearance(
    tool: &Path,
    schematic: &[u8],
    plan: &str,
) -> Result<(Vec<u8>, String)> {
    mark_clearance_with_palette(schematic, plan, registered_palette(tool)?)
}

fn mark_clearance_with_palette(
    schematic: &[u8],
    plan: &str,
    resolve: impl FnOnce(BTreeSet<u16>) -> Result<Palette>,
) -> Result<(Vec<u8>, String)> {
    let positions = parse_plan(plan)?;
    let (mut build, name) = read_nbt(schematic)?;
    let origin = if build.contains_key("Regions") {
        placement(plan, "Litematic placement origin")?
    } else {
        if name != "Schematic" {
            return Err("Invalid schematic NBT".into());
        }
        let origin = placement(plan, "Combined schematic minimum corner")?;
        build = build_root(build, origin, &[], resolve)?.0;
        origin
    };
    let overlay = overlay(
        &positions,
        origin,
        "minecraft:concrete",
        "Terrain_Clearance",
    )?;
    let Some(Value::Compound(regions)) = build.get_mut("Regions") else {
        return Err("Missing litematic regions".into());
    };
    regions.extend(overlay.regions);
    let (volume, size) = measure(regions, CLEARANCE_BUDGET)?;
    let count = regions.len();
    update_preview_metadata(
        &mut build,
        "RNG build and terrain-removal preview",
        "Disable Terrain_Clearance regions before placing the farm. Red concrete marks terrain to remove.",
        positions.len(),
        count,
        volume,
        size,
    )?;
    let [x, y, z] = origin;
    let [w, h, d] = size;
    let plan = plan.replace("Combined dimensions:", "Farm template dimensions:");
    let summary = format!(concat!(
        "Terrain removal overlay: {} exact red-concrete markers in separate Terrain_Clearance subregions.\n",
        "ONE FILE: rng-combined.litematic contains the intact RNG build and the terrain-removal preview.\n",
        "Litematic placement origin: {}, {}, {} (unchanged farm anchor)\n",
        "Combined dimensions: {} x {} x {} (enclosing subregion size)\n",
        "Subregions: {}; total allocated region volume: {}.\n",
        "Terrain_Clearance subregions are PREVIEW ONLY. Use them to locate terrain to remove or drain, then disable them before building or pasting RNG_Build subregions. Do not paste all regions together.\n",
        "The preview can overlap final farm blocks. Clear the marked terrain first; keep the final farm blocks at those coordinates. Remove any temporary red-concrete markers before operating the farm.\n",
        "Gold Cleanup subregions contain permanent RNG-consumer replacements. Keep them separate from temporary Terrain_Clearance previews; disable only Terrain_Clearance before final farm placement. At shared coordinates, the permanent Cleanup replacement remains after excavation.\n",
        "Keep relative subregion offsets unchanged and paste the farm with AIR IGNORED. These markers require removal, unlike Gold's permanent RNG-consumer replacements. No world blocks are edited by export.\n\n",
        "{}",
    ), positions.len(), x, y, z, w, h, d, count, volume, plan);
    Ok((encode_nbt(&build)?, summary))
}
