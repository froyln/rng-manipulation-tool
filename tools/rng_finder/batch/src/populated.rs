//! Request construction and sealed inputs for finite Minecraft population.

use crate::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt::Write,
    fs,
    path::{Component, Path, PathBuf},
};

const REGISTRATION: &str = "populated-reference-binding.json";
const REGISTRATION_SHA256: &str =
    "e41d5e1fce92ac10336dc4af00e5fc93191b0e57455645c7f91117871bd9ec8a";
const SEAL_SHA256: &str = "14ae8ebc41796874f91ad9d289aa2e475607104ec09f722448e4403f50f04ffa";
const BORDER_ERROR: &str =
    "Finite population domain crosses the supported Overworld coordinate border";

fn digest(raw: &[u8]) -> String {
    format!("{:x}", Sha256::digest(raw))
}

fn checked_bytes(path: &Path, expected: &str, message: &str) -> Result<Vec<u8>> {
    if !path.is_file() {
        return Err(message.into());
    }
    let raw = fs::read(path)?;
    if digest(&raw) != expected {
        return Err(message.into());
    }
    Ok(raw)
}

fn parse_registration(raw: &[u8]) -> Result<Value> {
    let value: Value = serde_json::from_slice(raw)?;
    if value["schema"] != "p01-immutable-evidence-locator-v1" || value["cache_active"] != false {
        return Err("Populated registration schema/activation mismatch".into());
    }
    Ok(value)
}

/// Read the named immutable locator using the released byte identity.
pub fn registration(tool: &Path) -> Result<Value> {
    parse_registration(&checked_bytes(
        &tool.join(REGISTRATION),
        REGISTRATION_SHA256,
        "Named populated registration missing or changed",
    )?)
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("Missing or invalid population field: {field}").into())
}

fn evidence_directory(registered: &Value) -> Result<&Path> {
    Ok(Path::new(string(registered, "evidence_directory")?))
}

fn sealed_identity(registered: &Value, seal_sha: &str, registration_sha: &str) -> Result<Value> {
    let directory = evidence_directory(registered)?;
    let missing =
        "Named populated evidence missing or changed; external immutable reference required";
    if registered["seal_sha256"] != seal_sha {
        return Err(missing.into());
    }
    let seal: Value = serde_json::from_slice(&checked_bytes(
        &directory.join("B-seal.json"),
        seal_sha,
        missing,
    )?)?;
    let mismatch = "Populated evidence receipt/runtime/profile identity mismatch";
    for key in [
        "receipt_path",
        "receipt_sha256",
        "producer_identity",
        "runtime_id",
    ] {
        if seal.get(key).is_none() || seal[key] != registered[key] {
            return Err(mismatch.into());
        }
    }
    checked_bytes(
        &directory.join("profile-complete.json"),
        string(registered, "runtime_profile_sha256")?,
        mismatch,
    )?;
    Ok(json!({
        "reference": "P01-finite-populated-B",
        "seal_sha256": seal_sha,
        "receipt_sha256": seal["receipt_sha256"],
        "producer": seal["producer_identity"],
        "registration_sha256": registration_sha,
        "target_contract": "Only complete target columns present in a validated immutable reference; implementation hard bound64; no automatic native generation enabled.",
        "cleanup_ready": false,
        "rng_sync_proven": false,
        "target_influence_closed": false
    }))
}

/// Verify the named static seal and profile and return their public identity.
pub fn identity(tool: &Path) -> Result<Value> {
    sealed_identity(&registration(tool)?, SEAL_SHA256, REGISTRATION_SHA256)
}

fn check_reference_sources(tool: &Path, registered: &Value) -> Result<()> {
    let dependencies = registered["local_dependency_sha256"]
        .as_object()
        .ok_or("Missing registered populated decoder dependencies")?;
    for (name, expected) in dependencies {
        let message = format!("Registered populated decoder dependency missing/changed: {name}");
        checked_bytes(
            &tool.join(format!("{name}.py")),
            expected.as_str().ok_or(message.as_str())?,
            &message,
        )?;
    }
    let loader = Path::new(string(registered, "runtime_loader_path")?);
    let message = "Registered populated loader missing/changed";
    if loader.parent() != Some(evidence_directory(registered)?) {
        return Err(message.into());
    }
    checked_bytes(
        loader,
        string(registered, "runtime_loader_sha256")?,
        message,
    )?;
    Ok(())
}

