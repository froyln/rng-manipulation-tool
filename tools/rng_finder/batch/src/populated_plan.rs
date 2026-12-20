//! Render and revalidate populated inventory reports for prepared artifacts.

use crate::{dynamic_profile, populated, seed_cleanup, snapshot, Result};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::LazyLock};

pub const MARKER: &str = "Finite populated inventory JSON:\n";
const UNAVAILABLE: &str = "populated-reference-unavailable";
const STALE: &str = "Stale populated artifact/context/profile; prepare again";
const DYNAMIC: &str = "P01-dynamic-final-v1";
const HEADER: &str = "Finite populated reference inventory complete. Incoming influence and history unknown. cleanupReady=false. RNG sync unsupported.\n";
static CORNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)")
        .expect("schematic origin regex")
});

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn fingerprint_for(tool: &Path, mut profile: Value) -> Result<String> {
    profile["seed_blueprint_sources"] = json!({
        "seed_cleanup.py": digest(&fs::read(tool.join("seed_cleanup.py"))?),
        "combined_litematic.py": digest(&fs::read(tool.join("combined_litematic.py"))?)
    });
    Ok(digest(populated::canonical_json(&profile, true).as_bytes()))
}

/// Bind the plan to the named populated profile and the existing blueprint source identities.
pub fn fingerprint(tool: &Path) -> Result<String> {
    let profile = match dynamic_profile::identity(tool) {
        Ok(Some(profile)) => Ok(profile),
        Ok(None) => populated::identity(tool),
        Err(error) => Err(error),
    };
    match profile {
        Ok(profile) => fingerprint_for(tool, profile),
        Err(_) => Ok(UNAVAILABLE.into()),
    }
}

fn plan_corner(plan: &str) -> Result<[i32; 3]> {
    let coords = CORNER
        .captures(plan)
        .ok_or("Protected populated projection requires exact combined schematic corner")?;
    Ok([coords[1].parse()?, coords[2].parse()?, coords[3].parse()?])
}

fn protected_geometry(plan: &str, schematic: &[u8]) -> Result<([i32; 3], [i32; 3])> {
    let root = rng_finder::decode_schematic(schematic)?;
    let corner = plan_corner(plan)?;
    let dimension = |key| match root.get(key) {
        Some(valence_nbt::Value::Short(size)) if *size > 0 => Ok(i32::from(*size)),
        _ => Err("Invalid protected build dimensions"),
    };
    Ok((
        corner,
        [
            dimension("Width")?,
            dimension("Height")?,
            dimension("Length")?,
        ],
    ))
}

fn render(
    registered: Option<&Path>,
    artifact: &[u8],
    plan: &str,
    mut inventory: Value,
    protected_schematic: Option<&[u8]>,
    profile_fingerprint: &str,
) -> Result<(Vec<u8>, String)> {
    if inventory["complete"] != true || !inventory["binding"].is_object() {
        return Err("Missing complete populated inventory binding".into());
    }
    let (corner, dimensions) = protected_geometry(plan, protected_schematic.unwrap_or(artifact))?;
    let positions = snapshot::project(&mut inventory, corner, dimensions)?;
    let artifact = match registered {
        Some(tool) => rng_litematic::mark_registered_seed_cleanup(tool, artifact, plan, &positions),
        None => rng_litematic::mark_seed_cleanup(artifact, plan, &positions),
    }
    .map_err(|error| format!("Seed replacement blueprint unavailable: {error}"))?;
    inventory["artifact_sha256"] = json!(digest(&artifact));
    inventory["binding_fingerprint"] = json!(profile_fingerprint);
    inventory["blueprint"] = json!("seed-predicted-replacements-v1");
    inventory["cleanup_ready"] = json!(false);
    inventory["rng_sync_proven"] = json!(false);
    let metadata = populated::canonical_json(&inventory, false);
    let instructions = seed_cleanup::instructions(&inventory)?;
    let checklist = snapshot::checklist(&inventory)?;
    let report = format!("{HEADER}{MARKER}{metadata}\n\n{instructions}{checklist}{plan}");
    Ok((artifact, report))
}

