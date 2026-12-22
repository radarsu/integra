//! # integra-audio
//!
//! Game audio, in four parts that meet at one narrow seam (a stream of [`command`] words):
//!
//! ```text
//!  game client (main thread)                         │  audio thread (AudioWorklet, natively any)
//!  ─────────────────────────                         │  ──────────────────────────────────────────
//!  Library (sounds as data) ─► Bank ─► Audio ────────┼─► Mixer: voices → buses → reverb → world
//!          recipes ─► synth::render ─► PCM ──────────┼─►   filter → limiter → speakers
//!          recordings ─► flac::Decoding ─► PCM ──────┘
//!  listener, play / hold, Surroundings ─► Audio      │
//! ```
//!
//! - **Hearing** ([`spatial`]): where a sound is, relative to who hears it, becomes what each ear
//!   gets. Distance fades it (an inverse or linear rolloff, silent at the sound's `far`, which is
//!   what lets voices end), the side it is on pans it (equal power, never fully into one ear),
//!   reaches the far ear a little later (the interaural time difference, up to 0.66 ms) and duller
//!   (the head's shadow), a sound behind is a little duller than one in front, air takes the top
//!   off with distance, walls muffle and quieten it, a way round a corner places it at the corner
//!   and as far as its way is long ([`Way`]), and motion bends its pitch (Doppler).
//!   Close to a wide source (a burning tree, a waterfall) the sound surrounds you rather than
//!   comes from a point.
//! - **The director** ([`Audio`]): the game says what sounds where: one-shots ([`Audio::play`]),
//!   events ([`Audio::play_event`]: every layer the data gives one, each its own sound, delay,
//!   volume, pitch and chance, near or far, for the listener's own moments or everyone else's;
//!   [`Audio::play_event_toward`] aims a moment still to come, each sound's `peak` landing on it)
//!   and loops it keeps alive by naming them every frame ([`Audio::hold`], immediate mode: a
//!   fire stops being heard when the game stops naming it). The director decides what is
//!   actually mixed: every voice's loudness as heard is ranked with its priority and only the
//!   loudest few are given to the mixer; the rest are followed silently (*virtual*: their place
//!   in their sound advances) and come back, fading in where they would be, when they matter
//!   again. Sounds may limit how many of them play at once and how soon one may start again,
//!   and two of the same starting together in the same place merge into one, louder. A far sound
//!   arrives late (sound travels at 343 m/s: a blast across the valley is seen before it is
//!   heard); a loud one may duck other buses under it (an envelope from when it is first heard,
//!   the deepest of several winning on each bus), and a [`Muffle`] closes the world's filter
//!   for a moment (a blast too close: shell shock). **The way** to each voice ([`ways`]: straight,
//!   through a wall, past its edge, or round one or two corners through the openings the game
//!   knows and the ones a ring of rays finds) is asked of the game's world ([`Surroundings`])
//!   a few voices and line tests a frame within a strict budget: new spatial voices wait
//!   silently for their first answer, with priority and loudness deciding the order. Later
//!   changes ease in, a new direction turning rather than jumping. The space around the
//!   listener (how enclosed, how big, how open) is probed by casting a few rays a frame
//!   ([`Probe`]) and becomes the reverb's decay and level. A slowed world (bullet time) slows
//!   and dulls everything heard in it, never the
//!   interface.
//! - **Recordings** (each a variant): the library knows each by its length ([`Recorded`]); the
//!   game fetches its file when it wants it, decodes it in steps ([`bank::Preparation::recording`]:
//!   FLAC, [`flac`]; [`wav`] reads the 16-bit masters they are packed from) and loads it into the
//!   mixer ([`Mixer::load`], telling the director: [`Audio::loaded`]), each played at its own
//!   rate. A sample not needed for a while is let go ([`Audio::unload`]): its voices fade out, the
//!   mixer drops its PCM, and a sound that needs it later reports it missing
//!   ([`Audio::take_missing`]), so the game makes it again.
//!   A sound may instead be **synthesized** ([`synth`]) from a recipe (noise of a colour, tones
//!   with FM, crackles, bubbles; filters sweeping, envelopes, repeats, slow random wobble, drive),
//!   with as many variants as asked (each a different seed), loaded the same way;
//!   [`synth::Render`] yields between bounded steps, including normalization and loop folding.
//!   Synthesis cannot pass for a real source (a body, a blade, stone, a creature): those are
//!   recordings.
//! - **The mixer** ([`Mixer`]): plays up to [`mixer::VOICES`] voices with cubic interpolation
//!   at any pitch, each with per-ear gain, fractional delay and two-pole low-pass, ramping every
//!   parameter so nothing clicks; routes them into buses (volume, ducking) and the world's
//!   (reverb send, the world filter) or the interface's path; then a feedback-delay-network
//!   reverb, the world filter, a look-ahead limiter ([`mixer::Limiter`]: the gain glides down
//!   before a peak arrives and back up slowly, so a blast does not pump the mix) and the master
//!   volume. It allocates nothing while
//!   it renders. In a browser it runs on the audio thread in its own small WebAssembly module
//!   (the `worklet` feature: [`worklet`]), fed by `postMessage`, so the page's frame hitches
//!   never break the sound; natively it runs in-process (the headless client renders what it
//!   heard to a WAV file: [`wav`]).
//!
//! Nothing here names a game: a sound, a bus, an event are whatever the game's data names them.
//! None of it is simulation: nothing feeds back into the rules, and nothing needs determinism
//! (variation is drawn from a generator of the director's own).

pub mod bank;
pub mod chain;
pub mod command;
pub mod director;
pub mod flac;
pub mod mixer;
pub mod pack;
pub mod probe;
pub mod spatial;
pub mod synth;
pub mod wav;
pub mod ways;
#[cfg(feature = "worklet")]
pub mod worklet;

pub use bank::{Bank, BusDef, Duck, EventDef, EventId, EventKey, Layer, LayerDef, Library, Recorded, SampleSpec, SoundDef, SoundId, Who};
pub use chain::{Chain, Resolved};
pub use director::{Audio, Emit, Muffle, Settings, Stats};
pub use mixer::{Mixer, Pcm};
pub use probe::{Probe, Space};
pub use spatial::{Heard, Listener, Rolloff, Shape};
pub use synth::Recipe;
pub use ways::{Clear, Hearing, Lines, Opening, Surroundings, Way, Ways};

use integra_math::ease::smoothstep;

/// A swell's level (0..1) `t` seconds in: up over `attack`, held for `hold`, back down over
/// `release` (eased at both ends), 0 before and after.
pub(crate) fn swell(t: f32, attack: f32, hold: f32, release: f32) -> f32 {
    if t < 0.0 {
        0.0
    } else if t < attack {
        t / attack
    } else if t < attack + hold {
        1.0
    } else {
        1.0 - smoothstep(0.0, release.max(1e-6), t - attack - hold)
    }
}
