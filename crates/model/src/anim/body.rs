//! The canonical humanoid as a physical body: where its joints sit and what its segments weigh.
//!
//! Clips store rotations only, so that they fit any skeleton. Judging or correcting motion needs
//! more: where a hand or a foot *is*, where the body's weight is, how much it resists turning.
//! [`Body`] is a reference adult in the canonical T-pose (see [`humanoid`](super::humanoid)), its
//! proportions and segment masses taken from standard anthropometric tables (Drillis and Contini
//! for lengths, de Leva's adjustments of Zatsiorsky for masses, centres and radii of gyration).
//! Lengths are in **leg lengths** (hip joint to ankle), the unit clips use; the origin is the
//! ground under the hips at rest, +Y up, +Z forward, +X the body's left.
//!
//! [`Body::pose`] puts a clip's [`Sample`] on it ([`Posed`]: joints, model-space rotations, the
//! centre of mass). From two poses a moment apart it gives the angular momentum about the centre
//! of mass ([`Body::angular_momentum`]) and the whole body's inertia ([`Body::inertia`]): what a
//! body in flight must conserve. From a pose and its planted feet it gives the support
//! ([`Body::support_gap`]: where the weight must stay to stand; [`Body::support_step`]: the way
//! back to it).
//!
//! A game's own character differs a little from the reference (shoulders wider or narrower, a
//! longer torso); for weight and balance that is noise, and a position solved on the reference
//! (a hand reached to a point) lands a few centimetres off on another body, as any retargeted
//! clip's does.

use super::clip::Sample;
use super::humanoid::{BONE_COUNT, PARENTS, bone, mirror};
use crate::math::{Quat, V3};

/// Standing height of the reference body, metres.
pub const HEIGHT: f32 = 1.75;
/// Its leg (hip joint to ankle) as a share of its height.
const LEG_SHARE: f32 = 0.485;
/// Metres per second squared.
pub const GRAVITY: f32 = 9.81;

/// Feet are clear of the ground with both ankles above this many ankle heights.
const CLEAR: f32 = 1.7;

/// A symmetric 3×3 matrix (an inertia tensor), row by row.
pub type M3 = [[f32; 3]; 3];

/// The reference body. Every length is in leg lengths, every mass a share of the whole (they sum
/// to 1).
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// Per canonical bone, its joint's offset from its parent's joint in the rest pose (the hips':
    /// from the origin on the ground under them).
    pub offsets: [V3; BONE_COUNT],
    /// Per canonical bone, the mass of the segment it carries.
    pub mass: [f32; BONE_COUNT],
    /// Per canonical bone, its segment's centre of mass from its joint, in the rest pose.
    pub centre: [V3; BONE_COUNT],
    /// Per canonical bone, its segment's long axis in the rest pose (unit).
    pub axis: [V3; BONE_COUNT],
    /// Per canonical bone, its segment's radii of gyration about its centre: across its long axis,
    /// and about it.
    pub gyration: [[f32; 2]; BONE_COUNT],
    /// One leg length in metres.
    pub leg: f32,
    /// Height of the ankle joint above the sole.
    pub ankle: f32,
    /// The sole: how far the heel reaches behind the ankle, the toes ahead of the toe joint, and
    /// half its width.
    pub sole: [f32; 3],
}

/// A [`Sample`] on a [`Body`].
#[derive(Clone, Debug, PartialEq)]
pub struct Posed {
    /// Per canonical bone, its joint (leg lengths, model space).
    pub joints: [V3; BONE_COUNT],
    /// Per canonical bone, its model-space rotation.
    pub globals: [Quat; BONE_COUNT],
    /// The whole body's centre of mass.
    pub com: V3,
}

