//! Loop shapes for the generator candidates (`generators.rs`): draws feeding the float work a
//! game does with them (a word, a tint, a jittered position, a particle, a debris velocity), and
//! the stateless hashes keyed by an index (a per-particle or per-cell dice). The family `loop` of
//! both scalar arenas. Every candidate's outputs are checked bit for bit against production's
//! before timing ([`verify`]), except those on other words ([`other_words`]: Xoshiro256++, its
//! keyed form and the other mixers).

#![allow(dead_code)]

use std::hint::black_box;

use crate::generators::{
    AsmStep, AsmWord, Avalanche, BoxedStep, Induction, Moremur, Nasam, Rrmxmx, Selective, VolatileStep, Words, Wyrand,
    Xoshiro,
};
use crate::random::{GOLDEN, Rng, scramble, unit};

pub const MAX: usize = crate::common::MAX;

/// Outputs per element: up to four floats.
pub const WIDTH: usize = 4;

/// The loop shapes: generator draws, then hashes of `(seed, index)`.
pub const LOOP_CASES: [&str; 10] =
    ["words", "colour", "jitter", "particle", "debris", "mix", "unit_hash", "pair", "keyed", "pair_particle"];

/// `count` elements of `WIDTH` floats in `out`, `runs` passes; the state (or a hash's seed) in
/// `rng`.
pub type LoopRunner = fn(&mut Rng, &mut [f32], usize, usize);

/// What a loop body draws from.
pub trait Draws: Clone {
    fn word(&mut self) -> u64;
    fn unit(&mut self) -> f32;
    fn signed(&mut self) -> f32;
    fn range(&mut self, low: f32, high: f32) -> f32;
    fn direction(&mut self) -> [f32; 3];
}

impl<G: Words> Draws for G {
    #[inline(always)]
    fn word(&mut self) -> u64 {
        self.next_u64()
    }
    #[inline(always)]
    fn unit(&mut self) -> f32 {
        Words::unit(self)
    }
    #[inline(always)]
    fn signed(&mut self) -> f32 {
        Words::signed(self)
    }
    #[inline(always)]
    fn range(&mut self, low: f32, high: f32) -> f32 {
        Words::range(self, low, high)
    }
    #[inline(always)]
    fn direction(&mut self) -> [f32; 3] {
        Words::direction(self)
    }
}

/// rand's `SmallRng` and float constructions (`signed` is `random_range(-1.0..1.0)`).
impl Draws for Xoshiro {
    #[inline(always)]
    fn word(&mut self) -> u64 {
        self.next_u64()
    }
    #[inline(always)]
    fn unit(&mut self) -> f32 {
        Xoshiro::unit(self)
    }
    #[inline(always)]
    fn signed(&mut self) -> f32 {
        Xoshiro::range(self, -1.0, 1.0)
    }
    #[inline(always)]
    fn range(&mut self, low: f32, high: f32) -> f32 {
        Xoshiro::range(self, low, high)
    }
    fn direction(&mut self) -> [f32; 3] {
        unreachable!("no direction on rand's words here: random_direction.rs times Bevy's")
    }
}

/// One element with the state loaded and stored around it, or a batch with the state in a local.
#[inline(always)]
pub fn batch<D: Draws, const N: usize>(
    g: &mut D,
    out: &mut [[f32; N]],
    runs: usize,
    mut f: impl FnMut(&mut D, &mut [f32; N], usize),
) {
    if out.len() == 1 {
        for _ in 0..runs {
            let g = black_box(&mut *g);
            f(g, black_box(&mut out[0]), 0);
        }
        return;
    }
    for _ in 0..runs {
        let mut local = black_box(&*g).clone();
        for (i, o) in out.iter_mut().enumerate() {
            f(&mut local, o, i);
        }
        *g = local;
        black_box(&mut *out);
    }
}

/// The shapes' bodies, shared by every source of draws.
pub mod shapes {
    use super::*;

    /// Words alone, a word's top half stored (as its bits).
    #[inline(always)]
    pub fn words<D: Draws>(g: &mut D, out: &mut [f32], count: usize, runs: usize) {
        let out = &mut out.as_chunks_mut::<1>().0[..count];
        batch(g, out, runs, |g, o, _| o[0] = f32::from_bits((g.word() >> 32) as u32));
    }

    /// A tint: one draw scales a colour.
    #[inline(always)]
    pub fn colour<D: Draws>(g: &mut D, out: &mut [f32], count: usize, runs: usize) {
        let out = &mut out.as_chunks_mut::<3>().0[..count];
        batch(g, out, runs, |g, o, _| {
            let t = g.range(0.8, 1.2);
            *o = [0.9 * t, 0.6 * t, 0.3 * t];
        });
    }

