//! Per-impact feel as data: what one kind of impact does to the one who struck, the one struck
//! and those near it, and how it escalates along a combo. A game loads [`Profile`]s from JSON
//! (every field may be omitted and takes its default; unknown fields are refused) and, when an
//! impact happens, [`Profile::resolve`]s it for the hit's place in its sequence, then plays each
//! role's parts on the right figure, camera, screen and mixer, every strength times the resolved
//! [`Resolved::scale`].
//!
//! Every name here (`sound`, `splash`, a role's `sound`) is the game's own: an audio event, a
//! visual effect function. Nothing in this crate looks them up.

use serde::{Deserialize, Serialize};

use crate::ease::Envelope;
use crate::{Attenuation, Dip, Kick};

/// One kind of impact's feel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    /// The audio event played in the world at the contact point (a step may override it).
    pub sound: Option<String>,
    /// The visual effect at the contact point, a name the game maps to its own effect.
    pub splash: Option<String>,
    /// What each party to the impact feels.
    pub roles: Roles,
    /// Escalation along a sequence of hits: every step whose conditions all hold applies.
    pub steps: Vec<Step>,
}

/// What each party to an impact feels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Roles {
    /// The one whose action landed.
    pub striker: Role,
    /// The one it landed on.
    pub struck: Role,
    /// Everyone else, by their distance from the contact point.
    pub near: NearRole,
}

/// What one party to an impact feels. Every part is optional; strengths are scaled by
/// [`Resolved::scale`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Role {
    /// The party's figure's animation pace dip.
    pub dilation: Option<Dip>,
    /// Trauma added to this party's camera, `0..=1` (see [`crate::Trauma::add`]).
    pub shake: f32,
    /// A jolt to this party's camera.
    pub kick: Option<KickImpulse>,
    /// A flash of the party's figure's body (and, if the game wishes, a tint of its screen).
    pub flash: Option<Flash>,
    /// A screen-space pulse at the contact point, seen by this party.
    pub pulse: Option<Pulse>,
    /// A pulse at the screen's edge on the side the impact came from, seen by this party.
    pub edge: Option<Edge>,
    /// Strength of the additive reaction the party's figure's body plays (the game's unit:
    /// what its animation reads as a full reaction is 1).
    pub react: f32,
    /// An audio event only this party hears (or its figure plays).
    pub sound: Option<String>,
    /// A muffling of what this party hears.
    pub muffle: Option<Muffle>,
    /// Whether this party sees a hit marker at its crosshair.
    pub marker: bool,
}

/// What bystanders feel of an impact, fading with their distance from the contact point.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NearRole {
    /// Trauma added to a bystander's camera at full strength.
    pub shake: f32,
    /// How the strength fades with distance.
    pub attenuation: Attenuation,
    /// A screen-space pulse at the contact point bystanders see, its strength faded by
    /// `attenuation` ([`NearRole::pulse_at`]).
    pub pulse: Option<Pulse>,
    /// An audio event bystanders hear (spatialized by the mixer, not by `attenuation`).
    pub sound: Option<String>,
}

impl NearRole {
    /// Trauma for a bystander `distance` metres from the contact point.
    pub fn shake_at(&self, distance: f32) -> f32 {
        self.shake * self.attenuation.gain(distance)
    }

    /// The pulse a bystander `distance` metres from the contact point sees, if any reaches them.
    pub fn pulse_at(&self, distance: f32) -> Option<Pulse> {
        let gain = self.attenuation.gain(distance);
        self.pulse.filter(|_| gain > 0.0).map(|p| Pulse { amount: p.amount * gain, ..p })
    }
}

/// A camera jolt as authored: how far each camera-local channel swings at its peak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KickImpulse {
    /// Metres the camera is pushed back (negative: forward).
    pub back: f32,
    /// Metres pushed up.
    pub up: f32,
    /// Metres pushed right.
    pub side: f32,
    /// Degrees turned left.
    pub yaw: f32,
    /// Degrees turned up.
    pub pitch: f32,
    /// Degrees the top tilts left.
    pub roll: f32,
    /// Degrees the vertical field of view widens (negative: a punch-in).
    pub fov: f32,
}

impl KickImpulse {
    /// The jolt in [`crate::CameraKick`]'s terms (camera-local metres, radians).
    pub fn kick(&self) -> Kick {
        Kick {
            offset: [self.side, self.up, self.back],
            turn: [self.yaw.to_radians(), self.pitch.to_radians(), self.roll.to_radians()],
            fov: self.fov.to_radians(),
        }
    }
}

/// A flash of colour over a figure's body (or a viewer's screen).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Flash {
    /// Linear RGB, `0..=1` per channel.
    pub color: [f32; 3],
    /// How much of the colour at its strongest, `0..=1`.
    pub amount: f32,
    /// Seconds at full strength.
    pub hold: f32,
    /// Seconds fading out.
    pub fade: f32,
}

impl Flash {
    /// The colour's share `t` seconds after the impact.
    pub fn at(&self, t: f32) -> f32 {
        self.amount * Envelope::new(0.0, self.hold, self.fade).at(t)
    }
}

