//! How often an animated model is posed: every frame where it is near and in sight, less often
//! further away, and seldom out of sight. Between poses it is drawn as it was last posed (moved
//! with its body by its owner), and the animation's time owed since is posed all at once next
//! time, so it keeps its pace.
//!
//! ```text
//! let cadence = Cadence { eye, forward, fov_y, unseen_cone: 0.9, near: 30.0, far_every: 1.0 / 30.0, unseen_every: 0.25 };
//! // per model, per frame:
//! if let Some(dt) = model.owed.step(frame_dt, cadence.every(centre, radius)) {
//!     pose it, advancing its animation by dt
//! } // else: draw last frame's pose, moved with the body
//! ```

use crate::math::V3;

/// Seconds between poses of a model by where it is, seen through one view. Within
/// [`Cadence::near`] of the eye and in sight: every frame. Further: every [`Cadence::far_every`].
/// Out of sight (outside a cone of [`Cadence::unseen_cone`] fields of view round where the view
/// looks, widened by the model's own size, so one at the edge of the picture is in sight):
/// every [`Cadence::unseen_every`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cadence {
    pub eye: V3,
    /// Where the view looks: a unit vector.
    pub forward: V3,
    /// The view's vertical field of view (radians).
    pub fov_y: f32,
    /// How wide the cone of sight is, in fields of view (its half-angle: this many times `fov_y`).
    pub unseen_cone: f32,
    /// Metres.
    pub near: f32,
    /// Seconds.
    pub far_every: f64,
    pub unseen_every: f64,
}

impl Cadence {
    /// Every model posed every frame wherever it is (tools, tests, a view that must not skip).
    pub const EVERY_FRAME: Cadence = Cadence {
        eye: V3::ZERO,
        forward: V3::Z,
        fov_y: 0.0,
        unseen_cone: 0.0,
        near: f32::INFINITY,
        far_every: 0.0,
        unseen_every: 0.0,
    };

    /// Seconds between poses of a model at `at`, `radius` round (0: every frame).
    pub fn every(&self, at: V3, radius: f32) -> f64 {
        let to = at - self.eye;
        let distance = to.length();
        if distance > radius {
            let cone = self.fov_y * self.unseen_cone + (radius / distance).atan();
            if to.dot(self.forward) < distance * cone.min(std::f32::consts::PI).cos() {
                return self.unseen_every;
            }
        }
        if distance < self.near { 0.0 } else { self.far_every }
    }
}

/// One model's place in its [`Cadence`]: the seconds of its animation not posed yet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Owed {
    seconds: f64,
    posed: bool,
}

impl Owed {
    /// `dt` seconds on, posed every `every` seconds ([`Cadence::every`]): the seconds to advance
    /// its animation by and pose it now (all that is owed, `dt` with it), or `None` to draw it as
    /// last posed. One never posed (or [`Owed::restart`]ed) is posed now.
    pub fn step(&mut self, dt: f64, every: f64) -> Option<f64> {
        let due = self.seconds + dt;
        if !self.posed || due >= every {
            *self = Owed { seconds: 0.0, posed: true };
            Some(due)
        } else {
            self.seconds = due;
            None
        }
    }

    /// Posed on its next step whatever it owes (it has nothing to be drawn as yet).
    pub fn restart(&mut self) {
        *self = Owed::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cadence() -> Cadence {
        Cadence {
            eye: V3::ZERO,
            forward: V3::Z,
            fov_y: 1.0,
            unseen_cone: 0.9,
            near: 30.0,
            far_every: 1.0 / 30.0,
            unseen_every: 0.25,
        }
    }

    #[test]
    fn near_and_in_sight_every_frame_further_less_often_behind_seldom() {
        let c = cadence();
        assert_eq!(c.every(V3::new(0.0, 0.0, 10.0), 1.0), 0.0);
        assert_eq!(c.every(V3::new(0.0, 0.0, 60.0), 1.0), 1.0 / 30.0);
        assert_eq!(c.every(V3::new(0.0, 0.0, -10.0), 1.0), 0.25, "behind the eye");
        assert_eq!(c.every(V3::new(0.0, 0.0, -0.5), 1.0), 0.0, "round the eye: in sight");
        // At the edge of the cone, its own size keeps it in sight.
        let edge = V3::new(0.9f32.sin(), 0.0, 0.9f32.cos()) * 10.0 + V3::new(0.3, 0.0, 0.0);
        assert_eq!(c.every(edge, 0.0), 0.25);
        assert_eq!(c.every(edge, 1.0), 0.0);
        assert_eq!(Cadence::EVERY_FRAME.every(V3::new(0.0, 0.0, -500.0), 1.0), 0.0);
    }

    #[test]
    fn what_is_owed_is_posed_at_once_when_due() {
        let mut owed = Owed::default();
        assert_eq!(owed.step(0.01, 1.0), Some(0.01), "never posed: now");
        assert_eq!(owed.step(0.01, 0.025), None);
        assert_eq!(owed.step(0.01, 0.025), None);
        assert_eq!(owed.step(0.01, 0.025), Some(0.03));
        assert_eq!(owed.step(0.01, 0.0), Some(0.01), "every frame");
        owed.step(0.01, 1.0);
        owed.restart();
        assert_eq!(owed.step(0.01, 1.0), Some(0.01));
    }
}
