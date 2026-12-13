//! What is built with: the frame a building is laid out in, the [`Builder`] that adds its
//! pieces, records and presentation hooks, the solids a style shapes them from, foundations, stairs, and the
//! roads' bridges and stairways ([`ways`]). What a building looks like is its [`Style`]'s
//! ([`crate::style`]): the planner hands it every plot.
//!
//! Every building is laid out in its own frame (x right, y up from its floor, z forward: the
//! way it faces) and turned by quarter turns into the world. Everything solid about it is a
//! **piece**: a convex [`Hull`] (a box, or a box cut by up to [`Hull::CUTS`] planes) that is
//! drawn from its own faces and collided with by the same planes, so a pitched roof's eaves, a
//! round wall, a bridge's deck and a lamp's cap are where they are drawn. **Decor** is only
//! thin detail on those pieces (framing, sills, window sashes, the steps inside a stair, the
//! bars of a railing), never more than [`crate::PROUD`] out of them, except soft decor (crops,
//! curtains, bedding), and is not built here: the builder is left a hook for it
//! ([`Builder::dress`], [`Builder::hook`]) and a client dresses the building with it
//! ([`crate::dress`]). Hidden pieces are lattices only (railings, fences, bracing, a stair's
//! ramp): collided with as their box or hull, drawn by decor that stays inside them.
//!
//! Every storey is a room with a floor ([`crate::Storey`]), a doorway is an open hole through a
//! wall ([`crate::Door`]), a storey above is reached by a straight stair ([`Flight`],
//! [`crate::Stair`]) whose ramp a walker stands on and whose stairwell in the floor above clears
//! its head, and a window is an opening through its wall ([`crate::Window`]) (solid to the rules:
//! drawn open, glazed by its hook's sashes).
//!
//! Pieces are added in an order a game can build and collapse by: what a piece rests on always
//! comes before it.
//!
//! Deterministic like the rest of planning: basic float operations and `sqrt` only; round
//! things use the literal direction tables [`ROUND`] and [`ROUND32`].

pub mod roof;
mod ways;

pub use ways::{bridges, road_pieces};

use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_terrain::num::{max, min};
use serde::{Deserialize, Serialize};

use crate::dress::{Dress, Dresser, Hook};
use crate::planner::Planner;
use crate::recipe::Foundation;
use crate::{Decor, Door, Hull, Piece, Plane, Role, Stair, Storey, What, Window};

/// Across a stair, metres.
pub const STAIR_WIDTH: f32 = 1.6;
/// How steep a stair is made, and the steepest it may be (as the cosine of its ramp's slope): well
/// within what a walker stands on (`integra_physics::CharacterSettings::walkable`, as a game sets
/// it), as a stair is climbed at a walk.
pub const STAIR_SLOPE: f32 = 0.75;
pub const STAIR_STEEPEST: f32 = 0.84;
/// Room over a stair's ramp under the floor above, metres: a 1.8 m body and a camera's room
/// over its head.
pub const HEADROOM: f32 = 2.4;
/// The height of one step at most, metres.
pub const STEP: f32 = 0.21;
/// Wall thickness, metres.
pub const WALL: f32 = 0.3;
/// Thickness of a floor between storeys, metres: a storey's room reaches up to the underside of
/// the floor over it, this far under that floor's top.
pub const SLAB: f32 = 0.3;
/// A doorway's width and height, metres: room for a body and the camera following it in.
pub const DOOR_WIDTH: f32 = 2.4;
pub const DOOR_HEIGHT: f32 = 3.4;
/// A stair's head is this far behind its storey's front wall (doors and shopfronts stay
/// clear), metres.
pub const STAIR_CLEAR: f32 = 2.2;
/// A landing's depth at a stair's end, metres: its head this far from the next storey's front
/// wall, room to step off it there (and on, behind its foot).
pub const STAIR_LANDING: f32 = 0.8;

/// The way a building with `facing` faces, `(x, z)`: 0 +Z, 1 +X, 2 -Z, 3 -X.
pub fn forward(facing: u8) -> [f32; 2] {
    match facing & 3 {
        0 => [0.0, 1.0],
        1 => [1.0, 0.0],
        2 => [0.0, -1.0],
        _ => [-1.0, 0.0],
    }
}

/// A local vector turned by `facing` quarter turns (the same turn as a game's quarter-turned
/// structures: +Z to +X to -Z to -X).
pub fn rotate(v: [f32; 3], facing: u8) -> [f32; 3] {
    match facing & 3 {
        0 => v,
        1 => [v[2], v[1], -v[0]],
        2 => [-v[0], v[1], -v[2]],
        _ => [-v[2], v[1], v[0]],
    }
}

/// Half extents in the world of a footprint `width` across and `depth` deep, facing `facing`.
pub fn world_half(width: f32, depth: f32, facing: u8) -> [f32; 2] {
    if facing & 1 == 0 { [width * 0.5, depth * 0.5] } else { [depth * 0.5, width * 0.5] }
}

/// √½.
const H: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Directions round a circle, sixteen of them (cosine, sine of k · 22.5°).
pub const ROUND: [[f32; 2]; 16] = [
    [1.0, 0.0],
    [0.923_879_5, 0.382_683_43],
    [H, H],
    [0.382_683_43, 0.923_879_5],
    [0.0, 1.0],
    [-0.382_683_43, 0.923_879_5],
    [-H, H],
    [-0.923_879_5, 0.382_683_43],
    [-1.0, 0.0],
    [-0.923_879_5, -0.382_683_43],
    [-H, -H],
    [-0.382_683_43, -0.923_879_5],
    [0.0, -1.0],
    [0.382_683_43, -0.923_879_5],
    [H, -H],
    [0.923_879_5, -0.382_683_43],
];

