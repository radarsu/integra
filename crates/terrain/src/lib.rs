//! # integra-terrain
//!
//! Procedural terrain as data. A **recipe** (JSON) describes a biome: how big the map is, how its
//! ground is shaped and weathered, where water settles, what the ground is where, and what is
//! scattered over it. Generating it with a seed gives a map: a heightfield, lakes, zones,
//! moisture and props. The same recipe and seed give the same map, **bit for bit, on every
//! target** (server and browser alike), because generation follows the simulation's math rules
//! (see [`num`]). That is what lets rules collide with it and clients predict on it.
//!
//! ```text
//! recipe.json ─(+ patch)─► Recipe ─┬─ course ─ shape ─ erode ─ late ─ basins ─ path ─ river ─ pond ─ water ─ moisture ─ zones ─► Land
//!                                  │                       (a game picks sites here)
//!                                  └─ scatter(Land, keep_clear) ────────────────► Props
//! Land + Props = Terrain ──► surface_at · raycast · props near · reachable · meshes
//! Land + Props + sun ──► Details ──► pieces of any square, on demand (drawing only)
//! ```
//!
//! Nothing here knows what a map is for. A game names its zones and props in its recipes, finds
//! its sites with [`site::find_sites`], and decides what standing on water or touching a tree
//! means.
//!
//! # Recipe format
//!
//! Metres, Y up, the map centred on the origin. Unknown fields are errors; every object may carry
//! a `"note"`. Colours are `"#rrggbb"` (sRGB).
//!
//! ```json
//! {
//!   "name": "Forest valley",
//!   "size": [256, 256], "cell": 1.0,
//!   "shape": {
//!     "base": 0,
//!     "layers": [
//!       { "name": "hills", "noise": "fbm", "scale": 90, "amplitude": 8,
//!         "warp": { "scale": 120, "amount": 30 } },
//!       { "name": "mountains", "noise": "ridged", "scale": 110, "amplitude": 50,
//!         "mask": { "scale": 200, "from": 0.1, "to": 0.5, "edge": 1.0 } }
//!     ],
//!     "edges": { "width": 40, "height": 25, "wobble": { "scale": 60, "amount": 0.4 } },
//!     "basins": { "count": [1, 3], "radius": [14, 30], "depth": [3, 6], "max_height": 8 }
//!   },
//!   "erosion": { "hydraulic": { "droplets": { "per_sample": 1.0 } }, "talus": 0.9, "talus_passes": 10 },
//!   "water": { "min_area": 60, "min_depth": 0.6, "max_fraction": 0.12 },
//!   "moisture": { "base": 0.35, "water": { "weight": 0.4, "reach": 30 } },
//!   "zones": {
//!     "jitter": { "scale": 25, "height": 3, "moisture": 0.08 },
//!     "rules": [
//!       { "name": "lake", "water": true, "colors": ["#3b6f8f"] },
//!       { "name": "rock", "slope": [1.0, 100], "colors": ["#77736c", "#5c5852"] },
//!       { "name": "forest", "moisture": [0.5, 1], "colors": ["#2f5a2a", "#3a6a30"] },
//!       { "name": "meadow", "colors": ["#6f9a45", "#86a94f"] }
//!     ]
//!   },
//!   "scatter": [
//!     { "name": "pine", "model": "props/pine.json", "density": { "forest": 0.02 },
//!       "spacing": 4, "radius": 0.35, "height": 9, "solid": true, "scale": [0.8, 1.3],
//!       "max_slope": 0.8, "shore": [2, 1e9], "clumping": { "scale": 40, "amount": 0.7 } }
//!   ]
//! }
//! ```
//!
//! - **`shape.layers`**, applied in order: `noise` is `fbm` (about -1..1), `ridged` (0..1, sharp
//!   crests) or `billow` (0..1, rounded); `scale` is the feature size, `amplitude` metres per unit,
//!   `bias` shifts the noise first, `octaves`/`lacunarity`/`gain` shape the detail. `op`: `add`
//!   (default), `max` (raise to `base + value`: plateaus) or `min` (lower to it). `warp` bends the
//!   layer's coordinates (`scale`, `amount` metres). `mask` limits where it applies: a fBm region
//!   (`scale`, thresholded by `from`..`to`), pushed up near the border by `edge` (closeness 0..1
//!   over `edges.width`, times this weight) and by `centre` (`[weight, reach]`: closeness to the
//!   map's centre, or the point `at` names, `weight` there to none at `reach` metres) and by
//!   `outline` (`radii`, `weight`, `reach`: a shape drawn by hand round that point, its distance
//!   on evenly spaced bearings from -Z clockwise joined by a closed spline, `weight` inside it to
//!   none `reach` metres past its line: walls and shores exactly where a level needs them,
//!   [`recipe::Outline`]), by `line` and `view` (`[weight, reach]`: closeness to the course and to the
//!   ground of its views, negative to keep off them), `invert` to flip it; masks naming the same `region` share their noise; its own `warp` (`scale`, `amount`
//!   metres) bends where the region noise is read, so its patches bay and run together rather
//!   than round off into blobs; `height` (a band of the ground's height as the layer finds it)
//!   weighs it last, keeping a layer to low ground or high.
//! - **`shape.edges`**: the border raised by `height` metres (a valley walled by mountains) or
//!   lowered (an island), over `width` metres; `wobble` makes it meander; `sides`
//!   (`[west, east, north, south]`, 0..1, all 1 by default) how much of it each side has, so a
//!   valley opens where its water leaves.
//! - **`shape.course`**: a line the land runs along, from the map's +Z edge (`along` 0) to its -Z
//!   edge (`along` 1), through `bends` points swaying to alternate sides by `sway` (0..1 of the
//!   room between the map's sides, less the floor's half width and `margin` metres), with a floor
//!   `width` wide (a range, varying along it over `width_scale` metres) and `pockets` (side bays:
//!   `count`, `length`, `width`). With `shape.edges`, the walls rise beyond the floor's edge as at
//!   the border (and masks' `edge` weight gathers there), so the valley bends with the line, and
//!   where it runs near the border that rises from the floor's edge too: a floor is never in its foot.
//!   `profile` (`[along, low, high]` points, each height drawn per map, eased between) raises the
//!   ground along it before weathering; `steps` (`count`, signed `height`, a riser `sharp`
//!   metres long, its edge meandering across by `skew`) after it, so they stay sharp; `ends`
//!   (`[rise, length]`) raises the ground towards both ends. See [`course`].
//!   Its **pace** ([`pace`]): with `stretches` it runs through reaches of a kind instead of by
//!   `bends`, laid as a ring a map begins at any of (behind a mouth, at one with a `view`, if any has
//!   one) and goes round either way: each `length` metres
//!   long (a range), there at all with its `chance`, with a floor `open` (0..1 of `width`, a range), its line swinging `sway` of its room, the walls
//!   beside it rising over `walls` times their own width, and its `river`: `width` times its own,
//!   `away` times as far from the path, parted round an `island` (a half width, a range, metres),
//!   or `crosses` the path at a ford. A stretch with a `view` is looked along from end to end
//!   ([`view`]): the ground every line of sight along its path crosses and `beside` metres more is the
//!   view's, rounded off to end where the stretch does (`short` metres short of it), and it takes only `level` (0..1) of its share of the
//!   heights along the course, what lies between climbing for it. `mouths` (`length`, a share of the way; `width`; `swing`
//!   metres; `walls`) is how it leaves the map at either end: going out of sight round a last bend.
//! - **`shape.late`**: layers as `shape.layers`, applied after weathering (so a sharp mask makes
//!   sheer walls: mesas, pillars, crags). Masks may weigh closeness to the course's line by
//!   `line` (`[weight, reach]`, as `centre`; negative keeps a layer off it).
//! - **`shape.terraces`**, in order, after the late layers: the ground within `height` cut into
//!   steps of `step` metres where `mask` holds: flat treads, a `riser` share of each step, and a
//!   `lip` metres high over `lip_width` metres round each tread's outer edge, so treads hold water
//!   (paddies) once hollows fill. The steps are whole multiples of `step`; the ground between
//!   `height`'s low end and the first step over it is a tread at that low end, never cut below it.
//!   Where farmers would cut them, read off the ground before: with `tread` (`[least, full]`
//!   metres) only where a step's tread would stay at least that wide (fully from `full`), and with
//!   `above` (a band, metres above the floor within 60 m: [`habitat`]) only that far up the
//!   slopes, so they lie in blocks over the valley floor and fade out at the blocks' edges. `bed`
//!   (metres) is the deepest water stands on them: what lies under it is filled up level, as a paddy is.
//! - **`shape.path`** (needs a course), after the basins: a trail on the course's line moved
//!   `offset` metres to +X and wandering by `meander` (`scale`, `amount`); its height the ground's
//!   along it averaged over `smooth` metres and kept within `grade` (rise/run), so it climbs steps
//!   on ramps cut and filled into them; worn `cut` metres (negative: a causeway), `width` wide, its
//!   banks laid back at `lay` (rise/run) beyond a foot `shoulder` metres round; `landings` (`[along,
//!   radius]`) are ground on it level at least that far round, its edge as noise has it. Where water
//!   has settled over it, it runs on a causeway. Zones and what grows may ask for the distance to
//!   its line (`path`). See [`path`].
//! - **`shape.river`** (needs a course), last: a channel on the course's line (`offset`,
//!   `meander`), `width` wide (a range) and `depth` deep, flowing whichever way
//!   cuts the least into the land, the floor let down with it where it would rise over it; its
//!   water `sunk` below the lowest ground upstream, in pools that step down by at least `step`
//!   (falls where the ground drops), each pool a lake of its own; its banks laid back at `lay`
//!   (rise/run), a levee `bank` metres wide where the land beside is lower than its water. It keeps
//!   clear of the path but where a stretch has them cross. With
//!   `pits` (metres), hollows on its line shorter than that it fills and runs on out of at their
//!   lips instead of sinking to them. See [`river`].
//! - **`shape.pond`** (needs a course), after the river: one small hollow in the course's floor
//!   off the path, the river and the path's landings, `radius` across (a range) and `depth`
//!   below the lowest ground round its shore, so it is sure to hold standing water; its shore bays
//!   and juts, its bed deepest to one side and shelving shallow towards the other. Where it lies
//!   is kept on the course (`Course::pond`). See [`pond`].
//! - **`shape.basins`**: hollows carved after erosion where the ground is at most `max_height`
//!   high and `max_slope` steep, `edge_margin` from the border and `spacing` apart, so lakes form
//!   there; with `drained` (m²), only where at least that much of the land drains (its streams),
//!   so the lakes lie on the water that feeds them.
//!   `count`, `radius` and `depth` are `[low, high]` ranges drawn per map. With `lobes`, each
//!   is several hollows run together: `count` (a range) more round its middle, `spread` of its
//!   radius out, shallower and smaller, all pushed about by `warp` of its radius, so its pool
//!   is lobed and ragged rather than round.
//! - **`erosion`**: `hydraulic`, how running water wears the ground, one of two methods (absent:
//!   it does not): `{"droplets": {...}}`, hydraulic erosion by `per_sample` droplets per sample
//!   (`lifetime`, `inertia`, `capacity`, `erode`, `deposit`, `evaporate`, `gravity`, `radius`
//!   tune it; nothing is cut more than `max_cut` metres deep), or `{"gullies": {...}}`, the
//!   erosion filter (see [`gullies`]): branching gullies and ridges carved as noise, `spacing`
//!   and `depth` metres for the coarsest of `octaves` (each `lacunarity` times the spacing and
//!   `gain` times the depth of the one before), fading in between `slopes` (`[none below, full
//!   from]`, rise/run), finer ones kept to the walls of coarser ones by `detail`, `ridges` and
//!   `creases` sharpness 0..1, and flat ground placed between valley floor and peak by `levels`
//!   (metres; absent: the ground's own range). And `talus_passes` of thermal erosion down to
//!   slope `talus` (rise/run): after droplets, before gullies.
//! - **`water`**: hollows fill to where they spill; a lake needs `min_area` m² and `min_depth`
//!   metres, and stops rising once it covers `max_fraction` of the map (each lake on its own:
//!   the total can be more); `shape.pond` holds its water whatever these say; `sea`: a level below which the ground reached from the map's edge
//!   is one more lake, the sea. `colors`:
//!   shallow and deep.
//! - **`moisture`**, 0..1: `base`, plus `flow` (area drained, `weight · min(1, √(area / reach))`),
//!   plus `water` (closeness to lakes, `weight · (1 - distance / reach)`), plus `noise` (`scale`,
//!   `amount`), minus `altitude` and `slope` ramps (`from`, `to`, `amount`), then `smooth` blurs.
//! - **`zones.rules`**: the first rule whose conditions all hold names the ground: `water`
//!   (bool), `height`, `slope` (rise/run), `moisture`, `shore` (signed distance to the waterline:
//!   positive on land, negative in water), `path` (distance to the path's line), `floor` (metres
//!   out from the edge of the course's floor, negative on it: the open middle of its broad reaches
//!   is `[-1000, -15]`), `view` (metres out of the ground of the nearest view, negative on it: what is open from
//!   one end of such a stretch to the other), `terraced` (how much of the ground the terraces cut, 0..1), each
//!   `[low, high]`. A sample no rule matches takes the
//!   last. `jitter` adds noise to the tested values (`height`, `slope`, `moisture`, `shore`, and
//!   `path`, `floor` and `view` in metres) so borders meander, moisture past 1 too (so what wants the wettest
//!   ground asks for `[0.5, 2]`); `colors` (one or two, mixed in patches of `patches` metres) are
//!   for drawing, blended towards its `far` colours
//!   where the ramp rises (drawing only). A zone marked `"painted": true` is
//!   never picked by the rules: a later stage paints it where it builds (a town's roads, plazas
//!   and yards, `integra-settlement`), and the fallback is the last zone that is not painted.
//!   A zone marked `"bank": true` is a built bank (a terrace's riser), turfed or faced: no detail
//!   posed `ground` or `lying` (stones, litter) grows in it, only what roots there (drawing only).
//! - **`scatter`**, in order: `density` per m² by zone, `spacing` between instances, `clearance`
//!   from earlier layers (beyond both radii), `radius` and `height` at scale 1, `solid`, `scale`
//!   range, `max_slope`, `shore` range, `clumping` (`scale`, `amount`: groves and clearings),
//!   `sink` (how far the base sits in the ground), `model` (an integra-model recipe to draw it),
//!   `variants` (how many seeds an integra-props model is built from), `detail` (a multiplier on how
//!   far out its full and far levels of detail are drawn), `shadows` (whether it casts any), `ramp` (density weights `[at 0, at 1]` of the
//!   ramp), and how it grows (see [`scatter`]):
//!   `fall` (talus and stream beds: `from`, `repose`, `runout`, `full`, `beds`, `stray`, `sort`),
//!   `niche` (bands of `moisture`, `slope`, `height`, `above`, `shore`, `drained`, `path`, `floor`,
//!   `view` and `light`: how much of the sky the crowns of the layers before it leave), `groves`
//!   (`spacing`, `chance`, `radius`, `open`, `group`, `taper`: old and large in a stand's middle,
//!   young and close at its edge), `edge` (`trees`, `boost`, `tall`), `kin` (it stands by what
//!   already grew `of` the layers named, `count` round each, `chance` having any, `away` metres from
//!   its edge, or off its `end`: stones in families, a stump at its trunk's butt), `rests` (it lies
//!   on the ground under all of its foot, or nowhere: `bury`, the most of its height that may lie
//!   under; `long`, its half length, laid along the contour), `rows` (set out by hand, one in every square of `spacing`,
//!   all turned alike: a crop) and `settled` (metres off what a settlement built).
//! - **`cover`** (drawing only, not part of the fingerprint): ground cover drawn as blades, see
//!   [`cover`]: `density` blades per m² by zone where the ground is all turf, `grass` (the zone
//!   material's grass weight where blades begin and reach full density), blade `height`, `width`
//!   and `bend` ranges, `tufts` (`blades` per tuft, `radius`), `patches` (`scale`, `density`,
//!   `height`), `base` and `tip` colours as multipliers of the ground's, `variation`, `tint`
//!   (`color`, `amount`: tips drawn towards a colour), `max_slope`, `shore`.
//! - **`details`** (drawing only, not part of the fingerprint): small things on the ground drawn as
//!   instanced integra-props models, see [`details`]: `model`, `density` per m² by zone where every
//!   condition holds, `scale` range, `sink`, `pose` (`upright`, `ground`: along the slope, `lying`:
//!   on its side), `ecology` (bands `[from, full, until, to]` of `moisture`, `slope`, `sun`, `shore`,
//!   `trees`, `canopy`, `height`, see [`ecology`]), `clumps` (`scale`, `seeds`, `radius`, `amount`),
//!   `compete` (`group`, `scale`), `taper` (tree distances over which scale shrinks), `pigment`,
//!   `variation`, and for drawing `variants`, `height`, `range`, `triangles`, `fallback`.
//! - **`pigments`** (drawing only, not part of the fingerprint), in order: colour fields painted
//!   over the ground's colours, see [`recipe::Pigment`]: `color`, `amount`, `value`, `zones` (share
//!   by zone), `materials`, `ecology` (as details', without the sun), `patches` (`scale`, `cover`,
//!   `stretch`, `angle`).
//!
//! - **`ramp`**: a value 0..1 over the map, `along` (the course's, or from the +Z edge to the -Z
//!   edge without one) evened out over `smooth` metres, eased from `from` to `to`, its border wandering by `noise` (`scale`,
//!   `amount` in shares of the length): zones blend into their `far` colours by it, and scatter,
//!   cover and detail layers' densities and pigments' amounts are weighted by their `ramp`
//!   (`[at 0, at 1]`), so one end's look fades into another's.
//!
//! **Patching** ([`recipe::patch`]): a JSON merge patch over the recipe, where arrays of named
//! objects merge by `name`. `{"size": [384, 384]}` makes a bigger map,
//! `{"shape": {"layers": [{"name": "mountains", "amplitude": 70}]}}` taller mountains,
//! `{"scatter": [{"name": "pine", "remove": true}]}` no pines. Levels and tools configure maps
//! this way without copying a biome.

