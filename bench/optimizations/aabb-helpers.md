# AABB helpers

Write-up of `Aabb::overlaps`, `closest_point` and `contains_xz`, with its native SSE2 follow-up.

## AABB overlap, closest point and horizontal containment (clam-fe8m)

`Aabb::overlaps` is called for BVH leaves and physics narrow-phase rejection.
`closest_point` serves distance and targeting queries. `contains_xz` checks
ground regions in movement, quests and water lookup.

Bevy's padded vector layout supports two packed comparisons for overlap. Bullet's
[AABB helpers](https://github.com/bulletphysics/bullet3/blob/master/src/LinearMath/btAabbUtil2.h)
use separations on individual axes for float boxes and combine comparison masks
for quantized boxes. The Integra bench tried the old short-circuit order inline,
an eager boolean reduction, and explicit SIMD with the existing six-float
layout. Native uses the inlined short-circuit order. WASM SIMD loads the two
endpoints in overlapping four-float windows, shuffles the high endpoint into
XYZ order and intersects the masks for the two strict comparisons.

The native closest-point and horizontal containment paths inline the original
expressions across crate boundaries. WASM closest point uses
[pseudo min and max](https://webassembly.github.io/spec/core/exec/numerics.html#op-fpmin)
with an unordered mask to retain the scalar clamp's NaN handling. The chosen
operand on equal inputs is the box endpoint, including signed zero. The
horizontal test keeps inclusive XZ bounds and ignores Y.

The benchmark checks results before timing, using 200,000 raw-bit queries and
1,000 combinations of exceptional coordinates against the previous code on
each target. Boolean outputs agree exactly. Closest-point outputs agree bit for
bit for non-NaNs, including zeros, subnormals, infinities and unordered bounds.
NaN payloads are unspecified. All peers agree on the finite timing fixtures.

The native peer uses Bevy's `Vec3A` AABB arithmetic with strict comparisons and
a `Vec2` projection for XZ containment. The web peers use three.js `Box3` and
PlayCanvas `BoundingBox`. Their overlap ports exclude touching faces, and their
containment ports skip altitude. Box preparation and allocation are outside
timing. Every runner writes one result per query.

Medians in ns/query on the Core Ultra 9 275HX, Rust 1.100.0 in optimized dev and
Node 24.22.1, with 11 interleaved samples of about 12 ms each. Native uses thread
CPU time. V8 uses wall time to avoid the thread CPU clock's coarse steps on this
host. The previous column uses the frozen out-of-line kernels. The arena also
covers exclusively overlapping, separated and touching fixtures at each size.

| Mixed workload | Queries | Native previous | Native current | Bevy | WASM previous | WASM current | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Overlap | 1 | 1.076 | 0.904 | 1.002 | 1.143 | 1.146 | 5.588 | 14.946 |
| Overlap | 32 | 1.218 | 0.752 | 0.505 | 0.941 | 0.770 | 7.186 | 16.877 |
| Overlap | 4,096 | 1.492 | 1.133 | 0.864 | 1.449 | 0.829 | 14.075 | 26.228 |
| Closest point | 1 | 2.315 | 2.033 | 0.922 | 5.801 | 1.984 | 8.520 | 8.320 |
| Closest point | 32 | 1.719 | 1.181 | 0.348 | 5.312 | 1.374 | 9.342 | 9.547 |
| Closest point | 4,096 | 1.768 | 1.213 | 0.635 | 10.880 | 1.629 | 22.455 | 21.150 |
| Horizontal containment | 1 | 1.754 | 1.624 | 1.210 | 2.878 | 1.597 | 6.565 | 6.736 |
| Horizontal containment | 32 | 1.197 | 0.576 | 0.555 | 1.776 | 1.247 | 6.937 | 7.429 |
| Horizontal containment | 4,096 | 1.373 | 0.649 | 0.800 | 1.995 | 1.107 | 10.061 | 10.011 |

WASM leads both peers on all 36 rows. Mixed single-query overlap is within the
previous kernel's sample variation. On native, the padded Bevy layout leads on
11/12 overlap rows and all closest-point rows. Horizontal containment leads on
six native rows and is within combined MADs on two 32-query rows. The native
single separated query regresses from 1.261 to 1.543 ns for horizontal
containment. A repeat measures 1.049 to 1.440 ns on that row and preserves the
batch gain. The inlined test is used for the batch and WASM gains.

In native screening, eager overlap won the mixed 4,096-query batch by 0.066 ns
(1.131 versus 1.197), then lost the mixed 32-query batch (1.065 versus 0.887).
The explicit six-float SSE2 path took 2.685 ns/query on mixed/4,096. In WASM,
inlined scalar overlap took 1.616 ns on that fixture, eager overlap took 1.291 ns,
and explicit SIMD took 0.826 ns. Inlining the scalar WASM clamp alone took
11.069 ns on mixed/4,096 versus 1.471 ns for pseudo min/max with NaN masks.
Eager horizontal containment did not consistently improve on the inlined test.

Run from `integra/`. Use the standalone crate to build only the dependencies of
these kernels.

```bash
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "aabb-arena"
version = "0.0.0"
edition = "2024"
[dependencies]
integra-kernel = { path = "$PWD/crates/kernel" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
[lib]
path = "$PWD/bench/src/bin/aabb_helpers/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "aabb_helpers"
path = "$PWD/bench/src/bin/aabb_helpers.rs"
EOF
SAMPLE_MS=12 cargo run --manifest-path "$arena/Cargo.toml" --bin aabb_helpers
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
SAMPLE_MS=12 node bench/js/aabb_helpers.mjs "$arena/target/wasm32-unknown-unknown/debug/aabb_arena.wasm"
```

### Native SSE2 follow-up

Bevy's [AABB implementation](https://github.com/bevyengine/bevy/blob/7ea4827e16d5d50d48e22d9a249c554ad073f38a/crates/bevy_shape/src/bounding/bounded3d/mod.rs)
packs endpoints into 16-byte vectors. Its overlap reduces two packed comparisons.
Its closest point uses two packed min/max operations. The native Integra port
uses the same operations, loaded from its existing 24-byte box. It combines
separating and unordered lanes for strict overlap. The clamp corrects NaN
endpoints in a cold path to retain the scalar result. Inlining the result
conversion keeps the clamp in registers across the crate boundary.

DirectXMath's [box implementation](https://github.com/microsoft/DirectXMath/blob/main/Inc/DirectXCollision.inl)
reconstructs endpoints from a centre and extent. For example, computing a
binary32 centre and extent from the interval `[1, 1e20]` reconstructs the
lower endpoint as zero, so this representation cannot preserve the strict
endpoint comparisons on the full input domain.

In screening, the explicit unaligned load intrinsics emitted pointer checks
in optimized dev. Replacing them with fixed-size array views cut mixed
overlap/4,096 from 2.046 ns to 0.948 ns in the branchless SSE2 variant. The
hybrid with a scalar X rejection took 1.105 ns, and the padded port took
0.929 ns on the same fixture. Padding alone did not close the small-clamp
gap. The padded port with the NaN check took 0.570 ns on mixed clamp/32
against raw Bevy's 0.351 ns. The six-float box stays in use. Eager containment,
comparing both lower bounds first, and explicit packed XZ comparisons each
lost on some batch workloads.

The native arena now includes raw Bevy and a checked clamp using the same
unordered-endpoint test. On finite inputs all implementations agree before
timing. The production port again matched the 201,000 verification queries
against the scalar kernel. These are medians in ns/query from the 12 ms sample
run. Each displayed case has 11 interleaved samples.

| Mixed workload | Queries | Integra | Bevy | Bevy with NaN check |
|---|---:|---:|---:|---:|
| Overlap | 1 | 1.267 | 1.100 | — |
| Overlap | 32 | 0.604 | 0.556 | — |
| Overlap | 4,096 | 0.961 | 0.958 | — |
| Closest point | 1 | 1.181 | 0.714 | 1.266 |
| Closest point | 32 | 0.574 | 0.334 | 0.544 |
| Closest point | 4,096 | 0.933 | 0.769 | 0.831 |
| Horizontal containment | 1 | 1.332 | 1.133 | — |
| Horizontal containment | 32 | 0.516 | 0.552 | — |
| Horizontal containment | 4,096 | 0.700 | 0.795 | — |

Using the sum of the two sample MADs as a noise band, overlap was within
the band on eight rows and behind on four. A separate 15 ms sample run put
nine rows within the band and three behind. Both runs leave the mixed batch
differences within noise. Bevy's raw clamp led all 12 rows in both runs.
Checked Bevy led six rows beyond the noise band in the first run and eight
in the repeat. Containment led on all eight batch rows in both runs. The
four single-query containment rows trailed beyond the band in the first
run and fell within it in the repeat.

## Call sites and the current native gap (rug-pzd4, 2026-11-24)

**Still below the bar; the kernels are unchanged.** Re-run on the current tree under the quiet
lane, native results are worse than *Native SSE2 follow-up* recorded:

- **Overlap.** Bevy's strict packed comparison leads all 12 rows, by 0.01–0.05 ns. Eight of
  them lead beyond the sum of the two MADs.
- **Closest point.** Raw Bevy leads all 12 rows, by 0.15–0.45 ns. Bevy with the same
  unordered-endpoint check leads the eight batch rows beyond the MADs. The four single queries
  are within noise; integra leads touching/1.
- **Horizontal containment.** Integra leads the eight batch rows. Bevy leads all four single
  queries beyond the MADs (0.870–0.903 vs 1.012–1.026 ns). That settles the single-query
  results left open above.

In WASM, integra leads three.js and PlayCanvas on all 36 rows, by 3.0–39×.

**Where the gap comes from.** The gap is the data layout, not the arithmetic. Integra's `Aabb` is
six packed f32s (24 bytes, 4-byte aligned). Bevy's `Aabb3d` is two `Vec3A`s (32 bytes, 16-byte
aligned), and the bench gives each side its own type, built outside timing. SSE2's legacy
encodings fold only aligned 16-byte memory operands, so:

- each integra overlap needs four unaligned loads and two shuffles (the overlapping windows
  above), where Bevy has two aligned loads folded into its two compares;
- integra's point is a 12-byte `Vec3`, loaded with `movq`, `movss` and `movlhps` and stored as
  two pieces, where Bevy's padded `Vec3A` takes one load and one store. The NaN-endpoint guard
  adds a compare, a mask and a predicted branch;
- for containment, LLVM vectorizes integra's four scalar comparisons across four queries in a
  batch loop, which is why integra leads the batch rows. A single query runs the four compares
  and three ANDs, where Bevy's `Vec2` comparisons fuse into one packed compare after four
  shuffles.

None of these costs can be removed at the 24-byte layout without a wider load past the box,
which is not safe at the end of an allocation. Moving the in-place shuffle to the other operand
(`pslldq` instead of `shufps`) costs the same. A packed containment with two overlapping loads
and two `shufps` comes to about the same instruction count as the scalar form and would lose
the cross-query vectorization. It was counted from the instruction sequences, not timed.

**Call sites.** `overlaps` has 66 uses. Among them are the physics scans
(`crates/physics/src/lib.rs` 82, 602 and 771): one query region against each solid, inside
`any` or `filter`, with an exact `holds` test after the box test. Each box sits inside its
`Hull` struct, so the boxes are not contiguous, and a batch-shaped API (one region, many boxes)
would need a separate bounds array that physics keeps in step. `HullIndex::overlapping` already
answers the indexed form four boxes at a time with SoA packets (`Bounds4::overlapping` in
`crates/spatial/src/slabs.rs`). Moving those scans onto an index is a physics change outside this
slice. `closest_point` (18 uses: targeting, strikes, reach, village marks) and `contains_xz`
(6 uses: training quests, ponds) are single queries, one box and one point, so the losing
single-query rows are the ones those callers see. What would close the row is a padded or SoA
box layout that the call sites store, compared against Bevy on the same layout.

2026-11-24, Core Ultra 9 275HX, Rust 1.100.0, the dev-profile arena above, `SAMPLE_MS=12`,
11 interleaved samples. Native ran under `quiet --pin 2` on cores 4 and 5. Before it started,
1.6 of 16 cores were busy (load 1.5), and the rest of the machine kept 1.3 cores busy while it
ran. Medians ± MAD in ns/query; *current* is production.

| Operation | Case | Queries | Previous | Current | Bevy | Bevy with NaN check |
|---|---|---:|---:|---:|---:|---:|
| Overlap | hit | 1 | 1.533 ± 0.020 | 0.879 ± 0.007 | 0.867 ± 0.012 | — |
| Overlap | hit | 32 | 1.243 ± 0.008 | 0.439 ± 0.004 | 0.412 ± 0.005 | — |
| Overlap | hit | 4,096 | 1.175 ± 0.018 | 0.846 ± 0.016 | 0.809 ± 0.007 | — |
| Overlap | separated | 1 | 1.389 ± 0.016 | 0.893 ± 0.005 | 0.874 ± 0.006 | — |
| Overlap | separated | 32 | 1.150 ± 0.010 | 0.438 ± 0.003 | 0.413 ± 0.004 | — |
| Overlap | separated | 4,096 | 1.667 ± 0.101 | 0.865 ± 0.023 | 0.814 ± 0.019 | — |
| Overlap | touching | 1 | 1.541 ± 0.018 | 0.896 ± 0.013 | 0.884 ± 0.024 | — |
| Overlap | touching | 32 | 1.139 ± 0.016 | 0.450 ± 0.009 | 0.432 ± 0.012 | — |
| Overlap | touching | 4,096 | 1.748 ± 0.235 | 0.860 ± 0.007 | 0.832 ± 0.019 | — |
| Overlap | mixed | 1 | 0.992 ± 0.017 | 0.906 ± 0.008 | 0.878 ± 0.008 | — |
| Overlap | mixed | 32 | 1.038 ± 0.016 | 0.447 ± 0.004 | 0.426 ± 0.004 | — |
| Overlap | mixed | 4,096 | 1.540 ± 0.101 | 0.884 ± 0.037 | 0.843 ± 0.020 | — |
| Closest point | hit | 1 | 1.897 ± 0.117 | 1.031 ± 0.024 | 0.618 ± 0.008 | 1.008 ± 0.010 |
| Closest point | hit | 32 | 1.451 ± 0.024 | 0.478 ± 0.012 | 0.256 ± 0.005 | 0.437 ± 0.021 |
| Closest point | hit | 4,096 | 1.483 ± 0.031 | 0.837 ± 0.022 | 0.691 ± 0.016 | 0.731 ± 0.024 |
| Closest point | separated | 1 | 1.907 ± 0.101 | 1.061 ± 0.033 | 0.614 ± 0.017 | 1.035 ± 0.021 |
| Closest point | separated | 32 | 1.433 ± 0.029 | 0.456 ± 0.006 | 0.255 ± 0.004 | 0.422 ± 0.008 |
| Closest point | separated | 4,096 | 1.493 ± 0.031 | 0.861 ± 0.013 | 0.703 ± 0.014 | 0.728 ± 0.011 |
| Closest point | touching | 1 | 1.830 ± 0.019 | 1.031 ± 0.025 | 0.616 ± 0.008 | 1.052 ± 0.042 |
| Closest point | touching | 32 | 1.431 ± 0.022 | 0.460 ± 0.009 | 0.259 ± 0.005 | 0.422 ± 0.006 |
| Closest point | touching | 4,096 | 1.463 ± 0.032 | 0.847 ± 0.014 | 0.697 ± 0.007 | 0.736 ± 0.031 |
| Closest point | mixed | 1 | 1.798 ± 0.021 | 1.007 ± 0.006 | 0.597 ± 0.006 | 0.999 ± 0.006 |
| Closest point | mixed | 32 | 1.419 ± 0.026 | 0.456 ± 0.010 | 0.251 ± 0.004 | 0.425 ± 0.013 |
| Closest point | mixed | 4,096 | 1.443 ± 0.024 | 0.856 ± 0.030 | 0.697 ± 0.021 | 0.718 ± 0.011 |
| Horizontal containment | hit | 1 | 1.230 ± 0.028 | 1.026 ± 0.024 | 0.870 ± 0.004 | — |
| Horizontal containment | hit | 32 | 0.951 ± 0.015 | 0.455 ± 0.004 | 0.522 ± 0.010 | — |
| Horizontal containment | hit | 4,096 | 1.021 ± 0.017 | 0.610 ± 0.010 | 0.640 ± 0.012 | — |
| Horizontal containment | separated | 1 | 0.979 ± 0.019 | 1.016 ± 0.012 | 0.890 ± 0.020 | — |
| Horizontal containment | separated | 32 | 1.080 ± 0.029 | 0.456 ± 0.004 | 0.517 ± 0.008 | — |
| Horizontal containment | separated | 4,096 | 1.296 ± 0.119 | 0.612 ± 0.011 | 0.684 ± 0.027 | — |
| Horizontal containment | touching | 1 | 1.205 ± 0.018 | 1.024 ± 0.011 | 0.875 ± 0.015 | — |
| Horizontal containment | touching | 32 | 0.928 ± 0.006 | 0.448 ± 0.003 | 0.502 ± 0.003 | — |
| Horizontal containment | touching | 4,096 | 1.032 ± 0.016 | 0.619 ± 0.011 | 0.651 ± 0.008 | — |
| Horizontal containment | mixed | 1 | 1.216 ± 0.015 | 1.012 ± 0.016 | 0.903 ± 0.017 | — |
| Horizontal containment | mixed | 32 | 0.915 ± 0.005 | 0.456 ± 0.008 | 0.514 ± 0.011 | — |
| Horizontal containment | mixed | 4,096 | 1.118 ± 0.043 | 0.626 ± 0.019 | 0.682 ± 0.029 | — |

WASM SIMD128 in Node 24.22.1, under `quiet --pin 2` on cores 3 and 7. Before it started, 3.8 of
16 cores were busy (load 26.4), and the rest of the machine kept 6.8 cores busy while it ran.

| Operation | Case | Queries | Previous | Current | three.js | PlayCanvas |
|---|---|---:|---:|---:|---:|---:|
| Overlap | hit | 1 | 1.753 ± 0.103 | 1.072 ± 0.033 | 7.708 ± 0.588 | 22.143 ± 1.787 |
| Overlap | hit | 32 | 1.372 ± 0.026 | 0.613 ± 0.007 | 8.633 ± 0.549 | 18.606 ± 0.631 |
| Overlap | hit | 4,096 | 1.318 ± 0.044 | 0.839 ± 0.025 | 11.983 ± 0.892 | 27.851 ± 1.640 |
| Overlap | separated | 1 | 1.538 ± 0.059 | 1.165 ± 0.062 | 7.819 ± 0.408 | 16.383 ± 0.376 |
| Overlap | separated | 32 | 1.147 ± 0.022 | 0.611 ± 0.029 | 6.512 ± 0.336 | 15.404 ± 0.471 |
| Overlap | separated | 4,096 | 1.942 ± 0.192 | 0.734 ± 0.027 | 15.657 ± 1.116 | 28.926 ± 1.454 |
| Overlap | touching | 1 | 1.679 ± 0.014 | 1.132 ± 0.054 | 7.700 ± 0.149 | 15.953 ± 0.541 |
| Overlap | touching | 32 | 1.141 ± 0.035 | 0.619 ± 0.030 | 6.644 ± 0.260 | 15.983 ± 0.660 |
| Overlap | touching | 4,096 | 2.231 ± 0.422 | 0.730 ± 0.026 | 15.980 ± 0.838 | 27.967 ± 1.038 |
| Overlap | mixed | 1 | 1.067 ± 0.075 | 1.163 ± 0.041 | 5.345 ± 0.268 | 15.009 ± 0.485 |
| Overlap | mixed | 32 | 0.936 ± 0.047 | 0.656 ± 0.027 | 6.917 ± 0.216 | 15.660 ± 0.631 |
| Overlap | mixed | 4,096 | 1.306 ± 0.137 | 0.745 ± 0.019 | 15.374 ± 1.553 | 28.563 ± 2.505 |
| Closest point | hit | 1 | 5.633 ± 0.083 | 1.333 ± 0.025 | 8.415 ± 0.219 | 12.063 ± 1.168 |
| Closest point | hit | 32 | 5.283 ± 0.161 | 0.834 ± 0.028 | 8.527 ± 0.269 | 8.024 ± 0.263 |
| Closest point | hit | 4,096 | 8.380 ± 0.365 | 0.903 ± 0.057 | 12.985 ± 0.267 | 14.608 ± 1.438 |
| Closest point | separated | 1 | 5.916 ± 0.103 | 1.312 ± 0.014 | 8.686 ± 0.200 | 7.803 ± 0.237 |
| Closest point | separated | 32 | 5.169 ± 0.088 | 0.884 ± 0.035 | 8.833 ± 0.215 | 8.093 ± 0.286 |
| Closest point | separated | 4,096 | 12.581 ± 0.645 | 1.031 ± 0.113 | 20.931 ± 1.781 | 21.122 ± 0.595 |
| Closest point | touching | 1 | 5.796 ± 0.114 | 1.294 ± 0.060 | 8.083 ± 0.072 | 7.893 ± 0.597 |
| Closest point | touching | 32 | 5.189 ± 0.071 | 0.854 ± 0.054 | 8.522 ± 0.308 | 7.987 ± 0.172 |
| Closest point | touching | 4,096 | 12.509 ± 0.223 | 0.908 ± 0.057 | 21.285 ± 1.267 | 22.164 ± 0.436 |
| Closest point | mixed | 1 | 6.103 ± 0.125 | 1.385 ± 0.109 | 8.629 ± 0.478 | 8.156 ± 0.770 |
| Closest point | mixed | 32 | 5.391 ± 0.172 | 0.955 ± 0.064 | 9.795 ± 0.610 | 8.206 ± 0.259 |
| Closest point | mixed | 4,096 | 11.899 ± 0.964 | 1.027 ± 0.098 | 20.145 ± 1.489 | 20.811 ± 1.157 |
| Horizontal containment | hit | 1 | 2.470 ± 0.218 | 1.475 ± 0.067 | 5.900 ± 0.309 | 5.795 ± 0.186 |
| Horizontal containment | hit | 32 | 1.774 ± 0.066 | 1.039 ± 0.084 | 5.909 ± 0.109 | 5.634 ± 0.197 |
| Horizontal containment | hit | 4,096 | 1.614 ± 0.073 | 1.042 ± 0.063 | 7.188 ± 0.372 | 9.640 ± 0.179 |
| Horizontal containment | separated | 1 | 2.265 ± 0.145 | 1.512 ± 0.038 | 5.105 ± 0.204 | 5.229 ± 0.216 |
| Horizontal containment | separated | 32 | 1.834 ± 0.109 | 1.141 ± 0.069 | 6.474 ± 0.160 | 6.696 ± 0.337 |
| Horizontal containment | separated | 4,096 | 2.576 ± 0.161 | 1.370 ± 0.093 | 17.891 ± 2.105 | 19.672 ± 2.316 |
| Horizontal containment | touching | 1 | 3.037 ± 0.458 | 2.272 ± 0.350 | 7.554 ± 0.730 | 6.907 ± 0.719 |
| Horizontal containment | touching | 32 | 2.088 ± 0.138 | 1.206 ± 0.124 | 6.791 ± 0.660 | 6.920 ± 0.861 |
| Horizontal containment | touching | 4,096 | 1.825 ± 0.061 | 1.200 ± 0.060 | 8.443 ± 0.964 | 10.118 ± 1.892 |
| Horizontal containment | mixed | 1 | 2.448 ± 0.129 | 1.553 ± 0.100 | 5.845 ± 0.337 | 6.009 ± 0.232 |
| Horizontal containment | mixed | 32 | 1.553 ± 0.058 | 0.958 ± 0.038 | 6.007 ± 0.168 | 5.884 ± 0.110 |
| Horizontal containment | mixed | 4,096 | 1.902 ± 0.079 | 1.009 ± 0.039 | 9.287 ± 1.131 | 9.129 ± 0.570 |

## Bevy's layout transplanted, the bulk cost and the floor at 24 bytes (sub-medal-yvnz, 2026-11-25)

*Below the bar* held the native rows to Bevy's aligned `Vec3A` boxes: overlap trailing all 12
rows by 0.01–0.05 ns, closest point trailing raw Bevy everywhere and checked Bevy on the batches,
containment trailing the four single queries. This pass transplants Bevy's layout into integra
(`bench/src/bin/aabb_helpers/layout.rs`, engine `bevy_layout`: each endpoint in 16 aligned bytes,
the box 32 bytes aligned to 16, integra's contract on top), measures what the bigger box costs
where boxes sit in bulk, and counts what the shipped 24-byte box can reach. **Verdict: a trade-off.
No single layout and kernel form leads every row and every bulk scene; the layout is not landed.**
WASM containment moves to one packed compare (production, below): 30–45% faster there, same
answers.

### What each side runs (instructions per query in the bench's loop, from the dev arena binary)

| Kernel | Integra, 24-byte box | Bevy (`Vec3A` box) | Integra on Bevy's layout |
|---|---|---|---|
| Overlap | 4 `movups`, 2 `shufps`, 2 `cmpnltps`, `orps`, `movmskps`, test: 18 with store and loop | 2 `movaps`, 2 `cmpltps` with folded loads, `andps`, `movmskps`, `not`, test: 15 | 2 `movaps`, 2 folded `cmpnltps`, `orps`, `movmskps`, test: 14 |
| Closest point (NaN guard) | box 2 `movups` + `shufps`, point `movsd`/`movss`/`movlhps`, `maxps`, `minps`, unordered test and branch, 3-part store: 21 | checked: one aligned point load, the same guard: 18; raw: `movaps`, folded `maxps`/`minps`, store: 6 (+loop, unrolled twice) | box 2 aligned loads, point (x, y, z, z) in two, guard: 19 |
| Containment, one query | the scalar test's remainder after LLVM's vectorized loop and its dispatch: 19 + 6 | four shuffles into one `cmpnleps`: 15 | the same packed compare: 16 (on the 24-byte box: 17) |

Why the 24-byte box cannot match Bevy's overlap (SSE2, the x86-64 baseline the engine builds for):
legacy SSE folds only 16-byte-aligned memory operands, and a 24-byte box aligned to 4 has none, so
every operand needs its own load; six floats in 16-byte windows inside the box need two windows
(offsets 0 and 8) per box, four loads. The minimum sits in lanes 0–2 of the offset-0 window and the
maximum in lanes 1–3 of the offset-8 window (a window putting it in lanes 0–2 starts at byte 12 and
reads four bytes past the box); each of the two comparisons, one box's minimum against the other's
maximum, therefore needs one lane move, and no single move serves both (the six lanes of the two
comparisons do not fit one register). Four loads, two shuffles, two compares, one combine, one
mask and one test: the shipped kernel, instruction for instruction. **At this layout the overlap
is at its floor; Bevy's lead is the 8 extra bytes per box.** Closest point likewise: the maximum's
lane move, and a 12-byte point that only `movsd` + `movss` + a merge load without reading past it,
against Bevy's one aligned load (a Bevy caller holding a `Vec3`, e.g. `Transform::translation`, pays
the same three to convert). The NaN guard (an unordered endpoint bounds nothing, as `f32::max`
treats it; held bit for bit since clam-fe8m and asserted by the bench's 201,000 exceptional
queries) costs checked Bevy the same five instructions; raw Bevy drops it: box min
(NaN, 0, 0), max (1, 1, 1), point (0.5, 0.5, 0.5) clamps to (0.5, 0.5, 0.5) in integra and to
(1, 0.5, 0.5) in raw Bevy (`maxps` returns the NaN endpoint, `minps` then the maximum).

### Kernels, natively

Core Ultra 9 275HX, Rust 1.100.0, the dev-profile arena above, `SAMPLE_MS=12`, 11 interleaved
samples, thread CPU time, under `quiet --pin 2`. Three runs; the code moved between them (the
layout prototype grew), and so did loop placement: Bevy's own overlap/32 read 0.420, 0.512 and
0.444–0.481 in the three. The figures below are the last run (cores 9 and 11, 3.6 of 16 cores busy
before, 4.1 elsewhere while it ran), medians ± MAD in ns per query:

| Operation | Case | Queries | Current | Bevy | Bevy checked | Bevy's layout | Packed |
|---|---|---:|---:|---:|---:|---:|---:|
| Overlap | hit | 1 | 0.934 ± 0.042 | 1.079 ± 0.027 | — | 1.026 ± 0.019 | — |
| Overlap | hit | 32 | 0.480 ± 0.033 | 0.444 ± 0.029 | — | 0.420 ± 0.020 | — |
| Overlap | hit | 4,096 | 0.921 ± 0.012 | 0.851 ± 0.039 | — | 0.824 ± 0.040 | — |
| Overlap | mixed | 1 | 1.019 ± 0.093 | 1.084 ± 0.028 | — | 1.051 ± 0.034 | — |
| Overlap | mixed | 32 | 0.517 ± 0.012 | 0.467 ± 0.017 | — | 0.467 ± 0.010 | — |
| Overlap | mixed | 4,096 | 0.959 ± 0.048 | 0.883 ± 0.022 | — | 0.829 ± 0.014 | — |
| Closest point | hit | 1 | 1.003 ± 0.055 | 0.687 ± 0.026 | 0.885 ± 0.044 | 0.992 ± 0.106 | — |
| Closest point | hit | 32 | 0.582 ± 0.038 | 0.285 ± 0.009 | 0.480 ± 0.011 | 0.473 ± 0.048 | — |
| Closest point | hit | 4,096 | 0.905 ± 0.025 | 0.668 ± 0.020 | 0.723 ± 0.017 | 0.751 ± 0.019 | — |
| Closest point | mixed | 1 | 0.998 ± 0.035 | 0.659 ± 0.056 | 0.854 ± 0.035 | 0.852 ± 0.029 | — |
| Closest point | mixed | 32 | 0.583 ± 0.018 | 0.283 ± 0.011 | 0.473 ± 0.017 | 0.472 ± 0.013 | — |
| Closest point | mixed | 4,096 | 0.833 ± 0.017 | 0.667 ± 0.004 | 0.712 ± 0.019 | 0.712 ± 0.009 | — |
| Containment | hit | 1 | 1.031 ± 0.018 | 1.003 ± 0.018 | — | 0.997 ± 0.013 | 1.036 ± 0.025 |
| Containment | hit | 32 | 0.450 ± 0.007 | 0.460 ± 0.011 | — | 0.431 ± 0.014 | 0.425 ± 0.010 |
| Containment | hit | 4,096 | 0.621 ± 0.010 | 0.686 ± 0.018 | — | 0.787 ± 0.017 | 0.784 ± 0.026 |
| Containment | mixed | 1 | 1.149 ± 0.065 | 1.074 ± 0.032 | — | 1.034 ± 0.018 | 1.064 ± 0.047 |
| Containment | mixed | 32 | 0.460 ± 0.006 | 0.470 ± 0.021 | — | 0.443 ± 0.013 | 0.427 ± 0.016 |
| Containment | mixed | 4,096 | 0.615 ± 0.012 | 0.688 ± 0.023 | — | 0.850 ± 0.040 | 0.805 ± 0.018 |

(The separated and touching cases follow the same pattern in all three runs.) Across the runs:

- **Overlap.** Bevy's layout leads Bevy on 10 of 12 rows in each run and ties the rest inside the
  MADs (one instruction fewer: `cmpnltps` + `orps` needs no `not`). The shipped kernel trails Bevy
  on the batch rows in every run, by 0.02–0.08 ns, and on single queries in the first two.
- **Closest point.** With the point loaded as (x, y, z, z) (asking for a zero fourth lane cost the
  first prototype a 16-byte load and two shuffles: 0.632–0.653 at 32), Bevy's layout ties or leads
  checked Bevy on every batch row (32: 0.414–0.440 against 0.420–0.436 in run two; 0.453–0.473
  against 0.439–0.480 in run three; 4,096: 0.698–0.710 against 0.726–0.757, then 0.712–0.758 against
  0.712–0.741) and single queries sit within the MADs. Raw Bevy leads every row by skipping the guard.
- **Containment.** No form leads all twelve: the scalar test leads every 4,096 row (0.60–0.64 against
  Bevy's 0.65–0.69) because LLVM vectorizes it across four queries, and pays the vectorized loop's
  dispatch and a scalar remainder on one query; the packed compare (Bevy's compiled shape) ties Bevy
  on one query and leads at 32 but takes 0.77–0.85 at 4,096 on either layout, with no more
  instructions than Bevy's (the cause of that gap, which a padded layout shares, was not traced;
  split loads are ruled out by the padded case). The scalar test's single-query deficit is the
  dispatch, not the box.

### What the 32-byte box costs in bulk

Bevy's layout transplanted into the kernel, spatial and physics crates (scratch copies under other
package names, so one binary holds both: `Aabb` with explicit padding fields, `Hull` growing from
124 to 144 bytes, the overlap and clamp kernels on aligned loads, the one-box node test without its
lane shuffle), timed interleaved against the shipped crates on the `ray_box` scenes (random
1 × 4 × 1 m boxes, 4,096 lines). Release, thin LTO, thread CPU time, 21 samples; ns per hull built,
per line, per query:

| Work | Hulls | Shipped (24 B) | Bevy's layout (32 B) | Ratio |
|---|---:|---:|---:|---:|
| `HullIndex::new` | 1,024 | 210.477 ± 5.209 | 224.344 ± 5.574 | 1.066 |
| `HullIndex::new` | 8,192 | 289.520 ± 16.584 | 305.459 ± 20.246 | 1.055 |
| `clear`, long lines | 1,024 | 241.778 ± 3.854 | 238.184 ± 3.593 | 0.985 |
| `clear`, short lines | 1,024 | 52.507 ± 2.079 | 53.474 ± 2.150 | 1.018 |
| `clear`, axis lines | 1,024 | 73.899 ± 4.378 | 73.239 ± 3.132 | 0.991 |
| `clear`, long lines | 8,192 | 290.570 ± 6.109 | 291.186 ± 7.748 | 1.002 |
| `clear`, short lines | 8,192 | 98.441 ± 1.968 | 97.398 ± 2.782 | 0.989 |
| `clear`, axis lines | 8,192 | 131.162 ± 3.193 | 137.263 ± 3.395 | 1.047 |
| `HullIndex::overlapping`, 4 m boxes | 1,024 | 40.922 ± 0.522 | 40.180 ± 1.338 | 0.982 |
| `HullIndex::overlapping`, 4 m boxes | 8,192 | 105.427 ± 5.039 | 105.992 ± 2.845 | 1.005 |
| `physics::embedded`, every solid | 1,024 | 500.761 ± 21.388 | 393.030 ± 8.148 | 0.785 |
| `physics::embedded`, every solid | 8,192 | 4,811.814 ± 91.595 | 4,144.728 ± 75.651 | 0.861 |
| `physics::segment_clear`, every solid | 1,024 | 1,870.285 ± 54.451 | 1,754.242 ± 98.784 | 0.938 |
| `physics::segment_clear`, every solid | 8,192 | 4,606.060 ± 77.268 | 4,097.068 ± 92.069 | 0.889 |

(`quiet --pin 2` on cores 9 and 10, 3.7 cores busy before and 5.2 elsewhere while it ran; an earlier
uncalm run gave the same signs: build 1.085 and 1.086, embedded 0.770 and 0.822.) The linear physics
scans, which run the overlap test once per solid, gain 6–21%; building the index loses 5.5–6.6% (it
moves 144-byte hulls where it moved 124); `clear` moves −1.5% to +4.7%, mostly inside the MADs (its
leaves read a hull's box at byte 0 and its cut count at byte 128, a different line in every hull
of the padded layout). The mechanisms scenes were not built twice: the game crates would need the
layout's 340 struct literals across 138 files rewritten to measure it.

### The Pareto set, and why the layout is not landed

| Form | Box | Overlap vs Bevy | Closest point vs checked Bevy | Containment vs Bevy | Index build | Physics scans |
|---|---:|---|---|---|---:|---:|
| Shipped (24-byte box, scalar containment) | 24 B | trails 0.02–0.08 ns on batches (4 instructions over) | trails batches (3 over) | leads batches, trails one query (dispatch) | 1.00 | 1.00 |
| Bevy's layout, integra's kernels | 32 B | leads or ties (1 under) | ties or leads | as the packed form | 1.055–1.066 | 0.785–0.938 |
| Packed containment on the 24-byte box | 24 B | — | — | ties one query, leads 32, trails 4,096 by 0.1 | — | — |

The layout wins the overlap and clamp kernels and the physics scans, and loses the index build
(and costs every struct literal, a serde skip on two padding fields, `Pod` padding fields, and
in-process hash keys over box bytes in `world/elements.rs`); it does not touch containment, whose
single-query row is a kernel-form trade-off on either layout. With the build regressing, the brief's
rule (land only if the kernels win and the bulk scenes do not regress) keeps the 24-byte box. The
lead for whoever takes it up: the build's regression is the hull moves (an index permutation would
remove it for both layouts), and `Hull` with its cut count beside its box would keep `clear`'s
leaves in one line; with those, the layout's remaining costs are the literals.

