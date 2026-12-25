//! Terrain recipes: everything a biome is, as JSON a person or a language model writes, reads,
//! diffs and patches. See the crate documentation for the format; the types here are that
//! format, field for field. Unknown fields are errors, every object may carry a `"note"`.

use std::collections::BTreeMap;

use integra_math::color::hex_rgb;
use integra_math::hash::Fnv64;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::noise::NoiseKind;

mod growth;
mod stretches;
mod water;

pub use self::growth::{Edge, Fall, Groves, Kin, Niche, Rests};
pub use self::stretches::{Mouths, Stretch, StretchRiver, StretchView};
pub use self::water::{Moisture, Water};

/// A whole biome: map size, how the ground is shaped and weathered, where water settles, what
/// grows where, and what is scattered over it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Width (X) and depth (Z) of the map in metres, centred on the origin.
    pub size: [f32; 2],
    /// Metres between height samples.
    #[serde(default = "one")]
    pub cell: f32,
    pub shape: Shape,
    /// Landscape evolution after the shape, before weathering (absent: the shape is the ground).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evolve: Option<Evolve>,
    /// The prevailing wind and the rain it brings ([`crate::climate`]; absent: rain is even).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub climate: Option<crate::climate::Climate>,
    /// Running water traced down the land's drainage ([`crate::streams`]; absent: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streams: Option<crate::streams::Streams>,
    #[serde(default)]
    pub erosion: Erosion,
    #[serde(default)]
    pub water: Water,
    #[serde(default)]
    pub moisture: Moisture,
    pub zones: Zones,
    #[serde(default)]
    pub scatter: Vec<ScatterLayer>,
    /// Ground cover drawn as blades (drawing only: not part of the fingerprint).
    #[serde(default, skip_serializing)]
    pub cover: Vec<CoverLayer>,
    /// Small things on the ground drawn as instanced props (drawing only: not part of the
    /// fingerprint). See [`crate::details`].
    #[serde(default, skip_serializing)]
    pub details: Vec<DetailLayer>,
    /// Colour fields painted over the ground's colours (drawing only: not part of the
    /// fingerprint), in order. See [`Pigment`].
    #[serde(default, skip_serializing)]
    pub pigments: Vec<Pigment>,
    /// A value 0..1 over the map from one end to the other ([`RampSpec`]): what blends one look
    /// into another (zones' `far` colours, layers' `ramp` weights).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<RampSpec>,
}

/// The ground before weathering: a base height plus layers of noise, a border, and basins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Height everything starts from, metres.
    #[serde(default)]
    pub base: f32,
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub edges: Option<Edges>,
    #[serde(default)]
    pub basins: Option<Basins>,
    /// A bending line from the map's +Z edge to its -Z edge along which the land runs: a floor
    /// that follows it, walls that follow its edges, a height profile and steps along it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub course: Option<CourseSpec>,
    /// Layers applied after weathering, so what they raise keeps its sharp edges (mesas,
    /// plateaus, ledges): as `layers`, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub late: Vec<Layer>,
    /// Stepped ground cut after weathering (paddies, terraced slopes), in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terraces: Vec<Terraces>,
    /// A worn trail along the course (needs `course`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathSpec>,
    /// A river along the course, in pools stepping down it (needs `course`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub river: Option<RiverSpec>,
    /// One small pond carved into the course's floor off its path, last (needs `course`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pond: Option<PondSpec>,
}

/// The course: a line from the map's +Z edge (`along` 0) to its -Z edge (`along` 1) through
/// `bends` points swaying to alternate sides, with a floor `width` wide around it (and side
/// `pockets`). With `shape.edges`, the walls rise beyond the floor's edge as they do at the map's
/// border, so the valley bends with the line; near the border that rises from the floor's
/// edge too, so a floor is never in its foot. Its `profile` and `steps` raise the ground along it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseSpec {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How many bends, inclusive range.
    pub bends: [u32; 2],
    /// How far a bend sways, 0..1 of the room the line has between the map's sides (less the
    /// floor's half width and `margin`).
    pub sway: f32,
    /// Metres kept between the floor's edge and the map's sides.
    #[serde(default)]
    pub margin: f32,
    /// The floor's full width range, metres, varying along the line.
    pub width: [f32; 2],
    /// Feature size of the floor width's variation along the line, metres.
    #[serde(default = "width_scale")]
    pub width_scale: f32,
    /// Height added along the line, `[along, low, high]` points in order of `along` (0..1), the
    /// height at each drawn per map from its range, eased between them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile: Vec<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Steps>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pockets: Option<Pockets>,
    /// The ground rising towards both ends of the line, `[rise, length]`: `rise` metres at an
    /// end, eased out over `length` metres along the line, so the ends stand dry above the floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<[f32; 2]>,
    /// The stretches it is made of, one after another ([`Stretch`]); with them the line bends once
    /// in each instead of by `bends`, and its floor is as wide as they say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stretches: Vec<Stretch>,
    /// Its valley going on beyond the map at both ends ([`Mouths`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouths: Option<Mouths>,
}

/// Steps along the course: the ground rises (or falls, for a negative height) by `height` across
/// a riser `sharp` metres long, its edge meandering across the floor by `skew` metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Steps {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub count: [u32; 2],
    /// Height range of one step, metres (negative: down towards `along` 1).
    pub height: [f32; 2],
    /// Length of a riser along the line, metres.
    pub sharp: f32,
    #[serde(default)]
    pub skew: f32,
}

/// Bays off the course's floor: each leaves the floor's edge at a random point on a random side,
/// running out `length` metres, `width` wide at its mouth and rounding off at its end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pockets {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub count: [u32; 2],
    pub length: [f32; 2],
    pub width: [f32; 2],
}

/// Ground cut into steps of `step` metres where `mask` holds (all of it without one) and the
/// ground is within `height`: flat treads, a riser taking `riser` of each step (0..1: 0.1 a wall,
/// 0.6 a slope), and a `lip` metres high round each tread's outer edge, so a tread holds water.
/// The steps are whole multiples of `step` above 0; the ground between `height`'s low end and the
/// first step over it is one tread at that low end, never cut down below it.
///
/// Where farmers would cut them: `tread` (`[least, full]` metres) keeps them off ground so steep
/// that a step would leave a tread narrower than `least` (cut whole where it leaves `full` or
/// more, faded between), the slope read across `full` metres; `above` (a [`Band`] of metres
/// above the floor, the lowest ground within [`crate::habitat::FLOOR_REACH`]) keeps them within
/// the reach of the water, off the floor itself and below the spring line. Where they fade, the
/// steps soften into the slope rather than ending at a cut.
///
/// `bed`: the water standing on them is no deeper than this, metres: whatever lies under it is filled
/// up level, as a paddy's bed is puddled, so a crop stands in it (a river's pools, a stream's and the
/// `pond` keep theirs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terraces {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub step: f32,
    #[serde(default = "riser")]
    pub riser: f32,
    #[serde(default)]
    pub lip: f32,
    /// How far in from a tread's outer edge its lip reaches, metres.
    #[serde(default = "one")]
    pub lip_width: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Mask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tread: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bed: Option<f32>,
}

/// A trail along the course (its line `offset` and `meander`ing from the course's): the ground along its line, averaged over `smooth` metres and kept
/// within `grade` (rise/run) so it climbs steps on ramps cut and filled into them, sunk `cut`
/// metres, laid `width` wide and blended into the land over `shoulder` metres each side. Where it
/// lies under the land or over it the land beside it is laid back at `lay` (rise/run) for a few
/// metres, never a slot or a dam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathSpec {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Its line: the course's, `offset` metres to its +X side, wandering by `meander`.
    #[serde(default)]
    pub offset: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meander: Option<NoiseAmount>,
    pub width: f32,
    pub shoulder: f32,
    #[serde(default)]
    pub cut: f32,
    #[serde(default = "path_smooth")]
    pub smooth: f32,
    #[serde(default = "path_grade")]
    pub grade: f32,
    #[serde(default = "path_lay")]
    pub lay: f32,
    /// Level ground laid on the path, `[along, radius]` each: at least `radius` metres round the
    /// path's point `along` of the way (0..1), at the path's height there (where a game sets its
    /// camps and sites down), its edge as uneven and its banks as gentle as ground that was level
    /// already.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landings: Vec<[f32; 2]>,
}

/// A river along the course: a channel `width` wide (varying along it) and `depth` deep, its
/// water `sunk` metres below the lowest ground upstream of it, in pools that step down at least
/// `step` metres each (falls where the ground drops), banks blending into the land over `bank`
/// metres. It flows whichever way has it cut the least into the land, and the course's floor is let
/// down with it: nowhere does it stand far over the lowest ground upstream along its line, a hump the
/// river would lie in a trench through. With `pits` (metres), every hollow along its line shorter
/// than that (a pool let into a marsh's floor) is one it fills and runs on out of at its lip,
/// rather than a low point its water must sink to and then cut its way up from. Ground higher than
/// its banks is laid back from them at `lay` (rise/run), so it lies in a dale of its own and never
/// in a trench. What it does along the way (broaden, part round an island, leave the road, cross it)
/// its course's stretches say ([`StretchRiver`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverSpec {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Its line: the course's, `offset` metres to its +X side, wandering by `meander`.
    #[serde(default)]
    pub offset: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meander: Option<NoiseAmount>,
    pub width: [f32; 2],
    pub depth: f32,
    #[serde(default = "half")]
    pub sunk: f32,
    pub step: f32,
    pub bank: f32,
    #[serde(default = "river_lay")]
    pub lay: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pits: f32,
}

