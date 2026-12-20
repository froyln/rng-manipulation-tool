//! Slime eligibility and ordinary palette conversion pin different host files.
//! Keep the palette in the desktop namespace and isolate only the legacy scan.
use super::*;
use std::process::Command;

impl Context {
    pub(super) fn clearance(
        &self,
        scanner: &mut rng_terrain::Scanner,
        source: &Path,
        plan: &str,
        limit: u32,
    ) -> Result<(bool, String)> {
        if let (Some(runtime), Some(root)) =
            (&self.registered, std::env::var_os("RNG_LEGACY_SLIME_ROOT"))
        {
            if self.mode == "Mob" && self.values["mob"] == "slime" {
                if !plan.lines().any(|line| line == "Target: slime") {
                    return Err("Missing Slime target in generated plan.".into());
                }
                return isolated(&runtime.tool, Path::new(&root), source, plan, limit);
            }
        }
        scanner.scan(source, plan, limit, true)
    }
}

fn isolated(
    tool: &Path,
    root: &Path,
    source: &Path,
    plan: &str,
    limit: u32,
) -> Result<(bool, String)> {
    let response = invoke(tool, root, Some((source, plan, limit)))?;
    match (response["accepted"].as_bool(), response["report"].as_str()) {
        (Some(accepted), Some(report)) => Ok((accepted, report.to_owned())),
        _ => Err("Invalid registered Slime response.".into()),
    }
}

pub(super) fn verify(tool: &Path) -> Result<()> {
    let Some(root) = std::env::var_os("RNG_LEGACY_SLIME_ROOT") else {
        return registered_audit::generated(tool, true);
    };
    if invoke(tool, Path::new(&root), None)? != json!({"verified":true}) {
        return Err("Invalid registered Slime verification response.".into());
    }
    Ok(())
}

fn invoke(tool: &Path, root: &Path, scan: Option<(&Path, &str, u32)>) -> Result<Value> {
    checkpoint()?;
    let root = root.canonicalize()?;
    let worker = tool_dir().join("batch/target/release/registered-generated");
    if !worker.is_file() {
        return Err(
            "Build the registered-generated release worker for isolated Slime scans.".into(),
        );
    }
    let mut command = Command::new("/usr/bin/bwrap");
    command.args([
        "--die-with-parent",
        "--unshare-net",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
    ]);
    for path in [
        "usr/lib/jvm/java-8-openjdk",
        "etc/java-8-openjdk/security/java.security",
        "usr/bin/python3.14",
        "etc/ca-certificates/extracted/java-cacerts.jks",
    ] {
        command
            .arg("--ro-bind")
            .arg(root.join(path))
            .arg(Path::new("/").join(path));
    }
    command.args(["--tmpfs", "/tmp"]);
    let mut input;
    if let Some((source, plan, _)) = scan {
        input = tempfile::NamedTempFile::new()?;
        input.write_all(plan.as_bytes())?;
        command
            .arg("--ro-bind")
            .arg(input.path())
            .args(["/tmp/plan", "--ro-bind"])
            .arg(source)
            .arg("/tmp/input");
    }
    command
        .args([
            "--setenv", "PATH", "", "--setenv", "TMPDIR", "/tmp", "--chdir", "/tmp", "--",
        ])
        .arg(worker);
    if let Some((_, _, limit)) = scan {
        command
            .arg(tool)
            .args(["/tmp", "clearance"])
            .arg(limit.to_string())
            .args(["/tmp/plan", "/tmp/input"]);
    } else {
        command.arg("--verify-slime").arg(tool);
    }
    let errors = tempfile::tempfile()?;
    let mut output = tempfile::tempfile()?;
    let child = command
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(errors.try_clone()?)
        .spawn()?;
    let (_, status) = finish_calculator(child, Ok(()), Some(Duration::from_secs(120)))?;
    checkpoint()?;
    if !status.success() {
        return Err(format!("Registered Slime scan failed: {}", read_error(errors)?).into());
    }
    output.rewind()?;
    Ok(serde_json::from_reader(output)?)
}