### WASM: containment as one packed compare (production)

`Aabb::contains_xz` on `wasm32` with SIMD128 now compares (min x, min z, x, z) against
(x, z, max x, max z) in one `f32x4.le` (`crates/math/src/vec/aabb.rs`); natively it stays the scalar
test (the vectorized batches above). Same booleans: NaN fails its comparison in both, and the
bench's 201,000 exceptional queries pass in WASM.

Node 24.22.1, the same quiet session as the native table above (cores 9 and 11), ns per query; the
scalar test was then still production, *packed* is the compare it now runs:

| Case | Queries | Scalar (then production) | Packed (now production) | Bevy's layout | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|
| hit | 1 | 1.426 ± 0.027 | 0.945 ± 0.018 | 0.949 ± 0.040 | 5.483 ± 0.218 | 5.756 ± 0.243 |
| hit | 32 | 0.916 ± 0.038 | 0.520 ± 0.005 | 0.511 ± 0.008 | 5.521 ± 0.195 | 5.349 ± 0.160 |
| hit | 4,096 | 0.936 ± 0.008 | 0.626 ± 0.005 | 0.714 ± 0.007 | 6.820 ± 0.119 | 7.566 ± 0.313 |
| mixed | 1 | 1.384 ± 0.053 | 0.994 ± 0.049 | 0.982 ± 0.036 | 5.458 ± 0.142 | 5.571 ± 0.162 |
| mixed | 32 | 0.979 ± 0.036 | 0.567 ± 0.025 | 0.553 ± 0.024 | 6.251 ± 0.163 | 6.389 ± 0.098 |
| mixed | 4,096 | 1.088 ± 0.049 | 0.665 ± 0.020 | 0.767 ± 0.030 | 9.031 ± 0.719 | 9.791 ± 1.196 |
| separated | 1 | 1.348 ± 0.013 | 0.939 ± 0.012 | 0.940 ± 0.019 | 4.556 ± 0.033 | 4.794 ± 0.078 |
| separated | 32 | 0.890 ± 0.005 | 0.530 ± 0.017 | 0.510 ± 0.010 | 5.385 ± 0.083 | 5.930 ± 0.288 |
| separated | 4,096 | 1.014 ± 0.034 | 0.663 ± 0.024 | 0.732 ± 0.013 | 11.008 ± 0.276 | 11.599 ± 0.352 |
| touching | 1 | 1.399 ± 0.065 | 0.958 ± 0.026 | 0.942 ± 0.022 | 5.441 ± 0.198 | 5.504 ± 0.139 |
| touching | 32 | 0.958 ± 0.013 | 0.558 ± 0.024 | 0.535 ± 0.014 | 5.858 ± 0.210 | 5.589 ± 0.251 |
| touching | 4,096 | 1.020 ± 0.015 | 0.677 ± 0.014 | 0.741 ± 0.013 | 7.731 ± 0.438 | 8.480 ± 0.988 |

