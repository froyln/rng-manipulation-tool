//! Registered scene, perimeter and Advanced Witch result export.
use super::*;
use crate::registered_audit::{check_registration, checked_json, sha_text};

const NAMES: [&str; 2] = ["pass-result.json", "pass-result.txt"];

fn verify(tool: &Path, pin: &str, advanced: bool) -> Result<String> {
    if !sha_text(pin) {
        return Err("Invalid pass registration digest".into());
    }
    let tool = tool.canonicalize()?;
    let root = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?;
    let research = root.join("research/multiple-witch");
    let pass = research.join("perimeter-v9/registration.json");
    let child = research.join("advanced-witch-v7/registration.json");
    let parent = if advanced {
        let (entry, _) = checked_json(&child, Some(pin))?;
        string(&entry, "parent_registration_sha256")?.to_owned()
    } else {
        pin.to_owned()
    };
    if !sha_text(&parent) {
        return Err("Invalid parent registration digest".into());
    }
    checked_json(&pass, Some(&parent))?;
    if check_registration(
        root,
        &pass,
        "quad-pass-registration-v1",
        &["engine", "reset_engine", "advanced_engine"],
        None,
    )? != parent
    {
        return Err("Pass registration changed.".into());
    }
    if advanced
        && check_registration(
            root,
            &child,
            "advanced-witch-registration-v7",
            &[],
            Some(&parent),
        )? != pin
    {
        return Err("Advanced Witch registration changed.".into());
    }
    Ok(parent)
}

fn marker(path: &Path) -> Result<(Value, String)> {
    if !path.symlink_metadata()?.is_file() {
        return Err("Expected regular pass snapshot".into());
    }
    checked_json(path, None)
}

fn pair(tool: &Path, pin: &str, source: &Path) -> Result<snapshot::Pair> {
    if !source.symlink_metadata()?.is_dir() {
        return Err("Expected a pass directory".into());
    }
    for name in ["quad-snapshot.json", "arithmetic-snapshot.json"] {
        if source.join(name).try_exists()? {
            return Err("Conflicting pass snapshots".into());
        }
    }
    let (record, mut digest) = marker(&source.join("pass-snapshot.json"))?;
    let advanced = record.get("advanced_registration_sha256").is_some();
    let parent = verify(tool, pin, advanced)?;
    if record["registration_sha256"] != parent {
        return Err("Pass registration changed.".into());
    }
    let mut fields = vec!["registration_sha256", "outputs"];
    if let Some(binding) = record.get("request_binding") {
        fields.push("request_binding");
        let path = Path::new(string(binding, "request_path")?);
        if !path.is_absolute() || !path.is_file() {
            return Err("Invalid pass request binding".into());
        }
    }
    if advanced {
        fields.push("advanced_registration_sha256");
        let (sidecar, hash) = marker(&source.join("advanced-snapshot.json"))?;
        request::exact(&sidecar, &["registration_sha256"])?;
        if record["advanced_registration_sha256"] != pin || sidecar["registration_sha256"] != pin {
            return Err("Advanced Witch registration changed.".into());
        }
        digest.push_str(&hash);
    }
    request::exact(&record, &fields)?;
    request::exact(&record["outputs"], &NAMES)?;
    let files = read_pair(
        source,
        NAMES,
        &record,
        if advanced {
            16 * 1024 * 1024
        } else {
            128 * 1024 * 1024
        },
    )?;
    rng_witch::validate_registered_pass(source, &record, &files[0], advanced.then_some(pin))?;
    Ok(snapshot::Pair {
        files,
        marker: digest,
    })
}

fn inputs(
    tool: &Path,
    pin: &str,
    advanced: bool,
    search: bool,
) -> Result<(String, Value, Option<Value>)> {
    let parent = verify(tool, pin, advanced)?;
    let root = tool.canonicalize()?;
    let checkout = root
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?;
    let path = checkout.join("research/multiple-witch/perimeter-v9/registration.json");
    let (record, _) = checked_json(&path, Some(&parent))?;
    let validation = if search {
        let name = "research/multiple-witch/perimeter-v7/validation.json";
        let hash = string(&record["files"], name)?;
        let (data, _) = checked_json(&checkout.join(name), Some(hash))?;
        if data["fixed_points"] != 6
            || data["fixed_conditional_cohort_metric_validated"] != true
            || data["current_request_validated"] != false
            || data["universal_score_validated"] != false
            || data["natural_geometry_independently_verified"] != false
        {
            return Err("Unexpected registered perimeter validation scope.".into());
        }
        Some(data)
    } else {
        None
    };
    Ok((parent, record, validation))
}

pub(super) fn readiness(
    tool: &Path,
    pass: &str,
    advanced: Option<&str>,
    search: bool,
) -> Result<String> {
    let (parent, record, _) = inputs(tool, advanced.unwrap_or(pass), advanced.is_some(), search)?;
    if parent != pass {
        return Err("Advanced Witch parent differs from selected perimeter registration.".into());
    }
    rng_witch::registered_cursor_status(tool, pass, &record, advanced, search)
}

pub(super) fn run(
    tool: &Path,
    pin: &str,
    message: &Value,
    _: &mut Option<String>,
) -> Result<Value> {
    crate::checkpoint()?;
    if message["action"] != "export" {
        let key = match string(message, "action")? {
            "quad_scene" => "scene",
            "quad_perimeter" | "quad_perimeter_search" | "advanced_witch" => "request_path",
            _ => return Err("Unsupported registered pass action.".into()),
        };
        let advanced = message["action"] == "advanced_witch";
        let search = message["action"] == "quad_perimeter_search";
        let mut fields = vec!["action", key, "output"];
        if (search || advanced) && message.get("values").is_some() {
            fields.push("values");
        }
        request::exact(message, &fields)?;
        let output = output_path(tool, message)?;
        let (parent, record, validation) = inputs(tool, pin, advanced, search)?;
        let root = tool.canonicalize()?;
        let scratch = tempfile::tempdir_in(output.parent().unwrap())?;
        let result = scratch.path().join("result");
        let event = rng_witch::registered_pass(
            message,
            &result,
            &parent,
            &record,
            validation.as_ref(),
            advanced.then_some(pin),
            &root,
        )?;
        pair(tool, pin, &result)?;
        crate::checkpoint()?;
        publish(&result, &output)?;
        return Ok(event);
    }
    request::exact(message, &["action", "source", "destination"])?;
    export_pair(tool, pin, message, NAMES, pair, crate::checkpoint)
}
