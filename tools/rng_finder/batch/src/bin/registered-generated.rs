//! One verified base-generation query. All temporary data belongs to the caller.
use serde_json::json;
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
static CANCEL: AtomicBool = AtomicBool::new(false);

extern "C" fn cancel(_: libc::c_int) {
    CANCEL.store(true, Ordering::Relaxed);
}

fn checkpoint() -> Result<()> {
    if CANCEL.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    Ok(())
}

fn main() -> Result<()> {
    const USAGE: &str = "Usage: registered-generated TOOL SCRATCH inventory Iron|Gold PLAN SCHEMATIC or registered-generated TOOL SCRATCH clearance MAX PLAN SCHEMATIC";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [flag, tool] = args.as_slice() {
        if flag == "--verify-slime" {
            rng_batch::registered_audit::generated(Path::new(tool), true)?;
            println!("{}", json!({"verified":true}));
            return Ok(());
        }
    }
    let [tool, scratch, action, value, plan, source] = args.as_slice() else {
        return Err(USAGE.into());
    };
    // The guard handles cancellation while its child is active.
    unsafe {
        for signal in [libc::SIGINT, libc::SIGTERM] {
            libc::signal(signal, cancel as *const () as libc::sighandler_t);
        }
    }
    let mut scanner =
        rng_terrain::Scanner::registered(Path::new(tool), Path::new(scratch), checkpoint)?;
    if !fs::metadata(plan)?.is_file() || fs::metadata(plan)?.len() > 64 * 1024 * 1024 {
        return Err("Expected a regular plan up to 64 MiB.".into());
    }
    let plan = fs::read_to_string(plan)?;
    let value = value.to_str().ok_or(USAGE)?;
    let result = match action.to_str() {
        Some("inventory") => {
            let schematic = rng_finder::decode_schematic(&fs::read(source)?)?;
            let dims = regex::Regex::new(r"Combined dimensions: (\d+) x (\d+) x (\d+)")?
                .captures(&plan)
                .ok_or("Missing schematic size")?;
            let mut volume = 1usize;
            for (i, name) in ["Width", "Height", "Length"].iter().enumerate() {
                let size = dims[i + 1].parse::<i16>()?;
                if size <= 0 || schematic.get(*name) != Some(&valence_nbt::Value::Short(size)) {
                    return Err("Plan and schematic dimensions differ.".into());
                }
                volume = volume
                    .checked_mul(size as usize)
                    .ok_or("Invalid schematic volume")?;
            }
            if !matches!(schematic.get("Blocks"), Some(valence_nbt::Value::ByteArray(b)) if b.len() == volume)
            {
                return Err("Invalid schematic blocks.".into());
            }
            let seed = regex::Regex::new(r"World seed: (-?\d+)")?
                .captures(&plan)
                .ok_or("No world seed")?[1]
                .parse()?;
            let (columns, report) =
                rng_batch::generated_inventory(&mut scanner, value, seed, &plan)?;
            json!({"columns":columns,"report":report})
        }
        Some("clearance") => {
            let (accepted, report) =
                scanner.scan(Path::new(source), &plan, value.parse()?, true)?;
            json!({"accepted":accepted,"report":report})
        }
        _ => return Err(USAGE.into()),
    };
    checkpoint()?;
    println!("{result}");
    Ok(())
}
