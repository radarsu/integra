# Lit arena

One lit town drawn by integra, Bevy 0.20.1, Godot 4.7.2 and Unreal 5.8 on the same computer, the
same camera path, the same meshes, maps, lights and fog, each engine's own frame timing recorded.
Code: `bench/frame/lit/` (Godot project, Unreal project scripts, runner). The scene's generator and integra's
and Bevy's entries were Rust and are gone from the tree: they are at engine commit `356683d50`, and the runner
builds integra's entry again once it is Blood. The scene they wrote is still on radarsu-omen (below).

## The scene

`lit-scene <dir>` (`src/town.rs`, deterministic) writes everything the engines load: eight glTF
meshes (ground tile, timber-frame house, tower, crate, barrel, rock, figure, lamp post), each with
three 1024² maps made by the generator (base colour sRGB, tangent-space normal, occlusion /
roughness / metalness), `scene.json` (2,038 instances as mesh, position, yaw, scale; the lights;
the camera path) and `sky.hdr`. 979,580 triangles placed, nothing downloaded.

| | |
|---|---|
| Sun | 800 lux, elevation 14°, colour (1, 0.78, 0.55), shadows: 4 cascades of 2048² over 150 m |
| Sky | uniform radiance (0.53, 0.68, 1.0) × 25 nits: background and ambient light |
| Fog | exponential, 0.006 /m, sky-coloured |
| Lamps | 0 or 128 point lights, 30,000 lm, radius 18 m, colour (1, 0.72, 0.42), no shadows |
| Camera | vertical FOV 60°, near 0.1 m, far 1000 m, a closed path of 1,800 frames: down a street, round the plaza tower, out another street, up over the roofs and down |
| Image | 1920×1080, 4× MSAA (where matched), fixed exposure EV100 7, AgX (integra, Bevy, Godot) |

## Running it

From the sandbox, one command (runs on radarsu-omen through `devices exec`, copies results to
`/work/.intentic/records/artifacts/integra-audit/lit-arena/runs/<name>/`):

    node integra/bench/frame/lit/run.mjs [--engines integra,integra-nocache,bevy,godot,
         unreal-matched,unreal-deferred-matched,unreal-defaults] [--lights 0,128] [--reps 3]
         [--shots] [--no-build] [--name <name>] [--cool 68]

On omen the runner builds the Rust entries (`cargo build --release`), writes the scene to
`%USERPROFILE%\integra-lit-arena\scene` if missing, then runs every engine × light count
`--reps` times, interleaved (repetition r starts at engine r), one fresh process a run. Before
each run it waits until no other bench, build or test runs, the GPU is idle at `--cool` °C or
cooler and the CPU under 15 %, for 15 s; a run that other work overlapped is redone (below). Each
run plays the path once to warm up and measures the next loop (frame k shows path frame k mod
1800, whatever each frame took). `--shots` holds each shot frame (0, 330, 600, 900, 1250, 1500)
90 frames and saves the 60th. Godot (`%USERPROFILE%\integra-lit-arena\godot-bin`) and Unreal's
packaged builds (`…\unreal\{matched,defaults}\Windows`) must be on omen; Unreal's are made on
radarsu-rog by `unreal/rebuild.ps1` (headless commandlets, below-normal priority) and copied over.

To rerun integra after a renderer change: `--engines integra,integra-nocache,godot` (about
15 minutes on a quiet computer after the build). Keep the closest rival in the same run: a GPU that
starts cooler (the check run `runs/oneshot-check/` started at 55–58 °C) gives integra 3–4 % lower
times than `full-4` with nothing changed.

## What each engine draws

| | integra | Bevy 0.20.1 | Godot 4.7.2 | Unreal 5.8 `matched` |
|---|---|---|---|---|
| Entry | `src/bin/lit-integra.rs`, `integra-render` public API, tier `High` | `src/bin/lit-bevy.rs` | `godot/` (GDScript, glTF loaded at run time) | `unreal/`: Python content build, packaged game |
| API, output | Vulkan, hidden window, present without vsync | Vulkan, hidden window, no vsync | Vulkan, hidden borderless window, no vsync | D3D12, offscreen, no present (see below) |
| Instances | one retained set per mesh, GPU frustum and occlusion culling | one entity each, Bevy's batching and GPU preprocessing, no occlusion culling | one `MeshInstance3D` each (no instancing), no occlusion culling | one `StaticMeshActor` each (auto-instanced), its default occlusion culling |
| Shading | forward, depth prepass | forward (clustered) | Forward+ (clustered), depth prepass | forward (clustered) |
| Sun shadows | 4 × 2048², 150 m, static casters cached (`integra`) or redrawn each frame (`integra-nocache`) | 4 × 2048², 150 m, redrawn | 4 splits in a 4096² atlas, 150 m, redrawn | 4 × 2040² in an atlas, 150 m, redrawn |
| Textures | RGBA8, mips made on the GPU | RGBA8, box-filtered mips | RGBA8, mips generated | uncompressed, every mip resident (no streaming) |
| Tone map | AgX | AgX | AgX | Unreal's filmic curve |

