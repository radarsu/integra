# Rotation arc

Write-ups of `Quat::from_rotation_arc`: exact opposition in WASM and natively, tiny-cross arithmetic, coordinate reversals and underflow research.

## Rotation arc: exact opposition in WASM (amber-9quj)

WASM now reuses its already computed f64 cross product when the directions are exactly
opposite. It returns the same deterministic perpendicular axis with the same f64
normalization, avoiding a second validity check, both length calculations and another cross
product in the precise fallback. A nonzero cross product whose f32 square underflows still
uses the full fallback. Native retains its original arithmetic and control flow: applying
this layout there, and a separate early exact-negation shortcut, regressed other workloads.
No output bits, axis choices, numerical tolerances or input-validity rules change.

The arena now distinguishes `opposite_exact` (`to = -from`, after scaling) from
`antiparallel` (directions scaled independently, leaving rounding-sized residuals).
It checks direction error < 2e-6, squared-norm error < 5e-7 and half-angle scalar error < 1e-6
before timing, and marks failures explicitly. Bevy's f32 API fails this accuracy contract:
worst direction errors are 2.21e-5 on `wide`, 8.68e-4 on `near`, 0.0233 on `opposed`,
and 2.0 on both opposite distributions. Its double API resolves near opposition, but also
returns identity for some exactly opposite inputs when its rounded dot misses the strict
singularity threshold. `Bevy f64 checked` adds integra's f32 input-validity rule and repairs
that zero-cross case using Bevy's own perpendicular-vector/axis-angle APIs. It meets the
accuracy checks. The bare APIs remain measured; their cheaper results are not equivalent.

2026-11-11, Intel Core Ultra 9 275HX, Rust 1.99.1, shipping release profiles (thin LTO,
one codegen unit), WASM SIMD, Node 24.22.1/V8. Median ± MAD, ns/rotation, 15 interleaved
samples, at least 20 ms native and 80 ms WASM thread CPU time per sample. Inputs and outputs
are preallocated; every side pays input setup/normalization and all four output stores.
WASM repetitions stay inside the module, including one-query batches. The shared machine
was busy: interpret small native differences against their dispersion. Native production and
the frozen precise baseline execute the same algorithm; their small timing differences are
not an optimization claim. Native uses the actual release-mode model and pinned Bevy APIs.

