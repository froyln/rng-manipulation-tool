//! Read-only inspection of the registered arithmetic worker's export snapshot.
use super::{
    check_file, checked_json, object, pinned_profile, report, request, sha_text, string,
    verify_calculator_inputs_with, Result, Value,
};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) const SNAPSHOT: &str = "arithmetic-snapshot.json";
pub(super) const OUTPUTS: [&str; 2] = ["arithmetic-result.json", "arithmetic-result.txt"];

fn regular(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_file() {
        return Err("expected a regular arithmetic file".into());
    }
    Ok(())
}

fn check_files(source: &Path, expected: &str) -> Result<(Value, String)> {
    if !source.symlink_metadata()?.is_dir() {
        return Err("expected an arithmetic snapshot directory".into());
    }
    for name in [
        "pass-snapshot.json",
        "advanced-snapshot.json",
        "quad-snapshot.json",
    ] {
        if source.join(name).try_exists()? {
            return Err("conflicting arithmetic snapshots".into());
        }
    }
    let path = source.join(SNAPSHOT);
    regular(&path)?;
    let (snapshot, snapshot_sha) = checked_json(&path, None)?;
    if !snapshot.as_object().is_some_and(|obj| obj.len() == 4)
        || object(&snapshot, "profile")?.len() != 2
        || !sha_text(expected)
        || snapshot["profile"]["sha256"] != expected
        || !Path::new(string(&snapshot["profile"], "manifest")?).is_absolute()
    {
        return Err("invalid arithmetic snapshot or profile binding".into());
    }
    let input = Path::new(string(&snapshot, "path")?);
    let digest = string(&snapshot, "request_sha256")?;
    if !input.is_absolute() || !sha_text(digest) {
        return Err("invalid arithmetic request binding".into());
    }
    regular(input)?;
    let (request, _) = checked_json(input, Some(digest))?;
    if request["profile"] != snapshot["profile"] {
        return Err("arithmetic request profile changed".into());
    }
    // Only open the fixed output pair. A snapshot cannot supply filenames.
    let hashes = object(&snapshot, "outputs")?;
    if hashes.len() != OUTPUTS.len() || OUTPUTS.iter().any(|name| !hashes.contains_key(*name)) {
        return Err("invalid arithmetic snapshot output set".into());
    }
    for name in OUTPUTS {
        let path = source.join(name);
        regular(&path)?;
        check_file(
            &path,
            string(&snapshot["outputs"], name)?,
            "arithmetic output",
        )?;
    }
    Ok((request, snapshot_sha))
}

/// Validate an explicit saved request independently of the default desktop
/// request. Neither success nor failure changes registrations or exports files.
pub fn audit_arithmetic_snapshot(tool: &Path, expected: &str, source: &Path) -> Result<()> {
    verified_pair_with(tool, expected, source, false, |path| Ok(path.to_owned())).map(|_| ())
}

pub(super) struct Pair {
    pub files: [Vec<u8>; 2],
    pub marker: String,
}

pub(super) fn verified_pair(tool: &Path, expected: &str, source: &Path) -> Result<Pair> {
    verified_pair_with(
        tool,
        expected,
        source,
        super::calculator_cache()?,
        rng_java_runtime::legacy_jdk_file,
    )
}

fn verified_pair_with(
    tool: &Path,
    expected: &str,
    source: &Path,
    cached: bool,
    resolve_jdk: impl Fn(&Path) -> io::Result<PathBuf>,
) -> Result<Pair> {
    let tool = tool.canonicalize()?;
    let research = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?
        .join("research/multiple-witch");
    let (input, original) = check_files(source, expected)?;
    let profile = pinned_profile(&research, expected, &input["profile"])?;
    super::laboratory::validate(&research, &profile)?;
    request::validate_replay(&input, &profile)?;
    let (snapshot, _) = checked_json(&source.join(SNAPSHOT), Some(&original))?;
    let mut raw = Vec::new();
    super::open(&source.join(OUTPUTS[0]))?
        .take(super::JSON_LIMIT + 1)
        .read_to_end(&mut raw)?;
    let outputs = &snapshot["outputs"];
    if raw.len() as u64 > super::JSON_LIMIT
        || outputs[OUTPUTS[0]] != format!("{:x}", Sha256::digest(&raw))
    {
        return Err("arithmetic report size or identity changed".into());
    }
    let result = crate::receipt::parse_unique(&raw, super::JSON_LIMIT as usize)?;
    report::validate(&input, &result)?;
    let header = super::calculation::header(&input);
    let mut plan = header.into_bytes();
    plan.extend_from_slice(&raw);
    let digest = Sha256::digest(&plan);
    if outputs[OUTPUTS[1]] != format!("{digest:x}") {
        return Err("arithmetic plan does not match report".into());
    }
    verify_calculator_inputs_with(&research, &tool, expected, &profile, cached, resolve_jdk)?;
    // The registry and dependency walk can outlast an edit to the saved pair.
    if check_files(source, expected)?.1 != original {
        return Err("arithmetic snapshot changed during verification".into());
    }
    Ok(Pair {
        files: [raw, plan],
        marker: original,
    })
}

#[cfg(test)]
mod tests;
