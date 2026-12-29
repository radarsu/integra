//! Fields, meshes and what baking does to them, over a made-up body: `golden_form_tests.blood`
//! makes the same one.
use integra_math::{hash::Fnv64, random::Rng};
use integra_model::math::{Quat, V3};
use integra_model::recipe::{Bone, Model, Op, Part, Shape, Skeleton};
use integra_model::sdf::Field;
use integra_model::skin::{SkinField, Surface};
use integra_model::texture::{AtlasPlan, Fill, Gutter, Region, rasterise};
use integra_model::tiers::{self, BlockFormat, Texels};
use integra_model::{Baked, Material, Pose, Report, Vertex, detail, far, gltf::Image, pose, unwrap};

use crate::maths::{f, q, quat, v, vector};
use crate::{bake, deform, surface, weights};

pub fn skeleton() -> Skeleton {
    let mut bones = Vec::new();
    let mut add = |name: &str, parent: Option<usize>, at: V3| {
        bones.push(Bone { name: name.into(), parent, at });
        bones.len() - 1
    };
    let hips = add("hips", None, V3::new(0.0, 1.0, 0.0));
    let spine = add("spine", Some(hips), V3::new(0.0, 1.15, 0.01));
    let chest = add("chest", Some(spine), V3::new(0.0, 1.3, 0.0));
    let neck = add("neck", Some(chest), V3::new(0.0, 1.5, -0.01));
    add("head", Some(neck), V3::new(0.0, 1.6, 0.0));
    for (side, x) in [("l", 1.0), ("r", -1.0)] {
        let limb = |bone: &str| format!("{bone}.{side}");
        let mut arm = add(&limb("upper_arm"), Some(chest), V3::new(0.18 * x, 1.45, 0.0));
        arm = add(&limb("forearm"), Some(arm), V3::new(0.45 * x, 1.44, 0.01));
        arm = add(&limb("hand"), Some(arm), V3::new(0.7 * x, 1.45, 0.0));
        add(&limb("fingers"), Some(arm), V3::new(0.8 * x, 1.45, 0.0));
        let mut leg = add(&limb("thigh"), Some(hips), V3::new(0.1 * x, 0.95, 0.0));
        leg = add(&limb("shin"), Some(leg), V3::new(0.11 * x, 0.5, 0.01));
        leg = add(&limb("foot"), Some(leg), V3::new(0.1 * x, 0.08, 0.0));
        add(&limb("toe"), Some(leg), V3::new(0.1 * x, 0.02, 0.12));
    }
    Skeleton { bones }
}

/// Poses and what they make of the bones.
pub fn poses() -> u64 {
    let mut h = Fnv64::default();
    let s = skeleton();
    let r = &mut Rng::seeded(21);
    for i in 0..pose::RANGE.len() {
        let mut p = pose::range_of_motion(&s, i);
        p.root_offset = vector(r);
        let mut other = Pose::rest(&s);
        for t in &mut other.rotations {
            *t = quat(r).normalize();
        }
        for p in [p.blend(&other, r.unit()), p, other] {
            p.rotations.iter().for_each(|&x| q(&mut h, x));
            let (mut joints, mut out) = (Vec::new(), Vec::new());
            p.skinning_into(&s, &mut joints, &mut out);
            for b in joints.iter().chain(&out) {
                q(&mut h, b.rotation);
                v(&mut h, b.translation);
            }
        }
    }
    h.finish()
}

