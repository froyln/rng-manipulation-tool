//! Bounded P01 preparation. Desktop routing stays on the registered validator
//! until an approved package can be compared against the Rust guard.
use crate::{
    dynamic_output::{self, Capture},
    dynamic_profile as profile, evidence, native_memory,
    populated::{self, PreparationCache},
    Result,
};
use rng_java_runtime::guard::{self, Limits, Options, Version};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const CHANGED: &str = "Population profile changed; prepare again";
type Verify = Box<dyn Fn() -> Result<()>>;
#[derive(Default)]
pub struct Session {
    cache: PreparationCache<Capture, Verify>,
    external: Option<(PathBuf, PathBuf)>,
}

struct Attempt<'a> {
    tool: &'a Path,
    storage: &'a Path,
    identity: &'a Value,
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

fn active(tool: &Path) -> Result<Value> {
    profile::identity(tool)?.ok_or_else(|| "Dynamic population binding unavailable".into())
}

fn verify(tool: &Path, identity: &Value, package: &Value) -> Result<()> {
    if &active(tool)? != identity {
        return Err(CHANGED.into());
    }
    profile::verify(tool, package)
}

fn resources(native: &Value, farm: bool, wall: Duration) -> Result<Limits> {
    let number = |key: &str| {
        native["resource"][key]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or("Invalid native resource limit")
    };
    let trace = number("trace_bytes")?;
    Ok(Limits {
        wall,
        total: Duration::from_secs(180),
        max_starts: 1,
        rss_bytes: number("rss")?,
        log_bytes: number("stdout_bytes")?,
        interval: Duration::from_millis(100),
        output_bytes: if farm {
            trace.min(evidence::FARM_TRACE_CAP)
        } else {
            trace
        },
    })
}

impl Attempt<'_> {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.deadline {
            return Err("Inclusive population caller deadline exceeded".into());
        }
        if (self.cancelled)() {
            return Err("Native population cancelled".into());
        }
        Ok(())
    }
    fn run(
        &self,
        request: &Value,
        accept: impl FnOnce(&Capture) -> Result<()>,
    ) -> Result<(Capture, Verify)> {
        let farm = self.identity["farm"].is_object();
        evidence::attempt(
            self.storage,
            request,
            farm,
            || self.check(),
            |dir, ledger| {
                let package = profile::load_package(self.tool)?.ok_or(CHANGED)?;
                let context = self.identity["farm"]["snapshot_scope"] == "all-loaded-v2";
                let samples = Cell::new(0);
                let preflight = || {
                    self.check()?;
                    verify(self.tool, self.identity, &package)?;
                    self.check()?;
                    if context {
                        let memory = native_memory::probe(0)?;
                        if memory["admitted"] != true {
                            return Err(format!("Native context capture requires host and cgroup headroom above 2 GiB + 512 MiB: {memory}").into());
                        }
                        samples.set(samples.get() + 1);
                        evidence::write(
                            &dir.join(format!("memory-admission-{}.json", samples.get())),
                            &memory,
                        )?;
                        if native_memory::seconds(libc::CLOCK_BOOTTIME)?
                            - memory["sample_boot_seconds"]
                                .as_f64()
                                .ok_or("Invalid memory sample")?
                            > native_memory::SAMPLE_WINDOW.as_secs_f64()
                        {
                            return Err(
                                "Native context memory admission sample became stale".into()
                            );
                        }
                    }
                    Ok::<_, Box<dyn std::error::Error>>(())
                };
                preflight()?;
                let native = &package["native_package"];
                let directory = dir.join("request");
                let output = directory.join("native");
                let mut command = vec![
                    "/usr/bin/env".to_owned(),
                    "-u".into(),
                    "LD_LIBRARY_PATH".into(),
                    "-u".into(),
                    "LD_PRELOAD".into(),
                ];
                command.extend(populated::native_command(request, native, &directory)?);
                let remaining = self.deadline.saturating_duration_since(Instant::now());
                let limits = resources(native, farm, evidence::window(remaining, context)?)?;
                let cap = evidence::reference_cap(farm);
                let deadline =
                    native_memory::seconds(libc::CLOCK_MONOTONIC)? + remaining.as_secs_f64();
                evidence::write(
                    &dir.join("launch.json"),
                    &json!({"argv":command,"native_wall":limits.wall.as_secs_f64(),"deadline":deadline,
                "rss":limits.rss_bytes,"log_cap":limits.log_bytes,"trace_cap":limits.output_bytes,"reference_cap":cap,"task_cap":evidence::TASK_CAP}),
                )?;
                let binding = json!({"profile":self.identity["reference"],"request_key":populated::request_key(request)});
                let trace = output.join("trace.bin");
                let options = Options {
                    version: Version::V2,
                    limits,
                    ledger,
                    directory: &output,
                    output_path: Some(&trace),
                    binding: Some(&binding),
                };
                let outcome = guard::bounded(
                    &command,
                    options,
                    preflight,
                    |_| {
                        self.check()?;
                        evidence::monitor(dir, cap)
                    },
                    || Ok(()),
                );
                if let Err(error) = outcome {
                    if fs::read(output.join("prefix.log")).is_ok_and(|log| {
                        String::from_utf8_lossy(&log).contains("generated>512-or-duplicate")
                    }) {
                        let reason = if fs::read_to_string(output.join("coverage-failure.txt"))
                            .is_ok_and(|s| s.lines().next() == Some("generated=513"))
                        {
                            "Native generation reached 513 distinct columns, cap 512."
                        } else {
                            "Native generation hit the 512-column cap or a duplicate generation event."
                        };
                        return Err(format!(
                            "{reason} Reduce the footprint. Check {}",
                            ledger.display()
                        )
                        .into());
                    }
                    return Err(error);
                }
                self.check()?;
                verify(self.tool, self.identity, &package)?;
                let mut capture =
                    dynamic_output::inspect(&output, request, self.identity, || self.check())?;
                capture.facts["ledger"] = json!(ledger);
                accept(&capture)?;
                self.check()?;
                let tool = self.tool.to_owned();
                let identity = self.identity.clone();
                let current: Verify = Box::new(move || verify(&tool, &identity, &package));
                current()?;
                Ok((capture, current))
            },
        )
    }
}

