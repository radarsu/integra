//! The wire codec keeps its promises: every delta decodes to exactly the state encoded, whatever
//! changed between two worlds; content messages carry exactly their nodes, however they are
//! framed; the presentation inbox bounds what it keeps without losing control messages.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_kernel::content::{self, ContentHash};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::{Asked, Component, EntityId, Random, Schema, SectionMark, Sent, Shown, ViewCache, World};

use crate::*;

/// Printed (a log's `{:?}`), a message that carries a password, a token or a ticket says so and no
/// more; on the wire each is the text it is.
#[test]
fn no_message_prints_its_secrets() {
    let secret = || Secret("hunter22".into());
    let text = String::new;
    let asked: ClientMsg<u8> = ClientMsg::Secure { name: "ann".into(), password: secret() };
    let told = [
        ServerMsg::Welcome {
            actor: ActorId(1),
            tick_hz: 30,
            account: text(),
            character: 1,
            name: text(),
            token: secret(),
            partition: text(),
            provisional: false,
        },
        ServerMsg::Characters {
            account: text(),
            token: secret(),
            characters: Vec::new(),
            max: 1,
            why: text(),
            provisional: false,
        },
        ServerMsg::Redirect { url: text(), ticket: secret(), partition: text(), token: secret() },
        ServerMsg::PlaceNeeded { account: text(), character: 1, token: secret(), why: text() },
        ServerMsg::Secured { account: text(), name: text(), token: secret() },
    ];
    assert_eq!(format!("{asked:?}"), "Secure { name: \"ann\", password: … }");
    for message in told {
        let printed = format!("{message:?}");
        assert!(printed.contains('…') && !printed.contains("hunter22"), "{printed}");
    }
    assert_eq!(encode(&secret()), encode(&"hunter22"));
}

#[test]
fn input_packets_are_independent_bounded_and_lossless() {
    let asked = Asked { serial: 9, kind: 1, body: vec![7; 5] };
    let commands = vec![Sent { command: [42u8; 24], asks: vec![asked] }; INPUT_REDUNDANCY];
    for (epoch, seq, ack) in [(255, u32::MAX, Some(u64::MAX)), (0, 100, None)] {
        let packet = inputs_datagram(epoch, seq, &commands, ack);
        let expected = ClientMsg::Inputs { epoch, seq, commands: commands.clone(), ack };
        assert_eq!(packet[0], PACKED_INPUTS);
        assert!(packet.len() < encode(&expected).len());
        assert_eq!(decode_client_datagram(&packet).unwrap(), expected);
    }

    let small = ClientMsg::Inputs { epoch: 0, seq: 1, commands: vec![Sent::from(13u8)], ack: None };
    assert_eq!(inputs_datagram(0, 1, &[Sent::from(13u8)], None), encode(&small));
    for plain in [small, ClientMsg::Ack { state: 42 }] {
        assert_eq!(decode_client_datagram(&encode(&plain)).unwrap(), plain);
    }
    let distinct = vec![Sent::from((0u8..100).collect::<Vec<_>>())];
    let packet = inputs_datagram(3, 5, &distinct, None);
    assert_eq!(packet, encode(&ClientMsg::Inputs { epoch: 3, seq: 5, commands: distinct, ack: None }));

    let packed = |plain: &[u8]| {
        let mut packet = vec![PACKED_INPUTS];
        packet.extend(lz4_flex::block::compress(plain));
        packet
    };
    assert!(decode_client_datagram::<u8>(&packed(&vec![0; MAX_CLIENT_DATAGRAM + 1])).is_err());
    assert!(decode_client_datagram::<u8>(&packed(&encode(&ClientMsg::<u8>::Resync))).is_err());
    assert!(decode_client_datagram::<u8>(&[PACKED_INPUTS]).is_err());
    assert!(decode_client_datagram::<u8>(&vec![0; MAX_CLIENT_DATAGRAM + 1]).is_err());
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct A(u32);
impl Component for A {
    const NAME: &'static str = "test.A";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct B([u64; 3]);
impl Component for B {
    const NAME: &'static str = "test.B";
}

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<A>(integra_kernel::View::Always)
            .component::<B>(integra_kernel::View::Always)
            .build(),
    )
}

/// A random change to `world`: spawns, despawns, inserts and removals, few or many.
fn change(world: &mut World, alive: &mut Vec<EntityId>, rng: &mut Random) {
    for _ in 0..rng.below(40) {
        match rng.below(8) {
            0..=1 => {
                let e = world.spawn();
                world.insert(e, A(rng.below(100)));
                alive.push(e);
            }
            2 if !alive.is_empty() => {
                let e = alive.remove(rng.below(alive.len() as u32) as usize);
                world.despawn(e);
            }
            3..=5 if !alive.is_empty() => {
                let e = alive[rng.below(alive.len() as u32) as usize];
                world.insert(e, B([rng.next_u64(), 7, rng.below(3) as u64]));
            }
            6 if !alive.is_empty() => {
                let e = alive[rng.below(alive.len() as u32) as usize];
                world.remove::<B>(e);
            }
            _ if !alive.is_empty() => {
                let e = alive[rng.below(alive.len() as u32) as usize];
                world.insert(e, A(rng.below(5)));
            }
            _ => {}
        }
    }
}

fn state(snapshot: Vec<u8>, ack: u32) -> StateMsg {
    StateMsg {
        ack,
        asked: 0,
        queued: 2,
        buffered_ms: 3.5,
        travel: Travel { held_ms: 1.5, link_ms: ack as f32 },
        snapshot,
        signals: vec![ack as u8; 5],
    }
}

