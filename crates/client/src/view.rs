//! Turning network states into smooth motion on screen.
//!
//! A client shows two timelines at once, the standard split for server-authoritative games:
//!
//! - **The present**, for what the player controls: the [`Predictor`](crate::Predictor)'s world,
//!   interpolated between local ticks, with corrections eased out by a [`Smoother`].
//! - **The recent past**, for everyone else: a [`Timeline`] of authoritative states, played back a
//!   little behind the newest one so there are always two real states to interpolate between.
//!   Other actors are never guessed, so they never jump back when a guess turns out wrong. What
//!   the rules move in steps rather than strides (a ledge stepped up onto in one tick, a box
//!   pushed out of a block) can be eased out with [`Steps`], so it rises or slides there instead
//!   of popping.

use std::collections::{BTreeMap, VecDeque};

use integra_kernel::math::Vec3;
use integra_kernel::{EntityId, Game, Partition, SnapshotError, World};

pub use integra_kernel::math::TELEPORT_DISTANCE;

/// How many authoritative states to keep at most (two seconds at the server's default 60 Hz, four
/// at 30). The storage of states let go is kept too, for the states to come
/// ([`Timeline::push_snapshot`]), so long as the two together are no more than this.
const MAX_STATES: usize = 128;
/// How long the timeline remembers how late states arrived, in seconds: the delay it plays back
/// with covers the latest arrival in this window.
const LATENESS_WINDOW: f64 = 1.5;
/// The most lateness (seconds beyond the earliest arrival in the window) the playback delay is
/// stretched to cover. A state later than that was held up by a stall (TCP hands over what a
/// stalled link held back all at once): covering it would draw everyone a stall's length in the
/// past for the whole window, further back than lag compensation rewinds. Such a state, and every
/// state that came with it, is not counted: the clock waits through the stall and then catches up.
const MAX_BUFFER: f64 = 0.15;
/// States that arrive within this of one another (seconds) came in one burst.
const BURST: f64 = 0.005;
/// The margin the playback delay keeps for arrivals a little later than any in the window: this
/// many seconds...
const MARGIN: f64 = 0.001;
/// ...and this share of the spread of the arrivals in it.
const MARGIN_SHARE: f64 = 0.1;

/// How far behind the earliest a state could arrive a timeline plays it, in seconds, when states
/// arrive up to `spread` seconds later than that (before the interval between states): the spread
/// as far as it is jitter ([`MAX_BUFFER`] at most: later is a stall, which is waited through, not
/// covered), and a margin on top for arrivals a little later than any seen. On a link one way
/// `latency` plus up to `jitter` more, others are drawn `latency + jitter_buffer(jitter)` and a
/// state interval behind the present.
pub fn jitter_buffer(spread: f64) -> f64 {
    let spread = spread.clamp(0.0, MAX_BUFFER);
    spread + MARGIN + MARGIN_SHARE * spread
}
/// Behind its target by more than this (seconds), the clock catches up as after a stall: faster,
/// up to [`CATCH_UP_RATE`], until it is there. Less is jitter, and is steered out gently.
const CATCH_UP_BEYOND: f64 = 0.05;
/// How fast a stall is caught up: the lag shrinks with this time constant (seconds)…
const CATCH_UP_TIME: f64 = 0.2;
/// …the clock running at least this much faster than real time until it is there…
const CATCH_UP_LEAST: f64 = 0.25;
/// …and at most this many times real time: others fast-forward along the path they took rather
/// than jump to its end.
const CATCH_UP_RATE: f64 = 3.0;
/// Behind by more than this (seconds: a long stall, a hidden tab), the clock jumps to its target.
const MAX_CATCH_UP: f64 = 2.0;

