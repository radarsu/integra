//! The renderer's per-frame CPU work that every engine has: deciding which instances a camera
//! can see (frustum culling), alone and with the sun's shadow cascades (each view a frame culls
//! for), ordering this frame's transparent sprites back to front, and assigning a lantern-lit
//! town's lights to the clusters over the view (clustered lighting).
//!
//! They run on scenes built here: scattered trees, rocks and bushes over the game's 257 m map
//! and bursts of fire, smoke and sparks in front of the camera (from [`Rng`]), and the rows of
//! lamps, windows and doorways of the light budgets' town ([`lamps`]). The competitors get the
//! very same instances, particles and lights (as JSON through [`fixture_json`] in the web arena,
//! directly in the native one), and each builds its own frustum from the same camera in its own
//! convention.

use std::f32::consts::TAU;

use integra_render::{
    Buckets, Camera, Frustum, InstanceSet, LightGrid, MeshInstance, MeshView, Particle, PointLight, Sprite, ViewCull,
    ViewPlan, back_to_front, cull_instances, frustum_planes, instance_sphere, shadowed_views, view_ranges,
};
use serde_json::{Value, json};

use crate::{Agree, Case, Rng, Workload, param};

/// Scattered instances for `render.cull`, particles for `render.particles` (the fixtures have these).
pub const INSTANCES: usize = 20_000;
pub const PARTICLES: usize = 5_000;

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "render.cull",
            title: "which of 20k scattered trees, rocks and bushes the camera sees (frustum against bounding volumes)",
            mechanism: "integra-render frustum_planes + cull_instances (StaticMeshes::prepare, camera view)",
            params: json!({ "instances": INSTANCES }),
            // Bevy's own visibility check is a sphere and then an oriented box test against the
            // mesh's AABB, with no margin for wind sway, so it keeps a few percent fewer than the
            // engines that test integra's sphere (three.js and PlayCanvas agree with it exactly).
            agree: Agree::Relative(0.05),
            integra: |p| Box::new(Cull::new(param(p, "instances"))),
        },
        Case {
            id: "render.cull_shadowed",
            title: "the same 20k props culled for a frame with sun shadows: the camera and 4 cascades at once, each seen instance stored once",
            mechanism: "integra-render ViewCull::cull + view_ranges (StaticMeshes::prepare, transient batches with more than one view)",
            params: json!({ "instances": INSTANCES }),
            // Bevy tests each mesh's oriented box (tighter than the sphere with its sway margin).
            agree: Agree::Relative(0.05),
            integra: |p| Box::new(Shadowed::new(param(p, "instances"), false)),
        },
        Case {
            id: "render.cull_shadowed_retained",
            title: "the same props as retained sets planned on the CPU (Fallback): Morton-ordered clusters against the camera and 4 cascades",
            mechanism: "integra-render InstanceSet::plan (Retained::prepare, without its upload)",
            params: json!({ "instances": INSTANCES }),
            agree: Agree::Relative(0.05),
            integra: |p| Box::new(Shadowed::new(param(p, "instances"), true)),
        },
        Case {
            id: "render.particles",
            title: "5k particles of a few bursts (fire, smoke, sparks): drop what the camera cannot see, sort back to front",
            mechanism: "integra-render back_to_front (with Frustum::intersects_sphere)",
            params: json!({ "particles": PARTICLES }),
            agree: Agree::Exact,
            integra: |p| Box::new(Particles::new(param(p, "particles"))),
        },
        Case {
            id: "render.lights",
            title: "a lantern-lit town's 480 lamps (the light budgets' town): those in view and reach found and assigned to 24×14×24 clusters",
            mechanism: "integra-render LightGrid::assign (Local::prepare at High: gather, Binned::bin; without the uploads)",
            params: json!({ "lights": 480, "reach": LAMP_REACH }),
            // The engines' frustum tests differ in their planes' last bits.
            agree: Agree::Relative(0.02),
            integra: |p| Box::new(Lights::new(param(p, "lights"), param(p, "reach") as f32)),
        },
        Case {
            id: "render.lights_1024",
            title: "the same town grown to 1024 lamps (the most a frame's clusters list), lamps reaching the camera's far plane",
            mechanism: "integra-render LightGrid::assign (Local::prepare at High: gather, Binned::bin; without the uploads)",
            params: json!({ "lights": 1024, "reach": LIGHT_CAMERA.far as usize }),
            agree: Agree::Relative(0.02),
            integra: |p| Box::new(Lights::new(param(p, "lights"), param(p, "reach") as f32)),
        },
    ]
}

