use bytemuck::{Pod, Zeroable};
use integra_math::random::Rng;
use serde::{Deserialize, Serialize};

use crate::component::Component;

/// The world's only source of randomness: the shared generator ([`integra_math::random::Rng`],
/// SplitMix64) with its state stored as a resource.
///
/// Because its state is part of the world, every snapshot carries it, every fork continues it
/// independently, and a replay draws exactly the same numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Random {
    pub state: u64,
}

impl Component for Random {
    const NAME: &'static str = "kernel.Random";
}

impl Random {
    /// The stream of `seed` ([`Rng::seeded`]).
    pub fn seeded(seed: u64) -> Self {
        Random { state: Rng::seeded(seed).state }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.draw(Rng::next_u64)
    }

    /// Uniform in `[0, 1)` ([`Rng::unit`]).
    pub fn next_f32(&mut self) -> f32 {
        self.draw(Rng::unit)
    }

    /// Uniform in `[0, n)` ([`Rng::below`]).
    pub fn below(&mut self, n: u32) -> u32 {
        self.draw(|rng| rng.below(n))
    }

    pub fn range(&mut self, low: f32, high: f32) -> f32 {
        self.draw(|rng| rng.range(low, high))
    }

    fn draw<T>(&mut self, f: impl FnOnce(&mut Rng) -> T) -> T {
        let mut rng = Rng { state: self.state };
        let out = f(&mut rng);
        self.state = rng.state;
        out
    }
}
