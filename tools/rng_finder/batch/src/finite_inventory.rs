//! Inventory from the registered finite population evidence.

use crate::{
    dynamic_profile, runtime_receipt,
    snapshot::{Column, Snapshot},
    Result,
};
use serde_json::Value;
use std::{collections::HashSet, path::Path, time::Instant};

const CANCELLED: &str = "Population inventory cancelled; nothing cached";
const DEADLINE: &str = "Inclusive population caller deadline exceeded";
const VALIDATING: &str = "Validating finite populated reference";
const STATIC_TARGET_CAP: usize = 64;

#[derive(Default)]
pub struct Session {
    #[cfg(target_os = "linux")]
    dynamic: crate::dynamic::Session,
}

fn checkpoint(deadline: Instant, cancelled: &impl Fn() -> bool) -> Result<()> {
    if Instant::now() >= deadline {
        return Err(DEADLINE.into());
    }
    if cancelled() {
        return Err(CANCELLED.into());
    }
    Ok(())
}

fn begin(
    columns: &[Column],
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
    progress: &impl Fn(&str),
) -> Result<()> {
    if cancelled() {
        return Err(CANCELLED.into());
    }
    let mut seen = HashSet::new();
    for &(x, _, z) in columns {
        if !seen.insert((x, z)) {
            return Err("Duplicate populated target column".into());
        }
    }
    checkpoint(deadline, cancelled)?;
    progress(VALIDATING);
    checkpoint(deadline, cancelled)
}

fn static_limit(count: usize) -> Result<()> {
    if count > STATIC_TARGET_CAP {
        return Err(format!(
            "Populated footprint requires {count} target columns, cap {STATIC_TARGET_CAP}. The expanded runtime is awaiting validation."
        ).into());
    }
    Ok(())
}

/// An unregistered search can report missing evidence, but must never start
/// a newly installed registered runtime in the middle of a standalone request.
pub(super) fn standalone_warning(count: usize) -> Result<String> {
    let tool = crate::tool_dir();
    if crate::has_registration(tool) {
        return Err("Runtime registration changed during search.".into());
    }
    if let Err(error) = static_limit(count) {
        return Ok(error.to_string());
    }
    match crate::populated::registration(tool) {
        Err(error) => Ok(error.to_string()),
        Ok(_) => Err("Runtime registration changed during search.".into()),
    }
}

fn select(
    columns: &[Column],
    check: &impl Fn() -> Result<()>,
    dynamic: impl FnOnce() -> Result<Option<Value>>,
    static_inventory: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    let result = dynamic();
    check()?;
    if let Some(inventory) = result? {
        return Ok(inventory);
    }
    static_limit(columns.len())?;
    let result = static_inventory();
    check()?;
    result
}

pub(crate) fn static_inventory(
    seed: i64,
    columns: &[Column],
    binding: Value,
    snapshot: &Snapshot,
    check: &impl Fn() -> Result<()>,
) -> Result<Value> {
    runtime_receipt::check_seed(&binding["producer"], seed)?;
    runtime_receipt::check_targets(snapshot, columns)?;
    let farm = &binding["farm"];
    let mut result = snapshot.inventory(
        columns,
        serde_json::from_value(farm["fluid_cell_cap"].clone())?,
        farm["fluid_closure"] == "native-frontier-v1",
        check,
    )?;
    result["binding"] = binding;
    Ok(result)
}

/// Reproduce a sealed static inventory without consulting or launching the
/// dynamic runtime. This diagnostic never publishes a production binding.
pub fn inspect_static(
    tool: &std::path::Path,
    seed: i64,
    targets: &[Column],
    max_cells: Option<usize>,
    require_closed: bool,
) -> Result<(Value, Option<usize>, Option<&'static str>)> {
    let (binding, capture) = runtime_receipt::registered(tool)?;
    let snapshot = &capture.snapshot;
    let data = if max_cells.is_none() && !require_closed {
        let mut data = static_inventory(seed, targets, binding, snapshot, &|| Ok(()))?;
        data.as_object_mut().unwrap().remove("binding");
        data
    } else {
        runtime_receipt::check_seed(&binding["producer"], seed)?;
        runtime_receipt::check_targets(snapshot, targets)?;
        snapshot.inventory(targets, max_cells, require_closed, || Ok(()))?
    };
    Ok((data, snapshot.changed_cells, snapshot.scope))
}

