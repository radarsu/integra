//! Compound bodies: a creature too long or too tall for one box, as a few capsules ([`Part`]: its
//! head, its chest, its belly, its haunches, its tail; never each toe) placed in its own frame and
//! carried with it ([`Compound`]).
//!
//! A game keeps the parts as data, one set a pose (standing, crouched, reared, leaping, down), in
//! the axes its model is drawn in ([`Frame`]: +X its left, +Y up, +Z ahead), and says each tick how
//! much of each pose the creature is in ([`Compound::blend`]), from the state its rules keep and
//! never from the skeleton a client draws. Placed in the world ([`Compound::placed`]) it answers what
//! games ask of a body:
//!
//! - **who stands in it, and the way out** ([`Compound::contact`], [`Compound::way_out`]: over the
//!   ground, the shortest out of the line drawn tight round its parts; `integra_physics::press` moves
//!   them);
//! - **what a strike reaches** (`reach::Reach::holds_parts`, `reach::Targets::of`): each shape asked
//!   of the parts, so a blade meets a haunch where there is one and nothing where there is none;
//! - **what is thrown** ([`Compound::sweep`]: a ball's flight to where it first touches), and what a
//!   camera or a line of sight meets (the same sweep, [`Compound::crosses`], [`Compound::nearest`]).
//!
//! **Cheap.** A creature's [`Extent`] is a cylinder round its middle that holds every pose
//! whichever way it faces ([`Extent::of`]), so a caller drops most askers before anything is posed;
//! a placed compound keeps its box, tested before any part. Nothing allocates: a compound is a few
//! hundred bytes held in place.
//!
//! **Deterministic.** Basic IEEE operations and `sqrt` alone, in one order: the same to the bit on
//! every target.

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::{Aabb, Vec3, closest_on_segment};
use serde::{Deserialize, Serialize};

use crate::Segment;

/// The most parts a compound body has.
pub const PARTS: usize = 8;

/// One part: every point within `radius` of the segment from `from` to `to` (a ball, where the two
/// are one point). A part of no radius is no part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Part {
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
}

impl Part {
    /// Its box.
    pub fn bounds(&self) -> Aabb {
        let r = Vec3::ONE * self.radius;
        Aabb { min: self.from.min(self.to) - r, max: self.from.max(self.to) + r }
    }

    /// Its middle.
    pub fn middle(&self) -> Vec3 {
        (self.from + self.to) * 0.5
    }

    /// How far `p` is from it: 0 at its surface, less inside it.
    pub fn distance(&self, p: Vec3) -> f32 {
        (p - closest_on_segment(self.from, self.to, p).0).length() - self.radius
    }

    fn there(&self) -> bool {
        self.radius > 0.0
    }
}

/// Where a creature stands and which way it faces: what carries its parts from its own frame (+X its
/// left, +Y up, +Z ahead: the axes a model is drawn in) into the world. It turns about the upright
/// only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: Vec3,
    /// Over the ground, unit.
    pub facing: Vec3,
}

impl Frame {
    /// The point `p` of its own frame, in the world.
    pub fn place(&self, p: Vec3) -> Vec3 {
        let f = self.facing;
        self.origin + Vec3::new(f.z * p.x + f.x * p.z, p.y, f.z * p.z - f.x * p.x)
    }

    /// The point `p` of the world, in its own frame.
    pub fn local(&self, p: Vec3) -> Vec3 {
        let (f, d) = (self.facing, p - self.origin);
        Vec3::new(f.z * d.x - f.x * d.z, d.y, f.x * d.x + f.z * d.z)
    }
}

/// Whoever stands or falls against a compound body, as an upright capsule: every point within
/// `radius` of the upright segment `reach` either side of `centre`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Upright {
    pub centre: Vec3,
    pub reach: f32,
    pub radius: f32,
}

impl Upright {
    /// The upright capsule within a box at `centre`, `half` either way.
    pub fn within(centre: Vec3, half: Vec3) -> Upright {
        let radius = half.x.min(half.z).min(half.y);
        Upright { centre, reach: half.y - radius, radius }
    }

