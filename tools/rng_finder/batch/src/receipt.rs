//! Validate a previously issued P01 receipt without decoding its saved result.

use crate::Result;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::Path,
};

const RECEIPT_HEADER: &[u8] = b"P01-VALIDATED-RECEIPT-V2\n";
const SCHEMA: &str = "p01-validated-receipt-v2";
const MAX_RECEIPT_BYTES: u64 = 96 * 1024 * 1024;
const MAX_WRAPPER_BYTES: u64 = 65_536;
const MAX_JSON_VALUES: usize = 2_000_000;
const INPUTS: [&str; 3] = ["snapshot.bin", "trace.bin", "side-effects.bin"];
const IMPLEMENTATION: [&str; 4] = [
    "populated_validated_receipt.py",
    "populated_reference_typed.py",
    "typed_storage.py",
    "populated_reference_v3.py",
];

fn checked_bytes(path: &Path, expected_sha256: &str, max_bytes: u64) -> Result<Vec<u8>> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err("Validated receipt size/path cap".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Do not follow a replacement symlink or block on a replacement FIFO.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err("Validated receipt size/path cap".into());
    }
    let mut raw = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > max_bytes {
        return Err("Validated receipt byte cap".into());
    }
    if format!("{:x}", Sha256::digest(&raw)) != expected_sha256 {
        return Err("Validated receipt byte change".into());
    }
    Ok(raw)
}

pub(crate) fn checked_json(raw: &[u8]) -> Result<Value> {
    parse_unique(raw, MAX_JSON_VALUES)
}

/// Projected inventories contain a JSON object for each consumer and fluid cell.
/// Keep their budget separate from the smaller, sealed receipt format.
pub(crate) fn checked_inventory(raw: &[u8]) -> Result<Value> {
    if raw.len() > 64 * 1024 * 1024 {
        return Err("Populated inventory exceeds the metadata size limit".into());
    }
    parse_unique(raw, 4_000_000)
}

pub(crate) fn parse_unique(raw: &[u8], limit: usize) -> Result<Value> {
    check_shape(raw, limit)?;
    let UniqueValue(value) = serde_json::from_slice(raw)?;
    Ok(value)
}

/// Read a digest-bound receipt wrapper without interpreting its fields.
pub(crate) fn load_wrapper(path: &Path, expected_sha256: &str) -> Result<Value> {
    checked_json(&checked_bytes(path, expected_sha256, MAX_WRAPPER_BYTES)?)
}

pub fn load(tool: &Path, receipt: &Path, expected_sha256: &str) -> Result<Value> {
    let raw = checked_bytes(receipt, expected_sha256, MAX_RECEIPT_BYTES)?;
    let body = raw
        .strip_prefix(RECEIPT_HEADER)
        .ok_or("Validated receipt preparse schema")?;
    let Value::Object(mut payload) = checked_json(body)? else {
        return Err("Validated receipt implementation changed".into());
    };
    let required = ["schema", "directory", "inputs", "implementation", "result"];
    if payload.len() != required.len()
        || required.iter().any(|key| !payload.contains_key(*key))
        || payload["schema"] != SCHEMA
        || payload["implementation"] != implementation(tool)?
    {
        return Err("Validated receipt implementation changed".into());
    }
    let directory = payload["directory"]
        .as_str()
        .ok_or("Invalid validated receipt directory")?;
    if payload["inputs"] != inputs(Path::new(directory))? {
        return Err("Validated reference byte identity changed; revalidation required".into());
    }
    Ok(payload.remove("result").expect("checked receipt fields"))
}

#[cfg(test)]
fn bounded_json_shape(raw: &[u8]) -> Result<()> {
    check_shape(raw, MAX_JSON_VALUES)
}

fn check_shape(raw: &[u8], limit: usize) -> Result<()> {
    let (mut depth, mut values) = (0i32, 0usize);
    let (mut quoted, mut escaped) = (false, false);
    for &byte in raw {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else {
            match byte {
                b'"' => {
                    quoted = true;
                    values += 1;
                }
                b'[' | b'{' => {
                    depth += 1;
                    values += 1;
                }
                b']' | b'}' => depth -= 1,
                b',' | b':' => values += 1,
                _ => (),
            }
        }
        if !(0..=64).contains(&depth) || values > limit {
            return Err("Validated receipt JSON memory/count bound".into());
        }
    }
    if depth != 0 || quoted {
        return Err("Incomplete validated receipt JSON".into());
    }
    Ok(())
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = UniqueValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::from(value)))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::from(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::from(value)))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::from(value)))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::from(value)))
    }

    fn visit_string<E: de::Error>(self, value: String) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::from(value)))
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(UniqueValue(value)) = seq.next_element()? {
            values.push(value);
        }
        Ok(UniqueValue(Value::Array(values)))
    }

    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<Self::Value, A::Error> {
        let mut values = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(de::Error::custom("Duplicate receipt JSON key"));
            }
            let UniqueValue(value) = map.next_value()?;
            values.insert(key, value);
        }
        Ok(UniqueValue(Value::Object(values)))
    }
}

