//! **Effects as data.** A game's skills, projectiles, impacts and bosses are drawn from effect
//! files (`data/vfx/effects/<name>.json`), not from code: each a list of layers, each layer a
//! window of the effect's life and a role, and one of
//!
//! - **sprites**: an emitter (a burst, a rate, so many a metre travelled) of flipbook frames from
//!   the VFX textures, or of the renderer's procedural sprites (glows, puffs, sparks, flames, blazes,
//!   bolts), each moving in closed form (velocity, gravity, drag, a vortex, a pull, a wander) with
//!   its size, alpha, colour, glow and erosion over its life, and (a procedural sprite) a **trail**:
//!   a ribbon along its own past path, an explosion's streamers;
//! - **ribbon**: a strip along where the effect's origin was (straight, swaying like a serpent, or
//!   coiling round it), or from it to its target (a straight `line`, or an `arc`: lightning, jagged,
//!   re-rolled and forked), with a scrolling, eroding material;
//! - **mesh**: a parametric shape (sphere, tube, band, dome, spiral, disc, crescent) placed in the
//!   effect's frame, growing, spinning and revealed over its window, with a material;
//! - **debris**: real meshes thrown out (the library's scanned pieces of stone and wood, `data/vfx/debris/`),
//!   each flying, tumbling, bouncing on the ground the effect stands on, settling and dying without
//!   a pop, drawn as the scene's own textured meshes (`crate::debris`);
//! - **light**: a point light over its window;
//! - **fog**: a ball of smoke, dust or glowing mist filling the air over its window (radius,
//!   density and glow by curves), put into the renderer's volumetric light (`FogBlob`), played
//!   where the renderer has it ([`Output::draws_fog`]), a layer marked `"without": "fog"` standing
//!   in where it has not;
//! - **volume**: a body of gas marched through per pixel (`integra_render::VfxVolume`: a ball, a
//!   column, a cone of breath, a ring), played where the renderer draws volumes
//!   ([`Output::volumetric`]), a layer marked `"without": "volumes"` standing in where it does not;
//! - **decal**: a mark projected onto the ground where the effect meets it (a scorch glowing with
//!   embers as it cools, fissures, frost, a wet patch, a splatter: `integra_render::Decal`), fading in, holding
//!   and fading out by curves, played where the renderer draws decals ([`Output::draws_decals`]),
//!   a layer marked `"without": "decals"` (a disc mesh) standing in where it does not.
//!
//! A ribbon's, a mesh's or a trail's material glows through its ramp, or is a body lit by the
//! scene as much as its `lit` says (a rock shell, an ice spike, a sheet of water: the sun through
//! its shadows, the sky, the local lights, by its normal tilted by its channel's `relief`).
//!
//! An emitter may spawn on the skinned **body** the effect plays on (`"shape": { "body": "surface" }`
//! or `{ "body": "bones", "bones": [...] }`: [`Instance::body`], `crate::body`), its particles
//! following the body or left behind in the world.
//!
//! A sprite emitter, a ribbon or a mesh may be a **distortion** (`distort`: a strength): it shows
//! nothing of its own but bends what is behind it by its height's slopes (heat haze, a
//! shockwave's front, a warp), where the renderer's distortion is on.
//!
//! **Effects are made of effects.** A file may declare **params** and name them (`"$name"` for a
//! value whole, `"=heat * 2"` for arithmetic), and a layer may **use** another effect
//! (`{ "use": "spark-shower", "with": { "count": 36 } }`): that effect's layers are laid in its
//! place, fitted to this effect's size (`expand.rs`: every length and place of them, exactly as
//! the used effect played that many times as big; the `use` may say what each of them is for
//! here, `roles`). So an effect is composed from parts with a
//! few meaningful numbers, not written out as rows of raw ones. Colours are written as an author
//! says them ([`Color`]: linear RGB, an sRGB hex, a black body's temperature), curves may be
//! easings, and every angle is in degrees.
//!
//! [`Library::parse`] reads the files with every name resolved (a misspelt field or name is an
//! error naming the effect and the layer and saying what was meant; [`Library::parse_all`] lists
//! every one, for a tool); [`play`] turns an [`Instance`] (an effect, a seed, an age, where it
//! is, where it was) into renderer primitives ([`Output`]). A layer's curves run once over its
//! window, or again and again over its `period` (how one that never ends moves: an aura's light).
//! Nothing is kept between frames: every
//! particle is a function of the seed, its index and the age, so an effect looks the same on every
//! client, in a replay and at any frame rate. The exception is a **simulated** sprite layer
//! (`simulate`, `sim.rs`): its particles are kept and stepped at a fixed rate where the renderer
//! simulates, so they collide, rest, ride authored air and spawn other layers' particles where
//! they hit or die; stepped from the layer's start, it too is the same however its age is reached.
//!
//! A flipbook emitter is made into a record (`integra_render::VfxEmitter`: what it spawns, how its
//! particles move, its curves in a row) and every sprite is that record's: expanded here into
//! [`Output::sprites`], or, with [`Output::compact`], handed to the renderer as it is, which
//! expands it on the GPU at `High` (`integra_render`'s `vfx_emit.rs`). Procedural sprites and
//! distortions are made here as before.
//!
//! **Quality is part of the format.** Each layer's role (a [`Role`], or shares of several:
//! [`Roles`]) says what a lower quality may leave out ([`Quality::keeps`]; a layer may also say
//! outright which qualities draw it, `at_least` and `below`): gameplay is always drawn, identity thinned at the lowest, cosmetic
//! halved at medium and dropped at the lowest; what is thinned is thinned evenly, the rest standing
//! in for it (thicker, brighter), so an effect keeps its look. An instance's own `keep` (the
//! significance budget's: the client's, weighing every instance playing by whose it is, how near
//! and how big, and by what each costs where it is in its life, [`bake`]) thins its identity and cosmetic layers
//! further, never its gameplay ones.
//!
//! **What it costs** is measured on the CPU ([`measure`]: counts and the screens' worth of the
//! picture it covers, as the renderer's fill budget counts it) and turned into milliseconds on a
//! quality's reference GPU by lines fitted to timings of each thing alone ([`GpuModel`]), so a tool can
//! report it and a test can hold every effect file to a budget without a GPU. **What is likely wrong with it** is found
//! from the data alone ([`lint`]): the mistakes an author who cannot see the result makes, each with
//! what to change. With the `schema` feature, `schema()` is the JSON Schema of an effect file and
//! `fits_schema` checks a file against it.

