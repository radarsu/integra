//! Time per question, the least of several rounds.
use super::*;
use std::hint::black_box;
fn time(name: &str, n: usize, rounds: usize, mut f: impl FnMut() -> u64) {
    let mut best = f64::MAX;
    for _ in 0..rounds { let t = std::time::Instant::now(); black_box(f()); best = best.min(t.elapsed().as_nanos() as f64) }
    println!("{name:<16} {:9.1} ns", best / n as f64);
}
pub fn run() {
    let t = town(17, 1);
    let mesh = Mesh::new(DEFAULT);
    let mut r = Random::seeded(3);
    for (name, p) in [("walker", PROFILES[0]), ("climber", PROFILES[1])] {
        println!("{name}");
        let q = mesh.query(&t, p);
        let ends: Vec<(Vec3, Vec3)> = (0..200).map(|_| { let a = spot(&mut r, &q, 38.0); let b = v((a.x + r.range(-28.0, 28.0)).clamp(-38.0, 38.0), 0.0, (a.z + r.range(-28.0, 28.0)).clamp(-38.0, 38.0)); (a, v(b.x, q.floor(v(b.x, 0.5, b.z), 0.0, 20.0).unwrap_or(0.0), b.z)) }).collect();
        time("tile + layer", 64, 15, || { mesh.clear(); let q = mesh.query(&t, p); (0..64).map(|k| q.nearest(v((k % 8) as f32 * 8.0 - 28.0, 0.0, (k / 8) as f32 * 8.0 - 28.0), 0.0).is_some() as u64).sum() });
        time("raycast", 200, 60, || { let q = mesh.query(&t, p); ends.iter().filter(|e| q.raycast(e.0, e.1).clear).count() as u64 });
        time("path", 200, 30, || { let q = mesh.query(&t, p); ends.iter().map(|e| q.path(e.0, e.1, Limits::default()).expanded as u64).sum() });
        let game = Limits { nodes: 256, refine: 24.0, corners: 2, snap: 2.0, room: 40.0 };
        time("path first", 200, 30, || { let q = mesh.query(&t, p); ends.iter().map(|e| q.path(e.0, e.1, game).expanded as u64).sum() });
        let mut flow = Flow::default();
        time("flow 12 m", 1, 30, || { mesh.query(&t, p).flow(v(2.0, 0.0, -8.0), 12.0, 100_000, &mut flow); flow.len() as u64 });
        time("beacon", 1, 30, || mesh.query(&t, p).beacon(v(36.0, 0.0, 36.0), 80.0, usize::MAX).len() as u64);
        let beacon = q.beacon(v(36.0, 0.0, 36.0), 80.0, usize::MAX);
        time("lead", 200, 30, || { let q = mesh.query(&t, p); ends.iter().map(|e| q.lead(&beacon, e.0, game).corners.len() as u64).sum() });
    }
    let agent = |r: &mut Random, size: f32| Agent { pos: v(r.range(-size, size), 0.0, r.range(-size, size)), vel: v(r.range(-4.0, 4.0), 0.0, r.range(-4.0, 4.0)), radius: 0.5 };
    let crowd: Vec<Agent> = (0..1000).map(|_| agent(&mut r, 6.0)).collect();
    for n in [4usize, 24] { time(&format!("avoid {n}"), 900, 60, || (0..900).map(|i| steer::avoid(&crowd[i], v(3.0, 0.0, 1.0), &crowd[i + 1..i + 1 + n], 1.5).x as u64).sum()); }
}