/// A screen-space ring or bloom at the contact point, spreading and fading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pulse {
    /// How far it spreads, as a share of the screen's height.
    pub radius: f32,
    /// Its strength at the start, `0..=1`.
    pub amount: f32,
    /// Linear RGB, `0..=1` per channel.
    pub tint: [f32; 3],
    /// Chromatic aberration in its wake, `0..=1`.
    pub chroma: f32,
    /// Seconds from the impact until it is gone.
    pub duration: f32,
}

impl Pulse {
    /// How far through its spread `t` seconds after the impact, `0..=1` (eased out).
    pub fn progress(&self, t: f32) -> f32 {
        if self.duration <= 0.0 { 1.0 } else { integra_math::ease::ease_out(t / self.duration) }
    }

    /// Its strength `t` seconds after the impact.
    pub fn at(&self, t: f32) -> f32 {
        self.amount * Envelope::new(0.0, 0.0, self.duration).at(t)
    }
}

/// A glow along the screen's edge on the side the impact came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Edge {
    /// Its strength at the start, `0..=1`.
    pub amount: f32,
    /// Linear RGB, `0..=1` per channel.
    pub tint: [f32; 3],
    /// Seconds from the impact until it is gone.
    pub duration: f32,
}

impl Edge {
    /// Its strength `t` seconds after the impact.
    pub fn at(&self, t: f32) -> f32 {
        self.amount * Envelope::new(0.0, 0.0, self.duration).at(t)
    }
}

/// What a party hears dulled for a moment: the world's sound low-passed and quietened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Muffle {
    /// The low-pass cutoff at the deepest, Hz.
    pub cutoff_hz: f32,
    /// The gain at the deepest, linear `0..=1`.
    pub gain: f32,
    /// Seconds dulling.
    pub attack: f32,
    /// Seconds held at the deepest.
    pub hold: f32,
    /// Seconds clearing.
    pub release: f32,
}

impl Muffle {
    pub fn envelope(&self) -> Envelope {
        Envelope::new(self.attack, self.hold, self.release)
    }

    /// How far toward the deepest `t` seconds after the impact, `0..=1`: blend from the open
    /// mix toward `cutoff_hz` and `gain` by it.
    pub fn at(&self, t: f32) -> f32 {
        self.envelope().at(t)
    }
}

/// One escalation step: applies when every condition it names holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Step {
    /// The hit's place in its sequence, as the game numbers it.
    pub hit: Option<u32>,
    /// Whether the hit ends its sequence.
    #[serde(rename = "final")]
    pub final_: Option<bool>,
    /// Whether the hit felled the one struck.
    pub felled: Option<bool>,
    /// Multiplies every strength.
    pub scale: f32,
    /// Semitones added to the impact's sounds' pitch.
    pub pitch: f32,
    /// Replaces the impact's world sound.
    pub sound: Option<String>,
    /// Felt as a heavy blow whatever its harm: it shakes the camera (a combo's climax).
    pub heavy: bool,
}

impl Default for Step {
    fn default() -> Self {
        Step { hit: None, final_: None, felled: None, scale: 1.0, pitch: 0.0, sound: None, heavy: false }
    }
}

impl Step {
    /// Whether this step applies to a hit.
    pub fn matches(&self, hit: u32, is_final: bool, felled: bool) -> bool {
        self.hit.is_none_or(|h| h == hit)
            && self.final_.is_none_or(|f| f == is_final)
            && self.felled.is_none_or(|f| f == felled)
    }
}

/// An impact's feel for one hit, after its escalation steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved<'a> {
    /// Every strength's multiplier: the product of the matching steps' scales.
    pub scale: f32,
    /// Semitones added to the impact's sounds' pitch: the sum of the matching steps'.
    pub pitch: f32,
    /// The world sound at the contact point: the last matching step's override, else the
    /// profile's.
    pub sound: Option<&'a str>,
    /// Whether a matching step makes it felt as a heavy blow ([`Step::heavy`]).
    pub heavy: bool,
}

impl Resolved<'_> {
    /// The pitch as a playback-rate multiplier.
    pub fn rate(&self) -> f32 {
        semitones_to_rate(self.pitch)
    }
}

/// A pitch shift in semitones as a playback-rate multiplier (12 semitones double it).
pub fn semitones_to_rate(semitones: f32) -> f32 {
    (semitones / 12.0).exp2()
}

impl Profile {
    /// The feel of the hit at place `hit` in its sequence, ending it or not, felling or not.
    pub fn resolve(&self, hit: u32, is_final: bool, felled: bool) -> Resolved<'_> {
        let mut resolved = Resolved { scale: 1.0, pitch: 0.0, sound: self.sound.as_deref(), heavy: false };
        for step in self.steps.iter().filter(|s| s.matches(hit, is_final, felled)) {
            resolved.scale *= step.scale;
            resolved.pitch += step.pitch;
            resolved.heavy |= step.heavy;
            if let Some(sound) = &step.sound {
                resolved.sound = Some(sound);
            }
        }
        resolved
    }
}
