//! The simulation's side of the fleet (`crate::fleet`): what the control plane and the other
//! nodes say, taken once a tick before the partitions step, and what goes back to them.
//!
//! **Hosting at the control plane's word.** `Host` makes a partition as its kind says (one of the
//! game's own: loaded, else built; a place being founded: built and made its founder's; a place
//! founded before: loaded; an instance: as `make` says; a visit's level: built) under the lease's
//! epoch, unless it is hosted or being made already (then it only takes the new epoch: a durable
//! one hosted already begins its store under it, `saves`). `Unhost` saves it a last time and lets
//! it go: its players are sent where it is hosted now (each admitted there first, as a departure
//! is) within [`UNHOST_WAIT`], or, when it is hosted nowhere (the control plane moves it to
//! another region), signed out, and the control plane hears `Unhosted` once that last save is
//! written and its journal flushed, so the next holder loads every tick. `Reset` drops every
//! partition without saving, ends every session, and erases every stored world; whatever is hosted
//! after waits for that.
//!
//! **Handing back.** A node that stops tells the control plane `Unhosted` for every partition it
//! held a lease on, once its last saves are written and every journal flushed
//! ([`Server::hand_back`]): the control plane gives each durable one to another node at once. One
//! that crashes says nothing; its partitions wait for its lease to run out, and the next node
//! loads what its journals put.
//!
//! **Admissions.** Another node (or this one's sign-in, for a player whose place is here) asks to
//! admit a traveller: a partition hosted here gives it a ticket ([`Ticket`], good once for
//! [`TICKET_LIFE`]), which the client brings when it connects (`ToGame::Redeem`); one being made
//! here answers once it is hosted. A join or an admission for a partition neither hosted nor being
//! made here waits [`PARK_WAIT`] for the control plane's `Host` (which may be on its way), then is
//! refused.
//!
//! **Moves out.** A departure to a partition not hosted here ([`Server::depart_away`]) goes to
//! the fleet as the player's [`Traveller`] (or a bot), and the actor stays where it is until the
//! answer comes ([`Away`]): admitted elsewhere, its client is told to go there
//! (`ServerMsg::Redirect`, its session's last message) and its session here ends; placed on this
//! node, the partition is built here and the actor moves in; refused, it stays.
//!
//! **Records and claims.** A record the rules change for a character played here is numbered
//! within its session's claim and goes to the control plane about once a second, the newest of
//! each character only; a session that ends ([`Server::end_session`]) leaves a [`Leaving`], whose
//! claim is released once its partition stepped past it, after the records of that step. A
//! record for a character with no session here (and none just ended: a battle's result for a
//! player whose connection dropped) is written under the partition's own lease epoch as its claim,
//! numbered within it ([`Hosted`]'s `record_seq`): claims and partition epochs come from one
//! counter, so it is newer than every claim older than the partition's lease. So are the records
//! the rules earned in the journaled ticks a load replayed (`moves`), once the partition is hosted.
//! A partition hosted under no lease (a visit) keeps no such record.
//!
//! About once a second the control plane also hears what changed in every partition hosted under
//! a lease (`directory`) and a heartbeat ([`Load`]).

use super::*;
use crate::fleet::{Departing, Outcome};
use integra_cluster::{ControlPush, Load, Location};

/// How long an admission's ticket is good for.
pub const TICKET_LIFE: Duration = Duration::from_secs(30);
/// How long a partition the control plane moved elsewhere keeps its players while they are
/// admitted there; those still in it then are signed out.
pub(crate) const UNHOST_WAIT: Duration = Duration::from_secs(10);
/// How long a join or an admission waits for the control plane to have this node host a
/// partition it neither hosts nor makes.
pub(crate) const PARK_WAIT: Duration = Duration::from_secs(5);
/// The most the fleet hands the simulation that it takes in one tick.
const FROM_FLEET_PER_TICK: usize = 256;
/// What a player hears when the partition it plays in, or would, is not here any more.
pub(crate) const MOVED: &str = "this place moved: sign in again";

/// An admission this node issued: who the client bringing it plays, and where.
pub(crate) struct Ticket {
    pub(crate) partition: String,
    pub(crate) traveller: Traveller,
    pub(crate) expires: Instant,
}

