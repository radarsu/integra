//! The frame arena's scene: what every engine draws, the same in each.
//!
//! `count` objects (a cube or a sphere each, one of [`PALETTE`]'s colours) stand on a jittered
//! grid over a square field of side [`Scene::side`] metres, centred on the origin, Y up. Each
//! spins about an axis of its own and bobs; the camera circles the field looking at its centre.
//! What moves is set by the [`Motion`] a run plays:
//!
//! - `static`: nothing moves (objects and camera at `t = 0`);
//! - `orbit`: the camera circles, the objects stand (`t = 0` for them);
//! - `dynamic`: both, every object's transform new every frame;
//! - `churn`: `dynamic`, and every frame [`churned`] objects are removed and made again (the same
//!   object, so the picture is unchanged): spawning and despawning, as a game's bullets, pickups and
//!   effects do.
//!
//! Everything is a pure function of the object and `t` (seconds since the measured run began), so
//! each engine computes the same transforms in its own idiom and the work per frame does not
//! depend on the frame rate. The scene's JSON ([`Scene::to_json`], `frame-scene` prints it) carries
//! the objects and the meshes for the JavaScript sides; the formulas they port are [`pose`] and
//! [`camera`], checked against [`Scene::probe`].
//!
//! Meshes: [`cube`] (24 vertices, 12 triangles, flat normals) and [`sphere`] (an icosphere of two
//! subdivisions: 162 vertices, 320 triangles, smooth normals), both of unit size (the cube's side,
//! the sphere's diameter) about their centre. Every engine draws exactly these vertices.

use serde_json::{Value, json};

/// The objects' colours, linear RGB.
pub const PALETTE: [[f32; 3]; 8] = [
    [0.80, 0.18, 0.12],
    [0.90, 0.55, 0.10],
    [0.85, 0.80, 0.20],
    [0.25, 0.65, 0.20],
    [0.15, 0.55, 0.65],
    [0.18, 0.28, 0.80],
    [0.55, 0.25, 0.70],
    [0.75, 0.75, 0.72],
];

/// Metres between neighbouring grid points.
pub const SPACING: f32 = 2.5;
/// How far an object's bob reaches up and down, metres.
pub const BOB: f32 = 0.25;
/// How fast every object bobs, radians per second (each from its own phase).
pub const BOB_RATE: f32 = 1.7;
/// How fast the camera circles the field, radians per second.
pub const ORBIT_RATE: f32 = 0.15;
/// The camera's vertical field of view, radians (60°).
pub const FOV_Y: f32 = std::f32::consts::FRAC_PI_3;
pub const NEAR: f32 = 0.1;
/// The sun's light travels along this (unit), towards the ground.
pub const SUN_DIRECTION: [f32; 3] = [-0.37139067, -0.92847669, -0.27854301];
/// The clear colour behind everything, linear RGB.
pub const BACKGROUND: [f32; 3] = [0.42, 0.55, 0.72];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    Static,
    Orbit,
    Dynamic,
    Churn,
}

impl Motion {
    pub const ALL: [Motion; 4] = [Motion::Static, Motion::Orbit, Motion::Dynamic, Motion::Churn];

    pub fn name(self) -> &'static str {
        match self {
            Motion::Static => "static",
            Motion::Orbit => "orbit",
            Motion::Dynamic => "dynamic",
            Motion::Churn => "churn",
        }
    }

    pub fn parse(name: &str) -> Option<Motion> {
        Motion::ALL.into_iter().find(|m| m.name() == name)
    }

    /// Whether the objects move (their time runs).
    pub fn objects_move(self) -> bool {
        matches!(self, Motion::Dynamic | Motion::Churn)
    }

    /// Whether the camera circles.
    pub fn camera_moves(self) -> bool {
        !matches!(self, Motion::Static)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cube = 0,
    Sphere = 1,
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub kind: Kind,
    /// Into [`PALETTE`].
    pub color: u8,
    /// Its centre at rest (before its bob).
    pub position: [f32; 3],
    /// Uniform scale of the unit mesh, 0.5..1.5.
    pub scale: f32,
    /// The unit axis it spins about.
    pub axis: [f32; 3],
    /// Radians per second, either way.
    pub spin: f32,
    /// Radians: its spin's angle at `t = 0` and its bob's phase.
    pub phase: f32,
}

