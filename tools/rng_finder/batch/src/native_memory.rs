//! Read-only Linux host and cgroup-v2 admission for native context captures.
use crate::Result;
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Component, Path},
    time::{Duration, Instant},
};
const REQUIRED: i64 = 2560 * 1024 * 1024;
pub const SAMPLE_WINDOW: Duration = Duration::from_millis(250);

pub(crate) fn seconds(clock: libc::clockid_t) -> Result<f64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts points to writable storage for the duration of clock_gettime.
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9)
}

pub fn probe(competing: u64) -> Result<Value> {
    sample(
        competing,
        Path::new("/proc/self"),
        Path::new("/proc/meminfo"),
    )
}

fn sample(competing: u64, proc: &Path, meminfo: &Path) -> Result<Value> {
    let start = Instant::now();
    let info = fs::read_to_string(meminfo)?;
    let mut host = info.lines().filter(|s| s.starts_with("MemAvailable:"));
    let parts: Vec<_> = host.next().unwrap_or("").split_whitespace().collect();
    if parts.len() != 3 || parts[2] != "kB" || host.next().is_some() {
        return Err("Unknown host memory availability".into());
    }
    let available = parts[1]
        .parse::<i64>()?
        .checked_mul(1024)
        .filter(|n| *n >= 0)
        .ok_or("Unknown host memory availability")?;
    let groups = fs::read_to_string(proc.join("cgroup"))?;
    let mut lines = groups.lines();
    let group = lines
        .next()
        .and_then(|s| s.strip_prefix("0::/"))
        .filter(|_| lines.next().is_none())
        .ok_or("Unqualified memory cgroup hierarchy")?;
    let group = Path::new(group.trim_start_matches('/'));
    if group
        .components()
        .any(|p| matches!(p, Component::ParentDir))
    {
        return Err("Ambiguous memory cgroup path".into());
    }
    let mounts = fs::read_to_string(proc.join("mountinfo"))?;
    let mut mount = None;
    for line in mounts.lines() {
        let (first, rest) = line.split_once(" - ").ok_or("Invalid mountinfo")?;
        if rest.split_whitespace().next() != Some("cgroup2") {
            continue;
        }
        let fields: Vec<_> = first.split_whitespace().collect();
        if mount.is_some()
            || fields.len() < 5
            || fields[3] != "/"
            || fields[4].contains('\\')
            || !Path::new(fields[4]).is_absolute()
        {
            return Err("Unknown or partially visible cgroup ancestry".into());
        }
        mount = Some(Path::new(fields[4]));
    }
    let mount = mount.ok_or("Unknown or partially visible cgroup ancestry")?;
    let leaf = mount.join(group);
    let mut levels = vec![];
    let mut lowest = available;
    for parent in leaf.ancestors().take_while(|p| *p != mount) {
        let current = fs::read_to_string(parent.join("memory.current"))?
            .trim()
            .parse::<i64>()?;
        if current < 0 {
            return Err("Unknown cgroup memory use".into());
        }
        for limit in ["memory.max", "memory.high"] {
            let raw = fs::read_to_string(parent.join(limit))?;
            if raw.trim() == "max" {
                continue;
            }
            let remaining = raw
                .trim()
                .parse::<i64>()?
                .checked_sub(current)
                .ok_or("Invalid cgroup memory bound")?;
            lowest = lowest.min(remaining);
            levels.push(json!({"path":parent,"limit":limit,"remaining_bytes":remaining}));
        }
    }
    let elapsed = start.elapsed();
    if elapsed > SAMPLE_WINDOW {
        return Err("Memory admission sample stale".into());
    }
    Ok(
        json!({"admitted":i128::from(lowest)-i128::from(competing)>i128::from(REQUIRED),
    "host_available_bytes":available,"finite_cgroup_bounds":levels,"competing_admission_bytes":competing,
    "required_strictly_above_bytes":REQUIRED,"sample_elapsed_ns":elapsed.as_nanos() as u64,
    "sample_boot_seconds":seconds(libc::CLOCK_BOOTTIME)?,"reservation":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_parent_high_and_strict_margin() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let parent = root.join("a");
        let leaf = parent.join("b");
        fs::create_dir_all(&leaf)?;
        let mem = root.join("meminfo");
        fs::write(&mem, "MemAvailable: 5000000 kB\n")?;
        fs::write(root.join("cgroup"), "0::/a/b\n")?;
        fs::write(
            root.join("mountinfo"),
            format!("1 2 3 / {} rw - cgroup2 cgroup rw\n", root.display()),
        )?;
        for dir in [&leaf, &parent] {
            fs::write(dir.join("memory.current"), "100")?;
            fs::write(dir.join("memory.max"), "max")?;
            fs::write(dir.join("memory.high"), "max")?;
        }
        fs::write(parent.join("memory.high"), (REQUIRED + 101).to_string())?;
        assert_eq!(sample(0, root, &mem)?["admitted"], true);
        assert_eq!(sample(1, root, &mem)?["admitted"], false);
        fs::write(root.join("cgroup"), "0::/../unknown")?;
        assert!(sample(0, root, &mem).is_err());
        Ok(())
    }
}
