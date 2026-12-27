//! What decides a frame's light on the CPU: the local lights and their clusters, the sun's cascades and what is kept
//! of them, the air, the weather, what is taken from the frame before. Hashes where it is the same to the bit;
//! `light_air.bin` where the platform's exponentials are in it.
use super::*;

pub mod frames;

use crate::atmosphere;
use crate::lights::{self, choose_heroes, gather};
use crate::shadow::{self, CameraShape, Receivers};
use crate::shadow_cache::{HeroTile, Tile, TileWork};

pub fn camera(r: &mut Lcg) -> Camera {
    let eye = [r.signed() * 20.0, 1.0 + r.unit() * 10.0, r.signed() * 20.0];
    let to = [r.signed(), r.signed() * 0.6, r.signed()];
    let fov_y = 0.6 + r.unit() * 0.8;
    Camera {
        eye, target: [eye[0] + to[0] * 9.0, eye[1] + to[1] * 9.0, eye[2] + to[2] * 9.0], fov_y, near: 0.1,
        far: 60.0 + r.unit() * 400.0, up: Camera::UP,
    }
}

fn point(r: &mut Lcg, eye: [f32; 3], spread: f32) -> PointLight {
    let position = [eye[0] + r.signed() * spread, eye[1] + r.signed() * 8.0, eye[2] + r.signed() * spread];
    let radius = 0.5 + r.unit() * 12.0;
    let color = [r.unit(), r.unit(), r.unit()];
    PointLight { position, radius, color, intensity: r.unit() * 4.0 }
}

pub fn points(r: &mut Lcg, eye: [f32; 3], spread: f32, count: usize) -> Vec<PointLight> {
    (0..count).map(|_| point(r, eye, spread)).collect()
}

pub fn lamps(r: &mut Lcg, eye: [f32; 3], spread: f32, count: usize) -> Vec<Lamp> {
    (0..count)
        .map(|_| {
            let light = point(r, eye, spread);
            let kind = r.next() >> 28;
            let cone = (kind & 3 == 0).then(|| {
                let direction = [r.signed(), r.signed(), r.signed()];
                let inner = r.unit() * 0.8;
                Cone { direction, inner, outer: inner + r.unit() * 0.6 }
            });
            let shape = if kind & 4 == 0 { LampShape::Bare } else { LampShape::Paper };
            let flicker = if kind & 8 == 0 { 0.0 } else { r.unit() };
            Lamp { light, cone, shape, flicker, seed: r.next(), shadow: kind & 1 == 0 }
        })
        .collect()
}

fn shape(c: &Camera, aspect: f32) -> CameraShape {
    let CameraAxes { forward, right, up } = c.axes();
    CameraShape { eye: c.eye, forward, right, up, tan_half_fov: (c.fov_y * 0.5).tan(), aspect, near: c.near }
}

fn local_lights() {
    let mut r = Lcg(401);
    let (mut lit, mut clusters, mut budget) = (H::new(), H::new(), H::new());
    let aspects = [16.0 / 9.0, 1.0, 0.6];
    let (mut gathered, mut binned) = (lights::Gathered::default(), lights::Binned::new());
    for k in 0..90 {
        let camera = camera(&mut r);
        let reach = 30.0 + r.unit() * 120.0;
        let (some, more) = ((r.next() >> 24) as usize, (r.next() >> 23) as usize);
        let spread = 6.0 + r.unit() * reach;
        let points = points(&mut r, camera.eye, spread, some);
        let lamps = lamps(&mut r, camera.eye, spread, if k % 9 == 8 { more * 4 } else { more });
        let grid = lights::ClusterCamera::new(&camera, aspects[k % 3], reach);
        let view = Mat4::look_at(camera.eye, camera.target, camera.axes().up);
        let projection = Mat4::perspective(camera.fov_y, aspects[k % 3], camera.near, camera.far);
        let frustum = Frustum::new(frustum_planes(&projection.mul(&view).0));
        let time = r.unit() * 100.0;
        gather(&points, &lamps, camera.eye, time, reach, |c, r| frustum.intersects_sphere(c, r), &mut gathered);
        binned.bin(&gathered.lights, &grid);
        budget.bytes(&(gathered.lights.len() as u32).to_le_bytes());
        lit.floats(bytemuck::cast_slice(&gathered.lights));
        lit.floats(&gathered.importance);
        gathered.shadow.iter().for_each(|&s| lit.bytes(&[s as u8]));
        clusters.bytes(bytemuck::cast_slice(&binned.words));
        let s = binned.stats;
        for v in [s.lights, s.listings, s.most, s.dropped, s.visits] {
            budget.bytes(&v.to_le_bytes());
        }
    }
    lit.done("gathered");
    clusters.done("clusters");
    budget.done("cluster stats");
}

