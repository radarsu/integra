//! Rate control: how fast a client runs its local ticks, so that its commands reach the server
//! just before the ticks that apply them, and how far its prediction may run ahead of what the
//! server has confirmed before it holds. The server says, with each state, how long the commands
//! it applied since the state before waited for their tick at worst (`StateMsg::buffered_ms`) and
//! how many wait still (`queued`); a [`Pace`] steers by them, and [`max_ahead`] follows the
//! measured round trip ([`observe_rtt`]). A bot seated behind a simulated link
//! (`integra_host::Link`) steers by the very same, so it keeps the queue a real client keeps.

use std::collections::VecDeque;

use integra_protocol::link::MIN_RETRANSMISSION;

/// The fewest local ticks the prediction may run ahead of what the server has confirmed
/// ([`max_ahead`]): what it holds at before it has measured the link, and on any link whose
/// round trip needs less.
pub const AHEAD_FLOOR: usize = 30;
/// The most local ticks the prediction may run ahead, however far the server is: past it a
/// link has stalled, not jittered, and predicting on would show what the server never saw.
pub const AHEAD_CEILING: usize = 120;
/// How much the round trip's deviation counts in what a lost packet costs, as in TCP's
/// retransmission timeout.
const RTT_DEVIATIONS: f64 = 4.0;
/// How quickly the round-trip estimate follows new samples (TCP's smoothing gains).
const RTT_GAIN: f64 = 0.125;
const DEVIATION_GAIN: f64 = 0.25;
/// Commands waiting on the server beyond the state interval that count as a deep queue: the
/// client then slows down until it has drained, within [`DRAIN_SECONDS`]...
const DEEP_QUEUE: u16 = 3;
const DRAIN_SECONDS: f64 = 0.25;
/// ...running at most this much slower than nominal.
const MAX_BACKOFF: f64 = 0.5;
/// The margin, in ms, by which the rate control wants a client's commands to beat the server's
/// deadline at worst (over [`BUFFER_SECONDS`]). Every ms above it is input latency for nothing;
/// below it, a late command makes the server repeat one and the prediction miss.
const TARGET_BUFFER_MS: f64 = 4.0;
/// How many of the worst margins in the window giving slack back looks past ([`Pace::scale`]).
const OUTLIERS: usize = 2;
/// Late states in a row past which the rest of the run is a stall, not lateness: not counted in
/// the window (no margin a client could keep would have covered it, and counting it would keep
/// that much more latency for the whole window after it).
const STALL_STATES: u32 = 2;
/// How long the worst-case margin is taken over, in seconds (each state's margin is already the
/// worst of the ticks since the one before; the number of states follows the state interval)...
const BUFFER_SECONDS: f64 = 1.0;
/// ...and the share of it that counts as "right now" when deciding to speed up.
const RECENT_SHARE: f64 = 0.1;
/// How much faster than nominal a client runs before the server has applied any of its
/// commands, and at most when they come late...
const MAX_SPEEDUP: f64 = 0.06;
/// ...speeding up by this much for every second its commands are short of the target...
const SPEEDUP_PER_SECOND: f64 = 4.0;
/// ...counting at most this much lateness, in ms.
const MAX_LATENESS_MS: f64 = 20.0;
/// Slack beyond the target is given back within about this many seconds...
const GIVE_BACK_SECONDS: f64 = 0.5;
/// ...running at least and at most this much slower than nominal.
const MIN_SLOWDOWN: f64 = 0.005;
const MAX_SLOWDOWN: f64 = 0.05;

/// A link's round trip as measured, `(estimate, deviation)` in ms (TCP's smoothed estimate),
/// after one more round trip was measured, `sample_ms` long (the first: itself, with half of it as
/// its deviation).
pub fn observe_rtt(estimate: Option<(f64, f64)>, sample_ms: f64) -> (f64, f64) {
    let sample_ms = sample_ms.max(0.0);
    match estimate {
        None => (sample_ms, sample_ms / 2.0),
        Some((mean, deviation)) => {
            (mean + RTT_GAIN * (sample_ms - mean), deviation + DEVIATION_GAIN * ((mean - sample_ms).abs() - deviation))
        }
    }
}

