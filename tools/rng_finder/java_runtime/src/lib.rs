//! Standalone MCP discovery and bounded Java helper compilation.
pub mod generated;
pub mod guard;
mod legacy_jdk;
pub use legacy_jdk::{jdk8u514_file, legacy_jdk_file};
pub mod profiles;

use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::HashSet,
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const TOOL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn jars(dir: &Path, depth: usize) -> Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let mut result = vec![];
    for entry in walkdir::WalkDir::new(dir).max_depth(depth) {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "jar")
            && path.is_file()
            && (depth == usize::MAX || entry.depth() == depth)
        {
            result.push(path.to_owned());
        }
    }
    result.sort();
    Ok(result)
}

fn discover(cache: &Path) -> Result<String> {
    let binary =
        cache.join("minecraft/net/minecraft/minecraft/1.12.2/stable/39/minecraftBin-1.12.2.jar");
    let deps = cache.join("modules-2/files-2.1");
    if !binary.is_file() || !deps.is_dir() {
        return Err(
            "Terrain scan needs the local MCP 1.12.2 source workspace; see the RNG finder README."
                .into(),
        );
    }
    let profile: serde_json::Value =
        serde_json::from_str(include_str!("../../examples/ref02-native-profile.json"))?;
    let mut ordered = vec![binary];
    for row in profile["ordered_classpath"]
        .as_array()
        .ok_or("Missing ordered classpath")?
        .iter()
        .skip(1)
    {
        let path = Path::new(row["path"].as_str().ok_or("Invalid profile entry")?);
        ordered.push(cache.join(path.strip_prefix("gradle-home/caches")?));
    }
    ordered.extend(jars(&deps.join("commons-io/commons-io/2.5"), 2)?);
    ordered.extend(jars(&deps, usize::MAX)?);
    let mut seen = HashSet::new();
    ordered.retain(|path| path.is_file() && seen.insert(path.clone()));
    Ok(env::join_paths(ordered)?
        .into_string()
        .map_err(|_| "Non-Unicode Java classpath")?)
}

pub fn classpath() -> Result<String> {
    profiles::require_standalone(Path::new(TOOL))?;
    if let Ok(cp) = env::var("RNG_MINECRAFT_CLASSPATH") {
        if !cp.is_empty() {
            return Ok(cp);
        }
    }
    let gradle = env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".gradle")))
        .ok_or("Set GRADLE_USER_HOME or RNG_MINECRAFT_CLASSPATH")?;
    discover(&gradle.join("caches"))
}

// File-backed output prevents full pipes from blocking the child. Only read diagnostic tails.
fn tail(mut file: fs::File) -> Result<Vec<u8>> {
    let start = file.metadata()?.len().saturating_sub(8192);
    file.seek(SeekFrom::Start(start))?;
    let mut data = vec![];
    file.read_to_end(&mut data)?;
    Ok(data)
}

type Checkpoint = fn() -> Result<()>;

thread_local! {
    static CHECK: Cell<Option<Checkpoint>> = const { Cell::new(None) };
}

/// Apply the calling worker's cancellation and deadline checks to nested
/// Java and javac calls on this thread, including palette conversion callbacks.
pub fn with_checkpoint<T>(check: Checkpoint, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<Checkpoint>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CHECK.set(self.0);
        }
    }
    let _restore = Restore(CHECK.replace(Some(check)));
    work()
}

pub fn run(command: &mut Command, seconds: u64) -> Result<Output> {
    let check = CHECK.get();
    if let Some(check) = check {
        check()?;
    }
    let stdout = tempfile::tempfile()?;
    let stderr = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()?;
    let timeout = Duration::from_secs(seconds);
    let start = Instant::now();
    let wait = (|| -> Result<_> {
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            let interval = if let Some(check) = check {
                check()?;
                remaining.min(Duration::from_millis(50))
            } else {
                remaining
            };
            if let Some(status) = child.wait_timeout(interval)? {
                return Ok(status);
            }
            if start.elapsed() >= timeout {
                return Err(
                    format!("{:?} exceeded {seconds} seconds", command.get_program()).into(),
                );
            }
        }
    })();
    let status = match wait {
        Ok(status) => status,
        Err(error) => {
            let _ = child.kill();
            child.wait()?;
            return Err(error);
        }
    };
    Ok(Output {
        status,
        stdout: tail(stdout)?,
        stderr: tail(stderr)?,
    })
}

