//! Convex solids: what everything solid in a world is, exactly as it is drawn.
//!
//! A [`Hull`] is an axis-aligned box with up to [`Hull::CUTS`] planes cutting it: a box stays a
//! box (no cuts), a pitched roof is its box cut by its two slopes (a hip roof by four), a sector of
//! a round wall is its box cut by the wall's outer face and the two radii it lies between, a slice
//! of a bridge's deck by the deck's slope, its edges and its ends. The renderer draws a hull's
//! faces ([`Hull::faces`]) and collision meets the same planes, so what is drawn is what is
//! collided with, to the last millimetre.
//!
//! **Probes.** Every query takes the shape that asks ([`Probe`]): a point (a ray, a line of sight),
//! a ball (a camera), a box (a shot, a prop) or a walker (a body on its feet: a box against walls
//! and ceilings, the middle of its soles on what it can stand on). A probe meets a hull where its
//! centre meets the hull grown by the probe: each plane pushed out by how far the probe reaches
//! along its normal (the Minkowski sum, plane by plane, as Quake's brushes are clipped). That is
//! exact on every face of a box against any hull whose cuts each contain an axis (gables, hips,
//! upright faces of any direction); where two slanted cuts meet at an edge running in no axis's
//! plane (a cone's ridges), a box is held off by at most a few centimetres more than it would be.
//! It never reaches in.
//!
//! Deterministic like the rules: basic IEEE operations and `sqrt` only, no hash maps, so the
//! server and every browser compute the same hulls and the same contacts bit for bit.

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::serde::{Deserialize, Serialize};

/// A plane: the points `p` with `normal · p == offset`. What it bounds lies on the side
/// `normal · p <= offset` (the normal points out of the solid).
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(crate = "integra_kernel::serde")]
pub struct Plane {
    /// Unit length.
    pub normal: Vec3,
    pub offset: f32,
}

impl Plane {
    /// The plane through `point` facing `normal` (made unit here; it must not be zero).
    pub fn through(point: Vec3, normal: Vec3) -> Plane {
        let n = normal.normalize_or_zero();
        debug_assert!(n != Vec3::ZERO, "a plane needs a direction");
        Plane { normal: n, offset: n.dot(point) }
    }

    /// How far `p` is in front of the plane (negative behind it: inside what it bounds).
    pub fn distance(&self, p: Vec3) -> f32 {
        self.normal.dot(p) - self.offset
    }

    /// The plane moved by `by`.
    pub fn translated(&self, by: Vec3) -> Plane {
        Plane { normal: self.normal, offset: self.offset + self.normal.dot(by) }
    }

    /// The plane turned about +Y by `turns` quarter turns (+Z to +X to -Z to -X) about the origin.
    pub fn turned(&self, turns: u32) -> Plane {
        Plane { normal: quarter(self.normal, turns), offset: self.offset }
    }
}

/// `v` turned about +Y by `turns` quarter turns (+Z to +X to -Z to -X): exact, swaps and signs.
pub fn quarter(v: Vec3, turns: u32) -> Vec3 {
    match turns & 3 {
        0 => v,
        1 => Vec3::new(v.z, v.y, -v.x),
        2 => Vec3::new(-v.x, v.y, -v.z),
        _ => Vec3::new(-v.z, v.y, v.x),
    }
}

/// The six faces of a box, as the planes of [`Hull::planes`] list them: -X, +X, -Y, +Y, -Z, +Z.
pub const BOX_NORMALS: [Vec3; 6] = [
    Vec3::new(-1.0, 0.0, 0.0),
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(0.0, -1.0, 0.0),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.0, 0.0, -1.0),
    Vec3::new(0.0, 0.0, 1.0),
];

/// The shape a query is asked for: what meets a hull when its centre meets the hull grown by it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Probe {
    /// A point: a ray, a line of sight.
    Point,
    /// A ball of this radius (a camera): every plane pushed out by it.
    Ball(f32),
    /// A box of these half extents (a shot, a prop).
    Box(Vec3),
    /// A body on its feet, of these half extents: a box against walls, ceilings and anything too
    /// steep to stand on, and the middle of its soles (the box's bottom centre) against faces that
    /// face up at least `walkable` (the cosine of the steepest slope stood on). On a roof its feet
    /// are on the roof, not its box's lowest corner.
    Walker { half: Vec3, walkable: f32 },
}

