use rng_batch::populated_plan::MARKER;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::{tempdir, TempDir};

const PLAN: &str = "rng-finder-plan.txt";
const SCHEMATIC: &str = "rng-combined.schematic";
const LITEMATIC: &str = "rng-combined.litematic";

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_validate-populated"))
}

fn fixture() -> (TempDir, PathBuf, PathBuf) {
    let root = tempdir().unwrap();
    let tool = root.path().join("tool");
    let artifact = root.path().join("artifact");
    fs::create_dir(&tool).unwrap();
    fs::create_dir(&artifact).unwrap();
    (root, tool, artifact)
}

fn rejected(output: Output) -> String {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn validate(tool: &Path, artifact: &Path) -> String {
    rejected(command().arg(tool).arg(artifact).output().unwrap())
}

#[test]
fn requires_two_positional_arguments() {
    for args in [vec![], vec!["tool"], vec!["tool", "artifact", "extra"]] {
        let error = rejected(command().args(args).output().unwrap());
        assert!(error.contains("Usage: validate-populated TOOL_DIRECTORY ARTIFACT_DIRECTORY"));
    }
}

#[test]
fn rejects_missing_or_ambiguous_artifacts() {
    let (_root, tool, artifact) = fixture();
    fs::write(artifact.join(PLAN), format!("{MARKER}{{}}\n")).unwrap();
    assert!(validate(&tool, &artifact).contains("Missing exact populated artifact"));
    fs::write(artifact.join(SCHEMATIC), b"schematic").unwrap();
    fs::write(artifact.join(LITEMATIC), b"litematic").unwrap();
    assert!(validate(&tool, &artifact).contains("Missing exact populated artifact"));
}

#[test]
fn requires_a_readable_plan_and_report_marker() {
    let (_root, tool, artifact) = fixture();
    fs::write(artifact.join(SCHEMATIC), b"schematic").unwrap();
    let plan = artifact.join(PLAN);
    assert!(validate(&tool, &artifact).contains(PLAN));
    fs::write(&plan, b"Iron farm plan without a populated report\n").unwrap();
    assert!(validate(&tool, &artifact).contains("Populated cleanup marker missing"));
    fs::write(&plan, [0xff]).unwrap();
    validate(&tool, &artifact);
}

#[test]
fn rejects_malformed_and_unverified_reports() {
    let (_root, tool, artifact) = fixture();
    let schematic = artifact.join(LITEMATIC);
    fs::write(&schematic, b"litematic").unwrap();
    let plan = artifact.join(PLAN);
    fs::write(&plan, format!("{MARKER}{{malformed}}\n")).unwrap();
    validate(&tool, &artifact);

    let report = format!("Fixture report\n{MARKER}{{}}\n\nOriginal plan\n").replace('\n', "\r\n");
    fs::write(&plan, &report).unwrap();
    assert!(validate(&tool, &artifact).contains("Stale populated artifact/context/profile"));
    assert_eq!(fs::read(&schematic).unwrap(), b"litematic");
    assert_eq!(fs::read_to_string(&plan).unwrap(), report);
}
