//! The planner's working state: the land being graded, what is claimed where, the nodes roads
//! are searched on, and the search itself. The stages live in [`crate::network`],
//! [`crate::lots`] and [`crate::forms`], the buildings and furnishings in the town's
//! [`Style`]; this module runs them in order.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use integra_kernel::math::{Aabb, Vec3};
use integra_math::ease::smoothstep;
use integra_math::hash::Fnv64;
use integra_terrain::num::{derive, max, min, order_key, salt};
use integra_terrain::{Grid, Land};

use crate::recipe::{Recipe, RoadKind};
use crate::style::Style;
use crate::{Anchor, Bare, Building, Hook, Index, Lot, Piece, Planned, Road, Settlement, Site};

/// What a sample of the land is taken by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Claim {
    Free = 0,
    /// A road's way and shoulder.
    Road = 1,
    Plaza = 2,
    /// Around the plaza: kept for the core's landmarks and a game's own structures.
    Keep = 3,
    /// A resource's yard, a court.
    Yard = 4,
    /// Under a protected view of the core's landmark: no lot ([`crate::compose::views`]).
    View = 5,
    /// Under a building (and a little round it).
    Building = 6,
    /// A lot's garden ([`crate::Lot::garden`]): kept for it, nothing else stands, grows or runs there.
    Garden = 7,
    /// A lot's front yard ([`crate::Lot::front`]): kept for it, nothing else stands, grows or
    /// runs there.
    Front = 8,
    /// The town's edge where its wall stands ([`crate::structure`]): no lot, no road but through
    /// a gate, nothing grows. (Where the land closes the town, water or steep ground, it keeps
    /// nothing: piers go out over its water, paths up its slopes.)
    Wall = 9,
}

/// The nodes roads are searched on: every `stride`-th sample of the land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nodes {
    pub nx: usize,
    pub nz: usize,
    pub stride: usize,
    /// Metres between neighbouring nodes.
    pub cell: f32,
}

impl Nodes {
    pub fn len(&self) -> usize {
        self.nx * self.nz
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The land sample of node `n`.
    pub fn sample(&self, n: u32) -> (usize, usize) {
        let n = n as usize;
        ((n % self.nx) * self.stride, (n / self.nx) * self.stride)
    }

    pub fn coords(&self, n: u32) -> (usize, usize) {
        let n = n as usize;
        (n % self.nx, n / self.nx)
    }

    pub fn node(&self, a: usize, b: usize) -> u32 {
        (b * self.nx + a) as u32
    }
}

/// A finished search: what each node cost to reach, and the way there. A search for a road that
/// runs square ([`crate::recipe::Square`]) tells apart the headings it may arrive at a node on
/// (along x, along z, off the axes or free), each a state of its own; any other has one state per node.
pub struct Search {
    /// Per node: the least it cost to reach (`f32::MAX`: not reached).
    pub cost: Vec<f32>,
    /// Per state (`node * states + heading`): what it cost to reach, and the state it was reached
    /// from (`u32::MAX`: a source, or not reached).
    state_cost: Vec<f32>,
    from: Vec<u32>,
    states: usize,
}

impl Search {
    pub fn reached(&self, n: u32) -> bool {
        self.cost[n as usize] < f32::MAX
    }

    /// The nodes from a source to `n`, in order: the way to its cheapest state.
    pub fn path(&self, n: u32) -> Vec<u32> {
        let s = self.states;
        let first = n as usize * s;
        let mut at = (first..first + s)
            .min_by(|&a, &b| self.state_cost[a].total_cmp(&self.state_cost[b]).then(a.cmp(&b)))
            .expect("a node has a state") as u32;
        let mut path = vec![n];
        while self.from[at as usize] != u32::MAX {
            at = self.from[at as usize];
            path.push(at / s as u32);
        }
        path.reverse();
        path
    }
}

/// What is still to be looked at in a search: the cheapest first, then the lowest node (or state).
#[derive(Default)]
pub(crate) struct Frontier(BinaryHeap<Reverse<u64>>);

impl Frontier {
    pub fn put(&mut self, cost: f32, node: u32) {
        self.0.push(Reverse(u64::from(order_key(cost)) << 32 | u64::from(node)));
    }

