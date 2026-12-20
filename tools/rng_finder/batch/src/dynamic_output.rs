//! Inspect bounded output from a completed native population run.

use crate::{
    side_effects::{canonical_entities, side_effects},
    snapshot::{Column, Snapshot},
    Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs::File, io::Read, path::Path};

const SNAPSHOT_CAP: u64 = 128 * 1024 * 1024;
const SIDE_EFFECT_CAP: u64 = 16 * 1024 * 1024;
const COVERAGE_CAP: u64 = 128;
const FRONTIER_CAP: u64 = 16_384;
const CHUNK_CAP: usize = 512;
const CHUNK_BORDER: std::ops::Range<i32> = -1_875_000..1_875_000;

type Coord = (i32, i32);

#[derive(Debug)]
pub struct Capture {
    pub snapshot: Snapshot,
    pub facts: Value,
}

pub(crate) fn read_output(output: &Path, name: &str, cap: u64) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(output.join(name))?;
    if !file.metadata()?.is_file() {
        return Err(format!("Invalid population file {name}").into());
    }
    file.take(cap + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > cap {
        return Err(format!("Population output {name} exceeds {cap} bytes").into());
    }
    Ok(raw)
}

fn integers<'a, T: std::str::FromStr, const N: usize>(
    mut fields: impl Iterator<Item = &'a str>,
    error: &'static str,
) -> Result<[T; N]> {
    let values = fields
        .by_ref()
        .take(N)
        .map(|field| field.trim().parse::<T>().map_err(|_| error.into()))
        .collect::<Result<Vec<T>>>()?;
    if fields.next().is_some() {
        return Err(error.into());
    }
    values.try_into().map_err(|_| error.into())
}

fn covers_rectangle(captured: &BTreeSet<Coord>, [x0, z0, x1, z1]: [i32; 4]) -> bool {
    let width = i128::from(x1) - i128::from(x0) + 1;
    let length = i128::from(z1) - i128::from(z0) + 1;
    width > 0
        && length > 0
        && width * length == captured.len() as i128
        && captured
            .iter()
            .all(|(x, z)| (x0..=x1).contains(x) && (z0..=z1).contains(z))
}

fn loaded_chunks(effects: &Value, external: &BTreeSet<Coord>) -> Result<BTreeSet<Coord>> {
    let rows = effects["chunks"]
        .as_array()
        .ok_or("Invalid native loaded chunks")?;
    let mut loaded = BTreeSet::new();
    for row in rows {
        let coordinate = row[0].as_str().ok_or("Invalid native loaded coordinate")?;
        let [x, z]: [i32; 2] = integers(coordinate.split(','), "Invalid native loaded coordinate")?;
        if !loaded.insert((x, z)) {
            return Err("Native loaded coverage mismatch".into());
        }
    }
    if !external.is_subset(&loaded) {
        return Err("Native loaded coverage mismatch".into());
    }
    Ok(loaded)
}

fn coverage(output: &Path, loaded: usize, expected: usize, external: usize) -> Result<Value> {
    let error = "Native farm generated, populated or loaded coverage mismatch";
    let raw = read_output(output, "coverage.txt", COVERAGE_CAP)?;
    let raw = std::str::from_utf8(&raw)?;
    let [initial, generated, populated, count]: [usize; 4] = integers(raw.lines(), error)?;
    if initial > generated
        || generated > CHUNK_CAP
        || loaded != count
        || count > generated
        || expected > populated
        || populated > generated
        || external > generated
    {
        return Err(error.into());
    }
    Ok(
        json!({"initial_generated":initial,"generated":generated,"populated":populated,"loaded":count}),
    )
}

fn frontier(
    output: &Path,
    loaded: &BTreeSet<Coord>,
    external: &BTreeSet<Coord>,
) -> Result<Vec<[i32; 3]>> {
    let raw = read_output(output, "fluid-frontier.txt", FRONTIER_CAP)?;
    if !raw.is_ascii() {
        return Err("Invalid fluid-frontier receipt".into());
    }
    let rows = std::str::from_utf8(&raw)?
        .lines()
        .map(|line| integers(line.split(','), "Invalid fluid-frontier receipt"))
        .collect::<Result<Vec<_>>>()?;
    if rows.iter().any(|&[_, x, z]| !loaded.contains(&(x, z))) {
        return Err("Fluid-frontier receipt membership or order mismatch".into());
    }
    check_frontier(&rows, external, loaded.len())?;
    Ok(rows)
}