/// Authoritative states, replayed slightly in the past for drawing other actors.
///
/// The playback delay is measured, not assumed: each state's *arrival offset* (local arrival time
/// minus its tick's time) says how late the network delivered it. The clock plays tick `k` at
/// local time `k · period + D`, where `D` is the largest offset seen over the last
/// [`LATENESS_WINDOW`], plus the interval between states (drawing between states `k` and
/// `k + n` needs `k + n`), plus a small margin ([`jitter_buffer`]): every state of that window
/// would have been there in time. On a steady link that is barely more than the latency itself; jitter adds exactly as
/// much delay as it needs, and the delay shrinks again (gently) when the link calms down.
///
/// Lateness is jitter only up to [`MAX_BUFFER`]: a state held up longer than that came after a
/// stall, and the delay is not stretched for it. The clock waits for it, then catches up within
/// a fraction of a second, playing the states the link held back at up to [`CATCH_UP_RATE`] times
/// real time (it jumps only past [`MAX_CATCH_UP`]). Everyone is drawn about as far in the past as
/// before the stall, instead of a stall's length further back.
///
/// The interval is measured too: the server sends a state every `n` ticks (`--state-hz`, below
/// the tick rate), and `n` is the smallest gap in ticks between consecutive states over the
/// window. A state the server's writer dropped for a newer one (a wider gap now and then) is
/// lateness, not the rate: it may make the clock wait, as a late state does.
///
/// Arrival times should be when the message came off the network (not when a frame got round to
/// it), so that a slow frame does not make the network look late.
///
/// A state costs about the same however many come at once: each is restored in place
/// (`Partition::restore`: only what differs is loaded) into the storage of a state the timeline
/// let go (the clock passed it), or, with none spare (the timeline grows: its delay stretches, a
/// stall's states come in together), into a copy of the newest. A world is made from nothing only
/// for the first state: making one builds the game's schema and schedule, which costs many times
/// restoring a state. A state the caller holds as a world already (the predictor's confirmed
/// world, restored from it) is copied instead ([`Timeline::push_copy`]): its bytes are not read
/// again, and only the columns whose stamps are not the spare storage's are copied (one filled
/// the same way from an earlier state shares the stamps of every column that has not changed
/// since).
pub struct Timeline<G: Game> {
    states: VecDeque<Partition<G>>,
    /// The storage of states let go, the most recently let go last: the next states are restored
    /// into it ([`MAX_STATES`] bounds it with `states`).
    spare: Vec<Partition<G>>,
    /// The tick being drawn, fractional. Advances with local time, steered gently toward the
    /// playback target.
    clock: Option<f64>,
    /// `(arrival time, arrival offset, ticks since the state before)` of recent states, times in
    /// seconds; the first state has no gap.
    offsets: VecDeque<(f64, f64, Option<u64>)>,
    /// Playback offset computed for these arrivals and the current state interval.
    cached_offset: Option<f64>,
    /// Local time of the last `advance`.
    now: f64,
    waits: u32,
    /// How fast the clock ran in the last `advance`, as a share of real time.
    rate: f64,
    /// Catching up after a stall, until the clock is at its target.
    catching: bool,
    /// The ticks between states the server says it sends now ([`Timeline::declare_interval`]).
    declared: Option<u64>,
}

/// Two states and how far between them the clock is.
pub struct Sample<'a, G: Game> {
    pub from: &'a Partition<G>,
    pub to: &'a Partition<G>,
    pub alpha: f32,
}

impl<G: Game> Default for Timeline<G> {
    fn default() -> Self {
        Timeline {
            states: VecDeque::new(),
            spare: Vec::new(),
            clock: None,
            offsets: VecDeque::new(),
            cached_offset: None,
            now: 0.0,
            waits: 0,
            rate: 1.0,
            catching: false,
            declared: None,
        }
    }
}

