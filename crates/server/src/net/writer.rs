//! The socket writer: content and states in order, coalesced, delta-encoded, judged on progress.
//!
//! A write must make progress, not finish within a fixed time: each frame may take
//! [`SLOW_LINK_GRACE`] plus its size at [`MIN_LINK_BYTES_PER_SEC`] (content goes in small frames,
//! `MAX_CONTENT_MESSAGE`, so a joining client on a slow link shows progress frame by frame). A
//! connection that takes nothing for longer is ended as [`Refusal::SlowLink`]. What the writer
//! sees of the link (states it dropped for newer ones, state writes that took longer than
//! [`SLOW_WRITE`]) goes to the simulation thread in the session's [`LinkHealth`], which adapts
//! the session's state rate to it.
//!
//! What it measures of each state and of the link goes into the session's [`Peer`] too
//! (`telemetry`): how long a state waited on the server ([`Travel`], which goes with it), where
//! its bytes went, and the link's round trip, timed with a numbered WebSocket ping every
//! [`PROBE`] ([`Probe`]), which also keeps a silent client's connection alive. A state's times
//! and its bytes by column are the writer's own to add up ([`Written`]: no lock, no name); the
//! `Peer` gets them with each probe and when the writer ends.
//!
//! A state costs the writer one wake-up, one encoding and one write: its snapshot comes as the
//! view's worker cut it ([`Outgoing::cut`], with the marks of its sections: what the encoder
//! tells the unchanged ones by without reading them, `integra_protocol::delta`), is shared with
//! the encoder as its next baseline rather than copied, and goes out as one frame (header and
//! payload in one `send`; `socket`, `webtransport`).
//!
//! Over a WebSocket every frame arrives, in order, so each state's delta references the last
//! state written. Over WebTransport states may be lost or overtaken (each travels on its own), so
//! a delta references the newest state the client acknowledged (`Baseline::Acknowledged`), and
//! the states written after a message (content, a move, a rate) go in order behind it on its
//! stream until the client acknowledges one of them: none can reach the client before what it
//! depends on.
//!
//! What is due is written at once: only what a simulated link holds waits on a timer, so a state
//! taken from the slot on a real link is encoded and written as it is taken, never at the
//! system timer's next tick.

use std::sync::atomic::AtomicU32;

use integra_protocol::{ContentFrames, StateCompression};

use super::*;

/// How long any frame may take before the link counts as stopped, on top of its size at
/// [`MIN_LINK_BYTES_PER_SEC`].
pub(crate) const SLOW_LINK_GRACE: Duration = Duration::from_secs(5);
/// The slowest a link that still plays is expected to take the game's bytes, in bytes a second.
pub(crate) const MIN_LINK_BYTES_PER_SEC: f64 = 4096.0;
/// A state write that takes longer than this strains the link ([`LinkHealth::slow`]).
pub(crate) const SLOW_WRITE: Duration = Duration::from_millis(50);

/// How long a frame of `bytes` may take to be written before the link counts as stopped.
pub(crate) fn write_deadline(bytes: usize) -> Duration {
    SLOW_LINK_GRACE + Duration::from_secs_f64(bytes as f64 / MIN_LINK_BYTES_PER_SEC)
}

/// How a session's link is doing as its writer sees it, read and reset by the simulation thread
/// about once a second (`game`'s rate adaptation).
#[derive(Debug, Default)]
pub struct LinkHealth {
    /// States the simulation published into the session's slot ([`LinkHealth::publish`]).
    pub published: AtomicU32,
    /// States dropped for a newer one before they could be written: replaced in the slot before
    /// the writer took them, or in its queue.
    pub dropped: AtomicU32,
    /// State writes that took longer than [`SLOW_WRITE`].
    pub slow: AtomicU32,
}

impl LinkHealth {
    /// The simulation is publishing a new state into the session's slot.
    pub fn publish(&self) {
        self.published.fetch_add(1, Ordering::Relaxed);
    }
}

/// The link probe a session's writer has out (its number, and when it was written less what a
/// simulated link would have held it both ways), which its reader times when the answer comes.
pub(crate) struct Probe {
    out: Mutex<Option<(u64, Instant)>>,
}

impl Probe {
    pub(crate) fn new() -> Arc<Probe> {
        Arc::new(Probe { out: Mutex::new(None) })
    }

