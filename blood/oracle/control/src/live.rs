//! One side of a conversation between a control plane and a node, or the hand that wrote a database the other
//! reads: the other is a test of `control/interop_tests.blood`, which does the same.
use crate::script::{PASSWORD, config, node_info};
use crate::{Failure, ensure};
use integra_cluster::control_link::{self, ControlCaller, ControlSession};
use integra_cluster::*;
use integra_control::Control;
use integra_kernel::{Epoch, Origin, Profile, Record};
use integra_protocol::{Auth, Refusal};
use integra_toy::Toy;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc::{Receiver, channel};

const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn colour(n: u8) -> Profile {
    let mut profile = Profile([0; 16]);
    profile.0[0] = n;
    profile
}

fn count(n: u64) -> Record { Record(n.to_le_bytes().to_vec()) }

/// The control plane over control links, as `integra-server` serves it.
struct Plane { control: Control<Toy>, nodes: Mutex<HashMap<u64, NodeId>> }

impl Handler<ControlRequest, ControlReply, ControlPush> for Plane {
    async fn handle(&self, session: &ControlSession, request: ControlRequest) -> Option<ControlReply> {
        let from = self.nodes.lock().unwrap().get(&session.id()).copied();
        let reply = self.control.handle(from, request).await;
        if let Some(ControlReply::Registered { node, .. }) = &reply {
            self.nodes.lock().unwrap().insert(session.id(), *node);
            let (pushes, mut taken) = channel(1024);
            self.control.attach(*node, pushes);
            let session = session.clone();
            tokio::spawn(async move {
                while let Some(push) = taken.recv().await {
                    if session.push(&push).is_err() { break; }
                }
                session.close();
            });
        }
        reply
    }

    async fn closed(&self, session: &ControlSession, _: Option<LinkError>) {
        if let Some(node) = self.nodes.lock().unwrap().remove(&session.id()) { self.control.detach(node); }
    }
}

fn open(db: &str) -> Result<Control<Toy>, Failure> {
    let db = (db != "-").then(|| db.into());
    Ok(Control::<Toy>::open(config(db)).map_err(|why| why.to_string())?)
}

/// A control plane over the database at `db` (`-`: in memory): at which port, and what serves it.
pub async fn plane(key: &str, db: &str) -> Result<(u16, tokio::task::JoinHandle<()>), Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let (control, key) = (open(db)?, FleetKey::from_hex(key)?);
    let handler = Arc::new(Plane { control: control.clone(), nodes: Default::default() });
    let served = tokio::spawn(async move {
        tokio::join!(control.watch(), async { control_link::serve(listener, key, handler).await.unwrap() });
    });
    Ok((port, served))
}

/// The next push.
async fn told(pushes: &mut Receiver<ControlPush>) -> Result<ControlPush, Failure> {
    let push = tokio::time::timeout(Duration::from_secs(5), pushes.recv()).await.map_err(|_| "nothing was pushed")?;
    push.ok_or_else(|| "the link is over".into())
}

async fn join(port: u16, key: &str, region: &str, n: u16) -> Result<(ControlCaller, Receiver<ControlPush>, NodeId), Failure> {
    let at = SocketAddr::from(([127, 0, 0, 1], port));
    let (caller, pushes) = control_link::connect(at, &FleetKey::from_hex(key)?).await?;
    let register = ControlRequest::Register { node: node_info(region, n), hosting: vec![] };
    let ControlReply::Registered { node, region: its, regions } = caller.call(&register).await? else {
        return Err("not registered".into());
    };
    ensure(its == regions[usize::from(region == "us")] && regions == config(None).regions, "its region")?;
    Ok((caller, pushes, node))
}

