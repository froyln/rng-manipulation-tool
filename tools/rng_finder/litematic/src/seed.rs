use super::{
    build_root, difference, encode_nbt, legacy_palette,
    overlays::{marker_palette, marker_zones, measure, read_nbt, update_preview_metadata},
    palette::registered_palette,
    placement, Bounds, Cells, Palette, Point, Region, Result, MAX_REGIONS, MAX_VOLUME,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
    path::Path,
};
use valence_nbt::{Compound, Value};

const NO_BUDGET: &str = "No client render budget remains for seed cleanup";
const VOLUME_BUDGET: &str = "Seed cleanup and build exceed the original client render volume";
const RENDER_BUDGET: &str = "Seed cleanup and build exceed the original client render budget";
const GEOGRAPHY_BUDGET: usize = 512;

struct Group {
    bounds: Bounds,
    cells: Cells,
    version: usize,
}

impl Group {
    fn new(cells: Cells) -> Self {
        Self {
            bounds: Bounds::of(cells.keys().copied()),
            cells,
            version: 0,
        }
    }
}

fn union(left: Bounds, right: Bounds) -> Bounds {
    Bounds {
        low: std::array::from_fn(|i| left.low[i].min(right.low[i])),
        high: std::array::from_fn(|i| left.high[i].max(right.high[i])),
    }
}

fn box_volume(bounds: Bounds) -> i128 {
    (0..3)
        .map(|i| i128::from(bounds.high[i]) - i128::from(bounds.low[i]) + 1)
        .product()
}

// Equal costs use the original bucket ordering. Versions invalidate pairs after a merge.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Pair {
    cost: i128,
    left: usize,
    right: usize,
    left_version: usize,
    right_version: usize,
}

impl Pair {
    fn new(groups: &BTreeMap<usize, Group>, left: usize, right: usize) -> Self {
        let a = &groups[&left];
        let b = &groups[&right];
        Self {
            cost: box_volume(union(a.bounds, b.bounds))
                - box_volume(a.bounds)
                - box_volume(b.bounds),
            left,
            right,
            left_version: a.version,
            right_version: b.version,
        }
    }

    fn current(&self, groups: &BTreeMap<usize, Group>) -> bool {
        groups
            .get(&self.left)
            .is_some_and(|g| g.version == self.left_version)
            && groups
                .get(&self.right)
                .is_some_and(|g| g.version == self.right_version)
    }
}

fn merge_groups(groups: &mut BTreeMap<usize, Group>, max_regions: usize) {
    if groups.len() <= max_regions {
        return;
    }
    let mut pairs = BinaryHeap::new();
    for &right in groups.keys() {
        for (&left, _) in groups.range(..right) {
            pairs.push(Reverse(Pair::new(groups, left, right)));
        }
    }
    while groups.len() > max_regions {
        let pair = loop {
            let Reverse(pair) = pairs.pop().expect("every current pair has been added");
            if pair.current(groups) {
                break pair;
            }
        };
        let right = groups.remove(&pair.right).expect("right group is current");
        let left = groups.get_mut(&pair.left).expect("left group is current");
        left.bounds = union(left.bounds, right.bounds);
        left.cells.extend(right.cells);
        left.version += 1;
        for &other in groups.keys().filter(|&&idx| idx != pair.left) {
            pairs.push(Reverse(Pair::new(
                groups,
                pair.left.min(other),
                pair.left.max(other),
            )));
        }
    }
}

/// Merge sparse marker groups by the smallest added region volume and encode every marker.
pub fn seed_marker_regions(
    positions: &BTreeSet<Point>,
    origin: Point,
    max_regions: usize,
    volume_budget: i64,
) -> Result<Compound> {
    if max_regions == 0 || volume_budget < 1 {
        return Err(NO_BUDGET.into());
    }
    let zones = marker_zones(positions);
    if zones.len() > GEOGRAPHY_BUDGET {
        return Err("Seed cleanup geography exceeds the bounded region planner".into());
    }
    let mut groups: BTreeMap<_, _> = zones.into_values().map(Group::new).enumerate().collect();
    merge_groups(&mut groups, max_regions);
    let volumes: Vec<_> = groups
        .values()
        .map(|group| box_volume(group.bounds))
        .collect();
    if volumes.iter().sum::<i128>() > i128::from(volume_budget.min(MAX_VOLUME)) {
        return Err(VOLUME_BUDGET.into());
    }
    let palette = marker_palette("minecraft:concrete");
    let mut regions = Compound::new();
    for (index, (group, volume)) in groups.into_values().zip(volumes).enumerate() {
        let name = format!("Seed_Cleanup_Preview_{:02}", index + 1);
        let position = difference(group.bounds.low, origin)?;
        let size = group.bounds.size()?;
        let region = Region::new(name.clone(), group.cells);
        regions.insert(
            name,
            region.encode(position, size, volume as usize, &palette)?,
        );
    }
    Ok(regions)
}

/// Attach independently switchable seed cleanup preview regions to the original build.
pub fn mark_seed_cleanup(
    artifact: &[u8],
    plan: &str,
    positions: &BTreeSet<Point>,
) -> Result<Vec<u8>> {
    mark_seed_cleanup_with_palette(artifact, plan, positions, legacy_palette)
}

/// Attach seed cleanup preview regions using the supplied tool's reviewed runtime palette.
pub fn mark_registered_seed_cleanup(
    tool: &Path,
    artifact: &[u8],
    plan: &str,
    positions: &BTreeSet<Point>,
) -> Result<Vec<u8>> {
    mark_seed_cleanup_with_palette(artifact, plan, positions, registered_palette(tool)?)
}

fn mark_seed_cleanup_with_palette(
    artifact: &[u8],
    plan: &str,
    positions: &BTreeSet<Point>,
    resolve: impl FnOnce(BTreeSet<u16>) -> Result<Palette>,
) -> Result<Vec<u8>> {
    if positions.is_empty() {
        return Ok(artifact.to_vec());
    }
    let (mut build, name) = read_nbt(artifact)?;
    let origin = placement(plan, "Combined schematic minimum corner")
        .map_err(|_| "Seed cleanup requires the original build placement anchor")?;
    if !build.contains_key("Regions") {
        if name != "Schematic" {
            return Err("Invalid schematic NBT".into());
        }
        build = build_root(build, origin, &[], resolve)?.0;
    }
    let Some(Value::Compound(regions)) = build.get_mut("Regions") else {
        return Err("Missing litematic regions".into());
    };
    if regions
        .iter()
        .any(|(name, _)| name.starts_with("Seed_Cleanup_"))
    {
        return Err("Seed cleanup is already attached; prepare a fresh build".into());
    }
    let (existing_volume, _) = measure(regions, NO_BUDGET)?;
    regions.extend(seed_marker_regions(
        positions,
        origin,
        MAX_REGIONS - regions.len(),
        MAX_VOLUME - existing_volume,
    )?);
    let (volume, size) = measure(regions, RENDER_BUDGET)?;
    let count = regions.len();
    update_preview_metadata(
        &mut build,
        "RNG build and seed-predicted cleanup",
        "Seed_Cleanup_Preview regions are predicted replacements; verify preimages and unresolved boundaries before editing.",
        positions.len(),
        count,
        volume,
        size,
    )?;
    encode_nbt(&build)
}
