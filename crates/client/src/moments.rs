//! Moments a client plays from stored facts ([`Moments`]): ticks the world holds (when a line
//! was cast, when a fish nibbles, when a rise went, when a run's clock started), each played once
//! as the clock it is drawn on reaches it, and none that passed before it was first seen.
//!
//! What a client shows happening comes in two ways. A moment no state holds (a jump, a blow, a
//! beast turning to hunt) is a signal the rules emit (`integra_kernel::signal`, played as it comes
//! due: [`crate::History`]). A moment a component already keeps the tick of (a phase begun, an
//! end, a time it is scheduled for, now or still to come) needs no signal: the tick is the fact,
//! and the client plays it once its clock reaches it ([`Moments::due`]). That replaces comparing
//! each frame with the last to find what changed: nothing is played twice, a moment drawn before
//! it happens waits for it, one that happened before the client looked (first seen past its
//! freshness) is taken as played, and the same fact read again, unchanged, is the same moment.
//!
//! A moment is known by a key the client makes of its facts (whose, which, and the tick), so a
//! new fact (another cast, another nibble) is another moment. What the client keeps is the moments
//! played; [`Moments::retain`] lets go of those whose facts are gone.

use std::collections::BTreeSet;

/// The moments played, by key `K` (see the [module docs](self)).
#[derive(Clone, Debug)]
pub struct Moments<K> {
    played: BTreeSet<K>,
}

impl<K> Default for Moments<K> {
    fn default() -> Self {
        Moments { played: BTreeSet::new() }
    }
}

impl<K: Ord> Moments<K> {
    pub fn new() -> Self {
        Moments::default()
    }

    /// Whether moment `key` comes due this frame, `age` seconds after it as it is drawn (negative:
    /// still to come): once, the first frame its age is 0 or more and no more than `fresh`. One
    /// first seen past `fresh` happened before it could be seen: taken as played, never due.
    pub fn due(&mut self, key: K, age: f32, fresh: f32) -> bool {
        if age < 0.0 || self.played.contains(&key) {
            return false;
        }
        self.played.insert(key);
        age <= fresh
    }

    /// Whether moment `key` was played (or passed unseen).
    pub fn played(&self, key: &K) -> bool {
        self.played.contains(key)
    }

    /// Keep only the moments `keep` keeps: those whose facts still stand.
    pub fn retain(&mut self, keep: impl FnMut(&K) -> bool) {
        self.played.retain(keep);
    }

    /// Forget every moment (another world).
    pub fn clear(&mut self) {
        self.played.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A moment is due once as its clock reaches it, never before; one first seen too late is taken
    /// as played; a new fact is a new moment.
    #[test]
    fn a_moment_is_due_once_as_its_clock_reaches_it() {
        let mut moments: Moments<(u64, u64)> = Moments::new();
        assert!(!moments.due((1, 100), -0.2, 0.4), "still to come");
        assert!(moments.due((1, 100), 0.05, 0.4));
        assert!(!moments.due((1, 100), 0.1, 0.4), "once");
        assert!(!moments.due((2, 90), 3.0, 0.4), "before it was seen: not played");
        assert!(moments.played(&(2, 90)));
        assert!(moments.due((1, 140), 0.0, 0.4), "another nibble, another moment");
        moments.retain(|&(who, _)| who == 2);
        assert!(!moments.played(&(1, 100)) && moments.played(&(2, 90)));
    }
}
