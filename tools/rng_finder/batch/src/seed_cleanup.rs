//! Connected fluid coverage within an existing Minecraft seed snapshot.

use crate::Result;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt::Write,
};

const FACES: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];
const MAX_FLUID_BLOCKS: usize = 50_000;

type Point = [i32; 3];
type Columns = HashMap<(i32, i32, i32), Vec<u16>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fluid {
    Water,
    Lava,
}

impl Fluid {
    fn of(state: &Value) -> Option<Self> {
        match state["block_id"].as_i64() {
            Some(8 | 9) => Some(Self::Water),
            Some(10 | 11) => Some(Self::Lava),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Water => "water",
            Self::Lava => "lava",
        }
    }
}

enum Cell<'a> {
    Captured(&'a Value),
    Missing,
    OutsideHeight,
}

fn cell<'a>(palette: &'a [Value], columns: &Columns, [x, y, z]: Point) -> Result<Cell<'a>> {
    if !(0..256).contains(&y) {
        return Ok(Cell::OutsideHeight);
    }
    let Some(states) = columns.get(&(2, x.div_euclid(16), z.div_euclid(16))) else {
        return Ok(Cell::Missing);
    };
    let index = ((y * 16 + z.rem_euclid(16)) * 16 + x.rem_euclid(16)) as usize;
    let state = states
        .get(index)
        .and_then(|&index| palette.get(usize::from(index)))
        .ok_or("Invalid captured fluid preimage")?;
    Ok(Cell::Captured(state))
}

fn face([x, y, z]: Point, [dx, dy, dz]: Point) -> Result<Point> {
    let overflow = "Fluid neighbor coordinate exceeds supported range";
    Ok([
        x.checked_add(dx).ok_or(overflow)?,
        y.checked_add(dy).ok_or(overflow)?,
        z.checked_add(dz).ok_or(overflow)?,
    ])
}

/// Returns fluid groups and sorted replacement records beyond the supplied seeds.
/// Columns are indexed by (snapshot stage, chunk X, chunk Z) and contain palette indices.
pub fn connected_fluids(
    palette: &[Value],
    columns: &Columns,
    records: &[Value],
    mut check: impl FnMut() -> Result<()>,
    max_cells: Option<usize>,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let limit = max_cells.unwrap_or(MAX_FLUID_BLOCKS);
    if !(1..=100_000).contains(&limit) {
        return Err("Unsupported fluid inventory cell bound".into());
    }
    let mut seeds = BTreeSet::<Point>::new();
    for row in records.iter().filter(|row| Fluid::of(row).is_some()) {
        seeds.insert(serde_json::from_value(row["position"].clone())?);
    }
    let mut visited = HashSet::new();
    let mut groups = Vec::new();
    let mut extra = BTreeMap::new();
    for &seed in &seeds {
        if !visited.insert(seed) {
            continue;
        }
        let first = match cell(palette, columns, seed)? {
            Cell::Captured(state) => Fluid::of(state).map(|fluid| (state, fluid)),
            _ => None,
        };
        let Some((state, fluid)) = first else {
            let [x, y, z] = seed;
            return Err(format!(
                "Fluid record contradicts its captured preimage at ({x}, {y}, {z})"
            )
            .into());
        };
        let mut pending = VecDeque::from([(seed, state)]);
        let mut body = Vec::new();
        let mut missing = BTreeSet::new();
        while let Some((point, state)) = pending.pop_front() {
            if body.len() % 256 == 0 {
                check()?;
            }
            if visited.len() > limit {
                return Err(format!("Connected seed fluid inventory exceeds {limit} blocks; no replacement export produced").into());
            }
            body.push(point);
            if !seeds.contains(&point) {
                extra.insert(point, json!({
                    "position": point,
                    "state": state.get("state").ok_or("Missing captured fluid state")?,
                    "block_id": state["block_id"],
                    "tick_randomly": state.get("tick_randomly").ok_or("Missing captured fluid tick flag")?,
                }));
            }
            for step in FACES {
                let neighbor = face(point, step)?;
                match cell(palette, columns, neighbor)? {
                    Cell::Missing => {
                        missing.insert(neighbor);
                    }
                    Cell::Captured(state)
                        if Fluid::of(state) == Some(fluid) && visited.insert(neighbor) =>
                    {
                        pending.push_back((neighbor, state));
                    }
                    _ => {}
                }
            }
        }
        body.sort_unstable();
        groups.push(json!({
            "id": groups.len() + 1,
            "fluid": fluid.name(),
            "positions": body,
            "missing_face_preimages": missing,
            "captured_faces_complete": missing.is_empty(),
            "callback_light_closure": false,
            "runtime_validated": false,
        }));
    }
    Ok((groups, extra.into_values().collect()))
}

