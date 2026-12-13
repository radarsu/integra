//! Workloads, kernels and checks shared by the native and SIMD128 scalar-draw arenas
//! (`random_scalar.rs`, `random_scalar/wasm.rs`, `js/random_scalar.mjs`). Every kernel here takes
//! its words from production SplitMix64 (`random::Rng`), so the rows differ only in the step that
//! turns a word into a bounded integer or a float. Method and verdicts:
//! `optimizations/random.md`.

use std::hint::black_box;

use crate::generators::{AsmStep, VolatileStep, Words};
use crate::random::Rng;

pub const MAX: usize = 4096;
pub const COUNTS: [usize; 3] = [1, 32, MAX];

/// Bounded-integer workloads. `tiny`: 3. `above_2^16`: 2¹⁶ + 1. `above_2^31`: 2³¹ + 1, the bound
/// whose 32-bit rejection zone is the largest (nearly half of all 32-bit words). `near_2^32`:
/// 2³² − 1. `small_mixed`: a bound per draw in 1..=1000 (list lengths). `wide_mixed`: a bound per
/// draw, log-uniform over 1..2³².
pub const INT_CASES: [&str; 6] = ["tiny", "above_2^16", "above_2^31", "near_2^32", "small_mixed", "wide_mixed"];

/// The bound of a fixed-bound workload; `None` where each draw has its own.
pub fn int_fixed(case: usize) -> Option<u32> {
    [Some(3), Some(65_537), Some(0x8000_0001), Some(u32::MAX), None, None][case]
}

/// The per-draw bounds of `case` (the fixed bound repeated for fixed workloads). Built from raw
/// words, so they do not move when the production draws change.
pub fn int_bounds(case: usize, out: &mut [u32]) {
    let mut rng = Rng::seeded(0xb0_0000 + case as u64);
    for b in out {
        let w = rng.next_u64();
        *b = match int_fixed(case) {
            Some(n) => n,
            None if case == 4 => 1 + (((w >> 32) * 1000) >> 32) as u32,
            None => {
                let e = (w >> 59) as u32;
                (1 << e) | (w as u32 & ((1 << e) - 1))
            }
        };
    }
}

/// Float workloads: `[0, 1)`, `[-1, 1)`, and `range(low, high)` over an ordinary span, negative
/// endpoints, a zero span, a reversed span and a span near `f32::MAX`.
pub const FLOAT_CASES: [(&str, Kind, [f32; 2]); 7] = [
    ("unit", Kind::Unit, [0.0, 1.0]),
    ("signed", Kind::Signed, [-1.0, 1.0]),
    ("range", Kind::Range, [2.0, 5.0]),
    ("range_negative", Kind::Range, [-7.5, -0.25]),
    ("range_zero", Kind::Range, [4.0, 4.0]),
    ("range_reversed", Kind::Range, [5.0, -3.0]),
    ("range_huge", Kind::Range, [-1.0e38, 1.0e38]),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Unit,
    Signed,
    Range,
}

pub enum Bounds<'a> {
    Fixed(u32),
    Each(&'a [u32]),
}

pub type IntRunner = fn(&mut Rng, &Bounds, &mut [u32], usize);
pub type FloatRunner = fn(&mut Rng, [f32; 2], &mut [f32], usize);

/// `runs` passes of `out.len()` draws. One draw is a single call with the generator's state
/// loaded and stored around it, as `kernel::Random` keeps it in the world, and its bound read
/// through a reference, as a caller reads it from its data (rand's prepared `Uniform` is read the
/// same way); a batch keeps the state in a local, as a loop over `Rng` does.
#[inline(always)]
pub fn ints<G: Clone>(g: &mut G, bounds: &Bounds, out: &mut [u32], runs: usize, mut f: impl FnMut(&mut G, u32) -> u32) {
    if out.len() == 1 {
        let n = match *bounds {
            Bounds::Fixed(n) => n,
            Bounds::Each(b) => b[0],
        };
        for _ in 0..runs {
            let g = black_box(&mut *g);
            *black_box(&mut out[0]) = f(g, *black_box(&n));
        }
        return;
    }
    for _ in 0..runs {
        let mut local = black_box(&*g).clone();
        match *bounds {
            Bounds::Fixed(n) => {
                let n = black_box(n);
                for o in out.iter_mut() {
                    *o = f(&mut local, n);
                }
            }
            Bounds::Each(b) => {
                for (o, &n) in out.iter_mut().zip(black_box(b)) {
                    *o = f(&mut local, n);
                }
            }
        }
        *g = local;
        black_box(&mut *out);
    }
}

/// The float twin of [`ints`]: `bounds` is `[low, high]`.
#[inline(always)]
pub fn floats<G: Clone>(g: &mut G, bounds: [f32; 2], out: &mut [f32], runs: usize, mut f: impl FnMut(&mut G, f32, f32) -> f32) {
    if out.len() == 1 {
        for _ in 0..runs {
            let g = black_box(&mut *g);
            let bounds = black_box(&bounds);
            *black_box(&mut out[0]) = f(g, bounds[0], bounds[1]);
        }
        return;
    }
    for _ in 0..runs {
        let mut local = black_box(&*g).clone();
        let [low, high] = black_box(bounds);
        for o in out.iter_mut() {
            *o = f(&mut local, low, high);
        }
        *g = local;
        black_box(&mut *out);
    }
}

