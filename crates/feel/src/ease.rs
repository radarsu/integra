//! [`Envelope`]: a rise, a hold and a fall in seconds, shaped by the easing curves
//! (`integra_math::ease`, every crate's).

use integra_math::ease::{ease_out, smoothstep};
use serde::{Deserialize, Serialize};

/// A shape over time, `0..=1`: rises over `attack` (smoothly), holds at 1 for `hold`, then falls
/// over `release` with an ease-out (fast at first, settling gently), all in seconds. A zero
/// `attack` starts at 1; a zero `release` ends abruptly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Envelope {
    /// Seconds rising from 0 to 1.
    pub attack: f32,
    /// Seconds held at 1.
    pub hold: f32,
    /// Seconds falling from 1 to 0.
    pub release: f32,
}

impl Envelope {
    pub const fn new(attack: f32, hold: f32, release: f32) -> Self {
        Envelope { attack, hold, release }
    }

    /// The whole shape's length, seconds.
    pub fn duration(&self) -> f32 {
        self.attack + self.hold + self.release
    }

    /// Whether the shape is over `t` seconds after it began.
    pub fn done(&self, t: f32) -> bool {
        t >= self.duration()
    }

    /// The shape's value `t` seconds after it began: 0 before it and after it, 1 while held.
    pub fn at(&self, t: f32) -> f32 {
        if t < 0.0 {
            return 0.0;
        }
        if t < self.attack {
            return smoothstep(0.0, 1.0, t / self.attack);
        }
        let t = t - self.attack;
        if t < self.hold {
            return 1.0;
        }
        let t = t - self.hold;
        if t < self.release { 1.0 - ease_out(t / self.release) } else { 0.0 }
    }
}
