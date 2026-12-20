//! Offline diagnostic. Never issues receipts or writes a schematic.
use rng_batch::{
    seed_cleanup,
    snapshot::{self, Column, Snapshot},
};
use serde_json::{from_value, json, Value};
use std::{
    fs::File,
    io::{self, Read},
};

type ResultOf<T> = Result<T, Box<dyn std::error::Error>>;

fn read_build(req: &Value) -> ResultOf<(Vec<u8>, &str)> {
    let path = req["schematic"].as_str().ok_or("Missing schematic path")?;
    let plan = req["plan"].as_str().ok_or("Missing plan")?;
    let mut schematic = Vec::new();
    const LIMIT: u64 = 64 * 1024 * 1024;
    File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut schematic)?;
    if schematic.len() as u64 > LIMIT {
        return Err("Preview schematic exceeds size limit".into());
    }
    Ok((schematic, plan))
}

fn write_preview(artifact: Vec<u8>, plan: String) -> ResultOf<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut report = json!({"receipt_verified":false,"artifact":STANDARD.encode(artifact)});
    report["plan"] = Value::String(plan);
    serde_json::to_writer(io::stdout().lock(), &report)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = Vec::new();
    io::stdin().take(65537).read_to_end(&mut input)?;
    if input.len() > 65536 {
        return Err("Snapshot request too large".into());
    }
    let req: Value = serde_json::from_slice(&input)?;
    #[cfg(target_os = "linux")]
    if matches!(
        req["format"].as_str(),
        Some("replay-dynamic" | "replay-plan")
    ) {
        let directory = std::path::Path::new(
            req["path"]
                .as_str()
                .ok_or("Missing recorded attempt directory")?,
        );
        if req["format"] == "replay-plan" {
            let mode = req["mode"].as_str().ok_or("Missing build mode")?;
            let (schematic, plan) = read_build(&req)?;
            let (artifact, plan) =
                rng_batch::populated_plan::replay_plan(directory, mode, &schematic, plan)?;
            return write_preview(artifact, plan);
        }
        let inventory = rng_batch::dynamic::replay(directory)?;
        let mut report = json!({"receipt_verified":false});
        report["inventory"] = inventory;
        serde_json::to_writer(io::stdout().lock(), &report)?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if req["format"] == "dynamic-binding" {
        let targets: Vec<[i64; 3]> = from_value(req["targets"].clone())?;
        let installed;
        let profile = match (req.get("path"), req.get("profile")) {
            (None, Some(profile)) => profile,
            (Some(path), None) => {
                let tool = std::path::Path::new(path.as_str().ok_or("Invalid profile directory")?);
                installed =
                    rng_batch::dynamic_profile::identity(tool)?.ok_or("Missing dynamic profile")?;
                &installed
            }
            _ => return Err("Specify one profile or registered directory".into()),
        };
        rng_batch::dynamic::check_coverage(&req["binding"], &targets, profile)?;
        serde_json::to_writer(
            io::stdout().lock(),
            &json!({"receipt_verified":false,"coverage_valid":true}),
        )?;
        return Ok(());
    }
    if matches!(
        req["format"].as_str(),
        Some("compare" | "compact" | "compare-receipt")
    ) {
        let path = |key: &str| {
            req[key]
                .as_str()
                .map(std::path::Path::new)
                .ok_or("Missing comparison directory")
        };
        let candidate = path("candidate")?;
        let reference = path("reference")?;
        let mut report = match req["format"].as_str() {
            Some("compare-receipt") => rng_batch::compact::compare_receipt(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .unwrap(),
                reference,
                req["sha256"].as_str().ok_or("Missing receipt digest")?,
                candidate,
            )?,
            Some("compact") => rng_batch::compact::compare_validated(
                &rng_batch::compact::validate(reference)?,
                &rng_batch::compact::validate(candidate)?,
            )?,
            _ => rng_batch::reference::compare(reference, candidate)?,
        };
        report["receipt_verified"] = json!(false);
        serde_json::to_writer(io::stdout().lock(), &report)?;
        return Ok(());
    }
    let targets: Vec<Column> = from_value(req["targets"].clone())?;
    if targets.is_empty() {
        return Err("Missing target columns".into());
    }
    let path = std::path::Path::new(req["path"].as_str().ok_or("Missing snapshot path")?);
    if req["format"] == "dynamic" {
        let seed = req["seed"]
            .as_i64()
            .ok_or("Exact signed int64 population seed required")?;
        let profile = &req["profile"];
        if !profile.is_object() {
            return Err("Missing capture profile".into());
        }
        let columns: Vec<_> = targets
            .iter()
            .map(|&(x, y, z)| [i64::from(x), i64::from(y), i64::from(z)])
            .collect();
        let request = rng_batch::populated::request(seed, &columns, profile)?;
        let capture = rng_batch::dynamic_output::inspect(path, &request, profile, || Ok(()))?;
        let mut report = json!({"receipt_verified":false,"request_key":rng_batch::populated::request_key(&request),
            "changed_cells":capture.snapshot.changed_cells,"scope":capture.snapshot.scope});
        report["facts"] = capture.facts;
        serde_json::to_writer(io::stdout().lock(), &report)?;
        return Ok(());
    }
    let max_cells = from_value(req["max_cells"].clone())?;
    let require_closed =
        from_value::<Option<bool>>(req["require_closed"].clone())?.unwrap_or(false);
    let (mut data, changed_cells, scope) = if req["format"] == "registered-reference" {
        let seed = req["seed"]
            .as_i64()
            .ok_or("Exact signed int64 population seed required")?;
        rng_batch::finite_inventory::inspect_static(
            path,
            seed,
            &targets,
            max_cells,
            require_closed,
        )?
    } else {
        let snapshot = if matches!(req["format"].as_str(), Some("receipt" | "wrapped-receipt")) {
            let tool = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap();
            let expected = req["sha256"].as_str().ok_or("Missing receipt digest")?;
            if req["format"] == "wrapped-receipt" {
                rng_batch::runtime_receipt::inspect(tool, path, expected, &req["producer"])?
                    .snapshot
            } else {
                let encoded = rng_batch::receipt::load(tool, path, expected)?;
                rng_batch::receipt_result::decode(&encoded)?.snapshot
            }
        } else {
            let mut bytes = Vec::new();
            File::open(path)?
                .take(128 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            match req["format"].as_str() {
                Some("reference" | "preview") => Snapshot::reference(&bytes)?,
                Some("farm") => Snapshot::farm(&bytes, &targets)?,
                _ => return Err("Unsupported snapshot format".into()),
            }
        };
        (
            snapshot.inventory(&targets, max_cells, require_closed, || Ok(()))?,
            snapshot.changed_cells,
            snapshot.scope,
        )
    };
    if req["format"] == "preview" {
        let (schematic, plan) = read_build(&req)?;
        let fingerprint = req["fingerprint"]
            .as_str()
            .ok_or("Missing fixture fingerprint")?;
        data["binding"] = req["binding"].clone();
        let (artifact, plan) =
            rng_batch::populated_plan::preview(&schematic, plan, data, fingerprint)?;
        return write_preview(artifact, plan);
    }
    let points = snapshot::project(
        &mut data,
        from_value(req["corner"].clone())?,
        from_value(req["dimensions"].clone())?,
    )?;
    let mut report = json!({"receipt_verified":false,"changed_cells":changed_cells,"scope":scope,
        "points":points,"instructions":seed_cleanup::instructions(&data)?,"checklist":snapshot::checklist(&data)?});
    report["inventory"] = data;
    serde_json::to_writer(io::stdout().lock(), &report)?;
    Ok(())
}
