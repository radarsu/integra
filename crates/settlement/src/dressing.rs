//! Set dressing by rules: what a lived-in town has about its buildings that nobody planned (a
//! firewood stack under the eaves, a rain barrel at a corner, potted plants beside a doorway, nets
//! drying at the water, ivy up a back wall, moss on an old roof, smoke from a ridge), placed by
//! the rules of the town recipe's `"dressing"` ([`Dressing`]), never by code that knows the town.
//! Presentation only, like all dressing ([`crate::dress`]): only clients and tools run it, after
//! the style has dressed a building ([`crate::Settlement::dress`]), from the planned town and its
//! land, with any float math.
//!
//! - **Contexts.** Each rule names where it dresses ([`At`]): a wall's foot or its face, beside a
//!   doorway, under the eaves, along a ridge, over a roof, under a window, along the street a lot
//!   fronts or at its corners, round the plaza, in a yard, along a lot's edges, at the water's
//!   edge, beside a stair, at a bridge's ends. The spots of a context are found on the planned town: its buildings' plots,
//!   pieces, doors, windows and stairs, its lots, roads and plaza, and the land.
//!   A building's own spot is one too ([`At::Stand`]: what a kit standing alone gives off).
//! - **Tags.** A rule may keep to some archetypes, to buildings for some purposes, in some districts,
//!   of some wealth (1 at the core, 0 at the town's extent), fronting some kinds of road, on some foundations.
//!   A town's look is its rules: one biome's town names other rules than another's; no rule
//!   reads which biome it is in.
//! - **Densities and spacing.** Spots along a line are `every` metres apart, an area's spots
//!   on a grid of that side; each is taken with the rule's `chance`, at most `most` per building,
//!   and clear of whatever this pass has already placed there (each keeps its `gap` as a radius
//!   about itself, so two keep apart by the mean of theirs).
//! - **Exclusion.** What stands on the ground keeps off the roads and stairs (`clear.road` past
//!   their edge), out of the ground in front of every doorway (`clear.door` deep), off the water
//!   unless its rule floats it, out of every piece of the town and out of every building's
//!   rooms: a house's floor is never a yard.
//! - **Layers.** Rules dress in layers: the permanent things first (stone lanterns, firewood,
//!   barrels), then the state of the day (laundry, nets out to dry, a boat drawn up), then story
//!   vignettes ([`Layer::Story`]: a cluster of kits that tells something, a mended net with its
//!   tools, a tea set by a doorway); each later layer fits round what the earlier placed.
//! - **What a rule places.** One of the kits it names at each spot (by weight), or its
//!   `cluster` of kits laid out in the spot's frame, or a mark ([`Mark`]: a decal, the dirt band
//!   at a wall's foot, the wet band at a shore), or growth ([`Growth`]: ivy up a wall's face,
//!   moss over a roof or along a wall's foot), and with any of them (or alone) emitters
//!   ([`Emitter`]: effects the client plays by name, its hearth smoke, incense, motes, falling
//!   leaves and petals, fireflies) and lamps.
//!   Everything it places is soft: walked through, never held to [`crate::PROUD`], which is why
//!   the ways and doorways are kept clear of it.
//! - **Seeded per building.** Every draw comes from [`Dresser::random`] under the rule's name, so
//!   a building is dressed the same wherever and whenever it is, and the rules a building has
//!   no say in (another rule, another building) never change its draws.
//!
//! What the plaza, the road's stairs and the water have is dressed by the building nearest to
//! each spot, so every spot is dressed once and the chunk that bakes that building draws it.

mod growth;

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::color::hex_linear;
use integra_math::hash::Fnv64;
use integra_math::plane::{closest_on_segment, distance, segment_distance};
use integra_terrain::Land;
use integra_terrain::num::derive;
use serde::{Deserialize, Serialize};

use crate::dress::{Dresser, KitUse, Placement};
use crate::forms::{Rounding, divide};
use crate::recipe::{Foundation, Purpose, Recipe};
use crate::{Decor, Role, Way, What};

/// A town's set dressing (its recipe's `"dressing"`): see the module docs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dressing {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// What is kept clear of anything on the ground.
    #[serde(default)]
    pub clear: Clear,
    /// The rules, dressed layer by layer, in order within a layer.
    #[serde(default)]
    pub rules: Vec<Rule>,
}

/// What the ground dressing keeps clear of, metres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clear {
    /// How deep the ground in front of a doorway is kept clear, from its wall's face.
    pub door: f32,
    /// How far past a road's edge (and a stair's side) the ground is kept clear.
    pub road: f32,
}

/// Where a rule dresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum At {
    /// Along the foot of a building's outside walls, on the ground (or its plinth) before them,
    /// facing out.
    WallBase,
    /// A building's outside wall faces, each one spot as wide as it runs (marks and growth).
    Wall,
    /// Either side of each doorway out, facing out.
    Doorway,
    /// Hanging under the eaves along the front and the back, under the roof's edge.
    Eaves,
    /// Along the ridge, on the roof's top: only where the roof runs level along it with nothing
    /// higher to either side (on the ridge itself, never down a hip's slope), each spot's +x along
    /// the ridge.
    Ridge,
    /// Over the roof's slopes (growth).
    Roof,
    /// Under each window, on the outside of its wall.
    Sill,
    /// Along the edge of the street a building's lot fronts, between the lot and the road.
    Street,
    /// At the two front corners of a building's lot.
    Corner,
    /// Round the plaza's edge, facing in.
    Plaza,
    /// In the open ground of a lot about its building.
    Yard,
    /// Along the edges of a lot, just outside it: the band between its trodden ground and the
    /// wild, facing out.
    LotEdge,
    /// Where a lot meets water (on its deck, if it stands on piles), facing the water.
    WaterEdge,
    /// Either side of the foot and the head of the road's flights of stairs.
    Stairs,
    /// Either side of each end of a bridge.
    BridgeEnd,
    /// On a building's own spot: the middle of its plot, on its floor, facing its front. What a
    /// kit standing alone gives off (a brazier's fire, a camp fire's smoke, a maple's falling
    /// leaves) hangs here, exactly where its hand-placed spot says.
    Stand,
}

impl At {
    /// Whether what stands here stands on the ground (and is kept off the ways).
    fn on_ground(self) -> bool {
        !matches!(self, At::Wall | At::Eaves | At::Ridge | At::Roof | At::Sill | At::Stand)
    }

    /// Whether a spot here is on a building itself (its walls, roof, windows and doors), rather
    /// than in the open air about it: what a rule gives off there (`emit`) comes from a kit it
    /// places there, as smoke from a chimney, moths from a lantern.
    fn on_building(self) -> bool {
        matches!(self, At::WallBase | At::Wall | At::Doorway | At::Eaves | At::Ridge | At::Roof | At::Sill)
    }
}

/// When a rule dresses: [`Layer::Permanent`] first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    /// What stays: stone lanterns, woodpiles, barrels, potted trees.
    Permanent,
    /// How the day finds it: laundry out, nets drying, a boat drawn up.
    State,
    /// Vignettes that tell something.
    Story,
}