After the change, in a loaded run (9.7 cores busy elsewhere), the production test took 0.60–0.66 ns
at 32 and 0.72–0.80 at 4,096, level with the bench's packed engine (0.61–0.65, 0.71–0.78); single
queries read 1.31–1.42 against 1.13–1.31 for the same code, inside that run's noise. WASM leads
three.js and PlayCanvas on all 36 rows (overlap 0.54–1.04 ns against 4.76–27.07, closest point
0.69–1.26 against 7.04–20.41). On Bevy's layout, WASM overlap is 4–8% and closest point 12–14%
faster again, which the layout decision above leaves on the table.

Reproduce with the arena and commands at the top of this file; `aabb_helpers` and
`js/aabb_helpers.mjs` now time `bevy_layout` (and `packed` for containment) beside the rest. The
bulk A/B arena (scratch copies of `crates/kernel`, `crates/spatial` and `crates/physics` under other
package names, the padded `Aabb` and its kernels in them) is not kept in the repository.

## The 32-byte box built in production, measured, and not landed (sub-eagle-b5jd, 2026-11-26)

**Verdict: not landed. Production keeps the 24-byte box.** This pass built Bevy's layout into
production. It padded `integra_kernel::math::Aabb` to two 16-byte corners aligned to 16, updated
every caller, moved the index build to a permutation and cut `Hull` back to 128 bytes. It then timed
the result against the 24-byte tree it forked from (`38418a75`) in interleaved quiet runs. Two of
the brief's conditions held: the index build is 15–16% faster, and overlap leads or ties Bevy on
every row. Two did not. Closest point still trails checked Bevy on 8 rows (containment, whose kernel
is unchanged, trails Bevy on 9). The wrecked village's `projectiles` system regresses beyond noise:
+4.8% in the bench's release profile and +21% in dev, where `views` also rises 8%. By the brief's
rule the layout stays out. The whole change is kept as a patch
(`.intentic/records/artifacts/subagents/sub-eagle-b5jd/aabb-32-byte-layout.patch`, 169 files against
`38418a75`) with every result file beside it, for the owner to take or leave.

