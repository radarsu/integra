//! Procedural surface maps: each mesh's texture is painted by a function of its texture
//! coordinates giving albedo, height, roughness, metalness and occlusion; the normal map is the
//! height's slope. Every noise here tiles over the texture, so a map repeats without a seam.

use crate::scene::Maps;

/// What a texel of a surface is.
#[derive(Clone, Copy, Debug)]
pub struct Texel {
    /// Linear RGB.
    pub albedo: [f32; 3],
    /// Relative height, 0 to 1 (the normal map's source).
    pub height: f32,
    pub rough: f32,
    pub metal: f32,
    pub occlusion: f32,
}

/// Paint `size`² maps with `paint(u, v)` (u right, v down the image, both 0..1), the normal map
/// tilted by the height's slope times `bump`.
pub fn bake(size: u32, bump: f32, paint: impl Fn(f32, f32) -> Texel + Sync) -> Maps {
    let s = size as usize;
    let mut texels = vec![Texel { albedo: [0.0; 3], height: 0.0, rough: 1.0, metal: 0.0, occlusion: 1.0 }; s * s];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let rows = s.div_ceil(threads);
    std::thread::scope(|scope| {
        for (k, chunk) in texels.chunks_mut(rows * s).enumerate() {
            let paint = &paint;
            scope.spawn(move || {
                for (i, t) in chunk.iter_mut().enumerate() {
                    let (x, y) = (i % s, k * rows + i / s);
                    *t = paint((x as f32 + 0.5) / s as f32, (y as f32 + 0.5) / s as f32);
                }
            });
        }
    });
    let mut base = vec![0u8; s * s * 4];
    let mut normal = vec![0u8; s * s * 4];
    let mut orm = vec![0u8; s * s * 4];
    let h = |x: usize, y: usize| texels[(y % s) * s + (x % s)].height;
    let unorm = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let k = bump * s as f32 / 512.0;
    for y in 0..s {
        for x in 0..s {
            let t = texels[y * s + x];
            let i = (y * s + x) * 4;
            let [r, g, b] = t.albedo.map(|c| unorm(srgb(c)));
            base[i..i + 4].copy_from_slice(&[r, g, b, 255]);
            // +X along u, +Y up the image (towards smaller v): glTF's tangent space.
            let nx = -(h(x + 1, y) - h(x + s - 1, y)) * 0.5 * k;
            let ny = (h(x, y + 1) - h(x, y + s - 1)) * 0.5 * k;
            let l = (nx * nx + ny * ny + 1.0).sqrt();
            let n = [nx / l, ny / l, 1.0 / l].map(|c| unorm(c * 0.5 + 0.5));
            normal[i..i + 4].copy_from_slice(&[n[0], n[1], n[2], 255]);
            orm[i..i + 4].copy_from_slice(&[unorm(t.occlusion), unorm(t.rough), unorm(t.metal), 255]);
        }
    }
    Maps { size, base, normal, orm }
}

fn srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// An sRGB colour (0..255) in linear light.
pub fn rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r, g, b].map(|c| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    })
}

pub fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

pub fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|c| c * s)
}

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// A hash of a lattice cell, 0..1.
pub fn cell_hash(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

/// Value noise at (x, y) in lattice units, repeating every `period` cells, 0..1.
pub fn noise(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (xf, yf) = (x.floor(), y.floor());
    let (fx, fy) = (x - xf, y - yf);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let w = |i: i32| i.rem_euclid(period);
    let (x0, y0) = (xf as i32, yf as i32);
    let at = |i: i32, j: i32| cell_hash(w(x0 + i), w(y0 + j), seed);
    let a = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let b = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    a + (b - a) * sy
}

/// Fractal value noise over `octaves`, `period` cells at the first, 0..1.
pub fn fbm(u: f32, v: f32, period: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0, 0.5, 0.0, period);
    for o in 0..octaves {
        sum += noise(u * p as f32, v * p as f32, p, seed.wrapping_add(o * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm
}

/// The nearest and second-nearest feature points of jittered cells (`period` a side over 0..1),
/// and the nearest one's id: (f1, f2, id), distances in cell units.
pub fn cells(u: f32, v: f32, period: i32, seed: u32) -> (f32, f32, u32) {
    let (x, y) = (u * period as f32, v * period as f32);
    let (cx, cy) = (x.floor() as i32, y.floor() as i32);
    let (mut f1, mut f2, mut id) = (9.0f32, 9.0f32, 0);
    for j in -1..=1 {
        for i in -1..=1 {
            let (gx, gy) = (cx + i, cy + j);
            let (wx, wy) = (gx.rem_euclid(period), gy.rem_euclid(period));
            let h = hash(wx, wy, seed);
            let px = gx as f32 + 0.15 + 0.7 * ((h & 0xffff) as f32 / 65535.0);
            let py = gy as f32 + 0.15 + 0.7 * ((h >> 16) as f32 / 65535.0);
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
            if d < f1 {
                (f2, f1, id) = (f1, d, h);
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    (f1, f2, id)
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
