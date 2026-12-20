//! Report current headroom without reserving memory or starting a JVM.
#[cfg(target_os = "linux")]
fn main() -> Result<std::process::ExitCode, Box<dyn std::error::Error>> {
    let competing = std::env::args()
        .nth(1)
        .ok_or("Missing competing byte count")?
        .parse()?;
    let observation = rng_batch::native_memory::probe(competing)?;
    println!("{observation}");
    Ok(if observation["admitted"] == true {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Linux cgroup v2 is required");
    std::process::exit(1)
}
