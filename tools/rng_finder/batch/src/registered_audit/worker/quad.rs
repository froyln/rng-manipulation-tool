//! Registered Quad schedules use the shared finite scheduler and an external pin.
use super::*;
use crate::registered_audit::{checked_json, sha_text, verify_registration};

const NAMES: [&str; 2] = ["quad-schedule.json", "quad-schedule.txt"];

pub(super) fn verify(tool: &Path, pin: &str) -> Result<()> {
    let tool = tool.canonicalize()?;
    let root = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?;
    let path = root.join("research/multiple-witch/schedule-v5/registration.json");
    if !sha_text(pin) {
        return Err("Invalid schedule registration digest".into());
    }
    checked_json(&path, Some(pin))?;
    if verify_registration(
        root,
        &path,
        "quad-schedule-registration-v2",
        &["engine"],
        None,
        crate::registered_audit::calculator_cache()?,
    )? != pin
    {
        return Err("Schedule registration changed.".into());
    }
    Ok(())
}

fn pair(tool: &Path, pin: &str, source: &Path) -> Result<snapshot::Pair> {
    verify(tool, pin)?;
    if !source.symlink_metadata()?.is_dir() {
        return Err("Expected a Quad schedule directory".into());
    }
    for marker in [
        "pass-snapshot.json",
        "advanced-snapshot.json",
        "arithmetic-snapshot.json",
    ] {
        if source.join(marker).try_exists()? {
            return Err("Conflicting schedule snapshots".into());
        }
    }
    let path = source.join("quad-snapshot.json");
    if !path.symlink_metadata()?.is_file() {
        return Err("Expected regular schedule snapshot".into());
    }
    let (record, marker) = checked_json(&path, None)?;
    request::exact(&record, &["registration_sha256", "outputs"])?;
    request::exact(&record["outputs"], &NAMES)?;
    if record["registration_sha256"] != pin {
        return Err("Schedule registration changed.".into());
    }
    let files = read_pair(source, NAMES, &record, 128 * 1024 * 1024)?;
    Ok(snapshot::Pair { files, marker })
}

pub(super) fn run(
    tool: &Path,
    pin: &str,
    message: &Value,
    field: &mut Option<String>,
) -> Result<Value> {
    crate::checkpoint()?;
    match string(message, "action")? {
        "quad_schedule" => {
            request::exact(message, &["action", "values", "output"])?;
            let output = output_path(tool, message)?;
            verify(tool, pin)?;
            let (staging, event) =
                rng_witch::stage_registered_schedule(&message["values"], &output, pin, field)?;
            verify(tool, pin)?;
            crate::checkpoint()?;
            publish(staging.path(), &output)?;
            let _ = staging.keep();
            Ok(event)
        }
        "export" => {
            request::exact(message, &["action", "source", "destination"])?;
            export_pair(tool, pin, message, NAMES, pair, crate::checkpoint)
        }
        _ => Err("Unsupported registered schedule action.".into()),
    }
}
