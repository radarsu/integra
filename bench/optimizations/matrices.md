# Matrices and view setup

Write-up of the renderer's matrix math (`crates/render/src/math.rs`, `math/*.rs`): the product
`Mat4::mul`, the inverse `Mat4::inverse`, and the view setup `Mat4::look_at`, `perspective`,
`orthographic`; and of sphere/frustum culling (`crates/render/src/frustum.rs`).

## Method (sub-park-qu5g, 2026-11-24)

Native: a throwaway arena (`/tmp/mat-arena/native`, `Cargo.toml` with `integra-math` by path and
`bevy_math = "=0.20.1"`, one `[[bin]]` per bench pointing at `bench/src/bin/<name>.rs`), built
`--release` (`codegen-units = 1`, thin LTO) as these benches always were. WebAssembly: one cdylib
arena per bench (`[lib] path = bench/src/bin/<name>/wasm.rs`), dev profile at opt-level 3,
`CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS='-C target-feature=+simd128' cargo build --target
wasm32-unknown-unknown --lib`, then `node bench/js/<name>.mjs <arena>.wasm`. Each bench's
fixtures, frozen kernels and oracle live in `bench/src/bin/<name>/common.rs`, shared by both
arenas, so both time the same data. The four native benches also build inside the bench crate itself
(`cargo build --manifest-path bench/Cargo.toml --bin matrix_multiply --bin matrix_inverse --bin
frustum_sphere --bin view_matrices`), and its wasm32 lib builds as `scripts/bench.sh` builds it;
that build has no Bevy (`bevy_math` is a native-only dependency of the crate), so the WASM sides,
which time Bevy's glam in the browser too, use the arena recipe of `rigid-transform.md`, on the
crate lockfile's versions (`bevy_math` 0.20.1, glam 0.33.12).

Rust 1.100.0, Node 24.22.1, on a Core Ultra 9 275HX (radarsu-rog). three.js `b529cbbda2`,
PlayCanvas `9b2191916`, DirectXMath `6ac6a3c` (read for the port). Native rows are 21
interleaved wall-time samples, WASM rows 15, each calibrated to at least 20 ms; medians ± MAD in
ns per matrix. Every verdict below ran under `quiet --pin 2`: native under "3.1 of 16 cores
busy, pinned to cores 7,10; while it ran, everything else kept 0.8 cores busy" for the product and
the inverse (view setup and culling ran later in runs of their own, their conditions beside
their tables), WASM under "0.4 of 16 cores busy, pinned to cores 14,15; everything else
kept 0.8 cores busy". Before timing, every engine's output is checked: integra's against its
frozen previous kernel bit for bit where this pass keeps the bits, and every engine against an
f64 oracle in its own convention.

The 1-item native rows measure the harness's own floor (an out-of-line call, two `black_box`
slices, a one-trip loop): 5.5–6.2 ns whatever the engine, so they are parity by construction.
The 32-, 64- and 3,200-item rows are where the kernels differ.

## `Mat4::mul`: the AVX kernel, chosen at run time

