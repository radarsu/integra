//! Screenings watched from another node (`integra_cluster::peer`): the **hosting** node runs the
//! screening and relays what it publishes for the remote watcher here ([`relay`]); the
//! **watching** node puts what arrives into the watcher's session ([`Sinks`]), as a screening of
//! its own would.
//!
//! On the hosting node, a remote watcher is a `screenings::Watcher` like any other, whose state
//! slot, content queue and control queue nobody's socket writer drains: the relay task does, in
//! the order the writer would keep (the content a state names first, then its signals, then the
//! state; what the screening tells the watcher as it comes), and sends it to the watching node in
//! [`PeerRequest::Screened`] calls, one at a time ([`MAX_RELAY_BYTES`] of content each at most),
//! waiting for each answer: the link is never flooded, and a slow watcher slows only its own
//! relay. Nothing to send for [`KEEPALIVE`] sends an empty one, so the watching node knows the
//! hosting node is still there. A call that fails ends the watch on the hosting node's side
//! ([`FromFleet::RelayLost`]).
//!
//! On the watching node, each watch has a [`Sink`]: the session's state slot, content queue and
//! control queue, and the gate the simulation thread closes before it fills the slot itself again
//! (checked under its lock before everything it is given). `Screening::Started` goes
//! to the client first, from here, when the hosting node answers that the screening runs; what
//! the relay sends before that answer arrives (the screening may publish first) waits for it,
//! the newest state replacing the one before, at most [`EARLY`] of it. The gate is checked for
//! `Started` too: a client that stopped watching meanwhile has heard `Ended`, or that another
//! screening started, and must hear no `Started` after it. A started sink that hears nothing for
//! [`SILENCE`] is taken to be lost with its node, and the watch ends ([`FromFleet::ScreenOver`]);
//! until then the hosting node has [`WATCH_WAIT`] to answer.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use integra_cluster::{PeerReply, PeerRequest, Screened};
use integra_protocol::{
    ContentNode, DecodeError, Screening, ServerMsg, StateCompression, StateDecoder, StateEncoder, StateMsg, decode,
};
use tokio::sync::{mpsc, watch};

use super::{Fleet, FromFleet};
use crate::game::{ContentOut, Outgoing, QueuedContent, States};
use crate::net::Control;

/// The most content one relayed call carries (the link's frames are bounded).
pub const MAX_RELAY_BYTES: usize = 1 << 20;
/// How long a relay with nothing to send waits before saying it is still there.
pub const KEEPALIVE: Duration = Duration::from_secs(2);
/// How long a watch may hear nothing from the hosting node before it is taken to be lost.
pub const SILENCE: Duration = Duration::from_secs(10);
/// How long the watching node waits for the hosting node to start a screening.
pub const WATCH_WAIT: Duration = Duration::from_secs(15);
/// How much a sink keeps of what arrives before the screening is known to have started.
pub const EARLY: usize = 64;

/// What a screening's output for a remote watcher is drained from, on the hosting node.
pub(crate) struct Relayed {
    pub states: watch::Receiver<Option<Outgoing>>,
    pub content: mpsc::Receiver<QueuedContent>,
    pub signals: mpsc::Receiver<Vec<u8>>,
    pub controls: mpsc::Receiver<Control>,
}

/// Where a remote screening's output goes, on the watching node: into one session.
pub(crate) struct Sink {
    pub session: u64,
    pub states: Arc<States>,
    pub content: ContentOut,
    pub controls: mpsc::Sender<Control>,
    pub gate: Arc<Mutex<bool>>,
    /// The hosting node answered that the screening runs, and the client heard `Started`.
    pub started: bool,
    /// What arrived before that, in order (one state at most, the newest).
    pub early: Vec<Screened<StateMsg>>,
    pub decoder: Arc<Mutex<StateDecoder>>,
    pub heard: Instant,
}

/// Expand every frame, including a state that will be superseded before Started. Only
/// the same watch's decoder is locked while a snapshot is being reconstructed.
fn expand(item: Screened, decoder: &mut StateDecoder) -> Result<Screened<StateMsg>, DecodeError> {
    Ok(match item {
        Screened::State(bytes) => {
            let update @ ServerMsg::Update(_) = decode(&bytes)? else {
                return Err(DecodeError("expected a screening state update".into()));
            };
            let ServerMsg::State(state) = decoder.decode(update)? else { unreachable!("decoded an update") };
            Screened::State(state)
        }
        Screened::Content(nodes) => Screened::Content(nodes),
        Screened::Signals(signals) => Screened::Signals(signals),
        Screened::Message(message) => Screened::Message(message),
        Screened::Over(why) => Screened::Over(why),
    })
}

