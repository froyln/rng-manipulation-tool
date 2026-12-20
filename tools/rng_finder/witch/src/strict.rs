//! Registered Java 8 StrictMath helpers for the two cursor profiles.

use crate::{digest, remaining_seconds, tool_dir};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    fs, io,
    marker::PhantomData,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output},
    rc::Rc,
    thread::LocalKey,
};

const ADVANCED_PROFILE: &str = "448dd1d2e01636e2f3f3b8c9386ba9eed5c1ccf9a57383b01d1b9aa2cb9df1b8";
const SOURCE: &str = "StrictGaussian.java";
const CLASS: &str = "StrictGaussian.class";
const JVM_OVERRIDES: [&str; 4] = [
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "CLASSPATH",
];

type MathResult<T> = Result<T, Failure>;
type ClassCache = RefCell<Option<Compiled>>;

thread_local! {
    static LEGACY_CLASSES: ClassCache = const { RefCell::new(None) };
    static CURRENT_CLASSES: ClassCache = const { RefCell::new(None) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
}

pub fn cache_scope(registered: bool) -> impl Drop {
    struct CacheScope(bool, PhantomData<Rc<()>>);
    impl Drop for CacheScope {
        fn drop(&mut self) {
            for cache in [&LEGACY_CLASSES, &CURRENT_CLASSES] {
                cache.with_borrow_mut(|compiled| *compiled = None);
            }
            REGISTERED.set(self.0);
        }
    }
    CacheScope(REGISTERED.replace(registered), PhantomData)
}

#[derive(Clone, Copy)]
enum Backend {
    Legacy,
    Current,
}

impl Backend {
    fn jdk_file(self, path: PathBuf) -> io::Result<PathBuf> {
        match self {
            Self::Legacy => rng_java_runtime::legacy_jdk_file(&path),
            Self::Current if REGISTERED.get() => Ok(path),
            Self::Current => rng_java_runtime::jdk8u514_file(&path),
        }
    }

    fn cache(self) -> &'static LocalKey<ClassCache> {
        match self {
            Self::Legacy => &LEGACY_CLASSES,
            Self::Current => &CURRENT_CLASSES,
        }
    }

    fn validate_environment(self) -> MathResult<()> {
        for name in JVM_OVERRIDES {
            if std::env::var_os(name).is_some_and(|value| !value.is_empty()) {
                return Err(Failure::reason(match self {
                    Self::Legacy => format!("Gaussian.JVM_environment_override_{name}"),
                    Self::Current => {
                        format!("Advanced StrictMath JVM environment override: {name}")
                    }
                }));
            }
        }
        Ok(())
    }
}

struct Verified {
    backend: Backend,
    java: PathBuf,
    javac: PathBuf,
    source: Vec<u8>,
    source_hash: String,
}

struct Compiled {
    directory: tempfile::TempDir,
    source_hash: String,
    class_hash: String,
}

fn read(path: &Path) -> MathResult<Vec<u8>> {
    fs::read(path).map_err(|error| Failure::file(error, path))
}

fn file_hash(path: &Path) -> MathResult<String> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path).map_err(|error| Failure::file(error, path))?;
    io::copy(&mut file, &mut hash).map_err(|error| Failure::file(error, path))?;
    Ok(format!("{:x}", hash.finalize()))
}

fn parse_json(raw: &[u8]) -> MathResult<Value> {
    serde_json::from_slice(raw).map_err(|error| Failure::reason(error.to_string()))
}

fn registered(tool: &Path, registration: &Value, name: &str) -> MathResult<Vec<u8>> {
    let raw = read(&tool.join(name))?;
    let key = format!("tools/rng_finder/{name}");
    if registration["files"][&key] != digest(&raw) {
        return Err(Failure::reason(format!(
            "Gaussian.registered_input_identity_mismatch_{key}"
        )));
    }
    Ok(raw)
}

