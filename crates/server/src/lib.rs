//! # integra-server
//!
//! The game's authoritative partitions on one simulation thread (the only place in integra that
//! reads a clock), WebSocket clients, a small JSON API for agents and tools, and the browser
//! client served from `--www` ([`files`]: content-hashed assets kept for good, the rest checked
//! on every use). Every session is recorded to `runs/` (one recording per partition) so it can be
//! replayed, inspected and forked with the `integra` CLI.
//!
//! **A fleet of servers** (`integra_cluster`, [`fleet`]). Every server runs in one of three roles
//! (`--role`). A *standalone* server (the default) is a fleet of one: it runs the control plane
//! (`integra_control`: accounts, characters, the directory of partitions, leases, founding) in its
//! own process, keeping it in `--control-db` (by default `control.db` beside the worlds
//! directory), and is its one node, in the one region [`fleet::LOCAL_REGION`]. A *control*
//! server is the control plane alone, for a fleet of nodes that connect to it at
//! `--control-addr` (the regions are `--regions`, the game's own partitions live in
//! `--home-region`); over HTTP it signs players in (`/session`), lists the places
//! (`/partitions`) and shows operators the fleet (`/api/fleet`), and serves the browser client.
//! A *node* hosts the partitions the control plane at `--control` gives it, in its `--region`,
//! where clients reach it at `--public-url` and other nodes at `--peer-addr`. The control plane
//! and the nodes share one secret, the fleet key (`--fleet-key-file`, or `INTEGRA_FLEET_KEY`),
//! which every link between them is sealed with.
//!
//! What a node hosts is the control plane's to say: the game's own partitions
//! (`Hosting::partitions`; the one level `--level` names; or, for a game with none, the world
//! `Game::init` builds), each a durable place stored in `--worlds` (a directory, or an object
//! store's URL: `s3://bucket/prefix`, `integra_objects`; the nodes of a fleet share one) under the
//! epoch of the lease the control plane gives it ([`integra_host::Store`]): a snapshot every
//! `--save-every-secs` and on shutdown, and every tick between in its journal, so a crash loses
//! only the ticks the journal had not put yet (`integra_host::JOURNAL_FLUSH`; not with
//! `--ephemeral` or `--level`: nothing is kept). A node that
//! stops hands its partitions back once they are written, and the control plane gives them to
//! other nodes at once; one that goes silent for `--lease-secs` loses them to others (waiting
//! `--grace-secs` for one in their region first). Either way the next node loads what was stored:
//! the newest save, and every tick journaled after it. Players are routed to a partition when they sign
//! in, on whichever node hosts it (a client signing in on another node is told to go there), and
//! moved between partitions as the rules decide ([`game`]), across nodes too. Where the game's
//! places are founded by players (`Hosting::founded_places`), a newcomer chooses a place or founds
//! one (at most `--max-founded`), kept like the game's own. Instances the rules send players to
//! are placed on demand on a node of the players' region, and let go once nobody needs them; those
//! the game keeps (`Instance::keep`) are kept beside the rest too.
//!
//! What is stored must fit this build: a standalone server whose control plane's database, or a
//! world of whose stored worlds, another game, format or schema wrote starts the whole game
//! over by itself (as `reset_game` does: every world, founded place and account erased, the
//! `--seed-admin` account kept with its login) instead of refusing to start. So does one whose
//! world the game refuses once loaded (`Hosting::restored`: a level laid out differently now), as
//! it is hosted (`game::Server::unfit`).
//!
//! The game's data is read when the server starts, from `--data` ([`data`]), before any world
//! exists: the rules play by it, and every browser is sent it, so a page plays by the very files
//! its server does (a client of other data is refused, and told to reload). A development server
//! started with `--live-data` follows those files ([`live_data`]): a change is applied to every
//! running world, without a restart.
//!
//! Clients may watch episodes (`Observed::episodes`: a fight) instead of their own world, live a
//! while behind or replayed from the recordings, by screenings that run beside the simulation
//! ([`screenings`]), from the episodes [`episodes`] lists.
//!
//! Generic over the game: a game's own binary calls [`main`] with its game type (a
//! [`Game`](integra_kernel::Game) that is also [`Hosting`], [`Observed`] and [`Toolkit`]) and
//! where its browser client and its data are, e.g.
//! `integra_server::main::<MyGame>("my-game/www", "my-game/data")`. Nothing here knows which game
//! it serves, nor where its client and its data live.
//!
//! Players sign in with the control plane's accounts and play as one of their characters at a time
//! (`--max-characters` each); each is sent only its own view of the world
//! (`Game::view`), at most `--state-hz` times a second, no more often than its client asks and
//! less often while its link cannot carry them; every connection is limited ([`net`]); the JSON API is for operators only
//! ([`api`]), except the public `/partitions` listing. Operators also use tools ([`game`]): the
//! game's dev toolkit and the server's own, from the API (`/api/tools`, `/api/op`) and, for admin
//! accounts (`--admin`, `--seed-admin`), from an in-game panel.

mod api;
mod data;
mod episodes;
mod files;
mod fleet;
mod game;
mod live_data;
mod net;
mod priority;
mod proxies;
mod recording;
mod reset;
mod screen;
mod screenings;
mod session;
mod stop;
mod telemetry;
#[cfg(test)]
mod tests;
mod timer_resolution;
#[cfg(test)]
mod toy;

use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::FromRef;
use axum::routing::get;
use axum::serve::ListenerExt;
use clap::{CommandFactory, FromArgMatches, Parser, ValueEnum};
use integra_cluster::{Build, FleetKey, NodeInfo, Peers, Region, control_link, key, peers};
use integra_control::{Control, ControlConfig, OpenError};
use integra_host::Backend;
use integra_kernel::{Game, Hosting, Observed, Toolkit};

use crate::fleet::plane::ControlService;
use crate::fleet::{ControlLink, Fleet, LOCAL_REGION};
pub use crate::game::{GameHandle, Joined, Started, catalog, driver_tools};
use crate::net::Guard;
use crate::proxies::Proxies;

