//! The way a sound takes to the listener: straight, through a wall, past an edge, or round one or
//! two corners through the openings it finds.
//!
//! - **The answer** ([`Way`], `Copy`): how much the way takes away (`muffle`: 0 nothing, 1 all a
//!   wall can), the point it seems to come from (`via`: the first opening or corner it comes
//!   round, none for where the sound is) and how many metres longer it is than the straight line.
//!   [`spatial::hear`](crate::spatial::hear) pans by its direction, fades and dulls by its length;
//!   the director delays a sound that travels by what it adds, and eases every voice towards a
//!   new answer, so nothing jumps when a corner is passed.
//! - **What the game knows** ([`Surroundings`]): whether a straight line is clear (and how much
//!   stands in it), how far a ray goes, and the **openings** it knows exactly ([`Opening`]: a
//!   doorway, an opened window, a hole a blast left, a stairwell; each the box of the hole and
//!   the room it opens into, if it knows one). Openings cost no ray.
//! - **Past an edge**: a line that is not clear is tried again from three points beside the
//!   listener (left, right, over: [`AROUND`] out); each that gets by gives back a share of the
//!   wall's muffle ([`Hearing::edge`]): a trunk or a post takes little, the end of a wall some.
//! - **Round corners**: the openings near (one, or two in turn: out of the listener's room, into
//!   the sound's), and the edges a **ring** of rays round the listener finds (where the next ray
//!   of the ring goes much further, [`JUMP`]) and rings round each of those find in turn: what
//!   no plan knows (a cave, dug ground, a blast hole, a hillside). Each way is weighed by how
//!   loud and clear it would arrive (quietened and dulled by its muffle, faded by its length:
//!   [`REF`]), each corner taking
//!   [`Hearing::corner`] and more as the way bends there, [`Hearing::bend`]) against going
//!   through; the strongest whose legs are clear is the way. The way taken before counts
//!   [`Hearing::keep`] stronger, so two ways about equal do not flutter.
//! - **Its cost is held**: the search spends line tests from the director's budget a frame
//!   ([`Settings::occlusion_lines`](crate::Settings::occlusion_lines)), at most [`SEARCH`] each;
//!   the ring casts [`Settings::ring_rays`](crate::Settings::ring_rays) a frame, and only while
//!   a voice worth it is behind something no opening leads round, the space is not open (the
//!   probe says how open) and the listener is in no room a plan knows. Openings are asked for
//!   again only as the listener moves or every [`GATHER_SECONDS`]. Nothing is allocated per frame.

use integra_math::vec;
use serde::Deserialize;

/// Rays in a ring.
pub const RING: usize = 48;
/// Metres a ring's rays look.
pub const RING_REACH: f32 = 30.0;
/// Where the next ray of a ring goes this many metres further, there is an edge.
pub const JUMP: f32 = 1.2;
/// How far past an edge (metres) the way round it is taken.
pub const PAST: f32 = 0.7;
/// Edges kept round the listener, and round each of those.
pub const EDGES: usize = 4;
/// The least metres between an edge and one found round it: a second corner beside the first
/// adds nothing.
pub const APART: f32 = 2.0;
/// Openings kept round the listener (the nearest), and how far round it they are asked for
/// (metres).
pub const OPENINGS: usize = 64;
pub const OPENINGS_REACH: f32 = 40.0;
/// Openings are asked for again once the listener moved this many metres, or after this many
/// seconds (a window opened, a wall broken).
pub const GATHER_METRES: f32 = 2.0;
pub const GATHER_SECONDS: f64 = 0.4;
/// A ring is cast again from the start once the listener moved this many metres from where it
/// was cast, or after this many seconds.
pub const RECAST_METRES: f32 = 0.6;
pub const RECAST_SECONDS: f64 = 1.0;
/// How far beside the listener (metres) the lines past an obstacle's edges start.
pub const AROUND: f32 = 1.1;
/// Line tests one search for a way round may spend, at most.
pub const SEARCH: usize = 8;
/// How far inside a hole's edges its way through is kept (metres, at most half its size).
pub const INSIDE: f32 = 0.3;
/// Metres added to a way's length when ways are weighed: how loud it arrives goes as
/// `1 / (REF + metres)`.
pub const REF: f32 = 4.0;
/// Closer than this (metres) a sound is heard as it is.
pub const CLOSE: f32 = 0.8;
/// Radians a second at most that the direction a voice seems to come from turns as its way
/// changes (besides the exponential glide): about 5.7° a frame at 60 frames a second.
pub const TURN: f32 = 6.0;
/// How far out (metres) a direction still turning is put: far enough that the listener's own
/// steps do not turn it.
const TURNING: f32 = 1000.0;
/// How far outside a hole's faces its way's points are taken (metres).
const NUDGE: f32 = 0.02;
/// Metres within which a way's corner is the last answer's corner.
const SAME: f32 = 1.0;
/// Openings tried on each side of a way round two of them.
const PAIRS: usize = 6;
/// Ways weighed in one search at most.
const CANDIDATES: usize = OPENINGS + EDGES + PAIRS * PAIRS + EDGES * EDGES + EDGES * PAIRS;