#![forbid(unsafe_code)]

pub mod backdrop;
pub mod climate;
pub mod course;
pub mod cover;
pub mod details;
pub mod ecology;
pub mod erosion;
pub mod evolve;
pub mod glacier;
pub mod grid;
pub mod gullies;
pub mod habitat;
pub mod mesh;
pub mod noise;
pub mod num;
pub mod pace;
pub mod path;
pub mod pond;
pub mod preview;
pub mod recipe;
pub mod river;
pub mod scatter;
pub mod shape;
pub mod site;
pub mod streams;
pub mod tops;
pub mod view;
pub mod water;
pub mod zones;

use integra_kernel::math::Vec3;
use integra_math::hash::Fnv64;
use serde::{Deserialize, Serialize};

pub use grid::{Frame, Grid, Heightfield};
pub use recipe::{Recipe, patch};
pub use scatter::{Clearing, Prop, PropLayer, Props};
pub use site::{Footing, Pick, Reach, Site, SiteQuery, Walk};
pub use water::{Hydrology, Lake};

use crate::num::{derive, max, salt};

/// The generation stages, in order, as reported to [`Land::shape_with`]'s observer.
pub const STAGES: [&str; 11] =
    ["shape", "evolve", "droplets", "thermal", "gullies", "late", "basins", "streams", "water", "moisture", "zones"];