/// Render a synthetic snapshot for differential inspection. Its fingerprint
/// cannot match a registered SHA-256, even if supplied with real input data.
pub fn preview(
    schematic: &[u8],
    plan: &str,
    inventory: Value,
    fingerprint: &str,
) -> Result<(Vec<u8>, String)> {
    if !fingerprint.starts_with("fixture-") || plan.contains(MARKER) {
        return Err("Expected a fresh plan and fixture-only fingerprint".into());
    }
    render(None, schematic, plan, inventory, None, fingerprint)
}

/// Project a validated inventory against the legacy build geometry and attach preview regions.
pub fn annotate(
    tool: &Path,
    artifact: &[u8],
    plan: &str,
    inventory: Value,
    protected_schematic: Option<&[u8]>,
) -> Result<(Vec<u8>, String)> {
    let fingerprint = fingerprint(tool)?;
    if fingerprint == UNAVAILABLE {
        return Err("Populated reference fingerprint unavailable".into());
    }
    let registered = crate::binding_present(tool, "runtime-bindings.json").then_some(tool);
    render(
        registered,
        artifact,
        plan,
        inventory,
        protected_schematic,
        &fingerprint,
    )
}

pub fn plan_seed(build: &str) -> Result<i64> {
    let mut seeds = build
        .lines()
        .filter_map(|line| line.strip_prefix("World seed: "));
    let seed = seeds
        .next()
        .ok_or(STALE)?
        .split(';')
        .next()
        .unwrap()
        .parse::<i64>()?;
    if seeds.next().is_some() {
        return Err(STALE.into());
    }
    Ok(seed)
}

/// Exercise the live renderer and report checks without approving a recorded producer.
#[cfg(target_os = "linux")]
pub fn replay_plan(
    directory: &Path,
    mode: &str,
    schematic: &[u8],
    build: &str,
) -> Result<(Vec<u8>, String)> {
    const FIXTURE: &str = "fixture-dynamic-replay";
    let targets = rng_world::ticking_footprint(mode, build)?;
    let (inventory, profile) =
        crate::dynamic::replay_ordered(directory, Some((plan_seed(build)?, targets)))?;
    let (bytes, plan) = preview(schematic, build, inventory, FIXTURE)?;
    validate_report(
        &plan,
        &digest(&bytes),
        || Ok(FIXTURE.into()),
        |report, _| {
            let columns: Vec<[i64; 3]> = serde_json::from_value(report["footprint"].clone())?;
            crate::dynamic::check_coverage(&report["binding"], &columns, &profile)
        },
    )?;
    Ok((bytes, plan))
}

fn validate_report(
    plan: &str,
    artifact_sha256: &str,
    fingerprint: impl FnOnce() -> Result<String>,
    verify: impl FnOnce(&Value, i64) -> Result<()>,
) -> Result<()> {
    let normalized;
    let plan = if plan.contains('\r') {
        normalized = plan.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        plan
    };
    let Some((prefix, metadata)) = plan.split_once(MARKER) else {
        return Ok(());
    };
    if metadata.contains(MARKER) {
        return Err("Duplicate finite population report".into());
    }
    let (metadata, build) = metadata.split_once("\n\n").unwrap_or((metadata, ""));
    let data = crate::receipt::checked_inventory(metadata.as_bytes())?;
    let binding_fingerprint = fingerprint()?;
    if binding_fingerprint == UNAVAILABLE
        || data["binding_fingerprint"] != binding_fingerprint
        || data["artifact_sha256"] != artifact_sha256
    {
        return Err(STALE.into());
    }
    if data["complete"] != true
        || data["cleanup_ready"] != false
        || data["rng_sync_proven"] != false
        || data["blueprint"] != "seed-predicted-replacements-v1"
        || !data["binding"].is_object()
        || !data["footprint"].is_array()
    {
        return Err("Invalid finite population report".into());
    }
    if !prefix.ends_with(HEADER) {
        return Err(STALE.into());
    }
    let checklist = snapshot::checklist(&data)?;
    let build = build
        .strip_prefix(&seed_cleanup::instructions(&data)?)
        .and_then(|rest| rest.strip_prefix(&checklist))
        .ok_or(STALE)?;
    if data["protected_geometry"]["corner"] != json!(plan_corner(build)?) {
        return Err(STALE.into());
    }
    let seed = plan_seed(build)?;
    crate::runtime_receipt::check_seed(&data["binding"]["producer"], seed)?;
    // Receipt coverage alone cannot establish which columns the build ticks.
    let mode = if build.lines().any(|line| line.starts_with("Tick #")) {
        "Gold"
    } else {
        "Iron"
    };
    let expected = rng_world::ticking_footprint(mode, build)?;
    if expected.is_empty() || data["footprint"] != serde_json::to_value(expected)? {
        return Err(STALE.into());
    }
    verify(&data, seed)
}

