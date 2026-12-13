//! What each load cost: one record from the moment the veil goes up for something (a world
//! entered, a journey, the creator) until it lifts onto it, summed up once as plain JSON for the
//! flight log and the page's analytics. The flight log's lines say what loading waits on frame by
//! frame; this says, once per load, how long it took, when each thing it waited for came, where
//! the page's own thread went, what the workers built (and what the page's store already had,
//! or the server built ahead), and how badly the page stalled meanwhile.
//!
//! The record is the page's, one at a time ([`begin`] opens it, [`end`] closes it and answers its
//! summary), so whatever does loading work reports to it where it happens, with no plumbing:
//! page work by its owner ([`page`]), a build by its kind and where it came from ([`job`]), each
//! frame behind the veil ([`frame`]), each thing waited for as it is reached ([`reached`]). With
//! none open, every report is dropped. What it names (a kind of load, a milestone, an owner, a
//! kind of build) is the game's; the record knows none of it.
//!
//! It reads no clock: every time is handed in, from the page's clock, so a replay's records are
//! its own and change nothing it plays.

use std::cell::RefCell;
use std::collections::BTreeMap;

/// A frame at least this long (a gap between two frames, ms) is a stall the player would see:
/// what [`Load`] counts behind the veil.
pub const LONG_FRAME_MS: f64 = 50.0;

/// Where a build's answer came from ([`job`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Built on a worker, off the page's thread.
    Worker,
    /// Had in the page's memory, built or found a moment ago for another asker: nothing built it.
    Memory,
    /// Found in the page's store, kept from an earlier visit: nothing built it.
    Kept,
    /// Fetched from the server, which built it ahead of any page (a game's builder).
    Server,
    /// Built on the page's own thread (no worker could be had, or a headless client).
    Page,
}

/// What builds of one kind cost a load.
#[derive(Clone, Debug, Default, PartialEq)]
struct Builds {
    /// Built on workers: how many, and their milliseconds summed (each worker's own).
    worker: (u32, f64),
    /// Had from memory.
    memory: u32,
    /// Found kept.
    kept: u32,
    /// Fetched from the server.
    server: u32,
    /// Built on the page's thread: how many, and their milliseconds summed.
    page: (u32, f64),
}

/// One load, open ([`begin`]) until it ends ([`end`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    /// What is loaded (the game's word: a journey, an arrival, the creator…).
    kind: &'static str,
    /// When it began (page clock, ms).
    began_ms: f64,
    /// Each milestone the first time it was reached, ms after it began, in the order reached.
    reached: Vec<(&'static str, f64)>,
    /// The page's thread, by owner: milliseconds and how many steps.
    page: BTreeMap<String, (f64, u32)>,
    /// Builds by kind.
    builds: BTreeMap<&'static str, Builds>,
    /// Frames behind the veil, the longest gap between two of them and how many were at least
    /// [`LONG_FRAME_MS`].
    frames: u32,
    longest_ms: f64,
    long_frames: u32,
}

impl Load {
    /// A load of `kind` begun at `now_ms`.
    pub fn new(kind: &'static str, now_ms: f64) -> Load {
        Load {
            kind,
            began_ms: now_ms,
            reached: Vec::new(),
            page: BTreeMap::new(),
            builds: BTreeMap::new(),
            frames: 0,
            longest_ms: 0.0,
            long_frames: 0,
        }
    }

    /// What it loads.
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    /// `milestone` reached at `now_ms`: kept the first time only.
    pub fn reached(&mut self, milestone: &'static str, now_ms: f64) {
        if !self.reached.iter().any(|(m, _)| *m == milestone) {
            self.reached.push((milestone, (now_ms - self.began_ms).max(0.0)));
        }
    }

    /// `ms` of the page's thread spent on `owner`'s work, in one step.
    pub fn page(&mut self, owner: &str, ms: f64) {
        let spent = self.page.entry(owner.to_owned()).or_default();
        spent.0 += ms.max(0.0);
        spent.1 += 1;
    }