/// One rule of a town's dressing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub at: At,
    pub layer: Layer,
    /// Kits (keys under the game's kits) by weight: one is picked at each spot.
    #[serde(default)]
    pub kits: BTreeMap<String, f32>,
    /// Kits laid out together at each spot, in its frame.
    #[serde(default)]
    pub cluster: Vec<Part>,
    #[serde(default)]
    pub mark: Option<Mark>,
    #[serde(default)]
    pub growth: Option<Growth>,
    /// Emitters at each spot, in its frame.
    #[serde(default)]
    pub emit: Vec<Emit>,
    /// A lamp at each spot, in its frame.
    #[serde(default)]
    pub light: Option<Light>,
    /// Metres between spots along a line, or the side of an area's grid (ignored where a context
    /// has its own spots: doorways, windows, corners, stairs, bridge ends, wall faces).
    #[serde(default)]
    pub every: f32,
    /// How likely each spot is dressed.
    #[serde(default = "one")]
    pub chance: f32,
    /// At most this many spots dressed per building.
    #[serde(default)]
    pub most: Option<u32>,
    /// Metres it keeps clear about itself of what this pass has placed about the building (two
    /// keep apart by the mean of their gaps).
    #[serde(default)]
    pub gap: f32,
    /// Metres out from the face or the edge its spot is on, and up from where it stands
    /// (negative: down from the eaves, a hanging thing's top).
    #[serde(default)]
    pub out: f32,
    #[serde(default)]
    pub up: f32,
    /// Metres along its face or edge, either way at random.
    #[serde(default)]
    pub slide: f32,
    /// Its size, at random between the two.
    #[serde(default = "unit")]
    pub scale: [f32; 2],
    /// Degrees it is turned either way at random.
    #[serde(default)]
    pub turn: f32,
    /// It floats on the water out from its spot (a boat), rather than standing on the ground.
    #[serde(default)]
    pub floats: bool,
    /// The archetypes it keeps to, by name (none: every one its other tags allow).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub archetypes: Vec<String>,
    #[serde(default)]
    pub purposes: Vec<Purpose>,
    #[serde(default)]
    pub districts: Vec<String>,
    /// The kinds of road the building's lot must front.
    #[serde(default)]
    pub roads: Vec<String>,
    #[serde(default)]
    pub foundations: Vec<Foundation>,
    /// The building's wealth (1 at the core, 0 at the town's extent), `[low, high]`.
    #[serde(default)]
    pub wealth: Option<[f32; 2]>,
}

/// How high over a building's floor a roof's top must be for its ridge and slopes to be dressed,
/// metres: lower roofs (a porch's, a stall's) are walked under, not dressed.
const HEAD: f32 = 2.2;

/// How far either side of a ridge spot its roof is felt for, metres, and how much it may rise or
/// fall there for the spot to be on the ridge itself (level along it, nothing higher across it).
const RIDGE_PROBE: f32 = 0.4;
const RIDGE_LEVEL: f32 = 0.12;

/// How finely a roof is felt for its highest point over its plot, and then across its ridge for
/// where it runs, metres.
const CREST_GRID: f32 = 1.0;
const CREST_STEP: f32 = 0.1;

/// Where a roof's ridge runs over its plot, in the plot's frame: along x or z, through `at`
/// across it.
struct Crest {
    along_x: bool,
    at: f32,
}

/// The crest of a roof whose top over a point of its plot (`hw` by `hd` from its middle each way)
/// `top` gives: its highest point on a grid, the way the roof stays level from there (its ridge
/// runs that way, whichever way the plot is longer and wherever its wings stand), and finely
/// across that where it is highest. None over a plot with no roof.
fn crest(top: &dyn Fn(f32, f32) -> Option<f32>, hw: f32, hd: f32) -> Option<Crest> {
    let (nx, nz) = (((2.0 * hw) / CREST_GRID).ceil().max(1.0), ((2.0 * hd) / CREST_GRID).ceil().max(1.0));
    let mut best: Option<(f32, f32, f32)> = None;
    for i in 0..nx as u32 {
        for j in 0..nz as u32 {
            let (x, z) = (-hw + (i as f32 + 0.5) * 2.0 * hw / nx, -hd + (j as f32 + 0.5) * 2.0 * hd / nz);
            if let Some(h) = top(x, z)
                && best.is_none_or(|b| h > b.2)
            {
                best = Some((x, z, h));
            }
        }
    }
    let (x, z, h) = best?;
    let fall = |dx: f32, dz: f32| {
        [-1.0f32, 1.0]
            .iter()
            .map(|s| top(x + s * dx, z + s * dz).map_or(f32::INFINITY, |t| (h - t).abs()))
            .fold(0.0, f32::max)
    };
    let along_x = fall(RIDGE_PROBE, 0.0) <= fall(0.0, RIDGE_PROBE);
    let (half, t, mut at) = if along_x { (hd, x, z) } else { (hw, z, x) };
    let mut high = h;
    for k in 0..=((2.0 * half) / CREST_STEP).ceil() as u32 {
        let c = -half + k as f32 * CREST_STEP;
        if let Some(h) = if along_x { top(t, c) } else { top(c, t) }
            && h > high
        {
            (high, at) = (h, c);
        }
    }
    Some(Crest { along_x, at })
}

fn one() -> f32 {
    1.0
}
fn unit() -> [f32; 2] {
    [1.0, 1.0]
}

/// One kit of a [`Rule::cluster`], in its spot's frame (x along the face or edge, z out of it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub kit: String,
    #[serde(default)]
    pub at: [f32; 3],
    /// Degrees about up, +z towards +x.
    #[serde(default)]
    pub yaw: f32,
    #[serde(default = "one")]
    pub scale: f32,
}

/// A decal a rule leaves at each spot: on the face its spot is on, `height` metres up from the
/// spot's foot, as wide as the spot runs (a wall's face) or `width`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub kind: MarkKind,
    pub height: f32,
    #[serde(default)]
    pub width: f32,
    /// `#rrggbb`, sRGB.
    pub color: String,
    pub opacity: f32,
}

/// What a [`Mark`] shows (the renderer's decals of the same names).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkKind {
    /// Dirt and damp rising from its foot.
    Dirt,
    /// A blotchy stain.
    Stain,
    /// Paint and grime rubbed off.
    Wear,
    /// The wet band of a shore: dark below a wavering line.
    Shore,
}

/// Growth a rule spreads over its spot ([`At::Wall`]: ivy up the face; [`At::Roof`],
/// [`At::WallBase`]: moss), as one soft detail mesh per building.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Growth {
    pub kind: GrowthKind,
    /// The town materials of its leaves (or moss) and its stems.
    pub leaf: String,
    #[serde(default)]
    pub stem: Option<String>,
    /// How much of its spot it covers, 0..1.
    pub cover: f32,
    /// How high it climbs, metres, at random between the two (ivy).
    #[serde(default)]
    pub height: [f32; 2],
    /// How wide one patch spreads, metres, at random between the two.
    pub width: [f32; 2],
    /// Leaves (or tufts) per square metre of what it covers.
    pub density: f32,
    /// A leaf's (a tuft's) size, metres, at random between the two.
    pub size: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GrowthKind {
    /// Creepers climbing a wall from its foot, by space colonisation over the face.
    Ivy,
    /// Low cushions over a roof's slopes or along a wall's foot.
    Moss,
}

/// An effect a rule places, in its spot's frame: what the client plays there, named as its effect
/// library names it (a game's `data/vfx/effects/<name>.json`: hearth smoke, incense, motes,
/// falling leaves, fireflies), its own look, timing and light all the effect's. This crate draws
/// none of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emit {
    pub effect: String,
    #[serde(default)]
    pub at: [f32; 3],
    /// How big what it gives off is, relative to its effect's own.
    #[serde(default = "one")]
    pub size: f32,
}

/// A lamp a rule places, in its spot's frame: what glows in the kit it places there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Light {
    pub at: [f32; 3],
    /// Its size, metres (as `draw::lamps` gives a lamp's).
    pub size: f32,
    pub flame: Flame,
}

