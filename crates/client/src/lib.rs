//! # integra-client
//!
//! Client-side prediction for any integra [`Game`], with no I/O and no clock, so the same code
//! runs in the browser (compiled to WASM), in native load-test bots and in tests.
//!
//! The client keeps two partitions:
//!
//! - **confirmed**: the latest authoritative snapshot from the server;
//! - **predicted**: confirmed plus every local command the server has not applied yet.
//!
//! Each local tick appends a command, steps `predicted` once and keeps what `predicted` became
//! (its snapshot, as `Sections`) with the command. Each server state replaces `confirmed` and acknowledges
//! the commands it applied. Because the client runs the very same deterministic simulation as the
//! server, the player's own movement is predicted exactly; only other actors (extrapolated with
//! their last known command) can be wrong, and those errors are corrected by the next state.
//!
//! **Replay only on a misprediction.** A state is compared with what the prediction had for its
//! tick: the bytes kept with the command it acknowledges. Both are the same encoding of a world
//! (the canonical snapshot; the server's is of the client's view, `Game::view`, and the client
//! predicts from views and never sees anything else), so equal bytes mean the state *is* the
//! prediction's world at that tick, and replaying the still-pending commands on it would only
//! compute `predicted` again, bit for bit: `predicted` stands as it is
//! ([`Reconciled::Confirmed`]). When the bytes differ only in rows of entities the client does
//! not predict for itself (`Game::extrapolated`: other actors it only guesses at and draws from
//! the states), the tick, the id counter and the list of entities being the same, those entities'
//! rows are taken from the state into `predicted` as they are (`World::adopt`) and nothing is
//! replayed ([`Reconciled::Adopted`]): what the client predicts is what it had, and a replay
//! would only move what it does not draw from its prediction. What was taken is a few ticks
//! behind the prediction's present, so after every local tick the predictor asks again, and
//! rebuilds the prediction from `confirmed` the moment something it took is no longer
//! `extrapolated` (it came within reach of what the client predicts). Anything else is
//! replayed: the bytes differ where the client predicts (its own player; another actor reached
//! what it predicts; the view showed or hid something; an operator's op), the server repeated a
//! command because one of ours was late (the state's tick is not the one the acknowledged
//! command was predicted at), or there is nothing to compare with (the state acknowledges no
//! new command). Then `predicted`
//! is rebuilt from the state by re-applying the pending commands on a copy of `confirmed`,
//! keeping each one's bytes anew ([`Reconciled::Replaced`]). Bytes are compared, not hashes: a
//! state arrives as bytes and the prediction's are kept (below), so a hash would be work on top
//! of them, and equal bytes cannot be a collision.
//!
//! **What it costs follows what changed.** Every column of a world carries a stamp that any
//! change to it replaces, and a copy keeps (`World::column_stamp`). A predicted tick's snapshot
//! is kept as `Sections` (`World::sections`): one piece per column, shared with the tick before
//! for every column whose stamp is the same, so only the columns the tick changed are encoded. A
//! state is restored into `confirmed` in place (`World::restore`): the columns that hold what the
//! state does already are not touched and keep their stamps, the others are loaded. The hit check
//! then asks `confirmed` where it differs from the kept sections (`World::differences`, one pass
//! that says whether and where; lite prediction asks only whether first, `World::holds`), which
//! skips every piece made from a column with the stamp `confirmed`'s has: the prediction was
//! copied from an earlier `confirmed` and neither changed it since. Equal pieces are still equal
//! bytes, so a hit still means the whole state is the prediction's world. `confirmed` is restored
//! from every state, a hit too: callers read it, and restoring in place costs what changed. A
//! replay copies `confirmed` into the storage of the prediction the last one replaced
//! (`Clone::clone_from` of a world): the columns whose stamp is `confirmed`'s already are not
//! touched, the others are copied with their rows' layout, so the joins the rules cached over
//! rows that did not change hold, and a replay costs what the prediction changed since and the
//! rules it re-runs, not a world made anew.
//!
//! The server sends a state at most every tick (`--state-hz`, 60 a second at a 60 Hz tick by
//! default), and fewer to a client that asks for fewer or whose link is strained (`ServerMsg::Rate`):
//! the prediction steps every local tick whatever comes, and each state acknowledges the commands
//! since the last (and replays the rest only if it was mispredicted). Nothing here assumes one state per tick: a
//! state's margin (`buffered_ms`) is the worst over the ticks since the one before, and the
//! [`Timeline`] measures how far apart states come.
//!
//! The prediction never runs more than [`Predictor::max_ahead`] ticks past the confirmed state:
//! when the link stalls the client holds until a state comes, so a stall costs a pause, not a
//! jump. The limit follows the link: the measured round trip and its jitter, a TCP
//! retransmission's worth on top, and two of the server's state intervals, between
//! [`AHEAD_FLOOR`] and [`AHEAD_CEILING`], so a far player keeps predicting through ordinary
//! jitter and a lost packet. How fast the local ticks run, so that commands reach the server just
//! in time, is the [`pace`] module's (a bot behind a simulated link steers by the same).
//!
//! **Lite prediction** ([`Prediction::Lite`], for weak devices): a state is compared only on
//! what is the player's own (`Game::prediction_scope`: its body, what it threw or holds), and a
//! prediction right there stands even if something else in the world differs; the rest of the
//! predicted world is brought up to date by a replay at most every [`LITE_REFRESH_SECONDS`]. A
//! replay is the same in both modes, so what is in scope is predicted exactly either way.
//!
//! **The order a state is judged in**, cheapest first, the first that holds deciding: every byte
//! the same ([`Reconciled::Confirmed`]); in lite prediction, the player's own scope the same and
//! the rest not due a refresh (`Confirmed` too, nothing compared beyond the scope); the bytes
//! differing only in what the client extrapolates (taken in, [`Reconciled::Adopted`], in either
//! mode, which brings the rest up to date as a refresh would); else a replay
//! ([`Reconciled::Replaced`]).
//!
//! **A replay has a budget** ([`Predictor::set_replay_budget`]): one that would take longer
//! (by the clock, as it goes) replays what fits and drops the
//! rest of the pending commands from the prediction (they are on their way to the server, and a
//! later state acknowledges them), rather than stall the frame and start a spiral of late frames,
//! late commands and more replays. [`Predictor::replay_cost`] says what replays cost. The
//! rebuild a local tick makes when something taken from a state becomes engaged is the same
//! replay, with the same budget.
//!
//! **Defaults** ([`Settings::default`]): [`Prediction::Full`] and no replay budget. Both lite
//! prediction and a budget trade exactness on screen (others' state refreshed less often, the
//! player snapped back when a replay is cut) for CPU, so they engage only when a driver asks
//! (the browser's page shell, its auto-quality).
//!
//! **Signals** (`integra_kernel::signal`: what a tick emitted for whoever shows it) are no state,
//! so they are never compared: a prediction right on the world and wrong on a signal stands. What
//! the player's own predicted ticks emit is shown at once, the rest from the server's states, each
//! signal once ([`Predictor::take_signals`], [`signals`] says how); an own one the server never
//! emitted is withdrawn once a state shows it did not ([`Predictor::take_withdrawn`]).
//!
//! **Presentation** is the same for every game, and kept here once:
//!
//! - [`ClientSession`] ([`session`]) runs a stay in one world whole: the fixed-step loop, the
//!   prediction and the timeline, the smoothing of the player's own bodies, every state buffered
//!   and a frame's newest reconciled, corrections classified, on-screen jumps counted;
//! - [`Frame`] ([`present`]) draws every entity on its clock (the predicted present or the
//!   timeline: a property of the entity, which the game's [`Present`] says), with the age of what
//!   happened as it is drawn;
//! - [`History`] ([`history`]) keeps what was shown happening, due once on the clock it is shown
//!   on, and answers "the last signal of a kind about this entity as of the tick it is drawn at";
//! - [`Moments`] ([`moments`]) plays the moments the world keeps the ticks of (a phase begun, a
//!   time scheduled), each once as its clock reaches it, none from before it was seen: no frame
//!   compared with the last to find what changed;
//! - [`EntityMap`] ([`entities`]) keeps presentation's state per entity, forgetting what is gone
//!   and every world but the one drawn by itself.
//!
//! **Asks made once** (`integra_kernel::ask`) go with the commands: [`Predictor::ask`] makes one,
//! and [`Asks`] ([`asks`]) sends it until the server took it and keeps what became of it. A button
//! pressed by the program itself rides the next commands ([`Riding`], [`riding`]).
//!
//! Content nodes (`integra_kernel::content`) arrive before the states that name them and are
//! kept by the protocol's decoder; [`Predictor::collect_content`] drops, about once a second,
//! those no world the client keeps names any more.

