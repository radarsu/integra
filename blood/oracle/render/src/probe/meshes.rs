//! Meshes and visibility: what the CPU decides of them (`meshes`), and what that costs (`mesh-bench`).
//! What a file keeps to itself is hashed from within it (`src/inside/`).
use super::*;
use std::time::Instant;

fn plain() -> Renderer {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
    pollster::block_on(Renderer::headless(64, 64, settings)).expect("a device")
}

pub fn run() {
    crate::static_mesh::oracle::golden();
    let mut renderer = plain();
    crate::box_sets::oracle::golden(&mut renderer);
    crate::blades::oracle::golden(&mut renderer);
    crate::impostor::oracle::golden();
}

pub fn bench() {
    crate::static_mesh::oracle::bench(&mut |name, items, rounds, work| {
        let mut best = f64::MAX;
        for _ in 0..rounds {
            let start = Instant::now();
            work();
            best = best.min(start.elapsed().as_nanos() as f64);
        }
        println!("{name}: {:.2} ns", best / items as f64);
    });
}
