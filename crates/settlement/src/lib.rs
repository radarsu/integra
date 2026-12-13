//! # integra-settlement
//!
//! Settlements as data. A **recipe** (JSON) describes a town: its core, kinds of road, how its
//! streets grow, its districts, the archetypes of its buildings, what it gathers where, its
//! landmarks, the small things about its streets and what all of it is made of. Planning it on a
//! generated [`Land`] with a seed gives a town that makes sense of the ground it stands on; or a
//! recipe places its town by hand (a level designer's hamlet), every building, road and small
//! thing where it says, and the planner only builds them:
//!
//! ```text
//! Land ─► core (square plaza, its frame held) ─► spots held ─► routes ─► edge ─► exits ─► gates ─► resources ─► landmark sites ─► rings ─► grid ─► streets grow ─► loops ─┐
//!                                                                                      (roads graded into the land and painted as they are built) │
//!      ┌──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
//!      └► views ─► centrality ─► landmarks (on roads, sites, spots, gates), the plaza's frame ─► wall ─► lots (district, frontage, archetype, foundation) ─► buildings
//!         ─► enclosure runs ─► furnishings (spots first) ─► life ─► resources after the town
//! ```
//!
//! - **A structure first** ([`structure`], the recipe's `structure`). The town's edge is a closed
//!   line round its core, chosen whole (the cheapest closed path over rays out from the core): near
//!   where the recipe would rather have it, along the contours, turning gently, and onto the land's
//!   own edges (water, steep ground), which close the town where they come near. A wall stands
//!   along the rest, keeping a band no lot stands on and no road crosses but through a gate; every
//!   road out crosses it once, straight along an axis, where a gate stands across it, a paved court
//!   inside. Ring streets join the roads in round the core; inside it the streets may run square to
//!   the axes the buildings stand on, jogging at right angles (kagi-no-te), and a grid of streets a
//!   block apart lays out its blocks ([`structure`]). The plaza is a square forecourt, the core's
//!   landmark at its head, buildings framing its sides ([`Plaza`]). Districts, growth passes and resources
//!   may keep to one `side` of it, and a resource may be sought nearest a gate (`anchor`); a
//!   resource may keep `open` ground all round its yard (an arena) or be sited where the town sees
//!   it and it sees the town (`overlook`).
//! - **Roads follow the ground.** Every road is the cheapest way over the land for its kind: a
//!   grade it may not exceed (stairs above it, where the kind allows), extra cost for climbing,
//!   bridges over water at a price, and a discount along roads already built, so routes merge
//!   into trunks. Main roads leave the map through its lowest passes; streets reach the
//!   resources (timber at the forest's edge, stone under the cliffs, fish at the shore nearest
//!   the core, fields on flat, moist meadow), the landmarks on the heights, and every part of
//!   the town, nearest first; dead ends are joined to nearby roads, so streets make blocks.
//!   Each road is smoothed, given a profile within its grade and graded into the ground.
//! - **What matters keeps apart.** A resource or a landmark sited before the streets (at the
//!   core, on a hilltop, a lookout) may keep `clear` metres of open ground from every other
//!   landmark and yard ([`planner::Planner::clear_of_sites`]; the larger of two clearances
//!   counts), so a town's important places are never sited side by side: a site that would crowd
//!   one is passed over for the next.
//! - **Plots kept for later.** A resource with `grade` is a yard levelled to the mean ground under
//!   it before its road is laid, on open, dry ground no road or building crosses, and kept clear
//!   of trees and rocks to its edge: where a game raises a building of its own later. One with
//!   `after_town` is planned last ([`network::after_town`]), once everything else stands: on
//!   ground nothing of the finished town claims or stands on (walls and furnishings included) as
//!   far as its levelling reaches, joined by a lane of its own laid over such ground (bridging
//!   water where its kind may) to the first road it meets, nearest the core within its
//!   `distance` and farther out where none is. It draws on no random stream and touches nothing
//!   placed before it, so such plots never reshape the town around them.
//! - **Districts by centrality and terrain.** How far a lot is from the core along the roads,
//!   which road it fronts, its slope, the shore, its height and the resources near it name its
//!   district (the first that matches), and the district what is built and how densely; floors
//!   rise towards the core.
//! - **Frontage and enclosure.** A district's `frontage` stands its buildings detached, in a
//!   continuous row (party walls between them) or as courtyard blocks, and its `enclosure`
//!   closes its open frontage with a wall, fence or hedge ([`enclosure`]); a `pier` road kind is
//!   fronted over the water, and a road kind's `paving` is laid by its presentation.
//! - **Composed for the eye.** The recipe's `composition` keeps the core landmark's views open,
//!   bends long straight streets, lets each road in find its own way and records each lot's
//!   wealth tier ([`compose`]).
//! - **Foundations from the ground.** A footprint on nearly level ground is levelled into a pad;
//!   on a moderate slope it is cut into a terrace with retaining walls. Both have foundations
//!   rising at least 15 cm above the graded terrain so stone and land never share a top face.
//!   On a steep slope it stands on a deck of stilts; over shallow water on piles.
//!   So buildings climb the mountainside and stand out over the lakes.
//! - **Or placed by hand.** A route ([`recipe::Route`]) is a road laid through the points it
//!   gives, in order, before any road the town grows: smoothed, profiled, bridged, graded and
//!   painted like any other, and the roads grown after it join it. A landmark `"at": "spot"`
//!   ([`recipe::Place::Spot`]) builds one building at each of its `spots` ([`recipe::Spot`]):
//!   at its centre, facing its quarter turn, its size or its archetype's largest, fitted to the
//!   ground where its foundations fit and on a levelled pad where they do not, or with its floor
//!   at exactly the spot's `floor` (on a game's own ground over the land: nothing graded or
//!   painted, its plinth from the lowest land under it). A furnishing's `spots` say where its
//!   item stands (on their floor or the land, whatever stands about it) and which way it faces;
//!   the style builds it there. What is placed by hand holds its ground from the start, so
//!   whatever the town grows round it keeps off it. A recipe placing everything by hand needs no exits, growth, districts or
//!   resources.
//! - **Buildings are built by a style.** Where a building stands, its footprint, foundation,
//!   floor level and floors are planned here; what it is built as is the town's [`Style`]'s
//!   (a game's, given to [`Settlement::plan`]): from an archetype's form, size ranges, floors,
//!   roof, materials and chances of a tank, a balcony, an awning and a sign it makes **pieces**
//!   (convex hulls of a material, each resting on others: what a game collides with, draws and
//!   breaks, the same solid for all three), with the [`forms`] this crate gives it: a builder,
//!   solids, foundations, stairs.
//! - **Long runs stand in bays.** A style builds what runs long between supports (a corridor's
//!   roof, its beams from post to post, its back wall) as a run of bays, each a piece on its own
//!   supports and joined to the one before it ([`Piece::joined`]; a roof's through
//!   [`forms::roof::Rests`]): a blow breaks the bays it reaches and the rest of the run stands.
//!   Drawn, the bays of a run standing side by side are one solid in one variation, as the piece
//!   they were cut from ([`draw`]), so a run whole costs and looks what it did as one piece.
//! - **Rules first, looks apart.** Planning makes only what the rules read: pieces, storeys,
//!   doors, stairs, windows, anchors. Everything only drawn (framing, a window's screens, steps,
//!   rails' bars, rafters, furniture's detail, curtains, crops) is **decor** a building is
//!   **dressed** with ([`dress`]: [`Settlement::dress`], [`Style::dress`]): only clients and
//!   tools dress, building by building as they draw, from the [`Hook`]s its style left while it
//!   built it, with any float math. Decor is never more than [`PROUD`] out of its building's
//!   pieces, soft things excepted (crops, curtains, bedding), and never changes a piece or the
//!   town's [`Settlement::fingerprint`].
//! - **Buildings are walked through.** Every storey is a room with a floor ([`Storey`]); a
//!   doorway is an open hole through a wall ([`Door`]); every storey above is reached by a stair
//!   ([`Stair`]) through a stairwell in the floor over it, and every window is recorded
//!   ([`Window`]). A style furnishes rooms keeping clear of doorways, stairs and windows, and
//!   places the recipe's furnishings ([`recipe::Furnish`]: at their spots, along roads, at
//!   resource sites, before lots).
//! - **A preview style.** [`Blocks`] builds every archetype as a plain block of its size and
//!   floors: what tools show a town's plan with when they have no game's style.
//!
//! Nothing here knows what a town is for. A game names its districts, archetypes and materials
//! in its recipes, builds them in its own style, says what a material is to it (`"as"`: how
//! much a piece takes, whether it burns) and decides what touching a building does.
//!
//! # Deterministic
//!
//! Players collide with the town, so planning follows the simulation's math like terrain does
//! ([`integra_terrain::num`]): basic float operations, `sqrt` and `floor` only, `min`/`max` as
//! comparisons, every stage and building drawing from its own seeded stream, path searches
//! ordered totally (cost, then node), no hash-map iteration, no threads. The server and every
//! browser plan the same town bit for bit ([`Settlement::fingerprint`] is what a check compares).
//! Dressing is not planning: it may use any float math, and what it draws at random is seeded
//! by each building's stable key, so every client still draws the same village.
//! A town is referenced, not sent: a game keeps what it was planned from and regenerates it; or one
//! process hands another the town it planned, all but its recipe and its hooks ([`Bare`]), a town
//! the other can read but never dress ([`Settlement::dressable`]).
//!
//! # Recipe format
//!
//! Metres, Y up, the land's frame. Unknown fields are errors; every object may carry a
//! `"note"`. Colours are `"#rrggbb"` (sRGB). See [`recipe`] for every field. Forms, interiors,
//! items and fittings are in the style's words (here those of a style that knows a `"tower"`
//! form, a `"lamppost"` item and a `"glass"` fitting).
//!
//! ```json
//! {
//!   "name": "Hill Town",
//!   "core": { "plaza": 16, "keep": 26 },
//!   "extent": 170,
//!   "roads": [
//!     { "name": "main", "width": 6, "max_grade": 0.14, "grade_cost": 6, "bridge_cost": 6, "deck": "plank", "rail": "timber" },
//!     { "name": "lane", "width": 3, "max_grade": 0.25, "stairs": 0.9, "bridge_cost": 4, "deck": "plank" }
//!   ],
//!   "exits": { "count": 2, "road": "main", "separation": 120 },
//!   "growth": [ { "road": "lane", "spacing": 30, "reach": [0, 150] } ],
//!   "loops": { "road": "lane", "reach": 28 },
//!   "paint": { "road": "road", "plaza": "plaza", "yard": "yard" },
//!   "districts": [
//!     { "name": "market", "distance": [0, 90], "roads": ["main"], "archetypes": { "shop": 1 }, "rise": 0.7 },
//!     { "name": "homes", "archetypes": { "house": 1 }, "fill": 0.8 }
//!   ],
//!   "archetypes": [
//!     { "name": "house", "width": [10, 12], "depth": [10, 12], "floors": [1, 2], "floor_height": 4.6, "roof": "gable",
//!       "materials": { "wall": "plaster", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone" } },
//!     { "name": "tower", "form": "tower", "width": [8, 8], "depth": [8, 8], "floors": [4, 4], "purpose": "civic",
//!       "materials": { "wall": "stone", "frame": "timber", "roof": "tiles", "floor": "plank", "base": "stone" } }
//!   ],
//!   "resources": [ { "name": "timber", "zones": ["forest"], "edge": 6, "distance": [50, 160], "count": 2, "road": "lane" } ],
//!   "landmarks": [ { "name": "clock", "archetype": "tower", "at": "core" } ],
//!   "furnish": [ { "name": "lamps", "item": "lamppost", "along": ["main"], "every": 14, "material": "timber", "accent": "lamp" } ],
//!   "fittings": { "glass": "glass" },
//!   "materials": { "plaster": { "color": "#e6dcc8" }, "timber": { "color": "#5a3b25", "pattern": "planks", "scale": 0.2 },
//!                  "glass": { "color": "#cfe0e6", "pattern": "lattice", "scale": 0.3, "emissive": 0.12,
//!                             "weathering": { "growth": 0, "streaks": 0 } } },
//!   "weathering": { "wear": 0.35, "edges": 0.4, "variation": 0.5, "foot": 0.5, "growth": 0.4, "streaks": 0.4,
//!                   "sun": [0.5, 0.4], "moss": "#3e5a24" }
//! }
//! ```
//!
//! `weathering` is how the town's materials have aged where it stands (integra-surface
//! `Weathering`: each building and piece its own shade and age, worn arrises, dirt and damp at the
//! foot, moss and lichen or sun bleaching and drifted sand, streaks under top edges, soot over
//! windows); a material's own `weathering` says where it ages otherwise. Drawing only.
//!
//! A hamlet placed by hand (the materials and fittings as above):
//!
//! ```json
//! {
//!   "name": "Hamlet", "core": { "plaza": 5, "keep": 5 }, "extent": 60,
//!   "roads": [ { "name": "lane", "width": 3, "max_grade": 0.25, "stairs": 0.9, "bridge_cost": 4, "deck": "plank" } ],
//!   "routes": [ { "name": "the way in", "road": "lane", "through": [[-40, 10], [0, 10], [10, 30]] } ],
//!   "archetypes": [
//!     { "name": "house", "width": [10, 12], "depth": [10, 12], "floor_height": 4.6, "materials": { "...": "..." } },
//!     { "name": "tower", "form": "tower", "width": [8, 8], "depth": [8, 8], "floors": [4, 4], "purpose": "civic", "materials": { "...": "..." } }
//!   ],
//!   "landmarks": [
//!     { "name": "homes", "archetype": "house", "at": "spot", "spots": [ { "at": [-20, 22], "facing": 2 }, { "at": [22, -20], "facing": 1, "size": [10, 10] } ] },
//!     { "name": "lookout", "archetype": "tower", "at": "spot", "spots": [ { "at": [26, 26], "facing": 3, "floor": 3.25 } ] }
//!   ],
//!   "furnish": [ { "name": "lamps", "item": "lamppost", "material": "timber", "accent": "lamp", "spots": [ { "at": [-5, 12.5], "facing": 1 } ] } ]
//! }
//! ```
//!
//! **Patching** ([`Recipe::patched`]): a JSON merge patch, arrays of named objects merged by
//! `name`, as terrain recipes are.
//!
//! **What a game changes of a town** is laid over its plan, copy on write ([`standing`]: [`Edits`]
//! and the town as it stands, [`Standing`]); a building it changed is a destructible structure
//! ([`Settlement::blueprint`]). **A showroom** ([`showroom`]) builds every archetype of a recipe
//! alone on flat ground, measured and drawn as floor plans.