// Bounded integers. Each takes one word per draw unless it rejects.

/// Production before this session: the word's top 32 bits scaled by `n` (Lemire's
/// multiply-shift without the rejection step). Biased: where 2³² is not a multiple of `n`, some
/// results come from one more 32-bit word than others.
#[inline(always)]
pub fn previous_below(rng: &mut Rng, n: u32) -> u32 {
    (((rng.next_u64() >> 32) * n as u64) >> 32) as u32
}

/// Lemire (2019), nearly divisionless, on the word's top 32 bits: exact, and the same results
/// as [`previous_below`] wherever it accepts the first word. It rejects `2³² mod n` of the 2³²
/// top halves: up to nearly half of them for bounds just above 2³¹.
#[inline(always)]
pub fn lemire32(rng: &mut Rng, n: u32) -> u32 {
    let mut m = (rng.next_u64() >> 32) * n as u64;
    if (m as u32) < n {
        let floor = n.wrapping_neg() % n;
        while (m as u32) < floor {
            m = (rng.next_u64() >> 32) * n as u64;
        }
    }
    (m >> 32) as u32
}

/// The 96-bit product of a word and a span of at most 2³², as its high and low 64 bits, as
/// production computes it (`random::wide`): wasm32 has no 64×64→128 multiply (LLVM calls
/// `__multi3`), so there it is two 32×32 products.
#[inline(always)]
pub fn wide(w: u64, span: u64) -> (u64, u64) {
    if cfg!(target_arch = "wasm32") {
        let low = (w & 0xffff_ffff) * span;
        let high = (w >> 32) * span + (low >> 32);
        (high >> 32, high << 32 | (low & 0xffff_ffff))
    } else {
        let m = u128::from(w) * u128::from(span);
        ((m >> 64) as u64, m as u64)
    }
}

/// Lemire (2019) on the whole 64-bit word, the rejection loop inline: production's native form
/// before sub-galaxy-h3ns (on wasm32 through [`wide`]'s halves and the full low-part test). Exact. It rejects
/// `2⁶⁴ mod n` of the 2⁶⁴ words (under one in 2³² for any 32-bit bound), so the division behind
/// the threshold practically never runs.
#[inline(always)]
pub fn lemire64(rng: &mut Rng, n: u32) -> u32 {
    let (mut hi, mut lo) = wide(rng.next_u64(), n as u64);
    if lo < n as u64 {
        let floor = (n as u64).wrapping_neg() % n as u64;
        while lo < floor {
            (hi, lo) = wide(rng.next_u64(), n as u64);
        }
    }
    hi as u32
}

/// [`lemire64`] with only the division out of line: the redraw loop stays inline, so no call
/// sees the generator.
#[inline(always)]
pub fn lemire64_floor(rng: &mut Rng, n: u32) -> u32 {
    let (mut hi, mut lo) = wide(rng.next_u64(), n as u64);
    if lo < n as u64 {
        let floor = threshold(n as u64);
        while lo < floor {
            (hi, lo) = wide(rng.next_u64(), n as u64);
        }
    }
    hi as u32
}

/// [`lemire64_floor`] from wasm32's two 32×32 products and coarser first test.
#[inline(always)]
pub fn lemire64_halves_floor(rng: &mut Rng, n: u32) -> u32 {
    let w = rng.next_u64();
    let low = (w & 0xffff_ffff) * n as u64;
    let high = (w >> 32) * n as u64 + (low >> 32);
    let (mut draw, mut low) = ((high >> 32) as u32, high << 32 | (low & 0xffff_ffff));
    if high as u32 == 0 && low < n as u64 {
        let floor = threshold(n as u64);
        while low < floor {
            let (hi, lo) = wide(rng.next_u64(), n as u64);
            (draw, low) = (hi as u32, lo);
        }
    }
    draw
}

/// [`lemire64_halves`] with the whole rare path inline: production's wasm32 form since
/// sub-galaxy-h3ns (V8 keeps no register across a call).
#[inline(always)]
pub fn lemire64_halves_inline(rng: &mut Rng, n: u32) -> u32 {
    let w = rng.next_u64();
    let low = (w & 0xffff_ffff) * n as u64;
    let high = (w >> 32) * n as u64 + (low >> 32);
    let mut draw = (high >> 32) as u32;
    if high as u32 == 0 {
        let mut low = high << 32 | (low & 0xffff_ffff);
        if low < n as u64 {
            let floor = (n as u64).wrapping_neg() % n as u64;
            while low < floor {
                let (hi, lo) = wide(rng.next_u64(), n as u64);
                (draw, low) = (hi as u32, lo);
            }
        }
    }
    draw
}

/// `2⁶⁴ mod span`, out of line: the division is the rare path's only cost worth moving.
#[cold]
#[inline(never)]
fn threshold(span: u64) -> u64 {
    span.wrapping_neg() % span
}

/// The first exact form this session tried: [`lemire64`] with the rare path out of line through
/// `&mut Rng`. The call keeps the generator's state in memory across a caller's whole loop, a
/// store and reload on the chain from one word to the next.
#[inline(always)]
pub fn lemire64_escaping(rng: &mut Rng, n: u32) -> u32 {
    let (hi, lo) = wide(rng.next_u64(), n as u64);
    if lo < n as u64 { escaping_redraw(rng, n, hi as u32, lo) } else { hi as u32 }
}

