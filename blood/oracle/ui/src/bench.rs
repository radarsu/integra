//! What a frame of the game's HUD, reading and drawing its icons and its values cost.
use std::hint::black_box;
use std::time::Instant;
use crate::{document, icons};

#[derive(serde::Serialize)]
struct Slot { shown: bool, name: String, cooldown: f32, charges: u32, keys: [f32; 4] }

fn time(name: &str, count: usize, mut each: impl FnMut(usize)) {
    let mut best = f64::INFINITY;
    for _ in 0..5 {
        let start = Instant::now();
        for n in 0..count { each(n) }
        best = best.min(start.elapsed().as_secs_f64() * 1e6 / count as f64);
    }
    println!("{name} {best:.2} µs");
}

pub fn run(hud: &str, folder: &str) {
    time("load", 1, |_| { black_box(document::load(hud, 24)); });
    let mut run = document::load(hud, 24);
    let values: Vec<_> = (0..64).map(|n| run.values(n)).collect();
    for n in 0..64 { run.play(n, &values[n]); }
    time("frame", 256, |n| { black_box(run.play(n, &values[n % 64])); });
    time("still frame", 256, |n| { black_box(run.play(n, &values[0])); });
    let json: Vec<_> = values.iter().map(|v| v.tree()).collect();
    let mut held = integra_ui::Values::new();
    time("refill", 512, |_| held.refill(&json[0]).unwrap());
    let mut slots: Vec<_> = (0..48u32).map(|i| Slot { shown: i % 3 > 0, name: format!("slot {i}"), cooldown: 0.0, charges: i, keys: [0.1, 0.2, 0.3, 0.4] }).collect();
    let mut held = integra_ui::Values::new();
    time("write", 512, |n| {
        for (i, slot) in slots.iter_mut().enumerate() { slot.cooldown = (n + i) as f32 }
        held.write("slots", &slots)
    });
    let files: Vec<_> = icons::svgs(folder).iter().map(|p| std::fs::read(p).unwrap()).collect();
    let read = |b: &Vec<u8>| resvg::usvg::Tree::from_data(b, &resvg::usvg::Options::default()).unwrap();
    time("read icons", 1, |_| for f in &files { black_box(read(f)); });
    let trees: Vec<_> = files.iter().map(read).collect();
    time("draw icons", 1, |_| for t in &trees { black_box(icons::draw(t, 48, icons::height(t, 48))); });
}
