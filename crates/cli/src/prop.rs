//! `integra prop`: build a prop recipe (integra-props) for a few seeds and render them side by
//! side on a patch of ground in daylight, headlessly, with a report of what was built (triangles
//! and vertices per part and level of detail, bounds, build times, warnings). The look-dev loop
//! of a prop's author: edit the JSON, render, look at the PNG, repeat; `--distance`,
//! `--eye-height` and `--look-height` move the camera in for close-ups.

use std::path::PathBuf;
use std::time::Instant;

use integra_props::{Detail, Prop, Recipe};
use integra_render::{Camera, Frame, Lighting, MeshBatch, MeshId, MeshInstance, MeshVertex, Renderer, Shading};
use serde_json::{Value, json};

use crate::model::write_png;
use crate::parse_size;
use crate::terrain::{SUN, VIEW_TIME, WIND, parse_xyz};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum DetailChoice {
    Full,
    Far,
    Distant,
    Horizon,
    /// Every level, one row each (same camera), top to bottom: full, far, distant, horizon.
    All,
}

#[derive(clap::Args)]
pub struct PropArgs {
    /// The prop recipe (JSON).
    pub recipe: PathBuf,
    /// Where to write the PNG.
    #[arg(long)]
    pub out: PathBuf,
    /// Seed of the first variant; the others take the next seeds.
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// How many variants, side by side.
    #[arg(long, default_value_t = 4)]
    pub variants: u32,
    #[arg(long, value_enum, default_value_t = DetailChoice::Full)]
    pub detail: DetailChoice,
    /// Size of each picture, WIDTHxHEIGHT (with `--detail all`, one per row).
    #[arg(long, value_parser = parse_size, default_value = "1280x720")]
    pub size: (u32, u32),
    /// Distance from the camera to where it looks, metres (default: the variants fill the frame).
    #[arg(long)]
    pub distance: Option<f32>,
    /// Height of the camera's eye above the ground, metres (default: a little above where it
    /// looks, seen slightly from above).
    #[arg(long)]
    pub eye_height: Option<f32>,
    /// Height the camera looks at, metres (default: halfway up the tallest variant).
    #[arg(long)]
    pub look_height: Option<f32>,
    /// Which variant the camera centres on (0 is the first; default: the middle of them all).
    #[arg(long)]
    pub focus: Option<u32>,
    /// Where the camera stands round the props, degrees (0: in front, on +Z; 90: on +X).
    #[arg(long, default_value_t = 25.0, allow_hyphen_values = true)]
    pub yaw: f32,
    /// Direction towards the sun, X,Y,Z (default: the game's, from behind the camera's right;
    /// try `-0.5,0.4,-0.6` to see light through the leaves).
    #[arg(long, value_parser = parse_xyz, allow_hyphen_values = true)]
    pub sun: Option<[f32; 3]>,
    /// Mist density per metre instead of daylight's (0: no mist and no haze either, to judge
    /// colours up close).
    #[arg(long)]
    pub fog: Option<f32>,
}

/// Triangle budgets per level of detail for a prop scattered in thousands (a forest's trees).
const BUDGETS: [(Detail, usize); 4] =
    [(Detail::Full, 15_000), (Detail::Far, 5_000), (Detail::Distant, 1_000), (Detail::Horizon, 250)];

/// The renderer's shading for a prop part's.
pub(crate) fn shading(shading: integra_props::Shading) -> Shading {
    match shading {
        integra_props::Shading::Plain => Shading::Plain,
        integra_props::Shading::Ground => Shading::Ground,
        integra_props::Shading::Stone => Shading::Stone,
        integra_props::Shading::Bark => Shading::Bark,
        integra_props::Shading::Foliage => Shading::Foliage,
    }
}

/// Upload every part of `prop`, each as a mesh with its own shading.
pub(crate) fn upload_prop(renderer: &mut Renderer, prop: &Prop) -> Vec<MeshId> {
    upload_parts(renderer, &prop.parts)
}

/// Upload each of `parts` as a mesh with its own shading.
pub(crate) fn upload_parts(renderer: &mut Renderer, parts: &[integra_props::Part]) -> Vec<MeshId> {
    parts
        .iter()
        .map(|part| {
            let vertices: Vec<MeshVertex> = part
                .vertices
                .iter()
                .map(|v| MeshVertex {
                    position: v.position,
                    normal: v.normal,
                    color: v.color,
                    occlusion: v.occlusion,
                    sway: v.sway,
                    params: v.params,
                })
                .collect();
            renderer.upload_mesh(&vertices, &part.indices, shading(part.shading))
        })
        .collect()
}

