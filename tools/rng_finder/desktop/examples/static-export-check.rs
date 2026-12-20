//! Disposable fixture driver. The production desktop always uses its compiled tool root.
#[path = "../src/worker/export.rs"]
mod export;

fn main() -> std::process::ExitCode {
    let tool = std::env::var_os("RNG_TEST_STATIC_TOOL").expect("Missing static fixture directory");
    export::serve(std::path::Path::new(&tool))
}
