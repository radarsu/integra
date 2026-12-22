//! What a client asked of the rules once ([`integra_kernel::ask`]): sent until the server took it,
//! predicted, and what became of it.
//!
//! [`Predictor::ask`](crate::Predictor::ask) numbers an ask and lets it wait for the next local
//! tick's command, which carries it ([`Sent`](integra_kernel::Sent); at most
//! [`MAX_ASKS`] a command, the rest waiting their turn). From there on the caller has nothing to do:
//!
//! - **It is predicted** with that command, by the rules the server runs, and again whenever the
//!   command is replayed.
//! - **It arrives.** A state says the last ask the server took (`StateMsg::asked`). One whose
//!   command the server passed over without it (lost past what commands are sent again, dropped at
//!   a full inbox) goes with the next command, in its order; the server takes only the number after
//!   the last it took, so none is carried out twice, before an earlier one or without it.
//! - **It is answered.** [`Asks::last`] is what became of the newest ask of a kind: at once what the
//!   prediction made of it, and once a state says it, what the server did ([`Answer::settled`]). So
//!   a panel shows why an order was refused, or that it is on its way, from here, and the world
//!   keeps no last refusal for it.
//!
//! A move to another place starts over ([`Predictor::moved`](crate::Predictor::moved)): what was
//! asked of the world left is nothing to the next.

use std::collections::{BTreeMap, VecDeque};

use integra_kernel::ask::{Answered, MAX_ASKS, kind};
use integra_kernel::{Ask, Asked, Signals, World};

/// What became of an ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<R> {
    /// Not known yet: it waits for its command.
    Unknown,
    Done,
    /// Refused, and why.
    Refused(R),
    /// It came to nothing: there was nobody to carry it out for (`Rules::askers`).
    Void,
}

/// What became of an ask, as far as the client knows ([`Asks::last`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer<R> {
    /// The ask's number ([`Predictor::ask`](crate::Predictor::ask) gave it).
    pub serial: u32,
    pub outcome: Outcome<R>,
    /// Whether the server said so: until then `outcome` is what the client's prediction made of it.
    pub settled: bool,
}

impl<R: Copy> Answer<R> {
    /// Why it was refused, if it was, once the server said so.
    pub fn refused(&self) -> Option<R> {
        match self.outcome {
            Outcome::Refused(why) if self.settled => Some(why),
            _ => None,
        }
    }
}

/// The newest ask of one kind.
struct Newest {
    serial: u32,
    /// Its answer, as last predicted or as a state said it.
    answer: Option<Answered>,
    /// Whether it was carried by a command yet.
    gone: bool,
    settled: bool,
}

/// What a client asked (see the [module docs](self)).
#[derive(Default)]
pub struct Asks {
    /// The number of the last ask made.
    last: u32,
    /// Those no command carried yet, or none that arrived, oldest first.
    waiting: VecDeque<Asked>,
    /// Those a command carried that no state said were taken: the command's number, and the ask.
    carried: VecDeque<(u32, Asked)>,
    /// The newest of each kind, by its number on the way.
    newest: BTreeMap<u32, Newest>,
}

impl Asks {
    /// What became of the newest ask of kind `T`; none before the first ([`Asks::forget`]).
    pub fn last<T: Ask>(&self) -> Option<Answer<T::Refused>> {
        let newest = self.newest.get(&kind::<T>())?;
        let outcome = match newest.answer.and_then(|a| a.of::<T>()) {
            Some(Ok(())) => Outcome::Done,
            Some(Err(why)) => Outcome::Refused(why),
            None if newest.gone => Outcome::Void,
            None => Outcome::Unknown,
        };
        Some(Answer { serial: newest.serial, outcome, settled: newest.settled })
    }

    /// Whether the newest ask of kind `T` is still on its way: no state said what became of it.
    pub fn pending<T: Ask>(&self) -> bool {
        self.newest.get(&kind::<T>()).is_some_and(|n| !n.settled)
    }

    /// Why the newest ask of kind `T` was refused, if it was, once the server said so.
    pub fn refused<T: Ask>(&self) -> Option<T::Refused> {
        self.last::<T>()?.refused()
    }

    /// What became of the newest ask of kind `T` is of no more use (the panel that asked is shut):
    /// [`Asks::last`] knows of none until the next. The ask itself goes on.
    pub fn forget<T: Ask>(&mut self) {
        self.newest.remove(&kind::<T>());
    }

    /// Those not said to be taken yet, whether a command carried them or not.
    pub fn unsettled(&self) -> usize {
        self.waiting.len() + self.carried.len()
    }

    pub(crate) fn ask<T: Ask>(&mut self, ask: &T) -> u32 {
        self.last += 1;
        self.waiting.push_back(Asked::new(self.last, ask));
        self.newest.insert(kind::<T>(), Newest { serial: self.last, answer: None, gone: false, settled: false });
        self.last
    }

    /// Those the command numbered `seq` carries.
    pub(crate) fn go(&mut self, seq: u32) -> Vec<Asked> {
        let asks: Vec<Asked> = self.waiting.drain(..self.waiting.len().min(MAX_ASKS)).collect();
        for ask in &asks {
            self.carried.push_back((seq, ask.clone()));
            if let Some(newest) = self.newest.get_mut(&ask.kind).filter(|n| n.serial == ask.serial) {
                newest.gone = true;
            }
        }
        asks
    }

    /// The tick `world` was just stepped to carried out `asks`, as the client predicts it.
    pub(crate) fn predicted(&mut self, world: &World, asks: &[Asked]) {
        for ask in asks {
            if let Some(newest) = self.newest.get_mut(&ask.kind).filter(|n| n.serial == ask.serial && !n.settled) {
                newest.answer = world.emitted::<Answered>().find(|a| a.kind == ask.kind && a.serial == ask.serial);
            }
        }
    }

    /// What a state said (its signals, of a world of `world`'s schema): the answers among them.
    pub(crate) fn said(&mut self, world: &World, batches: &[Signals]) {
        if world.schema().asks().is_empty() {
            return;
        }
        for answer in batches.iter().flat_map(|b| b.of::<Answered>(world.schema())) {
            if let Some(newest) = self.newest.get_mut(&answer.kind).filter(|n| n.serial == answer.serial) {
                (newest.answer, newest.settled) = (Some(answer), true);
            }
        }
    }

    /// A state came, its answers told ([`Asks::said`]): the server took the asks up to `taken` and
    /// applied the commands up to `acked`. One it took and said nothing of came to nothing; one
    /// whose command it applied without it goes with the next.
    pub(crate) fn taken(&mut self, taken: u32, acked: u32) {
        for newest in self.newest.values_mut().filter(|n| !n.settled && n.serial <= taken) {
            (newest.answer, newest.settled) = (None, true);
        }
        self.carried.retain(|(_, ask)| ask.serial > taken);
        while let Some(at) = self.carried.iter().rposition(|(seq, _)| *seq <= acked) {
            let (_, ask) = self.carried.remove(at).expect("found");
            self.waiting.insert(self.waiting.partition_point(|w| w.serial < ask.serial), ask);
        }
    }
}