/// Encode a stream of states and decode it: every one comes out as it went in.
fn round_trip(states: &[StateMsg]) -> Vec<StateUpdate> {
    let mut encoder = StateEncoder::default();
    let mut decoder = StateDecoder::default();
    let mut updates = Vec::new();
    for sent in states {
        let bytes = encoder.encode(sent, sent.travel);
        let ServerMsg::Update(update) = decode::<ServerMsg>(&bytes).unwrap() else { panic!("an update") };
        updates.push(update.clone());
        let ServerMsg::State(got) = decoder.decode(ServerMsg::Update(update)).unwrap() else { panic!("a state") };
        assert_eq!(&got, sent);
    }
    updates
}

#[test]
fn deltas_of_random_worlds_decode_to_the_states_encoded() {
    let mut rng = Random::seeded(7);
    for round in 0..40 {
        let mut world = World::new(schema());
        let mut alive = Vec::new();
        let mut states = Vec::new();
        for tick in 0..30 {
            change(&mut world, &mut alive, &mut rng);
            states.push(state(world.snapshot().into_bytes(), tick));
        }
        let updates = round_trip(&states);
        assert!(updates[0].base.is_none(), "round {round}: the first state is full");
    }
}

#[test]
fn arbitrary_bytes_go_whole_and_decode_too() {
    let mut rng = Random::seeded(9);
    let mut bytes: Vec<u8> = (0..2000).map(|_| rng.below(256) as u8).collect();
    let mut states = Vec::new();
    for ack in 0..50 {
        for _ in 0..rng.below(20) {
            let at = rng.below(bytes.len() as u32) as usize;
            match rng.below(3) {
                0 => bytes[at] = rng.below(256) as u8,
                1 => bytes.insert(at, rng.below(256) as u8),
                _ => _ = bytes.remove(at),
            }
        }
        states.push(state(bytes.clone(), ack));
    }
    assert!(round_trip(&states).iter().all(|update| update.base.is_none()));
}

#[test]
fn only_the_first_state_and_a_reset_are_full() {
    let mut world = World::new(schema());
    let mut alive = Vec::new();
    let mut rng = Random::seeded(3);
    for _ in 0..50 {
        let e = world.spawn();
        world.insert(e, B([1, 2, 3]));
        alive.push(e);
    }
    let mut encoder = StateEncoder::default();
    let mut full = Vec::new();
    for i in 0..400 {
        if i == 300 {
            encoder.reset();
        }
        let e = alive[rng.below(alive.len() as u32) as usize];
        world.insert(e, A(i));
        let ServerMsg::Update(update) = decode::<ServerMsg>(&encoder.encode(&state(world.snapshot().into_bytes(), 0), Travel::default())).unwrap()
        else {
            panic!("an update")
        };
        if update.base.is_none() {
            full.push(i);
        }
    }
    assert_eq!(full, [0, 300], "no periodic keyframes: TCP keeps the baseline");
}

#[test]
fn a_delta_without_its_baseline_is_refused_until_a_full_state() {
    let mut world = World::new(schema());
    let mut alive = Vec::new();
    let mut rng = Random::seeded(5);
    let mut encoder = StateEncoder::default();
    let mut updates = Vec::new();
    for ack in 0..4 {
        change(&mut world, &mut alive, &mut rng);
        updates.push(decode::<ServerMsg>(&encoder.encode(&state(world.snapshot().into_bytes(), ack), Travel::default())).unwrap());
    }
    let mut decoder = StateDecoder::default();
    assert!(decoder.decode(updates[0].clone()).is_ok());
    // The second is lost: the third names a baseline the decoder does not have.
    assert!(decoder.decode(updates[2].clone()).is_err());
    assert!(decoder.decode(updates[3].clone()).is_err(), "the baseline stays invalid");
    encoder.reset();
    let full = decode::<ServerMsg>(&encoder.encode(&state(world.snapshot().into_bytes(), 9), Travel::default())).unwrap();
    assert!(matches!(decoder.decode(full), Ok(ServerMsg::State(s)) if s.ack == 9));
}

#[test]
fn a_client_asks_for_one_whole_state_however_many_deltas_fail() {
    let mut world = World::new(schema());
    let mut alive = Vec::new();
    let mut rng = Random::seeded(6);
    let mut encoder = StateEncoder::default();
    let mut updates = Vec::new();
    for ack in 0..5 {
        change(&mut world, &mut alive, &mut rng);
        updates
            .push(decode::<ServerMsg>(&encoder.encode(&state(world.snapshot().into_bytes(), ack), Travel::default())));
    }
    let mut inbound = Inbound::default();
    assert!(matches!(inbound.take(updates[0].clone()), Taken::Message(ServerMsg::State(_))));
    // The second is lost: the deltas after it cannot apply, and only the first failure asks.
    assert!(matches!(inbound.take(updates[2].clone()), Taken::Failed { resync: true, .. }));
    assert!(matches!(inbound.take(updates[3].clone()), Taken::Failed { resync: false, .. }));
    assert!(matches!(inbound.take(Err(DecodeError("garbled".into()))), Taken::Failed { resync: false, .. }));
    encoder.reset();
    let full = decode::<ServerMsg>(&encoder.encode(&state(world.snapshot().into_bytes(), 9), Travel::default()));
    assert!(matches!(inbound.take(full), Taken::Message(ServerMsg::State(s)) if s.ack == 9));
    assert_eq!(inbound.newest(), Some(6));
    // A whole state came: the next failure asks again.
    assert!(matches!(inbound.take(Err(DecodeError("garbled".into()))), Taken::Failed { resync: true, .. }));
}

#[test]
fn a_content_node_is_bounded_before_it_is_inflated_and_checked_against_its_name() {
    let bytes = vec![7u8; 4096];
    let hash = content::hash_of(&[], &bytes);
    let node = content::Node { bytes: bytes.clone().into(), children: Vec::new().into() };
    let sent = ContentNode::of(hash, &node, StateCompression::Lz4);
    assert_eq!(sent.compression, StateCompression::Lz4, "it compresses");
    assert_eq!(sent.node().unwrap().bytes.as_ref(), bytes.as_slice());
    // Compressed bytes past the limit are refused before anything is inflated.
    let oversize = ContentNode { bytes: vec![0; MAX_CONTENT_NODE + 1], ..sent.clone() };
    assert!(oversize.decompressed().unwrap_err().0.contains("too large"));
    // A size header past the limit too.
    let mut lying = sent.clone();
    lying.bytes[..4].copy_from_slice(&(MAX_CONTENT_NODE as u32 + 1).to_le_bytes());
    assert!(lying.decompressed().unwrap_err().0.contains("inflated"));
    // A node that is not what its name says is refused.
    let renamed = ContentNode { hash: ContentHash([3, 4]), ..sent };
    assert!(renamed.node().is_err());
}