pub struct Scene {
    pub objects: Vec<Object>,
    /// The field's side, metres (the grid's points span it).
    pub side: f32,
}

/// A small, exact generator (SplitMix64): the scene is the same on every machine and target.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in 0..1.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

impl Scene {
    pub fn generate(count: usize) -> Scene {
        let mut rng = Rng(0x1A7E_6A5E_F4A3_E000 ^ count as u64);
        let columns = (count as f32).sqrt().ceil() as usize;
        let side = columns as f32 * SPACING;
        let origin = -side / 2.0 + SPACING / 2.0;
        let objects = (0..count)
            .map(|i| {
                let (row, column) = (i / columns, i % columns);
                let scale = rng.range(0.5, 1.5);
                let x = origin + column as f32 * SPACING + rng.range(-0.5, 0.5);
                let z = origin + row as f32 * SPACING + rng.range(-0.5, 0.5);
                let kind = if rng.unit() < 0.5 { Kind::Cube } else { Kind::Sphere };
                let color = (rng.next() % PALETTE.len() as u64) as u8;
                let axis = loop {
                    let v = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
                    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if (0.1..=1.0).contains(&len) {
                        break [v[0] / len, v[1] / len, v[2] / len];
                    }
                };
                let spin = rng.range(0.5, 2.0) * if rng.unit() < 0.5 { -1.0 } else { 1.0 };
                let phase = rng.range(0.0, std::f32::consts::TAU);
                Object { kind, color, position: [x, scale * 0.5 + BOB, z], scale, axis, spin, phase }
            })
            .collect();
        Scene { objects, side }
    }

    /// The scene for the JavaScript sides: its objects as flat arrays (index `i` of each is object
    /// `i`), the meshes, the palette and the constants, and [`Scene::probe`] to check a port of
    /// [`pose`] and [`camera`] against.
    pub fn to_json(&self) -> Value {
        let o = &self.objects;
        let mesh = |m: Mesh| json!({ "positions": m.positions.concat(), "normals": m.normals.concat(), "indices": m.indices });
        json!({
            "count": o.len(),
            "side": self.side,
            "kind": o.iter().map(|o| o.kind as u8).collect::<Vec<_>>(),
            "color": o.iter().map(|o| o.color).collect::<Vec<_>>(),
            "position": o.iter().flat_map(|o| o.position).collect::<Vec<_>>(),
            "scale": o.iter().map(|o| o.scale).collect::<Vec<_>>(),
            "axis": o.iter().flat_map(|o| o.axis).collect::<Vec<_>>(),
            "spin": o.iter().map(|o| o.spin).collect::<Vec<_>>(),
            "phase": o.iter().map(|o| o.phase).collect::<Vec<_>>(),
            "meshes": { "cube": mesh(cube()), "sphere": mesh(sphere()) },
            "palette": PALETTE,
            "constants": {
                "bob": BOB, "bob_rate": BOB_RATE, "orbit_rate": ORBIT_RATE, "fov_y": FOV_Y, "near": NEAR,
                "sun_direction": SUN_DIRECTION, "background": BACKGROUND,
            },
            "probe": self.probe(),
        })
    }

    /// Known answers for a port to match: three objects' transforms and the camera, for each
    /// motion, at `t = 1.25` and frame 7.
    pub fn probe(&self) -> Value {
        let (t, frame) = (1.25, 7);
        let picks = [0, self.objects.len() / 2, self.objects.len() - 1];
        let motions: Vec<Value> = Motion::ALL
            .into_iter()
            .map(|motion| {
                let objects: Vec<Value> = picks
                    .iter()
                    .map(|&i| json!({ "index": i, "transform": transform(&self.objects[i], motion, t) }))
                    .collect();
                let view = camera(self, motion, t);
                json!({
                    "motion": motion.name(),
                    "objects": objects,
                    "camera": { "eye": view.eye, "target": view.target, "far": view.far },
                    "churned": churned(self.objects.len(), motion, frame),
                })
            })
            .collect();
        json!({ "t": t, "frame": frame, "motions": motions })
    }

    /// Triangles drawn when every object is in view.
    pub fn triangles(&self) -> usize {
        let (cube, sphere) = (cube().indices.len() / 3, sphere().indices.len() / 3);
        self.objects.iter().map(|o| if o.kind == Kind::Cube { cube } else { sphere }).sum()
    }
}

