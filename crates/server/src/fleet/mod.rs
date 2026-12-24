//! This server as a member of a fleet (`integra_cluster`): its link to the control plane, its
//! links to the other nodes, and what passes between them and the simulation thread.
//!
//! **Roles.** A *standalone* server runs the control plane in its own process
//! ([`plane::ControlService`] over `control_link::pair`) and is its one node, in one region
//! ([`LOCAL_REGION`]); a *node* links to a control plane elsewhere (`--control`) and serves the
//! other nodes (`--peer-addr`, [`peer::PeerService`]); a *control* server is the control plane
//! alone, serving it to every node over `control_link::serve`.
//! A node and a standalone server are the same code past the link: everything below.
//!
//! **The simulation thread never waits on the fleet.** It hands what it has for the fleet to
//! [`Fleet`]'s dispatcher through a bounded channel ([`ToFleet`], never blocking: a full channel
//! drops what does not fit, said in the log), and takes what the fleet has for it
//! ([`FromFleet`]: the control plane's pushes, mail, bots and admissions from other nodes, the
//! outcomes of its moves) from a channel it polls once a tick, as it polls levels being built.
//! Every call (to the control plane, to another node) runs on a task of its own.
//!
//! **The control link** ([`run_control`]) is connected, registered with what this node hosts
//! (with each lease's epoch), and its pushes handed to the simulation; when it breaks it is
//! connected and registered again, with what the node kept running meanwhile. While it is down,
//! calls fail at once ("the control plane is unreachable") and the records and releases waiting
//! to go out wait for it ([`dispatch`]).
//!
//! **Words said to a home** never pass the simulation thread: a session hands them to the control
//! plane itself (`ControlRequest::SayHome`), which knows who lives where and plays where, and
//! what it pushes back for the sessions here (`ControlPush::Heard`) goes straight to each
//! session's control queue ([`Fleet::inboxes`], `net::Inboxes`).
//!
//! **Where partitions are** ([`Fleet::locate`]): asked of the control plane and kept for
//! [`LOCATED_FOR`]; a call to a node that fails forgets where it said the partition was. Mail for a
//! partition being located waits for the answer ([`Fleet::letters`]) and goes in the order it was
//! sent.
//!
//! **Moves across nodes** ([`depart`]): the destination is located, or placed when it is an
//! instance nobody hosts (in the region the actor plays from); hosted here, the simulation builds
//! it; elsewhere, its node is asked to admit the traveller and the ticket it answers is handed to
//! the simulation, which tells the client to go there (`ServerMsg::Redirect`). A bot goes as a
//! notice, never answered.
//!
//! **Watching across nodes** ([`relay`]): the episodes of the whole fleet are listed from the
//! control plane ([`ToFleet::Episodes`]); a watcher of one on another node is served by that
//! node, asked over its peer link ([`ToFleet::Watch`]), and what its screening publishes comes
//! back over the same link into the watcher's session here. This node screens for other nodes'
//! watchers the same way ([`ToFleet::Relay`]).

pub(crate) mod peer;
pub(crate) mod plane;
pub(crate) mod relay;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use integra_cluster::control_link::ControlCaller;
use integra_cluster::{
    Backoff, ControlPush, ControlReply, ControlRequest, Epoch, FleetEpisode, LinkError, Location, NodeId, NodeInfo,
    PeerReply, PeerRequest, Peers, Region, Traveller,
};
use integra_kernel::Origin;
use integra_protocol::{ScreenAsk, Secret};
use tokio::sync::{mpsc, oneshot, watch};

pub(crate) use relay::{Relayed, Sink};

/// The one region of a standalone server.
pub const LOCAL_REGION: &str = "local";
/// How long where a partition is hosted is believed without asking again.
pub const LOCATED_FOR: Duration = Duration::from_secs(10);
/// The wait before the first try to reach the control plane again...
pub const RECONNECT_MIN: Duration = Duration::from_millis(100);
/// ...and the longest between two tries (`integra_cluster::Backoff`).
pub const RECONNECT_MAX: Duration = Duration::from_secs(5);
/// How much longer than the admitting node's own wait ([`peer::ADMIT_WAIT`]) an admission is
/// waited for: the way there and back, so its answer (a refusal at the latest) always arrives.
pub const ADMIT_MARGIN: Duration = Duration::from_secs(5);
/// What the simulation may have queued for the fleet before more is dropped.
pub const TO_FLEET: usize = 4096;
/// The most mail that waits for one partition to be located: what comes after is dropped.
const MOST_LETTERS: usize = 1024;