impl<G: Game> Timeline<G> {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`Timeline::push`] the state of snapshot `bytes`, restored in place into spare storage or
    /// a copy of the newest state (see the type's docs). On error nothing is pushed.
    pub fn push_snapshot(&mut self, bytes: &[u8], now: f64) -> Result<(), SnapshotError> {
        let state = match self.spare.pop().or_else(|| self.states.back().map(Partition::fork)) {
            Some(mut state) => match state.restore(bytes) {
                Ok(()) => state,
                Err(error) => {
                    // A failed restore leaves the world as it was: still good storage.
                    self.recycle(state);
                    return Err(error);
                }
            },
            None => Partition::from_snapshot(bytes)?,
        };
        self.push(state, now);
        Ok(())
    }

    /// [`Timeline::push`] a copy of `state` (a world the caller keeps: the predictor's confirmed
    /// one), made in spare storage (`Clone::clone_from`: a column whose stamp is the state's
    /// already is not touched), or a fork of it with none spare. A state no newer than the newest
    /// is not copied at all.
    pub fn push_copy(&mut self, state: &Partition<G>, now: f64) {
        if self.states.back().is_some_and(|newest| state.tick() <= newest.tick()) {
            return;
        }
        let copy = match self.spare.pop() {
            Some(mut copy) => {
                copy.clone_from(state);
                copy
            }
            None => state.fork(),
        };
        self.push(copy, now);
    }

    /// Keep the storage of a state let go for the states to come, if there is room
    /// ([`MAX_STATES`]).
    fn recycle(&mut self, state: Partition<G>) {
        if self.states.len() + self.spare.len() < MAX_STATES {
            self.spare.push(state);
        }
    }

    fn period() -> f64 {
        1.0 / G::TICK_HZ as f64
    }

    /// An authoritative state arrived at local time `now` (seconds). Stale or repeated ticks are
    /// ignored.
    pub fn push(&mut self, state: Partition<G>, now: f64) {
        if self.states.back().is_some_and(|newest| state.tick() <= newest.tick()) {
            self.recycle(state);
            return;
        }
        let gap = self.states.back().map(|newest| state.tick() - newest.tick());
        self.offsets.push_back((now, now - state.tick() as f64 * Self::period(), gap));
        while self.offsets.front().is_some_and(|&(at, ..)| at < now - LATENESS_WINDOW) {
            self.offsets.pop_front();
        }
        self.cached_offset = None;
        self.states.push_back(state);
        while self.states.len() > MAX_STATES {
            let oldest = self.states.pop_front().expect("more than enough states");
            self.recycle(oldest);
        }
    }

    /// The content roots every buffered state names (`Game::content`).
    pub fn content(&self) -> Vec<integra_kernel::content::ContentHash> {
        self.states.iter().flat_map(|p| G::content(p.world())).collect()
    }

    /// The playback offset `D`: tick `k` is drawn at local time `k · period + D`.
    fn playback_offset(&self) -> Option<f64> {
        let earliest = self.offsets.iter().map(|&(_, o, _)| o).fold(f64::INFINITY, f64::min);
        // States held up by a stall, and those that came in the same burst, are not jitter.
        let stalls: Vec<f64> =
            self.offsets.iter().filter(|&&(_, o, _)| o > earliest + MAX_BUFFER).map(|&(at, ..)| at).collect();
        let latest = self
            .offsets
            .iter()
            .filter(|&&(at, ..)| !stalls.iter().any(|&stall| (at - stall).abs() <= BURST))
            .map(|&(_, o, _)| o)
            .fold(earliest, f64::max);
        latest
            .is_finite()
            .then(|| earliest + jitter_buffer(latest - earliest) + self.interval() as f64 * Self::period())
    }

    /// How many ticks apart the server sends states: what it said last
    /// ([`Timeline::declare_interval`]), else the smallest gap between consecutive states over
    /// the window (1 until there are two).
    pub fn interval(&self) -> u64 {
        match self.declared {
            Some(declared) => declared.max(1),
            None => self.offsets.iter().filter_map(|&(.., gap)| gap).min().unwrap_or(1).max(1),
        }
    }

    /// The server says it sends a state every `ticks` from now on (`ServerMsg::Rate`, which
    /// changes as it adapts to the link): the buffer follows it at once, instead of waiting for
    /// the window to measure it (a slower rate measured late is a wait for every state until
    /// then).
    pub fn declare_interval(&mut self, ticks: u64) {
        self.declared = Some(ticks.max(1));
        self.cached_offset = None;
    }

    /// How far behind the earliest possible arrival the timeline is drawn, in ticks: the buffer
    /// that jitter costs (others are drawn this much plus the one-way latency in the past).
    pub fn delay_ticks(&self) -> f64 {
        let earliest = self.offsets.iter().map(|&(_, o, _)| o).fold(f64::INFINITY, f64::min);
        match self.clock {
            Some(clock) if earliest.is_finite() => ((self.now - earliest) / Self::period() - clock).max(0.0),
            _ => 0.0,
        }
    }

    /// Advance the clock by `dt` seconds of local time (`now` is the current local time).
    ///
    /// The clock never runs past the newest real state: when states are late it waits (others
    /// pause briefly) and then catches up, instead of jumping: gently after jitter, within a
    /// fraction of a second after a stall (see the type's docs). Only being [`MAX_CATCH_UP`]
    /// behind, or a second ahead, makes it jump.
    pub fn advance(&mut self, dt: f64, now: f64) {
        self.now = now;
        let Some(newest) = self.states.back().map(|s| s.tick() as f64) else { return };
        if self.cached_offset.is_none() {
            self.cached_offset = self.playback_offset();
        }
        let Some(offset) = self.cached_offset else { return };
        let hz = G::TICK_HZ as f64;
        let target = (now - offset) * hz;
        let clock = match self.clock {
            None => target.min(newest),
            Some(clock) => {
                let clock = clock + dt * hz;
                let error = target - clock;
                self.catching = (self.catching && error > 0.0) || error > CATCH_UP_BEYOND * hz;
                if error > MAX_CATCH_UP * hz || error < -hz {
                    target
                } else if self.catching {
                    // After a stall: catch up quickly, at most CATCH_UP_RATE times real time.
                    let ahead =
                        (error * dt / CATCH_UP_TIME).clamp(CATCH_UP_LEAST * dt * hz, (CATCH_UP_RATE - 1.0) * dt * hz);
                    clock + ahead.min(error)
                } else {
                    // Jitter: steer gently, at most 8% faster or slower than real time.
                    let limit = 0.08 * dt * hz;
                    clock + (error * 2.0 * dt).clamp(-limit, limit)
                }
            }
        };
        if clock > newest {
            self.waits += 1;
        }
        // Before there are enough samples, we hold the oldest. Report that same time to lag
        // compensation instead of claiming to draw a state older than anything received.
        let oldest = self.states.front().unwrap().tick() as f64;
        let clock = clock.clamp(oldest, newest);
        if let Some(before) = self.clock.filter(|_| dt > 0.0) {
            self.rate = (clock - before) / (dt * hz);
        }
        self.clock = Some(clock);
        while self.states.len() > 2 && self.states[1].tick() as f64 <= clock {
            let passed = self.states.pop_front().expect("more than two states");
            self.recycle(passed);
        }
    }

    /// How many times the clock had to wait for a late state (a network stall).
    pub fn waits(&self) -> u32 {
        self.waits
    }

    /// How fast the clock ran in the last [`advance`](Timeline::advance), as a share of real
    /// time: 1 on a steady link, 0 while it waits for a late state, up to [`CATCH_UP_RATE`] while
    /// it catches up after a stall (everyone drawn moves that much faster).
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// The clock, in fractional ticks.
    pub fn clock(&self) -> Option<f64> {
        self.clock
    }

    /// The newest authoritative state.
    pub fn newest(&self) -> Option<&Partition<G>> {
        self.states.back()
    }

    /// The newest authoritative state and the one before it, if there are two.
    pub fn newest_two(&self) -> Option<(&Partition<G>, &Partition<G>)> {
        let n = self.states.len();
        (n >= 2).then(|| (&self.states[n - 2], &self.states[n - 1]))
    }

    /// The two states around the clock. Past the newest state it holds the newest (never
    /// extrapolates: a guess would have to be taken back).
    pub fn sample(&self) -> Option<Sample<'_, G>> {
        let clock = self.clock?;
        let first = self.states.front()?;
        let Some(i) = self.states.iter().rposition(|s| s.tick() as f64 <= clock) else {
            return Some(Sample { from: first, to: first, alpha: 0.0 });
        };
        let from = &self.states[i];
        match self.states.get(i + 1) {
            Some(to) => {
                let alpha = (clock - from.tick() as f64) / (to.tick() - from.tick()) as f64;
                Some(Sample { from, to, alpha: alpha.clamp(0.0, 1.0) as f32 })
            }
            None => Some(Sample { from, to: from, alpha: 0.0 }),
        }
    }
}

