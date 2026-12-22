//! The links between nodes ([`crate::peer`] is what goes over them): a node serves other nodes
//! with [`serve`], and reaches them through one [`Peers`] pool, keyed by where each node
//! listens ([`NodeInfo::peer`](crate::fleet::NodeInfo::peer), as the directory names it).
//!
//! A peer is connected the first time it is used, and from then on kept: when its link breaks
//! it is connected again in the background, waiting [`RECONNECT_MIN`] before the first try and
//! twice as long after each failure up to [`RECONNECT_MAX`] (a [`Backoff`]: each wait at random
//! in its upper half). Nothing waits on a peer that is
//! down: a call fails at once with [`LinkError::Down`], and a notice is dropped and counted
//! ([`Peers::dropped`]), as is one that does not fit the link's queue (mail may be lost, by
//! contract). While the first connection is being made, calls and notices queue into it and go
//! out the moment it is up, in order; if it fails, they fail. Notices to one peer go out in the
//! order they were given, which keeps the mail between two partitions in order; each peer has
//! a link and tasks of its own, so a slow peer holds up no other. Bounded by [`BOUNDS`].

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

use crate::backoff::Backoff;
use crate::key::FleetKey;
use crate::link::{self, Bounds, Caller, ClientEnd, Handler, LinkError, Session};
use crate::peer::{PeerReply, PeerRequest};

/// The bounds of a peer link: a frame may be as large as a traveller with a large record, or a
/// partition's mail of one tick, and a node may have a tick's worth of them queued to a peer
/// that is slow to read.
pub const BOUNDS: Bounds = Bounds { max_frame: 4 << 20, max_queued: 16 << 20 };

/// The wait before the first reconnection to a peer whose link broke.
pub const RECONNECT_MIN: Duration = Duration::from_millis(250);

/// The longest wait between reconnections, reached by doubling.
pub const RECONNECT_MAX: Duration = Duration::from_secs(10);

/// Nodes push nothing to each other: everything between them is asked or noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoPush {}

/// Another node, as the serving node sees it.
pub type PeerSession = Session<NoPush>;

/// Serve the other nodes: what they ask and notice, handled by `handler`.
pub async fn serve<H>(listener: TcpListener, key: FleetKey, handler: Arc<H>) -> io::Result<()>
where
    H: Handler<PeerRequest, PeerReply, NoPush>,
{
    link::serve(listener, key, handler, BOUNDS).await
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A node's links to the other nodes, made as they are used and kept up in the background.
/// Dropping the pool closes them all.
pub struct Peers {
    key: FleetKey,
    peers: Mutex<HashMap<SocketAddr, Arc<Peer>>>,
    dropped: AtomicU64,
}

struct Peer {
    state: Mutex<State>,
    /// The pool is gone: stop reconnecting.
    forgotten: AtomicBool,
}

enum State {
    /// Connected, or being connected the first time.
    Live(Caller<PeerRequest, PeerReply>),
    /// The link broke (or never came up); reconnecting in the background.
    Down,
}

impl Peers {
    pub fn new(key: FleetKey) -> Self {
        Self { key, peers: Mutex::new(HashMap::new()), dropped: AtomicU64::new(0) }
    }

    /// Ask the node at `addr`: its answer, or [`LinkError::Down`] at once while it is down.
    pub async fn call(&self, addr: SocketAddr, request: &PeerRequest) -> Result<PeerReply, LinkError> {
        let caller = self.peer(addr).caller()?;
        caller.call(request).await
    }

    /// Ask the node at `addr`, and wait for the answer at most `deadline` (an answer known to
    /// take longer than a call's usual wait): as [`Peers::call`] otherwise.
    pub async fn call_within(
        &self,
        addr: SocketAddr,
        request: &PeerRequest,
        deadline: Duration,
    ) -> Result<PeerReply, LinkError> {
        let caller = self.peer(addr).caller()?;
        caller.call_within(request, deadline).await
    }

    /// Tell the node at `addr`, without waiting: queued in order behind the notices before it,
    /// or dropped and counted when the peer is down or its queue is full.
    pub fn notify(&self, addr: SocketAddr, request: &PeerRequest) -> Result<(), LinkError> {
        let sent = self.peer(addr).caller().and_then(|caller| caller.notify(request));
        if sent.is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        sent
    }

    /// How many notices were dropped so far: to peers that were down, or whose queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Whether the node at `addr` is connected (or being connected the first time).
    pub fn is_up(&self, addr: SocketAddr) -> bool {
        lock(&self.peers).get(&addr).is_some_and(|peer| peer.caller().is_ok())
    }

    /// The peer at `addr`, connected the first time it is asked for.
    fn peer(&self, addr: SocketAddr) -> Arc<Peer> {
        let mut peers = lock(&self.peers);
        if let Some(peer) = peers.get(&addr) {
            return peer.clone();
        }
        let (end, _pushes) = ClientEnd::<PeerReply, NoPush>::new(BOUNDS);
        let peer = Arc::new(Peer { state: Mutex::new(State::Live(end.caller())), forgotten: AtomicBool::new(false) });
        peers.insert(addr, peer.clone());
        tokio::spawn(drive(peer.clone(), addr, self.key.clone(), end));
        peer
    }
}

impl Drop for Peers {
    fn drop(&mut self) {
        for peer in lock(&self.peers).values() {
            peer.forgotten.store(true, Ordering::Release);
            if let State::Live(caller) = &*lock(&peer.state) {
                caller.close();
            }
        }
    }
}

impl Peer {
    fn caller(&self) -> Result<Caller<PeerRequest, PeerReply>, LinkError> {
        match &*lock(&self.state) {
            State::Live(caller) => Ok(caller.clone()),
            State::Down => Err(LinkError::Down),
        }
    }
}

/// Keep one peer's link up: connect the first end (which callers already queue into), and
/// after every loss wait, then connect a fresh one, live only once it is up.
async fn drive(peer: Arc<Peer>, addr: SocketAddr, key: FleetKey, first: ClientEnd<PeerReply, NoPush>) {
    let mut next = Some(first);
    let mut backoff = Backoff::new(RECONNECT_MIN, RECONNECT_MAX);
    loop {
        let (end, live) = match next.take() {
            Some(end) => (end, true),
            None => (ClientEnd::new(BOUNDS).0, false),
        };
        let caller = end.caller::<PeerRequest>();
        if end.connect(addr, &key).await.is_ok() {
            if !live && !integra_kernel::fault!("cluster.reconnected_peer_stays_down") {
                *lock(&peer.state) = State::Live(caller.clone());
            }
            backoff.reset();
            caller.closed().await;
        }
        *lock(&peer.state) = State::Down;
        if peer.forgotten.load(Ordering::Acquire) {
            return;
        }
        tokio::time::sleep(backoff.wait()).await;
    }
}