    /// The same, `by` taller: its foot where it was.
    pub fn taller(&self, by: f32) -> Upright {
        Upright { centre: self.centre + Vec3::UP * (by * 0.5), reach: self.reach + by * 0.5, radius: self.radius }
    }

    fn bounds(&self) -> Aabb {
        Aabb::from_center(self.centre, Vec3::new(self.radius, self.reach + self.radius, self.radius))
    }
}

/// Where someone overlaps a compound body the deepest ([`Compound::contact`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlap {
    /// Which part.
    pub part: usize,
    /// How deep, metres.
    pub depth: f32,
    /// Straight out of the part towards them, unit (up or down too, over its back or under it).
    pub normal: Vec3,
}

/// The nearest point of a compound body's surface ([`Compound::nearest`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    pub part: usize,
    pub point: Vec3,
    /// Out of the part there, unit.
    pub normal: Vec3,
    /// How far: less than 0 inside the part.
    pub distance: f32,
}

/// Where a ball in flight first touches a compound body ([`Compound::sweep`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Met {
    /// The share of the way it goes before it does.
    pub share: f32,
    pub part: usize,
    /// The point of the body's surface it touches, and out of it there (unit).
    pub point: Vec3,
    pub normal: Vec3,
}

/// How far a creature reaches from the origin of its frame in any of its poses, whichever way it
/// faces: a cylinder. What a caller tests before it poses anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Extent {
    /// Over the ground, from the origin.
    pub across: f32,
    /// Its lowest and its highest, from the origin.
    pub low: f32,
    pub high: f32,
}

impl Extent {
    /// What holds every one of `parts` (of every pose).
    pub fn of<'a>(parts: impl IntoIterator<Item = &'a Part>) -> Extent {
        let mut extent = Extent { across: 0.0, low: f32::INFINITY, high: f32::NEG_INFINITY };
        for p in parts.into_iter().filter(|p| p.there()) {
            // A hair more, past any rounding of the turn.
            let out = p.from.horizontal().length().max(p.to.horizontal().length()) + p.radius + 1e-3;
            extent.across = extent.across.max(out);
            extent.low = extent.low.min(p.from.y.min(p.to.y) - p.radius);
            extent.high = extent.high.max(p.from.y.max(p.to.y) + p.radius);
        }
        if extent.low > extent.high { Extent::default() } else { extent }
    }

    /// Its box round a creature whose frame's origin is `at`.
    pub fn around(&self, at: Vec3) -> Aabb {
        Aabb {
            min: Vec3::new(at.x - self.across, at.y + self.low, at.z - self.across),
            max: Vec3::new(at.x + self.across, at.y + self.high, at.z + self.across),
        }
    }
}

/// A compound body: up to [`PARTS`] parts, in its own frame ([`Compound::new`], [`Compound::blend`])
/// or placed in the world ([`Compound::placed`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compound {
    parts: [Part; PARTS],
    len: usize,
    bounds: Aabb,
}

impl Default for Compound {
    fn default() -> Compound {
        Compound::new(&[])
    }
}

impl Compound {
    /// The body of `parts` (those with a radius, at most [`PARTS`] of them), each keeping its place
    /// in the order given.
    pub fn new(parts: &[Part]) -> Compound {
        let mut held = [Part::default(); PARTS];
        let len = parts.len().min(PARTS);
        held[..len].copy_from_slice(&parts[..len]);
        Compound::held(held, len)
    }

    fn held(parts: [Part; PARTS], len: usize) -> Compound {
        let bounds = parts[..len]
            .iter()
            .filter(|p| p.there())
            .map(Part::bounds)
            .reduce(|a, b| Aabb { min: a.min.min(b.min), max: a.max.max(b.max) })
            .unwrap_or(Aabb { min: Vec3::ONE * f32::INFINITY, max: Vec3::ONE * f32::NEG_INFINITY });
        Compound { parts, len, bounds }
    }

