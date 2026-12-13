//! Moving actors between partitions, and hosting partitions made off this thread.
//!
//! A partition is made on a thread of its own ([`Server::build`]): built from its level and seed,
//! loaded from its store (the newest save at or before its lease's epoch, and every tick its
//! journal holds after it replayed, with the records the rules earned in them collected), or built
//! and made its founder's ([`Make`]), after whatever it must wait for (its last save written, the
//! worlds erased when the game started over). Once hosted, a stored partition begins its store
//! under its lease's epoch before it first steps (`saves`), and the records its replay collected
//! are kept as the rules had just earned them (`messages`). Whoever waits for it
//! ([`Bound`]: an operator's `visit`, an actor the rules sent there, a client signing in, a player
//! another node admits) is taken there once it is hosted ([`Server::host_built`]), or told why not.

use super::*;
use integra_host::StoreError;

/// What a partition is made from, and how it is hosted once made.
pub(crate) struct Plan {
    pub(crate) name: String,
    /// The level it is built from (empty: the world `Game::init` builds), and the seed.
    pub(crate) level: String,
    pub(crate) seed: u64,
    pub(crate) make: Make,
    /// The lease it is hosted under (none: known to this node only).
    pub(crate) epoch: Option<Epoch>,
    pub(crate) on_demand: bool,
    pub(crate) founded: bool,
}

/// A partition being made on a thread of its own, and who waits for it.
pub(crate) struct Building<G: Game> {
    /// The partition it becomes.
    pub(crate) name: String,
    pub(crate) level: String,
    /// Where it is kept, if it is.
    pub(crate) store: Option<Store>,
    pub(crate) epoch: Option<Epoch>,
    pub(crate) on_demand: bool,
    pub(crate) founded: bool,
    pub(crate) done: oneshot::Receiver<Result<Made<G>, Unmade>>,
    pub(crate) waiting: Vec<Bound>,
}

/// Why a partition was not made.
pub(crate) enum Unmade {
    /// Its store holds a world this build cannot take on (`StoreError::Unreadable`: another
    /// format or schema, or content `Hosting::restored` refuses, such as a level laid out
    /// differently now): a standalone server starts the game over ([`Server::unfit`]).
    Unfit(String),
    /// Anything else (its level does not build, its store cannot be reached).
    Failed(String),
}

impl From<String> for Unmade {
    fn from(why: String) -> Self {
        Unmade::Failed(why)
    }
}

/// A partition made, and the newest record of each character the rules earned in the journaled
/// ticks its load replayed.
pub(crate) struct Made<G: Game> {
    pub(crate) partition: Partition<G>,
    pub(crate) records: BTreeMap<u64, Record>,
}

/// How a partition is made.
pub(crate) enum Make {
    /// Built from the level and seed.
    Fresh,
    /// Loaded from `store` if anything is saved there, else built from the level and seed (one
    /// of the game's own partitions, an instance the game keeps).
    Kept { store: Store },
    /// Loaded from `store`: a place founded earlier, which is never built again (nothing stored
    /// is an error).
    Stored { store: Store },
    /// Built from the level and seed, then made its founder's (`Hosting::found`), kept in
    /// `store` if worlds are kept.
    Found { store: Option<Store>, founding: Founding },
}

/// Who waits for a partition being made, and how they go there once it is hosted.
pub(crate) enum Bound {
    /// An operator's `visit` from partition `from`, answered to whoever asked.
    Visit { from: Key, actor: ActorId, asker: Asker },
    /// Sent there by the rules of partition `from` (`Hosting::departures`), with what they hand
    /// over.
    Departure { from: Key, actor: ActorId, arrival: u64 },
    /// A client signing in.
    Join { seat: Box<Seat>, reply: JoinReply },
    /// A player another node asks this one to admit.
    Admit { traveller: Traveller, reply: oneshot::Sender<PeerReply> },
}

impl Bound {
    /// The hosted partition it leaves, if it is an actor's.
    pub(crate) fn from(&self) -> Option<Key> {
        match self {
            Bound::Visit { from, .. } | Bound::Departure { from, .. } => Some(*from),
            Bound::Join { .. } | Bound::Admit { .. } => None,
        }
    }
}

/// `level` as a store and `Hosting::restored` name it: none for the world `Game::init` builds.
pub(crate) fn level_of(level: &str) -> Option<&str> {
    (!level.is_empty()).then_some(level)
}

