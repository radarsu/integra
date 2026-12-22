//! The town: its meshes and their maps, where everything stands, the lights and the camera path.
//!
//! An 8 × 8 grid of blocks 22 m square between streets 8 m wide, the middle four blocks a plaza
//! with a tower. Each block has houses facing its streets, sometimes a tower inside, crates,
//! barrels and rocks along its walls; a crowd of figures stands in the streets and the plaza;
//! lamp posts stand along the streets, one lamp a street segment; rocks are strewn beyond the
//! town to the fog. The camera walks a closed loop: along a street into the plaza, round the
//! tower, out along another street, up over the roofs looking back at the centre and down again.

use std::f32::consts::{PI, TAU};

use crate::maps::{self, Texel, bake, cells, fbm, mix, noise, rgb, scale, smoothstep};
use crate::scene::{Camera, Desc, Instance, MeshData, PointLight, Scene, Shadows, Sky, Sun, View};

/// Texels a side of every map.
pub const MAP_SIZE: u32 = 1024;
/// Rendered frames the camera's loop takes.
pub const PATH_FRAMES: usize = 1800;
/// Lamps in the scene (a run lights the first N).
pub const LAMPS: usize = 128;

pub const GROUND: usize = 0;
pub const HOUSE: usize = 1;
pub const TOWER: usize = 2;
pub const CRATE: usize = 3;
pub const BARREL: usize = 4;
pub const ROCK: usize = 5;
pub const FIGURE: usize = 6;
pub const LAMP: usize = 7;
pub const NAMES: [&str; 8] = ["ground", "house", "tower", "crate", "barrel", "rock", "figure", "lamp"];
/// Where a lamp's light hangs above its post's foot.
pub const LAMP_HEIGHT: f32 = 3.6;

pub fn generate() -> Scene {
    let meshes = vec![ground(), house(), tower(), crate_box(), barrel(), rock(), figure(), lamp()];
    let maps = vec![
        bake(MAP_SIZE, 10.0, paint_cobbles),
        bake(MAP_SIZE, 6.0, paint_house),
        bake(MAP_SIZE, 8.0, paint_tower),
        bake(MAP_SIZE, 6.0, paint_crate),
        bake(MAP_SIZE, 6.0, paint_barrel),
        bake(MAP_SIZE, 8.0, paint_rock),
        bake(MAP_SIZE, 3.0, paint_figure),
        bake(MAP_SIZE, 4.0, paint_lamp),
    ];
    let (instances, lights) = layout();
    let (path, shots) = path();
    let el = 14f32.to_radians();
    let az = 235f32.to_radians();
    let to_sun = [el.cos() * az.sin(), el.sin(), el.cos() * az.cos()];
    let desc = Desc {
        meshes: NAMES.iter().map(|s| s.to_string()).collect(),
        instances,
        sun: Sun { direction: to_sun.map(|c| -c), color: [1.0, 0.78, 0.55], lux: 800.0 },
        sky: Sky { color: [0.53, 0.68, 1.0], nits: 25.0 },
        fog_density: 0.006,
        lights,
        shadows: Shadows { cascades: 4, resolution: 2048, distance: 150.0 },
        camera: Camera { fov_y_deg: 60.0, near: 0.1, far: 1000.0, path, shots },
        exposure_ev100: 7.0,
        msaa: 4,
        anisotropy: 8,
        width: 1920,
        height: 1080,
    };
    Scene { desc, meshes, maps }
}

// ---- randomness -------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in `a..b`.
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
    }
    fn chance(&mut self, p: f32) -> bool {
        self.range(0.0, 1.0) < p
    }
}

// ---- layout -----------------------------------------------------------------------------------

const BLOCKS: i32 = 8;
const PITCH: f32 = 30.0;
const HALF_BLOCK: f32 = 11.0;

fn block_centre(i: i32) -> f32 {
    -105.0 + PITCH * i as f32
}

fn plaza(i: i32, j: i32) -> bool {
    (3..=4).contains(&i) && (3..=4).contains(&j)
}

