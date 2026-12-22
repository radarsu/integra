//! Hearing a sound where it is: from the listener and the source (where each is, how each
//! moves) and how the sound spreads ([`Shape`]) to what each ear gets ([`Heard`]): a gain, a
//! delay and a low-pass cutoff per ear, and a pitch.
//!
//! - **Distance** ([`attenuation`]): full volume within `near`, then an inverse (`near / d`, as
//!   sound pressure falls in open air) or a linear rolloff, eased to silence by `far`. Beyond
//!   `far` a sound is not heard at all, which is what lets the director retire it.
//! - **Direction**: equal-power panning by how far to the side the source is (the sine of its
//!   azimuth), at most [`PAN_WIDTH`] of the way, so a source at your side is louder in the near
//!   ear but still in both, as heads hear. The far ear also hears it later, by up to
//!   [`MAX_ITD`] (the interaural time difference the brain localizes low sounds by), and duller,
//!   by up to [`SHADOW_OCTAVES`] (the head's shadow, how highs are localized). A source behind is a
//!   little duller in both ears ([`BEHIND_OCTAVES`]): the outer ear's cue for front and back.
//!   Within a source's `size` the direction fades out: close to a burning tree the fire is all
//!   around you, not a point at its centre.
//! - **Air** dulls a sound by an octave every [`AIR_METRES`] (times the shape's `air`): a far
//!   blast is a rumble.
//! - **Its way** ([`Way`]: straight, through walls, round corners) muffles by up to
//!   [`OCCLUSION_OCTAVES`] and quietens by up to [`OCCLUSION_LOSS`] (its `muffle`), turns it
//!   towards the point it seems to come from (its `via`: the doorway it comes through), and its
//!   length (its `longer`) is the distance it is faded and dulled by.
//! - **Motion** bends the pitch (Doppler): `(c + v_listener) / (c + v_source)` along the line
//!   between them, each speed scaled by the shape's `doppler` and kept under half the speed of
//!   sound, the pitch kept within an octave either way.

use integra_math::ease::smoothstep;
use integra_math::vec;
use serde::Deserialize;

use crate::ways::Way;

/// Metres a second.
pub const SPEED_OF_SOUND: f32 = 343.0;
/// The most the far ear hears a sound later than the near one, seconds (a head 17.5 cm across).
pub const MAX_ITD: f32 = 0.00066;
/// How far towards one ear a sound fully to the side is panned (1 would be that ear alone).
pub const PAN_WIDTH: f32 = 0.8;
/// Octaves the far ear's cutoff drops for a sound fully to the side.
pub const SHADOW_OCTAVES: f32 = 2.2;
/// Octaves both ears' cutoff drops for a sound right behind.
pub const BEHIND_OCTAVES: f32 = 0.7;
/// Metres of air that take an octave off the top (at `air` 1).
pub const AIR_METRES: f32 = 160.0;
/// Octaves a fully occluded sound's cutoff drops, and the share of its gain it loses.
pub const OCCLUSION_OCTAVES: f32 = 3.2;
pub const OCCLUSION_LOSS: f32 = 0.6;
/// The top of hearing, and the lowest cutoff anything is filtered to (Hz).
pub const OPEN: f32 = 20_000.0;
pub const DULLEST: f32 = 180.0;

/// Who hears: where, facing which way (`forward` and `up`, unit and perpendicular), moving how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub velocity: [f32; 3],
}

impl Default for Listener {
    fn default() -> Self {
        Listener { position: [0.0; 3], forward: [0.0, 0.0, -1.0], up: [0.0, 1.0, 0.0], velocity: [0.0; 3] }
    }
}

impl Listener {
    /// Facing from `eye` towards `target` (a camera), upright.
    pub fn looking(eye: [f32; 3], target: [f32; 3], velocity: [f32; 3]) -> Listener {
        let forward = vec::normalize_or(vec::sub(target, eye), [0.0, 0.0, -1.0]);
        // Up, made perpendicular to forward (looking straight up or down, any up will do).
        let side = vec::normalize_or(vec::cross(forward, [0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]);
        let up = vec::cross(side, forward);
        Listener { position: eye, forward, up, velocity }
    }

    /// To the listener's right (unit).
    pub fn right(&self) -> [f32; 3] {
        vec::cross(self.forward, self.up)
    }
}

/// How loudness falls between `near` and `far`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rolloff {
    /// `near / d`: how sound falls in open air (6 dB for each doubling of distance).
    #[default]
    Inverse,
    /// Straight down from full at `near` to nothing at `far`.
    Linear,
}

/// How a sound spreads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Full volume within `near` metres; nothing beyond `far`.
    pub near: f32,
    pub far: f32,
    pub rolloff: Rolloff,
    /// How wide the source is (metres): within it, it surrounds rather than comes from a point.
    pub size: f32,
    /// How much motion bends its pitch (0: not at all, 1: as physics has it).
    pub doppler: f32,
    /// How much air dulls it with distance (1: as air does).
    pub air: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Shape { near: 2.0, far: 60.0, rolloff: Rolloff::Inverse, size: 0.0, doppler: 1.0, air: 1.0 }
    }
}