impl Sink {
    fn receive(&mut self, items: Vec<Screened<StateMsg>>) -> Option<String> {
        for item in items {
            if self.started {
                if let Some(why) = self.deliver(item) {
                    return Some(why);
                }
            } else {
                if matches!(item, Screened::State(_)) {
                    self.early.retain(|early| !matches!(early, Screened::State(_)));
                }
                self.early.push(item);
                if self.early.len() > EARLY {
                    return Some("The screening could not start in time".into());
                }
            }
        }
        None
    }

    /// Put an item into the session, unless the client stopped watching (its gate is held while it is put there): why
    /// the watch is over, if the item says so or the session cannot take it.
    fn deliver(&mut self, item: Screened<StateMsg>) -> Option<String> {
        let open = self.gate.lock().unwrap();
        if !*open && !matches!(item, Screened::Over(_)) {
            return None;
        }
        let failed = match item {
            Screened::Content(nodes) => {
                let batch: Result<Vec<_>, _> = nodes.iter().map(|n| n.node().map(|node| (n.hash, node))).collect();
                match batch {
                    Ok(batch) => self.content.send(batch).is_err(),
                    Err(error) => return Some(format!("The screening sent content that does not read ({error})")),
                }
            }
            Screened::Signals(signals) => self.content.send_signals(signals).is_err(),
            Screened::State(state) => {
                self.states.send_message(state, Instant::now());
                false
            }
            Screened::Message(screening) => {
                self.controls.try_send(Control::Message(ServerMsg::Screening(screening))).is_err()
            }
            Screened::Over(why) => return Some(why),
        };
        if failed {
            return Some("Your connection could not keep up with the screening".to_string());
        }
        None
    }
}

/// The watching node's sinks, by watch.
#[derive(Default)]
pub(crate) struct Sinks {
    sinks: Mutex<HashMap<u64, Sink>>,
}

impl Sinks {
    pub fn insert(&self, watch: u64, sink: Sink) {
        self.sinks.lock().unwrap().insert(watch, sink);
    }

    pub fn remove(&self, watch: u64) -> Option<Sink> {
        self.sinks.lock().unwrap().remove(&watch)
    }

    /// The screening of `watch` runs: its client's states are the episode's from now on
    /// (`Screening::Started`, as a move starts a fresh baseline), then what arrived early. False
    /// if the sink is gone, its gate closed or its client cannot be told (or the watch is over
    /// already).
    pub fn start(&self, watch: u64, started: Screening) -> bool {
        let mut sinks = self.sinks.lock().unwrap();
        let Some(sink) = sinks.get_mut(&watch) else { return false };
        {
            let open = sink.gate.lock().unwrap();
            if !*open {
                return false;
            }
            sink.states.clear();
            if sink.controls.try_send(Control::World(ServerMsg::Screening(started))).is_err() {
                return false;
            }
        }
        sink.started = true;
        sink.heard = Instant::now();
        let early = std::mem::take(&mut sink.early);
        if early.into_iter().any(|item| sink.deliver(item).is_some()) {
            sinks.remove(&watch);
            return false;
        }
        true
    }

    /// Put what the hosting node relayed for `watch` into its session (see the module docs):
    /// the watch's session and why it is over, if it is.
    pub fn screened(&self, watch: u64, items: Vec<Screened>) -> Option<(u64, String)> {
        let decoder = {
            let mut sinks = self.sinks.lock().unwrap();
            let sink = sinks.get_mut(&watch)?;
            sink.heard = Instant::now();
            if items.is_empty() {
                return None;
            }
            Arc::clone(&sink.decoder)
        };
        let decoded: Result<Vec<_>, _> = {
            let mut decoder = decoder.lock().unwrap();
            items.into_iter().map(|item| expand(item, &mut decoder)).collect()
        };
        // A watch may have stopped while its frame was decoded. Watch IDs are never reused.
        let mut sinks = self.sinks.lock().unwrap();
        let sink = sinks.get_mut(&watch)?;
        let session = sink.session;
        let why = match decoded {
            Ok(items) => sink.receive(items)?,
            Err(error) => format!("The screening sent an invalid state ({error})"),
        };
        sinks.remove(&watch);
        Some((session, why))
    }

    /// The started watches that heard nothing for [`SILENCE`]: their sessions, removed.
    pub fn silent(&self) -> Vec<(u64, u64)> {
        let mut sinks = self.sinks.lock().unwrap();
        let lost: Vec<u64> =
            sinks.iter().filter(|(_, s)| s.started && s.heard.elapsed() >= SILENCE).map(|(watch, _)| *watch).collect();
        lost.into_iter().map(|watch| (watch, sinks.remove(&watch).expect("listed above").session)).collect()
    }
}

