//! # integra-feel
//!
//! Game feel for impacts: the camera, the screen, the figures and the mix reacting to a hit, so
//! a hit lands with weight. Presentation only: a client drives it each frame from the impact
//! events it sees, and nothing in it feeds back into the rules. Nothing stops the world either:
//! a hit slows the figures involved (partially, briefly), never the game.
//!
//! The primitives, each usable alone:
//!
//! - **[`Envelope`]**: a rise, a hold and a fall in seconds, `0..=1` (smooth attack, ease-out
//!   release: `integra_math::ease`'s curves). Everything that comes and goes is shaped by one.
//! - **[`Trauma`]**: Eiserloh's trauma shake. Impacts add trauma, which decays linearly; the shake
//!   is `trauma^exponent` times each channel's maximum ([`TraumaSpec`]) times smooth noise, one
//!   curve per channel (yaw, pitch, roll, three offsets), giving a [`Shake`].
//! - **[`CameraKick`]**: a jolt that springs back. A [`Kick`] names each camera-local channel's
//!   peak swing; damped springs (`integra_math::spring`: exact solution, stable at any frame
//!   time) carry it out and back, overshooting a little when under-damped ([`KickSpec`]).
//! - **[`Attenuation`]**: how much of a world-space source reaches someone at a distance (a blast
//!   shaking bystanders).
//! - **[`Dilations`]**: per-figure animation pace dips ([`Dip`]): a struck figure's animation
//!   slows and recovers while everything else keeps its pace. The deepest overlapping dip wins.
//! - **[`Flashes`]**: the light a blow leaves on the body it lands on ([`Flash`]): brightest where
//!   it lands, running a short way out over the skin and gone, further the harder the blow. A few
//!   at once on a figure, each kept with where it landed.
//! - **[`ScreenSpec`]**: one budget for everything drawn over the whole picture: the strongest of
//!   what is asked is shown, the rest give way, and the middle and the foe stay clear.
//! - **[`CameraFeel`]**: a camera's trauma and kick together, laid over the pose the client's
//!   camera computed ([`CameraPose`]), scaled by the player's screen-shake setting.
//! - **[`Profile`]**: one kind of impact's feel as data (JSON): per role (the striker, the struck,
//!   bystanders) a pace dip, shake, kick, body flash, screen pulse and edge pulse, body reaction,
//!   sounds, muffling and a hit marker, escalating along a combo by [`Step`]s.
//!
//! How a client composes them, each frame:
//!
//! ```text
//!  impact events ─► Profile::resolve(hit, final, felled) ─► scale, pitch, sound
//!     striker / struck role ─► Dilations::dip(figure)        ─► figure's animation dt × pace
//!                            ─► CameraFeel::shake / kick       (the viewer's own role only)
//!                            ─► Flashes::flash(figure, where it landed) ─► the figure's drawn light
//!                            ─► pulse, edge, muffle, marker: client timers on Envelopes
//!     near role ────────────► CameraFeel::shake(NearRole::shake_at(distance)), NearRole::pulse_at
//!  every frame: Dilations::update(dt), Flashes::update(dt), CameraFeel::update(dt)
//!               everything over the picture (pulses, edge, speed) ─► ScreenSpec::grant ─► drawn
//!               draw with CameraFeel::apply(camera, time, setting); aim with the camera as is
//! ```
//!
//! **Aim is never shaken.** The client keeps its unshaken camera for every ray it aims, picks or
//! commands with; only what is drawn moves.
//!
//! The same seed shakes the same way at the same times, so a replay or a screenshot is
//! repeatable, but none of this is simulation: but for the springs (`integra_math::spring`), plain
//! `f32` math with the standard library's functions. Nothing allocates per frame: [`Dilations`]
//! and [`Flashes`] have a fixed capacity, the rest is fixed size. Nothing here names a game; strikes, figures and sounds
//! are whatever the game's data says.

pub mod attenuation;
pub mod camera;
pub mod dilation;
pub mod ease;
pub mod flash;
pub mod noise;
pub mod profile;
pub mod screen;
pub mod spring;
pub mod trauma;

pub use attenuation::Attenuation;
pub use camera::{CameraFeel, CameraPose};
pub use dilation::{Dilations, Dip};
pub use ease::Envelope;
pub use flash::{Flash, Flashes, Flashing};
pub use profile::{
    Edge, KickImpulse, Muffle, NearRole, Profile, Pulse, Resolved, Role, Roles, Step, semitones_to_rate,
};
pub use screen::{Claims, ScreenSpec, Share, Spot};
pub use spring::{CameraKick, Kick, KickSpec};
pub use trauma::{Shake, Trauma, TraumaSpec};

#[cfg(test)]
mod tests;