    /// The next to look at, if what it cost when it was put here is still what it costs by
    /// `cost` (a node reached more cheaply since stands here twice), and that cost.
    pub fn next(&mut self, cost: &[f32]) -> Option<(u32, f32)> {
        loop {
            let Reverse(top) = self.0.pop()?;
            let node = top as u32;
            let now = cost[node as usize];
            if order_key(now) == (top >> 32) as u32 {
                return Some((node, now));
            }
        }
    }
}

/// The headings a squared search tells apart at a node: arrived along x, along z, off the axes,
/// or free (a source, or outside the town's edge, where no heading counts).
const HEADINGS: usize = 4;
const FREE: usize = 3;

/// A step's heading class (0 along x, 1 along z, 2 off the axes) and its share of the toll for
/// heading off the axes: `2|dx·dz| / (dx² + dz²)` (a diagonal 1, a knight's move 0.8).
fn heading(da: isize, db: isize) -> (usize, f32) {
    match (da, db) {
        (_, 0) => (0, 0.0),
        (0, _) => (1, 0.0),
        _ => (2, (2 * (da * db).abs()) as f32 / (da * da + db * db) as f32),
    }
}

/// The sixteen steps between nodes: `(da, db, length in cells)`: the axes, the diagonals and
/// the knight's moves between them, so a road can hold a gentle grade across a steep slope
/// (eight directions alone cannot climb a slope gentler than 0.38 times its steepness).
const STEPS: [(isize, isize, f32); 16] = [
    (-1, 0, 1.0),
    (1, 0, 1.0),
    (0, -1, 1.0),
    (0, 1, 1.0),
    (-1, -1, std::f32::consts::SQRT_2),
    (1, -1, std::f32::consts::SQRT_2),
    (-1, 1, std::f32::consts::SQRT_2),
    (1, 1, std::f32::consts::SQRT_2),
    (-2, -1, KNIGHT),
    (-1, -2, KNIGHT),
    (1, -2, KNIGHT),
    (2, -1, KNIGHT),
    (2, 1, KNIGHT),
    (1, 2, KNIGHT),
    (-1, 2, KNIGHT),
    (-2, 1, KNIGHT),
];

/// √5.
const KNIGHT: f32 = 2.236_068;

pub struct Planner<'a> {
    pub recipe: &'a Recipe,
    /// What builds the town's buildings and furnishings.
    pub style: &'a dyn Style,
    pub land: Land,
    /// The land as it was before anything was planned on it: what ground a road taken up again
    /// ([`crate::prune`]) goes back to.
    pub original: &'a Land,
    pub seed: u64,
    pub nodes: Nodes,
    /// Per node: its sample of the land, as an index into the land's grids.
    samples: Vec<u32>,
    /// Per land sample.
    pub claim: Grid<u8>,
    /// Per land sample: how firmly its height is set by grading (1: a road's or a pad's own
    /// ground); later grading only overrides weaker.
    pub graded: Grid<f32>,
    /// Per land sample: the road whose grading set its height last, plus one (0: none, or
    /// something else graded it after).
    pub graded_by: Grid<u32>,
    /// The road being graded, plus one (0: none): what [`Planner::grade_sample`] records.
    pub grading: u32,
    /// Per land sample: zone to paint (`u8::MAX`: none).
    pub paint: Grid<u8>,
    /// Per node: the road on it, plus one (0: none).
    pub on_road: Vec<u32>,
    /// Per node: metres to the nearest road node (straight, chamfered).
    pub road_distance: Vec<f32>,
    pub core: [f32; 3],
    pub exits: Vec<[f32; 3]>,
    pub sites: Vec<Site>,
    /// Landmarks sited off the roads before the streets grow: `(landmark, x, z, facing)`.
    pub landmark_sites: Vec<(usize, [f32; 2], u8)>,
    pub roads: Vec<Road>,
    /// Per node: metres from the core along roads ([`crate::recipe::Planning::offroad`] off
    /// them).
    pub centrality: Vec<f32>,
    pub lots: Vec<Lot>,
    pub buildings: Vec<Building>,
    pub pieces: Vec<Piece>,
    pub hooks: Vec<Hook>,
    pub windows: Vec<crate::Window>,
    pub storeys: Vec<crate::Storey>,
    pub doors: Vec<crate::Door>,
    pub stairs: Vec<crate::Stair>,
    pub anchors: Vec<Anchor>,
    /// Per land sample, while a road is graded: distance to its centre line (`f32::MAX`:
    /// untouched), the height there and whether that stretch is a bridge.
    pub scratch: Vec<(f32, f32, bool)>,
    /// The pieces of every building finished so far, by where they stand: what
    /// [`Planner::hits_built`] and the like ask, kept as buildings are finished
    /// ([`Planner::end`]) and grown ([`Planner::append`]); the town's [`Index`] once planned.
    built: Index,
    /// How many of `pieces` (the first ones) `built` lists.
    listed: u32,
    /// Each doorway's way out ([`way_out`]) by where it reaches, for the first `doors_listed`
    /// doors (those of the buildings finished so far): what [`Planner::in_doorway`] asks, with
    /// the doors after them (the building being built's).
    doorways: Index,
    doors_listed: usize,
    /// The lots whose held forms are built once the town stands ([`crate::lots::later`]).
    pub(crate) later: Vec<Later>,
    /// Every held form built so far: `(the building it is a form of, its form, itself)`.
    pub(crate) later_index: Vec<(u32, crate::Form, u32)>,
    /// Whether held forms are being built: what they build is not listed as built (nothing
    /// planned asks about a form that may never stand), and they leave out `twin`.
    pub(crate) holding: bool,
    /// While a building's held form is built, the building (`u32::MAX`: none): its pieces and
    /// doorways are not in the way of its own other form.
    pub(crate) twin: u32,
    /// The town's edge and its gates, once planned ([`crate::structure`]).
    pub boundary: Option<crate::Boundary>,
    /// Per node: inside the edge (all of them without one).
    pub inside: Vec<bool>,
    /// Per node: what entering it costs a road besides its step, metres of road (empty: nothing).
    /// What a search is steered by: an edge crossed once, a ring kept near its line.
    pub toll: Vec<f32>,
    /// Per node: in the way a road out takes through the wall at a gate ([`crate::structure::gates`]):
    /// no other road is laid through it.
    pub gateway: Vec<bool>,
    /// The side of the plaza the core's landmark stands at, facing it, once sited
    /// ([`crate::Plaza::head`]).
    pub head: Option<u8>,
    /// The ground held for the buildings framing the plaza ([`crate::recipe::Frame`]) until they
    /// are built: per run, its rectangle, the way its buildings face and the end they start from
    /// (its corner, a world coordinate along the run).
    pub(crate) frame: Vec<crate::lots::FrameRun>,
}

/// A lot whose archetype has held forms ([`crate::recipe::Archetype::raise`],
/// [`crate::recipe::Archetype::garden`]): what its raised form is built again from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Later {
    pub lot: u32,
    /// Its building's stream as it was before the building was built.
    pub rng: integra_kernel::Random,
    /// How many pieces its style built (those after are appended to it: a terrace's retaining
    /// walls, a landing, a party wall).
    pub built: u32,
}

