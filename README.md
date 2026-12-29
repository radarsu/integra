<p align="center">
  <img src=".github/assets/banner.svg" alt="integra: a deterministic, AI-first game engine in Blood. world(t+1) = step(world(t), input(t))" width="100%">
</p>

<p align="center">
  <img alt="Blood 0.0.25" src="https://img.shields.io/badge/Blood-0.0.25-e6edf3?labelColor=0d1117">
  <img alt="Targets" src="https://img.shields.io/badge/targets-x86--64_%7C_wasm32-e6edf3?labelColor=0d1117">
  <img alt="Renderer" src="https://img.shields.io/badge/renderer-WebGPU_%7C_WebGL2-0ea5e9?labelColor=0d1117">
  <img alt="Netcode" src="https://img.shields.io/badge/netcode-server--authoritative-8b5cf6?labelColor=0d1117">
  <img alt="Status" src="https://img.shields.io/badge/status-private_preview-fbbf24?labelColor=0d1117">
</p>

**integra** is a game engine written from scratch in [Blood](https://blood-lang.org) around one idea: a game is a
deterministic function.

```text
world(t+1) = step(world(t), input(t))
```

Hold that line everywhere and the rest follows. Every session replays bit for bit. Any moment can
be inspected, forked and played differently. Clients predict with the server's own code, compiled
to WebAssembly, and land on the same bits. AI agents drive all of it headlessly, in JSON. integra
is a **generic** engine: nothing under `blood/` knows which game it runs. It is built alongside
its first game, *Shinobi Society*, a browser MMORPG of shinobi villages with destructible
environments and action combat, and each capability that game needs is added in a form any game
could use.

<p align="center">
  <img src=".github/assets/hero.jpg" alt="A village on generated terrain, drawn by integra's renderer" width="100%">
  <br>
  <sub><i>A village of Shinobi Society, the first game built on integra. The land, the town plan, its
  buildings and the forest are generated from JSON recipes and a seed; the picture was taken
  headless by <code>integra scenery</code>.</i></sub>
</p>

## Highlights

<table>
<tr>
<td width="33%" valign="top">

### 🎯 Deterministic by construction
State is plain data in one `World`; systems run in one fixed order; no clocks, no I/O and no
ambient randomness get in. Simulation math is the engine's own, made of IEEE basic operations, so
x86-64 servers and wasm32 browsers compute **bit-identical** worlds.

</td>
<td width="33%" valign="top">

### 🌐 Multiplayer in the browser
An authoritative server over WebTransport or WebSocket, with client prediction and
reconciliation, lag compensation, interest management, durable worlds in object storage
(S3, R2, MinIO) and a fleet of nodes with leases and placement.

</td>
<td width="33%" valign="top">

### 🤖 Agent-first tooling
Every operation a live server performs (step, snapshot, restore, fork, inspect) also works on
recordings and in-memory sessions, from a CLI that prints JSON and a JSON-RPC session over stdio.
No window needed: renders are drawn headless.

</td>
</tr>
<tr>
<td valign="top">

### 🧱 Content as data
Terrain, towns, props, characters, abilities, effects, sounds and UI are JSON recipes read at run
time: edit a file and nothing recompiles. A running server can follow its data files live.

</td>
<td valign="top">

### 🎨 Its own renderer
Physically based skinned models with HDR, shadows, ambient occlusion and bloom; a physical
atmosphere; data-driven VFX; flexbox UI drawn in the same frame. On WebGPU, natively and in the browser, with a
backend of its own straight over WebGL2 for browsers without it.

</td>
<td valign="top">

### ⚡ Performance guarded
Kernels are timed against themselves at any earlier revision, natively and in WebAssembly, on the
same work to the bit. A change that makes one slower fails, and budgets hold every frame and tick.

</td>
</tr>
</table>

## One step, many uses

Because a tick is a pure function of the previous world and the tick's input, the same `step`
serves every part of the stack. The input sequence *is* the recording.

```mermaid
flowchart LR
    I["input(t)<br/>joins · commands · ops · mail"] --> S(["step"])
    W["world(t)"] --> S
    S --> W2["world(t+1)"]
    S -. signals .-> P["presentation<br/>effects · sounds · feel"]
    W2 --> R["replay<br/>check every state hash"]
    W2 --> F["fork<br/>what if gravity were 9?"]
    W2 --> C["client prediction<br/>same code, same bits"]
    W2 --> X["inspect & trace<br/>any value over time"]
```

- **Replays** re-run a recording and compare every tick's state hash, naming the first value that
  diverged.
- **Forks** branch a recording at any tick, change a value and play on, to answer "what if".
- **Prediction** runs the server's rules in the browser; a correction replays only what differs.
- **Signals** carry what a tick only shows (a blow landing, an explosion) to presentation, never
  into state, so replays emit them again for free.

## Gallery

<table>
<tr>
<td width="50%"><img src=".github/assets/dusk.jpg" alt="A pagoda hall at dusk, lit by lanterns and its windows"></td>
<td width="50%"><img src=".github/assets/characters.jpg" alt="A masked character with strand hair above a sea of cloud"></td>
</tr>
<tr>
<td align="center"><sub><b>Light and time of day.</b> Outdoor light derived from the sun, the moon and a physical atmosphere; lanterns and windows as dynamic lights over physically based materials.</sub></td>
<td align="center"><sub><b>Models as data.</b> Layered looks (body, hair, mask, outfit) written as JSON recipes, baked into skinned, physically based meshes.</sub></td>
</tr>
<tr>
<td colspan="2"><img src=".github/assets/hud.jpg" alt="The game's HUD drawn over the world: a tutorial card, health bars, skill slots and a minimap"></td>
</tr>
<tr>
<td colspan="2" align="center"><sub><b>UI as data.</b> The HUD (bars, skill slots, minimap, the tutorial card) is JSON documents with flexbox layout, bound to live values and drawn by the engine's renderer in the same frame as the world.</sub></td>
</tr>
</table>

<sub>Every picture here was rendered by integra on a CPU rasteriser, without a window, by the same
tools agents use.</sub>

## Architecture

<p align="center">
  <img src=".github/assets/architecture.svg" alt="integra's packages in four layers: presentation, hosting and network, world modules and core, with a game supplying rules, data and presentation" width="100%">
</p>

The kernel knows nothing of networks, files, clocks or pixels; the renderer knows nothing of the
simulation; a game's rules know nothing of either. The server links a game's rules alone, and the
browser client adds its presentation. [ARCHITECTURE.md](ARCHITECTURE.md) is the full picture.

<details>
<summary><b>All 49 packages</b></summary>

| Layer | Package | What it is |
|---|---|---|
| Core | [`kernel`](blood/kernel) | The deterministic world core: plain-data components, ordered systems, snapshots, hashes, `Game` and the features it is put together from. |
| | [`math`](blood/math) | The numeric vocabulary every package shares: deterministic elementary functions, colour transfer, easing and springs, hashes, seeded random draws, vectors and projection. |
| | [`data`](blood/data) | A game's data files read at run time instead of compiled in, in named parts, each with a fingerprint a client and its server compare. |
| | [`codec`](blood/codec) | Hashes and compression: XXH3, LZ4, a Brotli encoder, and the textures a GPU reads (BC7, BC5, ASTC). |
| | [`seq`](blood/seq) | Small helpers over lists, options, numbers and text. |
| World | [`terrain`](blood/terrain) | Procedural terrain from JSON recipes: heightfields, lakes, zones and scattered props, bit-identical on every target. |
| | [`settlement`](blood/settlement) | Towns planned on generated land: roads that follow the ground, districts, lots, foundations, buildings in a style the game supplies. |
| | [`setpieces`](blood/setpieces) | Small places composed along a road on generated land: a tale told in beats, each piece where the land gives it a reason, its parts laid out by relation. |
| | [`survey`](blood/survey) | A land judged without anybody looking: a line walked at eye height, what comes into view and when, how bare the ground is, what cannot be. |
| | [`structures`](blood/structures) | Destructible structures as data: materials, blueprints, support collapse, rubble and repair. |
| | [`matter`](blood/matter) | Destructible volumetric matter: voxel bricks over the land, dug and filled by the rules, stored content-addressed. |
| | [`fracture`](blood/fracture) | Voronoi pre-fracture of convex hulls and closed meshes into convex cells. |
| | [`props`](blood/props) | Plants and rocks generated from recipes and a seed into meshes, at four levels of detail. |
| | [`reactions`](blood/reactions) | Systemic reactions as data: surfaces, clouds and statuses, and one rule table so chain reactions emerge. |
| | [`spatial`](blood/spatial) | Deterministic spatial queries: convex hulls, sweeps, occlusion trees, sightlines and hit queries over a body's recent past. |
| | [`physics`](blood/physics) | Deterministic swept motion through convex solids: characters that slide, step and climb, prop contacts and ballistics; rigid bodies that tip over, stack and sleep. |
| | [`navigation`](blood/navigation) | A tiled layered grid of floors rebuilt only where it changed, hierarchical search, routes and flow fields. |
| | [`abilities`](blood/abilities) | Moves as data: phases, hit windows, cancels, buffers, charges, root motion and combo graphs, and the timeline that plays them. |
| | [`ground`](blood/ground) | What stands still in a world (a land, what grows on it and what is built on it), as physics, navigation and fire ask of it. |
| Hosting | [`server`](blood/server) | The authoritative server: hosts partitions, speaks WebSocket and WebTransport, serves the browser client. |
| | [`client`](blood/client) | Client-side prediction and reconciliation. Pure: no I/O, no clock. |
| | [`host`](blood/host) | Runs partitions for real: input arbitration, recording, replay, forks and a worker pool. |
| | [`protocol`](blood/protocol) | The wire protocol between clients and servers. |
| | [`cluster`](blood/cluster) | A fleet of servers: who hosts which partition where, and the sealed links between them. |
| | [`control`](blood/control) | The fleet's control plane: accounts, characters, leases and placement, in SQLite. |
| | [`objects`](blood/objects) | Stored worlds in object storage (AWS S3, Cloudflare R2, MinIO). |
| | [`analytics`](blood/analytics) | Player analytics written beside the play and never in its way. |
| | [`net`](blood/net) | The network: the Noise link cipher, WebSocket, QUIC and WebTransport, and the S3 client. |
| Presentation | [`render`](blood/render) | The renderer: PBR skinned models, instancing, HDR, shadows, ambient occlusion, bloom, tone mapping, UI on top. |
| | [`webgl`](blood/webgl) | The GPU's interface straight over WebGL2, for browsers without WebGPU, with a WGSL compiler of its own. |
| | [`gpu`](blood/gpu) | The GPU behind one interface: wgpu-native on a computer, WebGPU in a browser. |
| | [`font`](blood/font) | Fonts, shaping, line breaking and glyph rasters. |
| | [`scenery`](blood/scenery) | A land, its props and a town as the renderer's meshes. |
| | [`ui`](blood/ui) | UI as data: JSON documents with flexbox layout, text, icons, bars and rings, bound to live values. |
| | [`vfx`](blood/vfx) | Effects as data: flipbook, procedural and mesh emitters, trails, ribbons, arcs, lights, fog and volumes. |
| | [`audio`](blood/audio) | Spatial sound, a director that picks which voices are mixed, procedural sounds and a real-time mixer. |
| | [`camera`](blood/camera) | A third-person spring-arm camera that fits itself into the room around its figure. |
| | [`feel`](blood/feel) | Game feel: camera trauma and kicks, animation pace dips and impact profiles as data. |
| | [`model`](blood/model) | Models as data: SDF parts, materials and SVG decals baked into skinned meshes; poses; BVH import and retargeting. |
| | [`mesh`](blood/mesh) | Mesh algorithms every producer shares, such as vertex-cache ordering. |
| | [`detail`](blood/detail) | Procedural detail meshes: lathes, sweeps, tiled roofs, lattices, rope, stonework, arches and stairs. |
| | [`surface`](blood/surface) | The vocabulary of surface dressings (paving, masonry, planks, thatch, …) content picks and the renderer draws. |
| | [`web`](blood/web) | A client's page in the browser: connection, staged loading, worker threads, records. |
| Tools | [`cli`](blood/cli) | Headless tools for agents and humans: simulate, replay, inspect, trace, fork, test netcode, bake and render. JSON in, JSON out. |
| | [`assets`](blood/assets) | Offline baking: model assets, FLAC recordings, precompressed web roots. |
| | [`review`](blood/review) | A scene reviewed without anybody looking: the faults a player would complain of in one that was played and drawn, when, how badly and what to do. |
| | [`craft`](blood/craft) | Man-made things as recipes: shapes and layered surfaces by expression, traced and baked into a model (`integra-craft`). |
| | [`toy`](blood/toy) | The smallest complete integra game, with a data directory of its own: the game the engine's tests play. |
| | [`demo`](blood/demo) | A small whole game made of every package, from its server to its page (`blood/demo/play.sh`). |
| | [`bench`](blood/bench) | The kernels timed against themselves at another revision. |

</details>

## A game, in sketch

A game is a value, `ig.kernel.Game`: its state, a struct of columns; its systems and the order they run
in; and how tick 0 is made from a seed. The engine does the rest.

```blood
@derive(ig.kernel.Columns)
struct Arena { bodies: ig.kernel.Column<Body> }

@derive(Copy, Eq, std.Json, ig.kernel.Pod, ig.kernel.Component)
@ig.kernel.Component(name: "arena.Body", view: "always")
struct Body { actor: ig.kernel.ActorId, at: ig.math.Vec3 }

/// What a player sends each tick: plain data.
@derive(Copy, Eq, std.Json, ig.kernel.Pod)
struct Move { by: ig.math.Vec3 }

fn walk(mut w: ig.kernel.World<Arena>, input: ig.kernel.TickInput<Move>) {
    w.state.bodies.each_mut() { _, mut b => if input.command(b.actor) is .Some(c) { b.at = b.at.add(c.by) } }
}

fn arena() -> ig.kernel.Game<Arena, Move> fails { ig.kernel.Unordered } {
    let r: ig.kernel.Rules<Arena, Move> = ig.kernel.Rules.new()
    r.system("walk", walk)
    r.game("arena", 60, play())?    // `Play`: tick 0 from a seed, what a bot does, ...
}

let w = game.start(.None, seed)?
game.step(mut w, input)     // world(t+1) = step(world(t), input(t))
let what_if = w.replica()   // a branch, bit for bit
let hash = w.hash()         // what a replay must reproduce
```

`blood/kernel/game_tests.blood` is a whole small game. Larger ones are put together from features: each
registers its systems, signals, operator tools, data definitions and settings, and the kernel resolves the
systems into one total order, the same in every build.

## Performance

Every kernel is timed against itself at another revision, on the same work and the same inputs, natively and
as WebAssembly: what it makes must be the same to the bit, and a speedup may not loosen accuracy, determinism
or edge cases. [Performance guards](docs/architecture/performance-guards.md) explains the bench and the frame
and tick budgets. The bench is in [`blood/bench/`](blood/bench), with fixtures of its own, and runs here:

```sh
cd blood
scripts/bench.py --quick       # every case once: do both revisions make the same?
scripts/bench.py               # the full run against HEAD; exits non-zero where this checkout is slower
```

## Getting started

Blood is built by `scripts/blood-compiler/build.sh <dir>` (its release with two patches,
[why](scripts/blood-compiler/README.md)); put `<dir>/blood` on the PATH. It links with clang and lld.

```sh
cd blood
blood check                    # types and ownership, every package
blood test kernel --release    # a package's tests
blood lint
```

A program is always built with `--release`: a tick takes milliseconds without it. On WSL, where `/dev/dxg`
shares the host's GPU, run anything that renders through `scripts/soft.sh`, which keeps it on CPU
rasterisers. More on working in it: [blood/README.md](blood/README.md).

### The headless toolkit

`ig.cli` is generic over the game: a game's own program opens an `ig.cli.Program` and calls the commands it
wants (`blood/cli/README.md`). Every command prints JSON.

```sh
integra sim --bots 6 --ticks 7200 --record runs/m1     # two minutes of play, in milliseconds
integra replay runs/m1                                  # re-run, check all 7200 state hashes
integra costs runs/m1 --table                           # what each system cost, µs per tick
integra inspect runs/m1 --tick 3000 --component game.Player
integra trace runs/m1 --actor 1 --component game.Body --field pos   # one value over time
integra fork runs/m1 --tick 3000 --ticks 4200 \
  --set world/game.Tuning:gravity=9 --record runs/m1-lowgrav       # what if gravity were lower?
integra netcheck --clients 4 --latency-ms 60 --jitter-ms 30         # real clients against a live server
integra rpc                                             # JSON-RPC over stdio: open, step, inspect, fork, …
integra terrain recipe.json --seed 1 --map map.png --view aerial.png   # generate and render terrain
integra model turnaround look.json --pose run --frames 8 --out run.png # bake and render a character
integra ui render hud.json --preview 4 --out hud.png    # lay out and draw a UI document on the CPU
integra review runs/fight/replay --against runs/before             # name the faults of a drawn scene, and what changed
```

## Documentation

[ARCHITECTURE.md](ARCHITECTURE.md) states the contract and the layers. Each topic has its own page
under [docs/architecture/](docs/architecture/):

| The simulation and its server | The client and the network | Content as data | Presentation |
|---|---|---|---|
| [Partitions](docs/architecture/partition.md) | [Prediction](docs/architecture/prediction.md) | [Terrain](docs/architecture/terrain.md) | [Rendering tiers](docs/architecture/rendering-tiers.md) |
| [The server tick](docs/architecture/server-tick.md) | [Network telemetry](docs/architecture/network-telemetry.md) | [Settlements](docs/architecture/settlements.md) | [Atmosphere](docs/architecture/atmosphere.md) |
| [Mechanisms](docs/architecture/mechanisms.md) | [Client records](docs/architecture/client-records.md) | [Solids](docs/architecture/solids.md), [rigid bodies](docs/architecture/rigid-bodies.md) | [Sound](docs/architecture/sound.md) |
| [Identities](docs/architecture/identities.md) | [Loading](docs/architecture/loading.md) | [Navigation](docs/architecture/navigation.md) | [Feel](docs/architecture/feel.md) |
| [Messages and time](docs/architecture/messages-and-time.md) | | [Props](docs/architecture/props.md) | [Tags](docs/architecture/tags.md) |
| [A fleet of servers](docs/architecture/fleet.md) | | [Detail meshes](docs/architecture/detail-meshes.md) | [Marks](docs/architecture/marks.md) |
| [Trust](docs/architecture/trust.md) | | [Reactions](docs/architecture/reactions.md) | [Trails](docs/architecture/trails.md) |
| [Operator tools](docs/architecture/operator-tools.md) | | [Models](docs/architecture/models.md), [crafts](docs/architecture/crafts.md) | [Duel camera](docs/architecture/duel-camera.md) |
| [Durable partitions](docs/architecture/durable-partitions.md) | | [UI](docs/architecture/ui.md) | |
| [Time](docs/architecture/time.md) | | [Effects](docs/architecture/effects.md) | |
| [Weather](docs/architecture/weather.md) | | [Surfaces](docs/architecture/surfaces.md) | [Review](docs/architecture/review.md) |
| [Recordings](docs/architecture/recordings.md) | | | |
| [Screenings](docs/architecture/screenings.md) | | | |

[Performance guards](docs/architecture/performance-guards.md) and
[what the engine leaves out for now](docs/architecture/not-yet.md) hold the line.

## Status

integra is in active development and this repository is a private preview of the engine alone.
Shinobi Society and its game data live in the game's own repository; the docs mention it where it
shaped the engine, and nothing here needs it: the engine's tests play its own toy game, and the
bench times the engine on fixtures of its own. No license has been chosen yet, so all
rights are reserved.