/// What a server is in its fleet (`--role`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Role {
    /// A fleet of one: the control plane in this process, and its one node.
    Standalone,
    /// The control plane of a fleet of nodes, and nothing else.
    Control,
    /// A node of a fleet whose control plane is elsewhere (`--control`).
    Node,
}

/// Command-line options of a game server.
#[derive(Parser)]
#[command(name = "integra-server", version, about = "The authoritative integra game server.")]
pub struct Args {
    /// What this server is in its fleet: a fleet of one (standalone), a fleet's control plane, or
    /// one of its nodes.
    #[arg(long, value_enum, default_value_t = Role::Standalone)]
    pub role: Role,
    /// Address to listen on (HTTP and WebSocket).
    #[arg(long, default_value = "0.0.0.0:7878")]
    pub addr: SocketAddr,
    /// Directory with the browser client (index.html and what it loads). Required unless the
    /// game's binary supplies a default.
    #[arg(long)]
    pub www: PathBuf,
    /// Directory a game's builder writes what it built for the browser client into (its build
    /// jobs run natively for the worlds this server hosts), served under `/built/` ([`files::built`]).
    /// None: nothing is served there, and the client builds everything itself.
    #[arg(long)]
    pub built: Option<PathBuf>,
    /// The game's data directory (its `pack.json` says what of it is read): what the rules play by
    /// and every browser is sent ([`data`]). Required unless the game's binary supplies a
    /// default.
    #[arg(long)]
    pub data: PathBuf,
    /// World seed (on a generated map, also the map's seed).
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// Host just this one of the game's named levels (not saved) instead of the game's own
    /// partitions (standalone and control: the control plane's choice).
    #[arg(long)]
    pub level: Option<String>,
    /// Where this node keeps the partitions it hosts between runs: a directory, or an object
    /// store's URL (`s3://bucket/prefix`, `file:///path`, `memory:///`: `integra_objects`). The
    /// nodes of a fleet share one.
    #[arg(long, default_value = "worlds")]
    pub worlds: String,
    /// Neither load nor save anything: start fresh, keep nothing (the control plane's database
    /// too).
    #[arg(long)]
    pub ephemeral: bool,
    /// How often every persistent partition is saved (and on shutdown), in seconds.
    #[arg(long, default_value_t = 30)]
    pub save_every_secs: u64,
    /// How many times a second each client is sent its state at most (`game`: every `TICK_HZ /
    /// state_hz`th tick; a client may ask for fewer, and a strained link is sent fewer). It must divide the game's tick
    /// rate, at most `integra_protocol::MAX_STATE_INTERVAL` ticks apart. 60, a state every tick of a
    /// 60 Hz game: against 30, a fight's others are drawn about 17 ms more recently, a command's round
    /// trip is about 7 ms shorter, and over WebTransport losing 1% of its packets others freeze 0.5
    /// times a minute, not 7.5. It costs 1.5 to 2 times the bytes, twice the views the server builds
    /// and the states a client restores, and over a WebSocket losing packets twice the stalls (each
    /// lost packet holds the stream up). `cargo bench -p shinobi-society --bench netcode --
    /// --state-every 2` plays the fight at 30.
    #[arg(long, default_value_t = 60)]
    pub state_hz: u32,
    /// The threads the simulation works on, the simulation thread among them (`integra_host::Pool`):
    /// partitions step side by side on them and every client's view is built on them. The workers
    /// sleep until a tick's work warrants waking them, so more threads than the load needs cost
    /// nothing; 0: one for every core.
    #[arg(long, default_value_t = 0)]
    pub threads: usize,
    /// The threads the sockets are served on ([`runtime`]): every client's reader and writer,
    /// the HTTP API and the fleet's links. Few on purpose: a state frame is some tens of
    /// microseconds of work, and every further thread that may take it is one more to wake and
    /// put back to sleep for it. 0: one for every [`SEATS_A_NET_THREAD`] of `--max-players`, at
    /// most one a core.
    #[arg(long, default_value_t = 0)]
    pub net_threads: usize,
    /// Open the game in this machine's default browser once the server listens (a server run
    /// beside the player, as the Run dialog's `local-server` does).
    #[arg(long)]
    pub open: bool,
    /// Record this machine's screen (a monitor, 0 the first) beside the session's recording, in
    /// `<recording>/screen/`: what a player beside the server saw (Windows, with ffmpeg).
    #[arg(long, value_name = "MONITOR")]
    pub record_screen: Option<u32>,
    /// The ffmpeg that records the screen (`--record-screen`).
    #[arg(long, default_value = "ffmpeg")]
    pub ffmpeg: PathBuf,
    /// How long the screen recording is kept (minutes), but what is around a flight log's arrival
    /// (a mark, an anomaly), which is kept with the session.
    #[arg(long, default_value_t = 30)]
    pub screen_minutes: u64,
    /// Bots to seat, in the first partition hosted here that takes them.
    #[arg(long, default_value_t = 0)]
    pub bots: u32,
    /// The one-way latency every bot plays through (ms): it sees the others that far and a
    /// timeline's buffer in the past, its commands take that long to arrive and what the server
    /// says of them as long to come back, and it paces them by that, as a player's client would
    /// (`integra_host::Link`). 0 (with no jitter) seats bots in the server's present.
    #[arg(long, default_value_t = 0)]
    pub bot_latency_ms: u64,
    /// Up to this much more on every bot's link, at random, keeping order (ms).
    #[arg(long, default_value_t = 0)]
    pub bot_jitter_ms: u64,
    /// Where session recordings go (one directory per session).
    #[arg(long, default_value = "runs")]
    pub runs: PathBuf,
    /// Do not record the session.
    #[arg(long)]
    pub no_record: bool,
    /// Where player analytics goes (`integra_analytics`: `raw/<day>/` under it). By default
    /// `analytics` beside the worlds directory (in the working directory when `--worlds` is a URL).
    #[arg(long)]
    pub analytics_dir: Option<PathBuf>,
    /// No player analytics (as with `--ephemeral`).
    #[arg(long)]
    pub no_analytics: bool,
    /// Testing: add this much one-way latency to every client, each direction (ms).
    #[arg(long, default_value_t = 0)]
    pub sim_latency_ms: u64,
    /// Testing: add up to this much more, at random, keeping message order (ms).
    #[arg(long, default_value_t = 0)]
    pub sim_jitter_ms: u64,
    /// Testing: lose this share of every client's packets, each way (percent): each costs a TCP
    /// retransmission that holds back everything after it.
    #[arg(long, default_value_t = 0.0)]
    pub sim_loss_percent: f32,
    /// Testing: cap every client's link at this many kilobits a second, each way (0: no cap).
    #[arg(long, default_value_t = 0)]
    pub sim_kbps: u32,
    /// The UDP port WebTransport listens on, beside the WebSocket, for browsers that have it
    /// (`net::webtransport`; the page asks `GET /webtransport`); by default the HTTP port's
    /// number (UDP and TCP ports are apart), 0 for any free one.
    #[arg(long)]
    pub webtransport_port: Option<u16>,
    /// No WebTransport: every client plays over the WebSocket.
    #[arg(long)]
    pub no_webtransport: bool,
    /// WebTransport's certificate chain (PEM), for production; without it, a self-signed one is
    /// made at start-up (and again before it expires), which a page takes by its hash.
    #[arg(long, requires = "webtransport_key")]
    pub webtransport_cert: Option<PathBuf>,
    /// The private key (PEM) of `--webtransport-cert`.
    #[arg(long, requires = "webtransport_cert")]
    pub webtransport_key: Option<PathBuf>,
    /// The control plane's database (accounts, characters, the fleet's durable partitions);
    /// standalone and control only. By default `control.db` beside the worlds directory (in the
    /// working directory when `--worlds` is a URL).
    #[arg(long)]
    pub control_db: Option<PathBuf>,
    /// Bearer token for `/api/*`. Without one, the API answers only this machine (loopback).
    #[arg(long, env = "INTEGRA_ADMIN_TOKEN", hide_env_values = true)]
    pub admin_token: Option<String>,
    /// Accounts that are admins (offered the operator tools in game), besides those the control
    /// plane says are; each must exist. Repeatable, or comma-separated in `INTEGRA_ADMINS`
    /// (standalone and control only).
    #[arg(long = "admin", env = "INTEGRA_ADMINS", value_delimiter = ',')]
    pub admins: Vec<String>,
    /// Ensure this admin account exists (standalone and control only). Without an explicit
    /// password, generate one and keep it in `<control-db>.admin-password` across starts.
    #[arg(long)]
    pub seed_admin: Option<String>,
    /// The password the seeded admin account uses, including if it already exists.
    #[arg(long, env = "INTEGRA_SEED_ADMIN_PASSWORD", hide_env_values = true)]
    pub seed_admin_password: Option<String>,
    /// Characters one account keeps at most (it plays one at a time).
    #[arg(long, default_value_t = 4)]
    pub max_characters: usize,
    /// Players this node seats at most (bots not counted).
    #[arg(long, default_value_t = 32)]
    pub max_players: usize,
    /// Open connections allowed from one address (players behind one router share one).
    #[arg(long, default_value_t = 8)]
    pub max_connections_per_ip: usize,
    /// Reverse proxies in front of this server (an address, or a network as `address/prefix`;
    /// repeatable, or comma-separated in `INTEGRA_TRUSTED_PROXIES`): a request from one is taken to
    /// come from the client address it names in `--client-ip-header`, for every per-address limit,
    /// sign-in and the operator API's loopback rule ([`proxies`]).
    #[arg(long = "trusted-proxy", env = "INTEGRA_TRUSTED_PROXIES", value_delimiter = ',')]
    pub trusted_proxies: Vec<proxies::Network>,
    /// The header a trusted proxy names its client's address in (`cf-connecting-ip` behind
    /// Cloudflare); of a list, its last entry, the one the proxy appended.
    #[arg(long, default_value = "x-forwarded-for")]
    pub client_ip_header: axum::http::HeaderName,
    /// The most places players may found in the fleet, where the game's places are founded by
    /// players (`Hosting::founded_places`).
    #[arg(long, default_value_t = 32)]
    pub max_founded: usize,
    /// A node silent this long (seconds) loses its partitions to others (standalone and
    /// control).
    #[arg(long, default_value_t = integra_control::LEASE.as_secs())]
    pub lease_secs: u64,
    /// A partition whose node was lost waits this long (seconds) for a node of its region before
    /// any node will do (standalone and control).
    #[arg(long, default_value_t = integra_control::GRACE.as_secs())]
    pub grace_secs: u64,
    /// A place whose people have mostly played from another region this long (seconds) moves to
    /// a node there, once nobody is in it (standalone and control).
    #[arg(long, default_value_t = integra_control::FOLLOW.as_secs())]
    pub follow_secs: u64,
    /// Control: where the nodes of the fleet connect.
    #[arg(long, default_value = "0.0.0.0:7879")]
    pub control_addr: SocketAddr,
    /// Control: the fleet's regions, a JSON file holding an array of
    /// `{"id", "name", "latitude", "longitude"}` (ids from 1; hundredths of a degree).
    #[arg(long)]
    pub regions: Option<PathBuf>,
    /// Control: the region the game's own partitions live in (the first of `--regions` if not
    /// given).
    #[arg(long)]
    pub home_region: Option<String>,
    /// Node: where the fleet's control plane listens (its `--control-addr`).
    #[arg(long)]
    pub control: Option<SocketAddr>,
    /// Node: the region this node is in, one of the fleet's by name.
    #[arg(long)]
    pub region: Option<String>,
    /// Node: where clients reach this node, a WebSocket URL (`wss://node-3.eu.example.com/ws`).
    #[arg(long)]
    pub public_url: Option<String>,
    /// Node: where this node listens for the other nodes, an address they can reach it at.
    #[arg(long)]
    pub peer_addr: Option<SocketAddr>,
    /// Control and node: a file holding the fleet key (64 hex digits).
    #[arg(long)]
    pub fleet_key_file: Option<PathBuf>,
    /// Control and node: the fleet key itself (64 hex digits), when no `--fleet-key-file` is
    /// given; prefer the environment to the command line.
    #[arg(long, env = "INTEGRA_FLEET_KEY", hide_env_values = true)]
    pub fleet_key: Option<String>,
    /// Development: watch the game's data files in `--data` (the directories
    /// `Hosting::live_data` names) and apply every change to the running worlds ([`live_data`]).
    #[arg(long)]
    pub live_data: bool,
}

