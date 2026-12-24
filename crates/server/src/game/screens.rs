//! Episodes and the screenings that show them, to this node's players and to other nodes'.
//!
//! **Listing.** What there is to watch is the whole fleet's: every node tells the control plane
//! what it shows (`ControlRequest::Showing`: its live episodes and the ones it keeps, as that
//! changes), and a listing asks the control plane for all of it ([`ToFleet::Episodes`]; its own
//! catalogue when the control plane cannot be asked). Each episode is named by a key of the
//! fleet's ([`fleet_key`]: the node showing it and the node's own key for it), which is what a
//! client watches by.
//!
//! **Watching.** An episode screened here is watched as always ([`Server::watch_here`]). One
//! another node shows is watched through that node ([`Server::watch_there`]): this node asks it
//! to screen the episode for the watcher (with the side `Observed::spectator` gives the watcher
//! where it stands, here), and what the screening publishes comes back over the peer link into
//! the watcher's session (`fleet::relay`), its actor standing still here meanwhile; `Started`
//! reaches the client from there, `Ended` from here. Whether the watcher may still watch from
//! where it stands is checked here, as for any watcher.
//!
//! **Screening for other nodes.** A watcher of another node ([`Remote`], known to its screening
//! by an id with [`REMOTE`] set) is a `screenings::Watcher` whose session nobody's socket drains:
//! the relay does, and sends it on. It counts among an episode's watchers (`Watched` to the
//! participants, who are here), hears whom it may see through as fighters join, and is let go when
//! its episode (and the tail) is over, its node stops watching, or its node cannot be reached.

use super::*;
use integra_cluster::Shown;
use integra_protocol::Listed;

/// Set in the id a screening knows a watcher of another node by (`Server::remote`); a session's
/// id never has it.
pub(crate) const REMOTE: u64 = 1 << 63;

/// The fleet's key for the episode node `node` shows as `key` (a node's own keys count up from
/// one; node numbers do too).
pub(crate) fn fleet_key(node: u64, key: u64) -> u64 {
    node << 32 | key
}

/// The node showing an episode of fleet key `key`, and its own key for it.
fn split_key(key: u64) -> (u64, u64) {
    (key >> 32, key & 0xffff_ffff)
}

