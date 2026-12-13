//! Simulated links: when what is sent one way over a network made worse on purpose arrives. A
//! bot seated behind a link (`integra_host::Link`), a server's simulated connections
//! (`integra-server --sim-*`), `integra netcheck`'s clients and a headless client's
//! (`latency_ms`, `jitter_ms`) all go through one [`Schedule`], so they simulate the same link.
//!
//! A message is held the link's latency and up to its jitter more (uniformly, from a seeded
//! [`Random`]), and for each packet of it the link loses ([`PACKET`] bytes each), however long it
//! takes to send it again (TCP's [`retransmission`] timeout, or what the caller's transport waits);
//! and never arrives before the one sent before it: order is kept, as on TCP. [`Delayed`] is one
//! way of such a link with what is on its way.

use std::collections::VecDeque;
use std::ops::Add;
use std::time::Duration;

use integra_kernel::Random;

/// The shortest retransmission timeout TCP waits before sending a lost packet again (Linux's
/// floor): a link holds at least this long when it loses one.
pub const MIN_RETRANSMISSION: Duration = Duration::from_millis(200);
/// Bytes per packet, for the chance a message loses one.
pub const PACKET: usize = 1460;

/// TCP's retransmission timeout on a link with `latency` and up to `jitter` more each way: at
/// least [`MIN_RETRANSMISSION`] and at least twice the round trip.
pub fn retransmission(latency: Duration, jitter: Duration) -> Duration {
    MIN_RETRANSMISSION.max(4 * latency + 2 * jitter)
}

/// When each message sent one way over a simulated link arrives (see the module docs), on any
/// clock whose instants `T` a [`Duration`] can be added to.
pub struct Schedule<T> {
    latency: Duration,
    jitter: Duration,
    /// Packets lost, in percent...
    loss_percent: f32,
    /// ...and how much later each arrives for it.
    resend: Duration,
    rng: Random,
    /// When the last message arrives: none arrives before it.
    last: Option<T>,
}

impl<T: Copy + Ord + Add<Duration, Output = T>> Schedule<T> {
    /// A link that holds every message `latency` and up to `jitter` more, losing nothing, drawn
    /// from `seed`.
    pub fn new(latency: Duration, jitter: Duration, seed: u64) -> Self {
        Schedule { latency, jitter, loss_percent: 0.0, resend: Duration::ZERO, rng: Random::seeded(seed), last: None }
    }

    /// The same link losing `loss_percent` of its packets, each arriving `resend` later for it.
    pub fn with_loss(self, loss_percent: f32, resend: Duration) -> Self {
        Schedule { loss_percent: loss_percent.max(0.0), resend, ..self }
    }

    /// A link that neither delays nor loses anything: everything arrives as it is sent.
    pub fn is_none(&self) -> bool {
        self.latency.is_zero() && self.jitter.is_zero() && self.loss_percent <= 0.0
    }

    /// One trip over the link: its latency, and up to its jitter more, at random.
    pub fn trip(&mut self) -> Duration {
        self.latency + self.jitter.mul_f32(self.rng.next_f32())
    }

    /// How many packets of a message of `bytes` the link loses (on a link that loses none,
    /// nothing is drawn).
    pub fn lost(&mut self, bytes: usize) -> u32 {
        if self.loss_percent <= 0.0 {
            return 0;
        }
        (0..bytes.div_ceil(PACKET).max(1)).map(|_| u32::from(self.rng.next_f32() * 100.0 < self.loss_percent)).sum()
    }

    /// How much later a lost packet makes a message.
    pub fn resend(&self) -> Duration {
        self.resend
    }

    /// When a message of `bytes` sent at `now` arrives: a [`trip`](Schedule::trip), and the
    /// resend of every packet [`lost`](Schedule::lost), but never before the message sent before
    /// it.
    pub fn arrival(&mut self, now: T, bytes: usize) -> T {
        let trip = self.trip();
        let lost = self.lost(bytes);
        let at = now + trip + self.resend * lost;
        let at = self.last.map_or(at, |last| at.max(last));
        self.last = Some(at);
        at
    }
}