#[cfg(test)]
impl Args {
    /// A standalone server's options, every one at its default.
    pub(crate) fn for_tests() -> Args {
        Args::parse_from(["integra-server", "--www", "www", "--data", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data")])
    }
}

/// What every request handler of a node shares.
pub(crate) struct AppState<C> {
    pub game: GameHandle<C>,
    pub fleet: Arc<Fleet>,
    pub guard: Arc<Guard>,
    /// Who a request comes from, behind the proxies trusted (`--trusted-proxy`).
    pub proxies: Arc<Proxies>,
    pub admin_token: Option<Arc<str>>,
    /// Who an operator's `reset_game` from the API is done as (`--seed-admin`).
    pub seed_admin: Option<String>,
    /// Characters one account keeps at most (`--max-characters`).
    pub max_characters: usize,
    /// Where players' flight logs are kept (`<recording>/flights`; none when not recording).
    pub flights: Option<Arc<Path>>,
    /// Where pages' journals are kept (`<recording>/journals`; none when not recording).
    pub journals: Option<Arc<Path>>,
    /// Where pictures of players' last moments are kept (`<recording>/shots`; none when not
    /// recording).
    pub shots: Option<Arc<Path>>,
    /// The screen being recorded (`--record-screen`), which keeps what is around a flight log.
    pub screen: Option<Arc<screen::Screen>>,
    /// The fingerprint of the data served (`integra_data::fingerprint`), which a client's
    /// `Hello` must name.
    pub data: u64,
    /// Where analytics goes (offered, never waited for), and what the browsers' events have used
    /// of it lately (`api::events`).
    pub analytics: integra_analytics::Sink,
    pub events: Arc<api::Events>,
}

impl<C> Clone for AppState<C> {
    fn clone(&self) -> Self {
        AppState {
            game: self.game.clone(),
            fleet: self.fleet.clone(),
            guard: self.guard.clone(),
            proxies: self.proxies.clone(),
            admin_token: self.admin_token.clone(),
            seed_admin: self.seed_admin.clone(),
            max_characters: self.max_characters,
            flights: self.flights.clone(),
            journals: self.journals.clone(),
            shots: self.shots.clone(),
            screen: self.screen.clone(),
            data: self.data,
            analytics: self.analytics.clone(),
            events: self.events.clone(),
        }
    }
}

/// What every request handler of a control server shares.
#[derive(Clone)]
pub(crate) struct ControlState {
    pub control: ControlLink,
    pub guard: Arc<Guard>,
    pub proxies: Arc<Proxies>,
    pub admin_token: Option<Arc<str>>,
}

impl<C> FromRef<AppState<C>> for Arc<Proxies> {
    fn from_ref(state: &AppState<C>) -> Self {
        state.proxies.clone()
    }
}

impl FromRef<ControlState> for Arc<Proxies> {
    fn from_ref(state: &ControlState) -> Self {
        state.proxies.clone()
    }
}

/// Parse the command line and serve game `G` until asked to stop, its browser client from `www`
/// and its data from `data` unless `--www` and `--data` say otherwise (the game's binary knows
/// where they are; the engine does not).
pub fn main<G: Observed + Hosting + Toolkit>(
    www: &'static str,
    data: &'static str,
) -> Result<(), Box<dyn std::error::Error>> {
    let matches = Args::command()
        .mut_arg("www", |arg| arg.default_value(www).required(false))
        .mut_arg("data", |arg| arg.default_value(data).required(false))
        .get_matches();
    let args = Args::from_arg_matches(&matches)?;
    priority::claim_normal();
    let _fine = timer_resolution::Fine::raise();
    runtime(&args)?.block_on(serve::<G>(args))
}

/// The seats one socket thread serves by default (`--net-threads 0`). One thread writes several
/// thousand state frames a second (`net::writer`), a hundred players or so at 60 states a second;
/// this leaves it a good share of that for what else it serves.
pub const SEATS_A_NET_THREAD: usize = 64;

/// The runtime the sockets are served on: `--net-threads` workers, and by default one for every
/// [`SEATS_A_NET_THREAD`] seats. The simulation and the views are not its work (they have threads
/// of their own, `--threads`), so it needs few: tokio wakes another worker to look for work
/// whenever one finds some, and with one a core a server of ten clients spent as long in the
/// kernel putting workers to sleep and waking them as it spent on the states themselves.
pub fn runtime(args: &Args) -> std::io::Result<tokio::runtime::Runtime> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let workers = match args.net_threads {
        0 => args.max_players.div_ceil(SEATS_A_NET_THREAD).clamp(1, cores),
        n => n,
    };
    tokio::runtime::Builder::new_multi_thread().worker_threads(workers).thread_name("integra-net").enable_all().build()
}

/// Serve game `G` with these options until asked to stop (Ctrl-C, SIGTERM, a close request on
/// Windows: `stop`), then save and close as [`serve_until`] does.
pub async fn serve<G: Observed + Hosting + Toolkit>(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let stop = stop::requests()?;
    serve_until::<G>(args, async {
        let why = stop.await;
        println!("integra-server: asked to stop ({why}): saving and closing every connection");
    })
    .await?;
    println!("integra-server: stopped");
    Ok(())
}

/// Serve game `G` in the role `args` says until `shutdown` resolves, then save, close every
/// connection and return once the final saves are written (so a server can be stopped and
/// started again in one process).
pub async fn serve_until<G: Observed + Hosting + Toolkit>(
    args: Args,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    game::state_interval::<G>(args.state_hz)?;
    let served = Arc::new(data::Served::new(data::load(&args.data)?)?);
    serve_stopping::<G>(args, served, async {
        shutdown.await;
        Stop::Clean
    })
    .await
}

/// How a server stops once asked to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// Saved, every journal flushed, its partitions handed back.
    Clean,
    /// Tests: as if the process died (`GameHandle::crash`): nothing more saved or said.
    #[cfg(test)]
    Crash,
}