    /// A creature between its poses: each part where the share it has of each pose puts it (the
    /// shares add up to 1; every pose names the same parts in the same order).
    pub fn blend<'a>(poses: impl IntoIterator<Item = (f32, &'a [Part])>) -> Compound {
        let mut held = [Part::default(); PARTS];
        let mut len = 0;
        for (share, parts) in poses {
            if share <= 0.0 {
                continue;
            }
            len = len.max(parts.len().min(PARTS));
            for (to, p) in held.iter_mut().zip(parts) {
                to.from += p.from * share;
                to.to += p.to * share;
                to.radius += p.radius * share;
            }
        }
        Compound::held(held, len)
    }

    /// It, carried from its own frame into the world by `frame`.
    pub fn placed(&self, frame: &Frame) -> Compound {
        let mut parts = self.parts;
        for p in &mut parts[..self.len] {
            p.from = frame.place(p.from);
            p.to = frame.place(p.to);
        }
        Compound::held(parts, self.len)
    }

    /// It, moved by `by`.
    pub fn translated(&self, by: Vec3) -> Compound {
        let mut moved = *self;
        for p in &mut moved.parts[..self.len] {
            p.from += by;
            p.to += by;
        }
        if !moved.is_empty() && !integra_kernel::fault!("spatial.moved_compound_keeps_box") {
            moved.bounds = self.bounds.translated(by);
        }
        moved
    }

    /// Its parts, in the order they were given (one it has not in this pose: of no radius).
    pub fn parts(&self) -> &[Part] {
        &self.parts[..self.len]
    }

    /// Whether it has no part at all.
    pub fn is_empty(&self) -> bool {
        self.bounds.min.x > self.bounds.max.x
    }

    /// The box round every part (reversed for a body of none, which overlaps nothing).
    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    fn there(&self) -> impl Iterator<Item = (usize, &Part)> {
        self.parts().iter().enumerate().filter(|(_, p)| p.there())
    }

    /// The nearest point of its surface to `p` (the first part's, of two as near), if it has any
    /// part.
    pub fn nearest(&self, p: Vec3) -> Option<Nearest> {
        let mut best: Option<(f32, usize, Vec3)> = None;
        for (i, part) in self.there() {
            let on = closest_on_segment(part.from, part.to, p).0;
            let distance = (p - on).length() - part.radius;
            if best.is_none_or(|(d, ..)| distance < d) {
                best = Some((distance, i, on));
            }
        }
        best.map(|(distance, part, on)| {
            let normal = (p - on).normalize_or(Vec3::UP);
            Nearest { part, point: on + normal * self.parts[part].radius, normal, distance }
        })
    }

    /// How far `p` is from it (0 inside it; infinite from a body of no part).
    pub fn distance_to(&self, p: Vec3) -> f32 {
        self.there().fold(f32::INFINITY, |d, (_, part)| d.min(part.distance(p))).max(0.0)
    }

    /// Where `who` overlaps it the deepest, if they do.
    pub fn contact(&self, who: &Upright) -> Option<Overlap> {
        if !self.bounds.overlaps(&who.bounds()) {
            return None;
        }
        let mut deepest: Option<Overlap> = None;
        for (i, part) in self.there() {
            let sum = part.radius + who.radius;
            let Some(apart) = within(who, part, sum) else { continue };
            let depth = sum - apart.length();
            if deepest.is_none_or(|o| depth > o.depth) {
                deepest = Some(Overlap { part: i, depth, normal: apart.normalize_or(Vec3::UP) });
            }
        }
        deepest
    }

    /// The way out over the ground for whoever is in its outline: the shortest move that leaves `who`
    /// clear of every part (nothing where they are out of it), never up nor down. Of two about as
    /// short it is the one towards `lean` (which way they were going, or away from its middle).
    ///
    /// The **outline** is the line drawn tight round every part at the heights `who` covers. It has no
    /// crook to be caught in between a head and a raised arm, so whoever runs at it from anywhere
    /// slides round it; and it moves and turns no faster than the parts do, so the way out of it never
    /// jumps while they are in the same half of it.
    pub fn way_out(&self, who: &Upright, lean: Vec3) -> Vec3 {
        if !self.bounds.overlaps(&who.bounds()) {
            return Vec3::ZERO;
        }
        self.outline(who).way_out(lean)
    }

    /// Its outline to `who` (see [`Compound::way_out`]).
    fn outline(&self, who: &Upright) -> Outline {
        let mut line = Outline { rounds: [Round::default(); PARTS * 2], len: 0 };
        for (_, part) in self.there() {
            for round in rounds(who, part).into_iter().flatten() {
                line.rounds[line.len] = round;
                line.len += 1;
            }
        }
        line
    }

    /// Where a ball of `radius` moving straight from `from` to `to` first touches it: at once
    /// (`share` 0) for one that begins in it.
    pub fn sweep(&self, from: Vec3, to: Vec3, radius: f32) -> Option<Met> {
        let grown =
            Aabb { min: from.min(to) - Vec3::ONE * (radius + CLEAR), max: from.max(to) + Vec3::ONE * (radius + CLEAR) };
        if !self.bounds.overlaps(&grown) {
            return None;
        }
        let dir = to - from;
        let mut first: Option<(f32, usize)> = None;
        for (i, part) in self.there() {
            if let Some(t) = enters(from, dir, part.from, part.to, part.radius + radius)
                && first.is_none_or(|(s, _)| t < s)
            {
                first = Some((t, i));
            }
        }
        first.map(|(share, i)| {
            let (at, part) = (from + dir * share, &self.parts[i]);
            let on = closest_on_segment(part.from, part.to, at).0;
            let normal = (at - on).normalize_or((-dir).normalize_or(Vec3::UP));
            Met { share, part: i, point: on + normal * part.radius, normal }
        })
    }

    /// Whether `line` passes through any part of it (its ends' margin and its graze as
    /// [`Segment`]'s: a part it passes through for less than `graze`, or only within its ends'
    /// margin, does not count).
    pub fn crosses(&self, line: &Segment) -> bool {
        if line.empty || !self.bounds.overlaps(&line.reach) {
            return false;
        }
        self.there().any(|(_, p)| {
            let Some((enter, exit)) = passes(line.from, line.dir, p.from, p.to, p.radius) else { return false };
            enter < line.end && exit > line.start && exit - enter >= line.graze
        })
    }
}

