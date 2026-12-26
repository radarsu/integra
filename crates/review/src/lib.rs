//! # integra-review
//!
//! The critic of a scene that was played and drawn: what `integra vfx lint` is to one effect, this
//! is to a whole take. It reads the pictures a replay drew with its layers, what each says is in it
//! and the client's flight log (`docs/architecture/review.md` has the format, any game's replay can
//! write it), and says what is wrong with what a player saw: a foe too small or cut by the edge,
//! a camera that looks down or whips round, guides and panels over what matters, a picture burnt
//! white or flooded by one colour, a flat shape across it, figures that are black holes, bodies
//! inside each other, blows nothing answers, things that pop onto the ground, frames that hang.
//!
//! [`review`] is all of it: [`Take::read`] reads, [`look::look`] measures a picture (every core
//! busy, no picture read at more than 640 pixels across), [`struck::answers`] what a struck body did,
//! [`judge::judge`] turns numbers into [`Report`]'s findings by the thresholds in [`Rules`].
//!
//! It draws nothing and knows no game: names are what the take calls things.

#![forbid(unsafe_code)]

mod flat;
pub mod judge;
pub mod look;
mod measures;
pub mod pixels;
pub mod report;
pub mod rules;
pub mod struck;
pub mod take;

use std::sync::atomic::{AtomicUsize, Ordering};

use look::{Grid, Look};
pub use report::Report;
pub use rules::Rules;
pub use take::Take;

/// `take` reviewed by `rules`.
pub fn review(take: &Take, rules: &Rules) -> Result<Report, String> {
    let (grid, looks) = looks(take, rules)?;
    let answers = struck::answers(take, &looks);
    Ok(judge::judge(take, &looks, &grid, &answers, rules))
}

/// Every picture of `take` measured, and the ground they are of.
pub fn looks(take: &Take, rules: &Rules) -> Result<(Grid, Vec<Look>), String> {
    let grid = Grid::round(&take.pictures);
    let looks = everywhere(&take.pictures, |p| look::look(p, &grid, rules)).into_iter().collect::<Result<_, _>>()?;
    Ok((grid, looks))
}

/// `each` of `items`, on every core, in order.
fn everywhere<T: Sync, R: Send>(items: &[T], each: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(items.len().max(1));
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { return done };
            done.push((i, each(item)));
        }
    };
    let mut out: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        workers.into_iter().flat_map(|w| w.join().expect("a worker of the review panicked")).collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}
