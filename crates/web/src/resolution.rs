//! Dynamic resolution: the scene's resolution per side follows what the frames cost, so a GPU that
//! cannot keep up draws fewer pixels rather than fewer frames, and one with room draws the preset's
//! own ([`Resolution`]). Pure: no clock, no I/O, nothing allocated after it is made. The page hands
//! it every frame it shows (when, what the page's thread spent on it, the GPU time of a frame whose
//! timestamps came back with it), and applies a [`Change`] when one comes back.
//!
//! **What it decides on.** Never one frame: every second ([`WINDOW_MS`]) the frames of the second
//! are taken together, by their median and their 90th percentile, and a frame whose gap was a
//! hitch (more than [`HITCH`] times the median: a load, a shader compiled) is left out of the
//! pace; a second mostly made of hitches says nothing, and a gap longer than [`PAUSE_MS`] (a
//! hidden tab, a long load) is no frame at all: the second is dropped and the next one waits a
//! moment ([`RESUME_MS`]). The figure for the GPU's load is:
//!
//! - **with timestamps** (WebGPU's `timestamp-query`): the median GPU time, or the 90th percentile
//!   eased by [`SPIKE`] where the heavy frames stand out;
//! - **without** (WebGL2, an adapter without timestamps): worked out from the frames' gaps. A
//!   frame waits for the slower of the page's thread and the GPU, and for the display. Frames
//!   that come no slower than the display's refresh (within [`LATE`]) say only that the GPU kept
//!   up: its load is unknown, and taken as [`ASSUMED`] of the pace to climb by (at the pace, so
//!   no room, where they still miss a beat now and then: a pace over [`TIGHT`] of the beat).
//!   Frames that come late while the page's own work explains less than [`OWN`] of the pace
//!   waited for something else: the GPU, it is taken, at the pace (the mean gap, which a GPU a
//!   little over its budget shows where a median rounds it to the display's beat). Late frames
//!   the page's own work explains (its 90th percentile, rounded up to the display's beat) are the
//!   CPU's, and say nothing of the GPU. A step down so decided goes at most [`GAPS_RUNGS`] rungs
//!   unless the frames take over twice their budget, and whether it helped tells the rest (below).
//!
//! **What a frame may cost** (its budget): the display's period, measured: [`BASE_HZ`]'s until
//! frames come faster, then the shortest steady gap between frames (the 10th percentile of a
//! second, over every second the page was shown, menus and loading screens too); slower again
//! only on evidence (frames that had room by the timestamps and still came no faster, or a step
//! down that changed nothing of frames steadily slower than thought). It is never chased at the
//! cost of more than [`FAST_RUNGS`] steps of resolution: a display faster than [`BASE_HZ`] whose
//! rate needs more is held to `BASE_HZ` (a 144 Hz display on a GPU that draws 100 frames keeps
//! the preset's resolution; one that would need two steps less for its 144 gets them). And never
//! less than the page's own work takes: a slow CPU is no reason to draw fewer pixels.
//!
//! **What a scale costs**: a frame's GPU time is a fixed part (shadows, culling, simulations, the
//! upscale and the HUD at the screen's size) and a part that follows the area drawn, `cost(s) =
//! fixed + area × s²`. Their ratio starts at [`AREA_PRIOR`] of a frame at the screen's own
//! resolution being the area's and is learned from each step taken (the figures before and
//! after), within [`AREA_LEAST`] and [`AREA_MOST`], and drifts back towards the prior over
//! [`DOUBT_S`].
//!
//! **What it does.** Scales are rungs from the preset's own (the ceiling, never exceeded) down
//! by [`RUNG`] per side to the renderer's least (never below). Two slow seconds in a row (the
//! figure over [`FULL`] of the budget) go straight down to the largest rung predicted to cost at
//! most [`GOOD`] of it; where none does, to the largest within the budget, else within
//! [`NEAR_LEAST`] of what the least would cost; not at all if that saves less than [`WORTH`] of
//! the frame. The first second after a step judges it. A step down that saved less than
//! [`HELPED`] of what was predicted did not help (the frames waited for something else) and is
//! undone at once ([`Why::NoHelp`]); what it showed of the area's share is taken whole, so it is
//! not tried again until that wears off, four times slower after each. Measured by timestamps,
//! a step down that went further than it had to comes back up at once to the rung that is
//! enough.
//!
//! Up after quiet seconds in a row, each with a rung above predicted within [`GOOD`] of the
//! budget, to the largest such rung (one rung at a time where the load is assumed). How many is
//! the patience: [`PATIENCE`] at first, at least [`PATIENCE_GROWTH`] times that after a step down.
//! A climb is on trial for [`TRIAL_MS`]: one slow second takes it back down to where it came
//! from, and the next climb waits [`PATIENCE_GROWTH`] times the longest it has waited (at most
//! [`MOST_PATIENCE`]); a climb that holds through its trial waits only [`PATIENCE`] again. Where
//! the rung it last stepped down to is predicted to cost less than [`BETTER`] of what it measured
//! there just after (a hard place left), all that waiting is forgotten. [`Resolution::restart`]
//! (a changed preset, a manual setting) starts afresh at the ceiling, the display's refresh
//! kept. So a machine that cannot hold the preset's own settles after a step or two, and tries
//! again rarely (in the simulations of the tests, at most three changes in ten minutes with
//! timestamps; without them a few climbs on trial, ever further apart).

