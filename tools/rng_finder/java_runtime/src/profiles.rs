//! Identity checks for the reviewed generated-terrain receipts.
//!
//! A verified receipt still describes the original Python entry point and its
//! process guard. Checking their files does not authorize a native substitute.

mod audit;
pub use audit::audit_dependencies;

use crate::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
};

/// A registered checkout cannot fall back to standalone discovery, even if
/// the binding is invalid, unreadable or a dangling link.
pub fn require_standalone(tool: &Path) -> Result<()> {
    match tool.join("runtime-bindings.json").symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        _ => Err("Registered checkout detected. Use its registered runtime validator.".into()),
    }
}

const SCOPE: &str = "GENERATED-only Java1.12.2 DEFAULT Overworld; structuresON; emptyoptions";
const SLIME_FILE: &str = "generated-slime-eligibility.json";
const SLIME_SHA: &str = "b39bc6320218fd538cc4f91c08dfcfa668fd0eb66934c521b40656afd0bfd47d";
const SLIME_ID: &str = "official-server-slime-list-l01-v1";
const JVM_ENV: [&str; 4] = [
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "CLASSPATH",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Generation {
    Legacy,
    Current,
}

struct Receipt {
    binding: &'static str,
    binding_sha: &'static str,
    profile: &'static str,
    profile_sha: &'static str,
    id: &'static str,
    schema: &'static str,
}

impl Generation {
    fn receipt(self) -> Receipt {
        match self {
            Self::Legacy => Receipt {
                binding: "generated-runtime-binding.json",
                binding_sha: "8dcf8a3b83615d7799b8a12538d7463c487c75e10a5ed137606c5add95a74625",
                profile: "generated-runtime-profile.json",
                profile_sha: "a7ee5c2f9439a2b547d3ebcc500c3e47a7b3b80b0524f6fd58c35c116663be37",
                id: "official-server-generated-s2-v1",
                schema: "generated-runtime-binding-v1",
            },
            Self::Current => Receipt {
                binding: "generated-runtime-current-binding.json",
                binding_sha: "b5b3b0ed8041b81ed6a6fdd7950d427661504ce9683473c32ab00d942c7f5798",
                profile: "generated-runtime-current-profile.json",
                profile_sha: "1791d786f0fdc08c2a37ff0cb5958eace6586eef4f656cba316fe40961415961",
                id: "official-server-generated-s2-current-v2",
                schema: "generated-runtime-binding-v2",
            },
        }
    }
}

#[derive(Debug)]
pub struct Profile {
    pub id: &'static str,
    pub profile_sha256: &'static str,
    pub runtime_sha256: Option<String>,
    pub java: PathBuf,
    pub classes: PathBuf,
    pub jar: PathBuf,
    pub palette: PathBuf,
    pub process_sha256: String,
    palette_sha256: Option<String>,
    generation: Generation,
    slime: bool,
}

impl Profile {
    pub fn palette_sha256(&self) -> Option<&str> {
        self.palette_sha256.as_deref()
    }
}

/// Ordinary requests prefer the current receipt. Slime requests use the legacy receipt.
pub fn selected(tool: &Path, slime: bool) -> Result<Option<Profile>> {
    if !slime {
        if [
            "THREADSTONE_GENERATED_PROFILE",
            "THREADSTONE_GENERATED_BINDING",
        ]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|value| !value.is_empty()))
        {
            return Err("Generated runtime overrides prohibited.".into());
        }
        if let Some(profile) = inspect(tool, Generation::Current, false)? {
            return Ok(Some(profile));
        }
    }
    inspect(tool, Generation::Legacy, slime)
}

/// Revalidate the receipt and return paths from the freshly verified profile.
pub fn require(tool: &Path, profile: &Profile) -> Result<Profile> {
    selected(tool, profile.slime)?
        .filter(|current| {
            current.generation == profile.generation
                && current.profile_sha256 == profile.profile_sha256
        })
        .ok_or_else(|| "Reviewed generated runtime is not active.".into())
}

