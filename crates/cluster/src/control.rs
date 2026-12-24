//! What nodes ask the control plane ([`ControlRequest`], answered by a [`ControlReply`]) and what
//! it tells them unasked ([`ControlPush`]).
//!
//! A node keeps one link to the control plane (a lone server: the control plane in its own
//! process, over the same link). Nothing here is asked from inside a tick: the simulation thread
//! hands requests to the node's link and takes the answers on a later tick, as it takes a level
//! built off its thread.

use std::net::{IpAddr, SocketAddr};

use integra_kernel::{Origin, Participant, Profile, Record};
use integra_protocol::{Auth, Refusal, Secret, Unsaid};
use serde::{Deserialize, Serialize};

use crate::fleet::{Epoch, Load, Location, NodeId, NodeInfo, Region};

/// What a node asks the control plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ControlRequest {
    // ---- the fleet ----
    /// Join the fleet (the first request on a link). Answered [`ControlReply::Registered`], or an
    /// error: an unknown region, or another build than the control plane's. `hosting` is what the
    /// node hosts already, with each lease's epoch (none for a node just started; a node whose
    /// link to the control plane broke and came back lists what it kept running): a lease still
    /// current is kept, any other partition is told [`ControlPush::Unhost`].
    Register { node: NodeInfo, hosting: Vec<(String, Epoch)> },
    /// Still here, and this busy: about once a second. A node that stops beating for long
    /// enough loses its leases, and the partitions it hosted are given to others.
    Heartbeat { load: Load },

    // ---- accounts ----
    /// Who is signing in ([`Auth`], never a ticket: a ticket is checked by the node it is for),
    /// from where (throttled per name and per address, fleet-wide). [`ControlReply::SignedIn`]
    /// or [`ControlReply::Refused`].
    Authenticate { auth: Auth, address: IpAddr },
    /// The account's characters, each with its home ([`ControlReply::Characters`]).
    Characters { account: String },
    /// Make a character (a name the accounts take; the node checked the profile with the game; its
    /// first record, empty). [`ControlReply::Character`] or an error for people.
    CreateCharacter { account: String, name: String, profile: Profile, record: Record },
    /// Delete a character for good: refused while it is in play or a match holds it; else every
    /// node hears [`ControlPush::Forget`] and the accounts let it go.
    DeleteCharacter { account: String, character: u64 },
    /// Which of these characters a match still holds a place for, if any
    /// ([`ControlReply::Identity`]): the one `Play::Auto` plays.
    Held { identities: Vec<u64> },
    /// The records the rules changed (`Hosting::records`), newest last: each kept if it is newer
    /// than the one kept ([`RecordWrite`]), with the profile the rules changed with it, if they
    /// did (`Hosting::profiles`). Unanswered (sent as a notice).
    Records { writes: Vec<RecordWrite> },
    /// Secure the provisional `account` (`integra_protocol::ClientMsg::Secure`): it signs in as
    /// `name` with `password` from now on, and its character is called `name` too.
    /// [`ControlReply::Secured`], or an error for people (the name taken or not allowed, the
    /// password too short, the account no provisional one).
    Secure { account: String, name: String, password: Secret },

    // ---- play ----
    /// `account` plays `character` on the asking node from now on, from `origin` (where the
    /// player plays from: what places follow, see [`ControlRequest::Move`]): an account plays one
    /// character at a time, so whichever session of it is in play elsewhere is ended
    /// ([`ControlPush::Kick`] to its node). Answered with the claim and the character's newest
    /// record ([`ControlReply::Claimed`]); the session's record writes carry the claim.
    Claim { account: String, character: u64, origin: Origin },
    /// The session of that claim ended (unanswered). A newer claim is never released by an older.
    Release { account: String, claim: Epoch },
    /// `account`, playing on the asking node, says `text` to its home
    /// (`integra_protocol::Audience::Home`): to every account playing anywhere whose character
    /// the place its own character lives in calls home, itself too, each node one of them plays on
    /// told [`ControlPush::Heard`]. Nothing of it is kept. [`ControlReply::Ok`] (words that clean
    /// up to nothing are passed to nobody), [`ControlReply::Unsaid`] when no place calls its
    /// character home, or an error when the asking node does not hold its claim.
    SayHome { account: String, text: String },

    // ---- the directory ----
    /// Where a signing-in character plays (`Routed`): a match that holds it, else its home, else
    /// `wanted` if it is open with room and none of `kin` lives there; else, where players found
    /// places, founding (`found`) or choosing ([`Routed::PlaceNeeded`]), unless it is to be
    /// seated where the control plane sees fit (`settle`: a provisional account's character):
    /// then the busiest open place, else founding a spare one (`Hosting::spare_charter`);
    /// elsewhere the open place with the most room. A newcomer routed counts against a place's
    /// vacancies until the place next reports.
    Route { identity: u64, kin: Vec<u64>, wanted: Option<String>, found: bool, settle: bool },
    /// Where a partition is hosted now, if anywhere ([`ControlReply::Located`]).
    Locate { partition: String },
    /// What changed in partitions this node hosts (unanswered; about once a second).
    Report { partitions: Vec<PartitionReport> },
    /// What anyone may know before signing in (the public `/partitions` answer, as JSON:
    /// [`ControlReply::Json`]).
    Listing,

    // ---- placement ----
    /// Host the instance `partition` (`Hosting::instance`: built from `level` and `seed`, kept if
    /// `keep`) somewhere: where it is hosted already, else on a node of the region of `origin`
    /// (the asking node itself when it is in that region and has room). [`ControlReply::Located`].
    /// A node chosen other than the asker is told [`ControlPush::Host`]; one that is the asker
    /// hosts it itself, then says [`ControlRequest::Hosted`].
    Place { partition: String, level: String, seed: u64, keep: bool, origin: Origin },
    /// Found the place `request` asks for (`Hosting::charter`, shown every place of the fleet;
    /// an empty request: the game's spare, `Hosting::spare_charter`), for `founder`, on a node of
    /// `origin`'s region: [`ControlReply::Chartered`] (the partition to build and make its
    /// founder's, and where), or [`ControlReply::PlaceNeeded`] with why not.
    Found { request: String, founder: Founder, origin: Origin },
    /// The asking node hosts `partition` under `epoch` now (built or loaded, and a founded place
    /// saved once): it is in the directory from here on.
    Hosted { partition: String, epoch: Epoch },
    /// The asking node let `partition` go, its last save written and its journal flushed
    /// (unanswered): an instance nobody was in leaves the directory; a durable partition the
    /// control plane asked for ([`ControlPush::Unhost`] with no `to`: a move, see
    /// [`ControlRequest::Move`]) goes to a node of its new region now; one the node gives back
    /// because it stops goes to another node now.
    Unhosted { partition: String, epoch: Epoch },

    // ---- episodes ----
    /// Every episode there is to watch on the asking node, live or kept (unanswered; sent as it
    /// changes, replacing what the node showed before): what [`ControlRequest::Episodes`] lists
    /// for every node.
    Showing { episodes: Vec<Shown> },
    /// Every episode there is to watch in the fleet, with the node to watch it from
    /// ([`ControlReply::Episodes`]).
    Episodes,

    // ---- operators ----
    /// Every node and partition of the fleet, as JSON ([`ControlReply::Json`]).
    Fleet,
    /// Start the whole game over (an admin's `reset_game`, `args` its JSON): every node lets its
    /// partitions go and erases them, the accounts are erased (the seeded admin kept). Answered
    /// once it is done ([`ControlReply::Json`]).
    Reset { operator: String, args: String },
    /// Move durable partition `partition` to the region named `region` (an operator's, over
    /// `/api/fleet/move`): its holder is told [`ControlPush::Unhost`] with no `to`, saves it and
    /// lets it go, and once it says [`ControlRequest::Unhosted`] the partition is given to a node
    /// of that region under a new epoch, which loads it; nobody is seated in it meanwhile. The
    /// control plane moves a place by itself the same way, once most of those it calls home have
    /// played from another region for long enough, when nobody is in it. [`ControlReply::Ok`],
    /// or an error (no such partition or region; not a durable partition).
    Move { partition: String, region: String },
}

