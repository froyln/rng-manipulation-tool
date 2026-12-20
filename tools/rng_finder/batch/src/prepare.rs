//! Materialize an exact row using the release calculator, then verify terrain.
use super::*;
use std::process::{Command, Stdio};

const PLACEMENT_ERRORS: [&str; 7] = [
    "Generated component at",
    "Schematic components overlap",
    "Height control",
    "Combined schematic exceeds",
    "Player is above the startup piston",
    "Player height leaves too little room",
    "Bullet grid player position",
];

pub struct Artifact {
    pub data: Vec<u8>,
    pub plan: String,
    pub native: bool,
    pub clearance: u32,
}

pub enum Outcome {
    Accepted(Artifact),
    Rejected(String),
}

#[derive(Clone, Copy)]
pub(super) enum Target<'a> {
    Scan,
    Id(&'a str),
    Skip(i32),
}

pub(super) fn read_plan(path: &Path) -> Result<String> {
    let plan = fs::read_to_string(path)?;
    if plan.contains('\r') {
        return Ok(plan.replace("\r\n", "\n").replace('\r', "\n"));
    }
    Ok(plan)
}

pub(super) fn prepared_plan(output: &Path, shift: i32) -> Result<String> {
    let name = if shift == 0 {
        "rng-combined-plan.txt".to_owned()
    } else {
        format!("rng-combined-plan-{shift}.txt")
    };
    let output_prefix = format!("{}{}", output.display(), std::path::MAIN_SEPARATOR);
    // The desktop strips local component paths and keeps the blank line before the CLI footer.
    Ok(read_plan(&output.join(name))?.replace(&output_prefix, "") + "\n")
}

pub(super) fn unavailable_report(reason: &str, plan: &str) -> String {
    format!("Populated reference UNAVAILABLE: {reason}. Existing base-generation results are not populated evidence.\n\n{plan}")
}

impl Context {
    pub fn max_shift(&self) -> i32 {
        if self.mode == "Gold" {
            128
        } else {
            160
        }
    }

    pub(super) fn command(&self, target: Target<'_>, output: &Path) -> Result<(Command, String)> {
        let mut command = Command::new(&self.binary);
        let v = |k: &str| self.values[k].as_str().unwrap_or_default();
        let mut input = String::new();
        if self.mode == "Mob" {
            if !matches!(target, Target::Scan) {
                command.args([
                    "--auto-height",
                    "--view-distance",
                    v("view"),
                    "--players-min",
                    v("players_min"),
                    "--players-max",
                    v("players_max"),
                ]);
                if let Target::Id(id) = target {
                    command.args(["--mob-id", id]);
                }
                input = [
                    v("seed"),
                    v("mob"),
                    v("x"),
                    v("z"),
                    v("radius"),
                    v("bound"),
                    output.to_str().ok_or("Invalid output path")?,
                    "",
                ]
                .join("\n");
            } else {
                command.args([
                    "--mob-scan",
                    v("seed"),
                    v("mob"),
                    v("x"),
                    v("z"),
                    v("radius"),
                    v("bound"),
                    v("view"),
                ]);
            }
        } else {
            match self.mode.as_str() {
                "Iron" => command.args(["--golem", v("seed")]),
                "Gold" => command.args(["--portal", v("seed"), v("difficulty")]),
                _ => command.args(["--fortune", v("seed"), v("ore"), v("level"), v("target")]),
            };
            if let Target::Id(id) = target {
                let (x, z, _) = self.shifted_id(id)?;
                command.args([(x * 1280).to_string(), (z * 1280).to_string(), "0".into()]);
            } else {
                command.args([v("x"), v("z"), v("radius")]);
            }
            if self.mode != "Iron" {
                command.arg(v("advances"));
            }
            command.arg(v("view")).arg(output);
            if self.mode == "Gold" {
                command.args([
                    if self.values["exact"] == true {
                        "--exact-advances"
                    } else {
                        "--portal-tick-model"
                    },
                    "--portal-successes",
                    &v("successes")[..1],
                ]);
            }
            if matches!(target, Target::Scan) {
                command.arg("--candidate-scan");
            } else {
                command.env("RNG_DESKTOP_PLANS", "1");
            }
        }
        if let Target::Skip(index) = target {
            command
                .args(["--skip-candidates", &index.to_string()])
                .env("RNG_DESKTOP_PLANS", "1");
        }
        Ok((command, input))
    }

