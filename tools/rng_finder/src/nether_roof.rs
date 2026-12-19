//! Conditional next-sampler comparison for the documented seed555-roof-v1 assay.
//! No state recovery, timing, block/cap/fortress checks, or entity RNG prediction.
#[allow(dead_code)]
mod java_random;

use java_random::{JavaRandom, MASK};

#[derive(Debug, PartialEq, Eq)]
struct Sample { position: [i32; 3], state_after: u64 }
#[derive(Debug, PartialEq, Eq)]
struct Selection { position: [i32; 3], state_after: u64, weight: i32, species: &'static str }
struct Branch { sample: Sample, selection: Selection, supported_pigman: bool }
struct Comparison { input_state: u64, advanced_state: u64, unchanged: Branch, advanced: Branch }

fn branch(state: u64) -> Branch {
    let mut rng = JavaRandom(state); // Raw internal state; do not apply the world-seed constructor.
    let x = 240 + rng.next_int(16);
    let z = -112 + rng.next_int(16);
    let y = rng.next_int(208);
    let sample = Sample { position: [x, y, z], state_after: rng.0 };
    let mut position = sample.position;
    for (axis, bound) in [(0, 6), (1, 1), (2, 6)] {
        position[axis] += rng.next_int(bound) - rng.next_int(bound);
    }
    let weight = rng.next_int(153);
    let species = match weight {
        0..=49 => "EntityGhast",
        50..=149 => "EntityPigZombie",
        150..=151 => "EntityMagmaCube",
        _ => "EntityEnderman",
    };
    let supported_pigman = y == 201 && species == "EntityPigZombie"
        && (240..=255).contains(&position[0]) && (-112..=-97).contains(&position[2]);
    Branch { sample, selection: Selection { position, state_after: rng.0, weight, species }, supported_pigman }
}

fn compare(state: u64) -> Result<Comparison, &'static str> {
    if state > MASK { return Err("Expected a raw internal World.rand state in 0..2^48-1, not a world seed"); }
    let mut rng = JavaRandom(state);
    for _ in 0..4 { rng.next(24); } // One mushroom chance float plus three item-offset floats.
    Ok(Comparison { input_state: state, advanced_state: rng.0, unchanged: branch(state), advanced: branch(rng.0) })
}

impl Branch {
    fn json(&self) -> String {
        format!("{{\"position\":{:?},\"state_after\":{},\"bound\":208,\"selection\":{{\"position\":{:?},\"state_after\":{},\"weight\":{},\"species\":\"{}\"}},\"supported_pigman\":{}}}",
            self.sample.position, self.sample.state_after, self.selection.position,
            self.selection.state_after, self.selection.weight, self.selection.species, self.supported_pigman)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [state] = args.as_slice() else {
        return Err("Usage: nether-roof INTERNAL_STATE".into());
    };
    let result = compare(state.parse::<u64>()?)?;
    println!("{{\"profile\":\"seed555-roof-v1\",\"input_state\":{},\"advanced_state\":{},\"unchanged\":{},\"advanced\":{},\"advanced_only\":{}}}",
        result.input_state, result.advanced_state, result.unchanged.json(), result.advanced.json(),
        result.advanced.supported_pigman && !result.unchanged.supported_pigman);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rewind(mut state: u64, draws: usize) -> u64 {
        for _ in 0..draws { state = state.wrapping_sub(11).wrapping_mul(0xdfe05bcb1365) & MASK; }
        state
    }
    #[test]
    fn prospective_vanilla_target_and_both_states() {
        // action-control-ac1-04: recorded before harvest; saved living Pigman UUID in that cell.
        let r = compare(179146227681025).unwrap();
        assert_eq!(r.advanced_state, 81194704577301);
        assert_eq!(r.unchanged.sample, Sample { position: [251,137,-105], state_after: 49174983971058 });
        assert_eq!(r.advanced.sample, Sample { position: [244,201,-99], state_after: 141863958035222 });
        assert_eq!(r.advanced.selection, Selection { position: [247,201,-99], state_after: 67715232208511, weight: 149, species: "EntityPigZombie" });
        assert!(r.advanced.supported_pigman && !r.unchanged.supported_pigman);
    }
    #[test]
    fn java_rejection_and_bound_one_draws_are_retained() {
        let mut next = JavaRandom(MASK); next.next(31);
        assert_eq!(branch(rewind(MASK, 3)).sample.state_after, next.0);
        assert_eq!(branch(rewind(MASK, 10)).selection.state_after, next.0);
    }
    #[test]
    fn rejects_non_48_bit_state() { assert!(compare(MASK + 1).is_err()); }
}
