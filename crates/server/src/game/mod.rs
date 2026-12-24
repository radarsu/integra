//! The simulation thread: paces ticks in real time, feeds every hosted partition's Authority,
//! records, carries messages and moves actors between partitions, saves, and broadcasts.
//!
//! Everything that touches the simulation is driven from this one thread, in tick order: the
//! partitions step side by side within a tick (`threads`: independent worlds, each exactly as
//! alone; one nobody is in waits), and everything that crosses between them is collected after,
//! in a fixed (hosted) order, so seating a newcomer and moving an actor from one partition to
//! another of this node are atomic with stepping, with no locks. The async network side only
//! ever talks to it through [`GameHandle`] messages, by *session*: it never learns which actor
//! in which partition a client is, since that changes while it plays.
//!
//! Every decision that changes a world enters through its Authority (a join, a leave, a command,
//! words a client said, what another partition sent, the time), so each partition's recording
//! replays on its own.
//!
//! Each client is sent only its own view of its partition's world (`Game::view`), through a
//! latest-state slot. The socket writer coalesces obsolete snapshots before delta encoding.
//!
//! **States go out at their own rate**, at most every tick and per session (`replication`):
//! at most every [`Config::state_every`]th tick (`--state-hz`), no faster than the client asks,
//! slower while its link is strained. On the ticks between, nothing of a session's replication
//! runs. What a state carries for rate control still
//! covers every tick: `ack` and `queued` are read when it is built, and `buffered_ms` is the
//! *worst* margin by which the client's commands beat their ticks since its last state (negative
//! if one tick found none), taken on every tick, so a late command between two states is never
//! missed. A move (`Moved`) is told at once, and the client's first state of the new place comes
//! with the next state tick; joins likewise.
//! On a state tick, each partition owed a view prepares replication once, and every view is built
//! on the worker threads (`integra_host::Views`, on the `Pool` the partitions step on); clients
//! watching a screening receive their states there instead.
//!
//! Content nodes (`integra_kernel::content`) are not view-filtered: on every state tick a
//! partition's roots (`Game::content` of its full world) are taken once, and every client is
//! sent, before its next state, the nodes reachable from them that it has not been sent yet
//! ([`ContentOut`]). What a session has been sent is kept for its connection (moves and resyncs
//! keep it, as the client keeps its store); nodes its partition stopped naming are forgotten after
//! [`FORGET_COLLECTIONS`], before the client could have dropped them, and sent again if named
//! again. About once a second the thread collects the store with every hosted partition's roots.
//!
//! Operator tools (`integra_kernel::tool`) come from the API (`POST /api/op`) and from admin
//! clients, and are routed here like everything else: the game's go into the next tick of the
//! partition they are for, through its Authority (so they are recorded), and whoever asked hears
//! what they did once that tick has run; the driver's own ([`driver_tools`]: bots) are done at once.
//!
//! The driver's `visit` takes an operator's player to any level of the game. One this server does
//! not host is built on a thread of its own (a generated map takes up to a second, which would
//! stall every partition here) and hosted *on demand* once ready: fresh, never saved, recorded like
//! the rest, known to this node only. An **instance** is hosted the same way: a partition the rules
//! send an actor to that nobody hosts, that the game says how to build (`Hosting::instance`), and
//! that the fleet's control plane placed on this node; the actor stays where it was until it is
//! ready, then moves there with what its departure handed over.
//!
//! **What this node hosts is the control plane's to say** (`fleet`): a partition is hosted when it
//! is told to (`ControlPush::Host`, under a lease's epoch: loaded from its store off this thread,
//! else built; a place being founded is built and made its founder's, `Hosting::found`, then saved
//! at once), placed here for a move, or founded here for a newcomer; then the control plane hears
//! it is hosted. It is let go when the control plane says (`Unhost`: saved, its players sent where
//! it is hosted now, or signed out) or when the game starts over (`Reset`: nothing saved, every
//! store erased).
//!
//! A partition hosted on demand is **let go** (`release`) once nobody is seated in it, it calls
//! nobody home (`Hosting::homes`), nothing waits to go there or from there, and that has held for
//! `release::LET_GO_AFTER`: its recording is finished and it is dropped, and the next departure
//! there builds it again. An instance the game keeps (`Instance::keep`) is kept in
//! `<worlds>/<name>/` while hosted (saved with the rest) and saved as it is let go; the next time
//! it is hosted it is loaded from there, off this thread, instead of built afresh.
//!
//! An instance the game says its actors go to **soon** (`Hosting::soon`: a player walking up to
//! a road's gate) is built ahead (`prewarm`): about once a second, placed as a departure there
//! would be and built here with nobody waiting, at most a few at once, so the departure that
//! follows moves its actor in the same tick. One nobody arrives in is let go as any vacant
//! instance is, and is not prewarmed again for a while.
//!
//! Hosted partitions are known by a [`Key`] for as long as they are hosted (`hosts`), and kept
//! in key order, which is hosted order.
//!
//! About once a second every partition that stepped since it last did is asked what the fleet's
//! directory keeps of it (`directory`: who it calls home, its listing, its vacancies), and what
//! changed goes to the control plane, with a heartbeat (how busy this node is) and the records
//! the rules changed (`messages`), each numbered within its session's claim.
//!
//! **Sessions** are seated where the network side says, once the control plane routed them and
//! claimed their character (`ToGame::Join`): in a partition hosted here, or one being built or
//! founded here (they wait for it). A player another node sends here arrives with a ticket this
//! node issued when it admitted them (good once, for `fleet::TICKET_LIFE`). A departure to a partition
//! hosted elsewhere asks that node to admit the player, then tells its client where to go
//! (`ServerMsg::Redirect`) and ends the session here; mail to a partition hosted elsewhere goes
//! to its node. Moves and mail between partitions of this node are unchanged: same tick, in hosted
//! order. A session's claim is released once its last records are on their way. Bots wait for the
//! first partition that takes them.

