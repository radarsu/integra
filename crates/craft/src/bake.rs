//! A thing's maps: its surfaces worked out texel by texel, with the light that reaches each traced over
//! its own form and its edges rounded as if they had been, at twice the size and filtered down.

use std::sync::atomic::{AtomicU32, Ordering};

use integra_mesh::tangents::{Mapped, tangents};
use integra_model::bake::Textures;
use integra_model::math::V3;
use integra_model::{tiers, unwrap};

use crate::expr::{Place, Value};
use crate::maps::Library;
use crate::pack::{Laid, pack};
use crate::rays::{Hit, Rays, over, square};
use crate::skin::Skin;
use crate::surface::{EDGE, HOLLOW, OCCLUSION, Surface, TEXEL};

/// How a thing is baked.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Texels a side of its maps.
    pub size: u32,
    /// Texels worked out to one kept, each way.
    pub fine: u32,
    /// Rays a texel's light is traced by.
    pub rays: u32,
    /// How much of the light that does not reach a texel its map says (the renderer adds its own).
    pub occlusion: f32,
    /// How far something may be and still take light, metres.
    pub reach: f32,
    /// How far round an edge its rounding goes, metres (0: none).
    pub round: f32,
    /// How far from an edge or out of a hollow a surface still knows of it, metres.
    pub near: f32,
    /// How far out of the light mesh its detailed one is looked for, metres.
    pub cage: f32,
}

impl Settings {
    pub fn new(size: u32) -> Settings {
        Settings { size, fine: 2, rays: 64, occlusion: 0.6, reach: f32::INFINITY, round: 0.0008, near: 0.004, cage: 0.004 }
    }

    /// To look at within seconds, never to keep: half the size, a few rays.
    pub fn draft(self) -> Settings {
        Settings { size: (self.size / 2).max(64), fine: 1, rays: 12, ..self }
    }
}

/// A thing's maps, and where on them each of its corners is.
#[derive(Clone, Debug)]
pub struct Baked {
    pub maps: Textures,
    pub laid: Laid,
}

/// What a texel lies on.
#[derive(Clone, Copy)]
struct Over {
    triangle: u32,
    of: [f32; 2],
}

const NOTHING: u32 = u32::MAX;

/// What one texel came to.
#[derive(Clone, Copy, Default)]
struct Texel {
    color: Value,
    normal: Value,
    orm: Value,
}

/// `skin` with its maps; `high`: the detailed surface its texels are taken from, else its own.
pub fn bake(skin: &Skin, high: Option<&Skin>, surfaces: &[Surface], library: &Library, settings: Settings) -> Result<Baked, String> {
    let laid = pack(&skin.flat, &skin.chart, settings.size, if settings.size <= 512 { 2.0 } else { 3.0 })?;
    let source = high.unwrap_or(skin);
    if let Some(s) = source.surface.iter().find(|s| **s as usize >= surfaces.len()) {
        return Err(format!("a triangle is of surface {s} and there are {}", surfaces.len()));
    }
    let side = settings.size * settings.fine;
    let mut lies = vec![Over { triangle: NOTHING, of: [0.0; 2] }; (side * side) as usize];
    for (t, uv) in laid.uv.iter().enumerate() {
        let p = uv.map(|c| c.map(|v| v * side as f32));
        let edge = |a: [f32; 2], b: [f32; 2], q: [f32; 2]| (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]);
        let whole = edge(p[0], p[1], p[2]);
        unwrap::cover(p, side, side, |x, y| {
            let q = [x as f32 + 0.5, y as f32 + 0.5];
            let of = [edge(p[1], p[2], q) / whole, edge(p[2], p[0], q) / whole];
            lies[(y * side + x) as usize] = Over { triangle: t as u32, of };
        });
    }
    let frames = frames(skin, &laid);
    let rays = Rays::new(&source.points, &source.triangles);
    let work = Work { skin, source, transfer: high.is_some(), surfaces, library, settings, rays, frames, metres: metres(source, &laid, skin, side) };
    let mut texels = vec![Texel::default(); lies.len()];
    let next = AtomicU32::new(0);
    let rows: Vec<std::sync::Mutex<&mut [Texel]>> = texels.chunks_mut(side as usize).map(std::sync::Mutex::new).collect();
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                let mut scratch = Scratch::default();
                loop {
                    let y = next.fetch_add(1, Ordering::Relaxed);
                    let Some(row) = rows.get(y as usize) else { break };
                    let mut row = row.lock().expect("a row is one thread's");
                    for (x, out) in row.iter_mut().enumerate() {
                        let over = lies[(y * side) as usize + x];
                        if over.triangle != NOTHING {
                            *out = work.texel(over, [x as u32, y], &mut scratch);
                        }
                    }
                }
            });
        }
    });
    drop(rows);
    spread(&mut texels, &lies, side as usize);
    let maps = tiers::resize(&textures(&texels, side), settings.size, settings.size);
    Ok(Baked { maps, laid })
}