/// A generated map without its props: ground, water and what the ground is.
#[derive(Clone, Debug, PartialEq)]
pub struct Land {
    pub recipe: Recipe,
    pub seed: u64,
    pub ground: Heightfield,
    /// Rise over run at every sample.
    pub slope: Grid<f32>,
    pub hydrology: Hydrology,
    pub moisture: Grid<f32>,
    /// Zone index (into `recipe.zones.rules`) at every sample.
    pub zones: Grid<u8>,
    /// The course the land runs along, its path and its river, if the recipe has one.
    pub course: Option<course::Course>,
    /// The streams laid down its drainage, if the recipe has them.
    pub streams: Option<streams::Network>,
    /// The recipe's ramp at every sample, 0..1, if it has one.
    pub ramp: Option<Grid<f32>>,
}

/// A [`Land`] without its recipe: how a land travels between two processes that both hold the
/// recipe (a worker shapes it, the page carries on from it), as plain data any serde format
/// carries bit for bit. [`Land::without_recipe`] takes the recipe off, [`BareLand::with_recipe`]
/// puts it back on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BareLand {
    pub seed: u64,
    pub ground: Heightfield,
    pub slope: Grid<f32>,
    pub hydrology: Hydrology,
    pub moisture: Grid<f32>,
    pub zones: Grid<u8>,
    pub course: Option<course::Course>,
    pub streams: Option<streams::Network>,
    pub ramp: Option<Grid<f32>>,
}