pub mod asks;
pub mod entities;
pub mod history;
pub mod moments;
pub mod pace;
pub mod present;
pub mod riding;
pub mod session;
pub mod signals;
#[cfg(test)]
mod tests;
mod view;

use std::collections::VecDeque;
use std::sync::Arc;

use integra_kernel::content::{self, ContentHash};
use integra_kernel::{
    ActorId, Ask, Asked, Differences, EntityId, Game, Partition, Schedule, Sections, Sent, Signals, SnapshotError, Subset,
    TickInput, World,
};
use integra_protocol::{ClientMsg, StateMsg};
pub use asks::{Answer, Asks, Outcome};
pub use pace::{AHEAD_CEILING, AHEAD_FLOOR, Pace};
pub use entities::{EntityMap, PerWorld, Presence};
pub use history::History;
pub use moments::Moments;
pub use present::{Clock, Frame, Present};
pub use riding::{Riding, Serial};
pub use session::{Cause, ClientSession, Correction, Jump, Reconciliation};
pub use signals::{Feed, Shown};
pub use view::{Sample, Smoother, Steps, TELEPORT_DISTANCE, Timeline, jitter_buffer};

/// In lite prediction, the longest the world outside the player's own scope may go without a
/// replay bringing it up to date, in seconds.
pub const LITE_REFRESH_SECONDS: f64 = 0.5;
/// How much a new replay's cost per tick counts in the running estimate.
const COST_GAIN: f64 = 0.2;
/// How often [`Predictor::collect_content`] collects, in seconds.
const COLLECT_EVERY: f64 = 1.0;

