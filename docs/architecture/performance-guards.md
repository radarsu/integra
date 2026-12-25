# Performance guards

How integra is held faster than Bevy, three.js and PlayCanvas on the same work: the arenas, the guards and the budgets.

integra has to stay faster than the engines a game could otherwise be built on: **Bevy** (Rust),
**three.js** and **PlayCanvas** (the browser), on the work a real game does, or at worst on par
where it knowingly spends time on quality they do not have. That is checked, not assumed:
`bench/` times every engine mechanism a competitor also has, on the same work, in each engine's
own idiom, and every result is held to a guard.

```text
bench/src/cases/<group>.rs   integra's side of each case: its sizes, its check value, its workload
bench/src/bevy/<group>.rs    Bevy's side (native)
bench/js/cases/<group>.mjs   three.js's and PlayCanvas's sides (web)
bench/fixtures/              the inputs the engine's cases read, owned by the bench (SOURCES.md)
bench/guards.json            per case and competitor: win | par (and why), floors
scripts/bench.sh             builds both arenas, runs them, judges: exit 1 on any broken guard
shinobi-society/tools/bench/   the game's own cases, joined to both arenas when it is present
```

- **Two arenas, like with like.** *Native*: integra against Bevy, both Rust, both built with the
  engine's release profile, in one process, single-threaded (the kernel's contract; Bevy on its
  single-threaded executor). *Web*: the bench crate compiled to WebAssembly with the shipping
  profile (what the browser client runs) against three.js and PlayCanvas, all in one V8 (Node),
  PlayCanvas on its null graphics device. Each workload runs wholly inside its engine: one call per
  run, so no boundary is timed.
- **The same work.** Every engine's run returns a check value (a count, a sum of what it
  computed); before anything is timed they must agree (`Agree::Exact` or within a stated
  tolerance), or the case is refused. The engine's cases work on real content the bench owns
  (`bench/fixtures/`, each file's source and terms in its `SOURCES.md`): a sculpted body, captured
  motion with a gait and a held action, a valley's terrain recipe and its pine, a HUD's font, a
  flipbook and its colour ramp. They are snapshots of the game's data, kept as they are when the
  game's copy changes, so a case's workload only changes on purpose. Sizes are a village's (a few
  thousand entities, 100 figures, 20k scattered props, a 257² map). What only integra's side can
  produce (a skeleton and its keyframes, a map's heights) is handed to the others
  (`cases::fixture_json`), so all of them work on the same data.
- **The engine alone, or with the game.** The engine's cases read nothing of a game, so `bench/`
  builds and runs in an export of the engine alone. A case whose point is the game's live content
  is the game's: walkers in its village as its architecture builds the town (`physics.character`),
  its HUD every frame of a fight (`ui.frame`), its Great Fireball and a siege of its effects
  (`vfx.burst`, `vfx.siege`, `vfx.siege_expanded`, `vfx.weigh`, `vfx.price`). Those live with the
  game in `shinobi-society/tools/bench`, a Cargo workspace of its own that links the bench
  crate and joins its cases to the engine's (`integra_bench::join`): its binary is the native
  arena, its WebAssembly module the web one, and `js/sides.mjs` there gives three.js's side of the
  village walk (`run.mjs --sides`). `scripts/bench.sh --game <dir>` runs a game's arena (the game's own
  `scripts/bench.sh` passes its `tools/bench`), so a run there times every case; without `--game`
  it runs the engine's alone. Every report names the game its build joined
  (`"game"`), and `guards.json` marks the game's guards (`"game": "shinobi-society"`): those are
  owed only by an arena that ran with that game, and a run of the engine alone lists them as not
  held instead of failing, while a case marked for the game that ran without it fails, as does any
  case that ran without a guard.
- **Fair timing.** Warm up, calibrate runs per sample (≥ 20 ms), then 15 samples interleaved across
  engines (A B C, B C A, …) so the machine's drift hits everyone alike; the score is the ratio of
  medians (competitor ÷ integra: above 1, integra is faster). Run it on a quiet machine: other
  heavy work makes every number noisy. Inside Intentic the timing steps
  (the native arena, `js/run.mjs`) run under `quiet --`, the sandbox's exclusive lane; the builds before
  them do not.
