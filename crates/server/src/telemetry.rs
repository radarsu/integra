//! What the server measures of itself and of every client it plays with, so that each
//! millisecond a round trip or a state's age is made of, and each byte a client is sent, has a
//! named cause (`docs/architecture/network-telemetry.md`).
//!
//! **The tick** ([`Ticks`]): every tick's whole time, split into the simulation (inputs, every
//! partition's step, what the rules sent and moved, episodes, saves) and the replication (on a
//! state tick: the content clients are owed, the views prepared once per partition and every
//! client's view cut from them). Each is a [`Track`]: a histogram since the server started and one
//! of the current window. The views are built by the simulation thread with the worker threads
//! (`integra_host::Views` on the server's `Pool`): what the tick takes is the wall-clock time of
//! each step (`prepare`, `shared`: the sight every side's clients share, `views`), and beside it
//! what the views cost the threads together (`view_work`, what one thread would have taken), the
//! longest a client's view waited for a thread (`view_wait`), and each thread's busy time
//! (`workers`: the simulation thread first; a worker nobody woke reads zero).
//!
//! **Each client** ([`Peer`], shared by the simulation thread, the session's socket reader and its
//! writer):
//!
//! - the link: a WebSocket ping every [`PROBE`] (which a browser answers itself, off its page's
//!   thread), timed from its write to its answer: the round trip of the link alone (`rtt`);
//! - its commands: how long each waited on the server between coming off the socket and the tick
//!   that applied it (`queue`), the worst of those per state (`margin`, and the states whose
//!   ticks found none: `late_states`), and what the authority made of them (applied, repeated
//!   late, stalled, dropped from a full queue: `integra_host::SeatCounts`);
//! - its states: how long each was held from the start of the tick it was built on to its
//!   encoding (`held`), the part of that it waited for the writer once handed over (`writer`),
//!   the encoding (`encode`) and the socket write (`write`); bytes on the wire and
//!   decoded (and of those the bytes the encoder did not have to read: of the sections the view's
//!   cache told unchanged), full states, states coalesced (the writer sending only the newest of those due at
//!   once, or a newer replacing one before the writer took it: `skipped`), and the bytes
//!   the deltas took for each component type (`columns`: which mechanism the bytes are for).
//!
//! Measuring a state costs it no lock, no name and no allocation. The counters are atomics. The
//! simulation thread keeps what it measures of a client's commands to itself ([`CommandTimes`],
//! in the session). The writer adds each state's times and its bytes by column, by the column's
//! place in the snapshot, into its own [`Written`], and hands that to the `Peer` with each link
//! probe (every [`PROBE`]) and when it ends: so a client's histograms and `columns` are up to a
//! probe behind its counters. A column's name is read from a snapshot once for each layout a
//! writer meets (a schema: one a session, as a rule) and joined to its bytes when they are shown.
//!
//! A simulated link's delay (`--sim-latency-ms`) is the link's, never counted as the server's.
//! `GET /api/status` shows every total; the session's recording gets one line of every window
//! ([`TELEMETRY_EVERY`]) in `network.jsonl`.
//!
//! **Each rule**: what the simulation's own time is made of, system by system and level by
//! level, is kept the same way (the same [`Track`]s' histograms, the same windows and writer) by
//! `game::costs`: `rules` in the status, `rules.jsonl` beside `network.jsonl`, and the costliest
//! systems of the slowest partition on a slow tick's line.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use integra_host::{Built, Histogram, SeatCounts};
use integra_protocol::{Cut, Weights};
use serde_json::{Value, json};

/// How often each session's link is probed with a WebSocket ping.
pub const PROBE: Duration = Duration::from_secs(1);
/// How often a line of every window goes into the session's recording, in seconds.
pub const TELEMETRY_EVERY: u64 = 10;
/// How many component types a client's `columns` lists, the heaviest first.
const TOP_COLUMNS: usize = 12;

/// A histogram since the start and one of the current window.
#[derive(Clone, Default)]
pub struct Track {
    pub total: Histogram,
    pub window: Histogram,
}

impl Track {
    pub fn record(&mut self, value: u64) {
        self.total.record(value);
        self.window.record(value);
    }

    pub fn record_duration(&mut self, duration: Duration) {
        self.record(duration.as_micros() as u64);
    }