impl BareLand {
    /// The land again, generated from `recipe` (the one it was made from: nothing checks).
    pub fn with_recipe(self, recipe: Recipe) -> Land {
        let BareLand { seed, ground, slope, hydrology, moisture, zones, course, streams, ramp } = self;
        Land { recipe, seed, ground, slope, hydrology, moisture, zones, course, streams, ramp }
    }
}

/// What the land may be over a rectangle ([`Land::over`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Over {
    /// Bit `i`: zone `i` may be there (bit [`Over::REST`]: that zone or any after it).
    pub zones: u64,
    /// Whether a lake may be there.
    pub lake: bool,
}

impl Over {
    /// The last bit of [`Over::zones`], which stands for every zone from it on.
    pub const REST: u8 = 63;
}

/// What is underfoot at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// Ground height, metres.
    pub ground: f32,
    /// The level of the water over this point, if there is any.
    pub water: Option<f32>,
    /// The top of whatever is there: `max(ground, water)`.
    pub height: f32,
}

impl Surface {
    /// Whether the top is water.
    pub fn on_water(&self) -> bool {
        self.water.is_some_and(|w| w > self.ground)
    }
}

/// When a fit changes the ground of land being generated ([`Land::shape_fitted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The shape, before the land is grown from it (`evolve`), read as uplift: what is fitted
    /// there is grown round (and where the fit's `kept` says, kept as fitted while it grows).
    Uplift,
    /// The ground shaped, grown, weathered and carved, before streams run and water settles on
    /// it; `grown`: the land was grown round the fit already ([`Fit::Uplift`]), so only where
    /// they meet is left to fit.
    Ground { grown: bool },
}

