//! Decode the Python receipt's tagged arrays without expanding block indices into JSON.
use crate::{snapshot::Snapshot, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{from_value, Value};
use std::collections::BTreeMap;

fn tag(v: &Value) -> Result<&str> {
    let values = v.as_array().ok_or("Missing validated receipt tag")?;
    match values.as_slice() {
        [Value::String(tag), _]
            if matches!(tag.as_str(), "scalar" | "dict" | "list" | "tuple" | "bytes") =>
        {
            Ok(tag)
        }
        [Value::String(tag), _, _, _] if tag == "array" => Ok(tag),
        _ => Err("Unknown or malformed validated receipt value".into()),
    }
}
fn items<'a>(v: &'a Value, expected: &str) -> Result<&'a [Value]> {
    if tag(v)? != expected {
        return Err(format!("Expected receipt {expected}").into());
    }
    v[1].as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "Expected receipt sequence".into())
}
fn pairs(v: &Value) -> Result<impl Iterator<Item = Result<(&Value, &Value)>>> {
    Ok(items(v, "dict")?
        .iter()
        .map(|pair| match pair.as_array().map(Vec::as_slice) {
            Some([key, value]) => Ok((key, value)),
            _ => Err("Invalid receipt key/value pair".into()),
        }))
}
fn fields(v: &Value) -> Result<BTreeMap<&str, &Value>> {
    let mut map = BTreeMap::new();
    for pair in pairs(v)? {
        let (key, value) = pair?;
        if tag(key)? != "scalar"
            || map
                .insert(key[1].as_str().ok_or("Expected receipt field")?, value)
                .is_some()
        {
            return Err("Invalid or duplicate receipt field".into());
        }
    }
    Ok(map)
}
fn field<'a>(map: &BTreeMap<&str, &'a Value>, name: &str) -> Result<&'a Value> {
    map.get(name)
        .copied()
        .ok_or_else(|| format!("Missing receipt field {name}").into())
}

fn exact_fields<'a, const N: usize>(v: &'a Value, names: [&str; N]) -> Result<[&'a Value; N]> {
    let map = fields(v)?;
    if map.len() != N {
        return Err(format!(
            "Expected exactly these receipt fields: {}",
            names.join(", ")
        )
        .into());
    }
    let mut values = [&Value::Null; N];
    for (slot, name) in values.iter_mut().zip(names) {
        *slot = field(&map, name)?;
    }
    Ok(values)
}

fn plain(v: &Value) -> Result<Value> {
    Ok(match tag(v)? {
        "scalar" => scalar(v)?.clone(),
        container @ ("list" | "tuple") => sequence(v, container)?,
        "dict" => Value::Object(
            fields(v)?
                .into_iter()
                .map(|(k, v)| Ok((k.to_owned(), plain(v)?)))
                .collect::<Result<_>>()?,
        ),
        _ => return Err("Unknown validated receipt value".into()),
    })
}

fn scalar(v: &Value) -> Result<&Value> {
    if tag(v)? != "scalar" || v[1].is_array() || v[1].is_object() {
        return Err("Expected receipt scalar".into());
    }
    Ok(&v[1])
}

fn sequence(v: &Value, expected: &str) -> Result<Value> {
    Ok(Value::Array(
        items(v, expected)?
            .iter()
            .map(plain)
            .collect::<Result<_>>()?,
    ))
}
fn blob(value: &Value, size: usize) -> Result<Vec<u8>> {
    let encoded = match tag(value)? {
        "bytes" => &value[1],
        "array" if value[1] == "H" => &value[3],
        _ => return Err("Invalid validated receipt blob".into()),
    };
    let mut bytes = STANDARD.decode(encoded.as_str().ok_or("Expected base64 receipt blob")?)?;
    if bytes.len() != size {
        return Err("Invalid receipt array size".into());
    }
    if value[0] == "array" {
        match value[2].as_str() {
            Some("little") => {
                for pair in bytes.as_chunks_mut::<2>().0 {
                    pair.swap(0, 1)
                }
            }
            Some("big") => {}
            _ => return Err("Invalid receipt array byte order".into()),
        }
    }
    Ok(bytes)
}

