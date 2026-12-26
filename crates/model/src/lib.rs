//! # integra-model
//!
//! Models as data. A model is a **recipe**: a JSON file of bones, materials, imported meshes
//! (glTF binaries: a sculpted body or creature, its morph targets, skin weights and textures),
//! shapes and SVG decals, that a person or a language model can read, diff and fix. Organic forms
//! start from an imported mesh; shapes are for hard, simple solids and detail. Baking turns it into one skinned mesh with its textures;
//! [`anim`] animates any humanoid recipe from motion capture (BVH import, retargeting onto the
//! skeleton, locomotion blending, foot IK). Nothing here needs a GPU, a window or a game.
//!
//! ```text
//! recipe.json ──load──► Model ──bake──► Baked { vertices, indices, skeleton, materials, atlas, textures, report }
//!   + includes                            │
//!   + decals/*.svg                        ├─► integra-render draws it; `integra model turnaround` shows it
//!   + meshes/*.glb (+ images)             └─► asset::write ─► .imodel (offline) ─► asset::read ─► Baked
//!   + hair (guide groups → cards)
//!   + cloth (pieces → pinned particle panels; simulated per instance by cloth::ClothState)
//!   + slung bones (gear kept out of the body per instance by sling::SlingState)
//!   (detail charts, mesh images and hair strand regions share one atlas: texture::AtlasPlan)
//! ```
//!
//! # Recipe format
//!
//! Units are metres. Y is up, the model faces **+Z**, its **left side is +X**, its feet stand at
//! y = 0. Colours are `"#rrggbb"` (sRGB). Unknown fields are errors. Every object may carry a
//! `"note"` string for the author.
//!
//! ```json
//! {
//!   "name": "Desert scout",
//!   "include": ["base/humanoid.json"],
//!   "resolution": 0.01,
//!   "bones": [ { "name": "hips", "at": [0, 0.95, 0] },
//!              { "name": "thigh.l", "parent": "hips", "at": [0.09, 0.9, 0], "mirror": true } ],
//!   "materials": { "skin": { "color": "#f1c9a5", "subsurface": 0.7, "roughness": 0.55 },
//!                  "metal": { "color": "#a7b0b8", "metalness": 1, "roughness": 0.3 } },
//!   "parts": [
//!     { "name": "thigh", "bone": "thigh.l", "mirror": true, "material": "cloth", "blend": 0.03,
//!       "shape": { "capsule": { "a": [0, 0, 0], "b": "shin.l", "r": 0.075, "rb": 0.06 } } },
//!     { "name": "belt", "bone": "hips", "op": "paint", "material": "leather",
//!       "shape": { "cylinder": { "a": [0, -0.03, 0], "b": [0, 0.03, 0], "r": 0.3 } } }
//!   ],
//!   "decals": [ { "name": "emblem", "svg": "decals/emblem.svg", "bone": "chest", "at": [0, 0.02, 0.12],
//!                 "facing": [0, 0, 1], "size": [0.08, 0.06], "materials": ["plate"] } ],
//!   "meshes": [ { "name": "body", "file": "base/body.glb", "morphs": { "female": 1, "muscle": 0.3 },
//!                 "textures": { "skin": "base/skin-female.jpg" } } ],
//!   "hair": { "material": "hair", "scalp": { "c": [0, 0.075, -0.006], "r": [0.095, 0.105, 0.112] },
//!             "groups": [ { "name": "crown", "at": "crown", "flow": "out", "lift": 0.6, "clump": 1 } ] },
//!   "cloth": [ { "name": "sleeve", "bone": "upper_arm.l", "mirror": true, "material": "cloth", "pin": 0.04,
//!                "shape": { "tube": { "a": [-0.02, 0.02, 0], "b": "forearm.l", "r": 0.07, "rb": 0.09 } } } ],
//!   "remove": ["included part, decal, mesh or cloth piece to drop"]
//! }
//! ```
//!
//! - **`include`**: recipes merged first, in order (paths relative to this file). Later files win:
//!   a bone or material with the same name replaces the earlier one, a part, decal or cloth piece
//!   with the same `name` replaces it in place, `remove` drops included ones by name.
//! - **`bones`**: `at` is the joint in the rest pose: a point in model space, another bone's joint
//!   (`"chest"`), or an offset from one (`{"joint": "chest", "offset": [0, 0.1, -0.09]}`, which
//!   follows that joint wherever a mesh's morphs put it). `parent` makes a tree (one root).
//!   `"mirror": true` on a `.l` bone adds its `.r` twin at mirrored x. `"slung": true`: gear hangs
//!   from it (its parts flagged `collider`, at its joint where the sling holds them), meshed apart
//!   from the rest, rigid on it, and kept out of the body when drawn (see [`sling`]). At most 48
//!   bones.
//! - **`materials`** (at most 24), physically based: `color` (albedo); `roughness` 0..1
//!   (default 0.8); `metalness` 0..1 (default 0);
//!   `subsurface` 0..1, light scattering under the surface, a soft warm terminator (skin ≈
//!   0.6–0.8); `sheen` 0..1, grazing velvet sheen of fabric; `anisotropy` 0..1, highlights
//!   stretched across strands (hair ≈ 0.6–0.9); `coat` 0..1, a thin clear layer over the
//!   surface with its own sharper lobe, `coat_roughness` (default 0.1): the tear film over eyes
//!   (≈ 1, 0.05–0.1: they take the eye light, a catchlight), the satin sheen of healthy skin
//!   (≈ 0.1, 0.45: more reads as sweat or plastic), varnish; `emissive`, glow as a multiple of `color`;
//!   `rim` 0..1, a stylised light along the lit silhouette (default 0.35); `outline`, the ink
//!   line colour (default: `color` darkened) and `outline_width` (multiple of the frame's line
//!   width, default 1; outlines are drawn only when the frame turns them on).
//!   `preset`: a physically plausible material by name (`cotton`, `canvas`, `linen`, `wool`, `silk`,
//!   `knit`, `leather`, `suede`, `rubber`, `rope`, `wood`, `lacquer`, `steel`, `iron`, `brass`,
//!   `bronze`, `gold`, `skin`, `hair`): defaults for the factors above that the material leaves
//!   out, and detail layers. `detail`: a list of detail layers (replacing the preset's), baked into
//!   its surface; see [`detail`] for every layer (`weave`, `knit`, `grain`, `wrinkles`, `brushed`,
//!   `scratches`, `variation`, `edge_wear`, `grime`, `quilting`, `stitches`, `seams`, `folds`) and
//!   its fields, e.g. `"detail": [{"weave": {"scale": 0.004}}, {"stitches": {"inset": 0.005}}]`.
//! - **`parts`**, applied in order:
//!   - `bone`: the bone that moves the part. **Points are offsets from that bone's joint**
//!     (`[x, y, z]`), or another joint by name (`"shin.l"`), or
//!     `{"joint": "shin.l", "offset": [0, 0.02, 0]}`.
//!   - `shape`, one of: `sphere {c, r}` · `ellipsoid {c, r: [x, y, z]}` · `capsule {a, b, r, rb?}`
//!     (with `rb`: a cone with round ends, good for limbs, fingers, hair spikes) ·
//!     `box {c, half: [x, y, z], round?}` · `cylinder {a, b, r, round?}` · `torus {c, major,
//!     minor}` (a ring in the XZ plane). `c` defaults to the joint.
//!   - `op`: `add` (default; union) · `subtract` (carve; the cut takes `material` if given) ·
//!     `intersect` · `paint` (recolour the surface inside the shape, no geometry: gloves, belts,
//!     stripes, soles).
//!   - `blend`: metres over which an `add`/`subtract` melts into what is there (0: a crisp seam).
//!     Blends between parts on different bones are also where the skin bends. Parts worn on an
//!     imported body (most of their surface within 3 cm of it) take the body's weights under
//!     them instead, so clothes and skin move as one; gear standing off it keeps its own (see
//!     [`deform`]).
//!   - `skin`: metres (0..0.03). The part is **worn on the imported body**: its surface is the
//!     body's own surface pushed out this far, kept inside the part's shape, which now only says
//!     where it is worn (a box from the collarbones to the waist is a fitted top; a rotated box or
//!     an ellipsoid makes a curved neckline or hem). Its cut edges are hems rounded over about the
//!     thickness; it covers the skin under it (culled), and moves with it. Layers nest: a top at
//!     0.003 under a vest at 0.01 under a breastplate at 0.02, each its own part, material and
//!     detail; carve necklines and armholes from them with `subtract` parts, add trims (binding,
//!     piping, straps) as `skin` parts a little thicker in narrow shapes. See [`skin`].
//!   - `rotate`: degrees about X, then Y, then Z, around the shape's centre. `shell`: hollow it,
//!     keeping a skin this thick. `clip: {c, half}`: keep only what is inside this axis-aligned
//!     box (`c` a point, as above): a band of a shell is a headband, the top of one a hair cap.
//!     `mirror`: also add the part mirrored to the other side (bone `.l` ↔ `.r`, x negated,
//!     rotation mirrored). `detail`: layers added (to its material's) on the surface this part
//!     decides, e.g. `[{"quilting": {"spacing": 0.03}}]` on a vest panel; `folds` on an `add` part
//!     are real geometry (compression folds near its ends). `collider: true`: gear that cloth
//!     cannot pass (a sword, a scabbard, a gourd, a pouch; a solid `add` part, not a torus), as
//!     its exact shape riding its bone; a thin box is two-sided (see [`cloth`]).
//!   - Detail patterns follow the part: along its axis (a capsule's `a`→`b`, else its bone towards
//!     its first child) and around it, the wrap closing at the back or underside. Seams (for
//!     `stitches`, `seams`) are where a surface meets another material, or another part of its
//!     material.
//! - **`decals`** (at most 8): an SVG projected onto the surface along `-facing`, `size`
//!   `[width, height]` metres centred on `at` (a point, as in parts), within `depth` metres in
//!   front of or behind it. `up` (default `[0, 1, 0]`) is the image's up. `materials` limits it
//!   to surfaces of those materials (default: all). `pixels` is the image's longer side (default
//!   256). `mirror` adds a flipped twin on the other side. SVG text is not drawn: use paths.
//! - **`meshes`**: imported meshes (glTF 2.0 binary, see [`gltf`] for the subset read), in the
//!   model's units and axes. `file` is relative to the recipe; a mesh with the same `name` as an
//!   included one replaces it. An entry with an included mesh's `name` and **no `file`** patches
//!   it instead: its `morphs`, `materials` and `textures` are set over the included ones, and its
//!   `hide`, `cull`, `texture_size`, `occlusion` and `grain` replace them if given (a face layer setting face morphs and
//!   brows on the body a body layer set up; it cannot change `skeleton` or `bones`).
//!   - `morphs`: morph target weights by name (applied at bake; joints follow the targets that say
//!     how they move them).
//!     Local anatomy and resting facial expressions use the same mechanism as body proportions;
//!     proxy surfaces need corresponding deltas in the asset to stay seated. Weights may be
//!     negative (extrapolation); authors should inspect combined targets in a turnaround.
//!     Separate named materials let a recipe tint one feature (e.g. an iris) independently of
//!     adjacent surfaces. Alternative proxy materials can be selected with `hide` and `materials`.
//!   - `skeleton` (default `true`): the mesh's joints become the recipe's bones (named as in the
//!     mesh, or renamed by `bones: {"mesh joint": "bone"}`), so parts and decals place themselves on
//!     the mesh's anatomy; recipe `bones` may add more under them. `false`: its joints bind by name
//!     to bones the recipe declares.
//!   - A mesh may carry a **coat** (`mesh.extras.groom` in its glTF: [`gltf::MeshGroom`]): locks
//!     rooted on its skin, made by the tool that made the mesh (a beast's fur), grown into strands
//!     at load as `hair` is and drawn the same way; each lock moves with the skin's bones under its
//!     root. A model has one groom: a recipe with `hair` takes no mesh that carries a coat.
//!   - `worn: "<mesh>"`: gear made for another mesh of the recipe at rest (boots shaped round the
//!     body's own feet: the game's `tools/characters/base/boots.py`). At bake every vertex moves as the body's
//!     surface nearest it moves under the body's morphs (one pair fits every build and both
//!     sexes) and takes the body's skin weights there (it needs no joints of its own and takes no
//!     `skeleton` or `bones`), and it covers the body: the body's triangles it encloses are
//!     dropped, as parts drop them. `paint` parts leave it alone and `skin` parts are worn on the
//!     body under it; parts still cover it (`cull`). Its untextured surface gets detail baked as
//!     SDF parts' does, its curvature and (with `occlusion`) what the meshes cast on it driving
//!     wear and grime.
//!   - `materials: {"mesh material": "recipe material"}` (default: the same name). A material the
//!     recipe defines tints the mesh's texture so its average becomes the material's `color`
//!     (a character's skin tone) and its `roughness`, `metalness` and `subsurface` replace the
//!     mesh's own; one it does not define is made from the mesh's. `textures:
//!     {"mesh material": "image.jpg"}` swaps a material's base colour image (PNG or JPEG).
//!   - Skin weights near the humanoid rig's shoulders, elbows, wrists, hips, knees and ankles
//!     (bones named as [`anim::humanoid`] names them) are refined at bake: the top of the
//!     shoulder stays with the clavicle, and the bands where limbs bend are smoothed, so joints
//!     round off instead of squaring.
//!   - Textured vertices sample the model's [`Textures`] (each image packed into its own region).
//!   - Parts act on the mesh as on SDF surfaces: **parts cover it** (`cull`, default on): mesh
//!     triangles inside the parts' field are dropped and what remains under their surface is
//!     pulled inwards by the cull margin (`"cull": 0.012`, metres), so tight clothes never show
//!     skin through when both move; `"cull": false` keeps every triangle. `paint` parts recolour
//!     it (cut crisply along their edge, the paint's flat material replacing the texture), and
//!     decals land on it. `texture_size` caps its textures' longer side.
//!   - `hide: ["mesh material"]`: leave out that material's triangles (a proxy the recipe draws
//!     another way, or selecting among alternative fitted proxies).
//!   - `occlusion` (0..1, default 0) bakes ambient occlusion from the mesh itself into its
//!     textures (an armpit, the navel, between the fingers), and `grain: {"scale", "depth"}`
//!     (metres) fine bumps into its normal map (skin's texture): see `surface.rs`.
//! - **`cloth`**: loose garment pieces simulated at run time (see [`cloth`]): sleeves, hakama
//!   legs, skirts, aprons, coat tails, capes, sash, belt, scarf and headband tails. Each is a
//!   panel of particles about `spacing` metres apart (default 0.04) with a `name`, a `bone`
//!   (points are offsets from its joint, as in parts; the pins take the weights of the body under
//!   them on this bone's line), a `material` (presets and detail layers work as on any surface),
//!   `mirror`, and one `shape`:
//!   - `tube {a, b, r, rb?, arc?, facing?}`: rings around the line `a` → `b`, attached at `a`;
//!     `r`/`rb` a radius or `[side, front]`; `arc: [from, to]` degrees around (0 front, 90 the
//!     model's left) makes it open (`[100, 260]`: coat tails at the back);
//!   - `strip {along: [points], width, width_end?, facing?}`: a ribbon down a curve, attached at
//!     its first point, its face towards `facing` (default `[0, 0, 1]`).
//!
//!   `pin` (metres from the attached edge held to the body; default the first row), material-like
//!   behaviour: `stiffness` (stretch, 0..1, default 1), `shear` (0.5), `bend` (0.15: silk 0.02,
//!   canvas 0.3, leather 0.6), `drag` (0.5), `mass` (kg/m², 0.25), `thickness` (m, 0.004),
//!   `reach` (how far it may stray from where skinning puts it, per metre from the pins; 0.6),
//!   `damping` (1.5 /s), `gravity` (1). Cloth collides with capsules derived from the skeleton
//!   and the surface over each bone (the clothes included) and with gear (parts flagged
//!   `"collider": true`: swords, scabbards, gourds, pouches; see [`cloth`]), never with itself;
//!   keep pieces a centimetre off the parts under them at rest. Unsimulated (a renderer without the cloth
//!   state, `integra model turnaround --settle 0`) it is skinned like the body.
//! - **`resolution`**: voxel size (default 0.01, at most 0.5: scenery seen from afar bakes coarse).
//!   Features thinner than about twice this vanish.
//! - **`detail`**: surface detail baking, on when any material or part has a `preset` or `detail`
//!   layers: every untextured surface (SDF parts, painted mesh areas) gets UV charts in the
//!   model's texture atlas and baked normal (bevels and seams finer than the grid, plus layer
//!   relief), occlusion, colour, roughness and metalness. `{"texel": 0.0015, "ao": 1}` sets texel
//!   size (metres; coarsened to fit a 4096 atlas) and occlusion strength; `false` turns it off.
//!   `integra model bake --textures <dir>` writes the atlas to look at.
//! - **`hair`**: real hair, as **strands** grown at load from a groom of locks baked from guide
//!   curves (`"render": "strands"`, the default; `"strand": {"width", "per_lock"}` set their width
//!   at the root in metres and how many grow per lock), or as **hair cards** (`"render": "cards"`:
//!   textured strips with strand alpha). Prefer it to SDF hair parts. A later file's `hair`
//!   replaces an included one whole. Strand hair is **pressed under** what the head wears (parts
//!   on the hair's bone: a headband, its plate, a mask), smoothly, rising out again past it, and
//!   rests on what is worn elsewhere (a collar, a scarf); locks entirely under it (a beard under a
//!   mask) are left out. A hood (a `skin` part on the hair's bone over the crown) lets nothing pass
//!   over it: every lock goes under, `over` or not, so only what shows past it is grown. Hand-placed locks may lie close to the skull (strands are kept just off
//!   the head's skin, not off the scalp's ellipsoid), and roots sit on the skin. See [`hair`].
//!   - `material`: a recipe material (roughness, anisotropy; `subsurface` is light through the
//!     strands). `bone` (default `head`): points are offsets from its joint. `root`, `tip`:
//!     colours along the strands (default: the material's colour, darker at the root).
//!   - `scalp: {c, r, hairline?, cap?}`: an ellipsoid around the skull (centre offset, radii); it
//!     is grown at bake until the head mesh inside the hairline fits, and locks are also kept out
//!     of the body itself. `hairline: [front, side, back]` in degrees of elevation above `c`
//!     (default `[30, 12, -40]`; under a headband ≈ `[22, -8, -35]`). `cap` (default true): a
//!     dense short-hair layer over the scalp so no skin shows between locks (on the skin, and
//!     pressed under a band with the hair).
//!   - `texture: {strands?, frizz?, size?}`: the generated strand texture (strands per card,
//!     default 60, up to 160; fine waviness 0..1, default 0.15; texels along a strand, default
//!     1024, up to 2048). Strand directions are combed across neighbouring cards at bake, so the
//!     highlight runs as one band; calm masses (low `lift` and `messy`, one card per lock,
//!     overlapping locks) read as hair, short shingled or crossed cards as fur.
//!   - `groups`, each with a `name` and exactly one of:
//!     - **patch** `at` (a direction from the scalp centre: a vector or `top`, `front`,
//!       `crown`, `back`, `nape`, `left`, `right`, `temple.l/.r`, `side.l/.r`) with `radius`
//!       (degrees, default 30) and `count` locks, which go `flow` (a vector, a name, or `out`;
//!       default `down`), rising `lift` (0 flat on the scalp … 1 standing straight out; default
//!       0.2), `length` metres (one value or `[min, max]`, default 0.1);
//!     - **tail** `along: [[x, y, z], …]` (a ponytail, a bundle): `count` cards around the curve,
//!       `thickness` metres from it (default 0.03);
//!     - **locks** `locks: [[[x, y, z], …], …]`: hand-placed curves (long bangs, a stray lock),
//!       each smoothed through its points and kept at their resolution (10 to 32 segments).
//!   - Shared by all: `width` at the root (default 0.03), `taper` 0..1 (1 ends in a point,
//!     default 0.6), `clump` 0..1 (strands gather into points: > 0.7 makes spikes, default 0.3),
//!     `gravity` 0..1 (droop; default 0.3, spikes 0), `curl` 0..1 (waves), `messy` 0..1
//!     (randomness, default 0.3; ≥ 0.25 adds stray fly-aways), `cards` 1–4 crossed strips per lock
//!     (default 1, spikes 2), `volume` (an inner dense layer; default on for patches and tails),
//!     `bone` (the tips follow it, for secondary motion), `root`/`tip` colours, `mirror` (also
//!     the group mirrored to the other side), `seed`, `over` (strand hair: the locks pass over
//!     what the head wears, bangs falling over a band, instead of under it; default: tails over,
//!     the rest under), `density` (strands per lock as a multiple of the hair's: small locks such
//!     as a beard's want fewer, default 1).
//!   - Recipes for the four styles to start from: spiky (`at: crown, flow: out, lift: 0.6,
//!     clump: 1, taper: 1, length: [0.12, 0.18]`), swept back (`at: [0, 0.8, 0.6], flow: back,
//!     lift: 0.1, length: [0.2, 0.28]`) with a tail, a crop (many short locks, `lift: 0.25`), long
//!     bangs (`locks`). A generated character can combine them: hand-placed locks (a walk over the skull, then a fall under gravity), a tail and a beard
//!     rooted on the face's skin.
//! - **`keep`**: `{"hair": true, "parts": ["name", …]}` makes the recipe an **attachment**: only
//!   its hair and the parts named (with their mirrored copies) are baked, with the images and
//!   decals they use. The rest still shapes them (the hair is pressed under the gear and kept off
//!   the body, `skin` parts are worn on the body) and the skeleton is the whole recipe's, so an
//!   attachment of a character's layers (its hair, a mask) is drawn over a model of the same
//!   layers posed by the same bones. Its cloth is not baked.
//! - **`far`**: `{"from": 30, "strands": 0.015}` gives it a **far level of detail** (see [`far`]):
//!   its surface simplified over its own vertices to within half a pixel at `from` metres on a
//!   1080-line screen, which the renderer draws instead wherever it strays under half a pixel
//!   (no switch to see); `strands` is the least share of its strand hair drawn far off (a coat as
//!   a few wide strands; the renderer's own least if not given). For what has many triangles and
//!   is seen from afar: a boss on its perch, a beast across a field.
//! - **`scale`**: `2.0` bakes the whole model twice as big, uniformly (its surface, hair cards and
//!   skeleton; [`Model::scale`]): a giant made from a life-size body (the human mesh, its morphs
//!   and the gear fitted to it), posed by the same clips (their roots move in leg lengths) with
//!   its feet still at y = 0. 0.1 to 10, the last file's wins; not with cloth, strand hair or
//!   slung gear.
//!
//! # Baked vertices
//!
//! Every [`Vertex`] has a position, normal, tangent, atlas `uv`, four bone joints and weights,
//! decal coordinates and a **centre of rotation** (`centre`, see [`deform`]): the point it turns
//! about when its bones blend, baked for SDF surfaces, imported meshes and hair cards alike (worn
//! surfaces take the skin's). `material` packs the material index (bits 0–7), the decal index
//! (8–15, [`bake::NO_DECAL`] for none) and flags: [`bake::TEXTURED`] (bit 16: sample the model's
//! textures), [`hair::HAIR`] (bit 17: a hair card; its decal fields hold strand data),
//! [`bake::DETAIL`] (bit 18: baked detail, whose colour map multiplies the material colour) and
//! [`cloth::CLOTH`] (bit 19: a cloth vertex; these and their triangles come last, and
//! [`Baked::cloth`] says how a [`cloth::ClothState`] moves them).
//! [`asset`] stores all of it (format version [`asset::VERSION`]).
//!
//! Baking reports what an author cannot see from the JSON: parts that decide no visible surface
//! (nor paint any mesh), decals that land on nothing, vertex, triangle, culled-triangle, hair
//! card and cloth particle counts, detail charts and texels. `integra model turnaround` renders a recipe from four
//! sides, which is how an author (an agent included) checks the result.

pub mod anim;
pub mod appeal;
pub mod asset;
pub mod bake;
pub mod cadence;
pub mod cloth;
pub mod decal;
pub mod deform;
pub mod far;
pub mod detail;
pub mod gltf;
pub mod hair;
mod imported;
pub mod math;
pub mod pose;
pub mod recipe;
pub mod rope;
pub mod scan;
pub mod sdf;
pub mod skin;
pub mod sling;
mod surface;
pub mod texture;
pub mod tiers;
pub mod unwrap;
mod weights;

pub use anim::{ActionLayer, ActionSet, ActionSpec, Fit, Gait, GaitStyle, Heading, KeyframeFile, Motion, Moveset, Rig};
pub use bake::{Baked, Report, Textures, Vertex, bake, bake_file};
pub use cadence::{Cadence, Owed};
pub use decal::Atlas;
pub use gltf::{MeshAsset, parse_glb};
pub use math::{Quat, Rigid, V3};
pub use pose::Pose;
pub use recipe::{Error, FileSet, Files, Material, MeshInstance, Model, Skeleton, load};
pub use texture::{AtlasLayout, AtlasPlan, RegionId};