/// A local command the server has not applied yet.
struct Pending<C> {
    seq: u32,
    command: C,
    /// What was asked with it.
    asks: Vec<Asked>,
    /// The predicted world right after this command, as its snapshot's sections: what the state
    /// acknowledging it holds if the prediction was right.
    after: Sections,
    /// In lite prediction, what of it is the player's own ([`Game::prediction_scope`]).
    scope: Option<Subset>,
}

/// How a state is compared with the prediction ([`Predictor::set_prediction`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Prediction {
    /// Every byte of the world: anything that differs is replayed.
    #[default]
    Full,
    /// What is the player's own (`Game::prediction_scope`); the rest is replayed at most every
    /// [`LITE_REFRESH_SECONDS`]. For devices a replay per misprediction is too dear for.
    Lite,
}

/// What replays cost, as measured with the clock [`Predictor::set_replay_budget`] gave.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReplayCost {
    /// Replays measured.
    pub replays: u64,
    /// The last one, in seconds.
    pub last: f64,
    /// A running estimate of one replayed tick, in seconds.
    pub per_tick: f64,
    /// Replays that would have taken longer than the budget, and were cut short.
    pub cut: u64,
}

/// How the predictor is set up beyond its world: what a move carries over to the next one
/// ([`Predictor::settings`], [`Predictor::with_settings`]).
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub prediction: Prediction,
    /// The longest a replay may take, in seconds, and the clock it is measured with.
    pub budget: Option<f64>,
    pub clock: Option<fn() -> f64>,
    /// The round trip's estimate and deviation, in ms ([`pace::observe_rtt`]).
    pub rtt: Option<(f64, f64)>,
    /// Ticks between the server's states.
    pub interval: u32,
    pub cost: ReplayCost,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { prediction: Prediction::Full, budget: None, clock: None, rtt: None, interval: 1, cost: ReplayCost::default() }
    }
}

/// What an authoritative state did to the prediction ([`Predictor::on_state`]).
pub enum Reconciled {
    /// The first state: there was no prediction yet.
    Started,
    /// The state is what the prediction had for its tick: the prediction stands as it was,
    /// nothing was replayed and nothing moved (no correction to measure or smooth).
    Confirmed,
    /// The state is what the prediction had for its tick but for the rows of `others`, entities
    /// the client does not predict (`Game::extrapolated`: other actors, drawn from the states):
    /// their rows were taken from the state as they are, nothing was replayed, and nothing the
    /// client predicts moved.
    Adopted { others: Vec<EntityId> },
    /// The state was not what the prediction had (or there was nothing to compare it with): the
    /// prediction was rebuilt from it, `miss` says why. The one it replaced is
    /// [`Predictor::replaced`] until the next replay.
    Replaced { miss: Miss },
}

