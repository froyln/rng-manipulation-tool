#![cfg(unix)]

use super::{provision, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::{tempdir, TempDir};

const ENGINES: [(&str, &str); 3] = [
    ("quad_schedule", "quad-schedule-engines"),
    ("quad_pass", "quad-pass-engines"),
    ("mwr_arithmetic", "arithmetic-engines"),
];
const APPROVED: &[u8] = b"synthetic approved executable";

struct Fixture {
    _root: TempDir,
    name: &'static str,
    tool: PathBuf,
    source_root: PathBuf,
    source: PathBuf,
    destination: PathBuf,
    active: PathBuf,
    expected: String,
}

impl Fixture {
    fn new((name, cache): (&'static str, &'static str)) -> Result<Self> {
        let root = tempdir()?;
        let tool = root.path().join("tool");
        let source_root = root.path().join("source");
        let active = tool.join("target/debug/examples").join(name);
        fs::create_dir_all(active.parent().unwrap())?;
        fs::write(tool.join("runtime-bindings.json"), b"{}")?;
        fs::write(&active, b"existing active engine")?;
        let expected = format!("{:x}", Sha256::digest(APPROVED));
        let relative = Path::new(cache).join(&expected).join(name);
        let source = source_root.join("tools/rng_finder/target").join(&relative);
        let destination = tool.join("target").join(relative);
        fs::create_dir_all(source.parent().unwrap())?;
        fs::write(&source, APPROVED)?;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o750))?;
        Ok(Self {
            _root: root,
            name,
            tool,
            source_root,
            source,
            destination,
            active,
            expected,
        })
    }

    fn provision(&self, apply: bool) -> Result<&'static str> {
        provision(
            &self.tool,
            self.name,
            &self.expected,
            &self.source_root,
            apply,
        )
    }

    fn cache_root(&self) -> &Path {
        self.destination.parent().unwrap().parent().unwrap()
    }
}

fn file_state(path: &Path) -> Result<(Vec<u8>, u32, u64, SystemTime)> {
    let metadata = path.metadata()?;
    Ok((
        fs::read(path)?,
        metadata.mode(),
        metadata.ino(),
        metadata.modified()?,
    ))
}

#[test]
fn dry_run_leaves_the_cache_and_active_engine_untouched() -> Result<()> {
    let fixture = Fixture::new(ENGINES[0])?;
    let active = file_state(&fixture.active)?;
    let source = file_state(&fixture.source)?;
    let target = fixture.tool.join("target");
    let before = target.metadata()?.modified()?;
    fixture.provision(false)?;
    assert!(!fixture.cache_root().exists());
    assert_eq!(target.metadata()?.modified()?, before);
    assert_eq!(file_state(&fixture.active)?, active);
    assert_eq!(file_state(&fixture.source)?, source);
    Ok(())
}

#[test]
fn provisions_each_cache_idempotently_without_replacing_the_active_engine() -> Result<()> {
    for engine in ENGINES {
        let fixture = Fixture::new(engine)?;
        let active = file_state(&fixture.active)?;
        let source = file_state(&fixture.source)?;
        fixture.provision(true)?;
        let cached = file_state(&fixture.destination)?;
        assert_eq!(cached.0, APPROVED);
        assert_eq!(cached.1 & 0o777, 0o750);
        fixture.provision(true)?;
        assert_eq!(file_state(&fixture.destination)?, cached);
        assert_eq!(file_state(&fixture.active)?, active);
        assert_eq!(file_state(&fixture.source)?, source);
    }
    Ok(())
}

#[test]
fn rejects_wrong_hashes_and_nonexecutable_sources() -> Result<()> {
    let fixture = Fixture::new(ENGINES[0])?;
    fs::write(
        &fixture.source,
        b"different bytes under the approved digest",
    )?;
    let wrong = file_state(&fixture.source)?;
    assert!(fixture.provision(true).is_err());
    assert_eq!(file_state(&fixture.source)?, wrong);
    assert!(!fixture.cache_root().exists());

    fs::write(&fixture.source, APPROVED)?;
    fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o640))?;
    let nonexecutable = file_state(&fixture.source)?;
    assert!(fixture.provision(true).is_err());
    assert_eq!(file_state(&fixture.source)?, nonexecutable);
    assert!(!fixture.cache_root().exists());
    Ok(())
}

#[test]
fn rejects_source_and_destination_links_even_when_the_bytes_match() -> Result<()> {
    let fixture = Fixture::new(ENGINES[1])?;
    let elsewhere = fixture.source_root.join("matching-engine");
    fs::rename(&fixture.source, &elsewhere)?;
    symlink(&elsewhere, &fixture.source)?;
    assert!(fixture.provision(true).is_err());
    assert!(!fixture.cache_root().exists());
    assert_eq!(fs::read_link(&fixture.source)?, elsewhere);

    fs::remove_file(&fixture.source)?;
    fs::rename(&elsewhere, &fixture.source)?;
    fs::create_dir_all(fixture.destination.parent().unwrap())?;
    symlink(&fixture.source, &fixture.destination)?;
    let source = file_state(&fixture.source)?;
    assert!(fixture.provision(true).is_err());
    assert_eq!(fs::read_link(&fixture.destination)?, fixture.source);
    assert_eq!(file_state(&fixture.source)?, source);
    Ok(())
}

#[test]
fn refuses_to_replace_a_damaged_cache() -> Result<()> {
    let fixture = Fixture::new(ENGINES[2])?;
    fs::create_dir_all(fixture.destination.parent().unwrap())?;
    fs::write(&fixture.destination, b"damaged cache")?;
    fs::set_permissions(&fixture.destination, fs::Permissions::from_mode(0o750))?;
    let cached = file_state(&fixture.destination)?;
    let active = file_state(&fixture.active)?;
    let source = file_state(&fixture.source)?;
    assert!(fixture.provision(true).is_err());
    assert_eq!(file_state(&fixture.destination)?, cached);
    assert_eq!(file_state(&fixture.active)?, active);
    assert_eq!(file_state(&fixture.source)?, source);
    Ok(())
}
