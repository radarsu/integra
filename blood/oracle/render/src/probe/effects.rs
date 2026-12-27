//! Every pass of the effects and overlays through the whole renderer: small pictures of a stage (a ground and a block on
//! it) with each kind over it, and what the frame decided on the CPU for it. `<dir>/effects_<name>.bin` is a count of
//! sections, then each its size and its bytes: the views, the scene's block, the picture's, the decals' block, the soft
//! sprites' runs (kind, start, count), every kind's depths (a count before each), what the fill budget did, and the
//! picture (RGBA8).
use super::*;
use crate::{VfxEmitter, VfxLayer, VfxLayers, VfxSimFrame, VfxSimLayer, VfxSimLook, VfxSimParticle};

pub const WIDTH: u32 = 80;
pub const HEIGHT: u32 = 60;

fn settings() -> Settings {
    Settings {
        shadows: false, contact_shadows: false, ambient_occlusion: false, occlusion_culling: false, probes: false,
        bloom: false, image_samples: 1, volumetrics: Volumetrics::Off, auto_exposure: false, lights: 0,
        hero_shadows: 0, reflections: Reflections::Off, clouds: CloudDetail::Off, weather: 0.0, strands: 0.0,
        distortion: false, vfx_volumes: VolumeDetail::Off, bounce: ScreenDetail::Off,
        surface_reflections: ScreenDetail::Off, environment: false, gpu_timing: false, ..Settings::default()
    }
}

fn v3(r: &mut Lcg, x: f32, y: f32, z: f32) -> [f32; 3] {
    let (a, b, c) = (r.signed() * x, r.signed() * y, r.signed() * z);
    [a, b, c]
}

/// Somewhere over the stage.
fn place(r: &mut Lcg) -> [f32; 3] {
    let p = v3(r, 2.4, 1.0, 1.8);
    [p[0], p[1] + 1.2, p[2]]
}

fn color(r: &mut Lcg) -> [f32; 3] {
    let (a, b, c) = (r.unit(), r.unit(), r.unit());
    [a, b, c]
}

/// The ground 12 m across and a block on it, one mesh.
pub fn stage() -> (Vec<MeshVertex>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut face = |a: [f32; 3], u: [f32; 3], v: [f32; 3], n: [f32; 3], color: [f32; 3]| {
        let at = vertices.len() as u32;
        for (s, t) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let p = std::array::from_fn(|k| a[k] + u[k] * s + v[k] * t);
            vertices.push(MeshVertex::new(p, n, color));
        }
        indices.extend([at, at + 1, at + 2, at, at + 2, at + 3]);
    };
    face([-6.0, 0.0, 6.0], [12.0, 0.0, 0.0], [0.0, 0.0, -12.0], [0.0, 1.0, 0.0], [0.35, 0.32, 0.28]);
    let c = [0.5, 0.25, 0.2];
    face([0.8, 0.0, 0.4], [0.8, 0.0, 0.0], [0.0, 1.6, 0.0], [0.0, 0.0, 1.0], c);
    face([1.6, 0.0, 0.4], [0.0, 0.0, -0.8], [0.0, 1.6, 0.0], [1.0, 0.0, 0.0], c);
    face([0.8, 0.0, -0.4], [0.0, 0.0, 0.8], [0.0, 1.6, 0.0], [-1.0, 0.0, 0.0], c);
    face([0.8, 1.6, 0.4], [0.8, 0.0, 0.0], [0.0, 0.0, -0.8], [0.0, 1.0, 0.0], c);
    (vertices, indices)
}

