# Cylinder overlap

## Upright cylinder against a box (rug-pzd4, 2026-11-24)

`integra_spatial::cylinder_overlaps(b, x, z, radius, bottom, top)` asks whether an upright
cylinder overlaps a box; touching does not count. Structure placement
(`rules/src/villages/structures.rs`) calls it in its candidate filter for one cylinder against
each nearby box, during village generation and when the player places a structure. No
competitor has this exact test. The bench times the closest equivalents at the same contract,
and records where their own contract disagrees.

**Production now inlines and drops `clamp`'s assertion.** The shipped kernel had no
`#[inline]`, so the game's calls from another crate went through a call. It used `f32::clamp`,
whose `min <= max` assertion adds two compares and a branch, and which panics on NaN or reversed
bounds. Production is now `#[inline]`, and its clamp is a `max` then a `min` with the point as
the first operand. On x86 each is one `maxss` or `minss` that reads the bound straight from
memory: the instruction sequence of Bevy's `Aabb2d::closest_point` and `distance_squared`. For
ordered bounds the answer equals `clamp`'s, including NaN and infinite points, signed zeros and
equal endpoints. Where `clamp` panicked (NaN or reversed bounds), production now gives a defined
answer, the same on both targets.

Natively it leads the frozen kernel on every row: 1.2–1.4× on single queries and up to 3.5× on
batches (vertical/4,096). It ties Bevy's footprint arithmetic at the same contract within the
combined MADs on every row, with medians on either side; that is the same instruction sequence. Where Bevy's own `BoundingCircle::intersects`
agrees with the strict contract, production is ahead on 13 of 15 rows. It is within noise on
touching/1, and level on vertical/32, where both run the same early vertical exit. In WASM it
leads three.js and PlayCanvas on every row, by 1.6–43×. It leads the frozen kernel on 16 of 21
rows. It trails it at 4,096 queries on mixed (2.093 vs 1.804), overlap (2.488 vs 2.234) and
touching (1.841 vs 1.577), and at 32 on degenerate (0.931 vs 0.901) and vertical (0.709 vs
0.674). The run was loaded (see
below), and the MADs reach 0.33 ns at 4,096. A screening run under load 28 showed the same
trend: the point-second clamp was faster at 4,096 in WASM (mixed 1.751 vs 2.259). Taking that
form only in WASM would give native and WASM different answers for NaN bounds, so both targets
keep the form that ties Bevy natively.

### Competitors

- **Bevy** has no cylinder. Its closest test is `BoundingCircle::intersects(&Aabb2d)` on the
  box's footprint, after the same vertical interval test. It clamps the centre with
  `Aabb2d::closest_point` and compares `distance_squared` with `<=`. So touching counts as
  overlapping there, and it disagrees on the touching, degenerate and mixed fixtures; those are
  not timed for `bevy`. **Bevy at the same contract** (`bevy_strict`) runs the same
  `closest_point` and `distance_squared` calls with a strict `<`, and is timed on every fixture.
- **three.js** has no cylinder either. `Capsule.intersectsBox`, the conservative capsule-box
  check that `Octree` uses, compares the capsule's segment ends padded by the radius on each
  axis pair. It is a bounding test, not the exact footprint distance, and disagrees with the
  exact answer on most fixtures; it is timed only where it agrees. `Box2.distanceToPoint` on the
  footprint after the vertical test, compared with `<` against the radius, agrees everywhere.
- **PlayCanvas**: `BoundingBox.intersectsBoundingSphere`, with the sphere's centre at the
  box's mid-height after the vertical test, reduces to the footprint distance compared with
  `<=`. It disagrees where touching counts, as Bevy's does.

### Correctness

