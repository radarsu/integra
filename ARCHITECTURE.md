# Architecture

## The one contract

```text
world(t+1) = schedule(world(t), input(t))
```

`integra-kernel` makes this hold by construction:

1. **All simulation state lives in the `World`.** Components and resources (components of the
   reserved `EntityId::WORLD` entity) are the only state. Systems are plain `fn`s with nowhere to
   hide any.
2. **State is plain data.** A component is a fixed-layout `Pod` value with a stable schema name
   (`"integra.Departing"`) and version. A snapshot is a byte copy, a fork is a clone, a hash is a hash of
   those bytes, column by column (`StateHash`: a world rehashes only the columns that changed).
3. **State is canonical.** Iteration and snapshots sort by `EntityId`, ids are never reused:
   the same logical world always has the same bytes, whatever history produced it.
4. **Order is total.** A `Schedule` runs its systems in one fixed order, on one thread.
5. **Nothing enters except the `TickInput`.** No clock, no I/O, no ambient randomness (`Random` is a
   seeded resource). Joins, leaves, actor commands, what actors say, operators' tools
   ([*Operator tools*](docs/architecture/operator-tools.md)), what other partitions sent and the time the driver says it is (*Messages
   between partitions, and the time*) arrive as data; the sequence of inputs *is* the recording.
6. **Simulation math is deterministic across targets.** Only IEEE basic operations and `sqrt`;
   the elementary functions rules need (`sin_cos`, `atan2`, `powf`, ...) are `kernel::math`'s,
   made of those, never the platform library's (each rules crate's `clippy.toml` refuses them). The server (x86-64) and browsers (wasm32) compute
   bit-identical results, which is why client prediction of your own movement is exact.

What a tick does that is only to be shown (an explosion, a blow landing, words said) is no state:
the rules **emit** it as a typed, plain-data **signal** (`kernel::signal`, `World::emit`) instead
of leaving an entity for clients to find. A world holds only the signals of the tick it last
stepped; they are in no snapshot, hash or document, never take an `EntityId`, and no rule reads
one (what a rule needs of a happening is state of its own). They are a pure function of the
ticks, so a replay of a recording emits the same ones and recordings carry nothing for them:

```text
signals(t) = what schedule(world(t), input(t)) emitted
```

Presentation plays signals, never differences between frames: a moment that is the edge of some
state is emitted by an edge (`kernel::edge`), one a rule causes by that rule, each carrying the ticks
it is fitted to, so a client plays it once, predicted or confirmed, and drops one a prediction got
wrong.

