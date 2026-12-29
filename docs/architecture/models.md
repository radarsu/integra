# Models as data

Models as JSON recipes (`crates/model`): bones, materials, SDF parts, decals and imported meshes, baked into skinned meshes and animated.

A model is a recipe (`crates/model`, JSON): it names bones, materials, imported meshes, SDF parts
in bone space (capsules, ellipsoids, boxes, tori… with `add`, `subtract`, `paint`, smooth `blend`,
`clip`, `mirror`) and SVG decals (emblems, markings), and `include`s a base to dress. Anything
organic (a body, a face, a creature, a monster) starts from a sculpted mesh imported once (glTF
binary: skin weights, morph targets, textures; the game's human body comes from MakeHuman's CC0
data through an offline tool): assembled from primitive shapes it reads as a toy, however many
there are. SDF parts are for what is built from simple solids (armour plates, weapons, gear, masks)
and for detail over a mesh; the recipe is text, so it can be read, diffed and fixed, but writing a
form as text does not make it a good form: it is judged by its renders.

```text
recipe.json ─► Model ─► SDF field ─► surface nets ─► split along material edges ─► normals, weights, decal UVs ─┐
          └─► mesh.glb ─► morphs ─► bones by name ─► joint bands refined ─► occlusion, grain into its textures ─► culled under parts, painted ─► textures, tinted ┤
                   (then: clothes take the weights of the skin they are worn on; centres of rotation for every vertex)       │
   hair groups ─► guide curves ─► cards (HAIR) + strand images ─► centres of rotation ─────────────────────────┤
   cloth pieces ─► panels of particles (pins skinned like the body under them) + constraints + body capsules
                 └► two-sided render vertices (CLOTH, last) ──► detail charts like any surface ───────────────┤
   untextured surface (SDF, painted mesh) ─► UV charts ─► one atlas with the images ─► detail baked per texel ─┴► Baked
                   (8–11 mm grid, 1.5–2 mm texels; a dressed character bakes in ~0.5–1.5 s natively)
Baked ──integra model pack──► <name>.<hash>.imodel + manifest.json   (offline; the browser loads, never bakes)
Baked ─► integra-render: skinned on the GPU (blended rotations about baked centres of rotation), physically based per material (roughness, metalness, subsurface,
         sheen, anisotropy, a clear coat with its own lobe) or from the model's textures, decals, sky light, sun shadows, AO,
         the eye light (catchlights in coats); optional outlines;
         strand hair grown from the groom at upload (ribbons facing the eye, solid bodies and partial tips, Marschner fibre shading with a deep-opacity stand-in, level of detail by share), skinned the same way
capture.bvh ──integra model import-bvh──► clip.json   (offline: canonical humanoid, 30 fps, loops trimmed, contacts)
keys.json (degrees, limb directions, easing, events) ──compile──► the same Clip
Going (velocity, facing) ─► Figure: hips turned into the way it goes, trunk back, backpedalling
Motion (speed, air, turn) ─► Gait sample + ActionLayer (masked shots over held loops)
                          ─► procedural lean/look/sprint/posture + foot IK ─► Pose (via Rig)
                          ─► hit reaction (springs kicked by blows, added on top) ─► skinning (rigid, per bone)
rig.json + graph.json (any skeleton) ─bind/compile─► Rig + Graph   (once per model)
game state ─► params ─► Graph::step ─► key poses / sequences / blends / the game's nodes ─► Posture
           ─► chain reaction + inertialized transitions ─► Solver (IK) ─► Pose ─► skinning
Pose + placement ─► ClothState::step (XPBD, 120 Hz substeps, world space) ─► posed cloth vertices ─► the renderer
```