#![forbid(unsafe_code)]

pub mod compose;
pub mod draw;
pub mod dress;
pub mod dressing;
pub mod enclosure;
pub mod forms;
pub mod index;
pub mod lots;
pub mod network;
pub mod planner;
pub mod preview;
pub mod prune;
pub mod recipe;
pub mod showroom;
pub mod standing;
pub mod structure;
pub mod style;

use std::ops::Range;

use integra_kernel::math::{Aabb, Vec3};
use integra_math::hash::Fnv64;
pub use integra_spatial::{Hull, Plane};
use integra_terrain::{Clearing, Grid, Land};
use serde::{Deserialize, Serialize};

pub use dress::{Detail, Dress, Dressed, Dresser, Hook, KitUse, Lods, Mesh, Placement};
pub use index::Index;
pub use recipe::{Foundation, Purpose, Recipe};
pub use showroom::Showroom;
pub use standing::{Edit, Edits, Standing};
pub use style::{Blocks, FormTraits, Style};

/// A planned town.
#[derive(Clone, Debug, PartialEq)]
pub struct Settlement {
    pub recipe: Recipe,
    pub seed: u64,
    /// The plaza's centre, on its levelled ground.
    pub core: [f32; 3],
    /// The plaza round it ([`Plaza`]).
    pub plaza: Plaza,
    /// The town's edge and its gates, if its recipe has a structure ([`structure`]).
    pub boundary: Option<Boundary>,
    /// Where roads leave the map.
    pub exits: Vec<[f32; 3]>,
    pub resources: Vec<Site>,
    pub roads: Vec<Road>,
    pub lots: Vec<Lot>,
    pub buildings: Vec<Building>,
    /// Every building's pieces, building after building.
    pub pieces: Vec<Piece>,
    /// Every building's presentation hooks, building after building: what dressing it draws
    /// ([`dress`]).
    pub hooks: Vec<Hook>,
    /// Every window, building after building: where a body may pass through a wall
    /// ([`Window`]). A building's are [`Building::windows()`].
    pub windows: Vec<Window>,
    /// Every room a body can stand in, building after building, lowest first in each. A
    /// building's are [`Building::storeys()`].
    pub storeys: Vec<Storey>,
    /// Every doorway, building after building ([`Building::doors()`]).
    pub doors: Vec<Door>,
    /// Every stair between storeys, building after building ([`Building::stairs()`]).
    pub stairs: Vec<Stair>,
    pub anchors: Vec<Anchor>,
    /// Samples of the land (its frame) built over or kept open: roads, footprints, gardens,
    /// protected views. What a game keeps props out of ([`Land::scatter_avoiding`]).
    pub built: Grid<bool>,
    pub index: Index,
    /// Every held form ([`Held`]): `(the building it is a form of, its form, itself)`, sorted.
    pub later: Vec<(u32, Form, u32)>,
    /// Every building's `(stable key, index)`, sorted: what [`Settlement::building_by_stable`]
    /// searches.
    by_stable: Vec<(u64, u32)>,
}