/// Lamps walked past for a few seconds: who casts, and who is shown at `Fallback`.
fn lamps_from_frame_to_frame() {
    let mut r = Lcg(77);
    let mut eye = [0.0, 2.0, 0.0];
    let mut lamps = lamps(&mut r, eye, 26.0, 60);
    lamps.iter_mut().for_each(|l| l.shadow |= l.seed & 1 == 0);
    let (mut casting, mut shown) = (H::new(), H::new());
    let mut held = Vec::new();
    let mut steady = lights::Steady::default();
    let mut g = lights::Gathered::default();
    for k in 0..400 {
        let time = k as f32 / 30.0;
        eye[0] += 0.04;
        eye[2] += r.signed() * 0.05;
        gather(&[], &lamps, eye, time, 40.0, |_, _| true, &mut g);
        for light in steady.pick(&g, time, k == 200, if k < 300 { 64 } else { 5 }) {
            shown.floats(bytemuck::cast_slice(&[light]));
        }
        held = choose_heroes(&mut g, &held, 1 + k / 100, eye);
        for hero in &held {
            casting.floats(&[hero.at[0], hero.at[1], hero.at[2], hero.reach, hero.scale]);
            casting.floats(hero.view_proj.0.as_flattened());
        }
        casting.floats(&g.lights.iter().map(|l| l.extra[1]).collect::<Vec<_>>());
    }
    casting.done("heroes");
    shown.done("steady");
}

fn sun(r: &mut Lcg) -> [f32; 3] {
    [r.signed(), 0.05 + r.unit(), r.signed()]
}

fn put_cascades(h: &mut H, cascades: &[shadow::Cascade]) {
    for c in cascades {
        h.floats(c.view_proj.0.as_flattened());
        h.floats(&[c.split, c.texel]);
    }
}

fn cascades(put: &dyn Fn(&str, &[f32])) {
    let mut r = Lcg(5150);
    let mut fresh = H::new();
    let mut splits: Vec<f32> = Vec::new();
    let mut looked_up = H::new();
    for k in 0..300 {
        let camera = shape(&camera(&mut r), 1.0 + r.unit());
        let sun = sun(&mut r);
        let (distance, count) = (14.0 + r.unit() * 150.0, 1 + k % 4);
        let tile = 512 << (k % 3);
        let cascades = shadow::cascades(&camera, sun, distance, count, tile);
        put_cascades(&mut fresh, &cascades);
        splits.extend(cascades.iter().map(|c| c.split));
        let mut receivers = Receivers::new(&camera, &shadow::light_basis(sun), &cascades, tile);
        for _ in 0..k % 5 {
            let at = [r.signed() * 40.0, r.unit() * 6.0, r.signed() * 40.0];
            receivers.light(at, r.unit() * 3.0);
        }
        if k % 7 == 0 {
            receivers.everywhere_from(distance * 0.5);
        }
        for (c, cascade) in cascades.iter().enumerate() {
            looked_up.floats(receivers.planes(c).as_flattened());
            receivers.rect(c).iter().for_each(|v| looked_up.bytes(&v.to_le_bytes()));
            let at = [r.signed() * 40.0, r.unit() * 6.0, r.signed() * 40.0];
            if let Some(rect) = cascade.texels(at, r.unit() * 5.0, tile, crate::shadow_cache::MOVING_MARGIN) {
                rect.iter().for_each(|v| looked_up.bytes(&v.to_le_bytes()));
            }
        }
    }
    fresh.done("cascades");
    put("splits", &splits);
    looked_up.done("receivers");
    // A walk, looking about, the settings and the sun changed on the way.
    let mut r = Lcg(6);
    let mut held = shadow::Held::default();
    let mut h = H::new();
    let mut eye = [0.0f32, 2.0, 0.0];
    let mut look = 0.3f32;
    let mut light = [0.3, 0.8, 0.2];
    for k in 0..900 {
        eye[0] += 0.03;
        eye[2] += r.signed() * 0.04;
        look += r.signed() * 0.01;
        if k == 500 {
            light = [-0.3, 0.8, 0.25];
        }
        let target = [eye[0] + look, eye[1] - 0.2, eye[2] - 1.0];
        let camera = Camera { eye, target, fov_y: 0.96, near: 0.1, far: 400.0, up: Camera::UP };
        let count = if k < 700 { 4 } else { 3 };
        let made = shadow::held_cascades(&shape(&camera, 16.0 / 9.0), light, 150.0, count, 1024, &mut held);
        put_cascades(&mut h, &made);
    }
    h.done("held cascades");
}

