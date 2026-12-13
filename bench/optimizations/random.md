# Random numbers

Write-up of `integra_math::random::Rng`'s draws: bounded integers (`below`, `range_u32`), floats
(`unit`, `signed`, `range`) and unit directions (`direction`), against rand 0.10.3 as Bevy 0.20.1
pins it (and Bevy's own `Dir3` sampling on it), three.js and PlayCanvas; and the generator's step
under LLVM's vectorizers, with the stateless hashes (`mix`, `unit`, `pair`, `keyed`).

## Scalar draws, and the direction re-audit (sub-paper-ukem, 2026-11-24)

### What changed

- **`below` and `range_u32` are exact.** They were Lemire's multiply-shift on the word's top 32
  bits without its rejection step, which the doc called "no modulo bias worth the name". It is
  biased wherever 2³² is not a multiple of the bound, and badly near the top: for a bound `n`
  between 2³¹ and 2³², `2³² − n` of its results come from two 32-bit words and the other
  `2n − 2³²` from one, so at `n = 3·2³⁰` a third of the results are twice as likely as the
  rest. They are now Lemire's nearly divisionless method (Lemire 2019) on the whole 64-bit
  word: the draw is the top 32 bits of the 96-bit `word·n`, and a word is redrawn only when the
  product's low 64 bits fall among the `2⁶⁴ mod n` biased ones, under one word in 2³² for any
  bound, so the division behind the threshold practically never runs and no bound can make the
  branch unpredictable.
  Natively that is one 64×64→128 multiply with the rare path inline; on wasm32, which has no wide
  multiply (LLVM calls `__multi3`), two 32×32 products and a coarser first test (the low part can
  be below the bound only when its top half is zero), with the rare path out of line taking the
  state by value. Native and WASM draw the same values (checksum `9bb3e00d6a786084` on both).
- **`signed`**: the same bits, one float operation fewer: `(k − 2²³)·2⁻²³` from the top 24 bits
  `k`, instead of `2·(k·2⁻²⁴) − 1`.
- **`unit` on wasm32**: the same bits through a signed 32-bit conversion, `(k − 2²³)·2⁻²⁴ + ½`.
  LLVM turns the unsigned conversion of `k` into `f32.convert_i64_u`, which has no SIMD128 form,
  so a loop LLVM vectorizes converts lane by lane; `f32x4.convert_i32x4_s` is one instruction.
  Natively the unsigned form stays (it is already one `cvtsi2ss`). `range` gets the same gain on
  wasm32 through `unit`; its formula is unchanged.
- **`direction`**: its height `z = k·2⁻²³ − 1` from the centred field, `(k − 2²³)·2⁻²³`: the same
  bits, one operation fewer and a signed conversion. The map is otherwise paddle-tx2e's.

Against the bar (tables below; medians in ns per draw, lone draw and batches of 32 and 4,096):

| Kernel | Native | WASM (V8) |
|---|---|---|
| `below`, `range_u32` | at or ahead of rand on every row: 0.81 to 0.83 alone (rand 0.81 to 5.07), 0.69 to 0.79 in batches (rand 0.76 to 4.77) | three to four times three.js and PlayCanvas; ahead of rand at large bounds, level on log-uniform ones, **behind rand's biased Canon on small bounds** (alone 1.64 to 1.68 against 1.48 to 1.52, batches 1.17 to 1.58 against 0.93 to 1.20) and behind the previous biased code alone (1.33 to 1.39) |
| `unit` | ties rand (the same arithmetic) | ahead of rand's `random::<f32>()` and of `Math.random`; behind rand's 23-bit construction in batches (1.04 against 0.95) |
| `signed` | ties or leads rand | leads rand, three.js and PlayCanvas |
| `range` | leads rand's `random_range` alone (1.04 to 1.18 against 1.43 to 1.54); **behind rand's prepared `Uniform` alone (by up to 0.14) and rand in batches (by 0.01 to 0.03)**, 24 bits against 23 | three to four times three.js and PlayCanvas; **behind rand in batches by 0.07 to 0.15**, 24 bits against 23 |
| `direction` | 2.19 to 2.81 against Bevy's 10.8 to 14.8 | 3.03 to 4.34 against three.js's 28.0 to 29.8 |

The rows in bold lose to a cheaper contract (Canon's bias; 23 bits, a distribution built ahead,
empty and reversed ranges refused); no candidate that keeps integra's contract wins them without
losing another row, so they stay under *Below the bar*. rand on its own Xoshiro256++ leads every
native float batch (0.63 to 0.81): another generator, and *An open lead* explains most of it.

**Drawn sequences.** Only `below` and `range_u32` change, and rarely. Write the word's halves as
`hi`, `lo` and `hi·n = q·2³² + r`: the old draw is `q`, the new one `q + 1` exactly when
`r + ⌊lo·n/2³²⌋ ≥ 2³²`, about `(n − 1)/2³³` of draws (one in 8.6 million for a bound of 1,000,
one in 4.3 billion for a bound of 3); a redraw adds under `n/2⁶⁴`. A game seeded before this change
replays the same until its first such draw. `unit`, `signed`, `range` and `direction` are bit for
bit what they were on both targets (`floats_are_their_lattices_exactly` checks every 24-bit field).
Digests: `random::tests::draws_are_pinned` is new and pins the scalar draws. To find game digests
that moved, the bounded draw was instrumented to panic on any draw whose value differed from the
old formula, and the tests of the engine crates that call it were run: kernel, protocol, client,
settlement, structures, terrain, props, audio, matter, detail and the game's architecture, 294
tests; none drew a changed value. The game's rules crate was run without instrumentation (see
*Checks*).

### Method

The arenas are `bench/src/bin/random_scalar.rs` (with `random_scalar/common.rs` and
`random_scalar/wasm.rs`) and `bench/js/random_scalar.mjs`, and the re-audited
`bench/src/bin/random_direction.rs` (`random_direction/kernels.rs`, `random_direction/wasm.rs`)
and `bench/js/random_direction.mjs`. Native builds in a throwaway arena under `/tmp` whose
`Cargo.toml` points at the bench sources with `rand = "=0.10.3"` and `bevy_math = "=0.20.1"`
(features `std`, `rand`) and `[profile.dev] opt-level = 3`; WASM is each `wasm.rs` built
standalone with `rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C
opt-level=3 -C target-feature=+simd128` and run by its node runner. Every verdict table was taken
under `quiet --pin 2` on the Core Ultra 9 275HX, Rust 1.100.0, Node 24.22.1, three.js
`b529cbbda2`, PlayCanvas `9b2191916`. Medians ± MAD in ns per draw of 15 interleaved samples
(A B C, B C A, …) of at least 10 ms each; native times thread CPU time, V8 monotonic wall time.

**One word source.** The fair comparison for a bounded draw or a float construction is the step
from a word to the result, so every engine except the `*_small` and JavaScript rows draws its
words from production SplitMix64. rand runs on it through an adapter (`rand::TryRng` over
`Rng`, `next_u32` a word's top half): `rand` is `random_range(0..n)` / `random::<f32>()` /
`random_range(low..high)`, rand's own API; `rand_uniform` builds `Uniform::new(0, n)` per draw,
`rand_prepared` builds it once outside the timing (rand's exact path, Lemire on 32 bits with the
threshold precomputed). `rand_port` is rand's algorithm on the same words, checked against the
real API's outputs and words consumed bit for bit before timing (100,000 draws per bound and per
float case), so the WASM arena, which cannot link rand, runs exactly what rand runs. The full-API
rows use each engine's own generator, with that caveat: `rand_small` is rand on its `SmallRng`
(Xoshiro256++), and three.js and PlayCanvas run on `Math.random` (V8's xorshift128+), through
`MathUtils.randInt`, `randFloat`, `seededRandom` and `math.random` themselves, each in a loop of
its own so V8 inlines it, storing into typed arrays as a page would.

**One draw and batches.** A one-draw row is a single call with the state loaded from and stored
to memory around it (as `kernel::Random` keeps it in the world), a batch of 32 or 4,096 keeps the
state in a local. A fixed bound is read once per batch.

**Workloads.** Bounds: `tiny` 3; `above_2^16` 2¹⁶ + 1; `above_2^31` 2³¹ + 1, the bound whose
32-bit rejection zone is the largest (nearly half the words); `near_2^32` 2³² − 1; `small_mixed`
a bound per draw in 1..=1,000 (list lengths); `wide_mixed` a bound per draw log-uniform over
1..2³². Floats: `unit`, `signed`, and `range` over `[2, 5)`, `[−7.5, −0.25)`, a zero span
`[4, 4)`, a reversed span `5 → −3` and `[−10³⁸, 10³⁸)` (rand refuses the zero and reversed spans).

**Agreement.** Before timing every engine's outputs are checked: every draw inside its interval
and, for a full batch, its mean within six standard errors of the interval's middle. The exact
candidates must draw production's values word for word (`verify_exact`, 20,000 draws for each of
311 bounds), the rand ports rand's own. Production's exactness is proved in `random.rs`'s tests:
`bounded_draws_are_exactly_uniform_at_reduced_width` runs the same steps at 16-bit words and
counts every word for every span up to 2⁸ and six wider ones (each result from exactly
⌊2¹⁶/n⌋ words, `2¹⁶ mod n` redrawn); `bounded_draws_follow_their_definition` checks a million
draws over 12 bounds, both the native and the wasm32 form, against a 128-bit oracle, and the
halves against the full product; `biased_words_are_redrawn` builds, by inverting SplitMix's
scrambler, the exact words on either side of each bound's threshold, word 1 (which wasm32's
coarse test sends down the rare path to be kept), the full span's words with a zero low half and
the zero span, for both forms.

### Bounded integers