/// A pond in the course's floor (`shape.pond`, [`crate::pond`]): a hollow `radius` metres across
/// (a range, drawn per map) with a natural shore, `depth` metres below the lowest ground round
/// that shore, so it holds water that deep; its middle `along` the course within its range, at
/// least `inside` metres in from the floor's edge (negative: out into the foot of its walls), its
/// shore `clear` metres from the path, the river and every landing of the path, where the ground
/// is at most `max_slope` steep. Banks blend over `bank` metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PondSpec {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub radius: [f32; 2],
    pub depth: f32,
    pub along: [f32; 2],
    #[serde(default)]
    pub inside: f32,
    pub clear: f32,
    pub max_slope: f32,
    pub bank: f32,
}

/// The ramp: `along` (0 at the map's +Z end to 1 at its -Z end; along the course's line where
/// there is one) eased from `from` to `to`, its border meandering by `noise` (`amount` in shares
/// of the length). `smooth` (metres) evens `along` out over about that reach first: off a bending
/// course the nearest point of its line can leap from one leg to the next, and the blend with it,
/// which would draw a hard line across the walls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RampSpec {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub from: f32,
    pub to: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise: Option<NoiseAmount>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub smooth: f32,
}

fn width_scale() -> f32 {
    90.0
}
fn riser() -> f32 {
    0.25
}
fn path_smooth() -> f32 {
    12.0
}
fn path_grade() -> f32 {
    0.35
}
fn path_lay() -> f32 {
    0.38
}
fn river_lay() -> f32 {
    0.55
}

/// One noise layer of the ground.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(default)]
    pub noise: NoiseKind,
    /// Size of the largest features, metres.
    pub scale: f32,
    #[serde(default = "five")]
    pub octaves: u32,
    #[serde(default = "two")]
    pub lacunarity: f32,
    #[serde(default = "half")]
    pub gain: f32,
    /// Metres per unit of noise.
    pub amplitude: f32,
    /// Added to the noise before scaling (shifts fBm's -1..1, ridged's 0..1).
    #[serde(default)]
    pub bias: f32,
    #[serde(default)]
    pub op: Op,
    #[serde(default)]
    pub warp: Option<WarpSpec>,
    #[serde(default)]
    pub mask: Option<Mask>,
}

/// How a layer combines with the ground so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    /// `ground + value · mask`.
    #[default]
    Add,
    /// `max(ground, value)` where masked: plateaus, mesas.
    Max,
    /// `min(ground, value)` where masked: flattened floors, carved terraces.
    Min,
}

/// Domain warp of a layer's sample positions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpSpec {
    /// Feature size of the bending, metres.
    pub scale: f32,
    /// Largest displacement, metres.
    pub amount: f32,
    #[serde(default = "three")]
    pub octaves: u32,
}

/// Where a layer applies, 0..1: a low-frequency fBm region thresholded by `from`..`to`
/// (smoothstep; fBm is about -1..1). `edge` adds closeness to the map's border (1 at the edge,
/// 0 at `edges.width` in) times its weight to the noise before the threshold, so the layer
/// gathers towards the border yet keeps gaps; without a `scale` the mask is just that term.
/// `warp` bends where the region noise is read (a domain warp, as a layer's), so its patches
/// bay, jut and run together instead of rounding off into blobs. `height` (a [`Band`] of the
/// ground's height in metres, as it stands when the layer is applied) weighs it last, so a layer
/// keeps to low ground (pools let into a floor, not pits sunk into the hills round it) or high.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mask {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Feature size of the region noise, metres; omit for no noise region (edge only).
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default = "three")]
    pub octaves: u32,
    #[serde(default)]
    pub from: f32,
    #[serde(default = "half")]
    pub to: f32,
    /// Weight of closeness to the map's border, added to the noise (see above).
    #[serde(default)]
    pub edge: f32,
    /// Weight of closeness to the map's centre, `[weight, reach]`: `weight` at the centre falling
    /// to 0 at `reach` metres from it, added to the noise like `edge` (land that gathers round
    /// a play space in the middle of a backdrop, open country further out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre: Option<[f32; 2]>,
    /// Where `centre` and `outline` measure from, `[x, z]` metres from the map's centre (none:
    /// the map's centre): a headland, a knoll, a hollow of its own somewhere on the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
    /// Weight of being inside a shape drawn by hand round the map's centre (or `at`): a
    /// sinkhole's walls, a plateau's edge, a lake's shore where they must be, bays and buttresses
    /// and all, not where noise puts them. Added to the noise like `centre`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Outline>,
    /// Weight of closeness to the course's line, `[weight, reach]` as `centre` (negative: kept
    /// off it). Needs `shape.course`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<[f32; 2]>,
    /// Weight of closeness to a view's ground, `[weight, reach]`: `weight` on it falling to 0 at `reach`
    /// metres out of it (negative: what would stand before what is looked at is kept off it). Needs a
    /// stretch of the course with a `view` ([`crate::view`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<[f32; 2]>,
    /// Use `1 - mask`.
    #[serde(default)]
    pub invert: bool,
    /// Masks with the same region name share their noise, so several layers (a massif and its
    /// crests) cover the same ground. Default: the layer's own name.
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<WarpSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Band>,
}

/// A shape round a point, star-shaped from it: its distance from the point on `radii.len()`
/// bearings evenly spaced, the first towards -Z, turning towards +X (clockwise seen from above),
/// joined by a closed Catmull-Rom spline through them. A mask's term is `weight` inside it,
/// falling to nothing outside it over `reach` metres either side of the line (measured along
/// the bearing, so a wall drawn obliquely only stands steeper): with `from`..`to` close round
/// `weight / 2` the ground's edge stands on the line, as sheer as their span is narrow. A weight
/// under nothing holds the noise down inside the shape instead: the layer only outside it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    /// Metres from the point on each bearing, at least three.
    pub radii: Vec<f32>,
    pub weight: f32,
    /// Half the span the term falls over, metres.
    pub reach: f32,
}

impl Outline {
    /// The shape's distance from its point on the bearing `turns` (0..1 from -Z towards +X).
    pub fn radius(&self, turns: f32) -> f32 {
        let n = self.radii.len();
        let u = turns * n as f32;
        let i = u.floor();
        let f = u - i;
        let at = |k: i64| self.radii[k.rem_euclid(n as i64) as usize];
        let i = i as i64;
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        0.5 * (2.0 * p1
            + (p2 - p0) * f
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f * f
            + (3.0 * p1 - p0 - 3.0 * p2 + p3) * f * f * f)
    }
}

/// The border: raised into a rim (a valley closed by mountains) or lowered (an island).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edges {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How far in from the edge the border reaches, metres.
    pub width: f32,
    /// Height added at the very edge, metres (negative lowers it).
    pub height: f32,
    /// Makes the border meander: feature size (metres) and amount (0..1, of the width it varies
    /// by and half the width it bends by).
    #[serde(default)]
    pub wobble: Option<Wobble>,
    /// How much of the border each side has, `[west, east, north, south]` (the -X, +X, -Z and +Z
    /// edges), 0..1: a valley is walled where its sides are 1 and opens where its water leaves
    /// (0), the border fading between them round the corners. All 1 when absent.
    #[serde(default = "every_side", skip_serializing_if = "is_every_side")]
    pub sides: [f32; 4],
}

fn every_side() -> [f32; 4] {
    [1.0; 4]
}

fn is_every_side(sides: &[f32; 4]) -> bool {
    *sides == every_side()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wobble {
    pub scale: f32,
    pub amount: f32,
}

/// Hollows carved into the ground after weathering, so a biome can count on lakes forming:
/// water settles into them up to where they spill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Basins {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How many, inclusive range (drawn per map).
    pub count: [u32; 2],
    /// Radius range, metres.
    pub radius: [f32; 2],
    /// Depth range at the centre, metres.
    pub depth: [f32; 2],
    /// Only where the ground is at most this high, metres.
    #[serde(default = "huge")]
    pub max_height: f32,
    /// Only where the ground is at most this steep (rise/run).
    #[serde(default = "huge")]
    pub max_slope: f32,
    /// Keep centres this far from the map's edge, metres.
    #[serde(default)]
    pub edge_margin: f32,
    /// Keep centres this far apart, metres.
    #[serde(default)]
    pub spacing: f32,
    /// Only where at least this much ground drains, m² (the land's water routed over it, every
    /// hollow filled to where it spills): lakes on the valley's own streams, where they gather,
    /// rather than wherever the ground is low. 0: anywhere.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub drained: f32,
    /// Lobed rather than round: each hollow the union of several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobes: Option<Lobes>,
}

/// A basin as several hollows run together (a wetland's pools, lobed, merging and braiding,
/// not craters): its own and `count` more (a range, drawn per basin), each a share of its radius
/// across and shallower, set out from its middle by up to `spread` radii, every shore pushed
/// about by noise `warp` radii.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lobes {
    pub count: [u32; 2],
    pub spread: f32,
    pub warp: f32,
}

fn is_zero(x: &f32) -> bool {
    *x == 0.0
}

/// Weathering: running water's work, by one of two methods (simulated droplets, or the erosion
/// filter's gullies), and material sliding down slopes steeper than a talus limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Erosion {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// How running water wears the ground, one method or the other (absent: it does not).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hydraulic: Option<Hydraulic>,
    /// Steepest stable slope (rise/run) for thermal erosion (0: none).
    pub talus: f32,
    pub talus_passes: u32,
    /// 0..1: fraction of the excess moved per pass.
    pub talus_rate: f32,
}

impl Default for Erosion {
    fn default() -> Self {
        Erosion { note: None, hydraulic: None, talus: 0.0, talus_passes: 0, talus_rate: 0.5 }
    }
}