/// What burns in a [`Light`]: how a client lights and flickers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flame {
    /// A candle behind paper: soft, a little unsteady.
    Paper,
    /// An open fire (a brazier): bare, restless.
    Fire,
    /// A small bare flame in metal or glass (a niche lamp, an iron lantern): steady.
    Lamp,
}

/// A lamp placed by a building's dressing, in the world: its centre, size and flame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lit {
    pub at: [f32; 3],
    pub size: f32,
    pub flame: Flame,
}

/// An effect placed by a building's dressing, in the world (an [`Emit`] placed): its name, where, how
/// big, its variation.
#[derive(Clone, Debug, PartialEq)]
pub struct Emitter {
    pub effect: String,
    pub at: [f32; 3],
    pub size: f32,
    /// Its variation.
    pub seed: u32,
    /// The piece (index into the town's pieces) it goes with, [`Decor::ALWAYS`] for none.
    pub piece: u32,
}

/// A decal placed by a building's dressing, in the world: on the face through `center` facing
/// `normal`, `width` by `height` metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marked {
    pub kind: MarkKind,
    pub center: [f32; 3],
    pub normal: [f32; 3],
    pub width: f32,
    pub height: f32,
    /// Linear RGB.
    pub color: [f32; 3],
    pub opacity: f32,
    pub seed: u32,
}

/// One spot a rule dressed (a kit, a cluster, a lamp, an emitter): what measures of a town's
/// dressing count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prop {
    /// Its rule (an index into the recipe's dressing rules).
    pub rule: u16,
    pub at: [f32; 3],
}

impl Dressing {
    /// Every kit its rules name, sorted, once each.
    pub fn kits(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .rules
            .iter()
            .flat_map(|r| r.kits.keys().map(String::as_str).chain(r.cluster.iter().map(|p| p.kit.as_str())))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether its rules are whole and name what `recipe` has (districts, roads, materials).
    pub fn check(&self, recipe: &Recipe) -> Result<(), String> {
        let n = &recipe.name;
        if self.rules.is_empty() {
            return Ok(());
        }
        if !(self.clear.door >= 0.0 && self.clear.road >= 0.0) {
            return Err(format!("`{n}`: dressing.clear: door and road, 0 or more"));
        }
        for (i, r) in self.rules.iter().enumerate() {
            let what = format!("`{n}`: dressing rule `{}`", r.name);
            if self.rules[..i].iter().any(|o| o.name == r.name) {
                return Err(format!("{what}: two rules of that name"));
            }
            let places = [!r.kits.is_empty(), !r.cluster.is_empty(), r.mark.is_some(), r.growth.is_some()];
            let count = places.iter().filter(|p| **p).count();
            if count > 1 || (count == 0 && r.emit.is_empty() && r.light.is_none()) {
                return Err(format!("{what}: one of kits, cluster, mark or growth (or only emit or light)"));
            }
            if !r.emit.is_empty() && r.at.on_building() && r.kits.is_empty() && r.cluster.is_empty() {
                return Err(format!(
                    "{what}: emits at {:?} from nothing: what a building gives off comes from a kit the rule places (a chimney, a lantern)",
                    r.at
                ));
            }
            if r.kits.values().any(|w| !w.is_finite() || *w <= 0.0) {
                return Err(format!("{what}: kits' weights above 0"));
            }
            let linear = matches!(
                r.at,
                At::WallBase
                    | At::Eaves
                    | At::Ridge
                    | At::Street
                    | At::Plaza
                    | At::Yard
                    | At::LotEdge
                    | At::WaterEdge
                    | At::Roof
            );
            let face = matches!(r.at, At::Wall) || r.mark.is_some() || r.growth.is_some();
            if linear && !face && (!r.every.is_finite() || r.every <= 0.0) {
                return Err(format!("{what}: every, above 0 at {:?}", r.at));
            }
            if !(0.0..=1.0).contains(&r.chance) {
                return Err(format!("{what}: chance within 0..1"));
            }
            if !(r.scale[0] > 0.0 && r.scale[1] >= r.scale[0]) || r.gap < 0.0 {
                return Err(format!("{what}: scale [low, high] above 0, gap 0 or more"));
            }
            if r.floats && r.at != At::WaterEdge {
                return Err(format!("{what}: only what is at the water's edge floats"));
            }
            if let Some(g) = &r.growth {
                let fits = match g.kind {
                    GrowthKind::Ivy => r.at == At::Wall,
                    GrowthKind::Moss => matches!(r.at, At::Roof | At::WallBase),
                };
                if !fits {
                    return Err(format!("{what}: {:?} does not grow at {:?}", g.kind, r.at));
                }
                for m in std::iter::once(&g.leaf).chain(&g.stem) {
                    if recipe.material(m).is_none() {
                        return Err(format!("{what}: growth names material `{m}`, not in `materials`"));
                    }
                }
                let sane = (0.0..=1.0).contains(&g.cover)
                    && g.width[0] > 0.0
                    && g.width[1] >= g.width[0]
                    && g.size[0] > 0.0
                    && g.size[1] >= g.size[0]
                    && g.density > 0.0
                    && g.height[1] >= g.height[0];
                if !sane {
                    return Err(format!(
                        "{what}: growth: cover within 0..1, width, size and height [low, high], density above 0"
                    ));
                }
            }
            if let Some(m) = &r.mark {
                if hex_linear(&m.color).is_err()
                    || !m.height.is_finite()
                    || m.height <= 0.0
                    || !(0.0..=1.0).contains(&m.opacity)
                {
                    return Err(format!("{what}: mark: a #rrggbb colour, a height above 0, an opacity within 0..1"));
                }
                if m.width <= 0.0 && r.at != At::Wall {
                    return Err(format!("{what}: mark: a width above 0 where its spot is not a wall's face"));
                }
            }
            if let Some(a) = r.archetypes.iter().find(|a| recipe.archetype(a).is_none()) {
                return Err(format!("{what}: no archetype `{a}`"));
            }
            if r.at == At::Stand && r.archetypes.is_empty() {
                return Err(format!("{what}: at Stand, the archetypes it keeps to"));
            }
            for d in &r.districts {
                recipe.district(d).ok_or_else(|| format!("{what}: no district `{d}`"))?;
            }
            for k in &r.roads {
                recipe.road(k).ok_or_else(|| format!("{what}: no road kind `{k}`"))?;
            }
        }
        Ok(())
    }
}

/// Where a rule dresses one thing, in the world: its foot, the way out of the face or edge it
/// is on (its frame's +z, turned `yaw` from +z towards +x), how far it runs along it (a face:
/// for marks and growth), how high the face rises over the foot, and the piece it goes with.
#[derive(Clone, Copy, Debug)]
struct Spot {
    at: [f32; 3],
    yaw: f32,
    run: f32,
    height: f32,
    piece: u32,
}

impl Spot {
    fn frame(&self) -> Placement {
        Placement { at: self.at, yaw: self.yaw, scale: 1.0 }
    }
}

/// What a building's dressing keeps clear of and reads, gathered once for it.
struct Site<'a> {
    land: &'a Land,
    /// Road stretches near it: their ends (centre line, xz) and half width.
    ways: Vec<([f32; 2], [f32; 2], f32)>,
    /// The ground in front of each doorway (in the town) near it: its centre line's ends at the
    /// wall's face and `clear.door` out, and its half width.
    doors: Vec<([f32; 2], [f32; 2], f32)>,
    /// What this pass has placed about the building: where (xz) and how far it keeps others.
    placed: Vec<([f32; 2], f32)>,
    /// Its outside wall faces ([`faces`]), once a rule has asked for them.
    faces: Option<Vec<Spot>>,
}

fn xz(p: [f32; 3]) -> [f32; 2] {
    [p[0], p[2]]
}

