use crate::{decode_nbt, inflate_gzip, integer, read_level, Result, COMPRESSED_NBT};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use valence_nbt::{Compound, List, Value};

#[cfg(test)]
#[path = "anvil_tests.rs"]
mod tests;

/// Default maximum number of Anvil chunks inspected per save snapshot.
pub const DEFAULT_MAX_CHUNKS: usize = 512;
const MAX_REGIONS: usize = 32;
const REGION_LIMIT: usize = 64 * 1024 * 1024;
const REGION_TOTAL_LIMIT: usize = 128 * 1024 * 1024;
const CHUNK_LIMIT: usize = 2 * 1024 * 1024;
const SECTOR_BYTES: usize = 4096;
const REGION_BUDGET: &str = "Saved census incomplete: region byte/count cap reached.";

/// A read-only snapshot of Java 1.12.2 Overworld metadata and loaded Anvil regions.
/// Each region is read once and reused for the lifetime of the snapshot.
pub struct SavedWorld {
    path: PathBuf,
    seed: i64,
    time: i64,
    settings: Compound,
    max_chunks: usize,
    snapshot_hashes: BTreeMap<String, String>,
    regions: HashMap<(i32, i32), Vec<u8>>,
    region_bytes: usize,
    chunks: BTreeMap<(i32, i32), Chunk>,
}

impl SavedWorld {
    /// Open the save with [`DEFAULT_MAX_CHUNKS`] as the chunk budget.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_chunk_limit(path, DEFAULT_MAX_CHUNKS)
    }

    /// Open the save with a caller-specified chunk budget. Repeat reads of a
    /// cached chunk use the same slot in that budget.
    pub fn open_with_chunk_limit(path: &Path, max_chunks: usize) -> Result<Self> {
        let mut level = read_level(path)?;
        let time = integer(level.data.get("Time"))
            .ok_or("Invalid world level.dat: Time must be an integer")?;
        let mut settings = Compound::new();
        for name in [
            "generatorName",
            "generatorVersion",
            "generatorOptions",
            "MapFeatures",
            "raining",
            "thundering",
        ] {
            if let Some(value) = level.data.remove(name) {
                settings.insert(name, value);
            }
        }
        settings.insert(
            "GameRules",
            level
                .data
                .remove("GameRules")
                .unwrap_or_else(|| Compound::new().into()),
        );
        Ok(Self {
            path: level.path,
            seed: level.seed,
            time,
            settings,
            max_chunks,
            snapshot_hashes: BTreeMap::from([("level.dat".into(), digest(&level.compressed))]),
            regions: HashMap::new(),
            region_bytes: 0,
            chunks: BTreeMap::new(),
        })
    }

    /// The canonical save directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The signed world creation seed.
    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// The world time stored in `level.dat`.
    pub fn time(&self) -> i64 {
        self.time
    }

    /// Saved generation, weather, and game-rule tags. Missing generation and
    /// weather settings are absent. A missing `GameRules` is an empty compound.
    pub fn settings(&self) -> &Compound {
        &self.settings
    }

    /// The maximum number of distinct chunks this snapshot can inspect.
    pub fn max_chunks(&self) -> usize {
        self.max_chunks
    }

    /// SHA-256 of the exact `level.dat` and region bytes read by this snapshot,
    /// keyed by their paths relative to the save directory.
    pub fn snapshot_hashes(&self) -> &BTreeMap<String, String> {
        &self.snapshot_hashes
    }

    /// The metadata for successfully inspected chunks in `(x, z)` order.
    pub fn inspected_chunks(&self) -> impl Iterator<Item = ((i32, i32), &ChunkMetadata)> {
        self.chunks
            .iter()
            .map(|(&position, chunk)| (position, &chunk.metadata))
    }

    /// Read a chunk by chunk coordinates. Missing region files and unsaved
    /// chunk slots are errors, including when a neighboring block is queried.
    pub fn chunk(&mut self, cx: i32, cz: i32) -> Result<&Chunk> {
        let position = (cx, cz);
        if !self.chunks.contains_key(&position) {
            if self.chunks.len() >= self.max_chunks {
                return Err(
                    "Saved census incomplete: chunk cap reached, including fluid boundary reads."
                        .into(),
                );
            }
            let region = self.region(cx, cz)?;
            let chunk = read_chunk(region, cx, cz)?;
            self.chunks.insert(position, chunk);
        }
        Ok(&self.chunks[&position])
    }

    /// Read a block as `(legacy block ID, metadata)` using world coordinates.
    /// Blocks outside the Overworld height and absent sections are air.
    pub fn block(&mut self, x: i32, y: i32, z: i32) -> Result<(u16, u8)> {
        if !(0..256).contains(&y) {
            return Ok((0, 0));
        }
        let chunk = self.chunk(x.div_euclid(16), z.div_euclid(16))?;
        let Some(section) = chunk.sections.get(&((y / 16) as u8)) else {
            return Ok((0, 0));
        };
        let index = (y % 16 * 256 + z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize;
        Ok(section.block(index))
    }

    fn region(&mut self, cx: i32, cz: i32) -> Result<&[u8]> {
        let (rx, rz) = (cx.div_euclid(32), cz.div_euclid(32));
        let position = (rx, rz);
        if !self.regions.contains_key(&position) {
            let relative = Path::new("region").join(format!("r.{rx}.{rz}.mca"));
            let path = self.path.join(&relative);
            if !path.is_file() {
                return Err(missing_chunk(cx, cz).into());
            }
            if self.regions.len() >= MAX_REGIONS {
                return Err(REGION_BUDGET.into());
            }
            let limit = REGION_LIMIT.min(REGION_TOTAL_LIMIT - self.region_bytes);
            let bytes = read_region(&path, limit)?;
            self.snapshot_hashes
                .insert(relative.to_string_lossy().into_owned(), digest(&bytes));
            self.region_bytes += bytes.len();
            self.regions.insert(position, bytes);
        }
        Ok(&self.regions[&position])
    }
}