    /// The window's summary in ms (values in µs), and a new window.
    fn take_window(&mut self) -> Value {
        let summary = self.window.summary(1000.0);
        self.window = Histogram::default();
        summary
    }
}

/// What a tick costs the simulation thread, in µs (see the module docs).
#[derive(Clone, Default)]
pub struct Ticks {
    pub tick: Track,
    pub simulation: Track,
    /// State ticks only: the content owed, the views prepared and every client's view cut...
    pub replication: Track,
    /// ...of which the views prepared, once per partition (`Game::replication`)...
    pub prepare: Track,
    /// ...what their clients share worked out (`ReplicationView::plan`: each side's sight)...
    pub shared: Track,
    /// ...every client's view cut from them, all together (`ReplicationView::snapshot`)...
    pub views: Track,
    /// ...and the content roots taken and what each client is owed of them.
    pub content: Track,
    /// State ticks only, beside the tick: what cutting the views and what the shared work cost
    /// every worker together, the longest a view waited for a worker, and each worker's busy time
    /// (by worker).
    pub view_work: Track,
    pub shared_work: Track,
    pub view_wait: Track,
    pub workers: Vec<Track>,
}

impl Ticks {
    /// A state tick's views, as they were built.
    pub fn views(&mut self, built: &Built) {
        self.prepare.record_duration(built.prepare);
        self.shared.record_duration(built.shared);
        self.views.record_duration(built.views);
        self.view_work.record_duration(built.work);
        self.shared_work.record_duration(built.shared_work);
        self.view_wait.record_duration(built.wait);
        self.workers.resize_with(built.workers.len(), Track::default);
        for (track, &busy) in self.workers.iter_mut().zip(&built.workers) {
            track.record_duration(busy);
        }
    }

    pub fn status(&self) -> Value {
        json!({
            "tick_ms": self.tick.total.summary(1000.0),
            "simulation_ms": self.simulation.total.summary(1000.0),
            "replication_ms": self.replication.total.summary(1000.0),
            "prepare_ms": self.prepare.total.summary(1000.0),
            "shared_ms": self.shared.total.summary(1000.0),
            "views_ms": self.views.total.summary(1000.0),
            "content_ms": self.content.total.summary(1000.0),
            "view_work_ms": self.view_work.total.summary(1000.0),
            "shared_work_ms": self.shared_work.total.summary(1000.0),
            "view_wait_ms": self.view_wait.total.summary(1000.0),
            "view_workers_ms": self.workers.iter().map(|w| w.total.summary(1000.0)).collect::<Vec<_>>(),
        })
    }

    pub fn take_window(&mut self) -> Value {
        json!({
            "tick_ms": self.tick.take_window(),
            "simulation_ms": self.simulation.take_window(),
            "replication_ms": self.replication.take_window(),
            "prepare_ms": self.prepare.take_window(),
            "shared_ms": self.shared.take_window(),
            "views_ms": self.views.take_window(),
            "content_ms": self.content.take_window(),
            "view_work_ms": self.view_work.take_window(),
            "shared_work_ms": self.shared_work.take_window(),
            "view_wait_ms": self.view_wait.take_window(),
            "view_workers_ms": self.workers.iter_mut().map(Track::take_window).collect::<Vec<_>>(),
        })
    }
}

/// One client's link, commands and states, as the server sees them (see the module docs).
#[derive(Default)]
pub struct Peer {
    pub wire_bytes: AtomicU64,
    pub snapshot_bytes: AtomicU64,
    pub states: AtomicU64,
    pub full_states: AtomicU64,
    /// Snapshot bytes the encoder did not read: of sections their marks told unchanged.
    pub unread_bytes: AtomicU64,
    pub coalesced: AtomicU64,
    pub skipped: AtomicU64,
    /// The latest link round trip (`rtt`), µs; 0 before the first.
    pub link_us: AtomicU64,
    pub times: Mutex<PeerTimes>,
}

/// A [`Peer`]'s histograms of its link and its states (µs) and the bytes by component
/// type: what its reader and its writer hand over, about once a second each.
#[derive(Default)]
pub struct PeerTimes {
    pub rtt: Track,
    pub held: Track,
    pub writer: Track,
    pub encode: Track,
    pub write: Track,
    columns: Columns,
    /// What the counters stood at when the last window ended.
    window_start: [u64; 4],
}

