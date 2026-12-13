//! SplitMix64 with production's draws and only the state step changed: the candidates for the
//! batch loops that LLVM vectorizes with two-lane 64-bit multiplies (`optimizations/random.md`,
//! *The generator's step and LLVM's vectorizers*). Every candidate draws production's words, bit
//! for bit ([`verify`]); they differ in what the optimizer may do with a loop of draws. After
//! them, other counter-based output functions on a Weyl counter (Moremur, rrmxmx, NASAM, wyrand,
//! a one-multiply avalanche: other words), and Xoshiro256++ (rand's `SmallRng`). Shared by the native and SIMD128 arenas (`random_scalar.rs`, `random_scalar/wasm.rs`) and the
//! direction arena (`random_direction.rs`).

#![allow(dead_code)]

use std::hint::black_box;

use crate::random::{GOLDEN, Rng, mix, scramble, unit};

/// The step a volatile load reads: not an induction to LLVM's scalar evolution, and a loop with a
/// volatile access is never vectorized.
static STEP: u64 = GOLDEN;

/// The step through a volatile load of [`STEP`].
#[inline(always)]
fn volatile_step(state: u64) -> u64 {
    // SAFETY: a static's address, aligned and initialised.
    state.wrapping_add(unsafe { core::ptr::read_volatile(&STEP) })
}

/// A word the optimizer cannot see through: an empty asm block on x86-64 (free: the value stays
/// in its register), a volatile stack slot elsewhere (stable Rust has no `asm!` on wasm32).
#[inline(always)]
fn opaque(value: u64) -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        let mut value = value;
        // SAFETY: an empty block that keeps a register as it is.
        unsafe { core::arch::asm!("/* {0} */", inout(reg) value, options(pure, nomem, nostack, preserves_flags)) };
        value
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut slot = 0u64;
        // SAFETY: a local's address, aligned and initialised.
        unsafe {
            core::ptr::write_volatile(&mut slot, value);
            core::ptr::read_volatile(&slot)
        }
    }
}

/// The next state through an empty asm block on x86-64, the volatile step elsewhere.
#[inline(always)]
fn asm_step(state: u64) -> u64 {
    if cfg!(target_arch = "x86_64") { opaque(state.wrapping_add(GOLDEN)) } else { volatile_step(state) }
}

/// A generator: its state and its step. The draws are production's formulas on its words.
pub trait Words: Clone {
    fn new(state: u64) -> Self;
    fn state(&self) -> u64;
    fn next_u64(&mut self) -> u64;

    /// The word `direction` takes: [`Words::next_u64`], unless the candidate keeps the
    /// direction's loop vectorizable.
    #[inline(always)]
    fn direction_word(&mut self) -> u64 {
        self.next_u64()
    }

    #[inline(always)]
    fn unit(&mut self) -> f32 {
        unit(self.next_u64())
    }

    #[inline(always)]
    fn signed(&mut self) -> f32 {
        ((self.next_u64() >> 40) as i32 - 0x80_0000) as f32 * (1.0 / (1u32 << 23) as f32)
    }

    #[inline(always)]
    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    #[inline(always)]
    fn below(&mut self, n: u32) -> u32 {
        bounded(self, u64::from(n)) as u32
    }

    #[inline(always)]
    fn range_u32(&mut self, low: u32, high: u32) -> u32 {
        let (lo, hi) = (low.min(high), low.max(high));
        lo + bounded(self, u64::from(hi - lo) + 1) as u32
    }

    #[inline(always)]
    fn direction(&mut self) -> [f32; 3] {
        direction_map(self.direction_word())
    }
}