/// Check the static identity plus the source files named by its locator.
pub fn verify_reference_sources(tool: &Path) -> Result<Value> {
    let registered = registration(tool)?;
    let binding = sealed_identity(&registered, SEAL_SHA256, REGISTRATION_SHA256)?;
    check_reference_sources(tool, &registered)?;
    Ok(binding)
}

/// Build the sorted request and bounded native generation domain.
pub fn request(seed: i64, columns: &[[i64; 3]], producer: &Value) -> Result<Value> {
    if columns.is_empty() {
        return Err("Nonempty integer (chunk X, Y limit, chunk Z) targets required".into());
    }
    let farm = farm(producer);
    let target_cap = match farm {
        Some(farm) => farm["target_cap"]
            .as_u64()
            .ok_or("Missing or invalid population target cap")?,
        None => 64,
    };
    if columns.len() as u64 > target_cap {
        return Err(format!(
            "Populated footprint requires {} target columns, cap {target_cap}. Reduce the requested footprint.",
            columns.len(),
        ).into());
    }
    let mut columns = columns.to_vec();
    columns.sort_unstable_by_key(|&[x, _, z]| (x, z));
    if columns
        .windows(2)
        .any(|pair| (pair[0][0], pair[0][2]) == (pair[1][0], pair[1][2]))
    {
        return Err("Duplicate populated target column".into());
    }
    if columns.iter().any(|row| !(0..=256).contains(&row[1])) {
        return Err("Unsupported Y prefix".into());
    }
    let [x0, z0, x1, z1] = rectangle(&columns);
    let width = (i128::from(x1) - i128::from(x0) + 1) as u128;
    let length = (i128::from(z1) - i128::from(z0) + 1) as u128;
    let area = width.saturating_mul(length);
    if farm.is_none() && area > 64 {
        return Err(format!(
            "{} targets require a {area}-column native snapshot rectangle, cap 64. Reduce the target span.",
            columns.len(),
        ).into());
    }

    // Source-bound lake writes and log callbacks reach [-4, 34] blocks.
    // Extend the intersecting chunks for east/south population readiness.
    const FIRST: i128 = -(34 / 16);
    const LAST: i128 = (15 + 4) / 16 + 1;
    let extend = |x0: i64, z0: i64, x1: i64, z1: i64| {
        (i128::from(x0) + FIRST..=i128::from(x1) + LAST).flat_map(move |x| {
            (i128::from(z0) + FIRST..=i128::from(z1) + LAST).map(move |z| (x, z))
        })
    };
    let domain: BTreeSet<_> = if farm.is_some() {
        columns
            .iter()
            .flat_map(|&[x, _, z]| extend(x, z, x, z))
            .collect()
    } else {
        extend(x0, z0, x1, z1).collect()
    };
    if domain.len() > 512 {
        return Err(format!(
            "Population requires {} external chunks, cap 512. Reduce the target span.",
            domain.len()
        )
        .into());
    }
    let bounds = -1_875_000..1_875_000;
    if domain
        .iter()
        .any(|(x, z)| !bounds.contains(x) || !bounds.contains(z))
    {
        return Err(BORDER_ERROR.into());
    }
    let external_requests: Vec<_> = domain
        .into_iter()
        .map(|(x, z)| [x as i64, z as i64])
        .collect();
    Ok(json!({
        "schema": if farm.is_some() { "p01-populated-request-v3" } else { "p01-populated-request-v2" },
        "seed": seed.to_string(),
        "columns": columns,
        "snapshot_rectangle": farm.is_none().then_some([x0, z0, x1, z1]),
        "external_requests": external_requests,
        "producer": producer,
        "order": "ascending X then Z",
        "cleanup_ready": false,
        "target_influence_closed": false
    }))
}

fn farm(producer: &Value) -> Option<&Value> {
    producer["farm"]
        .as_object()
        .filter(|farm| !farm.is_empty())
        .map(|_| &producer["farm"])
}

fn rectangle(columns: &[[i64; 3]]) -> [i64; 4] {
    let [x, _, z] = columns[0];
    columns
        .iter()
        .fold([x, z, x, z], |[x0, z0, x1, z1], &[x, _, z]| {
            [x0.min(x), z0.min(z), x1.max(x), z1.max(z)]
        })
}