/// A way out goes this much past the surface it leaves (metres): past any rounding, so that who is
/// out is out.
const CLEAR: f32 = 1e-3;

/// One round end of a part, as the outline of a body goes round it: a disc over the ground, its middle
/// from whoever asks, its radius already grown by theirs.
#[derive(Clone, Copy, Debug, Default)]
struct Round {
    x: f32,
    z: f32,
    radius: f32,
}

/// The outline of a compound body to someone ([`Compound::way_out`]): what is within a line drawn tight
/// round these discs. They are in it where the origin is.
struct Outline {
    rounds: [Round; PARTS * 2],
    len: usize,
}

/// The ways [`Outline::way_out`] looks first, over the ground, a sixteenth of a turn apart.
const WAYS: [(f32, f32); 16] = {
    const A: f32 = 0.923_879_5;
    const B: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const C: f32 = 0.382_683_43;
    [
        (1.0, 0.0),
        (A, C),
        (B, B),
        (C, A),
        (0.0, 1.0),
        (-C, A),
        (-B, B),
        (-A, C),
        (-1.0, 0.0),
        (-A, -C),
        (-B, -B),
        (-C, -A),
        (0.0, -1.0),
        (C, -A),
        (B, -B),
        (A, -C),
    ]
};

impl Outline {
    /// How far along the way (`x`, `z`) (unit) the furthest of it is from the origin, and which round
    /// that is of.
    fn reaches(&self, (x, z): (f32, f32)) -> (f32, usize) {
        let mut most = (f32::NEG_INFINITY, 0);
        for (i, r) in self.rounds[..self.len].iter().enumerate() {
            let far = r.x * x + r.z * z + r.radius;
            if far > most.0 {
                most = (far, i);
            }
        }
        most
    }