pub fn camera() -> Camera {
    Camera { eye: [0.6, 2.4, 6.2], target: [0.0, 0.9, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP }
}

/// Four layers of 32 texels, two books and three ramps.
pub fn library() -> (Vec<Vec<u8>>, Vec<VfxBook>, Vec<[[f32; 4]; VFX_RAMP_WIDTH]>) {
    let layers = (0..4u32)
        .map(|k| {
            (0..32 * 32u32)
                .flat_map(|i| {
                    let (x, y) = (i % 32, i / 32);
                    let (dx, dy) = ((x % 8) as i32 - 4, (y % 8) as i32 - 4);
                    let blob = 255 - (12 * (dx * dx + dy * dy)).min(255);
                    [(x * 7 + y * 3 + k * 40) as u8, (x * 3 + y * 5 + k * 80) as u8, (x * y + k * 20) as u8, blob as u8]
                })
                .collect()
        })
        .collect();
    let books = vec![
        VfxBook { layer: 0, cols: 4, rows: 4, frames: 16, motion_scale: 0.05, pivot: [0.5, 0.6], looped: true, liquid: false, one_way: false },
        VfxBook { layer: 2, cols: 2, rows: 2, frames: 4, motion_scale: 0.02, pivot: [0.5, 0.5], looped: false, liquid: true, one_way: false },
    ];
    let ramps = (0..3)
        .map(|j| {
            std::array::from_fn(|i| {
                let t = i as f32 / 63.0;
                let j = j as f32;
                [t * (1.0 + j), t * t * 1.2, (1.0 - t) * 0.5 * j, 0.0]
            })
        })
        .collect();
    (layers, books, ramps)
}

fn upload_library(r: &mut Renderer) {
    let (layers, books, ramps) = library();
    let slices: Vec<&[u8]> = layers.iter().map(|l| &l[..]).collect();
    r.upload_vfx(&VfxLibrary { size: 32, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
}

pub fn particles(r: &mut Lcg) -> Vec<Particle> {
    let kinds = [Sprite::Glow, Sprite::Puff, Sprite::Spark, Sprite::Ring, Sprite::Drop, Sprite::Ripple];
    (0..70)
        .map(|i| {
            let kind = kinds[i % 6];
            let mut p = Particle::new(place(r), 0.12 + r.unit() * 0.5, color(r), r.unit(), kind);
            if i % 4 == 1 {
                p.stretch = v3(r, 0.6, 0.6, 0.6);
            }
            if i % 6 == 5 || i % 9 == 3 {
                p.normal = [0.0, 1.0, 0.0];
            }
            p.spin = r.unit() * 6.0;
            p.seed = r.unit();
            p
        })
        .collect()
}

pub fn effect_particles(r: &mut Lcg) -> Vec<EffectParticle> {
    let kinds = [
        EffectSprite::Flame, EffectSprite::Smoke, EffectSprite::Ember, EffectSprite::Glow, EffectSprite::Arc,
        EffectSprite::Drop, EffectSprite::Bubble, EffectSprite::Shard, EffectSprite::Ring, EffectSprite::Bolt,
        EffectSprite::Blaze,
    ];
    (0..66)
        .map(|i| {
            let mut p = EffectParticle::new(kinds[i % 11], place(r), 0.08 + r.unit() * 0.4, color(r));
            p = p.with_alpha(r.unit()).with_axis(v3(r, 0.7, 0.9, 0.7)).with_spin(r.unit() * 6.0);
            p = p.with_emissive(r.unit() * 2.0).with_seed(r.unit()).with_age(r.unit());
            if i % 7 == 3 { p.flat() } else { p }
        })
        .collect()
}

pub fn patches(r: &mut Lcg) -> Vec<Patch> {
    (0..14u32)
        .map(|i| {
            let center = [(i % 5) as f32 * 1.1 - 2.4, 0.02, (i / 5) as f32 * 1.2 - 0.8];
            let corners = std::array::from_fn(|_| r.signed() * 0.05);
            let amounts = std::array::from_fn(|_| r.unit() * 1.2 - 0.2);
            let (c, amount) = (color(r), 0.4 + 0.6 * r.unit());
            let flags = (if i % 5 == 2 { Cover::ELECTRIC } else { 0 }) | (if i % 7 == 6 { Cover::OVERLAY } else { 0 });
            Patch {
                center, cell: 1.0, corners, color: c, amount, kind: (i % 7) | flags,
                neighbours: Patch::neighbourhood(amounts), emissive: r.unit(),
            }
        })
        .collect()
}

pub fn sprites(r: &mut Lcg) -> Vec<VfxSprite> {
    (0..48)
        .map(|i| {
            let mut s = VfxSprite::new((i % 2) as u32, place(r), 0.2 + r.unit() * 0.7)
                .with_tint(color(r))
                .with_alpha(r.unit())
                .with_spin(r.unit() * 6.0)
                .with_frame(r.unit() * 20.0)
                .with_glow((i % 3) as u32, r.unit() * 2.0)
                .with_erosion(r.unit() * 0.6)
                .with_seed(r.unit())
                .with_lit(r.unit());
            if i % 5 == 1 {
                s = s.with_axis(v3(r, 0.5, 0.5, 0.5));
            }
            if i % 7 == 4 {
                s = s.lying([0.0, 1.0, 0.0]);
            }
            s
        })
        .collect()
}

pub fn materials(distorts: bool) -> Vec<VfxMaterial> {
    let all = vec![
        VfxMaterial::new(0, 0, 0, 1.5).scrolling(0.3, 0.1).tiled(2.0, 1.0).with_opacity(0.4),
        VfxMaterial::new(1, 1, 1, 0.8).with_second(2, 2, 0.2, -0.3, 0.2, 0.4).with_shape(0.3, 0.7, 1.5).with_erosion(0.2),
        VfxMaterial::new(2, 3, 2, 0.5).lit(0.8, 0.3).with_opacity(1.0).one_sided(),
        VfxMaterial::new(3, 3, 1, 1.0).with_shape(0.6, 0.0, -1.0),
    ];
    if distorts { all.into_iter().map(|m| m.distorting(0.4)).collect() } else { all }
}

pub fn ribbon_points(r: &mut Lcg) -> Vec<Vec<RibbonPoint>> {
    (0..5)
        .map(|_| {
            let (at, way) = (place(r), v3(r, 0.25, 0.2, 0.25));
            (0..9)
                .map(|i| {
                    let t = i as f32;
                    let position = [at[0] + way[0] * t, at[1] + way[1] * t * (1.0 - t * 0.1), at[2] + way[2] * t];
                    let c = color(r);
                    RibbonPoint { position, width: 0.1 + 0.3 * r.unit(), color: [c[0], c[1], c[2], 1.0 - t * 0.1], u: t * 0.25 }
                })
                .collect()
        })
        .collect()
}

pub fn ribbons(points: &[Vec<RibbonPoint>]) -> Vec<VfxRibbon<'_>> {
    points
        .iter()
        .enumerate()
        .map(|(i, points)| VfxRibbon {
            points, material: (i % 4) as u32, normal: if i == 2 { [0.0, 1.0, 0.0] } else { [0.0; 3] },
        })
        .collect()
}

pub fn meshes(r: &mut Lcg) -> Vec<VfxMesh> {
    let shapes = [
        VfxShape::Sphere, VfxShape::Tube, VfxShape::Band, VfxShape::Dome, VfxShape::Spiral, VfxShape::Disc,
        VfxShape::Crescent,
    ];
    let params = [
        [1.0, 0.0, 0.0, 0.0], [0.4, 0.3, 0.0, 0.0], [0.8, 0.6, 0.5, 0.0], [1.0, 0.0, 0.0, 0.0], [2.0, 0.5, 0.2, 0.0],
        [1.0, 0.0, 0.0, 0.0], [0.6, 0.5, 1.0, 0.0],
    ];
    (0..14)
        .map(|i| {
            let at = place(r);
            let s = 0.3 + 0.5 * r.unit();
            let transform = [[s, 0.1, 0.0, 0.0], [0.0, s * 1.2, 0.1, 0.0], [0.05, 0.0, s, 0.0], [at[0], at[1], at[2], 1.0]];
            let c = color(r);
            VfxMesh::new(shapes[i % 7], transform, (i % 4) as u32)
                .with_params(params[i % 7])
                .with_color([c[0], c[1], c[2], 0.3 + 0.7 * r.unit()])
                .with_reveal(0.0, 0.4 + 0.6 * r.unit())
                .with_time(r.unit() * 3.0)
        })
        .collect()
}

/// Six curves and two paths, which begin at nothing and end there.
pub fn rows(r: &mut Lcg) -> Vec<crate::VfxRow> {
    (0..8)
        .map(|k| {
            let (a, b) = (r.unit(), r.unit());
            std::array::from_fn(|i| {
                let t = i as f32 / 31.0;
                if k < 6 {
                    [0.2 + a * t, (1.0 - t) * b * 1.5, 2.0 * b * t, t * a]
                } else {
                    [a * t, 0.5 + b * t, -0.8 * t, if t < 0.8 { 1.0 } else { 0.0 }]
                }
            })
        })
        .collect()
}

pub fn emitters(r: &mut Lcg) -> Vec<VfxEmitter> {
    (0..8u32)
        .map(|i| {
            let pick = |k: u32, v: f32| if i == k { v } else { 0.0 };
            let mut e: VfxEmitter = bytemuck::Zeroable::zeroed();
            e.origin = place(r);
            (e.right, e.up, e.forward) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
            e.age = 0.5 + r.unit() * 2.0;
            (e.velocity, e.still, e.inherit) = (v3(r, 0.5, 0.5, 0.5), 0.1, 0.3);
            (e.scale, e.intensity, e.keep) = (1.0, 1.0, if i % 3 == 0 { 0.6 } else { 1.0 });
            e.rate = 20.0 + 60.0 * r.unit();
            e.newest = (e.age * e.rate) as u32;
            (e.rates, e.bursts, e.drawn, e.seed) = (e.newest.min(11) + 1, i % 3 * 3, u32::MAX, r.next());
            e.flags = i % 6 | (i % 3) << 3 | (i * 5 & 7) << 5;
            (e.life, e.speed) = ([0.8, 1.6], [0.3, 1.8]);
            (e.radius, e.angle, e.length, e.spread) = (0.4, 0.5, 1.0, 0.4);
            (e.direction, e.gravity) = ([0.6, 0.8, 0.0], [0.0, -2.0, 0.0]);
            (e.drag, e.attract, e.orbit) = ((i % 2) as f32 * 1.2, pick(4, 0.5), pick(5, 2.0));
            e.turbulence = [pick(1, 0.3), pick(1, 1.5)];
            (e.size_random, e.spin, e.spin_rate) = ([0.4, 0.9], [0.0, 6.0], [-1.0, 1.0]);
            (e.stretch, e.lit, e.soft) = (pick(2, 0.08), 0.7, -1.0);
            (e.color, e.color_end, e.ramp) = (color(r), color(r), (i % 3) as f32);
            (e.fps, e.frame_span, e.book) = (if i % 2 == 0 { 12.0 } else { -1.0 }, 16.0, i % 2);
            (e.curves, e.path, e.path_span) = (i % 6, if i == 6 { 6 } else { u32::MAX }, 2.0);
            (e.curl, e.curl_evolve) = ([pick(7, 1.0), pick(7, 0.8)], 0.4);
            e
        })
        .collect()
}

pub fn volumes(r: &mut Lcg) -> Vec<VfxVolume> {
    let shapes = [VfxVolumeShape::Ball, VfxVolumeShape::Column, VfxVolumeShape::Ring];
    (0..5)
        .map(|i| {
            let at = place(r);
            let (x, y, z) = (0.5 + 0.7 * r.unit(), 0.5 + 0.7 * r.unit(), 0.5 + 0.7 * r.unit());
            let transform = [[x, 0.1, 0.0, 0.0], [0.0, y, 0.15, 0.0], [0.1, 0.0, z, 0.0], [at[0], at[1], at[2], 1.0]];
            let mut v = VfxVolume::new(shapes[i % 3], transform, 0.8 + 3.0 * r.unit()).with_albedo(color(r));
            v = v.with_rank((i % 2) as u32).with_opacity(0.5 + 0.5 * r.unit()).with_time(r.unit() * 4.0);
            if i % 2 == 0 {
                v = v.with_fire((i % 3) as u32, 1.0 + 2.0 * r.unit(), r.unit());
            }
            let (scale, billow, erosion, warp) = (1.5 + r.unit() * 2.0, r.unit(), r.unit() * 0.4, r.unit());
            v = v.with_noise(scale, billow, erosion, warp).with_flow([0.1, 0.5, -0.1], r.signed());
            let (edge, hollow, param) = (0.3 + 0.6 * r.unit(), 0.4 * r.unit(), 0.4 + 0.5 * r.unit());
            v = v.with_shape(edge, hollow, param);
            let (cool, thin, ragged, core) = (r.unit(), r.unit(), r.unit(), 0.3 * r.unit());
            v.with_form(cool, thin, ragged, core)
        })
        .collect()
}

pub fn decals(r: &mut Lcg, count: usize) -> Vec<Decal> {
    let kinds = [
        DecalKind::Stain, DecalKind::Crack, DecalKind::Poster, DecalKind::Ofuda, DecalKind::Sign, DecalKind::Crest,
        DecalKind::Wear, DecalKind::Dirt, DecalKind::Soot, DecalKind::Shore, DecalKind::Slot, DecalKind::Cloven,
        DecalKind::Paw, DecalKind::Bound, DecalKind::Scorch, DecalKind::Fissures, DecalKind::Frost, DecalKind::Wet,
    ];
    (0..count)
        .map(|i| {
            let wall = i % 4 == 3;
            let p = v3(r, 2.6, 0.7, 2.2);
            let (center, normal) = if wall { ([1.2, 0.8 + p[1], 0.4], [0.0, 0.0, 1.0]) } else { ([p[0], 0.0, p[2]], [0.0, 1.0, 0.0]) };
            let (w, h) = (0.4 + r.unit(), 0.4 + r.unit());
            let mut d = Decal::on(kinds[i % 18], center, normal, w, h);
            d = d.with_color(color(r)).with_opacity(0.4 + 0.6 * r.unit()).with_seed(r.next());
            if i % 5 == 4 { d.with_glow(color(r)) } else { d }
        })
        .collect()
}

/// Two layers thrown up over the stage, one drawn as sparks and one as flipbooks, stepped as `frame` says.
pub fn simulated() -> (Vec<VfxSimLayer>, Vec<VfxSimLook>, Vec<crate::VfxRow>, Vec<(u32, VfxSimParticle)>) {
    let mut sparks = VfxSimLayer::new([0.0, -6.0, 0.0], 0.6, 1.0);
    sparks.hit = VfxSimLayer::BOUNCE;
    (sparks.bounce, sparks.friction, sparks.rest) = (0.4, 0.3, 0.2);
    sparks.with_flow(VfxSimLayer::curl(0.8, 0.6, 0.3));
    (sparks.first, sparks.capacity) = (0, 64);
    let mut puffs = VfxSimLayer::new([0.0, 0.6, 0.0], 1.2, 1.0);
    puffs.with_flow(VfxSimLayer::gust([0.3, 0.0, 0.1], 0.5));
    (puffs.first, puffs.capacity) = (64, 64);
    let look = |centre: [f32; 3], curves: u32| VfxSimLook {
        age: 0.2, at: 1.0 / 60.0, keep: 1.0, intensity: 1.0, size_random: [0.6, 1.0], spin: [0.0, 6.0],
        spin_rate: [-1.0, 2.0], scale: 1.0, curves, colors: curves + 1, fps: -1.0, soft: -1.0, lit: 0.7, count: 40.0,
        centre, size_mean: 0.1, ..bytemuck::Zeroable::zeroed()
    };
    let mut flames = look([0.0, 1.0, 0.0], 2);
    (flames.kind, flames.fps, flames.frame_span, flames.ramp) = (VfxSimLook::SPRITES, 12.0, 16.0, 1.0);
    let rows: Vec<crate::VfxRow> = vec![
        [[0.12, 0.9, 1.0, 0.0]; crate::VFX_ROW], [[1.0, 0.6, 0.2, 1.0]; crate::VFX_ROW],
        [[0.35, 0.7, 0.8, 0.1]; crate::VFX_ROW], [[0.6, 0.6, 0.7, 1.0]; crate::VFX_ROW],
    ];
    let births = (0..80u32)
        .map(|i| {
            let h = |k: u32| crate::vfx_emit::emit_hash(9, k, i);
            let v = [h(1) * 2.0 - 1.0, 1.0 + h(2) * 3.0, h(3) * 2.0 - 1.0];
            let at = [h(4) * 3.0 - 1.5, 0.4 + h(5), h(6) * 2.0 - 1.0];
            let slot = if i < 40 { i } else { 64 + i - 40 };
            (slot, VfxSimParticle::new(i, 0.0, 0.8 + h(7), at, v, [h(8), h(9), h(10), h(11), h(12), h(13)]))
        })
        .collect();
    (vec![sparks, puffs], vec![look([0.0, 1.0, 0.5], 0), flames], rows, births)
}

/// The guides of every kind, in front of the block and behind it.
pub fn guides() -> GuideMesh {
    let mut m = GuideMesh::new(camera().eye);
    let tint = Tint::new([0.3, 0.6, 1.0], 1.2, 0.7);
    let ground = |x: f32, z: f32| Some(0.02 + 0.05 * x + 0.03 * z);
    m.disc([-1.0, 0.0, 1.0], 0.9, &ground, Ring::new(0.06, 0.3).dashed(12.0), &tint);
    let warm = Tint::new([1.0, 0.5, 0.2], 1.0, 0.8).stark();
    m.sector([0.9, 0.0, 0.8], [0.2, 0.0, 1.0], 1.2, 60.0, &|_, _| Some(0.03), Edge::new(0.16).progress(0.5), &warm);
    m.globe([0.6, 1.0, 1.0], 0.5, 6, 0.4, true, &warm);
    let path = [[-2.0, 0.1, -1.0], [0.0, 0.8, -1.2], [2.4, 0.4, -1.0]];
    m.lane(&path, 0.3, Flow { speed: 0.6, spacing: 0.5, fade_in: 0.3 }, &tint.seen_through());
    m.panel_box([-2.4, 0.0, -0.8], [-1.6, 1.0, 0.0], 0.05, 0.4, &Tint::new([0.2, 1.0, 0.4], 1.0, 0.6));
    m
}

pub fn quads(atlas: [f32; 4]) -> Vec<integra_ui::Quad> {
    let quad = |rect: [f32; 4], color: [f32; 4], bottom: [f32; 4], uv: [f32; 4], shape: [f32; 4], mode: [f32; 4]| integra_ui::Quad {
        rect, color, color_bottom: bottom, border_color: [1.0, 0.9, 0.3, 0.9], uv, shape, mode,
    };
    (0..12)
        .map(|i| {
            let k = i as f32;
            let kind = (i % 6) as f32;
            quad(
                [(i % 4) as f32 * 20.0 + 1.0, (i / 4) as f32 * 20.0 + 1.5, 17.0, 16.0],
                [0.2 + 0.06 * k, 0.8 - 0.05 * k, 0.5, 0.9], [0.9, 0.3, 0.1 * (k % 5.0), 0.7],
                atlas, [3.0, 1.5, if i % 5 == 4 { 3.0 } else { 0.0 }, 0.8],
                [kind, 0.4, if i % 3 == 0 { 0.7 } else { 1.0 }, 0.3],
            )
        })
        .collect()
}

fn word_list(out: &mut Vec<u8>, floats: &[f32]) {
    out.extend((floats.len() as u32).to_le_bytes());
    out.extend_from_slice(bytemuck::cast_slice(floats));
}

pub struct Shots<'a> {
    pub directory: &'a str,
}

impl Shots<'_> {
    pub fn renderer(&self, tweak: impl FnOnce(&mut Settings)) -> (Renderer, MeshId) {
        let mut settings = settings();
        tweak(&mut settings);
        let mut renderer = pollster::block_on(Renderer::headless(WIDTH, HEIGHT, settings)).expect("a device");
        renderer.capture_errors();
        upload_library(&mut renderer);
        let (vertices, indices) = stage();
        let mesh = renderer.upload_mesh(&vertices, &indices, Shading::Plain);
        (renderer, mesh)
    }

    fn write(&self, name: &str, sections: &[&[u8]]) {
        let mut out = (sections.len() as u32).to_le_bytes().to_vec();
        for s in sections {
            out.extend((s.len() as u32).to_le_bytes());
            out.extend_from_slice(s);
        }
        std::fs::write(format!("{}/effects_{name}.bin", self.directory), &out).unwrap();
    }

    fn shoot(&self, name: &str, r: &mut Renderer, mesh: MeshId, frame: Frame) {
        let instances = [MeshInstance {
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            color: [1.0, 1.0, 1.0, 0.2],
        }];
        let batches = [MeshBatch::Transient { mesh, instances: &instances }];
        r.draw(&Frame { meshes: &batches, ..frame }).expect("drawn");
        let picture = r.read_image().expect("read");
        let errors = r.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        let runs: Vec<u32> = r.soft_order.runs.iter().flat_map(|run| [run.kind as u32, run.start, run.count]).collect();
        let mut depths = Vec::new();
        let (simulated, flames) = r.vfx.simulated_depths();
        for list in [
            r.particles.depths(), r.effects.depths(), r.vfx.sprite_depths(), r.vfx.ribbon_depths(), r.vfx.mesh_depths(),
            r.vfx.emitted_depths(), r.volumes.depths(), simulated, flames, r.trails.depths(),
        ] {
            word_list(&mut depths, list);
        }
        let f = r.frame_stats().fill;
        let fill = [f.sprites as f32, f.hidden as f32, f.thinned as f32, f.whole, f.screens, f.drawn, f.kept];
        println!("{name}: {} runs, fill {fill:?}, clear {}", r.soft_order.runs.len(),
            bytemuck::pod_read_unaligned::<gpu::SceneUniform>(&r.scene_buffer.bytes).clear_surface());
        let none = Vec::new();
        self.write(
            name,
            &[
                &r.view_buffer.bytes, &r.scene_buffer.bytes, &r.post_buffer.bytes,
                r.decal_buffer.as_ref().filter(|_| name == "decals").map_or(&none, |b| &b.bytes), bytemuck::cast_slice(&runs), &depths,
                bytemuck::cast_slice(&fill), &picture,
            ],
        );
    }
}

