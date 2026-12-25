//! # integra-protocol
//!
//! What clients and servers say to each other. Transport-agnostic: every message is encoded to
//! one byte buffer with `postcard` and sent as one transport frame: a WebSocket binary message,
//! or over WebTransport a message framed on its stream ([`framing`]), a datagram, or a
//! unidirectional stream of its own (see *Transports*).
//!
//! The model is server-authoritative with client-side prediction:
//!
//! 1. The client sends one [`ClientMsg::Input`] per local tick, numbered by `seq`.
//! 2. The server applies one queued command per actor per tick and broadcasts a
//!    [`ServerMsg::State`]: a full kernel snapshot, plus the last `seq` it applied for *this*
//!    client.
//! 3. The client resets its prediction to that snapshot and re-applies its own commands newer
//!    than `ack` (see `integra-client`).
//!
//! The state payload is the kernel's canonical snapshot, the same bytes used for checkpoints and
//! forks, of **this client's view** of the world (`Game::view`): the server leaves out whatever
//! the player may not know, so hidden information never reaches the wire.
//!
//! ## Trust
//!
//! Nothing a client sends is believed beyond what it is: a [`ClientMsg::Input`] is a request for
//! one tick, which the rules may refuse; there is no message to set state. Every connection
//! starts with a [`ClientMsg::Hello`] carrying an [`Auth`]: an account name and password (to
//! sign in or register), the session token a previous [`ServerMsg::Welcome`] handed out, or a
//! request for a provisional account (below).
//! Messages longer than [`MAX_CLIENT_MESSAGE`] bytes (datagrams: [`MAX_CLIENT_DATAGRAM`]) are
//! refused by the transport.
//!
//! ## Characters
//!
//! An account is a login; it plays as one of its **characters** at a time, each with a name of
//! its own (what others know the player by), its id (the identity the game keeps what is theirs
//! by), and what the game keeps for it (a profile, a record). A `Hello` says which to play
//! ([`Play`]): the one it names, a new one, or whichever the server picks ([`Play::Auto`]). When
//! the choice is the player's (the account has none yet, or several), the server answers
//! [`ServerMsg::Characters`], listing them, and the connection ends there; the client comes back
//! with the token and its choice. Deleting one is a `Hello` too ([`Play::Delete`]), answered with
//! the list as it is after.
//!
//! ## Provisional accounts
//!
//! A newcomer may play at once, with no form to fill: [`Auth::Provisional`] makes an account
//! with a made-up name and one character (named and dressed by the game), signed in again by its
//! token alone. Its player secures it whenever they like ([`ClientMsg::Secure`]: a name and a
//! password, the character renamed with it), answered by [`ServerMsg::Secured`] (the client signs
//! in again with its token) or [`ServerMsg::NotSecured`]. `Welcome` says whether an account is
//! provisional, and every join of its character tells the game (`integra_kernel::Event::Join`).
//!
//! ## Words
//!
//! A [`ClientMsg::Say`] is something the player says (chat): at most [`MAX_SAY_BYTES`] of text,
//! which the server rate-limits (one bucket, whoever the words are for), to one of two
//! [`Audience`]s:
//!
//! - **Near**: the server turns it into an `Event::Say` of the partition the client plays in, as
//!   the character it plays. There is no message that says who hears it: the game decides (those
//!   near enough, say), and words reach a client as the signals of the tick they were said in,
//!   through its view, with the states it is sent (*Signals*). They are input: recorded, replayed.
//! - **Home**: to everyone playing whose character the same place calls home
//!   (`integra_kernel::Hosting::homes`: a town's residents, a guild's members), wherever in
//!   the fleet they play. These never enter a world: the server hands them to the fleet's control
//!   plane, which knows who plays where and who lives where, and it passes them, cleaned up
//!   (`integra_kernel::words::clean`) and under the speaker's character name, to every node one
//!   of them plays on, which tells each [`ServerMsg::Heard`]. The speaker is told too: that is how
//!   it knows they were said; when they were said to nobody, it is told [`ServerMsg::Unsaid`].
//!   Words to a home are passed on at most once and kept nowhere: whoever is not playing as they
//!   are said never hears them, and a node too busy to take them drops them.
//!
//! ## Asks
//!
//! What a player asks of the rules once (`integra_kernel::ask`) rides the commands
//! ([`Sent::asks`]), numbered from 1 for the actor who asks. The server takes each number once, in
//! order, whatever became of the command it came with, and says the last it took with every state
//! ([`StateMsg::asked`]); the client sends one again whose command was applied without it. What
//! became of an ask is a signal to whoever asked alone (`integra_kernel::Answered`).
//!
//! ## Signals
//!
//! What a tick emitted for whoever shows it (`integra_kernel::signal`: an explosion, a blow, words)
//! is no state: it is in no snapshot. Each [`StateMsg`] carries, in `signals`, the signals of
//! every tick since the last state the client was sent (whatever states were dropped for newer
//! ones in between), each batch tagged by its tick, filtered through the game's view
//! (`ReplicationView::signals`) and encoded by `integra_kernel::Signals::encode`.
//! [`StateEncoder`] and [`StateDecoder`] keep the wire representation separate from snapshots.
//!
//! ## Operator tools
//!
//! An admin account (the operator says which) may also use the server's operator tools from its
//! client: right after `Welcome` the server sends it [`ServerMsg::Tools`], the catalog as JSON
//! (the game's dev toolkit, `Game::tools`, and the driver's own), and takes its
//! [`ClientMsg::Op`]s, answering each with a [`ServerMsg::OpResult`]. Nobody else is sent the
//! catalog, and an `Op` from anyone else counts as garbage. What a tool does to a world enters it
//! as input on the server, like everything else; the client sees it in the next states.
//!
//! ## Places
//!
//! A server may host several partitions (places a player lives in and travels between). A client
//! plays in one at a time, as one actor: the one `Welcome` names, until a [`ServerMsg::Moved`]
//! says the rules sent it elsewhere. Each move starts a new `epoch`, which every `Input` carries,
//! so inputs still in flight for the place just left are dropped rather than applied to the new
//! actor. A `Hello` may name the place a newcomer would like to start in; the server decides.
//!
//! ## Screenings
//!
//! A client may watch an *episode* (`integra_kernel::Observed::episodes`: a fight, say) instead of
//! its own world, live or replayed, while its actor stays where it is. It asks for the list
//! ([`ScreenAsk::List`], answered by [`ServerMsg::Episodes`]) and for one to watch
//! ([`ScreenAsk::Watch`]). [`Screening::Started`] then works as a [`ServerMsg::Moved`] does: the
//! states after it are of the episode's world (with their own delta baseline), a live one the
//! game's `Watching::delay` behind and seen through a participant's eyes, a replay seen whole
//! (`Observed::overview`). [`Screening::Ended`] ends it the same way: the states after it are of
//! the client's own world again, which it keeps meanwhile (its content too). While it watches,
//! the client sends no inputs: its actor stands still, as one whose link stalled. Participants
//! of a live episode hear how many watch it ([`ServerMsg::Watched`]).
//!
//! ## Content
//!
//! Large, slowly changing state (a destructible volume) lives outside the world's components as
//! immutable nodes named by hash (`integra_kernel::content`); a world holds only their names. The
//! server sends a client every node a state names that it has not sent it yet, in
//! [`ServerMsg::Content`] messages strictly before that state ([`content_messages`]), and a client
//! keeps them ([`receive_content`]; [`StateDecoder`] does so as it decodes) before it restores
//! any later state. Content is never filtered by view: a world's names are all it says of it. A
//! client signing in again lists what it holds (`Hello::known`), which is not sent again.
//!
//! ## Rates
//!
//! A client asks for the fewest ticks between its states (`Hello::state_interval`,
//! [`ClientMsg::Rate`]); the server never sends faster, sends slower while the client's link
//! cannot carry them, and says so ([`ServerMsg::Rate`]). Full states only start a connection,
//! answer a [`ClientMsg::Resync`], start a new world and replace a delta whose baseline is gone.
//!
//! ## Transports
//!
//! Over a WebSocket every message arrives, in order: a delta references the last state sent
//! ([`Baseline::Sent`]), and the client sends one [`ClientMsg::Input`] per command.
//!
//! Over WebTransport the client says `Hello` on a bidirectional stream, which then carries, in
//! order, everything but states and its inputs: the server's messages and content, the client's
//! pings, words and asks. Each state travels on its own (a datagram, or a unidirectional stream
//! of its own when it is larger), so a lost packet holds back only the state it was part of; a
//! state may then arrive late, out of order or not at all. The client acknowledges every state
//! it decodes ([`ClientMsg::Ack`], a datagram, or with its commands), and a delta references the newest state it
//! acknowledged ([`Baseline::Acknowledged`]); [`StateDecoder::accept`] drops a state older than
//! one decoded already. Its commands go as datagrams too, each with those before it the server
//! has not acknowledged yet, up to [`INPUT_REDUNDANCY`] in all and [`MAX_CLIENT_DATAGRAM`] bytes
//! ([`ClientMsg::Inputs`], [`inputs_datagram`]), so a lost datagram, or a link that stalls for a
//! moment, loses no command while a later datagram still carries it. Each packet can compress
//! its repeated commands independently, and [`decode_client_datagram`] reads it on its own.
//!
//! A client decodes what arrives with an [`Inbound`], which asks for a whole state
//! ([`ClientMsg::Resync`]) once when a delta cannot be applied. Links made worse on purpose, to
//! test on (a server's simulated connections, bots, test clients), are delayed and lost by one
//! schedule ([`link`]).

