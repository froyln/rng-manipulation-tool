//! Standalone Witch input schedules.

mod advanced;
mod arithmetic;
mod form;
#[allow(dead_code)]
#[path = "../../src/java_random.rs"]
mod java_random;
pub mod json;
mod perimeter;
mod preflight;
#[allow(dead_code)]
#[path = "../../src/quad_mechanics.rs"]
mod quad_mechanics;
mod queries;
mod scene;
mod scene_validate;
mod schedule;
mod search;
mod strict;
mod validate;
use json::dumps;
pub use preflight::{preflight, registered_cursor_status, registered_strict_status};
pub use schedule::stage_registered_schedule;

/// Stop the current single-request worker at its next checkpoint.
pub fn cancel_worker() {
    CANCEL.store(true, Ordering::Relaxed);
}
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
static CANCEL: AtomicBool = AtomicBool::new(false);
extern "C" fn cancel(_: libc::c_int) {
    cancel_worker()
}
static DEADLINE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
const TIMEOUT: &str = "Advanced Witch comparison exceeded 60 seconds; no complete result.";
const BUILD_ENGINES: &str =
    "cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines";
fn remaining_seconds(max: u64) -> u64 {
    DEADLINE.get().map_or(max, |deadline| {
        deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_secs()
            .min(max)
    })
}
fn checkpoint() -> Result<()> {
    if DEADLINE
        .get()
        .is_some_and(|deadline| std::time::Instant::now() >= *deadline)
    {
        return Err(TIMEOUT.into());
    }
    if CANCEL.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    Ok(())
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn emit(event: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{event}")?;
    out.flush()?;
    Ok(())
}
fn tool_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn read_registered(path: &Path, missing: &str) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            format!(
                "{missing}. Run `{BUILD_ENGINES}` from the repository root. {}: {error}",
                path.display()
            )
            .into()
        } else {
            format!("{}: {error}", path.display()).into()
        }
    })
}

fn engine_startup_error(path: &Path, error: io::Error) -> String {
    format!(
        "Could not start the calculator. Run `{BUILD_ENGINES}` from the repository root. {}: {error}",
        path.display()
    )
}

fn identity() -> Result<String> {
    Ok(schedule_identity(tool_dir())?.1)
}

fn schedule_identity(tool: &Path) -> Result<(Value, String)> {
    let repo = tool.parent().unwrap().parent().unwrap();
    let bytes = read_registered(
        &tool.join("target/schedule.json"),
        "Schedule registration missing",
    )?;
    let record = arithmetic::read_json(&bytes)?;
    let files = record["files"]
        .as_object()
        .ok_or("Missing schedule identity")?;
    if record["schema"] != "standalone-local-build-v1"
        || !files.contains_key("tools/rng_finder/witch/src/schedule.rs")
    {
        return Err(format!(
            "Rebuild the standalone calculators with `{BUILD_ENGINES}` from the repository root."
        )
        .into());
    }
    for (name, expected) in files {
        checkpoint()?;
        if digest(read_registered(
            &repo.join(name),
            "Registered schedule input missing",
        )?) != *expected
        {
            return Err("Schedule implementation identity changed; restore the registered files or review a new registration.".into());
        }
    }
    Ok((record, digest(bytes)))
}

const NAMES: [&str; 2] = ["quad-schedule.json", "quad-schedule.txt"];
fn snapshot_kind(source: &Path) -> Result<&'static str> {
    let mut selected = None;
    for kind in ["pass", "quad", "arithmetic"] {
        if source.join(format!("{kind}-snapshot.json")).try_exists()?
            && selected.replace(kind).is_some()
        {
            return Err("Conflicting Witch snapshots. Run again.".into());
        }
    }
    selected.ok_or_else(|| "Missing Witch snapshot. Run again.".into())
}