    /// The pong `payload` came back: the round trip of the probe it answers, if it does.
    pub(crate) fn answered(&self, payload: &[u8]) -> Option<Duration> {
        let number = u64::from_le_bytes(payload.try_into().ok()?);
        let (_, at) = self.out.lock().unwrap().take_if(|(out, _)| *out == number)?;
        Some(at.elapsed())
    }
}

/// A message for the writer to send, when due.
enum Reply {
    Message(ServerMsg),
    /// A ping's answer ([`Control::Pong`]), its wait on the server (`held_ms`) measured as it is
    /// written: since `arrived`, less what the simulated link held it, both ways.
    Pong {
        client_time: f64,
        arrived: Instant,
        held: Duration,
    },
}

/// Why the writer stopped: with what the client is to hear (a link too slow), or quietly (the
/// session ended, the socket is gone).
type Stop = Option<String>;

/// What waits for a client's socket, in the order it is to be written.
pub(crate) enum Out {
    /// Content nodes for the states after them (never dropped), and their size in bytes.
    Content(QueuedContent, usize),
    /// A state, when the writer took it from the simulation's slot, and the signals of every tick
    /// since the state queued before it (batches, `Signals::encode`).
    State(Outgoing, Instant, Vec<u8>),
}

impl Out {
    pub(crate) fn size(&self) -> usize {
        match self {
            Out::Content(_, size) => *size,
            Out::State(out, _, signals) => out.cut.snapshot().len() + signals.len(),
        }
    }
}

/// The writer's queue: states and content in order, with the bytes they hold.
#[derive(Default)]
pub(crate) struct Outbox {
    pub(crate) pending: VecDeque<(Instant, Out)>,
    pub(crate) bytes: usize,
    pub(crate) content_bytes: usize,
    pub(crate) states: usize,
}

impl Outbox {
    /// Queue content (to go before every state queued after it). False past the content budget.
    pub(crate) fn content(&mut self, due: Instant, nodes: QueuedContent) -> bool {
        let size = nodes.size;
        self.bytes += size;
        self.content_bytes += size;
        self.pending.push_back((due, Out::Content(nodes, size)));
        self.content_bytes <= MAX_QUEUED_CONTENT
    }

    /// Drop the newest queued state (never content), handing back its signals: they go with the
    /// next state queued. Whatever content it followed still goes out before the next state that
    /// does.
    pub(crate) fn drop_newest_state(&mut self) -> Vec<u8> {
        let Some(i) = self.pending.iter().rposition(|(_, o)| matches!(o, Out::State(..))) else { return Vec::new() };
        let (_, out) = self.pending.remove(i).expect("found");
        self.bytes -= out.size();
        self.states -= 1;
        match out {
            Out::State(_, _, signals) => signals,
            Out::Content(..) => unreachable!("found a state"),
        }
    }

    pub(crate) fn pop(&mut self) -> Option<(Instant, Out)> {
        let (due, out) = self.pending.pop_front()?;
        self.bytes -= out.size();
        match &out {
            Out::Content(_, size) => self.content_bytes -= size,
            Out::State(..) => self.states -= 1,
        }
        Some((due, out))
    }

    /// Queue a state taken from the slot at `picked`, with `signals`, after everything queued
    /// before it.
    pub(crate) fn state(&mut self, due: Instant, state: Outgoing, picked: Instant, signals: Vec<u8>) {
        let out = Out::State(state, picked, signals);
        self.bytes += out.size();
        self.states += 1;
        self.pending.push_back((due, out));
    }

    /// Forget every queued state, and its signals (a move: they are of the place the client
    /// left); content stays, as the client keeps it.
    pub(crate) fn clear_states(&mut self) {
        self.pending.retain(|(_, o)| matches!(o, Out::Content(..)));
        self.bytes = self.content_bytes;
        self.states = 0;
    }
}

/// Everything the writer writes with.
pub(crate) struct Writer<S> {
    pub(crate) sink: S,
    pub(crate) pacer: Pacer,
    /// Each state's delta, against what the client holds.
    pub(crate) encoder: StateEncoder,
    /// The newest state the client acknowledged (`ClientMsg::Ack`).
    pub(crate) acked: Arc<AtomicU64>,
    /// States may be lost or overtaken (WebTransport): deltas reference what the client
    /// acknowledged, and the states after a message go behind it ([`Writer::fence`]).
    pub(crate) unordered: bool,
    /// The first state written after the last message: until the client acknowledges it (or a
    /// later one), states go in order with the messages.
    pub(crate) fence: u64,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) health: Arc<LinkHealth>,
    pub(crate) frames: Arc<ContentFrames>,
    pub(crate) content_sent: Arc<AtomicU64>,
    pub(crate) peer: Arc<Peer>,
    pub(crate) probe: Arc<Probe>,
    /// Where the last state's bytes went...
    pub(crate) weights: Weights,
    /// ...and what the states written since the last probe took and weighed (`Peer::wrote`).
    pub(crate) written: Written,
}