pub fn fixture_json(name: &str) -> Option<String> {
    match name {
        "render.cull" => {
            let scene = scatter(INSTANCES);
            let meshes: Vec<Value> =
                MESHES.iter().map(|m| json!({ "center": m.center, "half": m.half, "radius": m.radius() })).collect();
            let instances: Vec<Value> = scene
                .iter()
                .map(|(mesh, t)| json!({ "mesh": mesh, "m": t.iter().flatten().collect::<Vec<_>>() }))
                .collect();
            Some(json!({ "camera": CAMERA.json(), "meshes": meshes, "instances": instances }).to_string())
        }
        "render.cull_shadowed" => {
            let meshes: Vec<Value> =
                MESHES.iter().map(|m| json!({ "center": m.center, "half": m.half, "radius": m.radius() })).collect();
            let instances: Vec<Value> = scatter(INSTANCES)
                .iter()
                .map(|(mesh, t)| json!({ "mesh": mesh, "m": t.iter().flatten().collect::<Vec<_>>() }))
                .collect();
            let cascades: Vec<[[f32; 4]; 6]> = shadowed().iter().skip(1).map(MeshView::planes).collect();
            Some(
                json!({ "camera": CAMERA.json(), "meshes": meshes, "instances": instances, "cascades": cascades })
                    .to_string(),
            )
        }
        "render.particles" => {
            let particles: Vec<Value> = bursts(PARTICLES)
                .iter()
                .map(|p| json!({ "center": p.center, "size": p.size, "stretch": p.stretch }))
                .collect();
            Some(json!({ "camera": CAMERA.json(), "particles": particles }).to_string())
        }
        "render.lights" | "render.lights_1024" => {
            let case = crate::case(name).expect("a render.lights case");
            let lights: Vec<Value> = lamps(param(&case.params, "lights"))
                .iter()
                .map(|l| json!({ "p": l.position, "r": l.radius }))
                .collect();
            let reach = param(&case.params, "reach") as f32;
            Some(
                json!({
                    "camera": LIGHT_CAMERA.json(),
                    "reach": reach,
                    "lights": lights,
                })
                .to_string(),
            )
        }
        _ => None,
    }
}

/// How far lamps reach in `render.lights` (the renderer's default
/// [`Settings::lamp_distance`](integra_render::Settings::lamp_distance)), metres; `render.lights_1024`
/// sees them to the camera's far plane. A lamp farther than its case's reach lights nothing in
/// integra's frame and is not listed, so every engine is handed the same cut.
pub const LAMP_REACH: usize = 120;

/// The camera of `render.lights*`: 2 m up in the street, looking down it (the light budgets'
/// camera, lights.rs's tests).
pub const LIGHT_CAMERA: View = View {
    eye: [0.0, 2.0, 0.0],
    target: [0.0, 2.0, -1.0],
    fov_y: 55.0 * std::f32::consts::PI / 180.0,
    aspect: 16.0 / 9.0,
    near: 0.1,
    far: 400.0,
};

/// The picture the clusters are laid over, pixels (Bevy's tiles are sized from it).
pub const PICTURE: [u32; 2] = [1920, 1080];

/// integra's clusters over [`LIGHT_CAMERA`], for lamps reaching `reach` metres.
pub fn light_grid(reach: f32) -> LightGrid {
    let c = &LIGHT_CAMERA;
    let camera = Camera { eye: c.eye, target: c.target, fov_y: c.fov_y, near: c.near, far: c.far, up: Camera::UP };
    LightGrid::new(&camera, c.aspect, reach)
}

/// `n` lamps, windows and doorways in rows across the street ahead of [`LIGHT_CAMERA`], 24 a
/// row, reaching a few metres each (lights.rs's `town`).
pub fn lamps(n: usize) -> Vec<PointLight> {
    (0..n)
        .map(|i| {
            let (row, col) = (i / 24, i % 24);
            let x = -100.0 + col as f32 * 8.5 + (row % 2) as f32 * 4.0;
            let z = -4.0 - row as f32 * 9.0;
            PointLight {
                position: [x, 1.0 + (i % 3) as f32 * 1.5, z],
                radius: 5.0 + (i % 5) as f32 * 2.0,
                color: [1.0, 0.7, 0.4],
                intensity: 1.0,
            }
        })
        .collect()
}

