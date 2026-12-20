//! Legacy 1.12 schematic to Litematica v4. Local voxel coordinates are X-fastest.
use flate2::{write::GzEncoder, Compression};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use valence_nbt::{compound, Compound, List, Value};

mod overlays;
mod palette;
mod seed;

pub use overlays::{cleanup_litematic, mark_clearance, mark_registered_clearance};
pub use palette::{
    generated_palette_properties, legacy_palette, legacy_tick_flags, PaletteProperties,
};
pub use seed::{mark_registered_seed_cleanup, mark_seed_cleanup, seed_marker_regions};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub type Point = [i32; 3];
pub type Palette = BTreeMap<u16, Compound>;
type Cells = HashMap<Point, u16>;

const AXES: [&str; 3] = ["x", "y", "z"];
const RED: u16 = 251 * 16 + 14;
const BUDGET: &str = "Combined subregions exceed the original client render budget";
const MAX_VOLUME: i64 = 16_777_216;
const MAX_REGIONS: usize = 32;

pub struct Build {
    pub bytes: Vec<u8>,
    pub origin: Point,
    pub count: usize,
    pub volume: i64,
    pub enclosing_size: Point,
}

fn xyz([x, y, z]: Point) -> Compound {
    compound! {"x"=>x,"y"=>y,"z"=>z}
}

fn volume(size: Point) -> Option<i64> {
    size.into_iter()
        .try_fold(1i64, |v, n| v.checked_mul(i64::from(n)))
}

fn encode_nbt(root: &Compound) -> Result<Vec<u8>> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    valence_nbt::to_binary(root, &mut gzip, "")?;
    Ok(gzip.finish()?)
}

fn placement(plan: &str, label: &str) -> Result<Point> {
    let re = Regex::new(&format!(r"{label}: (-?\d+), (-?\d+), (-?\d+)"))?;
    let coords = re
        .captures(plan)
        .ok_or_else(|| format!("Missing {label}"))?;
    Ok([coords[1].parse()?, coords[2].parse()?, coords[3].parse()?])
}

fn difference(a: Point, b: Point) -> Result<Point> {
    let mut result = [0; 3];
    for i in 0..3 {
        result[i] = a[i].checked_sub(b[i]).ok_or("Region offset overflow")?;
    }
    Ok(result)
}

#[derive(Clone, Copy)]
struct Bounds {
    low: Point,
    high: Point,
}
impl Bounds {
    fn of(points: impl Iterator<Item = Point>) -> Self {
        let mut b = Self {
            low: [i32::MAX; 3],
            high: [i32::MIN; 3],
        };
        for p in points {
            for (i, n) in p.into_iter().enumerate() {
                b.low[i] = b.low[i].min(n);
                b.high[i] = b.high[i].max(n);
            }
        }
        b
    }
    fn contains(self, p: Point) -> bool {
        (0..3).all(|i| self.low[i] <= p[i] && p[i] <= self.high[i])
    }
    fn intersects(self, other: &Self) -> bool {
        (0..3).all(|i| self.low[i] <= other.high[i] && self.high[i] >= other.low[i])
    }
    fn size(self) -> Result<Point> {
        let mut d = difference(self.high, self.low)?;
        for v in &mut d {
            *v = v.checked_add(1).ok_or(BUDGET)?;
        }
        Ok(d)
    }
}

fn pack(cells: &Cells, ids: &[u16], low: Point, size: Point, volume: usize) -> Vec<i64> {
    let bits = (usize::BITS - (ids.len() - 1).leading_zeros()) as usize;
    let bits = bits.max(2);
    let mut words = vec![0i64; (volume * bits).div_ceil(64)];
    for (&[x, y, z], v) in cells {
        let (x, y, z) = (x - low[0], y - low[1], z - low[2]);
        let index = (y * size[2] + z) * size[0] + x;
        let offset = index as usize * bits;
        let (word, shift) = (offset / 64, offset % 64);
        let id = ids.binary_search(v).expect("palette includes every cell") as i64;
        words[word] |= id << shift;
        if shift + bits > 64 {
            words[word + 1] |= id >> (64 - shift);
        }
    }
    words
}

fn compounds(root: &Compound, key: &str) -> Result<Vec<Compound>> {
    match root.get(key) {
        Some(Value::List(List::Compound(items))) => Ok(items.clone()),
        Some(Value::List(list)) if list.is_empty() => Ok(vec![]),
        _ => Err(format!("Invalid schematic {key}").into()),
    }
}

fn tile_position(tile: &Compound, origin: Point) -> Result<Point> {
    let mut point = origin;
    for (i, key) in AXES.iter().enumerate() {
        let Some(Value::Int(v)) = tile.get(*key) else {
            return Err("Invalid tile position".into());
        };
        point[i] = point[i].checked_add(*v).ok_or("Tile position overflow")?;
    }
    Ok(point)
}

