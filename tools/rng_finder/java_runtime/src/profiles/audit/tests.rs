use super::audit_files;
use crate::Result;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use tempfile::tempdir;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn accepts_all_matching_files() -> Result<()> {
    let directory = tempdir()?;
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    fs::write(&first, b"alpha")?;
    fs::write(&second, b"beta")?;
    let profile = json!({"files": {
        (first.to_str().unwrap()):digest(b"alpha"), (second.to_str().unwrap()):digest(b"beta")
    }});
    audit_files(&profile, |path| Ok(path.to_owned()))
}

#[test]
fn reports_changed_and_unreadable_files_together() -> Result<()> {
    let directory = tempdir()?;
    for (name, bytes) in [
        ("a-changed", b"replacement".as_slice()),
        ("c-matching", b"alpha".as_slice()),
        ("d-matching", b"beta".as_slice()),
    ] {
        fs::write(directory.path().join(name), bytes)?;
    }
    let profile = json!({"files":{
        "a-changed":digest(b"original"), "b-missing":digest(b"missing"),
        "c-matching":digest(b"alpha"), "d-matching":digest(b"beta")
    }});
    let error = audit_files(&profile, |path| Ok(directory.path().join(path)))
        .unwrap_err()
        .to_string();
    for fragment in ["2 of 4", "1 changed", "1 unreadable"] {
        assert!(error.contains(fragment), "{error}");
    }
    Ok(())
}

#[test]
fn honors_resolver_paths_and_rejects_duplicate_destinations() -> Result<()> {
    let directory = tempdir()?;
    let installed = directory.path().join("installed");
    fs::write(&installed, b"installed bytes")?;
    let hash = digest(b"installed bytes");
    let profile = json!({"files":{"registered/original":hash}});
    audit_files(&profile, |path| {
        assert_eq!(path, Path::new("registered/original"));
        Ok(installed.clone())
    })?;

    let duplicate = json!({"files":{"registered/original":hash, "registered/alias":hash}});
    let error = audit_files(&duplicate, |_| Ok(installed.clone()))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Duplicate generated dependency path"),
        "{error}"
    );
    Ok(())
}

#[test]
fn rejects_invalid_digests_before_counting_file_drift() -> Result<()> {
    let directory = tempdir()?;
    let path = directory.path().join("engine");
    fs::write(&path, b"engine")?;
    for invalid in [
        digest(b"engine").to_uppercase(),
        "a".repeat(63),
        "g".repeat(64),
    ] {
        let profile = json!({"files":{"engine":invalid}});
        let error = audit_files(&profile, |_| Ok(path.clone()))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("Invalid generated dependency digest"),
            "{error}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_a_fifo_without_waiting_for_a_writer() -> Result<()> {
    use std::{
        env,
        ffi::CString,
        io,
        os::unix::ffi::OsStrExt,
        path::PathBuf,
        process::{Command, Stdio},
        time::Duration,
    };
    use wait_timeout::ChildExt;

    const FIFO_PATH: &str = "THREADSTONE_TEST_PROFILE_AUDIT_FIFO";
    if let Some(path) = env::var_os(FIFO_PATH) {
        let path = PathBuf::from(path);
        let profile = json!({"files":{"fifo":digest(b"")}});
        let error = audit_files(&profile, |_| Ok(path.clone()))
            .unwrap_err()
            .to_string();
        assert!(error.contains("1 unreadable"), "{error}");
        return Ok(());
    }

    let directory = tempdir()?;
    let fifo = directory.path().join("fifo");
    let name = CString::new(fifo.as_os_str().as_bytes())?;
    // SAFETY: name is a valid NUL-terminated path in the test's private directory.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        return Err(io::Error::last_os_error().into());
    }

    let (_, module) = module_path!().split_once("::").unwrap();
    let test = format!("{module}::rejects_a_fifo_without_waiting_for_a_writer");
    let mut subprocess = Command::new(env::current_exe()?)
        .args(["--exact", &test])
        .env(FIFO_PATH, &fifo)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if !matches!(subprocess.wait_timeout(Duration::from_secs(5)), Ok(Some(_))) {
        let _ = subprocess.kill();
        let _ = subprocess.wait();
        return Err("FIFO audit subprocess did not exit within five seconds".into());
    }
    let output = subprocess.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("running 1 test"),
        "{stdout}"
    );
    Ok(())
}
