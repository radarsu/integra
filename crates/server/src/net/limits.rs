//! Rate limits on what a client sends.

use super::*;

/// A token bucket: `rate` messages a second, bursts of up to `capacity`.
pub(crate) struct Bucket {
    pub(crate) tokens: f64,
    pub(crate) capacity: f64,
    pub(crate) rate: f64,
    pub(crate) last: Instant,
}

impl Bucket {
    pub(crate) fn new(capacity: f64, rate: f64) -> Self {
        Bucket { tokens: capacity, capacity, rate, last: Instant::now() }
    }

    pub(crate) fn take(&mut self) -> bool {
        let now = Instant::now();
        self.tokens = (self.tokens + (now - self.last).as_secs_f64() * self.rate).min(self.capacity);
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// The newest command a session handed on (its epoch and number), so each command a later
/// `ClientMsg::Inputs` carries again goes on once.
#[derive(Debug, Default)]
pub(crate) struct Newest {
    epoch: u8,
    seq: u32,
}

impl Newest {
    /// Of the `count` commands numbered up to `seq` in `epoch` (`seq` at least `count`), those
    /// not handed on yet, which count as handed on from now. A new epoch starts the numbers over.
    pub(crate) fn fresh(&mut self, epoch: u8, seq: u32, count: usize) -> std::ops::RangeInclusive<u32> {
        if self.epoch != epoch {
            *self = Newest { epoch, seq: 0 };
        }
        // Counted wide: the client picks the numbers, the top one included.
        let first = (u64::from(seq) + 1 - count as u64).max(u64::from(self.seq) + 1);
        self.seq = self.seq.max(seq);
        // None: from past the last (`u32::MAX + 1` numbers were never sent).
        u32::try_from(first).map_or(std::ops::RangeInclusive::new(1, 0), |first| first..=seq)
    }
}

/// Strikes against a client (messages dropped for its rate), counted over a window: more than
/// `limit` within `window` of the first is too many. A client that keeps to the rate most of the
/// time never runs out of them however long it plays.
pub(crate) struct Strikes {
    count: u32,
    limit: u32,
    window: Duration,
    since: Instant,
}

impl Strikes {
    pub(crate) fn new(limit: u32, window: Duration) -> Self {
        Strikes { count: 0, limit, window, since: Instant::now() }
    }

    /// One more strike: true once there are too many.
    pub(crate) fn strike(&mut self) -> bool {
        let now = Instant::now();
        if now - self.since > self.window {
            self.count = 0;
            self.since = now;
        }
        self.count += 1;
        self.count > self.limit
    }
}
