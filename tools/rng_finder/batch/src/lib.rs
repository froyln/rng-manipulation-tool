//! Progressive candidate searches. Only the selected row retains its artifact.
mod candidate;
mod cleanup;
pub mod compact;
#[cfg(target_os = "linux")]
pub mod dynamic;
pub mod dynamic_output;
pub mod dynamic_profile;
#[cfg(target_os = "linux")]
mod evidence;
pub mod finite_inventory;
mod inventory;
pub use inventory::annotate as generated_inventory;
#[cfg(target_os = "linux")]
pub mod native_memory;
pub mod populated;
pub mod populated_plan;
pub mod preflight;
mod prepare;
mod protocol;
pub mod receipt;
pub mod receipt_result;
pub mod reference;
pub mod registered_audit;
pub mod runtime_receipt;
mod saved;
mod search;
pub mod seed_cleanup;
pub mod side_effects;
mod slime;
pub mod snapshot;
pub mod trace;
pub mod typed_storage;
pub mod typed_trace;
use candidate::{Candidate, Rank, ScanEvent, Status};
use prepare::Outcome;
use rng_finder::InterruptiblePipe;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    fs,
    io::{self, BufRead, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Selection = Arc<Mutex<Option<String>>>;
static CANCEL: AtomicBool = AtomicBool::new(false);
extern "C" fn cancel(_: libc::c_int) {
    CANCEL.store(true, Ordering::Relaxed)
}
fn checkpoint() -> Result<()> {
    if CANCEL.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    Ok(())
}
fn send(event: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &event)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

// Reap the calculator before its caller drops the private output directory.
// Enumeration has no wall-clock limit, but cancellation still interrupts it.
fn finish_calculator<T>(
    mut child: std::process::Child,
    result: Result<T>,
    timeout: Option<Duration>,
) -> Result<(T, std::process::ExitStatus)> {
    let start = std::time::Instant::now();
    let outcome = result.and_then(|value| loop {
        checkpoint()?;
        let mut wait = Duration::from_millis(50);
        if let Some(limit) = timeout {
            let remaining = limit.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err("Candidate calculation exceeded 120 seconds.".into());
            }
            wait = wait.min(remaining);
        }
        if let Some(status) = child.wait_timeout(wait)? {
            return Ok((value, status));
        }
    });
    if outcome.is_err() {
        let _ = child.kill();
        child.wait()?;
    }
    outcome
}

fn read_error(mut file: fs::File) -> Result<String> {
    file.rewind()?;
    let mut message = String::new();
    file.read_to_string(&mut message)?;
    Ok(message.trim().to_owned())
}

struct RegisteredTerrain {
    tool: PathBuf,
    evidence: PathBuf,
    fingerprint: String,
    session: std::cell::RefCell<finite_inventory::Session>,
}

struct Context {
    registered: Option<RegisteredTerrain>,
    population: finite_inventory::StaticProfile,
    mode: String,
    values: Value,
    token: String,
    batch: String,
    output: PathBuf,
    binary: PathBuf,
}
impl Context {
    fn scanner(&self) -> Result<rng_terrain::Scanner> {
        match &self.registered {
            Some(runtime) => {
                rng_terrain::Scanner::registered(&runtime.tool, &runtime.evidence, checkpoint)
            }
            None => Ok(rng_terrain::Scanner::with_checkpoint(checkpoint)),
        }
    }

    fn check_population(&self) -> Result<()> {
        self.population.check(tool_dir())?;
        if let Some(runtime) = &self.registered {
            if !runtime.tool.join("runtime-bindings.json").is_file()
                || populated_plan::fingerprint(&runtime.tool)? != runtime.fingerprint
            {
                return Err("Registered population profile changed during search.".into());
            }
        }
        Ok(())
    }

