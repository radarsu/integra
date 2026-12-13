//! What a partition's tick costs, rule by rule: the table every metered tick is put in
//! ([`Costs`]), by whoever steps the partition (a server for every level it hosts, the CLI
//! replaying a run, a bench).
//!
//! **What is timed.** The kernel's metered step (`Partition::step_metered`,
//! [`Authority::step_metered`](crate::Authority::step_metered)) reads its caller's clock once when
//! the step begins and once after each thing that ran: the input's ops (`ops`) and every system
//! of the schedule whose turn came (a guarded system skipped that tick is not timed and cost
//! nothing). Whoever steps the partition times what it does around the step the same way (a
//! server: deciding the input, the world's hash, the recording, ...) and names those parts when
//! it makes the table. Every reading ends one part and begins the next, so the parts of a tick
//! add up to the tick.
//!
//! **What the table keeps**, for every system and every part: a [`Histogram`] of what it cost on
//! each tick it ran (nanoseconds: the clock is the caller's, and every caller here reads
//! nanoseconds), since the table was made and of the current window ([`Costs::end_window`]), and
//! beside them how many ticks were put in and what each cost whole.
//!
//! **What putting a tick in costs.** A count in a histogram for everything that ran: a line of
//! memory each, which the step that came between has pushed out of the processor's nearest
//! cache, and which another thread wrote last when a table is shared. So whoever steps a
//! partition tick after tick, always, keeps its ticks in a [`Batch`] of its own (a few words a
//! tick, one after the other) and puts them in the table together when the batch is full
//! ([`Costs::settle`]), or when the table is read: the same counts in about half the time, and a
//! shared table locked once in many ticks. [`Costs::tick`] puts one tick in at once, for a table
//! with one owner and nothing to keep cheap (a replay, a bench).
//!
//! **How to read a line** ([`Line`]): `mean`, `p95`, `p99` and `max` are microseconds per tick of
//! the partition, over every tick put in (a tick the system did not run on counts as zero), and
//! `share` is its part of everything the table timed. A system's time is everything it did,
//! shared services included: a rule that asks the terrain or the spatial index pays for the
//! question, so taking a rule out saves at most its line, and less where another rule then asks
//! the same thing first (a cache it had warmed) or where the machine's caches and other threads
//! made a tick slow as a whole.

use integra_kernel::{Schedule, StepCosts};
use serde_json::{Value, json};

use crate::Histogram;

/// The line of the input's ops, applied before the systems.
pub const OPS: &str = "ops";

/// Since when a table is read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Span {
    /// Since the table was made.
    Start,
    /// Since the last [`Costs::end_window`].
    Window,
}

/// What one system, one part or the whole tick cost each tick it ran, ns: of the windows that
/// ended, and of the current one (the only ones written to as ticks come in: kept together, a
/// line after the other in the order the systems run, so putting a tick in is a walk over
/// memory that is there).
#[derive(Default)]
struct Rows {
    ended: Vec<Histogram>,
    window: Vec<Histogram>,
}

impl Rows {
    fn new(lines: usize) -> Rows {
        Rows {
            ended: (0..lines).map(|_| Histogram::default()).collect(),
            window: (0..lines).map(|_| Histogram::default()).collect(),
        }
    }

    fn over(&self, line: usize, span: Span) -> std::borrow::Cow<'_, Histogram> {
        match span {
            Span::Window => std::borrow::Cow::Borrowed(&self.window[line]),
            Span::Start => {
                let mut all = self.ended[line].clone();
                all.merge(&self.window[line]);
                std::borrow::Cow::Owned(all)
            }
        }
    }

    fn end_window(&mut self) {
        for (ended, window) in self.ended.iter_mut().zip(&mut self.window) {
            if window.count() > 0 {
                ended.merge(window);
                window.clear();
            }
        }
    }
}

/// How much of a [`Batch`]'s word a system's time takes (ns: under five hours), below its index.
const SPENT_BITS: u32 = 44;
const SPENT: u64 = (1 << SPENT_BITS) - 1;

/// The ticks of one partition not yet in a table (see the module docs): for each, how many
/// systems ran, a word for each (its index and what it cost), the ops, and every part.
#[derive(Default)]
pub struct Batch {
    words: Vec<u64>,
}