#[test]
fn content_frames_carry_every_node_in_order_and_stay_small() {
    let mut rng = Random::seeded(11);
    let mut nodes = Vec::new();
    let mut previous = Vec::new();
    for i in 0..200u32 {
        // Some compress well, some do not; a few are larger than a frame on their own.
        let len = if i % 50 == 0 { 3 * MAX_CONTENT_MESSAGE } else { 64 + rng.below(4000) as usize };
        let bytes: Vec<u8> = if i % 2 == 0 { vec![i as u8; len] } else { (0..len).map(|_| rng.below(256) as u8).collect() };
        let children: Vec<ContentHash> = previous.iter().rev().take(i as usize % 3).copied().collect();
        let hash = content::put(&children, bytes);
        previous.push(hash);
        nodes.push((hash, content::get(hash).unwrap()));
    }
    let frames = ContentFrames::default();
    let messages = frames.messages(&nodes, StateCompression::Lz4);
    let mut got = Vec::new();
    for message in &messages {
        let ServerMsg::Content(batch) = decode::<ServerMsg>(message).unwrap() else { panic!("content") };
        assert!(message.len() <= MAX_CONTENT_MESSAGE || batch.len() == 1, "{} bytes in {}", message.len(), batch.len());
        assert_eq!(receive_content(&batch), Ok(batch.len()));
        got.extend(batch.into_iter().map(|n| n.hash));
    }
    assert_eq!(got, nodes.iter().map(|(h, _)| *h).collect::<Vec<_>>());
    // Made once, shared: a second session's messages are the same bytes, from the cache.
    assert_eq!(frames.len(), nodes.len());
    assert_eq!(frames.messages(&nodes, StateCompression::Lz4), messages);
    assert_eq!(content_messages(&nodes, StateCompression::Lz4), messages);
    frames.retain(|h| h != nodes[0].0);
    assert_eq!(frames.len(), nodes.len() - 1);
}

#[test]
fn the_inbox_keeps_states_bounded_and_control_messages_whole() {
    let mut inbox = StateInbox::default();
    for ack in 0..(MAX_INBOX_STATES as u32 + 10) {
        inbox.push(ServerMsg::State(state(vec![ack as u8], ack)), Arrival { at: ack as f64, wire: 1 }).unwrap();
        if ack == 5 {
            inbox.push(ServerMsg::Pong { client_time: 1.0, held_ms: 0.5 }, Arrival { at: 5.5, wire: 1 }).unwrap();
        }
    }
    inbox.push(ServerMsg::Content(Vec::new()), Arrival::default()).unwrap();
    let drained = inbox.drain();
    let states: Vec<u32> =
        drained.iter().filter_map(|(m, _)| if let ServerMsg::State(s) = m { Some(s.ack) } else { None }).collect();
    assert_eq!(states.len(), MAX_INBOX_STATES, "the oldest states go first");
    assert_eq!(states[0], 10);
    assert!(states.windows(2).all(|w| w[0] < w[1]), "in order");
    assert!(drained.iter().any(|(m, _)| matches!(m, ServerMsg::Pong { .. })), "control messages are kept");
    assert!(!drained.iter().any(|(m, _)| matches!(m, ServerMsg::Content(_))), "content is the decoder's");
    for i in 0..8 {
        inbox.push(ServerMsg::Watched { watchers: i }, Arrival::default()).unwrap();
    }
    assert!(inbox.push(ServerMsg::Watched { watchers: 9 }, Arrival::default()).is_err(), "control messages are bounded");
}

/// Every reader that a client's bytes reach, given messages with bytes changed, cut off and put in.
#[test]
fn whatever_a_client_sends_is_a_message_or_refused() {
    let mut random = Random::seeded(7);
    let sent = |bytes: Vec<u8>| Sent { command: bytes, asks: vec![Asked { serial: 9, kind: 1, body: vec![7; 5] }] };
    let commands: Vec<_> = (0..INPUT_REDUNDANCY as u8).map(|n| sent(vec![n / 4; 24])).collect();
    let whole: [Vec<u8>; 6] = [
        encode(&ClientMsg::<Vec<u8>>::Hello {
            protocol: PROTOCOL_VERSION,
            game: "toy".into(),
            schema: 1,
            data: 2,
            auth: Auth::Enter { name: "ann".into(), password: "hunter22".into() },
            partition: Some("square".into()),
            play: Play::New { name: "ann".into(), profile: Profile([3; Profile::LEN]) },
            found: None,
            state_interval: 3,
            known: vec![ContentHash([5, 6]); 3],
        }),
        encode(&ClientMsg::Input { epoch: 1, seq: 9, command: commands[0].clone() }),
        inputs_datagram(1, 9, &commands, Some(77)),
        inputs_datagram(1, 9, &[sent((0..200).collect())], None),
        encode(&ClientMsg::<Vec<u8>>::Op { id: 1, tool: "spawn".into(), args: "{}".into() }),
        encode(&ClientMsg::<Vec<u8>>::Say { to: Audience::Near, text: "hello".into() }),
    ];
    let (mut read, mut refused) = (0, 0);
    for round in 0..60_000 {
        let mut bytes = whole[round % whole.len()].clone();
        for _ in 0..random.below(4) {
            let at = random.below(bytes.len() as u32) as usize;
            match random.below(4) {
                0 => bytes.truncate(at.max(1)),
                1 => bytes.insert(at, random.below(256) as u8),
                2 => bytes[at] = 0xFF,
                _ => bytes[at] = random.below(256) as u8,
            }
        }
        let _ = hello_protocol(&bytes);
        for message in [decode::<ClientMsg<Vec<u8>>>(&bytes), decode_client_datagram(&bytes)] {
            let Ok(message) = message else {
                refused += 1;
                continue;
            };
            read += 1;
            // Nothing says that it is longer than what came, or than what a datagram may hold.
            assert!(encode(&message).len() <= bytes.len().max(MAX_CLIENT_DATAGRAM), "{message:?}");
        }
        // In pieces, as a stream has them.
        let mut frames = framing::Frames::new(1024);
        for piece in bytes.chunks(1 + round % 7) {
            frames.push(piece);
            match frames.message() {
                Ok(message) => assert!(message.is_none_or(|message| message.len() <= 1024)),
                Err(_) => break,
            }
        }
    }
    assert!(read > 1000 && refused > 1000, "{read} read, {refused} refused");
}