- **Guards are strict.** `win` needs at least 1.2×; `par` at least 0.95×, allowed only where
  integra does more (foot IK, baked occlusion, hydrology) and the reason is written next to it.
  A measured pair without a guard fails, and so does a guard that is no longer measured. Where
  integra does far more than any competitor's counterpart (the terrain's baked appearance, its
  droplet erosion and hydrology), the shared mechanism is its own case, guarded `win`, and the
  full pipeline beside it is held to a *budget*: at most N× integra's like-for-like case, in the
  same run, so the extra quality cannot quietly grow expensive.
  `scripts/bench.sh --ratchet` records floors at half of each lead more than twice its target, so a
  100× lead cannot quietly shrink to 2×.
- **Standing practice.** A new engine mechanism that a competitor also has lands with its case and
  its guard; a change that breaks a guard is fixed, or the guard's change is argued in review.
  Competitors are pinned (`bench/Cargo.toml`, `bench/js/package.json` with its lockfile) and
  bumped on purpose: re-pin, re-run, fix what they overtook, re-ratchet. Mechanisms no competitor
  has (snapshot hashes and deltas, prediction, recordings, cloth, hair, reactions, scatter, ground
  cover…) are not guarded, and listed as such.
- **Kernel optimizations are tracked** in [bench/OPTIMIZATIONS.md](../../bench/OPTIMIZATIONS.md). Its
  *bar* governs that work: research the best algorithm known today (or design a better one). The
  best of three.js, PlayCanvas and Bevy is the floor, and integra may not lose to it on any metric
  in an apples-to-apples comparison. The file lists every
  math or spatial kernel made faster (its bench, before/after, the best competitor, trade-offs),
  those examined and kept, and those nobody has looked at yet. A change that optimizes a kernel, or
  examines one and keeps it, updates that file in the same change.
- **GPU frame cost** is measured by the renderer itself, not by the arenas: per pass, GPU time
  from timestamp queries where the adapter has them, read back a few frames later without
  stalling, and what each pass drew (draw calls, triangles, instances, lights): crate
  `integra-render`'s `timing`, reported by the client's flight log and dev overlay and by the
  headless tools (`integra terrain --frames`). Budgets need those numbers from a real GPU in a
  real browser: a CPU rasteriser's timestamps measure its own emulation. The arenas above measure
  the CPU side of everything, rendering preparation included (culling, particle ordering,
  skinning palettes). Effects are the exception that is guarded without a GPU: `integra vfx
  bench` measures every effect, every kind of primitive and a sweep of each counted unit on the
  bench computer's GPUs (reports in `bench/gpu/vfx/`), those sweeps calibrate a model of what an
  effect costs in milliseconds (`integra_vfx::GpuModel`). A game holds its own effects to it: each
  effect file gets a ceiling in those milliseconds at every quality, and the game's tests fail
  any effect over its ceiling (Shinobi Society's guide to them is its VFX budgets, in its
  presentation docs).

**Whole frames (the frame arena, `bench/frame/`).** The arenas above time mechanisms, not frames:
they say nothing of a whole frame's mean or its p95. The frame arena does. One scene
(`bench/frame/scene`: cubes and icospheres in 8 colours on a jittered grid, each spinning and
bobbing, a camera circling the field; everything a pure function of the object and the time, the
same in every engine, its JSON with known answers for the JavaScript sides) is drawn whole, at
1920×1080 with 4× MSAA, on the bench computer's GPU:

```text
bench/frame/scene/    the scene (Rust; `frame-scene <count>` prints it as JSON)
bench/frame/web/      integra (WebAssembly, WebGPU) against three.js's WebGPURenderer in Chrome:
                      `three-instanced` (an InstancedMesh per shape) and `three-mesh` (a Mesh per
                      object, how most three.js apps are written); run.mjs
bench/frame/native/   integra against Bevy (an entity per object, its default multi-threaded,
                      pipelined app), each a program of its own in a window, both on Vulkan; run.mjs
```

Each runs `static` (nothing moves), `orbit` (the camera alone), `dynamic` (every object every
frame) and `churn` (dynamic, and 1/64 of the objects removed and made again every frame), lit by a
sun alone (`lit`) or with each engine's own sun shadows (`shadows`: not the same work, said with
the results), at 1k to 64k objects, uncapped and at vsync. Per frame: the interval between
presented frames, the frame's CPU work and its GPU time from each engine's own timestamp queries;
per run mean, p50, p95, p99, max and the frames over 16.7 and 33.3 ms. A fresh page or process per
run, 3 s of warm-up, 15 s measured, engines interleaved over 3 repetitions, each run under `quiet`
and only while nothing else times on the bench computer (the two runners take turns there).
Integra keeps its HDR target, sky lighting and composite pass. A constant sky can now be drawn
by the target clear. Both runners keep their state in the bench
computer's home folder, `FRAME_ARENA_HOME` (Windows). Neither runner is a guard yet: they are run by
hand, and each run's `report.json` and `report.md` name the machine, the versions and every caveat.