/// This node, as the control plane registered it.
#[derive(Clone, Debug)]
pub struct Me {
    pub node: NodeId,
    pub region: Region,
}

impl Me {
    /// What a player who first reached the fleet here plays from.
    pub fn origin(&self) -> Origin {
        self.region.origin()
    }
}

/// The way to the control plane: the caller of the link as it is now (none while it is down).
#[derive(Clone)]
pub struct ControlLink {
    caller: watch::Receiver<Option<ControlCaller>>,
}

impl ControlLink {
    pub(crate) fn new() -> (watch::Sender<Option<ControlCaller>>, ControlLink) {
        let (sender, caller) = watch::channel(None);
        (sender, ControlLink { caller })
    }

    /// A link that is always the one given (the control plane's own HTTP, over a pair).
    pub(crate) fn fixed(caller: ControlCaller) -> ControlLink {
        let (sender, link) = ControlLink::new();
        sender.send_replace(Some(caller));
        // Kept up for as long as the process runs: the control plane's HTTP needs it.
        std::mem::forget(sender);
        link
    }

    fn current(&self) -> Result<ControlCaller, String> {
        self.caller.borrow().clone().ok_or_else(|| "the control plane is unreachable now: try again in a moment".into())
    }

    /// Ask the control plane: its answer, or why there is none (for people).
    pub async fn call(&self, request: &ControlRequest) -> Result<ControlReply, String> {
        let caller = self.current()?;
        caller.call(request).await.map_err(|e| format!("the control plane did not answer: {e:?}"))
    }

    /// Tell the control plane, without waiting.
    pub fn notify(&self, request: &ControlRequest) -> Result<(), String> {
        self.current()?.notify(request).map_err(|e| format!("{e:?}"))
    }
}

/// What the simulation thread hands the fleet.
pub(crate) enum ToFleet {
    /// A notice for the control plane (records, a release, a report, a heartbeat, a partition let
    /// go). Records and releases wait while the control plane is unreachable; the rest is dropped.
    Notice(ControlRequest),
    /// This node hosts `partition` under `epoch` now.
    Hosted { partition: String, epoch: Epoch },
    /// Move something out of partition `from` to partition `to`, which this node does not host
    /// ([`depart`]): a player (its traveller) or a bot.
    Depart(Departing),
    /// Find where instance `to` is hosted, or have the control plane place it (`instance`: its
    /// level, seed and whether it is kept; placed in the region of `origin`), ahead of travellers
    /// going there ([`prewarm`]): answered with [`FromFleet::Prewarmed`].
    Prewarm { to: String, instance: (String, u64, bool), origin: Origin },
    /// Mail for a partition this node does not host.
    Mail { from: String, to: String, body: Vec<u8> },
    /// Every episode of the fleet, for `session`'s listing ([`FromFleet::Episodes`]).
    Episodes { session: u64 },
    /// `session` watches the episode node `peer` shows as `key`, as watch `watch` (this node's
    /// number for it), from `side`: what the screening publishes goes into `sink`
    /// ([`FromFleet::Watching`] says whether it started).
    Watch { session: u64, watch: u64, peer: std::net::SocketAddr, key: u64, side: u64, sink: Sink },
    /// What the watcher of `watch` (on node `peer`) asks of its screening.
    Screen { peer: std::net::SocketAddr, watch: u64, ask: ScreenAsk },
    /// Watch `watch` (on node `peer`) is over on this side.
    Unwatch { peer: std::net::SocketAddr, watch: u64 },
    /// Relay what the screening publishes for remote watcher `rid` to node `peer`, which knows
    /// the watch as `watch` ([`relay::relay`]).
    Relay { peer: std::net::SocketAddr, watch: u64, rid: u64, from: Relayed },
    /// Watch `watch` of node `peer` is over here (the hosting side), and why.
    ScreenOver { peer: std::net::SocketAddr, watch: u64, why: String },
}