#[test]
fn a_hello_listing_every_known_node_fits_its_limit() {
    let known = vec![ContentHash([u64::MAX, u64::MAX]); MAX_KNOWN_CONTENT];
    let hello = ClientMsg::<u32>::Hello {
        protocol: PROTOCOL_VERSION,
        game: "g".repeat(64),
        schema: u64::MAX,
        data: u64::MAX,
        auth: Auth::Enter { name: "n".repeat(*NAME_LENGTH.end()), password: "p".repeat(*PASSWORD_LENGTH.end()) },
        partition: Some("x".repeat(PARTITION_NAME_LENGTH)),
        play: Play::New {
            name: "c".repeat(*NAME_LENGTH.end()),
            profile: Profile([u8::MAX; Profile::LEN]),
        },
        found: Some("f".repeat(MAX_FOUND_BYTES)),
        state_interval: 4,
        known,
    };
    assert!(encode(&hello).len() <= MAX_HELLO_MESSAGE, "{} bytes", encode(&hello).len());
    assert_eq!(hello_protocol(&encode(&hello)), Some(PROTOCOL_VERSION));
}

/// A link that loses and reorders what it carries: each item sent is lost with `loss` (out of
/// 100), or arrives after a delay of up to `spread` sends.
struct Lossy<T> {
    rng: Random,
    loss: u32,
    spread: u32,
    queue: Vec<(u32, T)>,
    now: u32,
}

impl<T> Lossy<T> {
    fn new(seed: u64, loss: u32, spread: u32) -> Self {
        Lossy { rng: Random::seeded(seed), loss, spread, queue: Vec::new(), now: 0 }
    }

    fn send(&mut self, item: T) {
        if self.rng.below(100) >= self.loss {
            let at = self.now + self.rng.below(self.spread + 1);
            self.queue.push((at, item));
        }
    }

    /// What arrives as the next item is sent, in the order it arrives.
    fn tick(&mut self) -> Vec<T> {
        self.now += 1;
        let now = self.now;
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queue).into_iter().partition(|(at, _)| *at <= now);
        self.queue = rest;
        let mut due = due;
        // Within one tick, any order.
        for i in (1..due.len()).rev() {
            due.swap(i, self.rng.below(i as u32 + 1) as usize);
        }
        due.into_iter().map(|(_, item)| item).collect()
    }
}

/// States over a link that loses and reorders them (WebTransport), acknowledgements back over
/// another: every state decoded is byte for byte the one encoded, a stale one is dropped, never
/// an error, and every signal of a state decoded, or of a state lost before one decoded after it,
/// is handed on exactly once, in order.
#[test]
fn acknowledged_deltas_survive_lost_and_reordered_states() {
    let mut rng = Random::seeded(21);
    for round in 0..12 {
        let mut world = World::new(schema());
        let mut alive = Vec::new();
        let mut encoder = StateEncoder::new(Baseline::Acknowledged);
        let mut decoder = StateDecoder::default();
        let (loss, spread) = [(0, 0), (10, 3), (30, 6), (60, 2)][round % 4];
        let mut down: Lossy<Vec<u8>> = Lossy::new(round as u64, loss, spread);
        let mut up: Lossy<u64> = Lossy::new(100 + round as u64, loss, spread);
        let mut sent: Vec<Vec<u8>> = Vec::new();
        let (mut decoded, mut stale, mut deltas) = (0, 0, 0);
        let mut heard: Vec<u8> = Vec::new();
        let mut newest = 0u64;
        for tick in 0..300u32 {
            change(&mut world, &mut alive, &mut rng);
            for id in up.tick() {
                encoder.acknowledge(id);
            }
            let snapshot = world.snapshot().into_bytes();
            // Each state's signals: one byte, its tick (mod 256), so order and duplicates show.
            let message = StateMsg { signals: vec![tick as u8], ..state(snapshot.clone(), tick) };
            down.send(encoder.encode(&message, Travel::default()));
            sent.push(snapshot);
            for bytes in down.tick() {
                let ServerMsg::Update(update) = decode::<ServerMsg>(&bytes).unwrap() else { panic!("an update") };
                let (id, delta) = (update.id, update.base.is_some());
                match decoder.accept(ServerMsg::Update(update)).unwrap() {
                    Some(ServerMsg::State(got)) => {
                        assert!(id > newest, "round {round}: decoded in order");
                        newest = id;
                        assert_eq!(got.snapshot, sent[id as usize - 1], "round {round}: state {id} is what was sent");
                        heard.extend(&got.signals);
                        decoded += 1;
                        deltas += delta as u32;
                        up.send(decoder.newest().unwrap());
                    }
                    None => stale += 1,
                    Some(other) => panic!("{other:?}"),
                }
            }
        }
        assert!(decoded > 0, "round {round}");
        if loss == 0 && spread == 0 {
            assert_eq!(decoded, 300);
            assert!(deltas >= 290, "round {round}: deltas once acknowledged ({deltas})");
        }
        if spread > 1 {
            assert!(stale > 0, "round {round}: some states came too late");
        }
        // Signals: each at most once, oldest first, and none missing between the first and the
        // last state decoded unless more states than kept went unacknowledged.
        let ticks: Vec<u32> = {
            let mut base = 0u32;
            let mut last = None;
            heard
                .iter()
                .map(|&b| {
                    if last.is_some_and(|l| b < l) {
                        base += 256;
                    }
                    last = Some(b);
                    base + b as u32
                })
                .collect()
        };
        assert!(ticks.windows(2).all(|w| w[0] < w[1]), "round {round}: each signal once, in order");
        if loss <= 10 {
            let span = (ticks.last().unwrap() - ticks[0] + 1) as usize;
            assert_eq!(span, ticks.len(), "round {round}: no signal lost");
        }
    }
}