impl Body {
    /// The reference adult.
    pub fn standard() -> Body {
        // Joints in the T-pose, in body heights; left side (+X), mirrored below.
        let h = |x: f32, y: f32, z: f32| V3::new(x, y, z) * (1.0 / LEG_SHARE);
        let mut at = [V3::ZERO; BONE_COUNT];
        at[bone::HIPS] = h(0.0, 0.556, 0.0);
        at[bone::SPINE] = h(0.0, 0.615, 0.0);
        at[bone::CHEST] = h(0.0, 0.715, 0.0);
        at[bone::NECK] = h(0.0, 0.845, 0.0);
        at[bone::HEAD] = h(0.0, 0.895, 0.0);
        at[bone::SHOULDER_L] = h(0.015, 0.815, 0.0);
        at[bone::UPPER_ARM_L] = h(0.105, 0.815, 0.0);
        at[bone::FOREARM_L] = h(0.275, 0.815, 0.0);
        at[bone::HAND_L] = h(0.425, 0.815, 0.0);
        at[bone::THUMB_L] = h(0.445, 0.81, 0.02);
        at[bone::FINGERS_L] = h(0.475, 0.815, 0.0);
        at[bone::THIGH_L] = h(0.05, 0.53, 0.0);
        at[bone::SHIN_L] = h(0.05, 0.2875, 0.0);
        at[bone::FOOT_L] = h(0.05, 0.045, 0.0);
        at[bone::TOE_L] = h(0.05, 0.01, 0.11);
        // (mass, centre from the joint in body heights, long axis, gyration across and about the
        // axis in body heights)
        let part = |m: f32, c: [f32; 3], axis: V3, across: f32, about: f32| {
            (m, V3::from(c) * (1.0 / LEG_SHARE), axis, [across / LEG_SHARE, about / LEG_SHARE])
        };
        let none = part(0.0, [0.0; 3], V3::Y, 0.0, 0.0);
        let mut parts = [none; BONE_COUNT];
        parts[bone::HIPS] = part(0.1117, [0.0, -0.01, 0.0], V3::Y, 0.055, 0.065);
        parts[bone::SPINE] = part(0.1633, [0.0, 0.05, 0.0], V3::Y, 0.05, 0.06);
        parts[bone::CHEST] = part(0.1596, [0.0, 0.07, 0.0], V3::Y, 0.06, 0.07);
        parts[bone::NECK] = part(0.012, [0.0, 0.025, 0.0], V3::Y, 0.02, 0.02);
        parts[bone::HEAD] = part(0.0574, [0.0, 0.05, 0.005], V3::Y, 0.045, 0.04);
        parts[bone::UPPER_ARM_L] = part(0.0271, [0.077, 0.0, 0.0], V3::X, 0.048, 0.017);
        parts[bone::FOREARM_L] = part(0.0162, [0.065, 0.0, 0.0], V3::X, 0.041, 0.013);
        parts[bone::HAND_L] = part(0.0061, [0.04, 0.0, 0.0], V3::X, 0.03, 0.015);
        parts[bone::THIGH_L] = part(0.1416, [0.0, -0.099, 0.0], V3::Y, 0.08, 0.036);
        parts[bone::SHIN_L] = part(0.0433, [0.0, -0.107, 0.0], V3::Y, 0.062, 0.025);
        parts[bone::FOOT_L] = part(0.0137, [0.0, -0.025, 0.045], V3::Z, 0.035, 0.02);
        for i in 0..BONE_COUNT {
            let m = mirror(i);
            if m > i && at[m] == V3::ZERO {
                at[m] = at[i].mirror_x();
                let (mass, centre, axis, gyration) = parts[i];
                parts[m] = (mass, centre.mirror_x(), axis, gyration);
            }
        }
        let offsets = std::array::from_fn(|i| PARENTS[i].map_or(at[i], |p| at[i] - at[p]));
        Body {
            offsets,
            mass: parts.map(|p| p.0),
            centre: parts.map(|p| p.1),
            axis: parts.map(|p| p.2),
            gyration: parts.map(|p| p.3),
            leg: HEIGHT * LEG_SHARE,
            ankle: at[bone::FOOT_L].y,
            sole: [0.03 / LEG_SHARE, 0.035 / LEG_SHARE, 0.027 / LEG_SHARE],
        }
    }

    /// Gravity in leg lengths per second squared.
    pub fn gravity(&self) -> f32 {
        GRAVITY / self.leg
    }

    /// Length of canonical bone `i`'s segment: the distance to its chain child's joint.
    pub fn length(&self, i: usize) -> f32 {
        super::humanoid::CHAIN[i].map_or(0.0, |(child, _)| self.offsets[child].length())
    }

    /// `sample` on this body.
    pub fn pose(&self, sample: &Sample) -> Posed {
        let globals = sample.globals();
        let mut joints = [V3::ZERO; BONE_COUNT];
        let (mut com, mut total) = (V3::ZERO, 0.0);
        for i in 0..BONE_COUNT {
            joints[i] = match PARENTS[i] {
                Some(p) => joints[p] + globals[p].rotate(self.offsets[i]),
                None => self.offsets[i] + sample.root,
            };
            com += (joints[i] + globals[i].rotate(self.centre[i])) * self.mass[i];
            total += self.mass[i];
        }
        Posed { joints, globals, com: com * (1.0 / total) }
    }

