//! Finite input-state schedules, never spawn forecasts.
#[allow(dead_code)]
#[path = "../src/java_random.rs"]
mod java_random;
#[allow(dead_code)]
#[path = "../src/quad_mechanics.rs"]
mod quad_mechanics;
use java_random::JavaRandom;
use std::io::{self, BufRead};

fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.expect("input read");
        let a: Vec<_> = line.split_whitespace().collect();
        if a.first() == Some(&"hash") {
            let x: i32 = a[1].parse().expect("chunk X");
            let z: i32 = a[2].parse().expect("chunk Z");
            println!("{}",quad_mechanics::chunk_hash(x,z));
            continue;
        }
        assert_eq!(a.len(),6,"schedule arity");
        let seed: i64=a[0].parse().expect("seed");
        let x:i32=a[1].parse().expect("region X");
        let z:i32=a[2].parse().expect("region Z");
        let low:u32=a[3].parse().expect("advance start");
        let high:u32=a[4].parse().expect("advance end");
        assert!(low<=high && high<=1000);
        let mixed=quad_mechanics::mansion_reset_seed(seed,x,z);
        let mut rng=JavaRandom::new(mixed);
        let entry=rng.0;
        let mut draws=0;
        match a[5] {
            "bounded" => {let value=quad_mechanics::mansion_reset_counted(seed,x,z);rng=value.0;draws=value.1;},
            "raw" => for _ in 0..4 {rng.next(32);draws+=1;},
            _=>panic!("reset profile"),
        }
        let reset=rng.0;
        for advance in 0..=high {
            if advance>=low {
                println!("{{\"region\":[{x},{z}],\"advance\":{advance},\"mixed_external_seed\":\"{mixed}\",\"reset_entry_state\":\"{entry}\",\"reset_state\":\"{reset}\",\"reset_raw_draws\":{draws},\"reset_rejections\":{},\"advance_state\":\"{}\",\"total_raw_draws\":{}}}",draws-4,rng.0,draws+advance as u64);
            }
            rng.next(32);
        }
    }
}
