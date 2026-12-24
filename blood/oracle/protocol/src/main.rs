//! Messages of every kind with drawn contents, encoded, and what decoding them damaged makes of them; input
//! datagrams, content messages, framed streams and simulated links: what `protocol/golden_tests.blood` must
//! reproduce.
use integra_kernel::content::{self, ContentHash, Node};
use integra_kernel::{ActorId, Asked, Participant, Profile, Record, Sent};
use integra_math::{hash::Fnv64, random::Rng};
use integra_protocol::framing::{Frames, frame};
use integra_protocol::link::{Delayed, Schedule, retransmission};
use integra_protocol::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Press { buttons: u32, turn: i16, aim: f32, held: Option<u8> }

fn print(name: &str, h: Fnv64) { println!("{name:<12} {:016x}", h.finish()); }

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
fn short(r: &mut Rng) -> f32 { r.range(-1000.0, 1000.0) }
fn actor(r: &mut Rng) -> ActorId { ActorId(number(r) as u32) }
fn hash_of(r: &mut Rng) -> ContentHash { ContentHash([number(r), number(r)]) }
fn profile(r: &mut Rng) -> Profile {
    let (low, high) = (number(r), number(r));
    let mut raw = [0; 16];
    raw[..8].copy_from_slice(&low.to_le_bytes());
    raw[8..].copy_from_slice(&high.to_le_bytes());
    Profile(raw)
}
fn travel(r: &mut Rng) -> Travel { Travel { held_ms: short(r), link_ms: short(r) } }
fn person(r: &mut Rng) -> Participant {
    Participant { actor: actor(r), identity: number(r), name: text(r, 12), side: number(r) }
}
fn sent(r: &mut Rng) -> Sent<Press> {
    let command = Press { buttons: number(r) as u32, turn: number(r) as i16, aim: short(r), held: some(r, |r| number(r) as u8) };
    let asks = many(r, 2, |r| Asked { serial: number(r) as u32, kind: number(r) as u32, body: bytes(r, 20) });
    Sent { command, asks }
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
fn play(r: &mut Rng) -> Play {
    match r.below(5) {
        0 => Play::Auto,
        1 => Play::Character(number(r)),
        2 => Play::New { name: text(r, 20), profile: profile(r) },
        3 => Play::Delete(number(r)),
        _ => Play::List,
    }
}
fn screen_ask(r: &mut Rng) -> ScreenAsk {
    match r.below(6) {
        0 => ScreenAsk::List,
        1 => ScreenAsk::Watch { key: number(r) },
        2 => ScreenAsk::Follow { actor: actor(r) },
        3 => ScreenAsk::Play { speed: number(r) as u8 },
        4 => ScreenAsk::Seek { tick: number(r) },
        _ => ScreenAsk::Stop,
    }
}
fn client(r: &mut Rng, kind: u32) -> ClientMsg<Press> {
    match kind {
        0 => ClientMsg::Hello {
            protocol: number(r) as u32,
            game: text(r, 12),
            schema: number(r),
            data: number(r),
            auth: auth(r),
            partition: some(r, |r| text(r, 32)),
            play: play(r),
            found: some(r, |r| text(r, 40)),
            state_interval: number(r) as u8,
            known: many(r, 9, hash_of),
        },
        1 => ClientMsg::Input { epoch: number(r) as u8, seq: number(r) as u32, command: sent(r) },
        2 => ClientMsg::Inputs { epoch: number(r) as u8, seq: number(r) as u32, commands: many(r, 5, sent), ack: some(r, number) },
        3 => ClientMsg::Ack { state: number(r) },
        4 => ClientMsg::Ping { client_time: short(r) as f64 },
        5 => ClientMsg::Resync,
        6 => ClientMsg::Op { id: number(r) as u32, tool: text(r, 12), args: text(r, 200) },
        7 => ClientMsg::Say { to: if flag(r) { Audience::Home } else { Audience::Near }, text: text(r, 60) },
        8 => ClientMsg::Screen(screen_ask(r)),
        9 => ClientMsg::Rate { interval: number(r) as u8 },
        _ => ClientMsg::Secure { name: text(r, 20), password: Secret(text(r, 30)) },
    }
}
fn compression(r: &mut Rng) -> StateCompression { if flag(r) { StateCompression::Lz4 } else { StateCompression::None } }
fn character(r: &mut Rng) -> Character {
    Character {
        id: number(r),
        name: text(r, 20),
        profile: profile(r),
        record: Record(bytes(r, 40)),
        home: some(r, |r| text(r, 32)),
        created: number(r),
        played: number(r),
    }
}
fn listed(r: &mut Rng) -> Listed {
    Listed {
        key: number(r),
        partition: text(r, 32),
        live: flag(r),
        began: number(r),
        seconds: number(r) as u32,
        participants: many(r, 3, person),
        notable: flag(r),
        about: text(r, 30),
        watchers: number(r) as u32,
    }
}
fn screening(r: &mut Rng) -> Screening {
    match r.below(6) {
        0 => Screening::Started {
            key: number(r),
            partition: text(r, 32),
            live: flag(r),
            delay_ms: number(r) as u32,
            from: number(r),
            to: some(r, number),
            participants: many(r, 3, person),
            followable: many(r, 4, actor),
        },
        1 => Screening::Following { actor: actor(r) },
        2 => Screening::Playing { tick: number(r), speed: number(r) as u8 },
        3 => Screening::Followable(many(r, 4, actor)),
        4 => Screening::Ended { why: text(r, 30) },
        _ => Screening::Refused { why: text(r, 30) },
    }
}
fn server(r: &mut Rng, kind: u32) -> ServerMsg {
    match kind {
        0 => ServerMsg::Welcome {
            actor: actor(r),
            tick_hz: number(r) as u32,
            account: text(r, 20),
            character: number(r),
            name: text(r, 20),
            token: Secret(text(r, 40)),
            partition: text(r, 32),
            provisional: flag(r),
        },
        1 => ServerMsg::Characters {
            account: text(r, 20),
            token: Secret(text(r, 40)),
            characters: many(r, 3, character),
            max: number(r) as u32,
            why: text(r, 30),
            provisional: flag(r),
        },
        2 => ServerMsg::Moved { actor: actor(r), partition: text(r, 32), epoch: number(r) as u8 },
        3 => ServerMsg::Redirect { url: text(r, 40), ticket: Secret(text(r, 40)), partition: text(r, 32), token: Secret(text(r, 40)) },
        4 => {
            let kinds = [
                Refusal::Incompatible, Refusal::Unauthorized, Refusal::BadName, Refusal::Full,
                Refusal::Replaced, Refusal::Misbehaved, Refusal::SlowLink, Refusal::Oversize,
            ];
            ServerMsg::Refused { kind: kinds[r.below(8) as usize], reason: text(r, 40) }
        }
        5 => ServerMsg::State(StateMsg {
            ack: number(r) as u32,
            asked: number(r) as u32,
            queued: number(r) as u16,
            buffered_ms: short(r),
            travel: travel(r),
            snapshot: bytes(r, 300),
            signals: bytes(r, 40),
        }),
        6 => ServerMsg::Update(StateUpdate {
            id: number(r),
            base: some(r, number),
            ack: number(r) as u32,
            asked: number(r) as u32,
            queued: number(r) as u16,
            buffered_ms: short(r),
            travel: travel(r),
            compression: compression(r),
            payload: bytes(r, 300),
            signals: many(r, 3, |r| Said { state: number(r), bytes: bytes(r, 20) }),
        }),
        7 => ServerMsg::Pong { client_time: short(r) as f64, held_ms: short(r) },
        8 => ServerMsg::Tools { catalog: text(r, 200) },
        9 => ServerMsg::OpResult { id: number(r) as u32, ok: flag(r), tick: number(r), result: text(r, 100) },
        10 => ServerMsg::Content(many(r, 3, |r| ContentNode {
            hash: hash_of(r),
            children: many(r, 3, hash_of),
            compression: compression(r),
            bytes: bytes(r, 100),
        })),
        11 => ServerMsg::PlaceNeeded { account: text(r, 20), character: number(r), token: Secret(text(r, 40)), why: text(r, 30) },
        12 => ServerMsg::Episodes { episodes: many(r, 3, listed), side: some(r, number), why: text(r, 30) },
        13 => ServerMsg::Screening(screening(r)),
        14 => ServerMsg::Watched { watchers: number(r) as u32 },
        15 => ServerMsg::Rate { interval: number(r) as u8 },
        16 => ServerMsg::Secured { account: text(r, 20), name: text(r, 20), token: Secret(text(r, 40)) },
        17 => ServerMsg::NotSecured { why: text(r, 30) },
        18 => ServerMsg::Heard { from: text(r, 20), text: text(r, 60) },
        _ => ServerMsg::Unsaid { why: if flag(r) { Unsaid::Unreachable } else { Unsaid::Homeless } },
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

/// Fold what the message is as bytes, and what is made of it damaged.
fn fold<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(r: &mut Rng, message: &T, h: &mut Fnv64, taken: &mut u32) {
    let bytes = encode(message);
    h.write(&bytes);
    assert_eq!(&decode::<T>(&bytes).unwrap(), message);
    for _ in 0..4 {
        match decode::<T>(&damage(r, &bytes)) {
            Ok(read) => { h.write(&encode(&read)); *taken += 1; }
            Err(_) => h.write(&[0xEE]),
        }
    }
}

fn messages() {
    let mut r = Rng::seeded(1);
    let (mut c, mut s, mut hello) = (Fnv64::new(), Fnv64::new(), Fnv64::new());
    let (mut from_clients, mut from_servers) = (0, 0);
    for i in 0..11 * 400 {
        let message = client(&mut r, i % 11);
        fold(&mut r, &message, &mut c, &mut from_clients);
        hello.write_u64(hello_protocol(&encode(&message)).map_or(1 << 40, u64::from));
    }
    for i in 0..20 * 400 {
        let message = server(&mut r, i % 20);
        fold(&mut r, &message, &mut s, &mut from_servers);
    }
    print("client", c);
    print("server", s);
    print("hello", hello);
    println!("taken        {from_clients} {from_servers}");
}

fn datagrams() {
    let mut r = Rng::seeded(2);
    let mut h = Fnv64::new();
    let (mut packed, mut taken) = (0, 0);
    for _ in 0..1500 {
        let same = r.below(3) > 0;
        let first = sent(&mut r);
        let commands: Vec<Sent<Press>> =
            (0..1 + r.below(24)).map(|_| if same && r.below(5) > 0 { first.clone() } else { sent(&mut r) }).collect();
        let (epoch, seq, ack) = (number(&mut r) as u8, number(&mut r) as u32, some(&mut r, number));
        let bytes = inputs_datagram(epoch, seq, &commands, ack);
        h.write(&bytes);
        packed += u32::from(bytes[0] == 127);
        let whole = decode_client_datagram::<Press>(&bytes).unwrap();
        h.write(&encode(&whole));
        for _ in 0..4 {
            match decode_client_datagram::<Press>(&damage(&mut r, &bytes)) {
                Ok(read) => { h.write(&encode(&read)); taken += 1; }
                Err(_) => h.write(&[0xEE]),
            }
        }
    }
    print("datagrams", h);
    println!("packed       {packed} {taken}");
}

fn contents() {
    let mut r = Rng::seeded(3);
    let mut h = Fnv64::new();
    let mut nodes: Vec<(ContentHash, Node)> = Vec::new();
    for i in 0..300u32 {
        let len = if i % 50 == 0 { 40_000 + r.below(60_000) } else { r.below(3000) };
        let bytes: Vec<u8> = (0..len).map(|k| if i % 3 == 0 { r.below(256) as u8 } else { (k / 7 % (i + 1)) as u8 }).collect();
        let children: Vec<ContentHash> = nodes.iter().rev().take(i as usize % 4).map(|(h, _)| *h).collect();
        let hash = content::hash_of(&children, &bytes);
        nodes.push((hash, Node { bytes: bytes.into(), children: children.into() }));
    }
    for compression in [StateCompression::Lz4, StateCompression::None] {
        for message in content_messages(&nodes, compression) {
            h.write_u64(message.len() as u64);
            h.write(&message);
        }
    }
    print("content", h);
}

fn streams() {
    let mut r = Rng::seeded(4);
    let mut h = Fnv64::new();
    for _ in 0..40 {
        let mut stream = Vec::new();
        for _ in 0..30 { stream.extend(frame(&bytes(&mut r, 400))); }
        let mut frames = Frames::new(300 + r.below(110) as usize);
        let mut at = 0;
        'stream: while at < stream.len() {
            let end = (at + 1 + r.below(200) as usize).min(stream.len());
            frames.push(&stream[at..end]);
            at = end;
            loop {
                match frames.message() {
                    Ok(Some(m)) => { h.write_u64(m.len() as u64); h.write(&m); }
                    Ok(None) => break,
                    Err(e) => { h.write(e.to_string().as_bytes()); break 'stream; }
                }
            }
        }
    }
    print("streams", h);
}

fn links() {
    let mut r = Rng::seeded(5);
    let mut h = Fnv64::new();
    let ns = Duration::from_nanos;
    for seed in 0..60 {
        let (latency, jitter) = (ns(r.below(300_000_000) as u64), ns(number(&mut r) >> 30));
        let resend = retransmission(latency, jitter);
        h.write_u64(resend.as_nanos() as u64);
        let mut way = Delayed::new(Schedule::<Duration>::new(latency, jitter, seed).with_loss(r.range(-5.0, 40.0), resend));
        let mut now = ns(0);
        for i in 0..200u64 {
            now += ns(r.below(40_000_000) as u64);
            way.push(i, r.below(9000) as usize, now);
            while let Some((at, item)) = way.pop_due(now) { h.write_u64(at.as_nanos() as u64); h.write_u64(item); }
        }
        h.write_u64(way.len() as u64);
        h.write_u64(way.next_due().map_or(0, |at| at.as_nanos() as u64));
    }
    print("links", h);
}

/// What the compressor writes of bytes of every length and kind, one table after another's.
fn blocks() {
    let mut r = Rng::seeded(6);
    let mut h = Fnv64::new();
    for i in 0..600u32 {
        let most = [40, 400, 5000, 70_000][(i % 4) as usize];
        let len = if i % 40 == 3 { 65_520 + r.below(40) } else { r.below(most) };
        let (kinds, run) = (1 + r.below(256), 1 + r.below(12));
        let mut last = 0;
        let bytes: Vec<u8> = (0..len).map(|_| { if r.below(run) == 0 { last = r.below(kinds) as u8 } last }).collect();
        h.write(&lz4_flex::block::compress(&bytes));
    }
    print("blocks", h);
}

fn names() {
    let mut r = Rng::seeded(7);
    let mut h = Fnv64::new();
    for _ in 0..4000 {
        let name = text(&mut r, 25).replace(' ', "x");
        h.write(check_name(&name).err().unwrap_or_default().as_bytes());
        h.write(check_password(&name).err().unwrap_or_default().as_bytes());
    }
    print("names", h);
}

fn main() {
    messages();
    datagrams();
    contents();
    streams();
    links();
    blocks();
    names();
}
