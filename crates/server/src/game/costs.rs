//! What each rule costs on this server: every partition's tick metered, part by part, and kept
//! by level (`docs/architecture/network-telemetry.md`, *What each rule costs*).
//!
//! **One partition's tick** ([`TickCosts`], taken where it runs: `Hosted::tick`, on its thread):
//! one clock is read when the tick begins and after each part, so the parts add up to the tick.
//! The step is the kernel's metered one (`Authority::step_metered`): the input's ops and every
//! system that ran, by name. Around it, the parts of [`PARTS`]: deciding the input (`input`: the
//! bots think here), the world's hash (`hash`, taken once for the recording and the journal),
//! the recording's capture (`record`), the journal's tick (`journal`), the chronicler
//! (`chronicle`), what is kept for screenings and for the sessions' next states (`history`), and
//! this telemetry itself (`metering`: keeping the tick before, below). A part that did not run
//! that tick (nothing recorded, nothing journaled) is not timed.
//!
//! **Every level's table** ([`Rules`]): the ticks of every partition of a level together (every
//! battle on one field, every village of one map), in an `integra_host::Costs`: since the server
//! started and of the current window. A partition keeps its own ticks as they end, on its
//! thread ([`Meter::fold`], in its [`Tally`]: a few words each, in an `integra_host::costs::Batch`
//! nobody else writes), and puts them in its level's table together when they are enough, or
//! when the table is read: the table's lock is taken once in a few dozen of a partition's ticks,
//! for the microseconds a batch takes, and the simulation thread does nothing for any of it tick
//! by tick but hand a newly hosted partition its tally ([`Rules::begin`]). `GET /api/status`
//! shows the tables since the start as `rules`; the session's recording gets one line of every
//! window in [`RULES_FILE`], beside the network's; and a slow tick whose slowest part was the
//! step names the slowest partition's costliest parts ([`Rules::slowest`]).

use std::fmt::Write as _;
use std::sync::MutexGuard;

use integra_host::costs::{Batch, Costs, Span};
use integra_kernel::StepCosts;

use super::*;

/// Where every window's rule costs go in a session's recording ([`Server::telemetry`]).
pub const RULES_FILE: &str = "rules.jsonl";

/// The parts of a partition's tick beside its step, in the order they run.
pub(crate) const PARTS: [&str; 7] = ["input", "hash", "record", "journal", "chronicle", "history", "metering"];
pub(crate) const INPUT: usize = 0;
pub(crate) const HASH: usize = 1;
pub(crate) const RECORD: usize = 2;
pub(crate) const JOURNAL: usize = 3;
pub(crate) const CHRONICLE: usize = 4;
pub(crate) const HISTORY: usize = 5;
/// Keeping a tick's costs ([`Meter::fold`]). It ends the tick, so what it took is known once the
/// tick is kept: each tick carries the one before's.
pub(crate) const METERING: usize = 6;

/// The level of a partition built from none (the world `Game::init` builds).
const NO_LEVEL: &str = "(default)";
/// How many parts a slow tick's line names.
const NAMED: usize = 4;

/// One tick of a partition, by part, in nanoseconds (see the module docs).
#[derive(Default)]
pub(crate) struct TickCosts {
    pub step: StepCosts,
    /// As [`PARTS`]; 0: the part did not run.
    pub parts: [u64; PARTS.len()],
}

impl TickCosts {
    pub(crate) fn whole(&self) -> u64 {
        self.step.total() + self.parts.iter().sum::<u64>()
    }
}

/// A partition's tick being timed: one clock, read at the end of each part.
pub(crate) struct Meter {
    started: Instant,
    last: u64,
}

impl Meter {
    pub(crate) fn start() -> Meter {
        Meter { started: Instant::now(), last: 0 }
    }

    /// Nanoseconds since the tick began: the clock the step is metered by.
    pub(crate) fn clock(&self) -> impl FnMut() -> u64 + use<> {
        let started = self.started;
        move || started.elapsed().as_nanos() as u64
    }

    /// The step ended (it began when deciding the input ended): the parts after it go on from
    /// its last reading.
    pub(crate) fn stepped(&mut self, costs: &mut TickCosts) {
        let metering = costs.parts[METERING];
        costs.parts = [0; PARTS.len()];
        costs.parts[INPUT] = costs.step.began;
        costs.parts[METERING] = metering;
        self.last = costs.step.ended;
    }

    /// `part` ended now.
    pub(crate) fn lap(&mut self, costs: &mut TickCosts, part: usize) {
        let now = self.started.elapsed().as_nanos() as u64;
        costs.parts[part] = now - self.last;
        self.last = now;
    }

    /// The tick ended: kept with the partition's last few, and all of them put in its level's
    /// table once they are enough. What that took is the next tick's [`METERING`].
    pub(crate) fn fold(&self, costs: &mut TickCosts, tally: &Tally) {
        let mut batch = tally.batch.lock().unwrap();
        if batch.tick(&costs.step, &costs.parts) {
            tally.table.lock().unwrap().settle(&mut batch);
        }
        drop(batch);
        costs.parts[METERING] = self.started.elapsed().as_nanos() as u64 - self.last;
    }
}

/// A level's table, shared by the partitions of that level (each on its thread) and the
/// simulation thread that reads it.
pub(crate) type Table = Arc<Mutex<Costs>>;

