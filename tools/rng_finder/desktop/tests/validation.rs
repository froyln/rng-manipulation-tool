//! Replay the recorded worker errors without an interpreter or a game runtime.
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn batch_validation_matches_recorded_events() {
    let baseline: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/workers_v1/validation.json"
    ))
    .unwrap();
    let cases = baseline["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let name = &case["name"];
        let mut child = Command::new(env!("CARGO_BIN_EXE_rng-finder-desktop"))
            .arg("--batch-worker")
            .env_clear()
            .env("PATH", "")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{}", case["request"]).unwrap();
        let output = child.wait_with_output().unwrap();
        let events = serde_json::Deserializer::from_slice(&output.stdout)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(output.status.code().unwrap(), case["exit"], "{name}");
        assert_eq!(Value::Array(events), case["events"], "{name}");
    }
}
