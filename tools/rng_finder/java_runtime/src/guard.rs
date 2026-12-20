//! Bounded Linux subprocess execution and durable attempt accounting.

use crate::Result;
use serde_json::Value;
use std::{path::Path, time::Duration};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    V1,
    V2,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub wall: Duration,
    pub total: Duration,
    pub max_starts: usize,
    pub rss_bytes: u64,
    pub log_bytes: u64,
    pub interval: Duration,
    pub output_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            wall: Duration::from_secs(30),
            total: Duration::from_secs(60),
            max_starts: 2,
            rss_bytes: 768 * 1024 * 1024,
            log_bytes: 8 * 1024 * 1024,
            interval: Duration::from_millis(10),
            output_bytes: 1_048_576,
        }
    }
}

pub struct Options<'a> {
    pub version: Version,
    pub limits: Limits,
    pub ledger: &'a Path,
    pub directory: &'a Path,
    pub output_path: Option<&'a Path>,
    pub binding: Option<&'a Value>,
}

/// Reserve an attempt before preflight. Return its finish record or an error
/// containing that record. A failure or unfinished reservation blocks retries.
pub fn bounded(
    command: &[String],
    options: Options<'_>,
    preflight: impl FnOnce() -> Result<()>,
    monitor: impl FnMut(u32) -> Result<()>,
    postflight: impl FnOnce() -> Result<()>,
) -> Result<Value> {
    #[cfg(target_os = "linux")]
    {
        linux::bounded(command, options, preflight, monitor, postflight)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (command, options, preflight, monitor, postflight);
        Err("Bounded scanner requires Linux process and wait4 accounting".into())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{
        collections::{BTreeSet, HashSet},
        fmt,
        fs::{self, File, OpenOptions},
        io::{self, BufRead, BufReader, Read, Write},
        mem::MaybeUninit,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{fs::OpenOptionsExt, process::CommandExt},
        },
        process::{Command, Stdio},
        sync::{
            atomic::{AtomicU32, Ordering},
            Mutex,
        },
        time::{Instant, SystemTime, UNIX_EPOCH},
    };

    const CHUNK: usize = 65536;
    const SIGNALS: [libc::c_int; 2] = [libc::SIGTERM, libc::SIGINT];

    pub(super) fn bounded(
        command: &[String],
        options: Options<'_>,
        preflight: impl FnOnce() -> Result<()>,
        mut monitor: impl FnMut(u32) -> Result<()>,
        postflight: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        let limits = options.limits;
        if limits.wall.is_zero() || limits.interval.is_zero() {
            return Err("Scanner wall time and monitor interval must be positive".into());
        }
        if let Some(parent) = options
            .ledger
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let mut lock_path = options.ledger.as_os_str().to_owned();
        lock_path.push(".lock");
        let lock_path = Path::new(&lock_path);
        if options.ledger.is_symlink() || lock_path.is_symlink() {
            return Err("Ledger symlink".into());
        }
        let _lock = LedgerLock::acquire(lock_path)?;
        let mut ledger = open_ledger(options.ledger)?;
        let (starts, spent) = accounting(BufReader::new(&ledger), options.version)?;
        if starts >= limits.max_starts
            || spent + limits.wall.as_secs_f64() > limits.total.as_secs_f64()
        {
            return Err("Shared start/time budget cannot reserve attempt".into());
        }

        let mut attempt = Attempt::new(starts + 1);
        let v2 = options.version == Version::V2;
        let inherited = if v2 { resource_limits()? } else { Value::Null };
        let memory_before = if v2 { cgroup_events() } else { Value::Null };
        let mut reserve = json!({
            "event": "reserve",
            "attempt": attempt.number,
            "reserved_seconds": limits.wall.as_secs_f64(),
            "command_sha256": command_hash(command)?,
            "binding": options.binding.cloned().unwrap_or_else(|| json!({})),
            "limits": {
                "wall": limits.wall.as_secs_f64(), "total": limits.total.as_secs_f64(),
                "max_starts": limits.max_starts, "rss_bytes": limits.rss_bytes,
                "log_bytes": limits.log_bytes, "interval": limits.interval.as_secs_f64(),
            }
        });
        if v2 {
            reserve["command"] = json!(command);
            reserve["inherited_resource_limits"] = inherited.clone();
            reserve["cgroup_memory_events_before"] = memory_before.clone();
            reserve["limits"]["output_path"] = json!(options.output_path);
            reserve["limits"]["output_bytes"] = json!(limits.output_bytes);
        }
        append(&mut ledger, &reserve)?;

        let log_path = options.directory.join("prefix.log");
        let mut signal_lease = None;
        let mut process = None;
        let mut log = None;
        let launch = (|| -> Result<()> {
            fs::create_dir_all(options.directory.parent().unwrap_or_else(|| Path::new(".")))?;
            fs::create_dir(options.directory)?;
            log = Some(
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&log_path)?,
            );
            preflight()?;
            signal_lease = Some(SignalLease::install()?);
            process = Some(Process::spawn(command, options.directory)?);
            Ok(())
        })();
        if let Err(error) = launch {
            attempt.failed(error.to_string());
        }
        if let Some(process) = &mut process {
            let signal = signal_lease.as_ref().expect("installed before spawn");
            let log = log.as_mut().expect("opened before spawn");
            let result = attempt.watch(
                process,
                log,
                &mut ledger,
                Watch {
                    options: &options,
                    spent,
                    signal,
                },
                &mut monitor,
            );
            if let Err(error) = result {
                attempt.failed(error.to_string());
            }
            if !process.signaled {
                let decision = attempt.decision.take().unwrap_or_else(|| {
                    if let Some(failure) = &attempt.failure {
                        Decision::new("guard_exception", json!(failure), Value::Null)
                    } else {
                        Decision::new("final_descendant_cleanup", Value::Null, Value::Null)
                    }
                });
                if let Err(error) = attempt.terminate(process, &mut ledger, v2, decision) {
                    attempt.failed(error.to_string());
                }
            }
            if let Err(error) = process.wait(false) {
                attempt.failed(error.to_string());
            }
            let mut buffer = [0; CHUNK];
            loop {
                match attempt.read_log(
                    process,
                    log,
                    &mut buffer,
                    limits.log_bytes.saturating_add(CHUNK as u64),
                    limits.log_bytes,
                ) {
                    Ok(0) => break,
                    Ok(_) => (),
                    Err(error) => {
                        attempt.failed(error.to_string());
                        break;
                    }
                }
            }
            if attempt.observed > limits.log_bytes {
                attempt.failed("raw log limit");
            }
        }
        let mut log_sha = None;
        if let Some(log) = log {
            if let Err(error) = log.sync_all() {
                attempt.failed(error.to_string());
            }
            match hash_file(&log_path) {
                Ok(hash) => log_sha = Some(hash),
                Err(error) => attempt.failed(error.to_string()),
            }
        }
        if attempt.failure.is_none() {
            match output_size(options.output_path) {
                Ok(Some(bytes)) if bytes > limits.output_bytes => {
                    attempt.failed("palette output size limit")
                }
                Err(error) => attempt.failed(error.to_string()),
                _ => (),
            }
        }
        if attempt.failure.is_none() {
            if let Err(error) = postflight() {
                attempt.failed(format!("Verification {error}"));
            }
        }
        if let Some(reason) = signal_lease.as_ref().and_then(SignalLease::interruption) {
            attempt.failed(reason);
        }
        let elapsed = attempt.started.elapsed();
        if elapsed > limits.wall || spent + elapsed.as_secs_f64() > limits.total.as_secs_f64() {
            attempt.failed("final wall/shared time limit");
        }
        let usage = process.as_ref().and_then(|process| process.usage.as_ref());
        let root_peak = usage.map_or(0, |usage| usage.peak);
        if root_peak > limits.rss_bytes {
            attempt.failed("final root peak RSS limit");
        }
        let code = usage.map(|usage| usage.code);
        let mut finish = json!({
            "event": "finish", "attempt": attempt.number, "seconds": elapsed.as_secs_f64(),
            "exit": code, "failure": attempt.failure, "spawned": process.is_some(),
            "pid": process.as_ref().map(|process| process.pid), "observed_pids": attempt.known,
            "sampled_tree_peak_bytes": attempt.peak, "root_wait4_peak_bytes": root_peak,
            "retained_log_bytes": attempt.retained, "observed_pipe_bytes": attempt.observed,
            "log_sha256": log_sha,
        });
        if v2 {
            let guard_killed = attempt
                .kill_decisions
                .iter()
                .any(|row| row["root_reaped"] == false && row["signal_requested"] == true);
            let signal_observation = if guard_killed {
                Some("guard_SIGKILL_requested_before_root_wait")
            } else if code == Some(-libc::SIGKILL) {
                Some("SIGKILL_observed_before_guard_termination")
            } else {
                None
            };
            finish["root_wait4_rusage"] = json!(usage.map(Usage::evidence));
            finish["raw_wait_status"] = json!(usage.map(|usage| usage.status));
            finish["command"] = json!(command);
            finish["inherited_resource_limits"] = inherited;
            finish["child_resource_limits_last_read"] = json!(attempt.child_limits);
            finish["child_resource_limits_available"] = json!(attempt.child_limits.is_some());
            finish["child_resource_limits_unavailable_reason"] = if attempt.child_limits.is_none() {
                json!(attempt
                    .child_limits_error
                    .as_deref()
                    .unwrap_or("Not yet observed"))
            } else {
                Value::Null
            };
            finish["cgroup_memory_events_before"] = memory_before;
            finish["cgroup_memory_events_after"] = cgroup_events();
            finish["kill_decisions"] = json!(attempt.kill_decisions);
            finish["root_signal_observation"] = json!(signal_observation);
        }
        append(&mut ledger, &finish)?;
        if attempt.failure.is_some() {
            return Err(finish.to_string().into());
        }
        Ok(finish)
    }

    struct LedgerLock(File);

    impl LedgerLock {
        fn acquire(path: &Path) -> io::Result<Self> {
            let file = open_ledger(path)?;
            // SAFETY: the file remains open and owned by the lock guard.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(file))
        }
    }

    impl Drop for LedgerLock {
        fn drop(&mut self) {
            // Another thread can fork before close-on-exec drops its copy.
            // Explicitly release the flock instead of relying on the last close.
            unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
        }
    }

    fn open_ledger(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Ledger is not a regular file"));
        }
        Ok(file)
    }

    fn append(file: &mut File, row: &Value) -> Result<()> {
        let mut raw = serde_json::to_vec(row)?;
        raw.push(b'\n');
        file.write_all(&raw)?;
        file.sync_all()?;
        Ok(())
    }

    fn accounting(mut ledger: impl BufRead, version: Version) -> Result<(usize, f64)> {
        let (mut starts, mut active, mut spent) = (0, false, 0.0);
        let mut line = Vec::new();
        while ledger.read_until(b'\n', &mut line)? != 0 {
            if line.last() != Some(&b'\n') {
                return Err("Incomplete ledger; no retry".into());
            }
            let row: Value = serde_json::from_slice(&line)?;
            let attempt = row["attempt"].as_u64();
            match row["event"].as_str() {
                Some("reserve") => {
                    if active || attempt != Some(starts + 1) {
                        return Err("Invalid ledger sequence".into());
                    }
                    starts += 1;
                    active = true;
                }
                Some("kill_decision") if version == Version::V2 => {
                    if !active || attempt != Some(starts) {
                        return Err("Kill decision outside active attempt".into());
                    }
                }
                Some("finish") => {
                    if !active || attempt != Some(starts) {
                        return Err("Invalid finish record".into());
                    }
                    let charge = row["seconds"]
                        .as_f64()
                        .filter(|time| time.is_finite() && *time >= 0.0)
                        .ok_or("Invalid charge")?;
                    spent += charge;
                    active = false;
                    match row.get("failure") {
                        Some(Value::Null) => (),
                        Some(Value::String(value)) if value.is_empty() => (),
                        Some(_) => return Err("Prior failure; no retry".into()),
                        None => return Err("Invalid finish record".into()),
                    }
                }
                _ => return Err("Unknown ledger record".into()),
            }
            line.clear();
        }
        if active {
            return Err("Unfinished attempt; no retry".into());
        }
        Ok((usize::try_from(starts)?, spent))
    }

    fn command_hash(command: &[String]) -> Result<String> {
        use fmt::Write;
        let mut encoded = String::from("[");
        for (index, arg) in command.iter().enumerate() {
            if index != 0 {
                encoded.push_str(", ");
            }
            for ch in serde_json::to_string(arg)?.chars() {
                if ch < '\u{7f}' {
                    encoded.push(ch);
                } else {
                    for unit in ch.encode_utf16(&mut [0; 2]) {
                        write!(encoded, "\\u{unit:04x}")?;
                    }
                }
            }
        }
        encoded.push(']');
        Ok(format!("{:x}", Sha256::digest(encoded.as_bytes())))
    }

    fn hash_file(path: &Path) -> io::Result<String> {
        let mut hash = Sha256::new();
        io::copy(&mut File::open(path)?, &mut hash)?;
        Ok(format!("{:x}", hash.finalize()))
    }

    fn output_size(path: Option<&Path>) -> io::Result<Option<u64>> {
        match path.map(fs::metadata) {
            Some(Ok(metadata)) => Ok(Some(metadata.len())),
            Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(None),
        }
    }

    struct Decision {
        predicate: &'static str,
        value: Value,
        limit: Value,
    }

    impl Decision {
        fn new(predicate: &'static str, value: Value, limit: Value) -> Self {
            Self {
                predicate,
                value,
                limit,
            }
        }
    }

    struct Attempt {
        number: usize,
        started: Instant,
        failure: Option<String>,
        known: BTreeSet<libc::pid_t>,
        peak: u64,
        observed: u64,
        retained: u64,
        child_limits: Option<String>,
        child_limits_error: Option<String>,
        decision: Option<Decision>,
        kill_decisions: Vec<Value>,
    }

    impl Attempt {
        fn new(number: usize) -> Self {
            Self {
                number,
                started: Instant::now(),
                failure: None,
                known: BTreeSet::new(),
                peak: 0,
                observed: 0,
                retained: 0,
                child_limits: None,
                child_limits_error: None,
                decision: None,
                kill_decisions: Vec::new(),
            }
        }

        fn failed(&mut self, failure: impl Into<String>) {
            if self.failure.is_none() {
                self.failure = Some(failure.into());
            }
        }

        fn reject(
            &mut self,
            failure: &'static str,
            predicate: &'static str,
            value: Value,
            limit: Value,
        ) {
            self.failed(failure);
            self.decision = Some(Decision::new(predicate, value, limit));
        }

        fn read_log(
            &mut self,
            process: &mut Process,
            log: &mut File,
            buffer: &mut [u8],
            max_observed: u64,
            max_retained: u64,
        ) -> io::Result<usize> {
            let remaining = max_observed
                .saturating_sub(self.observed)
                .min(buffer.len() as u64) as usize;
            if remaining == 0 || process.eof {
                return Ok(0);
            }
            let read = match process.pipe.read(&mut buffer[..remaining]) {
                Ok(0) => {
                    process.eof = true;
                    return Ok(0);
                }
                Ok(read) => read,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    return Ok(0);
                }
                Err(error) => return Err(error),
            };
            self.observed += read as u64;
            let keep = max_retained.saturating_sub(self.retained).min(read as u64) as usize;
            log.write_all(&buffer[..keep])?;
            self.retained += keep as u64;
            Ok(read)
        }

        fn terminate(
            &mut self,
            process: &mut Process,
            ledger: &mut File,
            v2: bool,
            decision: Decision,
        ) -> Result<()> {
            if !v2 {
                process.signal_group()?;
                return Ok(());
            }
            let timestamp_ns = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|duration| u64::try_from(duration.as_nanos()).ok());
            let mut row = json!({
                "event": "kill_decision", "attempt": self.number, "pid": process.pid,
                "signal": libc::SIGKILL, "timestamp_ns": timestamp_ns,
                "monotonic_seconds": monotonic_seconds(), "elapsed_seconds": self.started.elapsed().as_secs_f64(),
                "predicate": decision.predicate, "measured_value": decision.value,
                "limit": decision.limit, "root_reaped": process.usage.is_some(),
            });
            if let Err(error) = append(ledger, &row) {
                row["recording_failure"] = json!(error.to_string());
                self.failed("Kill-decision journal failure");
            }
            let result = process.signal_group();
            row["signal_requested"] = json!(result.as_ref().is_ok_and(|&sent| sent));
            self.kill_decisions.push(row);
            result?;
            Ok(())
        }

        fn watch(
            &mut self,
            process: &mut Process,
            log: &mut File,
            ledger: &mut File,
            watch: Watch<'_>,
            monitor: &mut impl FnMut(u32) -> Result<()>,
        ) -> Result<()> {
            let limits = watch.options.limits;
            let v2 = watch.options.version == Version::V2;
            let mut buffer = [0; CHUNK];
            loop {
                if let Some(reason) = watch.signal.interruption() {
                    return Err(reason.into());
                }
                if process.usage.is_none() {
                    monitor(process.pid as u32)?;
                    self.peak = self.peak.max(tree_rss(process.pid, &mut self.known)?);
                    if v2 {
                        match fs::read_to_string(format!("/proc/{}/limits", process.pid)) {
                            Ok(value) => self.child_limits = Some(value),
                            Err(error) => self.child_limits_error = Some(error.to_string()),
                        }
                    }
                }
                let elapsed = self.started.elapsed();
                if elapsed >= limits.wall
                    || watch.spent + elapsed.as_secs_f64() >= limits.total.as_secs_f64()
                {
                    let (predicate, value, limit) = if elapsed >= limits.wall {
                        ("wall", elapsed.as_secs_f64(), limits.wall.as_secs_f64())
                    } else {
                        (
                            "shared_time",
                            watch.spent + elapsed.as_secs_f64(),
                            limits.total.as_secs_f64(),
                        )
                    };
                    self.reject(
                        "wall/shared time limit",
                        predicate,
                        json!(value),
                        json!(limit),
                    );
                    break;
                }
                if self.peak > limits.rss_bytes {
                    self.reject(
                        "sampled process-tree RSS limit",
                        "sampled_tree_rss",
                        json!(self.peak),
                        json!(limits.rss_bytes),
                    );
                    break;
                }
                if let Some(bytes) = output_size(watch.options.output_path)? {
                    if bytes > limits.output_bytes {
                        self.reject(
                            "palette output size limit",
                            "output_bytes",
                            json!(bytes),
                            json!(limits.output_bytes),
                        );
                        break;
                    }
                }
                if process.usage.is_none() && process.wait(true)? {
                    let (code, root_peak) = process
                        .usage
                        .as_ref()
                        .map(|usage| (usage.code, usage.peak))
                        .expect("waited on root");
                    self.terminate(
                        process,
                        ledger,
                        v2,
                        Decision::new("root_exit_descendant_cleanup", json!(code), Value::Null),
                    )?;
                    if root_peak > limits.rss_bytes {
                        self.failed("root peak RSS limit");
                    } else if code != 0 {
                        self.failed(format!("child exit {code}"));
                    }
                    if self.failure.is_some() {
                        break;
                    }
                }
                if process.usage.is_some() && process.eof {
                    break;
                }
                if process.poll(limits.interval.min(limits.wall.saturating_sub(elapsed)))? {
                    self.read_log(process, log, &mut buffer, u64::MAX, limits.log_bytes)?;
                    if self.observed > limits.log_bytes {
                        self.reject(
                            "raw log limit",
                            "observed_pipe_bytes",
                            json!(self.observed),
                            json!(limits.log_bytes),
                        );
                        break;
                    }
                }
            }
            Ok(())
        }
    }

    struct Watch<'a> {
        options: &'a Options<'a>,
        spent: f64,
        signal: &'a SignalLease,
    }

    struct Process {
        pid: libc::pid_t,
        pipe: File,
        eof: bool,
        usage: Option<Usage>,
        signaled: bool,
    }

    struct Usage {
        code: libc::c_int,
        status: libc::c_int,
        peak: u64,
        user: f64,
        system: f64,
    }

    impl Usage {
        fn evidence(&self) -> Value {
            json!({
                "user_cpu_seconds": self.user, "system_cpu_seconds": self.system,
                "max_rss_bytes": self.peak, "raw_wait_status": self.status,
            })
        }
    }

    impl Process {
        fn spawn(command: &[String], directory: &Path) -> Result<Self> {
            let (program, args) = command.split_first().ok_or("Missing scanner command")?;
            let mut fds = [0; 2];
            // SAFETY: pipe2 initializes both descriptors on success.
            if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
            // SAFETY: the two descriptors were created solely for this call.
            let (pipe, writer) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
            // SAFETY: only the reader is nonblocking. The child uses the other end.
            if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
                return Err(io::Error::last_os_error().into());
            }
            let mut child_command = Command::new(program);
            child_command
                .args(args)
                .current_dir(directory)
                .stdin(Stdio::null())
                .stderr(Stdio::from(writer.try_clone()?))
                .stdout(Stdio::from(writer));
            // SAFETY: pre_exec calls async-signal-safe syscalls without heap allocation.
            unsafe {
                let parent = libc::getpid();
                child_command.pre_exec(move || {
                    if libc::setsid() < 0
                        || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::getppid() != parent {
                        libc::_exit(127);
                    }
                    Ok(())
                });
            }
            let pid = child_command.spawn()?.id() as libc::pid_t;
            Ok(Self {
                pid,
                pipe,
                eof: false,
                usage: None,
                signaled: false,
            })
        }

        fn signal_group(&mut self) -> io::Result<bool> {
            // SAFETY: the positive leader PID identifies the created session's group.
            let status = unsafe { libc::killpg(self.pid, libc::SIGKILL) };
            if status == 0 {
                self.signaled = true;
                return Ok(true);
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                self.signaled = true;
                Ok(false)
            } else {
                Err(error)
            }
        }

        fn wait(&mut self, nonblocking: bool) -> io::Result<bool> {
            if self.usage.is_some() {
                return Ok(true);
            }
            loop {
                let mut status = 0;
                let mut usage = MaybeUninit::<libc::rusage>::uninit();
                // SAFETY: wait4 initializes both output parameters if it reaps the child.
                let result = unsafe {
                    libc::wait4(
                        self.pid,
                        &mut status,
                        if nonblocking { libc::WNOHANG } else { 0 },
                        usage.as_mut_ptr(),
                    )
                };
                if result == 0 {
                    return Ok(false);
                }
                if result < 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error);
                }
                // SAFETY: wait4 returned the PID of the child it reaped.
                let usage = unsafe { usage.assume_init() };
                let code = if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status)
                } else {
                    -libc::WTERMSIG(status)
                };
                self.usage = Some(Usage {
                    code,
                    status,
                    peak: (usage.ru_maxrss.max(0) as u64) * 1024,
                    user: timeval(usage.ru_utime),
                    system: timeval(usage.ru_stime),
                });
                return Ok(true);
            }
        }

        fn poll(&self, duration: Duration) -> io::Result<bool> {
            let timeout = duration.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int;
            let mut descriptor = libc::pollfd {
                fd: self.pipe.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: poll receives a valid pollfd array of length zero or one.
            let ready = unsafe {
                libc::poll(
                    &mut descriptor,
                    u64::from(!self.eof) as libc::nfds_t,
                    timeout,
                )
            };
            if ready >= 0 {
                return Ok(ready != 0);
            }
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(error)
            }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            if !self.signaled {
                let _ = self.signal_group();
            }
            if self.usage.is_none() {
                let _ = self.wait(false);
            }
        }
    }

    fn timeval(value: libc::timeval) -> f64 {
        value.tv_sec as f64 + value.tv_usec as f64 / 1_000_000.0
    }

    fn monotonic_seconds() -> Option<f64> {
        let mut point = MaybeUninit::<libc::timespec>::uninit();
        // SAFETY: clock_gettime initializes the timespec on success.
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, point.as_mut_ptr()) } == 0 {
            let point = unsafe { point.assume_init() };
            Some(point.tv_sec as f64 + point.tv_nsec as f64 / 1_000_000_000.0)
        } else {
            None
        }
    }

    fn tree_rss(root: libc::pid_t, known: &mut BTreeSet<libc::pid_t>) -> Result<u64> {
        let mut pending = vec![root];
        let mut seen = HashSet::new();
        let mut total = 0u64;
        while let Some(pid) = pending.pop() {
            if !seen.insert(pid) {
                continue;
            }
            known.insert(pid);
            let proc = Path::new("/proc").join(pid.to_string());
            if let Some(status) = proc_text(&proc.join("status"))? {
                if let Some(rss) = status.lines().find_map(|line| line.strip_prefix("VmRSS:")) {
                    let rss: u64 = rss
                        .split_whitespace()
                        .next()
                        .ok_or("Missing VmRSS value")?
                        .parse()?;
                    total = total.saturating_add(rss.saturating_mul(1024));
                }
            }
            if let Some(children) =
                proc_text(&proc.join("task").join(pid.to_string()).join("children"))?
            {
                for child in children.split_whitespace() {
                    pending.push(child.parse()?);
                }
            }
        }
        Ok(total)
    }

    fn proc_text(path: &Path) -> io::Result<Option<String>> {
        match fs::read_to_string(path) {
            Ok(data) => Ok(Some(data)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn resource_limits() -> io::Result<Value> {
        let pairs = [
            ("RLIMIT_AS", libc::RLIMIT_AS),
            ("RLIMIT_CORE", libc::RLIMIT_CORE),
            ("RLIMIT_CPU", libc::RLIMIT_CPU),
            ("RLIMIT_DATA", libc::RLIMIT_DATA),
            ("RLIMIT_FSIZE", libc::RLIMIT_FSIZE),
            ("RLIMIT_MEMLOCK", libc::RLIMIT_MEMLOCK),
            ("RLIMIT_MSGQUEUE", libc::RLIMIT_MSGQUEUE),
            ("RLIMIT_NICE", libc::RLIMIT_NICE),
            ("RLIMIT_NOFILE", libc::RLIMIT_NOFILE),
            ("RLIMIT_NPROC", libc::RLIMIT_NPROC),
            ("RLIMIT_RSS", libc::RLIMIT_RSS),
            ("RLIMIT_RTPRIO", libc::RLIMIT_RTPRIO),
            ("RLIMIT_RTTIME", libc::RLIMIT_RTTIME),
            ("RLIMIT_SIGPENDING", libc::RLIMIT_SIGPENDING),
            ("RLIMIT_STACK", libc::RLIMIT_STACK),
        ];
        let mut values = serde_json::Map::new();
        for (name, resource) in pairs {
            let mut limits = MaybeUninit::<libc::rlimit>::uninit();
            // SAFETY: the resource identifier is a defined RLIMIT and limits is writable.
            if unsafe { libc::getrlimit(resource as _, limits.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            let limits = unsafe { limits.assume_init() };
            let evidence = |limit| {
                if limit == libc::RLIM_INFINITY {
                    json!(-1)
                } else {
                    json!(limit)
                }
            };
            values.insert(
                name.to_owned(),
                json!([evidence(limits.rlim_cur), evidence(limits.rlim_max)]),
            );
        }
        Ok(Value::Object(values))
    }

    fn cgroup_events() -> Value {
        use std::path::Component;
        let mut path = None;
        let result = (|| -> Result<serde_json::Map<String, Value>> {
            let membership = fs::read_to_string("/proc/self/cgroup")?;
            let group = membership
                .lines()
                .find_map(|line| line.strip_prefix("0::"))
                .ok_or("No cgroup v2 membership")?;
            let group = Path::new(group.trim_start_matches('/'));
            if group.components().any(|part| part == Component::ParentDir) {
                return Err("Unexpected cgroup path".into());
            }
            let events = path.insert(
                Path::new("/sys/fs/cgroup")
                    .join(group)
                    .join("memory.events"),
            );
            let mut raw = Vec::new();
            File::open(events)?.take(4097).read_to_end(&mut raw)?;
            if raw.len() > 4096 {
                return Err("memory.events exceeds short-read bound".into());
            }
            let mut counters = serde_json::Map::new();
            for line in std::str::from_utf8(&raw)?.lines() {
                let mut fields = line.split_whitespace();
                let name = fields.next().ok_or("Invalid memory.events counter")?;
                let count: u64 = fields
                    .next()
                    .ok_or("Invalid memory.events counter")?
                    .parse()?;
                if fields.next().is_some()
                    || counters.insert(name.to_owned(), json!(count)).is_some()
                {
                    return Err("Invalid memory.events counter".into());
                }
            }
            Ok(counters)
        })();
        match result {
            Ok(counters) => json!({
                "available": true, "path": path,
                "scope": "guard cgroup, inherited by child unless moved", "counters": counters,
            }),
            Err(error) => json!({
                "available": false, "path": path, "reason": error.to_string().chars().take(300).collect::<String>(),
            }),
        }
    }

    struct SignalState {
        users: usize,
        previous: Vec<(libc::c_int, libc::sigaction)>,
    }

    static SIGNAL_STATE: Mutex<SignalState> = Mutex::new(SignalState {
        users: 0,
        previous: Vec::new(),
    });
    static SIGNAL_COUNT: AtomicU32 = AtomicU32::new(0);
    static LAST_SIGNAL: AtomicU32 = AtomicU32::new(0);

    extern "C" fn interrupt(signal: libc::c_int) {
        LAST_SIGNAL.store(signal as u32, Ordering::Relaxed);
        SIGNAL_COUNT.fetch_add(1, Ordering::Release);
    }

    struct SignalLease(u32);

    impl SignalLease {
        fn install() -> io::Result<Self> {
            let mut state = SIGNAL_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let before = SIGNAL_COUNT.load(Ordering::Acquire);
            if state.users == 0 {
                for signal in SIGNALS {
                    let mut previous = MaybeUninit::uninit();
                    // SAFETY: zero is an empty signal mask and other fields are initialized below.
                    let mut action = unsafe { std::mem::zeroed::<libc::sigaction>() };
                    action.sa_sigaction = interrupt as *const () as usize;
                    // SAFETY: action and previous each point to a sigaction.
                    if unsafe { libc::sigaction(signal, &action, previous.as_mut_ptr()) } != 0 {
                        let error = io::Error::last_os_error();
                        restore_signals(&mut state);
                        return Err(error);
                    }
                    state
                        .previous
                        .push((signal, unsafe { previous.assume_init() }));
                }
            }
            state.users += 1;
            Ok(Self(before))
        }

        fn interruption(&self) -> Option<String> {
            (SIGNAL_COUNT.load(Ordering::Acquire) != self.0).then(|| {
                format!(
                    "InterruptedError: Watchdog signal {}",
                    LAST_SIGNAL.load(Ordering::Relaxed)
                )
            })
        }
    }

    impl Drop for SignalLease {
        fn drop(&mut self) {
            let mut state = SIGNAL_STATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.users -= 1;
            if state.users == 0 {
                restore_signals(&mut state);
            }
        }
    }

    fn restore_signals(state: &mut SignalState) {
        for (signal, action) in state.previous.drain(..).rev() {
            // SAFETY: each old action was returned by sigaction for the same signal.
            unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::Cell;

        fn shell(code: &str) -> Vec<String> {
            ["/bin/sh", "-c", code]
                .into_iter()
                .map(str::to_owned)
                .collect()
        }

        fn options<'a>(ledger: &'a Path, directory: &'a Path, version: Version) -> Options<'a> {
            Options {
                version,
                limits: Limits::default(),
                ledger,
                directory,
                output_path: None,
                binding: None,
            }
        }

        fn ledger_rows(path: &Path) -> Result<Vec<Value>> {
            BufReader::new(File::open(path)?)
                .lines()
                .map(|line| Ok(serde_json::from_str(&line?)?))
                .collect()
        }

        fn failure(result: Result<Value>) -> Result<Value> {
            Ok(serde_json::from_str(&result.unwrap_err().to_string())?)
        }

        #[test]
        fn command_hash_uses_python_ascii_json() -> Result<()> {
            let command = ["/bin/sh", "café😀", "\x7f", "\n"].map(str::to_owned);
            assert_eq!(
                command_hash(&command)?,
                "229c818571fa02fb22f85cdfbbb55e44ba3300c95ff5afab49195fb8657a4568"
            );
            Ok(())
        }

        #[test]
        fn v2_records_root_cleanup_rusage_and_combined_logs() -> Result<()> {
            let temp = tempfile::tempdir()?;
            let ledger = temp.path().join("ledger");
            let directory = temp.path().join("run");
            let mut options = options(&ledger, &directory, Version::V2);
            options.limits.max_starts = 1;
            let captured_pid = Cell::new(None);
            let finish = bounded(
                &shell("printf out; printf err >&2"),
                options,
                || Ok(()),
                |pid| {
                    captured_pid.set(Some(pid));
                    Ok(())
                },
                || {
                    assert_eq!(fs::read(directory.join("prefix.log"))?, b"outerr");
                    Ok(())
                },
            )?;
            assert_eq!(finish["pid"], json!(captured_pid.get()));
            assert_eq!(finish["exit"], 0);
            assert_eq!(finish["failure"], Value::Null);
            assert_eq!(finish["observed_pipe_bytes"], 6);
            assert!(finish["root_wait4_rusage"]["max_rss_bytes"].is_u64());
            assert!(finish["inherited_resource_limits"]["RLIMIT_AS"].is_array());
            assert!(finish["cgroup_memory_events_after"]["available"].is_boolean());
            let rows = ledger_rows(&ledger)?;
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[1]["predicate"], "root_exit_descendant_cleanup");
            assert_eq!(rows[1]["root_reaped"], true);
            assert_eq!(rows[2], finish);
            assert_eq!(
                accounting(BufReader::new(File::open(ledger)?), Version::V2)?.0,
                1
            );
            Ok(())
        }

        #[test]
        fn failed_preflight_consumes_the_reservation_and_blocks_retries() -> Result<()> {
            let temp = tempfile::tempdir()?;
            let ledger = temp.path().join("ledger");
            let directory = temp.path().join("run");
            let result = failure(bounded(
                &shell("exit 0"),
                options(&ledger, &directory, Version::V1),
                || Err("identity changed".into()),
                |_| panic!("failed preflight spawned a command"),
                || panic!("failed preflight called postflight"),
            ))?;
            assert_eq!(result["failure"], "identity changed");
            assert_eq!(result["spawned"], false);
            assert_eq!(ledger_rows(&ledger)?.len(), 2);
            let retry = bounded(
                &shell("exit 0"),
                options(&ledger, &temp.path().join("retry"), Version::V1),
                || panic!("retry reached preflight"),
                |_| Ok(()),
                || Ok(()),
            );
            assert_eq!(retry.unwrap_err().to_string(), "Prior failure; no retry");
            Ok(())
        }

        #[test]
        fn monitor_and_output_failures_are_recorded_before_termination() -> Result<()> {
            let temp = tempfile::tempdir()?;
            for (name, monitor_failure, predicate, reason) in [
                ("monitor", true, "guard_exception", "storage limit"),
                ("output", false, "output_bytes", "palette output size limit"),
            ] {
                let ledger = temp.path().join(format!("{name}.jsonl"));
                let directory = temp.path().join(name);
                let output = directory.join("output");
                let mut options = options(&ledger, &directory, Version::V2);
                options.output_path = Some(&output);
                options.limits.output_bytes = 3;
                let result = failure(bounded(
                    &shell("printf excess > output; exec sleep 10"),
                    options,
                    || Ok(()),
                    |_| {
                        if monitor_failure {
                            Err("storage limit".into())
                        } else {
                            Ok(())
                        }
                    },
                    || panic!("failed run called postflight"),
                ))?;
                assert_eq!(result["failure"], reason);
                let rows = ledger_rows(&ledger)?;
                assert_eq!(rows[1]["predicate"], predicate);
                assert_eq!(rows[1]["root_reaped"], false);
                assert_eq!(result["kill_decisions"][0]["signal_requested"], true);
                assert_eq!(result["exit"], -libc::SIGKILL);
            }
            Ok(())
        }

        #[test]
        fn log_cap_keeps_only_the_prefix() -> Result<()> {
            let temp = tempfile::tempdir()?;
            let ledger = temp.path().join("ledger");
            let directory = temp.path().join("run");
            let mut options = options(&ledger, &directory, Version::V2);
            options.limits.log_bytes = 3;
            let result = failure(bounded(
                &shell("printf abcdefgh; exec sleep 10"),
                options,
                || Ok(()),
                |_| Ok(()),
                || panic!("failed run called postflight"),
            ))?;
            assert_eq!(result["failure"], "raw log limit");
            assert_eq!(result["observed_pipe_bytes"], 8);
            assert_eq!(result["retained_log_bytes"], 3);
            assert_eq!(fs::read(directory.join("prefix.log"))?, b"abc");
            assert_eq!(ledger_rows(&ledger)?[1]["predicate"], "observed_pipe_bytes");
            Ok(())
        }

        #[test]
        fn rss_ceiling_is_enforced() -> Result<()> {
            let temp = tempfile::tempdir()?;
            let ledger = temp.path().join("ledger");
            let directory = temp.path().join("run");
            let mut options = options(&ledger, &directory, Version::V2);
            options.limits.rss_bytes = 1;
            let finish = failure(bounded(
                &shell("exec sleep 5"),
                options,
                || Ok(()),
                |_| Ok(()),
                || panic!("RSS failure called postflight"),
            ))?;
            assert_eq!(finish["failure"], "sampled process-tree RSS limit");
            assert_eq!(finish["kill_decisions"][0]["predicate"], "sampled_tree_rss");
            assert!(finish["sampled_tree_peak_bytes"].as_u64().unwrap() > 1);
            Ok(())
        }

        #[test]
        fn shared_lock_and_time_budget_prevent_new_reservations() -> Result<()> {
            let temp = tempfile::tempdir()?;
            let ledger = temp.path().join("ledger");
            let directory = temp.path().join("run");
            let lock = LedgerLock::acquire(&temp.path().join("ledger.lock"))?;
            assert!(bounded(
                &shell("exit 0"),
                options(&ledger, &directory, Version::V1),
                || panic!("contended lock reached preflight"),
                |_| Ok(()),
                || Ok(()),
            )
            .is_err());
            assert!(!ledger.exists());
            // A fork in another thread can retain the same open file description.
            let inherited_file = lock.0.try_clone()?;
            drop(lock);

            let mut first = options(&ledger, &directory, Version::V1);
            first.limits.total = first.limits.wall;
            let limits = first.limits;
            bounded(&shell("exit 0"), first, || Ok(()), |_| Ok(()), || Ok(()))?;
            let retry = temp.path().join("retry");
            let mut next = options(&ledger, &retry, Version::V1);
            next.limits = limits;
            let error = bounded(
                &shell("exit 0"),
                next,
                || panic!("spent time budget reached preflight"),
                |_| Ok(()),
                || Ok(()),
            )
            .unwrap_err();
            assert_eq!(
                error.to_string(),
                "Shared start/time budget cannot reserve attempt"
            );
            assert_eq!(ledger_rows(&ledger)?.len(), 2);
            drop(inherited_file);
            Ok(())
        }

        #[test]
        fn timeout_terminates_group_and_accounts_for_root() -> Result<()> {
            let temp = tempfile::tempdir()?;
            let ledger = temp.path().join("ledger");
            let directory = temp.path().join("run");
            let mut options = options(&ledger, &directory, Version::V2);
            options.limits.wall = Duration::from_millis(400);
            let result = failure(bounded(
                &shell("sleep 10 & printf '%s' \"$!\"; wait"),
                options,
                || Ok(()),
                |_| Ok(()),
                || panic!("timeout called postflight"),
            ))?;
            assert_eq!(result["failure"], "wall/shared time limit");
            assert_eq!(result["exit"], -libc::SIGKILL);
            assert_eq!(result["kill_decisions"][0]["predicate"], "wall");
            let descendant: libc::pid_t =
                fs::read_to_string(directory.join("prefix.log"))?.parse()?;
            assert!(result["observed_pids"]
                .as_array()
                .unwrap()
                .contains(&json!(descendant)));
            let status = Path::new("/proc")
                .join(descendant.to_string())
                .join("status");
            for _ in 0..10 {
                match proc_text(&status)? {
                    None => return Ok(()),
                    Some(text) if text.lines().any(|line| line.starts_with("State:\tZ")) => {
                        return Ok(())
                    }
                    _ => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            Err("timed-out descendant is still running".into())
        }

        #[test]
        fn accounting_rejects_unfinished_partial_and_out_of_order_rows() {
            for (raw, message) in [
                (
                    "{\"event\":\"reserve\",\"attempt\":1}\n",
                    "Unfinished attempt; no retry",
                ),
                (
                    "{\"event\":\"reserve\",\"attempt\":1}",
                    "Incomplete ledger; no retry",
                ),
                (
                    "{\"event\":\"reserve\",\"attempt\":2}\n",
                    "Invalid ledger sequence",
                ),
                (
                    "{\"event\":\"kill_decision\",\"attempt\":1}\n",
                    "Kill decision outside active attempt",
                ),
                (
                    "{\"event\":\"finish\",\"attempt\":1}\n",
                    "Invalid finish record",
                ),
            ] {
                assert_eq!(
                    accounting(raw.as_bytes(), Version::V2)
                        .unwrap_err()
                        .to_string(),
                    message
                );
            }
        }
    }
}