/// Every building's `(stable key, index)`, sorted.
fn by_stable(buildings: &[Building]) -> Vec<(u64, u32)> {
    let mut keys: Vec<(u64, u32)> = buildings.iter().enumerate().map(|(i, b)| (b.stable, i as u32)).collect();
    keys.sort_unstable();
    keys
}

/// A planned town as one process hands it to another ([`Settlement::bare`]): all of it but its
/// recipe, which the other has (it planned from it, or is to), and its hooks, closures nothing
/// carries. Plain data, carried bit for bit by any serde format. A town put back together from it
/// ([`Bare::with_recipe`]) is the one planned for every rule and drawing that reads its pieces,
/// and cannot be dressed ([`Settlement::dressable`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bare {
    pub seed: u64,
    pub core: [f32; 3],
    pub plaza: Plaza,
    pub boundary: Option<Boundary>,
    pub exits: Vec<[f32; 3]>,
    pub resources: Vec<Site>,
    pub roads: Vec<Road>,
    pub lots: Vec<Lot>,
    pub buildings: Vec<Building>,
    pub pieces: Vec<Piece>,
    pub windows: Vec<Window>,
    pub storeys: Vec<Storey>,
    pub doors: Vec<Door>,
    pub stairs: Vec<Stair>,
    pub anchors: Vec<Anchor>,
    pub built: Grid<bool>,
    pub index: Index,
    pub later: Vec<(u32, Form, u32)>,
}

impl Bare {
    /// The town again, planned from `recipe` (the recipe it was planned from), without hooks.
    pub fn with_recipe(self, recipe: Recipe) -> Settlement {
        let Bare {
            seed,
            core,
            plaza,
            boundary,
            exits,
            resources,
            roads,
            lots,
            buildings,
            pieces,
            windows,
            storeys,
            doors,
            stairs,
            anchors,
            built,
            index,
            later,
        } = self;
        Settlement {
            recipe,
            seed,
            core,
            plaza,
            boundary,
            exits,
            resources,
            roads,
            lots,
            by_stable: by_stable(&buildings),
            buildings,
            pieces,
            hooks: Vec::new(),
            windows,
            storeys,
            doors,
            stairs,
            anchors,
            built,
            index,
            later,
        }
    }
}

