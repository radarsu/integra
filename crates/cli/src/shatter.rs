//! `integra shatter`: break something into pieces of itself (`integra-fracture`) and render the
//! break over time as the renderer draws it (`integra_render`'s shattered meshes, every piece's
//! flight worked out in the vertex shader), headlessly: a contact sheet with a row for each
//! fragment count (by default the game's presets' most: low, medium, high, max) and a column for
//! each moment after the blow, and a report of what the fracture made and what it cost.
//!
//! What is broken: a prop recipe's rock (its stone, at full detail: what a boulder's break draws)
//! or, without a recipe, a block a metre across (`Fracturer::hull`: a structure's piece). The blow
//! lands high on the side facing the camera and pushes away from it; the pieces land on the
//! ground and fade as `Launch::new` has them. The look-dev loop of breaking things: change the
//! fracture or the motion, render, look at the sheet, repeat.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use integra_fracture::{Fracturer, Point, Region, Sites};
use integra_props::{Detail, Recipe};
use integra_render::{Camera, Frame, Launch, Lighting, MeshBatch, MeshInstance, MeshVertex, Renderer, Shading, Shattered};
use serde_json::{Value, json};

use crate::model::write_png;
use crate::parse_size;
use crate::prop::ground_patch;
use crate::terrain::{SUN, VIEW_TIME, WIND};

#[derive(clap::Args)]
pub struct ShatterArgs {
    /// A prop recipe (JSON) whose rock is broken; without one (and no `--model`), a block a metre
    /// across.
    pub recipe: Option<PathBuf>,
    /// An integra-model recipe to break instead: baked, its vertex colours its materials', drawn
    /// plain (a prop kind's model, as the game breaks it).
    #[arg(long)]
    pub model: Option<PathBuf>,
    /// The half extents to fit `--model` to, X,Y,Z (a prop kind's `half`, as the game draws it).
    #[arg(long, value_parser = crate::terrain::parse_xyz)]
    pub half: Option<[f32; 3]>,
    /// The colour of a `--model`'s inside, linear R,G,B (default: pale wood).
    #[arg(long, value_parser = crate::terrain::parse_xyz)]
    pub inside: Option<[f32; 3]>,
    /// Where to write the PNG.
    #[arg(long)]
    pub out: PathBuf,
    /// The recipe's variant, and the fracture's seed.
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// How many pieces, one row each (default: the game's presets' most, `data/vfx/shatter.json`:
    /// low, medium, high, max).
    #[arg(long, value_delimiter = ',', default_value = "6,14,32,64")]
    pub fragments: Vec<usize>,
    /// Seconds after the blow, one column each.
    #[arg(long, value_delimiter = ',', default_value = "0,0.1,0.25,0.5,1,2,3.9")]
    pub times: Vec<f32>,
    /// Size of each picture, WIDTHxHEIGHT.
    #[arg(long, value_parser = parse_size, default_value = "400x300")]
    pub size: (u32, u32),
    /// How fast the blow throws what it strikes, m/s.
    #[arg(long, default_value_t = 6.0)]
    pub speed: f32,
    /// Where the camera stands round it, degrees (0: in front, on +Z).
    #[arg(long, default_value_t = 30.0, allow_hyphen_values = true)]
    pub yaw: f32,
    /// Time it instead, on a GPU with timestamp queries: each row's load (`--objects` of the
    /// break at its `--fragments` count, mid-flight, casting shadows as `--shadows` says) drawn
    /// against the stage alone, the marginal GPU milliseconds of a frame (the median over
    /// `--repeats` interleaved pairs of batches of `--frames` frames). No picture is written.
    #[arg(long)]
    pub bench: bool,
    /// How many objects broken at once, a row each (default: the game's presets' most).
    #[arg(long, value_delimiter = ',', default_value = "2,4,8,16")]
    pub objects: Vec<usize>,
    /// Whether their pieces cast shadows, a row each (default: the game's presets').
    #[arg(long, value_delimiter = ',', default_value = "false,false,true,true")]
    pub shadows: Vec<bool>,
    /// Interleaved pairs of batches (with the load, without) each row's median is taken over.
    #[arg(long, default_value_t = 5)]
    pub repeats: usize,
    /// Frames a batch.
    #[arg(long, default_value_t = 30)]
    pub frames: usize,
}

impl ShatterArgs {
    /// The colour of what a break bares.
    fn inside_color(&self) -> [f32; 3] {
        if self.model.is_some() { self.inside.unwrap_or(PALE_WOOD) } else { FRESH_STONE }
    }
}

/// The colour of fresh-broken stone inside a rock: paler than its weathered face, no moss.
const FRESH_STONE: [f32; 3] = [0.30, 0.29, 0.27];
/// The inside of broken wood (linear).
const PALE_WOOD: [f32; 3] = [0.52, 0.36, 0.2];

