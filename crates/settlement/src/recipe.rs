//! Settlement recipes: everything a town is, as JSON a person or a language model writes, reads,
//! diffs and patches. See the crate documentation for the format; the types here are that
//! format, field for field. Unknown fields are errors, every object may carry a `"note"`.

use std::collections::BTreeMap;

use integra_kernel::{Pattern, Weathering, WeatheringPatch};
use integra_math::hash::Fnv64;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A whole town: its centre, roads, districts, buildings, landmarks, what is gathered where and
/// what it is made of.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub core: Core,
    /// How far the town reaches from its core, metres along its roads (off-road ground counts
    /// [`Planning::offroad`] times its length).
    pub extent: f32,
    #[serde(default)]
    pub planning: Planning,
    /// Kinds of road, by name, from the most important (drawn and graded first).
    pub roads: Vec<RoadKind>,
    /// Roads laid by hand, in order, before any road the town grows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,
    /// Roads that leave the map: through the lowest passes.
    #[serde(default)]
    pub exits: Option<Exits>,
    /// What the town is laid out within and around ([`Structure`], [`crate::structure`]): its
    /// edge round the core, following the land, walled where the land does not close it, gated
    /// where its roads cross it, and ring streets inside it joining its roads in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<Structure>,
    /// How the street network grows, pass by pass: places that want a road, joined to the
    /// network by the cheapest way.
    #[serde(default)]
    pub growth: Vec<Growth>,
    /// Dead ends joined to nearby roads, so streets make blocks.
    #[serde(default)]
    pub loops: Option<Loops>,
    /// Every way laid for a reason: once the lots stand, the roads that serve nothing are taken
    /// up again ([`crate::prune`]). Without it every road grown stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune: Option<Prune>,
    #[serde(default)]
    pub grading: Grading,
    /// Zones of the land recipe to paint (each must be `"painted": true` there).
    #[serde(default)]
    pub paint: Paint,
    /// The first district whose conditions hold at a lot names it (none: no lots along the
    /// roads, as in a hamlet placed by hand).
    #[serde(default)]
    pub districts: Vec<District>,
    pub archetypes: Vec<Archetype>,
    #[serde(default)]
    pub resources: Vec<Resource>,
    #[serde(default)]
    pub landmarks: Vec<Landmark>,
    #[serde(default)]
    pub furnish: Vec<Furnish>,
    /// What every building is fitted out with, by the style's own names for it.
    #[serde(default)]
    pub fittings: Fittings,
    /// How the town is composed for the eye: protected views of its landmark, bends in its
    /// streets, wealth by centrality ([`crate::compose`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub composition: Composition,
    /// The architectural language its buildings are built in, in the style's words (none: the
    /// style's default): their massing, facades, wall build-up, roofs and ornaments
    /// ([`crate::style::Style::check`] says whether it knows it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// What its style dresses some things with, drawing only: a role the style names (a
    /// lantern, a ridge's end) and the kit it is drawn as, by the kit's key under the game's
    /// kits (`"wood/stone-lantern"`; [`crate::dress::Dresser::kit`]). A role it names no kit for
    /// is drawn as the style draws it otherwise.
    #[serde(default, skip_serializing)]
    pub kits: BTreeMap<String, String>,
    pub materials: BTreeMap<String, Material>,
    /// How the town's materials have aged (its climate's look: moss in a wet one, bleaching and
    /// drifted sand in a dry one), each material as this says unless it says otherwise
    /// ([`Material::weathering`]). Drawing only.
    #[serde(default, skip_serializing)]
    pub weathering: Weathering,
    /// Its set dressing (drawing only: [`crate::dressing`]): rules placing kits, marks, growth,
    /// emitters and lamps about its buildings, its streets, its plaza and its water.
    #[serde(default, skip_serializing)]
    pub dressing: crate::dressing::Dressing,
}

/// What fits out every building beyond its archetype's own materials, by slot: material names
/// (one picked per building from a list) under names the town's style reads (its window
/// panels, its cloth, its furniture's wood: [`crate::style::Style::check`] says which it needs).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fittings {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(flatten)]
    pub slots: BTreeMap<String, Choice>,
}

impl Fittings {
    /// The materials of a slot.
    pub fn slot(&self, name: &str) -> Option<&Choice> {
        self.slots.get(name)
    }
}

/// The heart of the town: a square plaza, its sides along the axes as the town's buildings stand,
/// the core's landmark at its head facing it and the main roads leaving it through the middle of
/// its other sides ([`crate::Plaza`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Core {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Half the side of the paved plaza (how far its sides lie from its middle), metres.
    pub plaza: f32,
    /// How far from the plaza's middle the land is kept free of the town's buildings (the plaza,
    /// and room a game keeps for its own structures), metres; at least `plaza`.
    pub keep: f32,
    /// How level the plaza must be when the town picks its own core (a game may give one).
    #[serde(default = "core_slope")]
    pub max_slope: f32,
    #[serde(default = "core_rise")]
    pub max_rise: f32,
    /// How wide the way out of the plaza through the middle of each side but its head's is,
    /// metres: where every road leaving it starts (none: anywhere round its edge).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouth: Option<f32>,
    /// Buildings fronting the plaza along its sides but its head's, either side of each mouth
    /// ([`Frame`]): a forecourt framed, not a clearing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// The buildings framing the plaza ([`Core::frame`]): along every side but its head's, from its
/// corners to the mouth in its middle, buildings of these archetypes stand side by side facing
/// it, their fronts `setback` metres off its edge. Their ground is held before any road is
/// searched (so the ways out leave through the mouths), and they are built with the core's
/// landmarks, each where its archetype fits the ground, one beside the other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// What is built, by archetype name, weighted.
    pub archetypes: BTreeMap<String, f32>,
    /// Distance from the plaza's edge to a building's front, metres.
    #[serde(default = "frame_setback")]
    pub setback: f32,
    /// Gap between neighbouring buildings, metres.
    #[serde(default = "frame_gap")]
    pub gap: f32,
}

fn frame_setback() -> f32 {
    0.5
}
fn frame_gap() -> f32 {
    0.4
}

fn core_slope() -> f32 {
    0.35
}
fn core_rise() -> f32 {
    3.0
}

/// How the town is planned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planning {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Metres between the nodes roads are searched on (a multiple of the land's cell).
    #[serde(default = "two")]
    pub cell: f32,
    /// What a metre off the roads costs, in metres of road, when measuring how central a place
    /// is.
    #[serde(default = "three")]
    pub offroad: f32,
}

impl Default for Planning {
    fn default() -> Self {
        Planning { note: None, cell: 2.0, offroad: 3.0 }
    }
}

fn two() -> f32 {
    2.0
}
fn three() -> f32 {
    3.0
}

/// A kind of road: how wide, how steep it may climb, and what it costs to build where.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadKind {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Width of the way, metres.
    pub width: f32,
    /// Steepest a road of this kind climbs (rise over run).
    pub max_grade: f32,
    /// Steepest it climbs as stairs, where it may (none: never).
    #[serde(default)]
    pub stairs: Option<f32>,
    /// Extra cost of a climb: a metre at `max_grade` costs `1 + grade_cost` metres.
    #[serde(default = "four")]
    pub grade_cost: f32,
    /// Cost of a metre of stairs, in metres of road.
    #[serde(default = "three")]
    pub stairs_cost: f32,
    /// Cost of a metre over water (a bridge or a boardwalk), in metres of road; none: never.
    #[serde(default)]
    pub bridge_cost: Option<f32>,
    /// Cost of a metre along a road already built, in metres: below 1, routes merge into trunks.
    #[serde(default = "reuse")]
    pub reuse: f32,
    /// Cost of a diagonal step relative to its length: above 1, streets prefer the axes (and the
    /// quarter-turned buildings along them line up).
    #[serde(default = "one")]
    pub diagonal: f32,
    /// Material of a bridge's deck and of stairs (none: the ground's).
    #[serde(default)]
    pub deck: Option<String>,
    /// Material of a bridge's posts and rails.
    #[serde(default)]
    pub rail: Option<String>,
    /// A boardwalk on piles: lots front it over the water as on land (houses on piles either
    /// side, each with a landing to it), and its railing opens before their doors.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pier: bool,
    /// How it is paved, for its presentation ([`Paving`]; none: the painted ground).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paving: Option<Paving>,
}

/// How a road's way is surfaced, for its presentation: laid on the graded road, which stays
/// what is walked on (every kerb, stone and plank within [`crate::PROUD`] of the ground under
/// it), its detail the road's hooks ([`crate::forms::bridges`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paving {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub kind: PavingKind,
    /// What its kerbs, stones or planks are made of.
    pub material: String,
}

/// What a road is paved with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PavingKind {
    /// Flagstones between kerbs, a gutter along each side.
    Flagstones,
    /// Stepping stones along its middle.
    Stepping,
    /// Planks across it.
    Boardwalk,
    /// Packed earth with wheel ruts.
    Earth,
}

fn four() -> f32 {
    4.0
}
fn one() -> f32 {
    1.0
}
fn reuse() -> f32 {
    0.35
}