    /// A position jittered on three axes.
    #[inline(always)]
    pub fn jitter<D: Draws>(g: &mut D, out: &mut [f32], count: usize, runs: usize) {
        let out = &mut out.as_chunks_mut::<3>().0[..count];
        batch(g, out, runs, |g, o, i| {
            let x = i as f32;
            *o = [x + g.signed() * 0.1, 1.0 + g.signed() * 0.1, -x + g.signed() * 0.1];
        });
    }

    /// A particle: its position moved by three draws, its alpha set by a fourth.
    #[inline(always)]
    pub fn particle<D: Draws>(g: &mut D, out: &mut [f32], count: usize, runs: usize) {
        let out = &mut out.as_chunks_mut::<4>().0[..count];
        batch(g, out, runs, |g, o, _| {
            o[0] += g.signed() * 0.25;
            o[1] += g.unit() * 1.5;
            o[2] += g.signed() * 0.25;
            o[3] = 0.8 * g.range(0.8, 1.2);
        });
    }

    /// Debris: a direction scaled by a speed drawn after it.
    #[inline(always)]
    pub fn debris<D: Draws>(g: &mut D, out: &mut [f32], count: usize, runs: usize) {
        let out = &mut out.as_chunks_mut::<4>().0[..count];
        batch(g, out, runs, |g, o, _| {
            let d = g.direction();
            let s = g.range(2.0, 6.0);
            *o = [d[0] * s, d[1] * s, d[2] * s, s];
        });
    }
}

/// Stateless hashes keyed by an index, `out[i] = f(seed, i)`: one with its keys in memory, or a
/// batch over the indices.
#[inline(always)]
pub fn keyed_batch<const N: usize>(seed: u64, out: &mut [[f32; N]], runs: usize, f: impl Fn(u64, u64, &mut [f32; N])) {
    if out.len() == 1 {
        for _ in 0..runs {
            f(black_box(seed), black_box(7), black_box(&mut out[0]));
        }
        return;
    }
    for _ in 0..runs {
        let s = black_box(seed);
        for (i, o) in out.iter_mut().enumerate() {
            f(s, i as u64, o);
        }
        black_box(&mut *out);
    }
}

/// `mix` with a barrier on its input, for the hash candidates.
pub mod mixes {
    use super::*;

    /// Production.
    #[inline(always)]
    pub fn integra(x: u64) -> u64 {
        crate::random::mix(x)
    }

    /// The constant through a volatile load (a load per hash, and nothing hoisted).
    #[inline(always)]
    pub fn volatile(x: u64) -> u64 {
        static STEP: u64 = GOLDEN;
        // SAFETY: a static's address.
        scramble(x.wrapping_add(unsafe { core::ptr::read_volatile(&STEP) }))
    }

    /// The input through an empty asm block (x86-64; pure, so a loop-invariant hash still hoists),
    /// the volatile form elsewhere.
    #[inline(always)]
    pub fn asm(x: u64) -> u64 {
        #[cfg(target_arch = "x86_64")]
        {
            let mut y = x.wrapping_add(GOLDEN);
            // SAFETY: an empty block that keeps a register as it is.
            unsafe { core::arch::asm!("/* {0} */", inout(reg) y, options(pure, nomem, nostack, preserves_flags)) };
            scramble(y)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            volatile(x)
        }
    }

    /// The input through `black_box`.
    #[inline(always)]
    pub fn boxed(x: u64) -> u64 {
        scramble(black_box(x.wrapping_add(GOLDEN)))
    }
}