fn parts(r: &mut Rng) -> Vec<Part> {
    (0..42)
        .map(|i| {
            let at = vector(r) * 0.4;
            let to = at + vector(r) * 0.3;
            let (a, b) = (r.range(0.02, 0.15), r.range(0.02, 0.15));
            let shape = match i % 6 {
                0 => Shape::Sphere { c: at, r: a },
                1 => Shape::Ellipsoid { c: at, r: V3::new(a, b, 0.08) },
                2 => Shape::RoundCone { a: at, b: to, ra: a, rb: b },
                3 => Shape::Box { c: at, half: V3::new(a, b, 0.05), round: a * 0.3 },
                4 => Shape::Cylinder { a: at, b: to, r: a, round: a * 0.2 },
                _ => Shape::Torus { c: at, major: a + 0.05, minor: b * 0.3 },
            };
            let detail = match i % 4 {
                1 => vec![detail::Layer::Folds { spacing: r.range(0.01, 0.04), depth: 0.004, reach: 0.1 }],
                _ => vec![],
            };
            Part {
                name: format!("part {i}"),
                bone: i % 21,
                shape,
                rotation: if i % 3 == 0 { quat(r).normalize() } else { Quat::IDENTITY },
                material: (i % 5 != 4).then_some((i % 3) as u8),
                op: match i % 11 {
                    7 => Op::Subtract,
                    9 => Op::Paint,
                    10 => Op::Intersect,
                    _ => Op::Add,
                },
                blend: if i % 2 == 0 { r.range(0.0, 0.05) } else { 0.0 },
                shell: (i % 9 == 2).then_some(0.004),
                skin: (i % 13 == 5).then_some(0.006),
                clip: (i % 7 == 3).then(|| (at, vector(r).abs() * 0.1 + V3::splat(0.02))),
                file: String::new(),
                detail,
                collider: false,
            }
        })
        .collect()
}

/// A model of `parts` alone.
fn model(parts: Vec<Part>) -> Model {
    let folds = detail::Layer::Folds { spacing: 0.02, depth: 0.003, reach: 0.12 };
    Model {
        name: String::new(),
        file: String::new(),
        resolution: 0.008,
        skeleton: skeleton(),
        slung: vec![],
        materials: (0..3)
            .map(|i| Material { detail: if i == 1 { vec![folds.clone()] } else { vec![] }, ..Material::default() })
            .collect(),
        parts,
        decals: vec![],
        meshes: vec![],
        detail: Some(detail::Settings { texel: 0.002, ao: 1.0 }),
        hair: None,
        cloth: vec![],
        keep: None,
        least_strands: None,
        scale: 1.0,
    }
}

/// The signed distance field: sampled, painted, weighed, its gradient and its candidates.
pub fn field() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(22);
    let all = parts(r);
    let skinned: Vec<bool> = all.iter().map(|p| p.skin.is_some()).collect();
    let mut plain = all.clone();
    plain.iter_mut().for_each(|p| p.skin = None);
    let mut field = Field::new(&model(plain));
    // What `Field::new` does for parts worn on imported meshes, given their surface.
    let body = ball(r);
    let edge = |i: usize| V3::splat(field.prims[i].radius + field.prims[i].part.blend);
    let worn: Vec<usize> = (0..all.len()).filter(|&i| skinned[i]).collect();
    let lo = worn.iter().fold(V3::splat(f32::INFINITY), |lo, &i| lo.min(field.prims[i].centre - edge(i)));
    let hi = worn.iter().fold(V3::splat(f32::NEG_INFINITY), |hi, &i| hi.max(field.prims[i].centre + edge(i)));
    let blo = body.positions.iter().fold(V3::splat(f32::INFINITY), |lo, &p| lo.min(p));
    let bhi = body.positions.iter().fold(V3::splat(f32::NEG_INFINITY), |hi, &p| hi.max(p));
    let band = V3::splat(0.03 + 0.008 * 2.0);
    let skin = SkinField::new(&body, lo.max(blo - band), hi.min(bhi + band), 0.008, 0.03 + 0.008 * 2.0);
    let skin = std::sync::Arc::new(skin);
    for i in worn {
        field.prims[i].skin = Some(skin.clone());
        field.prims[i].part.skin = all[i].skin;
    }
    let half = field.only(|p| p.part.bone % 2 == 0);
    for f in [&field, &half] {
        let (lo, hi) = f.bounds().unwrap();
        v(&mut h, lo);
        v(&mut h, hi);
    }
    for i in 0..30_000 {
        let p = vector(r) * if i % 4 == 0 { 1.0 } else { 0.5 };
        let near = field.candidates(p, 0.01);
        h.write_u64(near.len() as u64);
        for s in [field.sample(p), half.sample(p), field.with_candidates(p, &near)] {
            f(&mut h, s.distance);
            h.write_u64(if s.material == u8::MAX { 999 } else { s.material as u64 });
            h.write_u64(if s.dominant == usize::MAX { 999 } else { s.dominant as u64 });
        }
        let painted = field.paint(p);
        h.write_u64(painted.map_or(999, |(m, i)| m as u64 * 100 + i as u64));
        if i % 8 == 0 {
            v(&mut h, field.gradient(p, 0.002));
        }
        for (bone, w) in field.weights(p) {
            h.write_u64(bone as u64);
            f(&mut h, w);
        }
    }
    h.finish()
}