fn verified_jdk(backend: Backend, profile: &Value) -> MathResult<(PathBuf, PathBuf)> {
    let files = profile["jdk_files"]
        .as_array()
        .ok_or_else(|| Failure::reason("Missing JDK profile"))?;
    let mut paths = Vec::with_capacity(files.len());
    for file in files {
        let path = PathBuf::from(
            file["path"]
                .as_str()
                .ok_or_else(|| Failure::reason("Missing JDK path"))?,
        );
        let path = backend.jdk_file(path).map_err(Failure::io)?;
        if file["sha256"] != file_hash(&path)? {
            return Err(Failure::reason(match backend {
                Backend::Legacy => "Gaussian.pinned_JDK8_identity_mismatch",
                Backend::Current => "Advanced StrictMath JDK changed",
            }));
        }
        paths.push(path);
    }
    let [java, javac, ..] = paths.as_slice() else {
        return Err(Failure::reason("Missing Java compiler"));
    };
    Ok((java.clone(), javac.clone()))
}

impl Verified {
    fn load(tool: &Path, backend: Backend) -> MathResult<Self> {
        let (java, javac, source) = match backend {
            Backend::Legacy => {
                backend.validate_environment()?;
                let registration = parse_json(&read(&tool.join("target/pass.json"))?)?;
                let raw = registered(tool, &registration, "examples/ref02-native-profile.json")?;
                let (java, javac) = verified_jdk(backend, &parse_json(&raw)?)?;
                (java, javac, registered(tool, &registration, SOURCE)?)
            }
            Backend::Current => {
                let raw = read(&tool.join("examples/strict-runtime.json"))?;
                if digest(&raw) != ADVANCED_PROFILE {
                    return Err(Failure::reason("Advanced StrictMath profile changed"));
                }
                let profile = parse_json(&raw)?;
                if profile["schema"] != "advanced-witch-strictmath-v1" {
                    return Err(Failure::reason("Advanced StrictMath profile schema"));
                }
                let (java, javac) = verified_jdk(backend, &profile)?;
                let repo = tool
                    .parent()
                    .and_then(Path::parent)
                    .expect("RNG finder repository root");
                let source_path = profile["source"]
                    .as_str()
                    .ok_or_else(|| Failure::reason("Advanced StrictMath source missing"))?;
                let source = read(&repo.join(source_path))?;
                if profile["source_sha256"] != digest(&source) {
                    return Err(Failure::reason("Advanced StrictMath source changed"));
                }
                backend.validate_environment()?;
                (java, javac, source)
            }
        };
        let source_hash = digest(&source);
        Ok(Self {
            backend,
            java,
            javac,
            source,
            source_hash,
        })
    }

    fn compile(&self) -> MathResult<Compiled> {
        let prefix = match self.backend {
            Backend::Legacy => "quad-strict-",
            Backend::Current => "advanced-strict-",
        };
        let directory = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .map_err(Failure::io)?;
        let dir = directory.path();
        // Compile the bytes verified above, including when the repository changes mid-request.
        let input = dir.join(SOURCE);
        fs::write(&input, &self.source).map_err(|error| Failure::file(error, &input))?;
        execute(
            Command::new(&self.javac)
                .args(["-proc:none", "-cp"])
                .arg(dir)
                .arg("-d")
                .arg(dir)
                .arg(input),
            20,
        )?;
        let class_hash = file_hash(&dir.join(CLASS))?;
        Ok(Compiled {
            directory,
            source_hash: self.source_hash.clone(),
            class_hash,
        })
    }

    fn with_class<T>(&self, execute: impl FnOnce(&Path) -> MathResult<T>) -> MathResult<T> {
        self.backend.cache().with_borrow_mut(|cache| {
            if cache.is_none() {
                *cache = Some(self.compile()?);
            }
            let compiled = cache.as_ref().expect("compiled class cache");
            let dir = compiled.directory.path();
            if compiled.source_hash != self.source_hash
                || file_hash(&dir.join(CLASS))? != compiled.class_hash
            {
                return Err(Failure::reason(match self.backend {
                    Backend::Legacy => "Gaussian.cached_backend_identity_mismatch",
                    Backend::Current => "Advanced StrictMath cached class changed",
                }));
            }
            execute(dir)
        })
    }
}

