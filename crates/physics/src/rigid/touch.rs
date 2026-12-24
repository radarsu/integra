//! Where two convex solids touch: the way out of each other that is shortest (separating axes),
//! and up to four points that hold one on the other.

use super::block::{Block, CORNERS, Side};
use integra_kernel::math::{Vec3, closest_on_segment};

/// Two edges are what touches only where they are this much further apart (or less deep) than any
/// face says, metres: what rests on a face rests on it whatever rounding says of its edges.
const EDGE: f32 = 0.01;
/// The second of two faces is the one touched only where it says so by this much, metres, so a
/// contact does not change sides from tick to tick.
const SECOND: f32 = 0.002;

/// Points at which one solid holds another, with how far apart the two are there (negative: how
/// deep).
#[derive(Clone, Copy, Debug)]
pub struct Patch {
    /// From the second solid towards the first.
    pub normal: Vec3,
    pub points: [(Vec3, f32); 4],
    pub count: usize,
}

impl Patch {
    pub fn points(&self) -> &[(Vec3, f32)] {
        &self.points[..self.count]
    }

    fn one(normal: Vec3, at: Vec3, apart: f32) -> Patch {
        let mut points = [(Vec3::ZERO, 0.0); 4];
        points[0] = (at, apart);
        Patch { normal, points, count: 1 }
    }
}

/// How far `other` is out of the face of `of` it is furthest out of, and which face that is.
/// Stops at the first that has it further off than `margin`.
fn out_of(of: &Block, other: &Block, margin: f32) -> (f32, usize) {
    let mut best = (f32::MIN, 0);
    for (k, side) in of.sides().iter().enumerate() {
        let apart = other.span(side.normal).0 - side.offset;
        if apart > best.0 {
            best = (apart, k);
            if apart > margin {
                break;
            }
        }
    }
    best
}

/// Where `a` and `b` touch or come within `margin` of it; `None` if they are further apart.
pub fn touch(a: &Block, b: &Block, margin: f32) -> Option<Patch> {
    let (from_b, side_b) = out_of(b, a, margin);
    if from_b > margin {
        return None;
    }
    let (from_a, side_a) = out_of(a, b, margin);
    if from_a > margin {
        return None;
    }
    let face = if from_a > from_b { from_a } else { from_b };
    let mut edge = (face + EDGE, Vec3::ZERO, [0u8; 2]);
    for (i, u) in a.ways().iter().enumerate() {
        for (j, v) in b.ways().iter().enumerate() {
            let across = u.cross(*v);
            let square = across.length_squared();
            // Two that run alike are a matter of faces.
            if square < 1e-4 {
                continue;
            }
            let n = across * (1.0 / square.sqrt());
            let ((lo_a, hi_a), (lo_b, hi_b)) = (a.span(n), b.span(n));
            let (up, down) = (lo_a - hi_b, lo_b - hi_a);
            let (apart, n) = if up > down { (up, n) } else { (down, -n) };
            if apart > margin {
                return None;
            }
            if apart > edge.0 {
                edge = (apart, n, [i as u8, j as u8]);
            }
        }
    }
    if edge.1 != Vec3::ZERO {
        let (apart, n, [i, j]) = edge;
        let (p, q) = (outermost(a, i, -n), outermost(b, j, n));
        let (p, q) = nearest(p, q);
        return Some(Patch::one(n, (p + q) * 0.5, apart));
    }
    // Of two slivers whose corners across are one ([`Block::sides`]), neither has a face for the
    // other to lie on.
    if from_a > from_b + SECOND {
        let mut patch = rest(a, a.sides().get(side_a)?, b, margin)?;
        patch.normal = -patch.normal;
        Some(patch)
    } else {
        rest(b, b.sides().get(side_b)?, a, margin)
    }
}

/// The edge of `of` along its direction `way` that is furthest towards `n`.
fn outermost(of: &Block, way: u8, n: Vec3) -> [Vec3; 2] {
    let mut best = (f32::MIN, [Vec3::ZERO; 2]);
    for edge in of.edges().iter().filter(|e| e.way == way) {
        let ends = edge.ends.map(|k| of.corner(k));
        let far = (ends[0] + ends[1]).dot(n);
        if far > best.0 {
            best = (far, ends);
        }
    }
    best.1
}

/// The nearest points of two segments that do not run alike.
fn nearest([p0, p1]: [Vec3; 2], [q0, q1]: [Vec3; 2]) -> (Vec3, Vec3) {
    let (u, v, w) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, b, c, d, e) = (u.dot(u), u.dot(v), v.dot(v), u.dot(w), v.dot(w));
    let whole = a * c - b * b;
    let s = if whole > 1e-9 { ((b * e - c * d) / whole).clamp(0.0, 1.0) } else { 0.5 };
    let p = p0 + u * s;
    let q = closest_on_segment(q0, q1, p).0;
    (closest_on_segment(p0, p1, q).0, q)
}