use serde::{Deserialize, Serialize};

/// How long frames are gathered before each decision, ms.
pub const WINDOW_MS: f64 = 1000.0;
/// The most frames a second keeps (a faster display closes its second early).
const CAPACITY: usize = 512;
/// The fewest frames a second decides on.
const MIN_FRAMES: usize = 8;
/// The fewest frames a second measures the display's refresh by.
const REFRESH_FRAMES: usize = 20;
/// A gap longer than this is no frame but a pause (a hidden tab, a long load), ms.
pub const PAUSE_MS: f64 = 250.0;
/// A gap over this many times its second's median is a hitch, left out of the pace...
pub const HITCH: f32 = 3.0;
/// ...and a second whose hitches took more than this share of it says nothing.
const HITCHED: f32 = 0.25;
/// After a change, frames are not counted for this long (ms) and this many frames: the targets
/// are made anew, and timestamps of frames drawn before it are still coming back.
const SETTLE_MS: f64 = 300.0;
const SETTLE_FRAMES: u32 = 6;
/// After a pause, or when play becomes the page's again, ms.
pub const RESUME_MS: f64 = 1000.0;

/// Over this share of its budget a frame is slow...
pub const FULL: f32 = 0.90;
/// ...and a change aims at most at this share, or the next heavy moment is too much again.
pub const GOOD: f32 = 0.80;
/// The 90th percentile of the GPU's times, eased by this, stands for the load where the heavy
/// frames stand out from the median.
pub const SPIKE: f32 = 0.85;
/// Slow seconds in a row before a step down: one alone is a moment (something loading), but
/// enough to undo a climb on trial.
pub const SLOW_SECONDS: u32 = 2;
/// Quiet seconds (each with room for the climb) before a climb...
pub const PATIENCE: u32 = 6;
/// ...how many times longer after a step down, and again after each climb that failed (from the
/// longest it waited since the place was last a better one), at most [`MOST_PATIENCE`].
pub const PATIENCE_GROWTH: u32 = 4;
pub const MOST_PATIENCE: u32 = 240;
/// A climb followed by a step down within this long failed (ms); one that held so long holds:
/// the next climb waits only [`PATIENCE`].
pub const TRIAL_MS: f64 = 20_000.0;
/// A place where the rung it stepped down to costs less than this share of what it cost then is a
/// better one: everything learned of waiting is forgotten.
pub const BETTER: f32 = 0.5;
/// Each rung's scale per side, as a share of the one above (about 85% of its pixels).
pub const RUNG: f32 = 0.92;
/// The most rungs.
const RUNGS: usize = 24;
/// The last rung above the least is at least this much above it (no sliver of a step).
const LAST_RUNG: f32 = 1.04;
/// A step down saving less than this share of the frame is not worth being seen.
pub const WORTH: f32 = 0.08;
/// Where no rung meets the budget: the largest within this much of what the least would cost.
pub const NEAR_LEAST: f32 = 1.1;