mod coder;
mod content;
mod cut;
mod delta;
pub mod framing;
pub mod link;
mod replication;
#[cfg(test)]
mod tests;
mod weights;
pub use content::{
    ContentFrames, ContentNode, MAX_CONTENT_CHILDREN, MAX_CONTENT_MESSAGE, MAX_CONTENT_NODE, content_messages,
    receive_content,
};
pub use cut::Cut;
pub use replication::{
    Arrival, BASELINES, Baseline, Head, Inbound, MAX_INBOX_STATES, MAX_SNAPSHOT_BYTES, Said, StateCompression,
    StateDecoder, StateEncoder, StateInbox, StateUpdate, Taken,
};
pub use weights::{ColumnWeight, Weights};

use integra_kernel::{ActorId, Participant, Profile, Sent};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Bumped on any incompatible change to these messages. 8: [`ClientMsg::Say`]. 9: profiles.
/// 10: section-aligned snapshot references
/// and bounded LZ4 state payloads. 11: [`ServerMsg::Content`]. 12: the game's command gained a
/// field. 13: places players found (`Hello::found`,
/// [`ServerMsg::PlaceNeeded`]). 14: screenings ([`ClientMsg::Screen`], [`ServerMsg::Episodes`],
/// [`ServerMsg::Screening`], [`ServerMsg::Watched`]). 15: how a state travelled
/// ([`StateMsg::travel`]) and how long a ping waited on the server ([`ServerMsg::Pong`]'s
/// `held_ms`). 16: a state rate per session (`Hello::state_interval`, [`ClientMsg::Rate`],
/// [`ServerMsg::Rate`]), the content a client holds already (`Hello::known`),
/// [`Refusal::SlowLink`] and [`Refusal::Oversize`], no periodic keyframes. 17: 15 and 16 on one
/// wire, with each state's signals ([`StateMsg::signals`]). 18: characters (`Hello::play`,
/// [`ServerMsg::Characters`], the character in `Welcome` and `PlaceNeeded`). 19: a fleet of
/// servers ([`ServerMsg::Redirect`], [`Auth::Ticket`]). 20: content nodes named by XXH3-128.
/// 21: WebTransport (*Transports*): deltas against acknowledged baselines ([`ClientMsg::Ack`],
/// [`StateUpdate::signals`] by the state that first carried them), commands sent redundantly
/// ([`ClientMsg::Inputs`]). 22: the game's data a client plays by (`Hello::data`). 23: commands
/// carry an acknowledgement ([`ClientMsg::Inputs`]'s `ack`). 24: commands carried again until
/// acknowledged, [`INPUT_REDUNDANCY`] in a datagram of up to [`MAX_CLIENT_DATAGRAM`] bytes.
/// 25: provisional accounts ([`Auth::Provisional`], [`ClientMsg::Secure`], [`ServerMsg::Secured`],
/// [`ServerMsg::NotSecured`], `provisional` in `Welcome` and `Characters`). 26: words said to a
/// home ([`Audience`] in [`ClientMsg::Say`], [`ServerMsg::Heard`], [`ServerMsg::Unsaid`]). 27: how a new
/// character begins (`start` in [`Play::New`]). 28: packet-local compression of input datagrams.
/// 29: no choice of how a new character begins (`start` gone from [`Play::New`]). 30: asks ride the
/// commands ([`Sent`], [`StateMsg::asked`]). 31: deltas say fields, entropy coded.
/// Clients and servers must be updated together.
pub const PROTOCOL_VERSION: u32 = 31;

