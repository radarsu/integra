# Ray interval

Write-ups of the exact `Aabb::ray` interval: the zero-direction follow-up and the lean kernel that closed its row.

## Ray interval follow-up (hazel-s3hh)

The native path now dispatches rays with any zero direction component to the existing scalar
slab kernel. Both `Aabb::ray` and its scalar helper now force native inlining. The release
assembly previously called the wrapper once per query, and inlining only that wrapper left
a scalar helper call passing four temporary arrays. Isolated probes had hidden those costs.
General rays retain plane-pair SSE2. WASM retains the original plane-pair kernel
for every direction: the scalar running-interval experiment won on small parallel batches but
regressed shuffled 4,096-query batches. No numerical guarantee or output bits change.

All six workloads now run at 1, 32 and 4,096 independent queries. `parallel` has two zero
axes, `planar` has one, and `stationary` has three. The ray API accepts all three; the reference
direction APIs exclude stationary points, which are omitted from their validation and timings.
At size 1, the mixed and 50%-hit degenerate fixtures contain one hit. Setup and both interval
outputs are timed on the Rust sides. JavaScript references return the nearest forward point.

2026-11-11, Intel Core Ultra 9 275HX, shipping native release profile (thin LTO, one codegen
unit), WASM SIMD in Node 24.22.1/V8. Entries below are median ± MAD in ns/query from 15
interleaved samples; calibration uses at least 20 ms native and 80 ms WASM thread CPU time.
The shared machine was active, so differences near the reported dispersion are inconclusive.
WASM repetitions run inside the module, including for one-query batches, to amortize the JS
boundary. WASM keeps the frozen plane-pair algorithm; its executable sections were checked
unchanged after the native-only edit. Small differences between those two timing columns
are measurement variation.

Native: `scalar` is the original scalar implementation; `packed` is the frozen plane-pair
production implementation before this follow-up. `Bevy f64 interval` adapts Bevy’s sign-selected
slab kernel to f64 subtraction/division and both unclamped endpoints, with scalar handling for
zero axes and exceptional inputs. Both adapters force inlining so a harness helper call
does not inflate the competitor timings. `Bevy f32 entry` is its shipped, cheaper API.

| Workload | Queries | Scalar | Packed | Integra | Bevy f64 interval | Bevy f32 entry |
|---|---:|---:|---:|---:|---:|---:|
| miss | 1 | 7.38 ± 0.23 | 7.73 ± 0.35 | 6.99 ± 0.28 | 7.80 ± 0.26 | 2.89 ± 0.07 |
| mixed | 1 | 7.40 ± 0.26 | 7.59 ± 0.26 | 6.95 ± 0.18 | 7.32 ± 0.31 | 2.81 ± 0.10 |
| hit | 1 | 7.71 ± 0.23 | 7.51 ± 0.11 | 6.90 ± 0.12 | 7.44 ± 0.19 | 2.87 ± 0.15 |
| parallel | 1 | 7.25 ± 0.19 | 7.68 ± 0.19 | 7.14 ± 0.18 | 7.32 ± 0.12 | 2.73 ± 0.08 |
| planar | 1 | 7.29 ± 0.13 | 8.24 ± 0.21 | 7.64 ± 0.14 | 7.45 ± 0.24 | 2.79 ± 0.12 |
| stationary | 1 | 6.97 ± 0.17 | 7.33 ± 0.16 | 7.05 ± 0.15 | 7.21 ± 0.39 | — |
| miss | 32 | 6.30 ± 0.14 | 6.47 ± 0.30 | 6.41 ± 0.31 | 6.68 ± 0.16 | 2.53 ± 0.24 |
| mixed | 32 | 6.49 ± 0.28 | 7.68 ± 0.30 | 6.63 ± 0.20 | 6.64 ± 0.34 | 2.42 ± 0.12 |
| hit | 32 | 6.43 ± 0.15 | 6.29 ± 0.32 | 6.00 ± 0.09 | 6.28 ± 0.12 | 2.30 ± 0.06 |
| parallel | 32 | 5.49 ± 0.07 | 6.36 ± 0.05 | 5.81 ± 0.07 | 5.72 ± 0.09 | 2.26 ± 0.03 |
| planar | 32 | 5.84 ± 0.14 | 7.29 ± 0.14 | 6.69 ± 0.19 | 6.18 ± 0.13 | 2.33 ± 0.08 |
| stationary | 32 | 5.44 ± 0.21 | 6.56 ± 0.21 | 5.93 ± 0.21 | 5.58 ± 0.24 | — |
| miss | 4096 | 6.15 ± 0.10 | 6.51 ± 0.14 | 6.21 ± 0.19 | 10.16 ± 0.24 | 2.27 ± 0.03 |
| mixed | 4096 | 8.29 ± 0.72 | 6.45 ± 0.27 | 6.04 ± 0.14 | 8.70 ± 0.72 | 2.34 ± 0.10 |
| hit | 4096 | 8.11 ± 0.71 | 7.51 ± 0.30 | 7.12 ± 0.45 | 8.94 ± 0.88 | 2.78 ± 0.13 |
| parallel | 4096 | 6.45 ± 0.29 | 7.74 ± 0.29 | 7.08 ± 0.37 | 6.91 ± 0.46 | 2.86 ± 0.39 |
| planar | 4096 | 9.73 ± 1.05 | 9.56 ± 0.65 | 7.86 ± 0.34 | 10.83 ± 1.22 | 3.16 ± 0.49 |
| stationary | 4096 | 6.02 ± 0.22 | 6.59 ± 0.56 | 5.99 ± 0.16 | 6.53 ± 0.36 | — |

WASM SIMD and the actual JavaScript reference APIs:

| Workload | Queries | Scalar WASM | Packed WASM | Integra WASM | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| miss | 1 | 8.34 ± 0.00 | 11.92 ± 0.03 | 12.40 ± 0.04 | 7.63 ± 0.00 | 22.88 ± 0.02 |
| mixed | 1 | 9.06 ± 0.24 | 12.40 ± 0.47 | 12.40 ± 0.47 | 11.92 ± 0.47 | 27.65 ± 0.01 |
| hit | 1 | 9.31 ± 0.25 | 13.35 ± 1.01 | 12.87 ± 0.95 | 12.89 ± 0.61 | 30.00 ± 1.47 |
| parallel | 1 | 8.95 ± 0.84 | 13.82 ± 0.96 | 13.74 ± 0.85 | 15.28 ± 1.45 | 29.66 ± 2.00 |
| planar | 1 | 9.53 ± 0.62 | 14.52 ± 0.74 | 14.88 ± 1.23 | 15.79 ± 0.79 | 30.50 ± 1.71 |
| stationary | 1 | 7.64 ± 0.23 | 11.44 ± 0.00 | 11.44 ± 0.00 | — | — |
| miss | 32 | 8.59 ± 0.23 | 10.49 ± 0.43 | 10.49 ± 0.21 | 7.15 ± 0.49 | 23.84 ± 0.96 |
| mixed | 32 | 9.06 ± 0.24 | 10.49 ± 0.48 | 10.49 ± 0.48 | 8.83 ± 0.71 | 22.89 ± 0.96 |
| hit | 32 | 8.82 ± 0.01 | 10.02 ± 0.05 | 10.01 ± 0.02 | 9.54 ± 0.00 | 23.84 ± 0.00 |
| parallel | 32 | 5.96 ± 0.24 | 6.91 ± 0.24 | 6.91 ± 0.23 | 8.59 ± 0.24 | 21.94 ± 0.95 |
| planar | 32 | 7.63 ± 0.24 | 9.06 ± 0.00 | 8.82 ± 0.00 | 8.11 ± 0.00 | 20.03 ± 0.95 |
| stationary | 32 | 4.65 ± 0.12 | 6.44 ± 0.03 | 6.44 ± 0.24 | — | — |
| miss | 4096 | 24.79 ± 0.95 | 10.01 ± 0.48 | 10.01 ± 0.00 | 22.90 ± 1.86 | 47.68 ± 3.81 |
| mixed | 4096 | 27.66 ± 0.71 | 14.78 ± 0.48 | 14.91 ± 0.40 | 31.08 ± 1.79 | 55.70 ± 3.00 |
| hit | 4096 | 27.65 ± 0.95 | 10.01 ± 0.01 | 10.07 ± 0.21 | 36.23 ± 1.91 | 51.50 ± 1.91 |
| parallel | 4096 | 13.27 ± 0.56 | 9.28 ± 0.55 | 9.05 ± 0.17 | 30.86 ± 1.99 | 66.36 ± 11.33 |
| planar | 4096 | 20.03 ± 0.48 | 13.83 ± 0.48 | 14.30 ± 0.48 | 28.62 ± 1.04 | 51.42 ± 1.83 |
| stationary | 4096 | 8.34 ± 0.24 | 7.39 ± 0.48 | 7.15 ± 0.24 | — | — |

