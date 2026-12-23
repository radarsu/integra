# Surfaces: one vocabulary, one standard

`crates/surface`'s `Pattern`: the one vocabulary content names a face's material by and the standard the renderer draws it to.

What a face is made of is a `Pattern` (`crates/surface`): paving, masonry, planks, rock,
plaster, tiles, thatch… Content names one (a game's `SceneryBox`, a town's or a structure's
material) and the renderer draws it, and both use that one type: a name that is not a pattern
fails where the content is read, never falls back to another look. Every dressing is written
once, in `crates/render/src/shaders/dress.wgsl`, and drawn in the frame of the face it is on: a box's,
a building mesh's (`Shading::Built`), or, for surfaces in world space (the ground, matter), the
world seen along each axis (`dress_world`). So the rock of a cliff is the rock of a box of
`rock`, not a second rock that can drift from it.

Every dressing is held to one standard (the crate docs of `crates/surface` and the head of
`dress.wgsl` spell it out): macro tone over metres, the pieces at the module, joints as lines of
a width in metres filtered over the pixel, micro detail (grain, crystals) in absolute metres
down to millimetres, never scaled with the module, and weather by orientation and wear. The
GPU test `materials_hold_the_standard` (`crates/render/src/regression.rs`) renders every
dressed pattern on a box and on a building's face, and the ground's layers, from arm's length,
and fails a surface whose detail drops under its floor or a pattern whose bigger module is a
blur of its smaller one; a new pattern cannot be added without floors there.

The noise all of it is drawn from is read, not hashed (`crates/render/src/baked.rs`): the lattice of
random values under every octave and every cell pattern is two layers of a 256² texture, written
once when the renderer is made, and a pixel interpolates between its points as it would between
hashed ones. A pattern therefore repeats every 256 cells of its noise, and is as smooth and as crisp
at any distance. A material draws its noise from `common.wgsl`'s `noise`, `fbm` and `cells` (never a
hash of its own per pixel) and skips it where its weight is zero.

Over the dressing go its **weathering**'s layers (`Weathering` in `crates/surface`; dress.wgsl
`weather`): each building and piece its own tone, value, hue and age within its material's
colour; worn arrises (a box's edges, a building mesh's face edges, `BuiltVertex::height` and `ends`); dirt and
damp rising from the ground; moss and lichen on faces turned up or from the sun, or bleaching and
drifted sand; streaks under top edges. Strengths are data, a town's own and a material's
(`"weathering"` in a settlement recipe), interned once in the renderer's weathering table
(`Renderer::weathering`) and named by an `Instance` or a `BuiltVertex`; nothing in the renderer
knows a biome. Far away every dressing settles into its average tone and roughness rather than
shimmering. On top, **decals** (`Renderer::add_decals`, `decals.rs`): boxes projected through the
static surfaces they overlap (stains, cracks, posters and ofuda, signs, crests, worn patches,
dirt, soot, a shore's wet band), drawn procedurally, the nearest binned into a grid round the
camera so a pixel reads only its cell's; `Tier::High` only.