mod analytics;
mod content_out;
mod costs;
mod directory;
mod fleet;
mod handle;
mod hosts;
mod kick;
mod messages;
mod moves;
mod ops;
mod prewarm;
pub(crate) mod release;
mod replication;
mod routing;
mod saves;
mod screens;
pub(crate) use screens::REMOTE;
mod status;
#[cfg(test)]
mod tests;
mod threads;

pub use content_out::*;
pub(crate) use costs::*;
pub(crate) use fleet::{Leaving, MOVED, Parked, Ticket};
pub use handle::*;
pub(crate) use hosts::Hosts;
pub use hosts::Key;
pub use kick::*;
pub(crate) use moves::*;
pub use ops::*;
pub(crate) use replication::*;
pub(crate) use saves::*;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver as WriteReceiver;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) use analytics::Ended;
use crate::episodes::{Catalogue, EPISODES_EVERY};
use crate::fleet::{FromFleet, Me, Port, Relayed, Sink, ToFleet};
use crate::net::{Control, LinkHealth, SimLink};
use crate::recording::Recording;
use crate::screenings::{self, History, Report, Screen, ToScreen, Watcher};
use crate::telemetry::{CommandTimes, Peer, TELEMETRY_EVERY, Ticks};
use std::net::SocketAddr;

use integra_cluster::{
    ControlRequest, Epoch, FleetEpisode, Founding, PartitionKind, PartitionSpec, PeerReply, RecordWrite, Traveller,
};
use integra_control::name_hash;
use integra_host::{Authority, Backend, Built, Job, JournalTick, Link, Pool, Site, Store, Stored, Views};
use integra_kernel::content::{self, ContentHash, Node};
use integra_kernel::{
    ActorId, Admission, Chronicle, Chronicler, Command, Departure, Filter, Game, Hosting, LIVE_DATA_TOOL, Message,
    Observed, Op, Origin, Param, Partition, Profile, Record, TickInput, Tool, Toolkit, ViewCache, World, tool,
};
use integra_protocol::{
    ContentFrames, Cut, Head, MAX_SNAPSHOT_BYTES, MAX_STATE_INTERVAL, Refusal, ScreenAsk, Screening, Secret, ServerMsg,
    StateMsg, Travel, unix_now,
};
use serde_json::{Value, json};
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, oneshot, watch};

/// Global input budget; controls have their own queue and per-tick budget, and so do words.
pub const INBOX: usize = 4096;
const CONTROL_INBOX: usize = 128;
const INPUTS_PER_TICK: usize = 2048;
const CONTROLS_PER_TICK: usize = 64;
/// Words waiting for the simulation, from every client (each is rate-limited on its own, in
/// `net`): beyond this they are dropped, never queued behind joins or inputs.
const SAY_INBOX: usize = 256;
const SAYS_PER_TICK: usize = 64;

#[derive(Default)]
pub struct Metrics {
    pub wire_bytes: AtomicU64,
    pub full_bytes: AtomicU64,
    pub frames: AtomicU64,
    pub coalesced: AtomicU64,
    pub input_overflows: AtomicU64,
    /// What the ticks cost the simulation thread, and their parts (`telemetry`).
    pub ticks: Mutex<Ticks>,
    /// Content node bytes written to every client (as sent: compressed, with message overhead).
    pub content_bytes: AtomicU64,
}

/// The threads partitions step and views are built on (`integra_host::Pool`), the simulation
/// thread among them: `asked`, or with 0 one for every core (asked of the machine once, here).
pub(crate) fn threads(asked: usize) -> usize {
    match asked {
        0 => thread::available_parallelism().map_or(1, |n| n.get()),
        n => n,
    }
}

/// Ticks between the states sent at `state_hz` (states a second), checked: it must divide the
/// game's tick rate, at most [`MAX_STATE_INTERVAL`] ticks apart.
pub(crate) fn state_interval<G: Game>(state_hz: u32) -> Result<u32, String> {
    if state_hz == 0 || state_hz > G::TICK_HZ || !G::TICK_HZ.is_multiple_of(state_hz) {
        return Err(format!(
            "--state-hz {state_hz} does not divide the tick rate ({} Hz) into whole ticks",
            G::TICK_HZ
        ));
    }
    let every = G::TICK_HZ / state_hz;
    if every > MAX_STATE_INTERVAL {
        return Err(format!("--state-hz {state_hz} is {every} ticks apart; at most {MAX_STATE_INTERVAL}"));
    }
    Ok(every)
}

/// Who a signed-in client plays: its account (its login, its session token, whether it is an
/// admin, its claim to play: `ControlRequest::Claim`), and the character: its name, its id (the
/// identity the game knows it by) and what is kept for it; what its join hands over (`arrival`,
/// 0 for one signing in), and where it plays from.
pub(crate) struct Playing {
    pub account: String,
    /// The account's number (`SignedIn::id`): what analytics knows the player by.
    pub account_id: u64,
    pub token: Secret,
    pub admin: bool,
    pub claim: Epoch,
    pub name: String,
    pub identity: u64,
    pub profile: Profile,
    pub record: Record,
    pub arrival: u64,
    pub origin: Origin,
    /// The account is provisional: every join of it says so.
    pub provisional: bool,
}

/// Who a signed-in client is, and where its states go: what seating it takes.
pub(crate) struct Seat {
    who: Playing,
    rates: Rates,
    states: Arc<States>,
    content: ContentOut,
    controls: Sender<Control>,
    kick: Arc<Kick>,
    peer: Arc<Peer>,
}