impl Land {
    /// Generate the land of a recipe.
    pub fn shape(recipe: &Recipe, seed: u64) -> Land {
        Land::shape_with(recipe, seed, &mut |_| {})
    }

    /// Generate, telling `stage_done` the name of each stage (see [`STAGES`]) as it finishes:
    /// how tools time generation without a clock in here.
    pub fn shape_with(recipe: &Recipe, seed: u64, stage_done: &mut dyn FnMut(&'static str)) -> Land {
        Land::shape_inner(recipe, seed, None, stage_done)
    }

    /// Generate with the ground changed by `fit` (see [`Fit`] for when), and where `kept` says
    /// kept as fitted while the land grows round it (`evolve`): how a backdrop is made to meet the
    /// map it lies around ([`backdrop`]).
    pub fn shape_fitted(
        recipe: &Recipe,
        seed: u64,
        fit: &dyn Fn(&mut Heightfield, Fit),
        kept: &dyn Fn(f32, f32) -> bool,
    ) -> Land {
        Land::shape_inner(recipe, seed, Some((fit, kept)), &mut |_| {})
    }

    #[allow(clippy::type_complexity)]
    fn shape_inner(
        recipe: &Recipe,
        seed: u64,
        fit: Option<(&dyn Fn(&mut Heightfield, Fit), &dyn Fn(f32, f32) -> bool)>,
        stage_done: &mut dyn FnMut(&'static str),
    ) -> Land {
        let frame = Frame::centred(recipe.size, recipe.cell);
        let (mut course, mut ways) = match &recipe.shape.course {
            Some(c) => {
                let (course, ways) = course::Course::new(c, &recipe.shape, frame, derive(seed, salt("course")));
                (Some(course), ways)
            }
            None => (None, course::Ways::default()),
        };
        let mut ground = shape::shape(recipe, frame, derive(seed, salt("shape")), course.as_ref());
        let mut runs = Vec::new();
        if let (Some(spec), Some(way), Some(c)) = (&recipe.shape.river, &ways.river, &course) {
            runs = river::grade(&mut ground, spec, way, c);
        }
        stage_done("shape");
        if let Some(spec) = &recipe.evolve {
            // Grown round what it is fitted to: the fit is part of the uplift, so the land rises
            // out of it and drains round it and away from it, never dammed against it.
            if let Some((fit, _)) = fit {
                fit(&mut ground, Fit::Uplift);
            }
            let kept = fit.map(|(_, kept)| kept);
            evolve::evolve(
                &mut ground,
                spec,
                recipe.climate.as_ref(),
                course.as_ref(),
                kept,
                derive(seed, salt("evolve")),
            );
        }
        stage_done("evolve");
        let weather = derive(seed, salt("erosion"));
        erosion::droplets(&mut ground, &recipe.erosion, weather);
        stage_done("droplets");
        erosion::thermal(&mut ground, &recipe.erosion);
        stage_done("thermal");
        erosion::gullies(&mut ground, &recipe.erosion, weather);
        stage_done("gullies");
        let mut terraced = shape::late(&mut ground, recipe, derive(seed, salt("shape")), course.as_ref());
        stage_done("late");
        if let Some(basins) = &recipe.shape.basins {
            shape::carve_basins(&mut ground, basins, derive(seed, salt("basins")));
        }
        let mut trail = None;
        if let (Some(spec), Some(way), Some(c)) = (&recipe.shape.path, ways.path.take(), course.as_mut()) {
            trail = Some((spec, path::lay(&mut ground, spec, way, c, derive(seed, salt("path")))));
        }
        if let (Some(spec), Some(way), Some(c)) = (&recipe.shape.river, ways.river.take(), course.as_mut()) {
            river::carve(&mut ground, spec, way, &runs, c, recipe.shape.path.as_ref().map_or(0.0, |p| p.width * 0.5));
        }
        let mut pond = None;
        if let (Some(spec), Some(c)) = (&recipe.shape.pond, course.as_mut()) {
            let landings = recipe.shape.path.as_ref().map_or(&[][..], |p| p.landings.as_slice());
            pond = pond::carve(&mut ground, spec, c, landings, derive(seed, salt("pond")));
        }
        if let Some((fit, _)) = fit {
            fit(&mut ground, Fit::Ground { grown: recipe.evolve.is_some() });
        }
        stage_done("basins");
        let streams =
            recipe.streams.as_ref().map(|s| streams::lay(&mut ground, s, &recipe.water, derive(seed, salt("streams"))));
        stage_done("streams");
        let river = course.as_ref().and_then(|c| c.river.as_ref());
        let trail = trail.as_ref().map(|(spec, laid)| (*spec, laid));
        // What a river, a stream or the pond was carved through is no terrace's any more.
        if let Some(cut) = &mut terraced {
            let carved = [river.map(|r| &r.pools), streams.as_ref().map(|s| &s.pools), pond.as_ref().map(|p| &p.under)];
            for pools in carved.into_iter().flatten() {
                cut.data.iter_mut().zip(&pools.data).filter(|(_, p)| **p != 0).for_each(|(c, _)| *c = 0.0);
            }
        }
        let mut hydrology = water::hydrology(&mut ground, &recipe.water, river, streams.as_ref(), pond.as_ref(), trail);
        let bed = recipe.shape.terraces.iter().filter_map(|t| t.bed).reduce(num::min);
        if let (Some(cut), Some(bed)) = (&terraced, bed) {
            water::puddle(&mut ground, &mut hydrology, cut, bed);
        }
        stage_done("water");
        let mut slope = Grid::new(frame.nx, frame.nz, 0.0f32);
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                slope.set(i, j, ground.slope(i, j));
            }
        }
        let rain = recipe.climate.as_ref().map(|c| climate::rain_over(c, &ground));
        let moisture = zones::moisture(
            &recipe.moisture,
            &ground,
            &slope,
            &hydrology,
            recipe.climate.as_ref().zip(rain.as_ref()),
            derive(seed, salt("moisture")),
        );
        stage_done("moisture");
        let lay = zones::Lay {
            ground: &ground,
            slope: &slope,
            moisture: &moisture,
            water: &hydrology,
            course: course.as_ref(),
            terraced: terraced.as_ref(),
        };
        let zones = zones::classify(recipe, &lay, derive(seed, salt("zones")));
        let ramp = recipe.ramp.as_ref().map(|r| zones::ramp(r, frame, course.as_ref(), derive(seed, salt("ramp"))));
        stage_done("zones");
        Land { recipe: recipe.clone(), seed, ground, slope, hydrology, moisture, zones, course, streams, ramp }
    }