/// What the ears get of a sound (left, right).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    pub gain: [f32; 2],
    /// Seconds each ear hears it late (only ever one of them, by the interaural difference).
    pub delay: [f32; 2],
    /// Each ear's low-pass cutoff, Hz.
    pub cutoff: [f32; 2],
    /// Its pitch, as motion bends it (1: as made).
    pub pitch: f32,
    /// Metres away, and the distance's share of its loudness alone (0..1).
    pub distance: f32,
    pub attenuation: f32,
}

impl Heard {
    /// Heard the same anywhere, in both ears alike, as made (the interface, a bed of ambience).
    pub const FLAT: Heard = Heard {
        gain: [1.0, 1.0],
        delay: [0.0, 0.0],
        cutoff: [OPEN, OPEN],
        pitch: 1.0,
        distance: 0.0,
        attenuation: 1.0,
    };

    /// The louder ear's gain: how loud it is, as heard.
    pub fn loudness(&self) -> f32 {
        self.gain[0].max(self.gain[1])
    }
}

/// The distance's share of a sound's loudness at `distance` metres.
pub fn attenuation(shape: &Shape, distance: f32) -> f32 {
    let near = shape.near.max(0.01);
    let far = shape.far.max(near + 0.01);
    let beyond = (distance - near).max(0.0);
    let falloff = match shape.rolloff {
        Rolloff::Inverse => near / (near + beyond),
        Rolloff::Linear => 1.0 - (beyond / (far - near)).min(1.0),
    };
    // The last stretch eases to nothing at `far`, so a sound leaves hearing without a step.
    let fade = 1.0 - smoothstep(near + (far - near) * 0.6, far, distance);
    falloff * fade
}

/// How `listener` hears a sound at `at` moving at `velocity`, spreading as `shape`, coming its
/// `way` (straight, through walls, round corners: [`Way`]): from the direction of the point it
/// seems to come from, as far away as its way is long, as muffled as the way has it.
pub fn hear(listener: &Listener, at: [f32; 3], velocity: [f32; 3], shape: &Shape, way: &Way) -> Heard {
    let from = way.from(at);
    let toward = vec::normalize_or(vec::sub(from, listener.position), listener.forward);
    let distance = vec::distance(at, listener.position) + way.longer.max(0.0);
    let occlusion = way.muffle.clamp(0.0, 1.0);
    let attenuation = attenuation(shape, distance);

    // Direction, fading out within a wide source.
    let focus = if shape.size > 0.0 { smoothstep(0.0, 1.0, distance / shape.size) } else { 1.0 };
    let side = vec::dot(toward, listener.right()).clamp(-1.0, 1.0) * focus;
    let behind = (-vec::dot(toward, listener.forward)).max(0.0) * focus;
    let theta = (side * PAN_WIDTH + 1.0) * std::f32::consts::FRAC_PI_4;
    let level = attenuation * (1.0 - OCCLUSION_LOSS * occlusion) * std::f32::consts::SQRT_2;
    let gain = [theta.cos() * level, theta.sin() * level];

    // The far ear: later and duller.
    let itd = MAX_ITD * side.abs();
    let delay = if side > 0.0 { [itd, 0.0] } else { [0.0, itd] };
    let common = distance * shape.air.max(0.0) / AIR_METRES + BEHIND_OCTAVES * behind + OCCLUSION_OCTAVES * occlusion;
    let shadow = SHADOW_OCTAVES * side.abs();
    let (left, right) = if side > 0.0 { (common + shadow, common) } else { (common, common + shadow) };
    let cutoff = [octaves_down(left), octaves_down(right)];

    // Doppler along its way: the listener's speed towards where it comes from, the source's away
    // from there.
    let pitch = if shape.doppler > 0.0 && distance > 1e-3 {
        let limit = SPEED_OF_SOUND * 0.5;
        let away = if way.via.is_some() { vec::normalize_or(vec::sub(at, from), toward) } else { toward };
        let listener_in = (vec::dot(listener.velocity, toward) * shape.doppler).clamp(-limit, limit);
        let source_out = (vec::dot(velocity, away) * shape.doppler).clamp(-limit, limit);
        ((SPEED_OF_SOUND + listener_in) / (SPEED_OF_SOUND + source_out)).clamp(0.5, 2.0)
    } else {
        1.0
    };
    Heard { gain, delay, cutoff, pitch, distance, attenuation }
}

/// [`OPEN`] lowered by `octaves`, never under [`DULLEST`].
fn octaves_down(octaves: f32) -> f32 {
    (OPEN * (-octaves.max(0.0)).exp2()).max(DULLEST)
}
