//! Blades, from inside `blades`: how they are packed and how many of a field are drawn.
//! `render/meshes/mesh_golden_tests.blood` does the same with the same numbers.
use super::*;
use crate::probe::{H, Lcg};

pub(crate) fn field(r: &mut Lcg, count: usize, at: [f32; 2], spread: f32) -> Vec<Blade> {
    (0..count)
        .map(|_| {
            let position = [at[0] + r.signed() * spread, r.signed() * 0.3, at[1] + r.signed() * spread];
            let (facing, height, width, bend) = (r.signed() * 9.0, 0.2 + r.unit(), 0.01 + r.unit() * 0.03, r.unit());
            let base = [r.unit() * 0.2, r.unit() * 0.3, r.unit() * 0.1];
            let tip = [r.unit() * 0.5, r.unit() * 0.7, r.unit() * 0.3];
            Blade { position, facing, height, width, bend, base, tip, occlusion: r.unit() }
        })
        .collect()
}

/// A camera at `eye` looking along -z: world to clip, reversed depth.
pub(crate) fn seen_from(eye: [f32; 3]) -> Mat4 {
    Mat4([
        [0.9, 0.0, 0.0, 0.0], [0.0, 1.6, 0.0, 0.0], [0.0, 0.0, 0.0005, -1.0],
        [-0.9 * eye[0], -1.6 * eye[1], 0.1 - 0.0005 * eye[2], eye[2]],
    ])
}

pub(crate) fn golden(renderer: &mut crate::Renderer) {
    let mut h = H::new();
    let mut r = Lcg(51);
    for count in [0, 1, 7, 3000] {
        thinning_order(count).iter().for_each(|&i| h.words(&[i as u32]));
        h.bytes(bytemuck::cast_slice(&pack(&field(&mut r, count, [0.0, 0.0], 20.0))));
    }
    h.done("blades packed");
    let mut h = H::new();
    let fields: Vec<BladesId> = (0..40)
        .map(|k| {
            let at = [(k % 8) as f32 * 12.0 - 40.0, (k / 8) as f32 * -14.0];
            renderer.upload_blades(&field(&mut r, 50 + k * 7, at, 5.0))
        })
        .collect();
    let queue = renderer.queue.clone();
    for k in 0..12 {
        let eye = [k as f32 * 2.0 - 8.0, 1.5, 12.0 - k as f32 * 3.0];
        let m = seen_from(eye);
        renderer.blades.prepare(&queue, &Blades { fields: &fields, fade: [6.0 + k as f32, 50.0] }, eye, &m);
        h.floats(crate::frustum_planes(&m.0).as_flattened());
        for (field, vertices, count) in &renderer.blades.draws {
            h.words(&[*field as u32, vertices.start, vertices.end, *count]);
        }
        h.words(&[renderer.blades.drawn]);
    }
    h.done("blades drawn");
}
