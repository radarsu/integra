//! The socket writer and the limits keep their promises: content goes out before the states
//! queued after it however states are coalesced, every signal sent goes out with the next state
//! written whatever states were dropped (and none of a place left after a move), a slow link has states dropped (and says so)
//! rather than queued, a link that takes nothing is ended as a slow link, and a client's rate
//! limits refill and forgive.

use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::task::{Context, Poll};

use integra_kernel::content;
use integra_protocol::{ContentFrames, StateDecoder, StateMsg, decode};

use super::*;

/// A socket that keeps what is written, or takes nothing while `stuck`.
#[derive(Clone, Default)]
struct TestSink {
    frames: Arc<Mutex<Vec<Frame>>>,
    stuck: Arc<AtomicBool>,
}

impl Sink<Frame> for TestSink {
    type Error = ();
    fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), ()>> {
        if self.stuck.load(Ordering::Relaxed) { Poll::Pending } else { Poll::Ready(Ok(())) }
    }
    fn start_send(self: Pin<&mut Self>, item: Frame) -> Result<(), ()> {
        self.frames.lock().unwrap().push(item);
        Ok(())
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), ()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), ()>> {
        Poll::Ready(Ok(()))
    }
}

/// What the client made of what was written: content node hashes and state acks, in order.
#[derive(Debug, PartialEq)]
enum Got {
    Content(usize),
    State(u32),
}

/// The signals every state written carried, in order (each test batch is its bytes).
/// A frame's message bytes, if it carries a message.
fn bytes(frame: &Frame) -> Option<&[u8]> {
    match frame {
        Frame::Message(bytes) | Frame::Reply(bytes) | Frame::State { bytes, .. } => Some(bytes),
        Frame::Probe(_) => None,
    }
}

fn signals_of(frames: &[Frame]) -> Vec<u8> {
    let mut decoder = StateDecoder::default();
    let mut all = Vec::new();
    for frame in frames {
        let Some(bytes) = bytes(frame) else { continue };
        if let ServerMsg::State(state) = decoder.decode(decode::<ServerMsg>(bytes).unwrap()).unwrap() {
            all.extend(state.signals);
        }
    }
    all
}

fn read(frames: &[Frame]) -> Vec<Got> {
    let mut decoder = StateDecoder::default();
    let mut got = Vec::new();
    for frame in frames {
        let Some(bytes) = bytes(frame) else { continue };
        match decoder.decode(decode::<ServerMsg>(bytes).unwrap()).unwrap() {
            ServerMsg::Content(nodes) => got.push(Got::Content(nodes.len())),
            ServerMsg::State(state) => got.push(Got::State(state.ack)),
            _ => {}
        }
    }
    got
}

struct Rig {
    sink: TestSink,
    states: States,
    content: ContentOut,
    controls: mpsc::Sender<Control>,
    _last_words: oneshot::Sender<Frame>,
    health: Arc<LinkHealth>,
    kick: Arc<Kick>,
    task: tokio::task::JoinHandle<()>,
}

fn rig(link: SimLink) -> Rig {
    rig_on(link, None)
}

/// A rig whose writer writes as over WebTransport, with what the client acknowledged in `acked`.
fn rig_on(link: SimLink, acked: Option<Arc<AtomicU64>>) -> Rig {
    let unordered = acked.is_some();
    let acked = acked.unwrap_or_default();
    let sink = TestSink::default();
    let (states, state_rx) = States::channel();
    let (content, content_rx, signals_rx) = ContentOut::channel();
    let (controls, control_rx) = mpsc::channel(CONTROLS);
    let (last_words, last_words_rx) = oneshot::channel();
    let health = Arc::new(LinkHealth::default());
    let kick = Kick::new();
    let out = Writer {
        sink: sink.clone(),
        pacer: Pacer::new(link),
        encoder: StateEncoder::new(if unordered { Baseline::Acknowledged } else { Baseline::Sent }),
        acked,
        unordered,
        fence: 0,
        metrics: Arc::new(Metrics::default()),
        health: health.clone(),
        frames: Arc::new(ContentFrames::default()),
        content_sent: content.sent.clone(),
        peer: Arc::new(Peer::default()),
        probe: Probe::new(),
        weights: Weights::default(),
        written: Written::default(),
    };
    let inlets =
        Inlets { states: state_rx, contents: content_rx, signals: signals_rx, controls: control_rx, last_words: last_words_rx };
    let task = tokio::spawn(writer(out, inlets, Schedule::new(link, 1), kick.clone()));
    Rig { sink, states, content, controls, _last_words: last_words, health, kick, task }
}

