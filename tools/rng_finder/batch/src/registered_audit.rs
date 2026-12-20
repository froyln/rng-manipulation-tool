//! Read-only audit of externally installed, registered runtime identities.

mod calculation;
mod chunk;
pub use calculation::{audit_arithmetic_request, calculate_registered, ArithmeticOutput};
mod draws;
mod laboratory;
mod report;
mod request;
mod snapshot;
pub mod worker;

pub use snapshot::audit_arithmetic_snapshot;

use crate::Result;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const EXTERNAL_BINDING_COUNT: usize = 44;
const JSON_LIMIT: u64 = 4 * 1024 * 1024;
const NEEDED_SOURCES: [&str; 9] = [
    "arithmetic.py",
    "arithmetic_study.py",
    "stage3.py",
    "ArithmeticNative.java",
    "stage3_capture.py",
    "EntitySeedAgent.java",
    "Stage3Probe.java",
    "../../tools/rng_finder/src/java_random.rs",
    "../../tools/rng_finder/examples/mwr_arithmetic.rs",
];

fn string<'a>(data: &'a Value, key: &str) -> Result<&'a str> {
    data[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("Invalid or missing registered field {key}").into())
}

fn array<'a>(data: &'a Value, key: &str) -> Result<&'a [Value]> {
    data[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("Invalid or missing registered list {key}").into())
}

fn object<'a>(data: &'a Value, key: &str) -> Result<&'a Map<String, Value>> {
    data[key]
        .as_object()
        .ok_or_else(|| format!("Invalid or missing registered object {key}").into())
}