/// A box: its least and greatest corners.
pub type Bounds = [[f32; 3]; 2];

/// How a sound reaches the listener (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    /// How much it takes away: 0 nothing, 1 all a wall can (dulled by up to
    /// [`OCCLUSION_OCTAVES`](crate::spatial::OCCLUSION_OCTAVES), quietened by up to
    /// [`OCCLUSION_LOSS`](crate::spatial::OCCLUSION_LOSS)).
    pub muffle: f32,
    /// Where it seems to come from: the first opening or corner it comes round, or none: from
    /// where it is.
    pub via: Option<[f32; 3]>,
    /// Metres it is longer than the straight line.
    pub longer: f32,
}

impl Way {
    /// Nothing in the way.
    pub const OPEN: Way = Way { muffle: 0.0, via: None, longer: 0.0 };

    /// Straight through what takes `muffle` away.
    pub const fn through(muffle: f32) -> Way {
        Way { muffle, via: None, longer: 0.0 }
    }

    /// Where a sound at `at` seems to come from.
    pub fn from(&self, at: [f32; 3]) -> [f32; 3] {
        self.via.unwrap_or(at)
    }
}

/// An opening a game knows exactly (a doorway, an opened window, a hole, a stairwell): the box of
/// the hole (its thinnest side the way through) and the room it opens into, if it knows one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    pub hole: Bounds,
    pub room: Option<Bounds>,
}

impl Opening {
    /// The axis through it (its thinnest), and the middle of the hole along it.
    fn axis(&self) -> (usize, f32) {
        let [lo, hi] = self.hole;
        let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let k = if size[0] <= size[1] && size[0] <= size[2] {
            0
        } else if size[1] <= size[2] {
            1
        } else {
            2
        };
        (k, (lo[k] + hi[k]) * 0.5)
    }

    /// Whether `a` and `b` are on its two sides.
    pub fn between(&self, a: [f32; 3], b: [f32; 3]) -> bool {
        let (k, mid) = self.axis();
        (a[k] - mid) * (b[k] - mid) < 0.0
    }

    /// The way through it from `a` to `b`: where the line between them crosses its middle, kept
    /// [`INSIDE`] its edges, taken just outside each of its faces (the one towards `a` first),
    /// so neither leg of a steep way clips its jambs.
    pub fn corner(&self, a: [f32; 3], b: [f32; 3]) -> Corner {
        let p = self.through(a, b);
        let (k, mid) = self.axis();
        let [lo, hi] = self.hole;
        let (near, far) = if a[k] < mid { (lo[k] - NUDGE, hi[k] + NUDGE) } else { (hi[k] + NUDGE, lo[k] - NUDGE) };
        let (mut enter, mut leave) = (p, p);
        enter[k] = near;
        leave[k] = far;
        Corner { enter, leave }
    }