/// The share of a frame's GPU time at the screen's own resolution that follows the area, at
/// first...
pub const AREA_PRIOR: f32 = 0.65;
/// ...and as learned, at least and at most.
pub const AREA_LEAST: f32 = 0.15;
pub const AREA_MOST: f32 = 0.95;
/// How far one step's evidence moves what was learned (in the ratio's logarithm).
const LEARN: f32 = 0.5;
/// What was learned drifts back to the prior over this many seconds, four times longer after
/// each step down that did not help, at most [`MOST_DOUBT_S`].
pub const DOUBT_S: f32 = 60.0;
const DOUBT_GROWTH: f32 = 4.0;
pub const MOST_DOUBT_S: f32 = 600.0;
/// A step down that saved less than this share of what was predicted did not help.
pub const HELPED: f32 = 1.0 / 3.0;

/// Without timestamps: frames slower than the display's refresh by more than this are late...
pub const LATE: f32 = 1.05;
/// ...unless the page's own work explains them: its 90th percentile taken as this share of the
/// page's frame (the browser's own work is the rest), rounded up to the display's beat...
pub const OWN: f32 = 0.85;
/// ...and frames on time leave the GPU's load unknown: taken as this share of their pace, unless
/// they still miss a beat now and then (their pace over [`TIGHT`] of the display's): then at
/// their pace, which leaves no room to climb.
pub const ASSUMED: f32 = 0.5;
pub const TIGHT: f32 = 1.02;
/// A step down on a load so worked out goes at most this many rungs, unless the frames take over
/// twice their budget.
pub const GAPS_RUNGS: usize = 2;

/// The rate held to where the display's own would cost too much resolution, Hz...
pub const BASE_HZ: f32 = 60.0;
const BASE_MS: f32 = 1000.0 / BASE_HZ;
/// ...which is when it needs more than this many rungs below the ceiling (one more to keep it).
pub const FAST_RUNGS: usize = 2;
/// The fastest display believed, ms a frame.
const FASTEST_REFRESH_MS: f32 = 2.0;
/// A second whose frames came this much slower than the refresh while they had room...
const SLOWER_DISPLAY: f32 = 1.15;
/// ...this many seconds in a row, and the display is a slower one (timestamps only)...
const RAISE_SECONDS: u32 = 5;
/// ...room being GPU and own work under this share of the gap.
const ROOM: f32 = 0.5;

/// Why the scale changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Two slow seconds: the GPU over its budget.
    Slow,
    /// Quiet seconds with room for a larger picture.
    Room,
    /// A step down that did not make the frames faster, undone.
    NoHelp,
}

impl Why {
    /// As the flight log says it.
    pub fn name(self) -> &'static str {
        match self {
            Why::Slow => "slow",
            Why::Room => "room",
            Why::NoHelp => "no help",
        }
    }
}

/// Where the figure for the GPU's load came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    /// The GPU's own timestamps.
    Gpu,
    /// Worked out from the frames' gaps and the page's own work.
    Gaps,
}

/// A change of scale, and the second it was decided on: what a report shows of why the picture
/// went soft (or sharp again).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub from: f32,
    pub to: f32,
    pub why: Why,
    pub clock: Clock,
    /// The figure for the GPU's load, ms (none: unknown, frames on time without timestamps).
    pub gpu_ms: Option<f32>,
    /// The frames' pace (mean gap, hitches left out), and the page's own work (median), ms.
    pub frame_ms: f32,
    pub work_ms: f32,
    /// What a frame may cost, and the display's refresh as measured, ms.
    pub budget_ms: f32,
    pub refresh_ms: f32,
    /// The share of the GPU's time at the ceiling that follows the area, as learned.
    pub area: f32,
    /// Quiet seconds a climb waits for now.
    pub patience: u32,
}

/// A second's figures (see the [module docs](self)).
#[derive(Clone, Copy, Debug)]
struct Figures {
    /// The shortest steady gap (10th percentile of every frame's).
    fastest: f32,
    /// The mean gap, hitches left out.
    pace: f32,
    /// The page's own work: median and 90th percentile.
    work: f32,
    work_high: f32,
    /// The GPU's times: median and 90th percentile (none without enough of them).
    gpu: Option<(f32, f32)>,
}

/// The frames of the second being gathered.
struct Window {
    start_ms: f64,
    len: usize,
    gap: [f32; CAPACITY],
    work: [f32; CAPACITY],
    /// NaN: no timestamps came back with the frame.
    gpu: [f32; CAPACITY],
    counted: [bool; CAPACITY],
    sorted: [f32; CAPACITY],
}