/// A move out of partition `from` the fleet has not answered yet.
pub(crate) struct Away {
    pub(crate) from: Key,
    pub(crate) actor: ActorId,
    pub(crate) arrival: u64,
}

/// A session that ended, whose claim is released once partition `partition` stepped past `tick`
/// (the records of that step numbered under it first, `seq` on).
pub(crate) struct Leaving {
    pub(crate) account: String,
    pub(crate) identity: u64,
    pub(crate) claim: Epoch,
    pub(crate) seq: u64,
    pub(crate) partition: Key,
    pub(crate) tick: u64,
}

/// A join or an admission waiting for the control plane to host `to` here.
pub(crate) struct Parked {
    pub(crate) to: String,
    pub(crate) bound: Bound,
    pub(crate) until: Instant,
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Hand the fleet `message` without waiting: false (said in the log) if its queue is full.
    pub(crate) fn to_fleet(&self, message: ToFleet) -> bool {
        match self.port.to.try_send(message) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                eprintln!("integra-server: the fleet's queue is full: something for it was dropped");
                false
            }
            Err(TrySendError::Closed(_)) => false,
        }
    }

    /// What this node hosts under a lease, for the control link to register with.
    pub(crate) fn hosting_changed(&self) {
        let hosting = self.hosted.iter().filter_map(|h| Some((h.name.clone(), h.epoch?))).collect();
        *self.port.hosting.lock().unwrap() = hosting;
    }

    /// Take what the fleet handed the simulation (see the module docs). Fails only if the save
    /// writer has stopped.
    pub(crate) fn poll_fleet(&mut self, writes: &Writes) -> Result<(), SaveError> {
        for _ in 0..FROM_FLEET_PER_TICK {
            let Ok(message) = self.port.from.try_recv() else { break };
            match message {
                FromFleet::Registered(me) => {
                    self.me = Some(me);
                    // The control plane may have lost what was reported: report everything anew.
                    for hosted in &mut self.hosted {
                        hosted.reported = None;
                        hosted.unreported = true;
                    }
                    self.shown_changed = true;
                }
                FromFleet::Episodes { session, episodes } => self.fleet_listed(session, episodes),
                FromFleet::Watching { session, watch, result } => self.watching(session, watch, result),
                FromFleet::ScreenOver { session, watch, why } => self.screen_over(session, watch, why),
                FromFleet::Watch { from, watch, key, side, reply } => self.watch_for(from, watch, key, side, reply),
                FromFleet::Screen { from, watch, ask } => self.screen_for(from, watch, ask),
                FromFleet::Unwatch { from, watch } => self.unwatch_for(from, watch),
                FromFleet::RelayLost { rid } => self.stop_remote(rid, None),
                FromFleet::Push(push) => self.pushed(push, writes)?,
                FromFleet::Mail { from, to, body } => match self.index_of(&to) {
                    Some(key) => self.hosted[key].authority.message(&from, body),
                    None => {
                        if self.dropped.insert((Dropped::Unhosted, to.clone())) {
                            eprintln!(
                                "integra-server: mail from `{from}` for `{to}`, which is not hosted here: dropped"
                            );
                        }
                    }
                },
                FromFleet::Bot { to, arrival } => match self.index_of(&to) {
                    Some(key) => {
                        let hosted = &mut self.hosted[key];
                        let seed = self.seed ^ name_hash(&to) ^ (hosted.authority.partition().tick() << 32);
                        hosted.authority.join_bot_as(0, arrival, Profile::NONE, Record::NONE, seed, self.bot_link);
                    }
                    None => eprintln!("integra-server: a bot sent to `{to}`, which is not hosted here, is lost"),
                },
                FromFleet::Admit { to, traveller, reply } => match self.index_of(&to) {
                    Some(key) if self.hosted[key].unhosting.is_none() => self.admit(key, traveller, reply),
                    Some(_) => _ = reply.send(PeerReply::NotAdmitted(format!("`{to}` is moving"))),
                    None => self.wait_for(to, Bound::Admit { traveller, reply }),
                },
                FromFleet::Departed { id, to, outcome } => self.departed(id, to, outcome),
                FromFleet::Prewarmed { to, epoch } => self.prewarmed(to, epoch),
            }
        }
        self.unpark();
        Ok(())
    }

    fn pushed(&mut self, push: ControlPush, writes: &Writes) -> Result<(), SaveError> {
        match push {
            ControlPush::Host { spec } => self.host(spec, Vec::new(), writes)?,
            ControlPush::Unhost { partition, to } => self.unhost(&partition, to, writes)?,
            ControlPush::Kick { account, claim } => {
                let id = self
                    .sessions
                    .iter()
                    .find(|(_, s)| s.claim == claim && s.account.eq_ignore_ascii_case(&account))
                    .map(|(id, _)| *id);
                if let Some(session) = id.and_then(|id| self.end_session(id, Ended::Replaced)) {
                    println!("integra-server: `{account}` signed in elsewhere: {} leaves", session.actor);
                    session.kick.kick(Refusal::Replaced, "you signed in somewhere else");
                }
            }
            ControlPush::Forget { identity } => {
                for hosted in &mut self.hosted {
                    hosted.authority.forget(identity);
                }
                println!("integra-server: character #{identity} forgotten in every place hosted here");
            }
            ControlPush::Reset => self.start_over(writes)?,
            ControlPush::Heard { .. } => {
                unreachable!("words go to the sessions, never to a world (`fleet::run_control`)")
            }
        }
        Ok(())
    }

    /// Where partition `name` would be kept under `epoch` if it is a partition of `kind`.
    fn store_for(&self, name: &str, kind: &PartitionKind, epoch: Epoch) -> Option<Store> {
        match kind {
            PartitionKind::Game | PartitionKind::Founded { .. } => {
                self.worlds.as_ref().map(|worlds| Store::new(worlds.clone(), name, epoch))
            }
            PartitionKind::Instance { keep } => match self.make(name, *keep, epoch) {
                Make::Kept { store } => Some(store),
                _ => None,
            },
            PartitionKind::Visit => None,
        }
    }

    /// Host the partition `spec` says, under its lease, and take `waiting` there once it is (see
    /// the module docs). Fails only if the save writer has stopped.
    pub(crate) fn host(&mut self, spec: PartitionSpec, waiting: Vec<Bound>, writes: &Writes) -> Result<(), SaveError> {
        let PartitionSpec { name, level, seed, kind, epoch } = spec;
        if let Some(key) = self.index_of(&name) {
            let store = self.store_for(&name, &kind, epoch);
            let hosted = &mut self.hosted[key];
            hosted.unhosting = None;
            let renewed = hosted.epoch != Some(epoch);
            hosted.epoch = Some(epoch);
            if renewed || hosted.store.is_none() {
                // Under a new lease (or given back while it was being let go): stored under its
                // epoch from here, beginning with what it holds now.
                hosted.store = store;
                self.begin_store(key, writes)?;
            }
            self.to_fleet(ToFleet::Hosted { partition: name, epoch });
            self.hosting_changed();
            for bound in waiting {
                self.serve(key, bound);
            }
            return Ok(());
        }
        let store = self.store_for(&name, &kind, epoch);
        let (make, on_demand, founded) = match kind {
            PartitionKind::Game => (store.map_or(Make::Fresh, |store| Make::Kept { store }), false, false),
            PartitionKind::Founded { founding: Some(founding) } => (Make::Found { store, founding }, false, true),
            PartitionKind::Founded { founding: None } => match store {
                Some(store) => (Make::Stored { store }, false, true),
                None => {
                    eprintln!("integra-server: founded place `{name}` cannot be hosted: this server keeps no worlds");
                    self.fail(waiting, &format!("`{name}` cannot be hosted here"));
                    return Ok(());
                }
            },
            PartitionKind::Instance { keep } => (self.make(&name, keep, epoch), true, false),
            PartitionKind::Visit => (Make::Fresh, true, false),
        };
        let plan = Plan { name, level, seed, make, epoch: Some(epoch), on_demand, founded };
        if let Err((why, waiting)) = self.build(plan, waiting, "the control plane") {
            eprintln!("integra-server: {why}");
            self.fail(waiting, &why);
        }
        Ok(())
    }

    /// Let partition `name` go at the control plane's word, its players sent `to` where it is
    /// hosted now, if anywhere (see the module docs). A partition being made is abandoned.
    fn unhost(&mut self, name: &str, to: Option<Location>, writes: &Writes) -> Result<(), SaveError> {
        if let Some(at) = self.building.iter().position(|b| b.name == name) {
            let building = self.building.remove(at);
            println!("integra-server: `{name}` is not this node's to host any more: its build is abandoned");
            self.fail(building.waiting, MOVED);
            return Ok(());
        }
        let Some(key) = self.index_of(name) else { return Ok(()) };
        let hosted = &mut self.hosted[key];
        // Saved one last time (under its old epoch), then never again: the node hosting it now
        // writes it.
        let mut written = None;
        if let Some(store) = hosted.store.take() {
            let done = Done::new();
            let stored = Stored::of(hosted.authority.partition(), hosted.level.as_deref(), store.epoch());
            writes.send(Save::Close(name.to_string(), stored, done.clone()))?;
            self.written.insert(name.to_string(), done.clone());
            written = Some(done);
        }
        if to.is_none()
            && let Some(epoch) = hosted.epoch
        {
            // A move: the control plane gives it to its next holder once it is written.
            self.handing_back.push((name.to_string(), epoch, written.unwrap_or_else(|| {
                let done = Done::new();
                done.set();
                done
            })));
        }
        let hosted = &mut self.hosted[key];
        hosted.epoch = None;
        self.hosting_changed();
        let sessions: Vec<u64> = self.sessions.iter().filter(|(_, s)| s.partition == key).map(|(id, _)| *id).collect();
        match to {
            Some(location) => {
                println!(
                    "integra-server: `{name}` is hosted by {} now: its {} players go there",
                    location.node,
                    sessions.len()
                );
                self.hosted[key].unhosting = Some(Instant::now() + UNHOST_WAIT);
                for id in sessions {
                    let session = &self.sessions[&id];
                    let (actor, origin) = (session.actor, session.origin);
                    let traveller = traveller_of(session, 0);
                    let departing = Departing {
                        id: 0,
                        to: location.partition.clone(),
                        traveller: Some(traveller),
                        arrival: 0,
                        instance: None,
                        origin,
                        location: Some(location.clone()),
                    };
                    self.send_away(key, actor, departing);
                }
            }
            None => {
                for id in sessions {
                    if let Some(session) = self.end_session(id, Ended::Moved) {
                        session.kick.kick(Refusal::Replaced, MOVED);
                    }
                }
                let hosted = self.drop_hosted(key);
                println!(
                    "integra-server: let `{name}` go at tick {} (the control plane's word)",
                    hosted.authority.partition().tick()
                );
            }
        }
        Ok(())
    }

    /// The game starts over (`ControlPush::Reset`): see the module docs.
    fn start_over(&mut self, writes: &Writes) -> Result<(), SaveError> {
        self.stop_remotes("The game starts over");
        self.reset_told();
        let ids: Vec<u64> = self.sessions.keys().copied().collect();
        for id in ids {
            self.stop_watching(id, None);
            if let Some(session) = self.sessions.remove(&id) {
                self.session_ended(&session, Ended::Reset);
                session.kick.kick(Refusal::Replaced, "the game starts over: sign in again");
            }
        }
        for key in self.hosted.keys() {
            self.drop_hosted(key);
        }
        for building in std::mem::take(&mut self.building) {
            self.fail(building.waiting, "the game starts over: sign in again");
        }
        for parked in std::mem::take(&mut self.parked) {
            self.fail(vec![parked.bound], "the game starts over: sign in again");
        }
        self.tickets.clear();
        self.away.clear();
        self.records.clear();
        self.leaving.clear();
        self.written.clear();
        self.unknown.clear();
        self.dropped.clear();
        self.accounts.clear();
        if let Some(worlds) = &self.worlds {
            let erased = Done::new();
            writes.send(Save::Erase(worlds.clone(), erased.clone()))?;
            self.erased = Some(erased);
        }
        self.waiting_bots = self.bots;
        self.starting_over = false;
        println!("integra-server: the game starts over: every place here let go, every world erased");
        Ok(())
    }

    /// Partition `name`'s store holds a world this build cannot take on ([`Unmade::Unfit`],
    /// `why`). A standalone server's worlds are its own, so it has its control plane start the
    /// whole game over (`ControlRequest::Reset`, asked once until its `Reset` comes back), as it
    /// does at start for worlds of another format or schema, and those waiting are told to sign
    /// in again; a node of a fleet only refuses them, the fleet's operator decides.
    pub(crate) fn unfit(&mut self, waiting: Vec<Bound>, name: &str, why: &str) {
        if !self.start_over {
            return self.fail(waiting, &format!("cannot host `{name}`: {why}"));
        }
        self.fail(waiting, "the game starts over: sign in again");
        if !self.starting_over {
            println!("integra-server: `{name}` does not fit this build: starting the game over");
            let args = json!({ "confirm": "RESET" }).to_string();
            let reset = ControlRequest::Reset { operator: "integra-server".into(), args };
            self.starting_over = self.to_fleet(ToFleet::Notice(reset));
        }
    }

    /// Keep a seat in the hosted partition `key` for `traveller`, and answer the ticket its
    /// client brings.
    pub(crate) fn admit(&mut self, key: Key, traveller: Traveller, reply: oneshot::Sender<PeerReply>) {
        let ticket = integra_cluster::key::token();
        let partition = self.hosted[key].name.clone();
        if reply.send(PeerReply::Admitted { ticket: Secret(ticket.clone()) }).is_ok() {
            println!("integra-server: `{}` admitted into `{partition}`", traveller.name);
            self.tickets.insert(ticket, Ticket { partition, traveller, expires: Instant::now() + TICKET_LIFE });
        }
    }

    /// The traveller and the partition an unexpired `ticket` admitted, once.
    pub(crate) fn redeem(&mut self, ticket: &str) -> Option<(Traveller, String)> {
        let admitted = self.tickets.remove(ticket)?;
        (Instant::now() < admitted.expires).then_some((admitted.traveller, admitted.partition))
    }

    /// `bound` waits for partition `to`: being made here, until it is hosted; else for the
    /// control plane to say to host it, at most [`PARK_WAIT`].
    pub(crate) fn wait_for(&mut self, to: String, bound: Bound) {
        match self.building.iter_mut().find(|b| b.name == to) {
            Some(building) => building.waiting.push(bound),
            None => self.parked.push(Parked { to, bound, until: Instant::now() + PARK_WAIT }),
        }
    }

    /// Take what waited for a partition hosted (or being made) now; refuse what waited too long.
    fn unpark(&mut self) {
        if self.parked.is_empty() {
            return;
        }
        let now = Instant::now();
        for Parked { to, bound, until } in std::mem::take(&mut self.parked) {
            match self.index_of(&to) {
                Some(key) if self.hosted[key].unhosting.is_none() => self.serve(key, bound),
                _ if self.building.iter().any(|b| b.name == to) => self.wait_for(to, bound),
                _ if now >= until => self.fail(vec![bound], "that place is not here now: sign in again"),
                _ => self.parked.push(Parked { to, bound, until }),
            }
        }
    }

    /// Send the actor partition `from` sends to a partition not hosted here through the fleet
    /// (see the module docs): a player as its traveller, a bot as a bot; anything else stays.
    pub(crate) fn depart_away(&mut self, from: Key, departure: Departure) {
        let Departure { actor, to, arrival } = departure;
        if self.away.values().any(|a| a.from == from && a.actor == actor) {
            return;
        }
        let session = self.sessions.values().find(|s| s.partition == from && s.actor == actor);
        let (traveller, origin) = match session {
            Some(session) => (Some(traveller_of(session, arrival)), session.origin),
            None if self.hosted[from].authority.is_bot(actor) => {
                (None, self.me.as_ref().map_or(Origin::UNKNOWN, Me::origin))
            }
            None => return,
        };
        let instance = G::instance(&to).map(|i| (i.level, i.seed, i.keep));
        let departing = Departing { id: 0, to, traveller, arrival, instance, origin, location: None };
        self.send_away(from, actor, departing);
    }

    /// Hand the fleet a move of `actor` out of partition `from`, numbered, to answer later.
    fn send_away(&mut self, from: Key, actor: ActorId, mut departing: Departing) {
        let id = self.next_away;
        self.next_away += 1;
        departing.id = id;
        let away = Away { from, actor, arrival: departing.arrival };
        if self.to_fleet(ToFleet::Depart(departing)) {
            self.away.insert(id, away);
        }
    }

    /// How move `id` to `to` turned out (see the module docs).
    fn departed(&mut self, id: u64, to: String, outcome: Outcome) {
        let Some(Away { from, actor, arrival, .. }) = self.away.remove(&id) else { return };
        let session = self.sessions.iter().find(|(_, s)| s.partition == from && s.actor == actor).map(|(id, _)| *id);
        match outcome {
            Outcome::Admitted { url, ticket } => match session.and_then(|id| self.end_session(id, Ended::Redirect)) {
                Some(session) => {
                    self.travelled(&session, &self.hosted[from].name, &to);
                    println!(
                        "integra-server: {actor} (`{}`) goes to `{to}` on {url} ({} connected)",
                        session.name,
                        self.sessions.len()
                    );
                    let token = session.token.clone();
                    session.kick.finish(ServerMsg::Redirect { url, ticket, partition: to, token });
                }
                None => println!("integra-server: {actor} left before its move to `{to}`: its ticket goes unused"),
            },
            Outcome::Sent => {
                if let Some(hosted) = self.hosted.get_mut(from)
                    && hosted.authority.is_bot(actor)
                {
                    hosted.authority.leave(actor);
                }
            }
            Outcome::Here { epoch } => {
                let bound = Bound::Departure { from, actor, arrival };
                if let Some(key) = self.index_of(&to) {
                    self.serve(key, bound);
                } else if let Some(building) = self.building.iter_mut().find(|b| b.name == to) {
                    building.epoch = Some(epoch);
                    building.waiting.push(bound);
                } else if let Some(instance) = G::instance(&to) {
                    let make = self.make(&to, instance.keep, epoch);
                    let what = match self.hosted.get(from) {
                        Some(hosted) => format!("a departure from `{}`", hosted.name),
                        None => "a departure".into(),
                    };
                    let (level, seed) = (instance.level, instance.seed);
                    let plan =
                        Plan { name: to, level, seed, make, epoch: Some(epoch), on_demand: true, founded: false };
                    if let Err((why, _)) = self.build(plan, vec![bound], &what) {
                        eprintln!("integra-server: {why}: {actor} stays");
                    }
                } else if self.unknown.insert(to.clone()) {
                    eprintln!("integra-server: `{to}` is this node's to host, but it does not: {actor} stays");
                }
            }
            Outcome::Stays(why) => {
                if self.unknown.insert(to.clone()) {
                    eprintln!("integra-server: actors sent to `{to}` stay where they are: {why}");
                }
            }
        }
    }

    /// End session `id`: its actor leaves its partition, and its claim is released once the
    /// records of that last step are on their way ([`Leaving`]). Every way a session ends here
    /// goes through this.
    pub(crate) fn end_session(&mut self, id: u64, why: Ended) -> Option<Session> {
        if !self.sessions.contains_key(&id) {
            return None;
        }
        self.stop_watching(id, None);
        let session = self.sessions.remove(&id)?;
        let tick = match self.hosted.get_mut(session.partition) {
            Some(hosted) => {
                hosted.authority.leave(session.actor);
                hosted.authority.partition().tick()
            }
            None => 0,
        };
        self.session_ended(&session, why);
        self.leaving.push(Leaving {
            account: session.account.clone(),
            identity: session.identity,
            claim: session.claim,
            seq: session.seq,
            partition: session.partition,
            tick,
        });
        Some(session)
    }

    /// The directory reports queued, of the partitions hosted under a lease, to the control
    /// plane.
    pub(crate) fn send_reports(&mut self) {
        let partitions: Vec<_> = self.take_reports().into_iter().filter(|r| r.epoch.0 > 0).collect();
        if !partitions.is_empty() {
            self.to_fleet(ToFleet::Notice(ControlRequest::Report { partitions }));
        }
    }

    /// The records changed since the last time, then the claims of sessions ended whose last
    /// step has run, to the control plane.
    fn send_records_and_releases(&mut self) {
        if !self.records.is_empty() {
            let writes = std::mem::take(&mut self.records);
            self.to_fleet(ToFleet::Notice(ControlRequest::Records { writes }));
        }
        for leaving in std::mem::take(&mut self.leaving) {
            let past = self.hosted.get(leaving.partition).is_none_or(|h| h.authority.partition().tick() > leaving.tick);
            if past {
                let release = ControlRequest::Release { account: leaving.account, claim: leaving.claim };
                self.to_fleet(ToFleet::Notice(release));
            } else {
                self.leaving.push(leaving);
            }
        }
    }

    /// What the fleet hears about once a second (see the module docs), and what expires.
    pub(crate) fn fleet_chores(&mut self) {
        self.send_records_and_releases();
        self.send_reports();
        if let Some(episodes) = self.shown() {
            self.to_fleet(ToFleet::Notice(ControlRequest::Showing { episodes }));
        }
        let load = Load {
            players: self.sessions.len() as u32,
            partitions: self.hosted.len() as u32,
            tick_ms: self.slowest.as_secs_f32() * 1000.0,
        };
        self.slowest = Duration::ZERO;
        self.to_fleet(ToFleet::Notice(ControlRequest::Heartbeat { load }));
        let now = Instant::now();
        self.tickets.retain(|_, ticket| ticket.expires > now);
        let (written, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.handing_back).into_iter().partition(|(_, _, done)| done.is_set());
        self.handing_back = waiting;
        for (partition, epoch, _) in written {
            println!("integra-server: `{partition}` is written: handed back to the control plane");
            self.to_fleet(ToFleet::Notice(ControlRequest::Unhosted { partition, epoch }));
        }
        for key in self.hosted.keys() {
            let Some(deadline) = self.hosted[key].unhosting else { continue };
            let seated: Vec<u64> =
                self.sessions.iter().filter(|(_, s)| s.partition == key).map(|(id, _)| *id).collect();
            let moving = self.away.values().any(|a| a.from == key);
            if (seated.is_empty() && !moving) || now >= deadline {
                for id in seated {
                    if let Some(session) = self.end_session(id, Ended::Moved) {
                        session.kick.kick(Refusal::Replaced, MOVED);
                    }
                }
                let hosted = self.drop_hosted(key);
                println!("integra-server: let `{}` go: it is hosted elsewhere now", hosted.name);
            }
        }
    }

    /// Before the server stops: every session ends, other nodes' watchers are let go, and the
    /// records and claims go out.
    pub(crate) fn leave_fleet(&mut self) {
        self.stop_remotes("The node screening this stopped");
        let ids: Vec<u64> = self.sessions.keys().copied().collect();
        for id in ids {
            if let Some(session) = self.end_session(id, Ended::Shutdown) {
                session.kick.close();
            }
        }
        for leaving in &mut self.leaving {
            // Its partition steps no more: its claim goes now.
            leaving.tick = 0;
            leaving.partition = Key(u64::MAX);
        }
        self.send_records_and_releases();
    }

    /// Once the server's last saves are written and every journal flushed: every partition hosted
    /// under a lease is let go, which the control plane hears (see the module docs).
    pub(crate) fn hand_back(&mut self) {
        for hosted in &self.hosted {
            let Some(epoch) = hosted.epoch else { continue };
            self.to_fleet(ToFleet::Notice(ControlRequest::Unhosted { partition: hosted.name.clone(), epoch }));
        }
        println!("integra-server: every partition handed back to the control plane");
    }
}

/// The traveller a session's player is, handed `arrival`.
fn traveller_of(session: &Session, arrival: u64) -> Traveller {
    Traveller {
        account: session.account.clone(),
        account_id: session.account_id,
        token: session.token.clone(),
        admin: session.admin,
        identity: session.identity,
        name: session.name.clone(),
        profile: session.profile,
        record: session.record.clone(),
        arrival,
        origin: session.origin,
        provisional: session.provisional,
    }
}