mod body;
mod color;
mod cost;
mod curve;
mod debris;
mod eval;
mod expand;
mod expr;
mod format;
mod inputs;
mod library;
mod sim;
mod lint;
#[cfg(feature = "schema")]
mod schema;
mod textures;
mod weight;
#[cfg(test)]
mod tests;

pub use crate::body::{BODY_SHAPES, Body, BodyShape};
pub use crate::color::{Color, Gradient, Paint, blackbody};
pub use crate::cost::{
    AHEAD, Baking, Budget, Cost, CostCurve, Draws, FLIGHT, Gpu, GpuModel, MARCH_STEPS, March, Ms, NEAREST, Price, REFERENCE, REFERENCE_FOV, SAMPLES,
    bake, grown, measure, particle_weight, pixel_steps, span,
};
pub use crate::curve::{Curve, EASES, Range};
pub use crate::debris::{DEATHS, Death, DebrisLayer, Piece};
pub use crate::eval::{Instance, Output, Quality, lasts, lasts_until, play};
pub use crate::expand::{Param, nearest, unknown, uses_of};
pub use crate::expr::FUNCTIONS;
pub use crate::inputs::{Formula, INPUT_FIELDS, Input, Inputs, MOST_INPUTS, Value, Values};
pub use crate::format::{BeatFile, KINDS, Measure, Role, Roles, Without};
pub use crate::library::{
    Beat, DIRECTIONS, DecalLayer, Direction, Driven, EMITTER_SHAPES, Effect, EffectId, Emitter, FogLayer, Frames, Layer, Library, LightLayer,
    Look, MARKS, MESH_SHAPES, MeshLayer, Named, RIBBON_SOURCES, Ribbon, RibbonSource, SPRITES, Seen, ShapeKind, Sources, Texture, Trail,
    VOLUME_SHAPES, VolumeLayer, What, named_layers, names,
};
pub use crate::lint::{Finding, Severity, lint};
pub use crate::sim::{Collide, Event, FLOWS, Flow, HITS, Hit, Kept, MOST_IN_FRAME, MOST_IN_POOL, Run, STEP, Sim, Sims, curl, flight, most_in_frame, most_in_pool};
#[cfg(feature = "schema")]
pub use crate::schema::{fits_schema, schema};
pub use crate::textures::{Decoded, Layers, bc7_file, layers_of};
pub use crate::weight::{CROWD, HEAVY_ALWAYS_MS, HEAVY_MS, Plays, Scales, Thing, Weight};