impl<'a> Planner<'a> {
    pub fn new(land: &'a Land, recipe: &'a Recipe, style: &'a dyn Style, seed: u64) -> Planner<'a> {
        let frame = land.frame();
        let stride = ((recipe.planning.cell / frame.cell).round() as usize).max(1);
        let nodes = Nodes {
            nx: (frame.nx - 1) / stride + 1,
            nz: (frame.nz - 1) / stride + 1,
            stride,
            cell: stride as f32 * frame.cell,
        };
        let n = nodes.len();
        let sample_of = |n| {
            let (i, j) = nodes.sample(n);
            (j * frame.nx + i) as u32
        };
        Planner {
            recipe,
            style,
            land: land.clone(),
            original: land,
            seed,
            nodes,
            samples: (0..n as u32).map(sample_of).collect(),
            claim: Grid::new(frame.nx, frame.nz, Claim::Free as u8),
            graded: Grid::new(frame.nx, frame.nz, 0.0),
            graded_by: Grid::new(frame.nx, frame.nz, 0),
            grading: 0,
            paint: Grid::new(frame.nx, frame.nz, u8::MAX),
            on_road: vec![0; n],
            road_distance: vec![f32::MAX; n],
            core: [0.0; 3],
            exits: Vec::new(),
            sites: Vec::new(),
            landmark_sites: Vec::new(),
            roads: Vec::new(),
            centrality: vec![f32::MAX; n],
            lots: Vec::new(),
            buildings: Vec::new(),
            pieces: Vec::new(),
            hooks: Vec::new(),
            windows: Vec::new(),
            storeys: Vec::new(),
            doors: Vec::new(),
            stairs: Vec::new(),
            anchors: Vec::new(),
            scratch: vec![(f32::MAX, 0.0, false); frame.nx * frame.nz],
            built: Index::new(land),
            listed: 0,
            doorways: Index::new(land),
            doors_listed: 0,
            later: Vec::new(),
            later_index: Vec::new(),
            holding: false,
            twin: u32::MAX,
            boundary: None,
            inside: vec![true; n],
            toll: Vec::new(),
            gateway: vec![false; n],
            head: None,
            frame: Vec::new(),
        }
    }

    /// A seed for one purpose.
    pub fn stream(&self, purpose: &str, index: u64) -> u64 {
        derive(derive(self.seed, salt(purpose)), index)
    }

    pub fn run(mut self, core: Option<[f32; 2]>, stage_done: &mut dyn FnMut(&'static str)) -> Planned {
        crate::network::place_core(&mut self, core);
        crate::network::core_sites(&mut self);
        crate::lots::hold_spots(&mut self);
        stage_done("core");
        crate::network::routes(&mut self);
        stage_done("routes");
        crate::structure::edge(&mut self);
        stage_done("edge");
        crate::network::exits(&mut self);
        stage_done("exits");
        crate::structure::gates(&mut self);
        stage_done("gates");
        crate::network::resources(&mut self);
        stage_done("resources");
        crate::network::landmark_sites(&mut self);
        crate::structure::rings(&mut self);
        crate::structure::grid(&mut self);
        crate::network::grow(&mut self);
        crate::network::loops(&mut self);
        stage_done("streets");
        crate::compose::views(&mut self);
        stage_done("views");
        self.measure_centrality();
        stage_done("centrality");
        crate::lots::landmarks(&mut self);
        crate::lots::frame(&mut self);
        stage_done("landmarks");
        crate::structure::wall(&mut self);
        stage_done("wall");
        crate::lots::frontage(&mut self);
        crate::prune::prune(&mut self);
        crate::forms::bridges(&mut self);
        stage_done("lots");
        crate::enclosure::runs(&mut self);
        stage_done("enclosure");
        let style = self.style;
        style.furnish(&mut self);
        crate::lots::life(&mut self);
        stage_done("furnish");
        crate::network::after_town(&mut self);
        stage_done("after-town");
        crate::lots::later(&mut self);
        stage_done("later");
        self.finish()
    }

    fn finish(mut self) -> Planned {
        let plaza = self.plaza();
        // The graded ground's slopes, and the painted zones.
        let frame = self.land.frame();
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                let s = self.land.ground.slope(i, j);
                self.land.slope.set(i, j, s);
                let zone = self.paint.get(i, j);
                if zone != u8::MAX {
                    self.land.zones.set(i, j, zone);
                }
            }
        }
        let mut built = Grid::new(frame.nx, frame.nz, false);
        for (b, c) in built.data.iter_mut().zip(&self.claim.data) {
            *b = *c == Claim::Road as u8
                || *c == Claim::Plaza as u8
                || *c == Claim::View as u8
                || *c == Claim::Building as u8
                || *c == Claim::Garden as u8
                || *c == Claim::Front as u8
                || *c == Claim::Wall as u8;
        }
        self.holding = false;
        self.list_built();
        let mut later = self.later_index;
        later.sort_unstable();
        let index = self.built;
        let town = Bare {
            seed: self.seed,
            core: self.core,
            plaza,
            boundary: self.boundary,
            exits: self.exits,
            resources: self.sites,
            roads: self.roads,
            lots: self.lots,
            buildings: self.buildings,
            pieces: self.pieces,
            windows: self.windows,
            storeys: self.storeys,
            doors: self.doors,
            stairs: self.stairs,
            anchors: self.anchors,
            built,
            index,
            later,
        }
        .with_recipe(self.recipe.clone());
        let town = Settlement { hooks: self.hooks, ..town };
        Planned { land: self.land, town }
    }

    // ---- nodes ---------------------------------------------------------------------------------

    /// World `(x, z)` of a node.
    pub fn pos(&self, n: u32) -> [f32; 2] {
        let (i, j) = self.nodes.sample(n);
        self.land.frame().position(i, j)
    }

    /// The node nearest a world point.
    pub fn node_at(&self, x: f32, z: f32) -> u32 {
        let (i, j) = self.land.frame().nearest(x, z);
        let s = self.nodes.stride;
        let a = ((i + s / 2) / s).min(self.nodes.nx - 1);
        let b = ((j + s / 2) / s).min(self.nodes.nz - 1);
        self.nodes.node(a, b)
    }

    /// What `grid` (one of the land's) holds at a node.
    #[inline]
    fn at<T: Copy>(&self, grid: &Grid<T>, n: u32) -> T {
        grid.data[self.samples[n as usize] as usize]
    }