/// Point `k` of `n` round a unit square, pulled out to the unit circle.
fn ring(k: usize, n: usize) -> [f32; 2] {
    let t = (k % n) as f32 / n as f32 * 4.0;
    let (s, u) = (t.floor(), t - t.floor());
    let [x, y] = match s as u32 {
        0 => [1.0 - u, u],
        1 => [-u, 1.0 - u],
        2 => [u - 1.0, -u],
        _ => [u, u - 1.0],
    };
    let l = (x * x + y * y).sqrt();
    [x / l, y / l]
}

/// A mesh: per vertex a place, a texture coordinate and bones.
#[derive(Default)]
pub struct Body {
    pub positions: Vec<V3>,
    pub uvs: Vec<[f32; 2]>,
    pub weights: Vec<Vec<(usize, f32)>>,
    pub triangles: Vec<[u32; 3]>,
}

impl Body {
    /// A bumpy tube from `a` to `b`, `rows` by `columns`, its seam's vertices doubled, moving from
    /// `bones[0]` over to the others along it.
    fn tube(&mut self, r: &mut Rng, a: V3, b: V3, radius: f32, rows: usize, columns: usize, bones: &[usize]) {
        let start = self.positions.len() as u32;
        let axis = (b - a).normalize();
        let side = if axis.y.abs() > 0.5 { V3::X } else { V3::Y };
        let across = side.cross(axis).normalize();
        let out = axis.cross(across);
        for row in 0..rows {
            let along = row as f32 / (rows - 1) as f32;
            let first = self.positions.len();
            for k in 0..=columns {
                if k == columns {
                    self.positions.push(self.positions[first]);
                } else {
                    let [x, y] = ring(k, columns);
                    let wide = radius * r.range(0.94, 1.06);
                    self.positions.push(a + (b - a) * along + across * (x * wide) + out * (y * wide));
                }
                self.uvs.push([k as f32 / columns as f32, along]);
                let at = along * bones.len() as f32 - 0.5;
                let i = at.floor().clamp(0.0, (bones.len() - 2) as f32);
                let t = (at - i).clamp(0.0, 1.0);
                let i = i as usize;
                let w = [(bones[i], (1.0 - t) * 0.9), (bones[i + 1], t * 0.9), (bones[0] / 2, 0.1)];
                let mut list: Vec<(usize, f32)> = Vec::new();
                for (bone, w) in w {
                    match list.iter_mut().find(|e| e.0 == bone) {
                        Some(e) => e.1 += w,
                        None if w > 0.0 => list.push((bone, w)),
                        None => {}
                    }
                }
                self.weights.push(list);
            }
        }
        let wide = columns as u32 + 1;
        for row in 0..rows as u32 - 1 {
            for k in 0..columns as u32 {
                let a = start + row * wide + k;
                self.triangles.push([a, a + 1, a + 1 + wide]);
                self.triangles.push([a, a + 1 + wide, a + wide]);
            }
        }
    }