impl<G: Game> Sample<'_, G> {
    /// Where between its two states the clock is, in fractional ticks.
    pub fn clock(&self) -> f64 {
        let (from, to) = (self.from.tick() as f64, self.to.tick() as f64);
        from + (to - from) * self.alpha as f64
    }

    /// Interpolate a position read from both states with `read`. Teleports are not smeared.
    pub fn position(&self, id: EntityId, read: impl Fn(&World, EntityId) -> Option<Vec3>) -> Option<Vec3> {
        match (read(self.from.world(), id), read(self.to.world(), id)) {
            (Some(a), Some(b))
                if self.alpha > 0.0 && (b - a).length_squared() > TELEPORT_DISTANCE * TELEPORT_DISTANCE =>
            {
                Some(b)
            }
            (Some(a), Some(b)) => Some(a.lerp(b, self.alpha)),
            (Some(a), None) => Some(a),
            (None, b) => b,
        }
    }
}

/// Draws one predicted thing (the player's own avatar) smoothly.
///
/// It interpolates between the thing's positions at the last two local ticks (frames come faster
/// than ticks), and when a server state changes where the prediction puts it, the difference
/// becomes an offset that fades out, so the picture glides to the corrected place instead of
/// jumping. Real teleports (respawns) snap.
#[derive(Debug, Clone, Copy, Default)]
pub struct Smoother {
    previous: Option<Vec3>,
    current: Option<Vec3>,
    offset: Vec3,
}

