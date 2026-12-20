//! Explicit, process-wide Witch registration selection. The parent chooses
//! the validator from the active draft, never from files in the result folder.
use rng_batch::registered_audit::worker;
use std::{
    path::PathBuf,
    process::{Command, ExitCode},
    sync::OnceLock,
};

static SESSION: OnceLock<Session> = OnceLock::new();

struct Session {
    tool: PathBuf,
    pins: [String; 4],
}

fn route(action: &str) -> Result<usize, String> {
    match action {
        "arithmetic" => Ok(0),
        "quad_schedule" => Ok(1),
        "quad_scene" | "quad_perimeter" | "quad_perimeter_search" => Ok(2),
        "advanced_witch" => Ok(3),
        _ => Err("Unknown registered Witch action".into()),
    }
}

fn pin(value: &str) -> Result<String, String> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("Expected an independently trusted lowercase SHA-256 digest".into());
    }
    Ok(value.to_owned())
}

pub fn configure(args: &[String]) -> Result<(), String> {
    let [tool, arithmetic, schedule, pass, advanced] = args else {
        return Err("Usage: --registered-witch TOOL_DIRECTORY ARITHMETIC_SHA256 SCHEDULE_SHA256 PASS_SHA256 ADVANCED_SHA256".into());
    };
    if std::env::var_os("RNG_PYTHON_WITCH").is_some() {
        return Err("Remove RNG_PYTHON_WITCH before selecting registered Witch workers.".into());
    }
    let tool = PathBuf::from(tool)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let root = tool
        .parent()
        .and_then(|p| p.parent())
        .ok_or("Missing registered checkout root")?;
    if !tool.is_dir() || !tool.ends_with("tools/rng_finder") {
        return Err("Expected a registered tools/rng_finder directory".into());
    }
    if std::env::temp_dir()
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(root)
    {
        return Err("Desktop temporary directory must be outside the registered checkout.".into());
    }
    let pins = [pin(arithmetic)?, pin(schedule)?, pin(pass)?, pin(advanced)?];
    SESSION
        .set(Session { tool, pins })
        .map_err(|_| "Registered Witch session already configured".into())
}

pub fn active() -> bool {
    SESSION.get().is_some()
}

pub fn request_path(advanced: bool) -> Option<PathBuf> {
    let session = SESSION.get()?;
    if advanced {
        return Some(session.tool.join("examples/advanced-witch.json"));
    }
    let research = session
        .tool
        .parent()?
        .parent()?
        .join("research/multiple-witch");
    Some(arithmetic_request(&research, &session.pins[0]))
}

fn arithmetic_request(research: &std::path::Path, expected: &str) -> PathBuf {
    use std::io::Read;
    let local = research.join("arithmetic-desktop-local");
    let request = local.join("request.json");
    let valid = (|| -> Option<bool> {
        if !request.is_file() {
            return None;
        }
        let mut raw = Vec::new();
        std::fs::File::open(&request)
            .ok()?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut raw)
            .ok()?;
        if raw.len() > 4 * 1024 * 1024 {
            return None;
        }
        let data: serde_json::Value = serde_json::from_slice(&raw).ok()?;
        Some(
            data["profile"]["sha256"] == expected
                && data["profile"]["manifest"].as_str()? == local.join("profile.json").to_str()?,
        )
    })();
    if valid == Some(true) {
        request
    } else {
        research.join("arithmetic-ui-v2/example-request-v2.json")
    }
}

impl Session {
    fn command(&self, action: &str) -> Result<Command, String> {
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        command
            .arg("--registered-witch-worker")
            .arg(action)
            .arg(&self.tool)
            .arg(&self.pins[route(action)?]);
        if action == "advanced_witch" {
            command.arg(&self.pins[2]);
        }
        Ok(command)
    }
}

pub fn command(action: &str) -> Result<Command, String> {
    SESSION
        .get()
        .ok_or("Missing registered Witch session")?
        .command(action)
}

pub fn preflight(args: &[String]) -> Result<ExitCode, String> {
    configure(args)?;
    let session = SESSION.get().ok_or("Missing registered Witch session")?;
    let request = request_path(false).ok_or("Missing arithmetic request path")?;
    let checks = worker::preflight(&session.tool, &session.pins, &request);
    println!("{checks}");
    let ready = checks.as_object().is_some_and(|map| {
        map.len() == 7
            && map
                .values()
                .all(|v| v.as_str().is_some_and(|s| s.starts_with("ready ")))
    });
    Ok(ExitCode::from(u8::from(!ready)))
}

pub fn serve(args: &[String]) -> Result<ExitCode, String> {
    let [action, tool, digest, rest @ ..] = args else {
        return Err("Usage: --registered-witch-worker ACTION TOOL_DIRECTORY SHA256".into());
    };
    let digest = pin(digest)?;
    let tool = std::path::Path::new(tool);
    match rest {
        [] => {}
        [parent] if action == "advanced_witch" => {
            worker::check_parent(tool, &digest, &pin(parent)?).map_err(|e| e.to_string())?
        }
        _ => return Err("Unexpected registered worker arguments".into()),
    }
    Ok(match route(action)? {
        0 => worker::serve(tool, &digest),
        1 => worker::serve_quad(tool, &digest),
        _ => worker::serve_pass(tool, &digest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_request_needs_the_selected_profile_and_manifest() {
        let root = std::env::temp_dir().join(format!("rng-request-{}", std::process::id()));
        let local = root.join("arithmetic-desktop-local");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&local).unwrap();
        let request = local.join("request.json");
        let pin = "b".repeat(64);
        let fallback = root.join("arithmetic-ui-v2/example-request-v2.json");
        assert_eq!(arithmetic_request(&root, &pin), fallback);
        for name in ["profile.json", "different.json"] {
            std::fs::write(
                &request,
                serde_json::json!({"profile":{"manifest":local.join(name),"sha256":pin}})
                    .to_string(),
            )
            .unwrap();
            assert_eq!(
                arithmetic_request(&root, &pin) == request,
                name == "profile.json"
            );
            assert_eq!(arithmetic_request(&root, &"c".repeat(64)), fallback);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn each_draft_selects_its_own_pin() {
        let session = Session {
            tool: "/fixture/tools/rng_finder".into(),
            pins: std::array::from_fn(|n| n.to_string().repeat(64)),
        };
        for (action, index) in [
            ("arithmetic", 0),
            ("quad_schedule", 1),
            ("quad_scene", 2),
            ("quad_perimeter", 2),
            ("quad_perimeter_search", 2),
            ("advanced_witch", 3),
        ] {
            let command = session.command(action).unwrap();
            let args: Vec<_> = command.get_args().map(|v| v.to_str().unwrap()).collect();
            let mut expected = vec![
                "--registered-witch-worker",
                action,
                "/fixture/tools/rng_finder",
                &session.pins[index],
            ];
            if action == "advanced_witch" {
                expected.push(&session.pins[2]);
            }
            assert_eq!(args, expected);
        }
        assert!(session.command("export").is_err());
        assert!(session.command("search").is_err());
        assert!(pin(&"A".repeat(64)).is_err());
        assert!(pin("").is_err());
    }
}
