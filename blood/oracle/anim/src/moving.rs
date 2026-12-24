//! The gait and the figure, compiled from the crate's sources (build.rs).
#![allow(dead_code, unused_imports, clippy::all)]
pub use integra_model::anim::{Sample, clip, humanoid, ik};

pub mod action {
    use super::Sample;
    use crate::math::{Quat, V3};
    use integra_model::anim;
    /// The game's actions, or what stands for one: how much of each canonical bone it has taken, and what it does.
    pub enum ActionSet { Game(anim::ActionSet), One }
    pub enum ActionLayer { Game(anim::ActionLayer), One { taken: [f32; 25], turn: f32 } }
    impl ActionLayer {
        pub fn weight(&self, bone: usize, set: &ActionSet) -> f32 {
            match (self, set) {
                (ActionLayer::Game(layer), ActionSet::Game(set)) => layer.weight(bone, set),
                (ActionLayer::One { taken, .. }, _) => taken[bone],
                _ => 0.0,
            }
        }
        pub fn apply(&self, set: &ActionSet, s: &mut Sample) {
            match (self, set) {
                (ActionLayer::Game(layer), ActionSet::Game(set)) => layer.apply(set, s),
                (ActionLayer::One { taken, turn }, _) => {
                    for (b, w) in taken.iter().enumerate() {
                        s.rotations[b] = s.rotations[b].nlerp(Quat::from_axis_angle(V3::X, *turn), *w);
                    }
                }
                _ => {}
            }
        }
    }
}
pub use action::{ActionLayer, ActionSet};
pub mod locomotion {
    include!(concat!(env!("OUT_DIR"), "/locomotion.rs"));
}
pub mod figure {
    include!(concat!(env!("OUT_DIR"), "/figure.rs"));
}