    fn number(&self, k: &str) -> i32 {
        self.values[k]
            .as_str()
            .expect("validated input")
            .parse()
            .expect("validated number")
    }
    fn emit(&self, mut item: Value) -> Result<()> {
        checkpoint()?;
        item["batch"] = json!(self.batch);
        item["fingerprint"] = json!(self.token);
        send(item)
    }
    fn controls(&self) -> Selection {
        let selected = Selection::default();
        let latest = selected.clone();
        let (batch, token) = (self.batch.clone(), self.token.clone());
        thread::spawn(move || {
            for line in io::stdin()
                .lock()
                .lines()
                .map_while(std::result::Result::ok)
            {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if value["batch"] == batch && value["fingerprint"] == token {
                    *latest.lock().unwrap() = value["id"].as_str().map(str::to_owned);
                }
            }
        });
        selected
    }
}

struct Batch<'a> {
    ctx: &'a Context,
    records: HashMap<String, Candidate>,
    pending: BinaryHeap<Reverse<Rank>>,
    counts: Value,
}
impl<'a> Batch<'a> {
    fn new(ctx: &'a Context) -> Self {
        let radius = ctx.number("radius");
        Self {
            ctx,
            records: HashMap::new(),
            pending: BinaryHeap::new(),
            counts: json!({"visited":0,"total":1+2*radius*(radius+1),"found":0,"accepted":0,"rejected":0,"errors":0,"pending":0}),
        }
    }
    fn count(&mut self, key: &str, delta: i64) {
        self.counts[key] = json!(self.counts[key].as_i64().unwrap() + delta);
    }
    fn progress(&self, complete: bool) -> Result<()> {
        let mut event = self.counts.clone();
        event["kind"] = json!("batchprogress");
        event["complete"] = json!(complete);
        self.ctx.emit(event)
    }
    fn add(&mut self, row: Candidate) -> Result<()> {
        let key = row.rank();
        self.ctx
            .emit(json!({"kind":"mobcandidate","candidate":row}))?;
        self.records.insert(key.id.clone(), row);
        self.pending.push(Reverse(key));
        self.count("found", 1);
        self.count("pending", 1);
        Ok(())
    }
    fn enumerate(&mut self) -> Result<()> {
        let (mut cmd, _) = self.ctx.command(prepare::Target::Scan, Path::new("-"))?;
        let errors = tempfile::tempfile()?;
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(errors.try_clone()?)
            .spawn()?;
        let result = (|| -> Result<bool> {
            let mut complete = false;
            let output = InterruptiblePipe::new(child.stdout.take().unwrap(), checkpoint)?;
            for line in BufReader::new(output).lines() {
                checkpoint()?;
                let event = serde_json::from_str(&line?)?;
                match event {
                    ScanEvent::Candidate(row) if self.ctx.mode == "Mob" => self.add(row)?,
                    ScanEvent::Candidate(row) => {
                        for shift in (0..=self.ctx.max_shift()).step_by(32) {
                            self.add(row.shifted(shift))?;
                        }
                    }
                    ScanEvent::Enumeration { visited } | ScanEvent::Enumerated { visited } => {
                        self.counts["visited"] = json!(visited);
                        complete = matches!(event, ScanEvent::Enumerated { .. });
                        self.progress(false)?;
                    }
                }
            }
            Ok(complete)
        })();
        let (complete, status) = finish_calculator(child, result, None)?;
        if !complete || !status.success() {
            let reason = read_error(errors)?;
            return Err(if reason.is_empty() {
                "Mob enumeration stopped before completion.".into()
            } else {
                reason.into()
            });
        }
        Ok(())
    }