### What the patch does

- **The box.** `Aabb` is `#[repr(C, align(16))]` with the fields `min`, a zero `f32` of padding,
  `max` and another zero `f32`. It stays `Pod`, and `Aabb::new(min, max)` builds one. Field reads
  (`.min.x`) are unchanged, and about 340 struct literals became `Aabb::new` by a mechanical
  rewrite. Equality, `Debug` and serde (`min`, `max`) read the six floats only.
- **State stays packed.** Component columns are raw `Pod` bytes in snapshots, in the schema
  fingerprint (sizes) and in the state hash. A 32-byte `Aabb` in `Block` (`components.rs`) or in
  training's `Course` would have changed all three. Both now hold a `PackedAabb`: the six floats in
  24 bytes, with serde name `Aabb`, and `.get()` returns the `Aabb`. Hash keys over boxes write
  `packed()` bytes, so `Terrain::key`'s hulls and ponds and `same_pond` hash the same 24 bytes as
  before.
- **Kernels.** The SIMD queries view the box as `[[f32; 4]; 2]` through `bytemuck::cast_ref`, with
  no copy. LLVM keeps the 16-byte alignment, so SSE2 overlap is two `movaps` folded into two
  `cmpnltps`, an `orps`, a `movmskps` and a test, with no shuffles. In WASM each corner is one
  `v128.load`; read as a by-value array it became four float loads and three lane inserts. The
  one-box node test in `slabs.rs` loads each corner aligned and drops its lane shuffle.
