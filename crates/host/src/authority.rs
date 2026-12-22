use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use integra_kernel::{
    ActorId, Bot, Curator, Event, Game, Op, Origin, Partition, Profile, Record, Sent, StepCosts, TickInput,
};
use serde_json::Value;

use crate::link::{Link, Wire};

/// The most commands queued for an actor: a client this far ahead is adding latency for nothing
/// (its rate control should prevent it, but a link that stalled and recovered delivers its whole
/// backlog at once). Past it the queue collapses to its newest [`KEEP_AFTER_COLLAPSE`].
pub(crate) const MAX_QUEUE: usize = 16;

/// How many of the newest commands a queue that grew past [`MAX_QUEUE`] keeps: every older one is
/// folded into the first kept with [`Game::coalesce`], so the backlog's latency goes at once and
/// no press in it is lost.
pub(crate) const KEEP_AFTER_COLLAPSE: usize = 4;

/// How long, in seconds, a networked actor's last command is repeated while none arrive: past it
/// the link has stalled, and the actor gets [`Game::stalled`] of it instead (a player cut off
/// comes to rest rather than running on for as long as the stall lasts). Far longer than any late
/// command on a working link, and no longer than a client runs its prediction ahead before it
/// holds (`Predictor::max_ahead` in `integra_client`, never below its `AHEAD_FLOOR`), so a held
/// client and the server both stand still.
pub(crate) const STALL_SECONDS: f64 = 0.25;

/// How long, in seconds, a definition the world stopped needing is kept before it is taken away
/// (`integra_kernel::closure`): long enough that a player stepping out and back in, or a monster
/// that dies and respawns, costs nothing.
pub const DEFINITIONS_GRACE_SECONDS: u64 = 10;

/// The authoritative side of a partition: it turns whatever arrived since the last tick into
/// the tick's [`TickInput`], steps the partition, and hands the input back for recording.
///
/// Decisions made here (which command a late client gets, when a join takes effect) are exactly
/// the ones that would make a replay diverge if they were not logged, which is why the result of
/// every decision ends up in the returned input.
pub struct Authority<G: Game> {
    partition: Partition<G>,
    seats: BTreeMap<ActorId, Seat<G::Command>>,
    bots: BTreeMap<ActorId, Driver<G::Command>>,
    events: Vec<Event>,
    /// Operator tools to use on the next tick, in order.
    ops: Vec<Op>,
    /// What became of the last step's ops (parallel to its input's `ops`).
    reports: Vec<Result<Value, String>>,
    next_actor: u32,
    /// Ticks between the states the driver sends clients ([`Authority::set_state_interval`]).
    state_every: u32,
    /// Keeps the world's definitions to what it needs, with an op ahead of each tick's others.
    curator: Curator,
}

struct Seat<C> {
    /// `(seq, command with its asks, arrival time)`.
    queue: VecDeque<(u32, Sent<C>, f64)>,
    last: C,
    last_queued: u32,
    acked: u32,
    /// The last of its asks handed to a tick ([`Authority::asked`]).
    asked: u32,
    /// When the command applied in the last step arrived; `None` if none had (it was repeated).
    applied_arrival: Option<f64>,
    /// Steps in a row with no command of its own to apply.
    missed: u32,
    counts: SeatCounts,
}

/// What became of a networked actor's commands since it was seated ([`Authority::counts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatCounts {
    /// Steps that applied a command of its own.
    pub applied: u64,
    /// Steps that found none waiting and repeated its last command (it came late, or not at
    /// all)...
    pub late: u64,
    /// ...of which past `STALL_SECONDS` in a row, with `Game::stalled` of it instead: its link
    /// had stalled.
    pub stalled: u64,
    /// Commands not applied as their own, folded into the first one kept ([`Game::coalesce`]):
    /// the oldest of a queue that grew past [`MAX_QUEUE`], and those that came late for ticks
    /// that repeated the last one (`Seat::repay`).
    pub dropped: u64,
}

