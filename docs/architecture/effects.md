# Effects as data

Visual effects as data files (flipbooks, ribbons, meshes, volumes, lights) played by `integra_vfx`, never written as code.

A skill's cast, its shot and its burst, a boss's attack, an aura: each is drawn from an effect
file, as shipped action games draw them (flipbooks baked from fluid simulations, ribbons, shapes
with scrolling noise, volumes of gas, lights), never from code. An agent makes a new one by
composing parts in JSON and looking at its renders and at what the tool measured of them; nothing
is rebuilt.

```text
data/vfx/effects/<name>.json ─ JSON ─ expand: params put in ("$name", "=expr"), `use` layers replaced by the
                                       used effect's layers, fitted to this one's size ─► plain JSON (Effect::flat)
   ─ format: typed, strict (LayerFile: curves, eases, ranges, colours, gradients, role shares)
   ─ resolve: every name to a texture, book, ramp, sprite or shape; degrees to radians ─┐
data/vfx/ramps.json, textures/*.json, debris/*.json ────────────────────────────────────┴─► Library (parse: the first error; parse_all: every error;
                                                                                            add, remove: one effect as its files come and go)
data/vfx/textures/*.png ─ Layers::decode ─ Layers::upload ─► the renderer's VFX library (texture array, books, ramps)

Instance { effect, seed, age, origin, forward, velocity, path, target, scale, intensity, keep, until, ground, body, wind, inputs }
   ─ integra_vfx::play(library, instance, Quality, Output { compact, volumetric, draws_fog, only })
   ─► Output { sprites | emitters + rows, ribbons, meshes, materials, particles, effects, lights, fog, volumes, debris }
   ─► Frame::vfx (+ the frame's particles, effect particles, lights; debris: VfxPieces::batches ─► Frame::meshes)

Library ─ lint (static findings) · measure (Cost) against Budget::of(quality) · bake (CostCurve of Price) · schema (JSON Schema)
```

