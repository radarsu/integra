# Cloth normals

Write-up of the area-weighted cloth vertex normals on a row-major grid traversal.

## Area-weighted cloth normals (rice-t7kz)

Cloth strips and tubes have two triangles per grid cell. The previous pass scattered
each triangle's cross product into the three corners, then normalized every vertex.
The grid pass shares a diagonal across each cell's two crosses and carries the right
corners into the next cell. It normalizes the upper row as its contributions finish.
For a tube, the first column receives its last contribution at the seam. The baker
and asset decoder verify each panel's layout and winding once and keep one grid
descriptor per panel. Meshes under 48 particles and meshes with other triangle
orders use the general triangle pass. The asset encoding is the same.

The [libigl normals tutorial](https://libigl.github.io/tutorial/#per-vertex) describes
area weighting and the incident-face gather pattern. The arena checks the same area
weighting using Bevy's indexed cross-and-scatter kernel with reused output and the
same degeneracy guard, three.js's indexed `computeVertexNormals` with that guard,
and the PlayCanvas `calculateNormals` loop with area weighting and reused typed
output. The Bevy crate is 0.20.1, three.js is `b529cbbda2`, and PlayCanvas is
`9b2191916`. The native and WASM arenas check the production grid kernel against
the triangle path bit for bit and against an f64 reference within 2e-6 per component
on all timing fixtures. The model regression test also covers multiple panels,
both windings, open and closed seams, a shuffled triangle order, coincident
vertices, signed zero, subnormal input, and non-finite input.

Candidate screening on the 84-vertex strip and 3,840-vertex tube used 15 interleaved
samples. Values are median ns/vertex. Prepared quad pairs use four indices per
quad and need a separate normalization pass. The incident-face gather also needs
an array of face normals. Only row streaming won both fixtures on both targets
without per-face storage or per-frame scratch.

| Candidate | Native strip / tube | WASM strip / tube |
|---|---:|---:|
| Triangle pass | 5.779 / 7.513 | 6.054 / 8.011 |
| Scatter through mutable references | 7.640 / 9.677 | 8.848 / 12.018 |
| Detect quad pairs each frame | 5.042 / 6.080 | 7.992 / 8.012 |
| Incident-face gather | 5.485 / 6.702 | 7.764 / 8.014 |
| Prepared quad pairs | 5.439 / 5.993 | 7.815 / 8.011 |
| Row streaming and normalize as rows finish | 5.110 / 6.423 | 4.006 / 6.010 |
| Four-at-a-time branchless normalization after scatter | 7.471 / 9.773 | 9.898 / 12.018 |
| Row streaming followed by four-at-a-time normalization | 5.317 / 6.375 | 5.988 / 6.011 |

The final arena benchmarks the checked-in grid kernel and the triangle pass with
mesh preparation outside the measurements. On the Core Ultra 9 275HX, Rust 1.100.0
in optimized dev and Node 24.22.1, it used 15 interleaved samples at roughly 20 ms
of thread CPU time each. Medians are in ns/vertex. Small and shuffled meshes use
the same triangle kernel in both columns, with the two timings showing run-to-run
variation. The benchmark measures the normal pass itself.

| Mesh | Vertices | Native previous | Native current | Bevy | WASM previous | WASM current | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Open strip | 6 | 4.566 | 4.561 | 4.041 | 4.532 | 4.943 | 58.240 | 9.723 |
| Narrow strip | 24 | 4.078 | 4.153 | 4.076 | 4.995 | 4.452 | 60.515 | 14.643 |
| Reversed strip | 48 | 5.655 | 5.361 | 5.732 | 6.039 | 5.173 | 81.447 | 18.623 |
| Open strip | 84 | 5.636 | 5.617 | 5.697 | 6.785 | 5.142 | 81.016 | 18.616 |
| Reversed tube | 320 | 7.086 | 6.418 | 6.999 | 7.268 | 6.104 | 99.267 | 23.587 |
| Closed tube | 3,840 | 6.883 | 6.495 | 7.048 | 8.138 | 4.884 | 104.128 | 24.447 |
| Shuffled tube | 3,840 | 7.825 | 7.540 | 8.199 | 8.848 | 8.134 | 103.926 | 25.402 |
| Shuffled strip | 84 | 5.433 | 5.475 | 5.581 | 6.586 | 6.922 | 80.285 | 17.822 |

Run from `integra/` to build the standalone arenas without linking the rest of the engine.

```bash
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "normals-arena"
version = "0.0.0"
edition = "2024"
[dependencies]
integra-math = { path = "$PWD/crates/math" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
[profile.dev]
opt-level = 3
debug = "line-tables-only"
[lib]
path = "$PWD/bench/src/bin/grid_normals/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "grid_normals"
path = "$PWD/bench/src/bin/grid_normals.rs"
EOF
cargo run --manifest-path "$arena/Cargo.toml" --bin grid_normals
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' \
  cargo build --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
node bench/js/grid_normals.mjs "$arena/target/wasm32-unknown-unknown/debug/normals_arena.wasm"
```

## Small meshes: padded sums on the stack (sub-petal-mfsr, 2026-11-24)

The 6-vertex strip was the one native row behind Bevy (4.561 ± 0.315 against 4.041 ± 0.179
ns/vertex). Its re-audit found the arena uneven rather than the kernel: the Bevy port is
inlined into its timing loop, while `vec::vertex_normals` was a non-`#[inline]` cross-crate
call. Disassembled side by side, the two passes are the same machine code (179 and 187
instructions: the same three bounds checks per triangle, a 9-load, 9-add, 9-store scatter and a
scalar normalization branching on the guard), so on a mesh this small the call and its setup
were the whole difference. `vertex_normals` is now `#[inline]`, and the bench calls both
triangle passes directly (no function pointer), as `cloth::normals::update` does.

Inlining reached parity; a strictly faster pass needs less work per corner. A strip's
triangles share corners, so its cost is the chain of read-after-write updates through the
12-byte sums. Natively, meshes of up to 128 vertices now sum in a stack array of `[x, y, z, 0]`
rows (16 rows, else 128): each corner's update is one packed load, add and store (`addps`)
instead of three of each, and the normalization reads the rows back into `out`. The sums and
their order are unchanged, so the normals are the same bits;
`small_meshes_sum_padded_to_the_same_bits` (now `every_pass_sums_to_the_scalar_bits`) in `vec.rs`
checks both tiers and `vertex_normals` against the 12-byte pass bit for bit on
1–128-vertex random meshes, with signed zeros, 1e-30, `f32::MAX`, infinities and NaNs among the
corners, and the arena still checks every fixture bit for bit against the frozen previous pass
and against the f64 reference. WASM keeps the 12-byte sums: under V8 the padded rows gained
nothing on 6 vertices (3.062 against 3.050 ns/vertex) and lost on the shuffled 84-vertex strip
(5.707 against 4.616), where zeroing the 2 KiB array dominates.

Candidates screened in a standalone arena on the 6-, 24- and 84-vertex fixtures (loaded
machine, 25 interleaved samples, medians over five runs in ns/vertex; on 6 vertices the
inlined pass took 3.60–4.45 and Bevy 3.48–4.19): a branching normalization with float
comparisons (3.47–4.59: no gain, the normalization is not the cost), the same only below 16
vertices (3.46–4.56, likewise), and the padded sums (2.53–3.09 on 6 vertices, 2.92–3.04 on 24,
4.27–4.38 on 84; chosen).

The verdict run: the native arena at dev opt-level 3 under `quiet --pin 2` (started with 0.9 of
16 cores busy, load 0.2, pinned to cores 7 and 10; everything else kept 0.7 cores busy) and the
WASM arena likewise (0.4 cores busy, load 0.2, cores 13 and 14). Core Ultra 9 275HX, Rust
1.100.0, Node 24.22.1, Bevy 0.20.1, three.js `b529cbbda2`, PlayCanvas `9b2191916`. Medians ±
MAD in ns/vertex, 15 interleaved samples of about 20 ms each. The previous columns are the
frozen out-of-line triangle pass; meshes of 48 vertices and more with a verified layout take
the grid traversal in the current columns, as cloth does.

| Mesh | Vertices | Native previous | Native current | Bevy | WASM previous | WASM current | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Open strip | 6 | 3.612 ± 0.046 | **2.489** ± 0.078 | 3.394 ± 0.105 | 3.176 ± 0.004 | **3.052** ± 0.001 | 37.091 ± 0.080 | 8.128 ± 0.002 |
| Narrow strip | 24 | 3.120 ± 0.068 | **2.796** ± 0.066 | 3.097 ± 0.018 | 3.816 ± 0.001 | **3.052** ± 0.000 | 40.692 ± 0.010 | 12.193 ± 0.020 |
| Reversed strip | 48 | 4.421 ± 0.125 | **3.881** ± 0.038 | 4.480 ± 0.133 | 5.085 ± 0.004 | **3.818** ± 0.002 | 61.040 ± 0.034 | 15.256 ± 0.011 |
| Open strip | 84 | 4.701 ± 0.060 | **4.416** ± 0.093 | 4.721 ± 0.048 | 5.808 ± 0.003 | **3.488** ± 0.000 | 58.294 ± 0.180 | 13.950 ± 0.011 |
| Reversed tube | 320 | 5.355 ± 0.071 | **4.625** ± 0.067 | 5.424 ± 0.149 | 6.089 ± 0.002 | **4.881** ± 0.003 | 78.130 ± 0.024 | 19.552 ± 0.007 |
| Closed tube | 3,840 | 5.561 ± 0.129 | **5.233** ± 0.085 | 5.660 ± 0.110 | 6.496 ± 0.009 | **4.042** ± 0.002 | 78.086 ± 0.046 | 20.338 ± 0.008 |
| Shuffled tube | 3,840 | 6.096 ± 0.097 | 6.114 ± 0.089 | 6.095 ± 0.150 | 6.510 ± 0.001 | 6.513 ± 0.006 | 81.348 ± 0.085 | 20.343 ± 0.011 |
| Shuffled strip | 84 | 4.504 ± 0.103 | **4.138** ± 0.064 | 4.541 ± 0.078 | 4.675 ± 0.001 | **4.627** ± 0.011 | 69.681 ± 0.126 | 14.023 ± 0.071 |

Every native row now leads Bevy except the shuffled 3,840-vertex tube, a tie (6.114 ± 0.089
against 6.095 ± 0.150): too large for the stack rows, it takes the 12-byte pass whose scatter
is instruction for instruction Bevy's, and a heap array of padded rows would be per-frame
scratch, which this write-up's first session ruled out. Cloth only meets that path when a
panel's triangle order fails the grid check. Every WASM row leads both engines by 3× or more.

## The shuffled tube: a lane cross and 8-byte corner updates (sub-dove-ey4s, 2026-11-25)

The ledger had the shuffled 3,840-vertex tube at parity with Bevy (6.114 ± 0.089 against 6.095 ±
0.150 ns/vertex): a panel whose triangle order fails the grid check takes the 12-byte triangle
pass. Disassembled from the timed binary, that pass and the Bevy port were the same
instructions, not just similar ones. Per triangle both ran 71: 24 `movss`, 9 `subss`, 9 `addss`,
6 `mulss`, 7 `cmp`, 6 `jbe`, 4 `mov`, 3 `lea`, a `movaps`, the induction `add` and `jne`. They
differed only in the order of a corner's three load-add-store updates. Parity was the expected
outcome; a faster form needs less work per triangle.

`wide_vertex_normals` (`vec.rs`) now does that work in SSE2 lanes on x86-64. Each corner is
loaded as an 8-byte pair and a 4-byte `z` joined by one `movlhps`. The cross product is
`(u * v.yzx - u.yzx * v).yzx`, three shuffles where rotating both factors takes four. Each
corner's sum is updated as one 8-byte load, add and store for `x, y` and one scalar update for
`z`. Every lane does the products, differences and sums of `cross` and `add` in the same order,
so the bits are the scalar pass's. `every_pass_sums_to_the_scalar_bits` checks the lane pass,
both padded tiers and `vertex_normals` against the scalar pass on 1–160-vertex meshes and on
1,000 and 4,099 vertices, with signed zeros, 1e-30, `f32::MAX`, infinities and NaNs among the
corners. The arena checks every fixture against the frozen pass and the f64 reference. Per
triangle the loop is now 59 instructions (8 `movss`, 6 `movsd`, 3 `movlps`, 3 `movlhps`, 3
`shufps`, 3 `subps`, 3 `addps`, 3 `addss`, 2 `mulps`, 2 `movaps`, and the same 7 `cmp`, 6 `jbe`,
4 `mov`, 4 `lea`, `add` and `jne`). Its memory operations drop from 30 to 21: positions from 9
loads to 6, sums from 9 loads and 9 stores to 6 and 6.

The same lanes replaced the padded stack rows for small meshes on x86-64. The lane pass beat them
on the 6-, 24- and shuffled 84-vertex meshes in all six runs of two sessions (in the table below,
2.247 against 2.463, 2.575 against 2.690 and 3.855 against 4.030 ns/vertex), so `vertex_normals`
keeps the padded rows only for targets without the lane pass (not x86-64, not V8). Putting the
lane cross inside the padded rows instead (one `addps` per corner on a `[x, y, z, 0]` row) was
slower than the scalar padded rows on 6 and 24 vertices (2.838 against 2.433, 3.003 against
2.662) and was dropped.

Native, Core Ultra 9 275HX, dev opt-level 3, 15 interleaved samples of about 20 ms under `quiet
--pin 2` on cores 6 and 9 (2.6 of 16 cores busy before; 5.7 elsewhere while it ran), in
ns/vertex. *Previous* is the out-of-line triangle pass of rice-t7kz's arena, *scalar* the
production before this session (padded rows to 128 vertices, the 12-byte scalar scatter beyond),
*current* this session's. Meshes of 48 vertices and more with a verified layout take the grid
traversal in both:

| Mesh | Vertices | Previous | Scalar (before) | Current | Bevy |
|---|---:|---:|---:|---:|---:|
| Open strip | 6 | 3.534 ± 0.039 | 2.463 ± 0.036 | **2.247** ± 0.030 | 3.372 ± 0.034 |
| Narrow strip | 24 | 3.051 ± 0.040 | 2.690 ± 0.025 | **2.575** ± 0.009 | 3.042 ± 0.024 |
| Reversed strip | 48 | 4.367 ± 0.044 | 3.796 ± 0.036 | **3.794** ± 0.025 | 4.387 ± 0.043 |
| Open strip | 84 | 4.632 ± 0.038 | 4.388 ± 0.060 | **4.332** ± 0.056 | 4.595 ± 0.036 |
| Reversed tube | 320 | 5.437 ± 0.125 | 4.657 ± 0.110 | **4.660** ± 0.085 | 5.428 ± 0.107 |
| Closed tube | 3,840 | 5.549 ± 0.056 | 5.192 ± 0.048 | **5.214** ± 0.063 | 5.585 ± 0.049 |
| Shuffled tube | 3,840 | 5.910 ± 0.059 | 5.908 ± 0.052 | **4.892** ± 0.022 | 6.014 ± 0.059 |
| Shuffled strip | 84 | 4.441 ± 0.031 | 4.030 ± 0.026 | **3.855** ± 0.032 | 4.428 ± 0.027 |

Two more runs in the same session kept every row ahead of Bevy. The shuffled tube read 5.407 ±
0.154 and 5.101 ± 0.134 against Bevy's 6.293 ± 0.138 and 6.285 ± 0.129 (scalar 6.572 and 6.613).
In an earlier session (cores 4 and 6, 5.5 cores busy elsewhere) it read 5.573, 5.185 and 5.530
against 6.689, 6.434 and 6.619. The shuffled tube now leads Bevy by 14–19% in all six runs, and
every other native row led in all three runs of the final session; the grid rows do not take
this pass. WASM keeps the scalar pass, so the table above still applies there.

Not built: the normalization after the scatter is still a scalar loop, a `sqrtss` and a `divss`
per vertex (5.40 cycles, about 1.1 ns of the tube's 4.9). LLVM does not vectorize the in-place
`normalize_or` loop: over contiguous 12-byte vectors an in-place loop took 1.13–1.31 ns a vector
(after the copy that refills it), where the same loop writing elsewhere vectorizes at
0.59–0.60. A four-wide in-place normalization (three 16-byte loads, a 3-way transpose, one
`sqrtps` and `divps`) would take most of that.