macro_rules! hash_shapes {
    ($mix:path) => {
        #[inline(always)]
        fn fold(keys: &[u64]) -> u64 {
            let mut hash = 0;
            for &k in keys {
                hash = $mix(hash ^ k);
            }
            hash
        }
        #[inline(never)]
        pub fn mix(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            keyed_batch(rng.state, &mut out.as_chunks_mut::<1>().0[..count], runs, |s, i, o| {
                o[0] = f32::from_bits(($mix(s ^ i) >> 32) as u32)
            });
        }
        #[inline(never)]
        pub fn unit_hash(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            keyed_batch(rng.state, &mut out.as_chunks_mut::<1>().0[..count], runs, |s, i, o| o[0] = unit($mix(s ^ i)));
        }
        /// `pair(seed, index)`: the seed's hash is loop-invariant.
        #[inline(never)]
        pub fn pair(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            keyed_batch(rng.state, &mut out.as_chunks_mut::<1>().0[..count], runs, |s, i, o| {
                o[0] = unit($mix($mix(s) ^ i))
            });
        }
        #[inline(never)]
        pub fn keyed(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            keyed_batch(rng.state, &mut out.as_chunks_mut::<1>().0[..count], runs, |s, i, o| {
                o[0] = unit(fold(&[s, i, 0x51]))
            });
        }
        /// A particle keyed by its index, four `pair(index, salt)` as the game's effects draw them.
        #[inline(never)]
        pub fn pair_particle(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            let pair = |a: u64, b: u64| unit($mix($mix(a) ^ b));
            keyed_batch(rng.state, &mut out.as_chunks_mut::<4>().0[..count], runs, |s, i, o| {
                o[0] += (pair(i, s) - 0.5) * 0.5;
                o[1] += pair(i, s ^ 1) * 1.5;
                o[2] += (pair(i, s ^ 2) - 0.5) * 0.5;
                o[3] = 0.8 * (0.8 + 0.4 * pair(i, s ^ 3));
            });
        }
    };
}

pub mod hash_integra {
    use super::*;
    hash_shapes!(mixes::integra);
}
pub mod hash_volatile {
    use super::*;
    hash_shapes!(mixes::volatile);
}
pub mod hash_asm {
    use super::*;
    hash_shapes!(mixes::asm);
}
pub mod hash_boxed {
    use super::*;
    hash_shapes!(mixes::boxed);
}

/// Xoshiro256++ brought to the stateless dice's contract (a draw keyed by two numbers, no stream
/// walked): the key folded as `pair` folds it, the 32 bytes of state seeded from that by
/// SplitMix64 (Vigna's recommended seeding), one word as rand's `random::<f32>()`. Other values
/// than `pair`'s.
pub mod hash_xoshiro {
    use super::*;

    #[inline(always)]
    pub fn draw(a: u64, b: u64) -> f32 {
        let mut seeder = Rng { state: crate::random::mix(a) ^ b };
        let mut x = Xoshiro::from_words([seeder.next_u64(), seeder.next_u64(), seeder.next_u64(), seeder.next_u64()]);
        Xoshiro::unit(&mut x)
    }

    #[inline(never)]
    pub fn pair(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
        keyed_batch(rng.state, &mut out.as_chunks_mut::<1>().0[..count], runs, |s, i, o| o[0] = draw(s, i));
    }

    #[inline(never)]
    pub fn pair_particle(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
        keyed_batch(rng.state, &mut out.as_chunks_mut::<4>().0[..count], runs, |s, i, o| {
            o[0] += (draw(i, s) - 0.5) * 0.5;
            o[1] += draw(i, s ^ 1) * 1.5;
            o[2] += (draw(i, s ^ 2) - 0.5) * 0.5;
            o[3] = 0.8 * (0.8 + 0.4 * draw(i, s ^ 3));
        });
    }
}

/// A shape on a generator candidate, as a runner.
macro_rules! on {
    ($shape:ident, $gen:ty) => {{
        #[inline(never)]
        fn runner(rng: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            let mut g = <$gen as Words>::new(rng.state);
            shapes::$shape(&mut g, out, count, runs);
            rng.state = g.state();
        }
        runner as LoopRunner
    }};
}

/// The WASM arena's stand-in for rand's `SmallRng`: one generator for the whole run.
macro_rules! on_xoshiro {
    ($shape:ident) => {{
        #[inline(never)]
        fn runner(_: &mut Rng, out: &mut [f32], count: usize, runs: usize) {
            static mut SMALL: Xoshiro =
                Xoshiro { s: [0x9e37_79b9_7f4a_7c15, 0xbf58_476d_1ce4_e5b9, 0x94d0_49bb_1331_11eb, 37] };
            // SAFETY: single-threaded arenas; no reference outlives the call.
            let small = unsafe { &mut *(&raw mut SMALL) };
            shapes::$shape(small, out, count, runs);
        }
        runner as LoopRunner
    }};
}

macro_rules! generator_engines {
    ($shape:ident) => {
        vec![
            ("integra", on!($shape, Rng)),
            ("induction", on!($shape, Induction)),
            ("volatile_step", on!($shape, VolatileStep)),
            ("asm_step", on!($shape, AsmStep)),
            ("asm_word", on!($shape, AsmWord)),
            ("boxed_step", on!($shape, BoxedStep)),
            ("selective", on!($shape, Selective)),
        ]
    };
}

