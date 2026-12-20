//! Decode captured P01 columns. Structural checks do not authenticate a receipt.
use crate::Result;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub type Column = (i32, i32, i32);
type Coord = (i32, i32);
const CAP: usize = 128 * 1024 * 1024;
const V1: i32 = 0x50305301;
const V2: i32 = 0x50305302;
#[derive(Debug, PartialEq)]
pub struct Metadata {
    pub populated: bool,
    pub light_populated: bool,
    pub biomes: [u8; 256],
    pub heights: [i32; 256],
    pub lights: [Option<Vec<u8>>; 16],
}
#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub palette: Vec<Value>,
    pub columns: HashMap<Column, Vec<u16>>,
    pub metadata: HashMap<Column, Metadata>,
    pub changed_cells: Option<usize>,
    pub scope: Option<&'static str>,
}

pub(crate) struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    pub(crate) fn remaining(&self) -> usize {
        self.0.len()
    }
    pub(crate) fn new(raw: &'a [u8]) -> Self {
        Self(raw)
    }
    pub(crate) fn long(&mut self) -> Result<i64> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into()?))
    }
    pub(crate) fn end(&self) -> Result<()> {
        if !self.0.is_empty() {
            return Err("Trailing populated-reference output".into());
        }
        Ok(())
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self
            .0
            .split_at_checked(n)
            .ok_or("Truncated populated-reference output")?;
        self.0 = rest;
        Ok(bytes)
    }
    pub(crate) fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn int(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?))
    }
    pub(crate) fn count(&mut self, max: i32) -> Result<usize> {
        let n = self.int()?;
        if !(0..=max).contains(&n) {
            return Err("Populated-reference count cap".into());
        }
        Ok(n as usize)
    }
    pub(crate) fn text(&mut self) -> Result<&'a str> {
        let n = u16::from_be_bytes(self.take(2)?.try_into()?);
        let bytes = self.take(n.into())?;
        if !bytes.is_ascii() {
            return Err("Non-ASCII populated state".into());
        }
        Ok(std::str::from_utf8(bytes)?)
    }
    fn palette(&mut self, farm: bool) -> Result<Vec<Value>> {
        let mut palette = Vec::new();
        let mut previous = None;
        for _ in 0..self.count(65535)? {
            let name = self.text()?;
            let block = self.int()?;
            let tick = self.byte()? != 0;
            if !(0..=4095).contains(&block) || previous.is_some_and(|p| name <= p) {
                return Err(if farm {
                    "Invalid farm palette"
                } else {
                    "Invalid populated palette"
                }
                .into());
            }
            previous = Some(name);
            palette.push(json!({"state":name,"block_id":block,"tick_randomly":tick}));
        }
        if palette.is_empty() {
            return Err(if farm {
                "Empty farm palette"
            } else {
                "Empty populated palette"
            }
            .into());
        }
        Ok(palette)
    }
    fn body(
        &mut self,
        n: usize,
        farm: bool,
        populated: bool,
        light_populated: bool,
    ) -> Result<(Vec<u16>, Metadata)> {
        let mut states = Vec::with_capacity(65536);
        for bytes in self.take(65536 * 2)?.as_chunks::<2>().0 {
            let state = u16::from_be_bytes(*bytes);
            if usize::from(state) >= n {
                return Err(if farm {
                    "Farm snapshot has an unregistered state"
                } else {
                    "Snapshot palette index out of range"
                }
                .into());
            }
            states.push(state);
        }
        let biomes = self.take(256)?.try_into()?;
        let mut heights = [0; 256];
        for h in &mut heights {
            *h = self.int()?;
            if !(0..=256).contains(h) {
                return Err(if farm {
                    "Farm snapshot invalid native heightmap"
                } else {
                    "Invalid native heightmap"
                }
                .into());
            }
        }
        let mut lights = std::array::from_fn(|_| None);
        for light in &mut lights {
            if self.byte()? != 0 {
                *light = Some(self.take(4096)?.to_vec());
            }
        }
        Ok((
            states,
            Metadata {
                populated,
                light_populated,
                biomes,
                heights,
                lights,
            },
        ))
    }
}
impl Snapshot {
    pub fn reference(raw: &[u8]) -> Result<Self> {
        Self::decode(raw, None)
    }
    pub fn farm(raw: &[u8], targets: &[Column]) -> Result<Self> {
        Self::decode(raw, Some(targets))
    }
    fn decode(raw: &[u8], targets: Option<&[Column]>) -> Result<Self> {
        let farm = targets.is_some();
        if raw.len() > CAP {
            return Err(if farm {
                "Farm snapshot byte cap"
            } else {
                "Populated snapshot byte cap"
            }
            .into());
        }
        let mut r = Reader::new(raw);
        let magic = r.int()?;
        if !farm && magic != V1 {
            return Err("Wrong populated snapshot protocol".into());
        }
        if !matches!(magic, V1 | V2) {
            return Err("Unknown farm snapshot format".into());
        }
        let palette = r.palette(farm)?;
        let required: HashSet<Coord> = targets
            .unwrap_or_default()
            .iter()
            .map(|&(x, _, z)| (x, z))
            .collect();
        let count = if magic == V2 {
            Some(r.count(512)?)
        } else {
            targets.map(<[_]>::len)
        };
        let mut previous = None;
        let mut columns = HashMap::new();
        let mut metadata = HashMap::new();
        loop {
            let phase = i32::from(r.byte()?);
            if Some(columns.len()) == count {
                if phase != 127 {
                    return Err("Farm snapshot has extra target columns".into());
                }
                break;
            }
            if !farm {
                if phase == 127 {
                    break;
                }
                if !matches!(phase, 1 | 2) {
                    return Err("Invalid snapshot phase".into());
                }
            }
            let (x, z) = (r.int()?, r.int()?);
            let populated = r.byte()? != 0;
            let light = r.byte()? != 0;
            let key = (phase, x, z);
            if let Some(targets) = targets {
                if phase != 2
                    || !(-1875000..1875000).contains(&x)
                    || !(-1875000..1875000).contains(&z)
                {
                    return Err("Farm snapshot phase or coordinates invalid".into());
                }
                if magic == V1 {
                    let (expected_x, _, expected_z) = targets[columns.len()];
                    if (x, z) != (expected_x, expected_z) {
                        return Err(
                            "Farm snapshot target order or population coverage changed".into()
                        );
                    }
                }
                if previous.is_some_and(|p| (x, z) <= p) {
                    return Err("Farm snapshot context order or uniqueness changed".into());
                }
                previous = Some((x, z));
                if required.contains(&(x, z)) && !populated {
                    return Err("Farm snapshot target population incomplete".into());
                }
            } else if columns.contains_key(&key) || columns.len() >= 128 {
                return Err("Duplicate/overlarge target snapshot".into());
            }
            let (states, info) = r.body(palette.len(), farm, populated, light)?;
            columns.insert(key, states);
            metadata.insert(key, info);
        }
        r.end()?;
        let mut changed_cells = None;
        let mut scope = None;
        if farm {
            if required
                .iter()
                .any(|&(x, z)| !columns.contains_key(&(2, x, z)))
            {
                return Err("Farm snapshot missing required target".into());
            }
            scope = Some(if magic == V2 {
                "all-loaded-v2"
            } else {
                "targets-v1"
            });
        } else {
            if columns.is_empty()
                || columns
                    .keys()
                    .any(|&(p, x, z)| !columns.contains_key(&(3 - p, x, z)))
            {
                return Err("Missing native pre/final target pairs".into());
            }
            let mut changes = 0;
            for (&(p, x, z), states) in &columns {
                if p != 2 {
                    continue;
                }
                if !metadata[&(p, x, z)].populated {
                    return Err("Target native population incomplete".into());
                }
                changes += states
                    .iter()
                    .zip(&columns[&(1, x, z)])
                    .filter(|(a, b)| a != b)
                    .count();
            }
            changed_cells = Some(changes);
        }
        Ok(Self {
            palette,
            columns,
            metadata,
            changed_cells,
            scope,
        })
    }
}

