# Hull index

## Whole-query numbers and the node test against Bevy (rug-pzd4, 2026-11-24)

`HullIndex` answers `clear` (does a segment pass through any hull) for sight lines, a blow's
reach and climbing, once per query per tick. It was recorded as done with no numbers. This
pass measures the whole query against a three-mesh-bvh binary BVH and against what a Bevy app
does without a BVH, and measures the four-box node test against Bevy's `RayCast3d`. The kernel
is unchanged: nothing below beat it, and the audit found no materially better published
traversal for this query at these scene sizes.

**The whole query leads every competitor on every native and WASM row.** On WASM, axis/1,024
leads only within the combined MAD. **The node test alone is below the bar on short packets.**
With one box per ray, production costs 11.038 ns to Bevy's 2.281. With eight boxes per ray and
the setup timed, it costs 2.395 to 1.634. The index never runs those shapes, but the rows stand
as measured.

### What the index is, against current practice

`HullIndex::new` builds a binary tree by binned SAH (12 bins per axis, leaves of up to four
hulls, median splits past 32 levels). It then collapses the tree into four-child nodes by
repeatedly opening the largest-area inner child (Wald, Benthin and Boulos 2008, *Getting Rid
of Packets*). Each node stores its four child boxes as structure-of-arrays rows, one SIMD lane
per child. A packed order for each of the eight direction octants visits the nearer children
first without sorting during traversal. The node test pads the ray interval (Ize 2013, *Robust
BVH Ray Traversal*). Lanes whose interval underflows, overflows or touches t = 0 are retried
with the exact leaf arithmetic. The query uses a fixed 192-entry stack and returns at the
first exact leaf hit (`Segment::crosses`).

This is the single-ray BVH4 design of Embree's kernels: SAH-built wide nodes with SoA child
bounds, a conservative SIMD slab test against four children, and an early exit for an occlusion
query. Embree's occluded kernel does not order children at all; the index's octant order costs
no sort. The literature the slice named does not offer a better design for these queries:

- Ylitie, Karras and Laine 2017 (*Efficient Incoherent Ray Traversal on GPUs Through
  Compressed Wide BVHs*) and Benthin et al. 2018 (*Compressed-Leaf Bounding Volume
  Hierarchies*) quantize child boxes to 8 bits relative to their parent. That cuts node
  memory 3–4× and pays off when nodes miss the cache. An 8,192-hull scene has about a
  thousand four-child nodes of 140 bytes, under 200 KB, which stays in L2. Decoding would
  add work to every node test and change nothing the leaves decide.
- Fuetterling et al. 2017 (*Accelerated Single Ray Tracing for Wide Vector Units*) use 8- and
  16-wide nodes with AVX2/AVX-512 sorting networks. Integra's baseline is SSE2 natively and
  SIMD128 in WASM, both four lanes wide, so a four-child node fills the vector.
- Áfra and Szirmay-Kalos 2014 (*Stackless Multi-BVH Traversal for CPU, MIC and GPU Ray
  Tracing*) remove the stack for hardware where it is scarce. On a CPU the fixed stack sits in
  L1, and a stackless restart needs parent links and repeats node tests.

### Competitors

- **three-mesh-bvh** (gkjohnson/three-mesh-bvh, `src/core`), ported to Rust in
  `bench/src/bin/ray_box/binary.rs` as its defaults build it: `strategy: CENTER` (split at the
  middle of the centroid bounds' longest edge), `targetLeafSize: 10`, `maxDepth: 40`, and
  depth-first 32-byte nodes. The query follows `raycastFirst`'s order (the child on the ray's
  side of the split axis first) with `intersectsNodeBounds` as the node test, and ends at the
  first exact hit as an any-hit cast does. The port computes the reciprocal direction once per
  ray, which favours it: the library divides at every node. Its node boxes are padded by
  1e-3 at build so rounding cannot cull a crossed hull. The leaves run the same exact test as
  the index. The port is also what runs in the WASM table, since the JS library's exact tests
  are triangle and object casts with another contract.
- **Bevy** has no BVH. bevy_picking's ray-cast backend walks every entity, culls it with
  `RayCast3d::aabb_intersection_at` on its `Aabb3d`, and runs the exact test on survivors.
  `bevy_scan` does exactly that over the hulls, with Bevy's real types.
- **Brute force** is `Segment::clear_of` on every hull, the answer every engine must give.

Every engine must match brute force on each of the 4,096 lines of a scene before that scene
is timed. The scenes are random 1 × 4 × 1 m boxes across a 200 × 20 × 200 m area with lines
of three kinds: long lines across the whole area, short sight lines between neighbours (up
to 8 m), and level axis-parallel lines along x or z (two zero direction axes).

### Tables

2026-11-24, Core Ultra 9 275HX, Rust 1.100.0 release arena (thin LTO, one codegen unit).
Native uses thread CPU time, 21 interleaved samples of at least 20 ms. Native ran under
`quiet --pin 2` on cores 9 and 15; before it started, 3.0 of 16 cores were busy (load 3.7),
and the rest of the machine kept 2.5 cores busy while it ran. Medians ± MAD in ns per line;
the clear column is the count of clear lines.

| Lines | Hulls | Clear | `HullIndex` | three-mesh-bvh port | Bevy scan | Brute force |
|---|---:|---:|---:|---:|---:|---:|
| long | 1,024 | 2,351 of 4,096 | 319.968 ± 12.282 | 559.794 ± 23.355 | 1,158.610 ± 38.682 | 1,740.547 ± 74.430 |
| short | 1,024 | 4,029 of 4,096 | 60.215 ± 2.225 | 99.772 ± 2.529 | 1,451.497 ± 47.789 | 883.167 ± 16.907 |
| axis | 1,024 | 3,848 of 4,096 | 82.101 ± 4.844 | 122.114 ± 7.990 | 1,636.657 ± 158.298 | 925.892 ± 63.287 |
| long | 8,192 | 523 of 4,096 | 364.021 ± 11.472 | 577.389 ± 30.579 | 3,847.848 ± 202.070 | 4,507.686 ± 128.483 |
| short | 8,192 | 3,633 of 4,096 | 100.504 ± 4.294 | 154.369 ± 4.728 | 10,964.385 ± 350.411 | 7,772.251 ± 186.026 |
| axis | 8,192 | 2,822 of 4,096 | 139.377 ± 8.951 | 172.436 ± 5.603 | 9,841.432 ± 242.162 | 7,093.654 ± 345.934 |