#[cold]
#[inline(never)]
fn escaping_redraw(rng: &mut Rng, n: u32, mut draw: u32, mut low: u64) -> u32 {
    let floor = (n as u64).wrapping_neg() % n as u64;
    while low < floor {
        let (hi, lo) = wide(rng.next_u64(), n as u64);
        (draw, low) = (hi as u32, lo);
    }
    draw
}

/// The rare path by value, as production took it on wasm32 before sub-galaxy-h3ns: the state
/// after the first word in, the draw and the state after it out.
#[cold]
#[inline(never)]
fn redraw(state: u64, n: u32, mut draw: u32, mut low: u64) -> (u32, u64) {
    let mut rng = Rng { state };
    if low >= n as u64 {
        return (draw, state);
    }
    let floor = (n as u64).wrapping_neg() % n as u64;
    while low < floor {
        let (hi, lo) = wide(rng.next_u64(), n as u64);
        (draw, low) = (hi as u32, lo);
    }
    (draw, rng.state)
}

#[inline(always)]
fn rare(rng: &mut Rng, n: u32, draw: u32, low: u64) -> u32 {
    let (draw, state) = redraw(rng.state, n, draw, low);
    rng.state = state;
    draw
}

/// [`lemire64`] from two 32×32 products with a coarser first test: the 96-bit product's low 64
/// bits are below `n` only if their top half is zero (production's wasm32 form until
/// sub-galaxy-h3ns, here on every target). The same draws.
#[inline(always)]
pub fn lemire64_halves(rng: &mut Rng, n: u32) -> u32 {
    let w = rng.next_u64();
    let low = (w & 0xffff_ffff) * n as u64;
    let high = (w >> 32) * n as u64 + (low >> 32);
    if high as u32 == 0 {
        return rare(rng, n, (high >> 32) as u32, high << 32 | (low & 0xffff_ffff));
    }
    (high >> 32) as u32
}

/// [`lemire64`] through the top half's 32×32 product first: its top 32 bits are the draw unless
/// the low half's product can carry into them or the 96-bit low part can fall below `n`, which
/// needs the low 32 bits `m` of that product in `0` or above `2³² − n` (about `n` words in 2³²).
/// Only then is the full product formed. The same draws; one multiply on the usual path, and a
/// branch no predictor can follow for bounds near 2³¹ and above.
#[inline(always)]
pub fn lemire64_top(rng: &mut Rng, n: u32) -> u32 {
    let w = rng.next_u64();
    let m = (w >> 32) * n as u64;
    if (m as u32).wrapping_sub(1) < n.wrapping_neg() {
        return (m >> 32) as u32;
    }
    let (draw, low) = wide(w, n as u64);
    rare(rng, n, draw as u32, low)
}

/// The 64-bit multiply-high alone: Canon's method's distribution in one word (bias below one
/// word in 2⁶⁴/n), no rejection.
#[inline(always)]
pub fn canon64(rng: &mut Rng, n: u32) -> u32 {
    wide(rng.next_u64(), n as u64).0 as u32
}

/// [`lemire64_top`] with its rare path inline: no call in a caller's loop (V8 spills every value
/// live across a call, `optimizations/random.md`).
#[inline(always)]
pub fn lemire64_top_inline(rng: &mut Rng, n: u32) -> u32 {
    let w = rng.next_u64();
    let m = (w >> 32) * n as u64;
    if (m as u32).wrapping_sub(1) < n.wrapping_neg() {
        return (m >> 32) as u32;
    }
    let (mut draw, mut low) = wide(w, n as u64);
    if low < n as u64 {
        let floor = (n as u64).wrapping_neg() % n as u64;
        while low < floor {
            (draw, low) = wide(rng.next_u64(), n as u64);
        }
    }
    draw as u32
}

/// Production's form on this target (the wide product natively, the halves with the coarse test
/// on wasm32) with its rare path marked `cold_path`, so the redraw is laid out after the loop
/// and the usual path falls through. The same draws.
#[inline(always)]
pub fn lemire64_cold(rng: &mut Rng, n: u32) -> u32 {
    let span = n as u64;
    let w = rng.next_u64();
    if cfg!(target_arch = "wasm32") {
        let low = (w & 0xffff_ffff) * span;
        let high = (w >> 32) * span + (low >> 32);
        let mut draw = high >> 32;
        if high as u32 == 0 {
            core::hint::cold_path();
            let mut low = high << 32 | (low & 0xffff_ffff);
            if low < span {
                let floor = span.wrapping_neg() % span;
                while low < floor {
                    (draw, low) = wide(rng.next_u64(), span);
                }
            }
        }
        draw as u32
    } else {
        let (mut draw, mut low) = wide(w, span);
        if low < span {
            core::hint::cold_path();
            let floor = span.wrapping_neg() % span;
            while low < floor {
                (draw, low) = wide(rng.next_u64(), span);
            }
        }
        draw as u32
    }
}

