//! Waiting to reach a fleet member again after its link broke: a node's link to the control plane
//! (`integra-server`'s fleet) and to each peer ([`crate::peers`]).
//!
//! The wait doubles after each failure, from a least to a most, and starts over once the link is
//! up again. Each wait is drawn at random from the upper half of where it stands, so the members
//! that lost the same one (a control plane restarting, a node coming back) do not all try again at
//! the same moments.

use std::time::Duration;

use integra_kernel::Random;

/// How long to wait before each try to reach a member that is down (see the module docs).
pub struct Backoff {
    least: Duration,
    most: Duration,
    /// Where the wait stands: the next is drawn from its upper half.
    wait: Duration,
    rng: Random,
}

impl Backoff {
    /// Waits from `least` to `most`, drawn from this process's randomness.
    pub fn new(least: Duration, most: Duration) -> Backoff {
        let mut seed = [0u8; 8];
        getrandom::fill(&mut seed).expect("the operating system provides randomness");
        Backoff { least, most: most.max(least), wait: least, rng: Random::seeded(u64::from_le_bytes(seed)) }
    }

    /// The wait before the next try; the one after it is twice as long, up to the most.
    pub fn wait(&mut self) -> Duration {
        let half = self.wait / 2;
        let wait = half + half.mul_f32(self.rng.next_f32());
        self.wait = (self.wait * 2).min(self.most);
        wait
    }

    /// The link is up: the next loss waits the least again.
    pub fn reset(&mut self) {
        self.wait = if integra_kernel::fault!("cluster.backoff_never_resets") { self.wait } else { self.least };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_up_to_the_most_each_in_its_upper_half_and_start_over() {
        let (least, most) = (Duration::from_millis(100), Duration::from_secs(1));
        let mut backoff = Backoff::new(least, most);
        let mut stands = least;
        for _ in 0..10 {
            let wait = backoff.wait();
            assert!(wait >= stands / 2 && wait <= stands, "{wait:?} for {stands:?}");
            stands = (stands * 2).min(most);
        }
        backoff.reset();
        assert!(backoff.wait() <= least);
    }
}