/// Production's `Rng::bounded` on a candidate's words: the native form, and wasm32's two products,
/// each with its rare path inline.
#[inline(always)]
fn bounded<G: Words>(g: &mut G, span: u64) -> u64 {
    if cfg!(target_arch = "wasm32") {
        let word = g.next_u64();
        let low = (word & 0xffff_ffff) * span;
        let high = (word >> 32) * span + (low >> 32);
        let mut draw = high >> 32;
        if high as u32 == 0 {
            let mut low = high << 32 | (low & 0xffff_ffff);
            if low < span {
                let floor = span.wrapping_neg() % span;
                while low < floor {
                    let word = g.next_u64();
                    let low32 = (word & 0xffff_ffff) * span;
                    let high = (word >> 32) * span + (low32 >> 32);
                    (draw, low) = (high >> 32, high << 32 | (low32 & 0xffff_ffff));
                }
            }
        }
        draw
    } else {
        let product = u128::from(g.next_u64()) * u128::from(span);
        let (mut draw, mut low) = ((product >> 64) as u64, product as u64);
        if low < span {
            core::hint::cold_path();
            *g = G::new(black_box(g.state()));
            let floor = span.wrapping_neg() % span;
            while low < floor {
                let product = u128::from(g.next_u64()) * u128::from(span);
                (draw, low) = ((product >> 64) as u64, product as u64);
            }
        }
        draw
    }
}

/// Production's direction map (`random::direction_from_word`, private there), checked against
/// `Rng::direction` by [`verify`].
#[inline(always)]
pub fn direction_map(bits: u64) -> [f32; 3] {
    let z = ((bits >> 40) as i32 - 0x80_0000) as f32 * (1.0 / 8_388_608.0);
    let angle = (bits as u32) >> 8;
    let quadrant = angle >> 22;
    let centered = (angle & 0x3f_ffff) as i32 - 0x20_0000;
    let r = centered as f32 * (std::f32::consts::FRAC_PI_2 / 4_194_304.0);
    let t = r * r;
    let t2 = t * t;
    let t4 = t2 * t2;
    let sin = r * ((1.0 - t * (1.0 / 6.0)) + ((1.0 / 120.0 - t * (1.0 / 5040.0)) * t2 + t4 * (1.0 / 362_880.0)));
    let cos = (1.0 - t * 0.5) + ((1.0 / 24.0 - t * (1.0 / 720.0)) * t2 + t4 * (1.0 / 40_320.0));
    let swap = 0u32.wrapping_sub(quadrant & 1);
    let x = (sin.to_bits() & swap) | (cos.to_bits() & !swap);
    let y = (cos.to_bits() & swap) | (sin.to_bits() & !swap);
    let x = f32::from_bits(x ^ (((quadrant + 1) & 2) << 30));
    let y = f32::from_bits(y ^ ((quadrant & 2) << 30));
    let radius = ((1.0 - z) * (1.0 + z)).sqrt();
    [x * radius, y * radius, z]
}

macro_rules! generator {
    ($(#[$doc:meta])* $name:ident, |$s:ident| $next:expr $(, |$d:ident| $word:expr)?) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub struct $name {
            pub state: u64,
        }

        impl Words for $name {
            #[inline(always)]
            fn new(state: u64) -> Self {
                $name { state }
            }
            #[inline(always)]
            fn state(&self) -> u64 {
                self.state
            }
            #[inline(always)]
            fn next_u64(&mut self) -> u64 {
                let $s = &mut self.state;
                $next
            }
            $(
                #[inline(always)]
                fn direction_word(&mut self) -> u64 {
                    let $d = &mut self.state;
                    $word
                }
            )?
        }
    };
}

generator!(
    /// Production's step frozen: the state an induction, the word `mix(state)`.
    Induction,
    |s| {
        let z = mix(*s);
        *s = s.wrapping_add(GOLDEN);
        z
    }
);

generator!(
    /// The step read through a volatile load (both targets).
    VolatileStep,
    |s| {
        *s = volatile_step(*s);
        scramble(*s)
    }
);

generator!(
    /// The next state through an empty asm block on x86-64 (free), the volatile step elsewhere.
    AsmStep,
    |s| {
        *s = asm_step(*s);
        scramble(*s)
    }
);

generator!(
    /// The state an induction; the word through an empty asm block on x86-64, a volatile stack
    /// slot elsewhere (which SLP can still pack around: see the write-up).
    AsmWord,
    |s| {
        let z = opaque(mix(*s));
        *s = s.wrapping_add(GOLDEN);
        z
    }
);

generator!(
    /// The next state through `core::hint::black_box` (a stack spill and a memory clobber).
    BoxedStep,
    |s| {
        *s = black_box(s.wrapping_add(GOLDEN));
        scramble(*s)
    }
);