    /// A build of `kind` handed over, from `from`, having taken `ms` where it was built (none
    /// for one found kept).
    pub fn job(&mut self, kind: &'static str, from: Source, ms: f64) {
        let builds = self.builds.entry(kind).or_default();
        match from {
            Source::Worker => {
                builds.worker.0 += 1;
                builds.worker.1 += ms.max(0.0);
            }
            Source::Memory => builds.memory += 1,
            Source::Kept => builds.kept += 1,
            Source::Server => builds.server += 1,
            Source::Page => {
                builds.page.0 += 1;
                builds.page.1 += ms.max(0.0);
            }
        }
    }

    /// A frame drawn (or not) behind the veil, `gap_ms` after the one before.
    pub fn frame(&mut self, gap_ms: f64) {
        self.frames += 1;
        self.longest_ms = self.longest_ms.max(gap_ms);
        if gap_ms >= LONG_FRAME_MS {
            self.long_frames += 1;
        }
    }

    /// Its summary, ended at `now_ms`: `kind`, `ms` (all of it), `at` (each milestone, ms after it
    /// began), `page_ms` (the page's thread on loading work, all of it) and `page` (by owner:
    /// `[ms, steps]`), `builds` (by kind: `worker: [count, ms]`, `memory: count`, `kept: count`, `server: count`,
    /// `page: [count, ms]`, each left out when none), and the frames (`frames`, `longest_ms`, `long_frames`).
    pub fn summary(&self, now_ms: f64) -> serde_json::Value {
        let round = |ms: f64| (ms * 10.0).round() / 10.0;
        let at: serde_json::Map<String, serde_json::Value> =
            self.reached.iter().map(|(m, ms)| ((*m).to_owned(), round(*ms).into())).collect();
        let page: serde_json::Map<String, serde_json::Value> =
            self.page.iter().map(|(owner, (ms, steps))| (owner.clone(), serde_json::json!([round(*ms), steps]))).collect();
        let builds: serde_json::Map<String, serde_json::Value> = self
            .builds
            .iter()
            .map(|(kind, b)| {
                let mut said = serde_json::Map::new();
                if b.worker.0 > 0 {
                    said.insert("worker".into(), serde_json::json!([b.worker.0, round(b.worker.1)]));
                }
                if b.memory > 0 {
                    said.insert("memory".into(), b.memory.into());
                }
                if b.kept > 0 {
                    said.insert("kept".into(), b.kept.into());
                }
                if b.server > 0 {
                    said.insert("server".into(), b.server.into());
                }
                if b.page.0 > 0 {
                    said.insert("page".into(), serde_json::json!([b.page.0, round(b.page.1)]));
                }
                ((*kind).to_owned(), said.into())
            })
            .collect();
        serde_json::json!({
            "kind": self.kind,
            "ms": round((now_ms - self.began_ms).max(0.0)),
            "at": at,
            "page_ms": round(self.page.values().map(|(ms, _)| ms).sum()),
            "page": page,
            "builds": builds,
            "frames": self.frames,
            "longest_ms": round(self.longest_ms),
            "long_frames": self.long_frames,
        })
    }
}

thread_local! {
    /// The load open on this page, if any.
    static OPEN: RefCell<Option<Load>> = const { RefCell::new(None) };
}

/// A load of `kind` begins at `now_ms`, unless one is open already: a load that runs on into
/// another (a journey's redirect, then the node's own answer; a newcomer sent on as they sign in)
/// is one load, of the kind it began as.
pub fn begin(kind: &'static str, now_ms: f64) {
    OPEN.with(|open| {
        open.borrow_mut().get_or_insert_with(|| Load::new(kind, now_ms));
    });
}

/// Whether a load is open.
pub fn is_open() -> bool {
    OPEN.with(|open| open.borrow().is_some())
}

/// The open load ends at `now_ms`: its summary ([`Load::summary`]), if one was open.
pub fn end(now_ms: f64) -> Option<serde_json::Value> {
    OPEN.with(|open| open.borrow_mut().take()).map(|load| load.summary(now_ms))
}

/// A load's `summary` ([`end`]) as the flight log's `load` event ([`crate::flight::event`]): the
/// flight log tells its events apart by their `kind`, so the load's own kind (`arrival`,
/// `journey`, …) is its `load` there. The page's analytics names the event itself, and is told
/// the summary as it is.
pub fn flight_event(summary: &serde_json::Value) -> serde_json::Value {
    let mut event = summary.clone();
    if let Some(fields) = event.as_object_mut()
        && let Some(kind) = fields.remove("kind")
    {
        fields.insert("load".into(), kind);
    }
    event
}