impl Window {
    fn start(&mut self, now_ms: f64) {
        self.start_ms = now_ms;
        self.len = 0;
    }

    fn push(&mut self, gap: f32, work: f32, gpu: f32, counted: bool) {
        let i = self.len;
        (self.gap[i], self.work[i], self.gpu[i], self.counted[i]) = (gap, work, gpu, counted);
        self.len += 1;
    }

    fn full(&self) -> bool {
        self.len == CAPACITY
    }

    /// `q` (0..1) of what `pick` gives of each frame `keep` keeps, NaN left out; none if empty.
    fn quantiles<const N: usize>(
        &mut self,
        q: [f32; N],
        pick: impl Fn(&Window, usize) -> Option<f32>,
    ) -> Option<[f32; N]> {
        let mut n = 0;
        for i in 0..self.len {
            if let Some(v) = pick(self, i).filter(|v| v.is_finite()) {
                self.sorted[n] = v;
                n += 1;
            }
        }
        let sorted = &mut self.sorted[..n];
        if sorted.is_empty() {
            return None;
        }
        sorted.sort_unstable_by(f32::total_cmp);
        Some(q.map(|q| sorted[((n - 1) as f32 * q).round() as usize]))
    }

    /// The display's shortest steady gap over every frame of the second.
    fn fastest(&mut self) -> Option<f32> {
        if self.len < REFRESH_FRAMES {
            return None;
        }
        self.quantiles([0.1], |w, i| Some(w.gap[i])).map(|[p]| p)
    }

    /// The second's figures over its counted frames; none where they say nothing.
    fn figures(&mut self, fastest: f32) -> Option<Figures> {
        let counted = (0..self.len).filter(|&i| self.counted[i]).count();
        if counted < MIN_FRAMES {
            return None;
        }
        let [median] = self.quantiles([0.5], |w, i| w.counted[i].then_some(w.gap[i]))?;
        let (mut kept, mut kept_ms, mut all_ms) = (0u32, 0.0f32, 0.0f32);
        for i in (0..self.len).filter(|&i| self.counted[i]) {
            all_ms += self.gap[i];
            if self.gap[i] <= HITCH * median {
                kept += 1;
                kept_ms += self.gap[i];
            }
        }
        if all_ms - kept_ms > HITCHED * all_ms {
            return None;
        }
        let [work, work_high] = self.quantiles([0.5, 0.9], |w, i| w.counted[i].then_some(w.work[i]))?;
        let timed = (0..self.len).filter(|&i| self.counted[i] && self.gpu[i].is_finite()).count();
        let gpu = if timed >= MIN_FRAMES / 2 && timed * 4 >= counted {
            self.quantiles([0.5, 0.9], |w, i| w.counted[i].then_some(w.gpu[i])).map(|[m, h]| (m, h))
        } else {
            None
        };
        Some(Figures { fastest, pace: kept_ms / kept as f32, work, work_high, gpu })
    }
}

/// A step taken, judged by the first second after it.
#[derive(Clone, Copy, Debug)]
struct Step {
    from: usize,
    to: usize,
    why: Why,
    clock: Clock,
    /// The load before it (none: unknown), and what it was predicted to be after.
    cost: Option<f32>,
    predicted: f32,
    /// The display's shortest gap before it.
    fastest: f32,
}

/// A climb, until it held or failed.
#[derive(Clone, Copy, Debug)]
struct Climb {
    at: f64,
    from: usize,
}

/// The scene's resolution under dynamic resolution (see the [module docs](self)).
pub struct Resolution {
    least: f32,
    rungs: [f32; RUNGS],
    count: usize,
    rung: usize,
    /// The area's part of a frame over its fixed part, at scale 1 (`cost(s) ∝ 1 + area × s²`).
    area: f32,
    doubt_s: f32,
    /// The display's period, ms: [`BASE_HZ`]'s until frames come faster, slower only on evidence.
    refresh: f32,
    raising: u32,
    /// Chasing the display's own refresh (above [`BASE_HZ`]).
    fast: bool,
    last_ms: Option<f64>,
    gpu_frame: Option<u64>,
    steering: bool,
    settle_until: f64,
    since_change: u32,
    slow: u32,
    quiet: u32,
    patience: u32,
    /// The longest patience since the place was last a better one: what a failed climb grows.
    most: u32,
    climb: Option<Climb>,
    /// The rung it last stepped down to and what a frame cost there then, measured.
    hard: Option<(usize, f32)>,
    step: Option<Step>,
    window: Box<Window>,
}