fn calculate(bits: &str, backend: Backend) -> MathResult<String> {
    if matches!(backend, Backend::Current)
        && (bits.len() != 16
            || !bits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err(Failure::reason(
            "Advanced StrictMath requires raw double bits",
        ));
    }
    let verified = Verified::load(tool_dir(), backend)?;
    verified.with_class(|dir| {
        let mut command = Command::new(&verified.java);
        if matches!(backend, Backend::Current) {
            command.arg("-Xmx64m");
        }
        let output = execute(
            command.arg("-cp").arg(dir).args(["StrictGaussian", bits]),
            5,
        )?;
        String::from_utf8(output.stdout)
            .map(|text| text.trim().to_owned())
            .map_err(|error| Failure::reason(error.to_string()))
    })
}

pub(crate) fn preflight(tool: &Path, current: bool) -> crate::Result<()> {
    let backend = if current {
        Backend::Current
    } else {
        Backend::Legacy
    };
    let verified = Verified::load(tool, backend).map_err(Failure::current_reason)?;
    crate::preflight::executable(&verified.java)?;
    crate::preflight::executable(&verified.javac)
}

fn execute(command: &mut Command, maximum_seconds: u64) -> MathResult<Output> {
    let seconds = remaining_seconds(maximum_seconds);
    if seconds == 0 {
        return Err(Failure::Timeout(command_args(command), seconds));
    }
    // Use the shared bounded process runner, which also reaps timed-out children.
    match rng_java_runtime::run(command, seconds) {
        Ok(output) if output.status.success() => Ok(output),
        Ok(output) => Err(Failure::Exit(command_args(command), output.status)),
        Err(error)
            if error
                .to_string()
                .ends_with(&format!(" exceeded {seconds} seconds")) =>
        {
            Err(Failure::Timeout(command_args(command), seconds))
        }
        Err(error) => match error.downcast::<io::Error>() {
            Ok(error) => Err(Failure::file(*error, Path::new(command.get_program()))),
            Err(error) => Err(Failure::reason(error.to_string())),
        },
    }
}

fn command_args(command: &Command) -> String {
    let elements = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| quote(&arg.to_string_lossy()))
        .collect::<Vec<_>>();
    format!("[{}]", elements.join(", "))
}

fn quote(value: &str) -> String {
    let delimiter = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut quoted = String::from(delimiter);
    for c in value.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            c if c == delimiter => {
                quoted.push('\\');
                quoted.push(c);
            }
            c => quoted.push(c),
        }
    }
    quoted.push(delimiter);
    quoted
}

#[derive(Debug)]
enum Failure {
    Reason(String),
    Io(io::Error, Option<PathBuf>),
    Timeout(String, u64),
    Exit(String, ExitStatus),
}

impl Failure {
    fn reason(message: impl Into<String>) -> Self {
        Self::Reason(message.into())
    }

    fn io(error: io::Error) -> Self {
        Self::Io(error, None)
    }

    fn file(error: io::Error, path: &Path) -> Self {
        Self::Io(error, Some(path.to_owned()))
    }

    fn legacy_reason(self) -> String {
        const PREFIX: &str = "Gaussian.pinned_JDK8_backend_unavailable_";
        match self {
            Self::Reason(reason) if reason.starts_with("Gaussian.") => reason,
            Self::Timeout(..) => format!("{PREFIX}TimeoutExpired"),
            Self::Exit(..) => format!("{PREFIX}CalledProcessError"),
            Self::Io(error, _) => {
                let kind = match error.kind() {
                    io::ErrorKind::NotFound => "FileNotFoundError",
                    io::ErrorKind::PermissionDenied => "PermissionError",
                    io::ErrorKind::IsADirectory => "IsADirectoryError",
                    io::ErrorKind::NotADirectory => "NotADirectoryError",
                    _ => "OSError",
                };
                format!("{PREFIX}{kind}")
            }
            _ => format!("{PREFIX}FileNotFoundError"),
        }
    }