Candidates on the same words. `previous`: production before (biased). `lemire32`: Lemire on the
top 32 bits, exact, rejecting `2³² mod n` of the words. `lemire64`: production's native form;
`lemire64_escaping`: the same with the rare path out of line through `&mut Rng`, the first exact
form tried; `lemire64_floor`: only the division out of line; `lemire64_halves`,
`lemire64_halves_inline`, `lemire64_halves_floor`: wasm32's two-product form with the rare path
by value out of line (production's wasm32 form), inline, or only its division out of line;
`lemire64_top`: the top half's 32×32 product first, the full product only where it could carry
(one multiply on the usual path, a branch nobody can predict for bounds near 2³¹ and above);
`canon64`: the 64-bit multiply-high alone (Canon's distribution in one word, biased below
`n/2⁶⁴`); `bitmask`: the fewest top bits covering `n`, redrawn until below it (O'Neill 2018,
Apple's `arc4random_uniform`); `modulo`: a threshold and `%` (OpenBSD's `arc4random_uniform`,
Java's `nextInt`); `float_floor`: three.js's `randInt` and PlayCanvas's `Math.floor(random(0, n))`
on V8's 52-bit double from the same word; `rand_port`: rand's `random_range`, Canon's method on two
32-bit words (biased: a result is one off when both words' products land in the carry zone).

Native, `quiet --pin 2` (before: 3.8 of 16 cores busy, load 6.0; pinned to cores 9 and 13;
everything else kept 3.1 cores busy while it ran; 125 s):

| case | n | integra | previous | rand | rand_uniform | rand_prepared | rand_small |
|---|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 0.82 ± 0.01 | 1.03 ± 0.04 | **0.81 ± 0.01** | 1.30 ± 0.03 | 0.82 ± 0.02 | 1.39 ± 0.08 |
| tiny | 32 | **0.70 ± 0.02** | 0.83 ± 0.01 | 0.77 ± 0.02 | 0.77 ± 0.02 | 0.75 ± 0.01 | 0.81 ± 0.02 |
| tiny | 4096 | **0.75 ± 0.02** | 0.83 ± 0.01 | 0.78 ± 0.02 | 0.76 ± 0.01 | 0.77 ± 0.02 | 0.82 ± 0.02 |
| above_2^16 | 1 | **0.82 ± 0.01** | 1.01 ± 0.06 | 0.82 ± 0.02 | 1.32 ± 0.02 | 0.83 ± 0.01 | 1.63 ± 0.03 |
| above_2^16 | 32 | **0.79 ± 0.03** | 0.91 ± 0.07 | 0.86 ± 0.05 | 0.89 ± 0.04 | 0.83 ± 0.08 | 0.90 ± 0.05 |
| above_2^16 | 4096 | **0.72 ± 0.01** | 0.83 ± 0.01 | 0.76 ± 0.02 | 0.75 ± 0.02 | 0.75 ± 0.03 | 0.81 ± 0.01 |
| above_2^31 | 1 | **0.83 ± 0.02** | 1.07 ± 0.04 | 5.07 ± 0.06 | 9.04 ± 0.09 | 8.61 ± 0.13 | 4.17 ± 0.04 |
| above_2^31 | 32 | **0.70 ± 0.01** | 0.83 ± 0.02 | 4.77 ± 0.06 | 8.46 ± 0.12 | 8.43 ± 0.15 | 3.76 ± 0.08 |
| above_2^31 | 4096 | **0.73 ± 0.01** | 0.82 ± 0.01 | 4.68 ± 0.04 | 8.31 ± 0.11 | 8.34 ± 0.07 | 3.56 ± 0.06 |
| near_2^32 | 1 | **0.81 ± 0.01** | 1.00 ± 0.05 | 1.57 ± 0.02 | 1.30 ± 0.03 | 0.83 ± 0.01 | 1.98 ± 0.03 |
| near_2^32 | 32 | **0.69 ± 0.01** | 0.82 ± 0.01 | 1.50 ± 0.01 | 0.74 ± 0.01 | 0.74 ± 0.01 | 1.64 ± 0.01 |
| near_2^32 | 4096 | **0.72 ± 0.01** | 0.82 ± 0.01 | 1.50 ± 0.01 | 0.73 ± 0.00 | 0.73 ± 0.01 | 1.62 ± 0.00 |
| small_mixed | 1 | **0.81 ± 0.01** | 0.94 ± 0.07 | 0.82 ± 0.01 | 1.31 ± 0.02 | 1.31 ± 0.02 | 1.38 ± 0.04 |
| small_mixed | 32 | **0.71 ± 0.02** | 0.88 ± 0.02 | 0.81 ± 0.02 | 1.32 ± 0.02 | 1.33 ± 0.03 | 0.82 ± 0.02 |
| small_mixed | 4096 | **0.69 ± 0.01** | 0.86 ± 0.01 | 0.81 ± 0.02 | 1.32 ± 0.03 | 1.32 ± 0.02 | 0.81 ± 0.01 |
| wide_mixed | 1 | **0.81 ± 0.01** | 1.04 ± 0.06 | 0.82 ± 0.02 | 1.31 ± 0.03 | 1.31 ± 0.02 | 1.39 ± 0.06 |
| wide_mixed | 32 | **0.69 ± 0.01** | 0.86 ± 0.01 | 1.03 ± 0.01 | 1.44 ± 0.01 | 1.44 ± 0.02 | 0.98 ± 0.01 |
| wide_mixed | 4096 | **0.70 ± 0.02** | 0.87 ± 0.01 | 1.20 ± 0.03 | 1.53 ± 0.04 | 1.55 ± 0.05 | 1.11 ± 0.02 |

Production never trails here. A lone draw takes 0.81 to 0.83 ns, level with rand's
`random_range` on small bounds (0.81 to 0.82) and far ahead of it at 2³¹ + 1 (5.07) and near
2³² (1.57), where Canon's second word is drawn about half the time and the branch cannot be
predicted. Batches take 0.69 to 0.79 against rand's 0.76 to 0.86 on small bounds (1.0 to 4.8 on
large or mixed ones) and the previous biased code's 0.82 to 0.91. rand's exact path (`Uniform`,
built once or per draw) rejects up to half the words at 2³¹ + 1: 8.3 to 9.0 ns. rand on its own
Xoshiro256++ is slower on every row.

The candidates, same run:

| case | n | integra | lemire32 | lemire64_escaping | lemire64_floor | lemire64_halves | lemire64_top | canon64 | bitmask | modulo | float_floor |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 0.82 ± 0.01 | 0.82 ± 0.01 | 1.01 ± 0.09 | **0.82 ± 0.01** | 1.15 ± 0.01 | 1.10 ± 0.04 | 1.05 ± 0.04 | 3.58 ± 0.05 | 2.46 ± 0.02 | 1.20 ± 0.04 |
| tiny | 32 | 0.70 ± 0.02 | 0.77 ± 0.02 | **0.70 ± 0.02** | 0.71 ± 0.03 | 1.03 ± 0.02 | 0.82 ± 0.02 | 0.98 ± 0.05 | 3.48 ± 0.12 | 1.36 ± 0.04 | 0.84 ± 0.03 |
| tiny | 4096 | 0.75 ± 0.02 | 0.77 ± 0.02 | 0.72 ± 0.02 | **0.71 ± 0.03** | 1.03 ± 0.03 | 0.83 ± 0.03 | 0.96 ± 0.04 | 3.27 ± 0.12 | 1.33 ± 0.05 | 0.84 ± 0.04 |
| above_2^16 | 1 | **0.82 ± 0.01** | 0.82 ± 0.02 | 1.02 ± 0.05 | 0.86 ± 0.02 | 1.20 ± 0.04 | 1.37 ± 0.02 | 1.07 ± 0.03 | 8.34 ± 0.14 | 2.47 ± 0.02 | 1.23 ± 0.07 |
| above_2^16 | 32 | 0.79 ± 0.03 | 0.85 ± 0.06 | **0.75 ± 0.07** | 0.81 ± 0.04 | 1.19 ± 0.11 | 0.91 ± 0.05 | 1.07 ± 0.07 | 8.92 ± 0.62 | 1.42 ± 0.05 | 0.95 ± 0.06 |
| above_2^16 | 4096 | 0.72 ± 0.01 | 0.75 ± 0.02 | 0.69 ± 0.01 | **0.69 ± 0.01** | 0.99 ± 0.01 | 0.80 ± 0.01 | 0.92 ± 0.02 | 7.85 ± 0.20 | 1.29 ± 0.02 | 0.81 ± 0.02 |
| above_2^31 | 1 | 0.83 ± 0.02 | 9.18 ± 0.18 | 1.02 ± 0.04 | **0.83 ± 0.01** | 1.13 ± 0.07 | 5.89 ± 0.17 | 1.09 ± 0.06 | 8.49 ± 0.22 | 9.40 ± 0.29 | 1.22 ± 0.05 |
| above_2^31 | 32 | 0.70 ± 0.01 | 8.49 ± 0.08 | **0.68 ± 0.01** | 0.69 ± 0.01 | 1.02 ± 0.02 | 5.21 ± 0.05 | 0.92 ± 0.02 | 7.92 ± 0.06 | 7.91 ± 0.10 | 0.80 ± 0.01 |
| above_2^31 | 4096 | 0.73 ± 0.01 | 8.39 ± 0.12 | 0.68 ± 0.00 | **0.68 ± 0.01** | 0.98 ± 0.01 | 5.04 ± 0.07 | 0.91 ± 0.01 | 7.70 ± 0.05 | 7.68 ± 0.07 | 0.80 ± 0.01 |
| near_2^32 | 1 | **0.81 ± 0.01** | 1.31 ± 0.01 | 0.95 ± 0.02 | 0.81 ± 0.01 | 1.11 ± 0.03 | 1.41 ± 0.03 | 1.04 ± 0.04 | 0.93 ± 0.01 | 2.46 ± 0.02 | 1.19 ± 0.03 |
| near_2^32 | 32 | 0.69 ± 0.01 | 1.29 ± 0.01 | **0.67 ± 0.01** | 0.68 ± 0.01 | 1.01 ± 0.01 | 1.20 ± 0.01 | 0.91 ± 0.01 | 0.73 ± 0.02 | 1.31 ± 0.02 | 0.79 ± 0.01 |
| near_2^32 | 4096 | 0.72 ± 0.01 | 1.31 ± 0.02 | 0.68 ± 0.00 | 0.69 ± 0.01 | 0.99 ± 0.01 | 1.03 ± 0.01 | 0.91 ± 0.01 | **0.64 ± 0.01** | 1.28 ± 0.01 | 0.80 ± 0.01 |
| small_mixed | 1 | **0.81 ± 0.01** | 0.82 ± 0.01 | 0.97 ± 0.04 | 0.83 ± 0.01 | 1.10 ± 0.03 | 1.10 ± 0.07 | 1.01 ± 0.06 | 6.90 ± 0.14 | 2.47 ± 0.02 | 1.17 ± 0.01 |
| small_mixed | 32 | **0.71 ± 0.02** | 0.78 ± 0.01 | 0.72 ± 0.02 | 0.78 ± 0.03 | 1.00 ± 0.02 | 0.83 ± 0.03 | 0.94 ± 0.03 | 3.48 ± 0.11 | 2.52 ± 0.04 | 1.58 ± 0.03 |
| small_mixed | 4096 | **0.69 ± 0.01** | 0.79 ± 0.01 | 0.72 ± 0.01 | 0.77 ± 0.01 | 0.97 ± 0.01 | 0.82 ± 0.02 | 0.92 ± 0.02 | 3.82 ± 0.10 | 2.48 ± 0.05 | 1.55 ± 0.04 |
| wide_mixed | 1 | **0.81 ± 0.01** | 0.84 ± 0.02 | 0.98 ± 0.06 | 0.82 ± 0.01 | 1.15 ± 0.05 | 1.16 ± 0.09 | 1.00 ± 0.05 | 5.69 ± 0.05 | 2.48 ± 0.04 | 1.18 ± 0.07 |
| wide_mixed | 32 | **0.69 ± 0.01** | 1.09 ± 0.01 | 0.70 ± 0.01 | 0.76 ± 0.01 | 0.98 ± 0.01 | 1.06 ± 0.01 | 0.92 ± 0.01 | 3.98 ± 0.04 | 2.51 ± 0.02 | 1.54 ± 0.01 |
| wide_mixed | 4096 | **0.70 ± 0.02** | 1.42 ± 0.03 | 0.72 ± 0.01 | 0.78 ± 0.02 | 1.00 ± 0.03 | 1.25 ± 0.04 | 0.94 ± 0.03 | 3.84 ± 0.10 | 2.67 ± 0.07 | 1.58 ± 0.05 |

The one structural finding natively: any call on the rare path, even to a `#[cold]` function
that never runs, costs a lone draw about a sixth (`lemire64_escaping` 0.95 to 1.02 ns, and the
by-value form 0.97 to 1.09 in the unquiet runs, against 0.81 inline), so the native form keeps
the whole rare path inline; its division sits behind a branch taken by under one word in 2³².

WASM (V8), `quiet --pin 2` (it waited ten minutes for 12 idle cores and then started with 0.2 of
16 cores busy, load 18.9; pinned to cores 14 and 15; everything else kept 4.2 cores busy while
it ran; 114 s):

| case | n | integra | previous | rand_port | lemire32 | lemire64_escaping | lemire64 | lemire64_halves_inline | lemire64_top | canon64 | float_floor | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 1.68 ± 0.04 | **1.38 ± 0.02** | 1.52 ± 0.03 | 1.44 ± 0.02 | 1.80 ± 0.02 | 1.70 ± 0.02 | 1.59 ± 0.01 | 1.63 ± 0.01 | 1.45 ± 0.03 | 1.80 ± 0.02 | 5.82 ± 0.22 | 4.50 ± 0.12 |
| tiny | 32 | 1.31 ± 0.01 | 1.26 ± 0.02 | **1.10 ± 0.02** | 1.45 ± 0.01 | 1.41 ± 0.02 | 1.73 ± 0.02 | 1.57 ± 0.01 | 1.16 ± 0.01 | 1.74 ± 0.02 | 1.95 ± 0.03 | 5.08 ± 0.15 | 4.18 ± 0.10 |
| tiny | 4096 | 1.17 ± 0.01 | 1.24 ± 0.01 | **0.93 ± 0.01** | 1.33 ± 0.01 | 1.26 ± 0.01 | 1.56 ± 0.02 | 1.44 ± 0.01 | 0.98 ± 0.01 | 1.72 ± 0.01 | 1.89 ± 0.02 | 4.03 ± 0.06 | 3.92 ± 0.06 |
| above_2^16 | 1 | 1.67 ± 0.06 | **1.37 ± 0.02** | 1.48 ± 0.02 | 1.44 ± 0.04 | 1.81 ± 0.04 | 1.71 ± 0.04 | 1.57 ± 0.03 | 1.56 ± 0.04 | 1.44 ± 0.03 | 1.82 ± 0.03 | 4.93 ± 0.26 | 4.55 ± 0.10 |
| above_2^16 | 32 | 1.33 ± 0.03 | 1.30 ± 0.02 | **1.11 ± 0.02** | 1.45 ± 0.01 | 1.41 ± 0.02 | 1.71 ± 0.01 | 1.61 ± 0.03 | 1.16 ± 0.02 | 1.73 ± 0.02 | 1.95 ± 0.04 | 4.41 ± 0.06 | 4.24 ± 0.15 |
| above_2^16 | 4096 | 1.18 ± 0.03 | 1.31 ± 0.05 | **0.93 ± 0.01** | 1.33 ± 0.02 | 1.29 ± 0.03 | 1.57 ± 0.04 | 1.48 ± 0.04 | 1.00 ± 0.03 | 1.72 ± 0.03 | 1.97 ± 0.04 | 4.08 ± 0.06 | 3.95 ± 0.07 |
| above_2^31 | 1 | 1.73 ± 0.08 | **1.35 ± 0.04** | 7.03 ± 0.07 | 11.47 ± 0.50 | 1.89 ± 0.10 | 1.76 ± 0.06 | 1.61 ± 0.04 | 8.08 ± 0.17 | 1.44 ± 0.03 | 1.90 ± 0.06 | 5.25 ± 0.31 | 4.60 ± 0.10 |
| above_2^31 | 32 | 1.35 ± 0.05 | **1.27 ± 0.02** | 5.25 ± 0.09 | 10.44 ± 0.26 | 1.45 ± 0.06 | 1.74 ± 0.03 | 1.62 ± 0.04 | 6.29 ± 0.21 | 1.78 ± 0.06 | 1.97 ± 0.07 | 4.44 ± 0.12 | 4.32 ± 0.20 |
| above_2^31 | 4096 | **1.19 ± 0.02** | 1.26 ± 0.03 | 5.02 ± 0.12 | 10.29 ± 0.29 | 1.27 ± 0.04 | 1.59 ± 0.05 | 1.45 ± 0.04 | 6.19 ± 0.27 | 1.75 ± 0.03 | 1.94 ± 0.04 | 4.18 ± 0.14 | 3.90 ± 0.10 |
| near_2^32 | 1 | 1.68 ± 0.03 | **1.39 ± 0.03** | 2.44 ± 0.06 | 1.67 ± 0.01 | 1.79 ± 0.02 | 1.71 ± 0.02 | 1.61 ± 0.05 | 2.82 ± 0.04 | 1.44 ± 0.03 | 9.36 ± 0.13 | 4.60 ± 0.07 | 4.53 ± 0.13 |
| near_2^32 | 32 | 1.33 ± 0.03 | **1.26 ± 0.03** | 1.90 ± 0.09 | 1.63 ± 0.03 | 1.42 ± 0.02 | 1.79 ± 0.03 | 1.61 ± 0.04 | 2.40 ± 0.04 | 1.78 ± 0.03 | 8.80 ± 0.24 | 4.28 ± 0.09 | 4.14 ± 0.07 |
| near_2^32 | 4096 | **1.19 ± 0.03** | 1.25 ± 0.03 | 1.82 ± 0.06 | 1.46 ± 0.01 | 1.27 ± 0.02 | 1.56 ± 0.03 | 1.45 ± 0.02 | 2.18 ± 0.04 | 1.75 ± 0.03 | 8.61 ± 0.15 | 3.96 ± 0.07 | 3.91 ± 0.15 |
| small_mixed | 1 | 1.64 ± 0.03 | **1.37 ± 0.02** | 1.48 ± 0.02 | 1.41 ± 0.01 | 1.78 ± 0.01 | 1.70 ± 0.03 | 1.57 ± 0.02 | 1.54 ± 0.02 | 1.43 ± 0.01 | 1.78 ± 0.01 | 4.63 ± 0.08 | 4.66 ± 0.09 |
| small_mixed | 32 | 1.58 ± 0.03 | 1.28 ± 0.02 | **1.20 ± 0.03** | 1.49 ± 0.02 | 1.52 ± 0.04 | 1.70 ± 0.04 | 1.60 ± 0.03 | 1.52 ± 0.03 | 1.77 ± 0.03 | 2.00 ± 0.04 | 4.66 ± 0.11 | 4.54 ± 0.09 |
| small_mixed | 4096 | 1.47 ± 0.04 | 1.31 ± 0.04 | **1.00 ± 0.02** | 1.41 ± 0.03 | 1.39 ± 0.04 | 1.56 ± 0.02 | 1.47 ± 0.04 | 1.43 ± 0.02 | 1.77 ± 0.04 | 1.99 ± 0.04 | 4.72 ± 0.28 | 4.43 ± 0.13 |
| wide_mixed | 1 | 2.18 ± 0.13 | **1.33 ± 0.08** | 2.13 ± 0.09 | 1.72 ± 0.09 | 2.35 ± 0.20 | 2.13 ± 0.16 | 1.81 ± 0.10 | 2.18 ± 0.09 | 1.57 ± 0.06 | 2.04 ± 0.07 | 6.27 ± 0.60 | 5.94 ± 0.71 |
| wide_mixed | 32 | 1.72 ± 0.09 | **1.38 ± 0.08** | 1.67 ± 0.06 | 1.88 ± 0.02 | 1.67 ± 0.06 | 1.79 ± 0.07 | 1.69 ± 0.08 | 2.02 ± 0.09 | 1.93 ± 0.10 | 2.12 ± 0.09 | 5.03 ± 0.23 | 4.78 ± 0.20 |
| wide_mixed | 4096 | 1.52 ± 0.12 | **1.27 ± 0.04** | 1.57 ± 0.08 | 2.14 ± 0.07 | 1.41 ± 0.06 | 1.59 ± 0.09 | 1.44 ± 0.03 | 2.01 ± 0.07 | 1.76 ± 0.03 | 2.25 ± 0.12 | 5.51 ± 0.26 | 4.45 ± 0.23 |

Against three.js `randInt` and PlayCanvas `Math.floor(math.random(0, n))` on `Math.random`
(3.9 to 6.3 ns) production is three to four times faster on every row. Against rand's own
algorithm on the same words (`rand_port`) it wins wherever the bound is large (1.19 to 1.73 ns
at 2³¹ + 1 against 5.0 to 7.0; 1.19 to 1.68 near 2³² against 1.82 to 2.44), ties the
log-uniform mixed bounds (1.52 to 2.18 against 1.57 to 2.13) and loses the small bounds: a lone
draw 1.64 to 1.68 against 1.48 to 1.52, batches 1.17 to 1.58 against 0.93 to 1.20. That is the
price of exactness without a wide multiply: rand's Canon draws from one 32×32 product and is
biased, production needs both halves of the 96-bit product. rand at the same guarantee (its exact
`Uniform`'s arithmetic, `lemire32`) takes 1.41 to 1.44 ns alone, 1.33 to 1.49 in batches and
10.3 to 11.5 at 2³¹ + 1. The previous biased code was faster alone (1.33 to 1.39) and in
mixed-bound batches (1.27 to 1.38); production is faster than it in fixed-bound batches of 4,096
(1.17 to 1.19 against 1.24 to 1.31), where LLVM vectorizes the previous code. Of the exact forms,
production's is the fastest in batches; `lemire64_halves_inline` saves 0.07 to 0.37 ns on a lone
draw and loses up to 0.3 in fixed-bound batches; `lemire64_top` (one product on the usual path)
wins the small-bound batches (0.98 to 1.16) and loses 5 to 6 ns at 2³¹ + 1. These rows stay under
*Below the bar*.

### Floats

The contract: `unit` is `k·2⁻²⁴` for the word's top 24 bits `k`, every value of that lattice in
`[0, 1)` equally likely and exact in `f32`; `signed` is `2·unit − 1` in `[−1, 1)`; `range` is
`low + (high − low)·unit` in either order, `low` for a zero span, and rounding can reach `high`.
rand's `random::<f32>()` is the same arithmetic (`(next_u32 >> 8)·2⁻²⁴`, checked bit for bit
through the adapter); its `random_range` for floats puts 23 bits under a fixed exponent
(`[1, 2)` minus 1, then `·scale + low`), refuses empty and reversed ranges and panics on a
non-finite span: a cheaper contract, half the lattice. three.js `randFloat` and PlayCanvas
`random` compute `low + Math.random()·(high − low)` in doubles (52 bits, rounded once more to
`f32` where it is stored). Candidates: `exponent23` (rand's 23-bit construction), `v8_double`
(V8's `ToDouble`: 52 bits under the exponent of 1, minus 1), `magic_unit` (the 24 bits under 2⁵²'s
exponent, minus 2⁵²: exact), `scaled` (`low + (span·2⁻²⁴)·k`: the same real product as
`span·(k·2⁻²⁴)` and so the same rounding wherever `span·2⁻²⁴` is exact, guarded for spans under
2⁻¹⁰²), `scaled_unguarded` (without the guard: wrong for those spans), and the ports of three.js,
PlayCanvas and rand on the same words. Downey (2007) draws every float of `[0, 1)` with its
proper probability by choosing the exponent from a run of zero bits; Goualard (2020, 2022) shows
what dividing or multiplying an integer by 2ᵏ does and does not reach, and how `a + (b − a)·u`
loses uniformity and can leave `[a, b)`. A Downey-style `unit` would change every float draw and
cost a leading-zero count and sometimes a second word; it is not this contract (24-bit lattice,
bit-identical across targets) and was not timed.

Native, same run:

| case | n | integra | previous | rand | rand_small | exponent23 | magic_unit | v8_double |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| unit | 1 | 0.96 ± 0.03 | 1.04 ± 0.07 | 0.96 ± 0.06 | 1.33 ± 0.04 | **0.95 ± 0.03** | 1.05 ± 0.06 | 1.09 ± 0.07 |
| unit | 32 | 0.74 ± 0.00 | 0.74 ± 0.01 | 0.74 ± 0.00 | **0.63 ± 0.00** | 0.71 ± 0.01 | 0.84 ± 0.01 | 0.90 ± 0.00 |
| unit | 4096 | 0.74 ± 0.01 | 0.74 ± 0.01 | 0.74 ± 0.01 | **0.64 ± 0.01** | 0.71 ± 0.01 | 0.84 ± 0.01 | 0.90 ± 0.01 |

| case | n | integra | previous | rand | rand_prepared | rand_small | three_port | playcanvas_port |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| signed | 1 | **0.98 ± 0.06** | 1.06 ± 0.07 | 1.06 ± 0.07 | 0.99 ± 0.04 | 1.47 ± 0.05 | 1.03 ± 0.04 | 1.04 ± 0.04 |
| signed | 32 | 0.76 ± 0.02 | 0.80 ± 0.02 | 0.78 ± 0.01 | 0.77 ± 0.02 | **0.70 ± 0.03** | 1.02 ± 0.02 | 1.03 ± 0.02 |
| signed | 4096 | 0.79 ± 0.03 | 0.81 ± 0.04 | 0.79 ± 0.04 | 0.78 ± 0.02 | **0.69 ± 0.03** | 1.03 ± 0.04 | 1.04 ± 0.03 |

| case | n | integra | previous | rand | rand_prepared | rand_small | scaled | scaled_unguarded | three_port | playcanvas_port |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| range | 1 | 1.17 ± 0.19 | 1.15 ± 0.10 | 1.49 ± 0.08 | 1.03 ± 0.05 | 1.65 ± 0.06 | 1.34 ± 0.03 | 1.13 ± 0.09 | 1.05 ± 0.08 | **1.01 ± 0.08** |
| range | 32 | 0.80 ± 0.01 | 0.79 ± 0.01 | 0.79 ± 0.01 | 0.77 ± 0.01 | **0.70 ± 0.01** | 0.77 ± 0.02 | 0.76 ± 0.01 | 1.01 ± 0.01 | 1.02 ± 0.02 |
| range | 4096 | 0.81 ± 0.01 | 0.81 ± 0.03 | 0.78 ± 0.02 | 0.79 ± 0.03 | **0.73 ± 0.04** | 0.76 ± 0.02 | 0.78 ± 0.03 | 1.00 ± 0.02 | 1.01 ± 0.03 |
| range_negative | 1 | 1.04 ± 0.04 | 1.14 ± 0.04 | 1.43 ± 0.05 | 1.02 ± 0.02 | 1.69 ± 0.05 | 1.31 ± 0.05 | 1.06 ± 0.03 | **0.99 ± 0.05** | 0.99 ± 0.01 |
| range_negative | 32 | 0.87 ± 0.05 | 0.92 ± 0.05 | 0.88 ± 0.06 | 0.84 ± 0.03 | **0.81 ± 0.02** | 0.87 ± 0.07 | 0.86 ± 0.05 | 1.12 ± 0.04 | 1.10 ± 0.05 |
| range_negative | 4096 | 0.86 ± 0.05 | 0.87 ± 0.04 | 0.85 ± 0.04 | 0.85 ± 0.05 | **0.75 ± 0.03** | 0.82 ± 0.03 | 0.80 ± 0.03 | 1.09 ± 0.04 | 1.06 ± 0.03 |
| range_zero | 1 | 1.13 ± 0.03 | 1.27 ± 0.10 | — | — | — | 1.40 ± 0.03 | 1.09 ± 0.03 | **1.06 ± 0.05** | 1.12 ± 0.04 |
| range_zero | 32 | 0.90 ± 0.06 | 0.90 ± 0.07 | — | — | — | 0.93 ± 0.07 | **0.87 ± 0.05** | 1.10 ± 0.09 | 1.16 ± 0.06 |
| range_zero | 4096 | 0.83 ± 0.03 | 0.83 ± 0.04 | — | — | — | 0.85 ± 0.03 | **0.80 ± 0.03** | 1.06 ± 0.03 | 1.05 ± 0.02 |
| range_reversed | 1 | 1.11 ± 0.05 | 1.20 ± 0.03 | — | — | — | 1.35 ± 0.06 | 1.11 ± 0.03 | 1.11 ± 0.07 | **1.09 ± 0.04** |
| range_reversed | 32 | 0.87 ± 0.03 | 0.84 ± 0.03 | — | — | — | 0.88 ± 0.05 | **0.82 ± 0.03** | 1.08 ± 0.03 | 1.08 ± 0.04 |
| range_reversed | 4096 | 0.84 ± 0.03 | 0.86 ± 0.04 | — | — | — | **0.83 ± 0.05** | 0.83 ± 0.06 | 1.07 ± 0.04 | 1.06 ± 0.03 |
| range_huge | 1 | 1.18 ± 0.04 | 1.30 ± 0.07 | 1.54 ± 0.07 | 1.11 ± 0.09 | 1.77 ± 0.06 | 1.36 ± 0.02 | 1.12 ± 0.11 | 1.08 ± 0.08 | **1.05 ± 0.03** |
| range_huge | 32 | 0.82 ± 0.03 | 0.82 ± 0.03 | 0.82 ± 0.03 | 0.79 ± 0.02 | **0.75 ± 0.02** | 0.81 ± 0.04 | 0.78 ± 0.02 | 1.05 ± 0.03 | 1.04 ± 0.03 |
| range_huge | 4096 | 0.80 ± 0.03 | 0.81 ± 0.05 | 0.78 ± 0.03 | 0.77 ± 0.03 | **0.73 ± 0.04** | 0.78 ± 0.03 | 0.79 ± 0.03 | 1.05 ± 0.06 | 1.02 ± 0.01 |

`unit` is rand's `random::<f32>()` arithmetic and ties it (0.74 ns in batches, 0.96 alone).
`signed` takes 0.76 to 0.98 against rand's 0.78 to 1.06 and the previous 0.80 to 1.06. `range`
alone takes 1.04 to 1.18 against rand's `random_range` at 1.43 to 1.54, but trails rand's
prepared `Uniform` (1.02 to 1.11: the span computed ahead, 23 bits); in batches it trails rand by
0.01 to 0.03 ns (0.80 to 0.87 against 0.77 to 0.88), the cost of a 24-bit lattice: rand's 23
bits need no conversion, production's 24 need one, and folding the 2⁻²⁴ into the span
(`scaled`, bit-identical) wins those batches back but costs every lone draw a fifth. At the
same guarantee rand is production: `low + (high − low)·random::<f32>()` is the same arithmetic.
rand on Xoshiro256++ wins every batch (0.63 to 0.81): another generator, and see *An open
lead*. The three.js and PlayCanvas formulas ported to the same words (doubles) take 1.00 to 1.16
in batches.

WASM (V8), same run as the integers:

| case | n | integra | previous | exponent23 | magic_unit | v8_double | math_random | three_seeded |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| unit | 1 | 1.40 ± 0.02 | 1.42 ± 0.03 | 1.40 ± 0.03 | 1.40 ± 0.05 | **1.38 ± 0.04** | 5.01 ± 0.43 | 5.94 ± 0.57 |
| unit | 32 | 1.04 ± 0.04 | 1.37 ± 0.05 | **0.96 ± 0.03** | 1.27 ± 0.03 | 1.36 ± 0.08 | 4.19 ± 0.10 | 5.35 ± 0.35 |
| unit | 4096 | 1.05 ± 0.05 | 1.33 ± 0.05 | **0.95 ± 0.03** | 1.25 ± 0.05 | 1.35 ± 0.07 | 3.92 ± 0.17 | 4.93 ± 0.17 |

| case | n | integra | previous | rand_port | three_port | playcanvas_port | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| signed | 1 | 1.45 ± 0.04 | 1.45 ± 0.04 | 1.45 ± 0.03 | 1.42 ± 0.04 | **1.40 ± 0.02** | 4.68 ± 0.07 | 4.89 ± 0.19 |
| signed | 32 | **0.95 ± 0.02** | 1.42 ± 0.02 | 0.98 ± 0.02 | 1.47 ± 0.09 | 1.39 ± 0.01 | 4.58 ± 0.64 | 4.52 ± 0.57 |
| signed | 4096 | **0.91 ± 0.02** | 1.38 ± 0.02 | 0.95 ± 0.02 | 1.38 ± 0.04 | 1.35 ± 0.02 | 3.81 ± 0.11 | 3.75 ± 0.13 |

| case | n | integra | previous | rand_port | scaled | scaled_unguarded | three_port | playcanvas_port | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| range | 1 | 1.54 ± 0.07 | **1.50 ± 0.05** | 1.61 ± 0.07 | 1.64 ± 0.08 | 1.53 ± 0.07 | 1.60 ± 0.07 | 1.56 ± 0.08 | 4.88 ± 0.39 | 5.35 ± 0.82 |
| range | 32 | 1.22 ± 0.07 | 1.49 ± 0.10 | **1.09 ± 0.07** | 1.13 ± 0.06 | 1.17 ± 0.10 | 1.50 ± 0.07 | 1.57 ± 0.08 | 4.66 ± 0.46 | 4.51 ± 0.50 |
| range | 4096 | 1.14 ± 0.04 | 1.46 ± 0.07 | **1.00 ± 0.04** | 1.04 ± 0.04 | 1.04 ± 0.04 | 1.45 ± 0.08 | 1.42 ± 0.05 | 4.14 ± 0.26 | 3.98 ± 0.15 |
| range_negative | 1 | 1.47 ± 0.04 | 1.44 ± 0.03 | 1.54 ± 0.04 | 1.53 ± 0.02 | **1.42 ± 0.01** | 1.52 ± 0.05 | 1.51 ± 0.06 | 5.22 ± 0.20 | 5.09 ± 0.17 |
| range_negative | 32 | 1.18 ± 0.06 | 1.61 ± 0.14 | **1.06 ± 0.06** | 1.13 ± 0.07 | 1.15 ± 0.12 | 1.66 ± 0.16 | 1.53 ± 0.09 | 4.50 ± 0.16 | 5.12 ± 0.81 |
| range_negative | 4096 | 1.19 ± 0.12 | 1.54 ± 0.04 | **1.04 ± 0.07** | 1.12 ± 0.05 | 1.11 ± 0.04 | 1.53 ± 0.05 | 1.51 ± 0.07 | 4.55 ± 0.45 | 4.39 ± 0.28 |
| range_zero | 1 | 1.55 ± 0.06 | 1.51 ± 0.05 | — | 1.68 ± 0.05 | **1.49 ± 0.04** | 1.60 ± 0.06 | 1.61 ± 0.02 | 6.31 ± 0.79 | 5.92 ± 0.46 |
| range_zero | 32 | 1.39 ± 0.12 | 1.61 ± 0.07 | — | 1.38 ± 0.09 | **1.19 ± 0.10** | 1.74 ± 0.20 | 1.77 ± 0.14 | 5.95 ± 0.41 | 4.97 ± 0.59 |
| range_zero | 4096 | 1.13 ± 0.05 | 1.45 ± 0.05 | — | 1.14 ± 0.05 | **1.08 ± 0.05** | 1.54 ± 0.08 | 1.49 ± 0.06 | 4.41 ± 0.27 | 4.08 ± 0.16 |
| range_reversed | 1 | 1.54 ± 0.06 | **1.51 ± 0.07** | — | 1.62 ± 0.04 | 1.53 ± 0.05 | 1.62 ± 0.07 | 1.62 ± 0.06 | 5.73 ± 0.27 | 5.83 ± 0.34 |
| range_reversed | 32 | 1.33 ± 0.13 | 1.68 ± 0.07 | — | **1.22 ± 0.10** | 1.31 ± 0.10 | 1.82 ± 0.23 | 1.75 ± 0.13 | 6.53 ± 0.77 | 5.86 ± 1.45 |
| range_reversed | 4096 | 1.38 ± 0.14 | 1.73 ± 0.08 | — | 1.21 ± 0.07 | **1.19 ± 0.09** | 1.57 ± 0.04 | 1.66 ± 0.13 | 5.80 ± 0.52 | 5.34 ± 0.87 |
| range_huge | 1 | 1.51 ± 0.01 | **1.44 ± 0.05** | 1.61 ± 0.04 | 1.66 ± 0.06 | 1.46 ± 0.06 | 1.56 ± 0.05 | 1.60 ± 0.09 | 7.06 ± 0.57 | 6.14 ± 0.91 |
| range_huge | 32 | 1.35 ± 0.09 | 1.75 ± 0.09 | 1.28 ± 0.14 | 1.32 ± 0.13 | **1.27 ± 0.10** | 1.78 ± 0.12 | 1.72 ± 0.17 | 5.48 ± 0.69 | 5.28 ± 0.81 |
| range_huge | 4096 | 1.24 ± 0.07 | 1.57 ± 0.07 | **1.12 ± 0.11** | 1.18 ± 0.04 | 1.19 ± 0.07 | 1.62 ± 0.06 | 1.65 ± 0.07 | 4.79 ± 0.58 | 4.40 ± 0.32 |

Against `Math.random`, three.js `randFloat` and `seededRandom` and PlayCanvas `math.random`
(3.8 to 7.1 ns) production is three to four times faster on every row. The signed conversion
takes `unit`, `signed` and `range` batches from 1.33 to 1.75 ns to 0.91 to 1.39; a lone draw is
unchanged (1.40 to 1.55, within 0.07 of the previous code). Against rand on the same words:
`unit` beats rand's `random::<f32>()` (the previous arithmetic, 1.33 to 1.42) but trails rand's
23-bit construction (`exponent23`, 0.95 in batches against 1.04); `signed` beats rand
(0.91 to 0.95 against 0.95 to 0.98); `range` batches trail rand by 0.07 to 0.15 ns (1.14 to
1.35 against 1.00 to 1.28), again 24 bits against 23 and rand refusing empty and reversed spans.
`scaled` would take back about half of that in batches and loses a lone draw 0.1.

### Directions: the re-audit of paddle-tx2e's `Rng::direction`

The ledger row said 20.1 → 2.3 ns natively against Bevy's 10.6, and 38.4 → 4.3 in V8 against
three.js's 32.9. Checked:

- **Bevy's side is Bevy's API.** The native arena calls `bevy_math::Dir3::from_rng`
  (`FromRng`, which is `sample_unit_sphere_boundary` in `sampling/standard.rs`: `z` from
  `random_range(-1.0..=1.0)`, an angle from `random_range(-π..=π)`, `sin_cos`) both on the shared
  words (`bevy`) and on rand's `SmallRng` (`bevy_small`). The WASM arena's `bevy_port` is the same
  algorithm and is checked against `Dir3::from_rng`'s outputs bit for bit (100,000 directions).
- **three.js is three.js.** The node runner calls `Vector3.randomDirection` itself (height `y`,
  `Math.random` twice, `Math.cos`/`Math.sin`). PlayCanvas has no random direction:
  `random.spherePointDeterministic` is a Fibonacci lattice and `random.circlePoint` a point in a
  disk, so it has no row.
- **Outputs agree.** Every engine's directions are unit length (squared norm within 10⁻⁶ of 1)
  and pass an equal-area screen: 2²⁰ directions into 32 height slabs × 32 azimuth sectors, χ² with
  1,023 degrees of freedom (mean 1,023, standard deviation 45): production 987.9, Bevy 1,021.9
  (1,018.9 on `SmallRng`), three.js 1,015.1, the candidates 949.2 to 1,109.3.
- **The "previous" baseline is honest.** `previous` is the code `aaf4bd951` replaced: rejection
  in the cube's inscribed ball, three `signed` draws a try, normalized.
- **Production** is still paddle-tx2e's map (24-bit height, 24-bit azimuth from one word, a
  centred quadrant angle, degree-9/8 Taylor polynomials in a balanced tree, sign masks after
  Clarberg 2008), with this session's centred height; `last_session` is the frozen map as
  paddle-tx2e left it, which production matches bit for bit on 2²⁰ words.

Candidates on the same words: Marsaglia (1972), a point in the unit disk by rejection, two
words a try (`marsaglia`) or both coordinates from one word (`marsaglia_packed`); Cook (1957) as
Marsaglia gives it, a point in the 4-ball by rejection turned into a rotation of the axis
(`cook`); uniform height with the azimuth's cosine and sine from doubling the angle of a point
in the unit disk, no polynomial, one division (von Neumann 1951; `disk_angle`); Clarberg's (2008)
octahedral equal-area map from two 24-bit fields with degree-9/8 polynomials (`clarberg`); and
production's map with serial Horner polynomials (`polar_horner`).

Native, `quiet --pin 2` (before: 3.0 of 16 cores busy, load 3.4; pinned to cores 9 and 14;
everything else kept 5.1 cores busy while it ran; 9 s):

| n | integra | last_session | previous | bevy_port | marsaglia | marsaglia_packed | cook | disk_angle | clarberg | polar_horner | bevy | bevy_small |
|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| 1 | **2.81 ± 0.06** | 2.90 ± 0.09 | 17.85 ± 0.17 | 9.64 ± 0.17 | 5.77 ± 0.15 | 5.13 ± 0.11 | 23.74 ± 0.81 | 6.00 ± 0.13 | 4.88 ± 0.04 | 2.82 ± 0.05 | 11.47 ± 0.19 | 12.10 ± 0.16 |
| 32 | 2.48 ± 0.13 | **2.41 ± 0.17** | 20.61 ± 1.93 | 11.03 ± 0.76 | 6.43 ± 0.55 | 6.02 ± 0.42 | 26.10 ± 0.81 | 7.36 ± 0.48 | 3.40 ± 0.43 | 2.59 ± 0.31 | 14.78 ± 1.36 | 14.12 ± 1.20 |
| 4096 | 2.19 ± 0.10 | **2.11 ± 0.04** | 17.61 ± 0.38 | 9.82 ± 0.41 | 5.57 ± 0.26 | 5.21 ± 0.22 | 23.58 ± 0.79 | 5.92 ± 0.13 | 2.62 ± 0.04 | 2.21 ± 0.05 | 11.45 ± 0.40 | 10.83 ± 0.44 |

WASM (V8), `quiet --pin 2` (before: 1.2 of 16 cores busy, load 6.5; pinned to cores 6 and 7;
everything else kept 2.1 cores busy while it ran; 9 s):

| n | integra | last_session | previous | bevy_port | marsaglia | marsaglia_packed | cook | disk_angle | clarberg | polar_horner | three |
|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| 1 | **4.34 ± 0.09** | 4.39 ± 0.04 | 32.87 ± 0.94 | 16.89 ± 0.30 | 11.12 ± 0.10 | 6.62 ± 0.11 | 28.27 ± 0.38 | 7.21 ± 0.05 | 6.46 ± 0.15 | 4.50 ± 0.08 | 28.00 ± 0.71 |
| 32 | **3.03 ± 0.07** | 3.41 ± 0.07 | 31.29 ± 0.46 | 17.04 ± 0.56 | 10.72 ± 0.18 | 6.00 ± 0.07 | 26.52 ± 0.39 | 6.83 ± 0.20 | 4.12 ± 0.13 | 3.08 ± 0.06 | 28.28 ± 0.78 |
| 4096 | **3.10 ± 0.13** | 3.63 ± 0.27 | 34.91 ± 2.29 | 18.27 ± 1.75 | 11.43 ± 0.95 | 6.43 ± 0.56 | 27.53 ± 2.08 | 7.54 ± 0.89 | 4.30 ± 0.30 | 3.21 ± 0.19 | 29.80 ± 1.84 |

Production holds the row natively: 2.19 to 2.81 ns against Bevy's own API at 11.45 to 14.78 (on
rand's `SmallRng`, 10.83 to 14.12) and the pre-paddle-tx2e rejection at 17.61 to 20.61. In V8 it
takes 3.03 to 4.34 against three.js's 28.0 to 29.8 and Bevy's algorithm at 16.9 to 18.3. The
centred height is a tie natively (one `cvtsi2ss` either way: 2.19 ± 0.10 against the frozen
2.11 ± 0.04) and the gain is in V8: 3.41 → 3.03 and 3.63 → 3.10 in batches, 4.39 → 4.34 alone.
No candidate beats production: the serial Horner form ties it (2.21 to 2.82 natively, 3.08 to
4.50 in V8), Clarberg's octahedral map is 2.62 to 4.88 natively and 4.12 to 6.46 in V8 (its two
absolute values, a division and a branch on the pole), and every rejection method pays a
data-dependent branch and more words: Marsaglia's 5.13 to 6.43 natively (one or two words a try),
von Neumann's doubled angle 5.92 to 7.36, Cook's 23.6 to 26.1. The ledger's native number stands
(2.3 then, 2.19 now) and the centred height takes V8's 4.3 to 3.10; the "previous" of 20.1 and 38.4
measured 17.6 and 34.9 here.

### An open lead: auto-vectorized SplitMix64

LLVM vectorizes a loop of float draws (and the biased `previous` integer draw) with two-lane
64-bit multiplies, which neither target has: SSE2 builds each from three `pmuludq`, V8 lowers
`i64x2.mul` to a similar sequence. That loop is slower than the scalar one. Built with
`-C llvm-args=-vectorize-loops=false -C llvm-args=-vectorize-slp=false` (same code, same words),
4,096 native `unit` draws went from 0.82 to 0.57 ns each and V8's from 1.05 to 0.71, faster than
rand on its own Xoshiro256++ (0.72 native); `range` 0.80 → 0.57 native, 1.14 → 0.78 in V8; the
biased `previous` integer draw 1.31 → 0.83 in V8 (unquiet runs at load 4 to 10). The exact
`below` has a branch and is never vectorized, which is why it beats `previous` in batches;
`canon64`, the same work without the branch, is vectorized and loses to it. Directions are the
other way round: their vectorized loop (polynomial and square root in SIMD registers) is faster,
2.8 ns against 3.9 without vectorization. The cure belongs to the generator or the build (the stream
must not change; a barrier LLVM cannot vectorize through, such as an empty `asm!` on x86-64, has
no stable wasm32 form) and was not taken here. sub-wood-fxew measured the generator-side cures and
kept the generator: see [*The generator's step and LLVM's
vectorizers*](#the-generators-step-and-llvms-vectorizers-sub-wood-fxew-2026-11-24).

### Rejected

- `lemire64_escaping` (the first exact form, rare path through `&mut Rng`): one draw 0.95 to
  1.02 ns natively against production's 0.81 to 0.83; batches tie.
- `lemire32`: exact, but rejects up to half the words: 8.4 to 9.2 ns at 2³¹ + 1 natively (rand's
  exact `Uniform` behaves the same: 8.3 to 9.0).
- `lemire64_top`: 5.0 to 5.9 ns at 2³¹ + 1 natively (an unpredictable branch), 1.0 to 1.4 near
  2³².
- `lemire64_halves*` natively: 0.97 to 1.42 ns, a multiply more than the wide product.
- `bitmask` 3.3 to 8.9 ns, except just below a power of two, where it rejects almost nothing:
  near 2³² it takes 0.93, 0.73 and 0.64 ns against production's 0.81, 0.69 and 0.72 (using it
  there would need a branch on the bound). `modulo` 1.3 to 9.4 ns; `float_floor` 0.8 to 1.6 ns,
  and biased.
- `lemire64_floor` (only the division out of line) and `lemire64_escaping` shave 0.02 to 0.05 ns
  off some 4,096-draw batches of a fixed bound and lose the mixed-bound batches (0.76 to 0.78
  against 0.69 to 0.71) or the lone draw.
- `scaled` (bit-identical `range`): batches 0.76 to 0.93 ns against 0.80 to 0.90 natively, but its
  guard costs a lone draw 1.31 to 1.40 ns against 1.04 to 1.18; `scaled_unguarded` is not exact.
- `magic_unit` 0.84, `v8_double` 0.90 ns per batched `unit` natively against 0.74.
- `exponent23` (0.71 natively): 23 bits, half of `unit`'s lattice.

### Checks

- `cargo test -p integra-math`: 85 passed, among them the 18 of `random` (the exactness proofs
  above, `floats_are_their_lattices_exactly` over every 24-bit field on both targets' forms, and
  the new `draws_are_pinned`).
- Both native arenas and both WASM arenas verify before timing: rand's ports against rand,
  Bevy's port against `Dir3::from_rng`, the exact candidates against production, native and WASM
  checksums equal (`9bb3e00d6a786084` scalar, `efbe0d533ae12fb4` directions).
- The instrumented sweep over the engine crates described under *What changed* (294 tests, no
  changed draw).
- `cargo test -p shinobi-society` (the game's rules, uninstrumented): 1,194 passed, 7 failed, and
  the same 7 fail at the base commit `a6eefa893` with the same messages and numbers (the monster
  scene's `863 7 169`, the data and snapshot budgets' byte counts, the camera tests, the warp
  test's position), so none is this change's.
- `cargo test -p shinobi-society-web --lib -- crowd` (the golden digests of posed crowds, whose
  worlds are generated with seeded draws): both golden tests fail, and fail at `a6eefa893` with
  the same digests (`15769720197772492791`, `292015213877023405`), so their pins are stale on
  main, not moved here; they were not re-pinned. The presentation and web suites were not run
  whole (memory).

### Sources

- D. Lemire, "Fast Random Integer Generation in an Interval", ACM TOMACS 29(1), 2019.
  <https://arxiv.org/abs/1805.10941>
- Canon's method as rand 0.10.3 implements it (`UniformInt::sample_single_inclusive`).
- M. O'Neill, "Efficiently Generating a Number in a Range", 2018.
  <https://www.pcg-random.org/posts/bounded-rands.html>
- A. B. Downey, "Generating Pseudo-random Floating-Point Values", 2007.
  <https://allendowney.com/research/rand/>
- F. Goualard, "Generating Random Floating-Point Numbers by Dividing Integers: A Case Study",
  ICCS 2020, <https://doi.org/10.1007/978-3-030-50417-5_2>; "Drawing random floating-point
  numbers from an interval", ACM TOMACS 32(3), 2022, <https://doi.org/10.1145/3503512>.
- G. Marsaglia, "Choosing a Point from the Surface of a Sphere", Ann. Math. Statist. 43(2),
  1972. <https://doi.org/10.1214/aoms/1177692644>
- J. M. Cook, "Rational formulae for the production of a spherically symmetric probability
  distribution", Math. Comp. 11, 1957.
- J. von Neumann, "Various techniques used in connection with random digits", NBS Applied
  Mathematics Series 12, 1951.
- P. Clarberg, "Fast Equal-Area Mapping of the (Hemi)Sphere using SIMD", JGT 13(3), 2008.
- G. Steele, D. Lea, C. Flood, "Fast Splittable Pseudorandom Number Generators", OOPSLA 2014
  (SplitMix64).
- D. Blackman, S. Vigna, "Scrambled Linear Pseudorandom Number Generators", ACM TOMS 47(4),
  2021 (Xoshiro256++, rand's `SmallRng`).
- V8, "There's `Math.random()`, and then there's `Math.random()`", 2015
  (xorshift128+, `ToDouble`). <https://v8.dev/blog/math-random>

## The generator's step and LLVM's vectorizers (sub-wood-fxew, 2026-11-24)

The ledger's last open row: a loop of float draws is vectorized with two-lane 64-bit multiplies
that neither SSE2 nor V8 has natively, so rand on its own `SmallRng` led native float batches. The
cure had to sit in the generator (the stream fixed, stable Rust, no global flag).

**Verdict: the generator is unchanged.** Every barrier that keeps LLVM from vectorizing SplitMix64
wins the loops whose float work is light (a word, a tint, `unit`, `signed`) by 10 to 33% and
loses the loops whose float work pays for the lanes: a direction and a speed drawn together
(`debris`) 62 to 84% slower on both targets, `direction` itself 80 to 89% slower unless it keeps
the induction, and in V8 the bodies of several draws (`jitter` 24%, `particle` 6%), because
LLVM's SLP vectorizer still packs neighbouring hashes into `i64x2` lanes once the loop vectorizer
is kept out. No real call site loops over draws in a way either vectorizer touches, and the A/B on
the real ones measured no gain. The candidates stay in the arena for the next session.

### What LLVM does with a loop of draws

- **The loop vectorizer** sees the state as an induction (`state + i·GOLDEN`) and runs two or four
  draws a step. On baseline x86-64 each 64-bit multiply becomes three `pmuludq`, two shifts and two
  adds; V8 lowers `i64x2.mul` to the same sequence (three `vpmuludq` on this CPU although it has
  AVX-512, checked with `node --print-wasm-code`). x86's cost model accepts it for every float draw
  and even for a loop of bare words, where no float work could repay it.
- **The SLP vectorizer** packs two neighbouring draws of straight-line code into one `i64x2` hash.
  Natively it does so in `integra_props::plant::build` (12 `pmuludq`: neighbouring `signed`
  draws such as the lean axis); in wasm it packs two of the three or four draws of a loop body as
  soon as the loop vectorizer is barred (`jitter`, `particle`: four to eight `i64x2.mul`). Neither
  a volatile step nor a volatile stack slot on the word stops it: SLP gathers the scalars it
  cannot see through and extracts the lanes again.
- `direction` and `debris` are the other way round: their polynomial, square root and selects in
  four lanes outweigh the emulated multiplies by a factor of two.

### Candidates

All in `random_scalar/generators.rs`, each production's draws on SplitMix64 with only the step
changed, checked against production for a million words and 20,000 of every draw (`unit`,
`signed`, `range`, `below`, `range_u32`, `direction`) per seed, and every loop shape bit for bit:

- `volatile_step`: the step read through `ptr::read_volatile` of a static, so the state is no
  scalar-evolution induction and the loop holds a volatile access (both targets; a load per draw).
- `asm_step`: the next state through an empty `asm!` with `pure, nomem, nostack, preserves_flags`
  on x86-64 (free: the value stays in its register); `volatile_step` elsewhere.
- `asm_word`: the state left an induction, the word through the empty `asm!` (x86-64) or a
  volatile stack slot (wasm32, the thread-safe form; SLP packs around it).
- `boxed_step`: the next state through `core::hint::black_box` (a stack spill and a memory
  clobber on both targets).
- `selective`: `asm_step` for every draw but `direction`, which keeps the induction.
- In the lab only (`/tmp`), not kept: a relaxed atomic step (timed as `volatile_step` in V8;
  GlobalOpt may one day fold a never-stored atomic, a volatile load it may not), `black_box` on the
  word (`boxed_step`'s cost).
- Hash barriers (`random_scalar/loops.rs`, `mixes`): `volatile` (the constant through a volatile
  load: nothing hoists, so `pair`'s loop-invariant `mix(seed)` is recomputed every element),
  `asm` (x86-64; pure, so a loop-invariant hash still hoists), `boxed`.
- Not built: an explicit batch fill (`fill_unit(&mut [f32])`): no caller draws a batch of one kind
  (below), so it would serve the bench alone; a global `-vectorize-loops=false`: excluded by the
  brief, and it costs `direction` the same 80%.

### Method

The arenas as before (`random_scalar.rs`, `random_scalar/wasm.rs`, `js/random_scalar.mjs`,
`random_direction.rs` and their WASM sides), with a family `loop` of game-shaped loop bodies in
`random_scalar/loops.rs`: `words` (a word's top half), `colour` (one `range` scaling three
channels), `jitter` (three `signed` moving a position), `particle` (four draws moving a particle
and its alpha), `debris` (a `direction` scaled by a `range` speed), and the stateless hashes keyed by
an index: `mix(seed ^ i)`, `unit(mix(seed ^ i))`, `pair(seed, i)`, `keyed(&[seed, i, salt])` and
`pair_particle` (four `pair(i, salt)` per particle, as the game's effects draw them). One element is
a single call with the state loaded and stored around it, a batch keeps it in a local. rand's own
`SmallRng` runs the same bodies natively through its API (`random::<f32>()`, `random_range`);
WASM runs `xoshiro`, Xoshiro256++ with rand's float constructions, checked against `SmallRng` bit for
bit for 300,000 draws (natively the port times within 0.04 ns of the real one).

Machine: Intel Core i9-11900H (Tiger Lake, 8 cores, 16 threads; the arenas build for baseline
x86-64), WSL2 under Hyper-V, shared with other sandboxes (load 2 to 37 during the session). Rust
1.100.0, Node 24.22.1; three.js 0.187.0 and PlayCanvas 2.24.3 from npm (the `refs/` shelf is empty in
this sandbox and GitHub was unreachable). Every table below is one `quiet --pin 2` run, 15
interleaved samples of at least 10 ms, medians ± MAD in ns per draw or element:

- native `random_scalar`: before, 3.3 of 16 cores busy, load 4.8 10.9 20.2, pinned to cores 11 and
  12; everything else kept 0.7 cores busy; 195 s.
- V8 `random_scalar`: before, 1.9 busy, load 11.3 8.6 17.2, cores 9 and 10; others 0.5; 183 s.
- `random_direction`, native then V8: before, 2.3 busy, load 2.1 5.2 14.3, cores 9 and 14; others
  0.7; 21 s.

Checksums: production's draws `9bb3e00d6a786084` and directions `efbe0d533ae12fb4` on both targets
(the previous session's: production is unchanged), the loop shapes' outputs `f0f6d7ba9089bef4` on
both targets for every candidate.

### Native

Floats (`asm_step` and `volatile_step` are production's draws on those steps):

| case | n | integra | asm_step | volatile_step | previous | rand | rand_prepared | rand_small |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| unit | 1 | 1.19 ± 0.05 | **1.17 ± 0.02** | 1.19 ± 0.04 | 1.19 ± 0.03 | 1.18 ± 0.03 | — | 1.65 ± 0.04 |
| unit | 32 | 1.02 ± 0.03 | 1.01 ± 0.03 | **0.85 ± 0.02** | 1.02 ± 0.03 | 1.02 ± 0.03 | — | 1.25 ± 0.03 |
| unit | 4096 | 0.99 ± 0.03 | 0.85 ± 0.04 | **0.82 ± 0.03** | 1.03 ± 0.04 | 1.02 ± 0.04 | — | 1.11 ± 0.06 |
| signed | 1 | 1.17 ± 0.02 | **1.15 ± 0.02** | 1.17 ± 0.02 | 1.51 ± 0.03 | 1.15 ± 0.01 | 1.17 ± 0.01 | 1.75 ± 0.02 |
| signed | 32 | 0.98 ± 0.01 | 1.11 ± 0.02 | **0.91 ± 0.01** | 0.99 ± 0.01 | 1.00 ± 0.01 | 1.01 ± 0.01 | 1.31 ± 0.02 |
| signed | 4096 | 0.95 ± 0.03 | 0.91 ± 0.01 | **0.85 ± 0.01** | 1.01 ± 0.01 | 0.98 ± 0.01 | 0.98 ± 0.01 | 1.11 ± 0.01 |
| range | 1 | 1.33 ± 0.02 | 1.48 ± 0.01 | 1.28 ± 0.02 | 1.47 ± 0.01 | 1.97 ± 0.01 | **1.14 ± 0.01** | 2.17 ± 0.02 |
| range | 32 | 1.01 ± 0.02 | 1.10 ± 0.02 | 1.14 ± 0.01 | 1.01 ± 0.01 | 1.04 ± 0.01 | **1.01 ± 0.01** | 1.37 ± 0.03 |
| range | 4096 | 0.97 ± 0.01 | **0.94 ± 0.01** | 0.97 ± 0.01 | 0.99 ± 0.01 | 0.99 ± 0.01 | 0.99 ± 0.01 | 1.13 ± 0.01 |
| range_zero | 1 | 1.34 ± 0.01 | 1.55 ± 0.03 | **1.32 ± 0.01** | 1.50 ± 0.01 | — | — | — |
| range_zero | 32 | **1.00 ± 0.00** | 1.11 ± 0.01 | 1.14 ± 0.01 | 1.01 ± 0.02 | — | — | — |
| range_zero | 4096 | 0.97 ± 0.01 | **0.95 ± 0.01** | 0.96 ± 0.01 | 1.00 ± 0.01 | — | — | — |
| range_huge | 1 | 1.36 ± 0.04 | 1.54 ± 0.03 | 1.32 ± 0.02 | 1.50 ± 0.03 | 2.04 ± 0.04 | **1.17 ± 0.02** | 2.22 ± 0.04 |
| range_huge | 32 | **1.00 ± 0.01** | 1.09 ± 0.01 | 1.12 ± 0.02 | 1.03 ± 0.03 | 1.04 ± 0.02 | 1.01 ± 0.02 | 1.35 ± 0.02 |
| range_huge | 4096 | 0.97 ± 0.01 | **0.94 ± 0.01** | 0.96 ± 0.01 | 0.99 ± 0.01 | 0.98 ± 0.01 | 0.98 ± 0.01 | 1.12 ± 0.01 |

Loop shapes:

| case | n | integra | induction | volatile_step | asm_step | asm_word | boxed_step | selective | xoshiro | rand_small |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| words | 1 | 0.97 ± 0.01 | 0.97 ± 0.01 | 0.98 ± 0.01 | 0.98 ± 0.01 | 0.98 ± 0.01 | 1.08 ± 0.01 | **0.97 ± 0.01** | 1.39 ± 0.02 | 1.37 ± 0.01 |
| words | 32 | 0.97 ± 0.01 | 0.98 ± 0.01 | 0.85 ± 0.01 | 0.95 ± 0.01 | 0.94 ± 0.01 | 1.00 ± 0.01 | 0.94 ± 0.01 | 0.86 ± 0.00 | **0.84 ± 0.01** |
| words | 4096 | 0.98 ± 0.01 | 0.98 ± 0.01 | 0.83 ± 0.01 | 0.75 ± 0.01 | **0.75 ± 0.01** | 0.88 ± 0.01 | 0.75 ± 0.01 | 0.86 ± 0.01 | 0.84 ± 0.01 |
| colour | 1 | 1.61 ± 0.02 | 1.61 ± 0.03 | **1.31 ± 0.01** | 1.61 ± 0.02 | 1.69 ± 0.01 | 1.51 ± 0.01 | 1.60 ± 0.02 | 1.73 ± 0.01 | 1.73 ± 0.02 |
| colour | 32 | 1.42 ± 0.01 | 1.43 ± 0.03 | 1.48 ± 0.02 | 1.35 ± 0.02 | 1.54 ± 0.03 | 1.37 ± 0.03 | **1.35 ± 0.01** | 1.49 ± 0.01 | 1.47 ± 0.01 |
| colour | 4096 | 1.41 ± 0.02 | 1.41 ± 0.02 | 1.28 ± 0.02 | 1.27 ± 0.01 | 1.44 ± 0.01 | **1.27 ± 0.01** | 1.28 ± 0.02 | 1.36 ± 0.01 | 1.32 ± 0.02 |
| jitter | 1 | 2.97 ± 0.07 | 2.92 ± 0.02 | **2.77 ± 0.04** | 2.80 ± 0.02 | 2.94 ± 0.03 | 2.97 ± 0.03 | 2.79 ± 0.02 | 3.82 ± 0.11 | 4.20 ± 0.08 |
| jitter | 32 | 3.49 ± 0.05 | 3.47 ± 0.05 | 3.57 ± 0.27 | 3.16 ± 0.15 | 3.42 ± 0.06 | **3.04 ± 0.04** | 3.12 ± 0.09 | 3.83 ± 0.07 | 3.76 ± 0.06 |
| jitter | 4096 | 3.46 ± 0.07 | 3.43 ± 0.03 | 3.08 ± 0.02 | **3.00 ± 0.04** | 3.35 ± 0.05 | 3.03 ± 0.04 | 3.04 ± 0.03 | 3.76 ± 0.03 | 3.72 ± 0.04 |
| particle | 1 | 3.97 ± 0.06 | 3.93 ± 0.04 | 4.64 ± 0.07 | **3.83 ± 0.02** | 4.51 ± 0.03 | 4.01 ± 0.03 | 3.90 ± 0.03 | 5.63 ± 0.07 | 6.47 ± 0.09 |
| particle | 32 | 4.26 ± 0.04 | 4.32 ± 0.06 | 3.98 ± 0.05 | **3.73 ± 0.04** | 4.30 ± 0.04 | 3.89 ± 0.04 | 3.76 ± 0.03 | 4.77 ± 0.06 | 4.77 ± 0.05 |
| particle | 4096 | 4.39 ± 0.05 | 4.43 ± 0.04 | 3.93 ± 0.04 | **3.73 ± 0.05** | 4.28 ± 0.03 | 3.90 ± 0.03 | 3.81 ± 0.11 | 4.85 ± 0.12 | 4.82 ± 0.08 |
| debris | 1 | **6.65 ± 0.02** | 6.72 ± 0.05 | 7.32 ± 0.07 | 6.88 ± 0.09 | 6.90 ± 0.09 | 6.99 ± 0.13 | 6.76 ± 0.14 | — | — |
| debris | 32 | **3.96 ± 0.04** | 3.98 ± 0.03 | 7.38 ± 0.06 | 6.79 ± 0.08 | 6.91 ± 0.03 | 6.86 ± 0.10 | 6.93 ± 0.12 | — | — |
| debris | 4096 | **4.00 ± 0.03** | 4.06 ± 0.05 | 7.34 ± 0.08 | 6.92 ± 0.08 | 7.05 ± 0.10 | 6.87 ± 0.04 | 6.88 ± 0.09 | — | — |

Stateless hashes keyed by an index:

| case | n | integra | volatile | asm | boxed |
|---|--:|--:|--:|--:|--:|
| mix | 1 | **0.97 ± 0.01** | 0.98 ± 0.01 | 0.98 ± 0.01 | 1.08 ± 0.01 |
| mix | 32 | 1.02 ± 0.01 | 1.01 ± 0.01 | **0.99 ± 0.01** | 1.04 ± 0.01 |
| mix | 4096 | 1.01 ± 0.01 | 0.96 ± 0.01 | **0.95 ± 0.01** | 0.97 ± 0.01 |
| unit_hash | 1 | 1.02 ± 0.02 | **0.98 ± 0.03** | 1.00 ± 0.02 | 1.12 ± 0.04 |
| unit_hash | 32 | **0.96 ± 0.01** | 1.07 ± 0.02 | 1.02 ± 0.02 | 1.06 ± 0.02 |
| unit_hash | 4096 | 0.93 ± 0.00 | **0.90 ± 0.01** | 0.90 ± 0.02 | 0.97 ± 0.02 |
| pair | 1 | 1.67 ± 0.01 | 1.74 ± 0.01 | **1.56 ± 0.01** | 1.74 ± 0.01 |
| pair | 32 | **0.99 ± 0.01** | 1.79 ± 0.02 | 1.09 ± 0.02 | 1.68 ± 0.02 |
| pair | 4096 | 0.92 ± 0.01 | 1.69 ± 0.03 | **0.90 ± 0.01** | 1.53 ± 0.01 |
| keyed | 1 | 2.78 ± 0.06 | 2.77 ± 0.03 | **2.58 ± 0.02** | 2.85 ± 0.03 |
| keyed | 32 | 2.24 ± 0.01 | 2.87 ± 0.04 | **1.89 ± 0.02** | 2.61 ± 0.02 |
| keyed | 4096 | 2.29 ± 0.11 | 2.87 ± 0.09 | **1.82 ± 0.04** | 2.58 ± 0.08 |
| pair_particle | 1 | 6.54 ± 0.73 | 7.83 ± 0.61 | **6.37 ± 0.56** | 7.89 ± 0.87 |
| pair_particle | 32 | 6.06 ± 0.15 | 7.09 ± 0.39 | **5.30 ± 0.12** | 6.52 ± 0.15 |
| pair_particle | 4096 | 5.99 ± 0.08 | 6.71 ± 0.13 | **5.19 ± 0.08** | 6.37 ± 0.09 |

Bounded integers (the candidates are never vectorized here: the draw branches):

| case | n | integra | asm_step | volatile_step | previous | rand | rand_prepared | rand_small |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 1.36 ± 0.04 | 1.29 ± 0.01 | 1.39 ± 0.06 | **1.14 ± 0.04** | 1.62 ± 0.06 | 1.30 ± 0.09 | 1.95 ± 0.11 |
| tiny | 32 | 1.27 ± 0.09 | 1.27 ± 0.07 | 1.22 ± 0.07 | **1.22 ± 0.11** | 1.29 ± 0.04 | 1.22 ± 0.07 | 1.34 ± 0.06 |
| tiny | 4096 | 1.06 ± 0.06 | **0.97 ± 0.05** | 0.99 ± 0.03 | 1.07 ± 0.04 | 0.98 ± 0.03 | 1.00 ± 0.04 | 1.18 ± 0.06 |
| above_2^16 | 1 | 1.34 ± 0.03 | 1.26 ± 0.04 | 1.31 ± 0.05 | **1.11 ± 0.03** | 1.53 ± 0.03 | 1.23 ± 0.03 | 1.86 ± 0.04 |
| above_2^16 | 32 | 1.08 ± 0.01 | 1.14 ± 0.01 | 1.18 ± 0.02 | **1.02 ± 0.01** | 1.21 ± 0.05 | 1.08 ± 0.03 | 1.20 ± 0.02 |
| above_2^16 | 4096 | 0.99 ± 0.00 | **0.93 ± 0.00** | 0.95 ± 0.01 | 0.98 ± 0.01 | 0.96 ± 0.01 | 0.93 ± 0.01 | 1.08 ± 0.01 |
| above_2^31 | 1 | 1.31 ± 0.04 | 1.20 ± 0.02 | 1.29 ± 0.04 | **1.11 ± 0.03** | 6.02 ± 0.22 | 8.99 ± 0.10 | 6.34 ± 0.11 |
| above_2^31 | 32 | 1.09 ± 0.01 | 1.13 ± 0.01 | 1.12 ± 0.01 | **1.03 ± 0.01** | 5.31 ± 0.09 | 8.83 ± 0.07 | 4.33 ± 0.06 |
| above_2^31 | 4096 | 1.00 ± 0.02 | **0.93 ± 0.01** | 0.97 ± 0.03 | 1.02 ± 0.05 | 5.13 ± 0.07 | 8.76 ± 0.16 | 4.22 ± 0.13 |
| near_2^32 | 1 | 1.31 ± 0.03 | 1.21 ± 0.02 | 1.28 ± 0.02 | **1.10 ± 0.01** | 2.39 ± 0.02 | 1.22 ± 0.02 | 2.64 ± 0.05 |
| near_2^32 | 32 | 1.10 ± 0.01 | 1.13 ± 0.01 | 1.12 ± 0.02 | **1.02 ± 0.02** | 1.98 ± 0.03 | 1.08 ± 0.03 | 2.43 ± 0.10 |
| near_2^32 | 4096 | 0.98 ± 0.01 | **0.93 ± 0.01** | 0.95 ± 0.01 | 0.98 ± 0.01 | 1.77 ± 0.01 | 0.93 ± 0.01 | 2.24 ± 0.01 |
| small_mixed | 1 | 1.34 ± 0.03 | 1.25 ± 0.03 | 1.30 ± 0.06 | **1.13 ± 0.05** | 1.53 ± 0.03 | 1.75 ± 0.04 | 1.85 ± 0.05 |
| small_mixed | 32 | 1.08 ± 0.01 | **1.06 ± 0.01** | 1.11 ± 0.03 | 1.16 ± 0.01 | 1.35 ± 0.01 | 1.50 ± 0.01 | 1.30 ± 0.02 |
| small_mixed | 4096 | **0.88 ± 0.01** | 0.92 ± 0.01 | 0.92 ± 0.02 | 1.13 ± 0.01 | 1.13 ± 0.01 | 1.32 ± 0.01 | 1.16 ± 0.01 |
| wide_mixed | 1 | 1.45 ± 0.11 | 1.40 ± 0.14 | 1.45 ± 0.10 | **1.22 ± 0.13** | 1.67 ± 0.14 | 1.95 ± 0.19 | 2.08 ± 0.20 |
| wide_mixed | 32 | 1.08 ± 0.02 | **1.05 ± 0.01** | 1.11 ± 0.02 | 1.18 ± 0.02 | 1.54 ± 0.02 | 1.60 ± 0.01 | 1.46 ± 0.03 |
| wide_mixed | 4096 | **0.90 ± 0.02** | 0.91 ± 0.01 | 0.93 ± 0.01 | 1.14 ± 0.02 | 1.58 ± 0.01 | 1.58 ± 0.03 | 1.48 ± 0.03 |

Directions:

| case | n | integra | last_session | asm_step | volatile_step | polar_horner | bevy | bevy_small |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| direction | 1 | **5.57 ± 0.09** | 5.72 ± 0.13 | 5.58 ± 0.19 | 6.03 ± 0.24 | 5.93 ± 0.26 | 15.35 ± 0.30 | 15.77 ± 0.27 |
| direction | 32 | 3.01 ± 0.04 | 2.94 ± 0.02 | 5.38 ± 0.08 | 5.62 ± 0.07 | **2.89 ± 0.02** | 14.29 ± 0.17 | 14.06 ± 0.40 |
| direction | 4096 | 2.95 ± 0.02 | 2.91 ± 0.01 | 5.38 ± 0.06 | 5.58 ± 0.04 | **2.87 ± 0.04** | 14.16 ± 0.16 | 13.73 ± 0.17 |

### WASM (V8)

On wasm32 `asm_step` is `volatile_step` (no stable `asm!`), and `asm_word` is the volatile stack
slot.

Floats:

| case | n | integra | asm_step | previous | rand_port | exponent23 | math_random | three_seeded | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| unit | 1 | 1.56 ± 0.01 | 1.57 ± 0.01 | 1.54 ± 0.01 | — | **1.48 ± 0.03** | 6.92 ± 0.09 | 7.90 ± 0.09 | — | — |
| unit | 32 | 1.45 ± 0.03 | **1.14 ± 0.01** | 1.89 ± 0.03 | — | 1.31 ± 0.01 | 6.33 ± 0.22 | 7.36 ± 0.24 | — | — |
| unit | 4096 | 1.43 ± 0.04 | **1.10 ± 0.03** | 1.88 ± 0.06 | — | 1.30 ± 0.04 | 6.25 ± 0.32 | 7.27 ± 0.29 | — | — |
| signed | 1 | 1.53 ± 0.07 | **1.52 ± 0.03** | 1.80 ± 0.03 | 1.59 ± 0.04 | — | — | — | 7.42 ± 0.38 | 7.51 ± 0.29 |
| signed | 32 | 1.32 ± 0.01 | **1.05 ± 0.04** | 1.96 ± 0.01 | 1.35 ± 0.02 | — | — | — | 6.78 ± 0.16 | 6.71 ± 0.19 |
| signed | 4096 | 1.30 ± 0.02 | **0.98 ± 0.02** | 1.94 ± 0.04 | 1.32 ± 0.01 | — | — | — | 6.51 ± 0.19 | 6.41 ± 0.11 |
| range | 1 | 1.82 ± 0.03 | 1.89 ± 0.03 | **1.70 ± 0.03** | 1.92 ± 0.03 | — | — | — | 7.63 ± 0.09 | 7.85 ± 0.15 |
| range | 32 | 1.50 ± 0.01 | 1.41 ± 0.01 | 1.93 ± 0.01 | **1.35 ± 0.01** | — | — | — | 6.50 ± 0.10 | 6.79 ± 0.20 |
| range | 4096 | 1.47 ± 0.01 | **1.29 ± 0.01** | 1.91 ± 0.02 | 1.32 ± 0.01 | — | — | — | 6.13 ± 0.08 | 6.25 ± 0.07 |
| range_zero | 1 | 1.82 ± 0.03 | 1.88 ± 0.04 | **1.67 ± 0.02** | — | — | — | — | 8.22 ± 0.26 | 8.52 ± 0.21 |
| range_zero | 32 | 1.50 ± 0.01 | **1.43 ± 0.03** | 1.95 ± 0.02 | — | — | — | — | 6.80 ± 0.10 | 6.93 ± 0.15 |
| range_zero | 4096 | 1.46 ± 0.01 | **1.30 ± 0.02** | 1.90 ± 0.01 | — | — | — | — | 6.51 ± 0.20 | 6.31 ± 0.07 |
| range_huge | 1 | 1.83 ± 0.02 | 1.87 ± 0.02 | **1.67 ± 0.01** | 1.91 ± 0.02 | — | — | — | 7.99 ± 0.15 | 8.22 ± 0.05 |
| range_huge | 32 | 1.52 ± 0.01 | 1.45 ± 0.03 | 1.95 ± 0.02 | **1.36 ± 0.01** | — | — | — | 7.01 ± 0.22 | 7.01 ± 0.12 |
| range_huge | 4096 | 1.48 ± 0.01 | 1.32 ± 0.04 | 1.90 ± 0.01 | **1.32 ± 0.01** | — | — | — | 6.54 ± 0.04 | 6.33 ± 0.10 |

Loop shapes:

| case | n | integra | induction | volatile_step | asm_word | boxed_step | selective | xoshiro |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| words | 1 | 1.56 ± 0.01 | 1.56 ± 0.02 | **1.55 ± 0.02** | 1.60 ± 0.02 | 2.42 ± 0.03 | **1.55 ± 0.02** | 1.90 ± 0.01 |
| words | 32 | 1.30 ± 0.02 | 1.29 ± 0.01 | **0.87 ± 0.01** | 0.92 ± 0.01 | 1.49 ± 0.02 | 0.87 ± 0.01 | 1.00 ± 0.01 |
| words | 4096 | 1.27 ± 0.02 | 1.26 ± 0.01 | **0.85 ± 0.01** | 0.97 ± 0.02 | 1.51 ± 0.03 | 0.86 ± 0.01 | 0.94 ± 0.01 |
| colour | 1 | 2.58 ± 0.06 | 2.58 ± 0.06 | 2.52 ± 0.04 | 3.04 ± 0.05 | 3.78 ± 0.04 | **2.50 ± 0.03** | 2.60 ± 0.05 |
| colour | 32 | 2.41 ± 0.07 | 2.34 ± 0.02 | 1.89 ± 0.03 | 3.06 ± 0.02 | 2.14 ± 0.01 | 1.88 ± 0.02 | **1.81 ± 0.03** |
| colour | 4096 | 2.25 ± 0.01 | 2.27 ± 0.03 | 1.86 ± 0.03 | 2.87 ± 0.02 | 2.11 ± 0.02 | 1.84 ± 0.01 | **1.76 ± 0.02** |
| jitter | 1 | 5.36 ± 0.12 | 5.32 ± 0.06 | 5.19 ± 0.07 | 5.83 ± 0.08 | 6.33 ± 0.05 | 5.16 ± 0.09 | **4.72 ± 0.02** |
| jitter | 32 | 4.24 ± 0.05 | **4.24 ± 0.05** | 5.13 ± 0.04 | 6.09 ± 0.04 | 6.47 ± 0.04 | 5.12 ± 0.04 | 4.84 ± 0.02 |
| jitter | 4096 | 4.16 ± 0.03 | **4.14 ± 0.02** | 5.17 ± 0.08 | 6.09 ± 0.09 | 6.55 ± 0.12 | 5.11 ± 0.04 | 4.82 ± 0.02 |
| particle | 1 | 7.15 ± 0.06 | 7.22 ± 0.13 | 7.58 ± 0.15 | 9.38 ± 0.07 | 7.97 ± 0.15 | 7.54 ± 0.14 | **6.59 ± 0.09** |
| particle | 32 | 6.28 ± 0.05 | 6.27 ± 0.04 | 6.54 ± 0.07 | 9.12 ± 0.05 | 7.67 ± 0.09 | 6.51 ± 0.08 | **5.72 ± 0.03** |
| particle | 4096 | 6.14 ± 0.05 | 6.13 ± 0.04 | 6.53 ± 0.06 | 9.15 ± 0.16 | 7.68 ± 0.08 | 6.46 ± 0.05 | **5.77 ± 0.11** |
| debris | 1 | 9.96 ± 0.10 | **9.93 ± 0.07** | 10.07 ± 0.14 | 13.75 ± 0.12 | 10.88 ± 0.10 | 9.99 ± 0.12 | — |
| debris | 32 | **5.63 ± 0.03** | 5.65 ± 0.06 | 9.08 ± 0.03 | 13.32 ± 0.33 | 9.68 ± 0.04 | 9.18 ± 0.15 | — |
| debris | 4096 | **5.59 ± 0.04** | 5.65 ± 0.07 | 9.07 ± 0.08 | 13.08 ± 0.24 | 9.68 ± 0.07 | 9.14 ± 0.13 | — |

Stateless hashes (`asm` is `volatile` here):

| case | n | integra | volatile | boxed |
|---|--:|--:|--:|--:|
| mix | 1 | **1.20 ± 0.02** | 1.23 ± 0.03 | 1.24 ± 0.01 |
| mix | 32 | 1.38 ± 0.02 | **1.03 ± 0.02** | 1.37 ± 0.02 |
| mix | 4096 | 1.34 ± 0.01 | **0.96 ± 0.00** | 1.18 ± 0.01 |
| unit_hash | 1 | 1.32 ± 0.03 | **1.31 ± 0.02** | 1.55 ± 0.03 |
| unit_hash | 32 | 1.50 ± 0.01 | **1.29 ± 0.01** | 1.64 ± 0.01 |
| unit_hash | 4096 | 1.85 ± 0.30 | **1.67 ± 0.34** | 1.83 ± 0.38 |
| pair | 1 | **2.26 ± 0.01** | 2.37 ± 0.04 | 2.84 ± 0.05 |
| pair | 32 | **1.53 ± 0.02** | 2.45 ± 0.04 | 2.93 ± 0.01 |
| pair | 4096 | **1.47 ± 0.04** | 2.31 ± 0.04 | 2.70 ± 0.02 |
| keyed | 1 | **3.58 ± 0.03** | 3.61 ± 0.02 | 5.07 ± 0.12 |
| keyed | 32 | **2.94 ± 0.03** | 3.58 ± 0.03 | 4.57 ± 0.15 |
| keyed | 4096 | **2.83 ± 0.01** | 3.44 ± 0.01 | 4.20 ± 0.03 |
| pair_particle | 1 | **8.32 ± 0.07** | 11.28 ± 0.22 | 11.11 ± 0.12 |
| pair_particle | 32 | **8.32 ± 0.15** | 11.01 ± 0.13 | 10.99 ± 0.09 |
| pair_particle | 4096 | **8.18 ± 0.09** | 10.86 ± 0.06 | 10.71 ± 0.10 |

Bounded integers:

| case | n | integra | volatile_step | previous | rand_port | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 2.36 ± 0.06 | 2.40 ± 0.05 | **1.73 ± 0.04** | 2.02 ± 0.03 | 8.10 ± 0.19 | 8.17 ± 0.27 |
| tiny | 32 | 2.16 ± 0.09 | 1.96 ± 0.07 | 1.83 ± 0.04 | **1.67 ± 0.06** | 7.32 ± 0.37 | 7.42 ± 0.27 |
| tiny | 4096 | 1.74 ± 0.02 | 1.74 ± 0.02 | 1.77 ± 0.01 | **1.42 ± 0.03** | 6.67 ± 0.14 | 6.74 ± 0.20 |
| above_2^16 | 1 | 2.28 ± 0.01 | 2.35 ± 0.03 | **1.65 ± 0.01** | 1.96 ± 0.03 | 7.79 ± 0.12 | 7.86 ± 0.07 |
| above_2^16 | 32 | 2.02 ± 0.09 | 1.88 ± 0.01 | 1.79 ± 0.01 | **1.61 ± 0.01** | 7.01 ± 0.06 | 7.02 ± 0.14 |
| above_2^16 | 4096 | 1.71 ± 0.03 | 1.74 ± 0.03 | 1.78 ± 0.01 | **1.40 ± 0.01** | 6.72 ± 0.19 | 6.79 ± 0.23 |
| above_2^31 | 1 | 2.32 ± 0.07 | 2.35 ± 0.05 | **1.69 ± 0.05** | 7.70 ± 0.04 | 7.84 ± 0.19 | 7.92 ± 0.21 |
| above_2^31 | 32 | 2.23 ± 0.15 | 1.92 ± 0.03 | **1.83 ± 0.04** | 6.19 ± 0.22 | 7.15 ± 0.26 | 7.03 ± 0.12 |
| above_2^31 | 4096 | **1.88 ± 0.15** | 1.98 ± 0.15 | 1.93 ± 0.10 | 6.71 ± 0.52 | 8.55 ± 0.51 | 7.65 ± 0.73 |
| near_2^32 | 1 | 2.30 ± 0.06 | 2.36 ± 0.04 | **1.66 ± 0.02** | 2.96 ± 0.05 | 7.72 ± 0.22 | 7.81 ± 0.22 |
| near_2^32 | 32 | 2.10 ± 0.11 | 1.91 ± 0.03 | **1.80 ± 0.01** | 2.93 ± 0.07 | 7.42 ± 0.20 | 7.17 ± 0.19 |
| near_2^32 | 4096 | 1.78 ± 0.04 | **1.75 ± 0.03** | 1.78 ± 0.02 | 2.75 ± 0.03 | 7.13 ± 0.10 | 6.92 ± 0.25 |
| small_mixed | 1 | 2.35 ± 0.03 | 2.42 ± 0.06 | **1.70 ± 0.01** | 1.99 ± 0.01 | 9.77 ± 0.88 | 8.62 ± 0.09 |
| small_mixed | 32 | 2.62 ± 0.12 | 2.42 ± 0.07 | **1.90 ± 0.03** | 2.02 ± 0.03 | 7.69 ± 0.28 | 7.87 ± 0.23 |
| small_mixed | 4096 | 2.45 ± 0.08 | 2.19 ± 0.02 | 1.84 ± 0.01 | **1.72 ± 0.02** | 7.39 ± 0.23 | 7.52 ± 0.14 |
| wide_mixed | 1 | 2.34 ± 0.04 | 2.38 ± 0.05 | **1.70 ± 0.03** | 1.97 ± 0.04 | 8.28 ± 0.16 | 8.39 ± 0.22 |
| wide_mixed | 32 | 2.50 ± 0.03 | 2.38 ± 0.06 | **1.88 ± 0.02** | 2.29 ± 0.03 | 7.60 ± 0.19 | 7.65 ± 0.21 |
| wide_mixed | 4096 | 2.37 ± 0.04 | 2.12 ± 0.02 | **1.87 ± 0.04** | 2.19 ± 0.01 | 7.40 ± 0.29 | 7.20 ± 0.14 |

Directions:

| case | n | integra | last_session | volatile_step | polar_horner | bevy_port | three |
|---|--:|--:|--:|--:|--:|--:|--:|
| direction | 1 | 8.32 ± 0.14 | 8.63 ± 0.13 | **7.87 ± 0.17** | 8.47 ± 0.16 | 19.29 ± 0.12 | 37.17 ± 1.04 |
| direction | 32 | 4.20 ± 0.23 | 4.51 ± 0.14 | 7.32 ± 0.16 | **3.96 ± 0.04** | 18.78 ± 0.30 | 37.96 ± 1.06 |
| direction | 4096 | 3.96 ± 0.06 | 4.41 ± 0.06 | 7.21 ± 0.20 | **3.94 ± 0.07** | 18.26 ± 0.23 | 38.19 ± 2.19 |

### Reading the tables

- **The barrier's gains** are on loops whose float work is light. Natively `asm_step` takes
  `unit`/4,096 from 0.99 to 0.85 ns, `words`/4,096 from 0.98 to 0.75, `colour` from 1.41 to 1.27,
  `jitter` from 3.46 to 3.00 and `particle` from 4.39 to 3.73 (`volatile_step` similar, 0.82 to
  0.85 on `unit` and `signed`); in V8 the volatile step takes `unit` from 1.43 to 1.10, `signed`
  from 1.30 to 0.98, `range` from 1.47 to 1.29, `words` from 1.27 to 0.85 and `colour` from 2.25 to
  1.86. Lone single draws move by under 0.07 ns, except `range` alone natively, which `asm_step`
  makes 11 to 16% slower (1.48 to 1.55 against 1.33 to 1.37; `volatile_step` 1 to 4% faster);
  lone loop bodies move both ways (natively `colour`/1 1.61 → 1.31 and `particle`/1 3.97 → 4.64
  under the volatile step).
- **Its losses** are where the lanes pay: `debris` natively 3.96 to 4.00 → 6.79 to 7.38 (every
  candidate, `selective` included: the `range` draw's barrier keeps the whole loop scalar), in V8
  5.59 to 5.63 → 9.07 to 9.18; `direction` 2.95 → 5.38 natively and 3.96 → 7.21 in V8 without the
  exemption; `range` batches of 32 natively 9 to 14% slower under either step (1.09 to 1.14
  against 1.00 to 1.01) and `signed`/32 13% slower under `asm_step`; in V8 `jitter` 4.16 → 5.17
  and `particle` 6.14 → 6.53 (SLP's packed pairs on a scalar loop cost more than the vectorized
  loop).
- **`asm_word`** (the state left an induction) gains less natively and is the worst form in V8: the
  volatile slot costs a store and a load and SLP still packs the hashes.
- **`boxed_step`** pays a spill per draw: 7 to 78% slower than the volatile step in V8.
- **Hashes**: natively the pure `asm` barrier (it still hoists `mix(seed)`) wins most rows by 2 to
  21% (`keyed` batches 16 to 21%, `pair_particle` 13%) and loses `pair`/32 by 10% and
  `unit(hash)`/32 by 6%; the volatile barrier loses `pair` by up to 84%. In V8 the only stable
  barrier, the volatile load, wins `mix` and `unit(hash)` (1.34 → 0.96, 1.50 → 1.29) and loses
  `pair`, `keyed` and `pair_particle` batches by 21 to 60%, because nothing hoists through it.
  The hashes stay as they are: an `asm!` cannot sit in a `const fn`, and no form wins every row.

### Real call sites

Traced with `rg` for `Rng`, `Random` and `random::` under `crates/` and `games/`:

- The generator (`Rng`, `kernel::Random`) draws in loops only while content is made: props
  (`plant.rs` branches, leaves, blades; `rock.rs`), hair strands and cards, settlement dressing
  and growth, terrain cover, details, ponds, erosion and sites, architecture, and sound synthesis
  (`synth.rs`: a `signed` per sample of noise, a `unit` per sample of crackle). Every one of those
  loops calls, pushes or branches, so neither vectorizer touches it; the only vector multiplies in
  a build of the audio and props crates are SLP's pair in `plant::build`. The rules draw single
  values per event through `kernel::Random`. `direction` is drawn by rocks and hair cards, one at a
  time.
- The stateless hashes run per frame in the web client's effects (`pair` per particle in weather
  splashes and streaks, element cells, smoke, bursts' `Dice::roll`, combat effects) and per cell in
  the rules (`keyed`, `unit`), again inside loops that call and push. The VFX crate has its own
  hash (`integra_vfx::eval::hash`).

A/B on the real ones (`/tmp/ab-arena`: `integra_audio::synth::render` of a second of the audio
bench's four-layer recipe, of white noise and of crackle; `integra_props::build` of the broadleaf,
coconut palm, beach grass, boulder and fern recipes at full detail), production against
`selective` patched into `random.rs` for the build and reverted, 12 interleaved rounds of 7 samples
under `quiet --pin 2` (before, 3.8 busy, load 9.4 20.5 25.6, cores 0 and 12; everything else kept
4.4 cores busy): every output identical (digest `14dfeea4ebcf9e4f`), the median per-round ratio
`selective`/production 0.99 for the four-layer sound, 1.02 to 1.09 for the rest, every ratio's
spread 0.5 to 2.0 on the shared host. No call site gains; none loses beyond the noise.

### Against the bar

On this machine rand's `SmallRng` no longer leads `unit`, `signed` or `range` batches natively
(1.11 to 1.37 against production's 0.95 to 1.02), but it leads two loop shapes: `words` batches
(0.84 against 0.97 and 0.98) and `colour`/4,096 (1.32 against 1.41). In V8 the `SmallRng` port leads
`words` (0.94 to 1.00 against 1.27 to 1.30), `colour` batches (1.76 to 1.81 against 2.25 to 2.41),
`particle` (5.72 to 6.59 against 6.14 to 7.15) and `jitter`/1 (4.72 against 5.36). A barrier closes
`words`/4,096 on both targets (`words`/32 natively only under the volatile step, to a tie) and
natively `colour`, and opens the losses above. Natively `below` alone trails rand's prepared
`Uniform` on `tiny`, 2¹⁶ + 1 and 2³² − 1 by 0.06 to 0.11 ns (1.31 to 1.36 against 1.22 to 1.30;
`tiny` inside the MADs) and in batches of 4,096 of those bounds by 0.05 to 0.08 (0.98 to 1.06
against 0.93 to 1.00); `asm_step` levels them and loses the batches of 32 (1.13 to 1.14 against
1.08). Those rows go to the ledger's *Below the bar*; the earlier session's machine had them level
or ahead, so they are a property of the core as much as of the code.

The ledger's earlier float rows, re-run: natively `range` batches now lead or tie rand (0.97 to
1.01 against 0.98 to 1.04) and trail its prepared `Uniform` alone by 0.19 to 0.20 ns (1.33 to 1.37
against 1.14 to 1.17); in V8 `unit` batches take 1.43 to 1.45 against rand's 23-bit construction's
1.30 to 1.31 and `range` batches 1.47 to 1.52 against rand's port's 1.32 to 1.36. `below` and
`range_u32` in V8 still trail rand's biased Canon port on small bounds (alone 2.28 to 2.36 against
1.96 to 2.02, batches 1.71 to 2.62 against 1.40 to 2.29) and lead it at large bounds (1.78 to 2.32
against 2.75 to 7.70).

### An open lead

A barrier on the public `next_u64` alone, with every draw keeping a private induction step, would
take the `words` rows on both targets (4,096 natively 0.98 → 0.75 to 0.83, V8 1.27 → 0.85, ahead of
`SmallRng`) and move no other shape. It was not taken: nothing in the engine or the game loops
over bare words (seeds, a palette pick, a byte), so it would add a second step to the generator
for the bench alone. If a caller ever fills a buffer with words, take it then.

### Sources

- LLVM, "Auto-Vectorization in LLVM" (the loop and SLP vectorizers),
  <https://llvm.org/docs/Vectorizers.html>; `LoopVectorizationLegality` refuses loops whose memory
  accesses are not simple (volatile or atomic) and calls it cannot widen (inline asm).
- Rust: `core::hint::black_box` ("best-effort", no guarantee), `core::ptr::read_volatile`, `asm!`
  options (`pure`, `nomem`) in the Rust Reference's inline assembly chapter.
- D. Lemire, SIMDxorshift (xorshift128+ in AVX2 lanes because AVX2 has no 64-bit multiply),
  <https://github.com/lemire/SIMDxorshift>.
- G. Steele, D. Lea, C. Flood (2014) and D. Blackman, S. Vigna (2021), as above.

## Bounded draws, float lattices and the generator against rand (sub-galaxy-h3ns, 2026-11-25)

The pass that closes the three random-number rows of the ledger's *Below the bar*, each with one
verdict and its evidence: `Rng::below`/`range_u32`, `Rng::range`/`unit`, and SplitMix64's loops
against rand's `SmallRng`.

### Verdicts

| Row | Verdict | Why, in one line |
|---|---|---|
| `below`, `range_u32` native, lone and batches of 32 | win | fewest instructions of every engine (28 and 19.7 against rand's prepared `Uniform` 37 and 21.4) and ahead or level in time |
| `below`, `range_u32` native, fixed small bounds in batches of 4,096 against rand's prepared `Uniform` | win (tie, fewer instructions) | production now advances the state in place (19 instructions against 21); inside the MADs in both quiet runs; its 64×64→128 `mul` still costs about 0.1 cycle a draw more than rand's `imul` |
| `below`, `range_u32` V8, small bounds | trade-off | the second 32×32 product of an exact draw from one word, against a branch taken for `n/2³²` of the words; production's rare path now inline (V8 spilled the loop around the call) |
| `range` native lone against rand's prepared `Uniform` | win | the bench gave the prepared `Uniform` its fields in registers; read from memory like everyone's bounds, `range` ties it (29 against 26 instructions, 1.93 ± 0.09 against 1.93 ± 0.13 ns) and integra's own prepared form, `low + span·unit()`, leads it (26 instructions, 1.73 ± 0.16) |
| `unit`, `range` V8 batches | cheaper contract | rand's 23-bit construction draws half of `unit`'s documented lattice and refuses empty and reversed ranges; rand's construction brought to 24 bits is behind integra (22.2 and 23.4 instructions a draw against 19.8) |
| SplitMix64 loops against `SmallRng` | cheaper contract | Xoshiro256++ keeps 32 bytes of sequential state and has no random access, stateless hash or keyed fork; brought to that contract (seeded per key) it takes 1.6 to 2.4× `pair`'s time (3.2 to 4.3× through rand's own `seed_from_u64`); no PractRand-clean counter-based mixer beats SplitMix64 on both targets |

### What changed

- **`bounded_halves` (wasm32): the rare path inline.** V8's wasm calling convention keeps no
  register across a call, so the out-of-line `redraw` (by value, as sub-paper-ukem had it) made
  TurboFan keep the loop's state, index and end in stack slots and reload them on every draw:
  the fixed-bound loop read the stack 16 times per iteration. Inline, V8 runs 37.3 instructions
  per draw of `tiny`/4,096 instead of 42.6, 41.5 instead of 55.4 on `small_mixed`, 50.0 instead
  of 54.4 alone (counted, below). The same draws and words (`verify_exact`, checksum
  `9bb3e00d6a786084` on both targets). sub-paper-ukem's 275HX table had the out-of-line form
  ahead in V8 batches; it does not reproduce on the i9-11900H, where the inline form leads every
  V8 row in both quiet passes (column `lemire64_halves` below is the previous form).
- **`bounded_wide` (native): the rare path `cold_path` and its state through `black_box`.** LLVM
  fed the redraw loop from the state before the first word (`old + 2·GOLDEN`), so a caller's loop
  kept both states and copied one back each draw (`lea r13,[r15+rbp]` … `mov rbp,r13`). Laundering
  the state on the rare path only makes the state after the first word all the redraws need, and
  the loop advances it in place with one `add`, rand's shape: 19.0 instructions per batched draw
  instead of 20.0, 28 alone instead of 30. The rare path pays a stack round trip it takes under
  once in 2³² draws; the same draws and words.
- **The bench.** A lone draw now reads its bound through a reference (`*black_box(&n)`,
  `black_box(&bounds)`), and rand's prepared `Uniform`, which kept its fields in registers across
  lone calls while every other engine reloaded its bound, now reads them the same way (29 → 37
  instructions a lone draw). `RANDOM_COUNTERS` prints instructions, cycles and branch misses per
  element (`perf_event_open`). New engines: rand's `unbiased` Canon (`rand_unbiased`, checked
  against rand 0.10.3 built with that feature on 11 million draws, words included), Canon's
  method exact on whole words (`canon_exact`), the one-product forms `lemire64_top_inline` and
  `lemire64_split26`/`30`, `lemire64_loop`, `lemire64_cold`, `lemire64_laundered`; rand's float
  construction brought to 24 bits (`exponent24`, `exponent24_f64`, `rand_range24`) and integra's
  prepared range (`integra_prepared`); five other counter-based mixers and Xoshiro256++/rand
  seeded per key (`xoshiro_keyed`, `rand_keyed`) in the loop family.

### Method

Machine: Intel Core i9-11900H (`/proc/cpuinfo` in this sandbox), WSL2, shared with other
sandboxes (load 3 to 46 during the session). Rust 1.100.0, Node 24.22.1, three.js 0.187.0 and
PlayCanvas 2.24.3 from npm (`/work/refs` is empty here). Arenas built as before (a throwaway
`/tmp` crate on the bench sources, `[profile.dev] opt-level = 3`; WASM by `rustc --target
wasm32-unknown-unknown -C opt-level=3 -C target-feature=+simd128`). Every table is one
`quiet --pin 2 --wait 1800` run per family and target, 15 interleaved samples of at least 10 ms,
median ± MAD in ns per draw or element; the conditions each ran under are given with it.

Instruction counts are exact. Natively they come from the arena's `RANDOM_COUNTERS`
(instructions per element, the medians of the timed passes). In V8 a probe launcher counted a
whole `node` process with `inherit` set (`/tmp`, not kept), twice per engine with 2 and 8 million
more draws after the same warm-up, and divided the difference: tiering, compiling and start-up
cancel. The hot loops were read with `objdump` natively and `node --print-wasm-code` (the
TurboFan code after a real tier-up) in V8. PractRand 0.96 (`RNG_test stdin64`, core tests,
standard folding) ran on each generator's words to 2³⁶ bytes.

### Bounded integers natively

Quiet run, 2.6 cores busy elsewhere (cores 13 and 14); `integra` is production now,
`previous form` production before this session (`lemire64`):

| case | n | integra | previous form | rand_prepared | rand | rand_uniform | rand_small | lemire32 | canon_exact | lemire64_top_inline |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | **1.38 ± 0.09** | 1.43 ± 0.10 | 1.66 ± 0.11 | 1.62 ± 0.06 | 1.95 ± 0.13 | 1.86 ± 0.05 | 1.52 ± 0.16 | 1.64 ± 0.08 | 1.66 ± 0.08 |
| tiny | 32 | 1.18 ± 0.05 | 1.12 ± 0.04 | 1.14 ± 0.02 | 1.18 ± 0.05 | **1.10 ± 0.04** | 1.23 ± 0.03 | 1.18 ± 0.05 | 1.19 ± 0.04 | 1.28 ± 0.04 |
| tiny | 4096 | 1.09 ± 0.10 | 1.15 ± 0.14 | 1.08 ± 0.08 | 1.10 ± 0.10 | **1.01 ± 0.08** | 1.22 ± 0.13 | 1.13 ± 0.17 | 1.19 ± 0.19 | 1.31 ± 0.11 |
| above_2^16 | 1 | **1.44 ± 0.17** | 1.53 ± 0.14 | 1.78 ± 0.13 | 1.67 ± 0.12 | 2.02 ± 0.19 | 1.97 ± 0.15 | 1.50 ± 0.13 | 1.69 ± 0.15 | 1.75 ± 0.21 |
| above_2^16 | 32 | 1.13 ± 0.02 | 1.13 ± 0.06 | 1.15 ± 0.07 | 1.14 ± 0.02 | **1.09 ± 0.03** | 1.21 ± 0.03 | 1.22 ± 0.09 | 1.21 ± 0.06 | 1.25 ± 0.03 |
| above_2^16 | 4096 | 1.65 ± 0.30 | 1.46 ± 0.27 | 1.88 ± 0.35 | 1.72 ± 0.35 | 1.61 ± 0.29 | 1.86 ± 0.21 | **1.42 ± 0.26** | 1.61 ± 0.30 | 1.69 ± 0.35 |
| above_2^31 | 1 | **1.60 ± 0.16** | 1.66 ± 0.07 | 12.08 ± 0.78 | 7.33 ± 0.38 | 12.57 ± 1.12 | 8.02 ± 0.29 | 12.35 ± 0.77 | 7.50 ± 0.33 | 7.50 ± 0.38 |
| above_2^31 | 32 | 1.41 ± 0.11 | **1.34 ± 0.08** | 11.20 ± 0.42 | 6.47 ± 0.17 | 11.25 ± 0.53 | 5.52 ± 0.22 | 11.65 ± 0.99 | 6.77 ± 0.22 | 6.53 ± 0.36 |
| above_2^31 | 4096 | **1.01 ± 0.06** | 1.04 ± 0.05 | 9.17 ± 0.32 | 5.15 ± 0.13 | 9.30 ± 0.59 | 4.24 ± 0.16 | 9.44 ± 0.37 | 5.10 ± 0.27 | 5.09 ± 0.29 |
| near_2^32 | 1 | 1.66 ± 0.15 | **1.61 ± 0.10** | 1.89 ± 0.07 | 3.01 ± 0.15 | 2.11 ± 0.06 | 3.26 ± 0.22 | 2.14 ± 0.12 | 2.79 ± 0.15 | 2.19 ± 0.19 |
| near_2^32 | 32 | 1.42 ± 0.05 | 1.38 ± 0.09 | 1.41 ± 0.07 | 2.55 ± 0.10 | **1.34 ± 0.09** | 2.96 ± 0.13 | 1.86 ± 0.08 | 2.30 ± 0.09 | 1.80 ± 0.14 |
| near_2^32 | 4096 | **1.25 ± 0.07** | 1.37 ± 0.06 | 1.31 ± 0.13 | 2.44 ± 0.14 | 1.26 ± 0.08 | 3.08 ± 0.12 | 1.89 ± 0.18 | 2.40 ± 0.25 | 1.78 ± 0.14 |
| small_mixed | 1 | **1.65 ± 0.14** | 1.78 ± 0.11 | 2.32 ± 0.15 | 2.08 ± 0.20 | 2.44 ± 0.12 | 2.34 ± 0.24 | 1.71 ± 0.08 | 2.14 ± 0.10 | 2.00 ± 0.12 |
| small_mixed | 32 | **1.43 ± 0.07** | 1.49 ± 0.07 | 2.01 ± 0.09 | 1.80 ± 0.08 | 2.02 ± 0.21 | 1.83 ± 0.11 | 1.65 ± 0.10 | 1.72 ± 0.12 | 1.94 ± 0.10 |
| small_mixed | 4096 | 1.24 ± 0.13 | **1.21 ± 0.06** | 2.00 ± 0.29 | 1.47 ± 0.09 | 1.82 ± 0.17 | 1.58 ± 0.13 | 1.38 ± 0.14 | 1.42 ± 0.13 | 1.67 ± 0.11 |
| wide_mixed | 1 | **1.57 ± 0.10** | 1.72 ± 0.10 | 2.33 ± 0.11 | 1.99 ± 0.07 | 2.33 ± 0.14 | 2.34 ± 0.11 | 1.67 ± 0.06 | 2.02 ± 0.11 | 1.96 ± 0.11 |
| wide_mixed | 32 | **1.43 ± 0.08** | 1.46 ± 0.04 | 2.08 ± 0.14 | 2.04 ± 0.14 | 2.12 ± 0.06 | 1.90 ± 0.14 | 1.92 ± 0.13 | 1.97 ± 0.08 | 2.07 ± 0.11 |
| wide_mixed | 4096 | **1.25 ± 0.15** | 1.27 ± 0.13 | 2.13 ± 0.07 | 2.20 ± 0.21 | 2.12 ± 0.12 | 1.99 ± 0.17 | 2.18 ± 0.11 | 1.93 ± 0.08 | 2.30 ± 0.25 |

Instructions and cycles per draw, same run (`RANDOM_COUNTERS`):

| case | n | integra | previous form | rand_prepared | rand | rand_small | lemire32 | canon_exact |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 28.0 / 5.77 | 30.0 / 6.00 | 37.0 / 7.00 | 35.0 / 7.00 | 40.0 / 8.01 | 31.0 / 6.05 | 34.0 / 7.03 |
| tiny | 32 | 19.7 / 5.17 | 20.8 / 5.01 | 21.4 / 5.11 | 23.8 / 5.31 | 22.1 / 5.93 | 22.6 / 5.35 | 23.7 / 5.43 |
| tiny | 4096 | 19.0 / 4.48 | 20.0 / 4.66 | 21.0 / 4.50 | 23.0 / 4.51 | 21.0 / 5.05 | 22.0 / 4.28 | 23.0 / 4.64 |
| above_2^16 | 1 | 28.0 / 5.69 | 30.0 / 6.01 | 37.0 / 7.00 | 35.0 / 7.02 | 40.0 / 8.01 | 31.0 / 6.01 | 34.0 / 7.01 |
| above_2^16 | 32 | 19.7 / 5.14 | 20.8 / 5.19 | 21.4 / 5.87 | 23.8 / 5.79 | 22.1 / 6.71 | 22.6 / 5.36 | 23.7 / 5.60 |
| above_2^16 | 4096 | 19.0 / 4.67 | 20.0 / 4.90 | 21.0 / 4.98 | 23.0 / 4.91 | 21.0 / 5.99 | 22.0 / 4.48 | 23.0 / 4.96 |
| above_2^31 | 1 | 28.0 / 5.75 | 30.0 / 6.07 | 53.0 / 44.18 | 44.5 / 27.64 | 50.5 / 30.39 | 53.0 / 45.92 | 43.0 / 27.83 |
| above_2^31 | 32 | 19.7 / 5.19 | 20.8 / 5.07 | 37.4 / 42.69 | 31.7 / 25.27 | 30.6 / 21.04 | 44.1 / 44.13 | 29.2 / 24.12 |
| above_2^31 | 4096 | 19.0 / 4.48 | 20.0 / 4.67 | 37.0 / 41.92 | 31.0 / 24.75 | 29.5 / 19.60 | 43.5 / 42.85 | 28.5 / 23.20 |
| near_2^32 | 1 | 28.0 / 5.71 | 30.0 / 6.13 | 37.0 / 7.26 | 54.0 / 12.33 | 61.0 / 12.60 | 37.0 / 8.24 | 52.0 / 10.38 |
| near_2^32 | 32 | 19.7 / 5.12 | 20.8 / 5.07 | 21.4 / 5.22 | 39.7 / 9.25 | 39.1 / 10.96 | 27.6 / 6.66 | 34.7 / 8.70 |
| near_2^32 | 4096 | 19.0 / 4.65 | 20.0 / 4.75 | 21.0 / 4.46 | 39.0 / 9.14 | 38.0 / 10.84 | 27.0 / 6.13 | 34.0 / 9.97 |
| small_mixed | 1 | 28.0 / 6.40 | 30.0 / 6.09 | 37.0 / 8.35 | 35.0 / 7.59 | 40.0 / 8.14 | 31.0 / 6.27 | 34.0 / 7.35 |
| small_mixed | 32 | 20.8 / 5.12 | 21.9 / 5.26 | 29.8 / 7.18 | 28.8 / 6.58 | 27.1 / 6.38 | 23.8 / 5.68 | 26.8 / 5.98 |
| small_mixed | 4096 | 20.0 / 5.40 | 21.0 / 4.62 | 29.0 / 6.33 | 28.0 / 5.40 | 26.0 / 5.51 | 23.0 / 6.02 | 26.0 / 5.08 |
| wide_mixed | 1 | 28.0 / 6.12 | 30.0 / 6.08 | 37.0 / 8.15 | 35.0 / 7.17 | 40.0 / 8.08 | 31.0 / 6.11 | 34.0 / 7.23 |
| wide_mixed | 32 | 20.8 / 5.09 | 21.9 / 5.32 | 30.0 / 7.67 | 29.3 / 7.40 | 27.6 / 7.11 | 24.2 / 7.08 | 27.2 / 7.04 |
| wide_mixed | 4096 | 20.0 / 4.31 | 21.0 / 4.52 | 29.4 / 7.52 | 28.9 / 8.10 | 26.8 / 6.92 | 23.8 / 7.80 | 26.6 / 7.28 |

A second quiet run (7.1 cores busy elsewhere, cores 12 and 15) agrees: across both, on the six
fixed-bound batch rows production and rand's prepared `Uniform` each led six times, every gap
inside the MADs (`tiny`/4,096 1.09 ± 0.10 against 1.08 ± 0.08, and 1.31 ± 0.07 against
1.25 ± 0.03).

Native production now runs the fewest instructions of every exact or inexact engine on every
row: 28 alone (rand's prepared `Uniform` 37, `random_range` 35 to 54, `SmallRng` 40 to 61), 19.7
in batches of 32 (21.4) and 19.0 in batches of 4,096 (21.0). Alone and in batches of 32 it leads
or ties in time; at 2³¹ + 1 it leads rand's prepared `Uniform`, which rejects nearly half its
words, by 8 to 9×.

The batches of 4,096 at fixed small bounds were the open native row. Read instruction by
instruction, rand's prepared loop (21 instructions) and production's previous one (20) both came
to 21 uops by llvm-mca (`-mcpu=tigerlake`, 5.02 cycles an iteration each), yet production took
4.67 to 4.80 cycles a draw against 4.38 in every counted run. Both loops were rebuilt as `asm`
in one probe (`/tmp`), each exactly as compiled, with two variants, and timed interleaved on one
quiet core (minimum of 15 samples, five processes):

| loop | cycles per draw |
|---|--:|
| production before, as compiled (`lea`, `mul`, the state copied back at the latch) | 4.663 to 4.684 |
| the same with `imul`+`mov`+`shr` for the `mul` (not exact: the instruction's cost) | 4.548 to 4.557 |
| production's arithmetic in rand's shape (state advanced in place: production now) | 4.465 to 4.478 |
| rand's prepared `Uniform`, as compiled | 4.367 to 4.397 |

Two things cost production the row: the copy of the state at the latch (0.20 cycle a draw, now
gone) and the 64×64→128 `mul` (two uops, its high half after four cycles) where rand's 32-bit
method needs one `imul` (0.09 to 0.12 cycle). The `mul` is what exactness from one word costs:
the draw is the top 32 bits of a 96-bit product, so it needs either that multiply, two 32×32
products (`lemire64_halves*`, 28 instructions), or one product and a branch taken for `n/2³²` of
the words (`lemire64_top_inline`, 24 instructions, half its branches missed at 2³¹ + 1). rand's
method on the same words (`lemire32`) rejects `2³² mod n` of them: 1.13 ns at `tiny`/4,096 and
9.4 to 12.4 at 2³¹ + 1. In time the row is now a tie inside the MADs in both quiet runs with two
instructions fewer, which is the ledger's bar for a win; the replica says production's loop is
still 2% behind rand's in cycles, and that the `mul` is why.

### Bounded integers in V8

Quiet run, 4.0 cores busy elsewhere (cores 9 and 10):

| case | n | integra | previous form | rand_port | rand_unbiased | canon_exact | lemire64_top_inline | lemire64_split26 | lemire32 | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 3.88 ± 0.42 | 3.91 ± 0.33 | 3.18 ± 0.29 | 4.22 ± 0.37 | 3.32 ± 0.29 | 3.31 ± 0.31 | 3.49 ± 0.26 | **2.96 ± 0.27** | 12.89 ± 1.04 | 13.81 ± 1.30 |
| tiny | 32 | 3.24 ± 0.55 | 4.40 ± 0.84 | 3.17 ± 0.59 | 4.20 ± 0.69 | 3.55 ± 0.67 | 3.15 ± 0.68 | 3.06 ± 0.61 | **2.90 ± 0.53** | 14.70 ± 3.67 | 14.53 ± 3.22 |
| tiny | 4096 | 2.48 ± 0.16 | 3.75 ± 0.68 | **2.20 ± 0.20** | 2.70 ± 0.49 | 2.34 ± 0.20 | 2.50 ± 0.34 | 2.21 ± 0.26 | 2.66 ± 0.51 | 12.80 ± 2.08 | 11.55 ± 1.22 |
| above_2^16 | 1 | 3.36 ± 0.58 | 3.59 ± 0.31 | 2.85 ± 0.36 | 3.62 ± 0.45 | 3.50 ± 0.50 | 3.00 ± 0.28 | 3.05 ± 0.30 | **2.66 ± 0.14** | 12.61 ± 1.51 | 11.86 ± 1.07 |
| above_2^16 | 32 | 2.75 ± 0.20 | 3.34 ± 0.37 | 2.43 ± 0.26 | 3.10 ± 0.19 | 2.54 ± 0.18 | 2.54 ± 0.43 | **2.19 ± 0.27** | 2.53 ± 0.23 | 12.40 ± 1.97 | 12.01 ± 0.71 |
| above_2^16 | 4096 | 2.22 ± 0.10 | 4.01 ± 0.57 | 2.24 ± 0.36 | 2.39 ± 0.30 | **2.16 ± 0.18** | 2.50 ± 0.55 | 2.33 ± 0.51 | 2.59 ± 0.46 | 11.15 ± 1.08 | 13.06 ± 2.06 |
| above_2^31 | 1 | 3.04 ± 0.35 | 3.15 ± 0.32 | 10.18 ± 0.98 | 13.45 ± 1.81 | 10.33 ± 1.57 | 10.52 ± 0.99 | **3.00 ± 0.59** | 15.91 ± 1.20 | 11.73 ± 1.76 | 11.59 ± 2.06 |
| above_2^31 | 32 | 3.55 ± 0.39 | 4.33 ± 0.45 | 9.90 ± 0.48 | 15.21 ± 1.17 | 9.72 ± 0.62 | 9.72 ± 0.19 | **3.26 ± 0.41** | 17.61 ± 0.98 | 17.18 ± 2.94 | 17.08 ± 2.38 |
| above_2^31 | 4096 | **2.07 ± 0.10** | 2.80 ± 0.28 | 7.72 ± 0.57 | 11.96 ± 0.96 | 7.77 ± 0.51 | 7.73 ± 0.56 | 2.33 ± 0.18 | 13.18 ± 1.18 | 11.16 ± 1.75 | 10.50 ± 0.95 |
| near_2^32 | 1 | 3.47 ± 0.14 | 3.56 ± 0.18 | 4.71 ± 0.40 | 12.82 ± 0.57 | 4.25 ± 0.43 | 3.85 ± 0.35 | 3.75 ± 0.13 | **3.45 ± 0.28** | 17.54 ± 6.01 | 13.97 ± 0.56 |
| near_2^32 | 32 | **2.42 ± 0.32** | 2.80 ± 0.24 | 4.13 ± 0.41 | 10.11 ± 0.74 | 3.07 ± 0.31 | 3.19 ± 0.19 | 2.66 ± 0.26 | 2.72 ± 0.20 | 11.00 ± 0.87 | 10.85 ± 1.43 |
| near_2^32 | 4096 | **2.13 ± 0.22** | 2.80 ± 0.27 | 4.00 ± 0.20 | 9.86 ± 0.72 | 2.78 ± 0.40 | 3.18 ± 0.36 | 2.36 ± 0.07 | 2.47 ± 0.16 | 11.38 ± 1.12 | 10.54 ± 1.14 |
| small_mixed | 1 | 3.26 ± 0.39 | 3.68 ± 0.47 | 2.81 ± 0.40 | 3.78 ± 0.38 | 3.23 ± 0.65 | 2.90 ± 0.32 | 3.06 ± 0.22 | **2.75 ± 0.20** | 13.09 ± 2.12 | 11.99 ± 2.07 |
| small_mixed | 32 | 2.62 ± 0.21 | 3.49 ± 0.34 | 2.66 ± 0.31 | 2.77 ± 0.28 | 2.88 ± 0.30 | 2.63 ± 0.12 | 3.05 ± 0.33 | **2.24 ± 0.23** | 11.80 ± 0.95 | 11.03 ± 0.53 |
| small_mixed | 4096 | 2.71 ± 0.31 | 3.65 ± 0.26 | 2.68 ± 0.26 | 2.79 ± 0.23 | 2.94 ± 0.41 | 2.72 ± 0.29 | 3.02 ± 0.18 | **2.32 ± 0.09** | 12.96 ± 1.17 | 12.37 ± 1.30 |
| wide_mixed | 1 | 3.56 ± 0.34 | 4.03 ± 0.40 | 3.11 ± 0.33 | 3.92 ± 0.41 | 3.23 ± 0.27 | 3.12 ± 0.51 | 3.15 ± 0.36 | **2.88 ± 0.25** | 14.05 ± 1.14 | 13.06 ± 1.21 |
| wide_mixed | 32 | 2.66 ± 0.16 | 3.75 ± 0.48 | 3.13 ± 0.16 | 3.39 ± 0.20 | 3.08 ± 0.13 | 2.93 ± 0.14 | 2.72 ± 0.17 | **2.55 ± 0.15** | 12.99 ± 1.01 | 11.76 ± 1.04 |
| wide_mixed | 4096 | **2.27 ± 0.20** | 3.13 ± 0.12 | 3.10 ± 0.18 | 3.40 ± 0.23 | 2.98 ± 0.19 | 2.93 ± 0.12 | 3.40 ± 0.18 | 2.80 ± 0.16 | 11.31 ± 1.27 | 10.48 ± 0.95 |

V8 instructions per draw (counted):

| case | n | previous form | production | rand (Canon) | `canon_exact` | `rand_unbiased` | `lemire64_top_inline` | `lemire64_split26` | `lemire32` |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| tiny | 1 | 54.4 | 50.0 | 48.5 | 48.1 | — | 46.9 | 49.3 | — |
| tiny | 4096 | 42.6 | 37.3 | 32.2 to 33.0 | 34.3 | 37.6 | 34.0 to 34.4 | 31.3 | 32.7 |
| small_mixed | 4096 | 55.4 | 41.1 to 41.5 | 39.9 to 41.0 | 43.4 | 44.6 | 40.4 | 45.6 | 33.7 |
| above_2^31 | 4096 | 42.3 | 37.2 | 44.0 | 40.1 | 47.7 | 39.8 | — | 53.2 |

Production now leads rand's Canon port at every large and log-uniform bound and three.js and
PlayCanvas everywhere (4 to 5×), ties it inside the MADs in batches of small bounds and trails it alone by 0.3 to
0.8 ns (both quiet passes). Canon is biased (below), so the fair opponent is Canon made exact, and
the ledger's rule says: if that port beats integra, adopt its strategy. It does beat production
on small bounds alone (`canon_exact` 3.32 ± 0.29 against 3.88 ± 0.42), and its strategy cannot
be adopted without losing elsewhere, because it is one multiply and a data-dependent branch:

- **One product and a branch** (`canon_exact`, `lemire64_top_inline`, rand's own `unbiased`):
  the top half's 32×32 product decides alone unless its low half falls within `n` of 2³², so the
  branch is taken for `n/2³²` of the words. Natively the counters show it: 0.50 branch misses a
  draw at 2³¹ + 1 for each of them, none for production. In V8 they take 7.7 to 15 ns there
  against production's 2.1 to 3.6, and they lose the log-uniform batches (2.93 to 3.40 against
  2.27).
- **A branch on the bound first** (`lemire64_split26`, `30`): one product below 2²⁶, two above.
  A fixed or a small bound predicts it, and it is the fastest exact form on fixed small batches
  (31.3 instructions, 2.21 ± 0.26 at `tiny`/4,096); a bound drawn from all 32 octaves takes the
  wide branch for 6 of them at random (19% of draws): 3.40 ± 0.18 against production's 2.27 at
  `wide_mixed`/4,096, and in the per-draw-bound loop V8 keeps both paths' registers live (45.6
  instructions at `small_mixed`).
- **Two products, no data-dependent branch** (production): exact for every bound from one word,
  the redraw under one word in 2³²; it pays the second product's four instructions on small
  bounds.

No form leads every row; the trade-off is the second product against a branch whose miss rate is
`min(n/2³², 1 − n/2³²)` per draw (or the bound's spread, gated). rand's prepared `Uniform`
strategy (`lemire32`) leads the small-bound rows here too and loses 2³¹ + 1 by 5 to 6×, as
natively. The arena keeps all of them.

**Canon's bias, exactly.** rand 0.10.3's `random_range(0..n)` for `u32`
(`sample_single_inclusive`, Canon's method) computes `⌊W·n/2⁶⁴⌋` for `W` the two 32-bit words
`w₁·2³² + w₂` (`w₂` drawn only when `w₁·n`'s low half is above `2³² − n`, when the result cannot
otherwise be known): checked by enumerating every pair at 8-bit words for six bounds. So a value
gets `⌊2⁶⁴/n⌋` or `⌈2⁶⁴/n⌉` of the 2⁶⁴ pairs: at `n = 3`, value 0 gets 6,148,914,691,236,517,206
and values 1 and 2 get 6,148,914,691,236,517,205 each; at `n = 1000`, 616 values get
18,446,744,073,709,552 and 384 get 18,446,744,073,709,551; at `n = 65,537`, one value gets
281,470,681,808,896 and the other 65,536 get 281,470,681,808,895. `below`'s contract is "every
value equally likely". rand's prepared `Uniform` is exact (32-bit Lemire, threshold
precomputed), and so is its `unbiased` feature.

### Floats

Native, quiet run with 3.8 cores busy elsewhere (cores 5 and 7):

| case | n | integra | integra_prepared | rand_prepared | rand | exponent23 | exponent24_f64 | rand_port | rand_range24 | rand_small |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| unit | 1 | 1.48 ± 0.06 | — | — | 1.55 ± 0.13 | **1.42 ± 0.08** | 2.05 ± 0.15 | — | — | 2.34 ± 0.35 |
| unit | 32 | 1.15 ± 0.10 | — | — | 1.19 ± 0.09 | **1.15 ± 0.03** | 1.54 ± 0.14 | — | — | 1.39 ± 0.09 |
| unit | 4096 | 1.13 ± 0.10 | — | — | **1.09 ± 0.06** | 1.21 ± 0.10 | 1.35 ± 0.09 | — | — | 1.23 ± 0.09 |
| signed | 1 | 1.60 ± 0.08 | — | 1.85 ± 0.23 | 1.92 ± 0.14 | — | — | **1.57 ± 0.14** | — | 2.33 ± 0.13 |
| signed | 32 | 1.44 ± 0.16 | — | 1.56 ± 0.10 | 1.46 ± 0.06 | — | — | **1.35 ± 0.05** | — | 1.81 ± 0.11 |
| signed | 4096 | 1.38 ± 0.15 | — | 1.46 ± 0.10 | **1.32 ± 0.10** | — | — | 1.35 ± 0.07 | — | 1.63 ± 0.11 |
| range | 1 | 1.93 ± 0.09 | **1.73 ± 0.16** | 1.93 ± 0.13 | 2.52 ± 0.19 | — | — | 2.02 ± 0.15 | 6.53 ± 0.32 | 3.10 ± 0.24 |
| range | 32 | 1.25 ± 0.11 | 1.21 ± 0.10 | **1.17 ± 0.07** | 1.28 ± 0.13 | — | — | 1.20 ± 0.09 | 1.44 ± 0.17 | 1.67 ± 0.14 |
| range | 4096 | 1.13 ± 0.05 | 1.11 ± 0.05 | 1.14 ± 0.03 | **1.10 ± 0.04** | — | — | 1.13 ± 0.03 | 1.26 ± 0.05 | 1.27 ± 0.03 |
| range_negative | 1 | 1.70 ± 0.14 | **1.57 ± 0.07** | 1.74 ± 0.10 | 2.37 ± 0.17 | — | — | 1.76 ± 0.11 | 5.92 ± 0.24 | 2.73 ± 0.11 |
| range_negative | 32 | 1.21 ± 0.04 | **1.20 ± 0.06** | 1.20 ± 0.05 | 1.27 ± 0.08 | — | — | 1.21 ± 0.04 | 1.43 ± 0.11 | 1.72 ± 0.09 |
| range_negative | 4096 | 1.49 ± 0.05 | **1.47 ± 0.17** | 1.56 ± 0.14 | **1.47 ± 0.23** | — | — | 1.51 ± 0.08 | 1.70 ± 0.17 | 1.64 ± 0.07 |
| range_zero | 1 | 2.18 ± 0.29 | **2.08 ± 0.27** | — | — | — | — | — | — | — |
| range_zero | 32 | 1.63 ± 0.13 | **1.61 ± 0.17** | — | — | — | — | — | — | — |
| range_zero | 4096 | **1.48 ± 0.14** | 1.49 ± 0.13 | — | — | — | — | — | — | — |
| range_reversed | 1 | 2.32 ± 0.22 | **1.93 ± 0.20** | — | — | — | — | — | — | — |
| range_reversed | 32 | 1.42 ± 0.07 | **1.41 ± 0.12** | — | — | — | — | — | — | — |
| range_reversed | 4096 | **1.58 ± 0.16** | 1.61 ± 0.16 | — | — | — | — | — | — | — |
| range_huge | 1 | 2.62 ± 0.45 | 2.61 ± 0.54 | **2.47 ± 0.32** | 3.19 ± 0.58 | — | — | 2.99 ± 0.97 | 7.68 ± 1.10 | 4.31 ± 0.43 |
| range_huge | 32 | 1.67 ± 0.26 | 1.64 ± 0.17 | 1.80 ± 0.30 | **1.63 ± 0.15** | — | — | 1.67 ± 0.14 | 1.98 ± 0.17 | 2.08 ± 0.22 |
| range_huge | 4096 | 1.48 ± 0.11 | **1.41 ± 0.09** | 1.56 ± 0.15 | 1.50 ± 0.19 | — | — | 1.45 ± 0.13 | 1.92 ± 0.34 | 1.61 ± 0.11 |

V8, quiet run with 5.4 cores busy elsewhere (cores 11 and 14):

| case | n | integra | integra_prepared | exponent23 | exponent24 | exponent24_f64 | rand_port | rand_range24 | math_random | three_seeded | three | playcanvas |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| unit | 1 | 2.51 ± 0.29 | — | **2.36 ± 0.13** | 9.04 ± 0.30 | 2.90 ± 0.20 | — | — | 13.60 ± 1.72 | 13.51 ± 0.67 | — | — |
| unit | 32 | 1.84 ± 0.16 | — | **1.79 ± 0.10** | 2.10 ± 0.19 | 2.54 ± 0.18 | — | — | 8.41 ± 0.88 | 11.66 ± 1.84 | — | — |
| unit | 4096 | 1.68 ± 0.10 | — | **1.62 ± 0.10** | 1.89 ± 0.10 | 2.19 ± 0.13 | — | — | 7.77 ± 0.42 | 10.00 ± 1.12 | — | — |
| signed | 1 | **1.93 ± 0.13** | — | — | — | — | 2.13 ± 0.15 | — | — | — | 10.40 ± 1.02 | 10.68 ± 0.79 |
| signed | 32 | 1.83 ± 0.14 | — | — | — | — | **1.82 ± 0.14** | — | — | — | 9.93 ± 1.46 | 9.74 ± 1.17 |
| signed | 4096 | **1.72 ± 0.19** | — | — | — | — | 1.74 ± 0.18 | — | — | — | 8.21 ± 0.60 | 8.38 ± 0.51 |
| range | 1 | **2.35 ± 0.17** | 2.51 ± 0.25 | — | — | — | 2.62 ± 0.18 | 8.53 ± 0.45 | — | — | 10.77 ± 0.74 | 10.65 ± 0.77 |
| range | 32 | 2.06 ± 0.16 | 2.10 ± 0.15 | — | — | — | **1.98 ± 0.27** | 2.32 ± 0.23 | — | — | 9.71 ± 0.57 | 9.84 ± 0.57 |
| range | 4096 | 2.10 ± 0.15 | 2.13 ± 0.12 | — | — | — | **1.85 ± 0.21** | 2.42 ± 0.27 | — | — | 10.52 ± 1.49 | 10.20 ± 1.72 |
| range_negative | 1 | 5.07 ± 1.18 | **4.50 ± 1.34** | — | — | — | 4.61 ± 0.86 | 11.38 ± 1.35 | — | — | 19.41 ± 4.53 | 22.00 ± 3.06 |
| range_negative | 32 | 2.31 ± 0.23 | 2.25 ± 0.14 | — | — | — | **1.83 ± 0.05** | 2.26 ± 0.17 | — | — | 10.80 ± 0.45 | 10.40 ± 0.58 |
| range_negative | 4096 | 2.12 ± 0.25 | 2.05 ± 0.14 | — | — | — | **1.99 ± 0.25** | 2.45 ± 0.24 | — | — | 11.56 ± 2.00 | 10.25 ± 1.59 |
| range_zero | 1 | 3.22 ± 0.51 | **2.79 ± 0.37** | — | — | — | — | — | — | — | 13.47 ± 1.60 | 13.94 ± 1.90 |
| range_zero | 32 | **2.26 ± 0.12** | 2.52 ± 0.30 | — | — | — | — | — | — | — | 12.15 ± 1.74 | 10.96 ± 0.78 |
| range_zero | 4096 | 1.94 ± 0.07 | **1.91 ± 0.06** | — | — | — | — | — | — | — | 9.75 ± 0.59 | 8.97 ± 0.31 |
| range_reversed | 1 | 2.38 ± 0.21 | **2.34 ± 0.12** | — | — | — | — | — | — | — | 10.28 ± 0.60 | 12.15 ± 1.55 |
| range_reversed | 32 | **3.08 ± 0.29** | 3.10 ± 0.36 | — | — | — | — | — | — | — | 17.00 ± 1.31 | 16.17 ± 2.03 |
| range_reversed | 4096 | **3.00 ± 0.43** | 3.16 ± 0.30 | — | — | — | — | — | — | — | 15.74 ± 2.28 | 15.71 ± 0.80 |
| range_huge | 1 | 5.35 ± 0.27 | 5.14 ± 0.55 | — | — | — | **4.49 ± 0.63** | 12.06 ± 0.66 | — | — | 21.27 ± 2.15 | 20.25 ± 2.80 |
| range_huge | 32 | 3.29 ± 0.19 | 3.28 ± 0.34 | — | — | — | **3.00 ± 0.15** | 3.56 ± 0.13 | — | — | 17.41 ± 0.79 | 17.87 ± 1.57 |
| range_huge | 4096 | 2.74 ± 0.55 | 2.39 ± 0.33 | — | — | — | **2.19 ± 0.37** | 2.55 ± 0.34 | — | — | 11.59 ± 1.97 | 13.03 ± 3.31 |

Instructions per draw:

| | native `unit`/4,096 | native `range`/1 | V8 `unit`/4,096 | V8 `range`/4,096 | V8 `range`/1 |
|---|--:|--:|--:|--:|--:|
| integra | 15.76 | 29 | 19.5 to 19.8 | 20.1 to 20.2 | 40.5 |
| integra's prepared range, `low + span·unit()` | — | 26 | — | 20.9 | 39.6 |
| rand's prepared `Uniform` | — | 26 | — | — | — |
| rand's 23-bit construction (`exponent23`, `rand_port`) | 15.76 | 35 | 18.4 to 18.5 | 18.7 | 43.6 to 44.0 |
| rand's construction at 24 bits (`exponent24`) | 19.51 | 35 | 22.2 | 23.2 | 43.5 |
| the same through binary64 (`exponent24_f64`) | 17.26 | — | 23.4 | — | — |

- **Native lone `range`** was a bench artifact. With the prepared `Uniform` read from memory as
  every bound is, `range` ties it (above) and runs 3 instructions more, all of them its
  contract's: the span `high − low` computed per call (the prepared object carries it), and
  `cvtsi2ss` with its dependency-breaking `xorps` for the 24-bit field where rand's 23-bit field
  takes `or`+`movd`. The like-for-like opponent of a prepared distribution is integra's prepared
  form, `low + span·rng.unit()` (the same bits as `range`): 26 instructions, rand's count, and
  1.73 ± 0.16 ns against 1.93 ± 0.13. rand's own unprepared `random_range` takes 45 instructions
  and 2.52 ns. Natively the 24-bit `unit` costs nothing: 15.76 instructions a batched draw, the
  same as rand's 23-bit construction.
- **V8 batches lose to a cheaper contract.** `unit`'s documented lattice is `k·2⁻²⁴` for the top
  24 bits `k`, each of the 2²⁴ values from 2⁴⁰ of the 2⁶⁴ words. rand's construction puts 23
  bits under a fixed exponent: each `j·2⁻²³` from 2⁹ of the 2³² top halves, so half the lattice
  (`range(0, 1)` never returns 2⁻²⁴; integra returns it with probability 2⁻²⁴). rand's
  `random_range` refuses `(5, −3)` and `(4, 4)` (empty-range panic) where `range` returns 5 and
  4; the game's data feeds `[min, max]` pairs to `range` (terrain cover, courses, settlement
  growth) and its JSON has 36 equal pairs. Brought to 24 bits rand's strategy is behind
  integra: no exponent trick holds 24 bits in an `f32`, so the 24th bit costs a second
  construction (`exponent24`: 22.2 instructions a draw in V8, 1.89 ± 0.10 ns against 1.68 ± 0.10)
  or binary64 (23.4, 2.19 ± 0.13), and `range` on it 23.2 instructions and 2.42 ± 0.27 against
  2.10 ± 0.15. The 23-bit form leads integra by 1.1 to 1.5 instructions a draw: in LLVM's
  vectorized loop the 24-bit conversion is `i32x4.add` (the signed offset that keeps V8 off its
  slow unsigned conversion), `f32x4.convert_i32x4_s`, a scale and `+½`, and V8 rematerialises
  each `v128` constant in the loop (three instructions each): 14 instructions per four draws
  against 9. Lone draws lead rand in V8 (40.5 against 43.6 instructions; 2.35 ± 0.17 against
  2.62 ± 0.18 ns).

### The generator

Counter-based mixers on the same Weyl counter (8 bytes, random access, the output function a
stateless hash), each in `generators.rs`, against Xoshiro256++ (rand's `SmallRng`):

| generator | per word | PractRand 0.96 to 2³⁶ bytes | native instructions, `words`/4,096 | V8 instructions, `words`/4,096 | V8, `jitter`/4,096 |
|---|---|---|--:|--:|--:|
| SplitMix64 (production; Stafford's mix 13) | 2 multiplies, 3 xor-shifts | no anomalies (308 results) | 16.76 | 18.0 | 53.7 |
| Moremur (Evensen 2019) | the same, other constants | no anomalies | 16.26 | 17.5 | 54.0 |
| rrmxmx (Evensen 2018) | 2 multiplies, 2 rotations, 2 xor-shifts | no anomalies | 21.26 | — | — |
| NASAM (Evensen 2020) | 2 multiplies, 2 rotations, 4 shifts | no anomalies | 22.76 | 22.2 | 70.1 |
| wyrand (wyhash final 4) | one 64×64→128 multiply, folded | no anomalies | 13.76 | 66.7 | 211.9 |
| xxHash3's avalanche | 1 multiply, 2 xor-shifts | **FAIL** at 2²⁹ bytes (Gap-16, p = 2.3·10⁻¹⁸) | 8.26 | 11.2 | 37.8 |
| Xoshiro256++ (rand's `SmallRng`) | 32 bytes of sequential state, no multiply | no anomalies | 14.51 | 21.8 | 93.9 |

Native, quiet run with 3.2 cores busy elsewhere (cores 7 and 13):

| case | n | integra | volatile_step | asm_step | selective | xoshiro | rand_small | mixer_moremur | mixer_rrmxmx | mixer_nasam | mixer_wyrand | asm | rand_keyed | xoshiro_keyed |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| words | 1 | 1.26 ± 0.08 | 1.30 ± 0.07 | 1.25 ± 0.10 | 1.22 ± 0.08 | 1.83 ± 0.12 | 1.96 ± 0.15 | 1.20 ± 0.08 | 1.42 ± 0.13 | 1.59 ± 0.15 | **1.01 ± 0.07** | — | — | — |
| words | 32 | 1.39 ± 0.21 | 1.12 ± 0.16 | 1.55 ± 0.31 | 1.55 ± 0.28 | 1.39 ± 0.19 | **1.09 ± 0.11** | 1.40 ± 0.16 | 1.81 ± 0.23 | 1.92 ± 0.27 | 1.12 ± 0.12 | — | — | — |
| words | 4096 | 1.25 ± 0.05 | 0.98 ± 0.04 | 0.96 ± 0.07 | 0.93 ± 0.10 | 1.10 ± 0.06 | 1.05 ± 0.05 | 1.26 ± 0.06 | 1.50 ± 0.08 | 1.61 ± 0.06 | **0.93 ± 0.05** | — | — | — |
| colour | 1 | 2.13 ± 0.09 | 1.82 ± 0.18 | **1.72 ± 0.13** | 1.84 ± 0.12 | 2.47 ± 0.20 | 2.39 ± 0.18 | 2.30 ± 0.23 | 2.29 ± 0.11 | 2.81 ± 0.23 | 1.75 ± 0.14 | — | — | — |
| colour | 32 | 1.78 ± 0.09 | 1.75 ± 0.06 | 1.73 ± 0.09 | 1.75 ± 0.09 | 1.99 ± 0.14 | 1.84 ± 0.13 | 1.78 ± 0.11 | 2.08 ± 0.10 | 2.47 ± 0.06 | **1.43 ± 0.04** | — | — | — |
| colour | 4096 | 2.01 ± 0.17 | 1.95 ± 0.32 | 1.81 ± 0.12 | 1.89 ± 0.26 | 1.96 ± 0.17 | 1.87 ± 0.07 | 1.86 ± 0.15 | 2.39 ± 0.19 | 2.93 ± 0.19 | **1.52 ± 0.13** | — | — | — |
| jitter | 1 | 4.40 ± 0.29 | 4.04 ± 0.22 | 4.11 ± 0.20 | 4.28 ± 0.18 | 6.18 ± 0.62 | 5.96 ± 0.30 | 4.28 ± 0.28 | 4.44 ± 0.30 | 6.02 ± 0.35 | **3.85 ± 0.18** | — | — | — |
| jitter | 32 | 4.69 ± 0.46 | 4.58 ± 0.34 | 4.39 ± 0.20 | 4.28 ± 0.23 | 5.18 ± 0.15 | 5.25 ± 0.30 | 4.85 ± 0.40 | 5.73 ± 0.42 | 6.28 ± 0.44 | **4.05 ± 0.24** | — | — | — |
| jitter | 4096 | 4.79 ± 0.30 | 4.04 ± 0.20 | 4.07 ± 0.28 | 3.98 ± 0.15 | 5.17 ± 0.22 | 5.05 ± 0.36 | 4.55 ± 0.19 | 5.45 ± 0.26 | 6.10 ± 0.35 | **3.92 ± 0.16** | — | — | — |
| particle | 1 | 5.26 ± 0.56 | 6.22 ± 0.49 | 5.40 ± 0.23 | 5.60 ± 0.36 | 7.92 ± 0.54 | 8.40 ± 0.52 | 5.61 ± 0.58 | 6.29 ± 0.51 | 7.89 ± 0.38 | **4.56 ± 0.74** | — | — | — |
| particle | 32 | 6.17 ± 0.43 | 5.27 ± 0.28 | 5.38 ± 0.24 | 5.28 ± 0.35 | 6.71 ± 0.46 | 6.48 ± 0.31 | 5.88 ± 0.31 | 7.47 ± 0.60 | 8.78 ± 0.71 | **5.01 ± 0.50** | — | — | — |
| particle | 4096 | 6.84 ± 0.39 | 5.94 ± 0.63 | 5.91 ± 0.45 | **5.64 ± 0.28** | 7.21 ± 0.30 | 7.22 ± 0.24 | 6.99 ± 0.75 | 8.60 ± 0.81 | 9.37 ± 0.42 | 5.65 ± 0.35 | — | — | — |
| debris | 1 | 12.66 ± 1.74 | 13.21 ± 1.62 | 12.51 ± 1.60 | 11.33 ± 1.52 | — | — | 12.20 ± 1.57 | 13.67 ± 1.83 | 15.51 ± 1.34 | **10.47 ± 1.83** | — | — | — |
| debris | 32 | 6.56 ± 0.51 | 12.53 ± 1.58 | 11.61 ± 1.32 | 11.32 ± 0.46 | — | — | 6.79 ± 0.35 | 7.60 ± 0.42 | 8.27 ± 0.51 | **5.69 ± 0.21** | — | — | — |
| debris | 4096 | 5.96 ± 0.46 | 10.59 ± 0.56 | 9.71 ± 0.47 | 9.96 ± 0.59 | — | — | 5.71 ± 0.31 | 6.28 ± 0.40 | 6.80 ± 0.59 | **5.03 ± 0.29** | — | — | — |
| mix | 1 | 1.37 ± 0.09 | — | — | — | — | — | — | — | — | — | **1.30 ± 0.04** | — | — |
| mix | 32 | **1.46 ± 0.08** | — | — | — | — | — | — | — | — | — | 1.50 ± 0.09 | — | — |
| mix | 4096 | 1.53 ± 0.17 | — | — | — | — | — | — | — | — | — | **1.44 ± 0.10** | — | — |
| unit_hash | 1 | **1.21 ± 0.07** | — | — | — | — | — | — | — | — | — | 1.34 ± 0.11 | — | — |
| unit_hash | 32 | **1.49 ± 0.10** | — | — | — | — | — | — | — | — | — | 1.61 ± 0.07 | — | — |
| unit_hash | 4096 | 1.28 ± 0.10 | — | — | — | — | — | — | — | — | — | **1.26 ± 0.05** | — | — |
| pair | 1 | 2.26 ± 0.20 | — | — | — | — | — | — | — | — | — | **1.95 ± 0.08** | 7.62 ± 0.46 | 4.00 ± 0.14 |
| pair | 32 | **1.34 ± 0.08** | — | — | — | — | — | — | — | — | — | 1.42 ± 0.04 | 5.59 ± 0.25 | 3.08 ± 0.21 |
| pair | 4096 | 1.39 ± 0.11 | — | — | — | — | — | — | — | — | — | **1.33 ± 0.11** | 6.01 ± 0.41 | 3.02 ± 0.17 |
| keyed | 1 | 3.97 ± 0.14 | — | — | — | — | — | — | — | — | — | **3.75 ± 0.19** | — | — |
| keyed | 32 | 3.47 ± 0.24 | — | — | — | — | — | — | — | — | — | **2.81 ± 0.17** | — | — |
| keyed | 4096 | 3.25 ± 0.37 | — | — | — | — | — | — | — | — | — | **2.62 ± 0.42** | — | — |
| pair_particle | 1 | **7.77 ± 0.30** | — | — | — | — | — | — | — | — | — | 7.82 ± 0.26 | 25.28 ± 1.60 | 14.01 ± 0.56 |
| pair_particle | 32 | 8.00 ± 0.49 | — | — | — | — | — | — | — | — | — | **7.23 ± 0.33** | 26.35 ± 2.56 | 13.19 ± 0.71 |
| pair_particle | 4096 | 7.88 ± 0.33 | — | — | — | — | — | — | — | — | — | **6.67 ± 0.26** | 25.29 ± 1.71 | 13.19 ± 0.85 |

V8, quiet run with 5.8 cores busy elsewhere (cores 7 and 9):

| case | n | integra | volatile_step | selective | xoshiro | mixer_moremur | mixer_rrmxmx | mixer_nasam | mixer_wyrand | volatile | xoshiro_keyed |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| words | 1 | 2.00 ± 0.18 | **1.85 ± 0.17** | 2.03 ± 0.23 | 2.39 ± 0.17 | 1.93 ± 0.15 | 1.92 ± 0.09 | 2.11 ± 0.15 | 4.25 ± 0.50 | — | — |
| words | 32 | 1.63 ± 0.11 | **1.07 ± 0.05** | 1.15 ± 0.13 | 1.26 ± 0.07 | 1.68 ± 0.07 | 1.99 ± 0.13 | 2.07 ± 0.10 | 4.08 ± 0.35 | — | — |
| words | 4096 | 1.61 ± 0.04 | **1.07 ± 0.02** | 1.11 ± 0.05 | 1.18 ± 0.10 | 1.61 ± 0.08 | 1.89 ± 0.13 | 2.03 ± 0.15 | 3.65 ± 0.21 | — | — |
| colour | 1 | **3.25 ± 0.25** | 3.61 ± 0.16 | 3.54 ± 0.12 | 3.37 ± 0.15 | 3.25 ± 0.16 | 3.37 ± 0.14 | 4.05 ± 0.29 | 6.28 ± 0.59 | — | — |
| colour | 32 | 3.02 ± 0.17 | **2.32 ± 0.17** | 2.55 ± 0.28 | 2.37 ± 0.30 | 3.03 ± 0.42 | 3.33 ± 0.32 | 3.77 ± 0.32 | 6.07 ± 0.69 | — | — |
| colour | 4096 | 3.63 ± 0.44 | **2.53 ± 0.32** | 2.73 ± 0.49 | 2.94 ± 0.54 | 3.49 ± 0.50 | 3.80 ± 0.25 | 4.20 ± 0.32 | 7.40 ± 2.04 | — | — |
| jitter | 1 | 10.48 ± 1.13 | 10.77 ± 0.66 | **10.31 ± 1.12** | 10.88 ± 1.60 | 11.09 ± 0.35 | 13.27 ± 0.38 | 13.94 ± 0.98 | 21.21 ± 4.19 | — | — |
| jitter | 32 | **5.47 ± 0.51** | 6.58 ± 0.20 | 6.77 ± 0.54 | 6.16 ± 0.34 | 5.62 ± 0.56 | 6.58 ± 0.35 | 7.60 ± 0.87 | 14.40 ± 1.89 | — | — |
| jitter | 4096 | 6.89 ± 1.25 | 8.35 ± 1.93 | 9.82 ± 2.52 | 7.12 ± 1.09 | **5.68 ± 0.59** | 6.95 ± 0.60 | 8.78 ± 1.01 | 18.83 ± 3.89 | — | — |
| particle | 1 | 14.36 ± 1.06 | 14.96 ± 0.88 | 14.57 ± 2.60 | **12.63 ± 2.71** | 13.22 ± 1.98 | 15.72 ± 1.24 | 17.94 ± 1.66 | 29.59 ± 4.20 | — | — |
| particle | 32 | 9.12 ± 0.67 | 9.07 ± 0.59 | 8.96 ± 0.32 | **8.61 ± 0.46** | 9.08 ± 1.03 | 10.54 ± 0.96 | 12.13 ± 1.14 | 21.43 ± 1.88 | — | — |
| particle | 4096 | **9.27 ± 1.18** | 12.65 ± 3.18 | 13.91 ± 1.96 | 11.43 ± 2.28 | 10.48 ± 2.29 | 13.15 ± 2.74 | 15.05 ± 3.55 | 23.97 ± 4.88 | — | — |
| debris | 1 | 14.23 ± 1.79 | **14.11 ± 1.72** | 14.23 ± 2.27 | — | 17.23 ± 3.12 | 15.45 ± 3.31 | 15.97 ± 1.58 | 16.92 ± 0.69 | — | — |
| debris | 32 | 9.12 ± 1.38 | 14.35 ± 2.70 | 14.53 ± 2.62 | — | **8.58 ± 1.40** | 10.44 ± 1.32 | 10.52 ± 1.94 | 18.91 ± 4.07 | — | — |
| debris | 4096 | **7.41 ± 0.30** | 12.39 ± 0.99 | 12.36 ± 1.23 | — | 7.85 ± 0.47 | 9.67 ± 1.34 | 9.79 ± 1.17 | 12.44 ± 0.99 | — | — |
| mix | 1 | 1.72 ± 0.28 | — | — | — | — | — | — | — | **1.51 ± 0.11** | — |
| mix | 32 | 1.71 ± 0.11 | — | — | — | — | — | — | — | **1.46 ± 0.08** | — |
| mix | 4096 | 1.93 ± 0.20 | — | — | — | — | — | — | — | **1.44 ± 0.21** | — |
| unit_hash | 1 | 2.68 ± 0.32 | — | — | — | — | — | — | — | **2.27 ± 0.44** | — |
| unit_hash | 32 | 1.94 ± 0.14 | — | — | — | — | — | — | — | **1.71 ± 0.08** | — |
| unit_hash | 4096 | 1.84 ± 0.05 | — | — | — | — | — | — | — | **1.64 ± 0.08** | — |
| pair | 1 | **3.07 ± 0.10** | — | — | — | — | — | — | — | 3.15 ± 0.21 | 7.34 ± 0.12 |
| pair | 32 | **2.25 ± 0.26** | — | — | — | — | — | — | — | 3.48 ± 0.57 | 3.97 ± 0.24 |
| pair | 4096 | **1.88 ± 0.11** | — | — | — | — | — | — | — | 3.05 ± 0.14 | 3.75 ± 0.26 |
| keyed | 1 | **5.16 ± 0.84** | — | — | — | — | — | — | — | 5.60 ± 0.72 | — |
| keyed | 32 | **4.89 ± 0.39** | — | — | — | — | — | — | — | 6.43 ± 0.88 | — |
| keyed | 4096 | **3.66 ± 0.24** | — | — | — | — | — | — | — | 4.70 ± 0.19 | — |
| pair_particle | 1 | **12.56 ± 2.02** | — | — | — | — | — | — | — | 21.80 ± 2.49 | 23.14 ± 2.79 |
| pair_particle | 32 | **10.28 ± 0.73** | — | — | — | — | — | — | — | 14.15 ± 0.99 | 16.46 ± 0.99 |
| pair_particle | 4096 | **10.42 ± 0.66** | — | — | — | — | — | — | — | 13.10 ± 0.83 | 16.33 ± 0.83 |

- **Nothing beats `SmallRng` on every generator row on both targets.** wyrand comes closest: one
  `mul` a word natively, it leads every native loop row (`words`/4,096 0.93 ± 0.05 against
  `SmallRng`'s 1.05 ± 0.05), but wasm32 has no wide multiply and it takes 3.65 to 4.25 ns a word
  in V8 against Xoshiro's 1.18 to 2.39 (66.7 instructions against 21.8). The one-multiply
  avalanche fails PractRand at half a gigabyte. Moremur is SplitMix64's cost with other
  constants; rrmxmx and NASAM add rotations and lose every row. Changing the generator would
  change every seeded sequence in the game and was not on the table; no candidate made it a
  question.
- **The cheaper contract.** Production's generator is a counter and a hash: `state` is 8 bytes
  and all of it (`Rng` is `Copy`, `kernel::Random` stores one `u64` in the world), the `i`-th word
  of a stream is `mix(state + i·GOLDEN)` in O(1), `mix(x)` is documented as what a generator in
  state `x` draws next, and `fork(salt)` makes an independent stream in O(1). The stateless dice
  rest on that: 47 imports of `pair`, 16 of `mix`, 15 of `keyed`, 12 of `unit` across 68 files
  (per-particle effects, cell dice, `Particle::kept` choosing the same particles frame after frame
  by their seed), and 17 calls of `fork`. Xoshiro256++ advances 32 bytes through a linear
  recurrence: word `i` needs `i` steps or a jump polynomial, and it has no stateless form; Vigna
  seeds it with SplitMix64 itself. A sequential loop of draws does not use random access, and
  there Xoshiro's step (adds, shifts, a rotation; no multiply) beats a full hash per word whenever
  LLVM vectorizes SplitMix64's multiplies into emulated 64-bit lanes (`words` batches on both
  targets, V8 `colour`); the scalar SplitMix64 beats it (`volatile_step` 0.98 ± 0.04 natively and
  1.07 ± 0.02 in V8 against 1.10 and 1.18 at `words`/4,096), which is sub-wood-fxew's finding and why the barrier
  was rejected there. Brought to integra's contract, a draw keyed by two numbers with no stream
  walked, Xoshiro256++ must be seeded per key: `xoshiro_keyed` (SplitMix64 seeding, one word)
  takes 3.0 to 4.0 ns per `pair` natively against 1.34 to 2.26, and rand's own
  `SmallRng::seed_from_u64` per key 5.6 to 7.6; per particle 13.2 to 14.0 and 25.3 to 26.4
  against 7.8 to 8.0; in V8 3.75 to 7.34 against 1.88 to 3.07 per `pair` and 16.3 to 23.1
  against 10.3 to 12.6 per particle.

### Rejected

- `lemire64_cold` (the rare path `cold_path` alone): the latch copy stays; on wasm32 no change in
  V8 (50.7 instructions alone either way).
- The laundered rare path on wasm32: lone draws one instruction fewer, batches 3 to 4.5 more in
  V8 (40.8 against 37.6 at `tiny`/4,096), so production keeps the plain inline form there.
- `lemire64_loop` (rand's single-loop shape, the threshold divided out per rejected word): 23
  instructions natively, the copy at the latch remains.
- The one-product exact forms and the bound-gated split as production: see the trade-off above.
- `exponent24`, `exponent24_f64`, `rand_range24`: rand's construction at integra's contract,
  behind integra on both targets.
- Moremur, rrmxmx, NASAM, wyrand, the avalanche: see the generator table.

### Checks

- `cargo test -p integra-math --lib random`: 17 passed, `draws_are_pinned` and the exactness
  tests among them (both bounded forms run natively through `FORMS`).
- Both arenas verify before timing: native and WASM checksums `9bb3e00d6a786084` and loops
  `f0f6d7ba9089bef4` unchanged; every exact candidate equals production's draws and words
  (`verify_exact`, 311 bounds × 20,000 draws; the previous wasm32 form among them, so old and new
  production agree in V8); `canon_exact` and `rand_unbiased` equal `⌊n·U⌋` and read the words that
  takes (`verify_canon`, against a 128-bit oracle), and `canon_exact` agrees with production on
  all 6.2 million of its draws; rand's 24-bit constructions equal `unit` and `range` on every
  24-bit field (`verify_floats`); `rand_unbiased` equals rand 0.10.3 with `unbiased` on 11 million
  draws (a `/tmp` crate).

### Sources

- D. Lemire, "Fast Random Integer Generation in an Interval", ACM TOMACS 29(1), 2019.
- rand 0.10.3: `UniformInt::sample` (prepared, Lemire with the threshold precomputed),
  `sample_single_inclusive` (Canon's method, biased; with `unbiased`, continued until settled),
  `UniformFloat` (23 bits under a fixed exponent).
- P. Evensen, "On the mixing functions in 'Fast Splittable Pseudorandom Number Generators', MurmurHash3 and David Stafford's improved variants" (rrmxmx), "Better, stronger mixer and a test procedure" (Moremur), "NASAM: Not Another Strange Acronym Mixer!" (2018 to 2020), mostlymangling.blogspot.com.
- Wang Yi, wyhash (wyrand); Y. Collet, xxHash3 (`XXH3_avalanche`).
- D. Blackman, S. Vigna, "Scrambled Linear Pseudorandom Number Generators", ACM TOMS 47(4), 2021.
- C. Doty-Humphrey, PractRand 0.96, <https://pracrand.sourceforge.net/>.
- V8's wasm calling convention (no callee-saved registers) and loop handling: `--print-wasm-code`
  on the tiered-up TurboFan code.