/// One signed-in client: where it plays now.
pub(crate) struct Session {
    /// Its account (its name and its number), and the character it plays: its name and identity.
    account: String,
    account_id: u64,
    name: String,
    identity: u64,
    /// The account's session token and whether it is an admin (what another node it moves to is
    /// told), and its claim to play, with how many records were written under it so far.
    token: Secret,
    admin: bool,
    claim: Epoch,
    seq: u64,
    /// Where it plays from (every join of it carries it).
    origin: Origin,
    /// The account is provisional (every join of it says so).
    provisional: bool,
    /// The character's profile, handed over in every join (moves too).
    profile: Profile,
    /// The character's newest record (`Hosting::records`), handed over in every join (moves too).
    record: Record,
    /// The hosted partition it plays in.
    partition: Key,
    actor: ActorId,
    /// Bumped on every move; inputs carrying another epoch are for an actor this client no
    /// longer is.
    epoch: u8,
    /// Its state slot: filled with its view of its partition, or while it watches an episode,
    /// by the screening (`screenings`).
    states: Arc<States>,
    content: ContentOut,
    /// The content this connection holds, as far as the server can tell, aged by the store's
    /// collections with what the session's partition names.
    known: Known,
    /// The worst margin (ms) by which this client's commands beat the ticks that applied them
    /// since its last state, negative if a tick found none; `None` before its first applied
    /// command (and after a move). The next state carries it as `buffered_ms`.
    margin: Option<f32>,
    /// What its last view kept (`ReplicationView::snapshot`): the next one filters only the
    /// columns that changed since, or whose filtering did.
    view: ViewCache,
    controls: Sender<Control>,
    kick: Arc<Kick>,
    /// The episode it watches, if it does: its actor stands still meanwhile.
    screening: Option<Watch>,
    /// Its state rate: what its client asks for, what it is sent, and how its link is doing.
    rate: Rate,
    /// The first tick whose signals it has not been sent: its next state carries those of every
    /// tick from here (`Hosted::signals`).
    signals_from: u64,
    /// What is measured of its link, commands and states (`telemetry`), and since when: what
    /// its reader and writer measure, and what this thread does of its commands.
    peer: Arc<Peer>,
    commands: CommandTimes,
    since: Instant,
}

/// An episode a session watches.
pub(crate) struct Watch {
    /// The episode's key: this node's own for one screened here (`Catalogue`), the fleet's
    /// (`screens::fleet_key`) for one another node screens.
    key: u64,
    /// The hosted partition screened live here, or none: a replay here, or a screening elsewhere.
    live: Option<Key>,
    /// Open while the screening fills the session's states (`screenings::Watcher::gate`).
    gate: Arc<Mutex<bool>>,
    /// The watcher's side (`Observed::spectator`): live, it sees through someone of it.
    side: u64,
    /// Screened on another node: where it is reached, and this node's number for the watch
    /// (`fleet::relay`).
    remote: Option<(SocketAddr, u64)>,
}

/// A watcher on another node of an episode screened here (`screens`): where its node is reached
/// and what it knows the watch as, the episode, the screening (a live partition's, or its own
/// replay), its side, and where the screening's words to it go (the relay's).
pub(crate) struct Remote {
    from: SocketAddr,
    watch: u64,
    key: u64,
    live: Option<Key>,
    gate: Arc<Mutex<bool>>,
    side: u64,
    controls: Sender<Control>,
}

/// Why the server dropped a message a partition sent (`Hosting::messages`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Dropped {
    /// It went to a partition not hosted here.
    Unhosted,
    /// Its body was longer than [`Message::MAX_LEN`].
    TooLong,
    /// Its sender had sent [`Message::MAX_PER_TICK`] already that tick.
    TooMany,
}

/// One partition this server hosts.
pub(crate) struct Hosted<G: Game> {
    /// Its key while it is hosted (given by [`Hosts::push`]).
    key: Key,
    name: String,
    authority: Authority<G>,
    /// The level it was built from (what `Hosting::restored` is told after a load).
    level: Option<String>,
    recorder: Option<Recording>,
    /// What happens in its episodes (`Observed::chronicler`), while it is recorded: each kept
    /// episode's lines go into its run with it.
    chronicler: Option<Box<dyn Chronicler>>,
    chronicle: Chronicle,
    /// Where it is kept between runs, under its lease's epoch, if it is: the game's own
    /// partitions and founded places, and an instance the game keeps (`Instance::keep`), which is
    /// saved there as it is let go (`saves`).
    store: Option<Store>,
    /// The tick of the last state handed to the writer thread.
    last_saved: Option<u64>,
    /// The ticks it stepped since they last went to the writer, for its journal (taken where it
    /// stepped, `Hosted::tick`), and why one could not be taken, if one could not.
    journal: Vec<JournalTick>,
    journal_error: Option<String>,
    /// It stepped since its journal was last flushed (`saves`).
    unflushed: bool,
    /// Records written under its lease's epoch so far: those of characters nobody plays here
    /// (`messages`).
    record_seq: u64,
    /// Newcomers routed here since its last step: they count against its vacancies until the
    /// world has taken them in.
    routed: u32,
    /// Who asked for each op queued for its next step, in order.
    asked: Vec<Asker>,
    /// Hosted because an operator `visit`ed it, or as an instance the rules sent someone to
    /// (`Hosting::instance`), not by the server's configuration: nobody is routed here at sign-in,
    /// and the public listing leaves it out.
    on_demand: bool,
    /// A place a player founded (`Hosting::charter`).
    founded: bool,
    /// The lease it is hosted under (none: hosted for a `visit`, known to this node only).
    epoch: Option<Epoch>,
    /// Being let go at the control plane's word (`Unhost`): its players are on their way out
    /// until this deadline, then it is dropped.
    unhosting: Option<Instant>,
    /// Whether it stepped this tick (`threads`): only then is it asked what it sends.
    stepped: bool,
    /// Since when (in the server's ticks) it could be let go, if it could (`release`).
    vacant_since: Option<u64>,
    /// What its last directory report said, and whether it stepped since (`directory`).
    reported: Option<directory::Reported>,
    unreported: bool,
    /// Its recent states, while it could be screened live.
    history: History<G::Command>,
    /// The signals of its last few ticks ([`KEPT_SIGNAL_TICKS`]), oldest first: each session's
    /// next state carries those it has not been sent.
    signals: VecDeque<integra_kernel::Signals>,
    /// What its last tick cost, part by part (`costs`).
    costs: TickCosts,
    /// Its way into its level's table of costs, which its ticks are put in: the simulation
    /// hands it over before the partition's first tick here (`Rules::begin`).
    tally: Option<Tally>,
}