/// [`lemire64_cold`] with the redraw continuing from the state laundered through `black_box` (on
/// the rare path only): the state after the first word is then all the rare path needs, so the
/// usual path can advance the state in place. Production's native form since sub-galaxy-h3ns
/// (on wasm32 it costs batches three instructions a draw in V8, so production keeps
/// [`lemire64_halves_inline`] there). The same draws.
#[inline(always)]
pub fn lemire64_laundered(rng: &mut Rng, n: u32) -> u32 {
    let span = n as u64;
    if cfg!(target_arch = "wasm32") {
        let w = rng.next_u64();
        let low = (w & 0xffff_ffff) * span;
        let high = (w >> 32) * span + (low >> 32);
        let mut draw = high >> 32;
        if high as u32 == 0 {
            core::hint::cold_path();
            rng.state = black_box(rng.state);
            let mut low = high << 32 | (low & 0xffff_ffff);
            if low < span {
                let floor = span.wrapping_neg() % span;
                while low < floor {
                    (draw, low) = wide(rng.next_u64(), span);
                }
            }
        }
        return draw as u32;
    }
    let (mut draw, mut low) = wide(rng.next_u64(), span);
    if low < span {
        core::hint::cold_path();
        rng.state = black_box(rng.state);
        let floor = span.wrapping_neg() % span;
        while low < floor {
            (draw, low) = wide(rng.next_u64(), span);
        }
    }
    draw as u32
}

/// [`lemire64_top_inline`] for bounds below 2^BITS, where its one product decides all but
/// `n/2³²` of the words, [`lemire64_halves_inline`] above: a branch on the bound, which a fixed
/// or a small bound predicts and a bound drawn from all 32 octaves does not. The same draws.
#[inline(always)]
pub fn lemire64_split<const BITS: u32>(rng: &mut Rng, n: u32) -> u32 {
    if n >> BITS == 0 { lemire64_top_inline(rng, n) } else { lemire64_halves_inline(rng, n) }
}

/// Production's method in the loop shape of rand's prepared `Uniform::sample`: one loop whose
/// rejection runs the same body again (the threshold divided out again for each rejected word,
/// under one in 2³²), so the state stays in one register. On wasm32 the coarse test first, as
/// production's `bounded_halves`. The same draws and words.
#[inline(always)]
pub fn lemire64_loop(rng: &mut Rng, n: u32) -> u32 {
    let span = n as u64;
    loop {
        let w = rng.next_u64();
        if cfg!(target_arch = "wasm32") {
            let low = (w & 0xffff_ffff) * span;
            let high = (w >> 32) * span + (low >> 32);
            let full = high << 32 | (low & 0xffff_ffff);
            if high as u32 != 0 || full >= span || full >= span.wrapping_neg() % span {
                return (high >> 32) as u32;
            }
        } else {
            let (draw, low) = wide(w, span);
            if low >= span || low >= span.wrapping_neg() % span {
                return draw as u32;
            }
        }
    }
}

/// rand 0.10.3's `random_range(0..n)` with its `unbiased` feature (`sample_single_inclusive`,
/// "Canon's method, unbiased"), `next_u32` a word's top half as the adapter gives it: the biased
/// method's fast path (one 32×32 product), and while the low part can still carry, the next word,
/// until the carry is settled. Exact: the draw is ⌊n·U⌋ for U the words' bits as a binary fraction.
/// Not the same draws as production.
#[inline(always)]
pub fn rand_unbiased(rng: &mut Rng, n: u32) -> u32 {
    assert!(n > 0, "cannot sample empty range");
    let m = (rng.next_u64() >> 32) * n as u64;
    let (mut result, mut lo) = ((m >> 32) as u32, m as u32);
    while lo > n.wrapping_neg() {
        let m = (rng.next_u64() >> 32) * n as u64;
        let (new_hi, new_lo) = ((m >> 32) as u32, m as u32);
        match lo.checked_add(new_hi) {
            Some(x) if x < u32::MAX => break,
            None => {
                result += 1;
                break;
            }
            _ => lo = new_lo,
        }
    }
    result
}

/// Canon's method on whole words, exact (rand's strategy at integra's contract, in integra's
/// words): the draw is ⌊n·U⌋ for U the words' bits, which is production's draw (the top 32 bits
/// of the 96-bit `word·n`) unless the product's low 64 bits fall below `2⁶⁴ mod n` (production
/// redraws) or above `2⁶⁴ − n` (this reads the next word). The fast path is rand's, test and all:
/// the top half's 32×32 product decides alone when its low half is at most `2³² − n`; then the
/// low half's product settles the carry, and a next word only while the low part leaves it open.
#[inline(always)]
pub fn canon_exact(rng: &mut Rng, n: u32) -> u32 {
    let span = n as u64;
    let w = rng.next_u64();
    let m = (w >> 32) * span;
    if (m as u32) <= n.wrapping_neg() {
        return (m >> 32) as u32;
    }
    let (sum, carry) = (m << 32).overflowing_add((w & 0xffff_ffff) * span);
    let (mut draw, mut low) = ((m >> 32) as u32 + carry as u32, sum);
    while low > span.wrapping_neg() {
        let (high, next) = wide(rng.next_u64(), span);
        match low.checked_add(high) {
            Some(x) if x < u64::MAX => break,
            None => {
                draw += 1;
                break;
            }
            _ => low = next,
        }
    }
    draw
}

/// Bitmask with rejection (Apple's `arc4random_uniform`, O'Neill 2018): the fewest top bits that
/// cover `n`, redrawn until below it. Exact; rejects up to half of all words.
#[inline(always)]
pub fn bitmask(rng: &mut Rng, n: u32) -> u32 {
    if n <= 1 {
        rng.next_u64();
        return 0;
    }
    let shift = (n - 1).leading_zeros() + 32;
    loop {
        let x = (rng.next_u64() >> shift) as u32;
        if x < n {
            return x;
        }
    }
}

