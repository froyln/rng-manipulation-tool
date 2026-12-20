//! Linux worker. Only ordinary exports with pinned inputs are supported.
//! The desktop can additionally supply a populated inventory validator.
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

static CANCELLED: AtomicBool = AtomicBool::new(false);
extern "C" fn cancel(_: libc::c_int) {
    CANCELLED.store(true, Ordering::Relaxed);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    source: PathBuf,
    destination: PathBuf,
    expected_sha256: BTreeMap<String, String>,
    #[serde(default)]
    require_populated: bool,
}

const CHANGED: &str = "Candidate changed. Find the candidate again.";
const PLAN: &str = "rng-finder-plan.txt";
const MISSING: &str = "Completed candidate files are missing. Find the candidate again.";

fn check_source(source: &Path) -> io::Result<&'static str> {
    for name in [
        "advanced-snapshot.json",
        "pass-snapshot.json",
        "quad-snapshot.json",
        "arithmetic-snapshot.json",
    ] {
        match source.join(name).symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => {
                return Err(io::Error::other(
                    "Snapshot requires specialized validation.",
                ))
            }
        }
    }
    let mut files = ["rng-combined.litematic", "rng-combined.schematic"]
        .into_iter()
        .filter(|name| source.join(name).is_file());
    let name = files.next().ok_or_else(|| io::Error::other(MISSING))?;
    if files.next().is_some() || !source.join(PLAN).is_file() {
        return Err(io::Error::other(MISSING));
    }
    for file in [name, PLAN] {
        if !source.join(file).symlink_metadata()?.is_file() {
            return Err(io::Error::other(MISSING));
        }
    }
    Ok(name)
}

fn checkpoint() -> io::Result<()> {
    if CANCELLED.load(Ordering::Relaxed) {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    Ok(())
}

fn unchanged(original: &Metadata, current: &Metadata) -> io::Result<()> {
    if !current.is_file()
        || current.len() != original.len()
        || current.modified()? != original.modified()?
    {
        return Err(io::Error::other(CHANGED));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (original.dev(), original.ino()) != (current.dev(), current.ino()) {
            return Err(io::Error::other(CHANGED));
        }
    }
    Ok(())
}

fn open_input(path: &Path, original: &Metadata) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A source replaced between inspection and open must not block on a FIFO.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    unchanged(original, &file.metadata()?)?;
    Ok(file)
}

// A concurrent rename must not turn rollback into deletion of someone else's file.
#[cfg(unix)]
fn validate_output(path: &Path, file: &File) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let current = path.symlink_metadata()?;
    let opened = file.metadata()?;
    if (opened.dev(), opened.ino()) != (current.dev(), current.ino()) {
        return Err(io::Error::other("Export file was replaced."));
    }
    Ok(())
}

#[cfg(not(unix))]
fn validate_output(path: &Path, _: &File) -> io::Result<()> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("Export file was replaced."));
    }
    Ok(())
}

type Validator<'a> = dyn Fn(&str, &str) -> io::Result<()> + 'a;

fn export(request: Request, validate: &Validator<'_>) -> io::Result<Vec<PathBuf>> {
    if request.action != "export" {
        return Err(io::Error::other("Unknown desktop action."));
    }
    checkpoint()?;
    let source = &request.source;
    let name = check_source(source)?;
    let hashes = request.expected_sha256;
    if hashes.len() != 2 || !hashes.contains_key(name) || !hashes.contains_key(PLAN) {
        return Err(io::Error::other(
            "Expected hashes for both candidate files.",
        ));
    }
    let input_paths = [source.join(name), source.join(PLAN)];
    let before = [
        input_paths[0].symlink_metadata()?,
        input_paths[1].symlink_metadata()?,
    ];
    let mut artifact = open_input(&input_paths[0], &before[0])?;
    let mut plan = String::new();
    open_input(&input_paths[1], &before[1])?.read_to_string(&mut plan)?;
    let populated = plan.contains("Finite populated inventory JSON:");
    if request.require_populated && !populated {
        return Err(io::Error::other(
            "Populated cleanup marker missing. Find the candidate again.",
        ));
    }
    // Both streamed files must match these pins before the final identity check.
    if populated {
        if format!("{:x}", Sha256::digest(plan.as_bytes())) != hashes[PLAN] {
            return Err(io::Error::other(CHANGED));
        }
        validate(&plan, &hashes[name])?;
    }
    let mut created = Vec::new();
    let result = (|| {
        let mut plan_bytes = plan.as_bytes();
        for (file, input) in [
            (name, &mut artifact as &mut dyn Read),
            (PLAN, &mut plan_bytes),
        ] {
            checkpoint()?;
            let path = request.destination.join(file);
            let output = File::create_new(&path)?;
            created.push((path, output));
            let output = &mut created.last_mut().unwrap().1;
            let mut hash = Sha256::new();
            let mut buffer = [0; 65536];
            loop {
                checkpoint()?;
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
                output.write_all(&buffer[..n])?;
            }
            if format!("{:x}", hash.finalize()) != hashes[file] {
                return Err(io::Error::other(CHANGED));
            }
            output.sync_all()?;
        }
        if populated {
            validate(&plan, &hashes[name])?;
        }
        if check_source(source)? != name {
            return Err(io::Error::other(MISSING));
        }
        for (path, original) in input_paths.iter().zip(&before) {
            unchanged(original, &path.symlink_metadata()?)?;
        }
        for (path, file) in &created {
            validate_output(path, file)?;
        }
        checkpoint()
    })();
    if let Err(error) = result {
        let mut failures = Vec::new();
        for (path, file) in created {
            match validate_output(&path, &file).and_then(|()| fs::remove_file(&path)) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => failures.push(format!("{}: {e}", path.display())),
            }
        }
        if !failures.is_empty() {
            return Err(io::Error::other(format!(
                "{error}; rollback failed: {failures:?}"
            )));
        }
        return Err(error);
    }
    Ok(created.into_iter().map(|(path, _)| path).collect())
}