    fn normals(&self) -> Vec<V3> {
        let flat: Vec<[f32; 3]> = self.positions.iter().map(|p| p.to_array()).collect();
        integra_math::vec::welded_vertex_normals(&flat, &self.triangles).into_iter().map(V3::from).collect()
    }
}

pub fn body(r: &mut Rng) -> Body {
    let mut b = Body::default();
    b.tube(r, V3::new(0.0, 0.9, 0.0), V3::new(0.0, 1.62, 0.0), 0.12, 30, 24, &[0, 1, 2, 3, 4]);
    for (x, arm) in [(1.0, 5), (-1.0, 13)] {
        let (a, l) = (V3::new(0.1 * x, 1.45, 0.0), V3::new(0.1 * x, 0.96, 0.0));
        b.tube(r, a, V3::new(0.78 * x, 1.45, 0.0), 0.045, 34, 14, &[2, arm, arm + 1, arm + 2]);
        b.tube(r, l, V3::new(0.1 * x, 0.02, 0.0), 0.07, 36, 16, &[0, arm + 4, arm + 5, arm + 6]);
    }
    b
}

/// A bumpy closed ball of half a metre: what `skin` parts are worn on.
pub fn ball(r: &mut Rng) -> Surface {
    let (rows, columns) = (24usize, 36usize);
    let mut positions = vec![V3::new(0.0, -0.4, 0.0)];
    for row in 1..rows {
        let y = row as f32 / rows as f32 * 2.0 - 1.0;
        let wide = (1.0 - y * y).sqrt();
        for k in 0..columns {
            let [x, z] = ring(k, columns);
            positions.push(V3::new(x * wide, y, z * wide) * (0.4 * r.range(0.97, 1.03)));
        }
    }
    positions.push(V3::new(0.0, 0.4, 0.0));
    let (n, last) = (columns as u32, positions.len() as u32 - 1);
    let mut triangles = Vec::new();
    for k in 0..n {
        let next = (k + 1) % n;
        triangles.push([0, 1 + k, 1 + next]);
        for row in 0..rows as u32 - 2 {
            let a = 1 + row * n;
            triangles.push([a + k, a + n + k, a + n + next]);
            triangles.push([a + k, a + n + next, a + next]);
        }
        triangles.push([last, last - n + next, last - n + k]);
    }
    let flat: Vec<[f32; 3]> = positions.iter().map(|p| p.to_array()).collect();
    let mut normals = vec![[0.0; 3]; flat.len()];
    integra_math::vec::vertex_normals(&flat, &triangles, &mut normals);
    Surface { positions, normals: normals.into_iter().map(V3::from).collect(), triangles }
}

fn influences(h: &mut Fnv64, list: &[Vec<(usize, f32)>]) {
    for w in list {
        for &(bone, w) in w {
            h.write_u64(bone as u64);
            f(h, w);
        }
    }
}

/// Weights refined at the joints.
pub fn refined() -> u64 {
    let mut h = Fnv64::default();
    let mut b = body(&mut Rng::seeded(23));
    weights::refine(&skeleton(), &b.positions, &b.triangles, &mut b.weights);
    influences(&mut h, &b.weights);
    h.finish()
}