/// Two nodes of a fleet whose control plane, just begun, is at `port`: players sign in, play, found a place and
/// talk to it.
pub async fn node(port: u16, key: &str) -> Result<(), Failure> {
    let (a, mut a_told, a_id) = join(port, key, "eu", 1).await?;
    let (b, mut b_told, b_id) = join(port, key, "us", 2).await?;
    let ControlPush::Host { spec: square } = told(&mut a_told).await? else { return Err("not told to host".into()) };
    ensure(square.name == "square" && square.kind == PartitionKind::Game, "the square")?;
    ensure(square.seed == 7 ^ integra_control::name_hash("square"), "the square's seed")?;
    let hosted = ControlRequest::Hosted { partition: "square".into(), epoch: square.epoch };
    ensure(a.call(&hosted).await? == ControlReply::Ok, "hosted")?;
    ensure(matches!(b.call(&hosted).await?, ControlReply::Error(_)), "not another's")?;

    let enter = |password: &str| ControlRequest::Authenticate {
        auth: Auth::Enter { name: "rowan".into(), password: password.into() }, address: HERE,
    };
    let ControlReply::SignedIn(signed) = a.call(&enter(PASSWORD)).await? else { return Err("not signed in".into()) };
    ensure(signed.id == 1 && signed.token.len() == 64 && !signed.admin, "who signed in")?;
    let wrong = a.call(&enter("another password")).await?;
    ensure(matches!(wrong, ControlReply::Refused { kind: Refusal::Unauthorized, .. }), "a wrong password")?;
    let token = ControlRequest::Authenticate { auth: Auth::Token(signed.token), address: HERE };
    ensure(matches!(b.call(&token).await?, ControlReply::SignedIn(s) if s.id == 1), "a token")?;
    let create = ControlRequest::CreateCharacter {
        account: "rowan".into(), name: "Rowan".into(), profile: colour(3), record: count(5),
    };
    let ControlReply::Character(rowan) = a.call(&create).await? else { return Err("no character".into()) };
    ensure(rowan.profile == colour(3) && rowan.record == count(5) && rowan.home.is_none(), "the character")?;

    let claim = ControlRequest::Claim {
        account: "rowan".into(), character: rowan.id, origin: Origin { region: 1, latitude: 0, longitude: 0 },
    };
    let ControlReply::Claimed(first) = a.call(&claim).await? else { return Err("no claim".into()) };
    let write = RecordWrite {
        identity: rowan.id, claim: first.claim, seq: 1, record: count(6), profile: Some(colour(4)),
    };
    a.notify(&ControlRequest::Records { writes: vec![write] })?;
    // Told before asked: what is asked next over the same link sees it.
    let kept = a.call(&ControlRequest::Characters { account: "rowan".into() }).await?;
    ensure(matches!(kept, ControlReply::Characters(k) if k[0].record == count(6) && k[0].profile == colour(4)), "the record")?;
    let ControlReply::Claimed(second) = b.call(&claim).await? else { return Err("no second claim".into()) };
    ensure(second.claim > first.claim && second.record == count(6), "the second claim")?;
    let kick = ControlPush::Kick { account: "rowan".into(), claim: first.claim };
    ensure(told(&mut a_told).await? == kick, "the kick")?;

    let found = ControlRequest::Found {
        request: "Leaf".into(), founder: Founder { account: "rowan".into(), identity: rowan.id, name: "Rowan".into() },
        origin: Origin { region: 2, latitude: 0, longitude: 0 },
    };
    let ControlReply::Chartered { spec, location } = a.call(&found).await? else { return Err("not chartered".into()) };
    ensure(location.node == b_id && location.region == 2 && spec.epoch > second.claim, "the charter")?;
    ensure(told(&mut b_told).await? == ControlPush::Host { spec: spec.clone() }, "who builds it")?;
    ensure(b.call(&ControlRequest::Hosted { partition: "Leaf".into(), epoch: spec.epoch }).await? == ControlReply::Ok, "founded")?;
    let report = |name: &str, epoch, homes: Vec<u64>, vacancies| PartitionReport {
        name: name.into(), epoch, homes: Some(homes), listing: Some("{\"mark\":3}".into()), vacancies: Some(vacancies),
        present: Some(1),
    };
    b.notify(&ControlRequest::Report { partitions: vec![report("Leaf", spec.epoch, vec![rowan.id], Some(5))] })?;
    ensure(b.call(&ControlRequest::SayHome { account: "rowan".into(), text: "hi".into() }).await? == ControlReply::Ok, "said")?;
    let heard = ControlPush::Heard { to: vec![("rowan".into(), second.claim)], from: "Rowan".into(), text: "hi".into() };
    ensure(told(&mut b_told).await? == heard, "heard")?;
    a.notify(&ControlRequest::Report { partitions: vec![report("square", square.epoch, vec![], None)] })?;
    ensure(a.call(&ControlRequest::Held { identities: vec![9] }).await? == ControlReply::Identity(None), "nobody held")?;
    let route = ControlRequest::Route { identity: rowan.id, kin: vec![], wanted: None, found: false, settle: false };
    let ControlReply::Routed(Routed::Seat(seat)) = a.call(&route).await? else { return Err("not routed".into()) };
    ensure(seat == location && a_id != b_id, "home")?;
    let listing = "{\"founding\":{\"founded\":1,\"max\":6,\"open\":true},\"places\":[\
        {\"listing\":{\"mark\":3},\"name\":\"square\",\"open\":false,\"vacancies\":0},\
        {\"listing\":{\"mark\":3},\"name\":\"Leaf\",\"open\":true,\"vacancies\":5}]}";
    let ControlReply::Json(listed) = a.call(&ControlRequest::Listing).await? else { return Err("no listing".into()) };
    ensure(listed == listing, &format!("the listing {listed}"))
}