impl Session {
    #[cfg(target_os = "linux")]
    pub fn registered(tool: &Path, scratch: &Path) -> Result<Self> {
        Ok(Self {
            dynamic: crate::dynamic::Session::registered(tool, scratch)?,
        })
    }

    fn tool(&self) -> &Path {
        #[cfg(target_os = "linux")]
        return self.dynamic.tool();
        #[cfg(not(target_os = "linux"))]
        crate::tool_dir()
    }

    /// Collect a bounded finite inventory from the active, verified population source.
    pub fn inventory(
        &mut self,
        seed: i64,
        columns: &[Column],
        deadline: Instant,
        cancelled: impl Fn() -> bool,
        progress: impl Fn(&str),
    ) -> Result<Value> {
        begin(columns, deadline, &cancelled, &progress)?;
        let tool_path = self.tool().to_owned();
        let tool = tool_path.as_path();
        let check = || checkpoint(deadline, &cancelled);
        select(
            columns,
            &check,
            || {
                let identity = dynamic_profile::identity(tool);
                check()?;
                if identity?.is_none() {
                    return Ok(None);
                }
                #[cfg(target_os = "linux")]
                {
                    self.dynamic
                        .inventory(seed, columns, deadline, &cancelled, &progress, |_| Ok(()))
                        .map(Some)
                }
                #[cfg(not(target_os = "linux"))]
                {
                    Err("Dynamic populated inventory requires Linux".into())
                }
            },
            || {
                let evidence = runtime_receipt::registered(tool);
                check()?;
                let (binding, capture) = evidence?;
                static_inventory(seed, columns, binding, &capture.snapshot, &check)
            },
        )
    }
}

/// A selected build before finite population markers are added. The original
/// schematic supplies protected dimensions when clearance already changed the format.
pub struct Build<'a> {
    pub mode: &'a str,
    pub values: &'a Value,
    pub artifact: &'a [u8],
    pub plan: &'a str,
    pub protected_schematic: Option<&'a [u8]>,
}

fn inputs(build: &Build<'_>) -> Result<(i64, Vec<Column>)> {
    use crate::populated_plan;
    if !matches!(build.mode, "Iron" | "Gold")
        || build.values["world"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        return Err("Finite population needs a seed-only Iron or Gold build".into());
    }
    if build.mode == "Gold" && build.values["exact"] == true {
        return Err("Exact-advance Gold populated tick-prefix contract unavailable".into());
    }
    if build.plan.contains(populated_plan::MARKER) {
        return Err("Population inventory is already attached".into());
    }
    crate::protocol::validate_cleanup(build.values).map_err(|(_, message)| message)?;
    let seed = build.values["seed"]
        .as_str()
        .ok_or("Missing seed")?
        .parse()?;
    let targets = rng_world::ticking_footprint(build.mode, build.plan)?;
    Ok((seed, targets))
}