impl Probe {
    /// How far the probe reaches from its centre along `n` (a unit vector, a plane's normal):
    /// what the plane is pushed out by for it.
    pub fn reach(&self, n: Vec3) -> f32 {
        match *self {
            Probe::Point => 0.0,
            Probe::Ball(r) => r,
            Probe::Box(h) => box_reach(n, h),
            Probe::Walker { half, walkable } => {
                if n.y >= walkable {
                    n.y * half.y
                } else {
                    box_reach(n, half)
                }
            }
        }
    }
}

fn box_reach(n: Vec3, h: Vec3) -> f32 {
    n.x.abs() * h.x + n.y.abs() * h.y + n.z.abs() * h.z
}

/// Where a moving probe first touches a hull ([`Hull::sweep`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The share of the motion before it touches, 0..=1 (0: already touching and moving in).
    pub t: f32,
    /// The face it touches: its outward normal.
    pub normal: Vec3,
}

/// How far into or out of a face a motion may point, as a share of its length, and still go along
/// it ([`Hull::sweep`]): rounding (a dot product of a few terms near one each is good to a few parts
/// in ten million), with room to spare, and still far less than anything moves into a face.
const ALONG: f32 = 1e-5;

/// A face of a hull: its plane and its corners, counter-clockwise seen from outside.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub plane: Plane,
    pub points: Vec<Vec3>,
}

/// A convex solid: an axis-aligned box cut by up to [`Hull::CUTS`] planes. Its box is tight
/// (each of its faces touches what the cuts leave), and every cut it keeps cuts something off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "integra_kernel::serde")]
pub struct Hull {
    pub bounds: Aabb,
    cuts: [Plane; Hull::CUTS],
    count: u8,
}

impl From<Aabb> for Hull {
    fn from(bounds: Aabb) -> Hull {
        Hull::boxed(bounds)
    }
}

impl Hull {
    /// The most cuts a hull carries.
    pub const CUTS: usize = 6;
    /// Room for the corners round one of its faces while it is cut out: a square's four, one more
    /// for each of the planes that cuts it, and as many again for corners rounding splits in two.
    pub const AROUND: usize = 4 + 2 * (6 + Hull::CUTS);
    /// What a cut must take off a box to be kept, and how far apart two corners must be to be
    /// two, metres.
    const SLIVER: f32 = 1e-4;

    /// A box.
    pub const fn boxed(bounds: Aabb) -> Hull {
        Hull { bounds, cuts: [Plane { normal: Vec3::ZERO, offset: 0.0 }; Hull::CUTS], count: 0 }
    }

    /// `bounds` cut by `cuts` (at most [`Hull::CUTS`]): its box shrunk to what is left, cuts that
    /// take nothing off dropped. `None` if nothing is left (or no more than a sliver).
    pub fn cut(bounds: Aabb, cuts: &[Plane]) -> Option<Hull> {
        assert!(cuts.len() <= Hull::CUTS, "a hull carries at most {} cuts", Hull::CUTS);
        let mut hull = Hull::boxed(bounds);
        for (k, c) in cuts.iter().enumerate() {
            hull.cuts[k] = *c;
        }
        hull.count = cuts.len() as u8;
        if cuts.is_empty() {
            return (bounds.max.x - bounds.min.x > Hull::SLIVER
                && bounds.max.y - bounds.min.y > Hull::SLIVER
                && bounds.max.z - bounds.min.z > Hull::SLIVER)
                .then_some(hull);
        }
        let faces = hull.faces();
        if faces.len() < 4 {
            return None;
        }
        let (mut lo, mut hi) = (faces[0].points[0], faces[0].points[0]);
        for p in faces.iter().flat_map(|f| f.points.iter()) {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        // Where the box's own face still bounds it (to within rounding), it keeps it exactly.
        for axis in 0..3 {
            if (lo.axis(axis) - bounds.min.axis(axis)).abs() <= Hull::SLIVER {
                lo.set_axis(axis, bounds.min.axis(axis));
            }
            if (hi.axis(axis) - bounds.max.axis(axis)).abs() <= Hull::SLIVER {
                hi.set_axis(axis, bounds.max.axis(axis));
            }
        }
        if hi.x - lo.x <= Hull::SLIVER || hi.y - lo.y <= Hull::SLIVER || hi.z - lo.z <= Hull::SLIVER {
            return None;
        }
        // Keep the cuts that are a face of what is left, in the order given.
        let mut kept = [Plane::default(); Hull::CUTS];
        let mut count = 0;
        for c in cuts {
            if faces.iter().any(|f| f.plane == *c) {
                kept[count] = *c;
                count += 1;
            }
        }
        Some(Hull { bounds: Aabb { min: lo, max: hi }, cuts: kept, count: count as u8 })
    }

    /// The planes that cut the box.
    pub fn cuts(&self) -> &[Plane] {
        &self.cuts[..self.count as usize]
    }

    /// Whether it is its box.
    pub fn is_box(&self) -> bool {
        self.count == 0
    }

    /// Its box's six faces ([`BOX_NORMALS`] order), then its cuts.
    pub fn planes(&self) -> impl Iterator<Item = Plane> + '_ {
        let b = &self.bounds;
        let faces = [
            Plane { normal: BOX_NORMALS[0], offset: -b.min.x },
            Plane { normal: BOX_NORMALS[1], offset: b.max.x },
            Plane { normal: BOX_NORMALS[2], offset: -b.min.y },
            Plane { normal: BOX_NORMALS[3], offset: b.max.y },
            Plane { normal: BOX_NORMALS[4], offset: -b.min.z },
            Plane { normal: BOX_NORMALS[5], offset: b.max.z },
        ];
        faces.into_iter().chain(self.cuts().iter().copied())
    }

