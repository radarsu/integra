//! What the flight log says of the link and the netcode every [`EVERY_MS`] (a `net` event), so a
//! round trip and a state's age can be told apart into the link, the server and this client, and
//! the corrections and replays put down to what caused them.
//!
//! Each state is counted as it is taken by a frame ([`Network::state`]): its bytes on the wire and
//! decoded, how long it waited between reaching the page and the frame that took it, and how it
//! travelled as the server measured it (`integra_protocol::Travel`: how long it held the state,
//! and the link's own round trip, which the browser answers off the page's thread). With the
//! game's own ping (`rtt_ms`, which the page times when its callback runs) and how long the server
//! held that ping (`pong_held_ms`), the rest of the round trip is the page's: `page_ms`, the time
//! the pong waited for the page's thread (a long frame). Every reconciliation ([`Network::reconciled`])
//! says how many ticks it replayed, what that cost, and why (what in the state was not what the
//! prediction had, by kind: [`miss`]); every correction of your own position its cause. The
//! corrections and misses of the last [`MINUTE_MS`] are counted by cause.

use std::collections::{BTreeMap, VecDeque};

use integra_kernel::{Differences, EntityId, World};
use integra_protocol::{Arrival, Travel};
use serde_json::{Value, json};

use crate::flight;

/// How often a `net` event is written, ms; and how far back its counts by cause reach.
const EVERY_MS: f64 = 1000.0;
const MINUTE_MS: f64 = 60_000.0;

/// What is being counted for the next `net` event, and the causes of the last [`MINUTE_MS`].
#[derive(Default)]
pub struct Network {
    since_ms: Option<f64>,
    states: u32,
    wire: usize,
    decoded: usize,
    waits: Vec<f64>,
    held: Vec<f64>,
    link_ms: Option<f64>,
    replays: u32,
    replayed: u64,
    replay_ms: Vec<f64>,
    /// `(when, "correction" or "miss", its cause)`, oldest first.
    minute: VecDeque<(f64, &'static str, &'static str)>,
}

impl Network {
    /// A frame (at `now_ms`) took a state that arrived as `arrival`, decoded to `decoded` bytes.
    pub fn state(&mut self, now_ms: f64, arrival: Arrival, travel: Travel, decoded: usize) {
        self.states += 1;
        self.wire += arrival.wire;
        self.decoded += decoded;
        self.waits.push(now_ms - arrival.at);
        self.held.push(travel.held_ms.into());
        if travel.link_ms >= 0.0 {
            self.link_ms = Some(travel.link_ms.into());
        }
    }

    /// A state reconciled at `now_ms`: the ticks it replayed and what that took (ms), and why it
    /// was replayed (empty: it was not).
    pub fn reconciled(&mut self, now_ms: f64, replayed: u64, ms: Option<f64>, why: &[&'static str]) {
        if replayed > 0 {
            self.replays += 1;
            self.replayed += replayed;
        }
        self.replay_ms.extend(ms);
        for cause in why {
            self.minute.push_back((now_ms, "miss", cause));
        }
    }

    /// Your own position was corrected, for `cause` (`misprediction`, `disturbance`).
    pub fn corrected(&mut self, now_ms: f64, cause: &'static str) {
        self.minute.push_back((now_ms, "correction", cause));
    }

    /// Every [`EVERY_MS`], the `net` event: what that while held, with the latest round trip
    /// (`rtt_ms`) and how long the server held its ping (`pong_held_ms`).
    pub fn report(&mut self, now_ms: f64, rtt_ms: Option<f64>, pong_held_ms: Option<f64>) {
        let since = *self.since_ms.get_or_insert(now_ms);
        if now_ms - since < EVERY_MS {
            return;
        }
        while self.minute.front().is_some_and(|(at, ..)| now_ms - at > MINUTE_MS) {
            self.minute.pop_front();
        }
        let mut corrections: BTreeMap<&str, u32> = BTreeMap::new();
        let mut misses: BTreeMap<&str, u32> = BTreeMap::new();
        for &(_, what, cause) in &self.minute {
            *if what == "miss" { &mut misses } else { &mut corrections }.entry(cause).or_default() += 1;
        }
        let page_ms = match (rtt_ms, self.link_ms, pong_held_ms) {
            (Some(rtt), Some(link), Some(held)) => Some(flight::round(rtt - link - held, 1)),
            _ => None,
        };
        let r = |v: Option<f64>| v.map(|v| flight::round(v, 1));
        flight::event(
            "net",
            json!({
                "seconds": flight::round((now_ms - since) / 1000.0, 2),
                "states": self.states,
                "wire_bytes": self.wire,
                "decoded_bytes": self.decoded,
                "wait_ms": spread(&mut self.waits),
                "server_held_ms": spread(&mut self.held),
                "link_ms": r(self.link_ms),
                "rtt_ms": r(rtt_ms),
                "pong_held_ms": r(pong_held_ms),
                "page_ms": page_ms,
                "replays": self.replays,
                "replayed_ticks": self.replayed,
                "replay_ms": spread(&mut self.replay_ms),
                "last_minute": { "corrections": corrections, "misses": misses },
            }),
        );
        let minute = std::mem::take(&mut self.minute);
        *self = Network { since_ms: Some(now_ms), link_ms: self.link_ms, minute, ..Network::default() };
    }
}

/// `{p50, max}` of `values`, rounded; null if there are none.
fn spread(values: &mut [f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    json!({ "p50": flight::round(values[values.len() / 2], 2), "max": flight::round(values[values.len() - 1], 2) })
}

/// Why a state was not what the prediction had (`differences` of the prediction for its tick
/// and the state, `world`): the tick, when the server repeated a command of yours that came late;
/// else the kinds of what differed, the first of each: `world`, `you` (`me`, your own body),
/// `predicted only` (in the prediction alone), else what the game calls it (`kind_of`: its
/// players, its monsters; none, `other`); `spawned` when only what was spawned differed.
pub fn miss(
    differences: &Differences,
    world: &World,
    me: EntityId,
    kind_of: impl Fn(&World, EntityId) -> Option<&'static str>,
) -> Vec<&'static str> {
    if differences.tick {
        return vec!["late"];
    }
    let mut kinds = Vec::new();
    let ids = differences.columns.iter().flat_map(|(_, ids)| ids).chain(&differences.entities);
    for &e in ids {
        let kind = kind(world, e, me, &kind_of);
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() && differences.sequence {
        kinds.push("spawned");
    }
    kinds
}

/// What kind of thing `e` is (in `world`; `me` your own body; `kind_of` the game's kinds), for
/// [`miss`].
fn kind(
    world: &World,
    e: EntityId,
    me: EntityId,
    kind_of: impl Fn(&World, EntityId) -> Option<&'static str>,
) -> &'static str {
    if e == EntityId::WORLD {
        "world"
    } else if e == me {
        "you"
    } else if !world.contains(e) {
        "predicted only"
    } else {
        kind_of(world, e).unwrap_or("other")
    }
}