/// Directions round a circle, thirty-two of them (cosine, sine of k · 11.25°): what a big round
/// thing (a round hall, its roof) is built of.
pub const ROUND32: [[f32; 2]; 32] = [
    [1.0, 0.0],
    [0.980_785_3, 0.195_090_32],
    [0.923_879_5, 0.382_683_43],
    [0.831_469_6, 0.555_570_2],
    [H, H],
    [0.555_570_2, 0.831_469_6],
    [0.382_683_43, 0.923_879_5],
    [0.195_090_32, 0.980_785_3],
    [0.0, 1.0],
    [-0.195_090_32, 0.980_785_3],
    [-0.382_683_43, 0.923_879_5],
    [-0.555_570_2, 0.831_469_6],
    [-H, H],
    [-0.831_469_6, 0.555_570_2],
    [-0.923_879_5, 0.382_683_43],
    [-0.980_785_3, 0.195_090_32],
    [-1.0, 0.0],
    [-0.980_785_3, -0.195_090_32],
    [-0.923_879_5, -0.382_683_43],
    [-0.831_469_6, -0.555_570_2],
    [-H, -H],
    [-0.555_570_2, -0.831_469_6],
    [-0.382_683_43, -0.923_879_5],
    [-0.195_090_32, -0.980_785_3],
    [0.0, -1.0],
    [0.195_090_32, -0.980_785_3],
    [0.382_683_43, -0.923_879_5],
    [0.555_570_2, -0.831_469_6],
    [H, -H],
    [0.831_469_6, -0.555_570_2],
    [0.923_879_5, -0.382_683_43],
    [0.980_785_3, -0.195_090_32],
];

/// A building's frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    /// The floor-level centre of the footprint.
    pub origin: [f32; 3],
    pub facing: u8,
}

impl Frame {
    pub fn point(&self, l: [f32; 3]) -> [f32; 3] {
        let r = rotate(l, self.facing);
        [r[0] + self.origin[0], r[1] + self.origin[1], r[2] + self.origin[2]]
    }

    /// A local direction in the world.
    pub fn dir(&self, l: [f32; 3]) -> Vec3 {
        Vec3::from_array(rotate(l, self.facing))
    }

    pub fn aabb(&self, lo: [f32; 3], hi: [f32; 3]) -> Aabb {
        let (a, b) = (self.point(lo), self.point(hi));
        Aabb {
            min: Vec3::new(min(a[0], b[0]), min(a[1], b[1]), min(a[2], b[2])),
            max: Vec3::new(max(a[0], b[0]), max(a[1], b[1]), max(a[2], b[2])),
        }
    }

    /// The plane through a local point facing a local direction, in the world.
    pub fn plane(&self, point: [f32; 3], normal: [f32; 3]) -> Plane {
        Plane::through(Vec3::from_array(self.point(point)), self.dir(normal))
    }
}

/// A cut of a hull in a building's frame: a point on the plane and the way out of the solid.
pub type Cut = ([f32; 3], [f32; 3]);

/// Adds one building's pieces, records (storeys, doors, stairs, windows) and presentation hooks.
pub struct Builder<'p, 'a> {
    pub p: &'p mut Planner<'a>,
    pub frame: Frame,
    pub building: u32,
    first: u32,
    /// Its first window (an index into the town's windows).
    first_window: usize,
}

impl<'p, 'a> Builder<'p, 'a> {
    pub fn new(p: &'p mut Planner<'a>, what: What, lot: u32, frame: Frame) -> Builder<'p, 'a> {
        let building = p.begin(what, lot, frame.origin, frame.facing);
        let first = p.pieces.len() as u32;
        let first_window = p.windows.len();
        Builder { p, frame, building, first, first_window }
    }

    /// A piece from a world box; returns its index within the building.
    pub fn piece_world(&mut self, bounds: Aabb, material: u16, role: Role, rests_on: &[u16], hidden: bool) -> u16 {
        self.solid_world(Hull::boxed(bounds), material, material, None, role, rests_on, hidden)
    }

    /// A piece from a world hull; returns its index within the building.
    #[allow(clippy::too_many_arguments)]
    pub fn solid_world(
        &mut self,
        hull: Hull,
        material: u16,
        trim: u16,
        round: Option<[f32; 2]>,
        role: Role,
        rests_on: &[u16],
        hidden: bool,
    ) -> u16 {
        let index = self.p.pieces.len() as u32 - self.first;
        self.p.pieces.push(Piece {
            hull,
            material,
            trim,
            round,
            building: self.building,
            rests_on: rests_on.to_vec(),
            role,
            hidden,
            joined: false,
        });
        index as u16
    }

    /// Make `piece`, the one just built, the next bay of the one built before it
    /// ([`Piece::joined`]): the same solid, cut across where they meet, of the same material and
    /// role. Whole, the run is drawn as the one piece it was; a blow breaks only the bays it
    /// reaches.
    pub fn join(&mut self, piece: u16) {
        let at = (self.first + piece as u32) as usize;
        assert!(piece > 0 && at + 1 == self.p.pieces.len(), "a bay joins the piece built just before it");
        let (before, this) = (&self.p.pieces[at - 1], &self.p.pieces[at]);
        assert!(
            before.material == this.material
                && before.trim == this.trim
                && before.round == this.round
                && before.role == this.role
                && before.hidden == this.hidden,
            "a bay is of its run's material and role"
        );
        self.p.pieces[at].joined = true;
    }

    /// A drawn piece of one material from a world hull.
    pub fn solid(&mut self, hull: Hull, material: u16, role: Role, rests_on: &[u16]) -> u16 {
        self.solid_world(hull, material, material, None, role, rests_on, false)
    }

    /// A piece from a box in the building's frame.
    pub fn piece(&mut self, lo: [f32; 3], hi: [f32; 3], material: u16, role: Role, rests_on: &[u16]) -> u16 {
        let b = self.frame.aabb(lo, hi);
        self.piece_world(b, material, role, rests_on, false)
    }