fn json_string(text: &str, output: &mut String) {
    ascii_json(&serde_json::to_string(text).expect("JSON string"), output);
}

pub(crate) fn ascii_json(json: &str, output: &mut String) {
    for character in json.chars() {
        if character < '\u{7f}' {
            output.push(character);
        } else {
            for unit in character.encode_utf16(&mut [0; 2]) {
                write!(output, "\\u{unit:04x}").expect("write to String");
            }
        }
    }
}

fn write_json(value: &Value, spaced: bool, output: &mut String) {
    match value {
        Value::Object(map) => {
            output.push('{');
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_unstable_by_key(|(a, _)| *a);
            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index > 0 {
                    output.push_str(if spaced { ", " } else { "," });
                }
                json_string(key, output);
                output.push_str(if spaced { ": " } else { ":" });
                write_json(value, spaced, output);
            }
            output.push('}');
        }
        Value::Array(items) => {
            output.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    output.push_str(if spaced { ", " } else { "," });
                }
                write_json(item, spaced, output);
            }
            output.push(']');
        }
        Value::String(text) => json_string(text, output),
        Value::Number(number) if number.is_f64() => {
            // serde_json emits shortest, round-to-even decimal digits. Normalize
            // its exponent spelling and switch to notation at Python's cutoff.
            let text = number.to_string();
            if let Some((mantissa, exponent)) = text.split_once('e') {
                let exponent: i32 = exponent.parse().expect("formatted float exponent");
                write!(output, "{mantissa}e{exponent:+03}").expect("write to String");
            } else if let Some(fraction) = text.trim_start_matches('-').strip_prefix("0.0000") {
                let digits = fraction.trim_start_matches('0');
                let (first, rest) = digits.split_at(1);
                let exponent = fraction.len() - digits.len() + 5;
                if text.starts_with('-') {
                    output.push('-');
                }
                output.push_str(first);
                if !rest.is_empty() {
                    output.push('.');
                    output.push_str(rest);
                }
                write!(output, "e-{exponent:02}").expect("write to String");
            } else {
                output.push_str(&text);
            }
        }
        _ => write!(output, "{value}").expect("write to String"),
    }
}

/// Match the Python receipt writer's sorted ASCII JSON serialization.
pub fn canonical_json(value: &Value, spaced: bool) -> String {
    let mut output = String::new();
    write_json(value, spaced, &mut output);
    output
}

/// Return the existing compact, ASCII-escaped request identity.
pub fn request_key(value: &Value) -> String {
    digest(canonical_json(value, false).as_bytes())
}

fn remap_installed(logical: &Path, home: &Path) -> Result<PathBuf> {
    let data = home.join(".local/share/rng-finder");
    let Ok(relative) = logical.strip_prefix(data.join("receipts")) else {
        return Ok(logical.into());
    };
    if relative
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return Err("Invalid runtime receipt path".into());
    }
    Ok(data.join("runtime").join(relative))
}

pub fn installed(logical: &Path) -> Result<PathBuf> {
    if let Some(home) = std::env::home_dir() {
        return remap_installed(logical, &home);
    }
    Ok(logical.into())
}

fn path_string(path: &Path) -> Result<String> {
    Ok(path.to_str().ok_or("Population path is not UTF-8")?.into())
}

fn installed_string(path: &str) -> Result<String> {
    path_string(&installed(Path::new(path))?)
}