/// The open load's summary as it stands at `now_ms` ([`Load::summary`]), left open: for a tool
/// or a benchmark reading it as it goes.
pub fn peek(now_ms: f64) -> Option<serde_json::Value> {
    OPEN.with(|open| open.borrow().as_ref().map(|load| load.summary(now_ms)))
}

/// The open load is given up without a summary (the page failed, or what it loaded was left
/// before it was shown).
pub fn abandon() {
    OPEN.with(|open| open.borrow_mut().take());
}

/// `milestone` reached at `now_ms`, in the open load ([`Load::reached`]).
pub fn reached(milestone: &'static str, now_ms: f64) {
    with(|load| load.reached(milestone, now_ms));
}

/// `ms` of the page's thread spent on `owner`'s work, in the open load ([`Load::page`]).
pub fn page(owner: &str, ms: f64) {
    with(|load| load.page(owner, ms));
}

/// A build of `kind` handed over from `from` after `ms`, in the open load ([`Load::job`]).
pub fn job(kind: &'static str, from: Source, ms: f64) {
    with(|load| load.job(kind, from, ms));
}

/// A frame behind the veil, `gap_ms` after the one before, in the open load ([`Load::frame`]).
pub fn frame(gap_ms: f64) {
    with(|load| load.frame(gap_ms));
}

fn with(f: impl FnOnce(&mut Load)) {
    OPEN.with(|open| {
        if let Some(load) = open.borrow_mut().as_mut() {
            f(load);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_sums_up_what_it_waited_for_and_what_it_cost() {
        let mut load = Load::new("journey", 1000.0);
        load.reached("state", 1120.0);
        load.reached("state", 1300.0);
        load.reached("map", 1500.0);
        load.page("props", 12.0);
        load.page("props", 8.0);
        load.page("map", 40.0);
        load.job("light", Source::Worker, 300.0);
        load.job("light", Source::Worker, 200.0);
        load.job("light", Source::Kept, 0.0);
        load.job("light", Source::Server, 0.0);
        load.job("map", Source::Page, 900.0);
        for gap in [16.0, 70.0, 16.0, 50.0] {
            load.frame(gap);
        }
        let said = load.summary(2500.0);
        assert_eq!(said["kind"], "journey");
        assert_eq!(said["ms"], 1500.0);
        assert_eq!(said["at"]["state"], 120.0, "the first time it was reached");
        assert_eq!(said["at"]["map"], 500.0);
        assert_eq!(said["page_ms"], 60.0);
        assert_eq!(said["page"]["props"], serde_json::json!([20.0, 2]));
        assert_eq!(said["builds"]["light"], serde_json::json!({ "worker": [2, 500.0], "kept": 1, "server": 1 }));
        assert_eq!(said["builds"]["map"], serde_json::json!({ "page": [1, 900.0] }));
        assert_eq!((said["frames"].as_u64(), said["longest_ms"].as_f64(), said["long_frames"].as_u64()), (Some(4), Some(70.0), Some(2)));
    }

    #[test]
    fn one_load_runs_on_into_the_next_and_reports_without_one_are_dropped() {
        page("props", 5.0);
        assert!(end(0.0).is_none(), "nothing was open");
        begin("journey", 0.0);
        begin("arrival", 10.0);
        page("props", 5.0);
        let said = end(100.0).expect("open");
        assert_eq!(said["kind"], "journey", "the kind it began as");
        assert_eq!(said["ms"], 100.0);
        assert_eq!(said["page_ms"], 5.0);
        assert!(!is_open());
        begin("arrival", 0.0);
        abandon();
        assert!(end(1.0).is_none());
    }

    #[test]
    fn in_the_flight_log_a_load_is_a_load_event_and_its_own_kind_its_load() {
        crate::flight::set_recording(true);
        begin("journey", 0.0);
        let said = end(800.0).expect("open");
        crate::flight::event("load", flight_event(&said));
        let event = crate::flight::pending(|events| events.last().cloned()).expect("written");
        assert_eq!(event["kind"], "load", "found by its kind, as every event of the flight log is");
        assert_eq!(event["load"], "journey");
        assert_eq!(event["ms"], 800.0);
        assert_eq!(said["kind"], "journey", "the summary analytics is told keeps its own");
    }
}