generator!(
    /// [`AsmStep`] for every draw but `direction`, which keeps the induction (the second step):
    /// its own loop is faster vectorized.
    Selective,
    |s| {
        *s = asm_step(*s);
        scramble(*s)
    },
    |s| {
        let z = mix(*s);
        *s = s.wrapping_add(GOLDEN);
        z
    }
);

// Other counter-based generators: a Weyl counter (8 bytes, random access, the output function a
// stateless hash) with another output function, so other words than production's. Timed in the
// loop shapes against SplitMix64 and rand's `SmallRng`; their quality is in the write-up.

generator!(
    /// Pelle Evensen's Moremur (2019): SplitMix64's shape (two multiplies, three xor-shifts) with
    /// constants searched for counter use.
    Moremur,
    |s| {
        *s = s.wrapping_add(GOLDEN);
        let mut z = *s;
        z = (z ^ (z >> 27)).wrapping_mul(0x3C79_AC49_2BA7_B653);
        z = (z ^ (z >> 33)).wrapping_mul(0x1C69_B3F7_4AC4_AE35);
        z ^ (z >> 27)
    }
);

generator!(
    /// Evensen's rrmxmx (2018): two rotations before SplitMix64's shape.
    Rrmxmx,
    |s| {
        *s = s.wrapping_add(GOLDEN);
        let mut v = *s;
        v ^= v.rotate_right(49) ^ v.rotate_right(24);
        v = v.wrapping_mul(0x9FB2_1C65_1E98_DF25);
        v ^= v >> 28;
        v = v.wrapping_mul(0x9FB2_1C65_1E98_DF25);
        v ^ (v >> 28)
    }
);

generator!(
    /// Evensen's NASAM (2020), built to pass with any increment: rotations and double xor-shifts
    /// around two multiplies.
    Nasam,
    |s| {
        *s = s.wrapping_add(GOLDEN);
        let mut x = *s;
        x ^= x.rotate_right(25) ^ x.rotate_right(47);
        x = x.wrapping_mul(0x9E6C_63D0_676A_9A99);
        x ^= (x >> 23) ^ (x >> 51);
        x = x.wrapping_mul(0x9E6D_62D0_6F6A_9A9B);
        x ^ (x >> 23) ^ (x >> 51)
    }
);

generator!(
    /// Wang Yi's wyrand (wyhash final 4): its own Weyl constant, one 64×64→128 multiply folded.
    /// Not a bijection of the counter.
    Wyrand,
    |s| {
        *s = s.wrapping_add(0xA076_1D64_78BD_642F);
        let t = u128::from(*s) * u128::from(*s ^ 0xE703_7ED1_A0B4_28DB);
        (t as u64) ^ (t >> 64) as u64
    }
);

generator!(
    /// One multiply between two xor-shifts (xxHash3's avalanche) on the golden counter: the
    /// cheapest mixer of the shape.
    Avalanche,
    |s| {
        *s = s.wrapping_add(GOLDEN);
        let mut h = *s;
        h = (h ^ (h >> 37)).wrapping_mul(0x1656_6791_9E37_79F9);
        h ^ (h >> 32)
    }
);

/// Production itself, through the same trait.
impl Words for Rng {
    #[inline(always)]
    fn new(state: u64) -> Self {
        Rng { state }
    }
    #[inline(always)]
    fn state(&self) -> u64 {
        self.state
    }
    #[inline(always)]
    fn next_u64(&mut self) -> u64 {
        Rng::next_u64(self)
    }
    #[inline(always)]
    fn unit(&mut self) -> f32 {
        Rng::unit(self)
    }
    #[inline(always)]
    fn signed(&mut self) -> f32 {
        Rng::signed(self)
    }
    #[inline(always)]
    fn range(&mut self, low: f32, high: f32) -> f32 {
        Rng::range(self, low, high)
    }
    #[inline(always)]
    fn below(&mut self, n: u32) -> u32 {
        Rng::below(self, n)
    }
    #[inline(always)]
    fn range_u32(&mut self, low: u32, high: u32) -> u32 {
        Rng::range_u32(self, low, high)
    }
    #[inline(always)]
    fn direction(&mut self) -> [f32; 3] {
        Rng::direction(self)
    }
}