fn tiles() {
    let mut r = Lcg(9);
    let (mut tile, mut hero) = (Tile::default(), HeroTile::default());
    let full = [0, 0, 64, 64];
    let mut h = H::new();
    let mut key = 1;
    for _ in 0..4000 {
        let kind = r.next() >> 24;
        if kind < 60 {
            key = (r.next() >> 30) as u64;
        }
        let moving = (kind & 1 == 0).then(|| {
            let (x, y) = (r.next() >> 27, r.next() >> 27);
            [x, y, x + 1 + (r.next() >> 27), y + 1 + (r.next() >> 27)]
        });
        if kind == 77 {
            tile.drawn_whole();
        }
        let code = match tile.decide(key, moving, full) {
            TileWork::Direct => [1; 5],
            TileWork::Refill => [2; 5],
            TileWork::Reuse(None) => [3; 5],
            TileWork::Reuse(Some(rect)) => [4, rect[0], rect[1], rect[2], rect[3]],
        };
        code.iter().for_each(|v| h.bytes(&v.to_le_bytes()));
        h.bytes(&[hero.decide(key, moving.is_some()) as u8]);
    }
    h.done("tiles");
}

fn outdoors(r: &mut Lcg, k: usize) -> Outdoors {
    let sun = Bearing { elevation: -20.0 + k as f32 * 4.0, azimuth: r.unit() * 360.0 };
    let moon = Bearing { elevation: r.signed() * 60.0, azimuth: r.unit() * 360.0 };
    let atmosphere = Atmosphere {
        rayleigh: 0.5 + r.unit(), turbidity: r.unit() * 4.0, aerosol: [0.8 + r.unit() * 0.3, 0.9, 0.5 + 0.5 * r.unit()],
        anisotropy: r.unit(), ozone: r.unit() * 2.0, ground: [r.unit() * 0.4, 0.2, 0.1],
    };
    let fair = Outdoors::fair(Daytime { sun, moon, moon_light: r.unit() });
    let atmosphere = if k % 3 == 0 { Atmosphere::CLEAR } else { atmosphere };
    let fog = Fog { haze: r.unit() * 0.004, ..fair.fog };
    let clouds = Clouds { coverage: r.unit(), ..fair.clouds };
    Outdoors { atmosphere, fog, clouds, ..fair }
}

fn air(out: &mut Vec<f32>) {
    let mut r = Lcg(1234);
    for k in 0..20 {
        let o = outdoors(&mut r, k);
        let l = Lighting::outdoors(&o);
        let m = atmosphere::model(&l.sky.air.unwrap(), l.fog.haze);
        for v in [l.sun.direction, l.sun.color, l.sky.zenith, l.sky.horizon, l.sky.ground] {
            out.extend(v);
        }
        out.extend([l.sun.intensity, l.sky.haze, l.lamps, l.grade.exposure, l.grade.night]);
        for _ in 0..12 {
            let d = integra_math::vec::normalize_or_zero([r.signed(), r.signed(), r.signed()]);
            out.extend(m.radiance(d));
            out.extend(lighting::sky_radiance(&l, d));
            // The gradient alone, as a studio's.
            let plain = Lighting { sky: Sky { air: None, ..l.sky }, ..l };
            out.extend(lighting::sky_radiance(&plain, d));
        }
        if k % 4 == 0 {
            out.extend(lighting::sky_harmonics(&l).as_flattened());
        }
        out.extend(lighting::white_balance(r.signed(), r.signed()));
        out.extend(lighting::night_dim(&l.grade));
    }
}

fn storm(r: &mut Lcg, k: u32) -> lighting::Storm {
    let v3 = |r: &mut Lcg, s: f32| [r.signed() * s, r.signed() * s, r.signed() * s];
    let mut s = lighting::Storm {
        centre: [r.signed() * 3000.0, r.signed() * 3000.0], base: r.unit() * 900.0, thickness: r.unit() * 900.0,
        reach: r.signed() * 300.0 + 200.0, hole: r.signed() * 300.0, edge: r.unit() * 90.0, relief: r.unit() - 0.2,
        size: r.unit() * 600.0, albedo: v3(r, 1.0), under: v3(r, 1.0), spin: r.signed(), rain: r.signed() * 1.5,
        above: v3(r, 1.0), heart: r.signed(), sink: r.signed(), heart_dark: r.signed() * 1.5,
        ..lighting::Storm::NONE
    };
    for g in &mut s.glows {
        let at = [r.signed() * 500.0, r.signed() * 500.0];
        *g = lighting::Glow { at, radius: r.signed() * 300.0, intensity: r.signed() };
    }
    if k % 11 == 0 {
        s.hole = s.reach;
    }
    s
}

