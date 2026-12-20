//! Explicit desktop routing for seed-only terrain work in a separate checkout.
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(Clone)]
pub(super) struct Session {
    tool: PathBuf,
    root: PathBuf,
    evidence: PathBuf,
    pub(super) temporary: PathBuf,
}

impl Session {
    pub(super) fn configure(args: &[OsString]) -> Result<Self, String> {
        let [tool, evidence] = args else {
            return Err("Usage: --registered-terrain TOOL_DIRECTORY EVIDENCE".into());
        };
        let tool = canonicalize(Path::new(tool))?;
        if !tool.is_dir() || !tool.ends_with("tools/rng_finder") {
            return Err("Expected a registered tools/rng_finder directory.".into());
        }
        let root = tool.parent().unwrap().parent().unwrap().to_path_buf();
        let installed_tool = canonicalize(&super::worker::tool_dir())?;
        if installed_tool.starts_with(&root)
            || root.starts_with(installed_tool.parent().unwrap().parent().unwrap())
        {
            return Err("Choose a separate registered checkout.".into());
        }
        let temporary = canonicalize(&std::env::temp_dir())?;
        if temporary.starts_with(&root) {
            return Err(
                "Desktop temporary directory must be outside the registered checkout.".into(),
            );
        }
        let evidence = canonicalize(Path::new(evidence))?;
        if !evidence.is_dir() || evidence.starts_with(&root) {
            return Err(
                "Terrain evidence must be a directory outside the registered checkout.".into(),
            );
        }
        Ok(Self {
            tool,
            root,
            evidence,
            temporary,
        })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn preflight(&self) -> ExitCode {
        let report = rng_batch::preflight::registered_terrain(&self.tool, &self.evidence);
        println!("{report:#}");
        if report.as_object().is_some_and(|rows| {
            !rows.is_empty()
                && rows.values().all(|row| {
                    row.as_str()
                        .is_some_and(|value| value.starts_with("ready "))
                })
        }) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    pub(super) fn destination(&self, path: &Path) -> Result<PathBuf, String> {
        let destination = canonicalize(path)?;
        if destination.starts_with(&self.root) {
            return Err("Export destination must be outside the registered checkout.".into());
        }
        Ok(destination)
    }

    pub(super) fn command(
        &self,
        request: &Value,
        standard_mode: bool,
    ) -> Result<Option<Command>, String> {
        let flag = if selects_search(request) {
            "--registered-terrain-worker"
        } else if standard_mode && request["action"] == "export" {
            "--registered-terrain-export"
        } else {
            return Ok(None);
        };
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        command.arg(flag).arg(&self.tool);
        if flag == "--registered-terrain-worker" {
            command.arg(&self.evidence);
        }
        command.env("TMPDIR", &self.temporary);
        Ok(Some(command))
    }
}

fn canonicalize(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn selects_search(request: &Value) -> bool {
    matches!(
        request["action"].as_str(),
        Some("search" | "mob_batch" | "mob_prepare")
    ) && matches!(request["mode"].as_str(), Some("Iron" | "Gold" | "Mob"))
        && request["values"]["world"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
}

pub(super) fn serve_search(args: &[OsString]) -> Result<ExitCode, String> {
    let [tool, evidence] = args else {
        return Err("Usage: --registered-terrain-worker TOOL_DIRECTORY EVIDENCE".into());
    };
    Ok(rng_batch::serve_registered(
        Path::new(tool),
        Path::new(evidence),
    ))
}

pub(super) fn serve_export(args: &[OsString]) -> Result<ExitCode, String> {
    let [tool] = args else {
        return Err("Usage: --registered-terrain-export TOOL_DIRECTORY".into());
    };
    let tool = Path::new(tool);
    Ok(rng_export_worker::serve_registered(
        tool,
        |plan, artifact_sha256| {
            rng_batch::populated_plan::validate_pinned_plan(tool, plan, artifact_sha256)
                .map_err(|error| std::io::Error::other(error.to_string()))
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::selects_search;
    use serde_json::json;

    #[test]
    fn registered_routing_is_limited_to_seed_only_terrain_requests() {
        for action in ["search", "mob_batch", "mob_prepare"] {
            for mode in ["Iron", "Gold", "Mob"] {
                let mut request = json!({"action":action,"mode":mode,"values":{"world":""}});
                assert!(selects_search(&request));
                request["values"]["world"] = json!("/saved-world");
                assert!(!selects_search(&request));
            }
        }
        for mode in ["Fortune", "Quad Witch", "Advanced Witch RNG"] {
            assert!(!selects_search(
                &json!({"action":"search","mode":mode,"values":{"world":""}})
            ));
        }
        assert!(!selects_search(
            &json!({"action":"world","mode":"Iron","path":"/saved-world"})
        ));
    }
}