/// Charts, their vertices, the triangles over them, and directions as their normal maps hold them.
pub fn unwrapped() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(24);
    let b = body(r);
    let s = ball(r);
    // A strip rolled up tightly within the cone, so its chart must be split.
    let mut curl = Vec::new();
    for k in 0..40 {
        let at = V3::new(0.03 * (k % 9) as f32, 0.001 * k as f32, 0.02 * (k % 7) as f32);
        curl.extend([at, at + V3::new(0.0, 0.002, 0.1)]);
    }
    let strip: Vec<[u32; 3]> = (0..78).map(|i| if i % 2 == 0 { [i, i + 1, i + 2] } else { [i + 1, i, i + 2] }).collect();
    for (positions, triangles, texel) in
        [(&b.positions, &b.triangles, 0.004), (&s.positions, &s.triangles, 0.01), (&curl, &strip, 0.003)]
    {
        let u = unwrap::unwrap(positions, triangles, texel);
        for c in &u.charts {
            c.triangles.iter().for_each(|&t| h.write_u64(t as u64));
            for n in [c.normal, c.u, c.v] {
                v(&mut h, n);
            }
            h.write_u64(((c.size[0] as u64) << 32) | c.size[1] as u64);
        }
        for x in &u.vertices {
            h.write_u64(((x.source as u64) << 32) | x.chart as u64);
            x.uv.iter().for_each(|&c| f(&mut h, c));
        }
        u.triangles.iter().flatten().for_each(|&i| h.write_u64(i as u64));
        for c in &u.charts {
            for k in 0..8 {
                // The chart's own normal leaned a little, any direction, and what has no tangent in it.
                let normals: [V3; 3] = std::array::from_fn(|_| match k {
                    7 => c.u,
                    6 => V3::ZERO,
                    5 => vector(r).normalize(),
                    _ => (c.normal + vector(r) * 0.3).normalize(),
                });
                let (a, b) = (r.unit(), r.unit());
                let bary = [a, (1.0 - a) * b, (1.0 - a) * (1.0 - b)];
                v(&mut h, c.tangent(normals[0]));
                v(&mut h, c.local(normals, bary, vector(r).normalize()));
            }
        }
    }
    h.finish()
}

fn image(r: &mut Rng, width: u32, height: u32) -> Image {
    let rgba = (0..width * height * 4).map(|_| r.below(256) as u8).collect();
    Image { width, height, rgba }
}

fn hash_maps(h: &mut Fnv64, t: &integra_model::Textures) {
    h.write_u64(((t.width as u64) << 32) | t.height as u64);
    for m in [&t.base_color, &t.normal, &t.orm] {
        h.write(m);
    }
}

/// Images grown, regions fitted and packed, and triangles rasterised over them.
pub fn textures() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(25);
    for _ in 0..40 {
        let (w, t) = (1 + r.below(40), 1 + r.below(40));
        let i = image(r, w, t);
        for kind in [Texels::Color, Texels::Normal, Texels::Linear] {
            h.write(&i.clone().grown(w + r.below(30), t + r.below(30), kind).rgba);
        }
    }
    for round in 0..16 {
        let (w, t) = (1 + r.below(300), 1 + r.below(300));
        let region = Region { base_color: image(r, w, t), normal: image(r, w, t), orm: image(r, w, t) };
        let fitted = region.fitted((round % 4 > 0).then(|| r.below(300)));
        for m in [&fitted.base_color, &fitted.normal, &fitted.orm] {
            h.write_u64(((m.width as u64) << 32) | m.height as u64);
            h.write(&m.rgba);
        }
    }
    for round in 0..60 {
        let gutter = if round % 2 == 0 { Gutter::SURFACE } else { Gutter { texels: 8, fill: Fill::Clear, inset: true } };
        let mut plan = AtlasPlan::new(gutter);
        let n = [1, 5, 30, 200][round % 4];
        let ids: Vec<_> = (0..n)
            .map(|_| {
                let (w, t) = (1 + r.below(120), 1 + r.below(90));
                plan.request(w, t)
            })
            .collect();
        let layout = plan.pack(if round % 3 == 0 { 512 } else { 4096 });
        h.write_u64(((layout.width as u64) << 32) | layout.height as u64);
        h.write_u64(plan.area());
        for id in ids {
            layout.rect(id).iter().for_each(|&x| f(&mut h, x));
        }
    }
    let regions: Vec<Region> = (0..9)
        .map(|_| {
            let (w, t) = (1 + r.below(50), 1 + r.below(50));
            Region { base_color: image(r, w, t), normal: image(r, w, t), orm: image(r, w, t) }
        })
        .collect();
    hash_maps(&mut h, &integra_model::texture::pack(&regions).0);
    for i in 0..2000 {
        let mut corner = || [r.range(-0.2, 1.2), r.range(-0.2, 1.2)];
        let uv = [corner(), corner(), corner()];
        rasterise(uv, 64, 48, if i % 2 == 0 { 0.0 } else { 1.5 }, |x, y| h.write_u64((x * 64 + y) as u64));
    }
    h.finish()
}

