//! The link a node keeps to the control plane ([`crate::control`] is what goes over it): a
//! [`Caller`] for the node, a [`Handler`] of [`ControlRequest`]s for the control plane, pushes
//! from the control plane to the node. Bounded by [`BOUNDS`]; a lone server runs both ends in
//! its own process over [`pair`].

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::control::{ControlPush, ControlReply, ControlRequest};
use crate::key::FleetKey;
use crate::link::{self, Bounds, Caller, Handler, LinkError, Session};

/// The bounds of a control link: a frame may be as large as a batch of record writes or the
/// fleet's whole listing, and a node may have a few such queued while the control plane is slow
/// to read.
pub const BOUNDS: Bounds = Bounds { max_frame: 16 << 20, max_queued: 64 << 20 };

/// A node's end of its control link.
pub type ControlCaller = Caller<ControlRequest, ControlReply>;

/// A node, as the control plane sees it.
pub type ControlSession = Session<ControlPush>;

/// Connect a node to the control plane at `addr`.
pub async fn connect(addr: SocketAddr, key: &FleetKey) -> Result<(ControlCaller, mpsc::Receiver<ControlPush>), LinkError> {
    link::connect(addr, key, BOUNDS).await
}

/// Serve the control plane to every node that connects (and holds the key).
pub async fn serve<H>(listener: TcpListener, key: FleetKey, handler: Arc<H>) -> io::Result<()>
where
    H: Handler<ControlRequest, ControlReply, ControlPush>,
{
    link::serve(listener, key, handler, BOUNDS).await
}

/// A node and the control plane in one process ([`link::pair`]).
pub fn pair<H>(handler: Arc<H>) -> (ControlCaller, mpsc::Receiver<ControlPush>)
where
    H: Handler<ControlRequest, ControlReply, ControlPush>,
{
    link::pair(handler, BOUNDS)
}
