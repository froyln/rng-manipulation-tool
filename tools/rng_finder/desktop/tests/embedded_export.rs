//! Exercise the production entry point without a display or Python.
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn embedded_worker_checks_pinned_bytes_before_committing() {
    let root = std::env::temp_dir().join(format!("rng-embedded-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&dest).unwrap();
    let data = "rng-combined.litematic";
    let plan = "rng-finder-plan.txt";
    fs::write(source.join(data), b"test").unwrap();
    for valid in [false, true] {
        fs::write(source.join(plan), if valid { "plan" } else { "changed" }).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_rng-finder-desktop"))
            .arg("--export-worker")
            .env_clear()
            .env("PATH", &root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let request = json!({
            "action":"export", "source":source, "destination":dest,
            "expected_sha256":{
                (data):"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                (plan):"64879f7d6b960a01909762d911a32d4582c20010c5641ee90278b644a9e3b525"
            }
        });
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        let output = child.wait_with_output().unwrap();
        let event: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.success(), valid, "{event}");
        if valid {
            assert_eq!(
                event,
                json!({"kind":"exported","paths":[dest.join(data),dest.join(plan)]})
            );
            assert_eq!(fs::read(dest.join(data)).unwrap(), b"test");
            assert_eq!(fs::read(dest.join(plan)).unwrap(), b"plan");
        } else {
            assert_eq!(event["kind"], "error");
            assert_eq!(dest.read_dir().unwrap().count(), 0);
        }
    }
    fs::remove_dir_all(root).unwrap();
}

fn rejected_populated_export(case: &str, plan: &str, plan_hash: &str) -> Value {
    let root = std::env::temp_dir().join(format!("rng-embedded-{}-{case}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let source = root.join("source");
    let dest = root.join("dest");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&dest).unwrap();
    fs::write(source.join("rng-combined.litematic"), b"test").unwrap();
    fs::write(source.join("rng-finder-plan.txt"), plan).unwrap();
    let request = json!({
        "action":"export", "source":source, "destination":dest, "require_populated":true,
        "expected_sha256": {
            "rng-combined.litematic":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "rng-finder-plan.txt":plan_hash,
        }
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_rng-finder-desktop"))
        .arg("--export-worker")
        .current_dir(&root)
        .env_clear()
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    let output = child.wait_with_output().unwrap();
    let destination_entries = dest.read_dir().unwrap().count();
    fs::remove_dir_all(root).unwrap();

    assert!(!output.status.success());
    assert_eq!(destination_entries, 0);
    let event: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(event["kind"], "error");
    event
}

#[test]
fn embedded_worker_rejects_missing_populated_marker() {
    let event = rejected_populated_export(
        "missing-marker",
        "plan",
        "64879f7d6b960a01909762d911a32d4582c20010c5641ee90278b644a9e3b525",
    );
    assert_eq!(
        event["message"],
        "Populated cleanup marker missing. Find the candidate again."
    );
}

#[test]
fn embedded_worker_rejects_empty_populated_metadata() {
    rejected_populated_export(
        "empty-metadata",
        "Finite populated inventory JSON:\n{}\n\nplan\n",
        "cedeb7741f510806dcb25c59cecb1c866eeb5d80dd77800484eb4dd8d0404705",
    );
}
