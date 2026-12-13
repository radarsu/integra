//! Per-figure presentation pace: a struck (or striking) figure's animation slows for a moment
//! and recovers, while the world around it keeps its pace. Nothing ever stops: a dip slows a
//! figure's animation partially, it never freezes the game.
//!
//! The pace is what a client multiplies the figure's animation time step by. It is presentation
//! only: the figure's simulated motion is untouched.

use serde::{Deserialize, Serialize};

use crate::Envelope;

/// One dip in a figure's pace: how deep at its deepest and how it comes and goes (seconds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dip {
    /// How much slower at the deepest, `0..1` (the pace there is `1 - depth`; values are kept
    /// below 1 so a figure never stops).
    pub depth: f32,
    /// Seconds slowing down.
    pub attack: f32,
    /// Seconds held at the deepest.
    pub hold: f32,
    /// Seconds recovering.
    pub release: f32,
}

impl Dip {
    /// The deepest any dip may go, so a pace never reaches 0.
    pub const MAX_DEPTH: f32 = 0.95;

    pub fn envelope(&self) -> Envelope {
        Envelope::new(self.attack, self.hold, self.release)
    }

    /// The same dip `s` times as deep.
    pub fn scaled(self, s: f32) -> Dip {
        Dip { depth: self.depth * s, ..self }
    }

    /// How much slower `t` seconds after it began, `0..=MAX_DEPTH`.
    pub fn at(&self, t: f32) -> f32 {
        self.depth.clamp(0.0, Self::MAX_DEPTH) * self.envelope().at(t)
    }
}

#[derive(Clone, Copy, Debug)]
struct Active<K> {
    key: K,
    dip: Dip,
    elapsed: f32,
}

impl<K> Active<K> {
    fn depth(&self) -> f32 {
        self.dip.at(self.elapsed)
    }

    fn remaining(&self) -> f32 {
        self.dip.envelope().duration() - self.elapsed
    }
}

/// The dips running on any number of figures, each figure named by a key of the client's
/// (an entity id). Storage is fixed when made: it never grows, and a dip arriving when it is full
/// replaces the one closest to its end.
#[derive(Clone, Debug)]
pub struct Dilations<K> {
    active: Vec<Active<K>>,
    capacity: usize,
}

impl<K: Copy + Eq> Dilations<K> {
    /// Room for `capacity` dips running at once (at least one).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Dilations { active: Vec::with_capacity(capacity), capacity }
    }

    /// Starts a dip on `key`'s figure. Dips on one figure overlap: the deepest at each moment wins.
    pub fn dip(&mut self, key: K, dip: Dip) {
        if dip.depth <= 0.0 || dip.envelope().duration() <= 0.0 {
            return;
        }
        let entry = Active { key, dip, elapsed: 0.0 };
        if self.active.len() < self.capacity {
            self.active.push(entry);
        } else if let Some(slot) = self.active.iter_mut().min_by(|a, b| a.remaining().total_cmp(&b.remaining())) {
            *slot = entry;
        }
    }

    /// Advances every dip `dt` seconds and forgets the finished ones.
    pub fn update(&mut self, dt: f32) {
        for a in &mut self.active {
            a.elapsed += dt;
        }
        self.active.retain(|a| a.remaining() > 0.0);
    }

    /// `key`'s figure's pace now: 1 with no dip, `1 - depth` of its deepest dip otherwise.
    pub fn pace(&self, key: K) -> f32 {
        1.0 - self.active.iter().filter(|a| a.key == key).map(Active::depth).fold(0.0, f32::max)
    }

    /// Ends every dip on `key`'s figure (it left the view, it was removed).
    pub fn forget(&mut self, key: K) {
        self.active.retain(|a| a.key != key);
    }

    /// How many dips are running.
    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}
