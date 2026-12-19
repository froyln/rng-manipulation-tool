use std::process::Command;

#[test]
fn production_cli_rejects_nether_roof_flag() {
    let output = Command::new(env!("CARGO_BIN_EXE_rng-finder"))
        .args(["--nether-roof", "1"])
        .output()
        .expect("run the production finder");
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Unknown option: --nether-roof"));
}
