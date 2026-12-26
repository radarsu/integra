//! Hit queries: which bodies a strike's shape reaches ([`Targets::reach`]), in a fixed order.
//!
//! A strike is a [`Reach`]: a sector in front of its striker, an arc it sweeps between two
//! facings over a tick (a blade's swing, from where it pointed the tick before to where it points
//! now: nothing passes between two ticks' sectors unstruck), a disc round a point on the ground, a
//! ball round a point, a ball in front of a striker that never reaches behind it (a swipe), a lane
//! along a line, a strip along a segment over the ground, or a capsule round a segment. A path of
//! several lanes, or a shape and another, is a union ([`Reach::lanes`], [`Targets::reach_any`]).
//! What may be struck is the caller's ([`Candidate`]: a key it orders by, its body's box and the
//! point a line of sight must reach); who among those a shape holds may be struck at all is the
//! caller's too, asked only of them ([`Targets::reach_any`]'s `keep`), and so is what blocks sight
//! ([`Occluder`]: its solids, its smoke), so no world policy lives here.
//!
//! **Over the ground, and up.** A flat shape (a disc, a strip) measures how far a body stands over
//! the ground ([`Side`]: to its side as a round body's, its half width from its middle, as a
//! sector's reach is; or to its box's nearest point), and holds it at the heights its [`Band`]
//! says (its feet within a band, a jump clearing it; or any of its box in a band).
//!
//! **Broadphase first, then exact.** [`Targets`] buckets its candidates in a [`BodyIndex`]; a
//! query asks it for those the shape's bounding box meets ([`Reach::bounds`]), tests each exactly,
//! asks the caller whether it may be struck, then asks the occluder of the ones that pass, so sight
//! is only traced to bodies the shape holds and the caller keeps.
//!
//! **Deterministic.** Every answer is sorted by candidate key ([`Targets::reach`]), and every
//! test is plain IEEE arithmetic and the kernel's own elementary functions: a client predicting
//! its own blow strikes whom the server does.

use integra_kernel::math::{self, Aabb, Vec3};

use crate::BodyIndex;
use crate::compound::Compound;

mod parts;

pub use parts::{Held, gap as gap_to_parts};

/// How far over the ground a flat shape measures a body to be (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// To its side as a round body's: from its middle, less its half width (`half.x`).
    Round,
    /// To its box's nearest point.
    Box,
}

/// At which heights a flat shape holds a body, over the shape's own height (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Band {
    /// Its feet (the bottom of its box) between `low` and `high`: a jump that lifts them over
    /// `high` clears it.
    Feet { low: f32, high: f32 },
    /// Some of its box between `low` and `high`.
    Meets { low: f32, high: f32 },
}

impl Band {
    /// Any height at all.
    pub const ANY: Band = Band::Meets { low: f32::NEG_INFINITY, high: f32::INFINITY };

    /// Its feet within `height` above or below.
    pub const fn feet(height: f32) -> Band {
        Band::Feet { low: -height, high: height }
    }

    /// Whether it holds a body at `centre`, `half` either way, over a shape at height `base`.
    pub fn holds(&self, base: f32, centre: Vec3, half: Vec3) -> bool {
        let (feet, head) = (centre.y - half.y, centre.y + half.y);
        match *self {
            Band::Feet { low, high } => (base + low..=base + high).contains(&feet),
            Band::Meets { low, high } => feet <= base + high && head >= base + low,
        }
    }

    /// The heights every box it holds over `base` meets (some of them unbounded).
    fn span(&self, base: f32) -> (f32, f32) {
        match *self {
            Band::Feet { low, high } | Band::Meets { low, high } => (base + low, base + high),
        }
    }
}