impl Batch {
    /// How many words make a batch full: a few thousand counts, in memory the nearest cache holds.
    const FULL: usize = 2048;

    /// One tick of the partition, as [`Costs::tick`] takes it. True once the batch is full: it
    /// is then to be put in its table ([`Costs::settle`]).
    pub fn tick(&mut self, step: &StepCosts, parts: &[u64]) -> bool {
        self.words.reserve(step.systems.len() + parts.len() + 2);
        self.words.push(step.systems.len() as u64);
        self.words.extend(step.systems.iter().map(|c| (c.system as u64) << SPENT_BITS | c.spent.min(SPENT)));
        self.words.push(step.ops);
        self.words.extend_from_slice(parts);
        self.words.len() >= Self::FULL
    }
}

/// The costs of every tick put in ([`Costs::tick`]), by system and by part (see the module docs).
pub struct Costs {
    /// Every line's name: the schedule's systems in their order, [`OPS`], then the parts; and
    /// last, with no name, the whole tick.
    names: Vec<&'static str>,
    systems: usize,
    /// As `names`, and one more: each tick's whole.
    rows: Rows,
    ticks_ended: u64,
    ticks_window: u64,
}

/// One line of a table: a system or a part, and what it cost (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub name: &'static str,
    /// A system of the schedule (a rule); otherwise another part of the tick.
    pub rule: bool,
    /// How many ticks it ran on.
    pub ran: u64,
    /// Everything it cost, ns.
    pub spent: u128,
    /// µs per tick, over every tick of the table (zero where it did not run).
    pub mean: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
    /// Its share of everything the table timed.
    pub share: f64,
}

/// ns as µs, to the nanosecond.
fn us(ns: f64) -> f64 {
    ns.round() / 1000.0
}

fn share(part: u128, whole: u128) -> f64 {
    if whole == 0 { 0.0 } else { (part as f64 / whole as f64 * 10_000.0).round() / 10_000.0 }
}

impl Line {
    fn kind(&self) -> &'static str {
        if self.rule { "rule" } else { "part" }
    }

    /// As an object; `all` is what `share_of_all` is a share of (ns: every table of a server
    /// together).
    pub fn json(&self, all: u128) -> Value {
        json!({
            "name": self.name,
            "kind": self.kind(),
            "ran": self.ran,
            "mean_us": self.mean,
            "p95_us": self.p95,
            "p99_us": self.p99,
            "max_us": self.max,
            "share": self.share,
            "share_of_all": share(self.spent, all),
        })
    }

    /// As an array, in the order of [`COLUMNS`].
    pub fn row(&self, all: u128) -> Value {
        json!([
            self.name,
            self.kind(),
            self.ran,
            self.mean,
            self.p95,
            self.p99,
            self.max,
            self.share,
            share(self.spent, all)
        ])
    }
}

/// What [`Line::row`]'s values are.
pub const COLUMNS: [&str; 9] =
    ["name", "kind", "ran", "mean_us", "p95_us", "p99_us", "max_us", "share", "share_of_all"];