/// What the control plane answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ControlReply {
    Ok,
    /// Something went wrong that the asker can do nothing about but say.
    Error(String),
    /// The node's number in the fleet, its region and every region.
    Registered { node: NodeId, region: Region, regions: Vec<Region> },
    SignedIn(SignedIn),
    Refused { kind: Refusal, reason: String },
    Characters(Vec<Kept>),
    Character(Kept),
    Identity(Option<u64>),
    Claimed(Claimed),
    Routed(Routed),
    Located(Option<Location>),
    /// A place to found: what to build, and where.
    Chartered { spec: PartitionSpec, location: Location },
    PlaceNeeded(String),
    Json(String),
    /// Every episode there is to watch in the fleet: each node's live ones first, then its kept.
    Episodes(Vec<FleetEpisode>),
    /// The account is secured ([`ControlRequest::Secure`]): it signs in as `account`, and its
    /// character goes by `name`.
    Secured { account: String, name: String },
    /// Words said to a home ([`ControlRequest::SayHome`]) were said to nobody, and why.
    Unsaid(Unsaid),
}

/// What the control plane tells a node unasked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ControlPush {
    /// Host this partition from now on, under its lease: load it from the store (and what was
    /// journaled after), or build it (a game partition never stored, an instance, a place being
    /// founded), then say [`ControlRequest::Hosted`].
    Host { spec: PartitionSpec },
    /// Stop hosting `partition`: save it and let it go. Its players are sent to `to` if it is
    /// hosted elsewhere now (a partition moved to another node), else signed out to sign in again.
    Unhost { partition: String, to: Option<Location> },
    /// End the session of `account` whose claim is `claim` (it signed in elsewhere).
    Kick { account: String, claim: Epoch },
    /// The character `identity` is gone for good: every partition hosted here hears
    /// `Event::Forget` in its next tick.
    Forget { identity: u64 },
    /// The game starts over: let every partition go without saving, and erase what the store
    /// keeps of them.
    Reset,
    /// The character called `from` said `text` to its home ([`ControlRequest::SayHome`], cleaned
    /// up as `integra_kernel::words::clean` keeps words): tell each session of this node `to`
    /// names, by its account and claim (`integra_protocol::ServerMsg::Heard`). Words are passed on
    /// at most once: a node whose link has no room for them now is not told, and a session that
    /// ended meanwhile is not either.
    Heard { to: Vec<(String, Epoch)>, from: String, text: String },
}

