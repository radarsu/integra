//! One budget for the whole screen. Every feel that draws over the picture (a blow's pulse, the
//! glow at the edge a blow came from, speed lines, a jolt's wash of colour, the closing in of
//! speed) asks for it on its own, and together they bury the fight they are meant to sell.
//! [`ScreenSpec::grant`] shares it out: the strongest is shown, the rest give way to it, and
//! nothing is laid over the middle of the picture or over the foe.
//!
//! Give it what every source asks for this frame ([`Claims`]) and draw what it grants. It keeps
//! nothing between frames and is continuous in what it is given, so effects that come and go
//! smoothly yield and return smoothly.

use serde::{Deserialize, Serialize};

/// What is asked of the screen this frame, or granted: strengths, `0..=1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Claims {
    /// Pulses where blows land.
    pub pulses: [Spot; 2],
    /// The glow at the screen's edge, on the side a blow came from.
    pub edge: f32,
    /// Speed lines.
    pub lines: f32,
    /// The wash of colour round the rim on a jolt.
    pub wash: f32,
    /// The picture closing in and streaming with speed.
    pub rush: f32,
}

/// A pulse on the screen: where (`0..=1` from the top left), how far it spreads (a share of the
/// screen's height) and how strong it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub at: [f32; 2],
    pub radius: f32,
    pub amount: f32,
}

/// How one kind of effect counts in the budget.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    /// The most of it ever shown, `0..=1`.
    pub most: f32,
    /// How much its strength counts against the others' when they compete.
    pub weight: f32,
}

const fn share(most: f32, weight: f32) -> Share {
    Share { most, weight }
}

/// How the screen is shared (see the module docs). The defaults put what a blow says before what
/// speed says.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScreenSpec {
    pub pulse: Share,
    pub edge: Share,
    pub lines: Share,
    pub wash: Share,
    pub rush: Share,
    /// How soon the weaker give way to the strongest: at 1 (the least) each keeps its share of what
    /// is asked in all, at more the weaker are gone sooner.
    pub yielding: f32,
    /// How far round the middle of the picture, and round the foe, is kept clear (shares of the
    /// screen's height).
    pub clear: f32,
    /// The most light a pulse lays there: its strength times its radius squared. A small one is
    /// shown whole, a wide one thinned to it.
    pub cover: f32,
}

impl Default for ScreenSpec {
    fn default() -> Self {
        ScreenSpec {
            pulse: share(0.7, 2.0),
            edge: share(0.9, 2.0),
            lines: share(0.4, 1.0),
            wash: share(0.15, 0.5),
            rush: share(0.6, 0.7),
            yielding: 3.0,
            clear: 0.3,
            cover: 0.004,
        }
    }
}

impl ScreenSpec {
    /// What is shown of `asked` on a picture `aspect` wide per high, the foe drawn at `foe` on it
    /// (`0..=1` from the top left; none: only the middle is kept clear).
    pub fn grant(&self, asked: &Claims, foe: Option<[f32; 2]>, aspect: f32) -> Claims {
        let mut shown = *asked;
        for pulse in &mut shown.pulses {
            pulse.amount = pulse.amount.min(self.uncovered(pulse, foe, aspect));
        }
        let kinds = [self.pulse, self.pulse, self.edge, self.lines, self.wash, self.rush];
        let [a, b] = &mut shown.pulses;
        let amounts =
            [&mut a.amount, &mut b.amount, &mut shown.edge, &mut shown.lines, &mut shown.wash, &mut shown.rush];
        // Each kept by its share of what is asked in all, sharpened: alone it is shown whole, and
        // the shares sum to 1, so together they never pass the strongest.
        let mut claims = [0.0f32; 6];
        for ((amount, kind), claim) in amounts.iter().zip(&kinds).zip(&mut claims) {
            *claim = (amount.min(kind.most).max(0.0) * kind.weight).powf(self.yielding.max(1.0));
        }
        let all: f32 = claims.iter().sum();
        for ((amount, kind), claim) in amounts.into_iter().zip(&kinds).zip(claims) {
            *amount = if all > 0.0 { amount.min(kind.most).max(0.0) * claim / all } else { 0.0 };
        }
        shown
    }

    /// The most a pulse may be where it is: [`ScreenSpec::cover`] over the middle and the foe,
    /// growing to anything by twice [`ScreenSpec::clear`] away.
    fn uncovered(&self, pulse: &Spot, foe: Option<[f32; 2]>, aspect: f32) -> f32 {
        let away = |from: [f32; 2]| ((pulse.at[0] - from[0]) * aspect).hypot(pulse.at[1] - from[1]);
        let near = foe.map_or(f32::INFINITY, away).min(away([0.5, 0.5]));
        let over = 1.0 - integra_math::ease::smoothstep(self.clear, self.clear * 2.0, near);
        let most = self.cover / (pulse.radius * pulse.radius).max(1e-6);
        1.0 + (most.min(1.0) - 1.0) * over
    }
}
