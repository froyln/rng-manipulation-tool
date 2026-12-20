//! Drive the registered spawning cursor one query at a time.
use super::*;
use crate::queries::{Geometry, Queries};
use rng_finder::InterruptiblePipe;
use std::{
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;
const LIMIT: usize = 4 * 1024 * 1024;
pub fn identity() -> Result<(Value, String)> {
    identity_at(tool_dir())
}

pub(crate) fn identity_at(tool: &Path) -> Result<(Value, String)> {
    let root = tool.parent().unwrap().parent().unwrap();
    let raw = read_registered(&tool.join("target/pass.json"), "Pass registration missing")?;
    let record = arithmetic::read_json(&raw)?;
    if record["schema"] != "standalone-local-build-v1" {
        return Err("Unsupported pass registration.".into());
    }
    let files = record["files"]
        .as_object()
        .ok_or("Missing local build files")?;
    for (name, expected) in files {
        checkpoint()?;
        if digest(read_registered(
            &root.join(name),
            "Registered pass input missing",
        )?) != *expected
        {
            return Err("Experimental pass implementation changed; restore its registered version or review a new registration.".into());
        }
    }
    Ok((record, digest(raw)))
}

pub fn read_request(path: &Path) -> Result<(Value, Value)> {
    let alias = if let Ok(relative) = path.strip_prefix("~") {
        PathBuf::from(std::env::var_os("HOME").ok_or("Missing home directory")?).join(relative)
    } else {
        std::env::current_dir()?.join(path)
    };
    let resolved = alias.canonicalize()?;
    let mut raw = Vec::new();
    fs::File::open(&resolved)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut raw)?;
    if raw.len() > LIMIT {
        return Err("Perimeter request size limit4MiB.".into());
    }
    let request = arithmetic::read_json(&raw).map_err(|e| {
        e.to_string()
            .replace("duplicate JSON key:", "Duplicate scene key:")
            .replace("nonfinite JSON:", "Nonfinite scene number:")
    })?;
    Ok((
        json!({"request_path":alias,"resolved_path":resolved,"request_sha256":digest(raw)}),
        request,
    ))
}

pub fn validate_source(binding: &Value) -> Result<()> {
    let path = Path::new(
        binding["request_path"]
            .as_str()
            .ok_or("Missing request path")?,
    );
    if read_request(path)?.0 != *binding {
        return Err("Perimeter request changed. Run again before export.".into());
    }
    Ok(())
}

pub struct RegisteredPass<'a> {
    pub pin: &'a str,
    pub record: &'a Value,
    pub advanced_pin: Option<&'a str>,
    pub tool: &'a Path,
}