WASM SIMD128 in Node 24.22.1, the same scenes built in the module, timed by
`bench/js/ray_box_hierarchy.mjs` with 11 interleaved wall-clock samples of at least 50 ms.
It ran under `quiet --pin 2` on cores 12 and 13; before it started, 1.1 of 16 cores were busy
(load 2.1), and the rest of the machine kept 2.3 cores busy while it ran.

| Lines | Hulls | Clear | `HullIndex` | three-mesh-bvh port | Brute force |
|---|---:|---:|---:|---:|---:|
| long | 1,024 | 2,351 of 4,096 | 427.103 ± 11.044 | 757.647 ± 19.772 | 1,740.565 ± 25.103 |
| short | 1,024 | 4,029 of 4,096 | 93.202 ± 2.923 | 157.609 ± 11.827 | 1,077.141 ± 23.667 |
| axis | 1,024 | 3,848 of 4,096 | 108.036 ± 12.698 | 119.756 ± 6.281 | 1,026.090 ± 42.561 |
| long | 8,192 | 523 of 4,096 | 542.647 ± 41.538 | 792.126 ± 21.833 | 5,330.655 ± 349.792 |
| short | 8,192 | 3,633 of 4,096 | 142.021 ± 5.452 | 225.498 ± 3.527 | 9,364.826 ± 424.772 |
| axis | 8,192 | 2,822 of 4,096 | 189.266 ± 5.543 | 214.722 ± 15.984 | 8,777.417 ± 641.477 |

The index leads the binary BVH by 1.2–1.8× natively and 1.1–1.8× in WASM. It leads the
linear scans by 3.6–109×. Axis-parallel lines narrow the gap most, and in WASM axis/1,024 leads
only within the combined MAD. Those lines take the parallel-axis inside test on two of three
axes; the binary port rejects their nodes after two slabs.

The node test, from the same native run, in ns per box. Each ray tests a list of boxes ahead of
it, a given percentage of them hit, either with its setup retained or timed. Production tests
boxes four to a packet. *Previous* is the scalar test the packet replaced, frozen in
`ray_box/previous.rs`. *Normalized* is a candidate that normalizes the direction first.

| Mode | Boxes per ray | Hits | Previous | Production | Bevy | Normalized |
|---|---:|---|---:|---:|---:|---:|
| Retained ray | 1,000 | 0% | 8.794 ± 0.283 | 0.966 ± 0.053 | 1.615 ± 0.053 | 3.983 ± 0.135 |
| Setup + query | 1,000 | 0% | 8.986 ± 0.304 | 1.030 ± 0.047 | 1.511 ± 0.135 | 4.050 ± 0.136 |
| Retained ray | 1,000 | 50% | 8.648 ± 0.391 | 1.013 ± 0.051 | 1.778 ± 0.086 | 4.141 ± 0.194 |
| Setup + query | 1,000 | 50% | 8.780 ± 0.515 | 1.086 ± 0.074 | 1.571 ± 0.151 | 4.171 ± 0.261 |
| Retained ray | 1,000 | 100% | 7.631 ± 0.176 | 1.065 ± 0.073 | 1.843 ± 0.108 | 4.148 ± 0.123 |
| Setup + query | 1,000 | 100% | 7.651 ± 0.176 | 1.057 ± 0.076 | 1.582 ± 0.164 | 4.164 ± 0.217 |
| Retained ray | 8 | 50% | 6.657 ± 0.222 | 1.654 ± 0.044 | 1.677 ± 0.051 | 3.856 ± 0.095 |
| Setup + query | 8 | 50% | 6.747 ± 0.172 | 2.395 ± 0.057 | 1.634 ± 0.032 | 4.186 ± 0.076 |
| Retained ray | 1 | 50% | 12.133 ± 0.281 | 11.038 ± 0.213 | 2.281 ± 0.052 | 4.281 ± 0.159 |
| Setup + query | 1 | 50% | 16.751 ± 0.972 | 16.822 ± 0.580 | 2.766 ± 0.145 | 7.832 ± 0.429 |
| Retained ray, axis-parallel | 1,000 | 50% | 4.479 ± 0.273 | 0.942 ± 0.060 | 1.685 ± 0.158 | 4.034 ± 0.234 |
| Setup + query, axis-parallel | 1,000 | 50% | 4.677 ± 0.310 | 0.993 ± 0.047 | 1.631 ± 0.164 | 4.115 ± 0.219 |

With 1,000 boxes per ray, the packet test leads Bevy by 1.5–1.8×. It ties at eight boxes
with the setup retained and loses at eight with the setup timed and at one box per ray. One
box still costs a whole four-lane packet, and `Slabs::new` computes its three reciprocals as
scalar divisions and classifies them before the first test, against one packed reciprocal in
`RayCast3d::new`. That explains the setup rows (about 5.8 ns of setup against 0.5) but not all
of the 11 ns retained cost at one box, which was not traced further. In the index a ray always
meets a whole node and amortizes its setup over the traversal, and scenes of up to
`HullIndex::LEAF` hulls skip the tree for brute force. That is why the whole-query table is
the verdict for callers. Bevy's boxes here are its own `Aabb3d`, prepared outside timing like
the packets.