impl Resolution {
    /// Between the renderer's least scale and the preset's own (`ceiling`), at the ceiling.
    pub fn new(least: f32, ceiling: f32) -> Resolution {
        let window = Box::new(Window {
            start_ms: 0.0,
            len: 0,
            gap: [0.0; CAPACITY],
            work: [0.0; CAPACITY],
            gpu: [f32::NAN; CAPACITY],
            counted: [false; CAPACITY],
            sorted: [0.0; CAPACITY],
        });
        let mut resolution = Resolution {
            least: if least.is_finite() && least > 0.0 { least } else { 1.0 },
            rungs: [0.0; RUNGS],
            count: 0,
            rung: 0,
            area: prior(),
            doubt_s: DOUBT_S,
            refresh: BASE_MS,
            raising: 0,
            fast: false,
            last_ms: None,
            gpu_frame: None,
            steering: false,
            settle_until: 0.0,
            since_change: 0,
            slow: 0,
            quiet: 0,
            patience: PATIENCE,
            most: PATIENCE,
            climb: None,
            hard: None,
            step: None,
            window,
        };
        resolution.restart(ceiling);
        resolution
    }

    /// Start afresh at `ceiling` (a changed preset, a manual setting): everything learned of the
    /// frames' cost forgotten, the display's refresh kept.
    pub fn restart(&mut self, ceiling: f32) {
        let ceiling = if ceiling.is_finite() { ceiling.max(self.least) } else { self.least };
        self.count = 0;
        let mut scale = ceiling;
        while self.count < RUNGS - 1 && scale >= self.least * LAST_RUNG {
            self.rungs[self.count] = scale;
            self.count += 1;
            scale *= RUNG;
        }
        self.rungs[self.count] = self.least;
        self.count += 1;
        (self.rung, self.area, self.doubt_s, self.fast) = (0, prior(), DOUBT_S, false);
        (self.slow, self.quiet, self.patience, self.most) = (0, 0, PATIENCE, PATIENCE);
        (self.climb, self.hard, self.step) = (None, None, None);
        self.steering = false;
        if let Some(now) = self.last_ms {
            self.window.start(now);
        }
    }

    /// The scale the scene is drawn at now, per side.
    pub fn scale(&self) -> f32 {
        self.rungs[self.rung]
    }

    /// The display's refresh as measured, ms a frame.
    pub fn refresh_ms(&self) -> f32 {
        self.refresh
    }

    /// A frame the page showed at `now_ms` (its clock; hand none of a hidden page's): what the
    /// page's thread spent on it (`work_ms`), the GPU time of a frame whose timestamps came back
    /// with it (`gpu`: its number and ms; the same frame again counts once), and whether it is
    /// one of play the resolution steers by (`steer`: Auto on, nothing over the game). A change of
    /// scale, when it decides one.
    pub fn frame(&mut self, now_ms: f64, work_ms: f64, gpu: Option<(u64, f64)>, steer: bool) -> Option<Change> {
        let gpu = match gpu {
            Some((frame, ms)) if self.gpu_frame != Some(frame) => {
                self.gpu_frame = Some(frame);
                ms as f32
            }
            _ => f32::NAN,
        };
        if !now_ms.is_finite() {
            return None;
        }
        let Some(last) = self.last_ms.replace(now_ms) else {
            self.window.start(now_ms);
            return None;
        };
        let gap = now_ms - last;
        if gap == 0.0 {
            return None;
        }
        if !(0.0..=PAUSE_MS).contains(&gap) {
            // A pause, or a clock set back.
            self.interrupted(now_ms);
            return None;
        }
        if steer != self.steering {
            self.steering = steer;
            self.calm(now_ms);
        }
        self.since_change = self.since_change.saturating_add(1);
        let counted = steer && now_ms >= self.settle_until && self.since_change >= SETTLE_FRAMES;
        let work = if work_ms.is_finite() { work_ms.max(0.0) as f32 } else { 0.0 };
        let gpu = if gpu.is_finite() && gpu > 0.0 { gpu } else { f32::NAN };
        self.window.push(gap as f32, work, gpu, counted);
        if (now_ms - self.window.start_ms < WINDOW_MS || self.window.len < MIN_FRAMES) && !self.window.full() {
            return None;
        }
        let change = self.close(now_ms);
        self.window.start(now_ms);
        change
    }