/// The town's plaza ([`recipe::Core`]): a square of levelled, paved ground round its core, its
/// sides along the axes, the core's landmark at its `head` facing it, and the ways out of it
/// through the middle of its other sides ([`Plaza::mouths`]). What a style placing things round
/// it asks ([`Settlement::plaza`], [`planner::Planner::plaza`]): its square, whether a point is on
/// it, and points evenly round its edge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plaza {
    /// Its middle, `[x, z]` (the town's core).
    pub centre: [f32; 2],
    /// Half its side, metres ([`recipe::Core::plaza`]).
    pub half: f32,
    /// The side the core's landmark stands at, facing the plaza (the way out from the middle,
    /// quarter turns as [`forms::forward`]: 0 +Z, 1 +X, 2 -Z, 3 -X), if one stands there.
    pub head: Option<u8>,
    /// How wide each mouth is ([`recipe::Core::mouth`]; none: roads leave it anywhere).
    pub mouth: Option<f32>,
}

impl Plaza {
    /// Its square, world `[min x, min z, max x, max z]`.
    pub fn rect(&self) -> [f32; 4] {
        let ([x, z], h) = (self.centre, self.half);
        [x - h, z - h, x + h, z + h]
    }

    /// Whether a world point `(x, z)` is on it.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let [x0, z0, x1, z1] = self.rect();
        x >= x0 && x <= x1 && z >= z0 && z <= z1
    }

    /// The point `t` of the way round its edge (0..1, wrapping: from the middle of its +X side,
    /// towards +Z), `inset` metres in from it, `[x, z]`: what things set evenly round it stand on.
    pub fn edge_at(&self, t: f32, inset: f32) -> [f32; 2] {
        let h = self.half - inset;
        let [ux, uz] = compose::square(t);
        [self.centre[0] + ux * h, self.centre[1] + uz * h]
    }

    /// The sides a road leaves it by (quarter turns as [`Plaza::head`]): every side but its
    /// head's.
    pub fn mouths(&self) -> impl Iterator<Item = u8> + use<> {
        let head = self.head;
        (0..4u8).filter(move |&s| Some(s) != head)
    }
}

/// The town's edge ([`structure`]): a closed line round its core the town is planned within and
/// around, closed by its wall or by the land itself (water, steep ground), and the gates where its
/// roads cross it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Boundary {
    /// Its line, closed (the last point runs on to the first), a couple of metres between points.
    pub points: Vec<[f32; 2]>,
    /// Per point: whether the land closes the town along the stretch from it to the next (water,
    /// ground too steep to walk up), where no wall is built.
    pub natural: Vec<bool>,
    /// Per point: whether the town's wall stands along the stretch from it to the next: where
    /// the land does not close the town and the wall closes something built
    /// ([`recipe::Structure::reach`]). Where neither, the edge is open: still kept (no lot, no road
    /// but through a gate), unwalled.
    pub walled: Vec<bool>,
    /// Where roads cross it, in the order the roads were laid.
    pub gates: Vec<Gate>,
}

/// Where a road crosses the town's edge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    /// The road (an index into the town's roads).
    pub road: u32,
    /// Where its centre line crosses the edge, `[x, y, z]`.
    pub at: [f32; 3],
    /// The way out of the town along it there (horizontal, unit `[x, z]`).
    pub out: [f32; 2],
}

impl Boundary {
    /// Whether a world point `(x, z)` lies inside the line (crossings counted along +x).
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let n = self.points.len();
        let mut inside = false;
        for k in 0..n {
            let (a, b) = (self.points[k], self.points[(k + 1) % n]);
            if (a[1] > z) != (b[1] > z) {
                let t = (z - a[1]) / (b[1] - a[1]);
                if x < a[0] + t * (b[0] - a[0]) {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// Its length, metres.
    pub fn length(&self) -> f32 {
        let n = self.points.len();
        (0..n).map(|k| integra_math::plane::distance(self.points[k], self.points[(k + 1) % n])).sum()
    }

    /// How much of its length the land closes (rather than a wall), 0..1.
    pub fn natural_share(&self) -> f32 {
        let n = self.points.len();
        let total = self.length();
        if total <= 0.0 {
            return 0.0;
        }
        let natural: f32 = (0..n)
            .filter(|&k| self.natural[k])
            .map(|k| integra_math::plane::distance(self.points[k], self.points[(k + 1) % n]))
            .sum();
        natural / total
    }
}

/// A resource site: where something is gathered.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    /// Index into the recipe's resources.
    pub resource: u16,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub radius: f32,
}

/// One road: a centre line of points about a metre apart, `y` its surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Road {
    /// Index into the recipe's road kinds.
    pub kind: u16,
    pub points: Vec<[f32; 3]>,
    /// What each stretch between two points is (one fewer than points).
    pub ways: Vec<Way>,
    pub width: f32,
}

/// What a stretch of road is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Way {
    Ground,
    Stairs,
    Bridge,
}

impl Road {
    /// The points the frontage from `a` to `b` stands along, first and last: each end's nearest
    /// point, sought among those near the point nearest its middle, so a stretch of the road
    /// bending back past it is never taken for it.
    pub fn along(&self, a: [f32; 2], b: [f32; 2]) -> (usize, usize) {
        let d = |q: [f32; 3], at: [f32; 2]| (q[0] - at[0]).powi(2) + (q[2] - at[1]).powi(2);
        let nearest = |at: [f32; 2], ks: std::ops::RangeInclusive<usize>| {
            ks.min_by(|&i, &j| d(self.points[i], at).total_cmp(&d(self.points[j], at))).expect("a road has points")
        };
        let last = self.points.len() - 1;
        let k = nearest([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5], 0..=last);
        // As far either way as the frontage is long, and a little more.
        let reach = integra_math::plane::distance(a, b) * 0.5 + 4.0;
        let (mut lo, mut hi, mut s) = (k, k, 0.0f32);
        while lo > 0 && s <= reach {
            s += horizontal_distance(self.points[lo - 1], self.points[lo]);
            lo -= 1;
        }
        s = 0.0;
        while hi < last && s <= reach {
            s += horizontal_distance(self.points[hi], self.points[hi + 1]);
            hi += 1;
        }
        let (ka, kb) = (nearest(a, lo..=hi), nearest(b, lo..=hi));
        (ka.min(kb), ka.max(kb))
    }

    /// Length along the centre line, metres.
    pub fn length(&self) -> f32 {
        self.points.windows(2).map(|w| horizontal_distance(w[0], w[1])).sum()
    }

    /// Length of each kind of way, metres: `[ground, stairs, bridge]`.
    pub fn lengths(&self) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for (w, way) in self.points.windows(2).zip(&self.ways) {
            out[*way as usize] += horizontal_distance(w[0], w[1]);
        }
        out
    }
}

