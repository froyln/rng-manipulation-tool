//! Ordinary desktop search with the legacy collision-free candidate ordering.

use super::prepare::{prepared_plan, read_plan, unavailable_report};
use super::*;
use regex::Regex;
use std::{collections::VecDeque, fmt, sync::LazyLock};

const CANDIDATES: i32 = 64;
const MOB_GEOMETRY_ERRORS: [&str; 4] = [
    "Generated component at",
    "Schematic components overlap",
    "Height control:",
    "Combined schematic exceeds",
];
static REGION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Mansion region:\s*(-?\d+),\s*(-?\d+)").expect("mansion region regex")
});

#[derive(Debug)]
pub(super) struct InputError {
    pub field: Option<String>,
    message: String,
}

impl fmt::Display for InputError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for InputError {}

#[derive(Default)]
struct Rejections {
    count: usize,
    recent: VecDeque<String>,
}

impl Rejections {
    fn record(&mut self, reason: String) {
        self.count += 1;
        if self.recent.len() == 3 {
            self.recent.pop_front();
        }
        self.recent.push_back(reason);
    }

    fn latest(&self) -> String {
        self.recent
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn failure(&mut self, mode: &str, candidate: i32, reason: String) -> Result<()> {
        if mode == "Mob"
            && reason.contains("Shared detector export failed:")
            && MOB_GEOMETRY_ERRORS.iter().any(|text| reason.contains(text))
        {
            self.record(format!("Candidate {candidate}: {reason}"));
            return Ok(());
        }
        if self.count == 0 {
            return Err(reason.into());
        }
        Err(format!(
            "No usable RNG match remains in the selected search radius.\n{} earlier placement(s) were rejected; latest checks:\n{}",
            self.count,
            self.latest(),
        )
        .into())
    }

    fn exhausted(&self, max_shift: i32) -> String {
        let heights = if max_shift > 0 {
            format!(" Tried grid base heights 64 through {}.", 64 + max_shift)
        } else {
            String::new()
        };
        format!(
            "No collision-free candidate found among {CANDIDATES} modeled locations.{heights} Latest checks:\n{}",
            self.latest()
        )
    }
}

fn progress(stage: impl AsRef<str>) -> Result<()> {
    checkpoint()?;
    send(json!({"kind":"progress","stage":stage.as_ref()}))
}

fn is_excluded(plan: &str, exclude: &[Value]) -> bool {
    let Some(region) = REGION.captures(plan) else {
        return false;
    };
    exclude.len() == 2
        && exclude[0].as_str() == region.get(1).map(|m| m.as_str())
        && exclude[1].as_str() == region.get(2).map(|m| m.as_str())
}

fn exclusion(values: &Value, output: &Path) -> Result<bool> {
    let Some(exclude) = values["exclude_region"]
        .as_array()
        .filter(|list| !list.is_empty())
    else {
        return Ok(false);
    };
    Ok(is_excluded(
        &read_plan(&output.join("rng-finder-plan.txt"))?,
        exclude,
    ))
}

impl Context {
    fn base_search(&self, scanner: &mut rng_terrain::Scanner) -> Result<prepare::Artifact> {
        let temp = tempfile::Builder::new().prefix("rng-finder-").tempdir()?;
        let first = self.number("skip");
        let max_shift = if self.mode == "Mob" {
            0
        } else {
            self.max_shift()
        };
        let mut rejected = Rejections::default();
        for index in first..first + CANDIDATES {
            let output = temp.path().join(format!("output-{index}"));
            let candidate = index + 1;
            progress(format!("Calculating candidate {candidate}…"))?;
            if let Some(reason) = self.calculate_at(&output, index)? {
                rejected.failure(&self.mode, candidate, reason)?;
                continue;
            }
            checkpoint()?;
            if exclusion(&self.values, &output)? {
                continue;
            }
            let source = output.join("rng-combined.schematic");
            for shift in (0..=max_shift).step_by(32) {
                let plan = prepared_plan(&output, shift)?;
                progress(format!("Checking terrain for candidate {candidate}…"))?;
                // This search precedes the limited-excavation batch workflow and requires zero clearance.
                let (clear, mut report) = self.clearance(scanner, &source, &plan, 0)?;
                checkpoint()?;
                if !clear {
                    rejected.record(format!("Candidate {candidate}, Y shift {shift}: {report}"));
                    continue;
                }
                let marked = temp.path().join("marked.schematic");
                rng_terrain::mark(&source, &report, &marked)?;
                if rejected.count != 0 {
                    report.push_str(&format!(
                        "\nRejected {} earlier geometry/terrain placements; retained candidate {candidate} without changing its RNG bound.",
                        rejected.count,
                    ));
                }
                return Ok(prepare::Artifact {
                    data: fs::read(marked)?,
                    plan: format!("{report}\nTerrain candidate index: {index}\n\n{plan}"),
                    native: false,
                    clearance: 0,
                });
            }
        }
        Err(rejected.exhausted(max_shift).into())
    }

