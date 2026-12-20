use serde::Deserialize;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

pub type ArtifactHashes = std::collections::BTreeMap<String, String>;

#[derive(Debug, Clone, Deserialize)]
pub struct Coordinate {
    pub label: String,
    pub xyz: [String; 3],
}
#[derive(Debug, Clone, Deserialize)]
pub struct MobRow {
    pub id: String,
    pub region: [i32; 2],
    pub bound: i32,
    pub player: [f64; 3],
    pub target: [i32; 3],
    pub distance_squared_quarters: i64,
    pub output_spawn_units: Option<u32>,
    #[serde(default)]
    pub clearance_blocks: u32,
    pub status: String,
    pub reason: String,
}
impl MobRow {
    pub fn key(&self) -> (bool,bool,std::cmp::Reverse<u32>,i64,i32,i32,i32,&str) {
        (self.clearance_blocks>0,self.output_spawn_units.is_none(),std::cmp::Reverse(self.output_spawn_units.unwrap_or(0)),self.distance_squared_quarters,self.region[0],self.region[1],self.bound,&self.id)
    }
}
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Event {
    Progress {
        stage: String,
    },
    Result {
        expected_sha256: Option<ArtifactHashes>,
        plan: String,
        coordinates: Vec<Coordinate>,
        region: Vec<String>,
        index: usize,
        requirements: Vec<String>,
    },
    World {
        path: String,
        seed: String,
    },
    Exported {
        paths: Vec<String>,
    },
    Error {
        message: String,
        field: Option<String>,
    },
    Batchstarted { batch: String, fingerprint: String },
    Mobcandidate { batch: String, fingerprint: String, candidate: MobRow },
    Batchprogress { batch: String, fingerprint: String, visited: usize, total: usize,
        found: usize, accepted: usize, rejected: usize, errors: usize, pending: usize, complete: bool },
    Batchdone { batch: String, fingerprint: String },
    Mobartifact { expected_sha256: Option<ArtifactHashes>, batch: String, fingerprint: String, id: String, directory: String, plan: String, coordinates: Vec<Coordinate>, requirements: Vec<String> },
    Cancelled,
}

pub(super) fn inspect_world() -> std::process::ExitCode {
    let result = (|| -> Result<Value, Box<dyn std::error::Error>> {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let request: Value = serde_json::from_str(&line)?;
        if request["action"] != "world" {
            return Err("Unknown desktop action.".into());
        }
        let path = request["path"].as_str().ok_or("Missing saved world path.")?;
        let (path, seed) = rng_world::inspect(Path::new(path))?;
        Ok(serde_json::json!({"kind":"world", "path":path, "seed":seed.to_string()}))
    })();
    match result {
        Ok(event) => {
            println!("{event}");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            println!("{}", serde_json::json!({"kind":"error","message":error.to_string(),"field":null,"batch":null}));
            std::process::ExitCode::FAILURE
        }
    }
}

mod export;

const REGISTERED_RUNTIME: &str = "Registered runtime profiles require their dedicated validators.";

pub(super) fn export_worker() -> std::process::ExitCode {
    export::serve(&tool_dir())
}

fn embedded(flag: &str) -> Result<Command, String> {
    let mut worker = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    worker.arg(flag);
    Ok(worker)
}

pub(super) fn worker_command(tool: &Path, request: &Value) -> Result<Command, String> {
    let action = request["action"].as_str();
    let populated_export = request.get("require_populated").is_some();
    // The desktop pins ordinary exports with expected_sha256. A missing
    // Witch snapshot must fail validation in the same worker that created it.
    let witch_export = action == Some("export")
        && request.get("expected_sha256").is_none()
        && !populated_export;
    let witch_calculation = matches!(
        action,
        Some("quad_schedule" | "arithmetic" | "quad_scene" | "quad_perimeter"
            | "quad_perimeter_search" | "advanced_witch")
    );
    if witch_calculation || witch_export {
        // Unit tests run inside the Rust test harness. Cargo also builds the
        // production executable alongside integration tests for worker dispatch.
        #[cfg(test)]
        {
            let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
            let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from)
                .unwrap_or_else(|| tool.join("desktop/target"));
            let mut worker = Command::new(target.join(profile).join("rng-finder-desktop"));
            worker.arg("--witch-worker");
            return Ok(worker);
        }
        #[cfg(not(test))]
        return embedded("--witch-worker");
    }
    match action {
        Some("world") => embedded("--world-worker"),
        Some("mob_batch" | "mob_prepare" | "search") => {
            if !matches!(
                request["mode"].as_str(),
                Some("Mob" | "Fortune" | "Iron" | "Gold")
            ) {
                return Err("Unknown desktop batch mode.".into());
            }
            if rng_batch::requires_runtime_validator(tool) {
                return Err(REGISTERED_RUNTIME.into());
            }
            if ["THREADSTONE_GENERATED_PROFILE", "THREADSTONE_GENERATED_BINDING"]
                .iter()
                .any(|key| std::env::var_os(key).is_some())
            {
                return Err(
                    "Generated runtime overrides are unavailable for standalone desktop requests."
                        .into(),
                );
            }
            embedded("--batch-worker")
        }
        Some("export") if populated_export => {
            if rng_batch::requires_runtime_validator(tool) {
                return Err(REGISTERED_RUNTIME.into());
            }
            embedded("--export-worker")
        }
        Some("export") => {
            if let Some(path) = std::env::var_os("RNG_EXPORT_WORKER") {
                if !Path::new(&path).is_absolute() {
                    return Err("RNG_EXPORT_WORKER must be an absolute executable path.".into());
                }
                return Ok(Command::new(path));
            }
            embedded("--export-worker")
        }
        _ => Err("Unknown desktop action.".into()),
    }
}