/// Which layers have a grain, and occlusion and grain baked into a mesh's textures.
pub fn grained() -> u64 {
    let mut h = Fnv64::default();
    let layers = [
        detail::Layer::Grain { scale: 0.004, depth: 0.0003 },
        detail::Layer::Weave { scale: 0.002, depth: 0.0002, angle: 0.0, twill: true },
        detail::Layer::Knit { scale: 0.004, depth: 0.0006, angle: 0.0 },
        detail::Layer::Brushed { scale: 0.0015, strength: 0.5, angle: 0.0 },
        detail::Layer::Wrinkles { scale: 0.02, depth: 0.0006, angle: 0.0 },
        detail::Layer::Scratches { scale: 0.02, strength: 0.5, width: 0.0004 },
    ];
    for some in 0..1usize << layers.len() {
        let of: Vec<_> = (0..layers.len()).filter(|k| some >> k & 1 == 1).map(|k| layers[k].clone()).collect();
        h.write_u64(surface::grainy(&of) as u64);
    }
    let r = &mut Rng::seeded(26);
    let b = body(r);
    let normals = b.normals();
    let points: Vec<surface::Point> = (0..b.positions.len())
        .map(|i| surface::Point {
            p: b.positions[i],
            n: normals[i],
            uv: b.uvs[i],
            region: (i % 97 != 0).then_some((i > 800) as u32),
        })
        .collect();
    let which: Vec<usize> = (0..200).map(|k| k * 7).collect();
    surface::occlusion(&points, &b.triangles, 3, &which).into_iter().for_each(|x| f(&mut h, x));
    for settings in [
        surface::Settings { occlusion: 0.8, grain: Some((0.004, 0.0006)) },
        surface::Settings { occlusion: 0.0, grain: Some((0.02, 0.002)) },
        surface::Settings { occlusion: 1.0, grain: None },
    ] {
        let mut regions: Vec<Region> = [(160, 128), (97, 211)]
            .map(|(w, t)| Region {
                base_color: image(r, w, t),
                normal: Image::filled(w, t, [128, 128, 255, 255]),
                orm: Image::filled(w, t, [250, 128, 0, 0]),
            })
            .into();
        surface::bake(settings, &points, &b.triangles, &mut regions);
        for g in &regions {
            h.write(&g.normal.rgba);
            h.write(&g.orm.rgba);
        }
    }
    h.finish()
}

/// The body as a baked model: its first tubes parts, the rest an imported mesh.
pub fn baked(r: &mut Rng) -> (Baked, usize) {
    let b = body(r);
    let normals = b.normals();
    let vertices: Vec<Vertex> = (0..b.positions.len())
        .map(|i| {
            let (joints, weights) = bake::quantise_weights(&b.weights[i]);
            Vertex {
                position: b.positions[i].to_array(),
                normal: normals[i].to_array(),
                tangent: if i % 5 == 0 { [0.0; 4] } else { let t = vector(r).normalize_or(V3::X); [t.x, t.y, t.z, if i % 2 == 0 { 1.0 } else { -1.0 }] },
                uv: b.uvs[i],
                joints,
                weights,
                decal_uv: [r.range(-0.5, 1.5), r.range(-0.5, 1.5)],
                decal_fade: r.unit(),
                material: (i % 3) as u32 | 255 << 8 | (if i % 11 == 0 { 0 } else { integra_model::bake::TEXTURED }),
                centre: (b.positions[i] * 0.98).to_array(),
            }
        })
        .collect();
    let parts = 31 * 25 - 25;
    let baked = Baked {
        name: "body".into(),
        vertices,
        indices: b.triangles.iter().flatten().copied().collect(),
        skeleton: skeleton(),
        materials: vec![],
        atlas: integra_model::Atlas::empty(),
        textures: None,
        blocks: None,
        decal_rects: vec![],
        bounds: (V3::new(-0.9, 0.0, -0.2), V3::new(0.9, 1.7, 0.2)),
        cloth: None,
        groom: None,
        slings: vec![],
        levels: vec![],
        least_strands: None,
        report: Report { part_vertices: parts, ..Report::default() },
    };
    (baked, parts)
}

