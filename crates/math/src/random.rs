//! Seeded random draws: one generator (SplitMix64) with its bounded draws, and its output step
//! as a stateless hash of integers ([`mix`]).
//!
//! Integer operations, and floats from them by exact scaling, so a seed draws the same numbers on
//! every target: the simulation's `integra_kernel::Random` is this generator, kept in the world.

/// The generator's step: 2⁶⁴ divided by the golden ratio, made odd, so the state runs through
/// every value before it repeats.
pub const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64's output function: a bijection of `u64` that scatters every input bit over the
/// output. It maps 0 to 0: a key that can be 0 goes through [`mix`] instead; this bare form is for
/// keys built never to be 0, or whose seeded content was laid down with it.
#[inline]
pub const fn scramble(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A stateless hash of an integer: what a generator whose state is `x` draws next
/// (`Rng { state: x }.next_u64()`). Zero, small and neighbouring inputs all come out scattered
/// (0 does not map to 0). Hash several values by folding them in one at a time:
/// `mix(mix(a) ^ b)`.
#[inline]
pub const fn mix(x: u64) -> u64 {
    scramble(x.wrapping_add(GOLDEN))
}

/// A hash as a number uniform in `[0, 1)`: its top 24 bits `k` as `k·2⁻²⁴`, exactly
/// representable in `f32`.
#[inline]
pub const fn unit(hash: u64) -> f32 {
    if cfg!(target_arch = "wasm32") { unit_signed(hash) } else { (hash >> 40) as f32 * (1.0 / (1u32 << 24) as f32) }
}

/// [`unit`]'s bits through a signed conversion, `(k − 2²³)·2⁻²⁴ + ½`, every step exact. For
/// wasm32: LLVM turns the unsigned conversion of `k` into `f32.convert_i64_u`, which V8 runs as a
/// conversion with a sign test and branch around it; a signed 32-bit conversion is one instruction.
#[inline]
const fn unit_signed(hash: u64) -> f32 {
    ((hash >> 40) as i32 - 0x80_0000) as f32 * (1.0 / (1u32 << 24) as f32) + 0.5
}

/// A 32-bit hash as a number uniform in `[0, 1)`: its top 24 bits.
#[inline]
pub const fn unit_u32(hash: u32) -> f32 {
    (hash >> 8) as f32 * (1.0 / (1u32 << 24) as f32)
}

/// A repeatable number in `[0, 1)` for a pair of integers: the pair folded into one by [`mix`],
/// and the draw a generator in that state makes ([`Rng::unit`]). The one stateless dice for
/// anything keyed by two numbers (a thing and a salt, a seed and an index).
#[inline]
pub const fn pair(a: u64, b: u64) -> f32 {
    unit(mix(mix(a) ^ b))
}

/// A stateless hash of several integers: each folded in by [`mix`] in turn,
/// `mix(… mix(mix(k₀) ^ k₁) … ^ kₙ)`. The one stateless dice keyed by numbers (a seed, a tick, a
/// thing, a salt): give each purpose a salt of its own among the keys, and draw from the hash
/// with [`unit`], a modulo, or [`weighted`]. [`pair`] is `unit(keyed(&[a, b]))`.
#[inline]
pub const fn keyed(keys: &[u64]) -> u64 {
    let mut hash = 0;
    let mut i = 0;
    while i < keys.len() {
        hash = mix(hash ^ keys[i]);
        i += 1;
    }
    hash
}

/// The index of `weights` that `roll` draws, each as likely as its weight: `roll` modulo their
/// sum, walked through them in order. None when they sum to 0.
pub fn weighted<I>(weights: I, roll: u64) -> Option<usize>
where
    I: IntoIterator<Item = u32>,
    I::IntoIter: Clone,
{
    let weights = weights.into_iter();
    let total: u64 = weights.clone().map(u64::from).sum();
    if total == 0 {
        return None;
    }
    let mut left = roll % total;
    for (i, w) in weights.enumerate() {
        let w = u64::from(w);
        if left < w || (crate::fault!("math.weighted_picks_zero_weight") && left == w) {
            return Some(i);
        }
        left -= w;
    }
    unreachable!("the roll is below the weights' sum")
}

/// A seeded stream of random numbers (SplitMix64): small, fast, and the same seed draws the same
/// numbers everywhere. `state` is all of it: copy it to fork a stream, store it to resume one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rng {
    pub state: u64,
}

