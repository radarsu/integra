<p align="center">
  <img src=".github/assets/banner.svg" alt="integra: a deterministic, AI-first game engine in Rust. world(t+1) = step(world(t), input(t))" width="100%">
</p>

<p align="center">
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024_edition-e6edf3?logo=rust&logoColor=white&labelColor=0d1117">
  <img alt="Targets" src="https://img.shields.io/badge/targets-x86--64_%7C_wasm32-e6edf3?labelColor=0d1117">
  <img alt="Renderer" src="https://img.shields.io/badge/renderer-wgpu_(WebGPU_%7C_WebGL2)-0ea5e9?labelColor=0d1117">
  <img alt="Netcode" src="https://img.shields.io/badge/netcode-server--authoritative-8b5cf6?labelColor=0d1117">
  <img alt="Status" src="https://img.shields.io/badge/status-private_preview-fbbf24?labelColor=0d1117">
</p>

**integra** is a game engine written from scratch in Rust around one idea: a game is a
deterministic function.

```text
world(t+1) = step(world(t), input(t))
```

Hold that line everywhere and the rest follows. Every session replays bit for bit. Any moment can
be inspected, forked and played differently. Clients predict with the server's own code, compiled
to WebAssembly, and land on the same bits. AI agents drive all of it headlessly, in JSON. integra
is a **generic** engine: nothing under `crates/` knows which game it runs. It is built alongside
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
atmosphere; data-driven VFX; flexbox UI drawn in the same frame. Built on wgpu, with a custom
backend straight over WebGL2 for browsers without WebGPU.

</td>
<td valign="top">

### ⚡ Performance guarded
Kernels are timed against Bevy natively and against three.js and PlayCanvas in WebAssembly.
Guards in the bench fail a change that gives back a lead, and budgets hold every frame and tick.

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
  <img src=".github/assets/architecture.svg" alt="integra's crates in four layers: presentation, hosting and network, world modules and core, with a game supplying rules, data and presentation" width="100%">
</p>

The kernel knows nothing of networks, files, clocks or pixels; the renderer knows nothing of the
simulation; a game's rules know nothing of either. The server links a game's rules alone, and the
browser client adds its presentation. [ARCHITECTURE.md](ARCHITECTURE.md) is the full picture.

<details>
<summary><b>All 42 crates</b></summary>

