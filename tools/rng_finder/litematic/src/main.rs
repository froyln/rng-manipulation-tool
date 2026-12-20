use rng_litematic::{
    cleanup_litematic, convert, legacy_palette, mark_clearance, mark_seed_cleanup, Point, Result,
};
use serde::Deserialize;
use serde_json::json;
use std::{fs, io, path::PathBuf, process::ExitCode};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schematic: Option<PathBuf>,
    output: PathBuf,
    plan: Option<String>,
    #[serde(default)]
    replacements: Vec<Point>,
    #[serde(default)]
    action: Action,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    #[default]
    Combined,
    Clearance,
    Cleanup,
    SeedCleanup,
}

impl Request {
    fn read_build(&self) -> Result<(Vec<u8>, &str)> {
        let path = self.schematic.as_ref().ok_or("Missing schematic path")?;
        let plan = self.plan.as_deref().ok_or("Missing plan")?;
        Ok((fs::read(path)?, plan))
    }
}

fn run() -> Result<()> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let request: Request = serde_json::from_str(&line)?;
    let (artifact, event) = match request.action {
        Action::Combined => {
            let (bytes, plan) = request.read_build()?;
            let build = convert(&bytes, plan, &request.replacements, legacy_palette)?;
            (
                build.bytes,
                json!({"origin": build.origin, "count": build.count, "volume": build.volume}),
            )
        }
        Action::Clearance => {
            let (bytes, plan) = request.read_build()?;
            let (artifact, plan) = mark_clearance(&bytes, plan)?;
            (artifact, json!({"plan": plan}))
        }
        Action::Cleanup => {
            let (build, largest) = cleanup_litematic(&request.replacements.into_iter().collect())?;
            (
                build.bytes,
                json!({"origin": build.origin, "count": build.count, "volume": build.volume, "largest": largest}),
            )
        }
        Action::SeedCleanup => {
            let (bytes, plan) = request.read_build()?;
            let artifact = mark_seed_cleanup(
                &bytes,
                plan,
                &request.replacements.iter().copied().collect(),
            )?;
            (artifact, json!({"plan": plan}))
        }
    };
    let mut files = rng_finder::OutputFiles::default();
    files.create(&request.output, artifact)?;
    files.commit();
    println!("{event}");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
