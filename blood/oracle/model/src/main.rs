//! The model engine's results as one hash per part, which `ig.model`'s golden tests assert.
//! `cargo run -- <part>…` prints the named parts only; `fixtures` also writes the pictures the
//! golden tests read. `bakes <list>` hashes whole bakes ([`bakes`]).
//! `cases <list>` says what every case of a case file comes to ([`cases`]); `odd` what the decoders
//! make of pictures that break the rules.
//!
//! What the model crate keeps to itself (refining weights, baking surface detail, clothes following
//! the skin) is compiled in here from its sources, over the crate's own types.
#![allow(dead_code)]
mod assets;
mod bakes;
mod cases;
mod codecs;
mod forms;
mod maths;

use integra_model::{cloth, hair, math, pose, recipe, texture, tiers::BlockFormat};

mod bake {
    pub use integra_model::bake::*;
    pub fn quantise_weights(weights: &[(usize, f32)]) -> ([u8; 4], [u8; 4]) {
        let (mut joints, mut quantised) = ([0u8; 4], [0u8; 4]);
        let mut total = 0;
        for (slot, &(bone, w)) in weights.iter().take(4).enumerate() {
            joints[slot] = bone as u8;
            quantised[slot] = (w * 255.0).round() as u8;
            total += quantised[slot] as i32;
        }
        quantised[0] = (quantised[0] as i32 + 255 - total).clamp(0, 255) as u8;
        (joints, quantised)
    }
}
mod detail {
    pub use integra_model::detail::*;
    pub fn run_parallel<T>(items: &[usize], f: impl Fn(usize) -> T) -> Vec<T> {
        items.iter().map(|&i| f(i)).collect()
    }
}
#[path = "../../../../crates/model/src/deform.rs"]
mod deform;
#[path = "../../../../crates/model/src/surface.rs"]
mod surface;
#[path = "../../../../crates/model/src/weights.rs"]
mod weights;

const PARTS: [(&str, fn() -> u64); 23] = [
    ("math", maths::hash),
    ("deflate", codecs::deflate),
    ("png", codecs::png),
    ("pngs", codecs::png_kinds),
    ("jpeg", codecs::jpeg),
    ("fixtures", codecs::fixtures),
    ("damaged", codecs::damaged),
    ("poses", forms::poses),
    ("field", forms::field),
    ("refined", forms::refined),
    ("unwrapped", forms::unwrapped),
    ("textures", forms::textures),
    ("grained", forms::grained),
    ("deformed", forms::deformed),
    ("mips", forms::mips),
    ("blocks", || forms::blocks(BlockFormat::Bc7)),
    ("blocks_astc", || forms::blocks(BlockFormat::Astc4x4)),
    ("levels", forms::levels),
    ("decals", codecs::decals),
    ("asset", assets::hash),
    ("gltf", bakes::gltf),
    ("nets", bakes::nets),
    ("appeal", bakes::appeal),
];

fn main() {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, list] = &wanted[..]
        && mode == "bakes"
    {
        return bakes::list(list);
    }
    if let [mode, list] = &wanted[..]
        && mode == "cases"
    {
        return cases::write(list);
    }
    if wanted == ["odd"] {
        return codecs::odd();
    }
    for (name, hash) in PARTS {
        if wanted.is_empty() || wanted.iter().any(|w| w == name) {
            println!("{name} 0x{:016x}", hash());
        }
    }
}