fn layout() -> (Vec<Instance>, Vec<PointLight>) {
    let mut rng = Rng(0x5eed_0f_7041);
    let mut out = Vec::new();
    let mut put = |mesh: usize, x: f32, y: f32, z: f32, yaw: f32, scale: f32| {
        out.push(Instance { mesh, position: [x, y, z], yaw, scale })
    };
    // The ground: 12 × 12 tiles of 50 m.
    for j in 0..12 {
        for i in 0..12 {
            put(GROUND, -275.0 + 50.0 * i as f32, 0.0, -275.0 + 50.0 * j as f32, 0.0, 1.0);
        }
    }
    put(TOWER, 0.0, 0.0, 0.0, 0.3, 1.0);
    let mut props = Vec::new();
    for j in 0..BLOCKS {
        for i in 0..BLOCKS {
            let (cx, cz) = (block_centre(i), block_centre(j));
            if plaza(i, j) {
                continue;
            }
            // Houses facing the streets: two on the north and south edges, one on east and west.
            let inset = HALF_BLOCK - 3.0 * 0.85;
            let houses = [
                (cx - 4.5, cz + inset, 0.0),
                (cx + 4.5, cz + inset, 0.0),
                (cx - 4.5, cz - inset, PI),
                (cx + 4.5, cz - inset, PI),
                (cx + inset, cz, PI / 2.0),
                (cx - inset, cz, -PI / 2.0),
            ];
            for (x, z, yaw) in houses {
                if rng.chance(0.12) {
                    continue;
                }
                put(HOUSE, x, 0.0, z, yaw + rng.range(-0.03, 0.03), rng.range(0.78, 0.86));
            }
            if rng.chance(0.15) {
                put(TOWER, cx + rng.range(-1.0, 1.0), 0.0, cz + rng.range(-1.0, 1.0), rng.range(0.0, TAU), rng.range(0.7, 0.85));
            }
            // Props along the walls, on the street side.
            for _ in 0..(10 + (rng.next() % 6) as usize) {
                let side = rng.next() % 4;
                let along = rng.range(-HALF_BLOCK + 1.0, HALF_BLOCK - 1.0);
                let out_by = HALF_BLOCK + rng.range(0.8, 1.8);
                let (x, z) = match side {
                    0 => (cx + along, cz + out_by),
                    1 => (cx + along, cz - out_by),
                    2 => (cx + out_by, cz + along),
                    _ => (cx - out_by, cz + along),
                };
                props.push((x, z));
            }
        }
    }
    // The plaza's props round its edge.
    for k in 0..60 {
        let a = k as f32 / 60.0 * TAU + rng.range(-0.04, 0.04);
        let r = rng.range(17.0, 22.0);
        props.push((a.cos() * r, a.sin() * r));
    }
    for (x, z) in props {
        let kind = rng.next() % 10;
        let yaw = rng.range(0.0, TAU);
        match kind {
            0..=3 => {
                let s = rng.range(0.7, 1.1);
                put(CRATE, x, 0.0, z, yaw, s);
                if rng.chance(0.3) {
                    put(CRATE, x + rng.range(-0.1, 0.1), s, z + rng.range(-0.1, 0.1), yaw + rng.range(-0.4, 0.4), s * 0.85);
                }
            }
            4..=6 => put(BARREL, x, 0.0, z, yaw, rng.range(0.9, 1.1)),
            _ => put(ROCK, x, -0.1, z, yaw, rng.range(0.35, 0.7)),
        }
    }
    // Rocks out beyond the town, to the fog.
    for _ in 0..140 {
        let a = rng.range(0.0, TAU);
        let r = rng.range(130.0, 280.0);
        put(ROCK, a.cos() * r, -0.2, a.sin() * r, rng.range(0.0, TAU), rng.range(0.8, 2.5));
    }
    // The crowd: in the plaza and along the streets.
    for _ in 0..150 {
        let a = rng.range(0.0, TAU);
        let r = rng.range(6.5, 16.0);
        put(FIGURE, a.cos() * r, 0.0, a.sin() * r, rng.range(0.0, TAU), rng.range(0.92, 1.08));
    }
    let street = |k: i32| -120.0 + PITCH * k as f32;
    for _ in 0..250 {
        let line = street((rng.next() % 9) as i32);
        let along = rng.range(-118.0, 118.0);
        let across = line + rng.range(-3.0, 3.0);
        let (x, z) = if rng.chance(0.5) { (across, along) } else { (along, across) };
        if x.abs() < 30.0 && z.abs() < 30.0 {
            continue;
        }
        put(FIGURE, x, 0.0, z, rng.range(0.0, TAU), rng.range(0.92, 1.08));
    }
    // Lamp posts: one at the middle of each street segment, beside the way, outer ring thinned to 128.
    let mut posts = Vec::new();
    for k in 0..9 {
        for s in 0..8 {
            let line = street(k);
            let mid = block_centre(s);
            let side = if (k + s) % 2 == 0 { 3.2 } else { -3.2 };
            posts.push(((line + side, mid), k == 0 || k == 8));
            posts.push(((mid, line + side), k == 0 || k == 8));
        }
    }
    let mut outer: Vec<usize> = (0..posts.len()).filter(|&p| posts[p].1).collect();
    let mut drop = Vec::new();
    while drop.len() < posts.len() - LAMPS {
        let k = (rng.next() % outer.len() as u64) as usize;
        drop.push(outer.swap_remove(k));
    }
    let mut lamps: Vec<(f32, f32)> =
        (0..posts.len()).filter(|p| !drop.contains(p)).map(|p| posts[p].0).collect();
    // Shuffled, so any first N are spread over the town.
    for k in (1..lamps.len()).rev() {
        let j = (rng.next() % (k as u64 + 1)) as usize;
        lamps.swap(k, j);
    }
    let mut lights = Vec::new();
    for &(x, z) in &lamps {
        put(LAMP, x, 0.0, z, rng.range(0.0, TAU), 1.0);
        lights.push(PointLight { position: [x, LAMP_HEIGHT, z], color: [1.0, 0.72, 0.42], lumens: 30_000.0, radius: 18.0 });
    }
    (out, lights)
}

// ---- the camera's path ------------------------------------------------------------------------