/// A road laid by hand along the points given (in order), smoothed, profiled, graded and
/// painted like any road the town grows: it bridges the land's water, the roads grown after it
/// join it, lots front it and furnishings stand along it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The kind of road.
    pub road: String,
    /// The points it passes, `[x, z]` (at least two), in order.
    pub through: Vec<[f32; 2]>,
}

/// Where something is placed by hand: a landmark's building ([`Place::Spot`]) or a
/// furnishing ([`Furnish::spots`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Its centre, `[x, z]`.
    pub at: [f32; 2],
    /// The way its front faces, in quarter turns (as [`crate::forms::forward`]): 0 +Z, 1 +X,
    /// 2 -Z, 3 -X.
    #[serde(default)]
    pub facing: u8,
    /// The height of the floor it stands on. Given, that is a game's own ground stamped over the
    /// land (such as a stone terrace), whatever the land does: nothing is fitted, graded or
    /// painted round it, and a building's plinth reaches from the lowest land under it to a step
    /// above that ground, as every built foundation does (never flush with it, which z-fights).
    /// None: on the land, a building fitted to it as the town's are.
    #[serde(default)]
    pub floor: Option<f32>,
    /// A building with no foundation (a cart, a lamp on its foot) set down on the ground as it lies once
    /// everything before it stands: on the lowest of it under its footprint, nothing fitted, graded,
    /// raised or painted. Without a `floor`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loose: bool,
    /// A building's width (along its front) and depth, metres; none: its archetype's largest.
    #[serde(default)]
    pub size: Option<[f32; 2]>,
}

/// Roads that leave the map through its lowest passes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exits {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub count: u32,
    /// The kind of road.
    pub road: String,
    /// Least distance between two exits, metres.
    pub separation: f32,
    /// How far in from the map's edge an exit's road ends, metres.
    #[serde(default = "two")]
    pub margin: f32,
    /// Passes whose way in is longer than this many times the straight line are taken only
    /// when no more direct one is left (none: by cost alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detour: Option<f32>,
}

/// The town's structure ([`crate::structure`]): an edge round its core, the walls and gates on it,
/// and ring streets inside it. The town is planned within and around it: what is `inside` or
/// `outside` ([`Side`]) is told by it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Structure {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub edge: Edge,
    /// What closes the edge where the land does not: a wall (or palisade, or hedge) along it,
    /// open only at its gates (where roads cross it: an enclosure's `gate`, `every` and `depth`
    /// are a district's and mean nothing here). None: the edge is a line the town keeps within,
    /// unwalled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall: Option<Enclosure>,
    /// Open ground inside every gate, metres across from its middle: a court the road in widens
    /// into, paved as the plaza is, before the town's buildings begin (0: none).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub court: f32,
    /// Ring streets inside the edge, each joining the roads in to one another round the core.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rings: Vec<Ring>,
    /// Streets on lines along the axes through the town inside the edge, a block apart
    /// ([`StreetGrid`]): its blocks, laid after the rings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<StreetGrid>,
    /// Streets of some kinds run square to the axes inside the edge ([`Square`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub square: Option<Square>,
    /// How near to what the town built its wall stands, metres: once the lots stand, a stretch of
    /// the wall farther than this from every building, yard and gate is not built (the edge is
    /// open there, as it is where the land closes it). None: the whole wall stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<f32>,
    /// Ground at least this steep (rise over run) a wall would climb along its line is the land's
    /// own edge too: no wall goes up a ridge (none: only where the edge's `natural` says).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub climb: Option<f32>,
}

/// Streets on lines along the axes through the town inside its edge ([`Structure::grid`]), the
/// way a planned town's blocks are laid out: long blocks, the lines along the plaza's axis (from
/// its head to the way in opposite) `block` metres apart and those across it `long` apart, the
/// first of each `centre` metres either side of the core (the central block, round the plaza, its
/// frame and the core's landmark): houses front the blocks' long sides back to back, the way a
/// castle town's blocks (chō) are built. Each line is laid stretch by stretch from road to road (the roads in,
/// the rings, the lines before it), inside the edge only, each stretch the cheapest way of its
/// kind within `stray` of its line, drawn to it by a toll as a ring is, bending only where the
/// slope, water or what is claimed force it; a stretch over steep ground, or running beside
/// another road too near to build between, is left out. Stretches either side of a road a line
/// crosses are set `jog` metres apart, so its crossings are pairs of T-junctions (kagi-no-te), not
/// crossroads with a long sightline through them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreetGrid {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The kind of road.
    pub road: String,
    /// Metres between neighbouring lines along the plaza's axis: a house, its front yard and its
    /// garden either side of a street, back to back with the next street's.
    pub block: f32,
    /// Metres between neighbouring lines across the plaza's axis: the blocks' long sides.
    pub long: f32,
    /// How far either side of the core the first lines run, metres.
    pub centre: f32,
    /// How far from its line a stretch may stray, metres.
    #[serde(default = "grid_stray")]
    pub stray: f32,
    /// Steepest ground (rise over run) a stretch is laid over, on average along it.
    #[serde(default = "grid_slope")]
    pub max_slope: f32,
    /// How far apart the stretches either side of a road a line crosses are set, metres.
    #[serde(default)]
    pub jog: f32,
}

fn grid_stray() -> f32 {
    8.0
}
fn grid_slope() -> f32 {
    0.3
}

/// Streets square to the axes inside the edge ([`Structure::square`]), as the quarter-turned
/// buildings along them stand; outside it the roads keep to the land. A search for a road of one
/// of these kinds pays, at every step onto a node inside the edge, `toll` metres per metre of
/// the step for heading off the axes (a diagonal step its whole toll, a knight's move four fifths
/// of it: `2|dx·dz| / (dx² + dz²)`) and `turn` metres for every change of heading, so it runs in
/// long straight runs along the axes and turns at right angles, where the ground and what stands
/// there let it. A straight run of one longer than `run` metres inside the edge is cut into equal
/// parts, every other one set `jog` metres aside at right angles and back (kagi-no-te), rather
/// than swayed ([`Bends`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Square {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The kinds of road that run square.
    pub roads: Vec<String>,
    /// Metres per metre for heading off the axes.
    pub toll: f32,
    /// Metres for every change of heading.
    pub turn: f32,
    /// The longest straight run, metres.
    pub run: f32,
    /// How far a run jogs aside, metres.
    pub jog: f32,
}

/// Where the town's edge runs: a closed line round the core, within `radius` of it, one point on
/// each of `rays` rays out from it, chosen together (a shortest closed path, [`crate::structure`])
/// so the line keeps near `prefer` of its band, follows the land's contours, turns gently, and
/// runs along the land's own edges where it may (water, and ground at least `natural` steep), so
/// the land closes the town there and no wall is built.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Nearest and farthest from the core it may run, metres.
    pub radius: [f32; 2],
    /// Where in that band it would rather run: 0 nearest, 1 farthest.
    #[serde(default = "half")]
    pub prefer: f32,
    /// How many rays out from the core it is chosen on (each one point of the line).
    #[serde(default = "rays")]
    pub rays: u32,
    /// What a metre away from where it would rather run costs, per ray.
    #[serde(default = "pull")]
    pub pull: f32,
    /// What a metre of climb or fall between neighbouring points costs: above 0, it follows the
    /// contours as a wall or a terrace does.
    #[serde(default = "one")]
    pub contour: f32,
    /// What a metre in or out between neighbouring points costs: above 0, it turns gently.
    #[serde(default = "half")]
    pub bend: f32,
    /// Ground at least this steep (rise over run), or water, is the land's own edge.
    #[serde(default = "natural")]
    pub natural: f32,
    /// What running along the land's own edge saves, per ray: how far (in what `pull` costs) it
    /// strays from where it would rather run to take a cliff or a shore for its edge.
    #[serde(default = "lean")]
    pub lean: f32,
    /// Half the width of the ground it keeps (no lot, no road but through its gates), metres.
    #[serde(default = "band")]
    pub band: f32,
}

fn half() -> f32 {
    0.5
}
fn rays() -> u32 {
    96
}
fn pull() -> f32 {
    0.3
}
fn natural() -> f32 {
    0.8
}
fn lean() -> f32 {
    6.0
}
fn band() -> f32 {
    4.0
}

/// A ring street inside the edge: from road in to road in round the core, each stretch the
/// cheapest way of its kind near the line `inset` metres inside the edge, or at `share` of the
/// edge's distance from the core (one of the two).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ring {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The kind of road.
    pub road: String,
    /// Metres inside the edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset: Option<f32>,
    /// Share of the edge's distance from the core, 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<f32>,
    /// How far from its line it may stray, metres.
    #[serde(default = "stray")]
    pub stray: f32,
}

fn stray() -> f32 {
    14.0
}

/// Which side of the town's edge ([`Structure`]) something is on. A town without an edge is all
/// inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Inside,
    Outside,
}