/// A plot of land a building stands on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    /// World `[min x, min z, max x, max z]` of the footprint.
    pub footprint: [f32; 4],
    /// Quarter turns about +Y of the building's front (0 +Z, 1 +X, 2 -Z, 3 -X).
    pub facing: u8,
    /// Index into the recipe's districts (`u8::MAX`: none: a landmark or a resource's).
    pub district: u8,
    pub foundation: Foundation,
    /// Floor level, and the lowest ground under the footprint.
    pub floor: f32,
    pub base: f32,
    /// The road it fronts (`u32::MAX`: none).
    pub road: u32,
    /// Its building.
    pub building: u32,
    /// How well-off it is, from the core outward: 0 the richest, up to the number of
    /// [`crate::recipe::Composition::wealth`] bounds (what a style or a material choice may read).
    pub wealth: u8,
    /// The ground kept behind it for its garden, world `[min x, min z, max x, max z]`, if its
    /// archetype keeps one ([`crate::recipe::Garden`]): claimed with it, levelled with its floor on
    /// solid ground, nothing else standing there.
    pub garden: Option<[f32; 4]>,
    /// The ground kept before its front door, world `[min x, min z, max x, max z]`, if its
    /// archetype keeps one ([`crate::recipe::Front`]): claimed with it, nothing else standing
    /// there; graded from its ground at the building to the street (or a deck at its floor over
    /// water), its door walked to across it from the street.
    pub front: Option<[f32; 4]>,
}

impl Lot {
    /// Its frontage: the two ends of the edge it shows its street (its front yard's outer edge,
    /// else its footprint's front), world `[x, z]`.
    pub fn frontage(&self) -> [[f32; 2]; 2] {
        let [x0, z0, x1, z1] = self.front.unwrap_or(self.footprint);
        // The front faces (0 +Z, 1 +X, 2 -Z, 3 -X).
        match self.facing & 3 {
            0 => [[x0, z1], [x1, z1]],
            1 => [[x1, z0], [x1, z1]],
            2 => [[x0, z0], [x1, z0]],
            _ => [[x0, z0], [x0, z1]],
        }
    }

    /// Its garden's ground at `share` of its depth (a size of its archetype's
    /// [`crate::recipe::Garden::sizes`]): the part nearest the building.
    pub fn garden_at(&self, share: f32) -> Option<[f32; 4]> {
        let [x0, z0, x1, z1] = self.garden?;
        let (w, d) = ((x1 - x0) * share, (z1 - z0) * share);
        // The building's back faces the way opposite its front (0 +Z, 1 +X, 2 -Z, 3 -X).
        Some(match self.facing & 3 {
            0 => [x0, z1 - d, x1, z1],
            1 => [x1 - w, z0, x1, z1],
            2 => [x0, z0, x1, z0 + d],
            _ => [x0, z0, x0 + w, z1],
        })
    }
}

/// A held form: a building the town plans for a game to stand later, in place of the building it
/// is a form of or beside it ([`Building::held`]). Planned with the rest (deterministic like it,
/// its pieces, rooms, doors, stairs and windows in the town's lists), it stands only where the
/// game says it does: until then it is as if it were not there. What asks the plan without
/// asking the game (planning itself, dressing, a preview) leaves it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// The building (an index into the town's buildings) it is a form of.
    pub of: u32,
    pub form: Form,
}

/// What a held form is to the building it is a form of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Form {
    /// The building raised by its archetype's [`crate::recipe::Raise`]: the same plot, as it was
    /// built, with more storeys and its roof on the last; it stands instead of the building.
    Raised,
    /// Its garden at size `n` (an index into its archetype's [`crate::recipe::Garden::sizes`]):
    /// stands beside the building, behind it.
    Garden(u8),
}

impl Form {
    /// A number of its own (for a held form's stable key).
    pub fn code(self) -> u8 {
        match self {
            Form::Raised => 1,
            Form::Garden(n) => 2 + n,
        }
    }
}

/// What a building is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    /// An archetype's (index into the recipe's archetypes).
    Archetype(u16),
    /// A road's bridge (index into the roads).
    Bridge(u32),
    /// A furnishing (index into the recipe's furnishings).
    Item(u16),
    /// A run of wall, fence or hedge closing open frontage along a road (index into the roads):
    /// [`crate::recipe::Enclosure`].
    Enclosure(u32),
    /// A garden behind a building of an archetype (index into the recipe's archetypes) that keeps
    /// one ([`crate::recipe::Garden`]): always a held form ([`Form::Garden`]).
    Garden(u16),
    /// The town's wall along its edge (the `n`th run of it, between the land's own edges and its
    /// gates): [`crate::recipe::Structure::wall`].
    Wall(u32),
}

/// One building (or bridge, or furnishing): its pieces and its presentation's hooks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Building {
    pub what: What,
    /// The lot it stands on (`u32::MAX`: none).
    pub lot: u32,
    /// Floor-level centre of its footprint, and which way it faces.
    pub origin: [f32; 3],
    pub facing: u8,
    pub floors: u8,
    pub purpose: Purpose,
    /// Its pieces' box (a point at its origin when it has none: a field of crops).
    pub bounds: Aabb,
    pub pieces: Range<u32>,
    /// Its hooks (a range of [`Settlement::hooks`]).
    pub hooks: Range<u32>,
    /// Its rooms (a range of [`Settlement::storeys`]).
    pub storeys: Range<u32>,
    /// Its doorways (a range of [`Settlement::doors`]).
    pub doors: Range<u32>,
    /// Its stairs (a range of [`Settlement::stairs`]).
    pub stairs: Range<u32>,
    /// Its windows (a range of [`Settlement::windows`]).
    pub windows: Range<u32>,
    /// What an archetype's building was built on (none for a bridge or a furnishing): what
    /// dressing it reads besides its pieces.
    pub plot: Option<forms::Plot>,
    /// A key that survives replanning as long as the building stands where it did, as what it
    /// was: its kind and position, hashed (for a game's edits to it); a held form's, the key of
    /// the building it is a form of and its form, hashed.
    pub stable: u64,
    /// What it is, if it is a held form (see [`Held`]): one a game stands, or not.
    pub held: Option<Held>,
}

/// The part of `list` a building's `range` of it is.
fn part<'a, T>(list: &'a [T], range: &Range<u32>) -> &'a [T] {
    &list[range.start as usize..range.end as usize]
}