/// Modulo with a rejection threshold (OpenBSD `arc4random_uniform`, Java's `nextInt(bound)`):
/// exact, a division every draw.
#[inline(always)]
pub fn modulo(rng: &mut Rng, n: u32) -> u32 {
    if n <= 1 {
        rng.next_u64();
        return 0;
    }
    let floor = n.wrapping_neg() % n;
    loop {
        let x = (rng.next_u64() >> 32) as u32;
        if x >= floor {
            return x % n;
        }
    }
}

/// V8's `Math.random` double from a word: 52 random bits in `[1, 2)`, minus 1 (V8's
/// `base::RandomNumberGenerator::ToDouble`).
#[inline(always)]
pub fn v8_double(w: u64) -> f64 {
    f64::from_bits(0x3ff0_0000_0000_0000 | (w >> 12)) - 1.0
}

/// three.js `MathUtils.randInt(0, n - 1)` (`low + Math.floor(Math.random() * (high - low + 1))`)
/// and PlayCanvas's `Math.floor(math.random(0, n))`, on the same word: bias below one in 2⁵²/n.
#[inline(always)]
pub fn float_floor(rng: &mut Rng, n: u32) -> u32 {
    (v8_double(rng.next_u64()) * n as f64) as u32
}

/// rand 0.10.3 `random_range(0..n)` for `u32` (`UniformInt::sample_single_inclusive`, Canon's
/// method) with `next_u32` the word's top half, as the native arena's adapter gives it: a second
/// word where the first one's low product may carry. Bias below one in 2⁶⁴/n.
#[inline(always)]
pub fn rand_canon(rng: &mut Rng, n: u32) -> u32 {
    assert!(n > 0, "cannot sample empty range");
    let m = (rng.next_u64() >> 32) * n as u64;
    let (mut result, lo) = ((m >> 32) as u32, m as u32);
    if lo > n.wrapping_neg() {
        let new_hi = (((rng.next_u64() >> 32) * n as u64) >> 32) as u32;
        result += lo.checked_add(new_hi).is_none() as u32;
    }
    result
}

// Floats.

const TWO_TO_MINUS_24: f32 = 1.0 / 16_777_216.0;

/// rand's `UniformFloat` construction: 23 bits under a fixed exponent, `[1, 2)` minus 1.
#[inline(always)]
pub fn exponent23(w: u64) -> f32 {
    f32::from_bits(0x3f80_0000 | (w >> 41) as u32) - 1.0
}

/// rand's construction brought to `unit`'s 24-bit lattice: the top 23 bits under a fixed exponent,
/// minus 1, plus the 24th bit as 2⁻²⁴ (`k·2⁻²⁴` for the top 24 bits `k`, exact). `unit`'s bits.
#[inline(always)]
pub fn exponent24(w: u64) -> f32 {
    exponent23(w) + f32::from_bits(((w >> 40) as u32 & 1) * 0x3380_0000)
}

/// The same lattice through binary64's exponent: the top 24 bits under 2⁰'s exponent, minus 1,
/// narrowed (exact). `unit`'s bits.
#[inline(always)]
pub fn exponent24_f64(w: u64) -> f32 {
    (f64::from_bits(0x3ff0_0000_0000_0000 | (w >> 40) << 28) - 1.0) as f32
}

/// rand's `random_range` for floats at integra's contract: `exponent24·span + low` (`range`'s
/// bits), any order, a zero span giving `low`, nothing refused.
#[inline(always)]
pub fn rand_range24(rng: &mut Rng, low: f32, high: f32) -> f32 {
    exponent24(rng.next_u64()) * (high - low) + low
}

/// `unit` before this session: the word's top 24 bits times 2⁻²⁴ (production's native form;
/// wasm32 now converts through a signed integer, with the same bits).
#[inline(always)]
pub fn previous_unit(w: u64) -> f32 {
    (w >> 40) as f32 * TWO_TO_MINUS_24
}

/// `unit` through a binary64 magic number: `k` under 2⁵²'s exponent, minus 2⁵², exact.
#[inline(always)]
pub fn magic_unit(w: u64) -> f32 {
    (f64::from_bits(0x4330_0000_0000_0000 | (w >> 40)) - 4_503_599_627_370_496.0) as f32 * TWO_TO_MINUS_24
}

#[inline(always)]
pub fn previous_signed(rng: &mut Rng) -> f32 {
    previous_unit(rng.next_u64()) * 2.0 - 1.0
}

#[inline(always)]
pub fn previous_range(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * previous_unit(rng.next_u64())
}

/// The word's top 24 bits `k` as an exact float, by each target's fast conversion: unsigned
/// natively, through a signed 32-bit conversion on wasm32 (`random::unit`'s reason).
#[inline(always)]
pub fn field(w: u64) -> f32 {
    if cfg!(target_arch = "wasm32") {
        ((w >> 40) as i32 - 0x80_0000) as f32 + 8_388_608.0
    } else {
        (w >> 40) as f32
    }
}

/// `range` with the 2⁻²⁴ folded into the span: the same real product, so the same rounding,
/// wherever `span·2⁻²⁴` is exact (`|span| ≥ 2⁻¹⁰²`); tinier spans and NaN take the original form.
/// One multiply fewer on the path from the word to the result.
#[inline(always)]
pub fn scaled_range(rng: &mut Rng, low: f32, high: f32) -> f32 {
    let span = high - low;
    let k = field(rng.next_u64());
    if span.abs() >= f32::MIN_POSITIVE * 16_777_216.0 {
        low + span * TWO_TO_MINUS_24 * k
    } else {
        low + span * (k * TWO_TO_MINUS_24)
    }
}

