# First frame and steady rendering

The [next WebGPU study](frame-web-followup.md) measures the subsequent renderer
against instanced three.js and explains how to prewarm selected materials.

Session `sushi-r9gu`, following `jewel-vync`. Baseline Integra `20d35ab`.
At 16,384 moving objects the original renderer prepared 55 pipelines before its first draw.
The measured scene uses two render pipelines. Creating only the pipelines used by the frame
removed most of the delay. Windows also spent hundreds of milliseconds opening drivers and
configuring the surface. WebAssembly loading took about 13 ms in either build.

## First frame

Medians in milliseconds, three interleaved runs per entry. Smaller is faster. Both native
engines in this comparison use the original pose routine.

| Event | Integra before | Integra after | Comparison |
|---|---:|---:|---:|
| Native first present | 1,483.8 | **624.5** | Bevy 738.8 |
| Native surface setup | 842.9 | 472.6 | — |
| Native renderer construction | 515.6 | 4.6 | — |
| WebGPU first submission | 20,954.2 | **449.3** | three-instanced 417.4 |
| WebGPU first queue completion callback | 21,856.2 | **735.9** | three-instanced 552.2 |
| WebAssembly load and instantiation | 13.3 | 13.5 | — |
| Web arena creation including GPU setup | 20,776.9 | 307.5 | — |

The native clock starts in the program, including the arena's 100 ms CPU calibration.
A present can precede a complete picture. Bevy's first present with its pipeline queue drained
was 939.9 ms, a proxy for completeness. Integra binds the required pipelines before drawing.
In the browser both clocks start at navigation. `first_frame_ms` records return from the first
successful frame call. `first_done_ms` records when the queue completion callback runs,
including any event-loop delay. Neither measures display scanout. The component medians are
independent and need not sum to the end-to-end median. Construction time alone would hide
work that now occurs in the first draw.

The browser build went from 52 render pipelines and three VFX compute compiles ahead of the
frame to zero ahead and two render pipelines in use. Assembled WGSL fell from 12 modules
(863,300 bytes) to two (57,895 bytes). Both configurations used seven targets totaling
116,121,664 bytes. The featureless sky clear saved one fullscreen triangle, taking four draws
to three. These counts describe the lit arena. A game with many materials will use more.

## Why these changes

