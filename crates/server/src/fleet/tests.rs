//! What the dispatcher carries from the simulation to other nodes, between a control plane and a
//! node the test plays.

use super::*;
use integra_cluster::control_link::{self, ControlSession};
use integra_cluster::peers::{self, NoPush, PeerSession};
use integra_cluster::{FleetKey, Handler};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A control plane that has every partition on the node at `peer`, and is slow to say so only the
/// first time it is asked.
struct Locator {
    peer: std::net::SocketAddr,
    asked: AtomicUsize,
}

impl Handler<ControlRequest, ControlReply, ControlPush> for Locator {
    async fn handle(&self, _session: &ControlSession, request: ControlRequest) -> Option<ControlReply> {
        let ControlRequest::Locate { partition } = request else { panic!("asked {request:?}") };
        if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let (node, epoch) = (NodeId(2), Epoch(1));
        let location = Location { partition, node, epoch, url: "ws://there/ws".into(), peer: self.peer, region: 1 };
        Some(ControlReply::Located(Some(location)))
    }
}

/// A node that keeps the mail it gets.
struct Mailbox(mpsc::UnboundedSender<Vec<u8>>);

impl Handler<PeerRequest, PeerReply, NoPush> for Mailbox {
    async fn handle(&self, _session: &PeerSession, request: PeerRequest) -> Option<PeerReply> {
        let PeerRequest::Mail { body, .. } = request else { panic!("asked {request:?}") };
        self.0.send(body).expect("the test reads it");
        None
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_for_a_place_being_located_arrives_in_the_order_it_was_sent() {
    let key = FleetKey::generate();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let peer = listener.local_addr().expect("its address");
    let (mailbox, mut arrived) = mpsc::unbounded_channel();
    tokio::spawn(peers::serve(listener, key.clone(), Arc::new(Mailbox(mailbox))));
    let locator = Arc::new(Locator { peer, asked: AtomicUsize::new(0) });
    let (caller, _pushes) = control_link::pair(locator.clone());
    let started = start(Peers::new(key), std::net::SocketAddr::from(([127, 0, 0, 1], 0)));
    started.caller.send_replace(Some(caller));
    tokio::spawn(dispatch(started.fleet.clone(), started.requests));
    let send = |n: u8| {
        let mail = ToFleet::Mail { from: "here".into(), to: "there".into(), body: vec![n] };
        assert!(started.port.to.try_send(mail).is_ok());
    };

    // Two while nobody knows where it goes, one a while later but before that is said, one after.
    send(1);
    send(2);
    tokio::time::sleep(Duration::from_millis(200)).await;
    send(3);
    let mut order = Vec::new();
    for n in 1..=4 {
        if n == 4 {
            send(4);
        }
        let mail = tokio::time::timeout(Duration::from_secs(10), arrived.recv()).await.expect("it arrives");
        order.extend(mail.expect("the node runs"));
    }
    assert_eq!(order, [1, 2, 3, 4]);
    assert_eq!(locator.asked.load(Ordering::SeqCst), 1, "asked once where that is");
}
