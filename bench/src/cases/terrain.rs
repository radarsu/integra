//! integra's side of the `terrain.*` cases (integra-terrain) and of `props.tree` (integra-props):
//! a wood valley (the fixture `terrain/valley.json`: a snapshot of Shinobi Society's Wood biome, a
//! 257² map, seed fixed) and its pine (`terrain/pine.json`), the tree that valley scatters most.
//!
//! Competitors draw the same map from `fixture_json("terrain.heights")` and cast the same rays
//! from `fixture_json("terrain.rays")`, so every engine works on the same ground.

use std::hint::black_box;
use std::sync::OnceLock;

use integra_kernel::math::Vec3;
use integra_props::Detail;
use integra_terrain::course::Course;
use integra_terrain::noise::Fractal;
use integra_terrain::num::{derive, salt};
use integra_terrain::recipe::Erosion;
use integra_terrain::{Frame, Land, Recipe, Terrain, erosion, grid, mesh, shape};
use serde_json::{Value, json};

use crate::{Agree, Case, Rng, Workload, fixture, param};

/// The biome every case draws from, and the seed its map is generated with.
const BIOME: &str = "terrain/valley.json";
const SEED: u64 = 1;
/// The tree the wood valley scatters most (densest in its forests).
const TREE: &str = "terrain/pine.json";
/// Chunk size a client meshes the ground in (Shinobi Society's does).
const CHUNK: usize = 64;
/// Noise units per metre in `terrain.noise*`: a 257 m map spans 8 units, so the six octaves cover
/// features from 32 m down to 1 m.
const NOISE_FREQUENCY: f32 = 1.0 / 32.0;
/// Thermal passes three's `TerrainGenerator` runs by default (`talusPasses: 12`).
const THREE_TALUS_PASSES: usize = 12;

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "terrain.noise",
            title: "257² samples of 6-octave gradient fBm (three: ImprovedNoise, 3D Perlin at a fixed z); counts samples",
            mechanism: "integra-terrain noise::Fractal::fbm",
            params: json!({ "size": 257, "octaves": 6 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Noise::new(p)),
        },
        Case {
            id: "terrain.noise_simplex",
            title: "257² samples of 6-octave fBm against three's 2D SimplexNoise (cheaper per octave than gradient noise)",
            mechanism: "integra-terrain noise::Fractal::fbm",
            params: json!({ "size": 257, "octaves": 6 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Noise::new(p)),
        },
        Case {
            id: "terrain.mesh",
            title: "the wood valley's 257² ground as drawable geometry: positions, normals, indices and bounds",
            mechanism: "integra-terrain mesh::geometry",
            params: json!({ "chunk": CHUNK }),
            agree: Agree::Exact,
            integra: |p| Box::new(GroundMesh { chunk: param(p, "chunk"), full: false }),
        },
        Case {
            id: "terrain.mesh_full",
            title: "the full ground mesh as the client draws it: terrain.mesh's geometry with baked colour, horizon occlusion and material weights (integra only)",
            mechanism: "integra-terrain mesh::ground",
            params: json!({ "chunk": CHUNK }),
            agree: Agree::Exact,
            integra: |p| Box::new(GroundMesh { chunk: param(p, "chunk"), full: true }),
        },
        Case {
            id: "terrain.raycast",
            title: "256 rays (from above and grazing) against the wood valley's ground; sums hit distances",
            mechanism: "integra-terrain Land::raycast",
            params: json!({ "rays": 256 }),
            agree: Agree::Relative(1e-4),
            integra: |p| Box::new(Raycast { rays: rays(param(p, "rays")) }),
        },
        Case {
            id: "terrain.generate",
            title: "generate a 257² heightfield the way three's TerrainGenerator does: the wood valley's fBm shape, then 12 thermal (talus) passes; counts height samples",
            mechanism: "integra-terrain shape::shape + erosion::erode (thermal only)",
            params: json!({ "segments": 256, "talus_passes": THREE_TALUS_PASSES }),
            agree: Agree::Exact,
            integra: |p| Box::new(Generate::heights(param(p, "talus_passes") as u32)),
        },
        Case {
            id: "terrain.generate_full",
            title: "generate the wood valley's whole 257² land: shape, droplet and thermal erosion, basins, water, moisture, zones (integra only)",
            mechanism: "integra-terrain Land::shape",
            params: json!({ "segments": 256 }),
            agree: Agree::Exact,
            integra: |_| Box::new(Generate::full()),
        },
        Case {
            id: "props.tree",
            title: "build one procedural tree, the valley's pine at full detail (trunk, two branch levels, needle cards) vs three's TreeGenerator (branches only)",
            mechanism: "integra-props build",
            params: json!({ "seed": 1 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Tree { recipe: tree_recipe(), seed: param(p, "seed") as u64 }),
        },
    ]
}