### Reproduce

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "ray-box-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/ray_box/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "ray_box"
path = "$PWD/bench/src/bin/ray_box.rs"
[dependencies]
integra-kernel = { path = "$PWD/crates/kernel" }
integra-spatial = { path = "$PWD/crates/spatial" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
bevy_shape = "=0.20.1"
[profile.release]
codegen-units = 1
lto = "thin"
EOF
cargo run --release --manifest-path "$arena/Cargo.toml" --bin ray_box
RUSTFLAGS="-C target-feature=+simd128" \
  cargo build --release --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
node bench/js/ray_box_hierarchy.mjs "$arena/target/wasm32-unknown-unknown/release/ray_box_arena.wasm"
```

## The node test's one-box cost traced, a leaner packet, a one-box test and a screened leaf (shore-fwnj, 2026-11-25)

*Below the bar* held the node test at 11.038 ns per box against Bevy's 2.281 with one box per
ray, and 2.395 against 1.634 with eight boxes and the setup timed; the rest of the one-box cost
"was not traced". This pass traces it with hardware counters, fixes the bench's share of it,
rebuilds the node test (same decision on every lane), adds a one-box test with the packet's
decisions, and gives the one-box test a caller in the index. **Every 1,000-box and eight-box
row now leads Bevy by 1.5–2.0× natively, and every V8 row leads three.js and PlayCanvas; the
whole query is 7–25% faster than before natively and 0–13% in V8. One box per ray still trails
raw Bevy natively: by 3.7% with the ray retained, 1.7× with the setup timed.**

### Where the 11 ns went

Counted with `perf_event_open` from the process itself (user space; this VM exposes the
Ice Lake PMU), one core, minimum of five runs, per ray at one box per ray (2,048 rays):

| Loop | Instructions | Cycles | Store-forward blocks |
|---|---:|---:|---:|
| production packet, the bench's loop as shipped | 167 | 42.4 | 0 |
| the same, the loop compiled per setup mode | 121 | 35.0 | 0 |
| the packet arithmetic alone, no dispatch | 80 | 22.6–32 | 0 |
| Bevy `RayCast3d`, either loop | 65 | 18.0 | 0 |
| production packet, setup timed, per-mode loop | 223 | 79.7 | 2.0 |
| Bevy, setup timed | 64 | 25.4 | 0 |

- **The bench's loop shape (a bench artifact, fixed).** `query` was one function for every
  engine with a runtime `setup` flag and `setup.then(..)` / `unwrap_or(&r.new)` choosing the ray.
  Bevy's loop is small enough for LLVM to unswitch on `setup`; production's is not, so LLVM
  selects each of fifteen `Slabs` field addresses by `cmov` per ray, spills them and loads every
  field through them: 46 instructions per ray that only production paid. Each engine and setup
  mode is now its own loop (`fn engine<const SETUP: bool>`). Quiet, the frozen packet costs
  15.041 ns per box in the old loop shape and 6.866 in the new one; Bevy 4.668 and 4.443.
- **Counting hits.** `count_ones` on a mask is a dozen instructions on baseline x86-64 (no
  POPCNT); the packet engines now count with a nibble table. Production never counts.
- **Production's own cost at one box.** `mask` dispatched exact rays, then parallel ones, then
  looped over lanes to retry, and classified both distances in 13 instructions: 30 instructions
  over the arithmetic. And one box still costs four lanes of floating point: ports 0 and 1 carry
  48 µops per ray (39 for the leaner packet below) against Bevy's 24
  (`UOPS_DISPATCHED.PORT_0/1`), so no packet can match a one-box test at one box.
- **Setup.** `Slabs::new` divided three scalars and classified them with seven branches (about
  100 instructions), and wrote `origin` and `inv` as scalars that the first packet read back as
  16-byte vectors: two `LD_BLOCKS.STORE_FORWARD` per ray.
- **Not the cause.** No FP assist (`ASSISTS.ANY` 0: the padding lanes repeat the last box, never
  a subnormal or NaN), no mispredicted branch (≈0 per ray), every hot call inlined.
- **In the index**, `hit` cleared its 1.5 KB traversal stack with a `memset` call on every
  query, before the first node test.

### What changed

`crates/spatial/src/slabs.rs`:

- `Slabs::new` divides once, packed (`divps`, `f32x4.div`: the same correctly rounded quotients),
  and classifies with vector compares and one movemask each. Every field is written by one store
  of its full width, so nothing stalls a load right after setup. It also stores each axis of the
  origin and the inverse broadcast to four lanes, which the packet takes as memory operands.
- The bounds are folded once per ray: a lane that is not retried has normal near and far
  distances, so `far >= 0 && far > start` is `far > start` with a negative start raised to 0, and
  `near < end` is `near <= end.next_down()`, merged into the far bound's minimum:
  `near <= min(far * FAR_PAD, end⁻) && far > start⁺`. Two compares instead of four.
- The packet starts its reductions from the x slab (`max(-inf, x)` is `x` for `maxps` and IEEE
  `max` alike, NaN included), classifies with `(bits << 1) + 0x7f00_0000 < 0x7e00_0000` (three
  operations a distance), folds exact rays into the retry mask (`exact` is `0b1111` or 0), retries
  out of line, and takes the node's valid lanes (`mask(boxes, valid)`), so a padding lane is never
  retried. In WASM the bound's minimum is `f32x4.pmin(end, x)`, `minps(x, end)` as natively: V8
  lowers `f32x4.min`, which also orders signed zeros, to eight instructions.
- `Slabs::crosses` tests one box with its axes in lanes: the same arithmetic as a packet lane,
  the reductions in the packet's operand order (`maxss`/`minss`, so NaN, signed zeros and retried
  lanes decide alike); a parallel axis enters as the packet's starting bound, with its inside
  test. It returns the packet lane's decision; retried lanes and exact rays take the packet.

`crates/spatial/src/lib.rs`, `HullIndex::hit` only: `mask` with the node's valid lanes; the stack
left uninitialized (`MaybeUninit`, every entry below `top` written by its push); and, for a ray
along no axis on x86-64 (`Slabs::screens`), each box hull of a leaf screened by `crosses` before
its exact test. A box hull the line crosses has its exact `Aabb::ray` interval within the line,
which the node test never culls, so the screen changes no answer; it spares a long line most of
its leaf hulls' exact intervals. Along an axis the line's own box culls as well; in WASM V8's
min/max lowering makes the screen cost what it saves (short lines 5–6% slower), so it is off.

### Checks

- Decisions: production's packet (every subset of valid lanes) and `crosses` against the frozen
  previous packet (`ray_box/packet.rs`), lane for lane, on rays and boxes of every kind
  (`ray_box/cases.rs`: rays random over all exponents, axis-parallel, zero, NaN and infinite
  components, non-finite origins; boxes grazing a corner at t = 0 and beyond, around the origin,
  along the ray, inverted, NaN and infinite bounds; starts and ends from NaN to infinity):
  200,000,000 lanes natively (31.7 million of them retried by the old packet; of the 50 million
  packets, 10.2 million on rays it took straight to the exact test and 14.5 million on parallel
  rays), 40,000,000 lanes in WASM (`identity`), all identical. The bench runs 4,000,000 lanes before timing and `ray_box.mjs` 1,000,000.
- The whole query against the frozen crate: every line of the six scenes identical, native and
  WASM; every engine agrees with brute force before timing.
- `cargo test -p integra-spatial` (27, with new tests: a single box against its lane, retried
  lanes, exact rays and inverted, NaN and infinite boxes); `cargo clippy -p integra-spatial
  --all-targets` clean; the game's `combat::weapons::frames` (pinned weapon and monster trace
  digests), `world::solids`, `villages::watch`, `npcs::packs`, `prediction` and `cues`: 26 pass,
  no digest moved. The cross-build `spatial_hashes` comparison was not run.

### Tables

11th Gen Core i9-11900H (8 cores, 16 threads, WSL2), Rust 1.100.0 release arena (thin LTO, one
codegen unit), Node 24.22.1. Every table ran under `quiet --pin 2` on cores 14 and 15 (13 and 15
for the V8 whole query) with 0.0–0.3 of 16 cores busy before it and 0.3 cores busy elsewhere
while it ran. Native: thread CPU time, 21 interleaved samples of at least 20 ms; V8: wall time,
21 (node test) or 11 (whole query) interleaved samples. Medians ± MAD.

The node test, ns per box. *Previous* is the frozen production packet; *one box* is `crosses`;
*Bevy guarded* is `RayCast3d`'s arithmetic on its own types held to integra's contract (Ize's
far padding, the strict start and end, the exact interval for a box whose entry or exit is not a
normal float: `ray_box/guarded.rs`).

| Mode | Boxes | Hits | Previous | Production | One box | Bevy | Bevy guarded |
|---|---:|---|---:|---:|---:|---:|---:|
| Retained | 1,000 | 0% | 1.321 ± 0.040 | **1.084 ± 0.019** | 2.951 ± 0.034 | 2.087 ± 0.030 | 3.609 ± 0.052 |
| Setup + query | 1,000 | 0% | 1.239 ± 0.026 | **1.056 ± 0.017** | 3.041 ± 0.055 | 1.817 ± 0.039 | 3.299 ± 0.053 |
| Retained | 1,000 | 50% | 1.274 ± 0.007 | **1.064 ± 0.010** | 2.945 ± 0.030 | 2.072 ± 0.018 | 3.401 ± 0.023 |
| Setup + query | 1,000 | 50% | 1.236 ± 0.012 | **1.060 ± 0.009** | 3.063 ± 0.033 | 1.798 ± 0.011 | 3.341 ± 0.032 |
| Retained | 1,000 | 100% | 1.281 ± 0.011 | **1.066 ± 0.011** | 2.931 ± 0.031 | 2.066 ± 0.021 | 3.072 ± 0.033 |
| Setup + query | 1,000 | 100% | 1.244 ± 0.014 | **1.062 ± 0.008** | 3.087 ± 0.028 | 1.809 ± 0.013 | 3.327 ± 0.023 |
| Retained | 8 | 50% | 1.344 ± 0.013 | **1.123 ± 0.009** | 2.961 ± 0.019 | 2.276 ± 0.020 | 2.845 ± 0.018 |
| Setup + query | 8 | 50% | 2.559 ± 0.012 | **1.371 ± 0.011** | 3.457 ± 0.036 | 2.111 ± 0.024 | 3.592 ± 0.022 |
| Retained | 1 | 50% | 5.950 ± 0.034 | 6.796 ± 0.093 | 3.855 ± 0.024 | **3.716 ± 0.044** | 4.003 ± 0.063 |
| Setup + query | 1 | 50% | 17.240 ± 0.106 | 7.265 ± 0.044 | 6.287 ± 0.041 | **3.753 ± 0.025** | 5.189 ± 0.026 |
| Retained, axis-parallel | 1,000 | 50% | 1.427 ± 0.018 | **1.112 ± 0.014** | 3.862 ± 0.030 | 2.088 ± 0.021 | 4.465 ± 0.091 |
| Setup + query, axis-parallel | 1,000 | 50% | 1.421 ± 0.010 | **1.107 ± 0.011** | 4.020 ± 0.039 | 1.808 ± 0.011 | 4.612 ± 0.034 |

The packet leads Bevy by 1.5–2.0× wherever a ray meets more than one box, setup timed or not,
and takes 14–46% less time than the previous packet. At one box per ray production's answer is
`crosses`: 35% faster than the previous packet retained and 64% with the setup timed, ahead of
Bevy at the same guarantee retained (3.855 against 4.003), but 3.7% behind raw Bevy retained
and 1.68× with the setup timed (1.21× behind Bevy guarded). The setup is the gap: integra classifies the ray once
(no direction, an inverse that is not normal, an origin that is not finite take every box to the
exact interval, which identical decisions need), pads both bounds and broadcasts six lanes
(about 57 instructions); `RayCast3d::new` is one division. The packet with one box per retained
ray is 14% slower than before: 2,048 retained rays each hold a 256-byte `Slabs` (four cache lines)
where the old one held 76, and a packet touches three of them. In the index the ray is a stack
local, hot for every node.

The whole query, ns per line (the bench's hierarchy section, same run):

| Lines | Hulls | Clear | `HullIndex` | three-mesh-bvh port | Bevy scan | Brute force |
|---|---:|---:|---:|---:|---:|---:|
| long | 1,024 | 2,351 of 4,096 | **245.572 ± 1.317** | 590.242 ± 3.267 | 1,718.272 ± 24.210 | 2,054.304 ± 18.313 |
| short | 1,024 | 4,029 of 4,096 | **49.676 ± 0.507** | 104.869 ± 0.807 | 2,218.890 ± 22.928 | 1,433.523 ± 23.644 |
| axis | 1,024 | 3,848 of 4,096 | **72.057 ± 0.690** | 120.189 ± 1.471 | 2,175.927 ± 14.677 | 1,397.158 ± 14.109 |
| long | 8,192 | 523 of 4,096 | **287.140 ± 2.259** | 583.736 ± 5.746 | 5,542.252 ± 61.561 | 5,438.661 ± 81.236 |
| short | 8,192 | 3,633 of 4,096 | **90.043 ± 1.059** | 168.693 ± 1.595 | 16,811.850 ± 140.273 | 11,611.026 ± 194.778 |
| axis | 8,192 | 2,822 of 4,096 | **132.308 ± 2.183** | 192.736 ± 1.565 | 14,455.524 ± 95.129 | 10,070.291 ± 60.695 |

Against the frozen crate, interleaved in one process (a copy of the crate before this pass under
another name; the arena below), ns per line:

| Lines | Hulls | Before | Now | Now ÷ before |
|---|---:|---:|---:|---:|
| long | 1,024 | 324.267 ± 2.409 | 244.052 ± 2.498 | 0.753 |
| short | 1,024 | 58.444 ± 1.098 | 46.852 ± 0.393 | 0.802 |
| axis | 1,024 | 78.610 ± 1.087 | 70.846 ± 0.945 | 0.901 |
| long | 8,192 | 353.459 ± 3.393 | 289.443 ± 3.664 | 0.819 |
| short | 8,192 | 99.150 ± 0.886 | 87.140 ± 0.816 | 0.879 |
| axis | 8,192 | 137.732 ± 0.803 | 127.842 ± 1.242 | 0.928 |

The node test, V8 (WASM SIMD128), ns per box. three.js and PlayCanvas keep no prepared ray
(three.js divides per box), so they appear in the retained rows only.

| Mode | Boxes | Hits | Previous | Production | One box | three.js | PlayCanvas |
|---|---:|---|---:|---:|---:|---:|---:|
| Retained | 1,000 | 0% | 3.209 ± 0.037 | **3.027 ± 0.034** | 8.906 ± 0.103 | 10.824 ± 0.286 | 99.192 ± 2.171 |
| Setup + query | 1,000 | 0% | 3.042 ± 0.045 | **2.999 ± 0.032** | 8.767 ± 0.095 | | |
| Retained | 1,000 | 50% | 3.166 ± 0.012 | **3.049 ± 0.032** | 8.984 ± 0.123 | 12.494 ± 0.157 | 101.331 ± 1.063 |
| Setup + query | 1,000 | 50% | 3.026 ± 0.032 | **3.027 ± 0.085** | 8.744 ± 0.094 | | |
| Retained | 1,000 | 100% | 3.165 ± 0.022 | **3.032 ± 0.032** | 8.833 ± 0.103 | 14.413 ± 0.178 | 107.409 ± 2.689 |
| Setup + query | 1,000 | 100% | 3.028 ± 0.028 | **2.996 ± 0.035** | 8.703 ± 0.086 | | |
| Retained | 8 | 50% | 3.231 ± 0.015 | **3.115 ± 0.056** | 8.930 ± 0.119 | 11.241 ± 0.141 | 98.260 ± 1.810 |
| Setup + query | 8 | 50% | 4.849 ± 0.019 | **3.550 ± 0.020** | 9.231 ± 0.049 | | |
| Retained | 1 | 50% | 13.318 ± 0.119 | 12.743 ± 0.162 | **10.084 ± 0.124** | 15.007 ± 0.193 | 100.414 ± 2.194 |
| Setup + query | 1 | 50% | 27.109 ± 0.198 | 16.223 ± 0.196 | **13.403 ± 0.100** | | |
| Retained, axis-parallel | 1,000 | 50% | 2.613 ± 0.023 | **2.448 ± 0.036** | 10.401 ± 0.141 | 13.086 ± 0.254 | 71.869 ± 1.668 |
| Setup + query, axis-parallel | 1,000 | 50% | 2.522 ± 0.034 | **2.371 ± 0.024** | 10.881 ± 0.081 | | |

Production matches or beats the previous packet on every V8 row (setup 1,000/50% is level) and
leads three.js and PlayCanvas on every row (3.6–5.3× three.js wherever a ray meets more than one
box; at one box `crosses` 10.084 against 15.007). V8 lowers `crosses`' IEEE minima and maxima
to eight instructions each, which is why it is slower per box than the packet there.

The whole query in V8, ns per line: the bench's table, then against the frozen crate in one
module (`clear` of both indexes interleaved):

| Lines | Hulls | `HullIndex` | three-mesh-bvh port | Brute force | Before | Now ÷ before |
|---|---:|---:|---:|---:|---:|---:|
| long | 1,024 | **436.300 ± 5.122** | 844.870 ± 15.400 | 2,303.432 ± 41.176 | 444.805 ± 3.398 | 443.355 ± 6.533 (0.997) |
| short | 1,024 | **80.227 ± 0.656** | 161.912 ± 0.959 | 1,747.245 ± 12.713 | 91.448 ± 1.077 | 79.721 ± 1.588 (0.872) |
| axis | 1,024 | **102.461 ± 0.685** | 145.434 ± 1.325 | 1,712.318 ± 25.885 | 110.324 ± 0.892 | 102.407 ± 0.439 (0.928) |
| long | 8,192 | **478.888 ± 2.400** | 832.257 ± 10.862 | 6,049.832 ± 42.263 | 481.455 ± 3.817 | 476.663 ± 5.773 (0.990) |
| short | 8,192 | **137.035 ± 0.584** | 253.028 ± 1.226 | 13,274.217 ± 168.911 | 146.346 ± 2.005 | 135.671 ± 1.311 (0.927) |
| axis | 8,192 | **179.903 ± 1.058** | 232.764 ± 4.556 | 11,506.143 ± 216.655 | 191.897 ± 2.165 | 179.198 ± 2.054 (0.934) |

Axis/1,024, which led the port only within the combined MAD in rug-pzd4's table, now leads by
1.42×.

### Survey and candidates

- **Williams, Barrus, Morley and Shirley 2005** (*An Efficient and Robust Ray–Box Intersection
  Algorithm*, JGT 10(1)): bounds selected by the direction's sign, so each axis needs no
  min/max. Bevy, three-mesh-bvh and Embree's node test use it. On inverted or NaN-bounded boxes it
  decides differently from the min/max form production has always used, so it cannot keep every
  decision; at integra's contract on one box it is the *Bevy guarded* column (4.003 retained
  against `crosses`' 3.855).
- **Ize 2013** (*Robust BVH Ray Traversal*, JCGT 2(2), revised 2015): the far distance stretched
  by 1 + 2γ. Kept, applied once after the reduction: multiplication by a positive constant is
  monotone, so it commutes with the minimum over axes. The exact retry covers what a relative
  bound cannot: zero, subnormal, infinite and NaN distances.
- **Majercik, Crassin, Shirley and McGuire 2018** (*A Ray-Box Intersection Algorithm and
  Efficient Dynamic Voxel Rendering*, JCGT 7(3)): for an axis-aligned box, the same vector slab
  test with a component max and min, plus an inside-the-box shortcut and oriented boxes for
  voxels. Nothing in it is cheaper at this contract.
- **Wide-BVH node tests** (Áfra 2013, *Faster Incoherent Ray Traversal Using 8-Wide AVX
  Instructions*; Laine 2010, *Restart Trail for Stackless BVH Traversal*): eight-wide nodes need
  AVX, and stackless restarts need parent links and repeated node tests. At the SSE2 and SIMD128
  baseline the four-child packet is the wide node test; the stack now costs nothing to set up.
- **Embree** (BVH4 `intersect_node`): sign selection by per-ray `nearX/Y/Z` offsets, and in its
  robust mode the near and far distances of each axis rounded down and up. Same as Williams plus
  Ize, per axis rather than once.
- **three-mesh-bvh** (`intersectsBounds` in `raycastFirst`): sign selection, the reciprocal
  divided per node (the port in `binary.rs` divides once per ray, in its favour).

Measured and not kept:

- **Broadcasts not stored**, shuffled from the packed origin and inverse inside the packet:
  setup + one box 121 → 103 instructions per ray, but eight boxes retained 5% more cycles and
  1,000 boxes 1.6% more instructions (the shuffles are not hoisted past the cold retry).
- **Leaf screens** (quiet A/B, ns per line long/1k, short/1k, axis/1k, long/8k, short/8k,
  axis/8k; before 325.0, 60.8, 80.3, 359.4, 98.5, 141.0): none 324.0, 51.9, 75.2, 353.1, 93.3,
  133.6; `crosses` first, one loop 250.1, 48.2, 72.0, 293.9, 90.7, 132.0; box overlap first,
  then `crosses`, faster than none only on long lines in a loaded run (543.5 against 630.3 at
  long/1k); two loops with a screen that never retries 251.1, 48.8, 69.6, 290.6, 90.3, 130.6.
  Production keeps two loops with `crosses` itself, one API with the packet's decisions.
- **The screen in WASM**: short lines 5–6% slower than without it (V8's min/max lowering).
- **`start`, `end` and the flags in the first cache line** as scalars, for one box per retained
  ray: LLVM copied the adjacent scalars with 16-byte loads, two store-forward blocks per setup
  (one box with setup 7.5 → 9.7 ns), and the retained row did not move (3.874 against Bevy
  3.738).
- **The normalized candidate** (Friederichs et al. 2025) left the bench with `previous.rs` (the
  scalar test before the packet): it missed 8,915 of 100,000 grazing corners. rug-pzd4's
  *Previous* and *Normalized* columns above came from those files, at the parent of this change.

Open lead: `f32x4.pmin`/`pmax` for the WASM packet's reductions as well, in `minps`/`maxps`
operand order. V8 would run one instruction where it runs eight, and WASM would decide NaN-bounded
boxes exactly as native does. It changes WASM's decisions on those boxes, so it was not taken here.

### Reproduce

```sh
arena=$(mktemp -d)
cat > "$arena/Cargo.toml" <<EOF
[package]
name = "ray-box-arena"
version = "0.0.0"
edition = "2024"
[lib]
path = "$PWD/bench/src/bin/ray_box/wasm.rs"
crate-type = ["cdylib"]
[[bin]]
name = "ray_box"
path = "$PWD/bench/src/bin/ray_box.rs"
[dependencies]
integra-kernel = { path = "$PWD/crates/kernel" }
integra-spatial = { path = "$PWD/crates/spatial" }
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
bevy_math = "=0.20.1"
bevy_shape = "=0.20.1"
[profile.release]
codegen-units = 1
lto = "thin"
EOF
cargo build --release --manifest-path "$arena/Cargo.toml" --bin ray_box
RUSTFLAGS="-C target-feature=+simd128" \
  cargo build --release --manifest-path "$arena/Cargo.toml" --target wasm32-unknown-unknown --lib
quiet --pin 2 -- "$arena/target/release/ray_box"
"$arena/target/release/ray_box" "$arena/fixture.json"   # every row's boxes, for the JS engines
(cd bench/js && npm ci)
wasm="$arena/target/wasm32-unknown-unknown/release/ray_box_arena.wasm"
quiet --pin 2 -- node bench/js/ray_box.mjs "$arena/fixture.json" "$wasm" \
  bench/js/node_modules/three bench/js/node_modules/playcanvas/build/playcanvas
quiet --pin 2 -- node bench/js/ray_box_hierarchy.mjs "$wasm"
```

The A/B against the frozen crate copies `crates/spatial` from the parent of this change into the
arena as a second package and times both indexes' `clear` interleaved, natively and in one WASM
module; the hardware counters came from a probe binary in the same arena (`perf_event_open`,
user space). Neither is kept in the repository.

## The one-box test on its own ray, and Bevy held to the whole contract (sub-medal-yvnz, 2026-11-25)

*Below the bar* held `Slabs::crosses` at 3.855 ± 0.024 ns against raw `RayCast3d`'s 3.716 ± 0.044
with the ray retained and 6.287 against 3.753 with the setup timed (i9-11900H), and Bevy at
integra's contract at 4.003 and 5.189: the setup alone lost even to the checked port. This pass
gives the one-box test its own ray (no lane broadcasts), and finds that the checked port was not at
integra's contract. **Verdicts: retained, a win (integra leads raw Bevy by 17%); setup timed, a
cheaper contract (integra leads Bevy at integra's contract by 13–19%; raw Bevy, 34% faster,
culls boxes the exact interval crosses).** Every decision stays the frozen packet's.

### Where production calls it

`Slabs::crosses` has one caller: `HullIndex::hit`'s leaf screen, on box hulls of rays along no
axis, with the `Slabs` built once per query and kept for the whole traversal. Nothing in `crates/`
or `games/` tests one box per freshly built ray: four hulls or fewer go to `Segment::clear_of`, and
the game's own slab tests (`world/hazards.rs`, `npcs/monsters/mind.rs`) keep their own bits. The
setup row is the bench's shape, held to the bar like any row.

### What changed (`crates/spatial/src/slabs.rs`)

- **`Ray`, one cache line.** What one box needs, in four 16-byte rows: the origin (x, y, z, 0), the
  inverse direction, a row led by the end bound (then the interval as asked and the parallel axes'
  bits), and a row led by the start bound (then the direction). `Ray::new` is the old setup without
  the six lane broadcasts and the two broadcast bounds; `Slabs` is a `Ray` with those after it
  (192 bytes, was 256), and `Slabs::crosses` is `Ray::crosses`.
- **Each row is one vector store, each compared bound leads its row.** The first cut kept the
  bounds and flags as scalars; LLVM merged their stores into one unaligned 16-byte store and then
  loaded a 16-byte window straddling two of them, a store-forwarding stall on every ray (setup + one
  box 4.08 → 9.51 ns). A second cut, one row of (start, end, start, end), had LLVM load the window
  from the end bound (`movups 0xa4(%rsp)`), across into the next row: 7.74 ns. With the end and the
  start each leading its own row, every load right after setup sits inside one store.
- **No per-box `exact` test.** A ray whose origin is not finite or whose inverse is not normal on a
  moving axis has every lane of its inverse set to NaN at setup (all-lanes reduction of the
  classification, no scalar round trip): every distance is then NaN, so every box is retried
  exactly, as the packet always did for such rays. A ray with no direction gets infinite distances
  and retries alike. The packet drops its `| exact` too; `screens` reads the poisoned inverse.
- **The direction and origin as (x, y, z, 0)**, three instructions each, where (x, y, z, x) took
  seven: lane 3 is a still axis that no reduction reads.
- The exact retry takes its inputs from the ray's rows (cold, out of line).

### Bevy at integra's contract, corrected (`bench/src/bin/ray_box/guarded.rs`)

sub-shore-fwnj's *Bevy guarded* selected each slab's bounds by the direction's sign, as
`RayCast3d` does. Over `cases.rs` (5,000,000 cases, 20,000,000 lanes) it culled **27,915 lanes the
exact interval crosses**, all on boxes whose bounds come in either order, which `Aabb::ray` (and so
`HullIndex`, which answers exactly what testing every hull would) crosses. For example: origin
(−0.6387806, 1.1686878, −3.1810951), direction (−0.0, −4.109539, 2.1705303), interval
(1e-40, 1); box min (−3.0406609, −6.134692, −2.3001537), max (7.148535, 1.1860313, −2.3062515):
exact interval (0.40305522, 0.4058646), the old port culls it, integra keeps it. The port now takes
each axis's entry and exit as the minimum and maximum of its two distances (two operations where
the selection took six) and 0 of the 20,000,000 lanes are culled. It also takes every box of a ray
whose origin is not finite or whose inverse is not normal to the exact interval, the rule `slabs.rs`
documents: without it, origin (NaN, 0.5, −3), direction (0.6, 0, 0.8), interval (0, 100) and box
(−1, 0, −1)–(1, 1, 1) is kept by the padded interval of y and z (the conservative-only port: true)
where the exact interval is `None` and integra (and the corrected port) say false; raw `RayCast3d`
returns `Some(2.5)`. The bench now asserts the port culls nothing on 1,000,000 cases before timing
(`guarded_checks`).

Raw `RayCast3d` fails the contract outright: of 1,000,000 boxes touching a ray at one corner
(normalized directions from the origin, the exact interval a point between 0 and 100), it culls
**18,416**; for example the corner (47.931103, −11.260635, 1.8112148) of the box to (48.931103,
−10.260635, 2.8112148) on direction (0.97283727, −0.22855234, 0.03676146): exact interval
(49.269394, 49.269394), `aabb_intersection_at` `None`, integra true. With `graze = 0`
(`Segment`'s documented "every crossing counts, even one that only touches an edge"), culling it
changes a sight line's answer. The bench's own boundary rays count these too (1,899 of the 17,173
corners the normalized rays still touch).

A variant with the inverse classification but no origin check, run over 1,000,000 rays whose
direction passes 2¹²⁶ (subnormal inverses) at a corner, culled nothing: the padding covers those
reciprocals; the classification is the documented rule for degenerate rays, not a correctness fix.

### Checks

- Decisions: production's packet (every subset of valid lanes), `Slabs::crosses` and a standalone
  `Ray::crosses` against the frozen packet (`ray_box/packet.rs`) on 50,000,000 cases: 200,000,000
  lanes, 30,791,686 hits, 14,515,030 rays with a parallel axis and 7,512,472 with a component or
  origin not finite, all identical; in WASM 10,000,000 cases (40,000,000 lanes), identical. The
  bench runs 1,000,000 cases before timing.
- The whole query against the frozen crate (interleaved in one process): within noise on all six
  scenes (below).
- `cargo test -p integra-spatial` (28, with a new test: every box of a ray whose origin is not finite
  or whose inverse is not normal takes the exact test, standalone and in a packet).

### Tables

Core Ultra 9 275HX, Rust 1.100.0 release arena (thin LTO, one codegen unit), thread CPU time, 21
interleaved samples of at least 20 ms, `quiet --pin 2` (cores 9 and 11; 3.6 of 16 cores busy before,
4.1 busy elsewhere while it ran). ns per box. *Bevy guarded* is the corrected port above.

| Mode | Boxes | Hits | Previous | Production | One box | Bevy | Bevy guarded |
|---|---:|---|---:|---:|---:|---:|---:|
| Retained | 1,000 | 0% | 0.859 ± 0.015 | **0.669 ± 0.028** | 1.700 ± 0.069 | 1.560 ± 0.056 | 2.407 ± 0.128 |
| Setup + query | 1,000 | 0% | 0.831 ± 0.021 | **0.645 ± 0.022** | 1.599 ± 0.031 | 1.269 ± 0.029 | 1.936 ± 0.044 |
| Retained | 1,000 | 50% | 0.838 ± 0.026 | **0.653 ± 0.019** | 1.610 ± 0.049 | 1.496 ± 0.024 | 2.119 ± 0.034 |
| Setup + query | 1,000 | 50% | 0.814 ± 0.013 | **0.650 ± 0.014** | 1.588 ± 0.026 | 1.246 ± 0.035 | 1.902 ± 0.041 |
| Retained | 1,000 | 100% | 0.828 ± 0.016 | **0.650 ± 0.023** | 1.639 ± 0.043 | 1.489 ± 0.053 | 1.783 ± 0.035 |
| Setup + query | 1,000 | 100% | 0.817 ± 0.020 | **0.658 ± 0.018** | 1.614 ± 0.039 | 1.310 ± 0.045 | 1.951 ± 0.046 |
| Retained | 8 | 50% | 0.796 ± 0.011 | **0.615 ± 0.002** | 1.564 ± 0.019 | 1.634 ± 0.034 | 1.559 ± 0.015 |
| Setup + query | 8 | 50% | 2.292 ± 0.042 | **0.968 ± 0.016** | 1.960 ± 0.027 | 1.618 ± 0.031 | 2.093 ± 0.022 |
| Retained | 1 | 50% | 3.644 ± 0.099 | 3.431 ± 0.129 | **1.862 ± 0.064** | 2.239 ± 0.066 | 2.320 ± 0.061 |
| Setup + query | 1 | 50% | 16.789 ± 0.280 | 5.311 ± 0.127 | 3.542 ± 0.040 | 2.352 ± 0.102 | 4.060 ± 0.160 |
| Retained, axis-parallel | 1,000 | 50% | 0.731 ± 0.023 | **0.558 ± 0.015** | 2.006 ± 0.045 | 1.465 ± 0.030 | 2.712 ± 0.049 |
| Setup + query, axis-parallel | 1,000 | 50% | 0.775 ± 0.019 | **0.577 ± 0.018** | 2.046 ± 0.079 | 1.339 ± 0.077 | 2.796 ± 0.089 |

The one-box test against the shipped one (the previous `slabs.rs` copied into the arena) and the
two Bevy ports, the same quiet session, scratch arena. *Conservative* is the corrected port without
the degenerate-ray rule:

| Mode | Boxes | Before | Now | Bevy | Bevy guarded | Bevy conservative |
|---|---:|---:|---:|---:|---:|---:|
| Retained | 1 | 2.004 ± 0.041 | **1.927 ± 0.043** | 2.346 ± 0.071 | 2.442 ± 0.078 | 2.394 ± 0.063 |
| Setup + query | 1 | 4.689 ± 0.445 | 3.660 ± 0.142 | 2.770 ± 0.178 | 4.525 ± 0.252 | 2.785 ± 0.158 |
| Retained | 8 | 1.564 ± 0.040 | 1.617 ± 0.057 | 1.738 ± 0.078 | 1.593 ± 0.027 | 1.632 ± 0.052 |
| Setup + query | 8 | 1.754 ± 0.023 | 2.077 ± 0.048 | 1.693 ± 0.032 | 2.213 ± 0.085 | 2.053 ± 0.063 |
| Retained | 1,000 | 1.695 ± 0.040 | 1.720 ± 0.071 | 1.601 ± 0.046 | 2.170 ± 0.101 | 2.109 ± 0.081 |

With one box per ray the setup is now 22% cheaper than before and 19% cheaper than Bevy at the same
contract; retained, the test leads raw Bevy by 18% (on this machine the shipped test already led,
2.004). Raw Bevy and the conservative-only port are cheaper with the setup timed because they skip
the degenerate-ray rule (about 15 instructions: the origin's finiteness, the inverse's normality,
the all-lanes reduction and the poison) and, for raw Bevy, the padding and the exact retry; those
are the inputs above. The one-box test with eight boxes and the setup timed is 18% slower than
before (2.077 against 1.754, no production shape: the index's screen keeps its `Slabs` for the
whole traversal; the packet, 0.968, is what eight boxes use); its retained per-box cost is level
(1.617 against 1.564 at eight, 1.720 against 1.695 at 1,000). The setup+one-box row ran 4.08,
9.51, 7.74, 4.05 and 3.85 ns through the five cuts in earlier quiet runs of the same arena.

The whole query against the frozen crate (`clear` of both indexes interleaved, ns per line, a quiet
run with 6.1 cores busy elsewhere):

| Lines | Hulls | Before | Now |
|---|---:|---:|---:|
| long | 1,024 | 275.014 ± 12.123 | 269.939 ± 19.920 |
| short | 1,024 | 47.392 ± 1.383 | 48.125 ± 1.202 |
| axis | 1,024 | 68.993 ± 2.882 | 68.867 ± 3.314 |
| long | 8,192 | 290.223 ± 11.819 | 292.599 ± 13.660 |
| short | 8,192 | 96.660 ± 4.229 | 97.079 ± 4.151 |
| axis | 8,192 | 136.946 ± 7.575 | 136.276 ± 5.851 |

The bench's whole-query table, from the node-test session above: `HullIndex` 245.466 ± 9.357 (long/1k),
51.215 ± 3.142, 68.117 ± 2.106, 274.263 ± 6.783 (long/8k), 85.987 ± 1.681, 120.826 ± 1.607 against
the three-mesh-bvh port's 600.085, 99.522, 103.153, 540.950, 154.341, 162.495 and the Bevy scan's
1,238.083–10,870.464: every scene ahead.

V8 (Node 24.22.1, WASM SIMD128, the same quiet session), ns per box: one box retained **6.040 ±
0.093** (previous packet 8.903, production packet 7.767, three.js 16.948, PlayCanvas 16.822), with
the setup 10.312 ± 0.304 (packets 26.358 and 23.518); every row ahead of three.js and PlayCanvas,
the packet 1.38–3.60 against three.js 7.51–18.05. The V8 one-box test was not timed against its
previous build here.

### Reproduce

As in the section above (the arena's manifest and commands are unchanged); the A/B arena adds the
previous `slabs.rs` as a second module and the frozen crate as a second package, as before.