    /// Where canonical bone `i`'s segment has its centre of mass in `posed`.
    pub fn segment(&self, posed: &Posed, i: usize) -> V3 {
        posed.joints[i] + posed.globals[i].rotate(self.centre[i])
    }

    /// The whole body's inertia about its centre of mass as posed (mass shares × leg lengths²).
    pub fn inertia(&self, posed: &Posed) -> M3 {
        let mut total = [[0.0; 3]; 3];
        for i in 0..BONE_COUNT {
            let m = self.mass[i];
            if m == 0.0 {
                continue;
            }
            let u = posed.globals[i].rotate(self.axis[i]).to_array();
            let d = (self.segment(posed, i) - posed.com).to_array();
            let [across, about] = self.gyration[i].map(|k| k * k);
            let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            for r in 0..3 {
                for c in 0..3 {
                    let unit = if r == c { 1.0 } else { 0.0 };
                    let own = across * (unit - u[r] * u[c]) + about * u[r] * u[c];
                    total[r][c] += m * (own + dd * unit - d[r] * d[c]);
                }
            }
        }
        total
    }

    /// The body's angular momentum about its centre of mass while it moves from `a` to `b` in `dt`
    /// seconds (mass shares × leg lengths² per second).
    pub fn angular_momentum(&self, a: &Posed, b: &Posed, dt: f32) -> V3 {
        let rate = 1.0 / dt;
        let com = (a.com + b.com) * 0.5;
        let drift = (b.com - a.com) * rate;
        let mut total = V3::ZERO;
        for i in 0..BONE_COUNT {
            let m = self.mass[i];
            if m == 0.0 {
                continue;
            }
            let (from, to) = (self.segment(a, i), self.segment(b, i));
            let orbit = ((from + to) * 0.5 - com).cross((to - from) * rate - drift);
            let spin = (b.globals[i] * a.globals[i].conjugate()).to_scaled_axis() * rate;
            let u = a.globals[i].nlerp(b.globals[i], 0.5).rotate(self.axis[i]);
            let [across, about] = self.gyration[i].map(|k| k * k);
            let along = u * spin.dot(u);
            total += (orbit + (spin - along) * across + along * about) * m;
        }
        total
    }

    /// The four corners of a foot's sole (heel inside and outside, toes inside and outside), as
    /// posed. `foot`: 0 the left, 1 the right.
    pub fn sole(&self, posed: &Posed, foot: usize) -> [V3; 4] {
        let (ankle, toe) = [(bone::FOOT_L, bone::TOE_L), (bone::FOOT_R, bone::TOE_R)][foot];
        let [heel, toes, half] = self.sole;
        let ahead = (posed.joints[toe] - posed.joints[ankle]).mul_elem(V3::new(1.0, 0.0, 1.0)).normalize_or(V3::Z);
        let across = V3::Y.cross(ahead);
        let (back, front) = (posed.joints[ankle] - ahead * heel, posed.joints[toe] + ahead * toes);
        [back - across * half, back + across * half, front - across * half, front + across * half]
    }

    /// Per frame of `track` (posed as `posed`), whether the body is in the air: no foot marked in
    /// contact, and either the motion never touches the ground (it is thrown or falling throughout),
    /// or it is between its `takeoff` and `touchdown` events (a jump the rules fly: its feet hang
    /// under a body drawn where the rules carry it), or its feet are clear of the ground. Feet
    /// unmarked but skimming the ground are a slide, not a flight.
    pub fn airborne(&self, track: &super::track::Track, posed: &[Posed]) -> Vec<bool> {
        let grounded = |s: &Sample| s.contact.iter().any(|c| *c >= 0.5);
        let ever = track.frames.iter().any(grounded);
        let window = track.events.get("takeoff").zip(track.events.get("touchdown"));
        track
            .frames
            .iter()
            .zip(posed)
            .enumerate()
            .map(|(f, (s, p))| {
                let clear = p.joints[bone::FOOT_L].y.min(p.joints[bone::FOOT_R].y) > self.ankle * CLEAR;
                let flown = window.map(|(a, b)| (*a..=*b).contains(&(f as f32 / track.fps)));
                !grounded(s) && (!ever || flown.unwrap_or(clear))
            })
            .collect()
    }

    /// How far the centre of mass's ground projection lies outside the support of the planted
    /// feet (`contact`: left, right), leg lengths: negative inside (by how far from the nearest
    /// edge). `None` with no foot planted.
    pub fn support_gap(&self, posed: &Posed, contact: [bool; 2]) -> Option<f32> {
        self.support_point_gap(posed, contact, posed.com)
    }