/// Writes at `db` what [`read`] finds there, and beside it the token someone signed in with.
pub async fn write(db: &str) -> Result<(), Failure> {
    let control = open(db)?;
    control.seed_admin("boss", PASSWORD)?;
    let auth = Auth::Enter { name: "rowan".into(), password: PASSWORD.into() };
    let Some(ControlReply::SignedIn(signed)) = control.handle(None, ControlRequest::Authenticate { auth, address: HERE }).await
    else { return Err("not signed in".into()) };
    std::fs::write(format!("{db}.token"), &signed.token)?;
    for name in ["Rowan", "Kaede"] {
        let create = ControlRequest::CreateCharacter {
            account: "rowan".into(), name: name.into(), profile: colour(3), record: Record::NONE,
        };
        control.handle(None, create).await;
    }
    control.handle(None, ControlRequest::DeleteCharacter { account: "rowan".into(), character: 2 }).await;
    let register = ControlRequest::Register { node: node_info("us", 1), hosting: vec![] };
    let Some(ControlReply::Registered { node, .. }) = control.handle(None, register).await else {
        return Err("not registered".into());
    };
    let origin = Origin { region: 2, latitude: 0, longitude: 0 };
    let found = ControlRequest::Found {
        request: "Leaf".into(), founder: Founder { account: "rowan".into(), identity: 1, name: "Rowan".into() }, origin,
    };
    let Some(ControlReply::Chartered { spec, .. }) = control.handle(Some(node), found).await else {
        return Err("not chartered".into());
    };
    control.handle(Some(node), ControlRequest::Hosted { partition: "Leaf".into(), epoch: spec.epoch }).await;
    let claim = ControlRequest::Claim { account: "rowan".into(), character: 1, origin };
    let Some(ControlReply::Claimed(claimed)) = control.handle(Some(node), claim).await else { return Err("no claim".into()) };
    let write = RecordWrite { identity: 1, claim: claimed.claim, seq: 4, record: count(9), profile: Some(colour(5)) };
    control.handle(Some(node), ControlRequest::Records { writes: vec![write] }).await;
    Ok(())
}

/// Opens the database at `db`, which the other side wrote as [`write`] does, and finds it all there.
pub async fn read(db: &str) -> Result<(), Failure> {
    let control = open(db)?;
    ensure(control.count() == 2 && control.admins() == ["boss"], "the accounts")?;
    let sign = |auth| ControlRequest::Authenticate { auth, address: HERE };
    let token = std::fs::read_to_string(format!("{db}.token"))?;
    for auth in [Auth::Token(token), Auth::SignIn { name: "ROWAN".into(), password: PASSWORD.into() }] {
        let Some(ControlReply::SignedIn(signed)) = control.handle(None, sign(auth)).await else {
            return Err("rowan is not signed in".into());
        };
        let [rowan] = &signed.characters[..] else { return Err("not one character".into()) };
        ensure(signed.id == 2 && rowan.id == 1 && rowan.name == "Rowan", "who it is")?;
        ensure(rowan.record == count(9) && rowan.profile == colour(5) && rowan.played > 0, "what it earned")?;
    }
    let create = ControlRequest::CreateCharacter {
        account: "rowan".into(), name: "Kaede".into(), profile: colour(3), record: Record::NONE,
    };
    let made = control.handle(None, create).await;
    ensure(matches!(made, Some(ControlReply::Character(c)) if c.id == 3), "ids are never given again")?;
    // Older than what it keeps.
    let late = RecordWrite { identity: 1, claim: Epoch(3), seq: 3, record: count(1), profile: None };
    control.handle(None, ControlRequest::Records { writes: vec![late] }).await;
    let Some(ControlReply::Characters(kept)) = control.handle(None, ControlRequest::Characters { account: "rowan".into() }).await
    else { return Err("no characters".into()) };
    ensure(kept.iter().any(|k| k.record == count(9)), "the newest record")?;
    let register = ControlRequest::Register { node: node_info("us", 1), hosting: vec![] };
    let Some(ControlReply::Registered { node, .. }) = control.handle(None, register).await else {
        return Err("not registered".into());
    };
    let (sender, mut pushes) = channel(16);
    control.attach(node, sender);
    for (name, region) in [("Leaf", 2), ("square", 1)] {
        let ControlPush::Host { spec } = told(&mut pushes).await? else { return Err("not told to host".into()) };
        ensure(spec.name == name && spec.epoch > Epoch(3), "what it hosts")?;
        let Some(ControlReply::Located(Some(at))) = control.handle(None, ControlRequest::Locate { partition: name.into() }).await
        else { return Err("not located".into()) };
        ensure(at.epoch == spec.epoch && region > 0, "where it is")?;
    }
    let found = ControlRequest::Found {
        request: "Leaf".into(), founder: Founder { account: "boss".into(), identity: 9, name: "Boss".into() },
        origin: Origin { region: 2, latitude: 0, longitude: 0 },
    };
    let Some(ControlReply::Chartered { spec, .. }) = control.handle(Some(node), found).await else {
        return Err("not chartered".into());
    };
    ensure(spec.name == "Leaf-2", "a name is never used again")
}