impl Costs {
    /// A table for partitions stepped by `schedule`, whose stepper times `parts` beside the step
    /// (in the order it gives them to [`Costs::tick`]).
    pub fn new<C>(schedule: &Schedule<C>, parts: &[&'static str]) -> Costs {
        let mut names: Vec<&'static str> = schedule.systems().iter().map(|s| s.name).collect();
        let systems = names.len();
        names.push(OPS);
        names.extend_from_slice(parts);
        Costs { rows: Rows::new(names.len() + 1), names, systems, ticks_ended: 0, ticks_window: 0 }
    }

    /// One tick of a partition: its step as the kernel metered it, and the stepper's own parts
    /// (as named in [`Costs::new`]; 0: the part did not run), all in nanoseconds.
    pub fn tick(&mut self, step: &StepCosts, parts: &[u64]) {
        assert_eq!(parts.len(), self.parts(), "the parts this table was made for");
        self.put(step.systems.iter().map(|c| (c.system, c.spent)), step.ops, parts);
    }

    /// Every tick of `batch` (kept with the parts this table was made for), which is then empty.
    pub fn settle(&mut self, batch: &mut Batch) {
        let parts = self.parts();
        let mut words = batch.words.as_slice();
        while let Some((&systems, rest)) = words.split_first() {
            let (systems, rest) = rest.split_at(systems as usize);
            let (ops, rest) = rest.split_first().expect("a tick's ops");
            let (parts, rest) = rest.split_at(parts);
            self.put(systems.iter().map(|word| ((word >> SPENT_BITS) as usize, word & SPENT)), *ops, parts);
            words = rest;
        }
        batch.words.clear();
    }

    /// How many parts the stepper times beside the step.
    fn parts(&self) -> usize {
        self.names.len() - self.systems - 1
    }

    fn put(&mut self, systems: impl Iterator<Item = (usize, u64)>, ops: u64, parts: &[u64]) {
        let window = &mut self.rows.window;
        let mut whole = ops;
        for (system, spent) in systems {
            window[system].record(spent);
            whole += spent;
        }
        if ops > 0 {
            window[self.systems].record(ops);
        }
        for (part, &spent) in parts.iter().enumerate() {
            if spent > 0 {
                window[self.systems + 1 + part].record(spent);
                whole += spent;
            }
        }
        window[self.names.len()].record(whole);
        self.ticks_window += 1;
    }

    /// The costliest `most` lines of one tick, the costliest first, ns each: what a slow tick is
    /// put down to.
    pub fn costliest(&self, step: &StepCosts, parts: &[u64], most: usize) -> Vec<(&'static str, u64)> {
        let mut lines: Vec<(&'static str, u64)> = step
            .systems
            .iter()
            .map(|c| (self.names[c.system], c.spent))
            .chain([(OPS, step.ops)])
            .chain(parts.iter().enumerate().map(|(part, &spent)| (self.names[self.systems + 1 + part], spent)))
            .filter(|&(_, spent)| spent > 0)
            .collect();
        lines.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        lines.truncate(most);
        lines
    }

    /// How many ticks were put in.
    pub fn ticks(&self, span: Span) -> u64 {
        match span {
            Span::Start => self.ticks_ended + self.ticks_window,
            Span::Window => self.ticks_window,
        }
    }

    /// Everything timed, ns.
    pub fn spent(&self, span: Span) -> u128 {
        match span {
            Span::Start => self.rows.ended[self.names.len()].sum() + self.rows.window[self.names.len()].sum(),
            Span::Window => self.rows.window[self.names.len()].sum(),
        }
    }

    /// Every line that ran, the costliest first.
    pub fn lines(&self, span: Span) -> Vec<Line> {
        let ticks = self.ticks(span);
        let whole = self.spent(span);
        let mut lines: Vec<Line> = (0..self.names.len())
            .filter_map(|index| {
                let costs = self.rows.over(index, span);
                (costs.count() > 0).then(|| Line {
                    name: self.names[index],
                    rule: index < self.systems,
                    ran: costs.count(),
                    spent: costs.sum(),
                    mean: us(costs.sum() as f64 / ticks.max(1) as f64),
                    p95: us(costs.quantile_among(0.95, ticks) as f64),
                    p99: us(costs.quantile_among(0.99, ticks) as f64),
                    max: us(costs.max() as f64),
                    share: share(costs.sum(), whole),
                })
            })
            .collect();
        lines.sort_by(|a, b| b.spent.cmp(&a.spent).then(a.name.cmp(b.name)));
        lines
    }

    /// The whole tick of a partition, µs: `{n, mean, p50, p95, p99, max}`.
    pub fn whole(&self, span: Span) -> Value {
        self.rows.over(self.names.len(), span).summary(1000.0)
    }

    /// The table as JSON: how many ticks, what a tick cost whole (µs), its share of `all` (ns:
    /// every table of a server together; this table's own [`Costs::spent`] where it stands
    /// alone), and every line that ran, the costliest first: objects ([`Line::json`]), or with
    /// `compact` arrays under the names of their columns ([`Line::row`], [`COLUMNS`]).
    pub fn report(&self, span: Span, all: u128, compact: bool) -> Value {
        let lines = self.lines(span);
        let mut report = json!({
            "ticks": self.ticks(span),
            "tick_us": self.whole(span),
            "share_of_all": share(self.spent(span), all),
        });
        if compact {
            report["columns"] = json!(COLUMNS);
            report["parts"] = lines.iter().map(|l| l.row(all)).collect();
        } else {
            report["parts"] = lines.iter().map(|l| l.json(all)).collect();
        }
        report
    }

    /// The current window ends: what it held is kept with the windows before it.
    pub fn end_window(&mut self) {
        self.rows.end_window();
        self.ticks_ended += self.ticks_window;
        self.ticks_window = 0;
    }
}

/// `lines` as a table for people: µs per tick and the share of the whole, the costliest first as
/// they are given; lines under `least` of the whole are left out and counted in a last line.
pub fn table(lines: &[Line], ticks: u64, least: f64) -> String {
    let shown: Vec<&Line> = lines.iter().filter(|l| l.share >= least).collect();
    let width = shown.iter().map(|l| l.name.len()).max().unwrap_or(0).max(6);
    let mut out = format!(
        "{:width$}  {:4}  {:>6}  {:>10}  {:>10}  {:>10}  {:>10}  {:>7}\n",
        "name", "kind", "ran %", "mean µs", "p95 µs", "p99 µs", "max µs", "share %"
    );
    for line in &shown {
        out.push_str(&format!(
            "{:width$}  {:4}  {:>6.1}  {:>10.2}  {:>10.2}  {:>10.2}  {:>10.2}  {:>7.2}\n",
            line.name,
            line.kind(),
            line.ran as f64 / ticks.max(1) as f64 * 100.0,
            line.mean,
            line.p95,
            line.p99,
            line.max,
            line.share * 100.0
        ));
    }
    let rest = lines.len() - shown.len();
    if rest > 0 {
        let (mean, part): (f64, f64) =
            lines.iter().filter(|l| l.share < least).fold((0.0, 0.0), |(m, s), l| (m + l.mean, s + l.share));
        out.push_str(&format!(
            "{:width$}  {:4}  {:>6}  {:>10.2}  {:>10}  {:>10}  {:>10}  {:>7.2}\n",
            format!("({rest} more)"),
            "",
            "",
            mean,
            "",
            "",
            "",
            part * 100.0
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use integra_kernel::{SystemCost, TickInput, World};

    use super::*;

    fn nothing(_: &mut World, _: &TickInput<()>) {}

    fn step(began: u64, ops: u64, systems: &[(usize, u64)]) -> StepCosts {
        StepCosts {
            began,
            ended: began + ops + systems.iter().map(|s| s.1).sum::<u64>(),
            ops,
            systems: systems.iter().map(|&(system, spent)| SystemCost { system, spent }).collect(),
        }
    }

    fn costs() -> Costs {
        let schedule = Schedule::<()>::new().add("walk", nothing).add("fight", nothing).add("rest", nothing);
        Costs::new(&schedule, &["input", "hash"])
    }

    #[test]
    fn lines_are_per_tick_and_add_up() {
        let mut costs = costs();
        // Ten ticks: `walk` on every one, `fight` on two, `rest` never; ops once.
        for tick in 0..10u64 {
            let fight: &[(usize, u64)] = if tick < 2 { &[(0, 4000), (1, 30_000)] } else { &[(0, 4000)] };
            costs.tick(&step(tick * 100, if tick == 0 { 2000 } else { 0 }, fight), &[1000, 0]);
        }
        assert_eq!(costs.ticks(Span::Start), 10);
        assert_eq!(costs.spent(Span::Start), 10 * 4000 + 2 * 30_000 + 2000 + 10 * 1000);
        let lines = costs.lines(Span::Start);
        let names: Vec<&str> = lines.iter().map(|l| l.name).collect();
        assert_eq!(names, ["fight", "walk", "input", "ops"], "the costliest first, what never ran left out");
        let fight = &lines[0];
        assert!(fight.rule && !lines[2].rule && !lines[3].rule);
        // 60 µs over ten ticks; it ran on two, so the 95th of ten is one of them and the median none.
        assert_eq!((fight.ran, fight.mean, fight.max), (2, 6.0, 30.0));
        assert!(fight.p95 > 26.0 && fight.p95 <= 30.0, "{}", fight.p95);
        assert_eq!(lines[1].mean, 4.0);
        assert_eq!(lines[1].p95, 4.0);
        let shares: f64 = lines.iter().map(|l| l.share).sum();
        assert!((shares - 1.0).abs() < 1e-3, "{shares}");
        let report = costs.report(Span::Start, 2 * costs.spent(Span::Start), false);
        assert_eq!(report["ticks"], 10);
        assert_eq!(report["share_of_all"], 0.5);
        assert_eq!(report["parts"][0]["name"], "fight");
        assert_eq!(report["parts"][0]["kind"], "rule");
        assert_eq!(report["parts"][2]["kind"], "part");
        assert_eq!(report["parts"][0]["share_of_all"], share(fight.spent, 2 * costs.spent(Span::Start)));
        assert!((report["parts"][0]["share_of_all"].as_f64().unwrap() - fight.share / 2.0).abs() < 1e-4);
        assert_eq!(report["tick_us"]["n"], 10);
        let compact = costs.report(Span::Start, costs.spent(Span::Start), true);
        assert_eq!(compact["columns"].as_array().unwrap().len(), compact["parts"][0].as_array().unwrap().len());
        assert_eq!(compact["parts"][0][0], "fight");
        assert_eq!(compact["parts"][0][3], 6.0);
    }

    #[test]
    fn a_window_is_what_came_since_the_last_and_the_start_is_all() {
        let mut costs = costs();
        costs.tick(&step(0, 0, &[(0, 1000)]), &[0, 0]);
        costs.tick(&step(0, 0, &[(0, 3000)]), &[0, 0]);
        assert_eq!(costs.lines(Span::Window), costs.lines(Span::Start));
        costs.end_window();
        assert!(costs.lines(Span::Window).is_empty());
        assert_eq!(costs.ticks(Span::Window), 0);
        costs.tick(&step(0, 0, &[(1, 5000)]), &[0, 7000]);
        let window: Vec<(&str, f64)> = costs.lines(Span::Window).iter().map(|l| (l.name, l.mean)).collect();
        assert_eq!(window, [("hash", 7.0), ("fight", 5.0)]);
        let start: Vec<(&str, u64, f64)> = costs.lines(Span::Start).iter().map(|l| (l.name, l.ran, l.max)).collect();
        assert_eq!(start, [("hash", 1, 7.0), ("fight", 1, 5.0), ("walk", 2, 3.0)]);
        assert_eq!(costs.ticks(Span::Start), 3);
    }

    #[test]
    fn a_batch_settles_to_what_its_ticks_put_in_one_by_one_say() {
        let (mut at_once, mut batched, mut batch) = (costs(), costs(), Batch::default());
        let mut settled = 0;
        for tick in 0..3000u64 {
            let ran: &[(usize, u64)] = match tick % 3 {
                0 => &[(0, 4000), (1, 30_000), (2, 70 + tick * 1_000_000)],
                1 => &[(0, 5000 + tick)],
                _ => &[],
            };
            let step = step(tick, if tick % 7 == 0 { 2000 } else { 0 }, ran);
            let parts = [tick % 5 * 100, 900];
            at_once.tick(&step, &parts);
            if batch.tick(&step, &parts) {
                batched.settle(&mut batch);
                settled += 1;
            }
        }
        assert!(settled > 1, "a batch fills");
        batched.settle(&mut batch);
        batched.settle(&mut batch);
        assert_eq!(at_once.lines(Span::Start), batched.lines(Span::Start));
        assert_eq!(at_once.whole(Span::Start), batched.whole(Span::Start));
        assert_eq!(at_once.ticks(Span::Start), 3000);
        assert_eq!(batched.ticks(Span::Start), 3000);
    }

    #[test]
    fn one_ticks_costliest_and_the_table_for_people() {
        let mut costs = costs();
        let tick = step(0, 500, &[(0, 4000), (1, 90_000), (2, 10)]);
        assert_eq!(costs.costliest(&tick, &[6000, 0], 3), [("fight", 90_000), ("input", 6000), ("walk", 4000)]);
        costs.tick(&tick, &[6000, 0]);
        let text = table(&costs.lines(Span::Start), 1, 0.01);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("name") && lines[0].contains("mean µs"), "{text}");
        assert!(lines[1].starts_with("fight") && lines[1].contains("90.00"), "{text}");
        assert!(lines.last().unwrap().starts_with("(2 more)"), "{text}");
    }
}
