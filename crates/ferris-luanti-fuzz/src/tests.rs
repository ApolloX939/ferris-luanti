//! Every target, fed what is mangled and what is plain noise.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::{Duration, Instant};

use super::{Target, targets};

/// A xorshift64 generator: the same inputs every run, so a failure comes
/// again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// How many mangled inputs each seed and each target gets, or as many as
/// `FERRIS_LUANTI_FUZZ_ROUNDS` says.
fn rounds() -> usize {
    std::env::var("FERRIS_LUANTI_FUZZ_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(300)
}

/// The longest one input may take.
const SLOWEST: Duration = Duration::from_secs(5);

/// A copy of `seed` with something wrong with it.
fn mangled(seed: &[u8], other: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut data = seed.to_vec();
    for _ in 0..=rng.below(4) {
        match rng.below(8) {
            // cut short
            0 => data.truncate(rng.below(data.len() + 1)),
            // a byte changed
            1 | 2 if !data.is_empty() => {
                let at = rng.below(data.len());
                data[at] = rng.next() as u8;
            }
            // a bit turned
            3 if !data.is_empty() => {
                let at = rng.below(data.len());
                data[at] ^= 1 << rng.below(8);
            }
            // a number that is large, or none, or negative
            4 if !data.is_empty() => {
                let at = rng.below(data.len());
                data[at] = [0x00, 0x7f, 0x80, 0xff][rng.below(4)];
            }
            // bytes taken out
            5 if !data.is_empty() => {
                let at = rng.below(data.len());
                let end = (at + 1 + rng.below(8)).min(data.len());
                data.drain(at..end);
            }
            // bytes put in
            6 => {
                let at = rng.below(data.len() + 1);
                let put: Vec<u8> = (0..1 + rng.below(8)).map(|_| rng.next() as u8).collect();
                data.splice(at..at, put);
            }
            // a piece of another valid input
            _ if !other.is_empty() => {
                let from = rng.below(other.len());
                let end = (from + 1 + rng.below(32)).min(other.len());
                let at = rng.below(data.len() + 1);
                data.splice(at..at, other[from..end].iter().copied());
            }
            _ => {}
        }
    }
    data
}

/// Runs the target on one input, and says which if it panics or is slow.
#[track_caller]
fn feed(target: &Target, input: &[u8]) {
    let started = Instant::now();
    if let Err(panic) = catch_unwind(AssertUnwindSafe(|| (target.run)(input))) {
        let hex: String = input.iter().map(|byte| format!("{byte:02x}")).collect();
        eprintln!("{} panicked on {} bytes: {hex}", target.name, input.len());
        resume_unwind(panic);
    }
    let took = started.elapsed();
    assert!(
        took < SLOWEST,
        "{} took {took:?} for {} bytes",
        target.name,
        input.len()
    );
}

#[test]
fn every_target_has_valid_input_to_start_from() {
    for target in targets() {
        let seeds = (target.seeds)();
        assert!(!seeds.is_empty(), "{}", target.name);
        assert!(seeds.iter().all(|seed| !seed.is_empty()), "{}", target.name);
    }
}

#[test]
fn valid_input_and_what_is_cut_short_is_read_without_trouble() {
    for target in targets() {
        for seed in (target.seeds)() {
            feed(&target, &seed);
            // every length, to the middle of each number
            for length in 0..seed.len().min(400) {
                feed(&target, &seed[..length]);
            }
        }
    }
}

#[test]
fn mangled_input_is_read_without_trouble() {
    for target in targets() {
        let seeds = (target.seeds)();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for seed in &seeds {
            for _ in 0..rounds() {
                let other = &seeds[rng.below(seeds.len())];
                feed(&target, &mangled(seed, other, &mut rng));
            }
        }
    }
}

#[test]
fn noise_is_read_without_trouble() {
    for target in targets() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..rounds() {
            let length = rng.below(1500);
            let noise: Vec<u8> = (0..length).map(|_| rng.next() as u8).collect();
            feed(&target, &noise);
        }
    }
}

#[test]
#[should_panic(expected = "on purpose")]
fn a_panic_is_not_hidden() {
    let target = Target {
        name: "broken",
        run: |data| assert!(data != [1, 2, 3], "on purpose"),
        seeds: Vec::new,
    };
    feed(&target, &[1, 2, 3]);
}
