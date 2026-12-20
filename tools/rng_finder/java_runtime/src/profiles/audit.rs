//! Report every failed file pin even when a separate interpreter pin blocks
//! profile selection. This diagnostic never constructs an executable Profile.
use super::{hash_file, read_profile, resolver, verify_links, Generation, Result};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// Check the exact receipt specified by the caller, without selection fallback.
pub fn audit_dependencies(tool: &Path, current: bool) -> Result<usize> {
    let generation = if current {
        Generation::Current
    } else {
        Generation::Legacy
    };
    let data = read_profile(tool, generation)?.ok_or("Missing generated runtime binding")?;
    let files = audit_files(&data, resolver(generation)?);
    let links = if current { verify_links(&data) } else { Ok(()) };
    match (files, links) {
        (Err(files), Err(links)) => {
            return Err(format!("{files}. Link check failed: {links}").into())
        }
        (Err(error), _) | (_, Err(error)) => return Err(error),
        _ => {}
    }
    Ok(data["files"].as_object().expect("validated file map").len())
}

fn audit_files(data: &Value, resolve: impl Fn(&Path) -> Result<PathBuf>) -> Result<()> {
    let files = data["files"]
        .as_object()
        .filter(|m| !m.is_empty())
        .ok_or("Missing generated dependency identities")?;
    let mut seen = HashSet::new();
    let mut changed = 0;
    let mut unreadable = 0;
    for (name, value) in files {
        let expected = value
            .as_str()
            .filter(|text| {
                text.len() == 64
                    && text
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            })
            .ok_or("Invalid generated dependency digest")?;
        let path = resolve(Path::new(name))?;
        if !seen.insert(path.clone()) {
            return Err("Duplicate generated dependency path".into());
        }
        match hash_file(&path) {
            Ok(actual) if actual == expected => (),
            Ok(_) => changed += 1,
            Err(_) => unreadable += 1,
        }
    }
    if changed + unreadable != 0 {
        return Err(format!("{} of {} generated dependencies failed verification ({changed} changed, {unreadable} unreadable)",changed+unreadable,files.len()).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