Unreal is also run as `defaults` (a new Blank project's renderer: deferred, Lumen GI and
reflections, Nanite, virtual shadow maps, TSR at its default 72.92 % screen percentage,
block-compressed streamed textures, volumetric fog, exposure still fixed) and `deferred-matched`
(the `defaults` build with run-time cvars: no Lumen, no VSM, Nanite off (fallback meshes), TAA,
100 %, 2048 shadow maps, no AO, SSR, bloom, local exposure). `defaults` does more work per frame
than every other entry: it is not a like-for-like row.

Screenshots of every entry at the six shot frames, both light counts:
`/work/.intentic/records/artifacts/integra-audit/lit-arena/shots/` (`sheet-all-l0.png`,
`sheet-all-l128.png`). All show the same framing, textures, sun shadows, fog and (at 128) lamp
light; Godot's image is bluer and more saturated, Unreal `defaults` adds Lumen bounce light.

## Results

radarsu-omen (RTX 3080 Laptop, i9-11900H, Windows 11, NVIDIA 610.91), 2026-12-22, integra-render
as at commit `edb81c7`. Each engine and light count ran 3 times, interleaved, each run starting
with the GPU at 68 °C or cooler; each measured one loop of 1,800 frames after a warm-up loop.
Each cell is the median over the 3 runs of each run's p50 or p95, in ms; bold is the lowest of all
but Unreal `defaults`. Run-to-run spread of a cell's p50 is under 3 %. Raw data (every frame's
numbers per run, `summary.md`, the runs redone in `overlapped/`):
`/work/.intentic/records/artifacts/integra-audit/lit-arena/runs/full-4/`.

#### No lamps

| ms | integra | integra no cache | Godot | Bevy | Unreal matched | Unreal deferred-matched | Unreal defaults | integra against the best other engine: its time ÷ integra's, each rep |
|---|---|---|---|---|---|---|---|---|
| GPU p50 | **0.82** | 0.93 | 0.95 | 1.06 | 1.53 | 1.44 | 5.19 | integra, 1.16× faster than Godot (per rep 1.18 / 1.17 / 1.16) |
| GPU p95 | 1.03 | 1.14 | **1.01** | 1.19 | 1.67 | 1.50 | 5.45 | Godot, 1.02× faster than integra (per rep 1.00 / 0.98 / 0.99) |
| Frame interval p50 | **0.94** | 1.04 | 0.98 | 2.75 | 2.41 | 2.38 | 4.06 | integra, 1.05× faster than Godot (per rep 1.04 / 1.05 / 1.05) |
| Frame interval p95 | 1.25 | 1.38 | **1.10** | 3.60 | 3.09 | 3.08 | 5.55 | Godot, 1.14× faster than integra (per rep 0.87 / 0.87 / 0.88) |
| CPU p50 (own) | **0.46** | 0.57 | 0.46 | 2.44 | 2.39 | 2.38 | 4.06 | split: Godot vs integra (per rep 0.79 / 1.18 / 1.00) |
| CPU p95 (own) | 0.77 | 0.91 | **0.68** | 3.24 | 3.08 | 3.09 | 5.52 | Godot, 1.14× faster than integra (per rep 0.82 / 0.86 / 0.87) |

#### 128 lamps