// Reuse the wire decoder for all palette, pairing, flags and height checks.
fn snapshot(value: &Value) -> Result<Snapshot> {
    let [palette, columns, changed] = exact_fields(value, ["palette", "columns", "changed_cells"])?;
    let palette = items(palette, "list")?;
    let mut raw = 0x50305301_i32.to_be_bytes().to_vec();
    raw.extend(i32::try_from(palette.len())?.to_be_bytes());
    for row in palette {
        let [state, block, tick] = exact_fields(row, ["state", "block_id", "tick_randomly"])?;
        let state = scalar(state)?.as_str().ok_or("Missing receipt state")?;
        raw.extend(u16::try_from(state.len())?.to_be_bytes());
        raw.extend(state.as_bytes());
        raw.extend(from_value::<i32>(scalar(block)?.clone())?.to_be_bytes());
        raw.push(u8::from(from_value::<bool>(scalar(tick)?.clone())?));
    }
    for pair in pairs(columns)? {
        let (key, value) = pair?;
        let (phase, x, z): (u8, i32, i32) = from_value(sequence(key, "tuple")?)?;
        let [states, biomes, heights, lights, populated, light_populated] = exact_fields(
            value,
            [
                "states",
                "biomes",
                "heights",
                "lights",
                "populated",
                "light_populated",
            ],
        )?;
        raw.push(phase);
        raw.extend(x.to_be_bytes());
        raw.extend(z.to_be_bytes());
        for flag in [populated, light_populated] {
            raw.push(u8::from(from_value::<bool>(scalar(flag)?.clone())?));
        }
        if tag(states)? != "array" || tag(biomes)? != "bytes" {
            return Err("Invalid receipt column".into());
        }
        raw.extend(blob(states, 131072)?);
        raw.extend(blob(biomes, 256)?);
        let heights: Vec<i32> = from_value(sequence(heights, "tuple")?)?;
        let lights = items(lights, "list")?;
        if heights.len() != 256 || lights.len() != 16 {
            return Err("Invalid receipt column dimensions".into());
        }
        for height in heights {
            raw.extend(height.to_be_bytes())
        }
        for light in lights {
            if tag(light)? == "bytes" {
                raw.push(1);
                raw.extend(blob(light, 4096)?);
            } else if scalar(light)?.is_null() {
                raw.push(0)
            } else {
                return Err("Invalid receipt light".into());
            }
        }
    }
    raw.push(127);
    let decoded = Snapshot::reference(&raw)?;
    if *scalar(changed)? != serde_json::json!(decoded.changed_cells) {
        return Err("Receipt changed cell count mismatch".into());
    }
    Ok(decoded)
}

fn trace(value: &Value) -> Result<Value> {
    let trace = fields(value)?;
    for name in ["initial_world_random", "final_world_random"] {
        if let Some(checkpoint) = trace.get(name) {
            items(checkpoint, "tuple")?;
        }
    }
    if let Some(owners) = trace.get("entity_context_owner_facts") {
        items(owners, "list")?;
    }
    if let Some(frontier) = trace.get("frontier") {
        for row in fields(frontier)?.into_values() {
            items(row, "list")?;
        }
    }
    plain(value)
}

fn check_nbt(value: &Value) -> Result<()> {
    let [kind, payload] = items(value, "tuple")? else {
        return Err("Expected two fields in receipt NBT tag".into());
    };
    match scalar(kind)?.as_u64() {
        Some(9) => {
            for item in items(payload, "list")? {
                check_nbt(item)?;
            }
        }
        Some(10) => {
            for item in fields(payload)?.into_values() {
                check_nbt(item)?;
            }
        }
        Some(0..=12) if scalar(payload)?.is_string() => (),
        _ => return Err("Invalid receipt NBT tag".into()),
    }
    Ok(())
}

fn check_named_tags(values: &Value) -> Result<()> {
    for record in items(values, "list")? {
        let [name, payload] = items(record, "tuple")? else {
            return Err("Expected two fields in named receipt NBT tag".into());
        };
        if !scalar(name)?.is_string() {
            return Err("Invalid name in receipt NBT tag".into());
        }
        check_nbt(payload)?;
    }
    Ok(())
}

fn side_effects(value: &Value) -> Result<Value> {
    let side_effects = fields(value)?;
    for name in ["entities", "structures"] {
        if let Some(records) = side_effects.get(name) {
            check_named_tags(records)?;
        }
    }
    if let Some(chunks) = side_effects.get("chunks") {
        for chunk in items(chunks, "list")? {
            let [_, block_entities] = items(chunk, "tuple")? else {
                return Err("Expected two fields in receipt chunk record".into());
            };
            check_named_tags(block_entities)?;
        }
    }
    if let Some(ticks) = side_effects.get("ticks") {
        for tick in items(ticks, "list")? {
            items(tick, "tuple")?;
        }
    }
    if let Some(metadata) = side_effects.get("metadata") {
        if let Some(gamerules) = fields(metadata)?.get("gamerules") {
            check_nbt(gamerules)?;
        }
    }
    plain(value)
}