/// Why a state was replayed ([`Reconciled::Replaced`]).
pub enum Miss {
    /// It acknowledges no command still pending: there was nothing to compare it with.
    Unacknowledged,
    /// What the prediction had for the state's tick (`then`), which the state is not, and
    /// where (the confirmed world's `World::differences` of it: the tick, when the server
    /// repeated a command of ours that came late; the entities and columns another actor, a
    /// view or an op changed, something the client predicts among them).
    Differs { then: Sections, differences: Differences },
}

pub struct Predictor<G: Game> {
    actor: ActorId,
    /// Sent with every input: which of the client's successive actors the commands are for.
    epoch: u8,
    confirmed: Option<Partition<G>>,
    predicted: Option<Partition<G>>,
    /// The prediction the last replay replaced ([`Predictor::replaced`]): the storage the next
    /// one copies `confirmed` into.
    replaced: Option<Partition<G>>,
    pending: VecDeque<Pending<G::Command>>,
    /// How many ticks reconciliation has replayed (re-run pending commands), in all.
    replayed: u64,
    /// The entities whose rows were taken from a state since the prediction was last rebuilt
    /// ([`Reconciled::Adopted`]), ascending: the prediction has them a few ticks behind its
    /// present, so the moment one is no longer `Game::extrapolated` the prediction is rebuilt.
    taken: Vec<EntityId>,
    next_seq: u32,
    acked: u32,
    /// How the recent applied commands fared on the server, as each state reports it: what the
    /// local ticks are paced by.
    pace: Pace,
    /// When content was last collected (seconds, the caller's clock).
    collected: Option<f64>,
    /// What steps the worlds instead of the game's schedule ([`Predictor::with_schedule`]).
    schedule: Option<Arc<Schedule<G::Command>>>,
    settings: Settings,
    /// The confirmed tick the last replay started from: in lite prediction, how stale the
    /// world outside the player's scope may be.
    replayed_at: u64,
    /// The signals to show ([`signals`]).
    feed: Feed,
    asks: Asks,
}

impl<G: Game> Predictor<G> {
    /// A client just welcomed as `actor` (epoch 0).
    pub fn new(actor: ActorId) -> Self {
        Predictor::moved(actor, 0)
    }

    /// A client the server has just moved (`ServerMsg::Moved`): it is `actor` now, in a world
    /// whose entities have nothing to do with the last one's, so prediction starts over, and its
    /// inputs carry `epoch` so the server can tell them from ones meant for the actor it was.
    pub fn moved(actor: ActorId, epoch: u8) -> Self {
        Predictor {
            actor,
            epoch,
            confirmed: None,
            predicted: None,
            replaced: None,
            pending: VecDeque::new(),
            replayed: 0,
            taken: Vec::new(),
            next_seq: 1,
            acked: 0,
            pace: Pace::default(),
            collected: None,
            schedule: None,
            settings: Settings::default(),
            replayed_at: 0,
            feed: Feed::default(),
            asks: Asks::default(),
        }
    }

    /// Ask `ask` of the rules, once ([`asks`]): it goes with the next local tick's command. Returns
    /// its number, as [`Answer::serial`] says it.
    pub fn ask<T: Ask>(&mut self, ask: &T) -> u32 {
        self.asks.ask(ask)
    }

    /// What was asked, and what became of it.
    pub fn asks(&self) -> &Asks {
        &self.asks
    }

    pub fn asks_mut(&mut self) -> &mut Asks {
        &mut self.asks
    }

    /// Predict with `schedule` instead of the game's (`Partition::with_schedule`): for an
    /// experiment whose server leaves the same systems out.
    pub fn with_schedule(mut self, schedule: Arc<Schedule<G::Command>>) -> Self {
        self.schedule = Some(schedule);
        self
    }

    /// This predictor with `settings` (another's: a move starts a new predictor, and the link,
    /// the mode and what replays cost are the same as before it).
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Compare states with the prediction this way from now on.
    pub fn set_prediction(&mut self, prediction: Prediction) {
        self.settings.prediction = prediction;
    }

    pub fn prediction(&self) -> Prediction {
        self.settings.prediction
    }

    /// Give replays a budget of `seconds` (none: unlimited), measured with `clock` (seconds, any
    /// origin): [`Predictor::replay_cost`] measures with it either way.
    pub fn set_replay_budget(&mut self, seconds: Option<f64>, clock: fn() -> f64) {
        self.settings.budget = seconds;
        self.settings.clock = Some(clock);
    }

    /// What replays have cost (all zero without a clock).
    pub fn replay_cost(&self) -> ReplayCost {
        self.settings.cost
    }