fn verify_binding(tool: &Path, report: &Value, seed: i64) -> Result<()> {
    let binding = &report["binding"];
    let footprint = &report["footprint"];
    if binding["reference"] == DYNAMIC {
        #[cfg(target_os = "linux")]
        {
            let columns: Vec<[i64; 3]> = serde_json::from_value(footprint.clone())?;
            return crate::dynamic::validate(tool, binding, &columns);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = footprint;
            return Err("Dynamic populated artifact validation requires Linux".into());
        }
    }
    if dynamic_profile::identity(tool)?.is_some() {
        return Err(STALE.into());
    }
    let (registered, capture) = crate::runtime_receipt::registered(tool)?;
    if &registered != binding {
        return Err(STALE.into());
    }
    let columns: Vec<snapshot::Column> = serde_json::from_value(footprint.clone())?;
    let mut replay = crate::finite_inventory::static_inventory(
        seed,
        &columns,
        registered,
        &capture.snapshot,
        &|| Ok(()),
    )?;
    let geometry = &report["protected_geometry"];
    snapshot::project(
        &mut replay,
        serde_json::from_value(geometry["corner"].clone())?,
        serde_json::from_value(geometry["dimensions"].clone())?,
    )?;
    // These fields were checked against the caller's pins and the blueprint schema above.
    for key in ["artifact_sha256", "binding_fingerprint", "blueprint"] {
        replay[key] = report[key].clone();
    }
    if &replay != report {
        return Err("Populated inventory differs from the sealed reference".into());
    }
    Ok(())
}

/// Revalidate an artifact carrying a populated report before export.
pub fn validate_plan(tool: &Path, plan: &str, artifact: &[u8]) -> Result<()> {
    validate_pinned_plan(tool, plan, &digest(artifact))
}

/// The caller must verify the streamed artifact against the same pinned digest.
pub fn validate_pinned_plan(tool: &Path, plan: &str, artifact_sha256: &str) -> Result<()> {
    validate_report(
        plan,
        artifact_sha256,
        || fingerprint(tool),
        |report, seed| verify_binding(tool, report, seed),
    )
}

/// Verify the one exact combined artifact and its associated plan in an export directory.
pub fn validate_artifact(tool: &Path, directory: &Path) -> Result<()> {
    check_directory(tool, directory, false)
}

/// A populated-only audit must reject ordinary plans even when the marker was removed.
pub fn validate_required_artifact(tool: &Path, directory: &Path) -> Result<()> {
    check_directory(tool, directory, true)
}

