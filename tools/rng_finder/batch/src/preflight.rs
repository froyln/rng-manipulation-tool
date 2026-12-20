//! Probe standalone prerequisites without installing or replacing registrations.
use super::{check_binary, has_registration, inventory, tool_dir, Result};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

fn status(result: Result<String>) -> String {
    result.unwrap_or_else(|e| format!("unavailable: {e}"))
}

fn cli(tool: &Path) -> Result<String> {
    let binary = tool.join("target/release/rng-finder");
    check_binary(tool, &binary)?;
    executable(&binary)?;
    Ok("ready (release calculator)".into())
}

fn executable(binary: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if binary.metadata()?.permissions().mode() & 0o111 == 0 {
            return Err("The Rust finder is not executable.".into());
        }
    }
    Ok(())
}

// The registered checkout predates the shared calculator library.
// Match its backend.check_binary inputs. Quad has separate registrations.
const REGISTERED_INPUTS: [&str; 6] = [
    "src/main.rs",
    "src/java_random.rs",
    "Cargo.toml",
    "reference/bullet-hopper-grid.schematic",
    "reference/xcom-shared-detector-grid.schematic",
    "reference/command-autosave-detector-1.12.schematic",
];

fn registered_cli(tool: &Path) -> Result<()> {
    let binary = tool.join("target/release/rng-finder");
    if !binary.is_file() {
        return Err("Missing registered calculator.".into());
    }
    executable(&binary)?;
    let built = binary.metadata()?.modified()?;
    for name in REGISTERED_INPUTS {
        if tool.join(name).metadata()?.modified()? > built {
            return Err("Registered calculator is out of date.".into());
        }
    }
    Ok(())
}

fn palette() -> Result<String> {
    let ids = BTreeSet::from([0, 16, 251 * 16 + 14]);
    let states = rng_litematic::legacy_palette(ids.clone())?;
    if !ids.iter().all(|id| states.contains_key(id)) {
        return Err("Native palette omits a required block state.".into());
    }
    Ok("ready (air, stone and cleanup marker)".into())
}

fn static_reference(tool: &Path) -> Result<String> {
    let profile = super::finite_inventory::StaticProfile::load(tool)?;
    super::runtime_receipt::registered(tool)?;
    profile.check(tool)?;
    Ok("ready (sealed static reference, limited seed and footprint)".into())
}

pub fn standalone() -> Value {
    let tool = tool_dir();
    let mut result = json!({"Conventional":status(cli(tool))});
    if super::requires_runtime_validator(tool) {
        let message = "unavailable: registered runtime detected; use its dedicated validator";
        result["Generated cleanup"] = json!(message);
        result["Native palette"] = json!(message);
    } else {
        if has_registration(tool) {
            result["Static population"] = json!(status(static_reference(tool)));
        }
        result["Generated cleanup"] = json!(status(inventory::probe()));
        result["Native palette"] = json!(status(palette()));
    }
    result
}

/// Check the same public calculator and registered dependencies as the
/// desktop session. This does not generate terrain or publish evidence.
#[cfg(target_os = "linux")]
pub fn registered_terrain(tool: &Path, evidence: &Path) -> Value {
    use crate::registered_audit::{generated, verify_dynamic};
    let current_palette = || -> Result<String> {
        let profile = rng_java_runtime::profiles::selected(tool, false)?
            .ok_or("Missing registered palette profile")?;
        let ids = BTreeSet::from([0, 16, 251 * 16 + 14]);
        let states = rng_litematic::generated_palette_properties(tool, &profile, &ids)?;
        if !ids.iter().all(|id| states.contains_key(id)) {
            return Err("Missing registered palette entries".into());
        }
        Ok("ready (registered palette)".into())
    };
    let population = || -> Result<String> {
        if !tool.join("runtime-bindings.json").is_file() {
            return Err("Missing registered runtime bindings.".into());
        }
        crate::finite_inventory::Session::registered(tool, evidence)?;
        crate::populated_plan::fingerprint(tool)?;
        verify_dynamic(tool)?;
        Ok("ready (dynamic population identities)".into())
    };
    json!({
        "Conventional": status(cli(tool_dir())),
        "Generated cleanup": status(generated(tool, false).map(|_| "ready (registered terrain)".into())),
        "Generated slime": status(crate::slime::verify(tool).map(|_| "ready (legacy terrain and eligibility)".into())),
        "Native palette": status(current_palette()),
        "Dynamic population": status(population()),
    })
}

/// Read registration files from a separate checkout. Never execute its code.
pub fn audit_registered(tool: &Path, expected: &str) -> Result<Value> {
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Expected a trusted SHA-256 digest for the registered profile.".into());
    }
    let tool = tool.canonicalize()?;
    if !tool.join("runtime-bindings.json").is_file() {
        return Err("Missing registered runtime bindings.".into());
    }
    let mut report = crate::registered_audit::audit(&tool, expected);
    report["Conventional"] = json!(match registered_cli(&tool) {
        Ok(_) => "verified release calculator freshness".to_owned(),
        Err(e) => format!("unavailable: {e}"),
    });
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_calculator_reports_unavailable_without_building() -> Result<()> {
        let temp = tempfile::tempdir()?;
        assert!(status(cli(temp.path())).starts_with("unavailable: Build the Rust finder"));
        assert!(!temp.path().join("target").exists());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn registered_freshness_separates_quad_sources() -> Result<()> {
        use std::fs::{self, File};
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, SystemTime};
        let dir = tempfile::tempdir()?;
        let tool = dir.path();
        let binary = tool.join("target/release/rng-finder");
        for name in REGISTERED_INPUTS {
            let path = tool.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            File::create(path)?.set_modified(SystemTime::UNIX_EPOCH)?;
        }
        fs::create_dir_all(binary.parent().unwrap())?;
        File::create(&binary)?.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(60))?;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))?;
        File::create(tool.join("src/quad_pass.rs"))?;
        registered_cli(tool)?;
        File::create(tool.join("src/main.rs"))?;
        assert!(registered_cli(tool).is_err());
        Ok(())
    }
}