    /// The land without its recipe, to send where the recipe is had ([`BareLand`]).
    pub fn without_recipe(self) -> BareLand {
        let Land { recipe: _, seed, ground, slope, hydrology, moisture, zones, course, streams, ramp } = self;
        BareLand { seed, ground, slope, hydrology, moisture, zones, course, streams, ramp }
    }

    pub fn frame(&self) -> Frame {
        self.ground.frame
    }

    /// Ground and water at a world point (clamped to the map).
    pub fn surface_at(&self, x: f32, z: f32) -> Surface {
        // The cell is found once, for the ground and for the water over it.
        let (i, j, fx, fz) = self.ground.frame.cell_at(x, z);
        let ground = self.ground.height_in(i, j, fx, fz);
        let water = self.water_in(i, j);
        Surface { ground, water, height: water.map_or(ground, |w| max(w, ground)) }
    }

    /// The level of water over a point: of the lake touching the cell it is in, if any (the
    /// highest, where two meet). Below the ground near shores; [`Surface::height`] takes care.
    pub fn water_at(&self, x: f32, z: f32) -> Option<f32> {
        let (i, j, _, _) = self.ground.frame.cell_at(x, z);
        self.water_in(i, j)
    }

    /// [`Land::water_at`] of any point in cell `(i, j)` ([`grid::Frame::cell_at`]).
    #[inline]
    fn water_in(&self, i: usize, j: usize) -> Option<f32> {
        let lake = &self.hydrology.lake;
        let mut level: Option<f32> = None;
        for (a, b) in [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)] {
            let id = lake.get(a, b);
            if id != 0 && (a == i || b == j || !integra_kernel::fault!("terrain.water_misses_far_corner")) {
                let l = self.hydrology.lakes[id as usize - 1].level;
                level = Some(level.map_or(l, |m| max(m, l)));
            }
        }
        level
    }

    /// The lake over a point, as its index + 1 into `hydrology.lakes` (the value of the
    /// `hydrology.lake` samples): of the lake touching the cell it is in whose level is highest,
    /// as [`Land::water_at`] chooses. `None` where no lake touches it.
    pub fn lake_at(&self, x: f32, z: f32) -> Option<u16> {
        let (i, j, _, _) = self.ground.frame.cell_at(x, z);
        let lake = &self.hydrology.lake;
        let mut best: Option<(u16, f32)> = None;
        for (a, b) in [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)] {
            let id = lake.get(a, b);
            if id != 0 {
                let l = self.hydrology.lakes[id as usize - 1].level;
                if best.is_none_or(|(_, m)| l > m) {
                    best = Some((id, l));
                }
            }
        }
        best.map(|(id, _)| id)
    }

    /// The ramp at a world point (nearest sample): 0 without one.
    pub fn ramp_at(&self, x: f32, z: f32) -> f32 {
        let Some(ramp) = &self.ramp else { return 0.0 };
        let (i, j) = self.ground.frame.nearest(x, z);
        ramp.get(i, j)
    }

    /// A layer's `ramp` weights (`[at 0, at 1]`, none: 1) at sample `k`: the weight there.
    pub fn ramp_weight(&self, weights: Option<[f32; 2]>, k: usize) -> f32 {
        match (weights, &self.ramp) {
            (None, _) => 1.0,
            (Some(w), None) => w[0],
            (Some(w), Some(r)) => num::lerp(w[0], w[1], r.data[k]),
        }
    }

    /// How far along the land a world point is (nearest sample): 0 at the +Z end to 1 at the -Z
    /// end, along the course's line where there is one.
    pub fn along_at(&self, x: f32, z: f32) -> f32 {
        let (i, j) = self.ground.frame.nearest(x, z);
        match &self.course {
            Some(c) => c.along.get(i, j),
            None => zones::along_z(self.ground.frame, j),
        }
    }

    /// The zone at a world point (nearest sample).
    pub fn zone_at(&self, x: f32, z: f32) -> usize {
        let (i, j) = self.ground.frame.nearest(x, z);
        self.zones.get(i, j) as usize
    }

    /// What the land may be at any point of a rectangle (`[x0, z0, x1, z1]`, metres, its edges
    /// too), from the samples every question about such a point reads: the zones
    /// [`Land::zone_at`] may name there and whether [`Land::water_at`] or [`Land::lake_at`] may
    /// find a lake there. Never less than there is; a little more near the rectangle's edges.
    pub fn over(&self, [x0, z0, x1, z1]: [f32; 4]) -> Over {
        // A point's cell is its samples `i` and `i + 1` (the lake's are read at all four corners),
        // its nearest sample one of those two, and neither goes down as the point goes up.
        let frame = &self.ground.frame;
        let (i0, j0, _, _) = frame.cell_at(x0, z0);
        let (i1, j1, _, _) = frame.cell_at(x1, z1);
        let mut over = Over { zones: 0, lake: false };
        for j in j0..=j1 + usize::from(!integra_kernel::fault!("terrain.over_misses_far_row")) {
            for i in i0..=i1 + 1 {
                over.zones |= 1 << self.zones.get(i, j).min(Over::REST);
                over.lake |= self.hydrology.lake.get(i, j) != 0;
            }
        }
        over
    }

    /// Where the ray `origin + t·dir` first meets the surface (ground or water), as `t`
    /// ([`grid::march`] half a cell at a time); none for a ray starting under it, which passes out
    /// of it ([`grid::Start::Passes`]).
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<f32> {
        let step = self.ground.frame.cell * 0.5;
        let above = |p: Vec3| p.y - self.surface_at(p.x, p.z).height;
        grid::march(origin, dir, max_t, |_| step, grid::Start::Passes, above)
    }

    /// A hash of everything generated (for golden tests and cross-target checks). It reads every
    /// sample of the land (a millisecond or more for a valley): take it once, where the land is
    /// made, never per question asked of it.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv64::default();
        h.write(&self.recipe.fingerprint().to_le_bytes());
        h.write(&self.seed.to_le_bytes());
        for &v in &self.ground.heights.data {
            h.write_f32(v);
        }
        for &v in &self.moisture.data {
            h.write_f32(v);
        }
        h.write(&self.zones.data);
        for &l in &self.hydrology.lake.data {
            h.write(&l.to_le_bytes());
        }
        for lake in &self.hydrology.lakes {
            h.write_f32(lake.level);
        }
        if let Some(c) = &self.course {
            for &v in c.along.data.iter().chain(c.path_distance.iter().flat_map(|d| &d.data)) {
                h.write_f32(v);
            }
        }
        for &v in self.ramp.iter().flat_map(|r| &r.data) {
            h.write_f32(v);
        }
        h.finish()
    }
}