// Skip large event arrays while checking the metadata of the exact bytes being copied.
fn validate_pass(
    source: &Path,
    record: &Value,
    data: &[u8],
    registered_advanced: Option<&str>,
) -> Result<()> {
    let report: std::collections::BTreeMap<&str, &serde_json::value::RawValue> =
        serde_json::from_slice(data)?;
    let field = |name: &str| -> Result<&str> {
        Ok(serde_json::from_str(
            report.get(name).ok_or("Missing pass metadata")?.get(),
        )?)
    };
    if record["registration_sha256"] != field("registration_sha256")? {
        return Err("Pass result registration changed. Run again.".into());
    }
    let (advanced, bound) = match field("schema")? {
        "advanced-witch-result-v1" => (true, true),
        "quad-perimeter-candidates-v1" => (false, true),
        "quad-pass-prefix-v1" => (false, report.contains_key("perimeter_request")),
        _ => return Err("Unknown pass result schema.".into()),
    };
    if bound != record.get("request_binding").is_some() {
        return Err("Pass request binding changed. Run again.".into());
    }
    if advanced != record.get("advanced_registration_sha256").is_some()
        || advanced != source.join("advanced-snapshot.json").try_exists()?
    {
        return Err("Advanced Witch snapshot changed. Run again.".into());
    }
    if advanced {
        if record["advanced_registration_sha256"] != field("advanced_registration_sha256")? {
            return Err("Advanced Witch registration changed. Run again.".into());
        }
        if let Some(hash) = registered_advanced {
            advanced::validate_report(data, hash, true)?;
        } else {
            advanced::validate_snapshot(source, data)?;
        }
    }
    Ok(())
}

/// Validate the exact registered report bytes after the caller has verified
/// the parent registration, optional Advanced sidecar and both output hashes.
pub fn validate_registered_pass(
    source: &Path,
    record: &Value,
    data: &[u8],
    advanced: Option<&str>,
) -> Result<()> {
    if advanced.is_some() != record.get("advanced_registration_sha256").is_some() {
        return Err("Advanced Witch registration mismatch.".into());
    }
    if let Some(binding) = record.get("request_binding") {
        scene::validate_source(binding)?;
    }
    validate_pass(source, record, data, advanced)
}

fn export(source: &Path, dest: &Path) -> Result<Value> {
    let kind = snapshot_kind(source)?;
    let names = match kind {
        "pass" => ["pass-result.json", "pass-result.txt"],
        "quad" => NAMES,
        _ => ["arithmetic-result.json", "arithmetic-result.txt"],
    };
    let snapshot = source.join(format!("{kind}-snapshot.json"));
    let raw = fs::read(&snapshot)?;
    let record = arithmetic::read_json(&raw)?;
    let mut created = rng_finder::OutputFiles::default();
    let mut paths = vec![];
    for copy in [true, false] {
        match kind {
            "arithmetic" => arithmetic::validate_snapshot(source)?,
            "pass" => {
                if let Some(b) = record.get("request_binding") {
                    scene::validate_source(b)?;
                }
                if record["registration_sha256"] != scene::identity()?.1 {
                    return Err("Pass registration changed. Run again.".into());
                }
            }
            _ if record["registration_sha256"] != identity()? => {
                return Err("Schedule registration changed. Run again before export.".into())
            }
            _ => {}
        }
        if snapshot_kind(source)? != kind || fs::read(&snapshot)? != raw {
            return Err("Snapshot changed. Run again before export.".into());
        }
        for name in names {
            let data = if name == "pass-result.json"
                && record.get("advanced_registration_sha256").is_some()
            {
                advanced::read_result(source)?
            } else {
                fs::read(source.join(name))?
            };
            if record["outputs"][name] != digest(&data) {
                return Err(if kind == "pass" {
                    "Pass result changed. Run again."
                } else {
                    "Schedule result changed. Run again before export."
                }
                .into());
            }
            if name == "pass-result.json" {
                validate_pass(source, &record, &data, None)?;
            }
            if copy {
                let path = dest.join(name);
                created.create(&path, &data)?;
                paths.push(path);
            }
        }
    }
    checkpoint()?;
    created.commit();
    Ok(json!({"kind":"exported","paths":paths}))
}