/// One partition's way into its level's table: the ticks it has not put in yet. Its thread
/// writes them; the simulation thread takes them when the table is read (between ticks), and
/// the last of them go in when the partition is let go.
pub(crate) struct Tally {
    table: Table,
    batch: Mutex<Batch>,
}

impl Tally {
    fn settle(&self) {
        let mut batch = self.batch.lock().unwrap();
        self.table.lock().unwrap().settle(&mut batch);
    }
}

impl Drop for Tally {
    fn drop(&mut self) {
        self.settle();
    }
}

/// Every level's costs (see the module docs).
#[derive(Default)]
pub(crate) struct Rules {
    levels: BTreeMap<String, Table>,
    /// The simulation's ticks in the current window.
    ticks: u64,
}

fn level_of<G: Game>(hosted: &Hosted<G>) -> &str {
    hosted.level.as_deref().unwrap_or(NO_LEVEL)
}

impl Rules {
    /// A tick of the simulation begins: every partition hosted since the last gets its tally,
    /// into its level's table.
    pub(crate) fn begin<G: Game>(&mut self, hosted: &mut Hosts<G>) {
        self.ticks += 1;
        for hosted in hosted {
            if hosted.tally.is_some() {
                continue;
            }
            let table = match self.levels.get(level_of(hosted)) {
                Some(table) => table.clone(),
                None => {
                    let costs = Costs::new(hosted.authority.partition().schedule(), &PARTS);
                    let table = Arc::new(Mutex::new(costs));
                    self.levels.insert(level_of(hosted).to_string(), table.clone());
                    table
                }
            };
            hosted.tally = Some(Tally { table, batch: Mutex::default() });
        }
    }

    /// Every level that stepped in `span`, the costliest first, once every partition of
    /// `hosted` has put in the ticks it kept; `partitions` says how many of a level's (by name)
    /// to report.
    fn report<G: Game>(&self, hosted: &Hosts<G>, span: Span, partitions: impl Fn(&str, &Costs) -> Value) -> Value {
        for tally in hosted.iter().filter_map(|h| h.tally.as_ref()) {
            tally.settle();
        }
        let levels: Vec<(&String, MutexGuard<'_, Costs>)> = self
            .levels
            .iter()
            .map(|(name, level)| (name, level.lock().unwrap()))
            .filter(|(_, level)| level.ticks(span) > 0)
            .collect();
        let all: u128 = levels.iter().map(|(_, l)| l.spent(span)).sum();
        let mut reports: Vec<(u128, Value)> = levels
            .iter()
            .map(|(name, level)| {
                let mut report = level.report(span, all, span == Span::Window);
                report["level"] = json!(name);
                report["partitions"] = partitions(name, level);
                (level.spent(span), report)
            })
            .collect();
        // Stable: levels of the same cost stay in their names' order.
        reports.sort_by(|a, b| b.0.cmp(&a.0));
        json!({
            "partition_ticks": levels.iter().map(|(_, l)| l.ticks(span)).sum::<u64>(),
            "spent_ms": (all as f64 / 1e3).round() / 1e3,
            "levels": reports.into_iter().map(|(_, report)| report).collect::<Vec<_>>(),
        })
    }

    /// Since the server started, for `GET /api/status`: every level that stepped, the costliest
    /// first (`partitions`: how many of it stepped in the last tick; `ticks`: its partitions'
    /// ticks; `tick_us`: one partition's whole tick), each with every part that ran, the
    /// costliest first (`integra_host::costs::Line`: µs per partition-tick, `share` of the
    /// level, `share_of_all` of every partition's tick on this server); `spent_ms`: all of it.
    pub(crate) fn status<G: Game>(&self, hosted: &Hosts<G>) -> Value {
        self.report(hosted, Span::Start, |name, _| {
            json!(hosted.iter().filter(|h| h.stepped && level_of(h) == name).count())
        })
    }

    /// The window since the last call, for the recording (the same, each part an array under
    /// `columns`; `partitions`: how many of a level stepped a tick of the simulation, the
    /// window's mean), and a new window.
    pub(crate) fn take_window<G: Game>(&mut self, hosted: &Hosts<G>) -> Value {
        let ticks = self.ticks.max(1) as f64;
        let report = self.report(hosted, Span::Window, |_, level| {
            json!((level.ticks(Span::Window) as f64 / ticks * 100.0).round() / 100.0)
        });
        for level in self.levels.values() {
            level.lock().unwrap().end_window();
        }
        self.ticks = 0;
        report
    }

    /// The last tick's slowest partition and its costliest parts, for a slow tick's line.
    pub(crate) fn slowest<G: Game>(&self, hosted: &Hosts<G>) -> Option<String> {
        let slowest = hosted.iter().filter(|h| h.stepped).max_by_key(|h| h.costs.whole())?;
        let level = slowest.tally.as_ref()?.table.lock().unwrap();
        let ms = |ns: u64| ns as f64 / 1e6;
        let mut said = format!("its slowest partition `{}` took {:.0} ms", slowest.name, ms(slowest.costs.whole()));
        for (i, (name, spent)) in
            level.costliest(&slowest.costs.step, &slowest.costs.parts, NAMED).into_iter().enumerate()
        {
            let _ = write!(said, "{} {name} {:.0} ms", if i == 0 { ":" } else { "," }, ms(spent));
        }
        Some(said)
    }
}