| ms | integra | integra no cache | Godot | Bevy | Unreal matched | Unreal deferred-matched | Unreal defaults | integra against the best other engine: its time ÷ integra's, each rep |
|---|---|---|---|---|---|---|---|---|
| GPU p50 | **0.93** | 1.08 | 1.09 | 1.26 | 1.60 | 1.89 | 5.63 | integra, 1.17× faster than Godot (per rep 1.17 / 1.16 / 1.18) |
| GPU p95 | **1.19** | 1.33 | 1.21 | 1.39 | 1.86 | 1.99 | 5.85 | split: Godot vs integra (per rep 1.02 / 0.99 / 1.02) |
| Frame interval p50 | **1.06** | 1.18 | 1.13 | 2.76 | 2.50 | 3.44 | 4.96 | integra, 1.07× faster than Godot (per rep 1.07 / 1.06 / 1.07) |
| Frame interval p95 | 1.43 | 1.57 | **1.27** | 3.52 | 3.21 | 4.33 | 6.49 | Godot, 1.13× faster than integra (per rep 0.89 / 0.81 / 0.90) |
| CPU p50 (own) | **0.48** | 0.52 | 0.56 | 2.45 | 2.49 | 3.44 | 4.96 | split: Godot vs integra (per rep 1.10 / 0.93 / 1.22) |
| CPU p95 (own) | 0.90 | 0.98 | **0.70** | 3.16 | 3.21 | 4.32 | 6.48 | Godot, 1.30× faster than integra (per rep 0.78 / 0.67 / 0.91) |

"split" means the three runs disagree on the order. A head-to-head of integra and Godot alone
(4 alternating runs each, `runs/h2h-godot/`) agrees: GPU p50 0.82 / 0.94 ms against 0.96 /
1.09 ms, frame interval p95 1.26 / 1.47 ms against 1.13 / 1.27 ms (no lamps / 128 lamps).

**Who wins.** integra has the lowest GPU time (Godot takes 1.16–1.17× as long, Bevy
1.29–1.35×, Unreal `matched` 1.72–1.87×) and the lowest median frame interval (Godot's is
1.05–1.07× integra's; Bevy, 2.75 ms, and Unreal, 2.4–3.4 ms, are CPU-bound at 2.4–3.2×
integra's). Godot has the steadiest frames: integra's p95 frame interval is 1.13–1.14× Godot's,
and its CPU p95 0.77–0.90 ms against Godot's 0.68–0.70 ms. Median CPU time is about even between
integra and Godot (0.46–0.56 ms, measured differently). Bevy's render world takes 2.4 ms a frame
and its process 7.1 ms of CPU over all threads (integra's process: 0.5 ms). Unreal `defaults`
(Lumen, Nanite, VSM, TSR) costs 5.2–5.6 ms of GPU and 4.1–5.0 ms a frame, 4.3–4.7× integra's
frame interval, while also drawing bounce light.

**Where integra loses or only ties** (medians per part of the path, GPU ms / frame interval ms;
street: frames 0–899, aerial over the roofs with the whole town and every lamp in view: 900–1499):

| lamps | | integra | integra no cache | Godot | Bevy | Unreal matched |
|---|---|---|---|---|---|---|
| 0 | GPU, street / aerial | 0.71 / 0.98 | 0.87 / 1.11 | 0.86 / 0.99 | 1.09 / 1.06 | 1.47 / 1.63 |
| 0 | frame interval, street / aerial | 0.83 / **1.08** | 0.93 / 1.20 | 0.90 / **1.02** | 2.76 / 2.77 | 2.35 / 2.50 |
| 128 | GPU, street / aerial | 0.83 / 1.16 | 0.97 / 1.30 | 0.97 / 1.19 | 1.22 / 1.35 | 1.53 / 1.83 |
| 128 | frame interval, street / aerial | 0.95 / **1.27** | 1.06 / 1.39 | 1.01 / **1.22** | 2.76 / 2.72 | 2.38 / 2.66 |

- **The wide view.** integra's lead is all at street level (14–17 % less GPU time than
  Godot). Over the roofs its GPU time ties Godot's and its frame interval is 4–6 % longer: from
  street to aerial integra's `scene` pass grows 0.40 → 0.63 ms and its depth prepass 0.06 →
  0.12 ms, so its frames vary more along the path (the p95 rows above).
- **Without its shadow cache** (`integra-nocache`, the like-for-like shadow row) integra's GPU
  time ties Godot's (0.93 / 1.08 ms against 0.95 / 1.09 ms) and its frame interval is 4–6 %
  longer than Godot's. Its sun cascades cost 0.17 ms a frame redrawn, 0.03 ms cached (plus
  0.04 ms on the frames that refill the cache).
- **Fixed costs.** integra's GPU culling costs 0.12 ms a frame and its depth prepass 0.10 ms on
  2,038 instances: about a quarter of its frame in this light scene.