/// Landscape evolution ([`crate::evolve`]): the shaped ground read as uplift, and the land grown
/// from it by rivers cutting (the stream power law), hollows filling and hillslopes creeping.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Evolve {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// Map samples per simulation sample, each way (the simulation's last row and column may
    /// reach past the map's edge, its ground carried on from the edge).
    pub coarse: u32,
    /// Steps of the simulation over the whole uplift.
    pub steps: u32,
    /// Share of its uplift the land starts with (0: flat; more: drainage follows the shape more).
    pub start: f32,
    /// How readily rivers cut (`K` of the stream power law, per unit of the run's time and per
    /// metre of √area): more makes a more mature, deeply dissected land.
    pub erodibility: f32,
    /// How far hillslope creep reaches over the run, metres (rounds hilltops and shoulders).
    pub diffusion: f32,
    pub outlets: Outlets,
    /// Rock beds of alternating hardness (absent: the rock is the same everywhere).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strata: Option<Strata>,
    /// Share of the shape's detail finer than the simulation's samples kept on top, 0..1.
    pub detail: f32,
    /// Glaciers above the snow line ([`crate::glacier`]; absent: no ice).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ice: Option<crate::glacier::Ice>,
    /// With a course: its floor is kept as shaped (its width, profile, ends and pockets: where the
    /// road and its sites are laid) and the grown land meets it over this many metres beyond the
    /// floor's edge. Absent: the floor grows like the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor: Option<f32>,
}

impl Default for Evolve {
    fn default() -> Self {
        Evolve {
            note: None,
            coarse: 2,
            steps: 150,
            start: 0.1,
            erodibility: 4.0,
            diffusion: 6.0,
            outlets: Outlets::Edges,
            strata: None,
            detail: 1.0,
            ice: None,
            floor: None,
        }
    }
}

/// Where water leaves the evolving land.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outlets {
    /// Off every edge of the map (an open land, a coast).
    #[default]
    Edges,
    /// At the lowest point of the border only: the land drains through one gap (a walled valley).
    Lowest,
}

/// Rock laid in beds `spacing` metres apart, the lower `hard` share of each hard (eroding at
/// `contrast` times the soft rate), the beds' heights rising `dip` (rise/run along X and Z) and
/// warped by `warp` (`[metres, scale]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Strata {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub spacing: f32,
    pub hard: f32,
    pub contrast: f32,
    #[serde(default)]
    pub dip: [f32; 2],
    #[serde(default = "no_warp")]
    pub warp: [f32; 2],
}

fn no_warp() -> [f32; 2] {
    [0.0, 100.0]
}

/// How running water wears the ground: written as an object with one key, the method's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Hydraulic {
    /// Simulated rain droplets ([`crate::erosion`]), before the talus slide.
    Droplets(Droplets),
    /// The erosion filter ([`crate::gullies`]), after the talus slide.
    Gullies(Gullies),
}

/// Hydraulic erosion by droplets: each runs downhill, picking up material where it speeds up and
/// dropping it where it slows down.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Droplets {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// Droplets per sample of the map.
    pub per_sample: f32,
    /// Steps a droplet lives.
    pub lifetime: u32,
    /// 0..1: how much a droplet keeps its direction instead of following the slope.
    pub inertia: f32,
    /// Sediment a droplet carries per unit of speed, water and descent.
    pub capacity: f32,
    pub min_capacity: f32,
    /// 0..1: fraction of free capacity taken from the ground per step.
    pub erode: f32,
    /// 0..1: fraction of excess sediment dropped per step.
    pub deposit: f32,
    /// 0..1: water lost per step.
    pub evaporate: f32,
    pub gravity: f32,
    /// Radius, in samples, over which a droplet erodes.
    pub radius: u32,
    /// Deepest that droplets may cut below the unweathered ground, metres.
    pub max_cut: f32,
}

impl Default for Droplets {
    fn default() -> Self {
        Droplets {
            note: None,
            per_sample: 1.0,
            lifetime: 40,
            inertia: 0.05,
            capacity: 4.0,
            min_capacity: 0.01,
            erode: 0.3,
            deposit: 0.3,
            evaporate: 0.02,
            gravity: 4.0,
            radius: 3,
            max_cut: 6.0,
        }
    }
}

/// The erosion filter ([`crate::gullies`]): branching gullies and ridges carved down slopes as
/// noise, finer octaves branching off the walls of coarser ones, fading out on flat ground.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Gullies {
    #[serde(skip_serializing)]
    pub note: Option<String>,
    /// Distance between neighbouring gullies of the coarsest octave, metres.
    pub spacing: f32,
    /// Height of the coarsest octave's ridges over its gully floors' midline on steep ground,
    /// metres (the full relief is twice this).
    pub depth: f32,
    /// How many octaves, each finer than the last (ones too fine for the map's samples are
    /// left out).
    pub octaves: u32,
    /// Each octave's spacing as a share of the one before.
    pub lacunarity: f32,
    /// Each octave's depth as a share of the one before.
    pub gain: f32,
    /// Slopes (rise/run): gentler than the first, ground has no gullies (it takes what `levels`
    /// makes of flat ground); from the second, they are cut in full; between, they fade in.
    pub slopes: [f32; 2],
    /// 0..1: where finer octaves may cut: 1 wherever coarser ones do, 0 only where coarser ones
    /// were cut in full (fine gullies kept to steep walls).
    pub detail: f32,
    /// 0..1: how sharp the ridges between gullies are (0: rounded like a wave, 1: knife edges).
    pub ridges: f32,
    /// 0..1: how sharp the gully floors are (0: rounded, 1: V-shaped creases).
    pub creases: f32,
    /// Heights, metres, at which flat ground counts as a valley floor (gullies merge into it)
    /// and as a peak (ridges run up into it), mixed between; absent: the shaped ground's lowest
    /// and highest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub levels: Option<[f32; 2]>,
}