/// Run with the process's prepared game data, stopping as `shutdown` says once it resolves.
async fn serve_stopping<G: Observed + Hosting + Toolkit>(
    args: Args,
    served: Arc<data::Served>,
    shutdown: impl Future<Output = Stop> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    // The address is held before any stored data is read: a second server started on the same
    // data stops here, before it could start the game over under the one already serving it.
    let port = std::net::TcpListener::bind(args.addr)?;
    port.set_nonblocking(true)?;
    match args.role {
        Role::Control => serve_control::<G>(&args, port, served, async { _ = shutdown.await }).await,
        Role::Standalone | Role::Node => serve_node::<G>(&args, port, served, shutdown).await,
    }
}

/// What every node and the control plane must run.
fn build<G: Game>() -> Build {
    Build {
        game: G::NAME.to_string(),
        schema: G::schema().fingerprint(),
        protocol: integra_protocol::PROTOCOL_VERSION,
        commit: integra_host::commit().map(String::from),
    }
}

/// The control plane `args` describe, keeping `db`, for a fleet of `regions` whose game
/// partitions live in `home`, waiting `adopt` for the nodes holding leases after it opens.
fn control_config<G: Hosting>(
    args: &Args,
    db: Option<PathBuf>,
    regions: Vec<Region>,
    home: String,
    adopt: Duration,
) -> ControlConfig {
    ControlConfig {
        db,
        build: build::<G>(),
        regions,
        home,
        seed: args.seed,
        level: args.level.clone(),
        max_characters: args.max_characters,
        max_founded: args.max_founded,
        seed_admin: args.seed_admin.clone(),
        lease: Duration::from_secs(args.lease_secs),
        grace: Duration::from_secs(args.grace_secs),
        follow: Duration::from_secs(args.follow_secs),
        adopt,
    }
}