    fn run(mut self) -> Result<()> {
        let controls = self.ctx.controls();
        self.enumerate()?;
        let mut scanner = self.ctx.scanner()?;
        let mut selected = self.pending.peek().map(|r| r.0.id.clone());
        let mut prepared = None;
        let mut previous = None;
        let mut serial = 0;
        loop {
            checkpoint()?;
            let requested = || {
                controls
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|id| self.records.contains_key(id))
            };
            if let Some(id) = requested() {
                selected = Some(id)
            }
            let active = selected.as_ref().filter(|id| {
                prepared.as_ref() != Some(*id)
                    && matches!(
                        self.records[*id].status,
                        Status::Unchecked | Status::Accepted
                    )
            });
            let id = if let Some(id) = active {
                id.clone()
            } else {
                let Some(Reverse(next)) = self.pending.pop() else {
                    break;
                };
                if self.records[&next.id].status != Status::Unchecked {
                    continue;
                }
                next.id
            };
            let mut row = self.records[&id].clone();
            let was_pending = row.status == Status::Unchecked;
            if !was_pending {
                self.count("accepted", -1)
            }
            row.status = Status::Checking;
            self.ctx
                .emit(json!({"kind":"mobcandidate","candidate":row}))?;
            let mut finalized = false;
            let result = self.ctx.prepare(&mut scanner, &id, || {
                if let Some(latest) = controls
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|s| self.records.contains_key(s))
                {
                    selected = Some(latest);
                }
                finalized = matches!(self.ctx.mode.as_str(), "Mob" | "Fortune")
                    || selected.as_ref() == Some(&id);
                finalized
            });
            checkpoint()?;
            let artifact = match result {
                Ok(Outcome::Accepted(artifact)) => {
                    let n = artifact.clearance;
                    row.clearance_blocks = Some(n);
                    let mut reason = if n > 0 {
                        format!("Requires clearing {n} generated terrain blocks; ranked below terrain-clear placements.")
                    } else {
                        "No scanned terrain clearance required (base generation).".into()
                    };
                    reason.push_str(if self.ctx.mode == "Mob" {
                        " Output is conditional; total farm production/hour is unknown."
                    } else {
                        " Production is unknown; ordering uses horizontal distance."
                    });
                    if artifact.plan.contains("Generated cleanup: INCOMPLETE") {
                        reason.push_str(" Cleanup is incomplete: review predicted removals and decoration/history unknowns. This is not construction readiness.");
                    }
                    row.status = Status::Accepted;
                    row.reason = reason;
                    self.count("accepted", 1);
                    Some(artifact)
                }
                Ok(Outcome::Rejected(reason)) => {
                    row.status = Status::Rejected;
                    row.reason = reason;
                    self.count("rejected", 1);
                    None
                }
                Err(e) => {
                    row.status = Status::Error;
                    row.reason = e.to_string();
                    self.count("errors", 1);
                    None
                }
            };
            self.ctx
                .emit(json!({"kind":"mobcandidate","candidate":row}))?;
            self.records.insert(id.clone(), row);
            if let Some(artifact) = artifact {
                if let Some(latest) = controls
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|s| self.records.contains_key(s))
                {
                    selected = Some(latest)
                }
                if finalized && selected.as_ref() == Some(&id) {
                    serial += 1;
                    let directory = self.ctx.output.join(format!("selected-{serial}"));
                    fs::create_dir_all(&self.ctx.output)?;
                    self.ctx.save(&id, &directory, artifact)?;
                    if let Some(old) = previous.replace(directory) {
                        fs::remove_dir_all(old)?
                    }
                    prepared = Some(id);
                }
            }
            if was_pending {
                self.count("pending", -1)
            }
            self.progress(false)?;
        }
        self.progress(true)?;
        self.counts["kind"] = json!("batchdone");
        self.ctx.emit(self.counts)
    }
}