impl Default for Gullies {
    fn default() -> Self {
        Gullies {
            note: None,
            spacing: 40.0,
            depth: 4.0,
            octaves: 4,
            lacunarity: 0.5,
            gain: 0.4,
            slopes: [0.2, 0.8],
            detail: 0.6,
            ridges: 0.4,
            creases: 0.4,
            levels: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
    pub weight: f32,
    pub reach: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoiseAmount {
    pub scale: f32,
    pub amount: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ramp {
    pub from: f32,
    pub to: f32,
    pub amount: f32,
}

/// What the ground is, sample by sample: the first rule whose conditions all hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zones {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Noise added to the values rules test, so borders between zones meander.
    #[serde(default)]
    pub jitter: Option<Jitter>,
    /// Feature size, metres, of the noise that mixes a zone's two colours (drawing only).
    #[serde(default = "patch_scale", skip_serializing)]
    pub patches: f32,
    /// In order; a sample no rule matches takes the last.
    pub rules: Vec<Zone>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Jitter {
    pub scale: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(default)]
    pub slope: f32,
    #[serde(default)]
    pub moisture: f32,
    /// Metres added to the distance to the waterline (beaches come and go along a shore).
    #[serde(default)]
    pub shore: f32,
    /// Metres added to the distance to the path's line, and to that from the edge of the course's floor.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub path: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub floor: f32,
}

/// One kind of ground. Every condition given must hold; ranges are inclusive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// One or two colours `#rrggbb`, mixed in patches (drawing only: not part of the
    /// fingerprint, so retuning colours keeps saved maps valid).
    #[serde(skip_serializing)]
    pub colors: Vec<String>,
    /// One or two colours the zone is drawn in where the ramp is 1, blended from `colors` at 0
    /// (drawing only). None: `colors` everywhere.
    #[serde(default, skip_serializing)]
    pub far: Option<Vec<String>>,
    /// Under water (`true`) or on land (`false`).
    #[serde(default)]
    pub water: Option<bool>,
    /// Ground height, metres.
    #[serde(default)]
    pub height: Option<[f32; 2]>,
    /// Rise over run (1 is 45°).
    #[serde(default)]
    pub slope: Option<[f32; 2]>,
    #[serde(default)]
    pub moisture: Option<[f32; 2]>,
    /// Signed distance to the waterline, metres: positive on land, negative in water.
    #[serde(default)]
    pub shore: Option<[f32; 2]>,
    /// Distance to the path's line, metres (needs `shape.path`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<[f32; 2]>,
    /// Distance out from the edge of the course's floor, metres, negative on it (needs
    /// `shape.course`): `[-1000, -14]` is the open middle of its wide reaches, and no ground at all
    /// where it narrows under 28.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<[f32; 2]>,
    /// Distance out of the nearest view's ground, metres, negative on it (needs a stretch with a `view`,
    /// [`crate::view`]): `[-1000, 0]` is what is open from end to end of such a stretch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<[f32; 2]>,
    /// How much of it a terrace is cut into (`shape.terraces`), 0..1: `[0.5, 1]` is terraced ground
    /// alone, its treads and risers, and `[0, 0.5]` all other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terraced: Option<[f32; 2]>,
    /// What the ground is made of, for drawing (not part of the fingerprint: it never changes
    /// what is generated).
    #[serde(default, skip_serializing)]
    pub material: Material,
    /// A zone the classifier never picks: a later stage paints it where it builds (roads, plazas,
    /// yards). Its conditions are ignored, and a sample no rule matches takes the last zone that
    /// is not painted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub painted: bool,
    /// A built bank (a terrace's riser, an embankment), turfed or faced: nothing loose lies on it,
    /// so no detail posed `ground` or `lying` (stones, litter, fallen branches) grows in it, only
    /// what roots there (drawing only: not part of the fingerprint).
    #[serde(default, skip_serializing)]
    pub bank: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// How much of each kind of surface detail a zone's ground shows when drawn, 0..1 each; what is
/// left of 1 is drawn plain, in the zone's colours alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    /// Bare rock: strata, cracks.
    #[serde(default)]
    pub rock: f32,
    /// Earth, sand or gravel with pebbles.
    #[serde(default)]
    pub soil: f32,
    /// Turf.
    #[serde(default)]
    pub grass: f32,
    /// Paving: dressed flagstones laid in joints (a plaza, a courtyard). Never with `rock`.
    #[serde(default)]
    pub paving: f32,
}

impl Material {
    /// `[rock, soil, grass, paving]`.
    pub fn weights(&self) -> [f32; 4] {
        [self.rock, self.soil, self.grass, self.paving]
    }
}

/// One kind of prop scattered over the map: trees, rocks, bushes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterLayer {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The model to draw it with, relative to the terrain recipe (drawing only): an
    /// integra-props recipe (a plant or a rock, built in variants and levels of detail) or an
    /// integra-model recipe. At scale 1 it should be `height` tall, its base at y = 0. Not part
    /// of the fingerprint.
    #[serde(default, skip_serializing)]
    pub model: Option<String>,
    /// Instances per m², by zone name (zones not listed get none).
    pub density: BTreeMap<String, f32>,
    /// Least distance between two instances of this layer, metres.
    pub spacing: f32,
    /// Extra distance kept from instances of earlier layers, beyond both radii, metres.
    #[serde(default)]
    pub clearance: f32,
    /// Footprint radius at scale 1, metres: what it collides with when `solid`.
    pub radius: f32,
    /// Height at scale 1, metres.
    pub height: f32,
    /// Bodies cannot pass through it (a cylinder of `radius` and `height`).
    #[serde(default)]
    pub solid: bool,
    /// Scale range.
    #[serde(default = "unit_range")]
    pub scale: [f32; 2],
    /// Not on ground steeper than this (rise/run).
    #[serde(default = "huge")]
    pub max_slope: f32,
    /// Signed distance to the waterline it needs, metres (see [`Zone::shore`]).
    #[serde(default)]
    pub shore: Option<[f32; 2]>,
    /// Groves and clearings: density varies with a noise of this feature size (metres), by
    /// `amount` (0: even, 1: all in groves).
    #[serde(default)]
    pub clumping: Option<NoiseAmount>,
    /// How far the base sits below the ground, metres at scale 1 (rocks bedded in).
    #[serde(default)]
    pub sink: f32,
    /// Radius of the crown at scale 1, metres: the ground beneath is drawn shaded and bare
    /// (drawing only; not part of the fingerprint).
    #[serde(default, skip_serializing)]
    pub canopy: f32,
    /// How many seeds its integra-props model is built from, neighbours picking different ones
    /// (1..=8): each is drawn apart from the others, so a map growing many kinds together draws
    /// fewer of each (drawing only; not part of the fingerprint).
    #[serde(default = "scatter_variants", skip_serializing)]
    pub variants: u32,
    /// What the distances its model's near levels of detail (full and far) reach are multiplied by
    /// (over 0, at most 2): under 1 for what nobody comes near, a wood behind a wall, whose
    /// coarsest level may then hand over to an impostor as soon as that is as sharp (drawing only;
    /// not part of the fingerprint).
    #[serde(default = "one", skip_serializing)]
    pub detail: f32,
    /// Whether it casts shadows: undergrowth standing by the thousand in a wood's shade need not
    /// (drawing only; not part of the fingerprint).
    #[serde(default = "yes", skip_serializing)]
    pub shadows: bool,
    /// Density weight where the ramp is 0 and where it is 1 (none: 1 everywhere).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<[f32; 2]>,
    /// Where its blocks come from: density follows the rock fallen from steep ground above and
    /// lying in stream beds, not zones alike (see [`crate::habitat`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fall: Option<Fall>,
    /// The niche it grows in: bands of what the land offers, multiplying its density.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub niche: Option<Niche>,
    /// Stands seeded round parent trees, with edges and clearings between them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groves: Option<Groves>,
    /// Thicker along the edges of earlier tall layers, outside their crowns (an ecotone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<Edge>,
    /// Grown beside instances of earlier layers instead of wherever its own chance falls (a stump by
    /// its fallen trunk, small stones about a large one): how many and how near is `kin`'s, and
    /// `density` only says in which zones it may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kin: Option<Kin>,
    /// How it lies on sloping ground (a rock, a trunk). Without it, it stands with its middle on the
    /// ground, as what is rooted there does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rests: Option<Rests>,
    /// Set out by hand: one in the middle of every square of `spacing` metres, their rows running along
    /// the map, all turned alike (a crop in its field), wherever a roll under `density` times the
    /// square leaves it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rows: bool,
    /// Metres kept off anything a settlement built (the grid `Land::scatter_avoiding` is given),
    /// beyond its footprint: tended land is cleared of wild rocks and brush.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub settled: f32,
}

/// One kind of ground cover drawn as blades (grass, sedge, dry stalks): how many grow where, how
/// they are shaped and coloured. Drawing only; see [`crate::cover`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverLayer {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Blades per m² by zone name, where the ground is all turf (zones not listed get none).
    pub density: BTreeMap<String, f32>,
    /// The ground's `grass` material weight (after canopy litter and bare slopes) where blades
    /// begin, and where they reach their full density.
    #[serde(default = "turf_range")]
    pub grass: [f32; 2],
    /// Length range, metres.
    #[serde(default = "blade_height")]
    pub height: [f32; 2],
    /// Width at the base, metres.
    #[serde(default = "blade_width")]
    pub width: [f32; 2],
    /// How far blades curve over, 0 (straight) to 1 (drooping).
    #[serde(default = "blade_bend")]
    pub bend: [f32; 2],
    /// Blades grow in tufts (a few around one root, leaning out) instead of one by one.
    #[serde(default)]
    pub tufts: Option<Tufts>,
    /// Patches where blades grow denser and taller, or thinner and shorter.
    #[serde(default)]
    pub patches: Option<CoverPatches>,
    /// Colour at the base and at the tip, as multipliers of the ground's colour beneath
    /// (linear RGB), so blades melt into the turf they stand on.
    #[serde(default = "base_tone")]
    pub base: [f32; 3],
    #[serde(default = "tip_tone")]
    pub tip: [f32; 3],
    /// Each blade's own brightness and hue, ± this share.
    #[serde(default = "fifteen_percent")]
    pub variation: f32,
    /// Tips drawn towards a colour of their own (dry, seeding grass) by a random amount.
    #[serde(default)]
    pub tint: Option<Tint>,
    /// None on ground steeper than this (rise/run); they thin out from 70% of it.
    #[serde(default = "cover_slope")]
    pub max_slope: f32,
    /// Signed distance to the waterline it needs, metres (see [`Zone::shore`]). Never under
    /// water.
    #[serde(default)]
    pub shore: Option<[f32; 2]>,
    /// Density weight where the ramp is 0 and where it is 1 (none: 1 everywhere).
    #[serde(default)]
    pub ramp: Option<[f32; 2]>,
}

/// Blades in tufts: `blades` per tuft (a range), within `radius` metres of its root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tufts {
    pub blades: [u32; 2],
    pub radius: f32,
}

/// Cover varying in patches of `scale` metres: density by ± `density`, length by ± `height`
/// (shares, 0..1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverPatches {
    pub scale: f32,
    #[serde(default)]
    pub density: f32,
    #[serde(default)]
    pub height: f32,
}

/// Tips mixed towards `color` (`#rrggbb`) by a random share in `amount`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tint {
    pub color: String,
    pub amount: [f32; 2],
}

/// A band of a value `[from, full, until, to]`: nothing below `from` or above `to`, rising to all
/// at `full`, all up to `until`, falling to nothing at `to` (see [`crate::ecology::band`]).
pub type Band = [f32; 4];

/// What a site must offer, each a [`Band`] of one of [`crate::ecology::Site`]'s values (bands not
/// given ask nothing): `moisture` (0..1), `slope` (rise/run), `sun` (0 shade, 0.5 open flat
/// ground, 1 turned square to the hero sun), `shore` (signed distance to the waterline, metres;
/// without one, never under water), `trees` (distance to the nearest trunk, metres),
/// `canopy` (crowns' shade, 0..1), `height` (metres).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ecology {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    #[serde(default)]
    pub moisture: Option<Band>,
    #[serde(default)]
    pub slope: Option<Band>,
    #[serde(default)]
    pub sun: Option<Band>,
    #[serde(default)]
    pub shore: Option<Band>,
    #[serde(default)]
    pub trees: Option<Band>,
    #[serde(default)]
    pub canopy: Option<Band>,
    #[serde(default)]
    pub height: Option<Band>,
}

impl Ecology {
    fn bands(&self) -> [(&'static str, Option<Band>); 7] {
        [
            ("moisture", self.moisture),
            ("slope", self.slope),
            ("sun", self.sun),
            ("shore", self.shore),
            ("trees", self.trees),
            ("canopy", self.canopy),
            ("height", self.height),
        ]
    }
}

/// How a detail stands on the ground.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pose {
    /// Upright, leaning a little (plants).
    #[default]
    Upright,
    /// Its up along the ground's normal (stones, litter, patches lying on a slope).
    Ground,
    /// On its side along the ground, its length (+Y) lying down (fallen branches, driftwood).
    Lying,
}

/// Growing in clumps: noise patches of `scale` metres and/or `seeds` clump centres per m², each
/// of a `radius` range (metres, at most [`crate::details::SEED_CELL`]). `amount` 0..1: how much
/// thinner the open ground between clumps is (1: nothing there).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clumps {
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub seeds: f32,
    #[serde(default = "clump_radius")]
    pub radius: [f32; 2],
    pub amount: f32,
}

/// Competing for the ground with every layer naming the same `group`; `scale` is the size of
/// this layer's patches of vigour, metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compete {
    pub group: String,
    #[serde(default = "vigour_scale")]
    pub scale: f32,
}