/// The empty stage in the studio's light, at 1.5 seconds.
fn empty() -> Frame<'static> {
    Frame {
        camera: camera(), meshes: &[], blades: Blades::NONE, boxes: &[], box_sets: &[], spheres: &[], models: &[],
        particles: &[], guides: Guides::NONE, effects: Effects::NONE, vfx: Vfx::NONE, lighting: Lighting::studio(),
        outlines: false, ui: None, time: 1.5, wind: [0.0; 2], speed: Speed::NONE, engulf: Engulf::NONE,
        slow: Slow::NONE, impacts: [ImpactPulse::NONE; 2], edge: EdgePulse::NONE, weather: Weather::NONE,
        lens: Lens::default(), handover: Handover::NONE, clearing: Clearing::NONE, tags: Tags::NONE,
    }
}

pub fn run(directory: &str) {
    let shots = Shots { directory };
    let mut g = Lcg(31);
    let (parts, effects, ground) = (particles(&mut g), effect_particles(&mut g), patches(&mut g));
    let (flips, points, shapes) = (sprites(&mut g), ribbon_points(&mut g), meshes(&mut g));
    let strips = ribbons(&points);
    let rows = rows(&mut g);
    let streams = emitters(&mut g);
    let gas = volumes(&mut g);
    let (kept, own) = (decals(&mut g, 14), decals(&mut g, 22));
    let (plain, bending) = (materials(false), materials(true));

    let (mut r, mesh) = shots.renderer(|_| ());
    let veil = Some(Veil { color: [0.3, 0.35, 0.4], density: 0.03 });
    let effects = Effects { particles: &effects, patches: &ground, veil, ..Effects::NONE };
    shots.shoot("soft", &mut r, mesh, Frame { particles: &parts, effects, ..empty() });
    let vfx = Vfx { sprites: &flips, ribbons: &strips, meshes: &shapes, materials: &plain, ..Vfx::NONE };
    shots.shoot("vfx", &mut r, mesh, Frame { vfx, ..empty() });
    let vfx = Vfx { emitters: &streams, rows: &rows, sprites: &flips[..9], ..Vfx::NONE };
    shots.shoot("emitters", &mut r, mesh, Frame { vfx, ..empty() });
    // On a slab of ground, whole: the plain stage shows none.
    r.add_decals(&kept);
    let slab = [Shattered {
        mesh: r.upload_shattered(&slab(), Shading::Ground),
        launch: Launch { hold: 100.0, ..Launch::new([0.0; 3], [0.0; 3], 0.0, 1.0, 0.0) }, age: 0.0,
    }];
    let vfx = Vfx { decals: &own, shattered: &slab, ..Vfx::NONE };
    shots.shoot("decals", &mut r, mesh, Frame { vfx, ..empty() });

    // Held to a budget they do not fit, the fewest particles.
    let (mut r, mesh) = shots.renderer(|s| {
        s.fill = 0.6;
        s.particles = 40;
        s.vfx_compute = false;
        s.msaa = false;
    });
    let vfx = Vfx { emitters: &streams, rows: &rows, sprites: &flips, ..Vfx::NONE };
    shots.shoot("tight", &mut r, mesh, Frame { particles: &parts, effects, vfx, ..empty() });

    let (mut r, mesh) = shots.renderer(|_| ());
    let (mut layers, looks, sim_rows, births) = simulated();
    for k in 0..12u32 {
        for layer in &mut layers {
            (layer.start, layer.steps) = (k as f32 / 60.0, 1);
        }
        let now: Vec<VfxSimLook> = looks.iter().map(|l| VfxSimLook { age: (k + 1) as f32 / 60.0, ..*l }).collect();
        let sim = VfxSimFrame {
            layers: &layers, looks: &now, rows: &sim_rows, births: if k == 0 { &births } else { &[] }, steps: 1,
            serial: k as u64 + 1, ..VfxSimFrame::NONE
        };
        let frame = Frame { vfx: Vfx { sim, ..Vfx::NONE }, ..empty() };
        if k == 11 { shots.shoot("sim", &mut r, mesh, frame) } else { r.draw(&frame).expect("drawn") };
    }

    let (mut r, mesh) = shots.renderer(|s| {
        s.vfx_volumes = VolumeDetail::Full;
        s.msaa = false;
    });
    shots.shoot("volumes", &mut r, mesh, Frame { vfx: Vfx { volumes: &gas, ..Vfx::NONE }, ..empty() });

    let (mut r, mesh) = shots.renderer(|s| {
        s.vfx_volumes = VolumeDetail::Lean;
        s.vfx_resolution = VfxResolution::Half;
        s.distortion = true;
    });
    let vfx = Vfx { sprites: &flips, ribbons: &strips, materials: &plain, volumes: &gas[..2], ..Vfx::NONE };
    shots.shoot("half", &mut r, mesh, Frame { particles: &parts, vfx, ..empty() });
    let pushed: Vec<VfxSprite> = flips.iter().enumerate()
        .map(|(i, s)| if i % 3 == 0 { s.distorting(0.5) } else { *s }).collect();
    let vfx = Vfx { sprites: &pushed, ribbons: &strips, meshes: &shapes, materials: &bending, ..Vfx::NONE };
    let lines = guides();
    shots.shoot("distortion", &mut r, mesh, Frame { vfx, guides: lines.guides(), ..empty() });

    let (mut r, mesh) = shots.renderer(|s| s.tags = true);
    let mut atlas = integra_ui::Atlas::new(32);
    let texels: Vec<u8> = (0..16 * 16u32).flat_map(|i| [(i * 5) as u8, (i * 11) as u8, (255 - i) as u8, (i % 16 * 17) as u8]).collect();
    let slot = atlas.insert(16, 16, &texels).unwrap();
    let uv = [slot.x as f32 / 32.0, slot.y as f32 / 32.0, (slot.x + 16) as f32 / 32.0, (slot.y + 16) as f32 / 32.0];
    let quads = quads(uv);
    let ui = Some(integra_ui::Paint { quads: &quads, atlas: &atlas, sounds: &[] });
    let marks: Vec<u32> = (0..lines.guides().vertices.len() as u32).map(|i| i / 200 % 4).collect();
    let tags = Tags { guides: &marks, ..Tags::NONE };
    shots.shoot("guides", &mut r, mesh, Frame { guides: lines.guides(), ui, tags, ..empty() });
    let image = r.read_tags().expect("tags");
    let over: Vec<u8> = image.over.iter().flat_map(|t| t.to_le_bytes()).collect();
    assert!(image.stands.iter().all(|t| *t == 0) && image.over.iter().any(|t| *t != 0));
    std::fs::write(format!("{directory}/effects_tags.bin"), &over).unwrap();

    let (mut r, mesh) = shots.renderer(|_| ());
    let [a, b, c] = shatter_meshes().map(|(m, shading)| r.upload_shattered(&m, shading));
    let ids = [a, b, c, r.upload_shattered_built(&built_crate())];
    let broken = shattered(ids);
    shots.shoot("shatter", &mut r, mesh, Frame { vfx: Vfx { shattered: &broken, ..Vfx::NONE }, ..empty() });
}

