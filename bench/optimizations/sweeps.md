# Sweeps and swept contacts

Write-ups of the moving-box sweep, swept box contact faces and capsule intervals for voxel terrain.

## Moving-box sweep

`spatial::sweep` expands the target and subtracts its motion before testing the
relative step. The packed slab reduction starts with `[0, 1 + 2^-24]`. It can
reject a contact outside the step after the first two axes and drops the separate
forward and end-of-step comparisons. The upper endpoint is the last f64 time
that rounds to `1.0f32`. The midpoint and disjoint slabs whose endpoints both
round to 1.0 have their own regression test. The sweep and its `Vec3` setup
inline across crates.

The screening compared a bounded running interval as used in Parry, the same
interval in the existing packed reduction, an f32 plane prefilter, selective
division during clipping, and an initial-overlap precheck. In the mixed 4,096
native fixture, those variants took 41.745, 41.115, 62.378, 42.189 and 53.420 ns
per query, respectively, versus 39.092 before and 36.461 for entry-first.
Selective division reached 27.408 ns on the WASM mixed fixture versus 29.086 for
entry-first, with slower native and WASM corner medians. The overlap precheck
reached 12.222 ns on the WASM inside fixture and 32.806 ns on mixed.
[Parry's bounded slab query](https://github.com/dimforge/parry/blob/b3c3584ce9be9bf6edb821fd7548b817087131ff/src/query/ray/ray_aabb.rs)
· [Williams et al. on slab tests](https://people.csail.mit.edu/amy/papers/box-jgt.pdf).

Finding the entry first skips divides on the exit planes that are beyond the
rounded product of entry time and speed. The optimized dev build previously
called out-of-line `Vec3` conversions for each sweep, which hid the cost of the
new branches in screening. With the same inlined setup in both loops, this
candidate took 15.180 vs 8.650 ns native and 23.493 vs 14.033 ns in WASM on the
4,096-query mixed batch. It was faster at counts 1 and 32 in both arenas.

The final arenas verify 786,456 queries per target against the previous
interval-based sweep and a scalar f64 reduction. The digest is
`751f8cc5c689dde7` on both targets. The timing fixtures add 32,768 bitwise
checks per target. They cover hits, misses, late contact, initial overlap,
parallel motion, grazing, corners and a mixture at counts 1, 32 and 4,096.

The native adapter uses Bevy's bounded cast with direction normalization.
The JavaScript adapters call the engines' ray-box APIs, check starting overlap,
and convert the returned point to a step fraction. The references agree on
hit decisions and within 4e-7 on the fractions in the timing fixtures.
[Bevy source](https://github.com/bevyengine/bevy/blob/7ea4827e16d5d50d48e22d9a249c554ad073f38a/crates/bevy_shape/src/bounding/raycast3d.rs)
· [three.js source](https://github.com/mrdoob/three.js/blob/b529cbbda2/src/math/Ray.js)
· [PlayCanvas source](https://github.com/playcanvas/engine/blob/9b2191916/src/core/shape/bounding-box.js).

First-pass medians are in ns/query on the Core Ultra 9 275HX. Rust 1.100.0 uses
dev opt-level 3 and Node 24.22.1 runs SIMD128 WASM. Each comparison uses 15
interleaved samples. Both Rust loops include the same inlined setup.

| Workload | Native previous | Native sweep | Bevy | WASM previous | WASM sweep | Fastest JS reference |
|---|---:|---:|---:|---:|---:|---:|
| Mixed/1 | 10.423 | **5.376** | 11.486 | 7.695 | **5.239** | 26.619 |
| Mixed/32 | 9.235 | **8.298** | 13.521 | 6.720 | **5.669** | 25.080 |
| Mixed/4,096 | 10.421 | 11.318 | 14.868 | 12.987 | **9.766** | 47.477 |
| Late/32 | 8.632 | **5.512** | 7.279 | 7.728 | **5.631** | 27.737 |
| Grazing/1 | 8.853 | 10.720 | 8.252 | 7.307 | **6.924** | 29.198 |

The new medians beat the previous sweep on 17 of 24 native rows and 23 of
24 WASM rows. The 4,096-query native mixed change is within the combined
median absolute deviations. Bevy leads the native grazing rows at counts 1
and 4,096. The sweep leads the JS references on all 24 WASM rows.

### Native mixed-batch follow-up

The initial 4,096-query mixed slowdown varied across reruns. In a pinned
rerun of the original implementations the interval-based path took 8.455 ns
and the first clipped path took 7.830 ns. The fixtures also give early clipping
different amounts of work to save. At 32 queries it skipped the z divide on
11 more queries than the old interval path did. At 4,096 that was 772 more
queries, or 19% of the batch versus 34% at 32. Another 1,173 queries (29%) had
at least one zero direction component. The input grew from 2.25 KiB to 288 KiB,
so this comparison changes both the branch sequence and the working set.

The first clipped x86-64 loop emitted separate conditional branches for the
three zero-direction tests and entered a scalar reduction for parallel motion.
The revised sweep uses one SSE2 comparison and mask for that dispatch and
keeps parallel queries in the packed step reduction. It tests containment on
stationary axes and skips their divisions. Screening also tried always
dividing z, forcing branchless selection of the result and packing x and y into
separate lanes. Their gains varied more across fixtures or came with slower
grazing and parallel cases.

Pinned dev-profile timings below use 73 interleaved samples per comparison,
with both versions of clipping and the original interval path in the same
binary. The three CPU numbers are Linux logical CPUs on the same 275HX.

| Mixed / 4,096 (ns/query) | Original interval | First clipped | Revised clipped |
|---|---:|---:|---:|
| CPU 3 | 9.228 | 9.773 | 10.089 |
| CPU 7 | 10.032 | 9.852 | 9.199 |
| CPU 12 | 9.970 | 9.801 | 8.093 |

The revised path beat the first clipped one in 68 of 72 comparisons by
median paired difference. At 4,096, grazing improved on all three CPUs and
corner had a paired loss of up to 1.29 ns. Mixed improved on two CPUs in
this run and on one CPU in a separate six-variant screening binary. The
sandbox exposed no branch or cache hardware counters for attributing the
original result to either effect. The updated sweep still agrees bit for
bit with the interval path on 786,456 queries per target.

Reproduce from `integra/` with a narrow dev-profile build. The full bench
workspace also exposes the native `box_sweep` binary.

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "box-sweep-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/box_sweep/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "box_sweep"
path = "$PWD/bench/src/bin/box_sweep.rs"
[dependencies]
integra-kernel = { path = "$PWD/crates/kernel" }
integra-spatial = { path = "$PWD/crates/spatial" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
bevy_shape = "=0.20.1"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
EOF
cargo run --manifest-path "$arena/Cargo.toml" --bin box_sweep
cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
node bench/js/box_sweep.mjs "$arena/target/wasm32-unknown-unknown/debug/box_sweep_arena.wasm"
```

### Zero-axis dispatch and re-audit (rug-pzd4, 2026-11-24)

**Closes the native grazing row under Below the bar.** Production now leads Bevy on all 24
native rows and three.js and PlayCanvas on all 24 WASM rows. Hit decisions and fraction bits
are unchanged: the verification digest is still `751f8cc5c689dde7` on both targets.

The grazing deficit in the first-pass table came from the first clipped path. With the
revised path above, the sweep led Bevy on grazing at counts 1 and 32 but not reliably at
4,096: 6.972 vs 6.043, 5.727 vs 6.009 and 6.127 vs 6.381 ns in three pinned runs. That
fixture changes the idle axis from query to query, and the revised path branches once per
zero axis. Production now takes one branch on whether one or two axes remain active. One
active axis runs one slab. With two, a table on the zero mask picks them, so which axis is
idle costs no branch. The slabs, their quotients and the reduction are those of the packed
path, so the bits are too. The WASM path is unchanged.

Rejected candidates for zero-axis directions, from the same arena:

| Candidate | Evidence |
|---|---|
| Revised path (one branch per zero axis), kept frozen as `before` | Fastest when the mask repeats (parallel/32 3.271 vs 3.565), but grazing/4,096 6.127 ± 0.254 vs Bevy 6.381 ± 0.192, and 6.972 vs 6.043 in an earlier run |
| Divide all three axes, with a NaN divisor on idle axes | grazing 6.465 / 6.472 / 6.447 and parallel 6.434 / 6.455 / 6.422 at 1 / 32 / 4,096: the third division costs more than the branch |
| Pair table for every mask; one active axis runs its slab twice (kept as `table`) | parallel 5.016 / 4.930 / 4.865 vs production 3.825 / 3.565 / 3.759 |
| First and last active axis by mask selection, no table | grazing 5.258 / 5.078 / 5.072, parallel 5.236 / 5.113 / 5.173: no faster than the table |

The audit found the comparison sound. Bevy's side is its bounded cast,
`RayCast3d::aabb_intersection_at`, after `Dir3A::new_and_length`. Normalizing is part of
Bevy's contract: `Dir3A::new_unchecked` on the raw step panics on its debug assertion,
so the cheaper unnormalized call is not a valid use. Each fixture is timed only if Bevy agrees
with the interval reference on every hit decision and within 4e-7 on every fraction. The
fixtures cover hits, misses, late contact, starting overlap, motion along an axis,
grazing along a face, corners and a mixture.

Medians ± MAD in ns/query, 15 interleaved samples of at least 10 ms thread CPU, dev profile
(opt-level 3), Rust 1.100.0 on the Core Ultra 9 275HX. Native ran under
`quiet --pin 2` on cores 12 and 14; before it started, 1.8 of 16 cores were busy (load
10.6), and the rest of the machine kept 2.8 cores busy while it ran. *Before this pass* is
the revised path, frozen in `box_sweep/candidates.rs`. Directions without zero axes
(hit, miss, late, inside, corner) take the same code as before. The mixed rows include
the frozen copy's second zero-axis test on those queries.

| Workload | Count | Previous (interval) | Before this pass | Production | Bevy |
|---|---:|---:|---:|---:|---:|
| hit | 1 | 5.673 ± 0.055 | (same path) | 4.945 ± 0.126 | 6.387 ± 0.332 |
| hit | 32 | 5.975 ± 0.206 | (same path) | 4.964 ± 0.113 | 6.092 ± 0.170 |
| hit | 4,096 | 6.441 ± 0.304 | (same path) | 5.601 ± 0.236 | 6.601 ± 0.246 |
| miss | 1 | 4.978 ± 0.086 | (same path) | 4.849 ± 0.127 | 6.241 ± 0.173 |
| miss | 32 | 4.861 ± 0.049 | (same path) | 4.001 ± 0.083 | 6.094 ± 0.046 |
| miss | 4,096 | 4.906 ± 0.153 | (same path) | 4.166 ± 0.081 | 5.933 ± 0.088 |
| late | 1 | 5.764 ± 0.131 | (same path) | 4.843 ± 0.134 | 5.986 ± 0.064 |
| late | 32 | 6.051 ± 0.365 | (same path) | 4.043 ± 0.075 | 6.155 ± 0.368 |
| late | 4,096 | 5.698 ± 0.095 | (same path) | 4.119 ± 0.148 | 6.140 ± 0.240 |
| inside | 1 | 5.882 ± 0.225 | (same path) | 4.900 ± 0.100 | 6.284 ± 0.094 |
| inside | 32 | 6.059 ± 0.357 | (same path) | 5.091 ± 0.192 | 6.201 ± 0.235 |
| inside | 4,096 | 5.893 ± 0.184 | (same path) | 5.177 ± 0.249 | 6.271 ± 0.175 |
| parallel | 1 | 4.635 ± 0.080 | 3.496 ± 0.073 | 3.825 ± 0.082 | 6.359 ± 0.199 |
| parallel | 32 | 4.305 ± 0.115 | 3.271 ± 0.052 | 3.565 ± 0.064 | 6.192 ± 0.186 |
| parallel | 4,096 | 5.471 ± 0.265 | 4.405 ± 0.164 | 3.759 ± 0.071 | 6.286 ± 0.120 |
| grazing | 1 | 6.509 ± 0.288 | 4.666 ± 0.144 | 5.336 ± 0.420 | 6.509 ± 0.177 |
| grazing | 32 | 5.933 ± 0.220 | 4.504 ± 0.144 | 5.173 ± 0.143 | 6.215 ± 0.249 |
| grazing | 4,096 | 8.585 ± 0.666 | 6.127 ± 0.254 | 5.160 ± 0.111 | 6.381 ± 0.192 |
| corner | 1 | 3.643 ± 0.044 | (same path) | 3.511 ± 0.102 | 6.288 ± 0.111 |
| corner | 32 | 5.026 ± 0.133 | (same path) | 4.488 ± 0.118 | 6.306 ± 0.232 |
| corner | 4,096 | 7.814 ± 0.862 | (same path) | 7.212 ± 0.738 | 8.078 ± 0.490 |
| mixed | 1 | 5.982 ± 0.136 | 3.535 ± 0.105 | 3.546 ± 0.061 | 6.252 ± 0.292 |
| mixed | 32 | 5.473 ± 0.263 | 4.250 ± 0.033 | 4.569 ± 0.038 | 5.938 ± 0.129 |
| mixed | 4,096 | 6.256 ± 0.341 | 8.484 ± 1.038 | 6.655 ± 0.205 | 8.389 ± 0.556 |

WASM (SIMD128, Node 24.22.1), the same fixtures under `quiet --pin 2` on cores 9 and 13. Before it started, 2.3 of 16
cores were busy (load 16.1), and the rest of the machine kept 3.9 cores busy while it ran.
The WASM kernel did not change in this pass. The JS references are three.js `Ray.intersectBox`
and PlayCanvas `BoundingBox.intersectsRay`, with the same overlap check and fraction
conversion as before.

| Workload | Count | Previous | Production | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| hit | 1 | 7.462 ± 0.190 | 6.760 ± 0.214 | 26.578 ± 1.445 | 37.816 ± 2.761 |
| hit | 32 | 7.477 ± 0.356 | 6.557 ± 0.438 | 26.543 ± 1.108 | 34.695 ± 0.704 |
| hit | 4,096 | 7.518 ± 0.194 | 6.452 ± 0.267 | 48.838 ± 1.203 | 58.941 ± 2.031 |
| miss | 1 | 6.844 ± 0.416 | 7.032 ± 0.303 | 20.842 ± 0.363 | 31.867 ± 3.493 |
| miss | 32 | 6.312 ± 0.209 | 5.286 ± 0.336 | 21.862 ± 0.962 | 29.617 ± 1.077 |
| miss | 4,096 | 6.300 ± 0.194 | 7.331 ± 0.185 | 45.394 ± 1.498 | 53.724 ± 2.444 |
| late | 1 | 7.334 ± 0.290 | 6.544 ± 0.262 | 25.407 ± 0.914 | 34.789 ± 0.683 |
| late | 32 | 7.132 ± 0.286 | 5.029 ± 0.119 | 25.367 ± 0.786 | 33.820 ± 0.953 |
| late | 4,096 | 7.074 ± 0.195 | 7.215 ± 0.215 | 48.580 ± 1.421 | 58.638 ± 1.282 |
| inside | 1 | 7.354 ± 0.227 | 6.733 ± 0.397 | 14.854 ± 0.508 | 15.534 ± 0.294 |
| inside | 32 | 7.071 ± 0.267 | 6.239 ± 0.267 | 14.718 ± 0.287 | 15.520 ± 0.404 |
| inside | 4,096 | 7.159 ± 0.255 | 6.481 ± 0.126 | 14.223 ± 0.329 | 15.578 ± 0.278 |
| parallel | 1 | 6.277 ± 0.358 | 5.730 ± 0.216 | 27.408 ± 0.933 | 35.348 ± 1.424 |
| parallel | 32 | 5.606 ± 0.180 | 5.051 ± 0.348 | 27.110 ± 1.425 | 34.399 ± 1.431 |
| parallel | 4,096 | 11.001 ± 0.372 | 9.812 ± 0.252 | 33.994 ± 0.669 | 45.506 ± 1.707 |
| grazing | 1 | 6.986 ± 0.111 | 6.508 ± 0.207 | 27.051 ± 0.451 | 36.206 ± 1.834 |
| grazing | 32 | 6.416 ± 0.161 | 5.824 ± 0.192 | 27.571 ± 1.113 | 34.350 ± 1.045 |
| grazing | 4,096 | 13.106 ± 0.484 | 10.625 ± 0.449 | 41.032 ± 1.671 | 52.057 ± 1.130 |
| corner | 1 | 5.129 ± 0.148 | 5.292 ± 0.203 | 19.659 ± 0.382 | 28.171 ± 0.679 |
| corner | 32 | 6.399 ± 0.215 | 5.818 ± 0.329 | 21.290 ± 0.773 | 31.652 ± 0.702 |
| corner | 4,096 | 12.608 ± 0.497 | 8.629 ± 0.730 | 38.382 ± 1.192 | 54.800 ± 1.262 |
| mixed | 1 | 7.557 ± 0.173 | 5.374 ± 0.195 | 25.472 ± 0.949 | 34.548 ± 0.974 |
| mixed | 32 | 6.378 ± 0.116 | 5.440 ± 0.280 | 24.793 ± 1.253 | 30.852 ± 0.610 |
| mixed | 4,096 | 13.565 ± 0.980 | 10.030 ± 0.359 | 45.317 ± 0.704 | 58.461 ± 1.189 |

On the WASM rows, production trails the previous interval sweep on miss/1, miss/4,096,
late/4,096 and corner/1, as in the original pass. Every row leads both JS engines, by 2.2–7.6×.

At the call sites (`rules/src/combat/projectiles.rs`), one projectile sweeps against every
prop and body in a tick. Bodies share the projectile's step, so the zero mask repeats through
the scan. In that pattern the frozen branches are 0.3–0.7 ns faster at counts 1 and 32
(grazing/1 4.666 vs 5.336; parallel/32 3.271 vs 3.565). The production dispatch gives up that
much to stay ahead of Bevy when the mask varies.

Reproduce with the manifest above (`box_sweep --verify` checks bits only). The WASM build
needs `RUSTFLAGS="-C target-feature=+simd128"` when the arena is outside `integra/`, whose
`.cargo/config.toml` sets it.

## Swept box contact faces (salmon-rm9s)

`spatial::entry_face` reconstructs the point and face normal for projectile
impacts. It checks the span of the step extended to twice its length against
both planes of each slab. Strict separation on a finite axis rejects the
query before any divisions, including when the bounds were supplied in
reverse order. The SIMD128 build checks the three axes together. The existing
precise slab kernel clips surviving steps, then a reduction of three
independent f32 face times chooses the face. This retains the lowest axis index on a tie,
even when the f64 times differ. Parallel axes and NaN face times cannot win.

The verification compares 393,216 contacts per target with the previous
kernel, including 262,144 full-domain bit patterns. The finite fixtures also
check an independent scalar f64 interval. Hit decisions, contact and normal
bits agree. NaN payloads are unspecified. The shared digest is
`1850326f7be2b444`.

The arena times hit, miss, late, inside, axis-aligned, grazing, equal-entry
and mixed batches of 1, 32 and 4,096. Bevy 0.20.1 uses
`RayCast3d::aabb_intersection_at` with segment normalization and contact
reconstruction. The [Parry slab port](https://github.com/dimforge/parry/blob/master/src/query/clip/clip_aabb_line.rs)
tracks the winning near face during clipping and uses Integra's tie and
interior rules. three.js `b529cbbda2` and PlayCanvas `9b2191916` use their
ray/box kernels with the same contact reconstruction. Peers must agree on
the hit and face and match the contact point to within 10 μm before a fixture
is timed. The Bevy and Parry paths use f32 slab arithmetic. The web adapters
recover the segment fraction from the intersection point and use Integra's
f32 face rule.

Medians ± MAD in ns/query on the Core Ultra 9 275HX with Rust 1.100.0 at
dev opt-level 3 and Node 24.22.1. Each row uses 11 interleaved samples
calibrated to at least 10 ms. Native uses thread CPU time and V8 uses
monotonic wall time.

| Workload | Count | Target | Previous | Production | Fastest peer |
|---|---:|---|---:|---:|---:|
| Mixed | 1 | Native | 28.893 ± 0.680 | 18.154 ± 0.662 | Bevy 23.035 ± 1.021 |
| Mixed | 32 | Native | 25.598 ± 0.321 | 17.584 ± 0.227 | Bevy 23.022 ± 0.867 |
| Mixed | 4,096 | Native | 33.537 ± 1.581 | 20.196 ± 0.282 | Parry port 29.702 ± 1.733 |
| Hit | 4,096 | Native | 40.226 ± 1.030 | 24.069 ± 0.857 | Parry port 31.666 ± 1.142 |
| Miss | 4,096 | Native | 5.329 ± 0.179 | 4.510 ± 0.183 | Bevy 8.465 ± 0.187 |
| Late | 4,096 | Native | 6.146 ± 0.260 | 6.645 ± 0.366 | Bevy 8.702 ± 0.259 |
| Mixed | 1 | WASM | 21.079 ± 2.201 | 21.028 ± 1.630 | three.js 112.258 ± 5.653 |
| Mixed | 32 | WASM | 22.225 ± 0.483 | 19.198 ± 0.541 | three.js 115.946 ± 4.453 |
| Mixed | 4,096 | WASM | 33.140 ± 0.734 | 26.955 ± 1.497 | three.js 145.822 ± 4.888 |
| Hit | 4,096 | WASM | 48.428 ± 5.957 | 42.572 ± 5.867 | three.js 251.933 ± 27.570 |
| Miss | 4,096 | WASM | 7.591 ± 0.552 | 6.632 ± 0.110 | three.js 52.374 ± 1.352 |
| Late | 4,096 | WASM | 8.481 ± 0.516 | 8.800 ± 0.426 | three.js 76.845 ± 2.497 |

Production led both peers on all 24 rows on each target in the displayed run
and in a repeat calibrated to 8 ms. No row regressed against the previous
implementation beyond the sum of the two sample MADs in either run.
Screening with precise step clipping alone took 11.275 ns
on native miss/4,096 against Bevy's 9.903. An early check for rays pointing
away recovered those misses but left late/4,096 at 8.760 versus Bevy's 8.733.
The extended span also rejects late misses. On WASM, the scalar span check
took 13.884 ns on miss/4,096 against the previous kernel's 7.796. SIMD128
reduced that overhead. Explicit SSE2 face selection lost to the portable
reduction in screening, at 28.551 versus 16.423 ns for mixed/4,096.

Reproduce from `integra/` with the standalone manifest under *Moving-box sweep*.
Replace `box-sweep-arena` with `entry-face-arena` and `box_sweep` with
`entry_face` in the manifest and commands.

### Contact faces re-audit (rug-pzd4, 2026-11-24)

The claims hold, and the kernel is unchanged. Since the step clipping now runs through the
zero-axis dispatch above, the verification was re-run. It passes on both targets with
digest `1850326f7be2b444` (393,216 contacts). The Bevy side is Bevy's own bounded cast
(`Dir3A::new_and_length`, `RayCast3d::aabb_intersection_at`) on the grown box. The Parry
side ports `clip_aabb_line`. Both reconstruct contact and face with integra's rules, and every
fixture is timed only once every peer agrees. The fixtures cover hits, misses, late contact,
starting inside, axis-aligned steps (two zero axes), grazing steps (one zero axis), edge ties
and a mixture.

Natively, in a calm quiet run, production leads Bevy and the Parry port on all 24 rows. On
grazing/1 and grazing/32 the lead is within the combined MADs. Late/4,096 still trails the
frozen kernel (5.441 vs 5.296), as the original pass recorded. A first run under heavy load
(11.5 other cores busy) had grazing/32 and mixed/1 behind Bevy and the Parry port in median,
within the MADs; the calm repeat reversed both. In WASM, production leads three.js and
PlayCanvas on all 24 rows, by 2.4–8.7×. Under that load it trailed the frozen kernel on
mixed/1, grazing/1 (MAD 36 ns) and late/4,096.

Dev profile (opt-level 3), Rust 1.100.0, 11 interleaved samples of at least 10 ms. Native
ran under `quiet --pin 2` on cores 4 and 13. Before it started, 2.9 of 16 cores were busy
(load 8.5), and the rest of the machine kept 1.4 cores busy while it ran. Medians ± MAD in
ns/query.

| Workload | Count | Previous | Production | Bevy | Parry port |
|---|---:|---:|---:|---:|---:|
| hit | 1 | 35.103 ± 0.385 | 24.406 ± 0.289 | 28.717 ± 0.275 | 32.092 ± 0.318 |
| hit | 32 | 32.039 ± 0.134 | 20.748 ± 0.507 | 25.759 ± 0.379 | 27.235 ± 0.297 |
| hit | 4,096 | 37.999 ± 0.724 | 23.938 ± 0.972 | 36.901 ± 0.430 | 29.447 ± 0.379 |
| miss | 1 | 5.000 ± 0.069 | 3.070 ± 0.030 | 7.520 ± 0.037 | 10.677 ± 0.055 |
| miss | 32 | 4.693 ± 0.027 | 2.624 ± 0.029 | 6.931 ± 0.057 | 10.747 ± 0.041 |
| miss | 4,096 | 5.056 ± 0.236 | 5.004 ± 0.259 | 7.563 ± 0.159 | 18.353 ± 0.293 |
| late | 1 | 5.453 ± 0.090 | 3.109 ± 0.037 | 7.629 ± 0.159 | 10.932 ± 0.050 |
| late | 32 | 5.241 ± 0.048 | 3.478 ± 0.030 | 6.971 ± 0.026 | 11.239 ± 0.053 |
| late | 4,096 | 5.296 ± 0.058 | 5.441 ± 0.283 | 7.541 ± 0.127 | 18.142 ± 0.213 |
| inside | 1 | 34.888 ± 0.594 | 24.044 ± 0.177 | 28.551 ± 0.262 | 31.947 ± 0.294 |
| inside | 32 | 31.696 ± 0.214 | 20.635 ± 0.232 | 26.059 ± 0.586 | 27.826 ± 0.370 |
| inside | 4,096 | 37.210 ± 0.558 | 23.034 ± 0.297 | 36.783 ± 0.267 | 29.402 ± 0.262 |
| axis_aligned | 1 | 31.712 ± 0.251 | 24.429 ± 0.229 | 26.364 ± 0.248 | 30.676 ± 0.072 |
| axis_aligned | 32 | 28.722 ± 0.232 | 20.343 ± 0.158 | 22.576 ± 0.118 | 26.557 ± 0.264 |
| axis_aligned | 4,096 | 29.811 ± 0.129 | 21.944 ± 0.167 | 25.485 ± 0.259 | 28.141 ± 0.247 |
| grazing | 1 | 33.741 ± 0.398 | 27.071 ± 0.865 | 27.807 ± 0.256 | 31.864 ± 0.486 |
| grazing | 32 | 31.066 ± 0.306 | 23.168 ± 0.223 | 23.422 ± 0.117 | 27.333 ± 0.288 |
| grazing | 4,096 | 33.067 ± 0.273 | 24.264 ± 0.238 | 31.524 ± 0.613 | 29.154 ± 0.247 |
| edge_tie | 1 | 34.839 ± 0.516 | 24.108 ± 0.162 | 28.763 ± 0.333 | 31.812 ± 0.184 |
| edge_tie | 32 | 34.103 ± 0.205 | 23.522 ± 0.104 | 28.165 ± 0.112 | 31.355 ± 0.104 |
| edge_tie | 4,096 | 35.029 ± 0.291 | 24.082 ± 0.319 | 31.503 ± 0.294 | 31.962 ± 0.541 |
| mixed | 1 | 27.298 ± 0.221 | 19.711 ± 0.163 | 21.005 ± 0.147 | 20.981 ± 0.040 |
| mixed | 32 | 26.003 ± 0.640 | 19.916 ± 1.009 | 22.923 ± 1.267 | 26.584 ± 1.484 |
| mixed | 4,096 | 32.029 ± 1.185 | 20.626 ± 0.525 | 34.358 ± 0.996 | 29.053 ± 0.593 |

WASM SIMD128 in Node 24.22.1, three.js `b529cbbda2`, PlayCanvas `9b2191916`. It ran under
`quiet --pin 2` on cores 2 and 15. Before it started, 3.0 of 16 cores were busy (load 25.3),
and the rest of the machine kept 11.5 cores busy while it ran.

| Workload | Count | Previous | Production | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| hit | 1 | 38.421 ± 0.481 | 33.149 ± 1.494 | 165.080 ± 17.392 | 221.327 ± 51.360 |
| hit | 32 | 31.170 ± 1.314 | 28.333 ± 1.722 | 202.714 ± 21.602 | 220.771 ± 17.771 |
| hit | 4,096 | 47.896 ± 1.189 | 40.114 ± 1.876 | 245.213 ± 3.291 | 266.510 ± 5.340 |
| miss | 1 | 13.148 ± 0.394 | 7.770 ± 0.422 | 35.711 ± 1.251 | 107.611 ± 8.048 |
| miss | 32 | 10.042 ± 0.927 | 6.460 ± 0.114 | 34.053 ± 0.658 | 52.573 ± 1.481 |
| miss | 4,096 | 10.909 ± 0.441 | 6.849 ± 0.179 | 59.366 ± 1.514 | 80.249 ± 1.184 |
| late | 1 | 12.071 ± 1.018 | 9.128 ± 1.256 | 60.135 ± 2.269 | 133.501 ± 17.526 |
| late | 32 | 11.367 ± 0.671 | 10.382 ± 2.229 | 63.215 ± 7.134 | 88.662 ± 8.083 |
| late | 4,096 | 12.279 ± 0.784 | 15.095 ± 2.166 | 93.047 ± 2.227 | 119.073 ± 5.632 |
| inside | 1 | 39.755 ± 3.759 | 32.688 ± 2.198 | 155.861 ± 6.493 | 150.768 ± 8.101 |
| inside | 32 | 32.877 ± 1.194 | 30.138 ± 1.733 | 188.590 ± 16.087 | 189.070 ± 17.692 |
| inside | 4,096 | 53.050 ± 1.767 | 46.636 ± 1.711 | 194.116 ± 11.789 | 202.842 ± 7.422 |
| axis_aligned | 1 | 32.969 ± 1.044 | 31.774 ± 1.503 | 113.172 ± 4.820 | 128.570 ± 6.197 |
| axis_aligned | 32 | 30.987 ± 2.191 | 30.075 ± 2.777 | 141.235 ± 3.962 | 178.959 ± 22.620 |
| axis_aligned | 4,096 | 42.869 ± 5.674 | 40.027 ± 3.325 | 171.877 ± 17.486 | 197.751 ± 14.949 |
| grazing | 1 | 40.689 ± 5.533 | 70.611 ± 36.258 | 166.484 ± 15.668 | 188.608 ± 36.575 |
| grazing | 32 | 37.247 ± 3.791 | 31.762 ± 3.738 | 199.394 ± 19.091 | 228.158 ± 29.121 |
| grazing | 4,096 | 53.983 ± 8.323 | 46.268 ± 2.604 | 255.309 ± 15.192 | 289.735 ± 30.916 |
| edge_tie | 1 | 44.204 ± 1.676 | 36.534 ± 4.191 | 225.388 ± 18.520 | 263.485 ± 16.919 |
| edge_tie | 32 | 37.834 ± 2.454 | 33.517 ± 2.296 | 239.323 ± 11.998 | 265.432 ± 11.962 |
| edge_tie | 4,096 | 41.936 ± 1.847 | 41.081 ± 2.245 | 223.571 ± 5.634 | 251.141 ± 2.490 |
| mixed | 1 | 29.594 ± 4.869 | 30.864 ± 3.088 | 180.654 ± 17.979 | 204.703 ± 14.124 |
| mixed | 32 | 34.495 ± 5.812 | 30.902 ± 4.381 | 224.603 ± 75.812 | 249.203 ± 46.719 |
| mixed | 4,096 | 38.186 ± 1.970 | 31.549 ± 3.169 | 189.491 ± 11.035 | 224.766 ± 11.262 |

## Capsule intervals for voxel terrain (bush-hxe4)

`Shape::interval` now projects onto horizontal capsule segments once per column.
The squared horizontal distance can reject the whole column. Sloped and upright
capsules first check the distance to the rectangle enclosing their projected
segment, using the endpoints of the rounded projection. A coordinate bound
keeps the projection arithmetic finite when taking this shortcut. For surviving
columns, the existing ternary search and bisections stop once rounding leaves
the selected bounds unchanged. Their iteration caps, strict radius test and
returned height bits are preserved.

The closed-form candidate intersects the infinite cylinder, clips it at the cap
planes, and joins it to the two sphere intervals. This follows the same
decomposition as [Geometric Tools' line–capsule query](https://github.com/davideberly/GeometricTools/blob/master/GTE/Mathematics/IntrLine3Capsule3.h)
and [PhysX's ray–capsule query](https://github.com/NVIDIA-Omniverse/PhysX/blob/main/physx/source/geomutils/src/intersection/GuIntersectionRayCapsule.cpp).
It changes 5,165 of 20,480 fixture intervals and 2,732 of
122,880 stamped brick-column byte arrays. For example, rounding a root onto the
voxel midpoint can make a partial fill become a full voxel. The candidate stays
in the arena. The Bevy, three.js and PlayCanvas arenas have no equivalent
height-interval operation with the voxel rounding contract.

Production and the frozen search agree on 151,748 interval checks and 122,880
brick-column byte arrays per target, including touching and adjacent inputs,
zero-radius and degenerate segments, and arbitrary float bit patterns.
Both targets produce digest `a0c40fcf74557d50`. The matter crate also checks
the midpoint case through the public bake path.

Medians ± MAD in ns/query at 4,096 queries. Rust 1.100.0 used dev opt-level 3
on the Core Ultra 9 275HX, with SIMD128 WASM in Node 24.22.1. Each arena
rotates 11 samples of at least 8 ms over each implementation. The horizontal,
sloped and upright shapes come from the Ravine Stream, Fallen Beam and Side
Gate Arch stamps. The grazing fixture adds tangencies and voxel midpoint
boundaries. Production improved all 15 tested rows per target.

| Workload | Native previous | Native production | Native quadratic | WASM previous | WASM production | WASM quadratic |
|---|---:|---:|---:|---:|---:|---:|
| Horizontal | 1273.046 ± 31.566 | 132.544 ± 2.983 | 22.455 ± 1.479 | 367.147 ± 25.239 | 89.678 ± 7.990 | 9.020 ± 0.514 |
| Sloped | 1050.998 ± 10.565 | 339.850 ± 4.278 | 18.210 ± 0.301 | 350.373 ± 11.308 | 157.543 ± 7.393 | 7.414 ± 0.355 |
| Upright | 1173.178 ± 28.468 | 298.925 ± 13.108 | 19.131 ± 0.265 | 244.375 ± 3.707 | 111.920 ± 2.138 | 7.106 ± 0.126 |
| Grazing | 1395.747 ± 10.589 | 179.853 ± 6.964 | 20.527 ± 0.384 | 305.368 ± 8.666 | 102.564 ± 1.748 | 7.546 ± 0.160 |
| Mixed | 1247.596 ± 27.733 | 253.410 ± 3.260 | 19.513 ± 0.312 | 329.980 ± 5.316 | 132.578 ± 4.067 | 7.196 ± 0.105 |

The base baker shares each interval across the vertical bricks of a capsule
stamp. Its temporary cache holds one brick column's 256 samples, including
misses. Each stamp still applies in its configured order. In Walled Pass,
the 66 capsule stamps' bounds cover 212,992 interval calls before extent
clipping. Sharing reduces that upper bound to 99,328.

The native bake arena generates each level's patched biome once, then times
11 calls to `Base::new` per build. Medians ± MAD are in ms. The interval-only
build measures the interval changes with the original brick traversal.
All three builds produce the same brick counts and digests of coordinates
and voxel bytes on each fixture.

| Level and stamps | Original | Interval only | Final | Bricks | Digest |
|---|---:|---:|---:|---:|---|
| Walled Pass, all | 777.093 ± 26.180 | 679.187 ± 58.464 | 421.455 ± 17.374 | 6,180 | `c6edad144c52f02b` |
| Walled Pass, capsules | 458.297 ± 96.764 | 119.022 ± 3.439 | 58.681 ± 1.550 | 236 | `ea5b870bb85629fb` |
| Akagiri Gorge, all | 421.904 ± 18.790 | 368.518 ± 3.766 | 365.944 ± 5.686 | 5,379 | `f0d322769d2097fe` |
| Akagiri Gorge, capsules | 20.488 ± 0.576 | 3.797 ± 0.397 | 3.351 ± 0.090 | 31 | `37c7cc811d849842` |
| Seiryo Ruins, all | 39.508 ± 1.838 | 35.849 ± 2.992 | 35.236 ± 3.273 | 515 | `9f17ceaf25a1e3ee` |
| Seiryo Ruins, capsules | 11.112 ± 0.387 | 3.584 ± 0.200 | 3.887 ± 0.342 | 18 | `530833a9797411f6` |

The full Walled Pass bake varied with host load. In screening, sharing alone
took the capsule-only bake from 93.6 ms to 53.8–58.2 ms. Akagiri Gorge and
Seiryo Ruins have single-layer capsule stamps and use the original traversal.

Reproduce from `integra/` with a standalone dev-profile arena.

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "capsule-interval-arena"
version = "0.0.0"
edition = "2024"

[dependencies]
integra-kernel = { path = "$PWD/crates/kernel" }
integra-math = { path = "$PWD/crates/math" }
integra-matter = { path = "$PWD/crates/matter" }
integra-terrain = { path = "$PWD/crates/terrain" }

[profile.dev]
opt-level = 3
debug = "line-tables-only"

[lib]
path = "$PWD/bench/src/bin/capsule_interval.rs"
crate-type = ["cdylib"]

[[bin]]
name = "capsule_interval"
path = "$PWD/bench/src/bin/capsule_interval.rs"
EOF
cargo run --manifest-path "$arena/Cargo.toml" --bin capsule_interval
cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
node bench/js/capsule_interval.mjs "$arena/target/wasm32-unknown-unknown/debug/capsule_interval_arena.wasm"
cargo run --manifest-path "$arena/Cargo.toml" --bin capsule_interval -- --bake games/shinobi-society/data walled-pass
```

### Capsule intervals re-audit (rug-pzd4, 2026-11-24)

The claims hold. The kernel is unchanged, and production still returns the frozen search's bits.
The verification passes on both targets with digest `a0c40fcf74557d50` (151,748 interval checks
and 122,880 stamped brick columns). Production leads the frozen search on all 15 rows on each
target: 2.0–66× natively, 1.5–18× in WASM. The closed-form candidate is up to 31× faster than
production on batches (production is faster on native sloped/1 and upright/1). It still changes
5,165 intervals and 2,732 stamped column byte arrays, so it stays rejected.

No engine offers an equivalent to time. Bevy 0.20.1's `RayCast3d` casts only against
`Aabb3d` and `BoundingSphere`, and `Capsule3d` has no ray or line query. three.js `Capsule`
has only `intersectsBox`, a conservative bounding test, and `Octree` tests it against
triangles. PlayCanvas has no capsule shape in `core/shape`.

The open lead is a hybrid that keeps every bit. The closed form would give a starting
endpoint. The same f32 inside test the search uses would then step it by single ulps to the
transition that the search converges on. That reproduces the search's endpoints exactly
wherever the inside test is monotone near the boundary, and falls back to the search where it
is not. It was not built in this pass.

Medians ± MAD in ns/query, dev profile (opt-level 3), Rust 1.100.0 and Node 24.22.1, 11
interleaved samples. Native and WASM ran in one `quiet --pin 2` batch on cores 2 and 15.
Before it started, 3.0 of 16 cores were busy (load 25.3), and the rest of the machine kept 11.5
cores busy while it ran, so the MADs are wider than in the table above. The bake timing was
not re-run.

| Workload | Queries | Native previous | Native production | Native quadratic |
|---|---:|---:|---:|---:|
| horizontal | 1 | 1965.835 ± 64.294 | 387.099 ± 9.763 | 25.404 ± 0.262 |
| horizontal | 32 | 1345.359 ± 48.160 | 129.798 ± 4.888 | 20.103 ± 0.524 |
| horizontal | 4,096 | 1385.929 ± 28.311 | 156.501 ± 5.175 | 20.979 ± 1.130 |
| sloped | 1 | 1096.921 ± 27.223 | 16.893 ± 0.731 | 18.590 ± 0.485 |
| sloped | 32 | 1188.691 ± 20.438 | 603.920 ± 13.531 | 19.300 ± 0.640 |
| sloped | 4,096 | 1232.523 ± 27.049 | 389.049 ± 11.540 | 19.798 ± 0.484 |
| upright | 1 | 1093.559 ± 19.354 | 16.540 ± 1.008 | 17.891 ± 0.922 |
| upright | 32 | 1367.463 ± 53.972 | 390.164 ± 7.882 | 19.015 ± 0.320 |
| upright | 4,096 | 1314.908 ± 46.044 | 331.910 ± 10.496 | 20.489 ± 1.253 |
| grazing | 1 | 1077.644 ± 20.843 | 19.739 ± 0.544 | 17.481 ± 0.813 |
| grazing | 32 | 1533.665 ± 48.924 | 192.792 ± 9.564 | 21.759 ± 0.949 |
| grazing | 4,096 | 1560.213 ± 40.907 | 197.881 ± 5.804 | 21.855 ± 1.200 |
| mixed | 1 | 1895.436 ± 66.938 | 370.650 ± 6.701 | 24.219 ± 0.726 |
| mixed | 32 | 1322.031 ± 26.293 | 343.962 ± 12.968 | 19.536 ± 0.391 |
| mixed | 4,096 | 1427.372 ± 62.942 | 285.118 ± 5.707 | 20.461 ± 0.664 |

| Workload | Queries | WASM previous | WASM production | WASM quadratic |
|---|---:|---:|---:|---:|
| horizontal | 1 | 316.885 ± 23.729 | 215.116 ± 22.135 | 9.318 ± 0.179 |
| horizontal | 32 | 266.224 ± 23.155 | 68.838 ± 2.123 | 9.301 ± 0.977 |
| horizontal | 4,096 | 398.990 ± 40.528 | 95.348 ± 4.172 | 10.083 ± 1.285 |
| sloped | 1 | 349.918 ± 61.374 | 19.064 ± 2.405 | 17.873 ± 3.859 |
| sloped | 32 | 270.913 ± 18.986 | 185.195 ± 7.422 | 9.132 ± 1.076 |
| sloped | 4,096 | 451.535 ± 39.144 | 181.038 ± 8.050 | 12.170 ± 2.073 |
| upright | 1 | 251.062 ± 28.377 | 15.958 ± 0.251 | 9.949 ± 2.120 |
| upright | 32 | 283.557 ± 15.906 | 147.098 ± 7.962 | 10.212 ± 1.023 |
| upright | 4,096 | 310.289 ± 34.059 | 138.364 ± 8.311 | 10.698 ± 1.531 |
| grazing | 1 | 279.782 ± 37.224 | 19.869 ± 0.646 | 9.863 ± 1.218 |
| grazing | 32 | 379.808 ± 20.919 | 107.639 ± 4.479 | 11.475 ± 0.879 |
| grazing | 4,096 | 354.687 ± 28.363 | 108.506 ± 2.593 | 10.194 ± 1.470 |
| mixed | 1 | 305.900 ± 15.883 | 202.803 ± 14.478 | 10.528 ± 1.542 |
| mixed | 32 | 254.118 ± 6.208 | 131.782 ± 7.014 | 8.125 ± 0.529 |
| mixed | 4,096 | 474.869 ± 30.594 | 170.662 ± 4.909 | 11.507 ± 2.640 |
