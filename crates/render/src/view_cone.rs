//! **The view's cone**: what a camera may see, for what is made fresh every frame (a layer's particles, a
//! burst's spray, a fire's flames) to ask before it is made, so nothing is made that could not
//! be on the picture.
//!
//! A [`ViewCone`] is a cone round where the camera looks, as wide as the corners of its picture at
//! any aspect up to the one it is told (so whatever the window's shape and however the view is
//! rolled), plus a margin; [`ViewCone::sees`] asks whether anything of a sphere may lie in it. It
//! only ever errs towards *seen*: what it turns away lies wholly outside the picture, and the
//! renderer's own culling ([`crate::Frustum`]) still trims what it lets through. A frame whose
//! camera is not known sees everything ([`ViewCone::ALL`]).

use integra_math::vec::{dot, length, sub};

/// What a camera may see (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewCone {
    eye: [f32; 3],
    forward: [f32; 3],
    /// The cone's half-angle's sine and cosine; `all` when it takes in everything.
    sin: f32,
    cos: f32,
    all: bool,
}

impl ViewCone {
    /// Everything is in sight.
    pub const ALL: ViewCone = ViewCone { eye: [0.0; 3], forward: [0.0, 0.0, 1.0], sin: 1.0, cos: 0.0, all: true };

    /// A camera at `eye` looking along `forward` (any length), its picture `fov_y` radians tall
    /// and at most `aspect` times as wide as it is tall, with `margin` radians more all round
    /// (for a camera shaken after it was told). Everything, if it looks nowhere or the cone takes
    /// in half the world or more.
    pub fn new(eye: [f32; 3], forward: [f32; 3], fov_y: f32, aspect: f32, margin: f32) -> ViewCone {
        let along = length(forward);
        if !(along > 0.0 && along.is_finite() && fov_y < std::f32::consts::PI) {
            return ViewCone::ALL;
        }
        // The picture's corner: tan of half its height, and as far again across its diagonal.
        let corner = (fov_y.max(0.0) * 0.5).tan() * (1.0 + aspect.max(1.0) * aspect.max(1.0)).sqrt();
        let half = corner.atan() + margin.max(0.0);
        if !half.is_finite() || half >= std::f32::consts::FRAC_PI_2 {
            return ViewCone::ALL;
        }
        let forward = forward.map(|v| v / along);
        ViewCone { eye, forward, sin: half.sin(), cos: half.cos(), all: false }
    }

    /// Whether anything of the sphere at `centre`, `radius` round, may be in sight: no only if
    /// all of it lies outside the cone.
    #[inline]
    pub fn sees(&self, centre: [f32; 3], radius: f32) -> bool {
        if self.all {
            return true;
        }
        // The cone moved back along its axis by as much as widens it by `radius` all round: the
        // sphere reaches into the cone only if its centre lies in that one.
        let back = radius.max(0.0) / self.sin;
        let apex = [0, 1, 2].map(|i| self.eye[i] - self.forward[i] * back);
        let to = sub(centre, apex);
        dot(to, self.forward) >= length(to) * self.cos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sight_sees_what_reaches_into_its_cone_and_nothing_wholly_outside_it() {
        let cone = ViewCone::new([0.0, 1.0, 0.0], [0.0, 0.0, 2.0], 1.0, 16.0 / 9.0, 0.0);
        // The picture's corner, half its height up and half its width across, 20 m ahead.
        let (up, across) = ((0.5f32).tan(), (0.5f32).tan() * 16.0 / 9.0);
        let corner = [across * 20.0, 1.0 + up * 20.0, 20.0];
        assert!(cone.sees(corner, 0.01), "the picture's corner is in sight");
        assert!(cone.sees([0.0, 1.0, 50.0], 0.0) && cone.sees([0.0, 1.0, 0.0], 0.0));
        assert!(!cone.sees([0.0, 1.0, -10.0], 1.0), "behind");
        assert!(cone.sees([0.0, 1.0, -10.0], 10.5), "behind, but reaching past the eye");
        assert!(!cone.sees([40.0, 1.0, 2.0], 1.0), "far off to the side");
        assert!(cone.sees([40.0, 1.0, 2.0], 35.0), "far off to the side, but big");
        // Whatever turns away lies wholly outside the cone: every point of the sphere.
        let half = (up * (1.0f32 + (16.0f32 / 9.0).powi(2)).sqrt()).atan();
        for k in 0..2000 {
            let r = |s: u64| integra_math::random::pair(k, s);
            let centre = [r(1) * 60.0 - 30.0, r(2) * 60.0 - 30.0, r(3) * 60.0 - 30.0];
            let radius = r(4) * 6.0;
            if cone.sees(centre, radius) {
                continue;
            }
            for s in 0..64 {
                let d = integra_math::random::Rng::seeded(k * 64 + s).direction();
                let p = [0, 1, 2].map(|i| centre[i] + d[i] * radius);
                let to = sub(p, [0.0, 1.0, 0.0]);
                let angle = (to[2] / length(to)).clamp(-1.0, 1.0).acos();
                assert!(angle > half - 1e-4, "{centre:?} {radius} turned away, yet {p:?} is in sight");
            }
        }
        assert!(ViewCone::ALL.sees([0.0, -1e6, 0.0], 0.0));
        assert_eq!(ViewCone::new([0.0; 3], [0.0; 3], 1.0, 1.0, 0.0), ViewCone::ALL, "looking nowhere");
        assert_eq!(ViewCone::new([0.0; 3], [0.0, 0.0, 1.0], 3.0, 4.0, 0.1), ViewCone::ALL, "half the world");
        assert_eq!(ViewCone::new([0.0; 3], [0.0, 0.0, 1.0], 3.5, 1.0, 0.0), ViewCone::ALL, "more than half");
    }
}