fn path() -> (Vec<View>, Vec<usize>) {
    let eyes: [[f32; 3]; 13] = [
        [-100.0, 1.7, 0.0],
        [-60.0, 1.7, 0.5],
        [-26.0, 1.7, -2.0],
        [0.0, 1.7, -12.0],
        [26.0, 1.7, -2.0],
        [52.0, 1.7, 1.5],
        [60.5, 1.7, -28.0],
        [60.0, 1.7, -66.0],
        [60.0, 14.0, -100.0],
        [20.0, 34.0, -122.0],
        [-52.0, 30.0, -105.0],
        [-120.0, 14.0, -60.0],
        [-120.0, 1.7, -4.0],
    ];
    let n = eyes.len();
    let spline = |s: f32| -> [f32; 3] {
        let s = s.rem_euclid(1.0) * n as f32;
        let i = s.floor() as usize;
        let t = s - i as f32;
        let p = |k: usize| eyes[(i + n + k - 1) % n];
        let (p0, p1, p2, p3) = (p(0), p(1), p(2), p(3));
        [0, 1, 2].map(|c| {
            0.5 * (2.0 * p1[c]
                + (-p0[c] + p2[c]) * t
                + (2.0 * p0[c] - 5.0 * p1[c] + 4.0 * p2[c] - p3[c]) * t * t
                + (-p0[c] + 3.0 * p1[c] - 3.0 * p2[c] + p3[c]) * t * t * t)
        })
    };
    // Equal steps along the loop's length.
    let dense = 40_000;
    let points: Vec<[f32; 3]> = (0..=dense).map(|k| spline(k as f32 / dense as f32)).collect();
    let mut length = vec![0.0f32];
    for k in 1..points.len() {
        let d = [0, 1, 2].map(|c| points[k][c] - points[k - 1][c]);
        length.push(length[k - 1] + (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
    }
    let total = *length.last().expect("a length");
    let at_length = |l: f32| -> f32 {
        let l = l.rem_euclid(total);
        let k = length.partition_point(|&x| x < l).clamp(1, dense);
        let t = (l - length[k - 1]) / (length[k] - length[k - 1]).max(1e-6);
        (k as f32 - 1.0 + t) / dense as f32
    };
    let mut views = Vec::with_capacity(PATH_FRAMES);
    for f in 0..PATH_FRAMES {
        let l = f as f32 / PATH_FRAMES as f32 * total;
        let s = at_length(l);
        let eye = spline(s);
        let ahead = spline(at_length(l + 12.0));
        let ahead = [ahead[0], ahead[1] - 0.4, ahead[2]];
        // Over the roofs the camera looks back at the town's centre.
        let u = s * n as f32;
        let w = smoothstep(7.6, 8.6, u) * (1.0 - smoothstep(10.4, 11.4, u));
        let target = mix(ahead, [0.0, 2.0, 0.0], w);
        views.push(View { eye, target });
    }
    let shots = vec![0, 330, 600, 900, 1250, 1500];
    (views, shots)
}

// ---- meshes -----------------------------------------------------------------------------------

#[derive(Default)]
struct Builder {
    m: MeshData,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-12);
    a.map(|c| c / l)
}

impl Builder {
    fn vertex(&mut self, p: [f32; 3], n: [f32; 3], uv: [f32; 2]) -> u32 {
        self.m.positions.push(p);
        self.m.normals.push(normalize(n));
        self.m.uvs.push(uv);
        (self.m.positions.len() - 1) as u32
    }

    /// A flat quad, corners counter-clockwise seen from outside (bottom-left first).
    fn quad(&mut self, p: [[f32; 3]; 4], uv: [[f32; 2]; 4]) {
        let n = normalize(cross(sub(p[1], p[0]), sub(p[3], p[0])));
        let v: Vec<u32> = (0..4).map(|k| self.vertex(p[k], n, uv[k])).collect();
        self.m.indices.extend_from_slice(&[v[0], v[1], v[2], v[0], v[2], v[3]]);
    }

    fn triangle(&mut self, p: [[f32; 3]; 3], uv: [[f32; 2]; 3]) {
        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let v: Vec<u32> = (0..3).map(|k| self.vertex(p[k], n, uv[k])).collect();
        self.m.indices.extend_from_slice(&v);
    }

    /// An axis-aligned box's sides and top (no bottom), each face's texture coordinates `uv`'s rectangle.
    fn box_(&mut self, lo: [f32; 3], hi: [f32; 3], uv: [f32; 4], bottom: bool) {
        let [x0, y0, z0] = lo;
        let [x1, y1, z1] = hi;
        let r = [[uv[0], uv[3]], [uv[2], uv[3]], [uv[2], uv[1]], [uv[0], uv[1]]];
        self.quad([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], r);
        self.quad([[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]], r);
        self.quad([[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]], r);
        self.quad([[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]], r);
        self.quad([[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]], r);
        if bottom {
            self.quad([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], r);
        }
    }

    /// A surface of revolution about +Y: `profile` (radius, height) from bottom to top, `sides`
    /// round, smooth; u goes once round over `u`, v down the image from `v[0]` (top) to `v[1]` (bottom).
    fn lathe(&mut self, profile: &[(f32, f32)], sides: usize, u: [f32; 2], v: [f32; 2]) {
        let len: Vec<f32> = std::iter::once(0.0)
            .chain(profile.windows(2).scan(0.0, |acc, w| {
                *acc += ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
                Some(*acc)
            }))
            .collect();
        let total = *len.last().expect("a profile");
        let normal2 = |k: usize| {
            let seg = |a: usize, b: usize| {
                let (dr, dy) = (profile[b].0 - profile[a].0, profile[b].1 - profile[a].1);
                let l = (dr * dr + dy * dy).sqrt().max(1e-9);
                (dy / l, -dr / l)
            };
            let (a, b) = match k {
                0 => (seg(0, 1), seg(0, 1)),
                k if k == profile.len() - 1 => (seg(k - 1, k), seg(k - 1, k)),
                k => (seg(k - 1, k), seg(k, k + 1)),
            };
            (a.0 + b.0, a.1 + b.1)
        };
        let base = self.m.positions.len() as u32;
        for (k, &(r, y)) in profile.iter().enumerate() {
            let (nr, ny) = normal2(k);
            for s in 0..=sides {
                let a = s as f32 / sides as f32 * TAU;
                let (sa, ca) = a.sin_cos();
                self.vertex(
                    [r * sa, y, r * ca],
                    [nr * sa, ny, nr * ca],
                    [u[0] + (u[1] - u[0]) * s as f32 / sides as f32, v[1] + (v[0] - v[1]) * len[k] / total],
                );
            }
        }
        let row = (sides + 1) as u32;
        for k in 0..profile.len() as u32 - 1 {
            for s in 0..sides as u32 {
                let (a, b) = (base + k * row + s, base + k * row + s + 1);
                let (c, d) = (b + row, a + row);
                self.m.indices.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
    }

    /// The tangent frames, from each triangle's texture coordinates (glTF's convention).
    fn finish(mut self, name: &str) -> MeshData {
        let n = self.m.positions.len();
        let mut t = vec![[0.0f32; 3]; n];
        let mut b = vec![[0.0f32; 3]; n];
        for tri in self.m.indices.chunks_exact(3) {
            let [i0, i1, i2] = [tri[0], tri[1], tri[2]].map(|i| i as usize);
            let (p0, p1, p2) = (self.m.positions[i0], self.m.positions[i1], self.m.positions[i2]);
            let (w0, w1, w2) = (self.m.uvs[i0], self.m.uvs[i1], self.m.uvs[i2]);
            let (e1, e2) = (sub(p1, p0), sub(p2, p0));
            let (du1, dv1, du2, dv2) = (w1[0] - w0[0], w1[1] - w0[1], w2[0] - w0[0], w2[1] - w0[1]);
            let det = du1 * dv2 - du2 * dv1;
            if det.abs() < 1e-12 {
                continue;
            }
            let r = 1.0 / det;
            let dpdu = [0, 1, 2].map(|c| (e1[c] * dv2 - e2[c] * dv1) * r);
            let dpdv = [0, 1, 2].map(|c| (e2[c] * du1 - e1[c] * du2) * r);
            for i in [i0, i1, i2] {
                for c in 0..3 {
                    t[i][c] += dpdu[c];
                    b[i][c] += dpdv[c];
                }
            }
        }
        self.m.tangents = (0..n)
            .map(|i| {
                let nn = self.m.normals[i];
                let mut tt = sub(t[i], nn.map(|c| c * dot(nn, t[i])));
                if dot(tt, tt) < 1e-12 {
                    tt = cross(if nn[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] }, nn);
                }
                let tt = normalize(tt);
                // The map's +Y is up the image, towards smaller v: against dP/dv.
                let w = if dot(cross(nn, tt), b[i]) > 0.0 { -1.0 } else { 1.0 };
                [tt[0], tt[1], tt[2], w]
            })
            .collect();
        self.m.name = name.to_string();
        self.m
    }
}

/// A 50 m square of ground, 16 × 16 quads, its texture repeating every 4 m.
fn ground() -> MeshData {
    let mut g = Builder::default();
    let cells = 16;
    let step = 50.0 / cells as f32;
    for j in 0..cells {
        for i in 0..cells {
            let (x0, z0) = (-25.0 + step * i as f32, -25.0 + step * j as f32);
            let (x1, z1) = (x0 + step, z0 + step);
            let uv = |x: f32, z: f32| [(x + 25.0) / 4.0, (z + 25.0) / 4.0];
            g.quad(
                [[x0, 0.0, z1], [x1, 0.0, z1], [x1, 0.0, z0], [x0, 0.0, z0]],
                [uv(x0, z1), uv(x1, z1), uv(x1, z0), uv(x0, z0)],
            );
        }
    }
    g.finish("ground")
}

/// A two-storey timber-framed house, 8 × 6 m, gable roof to 9 m, front facing +Z. Walls in the
/// map's left half (8 m across, 9 m up), roof tiles in its right half.
fn house() -> MeshData {
    let mut h = Builder::default();
    let wall = |x: f32, y: f32| [x / 8.0 * 0.5, 1.0 - y / 9.0];
    let (w, d, eave) = (4.0, 3.0, 6.0);
    h.quad([[-w, 0.0, d], [w, 0.0, d], [w, eave, d], [-w, eave, d]], [wall(0.0, 0.0), wall(8.0, 0.0), wall(8.0, 6.0), wall(0.0, 6.0)]);
    h.quad([[w, 0.0, -d], [-w, 0.0, -d], [-w, eave, -d], [w, eave, -d]], [wall(0.0, 0.0), wall(8.0, 0.0), wall(8.0, 6.0), wall(0.0, 6.0)]);
    for side in [1.0f32, -1.0] {
        let x = w * side;
        let (za, zb) = (d * side, -d * side);
        h.quad([[x, 0.0, za], [x, 0.0, zb], [x, eave, zb], [x, eave, za]], [wall(1.0, 0.0), wall(7.0, 0.0), wall(7.0, 6.0), wall(1.0, 6.0)]);
        h.triangle([[x, eave, za], [x, eave, zb], [x, 9.0, 0.0]], [wall(1.0, 6.0), wall(7.0, 6.0), wall(4.0, 9.0)]);
    }
    // Roof: 45° slopes with half a metre's overhang; tiles in u 0.5..1, v along the slope.
    let roof = |x: f32, along: f32| [0.5 + (x + 4.5) / 9.0 * 0.5, along / 4.95];
    let (rx, ez, ey) = (4.5, 3.5, 5.5);
    h.quad([[-rx, ey, ez], [rx, ey, ez], [rx, 9.0, 0.0], [-rx, 9.0, 0.0]], [roof(-rx, 4.95), roof(rx, 4.95), roof(rx, 0.0), roof(-rx, 0.0)]);
    h.quad([[rx, ey, -ez], [-rx, ey, -ez], [-rx, 9.0, 0.0], [rx, 9.0, 0.0]], [roof(-rx, 4.95), roof(rx, 4.95), roof(rx, 0.0), roof(-rx, 0.0)]);
    // Its underside, seen from the street under the eaves (plaster).
    let under = [wall(0.2, 8.6), wall(0.8, 8.6), wall(0.8, 8.9), wall(0.2, 8.9)];
    h.quad([[rx, ey, ez], [-rx, ey, ez], [-rx, 9.0, 0.0], [rx, 9.0, 0.0]], under);
    h.quad([[-rx, ey, -ez], [rx, ey, -ez], [rx, 9.0, 0.0], [-rx, 9.0, 0.0]], under);
    // A chimney through the back slope.
    h.box_([1.6, 6.5, -1.8], [2.4, 10.2, -1.0], [0.0, 1.0 - 2.4 / 9.0, 0.1, 1.0 - 0.5 / 9.0], false);
    h.finish("house")
}

/// A round stone tower 4 m in radius and 14 m tall under a slate cone: walls in the map's top
/// 60 %, the roof below.
fn tower() -> MeshData {
    let mut t = Builder::default();
    t.lathe(&[(4.0, 0.0), (4.0, 4.7), (3.95, 9.4), (3.9, 14.0)], 32, [0.0, 3.14], [0.0, 0.6]);
    t.lathe(&[(3.9, 14.0), (3.9, 14.6), (4.7, 14.6)], 32, [0.0, 1.0], [0.6, 0.64]);
    t.lathe(&[(4.7, 14.6), (3.0, 17.4), (1.2, 20.6), (0.0, 22.5)], 32, [0.0, 3.0], [0.64, 1.0]);
    t.finish("tower")
}

/// A 1 m crate.
fn crate_box() -> MeshData {
    let mut c = Builder::default();
    c.box_([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5], [0.0, 0.0, 1.0, 1.0], true);
    c.finish("crate")
}

/// A 1.2 m barrel, staves round u, hoops across v.
fn barrel() -> MeshData {
    let mut b = Builder::default();
    let profile: Vec<(f32, f32)> =
        (0..=12).map(|k| k as f32 / 12.0 * 1.2).map(|y| (0.4 + 0.07 * (PI * y / 1.2).sin(), y)).collect();
    b.lathe(&profile, 24, [0.0, 1.0], [0.0, 1.0]);
    // Its lid: a fan of planks.
    let c = b.vertex([0.0, 1.2, 0.0], [0.0, 1.0, 0.0], [0.5, 0.5]);
    let ring: Vec<u32> = (0..=24)
        .map(|s| {
            let a = s as f32 / 24.0 * TAU;
            b.vertex([0.4 * a.sin(), 1.2, 0.4 * a.cos()], [0.0, 1.0, 0.0], [0.5 + 0.45 * a.sin(), 0.5 + 0.45 * a.cos()])
        })
        .collect();
    for s in 0..24 {
        b.m.indices.extend_from_slice(&[c, ring[s], ring[s + 1]]);
    }
    b.finish("barrel")
}

/// A boulder: an icosphere's third subdivision, dented by noise and squashed, its texture
/// projected along each face's main axis.
fn rock() -> MeshData {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut verts: Vec<[f32; 3]> = [
        [-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0],
        [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t],
        [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0],
    ]
    .map(normalize)
    .to_vec();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    for _ in 0..3 {
        let mut mid = std::collections::HashMap::new();
        let mut next = Vec::new();
        for f in &faces {
            let mut m = |a: u32, b: u32| -> u32 {
                *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let p = normalize([0, 1, 2].map(|c| verts[a as usize][c] + verts[b as usize][c]));
                    verts.push(p);
                    (verts.len() - 1) as u32
                })
            };
            let (ab, bc, ca) = (m(f[0], f[1]), m(f[1], f[2]), m(f[2], f[0]));
            next.extend_from_slice(&[[f[0], ab, ca], [f[1], bc, ab], [f[2], ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    let dent = |p: [f32; 3]| {
        let n = |s: f32, seed: u32| noise(p[0] * s + 7.3 + p[2] * 0.5, p[1] * s + p[2] * s * 0.7 + 3.1, 1 << 20, seed);
        0.78 + 0.28 * n(1.6, 11) + 0.12 * n(3.7, 12)
    };
    let pos: Vec<[f32; 3]> = verts.iter().map(|&p| {
        let r = dent(p);
        [p[0] * r, p[1] * r * 0.7 + 0.35, p[2] * r]
    }).collect();
    let mut normals = vec![[0.0f32; 3]; pos.len()];
    for f in &faces {
        let n = cross(sub(pos[f[1] as usize], pos[f[0] as usize]), sub(pos[f[2] as usize], pos[f[0] as usize]));
        for &i in f {
            for c in 0..3 {
                normals[i as usize][c] += n[c];
            }
        }
    }
    let mut r = Builder::default();
    for f in &faces {
        let fnorm = cross(sub(pos[f[1] as usize], pos[f[0] as usize]), sub(pos[f[2] as usize], pos[f[0] as usize]));
        let axis = (0..3).max_by(|&a, &b| fnorm[a].abs().total_cmp(&fnorm[b].abs())).expect("an axis");
        let (ua, va) = match axis {
            0 => (2, 1),
            1 => (0, 2),
            _ => (0, 1),
        };
        let ids: Vec<u32> = f
            .iter()
            .map(|&i| {
                let p = pos[i as usize];
                r.vertex(p, normals[i as usize], [p[ua] * 0.35 + 0.5, -p[va] * 0.35 + 0.5])
            })
            .collect();
        r.m.indices.extend_from_slice(&ids);
    }
    r.finish("rock")
}

/// A standing figure 1.78 m tall, turned about its axis: trousers, a belted tunic, a head.
fn figure() -> MeshData {
    let mut f = Builder::default();
    let profile = [
        (0.0, 0.0), (0.15, 0.02), (0.13, 0.12), (0.14, 0.45), (0.16, 0.8), (0.19, 0.95), (0.21, 1.12),
        (0.23, 1.3), (0.22, 1.42), (0.12, 1.48), (0.06, 1.5), (0.07, 1.54), (0.1, 1.58), (0.11, 1.66),
        (0.095, 1.73), (0.05, 1.77), (0.0, 1.78),
    ];
    // v by height, not along the profile, so the map's bands sit at heights.
    let base = f.m.positions.len();
    f.lathe(&profile, 20, [0.0, 1.0], [0.0, 1.0]);
    for (k, &(_, y)) in profile.iter().enumerate() {
        for s in 0..=20 {
            f.m.uvs[base + k * 21 + s][1] = 1.0 - y / 1.8;
        }
    }
    f.finish("figure")
}

/// An iron lamp post 3.4 m tall with a glass lantern on it: iron in the map's top half, the
/// lantern's glass below.
fn lamp() -> MeshData {
    let mut l = Builder::default();
    l.lathe(&[(0.0, 0.0), (0.16, 0.0), (0.14, 0.25), (0.07, 0.35), (0.06, 3.2), (0.1, 3.35), (0.1, 3.4)], 10, [0.0, 1.0], [0.0, 0.5]);
    l.box_([-0.17, 3.4, -0.17], [0.17, 3.85, 0.17], [0.05, 0.55, 0.95, 0.95], false);
    l.lathe(&[(0.27, 3.85), (0.0, 4.1)], 4, [0.0, 1.0], [0.0, 0.1]);
    l.finish("lamp")
}

// ---- maps -------------------------------------------------------------------------------------

fn texel(albedo: [f32; 3], height: f32, rough: f32, metal: f32, occlusion: f32) -> Texel {
    Texel { albedo, height, rough, metal, occlusion }
}

/// Cobblestones set in mortar, 4 m a tile (24 stones across).
fn paint_cobbles(u: f32, v: f32) -> Texel {
    let (f1, f2, id) = cells(u, v, 24, 3);
    let edge = f2 - f1;
    let stone = smoothstep(0.03, 0.16, edge);
    let tone = (id >> 8) as f32 / (1u32 << 24) as f32;
    let grain = fbm(u, v, 64, 3, 5);
    let base = mix(rgb(112, 104, 96), rgb(150, 138, 120), tone);
    let base = mix(base, rgb(96, 100, 104), ((id >> 4) & 15) as f32 / 15.0 * 0.5);
    let base = scale(base, 0.8 + 0.4 * grain);
    let mortar = scale(rgb(74, 68, 60), 0.8 + 0.4 * fbm(u, v, 128, 2, 9));
    let dirt = fbm(u, v, 8, 4, 21);
    let albedo = mix(mix(mortar, base, stone), rgb(80, 70, 55), smoothstep(0.55, 0.8, dirt) * 0.5);
    let height = stone * (0.55 + 0.45 * (1.0 - f1).clamp(0.0, 1.0)) + 0.08 * grain;
    texel(albedo, height, 0.95 - 0.3 * stone + 0.1 * grain, 0.0, 0.55 + 0.45 * stone)
}

/// Plaster between timbers, windows and a door (left half: 8 m × 9 m of wall); roof tiles (right half).
fn paint_house(u: f32, v: f32) -> Texel {
    if u >= 0.5 {
        let (x, a) = ((u - 0.5) * 2.0 * 9.0, v * 4.95);
        let row = (a / 0.3).floor();
        let shift = if row as i32 % 2 == 0 { 0.0 } else { 0.125 };
        let col = ((x + shift) / 0.25).floor();
        let (fx, fa) = ((x + shift) / 0.25 - col, a / 0.3 - row);
        let tone = maps::cell_hash(col as i32, row as i32, 7);
        let gap = smoothstep(0.0, 0.06, fx) * smoothstep(1.0, 0.94, fx);
        let albedo = scale(mix(rgb(150, 62, 42), rgb(120, 70, 50), tone), 0.75 + 0.35 * fbm(u, v, 32, 3, 8));
        let height = (fa * 0.8 + 0.2) * gap;
        return texel(scale(albedo, 0.5 + 0.5 * gap), height, 0.75 + 0.15 * tone, 0.0, 0.5 + 0.5 * gap * fa.sqrt());
    }
    let (x, y) = (u * 2.0 * 8.0, (1.0 - v) * 9.0);
    let near = |c: f32, r: f32, p: f32| (p - c).abs() < r;
    let stain = fbm(u, v, 16, 4, 31);
    let plaster = scale(mix(rgb(214, 200, 172), rgb(190, 176, 150), stain), 0.9 + 0.1 * fbm(u, v, 128, 2, 4));
    let plaster = mix(plaster, rgb(140, 128, 110), smoothstep(1.2, 0.0, y) * 0.5);
    let timber = scale(rgb(78, 52, 34), 0.8 + 0.4 * fbm(u * 0.2, v * 3.0, 64, 3, 17));
    let beam = [0.32, 3.0, 5.9].iter().any(|&b| near(b, 0.13, y)) || [0.15, 2.7, 5.3, 7.85].iter().any(|&b| near(b, 0.14, x));
    let door = near(4.0, 0.6, x) && y < 2.4;
    let window = [1.4, 6.6].iter().any(|&c| near(c, 0.55, x)) && (near(1.65, 0.65, y) || near(4.45, 0.65, y))
        || near(4.0, 0.55, x) && near(4.45, 0.65, y);
    if door {
        let plank = ((x - 3.4) / 0.2).fract();
        return texel(scale(rgb(92, 60, 36), 0.7 + 0.3 * plank), 0.3 + 0.1 * plank, 0.7, 0.0, 0.7);
    }
    if window {
        let frame = [1.4, 4.0, 6.6].iter().any(|&c| near(c, 0.04, x)) || [1.65, 4.45].iter().any(|&c| near(c, 0.04, y));
        if frame {
            return texel(timber, 0.45, 0.7, 0.0, 0.8);
        }
        return texel(rgb(40, 48, 58), 0.2, 0.08, 0.0, 0.6);
    }
    if beam {
        return texel(timber, 0.7, 0.8, 0.0, 1.0);
    }
    texel(plaster, 0.5 + 0.1 * fbm(u, v, 64, 3, 2), 0.9, 0.0, 0.92)
}

/// Coursed stone (top 60 %: walls), a lead flashing, slate scales (the rest: the cone).
fn paint_tower(u: f32, v: f32) -> Texel {
    if v < 0.6 {
        let (x, y) = (u * 8.0, v / 0.6 * 14.0);
        let row = (y / 0.5).floor();
        let shift = maps::cell_hash(row as i32, 0, 3) * 1.0;
        let col = ((x + shift) / 1.0).floor();
        let (fx, fy) = ((x + shift) - col, y / 0.5 - row);
        let tone = maps::cell_hash(col as i32, row as i32, 5);
        let block = smoothstep(0.0, 0.05, fx) * smoothstep(1.0, 0.95, fx) * smoothstep(0.0, 0.1, fy) * smoothstep(1.0, 0.9, fy);
        let grain = fbm(u, v, 96, 3, 6);
        let albedo = scale(mix(rgb(150, 142, 128), rgb(118, 112, 104), tone), 0.75 + 0.4 * grain);
        let albedo = mix(rgb(80, 76, 70), albedo, block);
        return texel(albedo, block * (0.7 + 0.3 * grain), 0.85, 0.0, 0.6 + 0.4 * block);
    }
    if v < 0.64 {
        return texel(rgb(96, 100, 104), 0.5, 0.45, 0.6, 0.9);
    }
    let (x, a) = (u * 8.0, (v - 0.64) / 0.36 * 9.0);
    let row = (a / 0.25).floor();
    let shift = if row as i32 % 2 == 0 { 0.0 } else { 0.15 };
    let col = ((x + shift) / 0.3).floor();
    let (fx, fa) = ((x + shift) / 0.3 - col, a / 0.25 - row);
    let tone = maps::cell_hash(col as i32, row as i32, 13);
    let round = 1.0 - ((fx - 0.5) * 2.0).powi(2) * fa.powi(2);
    let albedo = scale(mix(rgb(70, 78, 90), rgb(52, 58, 66), tone), 0.8 + 0.3 * fbm(u, v, 64, 2, 7));
    texel(albedo, fa * 0.7 * round, 0.55 + 0.2 * tone, 0.0, 0.55 + 0.45 * fa)
}

/// Planks in a frame.
fn paint_crate(u: f32, v: f32) -> Texel {
    let frame = u < 0.1 || u > 0.9 || v < 0.1 || v > 0.9;
    let grain = fbm(u * 0.25, v * 4.0, 16, 4, 41);
    let wood = scale(mix(rgb(170, 128, 82), rgb(128, 90, 56), grain), 0.85 + 0.2 * fbm(u, v, 128, 2, 2));
    if frame {
        let nail = [0.05, 0.95].iter().any(|&c| (u - c).abs() < 0.015) && [0.05, 0.95].iter().any(|&c| (v - c).abs() < 0.015);
        if nail {
            return texel(rgb(60, 60, 62), 0.9, 0.4, 1.0, 1.0);
        }
        return texel(scale(wood, 0.7), 0.75, 0.8, 0.0, 1.0);
    }
    let plank = ((v - 0.1) / 0.2).fract();
    let gap = smoothstep(0.0, 0.05, plank) * smoothstep(1.0, 0.95, plank);
    texel(scale(wood, 0.55 + 0.45 * gap), 0.4 * gap + 0.05 * grain, 0.8, 0.0, 0.6 + 0.4 * gap)
}

/// Staves round u, iron hoops across v.
fn paint_barrel(u: f32, v: f32) -> Texel {
    let hoop = [0.1, 0.9, 0.35, 0.65].iter().any(|&c| (v - c).abs() < 0.03);
    if hoop {
        let rust = fbm(u, v, 32, 3, 51);
        return texel(mix(rgb(52, 52, 54), rgb(110, 60, 34), smoothstep(0.5, 0.8, rust)), 0.9, 0.35 + 0.5 * rust, 1.0 - rust * 0.8, 1.0);
    }
    let stave = (u * 24.0).fract();
    let gap = smoothstep(0.0, 0.05, stave) * smoothstep(1.0, 0.95, stave);
    let grain = fbm(u * 8.0, v * 0.5, 8, 4, 43);
    let tone = maps::cell_hash((u * 24.0).floor() as i32, 0, 44);
    let wood = scale(mix(rgb(132, 88, 52), rgb(100, 66, 40), grain * 0.7 + tone * 0.3), 0.6 + 0.4 * gap);
    texel(wood, 0.5 * gap, 0.75, 0.0, 0.65 + 0.35 * gap)
}

/// Weathered stone with lichen.
fn paint_rock(u: f32, v: f32) -> Texel {
    let h = fbm(u, v, 8, 6, 61);
    let crack = smoothstep(0.02, 0.0, (fbm(u, v, 4, 4, 62) - 0.5).abs());
    let lichen = smoothstep(0.58, 0.7, fbm(u, v, 12, 4, 63));
    let stone = scale(mix(rgb(128, 124, 116), rgb(94, 92, 88), h), 0.8 + 0.3 * fbm(u, v, 128, 2, 64));
    let albedo = mix(mix(stone, rgb(150, 156, 90), lichen * 0.7), rgb(40, 38, 36), crack * 0.7);
    texel(albedo, h - 0.3 * crack, 0.85 + 0.1 * lichen, 0.0, 1.0 - 0.5 * crack)
}

/// Bands by height (v = 1 − y / 1.8 m): boots, trousers, belt, tunic, skin, hair.
fn paint_figure(u: f32, v: f32) -> Texel {
    let y = (1.0 - v) * 1.8;
    let weave = noise(u * 400.0, v * 600.0, 400, 71) * 0.15;
    let cloth = |c: [f32; 3]| texel(scale(c, 0.85 + weave + 0.2 * fbm(u, v, 16, 3, 72)), 0.4 + weave, 0.9, 0.0, 0.9);
    match y {
        y if y < 0.14 => texel(rgb(46, 34, 26), 0.5, 0.6, 0.0, 0.8),
        y if y < 0.86 => cloth(rgb(70, 66, 80)),
        y if y < 0.93 => texel(rgb(90, 58, 36), 0.6, 0.55, 0.0, 0.85),
        y if y < 1.47 => cloth(rgb(150, 48, 40)),
        y if y < 1.68 => texel(rgb(196, 148, 118), 0.5, 0.5, 0.0, 1.0),
        _ => texel(scale(rgb(42, 30, 24), 0.8 + 0.4 * noise(u * 200.0, v * 40.0, 200, 73)), 0.5, 0.6, 0.0, 0.9),
    }
}

/// Iron (top half: the post), warm glass and its leading (bottom half: the lantern).
fn paint_lamp(u: f32, v: f32) -> Texel {
    if v < 0.5 {
        let rust = fbm(u, v, 16, 4, 81);
        let r = smoothstep(0.55, 0.75, rust);
        return texel(mix(rgb(40, 40, 42), rgb(96, 56, 32), r), 0.5 + 0.2 * rust, 0.4 + 0.5 * r, 1.0 - 0.9 * r, 1.0);
    }
    let lead = (u * 4.0).fract() < 0.08 || ((v - 0.5) * 6.0).fract() < 0.08;
    if lead {
        return texel(rgb(36, 36, 38), 0.8, 0.5, 1.0, 1.0);
    }
    texel(rgb(236, 206, 140), 0.3, 0.15, 0.0, 1.0)
}