    /// A pause: the second gathered says nothing, and the next waits a moment.
    fn interrupted(&mut self, now_ms: f64) {
        self.window.start(now_ms);
        self.calm(now_ms);
    }

    /// Play stopped or started being what is steered by: nothing gathered so far counts.
    fn calm(&mut self, now_ms: f64) {
        (self.slow, self.quiet) = (0, 0);
        self.settle_until = now_ms + RESUME_MS;
    }

    fn close(&mut self, now_ms: f64) -> Option<Change> {
        let fastest = self.window.fastest();
        if let Some(fastest) = fastest {
            let fastest = fastest.max(FASTEST_REFRESH_MS);
            self.refresh = self.refresh.min(fastest);
        }
        let fastest = fastest.unwrap_or(self.refresh);
        let Some(figures) = self.window.figures(fastest) else {
            if self.steering && now_ms >= self.settle_until {
                // A second of hitches (something loading): no streak runs through it.
                (self.slow, self.quiet) = (0, 0);
            }
            return None;
        };
        self.decide(now_ms, figures)
    }

    /// The GPU's load in a second (none: unknown), what to climb by, and where it came from (see
    /// the [module docs](self)).
    fn load(&self, f: &Figures) -> (Option<f32>, f32, Clock) {
        match f.gpu {
            Some((median, high)) => {
                let load = median.max(high * SPIKE);
                (Some(load), load, Clock::Gpu)
            }
            None => {
                let own = (((f.work_high / OWN) / self.refresh).ceil().max(1.0) * self.refresh).max(self.refresh);
                let late = f.pace > LATE * own;
                let tight = f.pace > TIGHT * own;
                (late.then_some(f.pace), if tight { f.pace } else { ASSUMED * f.pace }, Clock::Gaps)
            }
        }
    }

    fn decide(&mut self, now_ms: f64, f: Figures) -> Option<Change> {
        let (cost, load, clock) = self.load(&f);
        self.relax();
        if let Some(change) = self.step.take().and_then(|step| self.judge(step, cost, clock, &f)) {
            return Some(self.change(now_ms, change.0, change.1, cost, clock, &f));
        }
        self.raise_refresh(&f);
        if self.climb.is_some_and(|c| now_ms - c.at >= TRIAL_MS) {
            // The climb held.
            (self.climb, self.patience) = (None, PATIENCE);
        }
        let budget = self.budget(load, f.work);
        self.slow = if cost.is_some_and(|c| c > FULL * budget) { self.slow + 1 } else { 0 };
        if self.slow > 0 {
            self.quiet = 0;
            // A climb on trial falls back after one slow second; otherwise one is a moment.
            let trial = self.climb.is_some_and(|c| now_ms - c.at < TRIAL_MS);
            if self.slow < SLOW_SECONDS && !trial {
                return None;
            }
            return self.step_down(now_ms, load, budget, cost, clock, &f);
        }
        self.climb_up(now_ms, load, budget, cost, clock, &f)
    }

    /// Two slow seconds: down to the rung predicted to fit (see the [module docs](self)).
    fn step_down(
        &mut self,
        now_ms: f64,
        load: f32,
        budget: f32,
        cost: Option<f32>,
        clock: Clock,
        f: &Figures,
    ) -> Option<Change> {
        self.slow = 0;
        let mut to = self.best(load, budget);
        if clock == Clock::Gaps && f.pace <= 2.0 * budget {
            to = to.min(self.rung + GAPS_RUNGS);
        }
        let now = self.predicted(load, self.rung);
        let to = match self.climb.take().filter(|c| now_ms - c.at < TRIAL_MS) {
            // A climb that failed: back to where it came from (or less far, as predicted), and
            // the next waits longer.
            Some(climb) => {
                self.patience = (self.most * PATIENCE_GROWTH).min(MOST_PATIENCE);
                to.min(climb.from).max(self.rung + 1)
            }
            None => {
                if to <= self.rung || now - self.predicted(load, to) < WORTH * load {
                    return None;
                }
                self.patience = self.patience.max(PATIENCE * PATIENCE_GROWTH);
                to
            }
        };
        self.most = self.most.max(self.patience);
        self.step = Some(Step {
            from: self.rung,
            to,
            why: Why::Slow,
            clock,
            cost,
            predicted: self.predicted(load, to),
            fastest: f.fastest,
        });
        Some(self.change(now_ms, to, Why::Slow, cost, clock, f))
    }