/// The other counter-based mixers of `generators.rs` (other words than production's).
macro_rules! mixer_engines {
    ($shape:ident) => {
        [
            ("mixer_moremur", on!($shape, Moremur)),
            ("mixer_rrmxmx", on!($shape, Rrmxmx)),
            ("mixer_nasam", on!($shape, Nasam)),
            ("mixer_wyrand", on!($shape, Wyrand)),
            ("mixer_avalanche", on!($shape, Avalanche)),
        ]
    };
}

macro_rules! hash_engines {
    ($shape:ident) => {
        vec![
            ("integra", hash_integra::$shape as LoopRunner),
            ("volatile", hash_volatile::$shape as LoopRunner),
            ("asm", hash_asm::$shape as LoopRunner),
            ("boxed", hash_boxed::$shape as LoopRunner),
        ]
    };
}

/// The engines both arenas time for a loop case (rand's own `SmallRng` joins them natively).
pub fn loop_engines(case: usize) -> Vec<(&'static str, LoopRunner)> {
    let mut engines = match LOOP_CASES[case] {
        "words" => generator_engines!(words),
        "colour" => generator_engines!(colour),
        "jitter" => generator_engines!(jitter),
        "particle" => generator_engines!(particle),
        "debris" => generator_engines!(debris),
        "mix" => hash_engines!(mix),
        "unit_hash" => hash_engines!(unit_hash),
        "pair" => hash_engines!(pair),
        "keyed" => hash_engines!(keyed),
        "pair_particle" => hash_engines!(pair_particle),
        other => unreachable!("{other}"),
    };
    match LOOP_CASES[case] {
        "words" => engines.push(("xoshiro", on_xoshiro!(words))),
        "colour" => engines.push(("xoshiro", on_xoshiro!(colour))),
        "jitter" => engines.push(("xoshiro", on_xoshiro!(jitter))),
        "particle" => engines.push(("xoshiro", on_xoshiro!(particle))),
        _ => {}
    }
    match LOOP_CASES[case] {
        "pair" => engines.push(("xoshiro_keyed", hash_xoshiro::pair as LoopRunner)),
        "pair_particle" => engines.push(("xoshiro_keyed", hash_xoshiro::pair_particle as LoopRunner)),
        _ => {}
    }
    match LOOP_CASES[case] {
        "words" => engines.extend(mixer_engines!(words)),
        "colour" => engines.extend(mixer_engines!(colour)),
        "jitter" => engines.extend(mixer_engines!(jitter)),
        "particle" => engines.extend(mixer_engines!(particle)),
        "debris" => engines.extend(mixer_engines!(debris)),
        _ => {}
    }
    engines
}

/// Whether an engine draws other words than production (another generator), and so is left out
/// of the bit-for-bit check.
pub fn other_words(engine: &str) -> bool {
    engine.starts_with("xoshiro") || engine.starts_with("mixer_")
}

/// The starting contents of a loop's outputs (particles accumulate into theirs).
pub fn reset(out: &mut [f32]) {
    for (i, v) in out.iter_mut().enumerate() {
        *v = (i % 97) as f32 * 0.25 - 3.0;
    }
}

/// Every candidate computes production's outputs and leaves production's state, bit for bit, at
/// every count; returns a digest of production's outputs (native and WASM must agree).
pub fn verify() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut reference = vec![0f32; MAX * WIDTH];
    let mut out = vec![0f32; MAX * WIDTH];
    for case in 0..LOOP_CASES.len() {
        let engines = loop_engines(case);
        for count in [1, 32, MAX] {
            let (first, rest) = engines.split_first().expect("engines");
            assert_eq!(first.0, "integra");
            reset(&mut reference);
            let mut start = Rng::seeded(0x100 + case as u64);
            (first.1)(&mut start, &mut reference, count, 3);
            for v in &reference[..count * WIDTH] {
                hash = (hash ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3);
            }
            hash = (hash ^ start.state).wrapping_mul(0x100_0000_01b3);
            for &(name, run) in rest.iter().filter(|(name, _)| !other_words(name)) {
                reset(&mut out);
                let mut rng = Rng::seeded(0x100 + case as u64);
                run(&mut rng, &mut out, count, 3);
                let same = out[..count * WIDTH]
                    .iter()
                    .zip(&reference[..count * WIDTH])
                    .all(|(a, b)| a.to_bits() == b.to_bits());
                assert!(same, "{}/{count}: {name} differs from production", LOOP_CASES[case]);
                assert_eq!(rng, start, "{}/{count}: {name}'s state", LOOP_CASES[case]);
            }
        }
    }
    hash
}