fn binding_present(tool: &Path, name: &str) -> bool {
    !matches!(tool.join(name).symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

pub fn has_registration(tool: &Path) -> bool {
    binding_present(tool, "populated-reference-binding.json") || requires_runtime_validator(tool)
}

/// A sealed static snapshot can be read without starting a registered runtime.
/// Every other registration, including an unreadable one, keeps its own validator.
pub fn requires_runtime_validator(tool: &Path) -> bool {
    if rng_java_runtime::profiles::require_standalone(tool).is_err() {
        return true;
    }
    [
        "populated-dynamic-binding.json",
        "populated-farm-runtime-binding.json",
        "populated-context-runtime-binding.json",
        "generated-runtime-binding.json",
        "generated-runtime-current-binding.json",
    ]
    .iter()
    .any(|file| binding_present(tool, file))
}

fn tool_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn check_binary(tool: &Path, binary: &Path) -> Result<()> {
    if !binary.is_file() {
        return Err("Build the Rust finder first; see the README for the build command.".into());
    }
    let built = binary.metadata()?.modified()?;
    let mut inputs = [
        "world/Cargo.toml",
        "Cargo.toml",
        "Cargo.lock",
        "reference/command-tile-tick-grid-1.12.schematic",
        "reference/bullet-hopper-grid.schematic",
        "reference/xcom-shared-detector-grid.schematic",
        "reference/command-autosave-detector-1.12.schematic",
    ]
    .map(|name| tool.join(name))
    .to_vec();
    let mut dirs = vec![tool.join("src"), tool.join("world/src")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                dirs.push(entry.path());
            } else if entry.path().extension().is_some_and(|ext| ext == "rs") {
                inputs.push(entry.path());
            }
        }
    }
    for input in inputs {
        if input.metadata()?.modified()? > built {
            return Err(
                "The Rust finder is out of date. Rebuild it using the command in the README."
                    .into(),
            );
        }
    }
    Ok(())
}

fn run(r: &Value, registered: Option<(&Path, &Path)>) -> Result<std::process::ExitCode> {
    let mode = r["mode"].as_str().unwrap_or("Mob");
    let values = match protocol::validate(mode, &r["values"]) {
        Ok(v) => v,
        Err((field, message)) => {
            send(json!({"kind":"error","batch":r["batch"],"field":field,"message":message}))?;
            return Ok(std::process::ExitCode::FAILURE);
        }
    };
    let tool = tool_dir();
    let population = finite_inventory::StaticProfile::load(tool)?;
    let binary = tool.join("target/release/rng-finder");
    let direct = r["action"] == "search";
    let mut output = PathBuf::from(r["output"].as_str().ok_or("Missing output")?);
    let registered = if let Some((tool, evidence)) = registered {
        #[cfg(not(target_os = "linux"))]
        return Err("Registered terrain requires Linux.".into());
        #[cfg(target_os = "linux")]
        {
            if !matches!(mode, "Mob" | "Gold" | "Iron")
                || values["world"].as_str().is_some_and(|v| !v.is_empty())
            {
                return Err(
                    "Registered terrain requires a seed-only Mob, Iron or Gold request.".into(),
                );
            }
            let tool = tool.canonicalize()?;
            let outside = |dir: &Path| registered_audit::worker::external_directory(&tool, dir);
            outside(&std::env::temp_dir())?;
            let evidence = outside(evidence)?;
            let parent = outside(output.parent().ok_or("Missing candidate output parent")?)?;
            output = parent.join(output.file_name().ok_or("Missing candidate output name")?);
            if output.is_symlink() || output.try_exists()? {
                return Err("Candidate output already exists.".into());
            }
            let session = finite_inventory::Session::registered(&tool, &evidence)?;
            let fingerprint = populated_plan::fingerprint(&tool)?;
            Some(RegisteredTerrain {
                tool,
                evidence,
                fingerprint,
                session: std::cell::RefCell::new(session),
            })
        }
    } else {
        None
    };
    let ctx = Context {
        population,
        mode: mode.into(),
        token: if direct {
            String::new()
        } else {
            protocol::fingerprint_for(
                mode,
                &values,
                registered.as_ref().map(|r| r.fingerprint.as_str()),
            )?
        },
        registered,
        values,
        binary,
        batch: if direct {
            String::new()
        } else {
            r["batch"].as_str().ok_or("Missing batch")?.into()
        },
        output,
    };
    ctx.check_population()?;
    if direct {
        send(json!({"kind":"progress","stage":"Calculating candidate…"}))?;
        check_binary(tool, &ctx.binary)?;
        ctx.search()?;
        return Ok(std::process::ExitCode::SUCCESS);
    }
    let batch = match r["action"].as_str() {
        Some("mob_batch") => {
            ctx.emit(json!({"kind":"batchstarted"}))?;
            true
        }
        Some("mob_prepare") if r["fingerprint"] != ctx.token => {
            return Err("Search settings no longer match this batch.".into())
        }
        Some("mob_prepare") => false,
        _ => return Err("Unknown desktop action.".into()),
    };
    if matches!(mode, "Iron" | "Gold") {
        if let Err((field, message)) = protocol::validate_cleanup(&ctx.values) {
            send(json!({"kind":"error","batch":ctx.batch,"field":field,"message":message}))?;
            return Ok(std::process::ExitCode::FAILURE);
        }
    }
    if batch {
        if let Some(path) = ctx.world_path() {
            rng_world::SavedWorld::open(path)?;
        }
    }
    check_binary(tool, &ctx.binary)?;
    if batch {
        Batch::new(&ctx).run()?;
    } else {
        let id = r["id"].as_str().ok_or("Missing candidate ID")?;
        match ctx.prepare(&mut ctx.scanner()?, id, || true)? {
            Outcome::Rejected(reason) => Err(reason.into()),
            Outcome::Accepted(artifact) => ctx.save(id, &ctx.output, artifact),
        }?;
    }
    Ok(std::process::ExitCode::SUCCESS)
}