fn villager(entity: &Compound, origin: Point) -> Result<[f64; 3]> {
    let error = "Unsupported schematic entity; cannot safely relocate it";
    let Some(Value::List(List::Double(pos))) = entity.get("Pos") else {
        return Err(error.into());
    };
    if pos.len() != 3
        || !pos.iter().all(|v| v.is_finite())
        || !matches!(entity.get("id"),Some(Value::String(id)) if id=="minecraft:villager")
        || ["Passengers", "Leash", "UUID", "UUIDMost", "UUIDLeast"]
            .iter()
            .any(|k| entity.contains_key(*k))
    {
        return Err(error.into());
    }
    Ok(std::array::from_fn(|i| pos[i] + f64::from(origin[i])))
}

struct Region {
    name: String,
    cells: Cells,
    bounds: Bounds,
    tiles: Vec<Compound>,
    entities: Vec<Compound>,
}

impl Region {
    fn new(name: String, cells: Cells) -> Self {
        Self {
            name,
            bounds: Bounds::of(cells.keys().copied()),
            cells,
            tiles: vec![],
            entities: vec![],
        }
    }

    fn encode(
        self,
        position: Point,
        size: Point,
        volume: usize,
        palette: &Palette,
    ) -> Result<Compound> {
        let ids = std::iter::once(0)
            .chain(self.cells.values().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let words = pack(&self.cells, &ids, self.bounds.low, size, volume);
        let states = ids
            .iter()
            .map(|id| palette.get(id).cloned().ok_or("Missing native block state"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(compound! {
            "Position"=>xyz(position),
            "Size"=>xyz(size),
            "BlockStatePalette"=>List::Compound(states),
            "BlockStates"=>Value::LongArray(words),
            "TileEntities"=>List::Compound(self.tiles),
            "Entities"=>List::Compound(self.entities),
            "PendingBlockTicks"=>List::Compound(vec![]),
        })
    }
}

fn sections(root: &Compound, origin: Point) -> Result<BTreeMap<i32, Cells>> {
    let dim = |k| match root.get(k) {
        Some(Value::Short(n)) if *n > 0 => Ok(*n as usize),
        _ => Err("Invalid schematic dimensions"),
    };
    let (w, h, d) = (dim("Width")?, dim("Height")?, dim("Length")?);
    let Some(Value::ByteArray(blocks)) = root.get("Blocks") else {
        return Err("Missing Blocks".into());
    };
    let Some(Value::ByteArray(data)) = root.get("Data") else {
        return Err("Missing Data".into());
    };
    if w.checked_mul(h).and_then(|area| area.checked_mul(d)) != Some(blocks.len())
        || data.len() != blocks.len()
    {
        return Err("Incorrect schematic array length".into());
    }
    for (v, n) in origin.into_iter().zip([w, h, d]) {
        v.checked_add(n as i32 - 1).ok_or("Invalid origin")?;
    }
    let mut farm = BTreeMap::<i32, Cells>::new();
    for (i, &block) in blocks.iter().enumerate() {
        if block == 0 {
            continue;
        }
        let p = [
            origin[0] + (i % w) as i32,
            origin[1] + (i / (w * d)) as i32,
            origin[2] + (i / w % d) as i32,
        ];
        let state = u16::from(block as u8) * 16 + u16::from(data[i] as u8);
        farm.entry(p[1].div_euclid(16))
            .or_default()
            .insert(p, state);
    }
    Ok(farm)
}

fn group(root: &Compound, origin: Point, replacements: &[Point]) -> Result<Vec<Region>> {
    let mut farm = sections(root, origin)?;
    let mut cleanup = BTreeMap::<(i32, i32), Cells>::new();
    let bounds: BTreeMap<_, _> = farm
        .iter()
        .map(|(&y, cells)| (y, Bounds::of(cells.keys().copied())))
        .collect();
    for &p in replacements {
        let y = p[1].div_euclid(16);
        if bounds.get(&y).is_some_and(|b| b.contains(p)) {
            let cells = farm.get_mut(&y).unwrap();
            if let Some(&old) = cells.get(&p) {
                if !matches!(
                    old / 16,
                    2 | 6
                        | 10
                        | 11
                        | 18
                        | 31
                        | 32
                        | 37
                        | 38
                        | 39
                        | 40
                        | 51
                        | 59
                        | 104
                        | 105
                        | 106
                        | 110
                        | 115
                        | 127
                        | 141
                        | 142
                        | 161
                        | 175
                        | 200
                        | 207
                        | 212
                ) {
                    return Err(format!("Red-concrete replacement conflicts with a functional build block at ({}, {}, {})",p[0],p[1],p[2]).into());
                }
            }
            cells.insert(p, RED);
        } else {
            cleanup
                .entry((p[0].div_euclid(64), p[2].div_euclid(64)))
                .or_default()
                .insert(p, RED);
        }
    }
    if farm.len() + cleanup.len() > MAX_REGIONS {
        return Err(BUDGET.into());
    }
    let mut sections: BTreeMap<_, _> = farm
        .into_iter()
        .map(|(y, cells)| (y, Region::new(format!("RNG_Build_Y{}", y * 16), cells)))
        .collect();
    for mut tile in compounds(root, "TileEntities")? {
        let p = tile_position(&tile, origin)?;
        if let Some(region) = sections
            .get_mut(&p[1].div_euclid(16))
            .filter(|r| r.bounds.contains(p))
        {
            for (key, v) in AXES.into_iter().zip(difference(p, region.bounds.low)?) {
                tile.insert(key, v);
            }
            region.tiles.push(tile);
        }
    }
    for mut entity in compounds(root, "Entities")? {
        let abs = villager(&entity, origin)?;
        let sy = (abs[1] / 16.).floor() as i32;
        let r = sections
            .get_mut(&sy)
            .ok_or("Schematic entity has no owning build section")?;
        let pos = (0..3)
            .map(|i| abs[i] - f64::from(r.bounds.low[i]))
            .collect();
        entity.insert("Pos", List::Double(pos));
        r.entities.push(entity);
    }
    let mut regions: Vec<_> = sections.into_values().collect();
    for (i, cells) in cleanup.into_values().enumerate() {
        let r = Region::new(format!("Cleanup_{:02}", i + 1), cells);
        if regions
            .iter()
            .any(|other| r.bounds.intersects(&other.bounds))
        {
            return Err("Cleanup zones overlap a build subregion; inspect this placement".into());
        }
        regions.push(r);
    }
    if regions.is_empty() {
        return Err("No build or replacement blocks to export".into());
    }
    Ok(regions)
}

pub fn convert(
    schematic: &[u8],
    plan: &str,
    replacements: &[Point],
    resolve: impl FnOnce(BTreeSet<u16>) -> Result<Palette>,
) -> Result<Build> {
    let origin = placement(plan, "Combined schematic minimum corner")?;
    let root = rng_finder::decode_schematic(schematic)?;
    let (result, count, volume, enclosing_size) = build_root(root, origin, replacements, resolve)?;
    Ok(Build {
        bytes: encode_nbt(&result)?,
        origin,
        count,
        volume,
        enclosing_size,
    })
}

fn build_root(
    schematic: Compound,
    origin: Point,
    replacements: &[Point],
    resolve: impl FnOnce(BTreeSet<u16>) -> Result<Palette>,
) -> Result<(Compound, usize, i64, Point)> {
    let groups = group(&schematic, origin, replacements)?;
    drop(schematic);
    let bounds = Bounds::of(groups.iter().flat_map(|r| [r.bounds.low, r.bounds.high]));
    let mut total_volume = 0i64;
    let mut layouts = Vec::with_capacity(groups.len());
    for group in &groups {
        let size = group.bounds.size().map_err(|_| BUDGET)?;
        let region_volume = volume(size).ok_or(BUDGET)?;
        if region_volume > MAX_VOLUME - total_volume {
            return Err(BUDGET.into());
        }
        total_volume += region_volume;
        layouts.push((
            difference(group.bounds.low, origin)?,
            size,
            region_volume as usize,
        ));
    }
    let enclosing_size = bounds.size()?;
    let ids = std::iter::once(0)
        .chain(groups.iter().flat_map(|r| r.cells.values().copied()))
        .collect();
    let palette = resolve(ids)?;
    let mut regions = Compound::new();
    let mut blocks = 0i64;
    for (group, (position, size, region_volume)) in groups.into_iter().zip(layouts) {
        blocks += group.cells.len() as i64;
        regions.insert(
            group.name.clone(),
            group.encode(position, size, region_volume, &palette)?,
        );
    }
    let count = regions.len();
    let metadata = compound! {
        "Name"=>"Pigman RNG build and replacements",
        "Author"=>"Threadstone research",
        "Description"=>"Complete RNG build and voxel-exact red-concrete replacements in one file.",
        "RegionCount"=>count as i32,"TotalBlocks"=>blocks,"TotalVolume"=>total_volume,
        "TimeCreated"=>0_i64,"TimeModified"=>0_i64,"EnclosingSize"=>xyz(enclosing_size),
    };
    let result = compound! {"Version"=>4,"MinecraftDataVersion"=>1343,"Regions"=>regions,"Metadata"=>metadata};
    Ok((result, count, total_volume, enclosing_size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_uses_local_coordinates_at_integer_limit() {
        let top = i32::MAX;
        let low = [top - 1, 0, top - 1];
        let cells = Cells::from([(low, 16), ([top, 1, top], 16)]);
        assert_eq!(pack(&cells, &[0, 16], low, [2, 2, 2], 8), [0x4001]);
    }
}
