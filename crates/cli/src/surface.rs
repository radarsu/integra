//! `integra surface`: look at one material (a pattern, its module, colour and roughness, and how
//! it weathers) the way the renderer draws it, from arm's length to a quarter kilometre: a wall
//! as a box and the same wall as a building's mesh (`Shading::Built`), and a box's top as
//! ground, each from every distance asked for, side by side in one PNG. Optionally with a decal
//! of each kind on the wall. Reports how long each picture took to draw (on a software
//! adapter, a fair measure of what the material costs per pixel against `plain`).

use std::path::PathBuf;
use std::time::Instant;

use integra_render::{
    Built, BuiltVertex, Camera, Decal, DecalKind, Frame, Instance, Lighting, MeshBatch, MeshInstance, Pattern,
    Renderer, Weathering,
};
use serde_json::{Value, json};

use crate::model::write_png;
use crate::terrain::{SUN, VIEW_TIME, WIND};

#[derive(clap::Args)]
pub struct SurfaceArgs {
    /// The pattern (`plaster`, `rubble`, `kawara`…), unless `--recipe` names the material.
    #[arg(long, default_value = "plain")]
    pub pattern: String,
    /// The pattern's module, metres.
    #[arg(long, default_value_t = 0.5)]
    pub unit: f32,
    /// `#rrggbb`.
    #[arg(long, default_value = "#9a948a")]
    pub color: String,
    #[arg(long, default_value_t = 0.8)]
    pub roughness: f32,
    /// Its weathering, as JSON (integra-surface `Weathering`): `{"wear": 0.4, "growth": 0.6}`.
    #[arg(long)]
    pub weathering: Option<String>,
    /// A settlement recipe to take the material from (its look and its weathering, as the town
    /// draws it): with `--material`.
    #[arg(long)]
    pub recipe: Option<PathBuf>,
    #[arg(long)]
    pub material: Option<String>,
    /// Distances to look from, metres.
    #[arg(long, value_delimiter = ',', default_values_t = [1.5, 6.0, 50.0, 120.0, 250.0])]
    pub distances: Vec<f32>,
    /// One picture's side, pixels.
    #[arg(long, default_value_t = 320)]
    pub size: u32,
    /// Put a decal of each kind on the wall.
    #[arg(long)]
    pub decals: bool,
    #[arg(long)]
    pub out: PathBuf,
}

/// What is drawn: the material as a renderer takes it.
struct Material {
    pattern: Pattern,
    unit: f32,
    color: [f32; 3],
    roughness: f32,
    emissive: f32,
    weathering: Weathering,
}

fn material(args: &SurfaceArgs) -> Result<Material, String> {
    if let Some(path) = &args.recipe {
        let name = args.material.as_deref().ok_or("--recipe needs --material")?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let recipe = integra_settlement::Recipe::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let m = recipe.materials.get(name).ok_or_else(|| format!("{}: no material `{name}`", path.display()))?;
        return Ok(Material {
            pattern: m.pattern,
            unit: m.scale,
            color: integra_math::color::hex_linear(&m.color).unwrap_or(integra_math::color::MISSING),
            roughness: m.roughness,
            emissive: m.emissive,
            weathering: recipe.weathering_of(m),
        });
    }
    let pattern = Pattern::named(&args.pattern).ok_or_else(|| format!("`{}` is not a pattern", args.pattern))?;
    let weathering: Weathering = match &args.weathering {
        Some(text) => serde_json::from_str(text).map_err(|e| format!("--weathering: {e}"))?,
        None => Weathering::NONE,
    };
    weathering.check().map_err(|e| format!("--weathering: {e}"))?;
    let color = integra_math::color::hex_linear(&args.color).map_err(|e| format!("--color {}: {e}", args.color))?;
    Ok(Material { pattern, unit: args.unit, color, roughness: args.roughness, emissive: 0.0, weathering })
}