fn finish(
    tool: &Path,
    build: Build<'_>,
    inventory: Value,
    before: &str,
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> Result<(Vec<u8>, String)> {
    use crate::populated_plan;
    checkpoint(deadline, cancelled)?;
    if populated_plan::fingerprint(tool)? != before {
        return Err("Population profile changed during preparation".into());
    }
    let (artifact, plan) = populated_plan::annotate(
        tool,
        build.artifact,
        build.plan,
        inventory,
        build.protected_schematic,
    )?;
    checkpoint(deadline, cancelled)?;
    populated_plan::validate_plan(tool, &plan, &artifact)?;
    if populated_plan::fingerprint(tool)? != before {
        return Err("Population profile changed during preparation".into());
    }
    checkpoint(deadline, cancelled)?;
    Ok((artifact, plan))
}

/// A search pins either the absence of a locator or a verified static profile.
/// No worker using this type can start a dynamic producer.
#[derive(Debug, Default, PartialEq)]
pub struct StaticProfile(Option<String>);

pub enum StaticResult {
    Prepared(Vec<u8>, String),
    Unavailable(String),
}

impl StaticProfile {
    pub fn load(tool: &Path) -> Result<Self> {
        if crate::requires_runtime_validator(tool) {
            return Err("Registered runtime profiles require their dedicated validators.".into());
        }
        if !crate::binding_present(tool, "populated-reference-binding.json") {
            return Ok(Self::default());
        }
        let profile = crate::populated::verify_reference_sources(tool)?;
        Ok(Self(Some(crate::populated_plan::fingerprint_for(
            tool, profile,
        )?)))
    }

    pub fn installed(&self) -> bool {
        self.0.is_some()
    }

    pub fn check(&self, tool: &Path) -> Result<()> {
        if &Self::load(tool)? != self {
            return Err("Runtime registration changed during search.".into());
        }
        Ok(())
    }

    pub fn prepare(
        &self,
        tool: &Path,
        build: Build<'_>,
        deadline: Instant,
        cancelled: impl Fn() -> bool,
    ) -> Result<StaticResult> {
        let pin = self.0.as_deref().ok_or("No static profile selected")?;
        let check = || checkpoint(deadline, &cancelled);
        check()?;
        self.check(tool)?;
        let (seed, columns) = inputs(&build)?;
        begin(&columns, deadline, &cancelled, &|_| {})?;
        if let Err(error) = static_limit(columns.len()) {
            return Ok(StaticResult::Unavailable(error.to_string()));
        }
        let (binding, capture) = runtime_receipt::registered(tool)?;
        check()?;
        if let Err(error) = runtime_receipt::check_seed(&binding["producer"], seed) {
            return Ok(StaticResult::Unavailable(error.to_string()));
        }
        if runtime_receipt::check_targets(&capture.snapshot, &columns).is_err() {
            return Ok(StaticResult::Unavailable(
                "Footprint outside validated target columns; general farm coverage unavailable"
                    .into(),
            ));
        }
        let inventory = static_inventory(seed, &columns, binding, &capture.snapshot, &check)?;
        drop(capture);
        let result = finish(tool, build, inventory, pin, deadline, &cancelled)?;
        self.check(tool)?;
        Ok(StaticResult::Prepared(result.0, result.1))
    }
}

impl Session {
    /// Collect and revalidate finite evidence before publishing any new bytes.
    /// Keep registered execution separate from the standalone worker.
    pub fn prepare(
        &mut self,
        build: Build<'_>,
        deadline: Instant,
        cancelled: impl Fn() -> bool,
        progress: impl Fn(&str),
    ) -> Result<(Vec<u8>, String)> {
        checkpoint(deadline, &cancelled)?;
        let (seed, targets) = inputs(&build)?;
        let tool_path = self.tool().to_owned();
        let tool = tool_path.as_path();
        let before = crate::populated_plan::fingerprint(tool)?;
        let inventory = self.inventory(seed, &targets, deadline, &cancelled, progress)?;
        finish(tool, build, inventory, &before, deadline, &cancelled)
    }
}

/// Publish both files in one rename after checking the registered plan again.
#[cfg(target_os = "linux")]
pub fn publish_registered(
    tool: &Path,
    output: &Path,
    original: &[u8],
    artifact: &[u8],
    plan: &str,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    use crate::registered_audit::worker::{external_directory, publish};
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = external_directory(tool, parent)?;
    let output = parent.join(output.file_name().ok_or("Missing output name")?);
    let staging = tempfile::tempdir_in(&parent)?;
    let name = if original == artifact {
        "rng-combined.schematic"
    } else {
        "rng-combined.litematic"
    };
    std::fs::write(staging.path().join(name), artifact)?;
    std::fs::write(staging.path().join("rng-finder-plan.txt"), plan)?;
    crate::populated_plan::validate_required_artifact(tool, staging.path())?;
    if cancelled() {
        return Err(CANCELLED.into());
    }
    publish(staging.path(), &output)?;
    let _ = staging.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{cell::Cell, time::Duration};

    #[test]
    fn standalone_selection_rejects_new_or_broken_bindings() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = StaticProfile::load(dir.path())?;
        assert!(!profile.installed());
        for name in [
            "populated-reference-binding.json",
            "populated-dynamic-binding.json",
            "runtime-bindings.json",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"{}")?;
            assert!(profile.check(dir.path()).is_err());
            std::fs::remove_file(path)?;
            profile.check(dir.path())?;
        }
        Ok(())
    }

    #[test]
    fn selected_build_rejects_unsupported_inputs_before_inventory() {
        let mut session = Session::default();
        for (mode, values, reason) in [
            ("Gold", json!({"seed":"1","exact":true}), "Exact-advance"),
            ("Iron", json!({"seed":"1","world":"save"}), "seed-only"),
            ("Mob", json!({"seed":"1"}), "seed-only"),
            ("Iron", json!({"seed":"text"}), "numeric world seed"),
            ("Iron", json!({"seed":"1"}), "footprint unknown"),
        ] {
            let build = Build {
                mode,
                values: &values,
                artifact: &[],
                plan: "",
                protected_schematic: None,
            };
            let err = session
                .prepare(
                    build,
                    Instant::now() + Duration::from_secs(3),
                    || false,
                    |_| panic!("unexpected inventory"),
                )
                .unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
        }
    }

    #[test]
    fn cancellation_duplicate_columns_and_deadline_stop_before_resolution() {
        let notice_count = Cell::new(0);
        let progress = |stage: &str| {
            assert_eq!(stage, VALIDATING);
            notice_count.set(notice_count.get() + 1);
        };
        let future = Instant::now() + Duration::from_secs(5);
        assert_eq!(
            begin(&[(0, 1, 0), (0, 2, 0)], future, &|| true, &progress)
                .unwrap_err()
                .to_string(),
            CANCELLED
        );
        assert_eq!(
            begin(&[(0, 1, 0), (0, 2, 0)], future, &|| false, &progress)
                .unwrap_err()
                .to_string(),
            "Duplicate populated target column"
        );
        assert_eq!(
            begin(&[(0, 1, 0)], Instant::now(), &|| false, &progress)
                .unwrap_err()
                .to_string(),
            DEADLINE
        );
        assert_eq!(notice_count.get(), 0);
        assert_eq!(
            begin(&[(0, 1, 0)], future, &|| notice_count.get() != 0, &progress)
                .unwrap_err()
                .to_string(),
            CANCELLED
        );
        assert_eq!(notice_count.get(), 1);
    }

    #[test]
    fn dynamic_result_precedes_static_limit_and_errors_never_use_static() -> Result<()> {
        let columns: Vec<_> = (0..65).map(|x| (x, 1, 0)).collect();
        let check = || Ok(());
        let unreachable_static = || panic!("static fallback not allowed");
        let inventory = json!({"binding":{"reference":"dynamic-fixture"}});
        assert_eq!(
            select(
                &columns,
                &check,
                || Ok(Some(inventory.clone())),
                unreachable_static
            )?,
            inventory
        );
        assert_eq!(
            select(
                &columns,
                &check,
                || Err("dynamic identity changed".into()),
                unreachable_static
            )
            .unwrap_err()
            .to_string(),
            "dynamic identity changed"
        );
        assert_eq!(
            select(&columns, &check, || Ok(None), unreachable_static)
                .unwrap_err()
                .to_string(),
            "Populated footprint requires 65 target columns, cap 64. The expanded runtime is awaiting validation."
        );
        assert_eq!(
            select(
                &columns[..64],
                &check,
                || Ok(None),
                || Err("Named populated registration missing or changed".into())
            )
            .unwrap_err()
            .to_string(),
            "Named populated registration missing or changed"
        );
        Ok(())
    }

    #[test]
    fn static_inventory_uses_named_seed_and_final_coverage() -> Result<()> {
        let binding = json!({"producer":{"seed":"-42"},"reference":"static-fixture"});
        let snapshot = || Snapshot {
            palette: vec![json!({"state":"minecraft:stone","block_id":1,"tick_randomly":false})],
            columns: [((2, -1, 2), vec![0; 65536]), ((1, 0, 2), vec![0; 65536])].into(),
            metadata: Default::default(),
            changed_cells: None,
            scope: None,
        };
        let columns = [(-1, 1, 2)];
        let check = || Ok(());
        let result = static_inventory(-42, &columns, binding.clone(), &snapshot(), &check)?;
        assert_eq!(result["binding"], binding);
        assert_eq!(result["footprint"], json!(columns));
        assert_eq!(result["materials"], json!({"minecraft:stone":256}));
        assert!(
            static_inventory(-41, &columns, binding.clone(), &snapshot(), &check)
                .unwrap_err()
                .to_string()
                .contains("this seed/request")
        );
        assert!(
            static_inventory(-42, &[(0, 1, 2)], binding, &snapshot(), &check)
                .unwrap_err()
                .to_string()
                .contains("outside validated target columns")
        );
        Ok(())
    }
}