    /// Ground height at a node.
    pub fn height(&self, n: u32) -> f32 {
        self.at(&self.land.ground.heights, n)
    }

    /// Whether a node is under water.
    pub fn wet(&self, n: u32) -> bool {
        self.at(&self.land.hydrology.lake, n) != 0
    }

    pub fn slope(&self, n: u32) -> f32 {
        self.at(&self.land.slope, n)
    }

    pub fn claim_of(&self, n: u32) -> u8 {
        self.at(&self.claim, n)
    }

    /// The up to sixteen neighbours of a node, with the step's length in cells.
    pub fn neighbours(&self, n: u32) -> impl Iterator<Item = (u32, f32)> + use<> {
        self.steps(n).map(|(next, length, ..)| (next, length))
    }

    /// [`Planner::neighbours`], with each step's `(da, db)` in nodes.
    fn steps(&self, n: u32) -> impl Iterator<Item = (u32, f32, isize, isize)> + use<> {
        let (a, b) = self.nodes.coords(n);
        let (nx, nz) = (self.nodes.nx as isize, self.nodes.nz as isize);
        STEPS.into_iter().filter_map(move |(da, db, length)| {
            let (x, y) = (a as isize + da, b as isize + db);
            (x >= 0 && y >= 0 && x < nx && y < nz).then_some(((y * nx + x) as u32, length, da, db))
        })
    }

    /// The plaza as planned so far ([`crate::Plaza`]).
    pub fn plaza(&self) -> crate::Plaza {
        crate::Plaza {
            centre: [self.core[0], self.core[2]],
            half: self.recipe.core.plaza,
            head: self.head,
            mouth: self.recipe.core.mouth,
        }
    }

    /// How a road of kind `kind` runs square inside the town's edge, if it does
    /// ([`crate::recipe::Square`]): `(toll, turn)`. Only once the edge is planned.
    pub fn squared(&self, kind: &RoadKind) -> Option<(f32, f32)> {
        let s = self.recipe.structure.as_ref()?.square.as_ref()?;
        (self.boundary.is_some() && s.roads.contains(&kind.name)).then_some((s.toll, s.turn))
    }

    /// Straight distance between two nodes, metres.
    pub fn distance(&self, a: u32, b: u32) -> f32 {
        let (pa, pb) = (self.pos(a), self.pos(b));
        let (dx, dz) = (pa[0] - pb[0], pa[1] - pb[1]);
        (dx * dx + dz * dz).sqrt()
    }

    /// Whether a site `radius` across from its centre at `(x, z)`, keeping `clear` metres of open
    /// ground round it, stands clear of every landmark site and yard placed so far, each keeping
    /// its own clearance too (the larger of the two counts).
    pub fn clear_of_sites(&self, [x, z]: [f32; 2], radius: f32, clear: f32) -> bool {
        let yards = self.sites.iter().map(|s| {
            let r = &self.recipe.resources[s.resource as usize];
            ([s.x, s.z], s.radius + r.open, r.clear)
        });
        let landmarks = self.landmark_sites.iter().map(|&(l, at, _)| {
            let landmark = &self.recipe.landmarks[l];
            let a = &self.recipe.archetypes[self.recipe.archetype(&landmark.archetype).expect("validated")];
            (at, max(a.width[1], a.depth[1]) * 0.5, landmark.clear)
        });
        yards.chain(landmarks).all(|([sx, sz], r, c)| {
            let (dx, dz, apart) = (sx - x, sz - z, radius + r + max(clear, c));
            dx * dx + dz * dz >= apart * apart
        })
    }

    /// Straight distance from a node to the core, metres.
    pub fn from_core(&self, n: u32) -> f32 {
        let p = self.pos(n);
        let (dx, dz) = (p[0] - self.core[0], p[1] - self.core[2]);
        (dx * dx + dz * dz).sqrt()
    }

    /// Whether a node is far enough inside the map.
    pub fn inside(&self, n: u32, margin: f32) -> bool {
        let p = self.pos(n);
        let [x0, z0, x1, z1] = self.land.frame().bounds();
        p[0] >= x0 + margin && p[0] <= x1 - margin && p[1] >= z0 + margin && p[1] <= z1 - margin
    }

    // ---- searching -----------------------------------------------------------------------------

    /// What a step from `a` to `b` (`length` cells long) costs a road of kind `kind`, if it may
    /// take it.
    pub fn step_cost(&self, kind: &RoadKind, a: u32, b: u32, length: f32) -> Option<f32> {
        let d = self.nodes.cell * length;
        let mut cost = if self.wet(a) || self.wet(b) {
            d * kind.bridge_cost?
        } else {
            let g = (self.height(b) - self.height(a)).abs() / d;
            if g <= kind.max_grade {
                let t = g / kind.max_grade;
                d * (1.0 + kind.grade_cost * t * t)
            } else if kind.stairs.is_some_and(|s| g <= s) {
                d * kind.stairs_cost * (1.0 + g)
            } else {
                return None;
            }
        };
        if length > 1.0 {
            cost *= kind.diagonal;
        }
        if self.on_road[b as usize] != 0 {
            cost *= kind.reuse;
        }
        if let Some(t) = self.toll.get(b as usize) {
            cost += t;
        }
        Some(cost)
    }

