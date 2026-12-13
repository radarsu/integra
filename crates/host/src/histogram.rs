//! A histogram of non-negative whole values in a fixed 4 KB, for telemetry that is always on.

use serde_json::{Value, json};

/// Values below this are counted exactly; above, each power of two is split in [`SUB`] buckets,
/// so a quantile is within one of those parts of its power of two.
const EXACT: u64 = 16;
const SUB: u64 = 8;
const BUCKETS: usize = (EXACT + (64 - 4) * SUB) as usize;

/// A histogram of non-negative whole values (microseconds, nanoseconds, bytes).
#[derive(Clone)]
pub struct Histogram {
    counts: Box<[u64; BUCKETS]>,
    count: u64,
    sum: u128,
    max: u64,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram { counts: Box::new([0; BUCKETS]), count: 0, sum: 0, max: 0 }
    }
}

fn bucket(value: u64) -> usize {
    if value < EXACT {
        return value as usize;
    }
    let power = 63 - value.leading_zeros() as u64;
    (EXACT + (power - 4) * SUB + ((value >> (power - 3)) & (SUB - 1))) as usize
}

/// The smallest value of bucket `index`.
fn floor_of(index: usize) -> u64 {
    let index = index as u64;
    if index < EXACT {
        return index;
    }
    let power = (index - EXACT) / SUB + 4;
    (1 << power) + ((index - EXACT) % SUB) * (1 << (power - 3))
}

impl Histogram {
    pub fn record(&mut self, value: u64) {
        self.counts[bucket(value)] += 1;
        self.count += 1;
        self.sum += value as u128;
        self.max = self.max.max(value);
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    /// Every value recorded, added up.
    pub fn sum(&self) -> u128 {
        self.sum
    }

    pub fn max(&self) -> u64 {
        self.max
    }

    /// Take in everything `other` recorded.
    pub fn merge(&mut self, other: &Histogram) {
        for (mine, theirs) in self.counts.iter_mut().zip(other.counts.iter()) {
            *mine += theirs;
        }
        self.count += other.count;
        self.sum += other.sum;
        self.max = self.max.max(other.max);
    }

    /// Forget everything recorded.
    pub fn clear(&mut self) {
        self.counts.fill(0);
        self.count = 0;
        self.sum = 0;
        self.max = 0;
    }

    /// The value at quantile `q` (0..=1): the lower bound of its bucket, the largest exactly.
    pub fn quantile(&self, q: f64) -> u64 {
        self.quantile_among(q, self.count)
    }

    /// The value at quantile `q` of `of` values: those recorded and, for the rest, zeros (what
    /// was not recorded because it did not happen: a rule that did not run on a tick cost it
    /// nothing).
    pub fn quantile_among(&self, q: f64, of: u64) -> u64 {
        let of = of.max(self.count);
        if self.count == 0 {
            return 0;
        }
        let rank = ((q * of as f64).ceil() as u64).clamp(1, of);
        let zeros = of - self.count;
        if rank <= zeros {
            return 0;
        }
        let rank = rank - zeros;
        if rank == self.count {
            return self.max;
        }
        let mut seen = 0;
        for (index, &n) in self.counts.iter().enumerate() {
            seen += n;
            if seen >= rank {
                return floor_of(index).min(self.max);
            }
        }
        self.max
    }

    /// `{n, mean, p50, p95, p99, max}`, each value divided by `unit` (1000: microseconds as ms).
    pub fn summary(&self, unit: f64) -> Value {
        let round = |v: f64| (v / unit * 1000.0).round() / 1000.0;
        json!({
            "n": self.count,
            "mean": if self.count == 0 { 0.0 } else { round(self.sum as f64 / self.count as f64) },
            "p50": round(self.quantile(0.5) as f64),
            "p95": round(self.quantile(0.95) as f64),
            "p99": round(self.quantile(0.99) as f64),
            "max": round(self.max as f64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_cover_every_value_in_order() {
        let mut last = 0;
        for value in (0..20_000u64).chain([u32::MAX as u64, u64::MAX]) {
            let b = bucket(value);
            assert!(b >= last && b < BUCKETS, "{value} in bucket {b}");
            assert!(floor_of(b) <= value, "{value}: bucket {b} starts at {}", floor_of(b));
            last = b;
        }
    }

    #[test]
    fn quantiles_are_within_a_bucket_and_the_largest_exact() {
        let mut h = Histogram::default();
        for v in 1..=1000 {
            h.record(v);
        }
        for (q, exact) in [(0.5, 500.0), (0.95, 950.0), (0.99, 990.0)] {
            let got = h.quantile(q) as f64;
            assert!(got <= exact && got >= exact * 0.875, "p{q}: {got}");
        }
        assert_eq!(h.quantile(1.0), 1000);
    }

    #[test]
    fn what_was_not_recorded_counts_as_zeros() {
        let mut h = Histogram::default();
        for v in 1..=10 {
            h.record(v);
        }
        // Ten values among a hundred: the lowest ninety are zeros.
        assert_eq!(h.quantile_among(0.5, 100), 0);
        assert_eq!(h.quantile_among(0.9, 100), 0);
        assert_eq!(h.quantile_among(0.91, 100), 1);
        assert_eq!(h.quantile_among(0.95, 100), 5);
        assert_eq!(h.quantile_among(1.0, 100), 10);
        assert_eq!(h.quantile_among(0.5, 10), h.quantile(0.5));
    }

    #[test]
    fn merged_is_both_and_cleared_is_none() {
        let (mut a, mut b, mut both) = (Histogram::default(), Histogram::default(), Histogram::default());
        for v in 0..500u64 {
            let h = if v % 3 == 0 { &mut a } else { &mut b };
            h.record(v * 37);
            both.record(v * 37);
        }
        a.merge(&b);
        assert_eq!((a.count(), a.sum(), a.max()), (both.count(), both.sum(), both.max()));
        assert_eq!(a.summary(1.0), both.summary(1.0));
        a.clear();
        assert_eq!(a.summary(1.0), Histogram::default().summary(1.0));
    }
}