/// The body's levels of detail, and how far a surface may stray.
pub fn levels() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(30);
    let (m, _) = baked(r);
    // At its own size, too small for a level of any distance, and a giant's, which keeps more of itself.
    for scale in [1.0, 0.1, 6.0] {
        let mut vertices = m.vertices.clone();
        vertices.iter_mut().for_each(|v| v.position = v.position.map(|c| c * scale));
        let levels = far::build(&vertices, &m.indices);
        h.write_u64(levels.len() as u64);
        for level in levels {
            f(&mut h, level.error);
            level.indices.iter().for_each(|&i| h.write_u64(i as u64));
        }
    }
    for _ in 0..200 {
        f(&mut h, far::allowed(r.range(0.0, 90.0), r.range(0.1, 2.0), r.range(100.0, 4000.0)));
    }
    h.finish()
}

/// Skinning, centres of rotation, clothes following the skin, and how well it all keeps its shape.
pub fn deformed() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(27);
    let (mut m, parts) = baked(r);
    let positions: Vec<V3> = m.vertices.iter().map(|v| V3::from(v.position)).collect();
    let weights: Vec<Vec<(u8, f32)>> = m
        .vertices
        .iter()
        .map(|v| (0..4).filter(|&s| v.weights[s] > 0).map(|s| (v.joints[s], v.weights[s] as f32 / 255.0)).collect())
        .collect();
    let triangles: Vec<[u32; 3]> = m.indices.as_chunks::<3>().0.to_vec();
    let centres = deform::centres_of_rotation(&positions, &weights, &triangles);
    for (x, c) in m.vertices.iter_mut().zip(&centres) {
        x.centre = c.to_array();
        v(&mut h, *c);
    }
    // The chest's tube a garment over a skin a little inside it, half of it gear far from it.
    let skin: Vec<deform::SkinPoint> = (0..parts)
        .map(|i| {
            let p = positions[i];
            let far = if p.y > 1.35 { 0.5 } else { 0.9 + 0.1 * r.unit() };
            deform::SkinPoint {
                position: V3::new(p.x * far, p.y, p.z * far),
                bones: [((i % 4) as u8, 0.5), (2, 0.3), (5, 0.2), (0, 0.0)],
                centre: p * 0.97,
            }
        })
        .collect();
    let owners: Vec<usize> = (0..parts).map(|i| (positions[i].y > 1.35) as usize + (i % 2) * 2).collect();
    let own: Vec<u32> = triangles.iter().filter(|t| t.iter().all(|&i| (i as usize) < parts)).flatten().copied().collect();
    let mut worn = m.vertices[..parts].to_vec();
    deform::finish_parts(&m.skeleton, &mut worn, &own, &owners, &skin);
    for x in &worn {
        h.write(&x.joints);
        h.write(&x.weights);
        v(&mut h, V3::from(x.centre));
    }
    let poses: Vec<Pose> = (1..pose::RANGE.len()).map(|i| pose::range_of_motion(&m.skeleton, i)).collect();
    for how in [deform::Skinning::Linear, deform::Skinning::DualQuaternion, deform::Skinning::CentreOfRotation] {
        for p in &poses {
            deform::skin(&m, p, how).into_iter().for_each(|p| v(&mut h, p));
        }
        let measured = deform::measure(&m, how, |i| i % 50 != 0);
        f(&mut h, measured.volume_change);
        for j in &measured.joints {
            h.write(j.joint.as_bytes());
            h.write_u64(j.triangles as u64);
            for x in [j.strain_mean, j.strain_p95, j.volume_loss, j.collapsed] {
                f(&mut h, x);
            }
        }
        deform::poke_through(&m, &poses, how).into_iter().for_each(|x| f(&mut h, x));
    }
    h.finish()
}