    /// Cheapest ways from `sources` for a road of `kind`, until a node `goal` accepts is
    /// reached (returned) or everything within `limit` is. Nodes `passable` refuses are never
    /// entered (sources always are). A road that runs square ([`Planner::squared`]) pays inside
    /// the town's edge for heading off the axes and for every change of heading: its search
    /// keeps a state per heading it arrives at a node on.
    pub fn search(
        &self,
        kind: &RoadKind,
        sources: &[u32],
        goal: impl Fn(u32) -> bool,
        limit: f32,
        passable: impl Fn(u32) -> bool,
    ) -> (Search, Option<u32>) {
        let n = self.nodes.len();
        let squared = self.squared(kind);
        let states = if squared.is_some() { HEADINGS } else { 1 };
        let free = if squared.is_some() { FREE } else { 0 };
        let mut search = Search {
            cost: vec![f32::MAX; n],
            state_cost: vec![f32::MAX; n * states],
            from: vec![u32::MAX; n * states],
            states,
        };
        let mut front = Frontier::default();
        for &s in sources {
            let state = s as usize * states + free;
            if search.state_cost[state] != 0.0 {
                search.state_cost[state] = 0.0;
                search.cost[s as usize] = 0.0;
                front.put(0.0, state as u32);
            }
        }
        while let Some((state, cost)) = front.next(&search.state_cost) {
            let (node, at) = (state / states as u32, state as usize % states);
            if goal(node) {
                return (search, Some(node));
            }
            if cost > limit {
                break;
            }
            for (next, length, da, db) in self.steps(node) {
                let square = squared.filter(|_| self.inside[next as usize]).map(|tolls| (tolls, heading(da, db)));
                let next_state = next as usize * states + square.map_or(free, |(_, (h, _))| h);
                // No step costs less than nothing: what was reached for as little stands.
                if search.state_cost[next_state] <= cost || !passable(next) {
                    continue;
                }
                let Some(mut step) = self.step_cost(kind, node, next, length) else { continue };
                if let Some(((toll, turn), (h, off))) = square {
                    step += toll * off * self.nodes.cell * length;
                    if at != FREE && at != h {
                        step += turn;
                    }
                }
                let total = cost + step;
                if total < search.state_cost[next_state] {
                    search.state_cost[next_state] = total;
                    search.from[next_state] = state;
                    if total < search.cost[next as usize] {
                        search.cost[next as usize] = total;
                    }
                    front.put(total, next_state as u32);
                }
            }
        }
        (search, None)
    }

    /// Nodes on any road.
    pub fn road_nodes(&self) -> Vec<u32> {
        (0..self.nodes.len() as u32).filter(|&n| self.on_road[n as usize] != 0).collect()
    }

    /// Whether a road may pass a node: not through buildings or yards, nor across the plaza (roads
    /// leave it through its mouths) or the town's edge, its gates but along their roads (the land
    /// kept round the plaza is open).
    pub fn open_for_roads(&self, n: u32) -> bool {
        let c = self.claim_of(n);
        (!self.gateway[n as usize] || self.on_road[n as usize] != 0)
            && c != Claim::Building as u8
            && c != Claim::Plaza as u8
            && c != Claim::Yard as u8
            && c != Claim::Garden as u8
            && c != Claim::Front as u8
            && !on_edge(c)
    }

    /// Whether a node lies on the ground the town's wall keeps ([`crate::structure`]).
    pub fn on_edge(&self, n: u32) -> bool {
        on_edge(self.claim_of(n))
    }

    /// Which side of the town's edge a world point is on (inside, without an edge).
    pub fn side_at(&self, x: f32, z: f32) -> crate::recipe::Side {
        let inside = self.boundary.as_ref().is_none_or(|b| b.contains(x, z));
        if inside { crate::recipe::Side::Inside } else { crate::recipe::Side::Outside }
    }

    /// Which side of the town's edge node `n` is on.
    pub fn side_of(&self, n: u32) -> crate::recipe::Side {
        if self.inside[n as usize] { crate::recipe::Side::Inside } else { crate::recipe::Side::Outside }
    }

    /// Whether node `n` is on `side` of the town's edge: any side does where none is asked, and
    /// where the town has no edge (its structure found no line round its core) every side does.
    pub fn on_side(&self, side: Option<crate::recipe::Side>, n: u32) -> bool {
        side.is_none_or(|s| self.boundary.is_none() || self.side_of(n) == s)
    }

    /// [`Planner::on_side`] at a world point.
    pub fn on_side_at(&self, side: Option<crate::recipe::Side>, x: f32, z: f32) -> bool {
        side.is_none_or(|s| self.boundary.is_none() || self.side_at(x, z) == s)
    }

    /// Claim the free samples of a disc.
    pub fn claim_disc(&mut self, centre: [f32; 2], radius: f32, claim: Claim) {
        let frame = self.land.frame();
        let samples: Vec<(usize, usize)> =
            self.samples_in([centre[0] - radius, centre[1] - radius, centre[0] + radius, centre[1] + radius]).collect();
        for (i, j) in samples {
            let [x, z] = frame.position(i, j);
            let (dx, dz) = (x - centre[0], z - centre[1]);
            if dx * dx + dz * dz <= radius * radius && self.claim.get(i, j) == Claim::Free as u8 {
                self.claim.set(i, j, claim as u8);
            }
        }
    }

    /// Mark nodes as on road `road` and update every node's distance to the roads.
    pub fn mark_road(&mut self, road: u32, nodes: &[u32]) {
        let mut front = Frontier::default();
        for &n in nodes {
            if self.on_road[n as usize] == 0 {
                self.on_road[n as usize] = road + 1;
            }
            self.road_distance[n as usize] = 0.0;
            front.put(0.0, n);
        }
        // Relax outwards, only while distances shrink.
        while let Some((node, d)) = front.next(&self.road_distance) {
            for (next, length) in self.neighbours(node) {
                let total = d + self.nodes.cell * length;
                if total < self.road_distance[next as usize] {
                    self.road_distance[next as usize] = total;
                    front.put(total, next);
                }
            }
        }
    }

