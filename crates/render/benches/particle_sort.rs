//! CPU particle preparation, including validation, frustum culling, ordering and packing.
//! Run `cargo bench -p integra-render --bench particle_sort`. Compares the production path to
//! its previous stable comparison sort, checks identical output, then interleaves warmed samples.
//! No GPU or driver is timed. `coincident` also protects the linear path for tied keys.

use std::hint::black_box;
use std::time::{Duration, Instant};

use integra_render::{Frustum, Particle, Sprite, back_to_front, frustum_planes};

#[derive(Default)]
struct Buffers {
    keys: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    out: Vec<Particle>,
}

// The previous production algorithm, including the same input validation and culling.
fn comparison(particles: &[Particle], visible: impl Fn([f32; 3], f32) -> bool, buffers: &mut Buffers) {
    buffers.keys.clear();
    for (i, p) in particles.iter().enumerate() {
        let [sx, sy, sz] = p.stretch;
        let reach = p.size + 0.5 * (sx * sx + sy * sy + sz * sz).sqrt();
        if !drawable(p) || !visible(p.center, reach * 1.5) {
            continue;
        }
        let [x, y, z] = p.center;
        buffers.keys.push((x * x + y * y + z * z, i as u32));
    }
    buffers.keys.sort_by(|a, b| b.0.total_cmp(&a.0));
    buffers.out.clear();
    buffers.out.extend(buffers.keys.iter().map(|&(_, i)| particles[i as usize]));
}

fn drawable(p: &Particle) -> bool {
    let numbers = [p.size, p.opacity, p.spin, p.seed, p.param];
    let vectors = [p.center, p.color, p.stretch, p.normal];
    p.size > 0.0 && numbers.iter().chain(vectors.iter().flatten()).all(|v| v.is_finite())
}

fn fixture(n: usize, coincident: bool) -> Vec<Particle> {
    let mut rng = 11u32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as f32 / u32::MAX as f32
    };
    (0..n)
        .map(|i| {
            let center = if coincident {
                [0.0, 0.0, -20.0]
            } else {
                // Eight bursts, with some particles outside the frustum.
                let burst = (i % 8) as f32;
                [(next() - 0.5) * 12.0 + (burst - 3.5) * 8.0, next() * 6.0, -5.0 - burst * 12.0 + (next() - 0.5) * 8.0]
            };
            Particle::new(center, 0.1 + next() * 2.0, [1.0, 0.5, 0.2], 0.7, Sprite::Puff).with_seed(i as f32)
        })
        .collect()
}

fn sample(mut run: impl FnMut()) -> f64 {
    let start = Instant::now();
    let mut runs = 0;
    loop {
        for _ in 0..16 {
            run();
        }
        runs += 16;
        if start.elapsed() >= Duration::from_millis(20) {
            break;
        }
    }
    start.elapsed().as_nanos() as f64 / runs as f64
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let f = 1.0 / (0.5f32).tan();
    let near = 0.1;
    let far = 1000.0;
    let range = 1.0 / (near - far);
    let planes = frustum_planes(&[
        [f / (16.0 / 9.0), 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far * range, -1.0],
        [0.0, 0.0, near * far * range, 0.0],
    ]);
    let frustum = Frustum::new(planes);
    let visible = |center, radius| frustum.intersects_sphere(center, radius);
    println!("distribution,count,visible,comparison_ns,radix_ns,speedup,comparison_mad_ns,radix_mad_ns");
    for coincident in [false, true] {
        for n in [32, 128, 512, 5000, 50_000] {
            let particles = fixture(n, coincident);
            let (mut old, mut new) = (Buffers::default(), Buffers::default());
            let mut run = |engine| {
                if engine == 0 {
                    comparison(black_box(&particles), visible, &mut old);
                    black_box(&old.out);
                } else {
                    back_to_front(
                        black_box(&particles),
                        [0.0; 3],
                        visible,
                        &mut new.keys,
                        &mut new.scratch,
                        &mut new.out,
                    );
                    black_box(&new.out);
                }
            };
            // Warm both engines before checking and timing; all buffers keep their capacity.
            sample(|| run(0));
            sample(|| run(1));
            let mut samples = [Vec::new(), Vec::new()];
            for i in 0..15 {
                for j in 0..2 {
                    let engine = (i + j) % 2;
                    samples[engine].push(sample(|| run(engine)));
                }
            }
            assert_eq!(old.out, new.out, "full particle output differs at n={n}");
            assert_eq!(old.keys, new.keys, "key order differs at n={n}");
            let medians = samples.each_mut().map(|s| median(s));
            let deviations = samples
                .each_mut()
                .into_iter()
                .zip(medians)
                .map(|(s, m)| {
                    for v in s.iter_mut() {
                        *v = (*v - m).abs();
                    }
                    median(s)
                })
                .collect::<Vec<_>>();
            println!(
                "{},{n},{},{:.0},{:.0},{:.3},{:.0},{:.0}",
                if coincident { "coincident" } else { "bursts" },
                new.out.len(),
                medians[0],
                medians[1],
                medians[0] / medians[1],
                deviations[0],
                deviations[1]
            );
        }
    }
}