/// How many ticks of signals a partition keeps for its sessions' next states: more than the
/// most ticks between two states.
pub(crate) const KEPT_SIGNAL_TICKS: u64 = 2 * MAX_STATE_INTERVAL as u64;

/// Why a client was not seated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotSeated {
    /// Refused, and why (for people).
    Refused(Refusal, String),
}

pub struct Config {
    pub seed: u64,
    pub bots: u32,
    /// The link every bot seated here plays through ([`Authority::join_bot_as`]): none puts them
    /// in the server's present, with nothing in their way.
    pub bot_link: Link,
    /// Where this session's recordings go: one directory per partition under it.
    pub record: Option<PathBuf>,
    /// Simulated network conditions for every client, both ways (testing; none by default).
    pub link: SimLink,
    /// Where the partitions are kept between runs (`--worlds`, opened once); `None` neither
    /// loads nor saves.
    pub worlds: Option<Arc<dyn Backend>>,
    /// A world `worlds` holds that this build cannot take on starts the whole game over
    /// (`Server::unfit`): a standalone server's, whose worlds are its own. A node of a fleet
    /// refuses to host it instead.
    pub start_over: bool,
    /// Save every persistent partition this often, in ticks (and on shutdown).
    pub save_every: u64,
    /// Build and send every client its state every this many ticks ([`state_interval`]); the
    /// partitions step every tick regardless.
    pub state_every: u32,
    /// The threads partitions step and views are built on ([`threads`]).
    pub threads: usize,
    /// The simulation thread's end of the fleet.
    pub fleet: Port,
    /// Where analytics goes (`analytics`): offered, never waited for.
    pub analytics: integra_analytics::Sink,
}

/// A running simulation thread.
pub struct Started<C> {
    pub handle: GameHandle<C>,
    /// Ends with the first save that could not be written, if one could not.
    pub thread: JoinHandle<Result<(), String>>,
}

/// What a client gets once seated.
#[derive(Debug, Clone)]
pub struct Joined {
    /// What the network side refers to the client by from now on.
    pub session: u64,
    pub actor: ActorId,
    pub partition: String,
    /// What its writer tells the simulation of its link ([`Rate::adapt`]).
    pub health: Arc<LinkHealth>,
}

/// Where a join is answered.
type JoinReply = oneshot::Sender<Result<Joined, NotSeated>>;

/// Start the simulation thread, hosting nothing until the control plane says what (`fleet`).
pub fn start<G: Observed + Hosting + Toolkit>(config: Config) -> Result<Started<G::Command>, String> {
    let (tx, rx) = channel(CONTROL_INBOX);
    let (inputs, input_rx) = channel(INBOX);
    let (says, say_rx) = channel(SAY_INBOX);
    let stopping = Arc::new(AtomicBool::new(false));
    let metrics = Arc::new(Metrics::default());
    let (stop, stats) = (stopping.clone(), metrics.clone());
    #[cfg(test)]
    let (crash, crashing) = {
        let crash = Arc::new(AtomicBool::new(false));
        (crash.clone(), crash)
    };
    // Replays expire with the build: only the runs this one can replay are listed.
    let catalogue = match config.record.as_deref().and_then(Path::parent) {
        Some(runs) => Catalogue::load::<G>(runs),
        None => Catalogue::default(),
    };
    if !catalogue.past.is_empty() {
        println!("integra-server: {} battles kept from earlier sessions can be replayed", catalogue.past.len());
    }
    let server_frames = Arc::new(ContentFrames::default());
    let frames = server_frames.clone();
    let link = config.link;
    // The simulation thread is one of its threads: it runs every batch, and the workers help.
    let pool = Pool::new(config.threads).map_err(|e| format!("cannot start the worker threads: {e}"))?;
    let thread = thread::Builder::new()
        .name("simulation".into())
        .spawn(move || {
            #[cfg_attr(not(test), expect(unused_mut))]
            let mut server = Server::<G>::new(config, pool, catalogue, frames, stop, stats);
            #[cfg(test)]
            {
                server.crash = crashing;
            }
            server
                .run(rx, input_rx, say_rx)
                .map_err(|e| format!("the simulation stopped: {e}"))
        })
        .map_err(|e| e.to_string())?;
    let catalog = Arc::new(catalog::<G>());
    Ok(Started {
        handle: GameHandle {
            tx,
            inputs,
            says,
            stopping,
            metrics,
            link,
            frames: server_frames,
            catalog,
            #[cfg(test)]
            crash,
        },
        thread,
    })
}

/// Whether bots may be seated in `hosted`: a partition that would take in a newcomer who is
/// nobody in particular.
fn takes_bots<G: Observed + Hosting>(hosted: &Hosted<G>) -> bool {
    !hosted.on_demand && hosted.room(G::admission(hosted.authority.partition().world(), 0)).is_some()
}