    /// How far from the core every node is along the roads (off them, `offroad` times as far).
    pub fn measure_centrality(&mut self) {
        let offroad = self.recipe.planning.offroad;
        let n = self.nodes.len();
        let mut cost = vec![f32::MAX; n];
        let mut front = Frontier::default();
        let core = self.node_at(self.core[0], self.core[2]);
        let plaza = self.recipe.core.plaza;
        for node in 0..n as u32 {
            if node == core || self.from_core(node) <= plaza {
                cost[node as usize] = 0.0;
                front.put(0.0, node);
            }
        }
        while let Some((node, c)) = front.next(&cost) {
            for (next, length) in self.neighbours(node) {
                if cost[next as usize] <= c {
                    continue;
                }
                let d = self.nodes.cell * length;
                let along = self.on_road[node as usize] != 0 && self.on_road[next as usize] != 0;
                let rate = if along {
                    1.0
                } else if self.wet(next) {
                    offroad * 2.0
                } else {
                    offroad
                };
                let total = c + d * rate;
                if total < cost[next as usize] {
                    cost[next as usize] = total;
                    front.put(total, next);
                }
            }
        }
        self.centrality = cost;
    }

    /// The wealth tier at a world point: how many of the composition's wealth bounds its
    /// centrality lies past (0: the richest).
    pub fn wealth_at(&self, x: f32, z: f32) -> u8 {
        let c = self.centrality_at(x, z);
        self.recipe.composition.wealth.iter().filter(|w| c > **w).count() as u8
    }

    /// Centrality at a world point (the nearest node's).
    pub fn centrality_at(&self, x: f32, z: f32) -> f32 {
        self.centrality[self.node_at(x, z) as usize]
    }

    // ---- claiming and grading --------------------------------------------------------------------

    /// The land samples whose positions lie in a world rectangle `[min x, min z, max x, max z]`.
    pub fn samples_in(&self, rect: [f32; 4]) -> impl Iterator<Item = (usize, usize)> + use<> {
        let frame = self.land.frame();
        let (i0, j0) = frame.nearest(rect[0], rect[1]);
        let (i1, j1) = frame.nearest(rect[2], rect[3]);
        (j0..=j1).flat_map(move |j| (i0..=i1).map(move |i| (i, j)))
    }

    /// Whether every sample in a rectangle is free (or one of `also`), dry unless `wet_ok`, and
    /// inside the map.
    pub fn rect_free(&self, rect: [f32; 4], also: &[Claim], wet_ok: bool) -> bool {
        let [x0, z0, x1, z1] = self.land.frame().bounds();
        if rect[0] < x0 + 1.0 || rect[1] < z0 + 1.0 || rect[2] > x1 - 1.0 || rect[3] > z1 - 1.0 {
            return false;
        }
        self.samples_in(rect).all(|(i, j)| {
            let c = self.claim.get(i, j);
            (c == Claim::Free as u8 || also.iter().any(|a| *a as u8 == c))
                && (wet_ok || self.land.hydrology.lake.get(i, j) == 0)
        })
    }

    /// Whether no sample in a rectangle is claimed as `claim`.
    pub fn rect_clear_of(&self, rect: [f32; 4], claim: Claim) -> bool {
        self.samples_in(rect).all(|(i, j)| self.claim.get(i, j) != claim as u8)
    }

    /// Claim every sample in a rectangle (only ever upgrading a claim).
    pub fn claim_rect(&mut self, rect: [f32; 4], claim: Claim) {
        let samples: Vec<(usize, usize)> = self.samples_in(rect).collect();
        for (i, j) in samples {
            if self.claim.get(i, j) < claim as u8 {
                self.claim.set(i, j, claim as u8);
            }
        }
    }

    /// Set the ground of a sample towards `height` with `weight` (0..1), if no grading has set it
    /// more firmly. Water is never graded.
    pub fn grade_sample(&mut self, i: usize, j: usize, height: f32, weight: f32) {
        if weight <= 0.0 || self.land.hydrology.lake.get(i, j) != 0 || weight <= self.graded.get(i, j) {
            return;
        }
        let old = self.land.ground.heights.get(i, j);
        self.land.ground.heights.set(i, j, old + (height - old) * weight);
        self.graded.set(i, j, weight);
        self.graded_by.set(i, j, self.grading);
    }

    /// Level a rectangle to `height`, blending back into the land over `blend` metres round it.
    pub fn grade_rect(&mut self, rect: [f32; 4], height: f32, blend: f32) {
        let grown = [rect[0] - blend, rect[1] - blend, rect[2] + blend, rect[3] + blend];
        let frame = self.land.frame();
        let samples: Vec<(usize, usize)> = self.samples_in(grown).collect();
        for (i, j) in samples {
            let [x, z] = frame.position(i, j);
            let dx = max(max(rect[0] - x, x - rect[2]), 0.0);
            let dz = max(max(rect[1] - z, z - rect[3]), 0.0);
            let d = (dx * dx + dz * dz).sqrt();
            let w = if d <= 0.0 { 1.0 } else { 1.0 - smoothstep(0.0, max(blend, 0.01), d) };
            self.grade_sample(i, j, height, w);
        }
    }

    /// Level a disc to `height`, blending over `blend` metres round it.
    pub fn grade_disc(&mut self, centre: [f32; 2], radius: f32, height: f32, blend: f32) {
        let r = radius + blend;
        let frame = self.land.frame();
        let samples: Vec<(usize, usize)> =
            self.samples_in([centre[0] - r, centre[1] - r, centre[0] + r, centre[1] + r]).collect();
        for (i, j) in samples {
            let [x, z] = frame.position(i, j);
            let (dx, dz) = (x - centre[0], z - centre[1]);
            let d = (dx * dx + dz * dz).sqrt();
            let w = if d <= radius { 1.0 } else { 1.0 - smoothstep(radius, r, d) };
            self.grade_sample(i, j, height, w);
        }
    }

