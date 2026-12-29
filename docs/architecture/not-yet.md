# Deliberately not here yet

What the engine leaves out on purpose for now, and what each would take.

- **Transport:** WebSocket, and WebTransport where the browser has it and the server offers it
  (`GET /webtransport`; `crates/server/src/net/webtransport.rs`, the page's
  `crates/web/src/net/webtransport.rs`); the page falls back to the WebSocket otherwise, or when
  WebTransport fails to open. Over WebTransport, messages and content
  go in order on one stream; each state travels on its own, as a datagram or a stream that is reset
  once a newer state is written, so a lost packet delays only its own state (on a simulated link
  a lost datagram is lost, a lost packet in a state's stream delays only that state, by a QUIC
  probe timeout); commands go as datagrams, each with those before it the server has not
  acknowledged (up to `INPUT_REDUNDANCY` and `MAX_CLIENT_DATAGRAM` bytes). Still to
  do: no QUIC for native clients beyond `integra netcheck --webtransport`, and a redirect to
  another node uses the WebSocket unless that node serves the page's origin.
- **Bandwidth:** a state goes as how its fields differ from a baseline the client holds (the last
  state sent over a WebSocket, or the newest one it acknowledged over WebTransport,
  `Baseline::Acknowledged`, kept until a newer one still among the last `BASELINES` is
  acknowledged, so late acknowledgements cost bigger deltas, never whole states), entropy coded with
  contexts that learn (*One tick on the server*). Two thirds of what is left is the low bits of
  floats, which nothing lossless takes away. Measured on the game's states and left out: the
  first bits below a number's leading one coded too (1 to 2%), two speeds of learning, a prediction
  of each word from the two states before (12% in the village, 7% in a fight, for a second baseline
  at both ends), a dictionary trained for zstd (half again as large as the fields coded), XOR with
  the baseline and byte planes under LZ4 (larger than plain LZ4). Acknowledged baselines cost about
  twice the bytes of in-order ones on a lossy link. Shinobi Society's bandwidth bench and
  `integra netcheck --webtransport` measure both. AOI changes and lossy quantization still need
  explicit visibility and prediction policies: a client replays its own shinobi from the state's
  exact bits.
