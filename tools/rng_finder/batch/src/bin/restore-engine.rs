//! Provision a content-addressed cache or restore one registered calculator.
//! A dry run performs no writes. The digest comes from a trusted registration.
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn regular(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err("Expected a regular engine file, without links.".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn directory(root: &Path, relative: &Path, create: bool) -> Result<PathBuf> {
    let mut dir = root.to_owned();
    for part in relative {
        dir.push(part);
        if create {
            match fs::create_dir(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err("The engine directory must be local and unlinked.".into());
        }
    }
    Ok(dir)
}

fn stage(source: &Path, parent: &Path, expected: &str) -> Result<NamedTempFile> {
    let mut from = File::open(source)?;
    let mut pending = NamedTempFile::new_in(parent)?;
    io::copy(&mut from, pending.as_file_mut())?;
    if digest(pending.path())? != expected {
        return Err("Engine changed while copying.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = from.metadata()?.permissions().mode() & 0o777;
        pending
            .as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    pending.as_file().sync_all()?;
    Ok(pending)
}

fn cache_path(name: &str, expected: &str) -> Result<PathBuf> {
    let cache = match name {
        "quad_schedule" => "quad-schedule-engines",
        "quad_pass" => "quad-pass-engines",
        "mwr_arithmetic" => "arithmetic-engines",
        _ => return Err("Unsupported registered calculator.".into()),
    };
    if expected.len() != 64
        || !expected
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("Supply the registered engine SHA-256 in lowercase.".into());
    }
    Ok(Path::new(cache).join(expected))
}

fn target_lock(tool: &Path, apply: bool, provision: bool) -> Result<(PathBuf, Option<File>)> {
    let tool = tool.canonicalize()?;
    if !regular(&tool.join("runtime-bindings.json"))? {
        return Err("Missing runtime bindings.".into());
    }
    let target = tool.join("target");
    if !apply
        && provision
        && matches!(target.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
    {
        return Ok((target, None));
    }
    let target = directory(&tool, Path::new("target"), apply && provision)?;
    if !apply {
        return Ok((target, None));
    }
    let lock = File::open(&target)?;
    lock.try_lock()?;
    Ok((target, Some(lock)))
}

fn executable(path: &Path, expected: &str) -> Result<()> {
    if !regular(path)? || digest(path)? != expected {
        return Err("Engine is missing or differs from its registration.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata()?.permissions().mode() & 0o111 == 0 {
            return Err("Registered engine is not executable.".into());
        }
    }
    Ok(())
}

// Validate every existing directory component even in a dry run. A dangling
// link is an error, not an empty cache that can be populated.
fn cached(target: &Path, relative: &Path, name: &str, expected: &str) -> Result<Option<PathBuf>> {
    let mut dir = target.to_owned();
    for part in relative {
        dir.push(part);
        match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Err("The engine directory must be local and unlinked.".into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    let file = dir.join(name);
    if !regular(&file)? {
        return Ok(None);
    }
    executable(&file, expected)?;
    Ok(Some(file))
}

fn populate(
    target: &Path,
    relative: &Path,
    name: &str,
    expected: &str,
    source: &Path,
) -> Result<PathBuf> {
    let dir = directory(target, relative, true)?;
    let destination = dir.join(name);
    let pending = stage(source, &dir, expected)?;
    executable(pending.path(), expected)?;
    pending.persist_noclobber(&destination)?;
    File::open(dir)?.sync_all()?;
    executable(&destination, expected)?;
    Ok(destination)
}

fn provision(
    tool: &Path,
    name: &str,
    expected: &str,
    source_root: &Path,
    apply: bool,
) -> Result<&'static str> {
    let relative = cache_path(name, expected)?;
    if !source_root.symlink_metadata()?.is_dir() {
        return Err("Expected an unlinked source checkout directory.".into());
    }
    let source_target = directory(source_root, Path::new("tools/rng_finder/target"), false)?;
    let source = cached(&source_target, &relative, name, expected)?
        .ok_or("The source checkout has no matching cached engine.")?;
    let (target, _lock) = target_lock(tool, apply, true)?;
    if cached(&target, &relative, name, expected)?.is_some() {
        return Ok("Registered cache already matches.");
    }
    if !apply {
        return Ok("Exact engine available for provisioning. Dry run made no changes.");
    }
    populate(&target, &relative, name, expected, &source)?;
    Ok("Provisioned the registered cache. Active engines are unchanged.")
}

fn restore(tool: &Path, name: &str, expected: &str, apply: bool) -> Result<&'static str> {
    let relative = cache_path(name, expected)?;
    if name == "quad_pass" {
        return Err("The pass engine supports cache provisioning only.".into());
    }
    let (target, _lock) = target_lock(tool, apply, false)?;
    let examples = directory(&target, Path::new("debug/examples"), false)?;
    let active = examples.join(name);
    let previous = regular(&active)?.then(|| digest(&active)).transpose()?;
    if previous.as_deref() == Some(expected) {
        executable(&active, expected)?;
        return Ok("Registered engine already matches.");
    }
    let source = match cached(&target, &relative, name, expected)? {
        Some(path) => path,
        None if name == "mwr_arithmetic" => {
            // Cargo retains hash-suffixed examples after a new build replaces
            // the active binary. Only the exact trusted bytes are eligible.
            let mut candidate = None;
            for entry in fs::read_dir(&examples)? {
                let entry = entry?;
                if entry
                    .file_name()
                    .as_encoded_bytes()
                    .starts_with(b"mwr_arithmetic-")
                    && entry.file_type()?.is_file()
                    && executable(&entry.path(), expected).is_ok()
                {
                    candidate = Some(entry.path());
                    break;
                }
            }
            let path = candidate.ok_or("No matching registered arithmetic engine.")?;
            if !apply {
                return Ok("Exact Cargo example available. Dry run made no changes.");
            }
            populate(&target, &relative, name, expected, &path)?
        }
        None => return Err("Cached engine is missing.".into()),
    };
    if !apply {
        return Ok("Exact cached replacement available. Dry run made no changes.");
    }
    let replacement = stage(&source, &examples, expected)?;
    executable(replacement.path(), expected)?;
    if let Some(old) = previous {
        let dir = directory(&target, &Path::new("runtime-preserved").join(&old), true)?;
        let backup = dir.join(name);
        if !regular(&backup)? {
            stage(&active, &dir, &old)?.persist_noclobber(&backup)?;
            File::open(&dir)?.sync_all()?;
        }
        if digest(&backup)? != old || !regular(&active)? || digest(&active)? != old {
            return Err("Preserved or active engine changed. Replacement cancelled.".into());
        }
        replacement.persist(&active)?;
    } else {
        replacement.persist_noclobber(&active)?;
    }
    File::open(examples)?.sync_all()?;
    executable(&active, expected)?;
    Ok("Restored the exact registered engine.")
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [tool, name, expected, options @ ..] = args.as_slice() else {
        return Err(
            "Usage: restore-engine TOOL_DIRECTORY ENGINE TRUSTED_ENGINE_SHA256 [--provision-from SOURCE_ROOT] [--apply]".into(),
        );
    };
    let tool = Path::new(tool);
    let name = name.to_str().ok_or("Invalid name")?;
    let expected = expected.to_str().ok_or("Invalid digest")?;
    let (options, apply) = match options {
        [rest @ .., flag] if flag == "--apply" => (rest, true),
        _ => (options, false),
    };
    let message = match options {
        [] => restore(tool, name, expected, apply)?,
        [flag, root] if flag == "--provision-from" => {
            provision(tool, name, expected, Path::new(root), apply)?
        }
        _ => {
            return Err(
                "Expected [--provision-from SOURCE_ROOT] [--apply] after the digest.".into(),
            )
        }
    };
    println!("{message}");
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    const NAME: &str = "quad_schedule";

    fn fixture() -> Result<(tempfile::TempDir, PathBuf, PathBuf, String)> {
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("runtime-bindings.json"), b"{}")?;
        let target = root.path().join("target");
        let active = target.join("debug/examples").join(NAME);
        fs::create_dir_all(active.parent().unwrap())?;
        fs::write(&active, b"previous")?;
        let sha = format!("{:x}", Sha256::digest(b"approved"));
        let source = target.join("quad-schedule-engines").join(&sha).join(NAME);
        fs::create_dir_all(source.parent().unwrap())?;
        fs::write(&source, b"approved")?;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o750))?;
        Ok((root, active, source, sha))
    }

    #[test]
    fn dry_run_and_preservation() -> Result<()> {
        let (root, active, _, sha) = fixture()?;
        let backups = root.path().join("target/runtime-preserved");
        let backup = backups.join(digest(&active)?).join(NAME);
        restore(root.path(), NAME, &sha, false)?;
        assert!(!backups.exists());
        assert_eq!(fs::read(&active)?, b"previous");
        restore(root.path(), NAME, &sha, true)?;
        assert_eq!(fs::read(backup)?, b"previous");
        assert_eq!(fs::read(&active)?, b"approved");
        assert_eq!(active.metadata()?.permissions().mode() & 0o777, 0o750);
        assert!(restore(root.path(), NAME, &sha, true)?.contains("already"));
        Ok(())
    }

    #[test]
    fn arithmetic_can_seed_an_absent_cache_from_an_exact_cargo_example() -> Result<()> {
        let (root, active, source, sha) = fixture()?;
        let examples = active.parent().unwrap();
        let name = "mwr_arithmetic";
        let installed = examples.join(name);
        let cache = root
            .path()
            .join("target/arithmetic-engines")
            .join(&sha)
            .join(name);
        fs::write(&installed, b"old")?;
        fs::write(examples.join("mwr_arithmetic-bad"), b"wrong")?;
        let hashed = examples.join("mwr_arithmetic-0123456789abcdef");
        symlink(&source, &hashed)?;
        assert!(restore(root.path(), name, &sha, true).is_err());
        fs::remove_file(&hashed)?;
        fs::copy(&source, &hashed)?;
        restore(root.path(), name, &sha, false)?;
        assert!(!cache.exists());
        assert_eq!(fs::read(&installed)?, b"old");
        restore(root.path(), name, &sha, true)?;
        for file in [&installed, &cache, &hashed] {
            executable(file, &sha)?;
        }
        fs::set_permissions(&installed, fs::Permissions::from_mode(0o600))?;
        assert!(restore(root.path(), name, &sha, false).is_err());
        Ok(())
    }

    #[test]
    fn reject_bad_backup_or_cache_without_replacing() -> Result<()> {
        let (root, active, source, sha) = fixture()?;
        let dir = root
            .path()
            .join("target/runtime-preserved")
            .join(digest(&active)?);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(NAME), b"corrupted")?;
        assert!(restore(root.path(), NAME, &sha, true).is_err());
        fs::write(source, b"wrong")?;
        assert!(restore(root.path(), NAME, &sha, false).is_err());
        assert_eq!(fs::read(active)?, b"previous");
        Ok(())
    }

    #[test]
    fn reject_links_and_invalid_paths() -> Result<()> {
        let (root, active, source, sha) = fixture()?;
        assert!(restore(root.path(), "../quad_schedule", &sha, true).is_err());
        assert!(restore(root.path(), NAME, "../bad", true).is_err());
        fs::remove_file(&active)?;
        symlink(&source, &active)?;
        assert!(restore(root.path(), NAME, &sha, true).is_err());
        assert!(active.is_symlink());
        fs::remove_file(&active)?;
        restore(root.path(), NAME, &sha, true)?;
        assert_eq!(digest(&active)?, sha);
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[path = "restore-engine/tests.rs"]
mod provision_tests;
