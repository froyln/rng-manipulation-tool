//! Legacy Gold replacement reasons for saved blocks in the portal tick prefix.

use crate::{checkpoint, Result};
use regex::Regex;
use rng_world::{connected_lava, gold_tick_prefix, SavedWorld};
use std::collections::BTreeMap;
use std::sync::LazyLock;

const SEED_MISMATCH: &str = "The selected save has a different world seed from this plan.";
const COORDINATE_ERROR: &str = "Saved census footprint contains unsupported block coordinates.";
static SEED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"World seed: (-?[0-9]+)").unwrap());

fn direct_reason(block: u16, data: u8) -> Option<&'static str> {
    Some(match block {
        2 => "grass",
        6 => "sapling",
        10 => "flowing lava",
        11 => "lava",
        18 | 161 if data & 4 == 0 => "natural leaves (decay risk)",
        35 if data == 14 => "flammable old red-wool replacement",
        39 => "brown mushroom",
        40 => "red mushroom",
        51 => "fire",
        59 => "wheat",
        104 => "pumpkin stem",
        105 => "melon stem",
        106 => "vine",
        110 => "mycelium",
        115 => "nether wart",
        127 => "cocoa",
        141 => "carrots",
        142 => "potatoes",
        200 => "chorus flower",
        207 => "beetroot",
        212 => "frosted ice",
        _ => return None,
    })
}

fn plant_has_support(block: u16, data: u8, below: u16) -> bool {
    match block {
        32 => matches!(below, 3 | 12 | 159 | 172),
        175 if data & 8 != 0 => below == 175,
        _ => matches!(below, 2 | 3 | 60),
    }
}

fn saved_prefix(plan: &str, seed: i64) -> Result<Vec<(i32, i32, u32)>> {
    if SEED.captures(plan).and_then(|parts| parts[1].parse().ok()) != Some(seed) {
        return Err(SEED_MISMATCH.into());
    }
    gold_tick_prefix(plan).map_err(|error| match error.to_string().as_str() {
        "Generated cleanup requires the derived Overworld portal tick order; manual trace cleanup is unavailable." => {
            "Cleanup markers need the generated portal tick order and section height.".into()
        }
        "Incomplete portal tick prefix." => "Portal tick order is incomplete".into(),
        _ => error,
    })
}

pub fn cleanup_positions(
    world: &mut SavedWorld,
    plan: &str,
) -> Result<(BTreeMap<[i32; 3], &'static str>, usize)> {
    let prefix = saved_prefix(plan, world.seed())?;
    let mut positions = BTreeMap::new();
    let mut lava = Vec::new();
    for &(cx, cz, limit) in &prefix {
        checkpoint()?;
        let x = cx.checked_mul(16).ok_or(COORDINATE_ERROR)?;
        let z = cz.checked_mul(16).ok_or(COORDINATE_ERROR)?;
        let mut plants = Vec::new();
        for (&sy, section) in world.chunk(cx, cz)?.sections() {
            let y = u32::from(sy) * 16;
            if y >= limit {
                continue;
            }
            for (index, (block, data)) in section.blocks().enumerate() {
                let index = index as i32;
                let point = [x + index % 16, y as i32 + index / 256, z + index / 16 % 16];
                if let Some(reason) = direct_reason(block, data) {
                    positions.insert(point, reason);
                    if matches!(block, 10 | 11) {
                        lava.push(point);
                    }
                } else if matches!(block, 31 | 32 | 37 | 38 | 175) {
                    plants.push((point, block, data));
                }
            }
        }
        for ([x, y, z], block, data) in plants {
            if !plant_has_support(block, data, world.block(x, y - 1, z)?.0) {
                positions.insert([x, y, z], "unsupported plant (drop risk)");
            }
        }
    }
    for point in connected_lava(world, lava)? {
        positions
            .entry(point)
            .or_insert("connected lava supply outside the tick prefix");
    }
    checkpoint()?;
    Ok((positions, prefix.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_legacy_consumers_and_support() {
        assert_eq!(direct_reason(10, 4), Some("flowing lava"));
        assert_eq!(direct_reason(11, 0), Some("lava"));
        assert_eq!(direct_reason(18, 8), Some("natural leaves (decay risk)"));
        assert_eq!(direct_reason(161, 1), Some("natural leaves (decay risk)"));
        assert_eq!(direct_reason(18, 4), None);
        assert_eq!(direct_reason(161, 5), None);
        assert_eq!(
            direct_reason(35, 14),
            Some("flammable old red-wool replacement")
        );
        assert_eq!(direct_reason(251, 14), None);
        assert_eq!(direct_reason(83, 0), None);
        assert_eq!(direct_reason(256 + 11, 0), None);
        assert!(plant_has_support(32, 0, 159));
        assert!(!plant_has_support(32, 0, 2));
        assert!(plant_has_support(175, 8, 175));
        assert!(!plant_has_support(175, 8, 3));
        assert!(plant_has_support(175, 0, 3));
        assert!(!plant_has_support(37, 0, 0));
    }

    #[test]
    fn checks_seed_and_exact_portal_tick_prefix() {
        let plan = "World seed: -42\nPlatform: y=15; portal blocks: y=31..46\n\
                    Tick #1; list index 5; chunk (-2, -1)\n\
                    Tick #2; list index 6; chunk (-1, -1) PORTAL\n\
                    Tick #3; list index 7; chunk (0, -1)\n";
        assert_eq!(
            saved_prefix(plan, -42).unwrap(),
            [(-2, -1, 256), (-1, -1, 16)]
        );
        assert_eq!(
            saved_prefix(plan, 42).unwrap_err().to_string(),
            SEED_MISMATCH
        );
        assert_eq!(
            saved_prefix(&plan.replace("Tick #1", "Tick #5"), -42)
                .unwrap_err()
                .to_string(),
            "Portal tick order is incomplete"
        );
        assert_eq!(
            saved_prefix(&plan.replace(" PORTAL", ""), -42)
                .unwrap_err()
                .to_string(),
            "Cleanup markers need the generated portal tick order and section height."
        );
    }
}