/// Per corner, the tangent its map is read in and which way round.
fn frames(skin: &Skin, laid: &Laid) -> Vec<[[f32; 4]; 3]> {
    let corners = |t: usize| skin.corners(t).into_iter().zip(skin.normals[t]).zip(laid.uv[t]);
    let mut all = std::collections::HashMap::new();
    let (mut positions, mut normals, mut uvs) = (Vec::new(), Vec::new(), Vec::new());
    let mut triangles: Vec<[u32; 3]> = (0..skin.triangles.len())
        .map(|t| {
            let mut it = corners(t).map(|((p, n), uv)| {
                let key = (p.to_array().map(f32::to_bits), n.to_array().map(f32::to_bits), uv.map(f32::to_bits));
                *all.entry(key).or_insert_with(|| {
                    positions.push(p.to_array());
                    normals.push(n.to_array());
                    uvs.push(uv);
                    positions.len() as u32 - 1
                })
            });
            std::array::from_fn(|_| it.next().expect("three"))
        })
        .collect();
    let made = tangents(Mapped { positions: &positions, normals: &normals, uvs: &uvs, rest: (&positions, Some(&normals)) }, &mut triangles);
    triangles.iter().map(|t| t.map(|i| made.tangents[i as usize])).collect()
}

/// Per triangle of `source`, how much of what its photographs are laid by a texel spans: from its own size
/// on the map, or where the map is another's, from what the map's are all told.
fn metres(source: &Skin, laid: &Laid, skin: &Skin, side: u32) -> Vec<f32> {
    let doubled = |[a, b, c]: [[f32; 2]; 3]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
    let on = |uv: [[f32; 2]; 3]| doubled(uv) * (side * side) as f32;
    let all = |of: &mut dyn Iterator<Item = f32>| of.sum::<f32>();
    let surface = all(&mut (0..skin.triangles.len()).map(|t| skin.face(t).length()));
    let usual = (surface / all(&mut laid.uv.iter().map(|uv| on(*uv))).max(1.0)).sqrt();
    (0..source.triangles.len())
        .map(|t| {
            let own = std::ptr::eq(source, skin).then(|| (source.face(t).length() / on(laid.uv[t]).max(1e-6)).sqrt());
            let laid = (doubled(source.along[t]) / source.face(t).length().max(1e-12)).sqrt();
            own.map_or(usual, |m| m.clamp(usual * 0.1, usual * 10.0)) * laid
        })
        .collect()
}

#[derive(Default)]
struct Scratch {
    given: Vec<Value>,
    lines: Vec<Value>,
}

struct Work<'a> {
    skin: &'a Skin,
    source: &'a Skin,
    transfer: bool,
    surfaces: &'a [Surface],
    library: &'a Library,
    settings: Settings,
    rays: Rays,
    frames: Vec<[[f32; 4]; 3]>,
    metres: Vec<f32>,
}

/// Three corners' `values` where a point is `of` each.
fn between(values: [V3; 3], of: [f32; 3]) -> V3 {
    values[0] * of[0] + values[1] * of[1] + values[2] * of[2]
}