/// A map to compress: noise, ramps, a colour and its neighbours, two colours, one, or one channel alone.
fn blocky_map(r: &mut Rng, w: u32, t: u32, kind: u32) -> Vec<u8> {
    if kind == 0 {
        return image(r, w, t).rgba;
    }
    let p: [u32; 4] = std::array::from_fn(|_| r.below(256));
    let q: [u32; 4] = std::array::from_fn(|_| r.below(256));
    let mut out = Vec::new();
    for y in 0..t {
        for x in 0..w {
            for c in 0..4u32 {
                let (a, b) = (p[c as usize], q[c as usize]);
                out.push(match kind {
                    1 => (a + x * (b % 9) + y * (a % 7)) % 256,
                    2 => (a + r.below(1 + b % 12)).min(255),
                    3 => if (x * 3 + y * 2) % 11 < 5 { a } else { b },
                    4 => a,
                    _ => if c == b % 4 { (a + x * 5 + y * 3) % 256 } else { 128 },
                } as u8);
            }
        }
    }
    out
}

/// Maps compressed on the device that draws them, and what is not whole blocks given back.
pub fn blocks(format: BlockFormat) -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(31);
    for (w, t) in [(4, 4), (8, 4), (12, 20), (64, 64), (16, 100), (128, 96), (6, 4), (5, 3)] {
        for kind in 0..6 {
            let maps = integra_model::Textures {
                width: w,
                height: t,
                base_color: blocky_map(r, w, t, kind),
                normal: blocky_map(r, w, t, (kind + 1) % 6),
                orm: blocky_map(r, w, t, (kind + 3) % 6),
            };
            match integra_model::encode::compress(maps, format) {
                Ok(blocks) => {
                    assert!(blocks.valid());
                    [blocks.base_color, blocks.normal, blocks.orm].iter().flatten().for_each(|level| h.write(level));
                }
                Err(back) => hash_maps(&mut h, &back),
            }
        }
    }
    h.finish()
}

/// Mip levels and tiers.
pub fn mips() -> u64 {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(28);
    for (w, t) in [(1, 1), (2, 1), (5, 3), (64, 64), (37, 100), (200, 18)] {
        for kind in [Texels::Color, Texels::Normal, Texels::Linear] {
            for level in tiers::map_chain(image(r, w, t).rgba, w, t, kind) {
                h.write(&level);
            }
        }
        let maps = integra_model::Textures {
            width: w,
            height: t,
            base_color: image(r, w, t).rgba,
            normal: image(r, w, t).rgba,
            orm: image(r, w, t).rgba,
        };
        for level in tiers::chain(maps.clone()) {
            hash_maps(&mut h, &level);
        }
        hash_maps(&mut h, &tiers::resize(&maps, w * 2 / 3, t / 2));
        for size in [16, 30, 100] {
            hash_maps(&mut h, &tiers::at_most(&maps, size));
        }
        h.write(&tiers::padded(&maps.orm, w, t).0);
        h.write_u64(tiers::rgba8_bytes(w, t));
    }
    let (m, _) = baked(r);
    for coarse in [0.0, 0.02, 0.3, 0.9] {
        f(&mut h, tiers::uv_per_metre(&m.vertices, &m.indices, coarse).unwrap_or(-1.0));
    }
    h.finish()
}
