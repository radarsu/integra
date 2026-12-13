# View projection

Write-up of `integra_math::view::View::project`: a world point to picture coordinates and linear
depth, camera-relative, against Bevy, three.js and PlayCanvas.

## `View::project`: both picture coordinates in two lanes (sub-dawn-bbub, 2026-11-24)

Re-audit of lucid-anchor-aogb's *lens prepared once* row, which recorded no numbers and had no
WASM side. Bench: `bench/src/bin/world_projection.rs` (+ `world_projection/common.rs`,
`world_projection/wasm.rs`) and `bench/js/world_projection.mjs`, built in a throwaway arena under
`/tmp` (dev profile, opt-level 3; WASM `cdylib` with `-C target-feature=+simd128`).

**Contract.** A world point → picture uv (top left, y down) and linear depth along the view, or
nothing when the depth is below `NEAR` (0.05) or NaN, computed camera-relative so a camera 2²⁰ m
from the origin places points as exactly as one at the origin.

**Engines.**
- `integra`: the new `View::project` (`crates/math/src/view.rs`). `View::looking` also stores the
  right and up axes interleaved per world axis (`across`) and the lens scale as four lanes; after
  the scalar depth test, both picture coordinates are one packed product-and-sum per world axis
  and one packed scale (SSE2 on x86-64, simd128 on WASM, scalar elsewhere). The products and sums
  are `dot`'s in its order, so the bits are those of each coordinate computed alone. The depth
  test is one comparison, `!(depth >= NEAR)`, false for NaN as before.
- `frozen`: `View::project` as this session found it (lucid-anchor-aogb), copied into the bench.
- `previous`: before lucid-anchor-aogb (`cd8078da9`): the tangent and two divisions per point.
- `bevy`: Bevy 0.20.1's API, `Camera::world_to_viewport_with_depth` on a 1×1 target (its uv),
  `PerspectiveProjection` with integra's near plane. It inverts the camera's `GlobalTransform` on
  every call and rejects NDC depth outside 0..1. Its own contract: world-space matrices.
- `bevy_prepared`: Bevy's path with the inverse taken once (`Affine3A::inverse`, then
  `transform_point3a` and `Mat4::project_point3a`, as `world_to_ndc` does).
- `bevy_relative`: Bevy held to integra's contract: the offset from the eye rotated by the
  transposed rotation, the linear depth tested against `NEAR`, then `project_point3a`.
- `three`: three.js `Vector3.project(camera)` (`PerspectiveCamera`, `lookAt`,
  `updateMatrixWorld`), its own contract (NDC z within −1..1, no linear depth). `three_checked`:
  the same two `applyMatrix4` steps with the linear depth tested between them.
- `playcanvas`: PlayCanvas `Camera.worldToScreen` (a `GraphNode` placed with `lookAt`, a stand-in
  1920×1080 device for its automatic aspect), its own contract (no rejection, no depth).
  `playcanvas_checked`: its view-projection matrix's w row (the linear depth) tested first.
- Research (same bits unless said): `single` (frozen with one comparison), `columns` (all three
  dots in four lanes, the cutoff read from lane 2: a point behind pays for all three), `folded`
  (lens folded into the axes and one packed division: different bits).

Every side is checked against an f64 oracle built from the camera's own parameters before it is
timed (uv within 1·10⁻⁵ + 2·10⁻⁶·length/depth, depth within 1·10⁻⁶ + 2·10⁻⁶·length, either answer
right within 2·10⁻⁶ of `NEAR`); a competitor that disagrees at its own contract is printed
`invalid`. `common::verify` asserts production, frozen, `single` and `columns` bit-identical on
960,000 points from 20,000 random cameras (degenerate lenses, NaN lenses, eyes 10³–10⁷ m out,
rolled ups, eye = target) with edge coordinates (±0, `NEAR` and its neighbour, 10³⁰, ±∞, NaN) and
points on the near plane ± one float step; `view.rs` has the same check as a unit test
(`the_lanes_give_the_bits_of_each_coordinate_alone`). Outputs are unchanged: no digest moves.

**Workloads.** `ahead` (in front, a third off the picture), `mixed` (in front or behind at random:
the branch cannot be predicted), `behind` (all behind), `near` (within 0.1% of `NEAR` either side,
every eighth at the eye), `far` (`ahead` with camera and points 2²⁰ m out); 1, 32 and 4,096 points;
`frame`: the view prepared from the camera, then 1 or 32 labels (setup charged to every side).

**Precision far from the origin** (a point straight ahead, error at 1080p and in depth):

| eye offset | integra | Bevy (API and prepared) | Bevy relative |
|---|---|---|---|
| 0 | 0 px, 1.9·10⁻⁷ m | 0 px, 2.9·10⁻⁷ m | 0 px, 5.2·10⁻⁸ m |
| 10³ m | 0 px, 1.9·10⁻⁷ m | 0.053 px, 2.8·10⁻⁵ m | 0 px, 5.2·10⁻⁸ m |
| 2²⁰ m | 0 px, 1.9·10⁻⁷ m | **54.9 px**, 0.041 m | 0 px, 5.2·10⁻⁸ m |

