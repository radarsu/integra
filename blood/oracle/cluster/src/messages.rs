//! Every message of the control links and of the links between nodes, with drawn contents: its bytes, and what is
//! made of them damaged. `cluster/golden_tests.blood` makes the same draws.
use integra_cluster::*;
use integra_kernel::content::ContentHash;
use integra_kernel::{ActorId, Epoch, Origin, Participant, Profile, Record};
use integra_math::{hash::Fnv64, random::Rng};
use integra_protocol::{Auth, ContentNode, Refusal, ScreenAsk, Screening, StateCompression, Unsaid, decode, encode};
use serde::{Serialize, de::DeserializeOwned};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// A number of any length, small ones as likely as large.
fn number(r: &mut Rng) -> u64 {
    let bits = r.below(65);
    let word = r.next_u64();
    if bits == 0 { 0 } else { word >> (64 - bits) }
}
fn text(r: &mut Rng, most: u32) -> String {
    let letters = ['a', 'Z', '7', '_', '-', ' ', '"', 'é', '☃', '🜁'];
    (0..r.below(most + 1)).map(|_| letters[r.below(10) as usize]).collect()
}
fn some<T>(r: &mut Rng, make: impl Fn(&mut Rng) -> T) -> Option<T> {
    if r.below(2) == 0 { None } else { Some(make(r)) }
}
fn many<T>(r: &mut Rng, most: u32, make: impl Fn(&mut Rng) -> T) -> Vec<T> {
    (0..r.below(most + 1)).map(|_| make(r)).collect()
}
fn bytes(r: &mut Rng, most: u32) -> Vec<u8> { many(r, most, |r| r.below(256) as u8) }
fn flag(r: &mut Rng) -> bool { r.below(2) == 1 }
fn epoch(r: &mut Rng) -> Epoch { Epoch(number(r)) }
fn profile(r: &mut Rng) -> Profile {
    let (low, high) = (number(r), number(r));
    let mut raw = [0; 16];
    raw[..8].copy_from_slice(&low.to_le_bytes());
    raw[8..].copy_from_slice(&high.to_le_bytes());
    Profile(raw)
}
fn record(r: &mut Rng) -> Record { Record(bytes(r, 40)) }
fn origin(r: &mut Rng) -> Origin {
    Origin { region: number(r) as u16, latitude: number(r) as i16, longitude: number(r) as i16 }
}
fn address(r: &mut Rng) -> IpAddr {
    if flag(r) { IpAddr::V4(Ipv4Addr::from(number(r) as u32)) } else {
        let (high, low) = (number(r), number(r));
        IpAddr::V6(Ipv6Addr::from((high as u128) << 64 | low as u128))
    }
}
fn endpoint(r: &mut Rng) -> SocketAddr {
    let ip = address(r);
    SocketAddr::new(ip, number(r) as u16)
}
fn person(r: &mut Rng) -> Participant {
    Participant { actor: ActorId(number(r) as u32), identity: number(r), name: text(r, 12), side: number(r) }
}
fn region(r: &mut Rng) -> Region {
    Region { id: number(r) as u16, name: text(r, 8), latitude: number(r) as i16, longitude: number(r) as i16 }
}
fn auth(r: &mut Rng) -> Auth {
    match r.below(6) {
        0 => Auth::Token(text(r, 40)),
        1 => Auth::SignIn { name: text(r, 20), password: text(r, 30) },
        2 => Auth::Register { name: text(r, 20), password: text(r, 30) },
        3 => Auth::Enter { name: text(r, 20), password: text(r, 30) },
        4 => Auth::Ticket(text(r, 40)),
        _ => Auth::Provisional,
    }
}
fn refusal(r: &mut Rng) -> Refusal {
    [
        Refusal::Incompatible, Refusal::Unauthorized, Refusal::BadName, Refusal::Full, Refusal::Replaced,
        Refusal::Misbehaved, Refusal::SlowLink, Refusal::Oversize,
    ][r.below(8) as usize]
}
fn location(r: &mut Rng) -> Location {
    Location {
        partition: text(r, 20), node: NodeId(number(r)), epoch: epoch(r), url: text(r, 30), peer: endpoint(r),
        region: number(r) as u16,
    }
}
fn founder(r: &mut Rng) -> Founder { Founder { account: text(r, 20), identity: number(r), name: text(r, 20) } }
fn spec(r: &mut Rng) -> PartitionSpec {
    PartitionSpec {
        name: text(r, 20), level: text(r, 12), seed: number(r),
        kind: match r.below(4) {
            0 => PartitionKind::Game,
            1 => PartitionKind::Founded { founding: some(r, |r| Founding { request: text(r, 20), founder: founder(r) }) },
            2 => PartitionKind::Instance { keep: flag(r) },
            _ => PartitionKind::Visit,
        },
        epoch: epoch(r),
    }
}
fn kept(r: &mut Rng) -> Kept {
    Kept {
        id: number(r), name: text(r, 20), profile: profile(r), record: record(r), created: number(r), played: number(r),
        home: some(r, |r| text(r, 20)),
    }
}
fn shown(r: &mut Rng) -> Shown {
    Shown {
        key: number(r), partition: text(r, 20), live: flag(r), began: number(r), seconds: number(r) as u32,
        participants: many(r, 3, person), notable: flag(r), about: text(r, 30), watchers: number(r) as u32,
    }
}
fn screening(r: &mut Rng) -> Screening {
    match r.below(4) {
        0 => Screening::Following { actor: ActorId(number(r) as u32) },
        1 => Screening::Playing { tick: number(r), speed: number(r) as u8 },
        2 => Screening::Ended { why: text(r, 30) },
        _ => Screening::Refused { why: text(r, 30) },
    }
}
fn screen_ask(r: &mut Rng) -> ScreenAsk {
    match r.below(6) {
        0 => ScreenAsk::List,
        1 => ScreenAsk::Watch { key: number(r) },
        2 => ScreenAsk::Follow { actor: ActorId(number(r) as u32) },
        3 => ScreenAsk::Play { speed: number(r) as u8 },
        4 => ScreenAsk::Seek { tick: number(r) },
        _ => ScreenAsk::Stop,
    }
}
fn hash(r: &mut Rng) -> ContentHash { ContentHash([number(r), number(r)]) }
fn node(r: &mut Rng) -> ContentNode {
    ContentNode {
        hash: hash(r), children: many(r, 3, hash),
        compression: if flag(r) { StateCompression::Lz4 } else { StateCompression::None }, bytes: bytes(r, 60),
    }
}

