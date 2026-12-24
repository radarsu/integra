//! A fleet of a few nodes and players asking a control plane thousands of things in an order that is drawn, and all
//! it answers and pushes, folded into a hash: `control/golden_tests.blood` asks the same.
//!
//! What it steers clear of is where the port differs from this crate on purpose: several partitions waiting at once
//! for more than one node to take them, and a node that registers again while a place it holds is moving.
use integra_cluster::*;
use integra_control::{Control, ControlConfig};
use integra_kernel::{Epoch, Origin, Participant, Profile, Record};
use integra_math::{hash::Fnv64, random::Rng};
use integra_protocol::{Auth, encode};
use integra_toy::Toy;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::sync::mpsc::{Receiver, channel};

const ACCOUNTS: [&str; 4] = ["rowan", "kaede", "hazel", "sage"];
const PLACES: [&str; 10] = ["Leaf", "leaf", "Mist", "Pine", "battle-1", "battle-2", "square", "kept-100", "Oak-2", "../x"];
pub const PASSWORD: &str = "a good password";

pub fn config(db: Option<std::path::PathBuf>) -> ControlConfig {
    ControlConfig {
        db,
        build: Build { game: "toy".into(), schema: 0x5c4e, protocol: 1, commit: None },
        regions: vec![
            Region { id: 1, name: "eu".into(), latitude: 5000, longitude: 1000 },
            Region { id: 2, name: "us".into(), latitude: 4000, longitude: -7500 },
        ],
        home: "eu".into(),
        seed: 7,
        level: None,
        max_characters: 4,
        max_founded: 6,
        seed_admin: None,
        lease: Duration::from_secs(1_000_000),
        grace: Duration::ZERO,
        follow: Duration::ZERO,
        adopt: Duration::ZERO,
    }
}

pub fn node_info(region: &str, n: u16) -> NodeInfo {
    NodeInfo {
        region: region.into(), url: format!("ws://node-{n}/ws"), peer: SocketAddr::from(([127, 0, 0, 1], 9000 + n)),
        build: config(None).build, capacity: 100,
    }
}

struct Node { id: NodeId, n: u32, pushes: Receiver<ControlPush> }
struct Lease { node: NodeId, name: String, epoch: Epoch }

struct Script {
    r: Rng,
    control: Control<Toy>,
    nodes: Vec<Node>,
    leases: Vec<Lease>,
    /// The places told to move and not let go of yet.
    moving: Vec<String>,
    claims: Vec<(String, Epoch)>,
    h: Fnv64,
    /// How many of each kind of answer there were, so that a sweep of nothing but refusals shows.
    seen: [u32; 17],
}

/// `text` with the milliseconds after each `"key":` left out: they are the clock's.
fn timeless(text: &str, key: &str) -> String {
    let mut out = String::new();
    for (i, part) in text.split(key).enumerate() {
        if i == 0 { out.push_str(part); continue; }
        out.push_str(key);
        out.push('0');
        out.push_str(part.trim_start_matches(|c: char| c.is_ascii_digit()));
    }
    out
}

pub fn without_time(mut kept: Vec<Kept>) -> Vec<Kept> {
    kept.sort_by_key(|k| k.id);
    for k in &mut kept { (k.created, k.played) = (k.created.min(1), k.played.min(1)); }
    kept
}

/// `reply` without what is random or the clock's.
fn plain(reply: ControlReply) -> ControlReply {
    match reply {
        ControlReply::Characters(kept) => ControlReply::Characters(without_time(kept)),
        ControlReply::Character(kept) => ControlReply::Character(without_time(vec![kept]).remove(0)),
        ControlReply::Json(text) => ControlReply::Json(timeless(&timeless(&text, "\"silent_ms\":"), "\"for_ms\":")),
        other => other,
    }
}

impl Script {
    fn flag(&mut self) -> bool { self.r.below(2) == 1 }
    fn place(&mut self) -> String { PLACES[self.r.below(10) as usize].into() }
    fn account(&mut self) -> String { ACCOUNTS[self.r.below(4) as usize].into() }
    fn identity(&mut self) -> u64 { 1 + self.r.below(14) as u64 }
    fn node(&mut self) -> Option<NodeId> {
        if self.nodes.is_empty() { return None; }
        Some(self.nodes[self.r.below(self.nodes.len() as u32) as usize].id)
    }
    fn origin(&mut self) -> Origin { Origin { region: self.r.below(3) as u16, latitude: 0, longitude: 0 } }