/// Where a picture of a plant is aimed: at `at` from `eye`, but past what counts as a picture's
/// subject ([`Camera::SUBJECT_REACH`]), which would have its leaves cleared out of its own way.
pub(crate) fn aimed(eye: [f32; 3], at: [f32; 3]) -> [f32; 3] {
    let way = [0, 1, 2].map(|k| at[k] - eye[k]);
    let past = 2.0 * Camera::SUBJECT_REACH / way.iter().map(|d| d * d).sum::<f32>().sqrt().max(1e-3);
    [0, 1, 2].map(|k| eye[k] + way[k] * past.max(1.0))
}

fn detail_name(detail: Detail) -> &'static str {
    match detail {
        Detail::Full => "full",
        Detail::Far => "far",
        Detail::Distant => "distant",
        Detail::Horizon => "horizon",
    }
}

fn round(value: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (value * k).round() / k
}

/// What a prop built: counts per part, bounds, how long it took.
pub(crate) fn describe(prop: &Prop, seed: u64, build_ms: f64) -> Value {
    let (lo, hi) = prop.bounds;
    let r3 = |v: [f32; 3]| v.map(|x| round(x as f64, 2));
    json!({
        "seed": seed,
        "triangles": prop.triangles(),
        "vertices": prop.parts.iter().map(|p| p.vertices.len()).sum::<usize>(),
        "parts": prop.parts.iter().map(|p| json!({
            "shading": format!("{:?}", p.shading).to_lowercase(),
            "triangles": p.triangles(),
            "vertices": p.vertices.len(),
        })).collect::<Vec<_>>(),
        "bounds": [r3(lo), r3(hi)],
        "build_ms": round(build_ms, 2),
    })
}

/// A square of ground `side` metres across, `cells` to a side, centred on the origin: forest
/// floor (soil and grass).
pub(crate) fn ground_patch(side: f32, cells: u32) -> (Vec<MeshVertex>, Vec<u32>) {
    let color = integra_math::color::hex_linear("#5a6440").unwrap_or([0.1, 0.12, 0.06]);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let row = cells + 1;
    for j in 0..=cells {
        for i in 0..=cells {
            let (x, z) = ((i as f32 / cells as f32 - 0.5) * side, (j as f32 / cells as f32 - 0.5) * side);
            vertices.push(MeshVertex {
                position: [x, 0.0, z],
                normal: [0.0, 1.0, 0.0],
                color,
                occlusion: 1.0,
                sway: 0.0,
                params: [0.0, 0.45, 0.55],
            });
        }
    }
    for j in 0..cells {
        for i in 0..cells {
            let a = j * row + i;
            indices.extend_from_slice(&[a, a + row, a + 1, a + 1, a + row, a + row + 1]);
        }
    }
    (vertices, indices)
}

