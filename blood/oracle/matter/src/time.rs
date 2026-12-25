//! What a dig, a query and a drawing cost, as `../../matter/bench_tests.blood` measures them.

use std::hint::black_box;
use std::time::Instant;

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::World;
use integra_math::random::Rng;
use integra_matter::water::{self, Bed};
use integra_matter::{BRICK, Budget, Lump, Matter, Op, Shape, mesh, pieces, settle, unsettle, voxel};
use integra_terrain::mesh::GroundLook;

use crate::{Case, V, level, valley, world};

/// The fastest round of a second's worth, in nanoseconds a thing, `things` of them a round.
fn fastest(what: &str, things: usize, mut round: impl FnMut(u64)) {
    let (started, mut best, mut n) = (Instant::now(), f64::INFINITY, 0);
    while started.elapsed().as_secs_f64() < 1.5 || n < 4 {
        let at = Instant::now();
        round(n);
        best = best.min(at.elapsed().as_secs_f64());
        n += 1;
    }
    println!("{what}: {:.0} ns ({n} rounds)", best * 1e9 / things as f64);
}

/// A blast on the ground, `radius` metres across at its widest.
fn blast(c: &Case, r: &mut Rng, radius: f32) -> Op {
    let (x, z) = (r.range(-20.0, 20.0), r.range(-20.0, 20.0));
    let center = Vec3::new(x, c.land.ground.height_at(x, z) + r.range(-0.5, 0.5), z);
    Op::Carve { shape: Shape::Sphere { center, radius }, strength: 1.0 }
}

/// The world queries are asked of: sixty blasts, three metres each.
fn dug(c: &Case) -> World {
    let mut w = world(&c.base);
    let mut r = Rng::seeded(1);
    for t in 0..60 {
        Matter::apply(&mut w, &c.base, &[blast(c, &mut r, 3.0)], t);
    }
    w
}

pub fn all() {
    let c = valley("stamped", 0.25, true, 0);
    for (what, radius) in [("blast of 1.5 m", 1.5), ("blast of 3 m", 3.0), ("blast of 6 m", 6.0)] {
        fastest(what, 64, |n| {
            let mut w = world(&c.base);
            let mut r = Rng::seeded(100 + n);
            for t in 0..64 {
                black_box(Matter::apply(&mut w, &c.base, &[blast(&c, &mut r, radius)], t));
            }
        });
    }
    let w = dug(&c);
    let matter = Matter::of(&w, c.base.clone());
    fastest("matter of a world", 1000, |_| {
        for _ in 0..1000 {
            black_box(Matter::of(black_box(&w), c.base.clone()));
        }
    });
    let mut r = Rng::seeded(2);
    let points: Vec<Vec3> = (0..4096)
        .map(|_| {
            let (x, z) = (r.range(-20.0, 20.0), r.range(-20.0, 20.0));
            Vec3::new(x, c.land.ground.height_at(x, z) + r.range(-1.0, 2.0), z)
        })
        .collect();
    fastest("floor_under", 4096, |_| points.iter().for_each(|p| drop(black_box(matter.floor_under(p.x, p.z, p.y)))));
    fastest("walls_with_land", 4096, |_| {
        for p in &points {
            let body = Aabb::from_center(Vec3::new(p.x, p.y + 0.9, p.z), Vec3::new(0.5, 0.9, 0.5));
            black_box(matter.walls_with_land(&body, p.y + 0.4, |_, _| p.y + 0.4));
        }
    });
    fastest("solid_at", 4096, |_| points.iter().for_each(|p| drop(black_box(matter.solid_at(*p)))));
    fastest("blocks_line", 2048, |_| {
        for p in points.as_chunks::<2>().0 {
            black_box(matter.blocks_line(p[0] + Vec3::new(0.0, 1.5, 0.0), p[1] + Vec3::new(0.0, 1.5, 0.0), 0.5));
        }
    });
    fastest("raycast", 2048, |_| {
        for p in points.as_chunks::<2>().0 {
            let from = p[0] + Vec3::new(0.0, 1.5, 0.0);
            black_box(matter.raycast(from, (p[1] - from).normalize_or_zero(), 20.0));
        }
    });
    let look = GroundLook::new(&c.land, None, 64);
    let columns: Vec<[i32; 2]> = mesh::slow_columns(&matter).into_iter().collect();
    let triangles: usize = columns.iter().map(|c| mesh::column(&matter, c[0], c[1], Some(&look)).indices.len() / 3).sum();
    println!("{} slow columns, {triangles} triangles", columns.len());
    fastest("mesh of a brick column", columns.len(), |_| {
        for c in &columns {
            black_box(mesh::column(&matter, c[0], c[1], Some(&look)));
        }
    });
    waters(&c, &matter);
    falls(&c);
    let block = Lump { min: [100, 20, 100], size: [20, 60, 20], voxels: vec![voxel(3, 15); 24_000], step: 1 };
    fastest("24,000 voxels in 32 pieces", 1, |n| {
        let labels = pieces::cells(&block, 0.25, 32, n);
        black_box(pieces::pieces(&block, &labels, &c.base, None, [0.0; 3], V));
    });
    let base = |c: &Case| drop(black_box(integra_matter::Base::new(c.base.config.clone(), &c.land)));
    fastest("base", 1, |_| base(&c));
    let l = level("walled-pass", 11, 0);
    fastest("base of the walled pass", 1, |_| base(&l));
}