/// The longest message a client may send after its `Hello`, in bytes. Inputs are a handful of
/// bytes.
pub const MAX_CLIENT_MESSAGE: usize = 512;
/// The most commands one [`ClientMsg::Inputs`] carries: the newest and, before it, those the
/// server has not acknowledged yet ([`StateMsg::ack`]), so a datagram lost now and then costs no
/// command, nor do a quarter of a second's sends lost while a link stalls.
pub const INPUT_REDUNDANCY: usize = 16;
/// The longest datagram a client may send (WebTransport: [`ClientMsg::Inputs`],
/// [`ClientMsg::Ack`]), in bytes: [`inputs_datagram`] carries the commands that fit. Within what
/// one QUIC packet carries on any path (QUIC's smallest, 1200 bytes, less its header, its
/// authentication tag and the datagram's framing, under 50 bytes together).
pub const MAX_CLIENT_DATAGRAM: usize = 1024;
/// The most content hashes a `Hello` may list as held already (`Hello::known`).
pub const MAX_KNOWN_CONTENT: usize = 512;
/// The longest `Hello`, in bytes: the name and password limits below, and [`MAX_KNOWN_CONTENT`]
/// hashes (each at most two 10-byte varints).
pub const MAX_HELLO_MESSAGE: usize = MAX_CLIENT_MESSAGE + MAX_KNOWN_CONTENT * 20 + 8;