`cylinder_overlap --verify` (and the WASM `verify` export) checks 720,908 queries against the
frozen kernel and an f64 oracle. Every dataset gets 65,536 random queries. Another 262,144 mixed
queries replace the point, radius or vertical interval with zeros of both signs, infinities,
NaN, arbitrary bit patterns or ordinary values. Near-tangent cases at ±1 ulp on each side
complete the set. Production, the candidates and the frozen kernel must give the same answer on
every query. The oracle must agree except where f32 rounding decides (77,205 queries within
8 ulps of tangency, or with squares outside the f32 normal range). The digest is
`8c7938d8d20d61f9` on both targets. Every timed fixture is checked again before timing.

### Rejected candidates

From the same native run (ns/query):

| Candidate | What it does | Evidence |
|---|---|---|
| `inlined` | the frozen kernel, inlined, `clamp` kept | overlap/32 1.359 vs production 1.092; the assertion's compares and branch remain |
| `select` | `clamp` without the assertion, the bound as the first operand (`p < lo ? lo : p`), so the point is a register operand | overlap/32 1.104, corner/32 1.187 vs 1.144; trailed Bevy's strict arithmetic on 4–6 rows beyond the MADs in the previous run (overlap/32 1.064 vs 1.009) |
| `packed` | both axes' gaps in one SSE2/SIMD128 vector from two overlapping four-float loads of the bounds, then a horizontal sum | overlap/1 2.189, overlap/32 1.403: the shuffles and the horizontal reduction cost more than two scalar clamps |

The bench source also keeps two screened variants, verified with the rest. `minmax` uses
`f32::max` then `f32::min`, whose NaN-ignoring semantics need a compare and blend per call. In an
earlier quiet run it trailed Bevy on every single query (overlap/1 1.629 vs 1.290, corner/1
1.583 vs 1.314). `flat` folds the vertical test into the result without a branch. It was
screened in ordinary runs only and not timed under the quiet lane.

### Tables

2026-11-24, Core Ultra 9 275HX, Rust 1.100.0, dev profile (opt-level 3), 15 interleaved samples
of at least 10 ms of thread CPU per row. Native ran under `quiet --pin 2` on cores 3 and 7.
Before it started, 3.8 of 16 cores were busy (load 26.4), and the rest of the machine kept
6.8 cores busy while it ran. Medians ± MAD in ns/query. *Previous* is the shipped kernel,
frozen in `cylinder_overlap/common.rs` behind a call as the game made it.

