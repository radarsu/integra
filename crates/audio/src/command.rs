//! What the director tells the mixer: a stream of 32-bit words (numbers as their `f32` bits),
//! written on the game's thread and read on the audio thread, in the browser moved across in one
//! `postMessage` a frame. Both ends are the same build, so the format carries no version; the
//! mixer stops reading at anything it does not understand.
//!
//! | op | words after it |
//! |---|---|
//! | `PLAY` | slot, sample, bus, flags, offset (frames), fade-in (s), [`Params`] |
//! | `SET` | slot, [`Params`] |
//! | `STOP` | slot, fade-out (s) |
//! | `BUS` | bus, gain, world (0/1) |
//! | `WORLD` | low-pass cutoff (Hz), gain |
//! | `REVERB` | decay (s), damping (0..1), wet |
//! | `MASTER` | gain |
//! | `HUSH` | fade-out (s): every voice |
//! | `UNLOAD` | sample, fade-out (s): every voice playing it; its PCM dropped once none does, as another is loaded |

use crate::spatial::OPEN;

pub const PLAY: u32 = 1;
pub const SET: u32 = 2;
pub const STOP: u32 = 3;
pub const BUS: u32 = 4;
pub const WORLD: u32 = 5;
pub const REVERB: u32 = 6;
pub const MASTER: u32 = 7;
pub const HUSH: u32 = 8;
pub const UNLOAD: u32 = 9;

/// `PLAY` flags: it loops; it is placed in space (each ear delayed and filtered on its own).
pub const LOOP: u32 = 1;
pub const SPATIAL: u32 = 2;

/// Words in a [`Params`].
pub const PARAMS: usize = 9;

/// How a voice plays now: its playback rate (frames of its sample a frame of output), its low-pass
/// cutoff (Hz), each ear's gain, delay (s) and what the head leaves of its highs (a gain above
/// [`HEAD_HZ`](crate::spatial::HEAD_HZ)), and its reverb send.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub rate: f32,
    pub gain: [f32; 2],
    pub delay: [f32; 2],
    pub cutoff: f32,
    pub highs: [f32; 2],
    pub send: f32,
}

impl Default for Params {
    /// Its sample as made, in both ears.
    fn default() -> Self {
        Params { rate: 1.0, gain: [1.0; 2], delay: [0.0; 2], cutoff: OPEN, highs: [1.0; 2], send: 0.0 }
    }
}

impl Params {
    fn write(&self, words: &mut Vec<u32>) {
        let p = self;
        for v in [p.rate, p.gain[0], p.gain[1], p.delay[0], p.delay[1], p.cutoff, p.highs[0], p.highs[1], p.send] {
            words.push(v.to_bits());
        }
    }

    pub fn read(words: &[u32]) -> Option<Params> {
        let w = words.get(..PARAMS)?;
        let f = |i: usize| f32::from_bits(w[i]);
        Some(Params {
            rate: f(0),
            gain: [f(1), f(2)],
            delay: [f(3), f(4)],
            cutoff: f(5),
            highs: [f(6), f(7)],
            send: f(8),
        })
    }

    /// Whether `other` differs from it enough to be worth sending (a change no ear would notice
    /// is not).
    pub fn differs(&self, other: &Params) -> bool {
        let rel = |a: f32, b: f32, tolerance: f32| (a - b).abs() > tolerance * a.abs().max(b.abs()).max(1e-4);
        rel(self.rate, other.rate, 0.002)
            || rel(self.cutoff, other.cutoff, 0.02)
            || (0..2).any(|e| {
                rel(self.gain[e], other.gain[e], 0.01)
                    || (self.delay[e] - other.delay[e]).abs() > 2e-6
                    || rel(self.highs[e], other.highs[e], 0.02)
            })
            || rel(self.send, other.send, 0.02)
    }
}

/// A frame's commands, being written.
#[derive(Clone, Debug, Default)]
pub struct Commands {
    pub words: Vec<u32>,
}

impl Commands {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn clear(&mut self) {
        self.words.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn play(&mut self, slot: u32, sample: u32, bus: u32, flags: u32, offset: f32, fade_in: f32, params: &Params) {
        self.words.extend([PLAY, slot, sample, bus, flags, offset.to_bits(), fade_in.to_bits()]);
        params.write(&mut self.words);
    }

    pub fn set(&mut self, slot: u32, params: &Params) {
        self.words.extend([SET, slot]);
        params.write(&mut self.words);
    }

    pub fn stop(&mut self, slot: u32, fade: f32) {
        self.words.extend([STOP, slot, fade.to_bits()]);
    }

    pub fn bus(&mut self, bus: u32, gain: f32, world: bool) {
        self.words.extend([BUS, bus, gain.to_bits(), world as u32]);
    }

    pub fn world(&mut self, cutoff: f32, gain: f32) {
        self.words.extend([WORLD, cutoff.to_bits(), gain.to_bits()]);
    }

    pub fn reverb(&mut self, decay: f32, damping: f32, wet: f32) {
        self.words.extend([REVERB, decay.to_bits(), damping.to_bits(), wet.to_bits()]);
    }

    pub fn master(&mut self, gain: f32) {
        self.words.extend([MASTER, gain.to_bits()]);
    }

    pub fn hush(&mut self, fade: f32) {
        self.words.extend([HUSH, fade.to_bits()]);
    }

    pub fn unload(&mut self, sample: u32, fade: f32) {
        self.words.extend([UNLOAD, sample, fade.to_bits()]);
    }
}