/// Account names, and characters' names: 3 to 20 characters, ASCII letters, digits, `_` and `-`,
/// starting with a letter or a digit. Each unique regardless of case (accounts among accounts,
/// characters among characters).
pub const NAME_LENGTH: std::ops::RangeInclusive<usize> = 3..=20;
/// Passwords: 8 to 128 bytes.
pub const PASSWORD_LENGTH: std::ops::RangeInclusive<usize> = 8..=128;
/// The longest partition name a `Hello` may ask for, in bytes.
pub const PARTITION_NAME_LENGTH: usize = 32;
/// The longest founding request a `Hello` may carry (`Hello::found`), in bytes.
pub const MAX_FOUND_BYTES: usize = 160;
/// The longest text a [`ClientMsg::Say`] may carry, in bytes of UTF-8 (the game may keep less).
pub const MAX_SAY_BYTES: usize = 256;
/// How many [`ClientMsg::Say`]s a client may send at once, and then one every
/// [`SAY_EVERY_MS`]: a person talking, not a script. The server drops words beyond that, so a
/// client that keeps to it knows each one it sends is said.
pub const SAY_BURST: u32 = 5;
pub const SAY_EVERY_MS: u64 = 1500;
/// The most ticks between two [`StateMsg`]s a server sends a client, whatever its `--state-hz`,
/// the client's `Hello::state_interval` and the server's adaptation to its link
/// ([`ServerMsg::Rate`]) say. In flight peaks at the round trip plus about two state intervals
/// (the commands applied after a state was built, then those predicted while the next is on its
/// way), which the client's prediction limit (`integra_client::Predictor::max_ahead`) is derived
/// from.
pub const MAX_STATE_INTERVAL: u32 = 4;

/// Why `name` cannot be an account's name or a character's, if it cannot.
pub fn check_name(name: &str) -> Result<(), String> {
    if !NAME_LENGTH.contains(&name.len()) {
        return Err(format!("a name needs {} to {} characters", NAME_LENGTH.start(), NAME_LENGTH.end()));
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err("use only letters, digits, _ and -".into());
    }
    if !name.as_bytes()[0].is_ascii_alphanumeric() {
        return Err("a name must start with a letter or a digit".into());
    }
    Ok(())
}