/// One way of a simulated link: what was sent on it, delivered in order as its [`Schedule`] says.
pub struct Delayed<I, T> {
    schedule: Schedule<T>,
    /// `(arrival, item)`, in order.
    queue: VecDeque<(T, I)>,
}

impl<I, T: Copy + Ord + Add<Duration, Output = T>> Delayed<I, T> {
    pub fn new(schedule: Schedule<T>) -> Self {
        Delayed { schedule, queue: VecDeque::new() }
    }

    /// Send `item` (`bytes` long) at `now`; it arrives when its schedule says.
    pub fn push(&mut self, item: I, bytes: usize, now: T) {
        let at = self.schedule.arrival(now, bytes);
        self.queue.push_back((at, item));
    }

    /// The next item, if it has arrived by `now`, with when it did.
    pub fn pop_due(&mut self, now: T) -> Option<(T, I)> {
        if self.queue.front().is_some_and(|(at, _)| *at <= now) { self.queue.pop_front() } else { None }
    }

    /// When the next item arrives.
    pub fn next_due(&self) -> Option<T> {
        self.queue.front().map(|(at, _)| *at)
    }

    /// What is on its way.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_message_takes_the_latency_and_at_most_the_jitter_more_in_order() {
        let mut schedule = Schedule::<Duration>::new(ms(50), ms(40), 7);
        let mut last = Duration::ZERO;
        for i in 0..200u64 {
            let now = ms(i);
            let at = schedule.arrival(now, 10);
            assert!(at >= now + ms(50), "never sooner than the latency");
            assert!(at >= last, "never before the one sent before it");
            last = at;
        }
        let mut alone = Schedule::<Duration>::new(ms(50), ms(40), 7);
        assert!((0..200).map(|_| alone.trip()).all(|t| t >= ms(50) && t < ms(90)));
    }

    #[test]
    fn the_same_seed_makes_the_same_link_whatever_it_is_seeded_with() {
        let trips = |seed| {
            let mut s = Schedule::<Duration>::new(ms(10), ms(30), seed);
            (0..32).map(|_| s.trip()).collect::<Vec<_>>()
        };
        assert_eq!(trips(3), trips(3));
        // Seed 0 spreads the jitter as any other seed does (a bare xorshift would stay at 0).
        let zero = trips(0);
        assert!(zero.iter().any(|&t| t != zero[0]), "{zero:?}");
    }

    #[test]
    fn a_lost_packet_costs_a_resend_and_holds_up_what_follows() {
        let resend = retransmission(ms(100), Duration::ZERO);
        let mut lossy = Schedule::<Duration>::new(ms(100), Duration::ZERO, 3).with_loss(100.0, resend);
        let first = lossy.arrival(Duration::ZERO, 10);
        assert_eq!(first, ms(100) + resend, "{first:?}");
        assert_eq!(lossy.lost(3 * PACKET), 3, "a packet each, every one lost");
        let mut lossless = Schedule::<Duration>::new(ms(100), Duration::ZERO, 3);
        assert_eq!(lossless.arrival(Duration::ZERO, 10), ms(100));
        assert!(Schedule::<Duration>::new(Duration::ZERO, Duration::ZERO, 3).is_none(), "no link, no delay");
        assert_eq!(retransmission(Duration::ZERO, Duration::ZERO), MIN_RETRANSMISSION);
    }

    #[test]
    fn delayed_items_come_out_in_order_once_due() {
        let mut way = Delayed::new(Schedule::<Duration>::new(ms(20), Duration::ZERO, 1));
        way.push('a', 1, Duration::ZERO);
        way.push('b', 1, ms(5));
        assert_eq!(way.next_due(), Some(ms(20)));
        assert_eq!(way.pop_due(ms(19)), None);
        assert_eq!(way.pop_due(ms(20)), Some((ms(20), 'a')));
        assert_eq!(way.pop_due(ms(24)), None);
        assert_eq!(way.pop_due(ms(30)), Some((ms(25), 'b')));
        assert!(way.is_empty());
    }
}