/// One kind of small thing on the ground, drawn as an instanced integra-props recipe. Drawing
/// only; see [`crate::details`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetailLayer {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// The integra-props recipe to draw it with (a file name, as scatter's `model`).
    pub model: String,
    /// Pieces per m² by zone name where every condition holds fully (zones not listed get none).
    pub density: BTreeMap<String, f32>,
    #[serde(default = "unit_range")]
    pub scale: [f32; 2],
    /// How far the base sits in the ground, metres at scale 1.
    #[serde(default)]
    pub sink: f32,
    #[serde(default)]
    pub pose: Pose,
    #[serde(default)]
    pub ecology: Ecology,
    #[serde(default)]
    pub clumps: Option<Clumps>,
    #[serde(default)]
    pub compete: Option<Compete>,
    /// Distances to the nearest trunk, metres, over which scale falls from the top of `scale` to
    /// its bottom (a wood's edge graded down to the open).
    #[serde(default)]
    pub taper: Option<[f32; 2]>,
    /// How much of the ground's hue beneath each piece takes, 0..1.
    #[serde(default)]
    pub pigment: f32,
    /// Each piece's own brightness, ± this share.
    #[serde(default = "fifteen_percent")]
    pub variation: f32,
    /// How many seeds its model is built from.
    #[serde(default = "detail_variants")]
    pub variants: u32,
    /// Its height at scale 1, metres (which detail of its model a distance calls for).
    #[serde(default = "detail_height")]
    pub height: f32,
    /// How far from the eye it is drawn at the fullest setting, metres (it thins out before).
    #[serde(default = "detail_range")]
    pub range: f32,
    /// The most triangles its model may have up close: it is built at the finest level of detail
    /// within this (a pebble needs no boulder's facets; a sapling keeps its branches) and at the
    /// next coarser one.
    #[serde(default = "detail_triangles")]
    pub triangles: u32,
    /// Drawn on the fallback renderer too (its reduced set).
    #[serde(default)]
    pub fallback: bool,
    /// Whether it casts shadows (as a scatter layer's).
    #[serde(default = "yes")]
    pub shadows: bool,
    /// Density weight where the ramp is 0 and where it is 1 (none: 1 everywhere).
    #[serde(default)]
    pub ramp: Option<[f32; 2]>,
}

/// A colour field painted over the ground's colours (so over the blades and details that take
/// their colour from the ground too): seasons, moss, wet sand, wind-blown streaks. Where the
/// zone's share, the site ([`Ecology`], without the sun), the ground's material and its patches
/// all agree, the colour's hue is mixed in by up to `amount`; `value` 0..1 is how much of the
/// colour's own lightness comes too (0: the ground keeps its own).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pigment {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub color: String,
    pub amount: f32,
    #[serde(default = "half")]
    pub value: f32,
    /// Share by zone name (zones not listed: none). Empty: every zone fully.
    #[serde(default)]
    pub zones: BTreeMap<String, f32>,
    /// Weights of the ground's `[rock, soil, grass]` material it shows on (none: on any ground).
    #[serde(default)]
    pub materials: Option<[f32; 3]>,
    #[serde(default)]
    pub ecology: Ecology,
    #[serde(default)]
    pub patches: Option<PigmentPatches>,
    /// Amount weight where the ramp is 0 and where it is 1 (none: 1 everywhere).
    #[serde(default)]
    pub ramp: Option<[f32; 2]>,
}

/// A pigment in patches of `scale` metres, showing where the noise (about -1..1) rises from
/// `cover[0]` to `cover[1]`; `stretch` draws them out along `angle` degrees (1: round; 4:
/// streaks four times as long as wide).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PigmentPatches {
    pub scale: f32,
    #[serde(default = "pigment_cover")]
    pub cover: [f32; 2],
    #[serde(default = "one")]
    pub stretch: f32,
    #[serde(default)]
    pub angle: f32,
}

fn clump_radius() -> [f32; 2] {
    [2.0, 5.0]
}
fn vigour_scale() -> f32 {
    12.0
}
fn yes() -> bool {
    true
}
fn scatter_variants() -> u32 {
    4
}
fn detail_variants() -> u32 {
    3
}
fn detail_height() -> f32 {
    0.5
}
fn detail_triangles() -> u32 {
    600
}
fn detail_range() -> f32 {
    40.0
}
fn pigment_cover() -> [f32; 2] {
    [-0.1, 0.3]
}

fn turf_range() -> [f32; 2] {
    [0.15, 0.7]
}
fn blade_height() -> [f32; 2] {
    [0.25, 0.55]
}
fn blade_width() -> [f32; 2] {
    [0.006, 0.012]
}
fn blade_bend() -> [f32; 2] {
    [0.15, 0.6]
}
fn base_tone() -> [f32; 3] {
    [0.8, 0.85, 0.75]
}
fn tip_tone() -> [f32; 3] {
    [1.15, 1.15, 0.95]
}
fn fifteen_percent() -> f32 {
    0.15
}
fn cover_slope() -> f32 {
    0.9
}

fn one() -> f32 {
    1.0
}
fn two() -> f32 {
    2.0
}
fn half() -> f32 {
    0.5
}
fn three() -> u32 {
    3
}
fn five() -> u32 {
    5
}
fn huge() -> f32 {
    1e9
}
fn unit_range() -> [f32; 2] {
    [1.0, 1.0]
}
fn patch_scale() -> f32 {
    6.0
}

/// Most samples a map may have (2049² ≈ a 2 km map at 1 m).
pub const MAX_SAMPLES: usize = 2049 * 2049;
/// Most zones (zone ids are bytes).
pub const MAX_ZONES: usize = 255;

