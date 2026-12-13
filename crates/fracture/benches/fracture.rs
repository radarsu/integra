//! What breaking costs: `cargo bench -p integra-fracture --bench fracture`.
//!
//! Each break as a client makes one: a box broken whole ([`Fracturer::hull`]) and round meshes
//! of 320, 1,280 and 5,120 triangles ([`Fracturer::mesh`]), each into 8 to 64 pieces gathered
//! round an impact, with the sites scattered too (`Sites::scatter`). One `Fracturer` is kept for
//! every break, as a worker keeps it. The numbers go in the crate's docs.

use std::hint::black_box;
use std::time::Instant;

use integra_fracture::shapes::{cuboid, icosphere};
use integra_fracture::{Attributes, Fracturer, Point, Region, Sites};

/// A vertex as a renderer's carries it: where, which way, a colour, an occlusion, a few params.
#[derive(Clone, Copy)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 3],
    occlusion: f32,
    params: [f32; 3],
}

impl Attributes for Vertex {
    fn position(&self) -> [f32; 3] {
        self.position
    }
    fn lerp(&self, to: &Self, t: f32) -> Self {
        let mix = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        Vertex {
            position: mix(self.position, to.position),
            normal: mix(self.normal, to.normal),
            color: mix(self.color, to.color),
            occlusion: self.occlusion + (to.occlusion - self.occlusion) * t,
            params: mix(self.params, to.params),
        }
    }
}

fn vertex(p: Point) -> Vertex {
    Vertex { position: p.position, normal: p.normal, color: [0.5; 3], occlusion: 1.0, params: [0.0; 3] }
}

/// Microseconds a call of `f`, over about a quarter of a second.
fn time(mut f: impl FnMut()) -> f64 {
    f();
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed().as_secs_f64() < 0.25 {
        f();
        n += 1;
    }
    start.elapsed().as_secs_f64() * 1e6 / n as f64
}

fn main() {
    let counts = [8, 16, 32, 64];
    let mut fracturer = Fracturer::new();

    let region = Region::of_box([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
    let row: Vec<String> = counts
        .iter()
        .map(|&n| {
            let mut seed = 0;
            format!(
                "{:.0}",
                time(|| {
                    seed += 1;
                    let sites = Sites::scatter(&region, n, seed, Some([0.0, 1.0, 0.0]));
                    black_box(fracturer.hull(&region, &sites, vertex));
                })
            )
        })
        .collect();
    println!("a box (hull), {} pieces: {} µs", counts.map(|n| n.to_string()).join(" / "), row.join(" / "));

    for splits in [2, 3, 4] {
        let (points, indices) = icosphere(0.6, splits);
        let mesh: Vec<Vertex> = points
            .iter()
            .map(|&p| Vertex { position: p, normal: p, color: [0.5; 3], occlusion: 1.0, params: [0.0; 3] })
            .collect();
        let hull_us = time(|| {
            black_box(Region::hull_of_mesh(&mesh));
        });
        let region = Region::hull_of_mesh(&mesh);
        let row: Vec<String> = counts
            .iter()
            .map(|&n| {
                let mut seed = 0;
                format!(
                    "{:.0}",
                    time(|| {
                        seed += 1;
                        let sites = Sites::scatter(&region, n, seed, Some([0.0, 0.6, 0.0]));
                        black_box(fracturer.mesh(&sites, &mesh, &indices, vertex));
                    })
                )
            })
            .collect();
        println!(
            "a round mesh of {} triangles, {} vertices (mesh), {} pieces: {} µs; its region {hull_us:.0} µs",
            indices.len() / 3,
            points.len(),
            counts.map(|n| n.to_string()).join(" / "),
            row.join(" / ")
        );
    }

    let (points, indices) = cuboid([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
    let mesh: Vec<Vertex> = points.iter().map(|&p| Vertex { position: p, normal: p, color: [0.5; 3], occlusion: 1.0, params: [0.0; 3] }).collect();
    let region = Region::hull_of_mesh(&mesh);
    let row: Vec<String> = counts
        .iter()
        .map(|&n| {
            let mut seed = 0;
            format!(
                "{:.0}",
                time(|| {
                    seed += 1;
                    let sites = Sites::scatter(&region, n, seed, None);
                    black_box(fracturer.mesh(&sites, &mesh, &indices, vertex));
                })
            )
        })
        .collect();
    println!("a crate of 12 triangles (mesh), {} pieces: {} µs", counts.map(|n| n.to_string()).join(" / "), row.join(" / "));
}