What rules work out from a world and would rather keep is no state either. It says exactly what
it was worked out from (`World::stamps::<(A, B, …)>()`, the stamps of the columns read, named by
type) and is kept with the world (`World::derived`, none of it in a clone) or, when every world
asking with that key gets the same, in a process-wide `integra_kernel::Memo`. A memo grows while it
thrashes, makes a value once for concurrent askers, and through `Memo::of` keeps each world's last
value with the world, so no number of partitions evicts it. An entity found by a key of one of its
components goes through `World::find_by` (`Keyed`), an index kept with the world that answers as a
scan in id order does. A game keeps no lists of stamped values of its own. Content named in world
state is named by a stable id (the `DefId` of its file's name), never by its place in a list.

## Layers

```text
                 ┌──────────────────────────── presentation ───────────────────────────┐
                 │ a game's client (games/<game>)  crates/render ◄ crates/ui            │
                 │ a game's presentation (HUD, sounds, feel, characters)                │
                 │ crates/web (browser platform: connection, loading, page, records)    │
                 └──────────────┬───────────────────────────────────────────────────────┘
                                │ predicted world (read only)
 ┌──────────────┐   ┌───────────┴───────────┐   ┌─────────────────┐   ┌─────────────────┐
 │ crates/server│   │ crates/client         │   │ crates/cli      │   │ tests, agents   │
 │ clock, sockets│  │ prediction, reconcile │   │ sim/replay/fork │   │ (rpc)           │
 └──────┬───────┘   └───────────┬───────────┘   └────────┬────────┘   └────────┬────────┘
        │ crates/host: Authority (input arbitration), Recorder, Run (replay, fork)          │
        └───────────────┬────────────────────────────────┴─────────────────────┘
                        │ Partition<G>: step · snapshot · restore · fork · hash · inspect
              ┌─────────┴──────────┐        ┌──────────────────────┐
              │ crates/kernel      │◄───────│ a game's rules       │
              │ deterministic core │  Game  │ (rules, level, bot)  │
              └────────────────────┘        └──────────────────────┘
```

Dependencies only point down. The kernel knows nothing of networks, files, clocks or pixels; the
renderer knows nothing of the simulation; the game's rules know nothing of either. What a game
computes only to be shown or heard is a crate of its own above its rules (Shinobi Society's
presentation: the HUD's values, the minimap, nameplates, the sounds, how impacts feel, the
characters' models, with the data they draw on), which reads the rules and is
never read by them: the server links the rules alone, and editing a sound or a UI document
rebuilds neither the rules nor the server.

A server is one node of a **fleet** ([*A fleet of servers*](docs/architecture/fleet.md)), and three crates beside it make the
fleet, all generic over the game and none read by the kernel, the client or the CLI:

```text
 crates/server     a node: steps the partitions it hosts on one simulation thread; a fleet of one
                   when standalone
   ├─ crates/control   the control plane: accounts and characters, the directory of which node
   │                   hosts which partition under which lease, founding, placement; one SQLite
   │                   database. Reads cluster and kernel, never host or server.
   ├─ crates/cluster   the fleet's words (ControlRequest, ControlPush, PeerRequest, Epoch, Region)
   │                   and the links they cross: Noise sealed with the fleet key, framed calls,
   │                   notices and pushes, a pool of peers. Reads kernel and protocol only.
   └─ crates/objects   stored worlds in object storage (S3, Cloudflare R2, MinIO; a directory or
                       memory for tests): a Backend for crates/host's Store.
```

Below the game, besides the kernel, sit generic rule modules it builds its world from:
`integra-terrain` (maps), `integra-settlement` (towns planned on them, built in a style the game
supplies), `integra-matter` (destructible volumetric matter over the land), `integra-props`
(plants and rocks generated as meshes), `integra-reactions` (the environment's reactions), `integra-spatial` (convex solids, geometric queries and indexes,
sightlines, hit queries over moving bodies and a body's recent past),
`integra-physics` (deterministic swept character and prop motion through those solids, and what a
character controller needs round it: climbing, getting a wedged body out, not taking the step of a
body at rest; and rigid bodies that turn, tip over, stack and sleep, `rigid`), `integra-navigation` (where an agent can go and how it gets there: a tiled layered
grid of floors (with barriers no walker passes, stands on or climbs), hierarchical search, routes,
flow fields (a fine one round a goal, and over a whole map a `Beacon`: the next entrance on the
cheapest way from every entrance, each tile's field made the first time a walker there asks,
`Query::beacon`, `Query::lead`), avoidance; [*Navigation and sight*](docs/architecture/navigation.md)),
`integra-camera` (a third-person camera fitted into the room around what it follows;
deterministic, so rules may place one), `integra-abilities` (moves as data, the timeline that
plays them, cooldowns and charges (ammunition: `Definition::ammo` charges hold until the host gives one back,
`give_back`; `Runtime::tick` takes each entry's ability), sustained lifetimes as stored facts: `sustain(began, now, …)`),
and `integra-structures` (destructible structures: support collapse in one pass in index order;
lifetimes as deadlines, `deadline` and `expired`).

The last six operate on plain geometry, definitions and host-owned state. They do not name a game
or depend on its components. A game keeps its own component schemas and supplies adapters:
physics receives time steps, collision response (the steepest face a walker stands on:
`CharacterSettings::walkable`) and terrain policy; the navigation receives the solids and the
ground as a `Source` and the walkers as `Profile`s, and keeps nothing of the world's (in Shinobi
Society every walker of the rules finds its way on it: monsters, the server's bots, a
battlefield's bots; its seals are barriers in it; a level names no ways of its own; monsters steer
round each other with `steer::avoid`); the camera receives the obstacles, rooms
and doorways around it (`Surroundings`); abilities
receive opaque condition/tag bits and a resource budget, and play the moves the game writes as
data in its own words (its tags, inputs and tempo channels); structures receive a material catalog
and blueprints.

**Moves as data.** An attack is a move (`integra_abilities::Move`, read from the game's files):
ordered phases in ticks with tags (armor, a charge held open while its key is), hit windows naming
shapes, a cancel window, an input buffer, a root-motion carry curve, cues, and the branches to the
moves that may follow it by input or that it turns into while held (a combo graph). An actor's
move as it plays is an `integra_abilities::Timeline`, plain `Pod` state in the game's own component:
which move, which phase, the tick the move began and the tick the phase did, the phase's resolved
length and tags, a kept press, a charge. One pure step a tick (`Timeline::advance`) says what
fired; nothing is a countdown, so a client draws a blow from the stored facts, and its prediction
runs the same steps. `Timeline::until(set, tempo, now, tags)` and `Timeline::over_at` say from the
stored facts when a move leaves a set of tags (a blow lands) and when it is over (its actor is free),
a held phase reckoned held until full, so whoever shows the move is told when without working its
phases out again. So for all state that changes with time: the tick it began or ends is stored
(when a monster's mood began, when a wall crumbles, when a channel or a weather began, when a
sentry is ready again), so a row is written when something happens, not every tick it lasts.
Durations follow tempo channels the game names (a weapon's file timings at the world's pace, as an
upgrade makes them), scaled by exact integer rounding. What a hit strikes is
`integra_spatial::reach`: a sector, an arc swept between two facings, a disc or a strip over the
ground held by a height band (feet or box), a ball, a swipe that never reaches behind its striker,
a lane (a path's lanes), or a capsule. Over candidate bodies indexed once (`Targets`, which a game
keeps with its world keyed on the stamps of the columns it read), broadphase first; the caller says
who may be struck, asked only of those a shape holds, before sight is traced through its occluder;
answers in key order. A zone a game telegraphs is the shape its attack strikes.
Shinobi Society's weapons are moves in its skill files, played for every weapon by one module;
what data cannot say (a flash step, a flight, a ricochet) is a hook a module registers by effect,
never a central `match`. An attack whose phases end on what happens in the world (a monster's
leap until it lands, a string of beats) is run by its owner's own step, on the same `Timeline`
restarted as each phase begins (`Timeline::restart`, counted from its next step): its clock is
stored facts too. What is a game's own stays the game's (Shinobi Society's water walking, flight,
chakra, effects, construction permission, travel and content).
Spatial indexes are derived read-only data; rebuilding one cannot change a query's answer. A planned
town's own index answers a region, a segment or a point of the ground (`Settlement::pieces_in`,
`pieces_along`, `pieces_at`), a building is found by its stable key through a sorted table
(`building_by_stable`), and a building's storeys, doors, stairs and windows are ranges of the
town's lists (`Building::storeys`…), so a game keeps no second index or per-building scan of a
town; what follows from a plan alone is worked out once with it. What players change of a planned town is
world state laid over it through the engine's edit layer (`integra_settlement::{Edit, Edits,
Standing}`: which buildings changed and which pieces each owns, queries that leave out what no
longer stands as planned), a building's blueprint is `Settlement::blueprint` with the game's rubble
policy, and a piece with no state of its own stands whole (`integra_structures::states`).
A shot's tick is one pure step (swelling, slowing, flight) shared by live shots, previews and a
breath; bodies are swept over the whole tick (`integra_spatial::sweep`, earliest first, ties by
entity id), the world checked at a fixed step along it. What a skill's effect is lives in one row
of the game's (in Shinobi Society: its use, kind, cast, sizing and units).

The server and the CLI are libraries generic over the game. `integra_kernel::Game` is only the
simulation core, all a `Partition` needs to run, replay and fork a world: the schema, the
schedule, tick 0 (`init`, or a named level: `levels`/`init_level`, the worlds `--level` starts
from), the client's guesses (`last_commands`, `extrapolate`, `stalled`), bots, what each viewer
may see (`view`, `replication`: built from the kernel's view policies, `integra_kernel::view`'s
`Redaction`, `Owners` and `Rewrites` for rows shown otherwise, in shared layers, each answering the
wire filter, its cache key and the view as a world, `World::redact`, `keep_owned`, `rewrite`, from
one object, so the two cannot drift), the content a world names, and the operator tools (`tools`,
`apply`: ops are applied inside the tick, in every replay). What else a driver asks of a game is
in a trait of its own over `Game`, each method with a neutral default, and each driver bounds on
just the ones it uses (the server on `Hosting + Observed + Toolkit`, the CLI on all three and a
`Presenter`). What measuring prediction asks of a world is the rules' too, on `Game`:
`actor_position`, `actor_entity` and `disturbance` (netcheck, `predict`, `trace`, the client's
corrections):

- **`Hosting`**: what a driver hosting several partitions asks, each a pure function of a world.
  `partitions` (the levels a server hosts together, one durable partition each), `admission` (how
  a world regards an identity: `Home`, `Open { vacancies }` or `Closed`), `departures` (the actors
  the last tick sent to another partition, and what to hand over; by default every actor the last
  tick sent away: a feature calls `World::depart` (the partition by name, the arrival), which puts an
  `integra_kernel::Departing` on the entity until it goes, so the rules read 'is leaving' from it and a
  departure the server did not take stays visible to them; `transit` is what to hand over
  when an operator moves one instead; `instance` is how to build one the rules send someone to
  that nobody hosts: a level and a seed, built off the simulation thread and hosted on demand,
  never listed, routed to at sign-in only by an identity it calls `Home` (a match someone's
  dropped connection left them in), and let go once nobody is in it and it calls nobody home;
  one the game keeps (`Instance::keep`) is saved as it is let go and loaded from there the next
  time someone is sent to it; `soon` names the instances a world's actors are likely to be sent
  to shortly, which a server builds ahead, with nobody waiting, at most two at once, and lets go
  as any vacant instance if nobody comes, not building it ahead again for a minute), `homes` (every identity a world calls `Home`, the index a fleet
  keeps to send a signing-in character home without asking every world), `messages` (what the last
  tick sent to other partitions, as bytes only the game reads; by default what the world's outbox
  sends, `integra_kernel::mail`, never more than `Message::MAX_PER_TICK`), `records` (what is kept
  of an identity), `restored` (clean up a world loaded from storage after a restart), `listing` (what anyone may know of a place before signing in)
  and the characters' profiles a server keeps (`profile_required`, `check_profile`, `check_record`,
  `example_profile`). Where players found the places they live in, four more: `founded_places`
  (whether they do), `charter` (what a founding request builds: a partition's name, the level and
  seed its world is built from, and how it lists until it is hosted, or why it cannot be
  founded), `found` (make the world just built for a charter its founder's, on its tick 0, before
  it is recorded or hosted) and `example_charter` (a request that founds a place in an empty game,
  for load tests).
- **`Observed`**: what drivers that watch the play ask ([*Screenings*](docs/architecture/screenings.md)): `episodes`, `spectator`,
  `watching` and `overview`, the `chronicler` that writes an episode down and the `auditor` that
  reviews a recording.
- **`Toolkit`**: how the game reads to agents and tools speaking JSON: `summary` (a scoreboard),
  `parse_command` and `describe_command` (a command shorthand).
- **`Presenter`**: what drivers that draw a world ask, from a type of the game's presentation
  rather than the game (`type Game`, so the rules carry none of it): `ui_values` and `ui_images`
  (UI laid out headlessly), `scenery` and `backdrop` (`integra model scene`, the client's land).
  The CLI takes both, `integra_cli::main::<G, P>()`.

None of them run inside the simulation; a village, a resident, a founder are the game's words for
what they answer. The binaries that bind them to a game live with it, under `games/<game>/`: its
server, which links the rules and nothing of the client, its CLI and its browser client; so does
the game's presentation. No crate under `crates/` depends on a game except in tests.

Under the browser client is the browser's platform, `crates/web` (`integra-web`). `crates/client`
stays pure (no I/O, no clock), which is why the transport is a crate of its own:

- `net`: WebTransport where the browser has it and the server offers it, else the WebSocket; the
  protocol's framing, acknowledged states and redundant commands; generic over the game's
  command, `Connection<C>`.
- `loading`: loading in stages behind the page's veil (needs, pace, the look budget, the veil); each
  feature's loading is a `loading::Step` (its name, the steps it comes after, how soon it is needed,
  one piece of work), put in order once by the kernel's resolver (`integra_kernel::order`, the one
  `Rules::schedule` uses) and run under the frame's budget, the most needed first
  (`loading::Steps`).
- `assets`: the presentation closure, which assets the world drawn wants and how soon, followed
  one diff at a time ([*Loading*](docs/architecture/loading.md)); what a kind of lazily loaded asset
  holds is one book (`assets::Residency<K, V>`: wanted, asked for once per need, held, released,
  forgotten when the device is lost).
- `platform`: what it asks of its page (query, console, storage, memory, uploads to
  `/api/flight` and `/api/journal`).
- `ui`: the router (what is open, Back, the captured mouse) and how a panel draws: `View` draws a
  key's markup only while shown and when the key changed (`draw_with`), keeps a frame
  (`draw_frame`), draws its parts in place (`Part`), and keeps keyed canvases across drawings;
  `morph` patches in place. What a panel's controls do is written into its markup as a value of its
  own type (`ui::act`, a serde path: `tab/map`) and read back by one delegated listener per panel,
  `Presses<T>` (clicks, presses as the button goes down, `data-alt`, fields as typed or let go, a
  click beside its dialog, a press at a point), which also queues what the program presses itself;
  markup is written escaped (`ui::html`). `View`, `Presses` and `Listener` build headless, so a
  panel runs off the browser with no twin, and `View::layout` stamps what may have moved the layout
  (drawings, resize, scroll, loads, entrances ending), which is when a panel reads it.
- `input`: the player's keys, mouse and wheel as the game's actions, which the game only declares:
  `Bindings<A>` (a key and an alternate per action over its defaults, the layout's key names, key
  caps, clashes by scope), `Actions<A>` (held and pressed edges; repeats never press; everything let
  go of on blur, a pausing layer and Cmd-up, a still-held key bringing back only what resumes),
  `Frame<A>` (what the page heard since the last frame, through the same calls from a browser's
  listeners and a headless driver) and in the browser `Input<A>` (fields, chords, pointer lock and a
  drawn cursor, wheel steps by distance, side buttons, the raw event log).
- `page` (browser): the frame loop (`page::Host`): a client's `Frames` on every animation frame, the
  canvas kept at its displayed size, and on a worker's beat while a hidden page is still making
  something ready.
- `speaker` (browser): where sound comes out: `integra_audio`'s mixer in an `AudioWorklet` of the
  engine's own script (a blob), opened by the first press, suspended while hidden or muted. What
  plays is the director's (`integra_audio`): events by number (`EventId`), a chain of names worked
  out once by `Bank::resolve` and kept until the bank's events change (`Named`, `Pending` or
  `Unnamed`), a start retried until it is too late (`Audio::play_event_within`).
- `layers`: a client's layers (`Layers<dyn Layer>` over the game's trait): one order, `Class`
  essential or cosmetic (cosmetic ones only while wanted), each layer's share of a phase timed into
  the frame's costs.
- `urls`: bytes the page shows at an address of their own, a `blob:` URL made once per name (a data
  URI off the browser).
- Its records of itself: the flight log (`flight`), the journal a replay lives again
  - what any client writes in the flight log is the engine's: `Laps`, `costs`, `network` (`miss`
    over the game's kinds), `correction`, `cues`, `heap`, `anomalies` (through the client's
    `Vocabulary`), `Reports` (when the log and journal go), `shots` (pixels handed over as
    `Picture`s), `pace::FramePace` and `analytics::Minute`.
  (`journal`), and its heap, counted by an allocator the program installs (`heap::Counting`).

Browser parts are wasm32 only; the rest builds everywhere, so a headless client keeps the same
records. A game's client keeps its own twins of the browser's parts off the browser (net, loading,
platform), which share their rules (`net::Shared`, `loading::State`).
What a player asks of the rules once goes through `Predictor::ask` ([*Asks*](docs/architecture/asks.md)): numbered, sent
until the server took it, predicted, and answered in the ask's own type (`Predictor::asks`). A button
pressed for the rules to see held in a few commands rides them on `integra_client::Riding`.
`Present::time` (the game's own time, the kernel's tick by default) and `Frame::{time_age,
shown_age, time_age_on, behind, is_yours}` turn what a game stamps in its own time into ages on each
entity's clock.
`integra_client::Moments<K>` plays moments from ticks the world stores, each once as its clock
reaches it, none from before it was seen.

### A game made of plugins

A game is put together from its features, each registering itself (`integra_kernel::Plugin`): the
components it owns, the systems it runs, the operator tools it offers (`Rules::tool`) and the kinds
of letter it sends to other partitions (`Rules::letter`: posted with `World::send`, written as it
goes, paced under the driver's limit with patient pages in the room left, merged while a copy waits,
and read once by its kind, `mail::received`) and the tables other partitions keep a copy of
(`Rules::mirror`: sent with `World::sweep`, one lap per place in pages cut to fit a message and
posted only in the room the tick's letters leave, taken whole by the copy with `mail::Page::keep`),
the instances it builds by names of its own (`Rules::instance`, which `Hosting::instance` asks in
registration order) and what it cleans up, or refuses, in a world loaded from storage
(`Rules::restored`, each under its name: `Hosting::restored` runs them all in registration order and
reports what each did), written in the feature's own module. A keyed definition table read from data
files says so where it is registered (`rules.definitions::<T>(library).files(dir, parse)`), and live
data and restored worlds follow every such set the same way (`Rules::definition_files`). A feature's
tuning file is a setting of each world (`Rules::setting`, `kernel::setting`): a table of one JSON
document, the build's until the world is retuned, reloaded with live data, covered by the world's
hash; a process-wide static of numbers is only the build's copy, read by checks of the build's own
data. A tool reads its arguments as declared (`tool::Args`, `Param::list`): a default is said once,
on its parameter. A game's definitions of one kind, one file each, are an `integra_data::Catalog`;
fixed-size text in plain data is `integra_kernel::Text<N>`; charges that come back one at a time are
an ability's cooldown (`integra_abilities::Definition`), never a count plus a countdown of the
game's own. The game lists its plugins once, sorted by name (Shinobi Society's `PLUGINS`), and
builds its `Schema`, its `Schedule` and its tool
catalog from them with `Rules`. A system is placed by what it runs after or before
(`rules.system("dives", dives).after("tethers")`), and `Rules` resolves every such constraint to one
total order, the same in every build (ties go to registration order; an unknown name or a cycle
panics when the rules are built). A system that has nothing to do unless some entity has a component
of its feature says so (`.when_any::<Pool>()`, `Placement::when_any`, or one of several:
`.when_any_of::<(Arrow, Returning)>()`; its `Guard` in `crates/kernel/src/schedule.rs`): the
schedule skips it on every tick no entity has one when its turn comes, a row count read from world
state alone, so every replica skips on the same ticks and a mechanism nobody in the world is using
costs nothing a tick (Shinobi Society's `mechanisms` bench holds those systems in an idle world to a budget, and
checks that running them anyway changes nothing). A system gets one guard, and only if it does
nothing at all without one (no state changed, no signal, no timer or resource advanced): one that
also acts without it (spawns from a resource or a level, ticks a clock) is left unguarded. Which
columns a rule writes for nothing (a new stamp, the same bytes) is the kernel's `WriteAudit`
(`Schedule::run_audited`, or `WriteAudit::seen` after `Partition::step_watched`); a game's test
plays a busy level and every level audited, and fails on a rule that does so on more than one
tick in fifty (Shinobi Society's does), every rule held to the same share with no exemption list. A
state read on both sides of the system that counts it stores its end ticks and a phase written only
on the tick it changes (in Shinobi Society, a counter's phase). So adding a feature adds a module and one line, and
two features added at once touch different files. State every feature reads (bodies, players,
blocks, the level's tuning, the command) is the game's shared components; everything else lives
with the feature that owns it.

A game's client follows the same shape. Shinobi Society's `App` is split by concern (the cast, the
session, connecting, entering, the camera, aiming, the view, panels, the flight log), and what a
feature draws over the world every frame (shapes, particles, models, the elements' effects,
lights, guides, labels, the sky, and what it makes heard) is a `Layer` in that feature's module
(the game's trait, kept in one order by `integra_web::layers`), listed once: the frame hands every
layer the same drawing (the world drawn, where every figure and monster is, you, the camera's eye,
the frame's time, the command, the weather blended) at fixed points of the frame, so a new one
needs no field of `App` and no line in its frame. Every effect flings and retires what it
throws the engine's way: `integra_render::motion` (arcs, drag, drops, glints) and
`integra_render::bursts` (a list on its own clock, its `Dice`; `Bursts::until` runs one on the page
clock). A weapon's blows are data too: its skill file binds an effect to each moment of a blow (a
blow, a finisher, a charged blow, a slam), played at the contact and handed its colours and
numbers. An effect's phase reads the frame's page clock (seconds, wrapped hourly); what follows a
target eases by `integra_math::ease::approach(dt, tau)`; a blow's numbers are a `Dice` keyed by
the impact, and how a status looks is read once. How a monster's materials glow (eyes, seal
lights, stripes, claws, markings, lanterns) is data in its body file: its own colour pushed
towards another and brightened by named curves of its animation graph
(`integra_model::anim::graph` curves: rules per layer by state and condition, read with
`Graph::sample`), not a function per kind. What a feature shows of a happening (a blast,
a shell bursting, dust shaken off) is an effect from data, played through its layer's `vfx`
(`integra_vfx`: handed its colours and numbers as inputs, `Instance::inputs`, and the wind where it
plays, `Instance::wind`), held to the frame's effects budget and the player's quality; a play
outliving what showed it is kept by its layer's key and played on to its end. Something
broken into pieces of itself (a boulder, a prop, a building's piece, a falling mass) is cut into
them on a worker by `integra-fracture` and drawn through the client's pool, each
piece flown, landed and faded by the vertex shader from its age alone, as many as the player's
preset allows ([*Effects as data*](docs/architecture/effects.md), *Shatter*). What a
layer hands the renderer stays the renderer's: after a lost context a renderer built anew takes it
over under the same ids (`Renderer::take_over`), and only what the caller can fetch again or re-make
(decoded textures, meshes marked `Renderer::release_source`) is uploaded anew, by its holder, when
`Renderer::restores` changes; no layer re-uploads by hand. Placements gathered each pass are
`integra_render::Placements<K>` (placed by the caller's key, the rest swept), and a model the client
bakes is wanted by need from one keyed store. Which level of detail each
instance draws is the renderer's: a set uploaded with its levels (`Renderer::upload_lod_instances`,
`Lods`: meshes, distances that may grow with scale, a reach, an impostor hand-over) picks each
instance's level in the GPU cull pass (on the CPU for small sets and WebGL2, re-picked every 2 m),
holding it 5% past a boundary so nothing flickers; no layer re-sorts placements as the camera moves.
At Low detail, layers keep a share
of each seeded family (`Particle::keep`) rather than every other particle. Stateless dice keyed
by numbers are `integra_math::random::keyed` (a fold of `mix`; `pair` is its unit for two), drawn by
weight with `random::weighted`. Contours of a sampled field are `integra_math::contour` (marching
squares, a saddle settled by its cell's mean) and corner cutting is `integra_math::polyline::chaikin`.
What the HUD writes over the world is pinned by `integra_ui::pin` (`Eye`, `visible`, `fade`, slots
kept by `Pool` and set by `Table`, `Risers`, `Stack`; a marker that must always show is kept on the
`Ring` round the crosshair, an arrow when out of view, its `Pointer`; a label over what the
crosshair is on dims, `dim_near_middle`). A place of the screen that tells notices one at a time (a
banner, a corner slip) is `integra_ui::notices` over a JSON catalogue (takeovers, news in turn,
ambient; `told_in` shares a node), never a feature's own queue. A number is written one way per kind
by `integra_math::figures::Figure` (clock, countdown, compact, grouped, decimals), named in a UI
document's text hole (`{left:clock}`) and used by a program's own words (in Shinobi
Society, its presentation's). A UI's values are written in place from what the program holds
(`integra_ui::Values::write`, any `serde::Serialize`); a part's hidden shape is its `Default`, so a
frame names the same names every frame and nothing is built as a tree. Counts drive repeated parts
(`repeat` bound to a count, numeric conditions), a flash fires on a bound number's change, a node's
entrance or flash reports its `sound` for the program to play, and labels are placed round anchors
after layout by their real size (`label`, `obstacle`).

## Engine and game

integra is a generic engine; Shinobi Society (`games/shinobi-society`, a 3D game about belonging to
a village of shinobi, for the web and native) is the game it is built for first. Engine work is
driven by that game but never shaped to it:

- **Built on demand.** An engine capability (terrain, partitions, persistence, scripting, …) is
  added when Shinobi Society needs it, not speculatively, and only as far as it needs it.
- **Generic in form.** Nothing under `crates/` names a game concept: no villages, shinobi,
  chakra, quests or sand. The engine offers the mechanism (a destructible-terrain field, a partition
  spawned on demand, a deterministic rule module); the game supplies the meaning, as components,
  systems and data under `games/`. The test: would a racing game or a city builder use it as is?
  A town's set dressing names effects (`integra_settlement::dressing::Emit::effect`), never a closed
  list of one game's ambience.
- **Readable alone.** Engine code and engine docs make sense without `games/`: a comment or a doc
  may name Shinobi Society as an example where that helps, but never cites a game's file, leans
  on a game's doc or describes a game's concept as the engine's. An engine test reads what its own
  crate holds, never a game's data; checking a game's data is the game's tests' job.
- **Tested on a toy.** An engine test plays the toy game (`crates/toy`, `integra-toy`: the smallest
  complete game, every trait a driver asks implemented as simply as it can be, with a data
  directory of its own) or a game made for the one mechanism it tests; never a game under
  `games/`, which no `crates/*/Cargo.toml` names in any section. What a game itself does is its
  own tests' job.
- **Game first, then lift.** When unsure whether something is generic, write it in the game crate
  and move it down into the engine once a second use, or a clearly generic shape, appears.
- **The contract holds.** Every new capability keeps the invariants above, determinism first.

## The topics

Each topic lives in its own file under [docs/architecture/](docs/architecture/): a new engine
feature gets a new file there (and a line below), not a paragraph in a shared one. Read the one your change touches.

The simulation and its server:

- [mechanisms.md](docs/architecture/mechanisms.md): a mechanism switched off per level or at run time, or compiled out behind a Cargo feature
- [partition.md](docs/architecture/partition.md): `Partition<G>`, world plus schedule, the unit every setting operates on
- [server-tick.md](docs/architecture/server-tick.md): one 60 Hz tick on the server: inputs, stepping, views, replication, worker threads, keyed definitions, the closure and the presentation closure
- [identities.md](docs/architecture/identities.md): who an actor is, as data; routing sign-ins; moving actors between partitions
- [asks.md](docs/architecture/asks.md): what a player asks of the rules once: typed, carried out exactly once, predicted and answered (`integra_kernel::ask`)
- [messages-and-time.md](docs/architecture/messages-and-time.md): messages between partitions (the outbox, `integra_kernel::mail`), and the time the driver says it is
- [fleet.md](docs/architecture/fleet.md): many servers: node and control roles, leases, placement, peers (`integra_cluster`, `integra_control`)
- [trust.md](docs/architecture/trust.md): the server as the only authority; what it checks of every client command
- [operator-tools.md](docs/architecture/operator-tools.md): the typed tools a game lists for developers and agents (`Game::tools`)
- [durable-partitions.md](docs/architecture/durable-partitions.md): partitions kept in object storage under a lease epoch (`integra_host::Store`)
- [time.md](docs/architecture/time.md): turning a world back to an earlier moment, and a map's own time standing still
- [weather.md](docs/architecture/weather.md): a weather over a whole map's sky as world state
- [recordings.md](docs/architecture/recordings.md): a recording's files, and replays and forks from them
- [notes.md](docs/architecture/notes.md): why an entity did what it did, said by the rule that decided, heard only when a tool replays the moment (`integra why`)
- [screenings.md](docs/architecture/screenings.md): episodes worth watching, watched live or replayed instead of one's own world

The client and the network:

- [prediction.md](docs/architecture/prediction.md): client prediction and reconciliation, corrections, aiming, and what is drawn on which clock
- [network-telemetry.md](docs/architecture/network-telemetry.md): every millisecond and byte given a named cause; what each rule costs
- [analytics.md](docs/architecture/analytics.md): player analytics written beside the play, never in its way: the server's events, the rules' facts and a page's (`crates/analytics`)
- [client-records.md](docs/architecture/client-records.md): the flight log and journal that show what the player saw
- [loading.md](docs/architecture/loading.md): loading in stages, what the world drawn needs and how soon, memory budgets, work off the page's thread

Content as data:

- [terrain.md](docs/architecture/terrain.md): terrain recipes generated into heightfields, water, zones and props (`crates/terrain`)
- [settlements.md](docs/architecture/settlements.md): towns planned on generated land, built in a game's style (`crates/settlement`)
- [setpieces.md](docs/architecture/setpieces.md): small places composed along a road on generated land, each where the land gives it a reason (`crates/setpieces`)
- [surfaces.md](docs/architecture/surfaces.md): one vocabulary of surface patterns and one standard they are drawn to (`crates/surface`)
- [solids.md](docs/architecture/solids.md): hulls, boxes cut by planes, drawn exactly as they collide, and bodies made of parts
- [rigid-bodies.md](docs/architecture/rigid-bodies.md): solids that fall, tip over, stack and sleep (`integra_physics::rigid`)
- [navigation.md](docs/architecture/navigation.md): where agents can go, routes, flow fields and lines of sight
- [props.md](docs/architecture/props.md): plants and rocks generated as meshes at four levels of detail (`crates/props`)
- [detail-meshes.md](docs/architecture/detail-meshes.md): secondary forms and kits generated for clients and tools (`crates/detail`)
- [reactions.md](docs/architecture/reactions.md): surfaces, clouds and statuses reacting by one table of rules (`integra-reactions`)
- [crafts.md](docs/architecture/crafts.md): man-made things as recipes: shapes and layered surfaces by expression, traced and baked into a model (`crates/craft`)
- [models.md](docs/architecture/models.md): model recipes baked into skinned meshes, cloth, poses and animation (`crates/model`)
- [ui.md](docs/architecture/ui.md): UI documents laid out, animated and painted, labels pinned over the world, notices told one at a time, what steps aside while attention is elsewhere, numbers written as figures (`crates/ui`)
- [effects.md](docs/architecture/effects.md): visual effects as data files played by `integra_vfx`

Presentation:

- [rendering-tiers.md](docs/architecture/rendering-tiers.md): the renderer's tiers decided from the GPU, and what each draws
- [tags.md](docs/architecture/tags.md): what a frame shows as data: which tagged model or guide each pixel shows, and the world and the UI apart, for headless replays and captures
- [marks.md](docs/architecture/marks.md): marks on the ground that say where harm lands and how soon: strokes lit by the scene, merged per attack and held under a budget (`crates/render`)
- [trails.md](docs/architecture/trails.md): what a blade leaves in the air it cuts, drawn from the blade's two ends each frame and a small spec (`crates/render`)
- [duel-camera.md](docs/architecture/duel-camera.md): a camera that composes two bodies in one picture while they fight (`integra_camera::duel`)
- [review.md](docs/architecture/review.md): the faults of a scene that was played and drawn, named, timed and compared with an earlier one (`crates/review`)
- [atmosphere.md](docs/architecture/atmosphere.md): outdoor light derived from the sun, the moon and a physical atmosphere
- [sound.md](docs/architecture/sound.md): the audio director, the mixer and the browser's audio thread
- [feel.md](docs/architecture/feel.md): camera trauma, kicks, reactions, a blow's light where it lands and one budget for what the whole screen shows (`integra-feel`)

Holding the line:

- [performance-guards.md](docs/architecture/performance-guards.md): the arenas against Bevy, three.js and PlayCanvas, guards and budgets
- [faults.md](docs/architecture/faults.md): planted faults, one line each, switched on at run time, that some test must catch (`scripts/faults.py`)
- [lit-arena.md](docs/architecture/lit-arena.md): one lit town drawn by integra, Bevy, Godot and Unreal, and what could not be matched
- [not-yet.md](docs/architecture/not-yet.md): what the engine deliberately leaves out for now