    /// The hull moved by `by`.
    pub fn translated(&self, by: Vec3) -> Hull {
        let mut h = *self;
        h.bounds = self.bounds.translated(by);
        for c in &mut h.cuts[..self.count as usize] {
            *c = c.translated(by);
        }
        h
    }

    /// The hull turned about +Y by `turns` quarter turns about the origin (exact).
    pub fn turned(&self, turns: u32) -> Hull {
        let (a, b) = (quarter(self.bounds.min, turns), quarter(self.bounds.max, turns));
        let mut h = *self;
        h.bounds = Aabb { min: a.min(b), max: a.max(b) };
        for c in &mut h.cuts[..self.count as usize] {
            *c = c.turned(turns);
        }
        h
    }

    /// How deep a probe centred at `at` is in the hull: the least it must move, through any one
    /// face, to be clear of it (positive inside; negative is how far it is from the nearest face's
    /// plane outside, a lower bound on how far it is from the hull).
    pub fn depth(&self, at: Vec3, probe: Probe) -> f32 {
        let mut depth = f32::INFINITY;
        for p in self.planes() {
            let d = p.offset + probe.reach(p.normal) - p.normal.dot(at);
            if d < depth {
                depth = d;
            }
        }
        depth
    }

    /// Whether a probe centred at `at` is inside the hull by more than `tolerance`.
    pub fn holds(&self, at: Vec3, probe: Probe, tolerance: f32) -> bool {
        self.depth(at, probe) > tolerance
    }

    /// Whether a box overlaps the hull (touching faces do not).
    pub fn overlaps(&self, b: &Aabb) -> bool {
        self.bounds.overlaps(b) && self.depth(b.center(), Probe::Box(b.half_extents())) > 0.0
    }

    /// Whether the point `p` is in the hull (on its faces counts).
    pub fn contains(&self, p: Vec3) -> bool {
        self.depth(p, Probe::Point) >= 0.0
    }

    /// Where the ray `origin + t·dir` is inside the hull grown by `probe`: `(t_enter, t_exit)`, in
    /// multiples of `dir`, with the face it enters through; `None` if it misses or the hull is
    /// entirely behind the origin. `t_enter` is negative when the origin is inside (the face then
    /// is the one it would have entered by).
    pub fn ray_probe(&self, origin: Vec3, dir: Vec3, probe: Probe) -> Option<(f32, f32, Vec3)> {
        let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut normal = Vec3::ZERO;
        for p in self.planes() {
            let reach = p.offset + probe.reach(p.normal);
            let dist = p.normal.dot(origin) - reach;
            let speed = p.normal.dot(dir);
            if speed == 0.0 {
                if dist > 0.0 {
                    return None;
                }
                continue;
            }
            let t = -dist / speed;
            if speed < 0.0 {
                if t > enter {
                    enter = t;
                    normal = p.normal;
                }
            } else if t < exit {
                exit = t;
            }
            if enter > exit {
                return None;
            }
        }
        (exit >= 0.0).then_some((enter, exit, normal))
    }

    /// [`Hull::ray_probe`] for a point: `(t_enter, t_exit)`, as [`Aabb::ray`] gives them.
    pub fn ray(&self, origin: Vec3, dir: Vec3) -> Option<(f32, f32)> {
        self.ray_probe(origin, dir, Probe::Point).map(|(a, b, _)| (a, b))
    }

