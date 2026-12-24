//! The directory: the nodes of the fleet, every partition hosted (or to be) and where, which
//! identity is at home where, what each place lists and who is in it, the episodes each node
//! shows; and the decisions made from it alone (where a signing-in character goes, which node a
//! partition goes to, which region a place should be in).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use integra_cluster::{
    ControlPush, Epoch, FleetEpisode, Founding, Load, Location, NodeId, NodeInfo, PartitionKind, PartitionSpec, Region,
    Routed, Shown,
};
use integra_protocol::Refusal;
use serde_json::{Value, json};
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;

/// How many players in a place make it as lively as any for a newcomer seated there
/// ([`Directory::busiest`]).
pub(crate) const BUSY: u32 = 8;

/// A node of the fleet, as long as it beats.
pub(crate) struct Node {
    pub info: NodeInfo,
    pub region: u16,
    pub load: Load,
    pub beat: Instant,
    /// Where its pushes go, once the link layer attached it ([`Node::attach`]).
    pub sender: Option<Sender<ControlPush>>,
    /// The pushes that wait, in order: until it is attached (and while it is detached), and while
    /// its link has no room. A task takes those to the link as it has ([`Node::push`]).
    pub queued: Arc<Mutex<VecDeque<ControlPush>>>,
    /// It is stopping: it gave a durable partition back (`ControlRequest::Unhosted`), and is
    /// given nothing more ([`Directory::pick`] passes it over) for as long as it is registered.
    pub leaving: bool,
    /// The episodes it shows, as it last said (`ControlRequest::Showing`).
    pub showing: Vec<Shown>,
}

impl Node {
    fn has_room(&self) -> bool {
        self.load.players < self.info.capacity
    }

    /// Its pushes go down `sender` from now on, those that wait first.
    pub fn attach(&mut self, sender: Sender<ControlPush>) {
        self.sender = Some(sender);
        // A queue of its own: a task still at the one before finds nothing left to take.
        let queued = std::mem::take(&mut self.queued);
        for push in std::mem::take(&mut *lock(&queued)) {
            self.push(push);
        }
    }

    /// Tell it `push`, after everything it was told before.
    pub fn push(&mut self, push: ControlPush) {
        let mut queued = lock(&self.queued);
        let Some(sender) = self.sender.as_ref().filter(|_| queued.is_empty()) else {
            queued.push_back(push);
            return;
        };
        match sender.try_send(push) {
            Ok(()) => {}
            // A full link is not waited for here: the push follows as soon as there is room, and
            // those after it behind it.
            Err(TrySendError::Full(push)) => {
                queued.push_back(push);
                let (sender, queued) = (sender.clone(), self.queued.clone());
                tokio::runtime::Handle::current().spawn(async move {
                    while let Ok(room) = sender.reserve().await {
                        let mut queued = lock(&queued);
                        if let Some(push) = queued.pop_front() {
                            room.send(push);
                        }
                        if queued.is_empty() {
                            break;
                        }
                    }
                });
            }
            Err(TrySendError::Closed(push)) => {
                queued.push_back(push);
                drop(queued);
                self.sender = None;
            }
        }
    }

    /// Push `push` only if its link has room for it now: what may be lost (words) never waits,
    /// so it never holds up what may not ([`Node::push`]). False: it was dropped.
    pub fn offer(&mut self, push: ControlPush) -> bool {
        let Some(sender) = self.sender.as_ref().filter(|_| lock(&self.queued).is_empty()) else { return false };
        match sender.try_send(push) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => false,
            Err(TrySendError::Closed(_)) => {
                self.sender = None;
                false
            }
        }
    }
}

fn lock(queued: &Mutex<VecDeque<ControlPush>>) -> MutexGuard<'_, VecDeque<ControlPush>> {
    queued.lock().expect("a node's pushes")
}

/// What a partition of the directory is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// One of the game's own.
    Game,
    /// A place players founded (or are founding: [`Part::founding`]).
    Founded,
    /// Hosted on demand: an instance or a visit.
    Instance { keep: bool },
}