Rejected candidates and probes:

| Candidate | Evidence / reason |
|---|---|
| SSE2 axis-pair layout | Native mixed/4,096: 7.29 ± 0.32 vs production 6.04 ± 0.14. Its isolated-probe gain did not transfer reliably to the arena. |
| Direct f64 running interval | Native mixed/4,096: 8.58 ± 0.34 vs production 6.04 ± 0.14. |
| Reciprocal multiplication | Native mixed/4,096: 6.63 ± 0.33. Changes quotient rounding, so it is not an exact replacement. |
| Axis-normalized 2025 kernel | Native mixed/4,096: 17.08 ± 0.80. Translation/reconstruction changes rounding. |
| Filtered rational comparisons | Native mixed/4,096: 24.01 ± 0.83. More comparisons than direct packed quotients. |
| Scalar running interval on every parallel ray | WASM parallel/4,096: 16.64 vs packed 10.68; planar/4,096: 27.76 vs 14.34 in the same probe run. Rejected despite the small-batch win. |
| Upfront scalar parallel-slab checks | WASM parallel/4,096: 9.54 vs packed 7.63; planar/4,096: 19.09 vs 13.35. |
| Branchless SIMD masks for zero slabs | WASM parallel/4,096: 15.26 vs packed 8.58; native parallel/32: 7.86 vs 6.53. |
| Gather the one active axis | Native parallel/32: 16.83 vs packed 6.17; index/setup costs erased the arithmetic saving. |
| Exact multiplication for ±1 axis directions | Native parallel/32: 7.60 ± 0.25 vs packed 7.09 ± 0.31; /4,096: 8.23 ± 0.88 vs 7.48 ± 0.29. No stable gain after dispatch/setup. |
| Explicit NaN masks, branchless scalar finish, direct stationary containment | No consistent win across small and large batches; the stationary shortcut regressed WASM/32 from 6.44 to 9.06. |
| Cheaper SIMD bound promotion; slab path without direction dispatch (van-2w64) | Promotion gave only small gains within run-to-run spread; removing dispatch regressed parallel batches. Not kept. |