| Layer | Crate | What it is |
|---|---|---|
| Core | [`kernel`](crates/kernel) | The deterministic world core: plain-data components, ordered systems, snapshots, hashes, `Partition`, plugins and the `Game` traits. |
| | [`math`](crates/math) | The numeric vocabulary every crate shares: deterministic elementary functions, colour transfer, easing and springs, hashes, seeded random draws, vectors and projection. |
| | [`data`](crates/data) | A game's data files read at run time instead of compiled in, in named parts, each with a fingerprint a client and its server compare. |
| World | [`terrain`](crates/terrain) | Procedural terrain from JSON recipes: heightfields, lakes, zones and scattered props, bit-identical on every target. |
| | [`settlement`](crates/settlement) | Towns planned on generated land: roads that follow the ground, districts, lots, foundations, buildings in a style the game supplies. |
| | [`setpieces`](crates/setpieces) | Small places composed along a road on generated land: a tale told in beats, each piece where the land gives it a reason, its parts laid out by relation. |
| | [`survey`](crates/survey) | A land judged without anybody looking: a line walked at eye height, what comes into view and when, how bare the ground is, what cannot be. |
| | [`structures`](crates/structures) | Destructible structures as data: materials, blueprints, support collapse, rubble and repair. |
| | [`matter`](crates/matter) | Destructible volumetric matter: voxel bricks over the land, dug and filled by the rules, stored content-addressed. |
| | [`fracture`](crates/fracture) | Voronoi pre-fracture of convex hulls and closed meshes into convex cells. |
| | [`props`](crates/props) | Plants and rocks generated from recipes and a seed into meshes, at four levels of detail. |
| | [`reactions`](crates/reactions) | Systemic reactions as data: surfaces, clouds and statuses, and one rule table so chain reactions emerge. |
| | [`spatial`](crates/spatial) | Deterministic spatial queries: convex hulls, sweeps, occlusion trees, sightlines and hit queries over a body's recent past. |
| | [`physics`](crates/physics) | Deterministic swept motion through convex solids: characters that slide, step and climb, prop contacts and ballistics; rigid bodies that tip over, stack and sleep. |
| | [`navigation`](crates/navigation) | A tiled layered grid of floors rebuilt only where it changed, hierarchical search, routes and flow fields. |
| | [`abilities`](crates/abilities) | Moves as data: phases, hit windows, cancels, buffers, charges, root motion and combo graphs, and the timeline that plays them. |
| Hosting | [`server`](crates/server) | The authoritative server: hosts partitions, speaks WebSocket and WebTransport, serves the browser client. |
| | [`client`](crates/client) | Client-side prediction and reconciliation. Pure: no I/O, no clock. |
| | [`host`](crates/host) | Runs partitions for real: input arbitration, recording, replay, forks and a worker pool. |
| | [`protocol`](crates/protocol) | The wire protocol between clients and servers. |
| | [`cluster`](crates/cluster) | A fleet of servers: who hosts which partition where, and the sealed links between them. |
| | [`control`](crates/control) | The fleet's control plane: accounts, characters, leases and placement, in SQLite. |
| | [`objects`](crates/objects) | Stored worlds in object storage (AWS S3, Cloudflare R2, MinIO). |
| | [`analytics`](crates/analytics) | Player analytics written beside the play and never in its way. |
| Presentation | [`render`](crates/render) | The renderer on wgpu: PBR skinned models, instancing, HDR, shadows, ambient occlusion, bloom, tone mapping, UI on top. |
| | [`webgl`](crates/webgl) | A wgpu backend straight over WebGL2, for browsers without WebGPU. |
| | [`ui`](crates/ui) | UI as data: JSON documents with flexbox layout, text, icons, bars and rings, bound to live values. |
| | [`vfx`](crates/vfx) | Effects as data: flipbook, procedural and mesh emitters, trails, ribbons, arcs, lights, fog and volumes. |
| | [`audio`](crates/audio) | Spatial sound, a director that picks which voices are mixed, procedural sounds and a real-time mixer. |
| | [`camera`](crates/camera) | A third-person spring-arm camera that fits itself into the room around its figure. |
| | [`feel`](crates/feel) | Game feel: camera trauma and kicks, animation pace dips and impact profiles as data. |
| | [`model`](crates/model) | Models as data: SDF parts, materials and SVG decals baked into skinned meshes; poses; BVH import and retargeting. |
| | [`mesh`](crates/mesh) | Mesh algorithms every producer shares, such as vertex-cache ordering. |
| | [`detail`](crates/detail) | Procedural detail meshes: lathes, sweeps, tiled roofs, lattices, rope, stonework, arches and stairs. |
| | [`surface`](crates/surface) | The vocabulary of surface dressings (paving, masonry, planks, thatch, …) content picks and the renderer draws. |
| | [`web`](crates/web) | A client's page in the browser: connection, staged loading, worker threads, records. |
| Tools | [`cli`](crates/cli) | Headless tools for agents and humans: simulate, replay, inspect, trace, fork, test netcode, bake and render. JSON in, JSON out. |
| | [`assets`](crates/assets) | Offline baking: model assets, FLAC recordings, precompressed web roots. |
| | [`review`](crates/review) | A scene reviewed without anybody looking: the faults a player would complain of in one that was played and drawn, when, how badly and what to do. |
| | [`craft`](crates/craft) | Man-made things as recipes: shapes and layered surfaces by expression, traced and baked into a model (`integra-craft`). |
| | [`toy`](crates/toy) | The smallest complete integra game, with a data directory of its own: the game the engine's tests play. |
| | [`stamp`](crates/stamp) | Stamps a program with the git commit it was built from. |
| | [`unify`](crates/unify) | Pins third-party features so each crate compiles once per checkout. |

</details>

## A game, in sketch

A game implements `integra_kernel::Game`: its components, its schedule of systems, and how tick 0
is built from a seed. The engine does the rest.