pub(crate) struct Part {
    pub kind: Kind,
    pub level: String,
    pub seed: u64,
    pub region: u16,
    /// Its newest lease, and the node holding it (none while it waits for one).
    pub epoch: Epoch,
    pub node: Option<NodeId>,
    /// The node said it hosts it under `epoch`.
    pub hosted: bool,
    /// Being founded: not a place yet (not listed, nobody routed there) until it is hosted.
    pub founding: Option<Founding>,
    /// What it listed as when chartered, while it is being founded.
    pub charter_listing: Value,
    /// Its place in hosting order (game partitions first, then places in order of founding).
    pub order: u64,
    /// Every identity it calls home, ascending, as last reported.
    pub homes: Vec<u64>,
    pub listing: Value,
    /// How many newcomers it takes, as last reported: `None` until it reports, then `Some(None)`
    /// for none.
    pub vacancies: Option<Option<u32>>,
    /// Newcomers routed here since it last reported.
    pub routed: u32,
    /// How many players are in it, as last reported.
    pub present: u32,
    /// The region most of those it calls home play from, when that is not its own, and since
    /// when it has been so ([`Directory::drift`]).
    pub drift: Option<(u16, Instant)>,
    /// The region it is moving to: its holder was told to let it go, and it goes to a node there
    /// once it has (`ControlRequest::Unhosted`), or once its holder is lost. Kept until it is given
    /// to a node, so a holder that comes back with it is told again.
    pub moving: Option<u16>,
    /// Since when it has waited for a node, and until when it waits for the node that held its
    /// lease before the control plane started to register again.
    pub waiting: Instant,
    pub adopt_until: Option<Instant>,
}

impl Part {
    pub fn new(kind: Kind, level: String, seed: u64, region: u16, order: u64, now: Instant) -> Part {
        Part {
            kind,
            level,
            seed,
            region,
            epoch: Epoch(0),
            node: None,
            hosted: false,
            founding: None,
            charter_listing: Value::Null,
            order,
            homes: Vec::new(),
            listing: Value::Null,
            vacancies: None,
            routed: 0,
            present: 0,
            drift: None,
            moving: None,
            waiting: now,
            adopt_until: None,
        }
    }

    /// A place: one of the game's own or a place founded (hosted or waiting for a node), never
    /// one being founded nor an instance.
    pub fn is_place(&self) -> bool {
        matches!(self.kind, Kind::Game | Kind::Founded) && self.founding.is_none()
    }

    pub fn durable(&self) -> bool {
        self.is_place()
    }

    pub fn on_demand(&self) -> bool {
        matches!(self.kind, Kind::Instance { .. })
    }

    /// How many more newcomers it takes now, by its own last report less those routed since;
    /// `None` if it takes none (or never said).
    pub fn room(&self) -> Option<u32> {
        match self.vacancies? {
            Some(u32::MAX) => Some(u32::MAX),
            Some(vacancies) => Some(vacancies.saturating_sub(self.routed)).filter(|&v| v > 0),
            None => None,
        }
    }

    pub fn spec(&self, name: &str) -> PartitionSpec {
        let kind = match self.kind {
            Kind::Game => PartitionKind::Game,
            Kind::Founded => PartitionKind::Founded { founding: self.founding.clone() },
            Kind::Instance { keep } => PartitionKind::Instance { keep },
        };
        PartitionSpec { name: name.to_string(), level: self.level.clone(), seed: self.seed, kind, epoch: self.epoch }
    }
}

#[derive(Default)]
pub(crate) struct Directory {
    pub regions: Vec<Region>,
    pub nodes: BTreeMap<NodeId, Node>,
    pub next_node: u64,
    pub parts: BTreeMap<String, Part>,
    pub next_order: u64,
    /// The places that call each identity home (reverse of [`Part::homes`]).
    pub homes: HashMap<u64, BTreeSet<String>>,
    /// Every name a place was ever founded under.
    pub used: BTreeSet<String>,
}

impl Directory {
    /// Where `name` is hosted, if anywhere: nowhere while it moves (its holder is letting it go).
    pub fn location(&self, name: &str) -> Option<Location> {
        let part = self.parts.get(name).filter(|p| p.moving.is_none())?;
        let node = self.nodes.get(&part.node?)?;
        Some(Location {
            partition: name.to_string(),
            node: part.node?,
            epoch: part.epoch,
            url: node.info.url.clone(),
            peer: node.info.peer,
            region: node.region,
        })
    }

    pub fn push(&mut self, node: NodeId, push: ControlPush) {
        if let Some(node) = self.nodes.get_mut(&node) {
            node.push(push);
        }
    }

    pub fn push_all(&mut self, push: &ControlPush) {
        for node in self.nodes.values_mut() {
            node.push(push.clone());
        }
    }

    /// Partitions in hosting order.
    pub fn ordered(&self) -> Vec<(&String, &Part)> {
        let mut parts: Vec<(&String, &Part)> = self.parts.iter().collect();
        parts.sort_by_key(|(_, p)| p.order);
        parts
    }

