//! What nodes say to each other: mail between partitions, admissions of players moving to a
//! partition another node hosts, and screenings of episodes watched from another node.
//!
//! A move across nodes is two steps, so a player is never lost between them: the node the player
//! leaves asks the destination's node to [`PeerRequest::Admit`] them, and only once it answers
//! with a ticket does the actor leave its partition and its client hear `Redirect` (the ticket
//! and the destination node's URL). The destination keeps the seat, the traveller's character,
//! profile, record and arrival with it, until the client brings the ticket (once) or it expires.
//! A destination that refuses leaves the actor where it is, as a departure to a partition nobody
//! hosts does.
//!
//! **Watching across nodes.** An episode is screened where it is played (or was recorded): a
//! watcher on another node asks that node to [`PeerRequest::Watch`] it, with a number of its own
//! for the watch and the watcher's side, and the hosting node runs the screening (live, delayed
//! as for its own watchers; or a replay from its recordings) and relays what the screening
//! publishes for that watcher ([`PeerRequest::Screened`]: content first, then the signals and the
//! state that name it, and what the screening tells the watcher) to the watcher's node, which
//! puts it into the watcher's session as a screening of its own would, so the watcher's actor
//! stays in its own world. A screening is delay-tolerant, so the relay adds nothing a watcher
//! notices. The watching node asks for more ([`PeerRequest::Screen`]: see through someone else,
//! play, seek) and stops ([`PeerRequest::Unwatch`]); the hosting node ends a watch with
//! [`Screened::Over`] (the episode and its tail over, the screening lost). A hosting node that
//! says nothing for a while is taken to be gone, and the watch ends.

use std::net::SocketAddr;

use integra_kernel::{Origin, Profile, Record};
use integra_protocol::{ContentNode, ScreenAsk, Screening, Secret};
use serde::{Deserialize, Serialize};

/// What one node asks another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PeerRequest {
    /// What partition `from`'s rules sent partition `to` (`Hosting::messages`), delivered in its
    /// next tick as `Event::Message`. One way: mail is never answered, and may be lost.
    Mail {
        from: String,
        to: String,
        #[serde(with = "integra_kernel::bytes")]
        body: Vec<u8>,
    },
    /// Keep a seat in partition `to` for `traveller`, whose client will bring the ticket
    /// answered ([`PeerReply::Admitted`]). Waits while `to` is being built or founded here.
    Admit { to: String, traveller: Traveller },
    /// A bot the rules sent to partition `to`, arriving with `arrival` (one way).
    Bot { to: String, arrival: u64 },
    /// Screen the episode this node shows as `key` ([`crate::control::Shown`]) for a watcher on
    /// the asking node (reached at `from`, [`NodeInfo::peer`](crate::fleet::NodeInfo::peer)),
    /// which knows the watch as `watch` and whose actor is of `side` (`Observed::spectator`,
    /// decided where the watcher stands). Answered [`PeerReply::Watching`] once the screening
    /// runs (it may take a moment to start), or [`PeerReply::NotWatching`].
    Watch { from: SocketAddr, watch: u64, key: u64, side: u64 },
    /// What the watcher of `watch` on node `from` asks of its screening (seeing through someone,
    /// playing, seeking; never listing, watching or stopping). One way.
    Screen { from: SocketAddr, watch: u64, ask: ScreenAsk },
    /// The watcher of `watch` on node `from` stopped watching (one way).
    Unwatch { from: SocketAddr, watch: u64 },
    /// What the screening of `watch` published for its watcher since the last of these, in order
    /// (the hosting node to the watching node); none while there is nothing, so the watching node
    /// knows the hosting node is still there. Answered [`PeerReply::Ok`].
    Screened { watch: u64, items: Vec<Screened> },
}

/// One thing a screening published for a remote watcher ([`PeerRequest::Screened`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Screened<S = Vec<u8>> {
    /// Content nodes the states to come name that the watcher has not been sent, children first,
    /// as a client is sent them (compressed, bounded and checked as the protocol's are).
    Content(Vec<ContentNode>),
    /// The signals of the state to come (`Signals::encode`d batches).
    Signals(#[serde(with = "integra_kernel::bytes")] Vec<u8>),
    /// The watcher's state. On the link this holds a StateEncoder frame against the previous
    /// successful call for this watch. The sink expands it before coalescing states.
    State(S),
    /// What the screening tells the watcher (whom it sees through, where a replay stands).
    Message(Screening),
    /// The watch is over, and why (for people).
    Over(String),
}

/// What a node answers another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeerReply {
    /// The seat is kept: the client connects with this ticket (`Auth::Ticket`).
    Admitted { ticket: Secret },
    /// No seat, and why (for the log).
    NotAdmitted(String),
    /// The screening runs: what its watcher is told first (`Screening::Started`).
    Watching(Screening),
    /// Not screened, and why (for the watcher).
    NotWatching(String),
    Ok,
}

/// A player on their way to a partition another node hosts: everything its join there needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Traveller {
    /// The account, and its session token (what `Welcome` hands back), and whether it is an admin.
    pub account: String,
    /// The account's number: what never changes about it (its name may: `Secure`).
    pub account_id: u64,
    pub token: Secret,
    pub admin: bool,
    /// The character: its identity and name, profile and newest record.
    pub identity: u64,
    pub name: String,
    pub profile: Profile,
    pub record: Record,
    /// What the rules handed over (`Departure::arrival`), 0 for one signing in.
    pub arrival: u64,
    /// Where the player plays from: the region they first reached the fleet in.
    pub origin: Origin,
    /// The account is provisional (`integra_protocol::Auth::Provisional`).
    pub provisional: bool,
}
