# WebGPU startup and frame intervals

Session `sushi-r9gu`, after the [first-frame study](frame-startup.md). The baseline here
is `5e6351a`, which already builds pipelines on demand and includes the leaf texture bake.
The updated renderer reached the first queue callback earlier than that baseline in all
six rounds. It also led instanced three.js on the mean camera-only interval and the p95
with 1,024 moving objects in every round. Camera-only p95 still trails three.js.

## Fresh browser

Milliseconds from navigation for 16,384 moving objects. Entries show the median and
the full range across six runs. The last row is the median of the six individual delays.

| Event | Integra before | Integra after | three-instanced |
|---|---:|---:|---:|
| First successful submission | 639.9 (467–856) | 530.9 (440–678) | 608.0 (434–2,676) |
| First queue callback | 1,050.3 (819–1,328) | 761.6 (649–926) | 759.0 (566–2,820) |
| Submission to callback | 453.3 | 213.3 | 143.0 |

Integra submitted first in three rounds against three.js and reached the callback first
in two. The 2.7 ms difference between callback medians is small compared with the spread.
The delay after submission was longer for Integra in all six rounds. It includes the
event loop's delivery of the callback. Neither clock measures display scanout.

## Steady frames

Animation frame intervals in ms. Each cell gives the median of run means / median of
run p95s. Lower is faster.

| Lit scene | Integra before | Integra after | three-instanced |
|---|---:|---:|---:|
| 16,384 moving | 1.357 / 1.838 | **1.215 / 1.523** | 1.781 / 2.225 |
| 16,384 camera only | 0.520 / 0.703 | **0.464** / 0.638 | 0.498 / **0.610** |
| 1,024 moving | 0.200 / 0.358 | **0.192 / 0.333** | 0.294 / 0.460 |

Three.js had a lower camera-only p95 in five rounds. Integra's GPU timestamps covered
only 1.0% of camera-only frames and 2.5% of the smaller moving scene, so these runs
cannot establish which GPU pass accounts for the difference.

## What changed

- The [depth bind group](../../crates/render/src/leaf_cards.rs) starts with two 1×1
  layers so WebGL2 sees a texture array. Uploading or prewarming foliage triggers the
  33-layer, nine-level bake once. This saves 297 passes in scenes without foliage.
  Preview and full prewarming still bake early. A replacement device restores the bake
  when the lost renderer had it.
- The [plain mesh shader](../../crates/render/src/shaders/mesh_directional.wgsl) passes
  four values between stages and specializes lighting for a clear surface with local
  lights and probes disabled. Wind, baked occlusion, directional fills, specular
  antialiasing and glossy reflections remain. The mesh module shrank from 50,213 to
  18,899 bytes of WGSL. Including the 7,592-byte composite, the two modules fell from
  57,805 to 26,491 bytes. The old leaf bake used a separate 6,359-byte helper.
  The large moving scene kept three draws, two render pipelines, seven targets
  (116,121,664 bytes), HDR, AgX, dithering and 4× MSAA.
- The web arena keeps its two mesh batches on the stack. The page starts fetching
  the selected engine's dependencies, scene data and lighting settings in parallel.
  All three builds used the same loading logic, so the comparison does not isolate a
  gain from parallel loading.

**Controlling first use.** After choosing settings, call
`renderer.prewarm_mesh_shadings(&[Shading::Bark, Shading::Foliage]).await` during
loading to compile the configured passes for those materials. It includes merged, depth
and shadow variants where available. Aliases and repeat requests reuse the live cache.
Chromium compiles descriptors asynchronously before the renderer installs the results.
This moves work into loading. It does not wait for submitted GPU work or warm other
effects, sky, culling or post-processing. Full prewarming remains available.

The [web arena](../frame/web/run.mjs) accepts `--query prewarm=true` to warm plain
mesh passes. Both startup clocks include that cost, also reported as
`info.startup.prewarm_ms`. In a separate instrumented check, warming twice requested
four mesh pipelines in total. The first draw added the composite. The tables above
use the default on-demand path.

**Rejected trial.** Limiting merged geometry to 1 MiB and using instancing above that
limit cut camera-only draws from ten to three. One paired run gave 0.509 ms against
0.505 ms for the original mean, and the image hash changed. The final build keeps
the original merge policy and ten draws.

## Method and checks

The hardware run used Windows 11, an RTX 5080 Laptop GPU with driver 621.47 and
headless Brave (Chromium 159.0.8154.113). Both Integra builds used release WebAssembly,
`wasm-bindgen` and `wasm-opt -O3`. Three.js 0.187.0 used WebGPURenderer with instancing.
The lit arena ran uncapped at 1920×1080 with timestamps enabled, transient moving
objects and Integra occlusion culling off.

Each round used a different permutation of the three engines, covering all six orders.
Each engine started a fresh browser process and temporary profile over loopback HTTP
with `no-store`. The first page always ran 16,384 moving objects. Two more pages in
that process measured camera-only motion and 1,024 moving objects, in reverse order
for rounds four to six. Each page warmed up for 1.5 s and measured 3 s. Only intervals
wholly within that window count. Each run uses the nearest-rank p95. All 54 page
runs are included. The host was shared, software checks overlapped some early runs,
and driver caches were left intact. These are short diagnostic runs.

SHA-256 hashes of the two Integra builds' PNG data URLs matched for all three scenes
and for 16,384 moving objects with shadows, captured at frame 30 with time fixed at
5 s in one browser. Selective prewarming also matched for both large lit scenes.
Renderer tests cover shader variants, layout changes, merged and instanced glossy
meshes, pipeline reuse and recovery after device loss. Browser smoke checks exercised
repeated warm-up and drawing on WebGPU and WebGL2.