    /// A round trip to the server was measured: `rtt_ms`.
    pub fn observe_rtt(&mut self, rtt_ms: f64) {
        self.settings.rtt = Some(pace::observe_rtt(self.settings.rtt, rtt_ms));
    }

    /// The round trip's estimate, in ms, once one was measured.
    pub fn rtt_ms(&self) -> Option<f64> {
        self.settings.rtt.map(|(mean, _)| mean)
    }

    /// The server sends a state every `ticks` from now on (`ServerMsg::Rate`).
    pub fn set_state_interval(&mut self, ticks: u32) {
        self.settings.interval = ticks.max(1);
    }

    pub fn state_interval(&self) -> u32 {
        self.settings.interval
    }

    /// The furthest the prediction runs ahead of what the server has confirmed, in local ticks:
    /// [`pace::max_ahead`] of the link as measured.
    pub fn max_ahead(&self) -> usize {
        pace::max_ahead(self.settings.rtt, G::TICK_HZ, self.settings.interval)
    }

    /// Commands sent that the server has not applied yet (some may have been dropped from the
    /// prediction by a replay cut short: they are still on their way).
    pub fn in_flight(&self) -> usize {
        self.next_seq.saturating_sub(1).saturating_sub(self.acked) as usize
    }

    pub fn actor(&self) -> ActorId {
        self.actor
    }

    pub fn epoch(&self) -> u8 {
        self.epoch
    }

    /// The world the player should see: the server's state plus local commands in flight.
    pub fn predicted(&self) -> Option<&Partition<G>> {
        self.predicted.as_ref()
    }

    /// The latest authoritative world.
    pub fn confirmed(&self) -> Option<&Partition<G>> {
        self.confirmed.as_ref()
    }

    /// The prediction the last replay replaced ([`Reconciled::Replaced`], or a rebuild a local
    /// tick made), as it was: what callers measure and smooth a correction by.
    pub fn replaced(&self) -> Option<&Partition<G>> {
        self.replaced.as_ref()
    }