// The Windows GNU runtime's three trigonometric calls cost more than a millisecond
// per 16k poses. Both native engines use the same reduced pair for ordinary angles.
#[inline]
fn pose_sin_cos(angle: f32) -> (f32, f32) {
    #[cfg(all(target_os = "windows", target_env = "gnu"))]
    if angle.abs() < 262_144.0 {
        return integra_math::trig::sin_cos_reduced_f32(angle);
    }
    angle.sin_cos()
}

/// An object's translation and rotation (a unit quaternion, `[x, y, z, w]`) at `t` seconds:
/// spun by `spin · t + phase` about its axis, raised by `BOB · sin(BOB_RATE · t + phase)`. With a
/// motion whose objects stand, `t` is 0 for them.
pub fn pose(o: &Object, motion: Motion, t: f32) -> ([f32; 3], [f32; 4]) {
    let t = if motion.objects_move() { t } else { 0.0 };
    let angle = o.spin * t + o.phase;
    let (s, c) = pose_sin_cos(angle * 0.5);
    let rotation = [o.axis[0] * s, o.axis[1] * s, o.axis[2] * s, c];
    let lift = BOB * pose_sin_cos(BOB_RATE * t + o.phase).0;
    ([o.position[0], o.position[1] + lift, o.position[2]], rotation)
}

/// Its mesh → world matrix at `t`, column-major: translate · rotate · scale.
pub fn transform(o: &Object, motion: Motion, t: f32) -> [[f32; 4]; 4] {
    let (p, [x, y, z, w]) = pose(o, motion, t);
    let s = o.scale;
    [
        [(1.0 - 2.0 * (y * y + z * z)) * s, 2.0 * (x * y + z * w) * s, 2.0 * (x * z - y * w) * s, 0.0],
        [2.0 * (x * y - z * w) * s, (1.0 - 2.0 * (x * x + z * z)) * s, 2.0 * (y * z + x * w) * s, 0.0],
        [2.0 * (x * z + y * w) * s, 2.0 * (y * z - x * w) * s, (1.0 - 2.0 * (x * x + y * y)) * s, 0.0],
        [p[0], p[1], p[2], 1.0],
    ]
}

pub struct View {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    /// Vertical, radians ([`FOV_Y`]).
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
}

/// The camera at `t`: on a circle of radius `0.55 · side` at height `0.3 · side`, starting at 45°
/// and turning at [`ORBIT_RATE`], looking at the field's centre: part of the field is out of view, and which part changes as it
/// circles, so culling has work in every frame.
pub fn camera(scene: &Scene, motion: Motion, t: f32) -> View {
    let t = if motion.camera_moves() { t } else { 0.0 };
    let angle = std::f32::consts::FRAC_PI_4 + ORBIT_RATE * t;
    let radius = 0.55 * scene.side;
    View {
        eye: [radius * angle.cos(), 0.3 * scene.side, radius * angle.sin()],
        target: [0.0, 0.0, 0.0],
        fov_y: FOV_Y,
        near: NEAR,
        far: 4.0 * scene.side,
    }
}

/// The objects removed and made again in frame `frame` (0 the first measured frame) of a `churn`
/// run: `count / 64` of them a frame, in a window moving through the objects (wrapping), so each is
/// made again every 64 frames. Empty for other motions. As `[start, len]`: objects `start`,
/// `start + 1`, … `start + len - 1`, modulo `count`.
pub fn churned(count: usize, motion: Motion, frame: u64) -> [usize; 2] {
    if motion != Motion::Churn {
        return [0, 0];
    }
    let len = (count / 64).max(1);
    [((frame as usize % 64) * len) % count, len]
}

pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Counter-clockwise front faces.
    pub indices: Vec<u32>,
}

/// A unit cube about the origin: 24 vertices (4 a face, flat normals), 12 triangles.
pub fn cube() -> Mesh {
    let mut mesh = Mesh { positions: Vec::new(), normals: Vec::new(), indices: Vec::new() };
    // (normal, u, v) per face with u × v = normal, so (0,1,2) (0,2,3) wind counter-clockwise.
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    for (n, u, v) in faces {
        let base = mesh.positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            mesh.positions.push(std::array::from_fn(|k| 0.5 * (n[k] + a * u[k] + b * v[k])));
            mesh.normals.push(n);
        }
        mesh.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh
}

