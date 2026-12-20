//! Read-only validation of a prepared populated cleanup artifact.
use rng_batch::populated_plan::validate_required_artifact;
use std::{env, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [tool, artifact] = args.as_slice() else {
        return Err("Usage: validate-populated TOOL_DIRECTORY ARTIFACT_DIRECTORY".into());
    };
    validate_required_artifact(Path::new(tool), Path::new(artifact))?;
    println!("Populated artifact validated.");
    Ok(())
}
