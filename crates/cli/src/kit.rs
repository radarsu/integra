//! `integra kit`: build a kit recipe (integra-detail) at its three levels of detail and render
//! them on a patch of ground in daylight, headlessly: one picture per level, near, mid and far,
//! top to bottom, framed alike (so what each level keeps can be compared), each slot in its
//! preview look. Reports triangles and vertices per level against the kit's budget, bounds, how
//! long each level took to generate and what its meshes weigh. Its `model` parts are baked here
//! (integra-model), from the kits' folder.

use std::path::{Path, PathBuf};
use std::time::Instant;

use integra_detail::{Kit, Lod, Mesh};
use integra_render::{
    Built, BuiltVertex, Camera, Frame, Lighting, MeshBatch, MeshInstance, Renderer, Shading, Weathering,
};
use serde_json::{Value, json};

use crate::model::write_png;
use crate::parse_size;
use crate::prop::ground_patch;
use crate::terrain::{SUN, VIEW_TIME, WIND, parse_xyz};

#[derive(clap::Args)]
pub struct KitArgs {
    /// The kit recipe (JSON).
    pub recipe: PathBuf,
    /// Where to write the PNG.
    #[arg(long)]
    pub out: PathBuf,
    /// The kits' folder its `model` parts are named from (default: the nearest folder above the
    /// recipe called `kits`, else the recipe's own).
    #[arg(long)]
    pub root: Option<PathBuf>,
    /// Size of each picture, WIDTHxHEIGHT.
    #[arg(long, value_parser = parse_size, default_value = "960x640")]
    pub size: (u32, u32),
    /// Where the camera stands round the kit, degrees (0: in front, on +Z; 90: on +X).
    #[arg(long, default_value_t = 30.0, allow_hyphen_values = true)]
    pub yaw: f32,
    /// Distance from the camera to the kit's middle, metres (default: it fills the frame).
    #[arg(long)]
    pub distance: Option<f32>,
    /// Height of the camera over the kit's middle, as a share of the distance.
    #[arg(long, default_value_t = 0.25, allow_hyphen_values = true)]
    pub pitch: f32,
    /// Direction towards the sun, X,Y,Z.
    #[arg(long, value_parser = parse_xyz, allow_hyphen_values = true)]
    pub sun: Option<[f32; 3]>,
}

/// The nearest folder above `recipe` called `kits`, else its own.
fn kits_root(recipe: &Path) -> PathBuf {
    let own = recipe.parent().map(Path::to_path_buf).unwrap_or_default();
    own.ancestors().find(|d| d.file_name().is_some_and(|n| n == "kits")).map(Path::to_path_buf).unwrap_or(own)
}

/// A model recipe under `root`, baked into a detail mesh.
fn bake_model(root: &Path, path: &str) -> Result<Mesh, String> {
    let files = integra_model::FileSet {
        text: |p: &str| std::fs::read_to_string(root.join(p)).ok(),
        bytes: |p: &str| std::fs::read(root.join(p)).ok(),
    };
    let baked = integra_model::bake_file(path, &files).map_err(|e| format!("{path}: {e}"))?;
    let positions: Vec<[f32; 3]> = baked.vertices.iter().map(|v| v.position).collect();
    let normals: Vec<[f32; 3]> = baked.vertices.iter().map(|v| v.normal).collect();
    Ok(integra_detail::from_triangles(&positions, &normals, &baked.indices, 0))
}

fn round(value: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (value * k).round() / k
}

