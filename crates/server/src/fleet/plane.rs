//! The control plane (`integra_control::Control`) served over control links: in a standalone
//! server's own process (`control_link::pair`), or by a control server to every node of the fleet
//! (`control_link::serve`).
//!
//! Each link is a node once it has registered: its requests are tagged with its [`NodeId`], and
//! the control plane's pushes to it go down the link from then on. When the control plane loses
//! the node (it stopped beating), it drops the node's push channel, and the link is closed: the
//! node connects and registers again. A link that closes detaches its node, whose pushes wait.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use integra_cluster::control_link::ControlSession;
use integra_cluster::{ControlPush, ControlReply, ControlRequest, Handler, LinkError, NodeId};
use integra_control::Control;
use integra_kernel::Hosting;
use tokio::sync::mpsc;

/// Pushes waiting for a node's link to take them.
const PUSHES: usize = 1024;

/// The control plane, as a handler of control links.
pub(crate) struct ControlService<G> {
    pub control: Control<G>,
    /// Each link's node, once registered, by the link's session id.
    nodes: Mutex<HashMap<u64, NodeId>>,
}

impl<G: Hosting> ControlService<G> {
    pub fn new(control: Control<G>) -> Arc<Self> {
        Arc::new(ControlService { control, nodes: Mutex::new(HashMap::new()) })
    }
}

impl<G: Hosting> Handler<ControlRequest, ControlReply, ControlPush> for ControlService<G> {
    async fn handle(&self, session: &ControlSession, request: ControlRequest) -> Option<ControlReply> {
        let from = self.nodes.lock().unwrap().get(&session.id()).copied();
        let registering = matches!(request, ControlRequest::Register { .. });
        let reply = self.control.handle(from, request).await;
        if registering && let Some(ControlReply::Registered { node, .. }) = &reply {
            self.nodes.lock().unwrap().insert(session.id(), *node);
            let (pushes, mut taken) = mpsc::channel(PUSHES);
            self.control.attach(*node, pushes);
            let session = session.clone();
            tokio::spawn(async move {
                while let Some(push) = taken.recv().await {
                    if session.push(&push).is_err() {
                        break;
                    }
                }
                // The control plane let the node go (or the link went): it registers again.
                session.close();
            });
        }
        reply
    }

    async fn closed(&self, session: &ControlSession, _error: Option<LinkError>) {
        if let Some(node) = self.nodes.lock().unwrap().remove(&session.id()) {
            self.control.detach(node);
        }
    }
}