pub fn slime_authority(tool: &Path, profile: &Profile) -> Result<String> {
    let profile = require(tool, profile)?;
    let authority = read_exact_json(
        &tool.join(SLIME_FILE),
        SLIME_SHA,
        "Slime eligibility profile identity changed or unavailable.",
    )?;
    let runtime_sha256 = string(&authority, "runtime_sha256")?;
    if authority["schema"] != "generated-slime-eligibility-v1"
        || authority["id"] != SLIME_ID
        || authority["runtime_profile_id"] != profile.id
        || authority["runtime_profile_sha256"] != profile.profile_sha256
        || profile.runtime_sha256.as_deref() != Some(runtime_sha256)
    {
        return Err("Slime eligibility runtime/domain mismatch.".into());
    }
    verify_files(
        &authority,
        |path| Ok(path.to_owned()),
        "Slime eligibility evidence identity changed",
    )?;
    verify_hash(
        Path::new(string(&authority, "predicate_class")?),
        string(&authority, "predicate_class_sha256")?,
        "Slime native predicate identity changed.",
    )?;
    Ok(SLIME_ID.to_owned())
}

/// Check the process-guard source and JVM environment required by the original launcher.
pub fn verify_process_guard(tool: &Path, profile: &Profile) -> Result<()> {
    let profile = require(tool, profile)?;
    verify_hash(
        &tool.join("scanner_process.py"),
        &profile.process_sha256,
        "Generated runtime process guard changed.",
    )?;
    verify_java_environment(profile.generation)
}

fn read_profile(tool: &Path, generation: Generation) -> Result<Option<Value>> {
    let spec = generation.receipt();
    let binding_path = tool.join(spec.binding);
    match binding_path.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
        Ok(metadata) if metadata.is_symlink() && !binding_path.try_exists()? => {
            return Err("Generated runtime binding is a broken symlink.".into());
        }
        Ok(_) => {}
    }
    let binding = read_exact_json(
        &binding_path,
        spec.binding_sha,
        "Generated runtime binding identity changed.",
    )?;
    if binding
        != json!({
            "schema": spec.schema,
            "profile_id": spec.id,
            "profile_sha256": spec.profile_sha
        })
    {
        return Err("Unsupported generated runtime binding.".into());
    }
    let data = read_exact_json(
        &tool.join(spec.profile),
        spec.profile_sha,
        "Generated runtime profile identity changed.",
    )?;
    if data["id"] != spec.id || data["scope"] != SCOPE {
        return Err("Unsupported generated runtime domain.".into());
    }
    Ok(Some(data))
}

fn resolver(generation: Generation) -> Result<impl Fn(&Path) -> Result<PathBuf>> {
    let root = if generation == Generation::Current {
        Some(
            env::home_dir()
                .ok_or("Could not locate the generated runtime installation root")?
                .join(".local/share/rng-finder"),
        )
    } else {
        None
    };
    Ok(move |path: &Path| match &root {
        Some(root) => installed(root, path),
        None => Ok(path.to_owned()),
    })
}

fn inspect(tool: &Path, generation: Generation, slime: bool) -> Result<Option<Profile>> {
    let Some(data) = read_profile(tool, generation)? else {
        return Ok(None);
    };
    let spec = generation.receipt();
    let python = &data["python"];
    let python_path = Path::new(string(python, "path")?);
    if !python_path.is_absolute() {
        return Err("Generated runtime Python identity changed.".into());
    }
    verify_hash(
        python_path,
        string(python, "sha256")?,
        "Generated runtime Python identity changed.",
    )?;

    if generation == Generation::Current {
        verify_java_environment(generation)?;
    }
    let resolve = resolver(generation)?;
    let verified_files = verify_files(&data, &resolve, "Generated runtime artifact changed")?;
    if generation == Generation::Current {
        verify_links(&data)?;
    }
    let classes = resolve(Path::new(string(&data, "classes")?))?;
    let jar = resolve(Path::new(string(&data, "jar")?))?;
    let palette = resolve(Path::new(string(&data, "palette")?))?;
    let palette_sha256 = verified_files
        .get(&palette)
        .map(|digest| (*digest).to_owned());
    let class_files = data["class_files"]
        .as_array()
        .ok_or("Invalid generated runtime class files")?
        .iter()
        .map(|file| {
            let path = file
                .as_str()
                .ok_or("Invalid generated runtime class file")?;
            resolve(Path::new(path))
        })
        .collect::<Result<Vec<_>>>()?;
    verify_classes(&classes, class_files, &jar)?;
    Ok(Some(Profile {
        id: spec.id,
        profile_sha256: spec.profile_sha,
        runtime_sha256: data["runtime_sha256"].as_str().map(str::to_owned),
        java: PathBuf::from(string(&data, "java")?),
        classes,
        jar,
        palette,
        process_sha256: string(&data, "process_sha256")?.to_owned(),
        palette_sha256,
        generation,
        slime,
    }))
}