/// Why `password` cannot be a password, if it cannot.
pub fn check_password(password: &str) -> Result<(), String> {
    if !PASSWORD_LENGTH.contains(&password.len()) {
        return Err(format!("a password needs {} to {} characters", PASSWORD_LENGTH.start(), PASSWORD_LENGTH.end()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg<C> {
    /// The first message on every connection.
    Hello {
        protocol: u32,
        /// `Game::NAME`; the server refuses another game.
        game: String,
        /// The client build's schema fingerprint; the server refuses a different one, since the
        /// client could not read its snapshots.
        schema: u64,
        /// The fingerprint of the game's data the client plays by (`integra_data::fingerprint`):
        /// the server refuses a different one, since the client would show and predict by other
        /// files than the server plays by (a page left open while its server restarted with new
        /// data).
        data: u64,
        auth: Auth,
        /// The partition a newcomer would like to start in (at most [`PARTITION_NAME_LENGTH`]
        /// bytes). The server decides: a character that belongs somewhere goes there, and a full
        /// place sends newcomers to another. Ignored for characters that already have a place.
        partition: Option<String>,
        /// Which of the account's characters to play ([`Play`]).
        play: Play,
        /// A place to found and live in (at most [`MAX_FOUND_BYTES`]: text only the game reads,
        /// `integra_kernel::Hosting::charter`), for a newcomer who belongs nowhere, where the game's
        /// places are founded by players; ignored for characters that already have a place, and
        /// when `partition` names one with room.
        found: Option<String>,
        /// The fewest ticks between two states this client wants (1 to [`MAX_STATE_INTERVAL`]):
        /// a weak device asks for fewer states. The server never sends faster, and sends slower
        /// when its link cannot carry them ([`ServerMsg::Rate`]).
        state_interval: u8,
        /// Content nodes this client holds already (at most [`MAX_KNOWN_CONTENT`]: the roots
        /// its last session in this page named, each held with everything under it), which the
        /// server does not send again. Only the client is hurt by a false claim.
        known: Vec<integra_kernel::content::ContentHash>,
    },
    /// The command for the client's next local tick. `seq` starts at 1 and increases by one
    /// (again after every move). `epoch` is the count, mod 256, of [`ServerMsg::Moved`] messages
    /// the client has taken in (0 after `Welcome`): the server drops an input whose epoch is not
    /// its session's current one, since it was meant for the actor the client no longer is.
    Input {
        epoch: u8,
        seq: u32,
        command: Sent<C>,
    },
    /// Commands as datagrams (WebTransport): the one numbered `seq` and, before it, those the
    /// server had not acknowledged when it went, oldest first (`commands` ends with `seq`'s), up
    /// to [`INPUT_REDUNDANCY`] in all and [`MAX_CLIENT_DATAGRAM`] bytes ([`inputs_datagram`]).
    /// The server takes each command once, the first time a datagram carries it, so a lost
    /// datagram costs nothing as long as one of the next carries what it did. `ack`:
    /// the newest state decoded since the last acknowledgement, as [`ClientMsg::Ack`] says it, so
    /// one datagram says both.
    Inputs {
        epoch: u8,
        seq: u32,
        commands: Vec<Sent<C>>,
        ack: Option<u64>,
    },
    /// The client decoded the state numbered `state` (`StateUpdate::id`), the newest it has
    /// (WebTransport): deltas may reference it from now on ([`Baseline::Acknowledged`]).
    Ack {
        state: u64,
    },
    Ping {
        client_time: f64,
    },
    /// Ask for a full state after a missing or invalid delta baseline.
    Resync,
    /// Use an operator tool (admin accounts only), as this client's actor: `tool` by its name in
    /// the catalog [`ServerMsg::Tools`] sent, `args` a JSON object as text. Answered by an
    /// [`ServerMsg::OpResult`] with the same `id`.
    Op {
        id: u32,
        tool: String,
        args: String,
    },
    /// Say `text` (at most [`MAX_SAY_BYTES`]) to `to` (see *Words*). The server limits how often a
    /// client may speak, whoever to, and drops the rest.
    Say {
        to: Audience,
        text: String,
    },
    /// About watching episodes (see *Screenings*).
    Screen(ScreenAsk),
    /// The fewest ticks between two states this client wants from now on (as
    /// `Hello::state_interval`).
    Rate { interval: u8 },
    /// Secure this provisional account ([`Auth::Provisional`]): from now on it signs in with
    /// `name` (as [`check_name`] allows; its own made-up name will do) and `password` (as
    /// [`check_password`] allows), and its character goes by `name` too. Answered by
    /// [`ServerMsg::Secured`], which ends the connection (the client signs in again with its
    /// token, as the character it played), or [`ServerMsg::NotSecured`], which does not.
    Secure { name: String, password: Secret },
}

/// What a client asks about screenings ([`ClientMsg::Screen`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenAsk {
    /// The episodes there are to watch: answered by [`ServerMsg::Episodes`].
    List,
    /// Watch the episode a listing named `key`: answered by [`Screening::Started`] or
    /// [`Screening::Refused`].
    Watch { key: u64 },
    /// Live, see through `actor`'s eyes (a participant the server allows: one of the client's
    /// side when any takes part); in a replay, follow them. Answered by [`Screening::Following`].
    Follow { actor: ActorId },
    /// A replay: play on at `speed`, in quarters of real time (4 is real time, 0 holds it still).
    Play { speed: u8 },
    /// A replay: go to `tick` (within [`Screening::Started`]'s `from..=to`).
    Seek { tick: u64 },
    /// Stop watching: answered by [`Screening::Ended`].
    Stop,
}

/// An episode there is to watch, as [`ServerMsg::Episodes`] lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    /// What [`ScreenAsk::Watch`] names it by.
    pub key: u64,
    /// The partition it is (was) played in.
    pub partition: String,
    /// Going on now (watched live), or over (a replay).
    pub live: bool,
    /// When it began, in Unix seconds, and how long it lasted (so far), in seconds.
    pub began: u64,
    pub seconds: u32,
    pub participants: Vec<Participant>,
    pub notable: bool,
    /// What the game says of it (`Episode::about`): JSON only the game's clients read.
    pub about: String,
    /// How many watch it now.
    pub watchers: u32,
}

/// Where a screening stands ([`ServerMsg::Screening`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Screening {
    /// Watching `key`: the states after this are of its world (start afresh, as after a
    /// `Moved`), live `delay_ms` behind the play, or a replay of ticks `from..=to`. Every
    /// participant so far, and who may be followed ([`ScreenAsk::Follow`]).
    Started {
        key: u64,
        partition: String,
        live: bool,
        delay_ms: u32,
        from: u64,
        to: Option<u64>,
        participants: Vec<Participant>,
        followable: Vec<ActorId>,
    },
    /// The states are seen through `actor`'s eyes (live), or follow them (a replay).
    Following { actor: ActorId },
    /// A replay is at `tick`, playing at `speed` (quarters of real time; 0: held still). Sent as
    /// either changes, and once a second as it plays.
    Playing { tick: u64, speed: u8 },
    /// Who may be followed changed (someone of the client's side joined the fight, say).
    Followable(Vec<ActorId>),
    /// Over: the states after this are of the client's own world again (as after a `Moved`,
    /// but its actor and epoch are as they were). `why` is for people.
    Ended { why: String },
    /// Not started, and why (for people).
    Refused { why: String },
}

/// A password, token or ticket in a message: the text it is on the wire, and never printed
/// (messages end up in logs).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("…")
    }
}

/// Who is connecting.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Auth {
    /// The session token from an earlier `Welcome`.
    Token(String),
    SignIn {
        name: String,
        password: String,
    },
    /// Create the account, then sign in.
    Register {
        name: String,
        password: String,
    },
    /// Sign in if the name has an account, or create it with this password if it does not: one
    /// form for returning players and newcomers alike.
    Enter {
        name: String,
        password: String,
    },
    /// The ticket a [`ServerMsg::Redirect`] handed over: it signs the character it names in on
    /// the server it names, once, for a little while. The `Hello` carrying it plays that
    /// character (its `play` is ignored).
    Ticket(String),
    /// A new **provisional** account, made on the spot: no form, no password. Its name and its
    /// one character's (name and profile) are made up for it (`integra_kernel::Hosting::newcomer`),
    /// and only the token `Welcome` hands out signs it in again, until it is secured with a name
    /// and a password of its player's ([`ClientMsg::Secure`]). One left unplayed for long is
    /// deleted, its character with it. Where places are founded by players, the server seats its
    /// character where it sees fit (the `Hello`'s `partition`, if it has room) rather than asking.
    Provisional,
}