fn state(ack: u32) -> StateMsg {
    StateMsg {
        ack,
        asked: 0,
        queued: 0,
        buffered_ms: 1.0,
        travel: Travel::default(),
        snapshot: vec![ack as u8; 300],
        signals: Vec::new(),
    }
}

/// The snapshot of an empty world of a hundred entities at tick `tick`, which a delta is shorter than.
pub(crate) fn still_world(tick: u8) -> Vec<u8> {
    let mut snapshot = b"INTG\x01\0\0\0".to_vec();
    snapshot.extend([0; 10]);
    snapshot.extend(u64::from(tick).to_le_bytes());
    snapshot.extend(100u64.to_le_bytes());
    snapshot.extend(100u32.to_le_bytes());
    snapshot.extend((0..100u64).flat_map(u64::to_le_bytes));
    snapshot.extend(0u32.to_le_bytes());
    snapshot
}

/// Publish state `ack` as the simulation does: its signals (one byte, `ack`) first.
fn publish(rig: &Rig, ack: u32) {
    rig.content.send_signals(vec![ack as u8]).unwrap();
    rig.health.publish();
    rig.states.send_message(state(ack), std::time::Instant::now());
}

#[tokio::test(start_paused = true)]
async fn no_signal_is_lost_with_the_states_coalesced_and_none_outlives_a_move() {
    // About 1 KB a second: most states are dropped for newer ones.
    let rig = rig(SimLink { kbps: 8, ..SimLink::default() });
    for ack in 1..=30u32 {
        publish(&rig, ack);
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    tokio::time::sleep(Duration::from_secs(10)).await;
    let frames = rig.sink.frames.lock().unwrap().clone();
    let acks = read(&frames).len();
    assert!(acks < 30, "states were coalesced: {acks} written");
    assert_eq!(signals_of(&frames), (1..=30u8).collect::<Vec<_>>(), "every signal, once, in order");

    // A long way to go: what waits of the place left is dropped with it.
    let rig = self::rig(SimLink { link: Link { latency_ms: 500, jitter_ms: 0 }, ..SimLink::default() });
    publish(&rig, 1);
    tokio::time::sleep(Duration::from_millis(1)).await;
    publish(&rig, 2);
    tokio::time::sleep(Duration::from_millis(1)).await;
    let moved = ServerMsg::Moved { actor: integra_kernel::ActorId(5), partition: "elsewhere".into(), epoch: 1 };
    rig.controls.send(Control::World(moved)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1)).await;
    publish(&rig, 7);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(signals_of(&rig.sink.frames.lock().unwrap()), [7], "only the new place's signals follow the move");
    rig.task.abort();
}