/// A whole map: the land and its props.
#[derive(Clone, Debug, PartialEq)]
pub struct Terrain {
    pub land: Land,
    pub props: Props,
}

impl Terrain {
    /// Every stage, with nothing kept clear.
    pub fn generate(recipe: &Recipe, seed: u64) -> Terrain {
        let land = Land::shape(recipe, seed);
        let props = land.scatter(&[]);
        Terrain { land, props }
    }

    /// [`Land::fingerprint`] with the props: as slow, and taken once in the same way.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv64::default();
        h.write(&self.land.fingerprint().to_le_bytes());
        for p in &self.props.items {
            h.write(&p.layer.to_le_bytes());
            for v in [p.x, p.y, p.z, p.scale, p.yaw] {
                h.write_f32(v);
            }
        }
        h.finish()
    }
}

impl Land {
    /// Scatter the recipe's props, keeping `keep_clear` free.
    pub fn scatter(&self, keep_clear: &[Clearing]) -> Props {
        scatter::scatter(self, &self.recipe, derive(self.seed, salt("scatter")), keep_clear, None)
    }

    /// [`Land::scatter`], also keeping every sample `blocked` marks (a grid on the land's frame,
    /// such as what a settlement built over) out of every prop's footprint. Props elsewhere
    /// stand exactly where [`Land::scatter`] puts them.
    pub fn scatter_avoiding(&self, keep_clear: &[Clearing], blocked: &Grid<bool>) -> Props {
        scatter::scatter(self, &self.recipe, derive(self.seed, salt("scatter")), keep_clear, Some(blocked))
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_road;