pub fn run(args: PropArgs) -> Result<Value, String> {
    let text = std::fs::read_to_string(&args.recipe).map_err(|e| format!("{}: {e}", args.recipe.display()))?;
    let recipe = Recipe::from_json(&text).map_err(|e| format!("{}: {e}", args.recipe.display()))?;
    let details: Vec<Detail> = match args.detail {
        DetailChoice::Full => vec![Detail::Full],
        DetailChoice::Far => vec![Detail::Far],
        DetailChoice::Distant => vec![Detail::Distant],
        DetailChoice::Horizon => vec![Detail::Horizon],
        DetailChoice::All => Detail::ALL.to_vec(),
    };
    let count = args.variants.clamp(1, 16) as u64;
    let seeds: Vec<u64> = (0..count).map(|i| args.seed.wrapping_add(i)).collect();
    let mut warnings = Vec::new();

    // Build everything first (and report it, even the levels not drawn).
    let mut built: Vec<(Detail, Vec<Prop>)> = Vec::new();
    let mut levels = serde_json::Map::new();
    for detail in Detail::ALL {
        let mut props = Vec::new();
        let mut variants = Vec::new();
        for &seed in &seeds {
            let start = Instant::now();
            let prop = integra_props::build(&recipe, seed, detail);
            variants.push(describe(&prop, seed, start.elapsed().as_secs_f64() * 1000.0));
            props.push(prop);
        }
        let most = props.iter().map(Prop::triangles).max().unwrap_or(0);
        let mean = props.iter().map(Prop::triangles).sum::<usize>() / props.len().max(1);
        let budget = BUDGETS.iter().find(|(d, _)| *d == detail).map_or(usize::MAX, |b| b.1);
        if most > budget {
            warnings.push(format!(
                "{}: up to {most} triangles, over the {budget} a prop drawn in thousands can afford",
                detail_name(detail)
            ));
        }
        levels.insert(
            detail_name(detail).into(),
            json!({ "max_triangles": most, "mean_triangles": mean, "variants": variants }),
        );
        built.push((detail, props));
    }
    let full = &built[0].1;
    for prop in full {
        let (lo, hi) = prop.bounds;
        let tall = hi[1] - lo[1];
        if lo[1] < -0.35 * tall.max(0.1) || lo[1] > 0.05 * tall.max(0.1) {
            warnings.push(format!("variant {}: its base is at y = {:.2} m, not at the ground", prop.name, lo[1]));
        }
        if prop.parts.is_empty() {
            warnings.push(format!("`{}` built nothing", prop.name));
        }
    }

    // Lay the variants out along X, each in a slot as wide as the widest, centred on the origin.
    let widest =
        full.iter().map(|p| (p.bounds.1[0] - p.bounds.0[0]).max(p.bounds.1[2] - p.bounds.0[2])).fold(0.5f32, f32::max);
    let tallest = full.iter().map(|p| p.bounds.1[1]).fold(0.3f32, f32::max);
    let slot = widest * 1.1;
    let offsets: Vec<f32> = (0..count).map(|i| (i as f32 - (count - 1) as f32 * 0.5) * slot).collect();
    let span = slot * count as f32;

    // The camera: from `yaw` round the props, slightly above, framing them all (or `focus`).
    let (width, height) = args.size;
    let aspect = width as f32 / height as f32;
    let fov_y = 40f32.to_radians();
    let focus_x = args.focus.map_or(0.0, |f| offsets[(f as usize).min(offsets.len() - 1)]);
    let look_y = args.look_height.unwrap_or(tallest * 0.5);
    let fit = {
        let (shown_w, shown_h) = if args.focus.is_some() { (slot, tallest) } else { (span, tallest) };
        let by_width = shown_w * 0.5 / ((fov_y * 0.5).tan() * aspect);
        let by_height = shown_h * 0.55 / (fov_y * 0.5).tan();
        by_width.max(by_height) * 1.08 + widest * 0.5
    };
    let distance = args.distance.unwrap_or(fit).max(0.2);
    let yaw = args.yaw.to_radians();
    let eye_y = args.eye_height.unwrap_or(look_y + distance * 0.12);
    let flat = (distance * distance - (eye_y - look_y).powi(2)).max(0.01).sqrt();
    let target = [focus_x, look_y, 0.0];
    let eye = [focus_x + yaw.sin() * flat, eye_y, yaw.cos() * flat];
    let camera = Camera { eye, target: aimed(eye, target), fov_y, near: 0.05, far: 4000.0, up: Camera::UP };
    let reach = distance + span;
    let mut lighting =
        Lighting { shadow_distance: (reach * 1.5).max(20.0), ..Lighting::daylight(args.sun.unwrap_or(SUN)) };
    if let Some(density) = args.fog {
        lighting.fog.density = density.max(0.0);
        if density <= 0.0 {
            lighting.fog.haze = 0.0;
        }
    }

    let start = Instant::now();
    let mut renderer = pollster::block_on(Renderer::headless(width, height, integra_render::Settings::default()))
        .map_err(|e| e.to_string())?;
    let (ground_vertices, ground_indices) = ground_patch((reach * 4.0).max(60.0), 160);
    let ground = renderer.upload_mesh(&ground_vertices, &ground_indices, Shading::Ground);
    const IDENTITY: [[f32; 4]; 4] =
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let ground_instance = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }];
    let mut sheet = Vec::new();
    for (_, props) in built.iter().filter(|(d, _)| details.contains(d)) {
        let mut batches: Vec<(MeshId, Vec<MeshInstance>)> = vec![(ground, ground_instance.to_vec())];
        let mut uploaded = Vec::new();
        for (prop, x) in props.iter().zip(&offsets) {
            let mut transform = IDENTITY;
            transform[3] = [*x, 0.0, 0.0, 1.0];
            for id in upload_prop(&mut renderer, prop) {
                batches.push((id, vec![MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }]));
                uploaded.push(id);
            }
        }
        let meshes: Vec<MeshBatch> =
            batches.iter().map(|(mesh, instances)| MeshBatch::Transient { mesh: *mesh, instances }).collect();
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
        for id in uploaded {
            renderer.remove_mesh(id);
        }
    }
    let rows = sheet.len() as u32 / (width * height * 4);
    write_png(&args.out, width, height * rows, &sheet)?;

    Ok(json!({
        "recipe": args.recipe.display().to_string(),
        "name": recipe.name,
        "kind": if recipe.plant.is_some() { "plant" } else { "rock" },
        "seeds": seeds,
        "details": levels,
        "out": args.out.display().to_string(),
        "camera": { "eye": eye.map(|v| round(v as f64, 2)), "target": target.map(|v| round(v as f64, 2)) },
        "adapter": renderer.adapter_name(),
        "render_ms": round(start.elapsed().as_secs_f64() * 1000.0, 1),
        "warnings": warnings,
    }))
}
