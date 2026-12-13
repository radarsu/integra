# Ray entry

Write-ups of `Aabb::ray_entry`, the single-precision nearest forward entry: misses, boundaries and subnormal arithmetic.

> **Removed 2026-11-24 (rug-pzd4): `Aabb::ray_entry` and `integra_math::ray::entry` no longer
> exist.** Nothing in `crates/` or `games/` called them; their only users were their own tests
> and the `ray_interval` bench. Under the workspace's no-legacy rule, an unused API is deleted
> rather than kept below the bar. Every caller that casts against a box uses the exact
> interval (`Aabb::ray`, `Hull::ray`) or the BVH's conservative node test (`slabs.rs`), and
> the entry-only callers chose the exact contract. The `ray_interval` bench keeps the
> intervals and Bevy's f32 entry as the cheaper reference, checked against the frozen entry in
> `ray_interval/entry_previous.rs`. The research below stays as the record for anyone who
> brings an f32 entry back. Its code and commands are in history:
> `git log -1 --diff-filter=D -- integra/crates/math/src/ray/entry.rs` names the commit that
> removed it, and that commit's parent has the API, the candidates and the bench engines
> these sections time.

## Single-precision forward entry and misses (hazel-s3hh)

`Aabb::ray_entry` now supports the cheaper, legitimate f32 use case: the nearest forward ray
parameter, clamped to zero for an inside origin. Directions need not be normalized. It clips
three axes in four f32 SIMD lanes, using one packed reciprocal and two packed multiplies.
The fourth lane repeats z, avoiding constant-lane insertion; rare retry calls receive the
packed inputs, keeping temporary-array stores off the ordinary path. Native and WASM use
identical f32 operations; other targets have a scalar implementation.

This is an explicit numerical choice. f32 rounding, including underflow, can change grazing
hit decisions and endpoint bits. Existing collision and visibility callers retain the precise
`Aabb::ray` interval API. The new entry API retries in f64 for NaN intermediate results and
active-axis infinities, including coordinate-subtraction overflow and overflowing reciprocals.
It therefore rejects the disjoint-large-slabs false hit reported by Bevy's shipped f32 API.
Signed-zero boundaries, parallel rays, stationary points and NaN origins/directions are checked.
Bounds must be ordered.

2026-11-11, same Core Ultra 9 275HX and Node 24.22.1/V8 as above. Median ± MAD in ns/query,
15 interleaved samples, at least 20 ms native and 80 ms WASM thread CPU per sample. Native
measurements use the shipping thin-LTO release build and public `Aabb` methods. The two native
entry APIs now write `Option<f32>` directly; interval APIs still write `Option<(f32, f32)>`.
This removes the old adapter's fabricated `(entry, entry)` result and compares the actual
entry operation and return type. Native entry numbers supersede the earlier adapter column.
Setup is paid for every query. WASM writes the returned entry in both output slots, retaining
its existing buffer layout. The final WASM artifact's executable sections match the timed
artifact; only its producer metadata changed.