/// Never prints a password or a token (messages end up in logs).
impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Auth::Token(_) => write!(f, "Token(…)"),
            Auth::Ticket(_) => write!(f, "Ticket(…)"),
            Auth::SignIn { name, .. } => write!(f, "SignIn {{ name: {name:?}, password: … }}"),
            Auth::Register { name, .. } => write!(f, "Register {{ name: {name:?}, password: … }}"),
            Auth::Enter { name, .. } => write!(f, "Enter {{ name: {name:?}, password: … }}"),
            Auth::Provisional => write!(f, "Provisional"),
        }
    }
}

/// Which of its characters an account plays ([`ClientMsg::Hello`]'s `play`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Play {
    /// Whichever the server picks: the character a dropped connection left in a match it still
    /// holds a place in, else the account's only one. Else (none, or several to choose from) the
    /// server answers [`ServerMsg::Characters`].
    Auto,
    /// This character (its [`Character::id`]).
    Character(u64),
    /// Make a character called `name` (as [`check_name`] allows, unique among characters) with
    /// `profile` (one the game accepts: `integra_kernel::Hosting::check_profile`), then play it.
    /// Refused, the server answers [`ServerMsg::Characters`] with why.
    New { name: String, profile: Profile },
    /// Delete this character (its [`Character::id`]) and everything kept for it, then answer
    /// [`ServerMsg::Characters`] (with why not, if it is in play).
    Delete(u64),
    /// Answer [`ServerMsg::Characters`] whatever the account has.
    List,
}

/// One of an account's characters, as [`ServerMsg::Characters`] lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Character {
    /// What a [`Play`] names it by, and the identity the game knows it as
    /// (`integra_kernel::Event::Join`): given out in order, never reused.
    pub id: u64,
    /// What people know it by.
    pub name: String,
    /// What the game keeps for it: its profile and its record as they stand.
    pub profile: Profile,
    pub record: integra_kernel::Record,
    /// The partition it belongs to, if any.
    pub home: Option<String>,
    /// When it was made, and when it last entered play (Unix seconds; 0: never).
    pub created: u64,
    pub played: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Signed in, playing `character` (its id), called `name`. `token` signs this account in
    /// again without the password (keep it secret; it expires after a month unused, or when the
    /// server restarts).
    Welcome {
        actor: ActorId,
        tick_hz: u32,
        account: String,
        character: u64,
        name: String,
        token: Secret,
        /// The partition the client plays in, and its actor is in, until a `Moved`.
        partition: String,
        /// The account is provisional ([`Auth::Provisional`]): its token alone signs it in, until
        /// it is secured ([`ClientMsg::Secure`]).
        provisional: bool,
    },
    /// Signed in, and the choice of a character is the player's (the account has none, or
    /// several; or the `Hello` asked for the list, or deleted one): the connection ends here.
    /// Connect again with `token` and a [`Play`]. `characters` are the account's, the one played
    /// last first; at most `max` may be kept. `why` says what went wrong with the `Hello`'s
    /// choice (that name is taken, that one is in play), empty if nothing did.
    Characters {
        account: String,
        token: Secret,
        characters: Vec<Character>,
        max: u32,
        why: String,
        /// The account is provisional ([`Auth::Provisional`]): it keeps its one character, and
        /// makes no other until it is secured.
        provisional: bool,
    },
    /// The rules sent the client's actor to another partition: it is now `actor` in `partition`.
    /// Every input from now on carries `epoch`; the states that follow are of the new place.
    /// The client starts its prediction over: entity ids mean nothing across partitions.
    Moved {
        actor: ActorId,
        partition: String,
        epoch: u8,
    },
    /// The client's character is played on another server now: the rules sent it to a place
    /// hosted there (`partition`), or it signed in where its place is not. The connection ends
    /// here; the client connects to `url` (a WebSocket address) with a `Hello` whose `auth` is
    /// [`Auth::Ticket`]`(ticket)`, listing the content it holds as `known`, and is welcomed there
    /// as a client that moved is (a new world; `Welcome` names its actor). `token` is the
    /// account's session token, valid on every server of the fleet. A ticket is good once, and
    /// only for a little while.
    Redirect {
        url: String,
        ticket: Secret,
        partition: String,
        token: Secret,
    },
    /// The connection is over; `reason` is for people, `kind` for programs.
    Refused {
        kind: Refusal,
        reason: String,
    },
    State(StateMsg),
    /// Wire state; decoded to State before prediction or interpolation.
    Update(StateUpdate),
    /// The answer to a [`ClientMsg::Ping`]: its `client_time` back, and how long the ping waited
    /// on the server from coming off the socket to its answer going on it (ms; a simulated link's
    /// delay not counted), so a client can tell the server's part of its round trip from the
    /// link's and its own.
    Pong {
        client_time: f64,
        held_ms: f32,
    },
    /// The operator tools this client may use (sent to admin accounts only, after `Welcome`):
    /// `{"tools": [...]}`, as `integra_kernel::tool::describe` writes a catalog.
    Tools {
        catalog: String,
    },
    /// What became of the client's [`ClientMsg::Op`] `id`: applied at `tick` (`ok`, and `result`
    /// is what the tool says it did, as JSON text), or refused (`result` says why).
    OpResult {
        id: u32,
        ok: bool,
        tick: u64,
        result: String,
    },
    /// Content nodes (children before the nodes naming them) that the states after this message
    /// may name; keep them before restoring any later state (see [`receive_content`]). After the
    /// older messages, so they keep their tags.
    Content(Vec<ContentNode>),
    /// Signed in as `character` (its id), but it belongs to no place, where the game's places
    /// are founded by players, and this `Hello` chose none it could be taken into: the
    /// connection ends here. Connect again with `token`, [`Play::Character`] and a `partition` to
    /// live in or a place to `found`. `why` says what went wrong with the choice this `Hello`
    /// made (that place is full, that name is taken), empty if it made none.
    PlaceNeeded {
        account: String,
        character: u64,
        token: Secret,
        why: String,
    },
    /// The episodes there are to watch ([`ScreenAsk::List`]): live ones first, then replays,
    /// newest first. `side` is the client's when it may watch from where its actor stands
    /// (`Observed::spectator`), else `why` it may not.
    Episodes {
        episodes: Vec<Listed>,
        side: Option<u64>,
        why: String,
    },
    /// Where the client's screening stands (see *Screenings*).
    Screening(Screening),
    /// How many watch, live, the episode the client's actor takes part in (0: nobody, or it
    /// is over).
    Watched {
        watchers: u32,
    },
    /// The ticks between the states this client is sent from now on: what it asked for, or more
    /// while its link cannot carry that ([`MAX_STATE_INTERVAL`] at most). Sent after `Welcome`
    /// and whenever it changes, before the first state at the new rate.
    Rate {
        interval: u8,
    },
    // New variants go last: `replication::UPDATE` is where `Update` is among them.
    /// The account is secured ([`ClientMsg::Secure`]): it signs in as `account` with its password
    /// from now on, and its character goes by `name`. The connection ends here; connect again
    /// with `token` to play on (the character's name and standing come with the new join).
    Secured {
        account: String,
        name: String,
        token: Secret,
    },
    /// The account was not secured, and `why` (for people): the name is taken or not allowed,
    /// the password too short, the account is no provisional one. Play goes on.
    NotSecured {
        why: String,
    },
    /// Words said to the home of this client's character ([`Audience::Home`]) by the character
    /// called `from` (this client's own too: that is how it knows they were said), cleaned up as
    /// `integra_kernel::words::clean` keeps them (see *Words*).
    Heard {
        from: String,
        text: String,
    },
    /// Words this client said to [`Audience::Home`] were said to nobody, and why.
    Unsaid {
        why: Unsaid,
    },
}