/// What the weather draws, what is overhead of it, and a storm's deck as the shaders read it.
fn weather() {
    let mut r = Lcg(88);
    let (mut weathers, mut shelters, mut storms) = (H::new(), H::new(), H::new());
    for k in 0..200 {
        let (rain, snow, wetness) = (r.signed() * 1.5, r.signed() * 1.5, r.signed() * 2.0);
        let cover = if k % 9 == 0 { f32::INFINITY } else { r.unit() };
        let w = crate::Weather { rain, snow, wetness, cover, flash: r.unit() * 1.2 }.clamped();
        weathers.floats(&[w.rain, w.snow, w.wetness, w.cover, w.flash]);
        let (streaks, flakes) = w.counts();
        weathers.bytes(&streaks.to_le_bytes());
        weathers.bytes(&flakes.to_le_bytes());
        weathers.bytes(&[w.sheltered() as u8]);
        let eye = [r.signed() * 300.0, r.signed() * 300.0, r.signed() * 300.0];
        let shelter = crate::weather::Shelter::around(eye, 256 << (k % 4));
        shelters.floats(shelter.view_proj.0.as_flattened());
        shelters.floats(shelter.planes().as_flattened());
        storms.floats(crate::storm::uniform(&storm(&mut r, k)).as_flattened());
    }
    weathers.done("weathers");
    shelters.done("shelters");
    storms.done("storms");
}

/// What a frame may take from the frame before it: the resolve's history, the clouds marched; and where in its pixels
/// it samples the scene.
fn histories() {
    let mut r = Lcg(5150);
    let (mut cuts, mut jitters) = (H::new(), H::new());
    let turned = |a: f32, b: f32| integra_math::vec::normalize_or_zero([a, b, -1.0]);
    let camera = Mat4::IDENTITY;
    let mut temporal = crate::temporal::Seen {
        view_proj: camera, eye: [0.0; 3], forward: turned(0.0, 0.0), settings: Settings::default(),
        flash: 0.0, sky: 0.0,
    };
    let mut gains = H::new();
    let mut clouds = crate::clouds::Seen {
        view_proj: camera, eye: [0.0; 3], forward: turned(0.0, 0.0), clouds: [0.4, 1000.0, 0.001, 0.4],
        sun: [0.0, 1.0, 0.0], light: [1.0; 3],
    };
    for _ in 0..3000 {
        let eye = [r.signed() * 3.0, r.signed() * 3.0, r.signed() * 3.0];
        let forward = turned(r.signed(), r.signed());
        let kind = r.next() >> 28;
        let settings = Settings { bloom: kind != 3, render_scale: 0.5 + r.unit() * 0.5, ..Settings::default() };
        let flash = if kind == 2 { r.unit() } else { 0.0 };
        let sky = r.unit() * 0.4;
        let next = crate::temporal::Seen { view_proj: camera, eye, forward, settings, flash, sky };
        cuts.bytes(&[temporal.cut(&next) as u8]);
        gains.floats(&[temporal.oracle_relit(&next)]);
        temporal = next;
        let cover = [0.4 + r.unit() * 0.3, if kind == 1 { 1200.0 } else { 1000.0 }, 0.001, r.unit()];
        let sun = integra_math::vec::normalize_or_zero([r.signed() * 0.02, 1.0, 0.0]);
        let next = crate::clouds::Seen {
            view_proj: camera, eye, forward: turned(r.signed() * 0.3, 0.0), clouds: cover, sun,
            light: [r.unit(), r.unit(), r.unit()],
        };
        cuts.bytes(&[clouds.cut(&next) as u8]);
        gains.floats(&clouds.oracle_gain_to(&next));
        clouds = next;
        let output = (640 + (r.next() >> 21), 360 + (r.next() >> 21));
        let render = (output.0 / 2 + (r.next() >> 23), output.1 / 2 + (r.next() >> 23));
        let phases = crate::temporal::phases(render, output);
        jitters.bytes(&phases.to_le_bytes());
        jitters.floats(&crate::temporal::jitter(r.next() >> 20, phases));
    }
    cuts.done("cuts");
    gains.done("gains");
    jitters.done("jitters");
}