fn binding(request: &Value, seed: i64, loaded: usize, frontier: &Value) -> Result<Value> {
    let mut value = request["producer"].clone();
    let fields = json!({"producer":{"seed":seed},"request_key":populated::request_key(request),
        "target_columns":request["columns"].as_array().ok_or("Missing columns")?.len(),"columns":request["columns"],
        "loaded_columns":loaded,
        "frontier_requests":frontier,
        "observation":"Final arrays, side effects and loaded coverage. Incoming influence unknown."});
    value
        .as_object_mut()
        .ok_or("Missing producer profile")?
        .extend(fields.as_object().unwrap().clone());
    Ok(value)
}

impl Session {
    /// Keep one cache tied to one verified tool and external evidence directory.
    pub fn registered(tool: &Path, scratch: &Path) -> Result<Self> {
        let tool = tool.canonicalize()?;
        let scratch = scratch.canonicalize()?;
        let checkout = tool
            .ancestors()
            .nth(2)
            .ok_or("Missing registered checkout root")?;
        if !tool.is_dir() || !scratch.is_dir() || scratch.starts_with(checkout) {
            return Err(
                "Choose existing population storage outside the registered checkout.".into(),
            );
        }
        Ok(Self {
            external: Some((tool, scratch)),
            ..Self::default()
        })
    }

    pub(crate) fn tool(&self) -> &Path {
        self.external
            .as_ref()
            .map_or_else(|| crate::tool_dir(), |(tool, _)| tool.as_path())
    }

    /// Collect bounded tick and fluid preimages. Recheck source identity on cache
    /// hits and discard evidence if the caller's deadline expires during traversal.
    pub fn inventory(
        &mut self,
        seed: i64,
        columns: &[crate::snapshot::Column],
        deadline: Instant,
        cancelled: impl Fn() -> bool,
        progress: impl FnOnce(&str),
        accept: impl FnOnce(&Capture) -> Result<()>,
    ) -> Result<Value> {
        let targets: Vec<_> = columns
            .iter()
            .map(|&(x, y, z)| [i64::from(x), i64::from(y), i64::from(z)])
            .collect();
        let (binding, capture) =
            self.capture(seed, &targets, deadline, &cancelled, progress, accept)?;
        let check = || {
            if Instant::now() >= deadline {
                return Err("Inclusive population caller deadline exceeded".into());
            }
            if cancelled() {
                return Err("Population inventory cancelled; nothing cached".into());
            }
            Ok(())
        };
        let result = collect(capture, &binding, columns, check);
        if Instant::now() >= deadline {
            if let Some(key) = binding["request_key"].as_str() {
                self.cache.remove(key);
            }
            return Err("Inclusive population caller deadline exceeded".into());
        }
        check()?;
        let mut data = result?;
        data["binding"] = binding;
        Ok(data)
    }