- **Feedback is part of the format.** Baking reports parts that decide no visible surface and decals
  that land on nothing; `integra model turnaround` renders front, three-quarter, side, back and face
  into one PNG (`--portrait`: the head and shoulders close up from three sides, `--headroom` for tall hair), under portrait
  lighting (`Lighting::portrait`: key, fill, two rims, catchlights), so an agent can look at what it
  wrote and fix it. Each sheet comes with `<name>.regions.json` (`crates/cli/src/regions.rs`): every
  cell's rect and the body regions in it (head, face, torso, hands, feet, arms, legs, each side),
  projected from the posed vertices through that cell's camera; a vertex's region is its heaviest
  bone's, by the canonical humanoid bone it binds to (else its name, else its parent's). The same
  projection frames `--focus REGION` and the default `--frame fit` (a pose that leaves the standing
  frame, a jump's row of frames included, widens the camera to all of it and the ground); `integra
  image` (crop, montage, diff, compare, stats) reads the regions by name. `integra model pose` gives
  the same pose as data: every joint where it lies (model space) and, with `--obj`, the posed skin
  and clothes, what a prop fitted to a pose is modelled against.
- **Appeal is measured, not only looked at.** Attractiveness research is consistent that faces close
  to the population average, with sex-typical cues and even skin, are judged most attractive, and
  that distinctiveness costs appeal (symmetry matters little). An imported body built as an
  attractive average makes every face morph a step away from it: the bake report's `appeal`
  (`integra_model::appeal`) gives each morph group's distinctiveness (the length of its weight
  vector; groups from the mesh's `extras.targetGroups`), the largest weights, the figure's
  proportions (heads tall, hip height, shoulders against hips) and notes when a face spends more
  than its budget or pushes a feature to its extreme.
- **Material edges are geometry.** Triangles are cut where the material changes (bisection on the
  field), so colour boundaries are crisp lines at any resolution; the nearest part's own surface
  owns the colour, so a thin layer over a blended region (a mask over a jaw) still shows.
- **Weights come from the blends.** Where two parts on different bones melt together is where the
  skin bends; hard-unioned accessories follow only their bone. An imported mesh brings its own
  weights, bound to the recipe's bones by name; by default its joints *are* the skeleton.
- **Facial anatomy stays data.** Local morphs and resting expression units use the same
  imported-mesh path as body proportions: vertex deltas plus `jointTargets`, evaluated before
  skinning and before clothes are fitted. Offline asset conversion refits all facial proxies
  for each target. Separate named materials allow selective colour control (an iris independent
  of the sclera); alternative fitted proxies can be selected with a mesh's `hide` and material
  mappings. Packing keeps only the selected, baked geometry; unused morphs never ship.
- **Faces are finished like portraits.** Skin is the imported texture retouched offline (frequency
  separation: blotches flattened, pores kept), with blood where living skin shows it (cheeks, nose,
  ears), richer lips, a defined lash line and brows transferred onto it; eyes have a generated iris
  with a limbal ring and a sclera shaded by its lids. Materials may carry a `coat`, a thin clear layer
  with its own sharper lobe: the tear film over eyes (which also takes the frame's eye light, a soft
  source beside the lens, so eyes hold a catchlight wherever they are seen) and a faint satin
  sheen over rough skin (the dual-lobe look of real skin, kept soft: a strong one reads as oil). The body's textures also carry occlusion and grain
  baked from the mesh itself (see *Detail is baked*).
- **Clothes cover skin.** Mesh triangles inside the parts' field are dropped and what is left under
  it is pulled inwards, so tight SDF clothes over a mesh body never show skin poking through when
  both bend; `paint` parts recolour the mesh itself (a bodysuit, wraps, gloves), cut crisply.
- **Motion is retargeted, not authored per character.** Clips (`crates/model/src/anim`) store
  rotations for a canonical humanoid in a T-pose, distances in leg lengths; any skeleton using the
  humanoid bone names (`hips`, `spine`, `chest`, `neck`, `head`, `shoulder`/`upper_arm`/`forearm`/
  `hand`/`thumb`/`fingers`/`thigh`/`shin`/`foot`/`toe` `.l`/`.r`) binds by bone *direction*, so
  any rest pose and proportions work (the SDF bodies' and the imported mesh's rig alike) and
  missing bones fold into their parents. Locomotion blends cycles by speed in one shared gait
  phase (left strike at 0, right at 0.5), cadence follows distance covered and planted feet are
  IK-locked, so feet do not slide; a figure facing one way and going another (keeping range, strafing round an aim) turns its hips into the way it goes and its trunk back, and backpedals going backwards (`anim::Figure`, tuned by a style's `strafe`); jumps index the airborne stretch by vertical speed, push off
  (the legs bend in a blink with the feet held on the ground they leave, the figure drawn below
  the already flying body and catching up as the legs drive out) and leap along a body line
  tilted the way the figure faces, into a jump clip that may be authored key poses timed in jump
  progress (a game's stylised leaps); leaning, the sprint, breathing, look-at and the shoulders going with the arms are layers. Which clips and how they are tuned is game data
  (`characters/gait.json`, `characters/motion/`).
- **Hands have fingers where a skeleton does.** A clip knows a hand as three bones (`hand`, `thumb`,
  `fingers`), which is what captures give. A skeleton that has the phalanges under them (`index`,
  `middle`, `ring`, `little`, each with `.mid` and `.tip`, and `thumb.mid`, `thumb.tip`) has them
  posed by `anim::hands`: measured at rest once, so a shape means the same on any sculpted hand. An
  authored key names each hand's shape (`"hands": { "r": "seal" }`: `relaxed`, `reach`, `hold`,
  `flat`, `pressed`, `palm`, `seal`, `fist`, or one of the file's own `shapes`); where nothing is said the
  fingers are read off how far the `fingers` bone is curled: relaxed at none (bent a little, more
  towards the little finger, never the sculpted splay), closed round a hilt at a right angle, a fist
  past it, open bent back. Said and unsaid blend, as the bones do. Two `pressed` hands meet palm to
  palm whatever the shoulders between them (both arms reach half the way).
- **Any skeleton is animated from data.** A body's rig is JSON (`anim::rig`): the chains a posture
  turns (a trunk, a neck, a jaw, a tail), its limbs (two bones or three, a girdle that swings
  with where the limb reaches, which way the middle joint points, digits that follow) and
  sockets, bound to a model's skeleton by the names it declares, never guessed (a bone it names and
  the skeleton lacks is an error unless marked optional). A chain's `rest` says how its bones are
  bent as the model was made (an ape modelled on its knuckles), so postures are written from the
  straight body whatever stance it was sculpted in. A `Posture` says where the root is,
  how each chain bone turns and where each limb reaches; postures blend channel by channel and a
  generic solver turns one into a pose by IK, so any creature's hands and feet land where they are
  put. What a body does is an animation graph (`anim::graph`, JSON): typed params a game sets from
  what its rules replicate (one small function per body family), states entered by conditions in
  priority order (or by transitions from a state, held while a condition holds, started over by a
  trigger), in layers with masks, each playing a key pose, a sequence of them, a blend space or a
  procedural node of the game's; a change of state is inertialized (Bollo: the old motion's offset
  decays from where it was heading, so nothing stops dead or is evaluated twice) over the graph's
  blend for that change. Its states drive named scalar curves besides the posture
  (`Graph::sample`: rules per layer, by state pattern and condition, giving a number or keys eased
  by progress, seconds in the state or a param, times a flicker of sine waves on the caller's
  clock): what a game lights by them (the creatures' glowing materials, `glows` in a body file)
  is data, not a function per kind. Procedural nodes are the engine's too, generic over any rig: FABRIK and
  CCD chain IK beside two-bone IK, weighted look-at chains, spring-damped secondary motion, hit
  reactions as springs kicked along chains from where a blow came, N-legged locomotion (gait
  patterns of per-leg strike offsets and duty factors, strides advanced by ground covered, swing
  arcs, footfalls, feet planted on the ground with the body fitted to them), a legless body laid
  along its trail, and root motion out of clips. Clips are over any skeleton (a track per bone,
  stored and sampled four tracks at a time, structure of arrays as ozz-animation does), the
  humanoid's one profile of them. The canonical humanoid is one rig profile on this
  core (`humanoid::profile`). Shinobi Society's creatures are posed by one animator over it
  from what the client's `Frame` draws of each monster (on its clock, its phase's progress between
  the states either side, its `Timeline` read on that state's ticks), each body's rig, graph and
  key poses in the game's data, with its procedural touches (`anim::procedural`: feet on the world's floor and the
  body tilted to them, tails on springs, the head turned to its quarry). Nothing of it enters the
  simulation; posing allocates nothing per frame.
- **Actions compose with locomotion.** Generic `ActionSet` data loads captured or authored clips;
  per-figure `ActionLayer::play`, `hold`, `update` and `Gait::pose_actions_into` use reusable
  buffers and fixed-size samples. Masks weight each canonical bone, optionally releasing hips
  and legs with movement; the spine compensates released hip rotation to preserve the action torso,
  procedural locomotion lean yields to it, and root/contact weights follow the lower-body mask. Higher-priority
  actions interrupt lower ones by fading from the outgoing sample. Named event crossings respect
  playback rate and looping. Sustained actions fade out when released; a background ready pose
  can remain while a shot plays. The game owns the mapping and trigger detection
  (`characters/actions.json`, `moveset.json`, `combat_animation`), inferred from replicated
  cooldown/carry/input/hit/body/vitals state on each figure's presentation timeline. Blows land
  on top of all of it: a `Reaction` (`anim/react.rs`) is a set of damped springs per joint group of
  the upper body, kicked by a push in model space and added over the finished pose (the hips turn
  but never move, the legs keep their direction, so planted feet stay planted), tuned by a
  `ReactSpec` a game keeps in data. Under it, a `Secondary` (`anim/secondary.rs`) is the inertia of
  being carried: springs following the figure's own acceleration and yaw acceleration (never the
  pose's motion) swing the arms and sway the torso and head, the legs untouched and hands that
  hold one thing kept together, tuned by a `SecondarySpec`. A whole body thrown by a blow, of any
  skeleton, is one of three things laid over its finished pose the same way (`anim/bend.rs`: the
  parts that turn, the whole carried off its place, the legs solved again so planted feet stay where
  they stand and step after it when it goes too far): a `Whip` (`anim/whip.rs`: springs in every
  part, coupled, so the shock runs out from where it was struck), `Accents` (`anim/accent.rs`: struck
  poses as data, written against the blow, snapped into and held a beat), or a `Ragdoll` alive
  (`anim/ragdoll/alive.rs`: its muscles carrying it after its animation, let go of where a blow
  lands and coming back). A replaced action's pose coasts on at
  the velocity it had, dying away under an eased fade, so chains do not stop at each switch. No animation
  state enters the simulation, snapshots, persistence or recordings. Cloth reads the final skinning
  exactly as for gait. `model turnaround --action` renders contact sheets over idle or a moving gait.
- **Carriage is a layer.** Captured performers bring their own slouch; a style's `posture` lifts the
  chest, carries the head back over the shoulders, draws the shoulders back and down and, standing,
  settles the weight onto one leg (contrapposto), over every clip, fading under torso actions and in
  the air.
- **Detail is baked, not modelled.** A recipe's materials name a `preset` (cotton, leather,
  steel…) and `detail` layers (weave, quilting, stitches along seams, folds near joints, edge wear,
  grime…); baking unwraps every untextured surface into charts (normal clustering, planar
  projection, bounded stretch) packed with the imported images into one atlas
  (`texture::AtlasPlan`, which any other producer of texels, hair cards included, requests regions
  from), and samples the field per texel far finer than the mesh: normals with bevels and seams,
  occlusion, curvature, then the layers' colour, roughness and metalness. A detailed surface's
  colour map multiplies its material colour, so run-time tints keep the detail. An imported mesh's
  own textures can take detail too (`occlusion`, `grain`; `surface.rs`): ambient occlusion from
  the mesh itself, per vertex by rays over its hemisphere (a uniform grid of its triangles, a few
  centimetres of reach) rasterised over its UVs into the occlusion channel, and a fine grain from
  noise in model space into its normal map, so a sculpted body's skin shows its creases and
  breaks up highlights instead of reading as plastic. A map is made smaller one way everywhere
  (`integra_model::tiers`: the atlas a recipe's `texture_size` holds, the texture tiers, the mip
  chain; `mipmaps.wgsl` does the same on the GPU): colour averaged as light, normals averaged as
  directions and made unit length again, and what the normals of a texel part by added to its
  roughness, so bumps too small to see still spread a highlight as they did close by. An imported map
  goes into the atlas a gutter short of a power of two (`Region::fitted`), so that maps of 2048 fill an
  atlas of 4096 exactly: a few texels over, and the finest texture tier (4096 on a side) would hold
  all of them at half size.
- **One convention for normal maps.** Green is up the image (glTF's, OpenGL's), in the tangent frame
  every baker of such maps uses (MikkTSpace: `integra_mesh::tangents`, angle-weighted, split where a
  chart is mirrored; worked out for what a file brings none for, before anything is cut away). The
  shaders divide by the same interpolated, unnormalised normal and tangent the frame was baked in
  (`model.wgsl`), so a sculpted form comes back as it was. A map with green down lights every dent as
  a bump: a game's asset checks should measure it, since a slope field drawn from a height has no curl
  only the right way up. Only x and y are kept in the block formats, z being what they leave of a unit
  length (`mapped_normal`): on desktops as BC5, a line through each block for each of the two, which
  turns fine relief a third less than BC7 did (1.1° against 1.7° on a weave of nine texels a thread);
  `model pack` reports what every look's finest maps lose to each format (`lost`).
- **Detail goes on below the texel** (`Settings::surface_detail`, `finer_than_map` in surface/mapped.wgsl): a
  map magnified past a texel a pixel draws a blur however good it is, so from there on the surface's
  relief is continued an octave at a time down to the pixel, in its normal, its roughness and its tone,
  as strong as the map says the surface is rough (none on what is polished, little on skin and metal).
  Only a surface with a grain of its own has it (`bake::FINE`): a scan, a material whose layers have
  `grain` and no weave, knit or brushing, an imported mesh that says `grain` (hide, short fur). On a
  woven hat or a twill mask the same bumps break up the pattern, and it reads as crumpled paper.
  The octaves lie in the map's own texels, so they stay on what moves and bends, but only waves under
  8 mm of the surface are drawn: a map of forty texels to a metre lacks far longer ones, and lumps that
  size on a plank read as rubble. Such a map needs more texels, not grain. It costs nothing where the map
  is as fine as the screen, and 0.18 ms of a frame at worst, a grained surface filling it close up
  (RTX 3080 Laptop).
- **Materials that share one map each work on their own texels** (`imported::coverage`): an eye and its
  lashes lie in one image, and the opaque one would otherwise make the other's cards solid.
- **A scan carries no tangents**: its frame comes from the pixel's derivatives (`scan_normal_world`),
  by the sign of their determinant, since a screen's y runs down in WebGPU and up in the formula's OpenGL.
  `regression/relief.rs` holds a model and a scan of one file to the same light, however its image lies.
- **Every heavy model has levels of detail, unasked** (`integra_model::far`): baking simplifies a
  surface of over 2,000 triangles for 6, 14 and 32 m on a 1080-line screen, each level from the one
  before it over the same vertices, and measures how far each strays from the full mesh, both ways. The
  renderer draws the coarsest that strays under half a pixel where the instance stands (in a shadow
  cascade, under half a texel), so no switch shows and nothing is faded. A recipe's `far` says only the
  least share of its strands (a coat's) drawn far off.
- **Hair is strands grown from guides.** A recipe's `hair` groups (a patch of locks flowing from a
  scalp direction, a tail along a curve, hand-placed locks) grow guide curves over a scalp ellipsoid
  fitted to the head mesh, kept out of the body. Baking keeps them as a **groom** (`hair::Groom`:
  every lock's centreline, its across and outward frames, width, taper, clump, roundness, waves,
  stagger, depth in the volume, colours and tip bone; a few hundred KB in an asset's `GROM`
  section), and the renderer grows the strands when the model is uploaded (`Groom::strands`,
  deterministic, the same code natively and in WASM): ~30–60 strands per lock spread across its
  width and depth, gathered towards the tip, waving a little, tips staggered so a lock thins out,
  shuffled so any leading share of them is an even thinning. Each segment between two strand
  points is an instance drawn as a ribbon facing the eye (`strands.wgsl`: the point buffer bound
  twice, one point apart, so it needs nothing past WebGL2), the strand's width or about a pixel,
  solid wherever it is over a third of a pixel wide (alpha to coverage gives overlapping partial
  strands the same sample masks, which nest rather than add up: hair drawn that way never becomes
  opaque), so the body of the hair is an opaque mass and only the fine tips (strands taper to
  under half their width), the hairline (strands start finer and a little apart) and strays stay
  partial. Shaded as fibres (Marschner after Karis' real-time fit: a white R lobe shifted towards
  the root, a coloured TRT lobe shifted towards the tip, TT from behind, a tinted scatter through
  the volume) with a deep-opacity stand-in: baking counts the locks lying over every lock point
  (`Lock::outer`), and the light reaching a strand is cut by how much hair it crosses, more at a
  grazing angle; the shadow map is looked up from outside the volume, so it brings only what
  shades the hair from elsewhere. The lamps and effects near light it as one, from the way most of
  their light comes (`point_gathered_on`, past the shadows of the lamps that cast them): one pass
  through the fibre model a fragment however many lamps there are, so black fur beside a lantern shows by its
  gloss on the lantern's side. Shadow and AO passes draw the strands too. Level of detail is
  the share of strands drawn, from the head's size on screen (all of them for a portrait, under a
  tenth across a field, less into shadows), each drawn as many times wider as the strands it
  stands for (1 / share), so a kept strand stays about half a pixel wide and solid at any
  distance: thinned hair drawn partial would show the head through it, since partial strands'
  coverage nests rather than adds up (shadows widen by 1 / √share).
  **What the head wears presses the hair** (`hair::Cover`, a byte per cell of an azimuth ×
  elevation grid over the scalp, kept in the groom): baking marches out from the scalp in every
  direction for the outside of the parts on the hair's bone (a band, its plate, a mask) and in
  for the skin. Strands of a lock passing under the gear keep under a ceiling that is its outside
  less 2 mm, rising 0.45 m per metre away from it (hair runs into a band at a slant and flares out
  past it) and letting go 1–4 cm away; a lock may instead pass over it (`over`: bangs over a
  band; tails by default), lifted just outside, except over a hood (a `skin` part on the hair's
  bone over the crown), which every lock passes under; a lock that never reaches it is left alone,
  and one entirely under it (a beard under a mask, a ponytail under a hood) is not grown. Parts on other bones (a collar, a
  scarf) are rested on. The skull map keeps strands just off the skin rather than off the scalp's
  ellipsoid (which stands well off the skull at the temples), lock roots are settled onto the
  skin, and a dark scalp cap of cards lies on the skin under the strands. Tips may follow a
  secondary bone (a ponytail). `"render": "cards"` keeps the older textured cards (crossed,
  tapered strips with generated strand textures in the model's atlas, combed so the highlight runs
  as one band).
- **A beast's coat is a groom its mesh carries.** An imported mesh's glTF may hold locks rooted on
  its skin (`mesh.extras.groom`, `gltf::MeshGroom`), made by the tool that made the mesh (a
  script of the game's, for one of its beasts): each with its points, its colours (the coat's under its
  root), its width, strands and spread, and the two skin bones under its root with their blend.
  Baking resolves it onto the model (`hair::coat`) as a groom with no scalp: no ellipsoid, no
  cover, each lock's strands moving with its own bones (a strand point carries its root bone, the
  bone it blends towards and the weight), so a coat follows the skin as it bends. It is stored,
  grown and drawn as hair is; its `detail` (the size whose height on screen sets the share drawn)
  is larger than a head's, since its fewer strands each stand for many hairs, and its points are
  spaced wider (`segment`), as its locks are short and straight. A coat of more strands than the
  engine grows (`groom::MAX_STRANDS`) is refused rather than grown without its last locks.
- **Loose cloth is simulated, presentation only.** A recipe's `cloth` pieces (tubes: sleeves,
  hakama legs, skirts, coat tails as arcs; strips: sash, belt, scarf and headband tails, flaps,
  tabards) bake into panels of particles. Pins (the rows at the attached edge) are skinned exactly
  like the body surface under them, so they follow it; the rest is small-step XPBD in world space
  (`cloth::ClothState`, fixed 1/120 s substeps, one pass each): distance constraints for stretch,
  shear and bending, long-range attachments to the pins (no sag however few iterations), a reach
  around where skinning alone would put each particle (so no motion can tear it off), capsules
  derived from the skeleton and the surface skinned to each bone (sized to the clothes, never one
  a particle starts inside of) and gear: recipe parts flagged `"collider": true` (a sword, a
  gourd, a pouch), each its exact shape riding its bone (a capsule, an oriented rounded box, an
  ellipsoid), resolved last so they win; a thin box (a blade) is two-sided, each particle keeping
  to the side it bakes on, so cloth between the body and a sword stays there however fast it
  moves (the bake reports cloth that starts inside gear or passes through a blade at rest),
  gravity, drag against the air (character velocity, wind) and
  damping; a teleport starts over. Each frame the state writes the cloth's vertices (two sides,
  normals and tangents recomputed, so detail maps still work), which the renderer uploads to a
  per-draw vertex buffer and draws unskinned in every pass (shadows, AO prepass, outlines);
  without a state the same vertices are skinned like the body. It runs on the CPU in Rust (in the
  browser as WebAssembly) for the figures near the viewer; nothing of it reaches the simulation.
- **A rope is a model laid along a path** (`integra_model::rope`): a tube of 144 rings with maps of a
  three-strand hemp cord computed from the shape of a laid cord, every vertex a cloth vertex of a piece
  nothing simulates (`Cloth::unsimulated`). Whoever draws one says where it runs this frame, a point
  and a radius a ring, and `rope::lay` writes its vertices where a garment's `ClothState` would write
  its own: carried along the path without twisting (so no ring turns against the last), the lay kept to
  the cord's own length and tied to the path's first end, inside a unit sphere the instance's transform
  scales back out. So a rope whips, sags and parts by the rule its game gives it, and is lit, shadowed
  and occluded as anything solid; it costs a cloth instance's upload (1296 vertices), a draw, and no
  simulation.
- **Skinning keeps volume.** Linear blending pinches shoulders and elbows and dual quaternions
  bulge them; every vertex instead turns by its bones' blended rotation about its own *centre of
  rotation* (Le & Hodgins 2016), baked as a vertex attribute from the weights of the surface
  around it (hair cards from their own strips). Joint weights of the imported body are refined
  into smooth bands, and clothes take the weights (and centres) of the skin they are worn on, so
  they stay over it. Bones go to the GPU as rotation + translation (half a matrix). `integra model
  deform` measures strain, volume and poke-through per joint over the range-of-motion poses.
- **Posed as often as it is seen.** Animated models are posed by an `integra_model::Cadence`:
  every frame when near and in sight, less often when further or out of sight. Between poses they
  are drawn as last posed, moved with their body. Skinning and cloth reach the renderer as
  `Shared` buffers with a stamp, so a model not posed again is neither copied nor re-uploaded
  (`Pose::skinning_into`, `Pose::set_model_space`).
- **Bake offline, ship assets.** `integra model pack` writes each character as a versioned,
  content-hashed binary (quantised mesh with centres of rotation and hair, skeleton, materials, JPEG/PNG maps; ~3.5 MB) and only
  bakes recipes whose files changed; the browser fetches them by how soon it needs them
  ([*Loading*](loading.md); cached for good) and makes one ready on a worker (decoding it and its maps, growing
  its strands: half a second or so of CPU; the maps' mip chains are made on the GPU at upload) where baking took ~3.5 s of blocked main thread. A dev build (`BAKE=1 scripts/build-web.sh`, feature `bake`) still bakes recipes in the
  browser (with `?bake`, or when no assets are served) for quick iteration.
- **Presentation only.** Models never enter the simulation (no determinism requirement, `sin` is
  fine); the server and the rules never bake anything.