/// Data this group's competitor sides need from integra's side, as JSON, by name (see
/// `cases::fixture_json`).
pub fn fixture_json(name: &str) -> Option<String> {
    match name {
        "terrain.heights" => {
            let ground = &terrain().land.ground;
            let f = ground.frame;
            Some(
                json!({ "nx": f.nx, "nz": f.nz, "cell": f.cell, "origin": f.origin, "heights": ground.heights.data })
                    .to_string(),
            )
        }
        "terrain.rays" => {
            let n = crate::case("terrain.raycast").map_or(256, |c| c.param("rays"));
            let rays: Vec<[f32; 7]> = rays(n)
                .iter()
                .map(|r| [r.origin.x, r.origin.y, r.origin.z, r.dir.x, r.dir.y, r.dir.z, r.max_t])
                .collect();
            Some(json!({ "rays": rays }).to_string())
        }
        _ => None,
    }
}

pub fn recipe() -> Recipe {
    Recipe::from_json(&fixture::text(BIOME)).expect("the wood valley's recipe reads")
}

fn tree_recipe() -> integra_props::Recipe {
    integra_props::Recipe::from_json(&fixture::text(TREE)).expect("the pine's recipe reads")
}

/// The wood valley, generated once (seconds in WebAssembly) and shared by every case.
pub fn terrain() -> &'static Terrain {
    static TERRAIN: OnceLock<Terrain> = OnceLock::new();
    TERRAIN.get_or_init(|| Terrain::generate(&recipe(), SEED))
}

/// `size`² samples over the map's extent, each a 6-octave fBm; the values are about -1..1 (ours)
/// and -0.9..0.9 (three's Perlin and simplex sums), but differ by algorithm, so the check is the
/// number of samples. Their sum is kept so nothing is optimised away.
struct Noise {
    fractal: Fractal,
    size: usize,
}

impl Noise {
    fn new(p: &Value) -> Noise {
        Noise { fractal: Fractal::fbm(7, param(p, "octaves") as u32), size: param(p, "size") }
    }
}

impl Workload for Noise {
    fn run(&mut self) -> f64 {
        let mut sum = 0.0f32;
        for j in 0..self.size {
            for i in 0..self.size {
                sum += self.fractal.sample(i as f32 * NOISE_FREQUENCY, j as f32 * NOISE_FREQUENCY);
            }
        }
        black_box(sum);
        (self.size * self.size) as f64
    }
}

/// The ground in sixteen 65² chunks: `mesh::geometry(ground, 64)` (positions, normals by
/// central differences, indices, bounds), or with `full` `mesh::ground(land, props, 64)`, the
/// same geometry with the appearance baked per vertex as the client draws it. Counts triangles
/// (chunks share their border vertices, so vertex counts differ from one mesh's).
struct GroundMesh {
    chunk: usize,
    full: bool,
}

impl Workload for GroundMesh {
    fn run(&mut self) -> f64 {
        let t = terrain();
        let meshes = if self.full {
            mesh::ground(&t.land, Some(&t.props), self.chunk)
        } else {
            mesh::geometry(&t.land.ground, self.chunk)
        };
        meshes.iter().map(|m| m.indices.len() / 3).sum::<usize>() as f64
    }
}

pub struct Ray {
    pub origin: Vec3,
    /// Unit length, so `t` is a distance.
    pub dir: Vec3,
    pub max_t: f32,
}