/// Who words a client says ([`ClientMsg::Say`]) are for (see *Words*).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Audience {
    /// Whoever the game decides hears them where the client's actor is (those near enough, say):
    /// an `integra_kernel::Event::Say` of the partition it plays in.
    Near,
    /// Everyone playing anywhere whose character the same place calls home as the speaker's
    /// (`integra_kernel::Hosting::homes`), wherever they are, the speaker too
    /// ([`ServerMsg::Heard`]).
    Home,
}

/// Why words said to [`Audience::Home`] were said to nobody ([`ServerMsg::Unsaid`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unsaid {
    /// No place calls the speaker's character home.
    Homeless,
    /// The server could not pass them on (the fleet's control plane is out of reach).
    Unreachable,
}

/// The protocol version a client's first message says it speaks, if it is a `Hello` of any
/// version (whatever else it holds): what a server reads to tell a client of another protocol to
/// reload rather than that its message made no sense.
pub fn hello_protocol(bytes: &[u8]) -> Option<u32> {
    #[derive(Deserialize)]
    enum Head {
        Hello { protocol: u32 },
    }
    match postcard::take_from_bytes::<Head>(bytes) {
        Ok((Head::Hello { protocol }, _)) => Some(protocol),
        Err(_) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// Another protocol, game, schema or data: the client must be updated.
    Incompatible,
    /// Wrong name or password, an unknown or expired token, or too many attempts.
    Unauthorized,
    /// `Register` with a name that is taken, or not allowed (or `Enter` creating one).
    BadName,
    /// The server has all the players it takes.
    Full,
    /// The same account connected again elsewhere, as any of its characters (this connection is
    /// the older one).
    Replaced,
    /// The client broke the protocol (flooding, garbage).
    Misbehaved,
    /// The connection stopped carrying the game: it took nothing the server wrote for longer
    /// than any working link would, or stopped answering.
    SlowLink,
    /// This client's view of its world is larger than a state may be ([`MAX_SNAPSHOT_BYTES`]).
    Oversize,
}

/// The authoritative world after a server tick. The server sends one every tick or every few (its
/// `--state-hz`, 60 a second by default, and the session's own rate: at most
/// [`MAX_STATE_INTERVAL`] ticks apart), so not necessarily every tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateMsg {
    /// The last of this client's commands the server has applied (0 before the first).
    pub ack: u32,
    /// The last of this client's asks the server has taken (0 before the first; see *Asks*).
    pub asked: u32,
    /// How many of this client's commands wait in the server's queue.
    pub queued: u16,
    /// The smallest wait on the server, in ms, of the commands applied since the state before
    /// (every tick in between, not only this state's); [`LATE_MARGIN_MS`] if one tick found none
    /// arrived in time (the server repeated the previous one, and the client's prediction of
    /// itself will be off). Clients nudge their tick rate so that the smallest recent value is a
    /// few ms: any more is latency for nothing.
    pub buffered_ms: f32,
    /// How it travelled, as the server measured it: filled in by its socket writer as the state
    /// goes out; the simulation, which builds the state, knows none of it (`Travel::default()`).
    pub travel: Travel,
    /// A kernel snapshot (`integra_kernel::Snapshot` bytes) of this client's view of the world.
    #[serde(with = "integra_kernel::bytes")]
    pub snapshot: Vec<u8>,
    /// The signals of every tick since the last state this client was sent, as this client's
    /// view lets it know them: `integra_kernel::Signals` batches, each tagged by its tick, one after
    /// another (`Signals::encode`; read back with `Signals::decode`). Empty: none.
    #[serde(with = "integra_kernel::bytes")]
    pub signals: Vec<u8>,
}