    /// The shortest way from the origin out of it. The line round it is nowhere hollow: a shortest way
    /// out, of those near it, is one it reaches least far along, straight out of one of its rounds or
    /// square to the line between two; a long body has one on either side.
    fn way_out(&self, lean: Vec3) -> Vec3 {
        /// Two ways out this near as short as each other (metres) are as good.
        const ALIKE: f32 = 0.03;
        if self.len == 0 {
            return Vec3::ZERO;
        }
        let mut looked = [(0.0, 0); WAYS.len()];
        for (seen, way) in looked.iter_mut().zip(WAYS) {
            *seen = self.reaches(way);
            // Clear of it, looked at from there.
            if seen.0 <= CLEAR {
                return Vec3::ZERO;
            }
        }
        let lean = lean.horizontal().normalize_or_zero() * ALIKE;
        let mut least = (f32::INFINITY, Vec3::ZERO);
        for k in 0..WAYS.len() {
            let (before, after) = ((k + WAYS.len() - 1) % WAYS.len(), (k + 1) % WAYS.len());
            if looked[k].0 > looked[before].0 || looked[k].0 >= looked[after].0 {
                continue;
            }
            let (far, way) = self.least_between((WAYS[before], looked[before].1), (WAYS[after], looked[after].1));
            if far <= CLEAR {
                return Vec3::ZERO;
            }
            let score = far - (lean.x * way.0 + lean.z * way.1);
            if score < least.0 {
                least = (score, Vec3::new(way.0 * far, 0.0, way.1 * far));
            }
        }
        least.1
    }

    /// The way it reaches least far along between the ways `a` and `b`, each with the round it reaches
    /// that far with; and how far.
    fn least_between(&self, mut a: ((f32, f32), usize), mut b: ((f32, f32), usize)) -> (f32, (f32, f32)) {
        /// How often what is between them is halved before the two rounds there are known.
        const HALVES: u32 = 6;
        let half = |a: (f32, f32), b: (f32, f32)| {
            let (x, z) = (a.0 + b.0, a.1 + b.1);
            let by = 1.0 / (x * x + z * z).sqrt();
            (x * by, z * by)
        };
        for _ in 0..HALVES {
            let mid = half(a.0, b.0);
            let on = self.reaches(mid).1;
            // On the side its reach falls towards.
            let r = &self.rounds[on];
            if r.z * mid.0 - r.x * mid.1 < 0.0 { a = (mid, on) } else { b = (mid, on) }
        }
        let near = half(a.0, b.0);
        let far = self.reaches(near).0;
        // Of the two, whichever it reaches less far along: rounding, or a third round between them.
        match straight(&self.rounds[a.1], &self.rounds[b.1], near).map(|way| (self.reaches(way).0, way)) {
            Some(exact) if exact.0 <= far => exact,
            _ => (far, near),
        }
    }
}

/// The way (unit) straight out of the round `a` past the origin, where `b` is the same, or square to
/// the line laid against both, whichever side of it `near` is.
fn straight(a: &Round, b: &Round, near: (f32, f32)) -> Option<(f32, f32)> {
    let (x, z) = (a.x - b.x, a.z - b.z);
    let apart = (x * x + z * z).sqrt();
    if apart <= 1e-6 {
        let off = (a.x * a.x + a.z * a.z).sqrt();
        return (off > 1e-6).then(|| (-a.x / off, -a.z / off));
    }
    // Along it, both reach as far.
    let (x, z, along) = (x / apart, z / apart, (b.radius - a.radius) / apart);
    let across = (1.0 - along * along).max(0.0).sqrt();
    let across = if x * near.1 - z * near.0 < 0.0 { -across } else { across };
    Some((x * along - z * across, z * along + x * across))
}