| Workload | Queries | Previous | Production | Bevy, same contract | Bevy `BoundingCircle` | `select` | `packed` |
|---|---:|---:|---:|---:|---:|---:|---:|
| overlap | 1 | 1.803 ± 0.085 | 1.307 ± 0.068 | 1.323 ± 0.093 | 1.345 ± 0.060 | 1.292 ± 0.067 | 2.189 ± 0.097 |
| overlap | 32 | 1.400 ± 0.062 | 1.092 ± 0.025 | 1.068 ± 0.030 | 1.215 ± 0.023 | 1.104 ± 0.033 | 1.403 ± 0.064 |
| overlap | 4,096 | 1.442 ± 0.081 | 1.125 ± 0.044 | 1.123 ± 0.051 | 1.246 ± 0.066 | 1.149 ± 0.034 | 1.452 ± 0.060 |
| vertical | 1 | 1.362 ± 0.083 | 1.057 ± 0.038 | 1.098 ± 0.036 | 1.112 ± 0.052 | 1.085 ± 0.038 | 1.108 ± 0.029 |
| vertical | 32 | 1.190 ± 0.056 | 0.469 ± 0.020 | 0.466 ± 0.020 | 0.468 ± 0.022 | 0.465 ± 0.017 | 0.468 ± 0.020 |
| vertical | 4,096 | 2.019 ± 0.072 | 0.580 ± 0.043 | 0.576 ± 0.025 | 0.583 ± 0.040 | 0.570 ± 0.019 | 0.585 ± 0.025 |
| horizontal | 1 | 1.840 ± 0.120 | 1.279 ± 0.040 | 1.280 ± 0.033 | 1.340 ± 0.054 | 1.334 ± 0.041 | 2.226 ± 0.107 |
| horizontal | 32 | 1.406 ± 0.028 | 1.094 ± 0.035 | 1.079 ± 0.018 | 1.203 ± 0.025 | 1.107 ± 0.019 | 1.369 ± 0.042 |
| horizontal | 4,096 | 1.430 ± 0.062 | 1.148 ± 0.026 | 1.127 ± 0.025 | 1.248 ± 0.035 | 1.146 ± 0.032 | 1.419 ± 0.057 |
| touching | 1 | 1.253 ± 0.057 | 1.060 ± 0.049 | 1.051 ± 0.028 | 1.045 ± 0.032 | 1.058 ± 0.052 | 1.021 ± 0.063 |
| touching | 32 | 1.136 ± 0.045 | 0.635 ± 0.019 | 0.619 ± 0.011 | (disagrees) | 0.636 ± 0.015 | 0.826 ± 0.011 |
| touching | 4,096 | 1.483 ± 0.134 | 0.809 ± 0.018 | 0.818 ± 0.026 | (disagrees) | 0.814 ± 0.027 | 0.811 ± 0.026 |
| corner | 1 | 1.887 ± 0.053 | 1.348 ± 0.044 | 1.315 ± 0.013 | 1.353 ± 0.054 | 1.337 ± 0.034 | 2.236 ± 0.106 |
| corner | 32 | 1.474 ± 0.052 | 1.144 ± 0.011 | 1.124 ± 0.019 | 1.297 ± 0.019 | 1.187 ± 0.019 | 1.449 ± 0.018 |
| corner | 4,096 | 1.381 ± 0.045 | 1.105 ± 0.028 | 1.106 ± 0.025 | 1.201 ± 0.025 | 1.122 ± 0.015 | 1.414 ± 0.078 |
| degenerate | 1 | 1.809 ± 0.096 | 1.283 ± 0.051 | 1.271 ± 0.039 | 1.384 ± 0.056 | 1.256 ± 0.070 | 2.172 ± 0.094 |
| degenerate | 32 | 1.088 ± 0.022 | 0.578 ± 0.016 | 0.585 ± 0.018 | (disagrees) | 0.579 ± 0.006 | 0.806 ± 0.035 |
| degenerate | 4,096 | 1.949 ± 0.039 | 0.890 ± 0.024 | 0.890 ± 0.025 | (disagrees) | 0.908 ± 0.038 | 0.856 ± 0.042 |
| mixed | 1 | 1.830 ± 0.124 | 1.328 ± 0.052 | 1.338 ± 0.084 | 1.347 ± 0.020 | 1.333 ± 0.027 | 2.238 ± 0.215 |
| mixed | 32 | 1.064 ± 0.059 | 0.791 ± 0.034 | 0.803 ± 0.017 | (disagrees) | 0.844 ± 0.012 | 1.093 ± 0.058 |
| mixed | 4,096 | 1.048 ± 0.041 | 0.990 ± 0.032 | 0.991 ± 0.017 | (disagrees) | 0.978 ± 0.024 | 1.009 ± 0.022 |

WASM SIMD128 in Node 24.22.1, three.js `b529cbbda2`, PlayCanvas `9b2191916`, the same batch,
in the same quiet run. Wall-clock samples, 15 per row.

