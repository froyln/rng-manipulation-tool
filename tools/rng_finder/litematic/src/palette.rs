use super::{Palette, Result};
use flate2::read::MultiGzDecoder;
use rng_java_runtime::profiles::{self, Profile};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Read},
    path::Path,
    process::Command,
};
use valence_nbt::{Compound, List, Value};

#[derive(Debug)]
pub struct PaletteProperties {
    pub state: Compound,
    pub tick_randomly: bool,
}

/// Read state properties and random tick flags from the reviewed generated palette.
pub fn generated_palette_properties(
    tool: &Path,
    profile: &Profile,
    ids: &BTreeSet<u16>,
) -> Result<BTreeMap<u16, PaletteProperties>> {
    let profile = profiles::require(tool, profile)?;
    let digest = profile
        .palette_sha256()
        .ok_or("Generated runtime palette digest is not registered.")?;
    let bytes = fs::read(&profile.palette)?;
    let entries = reviewed_entries(&bytes, digest, ids)?;
    profiles::require(tool, &profile)?;
    Ok(entries)
}

pub(super) fn registered_palette(
    tool: &Path,
) -> Result<impl FnOnce(BTreeSet<u16>) -> Result<Palette> + '_> {
    let profile =
        profiles::selected(tool, false)?.ok_or("Reviewed generated runtime is not active.")?;
    Ok(move |ids| {
        Ok(generated_palette_properties(tool, &profile, &ids)?
            .into_iter()
            .map(|(id, row)| (id, row.state))
            .collect())
    })
}

#[derive(Deserialize)]
struct PaletteFacts {
    palette: Vec<PaletteRow>,
    aliases: Vec<String>,
}

#[derive(Deserialize)]
struct PaletteRow {
    key: String,
    tick: bool,
}

fn reviewed_entries(
    bytes: &[u8],
    digest: &str,
    ids: &BTreeSet<u16>,
) -> Result<BTreeMap<u16, PaletteProperties>> {
    if format!("{:x}", Sha256::digest(bytes)) != digest {
        return Err("Generated runtime palette identity changed.".into());
    }
    let facts: PaletteFacts = serde_json::from_slice(bytes)?;
    let rows: BTreeMap<_, _> = facts
        .palette
        .into_iter()
        .map(|row| (row.key, row.tick))
        .collect();
    let mut aliases = BTreeMap::new();
    for text in &facts.aliases {
        let error = "Invalid generated runtime palette alias";
        let (source, target) = text.split_once('=').ok_or(error)?;
        let (source, metadata) = source.rsplit_once('/').ok_or(error)?;
        let (_, block) = source.rsplit_once('/').ok_or(error)?;
        let block: i64 = block.trim().parse()?;
        let metadata: i64 = metadata.trim().parse()?;
        if let Some(id) = block
            .checked_mul(16)
            .and_then(|base| base.checked_add(metadata))
            .and_then(|legacy| u16::try_from(legacy).ok())
        {
            aliases.insert(id, target);
        }
    }
    ids.iter()
        .map(|&id| {
            let (target, tick_randomly) = aliases
                .get(&id)
                .and_then(|&target| rows.get_key_value(target))
                .ok_or_else(|| {
                    format!("Native palette mapping incomplete/unsupported legacy state: {id}")
                })?;
            Ok((
                id,
                PaletteProperties {
                    state: reviewed_state(target)?,
                    tick_randomly: *tick_randomly,
                },
            ))
        })
        .collect()
}

fn reviewed_state(key: &str) -> Result<Compound> {
    let error = "Invalid generated runtime palette state";
    let (name, values) = key
        .strip_suffix(']')
        .and_then(|body| body.split_once('['))
        .ok_or(error)?;
    let mut state = Compound::new();
    state.insert("Name", name);
    if !values.is_empty() {
        let mut properties = Compound::new();
        for item in values.split(',') {
            let (key, value) = item.split_once('=').ok_or(error)?;
            properties.insert(key, value);
        }
        state.insert("Properties", properties);
    }
    Ok(state)
}

fn reviewed_properties(
    tool: &Path,
    ids: &BTreeSet<u16>,
    expected_runtime: Option<&str>,
) -> Result<Option<BTreeMap<u16, PaletteProperties>>> {
    let Some(profile) = profiles::selected(tool, false)? else {
        return Ok(None);
    };
    if expected_runtime.is_some() && profile.runtime_sha256.as_deref() != expected_runtime {
        return Err("Saved census incomplete: native tick-flag runtime identity changed.".into());
    }
    generated_palette_properties(tool, &profile, ids).map(Some)
}

const TOOL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

pub fn legacy_palette(ids: BTreeSet<u16>) -> Result<Palette> {
    if let Some(facts) = reviewed_properties(Path::new(TOOL), &ids, None)? {
        return Ok(facts.into_iter().map(|(id, row)| (id, row.state)).collect());
    }
    let cp = rng_java_runtime::prepare("LegacyPalette")?;
    entries(&ids, &cp)?
        .into_iter()
        .map(|(id, mut item)| match item.remove("State") {
            Some(Value::Compound(state)) => Ok((id, state)),
            _ => Err("Missing native state".into()),
        })
        .collect()
}