/// The two ends of what `part` is at the heights `who` covers, as rounds; none where it is over or
/// under all of them.
fn rounds(who: &Upright, part: &Part) -> [Option<Round>; 2] {
    let sum = part.radius + who.radius + CLEAR;
    let (foot, head) = (who.centre.y - who.reach, who.centre.y + who.reach);
    let (low, high) = if part.from.y <= part.to.y { (part.from, part.to) } else { (part.to, part.from) };
    if low.y - head >= sum || foot - high.y >= sum {
        return [None; 2];
    }
    let along = high - low;
    let run = (along.x * along.x + along.z * along.z).sqrt();
    // One end: where the part goes over their head, or under their foot, if it does (`past`: how much
    // of it is beyond there, over the ground, and which way).
    let end = |p: Vec3, past: f32, on: f32| {
        let over = (p.y - head).max(foot - p.y).max(0.0);
        let radius = (sum * sum - over * over).max(0.0).sqrt();
        // Slanting, it goes on past their height a little further than it is round.
        let mut further = 0.0;
        if past > 0.0 && !integra_kernel::fault!("spatial.outline_forgets_slant") {
            let slope = run / along.y;
            let long = (1.0 + slope * slope).sqrt();
            let ends = over + past / slope;
            if sum * slope >= ends * long {
                further = past + (sum * sum - ends * ends).max(0.0).sqrt() - radius;
            } else if sum * slope > over * long {
                further = sum * long - over * slope - radius;
            }
        }
        let at = p + along * (further * on / run.max(1e-9)) - who.centre;
        Some(Round { x: at.x, z: at.z, radius })
    };
    let slants = along.y > 1e-5 && run > 1e-5;
    let cut = |y: f32| ((y - low.y) / along.y).clamp(0.0, 1.0);
    let bottom = if slants && low.y < foot {
        let share = cut(foot);
        end(low + along * share, run * share, -1.0)
    } else {
        end(if low.y < foot && along.y > 0.0 { low + along * cut(foot) } else { low }, 0.0, 0.0)
    };
    let top = if slants && high.y > head {
        let share = cut(head);
        end(low + along * share, run * (1.0 - share), 1.0)
    } else {
        end(if high.y > head && along.y > 0.0 { low + along * cut(head) } else { high }, 0.0, 0.0)
    };
    [bottom, top]
}

/// From the nearest point of `part`'s middle line to the nearest of `who`'s, if nearer than `sum`.
fn within(who: &Upright, part: &Part, sum: f32) -> Option<Vec3> {
    let (at, along) = (who.centre - part.from, part.to - part.from);
    // The nearest over the ground: no two points are nearer than that, and at a height `who` covers
    // it is the nearest of all.
    let lies = along.x * along.x + along.z * along.z;
    let share = if lies > 1e-9 { ((at.x * along.x + at.z * along.z) / lies).clamp(0.0, 1.0) } else { 0.0 };
    let apart = at - along * share;
    if apart.x * apart.x + apart.z * apart.z >= sum * sum {
        return None;
    }
    if apart.y.abs() <= who.reach {
        return Some(Vec3::new(apart.x, 0.0, apart.z));
    }
    let up = Vec3::UP * who.reach;
    let (p, q) = closest_between(who.centre - up, who.centre + up, part.from, part.to);
    let apart = p - q;
    (apart.length_squared() < sum * sum).then_some(apart)
}