    /// Keep `homes` as everything `name` calls home now.
    pub fn set_homes(&mut self, name: &str, homes: Vec<u64>) {
        let Some(part) = self.parts.get_mut(name) else { return };
        for identity in &part.homes {
            if let Some(set) = self.homes.get_mut(identity) {
                set.remove(name);
                if set.is_empty() {
                    self.homes.remove(identity);
                }
            }
        }
        for &identity in &homes {
            self.homes.entry(identity).or_default().insert(name.to_string());
        }
        part.homes = homes;
    }

    pub fn remove(&mut self, name: &str) -> Option<Part> {
        self.set_homes(name, Vec::new());
        self.parts.remove(name)
    }

    /// The region most of those place `name` calls home play from (`region_of` says which each
    /// plays from, none for one that never did), if any of them has played: the one with the most
    /// of them (the lowest number on a tie).
    pub fn followed(&self, name: &str, region_of: impl Fn(u64) -> Option<u16>) -> Option<u16> {
        let part = self.parts.get(name)?;
        let mut counts: BTreeMap<u16, usize> = BTreeMap::new();
        for identity in &part.homes {
            if let Some(region) = region_of(*identity).filter(|r| *r != 0) {
                *counts.entry(region).or_default() += 1;
            }
        }
        counts.into_iter().max_by_key(|&(region, count)| (count, std::cmp::Reverse(region))).map(|(r, _)| r)
    }

    /// Keep whether place `name` is in the region its people play from: `drift` holds the region
    /// most of them play from and since when it has not been the place's own, none while it is
    /// (or nobody's region is known). A drift to a region other than the one noted starts afresh.
    pub fn drift(&mut self, name: &str, region_of: impl Fn(u64) -> Option<u16>, now: Instant) {
        let followed = self.followed(name, region_of);
        let Some(part) = self.parts.get_mut(name) else { return };
        part.drift = match followed {
            Some(region) if region != part.region => match part.drift {
                Some((noted, since)) if noted == region => Some((noted, since)),
                _ => Some((region, now)),
            },
            _ => None,
        };
    }

    /// Every episode the nodes show, each node's in the order it gave them (live first).
    pub fn episodes(&self) -> Vec<FleetEpisode> {
        self.nodes
            .iter()
            .flat_map(|(id, node)| {
                node.showing
                    .iter()
                    .map(|episode| FleetEpisode { node: *id, peer: node.info.peer, episode: episode.clone() })
            })
            .collect()
    }

    /// The places that call `identity` home, in hosting order, held instances (`on_demand`) or
    /// places.
    fn homes_of(&self, identity: u64, on_demand: bool) -> Vec<&str> {
        let mut homes: Vec<(&str, u64)> = self
            .homes
            .get(&identity)
            .into_iter()
            .flatten()
            .filter_map(|name| self.parts.get_key_value(name))
            .filter(|(_, p)| p.on_demand() == on_demand && (on_demand || p.is_place()))
            .map(|(name, p)| (name.as_str(), p.order))
            .collect();
        homes.sort_by_key(|&(_, order)| order);
        homes.into_iter().map(|(name, _)| name).collect()
    }

    /// The place `identity` lives in, if any.
    pub fn home(&self, identity: u64) -> Option<String> {
        self.homes_of(identity, false).first().map(|s| s.to_string())
    }

    /// The instance that holds `identity` (a match it still holds a place in), if any.
    pub fn held(&self, identity: u64) -> Option<String> {
        self.homes_of(identity, true).first().map(|s| s.to_string())
    }

    /// Where a signing-in `identity` plays: an instance that calls it home (a match it still holds
    /// a place in: back into it, ahead of anywhere else); else the place that calls it home (the
    /// first, if several do); else `wanted`, if it is a place with room left and none of `kin` (its
    /// account's other characters) is at home there. Else, where players found places (`founds`),
    /// the place it asked to found (`found`); one to be seated where the control plane sees fit
    /// (`settle`) the busiest place with room ([`Directory::busiest`]), else a spare place founded
    /// for it ([`Routed::Found`], founding with an empty request); anyone else nowhere until it
    /// chooses ([`Routed::PlaceNeeded`], saying why `wanted` would not do). Elsewhere, the place
    /// with the most room where none of `kin` is at home (the first, on a tie), else nowhere. Only partitions assigned to a node
    /// are seated in; a seat counts against the place's vacancies until it next reports. A
    /// character whose home waits for a node, and anyone while some place has never reported
    /// (whom it calls home is not known yet), is asked to come back in a moment, never taken for a
    /// newcomer.
    pub fn route(
        &mut self,
        identity: u64,
        kin: &[u64],
        wanted: Option<&str>,
        found: bool,
        settle: bool,
        founds: bool,
    ) -> Routed {
        let chosen = self.choose(identity, kin, wanted, found, settle, founds);
        if let Choice::Seat(name) = &chosen
            && let Some(location) = self.location(name)
        {
            self.parts.get_mut(name).expect("located").routed += 1;
            return Routed::Seat(location);
        }
        match chosen {
            Choice::Routed(routed) => routed,
            Choice::Seat(_) => Routed::Refused { kind: Refusal::Full, reason: "every place is full".into() },
        }
    }