/// A crate broken three ways, drawn plain, as stone and as ground.
pub fn shatter_meshes() -> [(integra_fracture::Fractured<MeshVertex>, Shading); 3] {
    [Shading::Plain, Shading::Stone, Shading::Ground].map(|shading| (broken_crate(9, 5), shading))
}

pub fn broken_crate(sites: usize, seed: u64) -> integra_fracture::Fractured<MeshVertex> {
    broken([-0.4, 0.0, -0.4], [0.4, 0.8, 0.4], sites, seed)
}

/// What decals lie on.
pub fn slab() -> integra_fracture::Fractured<MeshVertex> {
    broken([-3.0, -0.3, -2.4], [3.0, 0.02, 2.4], 5, 3)
}

fn broken(lo: [f32; 3], hi: [f32; 3], sites: usize, seed: u64) -> integra_fracture::Fractured<MeshVertex> {
    let region = integra_fracture::Region::of_box(lo, hi);
    let sites = integra_fracture::Sites::scatter(&region, sites, seed, Some([0.0, 0.5, 0.4]));
    integra_fracture::Fracturer::new().hull(&region, &sites, |p| {
        MeshVertex::new(p.position, p.normal, if p.broken { [0.6, 0.5, 0.4] } else { [0.3, 0.45, 0.35] })
    })
}

