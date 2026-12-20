//! Shared desktop export entry point. The desktop supplies its own installation root.
use std::{
    io,
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

fn check_runtime(tool: &Path, deadline: Instant) -> io::Result<()> {
    if rng_batch::requires_runtime_validator(tool) {
        return Err(io::Error::other(
            "Registered runtime profiles require their dedicated validators.",
        ));
    }
    if Instant::now() >= deadline {
        return Err(io::Error::other(
            "Inclusive population caller deadline exceeded",
        ));
    }
    Ok(())
}

pub fn serve(tool: &Path) -> ExitCode {
    let deadline = Instant::now() + Duration::from_secs(190);
    rng_export_worker::serve_with_validator(|plan, artifact_sha256| {
        if !plan
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .contains(rng_batch::populated_plan::MARKER)
        {
            return Err(io::Error::other(
                "Populated cleanup marker missing. Find the candidate again.",
            ));
        }
        // Check on both sides of the receipt read, before and after copying.
        check_runtime(tool, deadline)?;
        rng_batch::populated_plan::validate_pinned_plan(tool, plan, artifact_sha256)
            .map_err(|error| io::Error::other(error.to_string()))?;
        check_runtime(tool, deadline)
    })
}