pub struct Worker {
    child: Child,
    input: ChildStdin,
    pub events: Receiver<Result<Event, String>>,
    completed: bool,
}
impl Worker {
    pub fn start(tool: &Path, request: Value) -> Result<Self, String> {
        Self::launch(tool, worker_command(tool, &request)?, request)
    }
    pub(super) fn launch(tool: &Path, mut command: Command, request: Value) -> Result<Self, String> {
        command
            .current_dir(tool)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("Could not start worker {:?}: {e}", command.get_program()))?;
        let output = child.stdout.take().unwrap();
        let errors = child.stderr.take().unwrap();
        let (sender, events) = mpsc::sync_channel(1024);
        let err_sender = sender.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(errors);
            // Drain stderr so a verbose child cannot stall; only retain the tail.
            let mut tail = Vec::new();
            let mut buffer = [0; 4096];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buffer[..n]);
                if tail.len() > 8192 {
                    tail.drain(..tail.len() - 8192);
                }
            }
            if !tail.is_empty() {
                let _ = err_sender.send(Err(String::from_utf8_lossy(&tail).into_owned()));
            }
        });
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let event = line.map_err(|e| e.to_string()).and_then(|s| {
                    serde_json::from_str(&s).map_err(|e| format!("Invalid worker response: {e}"))
                });
                if sender.send(event).is_err() {
                    break;
                }
            }
        });
        let input = child.stdin.take().unwrap();
        let mut worker = Self {
            input,
            child,
            events,
            completed: false,
        };
        worker.send(&request)?;
        Ok(worker)
    }
    pub fn send(&mut self, request: &Value) -> Result<(), String> {
        serde_json::to_writer(&mut self.input, request).map_err(|e|e.to_string())?;
        self.input.write_all(b"\n").and_then(|_|self.input.flush()).map_err(|e|e.to_string())
    }
    pub fn cancel(&mut self) {
        if self.completed { return; }
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGTERM);
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.kill();
        }
    }
    pub fn force_stop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.kill();
    }
    pub fn finished(&mut self) -> bool {
        self.completed = self.child.try_wait().ok().flatten().is_some();
        self.completed
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Allow the worker to roll back interrupted writes first.
        if !self.completed {
            self.cancel();
            for _ in 0..100 {
                if self.finished() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        // Reap descendants too; Linux is the currently supported desktop platform.
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn tool_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

pub fn arithmetic_request_for(root: &Path) -> PathBuf {
    root.join("tools/rng_finder/examples/arithmetic.json")
}

pub fn arithmetic_request() -> PathBuf {
    arithmetic_request_for(tool_dir().parent().unwrap().parent().unwrap())
}

#[cfg(test)]
mod routing_tests {
    use super::{worker_command, REGISTERED_RUNTIME};
    use serde_json::json;
    use std::fs;

    #[test]
    fn registered_profiles_keep_their_validators() {
        let tool = std::env::temp_dir().join(format!("rng-route-{}", std::process::id()));
        fs::create_dir(&tool).unwrap();
        for action in ["mob_batch", "mob_prepare", "search"] {
            for mode in ["Mob", "Fortune", "Iron", "Gold"] {
                let request = json!({"action":action,"mode":mode,"values":{"world":"fixture"}});
                let command = worker_command(&tool, &request).unwrap();
                assert_eq!(command.get_args().next(), Some("--batch-worker".as_ref()));
                let binding = tool.join("populated-dynamic-binding.json");
                fs::write(&binding, b"invalid").unwrap();
                assert_eq!(worker_command(&tool, &request).unwrap_err(), REGISTERED_RUNTIME);
                fs::remove_file(binding).unwrap();
            }
        }
        assert!(worker_command(&tool, &json!({"action":"mob_batch","mode":"Witch"})).is_err());
        fs::write(tool.join("populated-reference-binding.json"), b"invalid").unwrap();
        let export = json!({"action":"export","expected_sha256":{},"require_populated":true});
        let command = worker_command(&tool, &export).unwrap();
        assert_eq!(command.get_args().next(), Some("--export-worker".as_ref()));
        let request = json!({"action":"search","mode":"Gold"});
        let command = worker_command(&tool, &request).unwrap();
        assert_eq!(command.get_args().next(), Some("--batch-worker".as_ref()));
        fs::write(tool.join("generated-runtime-binding.json"), b"invalid").unwrap();
        for request in [request, export] {
            assert_eq!(worker_command(&tool, &request).unwrap_err(), REGISTERED_RUNTIME);
        }
        fs::remove_dir_all(tool).unwrap();
    }

    #[test]
    fn world_and_witch_actions_use_embedded_workers() {
        let tool = super::tool_dir();
        let world = worker_command(&tool, &json!({"action":"world"})).unwrap();
        assert_eq!(world.get_args().next(), Some("--world-worker".as_ref()));
        for action in [
            "quad_schedule",
            "arithmetic",
            "quad_scene",
            "quad_perimeter",
            "quad_perimeter_search",
            "advanced_witch",
            "export",
        ] {
            let command = worker_command(&tool, &json!({"action":action})).unwrap();
            assert_eq!(command.get_args().next(), Some("--witch-worker".as_ref()));
        }
    }
}
