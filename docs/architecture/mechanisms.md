# Mechanisms: switched off, compiled out

How a game mechanism is switched off per level or at run time, or compiled out behind a Cargo feature, and what keeps that cheap.

A game grows by experiment, so a mechanism has to be as easy to take away as to add. A
*mechanism* (in Shinobi Society: the weather, monsters, sentries, diggable matter) is a system or a few in the schedule, the state they keep and the
few entry points that create it. Each can be:

- **Switched off per level** (`"off": ["weather", "matter"]` in its file) or at run time (the
  `mechanisms` operator tool). The schedule asks before each of its systems (a resource lookup),
  its entry points create nothing (a skill calls no weather, a thrown blade trails no thread, a
  level places no monster), what it left in the world is cleared, and every question other rules
  ask it gets the neutral answer (a clear sky's sight and wind). The switches are world state
  (a resource of the game's), so clients predict with them; a world without the resource has
  everything on, and a stored world takes its level's switches when it loads.
- **Compiled out**, behind a Cargo feature of the game crate (Shinobi Society's pilot: `weather`).
  Its rules, its data (embedded only with the feature) and its components leave the build; the schema then differs, so a client built without it is refused by a server
  built with it. The workspace's dependency on the game crate names the features every
  member gets, so a server and its clients always agree; taking one out is one line there and one in the
  game's `default`.

What keeps this true as the game grows:

- **One seam per mechanism.** The rest of the game and the client reach a mechanism only through
  its module's functions (for the weather: `call`, `sight`, `winds`, `carry`, `current`, …), each
  with the neutral answer while it is off; only the mechanism touches its components.
- **Off costs nothing, and nothing grows silently.** A game's mechanisms bench (Shinobi
  Society's) times every system on every level, asserts that a mechanism switched off costs under
  5 µs a tick, and holds each level's tick and world snapshot to budgets (the snapshot also in
  `cargo test`); `scripts/wasm-size.sh` holds the browser client's weight to one
  ([*Performance guards*](performance-guards.md)).
- **On but unused holds little.** What a mechanism allocates waits for its first use: the
  navigation's tiles for a walker's first route (a process-wide memo), a territory's dens for its
  first explorer, the weather's state for the first call of a weather and its shelter map on the GPU (4 MB,
  1 MB on WebGL2: `crates/render`'s `Renderer::shelter_for`) for the first rain or snow a frame
  draws. Matter's base is made with the map, as every ground query reads through it: about 1 MB
  of a generated map's heights and zones again, and a level's stamps of matter, which are its
  ground (25 MB of bricks on one of Shinobi Society's levels).

A new mechanism that might be taken out again starts this way: its systems listed with the game's
mechanisms, its entry points asking whether it is on, its state cleared as it is switched off.
