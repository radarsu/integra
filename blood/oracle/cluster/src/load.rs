//! What the Rust links carry, for comparison with `cluster/link_bench.blood` and `cluster/links_bench.blood`: the
//! same traffic, over loopback with the cipher.
use crate::Failure;
use integra_cluster::*;
use integra_kernel::{Epoch, Record};
use integra_protocol::{decode, encode};
use std::sync::Arc;
use std::time::Instant;
use tokio::net::TcpListener;

struct Echo;
impl Handler<PeerRequest, PeerReply, peers::NoPush> for Echo {
    async fn handle(&self, _: &peers::PeerSession, request: PeerRequest) -> Option<PeerReply> {
        match request {
            PeerRequest::Bot { arrival, .. } => Some(PeerReply::NotAdmitted(arrival.to_string())),
            _ => None,
        }
    }
}

pub async fn run() -> Result<(), Failure> {
    let writes: Vec<RecordWrite> = (0..64)
        .map(|i| RecordWrite { identity: i, claim: Epoch(i), seq: i, record: Record(vec![7; 200]), profile: None })
        .collect();
    let request = ControlRequest::Records { writes };
    let began = Instant::now();
    for _ in 0..20_000 { std::hint::black_box(encode(std::hint::black_box(&request))); }
    println!("encode 64 records    {:>8.0} ns", began.elapsed().as_nanos() as f64 / 20_000.0);
    let bytes = encode(&request);
    let began = Instant::now();
    for _ in 0..20_000 { std::hint::black_box(decode::<ControlRequest>(std::hint::black_box(&bytes)).unwrap()); }
    println!("decode 64 records    {:>8.0} ns", began.elapsed().as_nanos() as f64 / 20_000.0);

    let key = FleetKey::generate();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let at = listener.local_addr()?;
    tokio::spawn(peers::serve(listener, key.clone(), Arc::new(Echo)));
    let (caller, _pushes) = link::connect::<PeerRequest, PeerReply, peers::NoPush>(at, &key, peers::BOUNDS).await?;
    let ask = PeerRequest::Bot { to: "a".into(), arrival: 1 };
    for _ in 0..2_000 { caller.call(&ask).await?; }
    let began = Instant::now();
    for _ in 0..20_000 { caller.call(&ask).await?; }
    println!("a round trip         {:>8.0} ns", began.elapsed().as_nanos() as f64 / 20_000.0);
    // A tick's mail to a peer: 400 of 1000 bytes, then one answered call.
    let mail = PeerRequest::Mail { from: "a".into(), to: "b".into(), body: vec![5; 1_000] };
    let began = Instant::now();
    for _ in 0..500 {
        for _ in 0..400 { caller.notify(&mail)?; }
        caller.call(&ask).await?;
    }
    println!("mail                 {:>8.0} MB/s", 500.0 * 400.0 * 1_000.0 / began.elapsed().as_secs_f64() / 1e6);
    Ok(())
}