/// What a resource's sites are sought nearest to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Anchor {
    /// The core (its `distance` measured from there too).
    #[default]
    Core,
    /// A gate of the town's edge ([`Structure`]): beside the way in.
    Gate,
}

/// One pass of street growth.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Growth {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The kind of road it builds.
    pub road: String,
    /// Places that want a road are at least this far apart, and this far from a road already
    /// there; metres.
    pub spacing: f32,
    /// How far from the core (straight) they are, metres.
    pub reach: [f32; 2],
    /// Steepest ground a place may be on (rise over run).
    #[serde(default = "growth_slope")]
    pub max_slope: f32,
    /// Places are out over water no deeper than `grading.piles`, and only there: piers into the
    /// shallows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub water: bool,
    /// Places are on this side of the town's edge only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
}

fn growth_slope() -> f32 {
    0.6
}

/// Dead ends joined up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loops {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub road: String,
    /// Farthest a dead end reaches for another road (straight), metres.
    pub reach: f32,
    /// Only when the way round by road is at least this many times longer.
    #[serde(default = "detour")]
    pub detour: f32,
}

fn detour() -> f32 {
    2.5
}

/// The ways that serve nothing, taken up once the lots stand ([`crate::prune`]): a road runs on
/// only as far as the last thing it serves (a building fronting it, a resource's yard, a
/// landmark, an exit, a gate, the plaza), and a stretch with nothing along it between two
/// junctions stays only where the way round without it is more than `detour` times as long.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prune {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// A link with nothing along it stays where the way round without it is longer than this
    /// many times its own length.
    pub detour: f32,
    /// How far past the last building fronting it a road runs on, metres.
    pub past: f32,
}

/// How the ground is shaped under what is built.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grading {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Over how many metres beside a road or a pad graded ground blends back into the land.
    #[serde(default = "blend")]
    pub blend: f32,
    /// Largest rise under a footprint levelled into a pad, metres.
    #[serde(default = "pad_rise")]
    pub pad: f32,
    /// Largest rise cut into a terrace (with retaining walls), metres.
    #[serde(default = "terrace_rise")]
    pub terrace: f32,
    /// Largest rise bridged by stilts, metres.
    #[serde(default = "stilt_rise")]
    pub stilts: f32,
    /// Deepest water piles are driven into, metres.
    #[serde(default = "pile_depth")]
    pub piles: f32,
    /// How high a floor on piles stands over the water, metres.
    #[serde(default = "clearance")]
    pub clearance: f32,
}

impl Default for Grading {
    fn default() -> Self {
        Grading {
            note: None,
            blend: blend(),
            pad: pad_rise(),
            terrace: terrace_rise(),
            stilts: stilt_rise(),
            piles: pile_depth(),
            clearance: clearance(),
        }
    }
}

fn blend() -> f32 {
    2.5
}
fn pad_rise() -> f32 {
    0.9
}
fn terrace_rise() -> f32 {
    3.0
}
fn stilt_rise() -> f32 {
    8.0
}
fn pile_depth() -> f32 {
    3.0
}
fn clearance() -> f32 {
    0.9
}

/// Zones of the land recipe painted over what is built.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paint {
    #[serde(default)]
    pub road: Option<String>,
    #[serde(default)]
    pub plaza: Option<String>,
    #[serde(default)]
    pub yard: Option<String>,
}

/// A part of town: where it is, and what is built there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct District {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Colour in the plan drawn from above (drawing only).
    #[serde(default = "grey", skip_serializing)]
    pub color: String,
    /// Distance from the core along the roads, metres.
    #[serde(default)]
    pub distance: Option<[f32; 2]>,
    /// The kinds of road a lot must front (empty: any).
    #[serde(default)]
    pub roads: Vec<String>,
    /// Slope of the ground (rise over run).
    #[serde(default)]
    pub slope: Option<[f32; 2]>,
    /// Signed distance to the waterline (positive on land), metres.
    #[serde(default)]
    pub shore: Option<[f32; 2]>,
    /// Ground height over the core's, metres.
    #[serde(default)]
    pub height: Option<[f32; 2]>,
    /// Near a resource site: its name, and how near, metres.
    #[serde(default)]
    pub near: Option<Near>,
    /// On this side of the town's edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// What is built, by archetype name, weighted.
    pub archetypes: BTreeMap<String, f32>,
    /// Share of the frontage built, 0..1.
    #[serde(default = "one")]
    pub fill: f32,
    /// Gap between neighbouring buildings, metres.
    #[serde(default = "gap")]
    pub gap: [f32; 2],
    /// Distance from the road's edge to a building's front, metres.
    #[serde(default = "setback")]
    pub setback: [f32; 2],
    /// How much nearness to the core raises buildings towards their most floors, 0..1.
    #[serde(default)]
    pub rise: f32,
    /// Rows of lots: the frontage, and as many more behind it (reached by the gaps between
    /// them), 1..4.
    #[serde(default = "one_u32")]
    pub rows: u32,
    /// How its buildings stand along the road ([`Frontage`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub frontage: Frontage,
    /// What closes its open frontage: a wall, fence or hedge along the road's edge wherever no
    /// building fronts it, broken by gates; a courtyard's front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enclosure: Option<Enclosure>,
    /// Depth of the yard painted round each of its buildings (the recipe's `paint.yard` zone),
    /// metres: a trodden band between building and wild ground.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yard: f32,
}

fn is_default<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

fn is_zero(x: &f32) -> bool {
    *x == 0.0
}

/// How a district's buildings stand along their road.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Frontage {
    /// Each on its own, its `gap` from the next: the gaps are alleys to the rows behind.
    #[default]
    Detached,
    /// A continuous row: each building beside the last (past its eaves, by `gap`), the gap
    /// between their walls closed by a party wall, fronts staggered with the road.
    Row,
    /// Courtyard blocks: the main building at the back of a court `setback` deep, wings along
    /// its sides facing into it, its front closed by the district's `enclosure` with a gate
    /// before the main door.
    Courtyard,
}

/// A wall, fence or hedge along a frontage: rules pieces where it blocks, its detail
/// (coping, pickets, clipped leaves) its presentation's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enclosure {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub kind: Barrier,
    /// Height over the ground, metres.
    pub height: f32,
    /// Thickness, metres.
    #[serde(default = "enclosure_thickness")]
    pub thickness: f32,
    pub material: String,
    /// Width of a gate's opening, metres (at least a doorway's approach).
    #[serde(default = "gate_width")]
    pub gate: f32,
    /// A gate at least every so many metres along a run, metres.
    #[serde(default = "gate_every")]
    pub every: f32,
    /// The widest gap between two neighbouring buildings fronting a road on one side that one
    /// run closes across, metres. A run is the boundary of the plots it stands before: along the
    /// frontage of a group of buildings so near one another (their front yards and the alleys
    /// between them), never along frontage nothing is built on nor past the last building of a
    /// group.
    #[serde(default = "enclosure_between")]
    pub between: f32,
    /// The least depth of open ground a run closes behind its line, metres: a run stands only
    /// where nothing is built so near behind it (a yard, a garden, the gap between two
    /// buildings), never before a building's face, where it would close a slot, not a plot.
    #[serde(default = "enclosure_depth")]
    pub depth: f32,
    /// Whether a run's pieces join end to end along its bends (a continuous wall), rather than
    /// each keeping clear of every piece before it (a run broken where it turns).
    #[serde(default)]
    pub joined: bool,
}

fn enclosure_thickness() -> f32 {
    0.35
}
fn gate_width() -> f32 {
    3.6
}
fn gate_every() -> f32 {
    24.0
}
fn enclosure_between() -> f32 {
    12.0
}
fn enclosure_depth() -> f32 {
    3.0
}

/// What an [`Enclosure`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Barrier {
    /// Solid masonry under a coping.
    Wall,
    /// A lattice of posts and rails (seen and walked through only at its gates).
    Fence,
    /// Clipped shrubs.
    Hedge,
}

