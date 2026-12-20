//! Request encoding shared by MCP sessions and isolated generated-runtime scans.
use crate::{
    guard::{self, Limits, Options, Version},
    profiles::{self, Profile},
    Result,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

type Point = (i32, i32, i32);
const CAP: u64 = 4 * 1024 * 1024;

fn path(p: &Path) -> Result<String> {
    Ok(p.to_str().ok_or("Invalid Java path")?.to_owned())
}

fn points_file(p: &Path, points: &[Point]) -> Result<String> {
    let mut file = BufWriter::new(File::create_new(p)?);
    for &(x, y, z) in points {
        for v in [x, y, z] {
            file.write_all(&v.to_be_bytes())?
        }
    }
    file.flush()?;
    path(p)
}

/// Files belong to the caller's new temporary or persistent run directory.
pub struct Request {
    pub args: Vec<String>,
    pub output: PathBuf,
    source: PathBuf,
    biome: Option<PathBuf>,
}

pub fn inventory_request(
    dir: &Path,
    seed: i64,
    columns: &[Point],
    output_name: &str,
) -> Result<Request> {
    let source = dir.join("chunks.bin");
    let output = dir.join(output_name);
    let args = vec![
        "--inventory".into(),
        seed.to_string(),
        points_file(&source, columns)?,
        path(&output)?,
    ];
    Ok(Request {
        source,
        output,
        args,
        biome: None,
    })
}

pub fn clearance_request(
    dir: &Path,
    seed: i64,
    points: &[Point],
    targets: &[Point],
    max: u32,
    output_name: &str,
) -> Result<Request> {
    let source = dir.join("points.bin");
    let output = dir.join(output_name);
    let mut args = vec![
        seed.to_string(),
        points_file(&source, points)?,
        path(&output)?,
    ];
    let biome = if !targets.is_empty() {
        let file = dir.join("biome-targets.bin");
        args.push(points_file(&file, targets)?);
        Some(file)
    } else {
        if max > 0 {
            args.push("-".into())
        }
        None
    };
    if max > 0 {
        args.push(max.to_string())
    }
    Ok(Request {
        source,
        output,
        args,
        biome,
    })
}

fn check_inventory(columns: &[Point]) -> Result<()> {
    if !(1..=256).contains(&columns.len())
        || columns
            .iter()
            .map(|&(x, _, z)| (x, z))
            .collect::<HashSet<_>>()
            .len()
            != columns.len()
    {
        return Err("Generated inventory incomplete: chunk cap or duplicate chunk.".into());
    }
    // At most 256 chunks times 256 layers times 256 cells per layer.
    if columns.iter().any(|&(x, y, z)| {
        !(-1875000..1875000).contains(&x)
            || !(-1875000..1875000).contains(&z)
            || !(0..=256).contains(&y)
    }) {
        return Err(
            "Generated inventory incomplete: supported coordinate/height/block cap.".into(),
        );
    }
    Ok(())
}

fn check_clearance(points: &[Point], targets: &[Point], max: u32) -> Result<()> {
    if !(1..=1_000_000).contains(&points.len()) || max > 1_000_000 {
        return Err("Generated clearance incomplete: point/clearance cap.".into());
    }
    if points.iter().any(|&(x, y, z)| {
        !(-30000000..30000000).contains(&x)
            || !(-30000000..30000000).contains(&z)
            || !(0..256).contains(&y)
    }) {
        return Err("Generated clearance requires supported Overworld coordinates.".into());
    }
    if !targets.is_empty() {
        let covered: HashSet<_> = points.iter().copied().collect();
        if targets.len() > 1_000_000 || targets.iter().any(|p| !covered.contains(p)) {
            return Err("Slime biome query requires exact scanned attempt coordinates; incomplete footprint.".into());
        }
    }
    Ok(())
}

/// Isolated base generation. The inspected repository is only an input.
pub struct RegisteredScanner {
    tool: PathBuf,
    scratch: PathBuf,
    checkpoint: fn() -> Result<()>,
}

impl RegisteredScanner {
    pub fn new(tool: &Path, scratch: &Path, checkpoint: fn() -> Result<()>) -> Result<Self> {
        let tool = tool.canonicalize()?;
        let root = tool
            .ancestors()
            .nth(2)
            .ok_or("Missing registered checkout root")?;
        let scratch = scratch.canonicalize()?;
        if !tool.is_dir() || !scratch.is_dir() || scratch.starts_with(root) {
            return Err(
                "Generated scanner scratch must be outside the registered checkout.".into(),
            );
        }
        Ok(Self {
            tool,
            scratch,
            checkpoint,
        })
    }

    pub fn profile(&self, slime: bool) -> Result<Profile> {
        (self.checkpoint)()?;
        profiles::selected(&self.tool, slime)?
            .ok_or_else(|| "Missing registered generated profile.".into())
    }

    fn directory(&self) -> Result<tempfile::TempDir> {
        if self.scratch.canonicalize()? != self.scratch {
            return Err("Generated scanner scratch path changed.".into());
        }
        Ok(tempfile::Builder::new()
            .prefix("registered-scan-")
            .tempdir_in(&self.scratch)?)
    }

    pub fn inventory(&self, seed: i64, columns: &[Point]) -> Result<Vec<u8>> {
        check_inventory(columns)?;
        let profile = self.profile(false)?;
        let dir = self.directory()?;
        let request = inventory_request(dir.path(), seed, columns, "inventory.bin")?;
        execute(
            &self.tool,
            &profile,
            dir.path(),
            request,
            None,
            self.checkpoint,
        )
    }

    pub fn clearance(
        &self,
        seed: i64,
        points: &[Point],
        targets: &[Point],
        max: u32,
    ) -> Result<Vec<u8>> {
        check_clearance(points, targets, max)?;
        let profile = self.profile(!targets.is_empty())?;
        let authority = (!targets.is_empty())
            .then(|| profiles::slime_authority(&self.tool, &profile))
            .transpose()?;
        let dir = self.directory()?;
        let request = clearance_request(dir.path(), seed, points, targets, max, "clearance.bin")?;
        execute(
            &self.tool,
            &profile,
            dir.path(),
            request,
            authority,
            self.checkpoint,
        )
    }
}

fn hash(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn execute(
    tool: &Path,
    profile: &Profile,
    dir: &Path,
    request: Request,
    authority: Option<String>,
    checkpoint: fn() -> Result<()>,
) -> Result<Vec<u8>> {
    checkpoint()?;
    let source_hash = hash(&request.source)?;
    let biome_hash = request.biome.as_deref().map(hash).transpose()?;
    let binding = json!({"profile_id":profile.id,"profile_sha256":profile.profile_sha256,
        "request_sha256":source_hash,"slime_eligibility_id":authority,"biome_targets_sha256":biome_hash});
    let mut command = vec![
        path(&profile.java)?,
        "-Xmx512m".into(),
        "-cp".into(),
        format!("{}:{}", path(&profile.classes)?, path(&profile.jar)?),
        "TerrainScan".into(),
    ];
    command.extend(request.args);
    let verify = || {
        checkpoint()?;
        profiles::verify_process_guard(tool, profile)?;
        if hash(&request.source)? != source_hash {
            return Err("Generated scanner request changed.".into());
        }
        if let Some(targets) = &request.biome {
            if Some(profiles::slime_authority(tool, profile)?) != authority
                || Some(hash(targets)?) != biome_hash
            {
                return Err("Slime biome request/evidence changed.".into());
            }
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let limits = Limits {
        total: Duration::from_secs(30),
        max_starts: 1,
        output_bytes: CAP,
        ..Limits::default()
    };
    let options = Options {
        version: Version::V1,
        limits,
        ledger: &dir.join("ledger.jsonl"),
        directory: &dir.join("process"),
        output_path: Some(&request.output),
        binding: Some(&binding),
    };
    let mut bytes = Vec::new();
    guard::bounded(
        &command,
        options,
        verify,
        |_| checkpoint(),
        || {
            verify()?;
            let output = File::open(&request.output)?;
            if !output.metadata()?.is_file() || request.output.is_symlink() {
                return Err("Generated scanner output path changed.".into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                output.set_permissions(fs::Permissions::from_mode(0o444))?;
            }
            output.take(CAP + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > CAP {
                return Err("Generated scanner incomplete: output cap.".into());
            }
            Ok(())
        },
    )?;
    checkpoint()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registered_scans_keep_scratch_external_and_reject_missing_profiles() -> Result<()> {
        let root = tempfile::tempdir()?;
        let tool = root.path().join("checkout/tools/rng_finder");
        fs::create_dir_all(&tool)?;
        assert!(RegisteredScanner::new(&tool, &tool, || Ok(())).is_err());
        let scratch = root.path().join("scratch");
        fs::create_dir(&scratch)?;
        let scanner = RegisteredScanner::new(&tool, &scratch, || Ok(()))?;
        assert!(scanner.inventory(0, &[(-1, 1, 0)]).is_err());
        assert!(scanner.clearance(0, &[(0, 1, 0)], &[], 0).is_err());
        {
            let dir = scanner.directory()?;
            assert!(dir.path().starts_with(&scratch));
            fs::write(dir.path().join("pending"), b"scratch")?;
        }
        assert_eq!(fs::read_dir(&scratch)?.count(), 0);
        assert_eq!(fs::read_dir(&tool)?.count(), 0);
        let cancelled = RegisteredScanner::new(&tool, &scratch, || Err("Cancelled".into()))?;
        assert_eq!(
            cancelled
                .inventory(0, &[(-1, 1, 0)])
                .unwrap_err()
                .to_string(),
            "Cancelled"
        );
        Ok(())
    }

    #[test]
    fn signed_coordinates_and_clearance_arguments() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let points = [(-1, 255, 2)];
        let request = clearance_request(tmp.path(), i64::MIN, &points, &[], 7, "result.bin")?;
        assert_eq!(request.args[0], i64::MIN.to_string());
        assert_eq!(&request.args[3..], ["-", "7"]);
        assert_eq!(
            fs::read(request.source)?,
            [255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 2]
        );
        let tmp = tempfile::tempdir()?;
        let request = clearance_request(tmp.path(), 0, &points, &points, 0, "result.bin")?;
        assert_eq!(request.args.len(), 4);
        assert_eq!(fs::read(&request.args[3])?, fs::read(request.source)?);
        Ok(())
    }
    #[test]
    fn validates_coordinates_and_biome_membership() {
        assert!(check_inventory(&[(-1875000, 256, 0)]).is_ok());
        assert!(check_inventory(&[(0, 0, 0), (0, 1, 0)]).is_err());
        assert!(check_inventory(&[(1875000, 0, 0)]).is_err());
        assert!(check_clearance(&[(0, 1, 2)], &[(0, 2, 2)], 0).is_err());
        assert!(check_clearance(&[(0, 256, 2)], &[], 0).is_err());
        assert!(check_clearance(&[(0, 255, 2)], &[(0, 255, 2)], 1_000_000).is_ok());
    }
}
