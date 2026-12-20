//! Minecraft 1.12.2 terrain scans and structure sign annotations.

mod geometry;
mod report;
mod session;

use flate2::{write::GzEncoder, Compression};
use regex::Regex;
use rng_finder::decode_schematic as decode;
use rng_java_runtime::{generated::RegisteredScanner, profiles::Profile};
use serde_json::json;
use session::Session;
use std::{fs, io::Write, path::Path};
use valence_nbt::{Compound, List, Value};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Point = (i32, i32, i32);

/// Reuses an MCP session for standalone requests and starts guarded registered scans on demand.
#[derive(Default)]
pub struct Scanner {
    session: Option<Session>,
    checkpoint: Option<fn() -> Result<()>>,
    registered: Option<RegisteredScanner>,
}

impl Scanner {
    /// Poll the worker's cancellation check while waiting for Java.
    pub fn with_checkpoint(checkpoint: fn() -> Result<()>) -> Self {
        Self {
            checkpoint: Some(checkpoint),
            ..Self::default()
        }
    }

    /// Select the registered generated runtime with a scratch directory outside its checkout.
    pub fn registered(tool: &Path, scratch: &Path, checkpoint: fn() -> Result<()>) -> Result<Self> {
        Ok(Self {
            registered: Some(RegisteredScanner::new(tool, scratch, checkpoint)?),
            ..Self::default()
        })
    }

    pub fn registered_profile(&self, slime: bool) -> Result<Option<Profile>> {
        self.registered
            .as_ref()
            .map(|scanner| scanner.profile(slime))
            .transpose()
    }

    fn session(&mut self) -> Result<&mut Session> {
        if let Some(check) = self.checkpoint {
            check()?;
        }
        if self.session.is_none() {
            self.session = Some(Session::start(self.checkpoint)?);
        }
        Ok(self.session.as_mut().unwrap())
    }

    /// Query independent base generation for (chunk X, exclusive Y limit, chunk Z).
    pub fn inventory(&mut self, seed: i64, columns: &[Point]) -> Result<Vec<u8>> {
        if let Some(scanner) = &self.registered {
            return scanner.inventory(seed, columns);
        }
        check_profile(false)?;
        if columns.len() > 4225 || columns.iter().any(|&(_, y, _)| !(0..=256).contains(&y)) {
            return Err("Invalid generated inventory footprint.".into());
        }
        let result = self.session()?.inventory(seed, columns);
        if result.is_err() {
            self.session.take();
        }
        result
    }

    pub fn scan(
        &mut self,
        source: &Path,
        plan: &str,
        max_clearance: u32,
        generated_only: bool,
    ) -> Result<(bool, String)> {
        if max_clearance > 1_000_000 {
            return Err("Maximum terrain clearance must be 0–1000000 blocks.".into());
        }
        if self.registered.is_some() && !generated_only {
            return Err("Registered terrain clearance requires generated-only mode.".into());
        }
        let region = geometry::Region::build(decode(&fs::read(source)?)?, plan)?;
        if let Some(scanner) = &self.registered {
            let data = scanner.clearance(
                region.seed,
                &region.points,
                &region.slime_targets,
                max_clearance,
            )?;
            return report::summarize(&region, max_clearance, &data);
        }
        if generated_only {
            check_profile(!region.slime_targets.is_empty())?;
        }
        let result = self
            .session()?
            .scan(&region, max_clearance)
            .and_then(|data| report::summarize(&region, max_clearance, &data));
        if result.is_err() {
            self.session.take();
        }
        result
    }
}

/// Writes a schematic to a new destination after annotating the Player Spot sign.
pub fn mark(source: &Path, report: &str, destination: &Path) -> Result<()> {
    let input = fs::read(source)?;
    let mut root = decode(&input)?;
    let pattern = Regex::new(r"(?m)^  ([^:\n]+): -?\d+, -?\d+, -?\d+ to -?\d+, -?\d+, -?\d+$")?;
    let structures: Vec<_> = pattern.captures_iter(report).take(4).collect();
    let directory = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(directory)?;
    let sign = match root.get_mut("TileEntities") {
        Some(Value::List(List::Compound(tiles))) => tiles.iter_mut().find(|tag| {
            matches!(tag.get("id"), Some(Value::String(v)) if v == "minecraft:sign")
                && matches!(tag.get("Text1"), Some(Value::String(v)) if v == r#"{"text":"Player Spot"}"#)
        }),
        _ => None,
    };
    if let Some(sign) = sign.filter(|_| !structures.is_empty()) {
        for (i, entry) in structures.iter().take(3).enumerate() {
            let name = &entry[1];
            let text = if i == 2 && structures.len() > 3 {
                "See plan".to_owned()
            } else {
                let label = match name {
                    "Woodland Mansion" => "Mansion".to_owned(),
                    "Ocean Monument" => "Monument".to_owned(),
                    "Desert Pyramid" => "Temple".to_owned(),
                    "Jungle Temple" => "Jungle".to_owned(),
                    "Swamp Hut" => "Hut".to_owned(),
                    _ => name.chars().take(9).collect(),
                };
                format!("Near {label}")
            };
            sign.insert(format!("Text{}", i + 2), json!({"text":text}).to_string());
        }
        let mut gzip = GzEncoder::new(&mut output, Compression::fast());
        valence_nbt::to_binary(&root, &mut gzip, "Schematic")?;
        gzip.finish()?;
    } else {
        output.write_all(&input)?;
    }
    output.persist_noclobber(destination)?;
    Ok(())
}

// Bound runtime profiles have their own identity and eligibility checks. Never
// substitute MCP for one of those profiles, including broken symlinks.
fn check_profile(slime: bool) -> Result<()> {
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let profile = rng_java_runtime::profiles::selected(tool, slime)
        .map_err(|error| format!("Generated terrain clearance unavailable: {error}"))?;
    if profile.is_some() {
        return Err(
            "Generated terrain clearance unavailable: use the registered runtime validator.".into(),
        );
    }
    Ok(())
}