    /// Local commands the server has not applied yet.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn acked(&self) -> u32 {
        self.acked
    }

    /// How many ticks reconciliation has replayed in all: pending commands re-run on a state
    /// that was not what the prediction had. A confirmed prediction replays none.
    pub fn replayed(&self) -> u64 {
        self.replayed
    }

    /// Apply an authoritative state: replace `confirmed`, and keep `predicted` if the state is
    /// what it had for the state's tick, else rebuild it (see the crate docs). Says which (and
    /// keeps the prediction a replay replaced, [`Predictor::replaced`]), so callers can measure
    /// and smooth corrections however suits their game.
    pub fn on_state(&mut self, state: &StateMsg) -> Result<Reconciled, SnapshotError> {
        let confirmed = match self.confirmed.take() {
            Some(mut reuse) => match reuse.restore(&state.snapshot) {
                Ok(()) => reuse,
                Err(e) => {
                    self.confirmed = Some(reuse);
                    return Err(e);
                }
            },
            None => {
                let confirmed = Partition::from_snapshot(&state.snapshot)?;
                match &self.schedule {
                    Some(schedule) => confirmed.with_schedule(schedule.clone()),
                    None => confirmed,
                }
            }
        };
        let said = match Signals::decode(confirmed.world().schema(), &state.signals) {
            Ok(said) => said,
            Err(e) => {
                self.confirmed = Some(confirmed);
                return Err(SnapshotError::Corrupt(e.to_string()));
            }
        };
        // What the prediction had for the state's tick: the world after the command it
        // acknowledges, if that one was still pending (a state acknowledging nothing new has
        // nothing to compare with).
        let mut predicted_then = None;
        while self.pending.front().is_some_and(|p| p.seq <= state.ack) {
            let acked = self.pending.pop_front().expect("checked");
            predicted_then = (acked.seq == state.ack).then_some(acked);
        }
        let margin = (state.ack > 0).then_some(state.buffered_ms);
        self.pace.report(margin, state.queued, G::TICK_HZ, self.settings.interval);
        self.acked = state.ack;
        self.asks.said(confirmed.world(), &said);
        self.asks.taken(state.asked, state.ack);
        // What the state says happened: shown unless it is the player's own and was shown.
        if !said.is_empty() {
            Self::with_own(self.actor, confirmed.world(), |own| self.feed.confirmed(&said, own));
        }
        // What was predicted before this state and not said by it or the states before never happened.
        self.feed.settle(confirmed.tick());
        self.feed.forget_before(confirmed.tick().saturating_sub(2 * AHEAD_CEILING as u64));

        // `confirmed` was just restored from the state: holding the prediction's sections is
        // having the state's bytes. In full prediction one pass says whether and where it
        // differs; lite prediction asks only whether first (it stops at the first difference),
        // and where only if the player's own scope differs too.
        let miss = match predicted_then {
            Some(then) if self.predicted.is_some() => {
                let differences = match self.settings.prediction {
                    Prediction::Full => Some(confirmed.world().differences(&then.after)),
                    Prediction::Lite => None,
                };
                let hit = match &differences {
                    Some(differences) => differences.is_empty(),
                    None => confirmed.world().holds(&then.after),
                };
                if hit {
                    // The whole world is as predicted: nothing outside the scope is stale either.
                    self.replayed_at = confirmed.tick();
                    self.confirmed = Some(confirmed);
                    return Ok(Reconciled::Confirmed);
                }
                // Lite: right on what is the player's own, and the rest not too stale yet.
                let stale_for = confirmed.tick().saturating_sub(self.replayed_at) as f64;
                let fresh = stale_for < LITE_REFRESH_SECONDS * G::TICK_HZ as f64;
                if fresh
                    && let Some(scope) = &then.scope
                    && *scope == Self::scope_of(self.actor, confirmed.world()).expect("a scope was kept")
                {
                    self.confirmed = Some(confirmed);
                    return Ok(Reconciled::Confirmed);
                }
                // Either mode: wrong only on what the client extrapolates, taken from the state.
                let differences = differences.unwrap_or_else(|| confirmed.world().differences(&then.after));
                let predicted = self.predicted.as_mut().expect("checked");
                if let Some(others) =
                    Self::only_extrapolated(self.actor, &differences, confirmed.world(), predicted.world())
                {
                    predicted.world_mut().adopt(confirmed.world(), &others);
                    self.taken.extend(&others);
                    self.taken.sort_unstable();
                    self.taken.dedup();
                    // All but what was taken is as predicted, and that is the state's now.
                    self.replayed_at = confirmed.tick();
                    self.confirmed = Some(confirmed);
                    return Ok(Reconciled::Adopted { others });
                }
                Miss::Differs { then: then.after, differences }
            }
            Some(then) => {
                let differences = confirmed.world().differences(&then.after);
                Miss::Differs { then: then.after, differences }
            }
            None => Miss::Unacknowledged,
        };
        let first = self.predicted.is_none();
        self.replay(&confirmed);
        self.confirmed = Some(confirmed);
        Ok(if first { Reconciled::Started } else { Reconciled::Replaced { miss } })
    }

    /// Rebuild the prediction from `confirmed`: every pending command re-applied, each one's
    /// world kept anew, nothing taken from a state left in it; cut short (the rest dropped) when
    /// it would run over the budget. Rebuilt in the storage of the prediction the last replay
    /// replaced, the one it replaces kept for the next ([`Predictor::replaced`]).
    fn replay(&mut self, confirmed: &Partition<G>) {
        let mut predicted = match self.replaced.take() {
            Some(mut storage) => {
                storage.clone_from(confirmed);
                storage
            }
            None => confirmed.fork(),
        };
        self.replayed_at = confirmed.tick();
        self.taken.truncate(if integra_kernel::fault!("client.replay_keeps_taken") { usize::MAX } else { 0 });
        let clock = self.settings.clock;
        let started = clock.map(|now| now());
        // Judged by the clock as it goes: one slow replay (the thread descheduled, a page in the
        // background) must not make every later one look too dear to start.
        let fits = self.pending.len();
        let mut done = 0;
        while done < fits {
            let i = done;
            let input = Self::input_for(self.actor, predicted.world(), self.pending[i].command, &self.pending[i].asks);
            predicted.step(&input);
            self.asks.predicted(predicted.world(), &self.pending[i].asks);
            self.show_predicted(predicted.world());
            let before = if i == 0 { &self.pending[0].after } else { &self.pending[i - 1].after };
            self.pending[i].after = predicted.world().sections(Some(before));
            self.pending[i].scope = self.lite_scope(predicted.world());
            done += 1;
            if let (Some(budget), Some(now), Some(started)) = (self.settings.budget, clock, started)
                && now() - started > budget
            {
                break;
            }
        }
        self.replayed += done as u64;
        if done < self.pending.len() {
            self.pending.truncate(done);
            self.settings.cost.cut += 1;
        }
        if let (Some(now), Some(started)) = (clock, started) {
            let took = now() - started;
            let cost = &mut self.settings.cost;
            cost.replays += 1;
            cost.last = took;
            if done > 0 {
                let per_tick = took / done as f64;
                cost.per_tick =
                    if cost.per_tick == 0.0 { per_tick } else { cost.per_tick + COST_GAIN * (per_tick - cost.per_tick) };
            }
        }
        self.replaced = self.predicted.replace(predicted);
    }

    /// Hand `signals` of `world` to `show` with what says which are the player's own
    /// ([`signals`], `Game::owns_signal`).
    fn with_own(actor: ActorId, world: &World, show: impl FnOnce(signals::Own<'_>)) {
        let scope = G::prediction_scope(world, actor).map(|mut scope| {
            scope.sort();
            scope
        });
        show(&|s| G::owns_signal(world, actor, scope.as_deref(), s));
    }

    /// Show what the tick `world` was just stepped to emitted, of the player's own.
    fn show_predicted(&mut self, world: &World) {
        if !world.signals().is_empty() {
            Self::with_own(self.actor, world, |own| self.feed.predicted(world.schema(), world.signals(), own));
        }
    }

    /// What a state that is not applied carries (a newer one that arrived with it is applied
    /// instead): its signals are shown as [`on_state`](Predictor::on_state) would show them, so
    /// none is lost to a frame that brought several states. With no confirmed world yet there is
    /// no schema to read them by, and nothing is shown.
    pub fn skip_state(&mut self, state: &StateMsg) -> Result<(), SnapshotError> {
        let Some(confirmed) = self.confirmed.as_ref() else { return Ok(()) };
        let world = confirmed.world();
        let said = Signals::decode(world.schema(), &state.signals).map_err(|e| SnapshotError::Corrupt(e.to_string()))?;
        self.asks.said(world, &said);
        if !said.is_empty() {
            Self::with_own(self.actor, world, |own| self.feed.confirmed(&said, own));
        }
        Ok(())
    }

    /// The signals to show since the last call, each once: the player's own as soon as they
    /// are predicted, everything else as the server's states carry it ([`signals`]).
    pub fn take_signals(&mut self) -> Vec<Shown> {
        self.feed.take()
    }

    /// The player's own predicted signals the server's states have since said never happened, each
    /// once ([`signals`]: withdrawn, for what still shows them to let go).
    pub fn take_withdrawn(&mut self) -> Vec<integra_kernel::SignalKey> {
        self.feed.take_withdrawn()
    }

    /// What of `world` is `actor`'s own, as compared in lite prediction (`None`: the game's
    /// scope is the whole world).
    fn scope_of(actor: ActorId, world: &World) -> Option<Subset> {
        G::prediction_scope(world, actor).map(|entities| world.subset(&entities))
    }

    /// The scope to keep with a predicted tick: in lite prediction only.
    fn lite_scope(&self, world: &World) -> Option<Subset> {
        match self.settings.prediction {
            Prediction::Lite => Self::scope_of(self.actor, world),
            Prediction::Full => None,
        }
    }

    /// The content roots the confirmed and predicted worlds name (`Game::content`).
    pub fn content(&self) -> Vec<ContentHash> {
        let worlds = self.confirmed.iter().chain(&self.predicted);
        worlds.flat_map(|p| G::content(p.world())).collect()
    }

    /// About once a second (`now` in seconds), collect this process's content store
    /// (`content::collect`) with the roots of the confirmed and predicted worlds and those of
    /// `also` (the other worlds the caller keeps and may still restore or draw: a timeline's
    /// states). Nodes nobody has named for `content::RETAIN_EPOCHS` collections are dropped.
    /// True if it collected.
    pub fn collect_content(&mut self, now: f64, also: impl FnOnce() -> Vec<ContentHash>) -> bool {
        if self.collected.is_some_and(|at| now - at < COLLECT_EVERY && now >= at) {
            return false;
        }
        self.collected = Some(now);
        let mut roots = self.content();
        roots.extend(also());
        content::collect(&roots);
        true
    }

    /// Whether the link has stalled: [`Predictor::max_ahead`] commands are in flight with no server state
    /// acknowledging them. Local ticks are held until one does (callers keep any press for then).
    pub fn stalled(&self) -> bool {
        self.in_flight() >= self.max_ahead() + usize::from(integra_kernel::fault!("client.stall_one_command_late"))
    }

    /// Predict one local tick with `command`, and return the message that sends it. `None` until
    /// the first server state has arrived (there is nothing to predict from yet), and while the
    /// link is [`stalled`](Predictor::stalled): then nothing is predicted or sent. If the tick
    /// leaves an entity taken from a state ([`Reconciled::Adopted`]) no longer one the client
    /// only extrapolates, the prediction is rebuilt from the confirmed world (counted in
    /// [`replayed`](Predictor::replayed)).
    pub fn local_tick(&mut self, command: G::Command) -> Option<ClientMsg<G::Command>> {
        if self.stalled() {
            return None;
        }
        let predicted = self.predicted.as_mut()?;
        let seq = self.next_seq;
        self.next_seq += 1;
        let asks = self.asks.go(seq);
        let input = Self::input_for(self.actor, predicted.world(), command, &asks);
        predicted.step(&input);
        let world = predicted.world();
        self.asks.predicted(world, &asks);
        if !world.signals().is_empty() {
            Self::with_own(self.actor, world, |own| self.feed.predicted(world.schema(), world.signals(), own));
        }
        let after = predicted.world().sections(self.pending.back().map(|p| &p.after));
        let scope = match self.settings.prediction {
            Prediction::Lite => Self::scope_of(self.actor, predicted.world()),
            Prediction::Full => None,
        };
        self.pending.push_back(Pending { seq, command, asks: asks.clone(), after, scope });
        if !self.taken.is_empty()
            && let Some(confirmed) = self.confirmed.take()
        {
            // Something taken from a state is engaged with what the client predicts now (it came
            // near, the command named it): rebuild the prediction from the state, as a state
            // that differed in it would have been.
            let now = self.predicted.as_ref().expect("just stepped").world();
            let extrapolated = G::extrapolated(confirmed.world(), now, self.actor);
            if self.taken.iter().any(|e| extrapolated.binary_search(e).is_err()) {
                self.replay(&confirmed);
            }
            self.confirmed = Some(confirmed);
        }
        Some(ClientMsg::Input { epoch: self.epoch, seq, command: Sent { command, asks } })
    }

    /// The worst (smallest) margin by which recent commands beat the server's deadline, in ms;
    /// negative if one was late. `None` before the server has applied any.
    pub fn server_buffer_ms(&self) -> Option<f64> {
        self.pace.worst_ms()
    }

    /// How many states reported a server tick that found none of this client's commands waiting
    /// (each such tick repeats the last one, so the prediction of the player itself is off). With
    /// the server sending a state every few ticks, several late ticks between two states count
    /// once.
    pub fn late_ticks(&self) -> u32 {
        self.pace.late()
    }

    /// How much faster (> 1) or slower (< 1) than nominal the local tick should run, so that this
    /// client's commands reach the server just before they are needed ([`Pace::scale`]). `frame`
    /// is how often (seconds) the caller runs its local ticks: commands go out at those moments
    /// only.
    pub fn tick_rate_scale(&self, frame: f64) -> f64 {
        self.pace.scale(frame, G::TICK_HZ, self.settings.interval)
    }

    /// The entities `differences` (between a state and what the prediction had for its tick)
    /// lie in, if they are all ones this client does not predict (`Game::extrapolated`, in the
    /// state) and are alive in the prediction now: then the state is the prediction's world but
    /// for them. `None` if anything else differs: the tick (a late command), the id counter or the
    /// list of entities (a spawn, a view), or a row of anything the client predicts.
    fn only_extrapolated(
        actor: ActorId,
        differences: &Differences,
        state: &World,
        predicted: &World,
    ) -> Option<Vec<EntityId>> {
        if differences.tick || differences.sequence || !differences.entities.is_empty() {
            return None;
        }
        let extrapolated = G::extrapolated(state, predicted, actor);
        let mut others: Vec<EntityId> = differences.columns.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
        others.sort_unstable();
        others.dedup();
        others.iter().all(|e| extrapolated.binary_search(e).is_ok() && predicted.contains(*e)).then_some(others)
    }

    /// This tick's input as the client best knows it: its own command, and every other actor
    /// continuing what it last did (as far as `Game::extrapolate` says is safe to guess).
    fn input_for(actor: ActorId, world: &World, command: G::Command, asks: &[Asked]) -> TickInput<G::Command> {
        let mut input = TickInput::new(world.tick());
        for other in G::last_commands(world) {
            if other.actor != actor {
                input.set_command(other.actor, G::extrapolate(other.command));
            }
        }
        input.set_command(actor, command);
        for ask in asks {
            input.add_ask(actor, ask.clone());
        }
        input
    }
}
