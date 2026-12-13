//! **Presentation**: what drivers that draw a world or measure what a player sees ask of a game,
//! besides its simulation. Where an actor is and what it controls ([`Presented::actor_position`],
//! [`Presented::actor_entity`], [`Presented::disturbance`]: for measuring prediction and following
//! an actor through a recording), the values and pictures its UI shows ([`Presented::ui_values`],
//! [`Presented::ui_images`]: for laying UI out headlessly) and the land to draw
//! ([`Presented::scenery`], [`Presented::backdrop`]).
//!
//! Presentation only: none of these touch the simulation, and every method has a neutral
//! default.

use crate::game::Game;
use crate::id::{ActorId, EntityId};
use crate::math::{Aabb, Vec3};
use crate::world::World;
pub use integra_surface::{Pattern, Rgb, Weathering, WeatheringPatch};

/// What drivers that draw a world or measure what a player sees ask of a game: see the
/// [module docs](self).
pub trait Presented: Game {
    /// Where an actor's avatar is, for measuring prediction corrections. The default: unknown,
    /// so nothing is measured.
    fn actor_position(_world: &World, _actor: ActorId) -> Option<Vec3> {
        None
    }

    /// The entity an actor controls (its avatar), for tools that follow an actor through a
    /// recording or show what of it the client got wrong (`integra trace --actor`, `integra
    /// predict`). The default: unknown.
    fn actor_entity(_world: &World, _actor: ActorId) -> Option<EntityId> {
        None
    }

    /// A value that changes whenever something the actor could not predict acts on it (being
    /// hit, say): corrections that coincide with a change are not counted as mispredictions.
    fn disturbance(_world: &World, _actor: ActorId) -> u64 {
        0
    }

    /// What the game's UI shows an actor: the values its integra-ui documents bind (health,
    /// cooldowns, ...), as JSON, for tools that lay UI out headlessly. With `preview`, a scripted
    /// sequence at that many seconds, if the game has one, so a tool can see every state. The
    /// default shows nothing.
    fn ui_values(_world: &World, _actor: ActorId, _preview: Option<f32>) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// The pictures the game's UI documents show an actor that the game draws itself (an
    /// integra-ui `image` node: a minimap), for tools that lay UI out headlessly. The default:
    /// none.
    fn ui_images(_world: &World, _actor: ActorId) -> Vec<UiImage> {
        Vec::new()
    }

    /// A world's static geometry as boxes to draw, for tools that render it headlessly
    /// (`integra model scene`). The default: none.
    fn scenery(_world: &World) -> Vec<SceneryBox> {
        Vec::new()
    }

    /// Land to draw around and beyond a world's play space, seen from afar (a valley far below a
    /// play space up in the air, mountains around it), for clients and tools that render the
    /// world. The default: none.
    fn backdrop(_world: &World) -> Option<Backdrop> {
        None
    }
}

/// Generated land drawn around a world ([`Presented::backdrop`]): a terrain recipe and a seed, placed
/// in the world, seen only from afar. Presentation only: nothing collides with it, no rule reads
/// it, and every process regenerates the same land from these values (nothing is sent).
#[derive(Clone, Debug)]
pub struct Backdrop {
    /// The terrain recipe, as the drawing tool reads them (integra-terrain JSON).
    pub recipe: &'static str,
    /// A JSON merge patch over `recipe` (`Null` for none).
    pub patch: serde_json::Value,
    pub seed: u64,
    /// Where the map's origin (its centre at height 0) is drawn, in world coordinates.
    pub offset: Vec3,
    /// The files the recipe's prop layers name as their `model`, by that path.
    pub files: fn(&str) -> Option<&'static str>,
    /// Props further than this from the camera are not drawn (the ground's colour stands in for
    /// them), metres. Landmarks are drawn at any distance.
    pub prop_range: f32,
    /// The air it asks for instead of the world's own, where it asks: haze density per metre at
    /// height 0 (land seen across kilometres wants less than a valley seen across hundreds of
    /// metres) and the height the low mist lies on (where its density is the lighting's own;
    /// for land far below the play space, its valley floor).
    pub haze: Option<f32>,
    pub mist_height: Option<f32>,
    /// The play map it meets at the map's edge, if it lies around one rather than far below.
    pub meets: Option<Meeting>,
    /// What stands in it to be seen from the play space (a shrine on a far peak, a lighthouse).
    pub landmarks: Vec<Landmark>,
    /// Water falling off its cliffs, drawn over the ground.
    pub falls: Vec<Fall>,
    /// Distances from the play space (from `meets`' bounds, else the origin), metres, beyond
    /// which the ground is drawn with two and then four times coarser cells.
    pub coarser: [f32; 2],
}

