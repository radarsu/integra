//! Sessions: handshake and sign-in, then inputs in and states out, under limits, over a
//! WebSocket or WebTransport (`transport`, `webtransport`).
//!
//! Nothing a client sends is trusted beyond what it is. Every connection must, in order:
//!
//! 1. come from an address with fewer than `--max-connections-per-ip` connections open;
//! 2. send a `Hello` within [`HANDSHAKE`]: this protocol, this game, this schema, this data
//!    (`--data`), and an [`Auth`](integra_protocol::Auth) that signs it in (a `Hello` of another
//!    protocol is told to reload). Accounts are the fleet's control plane's (`fleet`): it is asked, from here, who a
//!    name and password or a token is. A ticket ([`Auth::Ticket`](integra_protocol::Auth)) is
//!    this node's own: issued when it admitted a player another node sent here (or one this
//!    node's sign-in routed here), good once for `game::TICKET_LIFE`, it says who plays which
//!    character in which partition, and nothing more is asked;
//! 3. play one of the account's characters ([`Play`]): the one it names, one it makes (a name
//!    the control plane takes, a profile the game accepts), or the one the server picks (the one
//!    a match still holds, else the only one; where the game needs no profile, an account with
//!    none gets one named after it). Otherwise, and for a `Hello` that deletes one or asks for the
//!    list, it is answered `Characters` (and the connection closed): the account's characters,
//!    and why its choice would not do. A character is deleted only while it is not in play
//!    (every node then forgets it);
//! 4. be routed by the control plane: to a partition this node hosts (or makes: a place founded
//!    for it), where it takes a free seat (`--max-players`) once the control plane claimed its
//!    character (an account plays one character at a time, fleet-wide: signing in again anywhere,
//!    as any of its characters, ends the older session), or to a partition another node hosts,
//!    which is asked to admit it, and the client told to connect there with the ticket answered
//!    (`Redirect`, and the connection closed). Where players found places, a character that
//!    belongs nowhere and chose no place with room is answered `PlaceNeeded` (and the connection
//!    closed) unless its `Hello` asked to found one; founding it (building a world) may take up to
//!    [`FOUNDING`] instead of [`HANDSHAKE`]. Every join carries where the player plays from: the
//!    region of the node it first reached.
//!
//! From then on the connection is a *session* to the simulation thread: which actor in which
//! partition it plays is the simulation's business and changes as the rules move it, so inputs
//! go by session, with the epoch the client thinks it is in. The session's reader hands each
//! message on itself as it comes off the socket ([`Arrivals`]: a command goes straight into the
//! simulation's queue, with no task or queue between); only a simulated link, which holds
//! messages until they are due, has tasks of its own for that. The reader keeps one timer for
//! the link's silence, set again when it goes off, not one for every message.
//!
//! An admin account's session is also sent the operator tools' catalog after `Welcome`, and its
//! `Op`s go to the simulation (or, for a full reset, to the control plane); anyone else's `Op`
//! counts as garbage.
//!
//! A session the simulation ends is told why, or where to go on (a move to a partition another
//! node hosts: `Redirect`), as its last message.
//!
//! After that, messages are capped at [`MAX_CLIENT_MESSAGE`] bytes (datagrams at
//! [`integra_protocol::MAX_CLIENT_DATAGRAM`]) by the transport and rate limited by a token bucket a little above
//! one input per tick (plus pings). Words (`Say`) have
//! a bucket of their own, whoever they are for, [`SAY_BURST`] at once and one every
//! [`SAY_EVERY_MS`] after that: words beyond it are dropped, and words longer than
//! [`MAX_SAY_BYTES`] are garbage. Words said near go into the simulation as an `Event::Say`;
//! words said to the session's home never do: they take a lane of the session's own to the
//! control plane, in order, which passes them to every session whose character lives in the same
//! place, on any node, the speaker's too (`ServerMsg::Heard`), and this node's share of those
//! comes back to each session it names ([`Inboxes`]), never through the simulation. A client that
//! keeps flooding (more than [`MAX_DROPPED`] within [`DROP_WINDOW`]) or sends garbage is
//! disconnected as `Misbehaved`; one that goes silent for [`IDLE`] or stops taking what is
//! written (`writer`: judged on progress) as `SlowLink`. A `Hello` may be longer than the rest
//! (`MAX_HELLO_MESSAGE`: it lists the content the client holds). Queues on both sides are
//! bounded.
//!
//! Silence is measured at the transport, not the game: every [`PROBE`] the server sends a
//! WebSocket ping, which a browser answers by itself even while its page sends nothing (a hidden
//! tab runs no frames, so no inputs and no game pings), and any frame that comes back counts
//! (over WebTransport, QUIC keeps the connection alive and ends one that stopped answering, and
//! says it holds every [`PROBE`]). A player away from the keyboard stays connected; a link that
//! has died does not. The answer is timed too: the link's own round trip, with nothing of either
//! end's game in it (`telemetry`; over WebTransport, QUIC's own estimate).
//!
//! Over WebTransport the client's inputs come as datagrams, each with the commands before it the
//! server has not acknowledged, up to [`INPUT_REDUNDANCY`] (`ClientMsg::Inputs`): the session
//! hands on each command once, the first time one of them carries it, so a lost datagram costs
//! nothing; each it hands on counts against the rate as a message of its own would, so carrying
//! many is no way past it. The simulation's inbox is everyone's: a command that finds it full is
//! dropped and counted (`input_overflows`), never held against the session it came from, whose
//! tick repeats its last command as for a late one. Its acknowledgements of the states it decoded
//! (`ClientMsg::Ack`, or with its commands) tell the writer which baselines it holds; those sent
//! alone have a bucket of their own, one a tick.
//!
//! The socket writer sends the content nodes the simulation queued for a client before every
//! state queued after them. When it coalesces states it drops only states: content queued before
//! a dropped state is written before the next state that is sent.