    /// Where the line from `a` to `b` crosses its middle, kept [`INSIDE`] its edges.
    pub fn through(&self, a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        let (k, mid) = self.axis();
        let across = b[k] - a[k];
        let t = if across.abs() > 1e-4 { ((mid - a[k]) / across).clamp(0.0, 1.0) } else { 0.5 };
        let mut p = vec::lerp(a, b, t);
        p[k] = mid;
        let [lo, hi] = self.hole;
        for j in (0..3).filter(|&j| j != k) {
            let keep = INSIDE.min((hi[j] - lo[j]) * 0.5);
            // Not `clamp`: rounding may cross the two bounds at the middle of a narrow hole.
            p[j] = p[j].min(hi[j] - keep).max(lo[j] + keep);
        }
        p
    }
}

/// Whether `p` is in box `b`.
pub fn inside(b: &Bounds, p: [f32; 3]) -> bool {
    (0..3).all(|k| p[k] >= b[0][k] && p[k] <= b[1][k])
}

/// How far `p` is from box `b` (0 within it).
pub fn distance_to(b: &Bounds, p: [f32; 3]) -> f32 {
    let d: [f32; 3] = std::array::from_fn(|k| (b[0][k] - p[k]).max(p[k] - b[1][k]).max(0.0));
    vec::length(d)
}

/// What a game knows of the space sounds cross (see the module docs).
pub trait Surroundings {
    /// How much stands in the way of sound on the straight line from `from` (the listener's side)
    /// to `to` (the sound's): 0 nothing, 1 walls (scaled by [`Hearing::wall`]).
    fn line(&mut self, from: [f32; 3], to: [f32; 3]) -> f32;

    /// How far along `direction` (unit) from `from` a ray first strikes something, within
    /// `reach`, if it does: the space's probe and the ring that finds openings no plan knows.
    fn ray(&mut self, _from: [f32; 3], _direction: [f32; 3], _reach: f32) -> Option<f32> {
        None
    }

    /// The openings it knows within `reach` of `around`, each told to `each`.
    fn openings(&mut self, _around: [f32; 3], _reach: f32, _each: &mut dyn FnMut(Opening)) {}

    /// Where the way to a sound placed at `at` is found from: a game whose sounds are placed on
    /// what they strike (a foot on a floor, a blow on the ground) lifts them off it, so a line to
    /// one does not end in it. `at` itself by default.
    fn source(&mut self, at: [f32; 3]) -> [f32; 3] {
        at
    }
}

/// Nothing in the way of anything (no world: the menus, a test).
pub struct Clear;

impl Surroundings for Clear {
    fn line(&mut self, _: [f32; 3], _: [f32; 3]) -> f32 {
        0.0
    }
}

/// Straight lines only, as a closure answers them: no rays, no openings.
pub struct Lines<F: FnMut([f32; 3], [f32; 3]) -> f32>(pub F);

impl<F: FnMut([f32; 3], [f32; 3]) -> f32> Surroundings for Lines<F> {
    fn line(&mut self, from: [f32; 3], to: [f32; 3]) -> f32 {
        (self.0)(from, to)
    }
}

/// How walls and ways take sound away: a game's data (a [`Library`](crate::Library)'s
/// `hearing`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hearing {
    /// How much a wall takes away (of what [`Way::muffle`] can), where no way round is better.
    pub wall: f32,
    /// The share of a wall's muffle each free line past its edge gives back (left, right, over).
    pub edge: f32,
    /// What each corner of a way takes away, and more for each right angle the way bends there.
    pub corner: f32,
    pub bend: f32,
    /// How much louder another way must arrive to be taken instead of the one taken before.
    pub keep: f32,
}

impl Default for Hearing {
    fn default() -> Self {
        Hearing { wall: 0.75, edge: 0.3, corner: 0.08, bend: 0.14, keep: 0.2 }
    }
}

impl Hearing {
    /// What a corner come into at `enter` from `from` and left at `leave` for `to` takes.
    fn corner(&self, from: [f32; 3], enter: [f32; 3], leave: [f32; 3], to: [f32; 3]) -> f32 {
        let a = vec::normalize_or_zero(vec::sub(enter, from));
        let b = vec::normalize_or_zero(vec::sub(to, leave));
        let angle = vec::dot(a, b).clamp(-1.0, 1.0).acos();
        self.corner + self.bend * angle / std::f32::consts::FRAC_PI_2
    }
}