    /// A second with room: up, after enough of them in a row (see the [module docs](self)).
    fn climb_up(
        &mut self,
        now_ms: f64,
        load: f32,
        budget: f32,
        cost: Option<f32>,
        clock: Clock,
        f: &Figures,
    ) -> Option<Change> {
        if self.rung == 0 {
            self.quiet = 0;
            return None;
        }
        let measured = cost.is_some();
        let target = GOOD * budget;
        let up = match measured {
            true => (0..self.rung).find(|&r| self.predicted(load, r) <= target),
            false => Some(self.rung - 1).filter(|&r| self.predicted(load, r) <= target),
        };
        let Some(up) = up else {
            self.quiet = 0;
            return None;
        };
        if measured && self.hard.is_some_and(|(rung, hard)| self.predicted(load, rung) < BETTER * hard) {
            // A better place than the one that made it step down.
            (self.hard, self.patience, self.most) = (None, PATIENCE, PATIENCE);
        }
        self.quiet += 1;
        if self.quiet < self.patience {
            return None;
        }
        self.quiet = 0;
        self.climb = Some(Climb { at: now_ms, from: self.rung });
        self.step = Some(Step {
            from: self.rung,
            to: up,
            why: Why::Room,
            clock,
            cost,
            predicted: self.predicted(load, up),
            fastest: f.fastest,
        });
        Some(self.change(now_ms, up, Why::Room, cost, clock, f))
    }

    /// The first second after `step`: what it taught of the area's share, and whether a step
    /// down helped (if not, the rung to go back to) or went further than it had to (the rung
    /// that was enough).
    fn judge(&mut self, step: Step, cost: Option<f32>, clock: Clock, f: &Figures) -> Option<(usize, Why)> {
        let (from, to) = (self.rungs[step.from], self.rungs[step.to]);
        match (step.cost, cost) {
            (Some(before), Some(after)) if step.clock == clock => {
                if step.why == Why::Slow && before - after < HELPED * (before - step.predicted) {
                    // It did not help: the frames waited for something else. What it shows of
                    // the area's share is taken whole, so it is not tried again until that wears
                    // off, four times slower each time.
                    self.area = area_from(from, before, to, after);
                    self.doubt_s = (self.doubt_s * DOUBT_GROWTH).min(MOST_DOUBT_S);
                    (self.hard, self.climb) = (None, None);
                    // Frames as steady before as after, slower than the display was thought to
                    // be: that is the display's (or the browser's) beat.
                    let steady = (f.fastest - step.fastest).abs() <= 0.05 * step.fastest;
                    if clock == Clock::Gaps && steady && f.fastest > SLOWER_DISPLAY * self.refresh {
                        self.refresh = f.fastest;
                    }
                    return Some((step.from, Why::NoHelp));
                }
                self.learn(from, before, to, after);
                if step.why != Why::Slow {
                    return None;
                }
                if clock == Clock::Gpu {
                    self.hard = Some((step.to, after));
                }
                // Measured, it went further than it had to: back up as far as is enough.
                let target = GOOD * self.budget(after, f.work);
                let enough = (step.from + 1..step.to).find(|&r| self.predicted(after, r) <= target);
                enough.filter(|_| clock == Clock::Gpu).map(|r| (r, Why::Room))
            }
            (Some(before), None) if step.why == Why::Slow && clock == Clock::Gaps => {
                // On time now: the step saved at least what made the frames late.
                let bound = area_from(from, before, to, f.pace);
                if bound > self.area {
                    self.area = bound;
                }
                None
            }
            _ => None,
        }
    }

    /// The area's share as `(from, before)` → `(to, after)` shows it, folded into what was learned.
    fn learn(&mut self, from: f32, before: f32, to: f32, after: f32) {
        let seen = area_from(from, before, to, after);
        self.area = (self.area.ln() + LEARN * (seen.ln() - self.area.ln())).exp();
    }