/// The points of the segments `a0`–`a1` and `b0`–`b1` nearest each other (Ericson, *Real-Time
/// Collision Detection*, 5.1.9): of two that run alike, the pair nearest `b0`'s end.
pub fn closest_between(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> (Vec3, Vec3) {
    let (d1, d2, r) = (a1 - a0, b1 - b0, a0 - b0);
    let (a, e, f) = (d1.length_squared(), d2.length_squared(), d2.dot(r));
    const POINT: f32 = 1e-10;
    let (s, t) = if a <= POINT && e <= POINT {
        (0.0, 0.0)
    } else if a <= POINT {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= POINT {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            // Alike to rounding: any point does, the first then the second set from it.
            let s = if denom > 1e-6 * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let t = (b * s + f) / e;
            if t < 0.0 {
                ((-c / a).clamp(0.0, 1.0), 0.0)
            } else if t > 1.0 {
                (((b - c) / a).clamp(0.0, 1.0), 1.0)
            } else {
                (s, t)
            }
        }
    };
    (a0 + d1 * s, b0 + d2 * t)
}

/// The interval of `from + dir·t` within `radius` of the segment `a`–`b`, if it ever is.
fn passes(from: Vec3, dir: Vec3, a: Vec3, b: Vec3, radius: f32) -> Option<(f32, f32)> {
    let ball = |c: Vec3| -> Option<(f32, f32)> {
        let (o, dd) = (from - c, dir.length_squared());
        let half = o.dot(dir);
        let disc = half * half - dd * (o.length_squared() - radius * radius);
        (dd > 0.0 && disc >= 0.0).then(|| {
            let root = disc.sqrt();
            ((-half - root) / dd, (-half + root) / dd)
        })
    };
    let ends = [ball(a), ball(b)];
    // Its round side, between its ends.
    let (axis, o) = (b - a, from - a);
    let (aa, ad, ao) = (axis.length_squared(), axis.dot(dir), axis.dot(o));
    let side = (aa > 1e-10)
        .then(|| {
            // The line and its start square to the axis, times the axis' length.
            let qa = aa * dir.length_squared() - ad * ad;
            let qb = aa * o.dot(dir) - ao * ad;
            let qc = aa * o.length_squared() - ao * ao - radius * radius * aa;
            // Between its ends: where the axis' own coordinate is from 0 to 1.
            let slab = if ad.abs() > 1e-12 {
                let (t0, t1) = (-ao / ad, (aa - ao) / ad);
                Some((t0.min(t1), t0.max(t1)))
            } else {
                (0.0..=aa).contains(&ao).then_some((f32::NEG_INFINITY, f32::INFINITY))
            }?;
            let round = if qa > 1e-12 * aa {
                let disc = qb * qb - qa * qc;
                (disc >= 0.0).then(|| {
                    let root = disc.sqrt();
                    ((-qb - root) / qa, (-qb + root) / qa)
                })
            } else {
                // Along the axis: within it all the way, or never.
                (qc <= 0.0).then_some((f32::NEG_INFINITY, f32::INFINITY))
            }?;
            let (enter, exit) = (slab.0.max(round.0), slab.1.min(round.1));
            (enter <= exit).then_some((enter, exit))
        })
        .flatten();
    // A capsule is convex: what the line has of it is one stretch.
    ends.into_iter().flatten().chain(side).reduce(|x, y| (x.0.min(y.0), x.1.max(y.1)))
}

/// The share of the step `dir` from `from` at which it comes within `radius` of the segment
/// `a`–`b`: 0 if it begins there.
fn enters(from: Vec3, dir: Vec3, a: Vec3, b: Vec3, radius: f32) -> Option<f32> {
    if (from - closest_on_segment(a, b, from).0).length_squared() <= radius * radius {
        return Some(0.0);
    }
    let (enter, _) = passes(from, dir, a, b, radius)?;
    (0.0..=1.0).contains(&enter).then_some(enter)
}

// ---- fitting ------------------------------------------------------------------------------------

/// The one capsule that stands best for `points`: along the line they spread out along the most, its
/// radius and its ends what holds `held` (0..1) of them. Given the same flesh as many poses have it,
/// it holds that share of where it ever is. For a tool that fits parts to a posed mesh; it
/// allocates, and no rule asks it.
pub fn fit(points: &[Vec3], held: f32) -> Part {
    if points.is_empty() {
        return Part::default();
    }
    let mean = points.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / points.len() as f32);
    // The covariance's leading direction, by power iteration from each axis' own spread.
    let mut c = [[0.0f32; 3]; 3];
    for p in points {
        let d = (*p - mean).into_array();
        for (i, row) in c.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += d[i] * d[j];
            }
        }
    }
    let widest = (0..3).fold(0, |w, i| if c[i][i] > c[w][w] { i } else { w });
    let mut axis = Vec3::from_array(c[widest]).normalize_or(Vec3::UP);
    for _ in 0..64 {
        let a = axis.into_array();
        let turned = std::array::from_fn(|i| c[i][0] * a[0] + c[i][1] * a[1] + c[i][2] * a[2]);
        axis = Vec3::from_array(turned).normalize_or(axis);
    }
    let share = |v: &mut Vec<f32>, at: f32| {
        v.sort_by(f32::total_cmp);
        v[((v.len() - 1) as f32 * at.clamp(0.0, 1.0)) as usize]
    };
    let trim = (1.0 - held) * 0.5;
    let radius = share(&mut points.iter().map(|p| (*p - mean - axis * (*p - mean).dot(axis)).length()).collect(), held);
    let mut along: Vec<f32> = points.iter().map(|p| (*p - mean).dot(axis)).collect();
    let (low, high) = (share(&mut along, trim) + radius, share(&mut along, 1.0 - trim) - radius);
    let (low, high) = if low <= high { (low, high) } else { ((low + high) * 0.5, (low + high) * 0.5) };
    Part { from: mean + axis * low, to: mean + axis * high, radius }
}

