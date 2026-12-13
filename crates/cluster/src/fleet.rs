//! The fleet itself: nodes, regions, builds, leases, where a partition is.

use std::net::SocketAddr;

pub use integra_kernel::Epoch;
use integra_kernel::Origin;
use serde::{Deserialize, Serialize};

/// A node of the fleet, as the control plane numbers them when they register (from 1, never
/// reused while it runs; a node that registers again after a restart gets a new one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u64);

impl std::fmt::Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "node {}", self.0)
    }
}

/// A region of the fleet, as its configuration names it: its number (from 1; 0 is no region,
/// [`Origin::UNKNOWN`]), its name (`eu-central`) and where it is on Earth, in hundredths of a
/// degree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub id: u16,
    pub name: String,
    pub latitude: i16,
    pub longitude: i16,
}

impl Region {
    /// What a player playing from this region carries into every join.
    pub fn origin(&self) -> Origin {
        Origin { region: self.id, latitude: self.latitude, longitude: self.longitude }
    }
}

/// What a node runs: every node and the control plane must run the same, since partitions,
/// records and travellers pass between them as bytes only one build reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    /// `Game::NAME`.
    pub game: String,
    /// The game's schema fingerprint.
    pub schema: u64,
    /// `integra_protocol::PROTOCOL_VERSION`.
    pub protocol: u32,
    /// The commit it was built from (`integra_host::commit`), if stamped.
    pub commit: Option<String>,
}

/// A node, as it introduces itself to the control plane.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeInfo {
    /// Its region, by name (one of the fleet's).
    pub region: String,
    /// Where clients connect to it: a WebSocket URL (`wss://node-3.eu.example.com/ws`).
    pub url: String,
    /// Where other nodes reach it ([`crate::peer`]).
    pub peer: SocketAddr,
    pub build: Build,
    /// The most players it seats (`--max-players`).
    pub capacity: u32,
}

/// How busy a node is, as it reports with every heartbeat: what placement weighs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Load {
    /// Players seated (bots not counted).
    pub players: u32,
    /// Partitions hosted.
    pub partitions: u32,
    /// The slowest tick of the last second, in milliseconds.
    pub tick_ms: f32,
}

/// Where a partition is hosted: the node, its lease, and how to reach the node (clients by
/// `url`, nodes by `peer`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub partition: String,
    pub node: NodeId,
    pub epoch: Epoch,
    pub url: String,
    pub peer: SocketAddr,
    /// The node's region.
    pub region: u16,
}