/// What drives a bot's seat: the game's bot, and the link it plays through, if any.
struct Driver<C> {
    bot: Box<dyn Bot<C>>,
    /// `None`: its commands are applied the tick it thinks them, on the present.
    wire: Option<Wire<C>>,
}

impl<C: Copy + Default> Seat<C> {
    /// After ticks that found nothing waiting and repeated the last command (`missed` of them in
    /// a row), the commands meant for them come late, together (a link that held them back hands
    /// them over at once; over datagrams, the next carries the one lost again): applied one a
    /// tick as they are, every command after them would land those ticks later than its client
    /// predicted it, for as long as its rate control takes to drain the queue by running slower.
    /// So the oldest of them, as many as were repeated, are folded into the next with
    /// [`Game::coalesce`] (no press in them is lost): that one goes on the tick the client
    /// predicted it for, the queue is as deep as before, and what the late ones would have done
    /// differently from the repeats is one correction. One command waiting is applied as it is:
    /// commands that come later and keep coming one at a time (a link that grew slower) are
    /// the rate control's to catch up, not stale.
    fn repay<G: Game<Command = C>>(&mut self) {
        let stale = (self.missed as usize).min(self.queue.len().saturating_sub(1));
        if stale == 0 {
            return;
        }
        self.fold::<G>(stale);
    }

    /// The oldest `stale` commands waiting folded into the one after them, oldest first: their
    /// presses carry over ([`Game::coalesce`]), and their asks go with it.
    fn fold<G: Game<Command = C>>(&mut self, stale: usize) {
        self.counts.dropped += stale as u64;
        let mut dropped = self.queue.drain(..stale).map(|(_, command, _)| command);
        let Some(first) = dropped.next() else { return };
        let carried = dropped.fold(first, |a, b| Sent::fold(a, b, G::coalesce));
        if let Some((_, kept, _)) = self.queue.front_mut() {
            let next = std::mem::replace(kept, Sent::from(C::default()));
            *kept = Sent::fold(carried, next, G::coalesce);
        }
    }
}

impl<C: Default> Default for Seat<C> {
    fn default() -> Self {
        Seat {
            queue: VecDeque::new(),
            last: C::default(),
            last_queued: 0,
            acked: 0,
            asked: 0,
            applied_arrival: None,
            missed: 0,
            counts: SeatCounts::default(),
        }
    }
}

impl<G: Game> Authority<G> {
    /// Take over a partition. Nobody is seated yet: actors the world still has players for (one
    /// restored from storage, say) are gone, so they leave on the first tick, and new actors are
    /// numbered above them so no id ever means two people.
    pub fn new(partition: Partition<G>) -> Self {
        let stale: Vec<ActorId> = G::last_commands(partition.world()).into_iter().map(|c| c.actor).collect();
        let next_actor = stale.iter().map(|a| a.0 + 1).max().unwrap_or(1).max(1);
        let events = stale.into_iter().map(Event::Leave).collect();
        Authority {
            partition,
            seats: BTreeMap::new(),
            bots: BTreeMap::new(),
            events,
            ops: Vec::new(),
            reports: Vec::new(),
            next_actor,
            state_every: 1,
            curator: Curator::new(DEFINITIONS_GRACE_SECONDS * G::TICK_HZ as u64),
        }
    }

    pub fn partition(&self) -> &Partition<G> {
        &self.partition
    }

    /// The driver sends clients a state every `ticks` ticks (1, every tick, unless told): bots
    /// joining behind a link from now on see as far behind as a client's timeline at that rate
    /// draws ([`Link::seen_behind`]).
    pub fn set_state_interval(&mut self, ticks: u32) {
        self.state_every = ticks.max(1);
    }

    /// Add an anonymous networked actor; its player appears on the next tick.
    pub fn join(&mut self) -> ActorId {
        self.join_as(0, "", 0, Profile::NONE, Record::NONE, Origin::UNKNOWN, false)
    }

