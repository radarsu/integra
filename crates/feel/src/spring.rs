//! Kicks: a camera jolted by an impulse that springs back to rest.
//!
//! [`CameraKick`] holds a damped [`Spring`] (`integra_math::spring`: exact, stable at any frame
//! time) per camera-local channel (offset right/up/back, turn yaw/pitch/roll, field of view); a
//! [`Kick`] names how far each channel should swing at its peak and is turned into the velocity
//! impulse that reaches it. A damping ratio below 1 overshoots a little on the way back, which
//! reads as weight; 1 returns without overshoot.

use integra_math::spring::Spring;
use serde::{Deserialize, Serialize};

/// How a kick springs back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KickSpec {
    /// The spring's undamped natural frequency, Hz.
    pub frequency: f32,
    /// The damping ratio: below 1 overshoots, 1 is critically damped, above 1 is sluggish.
    pub damping: f32,
}

impl Default for KickSpec {
    fn default() -> Self {
        KickSpec { frequency: 5.0, damping: 0.65 }
    }
}

/// One jolt to a camera, as how far each channel swings at its peak.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kick {
    /// Camera-local displacement, metres: right, up, back.
    pub offset: [f32; 3],
    /// Turn, radians: yaw (positive left), pitch (positive up), roll (positive tilts the top left).
    pub turn: [f32; 3],
    /// Field of view widening, radians (negative narrows: a punch-in).
    pub fov: f32,
}

impl Kick {
    /// The same kick, every channel times `s`.
    pub fn scaled(self, s: f32) -> Kick {
        Kick { offset: self.offset.map(|x| x * s), turn: self.turn.map(|x| x * s), fov: self.fov * s }
    }
}

/// A camera's kick springs: offset (right, up, back), turn (yaw, pitch, roll) and field of view.
#[derive(Clone, Copy, Debug)]
pub struct CameraKick {
    offset: [Spring; 3],
    turn: [Spring; 3],
    fov: Spring,
    /// Peak swing per unit of impulse, the same for every channel (they share one spec).
    gain: f32,
}

impl CameraKick {
    pub fn new(spec: KickSpec) -> Self {
        let spring = Spring::new(spec.frequency, spec.damping);
        CameraKick { offset: [spring; 3], turn: [spring; 3], fov: spring, gain: spring.peak_gain() }
    }

    /// Jolts the camera: each channel is given the impulse that, from rest, swings it to the
    /// kick's peak (kicks given while one is still swinging add up).
    pub fn kick(&mut self, kick: Kick) {
        if self.gain <= 0.0 {
            return;
        }
        let k = 1.0 / self.gain;
        for (spring, peak) in self.offset.iter_mut().zip(kick.offset) {
            spring.impulse(peak * k);
        }
        for (spring, peak) in self.turn.iter_mut().zip(kick.turn) {
            spring.impulse(peak * k);
        }
        self.fov.impulse(kick.fov * k);
    }

    /// Advances every spring `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        for spring in self.offset.iter_mut().chain(&mut self.turn) {
            spring.update(dt);
        }
        self.fov.update(dt);
    }

    /// Camera-local displacement now, metres: right, up, back.
    pub fn offset(&self) -> [f32; 3] {
        self.offset.map(|s| s.value())
    }

    /// Turn now, radians: yaw, pitch, roll.
    pub fn turn(&self) -> [f32; 3] {
        self.turn.map(|s| s.value())
    }

    /// Field of view change now, radians.
    pub fn fov(&self) -> f32 {
        self.fov.value()
    }

    pub fn at_rest(&self) -> bool {
        self.offset.iter().chain(&self.turn).all(Spring::at_rest) && self.fov.at_rest()
    }
}