/// How loud and how clear a way arrives, to weigh ways by: quietened and dulled by what it takes
/// away, faded by its length.
fn strength(muffle: f32, metres: f32) -> f32 {
    let m = muffle.clamp(0.0, 1.0);
    (1.0 - crate::spatial::OCCLUSION_LOSS * m) * (1.0 - 0.8 * m) / (REF + metres)
}

/// Rays round one point, level, cast a few at a time.
#[derive(Clone, Copy, Debug)]
struct Ring {
    at: [f32; 3],
    hits: [f32; RING],
    cast: usize,
}

impl Ring {
    const NONE: Ring = Ring { at: [0.0; 3], hits: [RING_REACH; RING], cast: 0 };

    fn at(at: [f32; 3]) -> Ring {
        Ring { at, ..Ring::NONE }
    }

    fn direction(i: usize) -> [f32; 3] {
        let a = i as f32 * std::f32::consts::TAU / RING as f32;
        [a.cos(), 0.0, a.sin()]
    }

    fn done(&self) -> bool {
        self.cast >= RING
    }

    fn cast_one(&mut self, world: &mut dyn Surroundings) {
        let i = self.cast;
        let hit = world.ray(self.at, Ring::direction(i), RING_REACH).filter(|d| d.is_finite()).unwrap_or(RING_REACH);
        self.hits[i] = hit.clamp(0.0, RING_REACH);
        self.cast += 1;
    }

    /// Points just past the edges it saw at least `apart` metres from where it was cast, into
    /// `out`, those giving the shortest way on to one of `toward` first (the sounds no way round
    /// was found for), else the widest; how many.
    fn edges(&self, out: &mut [[f32; 3]; EDGES], toward: &[[f32; 3]], apart: f32) -> usize {
        let mut best = [(f32::INFINITY, [0.0f32; 3]); EDGES];
        let mut n = 0;
        for i in 0..RING {
            let next = (i + 1) % RING;
            let (a, b) = (self.hits[i], self.hits[next]);
            let (short, long, way) = if a < b { (a, b, next) } else { (b, a, i) };
            let jump = long - short;
            if jump <= JUMP || short + PAST < apart {
                continue;
            }
            let point = vec::add(self.at, vec::scale(Ring::direction(way), short + PAST));
            let on = toward.iter().map(|&t| vec::distance(point, t)).fold(f32::INFINITY, f32::min);
            let score = if on.is_finite() { short + PAST + on } else { -jump };
            // Kept best first, at most `EDGES`.
            let mut k = n.min(EDGES - 1);
            if n == EDGES && best[k].0 <= score {
                continue;
            }
            while k > 0 && best[k - 1].0 > score {
                best[k] = best[k - 1];
                k -= 1;
            }
            best[k] = (score, point);
            n = (n + 1).min(EDGES);
        }
        for (o, (_, p)) in out.iter_mut().zip(&best[..n]) {
            *o = *p;
        }
        n
    }
}

/// A corner of a way: where it is come into and left (the two faces of a hole; one point at an
/// edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub enter: [f32; 3],
    pub leave: [f32; 3],
}

impl Corner {
    /// A corner at one point (an edge a ring found).
    pub const fn at(p: [f32; 3]) -> Corner {
        Corner { enter: p, leave: p }
    }
}

/// A way round weighed in a search: its corners (one or two), its length, what it takes away.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    corners: [Corner; 2],
    count: usize,
    metres: f32,
    muffle: f32,
    strength: f32,
}

/// What a way from `ear` round `corners` to `at` takes away, and its metres.
fn path(hearing: &Hearing, ear: [f32; 3], corners: &[Corner], at: [f32; 3]) -> (f32, f32) {
    let (mut muffle, mut metres) = (0.0, 0.0);
    let mut from = ear;
    for (i, c) in corners.iter().enumerate() {
        let next = corners.get(i + 1).map_or(at, |n| n.enter);
        metres += vec::distance(from, c.enter) + vec::distance(c.enter, c.leave);
        muffle += hearing.corner(from, c.enter, c.leave, next);
        from = c.leave;
    }
    (muffle, metres + vec::distance(from, at))
}