    /// A lattice piece drawn by its decor (which must lie within it).
    pub fn hidden(&mut self, lo: [f32; 3], hi: [f32; 3], material: u16, role: Role, rests_on: &[u16]) -> u16 {
        let b = self.frame.aabb(lo, hi);
        self.piece_world(b, material, role, rests_on, true)
    }

    /// A hull from a box in the building's frame cut by planes of its frame; `None` if nothing
    /// is left.
    pub fn hull(&self, lo: [f32; 3], hi: [f32; 3], cuts: &[Cut]) -> Option<Hull> {
        let bounds = self.frame.aabb(lo, hi);
        let planes: Vec<Plane> = cuts.iter().map(|(p, n)| self.frame.plane(*p, *n)).collect();
        Hull::cut(bounds, &planes)
    }

    /// A local point `(x, z)` in the world, as a round piece's centre.
    pub fn round_at(&self, at: [f32; 2]) -> Option<[f32; 2]> {
        let w = self.frame.point([at[0], 0.0, at[1]]);
        Some([w[0], w[2]])
    }

    /// A piece of this building (an index within it; `u16::MAX`: none) as an index into the
    /// town's pieces ([`Decor::ALWAYS`] for none).
    pub fn global(&self, piece: u16) -> u32 {
        if piece == u16::MAX { Decor::ALWAYS } else { self.first + piece as u32 }
    }

    /// Leave the building a hook for its presentation ([`crate::dress`]): a closure that dresses
    /// it, holding what it needs of the rules geometry it decorates (pieces by their index within
    /// the building, decor in the building's frame).
    pub fn dress(&mut self, dress: impl Fn(&mut Dresser) + Send + Sync + 'static) {
        self.hook(dress);
    }

    /// Leave the building a hook of a named kind (one a presentation pass may find, [`Hook::get`]).
    pub fn hook(&mut self, dress: impl Dress) {
        self.p.hooks.push(Hook::new(dress));
    }

    /// Ground height under a local point.
    pub fn ground(&self, l: [f32; 2]) -> f32 {
        let w = self.frame.point([l[0], 0.0, l[1]]);
        self.p.land.ground.height_at(w[0], w[2])
    }

    /// Whether a local box reaches into a building already built ([`Planner::hits_built`]).
    pub fn hits_built(&self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        self.p.hits_built(&self.frame.aabb(lo, hi))
    }

    /// Record a room: inside its walls, from its floor (`lo[1]`) to its ceiling. Returns its
    /// index in the town.
    pub fn storey(&mut self, lo: [f32; 3], hi: [f32; 3]) -> u32 {
        let room = self.frame.aabb(lo, hi);
        self.p.storeys.push(Storey { building: self.building, floor: room.min.y, room, open: None });
        self.p.storeys.len() as u32 - 1
    }

    /// Record the floor of `storey` (one of this building's) kept clear of furnishings for what
    /// whoever lives there brings: a local box from its floor to its ceiling
    /// ([`Storey::open`]).
    pub fn keep_open(&mut self, storey: u32, lo: [f32; 3], hi: [f32; 3]) {
        let open = self.frame.aabb(lo, hi);
        self.p.storeys[storey as usize].open = Some(open);
    }

    /// Record a doorway into `storey`: the hole through the wall (local box) and the way out.
    pub fn door(&mut self, storey: u32, lo: [f32; 3], hi: [f32; 3], out: [f32; 3]) {
        let opening = self.frame.aabb(lo, hi);
        self.p.doors.push(Door { building: self.building, storey, opening, out: self.frame.dir(out) });
    }

    /// Record a window in wall `piece` (index within the building): the hole through it (local
    /// box) and the way out. Returns its index in the town (what its sashes are dressed for,
    /// [`Dresser::sashes`]).
    pub fn window(&mut self, piece: u16, lo: [f32; 3], hi: [f32; 3], out: [f32; 3]) -> u32 {
        let opening = self.frame.aabb(lo, hi);
        self.p.windows.push(Window { piece: self.global(piece), opening, out: self.frame.dir(out) });
        self.p.windows.len() as u32 - 1
    }

    /// Whether a local box stands before one of this building's windows (within `reach` of its
    /// opening, inside or out): what a tall thing (a shelf) keeps away from.
    pub fn before_window(&self, lo: [f32; 3], hi: [f32; 3], reach: f32) -> bool {
        let b = self.frame.aabb(lo, hi);
        self.p.windows[self.first_window..].iter().any(|w| {
            let grow = Vec3::new(w.out.x.abs(), 0.0, w.out.z.abs()) * reach;
            let o = Aabb { min: w.opening.min - grow, max: w.opening.max + grow };
            o.overlaps(&b)
        })
    }

    /// The piece (index within the building) of `pieces` whose top is at local height `y` under
    /// local point `(x, z)`: what a thing standing there rests on.
    pub fn under(&self, pieces: &[u16], x: f32, z: f32, y: f32) -> Option<u16> {
        let w = self.frame.point([x, y, z]);
        pieces.iter().copied().find(|&p| {
            self.p.pieces[(self.first + p as u32) as usize].hull.column(w[0], w[2]).is_some_and(|(_, top)| (top - w[1]).abs() < 0.02)
        })
    }

    /// How many pieces the building has so far.
    pub fn count(&self) -> u16 {
        (self.p.pieces.len() as u32 - self.first) as u16
    }

    /// The piece (index within the building) among `walls` whose box holds a local box, if any.
    pub fn holding(&self, walls: &[u16], lo: [f32; 3], hi: [f32; 3]) -> Option<u16> {
        let b = self.frame.aabb(lo, hi);
        let e = 1e-3;
        walls.iter().copied().find(|&w| {
            let h = &self.p.pieces[(self.first + w as u32) as usize].hull;
            [0, 1, 2].iter().all(|&k| h.bounds.min.axis(k) <= b.min.axis(k) + e && b.max.axis(k) <= h.bounds.max.axis(k) + e)
        })
    }

