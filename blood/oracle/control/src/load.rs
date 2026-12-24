//! What the control plane costs, for comparison with `../load/main.blood`: the same people, places and questions.
use crate::Failure;
use crate::script::{config, node_info};
use integra_cluster::*;
use integra_control::Control;
use integra_kernel::{Epoch, Origin, Profile, Record};
use integra_toy::Toy;
use std::time::Instant;
use tokio::sync::mpsc::channel;

fn say(name: &str, began: Instant, times: u32) {
    println!("{name}  {:.0} ns", began.elapsed().as_nanos() as f64 / times as f64);
}

/// Makes a database at `path` with 20 000 accounts of a character each, written straight into it.
pub fn fill(path: &str) -> Result<(), Failure> {
    drop(Control::<Toy>::open(config(Some(path.into()))).map_err(|e| e.to_string())?);
    let mut db = rusqlite::Connection::open(path)?;
    let tx = db.transaction()?;
    for i in 1..=20_000i64 {
        let name = format!("player{i}");
        tx.execute("INSERT INTO accounts VALUES (?1, ?2, ?2, 'x', 0, 0, 0, 0)", (i, &name))?;
        let mut profile = vec![0u8; 16];
        profile[0] = 1;
        tx.execute(
            "INSERT INTO characters VALUES (?1, ?1, ?2, ?2, 0, 0, ?3, x'', 0, 0, 0)",
            rusqlite::params![i, &name, profile],
        )?;
    }
    tx.execute("UPDATE meta SET value = 20001 WHERE key IN ('next_account', 'next_character')", ())?;
    Ok(tx.commit()?)
}

pub async fn run(path: &str) -> Result<(), Failure> {
    let began = Instant::now();
    let control = Control::<Toy>::open(config(Some(path.into()))).map_err(|e| e.to_string())?;
    say("open 20000 accounts", began, 1);
    let register = ControlRequest::Register { node: node_info("eu", 1), hosting: vec![] };
    let Some(ControlReply::Registered { node, .. }) = control.handle(None, register).await else { return Err("no".into()) };
    let (sender, mut pushes) = channel(1024);
    control.attach(node, sender);
    let Some(ControlPush::Host { spec }) = pushes.recv().await else { return Err("no square".into()) };
    let report = |homes: Vec<u64>| ControlRequest::Report {
        partitions: vec![PartitionReport {
            name: "square".into(), epoch: spec.epoch, homes: Some(homes), listing: None, vacancies: Some(Some(5)),
            present: Some(9),
        }],
    };
    let began = Instant::now();
    for i in 0..200 { control.handle(Some(node), report((1..=5_000 + i).collect())).await; }
    say("report 5000 homes", began, 200);
    let began = Instant::now();
    for i in 0..50_000u64 {
        let route = ControlRequest::Route {
            identity: 1 + i % 5_000, kin: vec![], wanted: None, found: false, settle: false,
        };
        std::hint::black_box(control.handle(Some(node), route).await);
    }
    say("route home", began, 50_000);
    let began = Instant::now();
    for i in 1..=500u64 {
        let claim = ControlRequest::Claim {
            account: format!("player{i}"), character: i, origin: Origin { region: 1, latitude: 0, longitude: 0 },
        };
        control.handle(Some(node), claim).await;
    }
    say("claim (one commit)", began, 500);
    let began = Instant::now();
    for seq in 1..=100u64 {
        let writes = (1..=100u64)
            .map(|i| RecordWrite { identity: i, claim: Epoch(1 << 40), seq, record: Record(seq.to_le_bytes().to_vec()), profile: Some(Profile([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])) })
            .collect();
        control.handle(Some(node), ControlRequest::Records { writes }).await;
    }
    say("100 records", began, 100);
    let auth = integra_protocol::Auth::Enter { name: "someone".into(), password: crate::script::PASSWORD.into() };
    let address = std::net::IpAddr::from([127, 0, 0, 1]);
    control.handle(None, ControlRequest::Authenticate { auth: auth.clone(), address }).await;
    let began = Instant::now();
    for _ in 0..20 { control.handle(None, ControlRequest::Authenticate { auth: auth.clone(), address }).await; }
    say("sign in by password", began, 20);
    Ok(())
}