    /// Add a networked actor that is `identity` (an account; 0 for nobody in particular), known as
    /// `name` (empty for nobody in particular), with the `profile` and `record` kept for it,
    /// arriving with `arrival` from another partition (0 for a fresh connection), playing from
    /// `origin`, its account `provisional` or not: see [`Event::Join`].
    #[allow(clippy::too_many_arguments)]
    pub fn join_as(
        &mut self,
        identity: u64,
        name: &str,
        arrival: u64,
        profile: Profile,
        record: Record,
        origin: Origin,
        provisional: bool,
    ) -> ActorId {
        let actor = ActorId(self.next_actor);
        self.next_actor += 1;
        self.seats.insert(actor, Seat::default());
        let name = name.to_owned();
        self.events.push(Event::Join { actor, identity, name, arrival, profile, record, origin, provisional });
        actor
    }

    /// Add an actor driven by the game's bot, playing through `link` (see
    /// [`Authority::join_bot_as`]).
    pub fn join_bot(&mut self, seed: u64, link: Link) -> ActorId {
        self.join_bot_as(0, 0, Profile::NONE, Record::NONE, seed, link)
    }

    /// Add an actor driven by the game's bot, as [`Authority::join_as`] would (a bot that followed
    /// a gate from another partition).
    ///
    /// With no `link` ([`Link::is_none`]) the bot thinks on the present and its command is applied
    /// the same tick. Behind one, it plays as a networked player would: it sees everyone else
    /// [`Link::seen_behind`] in the past (`Bot::sees_behind`), its commands take the trip (with
    /// its jitter) to get here, a late one is repeated and stalled like a client's, the states
    /// that say how they fared take the trip back, and it steers its own rate by them to land its
    /// commands just in time, and holds when its link stalls, as a real client does
    /// (`integra_client::pace`). All of it seeded: the same seed and link make the same commands.
    pub fn join_bot_as(
        &mut self,
        identity: u64,
        arrival: u64,
        profile: Profile,
        record: Record,
        seed: u64,
        link: Link,
    ) -> ActorId {
        let actor = self.join_as(identity, "", arrival, profile, record, Origin::UNKNOWN, false);
        let mut bot = G::bot(actor, seed);
        let wire = (!link.is_none()).then(|| {
            bot.sees_behind(link.seen_behind(G::TICK_HZ, self.state_every));
            Wire::new(link, seed ^ actor.0 as u64, G::TICK_HZ)
        });
        self.bots.insert(actor, Driver { bot, wire });
        actor
    }

    pub fn leave(&mut self, actor: ActorId) {
        if self.seats.remove(&actor).is_some() {
            self.bots.remove(&actor);
            self.events.push(Event::Leave(actor));
        }
    }

    /// Use an operator tool on the next tick (see `integra_kernel::tool`): it goes into that
    /// tick's input, after the ops queued before it, and what it did is in
    /// [`Authority::reports`] once the tick has run. Check it first (`Op::check`): one the game
    /// refuses is still recorded, and only reported as refused.
    pub fn op(&mut self, op: Op) {
        self.ops.push(op);
    }

    /// What became of the ops of the last [`Authority::step`], in the order they were queued.
    pub fn reports(&self) -> &[Result<Value, String>] {
        &self.reports
    }