/// Where the sun shines from in `render.cull_shadowed*`, and how far its shadows reach (the
/// renderer's default), in how many cascades of how many texels.
pub const SUN: [f32; 3] = [0.45, 0.8, 0.3];
pub const SHADOW_DISTANCE: f32 = 150.0;
pub const CASCADES: usize = 4;
pub const SHADOW_TILE: u32 = 2048;

/// The views a frame with sun shadows culls for, as the renderer builds them: [`CAMERA`]'s
/// frustum, then each cascade's caster prism.
pub fn shadowed() -> Vec<MeshView> {
    let camera = Camera {
        eye: CAMERA.eye,
        target: CAMERA.target,
        fov_y: CAMERA.fov_y,
        near: CAMERA.near,
        far: CAMERA.far,
        up: Camera::UP,
    };
    shadowed_views(&camera, CAMERA.aspect, SUN, SHADOW_DISTANCE, CASCADES, SHADOW_TILE)
}

/// The camera every engine looks through: a third-person view from the middle of the map.
pub struct View {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    /// Vertical field of view, radians.
    pub fov_y: f32,
    pub aspect: f32,
    pub near: f32,
    /// Far enough that nothing on the map is beyond it (Bevy's visibility test ignores the far
    /// plane).
    pub far: f32,
}

pub const CAMERA: View = View {
    eye: [112.0, 9.0, 140.0],
    target: [200.0, 3.0, 60.0],
    fov_y: 1.0,
    aspect: 16.0 / 9.0,
    near: 0.1,
    far: 1000.0,
};

impl View {
    fn json(&self) -> Value {
        json!({
            "eye": self.eye, "target": self.target, "fov_y": self.fov_y, "aspect": self.aspect,
            "near": self.near, "far": self.far,
        })
    }

