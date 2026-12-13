//! # integra-cluster
//!
//! A game's partitions hosted by a **fleet** of servers instead of one: many *nodes*, each a
//! server hosting some partitions (`integra-server`), in many *regions*, and one *control plane*
//! (`integra-control`) that keeps what no single node can see. This crate is the vocabulary they
//! share and the links they speak it over; neither side's logic is here.
//!
//! **What stays on a node.** A partition is never split: a node steps the partitions it hosts on
//! one simulation thread exactly as a lone server does, and everything between two partitions on
//! the same node (a move, a message) stays the in-process, same-tick path. Only what crosses to
//! another node goes over a link, and only ever as what the rules already allow to be late or lost:
//! a message (`Hosting::messages`: rules must not rely on delivery) and a move (`Hosting::departures`:
//! a destination that does not take the actor leaves it where it is).
//!
//! **What the control plane keeps** ([`control`]): the accounts and their characters (profiles,
//! records, session tokens), which character of an account is in play and where (an account plays
//! one at a time), the *directory* (which node hosts which partition, under which lease [`Epoch`];
//! which identity is at home where, [`Hosting::homes`](integra_kernel::Hosting::homes); what each
//! place lists), founding places (`Hosting::charter` over every place of the fleet, numbers and
//! names reserved once) and *placement* (which node a new place or an instance goes to: one in the
//! region of the players it is for). It is low traffic and off every tick's path: a node asks it
//! things at sign-in, at a move to a partition it does not know, at founding, and reports to it
//! about once a second. Knowing who plays where and who lives where, it also passes words said to
//! a home on to the nodes its people play on ([`ControlRequest::SayHome`]), keeping none of them.
//!
//! **What nodes say to each other** ([`peer`]): mail between partitions, *admissions*: a node
//! sending a player to a partition another node hosts asks that node to admit them first, which
//! keeps a seat for them and answers with a ticket; only then does the actor leave, and its client
//! is told [`Redirect`](integra_protocol::ServerMsg::Redirect) to connect there with the ticket;
//! and *screenings* watched from another node, relayed from the node screening the episode to
//! the watcher's (watching tolerates delay; play does not). Clients always talk straight to the
//! node that hosts their partition: no relay sits between a player and the simulation, so a fleet
//! adds no latency to play.
//!
//! **The links** ([`link`]) carry all of it: a node keeps one to the control plane
//! ([`control_link`]) and one to each node it talks to ([`peers`], a pool that connects on
//! first use and reconnects by itself). Every link opens with a Noise handshake keyed by the
//! fleet's one shared secret ([`key`], [`noise`]) and is encrypted from its first byte, since
//! links cross regions over the public internet; a lone server runs the control plane in its
//! own process over the same frames without the cipher. Clients never use them: they talk to
//! nodes over WebSocket.
//!
//! **Regions** ([`Region`]) are named in the fleet's configuration, each with where it is on
//! Earth. A player plays from the region of the node they first reached (geo-routed DNS sends each
//! to the nearest), and that [`Origin`](integra_kernel::Origin) travels with them into every join,
//! so the rules can keep near players near each other.

pub mod backoff;
pub mod control;
pub mod control_link;
pub mod fleet;
pub mod key;
pub mod link;
pub mod noise;
pub mod peer;
pub mod peers;

pub use backoff::Backoff;
pub use control::{
    Claimed, ControlPush, ControlReply, ControlRequest, FleetEpisode, Founder, Founding, Kept, PartitionKind,
    PartitionReport, PartitionSpec, RecordWrite, Routed, Shown, SignedIn,
};
pub use fleet::{Build, Epoch, Load, Location, NodeId, NodeInfo, Region};
pub use key::{FleetKey, KeyError};
pub use link::{Bounds, Caller, Handler, LinkError, Session};
pub use peer::{PeerReply, PeerRequest, Screened, Traveller};
pub use peers::Peers;