fn installed(root: &Path, path: &Path) -> Result<PathBuf> {
    let Ok(relative) = path.strip_prefix(root.join("receipts")) else {
        return Ok(path.to_owned());
    };
    if relative
        .components()
        .any(|part| part == Component::ParentDir)
    {
        return Err("Invalid runtime receipt path".into());
    }
    Ok(root.join("runtime").join(relative))
}

fn verify_java_environment(generation: Generation) -> Result<()> {
    if JVM_ENV.iter().any(|name| {
        env::var_os(name)
            .is_some_and(|value| generation == Generation::Current || !value.is_empty())
    }) {
        return Err("Generated runtime JVM injection.".into());
    }
    Ok(())
}

fn read_exact_json(path: &Path, digest: &str, error: &str) -> Result<Value> {
    let metadata = path.symlink_metadata().map_err(|cause| {
        io::Error::new(cause.kind(), format!("{error} {}: {cause}", path.display()))
    })?;
    if !metadata.is_file() {
        return Err(error.into());
    }
    let bytes = fs::read(path)?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(error.into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("Invalid generated runtime field: {key}").into())
}

fn verify_hash(path: &Path, digest: &str, error: &str) -> Result<()> {
    let actual = hash_file(path).map_err(|cause| {
        io::Error::new(cause.kind(), format!("{error} {}: {cause}", path.display()))
    })?;
    if actual != digest {
        return Err(error.into());
    }
    Ok(())
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Expected regular runtime file",
        ));
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verify_files<'a>(
    data: &'a Value,
    resolve: impl Fn(&Path) -> Result<PathBuf>,
    error: &str,
) -> Result<BTreeMap<PathBuf, &'a str>> {
    let mut verified = BTreeMap::new();
    for (name, digest) in data["files"]
        .as_object()
        .ok_or("Invalid generated runtime artifact list")?
    {
        let path = resolve(Path::new(name))?;
        let digest = digest
            .as_str()
            .ok_or("Invalid generated runtime artifact digest")?;
        verify_hash(&path, digest, &format!("{error}: {name}"))?;
        verified.insert(path, digest);
    }
    Ok(verified)
}

fn verify_links(data: &Value) -> Result<()> {
    for (name, link) in data["runtime_links"]
        .as_object()
        .ok_or("Invalid generated runtime link list")?
    {
        let target = Path::new(string(link, "target")?);
        let resolved = Path::new(string(link, "resolved")?);
        if fs::read_link(name)?.as_os_str() != target.as_os_str()
            || fs::canonicalize(name)?.as_os_str() != resolved.as_os_str()
        {
            return Err("Generated runtime link drift.".into());
        }
    }
    Ok(())
}