    /// Where a probe moving from `from` by `motion` first touches the hull, kept `skin` clear of
    /// it: the share of the motion it may go and the face it meets. A probe already touching
    /// (within `skin`) meets that face at once if it moves into it, and nothing if it moves away
    /// or along (to within rounding: [`ALONG`]); one that starts inside meets its nearest face at
    /// once if it moves deeper.
    pub fn sweep(&self, from: Vec3, motion: Vec3, probe: Probe, skin: f32) -> Option<Contact> {
        // A motion along a face (a walker going up a ramp: its walk turned along the slope) is
        // parallel to it, though rounding may point it a hair in or out: taken as going into the
        // face it skims, it would meet it at once, be turned along it again, meet it again, and
        // never get anywhere. So within rounding ([`ALONG`]) of parallel, it is parallel.
        let along = ALONG * motion.length();
        let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut normal = Vec3::ZERO;
        for p in self.planes() {
            let reach = p.offset + probe.reach(p.normal) + skin;
            let dist = p.normal.dot(from) - reach;
            let speed = p.normal.dot(motion);
            if speed.abs() <= along {
                // Going along the face: outside it (in its skin, but beyond the face itself) it
                // never meets the hull. A walker in the skin over a floor walks on onto the next
                // floor beside it, level with it, whose side is no wall to it.
                if dist > -skin {
                    return None;
                }
                continue;
            }
            let t = -dist / speed;
            if speed < 0.0 {
                if t > enter {
                    enter = t;
                    normal = p.normal;
                }
            } else if t < exit {
                exit = t;
            }
            if enter > exit {
                return None;
            }
        }
        if enter > 1.0 || exit < 0.0 || normal == Vec3::ZERO {
            return None;
        }
        if enter >= 0.0 {
            return Some(Contact { t: enter, normal });
        }
        // It starts in the skin (or deeper). What it is against are the faces within the skin of
        // it: it meets the nearest it moves into, at once. Deeper than the skin from every face
        // (embedded), it meets the face nearest to leaving by, if it moves deeper. Along a face
        // (to within rounding, as above) is not into it.
        let into = -along;
        let mut nearest = (f32::NEG_INFINITY, Vec3::ZERO);
        let mut against: Option<(f32, Vec3)> = None;
        for p in self.planes() {
            let out = p.normal.dot(from) - (p.offset + probe.reach(p.normal));
            if out > nearest.0 {
                nearest = (out, p.normal);
            }
            if out > -skin && p.normal.dot(motion) < into && against.is_none_or(|(o, _)| out > o) {
                against = Some((out, p.normal));
            }
        }
        if let Some((_, n)) = against {
            return Some(Contact { t: 0.0, normal: n });
        }
        (nearest.0 <= -skin && nearest.1.dot(motion) < 0.0).then_some(Contact { t: 0.0, normal: nearest.1 })
    }

    /// How far a probe at `at` (inside the hull grown by it) must go along `dir` (a unit vector)
    /// to be `skin` clear of it.
    pub fn exit(&self, at: Vec3, dir: Vec3, probe: Probe, skin: f32) -> f32 {
        let mut exit = f32::INFINITY;
        for p in self.planes() {
            let speed = p.normal.dot(dir);
            if speed > 0.0 {
                let t = (p.offset + probe.reach(p.normal) + skin - p.normal.dot(at)) / speed;
                if t < exit {
                    exit = t;
                }
            }
        }
        if exit < 0.0 { 0.0 } else { exit }
    }

    /// What of the upright line through `(x, z)` is in the hull: `(bottom, top)`, if any.
    pub fn column(&self, x: f32, z: f32) -> Option<(f32, f32)> {
        let b = &self.bounds;
        if x < b.min.x || x > b.max.x || z < b.min.z || z > b.max.z {
            return None;
        }
        let (mut lo, mut hi) = (b.min.y, b.max.y);
        for c in self.cuts() {
            let n = c.normal;
            let rest = c.offset - n.x * x - n.z * z;
            if n.y > 0.0 {
                let y = rest / n.y;
                if y < hi {
                    hi = y;
                }
            } else if n.y < 0.0 {
                let y = rest / n.y;
                if y > lo {
                    lo = y;
                }
            } else if rest < 0.0 {
                return None;
            }
        }
        (lo <= hi).then_some((lo, hi))
    }

    /// The top of the hull over `(x, z)`: the height of its upper surface there, if it reaches
    /// over the point.
    pub fn top_at(&self, x: f32, z: f32) -> Option<f32> {
        self.column(x, z).map(|(_, top)| top)
    }

