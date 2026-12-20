use crate::{advanced, scene, schedule_identity, strict, tool_dir, Result};
use serde_json::{json, Value};
use std::{fs, path::Path};

const RESET: &str = "quad_schedule";
const CURSOR: &str = "quad_pass";
const ADVANCED: &str = "advanced_pass";
const ARITHMETIC: &str = "mwr_arithmetic";

/// Report the availability of the four standalone calculators without
/// launching an example engine, Java compiler, or JVM.
pub fn preflight() -> Value {
    at(tool_dir())
}

/// Compare the selected external profile with the local worker's actual
/// cursor and reset binaries. No engine or Java process is launched.
pub fn registered_cursor_status(
    tool: &Path,
    pin: &str,
    record: &Value,
    advanced_pin: Option<&str>,
    search: bool,
) -> Result<String> {
    let profile = scene::RegisteredPass {
        tool,
        pin,
        record,
        advanced_pin,
    };
    let (local, hash) = scene::identity()?;
    if advanced_pin.is_some() {
        advanced::identity_with_parent(tool_dir(), &local, &hash)?;
        verify_engine(tool_dir(), &local, "advanced_engine", ADVANCED)?;
    } else {
        verify_engine(tool_dir(), &local, "engine", CURSOR)?;
    }
    profile.verify_cursor(&local)?;
    if search || advanced_pin.is_some() {
        verify_engine(tool_dir(), &local, "reset_engine", RESET)?;
        profile.verify_reset(&local)?;
    }
    profile.verify_policy(&local, Some("pinned_jdk8"))?;
    Ok("ready with matching cursor and Gaussian profile".into())
}

pub fn registered_strict_status() -> Result<String> {
    strict::preflight(tool_dir(), false)?;
    Ok("ready with verified JDK8 StrictMath files".into())
}

fn at(tool: &Path) -> Value {
    if let Err(error) = rng_java_runtime::profiles::require_standalone(tool) {
        let unavailable = format!("unavailable: {error}");
        return json!({
            "Quad schedules": unavailable,
            "Quad perimeter": unavailable,
            "Advanced Witch": unavailable,
            "Explicit arithmetic": unavailable,
        });
    }
    let schedule = schedule_identity(tool).and_then(|(record, _)| {
        verify_engine(tool, &record, "engine", RESET)?;
        verify_engine(tool, &record, "reset_engine", RESET)?;
        Ok("ready with registered schedule inputs".to_owned())
    });
    let pass = scene::identity_at(tool);
    let (perimeter, advanced, arithmetic) = match pass {
        Ok((record, hash)) => (
            verify_engine(tool, &record, "engine", CURSOR).map(|()| strict_status(tool, false)),
            advanced::identity_with_parent(tool, &record, &hash)
                .and_then(|_| verify_engine(tool, &record, "advanced_engine", ADVANCED))
                .map(|()| strict_status(tool, true)),
            verify_engine(tool, &record, "arithmetic_engine", ARITHMETIC)
                .map(|()| "ready with registered explicit arithmetic engine".to_owned()),
        ),
        Err(error) => {
            let message = error.to_string();
            (
                Err(message.clone().into()),
                Err(message.clone().into()),
                Err(message.into()),
            )
        }
    };
    json!({
        "Quad schedules": status(schedule),
        "Quad perimeter": status(perimeter),
        "Advanced Witch": status(advanced),
        "Explicit arithmetic": status(arithmetic),
    })
}

fn status(result: Result<String>) -> String {
    result.unwrap_or_else(|error| format!("unavailable: {error}"))
}

fn strict_status(tool: &Path, current: bool) -> String {
    match strict::preflight(tool, current) {
        Ok(()) => "ready with registered engine and pinned StrictMath".to_owned(),
        Err(error) => format!("ready with registered engine (StrictMath unavailable: {error})"),
    }
}