fn verify_classes(directory: &Path, mut expected: Vec<PathBuf>, jar: &Path) -> Result<()> {
    let mut actual = Vec::new();
    for entry in walkdir::WalkDir::new(directory).min_depth(1) {
        let entry = entry?;
        if entry.path().is_file() {
            actual.push(entry.into_path());
        }
    }
    actual.sort();
    expected.sort();
    if actual != expected {
        return Err("Generated runtime helper shadow files.".into());
    }
    for path in expected.iter().map(PathBuf::as_path).chain([jar]) {
        if !read_only_regular_file(path)? {
            return Err("Generated runtime artifact is not immutable/read-only.".into());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_only_regular_file(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = path.symlink_metadata()?;
    Ok(metadata.is_file() && metadata.permissions().mode() & 0o777 == 0o444)
}

#[cfg(not(unix))]
fn read_only_regular_file(_path: &Path) -> io::Result<bool> {
    // The reviewed Unix mode cannot be established with Windows attributes.
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_absence_and_identity_failure_are_distinct() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let tool = directory.path();
        assert!(inspect(tool, Generation::Current, false)?.is_none());
        assert!(selected(tool, true)?.is_none());

        fs::write(tool.join(Generation::Current.receipt().binding), b"{}")?;
        assert_eq!(
            inspect(tool, Generation::Current, false)
                .unwrap_err()
                .to_string(),
            "Generated runtime binding identity changed."
        );
        assert!(selected(tool, true)?.is_none());

        fs::write(tool.join(Generation::Legacy.receipt().binding), b"{}")?;
        assert_eq!(
            selected(tool, true).unwrap_err().to_string(),
            "Generated runtime binding identity changed."
        );
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn symlink_bindings_are_rejected_even_when_optional() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let tool = directory.path();
        let target = tool.join("missing");
        std::os::unix::fs::symlink(&target, tool.join(Generation::Legacy.receipt().binding))?;
        assert_eq!(
            selected(tool, true).unwrap_err().to_string(),
            "Generated runtime binding is a broken symlink."
        );
        fs::write(&target, b"{}")?;
        assert_eq!(
            selected(tool, true).unwrap_err().to_string(),
            "Generated runtime binding identity changed."
        );
        Ok(())
    }

    #[test]
    fn parses_only_the_bytes_matching_the_receipt_digest() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let record = directory.path().join("record.json");
        fs::write(&record, br#"{"data":"reviewed"}"#)?;
        let digest = hash_file(&record)?;
        assert_eq!(
            read_exact_json(&record, &digest, "identity changed")?,
            json!({"data": "reviewed"})
        );
        fs::write(&record, br#"{"data":"changed"}"#)?;
        assert_eq!(
            read_exact_json(&record, &digest, "identity changed")
                .unwrap_err()
                .to_string(),
            "identity changed"
        );
        Ok(())
    }

    #[test]
    fn installed_receipts_are_remapped_without_parent_traversal() -> Result<()> {
        let root = Path::new("runtime-home");
        assert_eq!(
            installed(root, &root.join("receipts/engine/file.jar"))?,
            root.join("runtime/engine/file.jar")
        );
        assert_eq!(
            installed(root, &root.join("receipts-backup/file.jar"))?,
            root.join("receipts-backup/file.jar")
        );
        assert!(installed(root, &root.join("receipts/../file.jar")).is_err());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn classes_require_exact_inventory_and_read_only_plain_files() -> Result<()> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let directory = tempfile::tempdir()?;
        let classes = directory.path().join("classes");
        fs::create_dir(&classes)?;
        let expected = classes.join("TerrainScan.class");
        let jar = directory.path().join("server.jar");
        for file in [&expected, &jar] {
            fs::write(file, b"fixture")?;
            fs::set_permissions(file, fs::Permissions::from_mode(0o444))?;
        }
        verify_classes(&classes, vec![expected.clone()], &jar)?;
        let shadow = classes.join("Shadow.class");
        fs::write(&shadow, b"fixture")?;
        assert_eq!(
            verify_classes(&classes, vec![expected.clone()], &jar)
                .unwrap_err()
                .to_string(),
            "Generated runtime helper shadow files."
        );
        fs::remove_file(shadow)?;
        fs::set_permissions(&jar, fs::Permissions::from_mode(0o644))?;
        assert!(verify_classes(&classes, vec![expected.clone()], &jar).is_err());
        fs::set_permissions(&jar, fs::Permissions::from_mode(0o444))?;
        fs::remove_file(&expected)?;
        symlink(&jar, &expected)?;
        assert!(verify_classes(&classes, vec![expected], &jar).is_err());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn runtime_links_pin_literal_target_and_resolved_path() -> Result<()> {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("java");
        let link = directory.path().join("java-link");
        fs::write(&target, b"fixture")?;
        symlink("java", &link)?;
        let data = json!({"runtime_links": { (link.to_str().unwrap()): {
            "target": "java",
            "resolved": target.canonicalize()?
        }}});
        verify_links(&data)?;
        fs::remove_file(&link)?;
        symlink("./java", &link)?;
        assert_eq!(
            verify_links(&data).unwrap_err().to_string(),
            "Generated runtime link drift."
        );
        Ok(())
    }
}
