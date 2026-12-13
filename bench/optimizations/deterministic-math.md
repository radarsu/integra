# Deterministic elementary functions

Write-ups of the deterministic `exp`, `powf`, inverse trigonometry, `ln`, `tan`, `hypot` and `sin_cos` across batch sizes.

## Deterministic exponential

The binary32 entry point uses a direct quartic for `|x| <= 2^-6` and reduces the remaining
finite range in steps of `ln(2)/128`. A table lookup combines the integer exponent and
fractional scale, and a cubic handles the reduced argument. Arithmetic is binary64 with one
rounding to binary32. `powf` shares the table and the reduction but, since the second pass
below, evaluates a quadratic instead of the cubic.

The reduction follows [Arm's scalar `expf`](https://github.com/ARM-software/optimized-routines/blob/master/math/expf.c).
The cubic's coefficients come from projecting the fourth and fifth Taylor terms onto the lower
Chebyshev terms. On the screening wide/4,096 row, Arm's 32-entry cubic took 1.186 ns and
[CORE-MATH `cr_expf`](https://github.com/lntue/core-math/blob/master/src/binary32/exp/expf.c)
took 1.676 ns. The table-free degree-eight path took 1.254 ns at 4,096 but 2.509 ns at count 1,
against 2.044 ns for Bevy. An integer midpoint guard to recover frozen output bits raised
wide/4,096 from 1.180 to 1.268 ns on CPU 0. The chosen path preserves the one-ULP bound,
including exact saturation at the zero and infinity boundaries.

The native arena calls `bevy_math::ops::exp`. The WASM arena measures the same `f32::exp`
operation that Bevy's default build forwards to. Three.js and PlayCanvas share V8's `Math.exp`,
so the arena measures that primitive once and stores its result as binary32 like the other paths.
Sources include [three.js damping](https://github.com/mrdoob/three.js/blob/b529cbbda2ba956a8444545a5634f6db22b68385/src/math/MathUtils.js#L133-L138)
and [PlayCanvas lightmap filtering](https://github.com/playcanvas/engine/blob/9b2191916ff8607166e6e92fe0a952eb3aa31412/src/framework/lightmapper/lightmap-filters.js#L112-L116).

On the Core Ultra 9 275HX, pinned to CPU 0, Rust 1.100.0 release and Node 24.22.1, both
gates passed all 18 rows in the final run. Each row uses 15 interleaved samples calibrated
to at least 20 ms. The damping fixture uses rates from aim lock, rush and camera code at
frame intervals between 1/144 and 1/30 second. The six distributions run at 1, 32 and 4,096
inputs. A second native run passed all 18 rows. Five native batch wins are within the combined
sample MADs in each run. The native single-input extremes row is unchanged within noise versus
the frozen version (0.957 vs 0.958 ns).

| Arena | Workload | Previous | Integra | Bevy or Bevy std | V8 `Math.exp` |
|---|---|---:|---:|---:|---:|
| Native | damping/1 | 10.571 ± 0.373 | 1.460 ± 0.021 | 2.185 ± 0.046 | — |
| Native | tiny/4,096 | 10.819 ± 0.447 | 0.871 ± 0.009 | 1.312 ± 0.026 | — |
| Native | wide/4,096 | 11.649 ± 0.336 | 1.240 ± 0.031 | 1.263 ± 0.034 | — |
| WASM and JS | damping/1 | 13.737 ± 0.311 | 2.310 ± 0.039 | 3.642 ± 0.090 | 3.879 ± 0.139 |
| WASM and JS | tiny/4,096 | 13.905 ± 0.693 | 1.475 ± 0.041 | 1.841 ± 0.076 | 2.683 ± 0.064 |
| WASM and JS | wide/4,096 | 14.106 ± 0.583 | 1.957 ± 0.040 | 4.050 ± 0.113 | 5.488 ± 0.265 |

Medians ± MAD are in ns/input. Native and WASM produced the same checksum
(`1284ea89a1bfb737`) across 553,648,150 samples. The sweep enumerates both signs for every
binary32 magnitude from `2^-26` to `128`, plus representative values in the constant-output
ranges and IEEE special inputs. The worst difference from the f64 oracle was one binary32 ULP.
There were 735 results with different bits from the frozen kernel.

From `integra/`, run the native and WASM arenas in Bash. `EXP_REQUIRE_WIN=1` fails the run if
any median reaches or exceeds the fastest reference on the same row.

```bash
cargo run --release --locked --manifest-path bench/Cargo.toml --bin deterministic_exp
cargo run --release --locked --manifest-path bench/Cargo.toml --bin deterministic_exp -- --verify > /tmp/exp-checksum.txt

arena_target=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --release --locked --target wasm32-unknown-unknown -p integra-kernel
arena_wasm="$arena_target/wasm32-unknown-unknown/release"
arena_args=(-L "dependency=$arena_wasm/deps" -L "dependency=$arena_target/release/deps")
for arena_dep in "$arena_wasm"/build/*/*/out "$arena_target"/release/build/*/*/out; do
  if [[ -d "$arena_dep" ]]; then arena_args+=(-L "dependency=$arena_dep"); fi
done
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown \
  -C opt-level=3 -C lto=thin -C codegen-units=1 -C target-feature=+simd128 \
  "${arena_args[@]}" --extern "integra_kernel=$arena_wasm/libintegra_kernel.rlib" \
  bench/src/bin/deterministic_exp/wasm.rs -o /tmp/deterministic-exp.wasm
EXP_EXPECTED_CHECKSUM=$(cat /tmp/exp-checksum.txt) node bench/js/deterministic_exp.mjs /tmp/deterministic-exp.wasm --verify
node bench/js/deterministic_exp.mjs /tmp/deterministic-exp.wasm
```

## Deterministic powers and inverse trigonometry

*The second pass below (sub-llama-nq9s) replaced both the `powf` kernel and the inverse
trigonometry described here.*

`powf` splits the significand around the nearest of 33 anchors, reduces the logarithm to a
six-term series and feeds `128 * y * log2(x)` directly to the exponential's table and cubic.
Powers of two supply their exponent directly and subnormal bases are normalized in integer bits.
The reduction uses the same `log2`/`exp2` decomposition as [Arm's `powf`](https://github.com/ARM-software/optimized-routines/blob/master/math/powf.c).

`atan2` folds inputs into the first octant and applies the π/6 shift to the components before
dividing. `atan` uses the same reduction. `asin` and `acos` use a direct approximation below
magnitude 1/2 and the half-angle formula above it. Both reduced polynomials come from Chebyshev
interpolation in the squared argument. Tiny ratios use their linear limit so the intermediate
powers stay out of the binary64 subnormal range.

On the screening native wide/4,096 power fixture, decoding the exponent from the promoted
binary64 base and explicitly subtracting the anchor took 4.669 ns. Decoding binary32 directly
with a seventh logarithm term took 3.854 ns, and the six-term version took 3.644 ns in that run.
For `atan2`, unshifted 9- and 19-term polynomials took 5.269 and 6.904 ns on the screening wide
batch. The shorter form changed 235,315 of five million frozen outputs. The initial shifted
kernel without the tiny-ratio shortcut took 12.857 ns at native scales/32 and 13.919 ns on WASM.
On the final wide/4,096 fixtures, [CORE-MATH `powf`](https://github.com/lntue/core-math/blob/master/src/binary32/pow/powf.c)
and [CORE-MATH `atan2f`](https://github.com/lntue/core-math/blob/master/src/binary32/atan2/atan2f.c)
took 6.166 and 3.909 ns in a native screening run (C compiled with `-O3 -march=native`). The
correctly rounded `atan2f` is a faster native candidate and uses a separate midpoint pass.

The first pass measured the `f32` operations that Bevy forwards to. The web arena uses the same Rust
operations compiled to WASM and the JavaScript `Math` primitives that three.js and PlayCanvas
call. All 33 medians on each target improved over the frozen kernels. The final kernels lead
the fastest reference on 20 native and 18 WASM rows. Measurements are ns per operation on CPU 0
of a Core Ultra 9 275HX, Rust 1.100.0 dev and Node 24.22.1, with 15 rotating interleaved samples per row.

| Target | Workload | Before | Integra | Bevy std | JS `Math` |
|---|---|---:|---:|---:|---:|
| Native | power damping/1 | 18.430 ± 0.423 | 2.186 ± 0.060 | 3.613 ± 0.096 | — |
| Native | power wide/4,096 | 23.870 ± 0.879 | 3.820 ± 0.085 | 2.681 ± 0.028 | — |
| Native | atan2 scales/32 | 6.892 ± 0.145 | 2.079 ± 0.042 | 3.032 ± 0.155 | — |
| Native | asin wide/1 | 8.717 ± 0.286 | 2.723 ± 0.042 | 3.328 ± 0.089 | — |
| Native | acos wide/4,096 | 12.941 ± 0.539 | 3.832 ± 0.213 | 3.286 ± 0.117 | — |
| WASM | power damping/1 | 25.723 ± 0.888 | 3.197 ± 0.053 | 22.001 ± 0.423 | 8.438 ± 0.213 |
| WASM | power wide/4,096 | 25.487 ± 0.391 | 5.169 ± 0.316 | 25.122 ± 0.843 | 8.073 ± 0.383 |
| WASM | atan2 scales/32 | 5.497 ± 0.154 | 2.591 ± 0.028 | 4.942 ± 0.149 | 4.267 ± 0.073 |
| WASM | asin wide/4,096 | 14.693 ± 1.447 | 6.397 ± 0.388 | 2.546 ± 0.154 | 6.628 ± 0.601 |
| WASM | acos wide/4,096 | 15.130 ± 0.942 | 4.605 ± 0.259 | 2.835 ± 0.276 | 4.575 ± 0.291 |

The initial checksum `1c77eef77866e4c6` matched on native and WASM across 29,969,928 inputs.
Power reaches one ULP against the binary64 oracle and differs from the frozen results on
17 cases. All four angle kernels match the old bits throughout the sample, with NaN payloads
normalized for the checksum. Both signed zeros, axis and clamp behavior, subnormal inputs and
the power saturation boundaries are covered separately.

The upward camera in `games/shinobi-society/rules/src/aiming/aim.rs` specializes its fourth-power
soft minimum with reciprocals and square roots. The isolated calculation took **5.383 ns**
against **116.580 ns** for the frozen calculation, with identical results for one million
synthetic distance pairs on both targets. The camera tests and 814 replay checkpoints cover
the game behavior. This calculation's timing is an isolated CPU measurement.

Run the arenas from `integra/` in Bash. The dependency paths cover Cargo's normal output
layout and the sandbox's build directories.

```bash
cargo build --locked -p integra-kernel -p integra-math
cargo build --locked --target wasm32-unknown-unknown -p integra-kernel -p integra-math
arena_target=${CARGO_TARGET_DIR:-"$PWD/target"}
native="$arena_target/debug"
wasm="$arena_target/wasm32-unknown-unknown/debug"
native_libs=(-L "dependency=$native/deps")
wasm_libs=(-L "dependency=$wasm/deps")
for dep in "$native"/build/*/*/out; do
  if [[ -d "$dep" ]]; then native_libs+=(-L "dependency=$dep"); fi
done
for dep in "$wasm"/build/*/*/out; do
  if [[ -d "$dep" ]]; then wasm_libs+=(-L "dependency=$dep"); fi
done
rustc --edition 2024 -C opt-level=3 "${native_libs[@]}" \
  --extern "integra_kernel=$native/libintegra_kernel.rlib" \
  --extern "integra_math=$native/libintegra_math.rlib" \
  bench/src/bin/deterministic_transcendentals.rs -o /tmp/deterministic-transcendentals
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown \
  -C opt-level=3 -C target-feature=+simd128 "${wasm_libs[@]}" "${native_libs[@]}" \
  --extern "integra_kernel=$wasm/libintegra_kernel.rlib" \
  --extern "integra_math=$wasm/libintegra_math.rlib" \
  bench/src/bin/deterministic_transcendentals/wasm.rs -o /tmp/deterministic-transcendentals.wasm
TRANSCENDENTALS_EXPECTED_CHECKSUM=$(/tmp/deterministic-transcendentals --verify) \
  node bench/js/deterministic_transcendentals.mjs /tmp/deterministic-transcendentals.wasm --verify
/tmp/deterministic-transcendentals
node bench/js/deterministic_transcendentals.mjs /tmp/deterministic-transcendentals.wasm
```

### Follow-up against Bevy's platform math

[Bevy 0.20.1's default operations](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_math/src/ops.rs)
forward directly to Rust's `f32` functions. The native test host runs glibc 2.41. Its
[`powf` dispatch](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/x86_64/fpu/multiarch/e_powf.c)
selects the FMA build of its [table-reduced kernel](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/e_powf.c).
The resolved address on this host executes scalar `vfmadd` instructions. Its
[`atan2f`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/e_atan2f.c)
uses a rational approximation and a higher-precision pass near binary32 midpoints. The WASM
module resolves to Rust's bundled libm, whose smaller
[`asinf`](https://github.com/rust-lang/rust/blob/0ef1bc386059596dada8fb65b50425aab2ea637a/library/compiler-builtins/libm/src/math/asinf.rs)
and [`acosf`](https://github.com/rust-lang/rust/blob/0ef1bc386059596dada8fb65b50425aab2ea637a/library/compiler-builtins/libm/src/math/acosf.rs)
rationals use binary32 intermediate arithmetic and have different out-of-domain and signed-zero behavior.

Integra's `powf` now uses the exact residual `x - 1` for `|x - 1| <= 1/256`, skipping the
significand lookup. `atan2` uses branchless octant selection with its existing polynomial.
For `|x| >= 4`, `atan` can evaluate its reciprocal directly in the reduced interval. `asin`
selects the squared argument before one square root and a degree 4/4 Padé correction. `acos`
uses a degree 6/6 Padé correction in the same half-angle formula over the whole hemisphere.
Very small magnitudes use the cubic around π/2 directly, retaining the low bits of `x` near
binary32 midpoints. Both sets of rational coefficients were generated from the Taylor series of
`(asin(sqrt(z))/sqrt(z) - 1)/z`, centered at `z = 1/8` and `z = 1/4`, respectively.

Screening also tried 65- and 129-anchor logarithms, packing the exponent into the log table's
mantissa, unshifted Chebyshev and rational `atan2` approximations on the whole octant, and
shorter Padé corrections. The 65-anchor exponent-packing variant changed eight sampled
outputs and still trailed glibc on native wide/4,096 (3.588 vs 2.894 ns). The unshifted
16-term `atan2` reached 5.183 ns on native wide/4,096 but took 7.543–8.112 ns on wide/1 across
the unshifted 13- and 16-term variants, against 5.648 ns for the previous kernel in that same
screen. Lower-order 2/2 `asin` and 4/4 `acos` corrections changed 8,602 and 402 sampled results.
The chosen higher-order fits matched the previous outputs across the original corpus.

Integra led Bevy on **26/33 native** and **22/33 WASM** rows in the follow-up run, up from
20 and 18 in the first pass. WASM power still leads the fastest reference on all 15 rows.
The table shows selected medians ± MAD in ns per operation. An interleaved native screening
run also measured the immediate baseline and the new near-one power path at 3.938 and
2.643 ns, respectively, at 4,096 inputs.

| Target | Workload | Integra | Bevy std | JS `Math` |
|---|---|---:|---:|---:|
| Native | power near one/4,096 | 3.001 ± 0.116 | 3.449 ± 0.233 | — |
| Native | power wide/4,096 | 4.336 ± 0.667 | 2.878 ± 0.147 | — |
| Native | atan wide/1 | 2.803 ± 0.135 | 3.777 ± 0.158 | — |
| Native | asin wide/4,096 | 2.603 ± 0.227 | 4.148 ± 0.472 | — |
| Native | atan2 scales/4,096 | 6.941 ± 0.375 | 3.854 ± 0.142 | — |
| WASM | atan2 scales/4,096 | 8.206 ± 0.337 | 10.089 ± 1.286 | 14.020 ± 0.782 |
| WASM | asin wide/4,096 | 3.114 ± 0.088 | 2.555 ± 0.187 | 6.666 ± 0.369 |
| WASM | acos wide/4,096 | 3.120 ± 0.031 | 2.771 ± 0.177 | 5.474 ± 0.207 |

The follow-up verification expands the corpus to 29,973,763 inputs, with neighbors around
the power and angle reductions and the binary32 midpoints near π/2. Native and WASM matched
with checksum `ff8504427d746f40`. All sampled angle outputs match the frozen kernels. Power
has the same 17 differences from the frozen kernel, within one ULP of the binary64 reference.
All 814 game replay checkpoints matched the preceding implementation byte for byte.

## Deterministic natural logarithm, tangent and hypotenuse

*The second pass below replaced this `ln` away from 1 (6,608 results change, all within one
ULP) and the large-angle tangent reduction (same results); the near-one `ln`, the medium-angle
tangent and `hypot` are unchanged.*

`ln` shares the 33 logarithm anchors, residual polynomial and subnormal normalization with
`powf`. Within `1/256` of 1 it evaluates `log1p(x - 1)` directly. Outside that range it
converts the anchor to natural-log units before adding the correction.
[Arm's `logf`](https://github.com/ARM-software/optimized-routines/blob/master/math/logf.c)
uses a related, independently tuned 16-anchor reduction.

`tan` evaluates the seventh convergent of Lambert's continued fraction. Lens-sized angles go
straight to the rational approximation. Larger angles use a split π/2 up to `2^20` and
192-bit Payne–Hanek reduction from there. Odd quadrants exchange the numerator and
denominator and negate the result. The preceding implementation could lose the remainder
near poles and throughout the large-angle range.
[Lambert's continued fraction](https://dlmf.nist.gov/4.25#E1),
[CORE-MATH's binary32 tangent](https://github.com/lntue/core-math/blob/master/src/binary32/tan/tanf.c).

`hypot` keeps the binary64 sum of squares and square root. The default Bevy operations forward
to Rust's `f32` functions. The timings use finite inputs, since Bevy and JavaScript can return
infinity for a NaN paired with an infinity and Integra returns NaN.
[Bevy 0.20.1 math operations](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_math/src/ops.rs),
[glibc `hypotf`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/e_hypotf.c).

In a native screening run at 4,096 inputs, evaluating the old atanh reduction in parallel
took 2.94 ns on wide log inputs, against 1.84 ns for the chosen table and near-one path.
A direct quartic saved another 0.27 ns near one and changed 44 of 500,000 rounded results.
A degree-six polynomial for `tan(r)/r` tied the rational at 1.49 ns on lens inputs and
changed 118,993 of one million rounded results. The zero-coordinate shortcut for `hypot`
took 1.26 ns on planar batches versus 0.59 ns for the original. The binary32 sum of squares
took 0.17 ns on that workload and missed the oracle by more than one ULP on 249,278 of
500,000 extreme pairs.

Medians ± MAD are in ns per operation on the Core Ultra 9 275HX with Rust 1.100.0 at dev
opt-level 3 and Node 24.22.1. Each arena used 15 interleaved samples at counts 1, 32 and 4,096.
Integra led the fastest reference on 20/24 native and 24/24 WASM rows. The previous tangent
numbers on huge angles show the cost of the accuracy fix.

| Target | Workload | Previous | Integra | Bevy std | JS `Math` |
|---|---|---:|---:|---:|---:|
| Native | ln near one/4,096 | 3.828 ± 0.131 | 1.133 ± 0.013 | 1.281 ± 0.037 | — |
| Native | ln wide/4,096 | 3.926 ± 0.096 | 1.951 ± 0.046 | 1.310 ± 0.029 | — |
| Native | ln subnormal/4,096 | 3.813 ± 0.081 | 2.988 ± 0.066 | 36.166 ± 0.395 | — |
| Native | tan lens/1 | 3.727 ± 0.081 | 1.543 ± 0.017 | 3.823 ± 0.041 | — |
| Native | tan lens/4,096 | 3.750 ± 0.037 | 1.485 ± 0.020 | 3.149 ± 0.092 | — |
| Native | tan wide/4,096 | 3.726 ± 0.046 | 2.221 ± 0.044 | 3.087 ± 0.046 | — |
| Native | tan huge/4,096 | 3.873 ± 0.079 | 6.372 ± 0.562 | 5.358 ± 0.214 | — |
| Native | hypot planar/4,096 | 0.602 ± 0.007 | 0.597 ± 0.009 | 1.398 ± 0.019 | — |
| WASM and JS | ln near one/4,096 | 5.865 ± 0.309 | 1.608 ± 0.038 | 3.063 ± 0.151 | 3.819 ± 0.115 |
| WASM and JS | ln wide/4,096 | 5.858 ± 0.255 | 2.395 ± 0.025 | 3.028 ± 0.096 | 4.379 ± 0.083 |
| WASM and JS | ln subnormal/4,096 | 7.157 ± 0.764 | 4.911 ± 0.301 | 44.489 ± 1.796 | 6.119 ± 0.682 |
| WASM and JS | tan lens/1 | 6.743 ± 0.428 | 2.736 ± 0.249 | 4.901 ± 0.481 | 5.230 ± 0.526 |
| WASM and JS | tan lens/4,096 | 5.314 ± 0.184 | 1.898 ± 0.084 | 2.218 ± 0.126 | 3.622 ± 0.123 |
| WASM and JS | tan wide/4,096 | 6.314 ± 0.129 | 3.212 ± 0.140 | 5.766 ± 0.171 | 12.098 ± 0.405 |
| WASM and JS | tan huge/4,096 | 5.095 ± 0.042 | 12.442 ± 0.237 | 72.549 ± 0.780 | 78.443 ± 1.260 |
| WASM and JS | hypot planar/4,096 | 0.887 ± 0.180 | 0.703 ± 0.047 | 1.889 ± 0.116 | 13.576 ± 1.242 |

The new verification covers 14,393,223 log inputs, 7,066,196 tangent inputs and 4,000,196
hypotenuse pairs. All three match the rounded binary64 oracle on this corpus. The previous
tangent differs on 785,099 cases, including 767,590 by more than one ULP. Native and WASM
produce checksum `134f6e0f0cf9e136` across all eight operations. The 814 game replay
checkpoints match tape-sjx2's baseline and all 12 camera tests pass.

Use the arena commands above. Set `TRANSCENDENTALS_PREFIX` to `ln_`, `tan_` or `hypot_`
to time one operation on either target. `--verify` always sweeps all eight operations.

## Deterministic trig across batch sizes (piano-6q8w, 2026-11-12)

*The second pass below keeps these results bit for bit and replaces the packed quadrant
restoration with a folded quadrant table, and the small-angle limit 1/2 with π/4.*

`sin_cos` now uses the existing Arm degree-7/8 coefficients throughout the reduced
quadrant for f32 inputs with `|x| < 8192`, with packed quadrant restoration. The f64
polynomial used by tangent and the large-input fallback stays intact. Small inputs
(`|x| <= 0.5`), canonical zero signs, nonfinite results and the fallback preserve their bits.
Other results change rounding; no determinism or accuracy guarantee is weakened.
The split pi/2 reduction additionally fixes an existing cancellation error: at
`x = 4046.3713`, the former result was 34 f32 ULPs from the f64 oracle.

The polynomial is adapted from [Arm optimized-routines](https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf_data.c),
whose [sincos implementation](https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf.h)
uses these coefficients on the entire reduced interval. This implementation uses paired,
non-fused Horner evaluation; Arm's published 0.5607-ULP figure is not asserted for this
adaptation. The 33-bit high part and tail of pi/2 are the standard
[fdlibm split](https://github.com/JuliaMath/openlibm/blob/master/src/e_rem_pio2.c).
Here `k` has at most 13 bits, making the high product exact in f64.

Verification on the shipping linked native build: six elementary tests; every one of
**234,881,024** f32 inputs with `0.5 <= |x| < 8192` agrees with the independent f64
sine/cosine oracle within **one ULP**. Another **16,777,216** full-domain samples plus
quadrant neighbours and IEEE edges check the bounded accuracy and unchanged fallback bits.
The corresponding native/WASM output checksum is `52122890c03e8abb`.
This does not extend the large-input fallback's existing accuracy contract.

The native arena now gives each engine an independent compiled repetition loop. Engine
selection is outside the clock, including count 1; inputs are black-boxed and both outputs
stored on every repetition. Earlier one-query rows included a per-repeat engine switch and
function call, and are superseded by this table. Calibration is >=100 ms of thread CPU time,
21 rotated samples, shipping thin LTO and one codegen unit. `before_quadrant` (since replaced
by `before_fold`, see the second pass) froze the
immediate pre-follow-up algorithm; the older `previous` engine remains selectable in the arena.
All entries are median ± MAD ns per pair on the Core Ultra 9 275HX.

| Case | Count | Before follow-up | Production | Bevy |
|---|---:|---:|---:|---:|
| small | 1 | 1.385 ± 0.006 | 1.366 ± 0.006 | 1.635 ± 0.010 |
| small | 32 | 1.095 ± 0.004 | 1.096 ± 0.004 | 1.175 ± 0.007 |
| small | 65536 | 1.096 ± 0.005 | 1.092 ± 0.006 | 1.167 ± 0.003 |
| yaw | 1 | 3.528 ± 0.017 | 2.735 ± 0.008 | 2.423 ± 0.016 |
| yaw | 32 | 2.978 ± 0.010 | 2.366 ± 0.013 | 1.989 ± 0.009 |
| yaw | 65536 | 3.610 ± 0.016 | 2.956 ± 0.023 | 6.216 ± 0.048 |
| wide | 1 | 3.515 ± 0.012 | 2.726 ± 0.009 | 3.487 ± 0.011 |
| wide | 32 | 3.510 ± 0.016 | 2.709 ± 0.013 | 2.771 ± 0.012 |
| wide | 65536 | 3.514 ± 0.025 | 2.713 ± 0.010 | 7.287 ± 0.057 |
| mixed | 1 | 1.372 ± 0.003 | 1.345 ± 0.005 | 1.644 ± 0.009 |
| mixed | 32 | 2.374 ± 0.008 | 1.955 ± 0.010 | 1.989 ± 0.008 |
| mixed | 65536 | 2.305 ± 0.015 | 1.913 ± 0.012 | 5.290 ± 0.093 |

No native row regresses against the immediate baseline beyond dispersion. Yaw at counts
1 and 32 still loses to Bevy; mixed/32 remains near parity. Bulk wins do not close those rows.
The first full-reduced Horner probe regressed yaw/bulk; a naive paired Estrin schedule,
a noinline cold fallback (which prevented the efficient native small-angle loop), and shared
reciprocal interpolation candidates were rejected. Arm's scalar evaluation schedule with
integer rotation of the packed result also lost: wide/bulk 2.914 versus retained 2.686 ns,
and yaw/bulk 3.309 versus 3.056 ns in its interleaved probe. The retained bounded reduction and
independent-loop measurements replace those probes.

The shipping WASM SIMD build also wins or ties its immediate baseline on all twelve rows,
and beats actual V8 `Math.sin`/`Math.cos` on every row. WASM keeps the rare large-input body
out of line, preventing extra spills on the unchanged small-angle path; native keeps it
inline so LLVM can retain its efficient loop. An initial inline WASM layout regressed the
small-angle cases by 4–6% and was rejected. Scalar quadrant selection and integer rotation
of the packed result also failed to improve the full WASM matrix.

The dependency build is run **from the repository directory**, so `.cargo/config.toml`'s
`+simd128` flags apply; both linked math/kernel fingerprints were checked. The earlier build
from `/work` missed that config and is not used for this shipping table. Both builds match
the native checksum above. Node 24.22.1/V8, pinned to CPU 0, 15 rotated samples of >=80 ms.
Primary medians use the high-resolution monotonic wall clock. The CSV also retains thread
CPU medians/MAD as a diagnostic: this host's millisecond-scale CPU accounting steps can
mask or exaggerate sub-nanosecond differences. All values are median ± MAD ns per pair.

| Case | Count | Before WASM | Production WASM | JavaScript Math |
|---|---:|---:|---:|---:|
| small | 1 | 2.786 ± 0.008 | 2.789 ± 0.010 | 4.093 ± 0.012 |
| small | 32 | 2.759 ± 0.006 | 2.713 ± 0.008 | 3.673 ± 0.020 |
| small | 65536 | 2.752 ± 0.010 | 2.692 ± 0.018 | 7.047 ± 0.035 |
| yaw | 1 | 7.260 ± 0.030 | 4.832 ± 0.034 | 7.431 ± 0.045 |
| yaw | 32 | 6.172 ± 0.073 | 4.216 ± 0.019 | 6.891 ± 0.050 |
| yaw | 65536 | 6.806 ± 0.037 | 4.796 ± 0.036 | 17.819 ± 0.098 |
| wide | 1 | 7.231 ± 0.060 | 4.824 ± 0.018 | 11.429 ± 0.074 |
| wide | 32 | 7.046 ± 0.044 | 4.630 ± 0.024 | 10.774 ± 0.045 |
| wide | 65536 | 6.946 ± 0.043 | 4.646 ± 0.014 | 23.078 ± 0.149 |
| mixed | 1 | 2.808 ± 0.012 | 2.803 ± 0.010 | 4.097 ± 0.018 |
| mixed | 32 | 5.046 ± 0.031 | 3.698 ± 0.016 | 7.983 ± 0.110 |
| mixed | 65536 | 4.935 ± 0.035 | 3.645 ± 0.013 | 18.727 ± 0.173 |

Reproduce from `integra/` (a separate target directory keeps this SIMD build unambiguous):

```sh
cargo run --release --manifest-path bench/Cargo.toml --bin deterministic_trig -- --verify
cargo run --release --manifest-path bench/Cargo.toml --bin deterministic_trig -- --verify-exhaustive
cargo run --release --manifest-path bench/Cargo.toml --bin deterministic_trig > /tmp/trig-native.csv
CARGO_TARGET_DIR=/tmp/trig-simd-target cargo build --release -p integra-kernel -p integra-math --target wasm32-unknown-unknown
w=/tmp/trig-simd-target/wasm32-unknown-unknown/release
libs=()
for dep in "$w"/build/*/*/out /tmp/trig-simd-target/release/build/*/*/out; do
  if [[ -d "$dep" ]]; then libs+=(-L "dependency=$dep"); fi
done
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 -C lto=thin \
  -C codegen-units=1 -C target-feature=+simd128 "${libs[@]}" \
  --extern "integra_kernel=$w/libintegra_kernel.rlib" --extern "integra_math=$w/libintegra_math.rlib" \
  bench/src/bin/deterministic_trig/wasm.rs -o /tmp/trig-simd.wasm
TRIG_EXPECTED_CHECKSUM=52122890c03e8abb taskset -c 0 node bench/js/deterministic_trig.mjs /tmp/trig-simd.wasm > /tmp/trig-web.csv
```

`TRIG_COUNTS=1,32,65536` selects batch sizes on either side; `TRIG_VALIDATE_ONLY=1` runs
only the WASM fixture checks and optional checksum. Native and WASM arenas use the same
seeded f32 inputs, output rounding and checksum sample generator.

## Second pass: yaw, logarithm, power, large tangent and inverse trigonometry (sub-llama-nq9s, 2026-11-24)

This pass closed the native rows that still trailed Bevy's default operations, which forward to
glibc 2.41 natively and to Rust's bundled libm in WASM
([Bevy 0.20.1 `ops`](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_math/src/ops.rs)).
glibc's binary32 kernels are Szabolcs Nagy's table-driven binary64 evaluations
([`logf`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/e_logf.c),
[`powf`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/e_powf.c),
[`sincosf`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/s_sincosf.h))
and CORE-MATH's [`tanf`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/s_tanf.c),
built with FMA on this host. Integra uses no FMA on either target: core WebAssembly has no fused
multiply-add (relaxed SIMD's `relaxed_madd` may or may not fuse, by host), and fusing natively
alone would break native = WASM bits. Every change below keeps the one-ULP bound and native = WASM
bits; the verification section lists exactly which outputs moved. Natively, every row beats Bevy
except `atan2` wide/4,096, which the previous kernel lost too; in WASM, `atan`, `asin` and `acos`
still trail Rust's libm (see the verdict).

### `sin_cos`: a folded quadrant table

The yaw workload is uniform on `[-π, π]`: a quarter of its angles lie within π/4 and the rest
need one quarter-turn reduction. Two changes close it, and neither changes a result bit:

- The small-angle polynomial now runs up to the largest binary32 below π/4 instead of 1/2.
  Below π/4 the nearest quarter turn is zero, so the reduced angle is `x` itself.
- After the reduction, the four quadrants' exchange and sign changes are folded into a 16-byte
  aligned table of per-lane coefficients (`integra_math::trig::QUADRANTS`). A lane carrying the
  sine polynomial multiplies by `r`, one carrying the cosine multiplies by `r²`, and negating every
  coefficient and the constant term negates the result exactly. The table load depends only on
  the quadrant, so it overlaps the polynomial, and the critical path ends in one multiply-add per
  lane instead of the polynomial followed by a shuffle, a mask and two exclusive-ors. SSE2,
  simd128 and the scalar fallback run the same non-fused operations.

A yaw-specific reduction was examined: for `|x| < 5π/4` the quarter-turn count is at most 2, so
one binary64 π/2 (`x - k·π/2`) can replace the split constant. It helped only the variants
without a small-angle path (yaw/4,096 2.154 vs 2.435 ns), which lose about 0.7 ns on every small
angle, and it rounds the remainder differently near multiples of π/2, so it would need its own
proof. The chosen kernel already leads Bevy on every row with unchanged bits. One interleaved
screening run on CPU 5 (load 1.9; ns per pair):

| Candidate | yaw/1 | yaw/32 | yaw/4,096 | small/32 |
|---|---:|---:|---:|---:|
| production then | 3.060 | 2.586 | 3.184 | 1.153 |
| Bevy (glibc) | 2.523 | 1.936 | 2.359 | 1.118 |
| folded table, small path below 1/2 | 2.343 | 1.844 | 2.439 | 1.163 |
| folded table, one-constant yaw reduction, Estrin | 2.232 | 1.887 | 2.322 | 1.246 |
| folded table, no small path | 2.235 | 2.090 | 2.435 | 2.012 |
| folded table, no small path, yaw reduction | 2.068 | 1.902 | 2.154 | 1.872 |
| **folded table, small path below π/4 (chosen)** | 2.360 | 1.809 | 2.006 | 1.162 |

A paired Estrin schedule over the packed pair took 6.7–11.8 ns in the same session (building the
lanes dominates), and Arm's integer rotation of the packed f32 pair lost in every run, as it did
in the first pass.

Native, Rust 1.100.0 release (thin LTO, one codegen unit), 21 rotated samples of ≥100 ms thread
CPU time, quiet lane pinned to cores 12 and 15 (0.6 of 16 cores busy, load 0.7; everything else
kept 0.7 cores busy). Median ± MAD ns per pair:

| Case | Count | Before (frozen) | Production | Bevy |
|---|---:|---:|---:|---:|
| small | 1 | 1.402 ± 0.006 | **1.417 ± 0.006** | 1.678 ± 0.017 |
| small | 32 | 1.143 ± 0.008 | **1.126 ± 0.005** | 1.210 ± 0.007 |
| small | 65,536 | 1.138 ± 0.008 | **1.147 ± 0.011** | 1.215 ± 0.012 |
| yaw | 1 | 2.827 ± 0.010 | **2.227 ± 0.028** | 2.511 ± 0.019 |
| yaw | 32 | 2.441 ± 0.019 | **1.750 ± 0.012** | 2.063 ± 0.012 |
| yaw | 65,536 | 3.070 ± 0.041 | **2.997 ± 0.032** | 6.472 ± 0.060 |
| wide | 1 | 2.824 ± 0.016 | **2.222 ± 0.021** | 3.615 ± 0.022 |
| wide | 32 | 2.811 ± 0.016 | **1.956 ± 0.014** | 2.865 ± 0.016 |
| wide | 65,536 | 2.796 ± 0.014 | **1.965 ± 0.021** | 7.547 ± 0.046 |
| mixed | 1 | 1.394 ± 0.010 | **1.412 ± 0.006** | 1.686 ± 0.015 |
| mixed | 32 | 2.020 ± 0.015 | **1.562 ± 0.007** | 2.044 ± 0.013 |
| mixed | 65,536 | 1.967 ± 0.014 | **1.551 ± 0.009** | 5.516 ± 0.046 |

WASM, the same build commands as the earlier trig section with the separate target directory,
Node 24.22.1, 15 rotated samples of ≥80 ms wall time, quiet lane pinned to cores 14 and 15 (0.3
cores busy, load 0.5). `bevy_std_wasm` is `f32::sin_cos`, which Bevy's default `ops::sin_cos`
forwards to and which is Rust's libm in WASM:

| Case | Count | Before (frozen) | Production | Bevy std | JS `Math` |
|---|---:|---:|---:|---:|---:|
| small | 1 | 2.839 ± 0.010 | **2.733 ± 0.022** | 4.907 ± 0.018 | 4.226 ± 0.022 |
| small | 32 | 2.775 ± 0.019 | **2.645 ± 0.025** | 3.758 ± 0.033 | 3.805 ± 0.036 |
| small | 65,536 | 2.764 ± 0.010 | **2.655 ± 0.028** | 4.096 ± 0.026 | 7.269 ± 0.031 |
| yaw | 1 | 4.881 ± 0.035 | **2.917 ± 0.020** | 4.667 ± 0.026 | 7.574 ± 0.042 |
| yaw | 32 | 4.308 ± 0.014 | **2.663 ± 0.017** | 4.310 ± 0.055 | 7.094 ± 0.057 |
| yaw | 65,536 | 4.931 ± 0.020 | **3.630 ± 0.038** | 12.363 ± 0.288 | 18.193 ± 0.102 |
| wide | 1 | 4.899 ± 0.051 | **2.898 ± 0.017** | 7.291 ± 0.038 | 11.681 ± 0.060 |
| wide | 32 | 4.768 ± 0.064 | **2.734 ± 0.024** | 6.983 ± 0.073 | 11.142 ± 0.124 |
| wide | 65,536 | 4.781 ± 0.050 | **2.710 ± 0.014** | 23.280 ± 0.333 | 23.713 ± 0.450 |
| mixed | 1 | 2.865 ± 0.014 | **2.731 ± 0.014** | 4.536 ± 0.043 | 4.252 ± 0.019 |
| mixed | 32 | 3.807 ± 0.052 | **2.628 ± 0.013** | 5.520 ± 0.025 | 8.151 ± 0.058 |
| mixed | 65,536 | 3.745 ± 0.024 | **2.662 ± 0.029** | 17.010 ± 0.167 | 19.167 ± 0.203 |

### `ln`: 128 bins and a cubic

`ln` now follows glibc's `logf` reduction with a larger table: subtracting the bits of a value a
little below `1/sqrt(2)` puts the exponent `k` in the top bits and the significand `z` in
`[0.70, 1.40)`, whose seven leading fraction bits pick one of 128 bins. Each bin stores the
rounded binary64 `1/c` for `c` the harmonic mean of its ends (exactly 1 for the bin holding 1)
and `-ln(1/c)` of that rounded reciprocal, so `ln(x) = k ln 2 + ln c + log1p(r)` with
`r = z/c - 1` inside `[-0.0039, 0.0040]`. A Chebyshev cubic for `log1p(r)` stays within `2^-27 |r|`,
and `k ln 2` comes from a 256-entry table built at compile time, one load instead of a conversion
and a multiplication. Within 1/256 of 1 the previous kernel's series on the exact residual
`x - 1` stays: it needs no table load, and without it a lone call near 1 was slower than before
(1.480 against 1.354 ns in a quiet run; 1.358 against 1.393 with it). Subnormal inputs shift
their leading bit into place first. A unit test rebuilds both tables from this definition.

Screening, one interleaved run on CPU 3 (load 1.0; ns at 1 / 32 / 4,096, release with thin LTO):

| Candidate | wide | near one |
|---|---|---|
| production then (33 anchors, degree-5 `log1p`) | 2.099 / 1.901 / 1.894 | 1.261 / 1.155 / 1.190 |
| Bevy (glibc `logf`, FMA) | 2.081 / 1.286 / 1.262 | 2.038 / 1.323 / 1.326 |
| 33 anchors, quartic | 1.851 / 1.588 / 1.584 | 1.826 / 1.685 / 1.685 |
| 65 anchors, cubic | 1.703 / 1.405 / 1.403 | 1.733 / 1.466 / 1.536 |
| glibc 2.41 `logf` without FMA (16 entries, degree 3) | 1.735 / 1.402 / 1.385 | 1.728 / 1.541 / 1.503 |
| 128 bins, quartic | 1.616 / 1.233 / 1.224 | 1.609 / 1.285 / 1.384 |
| **128 bins, cubic (chosen)** | 1.457 / 1.073 / 1.072 | 1.440 / 1.116 / 1.114 |

Converting `k` instead of loading `k ln 2` lost in a later, noisier run (wide/4,096 1.413 vs
1.268 ns). The cubic is faithful rather than nearly correctly rounded: across all 2^32 inputs it
misses the rounded binary64 value on 6,606 inputs (the previous kernel on 2), with a worst error
of 0.6170 ULP. The documented bound is one ULP.

### `powf`: a 128-bin `log2` and a quadratic `exp2`

`powf` evaluates `128 y log2(x)` and `2^(z/128)` in binary64. The logarithm uses the same 128
bins as `ln` with `-128 log2(1/c)` and a Chebyshev quartic within `2^-37`; the exponential keeps
the 128-entry `2^(j/128)` table of `exp` but needs only a quadratic, within `2^-30.2`. A result
that does not saturate has `|z| <= 150 * 128`, so the logarithm contributes at most `2^-29.6`
relative error, and the total stays below `2^-28.8`, well inside the `2^-25` that a faithful
binary32 result allows. Bases within 1/256 of 1 keep the exact residual `x - 1` with the old
degree-5 series, and exact powers of two keep an exact product, which preserves the saturation
boundaries bit for bit. The range test runs on the rounded exponent in integer bits: adding
`1.5 * 2^52` already leaves `k = round(z)` in the low bits for the table, and `k + 19200 <= 35584`
rejects saturated, infinite and NaN products in two instructions (half a step past either end
still rounds to zero or overflows exactly).

Two lessons from the arena, which links the kernel from a dev-profile rlib and calls `powf` out of
line:

- **Partial-register conversions.** `cvtss2sd` and `cvtsi2sd` write only the low half of their
  destination. LLVM breaks that false dependency with `xorps` only when it sees a recent write in
  the same function; at function entry it assumes none, so a conversion into a register the caller
  last wrote late in the previous call chains every call to the one before. One such
  `cvtsi2sd` made power wide 4.5 ns and power near one 7.6 ns; a `cvtss2sd` of the significand made
  wide 9.7 ns. The kernel now widens the significand and the base from their bits, builds
  integers through `1.5 * 2^52 + n`, and hands the widened exponent to the cold path, so no `f32`
  argument stays live and the one remaining conversion gets its `xorps`.
- A float range test (`|z + 1408| <= 17792`) cost four instructions; the integer test above took
  wide/32 from 2.743 to 2.569 ns.

Screening (release with thin LTO, CPU 6, quiet machine; ns at 1 / 32 / 4,096):

| Candidate | wide | near one | damping |
|---|---|---|---|
| production then | 4.126 / 3.842 / 3.831 | 2.930 / 2.669 / 2.620 | 2.330 / 1.946 / 1.849 |
| Bevy (glibc `powf`, FMA) | 3.528 / 2.769 / 2.754 | 3.550 / 2.796 / 2.765 | 3.539 / 2.796 / 2.745 |
| 128-bin `log2` (Horner), cubic `exp2` | 3.456 / 3.163 / 3.186 | 3.436 / 3.197 / 3.193 | 3.495 / 3.211 / 3.168 |
| same, Estrin, power-of-two shortcut | 3.231 / 2.952 / 2.943 | 3.264 / 2.961 / 2.964 | 1.984 / 1.776 / 1.706 |
| same, one range test | 3.278 / 3.041 / 3.010 | 3.334 / 3.068 / 3.040 | 1.982 / 1.770 / 1.687 |
| quadratic `exp2`, no shortcuts | 2.873 / 2.637 / 2.641 | 2.908 / 2.655 / 2.674 | 2.951 / 2.673 / 2.649 |
| quadratic `exp2`, power-of-two shortcut | 2.996 / 2.694 / 2.682 | 3.001 / 2.693 / 2.712 | 1.739 / 1.462 / 1.413 |

A second run compared the last row with the chosen structure (adding the near-one residual) and
with natural-log bins shared with `ln` (one 2 KB table fewer, the exponent prescaled by `128/ln 2`):
wide/4,096 2.689, 2.650 and 2.792 ns, near one/4,096 2.694, 2.451 and 2.459 ns, against Bevy at
2.778 and 2.751 ns. In the arena, forcing `#[inline(always)]` gave wide 3.146 / 2.690 / 2.663 ns,
no better than calling it. Across 2^32 random pairs, half of them shaped so the result is finite
and nonzero, 12,783,292 results (0.30%) are one ULP from the rounded binary64 value, where the
previous kernel was nearly always correctly rounded; none is further.

### `tan`: a 96-bit large-angle reduction

Angles from `2^20` up now use Arm's `reduce_large`: 96 bits of 2/π, chosen by the top four
exponent bits, times the significand shifted by the low three, give `x · 2/π` modulo 4 with 62
fraction bits from one 32-bit and two 64-bit multiplications
([Arm optimized-routines `sincosf.h`](https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf.h)).
For every binary32 from `2^20` to the largest finite value, both signs, the result has the same
bits as the previous 192-bit Payne–Hanek reduction. The large path is now a non-inlined function
rather than `#[cold]`, and it exchanges numerator and denominator and restores the sign with bit
masks: out of line, LLVM turned `select_unpredictable` and the sign test into two branches that
random huge angles mispredict half the time (7.0–7.5 ns in the arena). Masks in the inlined
medium-angle path cost wide 2.6 ns against 2.2 ns there, so that path keeps its selects.

| Candidate (CPU 6, release, thin LTO) | huge/1 | huge/32 | huge/4,096 | lens/1 |
|---|---:|---:|---:|---:|
| production then (192-bit, `#[cold]`) | 4.523 | 4.025 | 5.385 | 1.623 |
| Bevy (glibc / CORE-MATH `tanf`) | 6.395 | 4.973 | 5.449 | 4.130 |
| 192-bit, inlined | 3.880 | 3.085 | 4.451 | 1.682 |
| 96-bit, inlined | 3.017 | 2.374 | 2.717 | 1.645 |
| 96-bit, `#[cold]` | 7.412 | 7.138 | 7.448 | 1.613 |

### Inverse trigonometry: one division-free polynomial each

*The WebAssembly pass below (sub-salt-7axj) replaced the half choice of `asin` and `acos` (mask
natively, branch in WebAssembly) and `atan`'s masks with branches on every target; every result
bit is unchanged.*

`atan2`, `atan`, `asin` and `acos` were rewritten in a sub-slice of this pass (sub-dish-n3bb, on
the owner's second computer; its runner went down before its work synced, and the final file was
rebuilt here from its recorded edits and re-verified). Each reduces its argument to a short
interval, evaluates one weighted minimax polynomial with relative error below 2^-30, and rounds
once:

- `atan2` and `atan` keep the first-octant fold and the π/6 shift above tan(π/12), applied to the
  components so one division remains, and evaluate `(atan(√w)/√w - 1)/w` on `[0, tan²(π/12)]`
  with a degree-3 Estrin polynomial (previously a degree-9 near-Taylor series in `r²`). Below
  `w = 2^-54` the correction is under half an ULP of `base + r` and is skipped; in vectorised
  loops, where both sides run, `w` is floored at `2^-128` so no power is subnormal.
- `asin` and `acos` share one reduction: below `|x| = 1/2`, `z = x²` and
  `asin|x| = √z (1 + z q(z))`; above, `z = (1 - |x|)/2` and `asin|x| = π/2 - 2√z (1 + z q(z))`.
  One degree-5 Estrin polynomial `q` on `[0, 1/4]` (previously separate Padé 4/4 and 6/6
  corrections for `asin` and `acos`, each with a division) serves both, and every constant is
  applied while `q` is evaluated. `√(m²) = m` exactly for a binary32 `m`, so the masked form needs
  one square root for both halves.
- `atan` and the `asin`/`acos` half choice are `select_unpredictable` masks natively, so batch
  loops vectorise (SSE2). V8 lowers every scalar `f64` select to a branch, so in WebAssembly the
  half choice is written as a branch that skips the half not taken. Both forms run the same
  operations on the path taken; the kernel tests compare them bit for bit on the native build,
  and the arena checksum compares the targets.
- `atan2` uses the branch form on every target: it chooses the octant and the π/6 shift with
  branches, and first returns ±π/2 or ±π without a division when the exponent gap to the y axis
  or the negative x axis is 28 or more (the full evaluation then provably rounds to that
  constant; the tests check both against each other on 4 million structured pairs).

Losing directions from the sub-slice's screening (instruction counts of V8's and LLVM's vector
bodies, and interleaved timings on radarsu-omen, a different CPU, so only ratios carry over): a
nested branch tree for `atan`'s three cases cost 56.3 instructions per element against 37.3 for
the masked fold; signing the fold's operands before the division (`fin4`) grew `atan`'s vector
body from 36.5 to 42.0 instructions for no count-1 gain; a degree-6 `q` beat Rust's libm on the
six WASM arc rows by 3–10% against degree 5's 4–13%.

**Native `atan2` for single calls.** Every call to `atan2` in the rules is a lone scalar call
(aim lock, pickups, placement in the wilds, woodcutting, colossi), so its count-1 rows matter most.
The sub-slice's mask form vectorises batches but made those rows up to 65% slower than the
previous kernel, which branches. Every candidate keeps the same arithmetic on the path taken, so
all of them return the same bits; they differ only in branches, masks and early returns. Quiet-lane
runs, each interleaving the candidate with the previous kernel and Bevy (ns, count 1 / 32 / 4,096):

| Candidate | wide | shallow | scales |
|---|---|---|---|
| previous kernel (branches, 1st run) | 4.240 / 4.034 / 7.766 | 3.696 / 3.636 / 3.565 | 2.019 / 1.984 / 6.589 |
| A: masks, axis exits only in WASM (sub-slice) | 4.452 / 2.476 / 2.564 | 4.319 / 2.479 / 2.443 | 3.329 / 2.380 / 2.481 |
| Bevy std (1st run) | 5.711 / 4.899 / 4.944 | 5.889 / 4.790 / 5.151 | 3.709 / 2.982 / 3.667 |
| previous kernel (2nd run) | 4.273 / 3.842 / 6.794 | 3.799 / 3.568 / 3.472 | 2.034 / 1.966 / 5.540 |
| E: branched octant, axis exits only in WASM | 3.590 / 2.470 / 2.491 | 3.191 / 2.591 / 2.512 | 2.324 / 2.497 / 2.513 |
| Bevy std (2nd run) | 5.689 / 4.622 / 4.554 | 5.688 / 4.804 / 4.663 | 3.553 / 2.909 / 3.583 |
| previous kernel (verdict run) | 4.610 / 3.887 / 6.691 | 3.668 / 3.465 / 3.426 | 1.979 / 1.934 / 5.547 |
| **B: branched octant and axis exits on every target (chosen)** | 4.220 / 3.255 / 6.664 | 3.440 / 2.982 / 2.893 | 0.990 / 1.235 / 2.451 |
| Bevy std (verdict run) | 6.351 / 4.726 / 4.657 | 5.762 / 4.667 / 4.590 | 3.514 / 2.863 / 3.564 |

B is the only candidate at least as fast as the previous kernel on every count-1 and count-32
row, and it is faster than it on every row but wide/4,096 (a tie). It does not vectorise: LLVM's
cost model halves the cost of the evaluation behind the axis exit and finds the vector loop not
beneficial, so wide/4,096, whose random octants defeat the branch predictor, stays at the previous
kernel's 6.7 ns and loses to Bevy's 4.7. E vectorises (the octant branches are if-converted in the
vector body and kept in the scalar remainder) and wins every batch row, but without the exits it
is 14% and 27% slower than the previous kernel on scales/1 and /32. Also screened, in ordinary
runs on this machine: a mask for the swap with a branch for the shift (B2) still lost wide/4,096
(4.78 against Bevy's 4.66) and was slower than B at count 1; the axis exits written as binary64
comparisons and marked cold (`std::hint::cold_path`), with masks (G), with integer exits (C), or
as a zero ratio chosen before the division (S), all vectorised in a one-file probe but not in the
arena, whose loops over `black_box`ed slices need runtime alias checks; their scalar code was no
faster than B's.
### Verdict: `deterministic_transcendentals`

Native, the write-up's arena method (kernel crates on the dev profile, opt-level 3, the arena
binary built with `rustc -C opt-level=3`), Rust 1.100.0, glibc 2.41, 21 rotated samples per row.
Quiet lane: 3.6 of 16 cores busy before, load 12.6, pinned to cores 3 and 11; everything else
kept 2.7 cores busy during the 20.6 s run. Median ± MAD ns per call. "Previous" is the production
at the start of this pass (`deterministic_transcendentals/previous.rs`, frozen); Bevy is Bevy's
default `ops`, which forward to glibc. Bold marks a win over Bevy: integra wins 56 of 57 rows and
loses `atan2` wide/4,096 (see the inverse trigonometry section). `tan` below 2^20 and `hypot` run
the previous code; their differences from it are noise.

| Case | Count | Previous | Integra | Bevy std |
|---|---:|---:|---:|---:|
| power wide | 1 | 4.377 ± 0.069 | **3.383 ± 0.118** | 3.608 ± 0.068 |
| power wide | 32 | 4.033 ± 0.108 | 2.834 ± 0.068 | 2.818 ± 0.048 |
| power wide | 4,096 | 3.946 ± 0.108 | **2.731 ± 0.098** | 2.863 ± 0.091 |
| power damping | 1 | 2.622 ± 0.119 | **2.143 ± 0.074** | 3.767 ± 0.082 |
| power damping | 32 | 2.094 ± 0.086 | **1.652 ± 0.039** | 2.924 ± 0.074 |
| power damping | 4,096 | 1.909 ± 0.048 | **1.434 ± 0.050** | 2.861 ± 0.104 |
| power near one | 1 | 3.190 ± 0.049 | **3.011 ± 0.112** | 3.779 ± 0.155 |
| power near one | 32 | 2.748 ± 0.043 | **2.501 ± 0.076** | 2.859 ± 0.101 |
| power near one | 4,096 | 2.926 ± 0.132 | **2.613 ± 0.122** | 3.061 ± 0.266 |
| power tiny base | 1 | 5.987 ± 0.081 | **4.905 ± 0.100** | 43.730 ± 0.568 |
| power tiny base | 32 | 5.445 ± 0.361 | **4.407 ± 0.282** | 45.240 ± 3.315 |
| power tiny base | 4,096 | 5.973 ± 0.544 | **4.920 ± 0.394** | 46.116 ± 1.971 |
| power tiny result | 1 | 2.794 ± 0.167 | **2.316 ± 0.106** | 4.290 ± 0.185 |
| power tiny result | 32 | 2.331 ± 0.141 | **1.747 ± 0.113** | 4.933 ± 0.165 |
| power tiny result | 4,096 | 1.953 ± 0.080 | **1.496 ± 0.090** | 5.030 ± 0.096 |
| atan2 wide | 1 | 4.610 ± 0.217 | **4.220 ± 0.311** | 6.351 ± 0.445 |
| atan2 wide | 32 | 3.887 ± 0.110 | **3.255 ± 0.072** | 4.726 ± 0.159 |
| atan2 wide | 4,096 | 6.691 ± 0.496 | 6.664 ± 0.390 | 4.657 ± 0.143 |
| atan2 shallow | 1 | 3.668 ± 0.080 | **3.440 ± 0.060** | 5.762 ± 0.121 |
| atan2 shallow | 32 | 3.465 ± 0.034 | **2.982 ± 0.027** | 4.667 ± 0.145 |
| atan2 shallow | 4,096 | 3.426 ± 0.051 | **2.893 ± 0.027** | 4.590 ± 0.084 |
| atan2 scales | 1 | 1.979 ± 0.013 | **0.990 ± 0.008** | 3.514 ± 0.024 |
| atan2 scales | 32 | 1.934 ± 0.011 | **1.235 ± 0.017** | 2.863 ± 0.028 |
| atan2 scales | 4,096 | 5.547 ± 0.466 | **2.451 ± 0.224** | 3.564 ± 0.150 |
| atan wide | 1 | 9.563 ± 0.090 | **3.167 ± 0.062** | 3.464 ± 0.048 |
| atan wide | 32 | 5.955 ± 0.039 | **1.770 ± 0.018** | 3.036 ± 0.042 |
| atan wide | 4,096 | 7.716 ± 0.123 | **1.580 ± 0.020** | 3.137 ± 0.032 |
| asin wide | 1 | 3.082 ± 0.042 | **2.452 ± 0.048** | 3.277 ± 0.014 |
| asin wide | 32 | 2.203 ± 0.056 | **1.563 ± 0.019** | 3.045 ± 0.038 |
| asin wide | 4,096 | 2.177 ± 0.093 | **1.515 ± 0.049** | 3.225 ± 0.036 |
| acos wide | 1 | 3.320 ± 0.111 | **2.531 ± 0.051** | 3.394 ± 0.059 |
| acos wide | 32 | 3.599 ± 0.129 | **1.789 ± 0.080** | 3.347 ± 0.129 |
| acos wide | 4,096 | 3.507 ± 0.180 | **1.643 ± 0.091** | 3.216 ± 0.073 |
| ln wide | 1 | 2.134 ± 0.059 | **1.515 ± 0.059** | 2.056 ± 0.078 |
| ln wide | 32 | 1.956 ± 0.101 | **1.081 ± 0.020** | 1.267 ± 0.030 |
| ln wide | 4,096 | 1.878 ± 0.032 | **1.079 ± 0.029** | 1.254 ± 0.018 |
| ln near one | 1 | 1.393 ± 0.033 | **1.358 ± 0.014** | 2.159 ± 0.046 |
| ln near one | 32 | 1.107 ± 0.006 | **1.120 ± 0.014** | 1.248 ± 0.015 |
| ln near one | 4,096 | 1.127 ± 0.023 | **1.102 ± 0.004** | 1.232 ± 0.008 |
| ln subnormal | 1 | 3.426 ± 0.038 | **2.765 ± 0.043** | 36.287 ± 0.462 |
| ln subnormal | 32 | 2.964 ± 0.068 | **2.279 ± 0.030** | 35.528 ± 0.272 |
| ln subnormal | 4,096 | 2.872 ± 0.040 | **2.226 ± 0.080** | 35.888 ± 1.017 |
| tan lens | 1 | 1.538 ± 0.024 | **1.555 ± 0.029** | 3.751 ± 0.019 |
| tan lens | 32 | 1.448 ± 0.014 | **1.454 ± 0.022** | 3.093 ± 0.047 |
| tan lens | 4,096 | 1.449 ± 0.013 | **1.475 ± 0.036** | 3.140 ± 0.049 |
| tan wide | 1 | 2.236 ± 0.049 | **2.289 ± 0.058** | 4.018 ± 0.165 |
| tan wide | 32 | 2.303 ± 0.091 | **2.267 ± 0.067** | 3.277 ± 0.124 |
| tan wide | 4,096 | 2.208 ± 0.072 | **2.219 ± 0.069** | 3.203 ± 0.166 |
| tan huge | 1 | 4.435 ± 0.200 | **4.330 ± 0.123** | 6.006 ± 0.073 |
| tan huge | 32 | 3.812 ± 0.096 | **3.537 ± 0.040** | 4.895 ± 0.091 |
| tan huge | 4,096 | 5.901 ± 0.214 | **3.564 ± 0.081** | 5.587 ± 0.364 |
| hypot planar | 1 | 1.309 ± 0.024 | **1.317 ± 0.028** | 1.664 ± 0.058 |
| hypot planar | 32 | 0.598 ± 0.009 | **0.621 ± 0.012** | 1.451 ± 0.052 |
| hypot planar | 4,096 | 0.597 ± 0.007 | **0.600 ± 0.011** | 1.408 ± 0.022 |
| hypot extremes | 1 | 1.287 ± 0.010 | **1.322 ± 0.048** | 1.630 ± 0.044 |
| hypot extremes | 32 | 0.615 ± 0.023 | **0.640 ± 0.045** | 1.430 ± 0.025 |
| hypot extremes | 4,096 | 0.598 ± 0.005 | **0.618 ± 0.029** | 1.414 ± 0.032 |

WASM, Node 24.22.1, the same arena built for `wasm32-unknown-unknown` with simd128, 15 rotated
samples per row. Quiet lane: 1.7 of 16 cores busy before, load 9.4, pinned to cores 6 and 7;
everything else kept 4.2 cores busy during the 28.6 s run, so this run is noisier than the native
one. Bevy std is Rust's libm, which Bevy's default `ops` reach in WASM; JS is `Math` in V8.

| Case | Count | Previous | Integra | Bevy std | JS `Math` |
|---|---:|---:|---:|---:|---:|
| power wide | 1 | 5.850 ± 0.069 | **5.018 ± 0.097** | 24.843 ± 0.248 | 8.811 ± 0.194 |
| power wide | 32 | 4.938 ± 0.046 | **3.976 ± 0.101** | 22.741 ± 0.413 | 7.824 ± 0.123 |
| power wide | 4,096 | 4.925 ± 0.087 | **3.986 ± 0.097** | 24.595 ± 0.767 | 7.892 ± 0.132 |
| power damping | 1 | 3.211 ± 0.037 | **3.223 ± 0.092** | 22.136 ± 0.587 | 8.740 ± 0.156 |
| power damping | 32 | 2.642 ± 0.061 | **2.376 ± 0.071** | 19.864 ± 0.324 | 7.880 ± 0.223 |
| power damping | 4,096 | 2.644 ± 0.040 | **2.288 ± 0.016** | 19.920 ± 0.336 | 7.855 ± 0.129 |
| power near one | 1 | 4.675 ± 0.095 | **4.672 ± 0.088** | 26.805 ± 1.287 | 8.902 ± 0.238 |
| power near one | 32 | 4.214 ± 0.136 | **4.174 ± 0.192** | 24.334 ± 1.849 | 8.501 ± 0.552 |
| power near one | 4,096 | 4.200 ± 0.203 | **4.148 ± 0.306** | 26.681 ± 1.857 | 8.723 ± 0.170 |
| power tiny base | 1 | 9.454 ± 0.341 | **7.774 ± 0.207** | 95.330 ± 2.895 | 9.699 ± 0.525 |
| power tiny base | 32 | 7.552 ± 0.133 | **6.697 ± 0.397** | 86.028 ± 1.621 | 8.031 ± 0.317 |
| power tiny base | 4,096 | 7.378 ± 0.153 | **6.039 ± 0.088** | 88.680 ± 1.215 | 7.708 ± 0.084 |
| power tiny result | 1 | 3.211 ± 0.031 | **3.186 ± 0.041** | 113.365 ± 0.762 | 8.555 ± 0.051 |
| power tiny result | 32 | 2.647 ± 0.045 | **2.321 ± 0.021** | 110.737 ± 1.220 | 7.745 ± 0.106 |
| power tiny result | 4,096 | 2.606 ± 0.043 | **2.479 ± 0.059** | 112.553 ± 1.909 | 8.179 ± 0.214 |
| atan2 wide | 1 | 6.202 ± 0.251 | **4.719 ± 0.149** | 5.597 ± 0.304 | 6.854 ± 0.461 |
| atan2 wide | 32 | 4.844 ± 0.126 | **4.078 ± 0.133** | 4.945 ± 0.277 | 6.262 ± 0.379 |
| atan2 wide | 4,096 | 11.515 ± 0.504 | **10.399 ± 0.858** | 14.846 ± 0.637 | 20.129 ± 0.455 |
| atan2 shallow | 1 | 5.086 ± 0.085 | **4.093 ± 0.086** | 4.375 ± 0.133 | 5.500 ± 0.304 |
| atan2 shallow | 32 | 4.484 ± 0.100 | **3.881 ± 0.160** | 4.088 ± 0.142 | 5.017 ± 0.294 |
| atan2 shallow | 4,096 | 4.425 ± 0.126 | **3.473 ± 0.060** | 6.120 ± 0.118 | 8.585 ± 0.470 |
| atan2 scales | 1 | 2.854 ± 0.028 | **1.128 ± 0.022** | 2.989 ± 0.050 | 2.972 ± 0.046 |
| atan2 scales | 32 | 2.669 ± 0.025 | **1.800 ± 0.028** | 4.835 ± 0.061 | 4.232 ± 0.065 |
| atan2 scales | 4,096 | 8.225 ± 0.283 | **2.932 ± 0.232** | 9.154 ± 0.489 | 13.460 ± 0.708 |
| atan wide | 1 | 3.896 ± 0.067 | 3.748 ± 0.099 | 3.346 ± 0.047 | 3.968 ± 0.070 |
| atan wide | 32 | 3.628 ± 0.123 | **2.370 ± 0.059** | 2.495 ± 0.148 | 3.375 ± 0.097 |
| atan wide | 4,096 | 3.754 ± 0.141 | **2.288 ± 0.089** | 3.079 ± 0.108 | 4.988 ± 0.217 |
| asin wide | 1 | 5.174 ± 0.256 | **2.836 ± 0.081** | 2.877 ± 0.125 | 3.562 ± 0.107 |
| asin wide | 32 | 3.505 ± 0.248 | 2.246 ± 0.042 | 2.196 ± 0.045 | 3.601 ± 0.071 |
| asin wide | 4,096 | 3.262 ± 0.193 | **2.139 ± 0.043** | 2.311 ± 0.093 | 5.953 ± 0.229 |
| acos wide | 1 | 4.675 ± 0.088 | **2.825 ± 0.031** | 2.937 ± 0.046 | 3.566 ± 0.019 |
| acos wide | 32 | 3.622 ± 0.021 | 2.280 ± 0.059 | 2.053 ± 0.047 | 3.063 ± 0.023 |
| acos wide | 4,096 | 3.709 ± 0.177 | **2.204 ± 0.049** | 2.508 ± 0.130 | 4.987 ± 0.202 |
| ln wide | 1 | 3.030 ± 0.081 | **2.165 ± 0.056** | 4.618 ± 0.183 | 5.003 ± 0.153 |
| ln wide | 32 | 2.655 ± 0.112 | **1.702 ± 0.071** | 3.202 ± 0.154 | 4.733 ± 0.319 |
| ln wide | 4,096 | 2.569 ± 0.110 | **1.627 ± 0.062** | 3.122 ± 0.166 | 4.851 ± 0.277 |
| ln near one | 1 | 2.126 ± 0.099 | **2.103 ± 0.121** | 4.692 ± 0.235 | 4.892 ± 0.451 |
| ln near one | 32 | 1.775 ± 0.064 | **1.802 ± 0.108** | 3.212 ± 0.151 | 4.268 ± 0.405 |
| ln near one | 4,096 | 1.762 ± 0.048 | **1.709 ± 0.054** | 3.070 ± 0.112 | 4.131 ± 0.156 |
| ln subnormal | 1 | 4.966 ± 0.131 | **3.616 ± 0.112** | 41.935 ± 0.655 | 4.986 ± 0.129 |
| ln subnormal | 32 | 4.275 ± 0.135 | **3.063 ± 0.123** | 42.938 ± 0.827 | 4.208 ± 0.095 |
| ln subnormal | 4,096 | 4.167 ± 0.102 | **2.799 ± 0.070** | 43.281 ± 1.772 | 4.394 ± 0.049 |
| tan lens | 1 | 2.221 ± 0.041 | **2.230 ± 0.049** | 3.612 ± 0.054 | 3.724 ± 0.067 |
| tan lens | 32 | 1.931 ± 0.031 | **1.961 ± 0.084** | 2.201 ± 0.054 | 3.349 ± 0.065 |
| tan lens | 4,096 | 1.895 ± 0.026 | **1.864 ± 0.024** | 2.178 ± 0.051 | 3.616 ± 0.071 |
| tan wide | 1 | 3.582 ± 0.081 | **3.505 ± 0.036** | 4.977 ± 0.089 | 7.742 ± 0.206 |
| tan wide | 32 | 3.056 ± 0.021 | **3.174 ± 0.190** | 4.055 ± 0.137 | 8.481 ± 0.274 |
| tan wide | 4,096 | 3.391 ± 0.168 | **3.388 ± 0.234** | 5.810 ± 0.241 | 12.781 ± 0.557 |
| tan huge | 1 | 9.741 ± 0.129 | **6.290 ± 0.123** | 98.807 ± 1.804 | 62.914 ± 0.511 |
| tan huge | 32 | 8.777 ± 0.159 | **5.247 ± 0.066** | 72.007 ± 1.024 | 58.230 ± 1.469 |
| tan huge | 4,096 | 12.703 ± 0.407 | **5.473 ± 0.223** | 77.324 ± 3.155 | 80.314 ± 1.734 |
| hypot planar | 1 | 1.421 ± 0.057 | **1.427 ± 0.041** | 2.918 ± 0.072 | 11.015 ± 0.614 |
| hypot planar | 32 | 0.703 ± 0.055 | **0.750 ± 0.070** | 1.820 ± 0.091 | 10.215 ± 0.930 |
| hypot planar | 4,096 | 0.710 ± 0.036 | **0.720 ± 0.037** | 1.829 ± 0.054 | 14.313 ± 0.838 |
| hypot extremes | 1 | 1.438 ± 0.078 | **1.371 ± 0.045** | 2.393 ± 0.129 | 10.548 ± 0.939 |
| hypot extremes | 32 | 0.668 ± 0.016 | **0.679 ± 0.029** | 1.535 ± 0.042 | 10.298 ± 0.708 |
| hypot extremes | 4,096 | 0.668 ± 0.009 | **0.674 ± 0.010** | 1.708 ± 0.074 | 12.341 ± 0.253 |

Bold marks a row integra wins against both. An earlier, calmer quiet run of only the arc rows (the
same arc kernels; 3.0 of 16 cores busy before, load 4.5, cores 12 and 14, 2.1 cores busy elsewhere
during its 4.7 s) has Rust's libm ahead on all nine:

| Case | Count | Previous | Integra | Bevy std | JS `Math` |
|---|---:|---:|---:|---:|---:|
| atan wide | 1 | 3.976 ± 0.149 | 3.810 ± 0.027 | 3.418 ± 0.022 | 3.988 ± 0.068 |
| atan wide | 32 | 3.665 ± 0.097 | 2.302 ± 0.062 | 2.004 ± 0.044 | 3.402 ± 0.078 |
| atan wide | 4,096 | 3.732 ± 0.092 | 2.303 ± 0.033 | 2.111 ± 0.033 | 4.928 ± 0.104 |
| asin wide | 1 | 4.894 ± 0.108 | 2.792 ± 0.050 | 2.513 ± 0.055 | 3.513 ± 0.053 |
| asin wide | 32 | 3.305 ± 0.036 | 2.274 ± 0.059 | 2.086 ± 0.063 | 3.735 ± 0.135 |
| asin wide | 4,096 | 3.162 ± 0.073 | 2.153 ± 0.040 | 2.093 ± 0.064 | 6.035 ± 0.287 |
| acos wide | 1 | 4.695 ± 0.068 | 2.852 ± 0.052 | 2.653 ± 0.019 | 4.431 ± 0.050 |
| acos wide | 32 | 3.694 ± 0.040 | 2.319 ± 0.068 | 1.852 ± 0.034 | 3.204 ± 0.090 |
| acos wide | 4,096 | 4.049 ± 0.145 | 2.400 ± 0.104 | 2.137 ± 0.072 | 5.373 ± 0.276 |

So in WASM, `atan`, `asin` and `acos` still trail Rust's libm by 3–25% (it evaluates a short
binary32 rational with branches over the same intervals), although they are up to 1.75× faster
than before (`atan` at count 1 only 4%) and lead V8's `Math` on every row. Every other WASM row
is a win. One more attempt, taking `x` itself as the signed magnitude below 1/2 in the branched
arc reduction (no sign bits moved between float and integer registers), gave no measurable
change in an A/B screen at load 8 and was dropped. In the final full WASM run above, which was
noisier, libm leads three of the nine arc rows.

### Verification

`deterministic_transcendentals --verify-exhaustive` (new) checks every binary32 input of each
one-argument operation on every core against the binary64 oracle, and 2^32 random pairs for each
two-argument operation, half of them raw bits and half shaped to the evaluated range.
"Not rounded" counts results that differ from the rounded binary64 value; the worst error is
measured against the unrounded value in ULPs of its binade, so a result at a power of two is not
charged the smaller spacing below it (an earlier version of this measure reported up to 0.9955 ULP
for results that are correctly rounded):

| Operation | Inputs | Max ULP | Not rounded (frozen) | Worst error | Changed bits |
|---|---:|---:|---:|---:|---:|
| `sin_cos` | 2^32, all | 1 below 8,192 rad | — | — | 0 (`before_fold`) |
| `atan` | 2^32, all | 1 | 233,932 (0) | 0.5077 | 233,932 |
| `asin` | 2^32, all | 1 | 197,870 (2) | 0.5069 | 197,872 |
| `acos` | 2^32, all | 1 | 54,813 (23) | 0.5068 | 54,836 |
| `ln` | 2^32, all | 1 | 6,606 (2) | 0.6170 | 6,608 |
| `tan` | 2^32, all | 1 | 344 (344) | 0.5000 | 0 |
| `exp` | 2^32, all | 1 | 735 | 0.5000 | — (code unchanged) |
| `powf` | 2^32 random pairs | 1 | 12,783,292 | — | 12,783,200 |
| `atan2` | 2^32 random pairs | 1 | 326,776 | — | 326,776 |
| `hypot` | 2^32 random pairs | 1 | 0 | — | 0 |

The `sin_cos` row is `deterministic_trig --verify-exhaustive` (also new): every input returns the
bits of the production before the folded table, and is within one ULP below 8,192 radians. The
residual "not rounded" results of `tan` and `exp`, at a worst error of 0.5000, lie within 0.00005
ULP of a rounding midpoint, where the binary64 oracle cannot decide the rounding. `exp` computes
what it did before; its 128-entry table reduction is now shared with `powf` as `exp2_scale`. The
pair sweeps ran on 8 threads (the generator is seeded per thread), 2 min 41 s for the whole
check. Native and WASM agree on the arena's verification corpus (`6ac81891b087d8d5` for the
transcendentals, `52122890c03e8abb` for `sin_cos`, `1284ea89a1bfb737` for `exp`, unchanged). The
814 replay checkpoints of `games/shinobi-society/rules/tests/game/spatial_hashes.rs`
(`SPATIAL_HASHES=before` with this pass's kernel files reset to their state before it, `after`
with them as they are, both on the same tree) keep every world, view and prediction hash. Eight
camera hashes of `battle-7`, from tick 2,550 on, move, most likely through the camera's lock-on
heading and pitch (`aiming/lock.rs` calls `math::atan2` and `math::asin`), which now round 1
ULP differently on a few inputs. No test pins those hashes.

Reproduce with the arena commands of the first transcendentals section, then
`/tmp/deterministic-transcendentals --verify-exhaustive`, and for `sin_cos` with the trig section's
commands (`--verify-exhaustive` there too). Verdict runs use `quiet --pin 2 --` before each
timing command.

## WebAssembly inverse trigonometry as V8 compiles it (sub-salt-7axj, 2026-11-24)

This pass took the *Below the bar* rows of the inverse trigonometry: WASM `atan`, `asin` and
`acos`, where Rust's libm (Bevy's `ops` in WebAssembly) led all nine rows on the Core Ultra 9
275HX, and native `atan2` wide/4,096. It ran on a different machine, an 11th Gen Core i9-11900H
(8 Tiger Lake cores, 16 threads, WSL2), Rust 1.100.0, Node 24.22.1, among sibling benchmarks and
builds that kept up to ten cores busy; each table says what the quiet lane reported. Results do
not carry over between the two CPUs: here the previous production already led libm on most arc
rows in calm runs, and lost `asin` count 1 and `acos` 32/4,096 in a loaded one.

### What V8 makes of the kernels

Method: a probe module with one exported loop per engine in the arena's shape (black-boxed
slices, one store per input), built like the arena and disassembled with
`node --print-wasm-code --no-liftoff --no-wasm-lazy-compilation`; a script counts the
instructions of each innermost loop.

- LLVM vectorises the previous production's three arc kernels, four inputs an iteration as two
  f64x2 halves. It cannot vectorise libm (calls into `compiler_builtins`); V8 inlines `atanf`,
  `asinf` and `acosf` into a scalar loop of short binary32 code with integer range tests.
- In the vector body V8 rematerialises every splat constant each iteration (`movq r10, imm64;
  vmovq; vpunpcklqdq`, three instructions per constant), spills what does not fit in sixteen
  registers, and converts the binary32 inputs and outputs lane by lane (about six instructions a
  pair out, four to eight in). `asin` and `acos` took 38.0 and 38.5 instructions an input, a
  quarter of them constants.
- The count-1 rows run the vector loop's scalar remainder. There V8 lowers every binary64 select
  to a compare and a branch after evaluating both operands, and a sign flip of a computed binary64
  (`from_bits(to_bits() ^ sign)`) goes through an integer register and back, about seven cycles
  on the chain. Both the instructions on the path and its latency count: a variant that applied
  the sign to the rounded result (fewer instructions, eleven more cycles at the end of the chain)
  was 30% slower at count 1.
- Integer bit tests are cheap in scalar V8 and dear in its SIMD: an unsigned i32x4 compare becomes
  max, equal and not, and the mask then widens to 64-bit lanes.

### The change

- `asin` and `acos` choose their half with one branch on every target; the native mask form and
  the WebAssembly branch form are gone. The test is `|x| > 1/2` in binary64. Below it, `s` is `x`
  itself (no magnitude, no sign flip) and `z = x²`. Above, `z = 1/2 - |x|/2`, which is `(1 - |x|)/2`
  exactly up to 1 and, clamped at 0, stands for the clamped magnitude past it, so the magnitude's
  own clamp goes; the signs sit on constants. Vector loops if-convert the branch (LLVM turns `z`
  into the minimum of its two candidates), and the scalar remainder keeps it, natively as in
  WebAssembly.
- `atan` writes its fold and its π/6 shift as branches, as `atan2`'s octant does, instead of
  selects.
- `atan2` is unchanged.

Each runs production's operations on the path taken, so no result bit changes (verification
below). V8's instruction counts per input of the vector body, and of the scalar loop as compiled:

| Kernel | Vector body, previous → now | Scalar loop, previous → now |
|---|---:|---:|
| `asin` | 38.0 → 34.5 | 76 → 67 |
| `acos` | 38.5 → 36.0 | 80 → 71 |
| `atan` | 34.8 → 35.8 | 90 → 81 |

Natively (SSE2, instructions per four-input vector iteration) `asin` goes 119 → 118, `acos`
120 → 125 and `atan` 122 → 133; the batch rows below stay within the MADs of the previous
kernel or faster.

### Verdict: `deterministic_transcendentals`, inverse rows

The arena of the first transcendentals section (kernel crates on the dev profile, arena binary
with `rustc -C opt-level=3`, WASM with simd128), `TRANSCENDENTALS_PREFIX=a`, native then WASM in
one quiet run: 1.6 of 16 cores busy before (load 16.3 falling from a burst), pinned to cores 11
and 15, everything else kept 0.5 cores busy during the 15.2 s run. Median ± MAD ns per call, 15
rotated samples. "Previous" is the production at the start of this pass, frozen in
`deterministic_transcendentals/previous.rs`; `atan2`'s two columns run the same code. Bold marks
a win over every reference: 36 of 36.

| Case | Count | Previous | Integra | Bevy std |
|---|---:|---:|---:|---:|
| atan2 wide | 1 | 6.004 ± 0.131 | **5.952 ± 0.157** | 12.321 ± 0.587 |
| atan2 wide | 32 | 5.113 ± 0.040 | **5.158 ± 0.039** | 9.702 ± 0.220 |
| atan2 wide | 4,096 | 5.173 ± 0.121 | **8.055 ± 0.245** | 9.571 ± 0.177 |
| atan2 shallow | 1 | 5.695 ± 0.084 | **5.517 ± 0.041** | 12.044 ± 0.315 |
| atan2 shallow | 32 | 4.699 ± 0.057 | **4.663 ± 0.028** | 9.816 ± 0.134 |
| atan2 shallow | 4,096 | 4.800 ± 0.211 | **4.837 ± 0.309** | 9.756 ± 0.221 |
| atan2 scales | 1 | 1.502 ± 0.010 | **1.728 ± 0.017** | 7.569 ± 0.300 |
| atan2 scales | 32 | 2.164 ± 0.007 | **2.135 ± 0.015** | 5.749 ± 0.153 |
| atan2 scales | 4,096 | 2.912 ± 0.363 | **2.852 ± 0.217** | 7.932 ± 1.126 |
| atan wide | 1 | 5.261 ± 0.020 | **4.058 ± 0.027** | 6.351 ± 0.024 |
| atan wide | 32 | 2.705 ± 0.029 | **2.570 ± 0.025** | 5.238 ± 0.020 |
| atan wide | 4,096 | 2.476 ± 0.143 | **2.576 ± 0.181** | 5.769 ± 0.490 |
| asin wide | 1 | 4.059 ± 0.028 | **2.746 ± 0.033** | 6.046 ± 0.033 |
| asin wide | 32 | 2.227 ± 0.029 | **2.065 ± 0.019** | 5.350 ± 0.229 |
| asin wide | 4,096 | 2.031 ± 0.026 | **1.955 ± 0.039** | 5.289 ± 0.055 |
| acos wide | 1 | 3.927 ± 0.012 | **2.824 ± 0.025** | 6.168 ± 0.109 |
| acos wide | 32 | 2.228 ± 0.009 | **2.122 ± 0.005** | 5.008 ± 0.016 |
| acos wide | 4,096 | 2.001 ± 0.008 | **1.974 ± 0.004** | 5.160 ± 0.027 |

| Case | Count | Previous | Integra | Bevy std | JS `Math` |
|---|---:|---:|---:|---:|---:|
| atan2 wide | 1 | 7.976 ± 0.170 | **7.938 ± 0.179** | 10.776 ± 0.227 | 12.896 ± 0.473 |
| atan2 wide | 32 | 5.835 ± 0.042 | **5.901 ± 0.054** | 7.012 ± 0.046 | 11.326 ± 0.097 |
| atan2 wide | 4,096 | 9.495 ± 0.143 | **7.420 ± 0.339** | 13.187 ± 0.224 | 21.264 ± 0.395 |
| atan2 shallow | 1 | 7.950 ± 0.486 | **7.780 ± 0.460** | 9.213 ± 0.392 | 9.856 ± 0.323 |
| atan2 shallow | 32 | 5.323 ± 0.136 | **5.237 ± 0.076** | 5.536 ± 0.075 | 8.717 ± 0.085 |
| atan2 shallow | 4,096 | 5.660 ± 0.399 | **5.761 ± 0.393** | 7.620 ± 0.439 | 11.701 ± 0.617 |
| atan2 scales | 1 | 2.043 ± 0.016 | **2.053 ± 0.024** | 5.959 ± 0.198 | 6.355 ± 0.130 |
| atan2 scales | 32 | 2.607 ± 0.014 | **2.611 ± 0.022** | 6.330 ± 0.098 | 7.474 ± 0.109 |
| atan2 scales | 4,096 | 2.645 ± 0.034 | **2.781 ± 0.066** | 5.644 ± 0.059 | 11.884 ± 0.173 |
| atan wide | 1 | 6.746 ± 0.118 | **6.361 ± 0.059** | 6.967 ± 0.046 | 8.209 ± 0.118 |
| atan wide | 32 | 3.435 ± 0.045 | **3.357 ± 0.054** | 4.652 ± 0.074 | 6.432 ± 0.155 |
| atan wide | 4,096 | 3.229 ± 0.031 | **3.201 ± 0.037** | 4.643 ± 0.146 | 7.498 ± 0.088 |
| asin wide | 1 | 5.305 ± 0.058 | **4.416 ± 0.037** | 5.445 ± 0.076 | 7.127 ± 0.092 |
| asin wide | 32 | 3.337 ± 0.056 | **3.035 ± 0.061** | 3.457 ± 0.073 | 6.413 ± 0.224 |
| asin wide | 4,096 | 3.569 ± 0.313 | **3.189 ± 0.243** | 3.614 ± 0.143 | 8.291 ± 0.665 |
| acos wide | 1 | 5.129 ± 0.070 | **4.468 ± 0.076** | 5.821 ± 0.065 | 7.265 ± 0.080 |
| acos wide | 32 | 3.361 ± 0.067 | **3.176 ± 0.039** | 3.394 ± 0.049 | 5.826 ± 0.108 |
| acos wide | 4,096 | 3.227 ± 0.024 | **3.166 ± 0.042** | 3.619 ± 0.132 | 6.629 ± 0.106 |

A second quiet run of the same binaries (3.3 of 16 cores busy before, load 5.7, cores 11 and 15,
1.7 cores busy elsewhere) also has integra ahead of every reference on all 36 rows, and faster
than the previous kernel on the same `asin`, `acos` and `atan` rows except WASM `atan` 32 and
4,096 (3.648 → 3.688, 3.531 → 3.556, inside the MADs). Native `atan` 4,096 is the one row behind
the previous kernel in both runs, 2.686 → 2.727 and 2.476 → 2.576, inside the MADs each time:
the branch form costs it eleven SSE2 instructions per four inputs. In WebAssembly the narrowest
margins over libm are `acos` 32 (7% and 5%) and `atan` count 1 (9% and 5%). Before this pass the
frozen kernel took `atan` count 1 in 6.746 and 8.407 ± 1.239 against libm's 6.967 and
8.069 ± 0.635, so it sat on the line.

### Candidates that lost

One interleaved screen in the second run's quiet session, 15 samples per engine, ns per call at
count 1 / 32 / 4,096. "Production" is the chosen form, "previous" the frozen kernel. All
candidates return the same bits as the previous kernel on the arena's verification corpus.

| Candidate | WASM | Native |
|---|---|---|
| `asin` production | 4.630 / 3.109 / 3.102 | 2.801 / 2.184 / 2.216 |
| `asin` previous | 5.503 / 3.388 / 3.220 | 4.113 / 2.299 / 2.310 |
| `asin` Rust libm (native: glibc) | 6.117 / 3.616 / 3.720 | 6.189 / 5.545 / 6.085 |
| `asin`, half from the binary32 bits (integer compare) | 4.569 / 3.459 / 3.540 | 3.106 / 2.261 / 2.449 |
| `asin`, test and clamp in binary32 (the old mask form's glue) | 4.738 / 3.241 / 3.135 | 2.983 / 2.230 / 2.115 |
| `asin`, selects, `z` the minimum of its candidates | 5.774 / 3.237 / 3.247 | 4.091 / 2.288 / 2.290 |
| `asin`, `√z` in both halves, sign on the rounded result | 7.200 / 3.304 / 2.809 | 5.255 / 2.401 / 2.070 |
| `asin`, branch-free table rows | 7.538 / 4.919 / 4.907 | 5.346 / 4.765 / 4.904 |
| `acos` production | 4.566 / 3.273 / 3.267 | 2.915 / 2.300 / 2.172 |
| `acos` previous | 5.492 / 3.439 / 3.545 | 4.178 / 2.423 / 2.136 |
| `acos` Rust libm (native: glibc) | 6.093 / 3.622 / 3.653 | 6.271 / 5.548 / 5.553 |
| `acos`, half from the binary32 bits | 4.542 / 3.648 / 3.607 | 3.003 / 2.275 / 2.173 |
| `acos`, test and clamp in binary32 | 4.749 / 3.421 / 3.292 | 2.963 / 2.327 / 2.137 |
| `acos`, selects | 5.723 / 3.411 / 3.260 | 3.972 / 2.357 / 2.121 |
| `atan` production | 6.414 / 3.671 / 3.602 | 4.536 / 2.986 / 2.765 |
| `atan` previous | 6.978 / 3.609 / 3.407 | 5.586 / 2.993 / 2.686 |
| `atan` Rust libm (native: glibc) | 7.472 / 5.404 / 5.422 | 6.875 / 5.632 / 6.050 |
| `atan`, nested branches to the four reductions | 5.531 / 4.590 / 4.591 | 3.502 / 3.316 / 3.462 |
| `atan`, sign by a product after the division | 6.742 / 3.655 / 3.551 | 5.861 / 3.077 / 2.836 |
| `atan`, the fold's signs carried by its operands | 7.405 / 4.038 / 3.903 | 4.671 / 3.133 / 2.924 |

- The integer half test gives the shortest lone call, but in V8's SIMD it costs 40.5 and 43.3
  instructions an input (the unsigned compare and the widening above). The binary32 test is
  natively the best vector body (110 and 119 SSE2 instructions per four inputs) and 39.8 and 40.3
  an input in V8. Selects shorten V8's vector body to 33.5 but make a lone call evaluate both
  halves. A square root in both halves with the sign on the result gets 31.5 (29.0 with Horner,
  which was slower in batches) but puts the root and the sign on a lone call's chain. The
  branch-free table rows (z a quadratic in |x|, `s` and `a` by row) have every table load folded
  into a memory operand by V8, but LLVM does not vectorise them.
- Not timed in a quiet run: coefficients read through relaxed atomics, so V8 would load rather
  than rematerialise them (LLVM proves the statics constant and folds them back), and the previous
  kernels behind `#[inline(never)]`, whose loops stay scalar (V8 inlines them again; slower
  batches in a loaded screen).
- `atan`'s nested branches start the division as soon as `x` is converted, the fastest lone call
  on both targets, but if-converting four cases costs 53.3 instructions an input and every batch.
  With the shift alone as a branch, LLVM's SimplifyCFG flattens it back to production's selects.
- `atan2` with its axis exits marked `std::hint::cold_path()` vectorises on both targets (64.0
  instructions an input in V8) and wins wide and shallow batches (native wide/4,096 4.127 against
  production's 7.746 and glibc's 9.558). A vector body evaluates every lane, though, so the exits
  no longer save the division: `scales`, where most pairs exit, loses at 32 and 4,096 on both
  targets (native 4.282 and 4.162 against 2.354 and 2.404; WASM 5.551 and 5.491 against 2.777 and
  4.735), and lone calls slow down (scales/1 11% natively and 22% in WASM, shallow/1 15% in
  WASM). Production's branch form stays, since the rules call `atan2` one at a time.

### Native `atan2` wide/4,096

Still below the bar on this machine. The arena runs production's loop twice per row, as
"previous" and "integra"; in five quiet runs they took 9.358, 5.661, 5.050, 9.901 and 5.173 ns
and 15.230, 9.569, 8.064, 13.045 and 8.055 ns, against glibc's 17.102, 9.809, 8.904, 11.064 and
9.571. Random octants defeat the branch predictor in either copy and the copies' code placement
decides how badly; the "integra" copy lost one run (13.045 ± 2.346 against 11.064 ± 1.615).

### Verification

`deterministic_transcendentals --verify-exhaustive` with the final kernels, 16 threads, about five
minutes:
`atan`, `asin` and `acos` return the frozen kernel's bits on every binary32 input (0 changes;
233,932, 197,870 and 54,813 results off the rounded oracle as before, worst 0.5077, 0.5069 and
0.5068 ULP), and `atan2` returns them on 2^32 random pairs (0 changes, 326,224 off the rounded
value; the pairs depend on the thread count, so this differs from the 8-thread count above).
Native and WASM agree on the verification corpus with the unchanged checksum
`6ac81891b087d8d5`. `cargo test -p integra-kernel -p integra-math` passes. No game digest can
move, since no output does.

### The same arena on the Core Ultra 9 275HX (orange-7zv5, 2026-11-25)

The earlier verdict, where Rust's libm led all nine arc rows, came from the 275HX sandbox; this
section's tables are from an i9-11900H. The orchestrator rebuilt the arena from the final sources
on the 275HX (the build commands of *Deterministic powers and inverse trigonometry*; native and
WASM checksums both `6ac81891b087d8d5`, 0 `atan`/`asin`/`acos`/`atan2` results changed from the
frozen bits) and ran the web arena under `quiet --pin 2` (Node 24.22.1, rustc 1.100.0). Neither run
was calm: 4.5 and 5.7 cores busy elsewhere while they ran (a third, with 9.8 busy, is discarded).
ns per call, median ± MAD, run 1 / run 2:

| Case | Count | Integra | Rust libm | V8 `Math` |
|---|---:|---:|---:|---:|
| atan wide | 1 | 3.958 ± 0.241 / 3.583 ± 0.123 | 3.946 ± 0.253 / 3.512 ± 0.095 | 4.572 / 4.190 |
| atan wide | 32 | 2.678 ± 0.215 / 2.459 ± 0.077 | 2.536 ± 0.140 / 2.462 ± 0.084 | 3.697 / 3.517 |
| atan wide | 4,096 | **2.421** ± 0.130 / **2.467** ± 0.127 | 3.168 ± 0.176 / 3.287 ± 0.199 | 5.228 / 5.388 |
| asin wide | 1 | **2.401** ± 0.068 / **2.623** ± 0.122 | 3.300 ± 0.303 / 3.213 ± 0.170 | 3.998 / 4.137 |
| asin wide | 32 | 2.345 ± 0.113 / 2.496 ± 0.237 | 2.439 ± 0.090 / 2.448 ± 0.135 | 4.103 / 4.238 |
| asin wide | 4,096 | **2.362** ± 0.122 / **2.279** ± 0.096 | 2.457 ± 0.127 / 2.465 ± 0.144 | 6.842 / 6.494 |
| acos wide | 1 | **2.508** ± 0.017 / **2.430** ± 0.090 | 3.261 ± 0.156 / 3.190 ± 0.128 | 4.473 / 3.796 |
| acos wide | 32 | 2.509 ± 0.189 / 2.316 ± 0.102 | **2.094** ± 0.058 / **2.149** ± 0.072 | 3.354 / 3.336 |
| acos wide | 4,096 | **2.300** ± 0.123 / **2.316** ± 0.088 | 2.613 ± 0.170 / 2.633 ± 0.189 | 4.654 / 5.638 |

On this core five rows lead, `atan` wide/1 and /32 and `asin` wide/32 tie inside the MADs, and
`acos` wide/32 still trails libm by 8–20%. That row stays under *Below the bar*. A calm run here
would settle the ties.

## Inverse trigonometry against libm's and glibc's own code (sub-vine-xv22, 2026-11-25)

This pass took the two *Below the bar* rows of the inverse trigonometry: WASM `acos` wide/32 on the
Core Ultra 9 275HX (with `atan` wide/1 and /32 and `asin` wide/32 tied there), and native `atan2`
wide/4,096. The rule was to read the competitors' own kernels and account for every instruction.

Machines and method. The 275HX is this sandbox (radarsu-rog); its VM exposes no performance
counters, and Hyper-V hides the hybrid core type (CPUID leaf 0x1A reads 0), so the runs print an
apparent clock beside them: a dependent chain of register adds, 4.1–5.1 GHz in the verdict runs.
The i9-11900H is radarsu-omen, whose VM exposes the core's counters (`perf_event_open`, user space;
the generic events are reliable there, the raw port events were not). The arena binaries, Node
24.22.1 and this sandbox's glibc 2.41 were copied there and run through that glibc's loader, so both
machines run the same code, including glibc's `atan2f`. That machine has no quiet lane: a script
waited for the one-minute load to drop below 2 and pinned cores 2 and 3. The arena build is the
one of *Deterministic powers and inverse trigonometry* (kernel crates on the dev profile, arena
binaries with `rustc -C opt-level=3`, WebAssembly with simd128). WebAssembly instruction counts are
of V8's code for the arena itself, the difference between a long run and none in one process, which
cancels start-up and compilation; V8 emits the same code on both CPUs.

### Native `atan2` wide/4,096

**What glibc does.** glibc 2.41's `atan2f` is CORE-MATH's correctly rounded one
([`e_atan2f.c`](https://github.com/bminor/glibc/blob/glibc-2.41/sysdeps/ieee754/flt-32/e_atan2f.c),
Sibidanov and Zimmermann). It has no data-dependent branch on the octant: two comparisons index
small tables, `z = (m[gt]·x + m[1-gt]·y)/(m[gt]·y + m[1-gt]·x)` picks the quotient by multiplying
by 0 and ±1, a 7/7 rational in z² on [0, 1] takes a second division, a table adds the octant's
offset, and a rounding test sends the rare hard cases to a slow path. It costs 133 instructions per
call and mispredicts nothing on random octants.

**Why production's two identical loops differ.** Counters on the 11900H, per element at 4,096,
minimum of five counts:

| Loop | Instructions | Cycles | Branches | Branch misses |
|---|---:|---:|---:|---:|
| production branch form, "previous" column (frozen copy) | 101.13 | 29.74 | 8.27 | 0.027 |
| production branch form, "integra" column | 100.62 | 33.23 | 9.77 | 0.330 |
| glibc `atan2f` | 133.01 | 41.39 | 11.25 | 0.001 |

The two copies have the same source, but LLVM orders the second axis exit's three tests
differently in the two instantiations (in one the NaN bound, the sign and then the exponent gap; in
the other the gap first), so they run 1.5 branches an element apart. The fixture repeats the same
4,096 random octants run after run, and the predictor memorises one copy's outcome sequence and
not the other's: 0.027 against 0.330 misses an element, 29.7 against 33.2 cycles. In a later
count the frozen copy missed 0.001. That is the 2× spread between "identical" loops: memorisation
of a repeated input sequence, which depends on branch layout and varies between runs. On the 275HX
the same branch form takes 6.9–7.5 ns against glibc's 4.7.

**What blocks vectorisation.** `-C llvm-args=-pass-remarks-analysis=loop-vectorize` on the branch
form in the arena's loop shape: "the cost-model indicates that vectorization is not beneficial".
It is legal; LLVM's scalar cost counts the evaluation behind the axis exits at half (the block
runs under a predicate), so a four-lane body that pays for every lane does not look cheaper. Without
the exits (form E of sub-llama-nq9s) it vectorises at width 4; marked `cold_path` (K) as well.

Candidates, every one returning production's bits (checked on 4 million raw pairs in the probe),
275HX quiet run (cores 3 and 7, 1.9 cores busy elsewhere), ns per call at count 1 / 32 / 4,096:

| Form | wide | shallow | scales |
|---|---|---|---|
| production (branches, axis exits) | 3.875 / 3.296 / 7.462 | 3.568 / 3.029 / 3.007 | 1.215 / 1.275 / 2.947 |
| glibc `atan2f` | 5.705 / 4.690 / 4.734 | 5.658 / 4.756 / 4.639 | 3.580 / 2.926 / 3.859 |
| **E: no axis exits (chosen natively)** | 3.478 / 2.540 / 2.598 | 3.179 / 2.549 / 2.564 | 2.389 / 2.578 / 2.529 |
| K: exits marked `cold_path` | 4.213 / 2.655 / 2.769 | 3.754 / 2.732 / 2.706 | 1.401 / 2.684 / 2.725 |
| K1: one combined exit, cold | 4.270 / 2.660 / 2.674 | 3.911 / 2.636 / 2.670 | 1.594 / 2.649 / 2.707 |
| M: exits as a select after the full evaluation | 4.252 / 3.507 / 6.670 | 3.871 / 3.295 / 3.177 | 2.480 / 2.540 / 5.811 |

E leads glibc on all nine rows and is faster than production on every row but `scales` 1 and 32,
where most pairs take an axis exit (exponent gaps of 28 or more) and production returns without a
division. K keeps those two rows closer (1.40, 2.68) but its exit tests cost every lone call: wide/1
4.21 against E's 3.48, shallow/1 3.75 against 3.18. M (no early return in the source) is not
vectorised and keeps the scalar branch shape. The rules call `atan2` on direction vectors (aim lock,
the wilds' placement, woodcutting, colossi, the spatial reach test), where an exit fires only within
2^-27 of an axis, so E serves them best; WebAssembly keeps production's exits, where the branch
form already leads every row (sub-salt-7axj). Counters on the 11900H for E: 48.5 instructions and
15.6 cycles an element at 4,096 (glibc 133 and 41.3), 106 and 25.5 cycles at wide/1 (production
124 and 27.8), 84 and 17.2 at scales/1 (production 42 and 8.0).

### WebAssembly `asin`, `acos` and `atan`

**What libm does.** Rust's libm (Bevy's `ops` in WebAssembly;
[`acosf`](https://github.com/rust-lang/rust/blob/0ef1bc386059596dada8fb65b50425aab2ea637a/library/compiler-builtins/libm/src/math/acosf.rs),
`asinf` and `atanf` are FreeBSD's, as Rust 1.100.0 bundles them) works in binary32: integer range
tests on the bits choose one of three intervals, and `acosf` and `asinf` evaluate a 3/1 rational
`p(z)/q(z)` with a division (`acosf` above 1/2 adds a second division for its split square root;
`asinf` finishes above 1/2 in binary64). `atanf` has five intervals, `ATAN_HI`/`ATAN_LO` tables and
an odd/even polynomial after a division. In the arena V8 does not inline it: every element
calls the `acosf` wrapper, which calls compiler-builtins' `acosf`.

**What it costs, in V8's code.** Instructions per element (11900H counters, arena, before this
pass): integra's vector loop 34.7 / 39.8 / 83.0 for `acos` at 4,096 / 32 / 1, libm 74.6 / 76.3 /
114.3; `asin` 34.5 / 39.5 / 82.7 against 62.6 / 63.4 / 97.6; `atan` 35.1 / 43.2 / 105.7 against
86.2 / 91.9 / 133.8. Integra runs half of libm's instructions and still trails it in batches:
at `acos` wide/32 the 275HX runs libm's scalar code at about 8 instructions a cycle and
integra's two-lane body at 3.3 (times below at its apparent 4.9 GHz), the 11900H at about 4.8 and
2.4 (at an assumed 4.5 GHz). V8's vector body for `acos` (144 instructions per four inputs)
rebuilds each of its nine constants from an immediate every iteration (`movq r10, imm64; vmovq;
vpunpcklqdq`), spills two, converts the second pair of inputs lane by lane (8 instructions) and
the four outputs lane by lane (13), so a quarter of it is glue around the arithmetic. Its scalar
remainder, which the count-1 rows and the last four inputs of every batch run, takes 49 instructions
below 1/2 and 67 above, 19 of them constants (`movq r10, [rip+…]; vmovq`, two each).

**What libm does not do.** Its binary32 arithmetic is a cheaper contract. Exhaustively in
WebAssembly against the binary64 oracle, libm is never more than one step from the rounded value,
but `acosf` is off it on 1,700,216,585 inputs, `atanf` on 1,717,759,310 and `asinf` on 4,220,748,
with worst errors of 0.918, 0.852 and 0.743 ulp of the exact value; integra documents at most
0.508 ulp (54,813, 233,932 and 197,870 results off the rounded value). And Bevy's `ops` are not
the same function on the two targets: natively they reach glibc, whose CORE-MATH kernels round
correctly. Two inputs, with the binary32 bits of each result:

| Call | Exact | Bevy std native (glibc) | Bevy std WebAssembly (libm) | Integra, both targets |
|---|---:|---:|---:|---:|
| `acos(-0.50042346)` (`0xbf001bc1`) | 2.094884176749 | `0x40061295` | `0x40061296` (0.918 ulp) | `0x40061295` (0.082 ulp) |
| `acos(0)` | 1.570796326795 | `0x3fc90fdb` | `0x3fc90fda` (0.633 ulp) | `0x3fc90fdb` (0.367 ulp) |
| `atan(0.69219553)` (`0x3f3133b9`) | 0.605468800790 | `0x3f1b0001` | `0x3f1b0000` (0.852 ulp) | `0x3f1b0001` (0.148 ulp) |
| `asin(0.47751188)` (`0x3ef47c74`) | 0.497820832058 | `0x3efee25f` | `0x3efee260` (0.743 ulp) | `0x3efee25f` (0.258 ulp) |

The rules depend on native = WebAssembly bits (the server runs natively, the client in a browser,
and `aiming/lock.rs` and `aiming/aim.rs` feed `asin` into the camera and aim state both run).

**libm's strategy at integra's contract.** The row form transplants libm's shape into integra's
arithmetic: an integer test on the binary32 bits picks a row of constants (`c`, `h`, `a`, `k` and
the six coefficients), z = h·x + c above 1/2 (the same (1 − |x|)/2), s = k·w with w = x or √z, and
the same binary64 operations as the branch form, so the same bits. V8 folds every row load into the
arithmetic as a memory operand, so the path takes 42 instructions below 1/2 and 47 above, with no
constant rebuilt; LLVM does not vectorise it (the row is a gather), so a lone call runs no vector
dispatch. In the arena (11900H counters) it takes 66.3 / 41.8 / 41.6 instructions per element for
`acos` at 1 / 32 / 4,096 and 64.1 / 43.1 / 41.9 for `asin`. The same shape for `atan`, eight rows
by range and sign with the sign folded into the row (σ(p·|x| + q) = p·x + σq exactly) and the
range chosen without branches: 78.5 / 52.2 / 50.7.

A timing-only decomposition separates the contract from the shape (275HX, quiet, cores 13 and 14,
2.5 cores busy elsewhere, two runs; a probe module in which V8 inlines libm, unlike the arena):

| `acos`, ns per call at 1 / 32 / 4,096 | Run 1 | Run 2 |
|---|---|---|
| row form (shipped in WebAssembly) | 1.834 / 2.035 / 2.319 | 1.802 / 2.011 / 2.235 |
| vector branch form (before) | 2.320 / 2.354 / 2.152 | 2.241 / 2.204 / 2.157 |
| libm `acosf` | 3.109 / 2.129 / 2.500 | 2.976 / 2.059 / 2.640 |
| row form, degree-2 correction (inaccurate; timing only) | 1.453 / 1.337 / 1.469 | 1.424 / 1.333 / 1.529 |
| row form in libm's own binary32 arithmetic (libm's accuracy) | 1.730 / 2.013 / 2.676 | 1.633 / 1.986 / 2.631 |
| no branch on the half (both halves through the row) | 3.342 / 3.077 / 2.734 | 3.252 / 2.861 / 2.757 |

With the correction cut from degree 5 to degree 2 (libm-class accuracy) the same shape runs
37–41% ahead of libm in batches: the degree-5 correction that the 0.508-ulp bound needs costs the
batch rows 0.7–0.8 ns an element, not the shape. libm's binary32 rational with its division costs
about what integra's binary64 correction does (the binary32 row form, 1.99–2.01 at 32). In this
probe, where each loop is its own function, the row form leads libm at 32 and 4,096; in the arena
(below) it trails by 3–5%, inside the 5–10% that the same code moves between processes.

**The change.** In WebAssembly, `asin` and `acos` take the row form; natively the branch form stays
(it vectorises, and leads glibc 2–2.5×). `atan` keeps the branch form on every target: its row form
won count 1 on both machines (2.92 against 3.36–3.54 on the 275HX) but lost the batch rows on the
11900H by 20–25% (a chain of conditional moves and a multiply on the path to the row's address),
and the rules do not call `atan`.

### Verdict runs

Three interleaved A/B rounds per machine, each round running the arena before this pass and after
it (WebAssembly then native, `TRANSCENDENTALS_PREFIX` `acos`, `asin`, `atan`). Each cell is the
median over the three rounds of the engine's median ± the median of its MADs, ns per call; "before"
is production's integra column in the arena built before this pass; "runs led" counts rounds where
integra beat every reference.

275HX: quiet lane, cores 12 and 14, 3.3 cores busy before and 4.5 elsewhere during the 96.8 s run
(load 14.4 falling), apparent clock 4.1–5.1 GHz.

| WebAssembly | Count | Before | Integra | Rust libm | V8 `Math` | Runs led |
|---|---:|---:|---:|---:|---:|---:|
| acos wide | 1 | 2.416 ± 0.031 | **1.817** ± 0.046 | 2.709 ± 0.075 | 4.171 ± 0.073 | 3/3 |
| acos wide | 32 | 2.428 ± 0.156 | 2.057 ± 0.024 | 1.964 ± 0.110 | 3.113 ± 0.068 | 0/3 |
| acos wide | 4,096 | 2.315 ± 0.071 | 2.272 ± 0.093 | 2.216 ± 0.094 | 5.282 ± 0.498 | 1/3 |
| asin wide | 1 | 2.292 ± 0.066 | **1.927** ± 0.055 | 2.649 ± 0.126 | 4.410 ± 0.225 | 3/3 |
| asin wide | 32 | 2.307 ± 0.114 | 2.085 ± 0.048 | 1.994 ± 0.062 | 3.641 ± 0.105 | 1/3 |
| asin wide | 4,096 | 2.173 ± 0.060 | 2.203 ± 0.059 | 2.102 ± 0.102 | 6.156 ± 0.322 | 1/3 |
| atan wide | 1 | 3.676 ± 0.184 | 3.487 ± 0.120 | 3.403 ± 0.057 | 4.063 ± 0.087 | 0/3 |
| atan wide | 32 | 2.482 ± 0.163 | 2.458 ± 0.134 | 2.365 ± 0.067 | 3.356 ± 0.094 | 0/3 |
| atan wide | 4,096 | 2.357 ± 0.124 | **2.337** ± 0.113 | 3.049 ± 0.198 | 4.822 ± 0.454 | 3/3 |
| atan2 wide | 1 | 4.623 ± 0.138 | **4.600** ± 0.084 | 5.468 ± 0.097 | 6.612 ± 0.345 | 3/3 |
| atan2 wide | 32 | 3.783 ± 0.048 | **4.072** ± 0.146 | 4.549 ± 0.070 | 5.853 ± 0.212 | 3/3 |
| atan2 wide | 4,096 | 9.219 ± 0.560 | **8.684** ± 0.601 | 14.867 ± 0.714 | 21.597 ± 1.265 | 3/3 |
| atan2 shallow | 1 | 4.116 ± 0.078 | 4.414 ± 0.192 | 4.400 ± 0.139 | 5.407 ± 0.222 | 2/3 |
| atan2 shallow | 32 | 3.520 ± 0.053 | 3.632 ± 0.120 | 3.577 ± 0.115 | 4.961 ± 0.153 | 0/3 |
| atan2 shallow | 4,096 | 3.590 ± 0.121 | **3.606** ± 0.164 | 5.333 ± 0.437 | 8.177 ± 0.658 | 3/3 |
| atan2 scales | 1 | 1.281 ± 0.058 | **1.182** ± 0.039 | 3.165 ± 0.163 | 3.104 ± 0.128 | 3/3 |
| atan2 scales | 32 | 1.896 ± 0.095 | **1.812** ± 0.046 | 4.124 ± 0.180 | 4.275 ± 0.117 | 3/3 |
| atan2 scales | 4,096 | 2.941 ± 0.180 | **2.865** ± 0.201 | 8.339 ± 0.630 | 13.538 ± 0.658 | 3/3 |

| Native | Count | Before | Integra | Bevy std (glibc) | Runs led |
|---|---:|---:|---:|---:|---:|
| acos wide | 1 / 32 / 4,096 | 1.661 / 1.746 / 1.677 | **1.694 / 1.672 / 1.643** | 3.489 / 3.153 / 3.242 | 9/9 |
| asin wide | 1 / 32 / 4,096 | 1.669 / 1.524 / 1.508 | **1.620 / 1.526 / 1.626** | 3.429 / 3.234 / 3.187 | 9/9 |
| atan wide | 1 / 32 / 4,096 | 2.638 / 1.854 / 1.825 | **2.721 / 1.859 / 1.786** | 3.555 / 3.240 / 3.290 | 9/9 |
| atan2 wide | 1 | 3.951 ± 0.122 | **3.559** ± 0.134 | 5.965 ± 0.218 | 3/3 |
| atan2 wide | 32 | 3.331 ± 0.063 | **2.574** ± 0.084 | 4.736 ± 0.146 | 3/3 |
| atan2 wide | 4,096 | 6.942 ± 0.552 | **2.588** ± 0.093 | 4.705 ± 0.109 | 3/3 |
| atan2 shallow | 1 | 3.489 ± 0.072 | **3.145** ± 0.071 | 5.737 ± 0.081 | 3/3 |
| atan2 shallow | 32 | 3.105 ± 0.081 | **2.566** ± 0.081 | 4.819 ± 0.135 | 3/3 |
| atan2 shallow | 4,096 | 3.008 ± 0.082 | **2.601** ± 0.088 | 4.936 ± 0.145 | 3/3 |
| atan2 scales | 1 | 0.939 ± 0.031 | **2.398** ± 0.071 | 3.816 ± 0.163 | 3/3 |
| atan2 scales | 32 | 1.291 ± 0.033 | **2.559** ± 0.069 | 2.970 ± 0.123 | 3/3 |
| atan2 scales | 4,096 | 2.436 ± 0.236 | **2.584** ± 0.088 | 3.694 ± 0.141 | 3/3 |

i9-11900H: load 1.75 when it started (falling from 13.5 over the previous quarter hour), cores 2
and 3, 95 s.

| WebAssembly | Count | Before | Integra | Rust libm | V8 `Math` | Runs led |
|---|---:|---:|---:|---:|---:|---:|
| acos wide | 1 | 5.427 ± 0.419 | **4.577** ± 0.209 | 6.422 ± 0.268 | 7.855 ± 0.332 | 3/3 |
| acos wide | 32 | 3.704 ± 0.159 | 3.973 ± 0.118 | 3.476 ± 0.183 | 6.810 ± 0.280 | 0/3 |
| acos wide | 4,096 | 3.666 ± 0.199 | 4.059 ± 0.212 | 3.522 ± 0.158 | 7.885 ± 0.406 | 0/3 |
| asin wide | 1 | 5.033 ± 0.260 | **4.322** ± 0.180 | 5.450 ± 0.293 | 7.308 ± 0.363 | 3/3 |
| asin wide | 32 | 3.506 ± 0.097 | 3.503 ± 0.115 | 3.229 ± 0.096 | 6.713 ± 0.299 | 0/3 |
| asin wide | 4,096 | 3.522 ± 0.156 | 3.915 ± 0.222 | 3.290 ± 0.253 | 8.710 ± 0.549 | 0/3 |
| atan wide | 1 / 32 / 4,096 | 7.717 / 3.890 / 3.910 | **7.249 / 4.300 / 3.642** | 7.772 / 5.377 / 5.473 | 8.434 / 7.819 / 8.243 | 9/9 |
| atan2, nine rows | | | | | | 27/27 |

| Native | Count | Before | Integra | Bevy std (glibc) | Runs led |
|---|---:|---:|---:|---:|---:|
| acos, asin, atan wide | 1 / 32 / 4,096 | 3.304 / 2.756 / 2.421; 3.198 / 2.536 / 2.248; 4.415 / 2.962 / 2.912 | **3.236 / 2.489 / 2.321; 3.014 / 2.321 / 2.271; 4.619 / 3.104 / 2.801** | 6.898 / 5.934 / 6.191; 6.854 / 5.673 / 6.054; 7.506 / 6.165 / 6.131 | 27/27 |
| atan2 wide | 1 / 32 / 4,096 | 7.396 / 5.944 / 9.789 | **6.178 / 3.895 / 3.694** | 12.974 / 10.027 / 10.126 | 9/9 |
| atan2 shallow | 1 / 32 / 4,096 | 6.273 / 5.392 / 5.183 | **5.374 / 3.842 / 3.835** | 12.095 / 9.902 / 10.221 | 9/9 |
| atan2 scales | 1 / 32 / 4,096 | 2.019 / 2.425 / 2.753 | **4.128 / 3.892 / 3.817** | 7.371 / 5.857 / 6.521 | 9/9 |

Native `atan2` now leads glibc on all nine rows of both machines (wide/4,096 2.59 against 4.71 on
the 275HX, 3.69 against 10.13 on the 11900H), at the cost of production's axis-exit speed on
`scales` lone calls and batches of 32 (0.94 → 2.40 and 1.29 → 2.56 ns on the 275HX; still 1.2–1.6×
ahead of glibc). WebAssembly `atan2`, unchanged, leads 27/27 on the 11900H; on the 275HX shallow/1
and /32 sit inside the MADs of libm (4.414 ± 0.192 against 4.400 ± 0.139, 3.632 ± 0.120 against
3.577 ± 0.115; before this pass's build, 4.116 and 3.520 in the same rounds) while running 101
instructions an element against libm's 125.

In WebAssembly the row form makes the lone calls 14–25% faster than before on both machines and
1.3–1.5× ahead of libm, and narrows the 275HX batch rows (`acos` wide/32 from 24% behind libm to
5%). Batches of 32 and 4,096 of `asin` and `acos` still trail libm by 3–5% on the 275HX and by
8–19% on the 11900H, where the vector form trailed by 4–9% in the same rounds; `atan` trails on
the 275HX at 1 and 32 by 2–4%. These rows are libm's cheaper contract: its binary32 rationals are
up to 0.92 ulp off and differ from Bevy's native results; brought to integra's contract, libm's own
shape is the row form above, and the decomposition puts the remaining batch gap on the correction
that contract needs.

### Verification

`deterministic_transcendentals --verify-exhaustive` on the final native build (8 threads, 2 min 42 s):
`atan`, `asin` and `acos` return the frozen kernel's bits on every binary32 input (233,932, 197,870
and 54,813 results off the rounded oracle, worst 0.5077, 0.5069 and 0.5068 ulp), and `atan2` on
2^32 random pairs (0 changes, 326,776 off the rounded value, as in the 8-thread count above). The
new kernel test `row_forms_match_on_every_input` (ignored by default; 5.4 s on 16 threads with
`--include-ignored`) checks the WebAssembly row forms of `asin` and `acos` against the branch forms
on every binary32 input: 0 differences. Native and WASM agree on the verification corpus with the
unchanged checksum `6ac81891b087d8d5`. `cargo test -p integra-kernel --lib math::elementary`
passes. No result bit changes, so no game digest can move.