- **Smarter hiding:** views hide what is out of sight and redact players out of sight to their
  components registered `View::Always`, and what is only to be shown is a signal that spawns
  nothing ([*The one contract*](../../ARCHITECTURE.md#the-one-contract)), but entity ids and `next_sequence` still show that *something*
  else was spawned, and players reappear only once in view (no fog-of-war memory). No component is
  sent only to its owner's side yet (a policy of its own would carry that). Stealth mechanics
  (shadows, crouching, smoke) belong in `visibility::can_see`.
- **Schema changes:** snapshots, documents, stored worlds and recordings require the exact
  current schema. Component layout or meaning changes require a version bump and fresh state.
  There is no conversion path for earlier schemas.
- **Hot-swappable rules:** rules are native Rust. Next: rules as deterministic WASM modules, so an
  agent can rebuild and swap them into a running or forked partition in seconds.
- **Many partitions:** a fleet of nodes hosts them, each node stepping its own side by side on
  worker threads (one nobody is in waits), with explicit handoffs (`departures`, `Moved`)
  collected between ticks; instances are built on demand and let go, and a handoff to another
  node is the same `Join` with `arrival` at the far end, the client told `Redirect` (*A fleet of
  servers*); a place moves between regions, to where its people play from, when nobody is in
  it. Still one thread per partition and one node per partition: next is moving a place while
  players are in it (today they are signed out, or the move waits for a calm moment), and
  interest management inside one (a world is stepped and viewed whole, so a partition's size is
  bounded by what one thread steps in a tick).
- **Sparse queries:** a component that comes late is appended and put in order of id when the step
  ends, not at once ([*One tick on the server*](server-tick.md)). Where the rows of a join meet is
  found from the columns' bitmaps, a word of 64 ids at a time; the Rust keeps what it found until
  the rows of either column are others (0.8 ns a pair against 1.0 finding them each time), Blood finds
  them each time. Dense overlaps still zip slices. Bevy's archetype tables
  can stream sparse read joins without gathers; native read reductions are near parity rather
  than a universal performance lead. `ecs.read_join_*`, `ecs.mutate_join_sparse_10k`,
  `ecs.lookup_irregular_*` and `ecs.attach_status_*` cover the cases.
- **Parallelism:** systems run serially within a world. A parallel scheduler must stay
  observationally identical to the serial order. Hosted partitions step side by side, and their
  clients' views are built over cores, every partition's at once and the work inside one split
  as well (`integra_host::Views`, [*One tick on the server*](server-tick.md)), but within the tick: views are not
  yet built while the next tick steps, which would need each world copied first.
- **Loading off the main thread:** looks, maps, backdrops and all of the town's dressing are made
  on workers ([*Loading*](loading.md)); the page installs a map a worker made whole and dresses nothing. What is
  left on the page's thread is putting what comes together: decoding the map handed over (its
  town's indexes derived again) and meshing the ground's chunks from the look a worker worked
  out, then uploading. Next: hand over the ground's chunks
  meshed, and the town's derived indexes with the map, if either shows in a load's record.
- **What the presentation closure leaves out:** the sound theme files (120 kB of the main
  part's JSON: what the client fires itself and what definitions share) are still read whole at
  boot. What a resource names is soon wherever its things are, and the roots ask soon for every
  kind the map in view may hold: a territory's wanderers come round a player unannounced, and
  where residents', guardians' and secrets' beasts wake is the director's and never sent, so all
  the kinds a territory holds (some 27 MB of bodies and sounds) are soon there; only its den-only
  kinds (some 2.3 MB) could wait, and only if a client were told where the dens are. Looks keep
  their own budget, outside the graph (they are had by what is on screen and let go by it
  already). What code a build holds is not loaded by need: one WebAssembly module, the same rules
  as the server's (a client built without a mechanism has another schema and is refused), and a
  mechanism nobody uses costs no time (`Guard`), only its download, once per build.
- **ASTC made on arrival, on a phone:** a client compresses the RGBA8 maps it is sent in the block format
  its GPU takes, a phone's ASTC as a desktop's BC7 (`integra_model::encode`, [*Loading*](loading.md)). The
  blocks are proven against Arm's decoder and Mesa's; how long a real phone's worker takes over them has
  not been measured.
- **Native client:** the renderer already builds natively and picks its tier from the adapter; it
  needs a winit shell beside a game's browser client (the frame logic of Shinobi Society's client
  lifted out of the browser shell first), then the `Ultra` tier ([*Rendering tiers*](rendering-tiers.md)).
- **Interactive UI:** documents are display-only (a HUD). Menus, chat and inventories need hit
  testing, focus and text input; a text wraps only at a fixed width (`wrap` with a `style.width`
  in reference pixels), not at whatever width its box is laid out to. OpenType shaping, combining marks,
  ligatures and bidirectional layout use Parley with reusable contexts; positioned glyphs retain
  horizontal and vertical offsets. Until native UI supports interaction, a browser client's chat panel is page DOM (Shinobi Society's is), like the sign-in form.
- **Settlements:** buildings turn by quarter turns only; round things are polygons (32 sides
  for the council drum, 16 for tanks and crowns, 8 for barrels and wells), shaded round; a
  window is a hole only through a game's interaction; the watchtower's deck and the roofs are
  reached only by climbing; there is no city wall yet, and life is anchors only: the people and
  animals that will walk the road graph between them are not simulated.
- **Terrain:** generated whole at start-up (no streaming, no level of detail), no rivers carved
  into the ground. The generated land is a heightfield; overhangs, caves and tunnels exist only
  as matter (dug, filled or stamped by a level), down to bedrock `depth` metres under the
  generated surface (10 by default; the ruins keep 3). The map's own lakes and streams keep their
  level: a game may fill a hole dug beside one from it (Shinobi Society's does, and lets a small lake
  run out), but earth thrown across a stream holds nothing back, and water never enters a tunnel. Structures
  fall straight down and never tip over (matter cut loose does: [*Rigid bodies*](rigid-bodies.md)).
  Walkers steered by a game's rules find their way over the floors the navigation reads of matter
  within `world::navigation`'s depth of the top of the ground or of the land it was built
  on (a pit's floor, a tunnel under a rim, a passage under an arch), not through tunnels deeper
  than that.