/// Dress `d`'s building by its town's dressing rules (see the module docs).
pub(crate) fn dress(d: &mut Dresser) {
    let town = d.town;
    let rules = &town.recipe.dressing;
    if rules.rules.is_empty() {
        return;
    }
    let b = &town.buildings[d.building as usize];
    if !matches!(b.what, What::Archetype(_) | What::Bridge(_)) {
        return;
    }
    let reach = 30.0;
    let (lo, hi) = (b.bounds.min, b.bounds.max);
    let near = |p: [f32; 3]| p[0] > lo.x - reach && p[0] < hi.x + reach && p[2] > lo.z - reach && p[2] < hi.z + reach;
    let mut ways = Vec::new();
    for road in &town.roads {
        for (k, w) in road.points.windows(2).enumerate() {
            if near(w[0]) || near(w[1]) {
                let extra = if road.ways.get(k) == Some(&Way::Stairs) { rules.clear.road } else { 0.0 };
                ways.push((xz(w[0]), xz(w[1]), road.width * 0.5 + rules.clear.road + extra));
            }
        }
    }
    let mut doors = Vec::new();
    // A held form's doors are no door of the town's until a game stands it.
    for door in town.doors.iter().filter(|door| town.planned(door.building)) {
        let c = door.opening.center();
        if !near(c.into_array()) || !outside(d, door.building, c + door.out * 0.6) {
            continue;
        }
        let o = door.out;
        // The face: the opening's side towards the way out.
        let half = door.opening.max - door.opening.min;
        let depth = (half.x * o.x.abs() + half.z * o.z.abs()) * 0.5;
        let face = c + o * depth;
        let width = (half.x * o.z.abs() + half.z * o.x.abs()) * 0.5;
        doors.push((xz(face.into_array()), xz((face + o * rules.clear.door).into_array()), width + 0.2));
    }
    let mut site = Site { land: d.land, ways, doors, placed: Vec::new(), faces: None };
    let mut order: Vec<usize> = (0..rules.rules.len()).collect();
    order.sort_by_key(|&i| rules.rules[i].layer);
    let mut moss = growth::Patches::default();
    let mut ivy = growth::Patches::default();
    for i in order {
        let rule = &rules.rules[i];
        if !tagged(d, rule) {
            continue;
        }
        let mut rng = d.random(&rule.name);
        let mut spots = spots(d, &mut site, rule, &mut rng);
        if rule.at == At::Plaza {
            spots.sort_by_key(|s| pair_key(&town.plaza, s.at));
        }
        let mut taken = 0u32;
        for spot in spots {
            if rule.most.is_some_and(|m| taken >= m) {
                break;
            }
            // Round the plaza a mirrored pair rolls once between them, whichever building
            // dresses each: a formal square is dressed the same either side of its axis.
            let roll = if rule.at == At::Plaza {
                pair_roll(town, &rule.name, pair_key(&town.plaza, spot.at))
            } else {
                rng.next_f32()
            };
            if roll >= rule.chance {
                continue;
            }
            if place(d, &mut site, rule, i as u16, spot, &mut rng, [&mut moss, &mut ivy]) {
                taken += 1;
            }
        }
    }
    for (patches, kind) in [(moss, GrowthKind::Moss), (ivy, GrowthKind::Ivy)] {
        if let Some(lods) = patches.mesh(kind) {
            d.detail(Arc::new(lods), growth::UNTIL, u16::MAX, true);
        }
    }
}

/// How far round the plaza's edge from the middle of its head's side (the side its landmark
/// stands at; its +X side where none does) a point by it is, either way, in tenths of a metre: the
/// same for a point and its mirror across the plaza's axis.
fn pair_key(plaza: &crate::Plaza, at: [f32; 3]) -> u32 {
    let (dx, dz) = (at[0] - plaza.centre[0], at[2] - plaza.centre[1]);
    let f = plaza.head.map_or([1.0, 0.0], crate::forms::forward);
    // Along the axis towards the head, and across it either way.
    let (a, c) = (dx * f[0] + dz * f[1], (dz * f[0] - dx * f[1]).abs());
    let h = plaza.half;
    let round = if a >= c {
        c
    } else if -a >= c {
        4.0 * h - c
    } else {
        2.0 * h - a
    };
    (round.max(0.0) * 10.0).round() as u32
}

/// The chance roll a rule makes for the mirrored pair `key` round the plaza ([`pair_key`]): the
/// same whichever building dresses either of the pair, its own for each town.
fn pair_roll(town: &crate::Settlement, rule: &str, key: u32) -> f32 {
    let mut h = Fnv64::default();
    h.write(rule.as_bytes());
    let core = (u64::from(town.core[0].to_bits()) << 32) | u64::from(town.core[2].to_bits());
    Random::seeded(derive(derive(core, h.finish()), u64::from(key))).next_f32()
}
/// Whether point `p` is outside every room of building `building`.
fn outside(d: &Dresser, building: u32, p: Vec3) -> bool {
    !d.town.buildings[building as usize].storeys(d.town).iter().any(|s| {
        let r = &s.room;
        p.x >= r.min.x && p.x <= r.max.x && p.y >= r.min.y && p.y <= r.max.y && p.z >= r.min.z && p.z <= r.max.z
    })
}

/// Whether point `p` is in a room of any building of the town as planned (inside its walls,
/// between its floor and the top of its walls).
fn in_a_room(d: &Dresser, p: Vec3) -> bool {
    d.town.storeys.iter().filter(|s| d.town.planned(s.building)).any(|s| {
        let r = &s.room;
        p.x > r.min.x && p.x < r.max.x && p.y >= r.min.y && p.y <= r.max.y && p.z > r.min.z && p.z < r.max.z
    })
}

/// Whether `d`'s building is one `rule` keeps to.
fn tagged(d: &Dresser, rule: &Rule) -> bool {
    let town = d.town;
    let recipe = &town.recipe;
    let b = &town.buildings[d.building as usize];
    let bridge = matches!(b.what, What::Bridge(_));
    if bridge != (rule.at == At::BridgeEnd) {
        return false;
    }
    let of = |a: u16| rule.archetypes.contains(&recipe.archetypes[a as usize].name);
    if !rule.archetypes.is_empty() && !matches!(b.what, What::Archetype(a) if of(a)) {
        return false;
    }
    if !rule.purposes.is_empty() && (bridge || !rule.purposes.contains(&b.purpose)) {
        return false;
    }
    let lot = town.lots.get(b.lot as usize);
    if !rule.districts.is_empty()
        && !lot.is_some_and(|l| rule.districts.iter().any(|n| recipe.district(n) == Some(l.district as usize)))
    {
        return false;
    }
    if !rule.roads.is_empty() {
        let fronts = lot.filter(|l| l.road != u32::MAX).map(|l| town.roads[l.road as usize].kind as usize);
        if !fronts.is_some_and(|k| rule.roads.iter().any(|n| recipe.road(n) == Some(k))) {
            return false;
        }
    }
    if !rule.foundations.is_empty() && !lot.is_some_and(|l| rule.foundations.contains(&l.foundation)) {
        return false;
    }
    if let Some([w0, w1]) = rule.wealth {
        let (dx, dz) = (b.origin[0] - town.core[0], b.origin[2] - town.core[2]);
        let wealth = (1.0 - (dx * dx + dz * dz).sqrt() / recipe.extent.max(1.0)).clamp(0.0, 1.0);
        if wealth < w0 || wealth > w1 {
            return false;
        }
    }
    true
}

