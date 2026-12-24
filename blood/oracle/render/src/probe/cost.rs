//! What the frame's thread pays to prepare the heaviest effects, the same frame as `effects/cost_tests.blood` prepares:
//! the best of many rounds, microseconds.
use super::*;
use crate::frustum_planes;
use crate::fill::{EFFECTS_FILL, Screen};
use crate::volume::VolumeDetail;
use crate::{Effects, Guides, Vfx, VfxEmitter};
use integra_math::vec::{cross, normalize_or_zero, sub};
use std::hint::black_box;
use std::time::Instant;

fn best(name: &str, rounds: usize, mut round: impl FnMut() -> f64) {
    let least = (0..rounds).map(|_| round()).fold(f64::MAX, f64::min);
    println!("{name}: {:.1} us", least * 1e6);
}

/// Twenty columns of smoke, a thousand particles a second each, living a second.
fn smoke() -> Vec<VfxEmitter> {
    (0..20u32)
        .map(|i| {
            let mut e: VfxEmitter = bytemuck::Zeroable::zeroed();
            e.origin = [-2.4 + 0.25 * i as f32, 0.1, -0.6 + 0.3 * (i % 3) as f32];
            (e.right, e.up, e.forward) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
            (e.scale, e.intensity, e.keep, e.drawn, e.size_random) = (1.0, 1.0, 1.0, u32::MAX, [1.0, 1.0]);
            (e.rate, e.newest, e.rates, e.age, e.life) = (1000.0, 2999, 1000, 3.0, [0.999, 1.0]);
            (e.flags, e.radius, e.speed, e.gravity, e.drag) =
                (VfxEmitter::DISC, 0.15, [0.2, 0.5], [0.0, 1.6, 0.0], 0.8);
            (e.turbulence, e.frame_span, e.color, e.color_end) = ([0.15, 0.8], 15.0, [0.55, 0.53, 0.5], [0.4; 3]);
            (e.lit, e.soft, e.fps, e.path, e.seed) = (1.0, -1.0, -1.0, VfxEmitter::NO_PATH, 77 + i);
            e
        })
        .collect()
}

pub fn run() {
    for (compute, name) in [(true, "effects, the smoke on the gpu"), (false, "effects, the smoke on the cpu")] {
        prepare(compute, name);
    }
    let field = overlays::Battlefield::new();
    let mut mesh = crate::guides::GuideMesh::new([-40.0, 14.0, 70.0]);
    let mut clock = 1.0;
    best("a battlefield's guides", 300, || {
        clock += 0.016;
        let start = Instant::now();
        mesh.vertices.clear();
        mesh.indices.clear();
        field.draw(&mut mesh, clock);
        start.elapsed().as_secs_f64()
    });
    overlays::skin_cost(|name, round| best(name, 300, round));
}