    pub fn finish(self) -> Option<u32> {
        let b = self.building;
        self.p.end().then_some(b)
    }
}

/// Everything a building is placed with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plot {
    pub archetype: usize,
    pub lot: u32,
    /// The footprint's size in the building's frame.
    pub width: f32,
    pub depth: f32,
    pub frame: Frame,
    pub foundation: Foundation,
    /// The lowest ground under the footprint.
    pub base: f32,
    /// 0..1: how far up its floor range it builds.
    pub height: f32,
    /// Storeys added to what it builds: its archetype's [`crate::recipe::Raise::floors`] for its
    /// raised form ([`crate::Form::Raised`]), 0 as planned.
    pub raise: u32,
}

/// Everything a garden is built with ([`crate::Style::garden`]): its ground in a frame of its own
/// (its origin the middle of that ground at its building's floor level, facing the way its
/// building does, so the building stands along its front, +z), how its building meets the
/// ground and which of its archetype's sizes it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GardenPlot {
    pub archetype: usize,
    pub lot: u32,
    /// Across (along its building's back) and deep (away from it), metres.
    pub width: f32,
    pub depth: f32,
    pub frame: Frame,
    /// Its building's: on a pad or a terrace the garden is the ground levelled with it, on stilts
    /// or piles a deck.
    pub foundation: Foundation,
    /// The lowest ground under it.
    pub base: f32,
    /// An index into its archetype's [`crate::recipe::Garden::sizes`].
    pub size: u8,
}

/// How far a garden's deck stops short of its building's back, metres: the building's own deck
/// reaches that far past its footprint ([`foundation`]).
pub const GARDEN_DECK_GAP: f32 = 0.25;

/// A garden as a style that builds none of its own builds it: on the ground, its archetype's
/// `edge` along its three open sides (inside its ground, its corners mitred, each stretch only
/// where it is clear of what is built); over stilts or piles, a deck on posts at its building's
/// floor with a plain rail round the same three sides.
pub fn garden(b: &mut Builder, g: &GardenPlot) {
    let recipe = b.p.recipe;
    let a = &recipe.archetypes[g.archetype];
    let Some(spec) = a.garden.as_ref().map(|x| x.edge.clone()) else { return };
    let (hw, hd) = (g.width * 0.5, g.depth * 0.5);
    let pick = |c: &crate::recipe::Choice| recipe.material(c.pick(0)).expect("validated") as u16;
    if matches!(g.foundation, Foundation::Stilts | Foundation::Piles) {
        let (post, deck) = (pick(&a.materials.frame), pick(&a.materials.floor));
        let floor = garden_deck(b, g, post, deck);
        let (t, near) = (0.1, hd - GARDEN_DECK_GAP);
        for (lo, hi) in [
            ([-hw, 0.0, -hd], [-hw + t, 1.0, near]),
            ([-hw + t, 0.0, -hd], [hw - t, 1.0, -hd + t]),
            ([hw - t, 0.0, -hd], [hw, 1.0, near]),
        ] {
            b.piece(lo, hi, post, Role::Rail, &[floor]);
        }
        return;
    }
    let inset = spec.thickness * 0.5;
    let line = [
        [-hw + inset, hd],
        [-hw + inset, -hd + inset],
        [hw - inset, -hd + inset],
        [hw - inset, hd],
    ]
    .map(|[x, z]| {
        let w = b.frame.point([x, 0.0, z]);
        [w[0], w[2]]
    });
    let first = b.count();
    let (pieces, hooks) = {
        let p: &Planner = b.p;
        crate::enclosure::barrier_along(p, &spec, &line, b.building, first, &|h| !p.hull_hits_built(h))
    };
    for q in pieces {
        b.solid_world(q.hull, q.material, q.trim, q.round, q.role, &[], q.hidden);
    }
    b.p.hooks.extend(hooks);
}

/// A garden's deck on posts at its building's floor, from [`GARDEN_DECK_GAP`] behind its building
/// to its far side: posts on a grid no wider than 2.8 m wherever the ground is below the deck.
/// Returns the deck.
fn garden_deck(b: &mut Builder, g: &GardenPlot, post: u16, deck: u16) -> u16 {
    let (hw, hd) = (g.width * 0.5, g.depth * 0.5);
    let (deck_lo, near) = (-0.3, hd - GARDEN_DECK_GAP);
    let nx = divide(g.width, 2.8, Rounding::Up).max(1);
    let nz = divide(near + hd, 2.8, Rounding::Up).max(1);
    let mut posts: Vec<u16> = Vec::new();
    for kz in 0..=nz {
        for kx in 0..=nx {
            let x = integra_terrain::num::lerp(-hw + 0.15, hw - 0.15, kx as f32 / nx as f32);
            let z = integra_terrain::num::lerp(-hd + 0.15, near - 0.15, kz as f32 / nz as f32);
            let ground = b.ground([x, z]) - g.frame.origin[1];
            if ground > deck_lo - 0.1 {
                continue;
            }
            posts.push(b.piece([x - 0.14, ground - 0.3, z - 0.14], [x + 0.14, deck_lo, z + 0.14], post, Role::Post, &[]));
        }
    }
    b.piece([-hw, deck_lo, -hd], [hw, 0.0, near], deck, Role::Deck, &posts)
}

/// Build an archetype on a plot with the planner's style. Returns the building, if anything
/// was built.
pub fn build(p: &mut Planner, plot: &Plot, rng: &mut Random) -> Option<u32> {
    let style = p.style;
    let purpose = p.recipe.archetypes[plot.archetype].purpose;
    let mut b = Builder::new(p, What::Archetype(plot.archetype as u16), plot.lot, plot.frame);
    let floors = style.build(&mut b, plot, rng);
    let building = b.finish()?;
    let bld = &mut p.buildings[building as usize];
    bld.floors = floors as u8;
    bld.purpose = purpose;
    bld.plot = Some(*plot);
    Some(building)
}

// ---- foundations -----------------------------------------------------------------------------