/// The furthest a prediction runs ahead of what the server has confirmed, in local ticks at
/// `hz`, with the server's states `interval` ticks apart and the round trip `rtt` as measured
/// ([`observe_rtt`]): the round trip with its jitter, a TCP retransmission (at least
/// [`MIN_RETRANSMISSION`], at least the round trip) and two state intervals, between
/// [`AHEAD_FLOOR`] and [`AHEAD_CEILING`] ([`AHEAD_FLOOR`] before the round trip is measured). In flight peaks at the round trip plus about two state intervals (the
/// commands applied after a state was built, then those predicted while the next one is on its
/// way), so on a working link the prediction holds only when a link has really stalled.
pub fn max_ahead(rtt: Option<(f64, f64)>, hz: u32, interval: u32) -> usize {
    let Some((mean_ms, deviation_ms)) = rtt else { return AHEAD_FLOOR };
    let rtt = mean_ms + RTT_DEVIATIONS * deviation_ms;
    let retransmission = (MIN_RETRANSMISSION.as_secs_f64() * 1000.0).max(mean_ms);
    let ticks = (rtt + retransmission) * hz as f64 / 1000.0 + 2.0 * interval.max(1) as f64;
    (ticks.ceil() as usize).clamp(AHEAD_FLOOR, AHEAD_CEILING)
}

/// What the rate control knows of how a client's commands fare on the server: the margins the
/// recent states reported, and how many commands the last one said wait.
#[derive(Clone, Debug, Default)]
pub struct Pace {
    /// How long the recent applied commands waited on the server, in ms (negative: one was late),
    /// a state each, the worst of the ticks since the state before; the newest last.
    buffered: VecDeque<f32>,
    late: u32,
    /// Late states in a row, up to the last state.
    late_run: u32,
    /// Commands waiting on the server as of the last state.
    queued: u16,
}

impl Pace {
    /// A state came, saying `queued` commands wait on the server and, if it acknowledges any
    /// (`Some`), the worst margin of the commands applied since the state before; the server
    /// sends one every `interval` ticks at `hz`.
    pub fn report(&mut self, buffered_ms: Option<f32>, queued: u16, hz: u32, interval: u32) {
        if let Some(margin) = buffered_ms {
            if margin < 0.0 {
                self.late += 1;
                self.late_run += 1;
            } else {
                self.late_run = if integra_kernel::fault!("client.late_run_not_reset") { self.late_run } else { 0 };
            }
            // Past the first few of a run, a stall: no margin would have covered it.
            if self.late_run <= STALL_STATES {
                self.buffered.push_back(margin);
            }
            while self.buffered.len() > window(hz, interval) {
                self.buffered.pop_front();
            }
        }
        self.queued = queued;
    }

    /// The worst (smallest) margin by which recent commands beat the server's deadline, in ms;
    /// negative if one was late. `None` before the server has applied any.
    pub fn worst_ms(&self) -> Option<f64> {
        self.buffered.iter().copied().reduce(f32::min).map(f64::from)
    }

    /// The margin the rate control gives slack back by: the worst but for the [`OUTLIERS`] worst
    /// of the window, once it holds more than those (a lost datagram now and then makes one
    /// command late, which the server folds into the next: no reason to keep a whole window more
    /// latency for it).
    fn slack_ms(&self) -> Option<f64> {
        if self.buffered.len() <= 2 * OUTLIERS {
            return self.worst_ms();
        }
        let mut worst = [f32::INFINITY; OUTLIERS + 1];
        for &margin in &self.buffered {
            if margin < worst[OUTLIERS] {
                worst[OUTLIERS] = margin;
                worst.sort_by(f32::total_cmp);
            }
        }
        Some(worst[OUTLIERS] as f64)
    }

    /// How many states reported a tick that found none of the client's commands waiting.
    pub fn late(&self) -> u32 {
        self.late
    }

