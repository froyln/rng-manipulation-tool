//! One bounded evidence directory per native population attempt.
use crate::{populated::canonical_json, Result};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, Instant},
};

const MIB: u64 = 1024 * 1024;
pub(crate) const TASK_CAP: u64 = 3072 * MIB;
const RESERVE: u64 = MIB;
pub(crate) const FARM_TRACE_CAP: u64 = 32 * MIB;

pub(crate) fn reference_cap(farm: bool) -> u64 {
    if farm {
        128 * MIB
    } else {
        768 * MIB
    }
}

fn owned(root: &Path) -> Result<u64> {
    let mut bytes = 0u64;
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push(entry.path());
            }
            if kind.is_file() {
                bytes = bytes
                    .checked_add(entry.metadata()?.len())
                    .ok_or("Population evidence size overflow")?
            }
        }
    }
    Ok(bytes)
}

fn free(root: &Path) -> Result<u64> {
    let name = std::ffi::CString::new(root.as_os_str().as_encoded_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the C string is live and statvfs fills the output on success.
    if unsafe { libc::statvfs(name.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let stat = unsafe { stat.assume_init() };
    Ok(u64::try_from(u128::from(stat.f_bavail) * u128::from(stat.f_frsize)).unwrap_or(u64::MAX))
}

pub(crate) fn write(path: &Path, data: &Value) -> Result<()> {
    let mut file = File::create_new(path)?;
    writeln!(file, "{}", canonical_json(data, true))?;
    file.sync_all()?;
    Ok(())
}

struct StorageLock(File);
impl Drop for StorageLock {
    fn drop(&mut self) {
        // A concurrent fork can retain an open file description until exec.
        let _ = self.0.unlock();
    }
}

fn acquire(root: &Path) -> Result<StorageLock> {
    fs::create_dir_all(root)?;
    let path = root.join(".lock");
    if root.is_symlink() || path.is_symlink() {
        return Err("Owned population storage path changed".into());
    }
    let lock = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    match lock.try_lock() {
        Ok(()) => Ok(StorageLock(lock)),
        Err(fs::TryLockError::WouldBlock) => {
            Err("Another population attempt owns the task storage. Retry after it finishes.".into())
        }
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

pub(crate) fn monitor(path: &Path, cap: u64) -> Result<()> {
    let used = owned(path)?;
    if used > cap || owned(path.parent().ok_or("Missing population storage root")?)? > TASK_CAP {
        return Err(format!("Native population storage reached {used} bytes for this attempt. Reduce the footprint or archive prior attempts.").into());
    }
    Ok(())
}

pub(crate) fn attempt<T>(
    root: &Path,
    request: &Value,
    farm: bool,
    check: impl Fn() -> Result<()>,
    execute: impl FnOnce(&Path, &Path) -> Result<T>,
) -> Result<T> {
    check()?;
    let _lock = acquire(root)?;
    let used = owned(root)?;
    let required = reference_cap(farm) + RESERVE;
    if TASK_CAP.saturating_sub(used).min(free(root)?) < required {
        return Err(format!("Population evidence storage uses {used} bytes of {TASK_CAP} bytes. Requires {required} free bytes. Archive owned attempts before retrying.").into());
    }
    check()?;
    let dir = tempfile::Builder::new()
        .prefix("P01-")
        .tempdir_in(root)?
        .keep();
    let ledger = dir.join("guard.jsonl");
    let input = dir.join("input.json");
    write(&input, request)?;
    let started = Instant::now();
    let result: Result<T> = (|| {
        let result = execute(&dir, &ledger)?;
        check()?;
        if owned(root)? > TASK_CAP {
            return Err("Population evidence storage exceeded the task cap. Archive owned attempts before retrying.".into());
        }
        let pending = dir.join("pending-outcome.json");
        write(
            &pending,
            &json!({"status":"validated","seconds":started.elapsed().as_secs_f64(),"ledger":ledger}),
        )?;
        check()?;
        fs::rename(pending, dir.join("outcome.json"))?;
        Ok(result)
    })();
    if let Err(error) = &result {
        write(
            &dir.join("first-failure.json"),
            &json!({"status":"failed","error_type":if error.is::<io::Error>(){"OSError"}else{"Unavailable"},
            "error":error.to_string().chars().take(16384).collect::<String>(),"seconds":started.elapsed().as_secs_f64(),"ledger":ledger,
            "log":dir.join("request/native/prefix.log"),"request":input}),
        )?;
    }
    result
}

pub(crate) fn window(remaining: Duration, context: bool) -> Result<Duration> {
    remaining
        .checked_sub(Duration::from_secs(2))
        .filter(|d| !d.is_zero())
        .map(|d| d.min(Duration::from_secs(if context { 120 } else { 180 })))
        .ok_or_else(|| "Population native window and cleanup reserve exhausted".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_symlinks_and_blocks_concurrent_writers() -> Result<()> {
        let root = tempfile::tempdir()?;
        let lock = acquire(root.path())?;
        assert!(acquire(root.path()).is_err());
        drop(lock);
        fs::write(root.path().join("file"), b"file")?;
        std::os::unix::fs::symlink(root.path().join("file"), root.path().join("alias"))?;
        assert_eq!(owned(root.path())?, 4);
        Ok(())
    }
    #[test]
    fn commits_only_successful_attempts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let request = json!({"seed":"42"});
        let dir = attempt(
            root.path(),
            &request,
            true,
            || Ok(()),
            |path, _| Ok(path.to_owned()),
        )?;
        assert!(dir.join("outcome.json").is_file());
        assert!(!dir.join("pending-outcome.json").exists());
        let mut failed = None;
        let result: Result<()> = attempt(
            root.path(),
            &request,
            true,
            || Ok(()),
            |path, _| {
                failed = Some(path.to_owned());
                Err("cancelled".into())
            },
        );
        assert!(result.is_err());
        let failed = failed.unwrap();
        assert!(failed.join("first-failure.json").is_file());
        assert!(!failed.join("outcome.json").exists());
        Ok(())
    }
    #[test]
    fn keeps_cleanup_reserve() {
        let s = Duration::from_secs;
        assert!(window(s(2), false).is_err());
        assert_eq!(window(s(19), false).unwrap(), s(17));
        assert_eq!(window(s(190), true).unwrap(), s(120));
        assert_eq!(window(s(190), false).unwrap(), s(180));
    }
}