| Workload | Queries | Previous | Production | three.js `Box2` footprint | three.js `Capsule.intersectsBox` | PlayCanvas sphere at mid-height |
|---|---:|---:|---:|---:|---:|---:|
| overlap | 1 | 2.044 ± 0.069 | 1.901 ± 0.064 | 6.063 ± 0.352 | 8.311 ± 0.233 | 48.771 ± 1.272 |
| overlap | 32 | 1.564 ± 0.052 | 1.458 ± 0.064 | 6.059 ± 0.220 | 6.836 ± 0.366 | 61.801 ± 4.132 |
| overlap | 4,096 | 2.234 ± 0.099 | 2.488 ± 0.329 | 8.071 ± 0.200 | 9.093 ± 0.503 | 58.001 ± 3.046 |
| vertical | 1 | 1.306 ± 0.097 | 1.206 ± 0.115 | 2.379 ± 0.181 | 7.661 ± 1.728 | 2.175 ± 0.186 |
| vertical | 32 | 0.674 ± 0.021 | 0.709 ± 0.024 | 1.202 ± 0.053 | (disagrees) | 1.813 ± 0.142 |
| vertical | 4,096 | 0.773 ± 0.021 | 0.770 ± 0.089 | 1.371 ± 0.108 | (disagrees) | 1.681 ± 0.103 |
| horizontal | 1 | 2.159 ± 0.056 | 1.980 ± 0.056 | 6.070 ± 0.294 | 6.698 ± 0.331 | 53.124 ± 5.797 |
| horizontal | 32 | 1.622 ± 0.069 | 1.470 ± 0.082 | 5.748 ± 0.202 | 5.309 ± 0.198 | 56.173 ± 2.372 |
| horizontal | 4,096 | 2.322 ± 0.159 | 2.318 ± 0.350 | 11.060 ± 0.395 | 9.010 ± 0.664 | 55.390 ± 1.179 |
| touching | 1 | 1.268 ± 0.165 | 1.075 ± 0.059 | 1.690 ± 0.292 | (disagrees) | 2.035 ± 0.216 |
| touching | 32 | 1.229 ± 0.110 | 1.183 ± 0.089 | 4.272 ± 0.243 | (disagrees) | (disagrees) |
| touching | 4,096 | 1.577 ± 0.161 | 1.841 ± 0.114 | 4.474 ± 0.288 | (disagrees) | (disagrees) |
| corner | 1 | 1.998 ± 0.059 | 1.919 ± 0.070 | 6.218 ± 0.460 | 7.668 ± 0.473 | 50.164 ± 1.942 |
| corner | 32 | 1.582 ± 0.076 | 1.518 ± 0.049 | 5.572 ± 0.351 | (disagrees) | 64.643 ± 5.048 |
| corner | 4,096 | 3.254 ± 0.393 | 2.728 ± 0.401 | 16.804 ± 1.129 | (disagrees) | 72.680 ± 5.657 |
| degenerate | 1 | 2.175 ± 0.073 | 1.962 ± 0.074 | 6.075 ± 0.115 | 6.922 ± 0.318 | 48.543 ± 1.736 |
| degenerate | 32 | 0.901 ± 0.025 | 0.931 ± 0.038 | 3.406 ± 0.173 | (disagrees) | (disagrees) |
| degenerate | 4,096 | 1.893 ± 0.169 | 1.080 ± 0.059 | 5.100 ± 0.190 | (disagrees) | (disagrees) |
| mixed | 1 | 1.968 ± 0.084 | 1.941 ± 0.087 | 5.917 ± 0.347 | (disagrees) | 48.964 ± 1.480 |
| mixed | 32 | 1.268 ± 0.147 | 1.235 ± 0.066 | 4.449 ± 0.098 | (disagrees) | (disagrees) |
| mixed | 4,096 | 1.804 ± 0.147 | 2.093 ± 0.136 | 13.139 ± 0.829 | (disagrees) | (disagrees) |

### Reproduce

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF2
[package]
name = "cylinder-overlap-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/cylinder_overlap/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "cylinder_overlap"
path = "$PWD/bench/src/bin/cylinder_overlap.rs"
[dependencies]
integra-kernel = { path = "$PWD/crates/kernel" }
integra-spatial = { path = "$PWD/crates/spatial" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
bevy_shape = "=0.20.1"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
EOF2
cargo run --manifest-path "$arena/Cargo.toml" --bin cylinder_overlap -- --verify
cargo run --manifest-path "$arena/Cargo.toml" --bin cylinder_overlap
RUSTFLAGS="-C target-feature=+simd128" \
  cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
CYLINDER_ENGINES=previous,production \
  node bench/js/cylinder_overlap.mjs "$arena/target/wasm32-unknown-unknown/debug/cylinder_overlap_arena.wasm"
```