    async fn ask(&mut self, from: Option<NodeId>, request: ControlRequest) -> Option<ControlReply> {
        let reply = self.control.handle(from, request).await;
        match &reply {
            Some(reply) => {
                let bytes = encode(&plain(reply.clone()));
                self.seen[bytes[0] as usize] += 1;
                self.h.write(&bytes);
            }
            None => self.h.write(&[0xEE]),
        }
        reply
    }

    /// Takes what every node was told.
    fn heed(&mut self, is_registering: bool) {
        for i in 0..self.nodes.len() {
            while let Ok(push) = self.nodes[i].pushes.try_recv() {
                self.h.write(&[i as u8]);
                self.h.write(&encode(&push));
                let node = self.nodes[i].id;
                match push {
                    ControlPush::Host { spec } => self.leases.push(Lease { node, name: spec.name, epoch: spec.epoch }),
                    ControlPush::Unhost { partition, .. } if is_registering => {
                        self.leases.retain(|l| l.node != node || l.name != partition);
                    }
                    ControlPush::Unhost { partition, .. } => self.moving.push(partition),
                    _ => {}
                }
            }
        }
    }

    async fn register(&mut self) {
        if !self.moving.is_empty() { return; }
        let n = self.r.below(4);
        let mut hosting = Vec::new();
        if let Some(old) = self.nodes.iter().position(|node| node.n == n) {
            let old = self.nodes.remove(old).id;
            hosting = self.leases.iter().filter(|l| l.node == old).map(|l| (l.name.clone(), l.epoch)).collect();
            self.leases.retain(|l| l.node != old);
            if !hosting.is_empty() && self.flag() { hosting.remove(self.r.below(hosting.len() as u32) as usize); }
        } else if self.flag() {
            hosting.push(("battle-9".into(), Epoch(self.r.below(40) as u64)));
        }
        let info = node_info(if n < 2 { "eu" } else { "us" }, n as u16);
        let reply = self.ask(None, ControlRequest::Register { node: info, hosting: hosting.clone() }).await;
        let Some(ControlReply::Registered { node: id, .. }) = reply else { panic!("{reply:?}") };
        let (sender, pushes) = channel(100_000);
        self.control.attach(id, sender);
        self.nodes.push(Node { id, n, pushes });
        self.leases.extend(hosting.into_iter().map(|(name, epoch)| Lease { node: id, name, epoch }));
        self.heed(true);
    }

    async fn unhost(&mut self) {
        if self.leases.is_empty() { return; }
        let mut at = self.r.below(self.leases.len() as u32) as usize;
        if let Some(name) = self.moving.first() { at = self.leases.iter().position(|l| l.name == *name).unwrap(); }
        let lease = self.leases.remove(at);
        self.moving.retain(|name| *name != lease.name);
        self.ask(Some(lease.node), ControlRequest::Unhosted { partition: lease.name, epoch: lease.epoch }).await;
    }

    async fn report(&mut self) {
        let Some(from) = self.node() else { return };
        let its: Vec<(String, Epoch)> =
            self.leases.iter().filter(|l| l.node == from).map(|l| (l.name.clone(), l.epoch)).collect();
        let mut partitions = Vec::new();
        for (name, epoch) in its {
            if self.flag() { continue; }
            let homes = if self.flag() { None } else {
                let many = self.r.below(4);
                // Each once: the port keeps no identity twice.
                let mut its: Vec<u64> = (0..many).map(|_| self.identity()).collect();
                its.sort();
                its.dedup();
                Some(its)
            };
            let listing = if self.flag() { None } else { Some(format!("{{\"mark\":{}}}", self.r.below(9))) };
            let vacancies = if self.flag() { None } else if self.r.below(3) == 0 { Some(None) } else { Some(Some(self.r.below(4))) };
            let present = if self.flag() { None } else { Some(self.r.below(3) * self.r.below(8)) };
            partitions.push(PartitionReport { name, epoch, homes, listing, vacancies, present });
        }
        self.ask(Some(from), ControlRequest::Report { partitions }).await;
    }

    async fn records(&mut self) {
        let mut writes = Vec::new();
        for _ in 0..1 + self.r.below(3) {
            let claim = if self.claims.is_empty() { Epoch(1) } else {
                self.claims[self.r.below(self.claims.len() as u32) as usize].1
            };
            let mut profile = Profile([0; 16]);
            profile.0[0] = self.r.below(11) as u8;
            let kept = self.flag().then_some(profile);
            let seq = self.r.below(6) as u64;
            writes.push(RecordWrite {
                identity: self.identity(), claim, seq, record: Record(vec![self.r.below(256) as u8; 8]), profile: kept,
            });
        }
        let from = self.node();
        self.ask(from, ControlRequest::Records { writes }).await;
    }