    /// What was learned drifts back to the prior, a second's worth.
    fn relax(&mut self) {
        let prior = prior().ln();
        self.area = (self.area.ln() + (prior - self.area.ln()) / self.doubt_s).exp();
    }

    /// Frames came slower than the display was thought to be, with room, for long enough: the
    /// display (or the browser's beat) is slower. Only timestamps can say there was room.
    fn raise_refresh(&mut self, f: &Figures) {
        let roomy = f.gpu.is_some_and(|(_, high)| high < ROOM * f.fastest) && f.work_high < ROOM * f.fastest;
        self.raising = if roomy && f.fastest > SLOWER_DISPLAY * self.refresh { self.raising + 1 } else { 0 };
        if self.raising >= RAISE_SECONDS {
            (self.refresh, self.raising) = (f.fastest, 0);
        }
    }

    /// What a frame may cost, ms (see the [module docs](self)), for a load of `load` now.
    fn budget(&mut self, load: f32, work: f32) -> f32 {
        let refresh = self.refresh;
        let base = refresh.max(BASE_MS).max(work);
        if refresh >= 0.95 * BASE_MS {
            self.fast = false;
            return base;
        }
        let fast = refresh.max(work);
        let reach = self.best(load, fast);
        self.fast = reach <= FAST_RUNGS + usize::from(self.fast);
        if self.fast { fast } else { base }
    }

    /// The rung whose frame is predicted to fit `budget` (see the [module docs](self)).
    fn best(&self, load: f32, budget: f32) -> usize {
        let last = self.count - 1;
        let fits = |target: f32| (0..self.count).find(|&r| self.predicted(load, r) <= target);
        fits(GOOD * budget)
            .or_else(|| fits(budget))
            .unwrap_or_else(|| fits(NEAR_LEAST * self.predicted(load, last)).unwrap_or(last))
    }

    /// What a frame costs at rung `r`, for a load of `load` at the present one.
    fn predicted(&self, load: f32, r: usize) -> f32 {
        let (s, now) = (self.rungs[r], self.rungs[self.rung]);
        load * (1.0 + self.area * s * s) / (1.0 + self.area * now * now)
    }

    fn change(&mut self, now_ms: f64, to: usize, why: Why, cost: Option<f32>, clock: Clock, f: &Figures) -> Change {
        let from = self.scale();
        self.rung = to;
        self.settle_until = now_ms + SETTLE_MS;
        (self.since_change, self.slow, self.quiet) = (0, 0, 0);
        let ceiling = self.rungs[0] * self.rungs[0];
        Change {
            from,
            to: self.scale(),
            why,
            clock,
            gpu_ms: cost,
            frame_ms: f.pace,
            work_ms: f.work,
            budget_ms: self.budget_now(f.work),
            refresh_ms: self.refresh,
            area: self.area * ceiling / (1.0 + self.area * ceiling),
            patience: self.patience,
        }
    }

    /// The budget as it stands (for a report).
    fn budget_now(&self, work: f32) -> f32 {
        let refresh = self.refresh;
        if self.fast { refresh.max(work) } else { refresh.max(BASE_MS).max(work) }
    }
}

/// The area's part over the fixed part (at scale 1) at the prior's share at scale 1.
fn prior() -> f32 {
    AREA_PRIOR / (1.0 - AREA_PRIOR)
}

/// The area's part over the fixed part (at scale 1) that a frame costing `before` at scale `from`
/// and `after` at `to` shows, within the bounds.
fn area_from(from: f32, before: f32, to: f32, after: f32) -> f32 {
    let (least, most) = (AREA_LEAST / (1.0 - AREA_LEAST), AREA_MOST / (1.0 - AREA_MOST));
    let (a1, a2, r) = (from * from, to * to, before / after);
    if !(r.is_finite() && r > 0.0) || (a1 - a2).abs() < 1e-6 {
        return prior();
    }
    // r = (1 + k a1) / (1 + k a2)
    let k = (r - 1.0) / (a1 - r * a2);
    if k.is_finite() && k > 0.0 {
        k.clamp(least, most)
    } else if (r - 1.0) * (a1 - a2) > 0.0 {
        // The cost followed the area more than the area alone could.
        most
    } else {
        least
    }
}

#[cfg(test)]
mod tests;