pub fn prepare(name: &str) -> Result<String> {
    if !matches!(name, "TerrainScan" | "LegacyPalette") {
        return Err("Unknown Java helper".into());
    }
    let cp = classpath()?;
    let source = Path::new(TOOL).join(format!("{name}.java"));
    let mut digest = Sha256::new();
    digest.update(fs::read(&source)?);
    digest.update(cp.as_bytes());
    let root = Path::new(TOOL).join("target/java-helpers");
    let classes = root.join(format!("{name}-{:x}", digest.finalize()));
    let compiled = classes.join(format!("{name}.class"));
    if !compiled.is_file() {
        fs::create_dir_all(&root)?;
        let staging = tempfile::tempdir_in(&root)?;
        let output = run(
            Command::new("javac")
                .args(["-proc:none", "-cp", &cp, "-d"])
                .arg(staging.path())
                .arg(source),
            120,
        )?;
        if !output.status.success() {
            return Err(format!(
                "Could not compile {name}: {}",
                String::from_utf8_lossy(&output.stderr)
            )
            .into());
        }
        // Publish all nested classes together. A concurrent successful compiler may win.
        if let Err(e) = fs::rename(staging.path(), &classes) {
            if !compiled.is_file() {
                return Err(e.into());
            }
        }
    }
    let separator = if cfg!(windows) { ';' } else { ':' };
    Ok(format!("{}{separator}{cp}", classes.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_prefers_profile_and_deduplicates_jars() -> Result<()> {
        let cache = tempfile::tempdir()?;
        assert!(discover(cache.path()).is_err());
        let profile: serde_json::Value =
            serde_json::from_str(include_str!("../../examples/ref02-native-profile.json"))?;
        let mut expected = vec![];
        for row in &profile["ordered_classpath"].as_array().unwrap()[..2] {
            expected.push(cache.path().join(
                Path::new(row["path"].as_str().unwrap()).strip_prefix("gradle-home/caches")?,
            ));
        }
        let deps = cache.path().join("modules-2/files-2.1");
        expected.push(deps.join("commons-io/commons-io/2.5/digest/test.jar"));
        expected.push(deps.join("a/other.jar"));
        for path in &expected {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, [])?;
        }
        assert_eq!(
            env::split_paths(&discover(cache.path())?).collect::<Vec<_>>(),
            expected
        );
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn checkpoint_cancels_a_running_child_and_restores_outer_scope() {
        thread_local! { static POLLS: Cell<u32> = const { Cell::new(0) }; }
        fn cancel() -> Result<()> {
            POLLS.set(POLLS.get() + 1);
            if POLLS.get() >= 3 {
                return Err("cancelled during wait".into());
            }
            Ok(())
        }
        with_checkpoint(
            || Err("outer".into()),
            || {
                let start = Instant::now();
                let err = with_checkpoint(cancel, || run(Command::new("sleep").arg("5"), 10))
                    .unwrap_err();
                assert_eq!(err.to_string(), "cancelled during wait");
                assert!(start.elapsed() < Duration::from_secs(2));
                assert_eq!(
                    run(&mut Command::new("never-spawn"), 10)
                        .unwrap_err()
                        .to_string(),
                    "outer"
                );
            },
        );
        assert!(CHECK.get().is_none());
    }

    #[test]
    #[cfg(unix)]
    fn timeout_reaps_child_and_errors_preserve_diagnostics() -> Result<()> {
        let e = run(Command::new("sleep").arg("10"), 0).unwrap_err();
        assert!(e.to_string().contains("exceeded"));
        let output = run(
            Command::new("sh").args(["-c", "echo failed >&2; exit 3"]),
            3,
        )?;
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.stderr, b"failed\n");
        Ok(())
    }
}