impl Building {
    pub fn pieces<'a>(&self, town: &'a Settlement) -> &'a [Piece] {
        part(&town.pieces, &self.pieces)
    }

    pub fn hooks<'a>(&self, town: &'a Settlement) -> &'a [Hook] {
        part(&town.hooks, &self.hooks)
    }

    /// Its rooms (their indices in the town are its `storeys` range).
    pub fn storeys<'a>(&self, town: &'a Settlement) -> &'a [Storey] {
        part(&town.storeys, &self.storeys)
    }

    pub fn doors<'a>(&self, town: &'a Settlement) -> &'a [Door] {
        part(&town.doors, &self.doors)
    }

    pub fn stairs<'a>(&self, town: &'a Settlement) -> &'a [Stair] {
        part(&town.stairs, &self.stairs)
    }

    pub fn windows<'a>(&self, town: &'a Settlement) -> &'a [Window] {
        part(&town.windows, &self.windows)
    }
}

/// A solid of one material: what is collided with, what is drawn, and what breaks. Its hull is
/// both: the renderer draws its faces ([`draw`]), collision meets the same planes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub hull: Hull,
    /// Index into the recipe's materials (in name order).
    pub material: u16,
    /// The material its upright faces are drawn in where they are not its own (a gable's end
    /// walls under its roof's tiles); its own otherwise.
    pub trim: u16,
    /// Drawn as part of something round about this point `(x, z)` (a drum's wall, a cone's
    /// roof): its upright faces' normals turn about it, so many sectors shade as one round
    /// surface. Drawing only.
    pub round: Option<[f32; 2]>,
    pub building: u32,
    /// Pieces of the same building (indices within it) it rests on: it falls when all are gone.
    /// Empty: it stands on the ground.
    pub rests_on: Vec<u16>,
    pub role: Role,
    /// Drawn by its decor, not by its faces: only for lattices (a railing, a fence, bracing,
    /// a stack of rings), whose decor stays within it and shows it is there.
    pub hidden: bool,
    /// The next bay of a run: the same solid as the piece before it (its building's previous
    /// one), cut across where they meet (a corridor's roof between each two posts, the beam
    /// from post to post), so a blow breaks the bays it reaches and the rest of the run stands.
    /// Drawn as one with the bays beside it while they stand, in one variation (the run's first
    /// piece's: [`draw::Variation`]): whole, a run looks as the one piece it was. Drawing only.
    pub joined: bool,
}

impl Piece {
    /// Its box.
    pub fn bounds(&self) -> Aabb {
        self.hull.bounds
    }
}

/// A window: an opening in a wall a body can pass through when it opens it (`piece` is the wall
/// it is in, which is solid to everything else, and to wall-walking). Rules data, like pieces.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// The wall piece it is in (an index into the town's pieces).
    pub piece: u32,
    /// The opening through the wall: its width and height in the wall's face, the wall's
    /// thickness through.
    pub opening: Aabb,
    /// The way the wall's outside faces (horizontal, unit).
    pub out: Vec3,
}

/// A room of a building: a storey's floor and the space over it, inside its walls.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Storey {
    pub building: u32,
    /// The height of what is walked on.
    pub floor: f32,
    /// The room's box: inside its walls (a round room's square round its circle), from its
    /// floor to its ceiling.
    pub room: Aabb,
    /// The floor its style kept clear of furnishings for what whoever lives there brings and
    /// gathers (a box of the room, from its floor to its ceiling), if any
    /// ([`forms::Builder::keep_open`]).
    pub open: Option<Aabb>,
}

/// A doorway: an open hole through a building's walls into a storey, at least
/// [`DOORWAY_WIDTH`] wide and [`DOORWAY_HEIGHT`] tall, nothing solid and nothing drawn in it:
/// the room is seen through it. Round it, whatever its style frames it with (soft decor, such
/// as a curtain, may hang in it above a body's head). The camera and the furnishings rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Door {
    pub building: u32,
    /// The storey it opens into (an index into the town's storeys).
    pub storey: u32,
    /// The hole: its width and height in the wall's face, the wall's thickness through; its
    /// bottom is the storey's floor.
    pub opening: Aabb,
    /// The way out (horizontal, unit).
    pub out: Vec3,
}

/// The least a [`Door`]'s opening is across (along its wall) and from its floor up, metres.
pub const DOORWAY_WIDTH: f32 = 2.0;
pub const DOORWAY_HEIGHT: f32 = 3.0;

impl Door {
    /// Its opening's width along its wall and its height.
    pub fn size(&self) -> (f32, f32) {
        let s = self.opening.max - self.opening.min;
        (s.x * self.out.z.abs() + s.z * self.out.x.abs(), s.y)
    }
}

/// A stair from one storey up to the next: a straight flight along a wall, colliding as a ramp
/// through its steps' nosings (a hidden piece, its steps decor within it) no steeper than a
/// walker stands on, under a stairwell cut in the floor above long enough for a body's head.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stair {
    pub building: u32,
    /// The ramp (an index into the town's pieces).
    pub piece: u32,
    /// The storeys it joins (indices into the town's storeys): from below, to above.
    pub from: u32,
    pub to: u32,
    /// The middle of its foot on the lower floor and of its head on the upper one: it is
    /// walked straight from one to the other.
    pub foot: Vec3,
    pub head: Vec3,
    /// Across the flight, metres.
    pub width: f32,
}
/// What a piece is to its building.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// A plinth from the ground to the floor.
    Plinth,
    /// A retaining wall holding a terrace.
    Retaining,
    /// A post or a pile under a deck, a pillar.
    Post,
    /// A deck on posts, a bridge's deck.
    Deck,
    Wall,
    /// A floor between storeys, a ceiling.
    Floor,
    Roof,
    /// A parapet, a railing, a balcony.
    Rail,
    Beam,
    /// A water tank, a lamp, a crate: something small.
    Fixture,
    /// A plot's wall, fence or hedge, a party wall closing the gap between two buildings of a
    /// row.
    Enclosure,
}

impl Role {
    /// What it is called, in lower case (`retaining wall`).
    pub fn name(self) -> &'static str {
        match self {
            Role::Plinth => "plinth",
            Role::Retaining => "retaining wall",
            Role::Post => "post",
            Role::Deck => "deck",
            Role::Wall => "wall",
            Role::Floor => "floor",
            Role::Roof => "roof",
            Role::Rail => "rail",
            Role::Beam => "beam",
            Role::Fixture => "fixture",
            Role::Enclosure => "enclosure",
        }
    }
}

/// How far decor may stand out of its building's pieces, metres: decor is surface detail
/// (framing, sills, panels, steps within a stair, bars within a railing), never a solid of its
/// own, so a body never walks through what it sees.
pub const PROUD: f32 = 0.06;