mod guard;
mod inboxes;
mod limits;
mod link;
#[cfg(test)]
pub(crate) mod tests;
mod transport;
pub(crate) mod webtransport;
mod writer;

pub(crate) use guard::*;
pub(crate) use inboxes::Inboxes;
pub(crate) use limits::*;
pub(crate) use link::*;
pub(crate) use transport::*;
pub(crate) use writer::*;

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use integra_cluster::{ControlReply, ControlRequest, Founder, Kept, Location, Routed, SignedIn, Traveller};
use integra_analytics::{self as analytics, Event as AnalyticsEvent};
use integra_host::Link;
use integra_kernel::{Command, Hosting, Profile, Record, Sent};
use integra_protocol::{
    Audience, Auth, Baseline, Character, ClientMsg, Head, INPUT_REDUNDANCY, MAX_CLIENT_MESSAGE, MAX_FOUND_BYTES,
    MAX_HELLO_MESSAGE, MAX_KNOWN_CONTENT, MAX_SAY_BYTES, MAX_STATE_INTERVAL, PARTITION_NAME_LENGTH, PROTOCOL_VERSION,
    Play, Refusal, SAY_BURST, SAY_EVERY_MS, Secret, ServerMsg, StateEncoder, Travel, Unsaid, Weights,
    decode, encode, hello_protocol,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout};

use crate::AppState;
use crate::fleet::ControlLink;
use crate::game::{
    Ended,
    ContentOut, GameHandle, Kick, MAX_QUEUED_CONTENT, Metrics, NotSeated, Outgoing, Playing, QueuedContent, Rates, States,
};
use crate::proxies::ClientAddr;
use crate::telemetry::{PROBE, Peer, Written};

const INBOUND: usize = 120;
pub(crate) const CONTROLS: usize = 8;
const MAX_DELAYED_STATES: usize = 120;
const MAX_QUEUED_BYTES: usize = 1024 * 1024;

pub(crate) enum Control {
    /// A message after which the states are of another world (a move, a screening starting or
    /// ending): the states queued are dropped and the delta baseline starts afresh.
    World(ServerMsg),
    Message(ServerMsg),
    /// The answer to a ping that came off the socket `arrived`, the simulated link having held it
    /// `held` of the time since.
    Pong {
        client_time: f64,
        arrived: Instant,
        held: Duration,
    },
    Resync,
}

/// How much is read off a WebSocket at once: a few messages after the `Hello` (which takes several reads). The library
/// zeroes as much before every read and keeps it for as long as the connection lasts, and left to itself makes it
/// 128 KB: a fifth of what a server of many small messages did.
const READ_AT_ONCE: usize = 2 * MAX_CLIENT_MESSAGE;
/// How long a new connection has to say `Hello`, and the accounts and the simulation to answer.
pub const HANDSHAKE: Duration = Duration::from_secs(10);
/// How long the simulation has to seat a client that founds a place: the world is built first.
pub const FOUNDING: Duration = Duration::from_secs(60);
/// A signed-in client whose connection sends nothing for this long, not even the answer to a
/// [`PROBE`], is disconnected: the link is gone.
pub const IDLE: Duration = Duration::from_secs(60);
/// Messages beyond the rate that may be dropped within [`DROP_WINDOW`] before the client is
/// disconnected, and messages that fail to decode (in all).
const MAX_DROPPED: u32 = 600;
const DROP_WINDOW: Duration = Duration::from_secs(10);
const MAX_GARBAGE: u32 = 10;
/// How many `Secure`s a session may send at once, and then how many a second.
const SECURE_BURST: f64 = 3.0;
const SECURE_PER_SECOND: f64 = 0.25;
/// How many of a session's words to its home may wait to go to the control plane: those beyond
/// are dropped.
const HOME_WORDS: usize = SAY_BURST as usize;

pub async fn upgrade<G: Hosting>(
    ws: WebSocketUpgrade,
    ClientAddr(client): ClientAddr,
    headers: axum::http::HeaderMap,
    State(state): State<AppState<G::Command>>,
) -> Response {
    let Some(slot) = state.guard.connect(client) else {
        return (StatusCode::TOO_MANY_REQUESTS, "too many connections from your address").into_response();
    };
    ws.max_message_size(MAX_HELLO_MESSAGE)
        .max_frame_size(MAX_HELLO_MESSAGE)
        .read_buffer_size(READ_AT_ONCE)
        .on_upgrade(move |socket| async move {
            let (sink, stream) = socket.split();
            session::<G>(socket_sink(sink), socket_stream(stream), client, country(&headers), state, None).await;
            drop(slot);
        })
}

/// The country a request comes from, as the proxy in front says (`CF-IPCountry`): for
/// analytics, which keeps no address.
pub(crate) fn country(headers: &axum::http::HeaderMap) -> Option<String> {
    let country = headers.get("cf-ipcountry")?.to_str().ok()?;
    (country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| country.to_ascii_uppercase())
}

/// Ask the control plane, within [`HANDSHAKE`].
async fn ask(control: &ControlLink, request: ControlRequest) -> Result<ControlReply, String> {
    timeout(HANDSHAKE, control.call(&request))
        .await
        .unwrap_or_else(|_| Err("the control plane took too long to answer: try again".into()))
}

/// The account's characters as they stand now, each with the partition it belongs to, for the
/// player to choose from; `why` their last choice would not do (empty: nothing went wrong).
async fn characters<C>(state: &AppState<C>, account: &str, token: Secret, why: String, provisional: bool) -> ServerMsg {
    let kept = match ask(&state.fleet.control, ControlRequest::Characters { account: account.into() }).await {
        Ok(ControlReply::Characters(kept)) => kept,
        _ => Vec::new(),
    };
    let characters = kept
        .into_iter()
        .map(|c| Character {
            id: c.id,
            name: c.name,
            profile: c.profile,
            record: c.record,
            home: c.home,
            created: c.created,
            played: c.played,
        })
        .collect();
    let max = state.max_characters as u32;
    ServerMsg::Characters { account: account.to_owned(), token, characters, max, why, provisional }
}

