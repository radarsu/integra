# Vector math

Write-up of the vector kit: `V3::normalize`, `length` and `cross`, `vec::perpendicular`,
`vec::face_normal`, `octahedral` / `from_octahedral` and `welded_vertex_normals`.

## Vector normalization, length and cross product (brick-28r4, 2026-11-19)

The shared native normalizer checks the squared length with one unsigned comparison. `0x2b8cbcce`
is the first f32 square whose rounded square root exceeds `1e-6`. The upper endpoint is
the bit pattern of positive infinity, so even an overflowed square or a NaN takes the
original fallback. A valid direction still uses the same square root, reciprocal and
component products. WASM keeps the rounded-length test. The squared-length guard took
2.094 ± 0.049 ns on the single cutoff input in the initial WASM run, versus 1.928 ± 0.051 ns
for the frozen WASM kernel. The `V3` constructor, conversions and vector methods can now inline
across crates, removing calls inside dev-profile loops. Length and cross keep their arithmetic.

DirectXMath and Jolt use a squared-length check and SIMD selection for their own fallback
contracts. The arena trials use Integra's cutoff and preserve the reciprocal-then-scale
order. An approximate reciprocal square root would change the shared simulation results.
[DirectXMath vector normalization](https://github.com/microsoft/DirectXMath/blob/main/Inc/DirectXMathVector.inl),
[Jolt vector normalization](https://github.com/jrouwe/JoltPhysics/blob/master/Jolt/Math/Vec3.inl).

The frozen implementation and production match on 1,049,667 inputs per target, including
adjacent cutoff values, arbitrary binary32 components, signed zeros, subnormal components,
overflow and NaNs. Native and WASM direction checksums both read `86208103ec92118b`.
The timing fixtures also check against f64 length, direction and cross product oracles.
The arena uses Bevy 0.20.1's `Vec3`, three.js `b529cbbda2` and PlayCanvas `9b2191916`.
Raw competitors skip rows where they return a direction for a vector below Integra's
cutoff. The checked adapters honor the cutoff and are timed on those rows as well.

The arenas used Rust 1.100.0 at dev opt-level 3 and Node 24.22.1 on a Core Ultra 9 275HX.
Each row has 15 interleaved samples calibrated to at least 20 ms. Native uses thread CPU
time and V8 uses monotonic wall time. Selected native medians ± MAD are in ns per vector.

| Workload (4,096 vectors) | Previous | Production | Fastest Bevy variant |
|---|---:|---:|---:|
| Normalize, wide | 0.891 ± 0.057 | 0.845 ± 0.088 | 1.065 ± 0.061 |
| Normalize, zero | 0.954 ± 0.117 | 0.928 ± 0.090 | 0.616 ± 0.024 |
| Normalize, mixed | 1.046 ± 0.175 | 0.887 ± 0.128 | 0.992 ± 0.071 |
| Length, wide | 9.185 ± 0.103 | 0.400 ± 0.016 | 0.392 ± 0.019 |
| Cross, wide | 10.090 ± 0.165 | 0.814 ± 0.014 | 0.842 ± 0.019 |

For normalization, the previous column uses the frozen, inlined reference, isolating the
guard change. Length and cross use the original cross-crate `V3` calls from a separate
dev build of the methods at `9609aefce`. The floating-point squared-length test is faster on
native zero/4,096 at 0.627 ± 0.023 ns and slower on wide/4,096 at 1.416 ± 0.063 ns. Masking
the unconditional normalization result raises the mixed single-vector median from 1.298 to
1.981 ns.

SIMD128 WASM led the qualified JavaScript references on all 24 rows. Selected medians ± MAD
are in ns per vector.

| Workload | Previous WASM | Production WASM | Fastest JavaScript reference |
|---|---:|---:|---:|
| Normalize, wide / 4,096 | 1.955 ± 0.052 | 1.966 ± 0.034 | 8.825 ± 0.394 (three.js) |
| Normalize, cutoff / 1 | 1.942 ± 0.120 | 1.825 ± 0.124 | 11.451 ± 0.307 (PlayCanvas, checked) |
| Length, wide / 4,096 | — | 0.608 ± 0.010 | 5.793 ± 0.137 (three.js) |
| Cross, wide / 4,096 | — | 1.542 ± 0.070 | 10.301 ± 0.295 (PlayCanvas) |

The paired arenas can be reproduced from `integra/` with a small Cargo project containing
only their direct dependencies. Set `VECTOR_RESEARCH=1` for the alternative guards.

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "vector-math-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/vector_math/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "vector_math"
path = "$PWD/bench/src/bin/vector_math.rs"
[dependencies]
integra-math = { path = "$PWD/crates/math" }
integra-model = { path = "$PWD/crates/model" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
EOF
cargo build --manifest-path "$arena/Cargo.toml" --bin vector_math
checksum=$("$arena/target/debug/vector_math" --verify)
"$arena/target/debug/vector_math"
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --manifest-path "$arena/Cargo.toml" --lib --target wasm32-unknown-unknown
node bench/js/vector_math.mjs "$arena/target/wasm32-unknown-unknown/debug/vector_math_arena.wasm" "$checksum"
```

## Normalization's all-zero trade-off, perpendiculars and triangle normals (sub-petal-mfsr, 2026-11-24)

This session re-audited the section above, settled the all-zero normalization row it left
below the bar, made `vec::perpendicular` strictly faster than Bevy near the poles, and gave
`vec::face_normal` its first arena.

### Method

All tables come from the arenas in `bench/src/bin/{vector_math,perpendicular,face_normal}.rs`
and their `bench/js/*.mjs` runners, each verdict taken under `quiet --pin 2` on the Core Ultra 9
275HX with Rust 1.100.0 and Node 24.22.1, against Bevy 0.20.1 (glam 0.33.12), three.js
`b529cbbda2` and PlayCanvas `9b2191916`. `vector_math` and `face_normal` build at dev
opt-level 3, `perpendicular` in release (its arena's method since zebra-yncd). Medians ± MAD of
interleaved samples in ns per item: 15 samples of about 20 ms for `vector_math` and
`face_normal`, 21 of about 5 ms for `perpendicular`. Native uses thread CPU time
(`perpendicular` wall time), V8 monotonic wall time. Conditions: native `vector_math` started
with 1.5 of 16 cores busy (load 2.5) on cores 14 and 15, everything else keeping 1.3 cores busy;
native `perpendicular`, `grid_normals` and `face_normal` with 0.9 cores busy (load 0.2) on cores
7 and 10, everything else 0.7; the WASM runs with 0.4 cores busy (load 0.2) on cores 13 and 14,
everything else 0.9.

The re-audit found the `vector_math` single-vector rows uneven: a one-item batch ran through
the vectorized loop, which checks its trip count before falling to scalar code, a cost a lone
call never pays and only the vectorizing engines paid. `map` now calls the kernel directly for
one item, for every engine. The Bevy rows use `Vec3::normalize_or_zero`, `length` and `cross`
(Bevy's own API) and a checked adapter of the same vector operations at integra's cutoff; the
JavaScript rows use the engines' `Vector3`/`Vec3` methods, raw and checked (the checked square
rounded to f32 with `Math.fround`, so the cutoff matches). The frozen previous kernel and
production still match bit for bit on 1,049,667 inputs per target (checksum
`86208103ec92118b` native and WASM).

### Normalization: all-zero input is a fundamental trade-off

| Workload (vectors) | Previous | Integra | Bevy | Bevy, checked | Float guard | Square-root-in-branch guard | Floor: copy | Floor: one division |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| wide / 1 | 1.352 ± 0.008 | **1.153** ± 0.016 | 1.566 ± 0.034 | 1.185 ± 0.023 | 1.197 ± 0.009 | 1.147 ± 0.022 | 0.409 ± 0.008 | 0.894 ± 0.019 |
| wide / 32 | 0.742 ± 0.010 | **0.644** ± 0.014 | 0.847 ± 0.014 | 1.187 ± 0.016 | 1.189 ± 0.038 | 0.647 ± 0.011 | 0.493 ± 0.010 | 0.543 ± 0.005 |
| wide / 4,096 | 0.691 ± 0.012 | **0.617** ± 0.015 | 0.808 ± 0.023 | 1.181 ± 0.010 | 1.209 ± 0.017 | 0.608 ± 0.016 | 0.538 ± 0.005 | 0.559 ± 0.008 |
| zero / 1 | 0.855 ± 0.011 | **0.576** ± 0.013 | 1.432 ± 0.018 | 0.578 ± 0.014 | 0.562 ± 0.011 | 0.593 ± 0.014 | 0.408 ± 0.006 | 0.902 ± 0.032 |
| zero / 32 | 0.687 ± 0.016 | 0.585 ± 0.007 | 0.807 ± 0.018 | **0.428** ± 0.011 | 0.421 ± 0.009 | 0.596 ± 0.008 | 0.495 ± 0.011 | 0.546 ± 0.003 |
| zero / 4,096 | 0.702 ± 0.017 | **0.615** ± 0.012 | 0.811 ± 0.016 | 0.644 ± 0.015 | 0.628 ± 0.019 | 0.611 ± 0.011 | 0.534 ± 0.007 | 0.568 ± 0.006 |
| cutoff / 1 | 0.840 ± 0.015 | 0.586 ± 0.010 | invalid | **0.576** ± 0.009 | 0.574 ± 0.018 | 0.575 ± 0.008 | 0.412 ± 0.010 | 0.908 ± 0.024 |
| cutoff / 32 | 0.712 ± 0.027 | **0.619** ± 0.020 | invalid | 0.639 ± 0.006 | 0.636 ± 0.013 | 0.614 ± 0.021 | 0.493 ± 0.006 | 0.551 ± 0.006 |
| cutoff / 4,096 | 0.687 ± 0.010 | **0.609** ± 0.012 | invalid | 0.755 ± 0.010 | 0.755 ± 0.026 | 0.608 ± 0.008 | 0.543 ± 0.008 | 0.570 ± 0.013 |
| mixed / 1 | 0.845 ± 0.014 | 0.588 ± 0.005 | invalid | **0.576** ± 0.012 | 0.581 ± 0.014 | 0.587 ± 0.012 | 0.413 ± 0.010 | 0.898 ± 0.016 |
| mixed / 32 | 0.689 ± 0.014 | **0.587** ± 0.012 | invalid | 0.883 ± 0.012 | 0.864 ± 0.010 | 0.608 ± 0.011 | 0.497 ± 0.007 | 0.533 ± 0.011 |
| mixed / 4,096 | 0.693 ± 0.010 | **0.619** ± 0.013 | invalid | 0.753 ± 0.028 | 0.750 ± 0.019 | 0.612 ± 0.020 | 0.537 ± 0.009 | 0.564 ± 0.010 |

The row the ledger kept below the bar, zero/4,096, now leads (0.615 against 0.644 for checked
Bevy; the earlier 0.928 ± 0.090 was a noisier run). The single-vector rows are ties within
about one MAD (integra 0.010–0.012 ns behind checked Bevy on cutoff/1 and mixed/1, ahead on
wide/1 and zero/1). One row still trails: zero/32, 0.585 against checked Bevy's 0.428.

That loss cannot be closed by a per-vector normalizer, and the instructions show why. The
compiler chooses between two loop shapes, and the guard's form decides which it gets: every
integer-compare guard vectorizes at width 4, every float-compare guard stays scalar
(`-pass-remarks-analysis=loop-vectorize`: "the cost-model indicates that vectorization is not
beneficial"):

- **Vectorized** (production, the square-root-in-branch guard, the signed guard): 61
  instructions per four vectors, of which 18 are shuffles that transpose the 12-byte records to
  lanes and back, 15 memory operations, one `sqrtps` and one `divps`. Every lane computes the
  root and the reciprocal, so all-zero input costs what valid input costs.
- **Scalar** (checked Bevy, the float guards): 19 instructions per vector when the guard
  rejects (two `ucomiss` and their branches, no root, no division), 31 with `sqrtss` and
  `divss` when it accepts.

The floors put numbers on both shapes. The copy floor keeps the vectorized loop's loads,
transposes and stores and drops the arithmetic: 42 instructions per four vectors, 0.495 ns per
vector on zero/32, already above checked Bevy's 0.428 there. No vectorized normalizer can beat
the scalar early exit on an all-zero batch that fits L1. The scalar shape, in turn, pays the
scalar divider on every valid vector: 1.187 ns on wide/32, behind raw Bevy's 0.847 (which
vectorizes) and production's 0.644. A form that branches in a lone call and vectorizes in a
loop exists (the square-root-in-branch guard) and does not help: it is the vectorized shape
inside loops. Production keeps the vectorized guard; zero/32 stays recorded as a loss to the
cheaper all-zero case.

Other candidates measured above: a branchless AND mask (`branchless`, 0.677–1.565), the guard
with its fallback in a cold out-of-line function (`int_branch`, 1.028–4.422: the call
blocks vectorization and the inlined body), and the float guard with the root hoisted
(`float_hoisted`, scalar like the float guard).

### Length and cross product

| Workload (vectors) | Integra | Bevy |
|---|---:|---:|
| length, wide / 1 | 0.718 ± 0.005 | 0.729 ± 0.023 |
| length, wide / 32 | 0.307 ± 0.005 | 0.314 ± 0.006 |
| length, wide / 4,096 | 0.292 ± 0.004 | 0.301 ± 0.005 |
| length, scales / 1 | 0.721 ± 0.023 | 0.720 ± 0.005 |
| length, scales / 32 | 0.309 ± 0.004 | 0.314 ± 0.008 |
| length, scales / 4,096 | 0.294 ± 0.008 | 0.300 ± 0.005 |
| cross, wide / 1 | 0.638 ± 0.020 | 0.641 ± 0.008 |
| cross, wide / 32 | 0.761 ± 0.011 | 0.756 ± 0.006 |
| cross, wide / 4,096 | 0.760 ± 0.019 | 0.760 ± 0.011 |
| cross, parallel / 1 | 0.636 ± 0.009 | 0.637 ± 0.019 |
| cross, parallel / 32 | 0.755 ± 0.017 | 0.756 ± 0.017 |
| cross, parallel / 4,096 | 0.767 ± 0.019 | 0.774 ± 0.012 |

Length and cross are the same arithmetic as glam's (three products and two sums with a root;
six products and three differences), compiled to the same loops; the rows are ties, length
slightly ahead. Nothing cheaper keeps the bits: a fused multiply-add changes them and is not
in the x86-64 baseline.

### WASM

| Workload (vectors) | Previous WASM | Integra WASM | three.js | three.js, checked | PlayCanvas | PlayCanvas, checked |
|---|---:|---:|---:|---:|---:|---:|
| normalize, wide / 1 | 1.656 ± 0.028 | 1.687 ± 0.025 | 7.712 ± 0.060 | 8.974 ± 0.156 | 13.186 ± 0.392 | 13.937 ± 0.385 |
| normalize, wide / 4,096 | 1.683 ± 0.046 | 1.696 ± 0.025 | 6.878 ± 0.148 | 8.137 ± 0.085 | 12.529 ± 0.201 | 13.514 ± 0.252 |
| normalize, zero / 32 | 1.493 ± 0.037 | 1.529 ± 0.038 | 5.885 ± 0.150 | 10.281 ± 0.266 | 4.967 ± 0.114 | 9.691 ± 0.101 |
| normalize, zero / 4,096 | 1.656 ± 0.035 | 1.703 ± 0.014 | 5.661 ± 0.075 | 9.834 ± 0.101 | 4.818 ± 0.070 | 9.408 ± 0.108 |
| normalize, cutoff / 4,096 | 1.647 ± 0.034 | 1.659 ± 0.026 | invalid | 15.325 ± 0.176 | invalid | 13.010 ± 0.601 |
| normalize, mixed / 4,096 | 1.696 ± 0.024 | 1.676 ± 0.056 | invalid | 15.429 ± 0.346 | invalid | 13.763 ± 0.396 |
| length, wide / 4,096 | — | 0.581 ± 0.016 | 5.335 ± 0.067 | — | 6.464 ± 0.114 | — |
| cross, wide / 4,096 | — | 1.534 ± 0.030 | 8.597 ± 0.132 | — | 8.595 ± 0.118 | — |

SIMD128 leads every engine on all 24 rows, by 2.8× or more (the narrowest is all-zero
normalization against PlayCanvas's raw `normalize`, which skips the division for a zero length).

### `vec::perpendicular`: the sign-bit denominator (native)

The re-audit added what the arena lacked: a bit-for-bit check of production against the
frozen previous kernel (the timing fixtures, every combination of eleven edge values including
signed zeros, infinities and NaN, a million random unit vectors and a million arbitrary
binary32 triples; checksum `20f0890f31a3b65a` native and WASM), a WASM side
(`perpendicular/wasm.rs`, `js/perpendicular.mjs`), and shared fixtures (`perpendicular/common.rs`).
Bevy's side is `Vec3::any_orthonormal_vector`, glam's Duff et al. form. three.js and PlayCanvas
have no perpendicular of their own; the arena ports the arbitrary axis each builds for a
half-turn (`Quaternion.setFromUnitVectors`: (−y, x, 0) or (0, −z, y), then `normalize`;
`Quat.setFromDirections`: (−z, 0, x) or (0, −z, y), then `normalize`) through their own vector
classes.

Production computes `a = y / (1 + |z|)` and returns `[-x*a, 1 - y*a, -sign(z)*y]` (22
instructions per vector natively, scalar). Dividing by `-(1 + |z|)` instead, built by setting
z's sign bit and subtracting 1 (both exact), yields the same three values bit for bit with no
negation left, and the compiler packs `x*a` and `1 + y*a` into one product and one sum: 18
instructions per vector, Bevy's form 26. That is production natively. Under V8 the integer
sign-bit form ran slower than the float `abs` and negations (1.774–1.785 against 1.569–1.595
ns on one vector, 0.662–0.702 against 0.622–0.632 on 4,096), so WASM keeps the previous form;
the two are the same bits, so native and WASM outputs still match.

| Workload (unit vectors) | Previous | Integra | Bevy | Duff | Frisvad | Cross with an axis | −1 − \|z\| |
|---|---:|---:|---:|---:|---:|---:|---:|
| sphere / 1 | 1.146 ± 0.034 | **1.120** ± 0.030 | 1.215 ± 0.030 | 1.175 ± 0.026 | 1.174 ± 0.039 | 2.087 ± 0.029 | 1.110 ± 0.023 |
| sphere / 32 | 0.506 ± 0.003 | **0.491** ± 0.006 | 0.533 ± 0.007 | 0.527 ± 0.005 | 0.705 ± 0.007 | 0.934 ± 0.015 | 0.490 ± 0.002 |
| sphere / 4,096 | 0.514 ± 0.005 | 0.543 ± 0.021 | 0.532 ± 0.003 | 0.541 ± 0.015 | 0.707 ± 0.007 | 0.951 ± 0.026 | 0.522 ± 0.009 |
| upright / 1 | 1.124 ± 0.015 | **1.113** ± 0.025 | 1.240 ± 0.047 | 1.181 ± 0.018 | 1.188 ± 0.055 | 2.098 ± 0.017 | 1.112 ± 0.025 |
| upright / 32 | 0.505 ± 0.002 | **0.489** ± 0.002 | 0.542 ± 0.015 | 0.524 ± 0.002 | 0.706 ± 0.010 | 0.926 ± 0.008 | 0.489 ± 0.002 |
| upright / 4,096 | 0.511 ± 0.002 | **0.525** ± 0.015 | 0.535 ± 0.006 | 0.527 ± 0.004 | 0.700 ± 0.004 | 0.932 ± 0.009 | 0.532 ± 0.014 |
| poles / 1 | 1.137 ± 0.020 | **1.120** ± 0.019 | 1.248 ± 0.036 | 1.173 ± 0.024 | 1.152 ± 0.055 | 2.092 ± 0.026 | 1.144 ± 0.037 |
| poles / 32 | 0.509 ± 0.004 | **0.496** ± 0.010 | 0.534 ± 0.006 | 0.529 ± 0.007 | 0.580 ± 0.006 | 0.926 ± 0.007 | 0.501 ± 0.015 |
| poles / 4,096 | 0.515 ± 0.006 | **0.525** ± 0.008 | 0.538 ± 0.014 | 0.525 ± 0.004 | 0.690 ± 0.011 | 0.929 ± 0.006 | 0.551 ± 0.025 |

Near the poles, the row the ledger had within noise of Bevy, the new form led in every quiet
run this session took (three for 32 and 4,096 vectors, two for one): 1.117–1.120 against
1.230–1.248 on one vector, 0.491–0.496 against 0.533–0.534 on 32, 0.523–0.525 against
0.538–0.541 on 4,096. The previous form's poles/32 swung between 0.509 and 0.536 across those
runs (once level with Bevy's 0.533).

On 4,096 vectors, a streaming row bound by L2 traffic, the table's sphere row has the new form
level with Bevy (0.543 ± 0.021 against 0.532 ± 0.003; 0.546 ± 0.027 against 0.540 ± 0.011 in
an 81-sample rerun, 0.526 ± 0.006 against 0.533 ± 0.004 in a third run), and behind the
previous form. That row depends on where the arena's output buffer happens to sit relative to
its input. A placement probe (one allocation, the output started 0–341 records past the input,
61 interleaved samples of 2,000 passes per placement, under `quiet --pin 2`) moved every form by
up to 8% with placement alone. Over 16 placements the new form led Bevy at 15 and tied at one
(0.546 against 0.545); its median across placements was 0.520 ns, the previous form's 0.530 and
Bevy's 0.549. The new form was faster than the previous one at 11 of the 16. The arena's
separate allocations land on one of the placements bad for the new form. No caller streams
records through `perpendicular` alone: the VFX emitters and simulation, guides, debris,
settlement meshes and plants call it once per particle, segment or frame, so the single-call
and 32-vector rows are the representative ones. The tangent's orientation and bits are
unchanged, so no regenerated mesh moves.

Losing candidates, with the table's numbers: Duff et al.'s two-product form (Bevy's own
arithmetic without glam's `copysign`), Frisvad's single-pole form (also inexact near −z: 2.4e-4
orthogonality error), the cross product with whichever of `UP` and `X` is less aligned (the
form before zebra-yncd) and a hand-specialized version of it, and the negated denominator as
`-1 - |z|` (same bits; ties the sign-bit form on 1 and 32 vectors, behind on poles/4,096).
LLVM vectorizes none of these loops (AoS records with one division each; its cost model keeps
them scalar), so the instruction count per vector decides.

| Workload | Previous WASM (production) | three.js | PlayCanvas |
|---|---:|---:|---:|
| sphere / 1 | 1.569 ± 0.008 | 4.181 ± 0.039 | 4.354 ± 0.037 |
| sphere / 32 | 0.649 ± 0.022 | 3.622 ± 0.049 | 3.741 ± 0.059 |
| sphere / 4,096 | 0.622 ± 0.003 | 6.780 ± 0.364 | 4.792 ± 0.550 |
| upright / 1 | 1.583 ± 0.022 | 5.933 ± 0.078 | 6.322 ± 0.108 |
| upright / 32 | 0.654 ± 0.024 | 3.655 ± 0.080 | 3.778 ± 0.062 |
| upright / 4,096 | 0.632 ± 0.013 | 6.637 ± 0.230 | 3.630 ± 0.038 |
| poles / 1 | 1.595 ± 0.026 | 6.189 ± 0.160 | 6.296 ± 0.071 |
| poles / 32 | 0.628 ± 0.004 | 3.611 ± 0.037 | 3.695 ± 0.025 |
| poles / 4,096 | 0.623 ± 0.004 | 3.504 ± 0.038 | 4.764 ± 0.518 |

### `vec::face_normal`

`face_normal` (once per asset) is `normalize_or(cross(b - a, c - a), UP)`. Its arena
(`face_normal.rs`, `face_normal/common.rs`, `face_normal/wasm.rs`, `js/face_normal.mjs`)
times production against a frozen copy of that kernel, Bevy's `bevy_mesh::triangle_normal`
(the same cross, then `normalize_or_zero`), Bevy's `Vec3` held to integra's contract (the
cutoff and the `UP` fallback), three.js `Triangle.getNormal` and PlayCanvas's face normal from
`calculateNormals` (`sub2`, `cross`, `normalize`), each also held to integra's contract. Four
fixtures: `mixed` (ordinary triangles in a ±8 box), `degenerate` (coincident corners),
`tiny` (millimetre triangles whose doubled area straddles the cutoff) and `scales`
(coordinates from 2⁻⁴⁰ to 2⁴⁰, squares underflowing and overflowing). Every side is checked
against an f64 oracle of the rounded edges' cross before timing (a raw engine that returns a
direction where integra's contract says `UP` is marked invalid on that row); production and the
frozen kernel match bit for bit on two million random triangles and every edge combination
(checksum `50c3043ab2b616ff` native and WASM).

| Workload (triangles) | Previous | Integra | Bevy | Bevy, checked |
|---|---:|---:|---:|---:|
| mixed / 1 | 1.665 ± 0.033 | **1.672** ± 0.021 | 1.963 ± 0.058 | 1.785 ± 0.007 |
| mixed / 32 | 1.349 ± 0.032 | **1.346** ± 0.013 | 1.500 ± 0.025 | 1.409 ± 0.009 |
| mixed / 4,096 | 1.349 ± 0.028 | 1.377 ± 0.025 | 1.500 ± 0.026 | 1.379 ± 0.016 |
| degenerate / 1 | 1.188 ± 0.008 | 1.193 ± 0.022 | invalid | 1.182 ± 0.011 |
| degenerate / 32 | 1.351 ± 0.008 | **1.343** ± 0.030 | invalid | 1.429 ± 0.017 |
| degenerate / 4,096 | 1.367 ± 0.028 | **1.348** ± 0.020 | invalid | 1.384 ± 0.011 |
| tiny / 1 | 1.187 ± 0.028 | 1.192 ± 0.017 | invalid | 1.179 ± 0.018 |
| tiny / 32 | 1.354 ± 0.038 | **1.339** ± 0.012 | invalid | 1.439 ± 0.016 |
| tiny / 4,096 | 1.372 ± 0.024 | 1.361 ± 0.036 | invalid | 1.373 ± 0.029 |
| scales / 1 | 1.199 ± 0.021 | 1.176 ± 0.025 | invalid | 1.182 ± 0.014 |
| scales / 32 | 5.730 ± 0.108 | 5.730 ± 0.124 | invalid | 5.666 ± 0.090 |
| scales / 4,096 | 10.928 ± 0.156 | 10.803 ± 0.205 | invalid | 10.715 ± 0.168 |

| Workload (triangles) | Previous WASM | Integra WASM | three.js | three.js, checked | PlayCanvas | PlayCanvas, checked |
|---|---:|---:|---:|---:|---:|---:|
| mixed / 1 | 2.142 ± 0.043 | 2.173 ± 0.019 | 10.858 ± 0.153 | 11.213 ± 0.281 | 10.728 ± 0.273 | 11.160 ± 0.146 |
| mixed / 4,096 | 1.786 ± 0.040 | 1.821 ± 0.035 | 10.785 ± 0.140 | 11.157 ± 0.249 | 10.425 ± 0.156 | 10.916 ± 0.293 |
| degenerate / 32 | 1.793 ± 0.023 | 1.789 ± 0.024 | invalid | 9.442 ± 0.174 | invalid | 7.012 ± 0.032 |
| tiny / 4,096 | 1.816 ± 0.041 | 1.787 ± 0.036 | invalid | 11.944 ± 0.438 | invalid | 11.275 ± 0.109 |
| scales / 32 | 5.591 ± 0.127 | 5.453 ± 0.102 | invalid | 10.856 ± 0.092 | invalid | 8.249 ± 0.159 |
| scales / 4,096 | 9.741 ± 0.157 | 9.711 ± 0.153 | invalid | 12.836 ± 0.334 | invalid | 11.010 ± 0.321 |

Production is unchanged: integra and Bevy's checked form are the same arithmetic in the same
vectorized loop (one `sqrtps` and one `divps` per four triangles on both sides), so the native
rows lead (mixed/1 and /32, degenerate/32 and /4,096, tiny/32, by 3–7%) or tie within their
MADs; none trails beyond noise. The `scales` rows cost 5–11 ns on every side, natively and in
V8, because squares of cross components near 2⁻⁸⁰ underflow and each subnormal result takes a
microcode assist; avoiding it would mean rescaling before the square (a check and a select on
every triangle) or flush-to-zero, which changes results, for a fixture no asset produces. Raw
Bevy is invalid wherever the doubled area is below integra's cutoff (it returns a direction,
or zero for an exactly degenerate triangle). WASM leads every engine on all 12 rows: by 1.13×
and 1.5× on the subnormal-bound `scales`/4,096 and /32, by 3.9× or more elsewhere.

Sources: Duff et al., "Building an Orthonormal Basis, Revisited", JCGT 6(1), 2017,
<https://jcgt.org/published/0006/01/01/>; Frisvad, "Building an Orthonormal Basis from a 3D
Unit Vector Without Normalization", JGT 16(3), 2012; Reynolds, "Orthonormal basis from a unit
vector", 2016, <https://marc-b-reynolds.github.io/quaternions/2016/07/06/Orthonormal.html>;
glam `Vec3::any_orthonormal_vector`; Bevy `bevy_mesh::triangle_normal`; three.js
`Triangle.getNormal`, `Quaternion.setFromUnitVectors`; PlayCanvas `calculateNormals`,
`Quat.setFromDirections`; DirectXMath `XMVector3Normalize`; Intel 64 and IA-32 Architectures
Optimization Reference Manual (floating-point assists on denormal results).

The arenas rebuild like the one above: `perpendicular`'s manifest names
`bench/src/bin/perpendicular/wasm.rs` as its `cdylib`, `bench/src/bin/perpendicular.rs` as its
binary and needs only `integra-math` and `bevy_math`, built `--release` (its
`[profile.release]` with `codegen-units = 1`, `lto = "thin"`); `face_normal`'s adds `bevy_mesh`
with `default-features = false` and builds at dev opt-level 3. Run
`node bench/js/perpendicular.mjs ARENA.wasm CHECKSUM` and `node bench/js/face_normal.mjs
ARENA.wasm CHECKSUM` with the checksum the native binary prints first.

## Octahedral encoding and welded vertex normals (sub-dawn-bbub, 2026-11-24)

The `proposed` octahedral encoder and decoder and the `narrow` welded pass below are production
in `vec.rs` now (applied from sub-dawn-bbub's diff by the slice owner, sub-petal-mfsr, with
`integra-math`'s, `integra-model`'s and `integra-render`'s packed-vertex tests passing and
wasm32 checked with and without simd128). The tables were taken before that: their
`production` column is the code this session found, `proposed` the code that landed. In the
arena now, `integra` runs the landed code and the research engine `previous` the code found
(`frozen_encode` / `frozen_decode`); `verify` holds production to `divided_encode`'s bits and to
the frozen decode, and the same-bits candidates to the frozen encode they keep.

### `octahedral` / `from_octahedral`: divided, two lanes; NaN first and the fold behind a branch (sub-dawn-bbub, 2026-11-24)

First bench for warm-fjord-frpr's row (*inlined, pre-scale fold, bit-level finite check*), which had
none. Bench: `bench/src/bin/octahedral.rs` (+ `octahedral/common.rs`, `octahedral/wasm.rs`) and
`bench/js/octahedral.mjs`, throwaway arena under `/tmp` (dev profile, opt-level 3; WASM `cdylib`
with simd128).

**Contract.** `octahedral(v)`: `v` (any length) projected onto `|x|+|y|+|z| = 1`, the lower half
folded over; a zero or non-finite L1 norm gives `+Z` (`[0, 0]`); a zero component folds as
positive. `from_octahedral(e)`: `e` clamped to the square, unfolded, normalized; NaN gives `+Z`.

**What the audit found in production.** warm-fjord-frpr replaced Cigolle's divide-then-fold with
the fold scaled by `1 / l1`. That reciprocal overflows for an L1 norm at or below 2⁻¹²⁸, so 25
of the 245 tiny-vector edge inputs (`[x, -y, z]` with subnormal parts) encode to ±∞ or NaN
instead of a direction, and it is subnormal for norms at or above 2¹²⁶, where every product takes
a microcode assist: `edges/4096` costs 14.4 ns natively (Bevy, checked, 8.1). The change also
made the encode slower than the code it replaced on the upper half (native `upper/1` 1.028 →
1.332) and batches lost to Bevy's own encode (native `sphere/4096` 1.379 vs 1.165).

**Engines.**
- `integra`: production as found. `original`: before warm-fjord-frpr (`cd8078da9`): Cigolle's
  form, divide by `l1`, then fold with a branch.
- `proposed`: the change below, measured as written (`proposed_encode` / `proposed_decode` in
  `octahedral/common.rs` are the `vec.rs` text verbatim). Encode: the fold first (`t = max(-z, 0)`
  added with the coordinate's sign), then **divided** by `l1` (correctly rounded; no reciprocal to
  overflow or go subnormal), both coordinates in two SSE2 lanes on x86-64 and scalar elsewhere
  (the same operations per coordinate: the same bits on every target). Decode: NaN refused first
  (then the normalization needs no guard: the clamped octahedron's length is at least 1/√3), the
  fold only where `z < 0` (elsewhere production adds a zero, which changes nothing), then
  `scale(n, 1 / length(n))`; the same bits as production.
- `bevy`: Bevy 0.20.1 `bevy_mesh::octahedral_encode_signed` / `octahedral_decode_signed` (its
  actual API: `n / l1`, Narkowicz's wrap; Stubbe's decode), its own contract (a zero vector gives
  NaN; no clamp). `bevy_checked`: integra's fallback test, then Bevy's encode; NaN → `+Z` and the
  clamp, then Bevy's decode.
- `three` / `playcanvas`: their only octahedral encodings are in shaders, so the JS sides are
  faithful ports: three.js `octEncode` / `octDecode` (`examples/jsm/tsl/display/DenoiseNode.js`:
  Cigolle's encode dividing by the L1 norm, Stubbe's decode) and PlayCanvas `octEncode` /
  `octDecode` (`src/scene/shader-lib/glsl/chunks/internal/frag/reproject.js`: Cigolle's, y as the
  folded axis, so the port swaps y and z). Each at its own contract and `_checked` with integra's
  fallback and clamp.

Every side is checked against an f64 oracle before timing (within 3·10⁻⁷ of the exact map; either
answer accepted where the L1 norm is within rounding of `f32::MAX`; `+Z` for no direction).
`common::verify` asserts, bit for bit, the frozen production against `vec.rs`, `proposed_encode`
against `divided_encode`, `proposed_decode` (and the other same-bits candidates) against
production, on every combination of 14 edge values (±0, ±1, ½, the smallest subnormal, 2⁻¹²⁸,
`MIN_POSITIVE`, 10⁻²⁰, 3·10³⁸, `MAX`, ±∞, NaN) for encode and 13 for decode, every 7th×131st
snorm16 pair, and 2 M random bit patterns plus 2 M random directions at lengths 2⁻¹⁰⁰..2¹⁰⁰ each
way. Native and WASM agree (checksum `5c5cfcdd074723cb` on both). A separate check linked the
patched `vec.rs` and found 0 mismatches against the measured code on 4 M encodes and 4 M decodes,
natively and in WASM.

**Accuracy** (200,000 random unit vectors; steps of `f32::EPSILON`):

| encoder | worst error | worst round trip (rad) | wrong tiny inputs |
|---|---|---|---|
| production | 1.44 | 5.11·10⁻⁷ | 25 |
| **proposed** (divided) | **1.36** | **4.23·10⁻⁷** | **0** |
| original (Cigolle, divide then fold) | 1.03 | 2.92·10⁻⁷ | 0 |
| Bevy | 1.03 | 2.92·10⁻⁷ | 0 |
| Cigolle with a reciprocal | 1.19 | 3.37·10⁻⁷ | 25 |

Decoders: 1.25 steps for every side. **Outputs change:** the proposed encode differs from
production in the low bits of 45.1% of unit-vector encodes (4 M sampled); after 16-bit
quantization, 0.074% of normals move one step (snorm16 as `render::packed`, unorm16 as
`model::asset`). The decode's bits do not change. No test pins these bytes (the render
regression tests compare pictures within tolerances); rebaked assets would differ in those
few normals.

**Workloads.** Encode: `sphere` (uniform unit vectors, half folded), `upper` (z ≥ 0 only),
`scaled` (lengths 2⁻⁶⁰..2⁶⁰), `edges` (combinations of the edge values above, every fourth a unit
vector). Decode: `square` (uniform over [−1, 1]²), `snorm16` (stored values `i/32767`), `edges`.
Counts 1, 32 and 4,096.

**Native** (ns per item, median ± MAD of 15 interleaved samples). Quiet lane: before 1.1 of 16
cores busy, load 8.2 7.2 10.9, pinned to cores 10,15; everything else kept 5.9 cores busy.
rustc 1.100.0, Bevy 0.20.1 / glam 0.33.12.

| workload | **proposed** | production | original | Bevy | Bevy checked |
|---|---|---|---|---|---|
| encode sphere/1 | **0.952** ± 0.016 | 1.407 ± 0.103 | 1.400 | 1.725 | 1.770 |
| encode sphere/32 | **1.031** ± 0.040 | 1.347 ± 0.028 | 1.268 | 1.171 | 1.832 |
| encode sphere/4096 | **0.959** ± 0.022 | 1.379 ± 0.055 | 1.414 | 1.165 | 2.829 |
| encode upper/1 | **0.944** ± 0.014 | 1.332 ± 0.018 | 1.028 | 1.557 | 1.602 |
| encode upper/32 | **1.065** ± 0.106 | 1.437 ± 0.136 | 1.239 | 1.289 | 2.112 |
| encode upper/4096 | **1.132** ± 0.138 | 1.598 ± 0.127 | 1.242 | 1.355 | 3.543 |
| encode scaled/1 | **1.029** ± 0.042 | 1.600 ± 0.143 | 1.480 | 1.864 | 1.862 |
| encode scaled/32 | **1.009** ± 0.045 | 1.509 ± 0.147 | 1.221 | 1.217 | 1.841 |
| encode scaled/4096 | **1.033** ± 0.068 | 1.462 ± 0.098 | 1.382 | 1.184 | 3.421 |
| encode edges/1 | 0.526 ± 0.018 | 0.568 ± 0.028 | 0.956 | 1.759 | **0.512** ± 0.018 |
| encode edges/32 | **1.729** ± 0.127 | 6.554 ± 0.165 | 2.800 | invalid | 3.504 |
| encode edges/4096 | **3.524** ± 0.072 | 14.418 ± 0.606 | 4.631 | invalid | 8.066 |
| decode square/1 | **1.872** ± 0.034 | 3.092 ± 0.186 | 1.909 | 5.212 | 5.384 |
| decode square/32 | **2.090** ± 0.054 | 2.243 ± 0.068 | 2.207 | 5.381 | 5.783 |
| decode square/4096 | **2.205** ± 0.158 | 2.311 ± 0.216 | 2.389 | 5.110 | 5.307 |
| decode snorm16/1 | 2.459 ± 0.103 | 2.751 ± 0.030 | **2.373** | 5.159 | 5.379 |
| decode snorm16/32 | **2.080** ± 0.180 | 2.231 ± 0.149 | 2.278 | 5.150 | 5.310 |
| decode snorm16/4096 | **2.102** ± 0.062 | 2.266 ± 0.131 | 2.332 | 5.170 | 5.490 |
| decode edges/1 | 0.608 ± 0.012 | 2.139 ± 0.272 | 1.078 | invalid | **0.556** ± 0.021 |
| decode edges/32 | 2.382 ± 0.175 | 2.496 ± 0.118 | **2.198** | invalid | 4.741 |
| decode edges/4096 | **2.386** ± 0.184 | 2.452 ± 0.133 | 2.512 | invalid | 4.598 |

**WASM (V8)** (ns per item). Quiet lane: before 3.4 of 16 cores busy, load 17.9 21.2 19.0,
pinned to cores 11,13; everything else kept 5.5 cores busy. node v24.22.1.

| workload | **proposed** | production | original | three.js | three.js checked | PlayCanvas | PlayCanvas checked |
|---|---|---|---|---|---|---|---|
| encode sphere/1 | 1.695 ± 0.068 | **1.649** ± 0.091 | 2.666 | 4.390 | 4.783 | 4.449 | 4.810 |
| encode sphere/32 | **0.896** ± 0.023 | 0.977 ± 0.030 | 1.281 | 3.578 | 3.979 | 3.555 | 3.985 |
| encode sphere/4096 | **0.985** ± 0.035 | 1.037 ± 0.050 | 1.192 | 5.978 | 6.360 | 4.412 | 6.566 |
| encode upper/1 | **1.450** ± 0.013 | 1.471 ± 0.021 | 1.617 | 3.035 | 3.410 | 2.991 | 3.336 |
| encode upper/32 | 0.985 ± 0.057 | **0.957** ± 0.043 | 1.279 | 3.602 | 4.042 | 3.487 | 3.830 |
| encode upper/4096 | **0.961** ± 0.073 | 1.011 ± 0.071 | 1.215 | 2.912 | 3.295 | 2.821 | 3.306 |
| encode scaled/1 | **1.621** ± 0.103 | 1.627 ± 0.091 | 2.503 | 3.915 | 4.294 | 3.964 | 4.368 |
| encode scaled/32 | **0.891** ± 0.013 | 0.949 ± 0.019 | 1.217 | 3.016 | 3.445 | 2.997 | 3.551 |
| encode scaled/4096 | **0.940** ± 0.038 | 0.993 ± 0.030 | 1.169 | 6.222 | 5.988 | 4.083 | 6.132 |
| encode edges/1 | 1.020 ± 0.005 | **1.001** ± 0.007 | 1.419 | 2.744 | 2.583 | 2.676 | 2.544 |
| encode edges/32 | **2.026** ± 0.110 | 6.783 ± 0.097 | 3.170 | invalid | 2.281 | invalid | 2.270 |
| encode edges/4096 | 3.844 ± 0.214 | 12.228 ± 0.302 | 4.175 | invalid | **2.810** ± 0.293 | invalid | 2.990 |
| decode square/1 | **2.347** ± 0.115 | 3.089 ± 0.082 | 2.687 | 4.771 | 5.459 | 4.612 | 5.067 |
| decode square/32 | **2.611** ± 0.214 | 3.412 ± 0.231 | 3.068 | 4.777 | 6.299 | 4.937 | 5.872 |
| decode square/4096 | **2.373** ± 0.096 | 3.543 ± 0.143 | 2.864 | 9.936 | 12.165 | 5.464 | 8.628 |
| decode snorm16/1 | **2.608** ± 0.054 | 3.277 ± 0.061 | 3.065 | 4.955 | 5.454 | 5.025 | 5.643 |
| decode snorm16/32 | **2.381** ± 0.063 | 3.182 ± 0.104 | 2.894 | 4.426 | 5.566 | 4.480 | 5.169 |
| decode snorm16/4096 | **2.400** ± 0.079 | 3.532 ± 0.058 | 2.948 | 9.151 | 12.200 | 5.361 | 8.565 |
| decode edges/1 | **0.928** ± 0.018 | 2.514 ± 0.072 | 1.693 | invalid | 2.358 | invalid | 2.458 |
| decode edges/32 | **2.411** ± 0.090 | 3.037 ± 0.065 | 2.943 | invalid | 4.484 | invalid | 4.344 |
| decode edges/4096 | **2.681** ± 0.100 | 3.618 ± 0.207 | 3.329 | invalid | 13.872 | invalid | 11.619 |

**Verdict.** The proposed pair leads Bevy at its own (cheaper) contract on every comparable
native row (1.65–1.8× on single encodes, 12–21% on encode batches, 2.1–2.8× on decode) and at integra's contract everywhere
but two single-call degenerate rows: encode `edges/1` (one vector whose L1 norm overflows) is at
parity with checked Bevy (0.526 ± 0.018 vs 0.512 ± 0.018), and decode `edges/1` (one NaN point)
trails it by 0.05 ns (0.608 vs 0.556; the NaN path is the same comparison in both, and the two
tied in one of five runs). In V8 it leads three.js and PlayCanvas on every row but encode `edges/4096`, by 1.1× (encode
`edges/32`) to 4.5×; on `edges/4096`: 3.844 vs 2.810 (three.js checked) and 2.990 (PlayCanvas checked). That mix
puts components of 3·10³⁸ beside small ones, so many f32 quotients are subnormal, each a
microcode assist on x86 (`flushed`, which differs only in not producing them, runs it in 1.624); the JS ports compute in doubles and have none. Against production it
is faster on every native row (encode 8% on `edges/1` up to 4.1× on `edges/4096`; decode 3%
up to 3.5×) and on 18 of 21 WASM rows; WASM `encode sphere/1`, `upper/32` and `edges/1` are within
3% (inside the MADs but for `edges/1`, +0.02 ns).

**Rejected candidates** (the same native and WASM runs, ns per item; bits relative to production):

| candidate | native sphere/4096 | native edges/1 | native edges/4096 | WASM sphere/32 | WASM edges/4096 | why not |
|---|---|---|---|---|---|---|
| `divided` (the proposal's arithmetic, scalar everywhere) | 1.202 | 0.514 | 3.844 | 0.926 | 3.845 | the WASM half of the proposal; natively the two lanes are 20% faster |
| `lanes_divided` (two lanes on both targets) | 0.969 | 0.516 | 3.475 | 1.190 | 3.578 | the x86 half of the proposal; V8's lanes are 30–120% slower (sphere/4096 2.154) |
| `branchless_divided` (every choice a select: auto-vectorized) | **0.866** | 1.311 | 3.922 | 0.911 | 3.752 | fastest batches, but a single degenerate vector pays the whole computation: loses `edges/1` to checked Bevy (0.512) |
| `flushed` (quotients below 2⁻¹²⁵ taken as signed zero) | 1.981 | 0.517 | **1.303** | 1.267 | **1.624** | wins WASM `edges/4096`, but the exponent test costs 30–100% on every ordinary row and loses natively to Bevy |
| `split` / `near` (`flushed` behind a cold call for `l1 ≥ 2⁶⁴`) | 1.074 / 1.084 | 1.740 / 0.672 | 1.507 / 1.101 | 4.609 / 4.534 | 5.246 / 2.736 | the call in the loop keeps the result in linear memory: V8 4–5× slower everywhere |
| `branchless_frozen` (production, fallback as a select) | 0.873 | 1.484 | 13.867 | 0.948 | 11.545 | production's bits and its tiny-norm failure; subnormal reciprocal assists |
| `guarded` (production's bits where `1/l1` is normal, divided elsewhere, all selects) | 1.357 | 1.268 | 4.524 | 1.635 | 12.645 | LLVM turns the select back into a branch around the division; not vectorized |
| `prescaled` (vector scaled by 2^±64 so `1/l1` stays normal) | 1.533 | 30.992 | 6.856 | 1.523 | 7.943 | the prescale itself makes subnormals out of small components |
| `lanes` (production's reciprocal in two lanes, cold rescue) | 1.162 | 1.579 | 6.248 | 1.675 | 7.123 | production's bits, but slower than the proposal everywhere |
| `quotient` (original's Cigolle arithmetic in two lanes) | 1.113 | 0.552 | 4.115 | 1.935 | 4.146 | the most accurate (1.03 steps), 15% slower natively and 2× in V8 |
| `cigolle` (JCGT `float32x3_to_oct`, reciprocal) | 1.129 | 0.643 | 12.258 | 1.022 | 9.349 | fastest on the upper half (0.815) but production's tiny-norm failure |
| `branchless` (original's arithmetic, all selects) | 1.264 | 0.838 | 4.899 | 0.978 | 3.901 | slower than the proposal natively; V8 `sphere/1` 2.864 |

Decode: `nan_first` (production's code with the NaN test moved first; same bits) is 2–10% faster
than the proposal on native batches (snorm16/32 1.918, square/4096 2.089) but no faster on single
calls (square/1 2.944 vs 1.872) and 11–29% slower in V8 (square/4096 3.091 vs 2.373);
`original`/`cigolle` (branch on `z < 0`, `signNotZero`) are as fast but change the bits of 3.1 M
of 44 M snorm16 grid points.

Sources: Q. Meyer, J. Süßmuth, G. Sußner, M. Stamminger, G. Greiner, "On Floating-Point Normal
Vectors", EGSR 2010; Z. Cigolle, S. Donow, D. Evangelakos, M. Mara, M. McGuire, Q. Meyer, "A
Survey of Efficient Representations for Independent Unit Vectors", JCGT 3(2), 2014
(`float32x3_to_oct`, `oct_to_float32x3`); K. Narkowicz, "Octahedron normal vector encoding",
2014 (the wrap Bevy uses); R. Stubbe's branch-free decode `t = max(-z, 0)` (2017; production's,
Bevy's and three.js's decode); meshoptimizer `meshopt_encodeFilterOct` / `decodeFilterOct`
(`src/vertexfilter.cpp`: reciprocal of the L1 norm guarded only at zero; SIMD decode with
`t = min(z, 0)`); Bevy 0.20.1 `bevy_mesh/src/vertex.rs`, `bevy_render/src/utils.wesl`; three.js
`examples/jsm/tsl/display/DenoiseNode.js`, `examples/jsm/utils/GeometryCompressionUtils.js`;
PlayCanvas `src/scene/shader-lib/glsl/chunks/internal/frag/reproject.js`; Intel 64 and IA-32
Optimization Reference Manual (denormal operands and results take microcode assists without
FTZ/DAZ).

### `welded_vertex_normals`: 32-bit slots in a zeroed table (sub-dawn-bbub, 2026-11-24)

Re-audit of lucid-anchor-aogb's *vertex remap* row (no numbers recorded). Bench:
`bench/src/bin/welded_normals.rs` (+ `welded_normals/common.rs`, `welded_normals/wasm.rs`) and
`bench/js/welded_normals.mjs`, throwaway arena under `/tmp` (dev profile, opt-level 3; WASM
`cdylib` with simd128).

**Contract** (`vec::welded_vertex_normals`): positions with the same `weld_key` (each coordinate
×10⁵, rounded half away from zero, saturated to i64) are one point; each triangle's cross product
of its own edges (its doubled area along its normal) is summed at every corner's weld group in
triangle and corner order; each group's sum goes through `normalize_or(·, UP)`.

**Engines** (allocation, building each engine's mesh and the scatter back to the input's
vertices timed on every side):
- `production`: `vec::welded_vertex_normals` as found (lucid-anchor-aogb): weld keys in a
  `Vec`, an open-addressed table of `usize` slots filled with `usize::MAX`, a `usize` remap,
  sums in place at each group's first vertex. `previous`: before lucid-anchor-aogb (`290fa1c03^`),
  a `HashMap` from key to sum, two lookups per corner and one per vertex.
- `narrow` (**proposed**): production with `u32` slots and remap, the table allocated zeroed
  (`vec![0u32; n]`: `calloc`, no fill) holding the first vertex plus one; the same probes, sums
  and order, so the same bits.
- `bevy`: Bevy 0.20.1's API at its own contract: `Mesh::duplicate_vertices`,
  `merge_duplicate_vertices` (welds bit-identical vertices only), `compute_area_weighted_normals`
  (zero where there is no area). `bevy_keyed`: Bevy held to integra's contract: integra's weld keys
  in a `bevy_platform` `HashMap`, the area normals (`triangle_area_normal`) summed per group through
  `compute_custom_smooth_normals`, `UP` where the sum is zero.
- `three`: three.js `BufferGeometryUtils.mergeVertices(geometry, 1e-5)` +
  `BufferGeometry.computeVertexNormals` (area-weighted), its own contract (its key
  `trunc(x·10⁵ + ½)`, zero where no area). `three_checked`: the same with integra's `UP` fallback.
- `playcanvas`: PlayCanvas `calculateNormals`, its own contract (no welding, each face normal
  normalized before summing: equal weights). `playcanvas_checked`: its `Vec3` loop without the
  per-face normalize, summed at weld groups found by integra's key in a `Map`, normalized with
  integra's cutoff and `UP`.
- Research (all bit-identical to production): `fast` (`weld_key` without `roundf`: truncate, then
  add the sign where the exact remainder reaches a half), `compact` (32-bit slots with a 32-bit
  hash tag beside each, dense group ids, sums only per group), `lean` (no key array: the table
  holds the first vertex and a hash tag; a tag match compares positions bit for bit, then keys).

Every side is checked against an f64 oracle (exact crosses summed per group in f64, tolerance from
the cancellation in the sum, either answer right within rounding of `MIN_LENGTH`); `!` marks a
competitor that disagrees at its own contract (Bevy welds only identical bits, so jittered
seams stay split; it and three.js leave a degenerate group's normal zero). `common::verify`
asserts production, the frozen copy, `narrow`, `fast`, `compact` and `lean` bit-identical on
every fixture and on 400 random meshes (seams, near-duplicates at ±0.5·10⁻⁵, extreme and
non-finite coordinates, random triangles), and `fast`'s key equal to `weld_key` on every 4,099th
f32 bit pattern and every half-step neighbourhood within ±0.7. Native and WASM agree bit for bit
(checksum `1501936f8a34d376` on both; the `fan` fixture is now built without `sin`/`cos`, whose
last bits differ between glibc and Rust's libm).

**Meshes:** `indexed` (shared height grid), `split` (four vertices per cell, as UV islands split
a mesh), `soup` (three per triangle), `jitter` (`split` moved by < half a weld step), `degenerate`
(`split` with every third cell collapsed), `disconnected` (random triangles), `fan` (one vertex in
every triangle); grid sides 4, 32 and 128 (32, 2,048 and 32,768 triangles).

**Native** (ns per vertex, median ± MAD of 15 interleaved samples). Quiet lane: before 2.3 of 16
cores busy, load 1.9 2.7 6.7, pinned to cores 8,11; everything else kept 1.3 cores busy. rustc
1.100.0, Bevy 0.20.1.

| mesh (vertices) | production | **narrow** | previous | Bevy API | Bevy keyed |
|---|---|---|---|---|---|
| indexed (25) | **10.489** ± 0.199 | 10.607 ± 0.205 | 120.313 | 105.238 | 35.670 |
| indexed (1,089) | **11.895** ± 0.163 | 11.991 ± 0.089 | 167.085 | 140.375 | 37.707 |
| indexed (16,641) | 14.047 ± 0.596 | **13.579** ± 0.259 | 233.913 | 217.182 | 44.888 |
| split (64) | 8.484 ± 0.067 | **7.765** ± 0.040 | 59.454 | 42.826 | 22.074 |
| split (4,096) | **7.973** ± 0.101 | 8.116 ± 0.120 | 60.548 | 37.128 | 21.145 |
| split (65,536) | 20.748 ± 0.491 | **8.445** ± 0.126 | 65.553 | 52.460 | 39.212 |
| soup (96) | **7.180** ± 0.083 | 7.317 ± 0.067 | 46.689 | 28.646 | 19.870 |
| soup (6,144) | **7.407** ± 0.059 | 7.492 ± 0.065 | 47.442 | 25.219 | 19.244 |
| soup (98,304) | 24.792 ± 0.930 | **8.442** ± 0.215 | 53.721 | 28.501 | 42.201 |
| jitter (64) | **7.903** ± 0.204 | 8.077 ± 0.193 | 61.627 | 60.837 ! | 22.942 |
| jitter (4,096) | **8.036** ± 0.220 | 8.253 ± 0.238 | 62.763 | 60.086 ! | 23.149 |
| jitter (65,536) | 13.596 ± 0.639 | **13.281** ± 0.878 | 69.954 | 80.818 ! | 30.969 |
| degenerate (64) | **8.139** ± 0.129 | 8.262 ± 0.129 | 63.738 | 45.478 ! | 23.864 |
| degenerate (4,096) | **8.351** ± 0.441 | 8.803 ± 0.371 | 64.556 | 41.107 ! | 22.990 |
| degenerate (65,536) | 9.616 ± 0.139 | **9.345** ± 0.282 | 71.653 | 45.781 ! | 26.780 |
| disconnected (96) | 7.900 ± 0.147 | **7.854** ± 0.124 | 63.707 | 40.076 | 30.501 |
| disconnected (6,144) | 8.311 ± 0.083 | **8.210** ± 0.132 | 67.299 | 39.736 | 32.120 |
| disconnected (98,304) | 12.704 ± 0.525 | **11.435** ± 0.220 | 112.690 | 54.173 | 44.579 |
| fan (33) | **9.841** ± 0.141 | 10.311 ± 0.186 | 110.579 | 86.230 | 41.621 |
| fan (2,049) | 10.339 ± 0.110 | **10.267** ± 0.180 | 115.505 | 80.772 | 37.172 |
| fan (32,769) | 12.290 ± 0.395 | **11.837** ± 0.597 | 141.739 | 98.889 | 44.651 |

**WASM (V8)** (ns per vertex). Quiet lane: before 1.7 of 16 cores busy, load 2.9 2.9 6.4,
pinned to cores 5,10; everything else kept 1.6 cores busy. node v24.22.1.

| mesh (vertices) | production | **narrow** | previous | three.js | three.js checked | PlayCanvas | PlayCanvas checked |
|---|---|---|---|---|---|---|---|
| indexed (25) | 16.018 ± 0.432 | **15.389** ± 0.223 | 179.921 | 1086.585 | 1060.194 | 23.225 ! | 146.632 |
| indexed (1,089) | 16.388 ± 0.187 | **16.118** ± 0.233 | 257.565 | 1284.020 | 1257.251 | 36.749 ! | 157.782 |
| indexed (16,641) | 20.190 ± 1.134 | **19.805** ± 0.729 | 335.354 | 2075.547 | 1828.264 | 63.070 ! | 289.855 |
| split (64) | 12.400 ± 0.447 | **12.106** ± 0.568 | 92.337 | 417.947 | 436.583 | 18.343 ! | 154.296 |
| split (4,096) | 11.142 ± 0.103 | **11.045** ± 0.166 | 90.230 | 306.701 | 309.304 | 19.257 ! | 132.341 |
| split (65,536) | 12.174 ± 0.222 | **11.954** ± 0.408 | 96.428 | 380.864 | 380.834 | 50.650 ! | 149.715 |
| soup (96) | 10.838 ± 0.109 | **10.604** ± 0.060 | 67.445 | 252.690 | 262.255 | 16.205 ! | 121.744 |
| soup (6,144) | 10.585 ± 0.101 | **10.488** ± 0.131 | 69.021 | 205.981 | 203.236 | 29.256 ! | 126.842 |
| soup (98,304) | 13.786 ± 0.544 | **13.289** ± 0.853 | 87.620 | 291.999 | 314.452 | 60.037 ! | 190.034 |
| jitter (64) | 12.168 ± 0.215 | **11.877** ± 0.306 | 94.524 | 430.241 ! | 428.679 ! | 18.306 ! | 151.759 |
| jitter (4,096) | 11.966 ± 0.186 | **11.689** ± 0.300 | 94.052 | 337.185 ! | 344.807 ! | 21.501 ! | 153.585 |
| jitter (65,536) | 16.849 ± 0.522 | **16.282** ± 0.290 | 105.526 | 411.583 ! | 441.151 ! | 56.335 ! | 177.869 |
| degenerate (64) | 12.114 ± 0.213 | **11.780** ± 0.208 | 91.045 | 396.990 ! | 409.827 | 15.997 ! | 136.364 |
| degenerate (4,096) | 11.749 ± 0.192 | **11.436** ± 0.213 | 93.495 | 366.870 ! | 359.647 | 19.370 ! | 145.403 |
| degenerate (65,536) | 13.218 ± 0.356 | **13.024** ± 0.309 | 104.215 | 445.700 ! | 484.031 | 53.049 ! | 186.156 |
| disconnected (96) | 11.912 ± 0.145 | **11.460** ± 0.251 | 94.649 | 345.026 | 335.539 | 17.843 | 127.025 |
| disconnected (6,144) | 12.470 ± 0.281 | **12.016** ± 0.313 | 95.178 | 513.638 | 467.766 | 32.414 | 228.360 |
| disconnected (98,304) | 16.439 ± 0.292 | **15.707** ± 0.228 | 147.222 | 628.619 | 645.041 | 53.241 | 292.994 |
| fan (33) | 14.186 ± 0.127 | **13.788** ± 0.140 | 156.172 | 747.614 | 787.158 | 23.007 | 132.626 |
| fan (2,049) | 13.839 ± 0.174 | **13.335** ± 0.173 | 168.447 | 687.830 | 664.510 | 24.571 | 137.650 |
| fan (32,769) | 15.795 ± 0.186 | **15.490** ± 0.304 | 189.248 | 1067.222 | 1092.519 | 53.773 | 242.171 |

(`three_checked` keeps three.js's own key, so on `jitter` its welds still differ: `!`.)

**Verdict.** Production already leads every native and WASM row against every competitor at every
contract: natively by 1.15× (Bevy's API on the 98,304-vertex soup, where production hits its
cliff) to 20×, in V8 by 1.5× (PlayCanvas's unwelded, equal-weight pass) to 100×. `narrow` keeps every bit and every lead, and fixes production's
cliff on large split meshes: 2.9× faster on the 98,304-vertex soup and 2.5× on the 65,536-vertex
split grid (production fills a 2 MB table with `usize::MAX` per call and keeps 8-byte slots and remap; which of the two the cliff comes from was not isolated), 4–10% faster on the other
large meshes (raising the smallest native lead to 2.6×, Bevy keyed on the 6,144-vertex soup), and 1–4% faster on all 21 WASM rows (where `usize` is already 32 bits, so what differs is
the zeroed allocation). On the small and medium native meshes it is within ±2% of production on
most rows and 4.8% slower on the 33-vertex fan (10.311 vs 9.841, beyond the MADs) and 5% on the
4,096-vertex degenerate grid (within them).

**Rejected candidates** (same runs, ns/vertex):

| candidate | native soup (98,304) | native split (64) | native fan (33) | WASM split (4,096) | why not |
|---|---|---|---|---|---|
| `fast` (`weld_key` without `roundf`) | 28.876 | 12.306 | 13.698 | 12.455 | slower everywhere: the `roundf` call is not what the time goes to |
| `compact` (hash tags, dense groups) | 11.036 | 9.883 | 12.470 | 12.169 | fixes the large-mesh cliff but ~25% slower on every small mesh |
| `lean` (no key array, tags, bit compares) | 9.692 | 8.745 | 10.448 | 12.252 | recomputing a key on every tag match makes `jitter` 1.8× slower |

Sources: meshoptimizer `meshopt_generateVertexRemap` (`src/indexgenerator.cpp`: open addressing,
triangular probing over a power-of-two table, the probe sequence production already uses);
three.js `examples/jsm/utils/BufferGeometryUtils.js` (`mergeVertices`, `toCreasedNormals`) and
`src/core/BufferGeometry.js` (`computeVertexNormals`); Bevy 0.20.1 `bevy_mesh/src/mesh.rs`
(`merge_duplicate_vertices`, `compute_area_weighted_normals`, `compute_custom_smooth_normals`,
`triangle_area_normal`); PlayCanvas `src/scene/geometry/geometry-utils.js` (`calculateNormals`);
N. Max, "Weights for Computing Vertex Normals from Facet Normals", JGT 4(2), 1999; S. Jin,
R. Lewis, D. West, "A comparison of algorithms for vertex normal computation", The Visual Computer
21, 2005; C. Ericson, *Real-Time Collision Detection* (2005) §12.1 (vertex welding).

## Below the bar, closed: the all-zero batch, octahedral edges and the NaN decode (sub-dove-ey4s, 2026-11-25)

This session took the vector rows left under *Below the bar* to a verdict each. The two-lane
decode and a binary64 quotient for huge norms win natively; normalization's all-zero batch and
the WebAssembly edge mix are trade-offs, with the numbers that bound them.

### Method

Core Ultra 9 275HX, Rust 1.100.0 (dev profile, opt-level 3), Node 24.22.1, Bevy 0.20.1 (glam
0.33.12), three.js `b529cbbda2` and PlayCanvas `9b2191916`, as in the sections above. The arenas
(`bench/src/bin/{vector_math,octahedral}.rs` and their `js/` runners) were built as throwaway
projects under `/tmp` with three probes kept out of the repository: `divider`, which measures
the throughput of the divider and shuffle instructions in cycles against a clock calibrated on a
chain of `imul` (three cycles each); `dr`, the double-rounding check below; and `packed`, the
normalization loops over contiguous 12-byte vectors. Every table is the median ± MAD of 15
interleaved samples of about 20 ms under `quiet --pin 2`, and each table names its run. This VM
gives `perf_event_open` no PMU on the 275HX, so instruction counts come from `objdump` of the
timed binary and port limits from the `divider` probe:

| Instruction (independent) | Cycles each, core 4 at 4.86 GHz |
|---|---:|
| `divss` | 1.98 |
| `divps` (4 lanes) | 2.07 |
| `sqrtss` / `sqrtps` | 3.49 / 3.53 |
| `sqrtss` + `divss`, one pair | 5.40 |
| `sqrtps` + `divps`, one pair (4 lanes) | 5.78 |
| `divsd` / `divpd` (2 lanes) | 3.47 / 3.57 |
| `shufps`, `unpcklps` | 0.47–0.48 (two ports) |
| `mulps` | 0.44 |

Timed unpinned at the start, in ns per instruction with eight independent ones in flight:
`divss` takes 1.27 with a normal quotient and 72–76 with a subnormal one; `divps` 0.70–0.75
against 60–65; a subnormal dividend 45–60. `cvtsd2ss` and `cvtpd2ps` take 0.12–0.13 whether the
binary32 result is normal, subnormal or underflows to zero, and `mulss` and `addss` producing
subnormals 0.07–0.14. On this core only the divider pays for a subnormal result.

### `V3::normalize`, all-zero batches: two loop shapes (verdict: trade-off)

The native run (cores 8 and 9; 2.5 of 16 cores busy before, 1.5 elsewhere while it ran), ns per
vector:

| Workload | Previous | Integra | Bevy | Bevy, checked | Float guard (Bevy's guard in integra) | Floor: copy |
|---|---:|---:|---:|---:|---:|---:|
| wide / 1 | 1.336 ± 0.017 | **1.134** ± 0.025 | 1.509 ± 0.026 | 1.167 ± 0.007 | 1.196 ± 0.012 | 0.405 ± 0.004 |
| wide / 32 | 0.741 ± 0.021 | **0.634** ± 0.006 | 0.892 ± 0.047 | 1.187 ± 0.022 | 1.176 ± 0.023 | 0.476 ± 0.004 |
| wide / 4,096 | 0.674 ± 0.005 | **0.600** ± 0.010 | 0.805 ± 0.016 | 1.171 ± 0.011 | 1.179 ± 0.017 | 0.521 ± 0.006 |
| zero / 1 | 0.830 ± 0.012 | 0.568 ± 0.009 | 1.403 ± 0.021 | **0.529** ± 0.015 | 0.563 ± 0.010 | 0.412 ± 0.012 |
| zero / 32 | 0.685 ± 0.030 | 0.591 ± 0.017 | 0.834 ± 0.031 | **0.419** ± 0.013 | 0.439 ± 0.014 | 0.476 ± 0.007 |
| zero / 4,096 | 0.681 ± 0.013 | **0.597** ± 0.006 | 0.805 ± 0.014 | 0.606 ± 0.013 | 0.614 ± 0.006 | 0.519 ± 0.003 |
| cutoff / 1 | 0.844 ± 0.020 | 0.576 ± 0.009 | invalid | **0.525** ± 0.008 | 0.559 ± 0.009 | 0.399 ± 0.008 |
| cutoff / 32 | 0.693 ± 0.008 | **0.598** ± 0.004 | invalid | 0.618 ± 0.007 | 0.618 ± 0.007 | 0.477 ± 0.005 |
| cutoff / 4,096 | 0.673 ± 0.006 | **0.595** ± 0.007 | invalid | 0.725 ± 0.009 | 0.728 ± 0.010 | 0.519 ± 0.003 |
| mixed / 1 | 0.829 ± 0.008 | 0.576 ± 0.002 | invalid | **0.518** ± 0.005 | 0.563 ± 0.010 | 0.397 ± 0.004 |
| mixed / 32 | 0.672 ± 0.002 | **0.586** ± 0.005 | invalid | 0.845 ± 0.005 | 0.856 ± 0.006 | 0.477 ± 0.002 |
| mixed / 4,096 | 0.683 ± 0.012 | **0.612** ± 0.009 | invalid | 0.757 ± 0.021 | 0.742 ± 0.016 | 0.522 ± 0.004 |

What each side executes, from the timed binary:

- **Checked Bevy, one all-zero vector:** 19 instructions, 18 fused µops: an 8-byte and a 4-byte
  load, `mulps`, `shufps`, two `addss`, `mulss`, three `movaps` and two `xorps` (eliminated at
  rename, but they take its slots), `ucomiss` with its `jb`, two stores, the induction `add` and
  the fused `dec`/`je`. Lion Cove allocates eight µops a cycle, so that is 2.25 cycles a vector,
  0.419 ns at 5.4 GHz (the 275HX's top P-core clock; the probe read 4.86 GHz on another core
  under load). It sits at its own floor.
- **Integra's vectorized loop, four vectors:** 61 instructions: 12 scalar loads and 9 shuffles
  to gather x, y and z of four 24-byte records into lanes, 10 shuffles to scatter them back to
  12-byte records, three `movups` stores, the squares (3 `mulps`, 2 `addps`), `sqrtps`, `divps`,
  the guard (`paddd`, `pxor`, `pcmpgtd`), three products and three `pandn` selects.
- **The copy floor** keeps those loads, shuffles and stores and replaces the arithmetic with
  `x + x`: 12 loads, 18 shuffles, 3 adds, 3 stores. With two shuffle ports (0.47 cycles a
  shuffle, measured), 18 shuffles take 9 cycles per four vectors: 2.25 cycles a vector, the
  same as Bevy's whole all-zero path, before a single square is taken. Measured: 0.476 ns.

So the loop the compiler emits from a per-vector normalizer cannot beat the scalar early exit
on all-zero input even with no arithmetic. Its arithmetic (a `sqrtps` and `divps` pair at 5.78
cycles per four vectors, plus 14 lane operations) puts production at 0.591. The transposes are
what four lanes cost, not an artifact of the arena's 24-byte records. Over contiguous 12-byte
vectors (`packed`, the layout of the vertex-normal passes) zero/32 reads 0.599 against checked
Bevy's 0.408, with the copy floor at 0.519. The other shape works one vector at a time with an
early exit (checked Bevy, the float guard, every float-compared guard: LLVM keeps them scalar).
It pays a `sqrtss` and a `divss` for every valid vector, 5.40 cycles, which the bits require (a
correctly rounded root, then a correctly rounded reciprocal): 1.176–1.187 ns on wide/32 against
production's 0.634.

The Pareto set is these two shapes, and Bevy's own strategy transplanted into integra's kernel
is the second. The float guard runs the same 22 instructions as checked Bevy's lone call, byte
for byte; it wins zero/32 (0.439) and loses wide/32 by 1.85× and mixed/32 by 1.46×. A
hand-scheduled batch kernel (8- and 4-byte loads and stores, 12 shuffles per four vectors)
could in principle undercut both, but no caller has a batch to give it. Of the ~950
normalization call sites in `crates/` and `games/`, nearly all normalize one computed vector (a
difference, a cross product, a blend). The loops over stored vectors are the vertex-normal
passes (fallback `UP`; a sum is zero only where every incident triangle is degenerate) and
asset-time maps (`crates/props/src/rock.rs`, glTF import). Thirty-two consecutive zero vectors normalized
to zero occur in no caller. A lone zero input does occur (a horizontal direction between
coincident points): that is the zero/1 row. "Mathematically optimal" is not claimed: the bound
holds for the loop shapes the compiler can emit from a per-vector kernel, which is the only form
callers use.

The single-vector rows (zero, cutoff, mixed / 1) read 0.04–0.06 ns behind checked Bevy in this
run. Most of that is placement: the float guard, the same instructions as checked Bevy at
another address, trails it by 0.034–0.045 on all three. The rest is integra's lone all-zero
path being two fused µops longer: the guard's `movd`, `add` and `cmp`/`jbe` plus a `jmp` around
the fallback, against `ucomiss`/`jb`. The integer guard is what lets the loops vectorize. Four
noisier runs in two sessions (cores 4 and 6, then 6 and 9, with 5.5–5.7 cores busy elsewhere)
kept every ratio that decides the verdict: zero/32 0.741, 0.684, 0.669 and 0.633 against
checked Bevy's 0.524, 0.459, 0.456 and 0.441; wide/32 0.634–0.801 against 1.168–1.268. Under that load the
vectorized loop also fell behind on zero/4,096 (0.626–0.705 against 0.565–0.582), a row it led in
the calm run above and in the previous session's.

### `from_octahedral`: x and y in two lanes, the NaN point included (verdict: win)

The NaN row was the same comparison on both sides, so the disassembly had to show where the
0.05 ns went. Integra's lone NaN decode ran 16 instructions (15 fused µops). It loads both
coordinates, tests them with one `ucomiss e0, e1` (unordered if either is NaN) and stores
`[0, 0, 1]` as three `movss`, because its ordinary path keeps x, y and z in three registers.
Checked Bevy's ran 16 too, but stores the pair as one `movlps` and z as one `movss`. With the
arena's two `black_box` pointer spills that is five stores an iteration against four, on two
store ports.

The decode now keeps x and y in two SSE2 lanes on x86-64: one `maxps`/`minps` clamp, one `andnps`
for the absolute values, `z = (1 - |x|) - |y|` in the low lane, the fold behind `z < 0` as one
packed compare, xor and add, the squares as one `mulps` and two `addss`, `sqrtss` and `divss`
once, and one `mulps` for both products. It returns the pair as one 8-byte store. The NaN path is
now 14 instructions (13 µops), two fewer than checked Bevy's, with the same four stores. Every
operation is the scalar decode's, per coordinate and in order, so the bits are unchanged:
`verify` holds the decode to the frozen one on every edge pair, every 7th×131st snorm16 pair and
2 M random points (checksum `b91c6f82c0ad6a35`, natively and in WASM). WebAssembly keeps the
scalar decode, which already leads V8's references by 2–5×.

Native (the run of the normalization table above), ns per point:

| Workload | Previous | Integra | Bevy | Bevy, checked |
|---|---:|---:|---:|---:|
| square / 1 | 1.725 ± 0.011 | **1.502** ± 0.010 | 5.096 ± 0.029 | 5.310 ± 0.055 |
| square / 32 | 1.828 ± 0.007 | **1.720** ± 0.012 | 5.132 ± 0.031 | 5.306 ± 0.026 |
| square / 4,096 | 1.826 ± 0.012 | **1.701** ± 0.022 | 5.105 ± 0.038 | 5.321 ± 0.028 |
| snorm16 / 1 | 2.201 ± 0.013 | **1.886** ± 0.009 | 5.080 ± 0.020 | 5.293 ± 0.013 |
| snorm16 / 32 | 1.832 ± 0.004 | **1.748** ± 0.008 | 5.114 ± 0.032 | 5.302 ± 0.011 |
| snorm16 / 4,096 | 1.836 ± 0.012 | **1.691** ± 0.009 | 5.149 ± 0.049 | 5.334 ± 0.045 |
| edges / 1 | 0.587 ± 0.004 | **0.395** ± 0.002 | invalid | 0.501 ± 0.004 |
| edges / 32 | 1.830 ± 0.007 | **1.525** ± 0.006 | invalid | 4.827 ± 0.021 |
| edges / 4,096 | 1.820 ± 0.011 | **1.596** ± 0.124 | invalid | 4.605 ± 0.045 |

The NaN point led checked Bevy in all 15 repeated runs of three later sessions (0.397–0.435
against 0.504–0.571 ns), and every other decode row led in every run.

### `octahedral`: binary64 quotients for huge norms natively; WebAssembly keeps binary32 (verdicts: win natively, trade-off in V8)

**Where the edge mix's time goes.** The `edges` fixture puts components of ±3·10³⁸ beside 1, ½
and 10⁻²⁰, so many binary32 quotients `(x ± t) / l1` are subnormal or underflow. The probe
above puts the whole cost in the divider: a `divss` or `divps` producing a subnormal takes a
45–76 ns microcode assist, while `cvtsd2ss` or `cvtpd2ps` producing the same subnormal from a
normal binary64 value costs what it always costs (0.12–0.13 ns). That is the JavaScript ports'
advantage: they divide in doubles, and only their store into a `Float32Array` rounds to binary32.

**Double rounding is innocuous here, subnormal results included.** For binary32 operands `a` and
`b`, rounding the exact quotient `q = a / b` to binary64 and then to binary32 gives the correctly
rounded binary32 quotient. In the normal range this is the classical result (binary64's 53 bits
are at least 2·24 + 2). In the subnormal range the binary32 grid is spaced 2⁻¹⁴⁹ and its
midpoints `m = (2k + 1)·2⁻¹⁵⁰` are binary64 numbers, so rounding to binary64 cannot carry `q`
across a midpoint; it can only land on one, which needs `|q − m| ≤ ½ ulp₆₄(m)`. Write
`a = A·2^α` and `b = B·2^β` with integers `0 < A, B < 2²⁴`. Then
`q − m = (A·2^α − (2k + 1)·B·2^(β−150)) / (B·2^β)`, whose numerator, unless zero, is a multiple
of `2^min(α, β−150)`, so `|q − m| ≥ 2^(min(α, β−150) − β − 24)`. If `α ≤ β − 150` that is at
least `2^(α−β−24)`, while `m ≈ q < 2^(α−β+24)` makes `½ ulp₆₄(m) < 2^(α−β−29)`. Otherwise it is
at least `2⁻¹⁷⁴`, while `m < 2⁻¹²⁶` makes `½ ulp₆₄(m) ≤ 2⁻¹⁸⁰`. Either way the binary64 quotient
never sits on a midpoint that the exact quotient misses, and an exact midpoint rounds to even both
ways. The `dr` probe checked this by comparing `divss` with `divsd` then `cvtsd2ss` (binary64
operands behind `black_box`, see below) on 3.79·10⁹ divisions, with 0 mismatches. They were
7.5·10⁷ random significand and exponent pairs with quotients from 2⁻¹⁶⁰ to 2⁻¹¹⁰; 5.0·10⁸
dividends nearest to `m·b` (and their three neighbours each way) for random midpoints of the
subnormal grid and of the normal grid just above it; and every dividend of magnitude 2⁻³⁰ to 4,
both signs, over six divisors between 2¹²⁷ and `f32::MAX`.

**LLVM knows the theorem too.** InstCombine rewrites `fptrunc(fdiv(fpext a, fpext b))` into
`fdiv a, b`, since the result is the same. The plain binary64 candidate (`wide`) and the first
version of the check both compiled to `divps`/`divss` (in the disassembly) and timed as the
binary32 division. The binary64 quotient survives when the operands are not visibly widened
binary32 values: the divisor behind `black_box` (`barrier`), the dividend doubled and the
quotient halved (`scaled`, both exact), or SSE2's `_mm_cvtps_pd`/`_mm_cvtpd_ps` intrinsics
(`wide_lanes`). Every candidate gives the same bits: `verify` holds each to `divided_encode`,
natively and in WASM.

**The cost of binary64, and the native form.** A `divsd` takes 3.47 cycles to `divss`'s 1.98 and
a `divpd` 3.57 to `divps`'s 2.07, so dividing every vector in binary64 slows the ordinary rows:
natively `wide_lanes` costs 34–46% on `sphere`, `upper` and `scaled` while it removes the edge
rows' assists. Production therefore divides in binary32 below an L1 norm of 2⁶⁴, as before (below
it a quotient is subnormal only for a coordinate under 2⁻⁶²), and in two binary64 lanes at and
above it (`octahedral_far`), where every assist on the fixture sits. The one unsigned comparison
that sends zero and non-finite norms to `+Z` stays first: its taken branch goes straight to the
zero store, so that path is 19 fused µops against checked Bevy's 20 and the previous code's 20.
The common path adds one fused compare-and-branch on the norm's bits, already in a register, and
`cold_path` lays the binary64 lanes out of line. Two orders that lost: one comparison sending
both the fallback and huge norms off the common path (`common_first`, its `+Z` path 21 µops) lost
`edges/1` by 0.06–0.11 ns in all twelve runs of two sessions, and the huge test as a float
comparison after the fallback (`branched_lanes`) cost the ordinary rows 5–10%.

Native (cores 13 and 15; 2.3 of 16 cores busy elsewhere while it ran), ns per vector:

| Workload | Previous | Integra | Bevy | Bevy, checked | Binary64 lanes for every vector |
|---|---:|---:|---:|---:|---:|
| sphere / 1 | 0.937 ± 0.002 | 0.938 ± 0.011 | 1.617 ± 0.019 | 1.674 ± 0.016 | 1.309 ± 0.015 |
| sphere / 32 | 0.960 ± 0.014 | 0.942 ± 0.015 | 1.146 ± 0.015 | 1.721 ± 0.040 | 1.339 ± 0.021 |
| sphere / 4,096 | 0.933 ± 0.007 | 0.941 ± 0.012 | 1.138 ± 0.018 | 2.488 ± 0.408 | 1.321 ± 0.008 |
| upper / 1 | 0.943 ± 0.009 | 0.951 ± 0.010 | 1.535 ± 0.014 | 1.617 ± 0.020 | 1.308 ± 0.020 |
| upper / 32 | 0.971 ± 0.027 | 0.969 ± 0.033 | 1.137 ± 0.012 | 1.701 ± 0.036 | 1.332 ± 0.031 |
| upper / 4,096 | 0.971 ± 0.030 | 0.967 ± 0.033 | 1.159 ± 0.014 | 3.516 ± 0.436 | 1.356 ± 0.029 |
| scaled / 1 | 0.946 ± 0.012 | 0.951 ± 0.013 | 1.627 ± 0.030 | 1.693 ± 0.021 | 1.316 ± 0.012 |
| scaled / 32 | 0.991 ± 0.039 | 0.957 ± 0.017 | 1.163 ± 0.036 | 1.720 ± 0.025 | 1.326 ± 0.015 |
| scaled / 4,096 | 0.967 ± 0.025 | 0.954 ± 0.013 | 1.178 ± 0.017 | 2.818 ± 0.455 | 1.412 ± 0.072 |
| edges / 1 | 0.475 ± 0.006 | 0.477 ± 0.007 | 1.544 ± 0.022 | 0.518 ± 0.014 | 0.476 ± 0.009 |
| edges / 32 | 1.558 ± 0.036 | 0.600 ± 0.009 | invalid | 3.284 ± 0.077 | 0.725 ± 0.011 |
| edges / 4,096 | 3.069 ± 0.018 | 0.760 ± 0.024 | invalid | 6.784 ± 0.287 | 0.856 ± 0.013 |

Every row leads Bevy and checked Bevy; the ordinary rows are the previous code's within their
MADs, `edges/32` and `edges/4096` are 2.6× and 4.0× faster than before. The lone overflowing
vector (`edges/1`, the row the ledger had at parity) led checked Bevy in five more runs of the
same session: 0.477–0.482 against 0.506–0.517 ns.

**WebAssembly.** Under V8 the binary64 forms all lead three.js and PlayCanvas on every row, the
edge rows included, but neither keeps integra's own ordinary rows. Binary64 for every vector
(`barrier`, the ports' strategy) costs `sphere`, `upper` and `scaled` 1.25–2.8×, and the branch to
binary64 for huge norms only (`branched`, the native strategy in scalar form) costs their batches
1.4–2.8×, because either stops the binary32 loop that LLVM runs four lanes wide (V8 then pays
the scalar sign selects and, over 4,096 shuffled signs, their mispredictions). Both are faster on
single vectors. The production WebAssembly path keeps the binary32 division, so the 4,096-item
edge mix still trails the ports' checked forms.

V8 (cores 6 and 9; 2.6 of 16 cores busy before, 5.7 elsewhere while it ran), ns per vector:

| Workload | Integra (binary32) | Binary64 for every vector (`barrier`) | Binary64 above 2⁶⁴ (`branched`) | three.js | three.js, checked | PlayCanvas | PlayCanvas, checked |
|---|---:|---:|---:|---:|---:|---:|---:|
| sphere / 1 | 1.554 ± 0.042 | 1.957 ± 0.081 | **1.353** ± 0.056 | 4.006 ± 0.157 | 4.417 ± 0.234 | 4.085 ± 0.243 | 4.364 ± 0.104 |
| sphere / 32 | **0.981** ± 0.050 | 2.021 ± 0.064 | 1.462 ± 0.097 | 3.221 ± 0.178 | 3.486 ± 0.090 | 3.147 ± 0.176 | 3.612 ± 0.210 |
| sphere / 4,096 | **1.064** ± 0.048 | 2.758 ± 0.079 | 3.006 ± 0.051 | 6.127 ± 0.515 | 6.306 ± 0.386 | 4.366 ± 0.235 | 6.153 ± 0.321 |
| upper / 1 | 1.489 ± 0.059 | 1.896 ± 0.098 | **1.336** ± 0.047 | 3.069 ± 0.111 | 3.395 ± 0.133 | 3.057 ± 0.071 | 3.409 ± 0.146 |
| upper / 32 | **0.880** ± 0.018 | 1.814 ± 0.046 | 1.461 ± 0.042 | 2.744 ± 0.061 | 3.037 ± 0.037 | 2.693 ± 0.113 | 2.990 ± 0.029 |
| upper / 4,096 | **0.842** ± 0.018 | 1.710 ± 0.023 | 1.201 ± 0.018 | 2.487 ± 0.014 | 2.856 ± 0.016 | 2.423 ± 0.032 | 2.831 ± 0.021 |
| scaled / 1 | 1.446 ± 0.054 | 1.807 ± 0.031 | **1.277** ± 0.042 | 3.625 ± 0.036 | 4.059 ± 0.079 | 3.792 ± 0.116 | 4.035 ± 0.037 |
| scaled / 32 | **0.878** ± 0.035 | 1.882 ± 0.089 | 1.268 ± 0.064 | 2.891 ± 0.132 | 3.451 ± 0.270 | 2.954 ± 0.093 | 3.407 ± 0.194 |
| scaled / 4,096 | **0.964** ± 0.037 | 2.673 ± 0.127 | 2.614 ± 0.076 | 6.039 ± 0.428 | 5.382 ± 0.400 | 4.150 ± 0.302 | 6.285 ± 0.623 |
| edges / 1 | 1.062 ± 0.042 | 0.823 ± 0.016 | **0.810** ± 0.025 | 2.825 ± 0.145 | 2.731 ± 0.122 | 2.784 ± 0.078 | 2.648 ± 0.108 |
| edges / 32 | 1.970 ± 0.119 | 0.979 ± 0.034 | **0.921** ± 0.020 | invalid | 2.270 ± 0.053 | invalid | 2.247 ± 0.055 |
| edges / 4,096 | 4.634 ± 0.672 | **1.390** ± 0.085 | 1.495 ± 0.135 | invalid | 3.282 ± 0.251 | invalid | 3.674 ± 0.207 |

The other V8 runs agree. In the first (all-binary64 as production, cores 12 and 13) `edges/4096`
read 2.378 against 3.040 for checked PlayCanvas, with `sphere/32` at 1.979 against the binary32
path's 0.919. In the second, the binary32 path's `edges/4096` read 6.471 ± 1.007 against 3.335
and 3.322 for the checked ports (its assists make it the noisiest row). So no form leads every
row, and the Pareto set has three members, the ports' own strategy transplanted among them.
Binary32 is fastest on every batch of ordinary vectors (2.9–4.3× ahead of the ports there,
2.0–2.6× on single vectors) and loses `edges/4096` (in some runs `edges/32` too). The branch to
binary64 above 2⁶⁴ is fastest on every single vector and on `edges/32`. Binary64 for every vector
is fastest on `edges/4096`. Both binary64 forms lead the ports on every row and cost integra's
ordinary batches 1.4–2.8×. Production stays with binary32 because the ordinary rows are what
callers run: every encode in the codebase (`render::packed`, `model::asset`, the groom) packs
unit normals and tangents in loops, and no mesh has a norm near `f32::MAX`. A caller that must
stream such vectors through V8 can be given the binary64 path (`octahedral_far`'s arithmetic)
without changing a bit.
