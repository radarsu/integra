# Performance guards

How integra is kept fast: the engine's bench, which holds every mechanism to its own past, and the budgets.

A change must not make the engine slower without anyone deciding it should. That is checked, not assumed:
`blood/scripts/bench.py` times every engine mechanism of this checkout against the same mechanism at another
revision, natively and as WebAssembly.

```text
blood/bench/work.blood    each case: its sizes, its check value, its workload
blood/bench/cases.json    the cases: their ids, and what must be the same on both sides
blood/bench/files.json    the inputs they read
blood/bench/fixtures/     those inputs, owned by the bench (SOURCES.md)
blood/bench/run.mjs       the WebAssembly side, in Node
blood/scripts/bench.py    builds both revisions, runs them, judges: exit 1 on any case that got slower
```

- **Like with like.** Both revisions are built as they ship, and each workload runs wholly inside its module: one
  call per run, so no boundary is timed. *Native* is a shared library; *web* is the module a browser client is made
  of, in V8 (Node).
- **The same work.** Every run returns a check value (a count, a sum of what it computed); before anything is timed
  both sides must agree, or the case is refused. The cases work on real content the bench owns
  (`blood/bench/fixtures/`, each file's source and terms in its `SOURCES.md`): a sculpted body, captured motion with a
  gait and a held action, a valley's terrain recipe and its pine, a HUD's font, a flipbook and its colour ramp. They
  are kept as they are when a game's copy changes, so a case's workload only changes on purpose. Sizes are a village's
  (a few thousand entities, 100 figures, 20k scattered props, a 257² map).
- **Fair timing.** Both sides are timed in turn, sample by sample, a round of all cases at a time, so the machine's
  drift hits both alike. Run it on a quiet machine: other heavy work makes every number noisy. Inside Intentic it runs
  under `quiet --`, the sandbox's exclusive lane.
- **What fails.** A case that takes more than a tenth longer than the base: its best time by the base's, timed again
  twice before it counts.
- **Standing practice.** A new engine mechanism lands with its case; a change that breaks a guard is fixed, or argued
  in review.
- **GPU frame cost** is measured by the renderer itself, not by the bench: per pass, GPU time
  from timestamp queries where the adapter has them, read back a few frames later without
  stalling, and what each pass drew (draw calls, triangles, instances, lights): `ig.render`'s
  profiler, reported by the client's flight log and dev overlay and by the
  headless tools (`integra terrain --frames`). Budgets need those numbers from a real GPU in a
  real browser: a CPU rasteriser's timestamps measure its own emulation. The bench above measures
  the CPU side of everything, rendering preparation included (culling, particle ordering,
  skinning palettes). Effects are the exception that is guarded without a GPU: `integra vfx
  bench` measures every effect, every kind of primitive and a sweep of each counted unit on the
  bench computer's GPUs (reports in `blood/vfx/measured/`), those sweeps calibrate a model of what an
  effect costs in milliseconds (`ig.vfx.GpuModel`). A game holds its own effects to it: each
  effect file gets a ceiling in those milliseconds at every quality, and the game's tests fail
  any effect over its ceiling (Shinobi Society's guide to them is its VFX budgets, in its
  presentation docs).

What a whole game costs is measured with one: Shinobi Society's benches are one program with a command for each,
`integra-bench` (`sh scripts/build.sh integra-bench` in `shinobi-society/` builds it into `target/`; the README's
*Benchmarks* there lists the commands). The paragraphs below say which one measures what.

**Destructible matter at 20 players.** The figures below were measured on the hamlet
Sasame Hollow; the bench (`integra-bench matter_load`) runs on `walled-pass`. `sasame-hollow` (seed 5: its ground stamped with matter,
its ruined houses standing) is played by twenty bots for three simulated minutes while a blast
goes off every half second (near a random bot, on a piece of a house, every fourth of those at
the next house's foot). The figures below were measured when the run played a since-removed
fortress level (359 blasts, 1869 bricks changed, 835 chunks thrown, 265 dust clouds, 5 masses
fallen); the budgets it asserts are the same. The run drives the server's tick the way the simulation thread
does (bots, ops, the schedule with each system timed, content and a view for every client),
encodes every client's states with the production codec and its content with
`content_messages`, and times prediction as a client pays it (restore a view's state, fork,
replay). `integra-bench matter_load` (`--seconds N`, `--no-collect`) reproduces it and ends by asserting
budgets (a tick under 6 ms on average and 10 ms at p95, a predicted tick under 1 ms, content under
64 KB/s, states under 4 KB, a late joiner under 1 MB).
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
each brick column up once, skips what lies above everything in it (`Base.ground_ceiling`), and
opaque clouds are gathered once a tick (`ig.reactions.Veil`); both answer exactly as
before (tests compare them line by line). The world's blocks are gathered with an index over
them once for what they are made of (`solids.blocks`, a process-wide `kernel.Memo` keyed by the
stamps of the columns they are made from, each world keeping its own last ones, rebuilt only when
the hulls themselves change), shared by every
view, monster and sentry; the index is a binned-SAH tree traversed without recursion, and opaque
clouds are cached the same way. A town's lines of sight ask its buckets with no list made.
Measured per line of sight (CPU cycles, 2026-11-06), the land's heightfield and the matter stamped
over it are two thirds of a line's cost and sight lines about 58% of making the views; blocks,
town, features and smoke are the rest. Bricks carry a bit per cell of whether anything is in it
(`ig.matter.occupancy`), and a line passes runs of samples in air in one stride, testing
exactly the same samples; on Akagiri Gorge, the onboarding's map then, that was level with stepping every sample. Player motion reads a column's bricks once per brick,
not once per voxel; `matter.base` no longer hashes every stamp of the level each call. Restoring
and forking a state is 0.05–0.07 ms: prediction is the replay. The store keeps what nothing
names for 240 collections (four minutes), so in three minutes collection drops nothing; a match
holds about four minutes of edits. Your own movement is predicted exactly through all of it at
8 players (historical 20 s debug run, 0 unexplained corrections); at 20 players for 3 minutes (historical release run) melee lunges, which home on
others' extrapolated positions, mispredict with or without matter: 113 unexplained corrections
in 10,679 states with the blasts, 162 in the same run without one (95 explained either way).

**The ground under a point, a battle's tick.** Measured on a live server, the floor under a
point (`Overlay.surface`, `height_under`, `ground.bare` → `Matter.floor_under`) was 29% of
the rules' CPU in a battle, the monsters' steps 16% and the elements' contact 7%, nearly all of
both the same question again. One battle on the Walled Pass (bots in all six seats, minions,
towers, its seven jungle monsters awake; the rules' systems timed per tick over 3600 ticks, an
optimised build, 2026-11-10), before and after: the tick 1.90 → 0.54 ms; `monsters` 621 → 154 µs,
`pvp_bots` 570 → 141 µs, `elements` 273 → 40 µs, `player_motion` 140 → 41 µs, `pvp_minions`
97 → 44 µs. One floor query, from above the ground: 2.9 µs → 0.12 µs in the lane's middle (nine
points in ten on stamped brick columns), 0.56 → 0.10 µs at a den, 0.35 → 0.10 µs on untouched
land; `matter.base` 240 → 16 ns. Three things did it, each the same bytes as before (the world's
hash at 63 checkpoints of battles and a lived-in territory, dug, flooded and filled, is the
recorded one): what tops a changed column is kept (`blood/matter/tops.blood`, above); a monster's
step known to change nothing is not taken (`monsters.rest`, on `ig.physics.rest`: 88% of a
jungle's steps); and
contact asks for the ground only where it could be something (`Host.plain`: a meadow, rock and
floors are not). What is left of `monsters` is their minds and the scene made for them each
tick, not their steps. What a world's steps are known from is the world's (`World.derived`),
so who steps it is no matter: nine such battles of different seeds over eight workers know the
same 83% of their steps on one thread, each on a worker of its own, each on another worker
every tick, and on threads made anew every tick (kept by the thread, as it first was: 83%, 83%,
82% and none, `monsters` 60 µs a battle's tick dearer for the last).

**What moves, asked near where it is.** Rules ask questions of bodies that move every tick: who a
shot meets on its way, which props a prop's step can reach, whom a minion may fight and keeps
clear of, whom a side's eyes may see, who stands in a trap's or a blast's reach. All of them go
through one engine index, `ig.spatial.BodyIndex`. It keeps boxes in slots, updated as they
move, and answers every slot whose box meets a region (a radius's cube, a swept box) in ascending
slot order. Up to 128 boxes it tests each in turn; past that it asks grid cells. Each pass builds
it from the list it already gathers, in entity order, and tests each answer exactly in that
order, so it meets what testing every body would. What stands still is bucketed once: a level's
hazards (`hazards.Hazards`), and the blocks (`solids.blocks`, now also asked by the blasts,
blows and strikes that take down what stands round a point: `solids.blocks_within`). A
monster's step is given what lies within its reach, and taken again among every solid only when
`Moved.looked` says it looked further (119 of 133,089 steps). Measured 2026-11-11, before and
after run in pairs at once: the wrecked village's `monsters` 135 → 86 µs (predicted 84 → 49), the
battle's `pvp_minions` 17.3 → 11.6 µs and `hazards` 0.8 → 0.3 µs, the wrecked village's tick
0.67 → 0.62 ms. `rules/tests/spatial_hashes_tests.blood` (ignored; run before and after) gives the world's
hash, two views, a client's prediction and the camera at 814 checkpoints of 20 plays; they were
the same file.

**Finding ways, where it is hardest.** `integra-bench navigation` (`--paths N`, `--no-guard`, the names of the
cases wanted) walks a valley's village wrecked round its plaza (639 blocks) with a
crag ape (the widest profile that climbs) and a wolf, 300 paths each between random points of the
village within 40 m of each other, and asserts budgets (a warm path's mean and p95, a tick's
planning spent to its budget, the tiles a dig rebuilds). Measured 2026-11-18 natively on a shared
16-core machine, the ape first and the wolf after:
a tile built cold 1.4–1.8 ms all told (its columns about 0.35 ms, a profile's layer about 0.26 ms,
the rest the paths that asked); a warm path 429 / 343 µs mean (p95 1035 / 773 µs) expanding 54 /
58 entrances on average, 259 / 251 of 300 whole (the rest lead as near as there is a way, at the
search's 256 entrances); a straight walk (`Mesh.raycast`) 4 µs; a tick spent to its planning
budget (`navigation.TICK_BUDGET`: 512 entrances, 48 more for every search) 2.6 / 2.0 ms mean,
4.0 ms at most; a pit dug at the plaza rebuilt 13 tiles. Making each layer's moves once (a packed
word for every move of every floor of a tile's core and the ring round it), its entrances' costs
only as a search reaches them, and fields that stop once every entrance is found took a warm path
from 2–3 ms to these, and a tick at its budget from 33–45 ms. Most ways are cheaper still: a straight
line walked is no search at all, and a monster plans again only every half second.

**The client's frame.** Measured on a valley's town at the high
preset from an eye on a run round its plaza. Moving the town's meshes and boxes onto retained
sets took the game side from 845 to 400 µs a frame (about 72 µs without the environment's
stall), the renderer's CPU from 2.74 to 1.77 ms, draws from 689 to 430 and uploads from 1.28 MB
to 0.10 MB a frame; `town draws as it was handed over` holds the picture pixel-identical.
`effect layers cost per frame` (a busy elements field on twin-islands): the elements layer
1.31 ms → 0.33 ms a frame. A crowd: 30 monsters 44.6 → 17.4 µs, 12 minions 15.6 → 5.8 µs a
frame with the cadence. `integra-bench hud_labels`: the HUD's
labels 148 → 10 µs a frame; `integra-bench hud_values` measures the values it shows.

**What each mechanism costs, and what every level weighs.** `integra-bench mechanisms` (`--level ID`,
`--bots N`, `--seconds N`, `--off a,b`, `--each-off`, `--lived-in`, `--no-guard`, `--wrecked`) plays every
level of `level.sources.ids` (each level file `level.sources.SOURCES` lists, then a valley per biome) with 20 bots
for a simulated minute each, then again lived in (below) every level whose ground can be dug or that has a town,
times every system on the server and in a client's prediction, weighs the world's snapshot
(`ig.kernel.World.snapshot`, what a client joining is sent) at tick 0, at 5 s (every
player in) and at a minute, and exits 1 on a broken budget. `--wrecked` plays the chosen valleys (wood-valley by
default) lived in and wrecked round their plaza (`budgets.wreck`: hundreds of blocks, two monsters of every kind
awake, a hundred props), every player shooting at whoever is nearest three times a second (`budgets.volley`), and
asserts nothing.
The budgets are one table, `rules/tests/budgets/budgets.blood` (`budgets()`, each number explained beside it), and
every level must have its row there, fresh and lived in, or the bench and the test below fail: a new level lands with
its budgets. Per level: the schedule's mean and p95 over the ticks after a
5 s warm-up (about twice what they cost now, the noise of a shared machine), the snapshot at tick
0 and after a minute (about 10% above now: bytes are deterministic), and its growth from 5 s to a
minute (what it grows now plus 6 KB; 20 players' state alone moves by a few KB). Besides: a
predicted tick under 2 ms, and every system of a mechanism switched off under 5 µs a tick
together. The bytes need no clock: `rules/tests/budgets/budgets_tests.blood` asserts them too, and `scripts/check.py`
runs it for changes to the game or an engine package. Time budgets are asserted by the bench. That test caught a level that, as it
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
fresh level never shows it: one pool keyed by hashing the whole map (`Land.fingerprint`, every
sample) on every question about the ground, or a damaged building's roofs cut into hulls again on
every gathering of solids, took a village from 0.02 ms a tick to 16 ms (the pool) and to 2.7 ms
in props alone (the building), and its clients to a few frames a second, while every fresh level
stayed in budget. The bench (and the test) therefore also plays **lived in** every level whose
ground can be dug or that has a town (`budgets.live_in`, `--lived-in` with `--level`): at tick 1
four holes dug round its first camp and flooded where the ground is matter, and the four
buildings nearest it damaged into world state where it has a town; it fails if they are not
there. The rule it keeps: a view of the world (`Overlay`, `Solids`, `Ground`) costs what is near
the question, not what is in the world. What follows from data that never changes (a map's
fingerprint, a piece's hull) is computed once with that data, never per question; a pass over many
entities gathers what none of them changes once, before the loop. The props pass is the pattern: every prop's
move is given only the blocks and props its step can reach (`ig.physics.prop_reach`), in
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
as it ships (`scripts/build-web.sh`) and
holds its module to budgets a little above its weight now (raw, gzipped, code, embedded content:
the numbers and when they were measured are in the script; it reports the brotli size beside
them), so it never grows without someone
deciding it should. `scripts/check.py --size` runs it (a release build). What a browser downloads of the game's data is weighed per
part and directory by the rules' tests (`shinobi-society/rules/tests/data_pack_tests.blood`): a
directory over its budget earns its weight or leaves the part.

**What each rule costs in a fight.** The big-fight bench (`integra-bench netcode`,
`shinobi-society/docs/tooling/fight-netcode.md`) meters its server's step as a
live server meters its own ([*What each rule costs*](network-telemetry.md#what-each-rule-costs)) and prints the table of every fight size:
each system, the input's ops and deciding the input, µs per tick and share of the step. The
standard fight at 10 clients (the nearest a battle's own size) is held to budgets by name
(`fight.STEP_US`, `RULE_BUDGETS`, `OTHER_RULE_US`): the step's mean, the mean of each system
that costs about 1% of the step or more, and one number for every other system, each about
twice what it costs now, as the other timed budgets. So a rule that doubles fails as itself,
long before the tick's budget notices, and a budget for a system no longer in the schedule
fails too. Measured 2026-11-10 (211–212 µs a step, budgets in brackets): `pvp_minions` 41 µs
(83), `player_motion` 35 (69), `elements` 27 (54), `controls` 18 (37), `monsters` 16 (32),
`pvp_towers` 6.6 (13), `weapons` 4.2 (8.4), `skills` 4.0 (8), `unstuck` 3.0 (6.1), `pools` 2.9
(5.9), `laden` 2.4 (4.7), `hazards` 2.3 (4.7), every other system at most 2 µs (4); deciding
the input (the queues read) is 9 µs of the step's. `--metering`
measures what the metering itself costs there.

What a battle's seat bots cost is measured on its own (`integra-bench bots`: one person and five bots on the
battlefield, the rule `pvp_bots` timed inside the game's schedule, the world's hash printed every half minute so a
change meant to change nothing shows that it did, and what the bots made of the fight beside it): 12 µs a tick a
battle, a tenth of that level's tick, where finding every bot's way from nothing every tick was 220–260 µs and a
quarter of it. The bench hosts the battle as a server does and holds its standard play to
budgets by name as the fight bench does (`TICK_US`, `BUDGETS`, `OTHER_US` in `shinobi-society/bench/bots.blood`:
the tick, `pvp_bots` and every other line of about 1% or more, the parts `hash` and `chronicle`
among them). What all a tick's bots ask alike is gathered once for the tick, not once a bot (the
ground and the blocks under a step ahead: `npcs.bot.Footing`; the walk, and the minions on the
lanes: `pvp.battle`'s `Seen`). Two more things hold it there. What the ways ask of the level that the level's edits
alone decide (which blocks and hazards stand near a line, whether the floor carries a walk between
two of the ways' points) is asked once and kept outside the world, keyed by the stamps of the
columns it read (`pvp.ways.Lasting`): exact memory of a pure question, so nothing but time
depends on whether it was kept. And a bot keeps the way it found in the world, in its `Wits`
(`pvp.ways.Plan`), and walks it, finding it again every quarter of a second (each bot on ticks
of its own) and at once when it no longer holds (`pvp.ways.Walk.follow`): that part is the
game's rule, in the hash like any other component.