/// Water in the dug valley: poured into the pits, and half of what the lowest of it holds standing level there.
fn waters(c: &Case, matter: &Matter) {
    let bed = |cell: [i32; 2]| {
        let (x, z) = water::middle(cell);
        let land = c.land.ground.height_at(x, z);
        if x.abs() > 30.0 || z.abs() > 30.0 { Bed::Drain(land - 1.0) } else { Bed::Ground(matter.top(x, z).unwrap_or(land)) }
    };
    let cells = || (-40..40).flat_map(|k| (-40..40).map(move |i| [i, k]));
    let low = cells().fold([0, 0], |a, b| if bed(b).height() < bed(a).height() { b } else { a });
    let poured = (0..64).map(|n| [n % 8 * 10 - 35, n / 8 * 10 - 35]);
    fastest("pour of 5 m3", 64, |_| poured.clone().for_each(|at| drop(black_box(water::pour(bed, at, 5.0)))));
    let (mut wet, top) = (0, bed(low).height() + 2.5);
    let volume = water::stand(bed, low, top).map_or(0.0, |p| p.held * 0.5);
    fastest("water settling level", 1, |_| wet = water::settle(bed, low, top, volume).map_or(0, |p| p.wet.count()));
    println!("{wet} cells wet");
}

/// Sixteen pillars cut through at their feet: what looking for what falls costs a pillar.
fn falls(c: &Case) {
    let s = c.base.voxel_size() * BRICK as f32;
    let at = |n: i32| {
        let (x, z) = (((n % 4) * 3 - 6) as f32 * s + 1.0, ((n / 4) * 3 - 6) as f32 * s + 1.0);
        (x, c.land.ground.height_at(x, z), z)
    };
    let mut w = world(&c.base);
    let stand: Vec<Op> = (0..16)
        .map(|n| {
            let (x, y, z) = at(n);
            Op::Fill { shape: Shape::Box { min: Vec3::new(x - 0.9, y - 1.0, z - 0.9), max: Vec3::new(x + 0.9, y + 7.0, z + 0.9) }, material: 3 }
        })
        .collect();
    Matter::apply(&mut w, &c.base, &stand, 1);
    let cut: Vec<Op> = (0..16)
        .map(|n| {
            let (x, y, z) = at(n);
            Op::Carve { shape: Shape::Box { min: Vec3::new(x - 1.5, y - 0.5, z - 1.5), max: Vec3::new(x + 1.5, y + 1.0, z + 1.5) }, strength: 50.0 }
        })
        .collect();
    let done = Matter::apply(&mut w, &c.base, &cut, 2);
    let mut fallen = 0;
    fastest("settling a cut pillar", 16, |_| {
        let mut w = w.clone();
        unsettle(&mut w, &done.changed);
        fallen = settle(&mut w, &c.base, Budget { per_tick: 1_000_000, island: 24_000 }, 3).islands.len();
    });
    println!("{fallen} fell");
}