/// A standalone server's control plane, keeping `db`: one region, its own.
pub(crate) fn standalone_config<G: Hosting>(args: &Args, db: Option<PathBuf>) -> ControlConfig {
    let local = Region { id: 1, name: LOCAL_REGION.into(), latitude: 0, longitude: 0 };
    control_config::<G>(args, db, vec![local], LOCAL_REGION.into(), Duration::ZERO)
}

/// The reverse proxies trusted to name their clients (`--trusted-proxy`, `--client-ip-header`).
fn proxies(args: &Args) -> Arc<Proxies> {
    Proxies::new(args.trusted_proxies.clone(), args.client_ip_header.clone())
}

/// Where the control plane keeps what it keeps: `--control-db`, else `control.db` beside the
/// worlds directory (in the working directory when the worlds are an object store's); nowhere
/// with `--ephemeral`.
fn control_db(args: &Args) -> Option<PathBuf> {
    (!args.ephemeral).then(|| control_db_path(args))
}

fn control_db_path(args: &Args) -> PathBuf {
    args.control_db.clone().unwrap_or_else(|| beside_worlds(args, "control.db"))
}

/// `name` beside the worlds directory (in the working directory when the worlds are an object
/// store's).
fn beside_worlds(args: &Args, name: &str) -> PathBuf {
    let dir = if args.worlds.contains("://") { None } else { Path::new(&args.worlds).parent() };
    dir.unwrap_or(Path::new("")).join(name)
}

/// Player analytics (`--analytics-dir`): off with `--no-analytics` or `--ephemeral`. Its writer is
/// a thread of its own, which ends once every handle on the sink is gone.
fn analytics(args: &Args) -> Result<integra_analytics::Sink, String> {
    if args.no_analytics || args.ephemeral {
        return Ok(integra_analytics::Sink::off());
    }
    let dir = args.analytics_dir.clone().unwrap_or_else(|| beside_worlds(args, "analytics"));
    let config = integra_analytics::Config {
        dir: dir.clone(),
        node: format!("{}-{}", args.region.as_deref().unwrap_or(LOCAL_REGION), args.addr.port()),
        build: integra_host::commit().unwrap_or("unknown").to_string(),
        queue: integra_analytics::QUEUE,
    };
    let (sink, _writer) = integra_analytics::Sink::start(config).map_err(|e| format!("analytics: {e}"))?;
    println!("integra-server: player analytics written under {}", dir.display());
    Ok(sink)
}

/// Open the control plane `config` describes. When what it keeps (or a world of `worlds`, the
/// worlds this server's own node keeps) does not fit this build, the game starts over first:
/// every account but the `--seed-admin` one erased, and every world.
fn open_control<G: Hosting>(
    config: ControlConfig,
    args: &Args,
    worlds: Option<&Arc<dyn Backend>>,
) -> Result<Control<G>, Box<dyn std::error::Error>> {
    let why = match worlds.and_then(reset::unfit_worlds::<G>) {
        Some(why) => why,
        None => match Control::<G>::open(config.clone()) {
            Ok(control) => return Ok(control),
            Err(OpenError::Incompatible(why)) => why,
            Err(e) => return Err(e.into()),
        },
    };
    println!("integra-server: stored data does not fit this build ({why}); starting the game over");
    Control::<G>::start_over(&config, args.seed_admin.as_deref())?;
    if let Some(worlds) = worlds {
        reset::erase(worlds)?;
    }
    Ok(Control::<G>::open(config)?)
}