    async fn step(&mut self) {
        use ControlRequest::*;
        let from = self.node();
        match self.r.below(32) {
            0 | 1 => return self.register().await,
            2 | 3 => self.unhost().await,
            4 => if !self.leases.is_empty() {
                let at = self.r.below(self.leases.len() as u32) as usize;
                let (node, name, epoch) = (self.leases[at].node, self.leases[at].name.clone(), self.leases[at].epoch);
                self.ask(Some(node), Hosted { partition: name, epoch }).await;
            },
            5..=9 => self.report().await,
            10..=14 => {
                let identity = self.identity();
                let kin = if self.flag() { vec![self.identity()] } else { vec![] };
                let wanted = if self.flag() { Some(self.place()) } else { None };
                let (found, settle) = (self.flag(), self.r.below(4) == 0);
                self.ask(from, Route { identity, kin, wanted, found, settle }).await;
            }
            15 | 16 => {
                let request = self.place();
                let account = self.account();
                let founder = Founder { identity: self.identity(), name: account.to_uppercase(), account };
                let origin = self.origin();
                self.ask(from, Found { request, founder, origin }).await;
            }
            17 => {
                let partition = format!("battle-{}", self.r.below(4));
                let seed = self.r.below(9) as u64;
                let origin = self.origin();
                self.ask(from, Place { partition, level: "field".into(), seed, keep: false, origin }).await;
            }
            18..=20 => {
                let account = self.account();
                let character = self.identity();
                let origin = self.origin();
                let request = Claim { account: account.clone(), character, origin };
                if let Some(ControlReply::Claimed(claimed)) = self.ask(from, request).await {
                    self.claims.push((account, claimed.claim));
                }
            }
            21 => if !self.claims.is_empty() {
                let (account, claim) = self.claims[self.r.below(self.claims.len() as u32) as usize].clone();
                self.ask(from, Release { account, claim }).await;
            },
            22 => self.records().await,
            23 => if self.r.below(3) > 0 {
                let account = self.account();
                let name = format!("{}{}", account.to_uppercase(), self.r.below(5));
                let mut profile = Profile([0; 16]);
                profile.0[0] = 1;
                self.ask(from, CreateCharacter { account, name, profile, record: Record::NONE }).await;
            } else {
                let account = self.account();
                let character = self.identity();
                self.ask(from, DeleteCharacter { account, character }).await;
            },
            24 => {
                let identities = vec![self.identity(), self.identity()];
                self.ask(from, Held { identities }).await;
            }
            25 => { self.ask(from, Listing).await; }
            26 => { self.ask(from, Fleet).await; }
            27 => {
                let account = self.account();
                self.ask(from, SayHome { account, text: " hello\tthere ".into() }).await;
            }
            28 => {
                let partition = self.place();
                let region = ["eu", "us", "mars"][self.r.below(3) as usize].into();
                self.ask(from, Move { partition, region }).await;
            }
            29 => {
                let partition = self.place();
                self.ask(from, Locate { partition }).await;
            }
            30 => self.control.sweep().await,
            _ => if self.flag() {
                let account = self.account();
                self.ask(from, Characters { account }).await;
            } else {
                let actor = integra_kernel::ActorId(self.r.below(9));
                let episode = Shown {
                    key: self.r.below(9) as u64, partition: "battle-1".into(), live: self.flag(), began: 5, seconds: 6,
                    participants: vec![Participant { actor, identity: 3, name: "R".into(), side: 1 }],
                    notable: true, about: "a fight".into(), watchers: 2,
                };
                self.ask(from, Showing { episodes: vec![episode] }).await;
                self.ask(from, Episodes).await;
            },
        }
        self.heed(false);
    }
}

pub async fn golden(seed: u64, steps: u32) {
    let control = Control::<Toy>::open(config(None)).unwrap();
    let mut s = Script {
        r: Rng::seeded(seed), control, nodes: vec![], leases: vec![], moving: vec![], claims: vec![], h: Fnv64::new(),
        seen: [0; 17],
    };
    for name in ACCOUNTS {
        let auth = Auth::Register { name: name.into(), password: PASSWORD.into() };
        let address = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let reply = s.control.handle(None, ControlRequest::Authenticate { auth, address }).await;
        assert!(matches!(reply, Some(ControlReply::SignedIn(_))), "{reply:?}");
    }
    let mut marks = Vec::new();
    for i in 0..steps {
        s.step().await;
        if i % (steps / 8) == steps / 8 - 1 { marks.push(format!("{:04x}", s.h.finish() & 0xffff)); }
    }
    println!("script {seed}   {:016x} {}", s.h.finish(), marks.join(" "));
    println!("  answers  {:?}", s.seen);
}
