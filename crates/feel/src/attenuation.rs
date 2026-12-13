//! How much of a world-space source's feel reaches someone at a distance from it (an explosion
//! shaking bystanders' cameras).

use serde::{Deserialize, Serialize};

/// Full strength within `inner` metres, none past `outer` metres, and `(1 - x)^exponent` between,
/// `x` going from 0 at `inner` to 1 at `outer` (a higher `exponent` falls away faster).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Attenuation {
    /// Metres within which the full strength is felt.
    pub inner: f32,
    /// Metres beyond which nothing is felt.
    pub outer: f32,
    /// The falloff curve's power between the two.
    pub exponent: f32,
}

impl Default for Attenuation {
    fn default() -> Self {
        Attenuation { inner: 2.0, outer: 25.0, exponent: 2.0 }
    }
}

impl Attenuation {
    /// The share felt at `distance` metres, `0..=1`.
    pub fn gain(&self, distance: f32) -> f32 {
        if distance <= self.inner {
            return 1.0;
        }
        if distance >= self.outer {
            return 0.0;
        }
        let x = (distance - self.inner) / (self.outer - self.inner);
        (1.0 - x).powf(self.exponent)
    }
}
