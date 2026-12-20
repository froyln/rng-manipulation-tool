//! Isolated differential test driver. No profile override in production workers.
use base64::{engine::general_purpose::STANDARD, Engine};
use rng_batch::finite_inventory::{Build, StaticProfile, StaticResult};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tool = PathBuf::from(std::env::var_os("RNG_TEST_STATIC_TOOL").ok_or("Missing fixture")?);
    let request: Value = serde_json::from_reader(std::io::stdin().lock())?;
    let artifact = STANDARD.decode(request["artifact"].as_str().ok_or("Missing artifact")?)?;
    let build = Build {
        mode: request["mode"].as_str().ok_or("Missing mode")?,
        values: &request["values"],
        plan: request["plan"].as_str().ok_or("Missing plan")?,
        artifact: &artifact,
        protected_schematic: None,
    };
    match StaticProfile::load(&tool)?.prepare(
        &tool,
        build,
        Instant::now() + Duration::from_secs(190),
        || false,
    )? {
        StaticResult::Unavailable(reason) => Err(reason.into()),
        StaticResult::Prepared(bytes, plan) => {
            println!(
                "{}",
                json!({"native":bytes != artifact,"plan":plan,"artifact":STANDARD.encode(bytes)})
            );
            Ok(())
        }
    }
}