/// What a building stands on, built: a plinth of `base` from the ground to its floor on a pad
/// or a terrace, else a deck of `deck` on posts of `post` (stilts down the slope, piles into the
/// water's bed), braced between neighbours. Returns its pieces (indices) the ground floor rests
/// on.
pub fn foundation(b: &mut Builder, plot: &Plot, base: u16, post: u16, deck: u16) -> Vec<u16> {
    let (hw, hd) = (plot.width * 0.5, plot.depth * 0.5);
    if plot.foundation == Foundation::Pad || plot.foundation == Foundation::Terrace {
        let below = min(plot.base - plot.frame.origin[1] - 0.1, -0.2);
        let plinth = b.piece([-hw, below, -hd], [hw, 0.0, hd], base, Role::Plinth, &[]);
        return vec![plinth];
    }
    // A deck on posts (stilts down the slope, piles into the lakebed).
    let deck_lo = -0.3;
    let nx = divide(plot.width, 2.8, Rounding::Up).max(1);
    let nz = divide(plot.depth, 2.8, Rounding::Up).max(1);
    let mut posts: Vec<u16> = Vec::new();
    let mut tops: Vec<([f32; 3], u16)> = Vec::new();
    for kz in 0..=nz {
        for kx in 0..=nx {
            let x = integra_terrain::num::lerp(-hw + 0.15, hw - 0.15, kx as f32 / nx as f32);
            let z = integra_terrain::num::lerp(-hd + 0.15, hd - 0.15, kz as f32 / nz as f32);
            let ground = b.ground([x, z]) - plot.frame.origin[1];
            if ground > deck_lo - 0.1 {
                continue; // the deck meets the ground here
            }
            let i = b.piece([x - 0.16, ground - 0.3, z - 0.16], [x + 0.16, deck_lo, z + 0.16], post, Role::Post, &[]);
            posts.push(i);
            tops.push(([x, ground, z], i));
        }
    }
    // Bracing between neighbouring posts: a tie halfway up and a diagonal, each a beam of its
    // own.
    for (k, &(top, pa)) in tops.iter().enumerate() {
        for &(other, pb) in &tops[k + 1..] {
            let (dx, dz) = (other[0] - top[0], other[2] - top[2]);
            let close = (dx.abs() < 0.01 && dz.abs() < 3.0) || (dz.abs() < 0.01 && dx.abs() < 3.0);
            if close {
                let lo = max(top[1], other[1]);
                if deck_lo - lo > 1.2 {
                    let mid = lo + (deck_lo - lo) * 0.5;
                    if let Some(h) = beam_hull(b, [top[0], mid, top[2]], [other[0], mid, other[2]], 0.12, 0.18) {
                        b.solid(h, post, Role::Beam, &[pa, pb]);
                    }
                    if let Some(h) = beam_hull(b, [top[0], lo + 0.3, top[2]], [other[0], deck_lo - 0.2, other[2]], 0.1, 0.12) {
                        b.solid(h, post, Role::Beam, &[pa, pb]);
                    }
                }
            }
        }
    }
    let deck = b.piece([-hw - 0.25, deck_lo, -hd - 0.25], [hw + 0.25, 0.0, hd + 0.25], deck, Role::Deck, &posts);
    vec![deck]
}

// ---- solids ----------------------------------------------------------------------------------

/// A beam from `a` to `c` (its centre line, local), `width` across and `depth` thick: a box
/// along an axis, or, when it climbs, its box cut by its top and bottom faces (two cuts in the
/// upright plane it runs in). `a` and `c` must share their `x` or their `z`.
pub fn beam_hull(b: &Builder, a: [f32; 3], c: [f32; 3], width: f32, depth: f32) -> Option<Hull> {
    let along_x = (c[2] - a[2]).abs() < 1e-4;
    debug_assert!(along_x || (c[0] - a[0]).abs() < 1e-4, "a beam runs in an upright plane along an axis");
    // `u` along the beam's axis, `s` across it.
    let (u0, u1, s) = if along_x { (a[0], c[0], a[2]) } else { (a[2], c[2], a[0]) };
    let local = |u: f32, y: f32, s: f32| -> [f32; 3] { if along_x { [u, y, s] } else { [s, y, u] } };
    let (lo_u, hi_u) = (min(u0, u1), max(u0, u1));
    let (run, rise) = (u1 - u0, c[1] - a[1]);
    let half = depth * 0.5;
    if run.abs() < 1e-4 {
        // Upright: a post.
        let lo = local(u0 - half, min(a[1], c[1]), s - width * 0.5);
        let hi = local(u0 + half, max(a[1], c[1]), s + width * 0.5);
        return b.hull([min(lo[0], hi[0]), lo[1], min(lo[2], hi[2])], [max(lo[0], hi[0]), hi[1], max(lo[2], hi[2])], &[]);
    }
    let lo = local(lo_u, 0.0, s - width * 0.5);
    let hi = local(hi_u, 0.0, s + width * 0.5);
    if rise.abs() < 1e-4 {
        return b.hull([lo[0], a[1] - half, lo[2]], [hi[0], a[1] + half, hi[2]], &[]);
    }
    let len = (run * run + rise * rise).sqrt();
    // The beam's up, in the plane it runs in: perpendicular to it, rising.
    let (nu, ny) = if run > 0.0 { (-rise / len, run / len) } else { (rise / len, -run / len) };
    let thick = half / ny;
    let (y0, y1) = (min(a[1], c[1]) - thick, max(a[1], c[1]) + thick);
    let up = |du: f32, dy: f32| -> [f32; 3] { local(du, dy, 0.0) };
    let top = local(u0 + nu * half, a[1] + ny * half, s);
    let bottom = local(u0 - nu * half, a[1] - ny * half, s);
    b.hull([lo[0], y0, lo[2]], [hi[0], y1, hi[2]], &[(top, up(nu, ny)), (bottom, up(-nu, -ny))])
}