/// The pieces of the town as planned over `(x, z)` whose column there reaches `[y0, y1]`:
/// (piece, bottom, top). A held form's are left out: set dressing never stands on one.
fn columns(d: &Dresser, x: f32, z: f32, y0: f32, y1: f32) -> Vec<(u32, f32, f32)> {
    let town = d.town;
    let probe = Aabb { min: Vec3::new(x - 0.01, y0, z - 0.01), max: Vec3::new(x + 0.01, y1, z + 0.01) };
    town.index
        .overlapping(&town.pieces, &probe, 0.0)
        .into_iter()
        .filter(|&p| !town.pieces[p as usize].hidden && town.planned(town.pieces[p as usize].building))
        .filter_map(|p| town.pieces[p as usize].hull.column(x, z).map(|(lo, hi)| (p, lo, hi)))
        .filter(|&(_, lo, hi)| hi >= y0 && lo <= y1)
        .collect()
}

/// What stands at `(x, z)` for something on the ground there whose foot is about `near`: the
/// highest top of a piece within half a metre of it, else the land (its water, if it is over
/// water: `Err`).
fn ground(d: &Dresser, land: &Land, x: f32, z: f32, near: f32) -> Result<(f32, u32), f32> {
    let top = columns(d, x, z, near - 0.6, near + 0.5)
        .into_iter()
        .filter(|&(_, _, hi)| hi <= near + 0.5)
        .max_by(|a, b| a.2.total_cmp(&b.2));
    let s = land.surface_at(x, z);
    match top {
        Some((p, _, hi)) if hi >= s.ground - 0.05 => Ok((hi, p)),
        _ if s.on_water() => Err(s.height),
        _ => Ok((s.ground, Decor::ALWAYS)),
    }
}

