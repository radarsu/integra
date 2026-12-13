# VFX

Write-up of stateless effects (`integra_vfx::play`) against PlayCanvas and three.quarks.

## VFX: stateless effects against PlayCanvas and three.quarks (pillow-27hp, 2026-11-17)

What a frame of effects costs the CPU (`integra_vfx::play`, and `VfxEmitter::expand` where the
CPU expands a flipbook emitter's record), natively and as WebAssembly, against the CPU particle
code of PlayCanvas and three.quarks. The GPU side is not measured here (this machine renders in
software only, and its timestamps would measure the emulation) but on the bench computer's GPUs
with `integra vfx bench`: every effect, every kind of primitive and a sweep of each counted unit,
reports in `bench/gpu/vfx/`, and the milliseconds model fitted to them
(`integra_vfx::GpuModel`; Shinobi Society's guide to its effects' ceilings is its VFX budgets, in its presentation docs).

The cases (`src/cases/vfx.rs`, `js/cases/vfx.mjs`; the game's own, `vfx.burst` and `vfx.siege*`, in its arena, `games/shinobi-society/tools/bench/src/vfx.rs`):

- `vfx.burst`: the game's `great-fireball-impact` at its densest frame (0.35 s: 5 flipbook
  emitters with 33 live sprites, 70 embers, a light), played as the client plays it (records,
  `High`, volumes on). No competitor can load the effect file.
- `vfx.siege`, `vfx.siege_expanded`: 200 instances of the game's ten effects at staggered ages
  (528 records with 1,622 candidates or 1,287 CPU sprites, 4,226 procedural particles, 383
  ribbons with 5,608 points, 29 meshes, 14 volumes, 76 lights). integra only.
- `vfx.records_{1k,10k,100k}`: one synthetic flipbook emitter of N live particles as the record
  the GPU expands: the whole of the CPU's share. integra only.
- `vfx.expand_{1k,10k,100k}`: the same emitter with every particle worked out and written on the
  CPU, against PlayCanvas's CPU updater (one `addTime` fixed step + `finishFrame` per emitter,
  as `ParticleSystemComponentSystem.onUpdate` runs it) and three.quarks (`BatchedRenderer.update`:
  the systems' step, then the batch's instance data).
- `vfx.seek_10k`: the frame one lifetime into a stream of 10k particles, from nothing. integra
  evaluates that age (one evaluation). PlayCanvas: `reset()` with `preWarm`, which simulates a
  lifetime in at most 32 steps (its own way, the coarsest and so the cheapest it offers).
  three.quarks: `restart()` with `prewarm`, which simulates one loop at 60 steps a second, then
  the frame.

The synthetic emitter (`SWARM`, handed to the JS sides as `vfx.swarm`): born round a point,
thrown up within a 60° cone at 1.5–3 m/s, gravity 4 m/s² against drag 0.9/s, size, alpha, glow
and erosion over life, colour from fire to soot, a 64-frame flipbook over life, spin. One life
(2 s) for all, a stream of N per life (integra: a burst of N, at ages 0.25–1.75 s), so N live
particles in every engine. The check value is the live count (within 2%: three.quarks spawns frame
by frame). Every side reports where its particles are on average: integra −0.80 m,
three.quarks −0.80 to −0.84 m, PlayCanvas −0.71 to −0.74 m (its start velocities lie in a box:
see below), so the motion is the same motion.

What is not the same, and why:

- **PlayCanvas** has no gravity or drag in its CPU updater: a particle moves by a velocity curve
  over its life, lerped per axis between two curves by its own random numbers, integrated a step
  at a time. Gravity against drag is written into those curves in closed form (v(a) = g/k +
  (v0 − g/k)·e^(−ka)), so the start velocity is drawn in a box rather than a cone. Its CPU work
  leaves colour and the flipbook frame to the vertex shader (less work than integra's), but writes
  every particle four times (a quad's corners, 60 floats; more output than integra's 80 bytes).
  An emitter holds at most the device's largest texture of particles: 4096 on the null device, so
  10k and 100k are 3 and 25 emitters.
- **three.quarks** steps its particles (Euler): gravity is `ApplyForce`, drag is
  `LimitSpeedOverLife` with a limit of 0 (which scales the velocity by 1 − 20·dampen·dt a step:
  linear drag with k = 20·dampen). Born on a disc rather than in a ball. Its batch writes each
  particle's instance data (position, size, colour with alpha, frame, rotation).
- Neither competitor has integra's per-particle glow and erosion curves, so integra does somewhat
  more per particle. Neither has a counterpart of a compact record (PlayCanvas's GPU updater
  simulates on the GPU, which cannot be measured here), of the game's effect files, or of
  ribbons, meshes, volumes and lights from one effect description: those cases are integra's
  alone, held to budgets.
- Bevy core has no particle system and `bevy_hanabi` simulates on the GPU only: the native arena
  has no counterpart, and none was forced.

Medians of three runs of the full arena (each run's median of 15 interleaved samples of at least
20 ms); in brackets the lowest and highest of the three run medians. Ratios: competitor ÷ integra
wasm, in the same V8 run. Intel Core Ultra 9 275HX (16 threads, WSL2), Node 24.22.1 (V8
13.6.233.17), PlayCanvas 2.23.3, three r187 with three.quarks 0.18.0, bench crate in the shipping
profile. The machine was shared: load average 4.2–5.0 throughout. Within a run the MAD is 1–5% of
the median; run to run the medians move by up to 10% (`vfx.expand_10k` wasm, three.quarks' seek).

| case | integra native | integra wasm | three.quarks | PlayCanvas |
|---|---|---|---|---|
| `vfx.burst` | 5.79 µs [5.68–5.86] | 7.24 µs [7.22–7.35] | – | – |
| `vfx.siege` (records) | 539 µs [522–542] | 749 µs [738–755] | – | – |
| `vfx.siege_expanded` | 623 µs [613–636] | 902 µs [895–916] | – | – |
| `vfx.records_1k` | 463 ns [463–476] | 482 ns [478–500] | – | – |
| `vfx.records_10k` | 473 ns [455–505] | 497 ns [485–503] | – | – |
| `vfx.records_100k` | 476 ns [476–480] | 490 ns [488–514] | – | – |
| `vfx.expand_1k` | 55.4 µs [54.2–56.6] | 84.7 µs [83.0–87.0] | 114 µs [113–123]: **1.36×** [1.34–1.41] | 275 µs [269–289]: **3.32×** [3.17–3.32] |
| `vfx.expand_10k` | 615 µs [600–617] | 880 µs [877–964] | 1.56 ms [1.49–1.61]: **1.70×** [1.62–1.83] | 2.79 ms [2.64–3.01]: **3.12×** [3.01–3.18] |
| `vfx.expand_100k` | 6.19 ms [6.14–6.70] | 9.08 ms [9.08–9.08] | 44.6 ms [42.5–47.5]: **4.91×** [4.68–5.23] | 28.3 ms [27.7–28.9]: **3.12×** [3.05–3.18] |
| `vfx.seek_10k` | 595 µs [593–611] | 929 µs [911–982] | 118 ms [116–125]: **128×** [127–128] | 70.0 ms [65.8–71.7]: **73×** [71–77] |

Per particle on the CPU (`expand`, 1k / 10k / 100k), ns and particles a millisecond:

| | ns / particle | particles / ms |
|---|---|---|
| integra native | 55 / 62 / 62 | 18,100 / 16,300 / 16,200 |
| integra wasm | 85 / 88 / 91 | 11,800 / 11,400 / 11,000 |
| three.quarks | 114 / 156 / 446 | 8,800 / 6,400 / 2,200 |
| PlayCanvas (CPU) | 275 / 279 / 283 | 3,600 / 3,600 / 3,500 |

What it says. Expanded on the CPU, integra's closed-form particles cost 1.4–4.9× less than
three.quarks's stepped ones and about 3.1–3.3× less than PlayCanvas's CPU updater, in the
browser's engine, and integra's cost per particle stays flat to 100k where three.quarks's grows
fourfold. Handed to the GPU as a record, an emitter costs the CPU under 0.5 µs a frame whatever
its count (the GPU's share of the work is not measured here). Seeking is the stateless format's
largest lead: reaching an age costs integra one frame (seek ≈ expand at 10k), a stateful system
a lifetime of steps, 73–128× more. A siege of 200 of the game's effects costs 0.54 ms natively
and 0.75 ms in wasm (0.9 ms with every flipbook expanded on the CPU); that is without the
client's significance budget, which thins what is far or small.

**`emit` A/B** (the [*Done*](../OPTIMIZATIONS.md#done) row). Before, `emit` built the list of every spawn alive for a
flipbook emitter too, a list only procedural sprites read: a burst of N allocated and filled N
entries a frame to make one record. Now it is skipped for them, in place. Native, three
alternating runs of the old and new binaries: records 1k / 10k / 100k 700 / 3,784 / 30,900 ns →
463 / 473 / 476; `vfx.burst` 5.93 → 5.79 µs, `vfx.siege` 558 → 539 µs, the expanded cases
unchanged within noise. WASM, old and new modules interleaved in one V8: records 751 ns / 5.3 µs
/ 54.9 µs → 499 / 495 / 483 ns; `vfx.burst` 8.3 → 7.8 µs (±0.25), the siege and the expanded
cases 1.00–1.03×. A first version that moved the flipbook branch above the list instead made
`vfx.burst` 10–12% slower in wasm in four repeated A/Bs (whole-function codegen, not work), so the
list is skipped where it is built. `cargo test -p integra-vfx --all-features`: 36 passed, as
before.

Re-run (one heavy build at a time; `CARGO_BUILD_JOBS=3` keeps a shared machine usable):

```text
CARGO_BUILD_JOBS=3 scripts/bench.sh --case 'vfx.*'        # both arenas, then the scoreboard
# or step by step, from integra/bench, the engine's cases alone (`vfx.burst` and `vfx.siege*` are the game's:
# scripts/bench.sh runs them in its arena, games/shinobi-society/tools/bench, whenever the game is present):
cargo build --release -j 3 --bin integra-bench && ./target/release/integra-bench --case 'vfx.*'
cargo build --release -j 3 --lib --target wasm32-unknown-unknown
wasm-bindgen --target nodejs --no-typescript --out-dir js/pkg target/wasm32-unknown-unknown/release/integra_bench.wasm
echo '{ "type": "commonjs" }' > js/pkg/package.json
(cd js && npm ci) && node js/run.mjs --case 'vfx.*'
node js/scoreboard.mjs --subset
```

Guards (`guards.json`): `win` against three.quarks (as three's side) and PlayCanvas on
`vfx.expand_*` and `vfx.seek_10k`, floors ratcheted from the third run; budgets for what only
integra has: `vfx.records_100k` ≤ 1.5× `vfx.records_1k` (the record costs the same whatever it
spawns), `vfx.expand_100k` ≤ 130× `vfx.expand_1k` (cost per particle flat), `vfx.siege` ≤ 150×
`vfx.burst`, `vfx.siege_expanded` ≤ 1.5× `vfx.siege` (the WebGL2 fallback). `vfx.expand_1k`
against three.quarks is the narrowest lead (1.34–1.41×, a `win` needs 1.2×): with 1k particles
three.quarks's fixed per-frame work is still small, and its cost per particle only grows past it.

## Weighing effects for the significance budget: baked cost curves (sub-wagon-6w89, 2026-11-30)

The client's significance budget (`shinobi-society/web/src/vfx/mod.rs`, `Player::play`) weighs
every instance by what it costs the GPU. It used to work out an effect's lifetime peak
(`integra_vfx::peak`: 25 ages, three ways) on the frame the effect first played, and price every
instance at it whatever its age. It now bakes a cost curve (`integra_vfx::bake`: 16 ages, at three
keeps, the one way the renderer draws) ahead of the effect's first play, two samples a frame
(`vfx::BAKED_A_FRAME`), and prices an instance by where it is in its life, its gameplay layers
apart. Two cases measure what that costs the CPU (`src/cases/vfx.rs`):

- `vfx.weigh`: weighing one effect from nothing, the game's Great Fireball impact at `High`.
  Before, `peak`, paid on the effect's first playback frame; after, `bake`, paid ahead of its first
  play an eighth a frame (the first playback frame pays a lookup).
- `vfx.price`: the siege's 200 instances priced for the budget, one frame, every effect weighed
  already (before `Peak::at` and one `GpuModel::ms` each; after `CostCurve::at`, `grown` and three
  `GpuModel::ms`, one a part of its `Price`).

Their before is the base commit (6fbc7d58b) with these two cases written against `peak`, built
apart; both builds alternated in one quiet-lane session, five rounds of each case, each round's
median of 15 samples of at least 20 ms. The machine was shared (load 8.6 to 13.4, 6.7 cores busy
outside the run), so medians wander: `vfx.siege` and `vfx.burst`, the same code in both builds
(`integra_vfx::play` is untouched), are the yardstick, and their fastest rounds agree within 1 %.
Median of the five rounds [fastest, slowest]:

| case | native before | native after | wasm before | wasm after |
|---|---|---|---|---|
| `vfx.weigh` | 2.67 ms [2.60–3.44] | 0.55 ms [0.53–2.70] | 6.82 ms [4.05–7.73] | 0.86 ms [0.75–1.85] |
| `vfx.price` | 5.1 µs [3.9–8.7] | 11.2 µs [9.4–22.3] | 5.7 µs [5.3–7.5] | 12.8 µs [12.2–31.1] |
| `vfx.siege` (same code) | 0.91 ms [0.85–1.67] | 1.09 ms [0.85–2.34] | 2.31 ms [1.38–3.12] | 3.15 ms [1.39–3.61] |
| `vfx.burst` (same code) | 20.3 µs [19.7–43.0] | 46.4 µs [19.9–55.6] | 44.0 µs [29.5–87.1] | 35.9 µs [30.2–84.4] |

Every effect of the library weighed natively (`bake` against `peak`, the web crate's test build:
`dev`, opt-level 3), seven alternated rounds, median [fastest, slowest] of each round's figure:

| quality | per effect, median | 90th percentile | heaviest (`paper-storm`) | whole library |
|---|---|---|---|---|
| `low` before / after | 0.32 / 0.17 ms | 0.74 / 0.44 ms | 3.4 [2.9–5.4] / 1.1 [1.0–1.8] ms | 56 / 32 ms |
| `high` before / after | 0.64 / 0.24 ms | 1.80 / 0.64 ms | 11.7 [9.3–23.5] / 2.5 [2.5–4.5] ms | 118 / 44 ms |
| `max` before / after | 0.57 / 0.24 ms | 1.81 / 0.63 ms | 10.9 [9.8–16.1] / 2.5 [2.5–4.5] ms | 123 / 44 ms |

What it says. **The first-use stall is gone**: before, the frame an effect first played on paid its
lifetime peak, 4 to 8 ms of WebAssembly for the Great Fireball impact and, natively, 12 ms for the
heaviest effect (about 30 in WebAssembly at the same ratio): a visible hitch the first time anyone
casts a skill. Now that frame pays a lookup; the curve was baked over the eight frames before, an
eighth of it each (0.1 ms of WebAssembly for the Great Fireball impact, under a millisecond for the
heaviest), and an effect played before its curve was baked (one wanted and played at once) pays the
whole curve once, five to eight times less than the peak was. Pricing a frame costs 7 µs more for
200 instances in WebAssembly (three parts priced each instead of one), against the siege's 1.4 ms
of `play`. `vfx.siege` itself does not move: the change does not touch `integra_vfx::play`.

On a real GPU the first fight of a page also stalled, for another reason than weighing: in the
browser bench's crowded encounter (2026-12-01, RTX 3080 Laptop, `high`, the cost curves baked as
above) the page froze 0.25 to 0.38 s on the frame its first flipbook emitter was handed over (the
Great Fireball's flight, as the Nue calls its first bolt) and 0.67 to 0.81 s on the frame its
first GPU-simulated particles were (the fireball's impact's `ember-shower-ground` and
`smoke-column-curling`, as the first bolt lands), its main thread idle through most of both. The
renderer made those three compute pipelines (the emitters' expansion, the simulation's step and
draw) on first use, outside the pipelines it compiles ahead, and the browser's GPU process
compiled them then, on its main thread. **Fixed**: they are built with the world's rest
(`Pipelines::vfx_compute`, `High` with `vfx_compute` only), so in Chromium they are compiled ahead
on the GPU process's workers with the world's other passes; their buffers (the simulation's 10 MB
pool) are made with the first frame the GPU works effects out, not with the first effect. The
defender's first black-cloud beat (the one with the first fireball and bolt), each run a fresh
page, A/B builds of the same commit:

| run | first-beat p95 / p99 / max (ms) | frames over 150 ms in it | veil lifted |
|---|---|---|---|
| before (06:31, the finding's run) | 36.5 / 66.7 / 794 | 364 (first emitter), 794 (first simulated) | 37.4 s |
| before (16:04) | — (run cut off later) | 273, 697 | 34.8 s |
| before (18:07) | 30.3 / 66.5 / 667 | 255, 667 | 35.6 s |
| after (17:39) | 30.4 / 36.2 / 49 | none | 33.6 s |
| after (18:22) | 30.4 / 48.7 / 97 | none | 33.4 s |

The `vfx emitters` and `vfx sim` passes are timed in the first beat after the change as before it
(the GPU, not the CPU fallback, still works them out), and the defender's pooled black-cloud
variant goes from p99 54.5 / max 667 ms to 38.1 / 97. Loading does not grow: the compute passes
compile after the veil lifts, with the world's rest. The caster's first black-cloud beat still
stalls in both builds (0.6 to 1.8 s before, 1.2 s after on a quiet bench), but that is another
stall: it comes after the page has run both passes since the defender's scenario. It lands as a
town building breaks (the `town` loading step spends 45 to 300 ms a frame on the main thread, 21
models leave the frame), the GPU's pass times do not move, and the main thread is idle through
most of it: something on the GPU process's main thread, outside the renderer's pipeline builds,
still to be traced there.

The siege's and the burst's numbers are well above the 2026-11-17 ones (0.75 ms and 7.2 µs in
WebAssembly): the game's effects grew since (the Great Fireball impact now hands over 9 ribbons, a
volume and 69 particles at its densest), not this change, and both builds play the same files.
The `vfx.*` cases did not run at all before this change: the game's effects now use parts and
debris pieces the cases' library did not read (`fire-dragon-impact`'s `flash`, `rock-chunk-01`);
`game()` now reads every effect the cases' effects use and every texture and debris piece they
name.

Re-run: as above (`scripts/bench.sh --case 'vfx.*'`, or the two arenas step by step).