const REQUESTS: u32 = 25;
fn request(r: &mut Rng, kind: u32) -> ControlRequest {
    use ControlRequest::*;
    match kind {
        0 => Register {
            node: NodeInfo {
                region: text(r, 8), url: text(r, 30), peer: endpoint(r),
                build: Build {
                    game: text(r, 12), schema: number(r), protocol: number(r) as u32, commit: some(r, |r| text(r, 40)),
                },
                capacity: number(r) as u32,
            },
            hosting: many(r, 4, |r| (text(r, 20), epoch(r))),
        },
        1 => Heartbeat {
            load: Load { players: number(r) as u32, partitions: number(r) as u32, tick_ms: r.range(-1000.0, 1000.0) },
        },
        2 => Authenticate { auth: auth(r), address: address(r) },
        3 => Characters { account: text(r, 20) },
        4 => CreateCharacter { account: text(r, 20), name: text(r, 20), profile: profile(r), record: record(r) },
        5 => DeleteCharacter { account: text(r, 20), character: number(r) },
        6 => Held { identities: many(r, 5, number) },
        7 => Records {
            writes: many(r, 3, |r| RecordWrite {
                identity: number(r), claim: epoch(r), seq: number(r), record: record(r), profile: some(r, profile),
            }),
        },
        8 => Secure { account: text(r, 20), name: text(r, 20), password: text(r, 30) },
        9 => Claim { account: text(r, 20), character: number(r), origin: origin(r) },
        10 => Release { account: text(r, 20), claim: epoch(r) },
        11 => SayHome { account: text(r, 20), text: text(r, 60) },
        12 => Route {
            identity: number(r), kin: many(r, 3, number), wanted: some(r, |r| text(r, 20)), found: flag(r), settle: flag(r),
        },
        13 => Locate { partition: text(r, 20) },
        14 => Report {
            partitions: many(r, 3, |r| PartitionReport {
                name: text(r, 20), epoch: epoch(r), homes: some(r, |r| many(r, 5, number)),
                listing: some(r, |r| text(r, 30)), vacancies: some(r, |r| some(r, |r| number(r) as u32)),
                present: some(r, |r| number(r) as u32),
            }),
        },
        15 => Listing,
        16 => Place { partition: text(r, 20), level: text(r, 12), seed: number(r), keep: flag(r), origin: origin(r) },
        17 => Found { request: text(r, 20), founder: founder(r), origin: origin(r) },
        18 => Hosted { partition: text(r, 20), epoch: epoch(r) },
        19 => Unhosted { partition: text(r, 20), epoch: epoch(r) },
        20 => Showing { episodes: many(r, 3, shown) },
        21 => Episodes,
        22 => Fleet,
        23 => Reset { operator: text(r, 20), args: text(r, 30) },
        _ => Move { partition: text(r, 20), region: text(r, 8) },
    }
}