fn engine_path(name: &str) -> String {
    Path::new("tools/rng_finder/target/debug/examples")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn verify_engine(tool: &Path, registration: &Value, key: &str, name: &str) -> Result<()> {
    let expected = engine_path(name);
    let path = registration[key]
        .as_str()
        .ok_or_else(|| format!("Missing registered {key} path"))?;
    if Path::new(path).as_os_str() != Path::new(&expected).as_os_str() {
        return Err(format!("Unexpected registered {key} path (expected {expected})").into());
    }
    if registration["files"]
        .get(path)
        .and_then(Value::as_str)
        .is_none()
    {
        return Err(format!("Engine {path} is missing from registered files").into());
    }
    let repo = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("Missing RNG finder repository root")?;
    executable(&repo.join(path))
}

pub(super) fn executable(path: &Path) -> Result<()> {
    let metadata = fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let permitted = metadata.is_file();
    #[cfg(unix)]
    let permitted = {
        use std::os::unix::fs::PermissionsExt;
        permitted && metadata.permissions().mode() & 0o111 != 0
    };
    if !permitted {
        return Err(format!("{} is not executable", path.display()).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest;
    use serde_json::Map;

    fn write_record(tool: &Path, name: &str, value: &Value) -> Result<String> {
        let bytes = serde_json::to_vec(value)?;
        fs::write(tool.join("target").join(name), &bytes)?;
        Ok(digest(bytes))
    }

    fn synthetic_registration(repo: &Path) -> Result<Value> {
        let mut files = Map::new();
        for (path, executable) in [RESET, CURSOR, ADVANCED, ARITHMETIC]
            .map(|name| (engine_path(name), true))
            .into_iter()
            .chain([("tools/rng_finder/witch/src/schedule.rs".to_owned(), false)])
        {
            let full_path = repo.join(&path);
            fs::create_dir_all(full_path.parent().unwrap())?;
            fs::write(&full_path, b"preflight fixture")?;
            #[cfg(unix)]
            if executable {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&full_path, fs::Permissions::from_mode(0o755))?;
            }
            let _ = executable;
            files.insert(path, json!(digest(b"preflight fixture")));
        }
        Ok(json!({
            "schema": "standalone-local-build-v1",
            "engine": engine_path(CURSOR),
            "reset_engine": engine_path(RESET),
            "advanced_engine": engine_path(ADVANCED),
            "arithmetic_engine": engine_path(ARITHMETIC),
            "files": files
        }))
    }

    #[test]
    fn registered_checkout_never_reports_standalone_engines() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("runtime-bindings.json"), b"invalid").unwrap();
        let report = at(root.path());
        let fields = report.as_object().unwrap();
        assert_eq!(fields.len(), 4);
        assert!(fields.values().all(|v| v
            .as_str()
            .unwrap()
            .starts_with("unavailable: Registered checkout")));
    }

    #[test]
    fn reports_missing_registrations_for_all_four_modes() -> Result<()> {
        let repo = tempfile::tempdir()?;
        let states = at(&repo.path().join("tools/rng_finder"));
        assert_eq!(states.as_object().unwrap().len(), 4);
        assert!(states.as_object().unwrap().values().all(|value| {
            let status = value.as_str().unwrap();
            status.starts_with("unavailable: ") && status.contains(crate::BUILD_ENGINES)
        }));
        Ok(())
    }

    #[test]
    fn checks_each_engine_and_advanced_parent_without_running_a_calculation() -> Result<()> {
        let repo = tempfile::tempdir()?;
        let tool = repo.path().join("tools/rng_finder");
        let mut pass = synthetic_registration(repo.path())?;
        let mut schedule = pass.clone();
        schedule["engine"] = json!(engine_path(RESET));
        write_record(&tool, "schedule.json", &schedule)?;
        let pass_hash = write_record(&tool, "pass.json", &pass)?;
        let states = at(&tool);
        let advanced = states["Advanced Witch"].as_str().unwrap();
        assert!(advanced.contains("Advanced Witch registration missing"));
        assert!(advanced.contains(crate::BUILD_ENGINES));
        write_record(
            &tool,
            "advanced.json",
            &json!({
                "parent_registration_sha256": pass_hash,
                "files": pass["files"],
            }),
        )?;
        let states = at(&tool);
        assert!(states
            .as_object()
            .unwrap()
            .values()
            .all(|value| { value.as_str().unwrap().starts_with("ready ") }));
        for mode in ["Quad perimeter", "Advanced Witch"] {
            assert!(states[mode]
                .as_str()
                .unwrap()
                .contains("StrictMath unavailable"));
        }

        pass["engine"] = json!(engine_path(RESET));
        pass["files"]
            .as_object_mut()
            .unwrap()
            .remove(&engine_path(ARITHMETIC));
        write_record(&tool, "pass.json", &pass)?;
        let states = at(&tool);
        assert!(states["Quad schedules"]
            .as_str()
            .unwrap()
            .starts_with("ready "));
        assert!(states["Quad perimeter"]
            .as_str()
            .unwrap()
            .contains("Unexpected registered engine path"));
        assert!(states["Advanced Witch"]
            .as_str()
            .unwrap()
            .contains("parent registration changed"));
        assert!(states["Explicit arithmetic"]
            .as_str()
            .unwrap()
            .contains("missing from registered files"));
        Ok(())
    }
}