/// Acknowledgements that come late (or not at all) never make states go whole: the baseline
/// acknowledged stays until a newer one, still kept, is; and the decoder keeps it as long.
#[test]
fn an_acknowledged_baseline_outlives_the_states_kept_after_it() {
    let mut world = World::new(schema());
    let mut alive = Vec::new();
    let mut rng = Random::seeded(8);
    let mut encoder = StateEncoder::new(Baseline::Acknowledged);
    let mut decoder = StateDecoder::default();
    let mut bases = Vec::new();
    let decode_one = |encoder: &mut StateEncoder, decoder: &mut StateDecoder, world: &World, tick: u32| {
        let snapshot = world.snapshot().into_bytes();
        let bytes = encoder.encode(&state(snapshot.clone(), tick), Travel::default());
        let ServerMsg::Update(update) = decode::<ServerMsg>(&bytes).unwrap() else { panic!("an update") };
        let (id, base) = (update.id, update.base);
        let Some(ServerMsg::State(got)) = decoder.accept(ServerMsg::Update(update)).unwrap() else { panic!("a state") };
        assert_eq!(got.snapshot, snapshot);
        (id, base)
    };
    for tick in 0..(3 * BASELINES as u32) {
        change(&mut world, &mut alive, &mut rng);
        let (id, base) = decode_one(&mut encoder, &mut decoder, &world, tick);
        bases.push(base);
        if tick == 0 {
            encoder.acknowledge(id);
        }
    }
    assert_eq!(bases[0], None, "the first goes whole");
    assert!(bases[1..].iter().all(|b| *b == Some(1)), "every delta against the one acknowledged: {bases:?}");
    // An acknowledgement of a state no longer kept is too late: the baseline stays.
    encoder.acknowledge(2);
    assert_eq!(encoder.acknowledged_id(), 1);
    // One still kept moves it on.
    let newest = 3 * BASELINES as u64;
    encoder.acknowledge(newest);
    assert_eq!(encoder.acknowledged_id(), newest);
    change(&mut world, &mut alive, &mut rng);
    assert_eq!(decode_one(&mut encoder, &mut decoder, &world, 999).1, Some(newest));
    // An acknowledgement of a state never encoded is ignored.
    encoder.acknowledge(10_000);
    assert_eq!(encoder.acknowledged_id(), newest);
}

#[test]
fn framed_messages_come_out_whole_however_the_stream_splits_them() {
    let mut rng = Random::seeded(4);
    let messages: Vec<Vec<u8>> =
        (0..200).map(|i| (0..rng.below(300) as usize).map(|j| (i * 7 + j) as u8).collect()).collect();
    let stream: Vec<u8> = messages.iter().flat_map(|m| framing::frame(m)).collect();
    let mut frames = framing::Frames::new(300);
    let mut got = Vec::new();
    let mut at = 0;
    while at < stream.len() {
        let piece = (1 + rng.below(50) as usize).min(stream.len() - at);
        frames.push(&stream[at..at + piece]);
        at += piece;
        while let Some(message) = frames.message().unwrap() {
            got.push(message);
        }
    }
    assert_eq!(got, messages);
    let mut frames = framing::Frames::new(10);
    frames.push(&framing::frame(&[0; 11]));
    assert!(frames.message().is_err(), "past the limit");
}

/// Two encoders given the same states, one with the marks their maker has of them, one without:
/// the same bytes, and the same account of them.
struct Pair {
    told: StateEncoder,
    reads: StateEncoder,
    told_weights: Weights,
    weights: Weights,
    /// States encoded, and how many went as deltas.
    states: usize,
    deltas: usize,
}

impl Pair {
    fn new(baseline: Baseline, by_entity: bool) -> Pair {
        let weights = Weights { by_entity, ..Default::default() };
        Pair {
            told: StateEncoder::new(baseline),
            reads: StateEncoder::new(baseline),
            told_weights: weights.clone(),
            weights,
            states: 0,
            deltas: 0,
        }
    }

    fn reset(&mut self) {
        self.told.reset();
        self.reads.reset();
    }

    fn acknowledge(&mut self, id: u64) {
        self.told.acknowledge(id);
        self.reads.acknowledge(id);
    }

    /// Encodes `cut` as it is and read from its bytes, and holds them to each other; the bytes.
    fn encode(&mut self, cut: &Arc<Cut>, head: Head, signals: &[u8], what: &str) -> Vec<u8> {
        let told = self.told.encode_cut(cut, head, signals, Some(&mut self.told_weights));
        let read = Arc::new(Cut::new(cut.snapshot().to_vec()));
        let weights = &mut self.weights;
        let is = self.reads.encode_cut(&read, head, signals, Some(weights));
        assert_eq!(is, told, "{what}: marks change nothing of what is written");
        let (a, b) = (&self.weights, &self.told_weights);
        assert_eq!(
            (a.full, a.snapshot, a.payload, a.wire, a.other, &a.columns, &a.entities),
            (b.full, b.snapshot, b.payload, b.wire, b.other, &b.columns, &b.entities),
            "{what}: weights"
        );
        assert_eq!(a.unread, 0, "{what}: with no marks everything is read");
        assert_eq!(cut.column_names().len(), a.columns.len(), "{what}: a name for each column weighed");
        let carried = a.other + a.columns.iter().map(|c| c.payload).sum::<f64>();
        // The zeros a payload ends with are not sent.
        let over = carried - a.payload as f64;
        assert!((-1.0..8.0).contains(&over), "{what}: {carried} bytes accounted for of {}", a.payload);
        self.states += 1;
        self.deltas += !a.full as usize;
        is
    }
}