Native (`†` fails that dataset's validation corpus):

| Workload | Queries | Frozen precise | Retained native | Bevy f32 | Bevy f64 | Bevy f64 checked |
|---|---:|---:|---:|---:|---:|---:|
| wide | 1 | 4.083 ± 0.257 | 4.068 ± 0.372 | 5.238 ± 0.481 † | 7.724 ± 0.594 | 8.519 ± 0.800 |
| wide | 32 | 4.154 ± 0.334 | 3.734 ± 0.420 | 4.462 ± 0.330 † | 8.830 ± 0.955 | 8.706 ± 0.957 |
| wide | 4096 | 3.719 ± 0.256 | 3.644 ± 0.154 | 4.768 ± 0.393 † | 7.722 ± 0.634 | 11.510 ± 1.253 |
| near | 1 | 4.196 ± 0.496 | 4.035 ± 0.310 | 5.389 ± 0.740 † | 8.592 ± 0.729 | 8.073 ± 0.564 |
| near | 32 | 4.476 ± 0.218 | 4.484 ± 0.150 | 6.804 ± 0.394 † | 10.336 ± 0.509 | 11.056 ± 0.483 |
| near | 4096 | 4.244 ± 0.605 | 3.869 ± 0.318 | 4.991 ± 0.406 † | 8.346 ± 1.261 | 8.862 ± 1.114 |
| opposed | 1 | 5.764 ± 0.370 | 6.181 ± 0.459 | 5.126 ± 0.731 † | 8.940 ± 0.884 | 11.884 ± 1.331 |
| opposed | 32 | 6.500 ± 0.217 | 6.661 ± 0.254 | 5.526 ± 0.289 † | 9.760 ± 0.853 | 12.125 ± 1.480 |
| opposed | 4096 | 5.779 ± 0.466 | 6.553 ± 0.430 | 5.474 ± 0.851 † | 8.727 ± 0.909 | 11.079 ± 1.222 |
| antiparallel | 1 | 5.489 ± 0.256 | 5.726 ± 0.266 | 4.259 ± 0.309 † | 5.561 ± 0.360 | 6.948 ± 0.541 |
| antiparallel | 32 | 5.403 ± 0.380 | 5.253 ± 0.303 | 4.168 ± 0.328 † | 6.449 ± 0.400 | 8.825 ± 1.235 |
| antiparallel | 4096 | 5.314 ± 0.162 | 5.245 ± 0.115 | 4.018 ± 0.081 † | 6.448 ± 0.490 | 8.926 ± 0.611 |
| opposite_exact | 1 | 9.144 ± 0.396 | 9.218 ± 0.456 | 4.051 ± 0.249 † | 5.832 ± 0.276 † | 7.608 ± 0.572 |
| opposite_exact | 32 | 9.893 ± 0.646 | 9.632 ± 0.542 | 4.927 ± 0.371 † | 6.696 ± 0.641 † | 8.767 ± 0.927 |
| opposite_exact | 4096 | 10.243 ± 0.590 | 9.801 ± 0.841 | 4.826 ± 0.567 † | 6.641 ± 0.920 † | 8.662 ± 0.632 |

WASM against the actual JavaScript APIs (the `three_f32` and `playcanvas_f32` native arena
entries are only algorithm probes). `†` fails the full 4,096-query fixture's accuracy check;
all reference timing inputs meet the APIs' normalized-direction precondition.

| Workload | Queries | Frozen WASM | Integra WASM | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| wide | 1 | 4.081 ± 0.000 | 4.076 ± 0.001 | 13.355 ± 0.003 | 14.018 ± 0.005 |
| wide | 32 | 4.077 ± 0.001 | 4.073 ± 0.004 | 13.350 ± 0.002 | 13.735 ± 0.002 |
| wide | 4096 | 4.194 ± 0.001 | 4.054 ± 0.003 | 13.341 ± 0.002 | 14.015 ± 0.006 |
| near | 1 | 4.080 ± 0.002 | 4.053 ± 0.001 | 13.349 ± 0.002 | 13.352 ± 0.004 |
| near | 32 | 4.054 ± 0.000 | 4.000 ± 0.000 | 13.288 ± 0.002 | 14.019 ± 0.002 |
| near | 4096 | 4.005 ± 0.000 | 4.074 ± 0.001 | 13.347 ± 0.019 | 13.720 ± 0.004 |
| opposed | 1 | 6.009 ± 0.007 | 5.725 ± 0.002 | 12.589 ± 0.002 † | 14.018 ± 0.002 |
| opposed | 32 | 5.672 ± 0.001 | 5.722 ± 0.001 | 13.160 ± 0.007 † | 14.491 ± 0.718 |
| opposed | 4096 | 5.674 ± 0.001 | 5.723 ± 0.002 | 16.022 ± 0.003 † | 14.006 ± 0.002 |
| antiparallel | 1 | 6.008 ± 0.002 | 5.725 ± 0.002 | 12.587 ± 0.002 | 12.589 ± 0.003 |
| antiparallel | 32 | 5.758 ± 0.001 | 5.722 ± 0.001 | 13.349 ± 0.003 | 13.347 ± 0.179 |
| antiparallel | 4096 | 5.477 ± 0.004 | 5.667 ± 0.001 | 16.008 ± 0.759 | 19.071 ± 0.009 |
| opposite_exact | 1 | 8.565 ± 0.014 | 6.669 ± 0.002 | 12.683 ± 0.001 | 12.688 ± 0.003 † |
| opposite_exact | 32 | 8.152 ± 0.002 | 6.579 ± 0.001 | 13.160 ± 0.003 | 13.350 ± 0.013 † |
| opposite_exact | 4096 | 9.059 ± 0.001 | 6.673 ± 0.002 | 16.007 ± 0.007 | 17.166 ± 0.078 † |

Exact-opposite WASM improves 19–26%, and every WASM fixture beats the faster external
engine. Ordinary-workload changes are small but not uniformly favorable: `near/4,096`
moves 4.005 → 4.074 ns, and `antiparallel/4,096` moves 5.477 → 5.667 ns. These changes
are retained alongside the larger exact-opposition saving; no native variant is retained.
The remaining native exact-opposition loss stays under [*Below the bar*](../OPTIMIZATIONS.md#below-the-bar).

Research retained [Eisele's homogeneous/rationalized construction](https://raw.org/math/algebra/quaternion-from-two-vectors/)
and compared the existing Möller–Hughes, Melax, Gram-determinant, full-f64 and refined-rsqrt
candidates. Two additional candidates replace the near-opposite scalar with an alternating
series for `2/(sqrt(1+u)+1)`, or its leading term on a tighter angular interval. All remain
executable in the arena. Selected first-run native probes, against the frozen precise baseline:

| Candidate | Evidence / rejection |
|---|---|
| Full f64 construction | `wide/4,096`: 5.235 ± 0.071 vs 3.320 ± 0.029 ns; `opposite_exact`: 10.609 ± 0.290 vs 8.125 ± 0.176. |
| Gram determinant / analytic normalization | `wide/4,096`: 3.900 / 3.855 vs 3.320 ns; exact opposition: 11.363 / 11.413 vs 8.125. |
| Refined rsqrt | f32 refinement exceeds the 5e-7 norm-error limit (5.38e-7). f64 refinement: `wide/4,096` 4.325 vs 3.320 ns. |
| Rational series / leading term | `opposed/4,096`: 14.658 / 12.853 vs 4.727 ns, despite passing accuracy checks. |
| Closed homogeneous / Melax / matrix conversion | On `wide`, direction errors reach 0.00960 / 0.00351 / 0.00172. The first two also produce non-finite opposite results. |
| WASM's double-temporary layout on native | With forced inlining, `opposed/4,096`: 8.916 ± 0.079 vs 4.742 ± 0.036 ns. Without it, aggregate calls made even `wide/4,096` 19.123 vs 3.320 ns. |
| Native early exact-negation branch | Exact/4,096 improved 8.259 → 3.812 ns, but `opposed/4,096` regressed 5.718 → 12.900 ns. Rejected. |

Validation: 520,480 native inputs (100,000 independent cases plus every timed input per
distribution), bit-identical to the frozen precise implementation, with independent f64
rotation/angle/norm checks. Four focused model tests pass, including the existing 200,000-case
magnitude sweep and the new underflow-axis case. WASM passes 100,012 independent JS oracle
and previous-bit checks, plus 40,960 native-output comparisons across both WASM engines.
The final WASM artifact was revalidated; every standard binary section, including code and
data, matches the timed artifact. Formatting, JS syntax and diff checks pass. No scoreboard
guards change: this standalone arena is outside `guards.json`.

Reproduce from the repository root:

```sh
cargo run --release --manifest-path bench/Cargo.toml --bin rotation_arc -- /tmp/rotation-arc-fixture.json > /tmp/rotation-arc-native.csv
cargo build --release --target wasm32-unknown-unknown -p integra-model
rustc --edition 2024 --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=3 -C lto=thin -C codegen-units=1 -C target-feature=+simd128 -L dependency=target/wasm32-unknown-unknown/release/deps -L dependency=target/release/deps --extern integra_model="$(printf '%s' target/wasm32-unknown-unknown/release/deps/libintegra_model-*.rlib)" --extern integra_math="$(printf '%s' target/wasm32-unknown-unknown/release/deps/libintegra_math-*.rlib)" bench/src/bin/rotation_arc/wasm.rs -o /tmp/rotation-arc.wasm
node bench/js/rotation_arc.mjs /tmp/rotation-arc-fixture.json /tmp/rotation-arc.wasm /work/refs/three.js /work/refs/engine > /tmp/rotation-arc-web.jsonl
```

`ARC_ENGINES=integra,previous_precise,bevy,bevy_f64,bevy_f64_checked` selects the principal
native comparison. `ARC_VALIDATE_ONLY=1` runs correctness checks and optional fixture export
without timing (supported by both the native binary and JS arena).

## Rotation arc: native exact opposition and Bevy's passing subsets

The x86-64 implementation now tests its f64 cross product for exact zero **before**
rounding it to f32. Exact opposition can return the existing deterministic perpendicular
without entering the general precise fallback. This covers unequal-length opposite inputs,
including axis-aligned reversals. Explicit SIMD packing of the result and forced inlining
keep LLVM's ordinary-path vectorization; a plain aggregate-return variant was slower.
The f64 normalization, axis choice, signed output bits, input-validity rules and all error
limits are retained. Nonzero crosses, including crosses whose f32 squares underflow, retain
their full precise path. Other native architectures and the WASM path keep their existing
control flow.

2026-11-11, same hardware/toolchain and release settings as above. Median ± MAD,
ns/rotation, 15 rotating-order samples of at least 20 ms thread CPU time. The actual model
crate is rebuilt and linked into the arena. The nine workloads include unequal-length
binary-scaled reversals, axis-aligned reversals, nonzero-cross underflow and a shuffled
mixture of ordinary/near-opposite/equal- and unequal-length opposite inputs.

| Workload | Queries | Frozen native | Integra native | Bevy f64 checked |
|---|---:|---:|---:|---:|
| wide | 1 | 4.666 ± 0.323 | 5.085 ± 0.224 | 12.262 ± 0.797 |
| wide | 32 | 4.107 ± 0.442 | 4.211 ± 0.110 | 10.823 ± 0.703 |
| wide | 4096 | 4.188 ± 0.261 | 4.422 ± 0.149 | 15.938 ± 2.095 |
| near | 1 | 5.002 ± 0.375 | 4.963 ± 0.165 | 10.848 ± 1.293 |
| near | 32 | 5.233 ± 0.176 | 4.620 ± 0.213 | 13.314 ± 1.784 |
| near | 4096 | 5.065 ± 0.360 | 4.576 ± 0.112 | 12.807 ± 1.954 |
| opposed | 1 | 7.365 ± 0.629 | 6.692 ± 0.240 | 15.382 ± 1.929 |
| opposed | 32 | 6.079 ± 0.378 | 5.905 ± 0.381 | 9.770 ± 0.700 |
| opposed | 4096 | 6.072 ± 0.585 | 5.956 ± 0.173 | 11.466 ± 1.324 |
| antiparallel | 1 | 5.401 ± 0.304 | 5.590 ± 0.121 | 7.436 ± 0.539 |
| antiparallel | 32 | 5.225 ± 0.420 | 5.649 ± 0.144 | 7.827 ± 0.460 |
| antiparallel | 4096 | 5.755 ± 0.687 | 5.708 ± 0.352 | 10.926 ± 3.373 |
| opposite_exact | 1 | 9.827 ± 0.764 | 6.242 ± 0.346 | 8.957 ± 1.462 |
| opposite_exact | 32 | 10.246 ± 0.779 | 6.460 ± 0.272 | 10.594 ± 1.434 |
| opposite_exact | 4096 | 10.855 ± 0.490 | 6.669 ± 0.232 | 9.719 ± 1.000 |
| opposite_scaled | 1 | 10.039 ± 0.522 | 6.605 ± 0.363 | 10.045 ± 1.815 |
| opposite_scaled | 32 | 10.839 ± 1.027 | 6.780 ± 0.300 | 10.140 ± 1.712 |
| opposite_scaled | 4096 | 10.727 ± 1.193 | 6.951 ± 0.510 | 9.699 ± 0.912 |
| opposite_axes | 1 | 9.412 ± 0.807 | 6.126 ± 0.250 | 7.490 ± 0.401 |
| opposite_axes | 32 | 8.520 ± 0.515 | 5.641 ± 0.189 | 7.029 ± 0.353 |
| opposite_axes | 4096 | 9.588 ± 0.489 | 6.306 ± 0.152 | 8.466 ± 0.751 |
| underflow | 1 | 18.689 ± 5.474 | 13.958 ± 4.341 | 8.878 ± 2.127 |
| underflow | 32 | 15.590 ± 3.637 | 16.448 ± 5.906 | 16.285 ± 6.025 |
| underflow | 4096 | 23.214 ± 7.392 | 21.305 ± 3.658 | 22.646 ± 10.108 |
| shuffled | 1 | 5.657 ± 0.281 | 5.043 ± 0.119 | 16.482 ± 1.753 |
| shuffled | 32 | 8.673 ± 0.382 | 6.813 ± 0.458 | 15.160 ± 2.405 |
| shuffled | 4096 | 9.697 ± 0.598 | 6.841 ± 0.239 | 13.735 ± 1.294 |

Exact reversals improve 36–39% for equal lengths, 34–38% for unequal lengths and 34–35%
for axis-aligned batches; all nine of those rows now beat corrected Bevy f64. Shuffled/4,096
improves 29%. Ordinary changes are not uniformly favorable: wide/1 is 4.666 → 5.085 ns,
wide/4,096 is 4.188 → 4.422, and antiparallel/32 is 5.225 → 5.649; the changes are small
against their dispersion but remain recorded. Underflow/1 still trails corrected Bevy,
13.958 vs 8.878 ns; /32 is approximately tied. This special case preserves the original
nonzero axis rather than snapping it to an arbitrary half turn.

The raw Bevy f32 API's winning cases are now investigated per input, rather than dismissed
by a whole-corpus failure flag. `ARC_BEVY_SUBSETS=1` classifies two separate 100,000-input
streams with the same independent direction/norm/half-angle oracle. It times the unchanged
APIs on identical preclassified passing and failing inputs, with classification outside the
timer. Sparse groups use their actual size; no input is duplicated to fill a 4,096-query
batch. These subsets describe measured inputs, not a runtime test that certifies arbitrary
future queries. The following are the largest passing batches from that separate run:

| Input family | Bevy passes / 200,000 | Pass rate | Timed passing inputs | Integra | Bevy f32 |
|---|---:|---:|---:|---:|---:|
| wide | 199,713 | 99.8565% | 4096 | 5.689 ± 0.283 | 6.938 ± 0.559 |
| near | 198,142 | 99.0710% | 4096 | 6.673 ± 0.453 | 9.506 ± 1.017 |
| opposed | 52 | 0.0260% | 27 | 7.186 ± 0.253 | 5.734 ± 0.380 |
| antiparallel | 199,854 | 99.9270% | 4096 | 7.718 ± 0.230 | 5.824 ± 0.521 |
| opposite_exact | 197,816 | 98.9080% | 4096 | 9.979 ± 0.218 | 7.909 ± 0.571 |
| opposite_scaled | 197,816 | 98.9080% | 4096 | 10.288 ± 0.591 | 9.317 ± 0.831 |

The shared machine's load/frequency changed between runs: compare engines within each row,
not absolute timings across the two tables. Integra wins the passing wide and near-identity
subsets; Bevy still wins the passing opposed, antiparallel and exact-opposite subsets.
Those are real measured wins under the stated error tolerances and stay below the bar.
In particular, 98.908% of exact reversals pass in Bevy, despite its full-corpus error of 2.0.

The pinned glam 0.34.3 implementation uses strict comparisons against
`1 - 2 * f32::EPSILON` after normalizing both inputs. Most opposite inputs take its cheaper
arbitrary-axis half-turn branch and satisfy the endpoint/norm/angle tolerances. Rounded
normalization can instead leave an exact-opposite pair on the regular zero-cross branch,
returning identity: 2,184/200,000 exact inputs here. Near-identity snapping explains its
1,858 identity failures. On the opposed stress corpus, only 52/200,000 outputs satisfy
all three error limits; near-opposite snapping or cancellation on the regular branch fails
the rest. Independently scaled antiparallel inputs pass 99.927% of the time, so this loss
cannot be waved away as a rare lucky input. Preserving integra's exact axis/output behavior
continues to cost more than Bevy's successful snapping path.

Additional native trials rejected before integration:

| Candidate | Evidence / rejection |
|---|---|
| Exact-negation shortcut only | Only equal-length reversals take the shortcut; scaled /4,096 remains 10.625 ± 0.376 vs frozen 11.257 ± 0.353 ns. The general singularity still needs attention. |
| Plain aggregate-return exact shortcut | Wide/4,096 4.066 ± 0.369 vs frozen 3.478 ± 0.175 ns. Explicit SIMD packing avoids this code-generation cost. |
| Combine early equality and late zero-cross checks | Exact/4,096 4.997 ± 0.155 ns and scaled 8.379 ± 0.205, but wide 4.023 vs 3.478 and opposed 5.411 vs 4.908 ns. |
| Early f32-zero-cross filter before the length square root | Wide/4,096 6.982 ± 0.317 vs frozen 3.478 ± 0.175 ns; rejected. A rounded zero also needs f64 confirmation. |

Validation covers 936,864 generated/timed inputs across nine workloads plus 2,962 explicit
validity, axis-threshold, signed-zero, extreme-magnitude and cross-underflow cases. Production
is bit-identical to the frozen native baseline throughout. The passing/failing census adds
1.2 million inputs across six families, with production checked against the same baseline.
All five focused model tests pass, including the new signed-zero/unequal-length axis
regression. WASM passes 100,012 independent oracle/previous-bit checks and 73,728 native-output
comparisons across both WASM engines. Every standard binary section, including code and data,
is identical to the previously timed WASM artifact. Formatting and diff checks pass. No guard
floors change.

Reproduce the native table using
`ARC_ENGINES=integra,previous_precise,bevy,bevy_f64_checked cargo run --release --manifest-path bench/Cargo.toml --bin rotation_arc`.
For the passing/failing census and timings, add `ARC_BEVY_SUBSETS=1` and
`ARC_DATASETS=wide,near,opposed,antiparallel,opposite_exact,opposite_scaled`;
`ARC_ENGINES=integra,bevy` selects the focused subset comparison. Unknown engine/dataset
names are rejected. `ARC_VALIDATE_ONLY=1` skips timing. Optional WASM fixture export keeps
only the original 4,096-input groups, not sparse diagnostic subsets.

## Rotation arc: avoid tiny-cross arithmetic in f32 (glass-9xzr, 2026-11-18)

On x86-64 and WASM, the near-opposition branch now combines the magnitude bits of
the f64 cross-product components. Zero selects the existing deterministic half-turn
axis. A combined magnitude below `2^-64` bounds each rounded f32 component by
`2^-64`, so their squared length is below the smallest normal f32. The branch skips
the f32 products and reuses the f64 cross in the precise normalization. Cross
products near the cutoff still use the original f32 squared-length check.

The kernel keeps Eisele's homogeneous construction and the existing rationalized
scalar. The optimization avoids the slow subnormal operations while retaining
gradual underflow, signed zeros and the nonzero rotation axis. An out-of-line
version with three floating-point comparisons took 20.816 ± 0.163 ns at
`underflow_dense/4096` and raised `underflow/4096` to 21.974 ± 0.622 ns from
8.203 ± 0.137 ns in the older frozen kernel. The inlined bit check was faster.
[Eisele's derivation](https://raw.org/math/algebra/quaternion-from-two-vectors/),
[Intel's denormal performance note](https://www.intel.com/content/www/us/en/docs/onemkl/developer-guide-linux/2024-1/operating-on-denormals.html).

Native medians ± MAD, ns/query, Core Ultra 9 275HX, Rust 1.100.0 with thin LTO.
The Bevy column uses the fastest of the pinned f32, f64 and checked f64 APIs
that meets the arena's direction, norm and half-angle limits for the row.

| Workload | Queries | Frozen native | Integra native | Fastest passing Bevy |
|---|---:|---:|---:|---:|
| wide | 4096 | 3.890 ± 0.110 | 3.895 ± 0.062 | 8.469 ± 0.355 (f64) |
| opposed | 4096 | 8.977 ± 0.233 | 9.077 ± 0.272 | 7.518 ± 0.819 (f64) |
| antiparallel, Bevy f32 passing subset | 4096 | 9.527 ± 0.476 | 9.600 ± 0.500 | 3.883 ± 0.224 (f32) |
| underflow | 1 | 9.014 ± 0.677 | 8.132 ± 0.865 | 3.607 ± 0.081 (f32) |
| underflow_dense | 1 | 71.762 ± 0.637 | 8.241 ± 0.737 | 8.136 ± 1.292 (f64) |
| underflow_dense | 32 | 67.093 ± 5.497 | 7.473 ± 0.608 | 8.816 ± 1.290 (f64) |
| underflow_dense | 4096 | 56.435 ± 4.800 | 7.471 ± 0.173 | 7.489 ± 0.912 (f64) |
| underflow_dense, Bevy f32 passing subset | 4096 | 56.306 ± 5.306 | 7.393 ± 0.279 | 3.993 ± 0.284 (f32) |

Bevy still leads on 16 of 33 full-workload native medians and 34 of 56
subset medians. Sparse `underflow/4096` rose from 7.956 ± 0.134 to
9.236 ± 1.170 ns in the final run. In the initial run it fell from
10.136 ± 0.854 to 7.835 ± 0.294 ns. The dense-underflow improvement
held in both runs, and the open native losses keep rotation arc below the bar.
[Pinned glam f32 implementation](https://github.com/bitshifter/glam-rs/blob/0.33.12/src/f32/sse2/quat.rs#L344-L364).

WASM medians ± MAD, ns/query, Node 24.22.1 on a Core Ultra 9 275HX. The
`previous_wasm` column now freezes the implementation with the exact-opposition
shortcut. Both JavaScript APIs used the same directions and output stores.

| Workload | Queries | Frozen WASM | Integra WASM | Three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| underflow | 4096 | 14.676 ± 2.673 | 12.962 ± 3.806 | 14.502 ± 0.779 | 16.020 ± 1.524 |
| underflow_dense | 1 | 72.142 ± 2.664 | 8.009 ± 0.004 | 12.677 ± 0.651 | 14.418 ± 0.687 |
| underflow_dense | 32 | 73.092 ± 4.423 | 7.629 ± 0.002 | 12.628 ± 0.652 | 14.590 ± 0.005 |
| underflow_dense | 4096 | 72.185 ± 3.806 | 7.597 ± 0.002 | 17.163 ± 0.012 | 14.056 ± 0.006 |

Integra had the fastest median on all 33 WASM rows. Thirty had an
accuracy-qualified competitor. Both JavaScript APIs failed the full shuffled
fixture's accuracy check. The largest regression against frozen WASM was
`opposed/32`, from 6.314 ± 0.307 to 6.670 ± 0.331 ns, still ahead of
PlayCanvas at 16.249 ns. Three.js failed the opposed fixture's accuracy check.

The native arena validates 2.2 million generated inputs and 2,998 edge cases,
including signed zeros and 36 cases bracketing the cross-magnitude cutoff.
WASM matches the frozen bits on 100,012 independent oracle checks and agrees
with native on 45,056 fixture inputs for each WASM kernel. All five focused
model tests pass.

Run the native arena from `integra/` with the current frozen baseline and the
preclassified Bevy f32 subsets. The exported fixture contains the eleven main
workloads for `bench/js/rotation_arc.mjs`. Its WASM build uses the production
model crate and `+simd128`.

```sh
ARC_BEVY_SUBSETS=1 ARC_ENGINES=integra,previous_native,bevy,bevy_f64,bevy_f64_checked cargo run --release --locked --manifest-path bench/Cargo.toml --bin rotation_arc -- /tmp/rotation-arc-fixture.json
node bench/js/rotation_arc.mjs /tmp/rotation-arc-fixture.json /tmp/rotation-arc.wasm /work/refs/three.js /work/refs/engine
```

## Rotation arc: direct axis for native coordinate reversals (glass-9xzr, 2026-11-18)

Bevy normalizes the two inputs, then uses the dot product to select an identity,
a half-turn about a directly constructed perpendicular, or its regular
cross-and-normalize formula. Its f32 cutoffs can snap a nonzero turn to a half
turn about a different axis. For 200,000 sparse-underflow inputs, all three Bevy
variants passed the endpoint, norm and half-angle checks and none used the
original axis. On the opposed fixture, Bevy f32 preserved the axis on zero of
its 52 endpoint passes, while the two f64 variants preserved all 200,000 axes.
On exact reversals, Bevy f32 matched the existing perpendicular on 6 of its
197,816 endpoint-accurate outputs.
`ARC_AXIS_CENSUS=1` reports this check separately from the timing comparison.
[Pinned glam arc](https://github.com/bitshifter/glam-rs/blob/0.33.12/src/f32/sse2/quat.rs#L344-L364),
[Duff et al.'s orthonormal construction](https://jcgt.org/published/0006/01/01/).

The x86-64 kernel adopts the direct unit-axis construction for coordinate-axis
reversals with a validity guard. It uses Integra's axis choice and signed zeros.
When the target has a single tiny transverse component, exponent bounds identify
the original precise path and prove its f64 square roots round to the lengths of
the dominant terms. The axis is then a signed unit axis and the half-angle scalar
reduces to the offset divided by twice the longitudinal magnitude. Normal f32
quotients are far enough from a rounding midpoint for the direct quotient to
match. For tiny results, the kernel rounds in units of `2^-149` and sends exact
halfway cases through the existing calculation. This avoids f32 operations on
subnormal output encodings.
[Goldberg's analysis of exactly rounded operations](https://docs.oracle.com/cd/E19957-01/806-3568/ncg_goldberg.html#704).

Exploratory medians in ns/query. Omitting the scalar square in the opposing
normalization took 10.894 vs 10.234 for the frozen kernel at `opposed/4096`.
A squared-dot prefix that defers the first square root took 14.119 there.
Matching equal binary exponent shifts across the two directions added overhead
to the common paths and was near parity on `opposite_scaled/4096`, 5.555 vs
5.614. Direct f32 division for the cardinal scalar took 16.374 at
`underflow_varied/4096` because it writes subnormal f32 values. Rounding in
units took 3.449 in the same run.

Final native medians ± MAD, ns/query at 4,096 queries, Core Ultra 9 275HX,
Rust 1.100.0 with thin LTO. Each Bevy entry is the fastest passing median
from the f32, f64 and checked f64 variants.

| Workload | Before cardinal shortcut | Integra | Fastest passing Bevy |
|---|---:|---:|---:|
| opposite_axes | 6.039 ± 0.166 | 2.039 ± 0.081 | 4.997 ± 0.289 (f32) |
| underflow | 13.709 ± 3.972 | 3.015 ± 0.142 | 6.334 ± 1.228 (f32) |
| underflow_varied | 12.679 ± 1.693 | 3.772 ± 0.305 | 8.413 ± 1.106 (f64) |
| wide | 4.658 ± 0.184 | 5.291 ± 0.158 | 11.244 ± 0.670 (f64) |
| near, Bevy f32 passing subset | 4.532 ± 0.116 | 4.982 ± 0.185 | 7.126 ± 0.518 (f32) |
| opposed | 10.369 ± 0.136 | 10.425 ± 0.461 | 8.790 ± 0.656 (f64) |
| underflow_dense, Bevy f32 passing subset | 8.797 ± 0.452 | 8.759 ± 0.663 | 4.811 ± 0.503 (f32) |

Integra wins the three targeted workloads at every batch size. On the same run,
full-workload wins rise from 18 to 27 of 33, and subset wins from 23 to 29 of 56.
The common-path dispatch raises the wide and near batch medians. Bevy's remaining
33 medians keep rotation arc below the bar under the existing timing criterion.

The final native arena checks the frozen bits and the independent rotation oracle
on 2.2 million generated inputs and 3,286 edge cases, including 288 new cases
covering subnormal halfway values, signed zeros and nearby scalars. Five focused
model tests pass. The 45,056 exported native inputs match both WASM kernels bit
for bit. Reproduce the native comparison from `integra/`.

```sh
ARC_AXIS_CENSUS=1 ARC_BEVY_SUBSETS=1 ARC_ENGINES=integra,before_cardinal,bevy,bevy_f64,bevy_f64_checked cargo run --release --locked --manifest-path bench/Cargo.toml --bin rotation_arc
```

## Native arc underflow research and interpolation (piano-6q8w, 2026-11-12)

No production rotation-arc or interpolation change was retained from this follow-up.
The selectable `rotation_arc` engine `underflow_bounded` keeps the rejected tiny-cross
optimization reproducible, including `underflow_varied` (axis permutations, independent scales,
zero signs) and `underflow_dense` (three nonzero components whose squares underflow).
Its integer classification avoids subnormal squared lengths, reuses precise cross products,
and accepts the small-angle approximation only away from f32 rounding midpoints.
Two focused tests check 200,000 comparisons with the precise path and midpoint fallbacks.
The final release arena also checks the independent f64 direction, scalar and norm oracle.

The integrated rejected experiment, median ± MAD ns/query, illustrates why its large gain
was insufficient. These are measurements of the rejected production experiment, before it
was reverted; the candidate is now confined to the benchmark.

| Dataset | Count | Unchanged production | Rejected underflow path | Corrected Bevy f64 |
|---|---:|---:|---:|---:|
| wide | 1 | 4.112 ± 0.119 | 4.575 ± 0.243 | 8.417 ± 0.777 |
| exact opposition | 1 | 5.600 ± 0.132 | 7.111 ± 0.245 | 6.752 ± 0.246 |
| dense underflow | 1 | 70.243 ± 1.426 | 8.332 ± 0.171 | 8.244 ± 0.439 |
| exact opposition | 4096 | 5.627 ± 0.071 | 6.926 ± 0.085 | 7.314 ± 0.590 |
| dense underflow | 4096 | 58.753 ± 8.489 | 8.157 ± 0.298 | 9.431 ± 0.768 |

The explicit packed-native alternative also failed: ordinary ~3.6 ns, near opposition
~6 ns versus the prior ~5 ns, and dense underflow ~12 ns versus corrected Bevy ~8 ns.
The dense-underflow deficit remains open in production.

`nlerp` now measures the public production API against pinned Bevy's actual `Quat::lerp`
and selectable native candidates: hemisphere XOR, ordered SSE2, shared reciprocal, and
balanced normalization with a guarded fallback. Sources examined were
[pinned glam](https://github.com/bitshifter/glam-rs/blob/0.33.12/src/f32/sse2/quat.rs),
[Unity's nlerp](https://github.com/Unity-Technologies/Unity.Mathematics/blob/master/src/Unity.Mathematics/quaternion.cs),
and [Frechette's normalization accuracy analysis](https://nfrechette.github.io/2017/08/30/math_accuracy_quat/).
Production now decides the hemisphere from the sign bit of a pairwise dot product, so an
exactly perpendicular pair (dot −0.0) may take the other, equally short, arc.

All six engines pass 600,000 unit-input comparisons against an independent f64 interpolation
oracle that follows production's hemisphere decision, with component error <4e-7 and true f64
squared-norm error <5e-7. Ordered SSE2 matches the previous production bits (`previous`, kept
as the frozen baseline). Fifteen rotated samples of at least 20 ms thread CPU time, shipping
release profile. The previous production deficit, before the rewrite:

| Dataset | Count | Previous | Bevy | XOR | Ordered SSE2 | Reciprocal | Balanced reciprocal |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide | 1 | 12.168 ± 0.060 | 13.734 ± 0.046 | 16.889 ± 0.051 | 15.391 ± 0.069 | 15.989 ± 0.075 | 16.053 ± 0.061 |
| wide | 32 | 2.091 ± 0.005 | 1.362 ± 0.003 | 1.950 ± 0.010 | 2.092 ± 0.012 | 2.189 ± 0.011 | 1.950 ± 0.012 |
| wide | 4096 | 2.082 ± 0.010 | 1.363 ± 0.005 | 1.935 ± 0.017 | 2.118 ± 0.026 | 2.183 ± 0.007 | 1.949 ± 0.009 |
| near | 1 | 11.969 ± 0.065 | 13.887 ± 0.090 | 17.061 ± 0.126 | 15.512 ± 0.061 | 16.211 ± 0.068 | 16.165 ± 0.127 |
| near | 32 | 2.097 ± 0.008 | 1.364 ± 0.010 | 1.960 ± 0.014 | 2.103 ± 0.008 | 2.190 ± 0.010 | 1.955 ± 0.014 |
| near | 4096 | 2.093 ± 0.013 | 1.385 ± 0.011 | 1.929 ± 0.009 | 2.113 ± 0.010 | 2.192 ± 0.012 | 1.970 ± 0.012 |
| opposed | 1 | 12.284 ± 0.157 | 13.994 ± 0.168 | 17.213 ± 0.124 | 15.598 ± 0.164 | 16.183 ± 0.110 | 16.209 ± 0.226 |
| opposed | 32 | 2.093 ± 0.012 | 1.368 ± 0.009 | 1.954 ± 0.018 | 2.103 ± 0.029 | 2.188 ± 0.014 | 1.956 ± 0.013 |
| opposed | 4096 | 2.122 ± 0.018 | 1.404 ± 0.012 | 1.959 ± 0.016 | 2.132 ± 0.011 | 2.237 ± 0.042 | 1.998 ± 0.020 |

### Packed production (van-2w64, snail-cmwe, 2026-11-14)

x86_64 runs `nlerp` in SSE2 the way glam does: packed loads, a pairwise horizontal sum
(`(x + z) + (y + w)`, two shuffles and two adds) for both the dot and the squared length,
the dot's sign bit XORed into `o`, the lerp as `a + (b − a)·t` (one multiply fewer than glam's
`a·(1 − t) + b·t`), and `sqrtps` + `divps`. Every other target, WASM included, runs
`nlerp_portable`: the same operations in the same order in scalar code. A unit test checks the
two agree bit for bit on 200,000 inputs (random, opposite, perpendicular, scaled from 2⁻¹⁰⁰
to 2⁹⁹, `t` up to 1.5).

The identity fallback is `normalize()`'s rule, `MIN_LENGTH < length < ∞`, tested on the
squared length's bits with one unsigned compare before the square root. A unit test pins it
to the float rule across both thresholds. Forms of the guard probed in the same runs, ns per
quaternion (near/32 in one run, opposed/32 in another):

| Guard | near/32 | opposed/32 |
|---|---:|---:|
| none (NaN or zero for degenerate input, as Bevy) | 1.329 | 1.378 |
| `comiss` squared length > 0 (van-2w64's first form: misses tiny and overflowing lengths) | 1.458 | 1.482 |
| integer range on squared-length bits (production) | 1.512 | 1.480 |
| two `comiss` on the length | 1.555 | 1.603 |
| packed compare mask + `movmskps` | 1.768 | 1.818 |
| Bevy `Quat::lerp` | 1.418 | 1.374 |

`rsqrtps` + Newton–Raphson was also rejected: accurate enough (<5e-7 norm error) but slower
than `sqrtps` + `divps`. Three full runs on a shared machine (load average 11–23); the
quietest:

| Dataset | Count | Previous | Production | Bevy |
|---|---:|---:|---:|---:|
| wide | 1 | 2.898 | 2.132 ± 0.287 | 1.937 ± 0.264 |
| wide | 32 | 1.986 | 1.437 ± 0.018 | 1.415 ± 0.061 |
| wide | 4096 | 1.955 | **1.416** ± 0.015 | 1.420 ± 0.034 |
| near | 1 | 2.601 | 1.675 ± 0.018 | 1.614 ± 0.022 |
| near | 32 | 1.974 | 1.415 ± 0.026 | 1.357 ± 0.009 |
| near | 4096 | 2.213 | 1.818 ± 0.305 | 1.528 ± 0.132 |
| opposed | 1 | 3.107 | 2.065 ± 0.345 | 1.705 ± 0.129 |
| opposed | 32 | 1.954 | 1.479 ± 0.088 | 1.402 ± 0.054 |
| opposed | 4096 | 1.969 | 1.545 ± 0.136 | 1.528 ± 0.150 |

Production is 18–36% faster than the previous form in every row of the quietest run and
12–34% in the others, except one noisy cell (wide/4096, MAD 0.27: 3% slower). It still
trails Bevy: batches by up to 7% (near/32 across the three runs: 1.390–1.462 vs 1.357–1.362;
wide/4096 ties), single queries by 4–21%. Without a guard the packed path ties Bevy, so the
gap is the identity fallback Bevy does not have. `NLERP_ENGINES` selects engines; `NLERP_VALIDATE_ONLY=1` runs
only the oracle checks.

## Rotation arc: the rotation itself, and exact opposition out of line (sub-domino-eaxz, 2026-11-24)

**The passing subsets were not apples to apples.** The arena judged an output by three numbers:
`from` rotated onto `to` (direction error < 2e-6), the norm (< 5e-7) and the half-angle scalar
(< 1e-6). None of them looks at the axis. Away from exact opposition the shortest rotation is
unique, and glam's arc snaps every pair within 2ε of a half turn to a half turn about
`any_orthonormal_vector(from)`. That still lands `from` on `to`, so it passed, but it turns
everything else about `from` (a bone's roll, a camera's up) by as much as a half turn the wrong
way. The oracle now also compares the whole quaternion with the f64 shortest arc of the unrounded
inputs (f32 products are exact in f64; Lagrange's identity near opposition): the largest component
error, up to sign, must stay below 2e-6. Only exactly zero cross products skip that check, because
there any half turn about a perpendicular axis is a shortest rotation. The census, 200,000 inputs
per family (`ARC_BEVY_SUBSETS=1`; the subsets are now `_bevy_endpoint_ok`, the old contract,
`_bevy_ok` and `_bevy_bad`):

| Family | Bevy f32 passes the endpoint checks | and the rotation check |
|---|---:|---:|
| wide | 199,713 | 199,712 |
| near | 198,142 | 198,142 |
| opposed | 52 | 0 |
| antiparallel | 199,854 | 1 |
| opposite_exact, opposite_scaled | 197,816 | 197,816 (cross exactly zero) |
| opposite_axes | 200,000 | 200,000 (cross exactly zero) |
| underflow | 200,000 | 0 |
| underflow_varied | 200,000 | 100,000 |
| underflow_dense | 199,257 | 0 |
| shuffled | 150,474 | 148,998 |

So the antiparallel "passing subset" behind the ledger's 5.824 vs 7.718 ns gets the shortest
rotation on 1 of its 199,854 inputs, and the underflow and dense-underflow subsets on none. Those
comparisons are withdrawn, not won. Bevy's f64 API snaps too: on `antiparallel` its largest
rotation error is 1.28 (also with integra's validity check added), so it does not qualify there
either; on `opposed` and `underflow_dense` it does. Exact opposition is a fair comparison: Bevy
f32's half turns there are real shortest rotations (with a different, equally deterministic axis)
on 98.9% of inputs, and the identity, a wrong answer, on the other 1.1%.

**Exact opposition out of line.** The near-opposition path (cos θ ≤ −0.98: f64 cross product,
Lagrange's scalar) took 8.6–9.7 ns natively, while the frozen precise kernel with the same
arithmetic took 5.2. The cause is the exact-opposition answer, `rotation_arc_opposite` (an f64
square root and division), inlined into the caller's loop: compiled as a call of its own
(`#[inline(never)]` on x86_64), the same arithmetic runs `opposed` and `antiparallel` at 5.3–5.6
ns. The output bits are unchanged (the arena checks production against the frozen kernels on 2.2
million generated inputs and 3,286 edge cases). Layouts tried in a throwaway lab copy of the
kernel, every one bit-identical, ns per query at 4,096 (separate runs at load 5–10, not the quiet
lane: compare within a row loosely, within a column not at all):

| Layout | wide | opposed | antiparallel | exact | axes | underflow | dense |
|---|---:|---:|---:|---:|---:|---:|---:|
| glass-9xzr production (cardinal first, everything inline) | 4.05 | 8.81 | 9.05 | 6.00 | 1.70 | 2.63 | 7.32 |
| **`rotation_arc_opposite` not inlined (kept)** | 4.14 | 5.36 | 5.46 | 6.43 | 1.70 | 2.67 | 7.17 |
| tiny-cross fallback not inlined | 3.90 | 5.26 | 5.32 | 6.51 | 5.12 | 5.60 | 21.05 |
| both not inlined | 3.86 | 5.27 | 5.34 | 8.54 | 5.19 | 5.65 | 20.82 |
| invalid inputs as a cold call | 4.81 | 6.29 | 6.18 | 8.64 | 6.06 | 6.27 | 9.72 |
| invalid and subnormal-cc fallbacks as cold calls | 5.20 | 6.27 | 6.23 | 8.10 | 5.53 | 5.91 | 9.30 |
| every cross below 2⁻⁶⁴ (exact, tiny, cardinal) in one call | 4.15 | 5.15 | 5.34 | 7.71 | 6.93 | 7.83 | 9.49 |
| the same, exact opposition inline | 3.89 | 5.12 | 5.10 | 6.68 | 6.56 | 8.20 | 9.88 |
| packed f64→f32 conversions (no false dependencies), otherwise glass | 4.43 | 10.06 | 8.78 | 6.27 | 1.66 | 2.78 | 7.50 |
| glass with `#[inline]` instead of `inline(always)` | 4.58 | 9.78 | — | 6.06 | 1.73 | 3.07 | 7.51 |

Verdict, quiet lane (cores 10 and 11 pinned; before: 1.6 of 16 cores busy, load 7.2; everything
else kept 1.6 cores busy), shipping release profile, Rust 1.100.0, Core Ultra 9 275HX, median ±
MAD of 15 interleaved samples, ns per query. † fails the full contract (endpoint, norm, scalar and
rotation) somewhere on the 104,096 validation inputs of that family:

| Workload | Count | glass-9xzr | Integra | Bevy f32 | Bevy f64 | Bevy f64 checked |
|---|---:|---:|---:|---:|---:|---:|
| wide | 1 | 3.879 ± 0.022 | 3.934 ± 0.018 | 4.099 ± 0.027 † | 6.695 ± 0.069 | 7.252 ± 0.033 |
| wide | 32 | 3.860 ± 0.017 | 3.869 ± 0.025 | 4.096 ± 0.029 † | 6.648 ± 0.048 | 7.490 ± 0.043 |
| wide | 4096 | 4.004 ± 0.016 | 3.981 ± 0.014 | 4.141 ± 0.012 † | 6.607 ± 0.047 | 10.370 ± 0.173 |
| near | 1 | 3.883 ± 0.014 | 3.914 ± 0.011 | 4.127 ± 0.020 † | 6.685 ± 0.046 | 7.296 ± 0.059 |
| near | 32 | 3.863 ± 0.016 | 3.875 ± 0.026 | 4.090 ± 0.027 † | 6.588 ± 0.038 | 7.232 ± 0.037 |
| near | 4096 | 3.866 ± 0.018 | 3.841 ± 0.016 | 4.201 ± 0.039 † | 6.616 ± 0.042 | 7.276 ± 0.040 |
| opposed | 1 | 8.870 ± 0.060 | **5.541 ± 0.036** | 3.546 ± 0.017 † | 6.643 ± 0.038 | 7.826 ± 0.051 |
| opposed | 32 | 8.650 ± 0.064 | **5.294 ± 0.020** | 3.572 ± 0.020 † | 6.618 ± 0.035 | 7.787 ± 0.053 |
| opposed | 4096 | 8.648 ± 0.029 | **5.291 ± 0.025** | 3.623 ± 0.018 † | 6.594 ± 0.019 | 7.821 ± 0.067 |
| antiparallel | 1 | 8.870 ± 0.052 | **5.565 ± 0.049** | 3.592 ± 0.030 † | 4.912 ± 0.057 † | 6.096 ± 0.046 † |
| antiparallel | 32 | 8.753 ± 0.171 | **5.313 ± 0.029** | 3.608 ± 0.044 † | 5.500 ± 0.034 † | 6.811 ± 0.050 † |
| antiparallel | 4096 | 8.626 ± 0.049 | **5.309 ± 0.029** | 3.724 ± 0.044 † | 5.433 ± 0.040 † | 7.701 ± 0.079 † |
| opposite_exact | 1 | 5.590 ± 0.023 | 6.243 ± 0.028 | 3.567 ± 0.026 † | 4.844 ± 0.026 † | 6.553 ± 0.032 |
| opposite_exact | 32 | 5.392 ± 0.034 | 5.721 ± 0.027 | 3.615 ± 0.047 † | 4.863 ± 0.024 † | 6.547 ± 0.031 |
| opposite_exact | 4096 | 5.645 ± 0.029 | 6.112 ± 0.025 | 3.654 ± 0.023 † | 4.814 ± 0.030 † | 6.478 ± 0.036 |
| opposite_scaled | 1 | 5.637 ± 0.031 | 6.240 ± 0.024 | 3.577 ± 0.033 † | 4.842 ± 0.013 † | 6.559 ± 0.029 |
| opposite_scaled | 32 | 5.358 ± 0.026 | 5.678 ± 0.014 | 3.600 ± 0.011 † | 4.866 ± 0.034 † | 6.515 ± 0.031 |
| opposite_scaled | 4096 | 5.720 ± 0.050 | 6.150 ± 0.027 | 3.726 ± 0.035 † | 4.846 ± 0.041 † | 6.592 ± 0.055 |
| opposite_axes | 1 | 1.966 ± 0.011 | 2.181 ± 0.024 | 3.568 ± 0.019 | 4.885 ± 0.024 | 6.577 ± 0.036 |
| opposite_axes | 32 | 1.597 ± 0.008 | 1.624 ± 0.008 | 3.568 ± 0.015 | 4.882 ± 0.034 | 6.543 ± 0.055 |
| opposite_axes | 4096 | 1.609 ± 0.012 | 1.617 ± 0.011 | 3.629 ± 0.028 | 4.780 ± 0.027 | 6.479 ± 0.025 |
| underflow | 1 | 3.052 ± 0.024 | 3.335 ± 0.032 | 3.637 ± 0.042 † | 4.873 ± 0.047 † | 6.121 ± 0.044 † |
| underflow | 32 | 2.715 ± 0.015 | 2.782 ± 0.013 | 3.602 ± 0.025 † | 4.898 ± 0.024 † | 6.115 ± 0.026 † |
| underflow | 4096 | 2.611 ± 0.014 | 2.600 ± 0.016 | 3.586 ± 0.019 † | 4.788 ± 0.041 † | 6.101 ± 0.073 † |
| shuffled | 1 | 3.918 ± 0.038 | 3.924 ± 0.022 | 4.126 ± 0.030 † | 6.676 ± 0.062 † | 7.862 ± 0.039 |
| shuffled | 32 | 5.311 ± 0.031 | 5.047 ± 0.028 | 3.760 ± 0.021 † | 5.924 ± 0.027 † | 7.269 ± 0.041 |
| shuffled | 4096 | 5.839 ± 0.124 | 6.292 ± 0.066 | 3.758 ± 0.030 † | 5.805 ± 0.046 † | 7.686 ± 0.137 |
| underflow_varied | 1 | 3.059 ± 0.016 | 3.334 ± 0.030 | 3.568 ± 0.029 † | 4.890 ± 0.058 † | 6.098 ± 0.030 † |
| underflow_varied | 32 | 2.785 ± 0.037 | 2.817 ± 0.040 | 9.394 ± 0.076 † | 4.904 ± 0.070 † | 6.704 ± 0.126 † |
| underflow_varied | 4096 | 2.790 ± 0.017 | 2.789 ± 0.031 | 9.769 ± 0.038 † | 4.802 ± 0.044 † | 6.611 ± 0.044 † |
| underflow_dense | 1 | 7.501 ± 0.064 | 7.536 ± 0.064 | 3.612 ± 0.059 † | 6.781 ± 0.098 | 7.896 ± 0.096 |
| underflow_dense | 32 | 7.285 ± 0.072 | 7.140 ± 0.066 | 3.628 ± 0.053 † | 6.697 ± 0.078 | 8.168 ± 0.137 |
| underflow_dense | 4096 | 7.354 ± 0.077 | 7.141 ± 0.112 | 3.683 ± 0.046 † | 6.731 ± 0.063 | 8.579 ± 0.170 |

Near opposition is 37–39% faster and now ahead of Bevy f64, the fastest engine that meets the
contract there (`opposed` 5.29 vs 6.59 ns). The price is the call: exact reversals (`opposite_exact`,
`opposite_scaled`) are 6–12% slower than before (5.68–6.24 vs 5.36–5.72 ns, still ahead of Bevy's
checked f64 API, the one that answers them all), `shuffled/4096` 8% (6.29 vs 5.84), and the
axis-aligned and underflow rows at one query 9–11%; every other row is within ±3% (`shuffled/32` and
`underflow_dense` slightly faster).

**What still loses, natively.** Against the contract as it now stands:

- Exact reversals, against Bevy f32's passing subset: about 3.6–3.7 ns for Bevy (its half turn
  needs no square root of the axis; 98.9% of its answers are right) against 5.7–6.2 ns. Keeping the
  deterministic perpendicular axis and its f64 normalization bits costs an f64 square root and
  division, and the call.
- `underflow_dense` against Bevy f64: 7.14–7.54 vs 6.70–6.78 ns. Bevy's f64 API normalizes both
  inputs in f64 and keeps the axis; integra's tiny-cross fallback recomputes the f64 lengths after
  the f32 prelude.

**Underflow, the questions asked.** *A power-of-two scale* (round the f64 cross times 2⁶⁴ to f32
and finish in f32) would be cheap, but it rounds differently from the f64 path, so outputs change
on every tiny cross, and the x86_64 cardinal shortcut, which reproduces the f64 path bit for bit
(WASM has no such shortcut), would then disagree with WASM: the native = WASM guarantee would have
to be re-derived for it. Not done. *Moving the rare path out of line* is in the layout table: every
variant that moved the tiny-cross or cardinal handling into a call lost 2.5–14 ns on the singular
rows. *A branch-free rescue* needs both paths' f64 work on every near-opposite query, which is the
cost being avoided.

Reproduce from `integra/` (the bench's own workspace; a throwaway arena of the model crate, Bevy's
math and these bins builds in a minute):

```sh
ARC_ENGINES=integra,glass,bevy,bevy_f64,bevy_f64_checked quiet --pin 2 -- cargo run --release --manifest-path bench/Cargo.toml --bin rotation_arc
ARC_BEVY_SUBSETS=1 ARC_VALIDATE_ONLY=1 ARC_ENGINES=integra,glass,bevy,bevy_f64,bevy_f64_checked cargo run --release --manifest-path bench/Cargo.toml --bin rotation_arc
```

`glass` is the frozen previous production (`bench/src/bin/rotation_arc/glass.rs`). WASM is
unchanged: the attribute is x86_64's, and the WASM path compiles as before.

## Rotation arc: exact reversals in f32, and Bevy's two APIs at the contract (sub-napkin-dfwf, 2026-11-26)

Two native rows under *Below the bar*. Exact reversals trailed Bevy f32 (3.567–3.726 against
5.678–6.243 ns). Dense underflow trailed Bevy f64 (6.697–6.781 against 7.140–7.536). Exact
reversals are now 23–29% faster (a win against production before). Both rows still trail the raw
Bevy APIs, and both are a cheaper contract: each Bevy API, brought up to integra's contract at the
least cost, is behind integra in the same run.

**Machines and method.** Timings come from the Core Ultra 9 275HX under `quiet --pin 2`, release
(thin LTO, one codegen unit), 15 interleaved samples. Counts per query come from the i9-11900H
(`ARC_COUNTERS=1`, new in the bench: user-space instructions, cycles and branch misses through
`perf_event_open`, the minimum of 7 calibrated passes). The engines `domino` (production before this
session, bit for bit) and the `exact_*` variants live in `bench/src/bin/rotation_arc/lab.rs`, a copy of
production's x86_64 kernel with the exact-opposition answer swapped.

### Where integra's reversal went

At opposite_exact/4,096 on the i9, Bevy f32 runs 79 instructions and 28.5 cycles a query. Production
before ran 159 and 44.9. Its exact path was the cardinal-axis test (13 instructions, glass-9xzr's
x86_64 shortcut), the f32 prelude (two squared lengths, validity, the product's square root, the
dot, about 30), and the f64 cross product with its bit test (six conversions, six products, three
differences, the magnitude test, about 30). Then came the answer as a call of its own, which
sub-domino-eaxz moved out of line. That call cost an indirect call through the GOT, the quaternion
back through the stack (four reloads) and two zero registers rebuilt. The callee ran 30 instructions:
three f64 squares (one of them 0·0), an f64 square root, an f64 division and three products. Bevy's
loop normalizes both inputs in one `sqrtps`/`divps` pair (LLVM packs the two vectors), takes the
dot, branches, and builds the half turn about `any_orthonormal_vector` with one `divss`. It runs
no exactness test.

The answer's shape decided most of it. Lab variants, i9, instructions and cycles per query at /4,096 (bold: production
now; the exact answer is bit-identical across `domino` and `exact_f64_inline`, and across the
`exact_f32_*` variants that share a perpendicular choice):

| Exact answer (cardinal test first unless noted) | opposite_exact | opposed | wide | opposite_axes | underflow | underflow_dense |
|---|---:|---:|---:|---:|---:|---:|
| `domino`: f64 normalization, a call (production before) | 158.2 / 44.8 | 136.0 / 37.8 | 102.4 / 26.2 | 67.7 / 13.9 | 115.0 / 22.9 | 156.0 / 56.4 |
| `exact_f64_inline`: the same, inlined (glass-9xzr's layout) | 145.2 / 41.7 | 136.0 / 60.8 | 103.4 / 26.2 | | | 160.0 / 57.5 |
| `exact_f32_called`: f32 perpendicular, 1/√ multiplied, a call | 149.1 / 34.9 | 138.0 / 37.6 | 104.4 / 26.3 | | | 156.0 / 58.9 |
| `exact_f32_inline`: the same, inlined | 130.2 / 31.1 | 134.0 / 38.0 | 101.4 / 26.3 | 67.7 / 13.7 | 113.0 / 22.4 | 158.0 / 57.0 |
| `exact_frisvad`: glam's answer (f32 normalize, Frisvad/Duff tangent), inlined | 134.0 / 32.5 | 139.0 / 78.0 | 103.5 / 26.9 | | | 164.0 / 103.3 |
| **`exact_f32_divided`: f32 perpendicular over its length, one `divps`, inlined** | **135.2 / 31.8** | **134.0 / 38.1** | **101.4 / 26.3** | **67.7 / 13.7** | **113.0 / 22.4** | **158.0 / 57.1** |
| `exact_f32_divided_late`: the same, cardinal test in the near-opposition branch | 140.2 / 32.3 | 139.0 / 42.2 | 88.7 / 38.1 | 112.3 / 23.4 | 157.0 / 31.8 | 163.0 / 56.7 |
| `exact_f32_tail`: the same, cardinal test only in the tiny-cross fallback | 134.2 / 29.9 | 135.0 / 36.5 | 88.6 / 24.3 | 135.0 / 29.1 | 210.0 / 43.5 | 181.0 / 61.3 |
| `cardinal_late`: `domino`'s answer, cardinal test in the near-opposition branch | 158.2 / 44.4 | 136.0 / 61.8 | 87.6 / 35.4 | 108.7 / 22.3 | 154.0 / 31.0 | 156.0 / 55.6 |
| Bevy f32 (raw) | 79.0 / 28.5 | 79.0 / 28.1 | 80.0 / 30.1 | 79.0 / 28.0 | 79.0 / 28.0 | 79.0 / 28.3 |

(The `exact_f64_inline`, `exact_f32_called` and `exact_frisvad` cycles come from a run at load 10–14;
`exact_f32_divided_late` and `cardinal_late` from one at 15; the rest at load 1. Instruction counts
are exact.) Inlining the f64 answer still hurt the near-opposed rows by 23 cycles; glam's Frisvad
answer hurt them by 40. The f32 answers did neither. Moving the cardinal test off the common path saves
13–14 instructions on every ordinary query, but it doubles the axis-aligned rows (opposite_axes
13.7 → 23.4–29.1 cycles, still ahead of Bevy f32's 28.0 but closer). The tail placement also cut
exact reversals to 29.9 cycles while doubling `underflow`. No placement led every row, so the test
stays first.

### Production: the reversal in f32

`rotation_arc_reversed` takes the coordinate perpendicular that production always chose, (0, −z, y)
when x² < 0.81·|from|² and else (z, 0, −x). It now chooses in f32 from the prelude's own
|from|², and divides the perpendicular by its f32 length in one packed division (x86_64 `divps`;
three `f32.div` in WASM, the same IEEE results lane by lane). |p|² ≥ 0.19·|from|² either way, so for
every |from|² the fast path admits (above 1e-12) it stays a normal f32. Each component is within two
f32 steps of the unit axis. A lone nonzero coordinate divides to exactly ±1, because
√(fl(a²)) = |a| in binary floating point: axis-aligned reversals keep the bits of the x86_64
cardinal shortcut, which WASM lacks (`axis_reversals_agree` in the lab checks 11,520 of them on
every axis, sign, signed-zero pattern, magnitude 2^-19 to 2^61 and scale). The precise fallback
(lengths beyond the fast path) keeps its f64 answer.

- **Bits.** Outputs change only for exact reversals that are not axis-aligned and take the fast path.
  Every other bit is unchanged: the arena asserts production against `previous::previous` off exact
  reversals, and against `exact_f32_divided` on every input, over 1.15M generated inputs and 3,286
  edge cases. Near the 0.81 threshold the f32 test can pick the other perpendicular than the old f64
  test did. Both are half turns about a unit perpendicular. Choosing in f64 instead keeps the old
  axis exactly but took 5% longer natively (143 instructions, 33 cycles) and 5–9% in V8.
- **Native = WASM.** `bench/js/rotation_arc.mjs` rebuilds the f32 answer in JavaScript (`Math.fround`
  after every operation) and checks WASM against it on its 100,012 generated inputs (a quarter are
  exact reversals at scales 2^-18 to 2^57), and against native production on the 75,757 fixture
  outputs. 0 differ.
- **Accuracy.** All four checks of the contract (endpoint < 2e-6, norm < 5e-7, scalar < 1e-6, the
  rotation itself < 2e-6) pass on all 11 families. The model crate's 143 tests pass, among them
  `rotation_arc_exact_opposition_preserves_axis_and_signed_zeros`.

### Exact reversals against Bevy f32: a cheaper contract

Bevy's f32 API returns the identity for 2,184 of 200,000 exact reversals (1.1%). glam normalizes both
inputs, and when the rounded cosine lands above −(1 − 2ε) the pair skips its half-turn branch and
reaches `(cross, 1 + cos).normalize()` with a zero cross. For `from` = (5.0066214, 4.346357,
4.4708896) and `to` = −`from`, Bevy returns (0, 0, 0, 1): no turn at all, missing `to` by 2.0.
Integra returns (0, −0.7170223, 0.6970503, 0).

`bevy_checked` is Bevy's own algorithm brought up to the contract at the least cost. It keeps glam's
normalization, dot and regular branch, adds integra's validity rule, and drops the near-identity
snap (that snap misses `to` by up to 6.9e-4). Below a cosine of −0.9 it takes integra's f64
near-opposition answer, or glam's own half turn about `any_orthonormal_vector` where the f64 cross
product is exactly zero. At −0.98, integra's own switch, glam's normalized arithmetic still missed
`to` by 2.05e-6. On exact reversals it runs 137 instructions and 37.3 cycles against integra's 135
and 31.8. Integra leads it on all six exact rows on both machines: 275HX 4.393–4.680 against
4.804–4.953 ns, i9 6.498–7.105 against 7.855–8.659 (each row: integra lower).

### Dense underflow against Bevy f64: a cheaper contract

`underflow_dense` inputs are three components near 6e-7 against their negation with one component a
step away. Bevy's f64 API (glam's `DQuat::from_rotation_arc` after f64 normalization) gets them right,
but the same function fails the contract elsewhere:

- antiparallel within 2ε: glam snaps to a half turn about `any_orthonormal_vector(from)`. For
  `from` = (4.395556, 3.133868, −4.5496264), `to` = (−0.042715263, −0.030454393, 0.04421249) Bevy f64
  returns (0.16806945, −0.8801727, −0.4439016, 6.1e-17): rotation error 0.186 against the shortest arc
  (integra (−0.35406208, 0.8942193, 0.27388301, 9.786439e-9)).
- exact reversals that miss the snap: the identity. `from` = (−0.20909493, −13.4726515, 7.3511286),
  `to` = −`from` gives (0, 0, 0, 1); integra (0, −0.47897312, −0.87782955, 0).
- a zero or non-finite direction: NaN, where integra documents the identity.

`bevy_f64_lean` brings it up to the contract at the least cost. It adds integra's validity rule, cold;
narrows the antiparallel snap to an exactly zero cross product, which also repairs the missed exact
reversals; and uses Lagrange's identity, 1 + cos = |c|²/(1 − cos), where glam's 1 + cos cancels.
Without that, the regular branch misses `to` by 2.4e-6 on `antiparallel`: w came out 1.2e-6 where
the shortest arc has 1e-12. Since 1 + cos is off by at most about 5e-16, only |c|² < 1e-16 takes the
division, behind a cold branch, so the dense inputs run glam's arithmetic. Sub-domino-eaxz's
`bevy_f64_checked` repairs the snap with a second cross product and fails the rotation check on the
antiparallel families. On the dense rows the lean port runs 126.9 instructions and 59.1–67.6 cycles
against integra's 158 and 57.0 (i9). On the 275HX it takes 7.359 / 7.431 / 8.583 ns against integra's
7.348 ± 0.097 / 7.312 ± 0.200 / 7.275 ± 0.054: tied at /1 and /32, integra ahead at /4,096. Raw Bevy
f64 (6.59 ns) is cheaper by the checks the contract needs.

Integra's dense path did not change. It now runs 2 instructions more than `domino` (158 against 156,
register allocation around the new inline exact branch): +0.7 cycles on the i9, and on the 275HX
−2%, +4% and +3% at /1, /32 and /4,096.

### The numbers

Native, 275HX, `quiet --pin 2` (before: 6.5 of 16 cores busy outside the sandbox, load 12.0; while
it ran, 1.3 cores busy elsewhere). ns per query; † fails the contract somewhere on that family's
104,096 validation inputs:

| Workload | domino (before) | Integra | Bevy f32 | Bevy f32 at the contract | Bevy f64 | Bevy f64 checked (sub-domino) | Bevy f64 at the contract |
|---|---:|---:|---:|---:|---:|---:|---:|
| wide/1 | 3.988 ± 0.072 | 4.002 ± 0.090 | 4.217 ± 0.107 † | 4.918 ± 0.244 | 6.753 ± 0.105 | 7.404 ± 0.073 | 7.469 ± 0.119 |
| wide/32 | 3.850 ± 0.030 | 3.877 ± 0.031 | 4.097 ± 0.037 † | 4.807 ± 0.065 | 6.641 ± 0.067 | 7.508 ± 0.129 | 7.360 ± 0.091 |
| wide/4,096 | 3.992 ± 0.049 | 4.023 ± 0.039 | 4.166 ± 0.053 † | 4.779 ± 0.103 | 6.655 ± 0.063 | 10.316 ± 0.338 | 8.445 ± 0.225 |
| near/1 | 3.924 ± 0.036 | 3.872 ± 0.036 | 4.148 ± 0.050 † | 4.735 ± 0.038 | 6.654 ± 0.054 | 7.340 ± 0.123 | 7.346 ± 0.094 |
| near/32 | 3.864 ± 0.056 | 3.839 ± 0.033 | 4.110 ± 0.052 † | 4.470 ± 0.120 | 6.639 ± 0.077 | 7.249 ± 0.071 | 7.271 ± 0.082 |
| near/4,096 | 3.842 ± 0.028 | 3.860 ± 0.047 | 4.155 ± 0.034 † | 4.432 ± 0.032 | 6.646 ± 0.091 | 7.315 ± 0.124 | 7.237 ± 0.058 |
| opposed/1 | 5.566 ± 0.062 | 5.395 ± 0.044 | 3.608 ± 0.064 † | 7.686 ± 0.117 | 6.651 ± 0.062 | 7.853 ± 0.096 | 7.355 ± 0.086 |
| opposed/32 | 5.353 ± 0.063 | 5.342 ± 0.046 | 3.584 ± 0.030 † | 7.693 ± 0.122 | 6.792 ± 0.087 | 7.849 ± 0.092 | 7.539 ± 0.144 |
| opposed/4,096 | 5.291 ± 0.024 | 5.283 ± 0.014 | 3.597 ± 0.022 † | 7.474 ± 0.076 | 6.608 ± 0.056 | 7.757 ± 0.048 | 7.410 ± 0.055 |
| antiparallel/1 | 5.582 ± 0.044 | 5.417 ± 0.042 | 3.591 ± 0.067 † | 7.687 ± 0.058 | 4.865 ± 0.020 † | 6.078 ± 0.028 † | 7.572 ± 0.161 |
| antiparallel/32 | 5.302 ± 0.024 | 5.319 ± 0.031 | 3.583 ± 0.048 † | 7.576 ± 0.067 | 5.513 ± 0.115 † | 6.769 ± 0.045 † | 7.596 ± 0.063 |
| antiparallel/4,096 | 5.296 ± 0.016 | 5.325 ± 0.066 | 3.597 ± 0.027 † | 7.402 ± 0.057 | 5.418 ± 0.062 † | 7.547 ± 0.145 † | 8.518 ± 0.149 |
| opposite_exact/1 | 6.225 ± 0.049 | 4.438 ± 0.024 | 3.562 ± 0.017 † | 4.899 ± 0.034 | 4.837 ± 0.035 † | 6.532 ± 0.062 | 6.899 ± 0.055 |
| opposite_exact/32 | 5.724 ± 0.052 | 4.399 ± 0.027 | 3.595 ± 0.042 † | 4.830 ± 0.034 | 4.854 ± 0.027 † | 6.539 ± 0.072 | 6.879 ± 0.043 |
| opposite_exact/4,096 | 6.046 ± 0.028 | 4.665 ± 0.046 | 3.685 ± 0.061 † | 4.830 ± 0.047 | 4.870 ± 0.066 † | 6.540 ± 0.070 | 6.884 ± 0.031 |
| opposite_scaled/1 | 6.297 ± 0.037 | 4.462 ± 0.043 | 3.584 ± 0.030 † | 4.953 ± 0.059 | 4.865 ± 0.026 † | 6.548 ± 0.034 | 6.877 ± 0.020 |
| opposite_scaled/32 | 5.747 ± 0.081 | 4.393 ± 0.025 | 3.623 ± 0.024 † | 4.854 ± 0.052 | 4.876 ± 0.032 † | 6.551 ± 0.049 | 6.909 ± 0.040 |
| opposite_scaled/4,096 | 6.090 ± 0.033 | 4.680 ± 0.032 | 3.649 ± 0.068 † | 4.804 ± 0.027 | 4.807 ± 0.016 † | 6.470 ± 0.034 | 6.855 ± 0.044 |
| opposite_axes/1 | 2.160 ± 0.016 | 2.012 ± 0.023 | 3.568 ± 0.057 | 4.938 ± 0.059 | 4.873 ± 0.070 | 6.559 ± 0.043 | 6.893 ± 0.045 |
| opposite_axes/32 | 1.650 ± 0.012 | 1.632 ± 0.011 | 3.554 ± 0.020 | 4.838 ± 0.038 | 4.872 ± 0.057 | 6.572 ± 0.044 | 6.861 ± 0.053 |
| opposite_axes/4,096 | 1.622 ± 0.011 | 1.612 ± 0.015 | 3.578 ± 0.046 | 4.767 ± 0.017 | 4.769 ± 0.055 | 6.543 ± 0.058 | 6.888 ± 0.040 |
| underflow/1 | 3.302 ± 0.045 | 3.069 ± 0.024 | 3.562 ± 0.033 † | 7.653 ± 0.045 | 4.877 ± 0.078 † | 6.069 ± 0.044 † | 8.081 ± 0.082 |
| underflow/32 | 2.772 ± 0.026 | 2.712 ± 0.038 | 3.542 ± 0.054 † | 7.548 ± 0.104 | 4.923 ± 0.072 † | 6.079 ± 0.054 † | 8.072 ± 0.103 |
| underflow/4,096 | 2.625 ± 0.026 | 2.620 ± 0.019 | 3.607 ± 0.021 † | 7.451 ± 0.057 | 4.830 ± 0.069 † | 6.063 ± 0.028 † | 8.134 ± 0.080 |
| shuffled/1 | 3.960 ± 0.027 | 3.912 ± 0.031 | 4.135 ± 0.031 † | 4.717 ± 0.049 | 6.674 ± 0.038 † | 7.807 ± 0.104 | 7.397 ± 0.053 |
| shuffled/32 | 5.062 ± 0.035 | 4.555 ± 0.037 | 3.773 ± 0.081 † | 5.832 ± 0.046 | 5.966 ± 0.059 † | 7.280 ± 0.044 | 7.177 ± 0.044 |
| shuffled/4,096 | 6.212 ± 0.168 | 5.002 ± 0.135 | 3.736 ± 0.037 † | 6.612 ± 0.132 | 5.750 ± 0.082 † | 7.478 ± 0.342 | 7.557 ± 0.247 |
| underflow_varied/1 | 3.268 ± 0.021 | 3.076 ± 0.018 | 3.552 ± 0.026 † | 7.678 ± 0.048 | 4.852 ± 0.046 † | 6.076 ± 0.032 † | 8.170 ± 0.175 |
| underflow_varied/32 | 2.785 ± 0.014 | 2.775 ± 0.017 | 9.278 ± 0.086 † | 15.017 ± 0.085 | 4.849 ± 0.037 † | 6.529 ± 0.072 † | 8.203 ± 0.074 |
| underflow_varied/4,096 | 2.797 ± 0.016 | 2.779 ± 0.030 | 9.654 ± 0.071 † | 15.287 ± 0.204 | 4.807 ± 0.035 † | 6.570 ± 0.081 † | 8.202 ± 0.049 |
| underflow_dense/1 | 7.486 ± 0.042 | 7.348 ± 0.097 | 3.549 ± 0.047 † | 7.608 ± 0.123 | 6.597 ± 0.042 | 7.756 ± 0.095 | 7.359 ± 0.056 |
| underflow_dense/32 | 7.060 ± 0.083 | 7.312 ± 0.200 | 3.601 ± 0.045 † | 7.433 ± 0.111 | 6.595 ± 0.058 | 7.842 ± 0.085 | 7.431 ± 0.119 |
| underflow_dense/4,096 | 7.055 ± 0.136 | 7.275 ± 0.054 | 3.622 ± 0.021 † | 7.437 ± 0.075 | 6.589 ± 0.064 | 8.214 ± 0.100 | 8.583 ± 0.135 |

Integra leads every engine that meets the contract on every row. Raw Bevy f32 leads only where it
fails the contract (†), and raw Bevy f64 only on `underflow_dense`, discussed above. Against
`domino`, exact reversals are 23–29% faster (opposite_exact 6.225 / 5.724 / 6.046 → 4.438 / 4.399 /
4.665), shuffled/32 and /4,096 10% and 20%, the lone axis-aligned and underflow queries 6–7%. Every
other row is within ±1%, except underflow_dense/32 and /4,096 at +3.6% and +3.1%.

WASM, before (the base commit's module) against after (production's), `bench`'s fixture, the A/B
script in `/tmp` (two rounds of 15 interleaved samples of at least 80 ms; `quiet --pin 2`, 1.4 cores
busy elsewhere). V8's medians fall on placement levels (4.005, 4.075, …):

| Workload | before, round 1 | after, round 1 | before, round 2 | after, round 2 |
|---|---:|---:|---:|---:|
| wide/1 | 4.195 ± 0.002 | 4.309 ± 0.002 | 4.005 ± 0.001 | 4.005 ± 0.000 |
| wide/32 | 4.077 ± 0.213 | 4.195 ± 0.189 | 3.862 ± 0.000 | 4.075 ± 0.001 |
| wide/4,096 | 4.078 ± 0.002 | 4.294 ± 0.236 | 4.006 ± 0.005 | 4.072 ± 0.006 |
| near/1 | 4.055 ± 0.001 | 4.076 ± 0.001 | 4.005 ± 0.001 | 4.005 ± 0.001 |
| near/32 | 4.078 ± 0.001 | 4.005 ± 0.001 | 4.005 ± 0.001 | 4.002 ± 0.047 |
| near/4,096 | 4.005 ± 0.001 | 4.055 ± 0.000 | 4.004 ± 0.001 | 4.077 ± 0.001 |
| opposed/1 | 6.341 ± 0.332 | 6.009 ± 0.001 | 6.008 ± 0.000 | 6.006 ± 0.001 |
| opposed/32 | 6.010 ± 0.002 | 6.011 ± 0.286 | 6.004 ± 0.002 | 6.007 ± 0.001 |
| opposed/4,096 | 6.005 ± 0.001 | 6.003 ± 0.002 | 5.981 ± 0.002 | 6.004 ± 0.125 |
| antiparallel/1 | 6.005 ± 0.001 | 6.008 ± 0.000 | 6.007 ± 0.001 | 6.010 ± 0.001 |
| antiparallel/32 | 6.005 ± 0.001 | 6.004 ± 0.001 | 6.012 ± 0.002 | 6.007 ± 0.284 |
| antiparallel/4,096 | 6.005 ± 0.008 | 6.006 ± 0.008 | 6.007 ± 0.005 | 5.960 ± 0.002 |
| opposite_exact/1 | 5.429 ± 0.001 | 4.770 ± 0.001 | 5.434 ± 0.002 | 4.765 ± 0.000 |
| opposite_exact/32 | 5.435 ± 0.003 | 4.763 ± 0.005 | 5.435 ± 0.002 | 4.719 ± 0.001 |
| opposite_exact/4,096 | 5.724 ± 0.001 | 4.982 ± 0.001 | 5.715 ± 0.001 | 5.010 ± 0.002 |
| opposite_scaled/1 | 5.434 ± 0.004 | 4.729 ± 0.001 | 5.436 ± 0.001 | 4.768 ± 0.001 |
| opposite_scaled/32 | 5.245 ± 0.001 | 4.771 ± 0.001 | 5.434 ± 0.007 | 4.720 ± 0.001 |
| opposite_scaled/4,096 | 5.719 ± 0.001 | 5.010 ± 0.000 | 5.724 ± 0.001 | 5.008 ± 0.001 |
| opposite_axes/1 | 5.429 ± 0.001 | 4.768 ± 0.000 | 5.435 ± 0.001 | 4.770 ± 0.001 |
| opposite_axes/32 | 5.143 ± 0.005 | 4.536 ± 0.008 | 5.245 ± 0.000 | 4.864 ± 0.003 |
| opposite_axes/4,096 | 5.245 ± 0.001 | 4.530 ± 0.001 | 5.434 ± 0.001 | 4.765 ± 0.001 |
| underflow/1 | 7.634 ± 0.008 | 7.628 ± 0.013 | 8.068 ± 0.439 | 8.108 ± 0.474 |
| underflow/32 | 7.242 ± 0.002 | 7.248 ± 0.003 | 7.628 ± 0.002 | 7.619 ± 0.216 |
| underflow/4,096 | 7.623 ± 0.378 | 7.633 ± 0.380 | 7.278 ± 0.003 | 7.248 ± 0.002 |
| shuffled/1 | 4.006 ± 0.001 | 4.077 ± 0.001 | 4.053 ± 0.000 | 4.006 ± 0.000 |
| shuffled/32 | 5.245 ± 0.001 | 5.006 ± 0.001 | 5.149 ± 0.001 | 5.006 ± 0.002 |
| shuffled/4,096 | 5.444 ± 0.010 | 5.268 ± 0.000 | 6.334 ± 0.121 | 5.245 ± 0.236 |
| underflow_varied/1 | 7.722 ± 0.001 | 7.630 ± 0.005 | 7.622 ± 0.001 | 8.010 ± 0.002 |
| underflow_varied/32 | 7.626 ± 0.002 | 7.248 ± 0.002 | 7.257 ± 0.007 | 7.237 ± 0.003 |
| underflow_varied/4,096 | 7.250 ± 0.005 | 7.242 ± 0.380 | 7.340 ± 0.001 | 7.245 ± 0.001 |
| underflow_dense/1 | 7.628 ± 0.003 | 7.677 ± 0.003 | 7.629 ± 0.001 | 7.726 ± 0.003 |
| underflow_dense/32 | 7.240 ± 0.001 | 7.591 ± 0.001 | 7.343 ± 0.001 | 7.644 ± 0.007 |
| underflow_dense/4,096 | 7.256 ± 0.015 | 7.245 ± 0.002 | 7.249 ± 0.003 | 7.345 ± 0.002 |

After is 9–13% faster on exact reversals (opposite_exact/32 5.435 → 4.763) and 7–14% on axis
reversals (WASM has no cardinal shortcut, so they take the new answer). Everywhere else the two land
on the same levels: their WebAssembly is the same instructions up to the exact branch, local indices
renumbered.

WASM against the engines, a calm run (`quiet --pin 2`: 1.7 cores busy outside before, 1.3 elsewhere
while it ran), Node 24.22.1, `bench/js/rotation_arc.mjs` (whose oracle has no rotation check, so its
† marks endpoint, norm or scalar failures only). Integra leads three.js and PlayCanvas on all 33 rows:

| Workload | previous (older kernel) | Integra | three.js | PlayCanvas |
|---|---:|---:|---:|---:|
| wide/1 | 4.009 ± 0.001 | 4.077 ± 0.000 | 13.352 ± 0.001 | 13.350 ± 0.002 |
| wide/32 | 4.074 ± 0.002 | 4.077 ± 0.001 | 13.344 ± 0.002 | 13.315 ± 0.002 |
| wide/4,096 | 4.057 ± 0.001 | 4.053 ± 0.000 | 13.342 ± 0.012 | 14.016 ± 0.002 |
| near/1 | 4.077 ± 0.001 | 4.077 ± 0.000 | 13.341 ± 0.003 | 13.352 ± 0.002 |
| near/32 | 4.004 ± 0.002 | 3.860 ± 0.006 | 13.175 ± 0.004 | 13.954 ± 0.001 |
| near/4,096 | 4.007 ± 0.002 | 4.077 ± 0.213 | 13.350 ± 0.664 | 14.017 ± 0.006 |
| opposed/1 | 6.002 ± 0.331 | 6.445 ± 0.320 | 13.339 ± 0.665 † | 14.492 ± 0.759 |
| opposed/32 | 5.676 ± 0.003 | 6.007 ± 0.001 | 12.686 ± 0.666 † | 13.353 ± 0.002 |
| opposed/4,096 | 5.719 ± 0.001 | 6.003 ± 0.002 | 16.302 ± 0.013 † | 13.723 ± 0.001 |
| antiparallel/1 | 5.721 ± 0.001 | 5.993 ± 0.002 | 12.576 ± 0.002 | 12.682 ± 0.005 |
| antiparallel/32 | 5.723 ± 0.001 | 6.001 ± 0.001 | 12.003 ± 0.005 | 13.691 ± 0.328 |
| antiparallel/4,096 | 5.725 ± 0.001 | 6.005 ± 0.003 | 15.457 ± 0.025 | 18.860 ± 0.854 |
| opposite_exact/1 | 6.341 ± 0.001 | 4.768 ± 0.001 | 12.592 ± 0.004 | 12.588 ± 0.001 † |
| opposite_exact/32 | 6.342 ± 0.001 | 4.714 ± 0.001 | 12.036 ± 0.007 | 13.347 ± 0.003 † |
| opposite_exact/4,096 | 6.759 ± 0.002 | 4.861 ± 0.001 | 16.008 ± 0.006 | 16.998 ± 0.001 † |
| opposite_scaled/1 | 6.332 ± 0.002 | 4.772 ± 0.001 | 12.013 ± 0.009 | 12.662 ± 0.004 † |
| opposite_scaled/32 | 6.290 ± 0.001 | 4.530 ± 0.002 | 12.016 ± 0.002 | 13.196 ± 0.156 † |
| opposite_scaled/4,096 | 6.681 ± 0.001 | 5.007 ± 0.000 | 16.209 ± 0.004 | 17.149 ± 0.012 † |
| opposite_axes/1 | 6.342 ± 0.002 | 4.768 ± 0.000 | 12.579 ± 0.004 | 12.586 ± 0.002 † |
| opposite_axes/32 | 6.342 ± 0.000 | 4.767 ± 0.000 | 12.014 ± 0.001 | 12.680 ± 0.001 † |
| opposite_axes/4,096 | 6.341 ± 0.001 | 4.767 ± 0.001 | 12.015 ± 0.002 | 14.494 ± 0.004 † |
| underflow/1 | 9.462 ± 0.009 | 7.622 ± 0.002 | 12.017 ± 0.010 | 12.584 ± 0.002 |
| underflow/32 | 9.058 ± 0.010 | 7.630 ± 0.379 | 12.015 ± 0.027 | 12.582 ± 0.001 |
| underflow/4,096 | 9.012 ± 0.427 | 7.242 ± 0.001 | 12.006 ± 0.004 | 12.555 ± 0.003 |
| shuffled/1 | 4.056 ± 0.001 | 4.053 ± 0.000 | 13.731 ± 0.002 † | 13.732 ± 0.003 † |
| shuffled/32 | 5.486 ± 0.001 | 5.002 ± 0.023 | 12.624 ± 0.003 † | 13.357 ± 0.003 † |
| shuffled/4,096 | 6.005 ± 0.001 | 5.245 ± 0.238 | 17.163 ± 0.016 † | 18.867 ± 0.850 † |
| underflow_varied/1 | 9.549 ± 0.001 | 7.722 ± 0.001 | 12.000 ± 0.002 | 12.682 ± 0.004 † |
| underflow_varied/32 | 9.075 ± 0.001 | 7.255 ± 0.001 | 12.018 ± 0.001 | 12.588 ± 0.001 † |
| underflow_varied/4,096 | 9.010 ± 0.001 | 7.245 ± 0.002 | 12.014 ± 0.001 | 13.157 ± 0.002 † |
| underflow_dense/1 | 76.283 ± 0.010 | 7.651 ± 0.002 | 12.018 ± 0.006 | 13.725 ± 0.001 |
| underflow_dense/32 | 76.337 ± 0.010 | 7.248 ± 0.000 | 12.682 ± 0.004 | 14.024 ± 0.002 |
| underflow_dense/4,096 | 75.997 ± 0.007 | 7.249 ± 0.003 | 16.304 ± 0.002 | 13.733 ± 0.002 |

Bench changes: `rotation_arc/lab.rs` (the variants above, `bevy_checked`, `bevy_f64_lean`, and
`axis_reversals_agree`); in `rotation_arc.rs` the lab engines, `ARC_COUNTERS`, the bit checks
(production against `previous::previous` off exact reversals and against `exact_f32_divided` on every
input; `domino` and the other f64-answer engines against `previous::previous` everywhere), and under
`ARC_BEVY_SUBSETS` one failing input of each raw Bevy API with both answers. In
`bench/js/rotation_arc.mjs`, the f32 answer is rebuilt for the WASM bit check.

Reproduce from `integra/`, in the throwaway arena sub-domino-eaxz described (`integra-model`,
`integra-math`, `serde_json`, `bevy_math`, these bins; `[lib]` = `bench/src/bin/rotation_arc/wasm.rs`):

```sh
ARC_VALIDATE_ONLY=1 ARC_ENGINES=integra,domino,exact_f32_divided,bevy_checked,bevy_f64_lean "$arena/target/release/rotation_arc" /tmp/rotation-arc-fixture.json
ARC_ENGINES=integra,domino,bevy,bevy_checked,bevy_f64,bevy_f64_checked,bevy_f64_lean quiet --pin 2 -- "$arena/target/release/rotation_arc"
ARC_BEVY_SUBSETS=1 ARC_VALIDATE_ONLY=1 ARC_ENGINES=integra ARC_DATASETS=antiparallel,opposite_exact,underflow_dense "$arena/target/release/rotation_arc"
ARC_COUNTERS=1 ARC_ENGINES=integra,domino,exact_f32_inline,exact_f32_tail,bevy,bevy_checked,bevy_f64,bevy_f64_lean "$arena/target/release/rotation_arc"   # a PMU: the i9's WSL2
quiet --pin 2 -- node bench/js/rotation_arc.mjs /tmp/rotation-arc-fixture.json "$wasm" /work/refs/three.js /work/refs/engine
```