    /// How much faster (> 1) or slower (< 1) than nominal the local tick should run, so that the
    /// client's commands reach the server just before they are needed: [`TARGET_BUFFER_MS`]
    /// early at worst. `frame` is how often (seconds) the caller runs its local ticks: commands
    /// go out at those moments only. `hz` and `interval` are the tick rate and the ticks between
    /// states.
    ///
    /// Running faster sends commands earlier (more buffered on the server), slower later. Danger
    /// is acted on at once (the recent few states), slack only once it has held for the whole
    /// window. Slack can only be given back a step at a time (slowing down means a frame that
    /// runs one local tick fewer): a frame where frames are shorter than a tick, a tick where
    /// they are longer, however long the frame (the commands a frame sends together each wait a
    /// tick longer than the one before, and the one it holds back goes first in the next frame,
    /// a tick short of the worst margin before). So the margin is kept within one step above the
    /// target: slowing down any further would make the next command late. A deep queue on the
    /// server (a link that stalled and delivered its backlog at once) is input latency for
    /// nothing: the client backs off at once, hard, until it has drained.
    pub fn scale(&self, frame: f64, hz: u32, interval: u32) -> f64 {
        let Some(worst) = self.slack_ms() else {
            return 1.0 + MAX_SPEEDUP; // nothing applied yet: get commands there
        };
        let step_ms = 1000.0 * frame.min(1.0 / hz.max(1) as f64);
        let recent_states = ((window(hz, interval) as f64 * RECENT_SHARE).ceil() as usize).max(1);
        let recent = self.buffered.iter().rev().take(recent_states).copied().fold(f32::INFINITY, f32::min) as f64;
        let deep = self.queued.saturating_sub((interval.max(1) as u16).saturating_add(DEEP_QUEUE));
        if deep > 0 && recent >= TARGET_BUFFER_MS {
            return 1.0 - (deep as f64 / (DRAIN_SECONDS * hz as f64)).min(MAX_BACKOFF);
        }
        if recent < TARGET_BUFFER_MS {
            // A late command costs a tick of error in the prediction.
            let short = (TARGET_BUFFER_MS - recent.max(-MAX_LATENESS_MS)) / 1000.0;
            1.0 + (SPEEDUP_PER_SECOND * short).min(MAX_SPEEDUP)
        } else if worst > TARGET_BUFFER_MS + step_ms {
            let excess = (worst - TARGET_BUFFER_MS - step_ms) / (1000.0 * GIVE_BACK_SECONDS);
            1.0 - excess.clamp(MIN_SLOWDOWN, MAX_SLOWDOWN)
        } else {
            1.0
        }
    }
}