pub fn serve() -> std::process::ExitCode {
    serve_with(None)
}

pub fn serve_registered(tool: &Path, evidence: &Path) -> std::process::ExitCode {
    serve_with(Some((tool, evidence)))
}

fn serve_with(registered: Option<(&Path, &Path)>) -> std::process::ExitCode {
    // SAFETY: the signal handler only sets an atomic flag. The desktop signals the entire group.
    unsafe {
        libc::signal(libc::SIGTERM, cancel as *const () as libc::sighandler_t);
    }
    let mut line = String::new();
    let mut request = Value::Null;
    let result = (|| -> Result<std::process::ExitCode> {
        io::stdin().read_line(&mut line)?;
        request = serde_json::from_str(&line)?;
        rng_java_runtime::with_checkpoint(checkpoint, || run(&request, registered))
    })();
    let error = match result {
        Ok(code) => return code,
        Err(e) => e,
    };
    if CANCEL.load(Ordering::Relaxed) {
        let _ = send(json!({"kind":"cancelled","batch":request["batch"]}));
    } else {
        let field = error
            .downcast_ref::<search::InputError>()
            .and_then(|e| e.field.as_deref());
        let _ = send(
            json!({"kind":"error","message":error.to_string(),"field":field,"batch":request["batch"]}),
        );
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod registration_tests {
    #[test]
    fn bindings_preserve_registered_execution() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            let link = dir.path().join("runtime-bindings.json");
            std::os::unix::fs::symlink("missing", &link).unwrap();
            assert!(super::has_registration(dir.path()));
            std::fs::remove_file(link).unwrap();
        }
        assert!(!super::has_registration(dir.path()));
        let locator = dir.path().join("populated-reference-binding.json");
        std::fs::write(&locator, b"{}").unwrap();
        assert!(super::has_registration(dir.path()));
        assert!(!super::requires_runtime_validator(dir.path()));
        assert!(super::populated::registration(dir.path()).is_err());
        for name in [
            "runtime-bindings.json",
            "populated-dynamic-binding.json",
            "generated-runtime-binding.json",
            "generated-runtime-current-binding.json",
            "populated-farm-runtime-binding.json",
            "populated-context-runtime-binding.json",
        ] {
            let binding = dir.path().join(name);
            std::fs::write(&binding, b"{}").unwrap();
            assert!(super::requires_runtime_validator(dir.path()));
            std::fs::remove_file(binding).unwrap();
        }
    }
}
