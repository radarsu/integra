//! A client's loading steps, run under each frame's budget: each feature owns one small step of
//! the loading (bake one model, upload one chunk), says how soon what it loads is needed now
//! ([`Step::need`]) and which steps it comes after ([`Step::after`]), and the client runs them
//! ([`Steps::run`]): the most needed first, as long as one did any work and the frame's budget
//! lasts. Adding preparation adds a step, never a branch of the frame loop.
//!
//! The steps are put in order once ([`Steps::new`]) by the kernel's resolver
//! (`integra_kernel::order`, the one that orders a game's systems): every constraint kept, where
//! they leave a choice the step listed first first, the same order in every build; a step placed
//! after a name no step has, or a cycle, is a programming error and panics there. Among steps
//! needed alike, that order is the order they work in.
//!
//! What each step's work took of the page's thread is said to the open load
//! ([`crate::loads::page`], by the step's name) and handed to the caller (`spent`: the flight log's
//! line of what loading waits on, say, which [`Spent`] keeps).

use std::collections::BTreeMap;

use super::Need;

/// One step of a client's loading, over the client `A` (see the [module docs](self)).
pub struct Step<A> {
    /// Its name: what other steps come after, and what its work is counted under.
    pub name: &'static str,
    /// The steps it comes after.
    pub after: &'static [&'static str],
    /// How soon what it loads is needed now; none: it does not run now.
    pub need: fn(&A) -> Option<Need>,
    /// One piece of its work, if it has any: whether it did some.
    pub step: fn(&mut A) -> bool,
}

/// A client's loading steps in their order (see the [module docs](self)).
pub struct Steps<A: 'static> {
    steps: &'static [Step<A>],
    order: Vec<usize>,
}

impl<A> Steps<A> {
    /// `steps`, put in the one order their constraints give. Panics on a step placed after a name
    /// no step has, and on a cycle.
    pub fn new(steps: &'static [Step<A>]) -> Steps<A> {
        let placings: Vec<integra_kernel::Placing<'_>> =
            steps.iter().map(|s| integra_kernel::Placing { name: s.name, after: s.after, before: &[] }).collect();
        let order = match integra_kernel::order(&placings) {
            Ok(order) => order,
            Err(integra_kernel::Unordered::Unknown { by, name }) => {
                panic!("loading step `{by}` comes after `{name}`, which no step is")
            }
            Err(integra_kernel::Unordered::Cycle(stuck)) => panic!("loading steps in a cycle: {}", stuck.join(", ")),
        };
        Steps { steps, order }
    }

    /// The steps' names, in their order.
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.order.iter().map(|&i| self.steps[i].name)
    }

    /// Run the steps due on `client`: those needed no later than `least`, the most needed first
    /// (ties in their order), each a piece at a time, round again from the most needed after any
    /// did work, until none has any or `budget_ms` of the page's clock (`clock`: none, not known,
    /// and the budget is spent) has gone since `began` (when the frame's loading began, before the
    /// steps). Each step's work is said to the open load ([`crate::loads::page`]) and handed to
    /// `spent` (its name and the ms it took).
    pub fn run(
        &self,
        client: &mut A,
        began: Option<f64>,
        budget_ms: f64,
        least: Need,
        clock: impl Fn() -> Option<f64>,
        mut spent: impl FnMut(&mut A, &'static str, f64),
    ) {
        let mut due: Vec<(Need, &Step<A>)> = self
            .order
            .iter()
            .map(|&i| &self.steps[i])
            .filter_map(|step| (step.need)(client).filter(|need| *need <= least).map(|need| (need, step)))
            .collect();
        // A stable sort: steps needed alike keep their order.
        due.sort_by_key(|(need, _)| *need);
        loop {
            let worked = due.iter().any(|(_, step)| {
                let from = clock();
                let worked = (step.step)(client);
                if worked && let (Some(from), Some(to)) = (from, clock()) {
                    crate::loads::page(step.name, to - from);
                    spent(client, step.name, to - from);
                }
                worked
            });
            let gone = clock().zip(began).map_or(f64::INFINITY, |(now, start)| now - start);
            if !worked || gone >= budget_ms {
                break;
            }
        }
    }
}