impl Rng {
    /// The stream of `seed`: the one seeding rule. Any seed, 0 included, starts a good stream;
    /// two purposes sharing a seed tell their streams apart by mixing a salt of their own in.
    pub const fn seeded(seed: u64) -> Rng {
        Rng { state: seed ^ GOLDEN }
    }

    /// A stream of its own for `salt`, leaving this one where it was: draws added to one never
    /// shift another's.
    pub fn fork(&self, salt: u64) -> Rng {
        let mut rng = Rng { state: self.state ^ salt.wrapping_mul(GOLDEN) };
        rng.next_u64();
        rng
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let z = mix(self.state);
        self.state = self.state.wrapping_add(GOLDEN);
        z
    }

    /// Uniform in `[0, 1)`: the next word's top 24 bits `k` as `k·2⁻²⁴` ([`unit`]), every value
    /// of that lattice equally likely and exactly representable in `f32`.
    #[inline]
    pub fn unit(&mut self) -> f32 {
        unit(self.next_u64())
    }

    /// Uniform in `[-1, 1)`: `2·unit − 1`, from the same 24 bits as `(k − 2²³)·2⁻²³` (exact, the
    /// same numbers, one float operation fewer).
    #[inline]
    pub fn signed(&mut self) -> f32 {
        ((self.next_u64() >> 40) as i32 - 0x80_0000) as f32 * (1.0 / (1u32 << 23) as f32)
    }

    /// Uniform from `low` (included) towards `high`, in either order: `low + (high − low)·unit`.
    /// A zero span gives `low`; rounding can land on `high` itself.
    #[inline]
    pub fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    /// Uniform in `[0, n)`, exactly: every value equally likely. 0 when `n` is 0.
    #[inline]
    pub fn below(&mut self, n: u32) -> u32 {
        self.bounded(u64::from(n)) as u32
    }

    /// Uniform over `low..=high` (in either order), any span up to all of `u32`, exactly.
    #[inline]
    pub fn range_u32(&mut self, low: u32, high: u32) -> u32 {
        let (lo, hi) = (low.min(high), low.max(high));
        lo + self.bounded(u64::from(hi - lo) + u64::from(!crate::fault!("math.range_u32_never_draws_high"))) as u32
    }

    /// Uniform in `[0, span)` for a span up to 2³² (0 when it is 0): Lemire's nearly divisionless
    /// method on the whole word. The draw is the top 32 bits of the 96-bit `word·span`; its low 64
    /// bits fall among the `2⁶⁴ mod span` values that would favour some draws in under one word in
    /// 2³², and only then is the threshold divided out and the word redrawn.
    /// Lemire (2019), <https://arxiv.org/abs/1805.10941>.
    #[inline]
    fn bounded(&mut self, span: u64) -> u64 {
        if cfg!(target_arch = "wasm32") { self.bounded_halves(span) } else { self.bounded_wide(span) }
    }

    /// [`Rng::bounded`] from one 64×64→128 multiply, the rare path inline: natively a call on it,
    /// even a cold one, costs a lone draw about a fifth (`bench/optimizations/random.md`).
    #[inline]
    fn bounded_wide(&mut self, span: u64) -> u64 {
        let (mut draw, mut low) = wide(self.next_u64(), span);
        if low < span {
            core::hint::cold_path();
            // Opaque on this path only, so the redraws continue from the state after the first
            // word instead of the one before it: a caller's loop then advances the state in place,
            // one `add` a draw where it kept both states and copied one back.
            self.state = core::hint::black_box(self.state);
            let floor = span.wrapping_neg() % span;
            while low < floor {
                (draw, low) = wide(self.next_u64(), span);
            }
        }
        draw
    }

    /// [`Rng::bounded`] for wasm32, the same draws from two 32×32 products: the product's low 64
    /// bits can fall below the span only when their top half is zero. The rare path inline too:
    /// V8 keeps no register across a call, so an out-of-line one has a caller's loop spill and
    /// reload its state around every draw (`bench/optimizations/random.md`).
    #[inline]
    fn bounded_halves(&mut self, span: u64) -> u64 {
        let (high, low) = halves(self.next_u64(), span);
        let mut draw = high >> 32;
        if high as u32 == 0 {
            let mut low = high << 32 | (low & 0xffff_ffff);
            if low < span {
                let floor = span.wrapping_neg() % span;
                while low < floor {
                    (draw, low) = wide(self.next_u64(), span);
                }
            }
        }
        draw
    }