fn grey() -> String {
    "#808080".into()
}
fn gap() -> [f32; 2] {
    [1.0, 3.0]
}
fn setback() -> [f32; 2] {
    [0.5, 1.5]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Near {
    pub resource: String,
    pub within: f32,
}

/// A kind of building: its shape grammar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archetype {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The shape its style builds it as, in the style's words (none: the style's default).
    #[serde(default)]
    pub form: Option<String>,
    /// Along the street and away from it, metres.
    pub width: [f32; 2],
    pub depth: [f32; 2],
    #[serde(default = "floors")]
    pub floors: [u32; 2],
    #[serde(default = "floor_height")]
    pub floor_height: f32,
    #[serde(default)]
    pub roof: Roof,
    /// A pitched roof's rise over half its span.
    #[serde(default = "pitch")]
    pub pitch: f32,
    /// How far a roof reaches past the walls, metres.
    #[serde(default = "overhang")]
    pub overhang: f32,
    /// Which foundations it may stand on.
    #[serde(default = "foundations")]
    pub foundations: Vec<Foundation>,
    pub materials: Materials,
    /// Chances, 0..1: a water tank on a flat roof, a balcony on the upper floor's front, an
    /// awning over the door, a sign by it.
    #[serde(default)]
    pub tank: f32,
    #[serde(default)]
    pub balcony: f32,
    #[serde(default)]
    pub awning: f32,
    #[serde(default)]
    pub sign: f32,
    /// How far each floor above the ground floor is set in, metres.
    #[serde(default)]
    pub step: f32,
    /// What it is for (where life happens: homes, work, gathering).
    #[serde(default)]
    pub purpose: Purpose,
    /// What is inside it, in its style's words (none: what the style makes of its form and
    /// purpose).
    #[serde(default)]
    pub interior: Option<String>,
    /// Nobody keeps a light in it (a ruin's tower, a lair): none of its rooms, windows and lamps
    /// is lit, at any hour ([`crate::draw::lamps`] leaves it out; drawing only).
    #[serde(default, skip_serializing)]
    pub unlit: bool,
    /// The architectural language it is built in, if not the town's ([`Recipe::language`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Storeys a game may add to it later: the town plans it raised as a held form of it
    /// ([`crate::Form::Raised`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raise: Option<Raise>,
    /// Ground kept behind it for a garden ([`crate::Lot::garden`]), and the garden a game may open
    /// there at each of its sizes, planned as held forms of it ([`crate::Form::Garden`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub garden: Option<Garden>,
    /// Ground kept before its front door ([`crate::Lot::front`]): its yard, and the way in from
    /// the street to its door. A building that keeps one stands only where it has both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<Front>,
    /// Which way it turns its front ([`Face`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub face: Face,
}

/// Which way a building turns its front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Face {
    /// To the road it stands along.
    #[default]
    Road,
    /// Outside the town's edge, to the sun's side ([`Composition::sun`]), wherever its road runs,
    /// a path laid from the road to its front: a farmhouse (minka) on its own land. Inside the
    /// edge, in a town without one or a recipe giving no sun, it faces its road as any building
    /// does.
    Sun,
}

/// Ground kept before a building's front door ([`crate::Lot::front`]): as wide as its footprint
/// and `depth` deep from its front, claimed with its lot (no building, road, tree or enclosure
/// there), and the way in across it, from the street to the door, walked without a jump: its
/// ground graded from the building's ground to the street, gently enough to set things down on,
/// steps down onto it from a floor that stands higher, or a deck at the floor over water. A
/// building that keeps one stands only where all of that fits (`crate::lots`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Front {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How far out from the building it reaches, metres.
    pub depth: f32,
}

/// Storeys a game may add to a building: the town plans it raised (on its own plot, as it was
/// built, `floors` storeys more, each `height` tall, its roof on the last) as a held form of it
/// ([`crate::Held`]), which a game stands in its place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Raise {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How many storeys it gains (1 or 2).
    pub floors: u32,
    /// How tall each storey it gains is, from its floor to the top of its walls, metres.
    pub height: f32,
}

/// Ground kept behind a building for its garden ([`crate::Lot::garden`]): as wide as its
/// footprint and `depth` deep from its back, claimed with its lot (no building, road, tree or
/// set dressing there), levelled with it on solid ground. The town plans the garden at each of
/// its `sizes` as a held form of the building ([`crate::Form::Garden`]): the ground nearest the
/// building, `edge` closing its other three sides (a railing on a deck, where the building
/// stands on stilts or piles).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Garden {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How far behind the building it reaches, metres.
    pub depth: f32,
    /// Each size's share of `depth` from the building, smallest first, the last 1.
    pub sizes: Vec<f32>,
    /// What closes it: a wall, fence or hedge, its height, thickness and material (`gate`,
    /// `every`, `depth` and `joined` are a road's enclosure's and mean nothing here).
    pub edge: Enclosure,
}

/// The most sizes a garden has ([`Garden::sizes`]).
pub const MOST_GARDEN_SIZES: usize = 4;

fn floors() -> [u32; 2] {
    [1, 2]
}
fn floor_height() -> f32 {
    2.8
}
fn pitch() -> f32 {
    0.55
}
fn overhang() -> f32 {
    0.5
}
fn foundations() -> Vec<Foundation> {
    vec![Foundation::Pad, Foundation::Terrace, Foundation::Stilts]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Roof {
    /// Two slopes, the ridge along the longer side.
    #[default]
    Gable,
    /// Four slopes.
    Hip,
    /// Flat behind a parapet.
    Flat,
}

/// How a building meets the ground ([`crate::lots`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Foundation {
    /// The ground under it levelled.
    Pad,
    /// Cut into the slope, retaining walls where the ground falls away or rises behind.
    Terrace,
    /// A deck on posts over a slope.
    Stilts,
    /// A deck on piles over shallow water.
    Piles,
}

impl Foundation {
    pub const ALL: [Foundation; 4] = [Foundation::Pad, Foundation::Terrace, Foundation::Stilts, Foundation::Piles];

    pub fn name(self) -> &'static str {
        match self {
            Foundation::Pad => "pad",
            Foundation::Terrace => "terrace",
            Foundation::Stilts => "stilts",
            Foundation::Piles => "piles",
        }
    }
}

/// What a building is built of, by material name (keys of [`Recipe::materials`]); each may be a
/// list, one picked per building, so a street of one archetype is not all one colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Materials {
    pub wall: Choice,
    pub frame: Choice,
    pub roof: Choice,
    pub floor: Choice,
    /// Foundations, plinths, retaining walls.
    pub base: Choice,
    /// Signs, awnings, banners.
    #[serde(default)]
    pub accent: Option<Choice>,
}

/// How a town is composed for the eye ([`crate::compose`]): each part optional.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Composition {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Wealth tiers by centrality: where each tier ends, metres from the core along the roads,
    /// ascending; a lot past the last bound is in the poorest tier ([`crate::Lot::wealth`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wealth: Vec<f32>,
    /// Protected views of the core's landmark, kept free of lots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<Views>,
    /// Bends in the streets: none runs straight for longer than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bends: Option<Bends>,
    /// Exit roads each searched from the plaza on their own (not merged into the trunks of
    /// the exits before them), so every approach is direct.
    #[serde(default, skip_serializing_if = "is_false")]
    pub direct_exits: bool,
    /// The sun's side, for what faces it ([`Face::Sun`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun: Option<Sun>,
}

/// The sun's side ([`Composition::sun`]): what an archetype that faces the sun ([`Face::Sun`])
/// turns its front to, and the path laid to its front from the road it stands along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sun {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The level direction `[x, z]` the midday sun stands in (its axis nearest it is taken).
    pub toward: [f32; 2],
    /// The kind of road the path to a front is.
    pub path: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Sightlines to the core's first landmark (its crown) kept clear: from round the plaza's edge
/// and from points along every exit road, a corridor `width` wide under each sightline,
/// wherever the sightline passes lower over the ground than `clear` metres, is kept free of
/// lots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Views {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Width of a corridor, metres.
    pub width: f32,
    /// Viewpoints round the plaza's edge, evenly spaced (0: none).
    #[serde(default)]
    pub plaza: u32,
    /// Metres between viewpoints along each exit road, from the town's edge in.
    #[serde(default)]
    pub every: Option<f32>,
    /// How far from the landmark a viewpoint along an exit may be, metres.
    #[serde(default = "view_reach")]
    pub reach: f32,
    /// Height of a walker's eye over the road, metres.
    #[serde(default = "eye")]
    pub eye: f32,
    /// How far under the landmark's top a sightline aims, as a share of its height.
    #[serde(default = "crown_drop")]
    pub drop: f32,
    /// A corridor is kept where its sightline passes lower over the ground than this, metres
    /// (what could stand in the way).
    pub clear: f32,
}

fn view_reach() -> f32 {
    180.0
}
fn eye() -> f32 {
    1.7
}
fn crown_drop() -> f32 {
    0.12
}

/// Bends at a cadence: a road of these kinds straighter than `run` metres is swayed aside by
/// `offset` metres at its middle (where the land lets it), so what is seen at once ends in a
/// turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bends {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub roads: Vec<String>,
    /// The longest straight run, metres.
    pub run: f32,
    /// How far a run's middle is swayed aside, metres.
    pub offset: f32,
}

/// One name, or names to pick from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Choice {
    One(String),
    Any(Vec<String>),
}

impl Choice {
    pub fn names(&self) -> &[String] {
        match self {
            Choice::One(name) => std::slice::from_ref(name),
            Choice::Any(names) => names,
        }
    }

    /// The `k`-th name, wrapping.
    pub fn pick(&self, k: u32) -> &str {
        let names = self.names();
        &names[k as usize % names.len()]
    }
}

/// What a building is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    #[default]
    Home,
    Shop,
    Work,
    Civic,
    Storage,
    None,
}