Native results (the stationary API is outside Bevy's direction contract):

| Workload | Queries | Integra precise interval | Integra f32 entry | Bevy f32 entry |
|---|---:|---:|---:|---:|
| miss | 1 | 8.16 ± 0.13 | 4.09 ± 0.47 | 3.76 ± 0.12 |
| mixed | 1 | 7.01 ± 0.14 | 3.02 ± 0.16 | 2.54 ± 0.07 |
| hit | 1 | 6.98 ± 0.15 | 2.85 ± 0.07 | 2.51 ± 0.11 |
| parallel | 1 | 7.66 ± 0.53 | 3.07 ± 0.31 | 2.62 ± 0.14 |
| planar | 1 | 7.35 ± 0.23 | 2.89 ± 0.08 | 2.54 ± 0.10 |
| stationary | 1 | 7.03 ± 0.18 | 2.94 ± 0.16 | — |
| miss | 32 | 6.05 ± 0.14 | 2.30 ± 0.21 | 2.60 ± 0.20 |
| mixed | 32 | 6.45 ± 0.22 | 2.11 ± 0.10 | 2.48 ± 0.21 |
| hit | 32 | 6.83 ± 0.29 | 2.62 ± 0.48 | 3.06 ± 0.39 |
| parallel | 32 | 6.29 ± 0.18 | 3.39 ± 0.22 | 3.19 ± 0.15 |
| planar | 32 | 7.46 ± 0.16 | 2.76 ± 0.27 | 3.00 ± 0.17 |
| stationary | 32 | 5.72 ± 0.29 | 2.83 ± 0.51 | — |
| miss | 4096 | 6.20 ± 0.21 | 2.65 ± 0.23 | 2.55 ± 0.08 |
| mixed | 4096 | 6.26 ± 0.26 | 2.44 ± 0.19 | 2.48 ± 0.10 |
| hit | 4096 | 6.95 ± 0.22 | 2.77 ± 0.32 | 2.64 ± 0.31 |
| parallel | 4096 | 7.27 ± 0.19 | 2.51 ± 0.20 | 2.62 ± 0.20 |
| planar | 4096 | 8.10 ± 0.33 | 3.05 ± 0.47 | 2.90 ± 0.54 |
| stationary | 4096 | 5.69 ± 0.20 | 3.28 ± 0.22 | — |

Browser results against both actual JavaScript APIs. three.js is the faster external engine
on every comparable fixture; the new f32 entry path is faster on all 15 of those fixtures,
including the formerly losing one-query and 32-query misses.

| Workload | Queries | Integra precise interval | Integra f32 entry | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| miss | 1 | 12.40 ± 0.00 | 5.01 ± 0.01 | 7.63 ± 0.00 | 21.93 ± 0.00 |
| mixed | 1 | 12.40 ± 0.02 | 5.01 ± 0.00 | 11.92 ± 0.01 | 25.75 ± 0.00 |
| hit | 1 | 12.40 ± 0.00 | 5.01 ± 0.01 | 11.92 ± 0.02 | 24.80 ± 0.01 |
| parallel | 1 | 12.87 ± 0.48 | 5.48 ± 0.24 | 13.83 ± 0.48 | 25.75 ± 0.92 |
| planar | 1 | 13.83 ± 0.48 | 5.96 ± 0.24 | 14.78 ± 0.47 | 27.61 ± 0.91 |
| stationary | 1 | 11.44 ± 0.00 | 5.48 ± 0.24 | — | — |
| miss | 32 | 10.97 ± 0.02 | 3.58 ± 0.11 | 6.91 ± 0.24 | 21.93 ± 0.94 |
| mixed | 32 | 10.97 ± 0.04 | 3.46 ± 0.00 | 8.58 ± 0.24 | 23.84 ± 0.95 |
| hit | 32 | 11.55 ± 0.37 | 4.40 ± 0.49 | 10.95 ± 0.41 | 29.49 ± 2.83 |
| parallel | 32 | 8.11 ± 0.48 | 4.07 ± 0.37 | 11.57 ± 1.08 | 29.56 ± 2.71 |
| planar | 32 | 10.49 ± 0.48 | 3.93 ± 0.12 | 9.54 ± 0.48 | 24.79 ± 0.95 |
| stationary | 32 | 7.24 ± 0.57 | 4.17 ± 0.64 | — | — |
| miss | 4096 | 10.49 ± 0.24 | 4.05 ± 0.48 | 23.70 ± 1.75 | 45.73 ± 3.44 |
| mixed | 4096 | 13.83 ± 0.47 | 5.25 ± 0.24 | 31.47 ± 0.01 | 47.68 ± 1.89 |
| hit | 4096 | 10.97 ± 0.48 | 4.29 ± 0.46 | 32.43 ± 2.41 | 57.55 ± 5.06 |
| parallel | 4096 | 9.29 ± 0.71 | 6.43 ± 0.60 | 25.21 ± 2.32 | 57.00 ± 4.81 |
| planar | 4096 | 14.30 ± 0.53 | 5.72 ± 0.47 | 25.75 ± 1.91 | 53.75 ± 4.16 |
| stationary | 4096 | 6.68 ± 0.24 | 4.41 ± 0.12 | — | — |

An unconditional early rejection after two exact slabs was also tested. It helped coherent
miss batches but regressed shuffled mixed batches (probe mixed/4,096: 12.48 ± 2.49 vs the
unmodified precise path's 8.53 ± 0.39 ns). The extra branch is not retained. Misses benefit
from the new vectorized f32 entry path without introducing that branch into the precise API.
The original precise API's small coherent WASM deficit remains a separate item below.

Validation: 19 focused math/kernel tests, including 100,000 ordinary/full-exponent f32-oracle
cases with all signed-zero masks; the native arena's existing 400,000 precise-interval cases;
401,802 independent JavaScript oracle cases for each of the precise and entry APIs on both
SIMD and scalar WASM. The entry oracle rounds every f32 operation independently and models
f64 retry; it does not require f32 endpoints to equal precise endpoints. Every timing fixture
also checks hit agreement and entry error. Formatting and diff checks pass. No scoreboard
guard floor changes: this standalone arena remains outside `guards.json`.

Reproduce the native comparison with
`RAY_ENGINES=scalar_original,bevy_f32_entry,integra,integra_f32_entry cargo run --release --manifest-path bench/Cargo.toml --bin ray_interval`.
The WASM build and JS command above now include `integra_f32_entry_wasm` and its oracle checks.

## Ray entry: boundaries and subnormal arithmetic (piano-6q8w)

**The overall bar remains open.** Native losses are listed below; this is a partial
optimization, not a claim that every metric beats the best engine. These tables supersede
the entry numbers above and include the formerly unmeasured exceptional distributions.

Research: [Barnes' inclusive slab analysis](https://tavianator.com/2022/ray_box_boundary.html),
[Friederichs et al., Axis-Normalized Ray-Box Intersection (2025)](https://doi.org/10.1111/cgf.70041),
and [Ize's robust traversal FMA correction](https://www.sci.utah.edu/~thiago/papers/robustBVH-correction-draft.pdf).
Normalization needs per-query setup and reconstruction and changes rounding; FMA reassociation
cannot replace the established subtraction/reciprocal/product contract. The retained method
keeps those operations and optimizes their exceptional and subnormal cases instead.

- Native and SIMD WASM return exact +0 immediately on retry for finite contained origins,
  after rejecting NaN directions. Infinite origins retain the precise exceptional path.
- Only a **single** active ±1 axis may bypass full-precision slab ordering. Multiple active
  unit directions can have disjoint f64 intervals whose endpoints round to the same f32.
  The regression uses x=[1,1.5], y=[1.75,2], origin=(-2^25,-2^25,0), direction=(1,1,0)
  and a zero-direction z boundary. It must miss, including after sign reflection.
- SIMD WASM handles single unit axes before division/multiplication. Signed integer endpoint
  ordering preserves the exact output bits, including subnormal offsets and canonical zero.
- For all-zero/subnormal coordinates, SIMD WASM subtracts in integer units of 2^-149.
  A difference has at most 24 significant bits and converts to normal f32 exactly. It
  multiplies those scaled values by the same rounded f32 reciprocal, then rounds to integer
  units and encodes the bits directly below 2^24 units. Zero axes, non-normal reciprocals,
  out-of-range products and half-integer products fall back to ordinary arithmetic.
  Half-integer fallback prevents double rounding: below 2^23 units, rounding the exact product
  to f32 can cross an integer-rounding boundary only by landing exactly on a representable
  half-integer; at or above 2^23, f32 rounding already rounds to integer units. Regressions
  cover both sides of a false tie and sign reflection. No epsilon, reciprocal approximation,
  relaxed SIMD, precision reduction or floating-point environment change is used.

Measurement: 2026-11-11, Core Ultra 9 275HX, rustc 1.99.1, Node 24.22.1.
Native uses the shipping thin-LTO release binary, public APIs and `Option<f32>` stores.
WASM uses `+simd128`, the actual three.js/PlayCanvas APIs, and the existing output layout.
Both arenas use the exact same native-exported fixture, including signed-zero directions.
JavaScript reference validation compares hit decisions; their point-returning APIs use double
precision and can return an exit point for an inside origin, so their distances are not
asserted bit-identical to the f32 entry API. Integra native/WASM entry bits are checked exactly.
References: Bevy `03ed5a27c`, three.js `b5a9e5730f`, PlayCanvas `4460cd856`.
Each entry is median ± MAD in ns/query from 15 rotating, interleaved samples (at least
20 ms native / 80 ms WASM thread CPU per sample). Setup is paid per ray. The frozen
`entry_previous` is the implementation before this optimization work.

Both Bevy representations are retained: stored native `Aabb3d`, and construction from the
same six bounds floats per query (`bevy_repack_entry`). The faster representation remains
the native floor. Bevy returns entry **0 instead of 1** for the zero-volume point fixture;
those cells are correctness failures and are excluded from timings. Stationary directions
are outside its direction contract. All other timed native Bevy rows match the frozen entry
bits, not only the hit flag. No guard threshold or competitor contract was loosened.

Native:

| Workload | Queries | Frozen entry | Current entry | Bevy stored bounds | Bevy constructed bounds |
|---|---:|---:|---:|---:|---:|
| miss | 1 | 2.802 ± 0.158 | 2.931 ± 0.097 | 2.562 ± 0.090 | 2.679 ± 0.079 |
| mixed | 1 | 2.884 ± 0.107 | 3.007 ± 0.068 | 2.636 ± 0.162 | 2.600 ± 0.078 |
| hit | 1 | 2.971 ± 0.147 | 2.832 ± 0.124 | 2.736 ± 0.172 | 2.672 ± 0.098 |
| parallel | 1 | 3.098 ± 0.174 | 2.835 ± 0.125 | 2.699 ± 0.139 | 2.731 ± 0.131 |
| planar | 1 | 2.831 ± 0.151 | 2.774 ± 0.137 | 2.528 ± 0.095 | 2.506 ± 0.070 |
| stationary | 1 | 3.086 ± 0.114 | 2.824 ± 0.120 | outside API | outside API |
| inside | 1 | 2.934 ± 0.091 | 2.840 ± 0.116 | 2.540 ± 0.103 | 2.617 ± 0.133 |
| boundary | 1 | 11.183 ± 0.753 | 2.959 ± 0.130 | 2.638 ± 0.228 | 2.678 ± 0.169 |
| tangent | 1 | 12.141 ± 1.094 | 5.822 ± 0.837 | 3.128 ± 0.468 | 3.215 ± 0.538 |
| thin | 1 | 3.710 ± 0.375 | 3.831 ± 0.518 | 3.175 ± 0.244 | 3.356 ± 0.314 |
| subnormal | 1 | 51.637 ± 5.731 | 55.346 ± 3.335 | 9.240 ± 5.819 | 14.174 ± 8.234 |
| subnormal_offset | 1 | 50.711 ± 3.634 | 60.130 ± 1.119 | 11.828 ± 2.777 | 15.651 ± 4.892 |
| subnormal_3d | 1 | 49.023 ± 3.158 | 56.464 ± 2.115 | 6.557 ± 2.598 | 4.280 ± 0.790 |
| corner | 1 | 3.038 ± 0.068 | 2.945 ± 0.217 | 2.699 ± 0.077 | 2.871 ± 0.151 |
| edge | 1 | 2.949 ± 0.077 | 2.947 ± 0.122 | 2.602 ± 0.107 | 2.622 ± 0.130 |
| point | 1 | 10.446 ± 0.239 | 4.531 ± 0.069 | wrong entry | wrong entry |
| away | 1 | 3.495 ± 0.261 | 3.334 ± 0.613 | 3.055 ± 0.168 | 3.162 ± 0.195 |
| miss | 32 | 2.665 ± 0.156 | 2.528 ± 0.125 | 2.617 ± 0.193 | 2.821 ± 0.158 |
| mixed | 32 | 3.080 ± 0.094 | 2.815 ± 0.220 | 3.077 ± 0.149 | 3.017 ± 0.228 |
| hit | 32 | 3.048 ± 0.247 | 2.882 ± 0.143 | 3.187 ± 0.122 | 3.288 ± 0.202 |
| parallel | 32 | 2.494 ± 0.179 | 2.386 ± 0.199 | 2.546 ± 0.137 | 2.690 ± 0.133 |
| planar | 32 | 2.088 ± 0.040 | 2.071 ± 0.055 | 2.298 ± 0.065 | 2.291 ± 0.054 |
| stationary | 32 | 2.154 ± 0.082 | 2.104 ± 0.074 | outside API | outside API |
| inside | 32 | 2.098 ± 0.068 | 2.093 ± 0.036 | 2.259 ± 0.041 | 2.312 ± 0.039 |
| boundary | 32 | 9.696 ± 0.315 | 1.661 ± 0.081 | 2.351 ± 0.107 | 2.385 ± 0.071 |
| tangent | 32 | 9.832 ± 0.349 | 4.261 ± 0.298 | 2.612 ± 0.123 | 2.658 ± 0.205 |
| thin | 32 | 2.262 ± 0.105 | 2.296 ± 0.109 | 2.479 ± 0.130 | 2.559 ± 0.220 |
| subnormal | 32 | 55.702 ± 1.851 | 58.912 ± 3.142 | 13.728 ± 7.637 | 19.130 ± 13.148 |
| subnormal_offset | 32 | 49.189 ± 3.359 | 52.636 ± 4.937 | 9.170 ± 5.352 | 11.997 ± 6.102 |
| subnormal_3d | 32 | 51.723 ± 5.817 | 56.199 ± 5.529 | 6.802 ± 1.722 | 12.268 ± 8.066 |
| corner | 32 | 2.206 ± 0.141 | 2.159 ± 0.174 | 2.377 ± 0.165 | 2.484 ± 0.228 |
| edge | 32 | 2.808 ± 0.413 | 2.465 ± 0.296 | 2.774 ± 0.401 | 3.091 ± 0.413 |
| point | 32 | 10.587 ± 0.333 | 4.993 ± 0.528 | wrong entry | wrong entry |
| away | 32 | 2.343 ± 0.156 | 2.297 ± 0.126 | 2.485 ± 0.094 | 2.631 ± 0.128 |
| miss | 4096 | 2.465 ± 0.149 | 2.456 ± 0.285 | 2.632 ± 0.074 | 2.811 ± 0.197 |
| mixed | 4096 | 3.257 ± 0.408 | 3.371 ± 0.353 | 3.400 ± 0.442 | 3.461 ± 0.312 |
| hit | 4096 | 3.150 ± 0.405 | 2.863 ± 0.299 | 3.283 ± 0.299 | 3.390 ± 0.178 |
| parallel | 4096 | 2.126 ± 0.088 | 1.959 ± 0.055 | 2.250 ± 0.053 | 2.271 ± 0.053 |
| planar | 4096 | 2.317 ± 0.104 | 2.257 ± 0.076 | 2.439 ± 0.087 | 2.523 ± 0.163 |
| stationary | 4096 | 2.753 ± 0.261 | 2.676 ± 0.311 | outside API | outside API |
| inside | 4096 | 3.324 ± 0.111 | 3.057 ± 0.361 | 3.439 ± 0.203 | 3.359 ± 0.204 |
| boundary | 4096 | 10.345 ± 0.294 | 1.871 ± 0.202 | 2.671 ± 0.124 | 2.676 ± 0.139 |
| tangent | 4096 | 9.750 ± 0.217 | 4.451 ± 0.441 | 2.697 ± 0.177 | 2.708 ± 0.155 |
| thin | 4096 | 2.375 ± 0.059 | 2.348 ± 0.122 | 2.485 ± 0.112 | 2.516 ± 0.140 |
| subnormal | 4096 | 50.326 ± 2.963 | 53.193 ± 2.512 | 9.197 ± 4.927 | 11.552 ± 3.561 |
| subnormal_offset | 4096 | 44.541 ± 6.149 | 47.655 ± 6.680 | 4.077 ± 0.599 | 7.778 ± 2.619 |
| subnormal_3d | 4096 | 48.610 ± 5.250 | 47.925 ± 6.187 | 9.255 ± 4.540 | 8.954 ± 3.316 |
| corner | 4096 | 2.264 ± 0.112 | 2.149 ± 0.088 | 2.463 ± 0.153 | 2.570 ± 0.075 |
| edge | 4096 | 2.339 ± 0.181 | 2.095 ± 0.076 | 2.339 ± 0.101 | 2.462 ± 0.113 |
| point | 4096 | 10.086 ± 0.615 | 4.289 ± 0.443 | wrong entry | wrong entry |
| away | 4096 | 3.327 ± 0.291 | 3.195 ± 0.212 | 3.505 ± 0.279 | 3.743 ± 0.161 |

SIMD WASM:

| Workload | Queries | Frozen entry | Current entry | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| miss | 1 | 5.245 ± 0.238 | 6.437 ± 0.015 | 7.869 ± 0.005 | 22.888 ± 0.952 |
| mixed | 1 | 5.947 ± 0.225 | 7.390 ± 0.238 | 13.361 ± 0.843 | 30.073 ± 1.480 |
| hit | 1 | 5.723 ± 0.003 | 7.151 ± 0.229 | 13.352 ± 0.475 | 28.611 ± 0.952 |
| parallel | 1 | 5.723 ± 0.479 | 7.152 ± 0.476 | 14.301 ± 0.481 | 28.603 ± 1.899 |
| planar | 1 | 5.481 ± 0.054 | 6.675 ± 0.239 | 12.879 ± 0.007 | 26.702 ± 0.002 |
| stationary | 1 | 5.245 ± 0.238 | 6.199 ± 0.004 | outside API | outside API |
| inside | 1 | 5.722 ± 0.478 | 6.765 ± 0.565 | 14.752 ± 0.925 | 27.658 ± 1.908 |
| boundary | 1 | 14.785 ± 0.005 | 5.483 ± 0.238 | 13.825 ± 0.025 | 25.747 ± 0.003 |
| tangent | 1 | 14.305 ± 0.930 | 7.152 ± 0.268 | 14.782 ± 0.497 | 26.705 ± 0.952 |
| thin | 1 | 5.253 ± 0.008 | 6.669 ± 0.232 | 13.352 ± 0.302 | 25.751 ± 0.933 |
| subnormal | 1 | 64.859 ± 0.019 | 6.198 ± 0.238 | 13.367 ± 0.461 | 24.795 ± 0.008 |
| subnormal_offset | 1 | 64.846 ± 0.007 | 7.391 ± 0.005 | 14.301 ± 0.474 | 26.702 ± 0.951 |
| subnormal_3d | 1 | 64.849 ± 0.069 | 10.013 ± 0.476 | 13.827 ± 0.478 | 25.752 ± 0.007 |
| corner | 1 | 5.484 ± 0.001 | 6.438 ± 0.238 | 13.827 ± 0.013 | 26.705 ± 0.008 |
| edge | 1 | 5.960 ± 0.714 | 6.675 ± 0.239 | 13.828 ± 0.476 | 26.713 ± 0.021 |
| point | 1 | 14.306 ± 0.478 | 7.152 ± 0.239 | 14.306 ± 0.474 | 27.653 ± 0.954 |
| away | 1 | 5.724 ± 0.220 | 6.915 ± 0.238 | 12.874 ± 0.476 | 25.752 ± 0.950 |
| miss | 32 | 3.576 ± 0.118 | 4.530 ± 0.002 | 6.437 ± 0.006 | 20.979 ± 0.015 |
| mixed | 32 | 3.817 ± 0.240 | 4.887 ± 0.239 | 8.822 ± 0.474 | 23.841 ± 1.904 |
| hit | 32 | 4.172 ± 0.477 | 5.008 ± 0.382 | 10.967 ± 0.820 | 24.795 ± 0.954 |
| parallel | 32 | 4.172 ± 0.120 | 3.934 ± 0.118 | 10.013 ± 0.481 | 23.922 ± 0.957 |
| planar | 32 | 4.053 ± 0.119 | 5.003 ± 0.235 | 9.537 ± 0.042 | 23.839 ± 0.952 |
| stationary | 32 | 3.933 ± 0.119 | 5.007 ± 0.119 | outside API | outside API |
| inside | 32 | 3.811 ± 0.115 | 4.767 ± 0.229 | 10.012 ± 0.475 | 23.843 ± 0.941 |
| boundary | 32 | 12.874 ± 0.474 | 3.814 ± 0.118 | 9.537 ± 0.472 | 22.891 ± 0.004 |
| tangent | 32 | 11.946 ± 0.502 | 4.887 ± 0.119 | 10.484 ± 0.474 | 22.914 ± 0.758 |
| thin | 32 | 3.815 ± 0.120 | 5.126 ± 0.111 | 10.529 ± 0.401 | 23.838 ± 0.086 |
| subnormal | 32 | 63.002 ± 0.084 | 4.530 ± 0.119 | 10.489 ± 0.476 | 23.843 ± 0.143 |
| subnormal_offset | 32 | 64.821 ± 0.072 | 5.721 ± 0.001 | 10.014 ± 0.002 | 22.885 ± 0.011 |
| subnormal_3d | 32 | 64.846 ± 1.901 | 8.253 ± 0.149 | 10.970 ± 0.480 | 23.842 ± 0.013 |
| corner | 32 | 4.410 ± 0.344 | 5.818 ± 0.380 | 11.865 ± 0.421 | 25.763 ± 0.940 |
| edge | 32 | 3.815 ± 0.120 | 5.006 ± 0.239 | 10.506 ± 0.406 | 24.798 ± 0.951 |
| point | 32 | 12.874 ± 0.477 | 5.007 ± 0.039 | 10.492 ± 0.048 | 24.797 ± 0.949 |
| away | 32 | 3.814 ± 0.119 | 4.888 ± 0.119 | 9.300 ± 0.237 | 22.894 ± 0.941 |
| miss | 4096 | 3.815 ± 0.119 | 5.006 ± 0.119 | 23.846 ± 0.012 | 47.684 ± 1.902 |
| mixed | 4096 | 5.959 ± 0.477 | 9.775 ± 0.732 | 29.583 ± 0.973 | 53.412 ± 1.901 |
| hit | 4096 | 3.814 ± 0.238 | 4.768 ± 0.240 | 29.565 ± 1.899 | 57.230 ± 3.798 |
| parallel | 4096 | 5.483 ± 0.238 | 6.229 ± 0.268 | 22.892 ± 0.956 | 38.151 ± 1.904 |
| planar | 4096 | 5.485 ± 0.237 | 8.583 ± 0.476 | 26.704 ± 0.953 | 47.688 ± 1.896 |
| stationary | 4096 | 5.719 ± 0.450 | 10.473 ± 1.084 | outside API | outside API |
| inside | 4096 | 4.556 ± 0.690 | 5.484 ± 0.662 | 40.042 ± 3.021 | 60.966 ± 5.062 |
| boundary | 4096 | 13.830 ± 0.478 | 3.815 ± 0.122 | 23.843 ± 0.915 | 47.601 ± 1.828 |
| tangent | 4096 | 12.873 ± 0.475 | 4.891 ± 0.125 | 15.299 ± 0.831 | 68.703 ± 5.682 |
| thin | 4096 | 3.457 ± 0.119 | 4.763 ± 0.114 | 13.351 ± 0.459 | 29.564 ± 0.955 |
| subnormal | 4096 | 64.849 ± 1.906 | 4.291 ± 0.119 | 13.350 ± 0.478 | 27.654 ± 0.951 |
| subnormal_offset | 4096 | 62.945 ± 0.014 | 5.484 ± 0.237 | 13.352 ± 0.003 | 28.610 ± 0.954 |
| subnormal_3d | 4096 | 62.940 ± 0.006 | 8.105 ± 0.239 | 12.871 ± 0.108 | 27.658 ± 0.950 |
| corner | 4096 | 3.338 ± 0.119 | 4.291 ± 0.119 | 12.398 ± 0.001 | 26.700 ± 0.950 |
| edge | 4096 | 3.338 ± 0.001 | 4.172 ± 0.118 | 12.395 ± 0.003 | 25.749 ± 0.005 |
| point | 4096 | 11.443 ± 0.001 | 4.292 ± 0.116 | 12.398 ± 0.016 | 25.757 ± 0.940 |
| away | 4096 | 3.319 ± 0.101 | 4.172 ± 0.119 | 10.961 ± 0.471 | 24.795 ± 0.963 |

Native rows above the faster Bevy median: miss/1, mixed/1, hit/1, parallel/1, planar/1, inside/1, boundary/1, tangent/1, thin/1, subnormal/1, subnormal_offset/1, subnormal_3d/1, corner/1, edge/1, away/1, tangent/32, subnormal/32, subnormal_offset/32, subnormal_3d/32, tangent/4096, subnormal/4096, subnormal_offset/4096, subnormal_3d/4096.
All 48 comparable WASM rows beat the faster JavaScript engine by median; stationary rows have no external API counterpart.
Ordinary WASM rays pay the extra classification branches; the frozen column records that
cost as well as the large exceptional-case gains. A batch win does not close the native
one-query, tangent or subnormal deficits.

Losing candidates (exploratory runs, ns/query; these are separate from the final table):

| Candidate | Evidence / reason not selected |
|---|---|
| Clamp before horizontal reduction | No consistent gain: hit/1 2.862 vs frozen 2.854. |
| Common exponent filter + joint reduction | Miss/1 2.498 ± 0.043 vs Bevy 2.490 ± 0.070; no clear margin. |
| Interval-width filter + joint reduction | Miss/1 2.514 ± 0.034; does not close every distribution. |
| Masked span filter + contained retry | Miss/1 2.641 vs Bevy 2.799, but planar/1 2.885 vs 2.718 and tangent/1 4.762 vs 2.648. |
| Unconditional native unit-direction prefix | Hit/1 3.781 vs ordinary path 2.805; ordinary setup regression. |
| Inline scalar precise retry | Miss/1 2.469 vs 2.773, but mixed/4096 2.567 vs 2.362 and subnormal/4096 61.112 vs 50.803. |
| General integer WASM reduction | Miss/1 7.152 vs frozen-path 5.961; subnormal/1 still 25.749 vs three.js 13.830. Retained as `RAY_INTEGER=1`, `entry_integer_wasm`. |
| Outlined scaled-coordinate WASM helper | Three-axis subnormal/1 23.828 vs three.js 17.167; call/setup cost. |
| Scalar loop with paired f64 products | Final expanded three-axis subnormal/1 22.890 vs three.js 14.315; /32 18.122 vs 10.014. |
| Packed f64 scaled products | Three-axis subnormal/1 17.162 vs three.js 14.550; /32 15.700 vs 10.967. The retained scaled f32 method checks false ties instead. |
| Native zero-direction prefix | Subnormal/1 4.319 vs frozen 57.865, but miss/1 3.398 vs 2.915 and parallel/4096 2.990 vs 2.132. Rejected despite the subnormal win. |
| Native scaled-coordinate prefix | Three-axis subnormal/1 6.112 vs frozen 45.505, but miss/1 4.193 vs frozen 3.523 and parallel/1 3.878 vs 3.155. Classification/setup costs prevent promotion. |

Validation: 21 focused math/kernel tests, 1,001,800 native frozen-bit comparisons,
400,000 native full-exponent interval/entry arena cases plus IEEE edges and the separated-unit
regression; 551,807 independent oracle cases in **each** of scalar and SIMD WASM, including
50,000 subnormal-coordinate cases, 100,000 single-active-unit cases and four scaled-product
false-tie regressions. Every timing fixture
also checks its oracle and native/WASM entry bits before timing. Formatting, compilation
and JS syntax checks pass. Result guarantees and existing call sites are unchanged.

Reproduce from the repository root:

```sh
RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,entry_previous cargo run --release --manifest-path bench/Cargo.toml --bin ray_interval -- /tmp/ray-entry-fixture.json
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 -C target-feature=+simd128 bench/src/bin/ray_interval/wasm.rs -o /tmp/ray-entry.wasm
RAY_ENGINES=three,playcanvas,integra_f32_entry_wasm,entry_previous_wasm node bench/js/ray_interval.mjs /tmp/ray-entry-fixture.json /work/refs/three.js /work/refs/engine /tmp/ray-entry.wasm
```

`RAY_DATASETS` and `RAY_SIZES` select submatrices; `RAY_VALIDATE_ONLY=1` checks correctness
without timing. Omit `+simd128` for the independently checked scalar WASM artifact. Native
SIMD filter/reduction alternatives remain selectable through `entry_research.rs`.