```rust
use integra_kernel::{ActorCommand, Game, Partition, Schedule, Schema, View, World};

struct Arena;

impl Game for Arena {
    type Command = Move; // what a player sends each tick: plain data
    const NAME: &'static str = "arena";
    const TICK_HZ: u32 = 60;

    fn schema() -> Schema {
        Schema::builder().component::<Body>(View::Always).build()
    }
    fn schedule() -> Schedule<Move> {
        Schedule::new().add("movement", movement) // fn(&mut World, &TickInput<Move>)
    }
    fn init(world: &mut World, seed: u64) {
        // tick 0, built from the seed (and the game's data) alone
    }
    fn last_commands(world: &World) -> Vec<ActorCommand<Move>> {
        Vec::new()
    }
}

let mut world = Partition::<Arena>::new(seed);
world.step(&input);         // world(t+1) = step(world(t), input(t))
let what_if = world.fork(); // a branch, bit for bit
let hash = world.hash();    // what a replay must reproduce
```

Larger games are put together from plugins: each feature registers its components, systems,
operator tools, data definitions and settings, and the kernel resolves the systems into one total
order, the same in every build.

## Performance

<p align="center">
  <img src=".github/assets/performance.svg" alt="Bar chart: integra kernels against Bevy, times faster natively. linear to sRGB8 encode 13.6x, octahedral normal encode 8.9x, random unit direction 5.2x, sin_cos 3.8x, welded vertex normals 3.4x, Quat::angle 2.4x, Mat4::look_at 2.2x, rigid transform apply 2.2x, Quat::rotate 2.1x, atan2 1.8x" width="100%">
</p>

Competitors are the floor, not the target. Every kernel is measured apples to apples (same work,
same inputs, same accuracy and guarantees) against Bevy natively and against three.js and
PlayCanvas in WebAssembly, and a speedup may not loosen accuracy, determinism or edge cases.
[Performance guards](docs/architecture/performance-guards.md) explains the guards, what was measured
and the frame budgets; [`bench/`](bench) holds the guards, the competitors' sides and the fixtures.

## Getting started

The toolchain is pinned by `rust-toolchain.toml` (stable, with the `wasm32-unknown-unknown`
target), so `rustup` installs what is needed on first use.

```sh
cargo check --workspace          # every crate, native
cargo test --workspace           # the engine's tests; a game-level test plays crates/toy
cargo doc --workspace --open     # API docs
```

The `dev` profile is optimised (`opt-level = 3`, incremental), because tests simulate thousands
of ticks; `--release` is for benchmarks and shipping. On WSL, where `/dev/dxg` shares the host's
GPU, run anything that renders through `scripts/soft.sh`, which keeps it on CPU rasterisers.

### Parallel worktrees: Kache pilot

For builds in parallel checkouts, install the measured Kache version and run Cargo through the
opt-in wrapper:

```sh
cargo install kache --locked --version 2.5.1
scripts/cargo-kache.sh build --locked --workspace
kache stats --full --last-build --root "$PWD"
```

The wrapper selects Kache for that command and keeps Cargo's `target/` inside this checkout, so
worktrees share Kache's per-user store without sharing Cargo's writable build state. Plain Cargo
commands stay unchanged. The first compiler build fills a fresh Kache store. Ephemeral CI runners
need a persistent or remote Kache store before they can reuse outputs across jobs.

### The headless toolkit

`integra-cli` is generic over the game: a game's own binary calls
`integra_cli::main::<MyGame, MyPresenter>()` and gets the whole toolkit. Every command prints JSON.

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

## In Blood

[`blood/`](blood) holds the whole engine again, written in [Blood](https://blood-lang.org): every mechanism of the crates
above, proven against them hash by hash, from the kernel to the renderer, the server and the page, with a small game
(`blood/demo/play.sh`) that runs on nothing else. Shinobi Society runs on the Rust crates. What differs, what is not
there yet and how the two are kept alike: [blood/README.md](blood/README.md).

## Status

integra is in active development and this repository is a private preview of the engine alone.
Shinobi Society and its game data live in the game's own repository; the docs mention it where it
shaped the engine, and nothing here needs it: the engine's tests play its own toy game, and the
bench times the engine on fixtures of its own. No license has been chosen yet, so all
rights are reserved.
