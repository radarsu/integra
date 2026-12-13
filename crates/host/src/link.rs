//! Simulated network links: what a bot seated on the server goes through to play like someone on
//! the other end of a real connection. Its link is a client's both ways
//! (`integra_protocol::link`): its commands take the trip up and wait for their tick in a queue as
//! a networked player's do, and the states that say how they fared (and the answers to its pings)
//! take the trip down, so it measures its round trip, paces its ticks and holds when its link
//! stalls by the client's own rate control (`integra_client::pace`).

use std::collections::VecDeque;
use std::time::Duration;

use integra_client::jitter_buffer;
use integra_client::pace::{Pace, max_ahead, observe_rtt};
use integra_protocol::LATE_MARGIN_MS;
use integra_protocol::link::{Delayed, Schedule};

/// Simulated network conditions: every message one way is held `latency_ms` plus up to
/// `jitter_ms` more (uniformly at random), in order, as on TCP. Zero is no link at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub latency_ms: u64,
    pub jitter_ms: u64,
}

impl Link {
    pub fn is_none(&self) -> bool {
        self.latency_ms == 0 && self.jitter_ms == 0
    }

    /// One way of this link, its jitter drawn from `seed` (`integra_protocol::link`).
    pub fn schedule<T: Copy + Ord + std::ops::Add<Duration, Output = T>>(&self, seed: u64) -> Schedule<T> {
        Schedule::new(Duration::from_millis(self.latency_ms), Duration::from_millis(self.jitter_ms), seed)
    }

    /// How many ticks (at `hz`) behind the state it acts on a client on this link sees everyone
    /// else, sent a state every `state_every` ticks: the trip the states take to it, and the
    /// timeline's buffer for their jitter (`integra_client::jitter_buffer`, which covers jitter
    /// only up to where a stall begins) and the interval between states. The trip its commands
    /// take back is not in it: a bot thinks on the present, and its commands land that trip later
    /// by themselves.
    pub fn seen_behind(&self, hz: u32, state_every: u32) -> u32 {
        let seconds = self.latency_ms as f64 / 1000.0 + jitter_buffer(self.jitter_ms as f64 / 1000.0);
        (seconds * hz as f64).round() as u32 + state_every.max(1)
    }
}

/// How often a bot measures its round trip, as a client pings its server.
const PING_EVERY: Duration = Duration::from_secs(1);
/// What the seed of a bot's link is mixed with for each way, so the two jitter apart.
const UP: u64 = 0x6C69_6E6B_5F75_7021;
const DOWN: u64 = 0x6C69_6E6B_5F64_6F77;

/// What goes up a bot's link: a command (numbered as a client numbers them), or a ping sent at a
/// time.
enum Up<C> {
    Command(u32, C),
    Ping(Duration),
}

/// What comes down: what a state says of the bot's commands (`StateMsg`'s `ack`, `queued` and
/// margin), or the answer to a ping.
enum Down {
    State { ack: u32, queued: u16, margin: Option<f32> },
    Pong(Duration),
}

/// A bot's [`Link`]: both ways of it, the server's queue of the bot's commands that have arrived,
/// and the bot's own end, which steers its local ticks as a real client does
/// (`Predictor::tick_rate_scale`) so its commands reach the server a little before they are needed,
/// run late when the link jitters (and the server repeats its last one), and queue up after; and
/// holds when as many are unacknowledged as a client's prediction runs ahead
/// (`Predictor::max_ahead`). Times are on the tick clock.
pub(crate) struct Wire<C> {
    hz: u32,
    up: Delayed<Up<C>, Duration>,
    down: Delayed<Down, Duration>,
    /// The server's end: the commands arrived, waiting for their tick, with when each arrived...
    queue: VecDeque<(u32, C, Duration)>,
    /// ...the last one applied...
    applied: u32,
    /// ...the worst margin since the last state, once one was applied (ms)...
    margin: Option<f32>,
    /// ...and the ticks taken, every `state_every`-th sending a state.
    ticks: u64,
    /// The bot's end: the last command sent, and the last a state that reached it acknowledged.
    sent: u32,
    acked: u32,
    pace: Pace,
    /// The round trip as measured, `(estimate, deviation)` in ms.
    rtt: Option<(f64, f64)>,
    next_ping: Duration,
    /// Local ticks owed, fractional: the rate control runs them a little faster or slower.
    phase: f64,
}

impl<C: Copy> Wire<C> {
    /// A bot's end of `link`, at `hz` ticks a second, seeded with `seed`.
    pub(crate) fn new(link: Link, seed: u64, hz: u32) -> Self {
        Wire {
            hz,
            up: Delayed::new(link.schedule(seed ^ UP)),
            down: Delayed::new(link.schedule(seed ^ DOWN)),
            queue: VecDeque::new(),
            applied: 0,
            margin: None,
            ticks: 0,
            sent: 0,
            acked: 0,
            pace: Pace::default(),
            rtt: None,
            next_ping: Duration::ZERO,
            phase: 0.0,
        }
    }