/// The Rust's times for `bench_light` (light/bench.blood).
pub fn bench() {
    use std::{hint::black_box, time::Instant};
    let mut r = Lcg(256);
    let camera = Camera {
        eye: [0.0, 8.0, 0.0], target: [0.3, 7.0, -1.0], fov_y: 0.96, near: 0.1, far: 400.0, up: Camera::UP,
    };
    let many = |r: &mut Lcg, count: usize| -> Vec<PointLight> {
        let mut out = Vec::new();
        for _ in 0..count {
            let p = [r.signed() * 40.0, r.signed() * 40.0, r.signed() * 40.0];
            let position = [camera.eye[0] + p[0], camera.eye[1] + p[1] * 0.2, camera.eye[2] + p[2]];
            let radius = 1.0 + r.unit() * 8.0;
            out.push(PointLight { position, radius, color: [1.0; 3], intensity: 0.1 + r.unit() });
        }
        out
    };
    let points = many(&mut r, 224);
    let lamps: Vec<Lamp> = many(&mut r, 32)
        .into_iter()
        .map(|light| Lamp { light, cone: None, shape: LampShape::Bare, flicker: 0.5, seed: r.next(), shadow: true })
        .collect();
    let grid = lights::ClusterCamera::new(&camera, 16.0 / 9.0, 120.0);
    let view = Mat4::look_at(camera.eye, camera.target, camera.axes().up);
    let projection = Mat4::perspective(camera.fov_y, 16.0 / 9.0, camera.near, camera.far);
    let frustum = Frustum::new(frustum_planes(&projection.mul(&view).0));
    let (mut gathered, mut binned) = (lights::Gathered::default(), lights::Binned::new());
    let mut best = u128::MAX;
    for _ in 0..4000 {
        let start = Instant::now();
        let seen = |c, r| frustum.intersects_sphere(c, r);
        gather(&points, &lamps, camera.eye, 1.0, 120.0, seen, &mut gathered);
        binned.bin(&gathered.lights, &grid);
        best = best.min(start.elapsed().as_nanos());
        black_box(&binned.words);
    }
    println!("256 lights gathered and binned: {:.2} ns ({} listings)", best as f64 / 256.0, binned.stats.listings);
    let models: Vec<([f32; 3], f32)> = (0..64)
        .map(|_| {
            let p = [r.signed() * 30.0, r.signed() * 30.0, r.signed() * 30.0];
            ([p[0], p[1].abs() * 0.1, p[2]], 0.5 + r.unit())
        })
        .collect();
    let (mut held, mut tiles, mut at, mut drawn) = (shadow::Held::default(), [Tile::default(); 4], 0.0f32, 0u64);
    let sun = integra_math::vec::normalize_or_zero([0.3, 0.8, 0.2]);
    let full = [0, 0, 1024, 1024];
    let mut best = u128::MAX;
    for _ in 0..20000 {
        let start = Instant::now();
        at += 0.003;
        let camera = Camera {
            eye: [at, 2.0, 0.0], target: [at + 0.3, 1.8, -1.0], fov_y: 0.96, near: 0.1, far: 400.0, up: Camera::UP,
        };
        let shape = shape(&camera, 16.0 / 9.0);
        let cascades = shadow::held_cascades(&shape, sun, 150.0, 4, 1024, &mut held);
        let mut receivers = Receivers::new(&shape, &shadow::light_basis(sun), &cascades, 1024);
        let mut moving = [None; 4];
        for &(p, radius) in &models {
            receivers.light(p, radius);
            for (m, c) in moving.iter_mut().zip(&cascades) {
                *m = crate::shadow_cache::union(*m, c.texels(p, radius, 1024, crate::shadow_cache::MOVING_MARGIN));
            }
        }
        for (i, c) in cascades.iter().enumerate() {
            let mut key = integra_math::hash::Fnv64::new();
            c.view_proj.0.as_flattened().iter().for_each(|&x| key.write_f32(x));
            for k in 0..64u64 {
                key.write_u64((1 + i as u64) * 64 + k);
            }
            drawn += matches!(tiles[i].decide(key.finish(), moving[i], full), TileWork::Reuse(_)) as u64;
            drawn += receivers.rect(i)[0] as u64;
        }
        best = best.min(start.elapsed().as_nanos());
    }
    println!("the shadow cache's frame, 64 models: {best} ns ({drawn})");
}

pub fn run(directory: &str) {
    local_lights();
    lamps_from_frame_to_frame();
    let put = |name: &str, out: &[f32]| {
        std::fs::write(format!("{directory}/light_{name}.bin"), bytemuck::cast_slice(out)).unwrap();
        println!("light_{name}.bin {} floats", out.len());
    };
    cascades(&put);
    tiles();
    weather();
    histories();
    let mut out = Vec::new();
    air(&mut out);
    put("air", &out);
}