/// Make a character called `name` looking as `profile` says for `account`, a fresh one (an empty
/// record): the game checks the profile (one is needed where the game requires it), the control
/// plane checks the name and the count.
async fn make<G: Hosting>(
    state: &AppState<G::Command>,
    account: &str,
    name: String,
    profile: Profile,
) -> Result<Kept, String> {
    if G::profile_required() && profile.is_none() {
        return Err("a character needs a look: pick one first".into());
    }
    if !profile.is_none() {
        G::check_profile(&profile)?;
    }
    match ask(&state.fleet.control, ControlRequest::CreateCharacter { account: account.into(), name, profile, record: Record::NONE })
        .await?
    {
        ControlReply::Character(kept) => Ok(kept),
        ControlReply::Error(why) => Err(why),
        other => Err(format!("the control plane answered {other:?}")),
    }
}

/// Delete `account`'s `character` for good (refused while it is in play): every node forgets it.
async fn delete<C>(state: &AppState<C>, account: &str, character: &Kept) -> Result<(), String> {
    let request = ControlRequest::DeleteCharacter { account: account.into(), character: character.id };
    match ask(&state.fleet.control, request).await? {
        ControlReply::Ok => Ok(()),
        ControlReply::Error(why) => Err(why),
        other => Err(format!("the control plane answered {other:?}")),
    }
}

/// Where a signing-in client plays: who, and in which partition here (or a place founded here
/// for it).
struct Entry {
    account: String,
    account_id: u64,
    token: Secret,
    admin: bool,
    identity: u64,
    name: String,
    profile: Profile,
    /// Its record as the traveller brought it (newer than what the control plane keeps), if it
    /// came with a ticket.
    record: Option<integra_kernel::Record>,
    arrival: u64,
    origin: integra_kernel::Origin,
    /// The account is provisional (`Auth::Provisional`).
    provisional: bool,
    partition: String,
    found: Option<integra_cluster::PartitionSpec>,
}

fn refused(kind: Refusal, reason: impl Into<String>) -> Frame {
    Frame::Message(encode(&ServerMsg::Refused { kind, reason: reason.into() }))
}

/// What became of a message the reader handed on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Passed {
    /// Taken, or waiting its turn past the simulated link.
    On,
    /// The simulated link holds as much as it may already.
    Full,
    /// It could not be taken and the session is ended for it (`Kick`): the reader hears next.
    Ended,
}

/// A message with when it is due past a simulated link and when it came off the socket.
type Held<C> = (Option<Instant>, Instant, ClientMsg<C>);

/// Where a session's messages go once they are past the link: its commands into the simulation's
/// queue, the rest to whoever answers them.
struct Arrivals<C> {
    session: u64,
    game: GameHandle<C>,
    control: mpsc::Sender<Control>,
    kick: Arc<Kick>,
    /// The newest state the client acknowledged (the writer's baselines).
    acked: Arc<AtomicU64>,
    plane: ControlLink,
    /// The account playing (its name and number), and its session token (what `Secured` hands
    /// back).
    account: String,
    account_id: u64,
    token: Secret,
    analytics: analytics::Sink,
    /// Its words to its home, on their way to the control plane in order ([`home_lane`]).
    home: mpsc::Sender<String>,
}

/// The lane a session's words to its home ([`Audience::Home`]) take: each passed to the control
/// plane once the one before was answered (`ControlRequest::SayHome`), by a task of its own. The
/// speaker hears them back from there (`ServerMsg::Heard`), or is told they were said to nobody
/// and why (`ServerMsg::Unsaid`). Words that find the lane full are dropped.
fn home_lane(
    plane: ControlLink,
    account: String,
    control: mpsc::Sender<Control>,
) -> (mpsc::Sender<String>, tokio::task::JoinHandle<()>) {
    let (lane, mut words) = mpsc::channel::<String>(HOME_WORDS);
    let task = tokio::spawn(async move {
        while let Some(text) = words.recv().await {
            let why = match ask(&plane, ControlRequest::SayHome { account: account.clone(), text }).await {
                Ok(ControlReply::Ok) => continue,
                Ok(ControlReply::Unsaid(why)) => why,
                Ok(other) => {
                    eprintln!("integra-server: `{account}` spoke to its home: the control plane answered {other:?}");
                    Unsaid::Unreachable
                }
                Err(_) => Unsaid::Unreachable,
            };
            let _ = control.try_send(Control::Message(ServerMsg::Unsaid { why }));
        }
    });
    (lane, task)
}

impl<C: Command> Arrivals<C> {
    /// A lane of a simulated link: what is put in is taken in order, each when it is due, by a
    /// task of its own (which ends with the session, or when a message could not be taken).
    fn held(self: &Arc<Self>) -> (mpsc::Sender<Held<C>>, tokio::task::JoinHandle<()>) {
        let (lane, mut waiting) = mpsc::channel::<Held<C>>(INBOUND);
        let arrivals = self.clone();
        let task = tokio::spawn(async move {
            while let Some((due, arrived, message)) = waiting.recv().await {
                if let Some(due) = due {
                    sleep_until(due).await;
                }
                if !arrivals.take(due, arrived, message) {
                    break;
                }
            }
        });
        (lane, task)
    }

