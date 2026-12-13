//! What was shown happening, kept for presentation to ask of it as of the moment it draws: the
//! last signal of a kind about an entity, and each signal once, when its moment comes.
//!
//! The feed ([`crate::signals`]) hands over each signal once, as soon as it arrives: an own one as
//! it is predicted, anyone else's as a state carries it. But nothing is drawn at the moment a
//! signal arrives: the player's own present is drawn between its last two local ticks, everyone
//! else a timeline's buffer in the past (`crate::present`). So a [`History`] keeps every signal
//! shown for a while ([`History::new`]: so many ticks behind the newest) and answers on the clock
//! each one is drawn on:
//!
//! - **Its moment** ([`History::release`]): a signal is *due* once the clock it is shown on (the
//!   predicted present's for the player's own, the timeline's for the rest: [`Shown::own`]) has
//!   reached its tick. Each is due once ([`History::due`]: this frame's), in tick order, so what
//!   plays a signal (a sound, a burst of sparks) plays it as the figure it is about is drawn doing
//!   it, and never twice. An own signal the server withdrew (`crate::signals`) is dropped; if it
//!   was already due it is said once ([`History::withdrawn`]) for what still shows it to let go.
//! - **The last of a kind about an entity as of a tick** ([`History::last`]): the newest signal of
//!   kind `T` with the entity as its subject (its first party: a blow it took, not one it dealt)
//!   emitted by then. Asked at the tick the entity is drawn at (`crate::Frame::last`), a body drawn
//!   in the past is drawn with the last blow dealt it by then, never one from its future. The
//!   newest whose moment has come on its own clock ([`History::last_shown`]) is the one the player
//!   saw last: a blow the player dealt counts at once, as it was dealt, though the figure struck is
//!   drawn reaching it a moment later.
//!   Signals hold entity ids only as their parties (`integra_kernel::Signal::parties`, part of
//!   their key), which is what this asks by, so no signal needs an id of its own.
//!
//! A history is a session's: another session, or a timeline started over, starts with none.

use integra_kernel::{EntityId, Schema, Signal, SignalKey};

use crate::signals::Shown;

/// One signal kept, and whether its moment has come.
#[derive(Clone, Debug)]
struct Kept {
    shown: Shown,
    released: bool,
}

/// What was shown happening, on the clocks it is drawn on (see the [module docs](self)).
#[derive(Clone, Debug)]
pub struct History {
    /// In key order (tick first).
    kept: Vec<Kept>,
    /// How many ticks behind the newest a signal is kept.
    keep: u64,
    due: Vec<Shown>,
    withdrawn: Vec<SignalKey>,
    /// Withdrawn since the last release, of those already due.
    withdrawing: Vec<SignalKey>,
}

impl History {
    /// Keeping each signal `keep` ticks behind the newest.
    pub fn new(keep: u64) -> History {
        History { kept: Vec::new(), keep, due: Vec::new(), withdrawn: Vec::new(), withdrawing: Vec::new() }
    }

    /// Keep what the feed showed.
    pub fn take(&mut self, shown: Vec<Shown>) {
        for shown in shown {
            let at = self.kept.partition_point(|k| k.shown.key < shown.key);
            if self.kept.get(at).is_some_and(|k| k.shown.key == shown.key) {
                continue;
            }
            self.kept.insert(at, Kept { shown, released: false });
        }
        let newest = self.kept.last().map_or(0, |k| k.shown.key.tick);
        let horizon = newest.saturating_sub(self.keep);
        let old = self.kept.partition_point(|k| k.shown.key.tick < horizon);
        self.kept.drain(..old);
    }

    /// Drop what the server withdrew; of those already due, say so at the next release.
    pub fn withdraw(&mut self, keys: &[SignalKey]) {
        for key in keys {
            if let Ok(at) = self.kept.binary_search_by(|k| k.shown.key.cmp(key))
                && self.kept.remove(at).released
            {
                self.withdrawing.push(*key);
            }
        }
    }

    /// Forget everything (another world).
    pub fn clear(&mut self) {
        self.kept.clear();
        self.due.clear();
        self.withdrawn.clear();
        self.withdrawing.clear();
    }