- **Closest point's point.** The point is loaded as its stores left it, with `movsd`, `movss` and
  `movlhps`. Loading it as `(x, y, z, z)` saves about 0.03 ns on the arena's batches, but LLVM
  merges that into one 16-byte load. Where the point was just computed and spilled in pieces, that
  load waits on store forwarding: `spatial::entry_face` took about 5 ns (20%) longer that way.
- **The index build.** `HullIndex::new` partitions and selects 40-byte items (box, centre, index)
  rather than hulls, then copies the hulls into tree order once. The tree is the old builder's, bit
  for bit: a temporary test ran both builders on 5 to 9,000 hulls and got the same order and hulls.
- **`Hull` at 128 bytes.** A hull is its box plus six cuts. The cuts it keeps come first and the
  unused ones are zero; no kept cut has a zero normal, since it would cut nothing. So the count is
  read from the cuts, and `is_box` tests the first cut's normal, next to the box, as bits. Serde
  still writes `bounds`, `cuts`, `count` (`HullForm`), and reading rejects a count above six or a
  zero normal among the counted cuts. `Hull::ray` is `#[inline(never)]`: inlined into
  `Segment::crosses`, it made WASM scans of every hull 50–75% slower.
- **Benches.** The aabb arena times five engines: `previous`, `packed` (the 24-byte production
  kernels, frozen with their box), `current`, `bevy` and `bevy_checked`. Each side gets its own
  query array: 60 bytes for packed, 80 for current and for Bevy's five `Vec3A`s. The web peers read
  the 60-byte form. `js/box_sweep.mjs` and `js/entry_face.mjs` read the new query layouts.