    fn choose(&self, identity: u64, kin: &[u64], wanted: Option<&str>, found: bool, settle: bool, founds: bool) -> Choice {
        // A partition on its way to another region is nowhere to seat anyone until it is there.
        let assigned = |name: &str| self.parts.get(name).is_some_and(|p| p.node.is_some() && p.moving.is_none());
        if let Some(held) = self.homes_of(identity, true).into_iter().find(|n| assigned(n)) {
            return Choice::Seat(held.to_string());
        }
        let lives = self.homes_of(identity, false);
        let homes: Vec<&str> = lives.iter().copied().filter(|n| assigned(n)).collect();
        if let Some(&home) = homes.first() {
            if let Some(other) = homes.get(1) {
                eprintln!(
                    "integra-control: identity {identity} is at home in `{home}` and in `{other}` too; `{home}` it is"
                );
            }
            return Choice::Seat(home.to_string());
        }
        // Its home waits for a node (the one hosting it was lost): it is no newcomer to seat
        // elsewhere, which would give it a second home.
        if let Some(home) = lives.first() {
            let reason = format!("`{home}` is waking up: try again in a moment");
            return Choice::Routed(Routed::Refused { kind: Refusal::Full, reason });
        }
        // Until every place has reported once (the control plane just started), whom each calls
        // home is not known: nobody is taken for a newcomer meanwhile.
        if self.parts.values().any(|p| p.is_place() && p.vacancies.is_none()) {
            let reason = "the world is waking up: try again in a moment".to_string();
            return Choice::Routed(Routed::Refused { kind: Refusal::Full, reason });
        }
        // Where any of the account's other characters lives, this one is not taken in.
        let kin_home = |name: &str| kin.iter().any(|k| self.homes.get(k).is_some_and(|set| set.contains(name)));
        let open = |name: &str, part: &Part| assigned(name) && !kin_home(name) && part.room().is_some();
        let chosen = wanted.and_then(|name| self.parts.get_key_value(name)).filter(|(_, p)| p.is_place());
        if let Some((name, part)) = chosen
            && open(name, part)
        {
            return Choice::Seat(name.clone());
        }
        if founds {
            if found {
                return Choice::Routed(Routed::Found);
            }
            if settle {
                return match self.busiest(|name, part| open(name, part)) {
                    Some(name) => Choice::Seat(name.to_string()),
                    None => Choice::Routed(Routed::Found),
                };
            }
            let why = match (wanted, chosen) {
                (None, _) => String::new(),
                (Some(name), Some(_)) if kin_home(name) => {
                    format!("another of your characters lives in `{name}`: each lives in a place of its own")
                }
                (Some(name), Some(_)) => format!("`{name}` has no room now"),
                (Some(name), None) => format!("there is no place called `{name}`"),
            };
            return Choice::Routed(Routed::PlaceNeeded(why));
        }
        let mut best: Option<(&str, u32)> = None;
        for (name, part) in self.ordered() {
            if part.is_place()
                && open(name, part)
                && let Some(room) = part.room()
                && best.is_none_or(|(_, most)| room > most)
            {
                best = Some((name, room));
            }
        }
        match best {
            Some((name, _)) => Choice::Seat(name.to_string()),
            None => Choice::Routed(Routed::Refused { kind: Refusal::Full, reason: "every place is full".into() }),
        }
    }

    /// The busiest place `open` says takes a newcomer: the one with the most players in it, up to
    /// [`BUSY`] (beyond that, a place is as lively as any for a newcomer to be greeted in), then
    /// the most room, then the first in hosting order. A newcomer seated by the control plane
    /// goes there, so there is someone about to meet them, and the liveliest places fill in turn
    /// rather than one alone.
    pub fn busiest(&self, open: impl Fn(&str, &Part) -> bool) -> Option<&str> {
        let mut best: Option<(&str, (u32, u32))> = None;
        for (name, part) in self.ordered() {
            let Some(room) = part.room().filter(|_| part.is_place() && open(name, part)) else { continue };
            let score = (part.present.min(BUSY), room);
            if best.is_none_or(|(_, most)| score > most) {
                best = Some((name, score));
            }
        }
        best.map(|(name, _)| name)
    }