/// The outward normal `(x, z)` of edge `a`→`c` of a convex polygon round `centre`.
pub fn outward(a: [f32; 2], c: [f32; 2], centre: [f32; 2]) -> [f32; 2] {
    let (ex, ez) = (c[0] - a[0], c[1] - a[1]);
    let (nx, nz) = (ez, -ex);
    if nx * (centre[0] - a[0]) + nz * (centre[1] - a[1]) > 0.0 { [-nx, -nz] } else { [nx, nz] }
}

/// A convex polygon `(x, z)` (local, in order round it) stood up from `y0` to `y1`, inside the
/// rectangle `clip` `[x0, z0, x1, z1]`: its box cut by each edge that is not along an axis (an
/// edge along one is a face of the box). `None` if nothing is left.
pub fn prism(b: &Builder, poly: &[[f32; 2]], y0: f32, y1: f32, clip: [f32; 4]) -> Option<Hull> {
    let n = poly.len() as f32;
    let centre = poly.iter().fold([0.0f32; 2], |c, p| [c[0] + p[0] / n, c[1] + p[1] / n]);
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in poly {
        lo = [min(lo[0], p[0]), min(lo[1], p[1])];
        hi = [max(hi[0], p[0]), max(hi[1], p[1])];
    }
    let (lo, hi) = ([max(lo[0], clip[0]), max(lo[1], clip[1])], [min(hi[0], clip[2]), min(hi[1], clip[3])]);
    if hi[0] - lo[0] < 1e-3 || hi[1] - lo[1] < 1e-3 {
        return None;
    }
    let mut cuts: Vec<Cut> = Vec::new();
    for k in 0..poly.len() {
        let (a, c) = (poly[k], poly[(k + 1) % poly.len()]);
        if (a[0] - c[0]).abs() < 1e-6 || (a[1] - c[1]).abs() < 1e-6 {
            continue;
        }
        let o = outward(a, c, centre);
        cuts.push(([a[0], y0, a[1]], [o[0], 0.0, o[1]]));
    }
    b.hull([lo[0], y0, lo[1]], [hi[0], y1, hi[1]], &cuts)
}

/// No clipping.
pub const ALL: [f32; 4] = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];

/// A wedge of a round roof: the facets over the arc through `dirs` (consecutive directions) of a
/// cone round `centre` (local `(x, z)`) of `radius`, its eave edges at `eave` rising to `apex`,
/// standing on an upright fascia down to `bottom` (its flat soffit) under them. Each facet's
/// plane, the fascia's chords and the wedge's radii are its cuts: one facet with a fascia, up to
/// four without.
#[allow(clippy::too_many_arguments)]
pub fn cone(b: &Builder, centre: [f32; 2], dirs: &[[f32; 2]], radius: f32, bottom: f32, eave: f32, apex: f32, clip: [f32; 4]) -> Option<Hull> {
    let at = |d: [f32; 2]| [centre[0] + d[0] * radius, centre[1] + d[1] * radius];
    let mut poly = vec![centre];
    poly.extend(dirs.iter().map(|d| at(*d)));
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &poly {
        lo = [min(lo[0], p[0]), min(lo[1], p[1])];
        hi = [max(hi[0], p[0]), max(hi[1], p[1])];
    }
    let (lo, hi) = ([max(lo[0], clip[0]), max(lo[1], clip[1])], [min(hi[0], clip[2]), min(hi[1], clip[3])]);
    if hi[0] - lo[0] < 1e-3 || hi[1] - lo[1] < 1e-3 {
        return None;
    }
    let mid = {
        let n = poly.len() as f32;
        poly.iter().fold([0.0f32; 2], |c, p| [c[0] + p[0] / n, c[1] + p[1] / n])
    };
    let top = [centre[0], apex, centre[1]];
    let mut cuts: Vec<Cut> = Vec::new();
    for k in 0..dirs.len() - 1 {
        let (p0, p1) = (at(dirs[k]), at(dirs[k + 1]));
        let (a, c) = (Vec3::new(p0[0], eave, p0[1]), Vec3::new(p1[0], eave, p1[1]));
        let mut n = (c - a).cross(Vec3::from_array(top) - a);
        if n.y < 0.0 {
            n = -n;
        }
        cuts.push((a.into_array(), n.into_array()));
        if bottom < eave - 1e-4 {
            let o = outward(p0, p1, mid);
            cuts.push(([p0[0], eave, p0[1]], [o[0], 0.0, o[1]]));
        }
    }
    for (a, c) in [(centre, at(dirs[0])), (at(dirs[dirs.len() - 1]), centre)] {
        if (a[0] - c[0]).abs() < 1e-6 || (a[1] - c[1]).abs() < 1e-6 {
            continue;
        }
        let o = outward(a, c, mid);
        cuts.push(([a[0], eave, a[1]], [o[0], 0.0, o[1]]));
    }
    b.hull([lo[0], bottom, lo[1]], [hi[0], apex, hi[1]], &cuts)
}

/// A round solid (a tank, a crown) round local `centre`: quarters of a sixteen-sided prism,
/// each its box cut by its four chords.
pub fn round_prism(b: &Builder, centre: [f32; 2], radius: f32, y0: f32, y1: f32) -> Vec<Hull> {
    (0..4)
        .filter_map(|q| {
            let mut poly = vec![centre];
            poly.extend((0..5).map(|k| {
                let d = ROUND[(q * 4 + k) % 16];
                [centre[0] + d[0] * radius, centre[1] + d[1] * radius]
            }));
            prism(b, &poly, y0, y1, ALL)
        })
        .collect()
}

/// A round roof over a round solid: quarters of a sixteen-faceted cone, each four facets.
pub fn round_cone(b: &Builder, centre: [f32; 2], radius: f32, eave: f32, apex: f32) -> Vec<Hull> {
    (0..4)
        .filter_map(|q| {
            let dirs: Vec<[f32; 2]> = (0..5).map(|k| ROUND[(q * 4 + k) % 16]).collect();
            cone(b, centre, &dirs, radius, eave, eave, apex, ALL)
        })
        .collect()
}