    /// Take `message`, which came off the socket at `arrived` and which a simulated link held
    /// until `due`. False: it could not be taken, and the session is ended for it.
    fn take(&self, due: Option<Instant>, arrived: Instant, message: ClientMsg<C>) -> bool {
        let (session, game, control, kick) = (self.session, &self.game, &self.control, &self.kick);
        match message {
            // The simulation's inbox is everyone's: full (the simulation fell behind, or others
            // flood it within their rates), the command is dropped and counted, never held against
            // this session. Its tick repeats its last command, as for one late on the link.
            ClientMsg::Input { epoch, seq, command } => {
                game.input(session, epoch, seq, command);
            }
            ClientMsg::Ping { client_time } => {
                let held = due.map_or(Duration::ZERO, |due| due.saturating_duration_since(arrived));
                let _ = control.try_send(Control::Pong { client_time, arrived, held });
            }
            ClientMsg::Resync => {
                if control.try_send(Control::Resync).is_err() {
                    kick.kick(Refusal::Misbehaved, "control queue is full");
                    return false;
                }
            }
            ClientMsg::Op { id, tool, args } => {
                if tool == crate::reset::TOOL {
                    // The whole fleet's, never a recorded world tick: the control plane's.
                    let (plane, control, operator) = (self.plane.clone(), control.clone(), self.account.clone());
                    tokio::spawn(async move {
                        let (ok, result) = match plane.call(&ControlRequest::Reset { operator, args }).await {
                            Ok(ControlReply::Json(result)) => (true, result),
                            Ok(ControlReply::Error(why)) | Err(why) => (false, why),
                            Ok(other) => (false, format!("the control plane answered {other:?}")),
                        };
                        let _ = control.try_send(Control::Message(ServerMsg::OpResult { id, ok, tick: 0, result }));
                    });
                } else if !game.session_op(session, id, tool, args) {
                    let refused = ServerMsg::OpResult { id, ok: false, tick: 0, result: "the server is busy".into() };
                    let _ = control.try_send(Control::Message(refused));
                }
            }
            ClientMsg::Say { to: Audience::Near, text } => {
                // Lost in the crowd if everyone is talking at once; nobody is to blame.
                game.say(session, text);
            }
            ClientMsg::Say { to: Audience::Home, text } => {
                // Never a world's: the control plane's to pass on. Dropped when the session has
                // too many on their way already.
                let _ = self.home.try_send(text);
            }
            ClientMsg::Screen(ask) => {
                // Dropped when the simulation is busy: the client asks again.
                game.screen(session, ask);
            }
            ClientMsg::Rate { interval } => {
                if !game.rate(session, interval as u32) {
                    kick.kick(Refusal::Misbehaved, "control queue is full");
                    return false;
                }
            }
            ClientMsg::Ack { state } => {
                self.acked.fetch_max(state, Ordering::Relaxed);
            }
            ClientMsg::Secure { name, password } => {
                // The control plane's, never a world's: secured, the session ends with the word,
                // and the client signs in again as the account it is now.
                let (plane, control, kick) = (self.plane.clone(), control.clone(), kick.clone());
                let (account, token) = (self.account.clone(), self.token.clone());
                let (analytics, account_id) = (self.analytics.clone(), self.account_id);
                tokio::spawn(async move {
                    let not = |why: String| control.try_send(Control::Message(ServerMsg::NotSecured { why }));
                    match plane.call(&ControlRequest::Secure { account, name, password }).await {
                        Ok(ControlReply::Secured { account, name }) => {
                            println!("integra-server: `{account}` secured: signing in again as `{name}`");
                            analytics.offer(AnalyticsEvent::new(analytics::Source::Server, "secured").account(account_id));
                            kick.finish(ServerMsg::Secured { account, name, token });
                        }
                        Ok(ControlReply::Error(why)) | Err(why) => drop(not(why)),
                        Ok(other) => drop(not(format!("the control plane answered {other:?}"))),
                    }
                });
            }
            // Taken apart by the reader.
            ClientMsg::Inputs { .. } | ClientMsg::Hello { .. } => {}
        }
        true
    }
}