/// A signed-in account: its id, its name, the token that signs it in again (on any node), whether
/// it is an admin or provisional (`integra_protocol::Auth::Provisional`: its token alone signs it
/// in, until it is secured), and its characters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedIn {
    pub id: u64,
    pub name: String,
    pub token: Secret,
    pub admin: bool,
    pub provisional: bool,
    pub characters: Vec<Kept>,
}

/// One of an account's characters, as it stands: its id (the identity the game knows it by), its
/// name, its profile and its newest record, when it was made and last entered play (Unix
/// seconds; 0: never), and the partition it lives in, if any.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub id: u64,
    pub name: String,
    pub profile: Profile,
    pub record: Record,
    pub created: u64,
    pub played: u64,
    pub home: Option<String>,
}

/// A record the rules changed, as the node playing the character writes it: kept only if its
/// `(claim, seq)` is newer than the kept one's, so a node that lost the character (it moved on,
/// signed in elsewhere) can never write over what the newer one wrote. `profile` is the
/// character's profile as the rules last changed it (`Hosting::profiles`), kept with the record;
/// `None` when the rules did not change it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordWrite {
    pub identity: u64,
    /// The claim of the session that earned it ([`Claimed::claim`]).
    pub claim: Epoch,
    /// Counts up within one claim.
    pub seq: u64,
    pub record: Record,
    pub profile: Option<Profile>,
}