/// A regular octagon round local `centre` from `y0` to `y1` (a barrel, a lamp): one hull, its
/// box cut by its four diagonal faces.
pub fn octagon(b: &Builder, centre: [f32; 2], radius: f32, y0: f32, y1: f32) -> Option<Hull> {
    let poly: Vec<[f32; 2]> =
        (0..8).map(|k| ROUND[(k * 2 + 1) % 16]).map(|d| [centre[0] + d[0] * radius, centre[1] + d[1] * radius]).collect();
    prism(b, &poly, y0, y1, ALL)
}

/// A box round local `centre` `(x, z)`, `lo` either side of it `(x, z)` at `y0` narrowing (or
/// widening) to `hi` at `y1` (a brazier's cap, a lamp's body): one hull, its box cut by its four
/// sloping sides. (A round roof's [`roof::frustum`] is a cone's.)
pub fn tapered_box(b: &Builder, centre: [f32; 2], lo: [f32; 2], hi: [f32; 2], y0: f32, y1: f32) -> Option<Hull> {
    let c = centre;
    let h = y1 - y0;
    let cuts: [Cut; 4] = [
        ([c[0] + lo[0], y0, c[1]], [h, lo[0] - hi[0], 0.0]),
        ([c[0] - lo[0], y0, c[1]], [-h, lo[0] - hi[0], 0.0]),
        ([c[0], y0, c[1] + lo[1]], [0.0, lo[1] - hi[1], h]),
        ([c[0], y0, c[1] - lo[1]], [0.0, lo[1] - hi[1], -h]),
    ];
    let (ex, ez) = (max(lo[0], hi[0]), max(lo[1], hi[1]));
    b.hull([c[0] - ex, y0, c[1] - ez], [c[0] + ex, y1, c[1] + ez], &cuts)
}

/// A regular octagonal plate on its edge (a crest, a gong, a shield): `r` to its flats round
/// local `back` (the middle of its back face), `thick` deep from it the way `out` says (a local
/// direction `(x, z)` along an axis: `[±1, 0]` or `[0, ±1]`). One hull, its box cut by its four
/// diagonal faces (an [`octagon`] rises along y).
pub fn disc(b: &Builder, back: [f32; 3], r: f32, thick: f32, out: [f32; 2]) -> Option<Hull> {
    let (c, d) = (back, r * std::f32::consts::FRAC_1_SQRT_2);
    // The axis it faces along, the one across it, and which way along the first.
    let (k, j, way) = if out[0] != 0.0 { (0, 2, out[0]) } else { (2, 0, out[1]) };
    let cut = |across: f32, up: f32| -> Cut {
        let (mut point, mut normal) = (c, [0.0; 3]);
        point[j] = c[j] + across * d;
        point[1] = c[1] + up * d;
        normal[j] = across;
        normal[1] = up;
        (point, normal)
    };
    let cuts: [Cut; 4] = [cut(1.0, 1.0), cut(-1.0, 1.0), cut(1.0, -1.0), cut(-1.0, -1.0)];
    let (mut lo, mut hi) = ([c[0] - r, c[1] - r, c[2] - r], [c[0] + r, c[1] + r, c[2] + r]);
    (lo[k], hi[k]) = if way > 0.0 { (c[k], c[k] + thick) } else { (c[k] - thick, c[k]) };
    b.hull(lo, hi, &cuts)
}

/// How a count of lengths along a span is rounded ([`divide`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// As many as fit whole.
    Down,
    /// To the nearest whole number.
    Nearest,
    /// As many as cover it.
    Up,
}

/// How many lengths of `every` fit along `span`, rounded as `rounding` says (none for a span of
/// nothing or less): how many bays, gaps between posts, steps or courses a run is divided into.
/// One that wants at least one asks for `.max(1)`.
pub fn divide(span: f32, every: f32, rounding: Rounding) -> usize {
    let n = span / every;
    match rounding {
        Rounding::Down => n.floor() as usize,
        Rounding::Nearest => n.round() as usize,
        Rounding::Up => n.ceil() as usize,
    }
}

/// Where `n + 1` blocks `width` long stand along a span `span` long spaced evenly from end to
/// end (the first at its start, the last at its end, `n` equal gaps between them: merlons along
/// a parapet): each one's start, from the span's.
pub fn spaced(span: f32, width: f32, n: usize) -> impl Iterator<Item = f32> {
    let gap = (span - width * (n as f32 + 1.0)) / n as f32;
    (0..=n).map(move |i| i as f32 * (width + gap))
}

/// Whether two rectangles `[x0, z0, x1, z1]` overlap by more than `margin` across both axes (0:
/// by anything; a sliver's margin lets neighbours touch).
pub fn rects_overlap(a: [f32; 4], b: [f32; 4], margin: f32) -> bool {
    a[0] < b[2] - margin && b[0] < a[2] - margin && a[1] < b[3] - margin && b[1] < a[3] - margin
}

/// The four rectangles round a hole in a rectangle `[x0, z0, x1, z1]`: behind it, in front of
/// it and either side of it (a slab split round a stairwell). Empty ones are left out.
pub fn around(outer: [f32; 4], hole: Option<[f32; 4]>) -> Vec<[f32; 4]> {
    let Some([hx0, hz0, hx1, hz1]) = hole else { return vec![outer] };
    let [x0, z0, x1, z1] = outer;
    [[x0, z0, x1, hz0], [x0, hz1, x1, z1], [x0, hz0, hx0, hz1], [hx1, hz0, x1, hz1]]
        .into_iter()
        .filter(|r| r[2] - r[0] > 1e-3 && r[3] - r[1] > 1e-3)
        .collect()
}