/// Who a watcher of `side` may see through, live: the participants of its side if any takes
/// part, else every one (watching from afar tells a fighter nothing of their own).
pub(crate) fn followable(participants: &[integra_kernel::Participant], side: u64) -> Vec<ActorId> {
    let own: Vec<ActorId> = participants.iter().filter(|p| p.side == side).map(|p| p.actor).collect();
    if own.is_empty() { participants.iter().map(|p| p.actor).collect() } else { own }
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// This node's number in the fleet (0 before it is registered).
    fn my_node(&self) -> u64 {
        self.me.as_ref().map_or(0, |me| me.node.0)
    }

    /// Every [`EPISODES_EVERY`] ticks (each partition at its own), the episodes going on: kept
    /// ones that ended written with their run, live watchers told whom they may see through as
    /// fighters join and that their episode ended, participants how many watch them.
    pub(crate) fn episodes(&mut self, ticks: u64) {
        let now = unix_now();
        for index in self.hosted.keys() {
            if !(ticks + index.0).is_multiple_of(EPISODES_EVERY) {
                continue;
            }
            let hosted = &self.hosted[index];
            let world = hosted.authority.partition().world();
            let run = hosted.recorder.as_ref().and_then(Recording::dir).map(Path::to_path_buf);
            let ended_with: BTreeMap<u64, Vec<ActorId>> = self
                .catalogue
                .live
                .values()
                .filter(|l| l.partition == index)
                .map(|l| (l.key, l.participants.iter().map(|p| p.actor).collect()))
                .collect();
            let episodes = G::episodes(world);
            let going_on: BTreeSet<u64> = episodes.iter().map(|e| e.id).collect();
            let (changes, kept) =
                self.catalogue.update(index, &hosted.name, episodes, world.tick(), now, G::TICK_HZ, run.as_deref());
            let hosted = &mut self.hosted[index];
            for episode in kept {
                let line = serde_json::to_string(&episode).expect("an episode is JSON");
                let chronicle = hosted.chronicle.take(episode.id);
                if let Some(recorder) = hosted.recorder.as_mut() {
                    recorder.episode(episode.id, line, chronicle);
                }
            }
            hosted.chronicle.retain(|id| going_on.contains(&id));
            if !changes.joined.is_empty() || !changes.ended.is_empty() {
                self.shown_changed = true;
            }
            for key in changes.joined {
                self.followable_changed(key);
                self.tell_watched(key);
            }
            for (key, at, _) in changes.ended {
                if let Some(screen) = self.live_screens.get(&index) {
                    let _ = screen.tx.try_send(ToScreen::Ended { key, at });
                }
                for actor in ended_with.get(&key).into_iter().flatten() {
                    self.tell_actor(index, *actor, ServerMsg::Watched { watchers: 0 });
                }
            }
        }
    }

    /// What this node shows, for the control plane (`ControlRequest::Showing`), once it changed.
    pub(crate) fn shown(&mut self) -> Option<Vec<Shown>> {
        if !self.shown_changed {
            return None;
        }
        self.shown_changed = false;
        Some(self.catalogue.shown(
            |key| self.hosted.get(key).map(|h| (h.name.clone(), h.authority.partition().tick())),
            G::TICK_HZ,
            |key| self.watchers_of(key),
        ))
    }

    /// What `session` asks about watching episodes.
    pub(crate) fn screen(&mut self, id: u64, ask: ScreenAsk) {
        let Some(session) = self.sessions.get(&id) else { return };
        let watching = session.screening.as_ref().map(|w| (w.key, w.live, w.side, w.remote));
        match ask {
            ScreenAsk::List => {
                // The fleet's episodes, from the control plane; this node's own until it is in
                // a fleet.
                if self.me.is_none() || !self.to_fleet(ToFleet::Episodes { session: id }) {
                    let listing = self.listing_for(id, None);
                    self.tell(id, listing);
                }
            }
            ScreenAsk::Watch { key } => self.watch(id, key),
            ScreenAsk::Follow { .. } | ScreenAsk::Play { .. } | ScreenAsk::Seek { .. }
                if watching.is_some_and(|(_, _, _, remote)| remote.is_some()) =>
            {
                let (peer, watch) = watching.and_then(|(_, _, _, remote)| remote).expect("checked above");
                self.to_fleet(ToFleet::Screen { peer, watch, ask });
            }
            ScreenAsk::Follow { actor } => match watching {
                Some((key, Some(index), side, _)) => {
                    let allowed = self.catalogue.live.get(&key).map(|l| followable(&l.participants, side));
                    if allowed.is_some_and(|a| a.contains(&actor))
                        && let Some(screen) = self.live_screens.get(&index)
                    {
                        let _ = screen.tx.try_send(ToScreen::Follow { session: id, actor });
                    }
                }
                Some((_, None, _, _)) => {
                    if let Some(screen) = self.replays.get(&id) {
                        let _ = screen.tx.try_send(ToScreen::Follow { session: id, actor });
                    }
                }
                None => {}
            },
            ScreenAsk::Play { speed } => {
                if let Some(screen) = self.replays.get(&id) {
                    let _ = screen.tx.try_send(ToScreen::Play(speed));
                }
            }
            ScreenAsk::Seek { tick } => {
                if let Some(screen) = self.replays.get(&id) {
                    let _ = screen.tx.try_send(ToScreen::Seek(tick));
                }
            }
            ScreenAsk::Stop => self.stop_watching(id, Some("You stopped watching".into())),
        }
    }

    /// The control plane listed the fleet's episodes for `session` (or could not): its listing.
    pub(crate) fn fleet_listed(&mut self, id: u64, episodes: Result<Vec<FleetEpisode>, String>) {
        if !self.sessions.contains_key(&id) {
            return;
        }
        let listing = match episodes {
            Ok(episodes) => {
                self.fleet_episodes = episodes;
                self.listing_for(id, Some(&self.fleet_episodes))
            }
            Err(why) => {
                eprintln!("integra-server: the fleet's episodes could not be listed: {why}");
                self.listing_for(id, None)
            }
        };
        self.tell(id, listing);
    }

    /// The episodes `session` may watch (the fleet's, or this node's own with `None`), and
    /// whether it may from where its actor stands.
    pub(crate) fn listing_for(&self, id: u64, fleet: Option<&[FleetEpisode]>) -> ServerMsg {
        let session = &self.sessions[&id];
        let world = self.hosted[session.partition].authority.partition().world();
        let (side, why) = match G::spectator(world, session.actor) {
            Ok(side) => (Some(side), String::new()),
            Err(why) => (None, why),
        };
        let episodes = match fleet {
            Some(fleet) => {
                let now = unix_now();
                fleet
                    .iter()
                    .map(|e| Listed {
                        key: fleet_key(e.node.0, e.episode.key),
                        partition: e.episode.partition.clone(),
                        live: e.episode.live,
                        began: e.episode.began,
                        seconds: if e.episode.live {
                            now.saturating_sub(e.episode.began) as u32
                        } else {
                            e.episode.seconds
                        },
                        participants: e.episode.participants.clone(),
                        notable: e.episode.notable,
                        about: e.episode.about.clone(),
                        watchers: e.episode.watchers,
                    })
                    .collect()
            }
            None => {
                let node = self.my_node();
                self.catalogue
                    .listing(
                        |key| self.hosted.get(key).map(|h| (h.name.clone(), h.authority.partition().tick())),
                        G::TICK_HZ,
                        |key| self.watchers_of(key),
                    )
                    .into_iter()
                    .map(|listed| Listed { key: fleet_key(node, listed.key), ..listed })
                    .collect()
            }
        };
        ServerMsg::Episodes { episodes, side, why }
    }

    /// How many watch the episode this node shows as `key`: sessions here and other nodes'
    /// watchers.
    pub(crate) fn watchers_of(&self, key: u64) -> u32 {
        let here = self.sessions.values().filter(|s| s.screening.as_ref().is_some_and(|w| w.key == key)).count();
        let there = self.remote.values().filter(|r| r.key == key).count();
        (here + there) as u32
    }

    /// Start `session` watching the episode of fleet key `key`: here, or through the node
    /// showing it.
    pub(crate) fn watch(&mut self, id: u64, key: u64) {
        let session = &self.sessions[&id];
        let world = self.hosted[session.partition].authority.partition().world();
        let side = match G::spectator(world, session.actor) {
            Ok(side) => side,
            Err(why) => return self.tell(id, ServerMsg::Screening(Screening::Refused { why })),
        };
        // Whatever it watched, it watches this instead: `Started` begins anew.
        self.stop_watching(id, None);
        let (node, own) = split_key(key);
        if node == self.my_node() {
            self.watch_here(id, own, key, side);
        } else {
            self.watch_there(id, node, own, key, side);
        }
    }

    /// Start `session` watching the episode this node shows as `key` (listed as `shown`): live
    /// from its partition's screening (started for it if need be), or a replay of its own.
    fn watch_here(&mut self, id: u64, key: u64, shown: u64, side: u64) {
        let watching = G::watching();
        if let Some(live) = self.catalogue.live.get(&key) {
            let index = live.partition;
            let followable = followable(&live.participants, side);
            let started = self.started_live(shown, live, &watching, followable.clone());
            if let Err(why) = self.screen_live(index) {
                return self.tell(id, ServerMsg::Screening(Screening::Refused { why }));
            }
            let (watcher, gate) = self.watcher(id, key, followable.first().copied(), followable);
            if !self.begin(id, started) {
                return;
            }
            let screen = self.live_screens.get_mut(&index).expect("started above");
            screen.watchers.push(id);
            let watch = Watch { key, live: Some(index), gate, side, remote: None };
            self.sessions.get_mut(&id).expect("looked up above").screening = Some(watch);
            if screen.tx.try_send(ToScreen::Watch(Box::new(watcher))).is_err() {
                return self.lose_screen(index, "The screening fell behind");
            }
            self.shown_changed = true;
            self.tell_watched(key);
        } else if let Some(kept) = self.catalogue.past.iter().find(|k| k.key == key).cloned() {
            let (started, from, to, followable) = self.started_replay(shown, &kept, &watching);
            let (watcher, gate) = self.watcher(id, key, followable.first().copied(), followable.clone());
            if !self.begin(id, started) {
                return;
            }
            self.sessions.get_mut(&id).expect("looked up above").screening =
                Some(Watch { key, live: None, gate, side, remote: None });
            let every = self.state_interval();
            match screenings::replay::<G>(kept.run, from, to, every, followable, watcher, self.report.clone()) {
                Ok(screen) => {
                    self.replays.insert(id, screen);
                    self.shown_changed = true;
                }
                Err(e) => self.stop_watching(id, Some(format!("This replay cannot be shown: {e}"))),
            }
        } else {
            let why = "That battle is no longer there to watch".to_string();
            self.tell(id, ServerMsg::Screening(Screening::Refused { why }));
        }
    }

    /// Start `session` watching the episode node `node` shows as `key` (listed as `shown`),
    /// through that node (see the module docs): asked of it by the fleet, which puts what comes
    /// back into the session; [`Server::watching`] hears whether it started.
    fn watch_there(&mut self, id: u64, node: u64, key: u64, shown: u64, side: u64) {
        let Some(peer) = self.fleet_episodes.iter().find(|e| e.node.0 == node && e.episode.key == key).map(|e| e.peer)
        else {
            let why = "That battle is no longer there to watch".to_string();
            return self.tell(id, ServerMsg::Screening(Screening::Refused { why }));
        };
        self.next_watch += 1;
        let watch = self.next_watch;
        let gate = Arc::new(Mutex::new(true));
        let session = self.sessions.get_mut(&id).expect("looked up above");
        session.screening = Some(Watch { key: shown, live: None, gate: gate.clone(), side, remote: Some((peer, watch)) });
        let sink = Sink {
            session: id,
            states: session.states.clone(),
            content: session.content.clone(),
            controls: session.controls.clone(),
            gate,
            started: false,
            early: Vec::new(),
            decoder: Default::default(),
            heard: Instant::now(),
        };
        if !self.to_fleet(ToFleet::Watch { session: id, watch, peer, key, side, sink }) {
            self.stop_watching(id, None);
            let why = "The screening could not be asked for: try again in a moment".to_string();
            self.tell(id, ServerMsg::Screening(Screening::Refused { why }));
        }
    }

    /// Whether the screening `session` asked another node for as `watch` started (its client
    /// heard `Started` from the fleet), or why not.
    pub(crate) fn watching(&mut self, id: u64, watch: u64, result: Result<(), String>) {
        let Some(session) = self.sessions.get_mut(&id) else { return };
        if !session.screening.as_ref().is_some_and(|w| w.remote.is_some_and(|(_, n)| n == watch)) {
            return;
        }
        if let Err(why) = result {
            let watch = session.screening.take().expect("checked above");
            *watch.gate.lock().unwrap() = false;
            self.tell(id, ServerMsg::Screening(Screening::Refused { why }));
        }
    }

    /// The node screening for `session`'s `watch` says the watch is over (or went silent).
    pub(crate) fn screen_over(&mut self, id: u64, watch: u64, why: String) {
        let Some(session) = self.sessions.get(&id) else { return };
        if session.screening.as_ref().is_some_and(|w| w.remote.is_some_and(|(_, n)| n == watch)) {
            self.stop_watching(id, Some(why));
        }
    }

    /// Node `from` asks this one to screen the episode it shows as `key` for a watcher of `side`
    /// it knows as `watch`: the screening (started if need be) takes a [`Remote`] watcher whose
    /// output the fleet relays there; `reply` hears whether it runs (see the module docs).
    pub(crate) fn watch_for(&mut self, from: SocketAddr, watch: u64, key: u64, side: u64, reply: oneshot::Sender<PeerReply>) {
        // The same watch asked twice (its node asking again): the first is over.
        if let Some(rid) = self.remote_id(from, watch) {
            self.stop_remote(rid, None);
        }
        let watching = G::watching();
        let shown = fleet_key(self.my_node(), key);
        self.next_remote += 1;
        let rid = REMOTE | self.next_remote;
        let (states, states_rx) = States::channel();
        let (content, content_rx, signals_rx) = ContentOut::channel();
        let (controls, controls_rx) = channel(crate::net::CONTROLS);
        let gate = Arc::new(Mutex::new(true));
        let watcher = |through: Option<ActorId>, followable: Vec<ActorId>| Watcher {
            session: rid,
            key,
            states: Arc::new(states),
            content,
            controls: controls.clone(),
            gate: gate.clone(),
            known: Known::default(),
            through,
            followable,
            until: None,
            following: None,
            view: ViewCache::default(),
        };
        let relayed = Relayed { states: states_rx, content: content_rx, signals: signals_rx, controls: controls_rx };
        let (started, live) = if let Some(live) = self.catalogue.live.get(&key) {
            let index = live.partition;
            let followable = followable(&live.participants, side);
            let started = self.started_live(shown, live, &watching, followable.clone());
            if let Err(why) = self.screen_live(index) {
                let _ = reply.send(PeerReply::NotWatching(why));
                return;
            }
            let watcher = watcher(followable.first().copied(), followable);
            let screen = self.live_screens.get_mut(&index).expect("started above");
            screen.watchers.push(rid);
            if screen.tx.try_send(ToScreen::Watch(Box::new(watcher))).is_err() {
                let _ = reply.send(PeerReply::NotWatching("The screening fell behind".into()));
                return self.lose_screen(index, "The screening fell behind");
            }
            (started, Some(index))
        } else if let Some(kept) = self.catalogue.past.iter().find(|k| k.key == key).cloned() {
            let (started, from_tick, to, followable) = self.started_replay(shown, &kept, &watching);
            let watcher = watcher(followable.first().copied(), followable.clone());
            let every = self.state_interval();
            match screenings::replay::<G>(kept.run, from_tick, to, every, followable, watcher, self.report.clone()) {
                Ok(screen) => {
                    self.replays.insert(rid, screen);
                }
                Err(e) => {
                    let _ = reply.send(PeerReply::NotWatching(format!("This replay cannot be shown: {e}")));
                    return;
                }
            }
            (started, None)
        } else {
            let _ = reply.send(PeerReply::NotWatching("That battle is no longer there to watch".into()));
            return;
        };
        self.remote.insert(rid, Remote { from, watch, key, live, gate, side, controls });
        self.to_fleet(ToFleet::Relay { peer: from, watch, rid, from: relayed });
        let _ = reply.send(PeerReply::Watching(started));
        self.shown_changed = true;
        self.tell_watched(key);
    }

    /// The id the screenings know the watcher of `watch` on node `from` by, if it watches.
    fn remote_id(&self, from: SocketAddr, watch: u64) -> Option<u64> {
        self.remote.iter().find(|(_, r)| r.from == from && r.watch == watch).map(|(rid, _)| *rid)
    }

    /// What the watcher of `watch` on node `from` asks of its screening here.
    pub(crate) fn screen_for(&mut self, from: SocketAddr, watch: u64, ask: ScreenAsk) {
        let Some(rid) = self.remote_id(from, watch) else { return };
        let remote = &self.remote[&rid];
        match ask {
            ScreenAsk::Follow { actor } => match remote.live {
                Some(index) => {
                    let allowed = self.catalogue.live.get(&remote.key).map(|l| followable(&l.participants, remote.side));
                    if allowed.is_some_and(|a| a.contains(&actor))
                        && let Some(screen) = self.live_screens.get(&index)
                    {
                        let _ = screen.tx.try_send(ToScreen::Follow { session: rid, actor });
                    }
                }
                None => {
                    if let Some(screen) = self.replays.get(&rid) {
                        let _ = screen.tx.try_send(ToScreen::Follow { session: rid, actor });
                    }
                }
            },
            ScreenAsk::Play { speed } => {
                if let Some(screen) = self.replays.get(&rid) {
                    let _ = screen.tx.try_send(ToScreen::Play(speed));
                }
            }
            ScreenAsk::Seek { tick } => {
                if let Some(screen) = self.replays.get(&rid) {
                    let _ = screen.tx.try_send(ToScreen::Seek(tick));
                }
            }
            ScreenAsk::List | ScreenAsk::Watch { .. } | ScreenAsk::Stop => {}
        }
    }

    /// The watcher of `watch` on node `from` stopped watching.
    pub(crate) fn unwatch_for(&mut self, from: SocketAddr, watch: u64) {
        if let Some(rid) = self.remote_id(from, watch) {
            self.stop_remote(rid, None);
        }
    }

    /// Remote watcher `rid` is let go: its screening fills its session no more; its node is told
    /// `why`, unless it stopped watching itself.
    pub(crate) fn stop_remote(&mut self, rid: u64, why: Option<String>) {
        let Some(remote) = self.remote.remove(&rid) else { return };
        *remote.gate.lock().unwrap() = false;
        match remote.live {
            Some(index) => {
                if let Some(screen) = self.live_screens.get_mut(&index) {
                    let _ = screen.tx.try_send(ToScreen::Unwatch(rid));
                    screen.watchers.retain(|s| *s != rid);
                    if screen.watchers.is_empty() {
                        self.live_screens.remove(&index);
                    }
                }
                self.tell_watched(remote.key);
            }
            None => {
                self.replays.remove(&rid);
            }
        }
        self.shown_changed = true;
        if let Some(why) = why {
            self.to_fleet(ToFleet::ScreenOver { peer: remote.from, watch: remote.watch, why });
        }
    }

    /// Every remote watcher is let go, told `why`.
    pub(crate) fn stop_remotes(&mut self, why: &str) {
        let rids: Vec<u64> = self.remote.keys().copied().collect();
        for rid in rids {
            self.stop_remote(rid, Some(why.to_string()));
        }
    }

    /// What a watcher of live episode `live` (listed as `shown`) is told first.
    fn started_live(
        &self,
        shown: u64,
        live: &crate::episodes::Live,
        watching: &integra_kernel::Watching,
        followable: Vec<ActorId>,
    ) -> Screening {
        let hz = G::TICK_HZ.max(1) as u64;
        Screening::Started {
            key: shown,
            partition: self.hosted[live.partition].name.clone(),
            live: true,
            delay_ms: (watching.delay * 1000 / hz) as u32,
            from: live.episode.started,
            to: None,
            participants: live.participants.clone(),
            followable,
        }
    }

    /// What a watcher of the replay of `kept` (listed as `shown`) is told first, the ticks the
    /// replay shows, and whom it may follow.
    fn started_replay(
        &self,
        shown: u64,
        kept: &crate::episodes::Kept,
        watching: &integra_kernel::Watching,
    ) -> (Screening, u64, u64, Vec<ActorId>) {
        let from = kept.started.saturating_sub(watching.lead);
        let to = kept.ended + watching.tail;
        let followable: Vec<ActorId> = kept.participants.iter().map(|p| p.actor).collect();
        let started = Screening::Started {
            key: shown,
            partition: kept.partition.clone(),
            live: false,
            delay_ms: 0,
            from,
            to: Some(to),
            participants: kept.participants.clone(),
            followable: followable.clone(),
        };
        (started, from, to, followable)
    }

    /// The live screening of hosted partition `index`, started if it is not running.
    fn screen_live(&mut self, index: Key) -> Result<(), String> {
        if self.live_screens.contains_key(&index) {
            return Ok(());
        }
        let watching = G::watching();
        let Some((snapshot, inputs)) = self.hosted[index].history.start() else {
            return Err("This battle cannot be watched yet: try again in a moment".into());
        };
        let name = &self.hosted[index].name;
        let every = self.state_every.max(1) as u64;
        let screen =
            screenings::live::<G>(name, snapshot, inputs, watching.delay, watching.tail, every, self.report.clone())
                .map_err(|e| format!("The screening could not start: {e}"))?;
        self.live_screens.insert(index, screen);
        Ok(())
    }

    /// How often a client is sent a state (`Config::state_every` ticks), in real time: what a
    /// replay keeps to as well, at any speed.
    pub(crate) fn state_interval(&self) -> Duration {
        Duration::from_secs_f64(self.state_every.max(1) as f64 / G::TICK_HZ.max(1) as f64)
    }

    /// What a screening holds of `session` to fill its states: its slot, its content queue (and
    /// what it has been sent), and a gate of its own.
    pub(crate) fn watcher(
        &self,
        id: u64,
        key: u64,
        through: Option<ActorId>,
        followable: Vec<ActorId>,
    ) -> (Watcher, Arc<Mutex<bool>>) {
        let session = &self.sessions[&id];
        let gate = Arc::new(Mutex::new(true));
        let watcher = Watcher {
            session: id,
            key,
            states: session.states.clone(),
            content: session.content.clone(),
            controls: session.controls.clone(),
            gate: gate.clone(),
            known: session.known.fork(),
            through,
            followable,
            until: None,
            following: None,
            view: ViewCache::default(),
        };
        (watcher, gate)
    }

    /// Tell `session` its states are an episode's from now on (as a move does: the writer starts
    /// a new baseline). False if it could not be told (it is kicked).
    pub(crate) fn begin(&mut self, id: u64, started: Screening) -> bool {
        let session = &self.sessions[&id];
        session.states.clear();
        if session.controls.try_send(Control::World(ServerMsg::Screening(started))).is_err() {
            session.kick.kick(Refusal::Misbehaved, "control queue is full");
            return false;
        }
        true
    }

    /// Stop `session` watching, if it does: its screening may fill its states no more (the node
    /// screening for it hears). Told `why` (and given its own world's states again) unless it is
    /// going elsewhere anyway.
    pub(crate) fn stop_watching(&mut self, id: u64, why: Option<String>) {
        let Some(watch) = self.sessions.get_mut(&id).and_then(|s| s.screening.take()) else { return };
        *watch.gate.lock().unwrap() = false;
        match (watch.remote, watch.live) {
            (Some((peer, remote)), _) => {
                self.to_fleet(ToFleet::Unwatch { peer, watch: remote });
            }
            (None, Some(index)) => {
                if let Some(screen) = self.live_screens.get_mut(&index) {
                    let _ = screen.tx.try_send(ToScreen::Unwatch(id));
                    screen.watchers.retain(|s| *s != id);
                    if screen.watchers.is_empty() {
                        // Its thread ends with its inbox.
                        self.live_screens.remove(&index);
                    }
                }
                self.shown_changed = true;
                self.tell_watched(watch.key);
            }
            (None, None) => {
                self.replays.remove(&id);
                self.shown_changed = true;
            }
        }
        let Some(why) = why else { return };
        let session = self.sessions.get_mut(&id).expect("watched above");
        session.states.clear();
        session.known.recheck();
        // What happened at home while it watched was not for it.
        session.signals_from = self.hosted[session.partition].authority.partition().tick();
        if session.controls.try_send(Control::World(ServerMsg::Screening(Screening::Ended { why }))).is_err() {
            session.kick.kick(Refusal::Misbehaved, "control queue is full");
        }
    }

    /// A live screening that cannot go on: everyone watching it, here or from another node, is
    /// told `why`.
    pub(crate) fn lose_screen(&mut self, index: Key, why: &str) {
        let Some(screen) = self.live_screens.remove(&index) else { return };
        for id in screen.watchers {
            if id & REMOTE != 0 {
                self.stop_remote(id, Some(why.to_string()));
            } else {
                self.stop_watching(id, Some(why.to_string()));
            }
        }
    }

    /// Those watching who may no longer from where they stand stop (`Observed::spectator`).
    pub(crate) fn check_spectators(&mut self) {
        let refused: Vec<(u64, String)> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.screening.is_some())
            .filter_map(|(id, s)| {
                let world = self.hosted[s.partition].authority.partition().world();
                G::spectator(world, s.actor).err().map(|why| (*id, why))
            })
            .collect();
        for (id, why) in refused {
            self.stop_watching(id, Some(why));
        }
    }

    /// Someone joined live episode `key`: its watchers, here and on other nodes, are told whom
    /// they may see through now.
    pub(crate) fn followable_changed(&mut self, key: u64) {
        let Some(live) = self.catalogue.live.get(&key) else { return };
        let Some(screen) = self.live_screens.get(&live.partition) else { return };
        for (&id, session) in &self.sessions {
            let Some(watch) = session.screening.as_ref().filter(|w| w.key == key && w.remote.is_none()) else {
                continue;
            };
            let actors = followable(&live.participants, watch.side);
            let _ = screen.tx.try_send(ToScreen::Followable { session: id, actors: actors.clone() });
            let _ = session.controls.try_send(Control::Message(ServerMsg::Screening(Screening::Followable(actors))));
        }
        for (&rid, remote) in self.remote.iter().filter(|(_, r)| r.key == key) {
            let actors = followable(&live.participants, remote.side);
            let _ = screen.tx.try_send(ToScreen::Followable { session: rid, actors: actors.clone() });
            let _ = remote.controls.try_send(Control::Message(ServerMsg::Screening(Screening::Followable(actors))));
        }
    }

    /// The participants of live episode `key` hear how many watch it.
    pub(crate) fn tell_watched(&self, key: u64) {
        let Some(live) = self.catalogue.live.get(&key) else { return };
        let watchers = self.watchers_of(key);
        for p in &live.participants {
            self.tell_actor(live.partition, p.actor, ServerMsg::Watched { watchers });
        }
    }

    /// A message for the session playing `actor` in hosted partition `index`, if one does.
    pub(crate) fn tell_actor(&self, index: Key, actor: ActorId, message: ServerMsg) {
        if let Some(session) = self.sessions.values().find(|s| s.partition == index && s.actor == actor) {
            let _ = session.controls.try_send(Control::Message(message));
        }
    }

    /// A message for `session` (dropped if its control queue is full: it will ask again).
    pub(crate) fn tell(&self, id: u64, message: ServerMsg) {
        if let Some(session) = self.sessions.get(&id) {
            let _ = session.controls.try_send(Control::Message(message));
        }
    }
}
