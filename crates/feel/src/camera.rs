//! A camera's feel: its [`Trauma`] shake and its [`CameraKick`] springs, laid over the pose the
//! client's camera computed.
//!
//! **Aim is never shaken.** [`CameraFeel::apply`] returns the pose to *draw* with; the client
//! keeps the unshaken pose it passed in for everything that aims (the crosshair's ray, picking,
//! the direction a command is given in). A shot goes where the player aimed, whatever the screen
//! is doing.

use integra_math::vec;

use crate::spring::{CameraKick, Kick, KickSpec};
use crate::trauma::{Trauma, TraumaSpec};

/// A camera: where it is, what it looks at, which way is up, and its vertical field of view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    /// World position, metres.
    pub eye: [f32; 3],
    /// A world point the camera looks at, metres.
    pub target: [f32; 3],
    /// The world direction that is up on screen (need not be perpendicular to the view).
    pub up: [f32; 3],
    /// Vertical field of view, radians.
    pub fov_y: f32,
}

/// One camera's trauma and kick.
#[derive(Clone, Copy, Debug)]
pub struct CameraFeel {
    pub trauma: Trauma,
    pub kick: CameraKick,
}

impl CameraFeel {
    /// Still, with no trauma. The same `seed` shakes the same way.
    pub fn new(trauma: TraumaSpec, kick: KickSpec, seed: u32) -> Self {
        CameraFeel { trauma: Trauma::new(trauma, seed), kick: CameraKick::new(kick) }
    }

    /// Adds trauma (see [`Trauma::add`]).
    pub fn shake(&mut self, amount: f32) {
        self.trauma.add(amount);
    }

    /// Jolts the camera (see [`CameraKick::kick`]).
    pub fn kick(&mut self, kick: Kick) {
        self.kick.kick(kick);
    }

    /// Decays the trauma and advances the springs `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        self.trauma.update(dt);
        self.kick.update(dt);
    }

    /// `base` shaken and kicked at `time` seconds (the clock [`Trauma::sample`] reads), the
    /// whole motion times `scale` (the player's screen-shake setting, `0..=1`; 0 gives `base`
    /// back exactly). The view direction is turned by yaw and pitch about the eye, in the
    /// camera's own basis, `up` is rolled about the view direction, eye and target are moved by
    /// the camera-local offset, and the field of view is widened by the kick's. With nothing to
    /// add, `base` comes back exactly.
    ///
    /// Draw with the result; aim with `base` (see the module docs).
    pub fn apply(&self, base: CameraPose, time: f32, scale: f32) -> CameraPose {
        if scale <= 0.0 {
            return base;
        }
        let shake = self.trauma.sample(time);
        let turn = self.kick.turn();
        let kick = self.kick.offset();
        let yaw = (shake.yaw + turn[0]) * scale;
        let pitch = (shake.pitch + turn[1]) * scale;
        let roll = (shake.roll + turn[2]) * scale;
        let offset: [f32; 3] = std::array::from_fn(|i| (shake.offset[i] + kick[i]) * scale);
        let fov_y = base.fov_y + self.kick.fov() * scale;

        let view = vec::sub(base.target, base.eye);
        let distance = vec::length(view);
        let forward = vec::normalize_or_zero(view);
        let mut right = vec::cross(forward, base.up);
        if vec::length(right) < 1e-6 {
            // Looking straight along `up`: any perpendicular will do.
            right = vec::cross(forward, if forward[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] });
        }
        let right = vec::normalize_or_zero(right);
        let up = vec::cross(right, forward);
        let back = vec::scale(forward, -1.0);
        let world = |local: [f32; 3]| vec::on(vec::scale(back, local[2]), right, local[0], up, local[1]);

        let moved = world(offset);
        let eye = vec::add(base.eye, moved);
        if yaw == 0.0 && pitch == 0.0 && roll == 0.0 {
            return CameraPose { eye, target: vec::add(base.target, moved), up: base.up, fov_y };
        }
        let rotate = |v: [f32; 3]| rotate_y(rotate_x(rotate_z(v, roll), pitch), yaw);
        let target = vec::add(eye, vec::scale(world(rotate([0.0, 0.0, -1.0])), distance));
        CameraPose { eye, target, up: world(rotate([0.0, 1.0, 0.0])), fov_y }
    }
}

/// `v` turned `a` radians about +x (right-handed).
fn rotate_x(v: [f32; 3], a: f32) -> [f32; 3] {
    let (s, c) = a.sin_cos();
    [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c]
}

/// `v` turned `a` radians about +y (right-handed).
fn rotate_y(v: [f32; 3], a: f32) -> [f32; 3] {
    let (s, c) = a.sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

/// `v` turned `a` radians about +z (right-handed).
fn rotate_z(v: [f32; 3], a: f32) -> [f32; 3] {
    let (s, c) = a.sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]]
}