/// Read the game's random tick flags with the runtime recorded by the saved census.
pub fn legacy_tick_flags(
    ids: &BTreeSet<u16>,
    expected_runtime: &str,
) -> Result<BTreeMap<u16, bool>> {
    if let Some(facts) = reviewed_properties(Path::new(TOOL), ids, Some(expected_runtime))? {
        return Ok(facts
            .into_iter()
            .map(|(id, row)| (id, row.tick_randomly))
            .collect());
    }
    let cp = rng_java_runtime::classpath()?;
    let runtime = env::split_paths(&cp)
        .next()
        .ok_or("Missing Minecraft runtime")?;
    let mut digest = Sha256::new();
    io::copy(&mut fs::File::open(runtime)?, &mut digest)?;
    if format!("{:x}", digest.finalize()) != expected_runtime {
        return Err("Saved census incomplete: native tick-flag runtime identity changed.".into());
    }
    let cp = rng_java_runtime::prepare("LegacyPalette")?;
    entries(ids, &cp)?
        .into_iter()
        .map(|(id, item)| match item.get("TickRandomly") {
            Some(Value::Byte(value)) => Ok((id, *value != 0)),
            _ => Err("Missing native tick flag".into()),
        })
        .collect()
}

fn entries(ids: &BTreeSet<u16>, cp: &str) -> Result<BTreeMap<u16, Compound>> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("states.bin");
    let output = dir.path().join("palette.nbt");
    fs::write(
        &input,
        ids.iter()
            .copied()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    )?;
    let result = rng_java_runtime::run(
        Command::new("java")
            .arg("-cp")
            .arg(cp)
            .arg("LegacyPalette")
            .arg(input)
            .arg(&output),
        90,
    )?;
    if !result.status.success() {
        return Err(format!(
            "Native block conversion failed: {}",
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    let mut raw = vec![];
    MultiGzDecoder::new(fs::File::open(output)?).read_to_end(&mut raw)?;
    let mut data = raw.as_slice();
    let (mut root, _) = valence_nbt::from_binary::<String>(&mut data)?;
    let Some(Value::List(List::Compound(states))) = root.remove("States") else {
        return Err("Missing native states".into());
    };
    let mut entries = BTreeMap::new();
    for mut item in states {
        let Some(Value::Int(id)) = item.remove("Legacy") else {
            return Err("Missing legacy ID".into());
        };
        entries.insert(id.try_into()?, item);
    }
    if !entries.keys().eq(ids) {
        return Err("Native palette IDs disagree with request".into());
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use valence_nbt::compound;

    const PALETTE: &[u8] = br#"{
        "palette": [
            {"key": "minecraft:air[]", "tick": false},
            {"key": "minecraft:wheat[age=7,example=a=b]", "tick": true},
            {"key": "minecraft:stone[]", "tick": false}
        ],
        "aliases": [
            "minecraft/0/0=minecraft:air[]",
            "minecraft/wheat/59/7=minecraft:wheat[age=7,example=a=b]",
            "minecraft/1/1=minecraft:absent[]",
            "minecraft/4095/15=minecraft:stone[]"
        ]
    }"#;

    #[test]
    fn reviewed_palette_preserves_names_properties_and_tick_flags() -> Result<()> {
        let digest = format!("{:x}", Sha256::digest(PALETTE));
        let wheat = 59 * 16 + 7;
        let result = reviewed_entries(PALETTE, &digest, &BTreeSet::from([0, wheat, u16::MAX]))?;
        assert_eq!(result[&0].state, compound! {"Name" => "minecraft:air"});
        assert!(!result[&0].tick_randomly);
        let properties = compound! {"age" => "7", "example" => "a=b"};
        assert_eq!(
            result[&wheat].state,
            compound! {"Name" => "minecraft:wheat", "Properties" => properties}
        );
        assert!(result[&wheat].tick_randomly);
        assert_eq!(
            result[&u16::MAX].state,
            compound! {"Name" => "minecraft:stone"}
        );
        Ok(())
    }

    #[test]
    fn reviewed_palette_requires_a_row_for_each_requested_alias() {
        let digest = format!("{:x}", Sha256::digest(PALETTE));
        for id in [16, 17] {
            let error = reviewed_entries(PALETTE, &digest, &BTreeSet::from([0, id])).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("Native palette mapping incomplete/unsupported legacy state: {id}")
            );
        }
    }

    #[test]
    fn reviewed_palette_rejects_bytes_changed_after_profile_verification() {
        let digest = format!("{:x}", Sha256::digest(PALETTE));
        let mut changed = PALETTE.to_vec();
        changed.push(b'\n');
        let error = reviewed_entries(&changed, &digest, &BTreeSet::from([0])).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Generated runtime palette identity changed."
        );
    }

    #[test]
    fn invalid_registration_cannot_fall_back_to_mcp() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("generated-runtime-binding.json"), b"{}")?;
        assert!(reviewed_properties(dir.path(), &BTreeSet::from([0]), None).is_err());
        Ok(())
    }
}