/// The spots of `rule`'s context about `d`'s building.
fn spots(d: &Dresser, site: &mut Site, rule: &Rule, rng: &mut Random) -> Vec<Spot> {
    let town = d.town;
    let b = &town.buildings[d.building as usize];
    let every = rule.every.max(0.3);
    let floor = b.origin[1];
    match rule.at {
        At::WallBase | At::Wall | At::Eaves | At::Sill | At::Doorway | At::Ridge | At::Roof if b.plot.is_none() => {
            Vec::new()
        }
        At::WallBase | At::Wall => {
            let faces = site.faces.get_or_insert_with(|| faces(d));
            if rule.at == At::Wall {
                return faces.clone();
            }
            let mut out = Vec::new();
            for f in faces.iter() {
                along(f, every, rng, &mut out);
            }
            out
        }
        At::Doorway => {
            let mut out = Vec::new();
            for door in b.doors(town) {
                let c = door.opening.center();
                if !outside(d, d.building, c + door.out * 0.6) || door.opening.min.y > floor + 1.0 {
                    continue;
                }
                let o = door.out;
                let size = door.opening.max - door.opening.min;
                let depth = (size.x * o.x.abs() + size.z * o.z.abs()) * 0.5;
                let width = (size.x * o.z.abs() + size.z * o.x.abs()) * 0.5;
                let yaw = o.x.atan2(o.z);
                let side = Vec3::new(o.z, 0.0, -o.x);
                let face = c + o * depth;
                for s in [-1.0, 1.0] {
                    let p = face + side * (s * (width + 0.45));
                    out.push(Spot {
                        at: [p.x, door.opening.min.y, p.z],
                        yaw,
                        run: 0.0,
                        height: 0.0,
                        piece: Decor::ALWAYS,
                    });
                }
            }
            out
        }
        At::Eaves => {
            let mut out = Vec::new();
            for f in site.faces.get_or_insert_with(|| faces(d)).iter() {
                let mut line = Vec::new();
                along(f, every, rng, &mut line);
                for s in line {
                    // Under the roof's edge just out from the face, if a roof is over it there.
                    let o = Placement::at([0.0; 3]).turned(s.yaw).dir([0.0, 0.0, 1.0]);
                    let (x, z) = (s.at[0] + o[0] * 0.35, s.at[2] + o[2] * 0.35);
                    let roof = columns(d, x, z, floor + 2.4, b.bounds.max.y)
                        .into_iter()
                        .filter(|&(p, _, _)| {
                            town.pieces[p as usize].building == d.building && town.pieces[p as usize].role == Role::Roof
                        })
                        .min_by(|a, c| a.1.total_cmp(&c.1));
                    if let Some((p, under, _)) = roof {
                        out.push(Spot { at: [x, under, z], yaw: s.yaw, run: 0.0, height: 0.0, piece: p });
                    }
                }
            }
            out
        }
        At::Ridge | At::Roof => {
            let plot = b.plot.as_ref().expect("checked");
            let (hw, hd) = (plot.width * 0.5, plot.depth * 0.5);
            let mut out = Vec::new();
            // The building's roof at its top over a point of its plot's frame: its piece and height.
            let top = |lx: f32, lz: f32| {
                let w = d.frame.point([lx, 0.0, lz]);
                columns(d, w[0], w[2], floor + HEAD, b.bounds.max.y + 1.0)
                    .into_iter()
                    .filter(|&(p, _, _)| {
                        town.pieces[p as usize].building == d.building && town.pieces[p as usize].role == Role::Roof
                    })
                    .max_by(|a, c| a.2.total_cmp(&c.2))
                    .map(|(p, _, hi)| (w, p, hi))
            };
            let probe = |lx: f32, lz: f32, yaw: f32, out: &mut Vec<Spot>| {
                if let Some((w, p, hi)) = top(lx, lz) {
                    out.push(Spot { at: [w[0], hi, w[2]], yaw, run: every, height: 0.0, piece: p });
                }
            };
            if rule.at == At::Ridge {
                let Some(crest) = crest(&|x, z| top(x, z).map(|(_, _, h)| h), hw, hd) else { return out };
                let along =
                    |t: f32, across: f32| if crest.along_x { (t, crest.at + across) } else { (crest.at + across, t) };
                let height = |t: f32, across: f32| {
                    let (lx, lz) = along(t, across);
                    top(lx, lz).map(|(_, _, h)| h)
                };
                // On the ridge itself: the roof level along the line there, and nothing of it
                // higher to either side (not down a hip's slope).
                let on_ridge = |t: f32, hi: f32| {
                    let level = [-RIDGE_PROBE, RIDGE_PROBE]
                        .iter()
                        .all(|&s| height(t + s, 0.0).is_some_and(|h| (h - hi).abs() <= RIDGE_LEVEL));
                    let highest = [-RIDGE_PROBE, RIDGE_PROBE]
                        .iter()
                        .all(|&s| height(t, s).is_none_or(|h| h <= hi + RIDGE_LEVEL * 0.5));
                    level && highest
                };
                let half = if crest.along_x { hw } else { hd };
                let mut t = -half + rng.range(0.3, every.min(2.0 * half));
                // Square to the ridge: a kit's +x along it, either way.
                let axis = d.frame.dir(if crest.along_x { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] });
                let ridge = (-axis.z).atan2(axis.x);
                while t < half - 0.3 {
                    let yaw = ridge + if rng.range(0.0, 1.0) < 0.5 { 0.0 } else { PI };
                    let (lx, lz) = along(t, 0.0);
                    if let Some((w, p, hi)) = top(lx, lz).filter(|&(_, _, hi)| on_ridge(t, hi)) {
                        out.push(Spot { at: [w[0], hi, w[2]], yaw, run: every, height: 0.0, piece: p });
                    }
                    t += every;
                }
            } else {
                let mut z = -hd + every * 0.5;
                while z < hd {
                    let mut x = -hw + every * 0.5;
                    while x < hw {
                        let (jx, jz, yaw) =
                            (rng.range(-0.3, 0.3) * every, rng.range(-0.3, 0.3) * every, rng.range(-PI, PI));
                        probe(x + jx, z + jz, yaw, &mut out);
                        x += every;
                    }
                    z += every;
                }
            }
            out
        }
        At::Sill => {
            let mut out = Vec::new();
            for w in b.windows(town) {
                let o = w.out;
                if o.y.abs() > 0.5 {
                    continue;
                }
                let c = w.opening.center();
                let size = w.opening.max - w.opening.min;
                let depth = (size.x * o.x.abs() + size.z * o.z.abs()) * 0.5;
                let p = c + o * depth;
                let run = (size.x * o.z.abs() + size.z * o.x.abs()).max(0.4);
                out.push(Spot {
                    at: [p.x, w.opening.min.y, p.z],
                    yaw: o.x.atan2(o.z),
                    run,
                    height: 0.0,
                    piece: w.piece,
                });
            }
            out
        }
        At::Street | At::Corner | At::Yard | At::LotEdge => {
            let Some(lot) = town.lots.get(b.lot as usize) else { return Vec::new() };
            let [x0, z0, x1, z1] = lot.footprint;
            let (cx, cz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
            let turn = lot.facing as f32 * FRAC_PI_2;
            let front = Placement::at([cx, 0.0, cz]).turned(turn);
            let (lw, ld) = if lot.facing % 2 == 0 { (x1 - x0, z1 - z0) } else { (z1 - z0, x1 - x0) };
            let mut out = Vec::new();
            match rule.at {
                At::Street if lot.road != u32::MAX => {
                    let mut t = -lw * 0.5 + rng.range(0.0, every);
                    while t < lw * 0.5 {
                        let p = front.point([t, 0.0, ld * 0.5]);
                        out.push(Spot {
                            at: [p[0], floor, p[2]],
                            yaw: turn,
                            run: every,
                            height: 0.0,
                            piece: Decor::ALWAYS,
                        });
                        t += every;
                    }
                }
                At::Corner => {
                    // A lot over a road (a gate's) has its corners on it: each is moved off the
                    // road, square to it, to its side.
                    let over = road_at(d, [cx, cz], 0.0).is_some();
                    let corners: &[[f32; 2]] = if over {
                        &[[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]]
                    } else {
                        &[[-1.0, 1.0], [1.0, 1.0]]
                    };
                    for &[sx, sz] in corners {
                        let mut p = xz(front.point([sx * lw * 0.5, 0.0, sz * ld * 0.5]));
                        if let Some((foot, half)) = road_at(d, p, d.town.recipe.dressing.clear.road + 0.6) {
                            let (dx, dz) = (p[0] - foot[0], p[1] - foot[1]);
                            let l = (dx * dx + dz * dz).sqrt().max(1e-3);
                            p = [foot[0] + dx / l * half, foot[1] + dz / l * half];
                        }
                        out.push(Spot {
                            at: [p[0], floor, p[1]],
                            yaw: turn + sx * PI * 0.25,
                            run: 0.0,
                            height: 0.0,
                            piece: Decor::ALWAYS,
                        });
                    }
                }
                At::LotEdge => {
                    // Each side, its middle and the way out, local to the lot's front.
                    let sides: [([f32; 2], [f32; 2], f32); 4] = [
                        ([0.0, ld * 0.5], [0.0, 1.0], lw * 0.5),
                        ([0.0, -ld * 0.5], [0.0, -1.0], lw * 0.5),
                        ([lw * 0.5, 0.0], [1.0, 0.0], ld * 0.5),
                        ([-lw * 0.5, 0.0], [-1.0, 0.0], ld * 0.5),
                    ];
                    for (mid, way, half) in sides {
                        let yaw = turn + way[0].atan2(way[1]);
                        let mut t = -half + rng.range(0.0, every);
                        while t < half {
                            let p = front.point([mid[0] + way[1] * t, 0.0, mid[1] - way[0] * t]);
                            out.push(Spot {
                                at: [p[0], floor, p[2]],
                                yaw,
                                run: every,
                                height: 0.0,
                                piece: Decor::ALWAYS,
                            });
                            t += every;
                        }
                    }
                }
                At::Yard => {
                    let keep = b.bounds;
                    let mut z = z0 + every * 0.5;
                    while z < z1 {
                        let mut x = x0 + every * 0.5;
                        while x < x1 {
                            let (px, pz) = (x + rng.range(-0.35, 0.35) * every, z + rng.range(-0.35, 0.35) * every);
                            let inside = px > keep.min.x - 0.8
                                && px < keep.max.x + 0.8
                                && pz > keep.min.z - 0.8
                                && pz < keep.max.z + 0.8;
                            if !inside {
                                out.push(Spot {
                                    at: [px, floor, pz],
                                    yaw: rng.range(-PI, PI),
                                    run: 0.0,
                                    height: 0.0,
                                    piece: Decor::ALWAYS,
                                });
                            }
                            x += every;
                        }
                        z += every;
                    }
                }
                _ => {}
            }
            out
        }
        At::WaterEdge => {
            let Some(lot) = town.lots.get(b.lot as usize) else { return Vec::new() };
            let [x0, z0, x1, z1] = lot.footprint;
            let m = 2.0;
            let (cx, cz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
            let mut ring = Vec::new();
            let mut edge = |a: [f32; 2], c: [f32; 2]| {
                let len = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2)).sqrt();
                let mut t = rng.range(0.0, every);
                while t < len {
                    let f = t / len;
                    ring.push([a[0] + (c[0] - a[0]) * f, a[1] + (c[1] - a[1]) * f]);
                    t += every;
                }
            };
            let (a, c) = ([x0 - m, z0 - m], [x1 + m, z1 + m]);
            edge([a[0], a[1]], [c[0], a[1]]);
            edge([c[0], a[1]], [c[0], c[1]]);
            edge([c[0], c[1]], [a[0], c[1]]);
            edge([a[0], c[1]], [a[0], a[1]]);
            let mut out = Vec::new();
            for [px, pz] in ring {
                if !d.land.surface_at(px, pz).on_water() {
                    continue;
                }
                // Back towards the lot to where the water ends: the shore, or a deck's edge.
                let (dx, dz) = (cx - px, cz - pz);
                let len = (dx * dx + dz * dz).sqrt().max(1e-3);
                let (ux, uz) = (dx / len, dz / len);
                let mut t = 0.0;
                while t < len {
                    let (qx, qz) = (px + ux * t, pz + uz * t);
                    if let Ok((y, piece)) = ground(d, d.land, qx, qz, floor) {
                        out.push(Spot { at: [qx, y, qz], yaw: (-ux).atan2(-uz), run: every, height: 0.0, piece });
                        break;
                    }
                    t += 0.25;
                }
            }
            out
        }
        At::Plaza | At::Stairs => {
            // Spots of the town's own (the plaza's ring, the road's stairs), dressed by their
            // nearest building.
            let mut all = Vec::new();
            if rule.at == At::Plaza {
                // Round the square's edge just inside it, the same on each side (mirrored about
                // each side's middle, where a street comes in or the hall's approach meets it),
                // each facing in square to its side; mirrored pairs across the plaza's axis
                // nearest the hall first ([`pair_key`]), each pair dressed alike in [`dress`].
                let plaza = &town.plaza;
                let inset = 0.8f32.min(plaza.half - 1.0).max(0.0);
                // An even number to a side: none on its middle, in a street's mouth or the
                // hall's approach.
                let per_side = (divide(2.0 * (plaza.half - inset), every, Rounding::Down) / 2 * 2).max(2);
                let n = per_side * 4;
                for k in 0..n {
                    let [x, z] = plaza.edge_at((k as f32 + 0.5) / n as f32, inset);
                    let (dx, dz) = (x - plaza.centre[0], z - plaza.centre[1]);
                    let inward = if dx.abs() >= dz.abs() { [-dx.signum(), 0.0] } else { [0.0, -dz.signum()] };
                    let at = [x, town.core[1], z];
                    all.push(Spot {
                        at,
                        yaw: inward[0].atan2(inward[1]),
                        run: every,
                        height: 0.0,
                        piece: Decor::ALWAYS,
                    });
                }
            } else {
                for road in &town.roads {
                    let n = road.ways.len();
                    for k in 0..n {
                        let stairs = road.ways[k] == Way::Stairs;
                        let before = k > 0 && road.ways[k - 1] == Way::Stairs;
                        let after = k + 1 < n && road.ways[k + 1] == Way::Stairs;
                        // A flight's first and last stretches.
                        let ends: Vec<(usize, usize)> = match (stairs, before, after) {
                            (true, false, _) => vec![(k, k + 1)],
                            (true, _, false) => vec![(k + 1, k)],
                            _ => Vec::new(),
                        };
                        for (foot, on) in ends {
                            let (p, q) = (road.points[foot], road.points[on]);
                            let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
                            let len = (dx * dx + dz * dz).sqrt().max(1e-3);
                            let (ux, uz) = (dx / len, dz / len);
                            let half = road.width * 0.5 + 0.5;
                            for s in [-1.0, 1.0] {
                                let at = [p[0] - ux * 0.6 + uz * half * s, p[1], p[2] - uz * 0.6 - ux * half * s];
                                all.push(Spot {
                                    at,
                                    yaw: ux.atan2(uz) + PI,
                                    run: 0.0,
                                    height: 0.0,
                                    piece: Decor::ALWAYS,
                                });
                            }
                        }
                    }
                }
            }
            all.retain(|s| nearest(d, s.at) == Some(d.building));
            all
        }
        At::Stand => vec![Spot { at: b.origin, yaw: d.frame.facing as f32 * FRAC_PI_2, run: 0.0, height: 0.0, piece: Decor::ALWAYS }],
        At::BridgeEnd => {
            let What::Bridge(r) = b.what else { return Vec::new() };
            let road = &town.roads[r as usize];
            let mut out = Vec::new();
            let on: Vec<usize> = (0..road.ways.len()).filter(|&k| road.ways[k] == Way::Bridge).collect();
            let (Some(&first), Some(&last)) = (on.first(), on.last()) else { return out };
            for (end, inward) in [(first, first + 1), (last + 1, last)] {
                let (p, q) = (road.points[end], road.points[inward]);
                let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
                let len = (dx * dx + dz * dz).sqrt().max(1e-3);
                let (ux, uz) = (dx / len, dz / len);
                let half = road.width * 0.5 + 0.5;
                for s in [-1.0, 1.0] {
                    let at = [p[0] - ux * 0.8 + uz * half * s, p[1], p[2] - uz * 0.8 - ux * half * s];
                    out.push(Spot { at, yaw: ux.atan2(uz) + PI, run: 0.0, height: 0.0, piece: Decor::ALWAYS });
                }
            }
            out
        }
    }
}

