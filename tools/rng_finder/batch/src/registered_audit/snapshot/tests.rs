use super::check_files;
use crate::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::{tempdir, TempDir};

const SNAPSHOT: &str = "arithmetic-snapshot.json";
const RESULT_JSON: &str = "arithmetic-result.json";
const RESULT_TEXT: &str = "arithmetic-result.txt";

struct Fixture {
    _root: TempDir,
    source: PathBuf,
    request_path: PathBuf,
    profile_sha256: String,
    request: Value,
    snapshot: Value,
}

fn write(path: &Path, bytes: &[u8]) -> String {
    fs::write(path, bytes).unwrap();
    format!("{:x}", Sha256::digest(bytes))
}

impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let directory = root.path().canonicalize().unwrap();
        let source = directory.join("output");
        fs::create_dir(&source).unwrap();
        let manifest = directory.join("profile.json");
        let profile_sha256 = write(&manifest, b"{}");
        let profile = json!({"manifest":manifest,"sha256":profile_sha256});
        let request_path = directory.join("request.json");
        let request = json!({"schema":"mwr-arithmetic-v1", "mode":"arithmetic", "profile":profile,
                             "events":[{"id":"seed", "type":"seed", "owner":"world", "external_seed":"0"}],
                             "limits":{"max_raw_draws":1}});
        let request_sha256 = write(&request_path, &serde_json::to_vec(&request).unwrap());
        let result_json_sha256 = write(&source.join(RESULT_JSON), br#"{"status":"arithmetic_ok"}"#);
        let result_text_sha256 = write(&source.join(RESULT_TEXT), b"synthetic arithmetic result\n");
        let snapshot = json!({"path":request_path, "request_sha256":request_sha256, "profile":profile,
                              "outputs":{(RESULT_JSON):result_json_sha256, (RESULT_TEXT):result_text_sha256}});
        let fixture = Self {
            _root: root,
            source,
            request_path,
            profile_sha256,
            request,
            snapshot,
        };
        fixture.write_snapshot();
        fixture
    }

    fn write_snapshot(&self) {
        fs::write(
            self.source.join(SNAPSHOT),
            serde_json::to_vec(&self.snapshot).unwrap(),
        )
        .unwrap();
    }

    fn check(&self) -> Result<(Value, String)> {
        check_files(&self.source, &self.profile_sha256)
    }
}

#[test]
fn returns_the_verified_request() {
    let fixture = Fixture::new();
    let (request, snapshot_sha256) = fixture.check().unwrap();
    assert_eq!(request, fixture.request);
    let bytes = fs::read(fixture.source.join(SNAPSHOT)).unwrap();
    assert_eq!(snapshot_sha256, format!("{:x}", Sha256::digest(bytes)));
}

#[test]
fn rejects_missing_extra_and_parent_traversal_output_keys() {
    let mut fixture = Fixture::new();
    let original = fixture.snapshot["outputs"].clone();

    fixture.snapshot["outputs"]
        .as_object_mut()
        .unwrap()
        .remove(RESULT_TEXT);
    fixture.write_snapshot();
    assert!(fixture.check().is_err());

    fixture.snapshot["outputs"] = original;
    let extra = write(&fixture.source.join("extra.txt"), b"extra bytes");
    fixture.snapshot["outputs"]["extra.txt"] = json!(extra);
    fixture.write_snapshot();
    assert!(fixture.check().is_err());

    let outside = fixture.source.parent().unwrap().join("outside.txt");
    let outside_digest = write(&outside, b"outside bytes");
    let result_digest = fixture.snapshot["outputs"][RESULT_JSON].clone();
    fixture.snapshot["outputs"] =
        json!({(RESULT_JSON):result_digest, "../outside.txt":outside_digest});
    fixture.write_snapshot();
    assert!(fixture.check().is_err());
}

#[test]
fn rejects_profile_mismatches_and_changed_requests() {
    let mut fixture = Fixture::new();
    assert!(check_files(&fixture.source, &"0".repeat(64)).is_err());
    fs::write(&fixture.request_path, b"{}").unwrap();
    assert!(fixture.check().is_err());

    fixture.request["profile"]["manifest"] = json!(fixture.source.join("other-profile.json"));
    fixture.snapshot["request_sha256"] = json!(write(
        &fixture.request_path,
        &serde_json::to_vec(&fixture.request).unwrap()
    ));
    fixture.write_snapshot();
    assert!(fixture.check().is_err());
}

#[test]
fn rejects_tampered_output_bytes() {
    for name in [RESULT_JSON, RESULT_TEXT] {
        let fixture = Fixture::new();
        fs::write(fixture.source.join(name), b"tampered bytes").unwrap();
        assert!(fixture.check().is_err(), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn rejects_a_link_to_matching_result_bytes() {
    let fixture = Fixture::new();
    let result = fixture.source.join(RESULT_JSON);
    let elsewhere = fixture.source.parent().unwrap().join("identical.json");
    fs::rename(&result, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &result).unwrap();
    assert!(fixture.check().is_err());
}

#[test]
fn rejects_duplicate_keys_in_the_snapshot_and_request() {
    let mut fixture = Fixture::new();
    let duplicate = serde_json::to_string(&fixture.snapshot).unwrap().replacen(
        &format!("\"{RESULT_JSON}\":"),
        &format!(
            "\"{RESULT_JSON}\":{},\"{RESULT_JSON}\":",
            fixture.snapshot["outputs"][RESULT_JSON]
        ),
        1,
    );
    fs::write(fixture.source.join(SNAPSHOT), duplicate).unwrap();
    assert!(fixture.check().is_err());

    let duplicate = serde_json::to_string(&fixture.request).unwrap().replacen(
        "\"mode\":",
        "\"mode\":\"arithmetic\",\"mode\":",
        1,
    );
    fixture.snapshot["request_sha256"] = json!(write(&fixture.request_path, duplicate.as_bytes()));
    fixture.write_snapshot();
    assert!(fixture.check().is_err());
}
