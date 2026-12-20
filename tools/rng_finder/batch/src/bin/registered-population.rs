//! Collect a finite population inventory without writing to the registered checkout.
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        path::Path,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };
    static CANCEL: AtomicBool = AtomicBool::new(false);
    extern "C" fn cancel(_: libc::c_int) {
        CANCEL.store(true, Ordering::Relaxed);
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [tool, storage, mode, plan, rest @ ..] = args.as_slice() else {
        return Err("Usage: registered-population TOOL EVIDENCE_DIR Iron|Gold PLAN [SCHEMATIC NEW_OUTPUT_DIRECTORY]".into());
    };
    for signal in [libc::SIGINT, libc::SIGTERM] {
        unsafe {
            libc::signal(signal, cancel as *const () as libc::sighandler_t);
        }
    }
    let tool = Path::new(tool);
    let mut session = rng_batch::finite_inventory::Session::registered(tool, Path::new(storage))?;
    if !tool.join("runtime-bindings.json").is_file() {
        return Err("Expected a registered tool directory.".into());
    }
    let plan = std::fs::read_to_string(plan)?;
    let mode = mode.to_str().ok_or("Invalid mode")?;
    let seed = rng_batch::populated_plan::plan_seed(&plan)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let cancelled = || CANCEL.load(Ordering::Relaxed);
    if let [source, output] = rest {
        use rng_batch::finite_inventory::{publish_registered, Build};
        let output = Path::new(output);
        if output.is_symlink() || output.try_exists()? {
            return Err("Population output already exists.".into());
        }
        if !Path::new(source).is_file() {
            return Err("Expected a schematic file.".into());
        }
        let original = std::fs::read(source)?;
        rng_finder::decode_schematic(&original)?;
        let values = serde_json::json!({"seed":seed.to_string()});
        let build = Build {
            mode,
            values: &values,
            artifact: &original,
            plan: &plan,
            protected_schematic: None,
        };
        let (artifact, annotated) =
            session.prepare(build, deadline, cancelled, |s| eprintln!("{s}"))?;
        publish_registered(tool, output, &original, &artifact, &annotated, cancelled)?;
        println!(
            "{}",
            serde_json::json!({"kind":"exported","directory":output.file_name().unwrap().to_string_lossy()})
        );
        return Ok(());
    }
    if !rest.is_empty() {
        return Err("Supply both a schematic and a new output directory.".into());
    }
    let columns = rng_world::ticking_footprint(mode, &plan)?;
    let result = session.inventory(seed, &columns, deadline, cancelled, |s| eprintln!("{s}"))?;
    println!("{result}");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("Registered population requires Linux.");
    std::process::ExitCode::FAILURE
}