impl Snapshot {
    /// Inspect final columns only. Authentication and live profile checks belong
    /// to the caller. Never fill a missing column from base generation.
    pub fn inventory(
        &self,
        targets: &[Column],
        max_cells: Option<usize>,
        require_closed: bool,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<Value> {
        let mut seen = HashSet::new();
        let mut records = vec![];
        let mut counts = vec![0_u64; self.palette.len()];
        for &(x, limit, z) in targets {
            check()?;
            if !seen.insert((x, z)) {
                return Err("Duplicate populated target column".into());
            }
            let states = self
                .columns
                .get(&(2, x, z))
                .filter(|_| (0..=256).contains(&limit))
                .ok_or(
                    "Footprint outside validated target columns; general farm coverage unavailable",
                )?;
            if !(-1875000..1875000).contains(&x) || !(-1875000..1875000).contains(&z) {
                return Err(
                    "Finite population domain crosses the supported Overworld coordinate border"
                        .into(),
                );
            }
            for (cell, &index) in states.iter().take(limit as usize * 256).enumerate() {
                let index = usize::from(index);
                let state = self
                    .palette
                    .get(index)
                    .ok_or("Snapshot palette index out of range")?;
                counts[index] += 1;
                if state["tick_randomly"] == true {
                    let cell = cell as i32;
                    records.push(json!({"position":[x*16+(cell&15),cell>>8,z*16+((cell>>4)&15)],"state":state["state"],"block_id":state["block_id"],"tick_randomly":true}));
                }
            }
        }
        check()?;
        let (groups, connected) = crate::seed_cleanup::connected_fluids(
            &self.palette,
            &self.columns,
            &records,
            check,
            max_cells,
        )?;
        if require_closed && groups.iter().any(|g| g["captured_faces_complete"] != true) {
            return Err(
                "Native fluid frontier left missing face preimages; no cleanup blueprint accepted"
                    .into(),
            );
        }
        let mut materials = json!({});
        for (state, count) in self.palette.iter().zip(counts) {
            if count > 0 {
                materials[state["state"].as_str().ok_or("Invalid populated palette")?] =
                    json!(count);
            }
        }
        let mut result = json!({"materials":materials,"footprint":targets,"complete":true,"cleanup_ready":false,"rng_sync_proven":false,
            "unknowns":["Incoming trees/fluids and history not closed","Potential tick consumer does not establish a World.rand draw"]});
        result["records"] = Value::Array(records);
        result["fluid_groups"] = Value::Array(groups);
        result["connected_fluid_replacements"] = Value::Array(connected);
        Ok(result)
    }
}

pub fn project(
    data: &mut Value,
    corner: [i32; 3],
    size: [i32; 3],
) -> Result<std::collections::BTreeSet<[i32; 3]>> {
    if size.iter().any(|&n| n <= 0) {
        return Err("Invalid protected build dimensions".into());
    }
    let mut protected = vec![];
    let mut points = std::collections::BTreeSet::new();
    for (key, output) in [
        ("records", "direct_random_tick_removals"),
        (
            "connected_fluid_replacements",
            "connected_fluid_replacements",
        ),
    ] {
        let mut outside = vec![];
        let Some(Value::Array(records)) = data.as_object_mut().and_then(|m| m.remove(key)) else {
            return Err("Missing populated inventory records".into());
        };
        for record in records {
            let p: [i32; 3] = serde_json::from_value(record["position"].clone())?;
            if (0..3).all(|i| p[i] >= corner[i] && p[i].abs_diff(corner[i]) < size[i] as u32) {
                protected.push(record);
            } else {
                points.insert(p);
                outside.push(record);
            }
        }
        data[output] = Value::Array(outside);
    }
    data["protected_build_exclusions"] = Value::Array(protected);
    data["protected_geometry"] = json!({"corner":corner,"dimensions":size});
    Ok(points)
}

pub fn checklist(data: &Value) -> Result<String> {
    use std::fmt::Write;
    let rows = |key: &str| {
        data[key]
            .as_array()
            .ok_or("Missing populated inventory records")
    };
    let mut records = vec![];
    for row in rows("direct_random_tick_removals")?
        .iter()
        .chain(rows("connected_fluid_replacements")?)
    {
        let p: [i32; 3] = serde_json::from_value(row["position"].clone())?;
        records.push((p, row));
    }
    records.sort_by_key(|row| row.0);
    let mut text=format!("Seed-derived cleanup checklist — INSPECTION ONLY\nPotential consumers outside the build: {}; protected exclusions: {}.\n",records.len(),rows("protected_build_exclusions")?.len());
    text.push_str(concat!("These are predicted block preimages, not approved removals or replacements.\n",
        "Check the actual blocks before editing. Fluid supplies, updates, light and support remain unverified.\n",
        "Full cleanup is unavailable; cleanupReady=false. No world is edited.\nX, Y, Z | expected native state\n"));
    if records.is_empty() {
        text.push_str("No outside potential consumers found in this finite inventory; this does not certify cleanup safety.\n")
    }
    for ([x, y, z], row) in records {
        write!(text, "{x}, {y}, {z} | ")?;
        let state = row.get("state").or_else(|| row.get("legacy_state"));
        text.push_str(&crate::populated::canonical_json(
            state.unwrap_or(&json!("unavailable")),
            true,
        ));
        text.push('\n');
    }
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn farm() -> Vec<u8> {
        let mut bytes = V2.to_be_bytes().to_vec();
        bytes.extend_from_slice(&1_i32.to_be_bytes());
        bytes.extend_from_slice(b"\0\x03air\0\0\0\0\0");
        bytes.extend_from_slice(&1_i32.to_be_bytes());
        bytes.push(2);
        bytes.extend_from_slice(&(-1_i32).to_be_bytes());
        bytes.extend_from_slice(&2_i32.to_be_bytes());
        bytes.extend_from_slice(&[1, 0]);
        bytes.extend([0; 131072]);
        bytes.extend(0..=255);
        for i in 1_i32..=256 {
            bytes.extend(i.to_be_bytes());
        }
        bytes.extend([0; 15]);
        bytes.push(1);
        bytes.extend([42; 4096]);
        bytes.push(127);
        bytes
    }

    #[test]
    fn retains_native_metadata_and_rejects_partial_light() {
        let mut bytes = farm();
        let targets = [(-1, 1, 2)];
        let snapshot = Snapshot::farm(&bytes, &targets).unwrap();
        let info = &snapshot.metadata[&(2, -1, 2)];
        assert!(info.populated && !info.light_populated);
        assert_eq!(info.biomes[250], 250);
        assert_eq!(info.heights[255], 256);
        assert!(info.lights[14].is_none());
        assert_eq!(info.lights[15].as_deref(), Some(&[42; 4096][..]));
        bytes.truncate(bytes.len() - 2);
        assert!(Snapshot::farm(&bytes, &targets).is_err());
    }

    #[test]
    fn checks_target_set_before_inventory_and_propagates_cancellation() {
        let bytes = farm();
        let targets = [(-1, 1, 2)];
        assert!(Snapshot::farm(&bytes, &[(1, 1, 2)]).is_err());
        let snapshot = Snapshot::farm(&bytes, &targets).unwrap();
        let error = snapshot
            .inventory(&targets, None, false, || Err("cancelled".into()))
            .unwrap_err();
        assert_eq!(error.to_string(), "cancelled");
    }
}