/// The road `p` (xz) is on, past its edge by `past` metres: the nearest point of its centre line
/// and how far from it its edge and `past` reach.
fn road_at(d: &Dresser, p: [f32; 2], past: f32) -> Option<([f32; 2], f32)> {
    let mut best: Option<(f32, [f32; 2], f32)> = None;
    for road in &d.town.roads {
        let half = road.width * 0.5 + past;
        for w in road.points.windows(2) {
            let (foot, _) = closest_on_segment(p, xz(w[0]), xz(w[1]));
            let dist = distance(p, foot);
            if dist < half && best.is_none_or(|(bd, _, _)| dist < bd) {
                best = Some((dist, foot, half));
            }
        }
    }
    best.map(|(_, foot, half)| (foot, half))
}

/// The building with a lot nearest `at` (by its footprint's centre), if any.
fn nearest(d: &Dresser, at: [f32; 3]) -> Option<u32> {
    let town = d.town;
    let mut best: Option<(f32, u32)> = None;
    for (i, b) in town.buildings.iter().enumerate() {
        if !matches!(b.what, What::Archetype(_)) || b.lot == u32::MAX || b.held.is_some() {
            continue;
        }
        let c = b.bounds.center();
        let d2 = (c.x - at[0]).powi(2) + (c.z - at[2]).powi(2);
        if best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, i as u32));
        }
    }
    best.map(|(_, i)| i)
}

/// Spots `every` metres apart along face `f`, the first at random within the first stretch.
fn along(f: &Spot, every: f32, rng: &mut Random, out: &mut Vec<Spot>) {
    let frame = f.frame();
    let mut t = rng.range(0.0, every.min(f.run));
    while t < f.run {
        let p = frame.point([t - f.run * 0.5, 0.0, 0.0]);
        out.push(Spot { at: p, yaw: f.yaw, run: every, height: f.height, piece: f.piece });
        t += every;
    }
}

/// The outside wall faces of `d`'s building's ground floor: each run of its footprint's sides
/// where a wall stands, its foot at the ground before it (spots whose `run` is the run's length,
/// `height` how high the wall rises over its foot).
fn faces(d: &Dresser) -> Vec<Spot> {
    let town = d.town;
    let b = &town.buildings[d.building as usize];
    let Some(plot) = b.plot.as_ref() else { return Vec::new() };
    if !town.planned(d.building) {
        return Vec::new();
    }
    let floor = b.origin[1];
    // What of it stands at waist height.
    let waist = floor + 1.2;
    let walls: Vec<u32> = b
        .pieces
        .clone()
        .filter(|&p| {
            let piece = &town.pieces[p as usize];
            !piece.hidden && piece.hull.bounds.min.y < waist && piece.hull.bounds.max.y > waist
        })
        .collect();
    let (hw, hd) = (plot.width * 0.5, plot.depth * 0.5);
    let step = 0.5;
    let mut out = Vec::new();
    // Each side: its middle, the way along it and the way out (local).
    let sides: [([f32; 2], [f32; 2], f32); 4] = [
        ([0.0, hd], [1.0, 0.0], hw),
        ([0.0, -hd], [-1.0, 0.0], hw),
        ([hw, 0.0], [0.0, -1.0], hd),
        ([-hw, 0.0], [0.0, 1.0], hd),
    ];
    for (mid, dir, half) in sides {
        // The way out of the footprint across this side (its `dir` turned a quarter clockwise
        // seen from above): +z for the side at +z, +x for the side at +x.
        let outward = [-dir[1], dir[0]];
        // Where the wall's face is at each step along the side (None: no wall there).
        let mut run: Vec<Option<([f32; 3], u32, f32)>> = Vec::new();
        let mut t = -half + step * 0.5;
        while t < half {
            let base = [mid[0] + dir[0] * t, mid[1] + dir[1] * t];
            let mut found = None;
            // From outside in, the first point in a piece of the building at waist height: its
            // outer face, never what stands inside against it.
            let mut k = 1.0;
            let mut last: Option<(f32, u32)> = None;
            while k > -1.2 {
                let w = d.frame.point([base[0] + outward[0] * k, waist, base[1] + outward[1] * k]);
                let over = |p: &u32| {
                    let column = town.pieces[*p as usize].hull.column(w[0], w[2]);
                    column.is_some_and(|(lo, hi)| hi >= waist && lo <= waist)
                };
                if let Some(&p) = walls.iter().find(|p| over(p)) {
                    last = Some((k, p));
                    break;
                }
                k -= 0.05;
            }
            if let Some((k, p)) = last {
                let w = d.frame.point([base[0] + outward[0] * (k + 0.05), floor, base[1] + outward[1] * (k + 0.05)]);
                let top = town.pieces[p as usize].bounds().max.y;
                found = Some((w, p, top - floor));
            }
            run.push(found);
            t += step;
        }
        // Contiguous runs, each one face.
        let mut k = 0;
        while k < run.len() {
            if run[k].is_none() {
                k += 1;
                continue;
            }
            let start = k;
            while k < run.len() && run[k].is_some() {
                k += 1;
            }
            let pts: Vec<([f32; 3], u32, f32)> = run[start..k].iter().map(|r| r.expect("some")).collect();
            if pts.len() < 2 {
                continue;
            }
            let (a, c) = (pts[0].0, pts[pts.len() - 1].0);
            let mid = [(a[0] + c[0]) * 0.5, floor, (a[2] + c[2]) * 0.5];
            let length = pts.len() as f32 * step;
            let out_w = d.frame.dir([outward[0], 0.0, outward[1]]);
            let height = pts.iter().map(|p| p.2).fold(f32::MAX, f32::min);
            let piece = pts[pts.len() / 2].1;
            out.push(Spot { at: mid, yaw: out_w.x.atan2(out_w.z), run: length, height, piece });
        }
    }
    out
}

