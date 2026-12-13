//! Trauma-driven camera shake (Squirrel Eiserloh, GDC 2016, "Juicing Your Cameras With Math").
//!
//! Impacts *add* trauma (`0..=1`, clamped); trauma decays linearly over time. The shake is
//! `trauma^exponent` times each channel's maximum times smooth noise: raising trauma to a power
//! makes small knocks barely felt and big ones violent, and stacking hits shakes harder without
//! ever exceeding the maximums. The noise is smooth (never white), one curve per channel, each
//! from its own seed, so yaw, pitch, roll and the three offsets move independently.

use serde::{Deserialize, Serialize};

use crate::noise;

/// How trauma decays and how it shakes a camera.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TraumaSpec {
    /// Trauma lost per second (linear).
    pub decay: f32,
    /// The power trauma is raised to before scaling the maximums.
    pub exponent: f32,
    /// How fast the noise moves, Hz (random values per second per channel).
    pub frequency: f32,
    /// The largest turn left/right at full trauma, degrees.
    pub max_yaw: f32,
    /// The largest turn up/down at full trauma, degrees.
    pub max_pitch: f32,
    /// The largest tilt about the view direction at full trauma, degrees.
    pub max_roll: f32,
    /// The largest camera-local displacement at full trauma, metres, per axis
    /// (right, up, back).
    pub max_offset: [f32; 3],
}

impl Default for TraumaSpec {
    fn default() -> Self {
        TraumaSpec {
            decay: 1.6,
            exponent: 2.0,
            frequency: 14.0,
            max_yaw: 2.5,
            max_pitch: 2.5,
            max_roll: 3.0,
            max_offset: [0.06, 0.06, 0.03],
        }
    }
}

/// A camera's shake at one moment, to add to its pose (see [`crate::CameraFeel::apply`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shake {
    /// Turn about the camera's up axis, radians (positive turns left).
    pub yaw: f32,
    /// Turn about the camera's right axis, radians (positive looks up).
    pub pitch: f32,
    /// Tilt about the view direction, radians (positive tilts the top to the left).
    pub roll: f32,
    /// Camera-local displacement, metres: right, up, back.
    pub offset: [f32; 3],
}

/// A camera's trauma, `0..=1`, and how it shakes.
#[derive(Clone, Copy, Debug)]
pub struct Trauma {
    pub spec: TraumaSpec,
    level: f32,
    seed: u32,
}

impl Trauma {
    /// No trauma yet. The same `seed` shakes the same way at the same times.
    pub fn new(spec: TraumaSpec, seed: u32) -> Self {
        Trauma { spec, level: 0.0, seed }
    }

    /// The trauma now, `0..=1`.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Adds `amount` of trauma (negative amounts are ignored), keeping it at most 1.
    pub fn add(&mut self, amount: f32) {
        self.level = (self.level + amount.max(0.0)).min(1.0);
    }

    /// Decays the trauma over `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        self.level = (self.level - self.spec.decay * dt).max(0.0);
    }

    /// The shake at `time` seconds (any clock that moves with the frames; the same time gives the
    /// same shake). Zero when there is no trauma.
    pub fn sample(&self, time: f32) -> Shake {
        if self.level <= 0.0 {
            return Shake::default();
        }
        let s = &self.spec;
        let a = self.level.powf(s.exponent);
        let x = time * s.frequency;
        let channel = |i: u32| a * noise::value(x, self.seed.wrapping_add(i.wrapping_mul(0x632B_E5AB)));
        Shake {
            yaw: s.max_yaw.to_radians() * channel(0),
            pitch: s.max_pitch.to_radians() * channel(1),
            roll: s.max_roll.to_radians() * channel(2),
            offset: [s.max_offset[0] * channel(3), s.max_offset[1] * channel(4), s.max_offset[2] * channel(5)],
        }
    }
}