/// The simulation thread's state.
pub(crate) struct Server<G: Game> {
    /// Content nodes as they go on the wire, shared with every session's writer; let go of as
    /// the store is collected.
    frames: Arc<ContentFrames>,
    hosted: Hosts<G>,
    sessions: BTreeMap<u64, Session>,
    next_session: u64,
    seed: u64,
    /// The link bots play through (`Config::bot_link`).
    bot_link: Link,
    /// Ticks between states (`Config::state_every`).
    state_every: u32,
    /// The worker threads: the partitions step on them (`threads`) and every client's view is
    /// built on them (`replication`), this thread among them.
    pool: Pool,
    /// What stepping a partition has been costing, and building views: what says how many
    /// workers each is worth waking (`integra_host::Site`).
    stepping: Site,
    views: Views,
    /// Destinations departures named that are not hosted (each logged once).
    unknown: BTreeSet<String>,
    /// Messages dropped (`Hosting::messages`), each kind logged once: `(why, partition)`, the
    /// destination not hosted here, or the sender of a body too long or of too many in a tick.
    dropped: BTreeSet<(Dropped, String)>,
    /// The minute (Unix seconds / 60) the partitions were last told the time in.
    last_minute: Option<u64>,
    stopping: Arc<AtomicBool>,
    metrics: Arc<Metrics>,
    /// The game's operator tools, and the server's own.
    tools: Vec<Tool>,
    driver: Vec<Tool>,
    /// Where this session's recordings go (a partition hosted on demand is recorded there too).
    record: Option<PathBuf>,
    /// Partitions being built or loaded, off this thread.
    building: Vec<Building<G>>,
    /// Where durable partitions are kept; `None` keeps nothing.
    worlds: Option<Arc<dyn Backend>>,
    /// Bots no place took in yet, seated as partitions that take them are hosted
    /// ([`Server::seat_waiting_bots`]).
    waiting_bots: u32,
    /// How many bots the server seats (`Config::bots`): seated again after the game starts over.
    bots: u32,
    /// Save every persistent partition this often, in ticks.
    save_every: u64,
    /// The fleet: what goes to it, what comes from it ([`Port`]).
    port: Port,
    /// This node, once registered.
    me: Option<Me>,
    /// Admissions issued and not yet used, by ticket (`fleet`).
    tickets: HashMap<String, Ticket>,
    /// Partitions let go at the control plane's word for a move (`Unhost` with nowhere to send
    /// their players): the control plane hears `Unhosted` once their last save is written.
    handing_back: Vec<(String, Epoch, Arc<Done>)>,
    /// Other nodes' watchers of episodes screened here, by the id their screenings know them by
    /// (`screens::REMOTE` set), and the next such id.
    remote: HashMap<u64, Remote>,
    next_remote: u64,
    /// This node's number for the next episode watched on another node.
    next_watch: u64,
    /// The fleet's episodes as the control plane last listed them (`screens`).
    fleet_episodes: Vec<FleetEpisode>,
    /// What this node shows changed since the control plane last heard it.
    shown_changed: bool,
    /// Joins and admissions waiting for the control plane to host their partition here.
    parked: Vec<Parked>,
    /// Moves to partitions hosted elsewhere, waiting for the fleet's answer, by number.
    away: HashMap<u64, fleet::Away>,
    next_away: u64,
    /// Records the rules changed since they last went to the control plane.
    records: Vec<RecordWrite>,
    /// Sessions that ended, whose claims are released once their partition stepped past their
    /// leaving (so the records of that last step go first).
    leaving: Vec<Leaving>,
    /// Done once the stores the game's start-over erased are gone: what is hosted after waits.
    erased: Option<Arc<Done>>,
    /// Whether a stored world this build cannot take on starts the game over (`Config::start_over`),
    /// and whether this server asked for that and waits for the control plane's `Reset`.
    start_over: bool,
    starting_over: bool,
    /// The slowest tick since the last heartbeat.
    slowest: Duration,
    /// The episodes there are to watch, and the screenings showing them: live ones by hosted
    /// partition, replays by session. What they report comes in on `reports`.
    catalogue: Catalogue,
    live_screens: BTreeMap<Key, Screen<G::Command>>,
    replays: BTreeMap<u64, Screen<G::Command>>,
    reports: WriteReceiver<Report>,
    report: std::sync::mpsc::Sender<Report>,
    /// Partitions let go whose last save the writer has not written yet, by name: hosting one
    /// again loads it only once its save is written (`Save::Partition`'s `written`).
    written: BTreeMap<String, Arc<Done>>,
    /// How many partitions were let go since the server started.
    released: u64,
    /// Instances asked for or being made ahead of travellers (`prewarm`), by name, with the
    /// server's tick they were asked for at.
    prewarming: BTreeMap<String, u64>,
    /// Instances let go for being vacant, by name, with the server's tick they were let go at:
    /// not prewarmed again for `prewarm::COOL_DOWN`.
    cooling: BTreeMap<String, u64>,
    /// Directory reports not taken yet ([`Server::take_reports`]).
    directory: Vec<integra_cluster::PartitionReport>,
    /// What every level's rules cost (`costs`).
    rules: Rules,
    /// Where analytics goes (`analytics`), and the account each identity seated here plays for:
    /// a fact names the identity, analytics the account.
    analytics: integra_analytics::Sink,
    accounts: HashMap<u64, u64>,
    /// Tests: the server stops as a crash would (`GameHandle::crash`).
    #[cfg(test)]
    pub(crate) crash: Arc<AtomicBool>,
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// A simulation hosting nothing yet, as `config` says, stepping and building views on `pool`.
    pub(crate) fn new(
        config: Config,
        pool: Pool,
        catalogue: Catalogue,
        frames: Arc<ContentFrames>,
        stopping: Arc<AtomicBool>,
        metrics: Arc<Metrics>,
    ) -> Server<G> {
        let (report, reports) = std::sync::mpsc::channel();
        Server {
            frames,
            hosted: Hosts::new(),
            sessions: BTreeMap::new(),
            next_session: 1,
            seed: config.seed,
            bot_link: config.bot_link,
            state_every: config.state_every,
            pool,
            stepping: Site::new(),
            views: Views::new(),
            unknown: BTreeSet::new(),
            dropped: BTreeSet::new(),
            last_minute: None,
            stopping,
            metrics,
            tools: G::tools(),
            driver: driver_tools::<G>(),
            record: config.record,
            building: Vec::new(),
            worlds: config.worlds,
            waiting_bots: config.bots,
            bots: config.bots,
            save_every: config.save_every,
            port: config.fleet,
            me: None,
            tickets: HashMap::new(),
            handing_back: Vec::new(),
            remote: HashMap::new(),
            next_remote: 0,
            next_watch: 0,
            fleet_episodes: Vec::new(),
            shown_changed: true,
            parked: Vec::new(),
            away: HashMap::new(),
            next_away: 1,
            records: Vec::new(),
            leaving: Vec::new(),
            erased: None,
            start_over: config.start_over,
            starting_over: false,
            slowest: Duration::ZERO,
            catalogue,
            live_screens: BTreeMap::new(),
            replays: BTreeMap::new(),
            reports,
            report,
            written: BTreeMap::new(),
            released: 0,
            prewarming: BTreeMap::new(),
            cooling: BTreeMap::new(),
            directory: Vec::new(),
            rules: Rules::default(),
            analytics: config.analytics,
            accounts: HashMap::new(),
            #[cfg(test)]
            crash: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    fn run(
        mut self,
        mut rx: Receiver<ToGame>,
        mut inputs: Receiver<Input<G::Command>>,
        mut says: Receiver<Said>,
    ) -> Result<(), String> {
        let save_every = self.save_every;
        let period = Duration::from_secs_f64(1.0 / G::TICK_HZ as f64);
        let mut next_tick = Instant::now();
        // The Authority takes times as plain seconds; this is their zero.
        let epoch = next_tick;
        let seconds = |at: Instant| at.saturating_duration_since(epoch).as_secs_f64();
        // Saves and journals are taken here and written elsewhere, so a slow disk never stalls a
        // tick (`saves`).
        let (writes, writer) = start_writer();
        let mut ticks: u64 = 0;
        // While the loop runs behind: since when, and how many ticks it has not run.
        let mut stalled: Option<(Instant, u64)> = None;
        // Set once the writer stopped on an error (or fell too far behind): the server stops with
        // it.
        let mut failed: Option<SaveError> = None;

        'ticks: loop {
            if self.stopping.load(Ordering::Relaxed) || rx.is_closed() {
                break;
            }
            let tick_started = Instant::now();
            let mut laps = Laps::new(tick_started);
            // 0. The time, for rules that follow the calendar: every partition is told it on its
            //    first tick here, then once a minute, as the minute turns.
            let unix = unix_now();
            if self.last_minute != Some(unix / 60) {
                self.last_minute = Some(unix / 60);
                for hosted in &mut self.hosted {
                    hosted.authority.time(unix);
                }
            }
            // What the fleet said: the control plane's word, other nodes' mail, bots and
            // admissions, how moves out turned out.
            if let Err(e) = self.poll_fleet(&writes) {
                failed = Some(e);
                break;
            }
            laps.lap("fleet");
            // 1. Bounded controls, followed by bounded inputs from a separate queue.
            for _ in 0..CONTROLS_PER_TICK {
                match rx.try_recv() {
                    Ok(ToGame::Join(joining)) => {
                        let Joining { who, partition, found, rates, states, content, controls, kick, peer, reply } =
                            *joining;
                        if reply.is_closed() || states.is_closed() {
                            continue;
                        }
                        if let Err(why) = G::check_record(&who.record) {
                            let _ = reply.send(Err(NotSeated::Refused(Refusal::Incompatible, why)));
                            continue;
                        }
                        let seat = Seat { who, rates, states: Arc::new(states), content, controls, kick, peer };
                        if let Err(e) = self.join(seat, partition, found, reply, &writes) {
                            failed = Some(e);
                            break 'ticks;
                        }
                    }
                    Ok(ToGame::Leave { session, why }) => {
                        if let Some(s) = self.end_session(session, why) {
                            println!(
                                "integra-server: {} left `{}` ({} connected)",
                                s.actor,
                                self.hosted.get(s.partition).map_or("", |h| h.name.as_str()),
                                self.sessions.len()
                            );
                        }
                    }
                    Ok(ToGame::Redeem { ticket, reply }) => {
                        let _ = reply.send(self.redeem(&ticket));
                    }
                    Ok(ToGame::Inspect { partition, filter, reply }) => {
                        let found = match &partition {
                            Some(name) => self.index_of(name).ok_or_else(|| format!("no partition `{name}`")),
                            None => self.hosted.first().map(|h| h.key).ok_or_else(|| "no partition is hosted".into()),
                        };
                        let _ = reply.send(found.map(|i| self.hosted[i].authority.partition().inspect(&filter)));
                    }
                    Ok(ToGame::Status { reply }) => {
                        let _ = reply.send(self.status());
                    }
                    Ok(ToGame::Op { request, reply }) => self.api_op(request, reply),
                    Ok(ToGame::SessionOp { session, id, tool, args }) => self.session_op(session, id, tool, args),
                    Ok(ToGame::LiveData { files }) => {
                        for index in self.hosted.keys() {
                            let args = json!({ "files": files, "level": self.hosted[index].level });
                            self.request_op(index, None, LIVE_DATA_TOOL, &args, Asker::Log, "live data");
                        }
                    }
                    Ok(ToGame::Screen { session, ask }) => self.screen(session, ask),
                    Ok(ToGame::Rate { session, interval }) => {
                        if let Some(session) = self.sessions.get_mut(&session) {
                            session.rate.ask(interval, self.state_every);
                        }
                    }
                    Err(TryRecvError::Disconnected) => break 'ticks,
                    Err(TryRecvError::Empty) => break,
                }
            }

            for _ in 0..INPUTS_PER_TICK {
                let Ok(Input { session, epoch, seq, command, arrived }) = inputs.try_recv() else { break };
                if let Some(s) = self.sessions.get(&session)
                    && s.epoch == epoch
                {
                    self.hosted[s.partition].authority.submit(s.actor, seq, command, seconds(arrived));
                }
            }
            // Words are said where the speaker is now (after any move), as their character.
            for _ in 0..SAYS_PER_TICK {
                let Ok(Said { session, text }) = says.try_recv() else { break };
                if let Some(s) = self.sessions.get(&session) {
                    self.hosted[s.partition].authority.say(s.actor, &s.name, text);
                }
            }
            let closed: Vec<u64> =
                self.sessions.iter().filter(|(_, s)| s.states.is_closed()).map(|(id, _)| *id).collect();
            for id in closed {
                self.end_session(id, Ended::WriterClosed);
            }

            laps.lap("controls");
            // 2. One tick of every partition that has anything to do, side by side, recorded
            //    (`threads`).
            let now = seconds(Instant::now());
            self.rules.begin(&mut self.hosted);
            self.step_partitions();
            self.facts();
            laps.lap("step");
            if let Err(e) = self.journal(&writes) {
                failed = Some(e);
                break;
            }
            laps.lap("journal");

            // 3. What the rules earned for anyone is kept for the control plane, what they sent
            //    other partitions goes into those partitions' next tick (or to their nodes), then
            //    actors the rules sent elsewhere change partition (with their records) before
            //    anyone sees a new state, and partitions made off this thread are hosted.
            self.keep_records();
            self.deliver();
            self.transfer();
            if let Err(e) = self.host_built(&writes) {
                failed = Some(e);
                break;
            }
            laps.lap("handovers");

            // Episodes: what goes on, what the screenings say, and whether those watching may
            // still watch from where they stand.
            self.episodes(ticks);
            while let Ok(Report::Over { session, key, why }) = self.reports.try_recv() {
                if session & REMOTE != 0 {
                    if self.remote.get(&session).is_some_and(|r| r.key == key) {
                        self.stop_remote(session, Some(why));
                    }
                } else if self.sessions.get(&session).and_then(|s| s.screening.as_ref()).is_some_and(|w| w.key == key) {
                    self.stop_watching(session, Some(why));
                }
            }
            if ticks.is_multiple_of(G::TICK_HZ.max(1) as u64) {
                self.check_spectators();
            }

            // 4. A save now and then, taken here, written elsewhere. Once a second, instances
            //    nobody needs any more are let go, and the control plane hears what changed: the
            //    records, the claims released, what the directory keeps of every partition that
            //    stepped, and how busy this node is.
            laps.lap("episodes");
            ticks += 1;
            self.whereabouts(ticks);
            if ticks.is_multiple_of(G::TICK_HZ.max(1) as u64) {
                if let Err(e) = self.release(ticks, &writes) {
                    failed = Some(e);
                    break;
                }
                self.prewarm(ticks);
                self.report_directory();
                self.fleet_chores();
            }
            laps.lap("chores");
            if save_every > 0
                && ticks.is_multiple_of(save_every)
                && let Err(e) = self.save_all(&writes, false)
            {
                failed = Some(e);
                break;
            }
            laps.lap("save");

            // 5. Every tick, how early each client's command came (or that none had), kept as
            //    the worst since its last state. Then, to every client whose state tick it is (each
            //    has its own rate, `Rate`), the new state: its own view of its partition, with its
            //    own ack, after the content it names that the client has not been sent (never
            //    filtered: the roots of the full world, taken once per partition). Games that hide
            //    nothing share one snapshot per partition. Between state ticks no view is built.
            //    Once a second, each session's rate follows what its writer saw of its link.
            let simulated = tick_started.elapsed();
            for session in self.sessions.values_mut() {
                let authority = &self.hosted[session.partition].authority;
                if authority.acked(session.actor) > 0 {
                    let waited = authority.buffered(session.actor, now);
                    if let Some(waited) = waited {
                        session.commands.queue.record((waited.max(0.0) * 1e6) as u64);
                    }
                    let margin = waited.map_or(integra_protocol::LATE_MARGIN_MS, |s| (s * 1000.0) as f32);
                    session.margin = Some(session.margin.map_or(margin, |worst| worst.min(margin)));
                }
            }
            let collecting = ticks.is_multiple_of(G::TICK_HZ.max(1) as u64);
            if collecting {
                for session in self.sessions.values_mut() {
                    if let Some(interval) = session.rate.adapt(self.state_every) {
                        let _ =
                            session.controls.try_send(Control::Message(ServerMsg::Rate { interval: interval as u8 }));
                    }
                }
            }
            let sending = self.sessions.values().any(|s| s.rate.due(ticks));
            let mut too_slow = Vec::new();
            let mut replicated = None;
            if collecting || sending {
                let replication_started = Instant::now();
                // In hosted order (`Hosts::position`).
                let roots: Vec<Vec<ContentHash>> =
                    self.hosted.iter().map(|h| G::content(h.authority.partition().world())).collect();
                if collecting {
                    self.collect(&roots);
                }
                let content = replication_started.elapsed();
                if sending {
                    let (slow, mut spent) = self.send_states(&roots, ticks, tick_started);
                    too_slow = slow;
                    spent.content += content;
                    replicated = Some((spent, replication_started.elapsed()));
                }
            }
            for (id, kind, why) in too_slow {
                if let Some(session) = self.end_session(id, Ended::TooSlow) {
                    println!(
                        "integra-server: {} (`{}`) dropped: {why} ({} connected)",
                        session.actor,
                        session.account,
                        self.sessions.len()
                    );
                    session.kick.kick(kind, why);
                }
            }

            {
                let mut timed = self.metrics.ticks.lock().unwrap();
                timed.simulation.record_duration(simulated);
                if let Some((spent, replication)) = replicated {
                    timed.views(&spent.views);
                    timed.content.record_duration(spent.content);
                    timed.replication.record_duration(replication);
                }
                timed.tick.record_duration(tick_started.elapsed());
            }
            laps.lap("states");
            laps.say_if_slow(ticks, || self.rules.slowest(&self.hosted));
            self.slowest = self.slowest.max(tick_started.elapsed());
            if ticks.is_multiple_of(TELEMETRY_EVERY * G::TICK_HZ.max(1) as u64) {
                self.telemetry(&writes);
            }

            // 6. Wait for the next tick. When far behind (a stall), resume pacing from now rather
            //    than running a burst of catch-up ticks, and say once it is over how long the
            //    simulation stood still: every client saw its inputs go unanswered meanwhile.
            next_tick += period;
            let now = Instant::now();
            if next_tick > now {
                if let Some((since, skipped)) = stalled.take() {
                    eprintln!(
                        "integra-server: the simulation stalled for {:.1} s ({skipped} ticks not run): the machine \
                         could not keep up (CPU or memory starved?)",
                        (now - since).as_secs_f64()
                    );
                }
                thread::sleep(next_tick - now);
            } else if now - next_tick > period * 5 {
                let behind = (now - next_tick).as_secs_f64() / period.as_secs_f64();
                stalled.get_or_insert((tick_started, 0)).1 += behind as u64;
                next_tick = now;
            }
        }
        #[cfg(test)]
        if self.crash.load(Ordering::Relaxed) {
            // As if the process died here: nothing more is saved, flushed or said, and every
            // connection drops.
            for session in self.sessions.values() {
                session.kick.close();
            }
            let _ = writes.send(Save::Crash);
            drop(writes);
            let _ = writer.join();
            return Ok(());
        }
        if failed.is_none() {
            // A writer that stops now says why below.
            let _ = self.save_all(&writes, true);
        }
        for hosted in &mut self.hosted {
            if let Some(r) = hosted.recorder.take() {
                r.finish(hosted.authority.partition());
            }
        }
        // Every session ends, and the control plane hears the last records and claims.
        self.leave_fleet();
        // Once every last save is written and every journal flushed, the control plane hears this
        // node lets each partition it held a lease on go: it gives them to other nodes at once.
        drop(writes);
        writer.join().map_err(|_| "the save writer panicked".to_string())??;
        match failed {
            Some(SaveError(why)) => Err(why.unwrap_or_else(|| "the save writer stopped".into())),
            None => {
                self.hand_back();
                Ok(())
            }
        }
    }
}

impl<G: Observed> Hosted<G> {
    /// A partition to host, recorded under `record` (as `record/<name>`) if that is set, its
    /// clients sent their states every `state_every` ticks (what its linked bots see by).
    #[allow(clippy::too_many_arguments)]
    fn new(
        name: String,
        level: Option<String>,
        partition: Partition<G>,
        store: Option<Store>,
        record: Option<&std::path::Path>,
        seed: u64,
        state_every: u32,
        on_demand: bool,
    ) -> Result<Hosted<G>, String> {
        let recorder = match record {
            Some(dir) => {
                let dir = dir.join(&name);
                let recorder = Recording::start(&dir, &partition, seed)
                    .map_err(|e| format!("cannot record to {}: {e}", dir.display()))?;
                Some(recorder)
            }
            None => None,
        };
        let chronicler = recorder.as_ref().and_then(|_| G::chronicler());
        let mut authority = Authority::new(partition);
        authority.set_state_interval(state_every);
        Ok(Hosted {
            key: Key(0),
            name,
            authority,
            level,
            recorder,
            chronicler,
            chronicle: Chronicle::default(),
            store,
            last_saved: None,
            journal: Vec::new(),
            journal_error: None,
            unflushed: false,
            record_seq: 0,
            routed: 0,
            asked: Vec::new(),
            on_demand,
            founded: false,
            epoch: None,
            unhosting: None,
            stepped: false,
            vacant_since: None,
            reported: None,
            unreported: true,
            history: History::new(),
            signals: VecDeque::new(),
            costs: TickCosts::default(),
            tally: None,
        })
    }