/// The encoder that reads only the sections its marks do not call the same writes, byte for
/// byte, what one that reads every byte writes: over views of changing worlds cut by a
/// `ViewCache`, now and then without its marks; against the last state sent, with states dropped
/// before they were encoded and resets, and against the last one acknowledged over a link that
/// loses and reorders. Every state decodes to the snapshot it was.
#[test]
fn an_encoder_told_what_is_the_same_writes_what_one_that_reads_every_byte_does() {
    let mut rng = Random::seeded(31);
    let mut shared_tokens = 0;
    for round in 0..48u32 {
        let acknowledged = round % 2 == 1;
        let by_entity = round % 8 >= 4;
        // Every cut marked, or now and then one that is not.
        let all_marked = round % 3 != 0;
        let (loss, spread) = [(0, 0), (10, 3), (30, 6), (60, 2)][(round / 2 % 4) as usize];
        let mut world = World::new(schema());
        let mut alive = Vec::new();
        // Some worlds are large: payloads past LZ4's small table, and past what an encoder keeps.
        for _ in 0..[0, 0, 0, 300, 3000, 12000][(round % 6) as usize] {
            let e = world.spawn();
            world.insert(e, B([rng.next_u64(), 1, 2]));
            alive.push(e);
        }
        // A view a `ViewCache` keeps, so its snapshots come with marks.
        let mut hidden: Vec<EntityId> = Vec::new();
        let mut cache = ViewCache::default();
        let baseline = if acknowledged { Baseline::Acknowledged } else { Baseline::Sent };
        let mut pair = Pair::new(baseline, by_entity);
        let mut decoder = StateDecoder::default();
        let mut down: Lossy<(Vec<u8>, Vec<u8>)> = Lossy::new(round as u64, loss, spread);
        let mut up: Lossy<u64> = Lossy::new(500 + round as u64, loss, spread);
        let mut last_marks: Vec<SectionMark> = Vec::new();
        let mut waiting: Vec<u8> = Vec::new();
        for tick in 0..160u32 {
            // Most ticks change little or nothing: one column, the entity list, what is hidden.
            match rng.below(10) {
                0..=2 => {}
                3..=4 if !alive.is_empty() => {
                    let e = alive[rng.below(alive.len() as u32) as usize];
                    world.insert(e, A(rng.below(1000)));
                }
                5 if !alive.is_empty() => {
                    let e = alive[rng.below(alive.len() as u32) as usize];
                    world.insert(e, B([rng.next_u64(), 7, 1]));
                }
                6 if !alive.is_empty() => {
                    let e = alive[rng.below(alive.len() as u32) as usize];
                    match hidden.binary_search(&e) {
                        Ok(at) => drop(hidden.remove(at)),
                        Err(at) => hidden.insert(at, e),
                    }
                }
                7 => alive.push(world.spawn()),
                _ => change(&mut world, &mut alive, &mut rng),
            }
            hidden.retain(|e| alive.contains(e));
            let shown = Shown { hidden: &hidden, ..Shown::default() };
            let snapshot = world.cached_snapshot(&shown, &mut cache).into_bytes();
            let marks = cache.take_marks(&snapshot).expect("a cached view is marked");
            shared_tokens += marks.iter().zip(&last_marks).filter(|(a, b)| a.token == b.token).count();
            last_marks = marks.clone();
            waiting.extend((0..rng.below(4)).map(|i| (tick + i) as u8));
            for id in up.tick() {
                pair.acknowledge(id);
            }
            // A state the writer never encoded (a newer one replaced it): the next delta is
            // against a baseline two or more cuts back.
            if rng.below(4) == 0 {
                continue;
            }
            if rng.below(40) == 0 {
                pair.reset();
            }
            let marked = all_marked || rng.below(2) == 0;
            let cut = Arc::new(if marked { Cut::marked(snapshot.clone(), marks) } else { Cut::new(snapshot.clone()) });
            let head = Head {
                ack: tick,
                asked: 0,
                queued: rng.below(9) as u16,
                buffered_ms: rng.below(100) as f32 / 3.0,
                travel: Travel { held_ms: rng.below(50) as f32 / 7.0, link_ms: tick as f32 },
            };
            let bytes = pair.encode(&cut, head, &waiting, &format!("round {round} tick {tick}"));
            waiting.clear();
            if acknowledged {
                down.send((bytes, snapshot));
                for (bytes, snapshot) in down.tick() {
                    if let Some(ServerMsg::State(got)) = decoder.accept(decode::<ServerMsg>(&bytes).unwrap()).unwrap() {
                        assert_eq!(got.snapshot, snapshot, "round {round} tick {tick}: and it decodes");
                        up.send(decoder.newest().unwrap());
                    }
                }
            } else {
                let ServerMsg::State(got) = decoder.decode(decode::<ServerMsg>(&bytes).unwrap()).unwrap() else {
                    panic!("a state")
                };
                assert_eq!(got.snapshot, snapshot, "round {round} tick {tick}: and it decodes");
            }
        }
        assert!(pair.states > 60, "round {round}: {} states", pair.states);
        if loss < 60 {
            assert!(pair.deltas * 2 > pair.states, "round {round}: {} deltas of {}", pair.deltas, pair.states);
        }
    }
    assert!(shared_tokens > 5000, "the marks said {shared_tokens} sections were the ones before");
}