    /// How many partitions are given to `node`.
    fn assigned(&self, node: NodeId) -> usize {
        self.parts.values().filter(|p| p.node == Some(node)).count()
    }

    /// The node a partition goes to: one in `region` (any region with `None`) that is not
    /// leaving, `prefer` if it is one of those with room, else the least busy of them (with room
    /// first, then by how full it is, then by how many partitions it is given).
    pub fn pick(&self, region: Option<u16>, prefer: Option<NodeId>) -> Option<NodeId> {
        let candidates = self.nodes.iter().filter(|(_, n)| !n.leaving && region.is_none_or(|r| n.region == r));
        if let Some(prefer) = prefer
            && let Some(node) = self.nodes.get(&prefer)
            && (!node.leaving || integra_kernel::fault!("control.leaving_node_preferred"))
            && region.is_none_or(|r| node.region == r)
            && node.has_room()
        {
            return Some(prefer);
        }
        candidates
            .min_by_key(|(id, n)| {
                let fullness = n.load.players as u64 * 1_000_000 / n.info.capacity.max(1) as u64;
                (!n.has_room(), fullness, self.assigned(**id), **id)
            })
            .map(|(id, _)| *id)
    }

    /// What anyone may know: each place's name, whether a newcomer would be taken in and how
    /// many more, and the game's own listing (`places`, in hosting order); and whether a place may
    /// be founded now, how many have been and at most how many may be (`founding`).
    pub fn listing(&self, founds: bool, max_founded: usize) -> Value {
        let places: Vec<Value> = self
            .ordered()
            .into_iter()
            .filter(|(_, p)| p.is_place())
            .map(|(name, p)| {
                let (open, vacancies) = match p.vacancies.flatten() {
                    Some(u32::MAX) => (true, Value::Null),
                    Some(vacancies) => (vacancies > 0, json!(vacancies)),
                    None => (false, json!(0)),
                };
                json!({ "name": name, "open": open, "vacancies": vacancies, "listing": p.listing })
            })
            .collect();
        let founded = self.founded();
        let open = founds && founded + self.founding() < max_founded;
        json!({ "places": places, "founding": { "open": open, "founded": founded, "max": max_founded } })
    }

    /// Places founded for good.
    pub fn founded(&self) -> usize {
        self.parts.values().filter(|p| p.kind == Kind::Founded && p.founding.is_none()).count()
    }

    /// Places being founded.
    pub fn founding(&self) -> usize {
        self.parts.values().filter(|p| p.founding.is_some()).count()
    }

    /// Every node and partition, for operators.
    pub fn fleet(&self, now: Instant) -> Value {
        let nodes: Vec<Value> = self
            .nodes
            .iter()
            .map(|(id, n)| {
                json!({
                    "id": id.0,
                    "region": n.region,
                    "url": n.info.url,
                    "peer": n.info.peer.to_string(),
                    "commit": n.info.build.commit,
                    "capacity": n.info.capacity,
                    "players": n.load.players,
                    "partitions": n.load.partitions,
                    "tick_ms": n.load.tick_ms,
                    "silent_ms": now.saturating_duration_since(n.beat).as_millis() as u64,
                    "attached": n.sender.is_some(),
                    "leaving": n.leaving,
                    "episodes": n.showing.len(),
                })
            })
            .collect();
        let partitions: Vec<Value> = self
            .ordered()
            .into_iter()
            .map(|(name, p)| {
                let kind = match p.kind {
                    Kind::Game => "game",
                    Kind::Founded if p.founding.is_some() => "founding",
                    Kind::Founded => "founded",
                    Kind::Instance { keep: true } => "kept instance",
                    Kind::Instance { keep: false } => "instance",
                };
                json!({
                    "name": name,
                    "kind": kind,
                    "level": p.level,
                    "seed": p.seed,
                    "region": p.region,
                    "epoch": p.epoch.0,
                    "node": p.node.map(|n| n.0),
                    "hosted": p.hosted,
                    "homes": p.homes.len(),
                    "vacancies": p.vacancies.flatten(),
                    "present": p.present,
                    "drift": p.drift.map(|(region, since)| json!({
                        "region": region,
                        "for_ms": now.saturating_duration_since(since).as_millis() as u64,
                    })),
                    "moving": p.moving,
                })
            })
            .collect();
        json!({ "regions": self.regions, "nodes": nodes, "partitions": partitions })
    }
}

enum Choice {
    Seat(String),
    Routed(Routed),
}