    /// A random unit vector, uniform in surface area to f32 accuracy. Uses one word of the
    /// stream: disjoint 24-bit fields choose the height and azimuth of an equal-area map.
    /// Arithmetic and square root only, so the same seed gives the same bits on every target.
    #[inline]
    pub fn direction(&mut self) -> [f32; 3] {
        direction_from_word(self.next_u64())
    }
}

/// The 96-bit product of a word and a span of at most 2³², as its top and bottom 64 bits.
#[inline]
fn wide(word: u64, span: u64) -> (u64, u64) {
    if cfg!(target_arch = "wasm32") {
        wide_halves(word, span)
    } else {
        let product = u128::from(word) * u128::from(span);
        ((product >> 64) as u64, product as u64)
    }
}

/// [`wide`] from two 32×32 products, for wasm32: it has no 64×64→128 multiply (LLVM calls
/// `__multi3` for one).
#[inline]
fn wide_halves(word: u64, span: u64) -> (u64, u64) {
    let (high, low) = halves(word, span);
    (high >> 32, high << 32 | (low & 0xffff_ffff))
}

/// The 96-bit `word·span` as its top 64 bits and the low half's 64-bit product, whose bottom 32
/// bits are the product's. Neither sum can carry out of 64 bits while the span is at most 2³².
#[inline]
fn halves(word: u64, span: u64) -> (u64, u64) {
    let low = (word & 0xffff_ffff) * span;
    ((word >> 32) * span + (low >> 32), low)
}