    fn shifted_id(&self, id: &str) -> Result<(i32, i32, i32)> {
        let xyz: Vec<i32> = id.split(':').filter_map(|n| n.parse().ok()).collect();
        if xyz.len() != 3 || id.split(':').count() != 3 {
            return Err("Invalid candidate ID.".into());
        }
        let (x, z, shift) = (xyz[0], xyz[1], xyz[2]);
        let center = |k: &str| (self.number(k) + 128).div_euclid(1280);
        if x.abs_diff(center("x"))
            .saturating_add(z.abs_diff(center("z")))
            > self.number("radius") as u32
            || !(0..=self.max_shift()).contains(&shift)
            || shift % 32 != 0
        {
            return Err("Candidate lies outside this search range.".into());
        }
        Ok((x, z, shift))
    }

    pub(super) fn calculate_at(&self, output: &Path, skip: i32) -> Result<Option<String>> {
        self.calculate(Target::Skip(skip), output)
    }

    fn calculate(&self, target: Target<'_>, output: &Path) -> Result<Option<String>> {
        let (mut cmd, input) = self.command(target, output)?;
        let errors = tempfile::tempfile()?;
        let stdout = matches!(target, Target::Skip(_))
            .then(tempfile::tempfile)
            .transpose()?;
        let out = match &stdout {
            Some(file) => Stdio::from(file.try_clone()?),
            None => Stdio::null(),
        };
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(out)
            .stderr(errors.try_clone()?)
            .spawn()?;
        let sent = InterruptiblePipe::new(child.stdin.take().unwrap(), checkpoint)
            .map(|mut pipe| pipe.write_all(input.as_bytes()))
            .map_err(Into::into);
        // Preserve the calculator's diagnostic if it rejects input and
        // closes stdin early. Check the write only after successful exit.
        let (sent, status) = finish_calculator(child, sent, Some(Duration::from_secs(120)))?;
        checkpoint()?;
        if !status.success() {
            let mut reason = read_error(errors)?;
            if reason.is_empty() {
                if let Some(stdout) = stdout {
                    reason = read_error(stdout)?
                }
                if reason.is_empty() {
                    reason = "Search failed.".into()
                }
            }
            return Ok(Some(reason));
        }
        sent?;
        Ok(None)
    }

    pub fn prepare(
        &self,
        scanner: &mut rng_terrain::Scanner,
        id: &str,
        finalize: impl FnOnce() -> bool,
    ) -> Result<Outcome> {
        let temp = tempfile::Builder::new().prefix("rng-row-").tempdir()?;
        let output = temp.path().join("component");
        if let Some(reason) = self.calculate(Target::Id(id), &output)? {
            if reason.contains("Shared detector export failed:")
                && PLACEMENT_ERRORS.iter().any(|s| reason.contains(s))
            {
                return Ok(Outcome::Rejected(reason));
            }
            return Err(reason.into());
        }
        self.prepare_component(scanner, id, &output, finalize)
    }

    fn prepare_component(
        &self,
        scanner: &mut rng_terrain::Scanner,
        id: &str,
        output: &Path,
        finalize: impl FnOnce() -> bool,
    ) -> Result<Outcome> {
        let shift = if self.mode == "Mob" {
            0
        } else {
            self.shifted_id(id)?.2
        };
        let plan = prepared_plan(output, shift)?;
        let source = output.join("rng-combined.schematic");
        let limit = self.number("max_clearance");
        let (clear, report) = self.clearance(scanner, &source, &plan, limit as u32)?;
        checkpoint()?;
        if !clear {
            return Ok(Outcome::Rejected(report));
        }
        let mode = self.mode.as_str();
        let mut header=format!("{mode} candidate ID: {id}\nSearch settings fingerprint: {}\nMaximum terrain clearance: {limit} blocks\n",self.token);
        if self.mode == "Mob" {
            header.push_str("Total farm production/hour not estimated. Conditional first-chunk output, when available, is listed in the plan. Base-generation terrain acceptance excludes population and live-world history.\n");
        } else {
            header.push_str(&format!("Requested search center: {}, {}; radius: {} regions\nOrdering: terrain-clear first, then limited excavation; horizontal distance within each group. Production unknown.\n",self.number("x"),self.number("z"),self.number("radius")));
        }
        let clearance = report
            .lines()
            .find_map(|l| l.strip_prefix("Terrain clearance blocks: "))
            .ok_or("Missing terrain clearance count")?
            .parse::<u32>()?;
        let mut plan = format!("{header}{report}\n\n{plan}");
        let mut target_count = None;
        if matches!(mode, "Iron" | "Gold") {
            self.check_population()?;
            if !(mode == "Gold" && self.values["exact"] == true) {
                let (count, report) = inventory::annotate(
                    scanner,
                    mode,
                    self.values["seed"].as_str().unwrap().parse()?,
                    &plan,
                )?;
                plan = report + &plan;
                target_count = Some(count);
            }
            if self.world_path().is_some() {
                target_count = None;
            } else if mode == "Gold" {
                plan=format!("Saved-world verification not requested. Seed-generated cleanup predictions and their unknowns follow below; no permanent replacement overlay is verified.\n\n{plan}");
            }
        }
        let marked = output.join("marked.schematic");
        rng_terrain::mark(&source, &report, &marked)?;
        let data = fs::read(marked)?;
        let saved_gold = self.world_path().is_some() && mode == "Gold";
        let (data, plan) = if let Some(path) = self.world_path() {
            saved::annotate(path, mode, &self.values, data, plan)?
        } else {
            (data, plan)
        };
        let selected = finalize();
        let overlay = selected && clearance > 0;
        let (data, plan, protected) = if overlay {
            let (marked, plan) = match &self.registered {
                Some(runtime) => {
                    rng_litematic::mark_registered_clearance(&runtime.tool, &data, &plan)?
                }
                None => rng_litematic::mark_clearance(&data, &plan)?,
            };
            (marked, plan, Some(data))
        } else {
            (data, plan, None)
        };
        let mut artifact = Artifact {
            data,
            plan,
            native: saved_gold || overlay,
            clearance,
        };
        if let Some(count) = target_count.filter(|_| selected) {
            self.attach_population(&mut artifact, protected.as_deref(), count)?;
        }
        Ok(Outcome::Accepted(artifact))
    }