- **Lamps cost about the same everywhere**: 128 lamps add 0.11–0.18 ms of GPU to integra,
  0.14–0.20 ms to Godot, 0.20–0.29 ms to Bevy (the median frame and the aerial part).

An earlier full matrix on a loaded, hotter computer (`runs/full-2/`: other agents' builds and
sweeps, the GPU at 66–87 °C, 15 % spread between runs) ranked Godot ahead of integra on several
128-lamp rows; it is superseded by `full-4`, run with the cool-down and the overlap checks.

## Not matched, not comparable

- **Presenting.** integra, Bevy and Godot draw on Vulkan into a hidden window and present every
  frame; Unreal draws on D3D12 offscreen and presents nothing (`-RenderOffscreen`): omen's runs
  have no signed-in desktop, where D3D12 cannot make a swap chain. Unreal on Vulkan was not run.
- **Time step.** Unreal runs `-benchmark -fps=60` (a fixed 1/60 s step, never waiting); the
  others draw as fast as they can. Every engine shows path frame k on its k-th frame.
- **CPU ms is each engine's own number.** integra: CPU cycles of the thread that builds and
  submits the frame (the OS's count, waits excluded; the driver's work on that thread included).
  Bevy: the larger of the main world's and the render world's wall time (waits included).
  Godot: the viewport's render CPU time plus its setup (`RenderingServer`). Unreal: the largest
  of game, render and RHI thread time (`stat unit`). Only the frame interval is the same
  quantity everywhere; `process_cpu_ms` (every thread) exists for integra and Bevy only.
- **GPU ms.** integra: its passes' timestamps summed; Bevy: its render diagnostics' top-level
  spans summed (about 75 % of frames return them); Godot: the viewport's GPU time; Unreal:
  `GPUTime` (the whole frame, gaps included: Unreal `defaults` reports more GPU time than its
  frame interval, so its GPU column overstates).
- **GPU clock.** The laptop GPU boosts by load: under the CPU-bound engines (Bevy, Unreal
  `matched` and `deferred-matched`) it ran at 1,800 MHz, under integra, Godot and Unreal
  `defaults` at 1,450–1,650 MHz (`bench.gpu_during`). Their GPU ms are not at the same clock:
  at integra's clock Bevy's and Unreal's would be up to about 20 % higher.
- **Culling.** integra culls on the GPU (frustum, and occlusion against its prepass depth);
  Godot and Bevy do no occlusion culling; Godot draws each instance alone.
- **integra's shadow cache** (`Settings::shadow_cache`, `shadow_stagger`) keeps the static
  casters' cascades between frames; the others draw all four cascades every frame.
  `integra-nocache` turns both off and is the like-for-like shadow row.
- **Shadow filtering and cascade splits** are each engine's default.
- **Look.** Tone mappers differ (AgX in three engines, implemented differently; Unreal filmic).
  Godot's colour background, ambient and fog light are scaled by 1/π to match the others' sky
  and shade brightness (measured on stills, `main.gd`); its image is still bluer. Bevy's far
  roofs fade less into the fog. Point-light falloff is each engine's own, and so is how bright
  the same 30,000 lm come out: the 128 lamps change a still's mean luma by 2.0–3.6 (of 255) at
  frame 600 in integra, Bevy and Unreal, by 10.0 in Godot. The light range (18 m), which decides
  each engine's light culling, is the same everywhere.
- **Unreal `deferred-matched`** keeps the `defaults` build's block-compressed textures and
  Nanite fallback meshes, and uses TAA (no MSAA in deferred).
- **The computer was shared.** Other work ran on omen during the session (Docker builds in WSL,
  Defender, other agents' Rust builds and GPU sweeps). The runner waits before each run until no
  other build, test or sweep runs, the CPU is under 15 % and the GPU at 68 °C or cooler, for
  15 s; it watches the process list and every process's CPU time during the run, and redoes a run
  that overlapped other work or during which the rest of the computer took over 2 cores (each
  report's `bench.others_cpu`). Background in `full-4`: 0.3–1.7 cores a run; runs ended at
  63–79 °C.

## Not measured

- No PresentMon or other external frame timer (not on omen; nothing was installed).
- Unreal on Vulkan, integra or Godot on D3D12.
- A GPU-heavy variant: this scene costs about 1 ms of GPU on an RTX 3080 Laptop, so fixed
  per-frame costs and CPU paths weigh more than shading throughput.
