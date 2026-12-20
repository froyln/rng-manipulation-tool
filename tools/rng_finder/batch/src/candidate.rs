use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(super) enum ScanEvent {
    Candidate(Candidate),
    Enumeration { visited: i64 },
    Enumerated { visited: i64 },
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    #[default]
    Unchecked,
    Checking,
    Accepted,
    Rejected,
    Error,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Candidate {
    pub id: String,
    region: [i32; 2],
    bound: i32,
    player: (f64, i32, f64),
    target: [i32; 3],
    distance_squared_quarters: u64,
    output_spawn_units: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    initial: Option<[i32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<Vec<[i32; 3]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance_blocks: Option<u32>,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub reason: String,
}

impl Candidate {
    pub(super) fn shifted(&self, shift: i32) -> Self {
        let mut row = self.clone();
        let [x, z] = row.region;
        row.id = format!("{x}:{z}:{shift}");
        row.bound = shift;
        row.player.1 += shift;
        row.target[1] += shift;
        row
    }

    pub(super) fn rank(&self) -> Rank {
        Rank {
            excavation: self.clearance_blocks.unwrap_or(0) > 0,
            unknown: self.output_spawn_units.is_none(),
            output: Reverse(self.output_spawn_units.unwrap_or(0)),
            distance: self.distance_squared_quarters,
            region: self.region,
            bound: self.bound,
            id: self.id.clone(),
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank {
    excavation: bool,
    unknown: bool,
    output: Reverse<u32>,
    distance: u64,
    region: [i32; 2],
    bound: i32,
    pub id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row() -> Candidate {
        let ScanEvent::Candidate(row) = serde_json::from_value(json!({
            "kind": "candidate", "id": "0:-1:0", "region": [0, -1], "bound": 0,
            "player": [761.5, 71, -1112.5], "target": [-112, 64, -1392],
            "distance_squared_quarters": 2, "output_spawn_units": null
        }))
        .unwrap() else {
            panic!("expected calculator candidate event");
        };
        row
    }

    #[test]
    fn known_zero_precedes_missing_output_within_clearance_group() {
        let unknown = row();
        let mut known = unknown.clone();
        known.output_spawn_units = Some(0);
        known.distance_squared_quarters += 10;
        assert!(known.rank() < unknown.rank());
        known.clearance_blocks = Some(1);
        assert!(unknown.rank() < known.rank());
    }

    #[test]
    fn equal_distances_compare_region_before_bound_and_id() {
        let mut first = row();
        first.region = [-1, 10];
        first.bound = 160;
        first.id = "z".into();
        let mut second = row();
        second.region = [0, -2];
        second.id = "a".into();
        let third = row();
        assert!(first.rank() < second.rank());
        assert!(second.rank() < third.rank());
    }

    #[test]
    fn shifted_row_preserves_wire_coordinates_and_horizontal_distance() {
        let row = row();
        let shifted = row.shifted(32);
        assert_eq!(
            serde_json::to_value(&shifted).unwrap(),
            json!({
                "id": "0:-1:32", "region": [0, -1], "bound": 32,
                "player": [761.5, 103, -1112.5], "target": [-112, 96, -1392],
                "distance_squared_quarters": 2, "output_spawn_units": null,
                "status": "unchecked", "reason": ""
            })
        );
        assert_eq!(row.shifted(64).player, (761.5, 135, -1112.5));
    }
}