/// Bytes that are no snapshot, and snapshots cut short or damaged (their lists out of order, rows
/// of entities there are not), decode to what they were.
#[test]
fn what_is_not_a_snapshot_comes_out_as_it_went_in() {
    let mut rng = Random::seeded(41);
    for round in 0..40u32 {
        let mut world = World::new(schema());
        let mut alive = Vec::new();
        let mut pair = Pair::new(Baseline::Sent, true);
        let mut decoder = StateDecoder::default();
        for tick in 0..60u32 {
            change(&mut world, &mut alive, &mut rng);
            let mut snapshot = world.snapshot().into_bytes();
            match rng.below(6) {
                0 => snapshot.truncate(rng.below(snapshot.len() as u32 + 1) as usize),
                1 => {
                    for _ in 0..1 + rng.below(3) {
                        let at = rng.below(snapshot.len() as u32) as usize;
                        snapshot[at] = rng.below(256) as u8;
                    }
                }
                2 => snapshot.extend((0..rng.below(40)).map(|i| i as u8)),
                3 => snapshot = (0..rng.below(600)).map(|_| rng.below(256) as u8).collect(),
                _ => {}
            }
            let cut = Arc::new(Cut::new(snapshot.clone()));
            let bytes = pair.encode(&cut, Head { ack: tick, ..Head::default() }, &[], &format!("round {round} tick {tick}"));
            let ServerMsg::State(got) = decoder.decode(decode::<ServerMsg>(&bytes).unwrap()).unwrap() else {
                panic!("a state")
            };
            assert_eq!(got.snapshot, snapshot);
        }
    }
}

/// Marks that are not of the bytes they came with are not believed: the cut is read instead.
#[test]
fn marks_that_do_not_fit_their_snapshot_are_let_go() {
    let mut world = World::new(schema());
    let mut alive = Vec::new();
    let mut rng = Random::seeded(2);
    change(&mut world, &mut alive, &mut rng);
    change(&mut world, &mut alive, &mut rng);
    let mut cache = ViewCache::default();
    let snapshot = world.cached_snapshot(&Shown::default(), &mut cache).into_bytes();
    let marks = cache.take_marks(&snapshot).unwrap();
    let names: Vec<String> = schema().components().iter().map(|c| c.name.to_string()).collect();
    assert!(names.iter().any(|n| n == A::NAME) && names.iter().any(|n| n == B::NAME));
    assert_eq!(Cut::marked(snapshot.clone(), marks.clone()).columns(), names.len());
    assert_eq!(Cut::marked(snapshot.clone(), marks.clone()).column_names(), names);
    assert_eq!(Cut::new(snapshot.clone()).column_names(), names);
    let mut short = marks.clone();
    short.pop();
    let mut past = marks.clone();
    past.last_mut().unwrap().end += 1;
    let mut unordered = marks.clone();
    unordered[1].end = unordered[0].end;
    for wrong in [Vec::new(), short, past, unordered] {
        let cut = Cut::marked(snapshot.clone(), wrong);
        assert_eq!(cut.column_names(), names, "read from its bytes");
    }
    let cut = Cut::marked(b"not a snapshot".to_vec(), marks);
    assert_eq!((cut.columns(), cut.snapshot()), (0, &b"not a snapshot"[..]));
}

/// An update written from its parts is the message, encoded: whatever it carries.
#[test]
fn an_update_written_from_its_parts_is_the_message_encoded() {
    let mut encoder = StateEncoder::new(Baseline::Acknowledged);
    let mut expected: Vec<Said> = Vec::new();
    for tick in 0..5u32 {
        let snapshot = vec![tick as u8; 20 + tick as usize];
        let signals = vec![tick as u8; tick as usize % 3];
        let head = Head { ack: tick, asked: 0, queued: 7, buffered_ms: 2.5, travel: Travel { held_ms: 0.25, link_ms: 9.0 } };
        let bytes = encoder.encode_cut(&Arc::new(Cut::new(snapshot.clone())), head, &signals, None);
        if !signals.is_empty() {
            expected.push(Said { state: tick as u64 + 1, bytes: signals });
        }
        let message = ServerMsg::Update(StateUpdate {
            id: tick as u64 + 1,
            base: None,
            ack: tick,
            asked: 0,
            queued: 7,
            buffered_ms: 2.5,
            travel: head.travel,
            compression: StateCompression::None,
            payload: snapshot,
            signals: expected.clone(),
        });
        assert_eq!(bytes, encode(&message));
    }
}

/// A canonical snapshot written by hand: a tick, the next id, entities, and columns of values of
/// any size, which no component has to be of.
#[derive(Clone, Default)]
struct Written {
    tick: u64,
    next: u64,
    entities: std::collections::BTreeSet<u64>,
    columns: Vec<(usize, std::collections::BTreeMap<u64, Vec<u8>>)>,
}

impl Written {
    fn bytes(&self) -> Vec<u8> {
        let mut out = b"INTG\x01\0\0\0".to_vec();
        out.extend(0xABCD_u64.to_le_bytes());
        out.extend(3u16.to_le_bytes());
        out.extend(self.tick.to_le_bytes());
        out.extend(self.next.to_le_bytes());
        out.extend((self.entities.len() as u32).to_le_bytes());
        self.entities.iter().for_each(|id| out.extend(id.to_le_bytes()));
        out.extend((self.columns.len() as u32).to_le_bytes());
        for (i, (size, rows)) in self.columns.iter().enumerate() {
            let name = format!("column.{i}");
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(1u32.to_le_bytes());
            out.extend((*size as u32).to_le_bytes());
            out.extend((rows.len() as u32).to_le_bytes());
            rows.keys().for_each(|id| out.extend(id.to_le_bytes()));
            rows.values().for_each(|row| out.extend(row));
        }
        out
    }

