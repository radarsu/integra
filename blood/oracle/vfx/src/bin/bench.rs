//! `cargo run --release --bin bench`: the time a frame of the game's ten heaviest effects takes, as `bench/main.blood`
//! times the port. (The platform's own `sin` and `exp`: `src/main.rs` answers them with the engine's.)
#[path = "../library.rs"]
#[allow(dead_code)]
mod library;

use std::hint::black_box;
use std::time::Instant;

use integra_vfx::{bake, lasts, play, Draws, EffectId, Instance, Library, Output, Quality};

/// (For `library.rs`, which hashes what it reads.)
#[allow(dead_code)]
fn text_hash(_: &str) -> String {
    String::new()
}

const HEAVIEST: [&str; 10] = [
    "firework-kiku",
    "firework-yae-shin",
    "fire-dragon-flight",
    "nue-reprisal-front",
    "water-release-flight",
    "lightning-strike",
    "nue-drum-shock",
    "nue-charge-run",
    "thunder-spear-impact",
    "nue-landing-wet",
];
const FRAMES: u32 = 240;
const TIMES: u32 = 9;

fn frame(library: &Library, ids: &[EffectId], quality: Quality, k: u32, out: &mut Output) -> usize {
    out.clear();
    for (i, &id) in ids.iter().enumerate() {
        let age = (k as f32 / 60.0 + i as f32 * 0.37) % lasts(library, id).min(4.0);
        let instance = Instance {
            velocity: [3.0, 0.0, 0.0],
            ground: Some(&|_, _| 0.0),
            ..Instance::at(id, i as u64, age, [i as f32 * 3.0 + 3.0 * age, 1.0, 0.0], [0.0, 0.0, 1.0])
        };
        play(library, &instance, quality, out);
    }
    out.particles.len() + out.sprites.len() + out.ribbons().iter().map(|r| r.points.len()).sum::<usize>() + out.emitters.len()
}

/// The least microseconds of [`TIMES`] runs of `work`, `each` of them a run's, and what the last counted.
fn say(what: &str, each: u32, mut work: impl FnMut() -> usize) {
    let mut least = f64::INFINITY;
    let mut counted = 0;
    for _ in 0..TIMES {
        let from = Instant::now();
        counted = black_box(work());
        least = least.min(from.elapsed().as_secs_f64());
    }
    println!("{what}: {} us ({counted})", least / each as f64 * 1e6);
}

fn main() {
    let files = library::Files::read();
    let library = files.library();
    let ids: Vec<EffectId> = HEAVIEST.iter().filter_map(|name| library.id(name)).collect();
    for (what, quality, compact, simulated, gpu) in [
        ("a frame of ten, handed to the GPU at high", Quality::High, true, true, true),
        ("a frame of ten, all of it here at max", Quality::Max, false, true, false),
        ("a frame of ten, in closed form at max", Quality::Max, false, false, false),
    ] {
        let mut out = Output::default();
        (out.compact, out.simulated, out.gpu) = (compact, simulated, gpu);
        (out.volumetric, out.draws_fog, out.draws_decals) = (true, true, true);
        say(what, FRAMES, || (0..FRAMES).map(|k| frame(&library, &ids, quality, k, &mut out)).sum());
    }
    say("every effect of the game read", 1, || files.library().effects().count());
    let draws = Draws { volumes: true, fog: true, decals: true, simulated: false };
    say("the ten's costs baked", 1, || ids.iter().map(|&id| bake(&library, id, Quality::High, draws).samples.len()).sum());
}