/// Relay what the screening publishes for remote watcher `rid` (known to the watching node at
/// `peer` as `watch`) until the screening lets the watcher go or the watching node cannot be
/// reached (see the module docs).
pub(crate) async fn relay(fleet: Arc<Fleet>, peer: SocketAddr, watch: u64, rid: u64, mut from: Relayed) {
    let mut pending: Vec<Screened> = Vec::new();
    let mut open = 4u8;
    // The state last sent: the slot holds the newest, which replaces any not taken yet.
    let mut last: Option<Outgoing> = None;
    // Calls are serialized and a failed call ends the relay. The next frame is encoded
    // only after the watching node has answered the call containing its baseline.
    let mut encoder = StateEncoder::default();
    loop {
        let waited = tokio::time::timeout(KEEPALIVE, async {
            tokio::select! {
                changed = from.states.changed() => changed.is_ok(),
                content = from.content.recv() => match content {
                    Some(content) => { pending.push(Screened::Content(nodes_of(content))); true }
                    None => { open = open.saturating_sub(1); false }
                },
                signals = from.signals.recv() => match signals {
                    Some(signals) => { pending.push(Screened::Signals(signals)); true }
                    None => { open = open.saturating_sub(1); false }
                },
                control = from.controls.recv() => match control {
                    Some(control) => { pending.extend(message_of(control)); true }
                    None => { open = open.saturating_sub(1); false }
                },
            }
        })
        .await;
        let _ = waited;
        // Everything else that is there now, in the order the writer keeps: the content a state
        // names, its signals, what the screening says, then the state.
        while let Ok(content) = from.content.try_recv() {
            pending.push(Screened::Content(nodes_of(content)));
        }
        while let Ok(signals) = from.signals.try_recv() {
            pending.push(Screened::Signals(signals));
        }
        while let Ok(control) = from.controls.try_recv() {
            pending.extend(message_of(control));
        }
        let newest = from.states.borrow_and_update().clone();
        if let Some(outgoing) = newest
            && last.as_ref().is_none_or(|sent| !Arc::ptr_eq(&sent.cut, &outgoing.cut))
        {
            pending.push(Screened::State(encoder.encode_cut(&outgoing.cut, outgoing.head, &[], None)));
            last = Some(outgoing);
        }
        let gone = from.states.has_changed().is_err() || open == 0;
        for items in chunks(std::mem::take(&mut pending)) {
            let request = PeerRequest::Screened { watch, items };
            match fleet.peers.call(peer, &request).await {
                Ok(PeerReply::Ok) => {}
                Ok(_) | Err(_) => {
                    fleet.to_sim(FromFleet::RelayLost { rid });
                    return;
                }
            }
        }
        if gone {
            // The screening dropped the watcher: it said why to the simulation, which ends the
            // watch on both sides.
            return;
        }
    }
}

/// A content batch as it travels: as a client is sent it.
fn nodes_of(content: QueuedContent) -> Vec<ContentNode> {
    content.nodes.iter().map(|(hash, node)| ContentNode::of(*hash, node, StateCompression::Lz4)).collect()
}

/// What of a control message travels: what a screening tells its watcher.
fn message_of(control: Control) -> Option<Screened> {
    match control {
        Control::Message(ServerMsg::Screening(screening)) | Control::World(ServerMsg::Screening(screening)) => {
            Some(Screened::Message(screening))
        }
        _ => None,
    }
}

