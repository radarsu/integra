//! Microseconds a break: the least mean over several rounds, each of the breaks of seeds 1..=[`SEEDS`].
use super::*;
use std::hint::black_box;
const SEEDS: u64 = 16;
fn time(name: &str, mut f: impl FnMut(u64)) {
    let mut best = f64::MAX;
    for _ in 0..20 { let t = std::time::Instant::now(); for seed in 1..=SEEDS { f(seed) } best = best.min(t.elapsed().as_nanos() as f64) }
    println!("{name:<16} {:8.1} us", best / 1000.0 / SEEDS as f64);
}
pub fn run() {
    let mut f = Fracturer::new();
    let block = Region::of_box([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
    for n in [8, 16, 32, 64] { time(&format!("block_{n}"), |seed| { let s = Sites::scatter(&block, n, seed, Some([0.0, 1.0, 0.0])); black_box(f.hull(&block, &s, fresh)); }) }
    let (points, indices) = cuboid([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
    let mesh = skin(&points);
    let region = Region::hull_of_mesh(&mesh);
    for n in [8, 16, 32, 64] { time(&format!("crate_{n}"), |seed| { let s = Sites::scatter(&region, n, seed, None); black_box(f.mesh(&s, &mesh, &indices, fresh)); }) }
    for splits in [2, 3, 4] {
        let (points, indices) = icosphere(0.6, splits);
        let mesh = skin(&points);
        let region = Region::hull_of_mesh(&mesh);
        for n in [8, 16, 32, 64] { time(&format!("ball_{}_{n}", indices.len() / 3), |seed| { let s = Sites::scatter(&region, n, seed, Some([0.0, 0.6, 0.0])); black_box(f.mesh(&s, &mesh, &indices, fresh)); }) }
        time(&format!("hull_of_{}", indices.len() / 3), |_| { black_box(Region::hull_of_mesh(&mesh)); });
    }
    let s = Sites::scatter(&block, 64, 1, None);
    time("nearest_made", |_| { black_box(s.nearest(&block)); });
    let near = s.nearest(&block);
    let mut r = Rng::seeded(3);
    let asked: Vec<[f32; 3]> = (0..4096).map(|_| { let p = draw(&mut r, 0.5); [p[0], p[1] + 0.5, p[2]] }).collect();
    time("nearest_4096", |_| { black_box(asked.iter().map(|&p| near.nearest(p)).sum::<usize>()); });
}