/// Something the town gathers or makes, where the land offers it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Zones of the land a site lies in (empty: any).
    #[serde(default)]
    pub zones: Vec<String>,
    /// At the edge of those zones: within this many metres of ground that is not one of them.
    #[serde(default)]
    pub edge: Option<f32>,
    /// Signed distance from the site's centre to the waterline (positive on land), metres.
    #[serde(default)]
    pub shore: Option<[f32; 2]>,
    #[serde(default)]
    pub slope: Option<[f32; 2]>,
    /// Area the ground there drains, m² (streams have a lot).
    #[serde(default)]
    pub flow: Option<[f32; 2]>,
    /// How far from the core (straight), metres.
    pub distance: [f32; 2],
    pub count: u32,
    /// Least distance between two sites, metres.
    #[serde(default = "separation")]
    pub separation: f32,
    /// The kind of road joining it to the town.
    pub road: String,
    /// The building that works it, if any.
    #[serde(default)]
    pub archetype: Option<String>,
    /// Radius of its yard, metres.
    #[serde(default = "yard")]
    pub radius: f32,
    /// Open ground kept between its yard and every landmark and other yard, metres (the larger
    /// of the two's counts): what keeps the town's important places apart.
    #[serde(default)]
    pub clear: f32,
    /// Level its yard to the mean ground under it (blending into the land round it), so what is
    /// raised on it later stands level: a plot kept for a building to come. Such a yard lies on
    /// open, dry ground no road or building crosses.
    #[serde(default)]
    pub grade: bool,
    /// Planned once the town is complete ([`crate::network::after_town`]) rather than before its
    /// streets: on ground the finished town left untouched, joined by a lane of its own (its
    /// `road` kind, laid over such ground) to the nearest road the town has, so adding or moving
    /// such a resource never changes the rest of the town. Takes no archetype,
    /// and nothing planned with the town (a furnishing, a district's `near`) may name it.
    #[serde(default)]
    pub after_town: bool,
    /// On this side of the town's edge only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// What its sites are sought nearest to, first ([`Anchor`]): the core, or a gate.
    #[serde(default, skip_serializing_if = "is_default")]
    pub anchor: Anchor,
    /// Open ground kept all round its yard, metres past its radius: nothing built, no road
    /// through, no tree or rock (a game's arena, fought across with room round it). Its levelled
    /// yard (`grade`) blends into the land there.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub open: f32,
    /// How much seeing the town counts in choosing where (metres of height over the core per share
    /// of the town's viewpoints, round the plaza and along the roads in, seen from its middle):
    /// a lookout over the town; 0, nearest first.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub overlook: f32,
}

fn separation() -> f32 {
    40.0
}
fn yard() -> f32 {
    8.0
}

/// A building placed once (or a few times) where the town needs it, before the lots; or placed
/// by hand where its `spots` say.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Landmark {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub archetype: String,
    pub at: Place,
    /// Where it is built, one building each, for [`Place::Spot`] (and only for it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<Spot>,
    /// How many the town sites (not for [`Place::Spot`]: one per spot).
    #[serde(default = "one_u32")]
    pub count: u32,
    /// How far from the core (straight), metres.
    #[serde(default = "anywhere")]
    pub distance: [f32; 2],
    /// The kind of road joining it to the town (for those off the roads: hilltops, lookouts).
    #[serde(default)]
    pub road: Option<String>,
    /// Open ground kept between it and every other landmark and every yard, metres (the larger
    /// of the two's counts), for those sited before the streets (at the core, hilltops,
    /// lookouts).
    #[serde(default)]
    pub clear: f32,
    /// For hilltops and lookouts: how much being seen counts in choosing where, as metres of
    /// height per share of the town's viewpoints (round the plaza, along the roads in) that see
    /// its top over the land ([`crate::compose::Salience`]); 0: the highest ground wins.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seen: f32,
}

fn one_u32() -> u32 {
    1
}
fn anywhere() -> [f32; 2] {
    [0.0, 1e6]
}

/// Where a landmark goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// At the plaza's edge, on its high side, facing it.
    Core,
    /// Across each exit road, where it leaves the town.
    Gates,
    /// On the highest open ground near the town, facing it.
    Hilltop,
    /// On high points around the town.
    Lookout,
    /// Where the landmark's `spots` say, each built as given: no ground is refused (where its
    /// archetype's foundations do not fit the ground it stands on a levelled pad) and nothing
    /// is kept clear before its door.
    Spot,
}

/// Small things placed about the town.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Furnish {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// What it is, in the town's style's words.
    pub item: String,
    /// Along roads of these kinds.
    #[serde(default)]
    pub along: Vec<String>,
    /// Every so many metres along a road, or per lot.
    #[serde(default = "every")]
    pub every: f32,
    /// At resource sites of this name.
    #[serde(default)]
    pub resource: Option<String>,
    /// In front of lots of these districts.
    #[serde(default)]
    pub districts: Vec<String>,
    /// Round the plaza: on a ring this many metres in from its edge, one every `every` metres
    /// round it, where nothing else stands and clear of the roads leaving it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plaza: Option<f32>,
    /// Inside every gate of the town's edge ([`Structure`]): one either side of the road through
    /// it, this many metres in from where the road crosses the edge (past the wall's band, in the
    /// gate's court).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gates: Option<f32>,
    /// Placed by hand, each where and facing the way it says, on its `floor` or the land
    /// (always: the author decides what it stands beside), before anything placed about the
    /// town (what the style lays out round a resource's yard may refuse spots).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<Spot>,
    /// Chance per place, 0..1.
    #[serde(default = "one")]
    pub chance: f32,
    /// Its material (and a second one, for lamps and contents).
    pub material: String,
    #[serde(default)]
    pub accent: Option<String>,
}

fn every() -> f32 {
    12.0
}

/// What something is made of: how it is drawn, and what a game makes of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// `#rrggbb` (sRGB), drawing only.
    #[serde(skip_serializing)]
    pub color: String,
    /// The surface it is drawn with, on boxes and on every other shape alike (a renderer's
    /// pattern: plain, planks, masonry, paving, rock, lattice (a latticed panel), plaster,
    /// tiles, thatch, matting, leaves, cloth) (drawing only).
    #[serde(default = "plain", skip_serializing)]
    pub pattern: Pattern,
    /// The pattern's module, metres (drawing only).
    #[serde(default = "one", skip_serializing)]
    pub scale: f32,
    #[serde(default = "rough", skip_serializing)]
    pub roughness: f32,
    /// Glow, as a multiple of the colour (lamps), drawing only.
    #[serde(default, skip_serializing)]
    pub emissive: f32,
    /// How it weathers apart from the town's [`Recipe::weathering`] (stone that grows no moss,
    /// timber that silvers more), drawing only.
    #[serde(default, skip_serializing)]
    pub weathering: WeatheringPatch,
    /// What a game treats it as (its own material name: how much it takes, whether it burns);
    /// none: the same name.
    #[serde(default, rename = "as")]
    pub treat_as: Option<String>,
}

fn plain() -> Pattern {
    Pattern::Plain
}
fn rough() -> f32 {
    0.8
}

/// Most districts, archetypes, kinds of road and materials (indices are bytes or shorts).
pub const MAX_NAMES: usize = 250;