fn prepare(compute: bool, name: &str) {
    let mut r = Lcg(41);
    let (mut particles, mut soft, mut sprites, mut points, mut meshes) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut volumes, mut decals) = (vec![], vec![]);
    for _ in 0..40 {
        particles.extend(effects::particles(&mut r));
        soft.extend(effects::effect_particles(&mut r));
        sprites.extend(effects::sprites(&mut r));
        points.extend(effects::ribbon_points(&mut r));
        meshes.extend(effects::meshes(&mut r));
    }
    for _ in 0..4 {
        volumes.extend(effects::volumes(&mut r));
        decals.extend(effects::decals(&mut r, 50));
    }
    let patches = effects::patches(&mut r);
    let rows = effects::rows(&mut r);
    let (materials, emitters, ribbons) = (effects::materials(false), smoke(), effects::ribbons(&points));
    let vfx = Vfx {
        sprites: &sprites, ribbons: &ribbons, meshes: &meshes, materials: &materials, emitters: &emitters, rows: &rows,
        volumes: &volumes, decals: &decals, ..Vfx::NONE
    };
    let shown = Effects { particles: &soft, patches: &patches, ..Effects::NONE };
    let shots = effects::Shots { directory: "" };
    let (mut renderer, _) = shots.renderer(|s| {
        (s.vfx_compute, s.vfx_volumes, s.fill, s.particles) = (compute, VolumeDetail::Full, 24.0, 4096);
    });
    let r = &mut renderer;
    let camera = effects::camera();
    let forward = normalize_or_zero(sub(camera.target, camera.eye));
    let right = normalize_or_zero(cross(forward, camera.up));
    let aspect = effects::WIDTH as f32 / effects::HEIGHT as f32;
    let screen =
        Screen { eye: camera.eye, forward, right, up: cross(right, forward), tan_half: (camera.fov_y * 0.5).tan(), aspect };
    let view_proj = Mat4::perspective(camera.fov_y, aspect, camera.near, camera.far)
        .mul(&Mat4::look_at(camera.eye, camera.target, camera.up));
    let frustum = Frustum::new(frustum_planes(&view_proj.0));
    let sees = |c: [f32; 3], r: f32| frustum.intersects_sphere(c, r);
    let budget = r.settings.fill;
    let mut parts = [f64::MAX; 5];
    best(name, 200, || {
        let start = Instant::now();
        let mut lap = start;
        let mut part = |i: usize| {
            let now = Instant::now();
            parts[i] = parts[i].min((now - lap).as_secs_f64());
            lap = now;
        };
        let most = r.settings.particles as usize;
        let fill = r.particles.upload(&r.device, &r.queue, &particles, &screen, sees, most, budget);
        let left = (budget - fill.drawn).max(budget * EFFECTS_FILL);
        let fill = fill.and(r.effects.upload(&r.device, &r.queue, &shown, &screen, sees, left));
        part(0);
        let left = (budget - fill.drawn).max(budget * EFFECTS_FILL);
        black_box(r.vfx.prepare(
            &r.device, &r.queue, &vfx, &screen, sees, left, false,
            r.pipelines.vfx_compute.as_ref().filter(|_| compute), None, view_proj.0,
        ));
        part(1);
        let pixels = (effects::WIDTH / 2) as f32 * (effects::HEIGHT / 2) as f32;
        r.volumes.prepare(
            &r.device, &r.queue, r.layouts.volumes.as_deref(), &volumes, &screen, sees, VolumeDetail::Full, pixels,
        );
        part(2);
        r.soft_order.order(
            &[
                r.particles.depths(), r.effects.depths(), r.vfx.sprite_depths(), r.vfx.ribbon_depths(),
                r.vfx.mesh_depths(), r.vfx.emitted_depths(), r.volumes.depths(), r.vfx.simulated_depths().0,
                r.vfx.simulated_depths().1,
            ],
            crate::soft_order::MOST_RUNS,
        );
        part(3);
        r.guides.upload(&r.device, &r.queue, &Guides::NONE);
        r.decals.prepare_into(&r.queue, r.decal_buffer.as_mut().expect("high"), camera.eye, vfx.decals);
        part(4);
        let took = start.elapsed().as_secs_f64();
        r.queue.submit([]);
        r.finish().expect("finished");
        took
    });
    let us = parts.map(|p| (p * 1e7).round() / 10.0);
    println!("  soft {} | vfx {} | volumes {} | order {} | decals {}", us[0], us[1], us[2], us[3], us[4]);
    let mut h = H::new();
    for run in &r.soft_order.runs {
        h.bytes(bytemuck::cast_slice(&[run.kind as u32, run.start, run.count]));
    }
    for list in [
        r.particles.depths(), r.effects.depths(), r.vfx.sprite_depths(), r.vfx.ribbon_depths(), r.vfx.mesh_depths(),
        r.vfx.emitted_depths(), r.volumes.depths(),
    ] {
        h.floats(list);
    }
    h.done("  runs and depths");
}
