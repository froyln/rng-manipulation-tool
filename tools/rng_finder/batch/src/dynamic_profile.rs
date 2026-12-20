//! Read-only identity checks for the named P01 population runtime.

use crate::{populated, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};

const DYNAMIC_BINDING: &str = "populated-dynamic-binding.json";
const PACKAGE_SHA256: &str = "1a122653c7f01cf2dff6d41967447ea069c2c50c44a5463566ad0c737b34a995";
const PROFILE: &str = "P01-dynamic-final-v1";
const JAVA_ENVIRONMENT: [&str; 4] = [
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "CLASSPATH",
];

const FARM_BINDING: &str = "populated-farm-runtime-binding.json";
const FARM_BINDING_SHA256: &str =
    "2c5c6bb91b461c64b6fd3acafd600e61b53b1401c259d4c70306d4dda34c2fd5";
const CONTEXT_BINDING: &str = "populated-context-runtime-binding.json";
const CONTEXT_BINDING_SHA256: &str =
    "b9a3c4f6be56a732db96bd2b83be1460faa7538bbc4f70b1843c425187f254cf";
const FARM_TARGET_CAP: u64 = 208;
const FARM_CLASS: &str = "P01FarmRun.class";
const FLUID_CLASSES: [&str; 2] = ["FluidFrontier.class", "FluidFrontier$Blocks.class"];

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value> {
    value
        .get(key)
        .ok_or_else(|| format!("Missing population runtime field: {key}").into())
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    field(value, key)?
        .as_str()
        .ok_or_else(|| format!("Invalid population runtime string: {key}").into())
}

fn object<'a>(value: &'a Value, key: &str) -> Result<&'a Map<String, Value>> {
    field(value, key)?
        .as_object()
        .ok_or_else(|| format!("Invalid population runtime object: {key}").into())
}