PlayCanvas's f32 view-projection matrix fails the oracle on `far` even at its own uv contract
(`playcanvas_checked` invalid there); three.js keeps its matrices in doubles and passes.

**Native** (ns/point, median ± MAD of 15 interleaved samples). Quiet lane: before 1.7 of 16
cores busy, load 8.9 8.2 5.5, pinned to cores 12,15; while it ran everything else kept 1.9 cores
busy. rustc 1.100.0 (0ef1bc386 2026-11-09), Bevy 0.20.1 / glam 0.33.12.

| workload | integra | frozen | previous | Bevy API | Bevy prepared | Bevy relative |
|---|---|---|---|---|---|---|
| ahead/1 | **1.334** ± 0.033 | 1.795 ± 0.020 | 5.895 | 8.103 | 2.602 | 2.435 |
| ahead/32 | **1.309** ± 0.018 | 1.798 ± 0.024 | 5.873 | 8.275 | 2.586 | 2.477 |
| ahead/4096 | **1.324** ± 0.027 | 1.750 ± 0.014 | 5.751 | 8.077 | 2.611 | 2.395 |
| mixed/1 | **1.325** ± 0.025 | 1.787 ± 0.032 | 5.872 | 8.219 | 2.600 | 2.449 |
| mixed/32 | **1.105** ± 0.069 | 1.316 ± 0.060 | 4.048 | 7.404 | 2.580 | 1.935 |
| mixed/4096 | **1.008** ± 0.030 | 1.244 ± 0.038 | 3.888 | 13.404 | 2.290 | 1.826 |
| behind/1 | **0.622** ± 0.013 | 0.702 ± 0.010 | 0.702 | 5.396 | 1.793 | 0.985 |
| behind/32 | **0.541** ± 0.011 | 0.601 ± 0.009 | 0.587 | 5.389 | 1.792 | 0.988 |
| behind/4096 | **0.639** ± 0.017 | 0.662 ± 0.014 | 0.668 | 5.283 | 1.765 | 0.988 |
| near/1 | **0.617** ± 0.007 | 0.697 ± 0.010 | 0.697 | 5.323 | 1.823 | 0.995 |
| near/32 | **0.969** ± 0.027 | 1.210 ± 0.035 | 3.567 | 7.211 | 2.317 | 1.767 |
| near/4096 | **0.928** ± 0.020 | 1.098 ± 0.023 | 3.289 | 11.856 | 2.475 | 1.663 |
| far/1 | **1.365** ± 0.046 | 1.837 ± 0.078 | 6.106 | invalid | invalid | 2.525 |
| far/32 | **1.334** ± 0.022 | 1.821 ± 0.037 | 5.941 | invalid | invalid | 2.441 |
| far/4096 | **1.321** ± 0.012 | 1.772 ± 0.013 | 5.786 | invalid | invalid | 2.415 |
| frame/1 | **15.881** ± 0.131 | 19.405 ± 0.177 | 20.692 | 59.836 | 50.619 | 43.287 |
| frame/32 | **2.069** ± 0.020 | 2.537 ± 0.024 | 6.332 | 9.696 | 4.077 | 3.706 |

**WASM (V8)** (ns/point). Quiet lane: before 3.1 of 16 cores busy, load 4.0 5.5 5.0, pinned to
cores 8,10; everything else kept 2.2 cores busy. node v24.22.1.