/// Xoshiro256++ (Blackman and Vigna 2021), rand's `SmallRng`, with rand 0.10.3's float
/// constructions: `random::<f32>()` is a word's top 24 bits times 2⁻²⁴ (`next_u32` is the word's
/// top half) and `random_range` for floats 23 bits under a fixed exponent. The WASM arena's stand-in
/// for `rand_small`, checked against rand's own `SmallRng` natively.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Xoshiro {
    pub s: [u64; 4],
}

impl Xoshiro {
    /// The state `SmallRng::from_seed` makes from these four words (little-endian bytes).
    pub fn from_words(s: [u64; 4]) -> Xoshiro {
        Xoshiro { s }
    }

    #[inline(always)]
    pub fn next_u64(&mut self) -> u64 {
        let s = &mut self.s;
        let result = s[0].wrapping_add(s[3]).rotate_left(23).wrapping_add(s[0]);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }

    /// `random::<f32>()`.
    #[inline(always)]
    pub fn unit(&mut self) -> f32 {
        ((self.next_u64() >> 32) as u32 >> 8) as f32 * (1.0 / (1u32 << 24) as f32)
    }

    /// `random_range(low..high)` for `f32` (`UniformFloat::sample_single`): 23 bits under a
    /// fixed exponent, `[1, 2)` minus 1, times the span plus `low`.
    #[inline(always)]
    pub fn range(&mut self, low: f32, high: f32) -> f32 {
        assert!(low < high, "cannot sample empty range");
        let scale = high - low;
        assert!(scale.is_finite(), "non-finite range");
        (f32::from_bits(0x3f80_0000 | (self.next_u64() >> 41) as u32) - 1.0) * scale + low
    }
}

/// Every candidate draws production's words and values: a million words of each, and 20,000 of
/// every draw for each candidate against production, both bounded forms included.
pub fn verify() {
    fn check<G: Words>(name: &str) {
        for seed in [0u64, 1, 37, 0xdead_beef, u64::MAX] {
            let (mut p, mut g) = (Rng::seeded(seed), G::new(Rng::seeded(seed).state));
            for _ in 0..200_000 {
                assert_eq!(p.next_u64(), g.next_u64(), "{name}: words");
            }
            for i in 0..20_000u32 {
                let n = [0, 1, 3, 7, 1000, 65_537, 0x8000_0001, u32::MAX][i as usize % 8];
                assert_eq!(p.unit().to_bits(), g.unit().to_bits(), "{name}: unit");
                assert_eq!(p.signed().to_bits(), g.signed().to_bits(), "{name}: signed");
                assert_eq!(p.range(-2.5, 7.0).to_bits(), g.range(-2.5, 7.0).to_bits(), "{name}: range");
                assert_eq!(p.below(n), g.below(n), "{name}: below {n}");
                assert_eq!(p.range_u32(n, 9), g.range_u32(n, 9), "{name}: range_u32");
                assert_eq!(p.direction().map(f32::to_bits), g.direction().map(f32::to_bits), "{name}: direction");
                assert_eq!(p.state, g.state(), "{name}: state");
            }
        }
    }
    check::<Induction>("induction");
    check::<VolatileStep>("volatile_step");
    check::<AsmStep>("asm_step");
    check::<AsmWord>("asm_word");
    check::<BoxedStep>("boxed_step");
    check::<Selective>("selective");
    let mut words = Rng::seeded(0xd1ec);
    for _ in 0..1 << 20 {
        let w = words.next_u64();
        assert_eq!(direction_map(w).map(f32::to_bits), Rng { state: unscrambled(w) }.direction().map(f32::to_bits));
    }
}

/// The state whose next word is `word` (SplitMix's scrambler inverted).
fn unscrambled(word: u64) -> u64 {
    fn unshift(z: u64, s: u32) -> u64 {
        (1..64 / s + 1).fold(z, |x, k| x ^ (z >> (s * k)))
    }
    const fn inverse(a: u64) -> u64 {
        let mut x = a;
        let mut i = 0;
        while i < 5 {
            x = x.wrapping_mul(2u64.wrapping_sub(a.wrapping_mul(x)));
            i += 1;
        }
        x
    }
    let mut z = unshift(word, 31).wrapping_mul(inverse(0x94D0_49BB_1331_11EB));
    z = unshift(z, 27).wrapping_mul(inverse(0xBF58_476D_1CE4_E5B9));
    unshift(z, 30).wrapping_sub(GOLDEN)
}
