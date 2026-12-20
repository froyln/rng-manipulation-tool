//! Decode native population side effects and canonicalize entity UUID fields.

use crate::{snapshot::Reader, Result};
use serde_json::{Map, Value};

const MAGIC: i32 = 0x50304e01;
const BYTE_CAP: i32 = 16 * 1024 * 1024;
const NBT_DEPTH_CAP: usize = 64;
const RECORD_CAP: i32 = 100_000;
const CHUNK_CAP: i32 = 512;
const TICK_CAP: i32 = 1_000_000;
const LIST: u8 = 9;
const COMPOUND: u8 = 10;

fn hex(raw: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(raw.len() * 2);
    for &byte in raw {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

fn nbt(reader: &mut Reader<'_>, depth: usize) -> Result<Value> {
    if depth > NBT_DEPTH_CAP {
        return Err("Side-effect NBT depth cap".into());
    }
    let kind = reader.byte()?;
    let payload = match kind {
        COMPOUND => {
            let mut fields = Map::new();
            for _ in 0..reader.count(RECORD_CAP)? {
                let name = reader.text()?;
                if fields.contains_key(name) {
                    return Err("Duplicate native NBT key".into());
                }
                fields.insert(name.into(), nbt(reader, depth + 1)?);
            }
            Value::Object(fields)
        }
        LIST => {
            let mut elements = Vec::new();
            for _ in 0..reader.count(RECORD_CAP)? {
                elements.push(nbt(reader, depth + 1)?);
            }
            Value::Array(elements)
        }
        0..=12 => {
            let len = reader.count(BYTE_CAP)?;
            hex(reader.take(len)?).into()
        }
        _ => return Err("Unknown NBT type".into()),
    };
    Ok(Value::Array(vec![kind.into(), payload]))
}

fn named_tags(reader: &mut Reader<'_>) -> Result<Value> {
    let mut records = Vec::new();
    for _ in 0..reader.count(RECORD_CAP)? {
        records.push(Value::Array(vec![reader.text()?.into(), nbt(reader, 0)?]));
    }
    Ok(Value::Array(records))
}

pub fn side_effects(raw: &[u8]) -> Result<Value> {
    if raw.len() > BYTE_CAP as usize {
        return Err("Side-effect byte cap".into());
    }
    let mut reader = Reader::new(raw);
    if reader.int()? != MAGIC {
        return Err("Wrong side-effect protocol".into());
    }
    let metadata = Value::Object(Map::from_iter([
        ("total_time".into(), reader.long()?.into()),
        ("world_time".into(), reader.long()?.into()),
        ("raining".into(), (reader.byte()? != 0).into()),
        ("thundering".into(), (reader.byte()? != 0).into()),
        ("difficulty".into(), reader.int()?.into()),
        ("gamerules".into(), nbt(&mut reader, 0)?),
    ]));
    let entities = named_tags(&mut reader)?;
    let mut chunks = Vec::new();
    for _ in 0..reader.count(CHUNK_CAP)? {
        chunks.push(Value::Array(vec![
            reader.text()?.into(),
            named_tags(&mut reader)?,
        ]));
    }
    let mut ticks = Vec::new();
    for _ in 0..reader.count(TICK_CAP)? {
        ticks.push(Value::Array(vec![
            reader.text()?.into(),
            reader.int()?.into(),
            reader.long()?.into(),
            reader.int()?.into(),
        ]));
    }
    let structures = named_tags(&mut reader)?;
    reader.end()?;
    Ok(Value::Object(Map::from_iter([
        ("metadata".into(), metadata),
        ("entities".into(), entities),
        ("chunks".into(), Value::Array(chunks)),
        ("ticks".into(), Value::Array(ticks)),
        ("structures".into(), structures),
    ])))
}

fn tag_payload(tag: &mut Value, kind: u8) -> Option<&mut Value> {
    if tag.get(0)?.as_u64()? == u64::from(kind) {
        tag.get_mut(1)
    } else {
        None
    }
}

fn exclude_uuids(
    compound: &mut Map<String, Value>,
    index: usize,
    prefix: &str,
    excluded: &mut Vec<Value>,
) {
    for key in ["UUIDMost", "UUIDLeast"] {
        if let Some(value) = compound.remove(key) {
            excluded.push(Value::Array(vec![
                index.into(),
                format!("{prefix}{key}").into(),
                value,
            ]));
        }
    }
}

/// Compare native side effects while retaining every excluded UUID and its path.
pub fn canonical_entities(data: &Value) -> Result<(Value, Vec<Value>)> {
    let mut result = data.clone();
    let mut excluded = Vec::new();
    let entities = result
        .get_mut("entities")
        .and_then(Value::as_array_mut)
        .ok_or("Invalid native entity records")?;
    for (index, entity) in entities.iter_mut().enumerate() {
        let compound = entity
            .get_mut(1)
            .and_then(|tag| tag_payload(tag, COMPOUND))
            .and_then(Value::as_object_mut)
            .ok_or("Invalid native entity compound")?;
        exclude_uuids(compound, index, "", &mut excluded);
        let Some(attributes) = compound
            .get_mut("Attributes")
            .and_then(|tag| tag_payload(tag, LIST))
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for (ai, attribute) in attributes.iter_mut().enumerate() {
            let Some(modifiers) = tag_payload(attribute, COMPOUND)
                .and_then(|payload| payload.get_mut("Modifiers"))
                .and_then(|tag| tag_payload(tag, LIST))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for (mi, modifier) in modifiers.iter_mut().enumerate() {
                if let Some(fields) = tag_payload(modifier, COMPOUND).and_then(Value::as_object_mut)
                {
                    let prefix = format!("Attributes/{ai}/Modifiers/{mi}/");
                    exclude_uuids(fields, index, &prefix, &mut excluded);
                }
            }
        }
    }
    Ok((result, excluded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn header() -> Vec<u8> {
        let mut raw = MAGIC.to_be_bytes().to_vec();
        raw.extend_from_slice(&42_i64.to_be_bytes());
        raw.extend_from_slice(&(-2500_i64).to_be_bytes());
        raw.extend_from_slice(&[1, 0]);
        raw.extend_from_slice(&3_i32.to_be_bytes());
        raw
    }

    fn text(raw: &mut Vec<u8>, value: &str) {
        raw.extend_from_slice(&(value.len() as u16).to_be_bytes());
        raw.extend_from_slice(value.as_bytes());
    }

    fn count(raw: &mut Vec<u8>, n: i32) {
        raw.extend_from_slice(&n.to_be_bytes());
    }

    fn scalar(raw: &mut Vec<u8>, kind: u8, data: &[u8]) {
        raw.push(kind);
        count(raw, data.len() as i32);
        raw.extend_from_slice(data);
    }

    fn empty_compound(raw: &mut Vec<u8>) {
        raw.push(COMPOUND);
        count(raw, 0);
    }

    #[test]
    fn decodes_every_side_effect_section() {
        let mut raw = header();
        raw.push(COMPOUND);
        count(&mut raw, 1);
        text(&mut raw, "doDaylightCycle");
        scalar(&mut raw, 8, &[0, 4, b't', b'r', b'u', b'e']);

        count(&mut raw, 1);
        text(&mut raw, "villager");
        raw.push(COMPOUND);
        count(&mut raw, 1);
        text(&mut raw, "Tags");
        raw.push(LIST);
        count(&mut raw, 2);
        scalar(&mut raw, 8, &[0x02, 0xab]);
        empty_compound(&mut raw);

        count(&mut raw, 1);
        text(&mut raw, "-1,3");
        count(&mut raw, 1);
        text(&mut raw, "-1,12,53");
        empty_compound(&mut raw);

        count(&mut raw, 1);
        text(&mut raw, "-2,100,1000");
        count(&mut raw, 79);
        raw.extend_from_slice(&i64::MAX.to_be_bytes());
        count(&mut raw, -1);

        count(&mut raw, 1);
        text(&mut raw, "Village");
        scalar(&mut raw, 12, &[0xfe, 0xff]);

        assert_eq!(
            side_effects(&raw).unwrap(),
            json!({
                "metadata": {"total_time": 42, "world_time": -2500, "raining": true,
                             "thundering": false, "difficulty": 3,
                             "gamerules": [10, {"doDaylightCycle": [8, "000474727565"]}]},
                "entities": [["villager", [10, {"Tags": [9, [[8, "02ab"], [10, {}]]]}]]],
                "chunks": [["-1,3", [["-1,12,53", [10, {}]]]]],
                "ticks": [["-2,100,1000", 79, i64::MAX, -1]],
                "structures": [["Village", [12, "feff"]]],
            })
        );
        raw.push(0);
        assert_eq!(
            side_effects(&raw).unwrap_err().to_string(),
            "Trailing populated-reference output"
        );
    }

    #[test]
    fn rejects_malformed_tags_and_out_of_range_nested_counts() {
        let mut duplicate = vec![COMPOUND];
        count(&mut duplicate, 2);
        text(&mut duplicate, "dup");
        scalar(&mut duplicate, 8, &[]);
        text(&mut duplicate, "dup");

        let mut deep = Vec::new();
        for _ in 0..=NBT_DEPTH_CAP {
            deep.push(LIST);
            count(&mut deep, 1);
        }
        scalar(&mut deep, 0, &[]);

        let mut wide = vec![LIST];
        count(&mut wide, RECORD_CAP + 1);

        for (tag, expected) in [
            (vec![13], "Unknown NBT type"),
            (vec![8, 0, 0, 0, 1], "Truncated populated-reference output"),
            (duplicate, "Duplicate native NBT key"),
            (deep, "Side-effect NBT depth cap"),
            (wide, "Populated-reference count cap"),
        ] {
            let mut raw = header();
            raw.extend(tag);
            assert_eq!(side_effects(&raw).unwrap_err().to_string(), expected);
        }
        assert_eq!(
            side_effects(&[0; 4]).unwrap_err().to_string(),
            "Wrong side-effect protocol"
        );
    }

    #[test]
    fn canonicalizes_only_explicit_entity_uuid_paths() {
        let original = json!({
            "entities": [
                ["villager", [10, {
                    "UUIDLeast": [4, "01"],
                    "UUIDMost": [4, "02"],
                    "UUID": [11, "03"],
                    "Owner": [10, {"UUIDMost": [4, "04"]}],
                    "Attributes": [9, [
                        [8, "05"],
                        [10, {"Modifiers": [9, [
                            [4, "06"],
                            [10, {"UUIDLeast": [4, "07"], "UUIDMost": [4, "08"], "Amount": [6, "09"]}]
                        ]], "UUIDLeast": [4, "0a"]}]
                    ]]
                }]],
                ["zombie", [10, {"UUIDLeast": [4, "0b"], "Attributes": [10, {}]}]],
            ],
            "chunks": [["-1,3", [["-1,12,53", [10, {"UUIDLeast": [4, "0c"]}]]]]],
        });
        let (canonical, excluded) = canonical_entities(&original).unwrap();
        assert_eq!(
            canonical,
            json!({
                "entities": [
                    ["villager", [10, {
                        "UUID": [11, "03"],
                        "Owner": [10, {"UUIDMost": [4, "04"]}],
                        "Attributes": [9, [
                            [8, "05"],
                            [10, {"Modifiers": [9, [[4, "06"], [10, {"Amount": [6, "09"]}]]],
                                  "UUIDLeast": [4, "0a"]}]
                        ]]
                    }]],
                    ["zombie", [10, {"Attributes": [10, {}]}]],
                ],
                "chunks": original["chunks"],
            })
        );
        assert_eq!(
            json!(excluded),
            json!([
                [0, "UUIDMost", [4, "02"]],
                [0, "UUIDLeast", [4, "01"]],
                [0, "Attributes/1/Modifiers/1/UUIDMost", [4, "08"]],
                [0, "Attributes/1/Modifiers/1/UUIDLeast", [4, "07"]],
                [1, "UUIDLeast", [4, "0b"]],
            ])
        );
        assert_eq!(original["entities"][0][1][1]["UUIDMost"], json!([4, "02"]));
    }
}