/// A move to a partition this node does not host, as the simulation asks it ([`ToFleet::Depart`]).
pub(crate) struct Departing {
    /// The simulation's own number for it, answered back in [`FromFleet::Departed`].
    pub id: u64,
    pub to: String,
    /// The player going, or none for a bot.
    pub traveller: Option<Traveller>,
    pub arrival: u64,
    /// How to build `to` if nobody hosts it (`Hosting::instance`): level, seed, kept.
    pub instance: Option<(String, u64, bool)>,
    /// Where the one going plays from (an instance is placed in its region).
    pub origin: Origin,
    /// Where `to` is hosted, when known already (a partition this node lets go, hosted elsewhere).
    pub location: Option<Location>,
}

/// How a move to a partition this node does not host turned out ([`FromFleet::Departed`]).
pub(crate) enum Outcome {
    /// The traveller is admitted there: its client connects to `url` with `ticket`.
    Admitted { url: String, ticket: Secret },
    /// The bot went.
    Sent,
    /// `to` is placed on this node, under `epoch`: build it here and move the actor in.
    Here { epoch: Epoch },
    /// It stays where it is, and why (logged once per destination).
    Stays(String),
}

/// What the fleet hands the simulation thread.
pub(crate) enum FromFleet {
    /// The control plane registered this node (again).
    Registered(Me),
    Push(ControlPush),
    /// Mail from a partition another node hosts.
    Mail {
        from: String,
        to: String,
        body: Vec<u8>,
    },
    /// A bot another node's rules sent here.
    Bot {
        to: String,
        arrival: u64,
    },
    /// Another node asks to admit a traveller into partition `to`.
    Admit {
        to: String,
        traveller: Traveller,
        reply: oneshot::Sender<PeerReply>,
    },
    /// How move `id` turned out.
    Departed {
        id: u64,
        to: String,
        outcome: Outcome,
    },
    /// Where the instance a prewarm asked about ([`ToFleet::Prewarm`]) is hosted: on this node,
    /// under `epoch`; `None` when it is another node's, or could not be placed.
    Prewarmed {
        to: String,
        epoch: Option<Epoch>,
    },
    /// Every episode of the fleet, as the control plane lists them, for `session`'s listing; or
    /// why it could not be asked.
    Episodes {
        session: u64,
        episodes: Result<Vec<FleetEpisode>, String>,
    },
    /// Whether the screening `session` asked for as `watch` runs on the hosting node (its client
    /// heard `Started` already), or why not.
    Watching {
        session: u64,
        watch: u64,
        result: Result<(), String>,
    },
    /// Watch `watch` of `session` is over: the hosting node said so, or went silent.
    ScreenOver {
        session: u64,
        watch: u64,
        why: String,
    },
    /// Node `from` asks this one to screen the episode it shows as `key` for a watcher of `side`
    /// it knows as `watch`.
    Watch {
        from: std::net::SocketAddr,
        watch: u64,
        key: u64,
        side: u64,
        reply: oneshot::Sender<PeerReply>,
    },
    /// What the watcher of `watch` on node `from` asks of its screening here.
    Screen {
        from: std::net::SocketAddr,
        watch: u64,
        ask: ScreenAsk,
    },
    /// The watcher of `watch` on node `from` stopped.
    Unwatch {
        from: std::net::SocketAddr,
        watch: u64,
    },
    /// The relay of remote watcher `rid` could not reach its node: the watch is over here.
    RelayLost {
        rid: u64,
    },
}

/// The simulation thread's end of the fleet.
pub(crate) struct Port {
    pub to: mpsc::Sender<ToFleet>,
    pub from: std::sync::mpsc::Receiver<FromFleet>,
    /// What this node hosts, with each lease: what it registers with when the control link
    /// comes back.
    pub hosting: Arc<Mutex<Vec<(String, Epoch)>>>,
}