    fn current_reason(self) -> String {
        match self {
            Self::Reason(reason) => reason,
            Self::Io(error, path) => {
                let mut reason = error.to_string();
                if let Some(errno) = error.raw_os_error() {
                    let suffix = format!(" (os error {errno})");
                    if reason.ends_with(&suffix) {
                        reason.truncate(reason.len() - suffix.len());
                    }
                    reason = format!("[Errno {errno}] {reason}");
                }
                if let Some(path) = path {
                    reason.push_str(": ");
                    reason.push_str(&quote(&path.to_string_lossy()));
                }
                reason
            }
            Self::Timeout(args, seconds) => {
                format!("Command '{args}' timed out after {seconds} seconds")
            }
            Self::Exit(args, status) => {
                if let Some(code) = status.code() {
                    return format!("Command '{args}' returned non-zero exit status {code}.");
                }
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(signal) = status.signal() {
                        let name = match signal {
                            libc::SIGHUP => "SIGHUP",
                            libc::SIGINT => "SIGINT",
                            libc::SIGQUIT => "SIGQUIT",
                            libc::SIGABRT => "SIGABRT",
                            libc::SIGKILL => "SIGKILL",
                            libc::SIGSEGV => "SIGSEGV",
                            libc::SIGTERM => "SIGTERM",
                            _ => {
                                return format!(
                                    "Command '{args}' died with unknown signal {signal}."
                                )
                            }
                        };
                        return format!("Command '{args}' died with <Signals.{name}: {signal}>.");
                    }
                }
                format!("Command '{args}' failed: {status}.")
            }
        }
    }
}

pub fn multiplier(bits: &str) -> String {
    calculate(bits, Backend::Legacy)
        .unwrap_or_else(|error| format!("unavailable:{}", error.legacy_reason()))
}

pub fn advanced_multiplier(bits: &str) -> String {
    calculate(bits, Backend::Current)
        .unwrap_or_else(|_| "unavailable:Gaussian.pinned_JDK8u514_unavailable".into())
}