impl Smoother {
    /// Rate at which a correction fades, per second (about 125 ms to fade by two thirds).
    pub const FADE: f64 = 8.0;

    /// A local tick moved the thing to `position`.
    pub fn step(&mut self, position: Vec3) {
        self.previous = self.current.or(Some(position));
        self.current = Some(position);
    }

    /// A server state moved the prediction of the thing to `position` (without it moving).
    pub fn correct(&mut self, position: Vec3) {
        let Some(current) = self.current else {
            self.step(position);
            return;
        };
        let error = current - position;
        if error.length() > TELEPORT_DISTANCE {
            self.offset = Vec3::ZERO;
            self.previous = Some(position);
        } else {
            // Shift both interpolation ends, and show the difference as a fading offset.
            self.offset += if integra_kernel::fault!("client.correction_offset_negated") { -error } else { error };
            self.previous = self.previous.map(|p| p - error);
        }
        self.current = Some(position);
    }

    /// The correction still being eased out: how far from the prediction it is drawn.
    pub fn offset(&self) -> Vec3 {
        self.offset
    }

    /// Fade the remaining correction over `dt` seconds.
    pub fn update(&mut self, dt: f64) {
        self.offset *= (-Self::FADE * dt).exp() as f32;
        if self.offset.length() < 1e-4 {
            self.offset = Vec3::ZERO;
        }
    }

    /// Where to draw it, `alpha` (0..1) of the way from the previous local tick to the current.
    pub fn position(&self, alpha: f32) -> Option<Vec3> {
        let current = self.current?;
        let previous = self.previous.unwrap_or(current);
        let base =
            if (current - previous).length() > TELEPORT_DISTANCE { current } else { previous.lerp(current, alpha) };
        Some(base + self.offset)
    }

    /// Forget everything (the thing is gone).
    pub fn reset(&mut self) {
        *self = Smoother::default();
    }
}

/// Steps in what a [`Timeline`] plays back, eased out instead of drawn as jumps.
///
/// Rules move a body in steps as well as strides: a ledge low enough is stepped up onto in one
/// tick, a floor a little below is settled onto, a box that rises round a body puts it out of the
/// way at once. Played back as they are, those are pops: a beast running over rubble bobs up and
/// down by the rubble's height from one tick to the next. Each step is what a body moved in a
/// tick beyond what its velocity took it (and what it could have been slowed or turned by), and
/// is drawn the way a [`Smoother`] draws a correction: over its tick the body moves only as its
/// velocity took it, and from then on the step comes in as an offset that fades
/// ([`Steps::FADE`]). Real teleports ([`TELEPORT_DISTANCE`]) are left to snap.
///
/// Every step is kept with the tick it ended at and read against the timeline's clock, so how it
/// is drawn depends on nothing but the states and the clock: not on the frame rate, nor on which
/// frames happened to fall inside the tick the step was taken in.
#[derive(Debug, Clone, Default)]
pub struct Steps {
    /// Per thing, its recent steps, oldest first.
    steps: BTreeMap<EntityId, Vec<Step>>,
    /// The newest state stepped through.
    seen: Option<u64>,
}