/// Something drawn and never collided with: framing, a window's screen, a step, a rail's bar
/// (what dressing a building makes, [`dress`]). It goes with its piece and lies within [`PROUD`] of its building's pieces, unless it is
/// `soft`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decor {
    pub shape: Shape,
    /// Index into the recipe's materials.
    pub material: u16,
    /// The piece (index into the town's pieces) it is part of; [`Decor::ALWAYS`] for decor that
    /// is part of no piece (steps on a stairway, crops in a field) and stays.
    pub piece: u32,
    /// Something soft a body walks through, drawn where no piece is: crops, a door's curtain,
    /// cushions and bedding on a floor.
    pub soft: bool,
    /// Part of a room's furniture, lying on its floor (cushions, bedding: [`Dresser::furnishing_box`]),
    /// though it goes with the floor: a game that clears a room's furniture away clears it too
    /// ([`Dressed::clear_furnishings`]).
    pub furnishing: bool,
    /// Taken away with its room's furniture ([`Dressed::clear_furnishings`]): not drawn.
    pub cleared: bool,
}

impl Decor {
    pub const ALWAYS: u32 = u32::MAX;

    /// Whether it is drawn, where `shown` says which pieces are there: not cleared away, and part
    /// of no piece or of one shown.
    pub fn drawn(&self, shown: &dyn Fn(u32) -> bool) -> bool {
        !self.cleared && (self.piece == Decor::ALWAYS || shown(self.piece))
    }
}

/// The shapes decor is drawn as. Everything bigger (roofs, round walls, cones) is a piece
/// drawn from its hull.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// An axis-aligned box (in its material's look: a latticed panel is a box of a lattice
    /// material).
    Box { min: [f32; 3], max: [f32; 3] },
    /// A box along a line, `a` to `b` (the centre of its top face), `width` across and
    /// `height` down: planks, steps, rails, awnings, at any angle. Each end (at `a`, at `b`) is
    /// cut upright, turned from square by its `mitre` (`enclosure::mitre`: how far along the beam
    /// the cut runs per metre across towards its side `(-d.z, d.x)`, `d` = `b - a`; 0 square,
    /// at most 1), so two beams meeting at a bend share their ends' plane. An upright beam's
    /// ends are square.
    Beam { a: [f32; 3], b: [f32; 3], width: f32, height: f32, mitre: [f32; 2] },
    /// A cylinder along a line, `a` to `b`: logs, poles, a spire's rings (short upright ones).
    Tube { a: [f32; 3], b: [f32; 3], radius: f32 },
}

/// A place life happens: what a game's people and animals go about between.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub kind: AnchorKind,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// How many: residents of a home, workers at a workplace, animals in a pasture.
    pub capacity: u16,
    /// The building (`u32::MAX`: none), or the resource site for work outside.
    pub building: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorKind {
    Home,
    /// Work, at a resource (index into the recipe's resources) or none (`u16::MAX`: a shop, an
    /// office).
    Work(u16),
    /// Where people meet: the plaza, a market street.
    Gathering,
    /// Grazing for animals: fields.
    Pasture,
    /// Where wild animals keep away from people: deep forest, the far shore.
    Wild,
}

/// What a planned town gives back besides itself.
pub struct Planned {
    /// The land, graded under roads and buildings and painted.
    pub land: Land,
    pub town: Settlement,
}

impl Settlement {
    /// Plan a town on `land`, its buildings and furnishings built in `style` (its recipe must
    /// name the zones the town paints and gathers from, [`Recipe::check_land`], place by hand
    /// only on the land, [`Recipe::check_placed`], and name only what the style builds,
    /// [`Style::check`]). `core` puts the plaza's centre at a point (a game's own site);
    /// otherwise the town picks it. Returns the graded land with the town.
    pub fn plan(
        land: &Land,
        recipe: &Recipe,
        style: &dyn Style,
        seed: u64,
        core: Option<[f32; 2]>,
    ) -> Result<Planned, String> {
        Settlement::plan_with(land, recipe, style, seed, core, &mut |_| {})
    }

    /// [`Settlement::plan`], telling `stage_done` the name of each stage (see [`STAGES`]) as it
    /// finishes: how tools time planning without a clock in here.
    pub fn plan_with(
        land: &Land,
        recipe: &Recipe,
        style: &dyn Style,
        seed: u64,
        core: Option<[f32; 2]>,
        stage_done: &mut dyn FnMut(&'static str),
    ) -> Result<Planned, String> {
        recipe.check_land(&land.recipe)?;
        recipe.check_placed(land.frame().bounds())?;
        style.check(recipe)?;
        let planner = planner::Planner::new(land, recipe, style, seed);
        Ok(planner.run(core, stage_done))
    }

    /// The run piece `p` is a bay of ([`Piece::joined`]): the pieces drawn as one with it while
    /// they stand, in order; `p` alone if it is no bay.
    pub fn run_of(&self, p: u32) -> Range<u32> {
        let mut start = p;
        while self.pieces[start as usize].joined {
            start -= 1;
        }
        let mut end = p + 1;
        while self.pieces.get(end as usize).is_some_and(|q| q.joined) {
            end += 1;
        }
        start..end
    }

    /// Whether building `b` is of an archetype nobody keeps a light in
    /// ([`recipe::Archetype::unlit`]): none of its rooms or windows is lit.
    pub fn unlit(&self, b: u32) -> bool {
        match self.buildings.get(b as usize).map(|b| b.what) {
            Some(What::Archetype(a)) => self.recipe.archetypes.get(a as usize).is_some_and(|a| a.unlit),
            _ => false,
        }
    }

    /// The town as one process hands it to another ([`Bare`]): without its recipe or its hooks.
    pub fn bare(&self) -> Bare {
        Bare {
            seed: self.seed,
            core: self.core,
            plaza: self.plaza,
            boundary: self.boundary.clone(),
            exits: self.exits.clone(),
            resources: self.resources.clone(),
            roads: self.roads.clone(),
            lots: self.lots.clone(),
            buildings: self.buildings.clone(),
            pieces: self.pieces.clone(),
            windows: self.windows.clone(),
            storeys: self.storeys.clone(),
            doors: self.doors.clone(),
            stairs: self.stairs.clone(),
            anchors: self.anchors.clone(),
            built: self.built.clone(),
            index: self.index.clone(),
            later: self.later.clone(),
        }
    }

    /// Whether it can be dressed ([`dress`]): it holds every hook its buildings left, as a town
    /// planned here does; one handed over ([`Bare::with_recipe`]) holds none.
    pub fn dressable(&self) -> bool {
        let left = self.buildings.iter().map(|b| b.hooks.end as usize).max().unwrap_or(0);
        self.hooks.len() == left
    }

    /// Circles a scatter keeps free besides [`Settlement::built`]: the resource yards (the middle
    /// of a worked yard, the whole of a levelled one: a plot kept for a building).
    pub fn clearings(&self) -> Vec<Clearing> {
        self.resources
            .iter()
            .map(|s| {
                let r = &self.recipe.resources[s.resource as usize];
                let radius = if r.open > 0.0 { s.radius + r.open } else { s.radius * if r.grade { 1.0 } else { 0.6 } };
                Clearing { x: s.x, z: s.z, radius }
            })
            .collect()
    }

    /// The pieces whose boxes overlap `bounds` (grown by `margin`), by index, in order.
    pub fn pieces_in(&self, bounds: &Aabb, margin: f32) -> Vec<u32> {
        self.index.overlapping(&self.pieces, bounds, margin)
    }

    /// The pieces a segment from `a` to `b` may pass through (their boxes come within `margin`
    /// of its bounding box, bucket by bucket along it), by index, in order. Callers test the
    /// segment against each.
    pub fn pieces_along(&self, a: Vec3, b: Vec3, margin: f32) -> Vec<u32> {
        self.index.along(&self.pieces, a, b, margin)
    }

    /// The name of material `index`.
    pub fn material_name(&self, index: u16) -> &str {
        self.recipe.materials.keys().nth(index as usize).map_or("", String::as_str)
    }

    /// What a game treats material `index` as: its `"as"`, else its own name.
    pub fn treated_as(&self, index: u16) -> &str {
        self.recipe.materials.iter().nth(index as usize).map_or("", |(name, m)| m.treat_as.as_deref().unwrap_or(name))
    }

    /// The held form `form` of building `of`, if the town planned one ([`Held`]).
    pub fn form_of(&self, of: u32, form: Form) -> Option<u32> {
        self.later.binary_search_by_key(&(of, form), |&(o, f, _)| (o, f)).ok().map(|i| self.later[i].2)
    }

    /// The held forms of building `of`: `(form, building)`, in form order.
    pub fn forms_of(&self, of: u32) -> impl Iterator<Item = (Form, u32)> + '_ {
        let start = self.later.partition_point(|&(o, _, _)| o < of);
        self.later[start..].iter().take_while(move |&&(o, _, _)| o == of).map(|&(_, f, b)| (f, b))
    }