/// This server's part of the fleet, shared by the network tasks and the dispatcher.
pub struct Fleet {
    pub control: ControlLink,
    pub peers: Peers,
    me: watch::Receiver<Option<Me>>,
    located: Mutex<HashMap<String, (Location, Instant)>>,
    /// Mail for partitions being located, each one's in order ([`dispatch`]).
    letters: Mutex<HashMap<String, Vec<PeerRequest>>>,
    to_sim: std::sync::mpsc::Sender<FromFleet>,
    /// Where remote screenings watched from here go ([`relay`]).
    pub(crate) sinks: relay::Sinks,
    /// Where words said to a home go: the sessions in play here ([`run_control`]).
    pub(crate) inboxes: crate::net::Inboxes,
    /// Where other nodes reach this one (what they answer a watch to).
    peer: std::net::SocketAddr,
}

impl Fleet {
    /// This node, once registered.
    pub fn me(&self) -> Option<Me> {
        self.me.borrow().clone()
    }

    /// Whether `location` is this node.
    pub fn is_here(&self, location: &Location) -> bool {
        self.me().is_some_and(|me| me.node == location.node)
    }

    /// Where `partition` is hosted, if anywhere (believed for [`LOCATED_FOR`]).
    pub async fn locate(&self, partition: &str) -> Result<Option<Location>, String> {
        if let Some((location, at)) = self.located.lock().unwrap().get(partition)
            && at.elapsed() < LOCATED_FOR
        {
            return Ok(Some(location.clone()));
        }
        match self.control.call(&ControlRequest::Locate { partition: partition.into() }).await? {
            ControlReply::Located(location) => {
                if let Some(location) = &location {
                    self.remember(location);
                }
                Ok(location)
            }
            other => Err(format!("the control plane answered {other:?}")),
        }
    }

    fn remember(&self, location: &Location) {
        self.located.lock().unwrap().insert(location.partition.clone(), (location.clone(), Instant::now()));
    }

    /// Stop believing where `partition` was said to be (a call there failed).
    pub fn forget(&self, partition: &str) {
        self.located.lock().unwrap().remove(partition);
    }

    /// Ask the node hosting `location` to admit `traveller`: the ticket its client brings there.
    /// Waited for as long as that node waits for the place to be ready, and [`ADMIT_MARGIN`].
    pub async fn admit(&self, location: &Location, traveller: Traveller) -> Result<Secret, String> {
        let request = PeerRequest::Admit { to: location.partition.clone(), traveller };
        match self.peers.call_within(location.peer, &request, peer::ADMIT_WAIT + ADMIT_MARGIN).await {
            Ok(PeerReply::Admitted { ticket }) => Ok(ticket),
            Ok(PeerReply::NotAdmitted(why)) => {
                self.forget(&location.partition);
                Err(why)
            }
            Ok(other) => Err(format!("{} answered {other:?}", location.node)),
            Err(e) => {
                self.forget(&location.partition);
                Err(format!("{} is unreachable: {e:?}", location.node))
            }
        }
    }

    pub(crate) fn to_sim(&self, message: FromFleet) {
        let _ = self.to_sim.send(message);
    }
}

/// The fleet as this server starts it: the shared part, and the simulation thread's end.
pub(crate) struct Started {
    pub fleet: Arc<Fleet>,
    pub port: Port,
    /// Who sets the control link and this node's registration ([`run_control`]).
    pub caller: watch::Sender<Option<ControlCaller>>,
    pub me: watch::Sender<Option<Me>>,
    /// What the dispatcher takes ([`dispatch`]).
    pub requests: mpsc::Receiver<ToFleet>,
}