    /// [`Body::support_gap`] for any point's ground projection (a zero-moment point).
    pub fn support_point_gap(&self, posed: &Posed, contact: [bool; 2], point: V3) -> Option<f32> {
        let (outside, nearest) = self.support_edge(posed, contact, point)?;
        let apart = ((nearest[0] - point.x).powi(2) + (nearest[1] - point.z).powi(2)).sqrt();
        Some(if outside { apart } else { -apart })
    }

    /// The step over the ground that takes `point`'s ground projection onto the support of the
    /// planted feet (`contact`: left, right), by the shortest way: zero when it is inside
    /// already. `None` with no foot planted.
    pub fn support_step(&self, posed: &Posed, contact: [bool; 2], point: V3) -> Option<V3> {
        let (outside, nearest) = self.support_edge(posed, contact, point)?;
        Some(if outside { V3::new(nearest[0] - point.x, 0.0, nearest[1] - point.z) } else { V3::ZERO })
    }

    /// Whether `point`'s ground projection is outside the support, and the point of the support's
    /// edge nearest to it (x, z).
    fn support_edge(&self, posed: &Posed, contact: [bool; 2], point: V3) -> Option<(bool, [f32; 2])> {
        let mut corners = [[0.0f32; 2]; 8 + RESTING.len()];
        let mut count = 0;
        for (foot, planted) in contact.into_iter().enumerate() {
            if planted {
                for c in self.sole(posed, foot) {
                    corners[count] = [c.x, c.z];
                    count += 1;
                }
            }
        }
        if count == 0 {
            return None;
        }
        // A knee or a hand on the ground carries weight too.
        for joint in RESTING {
            let at = posed.joints[joint];
            if at.y < self.ankle * RESTING_HEIGHT {
                corners[count] = [at.x, at.z];
                count += 1;
            }
        }
        let hull = hull(&mut corners[..count]);
        let p = [point.x, point.z];
        let (mut outside, mut apart, mut nearest) = (false, f32::MAX, p);
        for k in 0..hull.len() {
            let (a, b) = (hull[k], hull[(k + 1) % hull.len()]);
            let (e, w) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
            // Counter-clockwise hull: a point to an edge's right is outside.
            if e[0] * w[1] - e[1] * w[0] < 0.0 {
                outside = true;
            }
            let t = ((w[0] * e[0] + w[1] * e[1]) / (e[0] * e[0] + e[1] * e[1]).max(1e-12)).clamp(0.0, 1.0);
            let on = [a[0] + e[0] * t, a[1] + e[1] * t];
            let d = ((p[0] - on[0]).powi(2) + (p[1] - on[1]).powi(2)).sqrt();
            if d < apart {
                (apart, nearest) = (d, on);
            }
        }
        Some((outside, nearest))
    }
}

/// Joints that carry weight when they are down on the ground: the knees and the hands.
const RESTING: [usize; 6] =
    [bone::SHIN_L, bone::SHIN_R, bone::HAND_L, bone::HAND_R, bone::FINGERS_L, bone::FINGERS_R];
/// How high such a joint may be and still rest on the ground, in ankle heights.
const RESTING_HEIGHT: f32 = 1.6;

/// The convex hull of `points` on the ground (x, z), counter-clockwise seen with x right and z up
/// (Andrew's monotone chain); `points` is reordered.
fn hull(points: &mut [[f32; 2]]) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(points.len() + 1);
    for pass in 0..2 {
        let start = out.len();
        let ordered: Box<dyn Iterator<Item = &[f32; 2]>> =
            if pass == 0 { Box::new(points.iter()) } else { Box::new(points.iter().rev()) };
        for p in ordered {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], *p) <= 0.0 {
                out.pop();
            }
            out.push(*p);
        }
        out.pop();
    }
    out
}