    /// The lowest, highest and mean ground over the dry samples of a rectangle, and the share
    /// and greatest depth of water in it: `(low, high, mean, wet share, deepest water, water level)`.
    pub fn ground_under(&self, rect: [f32; 4]) -> GroundUnder {
        let mut g = GroundUnder { low: f32::MAX, high: f32::MIN, mean: 0.0, wet: 0.0, deep: 0.0, level: f32::MIN };
        let (mut count, mut dry) = (0.0f32, 0.0f32);
        let samples: Vec<(usize, usize)> = self.samples_in(rect).collect();
        for (i, j) in samples {
            let h = self.land.ground.heights.get(i, j);
            count += 1.0;
            let lake = self.land.hydrology.lake.get(i, j);
            if lake != 0 {
                let level = self.land.hydrology.lakes[lake as usize - 1].level;
                g.wet += 1.0;
                g.deep = max(g.deep, level - h);
                g.level = max(g.level, level);
            } else {
                dry += 1.0;
                g.mean += h;
            }
            g.low = min(g.low, h);
            g.high = max(g.high, h);
        }
        if count > 0.0 {
            g.wet /= count;
        }
        if dry > 0.0 {
            g.mean /= dry;
        } else {
            g.mean = g.low;
        }
        g
    }

    /// Paint a sample with a zone (by name; nothing if the recipe paints none there).
    pub fn paint_sample(&mut self, i: usize, j: usize, zone: Option<u8>) {
        if let Some(z) = zone
            && self.land.hydrology.lake.get(i, j) == 0
        {
            self.paint.set(i, j, z);
        }
    }

    /// The land zone a paint name refers to.
    pub fn zone(&self, name: &Option<String>) -> Option<u8> {
        name.as_ref().and_then(|n| self.land.recipe.zone(n)).map(|z| z as u8)
    }

    // ---- what is built -------------------------------------------------------------------------

    /// Start a building: returns its index; pieces, hooks, storeys, doors, stairs and windows
    /// pushed until [`Planner::end`] are its (each a range of the town's list).
    pub fn begin(&mut self, what: crate::What, lot: u32, origin: [f32; 3], facing: u8) -> u32 {
        let index = self.buildings.len() as u32;
        let stable = {
            let mut h = Fnv64::default();
            let (kind, which) = match what {
                crate::What::Archetype(a) => (0u8, a as u32),
                crate::What::Bridge(r) => (1, r),
                crate::What::Item(i) => (2, i as u32),
                crate::What::Enclosure(r) => (3, r),
                crate::What::Garden(a) => (4, a as u32),
                crate::What::Wall(n) => (5, n),
            };
            h.write(&[kind]);
            h.write(&which.to_le_bytes());
            for v in [origin[0], origin[2]] {
                // A decimetre grid: a building that moved less than that is the same building.
                h.write(&((v * 10.0).floor() as i32).to_le_bytes());
            }
            h.write(&[facing]);
            h.finish()
        };
        self.buildings.push(Building {
            what,
            lot,
            origin,
            facing,
            floors: 0,
            purpose: crate::Purpose::None,
            bounds: Aabb { min: Vec3::new(f32::MAX, f32::MAX, f32::MAX), max: Vec3::new(f32::MIN, f32::MIN, f32::MIN) },
            pieces: self.pieces.len() as u32..self.pieces.len() as u32,
            hooks: self.hooks.len() as u32..self.hooks.len() as u32,
            storeys: self.storeys.len() as u32..self.storeys.len() as u32,
            doors: self.doors.len() as u32..self.doors.len() as u32,
            stairs: self.stairs.len() as u32..self.stairs.len() as u32,
            windows: self.windows.len() as u32..self.windows.len() as u32,
            plot: None,
            stable,
            held: None,
        });
        index
    }

    /// Finish the building begun last: its ranges and bounds, and what is built is asked about
    /// its pieces and doorways from now on. A building with neither pieces nor hooks is dropped
    /// (returns false).
    pub fn end(&mut self) -> bool {
        let b = self.buildings.len() - 1;
        let start_piece = self.buildings[b].pieces.start as usize;
        let start_hook = self.buildings[b].hooks.start as usize;
        debug_assert!(
            self.holding || self.listed as usize == start_piece,
            "every piece is built in a building, after the last one"
        );
        debug_assert!(
            self.storeys[self.buildings[b].storeys.start as usize..].iter().all(|s| s.building == b as u32)
                && self.doors[self.buildings[b].doors.start as usize..].iter().all(|d| d.building == b as u32)
                && self.stairs[self.buildings[b].stairs.start as usize..].iter().all(|s| s.building == b as u32),
            "its rooms, doors and stairs are its own"
        );
        if self.pieces.len() == start_piece && self.hooks.len() == start_hook {
            let gone = self.buildings.pop().expect("begun");
            self.storeys.truncate(gone.storeys.start as usize);
            self.doors.truncate(gone.doors.start as usize);
            self.stairs.truncate(gone.stairs.start as usize);
            self.windows.truncate(gone.windows.start as usize);
            debug_assert!(self.doors_listed <= self.doors.len(), "a dropped building's doors are unlisted");
            return false;
        }
        debug_assert!(self.pieces[start_piece..].iter().all(|p| p.building == b as u32), "its pieces are its own");
        let (storeys, doors, stairs, windows) =
            (self.storeys.len() as u32, self.doors.len() as u32, self.stairs.len() as u32, self.windows.len() as u32);
        let building = &mut self.buildings[b];
        building.storeys.end = storeys;
        building.doors.end = doors;
        building.stairs.end = stairs;
        building.windows.end = windows;
        let mut bounds = building.bounds;
        for p in &self.pieces[start_piece..] {
            bounds.min = bounds.min.min(p.hull.bounds.min);
            bounds.max = bounds.max.max(p.hull.bounds.max);
        }
        if self.pieces.len() == start_piece {
            let o = Vec3::from_array(building.origin);
            bounds = Aabb { min: o, max: o };
        }
        building.bounds = bounds;
        building.pieces.end = self.pieces.len() as u32;
        building.hooks.end = self.hooks.len() as u32;
        self.list_built();
        true
    }