pub fn shattered(ids: [ShatteredId; 4]) -> Vec<Shattered> {
    (0..8)
        .map(|i| {
            let x = i as f32 * 0.6 - 2.2;
            let at = [x, 0.05, 1.0 - (i % 2) as f32];
            let mut launch = Launch::new(at, [x, 0.5, at[2] + 0.4], 2.0 + i as f32 * 0.4, 1.0, 0.0);
            launch.turn = [0.0, (i as f32 * 0.2).sin(), 0.0, (i as f32 * 0.2).cos()];
            (launch.seed, launch.hold, launch.glow) = (77 + i, if i == 3 { 0.5 } else { 0.0 }, (i % 3) as f32 * 0.5);
            launch.push = [0.1, 0.2, -0.3];
            launch.fade = [0.6, 0.8];
            Shattered { mesh: ids[(i % 4) as usize], launch, age: 0.1 + i as f32 * 0.13 }
        })
        .collect()
}

/// The crate as a building's masonry.
pub fn built_crate() -> integra_fracture::Fractured<BuiltVertex> {
    let region = integra_fracture::Region::of_box([-0.4, 0.0, -0.4], [0.4, 0.8, 0.4]);
    let sites = integra_fracture::Sites::scatter(&region, 9, 5, Some([0.0, 0.5, 0.4]));
    integra_fracture::Fracturer::new().hull(&region, &sites, |p| BuiltVertex {
        position: p.position, normal: p.normal, color: [0.5, 0.45, 0.4], u: p.position[0] + p.position[2],
        rise: p.position[1], height: 0.8, ends: [0.4, 0.4], unit: 0.3,
        emissive: if p.broken { 0.2 } else { 0.0 }, ground: 0.0, dressing: 3 | 150 << 8 | 1 << 24 | 1 << 25,
        seed: 0x0005_0007, light: 0xc000_e000,
    })
}