pub fn inputs(directory: &Path) -> Result<Value> {
    let mut inputs = Map::new();
    for name in INPUTS {
        inputs.insert(name.to_owned(), identity(&directory.join(name))?);
    }
    Ok(Value::Object(inputs))
}

#[cfg(unix)]
fn identity(path: &Path) -> Result<Value> {
    use serde_json::{json, Number};
    use std::os::unix::fs::MetadataExt;

    fn nanos(seconds: i64, nanos: i64) -> Result<Number> {
        let exact = i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
        Number::from_i128(exact).ok_or_else(|| "Validated receipt timestamp out of range".into())
    }

    let metadata = fs::metadata(path)?;
    Ok(json!([
        metadata.dev(),
        metadata.ino(),
        metadata.size(),
        nanos(metadata.mtime(), metadata.mtime_nsec())?,
        nanos(metadata.ctime(), metadata.ctime_nsec())?,
        metadata.mode()
    ]))
}

#[cfg(not(unix))]
fn identity(_path: &Path) -> Result<Value> {
    Err("Validated receipt requires Unix file identity metadata".into())
}

fn implementation(tool: &Path) -> Result<Value> {
    let mut files = Map::new();
    for name in IMPLEMENTATION {
        let mut digest = Sha256::new();
        io::copy(&mut File::open(tool.join(name))?, &mut digest)?;
        files.insert(
            name.to_owned(),
            Value::String(format!("{:x}", digest.finalize())),
        );
    }
    Ok(Value::Object(files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_farm_metadata_has_a_separate_bounded_budget() {
        let row =
            r#"{"position":[-1,64,3],"state":"minecraft:grass","block_id":2,"tick_randomly":true}"#;
        let raw = format!("[{}]", vec![row; 118_892].join(","));
        assert!(checked_json(raw.as_bytes()).is_err());
        assert_eq!(
            checked_inventory(raw.as_bytes())
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            118_892
        );
        assert!(checked_inventory(br#"{"state":1,"state":2}"#).is_err());
        assert!(checked_inventory(&vec![b','; 4_000_001]).is_err());
    }

    #[test]
    fn shape_bounds_ignore_structure_inside_strings() -> Result<()> {
        bounded_json_shape(br#"{"key":"[{\"\\}],:"}"#)?;
        bounded_json_shape(&[vec![b'['; 64], vec![b']'; 64]].concat())?;
        for giant in [vec![b'['; 65], vec![b','; MAX_JSON_VALUES + 1], vec![b'}']] {
            assert_eq!(
                bounded_json_shape(&giant).unwrap_err().to_string(),
                "Validated receipt JSON memory/count bound"
            );
        }
        assert_eq!(
            bounded_json_shape(br#"{"unfinished\\"#)
                .unwrap_err()
                .to_string(),
            "Incomplete validated receipt JSON"
        );
        Ok(())
    }

    #[test]
    fn parse_rejects_duplicate_keys_through_nested_arrays() {
        let duplicate = br#"{"result":[{"a":false,"\u0061":true}]}"#;
        let result = serde_json::from_slice::<UniqueValue>(duplicate);
        assert!(
            matches!(result, Err(error) if error.to_string().contains("Duplicate receipt JSON key"))
        );
    }

    #[test]
    fn validates_digest_then_header_and_enforces_file_cap() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let receipt = temp.path().join("receipt");
        let body = b"wrong header";
        fs::write(&receipt, body)?;
        assert_eq!(
            load(temp.path(), &receipt, "wrong")
                .unwrap_err()
                .to_string(),
            "Validated receipt byte change"
        );
        let digest = format!("{:x}", Sha256::digest(body));
        assert_eq!(
            load(temp.path(), &receipt, &digest)
                .unwrap_err()
                .to_string(),
            "Validated receipt preparse schema"
        );
        OpenOptions::new()
            .write(true)
            .open(&receipt)?
            .set_len(MAX_RECEIPT_BYTES + 1)?;
        assert_eq!(
            load(temp.path(), &receipt, &digest)
                .unwrap_err()
                .to_string(),
            "Validated receipt size/path cap"
        );
        Ok(())
    }

    #[test]
    fn wrapper_checks_hash_and_accepts_json_at_the_exact_byte_cap() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let wrapper = temp.path().join("wrapper.json");
        let mut body = br#"{"producer":{"seed":"-42"},"receipt":[true,null]}"#.to_vec();
        body.resize(MAX_WRAPPER_BYTES as usize, b' ');
        fs::write(&wrapper, &body)?;
        let digest = format!("{:x}", Sha256::digest(&body));
        assert_eq!(
            load_wrapper(&wrapper, &digest)?,
            serde_json::json!({"producer":{"seed":"-42"},"receipt":[true,null]})
        );
        assert_eq!(
            load_wrapper(&wrapper, &"0".repeat(64))
                .unwrap_err()
                .to_string(),
            "Validated receipt byte change"
        );
        body.push(b' ');
        fs::write(&wrapper, &body)?;
        assert_eq!(
            load_wrapper(&wrapper, &format!("{:x}", Sha256::digest(&body)))
                .unwrap_err()
                .to_string(),
            "Validated receipt size/path cap"
        );
        assert!(load_wrapper(temp.path(), &digest).is_err());
        Ok(())
    }

    #[test]
    fn wrapper_rejects_duplicate_nested_keys_after_verifying_bytes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let wrapper = temp.path().join("wrapper.json");
        for body in [
            br#"{"receipt":[{"key":false,"\u006bey":true}]}"#.as_slice(),
            br#"{"key":false,"key":true}"#,
        ] {
            fs::write(&wrapper, body)?;
            let digest = format!("{:x}", Sha256::digest(body));
            assert!(load_wrapper(&wrapper, &digest)
                .unwrap_err()
                .to_string()
                .contains("Duplicate receipt JSON key"));
        }
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn wrapper_rejects_symlinks_with_matching_target_bytes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("wrapper.json");
        let target = temp.path().join("actual.json");
        let body = b"{}";
        fs::write(&target, body)?;
        std::os::unix::fs::symlink(target, &path)?;
        assert_eq!(
            load_wrapper(&path, &format!("{:x}", Sha256::digest(body)))
                .unwrap_err()
                .to_string(),
            "Validated receipt size/path cap"
        );
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn rejects_receipt_symlinks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let receipt = temp.path().join("receipt");
        std::os::unix::fs::symlink("absent", &receipt)?;
        assert_eq!(
            load(temp.path(), &receipt, "unused")
                .unwrap_err()
                .to_string(),
            "Validated receipt size/path cap"
        );
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn checks_local_implementation_and_exact_input_identity() -> Result<()> {
        use serde_json::json;

        let temp = tempfile::tempdir()?;
        let tool = temp.path();
        let directory = tool.join("evidence");
        fs::create_dir(&directory)?;
        for name in INPUTS {
            fs::write(directory.join(name), b"fixture")?;
        }
        for name in IMPLEMENTATION {
            fs::write(tool.join(name), name)?;
        }
        let receipt = tool.join("receipt");
        let encoded = json!(["scalar", "synthetic"]);
        let payload = json!({
            "schema": SCHEMA,
            "directory": directory,
            "inputs": inputs(&directory)?,
            "implementation": implementation(tool)?,
            "result": encoded
        });
        let mut raw = RECEIPT_HEADER.to_vec();
        serde_json::to_writer(&mut raw, &payload)?;
        fs::write(&receipt, &raw)?;
        let digest = format!("{:x}", Sha256::digest(&raw));
        assert_eq!(load(tool, &receipt, &digest)?, encoded);

        fs::write(tool.join(IMPLEMENTATION[0]), b"changed")?;
        assert_eq!(
            load(tool, &receipt, &digest).unwrap_err().to_string(),
            "Validated receipt implementation changed"
        );
        fs::write(tool.join(IMPLEMENTATION[0]), IMPLEMENTATION[0])?;
        // A replacement with the same bytes still has a different inode.
        fs::rename(directory.join(INPUTS[0]), directory.join("displaced"))?;
        fs::write(directory.join(INPUTS[0]), b"fixture")?;
        assert_eq!(
            load(tool, &receipt, &digest).unwrap_err().to_string(),
            "Validated reference byte identity changed; revalidation required"
        );
        Ok(())
    }
}