/// An icosphere of diameter 1 about the origin, two subdivisions: 162 vertices, 320 triangles,
/// smooth normals.
pub fn sphere() -> Mesh {
    let g = (1.0 + 5f32.sqrt()) / 2.0;
    let mut points: Vec<[f32; 3]> = [
        [-1.0, g, 0.0],
        [1.0, g, 0.0],
        [-1.0, -g, 0.0],
        [1.0, -g, 0.0],
        [0.0, -1.0, g],
        [0.0, 1.0, g],
        [0.0, -1.0, -g],
        [0.0, 1.0, -g],
        [g, 0.0, -1.0],
        [g, 0.0, 1.0],
        [-g, 0.0, -1.0],
        [-g, 0.0, 1.0],
    ]
    .into_iter()
    .map(normalize)
    .collect();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11],
        [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9],
        [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    for _ in 0..2 {
        let mut middles = std::collections::HashMap::new();
        let mut middle = |a: u32, b: u32, points: &mut Vec<[f32; 3]>| -> u32 {
            *middles.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let (p, q) = (points[a as usize], points[b as usize]);
                points.push(normalize([p[0] + q[0], p[1] + q[1], p[2] + q[2]]));
                points.len() as u32 - 1
            })
        };
        faces = faces
            .iter()
            .flat_map(|&[a, b, c]| {
                let (ab, bc, ca) = (middle(a, b, &mut points), middle(b, c, &mut points), middle(c, a, &mut points));
                [[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]
            })
            .collect();
    }
    Mesh {
        positions: points.iter().map(|p| [p[0] * 0.5, p[1] * 0.5, p[2] * 0.5]).collect(),
        normals: points,
        indices: faces.concat(),
    }
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meshes_have_their_sizes_and_wind_outwards() {
        for (mesh, vertices, triangles) in [(cube(), 24, 12), (sphere(), 162, 320)] {
            assert_eq!(mesh.positions.len(), vertices);
            assert_eq!(mesh.indices.len() / 3, triangles);
            for t in mesh.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
                let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let centre = [a[0] + b[0] + c[0], a[1] + b[1] + c[1], a[2] + b[2] + c[2]];
                assert!(n[0] * centre[0] + n[1] * centre[1] + n[2] * centre[2] > 0.0, "a face winds inwards");
            }
        }
    }

    #[test]
    fn the_scene_is_the_same_every_time() {
        let (a, b) = (Scene::generate(16_384), Scene::generate(16_384));
        assert_eq!(a.to_json(), b.to_json());
        assert_eq!(a.objects.len(), 16_384);
        assert_eq!(a.side, 128.0 * SPACING);
    }

    #[test]
    fn pose_angles_agree_with_double_precision() {
        let check = |x: f32| {
            let (s, c) = pose_sin_cos(x);
            let (expected_s, expected_c) = f64::from(x).sin_cos();
            assert!((s - expected_s as f32).abs() <= f32::EPSILON, "sin({x}) = {s}");
            assert!((c - expected_c as f32).abs() <= f32::EPSILON, "cos({x}) = {c}");
        };
        for o in Scene::generate(1024).objects {
            for t in [0.0, 3.7, 15.0, 3600.0, 150_000.0] {
                check((o.spin * t + o.phase) * 0.5);
                check(BOB_RATE * t + o.phase);
            }
        }
        for x in [262_144.0_f32.next_down(), 262_144.0, 300_000.0] {
            check(x);
            check(-x);
        }
    }

    #[test]
    fn transforms_keep_scale_and_bob_within_reach() {
        let scene = Scene::generate(1000);
        for o in &scene.objects {
            let m = transform(o, Motion::Dynamic, 3.7);
            let column = (m[0][0] * m[0][0] + m[0][1] * m[0][1] + m[0][2] * m[0][2]).sqrt();
            assert!((column - o.scale).abs() < 1e-4);
            assert!((m[3][1] - o.position[1]).abs() <= BOB + 1e-5);
        }
    }

    #[test]
    fn churn_visits_every_object_every_64_frames() {
        let mut seen = vec![0; 16_384];
        for frame in 0..64 {
            let [start, len] = churned(16_384, Motion::Churn, frame);
            for k in 0..len {
                seen[(start + k) % 16_384] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n == 1));
    }
}
