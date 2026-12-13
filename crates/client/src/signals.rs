//! What a client shows of the signals (`integra_kernel::signal`): each once, its own at once, and
//! its own taken back when the server says it never happened.
//!
//! A signal is shown from one of two places:
//!
//! - **Predicted**: emitted by a tick the client stepped itself (a local tick, or a pending
//!   command replayed on a state) and the player's own (`Game::owns_signal`: by default about
//!   something in its `Game::prediction_scope`, either of its
//!   [`parties`](integra_kernel::Signal::parties) in it; a game with no scope owns every signal).
//!   Shown as soon as it is stepped, as the player's own movement is.
//! - **Confirmed**: carried by a server state ([`StateMsg::signals`](integra_protocol::StateMsg)).
//!   Everything that is not the player's own is shown from there, never from the prediction
//!   (others are drawn from the confirmed past, and a guess about them could be wrong).
//!
//! **De-duplication** is by [`SignalKey`]: the tick a signal was emitted in, its kind, its
//! parties and its place among the signals of its kind about the same parties that tick, which
//! the same rules make the same wherever the same tick is stepped. Every own signal shown has its
//! key kept; one stepped or carried again with a key already kept (a replay of a tick already
//! predicted, the server confirming what was predicted) is not shown again. A confirmed own
//! signal whose key was never kept (the prediction missed it, or there was none yet) is shown
//! when it arrives.
//!
//! **Withdrawal** (Overwatch's rule for predicted cues): a state carries the signals of every
//! tick since the state before (a server coalescing states sends theirs with the next), so once
//! a state of tick `T` has come, every own signal predicted for a tick before `T` that no state
//! carried never happened on the server (a blow the prediction landed and the server did not, a
//! jump a late command never made). It is **withdrawn** ([`Feed::take_withdrawn`]): what showed
//! it and is still showing (a looping sound, a lingering effect) lets it go. What already played
//! out stays played; the confirmed signal that happened instead, if any, is shown as it arrives.
//! Private signals (`Signal::PRIVATE`) never leave the server, so they are never shown from the
//! prediction either. Keys are forgotten once their tick is far enough behind the confirmed state
//! that neither a replay nor a state can carry it again.

use std::collections::BTreeSet;

use integra_kernel::{Schema, Signal, SignalKey, SignalRef, Signals};

/// One signal to show ([`Feed::take`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub key: SignalKey,
    pub bytes: Vec<u8>,
    /// Whether it came from the client's own prediction (else from a server state).
    pub predicted: bool,
    /// Whether it is the player's own (`Game::owns_signal`): shown on the predicted present's
    /// clock rather than the timeline's (`crate::present`).
    pub own: bool,
}

impl Shown {
    /// The tick it was emitted in.
    pub fn tick(&self) -> u64 {
        self.key.tick
    }

    /// Whether it is of kind `T` in `schema`.
    pub fn is<T: Signal>(&self, schema: &Schema) -> bool {
        self.key.kind as usize == schema.signal_index::<T>()
    }

    /// Its value, if it is of kind `T` in `schema`.
    pub fn get<T: Signal>(&self, schema: &Schema) -> Option<T> {
        self.is::<T>(schema).then(|| integra_kernel::bytemuck::pod_read_unaligned(&self.bytes))
    }

    /// Whether `entity` is one of its parties.
    pub fn about(&self, entity: integra_kernel::EntityId) -> bool {
        entity != integra_kernel::EntityId::NONE && self.key.parties.contains(&entity)
    }

    /// Whether `entity` is its subject: its first party, what it is about (a blow's is whom it
    /// struck, `integra_kernel::Signal::parties`), as the clock it is shown on is that party's
    /// (`crate::Frame::signal_clock`).
    pub fn of_subject(&self, entity: integra_kernel::EntityId) -> bool {
        entity != integra_kernel::EntityId::NONE && self.key.parties[0] == entity
    }
}

/// Which signals are the player's own (`Game::owns_signal`).
pub(crate) type Own<'a> = &'a dyn Fn(&SignalRef<'_>) -> bool;

/// The signals to show, each once (see the [module docs](self)).
#[derive(Default)]
pub struct Feed {
    /// Keys of the own signals shown.
    shown: BTreeSet<SignalKey>,
    /// Keys of the own signals shown from the prediction that no state has carried yet.
    unconfirmed: BTreeSet<SignalKey>,
    out: Vec<Shown>,
    withdrawn: Vec<SignalKey>,
}

impl Feed {
    /// What a tick the client stepped emitted: its own, unless already shown (or private).
    pub(crate) fn predicted(&mut self, schema: &Schema, signals: &Signals, own: Own<'_>) {
        for s in signals.iter() {
            if !schema.signals()[s.key.kind as usize].private && own(&s) && self.shown.insert(s.key) {
                self.unconfirmed.insert(s.key);
                self.out.push(Shown { key: s.key, bytes: s.bytes.to_vec(), predicted: true, own: true });
            }
        }
    }

    /// What a server state carried: everything not the player's own, and its own unless already
    /// shown (and so confirmed).
    pub(crate) fn confirmed(&mut self, batches: &[Signals], own: Own<'_>) {
        for s in batches.iter().flat_map(|b| b.iter()) {
            let own = own(&s);
            self.unconfirmed.remove(&s.key);
            if !own || self.shown.insert(s.key) {
                self.out.push(Shown { key: s.key, bytes: s.bytes.to_vec(), predicted: false, own });
            }
        }
    }

    /// A state of tick `through` came, having carried every signal of the ticks before it: what
    /// was predicted for one of those and not carried is withdrawn.
    pub(crate) fn settle(&mut self, through: u64) {
        while self.unconfirmed.first().is_some_and(|k| k.tick < through) {
            let key = self.unconfirmed.pop_first().expect("checked");
            self.withdrawn.push(key);
        }
    }

    /// Forget the keys of ticks before `tick`: nothing can carry them again.
    pub(crate) fn forget_before(&mut self, tick: u64) {
        while self.shown.first().is_some_and(|k| k.tick < tick) {
            self.shown.pop_first();
        }
    }

    /// The signals to show since the last call, in the order they came.
    pub fn take(&mut self) -> Vec<Shown> {
        std::mem::take(&mut self.out)
    }

    /// The own signals withdrawn since the last call ([module docs](self)), in the order their
    /// ticks were confirmed.
    pub fn take_withdrawn(&mut self) -> Vec<SignalKey> {
        std::mem::take(&mut self.withdrawn)
    }
}