pub struct CompactCapture {
    pub snapshot: Snapshot,
    pub trace: Value,
    pub side_effects: Value,
    pub input_sha256: Value,
}
pub fn decode(encoded: &Value) -> Result<CompactCapture> {
    let map = fields(encoded)?;
    if map.len() != 4 {
        return Err("Validated receipt required result fields".into());
    }
    Ok(CompactCapture {
        snapshot: snapshot(field(&map, "snapshot")?)?,
        trace: trace(field(&map, "trace")?)?,
        side_effects: side_effects(field(&map, "side_effects")?)?,
        input_sha256: plain(field(&map, "input_sha256")?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dict(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
        json!([
            "dict",
            fields
                .into_iter()
                .map(|(name, value)| json!([["scalar", name], value]))
                .collect::<Vec<_>>()
        ])
    }

    fn pair_snapshot() -> Value {
        let column = |populated| {
            dict([
                (
                    "states",
                    json!(["array", "H", "big", STANDARD.encode(vec![0; 131072])]),
                ),
                ("biomes", json!(["bytes", STANDARD.encode([0; 256])])),
                ("heights", json!(["tuple", vec![json!(["scalar", 1]); 256]])),
                ("lights", json!(["list", vec![json!(["scalar", null]); 16]])),
                ("populated", json!(["scalar", populated])),
                ("light_populated", json!(["scalar", false])),
            ])
        };
        let air = dict([
            ("state", json!(["scalar", "minecraft:air"])),
            ("block_id", json!(["scalar", 0])),
            ("tick_randomly", json!(["scalar", false])),
        ]);
        let key = |phase| json!(["tuple", [["scalar", phase], ["scalar", -1], ["scalar", 0]]]);
        dict([
            ("palette", json!(["list", [air]])),
            (
                "columns",
                json!(["dict", [[key(1), column(false)], [key(2), column(true)]]]),
            ),
            ("changed_cells", json!(["scalar", 0])),
        ])
    }

    fn field_mut<'a>(value: &'a mut Value, name: &str) -> &'a mut Value {
        let row = value[1]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry[0][1] == name)
            .unwrap();
        &mut row[1]
    }

    #[test]
    fn decodes_both_array_orders_and_rejects_truncation() {
        for (order, input) in [("little", [2, 1]), ("big", [1, 2])] {
            let v = json!(["array", "H", order, STANDARD.encode(input)]);
            assert_eq!(blob(&v, 2).unwrap(), [1, 2]);
            assert!(blob(&v, 4).is_err());
        }
    }
    #[test]
    fn duplicate_encoded_keys_are_rejected() {
        let row = json!([["scalar", "name"], ["scalar", 42]]);
        assert!(plain(&json!(["dict", [row, row]])).is_err());
    }

    #[test]
    fn rejects_extra_snapshot_palette_and_column_fields() -> Result<()> {
        let valid = pair_snapshot();
        assert_eq!(snapshot(&valid)?.changed_cells, Some(0));
        let add_extra = |value: &mut Value| {
            value[1]
                .as_array_mut()
                .unwrap()
                .push(json!([["scalar", "extra"], ["scalar", 1]]));
        };
        for location in ["snapshot", "palette", "column"] {
            let mut changed = valid.clone();
            match location {
                "snapshot" => add_extra(&mut changed),
                "palette" => add_extra(&mut field_mut(&mut changed, "palette")[1][0]),
                "column" => add_extra(&mut field_mut(&mut changed, "columns")[1][0][1]),
                _ => unreachable!(),
            }
            let error = snapshot(&changed).unwrap_err().to_string();
            assert!(
                error.contains("Expected exactly these receipt fields"),
                "{error}"
            );
        }
        Ok(())
    }

    #[test]
    fn checks_snapshot_list_tuple_and_unknown_tags() {
        let mut changed = pair_snapshot();
        let column = &mut field_mut(&mut changed, "columns")[1][0][1];
        field_mut(column, "lights")[0] = json!("unknown");
        assert!(snapshot(&changed)
            .unwrap_err()
            .to_string()
            .contains("Unknown or malformed"));

        let mut changed = pair_snapshot();
        let column = &mut field_mut(&mut changed, "columns")[1][0][1];
        field_mut(column, "heights")[0] = json!("list");
        assert!(snapshot(&changed)
            .unwrap_err()
            .to_string()
            .contains("Expected receipt tuple"));

        let mut changed = pair_snapshot();
        field_mut(&mut changed, "columns")[1][0][0][0] = json!("list");
        assert!(snapshot(&changed)
            .unwrap_err()
            .to_string()
            .contains("Expected receipt tuple"));

        let mut changed = pair_snapshot();
        field_mut(&mut changed, "palette")[0] = json!("tuple");
        assert!(snapshot(&changed)
            .unwrap_err()
            .to_string()
            .contains("Expected receipt list"));
    }

    #[test]
    fn checks_trace_checkpoint_and_nested_nbt_container_types() -> Result<()> {
        let checkpoint = json!([["scalar", 12], ["scalar", false], ["scalar", 0]]);
        assert!(trace(&dict([(
            "initial_world_random",
            json!(["tuple", checkpoint])
        )]))
        .is_ok());
        assert!(trace(&dict([(
            "initial_world_random",
            json!(["list", checkpoint])
        )]))
        .is_err());

        let nbt = |tag| json!([tag, [["scalar", 10], dict([])]]);
        let effects = |tag| {
            dict([(
                "entities",
                json!([
                    "list",
                    [["tuple", [["scalar", "minecraft:wolf"], nbt(tag)]]]
                ]),
            )])
        };
        assert!(side_effects(&effects("tuple")).is_ok());
        assert!(side_effects(&effects("list")).is_err());
        Ok(())
    }
}