- **Effects made of effects** (`crates/vfx/src/expand.rs`, `expr.rs`). Before a file is read as
  an effect it is worked out as JSON. Its **params** (`"params": { "count": { "default": 40,
  "about": "..." } }`) are put where it names them: `"$name"` is the param's value whole (a
  number, a name, a colour, a curve), `"=count / 5"` arithmetic over its numbers, the effect's
  own `size` and `duration`, and `pi` (`+ - * / ^`, brackets, `min max clamp mix pow sqrt abs
  floor ceil round sin cos`). A layer that **uses** another effect (`{ "use": "spark-shower",
  "with": { "count": 48 } }`) is replaced by that effect's layers: named `<use>/<layer>`, started
  at the layer's `start`, moved by its `offset`, their roles capped and their quality gates
  narrowed by the `use`'s, and fitted to this effect's `size` (or the `use`'s own `size` in
  metres, or a plain `scale`): laid in `k` times as big, exactly as the used effect played `k`
  times as big, every length of each layer and its places (its `offset`, a ribbon's `to`) with it.
  The `use`'s `roles` says what layers of the used effect are for here
  (`{ "sparks": "gameplay" }`): those are set outright, the rest capped. A used effect may use
  others; one made for it is marked `"part": true`. What comes out is a plain effect with nothing
  left to work out, kept as `Effect::flat`: a part is an effect like any other (previewed, linted
  and costed alone), a variant of one is a few lines, and nothing of params or expressions
  reaches a frame.
- **The format** (`format.rs`, strict: a misspelt field or name is an error naming the effect and
  the layer and saying what was meant). An effect is a `duration`, the `size` it is authored at,
  and layers, each a window of its life (its curves over it read once, or with a `period` over
  that many seconds again and again), a role, and one of seven kinds: **sprites** (an emitter: a
  burst, a rate, so many a metre travelled; of flipbook frames or the renderer's procedural
  sprites, a film played over a life from as far in as its texture `opens`, half of a book's sprites
  mirrored and each leaned its own way unless the texture reads `one_way`; moving in closed
  form: velocity, gravity, drag, orbit, attraction, turbulence; size, alpha, colour, glow and
  erosion over each one's life; riding with the origin or left where spawned; held by the effect or living out its life; a procedural sprite may draw a **trail**,
  a ribbon along its own past path), a **ribbon** (along where the origin was, swaying, coiling
  round it, straight to its target, or an **arc**: lightning between two points, below), a
  **mesh** (a parametric shape placed in the effect's frame, a band, tube, sphere or dome as
  `broken` as its layer says: torn open, uneven, its edge wandering inward, by the instance's seed,
  so no front is a circle drawn with a compass; a band is 0.6 broken unless
  told not to be), **debris** (real meshes thrown out: below), a **light**, a **fog** (a body of
  glowing or dark fog where volumetric light is on, its stand-in elsewhere), a **volume** (a ball,
  a column, a cone of breath or a ring of gas marched through per pixel:
  `integra_render::VfxVolume`; its shape, smoke, fire, noise and flow, and its form: `cool`,
  `thin`, `ragged`, `core`). Materials scroll and distort a noise channel through an HDR ramp;
  distortions bend what is behind them instead. Values are written as an author says them: a curve
  is a number, a list, keys or an easing (`curve.rs`); a colour linear RGB, an sRGB hex or a black
  body's temperature with a gain (`"2200K*4"`), over a life a gradient (`color.rs`); every angle
  is in degrees. An emitter spawns at a point, through a sphere, a disc, a ring or a cone, along a
  line, through a **box** (`size`: flat, a floor; thin, a sheet), along the origin's **path** over
  its last `length` seconds (a trail laid at once), or on a body, a sphere's burst at random or
  laid `even`ly (a golden spiral turned by the seed: a firework's stars); a record (below) holds the
  first six at random, so one through a box, along a path or laid evenly, as one on a body, is
  expanded on the CPU.
- **An arc** (`eval.rs`, `arc`) is a whole bolt from two points and a seed: it starts at the layer's
  `offset` and lands on exactly its `to` (or the instance's target). Its channel is broken at its middle and pushed aside, then
  each half likewise, so its kinks come at every size (`wavelength` the broadest, `amplitude` how
  far) and both ends stay where they were put; its forks are its own (`branches`, most of them short, each thinner than what it left; below `High` its kinks are coarser and at most two are drawn, one at `Low`), and it is struck
  `strikes` times, `speed` a second: every stroke runs down the same channel but for its fine kinks, flares in a
  frame and dies away (`stroke`), then a faint afterimage of the last stands for the rest of the
  window (`AFTERIMAGE`). It is drawn as two ribbons: the `core`, white-hot and a twentieth of a
  `width` across, and round it a glow `width` wide that falls off with the square of the
  distance, in the layer's colour, with nothing filled in between; a ribbon is never thinner than
  what a pixel can hold (it dims instead), so a far channel does not break into dashes. It lights the
  scene by itself (`light`: intensity, radius) a little short of where it strikes, with every stroke. It takes no
  material.
- **Inputs** (`crates/vfx/src/inputs.rs`). What a player hands an instance as it plays it, for its
  file to read (`Instance::inputs`, `Inputs`: values by name, at most `MOST_INPUTS`): an effect
  declares each (`"inputs": { "tint": { "default": "#fff" }, "progress": { "default": 0, "range":
  [0, 1] } }`), a number or a colour with its default; one not handed over plays at it. A colour
  input is named where a colour is written (`"$tint"`, `"$tint*3"`: a sprite's `color` over its
  life, a trail's, a ribbon's, a mesh's, a light's: `color::Paint`, resolved to its place among
  the effect's inputs); a number input in an `"=..."` written for a layer's `intensity` or `scale`
  (for a light, a mesh or a volume in place of its curve) or an emitter's `spawn.rate`, kept by
  `expand` with its params put in (`expr::Expr::bind`) and worked out as each instance plays
  (`Formula`, a tree of a few nodes, walked once a layer a frame; a layer driven to nothing is not
  played). A part's inputs are those of the effect using it, named alike. What an effect costs is
  held to its inputs at their dearest (`Inputs::dearest`: each formula at its most over its
  inputs' ranges, what `bake` plays). So one file draws a firework in any shell's colours, dust in
  the colour of what it is shaken off, sparks as thick as a channel is far along.
- **Wind** (`Instance::wind`, `EmitterFile::wind`). The wind where an instance plays, metres a
  second; an emitter's `wind` is the share of it the air its particles are in moves with, and its
  `drag` carries them towards that air. Drag towards air moving at `w` is gravity of `drag * w`
  more (`eval::gravity`), so the closed form, a flipbook record and a simulation all carry it
  exactly, with no field of the record's own; with no drag it is not felt.
- **What soft particles do with light** (`particles.wgsl`, `vfx_draw.wgsl`, `effects.wgsl`).
  Smoke, dust and steam scatter the scene's light: it comes through where they are thin and is lost
  in their folds, so no puff has a dark rim. A lamp in their midst is spread through their depth
  (`soft_lamps`: all of it up to `SOFT_LAMPS_EVEN`, never past `SOFT_LAMPS_MOST`), so a flash
  inside a cloud shows the cloud. A glow hides what is behind it only as it outshines it, so a body
  reads through a flash and a dim one never greys sunlit ground; a spark, thinner than a pixel,
  fills more of it the hotter it is, so sparks are seen by day. Of the air's bend, water and whole
  lenses keep all of theirs; hazes, ribbons and torn fronts saturate softly (`VFX_AIR_BENDS`).
- **Debris** (`crates/vfx/src/debris.rs`, `crates/render/src/vfx_mesh.rs`). Mesh particles: the
  library's scanned pieces of stone and wood (`data/vfx/debris/<name>.json`, each naming a scan GLB,
  1 m across, made by `scripts/assets/scans.py debris`), each thrown on a ballistic arc with drag,
  tumbling, landing on the ground the instance stands on (`Instance::ground`, else the layer's
  own), bouncing with restitution and friction, sliding and rolling to rest, settling onto its base,
  and dying over its last seconds (sinking, shrinking or dissolving): segment by segment in closed
  form (a landing time solved exactly without drag, bracketed and halved with it), so it is as
  stateless as every particle. `Output::debris` is pieces, levels and `MeshInstance`s
  (`integra_render::VfxDebris`); the client and the preview upload each piece's levels and maps
  once (`VfxPieces`) and hand a frame's debris over as transient batches of textured static
  meshes, lit, shadowed and weathered as the scene's own; a hot piece glows through its cracks
  (`MeshInstance::glowing`, the transform's spare w row, `static_mesh.wgsl` `hot_rock`). The coarser
  level is drawn at `low` and `medium`, and roles thin the pieces as they thin particles.
- **Shatter** (`crates/fracture`, `crates/render/src/shatter.rs`, and a pool in the game's
  client). Something broken into pieces of itself rather than of the library's
  debris: a boulder, a prop, a building's piece, a falling mass of earth. Niagara Destruction
  Driver's lesson (one draw per object, each vertex knowing its fragment, nothing per fragment on
  the CPU), without its simulation: every piece's motion is closed form, so the vertex shader
  works it out from the time alone.
  - **Fracture** (`integra-fracture`, on a worker): sites scattered from a seed, gathered round
    where the blow landed (`Sites::scatter`); a hull broken into convex pieces
    (`Fracturer::hull`), or a closed mesh into pieces of its own skin, each closed by the break
    through it cut exactly to the mesh, dents, hollows and overlapping shells and all
    (`Fracturer::mesh`); out comes one mesh ordered by fragment, each fragment's centroid, volume
    and radius (`Fractured`). Microseconds to a few milliseconds a break (the crate's docs).
  - **Drawing** (`integra_render`): a fractured mesh uploaded once (`upload_shattered`,
    `upload_shattered_built` for a building's), each vertex beside its fragment's centroid, size
    and index; each object a `Shattered` in `Vfx::shattered` with its `Launch` (the whole's rest
    transform, the blow's impact, speed, push and reach, the velocity it carried, gravity, the
    floor, a seed, how long it holds whole, its fade, its shadows): seven `vec4`s of instance data,
    the only bytes a frame sends. `shatter_motion.wgsl` throws each piece from its centroid, flies
    it, bounces it once, slides it to rest, tumbles it as fast as it is small, sinks and dissolves
    it, the same as `Launch::pose` in Rust term for term (a GPU test holds them together); world
    patterns (stone's grain, the ground's layers, a building's dressing) are laid out where each
    point was at rest, so they ride on the tumbling piece. Held whole, a point is placed through
    the whole's transform, so pieces meet without a crack. Every pass draws it (scene, prepass,
    cascades, hero shadows), on both tiers, one draw per mesh per pass; it is culled by a sphere
    round everywhere its pieces can be by its age.
  - **The client's pool** (Shinobi Society's, here): breaks at the player's preset
    (a data file of the game's): the most objects at once (2 at `low` to 16 at `max`), fragments one
    may break into (6 to 64) and fragment triangles in flight, whether fragments cast shadows, the
    fade, the farthest a break is drawn, and `fragments(radius, at)`: how many pieces to fracture
    an object into at this preset and distance (0: draw today's debris instead). Over a limit the
    oldest and farthest fade out fast, or the spawn is refused. A frame costs the pool and the
    renderer's culling microseconds at `max`. `integra shatter <recipe>` (or `--model <recipe>
    --half X,Y,Z`, a prop kind's model fitted to its body) renders a break at each preset's count
    over time in software (a contact sheet, what the fracture made and cost); `--bench` times it
    on a GPU instead (timestamp queries, the load against the stage alone in interleaved
    batches). On the GPU a break costs about 10 µs a frame for every thousand fragment
    triangles in flight, shadows included: boulders filling each preset's objects at its
    fragments (an RTX 3080 Laptop, 1080p) cost 0.18, 0.43, 0.94 and 2.1 ms at `low`, `medium`,
    `high` and `max` (14 k, 33 k, 80 k and 202 k triangles, more than the pool lets fly), so the
    pool's triangle budgets hold the worst frame to about 0.05, 0.16, 0.47 and 1.25 ms.
  - **What breaks so** (in Shinobi Society): a boulder of the map (as its edit marks it broken:
    its variant's own rock, at full detail at `high` and `max` and its far level below, fractured
    on the page's workers as it is first damaged) and a prop smashed (its kind's baked model
    fitted to its body, fractured once its model is
    had and one lies within the preset's reach), thrown by the blow seen at it (a strike, a shot,
    an explosion), each fracture kept by thing and count. A structure's piece breaks so too: a file's
    box (`Fracturer::hull` on a worker, its faces in its material's colour, its break darker) and
    a town building's piece (cut out of its building and fractured on a worker beside its
    redress, in its own dressing and light, and spawned in the very frame the building is drawn without it; of
    the pieces a blast breaks at once, only as many as the pool draws, the nearest and largest,
    are fractured). A break whose pieces are not had yet,
    seen late, or refused by the pool keeps the library's debris and the strike's puff. A
    **falling mass** of the ground (a pillar's top whose foot was dug through) falls whole as the ground it was and breaks where it lands:
    its island's voxels travel as a content node (`integra_matter::Lump`), split into the
    preset's cells and meshed with the matter's own surface nets and look on a worker
    (`integra_matter::pieces`: a 2 × 6 × 2 m pillar in 14 pieces in a
    millisecond or two, the largest island the collapse takes out, 24,000 voxels, in about 10
    ms), held whole in the pool while it falls, its columns' hole cut in the frame it shows, and
    released on landing; past the shatter distance, or its pieces late, it falls as metre blocks.
- **On a body** (`crates/vfx/src/body.rs`, `crates/render/src/vfx_body.rs`). An emitter shaped
  `{ "body": "surface" }` or `{ "body": "bones", "bones": [...] }` spawns on the skin of the
  character the instance plays on (`Instance::body`, a `Body`): a point picked by the seed, evenly
  by area over the whole skin or the skin the named bones (and those under them) move, skinned on
  the CPU from the pose the figure was last drawn in (`BodySurface`: up to 6000 of a look's skin
  triangles kept with their corners' rest positions and weights, read before the client drops its
  vertices; `PosedBody` with the instance's skinning transforms and placement). `attached`
  particles follow the body; the rest are left where the body was as they were born (its skin now,
  moved back by the origin's travel since). A client hands an effect its figure; in Shinobi Society a skill's `look.vfx.aura` is played on the caster while its mode lasts. A GPU path
  sampling the compute-skinned vertices would spare the CPU; it is not built: a sample is the
  picked triangle's corners summed bone by bone and placed by each bone's matrix (made once a
  frame a body, `BodySurface::posed`), about 0.14 µs, so twenty auras of some 130 particles each
  take about 0.36 ms a frame (`a_crowd_of_auras_costs_little_a_frame`), and the client spawns on
  the bodies of the nearest twelve effects only (`vfx::MOST_BODIES`).
- **Roles and quality.** Each layer says what it is for: `gameplay` (always drawn whole),
  `identity` (thinned at the lowest qualities), `cosmetic` (halved at medium, gone at the lowest),
  or **shares** of several (`{ "gameplay": 1, "identity": 2, "cosmetic": 6 }`: `Roles`).
  `Quality` is the player's preset (low, medium, high, max). An emitter spawns the shares of the
  roles the quality draws and thins them to what those roles keep, evenly by rank, the rest
  standing in (thicker, brighter), so an effect keeps its look at every quality; a layer drawn
  whole or not at all (a ribbon, a mesh, a light, fog, a volume) is its highest role's. A layer
  may also say outright which qualities draw it (`at_least`, `below`). A `volume` layer is played
  only where the renderer draws volumes (`Output::volumetric`, set by whoever plays), and a layer
  marked `"without": "volumes"`, its stand-in, only where it does not, or where the instance has
  handed its volumes over (`Instance::volumes`: 1 the volumes, 0 the stand-ins, between both
  crossfaded, the volumes at that opacity and the stand-ins' intensity the rest). Its volumes carry
  the instance's claim on the renderer's march (`Instance::rank` into `VfxVolume::rank`). A `fog` layer and a layer
  marked `"without": "fog"` are the same by whether the renderer draws fog (it has volumetric
  light: `Output::draws_fog`).
- **Deterministic and stateless** (`eval.rs`; simulated layers apart, below). Every particle is a function of the instance's
  seed, its index and the age, and so is every point of its trail and every roll of an arc: an
  effect looks the same on every client, in a replay and at any frame rate, and nothing is kept
  between frames. A layer's curves are read once over its window, or again and again over its
  `period` (how a layer that never ends moves), by the instance's age alone. An instance *let go*
  (`until`: a shot that struck) closes every window there, its origin stays where it was, its held
  emitters' and its meshes' and lights' go, its ribbons fade, and what its other emitters spawned
  lives out its life where it was.
- **Simulated emitters** (`sim.rs`; the step is `integra_render::vfx_sim`, the same on the CPU and
  in `vfx_sim.wgsl`). A sprite layer with `simulate` keeps its particles from frame to frame, in a
  pool per playing instance keyed by its effect and seed (kept in `Output::sims`, dropped when an
  instance is not played for a frame), stepped at a fixed 60 Hz (`substeps` more): they collide
  with the ground (`Instance::ground`) and bounce, slide, rest (and glow out over a `rest`), stick
  or die; ride `flow` (divergence-free curl noise, a vortex, a gust, a pull); and on a hit or a
  death spawn particles of another layer (`on_hit`, `on_death`: each to its cap a step). Births
  are the closed form's and flight between hits is integrated exactly, so a free simulated
  particle is where the closed form puts it; a pool asked for an earlier age, or one further on
  than anything lives, is started again where the oldest that could be alive was born, so an
  instance at an age is the same however it was reached. Only `identity` and `cosmetic` layers
  are simulated, at `High` and `Max` where the renderer has the compute tier
  (`Output::simulated`); elsewhere the layer plays in closed form, a layer only events spawn plays
  nothing, and layers marked `"without": "simulation"` stand in. Where the renderer steps them
  (`Output::gpu`), layers of procedural sprites and flipbooks are handed over as records and
  births (`Vfx::sim`, `VfxSimFrame`) and stepped and drawn on the GPU (`GpuSim`: one compute pass a
  step over ranges of one pool, children spawned with atomics, a draw pass writing soft particles
  and flipbook sprites into the shared back-to-front order, `soft_order::VFX_SIM_PARTICLES` and
  `VFX_SIM_SPRITES`, each layer a block at its centre's depth, held to the fill budget by an
  estimate of how many are alive, as `measure` counts them; trails drawn as streaks), meeting a grid of ground heights and the previous frame's prepass depth
  (screen-space collision, normals rebuilt from the depth); the rest is stepped on the CPU. Tests
  hold the GPU step to the CPU's (`simulated_particles_step_on_the_gpu_as_on_the_cpu`) and the
  hand-over's bookkeeping to the CPU tier.
- **Cost and budget** (`cost.rs`). `measure` counts what an `Output` hands over and the screens'
  worth of the picture it covers, on the CPU, by what the renderer really shades: soft sprites
  and their fill (each quad weighted by what a pixel of it costs: a flipbook by its six reads, a
  soft particle by its sprite, `particle_weight`: a procedural puff lit by the scene 2, a lit flipbook
  being 0.8, a spark 0.05; a streak by its rectangle, a radius wide, where the renderer's fill budget counts it
  by the square of its length; the soft particles apart, `Cost::fill_full`, as they are drawn at
  full resolution where the flipbooks are drawn at half below `High`), ribbons and meshes (drawn
  whole; a ribbon piece by its area, its points' widths whole), anything lying flat (a sprite or
  a particle laid on the ground, a band, a disc; not a slash's thin crescent) as its outline is seen,
  clipped and foreshortened, ribbon points (trails and forks among them), lights, materials,
  volumes with the screens their boxes cover and what a pixel of them takes (`marched`: the
  shader's stepping followed on the CPU along a grid of rays through each box, its gas at the
  noise's mean, counting the steps taken and the marches towards the sun, per step of the
  setting: thin sunlit gas is stepped all the way through with a march towards the sun at every
  step, a dense fireball stops under its skin, black soot looks for no light, a ring's hole is
  not marched), and debris pieces with their triangles. `Budget::of(quality)` is the most one effect may have of each at its dearest moment
  (no volumes below `High`); `Cost::over` says what is over and how to mend it. `GpuModel` turns a
  `Cost` into milliseconds on a quality's reference GPU, at its own picture
  (`GpuModel::picture`) or at any other (`GpuModel::at`): slopes per megapixel from the bench's
  calibration, and what it cannot tell apart (the soft particles' fill below `High` on the Intel,
  the volumes' march by the steps and sun marches their rays take at the preset's steps held to
  its budget, `GpuModel::march`, and the depth and upsample cut to the pixels they cover) fitted
  to the shipped effects' own timings (`integra vfx bench --fit`, and the game's fitting script,
  `shinobi-society/scripts/vfx/gpu_model.py`). `bake` is what an effect hands over
  over its life, drawn one way (`Draws`: volumes, fog, decals, simulation): a `CostCurve` of
  `SAMPLES` (16) ages from the reference eye (`REFERENCE`, 12 m) and from `NEAR` (4 m), each a
  `Price` split by what an instance's `keep`
  does to it (`always`, its gameplay layers, drawn at any keep; `whole`, its other layers drawn
  whole or not at all, there once its keep is above nought; `thinned`, its other sprites and
  debris, a keep's share of them), told apart by playing it at a keep of nought, of next to
  nothing and of one. A flight is baked flying (`FLIGHT`, 30 m/s, let go where its life ends, as
  the game's cost test plays it), so its wake is priced. `CostCurve::at(age, grown, model)` is the
  dearest moment of the samples from the one at or before that age to `AHEAD` (0.5 s) after it,
  whole (one sample's every part, never each part's dearest of different samples), as `model`
  prices it at how much bigger the instance looks than from the reference eye (`grown`; smaller,
  its screens by the square; bigger, `Cost::grown`, a power of it drawn through the two eyes'
  samples, as a near burst runs off the picture; a flight by the square, its reach its travel),
  weighed among the few samples of each window that can be the dearest at some size
  (`CostCurve::ahead`): a look-ahead, so the budget is held back before a dear moment and freed
  once it passes, and a price changes at most once a sample as the instance ages and continuously
  as the eye moves.
- **Lint** (`lint.rs`). What an author who cannot see the result gets wrong is found from the
  data alone, each finding with a stable code, its layer and what to change: roles (`no-gameplay`,
  `all-gameplay`, `gameplay-heavy`), fire with no light, a flash that is a ball of haze, a picket
  fence of sprites alike, sprites that pop out (`pop-out`, the measured finding's code too),
  smoke like dirt, what makes an effect look stamped (`perfect-circle`: a whole ring or shell thrown outward; `beads`: sparks alike thrown abreast or strung along a line; `held-bolt`: a stroke that stands, or strikes on and on; `flood`: a light that turns the ground its colour far past the effect), a flipbook past its ramp, a flight's heart left behind, lives and windows past
  the duration, trails too many and too fine (or past a quarter of the ribbon budget spare), wind with no drag to feel it, additive ribbons adding up to peach, a volume or a fog with no
  stand-in (`volume-no-stand-in`, `fog-no-stand-in`), fields the engine never reads for what the
  layer shows (`ignored-field`), curves over a window that never ends with no `period`
  (`frozen-curve`), a param never used, an input no layer reads (`unused-input`). Of the file's visual target: a beat led or held over by lights alone (`target-lights`), one whose lead plays at no moment of its window (`beat-idle`), something `low` names that `low` draws nothing of (`low-dropped`). Every rule is narrow on purpose: a lint that cries wolf
  is switched off.
- **The schema** (`schema.rs`, the `schema` feature). `integra_vfx::schema()` is the JSON Schema
  of an effect file as it is written, params and `use` layers included, made from the format's
  own types and doc comments; a test holds it to the fields the format reads and every file of
  the game to it.
- **The library** is had by the client as its asset graph asks for it ([*Loading*](loading.md), the
  presentation closure). Its ramps, its textures' layouts and its debris pieces are the data's
  main part (some 35 kB), read at start; so are the weather's bolts and the effects they use, since
  a storm may be called anywhere. Every other effect is a file of the lazy part, an asset of the
  graph's of its own: named by what plays it (a skill's `look.vfx` as
  someone within reach carries it, a prop kind's as one lies within reach), at that need, your own
  skills' now, those of what the partition holds further off too (a few kilobytes: it is what
  says which layers to warm into the browser's cache for them, `Need::Later`). Its file is fetched to be taken once (`integra_data::request_once`), then the files of the effects it
  may use (`integra_vfx::uses_of`: each layer's `use`, a param's default, what a `with` hands on:
  never one too few), and once all of them are had it is worked out and added to the client's
  library (`integra_vfx::Library::add`: its id its own for as long as the page lives, `remove`
  taking it out when the graph lets it go). Only then is what it draws from known, so the effect
  is an asset that names further assets once had (`integra_web::assets::Graph::further`): the
  effects it uses and its layers (`integra_vfx::layers_of`), at the need of what named the effect;
  a file arriving makes the graph be followed again that frame, so the layers go out as soon as
  the effect's few kilobytes are in, and the veil waits for your own effects' files as for their
  layers. Natively (tools, tests, headless clients) every file is read from the data directory and
  what an effect names is answered at once from the library read whole. The textures (the lazy
  part's PNGs, megabytes) are each fetched to be taken once, decoded one a frame in the loading
  budget and written into a slot of their own on the renderer, which holds only the layers written
  in, in a texture array that grows and shrinks with them (`integra_render::VfxLayers::Resident`,
  `Renderer::upload_vfx_layer`, `release_vfx_layer`; on `Fallback` a BC7 array, which cannot be
  copied there, is held whole from the first), the veil waiting for those wanted now as for
  models; a layer the graph lets go of leaves its slot; after a lost device the renderer that takes over
  holds the library again but none of its layers (`Renderer::take_over`), and what is wanted is
  fetched and written again by the client. An effect not in the library yet is
  not played, nor one whose layers are not all there, and a debug build notes either the graph
  never named (`integra_web::assets::miss`); a test plays every effect at every quality and holds
  what it draws from to what is fetched for it, another adds every effect from its own files alone
  and holds it to the library read whole, and another holds a world's graph to every effect and
  layer anything in it may play. Below the `high` preset (`vfxTextureSize` 512,
  `Settings::vfx_texture_size`) the client fetches `textures/512/`, every layer at half its side
  (written by the bake scripts beside the full one), so a weaker client downloads about a third and
  holds a quarter; a preset changed fetches the other set. Where the GPU decodes BC7
  (`texture-compression-bc`) it fetches each layer's `.bc7` file instead (its mip chain
  block-compressed offline by `integra-assets vfx compress`, uploaded as it is:
  `integra_render::VfxLayers::Bc7`, a quarter of the memory again); the PNGs are the fallback.
- **The textures** are baked, not drawn: each by a seeded script from a recipe
  (`scripts/vfx/recipes/`): `bake.py` simulates gas on a 3D grid (fire, smoke, and with a solid
  floor, soot settling out and grit carried by the gas, dust; steam; mist) and volume-renders it six
  ways; `liquid.py` simulates water as particles (position-based fluids) and renders its surface
  into normals, thickness, foam and motion (a `liquid` book, which the renderer shades as water by
  its normal rather than six ways, mostly clear, and refracting by its thickness through a distorting
  copy of each of its sprites `integra_vfx` draws beside it: `VfxBook::liquid`, `vfx_water` in
  vfx_draw.wgsl, `WATER_BEND`); `draw.py`
  draws lightning, streaked wind, a pressure front and the `strokes` mask of a blade. Each texture's
  json carries its recipe's `about`, what `catalog` shows an author.
- **How a game's client plays effects** (Shinobi Society's, the example here). A layer hands over
  what it plays this frame (effect, seed, age, where, which way, how big, whose). Skills bind their
  effects in data (`look.vfx`: `cast`, `broken`, `release`, `flight`, `wake`, `impact`, `ground`):
  a cast where its shot will leave (the lips for a shot breathed from the mouth, else the right
  hand as posed) stretched over its wind-up, a flight following its shot (let go where it
  struck), a wake on the ground under a shot flying low over it, an impact on the burst's clock
  played to its end (and `ground` with it, on the ground below, unless it burst in the air), each
  scaled by what it plays for over the file's `size`. An element skill let loose (a wave, a mist,
  a smoke grenade) plays its `impact` and `ground` as a shot's burst does, where the rules put it.
  Prop kinds bind theirs in their files (`vfx`: `body`, `burst`): the body in place of the prop's
  shape wherever it is drawn (carried, thrown, lying), on the world's clock (an effect with no
  end); the burst where it breaks, in place of what it held flung out. Each skill's moment is
  handed a target (what a `line` or an `arc` ribbon with no `to` runs to) where the world knows
  one: a cast and a broken cast the point their caster aims at, where its command says how far; a
  release and a flight the point their shot slows into, for a skill that arrives; an impact and a
  ground none. A storm's bolts play their weather's effect (named in its weather's file) where each
  lands, as big as it reached. The world's own features play theirs where what they show happens,
  as data, never drawn by hand: a blast, a slam and the ground broken by a dive (`explosion`,
  `explosion-ground`, `slam`, `ground-break`, `ground-churn`), the dust shaken off a waystone or
  a chest (`dust-ring`, in the colour of what it is shaken off), a herald's fireworks (each shell
  fired, climbing and bursting in its colours), a town's set dressing (each emitter names an
  effect, `integra_settlement::dressing::Emit::effect`, played in the wind, fireflies and moths by
  a `dark` input as the light goes); named by no definition, they are the asset graph's roots. A
  play that outlives what showed it (a shot that struck, a burst no longer shown, a bolt's
  afterglow) is kept by its layer's key and played on to its end by the page clock (let go where
  it was last seen, or played on whole), one helper for every layer. A play may be handed the wind
  where it is (`Instance::wind`) and values for its file's inputs (`Instance::inputs`). Flipbook
  emitters are handed to the renderer as records (`Output::compact`), and volumes and fog are
  played where its settings draw them, their stand-ins elsewhere.
- **Volumes' claims on the march.** The renderer holds a frame's volumes to a budget of
  pixel-steps (`VolumeDetail::budget`) and gives way in the order of their claims
  (`VolumeDetail::plan_ranks`, ranks from `VfxVolume::rank`): the first claim keeps its steps and
  (`Full`) its light along the ray the longest, each after it the best that what is left allows
  while every later one keeps `LEAST_STEPS`, the first that cannot sharing the rest with all after
  it; volumes of one rank plan as one claim, so with every rank 0 the frame shares alike as it
  always did. A client ranks instances by the significance order (yours, threats, others, the
  biggest first) and asks `VolumeDetail::marched`, with what each claim
  covers by its cost curve, which the march would starve: one that would keep under `HAND_OVER`
  of its steps beside the claims before it, and one given nothing beyond its gameplay layers
  (whose volume a keep of nought drops), hands over to its stand-ins, crossfaded over
  the client's hand-over time from where it was last frame (by its effect and seed: the one thing
  the player keeps between frames for it). Planning a frame's claims takes nanoseconds, the
  hand-over a fraction of a microsecond. A handed-over instance is charged as it was drawn the frame
  before: its stand-ins' curve once handed over (each effect whose volumes are marched is baked a
  second time as volumes are not drawn: no march), both while the two crossfade (`Price::with`);
  its claim on the march stays its volumes', and it is given more than its floor only where both
  drawn whole could be, so handing over never makes the room that
  takes it back.
- **Significance.** A fight full of effects is held to a budget of milliseconds a frame on the
  quality's reference GPU (`vfx::budget(quality, drawn)`: a share of a frame at the quality's own
  picture, grown with the pixels of the picture really drawn, `Renderer::render_size`, so it stays
  that share of the frame whatever the window, the device's pixel ratio or the render scale).
  Every instance is weighed by whose it is (yours, then monsters' and what is aimed at you, then
  other players'), how big it looks, and what it costs where it is in its life at the picture
  drawn (`integra_vfx::CostCurve::at`, priced by `GpuModel::at`), split as its `Price` is. Each
  effect's curve is baked once, a few samples a frame as the library comes to hold it
  (`integra_vfx::Baking`, `vfx::BAKED_A_FRAME`), so the frame an effect first plays on pays nothing
  for weighing it. Every instance seen's gameplay layers
  (drawn whatever its keep) come off the budget first; the rest is served in that order, each
  instance's `keep` set by what it is given: its layers drawn whole first, then a share of its
  thinned ones (another player's that cannot have its whole layers gets nothing beyond its gameplay
  layers; yours and threats never less than a floor).
  Options › Graphics › Others' effects (`full`, `reduced`, `minimal`) caps other players' further,
  down to their gameplay layers, as a siege asks. What cannot be on the picture is not played.
- **The tool** (`crates/cli/src/vfx`, `integra vfx`, bound to a game by its library and its
  presets: `vfx::Game`). Every verb prints JSON; the library is read from disk each run. Without
  a renderer, in milliseconds: `check` (every error of every file, each effect's static findings,
  the textures decoded), `lint` (the static findings; fails on a warning), `schema`, `catalog`
  (everything an author can name: the library's effects with their params, uses, layers and cost
  at each quality, its textures and ramps, each with an `about` that says what it is for, the
  format's sprites, shapes, sources, eases, roles, qualities and budgets; `--sheets` draws pictures
  to pick from), and `explain` (an effect as the engine sees it: its file worked out, where each
  layer came from, a text timeline, what each quality draws of each layer and what that costs
  against the budget). On a neutral stage through the headless renderer: `preview <effect>` (at
  ages over its life, at each of the game's presets as that preset's renderer draws it, volumes and
  fog or their stand-ins, over a night and a midday sky: contact sheets, a sheet of the qualities
  side by side, films, and `report.json`) and `compare <a> <b>` (or one file against a git
  revision, `--rev`: one stage, A's row above B's, both's look, what changed and the findings each
  has that the other has not). Both reports say how many warnings and notes stand and how many
  things are over budget (`warn`, `note`, `over`; `compare`'s are B's), and with `--strict` both
  fail (`ok` false, a non-zero exit) when a warning stands or anything is over budget, as `lint`
  fails on a warning.
- **The look, measured** (`crates/cli/src/vfx/look.rs`). An agent cannot watch motion and judges
  stills poorly, so every picture `preview` and `compare` render is measured against the empty
  stage from the same camera under the same light: what differs at all (coverage), what differs
  strongly from the stage lit by the effect's lights alone (its body), where and how big, how
  bright, how clipped, what colour, how well it stands out, how hard its outline, how grainy; and
  over a film's frames, when the body peaks, how fast it comes and goes, the largest one-frame
  drop, flicker, a faint tail. These become findings beside the static ones (`source`: `static`
  or `measured`): `empty`, `whiteout`, `pink-fire`, `pop-out`, `long-tail`, `hard-edge`,
  `cut-by-frame`, `grain`, `lost-on-bright`, `lost-on-dark`, `size-mismatch`, and across qualities
  `quality-drift`; and what makes one look stamped or hides the fight: `outlined-puff` (its edge darker
  than both what it covers and its own inside), `flood` (most of the picture pushed to one colour),
  `covers-body` (the figure it plays on is hidden for longer than a blow takes to read; not asked of
  an effect that says `"hides": true`, one meant to). One raised alike at several qualities is said once, as severely as the most
  severe of them (`quality`: where it is that severe; `milder`: where it is only a note). Every
  threshold is a documented constant with what it was calibrated on.
- **The visual target, measured** (`crates/cli/src/vfx/beats.rs`, `look/beats.rs`). An effect's file
  may say what must dominate the picture when (`beats`: a lead, a window, what it must dominate,
  `by` body or light) and what must still be seen at `low` (`low`), names resolved to its layers
  (`integra_vfx::Beat`, `Seen`). `preview` and `compare` weigh each beat at moments over its window
  at every quality and backdrop: the effect drawn whole, and as copies with its lead and with its
  rivals muted (`Library::muted`: each layer keeps its place, so randomness and simulations are
  the original's; every light kept on). What a set of layers accounts for is what taking it away
  changes (the body's pixels it moves as far as a body differs from the stage; by light, the
  luminance their brightest tenth reaches), so what is hidden counts only where it shows. A beat that loses (`beat-lost`), or
  something `low` names that is seen at no moment there (`low-lost`), is a finding with the
  moment, the camera, the numbers and a cropped, marked frame written beside the report.
- **Held by tests.** A game's tests hold its effects (Shinobi Society's, here): one plays every
  file at every quality at ages over its life, with volumes and fog and with their stand-ins, at
  its authored size and at the biggest any skill plays it, from three eyes, and holds it to
  `Budget`, so an effect too dear fails before it ships; another holds every `look.vfx` name, and every prop kind's `vfx`, to an effect that is there,
  and another every effect file, as written and as worked out, to the schema
  (`integra_vfx::fits_schema`).