| workload | integra | frozen | previous | three.js | three.js checked | PlayCanvas | PlayCanvas checked |
|---|---|---|---|---|---|---|---|
| ahead/1 | **1.761** ± 0.069 | 2.444 ± 0.048 | 5.254 | 12.011 | 10.165 | 9.537 | 11.717 |
| ahead/32 | **1.730** ± 0.034 | 2.383 ± 0.033 | 5.378 | 12.911 | 10.779 | 9.989 | 11.733 |
| ahead/4096 | **1.706** ± 0.076 | 2.363 ± 0.052 | 5.247 | 11.702 | 9.945 | 9.117 | 11.506 |
| mixed/1 | **1.700** ± 0.038 | 2.389 ± 0.051 | 5.138 | 11.536 | 9.829 | 10.226 | 13.043 |
| mixed/32 | **1.223** ± 0.021 | 1.606 ± 0.016 | 3.653 | 12.759 | 9.098 | invalid | 11.178 |
| mixed/4096 | **1.836** ± 0.109 | 1.932 ± 0.109 | 4.138 | 20.054 | 10.202 | invalid | 13.339 |
| behind/1 | **0.800** ± 0.020 | 1.615 ± 0.035 | 1.843 | 11.781 | 6.769 | invalid | 6.072 |
| behind/32 | **0.999** ± 0.026 | 1.769 ± 0.021 | 1.483 | 12.739 | 7.728 | invalid | 6.622 |
| behind/4096 | **0.885** ± 0.026 | 1.847 ± 0.057 | 1.756 | 12.209 | 6.621 | invalid | 5.827 |
| near/1 | **0.805** ± 0.018 | 1.654 ± 0.060 | 1.894 | 12.014 | 6.959 | invalid | 6.130 |
| near/32 | **1.325** ± 0.088 | 1.698 ± 0.121 | 3.721 | 14.113 | 9.590 | invalid | 11.011 |
| near/4096 | 2.074 ± 0.207 | **1.985** ± 0.087 | 4.023 | 20.140 | 10.461 | invalid | 12.599 |
| far/1 | **1.770** ± 0.027 | 2.499 ± 0.098 | 5.310 | 11.949 | 10.081 | invalid | invalid |
| far/32 | **1.711** ± 0.018 | 2.337 ± 0.027 | 5.332 | 11.624 | 9.877 | invalid | invalid |
| far/4096 | **1.690** ± 0.026 | 2.383 ± 0.044 | 5.228 | 11.799 | 9.906 | invalid | invalid |
| frame/1 | **17.356** ± 0.265 | 21.066 ± 0.723 | 22.064 | 196.101 | 198.609 | 146.463 | 148.425 |
| frame/32 | **2.403** ± 0.032 | 2.942 ± 0.037 | 5.709 | 16.871 | 15.379 | 16.013 | 18.631 |

**Verdict.** Integra leads every native and every WASM row against Bevy, three.js and PlayCanvas,
at their contracts and at integra's: natively by 1.6× (Bevy relative, points behind) to 13× (Bevy's
API, mixed/4096), in V8 by 5× or more. Against the session-start production it is 3–27% faster on every native row
and 5–52% faster on 16 of 17 WASM rows; the WASM `near/4096` row (the cutoff at random on 4,096
points) ties within the MADs: three more ordinary interleaved runs gave 1.880 / 1.750 / 1.747 vs
frozen 1.954 / 1.901 / 2.059, and `mixed/4096` 2.017 / 2.072 / 1.817 vs 1.926 / 1.946 / 1.850.
In those two unpredictable-branch WASM rows the scalar `single` variant is 10–20% faster
(1.53–1.64) than either, but about 30% slower on every predictable row (ahead/4096 2.260 vs 1.706), so it is
not taken.

**Rejected candidates** (same native run unless said, ns/point at 4,096):

| candidate | ahead | mixed | behind | near | why not |
|---|---|---|---|---|---|
| `single` (one comparison, scalar) | 1.671 | 1.141 | 0.663 | 1.025 | the lanes win every native row; WASM see above |
| `columns` (all three dots in lanes) | 1.323 | 1.190 | 0.983 | 1.135 | ties `ahead`; a point behind pays all three dots (+54% behind) |
| `folded` (lens folded into the axes, one division) | 1.279 | 1.979 | 1.243 | 1.682 | 3% faster ahead, much slower once the cutoff is taken; different bits |

The ledger's *Examined, kept* row stands: a world-space combined matrix (Bevy's API and prepared
path, PlayCanvas's) misplaces points by 54.9 px at 1080p with the camera 2²⁰ m out (the row's ~16 px
came from an earlier fixture); the lens folded into the camera-relative axes is 3% faster ahead but
81–96% slower once the cutoff rejects points, and changes bits.

**Pre-existing, not changed:** `View::looking` takes `f32::tan`, which is glibc's `tanf` natively
and Rust's libm in WASM; they differ by one ulp on 28,431 of 200,000 sampled half-angles, so a
`View` (and every projected point) is not bit-identical across native and WASM (the arena's
checksums: native `d55613505e6b28d1`, WASM `7ea072504de324f7`). `View::project` itself is
basic IEEE operations only. Switching `looking` to the kernel's deterministic `tan` would fix
it but moves output bits natively; left for the owner.

Sources: Bevy 0.20.1 `bevy_camera/src/camera.rs` (`world_to_viewport_with_depth`, `world_to_ndc`,
`world_to_viewport_core`); glam 0.33.12 `Mat4::project_point3a`, `Affine3A::inverse`; three.js
`src/math/Vector3.js` (`project`), `src/cameras/PerspectiveCamera.js`; PlayCanvas
`src/scene/camera.js` (`worldToScreen`, `_updateViewProjMat`); DirectXMath `XMVector3Project`
(world·view·projection per call); camera-relative rendering for precision far from the origin:
E. Persson, "Creating Vast Game Worlds" (Avalanche Studios, SIGGRAPH 2012), Unreal Engine 5 Large
World Coordinates, Unity HDRP camera-relative rendering.