/// A connection from `ip`, from its `Hello` to its end, over a WebSocket or, with its QUIC
/// connection (`quic`), WebTransport.
pub(crate) async fn session<G: Hosting>(
    mut sink: impl Sink<Frame> + Unpin + Send + 'static,
    mut stream: impl Stream<Item = Incoming> + Unpin + Send,
    ip: IpAddr,
    country: Option<String>,
    state: AppState<G::Command>,
    quic: Option<wtransport::Connection>,
) {
    macro_rules! refuse {
        ($kind:expr, $reason:expr) => {{
            let _ = timeout(Duration::from_secs(1), sink.send(refused($kind, $reason))).await;
            let _ = timeout(Duration::from_secs(1), sink.close()).await;
            return;
        }};
    }

    // 1. Hello, in time: this protocol, this game, this schema, this data.
    let (hello, protocol) = match timeout(HANDSHAKE, stream.next()).await {
        Ok(Some(Incoming::Message { bytes, datagram: false })) => {
            (decode::<ClientMsg<G::Command>>(&bytes).ok(), hello_protocol(&bytes))
        }
        Ok(Some(Incoming::Message { .. } | Incoming::Pong(_) | Incoming::Alive(_) | Incoming::Other)) => (None, None),
        _ => return, // gone, or silent: nobody to tell
    };
    let Some(ClientMsg::Hello {
        protocol,
        game: name,
        schema,
        data,
        auth,
        partition: wanted,
        play,
        found,
        state_interval,
        known,
    }) = hello
    else {
        // A Hello of another protocol does not decode as this one's, but says which it speaks.
        match protocol {
            Some(protocol) if protocol != PROTOCOL_VERSION => refuse!(
                Refusal::Incompatible,
                format!("protocol {protocol}, server speaks {PROTOCOL_VERSION}: reload the page")
            ),
            _ => refuse!(Refusal::Misbehaved, "expected Hello"),
        }
    };
    if protocol != PROTOCOL_VERSION {
        refuse!(
            Refusal::Incompatible,
            format!("protocol {protocol}, server speaks {PROTOCOL_VERSION}: reload the page")
        );
    }
    if name != G::NAME {
        refuse!(Refusal::Incompatible, format!("game `{name}`, server runs `{}`", G::NAME));
    }
    if schema != G::schema().fingerprint() {
        refuse!(Refusal::Incompatible, "client and server builds have different schemas; reload the page");
    }
    if data != state.data {
        refuse!(Refusal::Incompatible, "the server's game data changed since this page loaded it; reload the page");
    }
    if wanted.as_ref().is_some_and(|p| p.len() > PARTITION_NAME_LENGTH) {
        refuse!(Refusal::Misbehaved, "that is no partition name");
    }
    if found.as_ref().is_some_and(|f| f.len() > MAX_FOUND_BYTES) {
        refuse!(Refusal::Misbehaved, "that founding request is too long");
    }
    if !(1..=MAX_STATE_INTERVAL).contains(&(state_interval as u32)) {
        refuse!(Refusal::Misbehaved, "that is no state interval");
    }
    if known.len() > MAX_KNOWN_CONTENT {
        refuse!(Refusal::Misbehaved, "that lists too much content");
    }

    // 2. Who is it, and (3.) which character, and (4.) where: a ticket this node issued says all
    //    of it; else the control plane says who it is, the `Hello` which character, and the
    //    control plane where it plays.
    let fleet = state.fleet.clone();
    let Some(me) = fleet.me() else {
        refuse!(Refusal::Full, "this server is still joining its fleet: try again in a moment");
    };
    let control = &fleet.control;
    let entry = match auth {
        Auth::Ticket(ticket) => {
            let Some((traveller, partition)) = state.game.redeem(ticket).await else {
                refuse!(Refusal::Unauthorized, "that ticket is used or expired: sign in again");
            };
            let Traveller {
                account,
                account_id,
                token,
                admin,
                identity,
                name,
                profile,
                record,
                arrival,
                origin,
                provisional,
            } = traveller;
            Entry {
                account,
                account_id,
                token,
                admin,
                identity,
                name,
                profile,
                record: Some(record),
                arrival,
                origin,
                provisional,
                partition,
                found: None,
            }
        }
        auth => {
            let signed_in = match ask(control, ControlRequest::Authenticate { auth, address: ip }).await {
                Ok(ControlReply::SignedIn(signed_in)) => signed_in,
                Ok(ControlReply::Refused { kind, reason }) => refuse!(kind, reason),
                Ok(other) => refuse!(Refusal::Unauthorized, format!("the control plane answered {other:?}")),
                Err(why) => refuse!(Refusal::Unauthorized, why),
            };
            let SignedIn { id: account_id, name: account, token, admin, provisional, characters: kept } = signed_in;

            // Which character: the one the `Hello` names, one it makes, or the one the server
            // picks; else the account's characters, for the player to choose from (and why their
            // choice would not do).
            macro_rules! choose {
                ($why:expr) => {{
                    let listed = characters(&state, &account, token, $why, provisional).await;
                    let _ = timeout(Duration::from_secs(1), sink.send(Frame::Message(encode(&listed)))).await;
                    let _ = timeout(Duration::from_secs(1), sink.close()).await;
                    return;
                }};
            }
            let ours = |id: u64| kept.iter().find(|c| c.id == id).cloned();
            let character: Kept = match play {
                Play::Character(id) => match ours(id) {
                    Some(character) => character,
                    None => choose!("that character no longer exists".into()),
                },
                Play::New { name, profile } => match make::<G>(&state, &account, name, profile).await {
                    Ok(character) => character,
                    Err(why) => choose!(why),
                },
                Play::Delete(id) => {
                    let why = match ours(id) {
                        Some(character) => delete(&state, &account, &character).await.err().unwrap_or_default(),
                        None => "that character no longer exists".into(),
                    };
                    choose!(why)
                }
                Play::List => choose!(String::new()),
                Play::Auto => {
                    let identities = kept.iter().map(|c| c.id).collect();
                    let held = match ask(control, ControlRequest::Held { identities }).await {
                        Ok(ControlReply::Identity(held)) => held,
                        _ => None,
                    };
                    match (held.and_then(ours), kept.as_slice()) {
                        (Some(character), _) => character,
                        (None, [only]) => only.clone(),
                        (None, []) if !G::profile_required() => {
                            match make::<G>(&state, &account, account.clone(), Profile::NONE).await {
                                Ok(character) => character,
                                Err(why) => choose!(why),
                            }
                        }
                        (None, _) => choose!(String::new()),
                    }
                }
            };
            let kin: Vec<u64> = kept.iter().map(|c| c.id).filter(|&id| id != character.id).collect();

            // Where it plays: here, or on the node that admits it there.
            macro_rules! place_needed {
                ($why:expr) => {{
                    let needed = ServerMsg::PlaceNeeded { account, character: character.id, token, why: $why };
                    let _ = timeout(Duration::from_secs(1), sink.send(Frame::Message(encode(&needed)))).await;
                    let _ = timeout(Duration::from_secs(1), sink.close()).await;
                    return;
                }};
            }
            macro_rules! redirect {
                ($location:expr) => {{
                    let location: Location = $location;
                    let traveller = Traveller {
                        account: account.clone(),
                        account_id,
                        token: token.clone(),
                        admin,
                        identity: character.id,
                        name: character.name.clone(),
                        profile: character.profile,
                        record: character.record.clone(),
                        arrival: 0,
                        origin: me.origin(),
                        provisional,
                    };
                    match fleet.admit(&location, traveller).await {
                        Ok(ticket) => {
                            println!(
                                "integra-server: `{account}` plays `{}` on {}: sent there",
                                location.partition, location.node
                            );
                            let redirect =
                                ServerMsg::Redirect { url: location.url, ticket, partition: location.partition, token };
                            let _ =
                                timeout(Duration::from_secs(1), sink.send(Frame::Message(encode(&redirect))))
                                    .await;
                            let _ = timeout(Duration::from_secs(1), sink.close()).await;
                            return;
                        }
                        Err(why) => {
                            refuse!(Refusal::Full, format!("`{}` cannot take you now: {why}", location.partition))
                        }
                    }
                }};
            }
            // A provisional account's character is seated where the control plane sees fit.
            let route =
                ControlRequest::Route { identity: character.id, kin, wanted, found: found.is_some(), settle: provisional };
            let (partition, spec) = match ask(control, route).await {
                Ok(ControlReply::Routed(Routed::Seat(location))) if fleet.is_here(&location) => {
                    (location.partition, None)
                }
                Ok(ControlReply::Routed(Routed::Seat(location))) => redirect!(location),
                Ok(ControlReply::Routed(Routed::Found)) => {
                    let founder =
                        Founder { account: account.clone(), identity: character.id, name: character.name.clone() };
                    let request = found.clone().unwrap_or_default();
                    match ask(control, ControlRequest::Found { request, founder, origin: me.origin() }).await {
                        Ok(ControlReply::Chartered { spec, location }) if fleet.is_here(&location) => {
                            (spec.name.clone(), Some(spec))
                        }
                        Ok(ControlReply::Chartered { location, .. }) => redirect!(location),
                        Ok(ControlReply::PlaceNeeded(why)) => place_needed!(why),
                        Ok(other) => refuse!(Refusal::Full, format!("the control plane answered {other:?}")),
                        Err(why) => refuse!(Refusal::Full, why),
                    }
                }
                Ok(ControlReply::Routed(Routed::PlaceNeeded(why))) => place_needed!(why),
                Ok(ControlReply::Routed(Routed::Refused { kind, reason })) => refuse!(kind, reason),
                Ok(other) => refuse!(Refusal::Full, format!("the control plane answered {other:?}")),
                Err(why) => refuse!(Refusal::Full, why),
            };
            Entry {
                account,
                account_id,
                token,
                admin,
                identity: character.id,
                name: character.name,
                profile: character.profile,
                record: None,
                arrival: 0,
                origin: me.origin(),
                provisional,
                partition,
                found: spec,
            }
        }
    };
    let Entry {
        account,
        account_id,
        token,
        admin,
        identity,
        name,
        profile,
        record,
        arrival,
        origin,
        provisional,
        partition,
        found,
    } = entry;

    // A seat here (ending any older session of this account here first, whichever character it
    // played), the control plane's claim to play the character (ending it anywhere else), and a
    // place to play in.
    let kick = Kick::new();
    let local = state.guard.claim(&account, kick.clone());
    let Some(seat) = state.guard.seat().await else {
        state.guard.release(&account, local);
        refuse!(Refusal::Full, "the server is full");
    };
    let claim = ControlRequest::Claim { account: account.clone(), character: identity, origin };
    let claimed = match ask(control, claim).await {
        Ok(ControlReply::Claimed(claimed)) => claimed,
        Ok(ControlReply::Error(why)) | Err(why) => {
            state.guard.release(&account, local);
            refuse!(Refusal::Unauthorized, why);
        }
        Ok(other) => {
            state.guard.release(&account, local);
            refuse!(Refusal::Unauthorized, format!("the control plane answered {other:?}"));
        }
    };
    let claim = claimed.claim;
    let record = record.unwrap_or(claimed.record);
    let (states, state_rx) = States::channel();
    let (content, content_rx, signals_rx) = ContentOut::channel();
    let peer = Arc::new(Peer::default());
    let probe = Probe::new();
    let content_sent = content.sent.clone();
    let (control_tx, control_rx) = mpsc::channel(CONTROLS);
    // Words said to its home reach it from now on, for as long as this session lasts.
    let _inbox = fleet.inboxes.open(&account, claim, control_tx.clone());
    let patience = if found.is_some() { FOUNDING } else { HANDSHAKE };
    let who = Playing {
        account: account.clone(),
        account_id,
        token: token.clone(),
        admin,
        claim,
        name: name.clone(),
        identity,
        profile,
        record,
        arrival,
        origin,
        provisional,
    };
    let rates = Rates { wanted: state_interval as u32, known };
    let joined =
        state.game.join(who, partition, found, rates, states, content, control_tx.clone(), kick.clone(), peer.clone());
    let joined = match timeout(patience, joined).await.ok().flatten() {
        Some(Ok(joined)) => joined,
        not_seated => {
            state.guard.release(&account, local);
            let _ = control.notify(&ControlRequest::Release { account: account.clone(), claim });
            match not_seated {
                Some(Err(NotSeated::Refused(kind, reason))) => refuse!(kind, reason),
                _ => refuse!(Refusal::Full, "the server could not seat you in time: try again"),
            }
        }
    };
    let session = joined.session;
    let welcome = ServerMsg::Welcome {
        actor: joined.actor,
        tick_hz: G::TICK_HZ,
        account: account.clone(),
        character: identity,
        name: name.clone(),
        token: token.clone(),
        partition: joined.partition.clone(),
        provisional,
    };
    let welcomed = joined.partition;
    let tools = admin.then(|| ServerMsg::Tools { catalog: state.game.catalog.to_string() });
    let link = state.game.link;
    // What the client acknowledged it decoded (`ClientMsg::Ack`): the writer's baselines.
    let acked = Arc::new(AtomicU64::new(0));
    let unordered = quic.is_some();
    let mut out = Writer {
        sink,
        pacer: Pacer::new(link),
        encoder: StateEncoder::new(if unordered { Baseline::Acknowledged } else { Baseline::Sent }),
        acked: acked.clone(),
        unordered,
        fence: 0,
        metrics: state.game.metrics.clone(),
        health: joined.health,
        frames: state.game.frames.clone(),
        content_sent,
        peer: peer.clone(),
        probe: probe.clone(),
        weights: Weights::default(),
        written: Written::default(),
    };
    let mut greeted = out.binary(encode(&welcome)).await.is_ok();
    if let Some(tools) = tools
        && greeted
    {
        greeted = out.binary(encode(&tools)).await.is_ok();
        println!("integra-server: `{account}` is an admin: offered the operator tools");
    }
    if !greeted {
        state.game.leave(session, Ended::Closed);
        state.guard.release(&account, local);
        return;
    }
    if state.analytics.on() {
        let props = serde_json::json!({
            "provisional": provisional,
            "transport": if quic.is_some() { "webtransport" } else { "ws" },
            "region": origin.region,
            "country": country,
            "name": name,
        });
        let serde_json::Value::Object(props) = props else { unreachable!("an object") };
        let event = AnalyticsEvent::new(analytics::Source::Server, "session_start")
            .account(account_id)
            .character(identity)
            .partition(Arc::from(welcomed.as_str()));
        state.analytics.offer(event.props(props));
    }
    let (last_words, last_words_rx) = oneshot::channel();
    let inlets = Inlets {
        states: state_rx,
        contents: content_rx,
        signals: signals_rx,
        controls: control_rx,
        last_words: last_words_rx,
    };
    // A simulated link holds what the writer writes in order (on a WebSocket everything, over
    // WebTransport its stream's messages); a WebTransport state takes its chances as it goes,
    // on its own (`webtransport`).
    let down = if unordered { Schedule::quic(link, 2 * session) } else { Schedule::new(link, 2 * session) };
    let writer = tokio::spawn(writer(out, inlets, down, kick.clone()));

    // Incoming messages. On a real link each is taken as it comes off the socket, by this task:
    // a command goes straight into the simulation's queue. A simulated link holds them first:
    // each waits in a queue with when it is due and when it came off the socket, the stream's
    // messages in order, and the datagrams (WebTransport's commands and acknowledgements) in
    // theirs, never behind what the stream holds up.
    let (home, home_task) = home_lane(fleet.control.clone(), account.clone(), control_tx.clone());
    let arrivals = Arc::new(Arrivals {
        session,
        game: state.game.clone(),
        control: control_tx,
        kick: kick.clone(),
        acked: acked.clone(),
        plane: fleet.control.clone(),
        account: account.clone(),
        account_id,
        token,
        analytics: state.analytics.clone(),
        home,
    });
    let held = (!link.is_none()).then(|| (arrivals.held(), arrivals.held()));
    // Hand a message on (`datagram`: on the datagrams' lane).
    let pass = |due: Option<Instant>, arrived: Instant, message: ClientMsg<G::Command>, datagram: bool| {
        let lane = match &held {
            None => return if arrivals.take(due, arrived, message) { Passed::On } else { Passed::Ended },
            Some(((stream, _), _)) if !datagram => stream,
            Some((_, (datagrams, _))) => datagrams,
        };
        if lane.try_send((due, arrived, message)).is_ok() { Passed::On } else { Passed::Full }
    };

    // A little over one input per tick (clients run up to 6% fast to stay ahead) plus a ping a
    // second, with a second's worth of burst.
    let hz = G::TICK_HZ as f64;
    let mut bucket = Bucket::new(hz, hz * 1.15 + 4.0);
    // An acknowledgement a state at most: one a tick.
    let mut acks = Bucket::new(hz, hz);
    let mut newest = Newest::default();
    // A simulated link's delay is the link's: QUIC's round trip does not hold it.
    let simulated = Duration::from_secs_f64((2 * link.link.latency_ms + link.link.jitter_ms) as f64 / 1000.0);
    let mut words = Bucket::new(SAY_BURST as f64, 1000.0 / SAY_EVERY_MS as f64);
    // Securing hashes a password on the control plane: a few tries, then one every few seconds.
    let mut secures = Bucket::new(SECURE_BURST, SECURE_PER_SECOND);
    let mut dropped = Strikes::new(MAX_DROPPED, DROP_WINDOW);
    let mut garbage = 0u32;
    let mut up = Schedule::new(link, 2 * session + 1);
    // One timer for the whole session, set again only when it goes off (to when the link will
    // have been silent for `IDLE`): not one set and dropped for every message.
    let mut heard = Instant::now();
    let silence = sleep_until(heard + IDLE);
    tokio::pin!(silence);
    let mut idle = false;
    let ending: Option<ServerMsg> = loop {
        let message = tokio::select! {
            biased;
            ending = kick.kicked() => break ending,
            message = stream.next() => message,
            () = &mut silence => {
                if heard.elapsed() < IDLE {
                    silence.as_mut().reset(heard + IDLE);
                    continue;
                }
                idle = true;
                break Some(ServerMsg::Refused {
                    kind: Refusal::SlowLink,
                    reason: "your connection stopped answering".into(),
                });
            }
        };
        heard = Instant::now();
        let message = match message {
            // The other end went away (the player closed the page, or the network between, a
            // proxy or a tunnel, dropped the link): nobody to tell, but say how in the log, so a
            // lost connection can be told apart from one this server ended (`disconnected:`).
            None => {
                println!("integra-server: `{account}` connection ended: the link ended");
                break None;
            }
            Some(Incoming::Gone(how)) => {
                println!("integra-server: `{account}` connection ended: {how}");
                break None;
            }
            // QUIC's round trip, and the link holds.
            Some(Incoming::Alive(rtt)) => {
                peer.probed(rtt + simulated);
                continue;
            }
            Some(message) => message,
        };
        let (bytes, datagram) = match message {
            Incoming::Message { bytes, datagram } => (bytes, datagram),
            // The answer to the writer's probe: the link's round trip.
            Incoming::Pong(payload) => {
                if !bucket.take() && dropped.strike() {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "too many messages".into() });
                }
                if let Some(rtt) = probe.answered(&payload) {
                    peer.probed(rtt);
                }
                continue;
            }
            _ => continue, // pings are answered for us
        };
        // Only a `Hello` may be longer, and that came first; a datagram (commands, each carried
        // again until the server acknowledges it) may be as long as one goes.
        let message = if datagram {
            integra_protocol::decode_client_datagram(&bytes)
        } else if bytes.len() > MAX_CLIENT_MESSAGE {
            Err(integra_protocol::DecodeError("message too long".into()))
        } else {
            decode::<ClientMsg<G::Command>>(&bytes)
        };
        let allowed = match &message {
            Ok(ClientMsg::Ack { .. }) => acks.take(),
            _ => bucket.take(),
        };
        if !allowed {
            if dropped.strike() {
                break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "too many messages".into() });
            }
            continue;
        }
        // When it is due past the simulated link: a datagram may be lost on the way.
        let due = if datagram {
            match up.datagram(bytes.len()) {
                Fate::Lost => continue,
                Fate::Now => None,
                Fate::At(at) => Some(at),
            }
        } else {
            up.due(bytes.len())
        };
        if matches!(message, Ok(ClientMsg::Secure { .. })) && !secures.take() {
            let busy = ServerMsg::NotSecured { why: "too many tries: wait a moment".into() };
            let _ = arrivals.control.try_send(Control::Message(busy));
            continue;
        }
        if let Ok(ClientMsg::Say { text, .. }) = &message
            && text.len() <= MAX_SAY_BYTES
            && !words.take()
        {
            if dropped.strike() {
                break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "too many messages".into() });
            }
            continue;
        }
        match message {
            Ok(ClientMsg::Rate { interval }) if !(1..=MAX_STATE_INTERVAL).contains(&(interval as u32)) => {
                garbage += 1;
                if garbage > MAX_GARBAGE {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "malformed messages".into() });
                }
            }
            Ok(ClientMsg::Hello { .. }) | Err(_) => {
                garbage += 1;
                if garbage > MAX_GARBAGE {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "malformed messages".into() });
                }
            }
            Ok(ClientMsg::Op { .. }) if !admin => {
                garbage += 1;
                if garbage > MAX_GARBAGE {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "malformed messages".into() });
                }
            }
            Ok(ClientMsg::Say { text, .. }) if text.len() > MAX_SAY_BYTES => {
                garbage += 1;
                if garbage > MAX_GARBAGE {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "malformed messages".into() });
                }
            }
            Ok(ClientMsg::Input { command, .. }) if !command.fits() => {
                garbage += 1;
                if garbage > MAX_GARBAGE {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "malformed messages".into() });
                }
            }
            Ok(ClientMsg::Inputs { seq, commands, .. })
                if commands.is_empty()
                    || commands.len() > INPUT_REDUNDANCY
                    || (seq as usize) < commands.len()
                    || !commands.iter().all(Sent::fits) =>
            {
                garbage += 1;
                if garbage > MAX_GARBAGE {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "malformed messages".into() });
                }
            }
            Ok(ClientMsg::Inputs { epoch, seq, commands, ack }) => {
                // Each command once: those an earlier datagram carried already are not handed on.
                let fresh = newest.fresh(epoch, seq, commands.len());
                // `seq` is at least `commands.len()` (above), the top number included.
                let first = seq - (commands.len() as u32 - 1);
                let arrived = heard;
                let mut passed = Passed::On;
                // Each command handed on costs what a message of its own does, the first paid
                // for by the datagram: carrying several at once is for lost datagrams, never a way
                // past the rate.
                let mut paid = true;
                let mut over = false;
                for (seq, command) in (first..=seq).zip(commands) {
                    if !fresh.contains(&seq) {
                        continue;
                    }
                    if !std::mem::take(&mut paid) && !bucket.take() {
                        over = true;
                        break;
                    }
                    passed = pass(due, arrived, ClientMsg::Input { epoch, seq, command }, datagram);
                    if passed != Passed::On {
                        break;
                    }
                }
                match passed {
                    Passed::On => {}
                    Passed::Ended => continue,
                    Passed::Full => {
                        break Some(ServerMsg::Refused {
                            kind: Refusal::Misbehaved,
                            reason: "incoming queue is full".into(),
                        });
                    }
                }
                if over && dropped.strike() {
                    break Some(ServerMsg::Refused { kind: Refusal::Misbehaved, reason: "too many messages".into() });
                }
                // Its acknowledgement goes as one of its own would (lost in a crowd: the next says
                // as much).
                if let Some(state) = ack {
                    pass(due, arrived, ClientMsg::Ack { state }, datagram);
                }
            }
            Ok(message @ ClientMsg::Ack { .. }) if datagram => {
                // Lost in a crowd of them: the next says as much.
                pass(due, heard, message, true);
            }
            Ok(message) => {
                if pass(due, heard, message, false) == Passed::Full {
                    break Some(ServerMsg::Refused {
                        kind: Refusal::Misbehaved,
                        reason: "incoming queue is full".into(),
                    });
                }
            }
        }
    };

    let why = match &ending {
        _ if idle => Ended::Idle,
        None => Ended::Closed,
        Some(ServerMsg::Refused { kind, .. }) => Ended::refused(*kind),
        Some(ServerMsg::Redirect { .. }) => Ended::Redirect,
        Some(_) => Ended::Refused,
    };
    state.game.leave(session, why);
    state.guard.release(&account, local);
    drop(seat);
    if let Some(((_, stream), (_, datagrams))) = &held {
        stream.abort();
        datagrams.abort();
    }
    home_task.abort();
    match &ending {
        Some(ServerMsg::Redirect { url, partition, .. }) => {
            println!("integra-server: `{account}` goes on in `{partition}` at {url}")
        }
        Some(ServerMsg::Refused { reason, .. }) => println!("integra-server: `{account}` disconnected: {reason}"),
        _ => {}
    }
    match ending {
        Some(last) => _ = last_words.send(Frame::Message(encode(&last))),
        None => drop(last_words),
    }
    let abort = writer.abort_handle();
    if timeout(Duration::from_secs(2), writer).await.is_err() {
        abort.abort();
    }
}
