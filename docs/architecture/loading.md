# Loading

How a visit meets the game in stages, and how the client loads only what the world drawn needs, as soon as it needs it.

A visit meets the game in stages: the page, signing in, choosing or making a character (an account
the server answers `Characters`), choosing a place to live (a character it answers `PlaceNeeded`),
playing. The client loads nothing because it is next on a list,
only by how soon it will be seen (`crates/web/src/loading.rs`, `Need`):

```text
Now     on screen, or waited for       fetched, decoded and uploaded before anything else
Soon    what the next stage shows      fetched, decoded and uploaded in the background, after Now
Later   may be needed in this visit    fetched into the browser's cache only: one at a time, at low
                                       priority, while nothing sooner waits, the bytes not kept
                                       (`integra_data::warmed`); never on Save-Data
```

- **Workers, a build cache and streaming: the engine's** (`integra_web::pool`, `cache`,
  `stream`). Every piece of work done off the page's thread goes through one kind of pool: workers
  that run the page's own client (the page hands each the compiled module and the JS it loaded,
  `<html data-client-js>`, and the data parts it installed, so the two never differ), all on one
  module-worker script the engine makes a blob of (`pool.js`: no worker file of the game's), each
  doing the kinds of work the client registers at start (`pool::register`: in Shinobi Society
  `look`, `bake`, `build`). A pool is sized by one bounds function (`pool::Bounds::size`: half the cores, a share
  of the device's memory per worker, at least one), starts workers only for work none running is
  free to take (or one kept warm), lets them go once idle a while, hands the next job by priority
  (moved while it waits, as the camera moves; cancelled when nothing wants it; one running is
  dropped when it ends), bounds what may start by the caller's room (answers not taken hold their
  slots), sends a job that builds on a worker's kept state to a worker holding it, and survives
  crashes (a worker that dies is started again and its job tried once more; three in a row and the
  pool gives up and the page does the work). What a page builds again and again goes through the
  cache (`cache::Builds`): an answer is named by its content key (the build's identity, its
  WebAssembly's hashed name and its data's parts, and the question) and had from the nearest of the
  page's memory (an LRU), its store (IndexedDB), the server's builder and the workers, the same
  question asked under several keys built once; a lookup in the store holds a build back from the
  workers only for its recipe's patience, the first answer wins. Squares and chunks round the
  camera go through a streamer (`stream::Streamer`): asked within a load radius and let go past a
  larger drop radius, the nearest first and moved as the camera moves, a few out per worker and a
  few installed a frame; one whose answer changed is asked again and held as it was until it comes
  (`Streamer::renew_where`). Whether an answer is had is tapped where it is taken (the `build` and
  `bake` taps), so a replay takes each where the browser did.
- **Off the page's thread.** A look's costly part (decoding its asset and its maps, growing its
  strands: `assets::unpack`; block-compressed maps arrive with their mip chains, and RGBA8 ones are
  compressed there where the GPU takes blocks, else get their chains on the GPU at upload) runs on the model workers (`assets::looks`, the
  `look` kind of work: the worker fetches the look's file itself, so its bytes never cross the
  page). A worker posts the parts back as transferables; the page copies them in and uploads them
  (tens of milliseconds, inside the frame budget). Workers idle for 8 s are let go, giving back
  their memory. Where workers cannot be had, the page unpacks looks itself, as it once did. Models
  baked from recipes at runtime rather than packed offline go the same way (in Shinobi Society the
  `bake` kind of work on the same pool): a worker bakes each and hands back its mesh and maps as
  plain buffers (`integra_model::asset::Decoded::of`), so the page only uploads them. So do the
  maps and their backdrops, on the workers that build the town (the `build` kind of work): a
  backdrop is handed back whole (`integra_terrain::backdrop::BareGenerated`: its land without the
  recipe the page already has), and so is a map, but for its town's presentation hooks, which are
  closures nothing carries (its land, props, sites, reach and town, without the recipes the page
  already has). One worker makes the map and hands back where it started (the land of the
  attempt kept, as shaped), which every worker finishes the very same map from for the town's
  jobs, hooks and all; another finishes it so and hands it back whole with how its ground looks
  (colours, materials and sky sample by sample, shaded under its props' crowns:
  `integra_matter::mesh::GroundLook`) and its lakes. The page installs that map (nothing of it made
  there) and only meshes the ground's chunks and uploads (its cover and details grow by the same
  look); only where that job failed does it finish the map from its start itself. A map installed
  so cannot be dressed (`Settlement::dressable`), and the page never dresses: every chunk, every
  building on its own as it stands (its damage shown once a worker dressed and lit it so) and
  every repair's rising pieces are dressed on the workers, which hold the map with its hooks. A
  world whose map is still coming is not run (its rules would make
  the map on the spot) and the veil stays up; one made ready ahead (at the sign-in form, the
  creator's pick) is asked of the worker in a quiet moment and its scene built once it is back. The map's
  plants and rocks (integra-props recipes, each variant at each level of detail) and its
  integra-model props are built there too (handed back as plain meshes), a few out at once, and kept in the page's store like the town's
  jobs: the page only uploads them. A headless client makes all of these when it asks;
  replaying a browser's journal, it hands them over where the browser's workers did (the `build`
  tap).
- **Built ahead on the server.** What the map alone decides is built once for everyone, before
  any page asks: a place's map start and its map made whole with its scene's ground, its
  backdrop, and every chunk of its town dressed and lit as planned (a chunk nothing within its
  lamps' reach of which is world state is the map's own job, byte for byte on every page, however
  lived-in the town; its probes' lamps gathered on the worker). A game's builder (in Shinobi
  Society its own process beside the server) takes the server's client, data and places as a
  browser does, runs the client's build jobs natively and writes each answer under the very key
  the page's store names it by, the build's identity (its WebAssembly's content-hashed file name
  and its data parts) and the job, with each place's list of them last; the server
  only serves the folder (`integra-server --built`, `/built/<build>/<key>`, kept for good). A page
  asks for a world's list with its first job, then looks each job up in its store, then on the
  server (a job listed there is fetched, never built), then has a worker build it
  (the cache's layers, above). The server stays rules only.
- **What each load cost.** Every load (the veil up for a world entered, a journey, the creator)
  is summed up once as it lifts (`integra_web::loads`): when each thing it waited for came, the
  page's own thread by owner, each kind of build by where it came from (a worker, the store, the
  server's builder, the page) and the page's stalls. The flight log and the page's analytics
  both get it (`load`, [*Player analytics*](analytics.md)), so a game's analytics can show the loads
  by kind.
- **Texture tiers.** `integra model pack` writes every look once per texture tier (its maps at
  most `pack::TIERS` texels on a side, 512 to 4096: the full maps' own mip levels,
  `integra_model::tiers`) and format: RGBA8 (JPEG/PNG on the wire, the GPU makes the chains), BC7 (BC5
  for the normals) and ASTC 4×4 (whole chains, a quarter of RGBA8's memory or less), each its own content-hashed
  asset in the manifest's `variants`. The client takes the best block format its renderer takes
  (`Renderer::compressed_formats`), else RGBA8. A model fetched whole at one tier (a monster, a
  colossus: `assets::Want::of`) comes at the largest at most the graphics' texture size and what
  the look budget holds a few of (`loading::look_tier`); the renderer drops the levels over the
  texture size at upload.
- **Small on the wire and on the GPU.** Blocks are a quarter of RGBA8 on the GPU and in what the
  renderer keeps for a lost device, but up to eight times its JPEG and PNG to download (a prop's 512
  texels most of all, a skinned monster's least). So a library of many small models is packed in
  RGBA8 alone (`integra model pack --as-written`, `assets::Want::uncompressed`), and on a connection
  that saves data every look comes so (`Want::lean`); the worker that unpacks one compresses its maps in
  the block format the renderer takes (`Want::made`, `integra_model::encode`), so a phone's GPU holds
  blocks as a desktop's does and gets the same tiers. Colour and occlusion-roughness-metalness go as one line
  through each block (BC7's mode 6; ASTC of one part), a normal's x and y each on its own (BC5; ASTC's two
  planes, or one line where that is nearer). That is 0.2 s of a worker for three maps of 1024 texels in
  either format (a desktop's core, native; twice that as WebAssembly) and four times it for 2048. Of real
  props' maps it leaves colour 2 to 3 dB behind the native encoders and the rest 3, normals as BC5 has them
  or, in ASTC, a quarter of a degree further off.
- **Looks sharpened by need.** A character's look comes at its smallest tier, its **tail**, held
  for as long as the look is (a figure's 268 to 328 texels, a hair's 512: a third of a megabyte to
  half of one in BC7), so a crowd costs a crowd of tails. Its finer tiers are held by need, within
  a budget of their own above the tails (`loading::sharpness_budget`: 32 MB per GB of the device's
  memory, 64 MB to 256 MB; the game's `data/characters/sharpness.json` tunes it all), by the books
  of `loading::Sharpness`: a look needs the tier at which a texel of its maps covers a pixel
  (within a quarter of a level) where its nearest wearer is seen largest, from the pixels a
  metre of it covers on screen (`Renderer::model_maps`, counted as each drawn model is culled) over
  how finely it wears its maps (`integra_model::tiers::uv_per_metre`, measured once as it loads),
  foreseen half a second ahead from how fast that grows (walking up to someone, the next tier is
  there when it is wanted). What the budget cannot hold goes to the looks that would miss it most;
  a look gives a tier up only to one needing half a level more, and only once it needs half a
  level less and has held it two seconds, so a crowd milling about changes nothing; changes begin
  four a second at most, the bytes of a tier counted from when its change begins to when the one
  it leaves is gone, so what is held never passes the budget. A finer tier is fetched (its file,
  only its maps unpacked, on a worker of their own kind, behind the looks) and put on the GPU one a
  loading step (`sharpness`); a coarser one is fetched again (from the browser's cache: nothing
  of a look's maps is kept on the CPU). WebGL2 cannot copy compressed textures, so every change
  is a new texture from the CPU's bytes. Nothing is seen to change: a model's draws never sample a
  level finer than its `shown`, its whole levels left out of the views they bind (no filtering
  samples what a view leaves out) and the fraction left by `surface_footprint` in `model.wgsl`
  (the sampling footprint widened along its narrow axis, so anisotropic filtering holds it too
  where the GPU keeps to the footprint it is given, which Mesa's software GL does not; after the
  temporal upscaler's bias). It follows the tier's arrival: new maps start at the level the old
  ones showed and fade in their finer levels at four a second; old ones are faded out to the
  coarser maps' top before they are swapped (`Renderer::set_model_maps`, `fade_model_maps`). A
  lost context makes every look ready again at its tail. A thrifty connection sharpens to
  `loading::THRIFTY_TIER` at most.
- **A memory budget.** A look takes tens of megabytes on the GPU (its mesh, strands and decal
  atlas, and its tail's maps: the manifest's `gpu` per variant), so not every look can be ready:
  what is drawn always is, and besides it the client keeps looks made ready ahead of need within
  a budget (`loading::look_budget`: 64 MB per GB of the device's memory, 192 MB to 512 MB; a look
  not ready yet counts as the largest made so far, so one asked for still fits once it arrives),
  releasing the least recently drawn when over it. Looks keep nothing on the CPU the GPU already
  has (no textures, no decal atlas); a lost GPU context makes them ready again.
- **The veil.** The page paints a loading screen with the first bytes, no script needed; its boot
  script streams the WebAssembly in (compiled as it arrives) and moves the bar with the bytes.
  The client lifts it only onto a screen ready whole: the sign-in form, the creator wearing the
  look picked, or a world with its first state, its map and every model and look in view ready,
  drawn behind the veil for a few frames first (after a timeout, with stand-ins), never one the
  rules are sending you out of; it puts it up again whenever the world on show is not yet the one
  you are in (entering, travelling to another place) instead of drawing what lies between. Its
  bar follows the work left. Everything on it moves by transform and opacity, so the browser's
  compositor keeps it moving while the page's thread loads behind it. Work that blocks the page
  waits a frame after the veil changes, so what it says is painted first; when the client cannot
  go on, it says why and offers to try again.
- **Shinobi Society's stages.** As the page opens, what comes next is guessed: a page that has
  played before kept what its last session was seated in and wore, so that look, map and
  surroundings and the world's passes are made ready while it signs in; any other page is a
  newcomer's, played at once on a provisional account the server dresses and seats, so only the
  world's passes are made ready while its account is made. In the creator: the look shown now;
  the looks one pick away from it soon (its body's other presets, the other
  body as last shown, the same preset in the other styles, then the rest by likelihood, as many
  as the budget allows), so the next pick shows at once (until it is ready, the look shown before
  holds, and the page says it is preparing only after 0.4 s). Choosing a village: once the village picked to join has settled for a moment, the map of
  the village you will enter (made from the valley and seed its listing in `/partitions`
  gives, so it is known before the world is sent) is generated and its props built,
  and becomes the drawn map on arrival. In the world: your look now, those on screen soon, and
  the rest warmed only if the graphics profile asks (a byte cap, none when absent), yours and your village's first, and never on a
  connection that asks to save data or is slow (`loading::look_warming`).
- **Data apart from code.** The game's data files (the rules' tables, the characters' text data,
  kits, the UI's documents, icons and fonts, prop meshes, the beasts' recipes) are compiled into
  nothing: they are read when the program runs (`crates/data`, `integra_data`), so editing one
  rebuilds nothing. A game's definitions of one kind, one file each (`<dir>/<key>.json`, named by
  the `DefId` of its key), are an `integra_data::Catalog`: its index from the pack's, each file
  read and parsed when first asked for (`Catalog::want` anywhere, fetching it in a browser;
  `Catalog::get` natively only). The data directory's `pack.json` names what is read, in parts, each a list of
  rules (a directory, its extensions, and what to leave out: `except`, where an entry ending in
  `/` leaves out a whole directory); a file belongs to the first part by name whose rule takes it
  (`Spec::part_of`: `lazy` before `main`). Natively it is indexed (each file's size and content
  hash) and each file read from disk when first read and kept (`Pack::file`), or read and not kept
  (`Pack::load`): the server from `--data` (before any world exists), tools and tests from the
  game's own directory, so a process holds only what it read (`Pack::held_paths`, what a test of
  a process's reads looks at). The server serves each part at `/data/<part>.idata`, encoded and
  compressed once at start, with its fingerprint for an ETag; the page's boot script fetches the main part
  beside the module (and the others the build reads, `data_parts`: `meshes`, the characters'
  meshes and the props' and monsters' model recipes, only in a build that bakes models itself;
  every other build is sent its models baked) and installs them before the client starts (workers
  install the same), so a page plays by the very files its server does. The `lazy` part (the
  game's definition files, one per skill, prop kind, monster kind, scroll and level, the icons, the
  effect files, and a skill's or a monster kind's own sounds) is never sent whole: the main part
  lists each of its files by stamp and a page fetches one when something asks for it (`integra_data::request`, `/data/files/<path>.<hash>.<ext>`, immutable),
  so what a player downloads grows with what their world holds, not with the game's content.
  A client names the main part's fingerprint in
  its `Hello`, and a server playing by other data refuses it (reload the page); a recording
  keeps it, and is replayed only under the same data.
- **What a world names, by the graph.** What the client loads because of what the world drawn holds
  (a prop kind's model, a skill's shot model, moves, sounds, effects and their layers, a monster
  kind's body, an emote's clips, an icon) is decided in one place, the presentation closure
  ([*The presentation closure*](server-tick.md), over the edges a game names): soon
  for what an entity within the view distance's full-detail reach of the camera names, later for
  what one further off does (a data file only into the browser's cache, a model or a sound not
  until it comes within reach), now for your own kit (the veil waits for it), soon for what the
  map in view and the next map can spawn. A file of the data that names more once it is had (an
  effect's file the effects it uses and its layers, a definition's file of sounds its events:
  the game's `further`) is followed through as soon as it comes, what it names at its need. One step a
  frame (when `Curator::due`: a file arrived among the times) hands each asset
  asked for to the feature that loads it and each let go back to it: models leave the GPU
  (`Renderer::release_model`), effects the library, effects' layers their
  slots (`Renderer::release_vfx_layer`), files of sounds the bank (`integra_audio::Bank::remove`),
  sounds the mixer (`integra_audio::Audio::unload`); moves, clips and icons, a megabyte and a half
  all told, are kept. Draw-time asks (`Now`, what is on screen) stay with the features that draw.
  Looks keep their own budget (*A memory budget*), a map its streamer.
- **Sounds on demand.** The recordings are not in the module either: `integra sound pack`
  encodes them losslessly to FLAC under `assets/sounds/` with a manifest; the client fetches the
  manifest once gameplay is prepared (the preview plays only a recipe) and makes its bank of the
  theme files of the data's main part (in Shinobi Society what the client fires itself and what
  every skill or beast shares). A skill's or a monster kind's own sounds are a file of the lazy
  part, named by the definition and fetched as the graph names it, added to the bank as it comes and taken out as it
  goes (`integra_audio::Bank::add`, `remove`, ids kept, so the mixer goes on as it was). Where an
  event is follows from its name (`shot.<skill>.…`, `<skill>.inhale`, `monster.….<kind>`), so the client knows which file holds one before it has the file: one whose
  file has not come is silent rather than a plainer one standing in, and one whose file the graph
  never asked for is a miss. Per owner, not per event (some 450 files, each a request and an entry
  in the main part's index, and a sound two events share in two of them) and not by an index in the
  main part (a second declaration of every event, kept in step by hand): 31 files of 0.1 to 11 kB,
  their names the whole index. A recording is fetched when the graph names an event that plays it
  (above), and decoded in slices of the loading budget. With sound off, nothing is fetched.
- **One frame budget.** Every piece of loading work (a look decoded, the map's next prop built, a
  prop model uploaded) runs from one place in the frame, the most needed first, until the frame's
  share is spent; a longer piece runs alone. So nothing is ever loaded by a module that happens
  to run first. Each feature's share is a step (`integra_web::loading::Step`: its name, the steps
  it comes after, how soon it is needed now, one piece of its work), put in order once by the
  kernel's resolver (`integra_kernel::order`, the one that orders a game's systems) and run by
  `loading::Steps`, its work counted by name into the load (`loads`). The share depends on the page (`loading`, *Pace*): most of the frame behind the
  veil, a small one on a screen, and on a screen the player is acting on only what they wait for
  runs (the renderer's startup steps hold too: `integra_render::hold_while`), the rest waiting
  for a quiet moment.
- **Cached for good.** The server sends content-hashed files (`<name>.<16 hex>.<ext>`: the model
  assets, the JavaScript glue and WebAssembly) as immutable for a year, so unchanged bytes are
  reused without a request. `scripts/web/prepare-web.py` hashes each client file independently,
  has what is served precompressed with gzip and brotli (`integra-assets
  web precompress`: densely for what ships, `--quick` for the dev client, built again after every
  edit; never the build's unhashed outputs, which no page loads) and publishes `pkg/client.js`
  last: a tiny entry point naming the matching glue and WASM. Identical builds
  preserve its contents and validators; the hashed files the previous entry point named remain
  for pages already loading, and older ones are removed. The page, its scripts,
  the entry point, the model manifest and the data's parts revalidate on every load (ETag/Last-Modified, empty 304
  responses when unchanged). The server varies static responses by Accept-Encoding and
  serves brotli sidecars where accepted, else gzip ones, with identity fallback. API and WebSocket traffic use
  their own routes. The loading bar counts decoded bytes from either network or cache, so
  it says “Loading”. WASM remains one module: changing it fetches that module, while the
  independent models, sounds, data and unchanged glue remain cached.
  The progress reader observes a clone of the fetched response; `instantiateStreaming` gets
  the original response, preserving its URL and native compilation-cache metadata.
- **Engine and game.** The mechanism (needs, the warm queue, the workers, the build cache, the
  streamer, the memory budget, the frame budget, the veil, the cache policy) names no game concept.
  Needs, pace, the look budget and the veil are the engine's (`integra_web::loading`), so is the
  presentation closure (`integra_web::assets`: the game keeps only its edges and its kinds of
  asset), and so are the workers, the build cache and the streamer (`integra_web::pool`, `cache`,
  `stream`): the game keeps only its kinds of work (what a job is, how it is built, decoded and
  installed). Still in Shinobi Society's client are the warm queue, the frame budget and the
  headless veil, until the native client needs them too ([*Native client*](not-yet.md)), when they
  move down with the frame logic. What belongs to which stage is the game's, decided next to it,
  and held by tests where the rules are involved (the map a page makes ahead is the map of the
  world the server builds).
