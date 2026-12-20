//! One registered desktop JSON-lines request per process.
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [tool, pin] = args.as_slice() {
        if let Some(pin) = pin.to_str() {
            return rng_batch::registered_audit::worker::serve(std::path::Path::new(tool), pin);
        }
    }
    eprintln!("Usage: registered-arithmetic TOOL_DIRECTORY TRUSTED_PROFILE_SHA256");
    std::process::ExitCode::FAILURE
}