/// Exported reports retain a loaded count. Only raw captures can prove membership.
pub(crate) fn check_frontier(
    rows: &[[i32; 3]],
    external: &BTreeSet<Coord>,
    count: usize,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut previous = None;
    for &row @ [step, x, z] in rows {
        if !(0..16).contains(&step)
            || !CHUNK_BORDER.contains(&x)
            || !CHUNK_BORDER.contains(&z)
            || previous.is_some_and(|last| row <= last)
            || !seen.insert((x, z))
            || external.contains(&(x, z))
        {
            return Err("Fluid-frontier receipt membership or order mismatch".into());
        }
        previous = Some(row);
    }
    if count > CHUNK_CAP || external.len() + rows.len() > count {
        return Err("Fluid-frontier receipt exceeds loaded cap".into());
    }
    Ok(())
}

/// Verify the output scope and coverage against the request and active profile.
pub fn inspect(
    output: &Path,
    request: &Value,
    profile: &Value,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Capture> {
    // A failed attempt may leave valid-looking arrays alongside its failure marker.
    match output.join("coverage-failure.txt").symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
        Ok(_) => return Err("Native generation reported incomplete coverage".into()),
    }
    let farm = profile["farm"].as_object().filter(|farm| !farm.is_empty());
    let (snapshot, expected) = {
        let raw = read_output(output, "snapshot.bin", SNAPSHOT_CAP)?;
        if farm.is_some() {
            let targets: Vec<Column> = serde_json::from_value(request["columns"].clone())?;
            let snapshot = Snapshot::farm(&raw, &targets)?;
            let expected: BTreeSet<_> = targets.into_iter().map(|(x, _, z)| (x, z)).collect();
            (snapshot, expected)
        } else {
            (Snapshot::reference(&raw)?, BTreeSet::new())
        }
    };
    check()?;
    let captured: BTreeSet<_> = snapshot
        .columns
        .keys()
        .filter_map(|&(phase, x, z)| (phase == 2).then_some((x, z)))
        .collect();
    let mut context = false;
    let complete = if let Some(farm) = farm {
        let scope = farm
            .get("snapshot_scope")
            .map_or(Some("targets-v1"), Value::as_str);
        if snapshot.scope != scope {
            return Err("Native context snapshot protocol mismatch".into());
        }
        context = scope == Some("all-loaded-v2");
        if context {
            expected.is_subset(&captured)
        } else {
            expected == captured
        }
    } else {
        let rectangle = serde_json::from_value(request["snapshot_rectangle"].clone())?;
        covers_rectangle(&captured, rectangle)
    };
    if !complete {
        return Err("Native final snapshot does not cover the full requested rectangle".into());
    }

    let (effects, uuid_exclusions) = canonical_entities(&side_effects(&read_output(
        output,
        "side-effects.bin",
        SIDE_EFFECT_CAP,
    )?)?)?;
    check()?;
    let external: Vec<Coord> = serde_json::from_value(request["external_requests"].clone())?;
    let external_set = external.iter().copied().collect();
    let loaded = loaded_chunks(&effects, &external_set)?;
    if context && captured != loaded {
        return Err("Native context arrays do not match the entire provider registry".into());
    }
    let mut report = json!({});
    let mut frontier_requests = Vec::new();
    if let Some(farm) = farm {
        report = coverage(output, loaded.len(), expected.len(), external.len())?;
        if farm.get("fluid_closure").and_then(Value::as_str) == Some("native-frontier-v1") {
            frontier_requests = frontier(output, &loaded, &external_set)?;
        }
    }
    let mut facts = json!({"complete":true,"loaded":loaded,"coverage":report,
        "frontier_requests":frontier_requests});
    facts["effects"] = effects;
    facts["uuid_exclusions"] = Value::Array(uuid_exclusions);
    Ok(Capture { snapshot, facts })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const TARGET: Coord = (-1, 0);
    const FRONTIER: Coord = (0, 0);

    fn int(raw: &mut Vec<u8>, value: i32) {
        raw.extend(value.to_be_bytes());
    }

    fn text(raw: &mut Vec<u8>, value: &str) {
        raw.extend((value.len() as u16).to_be_bytes());
        raw.extend(value.as_bytes());
    }

    fn snapshot_fixture(path: &Path, version: u8, columns: &[(u8, Coord, bool)]) {
        let mut raw = vec![0x50, 0x30, 0x53, version];
        int(&mut raw, 1);
        text(&mut raw, "minecraft:air");
        int(&mut raw, 0);
        raw.push(0);
        if version == 2 {
            int(&mut raw, columns.len() as i32);
        }
        for &(phase, (x, z), populated) in columns {
            raw.push(phase);
            int(&mut raw, x);
            int(&mut raw, z);
            raw.extend([u8::from(populated), 0]);
            // Zeroed states, biomes, heights and section light flags.
            raw.resize(raw.len() + 65_536 * 2 + 256 + 256 * 4 + 16, 0);
        }
        raw.push(127);
        fs::write(path.join("snapshot.bin"), raw).unwrap();
    }

    fn effects_fixture(path: &Path, loaded: &[Coord]) {
        let mut raw = 0x50304e01_u32.to_be_bytes().to_vec();
        raw.extend([0; 22]); // Time, weather, and difficulty.
        raw.push(10);
        int(&mut raw, 0); // Empty gamerules.
        int(&mut raw, 1);
        text(&mut raw, "villager");
        raw.push(10);
        int(&mut raw, 1);
        text(&mut raw, "UUIDMost");
        raw.push(4);
        int(&mut raw, 8);
        raw.extend(42_i64.to_be_bytes());
        int(&mut raw, loaded.len() as i32);
        for (x, z) in loaded {
            text(&mut raw, &format!("{x},{z}"));
            int(&mut raw, 0);
        }
        int(&mut raw, 0);
        int(&mut raw, 0);
        fs::write(path.join("side-effects.bin"), raw).unwrap();
    }

    fn request() -> Value {
        json!({"columns":[[-1,10,0]],"external_requests":[TARGET],"snapshot_rectangle":[-1,0,-1,0]})
    }

    fn context_profile() -> Value {
        json!({"farm":{"snapshot_scope":"all-loaded-v2","fluid_closure":"native-frontier-v1"}})
    }

    #[test]
    fn checks_reference_rectangle_and_publishes_canonical_effects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        snapshot_fixture(path, 1, &[(1, TARGET, false), (2, TARGET, true)]);
        effects_fixture(path, &[FRONTIER, TARGET]);
        let mut checks = 0;
        let request = request();
        let result = inspect(path, &request, &json!({}), || {
            checks += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(checks, 2);
        assert_eq!(result.snapshot.changed_cells, Some(0));
        assert_eq!(result.facts["complete"], true);
        assert_eq!(result.facts["loaded"], json!([TARGET, FRONTIER]));
        assert_eq!(result.facts["coverage"], json!({}));
        assert_eq!(result.facts["frontier_requests"], json!([]));
        assert_eq!(
            result.facts["effects"]["entities"],
            json!([["villager", [10, {}]]])
        );
        assert_eq!(
            result.facts["uuid_exclusions"],
            json!([[0, "UUIDMost", [4, "000000000000002a"]]])
        );
        let mut request = request;
        request["snapshot_rectangle"] = json!([-1, 0, 0, 0]);
        let err = inspect(path, &request, &json!({}), || Ok(())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Native final snapshot does not cover the full requested rectangle"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replay_derives_the_domain_and_rejects_indirect_or_duplicate_inputs() -> Result<()> {
        use crate::{dynamic::replay, populated};
        let root = tempfile::tempdir()?;
        let native = root.path().join("native");
        fs::create_dir(&native)?;
        let profile = json!({"farm":{"target_cap":208}});
        let mut request = populated::request(-7, &[[-1, 10, 0]], &profile)?;
        let loaded: Vec<Coord> = serde_json::from_value(request["external_requests"].clone())?;
        let path = root.path().join("request.json");
        fs::write(&path, serde_json::to_vec(&request)?)?;
        snapshot_fixture(&native, 1, &[(2, TARGET, true)]);
        effects_fixture(&native, &loaded);
        fs::write(native.join("coverage.txt"), "1\n25\n1\n25\n")?;
        let inventory = replay(root.path())?;
        assert_eq!(inventory["materials"]["minecraft:air"], 2560);
        assert_eq!(
            inventory["binding"]["request_key"],
            populated::request_key(&request)
        );
        assert_eq!(inventory["cleanup_ready"], false);
        let failure = native.join("coverage-failure.txt");
        fs::write(&failure, "generated=400")?;
        assert!(replay(root.path())
            .unwrap_err()
            .to_string()
            .contains("incomplete coverage"));
        fs::remove_file(failure)?;
        request["external_requests"] = json!([]);
        fs::write(&path, serde_json::to_vec(&request)?)?;
        assert!(replay(root.path())
            .unwrap_err()
            .to_string()
            .contains("derived domain"));
        fs::write(&path, br#"{"seed":"1","seed":"2"}"#)?;
        assert!(replay(root.path()).is_err());
        fs::rename(&path, root.path().join("original"))?;
        std::os::unix::fs::symlink("original", path)?;
        assert!(replay(root.path()).is_err());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replay_plan_keeps_build_order_and_cannot_authorize_export() -> Result<()> {
        use crate::{populated, populated_plan};
        let dir = tempfile::tempdir()?;
        let native = dir.path().join("native");
        fs::create_dir(&native)?;
        let profile = json!({"reference":"P01-dynamic-final-v1", "farm":{"target_cap":208}});
        let request = populated::request(-7, &[[-1, 32, 0], [0, 256, 0]], &profile)?;
        let loaded: Vec<Coord> = serde_json::from_value(request["external_requests"].clone())?;
        fs::write(
            dir.path().join("request.json"),
            serde_json::to_vec(&request)?,
        )?;
        snapshot_fixture(&native, 1, &[(2, TARGET, true), (2, FRONTIER, true)]);
        effects_fixture(&native, &loaded);
        fs::write(native.join("coverage.txt"), "1\n30\n2\n30\n")?;
        let build = include_bytes!("../../reference/command-autosave-detector-1.12.schematic");
        let plan = concat!(
            "World seed: -7\nCombined schematic minimum corner: -4, 0, 8\n",
            "portal blocks: y=32..47\nTick #1; list index 9; chunk (0, 0)\n",
            "Tick #2; list index 2; chunk (-1, 0) PORTAL\n"
        );
        let replay = |plan: &str| populated_plan::replay_plan(dir.path(), "Gold", build, plan);
        let (bytes, report) = replay(plan)?;
        assert_eq!(bytes, build);
        assert!(report.contains(r#""footprint":[[0,256,0],[-1,32,0]]"#));
        assert!(report.contains("fixture-dynamic-replay"));
        assert!(populated_plan::validate_plan(dir.path(), &report, &bytes).is_err());
        for altered in [
            plan.replace("-7", "7"),
            plan.replace("32..47", "16..31"),
            plan.replace("(-1, 0)", "(2, 0)"),
        ] {
            assert!(replay(&altered)
                .unwrap_err()
                .to_string()
                .contains("differs from recorded request"));
        }
        Ok(())
    }

    #[test]
    fn accepts_v1_farm_without_context_or_frontier_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        snapshot_fixture(path, 1, &[(2, TARGET, true)]);
        effects_fixture(path, &[TARGET, FRONTIER]);
        fs::write(path.join("coverage.txt"), "1\n2\n1\n2\n").unwrap();
        let result = inspect(
            path,
            &request(),
            &json!({"farm":{"target_cap":208}}),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(result.snapshot.scope, Some("targets-v1"));
        assert_eq!(
            result.facts["coverage"],
            json!({"initial_generated":1,"generated":2,"populated":1,"loaded":2})
        );
        assert_eq!(result.facts["frontier_requests"], json!([]));

        let err = inspect(path, &request(), &context_profile(), || Ok(())).unwrap_err();
        assert_eq!(err.to_string(), "Native context snapshot protocol mismatch");
    }

    #[test]
    fn requires_complete_provider_context_and_correct_frontier_membership() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        snapshot_fixture(path, 2, &[(2, TARGET, true), (2, FRONTIER, false)]);
        let profile = context_profile();
        effects_fixture(path, &[TARGET, FRONTIER]);
        fs::write(path.join("coverage.txt"), "1\n2\n1\n2\n").unwrap();
        let frontier = path.join("fluid-frontier.txt");
        fs::write(&frontier, "1,0,0\n").unwrap();
        let result = inspect(path, &request(), &profile, || Ok(())).unwrap();
        assert_eq!(result.snapshot.scope, Some("all-loaded-v2"));
        assert_eq!(result.facts["frontier_requests"], json!([[1, 0, 0]]));

        for receipt in ["16,0,0\n", "1,-1,0\n", "1,0,0\n2,0,0\n", "1,1,0\n"] {
            fs::write(&frontier, receipt).unwrap();
            let err = inspect(path, &request(), &profile, || Ok(())).unwrap_err();
            assert_eq!(
                err.to_string(),
                "Fluid-frontier receipt membership or order mismatch"
            );
        }

        effects_fixture(path, &[TARGET]);
        let err = inspect(path, &request(), &profile, || Ok(())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Native context arrays do not match the entire provider registry"
        );

        for invalid in [&[FRONTIER][..], &[TARGET, TARGET][..]] {
            effects_fixture(path, invalid);
            let err = inspect(path, &request(), &profile, || Ok(())).unwrap_err();
            assert_eq!(err.to_string(), "Native loaded coverage mismatch");
        }
    }

    #[test]
    fn bounds_receipt_reads_and_propagates_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        snapshot_fixture(path, 1, &[(2, TARGET, true)]);
        effects_fixture(path, &[TARGET]);
        let profile = json!({"farm":{"target_cap":208}});
        let receipt = path.join("coverage.txt");
        fs::write(&receipt, "0\n513\n1\n1\n").unwrap();
        let err = inspect(path, &request(), &profile, || Ok(())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Native farm generated, populated or loaded coverage mismatch"
        );

        File::create(&receipt)
            .unwrap()
            .set_len(COVERAGE_CAP + 1)
            .unwrap();
        let err = inspect(path, &request(), &profile, || Ok(())).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Population output coverage.txt exceeds 128 bytes"
        );

        let mut checks = 0;
        let err = inspect(path, &request(), &profile, || {
            checks += 1;
            if checks == 2 {
                Err("deadline".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "deadline");
    }
}