### Unchanged outputs, checked

- `tests/game/spatial_hashes.rs` wrote the same file before and after: the world's hash, two views,
  a client's prediction and the camera at 814 checkpoints of 20 plays. It was run once after the
  main change and again with the final code.
- Every level's snapshot bytes at 0 s, 5 s and a minute (`tests/game/budgets.rs`) are the same. The
  test fails at `38418a75` too, on twin-islands, realm and wood-valley lived in, with the same
  bytes.
- The arenas' own checks pass: aabb's 201,000 exceptional queries bit for bit, box sweep digest
  `751f8cc5c689dde7`, entry face `1850326f7be2b444`, cylinder overlap `8c7938d8d20d61f9`.
- Unit tests for kernel, math, spatial, physics, settlement, structures, matter, reactions, camera
  and navigation: 316 passed with the main change. Kernel, math, spatial and physics were run again
  with the final code: 246 passed. Game lib: 198 of 199, and game filters (budgets, solids,
  training, elements, ponds, terrain): 17 of 18. The one failure in each also fails at `38418a75`:
  `npcs::monsters::scene::tests::what_is_asked_near_is_what_every_block_in_turn_answers` (`863 7
  169`), and the snapshot budgets above. `cargo check --workspace --all-targets` is clean apart from
  `shinobi-society-analytics`, whose DuckDB C++ build was killed for memory. The browser module
  checks clean for wasm32.

### Measurements

i9-11900H (8 cores, 16 threads, WSL2 on radarsu-omen), Rust 1.100.0, Node 24.22.1. One quiet run
(`quiet --pin 4`, cores 12–15) took 1,462 s; it started with 0.2 of 16 cores busy outside this
sandbox (load 0.7), and the rest of the machine kept 0.3 cores busy while it ran. Arenas use their
documented profiles: dev at opt-level 3, and release with thin LTO for `ray_box`. Medians ± MAD in
ns. Two interleaved rounds for the arenas, five for the bulk bench and the release scenes, three for
the dev scenes, alternating which side ran first.

**AABB kernels, native.** Bevy rows are raw `Vec3A` boxes and points. *Bevy with NaN check* is
integra's contract for the clamp. Each cell is the mean of the two rounds' medians ± the larger MAD.

| Operation | Case | Queries | 24-byte box (before) | 32-byte box (now) | Bevy | Bevy with NaN check |
|---|---|---:|---:|---:|---:|---:|
| Overlap | hit | 1 | 1.516 ± 0.013 | 1.508 ± 0.002 | 1.509 ± 0.007 | — |
| Overlap | hit | 32 | 1.030 ± 0.032 | 0.869 ± 0.042 | 0.990 ± 0.036 | — |
| Overlap | hit | 4,096 | 1.060 ± 0.008 | 0.887 ± 0.003 | 0.906 ± 0.003 | — |
| Overlap | separated | 1 | 1.509 ± 0.015 | 1.494 ± 0.020 | 1.488 ± 0.014 | — |
| Overlap | separated | 32 | 1.029 ± 0.012 | 0.829 ± 0.025 | 0.988 ± 0.012 | — |
| Overlap | separated | 4,096 | 1.056 ± 0.009 | 0.891 ± 0.008 | 0.905 ± 0.004 | — |
| Overlap | touching | 1 | 1.531 ± 0.025 | 1.520 ± 0.033 | 1.503 ± 0.018 | — |
| Overlap | touching | 32 | 1.040 ± 0.008 | 0.845 ± 0.027 | 0.988 ± 0.010 | — |
| Overlap | touching | 4,096 | 1.057 ± 0.021 | 0.885 ± 0.007 | 0.910 ± 0.018 | — |
| Overlap | mixed | 1 | 1.527 ± 0.022 | 1.518 ± 0.014 | 1.514 ± 0.012 | — |
| Overlap | mixed | 32 | 1.043 ± 0.008 | 0.847 ± 0.030 | 0.999 ± 0.018 | — |
| Overlap | mixed | 4,096 | 1.063 ± 0.006 | 0.895 ± 0.013 | 0.913 ± 0.007 | — |
| Closest point | hit | 1 | 1.738 ± 0.019 | 1.526 ± 0.025 | 1.141 ± 0.027 | 1.516 ± 0.020 |
| Closest point | hit | 32 | 1.046 ± 0.011 | 1.030 ± 0.020 | 0.495 ± 0.007 | 0.903 ± 0.019 |
| Closest point | hit | 4,096 | 1.051 ± 0.008 | 0.873 ± 0.013 | 0.736 ± 0.008 | 0.758 ± 0.011 |
| Closest point | separated | 1 | 1.751 ± 0.040 | 1.518 ± 0.032 | 1.139 ± 0.013 | 1.520 ± 0.016 |
| Closest point | separated | 32 | 1.048 ± 0.006 | 1.035 ± 0.009 | 0.496 ± 0.003 | 0.899 ± 0.011 |
| Closest point | separated | 4,096 | 1.054 ± 0.010 | 0.872 ± 0.010 | 0.736 ± 0.006 | 0.766 ± 0.006 |
| Closest point | touching | 1 | 1.748 ± 0.021 | 1.528 ± 0.011 | 1.145 ± 0.016 | 1.526 ± 0.022 |
| Closest point | touching | 32 | 1.051 ± 0.016 | 1.030 ± 0.008 | 0.494 ± 0.005 | 0.893 ± 0.007 |
| Closest point | touching | 4,096 | 1.061 ± 0.005 | 0.883 ± 0.006 | 0.737 ± 0.003 | 0.759 ± 0.004 |
| Closest point | mixed | 1 | 1.752 ± 0.019 | 1.532 ± 0.010 | 1.145 ± 0.010 | 1.532 ± 0.007 |
| Closest point | mixed | 32 | 1.054 ± 0.006 | 1.035 ± 0.008 | 0.495 ± 0.005 | 0.901 ± 0.015 |
| Closest point | mixed | 4,096 | 1.059 ± 0.030 | 0.880 ± 0.014 | 0.740 ± 0.005 | 0.768 ± 0.014 |
| Horizontal containment | hit | 1 | 1.708 ± 0.014 | 1.914 ± 0.008 | 1.485 ± 0.005 | — |
| Horizontal containment | hit | 32 | 0.955 ± 0.022 | 0.952 ± 0.014 | 0.928 ± 0.015 | — |
| Horizontal containment | hit | 4,096 | 0.951 ± 0.012 | 0.950 ± 0.018 | 0.919 ± 0.004 | — |
| Horizontal containment | separated | 1 | 1.721 ± 0.030 | 1.920 ± 0.015 | 1.497 ± 0.016 | — |
| Horizontal containment | separated | 32 | 0.948 ± 0.006 | 0.949 ± 0.005 | 0.927 ± 0.004 | — |
| Horizontal containment | separated | 4,096 | 0.957 ± 0.016 | 0.952 ± 0.005 | 0.926 ± 0.010 | — |
| Horizontal containment | touching | 1 | 1.725 ± 0.063 | 1.933 ± 0.027 | 1.500 ± 0.017 | — |
| Horizontal containment | touching | 32 | 0.964 ± 0.014 | 0.972 ± 0.037 | 0.940 ± 0.018 | — |
| Horizontal containment | touching | 4,096 | 0.952 ± 0.002 | 0.952 ± 0.012 | 0.923 ± 0.003 | — |
| Horizontal containment | mixed | 1 | 1.746 ± 0.010 | 1.949 ± 0.015 | 1.503 ± 0.009 | — |
| Horizontal containment | mixed | 32 | 0.960 ± 0.006 | 0.944 ± 0.007 | 0.929 ± 0.005 | — |
| Horizontal containment | mixed | 4,096 | 0.955 ± 0.019 | 0.954 ± 0.017 | 0.925 ± 0.018 | — |