/// What of `other` lies on the face `base` of `under`, within `margin` of it.
fn rest(under: &Block, base: &Side, other: &Block, margin: f32) -> Option<Patch> {
    let n = base.normal;
    // The face of the other that looks at it most squarely.
    let mut facing = (f32::MAX, 0);
    for (k, side) in other.sides().iter().enumerate() {
        let d = side.normal.dot(n);
        if d < facing.0 {
            facing = (d, k);
        }
    }
    let mut points = Outline::default();
    match other.sides().get(facing.1) {
        Some(face) => face.around().iter().for_each(|k| points.push(other.corner(*k))),
        // A sliver without a face lies on it by its corners.
        None => other.corners().iter().for_each(|p| points.push(*p)),
    }
    let around = base.around();
    for k in 0..around.len() {
        let (from, to) = (under.corner(around[k]), under.corner(around[(k + 1) % around.len()]));
        points = points.within(from, (to - from).cross(n));
    }
    let mut found = [(Vec3::ZERO, 0.0f32); ROOM];
    let mut count = 0;
    for p in points.points() {
        let apart = p.dot(n) - base.offset;
        if apart <= margin {
            found[count] = (*p - n * (apart * 0.5), apart);
            count += 1;
        }
    }
    if count == 0 {
        // Beside the face, not over it: held by the corner that is deepest, if any is.
        let deepest = other.corners().iter().copied().reduce(|a, b| if b.dot(n) < a.dot(n) { b } else { a })?;
        let apart = deepest.dot(n) - base.offset;
        return (apart <= 0.0 && !integra_kernel::fault!("physics.beside_a_face_is_free"))
            .then(|| Patch::one(n, deepest - n * (apart * 0.5), apart));
    }
    let (points, count) = widest(&found[..count], n);
    Some(Patch { normal: n, points, count })
}

/// Room for an outline cut to another's.
const ROOM: usize = 2 * CORNERS;

/// An outline while it is cut to another's.
#[derive(Clone, Copy)]
struct Outline {
    at: [Vec3; ROOM],
    count: usize,
}

impl Default for Outline {
    fn default() -> Outline {
        Outline { at: [Vec3::ZERO; ROOM], count: 0 }
    }
}

impl Outline {
    fn points(&self) -> &[Vec3] {
        &self.at[..self.count]
    }

    fn push(&mut self, p: Vec3) {
        if self.count < ROOM {
            self.at[self.count] = p;
            self.count += 1;
        }
    }

    /// What of it is not out past `from` along `out`.
    fn within(&self, from: Vec3, out: Vec3) -> Outline {
        let mut kept = Outline::default();
        let points = self.points();
        let past = |p: Vec3| (p - from).dot(out);
        for k in 0..points.len() {
            let (a, b) = (points[k], points[(k + 1) % points.len()]);
            let (past_a, past_b) = (past(a), past(b));
            if past_a <= 0.0 {
                kept.push(a);
            }
            if (past_a < 0.0 && past_b > 0.0) || (past_a > 0.0 && past_b < 0.0) {
                kept.push(a + (b - a) * (past_a / (past_a - past_b)));
            }
        }
        kept
    }
}

/// At most four of `found` that hold as well as all of them: the deepest, the one furthest from
/// it, and the furthest to either side of the line between.
pub fn widest(found: &[(Vec3, f32)], n: Vec3) -> ([(Vec3, f32); 4], usize) {
    let mut out = [(Vec3::ZERO, 0.0); 4];
    if found.len() <= 4 {
        out[..found.len()].copy_from_slice(found);
        return (out, found.len());
    }
    let most = |worth: &dyn Fn(Vec3, f32) -> f32| {
        let mut best = (f32::MIN, 0);
        for (k, (at, apart)) in found.iter().enumerate() {
            let w = worth(*at, *apart);
            if w > best.0 {
                best = (w, k);
            }
        }
        best.1
    };
    let first = most(&|_, apart| -apart);
    let a = found[first].0;
    let second = most(&|at, _| (at - a).length_squared());
    let across = (found[second].0 - a).cross(n);
    let picked = [first, second, most(&|at, _| (at - a).dot(across)), most(&|at, _| -(at - a).dot(across))];
    let mut count = 0;
    for (k, pick) in picked.iter().enumerate() {
        if !picked[..k].contains(pick) {
            out[count] = found[*pick];
            count += 1;
        }
    }
    (out, count)
}