/// A saved chunk's block sections and census metadata.
pub struct Chunk {
    sections: BTreeMap<u8, Section>,
    metadata: ChunkMetadata,
}

impl Chunk {
    /// Block sections keyed by section Y, from the bottom of the chunk up.
    pub fn sections(&self) -> &BTreeMap<u8, Section> {
        &self.sections
    }

    /// Population flag and counts of records excluded from block census.
    pub fn metadata(&self) -> &ChunkMetadata {
        &self.metadata
    }
}

/// Saved chunk metadata. An absent excluded record list has a `None` count.
#[derive(Debug, PartialEq, Eq)]
pub struct ChunkMetadata {
    /// Whether terrain population was completed when the chunk was saved.
    pub terrain_populated: bool,
    /// Number of scheduled block ticks.
    pub tile_ticks: Option<usize>,
    /// Number of entities.
    pub entities: Option<usize>,
    /// Number of block entities.
    pub tile_entities: Option<usize>,
}

/// A 16×16×16 block section in Java 1.12.2 Anvil layout.
pub struct Section {
    blocks: Vec<i8>,
    data: Vec<i8>,
    add: Option<Vec<i8>>,
}

impl Section {
    /// The 4096 `(legacy block ID, metadata)` pairs in Anvil order, X first,
    /// then Z, then Y.
    pub fn blocks(&self) -> impl ExactSizeIterator<Item = (u16, u8)> + '_ {
        (0..self.blocks.len()).map(|index| self.block(index))
    }

    fn block(&self, index: usize) -> (u16, u8) {
        let shift = (index % 2) * 4;
        let nibble = |bytes: &[i8]| ((bytes[index / 2] as u8) >> shift) & 15;
        let high = self.add.as_deref().map_or(0, nibble);
        (
            u16::from(self.blocks[index] as u8) | (u16::from(high) << 8),
            nibble(&self.data),
        )
    }
}

fn digest(raw: &[u8]) -> String {
    format!("{:x}", Sha256::digest(raw))
}

fn missing_chunk(cx: i32, cz: i32) -> String {
    format!("Cleanup coverage is incomplete: chunk ({cx}, {cz}) has not been saved. Generate/save the required chunks first.")
}

fn read_region(path: &Path, limit: usize) -> Result<Vec<u8>> {
    for _ in 0..3 {
        let file = File::open(path)?;
        let before = file.metadata()?;
        let size = before.len();
        if size > limit as u64 {
            return Err(REGION_BUDGET.into());
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(REGION_BUDGET.into());
        }
        let after = path.metadata()?;
        if (before.modified()?, size) == (after.modified()?, after.len())
            && bytes.len() == size as usize
        {
            return Ok(bytes);
        }
    }
    Err("The world is changing during the scan. Use a stopped/saved copy and retry.".into())
}