fn check_directory(tool: &Path, directory: &Path, required: bool) -> Result<()> {
    let [schematic, litematic] =
        ["rng-combined.schematic", "rng-combined.litematic"].map(|name| directory.join(name));
    let artifact = match (schematic.is_file(), litematic.is_file()) {
        (true, false) => schematic,
        (false, true) => litematic,
        _ => return Err("Missing exact populated artifact".into()),
    };
    let plan = fs::read_to_string(directory.join("rng-finder-plan.txt"))
        .map_err(|error| format!("rng-finder-plan.txt: {error}"))?;
    if required
        && !plan
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .contains(MARKER)
    {
        return Err("Populated cleanup marker missing".into());
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(artifact)?, &mut hash)?;
    validate_pinned_plan(tool, &plan, &format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::tempdir;
    use valence_nbt::compound;

    const BUILD: &[u8] = include_bytes!("../../reference/command-autosave-detector-1.12.schematic");
    const PLAN: &str = "Farm fixture\nWorld seed: -42; difficulty: hard\nportal blocks: y=31..46\nTick #1; list index 0; chunk (-1, 0) PORTAL\nCombined schematic minimum corner: -3, 1, 4\n";
    const FINGERPRINT: &str = "synthetic-fingerprint";

    fn inventory() -> Value {
        json!({
            "binding": {"reference": DYNAMIC, "producer": {"seed": -42}},
            "complete": true,
            "footprint": [[-1, 16, 0]],
            "records": [
                {"position": [-3, 1, 4], "state": "minecraft:grass"},
                {"position": [-4, 1, 4], "state": "minecraft:ice"}
            ],
            "connected_fluid_replacements": [
                {"position": [-5, 1, 4], "state": "minecraft:water"}
            ],
            "fluid_groups": [],
            "cleanup_ready": false,
            "rng_sync_proven": false
        })
    }

    #[test]
    fn fingerprint_matches_python_profile_and_source_hashes() {
        let root = tempdir().unwrap();
        assert_eq!(fingerprint(root.path()).unwrap(), UNAVAILABLE);
        fs::write(root.path().join("seed_cleanup.py"), b"fixture seed source").unwrap();
        let source = root.path().join("combined_litematic.py");
        fs::write(&source, b"fixture litematic source").unwrap();
        let profile =
            json!({"reference":"fixture雪", "producer":{"seed":-1}, "cleanup_ready":false});
        let original = fingerprint_for(root.path(), profile.clone()).unwrap();
        assert_eq!(
            original,
            "055afaa0edd3a7b72b7a968c75b62920768d5c3186b2c435abe1ea09ed9559b1"
        );
        fs::write(source, b"changed source").unwrap();
        assert_ne!(fingerprint_for(root.path(), profile).unwrap(), original);
    }

    #[test]
    fn renders_overlay_and_keeps_protected_preimages_in_report() {
        let preconverted = rng_litematic::convert(BUILD, PLAN, &[], |ids| {
            Ok(ids
                .into_iter()
                .map(|id| {
                    let name = if id == 0 {
                        "minecraft:air"
                    } else {
                        "minecraft:stone"
                    };
                    (id, compound! {"Name" => name})
                })
                .collect())
        })
        .unwrap();
        let (artifact, plan) = render(
            None,
            &preconverted.bytes,
            PLAN,
            inventory(),
            Some(BUILD),
            FINGERPRINT,
        )
        .unwrap();
        assert_ne!(artifact, preconverted.bytes);
        assert!(plan.starts_with(HEADER));
        assert!(plan.ends_with(PLAN));
        let metadata = plan
            .split_once(MARKER)
            .unwrap()
            .1
            .split_once("\n\n")
            .unwrap()
            .0;
        let data: Value = serde_json::from_str(metadata).unwrap();
        assert_eq!(metadata, populated::canonical_json(&data, false));
        assert_eq!(data["artifact_sha256"], digest(&artifact));
        assert_eq!(data["binding_fingerprint"], FINGERPRINT);
        assert_eq!(data["blueprint"], "seed-predicted-replacements-v1");
        assert_eq!(data["protected_geometry"]["corner"], json!([-3, 1, 4]));
        assert_eq!(
            data["protected_build_exclusions"][0]["position"],
            json!([-3, 1, 4])
        );
        assert_eq!(
            data["direct_random_tick_removals"][0]["position"],
            json!([-4, 1, 4])
        );
        assert_eq!(
            data["connected_fluid_replacements"][0]["position"],
            json!([-5, 1, 4])
        );
        assert_eq!(data["cleanup_ready"], false);
        assert_eq!(data["rng_sync_proven"], false);
        assert!(data.get("records").is_none());
        assert!(plan.contains("Protected coordinate [-3, 1, 4]: minecraft:grass"));
        let water = plan.find("-5, 1, 4 | \"minecraft:water\"").unwrap();
        let ice = plan.find("-4, 1, 4 | \"minecraft:ice\"").unwrap();
        assert!(water < ice);

        let check = |report: &Value, seed: i64| {
            assert_eq!(seed, -42);
            assert_eq!(report["binding"]["reference"], DYNAMIC);
            assert_eq!(report["footprint"], json!([[-1, 16, 0]]));
            Ok(())
        };
        validate_report(&plan, &digest(&artifact), || Ok(FINGERPRINT.into()), check).unwrap();
        validate_report(
            &plan.replace('\n', "\r\n"),
            &digest(&artifact),
            || Ok(FINGERPRINT.into()),
            check,
        )
        .unwrap();
        let point = std::collections::BTreeSet::from([[-4, 1, 4]]);
        assert!(rng_litematic::mark_seed_cleanup(&artifact, PLAN, &point)
            .unwrap_err()
            .to_string()
            .contains("already attached"));
    }

    #[test]
    fn gold_report_requires_tick_order_even_with_identical_column_coverage() {
        let mut data = inventory();
        data["records"] = json!([]);
        data["connected_fluid_replacements"] = json!([]);
        data["footprint"] = json!([[2, 256, 0], [1, 256, 0], [-1, 16, 0]]);
        let build = PLAN.replace(
            "Tick #1;",
            concat!(
                "Tick #1; list index 2; chunk (2, 0)\n",
                "Tick #2; list index 1; chunk (1, 0)\n",
                "Tick #3;"
            ),
        );
        let (_, plan) = render(None, BUILD, &build, data, None, FINGERPRINT).unwrap();
        let validate = |text: &str| {
            validate_report(
                text,
                &digest(BUILD),
                || Ok(FINGERPRINT.into()),
                |_, _| Ok(()),
            )
        };
        validate(&plan).unwrap();
        let swapped = plan
            .replace("(2, 0)", "(TEMP, 0)")
            .replace("(1, 0)", "(2, 0)")
            .replace("(TEMP, 0)", "(1, 0)");
        assert_eq!(validate(&swapped).unwrap_err().to_string(), STALE);
    }

    #[test]
    fn iron_report_tracks_the_player_chunk_and_view_distance() {
        let mut data = inventory();
        data["records"] = json!([]);
        data["connected_fluid_replacements"] = json!([]);
        data["footprint"] = json!([[-2, 256, -1]]);
        let build = "World seed: -42\nPlayer position: -24.5, 64, -8.5\nServer view distance: 0\nCombined schematic minimum corner: -3, 1, 4\n";
        let (_, plan) = render(None, BUILD, build, data, None, FINGERPRINT).unwrap();
        let validate = |text: &str| {
            validate_report(
                text,
                &digest(BUILD),
                || Ok(FINGERPRINT.into()),
                |_, _| Ok(()),
            )
        };
        validate(&plan).unwrap();
        assert!(validate(&plan.replace("-24.5", "-15.5")).is_err());
        assert!(validate(&plan.replace("distance: 0", "distance: 1")).is_err());
    }

    #[test]
    fn report_rejects_duplicate_and_changed_claims_before_binding_checks() {
        let mut inventory = inventory();
        inventory["records"] = json!([]);
        inventory["connected_fluid_replacements"] = json!([]);
        let (_, plan) = render(None, BUILD, PLAN, inventory, None, FINGERPRINT).unwrap();
        let digest = digest(BUILD);
        for changed in [
            format!("{plan}{MARKER}{{}}"),
            plan.replace("World seed: -42", "World seed: 42"),
            plan.replace("RNG sync unsupported.", "RNG sync verified."),
            plan.replace("INSPECTION ONLY", "APPROVED"),
            plan.replace("Never paste overlay air.", "Paste overlay air."),
            plan.replace("corner: -3, 1, 4", "corner: -3, 1, 5"),
            plan.replace("World seed: -42", "World seed: -42\nWorld seed: -42"),
            plan.replace("World seed: -42", "World seed: -42x"),
            plan.replace("chunk (-1, 0)", "chunk (0, 0)"),
            plan.replace("31..46", "32..47"),
            plan.replace(" PORTAL", ""),
            plan.replace("[-1,16,0]", "[-1,256,0]"),
            plan.replace(r#""cleanup_ready":false"#, r#""cleanup_ready":true"#),
            plan.replace(r#""rng_sync_proven":false"#, r#""rng_sync_proven":true"#),
            plan.replace(r#""complete":true"#, r#""complete":false,"complete":true"#),
            plan.replace("seed-predicted-replacements-v1", "other"),
        ] {
            assert_ne!(plan, changed);
            assert!(validate_report(
                &changed,
                &digest,
                || Ok(FINGERPRINT.into()),
                |_, _| panic!("malformed report reached the binding validator")
            )
            .is_err());
        }
    }

    #[test]
    fn unchanged_build_with_only_protected_positions_and_geometry_errors() {
        let mut data = inventory();
        data["records"].as_array_mut().unwrap().pop();
        data["connected_fluid_replacements"] = json!([]);
        let (artifact, plan) = render(None, BUILD, PLAN, data.clone(), None, FINGERPRINT).unwrap();
        assert_eq!(artifact, BUILD);
        assert!(plan.contains("original build format is retained"));
        assert!(plan.contains("No outside potential consumers"));
        assert!(
            render(None, BUILD, "Missing corner", data, None, FINGERPRINT)
                .unwrap_err()
                .to_string()
                .contains("exact combined schematic corner")
        );
        let tool = tempdir().unwrap();
        assert!(annotate(tool.path(), BUILD, PLAN, inventory(), None)
            .unwrap_err()
            .to_string()
            .contains("fingerprint unavailable"));
    }

    #[test]
    fn plan_revalidation_rejects_stale_artifacts_and_exact_file_ambiguity() {
        let tool = tempdir().unwrap();
        let output = tempdir().unwrap();
        let checks = Cell::new(0);
        let check = |_: &Value, _: i64| {
            checks.set(checks.get() + 1);
            Ok(())
        };
        let plan = format!(
            "{MARKER}{}",
            json!({
                "binding": {"reference": "P01-finite-populated-B"},
                "footprint": [[-1, 16, 0]],
                "binding_fingerprint": FINGERPRINT,
                "artifact_sha256": digest(BUILD)
            })
        );
        for (artifact, fingerprint) in [
            (BUILD, "changed"),
            (b"tampered".as_slice(), FINGERPRINT),
            (BUILD, UNAVAILABLE),
        ] {
            let err = validate_report(&plan, &digest(artifact), || Ok(fingerprint.into()), check)
                .unwrap_err();
            assert_eq!(err.to_string(), STALE);
        }
        assert_eq!(checks.get(), 0);
        assert!(verify_binding(
            tool.path(),
            &json!({"binding":{"reference":"P01-finite-populated-B"},"footprint":[]}),
            -42
        )
        .is_err());

        let schematic = output.path().join("rng-combined.schematic");
        let litematic = output.path().join("rng-combined.litematic");
        let plan_path = output.path().join("rng-finder-plan.txt");
        assert!(validate_artifact(tool.path(), output.path()).is_err());
        fs::write(&plan_path, PLAN).unwrap();
        fs::write(&schematic, BUILD).unwrap();
        validate_artifact(tool.path(), output.path()).unwrap();
        fs::write(&litematic, b"other artifact").unwrap();
        assert_eq!(
            validate_artifact(tool.path(), output.path())
                .unwrap_err()
                .to_string(),
            "Missing exact populated artifact"
        );
        fs::remove_file(schematic).unwrap();
        fs::write(&plan_path, plan.replace('\n', "\r\n")).unwrap();
        assert_eq!(
            validate_artifact(tool.path(), output.path())
                .unwrap_err()
                .to_string(),
            STALE
        );
    }
}
