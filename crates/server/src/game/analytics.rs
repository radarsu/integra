//! What the simulation thread tells analytics (`integra_analytics`,
//! `games/shinobi-society/docs/tooling/analytics.md`): the facts the rules emitted in each step,
//! where the players are every [`WHERE_EVERY`] ticks, how each session ended, moves between
//! partitions, and how analytics itself is doing once a minute.
//!
//! Each is an event offered to the sink, which never waits: what this costs a tick is reading the
//! signals of the partitions that stepped and making an event of each fact, which is none on most
//! ticks. With analytics off (or its writer failed) none of it runs.

use super::*;

use integra_analytics::{Event, Props, Source};
use integra_kernel::{Fact, Signal};

/// How often where every player is goes to analytics, in seconds.
pub(crate) const WHERE_SECONDS: u64 = 5;
/// How often analytics hears how it is doing itself, in seconds.
const HEALTH_SECONDS: u64 = 60;

/// How a session ended, as analytics names it (`session_end`'s `reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The client went: the page closed, or the link between dropped.
    Closed,
    /// The client stopped answering.
    Idle,
    /// Its link could not keep up.
    SlowLink,
    Misbehaved,
    /// The account signed in again, here or elsewhere.
    Replaced,
    /// Its partition moved to another node or was let go.
    Moved,
    /// The game started over.
    Reset,
    /// It went on on another node (a move the rules made there).
    Redirect,
    /// Its states could not be made in time.
    TooSlow,
    /// The server stopped.
    Shutdown,
    /// Its state writer was gone.
    WriterClosed,
    /// Seated, but nobody waited for the answer any more.
    NeverSeated,
    /// Refused for anything else.
    Refused,
}

impl Ended {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Ended::Closed => "closed",
            Ended::Idle => "idle",
            Ended::SlowLink => "slow_link",
            Ended::Misbehaved => "misbehaved",
            Ended::Replaced => "replaced",
            Ended::Moved => "moved",
            Ended::Reset => "reset",
            Ended::Redirect => "redirect",
            Ended::TooSlow => "too_slow",
            Ended::Shutdown => "shutdown",
            Ended::WriterClosed => "writer_closed",
            Ended::NeverSeated => "never_seated",
            Ended::Refused => "refused",
        }
    }

    /// A session the server refused to go on with, as `kind`.
    pub(crate) fn refused(kind: Refusal) -> Ended {
        match kind {
            Refusal::SlowLink => Ended::SlowLink,
            Refusal::Misbehaved | Refusal::Oversize => Ended::Misbehaved,
            Refusal::Replaced => Ended::Replaced,
            _ => Ended::Refused,
        }
    }
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// The facts the rules emitted in the partitions that stepped this tick, each as the event
    /// of its kind (`Observed::facts`), the account playing its identity joined to it.
    pub(crate) fn facts(&mut self) {
        let kinds = G::facts();
        if kinds.is_empty() || !self.analytics.on() {
            return;
        }
        for key in self.hosted.keys() {
            let hosted = &self.hosted[key];
            if !hosted.stepped {
                continue;
            }
            let world = hosted.authority.partition().world();
            let schema = world.schema();
            if world.signals().is_empty() || schema.signal_index_of_name(Fact::NAME).is_none() {
                continue;
            }
            let mut partition: Option<Arc<str>> = None;
            for fact in world.signals().of::<Fact>(schema) {
                let Some(kind) = kinds.iter().find(|k| k.id == fact.kind) else { continue };
                let partition = partition.get_or_insert_with(|| Arc::from(hosted.name.as_str())).clone();
                let mut event = Event::new(Source::Rules, kind.name).character(fact.identity).partition(partition);
                event.account = self.accounts.get(&fact.identity).copied();
                event.props = Props::Named(kind.fields, fact.values);
                self.analytics.offer(event);
            }
        }
    }

    /// Every [`WHERE_SECONDS`]: where each player is, in each partition anyone plays in
    /// (`Observed::whereabouts`). Then once a minute, how analytics is doing.
    pub(crate) fn whereabouts(&mut self, ticks: u64) {
        let hz = G::TICK_HZ.max(1) as u64;
        if !self.analytics.on() || !ticks.is_multiple_of(WHERE_SECONDS * hz) {
            return;
        }
        let played: BTreeSet<Key> = self.sessions.values().map(|s| s.partition).collect();
        for key in played {
            let Some(hosted) = self.hosted.get(key) else { continue };
            let partition: Arc<str> = Arc::from(hosted.name.as_str());
            for w in G::whereabouts(hosted.authority.partition().world()) {
                let [x, y, z] = w.position;
                let props = json!({ "x": x, "y": y, "z": z, "doing": w.doing, "away": w.away });
                let Value::Object(props) = props else { unreachable!("an object") };
                let mut event = Event::new(Source::Server, "where").character(w.identity).partition(partition.clone());
                event.account = self.accounts.get(&w.identity).copied();
                self.analytics.offer(event.props(props));
            }
        }
        if ticks.is_multiple_of(HEALTH_SECONDS * hz) {
            let Value::Object(props) = self.analytics.stats().json() else { unreachable!("an object") };
            self.analytics.offer(Event::new(Source::Server, "analytics").props(props));
        }
    }

    /// `session` ended, `why`.
    pub(crate) fn session_ended(&self, session: &Session, why: Ended) {
        if !self.analytics.on() {
            return;
        }
        let partition = self.hosted.get(session.partition).map(|h| Arc::from(h.name.as_str()));
        let props = json!({ "reason": why.name(), "seconds": session.since.elapsed().as_secs() });
        let Value::Object(props) = props else { unreachable!("an object") };
        let mut event =
            Event::new(Source::Server, "session_end").account(session.account_id).character(session.identity);
        event.partition = partition;
        self.analytics.offer(event.props(props));
    }

    /// `session` went from partition `from` to `to` (named), here or on another node.
    pub(crate) fn travelled(&self, session: &Session, from: &str, to: &str) {
        if !self.analytics.on() {
            return;
        }
        let Value::Object(props) = json!({ "from": from, "to": to }) else { unreachable!("an object") };
        let event = Event::new(Source::Server, "travel").account(session.account_id).character(session.identity);
        self.analytics.offer(event.partition(Arc::from(from)).props(props));
    }

    /// The game started over.
    pub(crate) fn reset_told(&self) {
        self.analytics.offer(Event::new(Source::Server, "game_reset"));
    }
}