    fn capture(
        &mut self,
        seed: i64,
        columns: &[[i64; 3]],
        deadline: Instant,
        cancelled: impl Fn() -> bool,
        progress: impl FnOnce(&str),
        accept: impl FnOnce(&Capture) -> Result<()>,
    ) -> Result<(Value, &Capture)> {
        let tool = self.tool().to_owned();
        let storage = if let Some((_, scratch)) = &self.external {
            if scratch.canonicalize()? != *scratch || tool.canonicalize()? != tool {
                return Err(CHANGED.into());
            }
            scratch.clone()
        } else {
            tool.join("target/populated-dynamic-runs")
        };
        let identity = active(&tool)?;
        let attempt = Attempt {
            tool: &tool,
            storage: &storage,
            identity: &identity,
            deadline,
            cancelled: &cancelled,
        };
        attempt.check()?;
        let request = populated::request(seed, columns, &identity)?;
        let (capture, _) = self.cache.prepare(
            &request,
            |request| attempt.run(request, accept),
            |result| result.facts["complete"] == true,
            &cancelled,
            progress,
            || attempt.check(),
        )?;
        Ok((capture_binding(&request, seed, capture)?, capture))
    }
}

fn capture_binding(request: &Value, seed: i64, capture: &Capture) -> Result<Value> {
    let loaded = capture.facts["loaded"]
        .as_array()
        .ok_or("Missing loaded columns")?
        .len();
    binding(request, seed, loaded, &capture.facts["frontier_requests"])
}

fn collect(
    capture: &Capture,
    binding: &Value,
    columns: &[crate::snapshot::Column],
    check: impl FnMut() -> Result<()>,
) -> Result<Value> {
    let farm = &binding["farm"];
    capture.snapshot.inventory(
        columns,
        serde_json::from_value(farm["fluid_cell_cap"].clone())?,
        farm["fluid_closure"] == "native-frontier-v1",
        check,
    )
}

/// Reconstruct one historic attempt without touching the live runtime or cache.
/// The recorded producer is untrusted. Replay never issues a receipt.
pub fn replay(directory: &Path) -> Result<Value> {
    Ok(replay_ordered(directory, None)?.0)
}

/// Recorded requests sort by chunk. Rendering must retain the build's tick order.
pub(crate) fn replay_ordered(
    directory: &Path,
    expected: Option<(i64, Vec<crate::snapshot::Column>)>,
) -> Result<(Value, Value)> {
    let raw = dynamic_output::read_output(directory, "request.json", 65536)?;
    let request = crate::receipt::checked_json(&raw)?;
    let seed = request["seed"]
        .as_str()
        .ok_or("Missing recorded seed")?
        .parse::<i64>()?;
    let profile = &request["producer"];
    let targets: Vec<[i64; 3]> = serde_json::from_value(request["columns"].clone())?;
    if !profile.is_object()
        || targets.len() > 512
        || populated::request(seed, &targets, profile)? != request
    {
        return Err("Recorded population request differs from its derived domain".into());
    }
    let columns = match expected {
        Some((plan_seed, ordered)) => {
            let mut sorted = ordered.clone();
            sorted.sort_unstable_by_key(|&(x, _, z)| (x, z));
            if seed != plan_seed || serde_json::to_value(sorted)? != request["columns"] {
                return Err("Build seed or ticking footprint differs from recorded request".into());
            }
            ordered
        }
        None => serde_json::from_value(request["columns"].clone())?,
    };
    let output = directory.join("native");
    if !output.symlink_metadata()?.is_dir() {
        return Err("Invalid native output directory".into());
    }
    let capture = dynamic_output::inspect(&output, &request, profile, || Ok(()))?;
    let binding = capture_binding(&request, seed, &capture)?;
    check_coverage(&binding, &targets, profile)?;
    let mut inventory = collect(&capture, &binding, &columns, || Ok(()))?;
    inventory["binding"] = binding;
    Ok((inventory, profile.clone()))
}

