//! Verify saved registered reports against the validated request.
use super::{draws, Result, Value};
use serde_json::json;

pub(super) fn calculate(request: &Value) -> Result<Value> {
    let replay = draws::replay(request)?;
    let status = if request["mode"] == "conditional_replay" {
        "replay_ok"
    } else {
        "arithmetic_ok"
    };
    let mut expected = json!({"schema":request["schema"],"mode":request["mode"],"profile":request["profile"],
       "input_sha256":crate::populated::request_key(request),"status":status,
       "completed_raw_draws":replay.completed,"events":replay.rows});
    if let Some(reason) = replay.unavailable {
        expected["status"] = json!("unavailable");
        expected["unavailable"] = reason;
    }
    Ok(expected)
}

pub(super) fn validate(request: &Value, result: &Value) -> Result<()> {
    if result != &calculate(request)? {
        return Err("arithmetic report differs from request replay".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