/// Make `--admin` admins, and seed `--seed-admin`.
fn seed_admins<G: Hosting>(control: &Control<G>, args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let missing = control.grant_admin(&args.admins)?;
    if !missing.is_empty() {
        return Err(format!("--admin names accounts that do not exist: {}", missing.join(", ")).into());
    }
    if let Some(name) = &args.seed_admin {
        if let Some(password) = &args.seed_admin_password {
            control.seed_admin(name, password)?;
            println!("integra-server: admin account `{name}` uses the configured password");
        } else {
            let mut path = control_db_path(args).into_os_string();
            path.push(".admin-password");
            let path = PathBuf::from(path);
            let password =
                saved_admin_password(&path).map_err(|e| format!("admin password file {}: {e}", path.display()))?;
            control.seed_admin(name, &password)?;
            println!("integra-server: admin account `{name}` password is saved in {}", path.display());
        }
    }
    let admins = match control.admins() {
        admins if admins.is_empty() => "none".to_string(),
        admins => admins.join(", "),
    };
    println!("integra-server: {} accounts (admins: {admins})", control.count());
    Ok(())
}

fn saved_admin_password(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(password) => return Ok(password.trim_end().to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    // Publish only a complete file. Concurrent starts keep the first password published.
    let temporary = path.with_extension(format!("admin-password-{}.tmp", key::token()));
    let password = key::token()[..32].to_string();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let written = writeln!(file, "{password}").and_then(|()| file.sync_all());
    drop(file);
    let published = written.and_then(|()| fs::hard_link(&temporary, path));
    let removed = fs::remove_file(temporary);
    match published {
        Ok(()) => {
            removed?;
            Ok(password)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            removed?;
            Ok(fs::read_to_string(path)?.trim_end().to_string())
        }
        Err(e) => Err(e),
    }
}

/// The fleet's key: a control server's and a node's links are sealed with it.
fn fleet_key(args: &Args) -> Result<FleetKey, Box<dyn std::error::Error>> {
    match (&args.fleet_key_file, &args.fleet_key) {
        (Some(path), _) => Ok(FleetKey::from_file(path)?),
        (None, Some(hex)) => Ok(FleetKey::from_hex(hex)?),
        (None, None) => Err("the fleet key is needed: --fleet-key-file <path>, or INTEGRA_FLEET_KEY (hex)".into()),
    }
}

/// Game traffic is many small frames; without TCP_NODELAY, Nagle's algorithm holds them back
/// for tens of milliseconds.
fn no_delay(tcp: &mut tokio::net::TcpStream) {
    if let Err(e) = tcp.set_nodelay(true) {
        eprintln!("integra-server: cannot set TCP_NODELAY: {e}");
    }
}

/// The listener HTTP is served on: TCP, without delay.
type HttpListener = axum::serve::TapIo<tokio::net::TcpListener, fn(&mut tokio::net::TcpStream)>;

/// `port` as the tokio listener HTTP is served on.
fn http_listener(port: &std::net::TcpListener) -> std::io::Result<HttpListener> {
    // A duplicated socket does not keep the original's non-blocking mode everywhere (on Windows
    // it starts blocking), and a blocking accept stalls the runtime: every request hangs.
    let socket = port.try_clone()?;
    socket.set_nonblocking(true)?;
    Ok(tokio::net::TcpListener::from_std(socket)?.tap_io(no_delay as fn(&mut tokio::net::TcpStream)))
}

/// Serve the control plane of a fleet: to its nodes at `--control-addr`, and over HTTP on `port`.
async fn serve_control<G: Observed + Hosting + Toolkit>(
    args: &Args,
    port: std::net::TcpListener,
    served: Arc<data::Served>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let key = fleet_key(args)?;
    let path = args.regions.as_ref().ok_or("a control server needs --regions <file>")?;
    let regions: Vec<Region> =
        serde_json::from_slice(&std::fs::read(path)?).map_err(|e| format!("--regions {}: {e}", path.display()))?;
    let home = args
        .home_region
        .clone()
        .or_else(|| regions.first().map(|r| r.name.clone()))
        .ok_or("--regions names no region")?;
    let lease = Duration::from_secs(args.lease_secs);
    // After a restart, the nodes holding leases have a lease's time to register again.
    let config = control_config::<G>(args, control_db(args), regions, home, lease);
    let control = open_control::<G>(config, args, None)?;
    seed_admins(&control, args)?;
    tokio::spawn(control.clone().watch());
    let service = ControlService::new(control);
    let nodes = tokio::net::TcpListener::bind(args.control_addr).await?;
    let serving = tokio::spawn(control_link::serve(nodes, key, service.clone()));
    // Its own HTTP asks it over a link of its own, as a node would.
    let (caller, _pushes) = control_link::pair(service);
    let admin_token = args.admin_token.clone().filter(|t| !t.is_empty()).map(Arc::<str>::from);
    let state = ControlState {
        control: ControlLink::fixed(caller),
        guard: Guard::new(0, args.max_connections_per_ip),
        proxies: proxies(args),
        admin_token,
    };
    let app = Router::new()
        .route(
            "/session",
            axum::routing::post(session::authenticate)
                .layer(axum::extract::DefaultBodyLimit::max(integra_protocol::MAX_CLIENT_MESSAGE)),
        )
        .route("/partitions", get(api::partitions))
        .route("/api/fleet", get(api::fleet))
        .route("/api/fleet/move", axum::routing::post(api::fleet_move))
        .merge(data::router(served))
        .merge(args.built.as_deref().map(files::built).unwrap_or_default())
        .fallback_service(files::router(&args.www))
        .with_state(state);
    println!(
        "integra-server: the control plane of {} on http://{} (/session, /partitions, /api/fleet, /api/fleet/move, /data); nodes connect to {}",
        G::NAME,
        args.addr,
        args.control_addr
    );
    let served = axum::serve(http_listener(&port)?, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown)
        .await;
    serving.abort();
    Ok(served?)
}

/// Serve game `G` as a node of a fleet (standalone: of its own) on `port` until `shutdown`.
async fn serve_node<G: Observed + Hosting + Toolkit>(
    args: &Args,
    port: std::net::TcpListener,
    served: Arc<data::Served>,
    shutdown: impl Future<Output = Stop> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    // One backend for every stored world, opened once.
    let worlds = if !args.ephemeral && args.level.is_none() {
        Some(integra_objects::open(&args.worlds).map_err(|e| format!("--worlds {}: {e}", args.worlds))?)
    } else {
        None
    };
    let capacity = args.max_players as u32;
    let mut tasks = Vec::new();
    let (peers, connect, info, serving_peers): (Peers, fleet::Connect, NodeInfo, _) = match args.role {
        Role::Node => {
            let key = fleet_key(args)?;
            let control = args.control.ok_or("a node needs --control <address of its control plane>")?;
            let region = args.region.clone().ok_or("a node needs --region <name>")?;
            let url = args.public_url.clone().ok_or("a node needs --public-url <ws url>")?;
            let peer = args.peer_addr.ok_or("a node needs --peer-addr <address>")?;
            let listener = tokio::net::TcpListener::bind(peer).await?;
            let dial = key.clone();
            let connect: fleet::Connect = Box::new(move || {
                let key = dial.clone();
                Box::pin(async move { control_link::connect(control, &key).await })
            });
            let info = NodeInfo { region, url, peer, build: build::<G>(), capacity };
            (Peers::new(key.clone()), connect, info, Some((listener, key)))
        }
        _ => {
            let config = standalone_config::<G>(args, control_db(args));
            let control = open_control::<G>(config, args, worlds.as_ref())?;
            seed_admins(&control, args)?;
            tasks.push(tokio::spawn(control.clone().watch()));
            let service = ControlService::new(control);
            let connect: fleet::Connect = Box::new(move || {
                let service = service.clone();
                Box::pin(async move { Ok(control_link::pair(service)) })
            });
            let info = NodeInfo {
                region: LOCAL_REGION.into(),
                url: format!("ws://{}/ws", args.addr),
                peer: SocketAddr::from(([127, 0, 0, 1], 0)),
                build: build::<G>(),
                capacity,
            };
            // Nobody else is in its fleet: its peers are never used.
            (Peers::new(FleetKey::generate()), connect, info, None)
        }
    };
    let started = fleet::start(peers, info.peer);
    let fleet = started.fleet.clone();
    let hosting = started.port.hosting.clone();
    let dispatching = tokio::spawn(fleet::dispatch(fleet.clone(), started.requests));
    tasks.push(tokio::spawn(fleet::run_control(fleet.clone(), connect, info, hosting, started.caller, started.me)));
    if let Some((listener, key)) = serving_peers {
        let service = Arc::new(fleet::peer::PeerService { fleet: fleet.clone() });
        tasks.push(tokio::spawn(async move {
            if let Err(e) = peers::serve(listener, key, service).await {
                eprintln!("integra-server: serving the other nodes stopped: {e}");
            }
        }));
    }

    let admin_token = args.admin_token.clone().filter(|t| !t.is_empty()).map(Arc::<str>::from);
    let analytics = analytics(args)?;
    let record = (!args.no_record).then(|| {
        // Recording directories must be unique, even for servers started within one second.
        let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        args.runs.join(format!("session-{started}"))
    });
    let game::Started { handle: game, thread: simulation_thread } = game::start::<G>(game::Config {
        seed: args.seed,
        bots: args.bots,
        bot_link: integra_host::Link { latency_ms: args.bot_latency_ms, jitter_ms: args.bot_jitter_ms },
        record: record.clone(),
        link: net::SimLink {
            link: integra_host::Link { latency_ms: args.sim_latency_ms, jitter_ms: args.sim_jitter_ms },
            loss_percent: args.sim_loss_percent,
            kbps: args.sim_kbps,
        },
        worlds: worlds.clone(),
        start_over: args.role == Role::Standalone,
        save_every: args.save_every_secs * G::TICK_HZ as u64,
        state_every: game::state_interval::<G>(args.state_hz)?,
        threads: game::threads(args.threads),
        fleet: started.port,
        analytics: analytics.clone(),
    })?;

    let screen = match (args.record_screen, &record) {
        (None, _) => None,
        (Some(_), None) => {
            return Err("--record-screen keeps the screen beside the session's recording: not with --no-record".into());
        }
        (Some(monitor), Some(dir)) => {
            let options = screen::Options {
                monitor,
                ffmpeg: args.ffmpeg.clone(),
                keep: Duration::from_secs(args.screen_minutes * 60),
            };
            Some(screen::start(&options, &dir.join("screen"))?)
        }
    };
    let state = AppState {
        game: game.clone(),
        fleet: fleet.clone(),
        guard: Guard::new(args.max_players, args.max_connections_per_ip),
        proxies: proxies(args),
        admin_token: admin_token.clone(),
        seed_admin: args.seed_admin.clone(),
        max_characters: args.max_characters,
        flights: record.as_ref().map(|dir| Arc::from(dir.join("flights").as_path())),
        journals: record.as_ref().map(|dir| Arc::from(dir.join("journals").as_path())),
        shots: record.as_ref().map(|dir| Arc::from(dir.join("shots").as_path())),
        screen: screen.clone(),
        data: integra_data::fingerprint().ok_or("the game's data is not loaded")?,
        analytics,
        events: Arc::default(),
    };
    // WebTransport beside the WebSocket, on UDP.
    let webtransport = if args.no_webtransport {
        None
    } else {
        let addr = SocketAddr::new(args.addr.ip(), args.webtransport_port.unwrap_or(port.local_addr()?.port()));
        let options =
            net::webtransport::Options { addr, cert: args.webtransport_cert.clone(), key: args.webtransport_key.clone() };
        Some(net::webtransport::listen(&options).await?)
    };
    let offer = webtransport.as_ref().map(|listening| listening.offer.clone());
    let webtransport_port = offer.as_ref().map(|offer| offer.read().unwrap().port);
    let webtransport = webtransport.map(|listening| tokio::spawn(net::webtransport::serve::<G>(listening, state.clone())));
    let app = Router::new()
        .route(
            "/webtransport",
            get(move || {
                let offer = offer.clone();
                async move {
                    use axum::response::IntoResponse;
                    match offer {
                        Some(offer) => net::webtransport::offer(offer).await.into_response(),
                        None => axum::http::StatusCode::NOT_FOUND.into_response(),
                    }
                }
            }),
        )
        .route(
            "/session",
            axum::routing::post(session::authenticate)
                .layer(axum::extract::DefaultBodyLimit::max(integra_protocol::MAX_CLIENT_MESSAGE)),
        )
        .route("/ws", get(net::upgrade::<G>))
        .route("/api/status", get(api::status::<G::Command>))
        .route("/api/fleet", get(api::fleet))
        .route("/api/fleet/move", axum::routing::post(api::fleet_move))
        .route("/api/world", get(api::world::<G::Command>))
        .route("/api/tools", get(api::tools::<G::Command>))
        .route("/api/op", axum::routing::post(api::op::<G::Command>))
        .route(
            "/api/flight",
            axum::routing::post(api::flight::<G::Command>)
                .layer(axum::extract::DefaultBodyLimit::max(api::MAX_FLIGHT_BYTES)),
        )
        .route(
            "/api/shots",
            axum::routing::post(api::shots::<G::Command>)
                .layer(axum::extract::DefaultBodyLimit::max(api::MAX_SHOTS_BYTES)),
        )
        .route(
            "/api/journal",
            axum::routing::post(api::journal::<G::Command>)
                .layer(axum::extract::DefaultBodyLimit::max(api::MAX_JOURNAL_UPLOAD_BYTES)),
        )
        .route(
            "/api/events",
            axum::routing::post(api::events::<G::Command>)
                .layer(axum::extract::DefaultBodyLimit::max(api::MAX_EVENTS_BYTES)),
        )
        .route("/partitions", get(api::partitions))
        .merge(data::router(served.clone()))
        .merge(args.built.as_deref().map(files::built).unwrap_or_default())
        .fallback_service(files::router(&args.www))
        .with_state(state);

    let listener = http_listener(&port)?;
    println!(
        "integra-server: {} on http://{} as a {} (ws /ws, api /api/status /api/fleet /api/world /api/tools /api/op, public /partitions /data, players' /api/flight /api/shots /api/journal /api/events)",
        G::NAME,
        args.addr,
        match args.role {
            Role::Node => "node",
            _ => "standalone server",
        }
    );
    if args.open {
        open_browser(&format!("http://localhost:{}", args.addr.port()));
    }
    match &worlds {
        Some(worlds) => println!(
            "integra-server: worlds kept in {}, saved every {} s and journaled every tick",
            worlds.location(),
            args.save_every_secs
        ),
        None => println!("integra-server: worlds not saved"),
    }
    match webtransport_port {
        Some(port) => println!(
            "integra-server: WebTransport on UDP port {port} ({}), offered at /webtransport",
            if args.webtransport_cert.is_some() { "its certificate" } else { "a self-signed certificate" }
        ),
        None => println!("integra-server: no WebTransport: WebSocket only"),
    }
    println!("integra-server: {} ticks a second, states to clients {} a second", G::TICK_HZ, args.state_hz);
    if args.sim_latency_ms + args.sim_jitter_ms > 0 || args.sim_loss_percent > 0.0 || args.sim_kbps > 0 {
        println!(
            "integra-server: simulating {} ms + 0..{} ms one-way latency, {}% loss and a {} to every client",
            args.sim_latency_ms,
            args.sim_jitter_ms,
            args.sim_loss_percent,
            if args.sim_kbps > 0 { format!("{} kbps cap", args.sim_kbps) } else { "no bandwidth cap".into() }
        );
    }
    println!(
        "integra-server: /api/* {}",
        if admin_token.is_some() { "needs the admin token" } else { "answers loopback only" }
    );
    if let Some(dir) = &record {
        println!("integra-server: recording to {}", dir.display());
    }
    if let (Some(monitor), Some(dir)) = (args.record_screen, &record) {
        println!(
            "integra-server: recording monitor {monitor} to {}, kept {} min, longer around flight logs",
            dir.join("screen").display(),
            args.screen_minutes
        );
    }
    let parts: Vec<String> = served
        .sizes()
        .map(|(part, bytes, brotli)| format!("{part} {} kB ({} kB brotli)", bytes >> 10, brotli >> 10))
        .collect();
    println!("integra-server: data from {}, served at /data/<part>.idata: {}", args.data.display(), parts.join(", "));
    if args.live_data {
        match G::live_data() {
            dirs if dirs.is_empty() => eprintln!("integra-server: --live-data: {} names no data to watch", G::NAME),
            // It ends by itself with the simulation.
            dirs => drop(live_data::watch(args.data.clone(), dirs, game.clone())),
        }
    }
    // The simulation stops first: it saves, then closes every session, so the connections end
    // and the listener's graceful shutdown has nothing left to wait for.
    let stopping = game.clone();
    let served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            match shutdown.await {
                Stop::Clean => stopping.shutdown(),
                #[cfg(test)]
                Stop::Crash => stopping.crash(),
            }
        })
        .await;
    game.shutdown();
    if let Some(screen) = screen {
        tokio::task::spawn_blocking(move || screen.stop()).await?;
    }
    if let Some(webtransport) = webtransport {
        webtransport.abort();
    }
    let simulated = tokio::task::spawn_blocking(move || simulation_thread.join()).await?;
    // The last records and claims the simulation handed the fleet go out before the links close,
    // and are taken: the control plane handles a link's notices in order before its next call, so
    // the answer to one more call says they are in.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        let _ = dispatching.await;
        let _ = fleet.control.call(&integra_cluster::ControlRequest::Locate { partition: String::new() }).await;
    })
    .await;
    for task in tasks {
        task.abort();
    }
    simulated.map_err(|_| "simulation thread panicked")??;
    Ok(served?)
}

/// Open `url` in the default browser of the machine the server runs on. A failure is said and
/// left at that: the server runs either way, and the address is in its log.
fn open_browser(url: &str) {
    let opener = if cfg!(windows) {
        std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = opener {
        eprintln!("integra-server: cannot open a browser at {url}: {e}");
    }
}
