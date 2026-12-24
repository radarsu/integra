//! Regressions for the map's ground read from its bake (`ground_cache.rs`).

use super::*;
use crate::{Land, LandSample};

const SIDE: u32 = 512;
/// The grid: samples across and deep, metres between them.
const SAMPLES: usize = 65;
const CELL: f32 = 2.0;

/// Rolling ground with a bank, its layers changing across it: rock, soil, turf, paving, packed earth.
fn sample(x: f32, z: f32) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    let height = |x: f32, z: f32| 1.2 * (x * 0.11).sin() * (z * 0.09).cos() + 3.0 * ((x - 14.0) * 0.4).tanh();
    let (dx, dz) = ((height(x + 0.5, z) - height(x - 0.5, z)), (height(x, z + 0.5) - height(x, z - 0.5)));
    let l = (dx * dx + 1.0 + dz * dz).sqrt();
    let normal = [-dx / l, 1.0 / l, -dz / l];
    let k = (x * 0.13).sin() * 0.5 + 0.5;
    let params = if z < -30.0 {
        [-k, 1.0 - k, 0.0]
    } else if z < 0.0 {
        [k, 0.0, 1.0 - k]
    } else {
        [0.0, -1.0 - k, 0.2]
    };
    ([x, height(x, z), z], normal, [0.30 + 0.1 * k, 0.28, 0.2], params)
}

fn grid() -> impl Iterator<Item = (f32, f32)> {
    let half = (SAMPLES - 1) as f32 * CELL * 0.5;
    (0..SAMPLES).flat_map(move |j| (0..SAMPLES).map(move |i| (i as f32 * CELL - half, j as f32 * CELL - half)))
}

/// A renderer holding that ground, its mesh and its samples.
fn land_renderer(cached: bool) -> Option<(Renderer, crate::MeshInstancesId)> {
    let settings =
        Settings { shadow_resolution: 256, ground_cache: cached, msaa: false, bloom: false, ..Settings::default() };
    let mut renderer = pollster::block_on(Renderer::headless(SIDE, SIDE, settings)).ok()?;
    if renderer.tier() < crate::Tier::High {
        return None;
    }
    renderer.capture_errors();
    let vertices: Vec<MeshVertex> = grid()
        .map(|(x, z)| {
            let (position, normal, color, params) = sample(x, z);
            MeshVertex { params, ..MeshVertex::new(position, normal, color) }
        })
        .collect();
    let row = SAMPLES as u32;
    let indices: Vec<u32> = (0..row - 1)
        .flat_map(|j| (0..row - 1).map(move |i| j * row + i))
        .flat_map(|a| [a, a + row + 1, a + 1, a, a + row, a + row + 1])
        .collect();
    let mesh = renderer.upload_mesh(&vertices, &indices, Shading::Ground);
    let set = renderer
        .upload_mesh_instances(mesh, &[MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }.of_land()]);
    let half = (SAMPLES - 1) as f32 * CELL * 0.5;
    let land = renderer.upload_land(Land {
        origin: [-half, -half],
        cell: CELL,
        across: row,
        deep: row,
        samples: grid()
            .map(|(x, z)| {
                let (position, normal, color, params) = sample(x, z);
                LandSample::new(position[1], normal, color, params)
            })
            .collect(),
    });
    renderer.draw_land(land);
    Some((renderer, set))
}

fn looking(from: [f32; 3], to: [f32; 3]) -> Camera {
    Camera { eye: from, target: to, fov_y: 0.9, near: 0.1, far: 300.0, up: Camera::UP }
}

/// The ground read from its bake is the ground worked out: the same colours and as crisp, from
/// standing height and from above, once its windows have filled, after a walk and after a cut; and
/// close to the eye, where it is worked out still, the very same pixels.
#[test]
fn ground_read_from_its_bake_is_the_ground_worked_out() {
    let (Some((mut cached, set)), Some((mut plain, plain_set))) = (land_renderer(true), land_renderer(false)) else {
        return;
    };
    let mut picture = |name: &'static str, camera: Camera, frames: u32| {
        let draw = |renderer: &mut Renderer, set, frames| {
            let meshes = [MeshBatch::Retained(set)];
            for _ in 0..frames {
                renderer.draw(&Frame { camera, meshes: &meshes, ..frame(&[]) }).expect("draws");
            }
            assert!(renderer.take_errors().is_empty(), "{name}");
            renderer.read_image().expect("reads")
        };
        let (a, b) = (draw(&mut cached, set, frames), draw(&mut plain, plain_set, frames));
        let (apart, crisp) = (mean_difference(&a, &b), fine_detail(&a, SIDE as usize) / fine_detail(&b, SIDE as usize));
        eprintln!("{name}: {apart:.3} apart (of 255), {crisp:.3} of its detail");
        (name, a, b, apart, crisp)
    };
    let mut pictures = vec![
        picture("standing", looking([0.0, 4.0, 20.0], [0.0, 0.0, 0.0]), 24),
        picture("above", looking([-10.0, 30.0, -10.0], [-10.0, 0.0, -14.0]), 24),
    ];
    for step in 1..=20 {
        let z = 20.0 - step as f32;
        pictures.push(picture("walking", looking([0.0, 4.0, z], [0.0, 0.0, z - 20.0]), 1));
    }
    pictures.push(picture("a cut", looking([40.0, 6.0, -40.0], [10.0, 0.0, -45.0]), 1));
    pictures.push(picture("after it", looking([40.0, 6.0, -40.0], [10.0, 0.0, -45.0]), 24));
    for (name, a, b, ..) in &pictures {
        write_images("GROUND_IMAGES", &[(&format!("{name}-baked"), a), (&format!("{name}-plain"), b)], SIDE, SIDE);
    }
    for (name, _, _, apart, crisp) in &pictures {
        assert!(*apart < 2.0, "{name}: {apart} apart");
        assert!((0.8..1.25).contains(crisp), "{name}: {crisp} of its detail");
    }
    let stood = sample(0.0, 10.0).0[1];
    let feet = looking([0.0, stood + 1.7, 10.0], [0.0, stood, 9.0]);
    assert_eq!(picture("your feet", feet, 24).3, 0.0, "worked out as ever close by");
}

/// The ground's bake takes some frames, and a scene that stands still is not kept (`Renderer::keeps`)
/// before it is done: no frame bakes nothing of what it counts as baked.
#[test]
fn a_scene_is_kept_once_its_ground_is_baked() {
    let Some((mut renderer, set)) = land_renderer(true) else { return };
    let meshes = [MeshBatch::Retained(set)];
    let still = Frame { camera: looking([0.0, 4.0, 20.0], [0.0, 0.0, 0.0]), meshes: &meshes, ..frame(&[]) };
    let (mut baking, mut kept) = (0, 0);
    for _ in 0..24 {
        let plan = renderer.prepare(&still, [0.0; 2], false, 1.0, true, false);
        let settled = renderer.ground_cache.as_ref().unwrap().settled();
        assert!(settled || !plan.kept, "kept with ground to bake");
        (baking, kept) = (baking + !settled as u32, kept + plan.kept as u32);
        renderer.meshes.submitted();
    }
    assert!(baking > 1 && kept > 0, "{baking} frames baked, {kept} kept");
}