/// What each step's work took of the page's thread since it was last taken, and how many pieces
/// ([`Spent::take`]): the `spent` of [`Steps::run`], kept for a line of the flight log.
#[derive(Default)]
pub struct Spent(BTreeMap<&'static str, (f64, u32)>);

impl Spent {
    /// `ms` more of step `name`'s work, one piece.
    pub fn add(&mut self, name: &'static str, ms: f64) {
        let spent = self.0.entry(name).or_default();
        spent.0 += ms;
        spent.1 += 1;
    }

    /// What each step took since the last time, by name: `[ms to a tenth, pieces]`; and a fresh start.
    pub fn take(&mut self) -> serde_json::Map<String, serde_json::Value> {
        std::mem::take(&mut self.0)
            .into_iter()
            .map(|(name, (ms, pieces))| (name.to_owned(), serde_json::json!([crate::flight::round(ms, 1), pieces])))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[derive(Default)]
    struct Client {
        /// Pieces of work each step has left: `a`, `b`, `c`.
        left: [u32; 3],
        /// What ran, in order.
        ran: Vec<&'static str>,
        /// How soon `c` is needed.
        c_need: Option<Need>,
    }

    fn work(client: &mut Client, i: usize, name: &'static str) -> bool {
        if client.left[i] == 0 {
            return false;
        }
        client.left[i] -= 1;
        client.ran.push(name);
        true
    }

    // `a` after `b`; `c` needed as the client says.
    const STEPS: &[Step<Client>] = &[
        Step { name: "a", after: &["b"], need: |_| Some(Need::Soon), step: |c| work(c, 0, "a") },
        Step { name: "b", after: &[], need: |_| Some(Need::Soon), step: |c| work(c, 1, "b") },
        Step { name: "c", after: &[], need: |c| c.c_need, step: |c| work(c, 2, "c") },
    ];

    #[test]
    fn the_most_needed_runs_first_then_the_steps_in_their_order_until_none_has_work() {
        let steps = Steps::new(STEPS);
        assert_eq!(steps.names().collect::<Vec<_>>(), ["b", "a", "c"]);
        let mut client = Client { left: [1, 2, 1], c_need: Some(Need::Now), ..Client::default() };
        let mut spent = Spent::default();
        let tick = Cell::new(0.0);
        let clock = || {
            tick.set(tick.get() + 1.0);
            Some(tick.get())
        };
        steps.run(&mut client, clock(), f64::INFINITY, Need::Later, clock, |_, name, ms| spent.add(name, ms));
        // `c` (needed now) first, then round again from the most needed each time one worked.
        assert_eq!(client.ran, ["c", "b", "b", "a"]);
        let taken = spent.take();
        assert_eq!(taken["b"], serde_json::json!([2.0, 2]));
        assert!(spent.take().is_empty());
    }

    #[test]
    fn steps_needed_later_than_the_least_wait_and_the_budget_stops_the_round() {
        let steps = Steps::new(STEPS);
        let mut client = Client { left: [5, 5, 5], c_need: Some(Need::Later), ..Client::default() };
        let tick = Cell::new(0.0);
        let clock = || {
            tick.set(tick.get() + 1.0);
            Some(tick.get())
        };
        // The clock goes a ms on each time it is read: twice a piece and once after each round, so
        // the second round ends 6 ms after the loading began.
        steps.run(&mut client, clock(), 5.0, Need::Soon, clock, |_, _, _| {});
        assert_eq!(client.ran, ["b", "b"]);
    }

    #[test]
    #[should_panic(expected = "loading steps in a cycle: a, b")]
    fn a_cycle_is_a_programming_error() {
        const CYCLE: &[Step<()>] = &[
            Step { name: "a", after: &["b"], need: |_| None, step: |_| false },
            Step { name: "b", after: &["a"], need: |_| None, step: |_| false },
        ];
        Steps::new(CYCLE);
    }
}