/// Fit `vertices` to the box of half extents `half` round the origin, as a prop's model is fitted
/// to its body: scaled on each axis, its normals turned with it.
fn fit(vertices: &mut [MeshVertex], half: [f32; 3]) {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in vertices.iter() {
        for a in 0..3 {
            lo[a] = lo[a].min(v.position[a]);
            hi[a] = hi[a].max(v.position[a]);
        }
    }
    let scale: [f32; 3] = std::array::from_fn(|a| half[a] * 2.0 / (hi[a] - lo[a]).max(1e-6));
    for v in vertices.iter_mut() {
        v.position = std::array::from_fn(|a| (v.position[a] - (lo[a] + hi[a]) * 0.5) * scale[a] + if a == 1 { half[1] } else { 0.0 });
        let n: [f32; 3] = std::array::from_fn(|a| v.normal[a] / scale[a]);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
        v.normal = n.map(|x| x / len);
    }
}

pub fn run(args: ShatterArgs) -> Result<Value, String> {
    // What is broken, and how each count breaks it.
    let (name, mesh, shading) = match (&args.model, &args.recipe) {
        (Some(path), _) => {
            let absolute = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let model = integra_model::load(&absolute.to_string_lossy().replace('\\', "/"), &crate::model::Disk)
                .map_err(|e| e.to_string())?;
            let baked = integra_model::bake(&model)?;
            let mut vertices = integra_render::baked_mesh(&baked);
            if let Some(half) = args.half {
                fit(&mut vertices, half);
            }
            (path.display().to_string(), Some((vertices, baked.indices.clone())), Shading::Plain)
        }
        (None, Some(path)) => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let recipe = Recipe::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            let prop = integra_props::build(&recipe, args.seed, Detail::Full);
            let part = prop
                .parts
                .iter()
                .find(|p| p.shading == integra_props::Shading::Stone)
                .ok_or_else(|| format!("`{}` has no stone to break", recipe.name))?;
            let vertices: Vec<MeshVertex> = part
                .vertices
                .iter()
                .map(|v| MeshVertex {
                    position: v.position,
                    normal: v.normal,
                    color: v.color,
                    occlusion: v.occlusion,
                    sway: 0.0,
                    params: v.params,
                })
                .collect();
            (recipe.name, Some((vertices, part.indices.clone())), Shading::Stone)
        }
        (None, None) => ("a block".to_string(), None, Shading::Stone),
    };
    let inside_color = args.inside_color();
    let inside = |p: Point| MeshVertex { position: p.position, normal: p.normal, color: inside_color, occlusion: 0.85, sway: 0.0, params: [0.0; 3] };
    let block = |p: Point| MeshVertex {
        color: if p.broken { FRESH_STONE } else { [0.2, 0.19, 0.18] },
        params: [0.0; 3],
        ..MeshVertex::new(p.position, p.normal, [0.0; 3])
    };
    let region_start = Instant::now();
    let region = match &mesh {
        Some((vertices, _)) => Region::hull_of_mesh(vertices),
        None => Region::of_box([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]),
    };
    let region_us = region_start.elapsed().as_secs_f64() * 1e6;
    let (lo, hi) = region.bounds();
    let centre = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
    let radius = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() * 0.5;

    // The camera: from `yaw` round it, a little above, room for the pieces to fly.
    let (width, height) = args.size;
    let yaw = args.yaw.to_radians();
    let distance = radius * 6.0 + 2.0;
    let target = [centre[0], centre[1] * 0.6, centre[2]];
    let eye = [target[0] + yaw.sin() * distance, target[1] + distance * 0.45, target[2] + yaw.cos() * distance];
    let camera = Camera { eye, target, fov_y: 40f32.to_radians(), near: 0.05, far: 2000.0, up: Camera::UP };
    // The blow: high on the side facing the camera, pushing away from it.
    let toward = [yaw.sin(), 0.0, yaw.cos()];
    let impact = [centre[0] + toward[0] * (hi[0] - lo[0]) * 0.4, lo[1] + (hi[1] - lo[1]) * 0.75, centre[2] + toward[2] * (hi[2] - lo[2]) * 0.4];
    let push = [-toward[0] * 0.45, 0.0, -toward[2] * 0.45];

    let start = Instant::now();
    let mut settings = integra_render::Settings::default();
    if args.bench {
        settings.gpu_timing = true;
        settings.auto_exposure = false;
    }
    let mut renderer = pollster::block_on(Renderer::headless(width, height, settings)).map_err(|e| e.to_string())?;
    let (ground_vertices, ground_indices) = ground_patch(distance * if args.bench { 8.0 } else { 4.0 }, 120);
    let ground = renderer.upload_mesh(&ground_vertices, &ground_indices, Shading::Ground);
    const IDENTITY: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let ground_instance = [MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] }];
    let meshes = [MeshBatch::Transient { mesh: ground, instances: &ground_instance }];
    let lighting = Lighting { shadow_distance: distance * 3.0, ..Lighting::daylight(SUN) };
    if args.bench {
        return bench(&args, &mut renderer, &name, mesh.as_ref(), &region, (impact, push, radius), shading, &meshes, lighting);
    }

    let mut fracturer = Fracturer::new();
    let (columns, rows) = (args.times.len() as u32, args.fragments.len() as u32);
    let mut sheet = vec![0u8; (width * columns * height * rows * 4) as usize];
    let mut report = Vec::new();
    for (row, &count) in args.fragments.iter().enumerate() {
        let fracture_start = Instant::now();
        let sites = Sites::scatter(&region, count, args.seed, Some(impact));
        let fractured = match &mesh {
            Some((vertices, indices)) => fracturer.mesh(&sites, vertices, indices, inside),
            None => fracturer.hull(&region, &sites, block),
        };
        let fracture_us = fracture_start.elapsed().as_secs_f64() * 1e6;
        let fractured = Rc::new(fractured);
        let id = renderer.upload_shattered(&fractured, shading);
        let launch = Launch { push, seed: args.seed as u32, ..Launch::new([0.0; 3], impact, args.speed, radius, 0.0) };
        let mut draws = 0;
        for (column, &age) in args.times.iter().enumerate() {
            let shattered = [Shattered { mesh: id, launch, age }];
            let frame = frame(camera, &meshes, &shattered, lighting);
            let picture = renderer.render_image(&frame).map_err(|e| e.to_string())?;
            draws = draws.max(renderer.shattered_draws(0));
            // Into its place on the sheet.
            let stride = (width * columns * 4) as usize;
            for y in 0..height as usize {
                let from = &picture[y * width as usize * 4..(y + 1) * width as usize * 4];
                let at = (row * height as usize + y) * stride + column * width as usize * 4;
                sheet[at..at + from.len()].copy_from_slice(from);
            }
        }
        renderer.remove_shattered(id);
        report.push(json!({
            "asked": count,
            "fragments": fractured.fragments.len(),
            "triangles": fractured.triangles(),
            "vertices": fractured.vertices.len(),
            "fracture_us": fracture_us.round(),
            "draws_per_pass": draws,
            "smallest": fractured.fragments.iter().map(|f| f.volume).fold(f32::MAX, f32::min),
            "largest": fractured.fragments.iter().map(|f| f.volume).fold(0.0, f32::max),
        }));
    }
    write_png(&args.out, width * columns, height * rows, &sheet)?;
    Ok(json!({
        "broken": name,
        "region_us": region_us.round(),
        "rows": report,
        "times": args.times,
        "out": args.out.display().to_string(),
        "adapter": renderer.adapter_name(),
        "render_ms": (start.elapsed().as_secs_f64() * 1000.0).round(),
    }))
}