    /// One tick on: entities come (new and old ones) and go, rows come and go, words of rows move
    /// a little, jump, or are zeroed.
    fn step(&mut self, rng: &mut Random) {
        self.tick += 1 + rng.below(3) as u64;
        for _ in 0..rng.below(4) {
            let id = if rng.below(4) == 0 { rng.next_u64() >> (1 + rng.below(60)) } else { self.next + rng.below(3) as u64 };
            self.next = self.next.max(id + 1);
            self.entities.insert(id);
        }
        if rng.below(6) == 0 {
            let gone: Vec<u64> = self.entities.iter().copied().filter(|_| rng.below(5) == 0).collect();
            for id in gone {
                self.entities.remove(&id);
                self.columns.iter_mut().for_each(|(_, rows)| _ = rows.remove(&id));
            }
        }
        for (size, rows) in &mut self.columns {
            match rng.below(5) {
                0 => rows.retain(|_, _| rng.below(8) != 0),
                1 => {
                    for &id in &self.entities {
                        if rng.below(6) == 0 {
                            rows.entry(id).or_insert_with(|| (0..*size).map(|_| rng.below(3) as u8).collect());
                        }
                    }
                }
                _ => {}
            }
            for row in rows.values_mut().filter(|_| *size > 0) {
                for _ in 0..rng.below(3) {
                    let at = rng.below(*size as u32) as usize / 4 * 4;
                    let word = at..(at + 4).min(*size);
                    let mut value = [0; 4];
                    value[..word.len()].copy_from_slice(&row[word.clone()]);
                    let was = u32::from_le_bytes(value);
                    let is = match rng.below(4) {
                        0 => 0,
                        1 => rng.next_u64() as u32,
                        2 => was.wrapping_add(rng.below(9)).wrapping_sub(4),
                        _ => was ^ 0x8000_0000,
                    };
                    row[word.clone()].copy_from_slice(&is.to_le_bytes()[..word.len()]);
                }
            }
        }
    }
}

/// Rows of every size (none, less than a word, words and a few bytes, more words than one flag is
/// for), in columns of a few and of many, whatever becomes of them.
#[test]
fn fields_of_every_shape_come_out_as_they_went_in() {
    let mut deltas = 0;
    for seed in 0..30 {
        let mut rng = Random::seeded(900 + seed);
        let mut world = Written { next: 1, ..Written::default() };
        world.columns = [0, 1, 3, 4, 6, 8, 44, 48, 52, 99, 1001].map(|size| (size, Default::default())).to_vec();
        for _ in 0..rng.below(60) {
            world.step(&mut rng);
        }
        let mut pair = Pair::new(Baseline::Sent, false);
        let mut decoder = StateDecoder::default();
        for tick in 0..80 {
            world.step(&mut rng);
            let snapshot = world.bytes();
            let cut = Arc::new(Cut::new(snapshot.clone()));
            assert_eq!(cut.columns(), world.columns.len());
            let bytes = pair.encode(&cut, Head::default(), &[], &format!("seed {seed} tick {tick}"));
            let ServerMsg::State(got) = decoder.decode(decode::<ServerMsg>(&bytes).unwrap()).unwrap() else {
                panic!("a state")
            };
            assert_eq!(got.snapshot, snapshot, "seed {seed} tick {tick}");
        }
        deltas += pair.deltas;
    }
    assert!(deltas > 2000, "{deltas} of 2400 went as deltas");
}

/// Deltas no encoder wrote are refused, or make a state within its limit: never a panic, never a
/// state past what one may hold.
#[test]
fn a_damaged_delta_is_refused_or_bounded() {
    let mut rng = Random::seeded(77);
    let mut world = Written { next: 1, columns: vec![(12, Default::default()), (64, Default::default())], ..Written::default() };
    let mut encoder = StateEncoder::default();
    let mut updates = Vec::new();
    for _ in 0..60 {
        world.step(&mut rng);
        let cut = Arc::new(Cut::new(world.bytes()));
        let bytes = encoder.encode_cut(&cut, Head::default(), &[], None);
        let ServerMsg::Update(update) = decode::<ServerMsg>(&bytes).unwrap() else { panic!("an update") };
        updates.push(update);
    }
    let (mut refused, mut made) = (0, 0);
    for _ in 0..3000 {
        let at = 1 + rng.below(updates.len() as u32 - 1) as usize;
        let mut decoder = StateDecoder::default();
        for update in &updates[updates[..at].iter().rposition(|u| u.base.is_none()).expect("a whole one")..at] {
            decoder.decode(ServerMsg::Update(update.clone())).unwrap();
        }
        let mut damaged = updates[at].clone();
        if damaged.base.is_none() {
            continue;
        }
        let payload = &mut damaged.payload;
        match rng.below(4) {
            0 => payload.truncate(rng.below(payload.len() as u32 + 1) as usize),
            1 => payload.extend((0..1 + rng.below(40)).map(|_| rng.next_u64() as u8)),
            2 => *payload = (0..rng.below(200)).map(|_| rng.next_u64() as u8).collect(),
            _ => {
                for _ in 0..1 + rng.below(4) {
                    if !payload.is_empty() {
                        let at = rng.below(payload.len() as u32) as usize;
                        payload[at] ^= 1 << rng.below(8);
                    }
                }
            }
        }
        match decoder.decode(ServerMsg::Update(damaged)) {
            Ok(ServerMsg::State(state)) => {
                assert!(state.snapshot.len() <= MAX_SNAPSHOT_BYTES);
                made += 1;
            }
            Ok(_) => panic!("a state or nothing"),
            Err(_) => refused += 1,
        }
    }
    assert!(refused > 100 && made > 100, "{refused} refused, {made} made");
}

#[test]
fn a_framed_message_as_long_as_the_limit_comes_out() {
    let mut frames = framing::Frames::new(10);
    frames.push(&framing::frame(&[7; 10]));
    assert_eq!(frames.message().unwrap(), Some(vec![7; 10]));
    assert_eq!(frames.message().unwrap(), None, "nothing more");
}