    /// A frame: every signal whose moment has come by `clock` (the fractional tick the clock it
    /// is shown on is drawn at, [`crate::Frame::signal_tick`]) and had not, due now.
    pub fn release(&mut self, clock: impl Fn(&Shown) -> f64) {
        let due: Vec<SignalKey> = self.waiting().filter(|s| s.key.tick as f64 <= clock(s)).map(|s| s.key).collect();
        self.release_keys(&due);
    }

    /// The signals kept whose moment has not come yet, in tick order.
    pub fn waiting(&self) -> impl Iterator<Item = &Shown> {
        self.kept.iter().filter(|k| !k.released).map(|k| &k.shown)
    }

    /// A frame: the signals of `keys` (of those [`History::waiting`]) due now, the rest not.
    pub fn release_keys(&mut self, keys: &[SignalKey]) {
        self.due.clear();
        self.withdrawn = std::mem::take(&mut self.withdrawing);
        for kept in self.kept.iter_mut().filter(|k| !k.released && keys.contains(&k.shown.key)) {
            kept.released = true;
            self.due.push(kept.shown.clone());
        }
    }

    /// The signals due this frame ([`History::release`]), in tick order.
    pub fn due(&self) -> &[Shown] {
        &self.due
    }

    /// Those due this frame of kind `T`.
    pub fn due_of<'a, T: Signal>(&'a self, schema: &'a Schema) -> impl Iterator<Item = (&'a Shown, T)> + 'a {
        self.due.iter().filter_map(|s| s.get::<T>(schema).map(|v| (s, v)))
    }

    /// The signals due before and withdrawn by the server since the last frame.
    pub fn withdrawn(&self) -> &[SignalKey] {
        &self.withdrawn
    }

    /// Every signal kept of kind `T`, whether or not its moment has come (a layer that draws what
    /// is about to happen, or ages it itself), in tick order.
    pub fn all<'a, T: Signal>(&'a self, schema: &'a Schema) -> impl Iterator<Item = (&'a Shown, T)> + 'a {
        self.kept.iter().filter_map(|k| k.shown.get::<T>(schema).map(|v| (&k.shown, v)))
    }

    /// Every signal kept whose moment has come, in tick order.
    pub fn shown(&self) -> impl Iterator<Item = &Shown> {
        self.kept.iter().filter(|k| k.released).map(|k| &k.shown)
    }

    /// Those of kind `T`, with their values.
    pub fn of<'a, T: Signal>(&'a self, schema: &'a Schema) -> impl Iterator<Item = (&'a Shown, T)> + 'a {
        self.shown().filter_map(|s| s.get::<T>(schema).map(|v| (s, v)))
    }

    /// Those of kind `T` about `party`.
    pub fn about<'a, T: Signal>(
        &'a self,
        schema: &'a Schema,
        party: EntityId,
    ) -> impl Iterator<Item = (&'a Shown, T)> + 'a {
        self.of::<T>(schema).filter(move |(s, _)| s.about(party))
    }

    /// The last signal of kind `T` whose subject is `party` ([`Shown::of_subject`]: a blow it took,
    /// not one it dealt) emitted by fractional tick `as_of`: the newest by tick at or before it,
    /// whether or not its own moment has come.
    pub fn last<T: Signal>(&self, schema: &Schema, party: EntityId, as_of: f64) -> Option<(&Shown, T)> {
        let kind = schema.signal_index::<T>() as u16;
        self.kept
            .iter()
            .rev()
            .skip_while(|k| k.shown.key.tick as f64 > as_of)
            .find(|k| k.shown.key.kind == kind && k.shown.of_subject(party))
            .map(|k| (&k.shown, integra_kernel::bytemuck::pod_read_unaligned(&k.shown.bytes)))
    }

    /// The last signal of kind `T` whose subject is `party` whose moment has come on its own clock:
    /// the newest by tick.
    pub fn last_shown<T: Signal>(&self, schema: &Schema, party: EntityId) -> Option<(&Shown, T)> {
        let kind = schema.signal_index::<T>() as u16;
        self.kept
            .iter()
            .rev()
            .find(|k| k.released && k.shown.key.kind == kind && k.shown.of_subject(party))
            .map(|k| (&k.shown, integra_kernel::bytemuck::pod_read_unaligned(&k.shown.bytes)))
    }
}
