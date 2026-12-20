//! Headless software readiness. Never opens a saved world or issues gameplay evidence.
use serde_json::{json, Value};
use std::{env, process::ExitCode};

const REQUIRED: [&str; 8] = [
    "Conventional",
    "Generated cleanup",
    "Native palette",
    "Quad schedules",
    "Quad perimeter",
    "Advanced Witch",
    "Explicit arithmetic",
    "Embedded workers",
];

fn ready(report: &Value) -> bool {
    report.as_object().is_some_and(|checks| {
        REQUIRED.iter().all(|key| checks.contains_key(*key))
            && checks
                .values()
                .all(|v| v.as_str().is_some_and(|s| s.starts_with("ready ")))
    })
}

pub fn run() -> ExitCode {
    let mut checks = rng_batch::preflight::standalone();
    let witch = rng_witch::preflight();
    checks
        .as_object_mut()
        .unwrap()
        .extend(witch.as_object().unwrap().clone());
    let mut overrides: Vec<_> = [
        "RNG_PYTHON_BATCH",
        "RNG_PYTHON_ASSEMBLY",
        "RNG_PYTHON_WORLD",
        "RNG_PYTHON_WITCH",
        "THREADSTONE_GENERATED_PROFILE",
        "THREADSTONE_GENERATED_BINDING",
        "RNG_EXPORT_WORKER",
    ]
    .into_iter()
    .filter(|key| env::var_os(key).is_some())
    .collect();
    if env::var_os("RNG_PYTHON_EXPORT").as_deref() == Some("1".as_ref()) {
        overrides.push("RNG_PYTHON_EXPORT");
    }
    checks["Embedded workers"] = routing_status(
        rng_batch::requires_runtime_validator(&crate::worker::tool_dir()),
        &overrides,
    );
    println!("{}", serde_json::to_string_pretty(&checks).unwrap());
    ExitCode::from(u8::from(!ready(&checks)))
}

fn routing_status(registered: bool, overrides: &[&str]) -> Value {
    if registered {
        json!("unavailable: registered runtime requires its dedicated validators")
    } else if !overrides.is_empty() {
        json!(format!(
            "unavailable: routing overrides set: {}",
            overrides.join(", ")
        ))
    } else {
        json!("ready (standalone routing)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_every_standalone_check() {
        let mut report = json!({});
        for name in REQUIRED {
            report[name] = json!("ready (test)");
        }
        assert!(ready(&report));
        for name in REQUIRED {
            let mut partial = report.clone();
            partial.as_object_mut().unwrap().remove(name);
            assert!(!ready(&partial));
            partial[name] = Value::Null;
            assert!(!ready(&partial));
            partial[name] = json!("unavailable: missing");
            assert!(!ready(&partial));
        }
    }

    #[test]
    fn registered_and_overridden_routes_are_not_standalone() {
        assert_eq!(routing_status(false, &[]), "ready (standalone routing)");
        for status in [
            routing_status(true, &[]),
            routing_status(false, &["RNG_PYTHON_BATCH"]),
        ] {
            assert!(status.as_str().unwrap().starts_with("unavailable:"));
        }
    }
}