fn run(tool: Option<&Path>, validate: &Validator<'_>) -> io::Result<Vec<PathBuf>> {
    // SAFETY: the handler only sets a lock-free atomic flag.
    if unsafe { libc::signal(libc::SIGTERM, cancel as *const () as libc::sighandler_t) }
        == libc::SIG_ERR
    {
        return Err(io::Error::last_os_error());
    }
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let mut request: Request = serde_json::from_str(&line)?;
    if let Some(tool) = tool {
        let tool = tool.canonicalize()?;
        let checkout = tool
            .ancestors()
            .nth(2)
            .ok_or_else(|| io::Error::other("Missing registered root"))?;
        request.destination = request.destination.canonicalize()?;
        if request.destination.starts_with(checkout) {
            return Err(io::Error::other(
                "Choose a destination outside the registered checkout.",
            ));
        }
    }
    export(request, validate)
}

pub fn serve() -> std::process::ExitCode {
    serve_with_validator(|_, _| {
        Err(io::Error::other(
            "Populated cleanup requires specialized validation.",
        ))
    })
}

/// Run the worker with pre-copy and post-copy checks for populated reports.
pub fn serve_with_validator(
    validate: impl Fn(&str, &str) -> io::Result<()>,
) -> std::process::ExitCode {
    respond(run(None, &validate))
}

pub fn serve_registered(
    tool: &Path,
    validate: impl Fn(&str, &str) -> io::Result<()>,
) -> std::process::ExitCode {
    respond(run(Some(tool), &validate))
}

fn respond(result: io::Result<Vec<PathBuf>>) -> std::process::ExitCode {
    let event = match result {
        Ok(paths) => json!({"kind":"exported","paths":paths}),
        Err(e) if CANCELLED.load(Ordering::Relaxed) && e.kind() == io::ErrorKind::Interrupted => {
            json!({"kind":"cancelled","batch":null})
        }
        Err(e) => json!({"kind":"error","message":e.to_string(),"field":null,"batch":null}),
    };
    println!("{event}");
    std::process::ExitCode::from((event["kind"] == "error") as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn post_copy_identity_failure_rolls_back_only_created_files() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("rng-validator-{}", std::process::id()));
        fs::create_dir(&root)?;
        let dest = root.join("export");
        fs::create_dir(&dest)?;
        fs::write(dest.join("existing"), b"keep")?;
        let name = "rng-combined.schematic";
        let plan = "Finite populated inventory JSON:\n{}";
        fs::write(root.join(name), b"data")?;
        fs::write(root.join(PLAN), plan)?;
        let pin = format!("{:x}", Sha256::digest(b"data"));
        let request = Request {
            action: "export".into(),
            source: root.clone(),
            destination: dest.clone(),
            require_populated: true,
            expected_sha256: BTreeMap::from([
                (name.to_owned(), pin.clone()),
                (PLAN.to_owned(), format!("{:x}", Sha256::digest(plan))),
            ]),
        };
        let calls = Cell::new(0);
        let result = export(request, &|metadata, hash| {
            assert_eq!(metadata, plan);
            assert_eq!(hash, pin);
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                assert_eq!(fs::read(dest.join(name))?, b"data");
                return Err(io::Error::other("profile changed"));
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().to_string(), "profile changed");
        assert_eq!(calls.get(), 2);
        assert_eq!(fs::read_dir(&dest)?.count(), 1);
        assert_eq!(fs::read(dest.join("existing"))?, b"keep");
        fs::remove_dir_all(root)
    }
}
