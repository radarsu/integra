//! The control plane against the toy game (`integra_toy`): routing, founding, characters, claims
//! and records, leases, persistence and resets.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use integra_cluster::{Kept, Location, PartitionKind, PartitionReport, RecordWrite, Routed};
use integra_kernel::Game as _;
use integra_protocol::Unsaid;
use integra_toy::{LEVEL, SQUARE, Toy};
use serde_json::json;
use tokio::sync::mpsc::{self, Receiver};

use super::*;

type Game = Toy;

const ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const PASSWORD: &str = "a good password";
const EU: u16 = 1;
const US: u16 = 2;

/// A directory under the system's temporary one, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("integra-control-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn build() -> Build {
    Build { game: Game::NAME.into(), schema: 0x5c4e, protocol: 1, commit: None }
}

fn config(db: Option<PathBuf>) -> ControlConfig {
    ControlConfig {
        db,
        build: build(),
        regions: vec![
            Region { id: EU, name: "eu".into(), latitude: 5000, longitude: 1000 },
            Region { id: US, name: "us".into(), latitude: 4000, longitude: -7500 },
        ],
        home: "eu".into(),
        seed: 7,
        level: None,
        max_characters: 2,
        max_founded: 3,
        seed_admin: None,
        lease: Duration::from_secs(60),
        grace: Duration::from_secs(30),
        follow: Duration::from_secs(60),
        adopt: Duration::ZERO,
    }
}

fn open(config: ControlConfig) -> Control<Game> {
    Control::open(config).expect("the control plane opens")
}

fn info(region: &str, n: u16) -> NodeInfo {
    NodeInfo {
        region: region.into(),
        url: format!("wss://node-{n}/ws"),
        peer: SocketAddr::new(ADDRESS, 9000 + n),
        build: build(),
        capacity: 100,
    }
}

fn origin(region: u16) -> Origin {
    Origin { region, latitude: 0, longitude: 0 }
}

async fn ask(control: &Control<Game>, from: Option<NodeId>, request: ControlRequest) -> ControlReply {
    control.handle(from, request).await.expect("answered")
}

async fn tell(control: &Control<Game>, from: NodeId, request: ControlRequest) {
    assert_eq!(control.handle(Some(from), request).await, None, "a notice");
}

/// Register a node and attach its pushes.
async fn join(
    control: &Control<Game>,
    info: NodeInfo,
    hosting: Vec<(String, Epoch)>,
) -> (NodeId, Receiver<ControlPush>) {
    let ControlReply::Registered { node, .. } =
        ask(control, None, ControlRequest::Register { node: info, hosting }).await
    else {
        panic!("not registered");
    };
    let (sender, receiver) = mpsc::channel(64);
    control.attach(node, sender);
    (node, receiver)
}

fn pushed(receiver: &mut Receiver<ControlPush>) -> Vec<ControlPush> {
    let mut pushes = Vec::new();
    while let Ok(push) = receiver.try_recv() {
        pushes.push(push);
    }
    pushes
}

/// The partitions a node was told to host, with their epochs.
fn hosts(pushes: &[ControlPush]) -> Vec<(String, Epoch)> {
    pushes
        .iter()
        .filter_map(|p| match p {
            ControlPush::Host { spec } => Some((spec.name.clone(), spec.epoch)),
            _ => None,
        })
        .collect()
}

async fn locate(control: &Control<Game>, partition: &str) -> Option<Location> {
    match ask(control, None, ControlRequest::Locate { partition: partition.into() }).await {
        ControlReply::Located(location) => location,
        other => panic!("not located: {other:?}"),
    }
}

