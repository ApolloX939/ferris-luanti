//! Deterministic pseudo-random input for the tests, so property-style checks
//! need no extra dependency and failures reproduce exactly.

/// A xorshift64 generator. Not for anything but tests.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value in `0..n` (`n` must be non-zero).
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub(crate) fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.below(max_len + 1);
        (0..len).map(|_| self.next() as u8).collect()
    }

    /// A random finite `f32` (never NaN or infinite), so `==` works.
    pub(crate) fn finite_f32(&mut self) -> f32 {
        loop {
            let f = f32::from_bits(self.next() as u32);
            if f.is_finite() {
                return f;
            }
        }
    }

    /// A random string of mixed ASCII, accented and non-BMP characters.
    pub(crate) fn string(&mut self, max_chars: usize) -> String {
        const POOL: [char; 8] = ['a', 'Z', ' ', '9', 'é', 'ж', '日', '😀'];
        let len = self.below(max_chars + 1);
        (0..len).map(|_| POOL[self.below(POOL.len())]).collect()
    }
}
