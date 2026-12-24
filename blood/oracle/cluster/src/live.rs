//! One end of a conversation over a link, whose other end is a test of `cluster/interop_tests.blood`: the same
//! script whoever plays which part.
use crate::{Failure, ensure};
use integra_cluster::*;
use integra_kernel::{Epoch, Record};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::net::TcpListener;

/// Answers as the script says.
#[derive(Default)]
struct Scripted { heard: AtomicU64 }

fn region() -> Region { Region { id: 3, name: "eu".into(), latitude: -5012, longitude: 901 } }

impl Handler<ControlRequest, ControlReply, ControlPush> for Scripted {
    async fn handle(&self, session: &Session<ControlPush>, request: ControlRequest) -> Option<ControlReply> {
        match request {
            ControlRequest::Register { node, hosting } => {
                session.push(&ControlPush::Forget { identity: 7 }).unwrap();
                session.push(&ControlPush::Kick { account: node.url, claim: hosting[0].1 }).unwrap();
                Some(ControlReply::Registered { node: NodeId(hosting.len() as u64), region: region(), regions: vec![] })
            }
            ControlRequest::Records { writes } => {
                let bytes: usize = writes.iter().map(|w| w.record.0.len()).sum();
                self.heard.fetch_add(bytes as u64, Ordering::SeqCst);
                None
            }
            ControlRequest::Fleet => Some(ControlReply::Json(self.heard.load(Ordering::SeqCst).to_string())),
            ControlRequest::Locate { partition } => Some(ControlReply::Json("x".repeat(partition.parse().unwrap()))),
            _ => None,
        }
    }
    async fn closed(&self, _: &Session<ControlPush>, why: Option<LinkError>) {
        if let Some(why) = why { eprintln!("oracle-cluster: {why:?}"); }
    }
}

impl Handler<PeerRequest, PeerReply, peers::NoPush> for Scripted {
    async fn handle(&self, _: &peers::PeerSession, request: PeerRequest) -> Option<PeerReply> {
        match request {
            PeerRequest::Mail { body, .. } => {
                self.heard.fetch_add(body.len() as u64, Ordering::SeqCst);
                Some(PeerReply::NotAdmitted(body.len().to_string()))
            }
            PeerRequest::Bot { arrival, .. } => {
                Some(PeerReply::Admitted { ticket: format!("{arrival} {}", self.heard.load(Ordering::SeqCst)) })
            }
            _ => None,
        }
    }
    async fn closed(&self, _: &peers::PeerSession, why: Option<LinkError>) {
        if let Some(why) = why { eprintln!("oracle-cluster: {why:?}"); }
    }
}

/// Serves links of a `kind` under `key`: at which port.
pub async fn server(kind: &str, key: &str) -> Result<u16, Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let key = FleetKey::from_hex(key)?;
    let handler = Arc::new(Scripted::default());
    if kind == "control" {
        tokio::spawn(control_link::serve(listener, key, handler));
    } else {
        tokio::spawn(peers::serve(listener, key, handler));
    }
    Ok(port)
}

fn write(bytes: usize) -> RecordWrite {
    RecordWrite { identity: 1, claim: Epoch(2), seq: 3, record: Record(vec![9; bytes]), profile: None }
}

/// Speaks its part with the control link's server at `port`.
pub async fn control_client(port: u16, key: &str) -> Result<(), Failure> {
    let (caller, mut pushes) = control_link::connect(SocketAddr::from(([127, 0, 0, 1], port)), &FleetKey::from_hex(key)?).await?;
    let build = Build { game: "village".into(), schema: 1, protocol: 2, commit: None };
    let node = NodeInfo {
        region: "eu".into(), url: "wss://a".into(), peer: SocketAddr::from(([10, 1, 2, 3], 99)), build, capacity: 5,
    };
    let hosting = vec![("a".to_string(), Epoch(5)), ("b".to_string(), Epoch(6))];
    let reply = caller.call(&ControlRequest::Register { node, hosting }).await?;
    ensure(reply == ControlReply::Registered { node: NodeId(2), region: region(), regions: vec![] }, "registered")?;
    ensure(pushes.recv().await == Some(ControlPush::Forget { identity: 7 }), "the first push")?;
    let kick = ControlPush::Kick { account: "wss://a".into(), claim: Epoch(5) };
    ensure(pushes.recv().await == Some(kick), "the second push")?;
    let beat = caller.call(&ControlRequest::Heartbeat { load: Load::default() }).await;
    ensure(matches!(beat, Err(LinkError::Unanswered)), "unanswered")?;
    for _ in 0..20 { caller.notify(&ControlRequest::Records { writes: vec![write(1_000); 100] })?; }
    ensure(caller.call(&ControlRequest::Fleet).await? == ControlReply::Json("2000000".into()), "what it was told")?;
    for length in [5_000_000usize, 0, 1, 65_519, 65_520] {
        let reply = caller.call(&ControlRequest::Locate { partition: length.to_string() }).await?;
        ensure(reply == ControlReply::Json("x".repeat(length)), "a long answer")?;
    }
    let calls: Vec<_> = (0..64usize).map(|i| {
        let caller = caller.clone();
        tokio::spawn(async move { (i, caller.call(&ControlRequest::Locate { partition: i.to_string() }).await) })
    }).collect();
    for call in calls {
        let (i, reply) = call.await?;
        ensure(reply? == ControlReply::Json("x".repeat(i)), "each call its own answer")?;
    }
    caller.close();
    Ok(())
}

/// Speaks its part with the node at `port`.
pub async fn peer_client(port: u16, key: &str) -> Result<(), Failure> {
    let peers = Peers::new(FleetKey::from_hex(key)?);
    let at = SocketAddr::from(([127, 0, 0, 1], port));
    let mail = |bytes: usize| PeerRequest::Mail { from: "a".into(), to: "b".into(), body: vec![5; bytes] };
    // The first is dropped while the link is made; the next finds it up.
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !peers.is_up(at) && tokio::time::Instant::now() < until {
        let _ = peers.call(at, &PeerRequest::Unwatch { from: at, watch: 1 }).await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    ensure(peers.call(at, &mail(3_000_000)).await? == PeerReply::NotAdmitted("3000000".into()), "a large mail")?;
    for _ in 0..10 { peers.notify(at, &mail(1_000))?; }
    let bot = PeerRequest::Bot { to: "b".into(), arrival: 4 };
    ensure(peers.call(at, &bot).await? == PeerReply::Admitted { ticket: "4 3010000".into() }, "all of it, in order")
}

/// Is refused at `port`, `key` being another's.
pub async fn stranger(port: u16, key: &str) -> Result<(), Failure> {
    let refused = control_link::connect(SocketAddr::from(([127, 0, 0, 1], port)), &FleetKey::from_hex(key)?).await;
    ensure(matches!(refused, Err(LinkError::Rejected)), "a stranger is refused")
}
