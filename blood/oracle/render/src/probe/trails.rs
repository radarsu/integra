//! Blades swung, stopped, turned back and put elsewhere, and arcs cut all at once: every sixth frame's cross sections as
//! numbers (`golden/trails.bin`, `effects/trails_tests.blood`).
use super::*;
use crate::trails::{TrailArc, TrailBlade, TrailSpec, Trails, oracle};
use integra_math::vec::{add, scale};

/// A blade a metre long, its hilt half a metre from the middle it is swung about, `turned` radians round.
fn blade(turned: f32) -> TrailBlade {
    let (sin, cos) = turned.sin_cos();
    let out = [cos, 0.3 * sin, (1.0f32 - 0.09).sqrt() * sin];
    let body = [0.0, 1.2, 0.0];
    TrailBlade { hilt: add(body, scale(out, 0.5)), tip: add(body, scale(out, 1.5)), carrier: body, cut: 1.0 }
}

pub fn run(directory: &str) {
    let camera = Camera {
        eye: [0.0, 2.2, 6.0], target: [0.0, 1.2, 0.0], fov_y: 0.9, near: 0.1, far: 100.0, up: Camera::UP,
    };
    let (mut trails, mut r, mut out) = (Trails::default(), Lcg(4107), Vec::<f32>::new());
    let (mut time, mut turned) = (0.0f32, 0.0f32);
    for i in 0..240 {
        time += if i % 67 == 66 { 0.15 } else { 0.004 + r.unit() * 0.03 };
        turned += r.signed() * 0.5 + if i / 40 % 2 == 0 { 0.35 } else { 0.0 };
        trails.begin(f64::from(time));
        for key in 0..3u64 {
            let k = key as f32;
            let away = [if i % 90 == 89 { 4.0 } else { 0.0 }, 0.02 * i as f32, 0.0];
            let spec = TrailSpec {
                life: 0.08 + 0.05 * k, speed: [2.0, 9.0], screen: 0.02 + 0.02 * k, ..TrailSpec::default()
            };
            let b = blade(turned + k * 2.0);
            let b = TrailBlade {
                hilt: add(b.hilt, away), tip: add(b.tip, away), carrier: add(b.carrier, away), cut: r.unit(),
            };
            trails.blade(key, &spec, b);
        }
        if i % 10 == 0 {
            let centre = [r.signed() * 2.0, r.signed() * 2.0, r.signed() * 2.0];
            let (head, sweep) = (r.signed() * 3.0, r.signed() * 4.0);
            let (edge, show, ends) = (0.5 + r.unit(), r.unit(), r.unit() * 0.4);
            let arc = TrailArc {
                centre, across: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], head, sweep, radii: [0.4, edge], ages: [0.1, 1.0],
                show, ends,
            };
            trails.arc(&TrailSpec { screen: 1.0, ..TrailSpec::default() }, &arc);
        }
        let frame = trails.build(&camera, 1.6);
        if i % 6 != 0 { continue }
        let (points, strips) = oracle::taken_apart(&frame);
        out.extend([strips.len() as f32, points.len() as f32]);
        for ([first, count], look, bounds) in &strips {
            out.extend([*first as f32, *count as f32]);
            out.extend(look.as_flattened());
            out.extend(bounds);
        }
        for p in points {
            let words: &[f32] = bytemuck::cast_slice(bytemuck::bytes_of(p));
            out.extend(&words[..12]);
        }
    }
    std::fs::write(format!("{directory}/trails.bin"), bytemuck::cast_slice::<f32, u8>(&out)).unwrap();
}
