//! **Bursts**: short-lived effects that go off at a moment and play out by themselves (a splash,
//! a puff of dust, a burst of ink), kept only for as long as they last.
//!
//! Each [`Burst`] is when it went off, on the list's own clock, how long it lasts, its seed, and
//! what the caller keeps of it. What a burst draws is a function of those and its age (where its
//! drops are is their arcs at that age: [`crate::motion`]), so nothing of it is stepped frame by
//! frame and a frame skipped draws the same as one drawn. [`Bursts::step`] moves the clock on (or
//! [`Bursts::until`] sets it to a clock of the caller's, a page's) and lets go of those played
//! out; [`Bursts::live`] gives each one going on with its age and seed.
//! [`Dice`] draws a burst's repeatable numbers from its seed.

use integra_math::random::pair;

/// One burst: when it went off (seconds on its list's clock), how long it lasts (seconds), its
/// seed, and what the caller keeps of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burst<T> {
    pub born: f64,
    pub life: f32,
    pub seed: u64,
    pub what: T,
}

/// The bursts going off, oldest first, on a clock of their own, at most a number of them (past
/// it, the oldest give way).
#[derive(Clone, Debug)]
pub struct Bursts<T> {
    clock: f64,
    most: usize,
    list: Vec<Burst<T>>,
}

impl<T> Default for Bursts<T> {
    fn default() -> Self {
        Bursts::new(usize::MAX)
    }
}

impl<T> Bursts<T> {
    /// None yet, at most `most` at once.
    pub fn new(most: usize) -> Bursts<T> {
        Bursts { clock: 0.0, most, list: Vec::new() }
    }

    /// The clock, seconds.
    pub fn now(&self) -> f64 {
        self.clock
    }

    /// `dt` seconds on: those whose time is up are let go.
    pub fn step(&mut self, dt: f32) {
        self.until(self.clock + dt as f64);
    }

    /// The clock set to `now`, seconds on a clock the caller keeps (a page's), never back: those
    /// whose time is up are let go. A list kept on such a clock pushes and reads on it.
    pub fn until(&mut self, now: f64) {
        self.clock = self.clock.max(now);
        let now = self.clock;
        self.list.retain(|b| now - b.born < b.life as f64);
    }

    /// One going off now, lasting `life` seconds, its seed `seed`; past the most, the oldest give
    /// way.
    pub fn push(&mut self, life: f32, seed: u64, what: T) {
        self.list.push(Burst { born: self.clock, life, seed, what });
        if self.list.len() > self.most {
            let extra = self.list.len() - self.most;
            self.list.drain(..extra);
        }
    }

    /// Each one going on, oldest first: its age (seconds), its seed and what is kept of it.
    pub fn live(&self) -> impl Iterator<Item = (f32, u64, &T)> + '_ {
        let now = self.clock;
        self.list.iter().map(move |b| ((now - b.born) as f32, b.seed, &b.what))
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Let every one go (another world, another session); the clock runs on.
    pub fn clear(&mut self) {
        self.list.clear();
    }
}

/// A burst's repeatable numbers, from its seed: the same burst draws the same every frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dice(pub u64);

impl Dice {
    /// A number in 0..1 for the `i`th thing a burst throws and the `k`th thing asked of it.
    pub fn roll(&self, i: u64, k: u64) -> f32 {
        pair(self.0, i.wrapping_mul(131).wrapping_add(k))
    }

    /// A unit direction for the `i`th thing (asking `k` and `k + 1`), `up` of the way biased
    /// upwards (0: any way, 1: the upper half).
    pub fn direction(&self, i: u64, k: u64, up: f32) -> [f32; 3] {
        let z = self.roll(i, k) * 2.0 - 1.0;
        let a = self.roll(i, k + 1) * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        let y = z * (1.0 - up) + z.abs() * up;
        integra_math::vec::normalize_or_zero([r * a.cos(), y, r * a.sin()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_last_their_life_and_the_oldest_give_way() {
        let mut bursts = Bursts::new(3);
        bursts.push(1.0, 7, 'a');
        bursts.step(0.5);
        bursts.push(0.2, 8, 'b');
        let live: Vec<_> = bursts.live().map(|(age, seed, what)| (age, seed, *what)).collect();
        assert_eq!(live, [(0.5, 7, 'a'), (0.0, 8, 'b')]);
        bursts.step(0.3);
        assert_eq!(bursts.live().map(|(_, _, w)| *w).collect::<String>(), "a", "b played out");
        for c in ['c', 'd', 'e'] {
            bursts.push(5.0, 0, c);
        }
        assert_eq!(bursts.live().map(|(_, _, w)| *w).collect::<String>(), "cde", "the oldest gave way");
        bursts.clear();
        assert!(bursts.is_empty() && bursts.now() > 0.79);
    }

    #[test]
    fn a_list_on_the_page_clock_ages_by_it_and_never_runs_back() {
        let mut bursts = Bursts::new(2);
        bursts.until(100.0);
        bursts.push(1.0, 3, 'a');
        bursts.until(100.25);
        assert_eq!(bursts.live().map(|(age, seed, w)| (age, seed, *w)).collect::<Vec<_>>(), [(0.25, 3, 'a')]);
        bursts.until(99.0);
        assert_eq!(bursts.now(), 100.25, "a clock behind it is not followed back");
        bursts.until(101.5);
        assert!(bursts.is_empty(), "played out by the page clock");
    }

    #[test]
    fn dice_roll_the_same_numbers_and_point_the_way_asked() {
        let dice = Dice(0xD1CE);
        assert_eq!(dice.roll(3, 4), Dice(0xD1CE).roll(3, 4));
        assert_ne!(dice.roll(3, 4), dice.roll(4, 3));
        for i in 0..200 {
            let d = dice.direction(i, 10, 1.0);
            assert!(d[1] >= 0.0 && (integra_math::vec::length(d) - 1.0).abs() < 1e-5);
        }
    }
}