/// What a director knows of the ways round (see the module docs): the openings near the
/// listener, the ring round it and round the edges it found, and what this frame spent.
#[derive(Clone, Debug)]
pub struct Ways {
    openings: Vec<Opening>,
    /// Where and when the openings were last asked for.
    gathered: Option<([f32; 3], f64)>,
    /// The ring round the listener, and when it was begun.
    near: Ring,
    begun: f64,
    edges: [[f32; 3]; EDGES],
    edge_count: usize,
    /// A ring round each edge, and the edges each found.
    rings: [Ring; EDGES],
    beyond: [[[f32; 3]; EDGES]; EDGES],
    beyond_count: [usize; EDGES],
    /// 0: the listener's ring is being cast; 1 + i: edge i's.
    stage: usize,
    candidates: Vec<Candidate>,
    /// Rays and line tests spent this frame, openings asked for this frame.
    pub(crate) rays: usize,
    pub(crate) lines: usize,
    pub(crate) gathers: usize,
}

impl Default for Ways {
    fn default() -> Self {
        Ways {
            openings: Vec::with_capacity(OPENINGS),
            gathered: None,
            near: Ring::NONE,
            begun: f64::NEG_INFINITY,
            edges: [[0.0; 3]; EDGES],
            edge_count: 0,
            rings: [Ring::NONE; EDGES],
            beyond: [[[0.0; 3]; EDGES]; EDGES],
            beyond_count: [0; EDGES],
            stage: 0,
            candidates: Vec::with_capacity(CANDIDATES),
            rays: 0,
            lines: 0,
            gathers: 0,
        }
    }
}

impl Ways {
    /// Start over (another place).
    pub fn reset(&mut self) {
        self.openings.clear();
        self.gathered = None;
        self.near = Ring::NONE;
        self.begun = f64::NEG_INFINITY;
        self.edge_count = 0;
        self.beyond_count = [0; EDGES];
        self.stage = 0;
    }

    pub(crate) fn frame(&mut self) {
        self.rays = 0;
        self.lines = 0;
        self.gathers = 0;
    }

    /// The openings known near the listener now.
    pub fn openings(&self) -> &[Opening] {
        &self.openings
    }

    /// The edges the ring round the listener found last.
    pub fn edges(&self) -> &[[f32; 3]] {
        &self.edges[..self.edge_count]
    }

    /// What the ring round edge `i` found past it.
    pub fn beyond(&self, i: usize) -> &[[f32; 3]] {
        &self.beyond[i][..self.beyond_count[i]]
    }

    /// The room a plan knows `p` to be in, if any.
    fn room_of(&self, p: [f32; 3]) -> Option<Bounds> {
        self.openings.iter().filter_map(|o| o.room).find(|r| inside(r, p))
    }

    /// Whether the listener at `ear` is in a room a plan knows.
    pub(crate) fn in_room(&self, ear: [f32; 3]) -> bool {
        self.room_of(ear).is_some()
    }