/// Make the fleet's parts: its links to the other nodes, which reach this one at `peer`.
pub(crate) fn start(peers: Peers, peer: std::net::SocketAddr) -> Started {
    let (caller, control) = ControlLink::new();
    let (me, me_rx) = watch::channel(None);
    let (to_sim, from) = std::sync::mpsc::channel();
    let (to, requests) = mpsc::channel(TO_FLEET);
    let fleet = Arc::new(Fleet {
        control,
        peers,
        me: me_rx,
        located: Mutex::new(HashMap::new()),
        letters: Mutex::new(HashMap::new()),
        to_sim,
        sinks: relay::Sinks::default(),
        inboxes: crate::net::Inboxes::default(),
        peer,
    });
    let port = Port { to, from, hosting: Arc::new(Mutex::new(Vec::new())) };
    Started { fleet, port, caller, me, requests }
}

/// How the control link is made, each time it is.
pub(crate) type Connect = Box<
    dyn Fn() -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<(ControlCaller, mpsc::Receiver<ControlPush>), LinkError>>
                    + Send,
            >,
        > + Send
        + Sync,
>;

/// Keep the control link up for as long as the server runs: connect, register (with what this
/// node hosts), hand every push to the simulation (words to the sessions they are for:
/// [`Fleet::inboxes`]); when the link breaks, again.
pub(crate) async fn run_control(
    fleet: Arc<Fleet>,
    connect: Connect,
    info: NodeInfo,
    hosting: Arc<Mutex<Vec<(String, Epoch)>>>,
    caller_tx: watch::Sender<Option<ControlCaller>>,
    me_tx: watch::Sender<Option<Me>>,
) {
    let mut backoff = Backoff::new(RECONNECT_MIN, RECONNECT_MAX);
    loop {
        match connect().await {
            Ok((caller, mut pushes)) => {
                let register =
                    ControlRequest::Register { node: info.clone(), hosting: hosting.lock().unwrap().clone() };
                match caller.call(&register).await {
                    Ok(ControlReply::Registered { node, region, .. }) => {
                        println!("integra-server: registered with the control plane as {node} in `{}`", region.name);
                        backoff.reset();
                        let me = Me { node, region };
                        me_tx.send_replace(Some(me.clone()));
                        fleet.to_sim(FromFleet::Registered(me));
                        caller_tx.send_replace(Some(caller.clone()));
                        while let Some(push) = pushes.recv().await {
                            match push {
                                // Never a world's: straight to the sessions they are for.
                                ControlPush::Heard { to, from, text } => fleet.inboxes.heard(&to, &from, &text),
                                push => fleet.to_sim(FromFleet::Push(push)),
                            }
                        }
                        caller_tx.send_replace(None);
                        eprintln!("integra-server: the link to the control plane broke: connecting again");
                    }
                    Ok(other) => eprintln!("integra-server: the control plane refused this node: {other:?}"),
                    Err(e) => eprintln!("integra-server: the control plane did not register this node: {e:?}"),
                }
                caller.close();
            }
            Err(e) => eprintln!("integra-server: cannot reach the control plane: {e:?}"),
        }
        tokio::time::sleep(backoff.wait()).await;
    }
}

