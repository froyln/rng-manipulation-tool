use crate::java_random::JavaRandom;

pub(crate) fn mansion_reset_seed(seed: i64, region_x: i32, region_z: i32) -> i64 {
    (region_x as i64)
        .wrapping_mul(341873128712)
        .wrapping_add((region_z as i64).wrapping_mul(132897987541))
        .wrapping_add(seed)
        .wrapping_add(10387319)
}

pub(crate) fn mansion_reset_counted(seed: i64, region_x: i32, region_z: i32) -> (JavaRandom, u64) {
    let mut rng = JavaRandom::new(mansion_reset_seed(seed, region_x, region_z));
    let mut draws = 0;
    for _ in 0..4 {
        draws += rng.next_int_counted(60, u64::MAX).unwrap().1;
    }
    (rng, draws)
}

pub(crate) fn mansion_reset_rng(seed: i64, region_x: i32, region_z: i32) -> JavaRandom {
    mansion_reset_counted(seed, region_x, region_z).0
}

pub(crate) fn chunk_hash(x: i32, z: i32) -> u32 {
    let sx = 1664525_i32.wrapping_mul(x).wrapping_add(1013904223);
    let sz = 1664525_i32
        .wrapping_mul(z ^ 0xdeadbeefu32 as i32)
        .wrapping_add(1013904223);
    let h = (sx ^ sz) as u32;
    h ^ (h >> 16)
}
