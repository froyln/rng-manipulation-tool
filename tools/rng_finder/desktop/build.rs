use std::process::Command;

fn main() {
    for name in ["HEAD", "index"] {
        if let Ok(output) = Command::new("git").args(["rev-parse", "--git-path", name]).output() {
            if output.status.success() {
                println!("cargo:rerun-if-changed={}", String::from_utf8_lossy(&output.stdout).trim());
            }
        }
    }
    println!("cargo:rerun-if-changed=../src");
    println!("cargo:rerun-if-changed=src");
    for name in ["batch", "java_runtime", "litematic", "terrain", "witch", "worker", "world"] {
        println!("cargo:rerun-if-changed=../{name}/src");
        println!("cargo:rerun-if-changed=../{name}/Cargo.toml");
    }
    let revision = Command::new("git").args(["describe", "--always", "--dirty"])
        .output().ok().filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown-source".into());
    println!("cargo:rustc-env=RNG_BUILD_REVISION={revision}");
}