    /// integra's view-projection (column-major, right-handed, depth 0..1), as the renderer builds it.
    pub fn view_proj(&self) -> [[f32; 4]; 4] {
        let f = 1.0 / (self.fov_y * 0.5).tan();
        let range = 1.0 / (self.near - self.far);
        let proj = [
            [f / self.aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, self.far * range, -1.0],
            [0.0, 0.0, self.near * self.far * range, 0.0],
        ];
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let cross = |a: [f32; 3], b: [f32; 3]| {
            [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
        };
        let normalize = |a: [f32; 3]| {
            let l = dot(a, a).sqrt();
            [a[0] / l, a[1] / l, a[2] / l]
        };
        let (eye, fwd) = (self.eye, normalize(sub(self.target, self.eye)));
        let s = normalize(cross(fwd, [0.0, 1.0, 0.0]));
        let u = cross(s, fwd);
        let view = [
            [s[0], u[0], -fwd[0], 0.0],
            [s[1], u[1], -fwd[1], 0.0],
            [s[2], u[2], -fwd[2], 0.0],
            [-dot(s, eye), -dot(u, eye), dot(fwd, eye), 1.0],
        ];
        let mut out = [[0.0; 4]; 4];
        for (c, column) in out.iter_mut().enumerate() {
            for (r, cell) in column.iter_mut().enumerate() {
                *cell = (0..4).map(|k| proj[k][r] * view[c][k]).sum();
            }
        }
        out
    }
}

/// A scattered mesh's bounds in mesh space: its box, and the sphere round it (what integra's
/// renderer keeps per mesh: the box's centre and the farthest vertex, a corner).
pub struct MeshBounds {
    pub center: [f32; 3],
    pub half: [f32; 3],
}

impl MeshBounds {
    pub fn radius(&self) -> f32 {
        let [x, y, z] = self.half;
        (x * x + y * y + z * z).sqrt()
    }
}

/// A pine, a broadleaf tree, a rock and a bush.
pub const MESHES: [MeshBounds; 4] = [
    MeshBounds { center: [0.0, 5.0, 0.0], half: [2.5, 5.0, 2.5] },
    MeshBounds { center: [0.0, 4.0, 0.0], half: [3.5, 4.0, 3.5] },
    MeshBounds { center: [0.0, 0.5, 0.0], half: [1.2, 0.5, 1.0] },
    MeshBounds { center: [0.0, 0.6, 0.0], half: [0.9, 0.6, 0.9] },
];

/// `n` instances over the 257 m map: (which of [`MESHES`], mesh → world column-major: a turn
/// about Y, a uniform scale, a place on the ground).
pub fn scatter(n: usize) -> Vec<(usize, [[f32; 4]; 4])> {
    let mut rng = Rng::new(7);
    (0..n)
        .map(|_| {
            let pick = rng.next();
            let mesh = match pick {
                p if p < 0.4 => 0,
                p if p < 0.65 => 1,
                p if p < 0.85 => 2,
                _ => 3,
            };
            let (x, z) = (rng.range(0.0, 257.0) as f32, rng.range(0.0, 257.0) as f32);
            let y = rng.range(0.0, 12.0) as f32;
            let yaw = rng.range(0.0, TAU as f64) as f32;
            let s = rng.range(0.7, 1.4) as f32;
            let (sin, cos) = yaw.sin_cos();
            (mesh, [[s * cos, 0.0, -s * sin, 0.0], [0.0, s, 0.0, 0.0], [s * sin, 0.0, s * cos, 0.0], [x, y, z, 1.0]])
        })
        .collect()
}

/// `n` particles in eight bursts of a fight the camera looks at, near and far, a few at the edges
/// of the view or behind it: fire (glows), smoke (big puffs) and sparks (small, streaked).
pub fn bursts(n: usize) -> Vec<Particle> {
    let mut rng = Rng::new(11);
    let [ex, _, ez] = CAMERA.eye;
    let (dx, dz) = (CAMERA.target[0] - ex, CAMERA.target[2] - ez);
    let length = (dx * dx + dz * dz).sqrt();
    let (fx, fz) = (dx / length, dz / length);
    let centres: Vec<[f32; 3]> = (0..8)
        .map(|_| {
            let ahead = rng.range(-5.0, 110.0) as f32;
            let side = rng.range(-0.8, 0.8) as f32 * ahead.abs().max(10.0);
            [ex + fx * ahead - fz * side, rng.range(0.0, 6.0) as f32, ez + fz * ahead + fx * side]
        })
        .collect();
    (0..n)
        .map(|i| {
            let c = centres[i % centres.len()];
            let kind = i % 20;
            if kind < 8 {
                let at = [
                    c[0] + around(&mut rng, 2.0),
                    c[1] + around(&mut rng, 1.0).abs() * 2.0,
                    c[2] + around(&mut rng, 2.0),
                ];
                let size = rng.range(0.3, 1.2) as f32;
                Particle::new(at, size, [4.0, 1.6, 0.4], 0.0, Sprite::Glow)
            } else if kind < 15 {
                let at = [
                    c[0] + around(&mut rng, 5.0),
                    c[1] + 2.0 + around(&mut rng, 4.0).abs(),
                    c[2] + around(&mut rng, 5.0),
                ];
                let size = rng.range(1.0, 4.0) as f32;
                Particle::new(at, size, [0.3, 0.3, 0.3], 0.7, Sprite::Puff)
            } else {
                let at =
                    [c[0] + around(&mut rng, 4.0), c[1] + around(&mut rng, 3.0).abs(), c[2] + around(&mut rng, 4.0)];
                let size = rng.range(0.03, 0.08) as f32;
                let streak = [around(&mut rng, 0.6), around(&mut rng, 0.6), around(&mut rng, 0.6)];
                Particle::new(at, size, [6.0, 3.0, 1.0], 0.0, Sprite::Spark).with_stretch(streak)
            }
        })
        .collect()
}

fn around(rng: &mut Rng, spread: f64) -> f32 {
    rng.range(-spread, spread) as f32
}

/// The instances grouped by mesh, as a frame's batches are.
struct Cull {
    view_proj: [[f32; 4]; 4],
    batches: Vec<Vec<MeshInstance>>,
    out: Vec<MeshInstance>,
}

impl Cull {
    fn new(n: usize) -> Cull {
        let mut batches = vec![Vec::new(); MESHES.len()];
        for (mesh, transform) in scatter(n) {
            batches[mesh].push(MeshInstance { transform, color: [1.0; 4] });
        }
        Cull { view_proj: CAMERA.view_proj(), batches, out: Vec::with_capacity(n) }
    }
}

impl Workload for Cull {
    fn run(&mut self) -> f64 {
        let frustum = Frustum::new(frustum_planes(&self.view_proj));
        self.out.clear();
        for (bounds, instances) in MESHES.iter().zip(&self.batches) {
            let visible = |c: [f32; 3], r: f32| frustum.intersects_sphere(c, r);
            cull_instances(instances, (bounds.center, bounds.radius()), visible, &mut self.out);
        }
        self.out.len() as f64
    }
}

struct Particles {
    view_proj: [[f32; 4]; 4],
    particles: Vec<Particle>,
    keys: Vec<(f32, u32)>,
    scratch: Vec<(f32, u32)>,
    sorted: Vec<Particle>,
}

impl Particles {
    fn new(n: usize) -> Particles {
        Particles {
            view_proj: CAMERA.view_proj(),
            particles: bursts(n),
            keys: Vec::new(),
            scratch: Vec::new(),
            sorted: Vec::new(),
        }
    }
}

impl Workload for Particles {
    fn run(&mut self) -> f64 {
        let planes = frustum_planes(&self.view_proj);
        let frustum = Frustum::new(planes);
        let visible = |c: [f32; 3], r: f32| frustum.intersects_sphere(c, r);
        back_to_front(&self.particles, CAMERA.eye, visible, &mut self.keys, &mut self.scratch, &mut self.sorted);
        self.sorted.len() as f64
    }
}

/// One mesh's instances and its sphere (centre in mesh space, radius).
type Batch = (([f32; 3], f32), Vec<MeshInstance>);

/// The scatter culled for a shadowed frame, as the renderer culls transient batches (each mesh's
/// instances tested against every view at once, stored once, each view drawing its runs) or
/// retained sets on the CPU (each mesh's set planned per view).
struct Shadowed {
    views: Vec<MeshView>,
    batches: Vec<Batch>,
    cull: ViewCull,
    packed: Vec<MeshInstance>,
    buckets: Buckets,
    spans: Vec<std::ops::Range<usize>>,
    ranges: Vec<std::ops::Range<u32>>,
    /// Retained: per mesh its set, and the plans and copy the renderer keeps for it.
    sets: Vec<InstanceSet>,
    plans: Vec<ViewPlan>,
    scratch: Vec<MeshInstance>,
}

impl Shadowed {
    fn new(n: usize, retained: bool) -> Shadowed {
        let mut batches: Vec<Batch> = MESHES.iter().map(|m| ((m.center, m.radius()), Vec::new())).collect();
        for (mesh, transform) in scatter(n) {
            batches[mesh].1.push(MeshInstance { transform, color: [1.0; 4] });
        }
        let sets =
            if retained { batches.iter().map(|(b, list)| InstanceSet::new(*b, list)).collect() } else { Vec::new() };
        Shadowed {
            views: shadowed(),
            batches,
            cull: ViewCull::new(),
            packed: Vec::new(),
            buckets: Vec::new(),
            spans: Vec::new(),
            ranges: Vec::new(),
            sets,
            plans: Vec::new(),
            scratch: Vec::new(),
        }
    }
}

impl Workload for Shadowed {
    fn run(&mut self) -> f64 {
        let mut drawn = 0;
        if !self.sets.is_empty() {
            for set in &self.sets {
                set.plan(&self.views, false, false, &mut self.plans, &mut self.scratch);
                drawn += self.plans.iter().flat_map(|p| &p.ranges).map(|r| (r.end - r.start) as usize).sum::<usize>();
            }
            return drawn as f64;
        }
        self.packed.clear();
        self.buckets.clear();
        self.spans.clear();
        for (bounds, list) in &self.batches {
            let start = self.buckets.len();
            let sphere = |i: &MeshInstance| instance_sphere(i, *bounds);
            self.cull.cull(list, sphere, &self.views, u16::MAX, &mut self.packed, &mut self.buckets);
            self.spans.push(start..self.buckets.len());
        }
        for v in 0..self.views.len() {
            for span in &self.spans {
                self.ranges.clear();
                view_ranges(&self.buckets[span.clone()], v, &mut self.packed, &mut self.ranges);
                drawn += self.ranges.iter().map(|r| (r.end - r.start) as usize).sum::<usize>();
            }
        }
        drawn as f64
    }
}

/// A frame's lamps assigned to the clusters, as the renderer does it at `High`.
struct Lights {
    grid: LightGrid,
    lamps: Vec<PointLight>,
}

impl Lights {
    fn new(n: usize, reach: f32) -> Lights {
        Lights { grid: light_grid(reach), lamps: lamps(n) }
    }
}

impl Workload for Lights {
    fn run(&mut self) -> f64 {
        self.grid.assign(&self.lamps, &[], 0.0) as f64
    }

    fn notes(&self) -> Option<Value> {
        let s = self.grid.stats();
        Some(json!({ "listings": s.listings, "most_in_a_cluster": s.most, "dropped": s.dropped, "visits": s.visits }))
    }
}