/// What the simulation thread measures of a client's commands (µs), its own to keep (the
/// session's: nothing else writes or reads it).
#[derive(Default)]
pub struct CommandTimes {
    pub queue: Track,
    pub margin: Track,
    /// States whose margin was negative: some tick since the state before found no command.
    pub late_states: u64,
}

/// The bytes the states' payloads took for a column, and its bytes in the snapshots.
type Bytes = (f64, u64);

fn sum(a: Bytes, b: Bytes) -> Bytes {
    (a.0 + b.0, a.1 + b.1)
}

/// The bytes of each component type: of the layout the client's states have now by the column's
/// place in it, and of the layouts before by name.
#[derive(Default)]
struct Columns {
    names: Vec<String>,
    totals: Vec<Bytes>,
    earlier: BTreeMap<String, Bytes>,
}

impl Columns {
    /// The states since are of another layout, whose columns are `names`.
    fn layout(&mut self, names: Vec<String>) {
        let totals = std::mem::replace(&mut self.totals, vec![Bytes::default(); names.len()]);
        for (name, bytes) in std::mem::replace(&mut self.names, names).into_iter().zip(totals) {
            let kept = self.earlier.entry(name).or_default();
            *kept = sum(*kept, bytes);
        }
    }

    /// Every component type's bytes, by name.
    fn named(&self) -> BTreeMap<&str, Bytes> {
        let mut named: BTreeMap<&str, Bytes> = self.earlier.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
        for (name, bytes) in self.names.iter().zip(&self.totals) {
            let kept = named.entry(name).or_default();
            *kept = sum(*kept, *bytes);
        }
        named
    }
}

/// What a session's writer measured of the states it wrote since it last handed them to its
/// [`Peer`] ([`Peer::wrote`]): the writer's own, so a state adds to it with plain sums.
#[derive(Default)]
pub struct Written {
    /// Each state's times, µs: held, waiting for the writer, encoding, writing.
    states: Vec<[u32; 4]>,
    /// Each column's bytes, by its place in the layout.
    columns: Vec<Bytes>,
    /// The layout the states are of (`Cut::schema`), and its columns' names if the `Peer` has not
    /// been told of it yet.
    schema: u64,
    names: Option<Vec<String>>,
}

impl Written {
    /// A state went out: its snapshot, where its bytes went, and how long it was held, waited for
    /// the writer, and took to encode and to write.
    pub fn state(&mut self, peer: &Peer, cut: &Cut, weights: &Weights, times: [Duration; 4]) {
        peer.wire_bytes.fetch_add(weights.wire as u64, Ordering::Relaxed);
        peer.snapshot_bytes.fetch_add(weights.snapshot as u64, Ordering::Relaxed);
        peer.unread_bytes.fetch_add(weights.unread as u64, Ordering::Relaxed);
        peer.states.fetch_add(1, Ordering::Relaxed);
        if weights.full {
            peer.full_states.fetch_add(1, Ordering::Relaxed);
        }
        if cut.schema() != self.schema || weights.columns.len() != self.columns.len() {
            // Another layout (the first, as a rule): what was measured of the last goes first.
            peer.wrote(self);
            self.schema = cut.schema();
            self.columns = vec![Bytes::default(); weights.columns.len()];
            self.names = Some(cut.column_names());
        }
        for (total, column) in self.columns.iter_mut().zip(&weights.columns) {
            *total = sum(*total, (column.payload, column.snapshot as u64));
        }
        self.states.push(times.map(|time| time.as_micros().min(u32::MAX as u128) as u32));
    }
}

impl Peer {
    /// Take in what the writer measured since it last said, leaving `written` empty.
    pub fn wrote(&self, written: &mut Written) {
        if written.states.is_empty() && written.names.is_none() {
            return;
        }
        let mut times = self.times.lock().unwrap();
        for [held, writer, encode, write] in written.states.drain(..) {
            times.held.record(held as u64);
            times.writer.record(writer as u64);
            times.encode.record(encode as u64);
            times.write.record(write as u64);
        }
        if let Some(names) = written.names.take() {
            times.columns.layout(names);
        }
        for (total, bytes) in times.columns.totals.iter_mut().zip(&mut written.columns) {
            *total = sum(*total, std::mem::take(bytes));
        }
    }