/// How many states the rate control's window holds: [`BUFFER_SECONDS`] of them at `hz`, states
/// `interval` ticks apart.
fn window(hz: u32, interval: u32) -> usize {
    ((BUFFER_SECONDS * hz as f64 / interval.max(1) as f64).ceil() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use integra_protocol::LATE_MARGIN_MS;

    use super::*;

    /// The server's rate, its states', and the link each way (a near one, ms).
    const HZ: u32 = 60;
    const INTERVAL: u32 = 2;
    const LATENCY_MS: f64 = 0.3;
    /// How long the server starts ticking after the client's first frame (ms): the client starts
    /// with commands queued, as after a hitch or a stall.
    const LATE_START_MS: f64 = 70.0;
    /// How long a play lasts, and the last part of it measured (s).
    const SECONDS: f64 = 40.0;
    const TAIL: f64 = 10.0;

    /// What a client whose frames are about `frame_ms` long (each a ms longer or shorter at
    /// random) made of its commands' wait on the server, in the last [`TAIL`] of a play: the
    /// worst wait (ms), the mean wait, and the ticks that found none of its commands waiting.
    fn play(frame_ms: f64) -> (f64, f64, u32) {
        let (hz, interval, latency_ms, seconds, tail) = (HZ, INTERVAL, LATENCY_MS, SECONDS, TAIL);
        let tick_ms = 1000.0 / hz as f64;
        let mut pace = Pace::default();
        // The client's end: its frames, the local ticks they owe, and its commands on the way.
        let (mut frame_at, mut accumulator, mut seed) = (0.0f64, 0.0f64, 7u64);
        let mut up: VecDeque<f64> = VecDeque::new();
        // The server's end: the commands arrived and waiting, the worst wait since the last
        // state, and the states on their way back (when they arrive, margin, queued).
        let (mut queue, mut worst_since, mut applied_any) = (VecDeque::new(), f32::INFINITY, false);
        let mut down: VecDeque<(f64, Option<f32>, u16)> = VecDeque::new();
        let mut next_tick = LATE_START_MS;
        let mut ticks = 0u64;
        let (mut worst, mut waited, mut applied, mut late) = (f64::INFINITY, 0.0, 0u32, 0u32);
        while frame_at < seconds * 1000.0 {
            // Every server tick up to this frame.
            while next_tick <= frame_at {
                while up.front().is_some_and(|&arrives| arrives <= next_tick) {
                    queue.push_back(up.pop_front().unwrap());
                }
                let counted = next_tick >= (seconds - tail) * 1000.0;
                match queue.pop_front() {
                    Some(arrived) => {
                        let wait = next_tick - arrived;
                        worst_since = worst_since.min(wait as f32);
                        applied_any = true;
                        if counted {
                            worst = worst.min(wait);
                            waited += wait;
                            applied += 1;
                        }
                    }
                    None if applied_any => {
                        worst_since = LATE_MARGIN_MS;
                        late += u32::from(counted);
                    }
                    None => {}
                }
                ticks += 1;
                if ticks.is_multiple_of(interval as u64) {
                    let margin = applied_any.then_some(worst_since);
                    down.push_back((next_tick + latency_ms, margin, queue.len() as u16));
                    worst_since = f32::INFINITY;
                }
                next_tick += tick_ms;
            }
            while down.front().is_some_and(|&(arrives, ..)| arrives <= frame_at) {
                let (_, margin, queued) = down.pop_front().unwrap();
                pace.report(margin, queued, hz, interval);
            }
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let jitter = ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 2.0;
            let dt = (frame_ms + jitter) / 1000.0;
            accumulator += dt * 1000.0 * pace.scale(dt, hz, interval);
            while accumulator >= tick_ms {
                up.push_back(frame_at + latency_ms);
                accumulator -= tick_ms;
            }
            frame_at += dt * 1000.0;
        }
        (worst, waited / applied.max(1) as f64, late)
    }

    #[test]
    fn with_long_frames_the_client_still_gives_back_slack_down_to_the_target() {
        let tick_ms = 1000.0 / HZ as f64;
        for frame_ms in [1000.0 / 144.0, tick_ms, 2.0 * tick_ms, 3.0 * tick_ms] {
            let (worst, mean, late) = play(frame_ms);
            eprintln!("frames of {frame_ms:.1} ms: worst wait {worst:.1} ms, mean {mean:.1} ms, {late} late ticks");
            // Within one step of the target: a frame where frames are shorter than a tick, else
            // a tick (frames carrying several ticks' commands each still wait between them).
            let step = frame_ms.min(tick_ms);
            assert!(late == 0 && worst >= 0.0, "frames of {frame_ms:.1} ms: {late} late, worst {worst:.1} ms");
            assert!(
                worst <= TARGET_BUFFER_MS + step + 1.5,
                "frames of {frame_ms:.1} ms: the worst wait stays {worst:.1} ms"
            );
        }
    }

    #[test]
    fn a_late_command_now_and_then_or_a_stall_keeps_no_margin_for_the_window() {
        let frame = 1.0 / HZ as f64;
        let healthy = |pace: &mut Pace, states: usize| {
            for _ in 0..states {
                pace.report(Some(30.0), 1, HZ, INTERVAL);
            }
        };
        // Two lost datagrams in a second of states with slack: still given back.
        let mut pace = Pace::default();
        healthy(&mut pace, 30);
        pace.report(Some(LATE_MARGIN_MS), 1, HZ, INTERVAL);
        healthy(&mut pace, 10);
        pace.report(Some(LATE_MARGIN_MS), 1, HZ, INTERVAL);
        healthy(&mut pace, 10);
        assert!(pace.scale(frame, HZ, INTERVAL) < 1.0, "slack given back past two late commands");
        assert_eq!(pace.late(), 2);
        // A stall: a run of late states, only its first few counted.
        let mut pace = Pace::default();
        healthy(&mut pace, 30);
        for _ in 0..10 {
            pace.report(Some(LATE_MARGIN_MS), 1, HZ, INTERVAL);
        }
        assert_eq!(pace.late(), 10);
        assert_eq!(pace.buffered.iter().filter(|m| **m < 0.0).count(), STALL_STATES as usize);
        assert!(pace.scale(frame, HZ, INTERVAL) > 1.0, "late just now: it speeds up");
        healthy(&mut pace, 10);
        assert!(pace.scale(frame, HZ, INTERVAL) < 1.0, "after the stall, slack is given back at once");
    }
}