/// How well a body's parts stand for the points of its mesh ([`Compound::coverage`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    /// The share of the points outside every part, and of those more than `loose` outside.
    pub outside: f32,
    pub far_outside: f32,
    /// How far the furthest point sticks out of the parts, and what 95 of 100 points stay within.
    pub sticks_out: f32,
    pub sticks_out_95: f32,
    /// The share of the parts' own surface further than `loose` from any point: where a blade would
    /// strike nothing drawn.
    pub empty: f32,
}

impl Compound {
    /// How well it stands for the mesh whose points are `points` (posed as it is): what of the mesh
    /// lies outside it, how far, and how much of its own surface has nothing drawn within `loose`
    /// metres. For a tool; it allocates, and no rule asks it.
    pub fn coverage(&self, points: &[Vec3], loose: f32) -> Coverage {
        if points.is_empty() || self.is_empty() {
            return Coverage { outside: 1.0, far_outside: 1.0, empty: 1.0, ..Coverage::default() };
        }
        let mut out: Vec<f32> = points.iter().map(|p| self.distance_to(*p)).collect();
        out.sort_by(f32::total_cmp);
        let n = out.len() as f32;
        let past = |d: f32| (out.len() - out.partition_point(|v| *v <= d)) as f32 / n;
        // Its surface, looked at round each part, but where another part holds it.
        let (mut seen, mut empty) = (0u32, 0u32);
        for (i, part) in self.there() {
            let axis = part.to - part.from;
            let along = axis.normalize_or(Vec3::UP);
            let side =
                along.cross(if along.y.abs() < 0.9 { Vec3::UP } else { Vec3::new(1.0, 0.0, 0.0) }).normalize_or_zero();
            let other = along.cross(side);
            for step in 0..=6 {
                for turn in 0..12 {
                    let angle = turn as f32 * (std::f32::consts::TAU / 12.0);
                    let round = side * integra_kernel::math::cos(angle) + other * integra_kernel::math::sin(angle);
                    let at = part.from + axis * (step as f32 / 6.0) + round * part.radius;
                    if self.there().any(|(j, p)| j != i && p.distance(at) < 0.0) {
                        continue;
                    }
                    seen += 1;
                    if !points.iter().any(|p| (*p - at).length_squared() <= loose * loose) {
                        empty += 1;
                    }
                }
            }
        }
        Coverage {
            outside: past(0.0),
            far_outside: past(loose),
            sticks_out: out[out.len() - 1],
            sticks_out_95: out[((out.len() - 1) as f32 * 0.95) as usize],
            empty: empty as f32 / seen.max(1) as f32,
        }
    }
}

#[cfg(test)]
mod tests;