/// [`scaled_range`] without the guard: differs from the original for spans below 2⁻¹⁰².
#[inline(always)]
pub fn scaled_range_unguarded(rng: &mut Rng, low: f32, high: f32) -> f32 {
    let k = field(rng.next_u64());
    low + (high - low) * TWO_TO_MINUS_24 * k
}

/// three.js `MathUtils.randFloat(low, high)`: `low + Math.random() * (high - low)` in doubles,
/// stored as f32.
#[inline(always)]
pub fn three_range(rng: &mut Rng, low: f32, high: f32) -> f32 {
    let (low, high) = (f64::from(low), f64::from(high));
    (low + v8_double(rng.next_u64()) * (high - low)) as f32
}

/// PlayCanvas `math.random(min, max)`: `Math.random() * (max - min) + min` in doubles, stored as f32.
#[inline(always)]
pub fn playcanvas_range(rng: &mut Rng, low: f32, high: f32) -> f32 {
    let (low, high) = (f64::from(low), f64::from(high));
    (v8_double(rng.next_u64()) * (high - low) + low) as f32
}

/// rand 0.10.3 `random_range(low..high)` for `f32` (`UniformFloat::sample_single`): panics on an
/// empty range or a non-finite span, 23 bits, `value0_1 * scale + low`.
#[inline(always)]
pub fn rand_range(rng: &mut Rng, low: f32, high: f32) -> f32 {
    assert!(low < high, "cannot sample empty range");
    let scale = high - low;
    assert!(scale.is_finite(), "non-finite range");
    exponent23(rng.next_u64()) * scale + low
}

macro_rules! int_engine {
    ($name:literal, $f:expr) => {{
        #[inline(never)]
        fn runner(rng: &mut Rng, bounds: &Bounds, out: &mut [u32], runs: usize) {
            ints(rng, bounds, out, runs, $f);
        }
        ($name, runner as IntRunner)
    }};
}
#[allow(unused_imports)]
pub(crate) use int_engine;

/// Production's draw on a generator candidate of `generators.rs` (the same words, the state
/// step changed), as an integer runner.
macro_rules! int_words_engine {
    ($name:literal, $gen:ty, $f:expr) => {{
        #[inline(never)]
        fn runner(rng: &mut Rng, bounds: &Bounds, out: &mut [u32], runs: usize) {
            let mut g = <$gen as Words>::new(rng.state);
            ints(&mut g, bounds, out, runs, $f);
            rng.state = g.state();
        }
        ($name, runner as IntRunner)
    }};
}

/// The float twin of `int_words_engine`.
macro_rules! float_words_engine {
    ($name:literal, $gen:ty, $f:expr) => {{
        #[inline(never)]
        fn runner(rng: &mut Rng, bounds: [f32; 2], out: &mut [f32], runs: usize) {
            let mut g = <$gen as Words>::new(rng.state);
            floats(&mut g, bounds, out, runs, $f);
            rng.state = g.state();
        }
        ($name, runner as FloatRunner)
    }};
}

/// The engines both arenas time on the same words (rand's real API joins them natively).
pub fn int_engines() -> Vec<(&'static str, IntRunner)> {
    use int_engine as engine;
    vec![
        engine!("integra", |rng: &mut Rng, n| rng.below(n)),
        engine!("previous", previous_below),
        engine!("lemire32", lemire32),
        engine!("lemire64", lemire64),
        engine!("lemire64_escaping", lemire64_escaping),
        engine!("lemire64_halves", lemire64_halves),
        engine!("lemire64_floor", lemire64_floor),
        engine!("lemire64_halves_floor", lemire64_halves_floor),
        engine!("lemire64_halves_inline", lemire64_halves_inline),
        engine!("lemire64_top", lemire64_top),
        engine!("lemire64_top_inline", lemire64_top_inline),
        engine!("lemire64_split26", lemire64_split::<26>),
        engine!("lemire64_split30", lemire64_split::<30>),
        engine!("lemire64_loop", lemire64_loop),
        engine!("lemire64_cold", lemire64_cold),
        engine!("lemire64_laundered", lemire64_laundered),
        engine!("canon_exact", canon_exact),
        engine!("rand_unbiased", rand_unbiased),
        engine!("canon64", canon64),
        engine!("bitmask", bitmask),
        engine!("modulo", modulo),
        engine!("float_floor", float_floor),
        engine!("rand_port", rand_canon),
        int_words_engine!("asm_step", AsmStep, |g: &mut AsmStep, n| g.below(n)),
        int_words_engine!("volatile_step", VolatileStep, |g: &mut VolatileStep, n| g.below(n)),
    ]
}

/// `range` as a caller with its span kept (rand's prepared `Uniform` strategy at integra's
/// contract, through integra's own API): `low + span·unit`, the span `high − low` computed once
/// outside the draw and loaded with `low` where the others load their bounds. `range`'s bits.
#[inline(never)]
fn integra_prepared(rng: &mut Rng, [low, high]: [f32; 2], out: &mut [f32], runs: usize) {
    floats(rng, [low, high - low], out, runs, |rng, low, span| low + span * rng.unit());
}