/// What a state says the margin was ([`StateMsg::buffered_ms`]) when a tick found none of the
/// client's commands waiting: late, by an amount nobody knows.
pub const LATE_MARGIN_MS: f32 = -1.0;

/// How a state travelled to a client, as its server measured it ([`StateMsg::travel`]): with a
/// client's own times (when it arrived, when a frame took it) and its round trip, what a state's
/// age is made of.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Travel {
    /// From the start of the tick the state was built on to its encoding by the socket writer,
    /// ms: the rest of that tick, the views, and the wait for the writer (a simulated link's delay
    /// not counted).
    pub held_ms: f32,
    /// The server's latest round trip to this client at the transport (a WebSocket ping, which a
    /// browser answers without its page), ms: the link alone; negative before the first.
    pub link_ms: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bad message: {}", self.0)
    }
}

impl std::error::Error for DecodeError {}

/// The wall clock, in whole seconds since the Unix epoch (0 before it): what episodes, saves and
/// sessions are dated by, and what a partition is told the time is (`Event::Time`).
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    postcard::to_allocvec(message).expect("encoding to memory cannot fail")
}

/// Reserved client datagram tag. Plain datagrams start with their postcard ClientMsg
/// discriminant. This tag instead precedes an independent LZ4 block containing Inputs.
const PACKED_INPUTS: u8 = 127;

/// [`ClientMsg::Inputs`] as a datagram, encoded: the newest of `commands` (oldest first, numbered
/// one after another up to `seq`; at least one) and before it as many of the others as fit in
/// [`MAX_CLIENT_DATAGRAM`] bytes, [`INPUT_REDUNDANCY`] in all at most; with `ack`.
pub fn inputs_datagram<C: Serialize + Clone>(epoch: u8, seq: u32, commands: &[Sent<C>], ack: Option<u64>) -> Vec<u8> {
    let mut from = commands.len().saturating_sub(INPUT_REDUNDANCY);
    loop {
        let mut bytes = encode(&ClientMsg::Inputs { epoch, seq, commands: commands[from..].to_vec(), ack });
        // Choose the command window before compression: even after inflation it fits the
        // receiver's fixed buffer. A packet never needs a previous packet's dictionary.
        if (replication::COMPRESS_FROM..=MAX_CLIENT_DATAGRAM).contains(&bytes.len()) {
            use lz4_flex::block::{compress_into, get_maximum_output_size};
            let mut block = [0; get_maximum_output_size(MAX_CLIENT_DATAGRAM)];
            let size = compress_into(&bytes, &mut block).expect("room for a maximum-sized block");
            if size + 1 < bytes.len() {
                bytes.clear();
                bytes.push(PACKED_INPUTS);
                bytes.extend_from_slice(&block[..size]);
            }
        }
        if bytes.len() <= MAX_CLIENT_DATAGRAM || from + 1 >= commands.len() {
            return bytes;
        }
        from += 1;
    }
}

/// Read a client datagram, including plain acknowledgements. Both the datagram and its
/// decompressed contents are bounded independently.
pub fn decode_client_datagram<C: DeserializeOwned>(bytes: &[u8]) -> Result<ClientMsg<C>, DecodeError> {
    if bytes.len() > MAX_CLIENT_DATAGRAM {
        return Err(DecodeError("client datagram too large".into()));
    }
    let Some(block) = bytes.strip_prefix(&[PACKED_INPUTS]) else { return decode(bytes) };
    let mut plain = [0; MAX_CLIENT_DATAGRAM];
    let len = lz4_flex::block::decompress_into(block, &mut plain)
        .map_err(|_| DecodeError("invalid or oversized input block".into()))?;
    match decode(&plain[..len])? {
        inputs @ ClientMsg::Inputs { .. } => Ok(inputs),
        _ => Err(DecodeError("packed datagram must contain inputs".into())),
    }
}

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, DecodeError> {
    postcard::from_bytes(bytes).map_err(|e| DecodeError(e.to_string()))
}