pub fn run(args: KitArgs) -> Result<Value, String> {
    let text = std::fs::read_to_string(&args.recipe).map_err(|e| format!("{}: {e}", args.recipe.display()))?;
    let kit = Kit::from_json(&text).map_err(|e| format!("{}: {e}", args.recipe.display()))?;
    let root = args.root.clone().unwrap_or_else(|| kits_root(&args.recipe));
    let mut models = std::collections::BTreeMap::new();
    let mut bake_ms = 0.0;
    for path in kit.models() {
        let start = Instant::now();
        models.insert(path.to_string(), bake_model(&root, path)?);
        bake_ms += start.elapsed().as_secs_f64() * 1000.0;
    }
    let model = |p: &str| models.get(p).cloned();
    // Every level, timed (what a client pays once per kit and binding of its slots).
    let start = Instant::now();
    let built = kit.build(&model, integra_detail::Parts::All)?;
    let generate_ms = start.elapsed().as_secs_f64() * 1000.0;
    let solid = kit.build(&model, integra_detail::Parts::Solid)?;
    let levels: Vec<Mesh> = built.0.to_vec();
    let report: Vec<Value> = Lod::ALL
        .iter()
        .map(|&lod| {
            let mesh = &levels[lod.index()];
            let level = ["near", "mid", "far"][lod.index()];
            json!({
                "level": level,
                "triangles": mesh.triangles(),
                "solid_triangles": solid.0[lod.index()].triangles(),
                "vertices": mesh.vertices.len(),
                "budget": kit.recipe.budget[lod.index()],
                "gpu_bytes": mesh.vertices.len() * size_of::<BuiltVertex>() + mesh.indices.len() * 4,
            })
        })
        .collect();
    let budget = kit.check_budget(&built);
    let (lo, hi) = levels[0].bounds();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.2f32, f32::max);

    let (width, height) = args.size;
    let fov_y = 35f32.to_radians();
    let distance = args.distance.unwrap_or(size * 0.62 / (fov_y * 0.5).tan() + size * 0.5).max(0.3);
    let yaw = args.yaw.to_radians();
    let up = distance * args.pitch;
    let flat = (distance * distance - up * up).max(0.01).sqrt();
    let eye = [centre[0] + yaw.sin() * flat, centre[1] + up, centre[2] + yaw.cos() * flat];
    let camera = Camera { eye, target: centre, fov_y, near: 0.02, far: 2000.0, up: Camera::UP };
    let lighting =
        Lighting { shadow_distance: (distance * 3.0).max(10.0), ..Lighting::daylight(args.sun.unwrap_or(SUN)) };

    let start = Instant::now();
    let mut renderer = pollster::block_on(Renderer::headless(width, height, integra_render::Settings::default()))
        .map_err(|e| e.to_string())?;
    let (ground_vertices, ground_indices) = ground_patch((distance * 6.0).max(30.0), 120);
    let ground = renderer.upload_mesh(&ground_vertices, &ground_indices, Shading::Ground);
    const IDENTITY: [[f32; 4]; 4] =
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let looks: Vec<_> = kit.slots.iter().map(|s| &kit.recipe.slots[s].preview).collect();
    let colors: Vec<[f32; 3]> =
        looks.iter().map(|l| integra_math::color::hex_linear(&l.color).unwrap_or([0.5; 3])).collect();
    let weathering = renderer.weathering(&Weathering::default());
    let mut sheet = Vec::new();
    for mesh in &levels {
        let vertices: Vec<BuiltVertex> = mesh
            .vertices
            .iter()
            .map(|v| {
                let look = looks[v.material as usize];
                let dressing = Built {
                    pattern: look.pattern,
                    unit: look.scale,
                    roughness: look.roughness,
                    emissive: look.emissive,
                    weathering,
                    along_level: v.along_level,
                    seed: v.seed,
                    ground: v.ground,
                };
                dressing.vertex(v.position, v.normal, colors[v.material as usize], v.u, v.rise, v.edges)
            })
            .collect();
        let id = renderer.upload_built(&vertices, &mesh.indices);
        let ground_at = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }];
        let kit_at = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }];
        let meshes = [
            MeshBatch::Transient { mesh: ground, instances: &ground_at },
            MeshBatch::Transient { mesh: id, instances: &kit_at },
        ];
        let frame = Frame {
            vfx: integra_render::Vfx::NONE,
            camera,
            meshes: &meshes,
            blades: integra_render::Blades::NONE,
            boxes: &[],
            box_sets: &[],
            spheres: &[],
            models: &[],
            particles: &[],
            guides: integra_render::Guides::NONE,
            effects: integra_render::Effects::NONE,
            lighting,
            outlines: false,
            ui: None,
            time: VIEW_TIME,
            wind: WIND,
            speed: integra_render::Speed::NONE,
            engulf: integra_render::Engulf::NONE,
            slow: integra_render::Slow::NONE,
            impacts: [integra_render::ImpactPulse::NONE; 2],
            edge: integra_render::EdgePulse::NONE,
            weather: integra_render::Weather::NONE,
            lens: integra_render::Lens::PLAY,
            clearing: integra_render::Clearing::NONE,
            tags: integra_render::Tags::NONE,
            handover: integra_render::Handover::NONE,
        };
        sheet.extend(renderer.render_image(&frame).map_err(|e| e.to_string())?);
        renderer.remove_mesh(id);
    }
    write_png(&args.out, width, height * 3, &sheet)?;
    Ok(json!({
        "recipe": args.recipe.display().to_string(),
        "name": kit.recipe.name,
        "slots": kit.slots,
        "lods": kit.until(),
        "levels": report,
        "within_budget": budget.is_ok(),
        "budget": budget.err(),
        "bounds": [lo.map(|v| round(v as f64, 3)), hi.map(|v| round(v as f64, 3))],
        "bake_models_ms": round(bake_ms, 1),
        "generate_ms": round(generate_ms, 2),
        "out": args.out.display().to_string(),
        "rows": ["near", "mid", "far"],
        "adapter": renderer.adapter_name(),
        "render_ms": round(start.elapsed().as_secs_f64() * 1000.0, 1),
    }))
}