    /// The game's bot drives these actors.
    pub fn bots(&self) -> impl Iterator<Item = ActorId> + '_ {
        self.bots.keys().copied()
    }

    /// `actor` says `text`, as `name` (see [`Event::Say`]): it enters the next tick's input, after
    /// whatever joined or left before it. Words of an actor that is not seated here are dropped.
    pub fn say(&mut self, actor: ActorId, name: &str, text: String) {
        if self.seats.contains_key(&actor) || integra_kernel::fault!("host.say_from_unseated_actor") {
            self.events.push(Event::Say { actor, name: name.to_string(), text });
        }
    }

    /// Another partition, `from` (its name as the driver hosts it), sent this one `body` (see
    /// [`Event::Message`]): it enters the next tick's input, after whatever was queued before it.
    /// The driver bounds it ([`Message::MAX_LEN`](integra_kernel::Message::MAX_LEN)), not this.
    pub fn message(&mut self, from: &str, body: Vec<u8>) {
        self.events.push(Event::Message { from: from.to_string(), body });
    }

    /// The driver says it is `unix` (whole seconds since the Unix epoch, UTC; see
    /// [`Event::Time`]): it enters the next tick's input, after whatever was queued before it.
    pub fn time(&mut self, unix: u64) {
        self.events.push(Event::Time { unix });
    }

    /// `identity` is gone for good (see [`Event::Forget`]): it enters the next tick's input,
    /// after whatever was queued before it.
    pub fn forget(&mut self, identity: u64) {
        self.events.push(Event::Forget { identity });
    }

    /// Whether the game's bot drives this actor.
    pub fn is_bot(&self, actor: ActorId) -> bool {
        self.bots.contains_key(&actor)
    }

    pub fn actors(&self) -> impl Iterator<Item = ActorId> + '_ {
        self.seats.keys().copied()
    }

    /// Queue a networked command that arrived at time `arrived` (seconds, on whatever clock the
    /// caller steps by; only differences matter). Duplicates and stale sequence numbers are
    /// ignored. A queue that grows past [`MAX_QUEUE`] collapses to its newest
    /// [`KEEP_AFTER_COLLAPSE`], the older ones folded into the first kept ([`Game::coalesce`],
    /// oldest first): their presses carry over and their asks go on with it, and the acked sequence
    /// number jumps past them.
    pub fn submit(&mut self, actor: ActorId, seq: u32, command: impl Into<Sent<G::Command>>, arrived: f64) {
        let Some(seat) = self.seats.get_mut(&actor) else { return };
        if seq <= seat.last_queued.saturating_sub(u32::from(integra_kernel::fault!("host.duplicate_command_queued"))) {
            return;
        }
        seat.last_queued = seq;
        seat.queue.push_back((seq, command.into(), arrived));
        if seat.queue.len() > MAX_QUEUE {
            seat.fold::<G>(seat.queue.len() - KEEP_AFTER_COLLAPSE);
        }
    }

    /// What became of `actor`'s commands since it was seated, if it is.
    pub fn counts(&self, actor: ActorId) -> Option<SeatCounts> {
        self.seats.get(&actor).map(|s| s.counts)
    }

    /// Whether this partition has nothing to do: nobody seated (players or bots), and no events or
    /// ops waiting for the next tick. A driver may leave such a partition unstepped.
    pub fn idle(&self) -> bool {
        self.seats.is_empty() && self.events.is_empty() && self.ops.is_empty()
    }

    /// The last of this actor's commands that has been applied.
    pub fn acked(&self, actor: ActorId) -> u32 {
        self.seats.get(&actor).map_or(0, |s| s.acked)
    }

    /// The last of this actor's asks a tick was handed (`integra_kernel::ask`): every one numbered up
    /// to it was carried out, or came to nothing. One that came with an earlier one missing (lost with
    /// its command) was not taken.
    pub fn asked(&self, actor: ActorId) -> u32 {
        self.seats.get(&actor).map_or(0, |s| s.asked)
    }

    /// How many of this actor's commands are waiting.
    pub fn queued(&self, actor: ActorId) -> u16 {
        self.seats.get(&actor).map_or(0, |s| s.queue.len() as u16)
    }

    /// How long the command applied to this actor in the last step (at time `now`) had waited
    /// here, in seconds; `None` if it had not arrived in time and the last one was repeated.
    /// Clients steer their tick rate on this: the smallest value over a while is the margin by
    /// which their commands beat the deadline.
    pub fn buffered(&self, actor: ActorId, now: f64) -> Option<f64> {
        self.seats.get(&actor)?.applied_arrival.map(|arrived| now - arrived)
    }

    /// Decide this tick's input, step the partition with it, and return it. Its first op is the
    /// one that brings the world's definitions to what it and this tick's arrivals need
    /// (`integra_kernel::closure`), when anything changes; [`Authority::reports`] leaves it out.
    pub fn step(&mut self) -> TickInput<G::Command> {
        let (input, curated) = self.decide();
        self.reports = self.partition.step_reporting(&input);
        self.stepped(curated);
        input
    }

    /// [`Authority::step`], the partition's step metered by `clock` (`Partition::step_metered`):
    /// `costs` says what the ops and each system cost, and when the step began and ended, so
    /// what came before `costs.began` on the same clock is deciding the input (the bots think
    /// there).
    pub fn step_metered(&mut self, clock: &mut impl FnMut() -> u64, costs: &mut StepCosts) -> TickInput<G::Command> {
        let (input, curated) = self.decide();
        self.reports = self.partition.step_metered(&input, clock, costs);
        self.stepped(curated);
        input
    }

    /// The step's reports are in: the world's definitions op's (`curated`) is not one of them.
    fn stepped(&mut self, curated: bool) {
        if curated {
            let report = self.reports.remove(0);
            debug_assert!(report.is_ok(), "the world's definitions op was refused: {report:?}");
        }
    }

    /// This tick's input, and whether its first op is the world's definitions op.
    fn decide(&mut self) -> (TickInput<G::Command>, bool) {
        let world = self.partition.world();
        let mut input = TickInput::new(world.tick());
        input.events = std::mem::take(&mut self.events);
        let arrivals: Vec<&Record> = input
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Join { record, .. } => Some(record),
                _ => None,
            })
            .collect();
        let definitions = self.curator.op(world, &arrivals);
        let curated = definitions.is_some();
        input.ops.extend(definitions);
        input.ops.append(&mut self.ops);
        let stall = (STALL_SECONDS * G::TICK_HZ as f64).ceil() as u32;
        let period = 1.0 / G::TICK_HZ as f64;
        // The tick clock: what a linked bot's link runs on.
        let now = Duration::from_secs_f64(world.tick() as f64 * period);
        for (&actor, seat) in &mut self.seats {
            let arrived = match self.bots.get_mut(&actor) {
                Some(Driver { bot, wire: None }) => Some(bot.think(world, actor)),
                Some(Driver { bot, wire: Some(wire) }) => {
                    for _ in 0..wire.ticks_due(now, period, self.state_every) {
                        let command = bot.think(world, actor);
                        wire.send(command, now);
                    }
                    wire.take(now, self.state_every)
                }
                None => {
                    seat.repay::<G>();
                    seat.queue.pop_front().map(|(seq, Sent { command, asks }, arrived)| {
                        seat.acked = seq;
                        seat.applied_arrival = Some(arrived);
                        // Each once, however many commands carried it, and only the one after the
                        // last taken: the client sends one past a gap again, behind what is missing.
                        for ask in asks {
                            if ask.serial == seat.asked + 1 {
                                seat.asked = ask.serial;
                                input.add_ask(actor, ask);
                            }
                        }
                        command
                    })
                }
            };
            let command = match arrived {
                Some(command) => {
                    seat.missed = if integra_kernel::fault!("host.missed_never_resets") { seat.missed } else { 0 };
                    seat.counts.applied += 1;
                    command
                }
                None => {
                    // Late: repeat its last command, the best guess of its intent (and the same
                    // guess its own prediction of other players makes); once that has gone on too
                    // long for lateness, its link has stalled and it comes to rest.
                    seat.applied_arrival = None;
                    seat.missed = seat.missed.saturating_add(1);
                    seat.counts.late += 1;
                    if seat.missed + u32::from(integra_kernel::fault!("host.stall_one_tick_early")) > stall {
                        seat.counts.stalled += 1;
                        G::stalled(seat.last)
                    } else {
                        seat.last
                    }
                }
            };
            seat.last = command;
            input.set_command(actor, command);
        }
        (input, curated)
    }
}