Overlap leads Bevy on 7 rows and ties 5, and leads the 24-byte kernel on 8. Closest point beats the
24-byte kernel by 12% on single queries and 17% at 4,096. Against Bevy with the NaN check it ties
the 4 single queries and trails the 32- and 4,096-query rows by 0.11–0.13 ns: Bevy's point is a
16-byte `Vec3A`, one aligned load, while integra's API takes a 12-byte `Vec3`. Raw Bevy skips the
NaN guard and leads every row. Containment runs the 24-byte box's unchanged scalar code. It ties
that code on the batch rows. Against Bevy it trails 5 of the 8 batch rows by 0.01–0.03 ns and ties
3. On single queries it is 0.2 ns slower than the same code built before; that is the bench loop's
vectorization dispatch. The 275HX numbers above have it leading at 4,096 on this code.

**AABB kernels, WASM (V8).** Same queries. three.js and PlayCanvas read the 24-byte form.

| Operation | Case | Queries | 24-byte box (before) | 32-byte box (now) | three.js | PlayCanvas |
|---|---|---:|---:|---:|---:|---:|
| Overlap | hit | 1 | 1.780 ± 0.027 | 1.962 ± 0.044 | 10.683 ± 0.149 | 75.588 ± 1.744 |
| Overlap | hit | 32 | 1.099 ± 0.007 | 0.933 ± 0.009 | 10.946 ± 0.183 | 92.623 ± 1.240 |
| Overlap | hit | 4,096 | 1.102 ± 0.012 | 0.976 ± 0.019 | 12.718 ± 0.116 | 148.350 ± 8.463 |
| Overlap | separated | 1 | 1.783 ± 0.024 | 1.966 ± 0.042 | 10.183 ± 0.262 | 72.188 ± 1.673 |
| Overlap | separated | 32 | 1.102 ± 0.023 | 0.954 ± 0.012 | 9.674 ± 0.076 | 79.046 ± 1.313 |
| Overlap | separated | 4,096 | 1.103 ± 0.019 | 0.982 ± 0.041 | 15.017 ± 0.410 | 154.776 ± 22.056 |
| Overlap | touching | 1 | 1.780 ± 0.036 | 1.956 ± 0.029 | 10.979 ± 0.165 | 77.051 ± 1.379 |
| Overlap | touching | 32 | 1.108 ± 0.017 | 0.949 ± 0.023 | 9.903 ± 0.122 | 80.030 ± 1.476 |
| Overlap | touching | 4,096 | 1.106 ± 0.018 | 0.974 ± 0.013 | 14.764 ± 0.515 | 136.437 ± 6.331 |
| Overlap | mixed | 1 | 1.796 ± 0.020 | 1.964 ± 0.034 | 7.732 ± 0.133 | 86.079 ± 2.497 |
| Overlap | mixed | 32 | 1.123 ± 0.021 | 0.952 ± 0.020 | 10.390 ± 0.270 | 82.772 ± 2.036 |
| Overlap | mixed | 4,096 | 1.115 ± 0.007 | 0.982 ± 0.022 | 14.792 ± 0.577 | 139.532 ± 6.797 |
| Closest point | hit | 1 | 2.194 ± 0.029 | 2.212 ± 0.029 | 17.483 ± 2.404 | 38.383 ± 11.626 |
| Closest point | hit | 32 | 1.510 ± 0.012 | 1.467 ± 0.011 | 17.178 ± 0.395 | 27.810 ± 1.243 |
| Closest point | hit | 4,096 | 1.514 ± 0.021 | 1.481 ± 0.016 | 30.511 ± 1.495 | 46.659 ± 0.765 |
| Closest point | separated | 1 | 2.185 ± 0.015 | 2.208 ± 0.047 | 14.736 ± 0.201 | 26.434 ± 0.814 |
| Closest point | separated | 32 | 1.498 ± 0.014 | 1.457 ± 0.030 | 16.602 ± 1.137 | 26.005 ± 0.943 |
| Closest point | separated | 4,096 | 1.505 ± 0.016 | 1.454 ± 0.026 | 35.494 ± 1.513 | 52.828 ± 2.478 |
| Closest point | touching | 1 | 2.189 ± 0.030 | 2.216 ± 0.039 | 15.870 ± 0.350 | 30.855 ± 0.374 |
| Closest point | touching | 32 | 1.500 ± 0.031 | 1.454 ± 0.025 | 16.932 ± 0.499 | 28.693 ± 1.012 |
| Closest point | touching | 4,096 | 1.504 ± 0.029 | 1.454 ± 0.022 | 38.206 ± 1.245 | 54.410 ± 2.859 |
| Closest point | mixed | 1 | 2.178 ± 0.053 | 2.202 ± 0.038 | 14.990 ± 0.298 | 25.571 ± 0.660 |
| Closest point | mixed | 32 | 1.496 ± 0.016 | 1.452 ± 0.012 | 16.778 ± 0.552 | 28.017 ± 0.701 |
| Closest point | mixed | 4,096 | 1.513 ± 0.009 | 1.490 ± 0.031 | 35.545 ± 0.879 | 56.338 ± 2.793 |
| Horizontal containment | hit | 1 | 2.393 ± 0.029 | 2.373 ± 0.034 | 8.890 ± 0.074 | 10.498 ± 0.175 |
| Horizontal containment | hit | 32 | 1.441 ± 0.083 | 1.424 ± 0.125 | 9.309 ± 0.760 | 10.980 ± 0.689 |
| Horizontal containment | hit | 4,096 | 1.538 ± 0.193 | 1.524 ± 0.311 | 13.675 ± 1.254 | 27.005 ± 2.416 |
| Horizontal containment | separated | 1 | 2.423 ± 0.046 | 2.386 ± 0.027 | 7.577 ± 0.051 | 8.621 ± 0.233 |
| Horizontal containment | separated | 32 | 1.337 ± 0.011 | 1.333 ± 0.025 | 8.460 ± 0.152 | 9.689 ± 0.119 |
| Horizontal containment | separated | 4,096 | 1.327 ± 0.014 | 1.328 ± 0.010 | 13.595 ± 0.482 | 24.319 ± 0.573 |
| Horizontal containment | touching | 1 | 2.410 ± 0.067 | 2.361 ± 0.034 | 8.784 ± 0.090 | 10.710 ± 0.073 |
| Horizontal containment | touching | 32 | 1.327 ± 0.026 | 1.324 ± 0.025 | 8.510 ± 0.076 | 10.034 ± 0.135 |
| Horizontal containment | touching | 4,096 | 1.523 ± 0.084 | 1.483 ± 0.278 | 13.160 ± 2.772 | 26.313 ± 4.614 |
| Horizontal containment | mixed | 1 | 2.721 ± 0.355 | 2.774 ± 0.272 | 10.427 ± 1.719 | 12.417 ± 1.699 |
| Horizontal containment | mixed | 32 | 1.363 ± 0.029 | 1.349 ± 0.015 | 9.008 ± 0.239 | 10.152 ± 0.181 |
| Horizontal containment | mixed | 4,096 | 1.320 ± 0.010 | 1.313 ± 0.009 | 11.928 ± 0.406 | 22.883 ± 1.437 |

The padded box leads both peers on all 36 rows. Against the 24-byte kernels, overlap is 11–15%
faster on batches and 0.17–0.18 ns slower on single queries. Closest point ties or leads on every
row, and containment, unchanged, ties.