/// Serialize a validated request; execution and resource ownership stay with its caller.
pub fn native_command(value: &Value, package: &Value, output: &Path) -> Result<Vec<String>> {
    let columns: Vec<[i64; 3]> = serde_json::from_value(value["columns"].clone())?;
    if columns.is_empty() {
        return Err("Nonempty integer (chunk X, Y limit, chunk Z) targets required".into());
    }
    let external: Vec<[i64; 2]> = serde_json::from_value(value["external_requests"].clone())?;
    let package_output = installed(Path::new(string(package, "output")?))?;
    let original = fs::read_to_string(package_output.join("B-agent.properties"))?;
    let mut properties: BTreeMap<String, String> = original
        .lines()
        .map(|line| {
            line.split_once('=')
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .ok_or("Invalid native population agent property")
        })
        .collect::<std::result::Result<_, _>>()?;
    let native = path_string(&output.join("native"))?;
    properties.insert(
        "trace".into(),
        path_string(&output.join("native/trace.bin"))?,
    );
    for key in ["context", "storageTables"] {
        if let Some(value) = properties.get_mut(key) {
            *value = installed_string(value)?;
        }
    }
    let farm = farm(&value["producer"]);
    if farm.is_some() {
        properties.retain(|key, value| {
            let name = value.split('#').next().expect("at least one part");
            !key.starts_with("observe.") || matches!(name, "generate" | "populate")
        });
    }

    let symbols = path_string(&package_output.join("mapped.properties"))?;
    let requests_path = output.join("requests.csv");
    let props_path = output.join("agent.properties");
    let mut libraries = Vec::new();
    if let Some(farm) = farm {
        libraries.push(string(farm, "classes")?.to_owned());
    }
    libraries.extend([
        installed_string(string(&package["class_directories"], "mapped")?)?,
        installed_string(string(package, "asm")?)?,
        installed_string(string(package, "mapped")?)?,
    ]);
    let cpu = if farm.is_some_and(|farm| farm["snapshot_scope"] == "all-loaded-v2") {
        "--cpu=245:245"
    } else {
        "--cpu=365:365"
    };
    let agent = installed_string(string(&package["agent_jars"], "mapped")?)?;
    let mut command: Vec<String> = [
        "/usr/bin/taskset",
        "--cpu-list",
        "0,1",
        "/usr/bin/prlimit",
        cpu,
        "--",
        "/usr/lib/jvm/java-8-openjdk/bin/java",
        "-Xmx768m",
        "-XX:+UseSerialGC",
        "-XX:-TieredCompilation",
        "-XX:CICompilerCount=2",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    command.extend([
        format!("-javaagent:{agent}={}", path_string(&props_path)?),
        "-cp".into(),
        libraries.join(":"),
    ]);

    let seed = string(value, "seed")?.to_owned();
    let requests = path_string(&requests_path)?;
    let mut files = vec![
        (
            output.join("request.json"),
            format!("{}\n", canonical_json(value, true)),
        ),
        (
            requests_path,
            external.iter().map(|[x, z]| format!("{x},{z}\n")).collect(),
        ),
        (
            props_path,
            properties
                .iter()
                .map(|(key, value)| format!("{key}={value}\n"))
                .collect(),
        ),
    ];
    if let Some(farm) = farm {
        let targets = output.join("targets.csv");
        command.extend([
            "P01FarmRun".into(),
            symbols,
            native,
            seed,
            requests,
            path_string(&targets)?,
        ]);
        files.push((
            targets,
            columns
                .iter()
                .map(|[x, _, z]| format!("{x},{z}\n"))
                .collect(),
        ));
        if farm["fluid_closure"] == "native-frontier-v1" {
            let limits = output.join("limits.csv");
            command.push(path_string(&limits)?);
            files.push((
                limits,
                columns
                    .iter()
                    .map(|[x, y, z]| format!("{x},{y},{z}\n"))
                    .collect(),
            ));
        }
    } else {
        let [x0, z0, x1, z1] = rectangle(&columns);
        command.extend(["P01Run".into(), symbols, "mapped".into(), native, seed]);
        command.extend([x0, z0, x1, z1].into_iter().map(|n| n.to_string()));
        command.push(requests);
    }

    fs::create_dir(output)?;
    for (path, contents) in files {
        fs::write(path, contents)?;
    }
    Ok(command)
}

struct Prepared<T, V> {
    key: String,
    result: T,
    verify: V,
}

/// The two most recently inserted complete requests, scoped to one caller.
pub struct PreparationCache<T, V = Box<dyn Fn() -> Result<()>>> {
    entries: VecDeque<Prepared<T, V>>,
}

impl<T, V> Default for PreparationCache<T, V> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }
}

impl<T, V: Fn() -> Result<()>> PreparationCache<T, V> {
    pub fn remove(&mut self, key: &str) {
        self.entries.retain(|item| item.key != key);
    }