/// `items` in calls of at most [`MAX_RELAY_BYTES`] of content each (one with nothing to send
/// says the relay is still there); a content batch larger than that goes in one call of its own,
/// which the link may refuse.
fn chunks(items: Vec<Screened>) -> Vec<Vec<Screened>> {
    let mut calls = vec![Vec::new()];
    let mut bytes = 0usize;
    for item in items {
        let size = match &item {
            Screened::Content(nodes) => nodes.iter().map(|n| n.bytes.len() + n.children.len() * 16 + 16).sum(),
            Screened::Signals(signals) => signals.len(),
            Screened::State(bytes) => bytes.len(),
            Screened::Message(_) | Screened::Over(_) => 0,
        };
        if bytes + size > MAX_RELAY_BYTES && !calls.last().expect("one").is_empty() {
            calls.push(Vec::new());
            bytes = 0;
        }
        bytes += size;
        calls.last_mut().expect("one").push(item);
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;
    use integra_protocol::{Cut, Head};

    /// What a watching session's connection is sent, and its watch's gate.
    struct Session {
        slot: Arc<States>,
        states: watch::Receiver<Option<Outgoing>>,
        _nodes: mpsc::Receiver<QueuedContent>,
        signals: mpsc::Receiver<Vec<u8>>,
        messages: mpsc::Receiver<Control>,
        gate: Arc<Mutex<bool>>,
    }

    /// Session 8 asks another node for a screening, as watch 1.
    fn watching() -> (Sinks, Session) {
        let (slot, states) = States::channel();
        let slot = Arc::new(slot);
        let (content, _nodes, signals) = ContentOut::channel();
        let (controls, messages) = mpsc::channel(8);
        let gate = Arc::new(Mutex::new(true));
        let sink = Sink {
            session: 8,
            states: slot.clone(),
            content,
            controls,
            gate: gate.clone(),
            started: false,
            early: Vec::new(),
            decoder: Default::default(),
            heard: Instant::now(),
        };
        let sinks = Sinks::default();
        sinks.insert(1, sink);
        (sinks, Session { slot, states, _nodes, signals, messages, gate })
    }

    /// What the hosting node answers once the screening runs.
    fn started() -> Screening {
        Screening::Started {
            key: 1,
            partition: "square".into(),
            live: true,
            delay_ms: 0,
            from: 0,
            to: None,
            participants: vec![],
            followable: vec![],
        }
    }

    #[test]
    fn a_watch_stopped_before_it_started_is_never_said_to_start() {
        let (sinks, mut session) = watching();
        // As the simulation stops it: the gate closed, then its own world's states again.
        *session.gate.lock().unwrap() = false;
        session.slot.send(Head::default(), Arc::new(Cut::new(vec![7])), Instant::now());
        assert!(!sinks.start(1, started()));
        assert!(session.messages.try_recv().is_err(), "it heard `Ended` already");
        assert!(session.states.borrow().is_some(), "its own world's state stays");
    }

    #[test]
    fn a_watch_is_lost_to_silence_only_once_it_started() {
        let (sinks, _session) = watching();
        let silent_for = |time: Duration| {
            sinks.sinks.lock().unwrap().get_mut(&1).unwrap().heard = Instant::now() - time;
            sinks.silent()
        };
        // Asked, and not answered yet: the call to the hosting node says when it is too late.
        const { assert!(WATCH_WAIT.as_secs() > SILENCE.as_secs()) };
        assert_eq!(silent_for(WATCH_WAIT), []);
        assert!(sinks.start(1, started()));
        assert_eq!(sinks.silent(), []);
        assert_eq!(silent_for(SILENCE), [(1, 8)]);
    }

    #[test]
    fn relayed_deltas_survive_startup_coalescing_and_stop_on_a_missing_baseline() {
        let (sinks, session) = watching();
        let Session { states: received, mut signals, mut messages, gate, .. } = session;
        let mut encoder = StateEncoder::default();
        let mut snapshot = vec![0; 1024];
        let mut send_state = |n: u8| {
            snapshot[0] = n;
            let cut = Arc::new(Cut::new(snapshot.clone()));
            let head = Head { ack: n.into(), ..Head::default() };
            let bytes = encoder.encode_cut(&cut, head, &[], None);
            let ServerMsg::Update(update) = decode(&bytes).unwrap() else { panic!("expected update") };
            assert_eq!(update.base, (n > 1).then_some(u64::from(n) - 1));
            Screened::State(bytes)
        };
        for n in 1..=4 {
            assert!(sinks.screened(1, vec![Screened::Signals(vec![n]), send_state(n)]).is_none());
        }
        assert!(received.borrow().is_none());
        assert!(sinks.start(1, started()));
        assert!(matches!(messages.try_recv(), Ok(Control::World(ServerMsg::Screening(msg))) if msg == started()));
        for n in 1..=4 {
            assert_eq!(signals.try_recv().unwrap(), vec![n]);
        }
        let check = |n: u8| {
            let current = received.borrow();
            let outgoing = current.as_ref().unwrap();
            assert_eq!(outgoing.head.ack, u32::from(n));
            assert_eq!(outgoing.cut.snapshot()[0], n);
        };
        check(4);
        assert!(sinks.screened(1, vec![send_state(5)]).is_none());
        check(5);
        *gate.lock().unwrap() = false;
        assert!(sinks.screened(1, vec![Screened::Signals(vec![6]), Screened::Message(started()), send_state(6)]).is_none());
        check(5);
        assert!(signals.try_recv().is_err() && messages.try_recv().is_err(), "it watches no more");
        let _lost = send_state(7);
        let (session, why) = sinks.screened(1, vec![send_state(8)]).unwrap();
        assert_eq!(session, 8);
        assert!(why.contains("missing delta baseline"));
        assert!(sinks.remove(1).is_none());
    }
}