/// The partition `level` (empty: the world `Game::init` builds) makes from `seed`.
fn fresh<G: Hosting>(level: &str, seed: u64) -> Result<Partition<G>, String> {
    match level_of(level) {
        Some(level) => Partition::<G>::from_level(level, seed),
        None => Ok(Partition::<G>::new(seed)),
    }
}

/// Make partition `name` as `make` says (on a build thread).
fn make_partition<G: Hosting>(name: &str, level: &str, seed: u64, make: Make) -> Result<Made<G>, Unmade> {
    let made = |partition| Made { partition, records: BTreeMap::new() };
    let load = |store: &Store| {
        let mut records = BTreeMap::new();
        let collect = |partition: &Partition<G>, _: &TickInput<G::Command>| records.extend(G::records(partition.world()));
        match store.load::<G>(level_of(level), collect) {
            Ok(Some(loaded)) => {
                println!(
                    "integra-server: `{name}` loaded from {store} at tick {} (saved under epoch {} at tick {}, {} \
                     journaled ticks replayed)",
                    loaded.partition.tick(),
                    loaded.epoch.0,
                    loaded.meta.tick,
                    loaded.replayed
                );
                if let Some(diverged) = loaded.diverged {
                    eprintln!("integra-server: `{name}`: {diverged}");
                }
                if !loaded.restored.is_null() {
                    println!("integra-server: `{name}` restored: {}", loaded.restored);
                }
                Ok(Some(Made { partition: loaded.partition, records }))
            }
            Ok(None) => Ok(None),
            Err(e @ StoreError::Unreadable(_)) => Err(Unmade::Unfit(format!("cannot load it from {store}: {e}"))),
            Err(e @ StoreError::Io(_)) => Err(Unmade::Failed(format!("cannot load it from {store}: {e}"))),
        }
    };
    match make {
        Make::Fresh => Ok(fresh(level, seed).map(made)?),
        Make::Kept { store } => match load(&store)? {
            Some(loaded) => Ok(loaded),
            None => Ok(fresh(level, seed).map(made)?),
        },
        Make::Stored { store } => load(&store)?.ok_or_else(|| Unmade::Failed(format!("it is not stored in {store}"))),
        Make::Found { founding, .. } => {
            let mut partition = fresh::<G>(level, seed)?;
            let Founding { request, founder } = founding;
            G::found(partition.world_mut(), name, founder.identity, &founder.name, &request)?;
            Ok(made(partition))
        }
    }
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Move every actor the last tick sent to another partition: hosted here, at once
    /// ([`Server::relocate`], with what the game handed over); being made here, once it is;
    /// elsewhere, through the fleet ([`Server::depart_away`]).
    pub(crate) fn transfer(&mut self) {
        let departures: Vec<(Key, Departure)> = self
            .hosted
            .iter()
            // One that did not step this tick sends nobody anew (`Server::step_partitions`).
            .filter(|h| h.stepped)
            .flat_map(|h| G::departures(h.authority.partition().world()).into_iter().map(move |d| (h.key, d)))
            .collect();
        for (from, departure) in departures {
            match self.index_of(&departure.to) {
                Some(to) if to != from => _ = self.relocate(from, departure.actor, to, departure.arrival),
                Some(_) => {
                    if self.unknown.insert(departure.to.clone()) {
                        eprintln!("integra-server: `{}` sends actors to itself: they stay", departure.to);
                    }
                }
                None => {
                    let Departure { actor, to, arrival } = departure;
                    match self.building.iter_mut().find(|b| b.name == to) {
                        Some(building) => building.waiting.push(Bound::Departure { from, actor, arrival }),
                        None => self.depart_away(from, Departure { actor, to, arrival }),
                    }
                }
            }
        }
    }

    /// How the instance `name`, hosted under `epoch`, is made: loaded from its store if the game
    /// keeps it (`keep`) and this server keeps worlds, else built afresh.
    pub(crate) fn make(&self, name: &str, keep: bool, epoch: Epoch) -> Make {
        let Some(worlds) = self.worlds.as_ref().filter(|_| keep) else { return Make::Fresh };
        if let Err(why) = integra_control::check_place_name(name) {
            eprintln!("integra-server: instance `{name}` cannot be kept: {why}; it is built afresh and not saved");
            return Make::Fresh;
        }
        Make::Kept { store: Store::new(worlds.clone(), name, epoch) }
    }

    /// Move `actor` from partition `from` to `to`, handing over `arrival`: it leaves there and
    /// joins here, and its client, if it has one, hears `Moved` before any state of the new
    /// place; a bot goes on as a bot. False if it is neither (an actor nobody drives any more,
    /// already on its way out).
    pub(crate) fn relocate(&mut self, from: Key, actor: ActorId, to: Key, arrival: u64) -> bool {
        if self.hosted.get(from).is_none() || self.hosted.get(to).is_none() {
            return false;
        }
        if let Some((&id, _)) = self.sessions.iter().find(|(_, s)| s.partition == from && s.actor == actor) {
            // Whatever it watched ends with the move (the client hears `Moved`).
            self.stop_watching(id, None);
            self.hosted[from].authority.leave(actor);
            let session = self.sessions.get_mut(&id).expect("found above");
            let arrived = self.hosted[to].authority.join_as(
                session.identity,
                &session.name,
                arrival,
                session.profile,
                session.record.clone(),
                session.origin,
                session.provisional,
            );
            self.hosted[to].log_account(arrived, &session.account, &session.name);
            session.partition = to;
            session.actor = arrived;
            session.epoch = session.epoch.wrapping_add(1);
            // Its margins so far were the actor it was, and what its view kept another world's.
            session.margin = None;
            session.view = ViewCache::default();
            session.signals_from = self.hosted[to].authority.partition().tick();
            let moved =
                ServerMsg::Moved { actor: arrived, partition: self.hosted[to].name.clone(), epoch: session.epoch };
            // The writer clears old pending states, sends Moved in order, and starts a
            // fresh delta baseline before publishing the new partition's state.
            session.states.clear();
            let session = &self.sessions[&id];
            self.travelled(session, &self.hosted[from].name, &self.hosted[to].name);
            let session = self.sessions.get_mut(&id).expect("found above");
            println!(
                "integra-server: {actor} (`{}`) moved from `{}` to `{}` as {arrived}",
                session.name, self.hosted[from].name, self.hosted[to].name
            );
            if session.controls.try_send(Control::World(moved)).is_err() {
                session.kick.kick(Refusal::Misbehaved, "control queue is full");
                self.end_session(id, Ended::Misbehaved);
            }
            true
        } else if self.hosted[from].authority.is_bot(actor) {
            self.hosted[from].authority.leave(actor);
            let tick = self.hosted[to].authority.partition().tick();
            let seed = self.seed ^ name_hash(&self.hosted[to].name) ^ (tick << 32) ^ actor.0 as u64;
            self.hosted[to].authority.join_bot_as(0, arrival, Profile::NONE, Record::NONE, seed, self.bot_link);
            true
        } else {
            false
        }
    }

    /// The driver's `visit`: take `actor` of partition `from` to the level `args` name, hosted
    /// already or built for it (answered once it is there).
    pub(crate) fn visit(&mut self, from: Key, actor: Option<ActorId>, args: &integra_kernel::Args, asker: Asker) {
        let tick = self.hosted[from].authority.partition().tick();
        let Some(actor) = actor else {
            let why = "`visit` takes a player somewhere: use it as one (in game, or `as` an account)";
            return self.answer(asker, from, tick, Err((400, why.into())));
        };
        let level = args.maybe_text("level").unwrap_or_default().to_string();
        let seed = args.maybe_whole::<u64>("seed");
        let name = match seed {
            Some(seed) => format!("{level}@{seed}"),
            None => level.clone(),
        };
        if let Some(to) = self.index_of(&name) {
            if to == from {
                return self.answer(asker, from, tick, Err((422, format!("you are in `{name}` already"))));
            }
            return self.arrive(from, actor, to, asker, false);
        }
        let seed = seed.unwrap_or(self.seed);
        let plan = Plan { name, level, seed, make: Make::Fresh, epoch: None, on_demand: true, founded: false };
        if let Err((why, waiting)) = self.build(plan, vec![Bound::Visit { from, actor, asker }], "a visit") {
            self.fail(waiting, &why);
        }
    }

    /// Make partition `plan.name` as `plan.make` says, on a thread of its own (for `what`, as
    /// the log says), once its last save is written and the worlds erased if the game started
    /// over, and take `waiting` there once it is hosted ([`Server::host_built`]); if it is being
    /// made already, only wait for it (under the plan's lease, if it has one). Returns who waited,
    /// and why, if no thread starts.
    pub(crate) fn build(&mut self, plan: Plan, waiting: Vec<Bound>, what: &str) -> Result<(), (String, Vec<Bound>)> {
        let Plan { name, level, seed, make, epoch, on_demand, founded } = plan;
        if let Some(building) = self.building.iter_mut().find(|b| b.name == name) {
            building.epoch = epoch.or(building.epoch);
            building.waiting.extend(waiting);
            return Ok(());
        }
        let after: Vec<Arc<Done>> = self.written.remove(&name).into_iter().chain(self.erased.clone()).collect();
        let store = match &make {
            Make::Fresh => None,
            Make::Kept { store } | Make::Stored { store } => Some(store.clone()),
            Make::Found { store, .. } => store.clone(),
        };
        let (done, built) = oneshot::channel();
        let (place, from) = (name.clone(), level.clone());
        let started = thread::Builder::new().name(format!("build {name}")).spawn(move || {
            for first in after {
                first.wait();
            }
            let _ = done.send(make_partition::<G>(&place, &from, seed, make));
        });
        if let Err(e) = started {
            return Err((format!("cannot build `{name}`: {e}"), waiting));
        }
        let how = if store.is_some() { "building or loading" } else { "building" };
        println!("integra-server: {how} `{name}` (level `{level}`, seed {seed}) for {what}");
        self.building.push(Building { name, level, store, epoch, on_demand, founded, done: built, waiting });
        Ok(())
    }

    /// Take `actor` of partition `from` to `to` for a `visit`, as the game says a traveller
    /// arrives (`Hosting::transit`), and answer whoever asked.
    pub(crate) fn arrive(&mut self, from: Key, actor: ActorId, to: Key, asker: Asker, built: bool) {
        let arrival = G::transit(self.hosted[from].authority.partition().world(), actor);
        let tick = self.hosted[to].authority.partition().tick();
        if self.relocate(from, actor, to, arrival) {
            let answer = json!({ "partition": self.hosted[to].name, "built": built, "arrival": arrival });
            self.answer(asker, to, tick, Ok(answer));
        } else {
            let why = format!("{actor} is no longer in `{}`", self.hosted[from].name);
            self.answer(asker, from, tick, Err((404, why)));
        }
    }

    /// Host every partition made that is ready, and take those waiting there: a stored one begins
    /// its store under its lease's epoch first (its first save under it, `saves`; a place just
    /// founded is saved at once that way), the records its load collected are kept, then the
    /// control plane hears it is hosted, and what the directory keeps of it is reported straight
    /// away (an unreported place takes no newcomers), and bots waiting are seated
    /// ([`Server::seat_waiting_bots`]). Fails only if the save writer has stopped.
    pub(crate) fn host_built(&mut self, writes: &Writes) -> Result<(), SaveError> {
        let mut i = 0;
        while i < self.building.len() {
            let result = match self.building[i].done.try_recv() {
                Err(oneshot::error::TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Closed) => Err(Unmade::Failed("its build failed".to_string())),
            };
            let Building { name, level, store, epoch, on_demand, founded, waiting, .. } = self.building.remove(i);
            self.prewarming.remove(&name);
            // Stored under the lease it is hosted under now, which may be newer than the one it
            // was loaded under.
            let store = store.zip(epoch).map(|(store, epoch)| Store::new(store.backend().clone(), &name, epoch));
            let mut records = BTreeMap::new();
            let hosted = result.and_then(|made| {
                records = made.records;
                Hosted::new(
                    name.clone(),
                    level_of(&level).map(String::from),
                    made.partition,
                    store,
                    self.record.as_deref(),
                    self.seed,
                    self.state_every,
                    on_demand,
                )
                .map_err(Unmade::Failed)
            });
            let mut hosted = match hosted {
                Ok(hosted) => hosted,
                Err(Unmade::Failed(why)) => {
                    eprintln!("integra-server: cannot host `{name}`: {why}");
                    self.fail(waiting, &format!("cannot host `{name}`: {why}"));
                    continue;
                }
                Err(Unmade::Unfit(why)) => {
                    eprintln!("integra-server: cannot host `{name}`: {why}");
                    self.unfit(waiting, &name, &why);
                    continue;
                }
            };
            hosted.founded = founded;
            hosted.epoch = epoch;
            // Told the time on its first tick here, as every partition is.
            hosted.authority.time(unix_now());
            // A store names its epoch, which is the lease's.
            let kept = match (&hosted.store, epoch) {
                (Some(store), _) => format!("kept in {store}"),
                (None, Some(epoch)) => format!("not saved, epoch {}", epoch.0),
                (None, None) => "not saved".into(),
            };
            let how = if founded {
                "founded"
            } else if on_demand {
                "on demand"
            } else {
                "for good"
            };
            println!("integra-server: hosting `{name}` {how} ({kept})");
            let key = self.hosted.push(hosted);
            self.begin_store(key, writes)?;
            for (identity, record) in records {
                self.keep_record(key, identity, record);
            }
            if let Some(epoch) = epoch {
                self.to_fleet(ToFleet::Hosted { partition: name.clone(), epoch });
            }
            self.hosting_changed();
            self.report_directory();
            self.send_reports();
            self.seat_waiting_bots(key);
            for bound in waiting {
                self.serve(key, bound);
            }
        }
        Ok(())
    }

    /// Seat a share of the bots no place took in yet in the partition `key` just hosted, if it
    /// takes bots: the bots waiting divided by the partitions that may still take them (this one
    /// and those being made here that are not on demand), rounded up. The game's own partitions
    /// come in one batch when the node registers, so the bots spread over them as one by one
    /// round the partitions would; the last one hosted takes what is left. A partition hosted
    /// later than the batch (a place founded after) gets what still waits.
    pub(crate) fn seat_waiting_bots(&mut self, key: Key) {
        if self.waiting_bots == 0 || !takes_bots(&self.hosted[key]) {
            return;
        }
        let expected = 1 + self.building.iter().filter(|b| !b.on_demand).count() as u32;
        let seated = self.waiting_bots.div_ceil(expected);
        let first = self.bots - self.waiting_bots;
        for k in first..first + seated {
            self.hosted[key].authority.join_bot(self.seed.wrapping_add(k as u64), self.bot_link);
        }
        self.waiting_bots -= seated;
        println!(
            "integra-server: {seated} bots seated in `{}` ({} still waiting)",
            self.hosted[key].name, self.waiting_bots
        );
    }

    /// Take `bound` into the hosted partition `key`, now.
    pub(crate) fn serve(&mut self, key: Key, bound: Bound) {
        match bound {
            Bound::Visit { from, actor, asker } => self.arrive(from, actor, key, asker, true),
            // One that left meanwhile (or moved on) is nobody's to move.
            Bound::Departure { from, actor, arrival } => _ = self.relocate(from, actor, key, arrival),
            Bound::Join { seat, reply } => {
                if reply.is_closed() || seat.states.is_closed() {
                    println!("integra-server: `{}` left before `{}` was ready", seat.who.name, self.hosted[key].name);
                } else if self.hosted[key].unhosting.is_some() {
                    let _ = reply.send(Err(NotSeated::Refused(Refusal::Full, MOVED.into())));
                } else {
                    let joined = self.seat(key, *seat);
                    self.reply(reply, Ok(joined));
                }
            }
            Bound::Admit { traveller, reply } => self.admit(key, traveller, reply),
        }
    }

    /// Tell everyone in `waiting` that the partition they waited for will not be hosted, and
    /// `why`: an actor the rules sent there stays where it is.
    pub(crate) fn fail(&mut self, waiting: Vec<Bound>, why: &str) {
        for bound in waiting {
            match bound {
                Bound::Visit { from, asker, .. } => {
                    let Some(tick) = self.hosted.get(from).map(|h| h.authority.partition().tick()) else { continue };
                    self.answer(asker, from, tick, Err((422, why.to_string())));
                }
                Bound::Departure { .. } => {}
                Bound::Join { reply, .. } => _ = reply.send(Err(NotSeated::Refused(Refusal::Full, why.to_string()))),
                Bound::Admit { reply, .. } => _ = reply.send(PeerReply::NotAdmitted(why.to_string())),
            }
        }
    }
}
