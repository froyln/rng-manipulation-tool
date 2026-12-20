//! Registered calculation produces the desktop artifacts in memory only.
use super::*;
use crate::populated::{ascii_json, canonical_json};

pub struct ArithmeticOutput {
    pub unavailable: Option<Value>,
    pub report: String,
    pub plan: String,
    pub snapshot: String,
    pub event: Value,
}

fn label(input: &Value) -> &'static str {
    if input["mode"] == "conditional_replay" {
        "Conditional supplied-outcome replay"
    } else {
        "Declared-entry arithmetic"
    }
}

pub(super) fn header(input: &Value) -> String {
    let label = label(input);
    format!("Experimental multi-hut arithmetic — {label}\nNo accepted births, yield or full-pass forecast. Laboratory profile and RNG states are explicit inputs.\n\n")
}

fn render(input: &Value, path: &Path, request_sha: &str) -> Result<ArithmeticOutput> {
    let mut result = report::calculate(input)?;
    result.sort_all_objects();
    let mut report = String::new();
    ascii_json(&serde_json::to_string_pretty(&result)?, &mut report);
    report.push('\n');
    if report.len() as u64 > JSON_LIMIT {
        return Err("arithmetic result size limit".into());
    }
    let plan = header(input) + &report;
    let snapshot = canonical_json(
        &json!({
            "path":path.to_str().ok_or("invalid arithmetic path")?,
            "request_sha256":request_sha,
            "profile":input["profile"],
            "outputs":{
                "arithmetic-result.json":format!("{:x}",Sha256::digest(&report)),
                "arithmetic-result.txt":format!("{:x}",Sha256::digest(&plan))
            }
        }),
        true,
    );
    let event = json!({"kind":"result","plan":plan,"coordinates":[],"region":[],"index":0,
        "requirements":[label(input),"Registered laboratory identity; declared entry states only."]});
    Ok(ArithmeticOutput {
        unavailable: result.get("unavailable").cloned(),
        report,
        plan,
        snapshot,
        event,
    })
}

/// Verify the independently trusted registration on both sides of calculation.
/// Never start a registered executable or publish a partial artifact.
pub fn calculate_registered(
    tool: &Path,
    expected: &str,
    request_path: &Path,
) -> Result<ArithmeticOutput> {
    calculate_with(tool, expected, request_path, |research, tool, profile| {
        verify_calculator_inputs(
            research,
            tool,
            expected,
            profile,
            super::calculator_cache()?,
        )
    })
}

/// Installation audits must diagnose the installed paths even when workers
/// have opted into a separate JDK or the preserved calculator cache.
pub fn audit_arithmetic_request(
    tool: &Path,
    expected: &str,
    request_path: &Path,
) -> Result<ArithmeticOutput> {
    calculate_with(tool, expected, request_path, |research, tool, profile| {
        verify_calculator_inputs_with(research, tool, expected, profile, false, |path| {
            Ok(path.to_owned())
        })
    })
}

fn calculate_with(
    tool: &Path,
    expected: &str,
    request_path: &Path,
    check_inputs: impl Fn(&Path, &Path, &Value) -> Result<()>,
) -> Result<ArithmeticOutput> {
    let tool = tool.canonicalize()?;
    let research = tool
        .parent()
        .and_then(Path::parent)
        .ok_or("missing checkout root")?
        .join("research/multiple-witch");
    let path = request_path.canonicalize()?;
    let (input, digest) = checked_json(&path, None)?;
    let verify = || -> Result<()> {
        let profile = pinned_profile(&research, expected, &input["profile"])?;
        laboratory::validate(&research, &profile)?;
        request::validate_replay(&input, &profile)?;
        check_inputs(&research, &tool, &profile)?;
        if request_path.canonicalize()? != path || sha_file(&path)? != digest {
            return Err("arithmetic request changed during calculation".into());
        }
        Ok(())
    };
    verify()?;
    let output = render(&input, &path, &digest)?;
    verify()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent Python json.dumps fixtures with a non-BMP profile path.
    #[test]
    fn replay_artifacts_match_python_bytes() {
        let input:Value=serde_json::from_str(r#"{"events":[{"calls":[],"evidence_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","gate":"distance","id":"oracle","native_symbol":"WorldEntitySpawner.findChunksForSpawning","supplied_outcome":false,"type":"oracle_branch"}],"limits":{"max_raw_draws":1},"mode":"conditional_replay","profile":{"manifest":"/fixture/\ud83c\udf32\u00e9.json","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"schema":"mwr-arithmetic-v1"}"#).unwrap();
        let result = render(
            &input,
            Path::new("/fixture/é.json"),
            "fc5ac8cd435811947bddd32194f73438c983e29d799c2eca2ffeb91b92ed4c45",
        )
        .unwrap();
        assert!(result.unavailable.is_none());
        let digest = |s: &str| format!("{:x}", Sha256::digest(s));
        assert_eq!(
            digest(&result.report),
            "6c9f9b8e2ab2755b36b30edcf565448b81c50c294fad7d52972aa53e8a0658ad"
        );
        assert_eq!(
            digest(&result.plan),
            "33a1d0f1c9ad453e156e7fc7396525670903fef7207f9f6bea9eae244c53ab41"
        );
        assert_eq!(
            digest(&result.snapshot),
            "f961ab20ce9568b1c4a0ab22eb9db765eb6902bcfc3bd8a68ef3d9a3823e35d1"
        );
    }
}