fn present(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn hash(mut file: File) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn changed(path: &Path) -> String {
    format!(
        "Named population dependency changed or missing: {}",
        path.display()
    )
}

fn open_regular(path: &Path) -> Result<File> {
    if !path.symlink_metadata().is_ok_and(|info| info.is_file()) {
        return Err(changed(path).into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A replacement symlink or FIFO must fail the same regular-file check.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(changed(path).into());
    }
    Ok(file)
}

fn checked(logical: &Path, expected: &str) -> Result<Metadata> {
    let path = populated::installed(logical)?;
    let file = open_regular(&path)?;
    let metadata = file.metadata()?;
    if hash(file)? != expected {
        return Err(changed(&path).into());
    }
    Ok(metadata)
}

fn checked_json(logical: &Path, expected: &str) -> Result<Value> {
    let path = populated::installed(logical)?;
    let mut bytes = Vec::new();
    open_regular(&path)?.read_to_end(&mut bytes)?;
    if format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Err(changed(&path).into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn load_bound_package(
    binding: &Path,
    package_sha: &str,
    static_registration: impl FnOnce() -> Result<Value>,
) -> Result<Option<Value>> {
    if !present(binding)? {
        return Ok(None);
    }
    if binding.symlink_metadata()?.is_symlink() {
        return Err("Named dynamic population binding changed".into());
    }
    let value: Value = open_regular(binding)
        .and_then(|file| Ok(serde_json::from_reader(BufReader::new(file))?))
        .map_err(|_| "Named dynamic population binding unreadable")?;
    if value != json!({"profile": PROFILE, "package_sha256": package_sha}) {
        return Err("Named dynamic population binding changed".into());
    }
    let registration = static_registration()?;
    let directory = Path::new(string(&registration, "evidence_directory")?);
    let immutable = directory
        .parent()
        .ok_or("Missing population evidence directory parent")?
        .join("product-v2/caller-package.json");
    Ok(Some(checked_json(&immutable, package_sha)?))
}

/// Load the named caller package, or return no profile when the locator is absent.
pub fn load_package(tool: &Path) -> Result<Option<Value>> {
    load_bound_package(&tool.join(DYNAMIC_BINDING), PACKAGE_SHA256, || {
        populated::registration(tool)
    })
}

fn readonly_class(info: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        info.permissions().mode() & 0o777 == 0o444
    }
    #[cfg(not(unix))]
    {
        let _ = info;
        false
    }
}

fn verify_farm(binding: &Path, expected: &str, context: bool) -> Result<Value> {
    let mut profile = checked_json(binding, expected)?;
    let schema = if context {
        "p01-farm-runtime-v2"
    } else {
        "p01-farm-runtime-v1"
    };
    if field(&profile, "schema")? != schema {
        return Err("Unknown expanded population runtime".into());
    }
    let class_sha = string(&profile, "class_sha256")?;
    let receipt = if context {
        let receipt = checked_json(
            Path::new(string(&profile, "compiled_receipt")?),
            string(&profile, "compiled_seal_sha256")?,
        )?;
        if field(&receipt, "class_sha256")? != class_sha
            || profile["snapshot_scope"] != "all-loaded-v2"
        {
            return Err("Context writer receipt or scope mismatch".into());
        }
        if !profile["fluid_cell_cap"].is_null()
            && (profile["fluid_cell_cap"] != 100_000
                || receipt["fluid_cell_cap"] != profile["fluid_cell_cap"])
        {
            return Err("Fluid frontier cell bound is not sealed".into());
        }
        Some(receipt)
    } else {
        None
    };
    let classes = populated::installed(Path::new(string(&profile, "classes")?))?;
    let farm_class = classes.join(FARM_CLASS);
    let empty = Map::new();
    let auxiliary = match profile.get("auxiliary_classes") {
        Some(_) => object(&profile, "auxiliary_classes")?,
        None => &empty,
    };
    let frontier = profile["fluid_closure"] == "native-frontier-v1";
    let has_auxiliary = !auxiliary.is_empty();
    if has_auxiliary != frontier {
        return Err("Fluid frontier helper closure missing".into());
    }
    if frontier
        && (auxiliary.len() != FLUID_CLASSES.len()
            || !FLUID_CLASSES
                .iter()
                .all(|name| auxiliary.contains_key(*name))
            || receipt
                .as_ref()
                .and_then(|receipt| receipt["auxiliary_class_sha256"].as_object())
                != Some(auxiliary))
    {
        return Err("Unsupported fluid frontier class closure".into());
    }
    if !classes.symlink_metadata()?.is_dir() {
        return Err("Expanded population classpath membership changed".into());
    }
    let actual = fs::read_dir(&classes)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<BTreeSet<_>>>()?;
    let expected_paths = std::iter::once(farm_class.clone())
        .chain(auxiliary.keys().map(|name| classes.join(name)))
        .collect::<BTreeSet<_>>();
    if actual != expected_paths {
        return Err("Expanded population classpath membership changed".into());
    }
    if !readonly_class(&checked(&farm_class, class_sha)?) {
        return Err("Expanded population class must be read-only".into());
    }
    for (name, digest) in auxiliary {
        let digest = digest
            .as_str()
            .ok_or("Invalid fluid frontier class digest")?;
        if !readonly_class(&checked(&classes.join(name), digest)?) {
            return Err("Fluid frontier class must be read-only".into());
        }
    }
    let class_path = classes
        .to_str()
        .ok_or("Expanded population classpath is not UTF-8")?;
    profile["classes"] = json!(class_path);
    profile["binding_sha256"] = json!(expected);
    profile["target_cap"] = json!(FARM_TARGET_CAP);
    Ok(profile)
}

/// Verify the context profile when present, otherwise check the original farm profile.
pub fn farm_registration(tool: &Path) -> Result<Option<Value>> {
    let context = tool.join(CONTEXT_BINDING);
    if present(&context)? {
        return verify_farm(&context, CONTEXT_BINDING_SHA256, true).map(Some);
    }
    let farm = tool.join(FARM_BINDING);
    if present(&farm)? {
        return verify_farm(&farm, FARM_BINDING_SHA256, false).map(Some);
    }
    Ok(None)
}

fn identity_for(
    tool: &Path,
    package: &Value,
    farm: Option<Value>,
    package_sha: &str,
) -> Result<Value> {
    let producer = field(package, "producer")?;
    let native = field(package, "native_package")?;
    let decoder = field(producer, "validator_identity")?;
    Ok(json!({
        "reference": PROFILE,
        "package_sha256": package_sha,
        "farm": farm,
        "context_sha256": field(producer, "context_sha256")?,
        "entity_policy": field(native, "auxiliary_entity_context")?,
        "runtime_profile_sha256": field(producer, "runtime_profile_sha256")?,
        "settings": field(producer, "settings")?,
        "observer": field(producer, "observer_revision")?,
        "validator": hash(File::open(tool.join("populated_dynamic.py"))?)?,
        "facade": hash(File::open(tool.join("populated_cleanup.py"))?)?,
        "decoder": field(decoder, "populated_reference_v3.py")?,
        "farm_decoder": hash(File::open(tool.join("populated_farm.py"))?)?,
        "memory_gate": hash(File::open(tool.join("native_memory.py"))?)?,
        "cleanup_ready": false,
        "target_influence_closed": false,
        "rng_sync_proven": false
    }))
}

/// Return the current named dynamic profile identity when registered.
pub fn identity(tool: &Path) -> Result<Option<Value>> {
    let Some(package) = load_package(tool)? else {
        return Ok(None);
    };
    identity_for(tool, &package, farm_registration(tool)?, PACKAGE_SHA256).map(Some)
}

fn verify_links(profile: &Value) -> Result<()> {
    for (name, link) in object(profile, "links")? {
        let path = Path::new(name);
        let target = OsStr::new(string(link, "target")?);
        let resolved = OsStr::new(string(link, "resolved")?);
        if !path.symlink_metadata().is_ok_and(|info| info.is_symlink())
            || !fs::read_link(path).is_ok_and(|link| link.as_os_str() == target)
            || !fs::canonicalize(path).is_ok_and(|path| path.as_os_str() == resolved)
        {
            return Err(format!("Population runtime symlink drift: {name}").into());
        }
    }
    Ok(())
}

fn regular_members(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut paths = BTreeSet::new();
    let mut directories = vec![root.to_owned()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                directories.push(path);
            } else if path.is_file() {
                paths.insert(path);
            }
        }
    }
    Ok(paths)
}

fn verify_files(native: &Value, audit: bool) -> Result<()> {
    let files = object(native, "files")?;
    let mut first = None;
    let mut failures = 0;
    for (name, digest) in files {
        if let Err(error) = checked(
            Path::new(name),
            digest.as_str().ok_or("Invalid population file digest")?,
        ) {
            if !audit {
                return Err(error);
            }
            failures += 1;
            first.get_or_insert(error);
        }
    }
    if let Some(error) = first {
        return Err(format!("{failures} of {} named population dependencies failed verification. First failure: {error}",files.len()).into());
    }
    Ok(())
}

fn verify_assets(tool: &Path, package: &Value) -> Result<()> {
    let native = field(package, "native_package")?;
    verify_files(native, false)?;
    verify_helpers(tool, package, native)
}

fn verify_helpers(tool: &Path, package: &Value, native: &Value) -> Result<()> {
    let compiled_seal = Path::new(string(native, "compiled_seal_path")?);
    let profile = checked_json(
        &compiled_seal.with_file_name("profile-complete.json"),
        string(native, "runtime_profile_sha256")?,
    )?;
    verify_links(&profile)?;
    checked(
        Path::new(string(native, "baseline_context_path")?),
        string(native, "accepted_context_sha256")?,
    )?;
    let seal = checked_json(compiled_seal, string(native, "compiled_seal_sha256")?)?;
    let logical_classes = Path::new(string(field(native, "class_directories")?, "mapped")?);
    let classes = populated::installed(logical_classes)?;
    let files = object(&seal, "files")?;
    let expected = files
        .iter()
        .map(|(path, digest)| (Path::new(path), digest))
        .filter(|(path, _)| path.parent() == Some(logical_classes))
        .collect::<Vec<_>>();
    let installed_paths = expected
        .iter()
        .map(|(path, _)| populated::installed(path))
        .collect::<Result<BTreeSet<_>>>()?;
    let membership_error = "Population helper class membership drift";
    if installed_paths.is_empty()
        || !classes.is_dir()
        || regular_members(&classes)? != installed_paths
    {
        return Err(membership_error.into());
    }
    for (name, digest) in expected {
        checked(
            name,
            digest.as_str().ok_or("Invalid population class digest")?,
        )?;
    }
    checked(
        &tool.join("scanner_process_v2.py"),
        string(native, "process_guard_sha256")?,
    )?;
    checked(
        &tool.join("populated_reference_v3.py"),
        string(
            field(field(package, "producer")?, "validator_identity")?,
            "populated_reference_v3.py",
        )?,
    )?;
    Ok(())
}

/// Recheck the declared native dependencies and the process environment.
pub fn verify(tool: &Path, package: &Value) -> Result<()> {
    check_environment()?;
    verify_assets(tool, package)
}

/// Offline audit scans the full dependency list. Live checks still stop at the first failure.
pub(crate) fn audit(tool: &Path, package: &Value) -> Result<()> {
    check_environment()?;
    let native = field(package, "native_package")?;
    verify_files(native, true)?;
    verify_helpers(tool, package, native)
}

fn check_environment() -> Result<()> {
    if JAVA_ENVIRONMENT
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return Err("Native population runtime overrides are unsupported".into());
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use tempfile::tempdir;

    fn write(path: &Path, bytes: &[u8]) -> String {
        fs::write(path, bytes).unwrap();
        format!("{:x}", Sha256::digest(bytes))
    }

    fn write_json(path: &Path, value: &Value) -> String {
        write(path, &serde_json::to_vec(value).unwrap())
    }

    fn class(dir: &Path, name: &str) -> String {
        let file = dir.join(name);
        let digest = write(&file, name.as_bytes());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        digest
    }

    #[test]
    fn verifies_package_locator_and_reports_named_source_identity() {
        let root = tempdir().unwrap();
        let tool = root.path().join("tool");
        let reference = root.path().join("reference");
        let package_dir = root.path().join("product-v2");
        for dir in [&tool, &reference, &package_dir] {
            fs::create_dir(dir).unwrap();
        }
        let position = tool.join(DYNAMIC_BINDING);
        assert!(identity(&tool).unwrap().is_none());
        assert!(farm_registration(&tool).unwrap().is_none());
        let registered = || Ok(json!({"evidence_directory": reference}));
        assert!(load_bound_package(&position, "unused", registered)
            .unwrap()
            .is_none());

        let locator_fixture = package_dir.join("caller-package.json");
        let package = json!({
            "producer": {
                "context_sha256": "context hash",
                "runtime_profile_sha256": "profile hash",
                "settings": {"fixture": "value"},
                "observer_revision": "fixture observer",
                "validator_identity": {"populated_reference_v3.py": "decoder hash"}
            },
            "native_package": {"auxiliary_entity_context": "fixture policy"}
        });
        let package_sha = write_json(&locator_fixture, &package);
        let binding = json!({"profile": PROFILE, "package_sha256": package_sha});
        write_json(&position, &binding);
        assert_eq!(
            load_bound_package(&position, &package_sha, registered).unwrap(),
            Some(package.clone())
        );
        assert!(load_package(&tool).is_err()); // The fixture cannot satisfy the released pin.
        for name in [
            "populated_dynamic.py",
            "populated_cleanup.py",
            "populated_farm.py",
            "native_memory.py",
        ] {
            write(&tool.join(name), name.as_bytes());
        }
        let first = identity_for(&tool, &package, None, &package_sha).unwrap();
        assert_eq!(first["package_sha256"], package_sha);
        assert_eq!(first["context_sha256"], "context hash");
        assert_eq!(first["decoder"], "decoder hash");
        assert_eq!(first["entity_policy"], "fixture policy");
        assert_eq!(first["farm"], Value::Null);
        assert_eq!(first["cleanup_ready"], false);
        assert_eq!(first["rng_sync_proven"], false);
        let new_hash = write(&tool.join("native_memory.py"), b"changed");
        let updated = identity_for(&tool, &package, None, &package_sha).unwrap();
        assert_eq!(updated["memory_gate"], new_hash);
        assert_ne!(first, updated);

        write(&locator_fixture, b"changed");
        assert!(load_bound_package(&position, &package_sha, registered)
            .unwrap_err()
            .to_string()
            .contains("dependency changed"));
        fs::remove_file(&position).unwrap();
        symlink(root.path().join("missing"), &position).unwrap();
        assert_eq!(
            load_bound_package(&position, &package_sha, registered)
                .unwrap_err()
                .to_string(),
            "Named dynamic population binding changed"
        );
    }

    #[test]
    fn verifies_farm_and_context_class_closures() {
        let root = tempdir().unwrap();
        let classes = root.path().join("classes");
        fs::create_dir(&classes).unwrap();
        let class_sha = class(&classes, FARM_CLASS);

        let binding = root.path().join(FARM_BINDING);
        let farm = json!({
            "schema": "p01-farm-runtime-v1",
            "classes": classes,
            "class_sha256": class_sha
        });
        let binding_sha = write_json(&binding, &farm);
        let verified = verify_farm(&binding, &binding_sha, false).unwrap();
        assert_eq!(verified["target_cap"], FARM_TARGET_CAP);
        assert_eq!(verified["binding_sha256"], binding_sha);
        assert_eq!(verified["classes"], json!(classes));
        assert!(verify_farm(&binding, &binding_sha, true).is_err());

        let context_binding = root.path().join(CONTEXT_BINDING);
        let context_receipt = root.path().join("compiled.json");
        let closure = FLUID_CLASSES
            .iter()
            .map(|name| (name.to_string(), json!(class(&classes, name))))
            .collect::<Map<_, _>>();
        let mut receipt = json!({
            "class_sha256": class_sha,
            "fluid_cell_cap": 100000,
            "auxiliary_class_sha256": closure,
        });
        let mut profile = json!({
            "schema": "p01-farm-runtime-v2",
            "classes": classes,
            "class_sha256": class_sha,
            "compiled_receipt": context_receipt,
            "compiled_seal_sha256": write_json(&context_receipt, &receipt),
            "snapshot_scope": "all-loaded-v2",
            "fluid_closure": "native-frontier-v1",
            "fluid_cell_cap": 100000,
            "auxiliary_classes": closure
        });
        let context_sha = write_json(&context_binding, &profile);
        assert!(verify_farm(&context_binding, &context_sha, true).is_ok());
        assert!(farm_registration(root.path())
            .unwrap_err()
            .to_string()
            .contains(CONTEXT_BINDING));

        let extra = classes.join("extra");
        write(&extra, b"extra");
        assert_eq!(
            verify_farm(&context_binding, &context_sha, true)
                .unwrap_err()
                .to_string(),
            "Expanded population classpath membership changed"
        );
        fs::remove_file(extra).unwrap();
        let helper = classes.join(FLUID_CLASSES[0]);
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            verify_farm(&context_binding, &context_sha, true)
                .unwrap_err()
                .to_string(),
            "Fluid frontier class must be read-only"
        );
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o444)).unwrap();

        receipt["auxiliary_class_sha256"] = json!({});
        profile["compiled_seal_sha256"] = json!(write_json(&context_receipt, &receipt));
        let context_sha = write_json(&context_binding, &profile);
        assert_eq!(
            verify_farm(&context_binding, &context_sha, true)
                .unwrap_err()
                .to_string(),
            "Unsupported fluid frontier class closure"
        );
        profile["fluid_cell_cap"] = json!(99_999);
        let context_sha = write_json(&context_binding, &profile);
        assert_eq!(
            verify_farm(&context_binding, &context_sha, true)
                .unwrap_err()
                .to_string(),
            "Fluid frontier cell bound is not sealed"
        );
    }

    #[test]
    fn audit_counts_changed_and_missing_dependencies() {
        let root = tempdir().unwrap();
        let path = root.path().join("valid");
        let sha = write(&path, b"valid");
        let changed = root.path().join("changed");
        write(&changed, b"wrong");
        let missing = root.path().join("missing");
        let native = json!({"files":{(path.to_str().unwrap()):sha,(changed.to_str().unwrap()):sha,(missing.to_str().unwrap()):sha}});
        let message = verify_files(&native, true).unwrap_err().to_string();
        assert!(
            message.starts_with("2 of 3 named population dependencies"),
            "{message}"
        );
        assert!(verify_files(&native, false).is_err());
    }

    #[test]
    fn rechecks_native_file_content_links_and_complete_class_membership() {
        let root = tempdir().unwrap();
        let tool = root.path().canonicalize().unwrap();
        let class_directory = tool.join("classes");
        fs::create_dir(&class_directory).unwrap();
        let class_file = class_directory.join("P01Run.class");
        let class_sha = write(&class_file, b"compiled class");
        let seal_file = tool.join("compiled.json");
        let seal_sha = write_json(
            &seal_file,
            &json!({"files": {(class_file.to_str().unwrap()): class_sha}}),
        );
        let jar = tool.join("runtime.jar");
        let jar_sha = write(&jar, b"runtime");
        let context = tool.join("context.bin");
        let context_sha = write(&context, b"context");
        let link = tool.join("context-link");
        symlink("context.bin", &link).unwrap();
        let profile = tool.join("profile-complete.json");
        let profile_sha = write_json(
            &profile,
            &json!({
                "links": {(link.to_str().unwrap()): {"target": "context.bin", "resolved": context}}
            }),
        );
        let guard = tool.join("scanner_process_v2.py");
        let guard_sha = write(&guard, b"guard");
        let decoder_sha = write(&tool.join("populated_reference_v3.py"), b"decoder");
        let package = json!({
            "native_package": {
                "files": {(jar.to_str().unwrap()): jar_sha},
                "runtime_profile_sha256": profile_sha,
                "compiled_seal_path": seal_file,
                "compiled_seal_sha256": seal_sha,
                "baseline_context_path": context,
                "accepted_context_sha256": context_sha,
                "class_directories": {"mapped": class_directory},
                "process_guard_sha256": guard_sha
            },
            "producer": {"validator_identity": {"populated_reference_v3.py": decoder_sha}}
        });
        verify_assets(&tool, &package).unwrap();

        fs::remove_file(&link).unwrap();
        symlink("./context.bin", &link).unwrap();
        assert!(verify_assets(&tool, &package)
            .unwrap_err()
            .to_string()
            .contains("symlink drift"));
        fs::remove_file(&link).unwrap();
        symlink("context.bin", &link).unwrap();
        let nested = class_directory.join("nested");
        fs::create_dir(&nested).unwrap();
        let extra = nested.join("Unexpected.class");
        write(&extra, b"unexpected");
        assert_eq!(
            verify_assets(&tool, &package).unwrap_err().to_string(),
            "Population helper class membership drift"
        );
        fs::remove_file(extra).unwrap();
        write(&class_file, b"changed bytes");
        assert!(verify_assets(&tool, &package)
            .unwrap_err()
            .to_string()
            .contains("P01Run.class"));
        fs::remove_file(&class_file).unwrap();
        let copy = tool.join("copy");
        write(&copy, b"compiled class");
        symlink(copy, &class_file).unwrap();
        assert!(verify_assets(&tool, &package)
            .unwrap_err()
            .to_string()
            .contains("P01Run.class"));
        fs::remove_file(&class_file).unwrap();
        write(&class_file, b"compiled class");

        write(&guard, b"changed guard");
        assert!(verify_assets(&tool, &package)
            .unwrap_err()
            .to_string()
            .contains("scanner_process_v2.py"));
    }
}