    fn log_account(&mut self, actor: ActorId, account: &str, character: &str) {
        if let Some(recorder) = &mut self.recorder {
            recorder.account(self.authority.partition().tick(), actor, account, character);
        }
    }

    /// How many more newcomers this partition takes right now, by its own account less those
    /// already sent here since it last stepped; `None` if it takes none.
    fn room(&self, admission: Admission) -> Option<u32> {
        match admission {
            Admission::Open { vacancies: u32::MAX } => Some(u32::MAX),
            Admission::Open { vacancies } => Some(vacancies.saturating_sub(self.routed)).filter(|&v| v > 0),
            Admission::Home | Admission::Closed => None,
        }
    }
}

/// A tick slower than this is said, part by part ([`Laps`]), as it ends.
const SLOW_TICK: Duration = Duration::from_millis(250);

/// How long each part of one tick of the simulation took: said when the tick was slow
/// ([`SLOW_TICK`]), so a stall names the part that stood still (the partitions' own step, the
/// fleet, a save taken, the states sent) rather than leaving it to guesswork.
struct Laps {
    started: Instant,
    last: Instant,
    parts: Vec<(&'static str, Duration)>,
}

impl Laps {
    fn new(started: Instant) -> Laps {
        Laps { started, last: started, parts: Vec::new() }
    }

    /// The part `name` ended now.
    fn lap(&mut self, name: &'static str) {
        let now = Instant::now();
        self.parts.push((name, now - self.last));
        self.last = now;
    }

    /// Say a slow tick, its slowest parts first; where the slowest was the partitions' step,
    /// with what `step` says of it (the slowest partition and its costliest rules).
    fn say_if_slow(&self, tick: u64, step: impl FnOnce() -> Option<String>) {
        let total = self.last - self.started;
        if total < SLOW_TICK {
            return;
        }
        let mut parts: Vec<&(&str, Duration)> = self.parts.iter().filter(|(_, d)| !d.is_zero()).collect();
        parts.sort_by(|a, b| b.1.cmp(&a.1));
        let stepping = parts.first().filter(|(name, _)| *name == "step").and_then(|_| step());
        let parts: Vec<String> =
            parts.iter().take(4).map(|(name, d)| format!("{name} {:.0} ms", d.as_secs_f64() * 1000.0)).collect();
        eprintln!(
            "integra-server: tick {tick} of the simulation took {:.0} ms: {}{}",
            total.as_secs_f64() * 1000.0,
            parts.join(", "),
            stepping.map(|s| format!("; {s}")).unwrap_or_default()
        );
    }
}