pub fn general_multiplier(bits: &str) -> String {
    calculate(bits, Backend::Current).unwrap_or_else(|error| {
        format!(
            "unavailable:Gaussian.Advanced_current_JDK_backend_unavailable_{}",
            error.current_reason()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "requires a verified legacy JDK8 and local build-engines registration"]
    fn pinned_legacy_gaussian_vectors() {
        // Raw double words from direct Java 8 StrictGaussian invocations.
        let _scope = cache_scope(false);
        for (radius, expected) in [
            ("3fe0000000000000", "3ffaa4499161cd47"),
            ("3fefffffffffffff", "3e50000000000000"),
            ("3fc0000000000000", "4017128ac8de74b5"),
        ] {
            assert_eq!(multiplier(radius), expected);
        }
    }

    #[test]
    #[ignore = "requires the pinned OpenJDK 8u514 files"]
    fn pinned_current_gaussian_vectors() {
        let _scope = cache_scope(false);
        if let Some(home) = std::env::var_os("RNG_PINNED_JDK8U514_HOME") {
            let verified = Verified::load(tool_dir(), Backend::Current).unwrap();
            let home = PathBuf::from(home);
            assert_eq!(verified.java, home.join("bin/java").canonicalize().unwrap());
            assert_eq!(verified.javac, home.join("bin/javac").canonicalize().unwrap());
            let original = PathBuf::from("/usr/lib/jvm/java-8-openjdk/bin/java");
            {
                let _registered_scope = cache_scope(true);
                assert_eq!(Backend::Current.jdk_file(original.clone()).unwrap(), original);
            }
            assert_eq!(Backend::Current.jdk_file(original).unwrap(), verified.java);
        }
        for (radius, expected) in [
            ("3fe0000000000000", "3ffaa4499161cd47"),
            ("3fefffffffffffff", "3e50000000000000"),
            ("3fc0000000000000", "4017128ac8de74b5"),
        ] {
            assert_eq!(advanced_multiplier(radius), expected);
        }
    }

    #[test]
    fn general_and_explicit_current_profiles_report_python_errors() {
        let bad_input = "unavailable:Gaussian.Advanced_current_JDK_backend_unavailable_Advanced StrictMath requires raw double bits";
        assert_eq!(general_multiplier("3FF0000000000000"), bad_input);
        assert_eq!(general_multiplier("-1"), bad_input);
        assert_eq!(
            advanced_multiplier("-1"),
            "unavailable:Gaussian.pinned_JDK8u514_unavailable"
        );
        let missing = Path::new("/missing/java");
        let error = Failure::file(io::Error::from_raw_os_error(libc::ENOENT), missing);
        assert_eq!(
            error.current_reason(),
            "[Errno 2] No such file or directory: '/missing/java'"
        );
    }

    #[test]
    fn verifies_every_jdk_file_against_its_profile() {
        let dir = tempfile::tempdir().unwrap();
        let java = dir.path().join("java");
        let javac = dir.path().join("javac");
        let runtime = dir.path().join("rt.jar");
        for file in [&java, &javac, &runtime] {
            fs::write(file, b"verified").unwrap();
        }
        let files: Vec<_> = [&java, &javac, &runtime]
            .into_iter()
            .map(|file| json!({"path":file,"sha256":digest(b"verified")}))
            .collect();
        let profile = json!({"jdk_files":files});
        assert_eq!(
            verified_jdk(Backend::Current, &profile).unwrap(),
            (java, javac)
        );
        fs::write(runtime, b"changed").unwrap();
        assert_eq!(
            verified_jdk(Backend::Current, &profile)
                .unwrap_err()
                .current_reason(),
            "Advanced StrictMath JDK changed"
        );
        assert_eq!(
            verified_jdk(Backend::Legacy, &profile)
                .unwrap_err()
                .legacy_reason(),
            "Gaussian.pinned_JDK8_identity_mismatch"
        );
    }

    #[cfg(unix)]
    #[test]
    fn caches_profiles_independently_and_validates_class_before_reuse() {
        use std::os::unix::fs::PermissionsExt;
        let cache = cache_scope(false);
        let dir = tempfile::tempdir().unwrap();
        let compiler = dir.path().join("javac");
        fs::write(
            &compiler,
            b"#!/bin/sh\nprintf compiled > \"$5/StrictGaussian.class\"\n",
        )
        .unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
        let fixture = |backend| Verified {
            backend,
            java: dir.path().join("java"),
            javac: compiler.clone(),
            source: b"fixture".to_vec(),
            source_hash: digest(b"fixture"),
        };
        let mut legacy = fixture(Backend::Legacy);
        let current = fixture(Backend::Current);
        let legacy_path = legacy.with_class(|path| Ok(path.to_owned())).unwrap();
        let current_path = current.with_class(|path| Ok(path.to_owned())).unwrap();
        assert_ne!(legacy_path, current_path);
        fs::remove_file(&compiler).unwrap();
        assert_eq!(
            legacy.with_class(|path| Ok(path.to_owned())).unwrap(),
            legacy_path
        );
        assert_eq!(
            current.with_class(|path| Ok(path.to_owned())).unwrap(),
            current_path
        );
        legacy.source_hash = digest(b"modified source");
        assert_eq!(
            legacy.with_class(|_| Ok(())).unwrap_err().legacy_reason(),
            "Gaussian.cached_backend_identity_mismatch"
        );
        fs::write(current_path.join(CLASS), b"modified class").unwrap();
        assert_eq!(
            current.with_class(|_| Ok(())).unwrap_err().current_reason(),
            "Advanced StrictMath cached class changed"
        );
        drop(cache);
        assert!(!legacy_path.exists());
        assert!(!current_path.exists());
    }
}