**Before:** the SSE2 lane kernel (bear-vm43) and Bevy's glam both broadcast each of the
product's sixteen right-hand scalars with a lane shuffle (`shufps`), and both run at the same
~2.9 ns: shuffles share Lion Cove's vector ports with the multiplies, and every SSE2 form tried
(`pshufd`, `movss` + shuffle, DirectXMath's tree sum, the VEX three-operand `vpermilps` alone)
lands on that floor. The products and sums are fixed by the bits (`((a0 b0 + a1 b1) + a2 b2) +
a3 b3`, no FMA), so the only freedom is where the broadcasts come from.

**Survey.** BLIS's register micro-kernels (Van Zee and van de Geijn, TOMS 2015, §5.1.1) and
DirectXMath's `XMMatrixMultiply` under `_XM_AVX_INTRINSICS_` broadcast the scalars from memory
(`vbroadcastss`, a pure load); its `_XM_AVX2_INTRINSICS_` path pairs columns in 256-bit
registers with `_mm256_permute2f128_ps` and FMA (different bits). glam compiled for AVX folds its
shuffles of loaded columns into the same memory broadcasts. A baseline x86-64 build cannot
inline AVX intrinsics, and an out-of-line `#[target_feature]` call returns its 64 bytes through
the stack (slower than the shuffles), so the kernel is an `asm!` block behind a cached
`is_x86_feature_detected!("avx")` (`math/vex.rs`), the left columns in registers, the four
result columns interleaved, results in registers for the caller to store.

**The trap: temporaries.** Broadcasting all sixteen terms from memory is 1.65 ns, 43% ahead
of Bevy, when the right factor sits in memory untouched. But call sites write
`Mat4(a).mul(&Mat4(b))` (the town's kits, `encode.rs`): the temporary is copied to the stack
and the broadcasts must be forwarded from those fresh stores, which is as slow as the
shuffles (2.52 ns at 32 pairs; 3.00 at 3,200, level with Bevy). The shipped kernel alternates:
terms 1 and 3 are shuffled from the column in a register (`vpermilps`), terms 2 and 4
broadcast from memory. It is ahead with temporaries and close to the all-memory form without
them. Research numbers (thread CPU time, `taskset`, ns per product):

| Candidate | pairs/32 | pairs/3,200 | fixed left/32 | fixed left/3,200 |
|---|---:|---:|---:|---:|
| Bevy (glam SSE2) | 2.76 | 2.79 | 2.77 | 2.74 |
| all from memory, right factor in place | 1.65 | 2.12 | 1.72 | 2.10 |
| all from memory, through a temporary | 2.52 | 3.00 | 2.53 | 2.77 |
| **alternate, in place** | 1.99 | 2.06 | 1.99 | 2.07 |
| **alternate, through a temporary** | **2.24** | 2.83 | **2.28** | **2.50** |
| one in four shuffled, temporary | 2.45 | 3.08 | 2.70 | 2.95 |
| all shuffled (`vpermilps`, VEX) | 2.77 | 2.80 | 2.83 | 2.79 |
| 256-bit, two columns a register, `vzeroupper` | 1.62 | 1.69 | 1.60 | 1.84 |

The 256-bit form (DirectXMath's AVX2 layout without FMA) is fastest in long runs but erratic
from cold (medians 3.1–3.6 ns with MADs of 0.7–0.9 in one run: the wide units power up on
demand) and 50% slower in a chain (its left factor goes through memory), so it was rejected;
so was a per-column `asm!` block (2.78 ns: the compiler copies each column out and back).

**Correctness.** Same products, same left-to-right sums, same operand order: the AVX kernel and
the lane kernel give the same bits (test `both_multiplication_kernels_give_the_same_bits`:
200,000 random products, a third of their entries drawn from zeros of both signs, ±1,
subnormals, `f32::MAX`, infinities, NaNs, `3e38`, `1e-30`; equal bits except which NaN payload
survives, which neither build fixes: LLVM commutes the lane kernel's operands and WebAssembly
leaves NaN bits unspecified). The browser build still runs the lane kernel, so native and WASM
bits match as before; no render digest moves. `Mat4` is now `repr(transparent)` (the bench
borrows a caller's array as a `Mat4`).

**Native verdict** (release; quiet conditions above):

| Shape / count | Original loop | Previous (lanes) | **integra** | integra, factor in place | Bevy | DirectXMath SSE2 | Bevy, AVX build | DirectXMath, AVX build |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| pairs dense / 1 | 5.757 ± 0.181 | 5.774 ± 0.136 | 5.824 ± 0.184 | 5.832 ± 0.177 | 5.817 ± 0.200 | 5.677 ± 0.178 | 5.872 ± 0.195 | 5.730 ± 0.160 |
| pairs dense / 32 | 3.022 ± 0.048 | 2.869 ± 0.086 | **2.377 ± 0.065** | 2.104 ± 0.033 | 2.868 ± 0.072 | 2.845 ± 0.067 | 1.660 ± 0.024 | 1.679 ± 0.047 |
| pairs dense / 3,200 | 3.297 ± 0.115 | 2.941 ± 0.065 | **2.847 ± 0.069** | 2.129 ± 0.048 | 2.894 ± 0.059 | 2.900 ± 0.052 | 2.307 ± 0.063 | 2.265 ± 0.041 |
| pairs affine / 32 | 3.111 ± 0.108 | 2.835 ± 0.040 | **2.335 ± 0.035** | 2.078 ± 0.033 | 2.872 ± 0.093 | 2.935 ± 0.074 | 1.679 ± 0.043 | 1.666 ± 0.035 |
| pairs affine / 3,200 | 3.295 ± 0.050 | 2.915 ± 0.076 | **2.840 ± 0.040** | 2.131 ± 0.039 | 2.943 ± 0.056 | 2.872 ± 0.079 | 2.246 ± 0.049 | 2.249 ± 0.027 |
| pairs camera / 32 | 3.046 ± 0.060 | 2.913 ± 0.080 | **2.394 ± 0.075** | 2.084 ± 0.028 | 2.939 ± 0.071 | 2.866 ± 0.070 | 1.691 ± 0.044 | 1.671 ± 0.059 |
| pairs camera / 3,200 | 3.297 ± 0.075 | 2.912 ± 0.027 | **2.861 ± 0.070** | 2.130 ± 0.047 | 2.912 ± 0.063 | 2.907 ± 0.037 | 2.268 ± 0.050 | 2.241 ± 0.078 |
| fixed left affine / 32 | 3.022 ± 0.075 | 2.852 ± 0.080 | **2.307 ± 0.061** | 2.074 ± 0.060 | 2.847 ± 0.043 | 2.856 ± 0.049 | 1.646 ± 0.033 | 1.671 ± 0.050 |
| fixed left affine / 3,200 | 3.189 ± 0.038 | 2.928 ± 0.040 | **2.583 ± 0.056** | 2.075 ± 0.064 | 2.888 ± 0.062 | 2.952 ± 0.063 | 2.077 ± 0.050 | 2.065 ± 0.036 |
| fixed left camera / 32 | 3.110 ± 0.068 | 2.866 ± 0.071 | **2.296 ± 0.057** | 2.082 ± 0.050 | 2.918 ± 0.065 | 2.896 ± 0.083 | 1.637 ± 0.039 | 1.653 ± 0.029 |
| fixed left camera / 3,200 | 3.159 ± 0.095 | 2.906 ± 0.059 | **2.553 ± 0.067** | 2.125 ± 0.052 | 2.895 ± 0.064 | 2.907 ± 0.078 | 2.094 ± 0.031 | 2.083 ± 0.057 |
| chain affine / 32 | 5.165 ± 0.138 | 2.888 ± 0.110 | **2.601 ± 0.077** | 2.555 ± 0.046 | 2.912 ± 0.071 | 2.897 ± 0.084 | 2.498 ± 0.101 | 2.576 ± 0.076 |

(The 1-item affine and camera rows are at the same floor: integra 5.675 ± 0.138 / 5.583 ±
0.087, Bevy 5.621 ± 0.052 / 5.536 ± 0.091.) integra leads Bevy by 17–21% at 32 pairs, 11–12%
with one left factor at 3,200 and 11% in a chain. At 3,200 independent pairs through a
temporary it leads by only 2–4% (one MAD): the forwarded broadcasts from L2-fed stores. A call
site that hands its right factor in place (`for (bound, place) in &piece.kits` borrowing
`place` instead of copying it) gets the 2.08–2.13 ns column everywhere. The `_avx` columns are
what Bevy and DirectXMath give in a whole-program AVX build, which integra does not ship.

**WASM verdict** (the lane kernel, unchanged: glam's SIMD128 product is the same shuffle kernel,
so this is a tie; the quiet run above):

| Shape / count | Original loop | **integra** | Bevy | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| pairs dense / 1 | 54.522 ± 1.112 | **3.006 ± 0.067** | 3.078 ± 0.069 | 24.080 ± 0.754 | 17.635 ± 0.427 |
| pairs dense / 32 | 52.660 ± 1.576 | **2.840 ± 0.062** | 2.917 ± 0.070 | 23.609 ± 0.232 | 17.524 ± 0.109 |
| pairs dense / 3,200 | 52.501 ± 1.170 | 2.930 ± 0.020 | 2.925 ± 0.032 | 26.010 ± 0.940 | 18.114 ± 0.481 |
| pairs affine / 3,200 | 52.123 ± 0.642 | 3.025 ± 0.071 | 2.957 ± 0.069 | 25.903 ± 0.499 | 18.260 ± 0.350 |
| pairs camera / 3,200 | 52.871 ± 1.478 | **2.913 ± 0.046** | 2.931 ± 0.054 | 26.122 ± 1.052 | 18.212 ± 0.285 |
| fixed left affine / 3,200 | 52.285 ± 0.738 | **2.939 ± 0.049** | 3.030 ± 0.047 | 24.739 ± 0.143 | 17.080 ± 0.538 |
| fixed left camera / 3,200 | 51.895 ± 0.606 | 3.015 ± 0.042 | 2.978 ± 0.064 | 24.712 ± 0.764 | 17.003 ± 0.451 |
| chain affine / 32 | 52.816 ± 1.051 | **2.962 ± 0.031** | 3.149 ± 0.103 | 73.699 ± 0.867 | 20.144 ± 0.282 |

In V8 integra and Bevy agree bit for bit and are within ±2.3% on every pairs and fixed-left row
(two rows on each side of the line, each inside about one MAD), and integra is 6% ahead in the
chain. three.js and PlayCanvas multiply in f64 objects (6–25× slower). `v128.load32_splat`, which V8
turns into a broadcast load on AVX processors, was tried for half and for all of the terms
(research engines `splat_half`, `splat_all` with `MATRIX_RESEARCH=1`): no consistent gain over the
shuffles (3.25–4.42 vs 3.32–3.94 ns in an interleaved run, all inside their MADs), so the lane
kernel stays.

## `Mat4::look_at`, `perspective`, `orthographic` (new: `view_matrices`)

Once per view per frame: the camera, the shadow cascades, the impostor captures, the weather's
shelter. Competitors through their own APIs:

- Bevy 0.20.1: `Mat4::look_at_rh`, unguarded (a degenerate view gives NaN), plus `bevy_guarded`,
  the same built from glam's own `normalize_or_zero` (integra's guarantee); `bevy_math::proj` =
  glam's `camera::rh::proj::directx`: `perspective` (finite far, depth 0..1: integra's
  contract), its camera's `perspective_infinite_reverse` (no far plane: `PerspectiveProjection::
  get_clip_from_view` adds only an early-out compare), `orthographic` (also with near and far
  swapped, as `OrthographicProjection` calls it).
- three.js: a camera's view is the inverse of its world matrix: `Matrix4.lookAt(eye, target,
  up).setPosition(eye)`, then `invert()`; the projection is `PerspectiveCamera.
  updateProjectionMatrix`'s (`near * tan(DEG2RAD * fov / 2)`, then `makePerspective` with
  `WebGPUCoordinateSystem` and `reversedDepth`, integra's exact contract); `makeOrthographic`.
- PlayCanvas: `Mat4.setLookAt` (the camera's world matrix) then `invert()`; `setPerspective`
  (degrees, OpenGL depth: the same work); `setOrtho`.

Datasets: a camera orbiting a point near the ground, a top-down view (forward within 0.5°–5° of
-up), any unit up (cascades, captures), degenerate (eye on target, or looking along up: integra
returns finite matrices with zero rows, glam NaN; only finiteness is checked there); lenses of
0.4–1.7, 0.005–0.1 and 2.0–3.1 rad; an orthographic box and a shadow box. Every engine is held
to an f64 oracle in its own convention within 8 f32 epsilons (the view's rotation entries
measured against 1 and scaled by the conditioning of `cross(forward, up)`, its translation
against the eye's distance).

**Perspective: the half angle's tangent.** integra took `1.0 / (fov_y * 0.5).tan()` in f32: the
platform's `tanf` (glibc's natively, Rust's libm in the browser, so not always the same bits on
the two) then a reciprocal, rounding twice: within 1.49 f32 steps of the exact cotangent, and
4.7 ns a matrix in a batch, against glam's `sin_cos` at 3.0. `lens` now computes the cotangent
directly from Lambert's continued fraction for the tangent, cut at its fifth convergent (the
[5/4] Padé approximant `tan r = r N(r²)/D(r²)` with `N = 945 - 105 r² + r⁴`, `D = 945 - 420 r²
+ 15 r⁴`) evaluated in f64 and turned upside down: `cot h = D/(h N)` for `|h| <= pi/4`,
`tan(±pi/2 - h)` past it, selected rather than branched, with the two lens scales as two
independent divisions. It is within 0.73 f32 steps for every fov in `(0, pi]` (test
`perspective_lens_is_within_three_quarters_of_a_step`: every float within 200,000 of the
reduction point and the last 4,096 below pi, plus a geometric sweep at four aspects and both
signs) and plain f64 arithmetic, so native and browser bits now agree. The depth entries keep
their bits. Outputs change in the x and y scales' low bits (one step at most).

Rejected, ns a matrix at 64 lenses (thread CPU time):

| Lens candidate | normal | narrow | wide | worst error (f32 steps) |
|---|---:|---:|---:|---:|
| previous, `1 / tanf` | 4.50 | 4.48 | 4.47 | 1.49 |
| glam's `sin_cos`, same contract | 2.50 | 2.30 | 3.27 | — |
| [7/6] + reduction, two divisions | 2.62 | 2.60 | 2.76 | 0.52 |
| [7/6], one division for both scales | 2.92 | 2.87 | 3.11 | 0.52 |
| [7/6], branched | 2.62 | 2.60 | 2.79 | 0.52 |
| [11/10] over the whole half angle, no reduction | 3.10 | 3.11 | 3.09 | 0.50 |
| **[5/4] + reduction, two divisions** | **2.32** | **2.32** | **2.42** | **0.73** |

(The one-division forms also break the `aspect = 0` and `fov = 0` cases, which give `inf` and
must keep doing so; the [9/8] cut without reduction fails near fov = pi.)

**look_at and orthographic** keep their bits. `look_at`, `perspective` and `orthographic` are
now `#[inline]`: out of line, the bench's loop around `look_at` took 8.1 ns where the identical
inlined code takes 3.5. Packing four of the orthographic projection's five divisions into one
lane division keeps the bits but builds two vectors from scalars, which made it 50% slower in
WASM (2.27 against 1.54 ns), so it was rejected.

**Native verdict** (release; `quiet --pin 2` on a busier machine than the other benches: "3.6 of
16 cores busy, load 9.1, pinned to cores 12,14; while it ran, everything else kept 4.2 cores
busy", so the MADs are wider). Columns: `previous` is the frozen pre-pass kernel; `bevy` glam's
`look_at_rh` (unguarded) or `orthographic`; `bevy_guarded` the look-at at integra's guarantee;
`bevy_finite` glam's `perspective` (finite far, integra's contract); `bevy_camera` Bevy's camera,
`perspective_infinite_reverse` (no far plane, a cheaper contract) or `orthographic` with near and
far swapped. ns a matrix; count 1 is one view, 64 a frame's cascades and captures.

| Dataset / count | previous | integra | bevy | bevy_guarded |
|---|---:|---:|---:|---:|
| orbit / 1 | 7.387 ± 0.168 | **7.386 ± 0.166** | 7.811 ± 0.198 | 8.143 ± 0.158 |
| orbit / 64 | 3.412 ± 0.093 | **3.487 ± 0.085** | 7.844 ± 0.126 | 8.068 ± 0.165 |
| steep / 1 | 7.355 ± 0.161 | **7.484 ± 0.205** | 7.888 ± 0.149 | 8.063 ± 0.218 |
| steep / 64 | 3.945 ± 0.344 | **3.980 ± 0.131** | 9.288 ± 0.518 | 9.281 ± 0.662 |
| any_up / 1 | 8.121 ± 0.324 | **8.123 ± 0.240** | 8.508 ± 0.265 | 8.767 ± 0.244 |
| any_up / 64 | 3.430 ± 0.113 | **3.445 ± 0.097** | 7.872 ± 0.141 | 8.130 ± 0.272 |
| degenerate / 1 | 3.994 ± 0.045 | **3.996 ± 0.035** | 7.792 ± 0.113 | 4.576 ± 0.081 |
| degenerate / 64 | 3.391 ± 0.078 | **3.409 ± 0.113** | 7.969 ± 0.262 | 5.405 ± 0.200 |

| Dataset / count | previous | integra | bevy_finite | bevy_camera |
|---|---:|---:|---:|---:|
| lens / 1 | 5.637 ± 0.095 | **2.934 ± 0.031** | 3.619 ± 0.063 | 3.136 ± 0.043 |
| lens / 64 | 4.813 ± 0.123 | **2.295 ± 0.095** | 3.099 ± 0.140 | 2.317 ± 0.054 |
| narrow / 1 | 8.060 ± 1.304 | 3.930 ± 0.601 | 4.441 ± 0.387 | 3.815 ± 0.393 |
| narrow / 64 | 5.234 ± 0.259 | 2.562 ± 0.187 | 3.067 ± 0.213 | 2.448 ± 0.198 |
| wide / 1 | 7.088 ± 0.598 | **3.803 ± 0.385** | 6.387 ± 0.506 | 5.451 ± 0.386 |
| wide / 64 | 5.358 ± 0.340 | **2.868 ± 0.270** | 4.897 ± 0.410 | 4.120 ± 0.431 |

| Dataset / count | previous | integra | bevy | bevy_camera |
|---|---:|---:|---:|---:|
| box / 1 | 2.971 ± 0.307 | 2.731 ± 0.259 | 2.741 ± 0.278 | 2.680 ± 0.245 |
| box / 64 | 1.358 ± 0.091 | **1.352 ± 0.142** | 1.755 ± 0.145 | 1.735 ± 0.100 |
| shadow / 1 | 1.747 ± 0.065 | **1.799 ± 0.074** | 2.035 ± 0.034 | 2.056 ± 0.073 |
| shadow / 64 | 1.540 ± 0.193 | **1.503 ± 0.114** | 1.947 ± 0.177 | 1.790 ± 0.080 |

`look_at` is 2.2–2.3× ahead of Bevy's `look_at_rh` in a batch (1.6× of its guarded form on degenerate views) and 5–13% ahead at one view (near the call floor).
The perspective is ahead of glam's finite-far `perspective` on every row (12–41%) and of Bevy's
camera projection on the lens and wide rows; on narrow lenses it is level with the camera's
cheaper infinite-far form (2.562 ± 0.187 against 2.448 ± 0.198 at 64, inside the MADs of this
run), which has no far term to divide. The orthographic projection, unchanged, is level with
Bevy at one box (2.73 against 2.68–2.74, inside the MADs) and 16–22% ahead from 64.

**WASM verdict** (`quiet --pin 2`, the same run):

| Dataset / count | previous | integra | bevy | bevy_guarded | three | playcanvas |
|---|---:|---:|---:|---:|---:|---:|
| orbit / 1 | 8.641 ± 0.287 | **8.681 ± 0.092** | 9.669 ± 0.201 | 10.262 ± 0.204 | 47.609 ± 1.051 | 53.686 ± 0.374 |
| orbit / 64 | 4.521 ± 0.226 | **4.472 ± 0.092** | 9.909 ± 0.199 | 10.537 ± 0.298 | 48.630 ± 0.631 | 55.082 ± 1.974 |
| steep / 1 | 8.727 ± 0.067 | **8.834 ± 0.278** | 9.955 ± 0.128 | 10.655 ± 0.160 | 55.702 ± 0.416 | 61.255 ± 1.224 |
| steep / 64 | 4.445 ± 0.160 | **4.584 ± 0.225** | 10.376 ± 0.258 | 10.661 ± 0.405 | 54.118 ± 1.125 | 61.279 ± 2.323 |
| any_up / 1 | 8.426 ± 0.121 | **8.388 ± 0.056** | 9.469 ± 0.199 | 10.071 ± 0.132 | 52.656 ± 0.766 | 59.295 ± 1.471 |
| any_up / 64 | 4.322 ± 0.061 | **4.334 ± 0.057** | 9.542 ± 0.093 | 10.167 ± 0.226 | 51.904 ± 1.018 | 57.030 ± 1.052 |
| degenerate / 1 | 4.099 ± 0.047 | **4.070 ± 0.120** | 9.653 ± 0.235 | 5.710 ± 0.082 | 51.238 ± 0.538 | 41.199 ± 0.351 |
| degenerate / 64 | 4.279 ± 0.048 | **4.273 ± 0.024** | 9.579 ± 0.167 | 6.131 ± 0.134 | 55.250 ± 0.519 | 40.513 ± 0.541 |

| Dataset / count | previous | integra | bevy_finite | bevy_camera | three | playcanvas |
|---|---:|---:|---:|---:|---:|---:|
| lens / 1 | 4.850 ± 0.144 | **3.801 ± 0.181** | 6.000 ± 0.128 | 6.271 ± 0.208 | 17.290 ± 0.245 | 18.799 ± 0.373 |
| lens / 64 | 4.380 ± 0.054 | **3.351 ± 0.051** | 5.875 ± 0.080 | 5.394 ± 0.176 | 18.031 ± 0.264 | 19.449 ± 0.410 |
| narrow / 1 | 4.884 ± 0.107 | **3.670 ± 0.066** | 6.107 ± 0.215 | 6.207 ± 0.124 | 18.924 ± 0.436 | 20.380 ± 0.285 |
| narrow / 64 | 4.199 ± 0.090 | **3.332 ± 0.114** | 5.438 ± 0.097 | 5.374 ± 0.164 | 18.531 ± 0.484 | 20.297 ± 0.450 |
| wide / 1 | 5.519 ± 0.052 | **4.148 ± 0.037** | 6.422 ± 0.071 | 6.535 ± 0.167 | 23.790 ± 0.260 | 25.150 ± 0.175 |
| wide / 64 | 4.989 ± 0.134 | **3.664 ± 0.108** | 5.884 ± 0.156 | 5.515 ± 0.093 | 23.825 ± 0.363 | 25.395 ± 0.423 |

| Dataset / count | previous | integra | bevy | bevy_camera | three | playcanvas |
|---|---:|---:|---:|---:|---:|---:|
| box / 1 | 2.042 ± 0.041 | 2.080 ± 0.066 | 2.076 ± 0.052 | 2.061 ± 0.063 | 10.128 ± 0.201 | 10.332 ± 0.164 |
| box / 64 | 1.546 ± 0.075 | **1.612 ± 0.094** | 1.694 ± 0.039 | 1.755 ± 0.114 | 9.891 ± 0.427 | 10.355 ± 0.463 |
| shadow / 1 | 2.081 ± 0.072 | 2.054 ± 0.038 | 2.055 ± 0.054 | 2.036 ± 0.050 | 11.947 ± 0.185 | 11.814 ± 0.134 |
| shadow / 64 | 1.521 ± 0.032 | **1.517 ± 0.049** | 1.649 ± 0.044 | 1.657 ± 0.049 | 11.825 ± 0.220 | 11.739 ± 0.153 |

In V8, `look_at` is 1.1× (one view) to 2.2× (64) ahead of Bevy and 5–13× ahead of three.js and
PlayCanvas, whose view matrix is a look-at world matrix inverted. The perspective is 34–40% ahead
of both of Bevy's forms (glam's `tan` is libm's `tanf` in WASM, a software routine; `lens` is
plain f64 arithmetic) and 5× ahead of the JavaScript engines. The orthographic projection is level
with Bevy at one box (2.08 against 2.06–2.08) and 5–8% ahead from 64.


## `Mat4::inverse`: audit

**Checks.** The Bevy side is `Mat4::inverse` (glam's SSE2 / SIMD128 GLM-derived kernel, no guard)
and `inverse_or_zero` (glam's own guard: zero when the inverse is not finite, a 16-lane check).
Neither is integra's guarantee (zero when |det| < 1e-20, NaN included), so the bench adds
`bevy_guarded`: Bevy's API at that guarantee (`determinant()`, then `inverse()`). The datasets
missed degenerate input: `singular` is half exactly singular (a zero column) and half with a
determinant near 1e-24, where integra and `bevy_guarded` must return zero. The frozen original
cofactor expansion is the honest previous kernel. Accuracy is checked against f64 pivoted
elimination over 25,000 matrices per dataset (within 1e-5 of `1 + |reference|`, identity
residuals reported), before timing.

**Improvement: the determinant first.** The kernel took its determinant from the adjugate's first
column, so a singular matrix paid for the whole adjugate before returning zero (6.5 ns, behind
`bevy_guarded`'s 3.4). It now takes it from the six 2×2 minors it already holds (Laplace's
expansion along the first two columns, `S01 C23 - S02 C13 + S03 C12 + S12 C03 - S13 C02 + S23
C01`, the lanes pairing up so three products and a swap give it in every lane), checks the
guard, and only then forms the adjugate, its division overlapping the adjugate's products. The
determinant rounds differently, so the inverse's low bits change (largest dense error 7.6e-8,
was 9.8e-8; identity residuals 3.6e-7, were 3.9e-7).

**Native verdict** (release; quiet conditions above):

| Dataset / count | Original | **integra** | Bevy `inverse` | Bevy `inverse_or_zero` | Bevy at integra's guard |
|---|---:|---:|---:|---:|---:|
| dense / 1 | 16.714 ± 0.304 | **5.672 ± 0.204** | 5.831 ± 0.193 | 7.242 ± 0.203 | 7.058 ± 0.202 |
| dense / 32 | 16.542 ± 0.486 | 4.704 ± 0.079 | 4.630 ± 0.119 | 6.902 ± 0.167 | 7.165 ± 0.204 |
| dense / 3,200 | 16.136 ± 0.583 | **4.756 ± 0.155** | 4.831 ± 0.115 | 6.807 ± 0.269 | 7.116 ± 0.220 |
| perspective / 32 | 16.600 ± 0.412 | **4.548 ± 0.101** | 4.636 ± 0.120 | 6.943 ± 0.159 | 7.085 ± 0.167 |
| perspective / 3,200 | 16.515 ± 0.818 | **4.685 ± 0.115** | 4.792 ± 0.111 | 6.990 ± 0.201 | 7.146 ± 0.219 |
| orthographic / 32 | 16.727 ± 0.378 | **4.602 ± 0.157** | 4.714 ± 0.136 | 7.067 ± 0.271 | 6.990 ± 0.194 |
| orthographic / 3,200 | 16.366 ± 0.669 | **4.680 ± 0.108** | 4.767 ± 0.149 | 6.959 ± 0.142 | 7.126 ± 0.257 |
| affine / 32 | 16.783 ± 0.293 | 4.722 ± 0.120 | 4.718 ± 0.115 | 6.835 ± 0.129 | 6.984 ± 0.178 |
| affine / 3,200 | 16.378 ± 0.299 | **4.695 ± 0.088** | 4.764 ± 0.101 | 6.907 ± 0.328 | 6.999 ± 0.145 |
| singular / 32 | 5.086 ± 0.198 | 3.131 ± 0.077 | 4.577 ± 0.059 | 6.364 ± 0.236 | **2.489 ± 0.045** |
| singular / 3,200 | 4.980 ± 0.145 | 3.128 ± 0.071 | 4.662 ± 0.140 | 6.401 ± 0.159 | **2.520 ± 0.034** |

At its own guarantee integra leads Bevy by 33–35% on every non-degenerate row. Against Bevy's
unguarded `inverse` it is level (−2% to +1.6%, inside the MADs). On singular input Bevy at
integra's guarantee is ahead (2.49 against 3.13 ns): its guard is the determinant alone, while
integra's sits behind the minors its inverse reuses. A separate determinant first would cost
every invertible matrix about 25 more operations, so the row stays recorded below the bar.

**WASM verdict** (first published numbers for three.js and PlayCanvas):

| Dataset / count | Original | **integra** | Bevy `inverse` | Bevy `inverse_or_zero` | Bevy at integra's guard | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|---:|---:|
| dense / 1 | 16.144 ± 0.141 | **5.218 ± 0.161** | 9.094 ± 0.112 | 11.052 ± 0.233 | 11.761 ± 0.140 | 72.573 ± 1.265 | 21.588 ± 0.596 |
| dense / 32 | 16.546 ± 0.082 | **5.710 ± 0.109** | 9.594 ± 0.181 | 10.720 ± 0.252 | 11.589 ± 0.345 | 73.370 ± 0.838 | 22.156 ± 0.596 |
| dense / 3,200 | 16.592 ± 0.350 | **5.445 ± 0.152** | 9.008 ± 0.187 | 11.258 ± 0.313 | 11.829 ± 0.324 | 83.309 ± 2.532 | 22.329 ± 0.641 |
| perspective / 3,200 | 16.559 ± 0.368 | **5.459 ± 0.119** | 9.015 ± 0.327 | 11.052 ± 0.123 | 11.557 ± 0.187 | 82.100 ± 3.176 | 22.732 ± 0.392 |
| orthographic / 3,200 | 16.869 ± 0.252 | **5.502 ± 0.045** | 8.776 ± 0.153 | 11.144 ± 0.290 | 11.746 ± 0.217 | 79.916 ± 1.346 | 22.501 ± 0.234 |
| affine / 3,200 | 16.840 ± 0.396 | **5.423 ± 0.121** | 8.931 ± 0.196 | 11.039 ± 0.130 | 11.656 ± 0.196 | 77.301 ± 1.735 | 22.370 ± 0.413 |
| singular / 32 | 6.297 ± 0.118 | **4.467 ± 0.069** | 9.588 ± 0.111 | 9.308 ± 0.127 | 5.565 ± 0.130 | 74.876 ± 1.805 | 21.732 ± 0.412 |
| singular / 3,200 | 7.889 ± 0.183 | **3.865 ± 0.076** | 8.911 ± 0.340 | 9.700 ± 0.215 | 5.511 ± 0.091 | 77.329 ± 1.739 | 22.336 ± 0.440 |

three.js's `invert` (zero when the determinant is exactly 0) and PlayCanvas's (identity then)
compute in f64 objects; they agree with f64 elimination as closely as the f32 engines.

## Sphere/frustum culling: audit (`frustum_sphere`)

**Checks.** Bevy's side is a port of `bevy_camera::primitives::Frustum::intersects_sphere` on glam's
`Vec4` (its real dot product); three.js's `Frustum.intersectsSphere` and PlayCanvas's
`Frustum.containsSphere` are f32 Rust ports natively and the libraries themselves in the
browser (`bench/js/frustum_sphere.mjs`, on `Sphere` and `BoundingSphere` objects built before
timing). Every engine's decisions are checked against the exact scalar test on all 32,768
spheres of every distribution before timing. The WASM column of the ledger had no numbers; it
has now.

**The method was hiding the small lists.** The bench timed a count-n row as the same n-sphere
prefix over and over through a function pointer, with every engine's plane preparation inside the
timer: at one sphere that measures one indirect call and a perfectly predicted branch (the frozen
kernel read 8.7 ns there and the identical packets tail 2.0). Rows are now list sizes: each timed
call culls max(n, 4096) spheres as lists of n, so small lists see varied spheres and branches as
a frame does. Two modes: `prepared` (production: `MeshView::new` builds a view's `Frustum` once a
frame and every list culled in that view reuses it) and `per_batch` (the original method: each
list prepares its own planes; for integra that is the transpose into packets, for the ports
nothing). In the tables below, `integra_batch` is `ViewCull`'s dispatch as it was (single-sphere
tests below 64, four-sphere packets from 64; `crates/render/src/visibility.rs`), `integra_packets`
the same with packets at every size, `integra_single` a plain loop of `intersects_sphere`,
`before_batch` the frozen kernel (`bench/src/bin/frustum_sphere/before.rs`) under that dispatch;
the follow-up at the end of this section moved `ViewCull` to packets from four spheres.

**Improvement** (designed by sub-plum-fcrj, measured and adopted here). The planes are stored
negated: round-to-nearest is symmetric under sign, so `((-a x + -b y) + -c z) + -d` is exactly
`-(((a x + b y) + c z) + d)` for every input, NaN and infinities included, and `d >= -r` becomes
`-d <= r` with no negated radius per test; `planes()` gives back the original bits. The rows are
16-byte aligned and moved into registers by value. The four-sphere packets exit once no sphere is
inside the first plane, or the first two: the left and right planes reject what is off to the
side, and a sphere off to the right passes the left plane (the second exit alone is what gives the
off_right rows below; without it they stay at 0.99× of the frozen kernel, and mixed at 0.95×).
Decisions are bit-for-bit those of the scalar test: `preserves_planes_and_exact_decisions_
including_float_exceptions` (100,000 arbitrary-bit planes and spheres), the new
`every_rejecting_plane_in_every_lane_matches_scalar` (an axis box and all 27⁴ packets of
centres at -1, 0, 1: every early exit, taken and not, in every lane), tangency, disabled planes.

**Native verdict, prepared** (release; `quiet --pin 2`: "0.9 of 16 cores busy, load 1.3, pinned
to cores 10,12; while it ran, everything else kept 1.3 cores busy"; thread CPU time, 21
interleaved samples, ns a sphere):

| Distribution / list | before_batch | integra_batch | integra_packets | integra_single | bevy | three_port | playcanvas_port |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | 2.412 ± 0.071 | **2.446 ± 0.062** | 2.696 ± 0.072 | 1.661 ± 0.042 | 3.457 ± 0.393 | 3.001 ± 0.326 | 2.867 ± 0.138 |
| mixed / 4 | 1.083 ± 0.036 | **1.081 ± 0.029** | 1.074 ± 0.035 | 0.886 ± 0.025 | 2.447 ± 0.310 | 1.923 ± 0.299 | 1.871 ± 0.238 |
| mixed / 16 | 0.823 ± 0.019 | **0.786 ± 0.021** | 0.961 ± 0.024 | 0.768 ± 0.018 | 2.570 ± 0.236 | 2.056 ± 0.152 | 2.007 ± 0.234 |
| mixed / 64 | 1.252 ± 0.010 | **0.946 ± 0.018** | 0.951 ± 0.021 | 0.752 ± 0.009 | 3.093 ± 0.104 | 2.228 ± 0.274 | 1.614 ± 0.079 |
| mixed / 4096 | 1.328 ± 0.042 | **0.985 ± 0.026** | 0.976 ± 0.022 | 0.835 ± 0.033 | 2.990 ± 0.445 | 2.344 ± 0.361 | 2.210 ± 0.289 |
| mixed / 32768 | 1.474 ± 0.033 | **1.541 ± 0.072** | 1.627 ± 0.077 | 1.338 ± 0.086 | 8.868 ± 0.375 | 8.046 ± 0.410 | 7.873 ± 0.309 |
| visible / 1 | 2.275 ± 0.080 | **2.253 ± 0.054** | 2.583 ± 0.065 | 1.559 ± 0.041 | 3.722 ± 0.107 | 2.684 ± 0.060 | 2.660 ± 0.058 |
| visible / 4 | 1.240 ± 0.031 | **1.211 ± 0.007** | 1.342 ± 0.046 | 1.134 ± 0.023 | 3.679 ± 0.041 | 2.553 ± 0.053 | 2.528 ± 0.040 |
| visible / 16 | 1.155 ± 0.037 | **1.102 ± 0.023** | 1.310 ± 0.036 | 1.074 ± 0.013 | 3.770 ± 0.130 | 2.551 ± 0.060 | 2.587 ± 0.069 |
| visible / 64 | 1.381 ± 0.069 | **1.313 ± 0.041** | 1.328 ± 0.033 | 1.170 ± 0.036 | 3.744 ± 0.075 | 2.638 ± 0.088 | 2.644 ± 0.059 |
| visible / 4096 | 1.287 ± 0.029 | **1.294 ± 0.032** | 1.287 ± 0.031 | 1.121 ± 0.036 | 3.673 ± 0.076 | 2.612 ± 0.045 | 2.588 ± 0.050 |
| visible / 32768 | 1.344 ± 0.060 | **1.336 ± 0.044** | 1.330 ± 0.028 | 1.149 ± 0.026 | 3.742 ± 0.118 | 2.642 ± 0.082 | 2.672 ± 0.081 |
| off_right / 1 | 2.050 ± 0.037 | 2.027 ± 0.040 | 2.257 ± 0.022 | 1.317 ± 0.022 | 1.428 ± 0.025 | 1.537 ± 0.048 | 1.502 ± 0.038 |
| off_right / 4 | 1.057 ± 0.013 | **1.015 ± 0.016** | 0.819 ± 0.028 | 0.815 ± 0.011 | 1.393 ± 0.018 | 1.034 ± 0.022 | 1.048 ± 0.012 |
| off_right / 16 | 0.785 ± 0.017 | **0.753 ± 0.020** | 0.567 ± 0.007 | 0.743 ± 0.025 | 1.393 ± 0.018 | 0.932 ± 0.024 | 0.945 ± 0.017 |
| off_right / 64 | 1.311 ± 0.022 | **0.555 ± 0.006** | 0.566 ± 0.013 | 0.763 ± 0.024 | 1.412 ± 0.035 | 0.976 ± 0.027 | 0.942 ± 0.018 |
| off_right / 4096 | 1.274 ± 0.015 | **0.556 ± 0.014** | 0.552 ± 0.006 | 0.720 ± 0.012 | 1.375 ± 0.018 | 0.912 ± 0.015 | 0.871 ± 0.015 |
| off_right / 32768 | 1.329 ± 0.051 | **0.572 ± 0.011** | 0.571 ± 0.015 | 0.761 ± 0.033 | 1.405 ± 0.029 | 0.939 ± 0.026 | 0.949 ± 0.042 |
| behind / 1 | 2.056 ± 0.045 | 2.087 ± 0.072 | 2.301 ± 0.062 | 1.338 ± 0.046 | 1.230 ± 0.015 | 1.236 ± 0.027 | 1.228 ± 0.026 |
| behind / 4 | 1.077 ± 0.025 | 1.019 ± 0.024 | 0.679 ± 0.012 | 0.841 ± 0.024 | 0.828 ± 0.020 | 0.771 ± 0.021 | 0.721 ± 0.014 |
| behind / 16 | 0.779 ± 0.015 | 0.759 ± 0.011 | 0.398 ± 0.007 | 0.733 ± 0.015 | 0.842 ± 0.016 | 0.643 ± 0.011 | 0.604 ± 0.019 |
| behind / 64 | 0.385 ± 0.008 | **0.386 ± 0.007** | 0.388 ± 0.009 | 0.772 ± 0.026 | 0.856 ± 0.015 | 0.694 ± 0.025 | 0.658 ± 0.014 |
| behind / 4096 | 0.390 ± 0.009 | **0.445 ± 0.017** | 0.447 ± 0.008 | 0.749 ± 0.022 | 0.864 ± 0.021 | 0.641 ± 0.017 | 0.630 ± 0.019 |
| behind / 32768 | 0.416 ± 0.015 | **0.465 ± 0.033** | 0.456 ± 0.017 | 0.780 ± 0.026 | 0.894 ± 0.041 | 0.671 ± 0.026 | 0.661 ± 0.029 |

**Native verdict, per list** (the same run; each list prepares its planes):

| Distribution / list | before_batch | integra_batch | integra_packets | integra_single | bevy | three_port | playcanvas_port |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | 6.168 ± 0.083 | 3.711 ± 0.089 | 4.065 ± 0.067 | 3.231 ± 0.056 | 3.084 ± 0.310 | 3.731 ± 0.310 | 4.255 ± 0.256 |
| mixed / 4 | 2.020 ± 0.028 | **1.333 ± 0.021** | 1.763 ± 0.037 | 1.302 ± 0.018 | 2.199 ± 0.225 | 2.263 ± 0.276 | 2.175 ± 0.270 |
| mixed / 16 | 0.897 ± 0.014 | **0.879 ± 0.015** | 0.869 ± 0.009 | 0.875 ± 0.012 | 2.553 ± 0.321 | 2.330 ± 0.272 | 1.803 ± 0.144 |
| mixed / 64 | 0.884 ± 0.015 | **0.689 ± 0.018** | 0.693 ± 0.013 | 0.804 ± 0.020 | 2.452 ± 0.304 | 1.783 ± 0.178 | 1.513 ± 0.172 |
| mixed / 4096 | 0.820 ± 0.030 | **0.633 ± 0.015** | 0.625 ± 0.016 | 0.797 ± 0.028 | 2.810 ± 0.288 | 2.004 ± 0.214 | 1.344 ± 0.169 |
| mixed / 32768 | 0.904 ± 0.022 | **1.216 ± 0.089** | 1.114 ± 0.091 | 1.394 ± 0.050 | 8.351 ± 0.203 | 7.391 ± 0.123 | 7.456 ± 0.108 |
| visible / 1 | 9.748 ± 0.134 | 3.733 ± 0.089 | 4.055 ± 0.099 | 3.167 ± 0.034 | 3.753 ± 0.071 | 3.775 ± 0.122 | 3.691 ± 0.079 |
| visible / 4 | 2.926 ± 0.108 | **1.598 ± 0.043** | 1.887 ± 0.049 | 1.595 ± 0.028 | 3.802 ± 0.057 | 2.622 ± 0.084 | 2.664 ± 0.078 |
| visible / 16 | 1.440 ± 0.060 | **1.221 ± 0.042** | 1.145 ± 0.035 | 1.240 ± 0.048 | 3.855 ± 0.130 | 2.698 ± 0.139 | 2.584 ± 0.032 |
| visible / 64 | 0.930 ± 0.018 | **0.904 ± 0.012** | 0.913 ± 0.015 | 1.111 ± 0.015 | 3.675 ± 0.044 | 2.545 ± 0.031 | 2.562 ± 0.037 |
| visible / 4096 | 0.837 ± 0.022 | **0.859 ± 0.016** | 0.839 ± 0.015 | 1.103 ± 0.028 | 3.768 ± 0.106 | 2.645 ± 0.062 | 2.569 ± 0.065 |
| visible / 32768 | 0.860 ± 0.028 | **0.872 ± 0.025** | 0.922 ± 0.042 | 1.155 ± 0.044 | 3.775 ± 0.130 | 2.643 ± 0.062 | 2.608 ± 0.061 |
| off_right / 1 | 5.986 ± 0.111 | 3.499 ± 0.105 | 3.849 ± 0.073 | 2.813 ± 0.039 | 1.549 ± 0.036 | 2.655 ± 0.024 | 2.502 ± 0.064 |
| off_right / 4 | 1.802 ± 0.043 | 1.308 ± 0.026 | 1.470 ± 0.050 | 1.240 ± 0.021 | 1.447 ± 0.069 | 1.303 ± 0.035 | 1.251 ± 0.034 |
| off_right / 16 | 0.878 ± 0.019 | **0.890 ± 0.029** | 0.647 ± 0.011 | 0.863 ± 0.023 | 1.425 ± 0.051 | 0.954 ± 0.013 | 0.930 ± 0.013 |
| off_right / 64 | 0.971 ± 0.037 | **0.452 ± 0.011** | 0.451 ± 0.011 | 0.778 ± 0.012 | 1.438 ± 0.070 | 1.030 ± 0.017 | 0.930 ± 0.035 |
| off_right / 4096 | 0.846 ± 0.013 | **0.392 ± 0.011** | 0.387 ± 0.016 | 0.742 ± 0.014 | 1.405 ± 0.020 | 0.920 ± 0.010 | 0.883 ± 0.013 |
| off_right / 32768 | 0.918 ± 0.031 | **0.401 ± 0.022** | 0.403 ± 0.025 | 0.775 ± 0.022 | 1.491 ± 0.045 | 1.020 ± 0.043 | 0.954 ± 0.029 |
| behind / 1 | 5.944 ± 0.070 | 3.541 ± 0.086 | 3.969 ± 0.099 | 2.846 ± 0.037 | 1.348 ± 0.029 | 2.370 ± 0.075 | 2.307 ± 0.085 |
| behind / 4 | 1.838 ± 0.056 | 1.288 ± 0.011 | 1.350 ± 0.023 | 1.247 ± 0.014 | 0.840 ± 0.012 | 0.984 ± 0.014 | 0.983 ± 0.020 |
| behind / 16 | 0.854 ± 0.018 | 0.862 ± 0.015 | 0.557 ± 0.014 | 0.853 ± 0.022 | 0.849 ± 0.016 | 0.707 ± 0.015 | 0.642 ± 0.012 |
| behind / 64 | 0.357 ± 0.007 | **0.353 ± 0.004** | 0.354 ± 0.007 | 0.758 ± 0.011 | 0.860 ± 0.027 | 0.688 ± 0.051 | 0.641 ± 0.014 |
| behind / 4096 | 0.287 ± 0.008 | **0.284 ± 0.006** | 0.281 ± 0.004 | 0.723 ± 0.020 | 0.843 ± 0.019 | 0.620 ± 0.014 | 0.541 ± 0.015 |
| behind / 32768 | 0.293 ± 0.008 | **0.292 ± 0.010** | 0.292 ± 0.013 | 0.749 ± 0.021 | 0.858 ± 0.029 | 0.652 ± 0.024 | 0.573 ± 0.027 |

**WASM verdict, prepared** (the same run; Bevy is glam built for SIMD128, three.js and PlayCanvas
are the libraries):

| Distribution / list | before_batch | integra_batch | integra_packets | integra_single | bevy | three | playcanvas |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | 2.493 ± 0.054 | **2.321 ± 0.025** | 2.423 ± 0.018 | 1.811 ± 0.034 | 4.166 ± 0.234 | 9.211 ± 0.252 | 7.467 ± 0.234 |
| mixed / 4 | 1.274 ± 0.021 | **1.142 ± 0.014** | 1.193 ± 0.013 | 1.007 ± 0.012 | 2.560 ± 0.120 | 5.462 ± 0.271 | 4.892 ± 0.097 |
| mixed / 16 | 0.976 ± 0.035 | **0.864 ± 0.024** | 1.016 ± 0.038 | 0.845 ± 0.036 | 2.773 ± 0.169 | 6.755 ± 0.328 | 4.877 ± 0.301 |
| mixed / 64 | 1.209 ± 0.025 | **0.941 ± 0.002** | 0.963 ± 0.023 | 0.776 ± 0.009 | 2.728 ± 0.260 | 5.499 ± 0.240 | 4.546 ± 0.159 |
| mixed / 4096 | 1.198 ± 0.011 | **0.943 ± 0.010** | 0.943 ± 0.012 | 0.766 ± 0.013 | 2.602 ± 0.212 | 5.358 ± 0.298 | 4.572 ± 0.314 |
| mixed / 32768 | 1.276 ± 0.028 | **1.391 ± 0.123** | 1.518 ± 0.103 | 1.342 ± 0.063 | 8.747 ± 0.067 | 12.954 ± 0.493 | 12.394 ± 0.181 |
| visible / 1 | 2.564 ± 0.020 | **2.362 ± 0.023** | 2.366 ± 0.017 | 2.176 ± 0.006 | 3.905 ± 0.039 | 9.057 ± 0.120 | 8.134 ± 0.093 |
| visible / 4 | 1.456 ± 0.023 | **1.356 ± 0.016** | 1.408 ± 0.019 | 1.261 ± 0.015 | 3.884 ± 0.039 | 8.431 ± 0.091 | 7.180 ± 0.121 |
| visible / 16 | 1.207 ± 0.013 | **1.141 ± 0.016** | 1.250 ± 0.011 | 1.097 ± 0.017 | 3.891 ± 0.035 | 8.369 ± 0.256 | 7.197 ± 0.087 |
| visible / 64 | 1.284 ± 0.015 | **1.250 ± 0.014** | 1.255 ± 0.014 | 1.127 ± 0.012 | 3.891 ± 0.034 | 8.408 ± 0.169 | 6.780 ± 0.123 |
| visible / 4096 | 1.264 ± 0.012 | **1.217 ± 0.021** | 1.216 ± 0.021 | 1.075 ± 0.021 | 3.974 ± 0.107 | 8.448 ± 0.148 | 6.831 ± 0.119 |
| visible / 32768 | 1.249 ± 0.023 | **1.209 ± 0.017** | 1.215 ± 0.010 | 1.069 ± 0.021 | 3.899 ± 0.037 | 8.613 ± 0.070 | 7.166 ± 0.154 |
| off_right / 1 | 2.187 ± 0.013 | 1.998 ± 0.017 | 1.992 ± 0.026 | 1.782 ± 0.015 | 1.992 ± 0.008 | 5.242 ± 0.053 | 4.197 ± 0.058 |
| off_right / 4 | 1.135 ± 0.007 | **1.044 ± 0.011** | 0.900 ± 0.007 | 0.944 ± 0.006 | 1.572 ± 0.013 | 4.564 ± 0.059 | 3.487 ± 0.067 |
| off_right / 16 | 0.879 ± 0.008 | **0.792 ± 0.010** | 0.631 ± 0.009 | 0.746 ± 0.007 | 1.569 ± 0.011 | 4.486 ± 0.083 | 3.833 ± 0.072 |
| off_right / 64 | 1.313 ± 0.040 | **0.651 ± 0.016** | 0.649 ± 0.020 | 0.825 ± 0.027 | 1.626 ± 0.058 | 4.660 ± 0.256 | 3.452 ± 0.170 |
| off_right / 4096 | 1.283 ± 0.033 | **0.626 ± 0.009** | 0.624 ± 0.006 | 0.769 ± 0.022 | 1.609 ± 0.040 | 4.488 ± 0.070 | 3.170 ± 0.072 |
| off_right / 32768 | 1.284 ± 0.035 | **0.648 ± 0.024** | 0.638 ± 0.023 | 0.774 ± 0.035 | 1.615 ± 0.035 | 4.853 ± 0.068 | 3.630 ± 0.074 |
| behind / 1 | 2.283 ± 0.056 | 2.082 ± 0.070 | 2.123 ± 0.087 | 2.106 ± 0.128 | 1.902 ± 0.095 | 4.407 ± 0.219 | 3.909 ± 0.263 |
| behind / 4 | 1.144 ± 0.012 | **1.049 ± 0.011** | 0.756 ± 0.007 | 0.957 ± 0.010 | 1.077 ± 0.007 | 3.472 ± 0.053 | 2.895 ± 0.058 |
| behind / 16 | 0.958 ± 0.053 | **0.836 ± 0.025** | 0.565 ± 0.016 | 0.781 ± 0.021 | 1.088 ± 0.016 | 3.669 ± 0.234 | 3.006 ± 0.223 |
| behind / 64 | 0.555 ± 0.014 | **0.543 ± 0.009** | 0.540 ± 0.007 | 0.844 ± 0.037 | 1.075 ± 0.017 | 3.468 ± 0.198 | 2.874 ± 0.052 |
| behind / 4096 | 0.536 ± 0.005 | **0.556 ± 0.016** | 0.555 ± 0.008 | 0.754 ± 0.011 | 1.052 ± 0.015 | 3.348 ± 0.087 | 2.836 ± 0.091 |
| behind / 32768 | 0.562 ± 0.013 | **0.560 ± 0.007** | 0.562 ± 0.010 | 0.769 ± 0.011 | 1.059 ± 0.012 | 3.681 ± 0.037 | 3.361 ± 0.055 |

(The WASM per-list mode is not a verdict: the arenas build on the dev profile, whose many codegen
units keep each non-inline constructor an out-of-line call per list, so every Rust engine, Bevy's
too, pays 20–25 ns for a one-sphere list there. CSVs of both runs are kept with the records.)

**Against the frozen kernel**, the robust gains hold in both modes and both targets: off to the
side 2.3× (0.56 against 1.27–1.33 ns natively, 0.63 against 1.28 in WASM), random spheres 25% up
to 4,096, a one-sphere list that prepares its planes 6.17 → 3.71 ns (the packing is cheaper).
Two rows move the other way in one mode only (behind the camera from 4,096, +14% prepared and
level per list; 32,768 random spheres, +35% per list and +4.5% prepared): on random spheres the
same kernel reads 0.90–1.54 ns at 32,768 depending only on which function it is compiled into
(branch-history aliasing), so this bench cannot resolve them; every one of those rows is still
ahead of every reference by 1.4–6×.

**Against the references**, from 64 spheres integra is ahead on every row of both modes and both
targets: 1.4–6× natively; in WASM 1.9–6.3× ahead of Bevy and 5–9× ahead of three.js and
PlayCanvas, which take 2.8–13 ns a sphere.
**Below the bar, then: short lists of coherent rejections.** In the run above, `ViewCull` lost
behind the camera at 1–32 spheres natively (2.09 against PlayCanvas's 1.23 at one, 0.76 against
0.60 at 16) and off to the side at one (2.03 against Bevy's 1.43), and in WASM behind the camera at
one sphere (2.08 against Bevy's 1.90). The main cause was outside the kernel: below 64 spheres
`ViewCull` ran the single-sphere test, which on coherent rejections is slower than the packets
(behind/16: 0.73 against 0.40).

**Follow-up: `ViewCull` culls in packets from four spheres** (`PACKETS_FROM` in
`crates/render/src/visibility.rs`, was 64). Decisions are unchanged: the packets give each lane's
scalar decision bit for bit (the tests above), and the new
`four_sphere_packets_keep_every_view_decision` drives `ViewCull` itself through every list length
from 0 to 70 (each packet boundary, the old threshold and around it), started at 58 places in a
pool of spheres on every face, edge and corner of a box, tangent, crossing, non-finite and random,
against three views; every view draws exactly what its single-sphere test keeps. In the bench,
`integra_batch` is now this dispatch and `integra_from64` the same kernel under the old one (the
tables above were taken before the change: their `integra_batch` is the old dispatch and their
`integra_packets` packets at every size).

Verdict, prepared (production; release; `quiet --pin 2`, not calm: "6.2 of 16 cores busy, load
9.7, pinned to cores 7,15; while it ran, everything else kept 7.9 cores busy", so the MADs are
wider than above; engines interleaved as always). Native:

| Distribution / list | integra_batch | integra_from64 | before_batch | integra_single | bevy | three_port | playcanvas_port |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | 2.899 ± 0.314 | 2.674 ± 0.235 | 2.879 ± 0.282 | 1.802 ± 0.109 | 3.209 ± 0.423 | 2.881 ± 0.416 | 2.597 ± 0.280 |
| mixed / 4 | **1.258 ± 0.094** | 1.151 ± 0.081 | 1.292 ± 0.121 | 0.900 ± 0.040 | 2.727 ± 0.192 | 2.074 ± 0.241 | 1.764 ± 0.123 |
| mixed / 16 | **1.031 ± 0.063** | 0.866 ± 0.059 | 0.972 ± 0.132 | 0.798 ± 0.038 | 2.417 ± 0.200 | 1.960 ± 0.324 | 1.885 ± 0.341 |
| mixed / 32 | **1.012 ± 0.036** | 0.801 ± 0.039 | 0.918 ± 0.086 | 0.814 ± 0.059 | 2.513 ± 0.238 | 2.091 ± 0.288 | 1.872 ± 0.443 |
| mixed / 64 | **1.075 ± 0.099** | 1.102 ± 0.120 | 1.430 ± 0.123 | 0.852 ± 0.085 | 2.591 ± 0.176 | 1.867 ± 0.243 | 2.065 ± 0.312 |
| visible / 1 | **2.412 ± 0.178** | 2.412 ± 0.190 | 2.638 ± 0.139 | 1.685 ± 0.130 | 4.027 ± 0.348 | 2.901 ± 0.241 | 2.853 ± 0.205 |
| visible / 4 | **1.391 ± 0.074** | 1.305 ± 0.079 | 1.339 ± 0.078 | 1.208 ± 0.072 | 3.755 ± 0.110 | 2.660 ± 0.117 | 2.620 ± 0.078 |
| visible / 16 | **1.358 ± 0.065** | 1.296 ± 0.164 | 1.210 ± 0.055 | 1.154 ± 0.068 | 3.969 ± 0.239 | 2.646 ± 0.100 | 2.725 ± 0.097 |
| visible / 32 | **1.365 ± 0.062** | 1.283 ± 0.139 | 1.222 ± 0.049 | 1.159 ± 0.044 | 3.891 ± 0.250 | 2.685 ± 0.142 | 2.811 ± 0.160 |
| visible / 64 | **1.394 ± 0.077** | 1.441 ± 0.103 | 1.380 ± 0.076 | 1.211 ± 0.075 | 4.230 ± 0.353 | 2.703 ± 0.136 | 2.752 ± 0.097 |
| off_right / 1 | 2.240 ± 0.165 | 2.118 ± 0.071 | 2.321 ± 0.105 | 1.447 ± 0.085 | 1.516 ± 0.049 | 1.610 ± 0.075 | 1.613 ± 0.064 |
| off_right / 4 | **0.886 ± 0.060** | 1.087 ± 0.070 | 1.149 ± 0.082 | 0.871 ± 0.047 | 1.595 ± 0.143 | 1.138 ± 0.060 | 1.127 ± 0.075 |
| off_right / 16 | **0.633 ± 0.060** | 0.871 ± 0.052 | 0.905 ± 0.080 | 0.828 ± 0.075 | 1.703 ± 0.150 | 1.266 ± 0.191 | 1.075 ± 0.079 |
| off_right / 32 | **0.613 ± 0.036** | 0.853 ± 0.078 | 0.978 ± 0.070 | 0.862 ± 0.107 | 1.624 ± 0.162 | 1.212 ± 0.135 | 1.135 ± 0.057 |
| off_right / 64 | **0.591 ± 0.027** | 0.635 ± 0.046 | 1.358 ± 0.076 | 0.823 ± 0.068 | 1.528 ± 0.142 | 1.119 ± 0.107 | 1.062 ± 0.105 |
| behind / 1 | 2.190 ± 0.142 | 2.169 ± 0.130 | 2.366 ± 0.112 | 1.423 ± 0.045 | 1.355 ± 0.109 | 1.381 ± 0.110 | 1.342 ± 0.101 |
| behind / 4 | **0.766 ± 0.062** | 1.058 ± 0.050 | 1.081 ± 0.036 | 0.851 ± 0.045 | 0.910 ± 0.074 | 0.807 ± 0.081 | 0.801 ± 0.089 |
| behind / 16 | **0.448 ± 0.026** | 0.814 ± 0.041 | 0.839 ± 0.022 | 0.801 ± 0.061 | 0.917 ± 0.090 | 0.723 ± 0.057 | 0.656 ± 0.060 |
| behind / 32 | **0.409 ± 0.024** | 0.794 ± 0.038 | 0.868 ± 0.057 | 0.792 ± 0.071 | 0.890 ± 0.051 | 0.773 ± 0.037 | 0.768 ± 0.066 |
| behind / 64 | **0.425 ± 0.011** | 0.423 ± 0.029 | 0.434 ± 0.018 | 0.819 ± 0.043 | 0.916 ± 0.056 | 0.710 ± 0.045 | 0.698 ± 0.024 |

WASM (the same run):

| Distribution / list | integra_batch | integra_from64 | before_batch | integra_single | bevy | three | playcanvas |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | **2.895 ± 0.368** | 2.889 ± 0.333 | 2.889 ± 0.243 | 2.257 ± 0.165 | 4.153 ± 0.663 | 10.867 ± 0.528 | 9.584 ± 0.772 |
| mixed / 4 | **1.448 ± 0.124** | 1.408 ± 0.123 | 1.633 ± 0.138 | 1.385 ± 0.082 | 2.563 ± 0.138 | 6.133 ± 0.438 | 5.349 ± 0.661 |
| mixed / 16 | **1.180 ± 0.042** | 1.132 ± 0.084 | 1.159 ± 0.091 | 0.974 ± 0.113 | 2.278 ± 0.194 | 6.905 ± 0.347 | 5.844 ± 0.549 |
| mixed / 32 | **1.217 ± 0.051** | 1.097 ± 0.100 | 1.303 ± 0.154 | 1.074 ± 0.049 | 2.630 ± 0.410 | 6.265 ± 0.442 | 5.236 ± 0.374 |
| mixed / 64 | **1.213 ± 0.091** | 1.201 ± 0.053 | 1.522 ± 0.094 | 1.108 ± 0.126 | 2.612 ± 0.278 | 6.682 ± 0.403 | 6.112 ± 1.130 |
| visible / 1 | **2.682 ± 0.196** | 2.952 ± 0.358 | 2.898 ± 0.203 | 2.321 ± 0.090 | 4.853 ± 0.389 | 10.813 ± 0.666 | 9.892 ± 0.404 |
| visible / 4 | **1.665 ± 0.164** | 1.753 ± 0.144 | 1.759 ± 0.105 | 1.538 ± 0.114 | 4.451 ± 0.342 | 9.433 ± 0.498 | 8.168 ± 0.299 |
| visible / 16 | **1.443 ± 0.080** | 1.255 ± 0.037 | 1.411 ± 0.097 | 1.269 ± 0.056 | 4.443 ± 0.261 | 9.546 ± 0.158 | 8.046 ± 0.419 |
| visible / 32 | **1.332 ± 0.085** | 1.424 ± 0.055 | 1.490 ± 0.081 | 1.355 ± 0.053 | 4.349 ± 0.100 | 9.332 ± 0.428 | 8.205 ± 0.501 |
| visible / 64 | **1.414 ± 0.087** | 1.387 ± 0.102 | 1.391 ± 0.079 | 1.219 ± 0.035 | 4.281 ± 0.274 | 9.279 ± 0.373 | 7.871 ± 0.523 |
| off_right / 1 | 2.347 ± 0.184 | 2.598 ± 0.263 | 2.917 ± 0.259 | 2.121 ± 0.267 | 2.165 ± 0.101 | 6.148 ± 0.535 | 5.261 ± 0.438 |
| off_right / 4 | **0.924 ± 0.027** | 1.258 ± 0.117 | 1.468 ± 0.131 | 1.141 ± 0.136 | 1.727 ± 0.046 | 5.336 ± 0.412 | 4.034 ± 0.310 |
| off_right / 16 | **0.700 ± 0.046** | 0.939 ± 0.092 | 1.031 ± 0.116 | 0.917 ± 0.121 | 1.733 ± 0.091 | 5.338 ± 0.576 | 4.398 ± 0.214 |
| off_right / 32 | **0.698 ± 0.036** | 1.158 ± 0.136 | 1.346 ± 0.075 | 1.126 ± 0.075 | 1.808 ± 0.071 | 5.651 ± 0.306 | 4.197 ± 0.215 |
| off_right / 64 | **0.700 ± 0.044** | 0.702 ± 0.036 | 1.380 ± 0.046 | 1.051 ± 0.134 | 1.802 ± 0.132 | 4.950 ± 0.210 | 3.741 ± 0.120 |
| behind / 1 | 2.182 ± 0.073 | 2.243 ± 0.122 | 2.895 ± 0.201 | 2.292 ± 0.174 | 2.109 ± 0.044 | 4.548 ± 0.177 | 4.165 ± 0.215 |
| behind / 4 | **0.874 ± 0.081** | 1.543 ± 0.064 | 1.647 ± 0.199 | 1.233 ± 0.197 | 1.378 ± 0.097 | 4.011 ± 0.170 | 3.092 ± 0.186 |
| behind / 16 | **0.595 ± 0.034** | 0.911 ± 0.073 | 1.205 ± 0.128 | 0.925 ± 0.095 | 1.170 ± 0.057 | 3.776 ± 0.228 | 3.205 ± 0.199 |
| behind / 32 | **0.570 ± 0.017** | 1.152 ± 0.120 | 1.288 ± 0.121 | 1.025 ± 0.081 | 1.179 ± 0.103 | 4.029 ± 0.098 | 3.299 ± 0.111 |
| behind / 64 | **0.576 ± 0.021** | 0.568 ± 0.009 | 0.584 ± 0.017 | 1.098 ± 0.089 | 1.210 ± 0.047 | 3.867 ± 0.158 | 3.208 ± 0.044 |

Every list of four or more is now ahead of every reference in both targets: behind the camera at
4–32 spheres 0.41–0.77 natively against 0.66–0.80 for the best port (it lost at all three sizes),
0.57–0.87 in WASM against Bevy's 1.17–1.38; off to the side 0.61–0.89 against 1.08–1.14 natively.
The price is on random and visible lists of 4–63 spheres, where the single test was quicker
(mixed/32 1.01 against 0.80; visible/32 1.37 against 1.28): still 1.4–2.0× ahead of every
reference (the least at mixed/4, 1.26 against 1.76).

**Below the bar: one-sphere lists.** Natively, behind the camera (2.19 against PlayCanvas's 1.34)
and off to the side (2.24 against Bevy's 1.52) at one sphere; in WASM the same two rows are inside
the MADs (2.18 against 2.11, 2.35 against 2.17), and so is random spheres at one natively in this
run (2.90 against 2.60; ahead in the calm run above, 2.45 against 2.87). The test itself is level: a plain loop of
`intersects_sphere` (`integra_single`) takes 1.42 behind (inside the ports' MADs) and 1.45 off the
side (ahead of 1.52). The remaining ~0.8 ns is the list dispatch around a one-sphere list in the
bench's mirror of `ViewCull` (both branches inlined into one window loop), and in production a
one-item `ViewCull::cull` also does its grouping and bucket bookkeeping. Per list (planes packed
for every list, not production) integra still loses at one to four spheres.


**Examined, and an open lead** (native, prepared, ns a sphere, same run). `packet_all` (both
packets, no exit: branchless) takes 1.55 at one sphere on every distribution: ahead of the single
test on random spheres (1.55 against 1.66), behind it on coherent rejections (against 1.32–1.34),
and behind the packets from 64 everywhere (1.14–1.22). One sphere a lane (`objects4`, transposed
by gathers, no exit; `objects4_one` and `objects4_two`, an exit after one or two planes) costs
2.7 ns at one sphere, but from 64 `objects4_two` is ahead of the shipped packets on random (0.79
against 0.99 at 4,096), visible (0.91 against 1.29) and side rejections (0.48 against 0.56), and
behind them behind the camera (0.52 against 0.45), where `objects4_one` leads (0.41). Not a
uniform win, so not adopted; its likely edge is where the plane coefficients come from (scalars
broadcast once per plane, against `Frustum`'s broadcasts from its packed table in every packet),
so a pre-broadcast plane table in `Frustum` is the next candidate, not tried in this pass.

## Sphere/frustum culling: broadcast plane rows and an overlapping last packet (sub-ocean-wbxu, 2026-11-24)

**Machine and method.** Another machine than the sections above: an 11th Gen Core i9-11900H
(Tiger Lake, 8 cores, 16 threads, under WSL2), Rust 1.100.0, Node 24.22.1. The arenas follow
*Method* (under `/tmp/cull-arena`: native with `bevy_math = "=0.20.1"` and the bench crate's
lockfile, release, one codegen unit, thin LTO; WebAssembly a cdylib of `frustum_sphere/wasm.rs` on
the dev profile at opt-level 3 with `+simd128`). three.js and PlayCanvas are the web arena's own
pinned packages (`bench/js/package-lock.json`: three 0.187.0, playcanvas 2.23.3, its ES modules
from `build/playcanvas/src`), not the git checkouts of the tables above: `/work/refs` was absent.
The machine was shared and its load swung between 1 and 26 during the search, so candidates were
compared by hardware events instead of time: user-space cycles and retired instructions of the
bench thread (`perf_event_open`), per sphere, which the load barely moves (cycle MADs of
0.001–0.3 where times swung twofold). The verdict tables are time, under `quiet --pin 2`, their
conditions beside them; native rows 21 interleaved samples, WebAssembly 15.

**Where the lists come from.** `ViewCull::cull` serves the renderer's box, sphere and glass
instances every frame (`ShapeInstances`, `prepare.rs`: level boxes, props and projectiles; shots,
bursts, props and fishing floats; panes of glass, camera only) and transient static-mesh batches
seen by more than one view (`static_mesh/culling.rs`; the game hands only retained batches, so
these come from the CLI tools and regression scenes). Each list is culled against every view of
the frame: the camera, each sun cascade's caster prism, the shelter column, each hero lamp (a
local light, tested by its own scalar path). The lists are tens to hundreds of boxes, a handful to
tens of spheres and a few panes, and one-sphere lists occur (one pane, one shot in flight); per
view, the camera sees a mix with runs rejected together (behind it, off one side), the cascades
most of a list, the shelter column little of it. The single test (`Frustum::intersects_sphere`,
one call a sphere, among other per-item work) serves particles (`back_to_front`), effect
particles, VFX sprites and emitters, fog banks, volumes, models and the local lights' gather:
that is the `integra_single` engine. Retained sets (`InstanceSet`, `box_sets`) take or leave whole
clusters by their spheres (`cluster_ranges`, plane masking) and use neither.

**What changed.**

- `Frustum` keeps, beside its two plane packets, each plane's negated coefficients broadcast to
  four lanes (`broadcast`: six planes of four aligned rows, 384 bytes, built by `Frustum::new`
  once a view). The four-sphere packet multiplies its transposed lanes by these rows, read as
  operands; before, every coefficient of every packet was a scalar load and a shuffle (24 of each
  when all six planes run). This was the open lead above: `objects4` hoisted the same broadcasts
  once a call, and that is where it led the packets.
- `Frustum::cull_spheres(spheres, out, mark)` is the list path, inlined into its caller: under four
  spheres sphere by sphere; from four, whole packets, then a last sphere left over by itself and two
  or three in one last packet overlapping the one before (spheres n − 4 to n), not a scalar tail
  (an overlapping packet for one leftover sphere retested three: 41 instructions a sphere at five
  against 30). `ViewCull::cull` calls it for each view (its mark sets the view's bit, so the
  overlap sets a bit already set), and the bench's `integra_batch` calls the same method; it was
  a macro mirroring the dispatch. The bench gains lists of 5 and 7, the two leftover cases.
- Decisions are unchanged bit for bit: the packet arithmetic, its order and the single test are
  the same; only where the coefficients come from and which packet a list's last spheres fall in
  differ. Checked by the five `frustum` tests (100,000 arbitrary-bit planes and spheres, every lane
  of all 27⁴ axis-box packets, tangency, disabled planes), the new
  `lists_mark_each_sphere_once_with_its_own_decision` (every list length 0–70, started at every
  13th sphere of a pool of 609 arbitrary-bit, ordinary, tangent and non-finite spheres, under a
  camera and arbitrary-bit planes: every sphere marked with the single test's decision, twice only
  where the last packet overlaps and then the same both times, against the scalar ≥ test) and
  `four_sphere_packets_keep_every_view_decision` (through `ViewCull`, lengths 0–70). No digest
  moves; the bench checks every engine against the exact test before timing.

**Why one-sphere lists were slow.** A one-sphere row measures mostly the list code around the
test. Counted, the previous dispatch (single test under four, packets with a scalar tail from
four) retired 87 instructions for a one-sphere list, a plain loop of the same single test 56, the
three.js port 51: the test was level, and the other 31 were the packet path's bookkeeping (chunk
split, tail bounds) kept live across the bench's loop over lists and spilled to the stack. The
overlapping last packet has no tail and little of that state: 57.

**Native verdict, prepared** (release; the calm `quiet --pin 2` run: "4.0 of 16 cores busy, load
10.4, pinned to cores 7,13; while it ran, everything else kept 0.6 cores busy"; thread CPU time,
ns a sphere; bold where `integra_batch` leads every engine). This run predates the leftover rule
(every partial last packet overlapped; lists of 5 and 7 were not in the bench yet); the rule moves
the other rows' code by at most one instruction a sphere, counted:

| Distribution / list | integra_batch | before_batch | integra_single | integra_scalar | bevy | three_port | playcanvas_port |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | **2.576 ± 0.038** | 4.719 ± 0.060 | 2.989 ± 0.033 | 3.118 ± 0.227 | 4.572 ± 0.122 | 3.512 ± 0.497 | 2.897 ± 0.156 |
| mixed / 2 | **1.859 ± 0.009** | 2.614 ± 0.045 | 1.944 ± 0.031 | 4.299 ± 0.206 | 2.994 ± 0.349 | 2.848 ± 0.276 | 2.902 ± 0.175 |
| mixed / 3 | **1.703 ± 0.027** | 2.215 ± 0.118 | 1.697 ± 0.027 | 3.229 ± 0.496 | 2.454 ± 0.080 | 2.435 ± 0.154 | 2.363 ± 0.085 |
| mixed / 4 | **1.488 ± 0.038** | 2.068 ± 0.122 | 1.555 ± 0.060 | 2.845 ± 0.214 | 2.298 ± 0.120 | 2.205 ± 0.209 | 2.247 ± 0.243 |
| mixed / 16 | **1.192 ± 0.021** | 1.551 ± 0.030 | 1.309 ± 0.031 | 3.976 ± 0.200 | 2.167 ± 0.163 | 1.934 ± 0.161 | 2.033 ± 0.218 |
| mixed / 32 | **1.150 ± 0.022** | 1.415 ± 0.009 | 1.270 ± 0.011 | 3.923 ± 0.149 | 2.284 ± 0.173 | 2.529 ± 0.461 | 2.346 ± 0.184 |
| mixed / 64 | **1.157 ± 0.027** | 1.405 ± 0.017 | 1.292 ± 0.017 | 3.790 ± 0.177 | 2.354 ± 0.153 | 2.871 ± 0.408 | 2.421 ± 0.146 |
| mixed / 128 | **1.123 ± 0.016** | 1.373 ± 0.023 | 1.267 ± 0.021 | 3.910 ± 0.216 | 2.593 ± 0.198 | 3.129 ± 0.131 | 1.938 ± 0.158 |
| mixed / 4096 | **1.130 ± 0.024** | 1.342 ± 0.013 | 1.351 ± 0.040 | 4.037 ± 0.186 | 3.063 ± 0.223 | 2.711 ± 0.316 | 2.036 ± 0.145 |
| mixed / 32768 | **1.267 ± 0.030** | 1.454 ± 0.049 | 2.138 ± 0.090 | 9.342 ± 0.309 | 9.409 ± 0.190 | 8.985 ± 0.212 | 8.292 ± 0.218 |
| visible / 1 | **3.242 ± 0.124** | 4.361 ± 0.206 | 3.098 ± 0.188 | 5.074 ± 0.131 | 5.333 ± 0.240 | 5.040 ± 0.140 | 4.989 ± 0.229 |
| visible / 2 | **2.605 ± 0.045** | 2.893 ± 0.046 | 2.294 ± 0.044 | 4.699 ± 0.052 | 4.654 ± 0.094 | 4.666 ± 0.085 | 4.606 ± 0.035 |
| visible / 3 | **2.827 ± 0.278** | 2.849 ± 0.294 | 2.507 ± 0.363 | 5.016 ± 0.361 | 5.454 ± 0.939 | 5.569 ± 0.769 | 5.905 ± 0.995 |
| visible / 4 | **1.671 ± 0.032** | 2.417 ± 0.047 | 2.047 ± 0.029 | 4.648 ± 0.050 | 4.335 ± 0.047 | 4.667 ± 0.091 | 4.657 ± 0.096 |
| visible / 16 | **1.469 ± 0.030** | 1.955 ± 0.032 | 1.895 ± 0.025 | 4.596 ± 0.075 | 4.125 ± 0.056 | 4.503 ± 0.041 | 4.497 ± 0.038 |
| visible / 32 | **1.452 ± 0.020** | 1.932 ± 0.024 | 2.004 ± 0.014 | 4.672 ± 0.056 | 4.191 ± 0.031 | 4.599 ± 0.054 | 4.595 ± 0.038 |
| visible / 64 | **1.421 ± 0.013** | 1.904 ± 0.042 | 1.910 ± 0.033 | 4.680 ± 0.067 | 4.315 ± 0.138 | 4.620 ± 0.062 | 4.673 ± 0.126 |
| visible / 128 | **1.421 ± 0.010** | 1.864 ± 0.042 | 1.849 ± 0.016 | 4.687 ± 0.038 | 4.174 ± 0.021 | 4.582 ± 0.030 | 4.569 ± 0.021 |
| visible / 4096 | **1.416 ± 0.024** | 1.877 ± 0.076 | 1.817 ± 0.025 | 4.636 ± 0.107 | 4.123 ± 0.085 | 4.555 ± 0.064 | 4.620 ± 0.097 |
| visible / 32768 | **1.367 ± 0.007** | 1.811 ± 0.024 | 1.785 ± 0.021 | 4.600 ± 0.061 | 4.041 ± 0.025 | 4.466 ± 0.030 | 4.494 ± 0.033 |
| off\_right / 1 | **2.538 ± 0.085** | 3.831 ± 0.078 | 2.424 ± 0.010 | 2.646 ± 0.071 | 2.619 ± 0.044 | 2.605 ± 0.054 | 2.592 ± 0.029 |
| off\_right / 2 | **1.773 ± 0.021** | 2.491 ± 0.064 | 1.736 ± 0.042 | 2.025 ± 0.041 | 2.085 ± 0.028 | 2.004 ± 0.025 | 1.997 ± 0.028 |
| off\_right / 3 | **1.679 ± 0.041** | 2.024 ± 0.041 | 1.544 ± 0.044 | 1.817 ± 0.028 | 1.923 ± 0.032 | 1.798 ± 0.028 | 1.817 ± 0.050 |
| off\_right / 4 | **1.061 ± 0.009** | 1.518 ± 0.020 | 1.404 ± 0.019 | 1.677 ± 0.021 | 1.810 ± 0.016 | 1.681 ± 0.027 | 1.684 ± 0.020 |
| off\_right / 16 | **0.816 ± 0.005** | 0.977 ± 0.007 | 1.240 ± 0.008 | 1.841 ± 0.009 | 1.958 ± 0.013 | 1.786 ± 0.016 | 1.596 ± 0.044 |
| off\_right / 32 | **0.752 ± 0.006** | 0.865 ± 0.007 | 1.419 ± 0.031 | 1.659 ± 0.020 | 1.738 ± 0.028 | 1.651 ± 0.031 | 1.645 ± 0.018 |
| off\_right / 64 | **0.810 ± 0.058** | 0.869 ± 0.044 | 1.396 ± 0.061 | 1.631 ± 0.057 | 1.690 ± 0.097 | 1.615 ± 0.060 | 1.673 ± 0.096 |
| off\_right / 128 | **0.775 ± 0.022** | 0.810 ± 0.022 | 1.359 ± 0.045 | 1.571 ± 0.036 | 1.628 ± 0.052 | 1.615 ± 0.078 | 1.535 ± 0.014 |
| off\_right / 4096 | **0.723 ± 0.011** | 0.786 ± 0.011 | 1.298 ± 0.025 | 1.510 ± 0.023 | 1.529 ± 0.029 | 1.503 ± 0.018 | 1.506 ± 0.015 |
| off\_right / 32768 | **0.734 ± 0.011** | 0.793 ± 0.008 | 1.315 ± 0.020 | 1.542 ± 0.025 | 1.544 ± 0.015 | 1.533 ± 0.032 | 1.533 ± 0.026 |
| behind / 1 | 2.447 ± 0.036 | 3.833 ± 0.080 | 2.428 ± 0.089 | 2.172 ± 0.031 | 2.161 ± 0.036 | 2.163 ± 0.047 | 2.155 ± 0.037 |
| behind / 2 | 1.768 ± 0.017 | 2.458 ± 0.042 | 1.720 ± 0.031 | 1.511 ± 0.020 | 1.543 ± 0.020 | 1.526 ± 0.023 | 1.495 ± 0.023 |
| behind / 3 | 1.704 ± 0.047 | 2.099 ± 0.068 | 1.574 ± 0.034 | 1.358 ± 0.035 | 1.409 ± 0.044 | 1.349 ± 0.034 | 1.358 ± 0.033 |
| behind / 4 | **0.946 ± 0.012** | 1.349 ± 0.007 | 1.462 ± 0.013 | 1.246 ± 0.015 | 1.289 ± 0.024 | 1.257 ± 0.013 | 1.249 ± 0.028 |
| behind / 16 | **0.624 ± 0.009** | 0.738 ± 0.006 | 1.240 ± 0.015 | 1.008 ± 0.017 | 1.065 ± 0.011 | 1.199 ± 0.016 | 0.993 ± 0.014 |
| behind / 32 | **0.587 ± 0.018** | 0.661 ± 0.029 | 1.455 ± 0.034 | 1.214 ± 0.068 | 1.245 ± 0.070 | 1.211 ± 0.069 | 1.169 ± 0.047 |
| behind / 64 | **0.549 ± 0.004** | 0.694 ± 0.007 | 1.381 ± 0.006 | 1.080 ± 0.008 | 1.094 ± 0.008 | 1.070 ± 0.014 | 1.072 ± 0.013 |
| behind / 128 | **0.593 ± 0.011** | 0.614 ± 0.008 | 1.329 ± 0.023 | 1.009 ± 0.011 | 1.019 ± 0.010 | 1.004 ± 0.013 | 0.997 ± 0.009 |
| behind / 4096 | **0.553 ± 0.007** | 0.555 ± 0.008 | 1.302 ± 0.023 | 0.975 ± 0.015 | 0.967 ± 0.013 | 0.969 ± 0.008 | 0.972 ± 0.015 |
| behind / 32768 | **0.544 ± 0.006** | 0.550 ± 0.006 | 1.277 ± 0.013 | 0.961 ± 0.008 | 0.957 ± 0.004 | 0.965 ± 0.012 | 0.970 ± 0.009 |

Natively `integra_batch` leads 37 of 40 rows, and is faster than the frozen kernel
(`before_batch`) on all 40: random spheres 1.34 → 1.13 at 4,096 (Bevy 3.06, three.js port 2.71,
PlayCanvas port 2.04), visible 1.88 → 1.42 (4.12), off to the side 0.79 → 0.72 (1.50), behind the
camera 0.555 → 0.553 at 4,096 (0.97) and 1.35 → 0.95 at four; one-sphere lists 3.83–4.72 → 2.45–3.24.
off\_right/1 leads by less than its MAD (2.538 ± 0.085 against PlayCanvas 2.592 ± 0.029; counted,
12.02 cycles against 12.02–12.10 for all three ports): a tie. The three rows it loses are below.

The shipped code in two later quiet runs that were not calm (3.2 and 4.3 cores busy elsewhere,
times up to twice the calm ones): 45 and 44 of 48 rows ahead, slower than the frozen kernel only
inside the MADs (visible/3, off\_right/64, behind/64); behind/1–3 lost in both; mixed/7 lost in the
noisier run inside its MAD (2.635 ± 0.623 against the three.js port's 2.392 ± 0.668) and led in
the other. Its rows for the leftover cases and the three losses, from the run at 3.2 cores busy
elsewhere ("0.8 of 16 cores busy, load 6.1, pinned to cores 12,15" at its start):

| Distribution / list | integra_batch | before_batch | integra_single | integra_scalar | bevy | three_port | playcanvas_port |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 5 | **1.732 ± 0.112** | 2.429 ± 0.099 | 1.822 ± 0.110 | 2.433 ± 0.187 | 2.587 ± 0.246 | 2.277 ± 0.177 | 2.714 ± 0.297 |
| mixed / 7 | **1.950 ± 0.186** | 2.498 ± 0.252 | 1.840 ± 0.156 | 6.064 ± 0.400 | 2.774 ± 0.184 | 2.259 ± 0.195 | 2.687 ± 0.374 |
| visible / 5 | **2.488 ± 0.402** | 3.699 ± 0.615 | 2.903 ± 0.425 | 7.051 ± 0.952 | 6.341 ± 0.704 | 6.459 ± 0.664 | 6.634 ± 0.764 |
| visible / 7 | **2.517 ± 0.232** | 3.255 ± 0.378 | 2.917 ± 0.301 | 6.428 ± 0.674 | 6.340 ± 0.985 | 6.685 ± 0.778 | 7.072 ± 0.792 |
| off\_right / 5 | **1.417 ± 0.041** | 1.863 ± 0.122 | 1.624 ± 0.082 | 1.941 ± 0.116 | 2.211 ± 0.131 | 1.925 ± 0.114 | 1.962 ± 0.120 |
| off\_right / 7 | **1.283 ± 0.056** | 1.763 ± 0.139 | 1.640 ± 0.147 | 1.944 ± 0.126 | 2.274 ± 0.230 | 1.948 ± 0.174 | 1.991 ± 0.117 |
| behind / 1 | 5.078 ± 0.377 | 8.134 ± 0.666 | 4.939 ± 0.342 | 4.634 ± 0.412 | 4.793 ± 0.496 | 4.381 ± 0.268 | 4.587 ± 0.340 |
| behind / 2 | 3.780 ± 0.689 | 5.107 ± 0.415 | 3.693 ± 0.279 | 3.136 ± 0.310 | 3.287 ± 0.603 | 3.158 ± 0.407 | 3.439 ± 0.275 |
| behind / 3 | 3.315 ± 0.909 | 4.291 ± 0.569 | 3.366 ± 0.436 | 2.811 ± 0.308 | 2.889 ± 0.254 | 2.868 ± 0.234 | 3.033 ± 0.366 |
| behind / 5 | **2.273 ± 0.229** | 3.014 ± 0.173 | 2.969 ± 0.231 | 2.558 ± 0.169 | 2.907 ± 0.226 | 2.518 ± 0.255 | 2.641 ± 0.180 |
| behind / 7 | **1.644 ± 0.257** | 2.722 ± 0.159 | 2.748 ± 0.279 | 1.969 ± 0.495 | 2.347 ± 0.320 | 2.312 ± 0.126 | 2.507 ± 0.266 |


Per list in the calm run (each list prepares its own planes: not production, where `MeshView::new` builds a view's
`Frustum` once a frame) `integra_batch` leads 27 of 40 rows and loses every distribution at lists
of 1–4 except visible 2–4 (behind/1 6.60 against Bevy 2.68, mixed/4 2.53 against the three.js
port 2.21): `Frustum::new` stores 32 rows where Bevy copies six vectors. It is faster than the
frozen kernel per list on 37 of 40 rows, the other three inside the MADs or 6% (behind/64 0.693
against 0.653).

**WebAssembly verdict, prepared** (V8; Bevy is glam built for SIMD128, three.js and PlayCanvas the
libraries; the shipped code; `quiet --pin 2`: "1.6 of 16 cores busy, load 6.0, pinned to cores
11,13; while it ran, everything else kept 3.7 cores busy"):

| Distribution / list | integra_batch | before_batch | integra_single | integra_scalar | bevy | three | playcanvas |
|---|---:|---:|---:|---:|---:|---:|---:|
| mixed / 1 | **4.087 ± 0.220** | 6.763 ± 1.853 | 4.970 ± 1.360 | 4.865 ± 0.623 | 4.368 ± 0.302 | 13.496 ± 2.523 | 19.875 ± 1.567 |
| mixed / 2 | **4.319 ± 1.199** | 4.912 ± 1.046 | 4.439 ± 1.219 | 4.884 ± 1.143 | 5.811 ± 1.648 | 12.352 ± 2.814 | 25.881 ± 2.522 |
| mixed / 3 | **1.982 ± 0.100** | 2.349 ± 0.100 | 2.110 ± 0.136 | 2.822 ± 0.078 | 2.763 ± 0.176 | 7.452 ± 0.219 | 16.954 ± 0.846 |
| mixed / 4 | **1.937 ± 0.028** | 2.343 ± 0.180 | 1.862 ± 0.048 | 2.550 ± 0.058 | 2.479 ± 0.094 | 7.112 ± 0.102 | 15.631 ± 0.836 |
| mixed / 5 | **1.878 ± 0.075** | 2.183 ± 0.079 | 1.824 ± 0.086 | 2.466 ± 0.077 | 2.537 ± 0.193 | 7.572 ± 0.375 | 15.343 ± 0.467 |
| mixed / 7 | **1.949 ± 0.078** | 2.055 ± 0.133 | 1.648 ± 0.048 | 2.346 ± 0.060 | 2.381 ± 0.097 | 7.191 ± 0.322 | 15.793 ± 1.114 |
| mixed / 16 | **1.756 ± 0.060** | 1.878 ± 0.096 | 1.610 ± 0.073 | 2.438 ± 0.132 | 2.408 ± 0.050 | 7.553 ± 0.168 | 16.777 ± 0.830 |
| mixed / 32 | **3.020 ± 0.112** | 3.384 ± 0.256 | 3.319 ± 0.119 | 5.431 ± 0.410 | 4.431 ± 0.475 | 14.617 ± 0.967 | 24.525 ± 1.460 |
| mixed / 64 | **3.628 ± 0.092** | 4.255 ± 0.140 | 4.279 ± 0.153 | 8.102 ± 0.317 | 5.760 ± 0.222 | 19.704 ± 1.609 | 31.767 ± 0.689 |
| mixed / 128 | **3.599 ± 0.047** | 4.166 ± 0.079 | 4.370 ± 0.186 | 7.881 ± 0.641 | 5.804 ± 0.211 | 19.728 ± 1.262 | 32.509 ± 0.751 |
| mixed / 4096 | **1.555 ± 0.169** | 1.557 ± 0.081 | 1.377 ± 0.099 | 2.294 ± 0.187 | 2.254 ± 0.188 | 7.371 ± 0.879 | 16.162 ± 1.220 |
| mixed / 32768 | **2.228 ± 0.179** | 2.270 ± 0.181 | 2.501 ± 0.183 | 10.892 ± 0.765 | 10.805 ± 0.434 | 21.377 ± 0.662 | 35.873 ± 2.590 |
| visible / 1 | **4.723 ± 0.484** | 5.277 ± 0.413 | 4.583 ± 0.391 | 7.811 ± 0.608 | 7.795 ± 0.391 | 17.267 ± 1.150 | 22.592 ± 1.990 |
| visible / 2 | **3.658 ± 0.186** | 3.976 ± 0.122 | 3.601 ± 0.198 | 6.544 ± 0.656 | 6.465 ± 0.277 | 15.854 ± 0.893 | 19.575 ± 2.123 |
| visible / 3 | **3.524 ± 0.251** | 3.364 ± 0.159 | 3.198 ± 0.132 | 6.266 ± 0.338 | 6.172 ± 0.374 | 15.204 ± 1.263 | 19.330 ± 1.362 |
| visible / 4 | **2.891 ± 0.184** | 3.095 ± 0.263 | 2.948 ± 0.328 | 6.208 ± 0.377 | 6.188 ± 0.482 | 16.098 ± 0.530 | 21.278 ± 1.645 |
| visible / 5 | **2.787 ± 0.190** | 3.317 ± 0.169 | 2.910 ± 0.227 | 6.203 ± 0.455 | 5.715 ± 0.411 | 16.090 ± 1.871 | 19.992 ± 0.916 |
| visible / 7 | **2.962 ± 0.100** | 3.052 ± 0.153 | 2.698 ± 0.252 | 6.334 ± 0.339 | 5.825 ± 0.375 | 16.234 ± 1.201 | 19.972 ± 0.621 |
| visible / 16 | **2.375 ± 0.185** | 2.510 ± 0.287 | 2.915 ± 0.177 | 5.897 ± 0.395 | 5.679 ± 0.825 | 15.717 ± 1.233 | 20.037 ± 1.766 |
| visible / 32 | **2.315 ± 0.160** | 2.487 ± 0.133 | 2.976 ± 0.308 | 6.315 ± 0.727 | 5.930 ± 0.612 | 16.644 ± 0.680 | 20.078 ± 1.456 |
| visible / 64 | **2.209 ± 0.109** | 2.372 ± 0.116 | 2.486 ± 0.153 | 6.015 ± 0.322 | 5.466 ± 0.294 | 15.710 ± 1.463 | 18.751 ± 1.387 |
| visible / 128 | **2.175 ± 0.141** | 2.263 ± 0.111 | 2.229 ± 0.163 | 6.067 ± 0.440 | 5.286 ± 0.360 | 15.043 ± 0.853 | 18.358 ± 0.973 |
| visible / 4096 | **2.101 ± 0.264** | 2.234 ± 0.129 | 2.407 ± 0.129 | 5.663 ± 0.551 | 5.270 ± 0.512 | 15.334 ± 0.651 | 19.226 ± 0.982 |
| visible / 32768 | **2.168 ± 0.051** | 2.339 ± 0.154 | 2.252 ± 0.143 | 5.952 ± 0.364 | 5.263 ± 0.226 | 16.042 ± 0.705 | 20.465 ± 0.535 |
| off\_right / 1 | **3.838 ± 0.383** | 4.646 ± 0.363 | 4.186 ± 0.142 | 4.899 ± 0.218 | 4.747 ± 0.178 | 10.156 ± 0.475 | 12.829 ± 1.318 |
| off\_right / 2 | **2.599 ± 0.076** | 3.077 ± 0.101 | 2.864 ± 0.114 | 3.578 ± 0.276 | 3.302 ± 0.282 | 9.065 ± 0.991 | 9.566 ± 1.112 |
| off\_right / 3 | **2.018 ± 0.111** | 2.433 ± 0.181 | 2.237 ± 0.152 | 3.293 ± 0.214 | 3.032 ± 0.148 | 8.801 ± 0.175 | 9.277 ± 0.617 |
| off\_right / 4 | **1.771 ± 0.072** | 2.077 ± 0.125 | 2.071 ± 0.117 | 3.008 ± 0.161 | 3.010 ± 0.213 | 8.801 ± 0.449 | 9.741 ± 0.550 |
| off\_right / 5 | **1.717 ± 0.108** | 2.238 ± 0.266 | 2.145 ± 0.213 | 2.848 ± 0.182 | 2.786 ± 0.208 | 8.511 ± 0.528 | 9.291 ± 0.484 |
| off\_right / 7 | **1.651 ± 0.087** | 1.725 ± 0.229 | 1.797 ± 0.165 | 2.735 ± 0.140 | 2.722 ± 0.141 | 8.938 ± 0.397 | 9.305 ± 0.717 |
| off\_right / 16 | **1.239 ± 0.082** | 1.408 ± 0.068 | 1.780 ± 0.138 | 2.729 ± 0.176 | 2.801 ± 0.130 | 8.259 ± 0.523 | 8.871 ± 0.709 |
| off\_right / 32 | **1.129 ± 0.085** | 1.296 ± 0.093 | 1.781 ± 0.088 | 2.731 ± 0.204 | 2.557 ± 0.101 | 8.022 ± 0.387 | 8.950 ± 0.739 |
| off\_right / 64 | **1.084 ± 0.040** | 1.263 ± 0.055 | 1.754 ± 0.057 | 2.425 ± 0.167 | 2.419 ± 0.104 | 8.159 ± 0.622 | 8.424 ± 0.756 |
| off\_right / 128 | **1.098 ± 0.097** | 1.254 ± 0.098 | 1.599 ± 0.104 | 2.395 ± 0.096 | 2.324 ± 0.078 | 8.433 ± 0.477 | 8.714 ± 0.652 |
| off\_right / 4096 | **1.092 ± 0.085** | 1.244 ± 0.085 | 1.719 ± 0.052 | 2.432 ± 0.247 | 2.505 ± 0.314 | 8.520 ± 0.696 | 8.892 ± 0.704 |
| off\_right / 32768 | **1.189 ± 0.152** | 1.310 ± 0.155 | 1.911 ± 0.166 | 2.493 ± 0.308 | 2.508 ± 0.314 | 9.697 ± 1.302 | 10.753 ± 1.296 |
| behind / 1 | **3.758 ± 0.208** | 4.759 ± 0.249 | 4.006 ± 0.211 | 3.995 ± 0.322 | 4.182 ± 0.380 | 8.419 ± 0.748 | 9.566 ± 0.700 |
| behind / 2 | **2.616 ± 0.206** | 3.297 ± 0.239 | 2.783 ± 0.327 | 2.744 ± 0.284 | 2.987 ± 0.337 | 7.416 ± 1.566 | 7.994 ± 0.751 |
| behind / 3 | **2.091 ± 0.090** | 2.671 ± 0.157 | 2.240 ± 0.130 | 2.444 ± 0.181 | 2.485 ± 0.211 | 6.538 ± 0.683 | 6.965 ± 0.327 |
| behind / 4 | **1.507 ± 0.116** | 1.863 ± 0.067 | 2.137 ± 0.103 | 2.349 ± 0.112 | 2.278 ± 0.130 | 6.377 ± 0.432 | 6.773 ± 0.316 |
| behind / 5 | **1.484 ± 0.113** | 1.783 ± 0.101 | 1.969 ± 0.066 | 2.119 ± 0.142 | 2.120 ± 0.114 | 6.312 ± 0.319 | 6.673 ± 0.458 |
| behind / 7 | **1.299 ± 0.112** | 1.620 ± 0.091 | 1.785 ± 0.102 | 1.886 ± 0.110 | 2.015 ± 0.091 | 6.321 ± 0.569 | 6.240 ± 0.498 |
| behind / 16 | **1.048 ± 0.073** | 1.145 ± 0.053 | 1.743 ± 0.108 | 2.250 ± 0.127 | 2.181 ± 0.134 | 6.112 ± 0.391 | 6.255 ± 0.316 |
| behind / 32 | **0.923 ± 0.074** | 1.008 ± 0.070 | 1.908 ± 0.202 | 1.910 ± 0.137 | 1.883 ± 0.109 | 6.477 ± 0.537 | 6.337 ± 0.409 |
| behind / 64 | **0.918 ± 0.031** | 1.001 ± 0.059 | 1.707 ± 0.056 | 1.766 ± 0.077 | 1.794 ± 0.064 | 5.846 ± 0.175 | 6.042 ± 0.234 |
| behind / 128 | **0.863 ± 0.054** | 1.012 ± 0.097 | 1.693 ± 0.113 | 1.649 ± 0.048 | 1.705 ± 0.158 | 5.822 ± 0.189 | 6.269 ± 0.518 |
| behind / 4096 | **0.849 ± 0.028** | 0.897 ± 0.047 | 1.603 ± 0.039 | 1.677 ± 0.021 | 1.691 ± 0.041 | 6.095 ± 0.189 | 6.213 ± 0.326 |
| behind / 32768 | **0.867 ± 0.046** | 0.909 ± 0.032 | 1.654 ± 0.082 | 1.655 ± 0.119 | 1.691 ± 0.094 | 6.612 ± 0.268 | 6.390 ± 0.212 |

In V8 `integra_batch` leads all 48 rows: one-sphere lists 3.76–4.72 against Bevy's 4.18–7.80
(three.js 8.4–17.3, PlayCanvas 9.6–22.6), behind the camera at 4,096 0.849 against 1.691, random
spheres 1.555 against 2.254. Against the frozen kernel it is faster on 47 of 48, visible/3 inside the
MADs (3.524 ± 0.251 against 3.364 ± 0.159; ahead in the first verdict run, 2.573 against 2.674).

**Still below the bar: one to three spheres behind the camera, natively.** In the calm run behind/1 takes 2.447 ± 0.036 against PlayCanvas's
port 2.155 ± 0.037 (14% slower), behind/2 1.768 ± 0.017 against 1.495 ± 0.023 (18%), behind/3
1.704 ± 0.047 against the three.js port's 1.349 ± 0.034 (26%). Every
port rejects such a sphere at its first plane with one scalar dot product and an exit: 16
instructions for the sphere (four loads, three products, three sums, a compare and the exit), 51
for a one-sphere list in this harness. integra's test first puts the sphere's four values in four
lanes each (four loads and four shuffles), then tests a packet of four planes: 21, and 57 for the
list. The core retires about five instructions a cycle on both, so the cycles follow the count
(10.05 against 11.81 for a one-sphere list, counted). The same packet is why every other
distribution leads: one branch for four planes where the ports branch on every plane (random
spheres at one: 22.5 cycles against 24.8–39.5). In V8 every one of these rows leads.

**Candidates** (retired instructions a sphere, prepared, in the bench's harness; one run, the
counts do not vary between runs; "shipped" is the final dispatch):

| Candidate | behind/1 | behind/2 | behind/3 | behind/4 | mixed/5 | behind/4,096 | mixed/4,096 |
|---|---:|---:|---:|---:|---:|---:|---:|
| three.js port (PlayCanvas the same) | 51.0 | 36.5 | 31.7 | 29.3 | 38.6 | 22.0 | 32.8 |
| Bevy | 52.0 | 37.5 | 32.7 | 30.3 | 39.8 | 23.0 | 34.0 |
| previous production | 87.0 | 57.5 | 47.7 | 30.5 | 42.7 | 13.0 | 26.3 |
| **shipped** | **57.0** | **41.5** | **36.4** | **21.5** | **30.4** | **11.8** | **20.8** |
| single test, plain loop (`integra_single`) | 56.0 | 42.0 | 37.4 | 35.0 | 34.3 | 28.0 | 28.7 |
| broadcast rows, previous dispatch | 87.0 | 57.5 | 47.7 | 29.3 | | 11.8 | 20.8 |
| no size branch (packets, then the tail sphere by sphere) | 99.0 | 63.5 | 51.7 | 28.0 | | 11.8 | 20.8 |
| one index (packets while four remain, then sphere by sphere) | 67.0 | 47.5 | 41.0 | 22.3 | | 13.0 | 22.0 |
| the tail first, then packets | 73.0 | 49.5 | 41.4 | 24.8 | | 11.8 | 20.8 |
| overlapping last packet for one left over too | 58.0 | 42.0 | 36.7 | 21.5 | 41.2 | 11.8 | 20.8 |
| two or three spheres in one packet, the last repeated | 66.0 | 51.5 | 37.0 | 22.5 | | 11.8 | 20.8 |
| the packet loop out of line | 62.0 | 45.0 | 39.4 | 35.3 | | 11.8 | 20.8 |
| two spheres by two planes a register (12 more rows) | 63.0 | 41.0 | 34.7 | 22.0 | | 11.8 | 20.8 |
| scalar early exit below four | 51.0 | 35.0 | 29.4 | 21.3 | | 11.8 | 20.8 |
| the first plane in scalar arithmetic, then the packets | 49.0 | 35.0 | 30.4 | 28.0 | | 21.0 | 30.5 |
| packets stored by the caller in SoA (no transpose; a lone sphere broadcast) | 68.0 | 37.0 | 26.0 | 18.5 | | 8.8 | 17.8 |
| `objects4_two` | 111.0 | 78.5 | 65.7 | 45.5 | | 19.0 | 25.0 |

The scalar early exit below four (`integra_scalar` in the tables) ties the ports behind the
camera, as the same algorithm must (10.40 cycles at one sphere against 10.05), and loses random
spheres (34.6 against 24.8): the trade-off moves, it does not close. Starting with one scalar
plane gains as little behind (10.16) and loses random spheres worse (42.5). Broadcasting the sphere
from one load with integer shuffles (`pshufd`) is folded back by LLVM into the same scalar loads
and shuffles; consuming the broadcasts in the first packet and redoing them for the second (an
empty `asm!` keeping LLVM from merging them) saves two instructions on a rejection and costs three
on a pass (54 for a bare loop, 61 under the dispatch). Spheres stored as SoA packets make long
lists cheapest (8.8 behind, 17.8 random) and spare a lone sphere its shuffles, but the list code
around stored packets costs more than that saves below three spheres (54–68 at one, the lean
form with a lone sphere first included), and the call sites would have to store them; not
adopted. AVX would broadcast from memory in one
load, but the native build targets baseline x86-64, and a run-time choice per list is an
out-of-line call, which alone costs a four-sphere list more than the packets save (the out-of-line
row above). A list's bounding sphere as an early reject costs a pass over the list (a min and a max
per sphere, about one plane test) and rejects only lists wholly outside; the retained sets already
reject by cluster spheres. Not measured.

**The trade-offs the earlier row recorded are gone.** Random and visible lists of 4–63 paid for
the packets against the single test; now the packets lead it from four (mixed/4 1.488 against
1.555, visible/16 1.469 against 1.895, in the verdict above). Behind the camera from 4,096 the
packets were 14% slower than the kernel before sub-park-qu5g in prepared mode; against that
kernel (its dispatch: sphere by sphere below 64), interleaved in an ordinary run at load 12, the
shipped kernel takes 0.687 against 0.753 ns at 4,096 and 0.682 against 0.746 at 32,768 (2.57
against 2.83 cycles, counted), and leads on every distribution from 64.

**A debug assertion in V8.** A `debug_assert_eq!` on the two lengths in `cull_spheres`, compiled
in by the dev profile these WebAssembly arenas use, cost one-sphere lists up to 1 ns in V8 (random
spheres at one, 5.21 with it against 4.23 without, interleaved under the quiet lane); it was
removed. Shipping builds are release and never had it.

## Below the bar, closed: the inverse's guard, the product's AVX check, short culling lists (sub-tea-2we8, 2026-11-25)

**Machines and method.** Times are from the Core Ultra 9 275HX (this sandbox), on the arenas of
*Method* (native release, one codegen unit, thin LTO; WebAssembly a cdylib on the dev profile at
opt-level 3 with `+simd128`, Node 24.22.1), under `quiet --pin 2`, interleaved samples (21 native,
15 WebAssembly), medians ± MAD in ns an item. The sandbox was shared all day: each table names
how busy the rest of the machine was, and the busy runs have MADs of 5–15%. This sandbox's WSL
kernel exposes no PMU, so hardware counters (user-space cycles, retired instructions and branch
misses of the bench thread, `perf_event_open`) come from the i9-11900H (radarsu-omen), through
probes that copy each bench's own loops (`/tmp/tea-arena/native/probe/*_count.rs`). That machine
ran at load 5–20 throughout, so its instruction counts are exact and its cycle counts only
indicative. Static counts are objdump of the bench binaries; V8's are `node --no-liftoff
--print-wasm-code`.

### `Mat4::inverse`: the determinant from the adjugate's first column

**What each side computes before it can return zero** (static, per singular matrix, the bench
binary; glam's `determinant` is what `bevy_guarded` runs first):

| Path to the guard | shuffles | multiplies | adds | instructions |
|---|---:|---:|---:|---:|
| glam `determinant` (six minors of columns z, w; cofactors of column x; a dot product) | 17 | 8 | 6 (+ `andps`) | 64 |
| integra before (Laplace: all twelve minors, then six products) | 20 | 9 | 9 | 76 |
| **integra now** | **17** | **7** | **7** | **63** |

Laplace's expansion by complementary minors cannot test before it has all twelve 2×2 minors.
The cofactors of row 0 need only the six minors of rows 1 to 3 (`c12, c13, c23` of columns c, d and
`s12, s13, s23` of columns a, b, three `[c, -c, s, -s]` vectors): they are the adjugate's first
column `x = v1 c5 − v2 c4 + v3 c3`, and `det = row0 · x`. The kernel now forms those, tests, and only
then forms the other six minors and the columns y, z, w; `x` is reused in the output, so an
invertible matrix computes nothing twice (103 instructions, was 114; Bevy's unguarded `inverse`
115, `bevy_guarded` 175). The unary swizzles (each minor's pair swap, the determinant's two
horizontal steps) go through `Lanes::permute`, an `asm!` `pshufd` on x86-64: LLVM lowers every
float swizzle to `shufps`, which overwrites its source and so needs a `movaps` when the source is
reused, and turns `_mm_shuffle_epi32` back into `shufps` (68 → 63 instructions before the guard,
111 → 103 in all; the browser build keeps `i32x4_shuffle`). Tried and dropped: an ordered float
guard, `det.abs() < 1e-20` (the same answer for every input, NaN included), 69 instructions: it
needs a copy of the determinant vector and two constants a matrix.

Retired instructions a matrix on the i9 (exact): singular/32 integra 64.5, `bevy_guarded` 65.6,
before 77.4; singular/3,200 63.0, 64.0, 76.0; dense/32 104.5, Bevy `inverse` 116.6,
`bevy_guarded` 176.6, before 115.4.

**Correctness.** 25,000 matrices a dataset against f64 pivoted elimination: dense worst error
1.11e-7 over `1 + |reference|` (before 7.6e-8, Bevy 9.6e-8, the original 1.26e-7), identity residual
4.5e-7; every set within 1e-5. The determinant now rounds as a dot product of row 0 with its
cofactors, so the inverse's low bits change; native and browser run the same operations in the
same order, so their bits still agree. The guard keeps its semantics (zero below 1e-20 by
magnitude, NaN and infinities not zero); `math::tests` (the cutoff ±1 step, singular blocks,
permutations, 10,000 dense and camera matrices) pass.

Native (release; "1.1 of 16 cores busy … everything else kept 1.2 cores busy"; `laplace` is the
kernel before this pass, frozen in `matrix_inverse/laplace.rs`):

| Dataset / count | previous | laplace | **integra** | Bevy `inverse` | `inverse_or_zero` | Bevy at integra's guard |
|---|---:|---:|---:|---:|---:|---:|
| dense / 1 | 16.598 ± 0.221 | 5.699 ± 0.094 | **5.686 ± 0.060** | 5.704 ± 0.104 | 7.200 ± 0.076 | 7.170 ± 0.055 |
| dense / 32 | 16.284 ± 0.190 | 4.565 ± 0.048 | **4.312 ± 0.050** | 4.557 ± 0.035 | 6.708 ± 0.089 | 6.913 ± 0.038 |
| dense / 3,200 | 16.221 ± 0.186 | 4.618 ± 0.068 | **4.397 ± 0.065** | 4.785 ± 0.096 | 6.807 ± 0.111 | 7.009 ± 0.110 |
| perspective / 32 | 16.644 ± 0.239 | 4.746 ± 0.118 | **4.406 ± 0.083** | 4.671 ± 0.091 | 6.819 ± 0.102 | 7.105 ± 0.201 |
| perspective / 3,200 | 16.597 ± 0.554 | 4.798 ± 0.094 | **4.448 ± 0.108** | 4.815 ± 0.120 | 7.051 ± 0.227 | 7.076 ± 0.226 |
| orthographic / 32 | 16.637 ± 0.386 | 4.688 ± 0.138 | **4.406 ± 0.118** | 4.681 ± 0.072 | 6.866 ± 0.117 | 7.033 ± 0.122 |
| orthographic / 3,200 | 16.271 ± 0.209 | 4.668 ± 0.089 | **4.394 ± 0.074** | 4.769 ± 0.047 | 6.837 ± 0.110 | 7.034 ± 0.132 |
| affine / 32 | 16.612 ± 0.238 | 4.686 ± 0.100 | **4.393 ± 0.131** | 4.709 ± 0.122 | 6.791 ± 0.094 | 7.134 ± 0.210 |
| affine / 3,200 | 16.382 ± 0.310 | 4.605 ± 0.077 | **4.426 ± 0.081** | 4.785 ± 0.103 | 6.862 ± 0.119 | 7.006 ± 0.065 |
| singular / 1 | 5.704 ± 0.091 | 5.684 ± 0.073 | 5.655 ± 0.084 | 5.630 ± 0.068 | 6.182 ± 0.069 | 5.661 ± 0.068 |
| singular / 32 | 5.042 ± 0.116 | 3.056 ± 0.045 | 2.499 ± 0.015 | 4.598 ± 0.059 | 6.185 ± 0.103 | 2.473 ± 0.053 |
| singular / 3,200 | 5.036 ± 0.053 | 3.096 ± 0.049 | 2.574 ± 0.035 | 4.774 ± 0.090 | 6.241 ± 0.082 | 2.515 ± 0.037 |

(The 1-matrix rows are the call floor.) Every invertible row leads Bevy's unguarded `inverse` by
5–8% and its guarded form by 37–38%, and the kernel before this pass by 4–7%. The singular gap,
26% before (3.13 against 2.49), is inside the MADs: two later runs at 9.9 cores busy elsewhere gave
singular/32 2.886 ± 0.222 and 3.061 ± 0.194 against 2.605 ± 0.050 and 3.082 ± 0.152, singular/3,200
3.110 ± 0.231 and 3.005 ± 0.122 against 3.026 ± 0.186 and 2.907 ± 0.137: `bevy_guarded`'s median
was lower in 5 of the 6 singular comparisons, by 1–11%, each inside the MADs. The two paths do the
same arithmetic and shuffle work (17 shuffles, 14 or 15 vector operations) and integra one
instruction fewer; what is left is which ports the two shuffle mixes land on (integra: two
`movlhps`, two `unpckhpd`, eight `shufps`, five `pshufd`; glam: two `unpckhpd` and fifteen
`shufps`), not work integra does and Bevy skips.

WebAssembly (V8; a run at "3.6 of 16 cores busy … everything else kept 8.1 cores busy", so MADs
of 3–10%): integra leads every row; singular/32 3.723 ± 0.202 against `bevy_guarded` 5.611 ±
0.181, singular/3,200 3.502 ± 0.132 against 5.710 ± 0.236 (before 4.573 and 3.973), dense/3,200
5.479 ± 0.252 against Bevy 9.976 ± 0.990, three.js 92.97, PlayCanvas 24.78.

### Sphere/frustum culling, lists of one to three: the previous kernel stays

**What the ports do.** three.js `Frustum.intersectsSphere` (`src/math/Frustum.js`) negates the
radius once and walks its six planes, `distanceToPoint(center) < -radius` returning at the first;
PlayCanvas `Frustum.containsSphere` (`src/core/shape/frustum.js`) the same with `d <= -radius`
(plus a containment count); Bevy's `Frustum::intersects_sphere` (`bevy_camera/src/primitives.rs`)
a `Vec4` dot product per half-space, `<= 0` returning. Their plane orders are right, left,
bottom, top, far, near (three.js, PlayCanvas) and left, right, bottom, top, near, far (Bevy,
integra's `frustum_planes`); the bench gives every engine integra's planes, and a sphere behind
this camera fails the first plane of either order. Compiled, a port rejects a lone sphere at its
first plane in 16 instructions: four scalar loads of the sphere, an `xorps` for −r, three `movss`
+ `mulss` pairs, two `addss` and one with a memory operand, `ucomiss`, the branch. integra's
single test (sub-ocean-wbxu's kernel) takes 21 to reject at its first packet: four scalar loads
and four `shufps` to broadcast x, y, z and r, then three (`movaps` row, `mulps`) pairs, the adds,
`cmpleps`, `movmskps`, the branch; the broadcasts serve both packets.

**Where short lists come from.** `ViewCull::cull` is called once per list per frame
(`ShapeInstances::prepare`: the level's boxes, its spheres, its panes of glass; transient
static-mesh batches with more than one view) and runs `cull_spheres` once per view: the camera,
each sun cascade's caster prism, the shelter column. A list of one to three is a scene with that
few spheres (one shot in flight, one pane), each culled against every view; the camera may see it
behind, the cascades usually see it inside: the visible case is the one the game runs most.

**Forms tried** (all in one binary, `/tmp/tea-arena/native/probe/frustum_ab.rs`, prepared once per
view, every form's decisions checked against the three.js port's before timing; the same
negated rows and the same products and sums, so the same decisions bit for bit):

- *previous*: sub-ocean-wbxu's kernel, the single test above for each sphere of a short list.
- *consumed*: the sphere loaded once (`movups`) and each lane broadcast with `pshufd` (an `asm!`
  block: LLVM turns `_mm_set1_ps` and `_mm_shuffle_epi32` into `shufps`, which overwrites its
  source) right where one product reads it, the row that `mulps`'s memory operand: 15 instructions
  to reject at the first packet, but the second packet redoes three broadcasts (seven shuffles for
  a visible sphere, against four).
- *kept*: the same load and `pshufd`, the four broadcasts kept for both packets, so each product
  loads its row first (`movaps` + `mulps`): 18 to reject, four shuffles.
- *AVX*: `vbroadcastss` from memory (a load, no shuffle) and three-operand `vmulps` with the row as
  a memory operand, an `asm!` block chosen by a flag `Frustum::new` records: 14 to reject, no
  shuffles at all; *AVX, fallback out of line*: the same with the SSE fallback in a cold function,
  to keep the list loop's registers free.
- *lone sphere old, two or three kept*: the previous test for a list of one, *kept* for two and
  three.

Retired instructions a sphere and cycles on the i9-11900H (idle, load 0.4: these cycles are
clean; a list of one includes the bench's list loop, about 35 instructions for every form):

| Distribution / list | previous | consumed | kept | AVX | AVX, fallback out of line | three.js port |
|---|---:|---:|---:|---:|---:|---:|
| behind / 1 | 57.0 · 11.04 | 51.0 · 10.88 | 54.0 · 10.85 | 56.0 · 11.31 | 56.0 · 11.20 | **51.0 · 10.02** |
| behind / 2 | 41.5 · 8.05 | 35.5 · 7.71 | 38.5 · 7.86 | 39.5 · 7.67 | 39.5 · 7.77 | 37.0 · **7.38** |
| behind / 3 | 36.4 · 7.35 | 30.4 · 6.99 | 33.4 · 7.01 | 32.7 · 6.73 | 32.4 · 6.76 | 32.4 · **6.50** |
| off\_right / 1 | 57.0 · 11.04 | 51.0 · 10.87 | 54.0 · **10.85** | 56.0 · 11.27 | 56.0 · 11.19 | 62.0 · 12.02 |
| off\_right / 3 | 36.4 · 7.40 | 30.4 · 6.99 | 33.4 · 7.01 | 32.7 · **6.66** | 32.4 · 6.74 | 43.4 · 8.37 |
| mixed / 1 | 57.8 · **11.22** | 52.1 · 11.27 | 54.8 · 11.40 | 56.9 · 12.09 | 56.9 · 12.21 | 61.8 · 11.93 |
| mixed / 3 | 37.1 · 8.09 | 31.3 · 7.61 | 34.1 · 7.34 | 33.6 · **7.11** | 33.3 · 7.18 | 43.1 · 8.73 |
| visible / 1 | 66.0 · **14.06** | 63.0 · 15.10 | 63.0 · 14.51 | 66.0 · 14.77 | 66.0 · 14.44 | 104.0 · 22.54 |
| visible / 2 | 50.0 · 11.94 | 47.0 · 12.82 | 47.0 · 11.89 | 50.0 · 11.77 | 50.0 · **11.75** | 90.0 · 21.94 |
| visible / 3 | 44.4 · 11.77 | 41.4 · 11.52 | 41.4 · 11.15 | 43.4 · **10.80** | 43.4 · 11.35 | 85.4 · 21.54 |

Three more idle passes gave the same cycles to within 1% (visible/1: previous 14.05–14.19, kept
14.49–14.52, consumed 15.10–15.12). Built with every branch target aligned to 64 bytes
(`-align-all-nofallthru-blocks=6`, the same for every form) the gap stays (visible/1 14.08–14.12
against kept's 14.47–14.50), so it is not loop placement; but the same *kept* source moved 3.5% on
behind/1 between two builds of the probe (10.84 and 11.23 cycles), the size of most of the gaps
here. *Lone sphere old, two or three kept* retired 62 instructions on behind/1 and 71 on visible/1:
two single tests in one list path make the list loop spill.

Native, prepared, ns a sphere on the 275HX (the median of three interleaved runs at "0.4 of 16
cores busy … everything else kept 1.2 cores busy"; each run's MADs 0.5–3%):

| Distribution / list | previous | consumed | kept | AVX | three.js port |
|---|---:|---:|---:|---:|---:|
| behind / 1 | 1.306 | 1.210 | 1.315 | 1.320 | **1.196** |
| behind / 2 | 0.996 | **0.802** | 0.903 | 0.915 | 0.901 |
| behind / 3 | 0.889 | **0.738** | 0.806 | 0.774 | 0.808 |
| off\_right / 1 | 1.319 | **1.198** | 1.304 | 1.319 | 1.479 |
| off\_right / 2 | 0.985 | **0.800** | 0.896 | 0.906 | 1.190 |
| off\_right / 3 | 0.851 | **0.733** | 0.798 | 0.759 | 1.087 |
| mixed / 1 | 1.295 | **1.249** | 1.293 | 1.476 | 2.987 |
| mixed / 2 | 0.986 | **0.838** | 0.918 | 0.972 | 1.884 |
| mixed / 3 | 0.865 | **0.784** | 0.798 | 0.902 | 1.612 |
| visible / 1 | 1.501 | **1.495** | 1.498 | 1.602 | 2.595 |
| visible / 2 | 1.210 | 1.343 | **1.106** | 1.212 | 2.568 |
| visible / 3 | 1.159 | 1.312 | **1.055** | **1.055** | 2.503 |

(A fourth set of three, at 6.8 cores busy elsewhere, ranked the forms the same way and put the AVX
fallback out of line at 1.47–1.57 on behind/1 and 1.71–1.87 on visible/1, behind the previous
kernel's 1.40–1.47 and 1.60–1.70.)

**The trade-off.** No form leads the ports behind the camera without costing the visible case:

- *consumed* is the only one level with the ports at behind/1 on the 275HX (1.210 against 1.196),
  and it is 11–13% slower than the previous kernel on visible lists of two and three there (and
  7% on visible/1–2 on the i9): a visible sphere's second packet redoes three broadcasts, three
  shuffle uops more.
- *kept* is no slower than the previous kernel on any visible row of the 275HX (visible/1 1.498
  against 1.501, two and three 9% faster) and faster everywhere else there, but it does not reach
  the ports at behind/1 (1.315 against 1.196), and on the i9 its visible/1 is 3% slower (14.51
  against 14.06 cycles, in every pass and build).
- *AVX* removes every shuffle, but the flag check and the second path cost the list loop more
  than the broadcasts save: visible/1 and mixed/1 7–14% slower than the previous kernel on the
  275HX.

The mechanism is SSE2's two-operand form. Each of x, y, z feeds two products, one per packet, and
a broadcast is a shuffle uop (SSE2 has no broadcast load). Either the second packet broadcasts
again (three shuffles: *consumed*), or the first packet must not overwrite its broadcasts, so each
of its products loads its row into a register first (three instructions: *kept*, and the previous
kernel, whose four scalar loads add three more). The shuffles cost the visible case; the
instructions cost the rejection. Only a three-operand multiply with a memory operand (AVX) does
neither, and its run-time choice costs more at this list size than it saves. Against the ports
the gap is the four broadcasts: a scalar test rejects at its first plane with no shuffles, and on
the i9, where vector and integer uops share ports 0, 1 and 5, even *consumed*'s equal instruction
count (51 against 51) leaves it 0.9 cycles behind. A form that rejects in the ports' uops cannot
have broadcast, so it pays their per-plane cost after that: 27 instructions for a sphere rejected
at the second plane, 71 for a visible one (the packets: 15–18 and 28–31). The ports' own exit at
integra's contract (`integra_scalar` in the bench) ties them behind the camera and loses the other
distributions by 18–65% (instructions, i9) and 23–146% (time, 275HX).

So short lists keep sub-ocean-wbxu's kernel, the visible case first: behind/1–3 stay a trade-off,
9–10% behind the ports on the 275HX (behind/1 1.306 against 1.196; behind/2 and 3 0.996 and 0.889
against 0.901 and 0.808), while every other short-list row leads them, by up to 2.3×. *kept* is the form
to revisit if the 275HX's numbers are the ones that count: it improves on the previous kernel there
on every row and still trails the ports at behind/1.

### `Mat4::mul`: one compare for the AVX check, and the right factor kept in registers

The row's gap was not the kernel but its dispatch. Per product through a temporary the bench's
loop ran: load the right factor (4), store it to the temporary (4), `is_x86_feature_detected!`
(a cache load, a test for "not yet detected" with a call behind it, a bit test: 5), reload the
right factor from the temporary (4), the kernel. The reload was there because the cache's slow
path is a call on the way to the kernel, across which the right columns would not survive in
registers, and the columns were read after an atomic load, which keeps LLVM from forwarding the
stored values to them. Now `Mat4::mul` reads the columns first (`vex::columns`) and checks one
byte (`AVX`: unknown, no, yes; `cmp`, `je` on the fast path); the byte is set by a cold
`detect_avx` on the slow path, whose product takes the lane kernel, which has the same bits. Per
product through a temporary: 70 instructions, was 72, against Bevy's 71 (pairs/3,200, retired, i9;
pairs/32 71.6 against 72.6, fixed left/3,200 66.0 against 67.0, chain 63.8 against 67.9). Same
bits: `both_multiplication_kernels_give_the_same_bits` (200,000 products with zeros, infinities,
NaNs, subnormals) passes against the new kernel entry.

Native (release; a run at 9.9 cores busy elsewhere, so MADs of 2–5%; `lanes` is Bevy's strategy,
sixteen register shuffles, in integra's lane kernel):

| Shape / count | Original loop | lanes | **integra** | integra, factor in place | Bevy |
|---|---:|---:|---:|---:|---:|
| pairs dense / 32 | 3.353 ± 0.049 | 3.192 ± 0.094 | **2.581 ± 0.069** | 2.379 ± 0.055 | 3.170 ± 0.104 |
| pairs dense / 3,200 | 3.508 ± 0.103 | 3.225 ± 0.096 | **2.789 ± 0.057** | 2.437 ± 0.124 | 3.193 ± 0.131 |
| pairs affine / 32 | 3.450 ± 0.081 | 3.178 ± 0.085 | **2.567 ± 0.127** | 2.333 ± 0.081 | 3.115 ± 0.063 |
| pairs affine / 3,200 | 3.669 ± 0.215 | 3.338 ± 0.150 | **2.850 ± 0.071** | 2.470 ± 0.060 | 3.349 ± 0.127 |
| pairs camera / 32 | 3.572 ± 0.070 | 3.488 ± 0.193 | **2.696 ± 0.097** | 2.575 ± 0.157 | 3.357 ± 0.101 |
| pairs camera / 3,200 | 3.922 ± 0.228 | 3.487 ± 0.094 | **2.979 ± 0.099** | 2.661 ± 0.134 | 3.525 ± 0.144 |
| fixed left affine / 32 | 3.540 ± 0.103 | 3.366 ± 0.185 | **2.580 ± 0.107** | 2.504 ± 0.071 | 3.375 ± 0.154 |
| fixed left affine / 3,200 | 4.031 ± 0.169 | 3.803 ± 0.131 | **3.032 ± 0.105** | 2.830 ± 0.071 | 3.776 ± 0.105 |
| fixed left camera / 32 | 3.961 ± 0.120 | 3.782 ± 0.091 | **2.910 ± 0.069** | 2.791 ± 0.155 | 3.815 ± 0.159 |
| fixed left camera / 3,200 | 3.959 ± 0.097 | 3.777 ± 0.048 | **3.116 ± 0.114** | 2.809 ± 0.072 | 3.783 ± 0.091 |
| chain affine / 32 | 6.409 ± 0.284 | 3.613 ± 0.140 | **3.078 ± 0.054** | 3.010 ± 0.056 | 3.629 ± 0.155 |

Three such runs: integra led Bevy on every row from 32 products in all three, pairs/3,200 dense
3.355 / 2.789 / 3.480 against 3.814 / 3.193 / 3.965 (12–13%; before this pass 2.847 against 2.894).
The 1-product rows are the call floor (5.6–6.3 ns for every engine, 121 instructions a call for
both): integra's median lower in 6 of their 9 comparisons.

**WebAssembly: identical code.** The lane kernel and glam's SIMD128 `Mat4 * Mat4` (`mul_vec4` per
column: `x_axis * rhs.xxxx + y_axis * rhs.yyyy + …`) compile to the same WebAssembly: in the
arena's `run`, the pairs, fixed-left and chain loops of the two engines are 208, 209 and 236 lines
of `wasm-opt --print` that differ only in their label names (identical opcodes and operands,
sixteen `i8x16.shuffle` broadcasts, sixteen `f32x4.mul`, twelve `f32x4.add` a product), so V8
compiles the same instructions. In a run at 9.9 cores busy elsewhere integra's median was lower on
10 of 14 rows, Bevy's on 4, every gap inside the MADs (pairs/3,200 dense 3.692 ± 0.158 against
3.726 ± 0.126); sub-park-qu5g's calm run had them within ±2.3% both ways.

### `Mat4::perspective` against Bevy's camera: a cheaper contract

Bevy's camera projection is `perspective_infinite_reverse`: no far plane. For fov 0.05, aspect 1.5,
near 0.1, far 500, integra gives `[2][2] = 2.0004e-4`, `[3][2] = 0.10002`, Bevy's camera `0` and
`0.1`. A point 600 m ahead (past the far plane) gets depth −3.3e-5 from integra (clipped) and
1.67e-4 from Bevy (drawn); at the far plane, 0 and 2.0e-4. The renderer depends on the far plane:
`frustum_planes` takes row 2 of the view-projection as the far plane every view culls with
(`MeshView`, `ViewCull`, the lights), and Bevy's row 2 is `[0, 0, 0, 0.1]`, a plane with no normal
that passes everything. Bevy's algorithm at integra's contract is glam's finite `perspective`
(its camera's lens, `sin_cos` and two divisions, plus `1 / (far − near)` and its products: the
operations a reversed finite form needs too): `bevy_finite`.

Native narrow lenses (three runs at 9.9 cores busy elsewhere): narrow/64 integra 2.730 / 2.506 /
3.004 against `bevy_finite` 3.369 / 2.989 / 3.739 (16–20% ahead in all three) and the camera's
2.462 / 2.226 / 2.930 (behind it by 2.5–13%); narrow/1 3.795 / 3.955 / 4.546 against 4.533 / 4.351 /
5.550 and 3.959 / 3.761 / 4.578. Retired instructions a matrix (i9) at narrow/64: integra 60.7,
`bevy_finite` 73.7, the camera 54.7 (no far term; glibc's `sinf`/`cosf` take short paths for these
small angles). In V8 integra leads both of Bevy's forms on every row (glam's `sin_cos` is a software
routine there).

### `Mat4::orthographic`, one box: where the output lands

Static counts a call of one box, the bench binary: integra 61 instructions, Bevy's
`orthographic` 72, its camera form 71 (i9 retired: 68, 79, 77 a call; 35.5 against 44.5 a box at 64).
integra's five quotients go into two `divps` (`[1, ·, −(r+l), −(t+b)] / [n−f, ·, r−l, t−b]` and the two
`2 / width`); glam takes three reciprocals and multiplies. The difference at one box is in the
stores: LLVM merges integra's runs of zeros into 16-byte stores across column boundaries, at
offsets 4, 24 and 40 of the matrix, and when the matrix straddles a 64-byte line one of them is
split across two lines; glam builds each column in a register (its 11 extra instructions) and
stores four 16-byte columns, which never split. One box per call, the output at each 16-byte offset
of a 64-byte line (`ortho_align`, both sides the same buffer; two runs, "everything else kept 3.9
cores busy"):

| Output offset | integra | glam `orthographic` |
|---|---:|---:|
| 0 | **1.293 ± 0.063**, **1.265 ± 0.030** | 1.634 ± 0.076, 1.545 ± 0.043 |
| 16 | **1.431 ± 0.026**, **1.437 ± 0.040** | 1.528 ± 0.031, 1.560 ± 0.052 |
| 32 | 1.652 ± 0.057, 1.644 ± 0.055 | **1.538 ± 0.041**, **1.542 ± 0.060** |
| 48 | 1.682 ± 0.074, 1.606 ± 0.021 | **1.541 ± 0.043**, **1.519 ± 0.028** |

The bench's `vec!` output lands where malloc puts it: in three runs at 9.9 cores busy elsewhere box/1
read 2.298 / 2.545 / 2.775 against Bevy's 2.191 / 2.401 / 2.587 (integra behind each time) and
shadow/1 1.871 / 2.246 / 2.496 against 2.114 / 2.493 / 2.674 (ahead each time; the same code, data
whose sums are zero). From 64 boxes integra leads 12–25% in those runs (16–22% in sub-park-qu5g's). In V8 the per-box loop is 57 instructions
against glam's 56, with three divisions against two (LLVM's WebAssembly cost model packs integra's
quotients into two two-lane divisions and one scalar one); the one-box rows were level in
sub-park-qu5g's calm run (2.080 against 2.061–2.076) and in this session's busy one (2.623 ± 0.292
against 2.767 ± 0.289). No form leads at every offset: integra's merged stores win aligned and at
16 bytes, glam's column stores at 32 and 48. Building integra's columns in registers would cost it
glam's extra instructions at every offset to save the split store at two; packing four quotients
into one lane division was rejected by sub-park-qu5g (50% slower in V8).

## Sources

- F. G. Van Zee and R. A. van de Geijn, "BLIS: A Framework for Rapidly Instantiating BLAS
  Functionality", ACM TOMS 41(3), 2015, §5.1.1: https://www.cs.utexas.edu/~flame/pubs/blis1_toms_rev3.pdf
- DirectXMath `XMMatrixMultiply` (`Inc/DirectXMathMatrix.inl`, SSE, AVX and AVX2 paths):
  https://github.com/microsoft/DirectXMath/blob/6ac6a3c/Inc/DirectXMathMatrix.inl
- glam 0.33.12 `Mat4::mul_mat4`, `inverse`, `inverse_or_zero`, `camera::rh::proj::directx`.
- Intel, "Intel 64 and IA-32 Architectures Optimization Reference Manual", the section on
  store-to-load forwarding (a load fed by a recent store waits on that store).
- J. H. Lambert, "Mémoire sur quelques propriétés remarquables des quantités transcendantes
  circulaires et logarithmiques", 1768 (the continued fraction for tan); its convergents are
  the diagonal Padé approximants of tan.
- D. Eberly, "The Laplace Expansion Theorem: Computing the Determinants and Inverses of Matrices",
  §4: https://www.geometrictools.com/Documentation/LaplaceExpansionTheorem.pdf
- S. Boulos, I. Wald, P. Shirley, "Geometric and Arithmetic Culling Methods for Entire Ray
  Packets", 2006, §4 (independent plane tests in SIMD lanes): https://graphics.stanford.edu/~boulos/papers/ia.pdf
- D. Sýkora, J. Jelínek, "Efficient View Frustum Culling", CESCG 2002 (plane coherence and
  masking): https://old.cescg.org/CESCG-2002/DSykoraJJelinek/
- Bevy `bevy_camera::primitives::Frustum::intersects_sphere`; three.js `Frustum.intersectsSphere`;
  PlayCanvas `Frustum.containsSphere` (`src/core/shape/frustum.js`); for sub-ocean-wbxu's section,
  the web arena's pinned packages (three 0.187.0, playcanvas 2.23.3).
- Linux `perf_event_open(2)` (user-space cycles and retired instructions of one thread):
  https://man7.org/linux/man-pages/man2/perf_event_open.2.html
- three.js `Matrix4.lookAt`, `makePerspective`, `makeOrthographic`, `multiplyMatrices`, `invert`
  (`b529cbbda2`); PlayCanvas `Mat4.setLookAt`, `setPerspective`, `setOrtho`, `mul2`, `invert`
  (`9b2191916`).
- For sub-tea-2we8's section: glam 0.33.12 `Mat4::determinant` (`src/f32/sse2/mat4.rs`) and the
  SIMD128 `Mat4 * Mat4` (`src/f32/wasm/mat4.rs`, `mul_vec4`); `camera/camera_impl.rs`
  (`perspective`, `perspective_infinite_reverse`, `orthographic`); three.js `Frustum.intersectsSphere`
  and `setFromProjectionMatrix` (plane order), PlayCanvas `Frustum.containsSphere`, Bevy
  `Frustum::intersects_sphere` (the `/work/refs` checkouts).
- Intel, "Intel 64 and IA-32 Architectures Optimization Reference Manual": cache-line split stores,
  and the execution ports of Tiger Lake (vector and integer uops sharing ports 0, 1, 5) and Lion
  Cove (a separate vector cluster).