impl Recipe {
    pub fn from_json(text: &str) -> Result<Recipe, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Recipe::from_value(value)
    }

    /// A recipe from JSON with a patch applied first (see [`patch`]).
    pub fn patched(text: &str, with: &Value) -> Result<Recipe, String> {
        let mut value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        patch(&mut value, with);
        Recipe::from_value(value)
    }

    pub fn from_value(value: Value) -> Result<Recipe, String> {
        let recipe: Recipe = serde_json::from_value(value).map_err(|e| e.to_string())?;
        recipe.validate()?;
        Ok(recipe)
    }

    /// A hash of everything that decides what this recipe generates (notes excluded): equal
    /// fingerprints and seeds give equal terrain.
    pub fn fingerprint(&self) -> u64 {
        let canonical = serde_json::to_string(self).expect("recipes serialise");
        let mut hash = Fnv64::default();
        hash.write(canonical.as_bytes());
        hash.finish()
    }

    /// Whether a stretch of its course is looked along ([`Stretch::view`]).
    fn has_view(&self) -> bool {
        self.shape.course.as_ref().is_some_and(|c| c.stretches.iter().any(|s| s.view.is_some()))
    }

    /// The index of a zone by name.
    pub fn zone(&self, name: &str) -> Option<usize> {
        self.zones.rules.iter().position(|z| z.name == name)
    }

    /// The index of a scatter layer by name.
    pub fn layer(&self, name: &str) -> Option<usize> {
        self.scatter.iter().position(|l| l.name == name)
    }

    fn validate(&self) -> Result<(), String> {
        let n = &self.name;
        let finite = |what: &str, x: f32| {
            if x.is_finite() { Ok(()) } else { Err(format!("`{n}`: {what} must be a finite number")) }
        };
        let positive = |what: &str, x: f32| {
            if x.is_finite() && x > 0.0 { Ok(()) } else { Err(format!("`{n}`: {what} must be positive, is {x}")) }
        };
        let ordered = |what: &str, r: [f32; 2]| {
            if r[0].is_finite() && r[1].is_finite() && r[0] <= r[1] {
                Ok(())
            } else {
                Err(format!("`{n}`: {what} must be [low, high] with low <= high, is {r:?}"))
            }
        };
        let fraction = |what: &str, x: f32| {
            if (0.0..=1.0).contains(&x) { Ok(()) } else { Err(format!("`{n}`: {what} must be within 0..1, is {x}")) }
        };
        let octaves = |what: &str, count: u32| {
            if (1..=12).contains(&count) { Ok(()) } else { Err(format!("`{n}`: {what} must be 1..=12")) }
        };
        positive("size[0]", self.size[0])?;
        positive("size[1]", self.size[1])?;
        positive("cell", self.cell)?;
        let samples = ((self.size[0] / self.cell).round() + 1.0) * ((self.size[1] / self.cell).round() + 1.0);
        if samples > MAX_SAMPLES as f32 || self.size[0] / self.cell < 4.0 || self.size[1] / self.cell < 4.0 {
            return Err(format!("`{n}`: size / cell must give 4 to 2048 cells per side"));
        }
        finite("shape.base", self.shape.base)?;
        let course = self.shape.course.is_some();
        let check_mask = |what: &dyn Fn(&str) -> String, mask: &Mask| -> Result<(), String> {
            if let Some(scale) = mask.scale {
                positive(&what("mask.scale"), scale)?;
            }
            octaves(&what("mask.octaves"), mask.octaves)?;
            if let Some(b) = mask.height
                && !(b.iter().all(|v| v.is_finite()) && b[0] <= b[1] && b[1] <= b[2] && b[2] <= b[3])
            {
                return Err(format!(
                    "`{n}`: {} must be [from, full, until, to] in order, is {b:?}",
                    what("mask.height")
                ));
            }
            if let Some(warp) = &mask.warp {
                positive(&what("mask.warp.scale"), warp.scale)?;
                finite(&what("mask.warp.amount"), warp.amount)?;
                octaves(&what("mask.warp.octaves"), warp.octaves)?;
                if mask.scale.is_none() {
                    return Err(format!("`{n}`: {} bends the region noise: it needs a `scale`", what("mask.warp")));
                }
            }
            finite(&what("mask.edge"), mask.edge)?;
            if mask.edge > 0.0 && self.shape.edges.is_none() {
                return Err(format!("`{n}`: {} needs `shape.edges` (for its width)", what("mask.edge")));
            }
            if let Some([weight, reach]) = mask.centre {
                finite(&what("mask.centre"), weight)?;
                positive(&what("mask.centre reach"), reach)?;
            }
            if let Some(outline) = &mask.outline {
                finite(&what("mask.outline.weight"), outline.weight)?;
                positive(&what("mask.outline.reach"), outline.reach)?;
                if outline.radii.len() < 3 {
                    return Err(format!("`{n}`: {} needs at least three radii", what("mask.outline")));
                }
                for &radius in &outline.radii {
                    positive(&what("mask.outline.radii"), radius)?;
                }
            }
            if let Some([x, z]) = mask.at {
                finite(&what("mask.at"), x)?;
                finite(&what("mask.at"), z)?;
                if mask.centre.is_none() && mask.outline.is_none() {
                    return Err(format!(
                        "`{n}`: {} needs a `centre` or an `outline` to measure from it",
                        what("mask.at")
                    ));
                }
            }
            if let Some([weight, reach]) = mask.line {
                finite(&what("mask.line"), weight)?;
                positive(&what("mask.line reach"), reach)?;
                if !course {
                    return Err(format!("`{n}`: {} needs `shape.course`", what("mask.line")));
                }
            }
            if let Some([weight, reach]) = mask.view {
                finite(&what("mask.view"), weight)?;
                positive(&what("mask.view reach"), reach)?;
                if !self.has_view() {
                    return Err(format!(
                        "`{n}`: {} asks for a view, and no stretch of the course is one",
                        what("mask.view")
                    ));
                }
            }
            if mask.scale.is_none()
                && mask.edge == 0.0
                && mask.centre.is_none()
                && mask.outline.is_none()
                && mask.line.is_none()
                && mask.view.is_none()
            {
                return Err(format!(
                    "`{n}`: {} needs a `scale`, an `edge`, a `centre`, an `outline`, a `line` or a `view` weight",
                    what("mask")
                ));
            }
            Ok(())
        };
        for (list, layers) in [("layers", &self.shape.layers), ("late", &self.shape.late)] {
            for (i, layer) in layers.iter().enumerate() {
                let what = |field: &str| format!("shape.{list}[{i}] (`{}`).{field}", layer.name);
                positive(&what("scale"), layer.scale)?;
                finite(&what("amplitude"), layer.amplitude)?;
                finite(&what("bias"), layer.bias)?;
                positive(&what("lacunarity"), layer.lacunarity)?;
                finite(&what("gain"), layer.gain)?;
                octaves(&what("octaves"), layer.octaves)?;
                if let Some(warp) = &layer.warp {
                    positive(&what("warp.scale"), warp.scale)?;
                    finite(&what("warp.amount"), warp.amount)?;
                    octaves(&what("warp.octaves"), warp.octaves)?;
                }
                if let Some(mask) = &layer.mask {
                    check_mask(&what, mask)?;
                }
                let all = self.shape.layers.iter().chain(&self.shape.late);
                if all.filter(|l| l.name == layer.name).count() > 1 {
                    return Err(format!("`{n}`: two shape layers are named `{}`", layer.name));
                }
            }
        }
        if let Some(c) = &self.shape.course {
            if c.bends[0] > c.bends[1] || c.bends[1] > 16 {
                return Err(format!("`{n}`: shape.course.bends must be [low, high], high <= 16"));
            }
            fraction("shape.course.sway", c.sway)?;
            if !(c.margin >= 0.0 && c.margin.is_finite()) {
                return Err(format!("`{n}`: shape.course.margin must be metres, >= 0"));
            }
            ordered("shape.course.width", c.width)?;
            positive("shape.course.width[0]", c.width[0])?;
            positive("shape.course.width_scale", c.width_scale)?;
            for (k, p) in c.profile.iter().enumerate() {
                if !(0.0..=1.0).contains(&p[0]) || (k > 0 && p[0] < c.profile[k - 1][0]) {
                    return Err(format!(
                        "`{n}`: shape.course.profile points are [along, low, high], along 0..1 in order"
                    ));
                }
                ordered("shape.course.profile height", [p[1], p[2]])?;
            }
            if let Some([rise, length]) = c.ends {
                finite("shape.course.ends rise", rise)?;
                positive("shape.course.ends length", length)?;
            }
            if let Some(st) = &c.steps {
                if st.count[0] > st.count[1] || st.count[1] > 16 {
                    return Err(format!("`{n}`: shape.course.steps.count must be [low, high], high <= 16"));
                }
                ordered("shape.course.steps.height", st.height)?;
                positive("shape.course.steps.sharp", st.sharp)?;
                if !(st.skew >= 0.0 && st.skew.is_finite()) {
                    return Err(format!("`{n}`: shape.course.steps.skew must be metres, >= 0"));
                }
            }
            stretches::check(c, self.shape.river.is_some(), self.shape.path.is_some())
                .map_err(|e| format!("`{n}`: {e}"))?;
            if let Some(p) = &c.pockets {
                if p.count[0] > p.count[1] || p.count[1] > 8 {
                    return Err(format!("`{n}`: shape.course.pockets.count must be [low, high], high <= 8"));
                }
                ordered("shape.course.pockets.length", p.length)?;
                positive("shape.course.pockets.length[0]", p.length[0])?;
                ordered("shape.course.pockets.width", p.width)?;
                positive("shape.course.pockets.width[0]", p.width[0])?;
            }
        }
        for (i, t) in self.shape.terraces.iter().enumerate() {
            let what = |field: &str| format!("shape.terraces[{i}] (`{}`).{field}", t.name);
            positive(&what("step"), t.step)?;
            if !(t.riser > 0.0 && t.riser <= 1.0) {
                return Err(format!("`{n}`: {} must be above 0, at most 1", what("riser")));
            }
            if !(t.lip >= 0.0 && t.lip < t.step) {
                return Err(format!("`{n}`: {} must be 0 or more, below the step", what("lip")));
            }
            positive(&what("lip_width"), t.lip_width)?;
            if let Some(h) = t.height {
                ordered(&what("height"), h)?;
            }
            if let Some(mask) = &t.mask {
                check_mask(&what, mask)?;
            }
            if let Some(tread) = t.tread {
                ordered(&what("tread"), tread)?;
                positive(&what("tread[0]"), tread[0])?;
                if tread[1] > 64.0 {
                    return Err(format!("`{n}`: {} reads the slope across at most 64 m", what("tread")));
                }
            }
            if let Some(b) = t.above
                && !(b.iter().all(|v| v.is_finite()) && b[0] <= b[1] && b[1] <= b[2] && b[2] <= b[3])
            {
                return Err(format!("`{n}`: {} must be [from, full, until, to] in order, is {b:?}", what("above")));
            }
            if let Some(bed) = t.bed {
                positive(&what("bed"), bed)?;
            }
            if self.shape.terraces[..i].iter().any(|o| o.name == t.name) {
                return Err(format!("`{n}`: two terraces are named `{}`", t.name));
            }
        }
        let meander = |what: &str, m: &Option<NoiseAmount>| match m {
            Some(m) => positive(what, m.scale).and_then(|_| finite(what, m.amount)),
            None => Ok(()),
        };
        if let Some(p) = &self.shape.path {
            if !course {
                return Err(format!("`{n}`: shape.path follows the course: it needs `shape.course`"));
            }
            finite("shape.path.offset", p.offset)?;
            meander("shape.path.meander", &p.meander)?;
            positive("shape.path.width", p.width)?;
            positive("shape.path.shoulder", p.shoulder)?;
            finite("shape.path.cut", p.cut)?;
            positive("shape.path.smooth", p.smooth)?;
            positive("shape.path.grade", p.grade)?;
            positive("shape.path.lay", p.lay)?;
            for &[along, radius] in &p.landings {
                fraction("shape.path.landings along", along)?;
                positive("shape.path.landings radius", radius)?;
            }
        }
        if let Some(r) = &self.shape.river {
            if !course {
                return Err(format!("`{n}`: shape.river follows the course: it needs `shape.course`"));
            }
            finite("shape.river.offset", r.offset)?;
            meander("shape.river.meander", &r.meander)?;
            ordered("shape.river.width", r.width)?;
            positive("shape.river.width[0]", r.width[0])?;
            positive("shape.river.depth", r.depth)?;
            if !(r.sunk >= 0.0 && r.sunk.is_finite()) {
                return Err(format!("`{n}`: shape.river.sunk must be metres, >= 0"));
            }
            positive("shape.river.step", r.step)?;
            positive("shape.river.bank", r.bank)?;
            positive("shape.river.lay", r.lay)?;
            if !(r.pits.is_finite() && (0.0..=200.0).contains(&r.pits)) {
                return Err(format!("`{n}`: shape.river.pits must be 0..200 metres, is {}", r.pits));
            }
        }
        if let Some(p) = &self.shape.pond {
            if !course {
                return Err(format!("`{n}`: shape.pond lies in the course's floor: it needs `shape.course`"));
            }
            ordered("shape.pond.radius", p.radius)?;
            positive("shape.pond.radius[0]", p.radius[0])?;
            positive("shape.pond.depth", p.depth)?;
            ordered("shape.pond.along", p.along)?;
            fraction("shape.pond.along[0]", p.along[0])?;
            fraction("shape.pond.along[1]", p.along[1])?;
            positive("shape.pond.clear", p.clear)?;
            positive("shape.pond.max_slope", p.max_slope)?;
            positive("shape.pond.bank", p.bank)?;
            finite("shape.pond.inside", p.inside)?;
        }
        if let Some(r) = &self.ramp {
            ordered("ramp [from, to]", [r.from, r.to])?;
            if let Some(noise) = &r.noise {
                positive("ramp.noise.scale", noise.scale)?;
                finite("ramp.noise.amount", noise.amount)?;
            }
            if !(r.smooth.is_finite() && (0.0..=200.0).contains(&r.smooth)) {
                return Err(format!("`{n}`: ramp.smooth must be 0..200 metres, is {}", r.smooth));
            }
        }
        let weights = |what: String, w: Option<[f32; 2]>| match w {
            Some(w) if !w.iter().all(|v| v.is_finite() && *v >= 0.0) => {
                Err(format!("`{n}`: {what} must be two weights >= 0, is {w:?}"))
            }
            _ => Ok(()),
        };
        for l in &self.scatter {
            weights(format!("scatter `{}`.ramp", l.name), l.ramp)?;
        }
        for l in &self.cover {
            weights(format!("cover `{}`.ramp", l.name), l.ramp)?;
        }
        for l in &self.details {
            weights(format!("details `{}`.ramp", l.name), l.ramp)?;
        }
        for l in &self.pigments {
            weights(format!("pigments `{}`.ramp", l.name), l.ramp)?;
        }
        if let Some(edges) = &self.shape.edges {
            positive("shape.edges.width", edges.width)?;
            finite("shape.edges.height", edges.height)?;
            if let Some(w) = &edges.wobble {
                positive("shape.edges.wobble.scale", w.scale)?;
                fraction("shape.edges.wobble.amount", w.amount)?;
            }
            for side in edges.sides {
                fraction("shape.edges.sides", side)?;
            }
        }
        if let Some(b) = &self.shape.basins {
            if b.count[0] > b.count[1] || b.count[1] > 64 {
                return Err(format!("`{n}`: shape.basins.count must be [low, high], high <= 64"));
            }
            ordered("shape.basins.radius", b.radius)?;
            positive("shape.basins.radius[0]", b.radius[0])?;
            ordered("shape.basins.depth", b.depth)?;
            if let Some(l) = &b.lobes {
                if l.count[0] > l.count[1] || l.count[1] > 8 {
                    return Err(format!("`{n}`: shape.basins.lobes.count must be [low, high], high <= 8"));
                }
                if !(l.spread.is_finite() && (0.0..=2.0).contains(&l.spread)) {
                    return Err(format!("`{n}`: shape.basins.lobes.spread must be 0..2 radii"));
                }
                fraction("shape.basins.lobes.warp", l.warp)?;
            }
        }
        if let Some(v) = &self.evolve {
            if v.coarse == 0 {
                return Err(format!("`{n}`: evolve.coarse must be at least 1"));
            }
            if let Some(f) = v.floor {
                positive("evolve.floor", f)?;
                if self.shape.course.is_none() {
                    return Err(format!("`{n}`: evolve.floor keeps a course's floor: it needs `shape.course`"));
                }
            }
            if v.steps == 0 || v.steps > 2000 {
                return Err(format!("`{n}`: evolve.steps must be 1..=2000"));
            }
            fraction("evolve.start", v.start)?;
            fraction("evolve.detail", v.detail)?;
            if !(v.erodibility >= 0.0 && v.erodibility.is_finite() && v.diffusion >= 0.0 && v.diffusion.is_finite()) {
                return Err(format!("`{n}`: evolve.erodibility and evolve.diffusion must be finite, >= 0"));
            }
            if let Some(s) = &v.strata {
                positive("evolve.strata.spacing", s.spacing)?;
                fraction("evolve.strata.hard", s.hard)?;
                fraction("evolve.strata.contrast", s.contrast)?;
                positive("evolve.strata.warp[1]", s.warp[1])?;
                finite("evolve.strata.warp[0]", s.warp[0])?;
                finite("evolve.strata.dip[0]", s.dip[0])?;
                finite("evolve.strata.dip[1]", s.dip[1])?;
            }
            if let Some(ice) = &v.ice {
                ice.validate().map_err(|e| format!("`{n}`: evolve.{e}"))?;
            }
        }
        if let Some(c) = &self.climate {
            c.validate().map_err(|e| format!("`{n}`: {e}"))?;
        }
        if let Some(s) = &self.streams {
            s.validate().map_err(|e| format!("`{n}`: {e}"))?;
        }
        let e = &self.erosion;
        fraction("erosion.talus_rate", e.talus_rate)?;
        if e.talus_passes > 200 {
            return Err(format!("`{n}`: erosion.talus_passes <= 200"));
        }
        match &e.hydraulic {
            None => {}
            Some(Hydraulic::Droplets(d)) => {
                if !(d.per_sample > 0.0 && d.per_sample <= 50.0) {
                    return Err(format!("`{n}`: erosion.hydraulic.droplets.per_sample must be above 0, at most 50"));
                }
                for (what, x) in [
                    ("erosion.hydraulic.droplets.inertia", d.inertia),
                    ("erosion.hydraulic.droplets.erode", d.erode),
                    ("erosion.hydraulic.droplets.deposit", d.deposit),
                    ("erosion.hydraulic.droplets.evaporate", d.evaporate),
                ] {
                    fraction(what, x)?;
                }
                if !(d.max_cut >= 0.0 && d.max_cut.is_finite()) {
                    return Err(format!("`{n}`: erosion.hydraulic.droplets.max_cut must be a depth in metres, >= 0"));
                }
                if d.radius > 8 || d.lifetime > 500 {
                    return Err(format!("`{n}`: erosion.hydraulic.droplets: radius <= 8, lifetime <= 500"));
                }
            }
            Some(Hydraulic::Gullies(g)) => {
                let what = |field: &str| format!("erosion.hydraulic.gullies.{field}");
                positive(&what("spacing"), g.spacing)?;
                finite(&what("depth"), g.depth)?;
                ordered(&what("slopes"), g.slopes)?;
                if !(g.slopes[0] >= 0.0 && g.slopes[1] > 0.0) {
                    return Err(format!("`{n}`: {} must be rise/run, >= 0, the second > 0", what("slopes")));
                }
                if !(g.lacunarity > 0.0 && g.lacunarity < 1.0) {
                    return Err(format!("`{n}`: {} must be between 0 and 1, is {}", what("lacunarity"), g.lacunarity));
                }
                for (field, x) in [("gain", g.gain), ("detail", g.detail), ("ridges", g.ridges), ("creases", g.creases)]
                {
                    fraction(&what(field), x)?;
                }
                octaves(&what("octaves"), g.octaves)?;
                if let Some(levels) = g.levels {
                    ordered(&what("levels"), levels)?;
                }
            }
        }
        fraction("water.max_fraction", self.water.max_fraction)?;
        for c in &self.water.colors {
            hex_rgb(c).map_err(|e| format!("`{n}`: water.colors: `{c}`: {e}"))?;
        }
        positive("moisture.noise.scale", self.moisture.noise.scale)?;
        positive("moisture.flow.reach", self.moisture.flow.reach)?;
        positive("moisture.water.reach", self.moisture.water.reach)?;
        if self.zones.rules.is_empty() || self.zones.rules.len() > MAX_ZONES {
            return Err(format!("`{n}`: zones.rules needs 1 to {MAX_ZONES} zones"));
        }
        if self.zones.rules.iter().all(|z| z.painted) {
            return Err(format!("`{n}`: zones.rules needs a zone that is not painted"));
        }
        positive("zones.patches", self.zones.patches)?;
        if let Some(j) = &self.zones.jitter {
            positive("zones.jitter.scale", j.scale)?;
        }
        for (i, zone) in self.zones.rules.iter().enumerate() {
            if self.zones.rules[..i].iter().any(|z| z.name == zone.name) {
                return Err(format!("`{n}`: two zones are named `{}`", zone.name));
            }
            let m = zone.material.weights();
            if m.iter().any(|w| !w.is_finite() || *w < 0.0) || m.iter().sum::<f32>() > 1.0 + 1e-4 {
                return Err(format!(
                    "`{n}`: zone `{}`: material weights must be 0 or more, summing to at most 1",
                    zone.name
                ));
            }
            if zone.material.rock > 0.0 && zone.material.paving > 0.0 {
                return Err(format!("`{n}`: zone `{}`: a zone is bare rock or paved, not both", zone.name));
            }
            if zone.colors.is_empty() || zone.colors.len() > 2 {
                return Err(format!("`{n}`: zone `{}` needs one or two colors", zone.name));
            }
            for c in zone.colors.iter().chain(zone.far.iter().flatten()) {
                hex_rgb(c).map_err(|e| format!("`{n}`: zone `{}`: `{c}`: {e}", zone.name))?;
            }
            if zone.far.as_ref().is_some_and(|f| f.is_empty() || f.len() > 2) {
                return Err(format!("`{n}`: zone `{}` needs one or two far colors", zone.name));
            }
            if zone.path.is_some() && self.shape.path.is_none() {
                return Err(format!(
                    "`{n}`: zone `{}` asks for a distance to a path the recipe has none of",
                    zone.name
                ));
            }
            if zone.floor.is_some() && self.shape.course.is_none() {
                return Err(format!(
                    "`{n}`: zone `{}` asks for a course's floor, and the recipe has no course",
                    zone.name
                ));
            }
            if zone.view.is_some() && !self.has_view() {
                return Err(format!(
                    "`{n}`: zone `{}` asks for a view, and no stretch of the course is one",
                    zone.name
                ));
            }
            for (what, range) in [
                ("height", zone.height),
                ("slope", zone.slope),
                ("moisture", zone.moisture),
                ("shore", zone.shore),
                ("path", zone.path),
                ("floor", zone.floor),
                ("view", zone.view),
                ("terraced", zone.terraced),
            ] {
                if let Some(r) = range {
                    ordered(&format!("zone `{}`.{what}", zone.name), r)?;
                }
            }
        }
        for (i, layer) in self.scatter.iter().enumerate() {
            let what = |field: &str| format!("scatter `{}`.{field}", layer.name);
            if self.scatter[..i].iter().any(|l| l.name == layer.name) {
                return Err(format!("`{n}`: two scatter layers are named `{}`", layer.name));
            }
            positive(&what("spacing"), layer.spacing)?;
            positive(&what("radius"), layer.radius)?;
            positive(&what("height"), layer.height)?;
            ordered(&what("scale"), layer.scale)?;
            positive(&what("scale[0]"), layer.scale[0])?;
            if let Some(r) = layer.shore {
                ordered(&what("shore"), r)?;
            }
            if let Some(c) = &layer.clumping {
                positive(&what("clumping.scale"), c.scale)?;
                fraction(&what("clumping.amount"), c.amount)?;
            }
            for (zone, &density) in &layer.density {
                if self.zone(zone).is_none() {
                    return Err(format!("`{n}`: {} names zone `{zone}`, which no zone rule has", what("density")));
                }
                if !(0.0..=10.0).contains(&density) {
                    return Err(format!("`{n}`: {} for `{zone}` must be 0..10 per m²", what("density")));
                }
            }
            growth::check(layer).map_err(|e| format!("`{n}`: {e}"))?;
            if layer.niche.as_ref().is_some_and(|niche| niche.view.is_some()) && !self.has_view() {
                return Err(format!(
                    "`{n}`: {} asks for a view, and no stretch of the course is one",
                    what("niche.view")
                ));
            }
            for of in layer.kin.iter().flat_map(|k| &k.of) {
                if !self.scatter[..i].iter().any(|l| l.name == *of) {
                    return Err(format!("`{n}`: {} names `{of}`, which is no earlier layer", what("kin.of")));
                }
            }
            if !(1..=8).contains(&layer.variants) {
                return Err(format!("`{n}`: scatter `{}`.variants must be 1..=8", layer.name));
            }
            if !(layer.detail > 0.0 && layer.detail <= 2.0) {
                return Err(format!("`{n}`: scatter `{}`.detail must be over 0, at most 2", layer.name));
            }
        }
        if self.scatter.len() > u16::MAX as usize {
            return Err(format!("`{n}`: too many scatter layers"));
        }
        for (i, layer) in self.cover.iter().enumerate() {
            let what = |field: &str| format!("cover `{}`.{field}", layer.name);
            if self.cover[..i].iter().any(|l| l.name == layer.name) {
                return Err(format!("`{n}`: two cover layers are named `{}`", layer.name));
            }
            for (field, range) in
                [("grass", layer.grass), ("height", layer.height), ("width", layer.width), ("bend", layer.bend)]
            {
                ordered(&what(field), range)?;
            }
            positive(&what("height[0]"), layer.height[0])?;
            positive(&what("width[0]"), layer.width[0])?;
            if layer.height[1] > 4.0 || layer.width[1] > 0.25 {
                return Err(format!("`{n}`: cover `{}`: blades are at most 4 m long and 0.25 m wide", layer.name));
            }
            fraction(&what("bend[0]"), layer.bend[0])?;
            fraction(&what("bend[1]"), layer.bend[1])?;
            fraction(&what("variation"), layer.variation)?;
            positive(&what("max_slope"), layer.max_slope)?;
            for c in layer.base.iter().chain(&layer.tip) {
                if !(c.is_finite() && *c >= 0.0) {
                    return Err(format!("`{n}`: {} and tip must be colour multipliers >= 0", what("base")));
                }
            }
            if let Some(t) = &layer.tufts {
                if t.blades[0] == 0 || t.blades[0] > t.blades[1] || t.blades[1] > 64 {
                    return Err(format!("`{n}`: {} must be [low, high], 1..=64", what("tufts.blades")));
                }
                finite(&what("tufts.radius"), t.radius)?;
            }
            if let Some(p) = &layer.patches {
                positive(&what("patches.scale"), p.scale)?;
                fraction(&what("patches.density"), p.density)?;
                fraction(&what("patches.height"), p.height)?;
            }
            if let Some(t) = &layer.tint {
                hex_rgb(&t.color).map_err(|e| format!("`{n}`: {}: `{}`: {e}", what("tint"), t.color))?;
                ordered(&what("tint.amount"), t.amount)?;
            }
            if let Some(r) = layer.shore {
                ordered(&what("shore"), r)?;
            }
            for (zone, &density) in &layer.density {
                if self.zone(zone).is_none() {
                    return Err(format!("`{n}`: {} names zone `{zone}`, which no zone rule has", what("density")));
                }
                if !(0.0..=400.0).contains(&density) {
                    return Err(format!("`{n}`: {} for `{zone}` must be 0..400 per m²", what("density")));
                }
            }
        }
        let bands = |what: &str, ecology: &Ecology| {
            for (name, b) in ecology.bands() {
                if let Some(b) = b
                    && !(b.iter().all(|v| v.is_finite()) && b[0] <= b[1] && b[1] <= b[2] && b[2] <= b[3])
                {
                    return Err(format!("`{n}`: {what}.{name} must be [from, full, until, to] in order, is {b:?}"));
                }
            }
            Ok(())
        };
        for (i, layer) in self.details.iter().enumerate() {
            let what = |field: &str| format!("details `{}`.{field}", layer.name);
            if self.details[..i].iter().any(|l| l.name == layer.name) {
                return Err(format!("`{n}`: two detail layers are named `{}`", layer.name));
            }
            ordered(&what("scale"), layer.scale)?;
            positive(&what("scale[0]"), layer.scale[0])?;
            finite(&what("sink"), layer.sink)?;
            fraction(&what("pigment"), layer.pigment)?;
            fraction(&what("variation"), layer.variation)?;
            positive(&what("height"), layer.height)?;
            positive(&what("range"), layer.range)?;
            if !(1..=8).contains(&layer.variants) {
                return Err(format!("`{n}`: {} must be 1..=8", what("variants")));
            }
            bands(&what("ecology"), &layer.ecology)?;
            if let Some(c) = &layer.clumps {
                fraction(&what("clumps.amount"), c.amount)?;
                if let Some(scale) = c.scale {
                    positive(&what("clumps.scale"), scale)?;
                }
                if !(0.0..=0.05).contains(&c.seeds) {
                    return Err(format!("`{n}`: {} must be 0..0.05 per m²", what("clumps.seeds")));
                }
                ordered(&what("clumps.radius"), c.radius)?;
                if c.radius[0] <= 0.0 || c.radius[1] > crate::details::SEED_CELL {
                    return Err(format!(
                        "`{n}`: {} must lie in 0..{} m",
                        what("clumps.radius"),
                        crate::details::SEED_CELL
                    ));
                }
                if c.scale.is_none() && c.seeds <= 0.0 {
                    return Err(format!("`{n}`: {} needs a scale or seeds", what("clumps")));
                }
            }
            if let Some(c) = &layer.compete {
                positive(&what("compete.scale"), c.scale)?;
                if c.group.is_empty() {
                    return Err(format!("`{n}`: {} must be named", what("compete.group")));
                }
            }
            if let Some(t) = layer.taper {
                ordered(&what("taper"), t)?;
            }
            for (zone, &density) in &layer.density {
                if self.zone(zone).is_none() {
                    return Err(format!("`{n}`: {} names zone `{zone}`, which no zone rule has", what("density")));
                }
                if !(0.0..=20.0).contains(&density) {
                    return Err(format!("`{n}`: {} for `{zone}` must be 0..20 per m²", what("density")));
                }
            }
        }
        for (i, pigment) in self.pigments.iter().enumerate() {
            let what = |field: &str| format!("pigments `{}`.{field}", pigment.name);
            if self.pigments[..i].iter().any(|p| p.name == pigment.name) {
                return Err(format!("`{n}`: two pigments are named `{}`", pigment.name));
            }
            hex_rgb(&pigment.color).map_err(|e| format!("`{n}`: {}: `{}`: {e}", what("color"), pigment.color))?;
            fraction(&what("amount"), pigment.amount)?;
            fraction(&what("value"), pigment.value)?;
            for (zone, &share) in &pigment.zones {
                if self.zone(zone).is_none() {
                    return Err(format!("`{n}`: {} names zone `{zone}`, which no zone rule has", what("zones")));
                }
                fraction(&what(&format!("zones.{zone}")), share)?;
            }
            for w in pigment.materials.into_iter().flatten() {
                fraction(&what("materials"), w)?;
            }
            bands(&what("ecology"), &pigment.ecology)?;
            if pigment.ecology.sun.is_some() {
                return Err(format!("`{n}`: {}: pigments are painted before any sun is known", what("ecology.sun")));
            }
            if let Some(p) = &pigment.patches {
                positive(&what("patches.scale"), p.scale)?;
                ordered(&what("patches.cover"), p.cover)?;
                if !(p.stretch.is_finite() && p.stretch >= 1.0) {
                    return Err(format!("`{n}`: {} must be at least 1", what("patches.stretch")));
                }
                finite(&what("patches.angle"), p.angle)?;
            }
        }
        Ok(())
    }
}