    /// Check identities on cache hits and before inserting a fresh result.
    pub fn prepare(
        &mut self,
        value: &Value,
        executor: impl FnOnce(&Value) -> Result<(T, V)>,
        complete: impl FnOnce(&T) -> bool,
        cancelled: impl Fn() -> bool,
        progress: impl FnOnce(&str),
        check: impl Fn() -> Result<()>,
    ) -> Result<(&T, bool)> {
        let key = request_key(value);
        check()?;
        if cancelled() {
            return Err("Population preparation cancelled".into());
        }
        if let Some(index) = self.entries.iter().position(|item| item.key == key) {
            let item = &self.entries[index];
            (item.verify)()?;
            check()?;
            return Ok((&item.result, true));
        }
        progress("Preparing finite native population");
        let (result, verify) = executor(value)?;
        if cancelled() || !complete(&result) {
            return Err("Incomplete/cancelled reference cannot enter cache".into());
        }
        verify()?;
        check()?;
        if self.entries.len() >= 2 {
            self.entries.pop_front();
        }
        self.entries.push_back(Prepared {
            key,
            result,
            verify,
        });
        Ok((&self.entries.back().expect("inserted item").result, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    use tempfile::tempdir;

    #[test]
    fn request_json_preserves_python_float_rounding_and_notation() {
        assert_eq!(
            canonical_json(
                &json!([1_059_438_285_926_254_f64 + 0.25, -0.0000125, 0.0001]),
                false
            ),
            "[1059438285926254.2,-1.25e-05,0.0001]"
        );
    }

    #[test]
    fn request_matches_python_order_domains_and_keys() {
        let value = request(
            i64::MIN,
            &[[2, 256, 1], [-1, 0, 0], [-1, 17, 1]],
            &json!({"name": "café\u{7f}雪🐱", "float": [1e-8, -0.0, 1e16]}),
        )
        .unwrap();
        assert_eq!(value["seed"], "-9223372036854775808");
        assert_eq!(
            value["columns"],
            json!([[-1, 0, 0], [-1, 17, 1], [2, 256, 1]])
        );
        assert_eq!(value["snapshot_rectangle"], json!([-1, 0, 2, 1]));
        let external = value["external_requests"].as_array().unwrap();
        assert_eq!(external.len(), 48);
        assert_eq!(external[0], json!([-3, -2]));
        assert_eq!(external[47], json!([4, 3]));
        assert_eq!(
            request_key(&value),
            "7ac58a4d119f2316012568dd4bc1b40324fdcc68ac0ab95d24b6a158d70386cd"
        );

        let farm = request(
            42,
            &[[20, 64, -30], [0, 256, 0]],
            &json!({"farm": {"target_cap": 208}}),
        )
        .unwrap();
        assert_eq!(farm["snapshot_rectangle"], Value::Null);
        assert_eq!(farm["external_requests"].as_array().unwrap().len(), 50);
        assert_eq!(
            request_key(&farm),
            "96cad744289d3990f2d8dda593c16215131e63efca6f9291bb6ec5d15eb1af02"
        );
    }

    #[test]
    fn request_rejects_ineligible_targets_before_serialization() {
        let producer = json!({});
        let rejected = |columns: &[[i64; 3]], reason: &str| {
            assert!(request(42, columns, &producer)
                .unwrap_err()
                .to_string()
                .contains(reason));
        };
        rejected(&[], "Nonempty integer");
        rejected(&[[0, 0, 0], [0, 9, 0]], "Duplicate populated target column");
        rejected(&[[0, 257, 0]], "Unsupported Y prefix");
        rejected(
            &[[0, 0, 0], [8, 0, 7]],
            "72-column native snapshot rectangle",
        );
        rejected(&[[i64::MAX, 0, i64::MIN]], BORDER_ERROR);
        rejected(&[[0, 1, 1]; 65], "cap 64");
        rejected(&[[1_874_998, 0, 0]], BORDER_ERROR);
        assert!(request(42, &[[1_874_997, 256, -1_874_998]], &producer).is_ok());

        let columns: Vec<_> = (0..21).map(|i| [i * 5, 0, 0]).collect();
        let error = request(42, &columns, &json!({"farm": {"target_cap": 208}})).unwrap_err();
        assert!(error.to_string().contains("525 external chunks"));
    }

    #[test]
    fn checked_static_inputs_reject_drift() {
        let tool = tempdir().unwrap();
        let directory = tempdir().unwrap();
        let profile = b"{\"profile\":\"fixture\"}";
        let seal = json!({
            "receipt_path": "/example/receipt",
            "receipt_sha256": "fixture digest",
            "producer_identity": {"seed": -42},
            "runtime_id": "fixture runtime"
        });
        let seal_bytes = serde_json::to_vec(&seal).unwrap();
        let seal_sha = digest(&seal_bytes);
        let loader = directory.path().join("loader.py");
        fs::write(directory.path().join("B-seal.json"), seal_bytes).unwrap();
        fs::write(directory.path().join("profile-complete.json"), profile).unwrap();
        fs::write(&loader, b"registered loader bytes").unwrap();
        let source = tool.path().join("decoder.py");
        fs::write(&source, b"registered decoder bytes").unwrap();
        let registered = json!({
            "schema": "p01-immutable-evidence-locator-v1",
            "cache_active": false,
            "evidence_directory": directory.path(),
            "seal_sha256": seal_sha,
            "receipt_path": seal["receipt_path"],
            "receipt_sha256": seal["receipt_sha256"],
            "producer_identity": seal["producer_identity"],
            "runtime_id": seal["runtime_id"],
            "runtime_profile_sha256": digest(profile),
            "local_dependency_sha256": {"decoder": digest(b"registered decoder bytes")},
            "runtime_loader_path": loader,
            "runtime_loader_sha256": digest(b"registered loader bytes")
        });
        let registration_bytes = canonical_json(&registered, false);
        assert_eq!(
            parse_registration(registration_bytes.as_bytes()).unwrap(),
            registered
        );
        let registration_sha = digest(registration_bytes.as_bytes());
        let identity = sealed_identity(&registered, &seal_sha, &registration_sha).unwrap();
        assert_eq!(identity["producer"], json!({"seed": -42}));
        assert_eq!(identity["cleanup_ready"], false);
        assert!(check_reference_sources(tool.path(), &registered).is_ok());

        let mut changed = registered.clone();
        changed["runtime_id"] = json!("changed");
        assert!(sealed_identity(&changed, &seal_sha, &registration_sha).is_err());
        changed["cache_active"] = json!(true);
        assert!(parse_registration(canonical_json(&changed, false).as_bytes()).is_err());
        fs::write(&loader, b"changed").unwrap();
        assert!(check_reference_sources(tool.path(), &registered)
            .unwrap_err()
            .to_string()
            .contains("loader"));
        fs::write(&source, b"changed").unwrap();
        assert!(check_reference_sources(tool.path(), &registered)
            .unwrap_err()
            .to_string()
            .contains("decoder"));
        fs::write(directory.path().join("profile-complete.json"), b"changed").unwrap();
        assert!(sealed_identity(&registered, &seal_sha, &registration_sha).is_err());
        assert!(registration(tool.path()).is_err());
        fs::write(tool.path().join(REGISTRATION), registration_bytes).unwrap();
        assert!(registration(tool.path()).is_err());
    }

    #[test]
    fn native_command_writes_frozen_options_and_versioned_inputs() {
        let root = tempdir().unwrap();
        let original = "trace=old-path\nstorageTables=/asset/tables\ncontext=/asset/context\nobserve.3=generate#yes\nobserve.2=other#yes\nobserve.1=populate#yes\nworldHook=enabled\n";
        fs::write(root.path().join("B-agent.properties"), original).unwrap();
        let package = json!({
            "output": root.path(), "class_directories": {"mapped": "/asset/classes"},
            "asm": "/asset/asm.jar", "mapped": "/asset/mapped.jar",
            "agent_jars": {"mapped": "/asset/agent.jar"}
        });
        let farm = json!({"farm": {
            "target_cap": 208, "classes": "/asset/farm-classes",
            "fluid_closure": "native-frontier-v1", "snapshot_scope": "all-loaded-v2"
        }});
        let columns = [[3, 18, 1], [-2, 256, -1]];
        let output = root.path().join("farm");
        let request_value = request(-42, &columns, &farm).unwrap();
        let farm_command = native_command(&request_value, &package, &output).unwrap();
        let read = |name| fs::read_to_string(output.join(name)).unwrap();
        assert_eq!(farm_command[4], "--cpu=245:245");
        assert_eq!(
            farm_command[13],
            "/asset/farm-classes:/asset/classes:/asset/asm.jar:/asset/mapped.jar"
        );
        assert_eq!(farm_command[14], "P01FarmRun");
        assert_eq!(
            farm_command.last().unwrap(),
            output.join("limits.csv").to_str().unwrap()
        );
        assert_eq!(
            read("request.json"),
            format!("{}\n", canonical_json(&request_value, true))
        );
        assert_eq!(read("targets.csv"), "-2,-1\n3,1\n");
        assert_eq!(read("limits.csv"), "-2,256,-1\n3,18,1\n");
        assert!(read("requests.csv").starts_with("-4,-3\n-4,-2\n"));
        assert!(read("requests.csv").ends_with("5,3\n"));
        assert_eq!(read("agent.properties"), format!(
            "context=/asset/context\nobserve.1=populate#yes\nobserve.3=generate#yes\nstorageTables=/asset/tables\ntrace={}\nworldHook=enabled\n",
            output.join("native/trace.bin").display()
        ));
        assert!(native_command(&request_value, &package, &output).is_err());

        let output = root.path().join("fixed");
        let value = request(-42, &columns, &json!({})).unwrap();
        let command = native_command(&value, &package, &output).unwrap();
        assert_eq!(command[4], "--cpu=365:365");
        assert_eq!(command[14], "P01Run");
        assert_eq!(command[16], "mapped");
        assert_eq!(&command[18..23], ["-42", "-2", "-1", "3", "1"]);
        assert!(fs::read_to_string(output.join("agent.properties"))
            .unwrap()
            .contains("observe.2=other"));
        assert!(!output.join("targets.csv").exists());
        assert!(!output.join("limits.csv").exists());
    }

    #[test]
    fn receipt_relocation_rejects_parent_traversal() {
        let home = Path::new("/fixture");
        let root = home.join(".local/share/rng-finder");
        assert_eq!(
            remap_installed(&root.join("receipts/profile/asset"), home).unwrap(),
            root.join("runtime/profile/asset")
        );
        assert!(remap_installed(&root.join("receipts/profile/../asset"), home).is_err());
        let other = root.join("receipts-other/asset");
        assert_eq!(remap_installed(&other, home).unwrap(), other);
    }

    #[test]
    fn preparation_checks_every_hit_and_caches_only_complete_results() {
        let mut cache = PreparationCache::<Value>::default();
        let executions = Cell::new(0);
        let verifications = Rc::new(Cell::new(0));
        let current = Rc::new(Cell::new(true));
        let checks = Cell::new(0);
        let executor = |value: &Value| {
            executions.set(executions.get() + 1);
            let (verifications, current) = (verifications.clone(), current.clone());
            let verify: Box<dyn Fn() -> Result<()>> = Box::new(move || {
                verifications.set(verifications.get() + 1);
                current
                    .get()
                    .then_some(())
                    .ok_or_else(|| "identity drift".into())
            });
            Ok((value.clone(), verify))
        };
        let complete = |value: &Value| value["complete"] == true;
        let check = || {
            checks.set(checks.get() + 1);
            Ok(())
        };
        let progress = |message: &str| assert_eq!(message, "Preparing finite native population");
        let cancelled = || false;
        let first = json!({"id": 1, "complete": true});
        for hit in [false, true] {
            let (result, was_hit) = cache
                .prepare(&first, executor, complete, cancelled, progress, check)
                .unwrap();
            assert_eq!(result, &first);
            assert_eq!(was_hit, hit);
        }
        assert_eq!(executions.get(), 1);
        assert_eq!(verifications.get(), 2);
        assert_eq!(checks.get(), 4);
        current.set(false);
        let error = cache
            .prepare(&first, executor, complete, cancelled, progress, check)
            .unwrap_err();
        assert_eq!(error.to_string(), "identity drift");
        assert_eq!(executions.get(), 1);
        current.set(true);
        assert!(cache
            .prepare(&first, executor, complete, || true, progress, check)
            .is_err());
        assert_eq!(executions.get(), 1);

        let incomplete = json!({"id": 2, "complete": false});
        assert!(cache
            .prepare(&incomplete, executor, complete, cancelled, progress, check)
            .is_err());
        assert_eq!(verifications.get(), 3);
        let second = json!({"id": 3, "complete": true});
        let third = json!({"id": 4, "complete": true});
        for value in [&second, &third, &first] {
            assert!(
                !cache
                    .prepare(value, executor, complete, cancelled, progress, check)
                    .unwrap()
                    .1
            );
        }
        cache.remove(&request_key(&third));
        assert!(
            !cache
                .prepare(&third, executor, complete, cancelled, progress, check)
                .unwrap()
                .1
        );
    }
}