    /// The hull's faces, each its plane's part of the surface, corners counter-clockwise seen
    /// from outside. A plane that only touches the hull along an edge or at a corner has none.
    pub fn faces(&self) -> Vec<Face> {
        let mut faces = Vec::new();
        self.each_face(|plane, points| faces.push(Face { plane, points: points.to_vec() }));
        faces
    }

    /// [`Hull::faces`] one at a time and nothing allocated: `each` is given a face's plane and its
    /// corners (at most [`Hull::AROUND`]).
    pub fn each_face(&self, mut each: impl FnMut(Plane, &[Vec3])) {
        let count = 6 + self.count as usize;
        let mut planes = [Plane::default(); 6 + Hull::CUTS];
        for (at, plane) in planes.iter_mut().zip(self.planes()) {
            *at = plane;
        }
        let planes = &planes[..count];
        for (i, plane) in planes.iter().enumerate() {
            let mut poly = self.seed(plane);
            for (j, other) in planes.iter().enumerate() {
                if j != i {
                    poly = poly.clipped(other);
                    if poly.count < 3 {
                        break;
                    }
                }
            }
            // Corners a hair apart are one (planes meeting at an edge leave a sliver of rounding).
            let mut points = Polygon::default();
            for p in poly.points() {
                if points.points().last().is_none_or(|q| (*q - *p).length_squared() > Hull::SLIVER * Hull::SLIVER) {
                    points.push(*p);
                }
            }
            while points.count > 1
                && (points.at[0] - points.at[points.count - 1]).length_squared() <= Hull::SLIVER * Hull::SLIVER
            {
                points.count -= 1;
            }
            let points = points.points();
            if points.len() < 3 {
                continue;
            }
            // A face thinner than a sliver is an edge.
            let longest = (0..points.len())
                .map(|k| (points[(k + 1) % points.len()] - points[k]).length())
                .fold(0.0f32, |a, b| if b > a { b } else { a });
            if area(points, plane.normal) > Hull::SLIVER * longest {
                each(*plane, points);
            }
        }
    }

    /// Every corner of the hull, once each.
    pub fn corners(&self) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::new();
        for f in self.faces() {
            for p in f.points {
                if !out.iter().any(|q| (*q - p).length_squared() < Hull::SLIVER * Hull::SLIVER) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// The volume of the hull, cubic metres.
    pub fn volume(&self) -> f32 {
        let faces = self.faces();
        let c = self.bounds.center();
        faces.iter().map(|f| area(&f.points, f.plane.normal) * (f.plane.offset - f.plane.normal.dot(c)) / 3.0).sum()
    }

    /// A polygon on `plane` that covers the hull's box there, counter-clockwise seen from outside.
    fn seed(&self, plane: &Plane) -> Polygon {
        let n = plane.normal;
        // Two directions along the plane, `u × v = n`.
        let helper = if n.y.abs() < 0.9 { Vec3::UP } else { Vec3::new(1.0, 0.0, 0.0) };
        let u = helper.cross(n).normalize_or_zero();
        let v = n.cross(u);
        let c = self.bounds.center();
        let centre = c - n * plane.distance(c);
        let r = (self.bounds.max - self.bounds.min).length() + 1.0;
        let mut polygon = Polygon::default();
        for corner in [centre - u * r - v * r, centre + u * r - v * r, centre + u * r + v * r, centre - u * r + v * r] {
            polygon.push(corner);
        }
        polygon
    }
}

/// A convex polygon while a face is cut out of it, in place.
#[derive(Clone, Copy, Default)]
struct Polygon {
    at: [Vec3; Hull::AROUND],
    count: usize,
}

impl Polygon {
    fn points(&self) -> &[Vec3] {
        &self.at[..self.count]
    }

    fn push(&mut self, p: Vec3) {
        self.at[self.count] = p;
        self.count += 1;
    }

    /// What of it lies behind `plane` (Sutherland–Hodgman, one plane).
    fn clipped(&self, plane: &Plane) -> Polygon {
        let poly = self.points();
        let mut out = Polygon::default();
        for k in 0..poly.len() {
            let a = poly[k];
            let b = poly[(k + 1) % poly.len()];
            let (da, db) = (plane.distance(a), plane.distance(b));
            if da <= 0.0 {
                out.push(a);
            }
            if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
                out.push(a + (b - a) * (da / (da - db)));
            }
        }
        out
    }
}

/// The area of a planar polygon facing `n`.
fn area(poly: &[Vec3], n: Vec3) -> f32 {
    let mut sum = Vec3::ZERO;
    for k in 0..poly.len() {
        sum += poly[k].cross(poly[(k + 1) % poly.len()]);
    }
    sum.dot(n).abs() * 0.5
}