#[inline]
fn direction_from_word(bits: u64) -> [f32; 3] {
    // Uniform height and azimuth give uniform area: dA = d(azimuth) dz. SplitMix's bijective
    // output gives each pair of disjoint 24-bit fields equally often over its full period.
    // Use the angle's top two bits for its quadrant; its remaining bits need no range reduction.
    // Polynomial evaluation and sign masks follow Clarberg (2008), sections 3.1.1 and 3.1.3:
    // https://fileadmin.cs.lth.se/graphics/research/papers/2008/simdmapping/clarberg_simdmapping08_preprint.pdf
    // bench/src/bin/random_direction.rs also measures his octahedral map and Marsaglia (1972).
    // z = k·2⁻²³ − 1 for the top 24 bits k, as (k − 2²³)·2⁻²³: exact, one operation fewer, and a
    // signed conversion (see `unit`).
    let z = ((bits >> 40) as i32 - 0x80_0000) as f32 * (1.0 / 8_388_608.0);
    let angle = (bits as u32) >> 8;
    let quadrant = angle >> 22;
    let centered = (angle & 0x3f_ffff) as i32 - 0x20_0000;
    let r = centered as f32 * (std::f32::consts::FRAC_PI_2 / 4_194_304.0);
    let t = r * r;
    // Degree 9/8 Taylor polynomials on [-pi/4, pi/4]. Exact-arithmetic remainders are below
    // 1.76e-9 / 2.47e-8; tests bound the full f32 map against an independent f64 oracle.
    // A balanced tree exposes independent products and shortens the serial dependency chain.
    let t2 = t * t;
    let t4 = t2 * t2;
    let sin = r * ((1.0 - t * (1.0 / 6.0)) + ((1.0 / 120.0 - t * (1.0 / 5040.0)) * t2 + t4 * (1.0 / 362_880.0)));
    let cos = (1.0 - t * 0.5) + ((1.0 / 24.0 - t * (1.0 / 720.0)) * t2 + t4 * (1.0 / 40_320.0));
    let swap = 0u32.wrapping_sub(quadrant & 1);
    let x = (sin.to_bits() & swap) | (cos.to_bits() & !swap);
    let y = (cos.to_bits() & swap) | (sin.to_bits() & !swap);
    let x = f32::from_bits(x ^ (((quadrant + 1) & 2) << 30));
    let y = f32::from_bits(y ^ ((quadrant & 2) << 30));
    // Factoring 1-z² avoids cancellation near the poles, without a final normalization.
    let radius = ((1.0 - z) * (1.0 + z)).sqrt();
    [x * radius, y * radius, z]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix64_reference() {
        // The reference SplitMix64 from state 0 (Vigna's splitmix64.c), also `mix`'s values.
        let mut rng = Rng { state: 0 };
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(mix(0), 0xE220_A839_7B1D_CDAF);
        assert_eq!(mix(GOLDEN), 0x6E78_9E6A_A1B9_65F4);
    }

    #[test]
    fn keyed_folds_mix_and_pair_is_its_unit() {
        assert_eq!(keyed(&[]), 0);
        assert_eq!(keyed(&[7]), mix(7));
        assert_eq!(keyed(&[7, 9, 11]), mix(mix(mix(7) ^ 9) ^ 11));
        assert_eq!(unit(keyed(&[3, 4])), pair(3, 4));
        assert_ne!(keyed(&[1, 2]), keyed(&[2, 1]));
    }

    #[test]
    fn weighted_draws_by_weight() {
        assert_eq!(weighted([0, 0], 5), None);
        assert_eq!(weighted(Vec::<u32>::new(), 5), None);
        let w = [2, 0, 3];
        let drawn: Vec<_> = (0..5).map(|r| weighted(w, r).unwrap()).collect();
        assert_eq!(drawn, [0, 0, 2, 2, 2]);
        assert_eq!(weighted(w, 5 + 1), Some(0));
        assert_eq!(weighted(w, u64::MAX), weighted(w, u64::MAX % 5));
    }

    #[test]
    fn zero_is_not_special() {
        assert_ne!(mix(0), 0);
        assert_ne!(Rng::seeded(0).next_u64(), 0);
    }

    #[test]
    fn bounded_draws_stay_in_bounds() {
        let mut rng = Rng::seeded(7);
        for _ in 0..1000 {
            assert!(rng.below(3) < 3);
            assert!((5..=9).contains(&rng.range_u32(9, 5)));
            let u = rng.unit();
            assert!((0.0..1.0).contains(&u));
        }
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.range_u32(4, 4), 4);
        // The full range neither overflows nor sticks to one end.
        let draws: Vec<u32> = (0..64).map(|_| rng.range_u32(0, u32::MAX)).collect();
        assert!(draws.iter().any(|&d| d > u32::MAX / 2) && draws.iter().any(|&d| d < u32::MAX / 2));
    }

    /// `bounded` at 16-bit words: the same steps, every word counted. Each span up to 2⁸ (the
    /// analogue of a `u32` bound on a 64-bit word) and some wider ones: every draw comes from
    /// exactly ⌊2¹⁶/span⌋ words, and the `2¹⁶ mod span` others are redrawn.
    #[test]
    fn bounded_draws_are_exactly_uniform_at_reduced_width() {
        let spans = (1..=256u32).chain([257, 1000, 4097, 32_769, 65_535, 65_536]);
        for span in spans {
            let mut counts = vec![0u32; span as usize];
            let mut redrawn = 0;
            for word in 0..1u32 << 16 {
                let product = word * span;
                let (draw, low) = (product >> 16, product & 0xffff);
                // `low < span`, then `low < (2¹⁶ − span) mod span`, as `bounded` and `redraw` test.
                if low < span && low < ((1 << 16) - span) % span {
                    redrawn += 1;
                } else {
                    counts[draw as usize] += 1;
                }
            }
            let floor = (1u32 << 16) % span;
            assert_eq!(redrawn, floor, "span {span}: redrawn words");
            assert!(counts.iter().all(|&c| c == (1 << 16) / span), "span {span}: {counts:?}");
        }
    }

    /// The inverse of [`scramble`]: the state whose next word is `word` is
    /// `unscramble(word) − GOLDEN`.
    fn unscramble(mut z: u64) -> u64 {
        fn unshift(z: u64, s: u32) -> u64 {
            (1..64 / s + 1).fold(z, |x, k| x ^ (z >> (s * k)))
        }
        const SECOND: u64 = inverse(0x94D0_49BB_1331_11EB);
        const FIRST: u64 = inverse(0xBF58_476D_1CE4_E5B9);
        z = unshift(z, 31).wrapping_mul(SECOND);
        z = unshift(z, 27).wrapping_mul(FIRST);
        unshift(z, 30)
    }

    /// The inverse of an odd number modulo 2⁶⁴, by Newton's iteration (each step doubles the
    /// correct low bits, from 3).
    const fn inverse(a: u64) -> u64 {
        let mut x = a;
        let mut i = 0;
        while i < 5 {
            x = x.wrapping_mul(2u64.wrapping_sub(a.wrapping_mul(x)));
            i += 1;
        }
        x
    }

    fn before(word: u64) -> Rng {
        Rng { state: unscramble(word).wrapping_sub(GOLDEN) }
    }

    /// What `below` must answer for a word, by its definition: the top 32 bits of `word·n` unless
    /// its low 64 bits are among the `2⁶⁴ mod n` redrawn ones.
    fn oracle(word: u64, n: u32) -> Option<u32> {
        let product = u128::from(word) * u128::from(n);
        let floor = if n == 0 { 0 } else { (1u128 << 64) % u128::from(n) };
        (product as u64 as u128 >= floor).then_some((product >> 64) as u32)
    }

    /// Both forms of the bounded draw: the one this target runs and wasm32's.
    const FORMS: [(&str, fn(&mut Rng, u64) -> u64); 2] = [("wide", Rng::bounded_wide), ("halves", Rng::bounded_halves)];

    #[test]
    fn bounded_draws_follow_their_definition() {
        for word in [0, 1, 0x8000_0000_0000_0000, u64::MAX, 0x1234_5678_9abc_def0] {
            assert_eq!(unscramble(scramble(word)), word);
            assert_eq!(before(word).next_u64(), word);
        }
        let mut words = Rng::seeded(0xb0b);
        let bounds = [0, 1, 2, 3, 6, 7, 100, 1000, 65_537, 0x8000_0001, 0xfffe_0001, u32::MAX];
        for i in 0..1_000_000 {
            let n = bounds[i % bounds.len()];
            let start = words;
            let word = words.next_u64();
            if let Some(draw) = oracle(word, n) {
                let mut rng = start;
                assert_eq!(rng.below(n), draw, "word {word:016x}, bound {n}");
                assert_eq!(rng.state, words.state);
                for (form, bounded) in FORMS {
                    let mut rng = start;
                    assert_eq!(bounded(&mut rng, u64::from(n)), u64::from(draw), "{form}: word {word:016x}, bound {n}");
                    assert_eq!(rng.state, words.state, "{form}");
                }
            }
            // The halves wasm32 multiplies by, against the full product.
            let span = u64::from(n) + 1;
            let product = u128::from(word) * u128::from(span);
            assert_eq!(wide_halves(word, span), ((product >> 64) as u64, product as u64));
            assert_eq!(wide_halves(word, 1 << 32), (word >> 32, word << 32));
        }
    }

    #[test]
    fn biased_words_are_redrawn() {
        // A word is redrawn exactly when the low 64 bits of word·n fall below 2⁶⁴ mod n; word 0
        // always does unless n is a power of two (nothing to redraw). For an odd n, the words
        // whose low product is the threshold and one below it sit on either side of the line,
        // and word 1's is n itself: wasm32's coarse test sends it to the rare path, which keeps it.
        for (form, bounded) in FORMS {
            for n in [3u32, 6, 7, 1000, 65_537, 0x8000_0001, 0xfffe_0001, u32::MAX, 1 << 20] {
                let span = u64::from(n);
                let floor = (1u128 << 64) % u128::from(n);
                let mut rng = before(0);
                let mut next = before(0);
                next.next_u64();
                let second = next.next_u64();
                let draw = bounded(&mut rng, span) as u32;
                if floor == 0 {
                    assert_eq!((draw, rng.state), (0, before(0).state.wrapping_add(GOLDEN)), "{form}: bound {n}");
                } else {
                    assert_eq!(Some(draw), oracle(second, n), "{form}: bound {n}: the word after 0");
                    assert_eq!(rng.state, next.state, "{form}: bound {n}: two words used");
                }
                if n % 2 == 1 {
                    let inverse = inverse(span);
                    assert_eq!(inverse.wrapping_mul(span), 1);
                    let edge = (floor as u64).wrapping_mul(inverse);
                    let mut kept = before(edge);
                    let expected = ((u128::from(edge) * u128::from(n)) >> 64) as u64;
                    assert_eq!(bounded(&mut kept, span), expected, "{form}: bound {n}: at the threshold");
                    assert_eq!(kept.state, before(edge).state.wrapping_add(GOLDEN));
                    let under = (floor as u64 - 1).wrapping_mul(inverse);
                    let mut redrawn = before(under);
                    bounded(&mut redrawn, span);
                    assert_eq!(redrawn.state, before(under).state.wrapping_add(GOLDEN.wrapping_mul(2)), "{form}: bound {n}: below it");
                    let mut one = before(1);
                    assert_eq!((bounded(&mut one, span), one.state), (0, before(1).state.wrapping_add(GOLDEN)), "{form}: word 1");
                }
            }
            // `range_u32` shares the method: its full span never redraws, and is the word's top
            // half, even where its low half is zero.
            for word in [0, 1, 0xffff_ffff, 1 << 32, 0xdead_beef_0000_0000, u64::MAX] {
                let mut rng = before(word);
                assert_eq!(bounded(&mut rng, 1 << 32), word >> 32, "{form}: word {word:016x}");
                assert_eq!(rng.state, before(word).state.wrapping_add(GOLDEN));
                assert_eq!(before(word).range_u32(0, u32::MAX), (word >> 32) as u32);
            }
            // A zero span draws 0 from one word.
            let mut rng = before(7);
            assert_eq!((bounded(&mut rng, 0), rng.state), (0, before(7).state.wrapping_add(GOLDEN)), "{form}: zero span");
        }
    }

    #[test]
    fn floats_are_their_lattices_exactly() {
        // Every 24-bit field: `unit` is k·2⁻²⁴ in [0, 1) on every target's form, `signed` is
        // 2·unit − 1 in [-1, 1), and `range` scales the same `unit`.
        for k in 0..1u64 << 24 {
            let word = k << 40 | 0xff_ffff_ffff;
            let u = unit(word);
            assert_eq!(f64::from(u), k as f64 / 16_777_216.0);
            assert_eq!(unit_signed(word).to_bits(), u.to_bits(), "{k}");
            let s = before(word).signed();
            assert_eq!(s.to_bits(), (u * 2.0 - 1.0).to_bits(), "{k}");
            assert!((-1.0..1.0).contains(&s));
            assert_eq!(before(word).range(-3.0, 5.0).to_bits(), (-3.0 + 8.0 * u).to_bits());
            // The direction's height, k·2⁻²³ − 1, computed from the centred field.
            let z = direction_from_word(word)[2];
            assert_eq!(z.to_bits(), ((word >> 40) as f32 * (1.0 / 8_388_608.0) - 1.0).to_bits(), "{k}");
        }
        // A zero span gives low; rounding can land on high (1 + (1 − 2⁻²⁴) is 2 to nearest even).
        assert_eq!(before(u64::MAX).range(4.0, 4.0), 4.0);
        assert_eq!(before(u64::MAX).range(1.0, 2.0), 2.0);
        assert_eq!(before(0).range(5.0, -3.0), 5.0);
    }

    #[test]
    fn draws_are_pinned() {
        // A change here moves every seeded game: say so where it lands.
        let mut rng = Rng::seeded(0x5eed);
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for i in 0..100_000u32 {
            for v in [
                rng.below(i % 1000),
                rng.below(u32::MAX - i),
                rng.range_u32(i, 7),
                rng.unit().to_bits(),
                rng.signed().to_bits(),
                rng.range(-2.5, 7.0).to_bits(),
            ] {
                hash = (hash ^ u64::from(v)).wrapping_mul(0x100_0000_01b3);
            }
        }
        assert_eq!(hash ^ rng.state, 0xa42f_2af4_a720_1704, "{:#018x}", hash ^ rng.state);
    }

    #[test]
    fn forks_are_independent() {
        let rng = Rng::seeded(11);
        let (mut a, mut b) = (rng.fork(1), rng.fork(2));
        assert_ne!(a.next_u64(), b.next_u64());
        assert_eq!(rng, Rng::seeded(11));
    }

    #[test]
    fn directions_are_unit() {
        let mut rng = Rng::seeded(3);
        for _ in 0..100 {
            let d = rng.direction();
            assert!((d.iter().map(|v| v * v).sum::<f32>().sqrt() - 1.0).abs() < 1e-6);
        }
    }

    fn check_direction(bits: u64) {
        let got = direction_from_word(bits).map(f64::from);
        let z = (bits >> 40) as f64 / 8_388_608.0 - 1.0;
        let angle = (bits as u32) >> 8;
        let phi = (f64::from(angle) / 4_194_304.0 - 0.5) * std::f64::consts::FRAC_PI_2;
        let radius = ((1.0 - z) * (1.0 + z)).sqrt();
        let expected = [phi.cos() * radius, phi.sin() * radius, z];
        for k in 0..3 {
            assert!((got[k] - expected[k]).abs() < 2.5e-7, "{bits:016x}: {got:?} vs {expected:?}");
        }
        let norm2 = got.iter().map(|v| v * v).sum::<f64>();
        assert!((norm2 - 1.0).abs() < 4e-7, "{bits:016x}: squared norm {norm2}");
    }

    #[test]
    fn direction_map_covers_poles_quadrants_and_random_words() {
        for z in [0u64, 1, 2, 4095, 0x7f_ffff, 0x80_0000, 0x80_0001, 0xff_fffd, 0xff_fffe, 0xff_ffff] {
            for quadrant in 0..4u64 {
                for a in [0, 1, 0x1f_ffff, 0x20_0000, 0x20_0001, 0x3f_fffe, 0x3f_ffff] {
                    let bits = (z << 40) | (((quadrant << 22) | a) << 8);
                    check_direction(bits);
                    assert_eq!(direction_from_word(bits), direction_from_word(bits | 0x0000_00ff_0000_00ff));
                }
            }
        }
        let mut rng = Rng::seeded(0x3676);
        for _ in 0..200_000 {
            check_direction(rng.next_u64());
        }
    }

    #[test]
    fn direction_map_checks_every_azimuth() {
        // Every 24-bit angle at the equator: the largest possible polynomial error.
        for angle in 0..1u64 << 24 {
            check_direction((0x80_0000 << 40) | (angle << 8));
        }
    }

    #[test]
    fn directions_use_one_word_and_resume_from_saved_state() {
        for seed in [0, 1, 37, u64::MAX] {
            let mut rng = Rng::seeded(seed);
            let mut words = rng;
            for _ in 0..1024 {
                assert_eq!(rng.direction(), direction_from_word(words.next_u64()));
                assert_eq!(rng.state, words.state);
            }
            let mut resumed = rng;
            assert_eq!(rng.direction(), resumed.direction());
        }
    }

    #[test]
    fn directions_have_uniform_area_and_isotropic_moments() {
        // Equal-width height and azimuth bins have equal area. This is a deterministic
        // statistical screen, in addition to the map's area argument and numeric error test.
        const N: usize = 1 << 20;
        for seed in [3, 17, 0x5ae7, 0xffff_ffff_0000_0000] {
            let mut rng = Rng::seeded(seed);
            let mut bins = [0u32; 1024];
            let (mut mean, mut second, mut fourth) = ([0.0f64; 3], [0.0f64; 3], [0.0f64; 3]);
            for _ in 0..N {
                let d = rng.direction().map(f64::from);
                let z = (((d[2] + 1.0) * 16.0) as usize).min(31);
                let phi = d[1].atan2(d[0]).rem_euclid(std::f64::consts::TAU);
                let a = ((phi * (32.0 / std::f64::consts::TAU)) as usize).min(31);
                bins[z * 32 + a] += 1;
                for k in 0..3 {
                    mean[k] += d[k];
                    second[k] += d[k] * d[k];
                    fourth[k] += d[k].powi(4);
                }
            }
            let expected = N as f64 / bins.len() as f64;
            let chi2 = bins.iter().map(|&n| (f64::from(n) - expected).powi(2) / expected).sum::<f64>();
            assert!(chi2 < 1250.0, "seed {seed}: equal-area chi² {chi2}");
            for k in 0..3 {
                assert!((mean[k] / N as f64).abs() < 0.003, "seed {seed}, axis {k}: first moment");
                assert!((second[k] / N as f64 - 1.0 / 3.0).abs() < 0.003, "seed {seed}, axis {k}: second moment");
                assert!((fourth[k] / N as f64 - 0.2).abs() < 0.003, "seed {seed}, axis {k}: fourth moment");
            }
        }
    }
}