What they measured on radarsu-omen (RTX 3080 Laptop, i9-11900H, Chrome 159; 2026-12-16, nobody
signed in there, so uncapped is the comparable pacing), at 16384 objects, frame interval mean /
p95 in ms:

| motion (lit) | integra (web) | three-instanced | three-mesh | integra (native) | Bevy 0.20 |
|---|---|---|---|---|---|
| orbit | 1.03 / 1.33 | 0.81 / 1.32 | 46 / 61 | 0.94 / 1.15 | 2.56 / 3.21 |
| dynamic | 1.63 / 2.19 | 2.62 / 3.60 | 104 / 134 | 1.86 / 2.28 | 5.37 / 6.43 |
| churn | 1.69 / 2.31 | 2.79 / 4.01 | 120 / 153 | 2.01 / 2.53 | 6.79 / 8.34 |

In that run, native Integra was 2.4–6× as fast as Bevy across the measured cases, including p95.
Bevy's render world took about 2.2 ms a frame at every count. Bevy used 3–5 cores and Integra
used one. In the browser Integra ran at 45–93× the rate of three.js with a Mesh per object.
Against instanced three.js the ratio ranged from 0.77× at 1,024 moving objects to 2.0× at
65,536. Most of the lead in large moving scenes came from calculating poses in Rust instead of
JavaScript. The two renderers spent about the same time on the main thread. With only the
camera moving, both were GPU-bound and Integra ran at 0.79× the rate of three.js. Its sky and
composite passes were significant costs. In `static`, Integra composites the saved image.

The original browser build compiled 55 pipelines before drawing. The first frame took
16–19 s against three.js's 3 s in the browser and 1.2 s against Bevy's 0.5 s natively.

The [startup follow-up](../../bench/optimizations/frame-startup.md) compares both Integra
builds on a different machine (RTX 5080 Laptop). At 16,384 moving objects, deferring unused
pipelines and simplifying setup cut the median first native present from 1,484 to 625 ms
with the original scene math. The browser now reports both first submission
(`first_frame_ms`, 20,954 to 449 ms) and the queue completion callback
(`first_done_ms`, 21,856 to 736 ms), measured from navigation. Neither measures scanout.
For native Bevy the report keeps both first present and a separate estimate of the first
complete picture, when its pipeline queue has drained.

The [next WebGPU comparison](../../bench/optimizations/frame-web-followup.md) uses
all six orders of the old renderer, the updated renderer and instanced three.js. With
16,384 moving objects, deferring leaf baking and specializing plain meshes helped cut
the median first queue callback from 1,050 to 762 ms. Three.js took 759 ms, with wide
variation. Integra led on camera-only mean interval and on p95 for 1,024 moving objects.
Three.js still led on camera-only p95. The frame arena's `--query prewarm=true` prepares
plain mesh pipelines during loading and counts that time in both first-frame clocks.

**A lit town against Unreal and Godot.** The arenas above measure kernels and a field of cubes. The
[lit arena](lit-arena.md) draws one textured, shadowed, fogged town with up to 128 lamps in integra,
Bevy, Godot and Unreal on the same laptop and camera path, and says what could not be matched and
where integra loses. Run it after a change to the scene pass, the prepass, culling or shadows, with
Godot in the same run.