    pub(super) fn attach_population(
        &self,
        artifact: &mut Artifact,
        protected: Option<&[u8]>,
        count: usize,
    ) -> Result<()> {
        use finite_inventory::{Build, StaticResult};
        if self.registered.is_none() && !self.population.installed() {
            let reason = finite_inventory::standalone_warning(count)?;
            artifact.plan = unavailable_report(&reason, &artifact.plan);
            return Ok(());
        }
        let build = Build {
            mode: &self.mode,
            values: &self.values,
            plan: &artifact.plan,
            artifact: &artifact.data,
            protected_schematic: protected,
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(190);
        let cancelled = || CANCEL.load(Ordering::Relaxed);
        let result = if let Some(runtime) = &self.registered {
            self.check_population()?;
            let (bytes, report) =
                runtime
                    .session
                    .borrow_mut()
                    .prepare(build, deadline, cancelled, |_| {})?;
            StaticResult::Prepared(bytes, report)
        } else {
            self.population
                .prepare(tool_dir(), build, deadline, cancelled)?
        };
        match result {
            StaticResult::Prepared(data, plan) => {
                // Marker-free preparation preserves the original bytes and format.
                artifact.native |= data != artifact.data;
                artifact.data = data;
                artifact.plan = plan;
            }
            StaticResult::Unavailable(reason) => {
                artifact.plan = unavailable_report(&reason, &artifact.plan)
            }
        }
        Ok(())
    }

    pub fn save(&self, id: &str, dir: &Path, artifact: Artifact) -> Result<()> {
        let mut event = self.write_artifact(dir, artifact)?;
        event["kind"] = json!("mobartifact");
        event["id"] = json!(id);
        event["directory"] = json!(dir);
        self.emit(event)
    }

    pub(super) fn save_result(&self, artifact: Artifact) -> Result<()> {
        let mut event = self.write_artifact(&self.output, artifact)?;
        event["kind"] = json!("result");
        send(event)
    }

    fn write_artifact(&self, dir: &Path, artifact: Artifact) -> Result<Value> {
        checkpoint()?;
        self.check_population()?;
        let name = if artifact.native {
            "rng-combined.litematic"
        } else {
            "rng-combined.schematic"
        };
        let parent = dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let staging = tempfile::tempdir_in(parent)?;
        let mut hashes = json!({});
        for (key, data) in [
            (name, artifact.data.as_slice()),
            ("rng-finder-plan.txt", artifact.plan.as_bytes()),
        ] {
            fs::write(staging.path().join(key), data)?;
            hashes[key] = json!(format!("{:x}", Sha256::digest(data)));
        }
        let mut event = protocol::summary(&artifact.plan);
        event["plan"] = json!(artifact.plan);
        event["expected_sha256"] = hashes;
        checkpoint()?;
        if dir.try_exists()? {
            return Err("Candidate output already exists.".into());
        }
        self.check_population()?;
        if let Some(runtime) = &self.registered {
            populated_plan::validate_artifact(&runtime.tool, staging.path())?;
            checkpoint()?;
            registered_audit::worker::publish(staging.path(), dir)?;
        } else {
            fs::rename(staging.path(), dir)?;
        }
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run only through check_registered_terrain_desktop.py in a disposable
    // sandbox. This component excludes the large controller, so the real
    // Slime scan and palette conversion can fit the client region limit.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires both pinned terrain installations and a partial component"]
    fn partial_slime_component() -> Result<()> {
        let tool = PathBuf::from(std::env::var("RNG_TEST_REGISTERED_TOOL")?).canonicalize()?;
        let scratch = registered_audit::worker::external_directory(&tool, Path::new("/mnt"))?;
        let evidence = scratch.join("evidence");
        let session = finite_inventory::Session::registered(&tool, &evidence)?;
        let ctx = Context {
            registered: Some(RegisteredTerrain {
                fingerprint: populated_plan::fingerprint(&tool)?,
                session: std::cell::RefCell::new(session),
                tool,
                evidence,
            }),
            population: Default::default(),
            mode: "Mob".into(),
            values: json!({"seed":"12345","mob":"slime","max_clearance":"1000"}),
            binary: PathBuf::new(),
            output: scratch.join("partial"),
            token: "partial-fixture".into(),
            batch: "partial".into(),
        };
        let mut scanner = ctx.scanner()?;
        let result =
            ctx.prepare_component(&mut scanner, "partial", &scratch.join("component"), || true)?;
        let artifact = match result {
            Outcome::Accepted(artifact) => artifact,
            Outcome::Rejected(reason) => return Err(reason.into()),
        };
        assert!(artifact.native && artifact.clearance > 0);
        let event = ctx.write_artifact(&ctx.output, artifact)?;
        fs::write(scratch.join("event.json"), serde_json::to_vec(&event)?)?;
        Ok(())
    }

    #[test]
    fn direct_and_batch_calculations_use_distinct_selectors() -> Result<()> {
        let mut ctx = Context {
            registered: None,
            population: Default::default(),
            mode: "Mob".into(),
            values: json!({"seed":"42","x":"0","z":"0","radius":"1","view":"10","mob":"witch","players_min":"1","players_max":"1","bound":"64"}),
            binary: "rng-finder".into(),
            output: "out".into(),
            token: String::new(),
            batch: String::new(),
        };
        for mode in ["Mob", "Iron", "Fortune", "Gold"] {
            ctx.mode = mode.into();
            ctx.values["successes"] = json!("1/3");
            let (cmd, stdin) = ctx.command(Target::Skip(7), Path::new("out"))?;
            let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
            assert!(args.ends_with(&["--skip-candidates", "7"]));
            assert!(!args.contains(&"--candidate-scan"));
            assert_eq!(!stdin.is_empty(), mode == "Mob");
            let (cmd, _) = ctx.command(Target::Scan, Path::new("-"))?;
            assert!(cmd.get_args().any(|s| s
                == if mode == "Mob" {
                    "--mob-scan"
                } else {
                    "--candidate-scan"
                }));
            let (cmd, _) = ctx.command(Target::Id("0:0:0"), Path::new("out"))?;
            assert!(!cmd
                .get_args()
                .any(|s| s == "--skip-candidates" || s == "--candidate-scan"));
        }
        Ok(())
    }

    #[test]
    fn writes_one_matching_plan_and_preserves_existing_output() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ctx = Context {
            registered: None,
            population: Default::default(),
            mode: "Fortune".into(),
            values: json!({}),
            binary: "rng-finder".into(),
            output: temp.path().join("output"),
            token: String::new(),
            batch: String::new(),
        };
        let artifact = |data: &[u8]| Artifact {
            data: data.to_vec(),
            plan: "Terrain candidate index: 7\n".to_owned(),
            native: false,
            clearance: 0,
        };
        let event = ctx.write_artifact(&ctx.output, artifact(b"first"))?;
        assert_eq!(event["index"], 7);
        for (name, digest) in event["expected_sha256"].as_object().unwrap() {
            let data = fs::read(ctx.output.join(name))?;
            assert_eq!(digest, &format!("{:x}", Sha256::digest(data)));
        }
        assert!(ctx
            .write_artifact(&ctx.output, artifact(b"second"))
            .is_err());
        assert_eq!(
            fs::read(ctx.output.join("rng-combined.schematic"))?,
            b"first"
        );
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        Ok(())
    }
}