    fn direct_population(&self, artifact: &mut prepare::Artifact) -> Result<()> {
        let plan = &artifact.plan;
        if self.mode == "Gold" && self.values["exact"] == true {
            artifact.plan = unavailable_report(
                "Exact-advance Gold populated tick-prefix contract unavailable",
                plan,
            );
            return Ok(());
        }
        let footprint = rng_world::ticking_footprint(&self.mode, plan)?;
        protocol::validate_cleanup(&self.values)
            .map_err(|(field, message)| InputError { field, message })?;
        if footprint
            .iter()
            .map(|&(x, _, z)| (x, z))
            .collect::<std::collections::HashSet<_>>()
            .len()
            != footprint.len()
        {
            artifact.plan = unavailable_report("Duplicate populated target column", plan);
            return Ok(());
        }
        progress("Validating finite populated reference")?;
        self.attach_population(artifact, None, footprint.len())
    }

    pub(super) fn search(&self) -> Result<()> {
        let mode = self.mode.as_str();
        let world = self.world_path();
        if let Some(path) = world.filter(|_| mode == "Gold") {
            rng_world::SavedWorld::open(path)?;
        }
        let mut artifact = self.base_search(&mut self.scanner()?)?;
        self.check_population()?;
        if let Some(path) = world.filter(|_| mode == "Gold") {
            progress("Scanning saved-world cleanup replacements…")?;
            (artifact.data, artifact.plan) =
                saved::annotate(path, mode, &self.values, artifact.data, artifact.plan)?;
            artifact.native = true;
        } else if world.is_none() && matches!(mode, "Gold" | "Iron") {
            self.direct_population(&mut artifact)?;
        }
        progress("Preparing schematic and plan…")?;
        self.save_result(artifact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_and_formats_legacy_rejection_history() {
        let mut rejected = Rejections::default();
        let original = "No golem candidate in this search radius under the zero-advance model";
        assert_eq!(
            rejected
                .failure("Iron", 1, original.into())
                .unwrap_err()
                .to_string(),
            original
        );
        let geometry = "Error: \"Shared detector export failed: Height control: invalid block\"";
        assert!(rejected.failure("Mob", 2, geometry.into()).is_ok());
        for index in 3..6 {
            rejected.record(format!("Candidate {index}, Y shift 32: terrain collision"));
        }
        let latest = "Candidate 3, Y shift 32: terrain collision\nCandidate 4, Y shift 32: terrain collision\nCandidate 5, Y shift 32: terrain collision";
        assert_eq!(
            rejected.failure("Mob", 6, "No candidate".into()).unwrap_err().to_string(),
            format!("No usable RNG match remains in the selected search radius.\n4 earlier placement(s) were rejected; latest checks:\n{latest}")
        );
        assert_eq!(
            rejected.exhausted(128),
            format!("No collision-free candidate found among 64 modeled locations. Tried grid base heights 64 through 192. Latest checks:\n{latest}")
        );
        assert_eq!(
            Rejections::default().exhausted(0),
            "No collision-free candidate found among 64 modeled locations. Latest checks:\n"
        );
    }

    #[test]
    fn reads_shifted_plan_and_excludes_only_matching_region_strings() {
        let output = tempfile::tempdir().unwrap();
        let plan = format!(
            "Grid: {}{}grid.schematic\r\nMansion region: -1, 2\r\n",
            output.path().display(),
            std::path::MAIN_SEPARATOR
        );
        fs::write(output.path().join("rng-combined-plan-32.txt"), &plan).unwrap();
        fs::write(output.path().join("rng-finder-plan.txt"), &plan).unwrap();
        assert_eq!(
            prepared_plan(output.path(), 32).unwrap(),
            "Grid: grid.schematic\nMansion region: -1, 2\n\n"
        );
        assert!(exclusion(&json!({"exclude_region": ["-1", "2"]}), output.path()).unwrap());
        assert!(!exclusion(&json!({"exclude_region": [-1, 2]}), output.path()).unwrap());
        assert!(!exclusion(&json!({"exclude_region": ["-1", "3"]}), output.path()).unwrap());
        assert!(!exclusion(&json!({}), output.path()).unwrap());
    }
}