/// Check report consistency only. Call validate for registered profile verification.
pub fn check_coverage(report: &Value, columns: &[[i64; 3]], identity: &Value) -> Result<()> {
    if columns.is_empty() || columns.len() > 512 || !identity.is_object() {
        return Err("Invalid population coverage request".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    if columns.iter().any(|&[x, _, z]| !seen.insert((x, z))) {
        return Err("Duplicate populated target column".into());
    }
    let seed = report["producer"]["seed"]
        .as_i64()
        .ok_or("Invalid population seed")?;
    let targets: Vec<[i64; 3]> = serde_json::from_value(report["columns"].clone())?;
    let request = populated::request(seed, &targets, identity)?;
    let coverage: BTreeMap<_, _> = targets.iter().map(|&[x, y, z]| ((x, z), y)).collect();
    if columns
        .iter()
        .any(|&[x, y, z]| y < 0 || coverage.get(&(x, z)).is_none_or(|limit| y > *limit))
    {
        return Err("Population artifact exceeds validated request coverage".into());
    }
    let loaded: usize = serde_json::from_value(report["loaded_columns"].clone())?;
    let frontier = &report["frontier_requests"];
    let rows: Vec<[i32; 3]> = serde_json::from_value(frontier.clone())?;
    if !rows.is_empty() && identity["farm"]["fluid_closure"] != "native-frontier-v1" {
        return Err("Unexpected fluid-frontier receipt".into());
    }
    let external = serde_json::from_value(request["external_requests"].clone())?;
    dynamic_output::check_frontier(&rows, &external, loaded)?;
    let expected = binding(&request, seed, loaded, frontier)?;
    if report["request_key"] != expected["request_key"] {
        return Err("Stale population request; prepare again".into());
    }
    if expected != *report {
        return Err("Stale population binding; prepare again".into());
    }
    Ok(())
}

pub fn validate(tool: &Path, binding: &Value, columns: &[[i64; 3]]) -> Result<()> {
    let identity = active(tool)?;
    check_coverage(binding, columns, &identity)?;
    verify(
        tool,
        &identity,
        &profile::load_package(tool)?.ok_or(CHANGED)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_larger_or_stale_requests() -> Result<()> {
        let profile = json!({"reference":"test"});
        let targets = [[-1, 32, 3]];
        let request = populated::request(-3, &targets, &profile)?;
        let binding = binding(&request, -3, 25, &json!([]))?;
        check_coverage(&binding, &[[-1, 31, 3]], &profile)?;
        assert!(check_coverage(&binding, &[[-1, 33, 3]], &profile).is_err());
        assert!(check_coverage(&binding, &[[1, 32, 3]], &profile).is_err());
        assert!(check_coverage(&binding, &targets, &json!({"reference":"changed"})).is_err());
        Ok(())
    }
    #[test]
    fn validates_exported_frontier_and_identity() -> Result<()> {
        let profile = json!({"reference":"test","farm":{"target_cap":208,"fluid_closure":"native-frontier-v1"}});
        let columns = [[0, 32, 0]];
        let request = populated::request(-3, &columns, &profile)?;
        let report = binding(&request, -3, 27, &json!([[0, 3, 0], [1, 4, 0]]))?;
        check_coverage(&report, &columns, &profile)?;
        for (field, value) in [
            ("loaded_columns", json!(26)),
            ("loaded_columns", json!(513)),
            ("frontier_requests", json!([[0, 0, 0]])),
            ("frontier_requests", json!([[1, 4, 0], [0, 3, 0]])),
            ("frontier_requests", json!([[0, 3, 0], [1, 3, 0]])),
            ("frontier_requests", json!([[16, 3, 0]])),
            ("farm", Value::Null),
            ("target_columns", json!(2)),
            ("cleanup_ready", json!(true)),
        ] {
            let mut changed = report.clone();
            changed[field] = value;
            assert!(
                check_coverage(&changed, &columns, &profile).is_err(),
                "{field}"
            );
        }
        assert!(check_coverage(&report, &[], &profile).is_err());
        assert!(check_coverage(&report, &[columns[0]; 2], &profile).is_err());
        Ok(())
    }

    #[test]
    fn farm_trace_cap_is_independent_of_request_size() -> Result<()> {
        let native = json!({"resource":{"trace_bytes":100_000_000,"rss":123,"stdout_bytes":456}});
        let limits = resources(&native, true, Duration::from_secs(30))?;
        assert_eq!(limits.output_bytes, 32 * 1024 * 1024);
        assert_eq!(limits.max_starts, 1);
        Ok(())
    }
}

#[cfg(test)]
mod external_tests;