impl Recipe {
    pub fn from_json(text: &str) -> Result<Recipe, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Recipe::from_value(value)
    }

    /// A recipe from JSON with a merge patch applied first (arrays of named objects merge by
    /// name, as terrain recipes do: [`integra_terrain::patch`]).
    pub fn patched(text: &str, with: &Value) -> Result<Recipe, String> {
        let mut value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        integra_terrain::patch(&mut value, with);
        Recipe::from_value(value)
    }

    pub fn from_value(value: Value) -> Result<Recipe, String> {
        let recipe: Recipe = serde_json::from_value(value).map_err(|e| e.to_string())?;
        recipe.validate()?;
        Ok(recipe)
    }

    /// A hash of everything that decides what this recipe plans (notes and looks excluded):
    /// equal fingerprints, land and seeds give equal towns.
    pub fn fingerprint(&self) -> u64 {
        let canonical = serde_json::to_string(self).expect("recipes serialise");
        let mut hash = Fnv64::default();
        hash.write(canonical.as_bytes());
        hash.finish()
    }

    pub fn road(&self, name: &str) -> Option<usize> {
        self.roads.iter().position(|r| r.name == name)
    }

    pub fn archetype(&self, name: &str) -> Option<usize> {
        self.archetypes.iter().position(|a| a.name == name)
    }

    pub fn district(&self, name: &str) -> Option<usize> {
        self.districts.iter().position(|d| d.name == name)
    }

    pub fn resource(&self, name: &str) -> Option<usize> {
        self.resources.iter().position(|r| r.name == name)
    }

    /// The index of a material by name (in name order).
    pub fn material(&self, name: &str) -> Option<usize> {
        self.materials.keys().position(|k| k == name)
    }

    /// How material `m` (one of [`Recipe::materials`]) has aged: the town's weathering, with what
    /// the material says in its place.
    pub fn weathering_of(&self, m: &Material) -> Weathering {
        self.weathering.patched(&m.weathering)
    }

    /// Material names, in index order.
    pub fn material_names(&self) -> Vec<&str> {
        self.materials.keys().map(String::as_str).collect()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let n = &self.name;
        let positive = |what: &str, x: f32| {
            if x.is_finite() && x > 0.0 { Ok(()) } else { Err(format!("`{n}`: {what} must be positive, is {x}")) }
        };
        let not_negative = |what: &str, x: f32| {
            if x.is_finite() && x >= 0.0 { Ok(()) } else { Err(format!("`{n}`: {what} must be 0 or more, is {x}")) }
        };
        let fraction = |what: &str, x: f32| {
            if (0.0..=1.0).contains(&x) { Ok(()) } else { Err(format!("`{n}`: {what} must be within 0..1, is {x}")) }
        };
        let ordered = |what: &str, r: [f32; 2]| {
            if r[0].is_finite() && r[1].is_finite() && r[0] <= r[1] {
                Ok(())
            } else {
                Err(format!("`{n}`: {what} must be [low, high] with low <= high, is {r:?}"))
            }
        };
        let unique = |what: &str, names: Vec<&str>| {
            if names.len() > MAX_NAMES {
                return Err(format!("`{n}`: at most {MAX_NAMES} {what}"));
            }
            for (i, a) in names.iter().enumerate() {
                if names[..i].contains(a) {
                    return Err(format!("`{n}`: two {what} are named `{a}`"));
                }
            }
            Ok(())
        };
        let road = |what: &str, name: &str| {
            self.road(name).map(|_| ()).ok_or_else(|| format!("`{n}`: {what} names road kind `{name}`, not in `roads`"))
        };
        let material = |what: &str, name: &str| {
            self.material(name)
                .map(|_| ())
                .ok_or_else(|| format!("`{n}`: {what} names material `{name}`, not in `materials`"))
        };
        let archetype = |what: &str, name: &str| {
            self.archetype(name)
                .map(|_| ())
                .ok_or_else(|| format!("`{n}`: {what} names archetype `{name}`, not in `archetypes`"))
        };

        positive("core.plaza", self.core.plaza)?;
        if !(self.core.keep >= self.core.plaza && self.core.keep.is_finite()) {
            return Err(format!("`{n}`: core.keep must be at least core.plaza"));
        }
        positive("core.max_slope", self.core.max_slope)?;
        positive("core.max_rise", self.core.max_rise)?;
        if let Some(m) = self.core.mouth
            && !(m > 0.0 && m <= self.core.plaza * 2.0)
        {
            return Err(format!("`{n}`: core.mouth must be positive and at most the plaza's side, is {m}"));
        }
        if let Some(f) = &self.core.frame {
            if self.core.mouth.is_none() {
                return Err(format!("`{n}`: core.frame needs core.mouth (the ways out between its buildings)"));
            }
            if f.archetypes.is_empty() {
                return Err(format!("`{n}`: core.frame.archetypes needs at least one"));
            }
            for (name, w) in &f.archetypes {
                archetype("core.frame.archetypes", name)?;
                not_negative("core.frame.archetypes weights", *w)?;
            }
            not_negative("core.frame.setback", f.setback)?;
            not_negative("core.frame.gap", f.gap)?;
        }
        positive("extent", self.extent)?;
        positive("planning.cell", self.planning.cell)?;
        if !(self.planning.offroad >= 1.0 && self.planning.offroad.is_finite()) {
            return Err(format!("`{n}`: planning.offroad must be at least 1"));
        }

        if self.roads.is_empty() {
            return Err(format!("`{n}`: roads needs at least one kind"));
        }
        unique("road kinds", self.roads.iter().map(|r| r.name.as_str()).collect())?;
        for r in &self.roads {
            let what = |f: &str| format!("roads `{}`.{f}", r.name);
            positive(&what("width"), r.width)?;
            positive(&what("max_grade"), r.max_grade)?;
            if let Some(s) = r.stairs
                && !(s >= r.max_grade && s.is_finite())
            {
                return Err(format!("`{n}`: {} must be at least max_grade", what("stairs")));
            }
            for (f, x) in [("grade_cost", r.grade_cost), ("stairs_cost", r.stairs_cost), ("reuse", r.reuse)] {
                positive(&what(f), x)?;
            }
            if !(r.diagonal >= 1.0 && r.diagonal <= 2.0) {
                return Err(format!("`{n}`: {} must be 1..2", what("diagonal")));
            }
            if let Some(b) = r.bridge_cost {
                positive(&what("bridge_cost"), b)?;
            }
            for m in r.deck.iter().chain(&r.rail) {
                material(&what("deck/rail"), m)?;
            }
            if let Some(pv) = &r.paving {
                material(&what("paving.material"), &pv.material)?;
            }
        }
        unique("routes", self.routes.iter().map(|r| r.name.as_str()).collect())?;
        for r in &self.routes {
            road(&format!("routes `{}`.road", r.name), &r.road)?;
            if r.through.len() < 2 {
                return Err(format!("`{n}`: routes `{}`.through needs at least two points", r.name));
            }
            if r.through.iter().flatten().any(|v| !v.is_finite()) {
                return Err(format!("`{n}`: routes `{}`.through must be finite", r.name));
            }
        }
        if let Some(e) = &self.exits {
            road("exits.road", &e.road)?;
            if e.count > 8 {
                return Err(format!("`{n}`: exits.count must be at most 8"));
            }
            positive("exits.separation", e.separation)?;
            positive("exits.margin", e.margin)?;
            if let Some(d) = e.detour
                && !(d >= 1.0 && d.is_finite())
            {
                return Err(format!("`{n}`: exits.detour must be at least 1"));
            }
        }
        let walled = self.structure.is_some();
        let sided = |what: &str, side: Option<Side>| {
            if side.is_some() && !walled {
                Err(format!("`{n}`: {what}.side needs the town's `structure` (its edge)"))
            } else {
                Ok(())
            }
        };
        if let Some(s) = &self.structure {
            let e = &s.edge;
            ordered("structure.edge.radius", e.radius)?;
            positive("structure.edge.radius[0]", e.radius[0])?;
            if e.radius[0] <= self.core.keep {
                return Err(format!("`{n}`: structure.edge.radius[0] must be past core.keep"));
            }
            fraction("structure.edge.prefer", e.prefer)?;
            if !(8..=256).contains(&e.rays) {
                return Err(format!("`{n}`: structure.edge.rays must be 8..256"));
            }
            for (f, x) in [("pull", e.pull), ("contour", e.contour), ("bend", e.bend), ("lean", e.lean)] {
                not_negative(&format!("structure.edge.{f}"), x)?;
            }
            positive("structure.edge.natural", e.natural)?;
            positive("structure.edge.band", e.band)?;
            not_negative("structure.court", s.court)?;
            if let Some(w) = &s.wall {
                positive("structure.wall.height", w.height)?;
                positive("structure.wall.thickness", w.thickness)?;
                if w.thickness > e.band * 2.0 {
                    return Err(format!("`{n}`: structure.wall.thickness must be within the edge's band"));
                }
                material("structure.wall.material", &w.material)?;
            }
            if let Some(r) = s.reach {
                positive("structure.reach", r)?;
            }
            if let Some(c) = s.climb {
                positive("structure.climb", c)?;
            }
            if let Some(g) = &s.grid {
                road("structure.grid.road", &g.road)?;
                positive("structure.grid.block", g.block)?;
                positive("structure.grid.long", g.long)?;
                positive("structure.grid.centre", g.centre)?;
                positive("structure.grid.stray", g.stray)?;
                positive("structure.grid.max_slope", g.max_slope)?;
                not_negative("structure.grid.jog", g.jog)?;
                if g.jog * 0.5 >= g.stray {
                    return Err(format!("`{n}`: structure.grid.jog must be less than twice its stray"));
                }
            }
            if let Some(q) = &s.square {
                for r in &q.roads {
                    road("structure.square.roads", r)?;
                }
                not_negative("structure.square.toll", q.toll)?;
                not_negative("structure.square.turn", q.turn)?;
                positive("structure.square.run", q.run)?;
                positive("structure.square.jog", q.jog)?;
            }
            unique("rings", s.rings.iter().map(|r| r.name.as_str()).collect())?;
            for r in &s.rings {
                let what = |f: &str| format!("structure.rings `{}`.{f}", r.name);
                road(&what("road"), &r.road)?;
                match (r.inset, r.share) {
                    (Some(i), None) => positive(&what("inset"), i)?,
                    (None, Some(s)) => {
                        if !(s > 0.0 && s < 1.0) {
                            return Err(format!("`{n}`: {} must be within 0..1", what("share")));
                        }
                    }
                    _ => return Err(format!("`{n}`: {} needs `inset` or `share`, one of the two", what("road"))),
                }
                positive(&what("stray"), r.stray)?;
            }
        }
        for (i, g) in self.growth.iter().enumerate() {
            sided(&format!("growth[{i}]"), g.side)?;
            road(&format!("growth[{i}].road"), &g.road)?;
            positive(&format!("growth[{i}].spacing"), g.spacing)?;
            ordered(&format!("growth[{i}].reach"), g.reach)?;
            positive(&format!("growth[{i}].max_slope"), g.max_slope)?;
        }
        if let Some(l) = &self.loops {
            road("loops.road", &l.road)?;
            positive("loops.reach", l.reach)?;
            if l.detour.is_nan() || l.detour < 1.0 {
                return Err(format!("`{n}`: loops.detour must be at least 1"));
            }
        }
        if let Some(pr) = &self.prune {
            if pr.detour.is_nan() || pr.detour < 1.0 {
                return Err(format!("`{n}`: prune.detour must be at least 1"));
            }
            not_negative("prune.past", pr.past)?;
        }
        let g = &self.grading;
        for (what, x) in [
            ("grading.blend", g.blend),
            ("grading.pad", g.pad),
            ("grading.terrace", g.terrace),
            ("grading.stilts", g.stilts),
            ("grading.piles", g.piles),
            ("grading.clearance", g.clearance),
        ] {
            positive(what, x)?;
        }
        if !(g.pad <= g.terrace && g.terrace <= g.stilts) {
            return Err(format!("`{n}`: grading needs pad <= terrace <= stilts"));
        }

        unique("districts", self.districts.iter().map(|d| d.name.as_str()).collect())?;
        for d in &self.districts {
            let what = |f: &str| format!("districts `{}`.{f}", d.name);
            sided(&format!("districts `{}`", d.name), d.side)?;
            for r in &d.roads {
                road(&what("roads"), r)?;
            }
            for (f, r) in [("distance", d.distance), ("slope", d.slope), ("shore", d.shore), ("height", d.height)] {
                if let Some(r) = r {
                    ordered(&what(f), r)?;
                }
            }
            if let Some(near) = &d.near {
                match self.resource(&near.resource) {
                    None => {
                        return Err(format!(
                            "`{n}`: {} names resource `{}`, not in `resources`",
                            what("near"),
                            near.resource
                        ));
                    }
                    Some(i) if self.resources[i].after_town => {
                        return Err(format!(
                            "`{n}`: {} names resource `{}`, planned after the town",
                            what("near"),
                            near.resource
                        ));
                    }
                    Some(_) => {}
                }
                positive(&what("near.within"), near.within)?;
            }
            for (a, w) in &d.archetypes {
                archetype(&what("archetypes"), a)?;
                if !(*w >= 0.0 && w.is_finite()) {
                    return Err(format!("`{n}`: {} weights must be 0 or more", what("archetypes")));
                }
            }
            fraction(&what("fill"), d.fill)?;
            if !(1..=4).contains(&d.rows) {
                return Err(format!("`{n}`: {} must be 1..4", what("rows")));
            }
            fraction(&what("rise"), d.rise)?;
            ordered(&what("gap"), d.gap)?;
            not_negative(&what("yard"), d.yard)?;
            if d.frontage == Frontage::Courtyard && d.enclosure.is_none() {
                return Err(format!("`{n}`: {} courtyard frontage needs an `enclosure` (its front)", what("frontage")));
            }
            if let Some(e) = &d.enclosure {
                positive(&what("enclosure.height"), e.height)?;
                positive(&what("enclosure.thickness"), e.thickness)?;
                positive(&what("enclosure.every"), e.every)?;
                not_negative(&what("enclosure.between"), e.between)?;
                positive(&what("enclosure.depth"), e.depth)?;
                if !(e.gate >= 3.4 && e.gate.is_finite()) {
                    return Err(format!(
                        "`{n}`: {} must be at least 3.4 metres (a doorway's approach)",
                        what("enclosure.gate")
                    ));
                }
                material(&what("enclosure.material"), &e.material)?;
            }
            ordered(&what("setback"), d.setback)?;
            if d.gap[0] < 0.0 || d.setback[0] < 0.0 {
                return Err(format!("`{n}`: {} and setback must be 0 or more", what("gap")));
            }
            integra_math::color::hex_rgb(&d.color)
                .map_err(|e| format!("`{n}`: {}: `{}`: {e}", what("color"), d.color))?;
        }

        if self.archetypes.is_empty() {
            return Err(format!("`{n}`: archetypes needs at least one"));
        }
        unique("archetypes", self.archetypes.iter().map(|a| a.name.as_str()).collect())?;
        for a in &self.archetypes {
            let what = |f: &str| format!("archetypes `{}`.{f}", a.name);
            ordered(&what("width"), a.width)?;
            ordered(&what("depth"), a.depth)?;
            positive(&what("width[0]"), a.width[0])?;
            positive(&what("depth[0]"), a.depth[0])?;
            if a.width[1] > 60.0 || a.depth[1] > 60.0 {
                return Err(format!("`{n}`: {} at most 60 metres", what("width and depth")));
            }
            if a.floors[0] == 0 || a.floors[0] > a.floors[1] || a.floors[1] > 12 {
                return Err(format!("`{n}`: {} must be [low, high], 1 <= low <= high <= 12", what("floors")));
            }
            positive(&what("floor_height"), a.floor_height)?;
            positive(&what("pitch"), a.pitch)?;
            if !(a.overhang >= 0.0 && a.overhang <= 3.0) {
                return Err(format!("`{n}`: {} must be 0..3 metres", what("overhang")));
            }
            if !(a.step >= 0.0 && a.step <= 3.0) {
                return Err(format!("`{n}`: {} must be 0..3 metres", what("step")));
            }
            for (f, x) in [("tank", a.tank), ("balcony", a.balcony), ("awning", a.awning), ("sign", a.sign)] {
                fraction(&what(f), x)?;
            }
            if a.foundations.is_empty() {
                return Err(format!("`{n}`: {} needs at least one", what("foundations")));
            }
            if let Some(r) = &a.raise {
                if !(1..=2).contains(&r.floors) || a.floors[1] + r.floors > 12 {
                    return Err(format!(
                        "`{n}`: {} must be 1 or 2, and floors[1] plus it at most 12",
                        what("raise.floors")
                    ));
                }
                positive(&what("raise.height"), r.height)?;
            }
            if let Some(g) = &a.garden {
                positive(&what("garden.depth"), g.depth)?;
                if g.depth > 30.0 {
                    return Err(format!("`{n}`: {} at most 30 metres", what("garden.depth")));
                }
                let rising = g.sizes.windows(2).all(|w| w[0] < w[1]);
                if g.sizes.is_empty()
                    || g.sizes.len() > MOST_GARDEN_SIZES
                    || !rising
                    || g.sizes[0] <= 0.0
                    || g.sizes.last() != Some(&1.0)
                {
                    return Err(format!(
                        "`{n}`: {} must be 1..={MOST_GARDEN_SIZES} shares of its depth, each above the last and above 0, the last 1",
                        what("garden.sizes")
                    ));
                }
                positive(&what("garden.edge.height"), g.edge.height)?;
                positive(&what("garden.edge.thickness"), g.edge.thickness)?;
                material(&what("garden.edge.material"), &g.edge.material)?;
            }
            if let Some(f) = &a.front
                && !(f.depth >= 1.5 && f.depth <= 10.0)
            {
                return Err(format!("`{n}`: {} must be 1.5..10 metres", what("front.depth")));
            }
            let m = &a.materials;
            for choice in [&m.wall, &m.frame, &m.roof, &m.floor, &m.base].into_iter().chain(&m.accent) {
                if choice.names().is_empty() {
                    return Err(format!("`{n}`: {} lists no material", what("materials")));
                }
                for name in choice.names() {
                    material(&what("materials"), name)?;
                }
            }
        }

        unique("resources", self.resources.iter().map(|r| r.name.as_str()).collect())?;
        for r in &self.resources {
            let what = |f: &str| format!("resources `{}`.{f}", r.name);
            road(&what("road"), &r.road)?;
            ordered(&what("distance"), r.distance)?;
            for (f, x) in [("shore", r.shore), ("slope", r.slope), ("flow", r.flow)] {
                if let Some(x) = x {
                    ordered(&what(f), x)?;
                }
            }
            if let Some(e) = r.edge {
                positive(&what("edge"), e)?;
            }
            if r.count > 16 {
                return Err(format!("`{n}`: {} must be at most 16", what("count")));
            }
            positive(&what("separation"), r.separation)?;
            positive(&what("radius"), r.radius)?;
            not_negative(&what("clear"), r.clear)?;
            not_negative(&what("open"), r.open)?;
            not_negative(&what("overlook"), r.overlook)?;
            sided(&format!("resources `{}`", r.name), r.side)?;
            if r.anchor == Anchor::Gate && !walled {
                return Err(format!("`{n}`: {} `gate` needs the town's `structure` (its gates)", what("anchor")));
            }
            if r.after_town && (r.open > 0.0 || r.overlook > 0.0 || r.anchor != Anchor::Core) {
                return Err(format!(
                    "`{n}`: {} is planned after the town: no `open`, `overlook` or `anchor`",
                    what("after_town")
                ));
            }
            if let Some(a) = &r.archetype {
                archetype(&what("archetype"), a)?;
                if r.after_town {
                    return Err(format!(
                        "`{n}`: {} is planned after the town, so it takes no archetype",
                        what("archetype")
                    ));
                }
            }
        }
        // A place set by hand: where, facing which way, on what floor and how big.
        let spot = |what: &str, s: &Spot| -> Result<(), String> {
            if !(s.at[0].is_finite() && s.at[1].is_finite()) {
                return Err(format!("`{n}`: {what}.at must be finite"));
            }
            if s.facing > 3 {
                return Err(format!("`{n}`: {what}.facing must be 0..3 (quarter turns), is {}", s.facing));
            }
            if s.loose && s.floor.is_some() {
                return Err(format!("`{n}`: {what} is `loose` on the ground, and has a `floor` of its own"));
            }
            if s.floor.is_some_and(|f| !f.is_finite()) {
                return Err(format!("`{n}`: {what}.floor must be finite"));
            }
            if let Some([w, d]) = s.size {
                positive(&format!("{what}.size"), w)?;
                positive(&format!("{what}.size"), d)?;
                if w > 60.0 || d > 60.0 {
                    return Err(format!("`{n}`: {what}.size at most 60 metres"));
                }
            }
            Ok(())
        };
        unique("landmarks", self.landmarks.iter().map(|l| l.name.as_str()).collect())?;
        for l in &self.landmarks {
            archetype(&format!("landmarks `{}`.archetype", l.name), &l.archetype)?;
            if (l.at == Place::Spot) != !l.spots.is_empty() {
                return Err(format!(
                    "`{n}`: landmarks `{}` needs `spots` exactly when it is `\"at\": \"spot\"`",
                    l.name
                ));
            }
            for (k, s) in l.spots.iter().enumerate() {
                spot(&format!("landmarks `{}`.spots[{k}]", l.name), s)?;
            }
            ordered(&format!("landmarks `{}`.distance", l.name), l.distance)?;
            not_negative(&format!("landmarks `{}`.clear", l.name), l.clear)?;
            not_negative(&format!("landmarks `{}`.seen", l.name), l.seen)?;
            if let Some(r) = &l.road {
                road(&format!("landmarks `{}`.road", l.name), r)?;
            }
            if l.count > 16 {
                return Err(format!("`{n}`: landmarks `{}`.count must be at most 16", l.name));
            }
        }
        unique("furnishings", self.furnish.iter().map(|f| f.name.as_str()).collect())?;
        for f in &self.furnish {
            let what = |x: &str| format!("furnish `{}`.{x}", f.name);
            for r in &f.along {
                road(&what("along"), r)?;
            }
            for d in &f.districts {
                if self.district(d).is_none() {
                    return Err(format!("`{n}`: {} names district `{d}`, not in `districts`", what("districts")));
                }
            }
            if let Some(r) = &f.resource {
                match self.resource(r) {
                    None => {
                        return Err(format!("`{n}`: {} names resource `{r}`, not in `resources`", what("resource")));
                    }
                    Some(i) if self.resources[i].after_town => {
                        return Err(format!(
                            "`{n}`: {} names resource `{r}`, planned after the town",
                            what("resource")
                        ));
                    }
                    Some(_) => {}
                }
            }
            if f.along.is_empty()
                && f.resource.is_none()
                && f.districts.is_empty()
                && f.spots.is_empty()
                && f.plaza.is_none()
                && f.gates.is_none()
            {
                return Err(format!(
                    "`{n}`: {} needs `along`, `resource`, `districts`, `plaza`, `gates` or `spots`",
                    what("item")
                ));
            }
            if let Some(inset) = f.gates {
                not_negative(&what("gates"), inset)?;
                if !walled {
                    return Err(format!("`{n}`: {} needs the town's `structure` (its gates)", what("gates")));
                }
            }
            if let Some(inset) = f.plaza {
                not_negative(&what("plaza"), inset)?;
                if inset >= self.core.plaza {
                    return Err(format!("`{n}`: {} must be less than core.plaza", what("plaza")));
                }
            }
            for (k, s) in f.spots.iter().enumerate() {
                let at = what(&format!("spots[{k}]"));
                spot(&at, s)?;
                if s.size.is_some() {
                    return Err(format!("`{n}`: {at}.size: a furnishing is its item's size"));
                }
            }
            positive(&what("every"), f.every)?;
            fraction(&what("chance"), f.chance)?;
            material(&what("material"), &f.material)?;
            if let Some(a) = &f.accent {
                material(&what("accent"), a)?;
            }
        }
        let c = &self.composition;
        for (k, w) in c.wealth.iter().enumerate() {
            positive(&format!("composition.wealth[{k}]"), *w)?;
            if k > 0 && c.wealth[k - 1] >= *w {
                return Err(format!("`{n}`: composition.wealth must ascend"));
            }
        }
        if c.wealth.len() > 8 {
            return Err(format!("`{n}`: composition.wealth has at most 8 bounds"));
        }
        if let Some(v) = &c.views {
            positive("composition.views.width", v.width)?;
            positive("composition.views.reach", v.reach)?;
            positive("composition.views.eye", v.eye)?;
            fraction("composition.views.drop", v.drop)?;
            positive("composition.views.clear", v.clear)?;
            if let Some(e) = v.every {
                positive("composition.views.every", e)?;
            }
            if v.plaza > 64 {
                return Err(format!("`{n}`: composition.views.plaza must be at most 64"));
            }
        }
        if let Some(b) = &c.bends {
            for r in &b.roads {
                road("composition.bends.roads", r)?;
            }
            positive("composition.bends.run", b.run)?;
            positive("composition.bends.offset", b.offset)?;
        }
        if let Some(s) = &c.sun {
            road("composition.sun.path", &s.path)?;
            let [x, z] = s.toward;
            if !(x.is_finite() && z.is_finite() && x * x + z * z > 1e-6) {
                return Err(format!("`{n}`: composition.sun.toward must be a direction, is {:?}", s.toward));
            }
        }
        for (slot, choice) in &self.fittings.slots {
            if choice.names().is_empty() {
                return Err(format!("`{n}`: fittings.{slot} lists no material"));
            }
            for name in choice.names() {
                material(&format!("fittings.{slot}"), name)?;
            }
        }
        if self.materials.is_empty() || self.materials.len() > MAX_NAMES {
            return Err(format!("`{n}`: materials needs 1 to {MAX_NAMES}"));
        }
        for (name, m) in &self.materials {
            integra_math::color::hex_rgb(&m.color)
                .map_err(|e| format!("`{n}`: materials `{name}`.color `{}`: {e}", m.color))?;
            fraction(&format!("materials `{name}`.roughness"), m.roughness)?;
            self.weathering_of(m).check().map_err(|e| format!("`{n}`: materials `{name}`.weathering: {e}"))?;
            positive(&format!("materials `{name}`.scale"), m.scale)?;
            if !(m.emissive >= 0.0 && m.emissive.is_finite()) {
                return Err(format!("`{n}`: materials `{name}`.emissive must be 0 or more"));
            }
        }
        self.dressing.check(self)
    }

    /// Checks that everything placed by hand (routes' points, landmarks' and furnishings' spots)
    /// lies on the land, `bounds` its `[min x, min z, max x, max z]`.
    pub fn check_placed(&self, bounds: [f32; 4]) -> Result<(), String> {
        let n = &self.name;
        let on = |[x, z]: [f32; 2]| x >= bounds[0] && x <= bounds[2] && z >= bounds[1] && z <= bounds[3];
        let routes =
            self.routes.iter().flat_map(|r| r.through.iter().map(move |p| (format!("routes `{}`", r.name), *p)));
        let landmarks =
            self.landmarks.iter().flat_map(|l| l.spots.iter().map(move |s| (format!("landmarks `{}`", l.name), s.at)));
        let furnish =
            self.furnish.iter().flat_map(|f| f.spots.iter().map(move |s| (format!("furnish `{}`", f.name), s.at)));
        for (what, p) in routes.chain(landmarks).chain(furnish) {
            if !on(p) {
                return Err(format!("`{n}`: {what} places {p:?} off the land ({bounds:?})"));
            }
        }
        Ok(())
    }

    /// Checks against the land a town is planned on: every zone it names exists, and those it
    /// paints are painted zones.
    pub fn check_land(&self, land: &integra_terrain::Recipe) -> Result<(), String> {
        let n = &self.name;
        for r in &self.resources {
            for z in &r.zones {
                if land.zone(z).is_none() {
                    return Err(format!(
                        "`{n}`: resources `{}` names zone `{z}`, not in the land `{}`",
                        r.name, land.name
                    ));
                }
            }
        }
        for (what, zone) in [("road", &self.paint.road), ("plaza", &self.paint.plaza), ("yard", &self.paint.yard)] {
            if let Some(z) = zone {
                let index = land
                    .zone(z)
                    .ok_or_else(|| format!("`{n}`: paint.{what} names zone `{z}`, not in the land `{}`", land.name))?;
                if !land.zones.rules[index].painted {
                    return Err(format!("`{n}`: paint.{what}: zone `{z}` of the land must be `\"painted\": true`"));
                }
            }
        }
        Ok(())
    }
}
