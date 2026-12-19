const MULT: u64 = 0x5deece66d;
pub(crate) const MASK: u64 = (1 << 48) - 1;

#[derive(Clone, Copy)]
pub(crate) struct JavaRandom(pub(crate) u64);
impl JavaRandom {
    pub(crate) fn new(seed: i64) -> Self {
        Self((seed as u64 ^ MULT) & MASK)
    }
    pub(crate) fn next(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(MULT).wrapping_add(11) & MASK;
        (self.0 >> (48 - bits)) as u32
    }
    pub(crate) fn next_int_unbounded(&mut self) -> i32 {
        self.next(32) as i32
    }
    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        // A complete 48-bit cycle contains an accepted draw for every valid bound.
        self.next_int_counted(bound, u64::MAX).unwrap().0
    }
    pub(crate) fn next_int_counted(&mut self, bound: i32, limit: u64) -> Option<(i32, u64)> {
        assert!(bound > 0);
        let mut draws = 0;
        while draws < limit {
            let bits = self.next(31) as i32;
            draws += 1;
            if bound & (bound - 1) == 0 {
                return Some((((bound as i64 * bits as i64) >> 31) as i32, draws));
            }
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return Some((value, draws));
            }
        }
        None
    }
}
