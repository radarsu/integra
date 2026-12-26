//! The light a blow leaves on the figure it lands on: brightest where it lands, running a short
//! way out over the body from there and gone in a blink. Never the whole figure at once: how far
//! it runs says how hard the blow was ([`Flash::reach`]).
//!
//! [`Flashes`] keeps those running, a few a figure ([`HITS`]), so a run of quick blows shows each
//! of them. Where each landed is the client's own (`A`: a place on the figure's skin, a point in
//! the world): it is kept beside the flash and handed back with it, untouched.

use serde::{Deserialize, Serialize};

use crate::Envelope;

/// The most flashes kept on one figure at once: one more takes the place of the faintest.
pub const HITS: usize = 3;

/// The share of its reach a flash lights the moment it lands, before it runs out.
const HEART: f32 = 0.6;

/// A flash of light on a figure's body, where a blow lands on it. Its defaults are an ordinary
/// blow's: warm, a hand or two across, gone in a sixth of a second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Flash {
    /// Linear RGB, `0..=1` per channel.
    pub color: [f32; 3],
    /// How strong it is where it lands, `0..=1`.
    pub amount: f32,
    /// How far it runs out over the body from there, metres.
    pub reach: f32,
    /// Seconds running out that far (it is brightest as it lands).
    pub run: f32,
    /// Seconds at full strength.
    pub hold: f32,
    /// Seconds fading out.
    pub fade: f32,
}

impl Default for Flash {
    fn default() -> Self {
        Flash { color: [1.0, 0.93, 0.82], amount: 0.55, reach: 0.28, run: 0.05, hold: 0.03, fade: 0.12 }
    }
}

impl Flash {
    /// The flash of a blow `scale` times as hard: as much stronger (at most full), running as much
    /// further, held and fading longer by the scale's square root.
    pub fn scaled(self, scale: f32) -> Flash {
        let scale = scale.max(0.0);
        let s = scale.sqrt();
        Flash {
            amount: (self.amount * scale).min(1.0),
            reach: self.reach * scale,
            run: self.run * s,
            hold: self.hold * s,
            fade: self.fade * s,
            ..self
        }
    }

    /// Its strength `t` seconds after the blow landed.
    pub fn at(&self, t: f32) -> f32 {
        self.amount * Envelope::new(0.0, self.hold, self.fade).at(t)
    }

    /// How far from where it landed it lights the body `t` seconds after, metres.
    pub fn front(&self, t: f32) -> f32 {
        let run = if self.run > 0.0 { integra_math::ease::ease_out(t.max(0.0) / self.run) } else { 1.0 };
        self.reach * (HEART + (1.0 - HEART) * run)
    }

    fn duration(&self) -> f32 {
        self.hold + self.fade
    }
}

/// One flash running on a figure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flashing<A> {
    /// Where it landed, as the client keeps it.
    pub at: A,
    pub flash: Flash,
    /// Seconds since it landed.
    pub elapsed: f32,
}

impl<A> Flashing<A> {
    /// Its strength now.
    pub fn amount(&self) -> f32 {
        self.flash.at(self.elapsed)
    }

    /// How far from where it landed it lights the body now, metres.
    pub fn front(&self) -> f32 {
        self.flash.front(self.elapsed)
    }
}

/// The flashes running on any number of figures, each figure named by a key of the client's (an
/// entity id), at most [`HITS`] on one. Storage is fixed when made: it never grows, and a flash
/// arriving when there is no room takes the faintest's place.
#[derive(Clone, Debug)]
pub struct Flashes<K, A> {
    active: Vec<(K, Flashing<A>)>,
    capacity: usize,
}

impl<K: Copy + Eq, A> Flashes<K, A> {
    /// Room for `capacity` flashes running at once (at least one).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Flashes { active: Vec::with_capacity(capacity), capacity }
    }

    /// Starts `flash` on `key`'s figure where it was struck (`at`), beside those running on it.
    pub fn flash(&mut self, key: K, at: A, flash: Flash) {
        if flash.amount <= 0.0 || flash.reach <= 0.0 || flash.duration() <= 0.0 {
            return;
        }
        let entry = (key, Flashing { at, flash, elapsed: 0.0 });
        let full = self.active.iter().filter(|(k, _)| *k == key).count() >= HITS;
        if !full && self.active.len() < self.capacity {
            self.active.push(entry);
            return;
        }
        let faintest = |a: &&mut (K, Flashing<A>), b: &&mut (K, Flashing<A>)| a.1.amount().total_cmp(&b.1.amount());
        if let Some(slot) = self.active.iter_mut().filter(|(k, _)| !full || *k == key).min_by(faintest) {
            *slot = entry;
        }
    }

    /// Advances every flash `dt` seconds and forgets the finished ones.
    pub fn update(&mut self, dt: f32) {
        self.active.retain_mut(|(_, f)| {
            f.elapsed += dt;
            f.elapsed < f.flash.duration()
        });
    }

    /// The flashes running on `key`'s figure ([`HITS`] at most).
    pub fn on(&self, key: K) -> impl Iterator<Item = &Flashing<A>> {
        self.active.iter().filter(move |(k, _)| *k == key).map(|(_, f)| f)
    }

    /// Every flash running, and on whom.
    pub fn iter(&self) -> impl Iterator<Item = (K, &Flashing<A>)> {
        self.active.iter().map(|(k, f)| (*k, f))
    }

    /// Ends every flash on `key`'s figure (it fell, it was removed).
    pub fn forget(&mut self, key: K) {
        self.active.retain(|(k, _)| *k != key);
    }

    /// How many flashes are running.
    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}