/// Carry what the simulation hands the fleet: notices to the control plane (records and releases
/// kept, in order, while it is unreachable), moves and mail on tasks of their own.
pub(crate) async fn dispatch(fleet: Arc<Fleet>, mut requests: mpsc::Receiver<ToFleet>) {
    let mut held: VecDeque<ControlRequest> = VecDeque::new();
    let mut unknown: std::collections::BTreeSet<String> = Default::default();
    let mut retry = tokio::time::interval(Duration::from_secs(1));
    loop {
        let request = tokio::select! {
            request = requests.recv() => match request {
                Some(request) => Some(request),
                None => return,
            },
            _ = retry.tick() => None,
        };
        // What waited for the control plane goes first, in order.
        while let Some(notice) = held.front() {
            if fleet.control.notify(notice).is_err() {
                break;
            }
            held.pop_front();
        }
        let Some(request) = request else {
            // Remote screenings whose node went silent are over.
            for (watch, session) in fleet.sinks.silent() {
                let why = "The screening was lost: its node is unreachable".to_string();
                fleet.to_sim(FromFleet::ScreenOver { session, watch, why });
            }
            continue;
        };
        match request {
            ToFleet::Episodes { session } => {
                let fleet = fleet.clone();
                tokio::spawn(async move {
                    let episodes = match fleet.control.call(&ControlRequest::Episodes).await {
                        Ok(ControlReply::Episodes(episodes)) => Ok(episodes),
                        Ok(other) => Err(format!("the control plane answered {other:?}")),
                        Err(why) => Err(why),
                    };
                    fleet.to_sim(FromFleet::Episodes { session, episodes });
                });
            }
            ToFleet::Watch { session, watch, peer, key, side, sink } => {
                fleet.sinks.insert(watch, sink);
                let fleet = fleet.clone();
                tokio::spawn(async move {
                    let request = PeerRequest::Watch { from: fleet.peer, watch, key, side };
                    let result = match fleet.peers.call_within(peer, &request, relay::WATCH_WAIT).await {
                        Ok(PeerReply::Watching(started)) => {
                            if fleet.sinks.start(watch, started) {
                                Ok(())
                            } else {
                                Err("the watcher is gone".to_string())
                            }
                        }
                        Ok(PeerReply::NotWatching(why)) => Err(why),
                        Ok(other) => Err(format!("the node answered {other:?}")),
                        Err(e) => Err(format!("the node showing it is unreachable: {e:?}")),
                    };
                    if result.is_err() {
                        fleet.sinks.remove(watch);
                        let _ = fleet.peers.notify(peer, &PeerRequest::Unwatch { from: fleet.peer, watch });
                    }
                    fleet.to_sim(FromFleet::Watching { session, watch, result });
                });
            }
            ToFleet::Screen { peer, watch, ask } => {
                let _ = fleet.peers.notify(peer, &PeerRequest::Screen { from: fleet.peer, watch, ask });
            }
            ToFleet::Unwatch { peer, watch } => {
                fleet.sinks.remove(watch);
                let _ = fleet.peers.notify(peer, &PeerRequest::Unwatch { from: fleet.peer, watch });
            }
            ToFleet::Relay { peer, watch, rid, from } => {
                tokio::spawn(relay::relay(fleet.clone(), peer, watch, rid, from));
            }
            ToFleet::ScreenOver { peer, watch, why } => {
                let fleet = fleet.clone();
                tokio::spawn(async move {
                    let over = PeerRequest::Screened { watch, items: vec![integra_cluster::Screened::Over(why)] };
                    let _ = fleet.peers.call(peer, &over).await;
                });
            }
            ToFleet::Notice(notice) => {
                let keep = matches!(notice, ControlRequest::Records { .. } | ControlRequest::Release { .. });
                if (!held.is_empty() || fleet.control.notify(&notice).is_err()) && keep {
                    held.push_back(notice);
                }
            }
            ToFleet::Hosted { partition, epoch } => {
                let fleet = fleet.clone();
                tokio::spawn(async move {
                    let hosted = ControlRequest::Hosted { partition: partition.clone(), epoch };
                    match fleet.control.call(&hosted).await {
                        Ok(ControlReply::Ok) => {}
                        Ok(other) => {
                            eprintln!("integra-server: hosting `{partition}`: the control plane says {other:?}")
                        }
                        Err(why) => eprintln!("integra-server: hosting `{partition}`: {why}"),
                    }
                });
            }
            ToFleet::Depart(departing) => {
                let fleet = fleet.clone();
                tokio::spawn(async move {
                    let (id, to) = (departing.id, departing.to.clone());
                    let outcome = depart(&fleet, departing).await;
                    fleet.to_sim(FromFleet::Departed { id, to, outcome });
                });
            }
            ToFleet::Prewarm { to, instance, origin } => {
                let fleet = fleet.clone();
                tokio::spawn(async move {
                    let epoch = prewarm(&fleet, &to, instance, origin).await;
                    fleet.to_sim(FromFleet::Prewarmed { to, epoch });
                });
            }
            ToFleet::Mail { from, to, body } => {
                let mail = PeerRequest::Mail { from, to: to.clone(), body };
                // Behind the mail waiting for the same partition, whether it is located by now or not.
                if let Some(waiting) = fleet.letters.lock().unwrap().get_mut(&to) {
                    if waiting.len() < MOST_LETTERS {
                        waiting.push(mail);
                    }
                    continue;
                }
                let location =
                    fleet.located.lock().unwrap().get(&to).filter(|(_, at)| at.elapsed() < LOCATED_FOR).cloned();
                match location {
                    Some((location, _)) => {
                        if fleet.peers.notify(location.peer, &mail).is_err() {
                            fleet.forget(&to);
                        }
                    }
                    None => {
                        fleet.letters.lock().unwrap().insert(to.clone(), vec![mail]);
                        let fleet = fleet.clone();
                        let first = unknown.insert(to.clone());
                        tokio::spawn(async move {
                            let located = fleet.locate(&to).await;
                            // Held until all of it went: none sent meanwhile gets ahead.
                            let mut letters = fleet.letters.lock().unwrap();
                            let waiting = letters.remove(&to).expect("put there above");
                            match located {
                                Ok(Some(location)) if !fleet.is_here(&location) => {
                                    for mail in waiting {
                                        if fleet.peers.notify(location.peer, &mail).is_err() {
                                            fleet.forget(&to);
                                        }
                                    }
                                }
                                Ok(_) if first => {
                                    eprintln!("integra-server: mail for `{to}`, which nobody hosts: dropped")
                                }
                                Err(why) if first => eprintln!("integra-server: mail for `{to}` dropped: {why}"),
                                _ => {}
                            }
                        });
                    }
                }
            }
        }
    }
}