    /// Ask `world` for the openings round `ear` again if the listener moved or a while passed.
    pub(crate) fn gather(&mut self, world: &mut dyn Surroundings, ear: [f32; 3], clock: f64) {
        if self
            .gathered
            .is_some_and(|(at, when)| vec::distance(at, ear) < GATHER_METRES && clock - when < GATHER_SECONDS)
        {
            return;
        }
        self.gathered = Some((ear, clock));
        self.gathers += 1;
        let openings = &mut self.openings;
        openings.clear();
        world.openings(ear, OPENINGS_REACH, &mut |o| {
            let d = distance_to(&o.hole, ear);
            if d > OPENINGS_REACH || !o.hole.iter().flatten().all(|c| c.is_finite()) {
                return;
            }
            if openings.len() < OPENINGS {
                openings.push(o);
                return;
            }
            // Full: the farthest makes way for a nearer one.
            let (far, farthest) = openings
                .iter()
                .enumerate()
                .map(|(i, o)| (i, distance_to(&o.hole, ear)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .expect("full");
            if d < farthest {
                openings[far] = o;
            }
        });
    }

    /// Cast up to `rays` more of the rings (their edges ranked by the ways they give on to
    /// `toward`, the sounds no way round was found for): round the listener at `ear`, then round
    /// each edge it found, then again from where the listener is once it moved away or a while passed (the
    /// edges found before count meanwhile). A listener that ran far from the edges being looked
    /// round starts again from its own ring.
    pub(crate) fn look(
        &mut self,
        world: &mut dyn Surroundings,
        ear: [f32; 3],
        clock: f64,
        rays: usize,
        toward: &[[f32; 3]],
    ) {
        let mut left = rays;
        if self.stage > 0 && vec::distance(self.near.at, ear) > RECAST_METRES * 4.0 {
            self.near = Ring::NONE;
            self.stage = 0;
        }
        while left > 0 {
            if self.stage == 0 {
                if self.near.cast == 0 {
                    self.near = Ring::at(ear);
                    self.begun = clock;
                }
                self.near.cast_one(world);
                left -= 1;
                self.rays += 1;
                if self.near.done() {
                    self.found_edges(toward);
                    self.stage = 1;
                }
            } else if self.stage <= self.edge_count {
                let i = self.stage - 1;
                let ring = &mut self.rings[i];
                ring.cast_one(world);
                left -= 1;
                self.rays += 1;
                if ring.done() {
                    self.beyond_count[i] = ring.edges(&mut self.beyond[i], toward, APART);
                    self.stage += 1;
                }
            } else if vec::distance(self.near.at, ear) > RECAST_METRES || clock - self.begun > RECAST_SECONDS {
                self.near = Ring::NONE;
                self.stage = 0;
            } else {
                break;
            }
        }
    }

    /// The listener's ring is cast: its edges become the corners known, each keeping what was
    /// seen beyond the old edge nearest it until its own ring is cast.
    fn found_edges(&mut self, toward: &[[f32; 3]]) {
        let mut edges = [[0.0; 3]; EDGES];
        let n = self.near.edges(&mut edges, toward, 0.0);
        let mut beyond = [[[0.0; 3]; EDGES]; EDGES];
        let mut beyond_count = [0; EDGES];
        for (i, &e) in edges[..n].iter().enumerate() {
            let old = (0..self.edge_count)
                .map(|j| (j, vec::distance(self.edges[j], e)))
                .filter(|&(_, d)| d < 2.0)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((j, _)) = old {
                beyond[i] = self.beyond[j];
                beyond_count[i] = self.beyond_count[j];
            }
            self.rings[i] = Ring::at(e);
        }
        self.edges = edges;
        self.edge_count = n;
        self.beyond = beyond;
        self.beyond_count = beyond_count;
    }

    /// The way from `ear` to a sound at `at` whose straight line is not clear (`blocked`, as
    /// [`Surroundings::line`] answered it), spending at most `lines` (and [`SEARCH`]) more line
    /// tests: past an edge, round one or two corners, or through. `before` is the way taken last.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn round(
        &mut self,
        world: &mut dyn Surroundings,
        hearing: &Hearing,
        ear: [f32; 3],
        at: [f32; 3],
        blocked: f32,
        before: &Way,
        lines: &mut usize,
    ) -> Way {
        let wall = blocked.clamp(0.0, 1.0) * hearing.wall;
        let straight = vec::distance(ear, at);
        if straight < CLOSE {
            return Way::OPEN;
        }
        let mut spent = 0;
        let mut clear = |world: &mut dyn Surroundings, a: [f32; 3], b: [f32; 3], lines: &mut usize| -> Option<bool> {
            if *lines == 0 {
                return None;
            }
            *lines -= 1;
            spent += 1;
            Some(is_clear(world.line(a, b)))
        };
        // Past its edges: beside the listener, left, right and over.
        let ahead = vec::scale(vec::sub(at, ear), 1.0 / straight);
        let side = vec::normalize_or(vec::cross(ahead, [0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]);
        let over = vec::cross(side, ahead);
        let mut free = 0;
        for o in [side, vec::neg(side), over] {
            let p = vec::add(ear, vec::scale(o, AROUND));
            match clear(world, ear, p, lines) {
                None => break,
                Some(false) => continue,
                Some(true) => {}
            }
            match clear(world, p, at, lines) {
                None => break,
                Some(clear) => free += clear as usize,
            }
        }
        let through = Way::through(wall * (1.0 - hearing.edge * free as f32).max(0.0));
        self.lines += spent;
        if free >= 2 || *lines == 0 {
            return through;
        }
        let mut weak = strength(through.muffle, straight);
        let kept = |p: [f32; 3]| before.via.is_some_and(|b| vec::distance(b, p) < SAME);
        if before.via.is_none() && before.muffle > 0.0 {
            weak *= 1.0 + hearing.keep;
        }

        // Every way round strong enough to beat going through.
        let ear_room = self.room_of(ear);
        let at_room = self.room_of(at);
        let candidates = &mut self.candidates;
        candidates.clear();
        let mut weigh = |corners: [Corner; 2], count: usize| {
            let (muffle, metres) = path(hearing, ear, &corners[..count], at);
            let s = strength(muffle, metres) * if kept(corners[0].enter) { 1.0 + hearing.keep } else { 1.0 };
            if s > weak && candidates.len() < CANDIDATES {
                candidates.push(Candidate { corners, count, metres, muffle, strength: s });
            }
        };
        let none = Corner::at([0.0; 3]);
        // Round one corner: an opening between them (of the listener's room or the sound's,
        // where a plan knows either); an edge the ring found.
        let known = ear_room.is_some() || at_room.is_some();
        let leads = |o: &Opening| !known || o.room.is_none() || o.room == ear_room || o.room == at_room;
        for o in self.openings.iter().filter(|o| o.between(ear, at) && leads(o)) {
            weigh([o.corner(ear, at), none], 1);
        }
        for &e in &self.edges[..self.edge_count] {
            weigh([Corner::at(e), none], 1);
        }
        // Round two: out of the listener's room by one opening and into the sound's by another
        // (the nearest few on each side), an edge and what its own ring found past it, an edge
        // and an opening into the sound's room.
        let mut outs = [(f32::INFINITY, 0usize); PAIRS];
        let mut ins = [(f32::INFINITY, 0usize); PAIRS];
        for (i, o) in self.openings.iter().enumerate() {
            let centre = vec::lerp(o.hole[0], o.hole[1], 0.5);
            if ear_room.is_some_and(|r| o.room == Some(r)) || (ear_room.is_none() && o.room != at_room) {
                keep_nearest(&mut outs, vec::distance(ear, centre), i);
            }
            if at_room.is_some_and(|r| o.room == Some(r)) || (at_room.is_none() && o.room != ear_room) {
                keep_nearest(&mut ins, vec::distance(centre, at), i);
            }
        }
        for &(d1, a) in outs.iter().filter(|o| o.0.is_finite()) {
            for &(d2, b) in ins.iter().filter(|o| o.0.is_finite()) {
                let (oa, ob) = (&self.openings[a], &self.openings[b]);
                if oa.hole == ob.hole || strength(2.0 * hearing.corner, d1 + d2) <= weak {
                    continue;
                }
                let mid = vec::lerp(ob.hole[0], ob.hole[1], 0.5);
                let c1 = oa.corner(ear, mid);
                weigh([c1, ob.corner(c1.leave, at)], 2);
            }
        }
        for (i, &e) in self.edges[..self.edge_count].iter().enumerate() {
            for &b in &self.beyond[i][..self.beyond_count[i]] {
                weigh([Corner::at(e), Corner::at(b)], 2);
            }
            for &(_, b) in ins.iter().filter(|o| o.0.is_finite() && at_room.is_some()) {
                weigh([Corner::at(e), self.openings[b].corner(e, at)], 2);
            }
        }
        candidates.sort_unstable_by(|a, b| b.strength.total_cmp(&a.strength));

        // The strongest whose legs are clear (a leg two ways share tested once).
        let mut budget = (*lines).min(SEARCH);
        let mut found = None;
        let mut spent = 0;
        let mut known = [([0.0f32; 3], [0.0f32; 3], false); SEARCH];
        'ways: for c in candidates.iter() {
            let [c1, c2] = c.corners;
            let legs = match c.count {
                1 => [Some((ear, c1.enter)), Some((c1.leave, at)), None],
                _ => [Some((ear, c1.enter)), Some((c1.leave, c2.enter)), Some((c2.leave, at))],
            };
            for (a, b) in legs.into_iter().flatten() {
                let clear = match known[..spent].iter().find(|k| k.0 == a && k.1 == b) {
                    Some(k) => k.2,
                    None => {
                        if budget == 0 {
                            break 'ways;
                        }
                        let clear = is_clear(world.line(a, b));
                        known[spent] = (a, b, clear);
                        budget -= 1;
                        spent += 1;
                        clear
                    }
                };
                if !clear {
                    continue 'ways;
                }
            }
            found = Some(*c);
            break;
        }
        *lines -= spent;
        self.lines += spent;
        match found {
            Some(c) => {
                Way { muffle: c.muffle.min(1.0), via: Some(c.corners[0].enter), longer: (c.metres - straight).max(0.0) }
            }
            None => through,
        }
    }
}

/// Whether a line test's answer is a clear line (one that says nothing, NaN, is).
fn is_clear(answer: f32) -> bool {
    answer.is_nan() || answer <= 0.0
}

/// Keep `(d, i)` among the nearest in `best` (nearest first).
fn keep_nearest(best: &mut [(f32, usize); PAIRS], d: f32, i: usize) {
    if d >= best[PAIRS - 1].0 {
        return;
    }
    let mut k = PAIRS - 1;
    while k > 0 && best[k - 1].0 > d {
        best[k] = best[k - 1];
        k -= 1;
    }
    best[k] = (d, i);
}

/// `way` eased `k` (0..1) of the way towards `aim`, for a sound at `at` heard at `ear`: how
/// muffled and how long, and the direction it seems to come from, turned towards the new one (the
/// sound itself, when the new way is straight) by at most `turn` radians, each settling on it once
/// within what is not heard.
pub(crate) fn ease(way: &mut Way, aim: &Way, at: [f32; 3], ear: [f32; 3], k: f32, turn: f32) {
    let toward = |from: f32, to: f32, settled: f32| {
        let next = from + (to - from) * k;
        if (to - next).abs() < settled { to } else { next }
    };
    way.muffle = toward(way.muffle, aim.muffle, 1e-3);
    way.longer = toward(way.longer, aim.longer, 1e-2);
    if way.via == aim.via {
        return;
    }
    let (reach, to) = vec::length_and_direction_or(vec::sub(aim.from(at), ear), [0.0, 0.0, -1.0]);
    let from = vec::normalize_or(vec::sub(way.from(at), ear), to);
    let angle = vec::dot(from, to).clamp(-1.0, 1.0).acos();
    // An exponential glide, at least a tenth of the most it may turn (so it ends), at most that.
    let turn = turn.max(0.0);
    let step = (angle * k).max(turn * 0.1).min(turn);
    if angle - step < 0.01 {
        way.via = aim.via;
        return;
    }
    // Turned `step` of the way round from `from` to `to` (about the vertical when they are
    // opposite).
    let sin = angle.sin();
    let dir = if sin > 1e-3 {
        vec::add(vec::scale(from, (angle - step).sin() / sin), vec::scale(to, step.sin() / sin))
    } else {
        let (c, s) = (step.cos(), step.sin());
        [from[0] * c - from[2] * s, from[1], from[0] * s + from[2] * c]
    };
    // Far out along it: a direction only, which the listener's own steps do not turn.
    let _ = reach;
    way.via = Some(vec::add(ear, vec::scale(vec::normalize_or(dir, to), TURNING)));
}