/// An account's claim to play a character on a node ([`ControlRequest::Claim`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claimed {
    pub claim: Epoch,
    /// The character's newest record.
    pub record: Record,
}

/// Where a signing-in character goes ([`ControlRequest::Route`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Routed {
    /// To this partition.
    Seat(Location),
    /// To the place its `Hello` asks to found ([`ControlRequest::Found`]).
    Found,
    /// Nowhere until it chooses a place or founds one: why its choice would not do (empty if it
    /// made none).
    PlaceNeeded(String),
    Refused { kind: Refusal, reason: String },
}

/// Who founds a place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Founder {
    pub account: String,
    /// The character, by identity and name.
    pub identity: u64,
    pub name: String,
}

/// A partition the control plane gives a node to host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartitionSpec {
    pub name: String,
    /// What it is built from when nothing is stored of it.
    pub level: String,
    pub seed: u64,
    pub kind: PartitionKind,
    pub epoch: Epoch,
}

/// What kind of partition a [`PartitionSpec`] is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartitionKind {
    /// One of the game's own (`Hosting::partitions`): stored, built afresh only if never stored.
    Game,
    /// A place players founded: stored. `founding` while it is being founded (built, then made
    /// its founder's: `Hosting::found`); a founded place whose store is missing is an error.
    Founded { founding: Option<Founding> },
    /// An instance the rules sent someone to (`Hosting::instance`): stored only if `keep`.
    Instance { keep: bool },
    /// A level an operator's `visit` asked for: never stored.
    Visit,
}

/// A place being founded: what `Hosting::found` is told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Founding {
    pub request: String,
    pub founder: Founder,
}

/// What changed in one partition a node hosts, since its last report: each field only when it
/// changed (the first report of a partition carries all of them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartitionReport {
    pub name: String,
    pub epoch: Epoch,
    /// Every identity it calls home now (`Hosting::homes`), ascending.
    pub homes: Option<Vec<u64>>,
    /// What it lists as (`Hosting::listing`), as JSON text.
    pub listing: Option<String>,
    /// How many more newcomers it takes (`Hosting::admission` of nobody in particular): `None` in
    /// the outer option is no change; `Some(None)` takes none.
    pub vacancies: Option<Option<u32>>,
    /// How many players are seated in it (bots not counted): what a move waits for to be none.
    pub present: Option<u32>,
}

/// An episode a node shows ([`ControlRequest::Showing`]): what its listing says of it
/// (`integra_protocol::Listed`), with the key the node knows it by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    /// The node's own key for it: what it is asked to screen by (a watcher's node names it with
    /// this and the node's number together).
    pub key: u64,
    pub partition: String,
    /// Going on now (watched live, delayed), or over (a replay from the node's recordings).
    pub live: bool,
    /// When it began, in Unix seconds, and how long it lasted, in seconds (0 while it goes on:
    /// the listing counts from `began`).
    pub began: u64,
    pub seconds: u32,
    pub participants: Vec<Participant>,
    pub notable: bool,
    /// What the game says of it (`Episode::about`).
    pub about: String,
    /// How many watch it now, from any node.
    pub watchers: u32,
}

/// An episode of the fleet, and the node to watch it from ([`ControlReply::Episodes`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetEpisode {
    pub node: NodeId,
    /// Where other nodes reach that node ([`NodeInfo::peer`]).
    pub peer: SocketAddr,
    pub episode: Shown,
}