/// Dress `spot` by `rule` if it fits there; whether it did.
fn place(
    d: &mut Dresser,
    site: &mut Site,
    rule: &Rule,
    index: u16,
    spot: Spot,
    rng: &mut Random,
    growth: [&mut growth::Patches; 2],
) -> bool {
    let town = d.town;
    let b = &town.buildings[d.building as usize];
    let frame = spot.frame();
    let slide = if rule.slide > 0.0 { rng.range(-rule.slide, rule.slide) } else { 0.0 };
    let mut at = frame.point([slide, rule.up, rule.out]);
    let mut piece = spot.piece;
    if let Some(g) = &rule.growth {
        let [moss, ivy] = growth;
        let leaf = town.recipe.material(&g.leaf).expect("checked") as u16;
        let stem = g.stem.as_ref().map(|s| town.recipe.material(s).expect("checked") as u16);
        let ground = b.origin[1];
        match g.kind {
            GrowthKind::Ivy => ivy.ivy(g, leaf, stem.unwrap_or(leaf), &spot, rng, ground),
            GrowthKind::Moss if rule.at == At::Roof => moss.moss_roof(d, g, leaf, &spot, rng, ground),
            GrowthKind::Moss => {
                let (y, _) = match ground_or_water(d, site, at, b.origin[1]) {
                    Some(g) => g,
                    None => return false,
                };
                moss.moss_ground(
                    g,
                    leaf,
                    Placement { at: [at[0], y, at[2]], yaw: spot.yaw, scale: 1.0 },
                    spot.run,
                    rng,
                    ground,
                );
            }
        }
        return true;
    }
    if rule.at.on_ground() && rule.mark.is_none() {
        if !rule.floats {
            let Some((y, p)) = ground_or_water(d, site, at, b.origin[1].max(spot.at[1])) else { return false };
            at[1] = y + rule.up;
            if p != Decor::ALWAYS && town.pieces[p as usize].building == d.building {
                piece = p;
            }
        } else {
            let s = site.land.surface_at(at[0], at[2]);
            if !s.on_water() {
                return false;
            }
            at[1] = s.height + rule.up;
        }
        let p = xz(at);
        if site.ways.iter().any(|(a, c, half)| segment_distance(p, *a, *c) < *half) {
            return false;
        }
        if rule.at != At::Doorway && site.doors.iter().any(|(a, c, half)| segment_distance(p, *a, *c) < *half) {
            return false;
        }
        // Not in a piece of the town (another building, a furnishing, a wall), nor in a room of
        // the building it stands on or of its own: the yard's things stay out of doors.
        if !columns(d, at[0], at[2], at[1] + 0.1, at[1] + 1.6).is_empty() {
            return false;
        }
        // Each keeps its gap as a radius about itself: two keep apart by the mean of theirs.
        if site
            .placed
            .iter()
            .any(|(q, r)| ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt() < (r + rule.gap) * 0.5)
        {
            return false;
        }
        site.placed.push((p, rule.gap));
    }
    // Nothing of the yard in a room: a house's floor is no ground to dress (what stands at its own
    // spot stands where it was put).
    if rule.at != At::Stand && in_a_room(d, Vec3::from_array(at)) {
        return false;
    }
    let yaw = spot.yaw + if rule.turn > 0.0 { rng.range(-rule.turn, rule.turn).to_radians() } else { 0.0 };
    let scale = rng.range(rule.scale[0], rule.scale[1]);
    let place = Placement { at, yaw, scale };
    let seed = (rng.next_u64() >> 32) as u32;
    if let Some(m) = &rule.mark {
        let normal = place.dir([0.0, 0.0, 1.0]);
        let (width, height) = (if m.width > 0.0 { m.width } else { spot.run }, m.height);
        let center = [at[0] + normal[0] * 0.02, at[1] + height * 0.5, at[2] + normal[2] * 0.02];
        let color = hex_linear(&m.color).expect("checked");
        d.mark(Marked { kind: m.kind, center, normal, width, height, color, opacity: m.opacity, seed });
    }
    if !rule.kits.is_empty() {
        let total: f32 = rule.kits.values().sum();
        let mut pick = rng.range(0.0, total);
        let kit = rule
            .kits
            .iter()
            .find(|(_, w)| {
                pick -= **w;
                pick <= 0.0
            })
            .map_or_else(|| rule.kits.keys().next_back().expect("some"), |(k, _)| k);
        d.place(kit, place, piece);
    }
    for part in &rule.cluster {
        let p = Placement { at: place.point(part.at), yaw: yaw + part.yaw.to_radians(), scale: scale * part.scale };
        let p = if rule.at.on_ground() && !rule.floats {
            match ground_or_water(d, site, p.at, p.at[1]) {
                Some((y, _)) => Placement { at: [p.at[0], y + part.at[1] * scale, p.at[2]], ..p },
                None => continue,
            }
        } else {
            p
        };
        if in_a_room(d, Vec3::from_array(p.at)) {
            continue;
        }
        d.place(&part.kit, p, piece);
    }
    for e in &rule.emit {
        d.emit(Emitter { effect: e.effect.clone(), at: place.point(e.at), size: e.size * scale, seed, piece });
    }
    if let Some(l) = &rule.light {
        d.light(Lit { at: place.point(l.at), size: l.size * scale, flame: l.flame });
    }
    if rule.mark.is_none() {
        d.prop(Prop { rule: index, at });
    }
    true
}

/// The ground at `at` for something standing about `near` high: its height and the piece it
/// stands on; none over water.
fn ground_or_water(d: &Dresser, site: &Site, at: [f32; 3], near: f32) -> Option<(f32, u32)> {
    ground(d, site.land, at[0], at[2], near).ok()
}

impl<'t> Dresser<'t> {
    /// Place kit `kit` (a key under the game's kits) at `place` in the world, soft, part of
    /// `piece` (an index into the town's pieces, [`Decor::ALWAYS`] for none).
    fn place(&mut self, kit: &str, place: Placement, piece: u32) {
        self.out.kits.push(KitUse { kit: Arc::from(kit), place, slots: Vec::new(), piece, soft: true });
    }

    fn emit(&mut self, e: Emitter) {
        self.out.emitters.push(e);
    }

    fn light(&mut self, lit: Lit) {
        self.out.lights.push(lit);
    }

    fn mark(&mut self, m: Marked) {
        self.out.marks.push(m);
    }

    fn prop(&mut self, p: Prop) {
        self.out.props.push(p);
    }
}