fn sha_text(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn open(path: &Path) -> Result<File> {
    if !path.is_file() {
        return Err("missing or non-regular registered file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err("non-regular registered file".into());
    }
    Ok(file)
}

fn sha_file(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    let mut file = open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        crate::checkpoint()?;
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn checked_json(path: &Path, expected: Option<&str>) -> Result<(Value, String)> {
    let mut raw = Vec::new();
    open(path)?.take(JSON_LIMIT + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > JSON_LIMIT {
        return Err("registered JSON exceeds the size bound".into());
    }
    let sha = format!("{:x}", Sha256::digest(&raw));
    if expected.is_some_and(|expected| sha != expected) {
        return Err("registered JSON identity changed".into());
    }
    Ok((
        crate::receipt::parse_unique(&raw, JSON_LIMIT as usize)?,
        sha,
    ))
}

fn read_json(path: &Path) -> Result<Value> {
    Ok(checked_json(path, None)?.0)
}

fn relative(path: &str) -> Result<&Path> {
    let path = Path::new(path);
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        || path.as_os_str().is_empty()
    {
        return Err("invalid checkout-relative registered file path".into());
    }
    Ok(path)
}

fn artifact_rows(rows: &[Value]) -> Result<BTreeMap<&Path, &str>> {
    let mut artifacts = BTreeMap::new();
    for row in rows {
        let path = Path::new(string(row, "path")?);
        let sha = string(row, "sha256")?;
        if row.as_object().map(Map::len) != Some(2)
            || !path.is_absolute()
            || !sha_text(sha)
            || artifacts.insert(path, sha).is_some()
        {
            return Err("invalid or duplicate external artifact identity".into());
        }
    }
    if artifacts.is_empty() {
        return Err("missing external artifact identities".into());
    }
    Ok(artifacts)
}

fn check_file(path: &Path, expected: &str, label: &str) -> Result<()> {
    if !sha_text(expected) || sha_file(path).as_deref().ok() != Some(expected) {
        return Err(format!("{label} changed or missing").into());
    }
    Ok(())
}

fn check_engine(path: &Path, expected: &str) -> Result<()> {
    check_file(path, expected, "registered engine")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata()?.permissions().mode() & 0o111 == 0 {
            return Err("registered engine is not executable".into());
        }
    }
    Ok(())
}

// Only native Rust calculators may opt into checking a preserved executable.
// The installation audit always checks the active path.
fn calculator_cache() -> Result<bool> {
    match std::env::var_os("RNG_REGISTERED_CALCULATOR_CACHE") {
        None => Ok(false),
        Some(v) if v == "1" => Ok(true),
        _ => Err("Set RNG_REGISTERED_CALCULATOR_CACHE to 1 or leave it unset.".into()),
    }
}

fn check_cached_engine(tool: &Path, active: &Path, expected: &str, name: &str) -> Result<()> {
    let cache = match name {
        "quad_schedule" => "quad-schedule-engines",
        "mwr_arithmetic" => "arithmetic-engines",
        _ => return Err("Unsupported cached calculator.".into()),
    };
    if !sha_text(expected) || active != tool.join("target/debug/examples").join(name) {
        return Err("Unexpected registered calculator identity.".into());
    }
    let path = tool.join("target").join(cache).join(expected).join(name);
    if path.canonicalize().ok().as_ref() != Some(&path) || !path.symlink_metadata()?.is_file() {
        return Err(format!("Missing or indirect cached {name}.").into());
    }
    check_engine(&path, expected)
}

fn check_registration(
    root: &Path,
    path: &Path,
    schema: &str,
    engines: &[&str],
    parent: Option<&str>,
) -> Result<String> {
    verify_registration(root, path, schema, engines, parent, false)
}

fn verify_registration(
    root: &Path,
    path: &Path,
    schema: &str,
    engines: &[&str],
    parent: Option<&str>,
    cached_schedule: bool,
) -> Result<String> {
    let (entry, sha) = checked_json(path, None)?;
    if entry["schema"] != schema {
        return Err("unsupported registered runtime schema".into());
    }
    if parent.is_some_and(|parent| entry["parent_registration_sha256"] != parent) {
        return Err("registered parent identity changed".into());
    }
    let files = object(&entry, "files")?;
    if files.is_empty() {
        return Err("missing registered implementation identities".into());
    }
    for engine in engines {
        let name = string(&entry, engine)?;
        let expected = files
            .get(name)
            .and_then(Value::as_str)
            .ok_or("registered engine has no file identity")?;
        let active = root.join(relative(name)?);
        if cached_schedule {
            check_cached_engine(
                &root.join("tools/rng_finder"),
                &active,
                expected,
                "quad_schedule",
            )?;
        } else {
            check_engine(&active, expected)?;
        }
    }
    for (name, expected) in files {
        // The engine bytes were checked above, including executable mode.
        if engines.iter().any(|key| entry[*key].as_str() == Some(name)) {
            continue;
        }
        let path = root.join(relative(name)?);
        let expected = expected.as_str().ok_or("invalid registered file digest")?;
        check_file(&path, expected, "registered implementation file")?;
    }
    Ok(sha)
}

fn arithmetic_profile(research: &Path, expected: &str) -> Result<(Value, Value)> {
    let local = research.join("arithmetic-desktop-local");
    let local_request = local.join("request.json");
    let example_request = research.join("arithmetic-ui-v2/example-request-v2.json");
    let request = match fs::symlink_metadata(&local_request) {
        Ok(_) => {
            let request = read_json(&local_request)?;
            if Path::new(string(&request["profile"], "manifest")?) == local.join("profile.json") {
                request
            } else {
                read_json(&example_request)?
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => read_json(&example_request)?,
        Err(error) => return Err(error.into()),
    };
    let profile = pinned_profile(research, expected, &request["profile"])?;
    Ok((profile, request))
}

fn pinned_profile(research: &Path, expected: &str, binding: &Value) -> Result<Value> {
    if !sha_text(expected) {
        return Err("trusted arithmetic profile SHA-256 is invalid".into());
    }
    let registered = read_json(&research.join("arithmetic_profiles.json"))?;
    if !array(&registered, "approved_sha256")?
        .iter()
        .any(|value| value == expected)
    {
        return Err("arithmetic profile is absent from the approved registry".into());
    }
    if binding.as_object().map(Map::len) != Some(2) || binding["sha256"] != expected {
        return Err("arithmetic request profile identity changed".into());
    }
    let manifest = Path::new(string(binding, "manifest")?);
    if !manifest.is_absolute() {
        return Err("arithmetic profile manifest path is not absolute".into());
    }
    let (profile, _) = checked_json(manifest, Some(expected))?;
    if profile["schema"] != "mwr-arithmetic-profile-v1" {
        return Err("unsupported arithmetic profile schema".into());
    }
    Ok(profile)
}

fn verify_external(
    tool: &Path,
    expected: &str,
    profile: &Value,
    check_artifact: impl Fn(&Path, &str, &str) -> Result<()>,
) -> Result<()> {
    let bindings = read_json(&tool.join("runtime-bindings.json"))?;
    let rows = array(&bindings, "external_artifacts")?;
    if bindings["schema"] != "same-machine-runtime-bindings-v1"
        || bindings["profile_sha256"] != expected
        || bindings["standalone"] != false
        || !Path::new(string(&bindings, "owner_root")?).is_absolute()
        || rows.len() != EXTERNAL_BINDING_COUNT
    {
        return Err("unsupported external runtime binding contract".into());
    }
    let external = artifact_rows(rows)?;
    let registered = artifact_rows(array(profile, "artifacts")?)?;
    for (path, expected) in external {
        if registered.get(path).copied() != Some(expected) {
            return Err("external runtime binding disagrees with the trusted profile".into());
        }
        check_artifact(path, expected, "retained external runtime identity")?;
    }
    Ok(())
}

fn arithmetic_engine(profile: &Value) -> Result<()> {
    let artifacts = artifact_rows(array(profile, "artifacts")?)?;
    let engine = Path::new(string(profile, "engine")?);
    let expected = artifacts
        .get(engine)
        .ok_or("arithmetic engine has no file identity")?;
    check_engine(engine, expected)
}

fn matches_jdk_file(declared: &Path, artifact: &Path) -> bool {
    declared == artifact
        // The reference records the JDK launcher symlink, while artifact
        // registration records its canonical target. Either may be absent here.
        || (declared == Path::new("/usr/lib/jvm/java-8-openjdk/bin/java")
            && artifact == Path::new("/usr/lib/jvm/java-8-openjdk/jre/bin/java"))
}

fn verify_calculator_inputs(
    research: &Path,
    tool: &Path,
    expected: &str,
    profile: &Value,
    cached: bool,
) -> Result<()> {
    verify_calculator_inputs_with(
        research,
        tool,
        expected,
        profile,
        cached,
        rng_java_runtime::legacy_jdk_file,
    )
}

fn verify_calculator_inputs_with(
    research: &Path,
    tool: &Path,
    expected: &str,
    profile: &Value,
    cached: bool,
    resolve_jdk: impl Fn(&Path) -> io::Result<PathBuf>,
) -> Result<()> {
    if !cached {
        arithmetic_engine(profile)?;
    }
    let jdk_files = array(&profile["reference"], "jdk_files")?;
    let check_artifact = |path: &Path, sha: &str, label: &str| {
        // Resolve only a file independently named by the reference profile,
        // after retaining the registered path and digest as its identity.
        if jdk_files.iter().any(|file| {
            file["path"]
                .as_str()
                .is_some_and(|name| matches_jdk_file(Path::new(name), path))
                && file["sha256"] == sha
        }) {
            check_file(&resolve_jdk(path)?, sha, label)
        } else {
            check_file(path, sha, label)
        }
    };
    verify_external(tool, expected, profile, &check_artifact)?;
    verify_arithmetic(research, tool, profile, cached, check_artifact)
}

fn verify_arithmetic(
    research: &Path,
    tool: &Path,
    profile: &Value,
    cached: bool,
    check_artifact: impl Fn(&Path, &str, &str) -> Result<()>,
) -> Result<()> {
    let artifacts = artifact_rows(array(profile, "artifacts")?)?;
    let engine = Path::new(string(profile, "engine")?);
    if cached {
        let expected = artifacts
            .get(engine)
            .ok_or("arithmetic engine has no file identity")?;
        check_cached_engine(tool, engine, expected, "mwr_arithmetic")?;
    } else if !artifacts.contains_key(engine.canonicalize()?.as_path()) {
        return Err("arithmetic engine has no file identity".into());
    }
    for (path, expected) in &artifacts {
        if !cached || *path != engine {
            check_artifact(path, expected, "registered arithmetic artifact")?;
        }
    }
    for source in NEEDED_SOURCES {
        let source = research.join(source).canonicalize()?;
        if !artifacts.contains_key(source.as_path()) {
            return Err("incomplete arithmetic implementation identity".into());
        }
    }
    let reference = &profile["reference"];
    if reference != &read_json(&research.join("ref02-native-profile.json"))? {
        return Err("arithmetic reference profile changed".into());
    }
    let mut declared = Vec::new();
    for name in [
        "stage3-dependencies.json",
        "stage3-lifecycle-dependencies.json",
    ] {
        let Value::Array(items) = read_json(&research.join(name))? else {
            return Err("invalid declared arithmetic dependencies".into());
        };
        declared.extend(items);
    }
    if profile["dependencies"] != Value::Array(declared) {
        return Err("arithmetic dependency profile changed".into());
    }
    let hashes = array(profile, "dependencies")?
        .iter()
        .chain(array(reference, "ordered_classpath")?)
        .map(|file| (file, false))
        .chain(
            array(reference, "jdk_files")?
                .iter()
                .map(|file| (file, true)),
        );
    for (native, jdk) in hashes {
        let path = Path::new(string(native, "path")?);
        let expected = string(native, "sha256")?;
        let matched = artifacts.iter().any(|(artifact, &sha)| {
            sha == expected
                && if jdk {
                    matches_jdk_file(path, artifact)
                } else if path.is_absolute() {
                    *artifact == path
                } else {
                    artifact.ends_with(path)
                }
        });
        if !matched {
            return Err("missing registered native arithmetic dependency".into());
        }
    }
    let agent = &profile["agent"];
    let agent_sha = string(agent, "jar_sha256")?;
    if !artifacts
        .iter()
        .any(|(path, &sha)| path.ends_with("arithmetic-agent.jar") && sha == agent_sha)
    {
        return Err("missing frozen arithmetic agent identity".into());
    }
    check_file(
        &research.join("EntitySeedAgent.java"),
        string(agent, "source_sha256")?,
        "registered arithmetic agent source",
    )?;
    // Prevent a tool path elsewhere from selecting a different repository's sources.
    if tool.canonicalize()? != research.join("../../tools/rng_finder").canonicalize()? {
        return Err("arithmetic tool and source layout differ".into());
    }
    Ok(())
}

pub(crate) fn verify_dynamic(tool: &Path) -> Result<()> {
    let initial =
        crate::dynamic_profile::identity(tool)?.ok_or("Missing dynamic population binding")?;
    let package =
        crate::dynamic_profile::load_package(tool)?.ok_or("Missing dynamic population package")?;
    crate::dynamic_profile::audit(tool, &package)?;
    if crate::dynamic_profile::identity(tool)?.as_ref() != Some(&initial) {
        return Err("Population profile changed during verification".into());
    }
    Ok(())
}

/// Check the selected runtime and process guard without starting Java.
pub fn generated(tool: &Path, slime: bool) -> Result<()> {
    use rng_java_runtime::profiles;
    let profile = profiles::selected(tool, slime)?
        .ok_or("no reviewed generated-runtime binding installed")?;
    if slime {
        profiles::slime_authority(tool, &profile)?;
    }
    profiles::verify_process_guard(tool, &profile)
}

fn status<T>(result: Result<T>, verified: &str) -> String {
    match result {
        Ok(_) => verified.into(),
        Err(error) => format!("unavailable: {error}"),
    }
}

/// Check identities from an explicit checkout and caller-approved arithmetic
/// profile digest. This report is informational and launches no runtimes.
pub fn audit(tool: &Path, profile_sha256: &str) -> Value {
    let mut output = json!({
        "Generated cleanup": status(generated(tool, false), "verified registered generated-runtime file identities")
    });
    for (binding, label, current) in [
        (
            "generated-runtime-current-binding.json",
            "Current generated dependencies",
            true,
        ),
        (
            "generated-runtime-binding.json",
            "Legacy generated dependencies",
            false,
        ),
    ] {
        if crate::binding_present(tool, binding) {
            output[label] = json!(match rng_java_runtime::profiles::audit_dependencies(
                tool, current
            ) {
                Ok(count) => format!("verified {count} generated dependency file identities"),
                Err(error) => format!("unavailable: {error}"),
            });
        }
    }
    if crate::binding_present(tool, "generated-runtime-binding.json")
        || crate::binding_present(tool, "generated-slime-eligibility.json")
    {
        output["Generated slime"] = json!(status(
            generated(tool, true),
            "verified legacy generated runtime and slime eligibility evidence"
        ));
    }
    if crate::binding_present(tool, "populated-reference-binding.json") {
        output["Static populated receipt"] = json!(status(
            crate::runtime_receipt::registered(tool),
            "verified sealed producer, receipt, decoder and input identities"
        ));
    }
    if [
        "populated-dynamic-binding.json",
        "populated-farm-runtime-binding.json",
        "populated-context-runtime-binding.json",
    ]
    .iter()
    .any(|name| crate::binding_present(tool, name))
    {
        let check = verify_dynamic(tool);
        output["Dynamic population"] = json!(status(
            check,
            "verified registered dynamic population dependencies"
        ));
    }
    let audited = (|| -> Result<()> {
        let tool = tool.canonicalize()?;
        let root = tool
            .parent()
            .and_then(Path::parent)
            .ok_or("missing checkout root")?;
        let research = root.join("research/multiple-witch");
        let schedule = check_registration(
            root,
            &research.join("schedule-v5/registration.json"),
            "quad-schedule-registration-v2",
            &["engine"],
            None,
        );
        output["Quad schedules"] = json!(status(
            schedule,
            "verified registered schedule file identities"
        ));
        let pass = check_registration(
            root,
            &research.join("perimeter-v9/registration.json"),
            "quad-pass-registration-v1",
            &["engine", "reset_engine", "advanced_engine"],
            None,
        );
        output["Advanced Witch"] = json!(status(
            pass.as_ref()
                .map_err(|_| "registered perimeter identity is unavailable".into())
                .and_then(|parent| check_registration(
                    root,
                    &research.join("advanced-witch-v7/registration.json"),
                    "advanced-witch-registration-v7",
                    &[],
                    Some(parent)
                )),
            "verified registered advanced Witch file identities"
        ));
        output["Quad perimeter"] = json!(status(
            pass,
            "verified registered perimeter file identities"
        ));
        let arithmetic = arithmetic_profile(&research, profile_sha256);
        output["Arithmetic laboratory"] = json!(status(
            arithmetic
                .as_ref()
                .map_err(|_| "trusted arithmetic profile identity is unavailable".into())
                .and_then(|(profile, _)| laboratory::validate(&research, profile)),
            "verified laboratory policy, column metadata and sampled chunk order"
        ));
        let validated: Result<&Value> = arithmetic
            .as_ref()
            .map_err(|_| "trusted arithmetic profile identity is unavailable".into())
            .and_then(|(profile, input)| {
                request::validate(input, profile)?;
                Ok(input)
            });
        output["Arithmetic draws"] = json!(match &validated {
            Ok(input) => match draws::check(input) {
                Ok(count) => {
                    let links = input["events"]
                        .as_array()
                        .expect("validated event list")
                        .iter()
                        .filter(|event| event.get("continues").is_some())
                        .count();
                    format!("verified draw budget ({count} raw draws), {links} continuity links")
                }
                Err(error) => format!("unavailable: {error}"),
            },
            Err(_) => "unavailable: arithmetic request validation failed".to_owned(),
        });
        output["Arithmetic request"] = json!(status(
            validated,
            "verified arithmetic request fields and event inputs"
        ));
        let arithmetic = arithmetic.map(|(profile, _)| profile);
        output["Arithmetic engine"] = json!(status(
            arithmetic
                .as_ref()
                .map_err(|_| "trusted arithmetic profile identity is unavailable".into())
                .and_then(arithmetic_engine),
            "verified registered arithmetic engine"
        ));
        output["External bindings"] = json!(status(
            arithmetic
                .as_ref()
                .map_err(|_| "trusted arithmetic profile identity is unavailable".into())
                .and_then(|profile| verify_external(&tool, profile_sha256, profile, check_file)),
            "verified retained external file identities"
        ));
        output["Explicit arithmetic"] = json!(status(
            arithmetic.and_then(|profile| verify_arithmetic(
                &research, &tool, &profile, false, check_file
            )),
            "verified registered arithmetic file identities"
        ));
        Ok(())
    })();
    if let Err(error) = audited {
        for mode in [
            "Quad schedules",
            "Advanced Witch",
            "Quad perimeter",
            "Arithmetic laboratory",
            "Arithmetic draws",
            "Arithmetic request",
            "External bindings",
            "Explicit arithmetic",
        ] {
            output[mode] = json!(format!("unavailable: {error}"));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write(path: &Path, bytes: &[u8]) -> String {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        if path.ends_with("test-engine") || path.ends_with("mwr_arithmetic") {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        format!("{:x}", Sha256::digest(bytes))
    }

    fn write_json(path: &Path, value: Value) -> String {
        write(path, &serde_json::to_vec(&value).unwrap())
    }

    fn row(path: &Path, bytes: &[u8]) -> Value {
        let hash = write(path, bytes);
        json!({"path": path.canonicalize().unwrap(), "sha256": hash})
    }

    #[test]
    fn independent_population_profiles_cannot_mask_each_other() {
        let root = tempdir().unwrap();
        let tool = root.path().join("tools/rng_finder");
        fs::create_dir_all(&tool).unwrap();
        let empty = audit(&tool, "");
        assert!(empty.get("Static populated receipt").is_none());
        assert!(empty.get("Dynamic population").is_none());
        write(&tool.join("populated-reference-binding.json"), b"{}");
        write(&tool.join("populated-farm-runtime-binding.json"), b"{}");
        let report = audit(&tool, "");
        for key in ["Static populated receipt", "Dynamic population"] {
            assert!(report[key].as_str().unwrap().starts_with("unavailable:"));
        }
    }

    #[test]
    fn reports_generated_slime_independently_of_current_runtime() {
        let root = tempdir().unwrap();
        let tool = root.path().join("tools/rng_finder");
        let slime = tool.join("generated-slime-eligibility.json");
        let legacy = tool.join("generated-runtime-binding.json");
        write(&tool.join("generated-runtime-current-binding.json"), b"{");

        let report = audit(&tool, "");
        assert!(report.get("Generated slime").is_none(), "{report}");
        assert!(report.get("Legacy generated dependencies").is_none());
        assert_eq!(
            report["Current generated dependencies"],
            "unavailable: Generated runtime binding identity changed."
        );

        write(&slime, b"{}");
        let slime_only = audit(&tool, "");
        fs::remove_file(slime).unwrap();
        write(&legacy, b"broken legacy binding");
        let legacy_only = audit(&tool, "");

        assert_eq!(
            slime_only["Generated slime"],
            "unavailable: no reviewed generated-runtime binding installed"
        );
        assert_eq!(
            legacy_only["Generated slime"],
            "unavailable: Generated runtime binding identity changed."
        );
        assert!(slime_only.get("Legacy generated dependencies").is_none());
        assert_eq!(
            legacy_only["Legacy generated dependencies"],
            "unavailable: Generated runtime binding identity changed."
        );
        assert_eq!(slime_only["Generated cleanup"], report["Generated cleanup"]);
        assert_eq!(
            legacy_only["Generated cleanup"],
            report["Generated cleanup"]
        );
    }

    #[test]
    fn checks_named_implementation_registrations_and_exact_parent() {
        let directory = tempdir().unwrap();
        let root = directory.path();
        let tool = root.join("tools/rng_finder");
        let research = root.join("research/multiple-witch");
        let engine = "tools/rng_finder/test-engine";
        let digest = write(&root.join(engine), b"engine");
        let files = json!({(engine): digest});
        let schedule = research.join("schedule-v5/registration.json");
        let pass = research.join("perimeter-v9/registration.json");
        let advanced = research.join("advanced-witch-v7/registration.json");
        write_json(
            &schedule,
            json!({"schema":"quad-schedule-registration-v2", "engine":engine, "files":files}),
        );
        let pass_sha = write_json(
            &pass,
            json!({
                "schema":"quad-pass-registration-v1", "engine":engine, "reset_engine":engine,
                "advanced_engine":engine, "files":files
            }),
        );
        write_json(
            &advanced,
            json!({
                "schema":"advanced-witch-registration-v7", "files": files,
                "parent_registration_sha256": pass_sha
            }),
        );
        let report = audit(&tool, "");
        for key in ["Quad schedules", "Quad perimeter", "Advanced Witch"] {
            assert!(
                report[key].as_str().unwrap().starts_with("verified"),
                "{report}"
            );
        }
        for key in [
            "Generated cleanup",
            "Arithmetic laboratory",
            "Arithmetic draws",
            "Arithmetic request",
            "External bindings",
            "Explicit arithmetic",
        ] {
            assert!(
                report[key].as_str().unwrap().starts_with("unavailable:"),
                "{report}"
            );
        }
        let (_, prior_sha) = checked_json(&pass, None).unwrap();
        let mut entry = read_json(&pass).unwrap();
        entry["description"] = json!("changed registration, same files");
        assert_ne!(write_json(&pass, entry), prior_sha);
        let report = audit(&tool, "");
        assert!(report["Quad perimeter"]
            .as_str()
            .unwrap()
            .starts_with("verified"));
        assert_eq!(
            report["Advanced Witch"],
            "unavailable: registered parent identity changed"
        );
        write(&root.join(engine), b"changed");
        let report = audit(&tool, "");
        assert!(report["Quad schedules"]
            .as_str()
            .unwrap()
            .starts_with("unavailable:"));
        assert!(report["Quad perimeter"]
            .as_str()
            .unwrap()
            .starts_with("unavailable:"));
    }

    #[test]
    fn verifies_arithmetic_and_checks_external_rows_against_the_trusted_manifest() {
        let directory = tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let tool = root.join("tools/rng_finder");
        let research = root.join("research/multiple-witch");
        fs::create_dir_all(&tool).unwrap();
        fs::create_dir_all(&research).unwrap();

        let external: Vec<_> = (0..EXTERNAL_BINDING_COUNT)
            .map(|i| {
                row(
                    &root.join("external").join(format!("asset-{i}")),
                    i.to_string().as_bytes(),
                )
            })
            .collect();
        let expected = external[0]["sha256"].clone();
        let mut artifacts = external.clone();
        let mut agent_source = String::new();
        for name in NEEDED_SOURCES {
            let source = row(&research.join(name), name.as_bytes());
            if name == "EntitySeedAgent.java" {
                agent_source = source["sha256"].as_str().unwrap().into();
            }
            artifacts.push(source);
        }
        let agent = row(&root.join("arithmetic-agent.jar"), b"agent");
        let engine = row(
            &tool.join("target/debug/examples/mwr_arithmetic"),
            b"engine",
        );
        artifacts.extend([agent.clone(), engine.clone()]);
        let dependencies = json!([{"path":"asset-0","sha256":expected}]);
        let reference = json!({"ordered_classpath":[external[1]],"jdk_files":[external[2]]});
        write_json(
            &research.join("stage3-dependencies.json"),
            dependencies.clone(),
        );
        write_json(
            &research.join("stage3-lifecycle-dependencies.json"),
            json!([]),
        );
        write_json(
            &research.join("ref02-native-profile.json"),
            reference.clone(),
        );
        let manifest = research.join("arithmetic-desktop-local/profile.json");
        let mut profile = laboratory::fixture(&research);
        profile["artifacts"] = json!(artifacts);
        profile["engine"] = engine["path"].clone();
        profile["reference"] = reference;
        profile["agent"]["jar_sha256"] = agent["sha256"].clone();
        profile["agent"]["source_sha256"] = json!(agent_source);
        profile["dependencies"] = dependencies;
        let sha = write_json(&manifest, profile);
        write_json(
            &research.join("arithmetic_profiles.json"),
            json!({"approved_sha256":[sha]}),
        );
        write_json(
            &research.join("arithmetic-desktop-local/request.json"),
            json!({
                "profile":{"manifest":manifest,"sha256":sha},
                "schema":"mwr-arithmetic-v1","mode":"arithmetic","limits":{"max_raw_draws":1},
                "events":[{"id":"a","type":"next_bits","owner":"world","entry_state":"0","bits":1}]
            }),
        );
        let binding_file = tool.join("runtime-bindings.json");
        let mut binding = json!({
            "schema":"same-machine-runtime-bindings-v1", "owner_root":root, "standalone":false,
            "profile_sha256":sha, "external_artifacts":external
        });
        write_json(&binding_file, binding.clone());
        let profile = read_json(&manifest).unwrap();
        let active = tool.join("target/debug/examples/mwr_arithmetic");
        let cache = tool
            .join("target/arithmetic-engines")
            .join(engine["sha256"].as_str().unwrap())
            .join("mwr_arithmetic");
        let cached = || verify_calculator_inputs(&research, &tool, &sha, &profile, true);
        assert!(cached().is_err());
        write(&cache, b"engine");
        fs::remove_file(&active).unwrap();
        cached().unwrap();
        write(&active, b"changed");
        cached().unwrap();
        assert!(arithmetic_engine(&profile).is_err());
        write(&cache, b"changed");
        assert!(cached().is_err());
        write(&cache, b"engine");
        let dependency = research.join("stage3.py");
        let original = fs::read(&dependency).unwrap();
        write(&dependency, b"changed source");
        assert!(cached().is_err());
        write(&dependency, &original);
        assert_eq!(fs::read(&active).unwrap(), b"changed");
        write(&active, b"engine");
        cached().unwrap();

        let reference_file = research.join("ref02-native-profile.json");
        let reference_bytes = fs::read(&reference_file).unwrap();
        let java = "/usr/lib/jvm/java-8-openjdk/bin/java";
        let original_java = "/usr/lib/jvm/java-8-openjdk/jre/bin/java";
        let substitute = root.join("replacement-jdk/bin/java");
        let mut jdk_profile = profile.clone();
        jdk_profile["artifacts"][2]["path"] = json!(original_java);
        jdk_profile["reference"]["jdk_files"][0]["path"] = json!(java);
        write_json(&reference_file, jdk_profile["reference"].clone());
        let mut jdk_binding = binding.clone();
        jdk_binding["external_artifacts"][2]["path"] = json!(original_java);
        write_json(&binding_file, jdk_binding.clone());
        write(&substitute, b"2");
        let verify_jdk = |cached| {
            verify_calculator_inputs_with(&research, &tool, &sha, &jdk_profile, cached, |path| {
                assert_eq!(path, Path::new(original_java));
                Ok(substitute.clone())
            })
        };
        verify_jdk(false).unwrap();
        fs::remove_file(&active).unwrap();
        verify_jdk(true).unwrap();
        write(&active, b"engine");
        write(&substitute, b"wrong JDK bytes");
        assert!(verify_jdk(false).is_err());
        write(&substitute, b"2");
        jdk_binding["external_artifacts"][2]["path"] = json!(&substitute);
        write_json(&binding_file, jdk_binding);
        assert!(verify_jdk(false).is_err());
        write(&reference_file, &reference_bytes);
        write_json(&binding_file, binding.clone());

        let verified = audit(&tool, &sha);
        for key in [
            "Arithmetic laboratory",
            "Arithmetic draws",
            "Arithmetic request",
            "External bindings",
            "Explicit arithmetic",
            "Arithmetic engine",
        ] {
            assert!(
                verified[key].as_str().unwrap().starts_with("verified"),
                "{verified}"
            );
        }
        let input = research.join("arithmetic-desktop-local/request.json");
        let original = fs::read(&input).unwrap();
        // A saved export may reference a different request than the desktop default.
        let source = root.join("saved-arithmetic");
        let saved_request = root.join("alternate-request.json");
        let mut alternate = read_json(&input).unwrap();
        alternate["events"][0]["bits"] = json!(31);
        let digest = write_json(&saved_request, alternate.clone());
        let mut result = json!({
            "schema":"mwr-arithmetic-v1","mode":"arithmetic","profile":alternate["profile"],
            "input_sha256":crate::populated::request_key(&alternate),
            "status":"arithmetic_ok","completed_raw_draws":1,
            "events":[{"id":"a","type":"next_bits","owner":"world","interpretation":"declared_entry_arithmetic",
                "state_before":"0","state_after":"11","raw_draws":1,"rejections":0,"calls":[],"value":0}]
        });
        result.sort_all_objects();
        let raw = format!("{}\n", serde_json::to_string_pretty(&result).unwrap());
        let result_sha = write(&source.join("arithmetic-result.json"), raw.as_bytes());
        let plan = format!("Experimental multi-hut arithmetic — Declared-entry arithmetic\nNo accepted births, yield or full-pass forecast. Laboratory profile and RNG states are explicit inputs.\n\n{raw}");
        let plan_sha = write(&source.join("arithmetic-result.txt"), plan.as_bytes());
        write_json(
            &source.join("arithmetic-snapshot.json"),
            json!({
                "path":saved_request, "request_sha256":digest, "profile":alternate["profile"],
                "outputs":{"arithmetic-result.json":result_sha,"arithmetic-result.txt":plan_sha}
            }),
        );
        audit_arithmetic_snapshot(&tool, &sha, &source).unwrap();
        let computed = calculate_registered(&tool, &sha, &saved_request).unwrap();
        assert_eq!(computed.report, raw);
        assert_eq!(computed.plan, plan);
        assert_eq!(
            serde_json::from_str::<Value>(&computed.snapshot).unwrap(),
            read_json(&source.join("arithmetic-snapshot.json")).unwrap()
        );
        assert_eq!(computed.event["plan"], plan);

        let worker_files = tempdir().unwrap();
        let worker_source = worker_files.path().join("worker-arithmetic");
        let calculation = json!({
            "action":"arithmetic", "request_path":saved_request, "output":worker_source
        });
        let mut internal = calculation.clone();
        internal["output"] = json!(root.join("must-stay-read-only"));
        assert!(worker::run(&tool, &sha, &internal, || false)
            .unwrap_err()
            .to_string()
            .contains("outside"));
        assert!(!root.join("must-stay-read-only").exists());
        let event = super::worker::run(&tool, &sha, &calculation, || false).unwrap();
        assert!(worker::run(&tool, &sha, &calculation, || false).is_err());
        let empty = worker_files.path().join("existing");
        fs::create_dir(&empty).unwrap();
        internal["output"] = json!(empty);
        assert!(worker::run(&tool, &sha, &internal, || false).is_err());
        assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
        assert_eq!(event, computed.event);
        assert_eq!(fs::read_dir(&worker_source).unwrap().count(), 3);
        for (name, expected) in [
            ("arithmetic-result.json", &computed.report),
            ("arithmetic-result.txt", &computed.plan),
            ("arithmetic-snapshot.json", &computed.snapshot),
        ] {
            assert_eq!(
                fs::read(worker_source.join(name)).unwrap(),
                expected.as_bytes()
            );
        }

        let destination = worker_files.path().join("worker-export");
        fs::create_dir(&destination).unwrap();
        let export = json!({"action":"export", "source":worker_source, "destination":destination});
        let partial = destination.join("arithmetic-result.json");
        assert!(worker::run(&tool, &sha, &export, || partial.exists()).is_err());
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
        let conflict = worker_source.join("pass-snapshot.json");
        assert!(worker::run(&tool, &sha, &export, || {
            if partial.exists() {
                fs::write(&conflict, b"{}").unwrap();
            }
            false
        })
        .is_err());
        fs::remove_file(&conflict).unwrap();
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
        let collision = destination.join("arithmetic-result.txt");
        write(&collision, b"keep existing plan");
        assert!(super::worker::run(&tool, &sha, &export, || false).is_err());
        assert_eq!(fs::read(&collision).unwrap(), b"keep existing plan");
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
        fs::remove_file(collision).unwrap();
        let event = super::worker::run(&tool, &sha, &export, || false).unwrap();
        assert_eq!(event["kind"], "exported");
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        for name in ["arithmetic-result.json", "arithmetic-result.txt"] {
            assert_eq!(
                fs::read(destination.join(name)).unwrap(),
                fs::read(worker_source.join(name)).unwrap()
            );
        }

        let cancelled_output = worker_files.path().join("cancelled");
        let mut cancelled = calculation.clone();
        cancelled["output"] = json!(cancelled_output);
        assert!(super::worker::run(&tool, &sha, &cancelled, || true).is_err());
        assert!(!cancelled_output.exists());

        let ignored_destination = worker_files.path().join("worker-rejected");
        fs::create_dir(&ignored_destination).unwrap();
        let mut rejected = export;
        rejected["destination"] = json!(ignored_destination);
        assert!(super::worker::run(&tool, &sha, &rejected, || true).is_err());
        assert_eq!(fs::read_dir(&ignored_destination).unwrap().count(), 0);
        write(
            &worker_source.join("arithmetic-result.txt"),
            b"tampered worker result",
        );
        assert!(super::worker::run(&tool, &sha, &rejected, || false).is_err());
        assert_eq!(fs::read_dir(&ignored_destination).unwrap().count(), 0);

        assert!(calculate_registered(&tool, &"0".repeat(64), &saved_request).is_err());
        assert!(audit_arithmetic_snapshot(&tool, &"0".repeat(64), &source).is_err());
        let marker = source.join("arithmetic-snapshot.json");
        let saved = read_json(&marker).unwrap();
        let mut changed = saved.clone();
        changed["outputs"]["arithmetic-result.txt"] =
            json!(write(&source.join("arithmetic-result.txt"), b"wrong plan"));
        write_json(&marker, changed);
        assert!(audit_arithmetic_snapshot(&tool, &sha, &source)
            .unwrap_err()
            .to_string()
            .contains("plan"));
        write(&source.join("arithmetic-result.txt"), plan.as_bytes());
        write_json(&marker, saved);
        let evidence = research.join("stage3-evidence/manifest.json");
        let original_evidence = fs::read(&evidence).unwrap();
        let mut changed_order = read_json(&evidence).unwrap();
        changed_order["samples"].as_array_mut().unwrap().swap(0, 1);
        write_json(&evidence, changed_order);
        assert!(audit_arithmetic_snapshot(&tool, &sha, &source)
            .unwrap_err()
            .to_string()
            .contains("chunk order"));
        let drift = audit(&tool, &sha);
        assert!(drift["Arithmetic laboratory"]
            .as_str()
            .unwrap()
            .starts_with("unavailable:"));
        assert_eq!(drift["Arithmetic engine"], verified["Arithmetic engine"]);
        write(&evidence, &original_evidence);
        let mut over_budget = read_json(&input).unwrap();
        over_budget["events"] =
            json!([{"id":"a","type":"pack_length","owner":"global","entry_state":"0"}]);
        write_json(&input, over_budget);
        audit_arithmetic_snapshot(&tool, &sha, &source).unwrap();
        let report = audit(&tool, &sha);
        assert_eq!(report["Arithmetic request"], verified["Arithmetic request"]);
        assert_eq!(report["Arithmetic draws"], "unavailable: raw_draw_budget");
        let mut changed: Value = serde_json::from_slice(&original).unwrap();
        changed["events"][0]["bits"] = json!(33);
        write_json(&input, changed);
        let invalid = audit(&tool, &sha);
        assert_eq!(
            invalid["Arithmetic request"],
            "unavailable: integer outside declared bounds"
        );
        assert_eq!(invalid["Arithmetic engine"], verified["Arithmetic engine"]);
        let duplicate = String::from_utf8(original.clone())
            .unwrap()
            .replace(r#""bits":1"#, r#""bits":33,"bits":1"#);
        write(&input, duplicate.as_bytes());
        assert!(audit(&tool, &sha)["Arithmetic request"]
            .as_str()
            .unwrap()
            .starts_with("unavailable:"));
        assert_eq!(fs::read(&input).unwrap(), duplicate.as_bytes());
        write(&input, &original);
        let foreign = row(&root.join("foreign"), b"foreign");
        binding["external_artifacts"][0] = foreign;
        write_json(&binding_file, binding);
        let report = audit(&tool, &sha);
        assert_eq!(
            report["External bindings"],
            "unavailable: external runtime binding disagrees with the trusted profile"
        );
        assert!(report["Explicit arithmetic"]
            .as_str()
            .unwrap()
            .starts_with("verified"));
        let report = audit(&tool, &"0".repeat(64));
        assert!(report["Explicit arithmetic"]
            .as_str()
            .unwrap()
            .starts_with("unavailable:"));

        let asset = root.join("external/asset-1");
        write(&asset, b"changed");
        let report = audit(&tool, &sha);
        assert_eq!(
            report["Explicit arithmetic"],
            "unavailable: registered arithmetic artifact changed or missing"
        );
        assert_eq!(fs::read(asset).unwrap(), b"changed");
        assert_eq!(
            report["Arithmetic engine"],
            "verified registered arithmetic engine"
        );
        write(
            &tool.join("target/debug/examples/mwr_arithmetic"),
            b"replaced",
        );
        assert_eq!(
            audit_arithmetic_snapshot(&tool, &sha, &source)
                .unwrap_err()
                .to_string(),
            "registered engine changed or missing"
        );
        let report = audit(&tool, &sha);
        assert_eq!(
            report["Arithmetic engine"],
            "unavailable: registered engine changed or missing"
        );
    }
}