/// Apply a JSON merge patch (RFC 7386) to `target`, with one extension for recipes: where both
/// sides are arrays and every element of the patch is an object with a `"name"`, elements are
/// merged **by name** instead of the array being replaced. A named element the target lacks is
/// appended; `{"name": "x", "remove": true}` deletes element `x`.
///
/// So `{"scatter": [{"name": "pine", "spacing": 6}]}` changes one field of one layer, and
/// `{"size": [384, 384]}` replaces the array.
pub fn patch(target: &mut Value, with: &Value) {
    match with {
        Value::Object(fields) => {
            if !target.is_object() {
                *target = Value::Object(Default::default());
            }
            let object = target.as_object_mut().expect("just made an object");
            for (key, value) in fields {
                if value.is_null() {
                    object.remove(key);
                    continue;
                }
                let slot = object.entry(key.clone()).or_insert(Value::Null);
                if let (Value::Array(items), Value::Array(changes)) = (&mut *slot, value)
                    && !changes.is_empty()
                    && changes.iter().all(|c| c.get("name").is_some_and(Value::is_string))
                {
                    merge_named(items, changes);
                } else {
                    patch(slot, value);
                }
            }
        }
        other => *target = other.clone(),
    }
}

fn merge_named(items: &mut Vec<Value>, changes: &[Value]) {
    for change in changes {
        let name = change["name"].as_str().expect("checked by the caller");
        let found = items.iter().position(|item| item.get("name").and_then(Value::as_str) == Some(name));
        if change.get("remove") == Some(&Value::Bool(true)) {
            if let Some(i) = found {
                items.remove(i);
            }
            continue;
        }
        match found {
            Some(i) => patch(&mut items[i], change),
            None => items.push(change.clone()),
        }
    }
}
