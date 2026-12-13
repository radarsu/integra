//! What this node does for the other nodes (`integra_cluster::peers`): mail and bots go to the
//! simulation as they come, in order; an admission waits for the simulation's answer (which waits
//! while the partition is being built or founded here), at most [`ADMIT_WAIT`]; a watch waits for
//! the simulation to start the screening, at most [`WATCH_START`]; what another node's screening
//! relays for a watcher here goes straight into the watcher's session ([`super::relay`]).

use std::sync::Arc;
use std::time::Duration;

use integra_cluster::peers::{NoPush, PeerSession};
use integra_cluster::{Handler, PeerReply, PeerRequest};
use tokio::sync::oneshot;

use super::{Fleet, FromFleet};

/// How long an admission waits for the simulation (and the partition being built or founded).
pub const ADMIT_WAIT: Duration = Duration::from_secs(60);
/// How long a watch waits for the simulation to start its screening.
pub const WATCH_START: Duration = Duration::from_secs(10);

/// The other nodes' way into this one.
pub(crate) struct PeerService {
    pub fleet: Arc<Fleet>,
}

impl Handler<PeerRequest, PeerReply, NoPush> for PeerService {
    async fn handle(&self, _session: &PeerSession, request: PeerRequest) -> Option<PeerReply> {
        match request {
            PeerRequest::Watch { from, watch, key, side } => {
                let (reply, answer) = oneshot::channel();
                self.fleet.to_sim(FromFleet::Watch { from, watch, key, side, reply });
                Some(match tokio::time::timeout(WATCH_START, answer).await {
                    Ok(Ok(reply)) => reply,
                    Ok(Err(_)) => PeerReply::NotWatching("the server is stopping".into()),
                    Err(_) => PeerReply::NotWatching("the screening did not start in time".into()),
                })
            }
            PeerRequest::Screen { from, watch, ask } => {
                self.fleet.to_sim(FromFleet::Screen { from, watch, ask });
                None
            }
            PeerRequest::Unwatch { from, watch } => {
                self.fleet.to_sim(FromFleet::Unwatch { from, watch });
                None
            }
            PeerRequest::Screened { watch, items } => {
                if let Some((session, why)) = self.fleet.sinks.screened(watch, items) {
                    self.fleet.to_sim(FromFleet::ScreenOver { session, watch, why });
                }
                Some(PeerReply::Ok)
            }
            PeerRequest::Mail { from, to, body } => {
                self.fleet.to_sim(FromFleet::Mail { from, to, body });
                None
            }
            PeerRequest::Bot { to, arrival } => {
                self.fleet.to_sim(FromFleet::Bot { to, arrival });
                None
            }
            PeerRequest::Admit { to, traveller } => {
                let (reply, answer) = oneshot::channel();
                self.fleet.to_sim(FromFleet::Admit { to, traveller, reply });
                Some(match tokio::time::timeout(ADMIT_WAIT, answer).await {
                    Ok(Ok(reply)) => reply,
                    Ok(Err(_)) => PeerReply::NotAdmitted("the server is stopping".into()),
                    Err(_) => PeerReply::NotAdmitted("the place was not ready in time".into()),
                })
            }
        }
    }
}