fn nodes(count: usize, seed: u8) -> Vec<(content::ContentHash, content::Node)> {
    (0..count)
        .map(|i| {
            let hash = content::put(&[], vec![seed, i as u8, 7, 7, 7]);
            (hash, content::get(hash).unwrap())
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn content_goes_before_the_states_after_it_and_states_coalesce_on_a_slow_link() {
    // About 1 KB a second: a state's frame takes a few ms to cross, content longer.
    let link = SimLink { kbps: 8, ..SimLink::default() };
    let rig = rig(link);
    for ack in 1..=20u32 {
        if ack % 5 == 0 {
            rig.content.send(nodes(3, ack as u8)).unwrap();
        }
        rig.health.publish();
        rig.states.send_message(state(ack), std::time::Instant::now());
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    tokio::time::sleep(Duration::from_secs(10)).await;
    let got = read(&rig.sink.frames.lock().unwrap());
    let acks: Vec<u32> = got.iter().filter_map(|g| if let Got::State(a) = g { Some(*a) } else { None }).collect();
    assert_eq!(acks.last(), Some(&20), "the newest state is always written: {got:?}");
    assert!(acks.len() < 20, "states queued behind a slow write are coalesced: {got:?}");
    assert!(acks.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(got.iter().filter(|g| matches!(g, Got::Content(_))).count(), 4, "content is never dropped");
    // Each content batch precedes the first state written after it was queued.
    for (i, g) in got.iter().enumerate() {
        if let Got::Content(_) = g {
            let next = got[i + 1..].iter().find_map(|g| if let Got::State(a) = g { Some(*a) } else { None });
            assert!(next.is_some(), "content is followed by a state");
        }
    }
    assert!(rig.health.dropped.load(Ordering::Relaxed) > 0, "the writer says it dropped states");
    rig.task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_link_that_takes_nothing_ends_as_a_slow_link() {
    let rig = rig(SimLink::default());
    rig.states.send_message(state(1), std::time::Instant::now());
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(read(&rig.sink.frames.lock().unwrap()), [Got::State(1)]);
    rig.sink.stuck.store(true, Ordering::Relaxed);
    rig.states.send_message(state(2), std::time::Instant::now());
    // Under the deadline the link is waited for...
    tokio::time::sleep(SLOW_LINK_GRACE - Duration::from_millis(100)).await;
    assert!(!rig.task.is_finished());
    // ...past it the session ends, saying why.
    let kicked = tokio::time::timeout(write_deadline(1000) * 2, rig.kick.kicked()).await.expect("kicked");
    assert!(matches!(kicked, Some(ServerMsg::Refused { kind: Refusal::SlowLink, .. })), "{kicked:?}");
    drop(rig.controls);
}

/// Let the writer run without letting the clock move (the test task never idles, so a paused
/// clock never advances to a timer), until it has written `count` frames or plainly will not.
async fn written_without_a_timer(sink: &TestSink, count: usize) -> usize {
    for _ in 0..100 {
        if sink.frames.lock().unwrap().len() >= count {
            break;
        }
        tokio::task::yield_now().await;
    }
    sink.frames.lock().unwrap().len()
}

#[tokio::test(start_paused = true)]
async fn a_state_due_now_is_written_at_once_not_at_the_timer_s_next_tick() {
    for unordered in [false, true] {
        let rig = rig_on(SimLink::default(), unordered.then(Arc::default));
        // Between two of the timer's ticks: a deadline of now would round up to the next one
        // (on Windows' default timer, up to 15.6 ms away).
        tokio::time::advance(Duration::from_micros(300)).await;
        let at = Instant::now();
        publish(&rig, 1);
        assert_eq!(written_without_a_timer(&rig.sink, 1).await, 1, "written with no timer (unordered: {unordered})");
        // Content and a state together: the content first, then the state, still at once.
        tokio::time::advance(Duration::from_micros(300)).await;
        rig.content.send(nodes(1, 5)).unwrap();
        publish(&rig, 2);
        assert_eq!(written_without_a_timer(&rig.sink, 3).await, 3, "unordered: {unordered}");
        let got = read(&rig.sink.frames.lock().unwrap());
        assert_eq!(got, [Got::State(1), Got::Content(1), Got::State(2)], "unordered: {unordered}");
        assert_eq!(Instant::now() - at, Duration::from_micros(300), "the clock only moved as the test moved it");
        rig.task.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn a_move_drops_the_states_queued_but_keeps_the_content() {
    // A long latency, so everything waits in the outbox.
    let link = SimLink { link: Link { latency_ms: 500, jitter_ms: 0 }, ..SimLink::default() };
    let rig = rig(link);
    rig.states.send_message(state(1), std::time::Instant::now());
    tokio::time::sleep(Duration::from_millis(1)).await;
    rig.content.send(nodes(2, 99)).unwrap();
    rig.states.send_message(state(2), std::time::Instant::now());
    tokio::time::sleep(Duration::from_millis(1)).await;
    let moved = ServerMsg::Moved { actor: integra_kernel::ActorId(5), partition: "elsewhere".into(), epoch: 1 };
    rig.controls.send(Control::World(moved)).await.unwrap();
    rig.states.send_message(state(7), std::time::Instant::now());
    tokio::time::sleep(Duration::from_secs(2)).await;
    let got = read(&rig.sink.frames.lock().unwrap());
    assert_eq!(got, [Got::Content(2), Got::State(7)], "only the new place's state follows the move");
    rig.task.abort();
}

#[test]
fn the_write_deadline_grows_with_the_frame() {
    assert!(write_deadline(0) >= SLOW_LINK_GRACE);
    let big = write_deadline(integra_protocol::MAX_CONTENT_MESSAGE);
    assert!(big > write_deadline(100));
    // A frame of content at the slowest rate that still plays fits its deadline.
    let at_min = Duration::from_secs_f64(integra_protocol::MAX_CONTENT_MESSAGE as f64 / MIN_LINK_BYTES_PER_SEC);
    assert!(big > at_min);
}

#[tokio::test(start_paused = true)]
async fn the_rate_limit_refills_and_strikes_are_forgiven() {
    let mut bucket = Bucket::new(3.0, 10.0);
    assert!((0..3).all(|_| bucket.take()), "a burst of its capacity");
    assert!(!bucket.take());
    tokio::time::advance(Duration::from_millis(100)).await;
    assert!(bucket.take(), "one more after a tenth of a second at 10 a second");
    assert!(!bucket.take());

    let mut strikes = Strikes::new(3, Duration::from_secs(10));
    assert!(!(0..3).any(|_| strikes.strike()));
    assert!(strikes.strike(), "the fourth in the window is one too many");
    let mut strikes = Strikes::new(3, Duration::from_secs(10));
    for _ in 0..10 {
        assert!(!strikes.strike() && !strikes.strike(), "two a window are always forgiven");
        tokio::time::advance(Duration::from_secs(11)).await;
    }
}

#[test]
fn the_content_queue_is_bounded() {
    let (content, _receiver, _signals) = ContentOut::channel();
    let mut sent = 0;
    while content.send(nodes(1, 3)).is_ok() {
        sent += 1;
        assert!(sent < 10_000, "a content queue nobody drains fills");
    }
    assert!(sent > 0);
}

#[test]
fn a_lost_packet_holds_back_what_follows_it() {
    let link = SimLink { link: Link { latency_ms: 100, jitter_ms: 0 }, loss_percent: 100.0, kbps: 0 };
    let mut schedule = Schedule::new(link, 3);
    let start = Instant::now();
    let first = schedule.due(10).unwrap();
    assert!(first - start >= Duration::from_millis(100) + integra_protocol::link::MIN_RETRANSMISSION);
    let second = schedule.due(10).unwrap();
    assert!(second >= first, "order is kept");
    let lossless = SimLink { link: Link { latency_ms: 100, jitter_ms: 0 }, ..SimLink::default() };
    assert!(Schedule::new(lossless, 3).due(10).unwrap() - start < Duration::from_millis(150));
    assert!(Schedule::new(SimLink::default(), 3).due(10).is_none(), "no link, no delay");
}

/// How each state was written: its number, its baseline and whether it went in order with the
/// messages.
fn written(frames: &[Frame]) -> Vec<(u64, Option<u64>, bool)> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            Frame::State { bytes, id, ordered } => match decode::<ServerMsg>(bytes).unwrap() {
                ServerMsg::Update(update) => {
                    assert_eq!(update.id, *id);
                    Some((*id, update.base, *ordered))
                }
                other => panic!("{other:?}"),
            },
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn over_webtransport_states_follow_a_message_until_one_is_acknowledged_and_reference_what_was() {
    let acked = Arc::new(AtomicU64::new(0));
    let rig = rig_on(SimLink::default(), Some(acked.clone()));
    // States alike but for their tick, so each delta is smaller than its state.
    let publish = |rig: &Rig, ack: u32| {
        rig.content.send_signals(vec![ack as u8]).unwrap();
        rig.health.publish();
        rig.states.send_message(StateMsg { snapshot: still_world(ack as u8), ..state(ack) }, std::time::Instant::now());
    };
    publish(&rig, 1);
    tokio::time::sleep(Duration::from_millis(5)).await;
    // Nothing acknowledged: each state goes whole, on its own.
    publish(&rig, 2);
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(written(&rig.sink.frames.lock().unwrap()), [(1, None, false), (2, None, false)]);

    // Content: the states after it go behind it, in order, until one of them is acknowledged.
    rig.content.send(nodes(2, 1)).unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    acked.store(2, Ordering::Relaxed);
    publish(&rig, 3);
    tokio::time::sleep(Duration::from_millis(5)).await;
    publish(&rig, 4);
    tokio::time::sleep(Duration::from_millis(5)).await;
    acked.store(3, Ordering::Relaxed);
    publish(&rig, 5);
    tokio::time::sleep(Duration::from_millis(5)).await;
    let frames = rig.sink.frames.lock().unwrap().clone();
    assert_eq!(
        written(&frames)[2..],
        [(3, Some(2), true), (4, Some(2), true), (5, Some(3), false)],
        "deltas against what was acknowledged; in order until a state after the content was"
    );
    // The content went before the states after it.
    let content = frames.iter().position(|f| matches!(f, Frame::Message(_))).unwrap();
    let third = frames.iter().position(|f| matches!(f, Frame::State { id: 3, .. })).unwrap();
    assert!(content < third);
    // State 4 lost: its signals come with the state after it, which was not acknowledged.
    let mut decoder = StateDecoder::default();
    let mut heard = Vec::new();
    for frame in frames.iter().filter(|f| !matches!(f, Frame::State { id: 4, .. })) {
        if let Some(bytes) = bytes(frame)
            && let Some(ServerMsg::State(state)) = decoder.accept(decode::<ServerMsg>(bytes).unwrap()).unwrap()
        {
            heard.extend(state.signals);
        }
    }
    assert_eq!(heard, [1, 2, 3, 4, 5], "every signal once, a lost state's with the next");
    rig.task.abort();
}

#[test]
fn each_command_carried_again_goes_on_once() {
    let mut newest = Newest::default();
    assert_eq!(newest.fresh(0, 1, 1), 1..=1);
    assert_eq!(newest.fresh(0, 4, 4), 2..=4, "those carried before are not handed on again");
    assert!(newest.fresh(0, 3, 3).is_empty(), "a datagram overtaken by a newer one brings nothing");
    assert_eq!(newest.fresh(0, 9, 4), 6..=9, "lost beyond what is carried: a gap");
    assert_eq!(newest.fresh(1, 2, 2), 1..=2, "a new epoch numbers from 1 again");
    // The client picks the numbers: the top one is a number like any other.
    let mut top = Newest::default();
    assert_eq!(top.fresh(0, u32::MAX, 16), u32::MAX - 15..=u32::MAX);
    assert!(top.fresh(0, u32::MAX, 1).is_empty(), "carried again: nothing new");
    assert!(top.fresh(0, 5, 1).is_empty(), "nothing after the top is new");
}