The slab/NaN constraints remain those discussed by [Barnes](https://tavian.dev/2022/ray_box_boundary.html);
prior Williams, Ize and Friederichs references remain in `crates/math/src/ray.rs` and the research
candidates. The f32 Bevy API is not an equivalent precision contract: an executable counterexample
in `validate()` shows f32 subtraction merging two disjoint large-coordinate slabs into a false hit.

Validation: 16 focused math/kernel ray tests; 400,000 native full-exponent cases with all
zero-axis masks; 401,800 WASM checks against an independent JavaScript f64 oracle, including
IEEE edge cases and canonical zero bits. Every timing fixture agrees on hit decisions, and the
production endpoints match the frozen scalar contract. `guards.json` is unchanged: these standalone
kernel arenas are not cases in the main scoreboard, so none of its existing floors changed.

Reproduce from the repository root (reference checkouts already under `/work/refs`):

```sh
cargo run --release --manifest-path bench/Cargo.toml --bin ray_interval -- /tmp/ray-interval-fixture.json > /tmp/ray-interval-native.csv
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 -C target-feature=+simd128 bench/src/bin/ray_interval/wasm.rs -o /tmp/ray-interval.wasm
node bench/js/ray_interval.mjs /tmp/ray-interval-fixture.json /work/refs/three.js /work/refs/engine /tmp/ray-interval.wasm > /tmp/ray-interval-web.jsonl
```

## Ray interval: lean kernel (mug-h94u)

**Closes the `Aabb::ray` row under [*Below the bar*](../OPTIMIZATIONS.md#below-the-bar).** Every native row now beats Bevy, the
original scalar kernel and the previous production code. Every WASM row beats three.js and
PlayCanvas. Outputs are bit-identical to the scalar contract on both targets. The new tables
supersede the follow-up tables above.

The remaining losses were codegen costs around the arithmetic, not the arithmetic itself.
V8's machine code (`node --print-wasm-code`) and the WASM text showed two of them, and the
x86 assembly showed the third:

- **Twelve inputs spilled to linear memory per query (WASM).** In the zero-axis branch, the
  `for axis in 0..3` loop with `continue` remained a loop that indexed the arrays. LLVM kept
  all four arrays in the shadow stack, storing 12 floats on every query. The cold fallback
  also took the arrays by value. The slabs are now three straight-line calls. The fallback takes
  twelve scalars and returns the packed `[enter, -exit]` pair (empty `[+inf, -inf]` for a
  rejection), so no `Option` from a call merges into the hot result.
- **The `Option` was selected through memory (both targets).**
  `select_unpredictable(hit, Some(endpoints), None)` lowered to two stack slots and a pointer
  `cmov`. The 12-byte reload spans two stores and cannot be store-forwarded. `finish` now
  selects only the hit flag (`then_some`).
- **Exact early rejection after the y slab.** If `enter > exit` after two slabs, later
  slabs cannot repair it. The ordered comparison is false for NaN, and the scalar retry's
  NaN-ignoring min/max ignores NaN slabs without restoring overlap. Only quotients that
  already contain NaN take the retry. A z NaN after rejection still misses in the scalar
  contract. Regressions cover both cases, infinite directions and zero axes.
- **Native zero-direction rays:** one running interval replaces the scalar slabs' ±infinite
  reductions. It is bit-identical whenever at least one slab is unused; the proof is in the source.
  With every slab active it would not be, so it never handles those rays.

The flag-only result alone mispredicts on shuffled hits (native mixed/4,096: 9.30–9.35 ns, up
from 6.07–6.34). It combines with the early rejection and the vector-returning fallback; the
landed kernel has all three and is faster than before on that row.

2026-11-15, Intel Core Ultra 9 275HX, rustc 1.100.0 shipping release profile (thin LTO, one
codegen unit), WASM SIMD in Node 24.22.1/V8. References: three.js `b529cbbda2`, PlayCanvas
`9b2191916`, Bevy as locked in `bench/Cargo.toml`. Median ± MAD in ns/query from 15
rotating, interleaved samples (at least 20 ms native / 80 ms WASM thread CPU per sample),
setup and both interval outputs timed. `Previous production` is the kernel before this change,
frozen as `bench/src/bin/ray_interval/interval_previous.rs`. `Bevy f64 interval` is the
adapter described above. The shared machine was loaded (load average 12–16).

Native:

| Workload | Queries | Scalar original | Previous production | Integra | Bevy f64 interval |
|---|---:|---:|---:|---:|---:|
| miss | 1 | 6.85 ± 0.14 | 6.70 ± 0.06 | 3.38 ± 0.07 | 7.35 ± 0.25 |
| mixed | 1 | 7.35 ± 0.17 | 6.75 ± 0.19 | 4.87 ± 0.13 | 7.10 ± 0.20 |
| hit | 1 | 7.29 ± 0.09 | 6.57 ± 0.07 | 4.81 ± 0.06 | 7.03 ± 0.18 |
| parallel | 1 | 7.01 ± 0.13 | 7.05 ± 0.13 | 3.48 ± 0.07 | 7.28 ± 0.17 |
| planar | 1 | 7.14 ± 0.18 | 7.23 ± 0.11 | 5.33 ± 0.09 | 7.35 ± 0.24 |
| stationary | 1 | 7.04 ± 0.27 | 7.50 ± 0.07 | 3.65 ± 0.48 | 7.21 ± 0.13 |
| inside | 1 | 7.49 ± 0.23 | 7.04 ± 0.14 | 5.30 ± 0.43 | 7.68 ± 0.41 |
| boundary | 1 | 7.19 ± 0.19 | 7.52 ± 0.36 | 5.61 ± 0.24 | 7.27 ± 0.12 |
| tangent | 1 | 7.34 ± 0.24 | 7.51 ± 0.50 | 3.69 ± 0.20 | 7.63 ± 0.28 |
| thin | 1 | 7.06 ± 0.21 | 7.09 ± 0.13 | 3.46 ± 0.05 | 7.27 ± 0.05 |
| subnormal | 1 | 7.11 ± 0.10 | 7.18 ± 0.13 | 3.56 ± 0.08 | 7.45 ± 0.18 |
| subnormal_offset | 1 | 7.09 ± 0.14 | 7.10 ± 0.10 | 3.50 ± 0.06 | 7.19 ± 0.08 |
| subnormal_3d | 1 | 7.23 ± 0.13 | 6.59 ± 0.11 | 4.78 ± 0.08 | 7.22 ± 0.19 |
| zero_lower | 1 | 6.76 ± 0.07 | 6.66 ± 0.11 | 3.29 ± 0.03 | 7.04 ± 0.05 |
| subnormal_zero_lower | 1 | 7.20 ± 0.07 | 6.64 ± 0.13 | 4.71 ± 0.06 | 7.15 ± 0.08 |
| corner | 1 | 7.16 ± 0.09 | 6.63 ± 0.05 | 4.83 ± 0.13 | 7.32 ± 0.08 |
| edge | 1 | 6.96 ± 0.10 | 7.25 ± 0.17 | 4.85 ± 0.07 | 7.18 ± 0.09 |
| point | 1 | 6.97 ± 0.08 | 6.99 ± 0.06 | 3.43 ± 0.05 | 7.22 ± 0.06 |
| away | 1 | 6.82 ± 0.11 | 6.70 ± 0.07 | 4.21 ± 0.05 | 7.44 ± 0.07 |
| miss | 32 | 6.09 ± 0.15 | 5.88 ± 0.11 | 3.16 ± 0.05 | 6.48 ± 0.06 |
| mixed | 32 | 6.18 ± 0.10 | 6.55 ± 0.06 | 3.54 ± 0.05 | 6.28 ± 0.08 |
| hit | 32 | 6.37 ± 0.06 | 5.86 ± 0.09 | 4.40 ± 0.05 | 6.21 ± 0.08 |
| parallel | 32 | 5.46 ± 0.07 | 5.85 ± 0.09 | 2.75 ± 0.04 | 5.70 ± 0.07 |
| planar | 32 | 5.77 ± 0.08 | 6.60 ± 0.09 | 4.07 ± 0.05 | 5.99 ± 0.09 |
| stationary | 32 | 5.25 ± 0.07 | 5.59 ± 0.07 | 1.81 ± 0.01 | 5.39 ± 0.07 |
| inside | 32 | 6.45 ± 0.10 | 5.77 ± 0.04 | 4.46 ± 0.10 | 6.20 ± 0.12 |
| boundary | 32 | 6.16 ± 0.07 | 6.26 ± 0.10 | 4.62 ± 0.07 | 6.46 ± 0.08 |
| tangent | 32 | 6.18 ± 0.10 | 6.21 ± 0.06 | 3.27 ± 0.03 | 6.30 ± 0.03 |
| thin | 32 | 6.11 ± 0.02 | 6.17 ± 0.07 | 3.28 ± 0.04 | 6.31 ± 0.06 |
| subnormal | 32 | 6.23 ± 0.04 | 6.30 ± 0.13 | 3.37 ± 0.04 | 6.39 ± 0.08 |
| subnormal_offset | 32 | 6.25 ± 0.05 | 6.34 ± 0.14 | 3.42 ± 0.02 | 6.47 ± 0.07 |
| subnormal_3d | 32 | 6.41 ± 0.05 | 5.88 ± 0.07 | 4.42 ± 0.06 | 6.31 ± 0.08 |
| zero_lower | 32 | 6.01 ± 0.08 | 5.91 ± 0.10 | 3.02 ± 0.08 | 6.40 ± 0.07 |
| subnormal_zero_lower | 32 | 6.42 ± 0.06 | 5.85 ± 0.13 | 4.42 ± 0.08 | 6.36 ± 0.10 |
| corner | 32 | 6.39 ± 0.06 | 5.81 ± 0.06 | 4.39 ± 0.07 | 6.27 ± 0.08 |
| edge | 32 | 6.15 ± 0.04 | 6.42 ± 0.07 | 4.58 ± 0.04 | 6.51 ± 0.06 |
| point | 32 | 6.18 ± 0.07 | 6.14 ± 0.03 | 3.31 ± 0.03 | 6.39 ± 0.07 |
| away | 32 | 6.15 ± 0.27 | 5.91 ± 0.26 | 3.99 ± 0.11 | 6.62 ± 0.20 |
| miss | 4096 | 6.21 ± 0.18 | 7.15 ± 0.30 | 3.57 ± 0.24 | 10.83 ± 0.50 |
| mixed | 4096 | 7.70 ± 0.23 | 5.90 ± 0.06 | 5.62 ± 0.33 | 8.23 ± 0.59 |
| hit | 4096 | 6.34 ± 0.10 | 5.84 ± 0.05 | 4.39 ± 0.06 | 7.79 ± 0.29 |
| parallel | 4096 | 6.03 ± 0.19 | 6.20 ± 0.17 | 3.34 ± 0.06 | 6.96 ± 0.37 |
| planar | 4096 | 6.95 ± 0.44 | 6.63 ± 0.10 | 5.57 ± 0.80 | 7.74 ± 0.39 |
| stationary | 4096 | 5.50 ± 0.14 | 5.78 ± 0.10 | 2.02 ± 0.05 | 5.62 ± 0.07 |
| inside | 4096 | 6.34 ± 0.10 | 5.77 ± 0.05 | 4.35 ± 0.04 | 7.85 ± 0.22 |
| boundary | 4096 | 6.17 ± 0.06 | 6.27 ± 0.07 | 4.58 ± 0.04 | 6.40 ± 0.06 |
| tangent | 4096 | 6.18 ± 0.07 | 6.29 ± 0.07 | 3.28 ± 0.03 | 6.47 ± 0.08 |
| thin | 4096 | 6.27 ± 0.07 | 6.28 ± 0.07 | 3.30 ± 0.04 | 6.44 ± 0.07 |
| subnormal | 4096 | 6.16 ± 0.07 | 6.29 ± 0.08 | 3.30 ± 0.04 | 6.35 ± 0.06 |
| subnormal_offset | 4096 | 6.19 ± 0.07 | 6.23 ± 0.04 | 3.28 ± 0.04 | 6.41 ± 0.07 |
| subnormal_3d | 4096 | 7.81 ± 0.37 | 7.17 ± 0.35 | 5.84 ± 0.53 | 7.84 ± 0.64 |
| zero_lower | 4096 | 6.79 ± 0.29 | 6.17 ± 0.39 | 3.88 ± 0.12 | 9.17 ± 0.61 |
| subnormal_zero_lower | 4096 | 6.38 ± 0.05 | 5.87 ± 0.09 | 4.37 ± 0.06 | 6.29 ± 0.05 |
| corner | 4096 | 6.54 ± 0.08 | 5.96 ± 0.05 | 4.39 ± 0.04 | 6.43 ± 0.08 |
| edge | 4096 | 6.33 ± 0.22 | 6.54 ± 0.11 | 4.55 ± 0.07 | 6.48 ± 0.12 |
| point | 4096 | 6.17 ± 0.08 | 6.26 ± 0.07 | 3.25 ± 0.05 | 6.40 ± 0.11 |
| away | 4096 | 6.13 ± 0.10 | 5.95 ± 0.06 | 3.98 ± 0.02 | 6.59 ± 0.13 |

WASM SIMD, actual JavaScript reference APIs (no reference API for stationary points):

| Workload | Queries | Scalar original | Previous production | Integra | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| miss | 1 | 8.82 ± 0.23 | 12.40 ± 0.00 | 5.48 ± 0.24 | 7.63 ± 0.24 | 21.93 ± 0.01 |
| mixed | 1 | 9.06 ± 0.01 | 11.92 ± 0.00 | 7.86 ± 0.23 | 11.92 ± 0.01 | 26.68 ± 0.93 |
| hit | 1 | 8.82 ± 0.00 | 11.92 ± 0.00 | 7.63 ± 0.00 | 11.92 ± 0.00 | 26.70 ± 0.01 |
| parallel | 1 | 7.87 ± 0.00 | 11.44 ± 0.03 | 7.15 ± 0.24 | 12.87 ± 0.00 | 24.80 ± 0.01 |
| planar | 1 | 8.34 ± 0.24 | 11.92 ± 0.00 | 7.87 ± 0.24 | 12.87 ± 0.00 | 26.70 ± 0.95 |
| stationary | 1 | 7.63 ± 0.00 | 11.45 ± 0.03 | 5.72 ± 0.00 | — | — |
| inside | 1 | 9.75 ± 0.45 | 12.87 ± 0.95 | 8.58 ± 0.71 | 14.29 ± 1.42 | 26.70 ± 1.06 |
| boundary | 1 | 9.61 ± 0.17 | 14.78 ± 0.94 | 10.47 ± 0.55 | 15.26 ± 0.64 | 27.43 ± 0.95 |
| tangent | 1 | 8.34 ± 0.24 | 11.92 ± 0.47 | 7.63 ± 0.48 | 13.35 ± 0.48 | 25.75 ± 0.95 |
| thin | 1 | 7.87 ± 0.23 | 11.92 ± 0.01 | 7.39 ± 0.24 | 12.88 ± 0.01 | 24.80 ± 0.95 |
| subnormal | 1 | 8.58 ± 0.24 | 11.92 ± 0.48 | 7.87 ± 0.48 | 13.83 ± 0.48 | 26.70 ± 0.96 |
| subnormal_offset | 1 | 8.11 ± 0.00 | 11.92 ± 0.47 | 7.16 ± 0.23 | 13.35 ± 0.48 | 24.80 ± 0.01 |
| subnormal_3d | 1 | 10.48 ± 0.24 | 14.72 ± 0.89 | 9.50 ± 0.51 | 14.78 ± 0.48 | 27.66 ± 0.95 |
| zero_lower | 1 | 10.03 ± 0.32 | 13.82 ± 0.47 | 6.90 ± 0.40 | 11.44 ± 0.92 | 26.32 ± 0.81 |
| subnormal_zero_lower | 1 | 10.02 ± 0.75 | 13.83 ± 0.53 | 9.30 ± 0.42 | 15.33 ± 0.55 | 29.55 ± 1.89 |
| corner | 1 | 10.01 ± 0.48 | 13.09 ± 0.73 | 9.30 ± 0.69 | 14.78 ± 1.32 | 27.66 ± 0.96 |
| edge | 1 | 8.11 ± 0.00 | 13.35 ± 0.48 | 8.58 ± 0.47 | 13.35 ± 0.47 | 25.74 ± 0.95 |
| point | 1 | 7.63 ± 0.00 | 11.92 ± 0.48 | 7.15 ± 0.24 | 13.35 ± 0.47 | 24.80 ± 0.04 |
| away | 1 | 9.74 ± 0.44 | 13.41 ± 0.41 | 7.87 ± 0.71 | 12.87 ± 0.51 | 25.09 ± 1.25 |
| miss | 32 | 8.35 ± 0.24 | 10.01 ± 0.00 | 4.29 ± 0.24 | 6.44 ± 0.47 | 20.03 ± 0.95 |
| mixed | 32 | 8.58 ± 0.24 | 10.01 ± 0.00 | 5.25 ± 0.24 | 7.87 ± 0.00 | 20.98 ± 0.00 |
| hit | 32 | 8.34 ± 0.00 | 10.01 ± 0.00 | 5.96 ± 0.24 | 9.06 ± 0.00 | 21.93 ± 0.01 |
| parallel | 32 | 5.72 ± 0.24 | 6.44 ± 0.24 | 3.82 ± 0.12 | 8.35 ± 0.25 | 20.03 ± 0.95 |
| planar | 32 | 7.63 ± 0.47 | 9.06 ± 0.47 | 5.01 ± 0.24 | 8.10 ± 0.25 | 20.98 ± 0.96 |
| stationary | 32 | 4.29 ± 0.00 | 5.96 ± 0.23 | 3.10 ± 0.12 | — | — |
| inside | 32 | 8.34 ± 0.00 | 10.01 ± 0.00 | 6.20 ± 0.24 | 9.06 ± 0.24 | 21.93 ± 0.95 |
| boundary | 32 | 8.58 ± 0.48 | 10.97 ± 0.00 | 6.44 ± 0.24 | 9.54 ± 0.48 | 21.94 ± 0.95 |
| tangent | 32 | 7.15 ± 0.00 | 10.49 ± 0.00 | 5.25 ± 0.24 | 10.01 ± 0.00 | 21.93 ± 0.03 |
| thin | 32 | 7.15 ± 0.00 | 10.49 ± 0.00 | 5.24 ± 0.24 | 10.01 ± 0.00 | 21.93 ± 0.95 |
| subnormal | 32 | 7.15 ± 0.00 | 10.49 ± 0.01 | 5.24 ± 0.00 | 10.01 ± 0.01 | 21.93 ± 0.95 |
| subnormal_offset | 32 | 7.39 ± 0.24 | 10.49 ± 0.01 | 5.48 ± 0.23 | 10.01 ± 0.48 | 21.94 ± 0.95 |
| subnormal_3d | 32 | 7.39 ± 0.01 | 10.01 ± 0.02 | 6.20 ± 0.00 | 10.01 ± 0.48 | 21.93 ± 0.00 |
| zero_lower | 32 | 9.77 ± 0.71 | 10.21 ± 0.20 | 4.65 ± 0.48 | 6.92 ± 0.48 | 20.98 ± 0.97 |
| subnormal_zero_lower | 32 | 7.63 ± 0.23 | 10.01 ± 0.01 | 6.20 ± 0.23 | 9.77 ± 0.01 | 21.93 ± 0.00 |
| corner | 32 | 7.63 ± 0.24 | 10.49 ± 0.48 | 6.67 ± 0.71 | 10.01 ± 0.47 | 22.89 ± 0.95 |
| edge | 32 | 7.15 ± 0.00 | 11.44 ± 0.47 | 6.20 ± 0.12 | 9.77 ± 0.24 | 21.93 ± 0.01 |
| point | 32 | 7.15 ± 0.00 | 10.49 ± 0.00 | 5.01 ± 0.00 | 9.54 ± 0.00 | 21.93 ± 0.95 |
| away | 32 | 7.39 ± 0.00 | 10.01 ± 0.00 | 5.24 ± 0.00 | 8.11 ± 0.00 | 20.02 ± 0.01 |
| miss | 4096 | 23.83 ± 0.87 | 10.01 ± 0.00 | 4.53 ± 0.19 | 21.02 ± 0.99 | 41.96 ± 1.69 |
| mixed | 4096 | 24.80 ± 0.00 | 12.87 ± 0.48 | 6.44 ± 0.48 | 21.94 ± 0.95 | 41.96 ± 0.00 |
| hit | 4096 | 24.79 ± 0.95 | 10.01 ± 0.00 | 5.96 ± 0.00 | 24.79 ± 0.95 | 49.59 ± 1.88 |
| parallel | 4096 | 11.44 ± 0.48 | 7.39 ± 0.48 | 5.48 ± 0.47 | 19.08 ± 0.48 | 34.34 ± 0.95 |
| planar | 4096 | 17.16 ± 0.48 | 10.97 ± 0.48 | 6.91 ± 0.48 | 22.88 ± 0.46 | 45.76 ± 1.88 |
| stationary | 4096 | 7.15 ± 0.00 | 6.20 ± 0.00 | 3.93 ± 0.24 | — | — |
| inside | 4096 | 24.79 ± 0.01 | 10.01 ± 0.01 | 5.96 ± 0.00 | 28.59 ± 0.02 | 47.68 ± 0.01 |
| boundary | 4096 | 20.02 ± 0.00 | 10.97 ± 0.00 | 5.96 ± 0.01 | 20.03 ± 0.95 | 40.06 ± 0.02 |
| tangent | 4096 | 6.91 ± 0.00 | 10.49 ± 0.00 | 4.89 ± 0.00 | 12.87 ± 0.00 | 57.22 ± 1.91 |
| thin | 4096 | 6.91 ± 0.00 | 10.49 ± 0.00 | 5.01 ± 0.00 | 11.92 ± 0.47 | 27.65 ± 0.00 |
| subnormal | 4096 | 6.91 ± 0.00 | 10.49 ± 0.00 | 5.01 ± 0.00 | 12.40 ± 0.00 | 25.75 ± 0.01 |
| subnormal_offset | 4096 | 6.91 ± 0.00 | 10.49 ± 0.01 | 5.01 ± 0.00 | 12.87 ± 0.00 | 26.70 ± 0.95 |
| subnormal_3d | 4096 | 7.39 ± 0.00 | 10.01 ± 0.00 | 5.96 ± 0.00 | 11.92 ± 0.03 | 24.80 ± 0.01 |
| zero_lower | 4096 | 23.84 ± 0.95 | 10.49 ± 0.00 | 4.53 ± 0.12 | 17.16 ± 0.96 | 41.84 ± 0.13 |
| subnormal_zero_lower | 4096 | 7.15 ± 0.00 | 9.89 ± 0.13 | 5.96 ± 0.00 | 11.92 ± 0.00 | 26.73 ± 0.55 |
| corner | 4096 | 7.15 ± 0.00 | 9.77 ± 0.00 | 5.96 ± 0.00 | 11.92 ± 0.00 | 25.75 ± 0.00 |
| edge | 4096 | 7.15 ± 0.00 | 10.97 ± 0.00 | 5.96 ± 0.24 | 12.40 ± 0.48 | 25.74 ± 0.95 |
| point | 4096 | 7.15 ± 0.24 | 10.49 ± 0.00 | 5.01 ± 0.24 | 12.40 ± 0.48 | 25.75 ± 0.01 |
| away | 4096 | 7.15 ± 0.00 | 10.01 ± 0.00 | 5.01 ± 0.00 | 10.49 ± 0.01 | 23.84 ± 0.00 |

The WASM timer quantizes single-query rows in steps of about 0.48 ns. In that run, boundary/1
(10.47 vs 9.61) and edge/1 (8.58 vs 8.11) trailed the original scalar kernel. A re-run of
both on the same artifact gave boundary/1 7.86 vs 8.34 and edge/1 8.11 vs 8.11 (three.js
12.39 and 12.87). Only the original scalar kernel comes that close, and it costs 3–5× more
on shuffled 4,096-query batches.

Rejected candidates, same arenas and fixtures (`research.rs`, `interval_wasm_research.rs`;
WASM ones run only when named in `RAY_ENGINES`):

| Candidate | Evidence / reason |
|---|---|
| Early rejection alone, old codegen (`interval_early{1,2,3}_wasm`) | miss/1 5.96 vs three.js 7.87, but hit/32 10.47 vs 9.06 and planar/32 10.96 vs 8.11: the spills dominated. |
| x/y axis pairs + z plane pair, WASM (`axis_pairs*_wasm`) | With the lean fixes, within one timer step of plane pairs (mixed/4,096 5.96 vs 6.44, parallel/4,096 6.44 vs 5.96). Plane pairs keep one kernel for native and WASM. |
| Flag-only result without early rejection, native (`lean64`) | mixed/4,096 9.30–9.35 vs previous 6.07–6.34: the hit branch mispredicts. |
| Select an `Option<u64>` of both endpoint bits, native (`lean_pair*64`) | LLVM folds it back into the same branches: identical machine code to `then_some`. A `None` leaves the payload unwritten, so a branch-free store needs memory. |
| Whole-Option select with the running zero-axis path, with or without early rejection (`lean_select*64`, `lean_hybrid64`) | mixed/32 6.50–6.81 vs Bevy 6.20–6.54 (likely the store-forwarding stall); early rejection with it: mixed/4,096 7.20. |
| Lean kernel retrying through `previous::ray` (`lean_pair_early64`) | mixed/4,096 6.79–7.07 vs landed 5.62. Its main structural difference is the fallback's `Option` return merging into the hot result. |
| Mask-dispatched zero-axis specializations (`zero_axes64`) | parallel/32 7.25 vs 6.14: dispatch and array setup cost more than the reductions saved. |

Validation: 131 math/kernel tests, including the new early-rejection/NaN regressions; the
native arena's 400,000 full-exponent cases with all zero-axis masks (production, frozen
previous and every candidate against the original scalar intervals); 401,800 WASM checks
against the independent JavaScript f64 oracle for production and each WASM candidate.
Every timing fixture's hit decisions and endpoints match on both targets before timing.
`guards.json` is unchanged: this standalone arena is not a scoreboard case.

Reproduce (from `bench/`; WASM build and JS command as above):

```sh
RAY_ENGINES=scalar_original,interval_previous,integra,bevy64_interval RAY_SIZES=1,32,4096 cargo run --release --bin ray_interval -- /tmp/ray-final-fixture.json > /tmp/ray-final-native.csv
RAY_ENGINES=three,playcanvas,scalar_original_wasm,interval_previous_wasm,integra_wasm node js/ray_interval.mjs /tmp/ray-final-fixture.json /work/refs/three.js /work/refs/engine /tmp/ray-interval.wasm > /tmp/ray-final-web.jsonl
```

## Ray interval: re-audit (rug-pzd4, 2026-11-24)

The lean kernel's claims hold. Natively, `Aabb::ray` leads the original scalar kernel, the
frozen previous production and the Bevy f64 interval on all 57 rows. In WASM, it leads three.js and
PlayCanvas on all 54 rows they can run (stationary rays are outside their contract). It
beats the frozen previous production on all 57 WASM rows. It ties the scalar original on
edge/1 at one timer step, as in the earlier run. The arenas still check every timing
fixture's hit decisions and endpoints against the frozen kernels before timing, and 551,807
WASM checks against the JavaScript f64 oracle.

What the audit adds:

- **The Bevy column is a port, not Bevy's API.** "Bevy f64 interval" is Bevy's
  sign-selected slab kernel at integra's contract: f64 subtraction and division, both
  endpoints, zero axes and exceptional inputs. Bevy has no interval API. Its closest API,
  `RayCast3d::aabb_intersection_at`, returns only the f32 entry, through one reciprocal and
  with no guard. That cheaper contract runs at 2.2–2.5 ns. It is ahead of the exact interval
  on all 39 ordinary rows it can run. On the 12 subnormal rows it takes about 60 ns, against
  3.3–4.9 ns for the interval. The
  like-for-like comparison for an entry-only result was `Aabb::ray_entry`, removed the same
  day for having no caller
  ([ray-entry-below-the-bar.md](ray-entry-below-the-bar.md#removed-for-having-no-caller-rug-pzd4-2026-11-24)).
  The gap is the contract: an f64 division per plane pair (about 13–15 cycles of latency)
  against an f32 reciprocal and products.
- **This is the API that callers use.** `HullIndex`'s exact leaf test (`Segment::crosses`),
  `render::bake`, `Solids` casts, aiming and interaction, climbing (`cling`) and scenery
  repair all call the exact interval (`Aabb::ray`, `Hull::ray` or
  `integra_math::ray::intersect`). Several use only the entry, for example
  `aiming/interact.rs`, `world/solids.rs:448`, `render/src/bake.rs` and
  `scenery/repair.rs`. Those callers chose the exact contract and are game code outside
  this slice.
- No candidate beyond those already rejected above beat the lean kernel at this contract.

2026-11-24, Core Ultra 9 275HX, Rust 1.100.0 release arena (thin LTO, one codegen unit),
15 interleaved thread-CPU samples per row, setup and both interval outputs timed. Native
ran under `quiet --pin 2` on cores 13 and 15; before it started, 0.4 of 16 cores were busy
(load 0.8), and the rest of the machine kept 0.6 cores busy while it ran. Medians ± MAD in
ns/query.

| Workload | Queries | Scalar original | Previous production | Integra | Bevy f64 interval | Bevy f32 entry (raw API) |
|---|---:|---:|---:|---:|---:|---:|
| miss | 1 | 6.973 ± 0.061 | 6.711 ± 0.134 | 3.368 ± 0.050 | 7.096 ± 0.111 | 2.456 ± 0.031 |
| mixed | 1 | 7.447 ± 0.064 | 6.819 ± 0.106 | 4.853 ± 0.035 | 7.009 ± 0.070 | 2.467 ± 0.032 |
| hit | 1 | 7.389 ± 0.092 | 6.633 ± 0.093 | 4.899 ± 0.073 | 7.009 ± 0.122 | 2.460 ± 0.047 |
| parallel | 1 | 7.152 ± 0.096 | 7.075 ± 0.114 | 3.459 ± 0.053 | 7.584 ± 0.086 | 2.433 ± 0.054 |
| planar | 1 | 7.202 ± 0.118 | 7.188 ± 0.134 | 5.341 ± 0.081 | 7.591 ± 0.117 | 2.434 ± 0.063 |
| stationary | 1 | 7.068 ± 0.096 | 6.787 ± 0.166 | 2.946 ± 0.074 | 7.245 ± 0.176 | — |
| inside | 1 | 7.329 ± 0.090 | 6.666 ± 0.168 | 4.924 ± 0.136 | 7.147 ± 0.098 | 2.426 ± 0.075 |
| boundary | 1 | 7.159 ± 0.165 | 7.162 ± 0.103 | 5.248 ± 0.095 | 7.440 ± 0.079 | 2.438 ± 0.063 |
| tangent | 1 | 7.062 ± 0.126 | 7.218 ± 0.042 | 3.502 ± 0.054 | 7.539 ± 0.043 | 2.415 ± 0.054 |
| thin | 1 | 7.180 ± 0.074 | 7.191 ± 0.075 | 3.523 ± 0.053 | 7.789 ± 0.056 | 2.399 ± 0.055 |
| subnormal | 1 | 7.051 ± 0.083 | 7.079 ± 0.151 | 3.478 ± 0.032 | 7.663 ± 0.117 | 60.281 ± 0.930 |
| subnormal_offset | 1 | 7.042 ± 0.162 | 7.045 ± 0.109 | 3.483 ± 0.049 | 7.813 ± 0.081 | 59.700 ± 1.330 |
| subnormal_3d | 1 | 7.157 ± 0.095 | 6.664 ± 0.064 | 4.833 ± 0.045 | 7.160 ± 0.140 | 60.993 ± 0.436 |
| zero_lower | 1 | 6.852 ± 0.047 | 6.714 ± 0.047 | 3.356 ± 0.113 | 7.375 ± 0.077 | 2.429 ± 0.052 |
| subnormal_zero_lower | 1 | 7.238 ± 0.163 | 6.777 ± 0.102 | 4.852 ± 0.061 | 6.969 ± 0.151 | 60.313 ± 0.810 |
| corner | 1 | 7.352 ± 0.101 | 6.717 ± 0.072 | 4.888 ± 0.154 | 7.040 ± 0.101 | 2.409 ± 0.020 |
| edge | 1 | 7.058 ± 0.132 | 7.285 ± 0.109 | 4.992 ± 0.151 | 7.767 ± 0.150 | 2.459 ± 0.068 |
| point | 1 | 6.956 ± 0.105 | 7.198 ± 0.124 | 3.514 ± 0.073 | 7.797 ± 0.059 | — |
| away | 1 | 6.779 ± 0.109 | 6.686 ± 0.154 | 4.245 ± 0.076 | 7.376 ± 0.046 | 2.457 ± 0.050 |
| miss | 32 | 6.063 ± 0.128 | 5.911 ± 0.128 | 3.205 ± 0.054 | 6.442 ± 0.127 | 2.237 ± 0.033 |
| mixed | 32 | 6.268 ± 0.133 | 6.513 ± 0.052 | 3.637 ± 0.103 | 6.483 ± 0.109 | 2.253 ± 0.049 |
| hit | 32 | 6.616 ± 0.121 | 5.970 ± 0.060 | 4.402 ± 0.085 | 6.309 ± 0.082 | 2.272 ± 0.029 |
| parallel | 32 | 5.492 ± 0.138 | 5.837 ± 0.118 | 2.788 ± 0.043 | 5.787 ± 0.169 | 2.272 ± 0.067 |
| planar | 32 | 5.890 ± 0.113 | 6.604 ± 0.142 | 4.101 ± 0.134 | 6.153 ± 0.174 | 2.221 ± 0.031 |
| stationary | 32 | 5.313 ± 0.076 | 5.714 ± 0.188 | 1.828 ± 0.023 | 5.582 ± 0.050 | — |
| inside | 32 | 6.449 ± 0.154 | 6.024 ± 0.095 | 4.453 ± 0.060 | 6.161 ± 0.090 | 2.242 ± 0.019 |
| boundary | 32 | 6.239 ± 0.099 | 6.454 ± 0.138 | 4.719 ± 0.044 | 6.652 ± 0.081 | 2.250 ± 0.048 |
| tangent | 32 | 6.427 ± 0.141 | 6.327 ± 0.123 | 3.415 ± 0.029 | 6.659 ± 0.091 | 2.214 ± 0.039 |
| thin | 32 | 6.306 ± 0.082 | 6.280 ± 0.131 | 3.327 ± 0.054 | 6.639 ± 0.164 | 2.246 ± 0.038 |
| subnormal | 32 | 6.365 ± 0.102 | 6.287 ± 0.016 | 3.407 ± 0.078 | 6.622 ± 0.124 | 59.729 ± 1.555 |
| subnormal_offset | 32 | 6.325 ± 0.122 | 6.375 ± 0.146 | 3.348 ± 0.067 | 6.619 ± 0.123 | 59.645 ± 0.679 |
| subnormal_3d | 32 | 6.452 ± 0.138 | 5.856 ± 0.089 | 4.515 ± 0.071 | 6.237 ± 0.150 | 59.731 ± 0.923 |
| zero_lower | 32 | 6.217 ± 0.047 | 5.934 ± 0.107 | 3.002 ± 0.108 | 6.474 ± 0.151 | 2.230 ± 0.025 |
| subnormal_zero_lower | 32 | 6.558 ± 0.106 | 6.014 ± 0.103 | 4.473 ± 0.092 | 6.269 ± 0.179 | 59.615 ± 0.817 |
| corner | 32 | 6.437 ± 0.044 | 5.941 ± 0.090 | 4.427 ± 0.058 | 6.306 ± 0.067 | 2.250 ± 0.050 |
| edge | 32 | 6.248 ± 0.127 | 6.470 ± 0.154 | 4.659 ± 0.069 | 6.704 ± 0.152 | 2.230 ± 0.035 |
| point | 32 | 6.273 ± 0.197 | 6.168 ± 0.060 | 3.409 ± 0.069 | 6.605 ± 0.098 | — |
| away | 32 | 6.071 ± 0.043 | 5.895 ± 0.128 | 3.982 ± 0.040 | 6.448 ± 0.130 | 2.246 ± 0.028 |
| miss | 4,096 | 5.934 ± 0.050 | 5.943 ± 0.158 | 3.406 ± 0.094 | 7.574 ± 0.097 | 2.255 ± 0.037 |
| mixed | 4,096 | 7.988 ± 0.186 | 5.917 ± 0.160 | 5.556 ± 0.392 | 11.011 ± 0.260 | 2.250 ± 0.022 |
| hit | 4,096 | 6.577 ± 0.073 | 5.976 ± 0.138 | 4.474 ± 0.071 | 7.575 ± 0.281 | 2.245 ± 0.036 |
| parallel | 4,096 | 6.042 ± 0.147 | 6.192 ± 0.145 | 3.272 ± 0.094 | 6.694 ± 0.336 | 2.220 ± 0.037 |
| planar | 4,096 | 7.261 ± 0.417 | 6.958 ± 0.194 | 5.360 ± 0.564 | 8.274 ± 0.437 | 2.293 ± 0.033 |
| stationary | 4,096 | 5.424 ± 0.153 | 5.762 ± 0.077 | 1.977 ± 0.036 | 5.697 ± 0.174 | — |
| inside | 4,096 | 6.553 ± 0.108 | 5.984 ± 0.089 | 4.380 ± 0.072 | 7.641 ± 0.366 | 2.262 ± 0.050 |
| boundary | 4,096 | 6.366 ± 0.050 | 6.386 ± 0.083 | 4.707 ± 0.112 | 6.867 ± 0.070 | 2.243 ± 0.038 |
| tangent | 4,096 | 6.318 ± 0.124 | 6.382 ± 0.057 | 3.285 ± 0.029 | 6.584 ± 0.132 | 2.271 ± 0.035 |
| thin | 4,096 | 6.302 ± 0.095 | 6.402 ± 0.106 | 3.331 ± 0.091 | 6.633 ± 0.132 | 2.254 ± 0.035 |
| subnormal | 4,096 | 6.246 ± 0.114 | 6.266 ± 0.143 | 3.300 ± 0.070 | 6.586 ± 0.104 | 60.554 ± 0.658 |
| subnormal_offset | 4,096 | 6.115 ± 0.079 | 6.406 ± 0.201 | 3.322 ± 0.110 | 6.718 ± 0.094 | 60.443 ± 1.051 |
| subnormal_3d | 4,096 | 6.388 ± 0.123 | 5.960 ± 0.099 | 4.401 ± 0.112 | 6.383 ± 0.181 | 60.323 ± 0.915 |
| zero_lower | 4,096 | 6.540 ± 0.127 | 5.908 ± 0.049 | 3.693 ± 0.142 | 10.004 ± 0.330 | 2.252 ± 0.021 |
| subnormal_zero_lower | 4,096 | 6.422 ± 0.092 | 5.969 ± 0.091 | 4.371 ± 0.046 | 6.316 ± 0.105 | 59.227 ± 0.925 |
| corner | 4,096 | 6.488 ± 0.102 | 5.923 ± 0.128 | 4.406 ± 0.068 | 6.315 ± 0.069 | 2.245 ± 0.031 |
| edge | 4,096 | 6.274 ± 0.104 | 6.451 ± 0.093 | 4.565 ± 0.044 | 6.712 ± 0.099 | 2.254 ± 0.026 |
| point | 4,096 | 6.213 ± 0.113 | 6.449 ± 0.115 | 3.355 ± 0.071 | 6.720 ± 0.086 | — |
| away | 4,096 | 6.024 ± 0.126 | 5.905 ± 0.165 | 3.851 ± 0.044 | 6.562 ± 0.085 | 2.250 ± 0.036 |

WASM SIMD128 in Node 24.22.1/V8, three.js `b529cbbda2`, PlayCanvas `9b2191916`, under
`quiet --pin 2` on cores 14 and 15. Before it started, 1.0 of 16 cores were busy (load 2.1),
and the rest of the machine kept 0.7 cores busy while it ran. The WASM timer moves in steps
of about 0.24–0.48 ns.

| Workload | Queries | Scalar original | Previous production | Integra | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| miss | 1 | 8.821 ± 0.001 | 12.397 ± 0.002 | 5.483 ± 0.001 | 7.390 ± 0.001 | 21.903 ± 0.032 |
| mixed | 1 | 9.058 ± 0.003 | 12.395 ± 0.006 | 7.867 ± 0.001 | 11.920 ± 0.002 | 25.747 ± 0.003 |
| hit | 1 | 8.821 ± 0.002 | 12.396 ± 0.003 | 7.867 ± 0.008 | 11.921 ± 0.001 | 25.746 ± 0.003 |
| parallel | 1 | 7.868 ± 0.001 | 11.921 ± 0.002 | 7.152 ± 0.001 | 12.874 ± 0.002 | 24.796 ± 0.003 |
| planar | 1 | 8.344 ± 0.000 | 12.395 ± 0.004 | 7.869 ± 0.004 | 13.350 ± 0.002 | 24.795 ± 0.003 |
| stationary | 1 | 7.628 ± 0.001 | 11.919 ± 0.002 | 5.959 ± 0.006 | — | — |
| inside | 1 | 9.058 ± 0.235 | 12.393 ± 0.019 | 7.629 ± 0.002 | 12.398 ± 0.014 | 24.795 ± 0.007 |
| boundary | 1 | 8.344 ± 0.237 | 12.396 ± 0.002 | 7.868 ± 0.001 | 12.871 ± 0.003 | 24.793 ± 0.002 |
| tangent | 1 | 7.876 ± 0.009 | 11.917 ± 0.031 | 7.151 ± 0.001 | 12.872 ± 0.001 | 24.791 ± 0.004 |
| thin | 1 | 7.867 ± 0.237 | 11.921 ± 0.004 | 7.153 ± 0.002 | 12.871 ± 0.004 | 24.796 ± 0.003 |
| subnormal | 1 | 7.868 ± 0.001 | 11.919 ± 0.003 | 7.152 ± 0.001 | 12.874 ± 0.002 | 24.796 ± 0.005 |
| subnormal_offset | 1 | 7.868 ± 0.003 | 11.445 ± 0.002 | 7.152 ± 0.001 | 12.872 ± 0.004 | 24.793 ± 0.006 |
| subnormal_3d | 1 | 8.821 ± 0.001 | 12.396 ± 0.004 | 7.629 ± 0.003 | 12.874 ± 0.002 | 25.744 ± 0.005 |
| zero_lower | 1 | 8.583 ± 0.001 | 12.398 ± 0.003 | 5.483 ± 0.001 | 9.536 ± 0.001 | 21.937 ± 0.008 |
| subnormal_zero_lower | 1 | 8.821 ± 0.001 | 12.397 ± 0.004 | 7.629 ± 0.002 | 12.874 ± 0.002 | 25.743 ± 0.008 |
| corner | 1 | 8.822 ± 0.101 | 12.398 ± 0.001 | 7.634 ± 0.074 | 12.874 ± 0.004 | 25.748 ± 0.951 |
| edge | 1 | 8.106 ± 0.001 | 12.871 ± 0.003 | 8.106 ± 0.001 | 12.872 ± 0.002 | 25.744 ± 0.008 |
| point | 1 | 7.630 ± 0.015 | 11.917 ± 0.005 | 7.152 ± 0.238 | 12.874 ± 0.003 | 24.791 ± 0.003 |
| away | 1 | 8.820 ± 0.002 | 12.397 ± 0.002 | 6.437 ± 0.001 | 11.439 ± 0.004 | 22.887 ± 0.003 |
| miss | 32 | 8.329 ± 0.016 | 10.015 ± 0.003 | 4.289 ± 0.003 | 6.213 ± 0.016 | 20.028 ± 0.006 |
| mixed | 32 | 8.582 ± 0.002 | 10.014 ± 0.002 | 5.007 ± 0.237 | 7.628 ± 0.002 | 20.975 ± 0.006 |
| hit | 32 | 8.582 ± 0.001 | 10.014 ± 0.002 | 6.198 ± 0.001 | 9.059 ± 0.001 | 23.839 ± 0.003 |
| parallel | 32 | 5.721 ± 0.001 | 6.437 ± 0.001 | 3.931 ± 0.005 | 8.344 ± 0.000 | 21.931 ± 0.005 |
| planar | 32 | 7.390 ± 0.001 | 8.821 ± 0.003 | 5.006 ± 0.001 | 8.105 ± 0.001 | 20.979 ± 0.002 |
| stationary | 32 | 4.410 ± 0.000 | 6.199 ± 0.001 | 2.980 ± 0.001 | — | — |
| inside | 32 | 8.345 ± 0.003 | 10.013 ± 0.476 | 6.198 ± 0.002 | 9.059 ± 0.001 | 22.888 ± 0.004 |
| boundary | 32 | 8.582 ± 0.001 | 11.441 ± 0.003 | 6.198 ± 0.001 | 9.060 ± 0.004 | 22.888 ± 0.002 |
| tangent | 32 | 7.153 ± 0.007 | 10.946 ± 0.022 | 5.244 ± 0.001 | 10.014 ± 0.003 | 22.890 ± 0.005 |
| thin | 32 | 7.152 ± 0.001 | 10.508 ± 0.019 | 5.245 ± 0.000 | 10.012 ± 0.002 | 23.840 ± 0.002 |
| subnormal | 32 | 7.387 ± 0.004 | 10.963 ± 0.473 | 5.244 ± 0.001 | 10.013 ± 0.001 | 25.740 ± 0.009 |
| subnormal_offset | 32 | 7.153 ± 0.001 | 10.966 ± 0.004 | 5.245 ± 0.001 | 9.972 ± 0.196 | 21.932 ± 0.003 |
| subnormal_3d | 32 | 7.628 ± 0.001 | 10.013 ± 0.006 | 6.199 ± 0.001 | 10.013 ± 0.003 | 22.886 ± 0.002 |
| zero_lower | 32 | 8.582 ± 0.001 | 10.489 ± 0.004 | 4.291 ± 0.114 | 6.437 ± 0.002 | 22.881 ± 0.024 |
| subnormal_zero_lower | 32 | 7.628 ± 0.001 | 10.013 ± 0.002 | 6.198 ± 0.001 | 10.011 ± 0.004 | 22.878 ± 0.009 |
| corner | 32 | 7.629 ± 0.001 | 10.013 ± 0.002 | 6.199 ± 0.001 | 10.011 ± 0.004 | 22.887 ± 0.006 |
| edge | 32 | 7.391 ± 0.001 | 11.443 ± 0.002 | 6.198 ± 0.001 | 10.013 ± 0.001 | 21.932 ± 0.003 |
| point | 32 | 7.152 ± 0.002 | 10.966 ± 0.002 | 5.245 ± 0.000 | 9.776 ± 0.007 | 21.932 ± 0.001 |
| away | 32 | 7.390 ± 0.000 | 10.489 ± 0.002 | 5.245 ± 0.000 | 7.866 ± 0.002 | 20.027 ± 0.006 |
| miss | 4,096 | 22.888 ± 0.008 | 10.469 ± 0.022 | 4.291 ± 0.119 | 19.068 ± 0.941 | 40.048 ± 0.010 |
| mixed | 4,096 | 26.699 ± 0.947 | 12.875 ± 0.478 | 6.198 ± 0.239 | 23.840 ± 0.952 | 43.865 ± 1.900 |
| hit | 4,096 | 26.613 ± 0.087 | 10.014 ± 0.003 | 6.198 ± 0.001 | 26.699 ± 0.945 | 47.684 ± 0.011 |
| parallel | 4,096 | 11.919 ± 0.004 | 7.153 ± 0.236 | 5.245 ± 0.477 | 17.160 ± 0.474 | 34.333 ± 0.947 |
| planar | 4,096 | 18.115 ± 0.472 | 12.395 ± 0.005 | 8.345 ± 0.952 | 21.934 ± 0.952 | 45.777 ± 1.906 |
| stationary | 4,096 | 7.152 ± 0.001 | 6.434 ± 0.018 | 3.579 ± 0.116 | — | — |
| inside | 4,096 | 25.749 ± 0.027 | 10.013 ± 0.001 | 6.198 ± 0.001 | 28.607 ± 0.011 | 45.776 ± 0.050 |
| boundary | 4,096 | 19.549 ± 0.475 | 11.438 ± 0.023 | 5.961 ± 0.004 | 20.979 ± 0.010 | 41.961 ± 0.009 |
| tangent | 4,096 | 7.151 ± 0.001 | 10.491 ± 0.005 | 5.006 ± 0.001 | 11.920 ± 0.001 | 41.962 ± 1.908 |
| thin | 4,096 | 7.151 ± 0.002 | 10.961 ± 0.008 | 5.007 ± 0.007 | 12.397 ± 0.002 | 27.652 ± 0.006 |
| subnormal | 4,096 | 7.152 ± 0.002 | 10.491 ± 0.006 | 5.007 ± 0.002 | 13.350 ± 0.002 | 29.561 ± 0.952 |
| subnormal_offset | 4,096 | 7.151 ± 0.001 | 10.515 ± 0.033 | 5.007 ± 0.001 | 11.920 ± 0.003 | 26.699 ± 0.010 |
| subnormal_3d | 4,096 | 7.391 ± 0.003 | 10.013 ± 0.002 | 6.198 ± 0.001 | 11.444 ± 0.002 | 25.747 ± 0.004 |
| zero_lower | 4,096 | 24.797 ± 0.013 | 10.967 ± 0.002 | 4.530 ± 0.003 | 17.162 ± 0.476 | 43.869 ± 0.015 |
| subnormal_zero_lower | 4,096 | 7.391 ± 0.002 | 10.013 ± 0.002 | 6.198 ± 0.000 | 11.921 ± 0.003 | 32.416 ± 0.097 |
| corner | 4,096 | 7.390 ± 0.001 | 10.014 ± 0.019 | 6.199 ± 0.001 | 12.396 ± 0.014 | 29.563 ± 0.003 |
| edge | 4,096 | 7.153 ± 0.002 | 11.441 ± 0.003 | 5.961 ± 0.001 | 12.397 ± 0.004 | 30.504 ± 0.072 |
| point | 4,096 | 7.152 ± 0.001 | 10.490 ± 0.002 | 5.007 ± 0.002 | 12.392 ± 0.021 | 27.650 ± 0.947 |
| away | 4,096 | 7.386 ± 0.006 | 10.014 ± 0.002 | 5.245 ± 0.001 | 10.491 ± 0.004 | 25.750 ± 0.004 |

Reproduce from `bench/` with the commands under *Ray interval: lean kernel*, adding
`bevy_f32_entry` to the native `RAY_ENGINES`.