impl RegisteredPass<'_> {
    // Read a bounded snapshot so replacing the staged file after verification
    // cannot change the executable passed to Command.
    fn staged(&self, name: &str, expected: &Value) -> Result<Option<Vec<u8>>> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let Some(dir) = std::env::var_os("RNG_REGISTERED_ENGINE_DIR") else {
            return Ok(None);
        };
        let dir = PathBuf::from(dir);
        let root = self.tool.canonicalize()?;
        let checkout = root.ancestors().nth(2).ok_or("Missing registered root")?;
        if !dir.is_absolute() || dir.canonicalize()? != dir || dir.starts_with(checkout) {
            return Err(
                "Use an absolute, resolved engine directory outside the registered checkout."
                    .into(),
            );
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(name))
            .map_err(|e| format!("Cannot open staged {name}: {e}"))?;
        let info = file.metadata()?;
        const MAX: u64 = 64 * 1024 * 1024;
        if !info.is_file() || info.mode() & 0o111 == 0 || info.len() > MAX {
            return Err(format!("Invalid staged executable {name}.").into());
        }
        let mut bytes = Vec::new();
        file.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX || digest(&bytes) != *expected {
            return Err(format!("Staged {name} differs from registered engine.").into());
        }
        Ok(Some(bytes))
    }

    pub fn verify_reset(&self, local: &Value) -> Result<()> {
        let reset = self.record["reset_engine"]
            .as_str()
            .ok_or("Missing registered reset engine")?;
        if self
            .staged("quad_schedule", &self.record["files"][reset])?
            .is_some()
        {
            return Ok(());
        }
        let local_reset = local["reset_engine"]
            .as_str()
            .ok_or("Missing local reset engine")?;
        if !local["files"][local_reset].is_string()
            || local["files"][local_reset] != self.record["files"][reset]
        {
            return Err("Local reset engine differs from registered schedule.".into());
        }
        Ok(())
    }
    pub(crate) fn verify_cursor(&self, local: &Value) -> Result<Option<Vec<u8>>> {
        let (key, path) = if self.advanced_pin.is_some() {
            (
                "advanced_engine",
                "tools/rng_finder/target/debug/examples/advanced_pass",
            )
        } else {
            ("engine", "tools/rng_finder/target/debug/examples/quad_pass")
        };
        let engine = self.record[key]
            .as_str()
            .ok_or("Missing registered cursor")?;
        let local_engine = local[key].as_str().ok_or("Missing local cursor")?;
        if local_engine != path {
            return Err("Unexpected local cursor path.".into());
        }
        let expected = &self.record["files"][engine];
        let staged = self.staged(path.rsplit('/').next().unwrap(), expected)?;
        if staged.is_none() && (!expected.is_string() || local["files"][local_engine] != *expected)
        {
            return Err("Local pass engine differs from registered cursor.".into());
        }
        Ok(staged)
    }
    pub(crate) fn verify_policy(&self, local: &Value, policy: Option<&str>) -> Result<()> {
        match policy {
            Some("pinned_jdk8u514") => {
                return Err("Unsupported registered StrictMath policy.".into())
            }
            Some("pinned_jdk8") => {
                for (source, target) in [
                    (
                        "tools/rng_finder/StrictGaussian.java",
                        "tools/rng_finder/StrictGaussian.java",
                    ),
                    (
                        "research/multiple-witch/ref02-native-profile.json",
                        "tools/rng_finder/examples/ref02-native-profile.json",
                    ),
                ] {
                    if !self.record["files"][source].is_string()
                        || self.record["files"][source] != local["files"][target]
                    {
                        return Err("Registered Gaussian inputs differ from local files.".into());
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn calculate(
    scene: &Value,
    geometry: Option<&mut impl Geometry>,
    advanced: bool,
    progress: bool,
    registered: Option<&RegisteredPass>,
) -> Result<Value> {
    let mut events = Vec::new();
    let mut result =
        calculate_with_events(scene, geometry, advanced, progress, registered, |event| {
            events.push(event)
        })?;
    result["events"] = Value::Array(events);
    Ok(result)
}

pub(crate) fn calculate_with_events(
    scene: &Value,
    geometry: Option<&mut impl Geometry>,
    advanced: bool,
    progress: bool,
    registered: Option<&RegisteredPass>,
    mut record_event: impl FnMut(Value),
) -> Result<Value> {
    scene_validate::validate(scene)?;
    if dumps(scene, false, false).len() > LIMIT {
        return Err("Scene size limit4MiB.".into());
    }
    let (record, registration) = identity()?;
    let staged = if let Some(profile) = registered {
        if advanced != profile.advanced_pin.is_some() {
            return Err("Registered cursor selection mismatch.".into());
        }
        profile.verify_policy(&record, scene["entity_policy"]["strict_math"].as_str())?;
        profile.verify_cursor(&record)?
    } else {
        None
    };
    let engine = record[if advanced {
        "advanced_engine"
    } else {
        "engine"
    }]
    .as_str()
    .ok_or("Missing pass engine")?;
    if record["files"].get(engine).is_none() {
        return Err("Unregistered pass engine.".into());
    }
    let mut queries = Queries::new(scene);
    let mut geometry = geometry;
    let engine = tool_dir().parent().unwrap().parent().unwrap().join(engine);
    let snapshot;
    let engine = if let Some(bytes) = staged {
        use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
        // Anonymous storage leaves no executable behind after a hard cancel.
        // Reopen read-only and close the writer before exec to avoid ETXTBSY.
        let mut file = tempfile::tempfile_in(tool_dir().join("target"))?;
        file.write_all(&bytes)?;
        file.set_permissions(fs::Permissions::from_mode(0o700))?;
        snapshot = fs::File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        drop(file);
        PathBuf::from(format!("/proc/self/fd/{}", snapshot.as_raw_fd()))
    } else {
        engine
    };
    let mut child = Command::new(&engine)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| engine_startup_error(&engine, error))?;
    let outcome = (|| -> Result<_> {
        let mut input = InterruptiblePipe::new(child.stdin.take().unwrap(), checkpoint)?;
        let chunks = scene["chunks"].as_array().ok_or("Missing scene chunks")?;
        writeln!(
            input,
            "{} {} {} {}",
            scene["world_state"].as_str().ok_or("Missing world state")?,
            scene["global_state"]
                .as_str()
                .ok_or("Missing global state")?,
            scene["difficulty"].as_str().ok_or("Missing difficulty")?,
            chunks.len()
        )?;
        for chunk in chunks {
            writeln!(input, "{} {}", chunk[0], chunk[1])?;
        }
        let mut recorded = 0usize;
        let mut reader = BufReader::new(InterruptiblePipe::new(
            child.stdout.take().unwrap(),
            checkpoint,
        )?);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            checkpoint()?;
            let event: Value = serde_json::from_str(&line)?;
            match event["kind"].as_str() {
                Some("query") => {
                    let reply = match geometry.as_deref_mut() {
                        Some(g) => queries.answer_with(&event, g)?,
                        None => queries.answer(&event)?,
                    };
                    writeln!(input, "{reply}")?;
                }
                Some("done") => return Ok(event),
                _ => {
                    if event["kind"] == "subclass" {
                        queries.subclass(&event);
                    }
                    record_event(event);
                    recorded += 1;
                    if progress && recorded.is_multiple_of(1000) {
                        emit(
                            json!({"kind":"progress","stage":format!("Experimental scene cursor: {} recorded boundaries/consumers; no birth forecast.",recorded)}),
                        )?;
                    }
                }
            }
        }
        Err("Experimental pass engine failed: ".into())
    })();
    let completed = outcome.and_then(|result| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            checkpoint()?;
            if let Some(status) = child.wait_timeout(Duration::from_millis(50))? {
                if status.success() {
                    return Ok(result);
                }
                break;
            }
        }
        Err("Experimental pass engine failed: ".into())
    });
    if completed.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let done = completed?;
    if identity()?.1 != registration {
        return Err("Pass registration changed during calculation.".into());
    }
    let registration = registered.map_or(registration.as_str(), |profile| profile.pin);
    // Advanced runs keep the declared scene separate from derived height queries.
    let scene = if advanced { scene } else { &queries.scene };
    let result = json!({
        "schema":"quad-pass-prefix-v1","interpretation":scene["interpretation"],"scene_domain":scene["scene_domain"],
        "scene_profile":scene,"declared_chunks":scene["chunks"],"scope":"Explicit supplied order/prefix only; eligible-set reconstruction not performed",
        "profile_sha256":digest(dumps(scene,true,false)),"registration_sha256":registration,
        "status":done["status"],"unavailable_reason":done["reason"],"world_state":done["world"],"global_state":done["global"],
        "entity_states":done["entity_states"],"prefix_admissions":done["prefix_admissions"],"prefix_insertions":done["prefix_insertions"],
        "prefix_native_return_accumulator":done["prefix_native_return_accumulator"],"inserted_entities":queries.inserted,
        "boundary":"Supplied scene/order prefix only; counters distinguish admission, insertion and native return accumulator. No full four-hut score; oracle replay is not prospective prediction."
    });
    Ok(result)
}

pub fn save(
    output: &Path,
    result: &Value,
    plan: String,
    requirements: Value,
    binding: Option<&Value>,
) -> Result<Value> {
    save_with_identity(output, result, plan, requirements, binding, None)
}

pub fn save_with_identity(
    output: &Path,
    result: &Value,
    plan: String,
    requirements: Value,
    binding: Option<&Value>,
    advanced_pin: Option<&str>,
) -> Result<Value> {
    if let Some(b) = binding {
        validate_source(b)?;
    }
    let raw = dumps(result, true, false) + "\n";
    let hashes = json!({"pass-result.json":digest(&raw),"pass-result.txt":digest(&plan)});
    let mut snapshot = json!({"registration_sha256":result["registration_sha256"]});
    let advanced = result.get("advanced_registration_sha256");
    if let Some(hash) = advanced {
        if raw.len() > 16 * 1024 * 1024 {
            return Err(
                "Comparison exceeds 16MiB result limit; reduce trajectories/chunks.".into(),
            );
        }
        snapshot["advanced_registration_sha256"] = hash.clone();
    }
    if result["schema"] == "quad-perimeter-candidates-v1" || advanced.is_some() {
        snapshot["request_binding"] = binding.ok_or("Missing request binding")?.clone();
        snapshot["outputs"] = hashes;
    } else {
        snapshot["outputs"] = hashes;
        if let Some(b) = binding {
            snapshot["request_binding"] = b.clone();
        }
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    fs::write(staging.path().join("pass-result.json"), raw)?;
    fs::write(staging.path().join("pass-result.txt"), &plan)?;
    fs::write(
        staging.path().join("pass-snapshot.json"),
        dumps(&snapshot, binding.is_none(), false),
    )?;
    if let Some(hash) = advanced {
        fs::write(
            staging.path().join("advanced-snapshot.json"),
            dumps(&json!({"registration_sha256":hash}), false, false),
        )?;
    }
    if let Some(b) = binding {
        validate_source(b)?;
    }
    if let Some(pin) = advanced_pin {
        advanced::validate_report(&advanced::read_result(staging.path())?, pin, true)?;
    } else if advanced.is_some() {
        advanced::validate_snapshot(staging.path(), &advanced::read_result(staging.path())?)?;
    }
    checkpoint()?;
    if output.try_exists()? {
        return Err("Pass output already exists.".into());
    }
    fs::rename(staging.path(), output)?;
    Ok(
        json!({"kind":"result","plan":plan,"coordinates":[],"region":[],"index":0,"requirements":requirements}),
    )
}
pub fn run(scene: &Value, output: &Path, registered: Option<&RegisteredPass>) -> Result<Value> {
    let result = calculate(
        scene,
        None::<&mut perimeter::Perimeter>,
        false,
        true,
        registered,
    )?;
    let plan = format!(
        "Experimental explicit scene — {}\n{}\n",
        result["interpretation"].as_str().unwrap_or_default(),
        dumps(&result, true, true)
    );
    save(output, &result, plan, json!([result["boundary"]]), None)
}