    /// Whether building `b` is one the town stands as planned: not a held form.
    pub fn planned(&self, b: u32) -> bool {
        self.buildings[b as usize].held.is_none()
    }

    /// The building of a stable key (the first by index, should two share one), found by a
    /// binary search.
    pub fn building_by_stable(&self, stable: u64) -> Option<u32> {
        let k = self.by_stable.partition_point(|&(s, _)| s < stable);
        self.by_stable.get(k).filter(|&&(s, _)| s == stable).map(|&(_, b)| b)
    }

    /// The pieces that may stand over the point `(x, z)` (every one that does, and some that do
    /// not: callers test them), by index, in order ([`Index::at`]).
    pub fn pieces_at(&self, x: f32, z: f32) -> &[u32] {
        self.index.at(x, z)
    }

    /// A hash of everything planned (for golden tests and cross-target checks): the rules town,
    /// never its presentation.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv64::default();
        h.write(&self.recipe.fingerprint().to_le_bytes());
        h.write(&self.seed.to_le_bytes());
        for v in self.core {
            h.write_f32(v);
        }
        if let Some(b) = &self.boundary {
            for ((q, natural), walled) in b.points.iter().zip(&b.natural).zip(&b.walled) {
                h.write_f32(q[0]);
                h.write_f32(q[1]);
                h.write(&[u8::from(*natural) | u8::from(*walled) << 1]);
            }
            for g in &b.gates {
                h.write(&g.road.to_le_bytes());
            }
        }
        for road in &self.roads {
            h.write(&road.kind.to_le_bytes());
            for p in &road.points {
                for v in p {
                    h.write_f32(*v);
                }
            }
            for w in &road.ways {
                h.write(&[*w as u8]);
            }
        }
        for b in &self.buildings {
            h.write(&b.stable.to_le_bytes());
        }
        for p in &self.pieces {
            for v in [p.hull.bounds.min, p.hull.bounds.max] {
                h.write_f32(v.x);
                h.write_f32(v.y);
                h.write_f32(v.z);
            }
            for c in p.hull.cuts() {
                for v in [c.normal.x, c.normal.y, c.normal.z, c.offset] {
                    h.write_f32(v);
                }
            }
            h.write(&p.material.to_le_bytes());
            for r in &p.rests_on {
                h.write(&r.to_le_bytes());
            }
        }
        for s in &self.storeys {
            h.write(&s.building.to_le_bytes());
            for v in [s.room.min, s.room.max] {
                h.write_f32(v.x);
                h.write_f32(v.y);
                h.write_f32(v.z);
            }
        }
        for d in &self.doors {
            h.write(&d.storey.to_le_bytes());
            for v in [d.opening.min, d.opening.max, d.out] {
                h.write_f32(v.x);
                h.write_f32(v.y);
                h.write_f32(v.z);
            }
        }
        for s in &self.stairs {
            h.write(&s.piece.to_le_bytes());
            h.write(&s.from.to_le_bytes());
            h.write(&s.to.to_le_bytes());
            for v in [s.foot, s.head] {
                h.write_f32(v.x);
                h.write_f32(v.y);
                h.write_f32(v.z);
            }
        }
        for w in &self.windows {
            h.write(&w.piece.to_le_bytes());
            for v in [w.opening.min, w.opening.max, w.out] {
                h.write_f32(v.x);
                h.write_f32(v.y);
                h.write_f32(v.z);
            }
        }
        h.finish()
    }

    /// Counts for a report: `(name, count)` of buildings by archetype, in archetype order.
    pub fn archetype_counts(&self) -> Vec<(&str, usize)> {
        let mut counts = vec![0usize; self.recipe.archetypes.len()];
        for b in &self.buildings {
            if let What::Archetype(a) = b.what {
                counts[a as usize] += 1;
            }
        }
        self.recipe.archetypes.iter().map(|a| a.name.as_str()).zip(counts).collect()
    }
}

/// The planning stages, in order, as reported to [`Settlement::plan_with`]'s observer.
pub const STAGES: [&str; 16] = [
    "core",
    "routes",
    "edge",
    "exits",
    "gates",
    "resources",
    "streets",
    "views",
    "centrality",
    "landmarks",
    "wall",
    "lots",
    "enclosure",
    "furnish",
    "after-town",
    "later",
];

/// How far apart two points `[x, y, z]` are across the ground (in x and z; their heights left
/// out): a road's length along its points.
pub fn horizontal_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    integra_math::plane::distance([a[0], a[2]], [b[0], b[2]])
}

#[cfg(test)]
mod tests;