impl<S: Sink<Frame> + Unpin> Writer<S> {
    /// Write one frame within its [`write_deadline`]; how long it took.
    pub(crate) async fn send(&mut self, frame: Frame) -> Result<Duration, Stop> {
        let started = Instant::now();
        let bytes = frame.len();
        if matches!(frame, Frame::Message(_)) {
            self.fence = self.encoder.next_id();
        }
        let Writer { sink, pacer, .. } = self;
        let write = async {
            pacer.carry(bytes).await;
            sink.send(frame).await
        };
        match timeout(write_deadline(bytes), write).await {
            Ok(Ok(())) => Ok(started.elapsed()),
            Ok(Err(_)) => Err(None),
            Err(_) => Err(Some(format!(
                "your connection stopped taking the game's updates (nothing got through for over {} s)",
                write_deadline(bytes).as_secs()
            ))),
        }
    }

    pub(crate) async fn binary(&mut self, bytes: Vec<u8>) -> Result<Duration, Stop> {
        self.send(Frame::Message(bytes)).await
    }

    /// Content nodes, in frames put together from the shared cache.
    pub(crate) async fn content(&mut self, nodes: &QueuedContent) -> Result<(), Stop> {
        for frame in self.frames.messages(&nodes.nodes, StateCompression::Lz4) {
            let size = frame.len() as u64;
            self.binary(frame).await?;
            self.content_sent.fetch_add(size, Ordering::Relaxed);
            self.metrics.content_bytes.fetch_add(size, Ordering::Relaxed);
        }
        Ok(())
    }