const REPLIES: u32 = 17;
fn reply(r: &mut Rng, kind: u32) -> ControlReply {
    use ControlReply::*;
    match kind {
        0 => Ok,
        1 => Error(text(r, 40)),
        2 => Registered { node: NodeId(number(r)), region: region(r), regions: many(r, 3, region) },
        3 => SignedIn(integra_cluster::SignedIn {
            id: number(r), name: text(r, 20), token: text(r, 40), admin: flag(r), provisional: flag(r),
            characters: many(r, 3, kept),
        }),
        4 => Refused { kind: refusal(r), reason: text(r, 40) },
        5 => Characters(many(r, 3, kept)),
        6 => Character(kept(r)),
        7 => Identity(some(r, number)),
        8 => Claimed(integra_cluster::Claimed { claim: epoch(r), record: record(r) }),
        9 => Routed(match r.below(4) {
            0 => integra_cluster::Routed::Seat(location(r)),
            1 => integra_cluster::Routed::Found,
            2 => integra_cluster::Routed::PlaceNeeded(text(r, 40)),
            _ => integra_cluster::Routed::Refused { kind: refusal(r), reason: text(r, 40) },
        }),
        10 => Located(some(r, location)),
        11 => Chartered { spec: spec(r), location: location(r) },
        12 => PlaceNeeded(text(r, 40)),
        13 => Json(text(r, 60)),
        14 => Episodes(many(r, 2, |r| FleetEpisode { node: NodeId(number(r)), peer: endpoint(r), episode: shown(r) })),
        15 => Secured { account: text(r, 20), name: text(r, 20) },
        _ => Unsaid(if flag(r) { self::Unsaid::Unreachable } else { self::Unsaid::Homeless }),
    }
}

const PUSHES: u32 = 6;
fn push(r: &mut Rng, kind: u32) -> ControlPush {
    use ControlPush::*;
    match kind {
        0 => Host { spec: spec(r) },
        1 => Unhost { partition: text(r, 20), to: some(r, location) },
        2 => Kick { account: text(r, 20), claim: epoch(r) },
        3 => Forget { identity: number(r) },
        4 => Reset,
        _ => Heard { to: many(r, 3, |r| (text(r, 20), epoch(r))), from: text(r, 20), text: text(r, 60) },
    }
}

const PEER_REQUESTS: u32 = 7;
fn peer_request(r: &mut Rng, kind: u32) -> PeerRequest {
    use PeerRequest::*;
    match kind {
        0 => Mail { from: text(r, 20), to: text(r, 20), body: bytes(r, 200) },
        1 => Admit {
            to: text(r, 20),
            traveller: Traveller {
                account: text(r, 20), account_id: number(r), token: text(r, 40), admin: flag(r), identity: number(r),
                name: text(r, 20), profile: profile(r), record: record(r), arrival: number(r), origin: origin(r),
                provisional: flag(r),
            },
        },
        2 => Bot { to: text(r, 20), arrival: number(r) },
        3 => Watch { from: endpoint(r), watch: number(r), key: number(r), side: number(r) },
        4 => Screen { from: endpoint(r), watch: number(r), ask: screen_ask(r) },
        5 => Unwatch { from: endpoint(r), watch: number(r) },
        _ => Screened {
            watch: number(r),
            items: many(r, 3, |r| match r.below(5) {
                0 => self::Screened::Content(many(r, 2, node)),
                1 => self::Screened::Signals(bytes(r, 60)),
                2 => self::Screened::State(bytes(r, 60)),
                3 => self::Screened::Message(screening(r)),
                _ => self::Screened::Over(text(r, 30)),
            }),
        },
    }
}

const PEER_REPLIES: u32 = 5;
fn peer_reply(r: &mut Rng, kind: u32) -> PeerReply {
    use PeerReply::*;
    match kind {
        0 => Admitted { ticket: text(r, 40) },
        1 => NotAdmitted(text(r, 40)),
        2 => Watching(screening(r)),
        3 => NotWatching(text(r, 40)),
        _ => Ok,
    }
}

/// `bytes` with a few of them drawn anew, or cut short, or with more at their end.
fn damage(r: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    match r.below(4) {
        0 => out.truncate(r.below(out.len() as u32) as usize),
        1 => out.extend((0..1 + r.below(8)).map(|_| r.below(256) as u8)),
        _ => for _ in 0..1 + r.below(3) {
            let at = r.below(out.len() as u32) as usize;
            out[at] = r.below(256) as u8;
        },
    }
    out
}

/// Folds what messages of each of `kinds` are as bytes, and what is made of them damaged.
fn sweep<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
    name: &str, seed: u64, kinds: u32, make: impl Fn(&mut Rng, u32) -> T,
) {
    let (mut r, mut h, mut taken) = (Rng::seeded(seed), Fnv64::new(), 0);
    for i in 0..kinds * 300 {
        let message = make(&mut r, i % kinds);
        let bytes = encode(&message);
        h.write(&bytes);
        assert_eq!(decode::<T>(&bytes).unwrap(), message);
        for _ in 0..4 {
            match decode::<T>(&damage(&mut r, &bytes)) {
                Ok(read) => { h.write(&encode(&read)); taken += 1; }
                Err(_) => h.write(&[0xEE]),
            }
        }
    }
    println!("{name:<14} {:016x} {taken}", h.finish());
}

pub fn golden() {
    sweep("request", 1, REQUESTS, request);
    sweep("reply", 2, REPLIES, reply);
    sweep("push", 3, PUSHES, push);
    sweep("peer request", 4, PEER_REQUESTS, peer_request);
    sweep("peer reply", 5, PEER_REPLIES, peer_reply);
}