    /// How many local ticks the bot runs in this server tick, at `now` and `period` seconds long
    /// (each thinks a command and [sends](Wire::send) it): about one, as the rate control says,
    /// with what has come down the link by `now` taken in first; none while the link has stalled
    /// (as many commands unacknowledged as a client predicts ahead), with the server sending a
    /// state every `state_every` ticks.
    pub(crate) fn ticks_due(&mut self, now: Duration, period: f64, state_every: u32) -> u32 {
        while let Some((at, down)) = self.down.pop_due(now) {
            match down {
                Down::State { ack, queued, margin } => {
                    self.acked = self.acked.max(ack);
                    self.pace.report(margin, queued, self.hz, state_every);
                }
                Down::Pong(sent) => self.rtt = Some(observe_rtt(self.rtt, (at - sent).as_secs_f64() * 1000.0)),
            }
        }
        if now >= self.next_ping {
            self.up.push(Up::Ping(now), 1, now);
            self.next_ping = now + PING_EVERY;
        }
        self.phase += self.pace.scale(period, self.hz, state_every);
        let due = self.phase.floor().max(0.0);
        self.phase -= due;
        let in_flight = self.sent.saturating_sub(self.acked) as usize;
        let room = max_ahead(self.rtt, self.hz, state_every).saturating_sub(in_flight) as u32;
        (due as u32).min(room)
    }

    /// Send `command` at `now`: it arrives a trip later, never before the one sent before it.
    pub(crate) fn send(&mut self, command: C, now: Duration) {
        self.sent += 1;
        self.up.push(Up::Command(self.sent, command), 1, now);
    }

    /// The server's tick at `now`: what has come up the link by then taken in (a ping answered at
    /// once), and the command it applies, if one is waiting. How early it came (or that none had)
    /// goes into the next state, sent every `state_every` ticks, as the server's states tell a
    /// real client.
    pub(crate) fn take(&mut self, now: Duration, state_every: u32) -> Option<C> {
        while let Some((at, up)) = self.up.pop_due(now) {
            match up {
                Up::Command(seq, command) => self.queue.push_back((seq, command, at)),
                Up::Ping(sent) => self.down.push(Down::Pong(sent), 1, now),
            }
        }
        let taken = self.queue.pop_front();
        if let Some((seq, ..)) = taken {
            self.applied = seq;
        }
        if self.applied > 0 {
            let margin = taken.map_or(LATE_MARGIN_MS, |(.., at)| ((now - at).as_secs_f64() * 1000.0) as f32);
            self.margin = Some(self.margin.map_or(margin, |worst| worst.min(margin)));
        }
        self.ticks += 1;
        if self.ticks.is_multiple_of(state_every.max(1) as u64) {
            let state = Down::State { ack: self.applied, queued: self.queue.len() as u16, margin: self.margin.take() };
            self.down.push(state, 1, now);
        }
        taken.map(|(_, command, _)| command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bot's link run for `seconds` at `hz`, states every `state_every` ticks: how many of the
    /// server's ticks after the first few seconds found no command waiting, of how many, the most
    /// commands that waited at once then, and the bot's end.
    fn run(link: Link, hz: u32, state_every: u32, seconds: u32) -> (u32, u32, usize, Wire<u32>) {
        let mut wire = Wire::new(link, 7, hz);
        let period = 1.0 / hz as f64;
        let (mut late, mut ticks, mut deepest) = (0, 0, 0);
        for tick in 0..(seconds * hz) as u64 {
            let now = Duration::from_secs_f64(tick as f64 * period);
            for _ in 0..wire.ticks_due(now, period, state_every) {
                wire.send(tick as u32, now);
            }
            let taken = wire.take(now, state_every);
            if tick >= 5 * hz as u64 {
                ticks += 1;
                late += u32::from(taken.is_none());
                deepest = deepest.max(wire.queue.len());
            }
        }
        (late, ticks, deepest, wire)
    }

    #[test]
    fn a_bot_lands_its_commands_just_in_time_through_jitter() {
        let (late, ticks, deepest, wire) = run(Link { latency_ms: 60, jitter_ms: 40 }, 60, 2, 30);
        assert!(late * 20 < ticks, "{late} of {ticks} ticks found no command");
        assert!(deepest <= 8, "a queue of {deepest} is input latency for nothing");
        let (rtt, _) = wire.rtt.expect("pinged");
        assert!((120.0..=220.0).contains(&rtt), "a round trip of {rtt} ms");
    }

    #[test]
    fn a_far_bot_predicts_as_far_ahead_as_its_round_trip_lets_a_client() {
        // A round trip of most of a second: more commands unacknowledged than the least a client
        // holds at, which a bot held at would stall on, and its link would stand still.
        let (late, ticks, _, wire) = run(Link { latency_ms: 400, jitter_ms: 0 }, 60, 2, 30);
        assert!(late * 20 < ticks, "{late} of {ticks} ticks found no command");
        assert!(max_ahead(wire.rtt, 60, 2) > integra_client::AHEAD_FLOOR);
    }

    #[test]
    fn a_bot_sees_as_far_behind_as_a_timeline_draws_and_no_further_for_a_stall() {
        let near = Link { latency_ms: 50, jitter_ms: 20 };
        // The trip, a tenth more of the jitter and a millisecond, and the interval.
        assert_eq!(near.seen_behind(60, 2), ((50.0 + 22.0 + 1.0) * 0.06f64).round() as u32 + 2);
        // Lateness past what a timeline counts as jitter is a stall, waited through, not covered.
        let stalling = Link { latency_ms: 50, jitter_ms: 1000 };
        assert_eq!(stalling.seen_behind(60, 2), Link { latency_ms: 50, jitter_ms: 5000 }.seen_behind(60, 2));
        assert!(stalling.seen_behind(60, 2) < ((50.0 + 1100.0) * 0.06f64) as u32);
    }
}
