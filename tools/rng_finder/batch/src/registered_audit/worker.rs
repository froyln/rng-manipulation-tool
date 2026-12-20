//! Opt-in registered workers. All writes stay outside the inspected tree.
use super::{calculate_registered, request, snapshot, string, Result};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub(crate) fn external_directory(tool: &Path, dir: &Path) -> Result<PathBuf> {
    let tool = tool.canonicalize()?;
    let root = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?;
    let dir = dir.canonicalize()?;
    if !dir.is_dir() || dir.starts_with(root) {
        return Err("Choose an existing directory outside the registered checkout.".into());
    }
    Ok(dir)
}

#[cfg(target_os = "linux")]
pub(crate) fn publish(staging: &Path, output: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(staging.as_os_str().as_bytes())?;
    let to = CString::new(output.as_os_str().as_bytes())?;
    // SAFETY: both paths remain NUL-terminated for the duration of renameat2.
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn publish(_: &Path, _: &Path) -> Result<()> {
    Err("Registered arithmetic publication requires Linux.".into())
}

pub(super) fn run(
    tool: &Path,
    pin: &str,
    message: &Value,
    cancelled: impl Fn() -> bool,
) -> Result<Value> {
    let check = || -> Result<()> {
        if cancelled() {
            return Err("Cancelled".into());
        }
        Ok(())
    };
    check()?;
    match string(message, "action")? {
        "arithmetic" => {
            request::exact(message, &["action", "request_path", "output"])?;
            let path = Path::new(string(message, "request_path")?);
            let output = output_path(tool, message)?;
            let calculated = calculate_registered(tool, pin, path)?;
            check()?;
            let staging = tempfile::tempdir_in(output.parent().unwrap())?;
            for (name, data) in [
                (snapshot::OUTPUTS[0], calculated.report),
                (snapshot::OUTPUTS[1], calculated.plan),
                (snapshot::SNAPSHOT, calculated.snapshot),
            ] {
                check()?;
                std::fs::write(staging.path().join(name), data)?;
            }
            snapshot::verified_pair(tool, pin, staging.path())?;
            check()?;
            publish(staging.path(), &output)?;
            let _ = staging.keep();
            Ok(calculated.event)
        }
        "export" => {
            request::exact(message, &["action", "source", "destination"])?;
            export_pair(
                tool,
                pin,
                message,
                snapshot::OUTPUTS,
                snapshot::verified_pair,
                check,
            )
        }
        _ => Err("Unsupported registered arithmetic action.".into()),
    }
}

fn output_path(tool: &Path, message: &Value) -> Result<PathBuf> {
    let output = Path::new(string(message, "output")?);
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = external_directory(tool, parent)?;
    let output = parent.join(output.file_name().ok_or("Invalid result directory")?);
    Ok(output)
}

fn export_pair(
    tool: &Path,
    pin: &str,
    message: &Value,
    names: [&str; 2],
    verify: fn(&Path, &str, &Path) -> Result<snapshot::Pair>,
    check: impl Fn() -> Result<()>,
) -> Result<Value> {
    let source = Path::new(string(message, "source")?);
    let destination = external_directory(tool, Path::new(string(message, "destination")?))?;
    let pair = verify(tool, pin, source)?;
    let mut files = rng_finder::OutputFiles::default();
    let mut paths = vec![];
    for (name, bytes) in names.into_iter().zip(pair.files) {
        check()?;
        let path = destination.join(name);
        files.create(&path, bytes)?;
        paths.push(path);
    }
    check()?;
    if verify(tool, pin, source)?.marker != pair.marker {
        return Err("Registered snapshot changed during export.".into());
    }
    check()?;
    files.commit();
    Ok(json!({"kind":"exported","paths":paths}))
}

type Handler = fn(&Path, &str, &Value, &mut Option<String>) -> Result<Value>;

fn read_and_run(
    tool: &Path,
    pin: &str,
    handler: Handler,
    field: &mut Option<String>,
) -> Result<Value> {
    use std::io::Read;
    let mut line = Vec::new();
    let stdin = io::stdin().lock();
    #[cfg(unix)]
    let stdin = {
        use std::io::IsTerminal;
        let input: Box<dyn Read> = if stdin.is_terminal() {
            Box::new(stdin)
        } else {
            Box::new(rng_finder::InterruptiblePipe::new(
                stdin,
                crate::checkpoint,
            )?)
        };
        io::BufReader::new(input)
    };
    stdin
        .take(super::JSON_LIMIT + 1)
        .read_until(b'\n', &mut line)?;
    if line.len() as u64 > super::JSON_LIMIT {
        return Err("Worker request size limit".into());
    }
    let message = crate::receipt::parse_unique(&line, super::JSON_LIMIT as usize)?;
    handler(tool, pin, &message, field)
}

fn arithmetic(tool: &Path, pin: &str, message: &Value, _: &mut Option<String>) -> Result<Value> {
    if message["action"] == "arithmetic" {
        crate::send(
            json!({"kind":"progress","stage":"Validating explicit request and registered laboratory identity…"}),
        )?;
    }
    run(tool, pin, message, || crate::CANCEL.load(Ordering::Relaxed))
}

pub fn serve(tool: &Path, pin: &str) -> std::process::ExitCode {
    serve_with(tool, pin, arithmetic)
}

#[cfg(feature = "rng-witch")]
mod quad;

#[cfg(feature = "rng-witch")]
mod pass;

#[cfg(feature = "rng-witch")]
pub fn preflight(tool: &Path, pins: &[String; 4], request: &Path) -> Value {
    fn status(result: Result<String>) -> String {
        result.unwrap_or_else(|error| format!("unavailable: {error}"))
    }
    let [arithmetic, schedule, parent, advanced] = pins;
    let calculated = calculate_registered(tool, arithmetic, request).and_then(|result| {
        if result.unavailable.is_some() {
            return Err("Default arithmetic request stopped early".into());
        }
        Ok("ready with verified default arithmetic request".into())
    });
    let perimeter = status(pass::readiness(tool, parent, None, false));
    json!({
        "arithmetic":status(calculated),
        "strict_math":status(rng_witch::registered_strict_status()),
        "quad_schedule":status(quad::verify(tool,schedule).map(|_|"ready with verified schedule registration".into())),
        "quad_scene":perimeter,
        "quad_perimeter":perimeter,
        "quad_perimeter_search":status(pass::readiness(tool,parent,None,true)),
        "advanced_witch":status(pass::readiness(tool,parent,Some(advanced),false))
    })
}

#[cfg(feature = "rng-witch")]
pub fn check_parent(tool: &Path, advanced: &str, parent: &str) -> Result<()> {
    let tool = tool.canonicalize()?;
    let root = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?;
    let (record, _) = super::checked_json(
        &root.join("research/multiple-witch/advanced-witch-v7/registration.json"),
        Some(advanced),
    )?;
    if record["parent_registration_sha256"] != parent {
        return Err("Advanced Witch parent differs from selected perimeter registration.".into());
    }
    Ok(())
}

#[cfg(feature = "rng-witch")]
pub fn serve_pass(tool: &Path, pin: &str) -> std::process::ExitCode {
    serve_with(tool, pin, pass::run)
}

#[cfg(feature = "rng-witch")]
fn read_pair(
    source: &Path,
    names: [&str; 2],
    record: &Value,
    json_limit: usize,
) -> Result<[Vec<u8>; 2]> {
    use super::open;
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut files = [Vec::new(), Vec::new()];
    for (name, bytes) in names.into_iter().zip(&mut files) {
        let path = source.join(name);
        if !path.symlink_metadata()?.is_file() {
            return Err("Expected regular result file".into());
        }
        let limit = if name.ends_with(".json") {
            json_limit
        } else {
            128 * 1024 * 1024
        };
        let mut reader = open(&path)?;
        let mut block = [0; 65536];
        let mut digest = Sha256::new();
        loop {
            crate::checkpoint()?;
            let count = reader.read(&mut block)?;
            if count == 0 {
                break;
            }
            if bytes.len() + count > limit {
                return Err("Result size limit".into());
            }
            digest.update(&block[..count]);
            bytes.extend_from_slice(&block[..count]);
        }
        if record["outputs"][name] != format!("{:x}", digest.finalize()) {
            return Err("Result changed. Run again before export.".into());
        }
    }
    Ok(files)
}

#[cfg(feature = "rng-witch")]
pub fn serve_quad(tool: &Path, pin: &str) -> std::process::ExitCode {
    serve_with(tool, pin, quad::run)
}

extern "C" fn cancel(signal: libc::c_int) {
    crate::cancel(signal);
    #[cfg(feature = "rng-witch")]
    rng_witch::cancel_worker();
}

fn serve_with(tool: &Path, pin: &str, handler: Handler) -> std::process::ExitCode {
    // SAFETY: the process signal handler only sets an atomic flag.
    unsafe {
        for signal in [libc::SIGINT, libc::SIGTERM] {
            libc::signal(signal, cancel as *const () as libc::sighandler_t);
        }
    }
    let mut field = None;
    let event = match read_and_run(tool, pin, handler, &mut field) {
        Ok(value) => value,
        Err(_) if crate::CANCEL.load(Ordering::Relaxed) => json!({"kind":"cancelled","batch":null}),
        Err(error) => {
            json!({"kind":"error","message":error.to_string(),"batch":null,"field":field})
        }
    };
    let failed = event["kind"] == "error";
    std::process::ExitCode::from(u8::from(crate::send(event).is_err() || failed))
}