async fn enter(control: &Control<Game>, name: &str) -> SignedIn {
    let auth = Auth::Enter { name: name.into(), password: PASSWORD.into() };
    match ask(control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await {
        ControlReply::SignedIn(signed_in) => signed_in,
        other => panic!("not signed in: {other:?}"),
    }
}

async fn make(control: &Control<Game>, account: &str, name: &str) -> Result<Kept, String> {
    let request = ControlRequest::CreateCharacter {
        account: account.into(),
        name: name.into(),
        profile: Game::example_profile(),
        record: Record::NONE,
    };
    match ask(control, None, request).await {
        ControlReply::Character(kept) => Ok(kept),
        ControlReply::Error(why) => Err(why),
        other => panic!("{other:?}"),
    }
}

async fn characters(control: &Control<Game>, account: &str) -> Vec<Kept> {
    match ask(control, None, ControlRequest::Characters { account: account.into() }).await {
        ControlReply::Characters(kept) => kept,
        other => panic!("{other:?}"),
    }
}

async fn route(control: &Control<Game>, identity: u64, kin: &[u64], wanted: Option<&str>, found: bool) -> Routed {
    routed(control, identity, kin, wanted, found, false).await
}

/// [`route`], `settle` saying whether the control plane seats it where it sees fit.
async fn routed(
    control: &Control<Game>,
    identity: u64,
    kin: &[u64],
    wanted: Option<&str>,
    found: bool,
    settle: bool,
) -> Routed {
    let wanted = wanted.map(String::from);
    let request = ControlRequest::Route { identity, kin: kin.to_vec(), wanted, found, settle };
    match ask(control, None, request).await {
        ControlReply::Routed(routed) => routed,
        other => panic!("{other:?}"),
    }
}

fn seat(routed: &Routed) -> &str {
    match routed {
        Routed::Seat(location) => &location.partition,
        other => panic!("not seated: {other:?}"),
    }
}

/// Report every partition `pushes` gave `node` (the game's own: the square) as a node does once it
/// hosts them: calling nobody home and taking no newcomer. Until each place has reported, whom it
/// calls home is not known, and nobody is routed as a newcomer.
async fn wake(control: &Control<Game>, node: NodeId, pushes: &mut Receiver<ControlPush>) {
    let partitions = hosts(&pushed(pushes)).iter().map(|(name, epoch)| report(name, *epoch, &[], None, json!(null))).collect();
    tell(control, node, ControlRequest::Report { partitions }).await;
}

fn report(name: &str, epoch: Epoch, homes: &[u64], vacancies: Option<u32>, listing: Value) -> PartitionReport {
    PartitionReport {
        name: name.into(),
        epoch,
        homes: Some(homes.to_vec()),
        listing: Some(listing.to_string()),
        vacancies: Some(vacancies),
        present: Some(0),
    }
}

fn founder(account: &str, identity: u64, name: &str) -> Founder {
    Founder { account: account.into(), identity, name: name.into() }
}

/// Found a place from `node`, built and hosted there: its partition and lease.
async fn found(control: &Control<Game>, node: NodeId, request: String, by: Founder) -> Result<(String, Epoch), String> {
    let reply = ask(control, Some(node), ControlRequest::Found { request, founder: by, origin: origin(EU) }).await;
    let spec = match reply {
        ControlReply::Chartered { spec, .. } => spec,
        ControlReply::PlaceNeeded(why) => return Err(why),
        other => panic!("{other:?}"),
    };
    let hosted = ControlRequest::Hosted { partition: spec.name.clone(), epoch: spec.epoch };
    assert_eq!(ask(control, Some(node), hosted).await, ControlReply::Ok);
    Ok((spec.name, spec.epoch))
}

fn listing(reply: ControlReply) -> Value {
    match reply {
        ControlReply::Json(text) => serde_json::from_str(&text).expect("JSON"),
        other => panic!("{other:?}"),
    }
}

// ---- the fleet ----

#[tokio::test]
async fn a_node_of_another_build_or_an_unknown_region_is_refused() {
    let control = open(config(None));
    let other = NodeInfo { build: Build { schema: 1, ..build() }, ..info("eu", 1) };
    let reply = ask(&control, None, ControlRequest::Register { node: other, hosting: Vec::new() }).await;
    assert!(matches!(&reply, ControlReply::Error(why) if why.contains("this fleet runs")), "{reply:?}");
    let lost = ask(&control, None, ControlRequest::Register { node: info("mars", 1), hosting: Vec::new() }).await;
    assert!(matches!(&lost, ControlReply::Error(why) if why.contains("no region `mars`")), "{lost:?}");
    let (node, _) = join(&control, info("eu", 1), Vec::new()).await;
    let again = ask(&control, Some(node), ControlRequest::Register { node: info("eu", 2), hosting: Vec::new() }).await;
    assert!(matches!(again, ControlReply::Error(_)), "a node registers once per link");
}

#[tokio::test]
async fn the_games_partitions_wait_for_a_node_of_their_region_then_take_any() {
    let control = open(config(None));
    let (us, mut us_pushes) = join(&control, info("us", 1), Vec::new()).await;
    assert!(hosts(&pushed(&mut us_pushes)).is_empty(), "the square lives in the home region");
    assert_eq!(locate(&control, SQUARE).await, None);

    // Past the grace, any node will do.
    control.shared.lock().dir.nodes.get_mut(&us).unwrap().beat = Instant::now() + Duration::from_secs(40);
    control.shared.sweep(Instant::now() + Duration::from_secs(31));
    let given = hosts(&pushed(&mut us_pushes));
    assert_eq!(given.len(), 1);
    assert_eq!(given[0].0, SQUARE);
    assert!(given[0].1 > Epoch(0));
    assert_eq!(locate(&control, SQUARE).await.unwrap().node, us);

    // A node of its region takes the next ones at once.
    let control = open(config(None));
    let (eu, mut eu_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let pushes = pushed(&mut eu_pushes);
    let ControlPush::Host { spec } = &pushes[0] else { panic!("{pushes:?}") };
    assert_eq!((spec.name.as_str(), &spec.kind, spec.level.as_str()), (SQUARE, &PartitionKind::Game, SQUARE));
    assert_eq!(locate(&control, SQUARE).await.unwrap().node, eu);
}

#[tokio::test]
async fn pushes_wait_for_the_link_to_attach() {
    let control = open(config(None));
    let ControlReply::Registered { node, region, regions } =
        ask(&control, None, ControlRequest::Register { node: info("eu", 1), hosting: Vec::new() }).await
    else {
        panic!("not registered")
    };
    assert_eq!((region.id, regions.len()), (EU, 2));
    let (sender, mut receiver) = mpsc::channel(64);
    control.attach(node, sender);
    assert_eq!(hosts(&pushed(&mut receiver)).len(), 1, "the square's Host, queued before the link attached");
}

#[tokio::test]
async fn pushes_a_full_link_has_no_room_for_follow_in_their_order_ahead_of_later_ones() {
    let control = open(config(None));
    let register = ControlRequest::Register { node: info("us", 1), hosting: Vec::new() };
    let ControlReply::Registered { node, .. } = ask(&control, None, register).await else { panic!() };
    let forget = |identities: std::ops::RangeInclusive<u64>| -> Vec<ControlPush> {
        identities.map(|identity| ControlPush::Forget { identity }).collect()
    };
    let push = |identity| control.shared.lock().dir.push(node, ControlPush::Forget { identity });
    let (sender, mut receiver) = mpsc::channel(2);
    control.attach(node, sender);
    (1..=4).for_each(push);
    assert_eq!(pushed(&mut receiver), forget(1..=2), "the link has room for two");

    // It has room again before those that wait went down it: the next one waits behind them.
    push(5);
    let mut told = Vec::new();
    while told.len() < 3 {
        told.push(tokio::time::timeout(Duration::from_secs(5), receiver.recv()).await.expect("pushed").expect("open"));
    }
    assert_eq!(told, forget(3..=5));

    // Those still waiting when the link goes wait for the next one.
    (6..=9).for_each(push);
    control.detach(node);
    drop(receiver);
    push(10);
    let (sender, mut receiver) = mpsc::channel(64);
    control.attach(node, sender);
    push(11);
    assert_eq!(pushed(&mut receiver), forget(8..=11));
}

#[tokio::test]
async fn a_lost_nodes_partitions_go_to_another_under_a_higher_epoch() {
    let control = open(config(None));
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (b, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let first = hosts(&pushed(&mut a_pushes));
    assert_eq!(first[0].0, SQUARE);
    assert!(hosts(&pushed(&mut b_pushes)).is_empty());

    // B beats, A falls silent past its lease.
    let later = Instant::now() + Duration::from_secs(61);
    control.shared.lock().dir.nodes.get_mut(&b).unwrap().beat = later;
    control.shared.sweep(later);
    let second = hosts(&pushed(&mut b_pushes));
    assert_eq!(second.len(), 1);
    assert!(second[0].1 > first[0].1, "a new lease, newer than the lost node's");
    let location = locate(&control, SQUARE).await.unwrap();
    assert_eq!((location.node, location.epoch), (b, second[0].1));
    assert!(a_pushes.recv().await.is_none(), "the lost node's push channel is dropped");
    let fleet = listing(ask(&control, None, ControlRequest::Fleet).await);
    assert_eq!(fleet["nodes"].as_array().unwrap().len(), 1);
    let _ = a;
}

#[tokio::test]
async fn a_node_that_stops_hands_its_partitions_to_another_at_once_and_is_given_nothing_more() {
    let control = open(config(None));
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let first = hosts(&pushed(&mut a_pushes));
    assert_eq!(first[0].0, SQUARE);
    let hosted = ControlRequest::Hosted { partition: SQUARE.into(), epoch: first[0].1 };
    assert_eq!(ask(&control, Some(a), hosted).await, ControlReply::Ok);
    let (b, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    assert!(hosts(&pushed(&mut b_pushes)).is_empty());

    // A stops: its last saves written, it gives the square back, well within its lease.
    tell(&control, a, ControlRequest::Unhosted { partition: SQUARE.into(), epoch: first[0].1 }).await;
    let second = hosts(&pushed(&mut b_pushes));
    assert_eq!(second.len(), 1, "the square goes to b at once");
    assert!(second[0].1 > first[0].1, "under a newer lease");
    assert_eq!(locate(&control, SQUARE).await.map(|l| l.node), Some(b));
    assert!(hosts(&pushed(&mut a_pushes)).is_empty(), "never back to the node stopping");

    // B stops too: a, still registered, is leaving, so the square waits for a node.
    tell(&control, b, ControlRequest::Unhosted { partition: SQUARE.into(), epoch: second[0].1 }).await;
    assert!(hosts(&pushed(&mut a_pushes)).is_empty());
    assert!(hosts(&pushed(&mut b_pushes)).is_empty());
    assert_eq!(locate(&control, SQUARE).await, None);
    // Nor is an instance placed on a node that is leaving, even one asking for itself.
    let place = ControlRequest::Place {
        partition: "battle-1".into(),
        level: LEVEL.into(),
        seed: 3,
        keep: false,
        origin: origin(EU),
    };
    assert_eq!(ask(&control, Some(a), place).await, ControlReply::Located(None));
    // A node that starts again registers anew, and is given the square.
    let (c, mut c_pushes) = join(&control, info("eu", 3), Vec::new()).await;
    let third = hosts(&pushed(&mut c_pushes));
    assert_eq!(third.len(), 1);
    assert!(third[0].1 > second[0].1);
    assert_eq!(locate(&control, SQUARE).await.map(|l| l.node), Some(c));
}

/// The partitions `pushes` tell a node to let go with nowhere to send its players.
fn unhosts(pushes: &[ControlPush]) -> Vec<String> {
    pushes
        .iter()
        .filter_map(|p| match p {
            ControlPush::Unhost { partition, to: None } => Some(partition.clone()),
            _ => None,
        })
        .collect()
}

/// Node `node` reports the square under `epoch` calling `homes` home, with `present` players in it.
async fn report_square(control: &Control<Game>, node: NodeId, epoch: Epoch, homes: &[u64], present: u32) {
    let mut square = report(SQUARE, epoch, homes, Some(10), json!(null));
    square.present = Some(present);
    tell(control, node, ControlRequest::Report { partitions: vec![square] }).await;
}

#[tokio::test]
async fn a_place_follows_its_people_once_nobody_is_in_it_and_loses_no_holder_s_write() {
    // A drift counts at once; the sweep is the test's to run.
    let control = open(ControlConfig { follow: Duration::ZERO, ..config(None) });
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (b, mut b_pushes) = join(&control, info("us", 2), Vec::new()).await;
    let first = hosts(&pushed(&mut a_pushes));
    assert_eq!(first[0].0, SQUARE, "the game's own place is in the home region, eu");
    let epoch = first[0].1;
    assert_eq!(ask(&control, Some(a), ControlRequest::Hosted { partition: SQUARE.into(), epoch }).await, ControlReply::Ok);
    assert!(hosts(&pushed(&mut b_pushes)).is_empty());

    // Rowan lives in the square and plays from the US.
    enter(&control, "rowan").await;
    let rowan = make(&control, "rowan", "Rowan").await.unwrap();
    report_square(&control, a, epoch, &[rowan.id], 1).await;
    let claim = ControlRequest::Claim { account: "rowan".into(), character: rowan.id, origin: origin(US) };
    assert!(matches!(ask(&control, Some(a), claim).await, ControlReply::Claimed(_)));
    report_square(&control, a, epoch, &[rowan.id], 1).await;

    // Not while Rowan is in it.
    control.sweep().await;
    assert!(unhosts(&pushed(&mut a_pushes)).is_empty(), "a place is never moved with someone in it");
    assert_eq!(locate(&control, SQUARE).await.map(|l| l.node), Some(a));

    // Rowan leaves: the square follows, once a has let it go.
    report_square(&control, a, epoch, &[rowan.id], 0).await;
    control.sweep().await;
    assert_eq!(unhosts(&pushed(&mut a_pushes)), vec![SQUARE.to_string()], "a is told to let it go");
    assert!(hosts(&pushed(&mut b_pushes)).is_empty(), "not given to b before a has let it go");
    assert_eq!(locate(&control, SQUARE).await, None, "nowhere while it moves");
    assert!(
        matches!(route(&control, rowan.id, &[], None, false).await, Routed::Refused { kind: Refusal::Full, .. }),
        "whoever arrives meanwhile is asked to come back in a moment"
    );
    tell(&control, a, ControlRequest::Unhosted { partition: SQUARE.into(), epoch }).await;
    let second = hosts(&pushed(&mut b_pushes));
    assert_eq!(second.len(), 1, "now b, in the US, is given it");
    assert!(second[0].1 > epoch, "under a newer epoch: nothing a writes under the old one is read");
    let fleet: serde_json::Value = match ask(&control, None, ControlRequest::Fleet).await {
        ControlReply::Json(text) => serde_json::from_str(&text).unwrap(),
        other => panic!("{other:?}"),
    };
    let square = fleet["partitions"].as_array().unwrap().iter().find(|p| p["name"] == SQUARE).unwrap();
    assert_eq!(square["region"], US, "its region is the new one for good");
    assert!(square["moving"].is_null());
    assert_eq!(locate(&control, SQUARE).await.map(|l| l.node), Some(b));
    assert!(!matches!(ask(&control, Some(b), ControlRequest::Hosted { partition: SQUARE.into(), epoch: second[0].1 }).await, ControlReply::Error(_)));
    assert!(hosts(&pushed(&mut a_pushes)).is_empty(), "a, still here and not leaving, is given nothing");

    // Its people now play from the EU again: it would follow them back, at a calm moment.
    report_square(&control, b, second[0].1, &[rowan.id], 0).await;
    let claim = ControlRequest::Claim { account: "rowan".into(), character: rowan.id, origin: origin(EU) };
    assert!(matches!(ask(&control, Some(b), claim).await, ControlReply::Claimed(_)));
    control.sweep().await;
    assert_eq!(unhosts(&pushed(&mut b_pushes)), vec![SQUARE.to_string()]);
    // Lost before it let go: the square is in the EU all the same, and a hosts it.
    control.detach(b);
    lose(&mut control.shared.lock(), b, Instant::now());
    control.sweep().await;
    let third = hosts(&pushed(&mut a_pushes));
    assert_eq!(third.len(), 1);
    assert!(third[0].1 > second[0].1);
}

#[tokio::test]
async fn a_node_back_with_a_place_it_was_letting_go_is_told_again_and_not_taken_for_one_that_stops() {
    let control = open(config(None));
    let (_, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let square = hosts(&pushed(&mut a_pushes)).remove(0);
    let to_us = ControlRequest::Move { partition: SQUARE.into(), region: "us".into() };
    assert_eq!(ask(&control, None, to_us.clone()).await, ControlReply::Ok);
    assert_eq!(unhosts(&pushed(&mut a_pushes)), [SQUARE]);

    // Its link breaks and comes back before it let the square go: told again, as it may not have
    // heard.
    let (a, mut a_pushes) = join(&control, info("eu", 1), vec![square.clone()]).await;
    assert_eq!(pushed(&mut a_pushes), [ControlPush::Unhost { partition: SQUARE.into(), to: None }]);
    assert_eq!(locate(&control, SQUARE).await, None, "nowhere while it moves");
    assert!(matches!(ask(&control, None, to_us).await, ControlReply::Error(why) if why.contains("moving already")));
    let (b, mut b_pushes) = join(&control, info("us", 2), Vec::new()).await;
    assert!(pushed(&mut b_pushes).is_empty(), "not before a let it go");

    tell(&control, a, ControlRequest::Unhosted { partition: SQUARE.into(), epoch: square.1 }).await;
    assert_eq!(hosts(&pushed(&mut b_pushes)).len(), 1);
    assert_eq!(locate(&control, SQUARE).await.map(|l| l.node), Some(b));
    let fleet = listing(ask(&control, None, ControlRequest::Fleet).await);
    assert_eq!(fleet["nodes"][0]["leaving"], json!(false), "a goes on: {fleet}");
    let square = fleet["partitions"].as_array().unwrap().iter().find(|p| p["name"] == SQUARE).unwrap();
    assert_eq!((&square["region"], &square["moving"]), (&json!(US), &json!(null)), "there for good");
}

#[tokio::test]
async fn an_operator_moves_a_place_and_only_a_place() {
    let control = open(config(None));
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (b, mut b_pushes) = join(&control, info("us", 2), Vec::new()).await;
    let (name, epoch) = hosts(&pushed(&mut a_pushes)).remove(0);
    assert_eq!(ask(&control, Some(a), ControlRequest::Hosted { partition: name.clone(), epoch }).await, ControlReply::Ok);

    let no_region = ControlRequest::Move { partition: SQUARE.into(), region: "mars".into() };
    assert!(matches!(ask(&control, None, no_region).await, ControlReply::Error(_)));
    let no_place = ControlRequest::Move { partition: "nowhere".into(), region: "us".into() };
    assert!(matches!(ask(&control, None, no_place).await, ControlReply::Error(_)));
    let same = ControlRequest::Move { partition: SQUARE.into(), region: "eu".into() };
    assert_eq!(ask(&control, None, same).await, ControlReply::Ok, "where it is already: nothing to do");
    assert!(unhosts(&pushed(&mut a_pushes)).is_empty());

    // An instance is no place.
    let place = ControlRequest::Place {
        partition: "battle-1".into(),
        level: LEVEL.into(),
        seed: 3,
        keep: false,
        origin: origin(EU),
    };
    assert!(matches!(ask(&control, Some(a), place).await, ControlReply::Located(Some(_))));
    let instance = ControlRequest::Move { partition: "battle-1".into(), region: "us".into() };
    assert!(matches!(ask(&control, None, instance).await, ControlReply::Error(_)));

    // The square goes to the US at the operator's word: a lets it go, then b is given it.
    let to_us = ControlRequest::Move { partition: SQUARE.into(), region: "us".into() };
    assert_eq!(ask(&control, None, to_us.clone()).await, ControlReply::Ok);
    assert_eq!(unhosts(&pushed(&mut a_pushes)), vec![SQUARE.to_string()]);
    assert!(matches!(ask(&control, None, to_us).await, ControlReply::Error(_)), "not twice at once");
    assert!(hosts(&pushed(&mut b_pushes)).is_empty());
    tell(&control, a, ControlRequest::Unhosted { partition: SQUARE.into(), epoch }).await;
    let on_b = hosts(&pushed(&mut b_pushes));
    assert_eq!(on_b.len(), 1);
    assert!(on_b[0].1 > epoch);
    assert_eq!(locate(&control, SQUARE).await.map(|l| l.node), Some(b));
}

#[tokio::test]
async fn a_node_registering_again_keeps_its_current_leases_and_lets_stale_ones_go() {
    let control = open(config(None));
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let square = hosts(&pushed(&mut a_pushes))[0].clone();
    assert_eq!(
        ask(&control, Some(a), ControlRequest::Hosted { partition: square.0.clone(), epoch: square.1 }).await,
        ControlReply::Ok
    );

    // Its link broke and came back: it lists what it kept running.
    let hosting = vec![square.clone(), ("gone-9".to_string(), Epoch(1))];
    let (again, mut again_pushes) = join(&control, info("eu", 1), hosting).await;
    assert_ne!(again, a, "a new number");
    let pushes = pushed(&mut again_pushes);
    assert!(hosts(&pushes).is_empty(), "its current lease is kept, not given anew: {pushes:?}");
    assert_eq!(pushes, [ControlPush::Unhost { partition: "gone-9".into(), to: None }]);
    let location = locate(&control, SQUARE).await.unwrap();
    assert_eq!((location.node, location.epoch), (again, square.1));
    assert_eq!(listing(ask(&control, None, ControlRequest::Fleet).await)["nodes"].as_array().unwrap().len(), 1);

    // Lost, its square given to another node, it comes back with an old lease: let go, and told
    // where it went.
    let (b, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let later = Instant::now() + Duration::from_secs(61);
    control.shared.lock().dir.nodes.get_mut(&b).unwrap().beat = later;
    control.shared.sweep(later);
    let moved = hosts(&pushed(&mut b_pushes))[0].clone();
    let (_, mut back_pushes) = join(&control, info("eu", 1), vec![square.clone()]).await;
    let to = locate(&control, SQUARE).await;
    assert_eq!(to.as_ref().map(|l| (l.node, l.epoch)), Some((b, moved.1)));
    assert_eq!(pushed(&mut back_pushes), [ControlPush::Unhost { partition: SQUARE.into(), to }]);
}

// ---- placement ----

#[tokio::test]
async fn places_waiting_at_once_are_spread_over_the_nodes_there_are() {
    let control = open(config(None));
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    wake(&control, a, &mut a_pushes).await;
    for (identity, name) in [(1, "Leaf"), (2, "Mist"), (3, "Pine")] {
        found(&control, a, name.into(), founder(name, identity, name)).await.unwrap();
    }
    let (b, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let (c, mut c_pushes) = join(&control, info("eu", 3), Vec::new()).await;

    // A falls silent past its lease, and the square and the three places wait for a node. While
    // that cannot be saved, no node is given any.
    let later = Instant::now() + Duration::from_secs(61);
    for node in [b, c] {
        control.shared.lock().dir.nodes.get_mut(&node).unwrap().beat = later;
    }
    let read_only = |on: bool| control.shared.lock().db.pragma_update(None, "query_only", on).unwrap();
    read_only(true);
    control.shared.sweep(later);
    assert_eq!((pushed(&mut b_pushes), pushed(&mut c_pushes)), (vec![], vec![]));
    assert_eq!(locate(&control, SQUARE).await, None);
    read_only(false);
    control.shared.sweep(later);
    assert_eq!((hosts(&pushed(&mut b_pushes)).len(), hosts(&pushed(&mut c_pushes)).len()), (2, 2));
}

#[tokio::test]
async fn an_instance_goes_to_the_asker_in_its_region_else_to_a_node_there() {
    let control = open(config(None));
    let (eu, _) = join(&control, info("eu", 1), Vec::new()).await;
    let (us, mut us_pushes) = join(&control, info("us", 2), Vec::new()).await;
    let place = |name: &str, region: u16| ControlRequest::Place {
        partition: name.into(),
        level: LEVEL.into(),
        seed: 3,
        keep: false,
        origin: origin(region),
    };
    let ControlReply::Located(Some(here)) = ask(&control, Some(eu), place("battle-1", EU)).await else { panic!() };
    assert_eq!(here.node, eu, "the asker hosts it itself");
    assert!(pushed(&mut us_pushes).is_empty());

    let ControlReply::Located(Some(there)) = ask(&control, Some(eu), place("battle-2", US)).await else { panic!() };
    assert_eq!((there.node, there.region), (us, US), "players from the US play it there");
    let pushes = pushed(&mut us_pushes);
    let ControlPush::Host { spec } = &pushes[0] else { panic!("{pushes:?}") };
    assert_eq!(
        (spec.name.as_str(), &spec.kind, spec.epoch),
        ("battle-2", &PartitionKind::Instance { keep: false }, there.epoch)
    );
    assert!(there.epoch > here.epoch);

    let ControlReply::Located(Some(same)) = ask(&control, Some(eu), place("battle-2", EU)).await else { panic!() };
    assert_eq!(same, there, "where it is hosted already");
    tell(&control, us, ControlRequest::Unhosted { partition: "battle-2".into(), epoch: there.epoch }).await;
    assert_eq!(locate(&control, "battle-2").await, None);
}

// ---- routing ----

#[tokio::test]
async fn an_accounts_characters_never_share_a_home() {
    let control = open(config(None));
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    wake(&control, node, &mut pushes).await;
    // Two founded places: Leaf, where character 100 lives, and Mist, where 200 does.
    let (leaf, leaf_epoch) = found(&control, node, "Leaf".into(), founder("a", 100, "A")).await.unwrap();
    let (mist, mist_epoch) = found(&control, node, "Mist".into(), founder("b", 200, "B")).await.unwrap();
    let reports = vec![
        report(&leaf, leaf_epoch, &[100], Some(5), json!({ "name": "Leaf" })),
        report(&mist, mist_epoch, &[200], Some(5), json!({ "name": "Mist" })),
    ];
    tell(&control, node, ControlRequest::Report { partitions: reports }).await;

    // 101 is 100's account's other character: not taken into Leaf, but into Mist.
    match route(&control, 101, &[100], Some(&leaf), false).await {
        Routed::PlaceNeeded(why) => assert!(why.contains("another of your characters"), "{why}"),
        other => panic!("taken into its kin's home: {other:?}"),
    }
    assert_eq!(seat(&route(&control, 101, &[100], Some(&mist), false).await), mist);
    // Someone else's character is taken into Leaf; 100 still comes home there, whoever its kin.
    assert_eq!(seat(&route(&control, 102, &[300], Some(&leaf), false).await), leaf);
    assert_eq!(seat(&route(&control, 100, &[200], Some(&mist), false).await), leaf);
}

#[tokio::test]
async fn a_resident_whose_home_waits_for_a_node_is_asked_back_not_taken_in_elsewhere() {
    let control = open(config(None));
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    wake(&control, node, &mut pushes).await;
    let (leaf, epoch) = found(&control, node, "Leaf".into(), founder("a", 100, "A")).await.unwrap();
    tell(&control, node, ControlRequest::Report { partitions: vec![report(&leaf, epoch, &[100], Some(5), json!({}))] })
        .await;
    let (mist, mist_epoch) = found(&control, node, "Mist".into(), founder("b", 200, "B")).await.unwrap();
    tell(
        &control,
        node,
        ControlRequest::Report { partitions: vec![report(&mist, mist_epoch, &[200], Some(5), json!({}))] },
    )
    .await;

    // The only node falls silent past its lease: Leaf waits for another.
    control.shared.sweep(Instant::now() + Duration::from_secs(61));
    assert_eq!(locate(&control, &leaf).await, None);
    assert_eq!(
        route(&control, 100, &[], Some(&mist), false).await,
        Routed::Refused { kind: Refusal::Full, reason: format!("`{leaf}` is waking up: try again in a moment") },
        "not seated in Mist, which would make it a second home"
    );
}

#[tokio::test]
async fn a_held_match_comes_first_then_home_then_a_choice_or_a_founding() {
    let control = open(config(None));
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    wake(&control, node, &mut pushes).await;
    let (leaf, epoch) = found(&control, node, "Leaf".into(), founder("a", 100, "A")).await.unwrap();
    tell(&control, node, ControlRequest::Report { partitions: vec![report(&leaf, epoch, &[100], Some(1), json!({}))] })
        .await;
    let place = ControlRequest::Place {
        partition: "battle-1".into(),
        level: LEVEL.into(),
        seed: 1,
        keep: false,
        origin: origin(EU),
    };
    let ControlReply::Located(Some(battle)) = ask(&control, Some(node), place).await else { panic!() };
    tell(
        &control,
        node,
        ControlRequest::Report { partitions: vec![report("battle-1", battle.epoch, &[100], None, json!(null))] },
    )
    .await;

    assert_eq!(seat(&route(&control, 100, &[], None, false).await), "battle-1", "back into the match it is held in");
    assert_eq!(
        ask(&control, None, ControlRequest::Held { identities: vec![7, 100] }).await,
        ControlReply::Identity(Some(100))
    );
    tell(
        &control,
        node,
        ControlRequest::Report { partitions: vec![report("battle-1", battle.epoch, &[], None, json!(null))] },
    )
    .await;
    assert_eq!(seat(&route(&control, 100, &[], None, false).await), leaf, "then home");
    assert_eq!(ask(&control, None, ControlRequest::Held { identities: vec![100] }).await, ControlReply::Identity(None));

    // A newcomer: nowhere until it chooses, founds, or picks a place with room (once Leaf
    // reported again: 100 coming home counted against its vacancy till then).
    let refresh =
        PartitionReport { name: leaf.clone(), epoch, homes: None, listing: None, vacancies: None, present: None };
    tell(&control, node, ControlRequest::Report { partitions: vec![refresh.clone()] }).await;
    assert_eq!(route(&control, 5, &[], None, false).await, Routed::PlaceNeeded(String::new()));
    assert_eq!(route(&control, 5, &[], None, true).await, Routed::Found);
    assert_eq!(
        route(&control, 5, &[], Some("nowhere"), false).await,
        Routed::PlaceNeeded("there is no place called `nowhere`".into())
    );
    assert_eq!(
        route(&control, 5, &[], Some("battle-1"), false).await,
        Routed::PlaceNeeded("there is no place called `battle-1`".into()),
        "an instance is no place to choose"
    );
    assert_eq!(seat(&route(&control, 5, &[], Some(&leaf), false).await), leaf);
    // The newcomer routed counts against Leaf's one vacancy until it next reports.
    assert_eq!(
        route(&control, 6, &[], Some(&leaf), false).await,
        Routed::PlaceNeeded(format!("`{leaf}` has no room now"))
    );
    tell(&control, node, ControlRequest::Report { partitions: vec![refresh] }).await;
    assert_eq!(seat(&route(&control, 6, &[], Some(&leaf), false).await), leaf);
}

#[tokio::test]
async fn where_players_found_no_places_a_newcomer_goes_where_there_is_most_room() {
    let control = open(ControlConfig { level: Some(LEVEL.into()), ..config(None) });
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (name, epoch) = hosts(&pushed(&mut pushes))[0].clone();
    assert_eq!(name, LEVEL);
    assert_eq!(
        route(&control, 1, &[], None, true).await,
        Routed::Refused { kind: Refusal::Full, reason: "the world is waking up: try again in a moment".into() },
        "not reported yet: whom it calls home is not known"
    );
    tell(&control, node, ControlRequest::Report { partitions: vec![report(&name, epoch, &[], Some(1), json!({}))] })
        .await;
    assert_eq!(seat(&route(&control, 1, &[], Some("elsewhere"), true).await), name);
    assert!(
        matches!(route(&control, 2, &[], None, false).await, Routed::Refused { kind: Refusal::Full, .. }),
        "its one vacancy is taken"
    );
    let found = ask(
        &control,
        Some(node),
        ControlRequest::Found { request: "Leaf".into(), founder: founder("a", 1, "A"), origin: origin(EU) },
    )
    .await;
    assert!(matches!(found, ControlReply::PlaceNeeded(_)));
    let listed = listing(ask(&control, None, ControlRequest::Listing).await);
    assert_eq!(listed["founding"], json!({ "open": false, "founded": 0, "max": 3 }));
}

// ---- founding ----

#[tokio::test]
async fn founding_is_refused_past_the_limit_twice_at_once_or_over_a_name_taken() {
    let control = open(ControlConfig { max_founded: 2, ..config(None) });
    let (eu, _) = join(&control, info("eu", 1), Vec::new()).await;
    let (us, mut us_pushes) = join(&control, info("us", 2), Vec::new()).await;
    let ask_found = |request: String, by: Founder, region: u16| ControlRequest::Found {
        request,
        founder: by,
        origin: origin(region),
    };

    // Rowan, playing from the US, founds Leaf there; the US node is told to host it.
    let reply = ask(&control, Some(eu), ask_found("Leaf".into(), founder("rowan", 1, "Rowan"), US)).await;
    let ControlReply::Chartered { spec, location } = reply else { panic!("{reply:?}") };
    assert_eq!((location.node, location.region), (us, US));
    let PartitionKind::Founded { founding: Some(founding) } = &spec.kind else { panic!("{:?}", spec.kind) };
    assert_eq!(founding.founder.name, "Rowan");
    assert_eq!(hosts(&pushed(&mut us_pushes)), [(spec.name.clone(), spec.epoch)]);

    // While it is founded: not twice by one account, not a name the charter shows taken.
    let again = ask(&control, Some(eu), ask_found("Pine".into(), founder("ROWAN", 2, "Other"), EU)).await;
    assert_eq!(again, ControlReply::PlaceNeeded(format!("you are founding `{}` already", spec.name)));
    let same = ask(&control, Some(eu), ask_found("leaf".into(), founder("kaede", 3, "Kaede"), EU)).await;
    assert!(matches!(&same, ControlReply::PlaceNeeded(why) if why.contains("called leaf already")), "{same:?}");
    let listed = listing(ask(&control, None, ControlRequest::Listing).await);
    assert_eq!(listed["places"].as_array().unwrap().len(), 1, "a place being founded is not listed yet: {listed}");
    assert_eq!(listed["founding"], json!({ "open": true, "founded": 0, "max": 2 }));

    assert_eq!(
        ask(&control, Some(us), ControlRequest::Hosted { partition: spec.name.clone(), epoch: spec.epoch }).await,
        ControlReply::Ok
    );
    let (mist, _) = found(&control, eu, "Mist".into(), founder("kaede", 3, "Kaede")).await.unwrap();
    assert_ne!(mist, spec.name);
    let full = ask(&control, Some(eu), ask_found("Pine".into(), founder("other", 4, "Other"), EU)).await;
    assert_eq!(
        full,
        ControlReply::PlaceNeeded("no more places can be founded here (this server keeps at most 2)".into())
    );
    let listed = listing(ask(&control, None, ControlRequest::Listing).await);
    let names: Vec<&str> = listed["places"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, [SQUARE, spec.name.as_str(), mist.as_str()], "in hosting order");
    assert_eq!(listed["founding"], json!({ "open": false, "founded": 2, "max": 2 }));
    let place = &listed["places"][1];
    assert_eq!((place["open"].clone(), place["vacancies"].clone()), (json!(false), json!(0)), "not reported yet");
}

#[tokio::test]
async fn a_founding_lost_with_its_node_keeps_its_name_used() {
    let control = open(config(None));
    let (_, _) = join(&control, info("eu", 1), Vec::new()).await;
    let (us, _) = join(&control, info("us", 2), Vec::new()).await;
    let request =
        ControlRequest::Found { request: "Leaf".into(), founder: founder("rowan", 1, "Rowan"), origin: origin(US) };
    let ControlReply::Chartered { spec, .. } = ask(&control, Some(us), request).await else { panic!() };
    // The US node is lost before it says it hosts Leaf.
    let later = Instant::now() + Duration::from_secs(61);
    let others: Vec<NodeId> = control.shared.lock().dir.nodes.keys().copied().filter(|&n| n != us).collect();
    for node in others {
        control.shared.lock().dir.nodes.get_mut(&node).unwrap().beat = later;
    }
    control.shared.sweep(later);
    assert_eq!(locate(&control, &spec.name).await, None);
    let eu = control.shared.lock().dir.nodes.keys().next().copied().unwrap();
    let (again, _) = found(&control, eu, "Leaf".into(), founder("rowan", 1, "Rowan")).await.unwrap();
    assert_ne!(again, spec.name, "never founded over a name used");
}

// ---- accounts and characters ----

#[tokio::test]
async fn an_account_keeps_several_characters_each_its_own_identity_and_name() {
    let control = open(config(None));
    let rowan = enter(&control, "rowan").await;
    assert!(rowan.characters.is_empty(), "a new account has no character yet");
    let first = make(&control, "rowan", "Rowan").await.unwrap();
    let second = make(&control, "rowan", "Kaede").await.unwrap();
    assert_ne!(first.id, second.id, "each character is an identity of its own");
    assert!(make(&control, "rowan", "Third").await.unwrap_err().contains("at most 2"));

    enter(&control, "other").await;
    let taken = make(&control, "other", "kaede").await.unwrap_err();
    assert!(taken.contains("exists already"), "names are unique among characters, whatever the case: {taken}");
    assert!(make(&control, "other", "x").await.is_err(), "names follow the rules");
    let other = make(&control, "other", "Other").await.unwrap();
    assert!(other.id > second.id, "ids are given out in order across accounts");

    let (node, _) = join(&control, info("eu", 1), Vec::new()).await;
    let ControlReply::Claimed(_) =
        ask(&control, Some(node), ControlRequest::Claim { account: "rowan".into(), character: first.id, origin: Origin::UNKNOWN }).await
    else {
        panic!()
    };
    let listed = characters(&control, "rowan").await;
    assert_eq!(listed[0].id, first.id, "the one played last comes first");
    assert!(listed[0].played > 0);
}

#[tokio::test]
async fn signing_in_by_password_and_token_and_guessing_is_throttled() {
    let control = open(config(None));
    let signed = enter(&control, "rowan").await;
    let token =
        ask(&control, None, ControlRequest::Authenticate { auth: Auth::Token(signed.token.0), address: ADDRESS })
            .await;
    assert!(matches!(&token, ControlReply::SignedIn(s) if s.name == "rowan" && s.id == signed.id), "{token:?}");
    let bad =
        ask(&control, None, ControlRequest::Authenticate { auth: Auth::Token("nope".into()), address: ADDRESS }).await;
    assert!(matches!(bad, ControlReply::Refused { kind: Refusal::Unauthorized, .. }));
    let taken = ask(
        &control,
        None,
        ControlRequest::Authenticate {
            auth: Auth::Register { name: "ROWAN".into(), password: PASSWORD.into() },
            address: ADDRESS,
        },
    )
    .await;
    assert!(
        matches!(&taken, ControlReply::Refused { kind: Refusal::BadName, reason } if reason.contains("taken")),
        "{taken:?}"
    );

    let wrong = || ControlRequest::Authenticate {
        auth: Auth::SignIn { name: "rowan".into(), password: "not the password".into() },
        address: ADDRESS,
    };
    for _ in 0..accounts::NAME_FAILURES {
        let reply = ask(&control, None, wrong()).await;
        assert!(
            matches!(&reply, ControlReply::Refused { reason, .. } if reason == "wrong name or password"),
            "{reply:?}"
        );
    }
    let right = ControlRequest::Authenticate {
        auth: Auth::SignIn { name: "rowan".into(), password: PASSWORD.into() },
        address: ADDRESS,
    };
    let throttled = ask(&control, None, right).await;
    assert!(
        matches!(&throttled, ControlReply::Refused { reason, .. } if reason.contains("too many wrong passwords")),
        "{throttled:?}"
    );
}

fn sign_in(name: &str, password: &str, address: IpAddr) -> ControlRequest {
    ControlRequest::Authenticate { auth: Auth::SignIn { name: name.into(), password: password.into() }, address }
}

/// Why `reply` lets nobody in.
fn refused(reply: &ControlReply) -> &str {
    match reply {
        ControlReply::Refused { reason, .. } => reason,
        other => panic!("not refused: {other:?}"),
    }
}

/// What each of `requests` is answered, asked all at once: every password waits to be hashed until
/// `meanwhile` is done.
async fn at_once(
    control: &Control<Game>,
    requests: Vec<ControlRequest>,
    meanwhile: impl AsyncFnOnce(),
) -> Vec<ControlReply> {
    let turns = &control.shared.turns;
    let held = turns.acquire_many(turns.available_permits() as u32).await.unwrap();
    let places = MOST_HASHING - requests.len();
    let mut asked = Vec::new();
    for request in requests {
        let control = control.clone();
        asked.push(tokio::spawn(async move { ask(&control, None, request).await }));
    }
    while control.shared.hashing.available_permits() > places {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    meanwhile().await;
    drop(held);
    let mut answers = Vec::new();
    for reply in asked {
        answers.push(reply.await.unwrap());
    }
    answers
}

#[tokio::test]
async fn passwords_guessed_at_once_are_told_of_no_more_than_one_after_another() {
    let control = open(config(None));
    enter(&control, "rowan").await;
    // Each from an address of its own.
    let from = |n: u8| IpAddr::V4(Ipv4Addr::new(192, 0, 2, n));
    let guesses = (0..30).map(|n| sign_in("rowan", "not the password", from(n))).collect();
    let answers = at_once(&control, guesses, async || {}).await;
    let told = answers.iter().filter(|a| refused(a) == "wrong name or password").count();
    assert_eq!(told, accounts::NAME_FAILURES);
    assert_eq!(answers.iter().filter(|a| refused(a).contains("too many wrong passwords")).count(), 30 - told);
}

#[tokio::test]
async fn accounts_made_at_once_from_one_address_are_no_more_than_one_after_another() {
    let control = open(config(None));
    let auth = |n| Auth::Register { name: format!("player{n}"), password: PASSWORD.into() };
    let requests = (0..accounts::REGISTRATIONS + 5)
        .map(|n| ControlRequest::Authenticate { auth: auth(n), address: ADDRESS })
        .collect();
    let answers = at_once(&control, requests, async || {}).await;
    let made = answers.iter().filter(|a| matches!(a, ControlReply::SignedIn(_))).count();
    assert_eq!((made, control.count()), (accounts::REGISTRATIONS, accounts::REGISTRATIONS));
}

#[tokio::test]
async fn a_password_right_for_an_account_a_reset_erased_opens_none_that_has_its_number_now() {
    let control = open(ControlConfig { seed_admin: Some("boss".into()), ..config(None) });
    assert_eq!(enter(&control, "rowan").await.id, 1);
    control.seed_admin("boss", "another good password").unwrap();
    let args = json!({ "confirm": "RESET" }).to_string();
    let answers = at_once(&control, vec![sign_in("rowan", PASSWORD, ADDRESS)], async || {
        listing(ask(&control, None, ControlRequest::Reset { operator: "boss".into(), args }).await);
        assert_eq!(control.shared.lock().accounts.by_id(1).unwrap().name, "boss");
    })
    .await;
    assert_eq!(refused(&answers[0]), "wrong name or password", "the admin's account is not rowan's to open");
}

#[tokio::test]
async fn so_many_passwords_wait_to_be_hashed_and_hold_up_nobody() {
    let control = open(config(None));
    let newcomer = provisional(&control).await;
    // As many as may, each under a name and from an address of its own.
    let from = |n: usize| IpAddr::V4(Ipv4Addr::new(10, 0, 0, n as u8));
    let crowd = (0..MOST_HASHING).map(|n| sign_in(&format!("guest-{n}"), PASSWORD, from(n))).collect();
    let answers = at_once(&control, crowd, async || {
        let one_more = ask(&control, None, sign_in("rowan", PASSWORD, ADDRESS));
        let one_more = tokio::time::timeout(Duration::from_secs(5), one_more).await.expect("answered at once");
        assert!(matches!(&one_more, ControlReply::Refused { kind: Refusal::Full, .. }), "{one_more:?}");
        assert!(matches!(secure(&control, &newcomer.name, "Kestrel").await, ControlReply::Error(why) if why.contains("busy")));
        listing(ask(&control, None, ControlRequest::Listing).await);
    })
    .await;
    assert!(answers.iter().all(|a| refused(a) == "wrong name or password"), "those that waited are answered");
    assert_eq!(control.shared.hashing.available_permits(), MOST_HASHING);
}

#[tokio::test]
async fn a_household_is_throttled_as_one_whichever_of_its_addresses_it_uses() {
    let address = |text: &str| -> IpAddr { text.parse().unwrap() };
    assert_eq!(accounts::household(address("2001:db8:1:2:3:4:5:6")), address("2001:db8:1:2::"));
    assert_eq!(accounts::household(address("::ffff:192.0.2.1")), address("192.0.2.1"));
    assert_eq!(accounts::household(address("192.0.2.1")), address("192.0.2.1"));

    let control = open(config(None));
    for n in 0..accounts::ADDRESS_FAILURES {
        let guess = sign_in(&format!("name-{n}"), PASSWORD, address(&format!("2001:db8:1:2::{n:x}")));
        assert_eq!(refused(&ask(&control, None, guess).await), "wrong name or password");
    }
    let same = ask(&control, None, sign_in("another", PASSWORD, address("2001:db8:1:2:ffff::1"))).await;
    assert!(refused(&same).contains("too many wrong passwords"), "{same:?}");
    let next_door = ask(&control, None, sign_in("another", PASSWORD, address("2001:db8:1:3::1"))).await;
    assert_eq!(refused(&next_door), "wrong name or password");
}

#[tokio::test]
async fn no_more_names_and_addresses_are_counted_than_may_be() {
    let control = open(config(None));
    // A name nobody can have may be of any length: only the address is counted.
    let guess = ask(&control, None, sign_in(&"x".repeat(5000), PASSWORD, ADDRESS)).await;
    assert_eq!(refused(&guess), "wrong name or password");
    let counted = |control: &Control<Game>| control.shared.lock().accounts.attempts.keys().cloned().collect::<Vec<_>>();
    assert_eq!(counted(&control), ["address:127.0.0.1"]);

    // A flood of made-up names, all of them lately: nobody new is let through until they are old.
    let now = Instant::now();
    let flood = (0..accounts::MOST_COUNTED).map(|n| (format!("name:{n}"), [now].into()));
    control.shared.lock().accounts.attempts.extend(flood);
    let guess = ask(&control, None, sign_in("rowan", PASSWORD, ADDRESS)).await;
    assert!(refused(&guess).contains("too many wrong passwords"), "{guess:?}");
    assert_eq!(control.shared.lock().accounts.attempts.len(), accounts::MOST_COUNTED + 1);
    control.shared.sweep(Instant::now() + accounts::FAILURE_WINDOW + Duration::from_secs(1));
    assert!(counted(&control).is_empty());
    let guess = ask(&control, None, sign_in("rowan", PASSWORD, ADDRESS)).await;
    assert_eq!(refused(&guess), "wrong name or password");
}

#[tokio::test]
async fn sessions_unused_too_long_are_let_go_by_the_sweep_and_not_looked_for_at_each_sign_in() {
    let control = open(config(None));
    enter(&control, "rowan").await;
    let old = {
        let mut core = control.shared.lock();
        let Core { db, accounts, .. } = &mut *core;
        let (hash, session) = accounts.sessions.iter_mut().next().unwrap();
        session.1 = 1;
        write(db, |tx| store::insert_session(tx, hash, session.0, session.1)).unwrap();
        *hash
    };
    enter(&control, "rowan").await;
    assert_eq!(control.shared.lock().accounts.sessions.len(), 2);

    control.shared.sweep(Instant::now() + EXPIRY_EVERY);
    let core = control.shared.lock();
    let kept: Vec<[u8; 32]> = core.accounts.sessions.keys().copied().collect();
    assert_eq!(kept.len(), 1);
    assert_ne!(kept[0], old);
    assert_eq!(store::sessions(&core.db).unwrap().iter().map(|(hash, ..)| *hash).collect::<Vec<_>>(), kept);
}

#[tokio::test]
async fn a_character_is_deleted_only_out_of_play_and_every_node_forgets_it() {
    let control = open(config(None));
    enter(&control, "rowan").await;
    let rowan = make(&control, "rowan", "Rowan").await.unwrap();
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (_, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let delete = || ControlRequest::DeleteCharacter { account: "rowan".into(), character: rowan.id };

    let ControlReply::Claimed(claimed) =
        ask(&control, Some(a), ControlRequest::Claim { account: "rowan".into(), character: rowan.id, origin: Origin::UNKNOWN }).await
    else {
        panic!()
    };
    assert_eq!(
        ask(&control, None, delete()).await,
        ControlReply::Error("Rowan is in play now: switch to another character first".into())
    );
    tell(&control, a, ControlRequest::Release { account: "rowan".into(), claim: claimed.claim }).await;

    let place = ControlRequest::Place {
        partition: "battle-1".into(),
        level: LEVEL.into(),
        seed: 1,
        keep: false,
        origin: origin(EU),
    };
    let ControlReply::Located(Some(battle)) = ask(&control, Some(a), place).await else { panic!() };
    tell(
        &control,
        a,
        ControlRequest::Report { partitions: vec![report("battle-1", battle.epoch, &[rowan.id], None, json!(null))] },
    )
    .await;
    assert_eq!(
        ask(&control, None, delete()).await,
        ControlReply::Error("Rowan is still in a battle: wait for it to end".into())
    );
    tell(&control, a, ControlRequest::Unhosted { partition: "battle-1".into(), epoch: battle.epoch }).await;

    let other = ControlRequest::DeleteCharacter { account: "someone".into(), character: rowan.id };
    assert!(matches!(ask(&control, None, other).await, ControlReply::Error(_)), "only its own account deletes it");
    pushed(&mut a_pushes);
    pushed(&mut b_pushes);
    assert_eq!(ask(&control, None, delete()).await, ControlReply::Ok);
    assert_eq!(pushed(&mut a_pushes), [ControlPush::Forget { identity: rowan.id }]);
    assert_eq!(pushed(&mut b_pushes), [ControlPush::Forget { identity: rowan.id }]);
    assert!(characters(&control, "rowan").await.is_empty());
    let again = make(&control, "rowan", "Rowan").await.unwrap();
    assert!(again.id > rowan.id, "a new character, with a new identity");
}

// ---- play ----

#[tokio::test]
async fn a_newer_claim_kicks_the_older_and_only_newer_records_are_kept() {
    let control = open(config(None));
    enter(&control, "rowan").await;
    let rowan = make(&control, "rowan", "Rowan").await.unwrap();
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (b, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    pushed(&mut a_pushes);
    let claim = |node| (node, ControlRequest::Claim { account: "rowan".into(), character: rowan.id, origin: Origin::UNKNOWN });
    let record =
        |claim: Epoch, seq: u64, byte: u8| RecordWrite { identity: rowan.id, claim, seq, record: Record(vec![byte]), profile: None };

    let (from, request) = claim(a);
    let ControlReply::Claimed(first) = ask(&control, Some(from), request).await else { panic!() };
    tell(&control, a, ControlRequest::Records { writes: vec![record(first.claim, 1, 1), record(first.claim, 2, 2)] })
        .await;

    // Signed in on B: A's session is ended, and B starts from A's newest record.
    let (from, request) = claim(b);
    let ControlReply::Claimed(second) = ask(&control, Some(from), request).await else { panic!() };
    assert!(second.claim > first.claim);
    assert_eq!(second.record, Record(vec![2]));
    assert_eq!(pushed(&mut a_pushes), [ControlPush::Kick { account: "rowan".into(), claim: first.claim }]);
    assert!(pushed(&mut b_pushes).iter().all(|p| !matches!(p, ControlPush::Kick { .. })));

    // A writes late, under its older claim: never over what B wrote.
    tell(&control, b, ControlRequest::Records { writes: vec![record(second.claim, 1, 3)] }).await;
    tell(&control, a, ControlRequest::Records { writes: vec![record(first.claim, 9, 4)] }).await;
    assert_eq!(characters(&control, "rowan").await[0].record, Record(vec![3]));
    // In one batch, the newest wins; a record too long is refused.
    let long = RecordWrite { record: Record(vec![0; Record::MAX_LEN + 1]), ..record(second.claim, 5, 0) };
    tell(
        &control,
        b,
        ControlRequest::Records { writes: vec![record(second.claim, 3, 6), record(second.claim, 2, 5), long] },
    )
    .await;
    assert_eq!(characters(&control, "rowan").await[0].record, Record(vec![6]));

    // An older claim's release leaves the newer in play.
    tell(&control, a, ControlRequest::Release { account: "rowan".into(), claim: first.claim }).await;
    let delete = ControlRequest::DeleteCharacter { account: "rowan".into(), character: rowan.id };
    assert!(matches!(ask(&control, None, delete).await, ControlReply::Error(why) if why.contains("in play")));
}

// ---- durability ----

#[tokio::test]
async fn accounts_tokens_founded_places_and_epochs_survive_a_restart() {
    let dir = TempDir::new("restart");
    let db = dir.0.join("control.db");
    let (token, rowan, place, epoch, claim) = {
        let control = open(config(Some(db.clone())));
        let signed = enter(&control, "rowan").await;
        let rowan = make(&control, "rowan", "Rowan").await.unwrap();
        let (node, _) = join(&control, info("eu", 1), Vec::new()).await;
        let (place, epoch) = found(&control, node, "Leaf".into(), founder("rowan", rowan.id, "Rowan")).await.unwrap();
        let ControlReply::Claimed(claimed) =
            ask(&control, Some(node), ControlRequest::Claim { account: "rowan".into(), character: rowan.id, origin: Origin::UNKNOWN }).await
        else {
            panic!()
        };
        (signed.token, rowan, place, epoch, claimed.claim)
    };

    let control = open(ControlConfig { adopt: Duration::from_secs(60), ..config(Some(db.clone())) });
    assert_eq!(control.count(), 1);
    let resumed =
        ask(&control, None, ControlRequest::Authenticate { auth: Auth::Token(token.0), address: ADDRESS }).await;
    let ControlReply::SignedIn(signed) = resumed else { panic!("the token survives: {resumed:?}") };
    assert_eq!(signed.characters.iter().map(|c| c.id).collect::<Vec<_>>(), [rowan.id]);
    let listed = listing(ask(&control, None, ControlRequest::Listing).await);
    assert_eq!(listed["founding"]["founded"], json!(1));
    assert_eq!(listed["places"][1]["name"], json!(place));
    // Still in play, on a node unknown since the restart: a newer claim ends it everywhere.
    let delete = ControlRequest::DeleteCharacter { account: "rowan".into(), character: rowan.id };
    assert!(matches!(ask(&control, None, delete).await, ControlReply::Error(why) if why.contains("in play")));

    // The node that held Leaf registers again with its lease: kept, not given anew.
    let (node, mut pushes) = join(&control, info("eu", 1), vec![(place.clone(), epoch)]).await;
    let given = hosts(&pushed(&mut pushes));
    assert!(given.iter().all(|(name, _)| *name != place), "{given:?}");
    assert_eq!(locate(&control, &place).await.map(|l| (l.node, l.epoch)), Some((node, epoch)));
    let ControlReply::Claimed(newer) =
        ask(&control, Some(node), ControlRequest::Claim { account: "rowan".into(), character: rowan.id, origin: Origin::UNKNOWN }).await
    else {
        panic!()
    };
    assert!(newer.claim > claim && newer.claim > epoch, "epochs never go back");
    assert_eq!(pushed(&mut pushes), [ControlPush::Kick { account: "rowan".into(), claim }]);
}

#[tokio::test]
async fn a_record_the_game_refuses_starts_the_game_over_keeping_the_admin() {
    let dir = TempDir::new("incompatible");
    let db = dir.0.join("control.db");
    {
        let control = open(config(Some(db.clone())));
        control.seed_admin("boss", PASSWORD).unwrap();
        enter(&control, "rowan").await;
        let rowan = make(&control, "rowan", "Rowan").await.unwrap();
        let (node, _) = join(&control, info("eu", 1), Vec::new()).await;
        let write = RecordWrite { identity: rowan.id, claim: Epoch(1), seq: 1, record: Record(vec![0xff; 3]), profile: None };
        tell(&control, node, ControlRequest::Records { writes: vec![write] }).await;
    }
    let refused = Control::<Game>::open(config(Some(db.clone()))).err().expect("refused");
    assert!(matches!(&refused, OpenError::Incompatible(why) if why.contains("record")), "{refused:?}");

    Control::<Game>::start_over(&config(Some(db.clone())), Some("boss")).unwrap();
    let control = open(config(Some(db.clone())));
    assert_eq!((control.count(), control.admins()), (1, vec!["boss".to_string()]));
    let auth = Auth::SignIn { name: "boss".into(), password: PASSWORD.into() };
    assert!(matches!(
        ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await,
        ControlReply::SignedIn(_)
    ));
}

// ---- operators ----

#[tokio::test]
async fn seeded_admin_uses_the_configured_password_after_reopening() {
    let dir = TempDir::new("seeded-admin");
    let cfg = config(Some(dir.0.join("control.db")));
    let password = "another-admin-password";
    {
        let control = open(cfg.clone());
        control.seed_admin("boss", PASSWORD).unwrap();
        control.seed_admin("Boss", password).unwrap();
    }
    let control = open(cfg);
    assert_eq!((control.count(), control.admins()), (1, vec!["boss".to_string()]));
    let auth = Auth::SignIn { name: "boss".into(), password: password.into() };
    assert!(matches!(
        ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await,
        ControlReply::SignedIn(_)
    ));
    control.seed_admin("boss", password).unwrap();
}

#[tokio::test]
async fn a_reset_erases_everything_but_the_seed_admins_login() {
    let control = open(ControlConfig { seed_admin: Some("boss".into()), ..config(None) });
    control.seed_admin("boss", PASSWORD).unwrap();
    assert_eq!(control.grant_admin(&["nobody".into()]).unwrap(), ["nobody"]);
    let old = enter(&control, "rowan").await;
    let rowan = make(&control, "rowan", "Rowan").await.unwrap();
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let square = hosts(&pushed(&mut pushes))[0].clone();
    let (place, _) = found(&control, node, "Leaf".into(), founder("rowan", rowan.id, "Rowan")).await.unwrap();

    let wrong = ask(
        &control,
        Some(node),
        ControlRequest::Reset { operator: "boss".into(), args: json!({ "confirm": "no" }).to_string() },
    )
    .await;
    assert!(matches!(wrong, ControlReply::Error(_)));
    let reply = ask(
        &control,
        Some(node),
        ControlRequest::Reset { operator: "rowan".into(), args: json!({ "confirm": "RESET" }).to_string() },
    )
    .await;
    assert_eq!(listing(reply)["admin"], json!("boss"), "the seed admin is kept, whoever asks");

    let pushes = pushed(&mut pushes);
    assert_eq!(pushes[0], ControlPush::Reset);
    let given = hosts(&pushes);
    assert_eq!(given.len(), 1);
    assert_eq!(given[0].0, SQUARE);
    assert!(given[0].1 > square.1, "the square starts over under a new lease");
    assert_eq!((control.count(), control.admins()), (1, vec!["boss".to_string()]));
    let token =
        ask(&control, None, ControlRequest::Authenticate { auth: Auth::Token(old.token.0), address: ADDRESS }).await;
    assert!(matches!(token, ControlReply::Refused { .. }));
    let auth = Auth::SignIn { name: "boss".into(), password: PASSWORD.into() };
    let ControlReply::SignedIn(boss) =
        ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await
    else {
        panic!()
    };
    assert_eq!((boss.id, boss.admin, boss.characters.len()), (1, true, 0));
    assert_eq!(locate(&control, &place).await, None);
    let listed = listing(ask(&control, None, ControlRequest::Listing).await);
    assert_eq!(listed["founding"]["founded"], json!(0));
    // The name is free again, and character ids start over.
    let (again, _) = found(&control, node, "Leaf".into(), founder("boss", 1, "Boss")).await.unwrap();
    assert_eq!(again, place);
    assert_eq!(make(&control, "boss", "Boss").await.unwrap().id, 1);
}

// ---- provisional accounts ----

async fn provisional(control: &Control<Game>) -> SignedIn {
    match ask(control, None, ControlRequest::Authenticate { auth: Auth::Provisional, address: ADDRESS }).await {
        ControlReply::SignedIn(signed_in) => signed_in,
        other => panic!("not signed in: {other:?}"),
    }
}

async fn secure(control: &Control<Game>, account: &str, name: &str) -> ControlReply {
    let password = Secret(PASSWORD.into());
    let request = ControlRequest::Secure { account: account.into(), name: name.into(), password };
    ask(control, None, request).await
}

#[tokio::test]
async fn a_provisional_account_plays_at_once_by_its_token_until_it_is_secured() {
    let control = open(config(None));
    let newcomer = provisional(&control).await;
    assert!(newcomer.provisional);
    let [character] = newcomer.characters.as_slice() else { panic!("{:?}", newcomer.characters) };
    assert_eq!(character.name, newcomer.name, "named as its account, as the game makes newcomers up");
    Game::check_profile(&character.profile).expect("a look the game takes");
    let other = provisional(&control).await;
    assert_ne!(other.name, newcomer.name);

    // Its token signs it in; no password does, and it makes no other character meanwhile.
    let auth = Auth::Token(newcomer.token.0.clone());
    let ControlReply::SignedIn(again) = ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await
    else {
        panic!()
    };
    assert!(again.provisional);
    let auth = Auth::SignIn { name: newcomer.name.clone(), password: String::new() };
    assert!(matches!(
        ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await,
        ControlReply::Refused { kind: Refusal::Unauthorized, .. }
    ));
    assert!(make(&control, &newcomer.name, "Second").await.unwrap_err().contains("keep this character first"));

    // Secured: a name taken (another account's, or another character's) is refused; a free one
    // renames the account and its character, and the password signs it in.
    enter(&control, "rowan").await;
    make(&control, "rowan", "Hazel").await.unwrap();
    for taken in ["ROWAN", "hazel", other.name.as_str()] {
        assert!(matches!(secure(&control, &newcomer.name, taken).await, ControlReply::Error(why) if why.contains("taken")));
    }
    assert_eq!(
        secure(&control, &newcomer.name, "Kestrel").await,
        ControlReply::Secured { account: "Kestrel".into(), name: "Kestrel".into() }
    );
    assert!(matches!(secure(&control, "Kestrel", "Other").await, ControlReply::Error(why) if why.contains("password already")));
    let auth = Auth::SignIn { name: "kestrel".into(), password: PASSWORD.into() };
    let ControlReply::SignedIn(secured) = ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await
    else {
        panic!()
    };
    assert!(!secured.provisional);
    assert_eq!(secured.characters.iter().map(|c| (c.id, c.name.as_str())).collect::<Vec<_>>(), [(character.id, "Kestrel")]);
    // Its own made-up name will do too.
    assert!(matches!(secure(&control, &other.name, &other.name).await, ControlReply::Secured { .. }));
}

#[tokio::test]
async fn a_provisional_newcomer_is_seated_in_the_busiest_place_with_room_else_founds_a_spare() {
    let control = open(config(None));
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    wake(&control, node, &mut pushes).await;
    // No place yet: a spare is founded for it (an empty request: the game's spare).
    assert_eq!(routed(&control, 9, &[], None, false, true).await, Routed::Found);
    let (spare, _) = found(&control, node, String::new(), founder("n", 9, "N")).await.unwrap();
    let (leaf, leaf_epoch) = found(&control, node, "Leaf".into(), founder("a", 1, "A")).await.unwrap();
    let busy = |present: u32, vacancies: u32| PartitionReport { present: Some(present), vacancies: Some(Some(vacancies)), ..report(&leaf, leaf_epoch, &[1], Some(vacancies), json!({})) };
    let ControlReply::Located(Some(spare_at)) = ask(&control, None, ControlRequest::Locate { partition: spare.clone() }).await else { panic!() };
    let spare_report = |present: u32| PartitionReport { present: Some(present), ..report(&spare, spare_at.epoch, &[9], Some(5), json!({})) };
    tell(&control, node, ControlRequest::Report { partitions: vec![busy(3, 2), spare_report(1)] }).await;
    assert_eq!(seat(&routed(&control, 20, &[], None, false, true).await), leaf, "the busier");
    // An invitation's place comes first while it has room.
    assert_eq!(seat(&routed(&control, 21, &[], Some(&spare), false, true).await), spare);
    // Beyond `BUSY` players both are as lively: the one with more room.
    tell(&control, node, ControlRequest::Report { partitions: vec![busy(30, 2), spare_report(directory::BUSY)] }).await;
    assert_eq!(seat(&routed(&control, 22, &[], None, false, true).await), spare);
    // A newcomer who chooses is still asked to.
    assert_eq!(route(&control, 23, &[], None, false).await, Routed::PlaceNeeded(String::new()));
}

#[tokio::test]
async fn a_profile_the_rules_change_is_kept_with_the_record() {
    let control = open(config(None));
    let newcomer = provisional(&control).await;
    let id = newcomer.characters[0].id;
    let (node, _) = join(&control, info("eu", 1), Vec::new()).await;
    let claim = ControlRequest::Claim { account: newcomer.name.clone(), character: id, origin: Origin::UNKNOWN };
    let ControlReply::Claimed(claimed) = ask(&control, Some(node), claim).await else { panic!() };
    let restyled = Game::newcomer(12345).unwrap().1;
    let write = |seq, profile| RecordWrite { identity: id, claim: claimed.claim, seq, record: Record::NONE, profile };
    tell(&control, node, ControlRequest::Records { writes: vec![write(1, Some(restyled)), write(2, None)] }).await;
    assert_eq!(characters(&control, &newcomer.name).await[0].profile, restyled);
    // A profile the game refuses is not kept.
    tell(&control, node, ControlRequest::Records { writes: vec![write(3, Some(Profile([0xff; Profile::LEN])))] }).await;
    assert_eq!(characters(&control, &newcomer.name).await[0].profile, restyled);
}

#[tokio::test]
async fn a_provisional_account_left_unplayed_is_deleted_and_its_character_forgotten() {
    let control = open(config(None));
    let (node, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
    pushed(&mut pushes);
    let idle = provisional(&control).await;
    let playing = provisional(&control).await;
    let kept = provisional(&control).await;
    assert!(matches!(secure(&control, &kept.name, "Kept").await, ControlReply::Secured { .. }));
    let claim = ControlRequest::Claim { account: playing.name.clone(), character: playing.characters[0].id, origin: Origin::UNKNOWN };
    assert!(matches!(ask(&control, Some(node), claim).await, ControlReply::Claimed(_)));

    Shared::<Game>::expire_before(&mut control.shared.lock(), u64::MAX);
    assert_eq!(control.count(), 2, "the one in play and the secured one stay");
    assert_eq!(pushed(&mut pushes), [ControlPush::Forget { identity: idle.characters[0].id }]);
    assert_eq!(control.shared.lock().accounts.owners.get(&idle.characters[0].id), None, "nobody's any more");
    let auth = Auth::Token(idle.token.0);
    assert!(matches!(
        ask(&control, None, ControlRequest::Authenticate { auth, address: ADDRESS }).await,
        ControlReply::Refused { .. }
    ));
}

// ---- words ----

/// Sign `account` in, make it a character called `name` and play it on `node`: its identity and
/// claim.
async fn plays(control: &Control<Game>, node: NodeId, account: &str, name: &str) -> (u64, Epoch) {
    enter(control, account).await;
    let character = make(control, account, name).await.unwrap().id;
    let claim = ControlRequest::Claim { account: account.into(), character, origin: Origin::UNKNOWN };
    let ControlReply::Claimed(claimed) = ask(control, Some(node), claim).await else { panic!("not claimed") };
    (character, claimed.claim)
}

fn say(account: &str, text: &str) -> ControlRequest {
    ControlRequest::SayHome { account: account.into(), text: text.into() }
}

/// What a node is told `from` said, for the sessions `to` names.
fn heard(to: &[(&str, Epoch)], from: &str, text: &str) -> ControlPush {
    let to = to.iter().map(|(account, claim)| (account.to_string(), *claim)).collect();
    ControlPush::Heard { to, from: from.into(), text: text.into() }
}

#[tokio::test]
async fn words_said_to_a_home_reach_its_people_playing_on_any_node_and_nobody_else() {
    let control = open(config(None));
    let (a, mut a_pushes) = join(&control, info("eu", 1), Vec::new()).await;
    let (b, mut b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    wake(&control, a, &mut a_pushes).await;
    // Rowan and Sage play on a, Tam on b and Ula nowhere: all four live in Leaf. Vix plays on a
    // and lives in Mist; Wren, on b, lives nowhere.
    let (rowan, rowan_claim) = plays(&control, a, "rowan", "Rowan").await;
    let (sage, sage_claim) = plays(&control, a, "sage", "Sage").await;
    let (tam, tam_claim) = plays(&control, b, "tam", "Tam").await;
    enter(&control, "ula").await;
    let ula = make(&control, "ula", "Ula").await.unwrap().id;
    let (vix, vix_claim) = plays(&control, a, "vix", "Vix").await;
    plays(&control, b, "wren", "Wren").await;
    let (leaf, leaf_epoch) =
        found(&control, a, "Leaf".into(), founder("rowan", rowan, "Rowan")).await.unwrap();
    let (mist, mist_epoch) = found(&control, a, "Mist".into(), founder("vix", vix, "Vix")).await.unwrap();
    let reports = vec![
        report(&leaf, leaf_epoch, &[rowan, sage, tam, ula], Some(5), json!({})),
        report(&mist, mist_epoch, &[vix], Some(5), json!({})),
    ];
    tell(&control, a, ControlRequest::Report { partitions: reports }).await;
    pushed(&mut a_pushes);
    pushed(&mut b_pushes);

    // Rowan's words reach each node once, for those of Leaf playing there: Rowan too.
    assert_eq!(ask(&control, Some(a), say("rowan", " hello\n\tthere ")).await, ControlReply::Ok);
    assert_eq!(pushed(&mut a_pushes), [heard(&[("rowan", rowan_claim), ("sage", sage_claim)], "Rowan", "hello there")]);
    assert_eq!(pushed(&mut b_pushes), [heard(&[("tam", tam_claim)], "Rowan", "hello there")]);
    // Vix's reach Mist's people only.
    assert_eq!(ask(&control, Some(a), say("vix", "hi")).await, ControlReply::Ok);
    assert_eq!(pushed(&mut a_pushes), [heard(&[("vix", vix_claim)], "Vix", "hi")]);
    assert!(pushed(&mut b_pushes).is_empty());

    // Wren has no home to speak to; words that clean up to nothing go nowhere.
    assert_eq!(ask(&control, Some(b), say("wren", "anyone?")).await, ControlReply::Unsaid(Unsaid::Homeless));
    assert_eq!(ask(&control, Some(a), say("rowan", " \u{202e}\n")).await, ControlReply::Ok);
    // Only the node a speaker plays on speaks for it.
    assert!(matches!(ask(&control, Some(b), say("rowan", "it is me")).await, ControlReply::Error(_)));
    assert!(matches!(ask(&control, Some(a), say("ula", "me too")).await, ControlReply::Error(_)));
    assert!(matches!(ask(&control, None, say("rowan", "anyone")).await, ControlReply::Error(_)));
    assert!(pushed(&mut a_pushes).is_empty());
    assert!(pushed(&mut b_pushes).is_empty());

    // Sage stops playing: not told any more.
    tell(&control, a, ControlRequest::Release { account: "sage".into(), claim: sage_claim }).await;
    assert_eq!(ask(&control, Some(b), say("tam", "bye")).await, ControlReply::Ok);
    assert_eq!(pushed(&mut a_pushes), [heard(&[("rowan", rowan_claim)], "Tam", "bye")]);
    assert_eq!(pushed(&mut b_pushes), [heard(&[("tam", tam_claim)], "Tam", "bye")]);
}

#[tokio::test]
async fn words_a_full_link_has_no_room_for_are_dropped_and_hold_up_nothing() {
    let control = open(config(None));
    // Node a's link takes two pushes at a time.
    let register = ControlRequest::Register { node: info("eu", 1), hosting: Vec::new() };
    let ControlReply::Registered { node: a, .. } = ask(&control, None, register).await else { panic!() };
    let (sender, mut a_pushes) = mpsc::channel(2);
    control.attach(a, sender);
    wake(&control, a, &mut a_pushes).await;
    let (b, _b_pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let (rowan, claim) = plays(&control, a, "rowan", "Rowan").await;
    let (leaf, epoch) = found(&control, a, "Leaf".into(), founder("rowan", rowan, "Rowan")).await.unwrap();
    tell(&control, a, ControlRequest::Report { partitions: vec![report(&leaf, epoch, &[rowan], Some(5), json!({}))] })
        .await;
    pushed(&mut a_pushes);

    for text in ["one", "two", "three"] {
        assert_eq!(ask(&control, Some(a), say("rowan", text)).await, ControlReply::Ok);
    }
    // Rowan signs in on b: a's session is ended all the same, once there is room.
    let again = ControlRequest::Claim { account: "rowan".into(), character: rowan, origin: Origin::UNKNOWN };
    assert!(matches!(ask(&control, Some(b), again).await, ControlReply::Claimed(_)));
    let mut told = Vec::new();
    while told.len() < 3 {
        let push = tokio::time::timeout(Duration::from_secs(5), a_pushes.recv()).await.expect("pushed").expect("open");
        told.push(push);
    }
    let kick = ControlPush::Kick { account: "rowan".into(), claim };
    assert_eq!(told, [heard(&[("rowan", claim)], "Rowan", "one"), heard(&[("rowan", claim)], "Rowan", "two"), kick]);
    assert!(pushed(&mut a_pushes).is_empty(), "the words without room are never said");
}

#[tokio::test]
async fn a_lease_given_after_a_restart_is_newer_than_any_given_before_it() {
    let dir = TempDir::new("lease-restart");
    let db = dir.0.join("control.db");
    let before = {
        let control = open(config(Some(db.clone())));
        let (_, mut pushes) = join(&control, info("eu", 1), Vec::new()).await;
        hosts(&pushed(&mut pushes))
    };
    assert_eq!(before.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), [SQUARE]);

    // Its node never comes back: the square goes to the next one under a lease of its own.
    let control = open(config(Some(db)));
    let (_, mut pushes) = join(&control, info("eu", 2), Vec::new()).await;
    let after = hosts(&pushed(&mut pushes));
    assert_eq!(after.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), [SQUARE]);
    assert!(after[0].1 > before[0].1, "epochs never go back: {after:?} after {before:?}");
}