- [Bevy's specializer](https://github.com/bevyengine/bevy/blob/431f55b815058fbdb035afe63c38879614f531d5/crates/bevy_render/src/render_resource/pipeline_specializer.rs#L63)
  queues a descriptor on a key miss. Its [pipeline cache](https://github.com/bevyengine/bevy/blob/431f55b815058fbdb035afe63c38879614f531d5/crates/bevy_render/src/render_resource/pipeline_cache.rs#L863)
  processes pending pipelines separately. This explains why a first present and a complete
  scene can have different times.
- [PlayCanvas](https://github.com/playcanvas/engine/blob/a2a64d9dc5cb41fc69695c73eedb45a66d7ea687/src/platform/graphics/webgpu/webgpu-render-pipeline.js#L333)
  compares full keys within a hash bucket, supports asynchronous precompilation and can create
  a pipeline synchronously when a draw needs it. It served as a design reference here.
- [three.js](https://github.com/mrdoob/three.js/blob/696972a763997e7d227e55f77e0196323a78c3f1/src/renderers/common/Pipelines.js#L393)
  reuses keyed pipelines and stores one on the render object. Its
  [WebGPU backend](https://github.com/mrdoob/three.js/blob/696972a763997e7d227e55f77e0196323a78c3f1/src/renderers/webgpu/utils/WebGPUPipelineUtils.js#L262)
  uses synchronous creation on demand and offers asynchronous creation for `compileAsync`.
  The whole-frame comparison used instanced three.js. The CPU culling tests also included
  PlayCanvas.

**Pipeline lifetime.** [He et al., Shader Components](https://doi.org/10.1145/3072959.3073648)
measure variant lookup and the cost of excessive specialization.
[He, Fatahalian and Foley, Slang](https://doi.org/10.1145/3197517.3201380) separate shader
composition from the decision to specialize at load time or on demand. In Integra the
[cache entry and each binding](../../crates/render/src/pipelines/deferred.rs) share a single
recipe. The first bind consumes it. Matching keys reuse the result across draws and settings
changes. This keeps lookup out of the inner draw loop. Helper pipelines for culling, skinning,
atmosphere, mipmaps, shadows, water, UI and post-processing can also wait for use.

A new material or effect can stall its first frame. Use `Renderer::new_prewarmed` when the
loading screen should absorb that cost. The game's `new_preview` still stages character
rendering, essential world passes and then the remaining effects. Both prewarmed modes retain
the browser's asynchronous pipeline path. The first-frame numbers above apply to
`Renderer::new`. They do not predict the game's loading time.

**GPU setup.** The web path requests one high-performance WebGPU adapter before claiming
the canvas, leaving WebGL2 available if there is no adapter. Windows tries a presentable
discrete Vulkan adapter first and retries the full backend set when the probe fails or finds
only a lower-power adapter. The arena sets the requested present mode at initial configuration.
The [Khronos pipeline management sample](https://docs.vulkan.org/samples/latest/samples/performance/pipeline_cache/README.html)
describes the driver work that can be shared across creations. On supported adapters Integra
also passes an in-memory driver cache to pipeline creation. There is no persisted driver blob.
The experiment measures the combined setup changes.

**GPU work.** The [shader assembler](../../crates/render/src/tier.rs) restricts reachable
entry points for plain meshes and the still composite. With both local lights and probes
disabled it can omit their code. A constant opaque sky can clear the scene target to the
same encoded HDR value. Gradients, atmospheric effects, panoramas, weather, insets and the
flat path keep their existing drawing paths. The arena retains its HDR composite, exposure,
tone mapping, dithering and 4× MSAA. A separate trial skipped sharp environment reflections
for roughness at least 0.75. Its three camera-only runs went from 0.505 to 0.524 ms at the
median mean interval despite matching image hashes, so that change was dropped.

**Visibility and uploads.** [Assarsson and Möller](https://www.cse.chalmers.se/~uffe/vfc.pdf)
discuss when a hierarchy can omit plane tests and the geometric constraints on octant
selection. Our transient lists are flat and views can have arbitrary planes. The single-view
path tests four transformed spheres together, skips empty masks, copies whole visible packets
and compacts mixed masks in order. It retains a scalar tail and the local-light size and
distance tests. The `render.cull` mechanism benchmark calls this same path. A full update of a
retained set refits its existing clusters in linear time. Multi-view packing reuses cursors.
The GPU no longer allocates a duplicate prepass slot or dispatches a redundant frustum pass
when neither is needed. Stable draw lists earn a render bundle on repetition. Empty light and
decal lists, unchanged uniform bytes and unchanged culling templates avoid repeat uploads.

### CPU culling in isolation

The WebAssembly mechanism benchmark interleaved both builds, three.js r187 and PlayCanvas
2.23.3 in one Node 24.22.1 process on the sandbox CPU. It used the repository's full
configuration of 15 samples per engine, targeting 20 ms per sample after 300 ms of warmup.
All four implementations agreed on the counts for the same 20,000 scattered props.
The times below are medians in microseconds per list, excluding uploads and GPU work.

| Views | Visible across views | Integra before | Integra after | three.js | PlayCanvas |
|---|---:|---:|---:|---:|---:|
| Camera | 6,626 | 188.5 | **101.6** | 739.9 | 1,292.8 |
| Camera and four cascades, transient | 37,903 | 312.7 | **303.4** | 4,294.0 | 3,744.3 |
| Camera and four cascades, retained | 37,903 | 181.1 | **179.4** | 4,166.5 | 4,126.5 |

Packet compaction cut single-view time by 46%. The retained planning difference is within
the median absolute deviations. That case reuses the set and does not measure a full rewrite.
All six web performance guards passed in the separate standard three-engine run. To repeat
that check, run `scripts/bench.sh --web-only --case 'render.cull*'` from the Integra root.

## Steady frames

Each interval entry is the median run mean / median run p95 in ms. CPU and GPU columns are
medians of run means. CPU includes the scene update. GPU times are sampled independently
and can overlap CPU work. The native rows here still use the original pose routine.

| 16,384 moving, lit | Interval | CPU | Update | GPU | GPU sample coverage |
|---|---:|---:|---:|---:|---:|
| Native before | 2.504 / 3.008 | 2.017 | 1.543 | 0.562 | 91% |
| Native after | 2.465 / 3.073 | 1.961 | 1.523 | 0.523 | 89% |
| Bevy 0.20.1 | 4.689 / 5.618 | — | — | 0.437 | 75% |
| WebGPU before | 1.204 / 1.490 | 1.067 | 0.596 | 0.470 | 75% |
| WebGPU after | 1.137 / 1.425 | 1.003 | 0.589 | 0.402 | 78% |
| three-instanced | 1.627 / 2.015 | 1.507 | 1.143 | 0.413 | 100% |

Native p95 with original poses rose slightly. On the web the pose calculation accounts for
most of the CPU lead over three.js. In the two smaller-work cases below, the browser was
shared within each round and each engine opened a new page. GPU timestamps covered only
about 1–2% of Integra frames there, too few to assign the remaining gaps to a specific pass.

| WebGPU interval, mean / p95 in ms | Integra after | three-instanced |
|---|---:|---:|
| 16,384, camera only | 0.509 / 0.635 | **0.483 / 0.560** |
| 1,024 moving | **0.197** / 0.365 | 0.230 / **0.335** |

## Separating the Windows GNU pose cost

The original investigation found unusually slow native pose updates. For 16,384 poses the
system trigonometry calls took 1.286 ms against 0.092 ms for the engine's existing paired
routine in a six-sample interleaved microbenchmark of 450 frames per sample. Maximum observed
absolute difference was 5.96 × 10⁻⁸. [Shibata and Petrogalli, SLEEF](https://arxiv.org/abs/2001.09258)
explain range reduction, polynomial approximation and reconstruction. The [shared scene](../frame/scene/src/lib.rs)
uses Integra's existing split π/2 reduction for magnitudes below 2¹⁸ on Windows GNU and the
system routine outside that range. Both native engines use the same code. Last bits can differ.
The scene test compares the result with double precision.

A separate interleaved series held the new renderer fixed. It includes both Bevy builds to
isolate the impact of changing the shared workload.

| 16,384 moving | First present | Interval mean / p95 | CPU | Update | GPU |
|---|---:|---:|---:|---:|---:|
| Integra, original poses | 605.4 | 2.258 / 2.672 | 1.852 | 1.527 | 0.520 |
| Integra, paired routine | 589.2 | **0.824 / 1.526** | 0.782 | 0.233 | 0.542 |
| Bevy, original poses | 693.9 | 4.382 / 5.373 | — | — | 0.457 |
| Bevy, paired routine | 735.1 | 4.377 / 5.390 | — | — | 0.440 |

## Method and checks

Both builds ran on the same RTX 5080 Laptop GPU, NVIDIA 621.47, Windows 11. The original
RTX 3080 Laptop host was offline. The figures here use a different machine and shorter
windows than the [original measurements](../../docs/architecture/performance-guards.md).
They are diagnostic results, with the computer in use and no forced driver cache flush.
The release builds used thin LTO and one codegen unit. Each measured run warmed up for
1.5 s and recorded 3 s, uncapped at 1920×1080 with 4× MSAA. Integra used transient moving
objects with occlusion culling off. The native tests used hidden Vulkan windows and fresh
processes. One extra baseline process in an earlier attempt exited with Windows access
violation 0xC0000005 after writing its report. That attempt is excluded. The repeat completed.

For the main WebGPU comparison each run started headless Brave (Chromium 159.0.8154.107)
with a fresh profile and loopback HTTP responses marked `no-store`. In an earlier series
reusing the browser with fresh pages, the new renderer submitted at 236 ms against 296 ms
for three.js and reached the callback at 513 vs 389 ms. Browser reuse changes the submission
ranking. Keep the two series separate.

SHA-256 hashes of the PNG data URLs matched between the original and updated WebGPU renders
for 16,384 objects moving, camera-only motion and moving objects with shadows. Captures used
frame 30 at scene time 5 s in the same browser. This checks settled images. First-use tests
also exercise the transition from a uniform sky to a gradient and back, light changes,
pipeline reuse and prewarmed preview rendering. WebGPU and WebGL2 both passed small browser
smoke tests. The software renderer's material-detail test failed the same 16 thresholds on
both builds. The thresholds are unchanged.

To exercise the same cases with the repository runners, set `FRAME_ARENA_HOME` to the Windows
bench user's home, configure the bench device and run from the Integra root. The standard
runners use the quiet lane and the web runner uses Chrome with its managed profile. A fresh
temporary profile per run is needed to reproduce the fresh-browser series above.

```sh
results=$(mktemp -d)
node bench/frame/web/run.mjs --out "$results/web" --plan full --counts 16384 --motions dynamic,orbit --configs lit \
  --pacings uncapped --engines integra,three-instanced --reps 3 --warmup 1.5 --measure 3
node bench/frame/web/run.mjs --out "$results/web" --plan full --counts 1024 --motions dynamic --configs lit \
  --pacings uncapped --engines integra,three-instanced --reps 3 --warmup 1.5 --measure 3
node bench/frame/native/run.mjs --out "$results/native" --matrix full --counts 16384 --motions dynamic --configs lit \
  --pacing uncapped --engines integra,bevy --reps 3 --warmup 1.5 --seconds 3 --visible false
```