fn read_chunk(region: &[u8], cx: i32, cz: i32) -> Result<Chunk> {
    if region.len() < 2 * SECTOR_BYTES {
        return Err("Invalid Anvil region header".into());
    }
    let index = (cx.rem_euclid(32) + 32 * cz.rem_euclid(32)) as usize * 4;
    let location = u32::from_be_bytes(region[index..index + 4].try_into()?);
    let offset = (location >> 8) as u64 * SECTOR_BYTES as u64;
    let sectors = (location & 255) as usize;
    if offset == 0 || sectors == 0 {
        return Err(missing_chunk(cx, cz).into());
    }
    if offset < (2 * SECTOR_BYTES) as u64
        || offset + (sectors * SECTOR_BYTES) as u64 > region.len() as u64
    {
        return Err("Invalid Anvil chunk location".into());
    }
    let offset = offset as usize;
    let size = u32::from_be_bytes(region[offset..offset + 4].try_into()?) as usize;
    if !(2..=sectors * SECTOR_BYTES - 4).contains(&size) {
        return Err("Invalid Anvil chunk length".into());
    }
    let payload = &region[offset + 5..offset + 4 + size];
    let compression = region[offset + 4];
    let raw = match compression {
        1 => inflate_gzip(payload, CHUNK_LIMIT)?,
        2 => inflate_zlib(payload, cx, cz)?,
        _ => return Err(format!("Unsupported 1.12 Anvil compression {compression}").into()),
    };
    let mut root = decode_nbt(&raw, "Anvil chunk")?;
    let Some(Value::Compound(mut level)) = root.remove("Level") else {
        return Err("Invalid Anvil chunk: missing Level compound".into());
    };
    if (integer(level.get("xPos")), integer(level.get("zPos")))
        != (Some(cx.into()), Some(cz.into()))
    {
        return Err("Anvil chunk coordinates do not match its region slot".into());
    }
    let count = |key| match level.get(key) {
        Some(Value::List(list)) => Ok(Some(list.len())),
        None => Ok(None),
        Some(_) => Err(format!("Invalid Anvil chunk: {key} must be a list")),
    };
    let metadata = ChunkMetadata {
        terrain_populated: integer(level.get("TerrainPopulated")).unwrap_or(0) != 0,
        tile_ticks: count("TileTicks")?,
        entities: count("Entities")?,
        tile_entities: count("TileEntities")?,
    };
    let tags = match level.remove("Sections") {
        Some(Value::List(List::Compound(sections))) => sections,
        Some(Value::List(list)) if list.is_empty() => Vec::new(),
        _ => return Err("Invalid Anvil chunk: missing or invalid Sections list".into()),
    };
    let mut sections = BTreeMap::new();
    for mut tag in tags {
        const INVALID_SECTION: &str = "Invalid or duplicate 1.12 chunk section";
        const INVALID_ARRAY: &str = "Invalid 1.12 chunk section arrays";
        let y = integer(tag.get("Y"))
            .filter(|y| (0..16).contains(y))
            .ok_or(INVALID_SECTION)? as u8;
        let Some(Value::ByteArray(blocks)) = tag.remove("Blocks") else {
            return Err(INVALID_ARRAY.into());
        };
        let Some(Value::ByteArray(data)) = tag.remove("Data") else {
            return Err(INVALID_ARRAY.into());
        };
        if blocks.len() != 4096 || data.len() != 2048 {
            return Err(INVALID_ARRAY.into());
        }
        let add = match tag.remove("Add") {
            None => None,
            Some(Value::ByteArray(add)) if add.len() == 2048 => Some(add),
            Some(_) => return Err(INVALID_SECTION.into()),
        };
        if sections.insert(y, Section { blocks, data, add }).is_some() {
            return Err(INVALID_SECTION.into());
        }
    }
    Ok(Chunk { sections, metadata })
}

fn inflate_zlib(payload: &[u8], cx: i32, cz: i32) -> Result<Vec<u8>> {
    let mut raw = Vec::with_capacity(CHUNK_LIMIT + 1);
    let mut decoder = Decompress::new(true);
    let status = decoder
        .decompress_vec(payload, &mut raw, FlushDecompress::Finish)
        .map_err(|_| {
            format!("Cannot decompress saved chunk ({cx}, {cz}); use a saved/stopped copy.")
        })?;
    if status != Status::StreamEnd
        || raw.len() > CHUNK_LIMIT
        || decoder.total_in() != payload.len() as u64
    {
        return Err(COMPRESSED_NBT.into());
    }
    Ok(raw)
}