macro_rules! float_engine {
    ($name:literal, $f:expr) => {{
        #[inline(never)]
        fn runner(rng: &mut Rng, bounds: [f32; 2], out: &mut [f32], runs: usize) {
            floats(rng, bounds, out, runs, $f);
        }
        ($name, runner as FloatRunner)
    }};
}
#[allow(unused_imports)]
pub(crate) use float_engine;

/// The float engines both arenas time on the same words, by workload kind.
pub fn float_engines(kind: Kind) -> Vec<(&'static str, FloatRunner)> {
    match kind {
        Kind::Unit => vec![
            float_engine!("integra", |rng: &mut Rng, _, _| rng.unit()),
            float_engine!("previous", |rng: &mut Rng, _, _| previous_unit(rng.next_u64())),
            float_engine!("exponent23", |rng: &mut Rng, _, _| exponent23(rng.next_u64())),
            float_engine!("exponent24", |rng: &mut Rng, _, _| exponent24(rng.next_u64())),
            float_engine!("exponent24_f64", |rng: &mut Rng, _, _| exponent24_f64(rng.next_u64())),
            float_engine!("v8_double", |rng: &mut Rng, _, _| v8_double(rng.next_u64()) as f32),
            float_engine!("magic_unit", |rng: &mut Rng, _, _| magic_unit(rng.next_u64())),
            float_words_engine!("asm_step", AsmStep, |g: &mut AsmStep, _, _| g.unit()),
            float_words_engine!("volatile_step", VolatileStep, |g: &mut VolatileStep, _, _| g.unit()),
        ],
        Kind::Signed => vec![
            float_engine!("integra", |rng: &mut Rng, _, _| rng.signed()),
            float_engine!("previous", |rng: &mut Rng, _, _| previous_signed(rng)),
            float_engine!("three_port", |rng: &mut Rng, _, _| three_range(rng, -1.0, 1.0)),
            float_engine!("playcanvas_port", |rng: &mut Rng, _, _| playcanvas_range(rng, -1.0, 1.0)),
            float_engine!("rand_port", |rng: &mut Rng, _, _| rand_range(rng, -1.0, 1.0)),
            float_words_engine!("asm_step", AsmStep, |g: &mut AsmStep, _, _| g.signed()),
            float_words_engine!("volatile_step", VolatileStep, |g: &mut VolatileStep, _, _| g.signed()),
        ],
        Kind::Range => vec![
            float_engine!("integra", |rng: &mut Rng, low, high| rng.range(low, high)),
            ("integra_prepared", integra_prepared as FloatRunner),
            float_engine!("previous", previous_range),
            float_engine!("scaled", scaled_range),
            float_engine!("scaled_unguarded", scaled_range_unguarded),
            float_engine!("three_port", three_range),
            float_engine!("playcanvas_port", playcanvas_range),
            float_engine!("rand_port", rand_range),
            float_engine!("rand_range24", rand_range24),
            float_words_engine!("asm_step", AsmStep, |g: &mut AsmStep, low, high| g.range(low, high)),
            float_words_engine!("volatile_step", VolatileStep, |g: &mut VolatileStep, low, high| g.range(low, high)),
        ],
    }
}

/// Whether `engine` accepts the workload: rand refuses empty and reversed ranges.
pub fn float_valid(engine: &str, bounds: [f32; 2]) -> bool {
    !engine.starts_with("rand") || bounds[0] < bounds[1]
}

/// Whether a batch of outputs does the workload's work: every draw in its interval (closed:
/// rounding may reach `high` in every engine), and for a full batch a mean within six standard
/// errors of the interval's middle.
pub fn ints_agree(bounds: &[u32], out: &[u32]) -> bool {
    let inside = bounds.iter().zip(out).all(|(&n, &x)| x < n.max(1));
    let (mean, expected, variance) = bounds.iter().zip(out).fold((0.0, 0.0, 0.0), |(m, e, v), (&n, &x)| {
        let n = f64::from(n);
        (m + f64::from(x), e + (n - 1.0) / 2.0, v + (n * n - 1.0) / 12.0)
    });
    inside && (out.len() < MAX || (mean - expected).abs() <= 6.0 * variance.sqrt())
}

pub fn floats_agree(bounds: [f32; 2], out: &[f32]) -> bool {
    let (low, high) = (bounds[0].min(bounds[1]), bounds[0].max(bounds[1]));
    let inside = out.iter().all(|&x| (low..=high).contains(&x));
    let (low, high) = (f64::from(low), f64::from(high));
    let mean = out.iter().map(|&x| f64::from(x)).sum::<f64>() / out.len() as f64;
    let error = (high - low) / 12f64.sqrt() / (out.len() as f64).sqrt();
    inside && (out.len() < MAX || (mean - (low + high) / 2.0).abs() <= 6.0 * error)
}

const BOUNDS: [u32; 12] = [0, 1, 2, 3, 6, 7, 100, 1000, 65_537, 0x8000_0001, 0xfffe_0001, u32::MAX];

