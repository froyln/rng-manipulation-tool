use super::{checkpoint, digest, dumps, emit, Result};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Value};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt,
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;

const LIMIT: usize = 4 * 1024 * 1024;
const MASK: i64 = (1 << 48) - 1;
const PROFILE: &str = "standalone-local-build-v1";
const SCHEMA: &str = "mwr-arithmetic-v1";
const NAMES: [&str; 2] = ["arithmetic-result.json", "arithmetic-result.txt"];
const SNAPSHOT: &str = "arithmetic-snapshot.json";
const LABEL: &str = "Declared-entry arithmetic";
const REQUEST_SIZE: &str = "Choose a request JSON file of at most 4 MiB. See README.md.";
const REGISTRATION_CHANGED: &str =
    "Experimental pass implementation changed; restore its registered version or review a new registration.";

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct UniqueVisitor;
        impl<'de> Visitor<'de> for UniqueVisitor {
            type Value = UniqueValue;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_string<E: de::Error>(
                self,
                value: String,
            ) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::from(value)))
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<UniqueValue, E> {
                Ok(UniqueValue(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<UniqueValue, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueValue(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<UniqueValue, A::Error> {
                let mut values = Map::new();
                while let Some((key, UniqueValue(value))) =
                    map.next_entry::<String, UniqueValue>()?
                {
                    if values.contains_key(&key) {
                        return Err(de::Error::custom(format!("duplicate JSON key: {key}")));
                    }
                    values.insert(key, value);
                }
                Ok(UniqueValue(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(UniqueVisitor)
    }
}

fn json_bytes(raw: &[u8]) -> Result<Cow<'_, [u8]>> {
    let (size, little_endian, data) = match raw {
        [0, 0, 0xfe, 0xff, rest @ ..] => (4, false, rest),
        [0xff, 0xfe, 0, 0, rest @ ..] => (4, true, rest),
        [0xfe, 0xff, rest @ ..] => (2, false, rest),
        [0xff, 0xfe, rest @ ..] => (2, true, rest),
        [0, 0, 0, _, ..] => (4, false, raw),
        [_, 0, 0, 0, ..] => (4, true, raw),
        [0, _, ..] => (2, false, raw),
        [_, 0, ..] => (2, true, raw),
        [0xef, 0xbb, 0xbf, rest @ ..] => return Ok(Cow::Borrowed(rest)),
        _ => return Ok(Cow::Borrowed(raw)),
    };
    let chunks = data.chunks_exact(size);
    if !chunks.remainder().is_empty() {
        return Err("Invalid JSON text encoding.".into());
    }
    let text = if size == 2 {
        let units = chunks
            .map(|unit| {
                let bytes = [unit[0], unit[1]];
                if little_endian {
                    u16::from_le_bytes(bytes)
                } else {
                    u16::from_be_bytes(bytes)
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&units)?
    } else {
        chunks
            .map(|unit| {
                let bytes = [unit[0], unit[1], unit[2], unit[3]];
                let codepoint = if little_endian {
                    u32::from_le_bytes(bytes)
                } else {
                    u32::from_be_bytes(bytes)
                };
                char::from_u32(codepoint).ok_or("Invalid JSON text encoding.")
            })
            .collect::<std::result::Result<String, _>>()?
    };
    Ok(Cow::Owned(text.into_bytes()))
}

fn normalize_integer_zero(bytes: &mut Cow<'_, [u8]>) {
    if !bytes.windows(2).any(|pair| pair == b"-0") {
        return;
    }
    let (mut in_string, mut escape) = (false, false);
    for i in 0..bytes.len() {
        if in_string {
            if escape {
                escape = false;
            } else if bytes[i] == b'\\' {
                escape = true;
            } else if bytes[i] == b'"' {
                in_string = false;
            }
        } else if bytes[i] == b'"' {
            in_string = true;
        } else if bytes[i..].starts_with(b"-0")
            && bytes.get(i + 2).is_none_or(|byte| {
                matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}')
            })
        {
            // Python treats bare -0 as an integer; preserve the sign of floating-point zeros.
            bytes.to_mut()[i] = b' ';
        }
    }
}

pub(crate) fn read_json(bytes: &[u8]) -> Result<Value> {
    let mut bytes = json_bytes(bytes)?;
    normalize_integer_zero(&mut bytes);
    let bytes = bytes.as_ref();
    match serde_json::from_slice::<UniqueValue>(bytes) {
        Ok(UniqueValue(value)) => Ok(value),
        Err(error) => {
            let message = error.to_string();
            if message.starts_with("recursion limit exceeded") {
                return Err("Request JSON nesting is too deep.".into());
            }
            if message.starts_with("duplicate JSON key:") {
                return Err(message
                    .rsplit_once(" at line ")
                    .map_or(message.as_str(), |(text, _)| text)
                    .into());
            }
            let line = bytes
                .split(|&byte| byte == b'\n')
                .nth(error.line().saturating_sub(1));
            if let Some(line) = line {
                let column = error.column().saturating_sub(1);
                let start = if column > 0 && line.get(column - 1) == Some(&b'-') {
                    column - 1
                } else {
                    column
                };
                let token = line.get(start..).unwrap_or_default();
                for constant in ["NaN", "Infinity", "-Infinity"] {
                    if token.starts_with(constant.as_bytes()) {
                        return Err(format!("nonfinite JSON: {constant}").into());
                    }
                }
            }
            Err(error.into())
        }
    }
}

fn read_request(path: &Path) -> Result<(PathBuf, String, Value)> {
    let path = match path.strip_prefix("~") {
        Ok(relative) => std::env::var_os("HOME").map_or_else(
            || path.to_owned(),
            |home| PathBuf::from(home).join(relative),
        ),
        Err(_) => path.to_owned(),
    };
    let path = path.canonicalize().map_err(|_| REQUEST_SIZE)?;
    let metadata = path.metadata().map_err(|_| REQUEST_SIZE)?;
    if !metadata.is_file() || metadata.len() > LIMIT as u64 {
        return Err(REQUEST_SIZE.into());
    }
    let mut bytes = Vec::new();
    File::open(&path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(REQUEST_SIZE.into());
    }
    let request = read_json(&bytes)?;
    Ok((path, digest(&bytes), request))
}

struct Profile {
    engine: PathBuf,
    fingerprint: String,
}

fn local_profile(profile: &Value) -> Result<Profile> {
    local_profile_at(crate::tool_dir(), profile)
}

fn local_profile_at(tool: &Path, profile: &Value) -> Result<Profile> {
    if profile != PROFILE {
        return Err("Expected the standalone calculator profile".into());
    }
    let repo = tool
        .parent()
        .and_then(Path::parent)
        .expect("rng_finder lives under tools");
    let registration = tool.join("target/pass.json");
    let read =
        |path: &Path| crate::read_registered(path, "Experimental pass engine/registration missing");
    let bytes = read(&registration)?;
    let record = read_json(&bytes)?;
    let files = record["files"]
        .as_object()
        .ok_or("Missing standalone calculator identity")?;
    let engine = record["arithmetic_engine"]
        .as_str()
        .ok_or("Missing arithmetic engine identity")?;
    if record["schema"] != PROFILE || !files.contains_key(engine) {
        return Err("Missing standalone calculator identity".into());
    }
    for (file, expected) in files {
        checkpoint()?;
        if digest(read(&repo.join(file))?) != *expected {
            return Err(REGISTRATION_CHANGED.into());
        }
    }
    Ok(Profile {
        engine: repo.join(engine),
        fingerprint: digest(&bytes),
    })
}

fn fields(value: &Value, required: &[&str], optional: &[&str]) -> Result<()> {
    if value.as_object().is_some_and(|map| {
        required.iter().all(|key| map.contains_key(*key))
            && map
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    }) {
        Ok(())
    } else {
        Err(format!(
            "missing or unknown fields; required: {}",
            required.join(",")
        )
        .into())
    }
}

fn number(value: &Value, low: i64, high: i64) -> Result<i64> {
    value
        .as_i64()
        .filter(|v| (low..=high).contains(v))
        .ok_or_else(|| "integer outside declared bounds".into())
}

fn decimal(value: &Value, low: i64, high: i64) -> Result<&str> {
    let text = value.as_str().ok_or("invalid decimal state/seed")?;
    match text.parse::<i64>() {
        Ok(parsed) if (low..=high).contains(&parsed) && parsed.to_string() == text => Ok(text),
        _ => Err("invalid decimal state/seed".into()),
    }
}

fn protocol(events: &Value, budget: i64) -> Result<String> {
    let events = events
        .as_array()
        .filter(|list| (1..=1000).contains(&list.len()))
        .ok_or("event count outside bounds")?;
    let mut seen = HashSet::new();
    let mut lines = format!("{budget}\n");
    for event in events {
        let id = event["id"]
            .as_str()
            .filter(|id| {
                (1..=80).contains(&id.len())
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            })
            .ok_or("invalid/duplicate event ID")?;
        if seen.contains(id) {
            return Err("invalid/duplicate event ID".into());
        }
        let owner = event["owner"]
            .as_str()
            .filter(|owner| matches!(*owner, "world" | "global"))
            .ok_or("Standalone arithmetic accepts world and global draws only")?;
        let kind = event["type"].as_str().ok_or("Unsupported event type")?;
        let line = if kind == "seed" {
            fields(event, &["id", "type", "owner", "external_seed"], &[])?;
            format!(
                "seed {}",
                decimal(&event["external_seed"], i64::MIN, i64::MAX)?
            )
        } else {
            let mut required = vec!["id", "type", "owner", "entry_state"];
            match kind {
                "next_bits" => required.push("bits"),
                "next_int" => required.push("bound"),
                "pack_walk" => required.push("position"),
                "pack_length" | "next_int_unbounded" => (),
                _ => return Err("Unsupported event type".into()),
            }
            fields(event, &required, &["continues"])?;
            let state = decimal(&event["entry_state"], 0, MASK)?;
            if let Some(continues) = event.get("continues") {
                if !continues.as_str().is_some_and(|name| seen.contains(name)) {
                    return Err("invalid continuity reference".into());
                }
            }
            match kind {
                "next_bits" => format!("bits {state} {}", number(&event["bits"], 1, 32)?),
                "next_int" => format!(
                    "int {state} {}",
                    number(&event["bound"], 1, i64::from(i32::MAX))?
                ),
                "next_int_unbounded" => format!("unbounded {state}"),
                "pack_length" if owner == "global" => format!("pack {state}"),
                "pack_length" => return Err("pack owner must be global".into()),
                "pack_walk" => {
                    let Some([x, y, z]) = event["position"]
                        .as_array()
                        .map(Vec::as_slice)
                        .filter(|_| owner == "world")
                    else {
                        return Err("invalid walk owner/position".into());
                    };
                    let pos = |value| number(value, i64::from(i32::MIN), i64::from(i32::MAX));
                    format!("walk {state} {} {} {}", pos(x)?, pos(y)?, pos(z)?)
                }
                _ => unreachable!("event kind validated above"),
            }
        };
        lines.push_str(&line);
        lines.push('\n');
        seen.insert(id);
    }
    if lines.len() > LIMIT {
        return Err("engine input limit".into());
    }
    Ok(lines)
}

fn calculate(profile: &Profile, protocol: &str) -> Result<Vec<Value>> {
    let mut input = tempfile::tempfile()?;
    input.write_all(protocol.as_bytes())?;
    input.rewind()?;
    let stdout = tempfile::tempfile()?;
    checkpoint()?;
    let mut child = Command::new(&profile.engine)
        .stdin(Stdio::from(input))
        .stdout(stdout.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| crate::engine_startup_error(&profile.engine, error))?;
    let start = Instant::now();
    let result = (|| loop {
        checkpoint()?;
        if stdout.metadata()?.len() > LIMIT as u64 {
            return Err("engine output limit".into());
        }
        if start.elapsed() >= Duration::from_secs(30) {
            return Err("Arithmetic engine timed out after 30 seconds".into());
        }
        if let Some(status) = child.wait_timeout(Duration::from_millis(25))? {
            break Ok(status);
        }
    })();
    let status = match result {
        Ok(status) => status,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    if !status.success() {
        return Err(format!(
            "Arithmetic engine {} failed with {status}",
            profile.engine.display()
        )
        .into());
    }
    let mut stdout = stdout;
    stdout.rewind()?;
    let mut raw = String::new();
    stdout.take(LIMIT as u64 + 1).read_to_string(&mut raw)?;
    if raw.len() > LIMIT {
        return Err("engine output limit".into());
    }
    raw.lines().map(|line| read_json(line.as_bytes())).collect()
}

fn results(request: &Value, fingerprint: &str, raw: Vec<Value>) -> Result<Value> {
    let mut canonical = request.clone();
    canonical.sort_all_objects();
    let mut result = json!({
        "schema": SCHEMA, "mode": "arithmetic", "profile": PROFILE,
        "input_sha256": digest(serde_json::to_vec(&canonical)?),
        "status": "arithmetic_ok", "local_build": fingerprint
    });
    let mut raw = raw.into_iter();
    let mut previous = HashMap::<&str, usize>::new();
    let mut events = Vec::<Value>::new();
    let mut consumed = 0u64;
    for event in request["events"].as_array().expect("validated event list") {
        let mut entry = raw.next().ok_or("missing engine event result")?;
        if let Some(error) = entry.get("error") {
            let error = error.as_str().ok_or("invalid engine error")?;
            if let Some(reason) = error.strip_prefix("unavailable:") {
                result["status"] = json!("unavailable");
                result["unavailable"] = json!({"event_id": event["id"], "reason": reason});
                break;
            }
            return Err(format!("engine: {error}").into());
        }
        if let Some(continuity) = event["continues"].as_str() {
            let prior = previous.get(continuity).map(|&index| &events[index]);
            if !prior.is_some_and(|value| {
                value["owner"] == event["owner"] && value["state_after"] == event["entry_state"]
            }) {
                return Err("continuity state/owner mismatch".into());
            }
        }
        consumed = consumed
            .checked_add(
                entry["raw_draws"]
                    .as_u64()
                    .ok_or("invalid engine draw count")?,
            )
            .ok_or("invalid engine draw count")?;
        let mut item = json!({
            "id": event["id"], "type": event["type"], "owner": event["owner"],
            "interpretation": "declared_entry_arithmetic"
        });
        item.as_object_mut()
            .expect("event object")
            .append(entry.as_object_mut().ok_or("invalid engine event result")?);
        previous.insert(
            event["id"].as_str().expect("validated event ID"),
            events.len(),
        );
        events.push(item);
    }
    result["events"] = json!(events);
    result["completed_raw_draws"] = json!(consumed);
    Ok(result)
}

pub fn validate_snapshot(source: &Path) -> Result<()> {
    let snapshot = read_json(&fs::read(source.join(SNAPSHOT))?)?;
    let path = snapshot["path"]
        .as_str()
        .ok_or("Missing arithmetic request path")?;
    let (_, hash, request) = read_request(Path::new(path))?;
    if hash != snapshot["request_sha256"] || request["profile"] != snapshot["profile"] {
        return Err("Request changed. Run arithmetic again before export.".into());
    }
    if local_profile(&request["profile"])?.fingerprint != snapshot["local_build"] {
        return Err("Calculator changed. Run again.".into());
    }
    fields(&snapshot["outputs"], &NAMES, &[])?;
    for name in NAMES {
        checkpoint()?;
        if digest(fs::read(source.join(name))?) != snapshot["outputs"][name] {
            return Err("Result changed. Run arithmetic again before export.".into());
        }
    }
    Ok(())
}

pub fn run(path: &Path, output: &Path) -> Result<Value> {
    emit(
        json!({"kind": "progress", "stage": "Validating explicit request and local calculator identity…"}),
    )?;
    let (path, hash, request) = read_request(path)?;
    fields(
        &request,
        &["schema", "mode", "profile", "events", "limits"],
        &[],
    )?;
    if request["schema"] != SCHEMA || request["mode"] != "arithmetic" {
        return Err("unknown schema/mode".into());
    }
    fields(&request["limits"], &["max_raw_draws"], &[])?;
    let budget = number(&request["limits"]["max_raw_draws"], 1, 100_000)?;
    let profile = local_profile(&request["profile"])?;
    let protocol = protocol(&request["events"], budget)?;
    let result = results(
        &request,
        &profile.fingerprint,
        calculate(&profile, &protocol)?,
    )?;
    if read_request(&path)?.1 != hash {
        return Err("Request changed during calculation. Run arithmetic again.".into());
    }
    if local_profile(&request["profile"])?.fingerprint != profile.fingerprint {
        return Err("Calculator changed during arithmetic.".into());
    }
    let artifact = dumps(&result, true, true) + "\n";
    let plan = format!(
        "Experimental multi-hut arithmetic — {LABEL}\nNo accepted births, yield or full-pass forecast. Local build profile and RNG states are explicit inputs.\n\n{artifact}"
    );
    let snapshot = json!({
        "path": path, "request_sha256": hash, "profile": PROFILE,
        "local_build": profile.fingerprint, "outputs": {NAMES[0]: digest(&artifact), NAMES[1]: digest(&plan)}
    });
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(output)?;
    let saved: Result<()> = (|| {
        let mut files = rng_finder::OutputFiles::default();
        files.create(&output.join(NAMES[0]), artifact)?;
        files.create(&output.join(NAMES[1]), &plan)?;
        files.create(&output.join(SNAPSHOT), dumps(&snapshot, true, false))?;
        checkpoint()?;
        files.commit();
        Ok(())
    })();
    if saved.is_err() {
        let _ = fs::remove_dir(output);
    }
    saved?;
    Ok(json!({
        "kind": "result", "plan": plan, "coordinates": [], "region": [], "index": 0,
        "requirements": [LABEL, "Local calculator identity; declared entry states only."]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_registration_and_failed_start_show_the_rust_builder() -> Result<()> {
        let repo = tempfile::tempdir()?;
        let tool = repo.path().join("tools/rng_finder");
        let missing = local_profile_at(&tool, &json!(PROFILE))
            .err()
            .expect("missing registration");
        let engine = tool.join("target/debug/examples/mwr_arithmetic");
        let profile = Profile {
            engine,
            fingerprint: String::new(),
        };
        let startup = calculate(&profile, "").unwrap_err();
        let builder =
            "cargo run --locked --manifest-path tools/rng_finder/witch/Cargo.toml --bin build-engines";
        for error in [missing, startup] {
            let message = error.to_string();
            assert!(message.contains(builder), "{message}");
            assert!(!message.contains("build_engines.py"), "{message}");
        }
        Ok(())
    }

    #[test]
    fn strict_json_rejects_nested_duplicates_and_nonfinite_constants() {
        let error = read_json(br#"{"items":[{"n":1,"\u006e":2}]}"#).unwrap_err();
        assert_eq!(error.to_string(), "duplicate JSON key: n");
        for value in ["NaN", "Infinity", "-Infinity"] {
            let raw = format!("[{value}]");
            assert_eq!(
                read_json(raw.as_bytes()).unwrap_err().to_string(),
                format!("nonfinite JSON: {value}")
            );
        }
    }

    #[test]
    fn json_text_keeps_integer_and_floating_zero_distinct() {
        let raw = r#"[-0, -0.0, "-0", "\\\"-0"]"#;
        let utf16: Vec<_> = [0xff, 0xfe]
            .into_iter()
            .chain(raw.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let parsed = read_json(&utf16).unwrap();
        assert_eq!(parsed[0].as_i64(), Some(0));
        assert_eq!(parsed[1].as_f64().unwrap().to_bits(), (-0.0f64).to_bits());
        assert_eq!(parsed[1].as_i64(), None);
        assert_eq!(parsed[2], "-0");
        assert_eq!(parsed[3], "\\\"-0");
    }

    #[test]
    fn validates_declared_operations_before_writing_engine_input() {
        let events = json!([
            {"id":"first","type":"seed","owner":"world","external_seed":"-9223372036854775808"},
            {"id":"walk","type":"pack_walk","owner":"world","entry_state":"281474976710655","position":[-2147483648,0,2147483647],"continues":"first"}
        ]);
        assert_eq!(
            protocol(&events, 50).unwrap(),
            "50\nseed -9223372036854775808\nwalk 281474976710655 -2147483648 0 2147483647\n"
        );
        for (entry, message) in [
            (
                json!({"id":"walk","type":"next_bits","owner":"world","entry_state":"0","bits":true}),
                "integer outside declared bounds",
            ),
            (
                json!({"id":"walk","type":"next_bits","owner":"world","entry_state":"-0","bits":1}),
                "invalid decimal state/seed",
            ),
            (
                json!({"id":"walk","type":"next_bits","owner":"world","entry_state":"0","bits":1,"continues":"walk"}),
                "invalid continuity reference",
            ),
        ] {
            assert_eq!(
                protocol(&json!([entry]), 2).unwrap_err().to_string(),
                message
            );
        }
    }

    #[test]
    fn budget_exhaustion_retains_completed_events_and_stable_identity() {
        let request = json!({
            "schema":SCHEMA,"mode":"arithmetic","profile":PROFILE,"limits":{"max_raw_draws":1},
            "events":[
                {"id":"draw","type":"next_int_unbounded","owner":"world","entry_state":"0"},
                {"id":"end","type":"next_int_unbounded","owner":"world","entry_state":"0"}
            ]
        });
        let result = results(
            &request,
            "fixture",
            vec![
                json!({"state_after":"11","raw_draws":1,"value":0}),
                json!({"error":"unavailable:raw_draw_budget"}),
            ],
        )
        .unwrap();
        assert_eq!(result["events"][0]["id"], "draw");
        assert_eq!(result["completed_raw_draws"], 1);
        assert_eq!(
            result["unavailable"],
            json!({"reason":"raw_draw_budget","event_id":"end"})
        );
        assert_eq!(result["status"], "unavailable");
        assert_eq!(result["local_build"], "fixture");
    }
}