/// The play map a backdrop meets at its edge ([`Backdrop::meets`]): inside `bounds` the play map
/// draws the ground and the backdrop lies just below it, out of sight; outside, the backdrop's
/// own land rises out of the map's rim over `band`, so the two meet without a seam.
#[derive(Clone)]
pub struct Meeting {
    /// The play map's ground, world `[x0, z0, x1, z1]`.
    pub bounds: [f32; 4],
    /// The play map's ground at a world point inside `bounds`: its height (world) and its colour
    /// as drawn (linear RGB).
    pub ground: std::sync::Arc<dyn Fn(f32, f32) -> (f32, [f32; 3]) + Send + Sync>,
    /// How far out from the map's edge the backdrop's own heights and colours take over, metres.
    pub band: f32,
    /// How far below the map's ground the backdrop lies under it, metres.
    pub sink: f32,
    /// What tells one play map from another (its seed and level, say): two meetings with the
    /// same key and bounds meet the same ground.
    pub key: u64,
}

impl std::fmt::Debug for Meeting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meeting")
            .field("bounds", &self.bounds)
            .field("band", &self.band)
            .field("sink", &self.sink)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

/// Something standing in a backdrop for the play space to see ([`Backdrop::landmarks`]): one prop
/// of the scatter layer `layer` of the backdrop's recipe (which scatters none of its own), set
/// where `footing` finds within `reach` of `at`.
#[derive(Clone, Debug, PartialEq)]
pub struct Landmark {
    pub layer: String,
    /// World `[x, z]`.
    pub at: [f32; 2],
    pub footing: Footing,
    /// How far from `at` the footing is looked for, metres.
    pub reach: f32,
    pub scale: f32,
    /// Turned this share of a full turn (0..1) about +Y; on a cliff, from facing down it.
    pub turn: f32,
}

/// Water falling down a backdrop's steepest ground ([`Backdrop::falls`]): a ribbon from the top
/// of the steepest ground within `reach` of `at` down along the fall line until the ground levels
/// out, with a landmark of the layer `plume` (spray, mist) where it lands, if given.
#[derive(Clone, Debug, PartialEq)]
pub struct Fall {
    /// World `[x, z]`.
    pub at: [f32; 2],
    /// How far from `at` the cliff is looked for, metres.
    pub reach: f32,
    /// Its width at the top, metres (it spreads as it falls).
    pub width: f32,
    /// Its colour, `#rrggbb`.
    pub color: String,
    pub plume: Option<String>,
    /// The plume's scale.
    pub plume_scale: f32,
}

/// Where a [`Landmark`] stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footing {
    /// On the ground at `at`.
    Ground,
    /// On the highest ground within reach.
    Peak,
    /// At the top of the steepest ground within reach, facing down it.
    Cliff,
}

impl Backdrop {
    /// Whether `other` draws the same land in the same place (`files` aside).
    pub fn same_land(&self, other: &Backdrop) -> bool {
        let meets = |m: &Option<Meeting>| m.as_ref().map(|m| (m.bounds, m.band, m.sink, m.key));
        self.recipe == other.recipe
            && self.patch == other.patch
            && self.seed == other.seed
            && self.offset == other.offset
            && meets(&self.meets) == meets(&other.meets)
            && self.landmarks == other.landmarks
            && self.falls == other.falls
    }
}

/// A box of a world's static geometry as tools draw it ([`Presented::scenery`]). Presentation only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneryBox {
    pub bounds: Aabb,
    /// Linear RGB albedo.
    pub color: [f32; 3],
    /// Perceptual roughness, 0..1.
    pub roughness: f32,
    /// What its faces are made of (drawn to one standard: integra-surface).
    pub pattern: Pattern,
    /// The pattern's module in metres (a stone, a course, a board's width).
    pub scale: f32,
    /// 0..1: how rounded and weathered its edges and surface are.
    pub wear: f32,
}

/// A picture a game draws for its UI ([`Presented::ui_images`]): the `image` nodes naming `name` show
/// it. Presentation only.
#[derive(Clone, Debug, PartialEq)]
pub struct UiImage {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// sRGB RGBA8, straight alpha, rows top to bottom.
    pub rgba: Vec<u8>,
}