**Characters in a town.** `physics.character` (the game's case: it runs with the game) walks 64
walkers for 300 ticks through the wood city's town as the game plans and builds it, each on a
fixed script of runs, turns and jumps with the game's walker and tuning. integra sweeps each
through the hulls `pieces_in` gathers near it and over the graded land (`move_character`); three
moves a `Capsule` through an `Octree` of the same hulls' triangles and the same ground, as
`games_fps.html` does (five substeps a tick, move, then push out), but 8 levels deep rather than
16: the town's touching hulls lay faces on one another, and three's Octree splits a node holding
more than 8 triangles to its last level, which at 16 levels takes more than 3.5 GB of heap. Neither
Bevy nor PlayCanvas ships a character controller. In WebAssembly the town is planned from the
game's data installed in the module, as the browser installs it (the native program writes it with
`--data-part`; the game's `js/sides.mjs` installs it). Each side also audits its own motion once,
untimed (walker-ticks ending with the body's centre in a hull, and moves that pass through one),
reported as the side's notes beside its timing; integra's side refuses to run if any walker ever
ends a tick in a solid (`integra_physics::embedded`). At walking and jumping speeds three's
substepped push-out stays clean too, so the guard is a plain `win` on cost (about 9× in V8 on the
town as it stands); integra's zero holds at any speed by its sweep, where a push-out is clean only
while a tick moves less than the capsule's radius.

**Destructible matter at 20 players.** The figures below were measured on the hamlet
Sasame Hollow; the bench (`matter_load`) runs on `walled-pass`. `sasame-hollow` (seed 5: its ground stamped with matter,
its ruined houses standing) is played by twenty bots for three simulated minutes while a blast
goes off every half second (near a random bot, on a piece of a house, every fourth of those at
the next house's foot). The figures below were measured when the run played a since-removed
fortress level (359 blasts, 1869 bricks changed, 835 chunks thrown, 265 dust clouds, 5 masses
fallen); the budgets it asserts are the same. The run drives the server's tick the way the simulation thread
does (bots, ops, the schedule with each system timed, content and a view for every client),
encodes every client's states with the production codec and its content with
`content_messages`, and times prediction as a client pays it (restore a view's state, fork,
replay). `cargo bench -p shinobi-society --bench matter_load` (`-- --seconds N`, `--no-collect`)
reproduces it and ends by asserting budgets (a tick under 6 ms on average and 10 ms at p95, a
predicted tick under 1 ms, content under 64 KB/s, states under 4 KB, a late joiner under 1 MB).
Measured natively in release on a shared 16-core machine (ranges over runs; the simulation is
bit for bit the same before and after):

| | before | now |
|---|---|---|
| server tick, mean / p95 | 8.3–8.8 / 12.4–12.8 ms | 3.7–4.0 / 5.2–6.4 ms |
| of which 20 clients' views (sight lines) | 6.2–6.6 ms | 2.3–2.6 ms |
| of which the schedule and the blasts | 2.0–2.2 ms | 1.3–1.4 ms (player motion 0.8) |
| matter (blast + rubble + matter + collapse), blast ticks mean / p95 | 0.9–1.2 / 2.0–2.3 ms | 0.8–0.9 / 1.9–2.1 ms |
| a predicted tick of a client's view | 1.11–1.15 ms | 0.65–0.66 ms |
| restore + fork + replay 6 ticks, mean / p95 | 6.6–7.6 / 10.7–14.1 ms | 4.1 / 6.7–7.1 ms |
| restore + fork + replay 30 ticks, mean / p95 | 32.6–37.2 / 54–86 ms | 19.4 / 34.7–34.9 ms |
| state per client (section references + LZ4, before fields were coded: about half since) | 1230 B/update, p95 1620 (72 KB/s) | the same |
| content per client | 16.8 KB/s, worst second 44 KB | the same |
| a late joiner's content at the end | 476 nodes, 289 KB (1.8 MB raw) | the same |
| content store at the end | 12.1 MB (3731 nodes) | the same, collected or not |

The views were the cost: every sight line stepped through stamped and dug brick columns a
lookup at a time and through dust (opaque, like smoke) a field cell at a time. Now a line looks
each brick column up once, skips what lies above everything in it (`Base::ground_ceiling`), and
opaque clouds are gathered once a tick (`integra_reactions::Veil`); both answer exactly as
before (tests compare them line by line). The world's blocks are gathered with an index over
them once for what they are made of (`solids::blocks`, a process-wide `kernel::Memo` keyed by the
stamps of the columns they are made from, each world keeping its own last ones, rebuilt only when
the hulls themselves change), shared by every
view, monster and sentry; the index is a binned-SAH tree traversed without recursion, and opaque
clouds are cached the same way. A town's lines of sight ask its buckets with no list made.
Measured per line of sight (CPU cycles, 2026-11-06), the land's heightfield and the matter stamped
over it are two thirds of a line's cost and sight lines about 58% of making the views; blocks,
town, features and smoke are the rest. Bricks carry a bit per cell of whether anything is in it
(`integra_matter::occupancy`), and a line passes runs of samples in air in one stride, testing
exactly the same samples; on Akagiri Gorge, the onboarding's map then, that was level with stepping every sample. Player motion reads a column's bricks once per brick,
not once per voxel; `matter::base` no longer hashes every stamp of the level each call. Restoring
and forking a state is 0.05–0.07 ms: prediction is the replay. The store keeps what nothing
names for 240 collections (four minutes), so in three minutes collection drops nothing; a match
holds about four minutes of edits. Your own movement is predicted exactly through all of it at
8 players (historical 20 s debug run, 0 unexplained corrections); at 20 players for 3 minutes (historical release run) melee lunges, which home on
others' extrapolated positions, mispredict with or without matter: 113 unexplained corrections
in 10,679 states with the blasts, 162 in the same run without one (95 explained either way).

**The ground under a point, a battle's tick.** Measured on a live server, the floor under a
point (`Overlay::surface`, `height_under`, `ground::bare` → `Matter::floor_under`) was 29% of
the rules' CPU in a battle, the monsters' steps 16% and the elements' contact 7%, nearly all of
both the same question again. One battle on the Walled Pass (bots in all six seats, minions,
towers, its seven jungle monsters awake; the rules' systems timed per tick over 3600 ticks, an
optimised build, 2026-11-10), before and after: the tick 1.90 → 0.54 ms; `monsters` 621 → 154 µs,
`pvp_bots` 570 → 141 µs, `elements` 273 → 40 µs, `player_motion` 140 → 41 µs, `pvp_minions`
97 → 44 µs. One floor query, from above the ground: 2.9 µs → 0.12 µs in the lane's middle (nine
points in ten on stamped brick columns), 0.56 → 0.10 µs at a den, 0.35 → 0.10 µs on untouched
land; `matter::base` 240 → 16 ns. Three things did it, each the same bytes as before (the world's
hash at 63 checkpoints of battles and a lived-in territory, dug, flooded and filled, is the
recorded one): what tops a changed column is kept (`integra_matter::tops`, above); a monster's
step known to change nothing is not taken (`monsters::rest`, on `integra_physics::rest`: 88% of a
jungle's steps); and
contact asks for the ground only where it could be something (`Host::plain`: a meadow, rock and
floors are not). What is left of `monsters` is their minds and the scene made for them each
tick, not their steps. What a world's steps are known from is the world's (`World::derived`),
so who steps it is no matter: nine such battles of different seeds over eight workers know the
same 83% of their steps on one thread, each on a worker of its own, each on another worker
every tick, and on threads made anew every tick (kept by the thread, as it first was: 83%, 83%,
82% and none, `monsters` 60 µs a battle's tick dearer for the last).

**What moves, asked near where it is.** Rules ask questions of bodies that move every tick: who a
shot meets on its way, which props a prop's step can reach, whom a minion may fight and keeps
clear of, whom a side's eyes may see, who stands in a trap's or a blast's reach. All of them go
through one engine index, `integra_spatial::BodyIndex`. It keeps boxes in slots, updated as they
move, and answers every slot whose box meets a region (a radius's cube, a swept box) in ascending
slot order. Up to 128 boxes it tests each in turn; past that it asks grid cells. Each pass builds
it from the list it already gathers, in entity order, and tests each answer exactly in that
order, so it meets what testing every body would. What stands still is bucketed once: a level's
hazards (`hazards::Hazards`), and the blocks (`solids::blocks`, now also asked by the blasts,
blows and strikes that take down what stands round a point: `solids::blocks_within`). A
monster's step is given what lies within its reach, and taken again among every solid only when
`Moved::looked` says it looked further (119 of 133,089 steps). Measured 2026-11-11, before and
after run in pairs at once: the wrecked village's `monsters` 135 → 86 µs (predicted 84 → 49), the
battle's `pvp_minions` 17.3 → 11.6 µs and `hazards` 0.8 → 0.3 µs, the wrecked village's tick
0.67 → 0.62 ms. `tests/game/spatial_hashes.rs` (ignored; run before and after) gives the world's
hash, two views, a client's prediction and the camera at 814 checkpoints of 20 plays; they were
the same file.

**Finding ways, where it is hardest.** `cargo bench -p shinobi-society --bench navigation`
(`-- --paths N`, `--no-guard`) walks a valley's village wrecked round its plaza (639 blocks) with a
crag ape (the widest profile that climbs) and a wolf, 300 paths each between random points of the
village within 40 m of each other, and asserts budgets (a warm path's mean and p95, a tick's
planning spent to its budget, the tiles a dig rebuilds). Measured 2026-11-18 natively on a shared
16-core machine with the `dev` profile (optimised, assertions on), the ape first and the wolf after:
a tile built cold 1.4–1.8 ms all told (its columns about 0.35 ms, a profile's layer about 0.26 ms,
the rest the paths that asked); a warm path 429 / 343 µs mean (p95 1035 / 773 µs) expanding 54 /
58 entrances on average, 259 / 251 of 300 whole (the rest lead as near as there is a way, at the
search's 256 entrances); a straight walk (`Query::raycast`) 4 µs; a tick spent to its planning
budget (`navigation::TICK_BUDGET`: 512 entrances, 48 more for every search) 2.6 / 2.0 ms mean,
4.0 ms at most; a pit dug at the plaza rebuilt 13 tiles. Making each layer's moves once (a packed
word for every move of every floor of a tile's core and the ring round it), its entrances' costs
only as a search reaches them, and fields that stop once every entrance is found took a warm path
from 2–3 ms to these, and a tick at its budget from 33–45 ms. Most ways are cheaper still: a straight
line walked is no search at all, and a monster plans again only every half second.

**The client's frame** is held by ignored tests in `shinobi-society-web`, run under
`scripts/soft.sh` where a renderer is needed. `town_frame_cost` runs a valley's town at the high
preset from an eye on a run round its plaza. Moving the town's meshes and boxes onto retained
sets took the game side from 845 to 400 µs a frame (about 72 µs without the environment's
stall), the renderer's CPU from 2.74 to 1.77 ms, draws from 689 to 430 and uploads from 1.28 MB
to 0.10 MB a frame; `town_draws_as_it_was_handed_over` holds the picture pixel-identical.
`effect_layers_cost_per_frame` (a busy elements field on twin-islands): the elements layer
1.31 ms → 0.33 ms a frame. `crowd_*`: 30 monsters 44.6 → 17.4 µs, 12 minions 15.6 → 5.8 µs a
frame with the cadence. `shinobi-society/presentation/benches/hud_labels.rs`: the HUD's
labels 148 → 10 µs a frame.

**What each mechanism costs, and what every level weighs.** `cargo bench -p shinobi-society
--bench mechanisms` (`-- --level ID`, `--bots N`, `--seconds N`, `--off a,b`, `--each-off`,
`--lived-in`, `--no-guard`, `--wrecked`) plays every level of `level::ids` (each level file `level::SOURCES` lists, then a
valley per biome) with 20 bots for a simulated minute each, then again lived in (below) every
level whose ground can be dug or that has a town, times every system on the server and in a
client's prediction, weighs the world's snapshot (`Partition::snapshot`, what a client joining
is sent) at tick 0, at 5 s (every player in) and at a minute, and exits 1 on a broken budget.
`--wrecked` plays the chosen valleys (wood-valley by default) lived in and wrecked round their
plaza (`budgets::wreck`: hundreds of blocks, two monsters of every kind awake, a hundred props),
every player shooting at whoever is nearest three times a second (`budgets::volley`), and
asserts nothing.
The budgets are one table, `benches/budgets/mod.rs` (`BUDGETS`, each number explained beside it),
and every level must have its row there, fresh and lived in, or the bench and the test below fail:
a new level lands with its budgets. Per level: the schedule's mean and p95 over the ticks after a
5 s warm-up (about twice what they cost now, the noise of a shared machine), the snapshot at tick
0 and after a minute (about 10% above now: bytes are deterministic), and its growth from 5 s to a
minute (what it grows now plus 6 KB; 20 players' state alone moves by a few KB). Besides: a
predicted tick under 2 ms, and every system of a mechanism switched off under 5 µs a tick
together. The bytes need no clock, so `tests/game/budgets.rs` asserts them in `cargo test` too (every
level and lived-in play on a thread of its own, about 40 s in debug), which `scripts/check.py`
runs for changes to the game or an engine crate. Time budgets are asserted by the bench. That test caught a level that, as it
first shipped, held 133 KB at tick 0 and 402 KB a minute later (the night rain's puddles never cleared),
at 1.5 ms a tick. Measured 2026-10-31 natively in release on a shared 16-core machine, budgets in
brackets, after the definition tables became content ([*Definitions are content too*](server-tick.md): about 38 KB
off every world, a village's tick 0 from 43.7 KB to 5.6 KB) and once views, restores and kept
predictions followed change ([*Work follows change*](server-tick.md): "views ×20" is every client's view made each
tick through the cache it keeps, as the server's sessions do):

| level | schedule mean / p95, ms | views ×20 | predicted tick | snapshot tick 0 → 5 s → 1 min, KB | its dearest systems, µs |
|---|---|---|---|---|---|
| twin-islands | 0.09 / 0.19 (0.4 / 0.8) | 0.17 ms | 0.06 ms | 18.4 → 53.6 → 74.6 (20.5, 82.5, +27) | props 26, elements 19, player motion 15 |
| realm | 0.02 / 0.03 (0.1 / 0.15) | 0.05 ms | 0.02 ms | 4.4 → 44.1 → 44.6 (5, 49.5, +7) | controls 4, player motion 3, elements 3 |
| sasame-hollow | 0.39 / 0.85 (1.2 / 2.6) | 0.27 ms | 0.28 ms | 27.3 → 72.8 → 69.5 (30.5, 76.5, +6) | elements 135, player motion 89, monsters 87, props 21 |
| wood-valley | 0.07 / 0.19 (0.35 / 0.7) | 0.21 ms | 0.07 ms | 5.6 → 50.9 → 57.2 (6.5, 63, +12.5) | player motion 27, elements 17, controls 9 |
| sand-valley | 0.14 / 0.30 (0.45 / 0.9) | 0.74 ms | 0.12 ms | 5.6 → 62.1 → 64.1 (6.5, 71, +8) | player motion 39, elements 30, controls 21, props 11 |
| water-valley | 0.15 / 0.32 (0.6 / 1.2) | 0.71 ms | 0.10 ms | 5.6 → 62.9 → 61.9 (6.5, 68.5, +6) | player motion 40, elements 27, controls 24, props 15 |
| stone-valley | 0.13 / 0.27 (0.55 / 1.0) | 0.76 ms | 0.11 ms | 5.6 → 62.0 → 64.7 (6.5, 71.5, +9) | player motion 34, elements 28, controls 19, props 13 |
| sasame-hollow, lived in | 0.50 / 1.17 (1.4 / 3.0) | 0.32 ms | 0.25 ms | 27.3 → 75.3 → 72.8 (30.5, 80.5, +6) | elements 202, player motion 117, monsters 86, props 22 |
| wood-valley, lived in | 0.23 / 0.51 (0.75 / 1.7) | 0.93 ms | 0.23 ms | 5.6 → 74.1 → 80.6 (6.5, 89, +12.5) | player motion 74, elements 49, controls 32, props 20 |
| sand-valley, lived in | 0.20 / 0.45 (0.65 / 1.6) | 0.87 ms | 0.16 ms | 5.6 → 68.5 → 70.6 (6.5, 78, +8) | player motion 67, elements 42, controls 27, props 16 |
| water-valley, lived in | 0.23 / 0.49 (0.7 / 1.5) | 0.87 ms | 0.13 ms | 5.6 → 73.2 → 72.0 (6.5, 79.5, +6) | player motion 72, elements 52, controls 30, props 21 |
| stone-valley, lived in | 0.23 / 0.53 (0.75 / 1.8) | 0.89 ms | 0.28 ms | 5.6 → 70.2 → 77.2 (6.5, 85, +13) | player motion 82, elements 51, controls 30, props 18 |

Times move by up to 2× between runs on that machine (a predicted tick on a valley 0.16–1.0 ms); the budgets are about twice the higher of two runs. Twenty players joined
add about 40 KB to any level. Two worlds still grow over the minute, budgeted as they grow now so
they grow no faster: the arena by 21 KB (the elements' chunks, `reactions.Chunk`, 6 → 27 as fights
reach more of it) and the valleys by up to 7 KB (the pieces of town buildings damaged into world state).

**Lived in, not only fresh.** A fresh level is the cheapest it will ever be, and the rules ask
the world many questions a tick (every moving prop, body and shot asks for the solids and the
ground near it), each of which a client asks again for every tick it predicts. So whatever a
question costs that grows with what players left in the world is multiplied twice over, and a
fresh level never shows it: one pool keyed by hashing the whole map (`Land::fingerprint`, every
sample) on every question about the ground, or a damaged building's roofs cut into hulls again on
every gathering of solids, took a village from 0.02 ms a tick to 16 ms (the pool) and to 2.7 ms
in props alone (the building), and its clients to a few frames a second, while every fresh level
stayed in budget. The bench (and the test) therefore also plays **lived in** every level whose
ground can be dug or that has a town (`budgets::live_in`, `--lived-in` with `--level`): at tick 1
four holes dug round its first camp and flooded where the ground is matter, and the four
buildings nearest it damaged into world state where it has a town; it fails if they are not
there. The rule it keeps: a view of the world (`Overlay`, `Solids`, `Ground`) costs what is near
the question, not what is in the world. What follows from data that never changes (a map's
fingerprint, a piece's hull) is computed once with that data, never per question; a pass over many
entities gathers what none of them changes once, before the loop. The props pass is the pattern: every prop's
move is given only the blocks and props its step can reach (`integra_physics::prop_reach`), in
the order the full list has them, so it moves exactly as through all of them, and the whole list
only when it starts inside a solid. A prop that did not change is not written back, so the
columns of props at rest keep their stamps and what views and restores made of them is reused.

A mechanism with nothing to do already costs 0.1–0.4 µs a tick (an empty column looked at), and
switched off, a resource lookup. Where a level uses one, switching it off (`--each-off`) shows what
it really costs: matter on a level stamped with it was most of its tick (0.42 → 0.06 ms with
matter off, players' motion over stamped and dug bricks, measured on a since-removed fortress
level), sentries and monsters on the arena 8–9 µs each, the
rest a few µs at most (differences under 0.03 ms are bots playing another game, not cost). What a
mechanism adds whatever happens is the client's download: `scripts/wasm-size.sh` builds the client
as it ships (`scripts/web/bind-wasm.sh`: no name section, binaryen's `wasm-opt` where installed) and
holds its module to budgets a little above its weight now (raw, gzipped, code, embedded content:
the numbers and when they were measured are in the script; it reports the brotli size beside
them), so it never grows without someone
deciding it should. `scripts/check.py` runs it when dependencies or features change (`--size`
otherwise: it is a release build). What a browser downloads of the game's data is weighed per
part and directory by the rules' tests (`shinobi-society/rules/tests/game/data_pack.rs`): a
directory over its budget earns its weight or leaves the part. A mechanism compiled out takes
its rules off the module (`src/mechanisms.rs`).

**What each rule costs in a fight.** The big-fight bench (`cargo bench -p shinobi-society --bench
netcode`, `shinobi-society/docs/tooling/fight-netcode.md`) meters its server's step as a
live server meters its own ([*What each rule costs*](network-telemetry.md#what-each-rule-costs)) and prints the table of every fight size:
each system, the input's ops and deciding the input, µs per tick and share of the step. The
standard fight at 10 clients (the nearest a battle's own size) is held to budgets by name
(`fight::STEP_US`, `RULE_BUDGETS`, `OTHER_RULE_US`): the step's mean, the mean of each system
that costs about 1% of the step or more, and one number for every other system, each about
twice what it costs now, as the other timed budgets. So a rule that doubles fails as itself,
long before the tick's budget notices, and a budget for a system no longer in the schedule
fails too. Measured 2026-11-10 (211–212 µs a step, budgets in brackets): `pvp_minions` 41 µs
(83), `player_motion` 35 (69), `elements` 27 (54), `controls` 18 (37), `monsters` 16 (32),
`pvp_towers` 6.6 (13), `weapons` 4.2 (8.4), `skills` 4.0 (8), `unstuck` 3.0 (6.1), `pools` 2.9
(5.9), `laden` 2.4 (4.7), `hazards` 2.3 (4.7), every other system at most 2 µs (4); deciding
the input (the queues read) is 9 µs of the step's. `-- --metering`
measures what the metering itself costs there.

What a battle's seat bots cost is measured on its own (`cargo bench -p shinobi-society --bench
bots`: one person and five bots on the battlefield, the rule `pvp_bots` timed inside the game's
schedule, the world's hash printed every half minute so a change meant to change nothing shows
that it did, and what the bots made of the fight beside it): 12 µs a tick a battle, a tenth of
that level's tick, where finding every bot's way from nothing every tick was 220–260 µs and a
quarter of it. The bench hosts the battle as a server does and holds its standard play to
budgets by name as the fight bench does (`TICK_US`, `BUDGETS`, `OTHER_US` in `benches/bots.rs`:
the tick, `pvp_bots` and every other line of about 1% or more, the parts `hash` and `chronicle`
among them). What all a tick's bots ask alike is gathered once for the tick, not once a bot (the
ground and the blocks under a step ahead: `npcs::bot::Footing`; the walk, and the minions on the
lanes: `pvp::battle`'s `Seen`). Two more things hold it there. What the ways ask of the level that the level's edits
alone decide (which blocks and hazards stand near a line, whether the floor carries a walk between
two of the ways' points) is asked once and kept outside the world, keyed by the stamps of the
columns it read (`pvp::ways::Lasting`): exact memory of a pure question, so nothing but time
depends on whether it was kept. And a bot keeps the way it found in the world, in its `Wits`
(`pvp::ways::Plan`), and walks it, finding it again every quarter of a second (each bot on ticks
of its own) and at once when it no longer holds (`pvp::ways::Walk::follow`): that part is the
game's rule, in the hash like any other component.