/// `m`⁻¹ `v` for a symmetric positive matrix (an inertia tensor); `v` back when it has no inverse.
pub fn solve(m: &M3, v: V3) -> V3 {
    let c = |r: usize, k: usize| {
        let (r1, r2, k1, k2) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    if det.abs() < 1e-12 {
        return v;
    }
    let v = v.to_array();
    // The inverse is the transposed cofactors over the determinant.
    let row = |k: usize| (c(0, k) * v[0] + c(1, k) * v[1] + c(2, k) * v[2]) / det;
    V3::new(row(0), row(1), row(2))
}

/// `m` `v`.
pub fn apply(m: &M3, v: V3) -> V3 {
    let v = v.to_array();
    let row = |r: usize| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2];
    V3::new(row(0), row(1), row(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_body_stands_as_an_adult_does() {
        let body = Body::standard();
        let standing = body.pose(&Sample::default());
        assert!((body.mass.iter().sum::<f32>() - 1.0).abs() < 1e-4, "the segments' masses are the whole body's");
        let leg = (standing.joints[bone::THIGH_L] - standing.joints[bone::SHIN_L]).length()
            + (standing.joints[bone::SHIN_L] - standing.joints[bone::FOOT_L]).length();
        assert!((leg - 1.0).abs() < 1e-4, "one leg length from hip joint to ankle: {leg}");
        // A standing adult's centre of mass sits at 55 to 58% of the height, over the feet.
        let height = standing.com.y * body.leg / HEIGHT;
        assert!((0.54..0.59).contains(&height), "{height}");
        assert!(standing.com.x.abs() < 1e-4 && standing.com.z.abs() * body.leg < 0.03, "{:?}", standing.com);
        let reach = standing.joints[bone::FINGERS_L].x - standing.joints[bone::FINGERS_R].x;
        assert!(reach * body.leg > 1.5 && reach * body.leg < 1.8, "knuckle to knuckle: {} m", reach * body.leg);
        for i in 0..BONE_COUNT {
            let m = mirror(i);
            assert_eq!(standing.joints[i].mirror_x(), standing.joints[m], "{i} mirrors {m}");
        }
    }

    #[test]
    fn standing_it_is_balanced_and_leaning_past_its_toes_it_is_not() {
        let body = Body::standard();
        let standing = body.pose(&Sample::default());
        let gap = body.support_gap(&standing, [true, true]).unwrap();
        assert!(gap < -0.02, "well inside its feet: {gap}");
        assert!(body.support_gap(&standing, [false, false]).is_none());
        // On one foot the weight is beside it, not over it.
        let one = body.support_gap(&standing, [true, false]).unwrap();
        assert!(one > 0.0, "{one}");
        // Leaning the whole body forward like a plank, feet flat, carries the weight past the toes.
        let mut leaning = Sample::default();
        leaning.rotations[bone::HIPS] = Quat::from_axis_angle(V3::X, 0.45);
        for foot in [bone::FOOT_L, bone::FOOT_R] {
            leaning.rotations[foot] = Quat::from_axis_angle(V3::X, -0.45);
        }
        let leant = body.pose(&leaning);
        let gap = body.support_gap(&leant, [true, true]).unwrap();
        assert!(gap > 0.05, "{gap}");
        // The way back onto the support is straight back, as far as the weight is out; inside it
        // there is nowhere to go.
        let step = body.support_step(&leant, [true, true], leant.com).unwrap();
        assert!((step.length() - gap).abs() < 1e-5 && step.z < -0.05 && step.x.abs() < 1e-3 && step.y == 0.0, "{step:?}");
        assert_eq!(body.support_step(&standing, [true, true], standing.com), Some(V3::ZERO));
        assert!(body.support_step(&standing, [false, false], standing.com).is_none());
    }

    #[test]
    fn a_rigid_spin_carries_the_momentum_its_inertia_says() {
        let body = Body::standard();
        let mut a = Sample::default();
        // Arms and a leg anywhere: the whole body then turns as one about the vertical.
        a.rotations[bone::UPPER_ARM_L] = Quat::from_axis_angle(V3::Z, -0.9);
        a.rotations[bone::THIGH_R] = Quat::from_axis_angle(V3::X, -0.7);
        let (rate, dt) = (3.0f32, 1.0 / 240.0);
        let mut b = a.clone();
        b.rotations[bone::HIPS] = Quat::from_axis_angle(V3::Y, rate * dt) * a.rotations[bone::HIPS];
        let (pa, mut pb) = (body.pose(&a), body.pose(&b));
        // Turn it about its own centre of mass, not about the hips.
        let shift = pa.com - pb.com;
        for j in pb.joints.iter_mut() {
            *j += shift;
        }
        pb.com += shift;
        let momentum = body.angular_momentum(&pa, &pb, dt);
        let expected = apply(&body.inertia(&pa), V3::Y * rate);
        assert!((momentum - expected).length() < 0.02 * expected.length(), "{momentum:?} against {expected:?}");
        assert!((solve(&body.inertia(&pa), expected) - V3::Y * rate).length() < 1e-3);
        // A standing body's inertia about the vertical is far below its inertia about the others.
        let i = body.inertia(&body.pose(&Sample::default()));
        assert!(i[1][1] < 0.3 * i[0][0] && i[1][1] < 0.3 * i[2][2], "{i:?}");
    }
}