/// `n` rays at the valley, half from 150 m up tilted up to ~22° off vertical, half grazing (a few
/// metres over the ground, 1° to 7° down), as aiming, line of sight and a camera cast them. Only
/// rays every engine can answer the same are kept: those meeting dry ground inside the map (the
/// competitors' mesh has no lakes and ends at the border), and where `Land::raycast`'s march
/// agrees with a march a hundred times finer (no sliver of a ridge skipped).
pub fn rays(n: usize) -> Vec<Ray> {
    let land = &terrain().land;
    let [x0, z0, x1, z1] = land.frame().bounds();
    let mut rng = Rng::new(0x7E44_A1);
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let x = rng.range(x0 as f64 + 20.0, x1 as f64 - 20.0) as f32;
        let z = rng.range(z0 as f64 + 20.0, z1 as f64 - 20.0) as f32;
        let ray = if out.len() % 2 == 0 {
            let dir = Vec3::new(rng.range(-0.4, 0.4) as f32, -1.0, rng.range(-0.4, 0.4) as f32);
            Ray { origin: Vec3::new(x, 150.0, z), dir: dir.normalize_or_zero(), max_t: 400.0 }
        } else {
            let a = rng.range(0.0, std::f64::consts::TAU);
            let dir = Vec3::new(a.cos() as f32, -rng.range(0.02, 0.12) as f32, a.sin() as f32);
            let y = land.surface_at(x, z).height + rng.range(1.5, 6.0) as f32;
            Ray { origin: Vec3::new(x, y, z), dir: dir.normalize_or_zero(), max_t: 200.0 }
        };
        let Some(t) = land.raycast(ray.origin, ray.dir, ray.max_t) else { continue };
        let hit = ray.origin + ray.dir * t;
        if !land.frame().contains(hit.x, hit.z) || land.surface_at(hit.x, hit.z).water.is_some() {
            continue;
        }
        let step = land.frame().cell * 0.005;
        let above = |p: Vec3| p.y - land.ground.height_at(p.x, p.z);
        let fine = grid::march(ray.origin, ray.dir, ray.max_t, |_| step, grid::Start::Passes, above);
        if fine.is_some_and(|f| (f - t).abs() < 1e-3) {
            out.push(ray);
        }
    }
    out
}

/// Each ray through `Land::raycast` (march half a cell at a time, bisect the crossing), summing
/// the distances.
struct Raycast {
    rays: Vec<Ray>,
}

impl Workload for Raycast {
    fn run(&mut self) -> f64 {
        let land = &terrain().land;
        self.rays.iter().filter_map(|r| land.raycast(r.origin, r.dir, r.max_t)).map(f64::from).sum()
    }
}

/// Generating the wood valley. `heights`: what three's `TerrainGenerator` makes, the recipe's
/// fBm shape (`shape::shape`, seeded as `Land::shape` seeds it) then `erosion::erode` with the
/// droplets off and three's number of talus passes. `full`: `Land::shape`, the whole land, every
/// stage but scattering props. Counts height samples.
struct Generate {
    recipe: Recipe,
    /// `Some(erosion)`: shape and that erosion only; `None`: `Land::shape`.
    erosion: Option<Erosion>,
}

impl Generate {
    fn heights(talus_passes: u32) -> Generate {
        let recipe = recipe();
        let erosion = Erosion { hydraulic: None, talus_passes, ..recipe.erosion.clone() };
        Generate { recipe, erosion: Some(erosion) }
    }

    fn full() -> Generate {
        Generate { recipe: recipe(), erosion: None }
    }
}

impl Workload for Generate {
    fn run(&mut self) -> f64 {
        let r = &self.recipe;
        let ground = match &self.erosion {
            Some(erosion) => {
                let frame = Frame::centred(r.size, r.cell);
                let course = r.shape.course.as_ref().map(|c| Course::new(c, &r.shape, frame, derive(SEED, salt("course"))).0);
                let mut ground = shape::shape(r, frame, derive(SEED, salt("shape")), course.as_ref());
                erosion::erode(&mut ground, erosion, derive(SEED, salt("erosion")));
                ground
            }
            None => Land::shape(r, SEED).ground,
        };
        ground.heights.data.len() as f64
    }
}

/// One pine at `Detail::Full`; the check is the one tree built (its triangle count differs from
/// three's tree by design).
struct Tree {
    recipe: integra_props::Recipe,
    seed: u64,
}

impl Workload for Tree {
    fn run(&mut self) -> f64 {
        let prop = integra_props::build(&self.recipe, self.seed, Detail::Full);
        black_box(prop.triangles());
        1.0
    }
}