/// Two numbers 0..1 of a texel's own, so no two trace the same rays.
fn chance([x, y]: [u32; 2], other: u32) -> [f32; 2] {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77) ^ other.wrapping_mul(0xc2b2_ae3d);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    [(h & 0xffff) as f32 / 65536.0, (h >> 16) as f32 / 65536.0]
}

impl Work<'_> {
    fn texel(&self, over: Over, at: [u32; 2], scratch: &mut Scratch) -> Texel {
        let t = over.triangle as usize;
        let of = [over.of[0], over.of[1], 1.0 - over.of[0] - over.of[1]];
        let (mut p, corners) = (between(self.skin.corners(t), of), self.skin.normals[t]);
        let facing = between(corners, of);
        let (mut source, mut from) = (t, of);
        if self.transfer {
            (source, from) = self.under(p, facing.normalize(), self.skin.surface[t]);
            p = between(self.source.corners(source), from);
        }
        let face = self.source.facing(source);
        let smooth = between(self.source.normals[source], from).normalize_or(face);
        let surface = &self.surfaces[self.source.surface[source] as usize];
        let hidden = 1.0 - self.light(p, smooth, face, at);
        let (rounded, bend) = self.rounded(p, smooth, self.settings.round, at, 1);
        let bend = if !(surface.asks(EDGE) || surface.asks(HOLLOW)) {
            0.0
        } else if self.settings.near > self.settings.round {
            self.rounded(p, smooth, self.settings.near, at, 2).1
        } else {
            bend
        };
        let mix = |values: [[f32; 2]; 3], k: usize| (0..3).map(|c| values[c][k] * from[c]).sum::<f32>();
        let along = self.source.along[source];
        let place = [mix(along, 0), mix(along, 1)];
        let given = &mut scratch.given;
        given.clear();
        given.resize(TEXEL.len(), [0.0; 3]);
        for (to, v) in given.iter_mut().zip([place[0], place[1], p.x, p.y, p.z, smooth.y]) {
            *to = [v; 3];
        }
        given[OCCLUSION] = [1.0 - hidden; 3];
        given[EDGE] = [bend.max(0.0); 3];
        given[HOLLOW] = [(-bend).max(0.0); 3];
        for (_, values) in &self.source.carried {
            let tri = self.source.triangles[source];
            given.push([(0..3).map(|c| values[tri[c] as usize] * from[c]).sum(); 3]);
        }
        let look = surface.look(given, Place { library: self.library, at: place, texel: self.metres[source], ways: self.ways(source).map(|w| w.to_array()) }, &mut scratch.lines);
        let normal = self.leant(source, rounded, look.slope);
        Texel {
            color: look.color.map(|v| v.clamp(0.0, 1.0)),
            normal: self.local(t, of, normal),
            orm: [1.0 - hidden * self.settings.occlusion, look.roughness.clamp(0.04, 1.0), look.metalness.clamp(0.0, 1.0)],
        }
    }

    /// Where on the detailed surface a place on the light one is taken from: the nearest along its
    /// normal that is of the same material, or what lies on it would be printed there; where the light
    /// one strays past the detailed one's edge, the nearest corner of that material.
    fn under(&self, p: V3, out: V3, surface: u32) -> (usize, [f32; 3]) {
        let cage = self.settings.cage;
        let mut best: Option<Hit> = None;
        self.rays.each(p + out * cage, -out, 0.0, 2.0 * cage, |hit| {
            let off = |h: &Hit| (h.along - cage).abs();
            if !hit.back && self.source.surface[hit.triangle] == surface && best.as_ref().is_none_or(|b| off(&hit) < off(b)) {
                best = Some(hit);
            }
            true
        });
        if let Some(hit) = best {
            return (hit.triangle, hit.of);
        }
        let of = (0..self.source.triangles.len()).filter(|t| self.source.surface[*t] == surface);
        let near = of.flat_map(|t| (0..3).map(move |c| (t, c))).map(|(t, c)| ((self.source.corners(t)[c] - p).length(), t, c));
        let (_, t, c) = near.min_by(|a, b| a.0.total_cmp(&b.0)).expect("the detailed surface has every material the light one has");
        (t, std::array::from_fn(|k| f32::from(u8::from(k == c))))
    }

    /// How much of the light from all round reaches `p`, 0..1.
    fn light(&self, p: V3, smooth: V3, face: V3, at: [u32; 2]) -> f32 {
        let turn = chance(at, 0);
        // Clear of its own face, and of those a round form's flat neighbours raise over it.
        let origin = p + face * 1e-4 + smooth * 1e-4;
        let (mut open, mut all) = (0, 0);
        for i in 0..self.settings.rays {
            let dir = over(smooth, i, self.settings.rays, turn);
            if dir.dot(face) <= 0.0 {
                continue;
            }
            all += 1;
            open += u32::from(self.rays.first(origin, dir, 0.0, self.settings.reach.min(1e9)).is_none());
        }
        if all == 0 { 1.0 } else { open as f32 / all as f32 }
    }

    /// The way the form faces round `p` within `radius`, and how sharply it turns there: 1 for a square
    /// edge, -1 for a square hollow.
    fn rounded(&self, p: V3, facing: V3, radius: f32, at: [u32; 2], other: u32) -> (V3, f32) {
        if radius <= 0.0 {
            return (facing, 0.0);
        }
        let (across, side) = square(facing);
        // Looked at down the normal, and from either side, where a wall it turns into shows.
        let ways = [(facing, across, side, 0.5), (across, side, facing, 0.25), (side, facing, across, 0.25)];
        let turn = chance(at, other);
        let (mut sum, mut lies, mut weight) = (facing * 1e-3, 0.0, 1e-3);
        let count = if self.settings.fine > 1 { 24 } else { 12 };
        for i in 0..count {
            let (down, a, b, share) = ways[[0, 1, 0, 2][i as usize % 4]];
            let angle = std::f32::consts::TAU * (i as f32 * 0.618_034 + turn[0]).fract();
            let r = radius * ((i as f32 + turn[1]) / count as f32).sqrt();
            let deep = (radius * radius - r * r).max(0.0).sqrt();
            let origin = p + a * (r * angle.cos()) + b * (r * angle.sin()) + down * deep;
            self.rays.each(origin, -down, 0.0, 2.0 * deep, |hit: Hit| {
                let n = between(self.source.normals[hit.triangle], hit.of).normalize();
                // The far side of a thin blade is no part of this one's edge.
                if n.dot(facing) > -0.2 {
                    let seen = ways.map(|(d, _, _, share)| share * d.dot(n).abs());
                    let w = share * down.dot(n).abs() / seen.iter().map(|s| s * s).sum::<f32>().max(1e-4);
                    let q = origin - down * hit.along;
                    sum = sum + n * w;
                    lies += (q - p).dot(facing) * w;
                    weight += w;
                }
                true
            });
        }
        let round = sum.normalize_or(facing);
        // A square edge seen from beside it turns by 45 degrees.
        let turned = (round.dot(facing).clamp(-1.0, 1.0).acos() / std::f32::consts::FRAC_PI_4).min(1.0);
        (round, if lies / weight > 0.0 { -turned } else { turned })
    }

    /// How a place on the thing moves by the metre along its surface, and up it.
    fn ways(&self, source: usize) -> [V3; 2] {
        let ([a, b, c], [p, q, r]) = (self.source.corners(source), self.source.along[source]);
        let (ab, ac) = (b - a, c - a);
        let (du, dv) = ([q[0] - p[0], r[0] - p[0]], [q[1] - p[1], r[1] - p[1]]);
        let det = du[0] * dv[1] - du[1] * dv[0];
        if det.abs() < 1e-16 {
            return [V3::ZERO; 2];
        }
        [(ab * dv[1] - ac * dv[0]) * (1.0 / det), (ac * du[0] - ab * du[1]) * (1.0 / det)]
    }

    /// `n` leant by a relief's slopes along the surface and up it.
    fn leant(&self, source: usize, n: V3, slope: [f32; 2]) -> V3 {
        if slope == [0.0; 2] {
            return n;
        }
        let [across, up] = self.ways(source).map(|v| (v - n * v.dot(n)).normalize_or(V3::ZERO));
        (n + across * slope[0] + up * slope[1]).normalize_or(n)
    }

    /// `v` in the frame the renderer reads the map in there: its corners' normals and tangents between
    /// them, not made unit or square again.
    fn local(&self, t: usize, of: [f32; 3], v: V3) -> Value {
        let n = between(self.skin.normals[t], of);
        let tangent = between(self.frames[t].map(|[x, y, z, _]| V3::new(x, y, z)), of);
        let b = n.cross(tangent) * self.frames[t][0][3];
        let volume = tangent.dot(b.cross(n));
        if volume.abs() < 1e-9 {
            return [0.0, 0.0, 1.0];
        }
        let local = V3::new(v.dot(b.cross(n)), v.dot(n.cross(tangent)), v.dot(tangent.cross(b))) * (1.0 / volume);
        let local = local.normalize_or(V3::Z);
        // Nothing seen can lean past its own surface.
        V3::new(local.x, local.y, local.z.max(0.05)).normalize().to_array()
    }
}