    /// A state that newer ones did not replace while it waited, with the signals of every tick
    /// since the last state written: taken from the slot at `picked`, due at `due` (what the
    /// simulated link held it in between is the link's; the rest of its wait since the tick it
    /// was built on started is the server's, [`Travel::held_ms`]).
    pub(crate) async fn state(
        &mut self,
        out: &Outgoing,
        picked: Instant,
        due: Instant,
        signals: &[u8],
    ) -> Result<(), Stop> {
        let linked = due.saturating_duration_since(picked);
        let encoding = Instant::now();
        let held = (encoding - Instant::from_std(out.started)).saturating_sub(linked);
        let waited = (encoding - Instant::from_std(out.handed)).saturating_sub(linked);
        let travel = Travel { held_ms: held.as_secs_f32() * 1000.0, link_ms: self.peer.link_ms() };
        let acked = self.acked.load(Ordering::Relaxed);
        self.encoder.acknowledge(acked);
        let id = self.encoder.next_id();
        let head = Head { travel, ..out.head };
        let bytes = self.encoder.encode_cut(&out.cut, head, signals, Some(&mut self.weights));
        let encoded = Instant::now();
        let ordered = !self.unordered || self.encoder.acknowledged_id() < self.fence;
        let took = self.send(Frame::State { bytes, id, ordered }).await?;
        if took > SLOW_WRITE {
            self.health.slow.fetch_add(1, Ordering::Relaxed);
        }
        self.written.state(&self.peer, &out.cut, &self.weights, [held, waited, encoded - encoding, took]);
        self.metrics.wire_bytes.fetch_add(self.weights.wire as u64, Ordering::Relaxed);
        self.metrics.full_bytes.fetch_add(out.cut.snapshot().len() as u64, Ordering::Relaxed);
        self.metrics.frames.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn coalesced(&self) {
        self.metrics.coalesced.fetch_add(1, Ordering::Relaxed);
        self.peer.coalesced.fetch_add(1, Ordering::Relaxed);
        self.health.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

/// The receiving ends a writer drains.
pub(crate) struct Inlets {
    pub(crate) states: watch::Receiver<Option<Outgoing>>,
    pub(crate) contents: mpsc::Receiver<QueuedContent>,
    pub(crate) signals: mpsc::Receiver<Vec<u8>>,
    pub(crate) controls: mpsc::Receiver<Control>,
    pub(crate) last_words: oneshot::Receiver<Frame>,
}

/// Write a session's socket until it ends; then end the session (with [`Refusal::SlowLink`] if the
/// link stopped taking what was written).
pub(crate) async fn writer<S: Sink<Frame> + Unpin>(
    mut out: Writer<S>,
    inlets: Inlets,
    schedule: Schedule,
    kick: Arc<Kick>,
) {
    let stop = write(&mut out, inlets, schedule).await;
    out.peer.wrote(&mut out.written);
    let _ = timeout(Duration::from_secs(1), out.sink.close()).await;
    match stop {
        Err(Some(why)) => kick.kick(Refusal::SlowLink, why),
        _ => kick.close(),
    }
}

/// How long a writer whose session the simulation let go waits for the session's last words (why
/// it ended, or where to go on): the session hands them over as soon as it hears.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// The simulation let the session go: write what the session says last, if it says it in time.
async fn last_word<S: Sink<Frame> + Unpin>(out: &mut Writer<S>, last_words: &mut oneshot::Receiver<Frame>) {
    if let Ok(Ok(frame)) = timeout(LAST_WORDS, last_words).await {
        let _ = out.send(frame).await;
    }
}

async fn write<S: Sink<Frame> + Unpin>(
    out: &mut Writer<S>,
    inlets: Inlets,
    mut schedule: Schedule,
) -> Result<(), Stop> {
    let Inlets { mut states, mut contents, mut signals, mut controls, mut last_words } = inlets;
    // Signals the simulation sent that wait for the next state queued (`Out::State`).
    let mut carry: Vec<u8> = Vec::new();
    let mut outbox = Outbox::default();
    let mut replies: VecDeque<(Instant, Reply)> = VecDeque::new();
    let mut contents_open = true;
    // A simulated link's delay is the link's: added to the probe's round trip, never the
    // server's.
    let link = schedule.link.link;
    let simulated = Duration::from_secs_f64((2 * link.latency_ms + link.jitter_ms) as f64 / 1000.0);
    // Include any state published between Join and Welcome.
    states.mark_changed();
    let mut probes = interval_at(Instant::now() + PROBE, PROBE);
    probes.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut probed = 0u64;
    let now_or = |due: Option<Instant>| due.unwrap_or_else(Instant::now);
    // The count of states published when the writer last took one: those in between were
    // replaced in the slot before it could.
    let mut taken = out.health.published.load(Ordering::Relaxed);
    loop {
        let wake =
            outbox.pending.front().map(|(at, _)| *at).into_iter().chain(replies.front().map(|(at, _)| *at)).min();
        tokio::select! {
            biased;
            last = &mut last_words => {
                if let Ok(frame) = last {
                    let _ = out.send(frame).await;
                }
                return Ok(());
            }
            _ = probes.tick() => {
                // Answered by the browser itself, off its page's thread (the reader counts the
                // pong as a message, and times it): the link's round trip, and the heartbeat.
                probed += 1;
                out.peer.wrote(&mut out.written);
                *out.probe.out.lock().unwrap() = Some((probed, Instant::now() - simulated));
                out.send(Frame::Probe(probed)).await?;
            }
            control = controls.recv(), if replies.len() < CONTROLS => match control {
                Some(Control::Message(message)) => replies.push_back((now_or(schedule.due(64)), Reply::Message(message))),
                Some(Control::Pong { client_time, arrived, held }) => {
                    let now = Instant::now();
                    let due = schedule.due(64).unwrap_or(now);
                    replies.push_back((due, Reply::Pong { client_time, arrived, held: held + (due - now) }));
                }
                Some(Control::World(message)) => {
                    // What waits of the world the client leaves goes with it.
                    outbox.clear_states();
                    carry.clear();
                    while signals.try_recv().is_ok() {}
                    out.encoder.reset();
                    states.mark_changed();
                    replies.push_back((now_or(schedule.due(64)), Reply::Message(message)));
                }
                Some(Control::Resync) => {
                    out.encoder.reset();
                    states.mark_changed();
                }
                None => {
                    last_word(out, &mut last_words).await;
                    return Ok(());
                }
            },
            _ = until(wake.unwrap_or_else(|| Instant::now() + IDLE)), if wake.is_some() => {
                let now = Instant::now();
                if replies.front().is_some_and(|(due, _)| *due <= now) {
                    let frame = match replies.pop_front().unwrap().1 {
                        Reply::Message(message) => Frame::Message(encode(&message)),
                        Reply::Pong { client_time, arrived, held } => {
                            let held_ms = (now - arrived).saturating_sub(held).as_secs_f32() * 1000.0;
                            Frame::Reply(encode(&ServerMsg::Pong { client_time, held_ms }))
                        }
                    };
                    out.send(frame).await?;
                } else if outbox.pending.front().is_some_and(|(due, _)| *due <= now) {
                    // Everything due: content in order, and of the states only the newest. A
                    // state is only ever dropped for a newer one queued after it, so the content
                    // before a dropped state is written before the state that is sent.
                    // The signals of a state dropped go with the newer one, older first.
                    let mut newest: Option<(Outgoing, Instant, Instant)> = None;
                    let mut said = Vec::new();
                    while outbox.pending.front().is_some_and(|(due, _)| *due <= now) {
                        let (due, queued) = outbox.pop().unwrap();
                        match queued {
                            Out::Content(nodes, _) => out.content(&nodes).await?,
                            Out::State(state, picked, signals) => {
                                said.extend_from_slice(&signals);
                                if newest.replace((state, picked, due)).is_some() {
                                    out.coalesced();
                                }
                            }
                        }
                    }
                    if let Some((state, picked, due)) = newest {
                        out.state(&state, picked, due, &said).await?;
                    }
                }
            }
            nodes = contents.recv(), if contents_open => match nodes {
                Some(nodes) => {
                    let due = now_or(schedule.due(nodes.size));
                    if !outbox.content(due, nodes) {
                        return Err(Some(too_much_content()));
                    }
                }
                None => contents_open = false,
            },
            changed = states.changed() => {
                if changed.is_err() {
                    last_word(out, &mut last_words).await;
                    return Ok(());
                }
                // The content the simulation sent before this state goes first; its signals go
                // with it.
                while let Ok(nodes) = contents.try_recv() {
                    let due = now_or(schedule.due(nodes.size));
                    if !outbox.content(due, nodes) {
                        return Err(Some(too_much_content()));
                    }
                }
                while let Ok(batch) = signals.try_recv() {
                    carry.extend_from_slice(&batch);
                }
                let state = states.borrow_and_update().clone();
                let published = out.health.published.load(Ordering::Relaxed);
                let replaced = published.wrapping_sub(taken).saturating_sub(1);
                taken = published;
                if replaced > 0 {
                    out.metrics.coalesced.fetch_add(replaced as u64, Ordering::Relaxed);
                    out.health.dropped.fetch_add(replaced, Ordering::Relaxed);
                    // Replaced in the slot before the writer could take them, never seen.
                    out.peer.skipped.fetch_add(replaced as u64, Ordering::Relaxed);
                }
                if let Some(state) = state {
                    let size = state.cut.snapshot().len();
                    // Keep the oldest scheduled delivery even when simulated latency exceeds
                    // the buffer budget; otherwise every frame could expire before its due time.
                    // Queued content counts against the budget but is never dropped.
                    while outbox.states > 1
                        && (outbox.states >= MAX_DELAYED_STATES || outbox.bytes + size > MAX_QUEUED_BYTES)
                    {
                        let mut dropped = outbox.drop_newest_state();
                        dropped.append(&mut carry);
                        carry = dropped;
                        out.coalesced();
                    }
                    if outbox.states > 0 && outbox.bytes + size > MAX_QUEUED_BYTES {
                        // Not queued: its signals wait for the next state that is.
                        out.coalesced();
                        continue;
                    }
                    // A state's delta is about one packet: what its chance of a loss is taken on.
                    // One that travels on its own (WebTransport) takes its chances as it goes,
                    // waiting for nothing written before it (`webtransport`). Due now, with
                    // nothing due queued ahead of it, it is written on the loop's next turn, with
                    // no timer between (`until`).
                    let now = Instant::now();
                    let due = if out.unordered { now } else { schedule.due(1).unwrap_or(now) };
                    outbox.state(due, state, now, std::mem::take(&mut carry));
                }
            }
        }
    }
}

/// Wait until `at`: not at all when it has come already. A timer rounds its deadline up to its
/// next tick, and the runtime's next tick is the system timer's (every 15.6 ms on Windows unless
/// raised: `timer_resolution`): what is due now (a state taken from the slot on a link with no
/// delay, a reply) would wait that long for nothing.
async fn until(at: Instant) {
    if at > Instant::now() {
        sleep_until(at).await;
    }
}

fn too_much_content() -> String {
    "your connection could not take the world as fast as it changed (too much of it waits to be sent)".into()
}