    /// The link's round trip took `rtt`.
    pub fn probed(&self, rtt: Duration) {
        self.link_us.store(rtt.as_micros().max(1) as u64, Ordering::Relaxed);
        self.times.lock().unwrap().rtt.record_duration(rtt);
    }

    /// The latest link round trip, ms; negative before the first.
    pub fn link_ms(&self) -> f32 {
        match self.link_us.load(Ordering::Relaxed) {
            0 => -1.0,
            us => us as f32 / 1000.0,
        }
    }

    fn counters(&self) -> [u64; 4] {
        [&self.wire_bytes, &self.snapshot_bytes, &self.states, &self.coalesced].map(|c| c.load(Ordering::Relaxed))
    }

    /// Everything since the client connected `seconds` ago, with what the simulation measured
    /// of its commands and what the authority made of them.
    pub fn status(&self, seconds: f64, counts: Option<SeatCounts>, commands: &CommandTimes) -> Value {
        let [wire, snapshot, states, coalesced] = self.counters();
        let times = self.times.lock().unwrap();
        let per_second = |n: u64| if seconds > 0.0 { (n as f64 / seconds).round() } else { 0.0 };
        json!({
            "seconds": (seconds * 10.0).round() / 10.0,
            "wire_bytes": wire,
            "wire_bytes_per_s": per_second(wire),
            "snapshot_bytes_per_s": per_second(snapshot),
            "snapshot_bytes_unread_per_s": per_second(self.unread_bytes.load(Ordering::Relaxed)),
            "states": states,
            "full_states": self.full_states.load(Ordering::Relaxed),
            "coalesced": coalesced,
            "skipped": self.skipped.load(Ordering::Relaxed),
            "rtt_ms": times.rtt.total.summary(1000.0),
            "queue_ms": commands.queue.total.summary(1000.0),
            "margin_ms": commands.margin.total.summary(1000.0),
            "late_states": commands.late_states,
            "held_ms": times.held.total.summary(1000.0),
            "writer_ms": times.writer.total.summary(1000.0),
            "encode_ms": times.encode.total.summary(1000.0),
            "write_ms": times.write.total.summary(1000.0),
            "commands": counts.map(|c| json!({
                "applied": c.applied,
                "late": c.late,
                "stalled": c.stalled,
                "dropped": c.dropped,
            })),
            "columns": top_columns(&times.columns, wire),
        })
    }

    /// The window since the last call, for the recording: its histograms and its counters.
    pub fn take_window(&self, counts: Option<SeatCounts>, commands: &mut CommandTimes) -> Value {
        let now = self.counters();
        let mut times = self.times.lock().unwrap();
        let [wire, snapshot, states, coalesced] = std::array::from_fn(|i| now[i].saturating_sub(times.window_start[i]));
        times.window_start = now;
        json!({
            "wire_bytes": wire,
            "snapshot_bytes": snapshot,
            "states": states,
            "coalesced": coalesced,
            "rtt_ms": times.rtt.take_window(),
            "queue_ms": commands.queue.take_window(),
            "margin_ms": commands.margin.take_window(),
            "held_ms": times.held.take_window(),
            "writer_ms": times.writer.take_window(),
            "encode_ms": times.encode.take_window(),
            "write_ms": times.write.take_window(),
            "commands": counts.map(|c| json!({ "applied": c.applied, "late": c.late, "stalled": c.stalled, "dropped": c.dropped })),
        })
    }
}

/// The heaviest component types by the bytes the payloads took for them, each with its share of
/// those and so of `wire` (estimated: a whole state's payload is compressed as one, and a message
/// has more in it than its payload).
fn top_columns(columns: &Columns, wire: u64) -> Value {
    let columns = columns.named();
    let carried: f64 = columns.values().map(|c| c.0).sum();
    let mut heaviest: Vec<(&str, Bytes)> = columns.into_iter().collect();
    heaviest.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(b.0)));
    let share = |n: f64| if carried == 0.0 { 0.0 } else { (n / carried * 1000.0).round() / 1000.0 };
    Value::Array(
        heaviest
            .into_iter()
            .take(TOP_COLUMNS)
            .map(|(name, (bytes, snapshot))| {
                json!({
                    "component": name,
                    "payload_bytes": bytes.round() as u64,
                    "snapshot_bytes": snapshot,
                    "share": share(bytes),
                    "wire_bytes_estimated": (share(bytes) * wire as f64).round(),
                })
            })
            .collect(),
    )
}