/// The exact candidates draw what production draws, word for word.
pub fn verify_exact() {
    let exact: [(&str, fn(&mut Rng, u32) -> u32); 13] = [
        ("lemire64_top_inline", lemire64_top_inline),
        ("lemire64_split26", lemire64_split::<26>),
        ("lemire64_split30", lemire64_split::<30>),
        ("lemire64_loop", lemire64_loop),
        ("lemire64_cold", lemire64_cold),
        ("lemire64_laundered", lemire64_laundered),
        ("lemire64_halves_inline", lemire64_halves_inline),
        ("lemire64_floor", lemire64_floor),
        ("lemire64_halves_floor", lemire64_halves_floor),
        ("lemire64", lemire64),
        ("lemire64_escaping", lemire64_escaping),
        ("lemire64_halves", lemire64_halves),
        ("lemire64_top", lemire64_top),
    ];
    for (name, f) in exact {
        for (i, n) in BOUNDS.into_iter().chain(1..300).enumerate() {
            let (mut a, mut b) = (Rng::seeded(i as u64), Rng::seeded(i as u64));
            for _ in 0..20_000 {
                assert_eq!(f(&mut a, n), b.below(n), "{name}, bound {n}");
            }
            assert_eq!(a, b, "{name}'s words, bound {n}");
        }
    }
    verify_canon();
}

/// ⌊n·U⌋ for U the bits of `words`' `bits`-bit values as a binary fraction (Canon's exact
/// draw), and how many of them it reads; `None` if two do not settle it (about one draw in
/// 2^bits·2^bits/n).
fn canon_oracle(words: [u64; 2], n: u64, bits: u32) -> Option<(u64, usize)> {
    let one = 1u128 << bits;
    let first = u128::from(words[0]) * u128::from(n);
    let (draw, low) = ((first >> bits) as u64, first % one);
    if low + u128::from(n) <= one {
        return Some((draw, 1));
    }
    let carry = low + (u128::from(words[1]) * u128::from(n) >> bits);
    (carry != one - 1).then_some((draw + (carry >= one) as u64, 2))
}

/// Canon's exact forms (`canon_exact` on whole words, `rand_unbiased` on their top halves) draw
/// ⌊n·U⌋ and read the words that takes; `canon_exact` agrees with production wherever production
/// keeps the first word and the product's low 64 bits leave no carry open.
fn verify_canon() {
    let mut agree = 0u64;
    for (i, n) in BOUNDS.into_iter().chain(1..300).enumerate() {
        let mut words = Rng::seeded(0xca_0000 + i as u64);
        for _ in 0..20_000 {
            let start = words;
            let mut next = start;
            let w = [next.next_u64(), next.next_u64()];
            let mut rng = start;
            let draw = canon_exact(&mut rng, n);
            let (expected, read) = canon_oracle(w, u64::from(n), 64).expect("settled by two words");
            assert_eq!(draw, expected as u32, "canon_exact, bound {n}");
            assert_eq!(
                rng.state,
                start.state.wrapping_add(crate::random::GOLDEN.wrapping_mul(read as u64)),
                "canon_exact's words"
            );
            let mut kept = start;
            if read == 1 && kept.below(n) == draw && kept == rng {
                agree += 1;
            }
            if n > 0 {
                let mut rng = start;
                let draw = rand_unbiased(&mut rng, n);
                let (expected, read) =
                    canon_oracle(w.map(|w| w >> 32), u64::from(n), 32).expect("settled by two words");
                assert_eq!(draw, expected as u32, "rand_unbiased, bound {n}");
                assert_eq!(
                    rng.state,
                    start.state.wrapping_add(crate::random::GOLDEN.wrapping_mul(read as u64)),
                    "rand_unbiased's words"
                );
            }
            words.next_u64();
        }
    }
    // Production redraws below 2⁶⁴ mod n and Canon reads on above 2⁶⁴ − n: under 2n/2⁶⁴ of words.
    assert_eq!(agree, (BOUNDS.len() + 299) as u64 * 20_000, "canon_exact and production part ways");
}

/// rand's construction brought to 24 bits draws `unit`'s and `range`'s bits: every 24-bit field.
pub fn verify_floats() {
    for k in 0..1u64 << 24 {
        let w = k << 40 | 0x5a_5a5a_5a5a;
        let u = crate::random::unit(w);
        assert_eq!(exponent24(w).to_bits(), u.to_bits(), "exponent24, field {k}");
        assert_eq!(exponent24_f64(w).to_bits(), u.to_bits(), "exponent24_f64, field {k}");
        for [low, high] in [[2.0f32, 5.0], [5.0, -3.0], [4.0, 4.0], [-1e38, 1e38]] {
            let (mut a, mut b) = (Rng { state: k }, Rng { state: k });
            assert_eq!(
                rand_range24(&mut a, low, high).to_bits(),
                b.range(low, high).to_bits(),
                "rand_range24, field {k}"
            );
        }
    }
}

/// Production's draws over every bound class and float workload, folded: native and WASM must
/// print the same.
pub fn checksum() -> u64 {
    let mut rng = Rng::seeded(0x5ca1a7);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut fold = |v: u32| hash = (hash ^ u64::from(v)).wrapping_mul(0x100_0000_01b3);
    for i in 0..1 << 18 {
        let n = BOUNDS[i % BOUNDS.len()];
        fold(rng.below(n));
        fold(rng.range_u32(n, n / 3));
        fold(rng.range_u32(0, u32::MAX));
        fold(rng.unit().to_bits());
        fold(rng.signed().to_bits());
        let [low, high] = FLOAT_CASES[2 + i % 5].2;
        fold(rng.range(low, high).to_bits());
    }
    fold(rng.state as u32);
    fold((rng.state >> 32) as u32);
    hash
}
