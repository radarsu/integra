//! Time per query, the least of several rounds.
use super::*;
use std::hint::black_box;
fn time(name: &str, n: usize, mut f: impl FnMut() -> u64) {
    let mut best = f64::MAX;
    for _ in 0..40 { let t = std::time::Instant::now(); black_box(f()); best = best.min(t.elapsed().as_nanos() as f64) }
    println!("{name:<24} {:8.2} ns", best / n as f64);
}
pub fn posts(r: &mut Random, n: usize) -> Vec<Hull> { (0..n).map(|_| Hull::boxed(Aabb::from_center(within(r, 100.0, 10.0, 100.0), v(0.5, 2.0, 0.5)))).collect() }
pub fn run() {
    let mut r = Random::seeded(91);
    let hulls = posts(&mut r, 2000);
    let mut lines = vec![vec![]; 3];
    for i in 0..4096 {
        let from = within(&mut r, 120.0, 15.0, 120.0);
        let way = within(&mut r, 1.0, 0.3, 1.0).normalize_or_zero(); let near = r.range(0.5, 8.0); let far = within(&mut r, 120.0, 15.0, 120.0); let flat = r.range(-60.0, 60.0);
        for (k, to) in [from + way * near, far, from + if i % 2 == 0 { v(flat, 0.0, 0.0) } else { v(0.0, 0.0, flat) }].into_iter().enumerate() { lines[k].push(Segment::new(from, to, 1e-3, 1e-4)) }
    }
    let index = HullIndex::new(hulls.clone());
    for (k, name) in ["clear short", "clear long", "clear axis"].into_iter().enumerate() { time(name, 4096, || lines[k].iter().filter(|l| index.clear(l)).count() as u64) }
    let mixed = town(&mut r, 2000); let cut = HullIndex::new(mixed.clone());
    time("clear mixed long", 4096, || lines[1].iter().filter(|l| cut.clear(l)).count() as u64);
    let mut found = vec![];
    time("overlapping", 4096, || { let mut n = 0; for l in &lines[0] { found.clear(); index.overlapping(&l.reach(), &mut found); n += found.len() as u64 } n });
    time("build 2000", 2000, || HullIndex::new(hulls.clone()).len() as u64);
    let boxes: Vec<Aabb> = (0..1000).map(|_| Aabb::from_center(within(&mut r, 50.0, 1.0, 50.0), v(0.4, 0.9, 0.4))).collect();
    let mut bodies_ix = BodyIndex::of(4.0, boxes.iter().copied());
    time("bodies near 3 m", 1000, || { let mut n = 0; for b in &boxes { found.clear(); bodies_ix.near(b.center(), 3.0, &mut found); n += found.len() as u64 } n });
    let moves: Vec<Vec3> = (0..1000).map(|_| within(&mut r, 0.6, 0.0, 0.6)).collect();
    let mut sign = 1.0f32;
    time("bodies set", 1000, || { sign = -sign; for i in 0..1000 { bodies_ix.set(i as u32, boxes[i].translated(moves[i] * sign)) } 0 });
    let few = BodyIndex::of(4.0, boxes[..100].iter().copied());
    time("bodies near of 100", 1000, || { let mut n = 0; for b in &boxes { found.clear(); few.near(b.center(), 3.0, &mut found); n += found.len() as u64 } n });
    let crowd = Targets::new(bodies(&mut r, 100)); let shapes: Vec<Reach> = (0..1024).map(|k| shape(&mut r, k)).collect();
    time("reach of 100", 1024, || shapes.iter().map(|s| crowd.reach(s, &Open).len() as u64).sum());
    let props = hulls.clone(); let ways: Vec<(Vec3, Vec3, Probe)> = (0..2000).map(|k| (hulls[k].bounds.center() + within(&mut r, 3.0, 3.0, 3.0), within(&mut r, 4.0, 4.0, 4.0), probe(k as u64))).collect();
    time("hull sweep box", 2000, || (0..2000).filter(|&k| props[k].sweep(ways[k].0, ways[k].1, ways[k].2, 1e-3).is_some()).count() as u64);
    time("hull sweep mixed", 2000, || (0..2000).filter(|&k| { let c = mixed[k].bounds.center() - hulls[k].bounds.center(); mixed[k].sweep(ways[k].0 + c, ways[k].1, ways[k].2, 1e-3).is_some() }).count() as u64);
    let targets: Vec<Aabb> = (0..2000).map(|_| Aabb::from_center(within(&mut r, 3.0, 3.0, 3.0), v(1.0, 0.75, 0.5))).collect();
    let half = v(0.1, 0.1, 0.1);
    time("sweep", 2000, || (0..2000).filter(|&k| sweep(ways[k].1, ways[(k * 7) % 2000].1, half, &targets[k], half).is_some()).count() as u64);
    time("entry_face", 2000, || (0..2000).filter(|&k| entry_face(&targets[k], ways[k].1, ways[(k * 7) % 2000].1, half).is_some()).count() as u64);
    time("cylinder_overlaps", 2000, || (0..2000).filter(|&k| cylinder_overlaps(&targets[k], ways[k].1.x, ways[k].1.z, 0.5, 0.0, 1.0)).count() as u64);
    let mut past = History::default(); let mut t = 0u64;
    time("history keep + at", 1000, || { let mut n = 0; for m in &moves { t += 1; past.keep(t, *m, half, 32); n += past.at(t as f64 - 3.5, 4.0).is_some() as u64 } n });
}
