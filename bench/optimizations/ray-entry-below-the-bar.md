# Ray entry: below the bar

The native `Aabb::ray_entry` candidates tried against Bevy that still leave its row under Below the bar, up to the production Bevy-style entry.

The API was removed on 2026-11-24 for having no caller; see
[*Removed for having no caller*](#removed-for-having-no-caller-rug-pzd4-2026-11-24) at the end.

## Ray entry: six native candidates rejected (2026-11-18)

**The requested no-loss bar is not met; production is unchanged.** Across all 19
workloads at 1, 32 and 4,096 queries, production loses 27 of the 51 valid native
comparisons by median (17 / 5 / 5 at those sizes). The exponent-filter candidate
loses 37; the combined unit/subnormal prefix loses 23. Neither replaces production.
Stationary points are outside Bevy's direction contract. Bevy's zero-volume point
entry disagrees with the oracle; those three rows are correctness failures, not
performance wins or losses. Both its stored and repacked bounds representations
remain measured; the faster valid median is the floor.

Research revisited the [Williams/Smits sign-selected slabs](https://people.csail.mit.edu/amy/papers/box-jgt.pdf),
[Barnes' inclusive boundary analysis](https://tavianator.com/2022/ray_box_boundary.html),
[Friederichs et al.'s axis normalization (2025)](https://research.tudelft.nl/en/publications/axis-normalized-ray-box-intersection/),
[Majercik et al.'s oriented-box method](https://jcgt.org/published/0007/03/04/), and
[Ize's FMA correction](https://www.sci.utah.edu/~thiago/papers/robustBVH-correction-draft.pdf).
Also considered [Mahovsky and Wyvill's Plücker-coordinate overlap test](https://cspages.ucalgary.ca/~blob/ps/jgt04.pdf):
its entry-distance calculation is explicitly an additional step (paper p. 1), so
the division-free overlap result cannot replace this parameter-returning API alone.
Axis normalization requires per-query setup and parameter reconstruction here and
changes the prescribed rounding. The existing normalized research kernel remains
available, with its different contract. Majercik et al. explicitly distinguish their
oriented-box GPU workload from BVH AABBs (paper pp. 3–4). The FMA correction shows
why reassociation is unsuitable for this exact arithmetic contract. None establishes
a universally fastest implementation for this entry API.

The six new native experiments in `ray_interval/entry_ordered.rs` are selectable
as `entry_filter`, `entry_unit_prefix`, `entry_small_prefix`,
`entry_sign_selected`, `entry_axis_prefix`, and `entry_forward_prefix`.
The first uses a common endpoint-exponent filter before the frozen retry. The others
try SIMD or scalar single-unit-axis dispatch, integer subtraction of subnormal
coordinates, rounded scaled products with half-integer retry, and forward-plane
classification. All retain the frozen f32/precise-retry fallback and exact entry bits. Explicit
selection is required; no experimental kernel enters production.

The full native table below uses the shipping thin-LTO benchmark profile, rustc
1.100.0, Core Ultra 9 275HX, 15 rotating interleaved samples of at least 20 ms thread
CPU each. Entries are median ± MAD in ns/query. Inputs, setup and actual
`Option<f32>` output stores are timed identically. These are measurements of the
selected workloads, not a proof about every possible input or machine.
References: Bevy worktree `7ea4827e1`, three.js `b529cbbda2`, PlayCanvas `9b2191916`.
The native arena calls Bevy 0.20.1. Its `RayCast3d::aabb_intersection_at` source
matches the Bevy worktree, and the relevant SSE2 `Vec3A` operations are unchanged
between the pinned glam 0.33.12 and the worktree's 0.34.2. No dependency bump is needed
to reproduce that kernel.

| Workload | Queries | Production | Exponent filter | Unit + small prefix | Best valid Bevy |
|---|---:|---:|---:|---:|---:|
| miss | 1 | 2.548 ± 0.054 | 2.515 ± 0.052 | 2.687 ± 0.069 | 2.429 ± 0.031 |
| mixed | 1 | 2.666 ± 0.143 | 3.240 ± 0.566 | 2.817 ± 0.103 | 2.517 ± 0.142 |
| hit | 1 | 2.851 ± 0.201 | 2.708 ± 0.121 | 2.900 ± 0.157 | 2.534 ± 0.145 |
| parallel | 1 | 2.499 ± 0.039 | 2.737 ± 0.042 | 3.687 ± 0.068 | 2.368 ± 0.015 |
| planar | 1 | 2.449 ± 0.019 | 2.720 ± 0.063 | 2.819 ± 0.038 | 2.351 ± 0.028 |
| stationary | 1 | 2.488 ± 0.051 | 2.724 ± 0.047 | 2.833 ± 0.041 | — |
| inside | 1 | 2.513 ± 0.053 | 2.439 ± 0.043 | 2.618 ± 0.050 | 2.350 ± 0.018 |
| boundary | 1 | 2.389 ± 0.026 | 7.029 ± 0.045 | 6.965 ± 0.032 | 2.348 ± 0.024 |
| tangent | 1 | 3.352 ± 0.037 | 4.767 ± 0.027 | 3.716 ± 0.064 | 2.388 ± 0.014 |
| thin | 1 | 2.533 ± 0.044 | 2.743 ± 0.068 | 3.760 ± 0.105 | 2.367 ± 0.016 |
| subnormal | 1 | 60.382 ± 0.445 | 59.741 ± 0.362 | 3.524 ± 0.073 | 57.922 ± 0.772 |
| subnormal_offset | 1 | 61.020 ± 0.638 | 60.368 ± 0.364 | 4.324 ± 0.094 | 56.306 ± 1.894 |
| subnormal_3d | 1 | 61.001 ± 0.279 | 60.412 ± 0.712 | 4.324 ± 0.115 | 58.056 ± 0.668 |
| zero_lower | 1 | 2.471 ± 0.037 | 2.402 ± 0.046 | 2.623 ± 0.046 | 2.398 ± 0.031 |
| subnormal_zero_lower | 1 | 60.850 ± 0.438 | 60.050 ± 0.449 | 4.400 ± 0.070 | 56.736 ± 2.109 |
| corner | 1 | 2.498 ± 0.037 | 2.460 ± 0.027 | 2.650 ± 0.043 | 2.362 ± 0.022 |
| edge | 1 | 2.531 ± 0.050 | 2.678 ± 0.039 | 2.818 ± 0.037 | 2.372 ± 0.020 |
| point | 1 | 3.344 ± 0.095 | 4.742 ± 0.032 | 3.704 ± 0.064 | — |
| away | 1 | 2.477 ± 0.036 | 2.427 ± 0.034 | 2.610 ± 0.032 | 2.353 ± 0.033 |
| miss | 32 | 1.964 ± 0.006 | 1.696 ± 0.011 | 1.990 ± 0.011 | 2.160 ± 0.006 |
| mixed | 32 | 1.968 ± 0.010 | 1.706 ± 0.012 | 1.989 ± 0.008 | 2.159 ± 0.011 |
| hit | 32 | 1.961 ± 0.007 | 1.698 ± 0.014 | 1.989 ± 0.008 | 2.153 ± 0.011 |
| parallel | 32 | 1.967 ± 0.005 | 2.352 ± 0.010 | 2.673 ± 0.022 | 2.156 ± 0.008 |
| planar | 32 | 1.969 ± 0.007 | 2.366 ± 0.017 | 2.208 ± 0.011 | 2.170 ± 0.011 |
| stationary | 32 | 1.970 ± 0.016 | 2.340 ± 0.018 | 2.219 ± 0.024 | — |
| inside | 32 | 1.965 ± 0.010 | 1.697 ± 0.007 | 1.988 ± 0.009 | 2.160 ± 0.011 |
| boundary | 32 | 1.525 ± 0.016 | 6.299 ± 0.036 | 6.087 ± 0.023 | 2.157 ± 0.011 |
| tangent | 32 | 2.757 ± 0.019 | 4.374 ± 0.026 | 3.024 ± 0.034 | 2.185 ± 0.026 |
| thin | 32 | 1.967 ± 0.007 | 2.341 ± 0.013 | 3.027 ± 0.021 | 2.157 ± 0.011 |
| subnormal | 32 | 59.643 ± 0.231 | 59.048 ± 0.228 | 2.594 ± 0.034 | 57.620 ± 0.640 |
| subnormal_offset | 32 | 59.649 ± 0.403 | 58.905 ± 0.347 | 3.908 ± 0.022 | 57.000 ± 1.684 |
| subnormal_3d | 32 | 59.725 ± 0.372 | 59.574 ± 0.196 | 3.822 ± 0.004 | 58.004 ± 0.242 |
| zero_lower | 32 | 1.965 ± 0.011 | 1.685 ± 0.010 | 1.993 ± 0.010 | 2.172 ± 0.018 |
| subnormal_zero_lower | 32 | 59.610 ± 0.185 | 59.448 ± 0.347 | 3.830 ± 0.017 | 57.778 ± 0.215 |
| corner | 32 | 1.961 ± 0.010 | 1.694 ± 0.010 | 1.987 ± 0.012 | 2.160 ± 0.015 |
| edge | 32 | 1.960 ± 0.007 | 2.349 ± 0.015 | 2.210 ± 0.004 | 2.148 ± 0.009 |
| point | 32 | 2.746 ± 0.014 | 4.367 ± 0.015 | 3.016 ± 0.012 | — |
| away | 32 | 1.958 ± 0.009 | 1.696 ± 0.014 | 1.994 ± 0.009 | 2.161 ± 0.019 |
| miss | 4096 | 1.929 ± 0.012 | 1.722 ± 0.007 | 1.933 ± 0.008 | 2.170 ± 0.013 |
| mixed | 4096 | 1.939 ± 0.012 | 1.721 ± 0.003 | 1.937 ± 0.012 | 2.176 ± 0.009 |
| hit | 4096 | 1.924 ± 0.011 | 1.725 ± 0.013 | 1.926 ± 0.005 | 2.174 ± 0.011 |
| parallel | 4096 | 1.941 ± 0.014 | 2.373 ± 0.019 | 2.769 ± 0.071 | 2.172 ± 0.009 |
| planar | 4096 | 1.942 ± 0.005 | 2.372 ± 0.010 | 2.165 ± 0.012 | 2.177 ± 0.010 |
| stationary | 4096 | 1.931 ± 0.021 | 2.363 ± 0.017 | 2.159 ± 0.007 | — |
| inside | 4096 | 1.935 ± 0.010 | 1.722 ± 0.010 | 1.939 ± 0.006 | 2.167 ± 0.014 |
| boundary | 4096 | 1.537 ± 0.020 | 6.253 ± 0.053 | 6.026 ± 0.044 | 2.162 ± 0.020 |
| tangent | 4096 | 2.724 ± 0.011 | 4.293 ± 0.030 | 2.922 ± 0.018 | 2.168 ± 0.021 |
| thin | 4096 | 1.937 ± 0.019 | 2.369 ± 0.012 | 2.921 ± 0.023 | 2.179 ± 0.005 |
| subnormal | 4096 | 59.902 ± 0.432 | 58.550 ± 0.290 | 2.460 ± 0.019 | 57.407 ± 0.610 |
| subnormal_offset | 4096 | 59.344 ± 0.529 | 58.512 ± 0.301 | 3.850 ± 0.021 | 57.613 ± 0.371 |
| subnormal_3d | 4096 | 59.431 ± 0.610 | 59.410 ± 0.219 | 3.771 ± 0.011 | 57.445 ± 0.314 |
| zero_lower | 4096 | 1.944 ± 0.013 | 1.724 ± 0.011 | 1.938 ± 0.011 | 2.179 ± 0.029 |
| subnormal_zero_lower | 4096 | 59.409 ± 0.193 | 59.682 ± 0.412 | 3.772 ± 0.019 | 57.800 ± 0.421 |
| corner | 4096 | 1.925 ± 0.009 | 1.718 ± 0.015 | 1.933 ± 0.010 | 2.174 ± 0.006 |
| edge | 4096 | 1.935 ± 0.008 | 2.375 ± 0.012 | 2.158 ± 0.013 | 2.173 ± 0.015 |
| point | 4096 | 2.715 ± 0.035 | 4.280 ± 0.028 | 2.917 ± 0.033 | — |
| away | 4096 | 1.943 ± 0.015 | 1.733 ± 0.009 | 1.940 ± 0.005 | 2.182 ± 0.008 |

The most useful rejected tradeoff is visible directly: on subnormal/4,096 the
combined prefix takes **2.460 ns** versus production **59.902 ns**, but on
parallel/4,096 it takes **2.769 ns** versus **1.941 ns** (Bevy **2.172 ns**), and on
boundary/4,096 it takes **6.026 ns** versus **1.537 ns**. The exponent filter's
ordinary miss/4,096 improves to **1.722 ns** from **1.929 ns**, while its boundary
retry rises to **6.253 ns**. These regressions reject both candidates.

Validation now includes 550,000 randomized native entry cases (full exponents,
zero-axis masks, signed subnormal coordinates and unit-axis directions), 48
signed-zero point cases, 1,800 nonfinite/boundary cases and the existing precision
regressions. Every timing fixture also validates every native candidate before
timing. Production and candidates agree bit-for-bit with the frozen f32/precise-retry
contract; precise intervals still have their independent original-scalar comparison.

Both arenas now accept `RAY_REQUIRE_WIN=1`: production entry must strictly beat
the best valid external median on every selected comparable row. All rows finish
before the command exits nonzero with the entire loss list. Required competitor
selection is checked, so omitting a competitor cannot silently pass the gate.
An empty comparison also fails, including a selection containing only unsupported
counterpart workloads; validation-only runs cannot claim a timing win.
This opt-in standalone check does not change `guards.json` or any guard floor.

Reproduce the native table and gate (the native command currently exits 1):

```sh
RAY_REQUIRE_WIN=1 RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,entry_filter,entry_small_prefix cargo run --release --manifest-path bench/Cargo.toml --bin ray_interval -- /tmp/ray-entry-fixture.json
```

WASM, same f32 fixtures and production artifact (SIMD128), Node 24.22.1:
all **54 comparable medians lead both actual JavaScript APIs**. The three stationary
rows have no matching external direction API. Measurements again use 15 rotating
samples, at least 80 ms thread CPU each, and validate the output bits against the
native export and an independent JavaScript oracle before timing.

| Workload | Queries | Production WASM | three.js | PlayCanvas |
|---|---:|---:|---:|---:|
| miss | 1 | 6.199 ± 0.001 | 7.152 ± 0.001 | 20.030 ± 0.013 |
| mixed | 1 | 6.199 ± 0.001 | 11.916 ± 0.006 | 24.793 ± 0.003 |
| hit | 1 | 6.199 ± 0.002 | 11.444 ± 0.003 | 24.794 ± 0.002 |
| parallel | 1 | 6.199 ± 0.001 | 12.396 ± 0.475 | 23.842 ± 0.002 |
| planar | 1 | 6.199 ± 0.000 | 12.397 ± 0.001 | 23.841 ± 0.002 |
| stationary | 1 | 5.960 ± 0.001 | — | — |
| inside | 1 | 5.960 ± 0.001 | 12.395 ± 0.003 | 24.790 ± 0.005 |
| boundary | 1 | 5.007 ± 0.001 | 12.398 ± 0.001 | 23.842 ± 0.010 |
| tangent | 1 | 6.199 ± 0.001 | 12.397 ± 0.001 | 23.842 ± 0.003 |
| thin | 1 | 6.205 ± 0.008 | 12.397 ± 0.001 | 23.839 ± 0.003 |
| subnormal | 1 | 5.960 ± 0.000 | 12.398 ± 0.002 | 23.839 ± 0.004 |
| subnormal_offset | 1 | 6.675 ± 0.001 | 12.398 ± 0.002 | 23.843 ± 0.005 |
| subnormal_3d | 1 | 9.536 ± 0.001 | 12.397 ± 0.001 | 24.794 ± 0.001 |
| zero_lower | 1 | 5.960 ± 0.001 | 9.297 ± 0.001 | 21.931 ± 0.003 |
| subnormal_zero_lower | 1 | 9.536 ± 0.001 | 12.398 ± 0.001 | 24.793 ± 0.004 |
| corner | 1 | 6.199 ± 0.000 | 12.397 ± 0.001 | 24.793 ± 0.002 |
| edge | 1 | 6.199 ± 0.000 | 12.397 ± 0.001 | 24.792 ± 0.003 |
| point | 1 | 6.199 ± 0.002 | 12.398 ± 0.001 | 23.841 ± 0.001 |
| away | 1 | 6.198 ± 0.002 | 10.967 ± 0.001 | 21.935 ± 0.001 |
| miss | 32 | 4.529 ± 0.001 | 5.960 ± 0.001 | 18.595 ± 0.002 |
| mixed | 32 | 4.291 ± 0.000 | 9.298 ± 0.001 | 22.887 ± 0.001 |
| hit | 32 | 4.411 ± 0.000 | 11.921 ± 0.001 | 26.703 ± 0.002 |
| parallel | 32 | 3.219 ± 0.000 | 9.540 ± 0.008 | 20.024 ± 0.003 |
| planar | 32 | 4.291 ± 0.000 | 9.537 ± 0.001 | 20.024 ± 0.002 |
| stationary | 32 | 4.291 ± 0.001 | — | — |
| inside | 32 | 4.291 ± 0.000 | 11.920 ± 0.001 | 20.980 ± 0.003 |
| boundary | 32 | 3.695 ± 0.001 | 11.921 ± 0.002 | 20.981 ± 0.004 |
| tangent | 32 | 4.529 ± 0.000 | 11.443 ± 0.001 | 21.934 ± 0.001 |
| thin | 32 | 4.530 ± 0.000 | 10.967 ± 0.001 | 20.978 ± 0.004 |
| subnormal | 32 | 4.053 ± 0.000 | 11.921 ± 0.001 | 20.980 ± 0.002 |
| subnormal_offset | 32 | 5.482 ± 0.001 | 11.921 ± 0.001 | 20.980 ± 0.001 |
| subnormal_3d | 32 | 7.867 ± 0.001 | 11.921 ± 0.001 | 21.932 ± 0.003 |
| zero_lower | 32 | 4.292 ± 0.001 | 6.199 ± 0.001 | 20.023 ± 0.003 |
| subnormal_zero_lower | 32 | 7.867 ± 0.001 | 11.919 ± 0.002 | 21.933 ± 0.004 |
| corner | 32 | 4.417 ± 0.008 | 11.920 ± 0.001 | 21.929 ± 0.006 |
| edge | 32 | 4.410 ± 0.000 | 11.920 ± 0.001 | 20.981 ± 0.018 |
| point | 32 | 4.530 ± 0.000 | 10.967 ± 0.002 | 21.926 ± 0.009 |
| away | 32 | 4.291 ± 0.000 | 8.105 ± 0.001 | 19.073 ± 0.002 |
| miss | 4096 | 4.410 ± 0.001 | 18.132 ± 0.933 | 35.290 ± 0.905 |
| mixed | 4096 | 7.390 ± 0.239 | 23.837 ± 0.946 | 41.957 ± 0.005 |
| hit | 4096 | 4.291 ± 0.000 | 23.842 ± 0.954 | 45.770 ± 0.008 |
| parallel | 4096 | 6.435 ± 0.476 | 19.550 ± 0.476 | 35.284 ± 0.951 |
| planar | 4096 | 6.914 ± 0.238 | 22.888 ± 0.002 | 43.869 ± 0.005 |
| stationary | 4096 | 6.198 ± 0.476 | — | — |
| inside | 4096 | 4.172 ± 0.000 | 28.609 ± 0.002 | 45.776 ± 0.008 |
| boundary | 4096 | 3.576 ± 0.000 | 20.023 ± 0.475 | 38.146 ± 0.005 |
| tangent | 4096 | 4.291 ± 0.000 | 14.782 ± 0.002 | 51.485 ± 1.897 |
| thin | 4096 | 4.291 ± 0.000 | 12.395 ± 0.003 | 26.702 ± 0.003 |
| subnormal | 4096 | 3.814 ± 0.000 | 11.443 ± 0.001 | 23.841 ± 0.002 |
| subnormal_offset | 4096 | 5.245 ± 0.000 | 11.444 ± 0.003 | 23.841 ± 0.002 |
| subnormal_3d | 4096 | 7.867 ± 0.001 | 11.439 ± 0.005 | 23.842 ± 0.002 |
| zero_lower | 4096 | 6.676 ± 0.240 | 16.689 ± 0.477 | 41.921 ± 0.041 |
| subnormal_zero_lower | 4096 | 7.867 ± 0.001 | 12.871 ± 0.005 | 29.563 ± 0.002 |
| corner | 4096 | 4.291 ± 0.000 | 11.444 ± 0.001 | 23.842 ± 0.004 |
| edge | 4096 | 4.291 ± 0.000 | 11.442 ± 0.002 | 23.841 ± 0.002 |
| point | 4096 | 4.291 ± 0.001 | 12.397 ± 0.002 | 26.703 ± 0.003 |
| away | 4096 | 4.172 ± 0.001 | 10.491 ± 0.000 | 24.794 ± 0.002 |

The first WASM run recorded miss/1 at **9.729 ± 0.192 ns** versus three.js
**7.391 ± 0.000 ns**, a loss. Isolated repeats of the original warm-up and of
explicit warm-up of the timed loop both passed: production **6.199 ns** in each,
three.js **7.391 / 7.153 ns**. That does not establish the cause of the first loss.
The full table above uses explicit warm-up of `repeat()`, the function actually
timed, instead of warming only `run()`. Keep the initial failure visible; a passing
rerun is not proof of a universal speed guarantee.

All six current native candidates were also remeasured on five 4,096-query workloads,
with the same interleaved methodology and actual entry stores. Each has at least
one loss to Bevy; none qualifies for production:

| Native engine, 4,096 queries | miss | parallel | tangent | subnormal | subnormal_3d |
|---|---:|---:|---:|---:|---:|
| integra_f32_entry | 1.936 ± 0.008 | 1.925 ± 0.012 | 2.713 ± 0.028 | 59.523 ± 0.191 | 59.559 ± 0.487 |
| best_bevy | 2.177 ± 0.005 | 2.165 ± 0.010 | 2.168 ± 0.020 | 57.564 ± 0.300 | 57.503 ± 0.328 |
| entry_filter | 1.715 ± 0.009 | 2.361 ± 0.016 | 4.296 ± 0.036 | 58.922 ± 0.382 | 59.583 ± 0.482 |
| entry_unit_prefix | 1.777 ± 0.006 | 2.808 ± 0.062 | 2.945 ± 0.023 | 2.485 ± 0.012 | 59.747 ± 0.252 |
| entry_small_prefix | 1.942 ± 0.015 | 2.820 ± 0.034 | 2.923 ± 0.041 | 2.482 ± 0.021 | 3.773 ± 0.016 |
| entry_sign_selected | 2.390 ± 0.016 | 4.809 ± 0.316 | 2.787 ± 0.025 | 2.406 ± 0.027 | 3.904 ± 0.034 |
| entry_axis_prefix | 2.244 ± 0.013 | 7.849 ± 0.319 | 2.449 ± 0.015 | 2.338 ± 0.020 | 4.164 ± 0.027 |
| entry_forward_prefix | 2.107 ± 0.010 | 8.455 ± 0.406 | 3.042 ± 0.016 | 2.990 ± 0.016 | 3.933 ± 0.026 |

The independent WASM oracle passes **551,807** cases for each of production and the frozen entry,
including zero directions, all finite exponents, signed subnormal coordinates,
unit-axis cases, nonfinite inputs and the double-rounding regressions. Native gate
runs exit 1 with 17 / 5 / 5 production losses; all six repeat-warmed WASM gate runs
(two sizes whole, size 4,096 split into four groups) exit 0. Missing required
competitors are rejected in both arenas. No production arithmetic or output bits
change in this follow-up.

Continue the reproduction from the repository root:

```sh
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 -C target-feature=+simd128 bench/src/bin/ray_interval/wasm.rs -o /tmp/ray-entry.wasm
RAY_REQUIRE_WIN=1 RAY_ENGINES=three,playcanvas,integra_f32_entry_wasm node bench/js/ray_interval.mjs /tmp/ray-entry-fixture.json /work/refs/three.js /work/refs/engine /tmp/ray-entry.wasm
RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,entry_filter,entry_unit_prefix,entry_small_prefix,entry_sign_selected,entry_axis_prefix,entry_forward_prefix RAY_SIZES=4096 RAY_DATASETS=miss,parallel,tangent,subnormal,subnormal_3d cargo run --release --manifest-path bench/Cargo.toml --bin ray_interval
```

## Ray entry: packed overflow checks and inlined retry (bison-gbq3, 2026-11-18)

The native experiments keep f32 subtraction, reciprocal and multiplication and the
exceptional f64 retry. `entry_paired_guard` checks both clipped planes through the
near and negated far vectors. `entry_folded_guard` first checks the OR of the planes'
magnitude bits, using the next higher limit on stationary axes to allow infinity.
Two ordinary exponents can set every exponent bit when combined. The exact follow-up
check therefore remains necessary. The new 0.4-to-0.8 slab regression exercises a
false positive where retrying in f64 would change the returned entry by one ULP.
`entry_folded_tiny` adds scaled small-coordinate arithmetic before multiplication.
`entry_folded_unit` splits out single active ±1 directions before reciprocal setup.

Embree's robust BVH packet kernel prepares separate, outward-biased near and far
reciprocals once per ray and reuses them across packed bounds. Both the bias and
that setup amortization change the comparison for a single exact f32 entry query.
[Embree reciprocal setup](https://github.com/RenderKit/embree/blob/304b5b7443dc0d9b5dd480a9e1f050db2c7b9449/kernels/bvh/node_intersector1.h#L102-L120),
[Embree robust bounds test](https://github.com/RenderKit/embree/blob/304b5b7443dc0d9b5dd480a9e1f050db2c7b9449/kernels/bvh/node_intersector1.h#L540-L553).
An AVX2 experiment packed both plane triples into one signed register and applied
the integer overflow check over six lanes. The glam SSE2-source screening run,
compiled with AVX2 enabled for both loops, took 2.955 ± 0.166 ns on hit/1 versus
2.518 ± 0.067 ns for the faster Bevy port. A small-coordinate prefix raised hit/1
to 3.684 ± 0.149 ns. Both variants lost in screening and stayed out of the full arena.

All four SSE2 experiments match the frozen entry bits, including 550,000 randomized
queries, signed-zero and nonfinite inputs, separated slabs near a rounding tie, and
every timing fixture. The independent WASM oracle checked 551,807 inputs per build
with zero failures. The scalar validation probe omitted SIMD-only arena exports.
The SIMD WASM gate passed all 54 comparable rows against the actual three.js
and PlayCanvas APIs. Miss/1 had the smallest margin at 7.625 ± 0.235 ns versus
8.987 ± 0.194 ns for three.js and 23.840 ± 0.956 ns for PlayCanvas. The JavaScript
APIs write surface points and return the exit point for an interior origin. The
WASM entry API writes a parameter clamped to zero. The gate checks hit agreement,
and a separate untimed check compared both APIs' points with an f64 surface-point
oracle on all 55,926 comparable hits.

Timings use Rust 1.100.0 on a Core Ultra 9 275HX with the existing thin-LTO
native benchmark build pinned to vCPU 8. Both Bevy 0.20.1 bounds representations
are timed. The native gate uses the faster valid median. Stationary rays are
outside its API and the zero-volume point returns a different entry, leaving
51 comparable rows of 57. Each uses 15 rotating interleaved samples, at least
20 ms of thread CPU time per native sample and 80 ms per V8 sample. Subnormal
medians show particularly wide dispersion on the shared host.

| Kernel | 1-query losses | 32-query losses | 4096-query losses | Total of 51 |
|---|---:|---:|---:|---:|
| Production | 17 | 5 | 5 | 27 |
| Paired | 16 | 6 | 7 | 29 |
| Folded | 14 | 8 | 9 | 31 |
| Folded tiny | 13 | 10 | 10 | 33 |
| Folded unit | 15 | 10 | 11 | 36 |

Every candidate still has native losses and stays benchmark-only. The strict
native gate exits 1 and reports every remaining production loss.

Selected native medians ± MAD in ns/query:

| Workload | Queries | Production | Bevy stored | Bevy repacked | Paired | Folded | Folded tiny | Folded unit |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| miss | 1 | 3.894 ± 0.364 | 3.285 ± 0.187 | 3.411 ± 0.324 | 3.471 ± 0.286 | 3.436 ± 0.313 | 4.334 ± 0.248 | 4.005 ± 0.470 |
| tangent | 1 | 4.652 ± 0.205 | 3.311 ± 0.264 | 3.151 ± 0.300 | 3.745 ± 0.286 | 4.130 ± 0.219 | 4.567 ± 0.317 | 3.728 ± 0.159 |
| subnormal | 1 | 56.527 ± 2.772 | 10.033 ± 3.108 | 6.393 ± 1.067 | 63.160 ± 2.981 | 62.571 ± 3.697 | 4.291 ± 0.409 | 3.899 ± 0.276 |
| parallel | 32 | 3.007 ± 0.262 | 3.371 ± 0.207 | 3.509 ± 0.195 | 3.025 ± 0.337 | 2.789 ± 0.143 | 3.113 ± 0.149 | 2.491 ± 0.087 |
| tangent | 4096 | 4.196 ± 0.205 | 3.358 ± 0.306 | 3.606 ± 0.365 | 3.550 ± 0.180 | 3.796 ± 0.341 | 4.144 ± 0.286 | 2.962 ± 0.218 |
| subnormal_3d | 4096 | 52.759 ± 5.547 | 6.996 ± 1.839 | 7.179 ± 2.533 | 68.160 ± 1.932 | 51.232 ± 3.546 | 5.570 ± 0.406 | 67.041 ± 2.223 |

Run from `integra/`:

```sh
RAY_REQUIRE_WIN=1 RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,entry_paired_guard,entry_folded_guard,entry_folded_tiny,entry_folded_unit cargo run --release --locked --manifest-path bench/Cargo.toml --bin ray_interval
```

### Bevy's native slabs with Integra's entry contract

Bevy chooses the near and far planes from the direction sign before subtracting
the origin. Its f32 API reduces the products directly. Integra sorts the products
per axis and checks them for NaNs and active-axis overflow before reducing. The
benchmark charges reciprocal setup to both. The stored and repacked Bevy rows
measure the effect of bounds representation separately.
[Bevy's slab kernel](https://github.com/bevyengine/bevy/blob/7ea4827e16d5d50d48e22d9a249c554ad073f38a/crates/bevy_shape/src/bounding/raycast3d.rs#L50-L76).

The raw Bevy API returns entry `0` for the zero-volume point fixture whose
expected entry is `1`. A separate case has disjoint slabs that Bevy reports as
intersecting when f32 subtraction overflows. The checked port keeps Bevy's plane
selection and reduction, guards both slab endpoints, and delegates exceptional
cases to the production kernel. It matches the frozen bits on the full native
validation corpus and all 57 timing rows, including stationary and point boxes.
Integra beats the faster checked port on all 57 medians. Against the raw API,
Integra wins 24 of 51 comparable medians and loses 27. The port stays in the arena.

Native medians ± MAD in ns/query, using the faster median of the two bounds
representations for each Bevy column:

| Workload | Queries | Integra | Raw Bevy | Checked Bevy |
|---|---:|---:|---:|---:|
| miss | 1 | 3.467 ± 0.416 | 3.006 ± 0.167 | 4.045 ± 0.379 |
| tangent | 1 | 4.198 ± 0.211 | 2.991 ± 0.158 | 6.439 ± 0.410 |
| point | 1 | 4.378 ± 0.423 | invalid entry | 6.518 ± 0.473 |
| mixed | 32 | 3.014 ± 0.188 | 3.145 ± 0.234 | 4.031 ± 0.215 |
| mixed | 4096 | 2.341 ± 0.075 | 2.605 ± 0.088 | 3.436 ± 0.222 |

Run from `integra/`:

```sh
RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,bevy_checked_entry,bevy_checked_repack_entry cargo run --release --locked --manifest-path bench/Cargo.toml --bin ray_interval
```

## Integer endpoint checks and exact subnormal products for ray entry (jet-dewt, 2026-11-18)

Three SSE2 experiments keep the original subtraction and rounded f32 reciprocal.
`entry_endpoint_bits` classifies both products with integer comparisons. The largest
allowed magnitude is the largest finite f32 on active axes and infinity on stationary
axes, so neither NaNs nor overflow can pass. `entry_endpoint_direct` reduces entry
and exit independently and compares them directly. It also returns +0 when a retry
sees a finite contained origin and a direction with no NaN components. `entry_endpoint_tiny` adds
an early branch for slabs with subnormal bounds.

Tiny unit-axis rays can subtract the active coordinates as signed integer units
of 2⁻¹⁴⁹. For three active axes with normal finite reciprocals, each integer
difference and each reciprocal has at most 24 significant bits. The products in
f64 units are therefore exact. Min and max commute with rounding, so only the
final two extrema need rounding. If the entry lies in the linearly encoded
range through 2²⁴ units, SSE2 rounds the pair directly to integers. This avoids
subnormal arithmetic and the false half-integer ties that the f32 scaled candidate
has to retry. Entries outside that range and other exceptional cases use production.

Williams et al. precompute reciprocals and direction signs for reuse across boxes.
Friederichs et al. eliminate a slab by transforming the ray. That algorithm and
the front-face point test of Majercik et al. change the arithmetic behind grazing
decisions. The FMA rearrangement reviewed by Ize can also amplify cancellation
error and cannot preserve the f32 operation sequence.
[Williams et al., pp. 2–3](https://people.csail.mit.edu/amy/papers/box-jgt.pdf),
[Friederichs et al.](https://doi.org/10.1111/cgf.70041),
[Majercik et al., pp. 7–8](https://jcgt.org/published/0007/03/04/paper.pdf),
[Ize, pp. 1–3](https://www.sci.utah.edu/~thiago/papers/robustBVH-correction-draft.pdf).

The native variants match the frozen entry bits on 551,854 validation inputs and
all 78,451 timing inputs. This includes the two false half-integer regressions.
The 11 ray unit tests pass. On WASM, the independent oracle passes 551,807 cases
and the exported fixture is byte-identical to the fixture used for the JS timings.
Three.js and PlayCanvas agree on hits, and their surface points pass the independent
f64 check on all 55,926 comparable hits. Their APIs return a surface point and use
the exit for an interior origin. The WASM API returns a forward entry parameter.

On the Core Ultra 9 275HX, the Rust 1.100.0 thin-LTO native arena and Node
24.22.1/V8 arena each use 15 rotating interleaved samples. Calibration targets at
least 20 ms native or 80 ms WASM thread CPU time per sample. The shared host was active and
some subnormal Bevy timings had wide dispersion. Raw Bevy has 51 comparable
rows. The stationary fixture falls outside its direction contract and its point
fixture returns a different entry. Checked Bevy has all 57 rows. Each Bevy column
uses the faster median of its two bounds representations.

| Native kernel | Losses to raw Bevy at 1 / 32 / 4096 queries | Total of 51 | Losses to checked Bevy out of 57 |
|---|---:|---:|---:|
| Production | 17 / 8 / 6 | 31 | 0 |
| Integer endpoint checks | 17 / 7 / 7 | 31 | 1 |
| Separate reductions | 17 / 15 / 10 | 42 | 2 |
| Exact subnormal products | 14 / 11 / 12 | 37 | 0 |

Selected medians ± MAD are in ns/query.

| Workload | Queries | Production | Raw Bevy | Checked Bevy | Integer checks | Separate reductions | Exact subnormal |
|---|---:|---:|---:|---:|---:|---:|---:|
| miss | 1 | 4.278 ± 0.213 | 3.652 ± 0.257 | 4.900 ± 0.210 | 4.636 ± 0.340 | 4.424 ± 0.267 | 4.734 ± 0.328 |
| tangent | 1 | 4.571 ± 0.155 | 3.034 ± 0.301 | 6.463 ± 0.436 | 5.284 ± 0.324 | 5.629 ± 0.522 | 5.885 ± 0.597 |
| subnormal | 1 | 56.921 ± 2.513 | 6.246 ± 1.169 | 64.456 ± 2.095 | 53.859 ± 6.645 | 62.116 ± 1.828 | 5.528 ± 0.381 |
| hit | 4096 | 2.957 ± 0.206 | 3.241 ± 0.298 | 3.875 ± 0.347 | 2.924 ± 0.124 | 3.241 ± 0.339 | 3.648 ± 0.272 |
| subnormal | 4096 | 50.897 ± 6.938 | 7.861 ± 2.463 | 63.520 ± 2.885 | 55.190 ± 4.249 | 58.391 ± 2.786 | 4.372 ± 0.305 |
| subnormal_offset | 4096 | 52.225 ± 4.433 | 6.937 ± 2.778 | 63.336 ± 1.315 | 60.727 ± 2.748 | 60.811 ± 6.471 | 4.490 ± 0.388 |
| subnormal_3d | 4096 | 50.830 ± 9.273 | 6.116 ± 1.887 | 59.401 ± 2.650 | 54.948 ± 4.521 | 56.805 ± 3.583 | 5.643 ± 0.409 |
| subnormal_zero_lower | 4096 | 49.078 ± 5.414 | 6.643 ± 1.612 | 58.619 ± 2.755 | 54.853 ± 3.545 | 58.628 ± 1.801 | 6.107 ± 0.429 |

Exact subnormal products cut all four large subnormal workloads from 49–52 ns
to 4.4–6.1 ns, but the prefix and separate reductions raise ordinary and tangent
medians. All three candidates remain in the arena and the production kernel stays
in place. The native gate exits 1. The WASM gate exits 0 and passes all 54
comparable rows. The smallest margin is miss/1 at 7.955 ± 0.286 ns versus
three.js 9.157 ± 0.395 ns and PlayCanvas 25.719 ± 0.839 ns.

The native comparison runs from `integra/`.

```sh
RAY_REQUIRE_WIN=1 RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,bevy_checked_entry,bevy_checked_repack_entry,entry_endpoint_bits,entry_endpoint_direct,entry_endpoint_tiny cargo run --release --locked --manifest-path bench/Cargo.toml --bin ray_interval -- /tmp/ray-entry-fixture.json
```

## Bevy sign-selected slabs and SSE2 plane exchange (jet-dewt, 2026-11-18)

The native arena now has a direct port of Bevy's sign-selected slabs. Integer
sign extraction includes negative zero. A masked XOR of the two bounds
swaps both planes before the same f32 subtraction and reciprocal products.
The lean port uses Bevy's horizontal extrema and scalar clamps. It reproduces
Bevy's overflow false hit on disjoint slabs, so its timings cover only rows
where every returned entry agrees with the frozen f32 result. The zero-volume
point and stationary fixtures are outside that comparison.
[Bevy's implementation](https://github.com/bevyengine/bevy/blob/7ea4827e16d5d50d48e22d9a249c554ad073f38a/crates/bevy_shape/src/bounding/raycast3d.rs#L27-L76).

Two ports add checks and reuse Integra's exceptional path. The packed guard
checks the smaller of entry and negated exit and tests whether the two endpoints
are ordered. The word guard checks the high 16 bits of both magnitudes. Its
stationary lanes allow infinity but reject quiet NaNs. Reversed bounds retry
through the original plane sorting. Both ports can retain the already computed
products when a stationary boundary leaves just one active ±1 axis. They match
the frozen bits on the full validation corpus and every timing input.

The screening run also tried certifying the coordinate and direction exponents
before reduction and loading the six adjacent AABB coordinates as two
overlapping vectors. Neither removed the one-query deficits. Replacing only
production's final subtract-and-compare with direct float or integer comparison
also lost more rows than production.

The release arena uses the same 15 interleaved thread-CPU samples as the preceding
run. The faster of Bevy's stored and repacked bounds sets its floor for each
row. All nine timing losses of the lean port occur on subnormal fixtures.
Their dispersion on this host is wide, especially at count one.

| Native kernel | Losses to raw Bevy at 1 / 32 / 4096 queries | Total of 51 | Losses to checked Bevy out of 57 |
|---|---:|---:|---:|
| Production | 17 / 6 / 6 | 29 | 0 |
| Lean Bevy port | 4 / 2 / 3 | 9 | — |
| Packed-guard port | 17 / 7 / 9 | 33 | 1 |
| Word-guard port | 17 / 8 / 10 | 35 | 0 |

Selected medians ± MAD are in ns/query.

| Workload | Queries | Production | Raw Bevy | Lean port | Packed guard | Word guard |
|---|---:|---:|---:|---:|---:|---:|
| miss | 1 | 3.139 ± 0.391 | 2.764 ± 0.167 | 2.257 ± 0.108 | 2.896 ± 0.178 | 3.166 ± 0.176 |
| tangent | 1 | 3.916 ± 0.225 | 2.640 ± 0.202 | 2.139 ± 0.118 | 3.947 ± 0.111 | 4.216 ± 0.238 |
| mixed | 4096 | 2.468 ± 0.172 | 2.644 ± 0.223 | 1.980 ± 0.153 | 2.465 ± 0.160 | 2.713 ± 0.262 |
| subnormal_3d | 4096 | 42.036 ± 5.119 | 5.890 ± 2.253 | 6.057 ± 2.968 | 50.640 ± 4.885 | 5.547 ± 1.577 |

The native gate exits 1. The ports remain in the arena because the lean port
fails the overflow regression and the checked ports add native timing losses.
All 11 ray unit tests pass.

The native comparison runs from `integra/`.

```sh
RAY_REQUIRE_WIN=1 RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,integra_f32_entry,bevy_checked_entry,bevy_checked_repack_entry,entry_bevy_port_raw,entry_bevy_port_packed,entry_bevy_port_words cargo run --release --locked --manifest-path bench/Cargo.toml --bin ray_interval
```

## Production Bevy-style entry with overflow and subnormal handling (jet-dewt, 2026-11-18)

Native x86-64 entry now selects both slab planes by the direction sign.
It checks both products before reducing the interval. A nonfinite product
on an active axis or a NaN on any axis triggers the existing exceptional
path. Disjoint slabs stay disjoint when f32 subtraction would overflow, and a
real hit can still return a finite parameter after f64 division.

When the coordinates on a single active unit axis are zero or subnormal,
native entry can compute their differences entirely in integer units. When
all coordinates are small and the f32 reciprocals are normal and finite,
it computes exact products in f64 scaled units and rounds both extrema
before comparing them. This preserves the ordinary f32 rounding contract,
including subnormal touches. Cases outside these arithmetic shortcuts use
the general guarded path. The exact interval API still compares unrounded
f64 parameters.

The arena keeps the immediate pre-change native implementation as
`entry_before_bevy`. The benchmark gate still compares production with
both native Bevy bounds representations.

Both native implementations match the frozen entry bits on the validation
corpus and all 78,451 timing inputs. All 25 focused math and kernel tests
pass. Scalar and SIMD WASM each pass 551,807 independent oracle checks and
the native fixture's entry comparison.

In the Rust 1.100.0 release arena on the Core Ultra 9 275HX, each row uses 15
interleaved thread-CPU samples. Production wins all 12 subnormal rows against
the faster Bevy representation, with medians 6–15× faster than the prior
implementation. The strict native gate exits 1 with 39 misses of the performance
target, compared with 27 for the previous implementation in the same run.
The subnormal Bevy timings have wide dispersion on this host.

Selected medians ± MAD are in ns/query.

| Workload | Queries | Previous native | Guarded Bevy-style entry | Faster Bevy representation |
|---|---:|---:|---:|---:|
| tangent | 1 | 3.892 ± 0.241 | 4.955 ± 0.373 | 2.551 ± 0.145 |
| mixed | 4096 | 2.292 ± 0.137 | 3.027 ± 0.223 | 2.504 ± 0.065 |
| subnormal | 4096 | 50.461 ± 5.634 | 4.614 ± 0.307 | 9.925 ± 5.615 |
| subnormal_offset | 4096 | 51.636 ± 7.351 | 4.506 ± 0.524 | 6.940 ± 3.369 |
| subnormal_3d | 4096 | 56.670 ± 5.875 | 5.751 ± 0.296 | 10.979 ± 3.740 |
| subnormal_zero_lower | 4096 | 54.006 ± 6.126 | 5.633 ± 0.312 | 16.211 ± 4.247 |

The native comparison runs from `integra/`.

```sh
RAY_REQUIRE_WIN=1 RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,entry_before_bevy,integra_f32_entry cargo run --release --locked --manifest-path bench/Cargo.toml --bin ray_interval
```

## No call sites, leaf-shaped candidates and Bevy at the same guarantee (rug-pzd4, 2026-11-24)

**Still below the bar; production is unchanged.** Production loses 39 of the 51 native rows
that Bevy's raw API can run and wins the 12 subnormal rows. Against Bevy's kernel held to
the same guarantee, it wins 45 of 57 rows and loses the 12 ordinary single-query rows by
0.06–0.30 ns.

**`Aabb::ray_entry` has no callers.** Outside its unit test and this bench, nothing in
`crates/` or `games/` calls `Aabb::ray_entry` or `integra_math::ray::entry`. The BVH does
not use it either. `HullIndex::hit` tests its four child boxes with the conservative padded
slabs in `crates/spatial/src/slabs.rs`, which take one reciprocal per ray. That is Bevy's
`RayCast3d` shape: set up once, then many boxes. The exact leaf test is `Aabb::ray`, through
`Segment::crosses`. The game's direct box casts call `Aabb::ray` or `Hull::ray` as well. A
per-call Bevy-style entry therefore matches no call site. The comparisons that matter to
callers are `ray_box` (node test, reciprocal per ray) and `ray_interval` (exact leaf). With
no caller the row costs nothing, so the open choices are to keep the API under this row or
remove it.

Bevy at the same guarantee is `bevy_checked_entry`: Bevy 0.20.1's sign-selected slabs with
one finite-and-ordered mask test, retrying any failure through `integra_math::ray::entry`.
On subnormal inputs it takes the hardware's denormal assists, as raw Bevy does. The
leaf-shaped candidates (`ray_interval/entry_leaf.rs`) inline every exceptional path into
the caller's loop, so the loop makes no call and saves no callee-saved registers. Mode bits
skip the subnormal prefix, derive the per-lane limit with one subtraction, or drop the
reversed-bounds exchange (ordered bounds only, as `ray_entry` documents). Each matches the
frozen entry bits on the validation corpus and on all timing inputs. None is enough:

- Prefix kept (`entry_leaf_sub`): the exceptional code inlined in the loop costs more than
  the call it saves. It is 0.6–0.7 ns slower than production on ordinary single queries
  and 0.15–0.25 ns slower in batches.
- Ordered only, no prefix (`entry_leaf_ordered_nosmall`): it beats raw Bevy on most batch
  rows, but mostly by less than the MADs (mixed/4,096 2.217 vs 2.258; boundary/4,096 is the
  exception at 1.836 vs 2.242). It still trails raw Bevy by 0.06–0.33 ns on single queries
  and by 1.1–1.4 ns on tangent rays, whose plane products
  are 0 × ∞ and take the retry. Without the prefix, subnormal rows cost about 60 ns, like
  Bevy, against production's 3.5–5.5 ns.

The remaining gap to raw Bevy is the guard. Raw Bevy returns wrong answers or slow assists
where production retries. Its fast path is the same reciprocal, two products and reduction,
with no test of the products.

2026-11-24, Core Ultra 9 275HX, Rust 1.100.0 release arena (thin LTO, one codegen unit),
15 interleaved thread-CPU samples per row, under `quiet --pin 2` on cores 12 and 14. Before
it started, 0.5 of 16 cores were busy (load 0.1), and the rest of the machine kept 0.8
cores busy while it ran. Medians ± MAD in ns/query. Stationary and point rows are outside
Bevy's direction contract (—).

| Workload | Queries | Production | Bevy (stored `Aabb3d`) | Bevy (repacked) | Bevy at the same guarantee | Leaf, subnormal prefix | Leaf, ordered only, no prefix |
|---|---:|---:|---:|---:|---:|---:|---:|
| miss | 1 | 3.271 ± 0.078 | 2.611 ± 0.059 | 2.655 ± 0.027 | 3.206 ± 0.069 | 3.926 ± 0.081 | 2.675 ± 0.034 |
| mixed | 1 | 3.263 ± 0.082 | 2.477 ± 0.041 | 2.566 ± 0.054 | 3.151 ± 0.088 | 3.960 ± 0.044 | 2.742 ± 0.035 |
| hit | 1 | 3.326 ± 0.063 | 2.564 ± 0.062 | 2.611 ± 0.075 | 3.204 ± 0.050 | 3.904 ± 0.041 | 2.690 ± 0.047 |
| parallel | 1 | 3.312 ± 0.053 | 2.542 ± 0.044 | 2.626 ± 0.032 | 3.164 ± 0.031 | 3.909 ± 0.052 | 2.739 ± 0.070 |
| planar | 1 | 3.303 ± 0.108 | 2.534 ± 0.048 | 2.603 ± 0.018 | 3.204 ± 0.060 | 3.949 ± 0.037 | 2.767 ± 0.073 |
| stationary | 1 | 3.238 ± 0.064 | — | — | 3.174 ± 0.038 | 3.929 ± 0.043 | 2.706 ± 0.058 |
| inside | 1 | 3.305 ± 0.083 | 2.550 ± 0.050 | 2.638 ± 0.069 | 3.143 ± 0.044 | 3.887 ± 0.041 | 2.656 ± 0.056 |
| boundary | 1 | 3.470 ± 0.064 | 2.534 ± 0.027 | 2.628 ± 0.073 | 4.737 ± 0.072 | 3.841 ± 0.046 | 2.867 ± 0.106 |
| tangent | 1 | 4.487 ± 0.048 | 2.545 ± 0.049 | 2.682 ± 0.064 | 6.213 ± 0.124 | 4.653 ± 0.086 | 3.935 ± 0.073 |
| thin | 1 | 3.274 ± 0.092 | 2.523 ± 0.040 | 2.630 ± 0.053 | 3.173 ± 0.080 | 3.928 ± 0.089 | 2.712 ± 0.092 |
| subnormal | 1 | 4.615 ± 0.100 | 59.921 ± 1.229 | 59.717 ± 1.417 | 60.182 ± 0.782 | 4.515 ± 0.064 | 59.659 ± 1.611 |
| subnormal_offset | 1 | 4.551 ± 0.080 | 61.054 ± 0.678 | 60.375 ± 0.730 | 60.398 ± 1.117 | 4.521 ± 0.048 | 59.837 ± 1.102 |
| subnormal_3d | 1 | 5.462 ± 0.095 | 59.855 ± 1.085 | 59.263 ± 0.850 | 60.617 ± 0.681 | 5.933 ± 0.054 | 60.832 ± 0.551 |
| zero_lower | 1 | 3.213 ± 0.074 | 2.533 ± 0.034 | 2.650 ± 0.054 | 3.081 ± 0.035 | 3.927 ± 0.059 | 2.694 ± 0.095 |
| subnormal_zero_lower | 1 | 5.385 ± 0.094 | 59.941 ± 1.185 | 60.318 ± 1.468 | 59.452 ± 1.219 | 5.958 ± 0.107 | 60.951 ± 0.513 |
| corner | 1 | 3.309 ± 0.071 | 2.512 ± 0.081 | 2.616 ± 0.047 | 3.172 ± 0.052 | 3.946 ± 0.047 | 2.704 ± 0.055 |
| edge | 1 | 3.351 ± 0.109 | 2.539 ± 0.046 | 2.571 ± 0.051 | 3.047 ± 0.055 | 3.956 ± 0.045 | 2.714 ± 0.052 |
| point | 1 | 4.431 ± 0.026 | — | — | 6.155 ± 0.031 | 4.648 ± 0.061 | 3.842 ± 0.087 |
| away | 1 | 3.228 ± 0.088 | 2.567 ± 0.080 | 2.604 ± 0.064 | 3.107 ± 0.068 | 3.939 ± 0.046 | 2.747 ± 0.071 |
| miss | 32 | 2.625 ± 0.029 | 2.212 ± 0.028 | 2.279 ± 0.009 | 2.750 ± 0.048 | 2.771 ± 0.058 | 2.184 ± 0.025 |
| mixed | 32 | 2.570 ± 0.033 | 2.221 ± 0.033 | 2.274 ± 0.054 | 2.772 ± 0.075 | 2.754 ± 0.054 | 2.185 ± 0.029 |
| hit | 32 | 2.635 ± 0.010 | 2.240 ± 0.027 | 2.270 ± 0.041 | 2.752 ± 0.060 | 2.871 ± 0.027 | 2.144 ± 0.038 |
| parallel | 32 | 2.649 ± 0.046 | 2.239 ± 0.016 | 2.274 ± 0.024 | 2.768 ± 0.057 | 2.804 ± 0.096 | 2.182 ± 0.014 |
| planar | 32 | 2.663 ± 0.043 | 2.254 ± 0.022 | 2.263 ± 0.020 | 2.765 ± 0.089 | 2.879 ± 0.073 | 2.203 ± 0.051 |
| stationary | 32 | 2.636 ± 0.066 | — | — | 2.831 ± 0.073 | 2.813 ± 0.061 | 2.205 ± 0.023 |
| inside | 32 | 2.662 ± 0.025 | 2.259 ± 0.027 | 2.292 ± 0.022 | 2.780 ± 0.039 | 2.817 ± 0.043 | 2.169 ± 0.021 |
| boundary | 32 | 2.306 ± 0.073 | 2.244 ± 0.033 | 2.284 ± 0.036 | 4.432 ± 0.095 | 2.627 ± 0.047 | 1.960 ± 0.028 |
| tangent | 32 | 3.880 ± 0.055 | 2.278 ± 0.044 | 2.278 ± 0.056 | 5.925 ± 0.127 | 3.991 ± 0.068 | 3.460 ± 0.060 |
| thin | 32 | 2.653 ± 0.075 | 2.239 ± 0.031 | 2.292 ± 0.017 | 2.791 ± 0.082 | 2.812 ± 0.027 | 2.208 ± 0.038 |
| subnormal | 32 | 3.543 ± 0.069 | 58.621 ± 1.923 | 58.342 ± 1.281 | 60.364 ± 0.942 | 3.708 ± 0.045 | 60.146 ± 1.846 |
| subnormal_offset | 32 | 3.590 ± 0.028 | 59.488 ± 1.038 | 58.564 ± 1.060 | 59.427 ± 1.036 | 3.712 ± 0.022 | 60.024 ± 1.394 |
| subnormal_3d | 32 | 5.041 ± 0.070 | 60.312 ± 0.702 | 59.033 ± 1.341 | 58.914 ± 1.193 | 5.338 ± 0.129 | 60.415 ± 1.044 |
| zero_lower | 32 | 2.643 ± 0.037 | 2.252 ± 0.025 | 2.320 ± 0.035 | 2.785 ± 0.063 | 2.818 ± 0.067 | 2.239 ± 0.034 |
| subnormal_zero_lower | 32 | 5.000 ± 0.058 | 59.661 ± 0.612 | 60.205 ± 0.408 | 60.065 ± 0.866 | 5.345 ± 0.068 | 61.088 ± 1.227 |
| corner | 32 | 2.722 ± 0.052 | 2.250 ± 0.025 | 2.265 ± 0.033 | 2.778 ± 0.090 | 2.841 ± 0.033 | 2.209 ± 0.033 |
| edge | 32 | 2.647 ± 0.025 | 2.266 ± 0.038 | 2.240 ± 0.041 | 2.864 ± 0.033 | 2.804 ± 0.033 | 2.150 ± 0.047 |
| point | 32 | 3.826 ± 0.045 | — | — | 5.927 ± 0.165 | 4.008 ± 0.071 | 3.437 ± 0.055 |
| away | 32 | 2.661 ± 0.028 | 2.213 ± 0.046 | 2.271 ± 0.028 | 2.762 ± 0.032 | 2.813 ± 0.086 | 2.166 ± 0.027 |
| miss | 4,096 | 2.660 ± 0.029 | 2.236 ± 0.032 | 2.307 ± 0.035 | 2.786 ± 0.045 | 2.844 ± 0.080 | 2.211 ± 0.023 |
| mixed | 4,096 | 2.653 ± 0.086 | 2.258 ± 0.028 | 2.265 ± 0.027 | 2.781 ± 0.062 | 2.845 ± 0.069 | 2.217 ± 0.040 |
| hit | 4,096 | 2.659 ± 0.034 | 2.249 ± 0.031 | 2.308 ± 0.050 | 2.784 ± 0.029 | 2.846 ± 0.085 | 2.215 ± 0.032 |
| parallel | 4,096 | 2.670 ± 0.031 | 2.263 ± 0.035 | 2.314 ± 0.037 | 2.815 ± 0.066 | 2.853 ± 0.095 | 2.293 ± 0.054 |
| planar | 4,096 | 2.665 ± 0.102 | 2.224 ± 0.040 | 2.292 ± 0.040 | 2.769 ± 0.065 | 2.835 ± 0.075 | 2.201 ± 0.038 |
| stationary | 4,096 | 2.647 ± 0.067 | — | — | 2.771 ± 0.071 | 2.830 ± 0.079 | 2.216 ± 0.022 |
| inside | 4,096 | 2.636 ± 0.074 | 2.257 ± 0.025 | 2.270 ± 0.037 | 2.790 ± 0.023 | 2.898 ± 0.065 | 2.205 ± 0.024 |
| boundary | 4,096 | 2.304 ± 0.034 | 2.242 ± 0.033 | 2.276 ± 0.030 | 4.332 ± 0.055 | 2.517 ± 0.017 | 1.836 ± 0.040 |
| tangent | 4,096 | 3.845 ± 0.045 | 2.246 ± 0.027 | 2.286 ± 0.046 | 5.907 ± 0.096 | 3.913 ± 0.050 | 3.354 ± 0.073 |
| thin | 4,096 | 2.724 ± 0.064 | 2.255 ± 0.041 | 2.308 ± 0.023 | 2.870 ± 0.074 | 2.854 ± 0.092 | 2.235 ± 0.032 |
| subnormal | 4,096 | 3.574 ± 0.067 | 60.412 ± 0.910 | 59.716 ± 0.937 | 58.873 ± 0.778 | 3.638 ± 0.058 | 60.260 ± 1.160 |
| subnormal_offset | 4,096 | 3.597 ± 0.076 | 58.624 ± 1.307 | 58.931 ± 1.139 | 59.915 ± 1.073 | 3.662 ± 0.058 | 60.268 ± 1.168 |
| subnormal_3d | 4,096 | 4.898 ± 0.057 | 59.772 ± 1.250 | 58.892 ± 1.279 | 58.740 ± 1.089 | 5.129 ± 0.090 | 60.250 ± 1.196 |
| zero_lower | 4,096 | 2.639 ± 0.074 | 2.221 ± 0.035 | 2.316 ± 0.018 | 2.846 ± 0.064 | 2.825 ± 0.047 | 2.236 ± 0.026 |
| subnormal_zero_lower | 4,096 | 4.871 ± 0.134 | 59.448 ± 1.217 | 58.981 ± 1.178 | 58.936 ± 1.070 | 5.274 ± 0.100 | 60.080 ± 0.784 |
| corner | 4,096 | 2.647 ± 0.043 | 2.269 ± 0.025 | 2.295 ± 0.018 | 2.755 ± 0.048 | 2.832 ± 0.050 | 2.202 ± 0.054 |
| edge | 4,096 | 2.680 ± 0.054 | 2.260 ± 0.084 | 2.293 ± 0.025 | 2.822 ± 0.048 | 2.855 ± 0.051 | 2.225 ± 0.034 |
| point | 4,096 | 3.868 ± 0.047 | — | — | 5.805 ± 0.155 | 3.789 ± 0.047 | 3.312 ± 0.063 |
| away | 4,096 | 2.687 ± 0.096 | 2.242 ± 0.039 | 2.298 ± 0.021 | 2.795 ± 0.088 | 2.829 ± 0.072 | 2.209 ± 0.014 |

```sh
cd integra/bench
RAY_ENGINES=bevy_f32_entry,bevy_repack_entry,bevy_checked_entry,integra_f32_entry,entry_leaf_sub,entry_leaf_ordered_nosmall cargo run --release --bin ray_interval
```

## Removed for having no caller (rug-pzd4, 2026-11-24)

**`Aabb::ray_entry` and `integra_math::ray::entry` no longer exist.** Nothing in `crates/`
or `games/` called them; their only users were their own tests and the `ray_interval` bench. Under the workspace's no-legacy rule, an unused API is deleted
rather than kept below the bar. Every caller that casts against a box uses the exact
interval (`Aabb::ray`, `Hull::ray`) or the BVH's conservative node test (`slabs.rs`), and
the entry-only callers chose the exact contract. The `ray_interval` bench keeps the
intervals and Bevy's f32 entry as the cheaper reference, checked against the frozen entry in
`ray_interval/entry_previous.rs`. The research above stays as the record for anyone who
brings an f32 entry back. Its code and commands are in history:
`git log -1 --diff-filter=D -- integra/crates/math/src/ray/entry.rs` names the commit that
removed it, and that commit's parent has the API, the candidates and the bench engines
these sections time.