/// A box from `min` to `max` as a building's mesh: each face's vertices with where they are on
/// it and how tall it is and how far from its ends (all arrises), as integra-settlement's `draw::mesh` makes them.
fn built_box(min: [f32; 3], max: [f32; 3], built: &Built, color: [f32; 3]) -> (Vec<BuiltVertex>, Vec<u32>) {
    let c = |x: usize, y: usize, z: usize| [[min[0], max[0]][x], [min[1], max[1]][y], [min[2], max[2]][z]];
    // Each face counter-clockwise seen from outside, with its normal.
    let faces = [
        ([c(0, 0, 1), c(1, 0, 1), c(1, 1, 1), c(0, 1, 1)], [0.0f32, 0.0, 1.0]),
        ([c(1, 0, 0), c(0, 0, 0), c(0, 1, 0), c(1, 1, 0)], [0.0, 0.0, -1.0]),
        ([c(1, 0, 1), c(1, 0, 0), c(1, 1, 0), c(1, 1, 1)], [1.0, 0.0, 0.0]),
        ([c(0, 0, 0), c(0, 0, 1), c(0, 1, 1), c(0, 1, 0)], [-1.0, 0.0, 0.0]),
        ([c(0, 1, 1), c(1, 1, 1), c(1, 1, 0), c(0, 1, 0)], [0.0, 1.0, 0.0]),
        ([c(0, 0, 0), c(1, 0, 0), c(1, 0, 1), c(0, 0, 1)], [0.0, -1.0, 0.0]),
    ];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (points, n) in faces {
        // The face's frame as the renderer takes it from the normal: `t` level, `b` down.
        let level = [n[2], 0.0, -n[0]];
        let l = (level[0] * level[0] + level[2] * level[2]).sqrt();
        let t = if l > 1e-3 { level.map(|v| v / l) } else { [1.0, 0.0, 0.0] };
        let b = [t[1] * n[2] - t[2] * n[1], t[2] * n[0] - t[0] * n[2], t[0] * n[1] - t[1] * n[0]];
        let frame: Vec<(f32, f32)> = points.iter().map(|&p| (dot(p, t), -dot(p, b))).collect();
        let lowest = frame.iter().map(|f| f.1).fold(f32::MAX, f32::min);
        let (u0, u1) = frame.iter().fold((f32::MAX, f32::MIN), |(lo, hi), f| (lo.min(f.0), hi.max(f.0)));
        let top = frame.iter().map(|f| f.1 - lowest).fold(0.0, f32::max);
        let base = vertices.len() as u32;
        for (&p, &(u, up)) in points.iter().zip(&frame) {
            let rise = up - lowest;
            vertices.push(built.vertex(p, n, color, u, rise, top, [u - u0, u1 - u]));
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

/// A decal of every kind along the wall's face (z = 0), from `x0`.
fn sample_decals(x0: f32) -> Vec<Decal> {
    let on = |kind, x: f32, y: f32, w: f32, h: f32| Decal::on(kind, [x0 + x, y, 0.0], [0.0, 0.0, 1.0], w, h);
    vec![
        on(DecalKind::Poster, 0.6, 1.4, 0.45, 0.6).with_color([0.78, 0.72, 0.58]).with_seed(3),
        on(DecalKind::Ofuda, 1.1, 1.5, 0.09, 0.36).with_color([0.9, 0.86, 0.75]).with_seed(5),
        on(DecalKind::Crest, 1.6, 1.6, 0.4, 0.4).with_color([0.08, 0.08, 0.1]).with_seed(2),
        on(DecalKind::Sign, 2.3, 1.6, 0.5, 0.8).with_color([0.12, 0.2, 0.35]).with_seed(9),
        on(DecalKind::Stain, 0.9, 0.7, 0.8, 0.6).with_color([0.45, 0.4, 0.33]).with_seed(1),
        on(DecalKind::Crack, 1.9, 0.9, 0.9, 0.25).with_seed(4),
        on(DecalKind::Wear, 2.7, 0.5, 0.6, 0.5).with_seed(6),
        on(DecalKind::Dirt, 1.5, 0.3, 3.0, 0.6).with_color([0.3, 0.26, 0.2]).with_opacity(0.8).with_seed(7),
        on(DecalKind::Soot, 3.2, 1.9, 0.6, 0.9).with_color([0.2, 0.18, 0.17]).with_seed(8),
        on(DecalKind::Shore, 0.0, 0.25, 8.0, 0.5).with_color([0.5, 0.5, 0.5]).with_opacity(0.0).with_seed(10),
    ]
}

const IDENTITY: [[f32; 4]; 4] =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub(crate) fn run(args: SurfaceArgs) -> Result<Value, String> {
    let m = material(&args)?;
    let size = args.size.clamp(64, 2048);
    let mut renderer = pollster::block_on(Renderer::headless(size, size, integra_render::Settings::default()))
        .map_err(|e| e.to_string())?;
    let weathering = renderer.weathering(&m.weathering);
    let lighting = Lighting::daylight(SUN);
    let fov = 0.7f32;
    let mut sheet: Vec<Vec<u8>> = Vec::new();
    let mut tiles = Vec::new();
    let ground = Instance::new([0.0, -0.25, 0.0], [2000.0, 0.25, 2000.0], [0.18, 0.16, 0.13]).with_roughness(0.95);
    for (row, what) in ["box wall", "built wall", "box top"].into_iter().enumerate() {
        let mut row_pixels: Vec<Vec<u8>> = Vec::new();
        for &d in &args.distances {
            // The surface fills the view at every distance (a wall far off is a long wall).
            let reach = (d * (fov * 0.5).tan() * 2.4).max(6.0);
            let (w, h) = (reach, (reach * 0.6).max(3.0));
            let (min, max) = ([-w * 0.5, 0.0, -0.5], [w * 0.5, h, 0.0]);
            let center = [0.0, h * 0.5, -0.25];
            let half = [w * 0.5, h * 0.5, 0.25];
            let close = d < 3.0;
            let camera = if row == 2 {
                Camera {
                    eye: [0.0, d * 0.7 + 0.3, d * 0.75],
                    target: [0.0, 0.0, 0.0],
                    fov_y: fov,
                    near: 0.05,
                    far: 4000.0,
                    up: Camera::UP,
                }
            } else if close {
                // Up close: the wall's corner and foot, where its arrises and its dirt are.
                let x = -w * 0.5;
                Camera {
                    eye: [x + 1.0, 1.0, d],
                    target: [x + 0.45, 0.6, 0.0],
                    fov_y: fov,
                    near: 0.05,
                    far: 4000.0,
                    up: Camera::UP,
                }
            } else {
                Camera {
                    eye: [0.0, h * 0.35 + 1.6, d],
                    target: [0.0, h * 0.4, 0.0],
                    fov_y: fov,
                    near: 0.05,
                    far: 4000.0,
                    up: Camera::UP,
                }
            };
            let seed = 0x0003_0005;
            let surface = |i: Instance| {
                i.with_roughness(m.roughness)
                    .with_emissive(m.emissive)
                    .with_pattern(m.pattern, m.unit)
                    .with_wear(0.0)
                    .with_weathering(weathering, seed, 0.0)
            };
            let mut boxes = vec![ground];
            let mut meshes = Vec::new();
            match row {
                0 => boxes.push(surface(Instance::new(center, half, m.color))),
                1 => {
                    let built = Built {
                        pattern: m.pattern,
                        unit: m.unit,
                        roughness: m.roughness,
                        emissive: m.emissive,
                        weathering,
                        along_level: true,
                        seed,
                        ground: 0.0,
                    };
                    let (vertices, indices) = built_box(min, max, &built, m.color);
                    meshes.push(renderer.upload_built(&vertices, &indices));
                }
                _ => {
                    let r = reach * 1.5;
                    boxes.push(surface(Instance::new([0.0, 0.0, 0.0], [r * 0.5, 0.15, r], m.color)));
                }
            }
            let decals = (args.decals && row < 2).then(|| renderer.add_decals(&sample_decals(-w * 0.5)));
            let instances = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }];
            let batches: Vec<MeshBatch> =
                meshes.iter().map(|&mesh| MeshBatch::Transient { mesh, instances: &instances }).collect();
            let frame = Frame {
                vfx: integra_render::Vfx::NONE,
                camera,
                meshes: &batches,
                blades: integra_render::Blades::NONE,
                boxes: &boxes,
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
            // Once to settle what is cached, then timed.
            renderer.render_image(&frame).map_err(|e| e.to_string())?;
            let start = Instant::now();
            let pixels = renderer.render_image(&frame).map_err(|e| e.to_string())?;
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            tiles.push(json!({ "row": what, "distance_m": d, "ms": (ms * 10.0).round() / 10.0 }));
            row_pixels.push(pixels);
            for mesh in meshes {
                renderer.remove_mesh(mesh);
            }
            if let Some(id) = decals {
                renderer.remove_decals(id);
            }
        }
        // Side by side.
        let cols = row_pixels.len();
        let stride = size as usize * 4;
        let mut joined = vec![0u8; stride * cols * size as usize];
        for (c, pixels) in row_pixels.iter().enumerate() {
            for y in 0..size as usize {
                let to = (y * cols + c) * stride;
                joined[to..to + stride].copy_from_slice(&pixels[y * stride..(y + 1) * stride]);
            }
        }
        sheet.push(joined);
    }
    let cols = args.distances.len() as u32;
    let pixels: Vec<u8> = sheet.concat();
    write_png(&args.out, size * cols, size * 3, &pixels)?;
    Ok(json!({
        "out": args.out.display().to_string(),
        "adapter": renderer.adapter_name(),
        "tier": format!("{:?}", renderer.tier()),
        "pattern": m.pattern.name(),
        "unit": m.unit,
        "rows": ["box wall", "built wall", "box top"],
        "distances_m": args.distances,
        "tiles": tiles,
    }))
}