/// Every texel nothing lies on given what the nearest one has: what is filtered over a chart's edge is its own.
fn spread(texels: &mut [Texel], lies: &[Over], side: usize) {
    let mut done: Vec<bool> = lies.iter().map(|o| o.triangle != NOTHING).collect();
    let mut ring: Vec<usize> = (0..lies.len()).filter(|i| done[*i]).collect();
    while !ring.is_empty() {
        let mut next = Vec::new();
        for i in ring {
            let (x, y) = (i % side, i / side);
            let beside = [(x > 0).then(|| i - 1), (x + 1 < side).then_some(i + 1), (y > 0).then(|| i - side), (y + 1 < side).then_some(i + side)];
            for j in beside.into_iter().flatten() {
                if !done[j] {
                    done[j] = true;
                    texels[j] = texels[i];
                    next.push(j);
                }
            }
        }
        ring = next;
    }
}

fn textures(texels: &[Texel], side: u32) -> Textures {
    let byte = |v: f32| (v * 255.0).round() as u8;
    let stored = |v: f32| byte(if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 });
    let map = |of: &dyn Fn(&Texel) -> [u8; 3], last: u8| texels.iter().flat_map(|t| of(t).into_iter().chain([last])).collect::<Vec<u8>>();
    Textures {
        width: side,
        height: side,
        base_color: map(&|t| t.color.map(stored), 255),
        normal: map(&|t| t.normal.map(|v| byte(v * 0.5 + 0.5)), 255),
        orm: map(&|t| t.orm.map(byte), 0),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::skin::CARRIED;
    use crate::surface::{self, carried};

    /// A box `w` × `h` × `d`, a chart a side, its first point at the origin's corner.
    pub fn cuboid(skin: &mut Skin, at: V3, size: V3) {
        let base = skin.points.len() as u32;
        let corner = |i: u32| at + V3::new((i & 1) as f32 * size.x, (i >> 1 & 1) as f32 * size.y, (i >> 2) as f32 * size.z);
        skin.points.extend((0..8).map(corner));
        for (side, quad) in [[0u32, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]].iter().enumerate() {
            let [a, b, _, d] = quad.map(corner);
            let (w, h) = ((b - a).length(), (d - a).length());
            let flat = |x: f32, y: f32| [x + side as f32 * 10.0 + base as f32 * 100.0, y];
            let uv = [flat(0.0, 0.0), flat(w, 0.0), flat(w, h), flat(0.0, h)];
            for [i, j, k] in [[0, 1, 2], [0, 2, 3]] {
                skin.triangles.push([quad[i], quad[j], quad[k]].map(|q| q + base));
                skin.along.push([uv[i], uv[j], uv[k]]);
                skin.flat.push([uv[i], uv[j], uv[k]]);
                skin.surface.push(0);
                skin.chart.push(base * 6 / 8 + side as u32);
            }
        }
        skin.carried = CARRIED.map(|n| (n.to_string(), vec![0.0; skin.points.len()])).to_vec();
        skin.shade(0.7, &[]);
    }

    fn plain(color: &str) -> surface::Recipe {
        surface::Recipe { color: color.into(), roughness: "0.5".into(), ..Default::default() }
    }

    fn baked(skin: &Skin, recipe: &surface::Recipe, settings: Settings) -> Baked {
        let mut library = Library::new(Path::new("."));
        let surface = Surface::new(recipe, &mut library, &carried(&skin.carried)).unwrap();
        bake(skin, None, &[surface], &library, settings).unwrap()
    }

    /// The texel of `map` at `of` triangle `t`'s corners.
    fn read(baked: &Baked, map: &[u8], t: usize, of: [f32; 3]) -> [f32; 3] {
        let side = baked.maps.width;
        let at = |k: usize| ((0..3).map(|c| baked.laid.uv[t][c][k] * of[c]).sum::<f32>() * side as f32) as u32;
        let i = (at(1) * side + at(0)) as usize * 4;
        std::array::from_fn(|k| f32::from(map[i + k]) / 255.0)
    }

    const MIDDLE: [f32; 3] = [0.34, 0.33, 0.33];

    #[test]
    fn relief_leans_the_same_told_by_metres_or_by_place() {
        let mut skin = Skin::default();
        cuboid(&mut skin, V3::ZERO, V3::new(1.0, 1.0, 1.0));
        // The top's photographs lie along x and z.
        let top = (0..12).find(|t| skin.face(*t).normalize().y > 0.9).unwrap();
        let leans = |height: &str| {
            let recipe = surface::Recipe { height: Some(height.into()), ..plain("0.5") };
            let made = baked(&skin, &recipe, Settings { round: 0.0, ..Settings::new(128) });
            read(&made, &made.maps.normal, top, MIDDLE).map(|v| v * 2.0 - 1.0)
        };
        let (flat, x, z, both) = (leans("0"), leans("0.3 * x"), leans("0.3 * z"), leans("0.3 * (x + z)"));
        assert!(flat[2] > 0.99 && x[2] < 0.97 && z[2] < 0.97 && both[2] < x[2], "{flat:?} {x:?} {z:?} {both:?}");
        assert!((x[0] * z[0] + x[1] * z[1]).abs() < 0.02, "{x:?} and {z:?} lean across one another");
    }

    #[test]
    fn what_lies_on_a_surface_is_not_printed_on_it() {
        // A floor, and a mat over the half of it within the cage.
        let mut detailed = Skin::default();
        cuboid(&mut detailed, V3::new(-1.0, -0.1, -1.0), V3::new(2.0, 0.1, 2.0));
        cuboid(&mut detailed, V3::new(-1.0, 0.005, -1.0), V3::new(1.0, 0.002, 2.0));
        detailed.surface[12..].fill(1);
        let mut light = Skin::default();
        cuboid(&mut light, V3::new(-1.0, -0.1, -1.0), V3::new(2.0, 0.1, 2.0));
        let mut library = Library::new(Path::new("."));
        let surfaces = ["0.8", "0.1"].map(|c| Surface::new(&plain(c), &mut library, &carried(&light.carried)).unwrap());
        let settings = Settings { cage: 0.02, ..Settings::new(256) };
        let made = bake(&light, Some(&detailed), &surfaces, &library, settings).unwrap();
        let top = (0..12).find(|t| light.face(*t).normalize().y > 0.9).unwrap();
        for of in [MIDDLE, [0.9, 0.05, 0.05], [0.05, 0.9, 0.05], [0.05, 0.05, 0.9]] {
            assert!((read(&made, &made.maps.base_color, top, of)[0] - 0.906).abs() < 0.02, "the mat shows on the floor: {of:?}");
        }
    }

    #[test]
    fn a_floor_under_a_box_is_dark_and_beside_it_light() {
        let mut skin = Skin::default();
        cuboid(&mut skin, V3::new(-1.0, -0.1, -1.0), V3::new(2.0, 0.1, 2.0));
        cuboid(&mut skin, V3::new(-0.4, 0.02, -0.4), V3::new(0.8, 0.5, 0.8));
        let made = baked(&skin, &plain("occlusion"), Settings { round: 0.0, ..Settings::new(256) });
        let top = (0..12).find(|t| skin.face(*t).normalize().y > 0.9).unwrap();
        let (under, open) = (read(&made, &made.maps.orm, top, [0.5, 0.0, 0.5]), read(&made, &made.maps.orm, top, [0.96, 0.02, 0.02]));
        assert!(under[0] < 0.55 && open[0] > 0.9, "{under:?} {open:?}");
        // A floor's faces are never in their own shade.
        let below = (0..12).find(|t| skin.face(*t).normalize().y < -0.9).unwrap();
        assert!(read(&made, &made.maps.orm, below, MIDDLE)[0] > 0.99);
    }

    #[test]
    fn an_edge_is_rounded_and_known_and_a_face_is_neither() {
        let mut skin = Skin::default();
        cuboid(&mut skin, V3::ZERO, V3::splat(0.1));
        let made = baked(&skin, &plain("[edge, hollow, 0]"), Settings { round: 0.004, near: 0.008, ..Settings::new(256) });
        for t in 0..12 {
            let [r, g, b] = read(&made, &made.maps.normal, t, MIDDLE);
            assert!((r - 0.5).abs() < 0.01 && (g - 0.5).abs() < 0.01 && b > 0.99, "{t}: {r} {g} {b}");
            assert!(read(&made, &made.maps.base_color, t, MIDDLE)[0] < 0.05);
            // Two thirds of a millimetre from the first edge.
            let near = read(&made, &made.maps.normal, t, [0.4985, 0.4985, 0.003]);
            let corner = [0.0f32, 1.0].map(|_| near[2])[0];
            let edges = read(&made, &made.maps.base_color, t, [0.4985, 0.4985, 0.003]);
            if skin.face(t).normalize().dot(V3::splat(1.0)).abs() > 0.0 && corner < 0.97 {
                assert!(edges[0] > 0.3 && edges[1] < 0.05, "{t}: {edges:?}");
            }
        }
        let leaning = made.maps.normal.as_chunks::<4>().0.iter().filter(|t| t[2] < 240).count();
        assert!(leaning > 200, "{leaning}");
    }

    #[test]
    fn a_height_leans_the_surface_back_where_it_rises() {
        let mut skin = Skin::default();
        cuboid(&mut skin, V3::ZERO, V3::new(1.0, 1.0, 1.0));
        // Rises a tenth along the surface.
        let recipe = surface::Recipe { height: Some("u * 0.1".into()), ..plain("0.5") };
        let made = baked(&skin, &recipe, Settings { round: 0.0, rays: 1, ..Settings::new(128) });
        for t in 0..12 {
            let n = read(&made, &made.maps.normal, t, MIDDLE).map(|v| v * 2.0 - 1.0);
            // Whichever way the chart was turned on the map, it leans by a tenth.
            assert!(((n[0] * n[0] + n[1] * n[1]).sqrt() - 0.0995).abs() < 0.012, "{t}: {n:?}");
        }
    }

    #[test]
    fn a_light_form_wears_the_detailed_ones_relief() {
        let (mut low, mut high) = (Skin::default(), Skin::default());
        cuboid(&mut low, V3::ZERO, V3::splat(1.0));
        cuboid(&mut high, V3::ZERO, V3::splat(1.0));
        // The detailed one's front leans: its corners' normals say so.
        let front = (0..12).filter(|t| high.face(*t).normalize().z > 0.9).collect::<Vec<_>>();
        for t in &front {
            high.normals[*t] = [V3::new(0.3, 0.0, 1.0).normalize(); 3];
        }
        let mut library = Library::new(Path::new("."));
        let surface = Surface::new(&plain("0.5"), &mut library, &CARRIED).unwrap();
        let made = bake(&low, Some(&high), &[surface], &library, Settings { round: 0.0, rays: 1, ..Settings::new(128) }).unwrap();
        for t in 0..12 {
            let n = read(&made, &made.maps.normal, t, MIDDLE).map(|v| v * 2.0 - 1.0);
            let leans = (n[0] * n[0] + n[1] * n[1]).sqrt();
            assert!(if front.contains(&t) { (leans - 0.287).abs() < 0.02 } else { leans < 0.02 }, "{t}: {n:?}");
        }
    }
}