/// Calculate using a digest-verified local or staged cursor. The caller verifies the
/// external registration before invocation and again before publishing.
pub fn registered_pass(
    message: &Value,
    output: &Path,
    pin: &str,
    record: &Value,
    validation: Option<&Value>,
    advanced_pin: Option<&str>,
    tool: &Path,
) -> Result<Value> {
    let _cache = strict::cache_scope(true);
    let profile = scene::RegisteredPass {
        pin,
        record,
        advanced_pin,
        tool,
    };
    let event = match message["action"].as_str() {
        Some("advanced_witch") if advanced_pin.is_some() => advanced::run(
            Path::new(
                message["request_path"]
                    .as_str()
                    .ok_or("Missing request path")?,
            ),
            output,
            &message["values"],
            Some(&profile),
        ),
        Some("quad_perimeter_search") => search::run(
            Path::new(
                message["request_path"]
                    .as_str()
                    .ok_or("Missing request path")?,
            ),
            output,
            &message["values"],
            Some((&profile, validation.ok_or("Missing perimeter validation")?)),
        ),
        Some("quad_scene") => scene::run(&message["scene"], output, Some(&profile)),
        Some("quad_perimeter") => perimeter::run(
            Path::new(
                message["request_path"]
                    .as_str()
                    .ok_or("Missing request path")?,
            ),
            output,
            Some(&profile),
        ),
        _ => Err("Unsupported registered pass action".into()),
    }?;
    if std::env::var_os("RNG_REGISTERED_ENGINE_DIR").is_some() {
        let (local, _) = scene::identity()?;
        profile.verify_cursor(&local)?;
        if advanced_pin.is_some() || message["action"] == "quad_perimeter_search" {
            profile.verify_reset(&local)?;
        }
    }
    Ok(event)
}

fn run(field: &mut Option<String>) -> Result<Value> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let r: Value = serde_json::from_str(&line)?;
    rng_java_runtime::profiles::require_standalone(tool_dir())?;
    let path = |key: &str| {
        r[key]
            .as_str()
            .map(PathBuf::from)
            .ok_or("Missing worker path")
    };
    match r["action"].as_str() {
        Some("quad_perimeter_search") => {
            search::run(&path("request_path")?, &path("output")?, &r["values"], None)
        }
        Some("quad_scene") => scene::run(&r["scene"], &path("output")?, None),
        Some("quad_perimeter") => perimeter::run(&path("request_path")?, &path("output")?, None),
        Some("advanced_witch") => {
            advanced::run(&path("request_path")?, &path("output")?, &r["values"], None)
        }
        Some("arithmetic") => arithmetic::run(&path("request_path")?, &path("output")?),
        Some("quad_schedule") => {
            let request = validate::validate(&r["values"]).map_err(|(f, message)| {
                *field = f;
                message
            })?;
            schedule::run(request, &r["values"], &path("output")?)
        }
        Some("export")
            if r.get("expected_sha256").is_none() && r.get("require_populated").is_none() =>
        {
            export(&path("source")?, &path("destination")?)
        }
        _ => Err("Unsupported Witch action.".into()),
    }
}
pub fn serve() -> std::process::ExitCode {
    let _strict_cache = strict::cache_scope(false);
    // SAFETY: the handler only updates an atomic cancellation flag.
    unsafe {
        libc::signal(libc::SIGTERM, cancel as *const () as libc::sighandler_t);
    }
    let mut field = None;
    let event = match rng_java_runtime::with_checkpoint(checkpoint, || run(&mut field)) {
        Ok(value) => value,
        Err(_) if CANCEL.load(Ordering::Relaxed) => json!({"kind":"cancelled","batch":null}),
        Err(error) => {
            json!({"kind":"error","batch":null,"message":error.to_string(),"field":field})
        }
    };
    let failed = event["kind"] == "error";
    if emit(event).is_err() || failed {
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