/// What a strike's shape is, in the world (see the module docs). `height` is how far above or
/// below a body may stand (centre to centre), more for one taller than the reference (`half` of a
/// sector or an arc: its striker's half extents; `tall` of a lane); every sight line ends at the
/// candidate's [`Candidate::aim`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    /// Bodies within `radius` over the ground of `apex` (to the nearest of one wider than `half`),
    /// within `spread` radians either side of `facing` (flat, unit), seen from `eye`.
    Sector { apex: Vec3, half: Vec3, facing: Vec3, radius: f32, spread: f32, height: f32, eye: Vec3 },
    /// A sector swept from facing `from` to facing `to` (flat, unit) the short way round: every
    /// body some sector between them, `spread` either side, reaches.
    Arc { apex: Vec3, half: Vec3, from: Vec3, to: Vec3, radius: f32, spread: f32, height: f32, eye: Vec3 },
    /// Bodies within `radius` over the ground of `centre` (measured as `side` says) at the heights
    /// `band` holds over it, seen from `eye`.
    Disc { centre: Vec3, radius: f32, band: Band, side: Side, eye: Vec3 },
    /// Bodies whose box is within `radius` of `centre`, seen from `eye`.
    Ball { centre: Vec3, radius: f32, eye: Vec3 },
    /// A ball in front of a striker at `from` facing `facing` (flat, unit) that reaches nobody
    /// behind it: bodies whose box is within `radius` of `centre` and whose middle is less than
    /// `back` behind `from` along `facing` (over the ground), seen from `eye`.
    Swipe { centre: Vec3, radius: f32, from: Vec3, facing: Vec3, back: f32, eye: Vec3 },
    /// Bodies a line from `from` along `way` (flat, unit), `length` long, passes within `half` of,
    /// seen from the nearest point of the line.
    Lane { from: Vec3, way: Vec3, length: f32, half: f32, height: f32, tall: f32 },
    /// Bodies within `radius` over the ground (measured as `side` says, from the point of the
    /// segment nearest their middle over the ground, round at its ends) of the segment from `from`
    /// to `to`, at the heights `band` holds over that point, seen from it.
    Strip { from: Vec3, to: Vec3, radius: f32, band: Band, side: Side },
    /// Bodies whose box is within `radius` of the segment from `from` to `to`, seen from the
    /// nearest point of the segment.
    Capsule { from: Vec3, to: Vec3, radius: f32 },
}

/// What may be struck: the caller's `key` (answers are sorted by it), its body's centre and half
/// extents, and the point a sight line must reach to strike it (its chest, say).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate<K> {
    pub key: K,
    pub centre: Vec3,
    pub half: Vec3,
    pub aim: Vec3,
}

/// What blocks a strike's sight line: the caller's solids. True if nothing does between `from`
/// and `to`.
pub trait Occluder {
    fn clear(&self, from: Vec3, to: Vec3) -> bool;
}

impl<F: Fn(Vec3, Vec3) -> bool> Occluder for F {
    fn clear(&self, from: Vec3, to: Vec3) -> bool {
        self(from, to)
    }
}

/// Nothing blocks sight.
pub struct Open;

impl Occluder for Open {
    fn clear(&self, _: Vec3, _: Vec3) -> bool {
        true
    }
}

/// How far over the ground a body at `centre`, `half` wide, stands from a striker at `apex`,
/// `own` wide: to its nearest where it is wider, centre to centre where it is not.
pub fn gap(apex: Vec3, own: Vec3, centre: Vec3, half: Vec3) -> f32 {
    let flat = (centre - apex).horizontal().length();
    (flat - (half.x - own.x).max(0.0)).max(0.0)
}

/// How far over the ground a body at `centre`, `half` either way, stands from `at`, as `side`
/// measures (0 over it).
pub fn flat(side: Side, at: Vec3, centre: Vec3, half: Vec3) -> f32 {
    match side {
        Side::Round => ((centre - at).horizontal().length() - half.x).max(0.0),
        Side::Box => (Aabb::from_center(centre, half).closest_point(at) - at).horizontal().length(),
    }
}

/// Whether bearing `to` (flat, not normalised) lies within `spread` either side of `facing`, or
/// right on the apex.
fn facing(to: Vec3, facing: Vec3, spread: f32) -> bool {
    let along = to.length();
    along < 1e-3 || to.dot(facing) / along >= math::cos(spread.min(std::f32::consts::PI))
}

/// Whether bearing `to` (flat) lies on the arc swept from `from` to `to_facing` the short way
/// round, `spread` either side.
fn swept(to: Vec3, from: Vec3, to_facing: Vec3, spread: f32) -> bool {
    if to.length() < 1e-3 || facing(to, from, spread) || facing(to, to_facing, spread) {
        return true;
    }
    let angle = |v: Vec3| math::atan2(v.x, v.z);
    let wrap = |a: f32| {
        let tau = std::f32::consts::TAU;
        let a = a % tau;
        if a > std::f32::consts::PI {
            a - tau
        } else if a < -std::f32::consts::PI {
            a + tau
        } else {
            a
        }
    };
    let sweep = wrap(angle(to_facing) - angle(from));
    let at = wrap(angle(to) - angle(from));
    if sweep >= 0.0 { (0.0..=sweep).contains(&at) } else { (sweep..=0.0).contains(&at) }
}

