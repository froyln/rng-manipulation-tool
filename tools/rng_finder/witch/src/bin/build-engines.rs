//! Build the standalone calculators and register the exact local inputs and binaries.

use rng_witch::json::dumps;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const ENGINES: [&str; 4] = [
    "quad_schedule",
    "quad_pass",
    "advanced_pass",
    "mwr_arithmetic",
];

fn main() -> ExitCode {
    match build() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Could not build standalone calculators: {error}");
            ExitCode::FAILURE
        }
    }
}

fn build() -> Result<()> {
    let witch = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tool = witch
        .parent()
        .ok_or("Missing calculator source directory")?;
    rng_java_runtime::profiles::require_standalone(tool)?;
    let root = tool
        .ancestors()
        .nth(2)
        .ok_or("Missing repository directory")?;
    let target = tool.join("target");
    let mut files = source_hashes(root, tool)?;
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(tool)
        .args(["build", "--locked", "--target-dir"])
        .arg(&target);
    for name in ENGINES {
        cargo.args(["--example", name]);
    }
    let status = cargo.status()?;
    if !status.success() {
        return Err(format!("cargo build exited with {status}").into());
    }

    let [reset, cursor, advanced, arithmetic] = ENGINES.map(|name| {
        target
            .join("debug/examples")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    });
    if source_hashes(root, tool)? != files {
        return Err("Calculator inputs changed during compilation. Rebuild the engines.".into());
    }
    for path in [&reset, &cursor, &advanced, &arithmetic] {
        files.insert(
            relative(root, path)?.into(),
            Value::String(file_digest(path)?),
        );
    }
    let reset = relative(root, &reset)?;
    let mut registration = json!({
        "schema": "standalone-local-build-v1",
        "files": files,
        "engine": relative(root, &cursor)?,
        "reset_engine": reset,
        "advanced_engine": relative(root, &advanced)?,
        "arithmetic_engine": relative(root, &arithmetic)?,
    });
    let pass = dumps(&registration, true, false);
    registration["engine"] = json!(reset);
    let schedule = dumps(&registration, true, false);
    let advanced = dumps(
        &json!({
            "parent_registration_sha256": format!("{:x}", Sha256::digest(pass.as_bytes())),
            "files": files,
        }),
        true,
        false,
    );

    rng_java_runtime::profiles::require_standalone(tool)?;
    let pending = [
        ("pass.json", pass),
        ("schedule.json", schedule),
        ("advanced.json", advanced),
    ]
    .into_iter()
    .map(|(name, data)| -> Result<_> {
        let mut file = NamedTempFile::new_in(&target)?;
        file.write_all(data.as_bytes())?;
        Ok((target.join(name), file))
    })
    .collect::<Result<Vec<_>>>()?;
    for (path, file) in pending {
        file.persist(path)?;
    }
    Ok(())
}

fn source_hashes(root: &Path, tool: &Path) -> Result<Map<String, Value>> {
    let mut paths = vec![tool.join("StrictGaussian.java")];
    for package in [
        tool.to_owned(),
        tool.join("witch"),
        tool.join("java_runtime"),
        tool.join("world"),
    ] {
        paths.push(package.join("Cargo.toml"));
        paths.push(package.join("Cargo.lock"));
        collect(&mut paths, &package.join("src"), &[".rs"], true)?;
    }
    // Development checkouts can also execute the reference workers.
    collect(&mut paths, tool, &[".py"], false)?;
    collect(&mut paths, &tool.join("examples"), &[".rs", ".json"], false)?;
    paths.sort();
    paths
        .iter()
        .map(|path| {
            Ok((
                relative(root, path)?.to_owned(),
                Value::String(file_digest(path)?),
            ))
        })
        .collect()
}

fn collect(
    paths: &mut Vec<PathBuf>,
    directory: &Path,
    suffixes: &[&str],
    recursive: bool,
) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| suffixes.iter().any(|suffix| name.ends_with(suffix)))
        {
            paths.push(path.clone());
        }
        if recursive && entry.file_type()?.is_dir() {
            collect(paths, &path, suffixes, true)?;
        }
    }
    Ok(())
}

fn relative<'a>(root: &Path, path: &'a Path) -> Result<&'a str> {
    Ok(path
        .strip_prefix(root)?
        .to_str()
        .ok_or_else(|| format!("Non-UTF-8 registration path: {}", path.display()))?)
}

fn file_digest(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(format!("{:x}", hash.finalize()))
}
