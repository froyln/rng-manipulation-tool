use flate2::bufread::GzDecoder;
use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use valence_nbt::{Compound, Value};

mod anvil;
mod census;
pub use anvil::{Chunk, ChunkMetadata, SavedWorld, Section, DEFAULT_MAX_CHUNKS};
pub use census::{
    census_report, connected_lava, gold_tick_prefix, saved_census, ticking_footprint,
    TickFlagMapping,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const LEVEL_LIMIT: usize = 4 * 1024 * 1024;
const SAVE_FOLDER: &str = "Select the Overworld save folder containing level.dat and region/.";
const COMPRESSED_NBT: &str =
    "Saved census incomplete: compressed NBT exceeds byte cap or is incomplete.";

/// Read the canonical save directory and seed from a Java 1.12.2 Overworld save.
pub fn inspect(path: &Path) -> Result<(PathBuf, i64)> {
    let level = read_level(path)?;
    Ok((level.path, level.seed))
}

struct WorldLevel {
    path: PathBuf,
    seed: i64,
    data: Compound,
    compressed: Vec<u8>,
}

fn read_level(path: &Path) -> Result<WorldLevel> {
    let expanded;
    let path = if let Ok(relative) = path.strip_prefix("~") {
        expanded = std::env::home_dir()
            .ok_or("Could not determine the home directory for the saved world path.")?
            .join(relative);
        expanded.as_path()
    } else if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    let path = dunce::canonicalize(path).map_err(|_| SAVE_FOLDER)?;
    let level_path = path.join("level.dat");
    if !level_path.is_file() || !path.join("region").is_dir() {
        return Err(SAVE_FOLDER.into());
    }

    let level = File::open(level_path)?;
    let size = level.metadata()?.len();
    if size > LEVEL_LIMIT as u64 {
        return Err("Saved census incomplete: level.dat exceeds byte cap.".into());
    }
    let mut compressed = Vec::with_capacity(size as usize);
    level
        .take(LEVEL_LIMIT as u64 + 1)
        .read_to_end(&mut compressed)?;
    if compressed.is_empty() {
        return Err("level.dat is empty. Select a valid saved copy; this tool will not alter or restore your world.".into());
    }
    if compressed.len() > LEVEL_LIMIT {
        return Err("Saved census incomplete: level.dat exceeds byte cap.".into());
    }

    let raw = inflate_gzip(&compressed, LEVEL_LIMIT)?;
    let mut root = decode_nbt(&raw, "world level.dat")?;
    let Some(Value::Compound(data)) = root.remove("Data") else {
        return Err("Invalid world level.dat: missing Data compound".into());
    };
    let seed = data.get("RandomSeed");
    if seed.is_none() || !data.contains_key("Time") {
        return Err("Invalid world level.dat: missing seed or time".into());
    }
    let legacy_version = match data.get("Version") {
        Some(Value::Compound(version)) => version.get("Id"),
        None => None,
        Some(_) => return Err("Invalid world level.dat: Version must be a compound".into()),
    };
    let data_version = data.get("DataVersion").or(legacy_version);
    if !matches!(
        data_version,
        Some(
            Value::Short(1343)
                | Value::Int(1343)
                | Value::Long(1343)
                | Value::Float(1343.0)
                | Value::Double(1343.0)
        )
    ) {
        return Err("Cleanup markers require a Java 1.12.2 world save (DataVersion 1343).".into());
    }
    if data
        .get("GameRules")
        .is_some_and(|rules| !matches!(rules, Value::Compound(_)))
    {
        return Err("Invalid world level.dat: GameRules must be a compound".into());
    }
    let seed = integer(seed).ok_or("Invalid world level.dat: RandomSeed must be an integer")?;
    Ok(WorldLevel {
        path,
        seed,
        data,
        compressed,
    })
}

fn inflate_gzip(compressed: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut decoder = GzDecoder::new(compressed).take(limit as u64 + 1);
    let mut raw = Vec::new();
    decoder.read_to_end(&mut raw).map_err(|_| COMPRESSED_NBT)?;
    // The saved record must contain exactly one complete gzip member.
    if raw.len() > limit || !decoder.into_inner().get_ref().is_empty() {
        return Err(COMPRESSED_NBT.into());
    }
    Ok(raw)
}

fn decode_nbt(mut input: &[u8], source: &str) -> Result<Compound> {
    let (root, _) = valence_nbt::from_binary::<String>(&mut input)
        .map_err(|error| format!("Invalid {source}: {error}"))?;
    if !input.is_empty() {
        return Err("Trailing NBT data".into());
    }
    Ok(root)
}

fn integer(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Long(value)) => Some(*value),
        Some(Value::Int(value)) => Some(i64::from(*value)),
        Some(Value::Short(value)) => Some(i64::from(*value)),
        Some(Value::Byte(value)) => Some(i64::from(*value)),
        _ => None,
    }
}