/// The nearest point to `p` of the segment `a`..`b`.
fn nearest(a: Vec3, b: Vec3, p: Vec3) -> Vec3 {
    let ab = b - a;
    let len = ab.length_squared();
    if len <= 0.0 {
        return a;
    }
    a + ab * ((p - a).dot(ab) / len).clamp(0.0, 1.0)
}

/// How far along the segment `a`..`b` (0 to 1) the point nearest `p` over the ground is.
fn along_flat(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    let ab = (b - a).horizontal();
    let len = ab.length_squared();
    if len < 1e-8 {
        return 0.0;
    }
    ((p - a).horizontal().dot(ab) / len).clamp(0.0, 1.0)
}

/// How far the box `bounds` is from the point `p` (0 inside).
fn to_box(bounds: &Aabb, p: Vec3) -> f32 {
    (p.max(bounds.min).min(bounds.max) - p).length()
}

/// The point of segment `a`..`b` nearest the box `bounds` (its distance to it is convex along the
/// segment: found by a fixed number of halvings, the same everywhere).
fn nearest_to_box(a: Vec3, b: Vec3, bounds: &Aabb) -> Vec3 {
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if to_box(bounds, a.lerp(b, m1)) <= to_box(bounds, a.lerp(b, m2)) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    a.lerp(b, (lo + hi) * 0.5)
}

/// Whether boxes `a` and `b` meet (touching counts).
fn meets(a: &Aabb, b: &Aabb) -> bool {
    a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y && a.min.z <= b.max.z && a.max.z >= b.min.z
}

/// The furthest any coordinate is from 0 in `points`, for rounding margins.
fn far(points: &[Vec3]) -> f32 {
    points.iter().fold(0.0f32, |m, p| m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()))
}