/// One step: taken over `span` ticks up to `tick`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Step {
    tick: u64,
    span: u64,
    jump: Vec3,
}

impl Steps {
    /// Rate at which a step fades in, per second, as a [`Smoother`]'s correction does.
    pub const FADE: f64 = Smoother::FADE;
    /// What a step may be beyond what its velocity explains before it is eased (metres): less is
    /// rounding, a body coming to rest on what it stands on.
    pub const SLACK: f32 = 0.02;
    /// Once a step has faded to this share of itself it is forgotten.
    const FORGOTTEN: f64 = 1e-3;

    pub fn new() -> Self {
        Self::default()
    }

    /// Read the steps of the timeline's newest state, from the one before it: of every thing
    /// `things` lists in both (each with its position and velocity). Call after each state is
    /// pushed; a state already read is not read again.
    pub fn observe<G: Game>(&mut self, timeline: &Timeline<G>, things: impl Fn(&World) -> Vec<(EntityId, Vec3, Vec3)>) {
        let Some((from, to)) = timeline.newest_two() else { return };
        if self.seen.is_some_and(|seen| to.tick() <= seen) {
            return;
        }
        self.seen = Some(to.tick());
        let span = to.tick().saturating_sub(from.tick()).max(1);
        let dt = span as f32 / G::TICK_HZ as f32;
        let period = 1.0 / G::TICK_HZ as f64;
        let before: BTreeMap<EntityId, (Vec3, Vec3)> =
            things(from.world()).into_iter().map(|(e, p, v)| (e, (p, v))).collect();
        let now = things(to.world());
        // Forget what has faded, and what is gone.
        let clock = to.tick() as f64;
        self.steps.retain(|id, steps| {
            steps.retain(|s| fade(clock, s, period) > Self::FORGOTTEN);
            !steps.is_empty() && now.iter().any(|(e, ..)| e == id)
        });
        for (id, b, vb) in now {
            let Some(&(a, va)) = before.get(&id) else { continue };
            let moved = b - a;
            if moved.length() > TELEPORT_DISTANCE {
                continue;
            }
            // What its velocity took it, and what being slowed, stopped or turned could leave
            // either way of that (as much again as it was going).
            let unexplained = moved - vb * dt;
            let explained = va.length().max(vb.length()) * dt + Self::SLACK;
            let excess = unexplained.length() - explained;
            if excess <= 0.0 {
                continue;
            }
            let jump = unexplained * (excess / unexplained.length());
            self.steps.entry(id).or_default().push(Step { tick: to.tick(), span, jump });
        }
    }

    /// How far `id` is drawn short of where the timeline has it at `clock` (fractional ticks):
    /// subtract it from the interpolated position.
    pub fn offset(&self, id: EntityId, clock: f64, tick_hz: u32) -> Vec3 {
        let period = 1.0 / tick_hz as f64;
        self.steps.get(&id).map_or(Vec3::ZERO, |steps| {
            steps.iter().fold(Vec3::ZERO, |o, s| o + s.jump * fade(clock, s, period) as f32)
        })
    }

    /// How far `id` is drawn short of where `sample` has it ([`Steps::offset`] at its clock).
    pub fn offset_at<G: Game>(&self, id: EntityId, sample: &Sample<'_, G>) -> Vec3 {
        self.offset(id, sample.clock(), G::TICK_HZ)
    }
}

/// How much of `step` is still held back at `clock`: none before its tick began, growing through
/// its tick (the body moves only as its velocity took it), then fading.
fn fade(clock: f64, step: &Step, period: f64) -> f64 {
    let end = step.tick as f64;
    let start = end - step.span as f64;
    if clock <= start {
        0.0
    } else if clock < end {
        (clock - start) / step.span as f64
    } else {
        (-Steps::FADE * (clock - end) * period).exp()
    }
}
