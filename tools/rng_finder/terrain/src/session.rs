use super::{geometry::Region, Point, Result};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;

pub struct Session {
    child: Child,
    checkpoint: Option<fn() -> Result<()>>,
    errors: File,
    done: mpsc::Receiver<bool>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Session {
    pub fn start(checkpoint: Option<fn() -> Result<()>>) -> Result<Self> {
        let cp = rng_java_runtime::prepare("TerrainScan")?;
        let errors = tempfile::tempfile()?;
        let mut child = Command::new("java")
            .args(["-cp", &cp, "TerrainScan", "--session"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(errors.try_clone()?)
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let (tx, done) = mpsc::channel();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if line.contains("RNG_TERRAIN_DONE_")
                    && tx
                        .send(line.trim_end().ends_with("RNG_TERRAIN_DONE_OK"))
                        .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            checkpoint,
            errors,
            done,
            reader: Some(reader),
        })
    }

    pub fn scan(&mut self, region: &Region, max: u32) -> Result<Vec<u8>> {
        let dir = tempfile::Builder::new().prefix("rng-terrain-").tempdir()?;
        let request = rng_java_runtime::generated::clearance_request(
            dir.path(),
            region.seed,
            &region.points,
            &region.slime_targets,
            max,
            "result.bin",
        )?;
        self.execute(&request.args, &request.output)
    }

    pub fn inventory(&mut self, seed: i64, columns: &[Point]) -> Result<Vec<u8>> {
        let dir = tempfile::Builder::new()
            .prefix("rng-inventory-")
            .tempdir()?;
        let request = rng_java_runtime::generated::inventory_request(
            dir.path(),
            seed,
            columns,
            "inventory.bin",
        )?;
        self.execute(&request.args, &request.output)
    }

    fn wait_for_scan(&mut self) -> Result<bool> {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = if let Some(check) = self.checkpoint {
                if let Err(error) = check() {
                    // A worker can receive SIGTERM without its JVM, including
                    // when the JVM has stopped responding to shutdown signals.
                    let _ = self.child.kill();
                    return Err(error);
                }
                remaining.min(Duration::from_millis(50))
            } else {
                remaining
            };
            match self.done.recv_timeout(wait) {
                Ok(success) => return Ok(success),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let _ = self.child.kill();
                    return Err("Terrain scanner session stopped or exceeded 120 seconds.".into());
                }
            }
        }
    }

    fn execute(&mut self, args: &[String], output: &Path) -> Result<Vec<u8>> {
        if args.iter().any(|a| a.contains(['\t', '\r', '\n'])) {
            return Err("Terrain scanner paths cannot contain tabs or newlines.".into());
        }
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{}", args.join("\t"))?;
        stdin.flush()?;
        match self.wait_for_scan()? {
            true => {
                if args[0] == "--inventory" && output.metadata()?.len() > 64 * 1024 * 1024 {
                    return Err("Generated inventory incomplete: binary cap.".into());
                }
                Ok(fs::read(output)?)
            }
            false => {
                let end = self.errors.seek(SeekFrom::End(0))?;
                self.errors
                    .seek(SeekFrom::Start(end.saturating_sub(1800)))?;
                let mut data = vec![];
                self.errors.read_to_end(&mut data)?;
                Err(format!(
                    "Vanilla terrain scan failed: {}",
                    String::from_utf8_lossy(&data)
                )
                .into())
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.child.stdin.take();
        if !matches!(self.child.wait_timeout(Duration::from_secs(1)), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use rng_java_runtime::{
        generated,
        guard::{self, Limits, Options, Version},
    };

    #[test]
    #[ignore = "requires local MCP jars and a JDK"]
    fn guarded_inventory_matches_standalone_session() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let seed = -987654321;
        let columns = [(-2, 65, 1), (1, 130, -1)];
        let expected = Session::start(None)?.inventory(seed, &columns)?;
        assert!(expected.len() > 4);
        let classpath = rng_java_runtime::prepare("TerrainScan")?;
        for version in [Version::V1, Version::V2] {
            let run = dir.path().join(format!("{version:?}"));
            fs::create_dir(&run)?;
            let request = generated::inventory_request(&run, seed, &columns, "inventory.bin")?;
            let mut command = vec![
                "java".into(),
                "-Xmx512m".into(),
                "-cp".into(),
                classpath.clone(),
                "TerrainScan".into(),
            ];
            command.extend(request.args);
            let options = Options {
                version,
                ledger: &run.join("guard.jsonl"),
                directory: &run.join("process"),
                output_path: Some(&request.output),
                binding: None,
                limits: Limits {
                    max_starts: 1,
                    output_bytes: 4 * 1024 * 1024,
                    ..Limits::default()
                },
            };
            guard::bounded(
                &command,
                options,
                || Ok(()),
                |_| Ok(()),
                || {
                    if fs::read(&request.output)? != expected {
                        return Err("Guarded inventory differs from the Java session".into());
                    }
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}