/// The stage seen by `camera` (its `meshes`, in `lighting`), with `shattered`.
fn frame<'a>(camera: Camera, meshes: &'a [MeshBatch<'a>], shattered: &'a [Shattered], lighting: Lighting) -> Frame<'a> {
    Frame {
        vfx: integra_render::Vfx { shattered, ..integra_render::Vfx::NONE },
        camera,
        meshes,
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
    }
}

/// The median of `xs` (none if empty).
fn median(xs: &mut [f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    Some(xs[xs.len() / 2])
}

/// Frames timed after two to settle: `frames` of them drawn as `frame` says, their GPU totals
/// (each frame told by its number; a few more drawn while the last timings come back).
fn batch(renderer: &mut Renderer, frame: &Frame, frames: usize) -> Result<Vec<f64>, String> {
    let from = renderer.submitted_frames() + 2;
    let to = from + frames as u64;
    let (mut newest, mut out) = (0, Vec::new());
    for k in 0..frames + 2 + 16 {
        renderer.draw(frame).map_err(|e| e.to_string())?;
        renderer.finish().map_err(|e| e.to_string())?;
        if let Some(t) = renderer.gpu_timings()
            && t.frame > newest
        {
            newest = t.frame;
            if t.frame > from && t.frame <= to {
                out.push(t.total_ms as f64);
            }
        }
        if k + 1 >= frames + 2 && newest >= to {
            break;
        }
    }
    Ok(out)
}

/// What `with` costs a frame over `base`: `repeats` pairs of batches, their order turned each
/// pair; the median, least and most of the pairs' differences, and the base's median.
fn marginal(renderer: &mut Renderer, base: &Frame, with: &Frame, repeats: usize, frames: usize) -> Result<Value, String> {
    for _ in 0..10 {
        renderer.draw(with).map_err(|e| e.to_string())?;
        renderer.finish().map_err(|e| e.to_string())?;
        renderer.gpu_timings();
    }
    let (mut deltas, mut bases) = (Vec::new(), Vec::new());
    for r in 0..repeats.max(1) {
        let (mut a, mut b) = if r % 2 == 0 {
            let a = batch(renderer, base, frames)?;
            (a, batch(renderer, with, frames)?)
        } else {
            let b = batch(renderer, with, frames)?;
            (batch(renderer, base, frames)?, b)
        };
        if let (Some(ma), Some(mb)) = (median(&mut a), median(&mut b)) {
            deltas.push(mb - ma);
            bases.push(ma);
        }
    }
    let round = |x: f64| (x * 1000.0).round() / 1000.0;
    let least = deltas.iter().copied().fold(f64::MAX, f64::min);
    let most = deltas.iter().copied().fold(f64::MIN, f64::max);
    Ok(json!({
        "marginal_ms": median(&mut deltas).map(round),
        "least_ms": round(least),
        "most_ms": round(most),
        "stage_ms": median(&mut bases).map(round),
    }))
}

/// `--bench`: each row's load drawn against the stage alone, timed on the GPU (see the args).
#[allow(clippy::too_many_arguments)]
fn bench(
    args: &ShatterArgs,
    renderer: &mut Renderer,
    name: &str,
    mesh: Option<&(Vec<MeshVertex>, Vec<u32>)>,
    region: &Region,
    (impact, push, radius): ([f32; 3], [f32; 3], f32),
    shading: Shading,
    meshes: &[MeshBatch<'_>],
    lighting: Lighting,
) -> Result<Value, String> {
    if !renderer.gpu_timed() {
        return Err(format!("{}: no timestamp queries (tier {:?}), nothing can be timed", renderer.adapter_name(), renderer.tier()));
    }
    let inside_color = args.inside_color();
    let inside = |p: Point| MeshVertex { position: p.position, normal: p.normal, color: inside_color, occlusion: 0.85, sway: 0.0, params: [0.0; 3] };
    let block = |p: Point| MeshVertex { color: if p.broken { FRESH_STONE } else { [0.2, 0.19, 0.18] }, ..MeshVertex::new(p.position, p.normal, [0.0; 3]) };
    // A grid four across, the objects a little apart; seen whole from `--yaw`, a little above.
    let step = radius * 2.6;
    let yaw = args.yaw.to_radians();
    let target = [0.0, radius * 0.5, -1.5 * step];
    let d = step * 5.0 + radius * 4.0;
    let eye = [target[0] + yaw.sin() * d, target[1] + d * 0.45, target[2] + yaw.cos() * d];
    let camera = Camera { eye, target, fov_y: 40f32.to_radians(), near: 0.05, far: 2000.0, up: Camera::UP };
    let mut fracturer = Fracturer::new();
    let mut rows = Vec::new();
    for (k, &count) in args.fragments.iter().enumerate() {
        let objects = args.objects.get(k).copied().unwrap_or(1);
        let shadows = args.shadows.get(k).copied().unwrap_or(true);
        let sites = Sites::scatter(region, count, args.seed, Some(impact));
        let fractured = match mesh {
            Some((vertices, indices)) => fracturer.mesh(&sites, vertices, indices, inside),
            None => fracturer.hull(region, &sites, block),
        };
        let id = renderer.upload_shattered(&fractured, shading);
        // Each in flight, at a moment of its own.
        let shattered: Vec<Shattered> = (0..objects)
            .map(|o| {
                let at = [((o % 4) as f32 - 1.5) * step, 0.0, -((o / 4) as f32) * step];
                let hit = [at[0] + impact[0], impact[1], at[2] + impact[2]];
                let launch = Launch { push, seed: (args.seed as u32).wrapping_add(o as u32), shadows, ..Launch::new(at, hit, args.speed, radius, 0.0) };
                Shattered { mesh: id, launch, age: 0.3 + 0.15 * (o % 6) as f32 }
            })
            .collect();
        let base = frame(camera, meshes, &[], lighting);
        let with = frame(camera, meshes, &shattered, lighting);
        let gpu = marginal(renderer, &base, &with, args.repeats, args.frames)?;
        let draws = renderer.shattered_draws(0);
        renderer.remove_shattered(id);
        rows.push(json!({
            "objects": objects,
            "fragments": fractured.fragments.len(),
            "triangles": fractured.triangles() * objects,
            "shadows": shadows,
            "draws_in_the_scene": draws,
            "gpu": gpu,
        }));
    }
    let (w, h) = args.size;
    Ok(json!({ "broken": name, "bench": rows, "size": [w, h], "adapter": renderer.adapter_name() }))
}