    /// Add `pieces` and `hooks` to building `building`, the last one finished (a terrace's
    /// retaining walls, a court's walls, a landing to a pier): its bounds and ranges grow, and
    /// what is built is asked about them from now on.
    pub fn append(&mut self, building: u32, pieces: Vec<Piece>, hooks: Vec<Hook>) {
        debug_assert_eq!(building as usize, self.buildings.len() - 1, "only the last building finished grows");
        debug_assert!(pieces.iter().all(|p| p.building == building), "a building's pieces are its own");
        let b = &mut self.buildings[building as usize];
        debug_assert_eq!(b.pieces.end as usize, self.pieces.len(), "the last building finished ends the pieces");
        for piece in &pieces {
            b.bounds.min = b.bounds.min.min(piece.hull.bounds.min);
            b.bounds.max = b.bounds.max.max(piece.hull.bounds.max);
        }
        b.pieces.end += pieces.len() as u32;
        b.hooks.end += hooks.len() as u32;
        self.pieces.extend(pieces);
        self.hooks.extend(hooks);
        self.list_built();
    }

    /// List the pieces and doorways recorded since they were last listed in what
    /// [`Planner::hits_built`] and [`Planner::in_doorway`] ask.
    fn list_built(&mut self) {
        if self.holding {
            return;
        }
        for (i, p) in self.pieces.iter().enumerate().skip(self.listed as usize) {
            self.built.add(i as u32, &p.hull.bounds);
        }
        self.listed = self.pieces.len() as u32;
        for (k, d) in self.doors.iter().enumerate().skip(self.doors_listed) {
            self.doorways.add(k as u32, &way_out(d));
        }
        self.doors_listed = self.doors.len();
    }

    /// Whether what is built is listed as far as the buildings finished so far (every piece
    /// before the building being built): what the questions about it hold to.
    fn listed_all(&self) -> bool {
        self.holding || self.listed == self.buildings.last().map_or(0, |b| b.pieces.end)
    }
}

/// Whether a claim is the town's edge's (its wall's band).
pub fn on_edge(c: u8) -> bool {
    c == Claim::Wall as u8
}

/// Where a body walks out of a doorway: its opening and 1.6 m out of it.
fn way_out(d: &crate::Door) -> Aabb {
    let out = d.opening.translated(d.out * 1.6);
    Aabb { min: d.opening.min.min(out.min), max: d.opening.max.max(out.max) }
}

impl Planner<'_> {
    /// Whether a box reaches into a piece of a building already finished (more than a
    /// sliver): how what reaches out of a footprint (eaves, balconies, lamps) keeps out of
    /// what stands beside it.
    pub fn hits_built(&self, region: &Aabb) -> bool {
        self.hits_other(region, u32::MAX)
    }

    /// Whether a hull reaches into a piece of a building already finished by more than a
    /// sliver (separated by a face of either: conservative where only edges part them).
    pub fn hull_hits_built(&self, hull: &crate::Hull) -> bool {
        self.hull_hits_built_but(hull, |_| false)
    }

    /// [`Planner::hull_hits_built`], passing over the pieces `pass` says.
    pub fn hull_hits_built_but(&self, hull: &crate::Hull, pass: impl Fn(&crate::Piece) -> bool) -> bool {
        const SLIVER: f32 = 0.01;
        debug_assert!(self.listed_all(), "what is built is listed");
        // Its corners and faces, once a piece's box overlaps it.
        let mut sides: Option<(Vec<Vec3>, Vec<crate::Plane>)> = None;
        self.built.any_near(&hull.bounds, |i| {
            let p = &self.pieces[i as usize];
            if p.building == self.twin || !p.hull.bounds.overlaps(&hull.bounds) || pass(p) {
                return false;
            }
            let (corners, planes) = sides.get_or_insert_with(|| (hull.corners(), hull.planes().collect()));
            let theirs = p.hull.corners();
            let apart = planes.iter().any(|pl| theirs.iter().all(|q| pl.distance(*q) > -SLIVER))
                || p.hull.planes().any(|pl| corners.iter().all(|q| pl.distance(*q) > -SLIVER));
            !apart
        })
    }

    /// Whether a box stands where a body walks out of a door of a building other than `except`
    /// (1.6 m out of it).
    pub fn in_doorway(&self, region: &Aabb, except: u32) -> bool {
        let hit = |k: usize| {
            let d = &self.doors[k];
            d.building != except && d.building != self.twin && region.overlaps(&way_out(d))
        };
        // While held forms are built, only the one being built has doors not yet listed that
        // count (the forms built before it may never stand).
        let built = self.buildings.len() as u32;
        let unlisted =
            (self.doors_listed..self.doors.len()).filter(|&k| !self.holding || self.doors[k].building + 1 == built);
        self.doorways.any_near(region, |k| hit(k as usize)) || unlisted.into_iter().any(hit)
    }

    /// [`Planner::hits_built`], leaving out building `except`.
    pub fn hits_other(&self, region: &Aabb, except: u32) -> bool {
        self.hits_built_of(region, |p| p.building != except)
    }

    /// [`Planner::hits_built`], of the pieces `pick` says alone.
    pub fn hits_built_of(&self, region: &Aabb, pick: impl Fn(&crate::Piece) -> bool) -> bool {
        const SLIVER: f32 = 0.01;
        let shrunk = Aabb {
            min: region.min + Vec3::new(SLIVER, SLIVER, SLIVER),
            max: region.max - Vec3::new(SLIVER, SLIVER, SLIVER),
        };
        if shrunk.min.x >= shrunk.max.x || shrunk.min.y >= shrunk.max.y || shrunk.min.z >= shrunk.max.z {
            return false;
        }
        debug_assert!(self.listed_all(), "what is built is listed");
        self.built.any_near(&shrunk, |i| {
            let p = &self.pieces[i as usize];
            p.building != self.twin && pick(p) && p.hull.overlaps(&shrunk)
        })
    }
}

/// The ground under a footprint ([`Planner::ground_under`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundUnder {
    pub low: f32,
    pub high: f32,
    /// Over the dry samples (the lowest, when all are wet).
    pub mean: f32,
    /// Share of samples under water, 0..1.
    pub wet: f32,
    /// Deepest water, metres.
    pub deep: f32,
    /// The highest water level over it (`f32::MIN`: none).
    pub level: f32,
}