fn rows<'a>(data: &'a Value, key: &str, required: bool) -> Result<&'a [Value]> {
    match data.get(key) {
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| format!("Invalid {key} array").into()),
        None if required => Err(format!("Missing {key} array").into()),
        None => Ok(&[]),
    }
}

/// Formats the inspection instructions and lists missing faces and protected blocks.
pub fn instructions(data: &Value) -> Result<String> {
    let direct = rows(data, "direct_random_tick_removals", true)?.len();
    let connected = rows(data, "connected_fluid_replacements", false)?.len();
    let groups = rows(data, "fluid_groups", false)?;
    let protected = rows(data, "protected_build_exclusions", true)?;
    let mut missing = 0;
    for group in groups {
        missing += rows(group, "missing_face_preimages", true)?.len();
    }
    let count = direct + connected;
    let format = if count != 0 {
        "ONE FILE: rng-combined.litematic includes the build and separately switchable Seed_Cleanup_Preview regions."
    } else {
        "No outside replacement markers in this finite inventory; the original build format is retained."
    };
    let mut text = format!(
        "Predicted random-tick removal positions: {direct}; connected fluid supply positions: {connected}; uncaptured fluid faces: {missing}.\n\
         Seed cleanup blueprint: {count} predicted red-concrete replacement positions.\n\
         {format}\n\
         1. Place at the original Combined schematic minimum corner; keep all subregion offsets unchanged.\n\
         2. Inspect Seed_Cleanup_Preview against actual blocks and the expected-state checklist before editing.\n\
         3. Resolve every missing fluid face and protected overlap before applying replacements.\n\
         4. Replace marked fluid cells with inert solids; breaking lava into air can reopen supply paths.\n\
         5. Disable Terrain_Clearance previews before final build placement. Never paste overlay air.\n\
         Seed_Cleanup_Preview is a prediction, not permission to overwrite a changed player world.\n\
         Uncaptured fluid faces: {missing}. Even zero missing faces does not prove notification, light or future-tick safety.\n\
         No world is edited. Full cleanupReady=false; RNG savings and synchronization remain unproven.\n\n"
    );
    for group in groups {
        let faces = rows(group, "missing_face_preimages", true)?;
        if faces.is_empty() {
            continue;
        }
        let fluid = group["fluid"].as_str().ok_or("Invalid fluid group type")?;
        let id = group["id"].as_u64().ok_or("Invalid fluid group ID")?;
        writeln!(
            text,
            "UNSUPPORTED supply boundary: {fluid} group {id}; inspect these uncaptured faces:"
        )?;
        for point in faces {
            let [x, y, z]: Point = serde_json::from_value(point.clone())?;
            writeln!(text, "  {x}, {y}, {z}")?;
        }
    }
    if !protected.is_empty() {
        text.push_str("Protected build positions are excluded from replacement markers; do not overwrite them:\n");
        for row in protected {
            let [x, y, z]: Point = serde_json::from_value(row["position"].clone())?;
            let state = row["state"].as_str().unwrap_or("unknown");
            writeln!(text, "  Protected coordinate [{x}, {y}, {z}]: {state}")?;
        }
    }
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Vec<Value> {
        vec![
            json!({"state":"air","block_id":0,"tick_randomly":false}),
            json!({"state":"flowing_water","block_id":8,"tick_randomly":true}),
            json!({"state":"water","block_id":9,"tick_randomly":false}),
            json!({"state":"flowing_lava","block_id":10,"tick_randomly":true}),
            json!({"state":"lava","block_id":11,"tick_randomly":false}),
        ]
    }

    fn place(columns: &mut Columns, [x, y, z]: Point, state: u16) {
        let states = columns
            .entry((2, x.div_euclid(16), z.div_euclid(16)))
            .or_insert_with(|| vec![0; 65_536]);
        states[(y * 256 + z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize] = state;
    }

    #[test]
    fn separates_touching_families_and_reports_only_missing_columns() {
        let mut columns = Columns::new();
        place(&mut columns, [-1, 0, 0], 1);
        place(&mut columns, [0, 0, 0], 2);
        place(&mut columns, [1, 0, 0], 1);
        place(&mut columns, [2, 0, 0], 3);
        place(&mut columns, [2, 0, 1], 4);
        let records = [
            json!({"position":[2,0,0],"block_id":10}),
            json!({"position":[1,0,0],"block_id":8}),
            json!({"position":[-1,0,0],"block_id":8}),
            json!({"position":[-1,0,0],"block_id":8}),
            json!({"position":[3,0,0],"block_id":1}),
        ];
        let mut checkpoints = 0;
        let (groups, extra) = connected_fluids(
            &palette(),
            &columns,
            &records,
            || {
                checkpoints += 1;
                Ok(())
            },
            Some(5),
        )
        .unwrap();
        assert_eq!(checkpoints, 2);
        assert_eq!(
            json!(groups),
            json!([
                {"id":1,"fluid":"water","positions":[[-1,0,0],[0,0,0],[1,0,0]],
                 "missing_face_preimages":[[-1,0,-1],[0,0,-1],[1,0,-1]],
                 "captured_faces_complete":false,"callback_light_closure":false,"runtime_validated":false},
                {"id":2,"fluid":"lava","positions":[[2,0,0],[2,0,1]],
                 "missing_face_preimages":[[2,0,-1]],
                 "captured_faces_complete":false,"callback_light_closure":false,"runtime_validated":false},
            ])
        );
        assert_eq!(
            json!(extra),
            json!([
                {"position":[0,0,0],"state":"water","block_id":9,"tick_randomly":false},
                {"position":[2,0,1],"state":"lava","block_id":11,"tick_randomly":false},
            ])
        );
    }

    #[test]
    fn rejects_stale_preimages_and_global_cell_overflow() {
        let mut columns = Columns::new();
        place(&mut columns, [7, 255, 7], 1);
        place(&mut columns, [8, 255, 7], 3);
        let records = [
            json!({"position":[7,255,7],"block_id":8}),
            json!({"position":[8,255,7],"block_id":10}),
        ];
        let palette = palette();
        let error = connected_fluids(&palette, &columns, &records, || Ok(()), Some(1)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Connected seed fluid inventory exceeds 1 blocks; no replacement export produced"
        );
        let error = connected_fluids(&palette, &columns, &records, || Ok(()), Some(0)).unwrap_err();
        assert_eq!(error.to_string(), "Unsupported fluid inventory cell bound");
        let error =
            connected_fluids(&palette, &Columns::new(), &records, || Ok(()), None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Fluid record contradicts its captured preimage at (7, 255, 7)"
        );
        let (groups, extra) =
            connected_fluids(&palette, &columns, &records, || Ok(()), None).unwrap();
        assert!(groups
            .iter()
            .all(|group| group["captured_faces_complete"] == true));
        assert!(extra.is_empty());
    }

    #[test]
    fn checks_for_cancellation_during_a_connected_body() {
        let mut columns = Columns::new();
        for y in 0..=1 {
            for z in 0..16 {
                for x in 0..16 {
                    place(&mut columns, [x, y, z], 1);
                }
            }
        }
        let mut checks = 0;
        let error = connected_fluids(
            &palette(),
            &columns,
            &[json!({"position":[0,0,0],"block_id":8})],
            || {
                checks += 1;
                if checks == 2 {
                    return Err("cancelled".into());
                }
                Ok(())
            },
            None,
        )
        .unwrap_err();
        assert_eq!(checks, 2);
        assert_eq!(error.to_string(), "cancelled");
    }

    #[test]
    fn reports_the_preview_counts_and_coordinates() {
        let report = instructions(&json!({
            "direct_random_tick_removals":[{}],
            "connected_fluid_replacements":[{},{}],
            "fluid_groups":[{"fluid":"water","id":1,"missing_face_preimages":[[-1,2,3]]}],
            "protected_build_exclusions":[{"position":[1,2,3],"state":"lava"},{"position":[4,5,6]}],
        }))
        .unwrap();
        assert!(report.starts_with(concat!(
            "Predicted random-tick removal positions: 1; connected fluid supply positions: 2; uncaptured fluid faces: 1.\n",
            "Seed cleanup blueprint: 3 predicted red-concrete replacement positions.\n",
            "ONE FILE: rng-combined.litematic includes the build and separately switchable Seed_Cleanup_Preview regions.\n",
        )));
        assert!(report.ends_with(concat!(
            "UNSUPPORTED supply boundary: water group 1; inspect these uncaptured faces:\n",
            "  -1, 2, 3\n",
            "Protected build positions are excluded from replacement markers; do not overwrite them:\n",
            "  Protected coordinate [1, 2, 3]: lava\n",
            "  Protected coordinate [4, 5, 6]: unknown\n\n",
        )));
        let empty = instructions(
            &json!({"direct_random_tick_removals":[],"protected_build_exclusions":[]}),
        )
        .unwrap();
        assert!(empty.contains("No outside replacement markers in this finite inventory; the original build format is retained.\n"));
    }
}