impl Reach {
    /// The lanes along `path` (points in order, flat or not), `half` either side, `height` above
    /// or below (more for a body taller than `tall`): one per stretch of it longer than a tenth of
    /// a millimetre over the ground, each from its first point along its way over the ground.
    /// What a path strikes is what any of them does ([`Targets::reach_any`]).
    pub fn lanes(path: &[Vec3], half: f32, height: f32, tall: f32) -> impl Iterator<Item = Reach> + '_ {
        path.windows(2).filter_map(move |w| {
            let run = (w[1] - w[0]).horizontal();
            let length = run.length();
            (length >= 1e-4).then(|| Reach::Lane { from: w[0], way: run.normalize_or_zero(), length, half, height, tall })
        })
    }

    /// A box every body it holds meets, for bodies no wider one way across than the other (see
    /// [`Targets`] for those that are), less what rounding may leave out (a millimetre).
    pub fn bounds(&self) -> Aabb {
        let around = |c: Vec3, r: f32, low: f32, high: f32| Aabb {
            min: Vec3::new(c.x - r, low, c.z - r),
            max: Vec3::new(c.x + r, high, c.z + r),
        };
        let span = |a: Vec3, b: Vec3, r: f32, low: f32, high: f32| Aabb {
            min: Vec3::new(a.x.min(b.x) - r, low, a.z.min(b.z) - r),
            max: Vec3::new(a.x.max(b.x) + r, high, a.z.max(b.z) + r),
        };
        let bounds = match *self {
            Reach::Sector { apex, radius, height, .. } | Reach::Arc { apex, radius, height, .. } => {
                around(apex, radius, apex.y - height, apex.y + height)
            }
            Reach::Disc { centre, radius, band, .. } => {
                let (low, high) = band.span(centre.y);
                around(centre, radius, low, high)
            }
            Reach::Ball { centre, radius, .. } | Reach::Swipe { centre, radius, .. } => {
                Aabb::from_center(centre, Vec3::ONE * radius)
            }
            Reach::Lane { from, way, length, half, height, .. } => {
                span(from, from + way * length, half, from.y - height, from.y + height)
            }
            Reach::Strip { from, to, radius, band, .. } => {
                let (a, b) = (band.span(from.y), band.span(to.y));
                span(from, to, radius, a.0.min(b.0), a.1.max(b.1))
            }
            Reach::Capsule { from, to, radius } => Aabb {
                min: from.min(to) - Vec3::ONE * radius,
                max: from.max(to) + Vec3::ONE * radius,
            },
        };
        // A millimetre more, and more far from the origin, past any rounding; an unbounded band's
        // heights kept finite.
        let limit = Vec3::ONE * 1e9;
        let (min, max) = (bounds.min.max(-limit), bounds.max.min(limit));
        let pad = Vec3::ONE * (1e-3 + far(&[min, max]) * 1e-6);
        Aabb { min: min - pad, max: max + pad }
    }

    /// Whether it holds a body at `centre`, `half` either way, and from where sight to it is
    /// traced if so; with how far it stands from the shape's origin (over the ground for a
    /// sector, an arc, a disc and a lane; along it for a strip and a capsule, from `from`; to its
    /// box for a ball and a swipe).
    pub fn holds(&self, centre: Vec3, half: Vec3) -> Option<(Vec3, f32)> {
        match *self {
            Reach::Sector { apex, half: own, facing: ahead, radius, spread, height, eye } => {
                let to = (centre - apex).horizontal();
                let taller = (half.y - own.y).max(0.0);
                let gap = gap(apex, own, centre, half);
                (facing(to, ahead, spread) && gap <= radius && (centre.y - apex.y).abs() <= height + taller)
                    .then_some((eye, gap))
            }
            Reach::Arc { apex, half: own, from, to: facing_to, radius, spread, height, eye } => {
                let to = (centre - apex).horizontal();
                let taller = (half.y - own.y).max(0.0);
                let gap = gap(apex, own, centre, half);
                (swept(to, from, facing_to, spread) && gap <= radius && (centre.y - apex.y).abs() <= height + taller)
                    .then_some((eye, gap))
            }
            Reach::Disc { centre: at, radius, band, side, eye } => {
                let flat = flat(side, at, centre, half);
                (flat <= radius && band.holds(at.y, centre, half)).then_some((eye, flat))
            }
            Reach::Ball { centre: at, radius, eye } => {
                let d = Aabb::from_center(centre, half).distance_to(at);
                (d <= radius && !(integra_kernel::fault!("spatial.ball_drops_rim") && d == radius)).then_some((eye, d))
            }
            Reach::Swipe { centre: at, radius, from, facing, back, eye } => {
                let d = Aabb::from_center(centre, half).distance_to(at);
                (d <= radius && (centre - from).horizontal().dot(facing) > -back).then_some((eye, d))
            }
            Reach::Lane { from, way, length, half: wide, height, tall } => {
                let to = (centre - from).horizontal();
                let along = to.dot(way);
                let across = (to - way * along).length() - half.x;
                let taller = (half.y - tall).max(0.0);
                let near = from + way * along.clamp(0.0, length);
                (along >= -half.x
                    && along <= length + if integra_kernel::fault!("spatial.lane_end_short") { 0.0 } else { half.x }
                    && across <= wide
                    && (centre.y - from.y).abs() <= height + taller)
                    .then_some((near, along.max(0.0)))
            }
            Reach::Strip { from, to, radius, band, side } => {
                let t = along_flat(from, to, centre);
                let at = from.lerp(to, t);
                (flat(side, at, centre, half) <= radius && band.holds(at.y, centre, half))
                    .then(|| (at, (at - from).length()))
            }
            Reach::Capsule { from, to, radius } => {
                let bounds = Aabb::from_center(centre, half);
                let near = nearest_to_box(from, to, &bounds);
                (to_box(&bounds, near) <= radius).then(|| (near, (nearest(from, to, centre) - from).length()))
            }
        }
    }
}

/// Bodies that may be struck, indexed for [`Targets::reach`]. Made once for a set of bodies as
/// they stand (a tick's), it answers every shape asked of them. A body of parts ([`Targets::of`]) is
/// struck where its parts are ([`Reach::holds_parts`]), any other by its box.
pub struct Targets<K> {
    items: Vec<Candidate<K>>,
    /// The bodies of parts, by the slot of who has one, ascending.
    bodies: Vec<(u32, Compound)>,
    index: BodyIndex,
    /// How much wider one way across than the other its widest body is (`half.x` over `half.z`,
    /// or the other way): what a shape's [bounds](Reach::bounds) grow by to meet it.
    slack: f32,
}

impl<K: Copy + Ord> Targets<K> {
    /// The cell size bodies are bucketed by, metres.
    pub const CELL: f32 = 4.0;

    pub fn new(items: impl IntoIterator<Item = Candidate<K>>) -> Targets<K> {
        Targets::of(items.into_iter().map(|c| (c, None)))
    }

