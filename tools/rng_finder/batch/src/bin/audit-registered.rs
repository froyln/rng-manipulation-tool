//! Read-only comparison against an independently supplied registration pin.
use std::{path::Path, process::ExitCode};
fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (tool, digest, option) = match args.as_slice() {
        [tool, digest] => (tool, digest, None),
        [tool, digest, flag, source] if flag == "--arithmetic-snapshot" || flag == "--arithmetic-request" => (tool, digest, Some((flag,source))),
        _ => return Err("Usage: audit-registered TOOL_DIRECTORY TRUSTED_PROFILE_SHA256 [--arithmetic-snapshot DIRECTORY | --arithmetic-request FILE]".into()),
    };
    let tool = Path::new(tool);
    let digest = digest.to_str().ok_or("Invalid digest")?;
    let mut report = rng_batch::preflight::audit_registered(tool, digest)?;
    if let Some((flag, source)) = option {
        if flag == "--arithmetic-request" {
            let check = rng_batch::registered_audit::audit_arithmetic_request(
                tool,
                digest,
                Path::new(source),
            );
            report["Arithmetic calculation"] = serde_json::json!(match check {
                Ok(output) if output.unavailable.is_some() =>
                    "unavailable: registered calculation stopped before completing all events"
                        .to_owned(),
                Ok(output) => format!(
                    "verified registered calculation in memory ({} report bytes, {} plan bytes)",
                    output.report.len(),
                    output.plan.len()
                ),
                Err(error) => format!("unavailable: {error}"),
            });
        } else {
            let check = rng_batch::registered_audit::audit_arithmetic_snapshot(
                tool,
                digest,
                Path::new(source),
            );
            report["Arithmetic snapshot"] = serde_json::json!(match check {
                Ok(()) =>
                    "verified request, profile, registered files and arithmetic output hashes"
                        .to_owned(),
                Err(error) => format!("unavailable: {error}"),
            });
        }
    }
    let verified = report.as_object().is_some_and(|fields| {
        !fields.is_empty()
            && fields
                .values()
                .all(|value| value.as_str().is_some_and(|s| s.starts_with("verified")))
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(ExitCode::from(u8::from(!verified)))
}