/// Where instance `to` is hosted, as a prewarm asks it ([`ToFleet::Prewarm`]): located, else
/// placed as a departure there would place it. The lease's epoch if it is this node's; `None` if it
/// is another node's (which the control plane told to host it) or could not be placed now. A hint
/// nobody waits on: why it could not is not said.
pub(crate) async fn prewarm(fleet: &Fleet, to: &str, instance: (String, u64, bool), origin: Origin) -> Option<Epoch> {
    let location = match fleet.locate(to).await.ok()? {
        Some(location) => location,
        None => {
            let (level, seed, keep) = instance;
            let place = ControlRequest::Place { partition: to.into(), level, seed, keep, origin };
            match fleet.control.call(&place).await {
                Ok(ControlReply::Located(Some(location))) => {
                    fleet.remember(&location);
                    location
                }
                _ => return None,
            }
        }
    };
    fleet.is_here(&location).then_some(location.epoch)
}

/// Where a move to a partition this node does not host goes (see the module docs).
pub(crate) async fn depart(fleet: &Fleet, departing: Departing) -> Outcome {
    let Departing { to, traveller, arrival, instance, origin, location, .. } = departing;
    let location = match location {
        Some(location) => Some(location),
        None => match fleet.locate(&to).await {
            Ok(location) => location,
            Err(why) => return Outcome::Stays(why),
        },
    };
    let location = match (location, instance) {
        (Some(location), _) => location,
        (None, Some((level, seed, keep))) => {
            let place = ControlRequest::Place { partition: to.clone(), level, seed, keep, origin };
            match fleet.control.call(&place).await {
                Ok(ControlReply::Located(Some(location))) => {
                    fleet.remember(&location);
                    location
                }
                Ok(ControlReply::Located(None)) => return Outcome::Stays("no node can host it now".into()),
                Ok(other) => return Outcome::Stays(format!("the control plane answered {other:?}")),
                Err(why) => return Outcome::Stays(why),
            }
        }
        (None, None) => return Outcome::Stays("nobody hosts it".into()),
    };
    if fleet.is_here(&location) {
        return Outcome::Here { epoch: location.epoch };
    }
    match traveller {
        Some(traveller) => match fleet.admit(&location, traveller).await {
            Ok(ticket) => Outcome::Admitted { url: location.url, ticket },
            Err(why) => Outcome::Stays(why),
        },
        None => match fleet.peers.notify(location.peer, &PeerRequest::Bot { to, arrival }) {
            Ok(()) => Outcome::Sent,
            Err(e) => {
                fleet.forget(&location.partition);
                Outcome::Stays(format!("{e:?}"))
            }
        },
    }
}