/// What of box `b` lies outside box `hole`, added to `out`: `b` itself where they do not
/// overlap, else up to six boxes round the hole, either side of it across x, then across z,
/// then below and above it (a course along a wall left out across its openings; the box's
/// [`around`]).
pub fn subtract(b: Aabb, hole: Aabb, out: &mut Vec<Aabb>) {
    if !(0..3).all(|k| b.min.axis(k) < hole.max.axis(k) && hole.min.axis(k) < b.max.axis(k)) {
        out.push(b);
        return;
    }
    let mut rest = b;
    for k in [0, 2, 1] {
        if rest.min.axis(k) < hole.min.axis(k) {
            let mut part = rest;
            part.max.set_axis(k, hole.min.axis(k));
            out.push(part);
            rest.min.set_axis(k, hole.min.axis(k));
        }
        if rest.max.axis(k) > hole.max.axis(k) {
            let mut part = rest;
            part.min.set_axis(k, hole.max.axis(k));
            out.push(part);
            rest.max.set_axis(k, hole.max.axis(k));
        }
    }
}

// ---- stairs ----------------------------------------------------------------------------------

/// A straight flight up `rise` from `y0`, along local z, rising towards +z: a strip `x` wide,
/// from its foot at `foot` to its head at `head`.
#[derive(Clone, Copy, Debug)]
pub struct Flight {
    pub x: [f32; 2],
    pub foot: f32,
    pub head: f32,
    pub y0: f32,
    pub rise: f32,
}

impl Flight {
    /// A flight in strip `x` up `rise` from `y0`, its foot no further back than `back`, its head
    /// no further forward than `front`: as gentle as [`STAIR_SLOPE`] where there is room, no
    /// steeper than [`STAIR_STEEPEST`]; `None` where there is no room for that.
    pub fn fit(x: [f32; 2], back: f32, front: f32, y0: f32, rise: f32) -> Option<Flight> {
        let room = front - back;
        if room < rise / STAIR_STEEPEST || x[1] - x[0] < STAIR_WIDTH - 1e-3 {
            return None;
        }
        let run = min(room, rise / STAIR_SLOPE);
        Some(Flight { x, foot: front - run, head: front, y0, rise })
    }

    pub fn slope(&self) -> f32 {
        self.rise / (self.head - self.foot)
    }

    /// The stairwell to cut in a floor `thick` thick over it, `[x0, z0, x1, z1]`: where a body
    /// walking up it would meet that floor with less than [`HEADROOM`] over its feet (its
    /// back half a metre further).
    pub fn well(&self, thick: f32) -> [f32; 4] {
        let open = (HEADROOM + thick) / self.slope() + 0.5;
        [self.x[0], max(self.foot, self.head - open), self.x[1], self.head]
    }
}

/// Build a flight: its ramp (a hidden piece through its steps' nosings, solid under it,
/// resting on `rests_on`) and the hook its steps are dressed from ([`Steps`]). Records the stair
/// from storey `from` to `to`; returns the ramp.
pub fn flight(b: &mut Builder, f: &Flight, material: u16, rests_on: &[u16], from: u32, to: u32) -> u16 {
    let (x0, x1) = (f.x[0], f.x[1]);
    let top = f.y0 + f.rise;
    let slope = f.slope();
    let hull = b
        .hull([x0, f.y0, f.foot], [x1, top, f.head], &[([x0, f.y0, f.foot], [0.0, 1.0, -slope])])
        .expect("a flight has room");
    let ramp = b.solid_world(hull, material, material, None, Role::Floor, rests_on, true);
    b.hook(Steps { flight: *f, material, ramp });
    let mid = (x0 + x1) * 0.5;
    let foot = Vec3::from_array(b.frame.point([mid, f.y0, f.foot]));
    let head = Vec3::from_array(b.frame.point([mid, top, f.head]));
    let piece = b.global(ramp);
    b.p.stairs.push(Stair { building: b.building, piece, from, to, foot, head, width: x1 - x0 });
    ramp
}

/// The steps of a flight, drawn inside its ramp (a piece of the building, by its index within it):
/// from its floor, each tread's nosing on the ramp, the first riser the ramp's toe.
#[derive(Clone, Copy, Debug)]
pub struct Steps {
    pub flight: Flight,
    pub material: u16,
    pub ramp: u16,
}

impl Dress for Steps {
    fn dress(&self, d: &mut Dresser) {
        let f = &self.flight;
        let (x0, x1) = (f.x[0], f.x[1]);
        let n = divide(f.rise, STEP, Rounding::Up).max(2);
        let (rise, going) = (f.rise / n as f32, (f.head - f.foot) / n as f32);
        for j in 1..n {
            let z = f.foot + j as f32 * going;
            d.deco_box([x0, f.y0, z], [x1, f.y0 + j as f32 * rise, z + going], self.material, self.ramp);
        }
    }
}

/// A building's front steps (`crate::lots`: the way in across its front yard), drawn inside
/// their ramp (a piece of the building, by its index within it): in strip `x` of its frame, down
/// `rise` from its floor at `head` (towards its front, +z) to `foot`, each tread's nosing on the
/// ramp, each a block down to `bottom` (in the ground under them).
#[derive(Clone, Copy, Debug)]
pub struct FrontSteps {
    pub x: [f32; 2],
    pub head: f32,
    pub foot: f32,
    pub bottom: f32,
    pub rise: f32,
    pub material: u16,
    pub ramp: u16,
}

impl Dress for FrontSteps {
    fn dress(&self, d: &mut Dresser) {
        let [x0, x1] = self.x;
        let n = divide(self.rise, STEP, Rounding::Up).max(2);
        let (rise, going) = (self.rise / n as f32, (self.foot - self.head) / n as f32);
        for j in 1..n {
            let z = self.head + j as f32 * going;
            d.deco_box([x0, self.bottom, z - going], [x1, -(j as f32) * rise, z], self.material, self.ramp);
        }
    }
}

// ---- walls -----------------------------------------------------------------------------------