**Where boxes sit in bulk** (`ray_box` scenes of random 1 × 4 × 1 m boxes and 4,096 lines, the
earlier slice's bench, dev profile). Units are ns per hull built, per line and per query. The bench
is `tools/bulk-main.rs` among the artifacts.

| Work | Hulls | 24-byte box, moving build (before) | 32-byte box, permuted build (now) | Ratio |
|---|---:|---:|---:|---:|
| `HullIndex::new` | 1,024 | 334.024 ± 2.687 | 285.069 ± 2.134 | 0.853 |
| `clear`, long lines | 1,024 | 263.427 ± 3.935 | 280.042 ± 2.197 | 1.063 |
| `clear`, short lines | 1,024 | 57.377 ± 0.479 | 57.328 ± 0.578 | 0.999 |
| `clear`, axis lines | 1,024 | 84.685 ± 0.895 | 86.663 ± 0.660 | 1.023 |
| `HullIndex::overlapping`, 4 m boxes | 1,024 | 75.679 ± 0.862 | 75.988 ± 1.521 | 1.004 |
| `physics::embedded`, every solid | 1,024 | 757.267 ± 3.076 | 529.338 ± 6.589 | 0.699 |
| `physics::segment_clear`, every solid | 1,024 | 2136.634 ± 41.839 | 1937.094 ± 12.609 | 0.907 |
| `HullIndex::new` | 8,192 | 460.255 ± 4.583 | 384.867 ± 0.812 | 0.836 |
| `clear`, long lines | 8,192 | 307.462 ± 6.494 | 311.157 ± 6.235 | 1.012 |
| `clear`, short lines | 8,192 | 100.085 ± 1.464 | 97.204 ± 1.113 | 0.971 |
| `clear`, axis lines | 8,192 | 147.373 ± 1.189 | 153.581 ± 1.241 | 1.042 |
| `HullIndex::overlapping`, 4 m boxes | 8,192 | 169.299 ± 0.479 | 169.028 ± 2.235 | 0.998 |
| `physics::embedded`, every solid | 8,192 | 5916.697 ± 68.750 | 4871.023 ± 64.377 | 0.823 |
| `physics::segment_clear`, every solid | 8,192 | 5083.702 ± 119.330 | 4696.673 ± 9.060 | 0.924 |

The build is 15–16% faster and the linear physics scans 8–30% faster. `clear` trails by 1–6% on long
and axis lines. The 144-byte hull with the count byte had done better there (−1…−3%) and worse on
`segment_clear` (+2.5–5%). `Hull::ray` out of line costs the native leaves a little and saves WASM
scans half their time.

**The game's per-tick scenes** (`cargo bench -p shinobi-society --bench mechanisms -- --wrecked` and
`-- --battle`). Release is the bench's own profile (`bench`, thin LTO); dev was run as well. Each
cell is the median of the rounds, with every round in brackets.

| Scene | Figure | Release, before | Release, now | Ratio | Dev, before | Dev, now | Ratio |
|---|---|---:|---:|---:|---:|---:|---:|
| wood-valley, lived in, wrecked | schedule mean, ms | 0.474 (0.471–0.483) | 0.480 (0.475–0.522) | 1.013 | 0.658 (0.654–0.716) | 0.686 (0.672–0.704) | 1.043 |
| | `projectiles`, µs | 60.9 (60.1–61.7) | 63.8 (61.8–68.5) | 1.048 | 90.6 (90.4–96.6) | 109.4 (107.3–111.0) | 1.208 |
| | `views`, ms | 2.235 (2.232–2.254) | 2.272 (2.248–2.422) | 1.017 | 4.302 (4.278–4.540) | 4.658 (4.574–4.735) | 1.083 |
| | predicted tick, ms | 1.148 (1.131–1.316) | 1.125 (1.119–1.132) | 0.980 | 1.463 (1.457–1.479) | 1.482 (1.472–1.487) | 1.013 |
| | `monsters`, µs | 112.3 (110.7–112.8) | 111.5 (111.2–116.9) | 0.993 | 150.1 (149.9–160.1) | 151.4 (150.9–155.1) | 1.009 |
| walled-pass battle | server tick, ms | 0.139 (0.137–0.172) | 0.140 (0.136–0.148) | 1.007 | 0.197 (0.197–0.200) | 0.202 (0.201–0.203) | 1.025 |
| | reconcile a state, ms | 0.346 (0.340–0.419) | 0.345 (0.341–0.372) | 0.997 | 0.515 (0.512–0.521) | 0.519 (0.515–0.521) | 1.008 |

Every simulation was the same: same entities, structures, snapshot sizes and state-hash work. The
battle stays level. In the wrecked village, `projectiles` is slower in both profiles, and `views` in
dev, beyond the spread of the runs. An earlier build of the same layout measured release
`projectiles` at +1.5% and the schedule at −1.0%, against +1.3% now. That build loaded each point as
one 16-byte vector and inlined `Hull::ray`. The dev regression held through every variant tried. It
held with the 144-byte hull with its count byte, which rules out the hull. It held with the scalar
overlap and clamp, which rules out the SIMD kernels. And it held with each point-load and inlining
change above. So it comes from the 32-byte box itself, as the dev profile's many codegen units
compile it. A sampling profile (SIGPROF with stacks, `tools/prof.c`) could not attribute the
difference: the two builds inline differently, and its leaf attribution does not line up between
them.

**The other arenas, before and after** (the share of rows faster, tied and slower beyond the summed
MADs):

| Arena | Engine | Rows | After / before | Faster / tie / slower |
|---|---|---:|---|---|
| `entry_face`, native | production | 24 | 0.891–1.206, mean 1.016 | 1 / 17 / 6 |
| `entry_face`, WASM | production | 24 | 0.910–1.075, mean 1.003 | 1 / 19 / 4 |
| `box_sweep`, native | production | 24 | 0.877–1.123, mean 1.003 | 4 / 15 / 5 |
| `box_sweep`, WASM | production | 24 | 0.851–1.063, mean 1.004 | 0 / 21 / 3 |
| `cylinder_overlap`, native | production | 21 | 0.888–1.104, mean 0.997 | 4 / 16 / 1 |
| `ray_box` node test, native (release) | production, one box | 24 | 0.906–1.037, mean 0.968 | 12 / 10 / 2 |
| `ray_box` whole query, native (release) | index | 6 | 1.024–1.037 | 0 / 4 / 2 |
| `ray_box` whole query, WASM | index | 6 | 0.941–1.079 | 2 / 3 / 1 |
| `ray_interval`, native (release, first run) | integra | 57 | 0.878–1.093, mean 0.976 | 23 / 32 / 2 |
| `capsule_interval`, native (first run) | production | 15 | 0.871–1.029, mean 0.987 | 5 / 9 / 1 |
| `capsule_interval`, WASM (first run) | production | 15 | 0.912–1.121, mean 0.996 | 1 / 13 / 1 |

The Bevy controls in the same runs moved too: −1.4% on average in `ray_box` and −4.5% in
`ray_interval`, whose integra rows moved −2.4%. With the final point load, six `entry_face` rows
trail by 1.5–3.2%, and mixed/32 by 21% with a MAD of 1.8 ns. The run before the point-load change
had 17 of 24 rows slower by 5–37%, its hits going from 27–29 ns to 31–33 ns. That is where the
point-load finding came from.

### Why not landed, and what would land it

The brief lands the layout only with no per-tick scene slower beyond noise. `projectiles` in the
wrecked village is, in both profiles. The layout's own gains are real: the overlap kernel, the clamp
against the 24-byte kernel, and the physics scans. The index build's gain is not the layout's; it is
the permutation, and it would serve the 24-byte box too. It was not timed on that box. Next steps,
in order:

- **Land the permuted `HullIndex::new` on the 24-byte box alone** (the patch's
  `crates/spatial/src/lib.rs` hunk with the `Item` builder). It moves 40-byte items where it moved
  124-byte hulls, needs no layout change, and gives the same tree.
- **Find what in `projectiles` pays for the 32-byte box in dev.** It holds with the scalar kernels
  and with the old `Hull`, so the cost is box traffic: `Target`, `Met` (`(EntityId, Aabb)` pairs, 48
  bytes from 32), `Option<Aabb>` from `Trail::at`, and boxes returned through memory by calls the
  dev build leaves out of line. A 16-byte corner load right after scalar stores of the same box
  stalls on store forwarding. That is the mechanism the point load showed. Bisecting needs hardware
  counters (`perf_event_open`, as in hull-index.md) or a per-function timer in both trees.
- **Closest point against checked Bevy** is the point's layout, not the box's: a `Vec3A` argument
  (or a 16-byte point type at the call sites that clamp in batches) would remove the
  three-instruction load. The box no longer costs anything.

The patch, `tools/` and `results/` are in `.intentic/records/artifacts/subagents/sub-eagle-b5jd/`.
Reproduce from `integra/`: apply the patch, then build the arenas with `tools/make.sh after "$PWD"`
and `tools/build.sh` (the before side against `base path`). Copy the mechanisms binaries out of each
tree's `target/{debug,release}/build/shinobi-society/*/out/` and run `tools/quiet-run.sh` under
`quiet --pin 4`. Summarize with `tools/tables.mjs`, `tools/compare.mjs`, `tools/mech.mjs` and
`tools/bulk-summary.mjs`. The raw CSVs and scene outputs of every run are in `results/`.