    /// `items`, each with its parts where it is a body of parts (as it stands in the world): then
    /// its `centre` and `half` are only what it stands on the ground by.
    pub fn of(items: impl IntoIterator<Item = (Candidate<K>, Option<Compound>)>) -> Targets<K> {
        let mut index = BodyIndex::new(Self::CELL);
        let (mut bodies, mut slack) = (Vec::new(), 0.0f32);
        let place = |(c, body): (Candidate<K>, Option<Compound>)| {
            match body.filter(|b| !b.is_empty()) {
                Some(body) => bodies.push((index.push(body.bounds()), body)),
                None => {
                    slack = slack.max((c.half.x - c.half.z).abs());
                    index.push(Aabb::from_center(c.centre, c.half));
                }
            }
            c
        };
        let items = items.into_iter().map(place).collect();
        Targets { items, bodies, index, slack }
    }

    /// The parts of the body in `slot`, if it has any.
    fn parts(&self, slot: u32) -> Option<&Compound> {
        self.bodies.binary_search_by_key(&slot, |(s, _)| *s).ok().map(|i| &self.bodies[i].1)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Every candidate, in the order given.
    pub fn candidates(&self) -> &[Candidate<K>] {
        &self.items
    }

    /// Every candidate `reach` holds and `sight` sees from where it traces to, with how far it
    /// stands from the shape's origin ([`Reach::holds`]), sorted by key.
    pub fn reach(&self, reach: &Reach, sight: &impl Occluder) -> Vec<(K, f32)> {
        self.reach_any(std::slice::from_ref(reach), |_| true, sight)
    }

    /// Every candidate one of `shapes` holds ([`Reach::holds`]), `keep` keeps (asked once of each,
    /// only of those a shape holds: who may be struck at all) and `sight` sees from where that
    /// shape traces to, with the least of how far it stands from the origin of each that holds
    /// and sees it, sorted by key.
    pub fn reach_any(
        &self,
        shapes: &[Reach],
        mut keep: impl FnMut(&Candidate<K>) -> bool,
        sight: &impl Occluder,
    ) -> Vec<(K, f32)> {
        let mut scratch = Vec::new();
        // Each slot struck and how far, and each slot `keep` was asked of and what it said.
        let mut out: Vec<(u32, f32)> = Vec::new();
        let mut asked: Vec<(u32, bool)> = Vec::new();
        let grow = Vec3::new(self.slack, 0.0, self.slack);
        for shape in shapes {
            let bounds = shape.bounds();
            let region = Aabb { min: bounds.min - grow, max: bounds.max + grow };
            self.index.candidates(&region, &mut scratch, |slot| {
                // An index of few bodies hands out every one: those whose box misses the region
                // are passed by it alone, before the shape is measured.
                if !meets(&self.index.get(slot), &region) {
                    return;
                }
                let c = &self.items[slot as usize];
                // Where sight to it is traced from, how far it stands, and where of it is struck.
                let held = match self.parts(slot) {
                    None => shape.holds(c.centre, c.half).map(|(from, gap)| (from, gap, c.aim)),
                    Some(body) => shape.holds_parts(c.centre, c.half, body).map(|h| (h.from, h.gap, h.at)),
                };
                let Some((from, gap, at)) = held else { return };
                let seen = out.iter().position(|&(s, _)| s == slot);
                if seen.is_some_and(|i| out[i].1 <= gap || integra_kernel::fault!("spatial.union_keeps_first_gap")) {
                    return;
                }
                let kept = match asked.iter().find(|&&(s, _)| s == slot) {
                    Some(&(_, k)) => k,
                    None => {
                        let k = keep(c);
                        asked.push((slot, k));
                        k
                    }
                };
                // A body of parts is struck where the shape meets it or where it is aimed at,
                // whichever is in the open.
                if !kept || !(sight.clear(from, c.aim) || at != c.aim && sight.clear(from, at)) {
                    return;
                }
                match seen {
                    Some(i) => out[i].1 = gap,
                    None => out.push((slot, gap)),
                }
            });
        }
        let mut out: Vec<(K, f32)> = out.into_iter().map(|(slot, gap)| (self.items[slot as usize].key, gap)).collect();
        out.sort_by_key(|a| a.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Vec3 = Vec3::new(0.3, 0.9, 0.3);

    fn body(key: u32, x: f32, z: f32) -> Candidate<u32> {
        let centre = Vec3::new(x, 0.9, z);
        Candidate { key, centre, half: HALF, aim: centre }
    }

    fn sector(spread: f32) -> Reach {
        let apex = Vec3::new(0.0, 0.9, 0.0);
        Reach::Sector { apex, half: HALF, facing: Vec3::new(0.0, 0.0, 1.0), radius: 3.0, spread, height: 2.0, eye: apex }
    }

    fn keys(targets: &Targets<u32>, r: Reach) -> Vec<u32> {
        targets.reach(&r, &Open).into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn a_sector_holds_who_stands_in_front_within_its_reach_and_spread() {
        let targets = Targets::new([body(3, 0.0, 2.0), body(1, 2.5, 0.5), body(2, 0.0, 3.5), body(4, 0.0, -1.0)]);
        assert_eq!(keys(&targets, sector(0.6)), vec![3]);
        assert_eq!(keys(&targets, sector(1.5)), vec![1, 3], "sorted by key, whatever the order given");
    }

    /// Every shape, asked of a crowd of bodies of every size (some far wider one way than the
    /// other, some up in the air) through the index, answers what testing each in turn does.
    #[test]
    fn sight_blocks_and_answers_do_not_depend_on_the_broadphase() {
        let many: Vec<Candidate<u32>> = (0..400)
            .map(|i| {
                let centre = Vec3::new((i % 20) as f32 * 0.7 - 7.0, (i % 7) as f32 * 0.4, (i / 20) as f32 * 0.7 - 7.0);
                let half = match i % 5 {
                    0 => Vec3::new(1.6, 0.4, 0.2),
                    1 => Vec3::new(0.2, 1.2, 1.4),
                    _ => HALF,
                };
                Candidate { key: i, centre, half, aim: centre }
            })
            .collect();
        let indexed = Targets::new(many.clone());
        let at = Vec3::new(0.3, 0.9, 0.2);
        let ahead = Vec3::new(0.6, 0.0, 0.8);
        let shapes = [
            sector(0.8),
            Reach::Arc { apex: at, half: HALF, from: Vec3::new(1.0, 0.0, 0.0), to: ahead, radius: 3.0, spread: 0.2, height: 1.0, eye: at },
            Reach::Disc { centre: at, radius: 2.5, band: Band::feet(0.5), side: Side::Round, eye: at },
            Reach::Disc { centre: at, radius: 2.5, band: Band::Meets { low: -1.0, high: 1.0 }, side: Side::Box, eye: at },
            Reach::Ball { centre: at, radius: 2.0, eye: at },
            Reach::Swipe { centre: at + ahead * 1.5, radius: 2.0, from: at, facing: ahead, back: 0.3, eye: at },
            Reach::Lane { from: at, way: ahead, length: 5.0, half: 0.5, height: 1.0, tall: 0.9 },
            Reach::Strip { from: at, to: at + ahead * 5.0, radius: 0.7, band: Band::Meets { low: -0.3, high: 2.0 }, side: Side::Round },
            Reach::Strip { from: at, to: at + ahead * 5.0, radius: 0.7, band: Band::ANY, side: Side::Box },
            Reach::Capsule { from: at, to: at + ahead * 4.0, radius: 0.4 },
        ];
        for reach in shapes {
            let brute: Vec<(u32, f32)> =
                many.iter().filter_map(|c| reach.holds(c.centre, c.half).map(|(_, g)| (c.key, g))).collect();
            assert!(brute.len() > 3, "{reach:?} holds some");
            assert_eq!(indexed.reach(&reach, &Open), brute, "{reach:?}");
        }
        let reach = sector(0.8);
        let wall = |from: Vec3, to: Vec3| !(from.z < 1.0 && to.z > 1.0);
        assert!(indexed.reach(&reach, &wall).iter().all(|&(k, _)| many[k as usize].centre.z <= 1.0));
    }

    #[test]
    fn an_arc_strikes_what_a_blade_passed_between_two_ticks() {
        let apex = Vec3::new(0.0, 0.9, 0.0);
        let arc = |from: Vec3, to: Vec3| Reach::Arc { apex, half: HALF, from, to, radius: 3.0, spread: 0.1, height: 2.0, eye: apex };
        let right = Vec3::new(-1.0, 0.0, 0.0);
        let left = Vec3::new(1.0, 0.0, 0.0);
        let ahead = Vec3::new(0.0, 0.0, 1.0);
        let targets = Targets::new([body(1, 0.0, 2.0), body(2, 0.0, -2.0)]);
        // Swept from the right through ahead to the left: whoever stands ahead was passed.
        assert_eq!(keys(&targets, arc(right, ahead)), vec![1]);
        assert_eq!(keys(&targets, arc(right, (left + ahead).normalize_or_zero())), vec![1]);
        // Two sectors a tick apart, either end, miss them.
        assert!(keys(&targets, sector_at(right)).is_empty() && keys(&targets, sector_at(left)).is_empty());
        fn sector_at(facing: Vec3) -> Reach {
            let apex = Vec3::new(0.0, 0.9, 0.0);
            Reach::Sector { apex, half: HALF, facing, radius: 3.0, spread: 0.1, height: 2.0, eye: apex }
        }
    }

    #[test]
    fn a_disc_a_lane_and_a_capsule_hold_what_they_cover() {
        let targets = Targets::new([body(1, 0.0, 2.0), body(2, 0.7, 4.0), body(3, 0.0, 7.0)]);
        let ground = Vec3::new(0.0, 0.0, 0.0);
        let disc = Reach::Disc { centre: ground, radius: 2.0, band: Band::feet(1.0), side: Side::Round, eye: ground };
        assert_eq!(keys(&targets, disc), vec![1]);
        let lane = Reach::Lane { from: Vec3::new(0.0, 0.9, 0.0), way: Vec3::new(0.0, 0.0, 1.0), length: 6.0, half: 0.5, height: 2.0, tall: 0.9 };
        assert_eq!(keys(&targets, lane), vec![1, 2], "within half and a body's width of the line");
        let capsule = Reach::Capsule { from: Vec3::new(0.0, 1.0, 0.0), to: Vec3::new(0.0, 1.0, 8.0), radius: 0.1 };
        assert_eq!(keys(&targets, capsule), vec![1, 3]);
    }

    /// A ball holds a box by its nearest point; a swipe is a ball that never reaches behind its
    /// striker, whatever its radius.
    #[test]
    fn a_ball_holds_a_box_by_its_nearest_point_and_a_swipe_nobody_behind() {
        let targets = Targets::new([body(1, 0.0, 2.3), body(2, 2.0, 0.0), body(3, 0.0, -1.0), body(4, 1.6, 1.6)]);
        let at = Vec3::new(0.0, 0.9, 0.0);
        assert_eq!(keys(&targets, Reach::Ball { centre: at, radius: 2.0, eye: at }), vec![1, 2, 3, 4]);
        assert_eq!(keys(&targets, Reach::Ball { centre: at, radius: 1.9, eye: at }), vec![2, 3, 4]);
        assert_eq!(keys(&targets, Reach::Ball { centre: at, radius: 1.6, eye: at }), vec![3]);
        let ahead = Vec3::new(0.0, 0.0, 1.0);
        let swipe = |back: f32| Reach::Swipe { centre: at + ahead * 0.5, radius: 2.5, from: at, facing: ahead, back, eye: at };
        assert_eq!(keys(&targets, swipe(0.3)), vec![1, 2, 4], "the one behind it is not struck");
        assert_eq!(keys(&targets, swipe(1.2)), vec![1, 2, 3, 4]);
    }

    /// A band holds by the feet (a jump clears it) or by any of the box; a round side and a box's
    /// differ across a corner.
    #[test]
    fn a_disc_holds_by_its_band_and_measures_by_its_side() {
        let at = Vec3::new(0.0, 0.0, 0.0);
        let low = Reach::Disc { centre: at, radius: 1.0, band: Band::Feet { low: -1.0, high: 0.6 }, side: Side::Box, eye: at };
        let standing = Vec3::new(0.0, 0.9, 0.5);
        assert!(low.holds(standing, HALF).is_some());
        assert!(low.holds(standing + Vec3::UP * 0.7, HALF).is_none(), "jumped clear");
        let meets = Reach::Disc { centre: at, radius: 1.0, band: Band::Meets { low: -1.0, high: 1.0 }, side: Side::Box, eye: at };
        assert!(meets.holds(standing + Vec3::UP * 0.7, HALF).is_some(), "still in its band");
        assert!(meets.holds(standing + Vec3::UP * 1.2, HALF).is_none());
        // Across a corner, a box's nearest point is nearer than a round body's side.
        let corner = Vec3::new(1.0, 0.9, 1.0);
        let by = |side| Reach::Disc { centre: at, radius: 1.0, band: Band::ANY, side, eye: at }.holds(corner, HALF);
        assert!(by(Side::Box).is_some() && by(Side::Round).is_none());
    }

    /// A strip holds bodies within its radius of the segment (round at its ends), at heights over
    /// the segment where it passes them, and says how far along they are.
    #[test]
    fn a_strip_holds_who_is_by_its_segment_and_says_how_far_along() {
        let from = Vec3::new(0.0, 0.0, 0.0);
        let to = Vec3::new(0.0, 0.0, 6.0);
        let band = Band::Meets { low: -0.3, high: 2.0 };
        let strip = Reach::Strip { from, to, radius: 0.75, band, side: Side::Round };
        let targets = Targets::new([body(1, 0.9, 3.0), body(2, 0.0, 7.0), body(3, 1.2, 3.0), body(4, 0.0, 7.2)]);
        let hit = targets.reach(&strip, &Open);
        assert_eq!(hit.iter().map(|h| h.0).collect::<Vec<_>>(), vec![1, 2], "round past its end too");
        assert!((hit[0].1 - 3.0).abs() < 1e-5 && (hit[1].1 - 6.0).abs() < 1e-5);
        let up = Candidate { key: 5, centre: Vec3::new(0.0, 3.0, 2.0), half: HALF, aim: Vec3::ZERO };
        assert!(strip.holds(up.centre, up.half).is_none(), "its feet over the band");
    }

    /// A path's lanes strike whom any of them does, each once, the nearer distance kept; who the
    /// caller keeps is asked only of those a shape holds, once each.
    #[test]
    fn a_union_strikes_each_once_and_asks_who_may_be_struck_only_of_those_held() {
        let targets = Targets::new([body(1, 0.0, 2.0), body(2, 2.0, 4.0), body(3, 5.0, 5.0), body(4, 4.0, 4.0)]);
        let path = [Vec3::new(0.0, 0.9, 0.0), Vec3::new(0.0, 0.9, 4.0), Vec3::new(4.0, 0.9, 4.0)];
        let lanes: Vec<Reach> = Reach::lanes(&path, 0.4, 1.0, 0.9).collect();
        assert_eq!(lanes.len(), 2);
        let mut asked = Vec::new();
        let hit = targets.reach_any(&lanes, |c| {
            asked.push(c.key);
            c.key != 4
        }, &Open);
        assert_eq!(hit.iter().map(|h| h.0).collect::<Vec<_>>(), vec![1, 2]);
        asked.sort();
        asked.dedup();
        assert_eq!(asked, vec![1, 2, 4], "never the one no lane holds");
        let dive = [
            Reach::Ball { centre: Vec3::new(0.0, 0.9, 2.0), radius: 0.5, eye: Vec3::ZERO },
            Reach::Disc { centre: Vec3::new(0.0, 0.0, 0.0), radius: 5.0, band: Band::ANY, side: Side::Round, eye: Vec3::ZERO },
        ];
        let both = targets.reach_any(&dive, |_| true, &Open);
        assert_eq!(both[0], (1, 0.0), "the nearer of the two kept");
    }

    /// A lane holds a body as far past its end as before its start: within a body's half width.
    #[test]
    fn a_lane_reaches_as_far_past_its_end_as_before_its_start() {
        let targets = Targets::new([body(1, 0.0, -0.2), body(2, 0.0, 4.2), body(3, 0.0, -0.4), body(4, 0.0, 4.4)]);
        let (from, way) = (Vec3::new(0.0, 0.9, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let lane = Reach::Lane { from, way, length: 4.0, half: 0.5, height: 2.0, tall: 0.9 };
        assert_eq!(keys(&targets, lane), vec![1, 2]);
    }

    /// Whichever of a union's shapes holds a body first, the distance kept is the nearer.
    #[test]
    fn a_union_keeps_the_nearer_distance_whichever_of_its_shapes_holds_first() {
        let targets = Targets::new([body(1, 0.0, 2.0)]);
        let ball = Reach::Ball { centre: Vec3::new(0.0, 0.9, 2.0), radius: 0.5, eye: Vec3::ZERO };
        let disc = Reach::Disc { centre: Vec3::ZERO, radius: 5.0, band: Band::ANY, side: Side::Round, eye: Vec3::ZERO };
        assert_eq!(targets.reach_any(&[disc, ball], |_| true, &Open), vec![(1, 0.0)]);
        assert_eq!(targets.reach_any(&[ball, disc], |_| true, &Open), vec![(1, 0.0)]);
    }
}
