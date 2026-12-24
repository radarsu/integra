//! `integra terrain`: generate a map from a terrain recipe (integra-terrain) and report on it,
//! draw it from above (`--map`) and render it in 3D (`--view`), headlessly. How an author, a
//! language model included, sees what a recipe makes and how long it takes.
//!
//! The pieces ([`generate`], [`report`], [`write_map`], [`render_view`]) are separate so other
//! commands can add their own marks and boxes to the same pictures.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use integra_math::vec::{UP, cross, distance, dot, normalize_or, sub};
use integra_render::{
    Blades, Camera, Fog, Frame, Lighting, MeshBatch, MeshId, MeshInstance, MeshVertex, Renderer, Shading,
};
use integra_terrain::cover::{self, Cover};
use integra_terrain::preview::{self, Mark};
use integra_terrain::{Land, PropLayer, Props, Recipe, STAGES, Terrain, mesh};
use serde_json::{Value, json};

use crate::model::{Disk, write_png};
use crate::parse_size;

mod setpieces;

#[derive(clap::Args)]
pub struct TerrainArgs {
    /// The terrain recipe (JSON).
    pub recipe: PathBuf,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// A JSON merge patch over the recipe (inline JSON, or a file holding it), e.g.
    /// '{"size": [384, 384]}'.
    #[arg(long)]
    pub patch: Option<String>,
    /// Draw the map from above (zones, hill shading, 5 m contours, water, props) into this PNG.
    #[arg(long)]
    pub map: Option<PathBuf>,
    /// Pixels per metre of the --map picture.
    #[arg(long, default_value_t = 3.0)]
    pub px_per_m: f32,
    /// Render the map in 3D (ground, water, props) into this PNG (on the strongest adapter allowed:
    /// only a CPU one on WSL unless INTEGRA_GPU=host, as scripts/render.sh sets it; set INTEGRA_ADAPTER to pick an adapter by name).
    #[arg(long)]
    pub view: Option<PathBuf>,
    /// aerial: the whole map from high in the south-east; ground: at eye height.
    #[arg(long, value_enum, default_value_t = CameraKind::Aerial)]
    pub camera: CameraKind,
    /// Where a ground camera stands, world X,Z (default: a third of the way from the centre to
    /// the +Z edge).
    #[arg(long, value_parser = parse_xz, allow_hyphen_values = true)]
    pub at: Option<[f32; 2]>,
    /// Where a ground camera looks, world X,Z (default: the map's centre), at eye height.
    #[arg(long, value_parser = parse_xz, allow_hyphen_values = true)]
    pub toward: Option<[f32; 2]>,
    /// Size of the --view image, WIDTHxHEIGHT.
    #[arg(long, value_parser = parse_size, default_value = "1280x720")]
    pub size: (u32, u32),
    /// Height of a ground camera over the ground, metres (1.7: eye height; 3: a game's
    /// third-person camera).
    #[arg(long, default_value_t = EYE)]
    pub eye_height: f32,
    /// Ground cover (the recipe's `cover` blades) in a ground view: the share of its density
    /// drawn, 0 (none) to 1.
    #[arg(long, default_value_t = 1.0)]
    pub cover: f32,
    /// How far from the camera ground cover reaches, metres: it thins out beyond a quarter of
    /// it and is gone by this distance.
    #[arg(long, default_value_t = COVER_REACH)]
    pub cover_reach: f32,
    /// After the --view still, draw this many real-time frames (one sample each, as on a screen)
    /// and report their times: wall-clock, and per pass on the GPU (where the adapter has
    /// timestamp queries) with what each pass drew. A CPU rasteriser's GPU times are its own
    /// emulation's.
    #[arg(long, default_value_t = 0)]
    pub frames: u32,
    /// Draw the scene at this share of the --view size, per side, and upscale it (below 1) or
    /// average it down (above 1), as the game's render scale does.
    #[arg(long, default_value_t = 1.0)]
    pub render_scale: f32,
    /// The moment the view is drawn at, seconds (waves, swaying plants, drifting clouds).
    #[arg(long, default_value_t = VIEW_TIME)]
    pub time: f32,
    /// The outdoor air to draw the view in (`FILE` or `FILE#/json/pointer`, see `air.rs`), at
    /// its time --moment, instead of a fair day with the view's own sun.
    #[arg(long)]
    pub air: Option<String>,
    /// Which of the --air's times of day to draw (e.g. hero, dusk).
    #[arg(long, default_value = "hero", requires = "air")]
    pub moment: String,
    /// Light shafts in mist and haze (`High` tier only), as a quality preset sets them.
    #[arg(long, value_enum)]
    pub volumetrics: Option<VolumetricsKind>,
    /// Wind over the ground, X,Z metres per second (2.5,0.8: a light breeze).
    #[arg(long, value_parser = parse_xz, allow_hyphen_values = true, default_value = "2.5,0.8")]
    pub wind: [f32; 2],
    /// Plan a town on the map from this settlement recipe (integra-settlement): it grades and
    /// paints the land, props keep off what it builds, and the report, --map and --view show it,
    /// every building a plain block of its size (a game's own style is the game's).
    #[arg(long)]
    pub settlement: Option<PathBuf>,
    /// Where the town's plaza is, world X,Z (default: where the town would best have it).
    #[arg(long, value_parser = parse_xz, allow_hyphen_values = true)]
    pub core: Option<[f32; 2]>,
    /// Compose set pieces along the path of the recipe's course from this book (integra-setpieces):
    /// props keep off what it stands, --map marks every piece, thing and trail, --view stands each
    /// thing as a named block of its size, and the report says why each piece is where it is, and
    /// why each one left out is not there.
    #[arg(long, conflicts_with = "settlement")]
    pub setpieces: Option<PathBuf>,
    /// What is said of the road the --setpieces are composed on, by commas (`wood,stone`): a tale
    /// may be told only on roads of which one of its words is said.
    #[arg(long, value_delimiter = ',', requires = "setpieces")]
    pub words: Vec<String>,
    /// Make the ground destructible matter (integra-matter) from this config (e.g. a game's
    /// `terrain/matter/default.json`) and draw it as clients do: the heightfield with holes,
    /// dug and stamped brick columns meshed from their voxels.
    #[arg(long)]
    pub matter: Option<PathBuf>,
    /// A JSON merge patch over the --matter config, e.g. '{"stamps": [...]}'.
    #[arg(long, requires = "matter")]
    pub matter_patch: Option<String>,
    /// Dig a crater before drawing (repeatable): X,Z,RADIUS[,STRENGTH], a sphere centred on the
    /// land's surface (strength 1: an explosion; default 3).
    #[arg(long = "dig", value_parser = parse_dig, allow_hyphen_values = true, requires = "matter")]
    pub digs: Vec<[f32; 4]>,
}

fn parse_dig(text: &str) -> Result<[f32; 4], String> {
    let parts: Vec<f32> = text
        .split(',')
        .map(|p| p.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{text}: {e}"))?;
    match parts[..] {
        [x, z, r] => Ok([x, z, r, 3.0]),
        [x, z, r, s] => Ok([x, z, r, s]),
        _ => Err(format!("{text}: expected X,Z,RADIUS[,STRENGTH]")),
    }
}

/// Where ground cover is gone by default, metres.
pub(crate) const COVER_REACH: f32 = 55.0;
/// Side of the squares ground cover is generated and drawn in, metres.
pub(crate) const COVER_CHUNK: u32 = 16;

/// What a view draws besides the map, and how.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewOptions<'a> {
    /// A town drawn with it: its boxes and its buildings' meshes, dressed and weathered as a
    /// game draws them ([`crate::settlement::instances`], [`crate::settlement::meshes`]).
    pub town: Option<&'a integra_settlement::Settlement>,
    /// Set pieces drawn with it, as named blocks.
    pub setpieces: Option<&'a setpieces::Composed>,
    pub cover: CoverChoice,
    /// Real-time frames to time after the still (0: none).
    pub frames: u32,
    /// The renderer's render scale (`integra_render::Settings::render_scale`).
    pub render_scale: f32,
    /// The moment drawn and the wind blowing (see `integra_render::Frame`).
    pub time: f32,
    pub wind: [f32; 2],
    /// The ground as destructible matter, drawn from its voxels where it was dug or stamped.
    pub matter: Option<&'a integra_matter::Matter>,
    /// The air to draw in (else a fair day with the view's own sun), and the volumetric light
    /// (else the renderer's default).
    pub outdoors: Option<integra_render::Outdoors>,
    pub volumetrics: Option<integra_render::Volumetrics>,
}

/// How ground cover is drawn in a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CoverChoice {
    /// Share of the recipe's density, 0..1.
    pub density: f32,
    /// Gone by this distance, metres.
    pub reach: f32,
}

impl CoverChoice {
    /// The distances blades thin out between (see `integra_render::Blades::fade`).
    pub(crate) fn fade(&self) -> [f32; 2] {
        [self.reach * 0.25, self.reach]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum VolumetricsKind {
    Off,
    Half,
    Full,
}

impl VolumetricsKind {
    pub(crate) fn render(self) -> integra_render::Volumetrics {
        match self {
            VolumetricsKind::Off => integra_render::Volumetrics::Off,
            VolumetricsKind::Half => integra_render::Volumetrics::Half,
            VolumetricsKind::Full => integra_render::Volumetrics::Full,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum CameraKind {
    Aerial,
    Ground,
}

/// Where a view is seen from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CameraChoice {
    /// From high in the south-east (+X, +Z), the whole map in frame.
    Aerial,
    /// `eye` metres (1.7: eye height) over `at`, looking at eye height over `toward`.
    Ground { at: Option<[f32; 2]>, toward: Option<[f32; 2]>, eye: f32 },
}

fn parse_xz(text: &str) -> Result<[f32; 2], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    let [x, z] = parts[..] else { return Err(format!("`{text}`: expected X,Z")) };
    let number = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(format!("`{text}`: expected X,Z"));
    Ok([number(x)?, number(z)?])
}

/// `X,Y,Z`, three finite numbers.
pub(crate) fn parse_xyz(text: &str) -> Result<[f32; 3], String> {
    let parts: Vec<Option<f32>> =
        text.split(',').map(|s| s.trim().parse::<f32>().ok().filter(|v| v.is_finite())).collect();
    match parts[..] {
        [Some(x), Some(y), Some(z)] => Ok([x, y, z]),
        _ => Err(format!("`{text}`: expected X,Y,Z")),
    }
}

/// A generated map and how long each step took, in milliseconds, in order.
pub(crate) struct Generated {
    pub terrain: Terrain,
    pub timings: Vec<(&'static str, f64)>,
}

/// Read a recipe (with an optional patch, inline JSON or a file), shape its land and scatter its
/// props with nothing kept clear, timing every stage.
pub(crate) fn generate(recipe: &Path, seed: u64, patch: Option<&str>) -> Result<Generated, String> {
    let text = std::fs::read_to_string(recipe).map_err(|e| format!("{}: {e}", recipe.display()))?;
    let parsed = match patch {
        None => Recipe::from_json(&text),
        Some(patch) => {
            let value: Value = match serde_json::from_str(patch) {
                Ok(value) => value,
                Err(inline) => {
                    let file = std::fs::read_to_string(patch)
                        .map_err(|_| format!("--patch: neither JSON ({inline}) nor a readable file"))?;
                    serde_json::from_str(&file).map_err(|e| format!("--patch {patch}: {e}"))?
                }
            };
            Recipe::patched(&text, &value)
        }
    };
    let parsed = parsed.map_err(|e| format!("{}: {e}", recipe.display()))?;

    let start = Instant::now();
    let mut timings = Vec::new();
    let mut last = start;
    let land = Land::shape_with(&parsed, seed, &mut |stage| {
        let now = Instant::now();
        timings.push((stage, ms(now - last)));
        last = now;
    });
    let props = land.scatter(&[]);
    timings.push(("scatter", ms(last.elapsed())));
    timings.push(("total", ms(start.elapsed())));
    debug_assert_eq!(timings.len(), STAGES.len() + 2);
    Ok(Generated { terrain: Terrain { land, props }, timings })
}

fn ms(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn round(value: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (value * k).round() / k
}

/// The JSON report on a generated map: what it is, how long it took, its relief, water, zones and
/// props. Callers add their own fields (output paths, sites).
pub(crate) fn report(recipe: &Path, generated: &Generated, warnings: &[String]) -> Value {
    let Terrain { land, props } = &generated.terrain;
    let frame = land.frame();
    let samples = land.zones.data.len().max(1) as f64;
    let (low, high) = land.ground.range();
    let mut per_zone = vec![0usize; land.recipe.zones.rules.len()];
    for &zone in &land.zones.data {
        if let Some(count) = per_zone.get_mut(zone as usize) {
            *count += 1;
        }
    }
    let wet = land.hydrology.lake.data.iter().filter(|&&l| l != 0).count();
    let timings: serde_json::Map<String, Value> =
        generated.timings.iter().map(|&(name, ms)| (name.to_string(), json!(round(ms, 1)))).collect();
    let counts = props.counts();
    json!({
        "recipe": recipe.display().to_string(),
        "name": land.recipe.name,
        "seed": land.seed,
        "fingerprint": format!("{:016x}", generated.terrain.fingerprint()),
        "size": land.recipe.size,
        "samples": [frame.nx, frame.nz],
        "timings_ms": timings,
        "height": { "min": round(low as f64, 2), "max": round(high as f64, 2) },
        "lakes": land.hydrology.lakes.iter().map(|l| json!({
            "level": round(l.level as f64, 2),
            "area": round(l.area as f64, 0),
            "depth": round(l.depth as f64, 2),
            "centre": [round(l.centre[0] as f64, 1), round(l.centre[1] as f64, 1)],
        })).collect::<Vec<_>>(),
        "water_share": round(wet as f64 / samples, 4),
        "zones": land.recipe.zones.rules.iter().zip(&per_zone).map(|(rule, &count)| json!({
            "name": rule.name,
            "share": round(count as f64 / samples, 4),
        })).collect::<Vec<_>>(),
        "props": props.layers.iter().zip(&counts).map(|(layer, &count)| json!({
            "name": layer.name,
            "count": count,
            "solid": layer.solid,
            "model": layer.model,
        })).collect::<Vec<_>>(),
        "warnings": warnings,
    })
}

/// The largest side of a --map picture, pixels.
const MAX_MAP_SIDE: f32 = 8192.0;

/// Draw the map from above at `px_per_m` (lowered, with a warning, if the picture would be
/// huge), with 5 m contours, the props and `marks`, into a PNG. Returns its size.
pub(crate) fn write_map(
    land: &Land,
    props: &Props,
    marks: &[Mark],
    px_per_m: f32,
    out: &Path,
    warnings: &mut Vec<String>,
) -> Result<(u32, u32), String> {
    let [x0, z0, x1, z1] = land.frame().bounds();
    let widest = (x1 - x0).max(z1 - z0).max(1.0);
    let mut px = if px_per_m.is_finite() && px_per_m > 0.0 { px_per_m } else { 3.0 };
    if widest * px > MAX_MAP_SIDE {
        px = MAX_MAP_SIDE / widest;
        warnings.push(format!("--px-per-m {px_per_m} makes too big a map; drawn at {px:.2}"));
    }
    let image = preview::top_down(land, Some(props), marks, px, 5.0);
    write_png(out, image.width, image.height, &image.pixels)?;
    Ok((image.width, image.height))
}

// ---- 3D view --------------------------------------------------------------------------------

/// Eye height of the ground camera, metres.
const EYE: f32 = 1.7;

/// A rendered view: RGBA8, sRGB, rows top to bottom.
pub(crate) struct View {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The GPU adapter that drew it.
    pub adapter: String,
    /// What was drawn of the ground cover.
    pub stats: Value,
    /// Real-time frame times, when asked for.
    pub timing: Option<Value>,
}

/// Render the map in 3D: ground, lakes, every prop layer, ground cover near a ground camera and
/// the options' boxes, seen from `camera` (then time real-time frames if the options ask); see
/// [`upload_terrain`] for how props are drawn.
pub(crate) fn render_view(
    land: &Land,
    props: &Props,
    models: Models,
    camera: &CameraChoice,
    size: (u32, u32),
    options: &ViewOptions,
    warnings: &mut Vec<String>,
) -> Result<View, String> {
    let ViewOptions { town, setpieces, cover, frames, render_scale, time, wind, matter, outdoors, volumetrics } =
        *options;
    let defaults = integra_render::Settings::default();
    let settings =
        integra_render::Settings { render_scale, volumetrics: volumetrics.unwrap_or(defaults.volumetrics), ..defaults };
    let mut renderer = pollster::block_on(Renderer::headless(size.0, size.1, settings)).map_err(|e| e.to_string())?;
    let aerial = matches!(camera, CameraChoice::Aerial);
    let (camera, mut lighting) = place_camera(land, camera, size);
    if let Some(o) = &outdoors {
        // An aerial view keeps its own thinner haze (see `place_camera`), so the far edge reads.
        let haze = if aerial { o.fog.haze.min(lighting.fog.haze) } else { o.fog.haze };
        let o = integra_render::Outdoors { fog: integra_render::Fog { haze, ..o.fog }, ..*o };
        lighting = Lighting { shadow_distance: lighting.shadow_distance, ..Lighting::outdoors(&o) };
    }

    let eye = camera.eye;
    let mut matter_report = Value::Null;
    let mut batches = upload_terrain(
        &mut renderer,
        land,
        props,
        models,
        eye,
        &Placement::default(),
        matter,
        &mut matter_report,
        warnings,
    );
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let extra_boxes = match town {
        Some(t) => crate::settlement::instances(t, land, &mut renderer),
        None => Vec::new(),
    };
    for (vertices, indices) in town.map(|t| crate::settlement::meshes(t, land, &mut renderer)).unwrap_or_default() {
        let id = renderer.upload_built(&vertices, &indices);
        batches.push((id, vec![MeshInstance { transform: identity, color: [1.0, 1.0, 1.0, 0.0] }]));
    }
    if let Some(t) = town {
        crate::settlement::decals(t, &mut renderer);
    }
    if let Some(composed) = setpieces {
        batches.extend(composed.blocks(land, &mut renderer));
    }

    // Ground cover in the squares within reach of the camera (an aerial view is too far away).
    let start = Instant::now();
    let mut fields = Vec::new();
    let mut blade_count = 0;
    if !aerial && cover.density > 0.0 && cover.reach > 0.0 {
        let ground = Cover::new(land, Some(props));
        if !ground.is_empty() {
            for corner in cover_squares(eye, cover.reach, land.frame().bounds()) {
                let mut blades = ground.blades(land, corner, COVER_CHUNK, cover.density);
                if let Some(matter) = matter {
                    blades.retain(|b| !crate::matter::covered(matter, b.position[0], b.position[2]));
                }
                if let Some(composed) = setpieces {
                    blades.retain(|b| !composed.trodden([b.position[0], b.position[2]]));
                }
                if !blades.is_empty() {
                    blade_count += blades.len();
                    fields.push(renderer.upload_blades(&convert_blades(&blades)));
                }
            }
        }
    }
    let cover_ms = ms(start.elapsed());

    let meshes: Vec<MeshBatch> =
        batches.iter().map(|(mesh, instances)| MeshBatch::Transient { mesh: *mesh, instances }).collect();
    let frame = Frame {
        vfx: integra_render::Vfx::NONE,
        camera,
        meshes: &meshes,
        blades: Blades { fields: &fields, fade: cover.fade() },
        boxes: &extra_boxes,
        box_sets: &[],
        spheres: &[],
        models: &[],
        particles: &[],
        guides: integra_render::Guides::NONE,
        effects: integra_render::Effects::NONE,
        lighting,
        outlines: false,
        ui: None,
        time,
        wind,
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
    let mut pixels = renderer.render_image(&frame).map_err(|e| e.to_string())?;
    let (width, height) = renderer.size();
    if let Some(composed) = setpieces {
        pixels = composed.name(land, &camera, !aerial, (width, height), pixels);
    }
    let timing = (frames > 0).then(|| time_frames(&mut renderer, &frame, frames)).transpose()?;
    let stats = json!({
        "blades": blade_count,
        "blade_fields": fields.len(),
        "blades_drawn": renderer.blades_drawn(),
        "cover_ms": round(cover_ms, 1),
        "matter": matter_report,
        "tier": format!("{:?}", renderer.tier()),
        "volumetrics": format!("{:?}", renderer.settings().volumetrics),
    });
    Ok(View { pixels, width, height, adapter: renderer.adapter_name().to_string(), stats, timing })
}

/// What to draw: meshes, each with its instances.
pub(crate) type Batches = Vec<(MeshId, Vec<MeshInstance>)>;

/// Where the model files a terrain's prop layers name come from.
#[derive(Clone, Copy)]
pub(crate) enum Models<'a> {
    /// Paths relative to this directory, on disk.
    Dir(&'a Path),
    /// A game's compiled-in files, by path.
    Files(fn(&str) -> Option<&'static str>),
}

impl Models<'_> {
    fn read(&self, name: &str) -> Result<String, String> {
        match self {
            Models::Dir(dir) => std::fs::read_to_string(dir.join(name)).map_err(|e| e.to_string()),
            Models::Files(files) => files(name).map(str::to_owned).ok_or_else(|| "no such file".into()),
        }
    }
}

/// Where a terrain is drawn and how finely it is furnished.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    /// Where the map's origin goes in the world.
    pub offset: [f32; 3],
    /// The finest level of detail props are built and drawn at (`Far` for land only seen from
    /// afar).
    pub finest: integra_props::Detail,
    /// Props further than this from the eye are not drawn, metres.
    pub prop_range: f32,
}

impl Default for Placement {
    fn default() -> Placement {
        Placement { offset: [0.0; 3], finest: integra_props::Detail::Full, prop_range: f32::INFINITY }
    }
}

/// Upload a terrain's ground, lakes and every prop layer to `renderer`, placed by `placement`, and
/// say what to draw for a camera at `eye`. A layer's model is a file of `models`: an integra-props
/// recipe (built from [`PROP_VARIANTS`] seeds, each instance a variant by a hash of its index, at
/// the level of detail its distance from the eye calls for), an integra-model recipe, or, missing
/// or broken, a placeholder with a warning.
pub(crate) fn upload_terrain(
    renderer: &mut Renderer,
    land: &Land,
    props: &Props,
    models: Models,
    eye: [f32; 3],
    placement: &Placement,
    matter: Option<&integra_matter::Matter>,
    matter_report: &mut Value,
    warnings: &mut Vec<String>,
) -> Batches {
    let [ox, oy, oz] = placement.offset;
    let moved = |mut m: [[f32; 4]; 4]| {
        m[3][0] += ox;
        m[3][1] += oy;
        m[3][2] += oz;
        m
    };
    let place = moved([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    let mut batches: Batches = Vec::new();
    let ground = match matter {
        Some(matter) => {
            let (meshes, report) = crate::matter::ground(land, props, matter);
            *matter_report = report;
            meshes
        }
        None => mesh::ground(land, Some(props), 64),
    };
    // Keep each patch's bounds. Limit the converted vertices held during upload.
    for patches in ground.chunks(32) {
        let cells: Vec<_> = patches
            .iter()
            .filter(|m| !m.indices.is_empty())
            .map(|m| (convert(&m.vertices), m.indices.as_slice()))
            .collect();
        let chunks: Vec<_> = cells.iter().map(|(v, ix)| (v.as_slice(), *ix)).collect();
        for id in renderer.upload_mesh_chunks(&chunks, Shading::Ground) {
            batches.push((id, vec![MeshInstance { transform: place, color: [1.0, 1.0, 1.0, 0.0] }]));
        }
    }
    for m in mesh::water(land).iter().filter(|m| !m.indices.is_empty()) {
        let id = renderer.upload_mesh(&convert(&m.vertices), &m.indices, Shading::Water);
        batches.push((id, vec![MeshInstance { transform: place, color: [1.0, 1.0, 1.0, 0.5] }]));
    }

    let ground_colors = mesh::colors(land);
    let ground_at = |x: f32, z: f32| {
        let (i, j) = land.frame().nearest(x, z);
        ground_colors.get(i, j)
    };
    let in_range = |p: &integra_terrain::Prop| distance([p.x + ox, p.y + oy, p.z + oz], eye) <= placement.prop_range;
    // Each model file read once: an integra-props recipe built in variants and levels of
    // detail, or an integra-model recipe baked into one mesh.
    let mut loaded: BTreeMap<String, Result<Model, String>> = BTreeMap::new();
    for (index, layer) in props.layers.iter().enumerate() {
        let items: Vec<(usize, &integra_terrain::Prop)> =
            props.items.iter().enumerate().filter(|(_, p)| p.layer as usize == index && in_range(p)).collect();
        if items.is_empty() {
            continue;
        }
        let model = layer.model.as_ref().map(|model| {
            let entry = loaded.entry(model.clone()).or_insert_with(|| {
                let loaded = load_model(models, model, placement.finest, renderer)?;
                if let Model::Baked { warnings: w, .. } = &loaded {
                    warnings.extend(w.iter().map(|w| format!("prop model {model}: {w}")));
                }
                Ok(loaded)
            });
            entry.clone().map_err(|why| format!("{model}: {why}"))
        });
        let mesh = match model {
            Some(Ok(Model::Baked { mesh, bounds: [bottom, top], .. })) => {
                warnings.extend(check_model_size(layer, bottom, [top - bottom; 2]));
                let instances = items
                    .iter()
                    .map(|(_, p)| {
                        let v = variation(p.yaw);
                        MeshInstance { transform: moved(mesh::prop_transform(p)), color: [v, v, v, 0.0] }
                    })
                    .collect();
                batches.push((mesh, instances));
                continue;
            }
            Some(Ok(Model::Prop { variants })) => {
                let (bottom, top) =
                    variants.iter().fold((f32::MAX, f32::MIN), |(b, t), v| (b.min(v.bounds[0]), t.max(v.bounds[1])));
                // Every variant must be the layer's size, the shortest and the tallest.
                let heights = variants.iter().map(|v| v.bounds[1] - bottom);
                let shortest = heights.clone().fold(f32::MAX, f32::min);
                warnings.extend(check_model_size(layer, bottom, [shortest, top - bottom]));
                // One batch per variant and level of detail, each drawn with all its parts.
                const LEVELS: usize = integra_props::Detail::COUNT;
                let mut groups: Vec<Vec<MeshInstance>> = vec![Vec::new(); variants.len() * LEVELS];
                for (i, p) in &items {
                    let which = integra_props::variant(*i as u64, variants.len());
                    let distance = distance([p.x + ox, p.y + oy, p.z + oz], eye);
                    // By the layer's height, as the browser picks, so both switch at the same
                    // distances.
                    let detail = integra_props::Detail::at(distance, layer.height * p.scale)
                        .index()
                        .max(placement.finest.index());
                    let v = variation(p.yaw);
                    groups[which * LEVELS + detail]
                        .push(MeshInstance { transform: moved(mesh::prop_transform(p)), color: [v, v, v, 0.0] });
                }
                for (k, instances) in groups.into_iter().enumerate() {
                    if instances.is_empty() {
                        continue;
                    }
                    let parts = &variants[k / LEVELS].meshes[k % LEVELS];
                    for &id in parts {
                        batches.push((id, instances.clone()));
                    }
                }
                continue;
            }
            Some(Err(why)) => {
                warnings.push(format!("prop layer `{}`: {why}; drawn as a placeholder", layer.name));
                placeholder(layer)
            }
            None => {
                warnings.push(format!("prop layer `{}` has no model; drawn as a placeholder", layer.name));
                placeholder(layer)
            }
        };
        let items: Vec<&integra_terrain::Prop> = items.into_iter().map(|(_, p)| p).collect();
        // Placeholders take the colour of the ground under them, as the --map picture does: the
        // mesh is coloured for the layer's average ground, each instance tinted towards its own.
        let mut mean = [0.0f32; 3];
        for p in &items {
            let c = ground_at(p.x, p.z);
            (0..3).for_each(|k| mean[k] += c[k] / items.len() as f32);
        }
        let mean = mean.map(|c| c.max(1e-3));
        let (vertices, indices) = mesh;
        let tall = layer.height >= 2.5;
        let vertices: Vec<MeshVertex> = vertices
            .into_iter()
            .map(|(v, body)| MeshVertex { color: if body { body_color(mean, tall) } else { v.color }, ..v })
            .collect();
        let id = renderer.upload_mesh(&vertices, &indices, Shading::Plain);
        let instances = items
            .iter()
            .map(|p| {
                let here = ground_at(p.x, p.z);
                let v = variation(p.yaw);
                let tint = [0, 1, 2].map(|k| (here[k] / mean[k]).clamp(0.6, 1.6) * v);
                MeshInstance { transform: moved(mesh::prop_transform(p)), color: [tint[0], tint[1], tint[2], 0.0] }
            })
            .collect();
        batches.push((id, instances));
    }
    batches
}

/// How far a camera at `eye` must see to reach every corner of `land` placed at `offset`, metres.
pub(crate) fn reach(land: &Land, offset: [f32; 3], eye: [f32; 3]) -> f32 {
    let [x0, z0, x1, z1] = land.frame().bounds();
    let (_, high) = land.ground.range();
    [[x0, z0], [x0, z1], [x1, z0], [x1, z1]]
        .iter()
        .map(|[x, z]| distance([x + offset[0], high + offset[1], z + offset[2]], eye))
        .fold(0.0, f32::max)
        * 1.05
}

/// Corners of the ground-cover squares (of [`COVER_CHUNK`] metres, on a grid of them) that come
/// within `reach` of `eye` on the ground and on the land (`bounds`: its lowest x and z, its highest), nearest first.
pub(crate) fn cover_squares(eye: [f32; 3], reach: f32, bounds: [f32; 4]) -> Vec<[i32; 2]> {
    let size = COVER_CHUNK as f32;
    let [x0, z0, x1, z1] = bounds;
    let squares = |low: f32, high: f32| (low / size).floor() as i32..=(high / size).floor() as i32;
    let mut out: Vec<(f32, [i32; 2])> = Vec::new();
    for j in squares((eye[2] - reach).max(z0), (eye[2] + reach).min(z1)) {
        for i in squares((eye[0] - reach).max(x0), (eye[0] + reach).min(x1)) {
            let (x0, z0) = (i as f32 * size, j as f32 * size);
            // Distance from the eye to the nearest point of the square.
            let dx = (x0 - eye[0]).max(0.0).max(eye[0] - x0 - size);
            let dz = (z0 - eye[2]).max(0.0).max(eye[2] - z0 - size);
            let d = (dx * dx + dz * dz).sqrt();
            if d < reach {
                out.push((d, [i * COVER_CHUNK as i32, j * COVER_CHUNK as i32]));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, corner)| corner).collect()
}

fn convert_blades(blades: &[cover::Blade]) -> Vec<integra_render::Blade> {
    blades
        .iter()
        .map(|b| integra_render::Blade {
            position: b.position,
            facing: b.facing,
            height: b.height,
            width: b.width,
            bend: b.bend,
            base: b.base,
            tip: b.tip,
            occlusion: b.occlusion,
        })
        .collect()
}

/// Real-time frames (one sample, as on a screen), each waited for, then the same frames
/// submitted back to back and waited for once (as a browser pipelines them): their times, ms;
/// and the GPU's own times per pass and what each pass drew ([`gpu_report`]).
pub(crate) fn time_frames(renderer: &mut Renderer, frame: &Frame, frames: u32) -> Result<Value, String> {
    let mut times = Vec::new();
    let mut gpu = Vec::new();
    for _ in 0..frames {
        let start = Instant::now();
        renderer.draw(frame).map_err(|e| e.to_string())?;
        renderer.finish().map_err(|e| e.to_string())?;
        times.push(ms(start.elapsed()));
        if let Some(timings) = renderer.gpu_timings() {
            if gpu.last().is_none_or(|t: &integra_render::GpuTimings| t.frame != timings.frame) {
                gpu.push(timings.clone());
            }
        }
    }
    let start = Instant::now();
    for _ in 0..frames {
        renderer.draw(frame).map_err(|e| e.to_string())?;
    }
    renderer.finish().map_err(|e| e.to_string())?;
    let pipelined = ms(start.elapsed()) / frames as f64;
    times.sort_by(f64::total_cmp);
    Ok(json!({
        "frames": frames,
        "size": [renderer.size().0, renderer.size().1],
        "settings": format!("{:?}", renderer.settings()),
        "mean": round(times.iter().sum::<f64>() / times.len() as f64, 2),
        "median": round(times[times.len() / 2], 2),
        "p95": round(times[(times.len() * 95 / 100).min(times.len() - 1)], 2),
        "pipelined": round(pipelined, 2),
        "gpu": gpu_report(renderer, &gpu),
    }))
}

/// The GPU's side of timed frames: whether it has timestamps (and so `per_pass_ms`, the median
/// over the frames timed, and `total_ms`), the adapter (a CPU rasteriser's times are its
/// emulation's, not a GPU's budget), and what the last frame drew, pass by pass.
pub(crate) fn gpu_report(renderer: &Renderer, timed: &[integra_render::GpuTimings]) -> Value {
    let median = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let mut passes: Vec<&'static str> = Vec::new();
    for t in timed {
        for p in &t.passes {
            if !passes.contains(&p.pass) {
                passes.push(p.pass);
            }
        }
    }
    let per_pass: serde_json::Map<String, Value> = passes
        .iter()
        .map(|&pass| {
            let ms =
                median(timed.iter().filter_map(|t| t.passes.iter().find(|p| p.pass == pass)).map(|p| p.ms).collect());
            (pass.to_string(), json!(round(ms as f64, 3)))
        })
        .collect();
    let stats = renderer.frame_stats();
    json!({
        "adapter": renderer.adapter_name(),
        "timestamps": renderer.gpu_timed(),
        "frames_timed": timed.len(),
        "total_ms": round(median(timed.iter().map(|t| t.total_ms).collect()) as f64, 3),
        "per_pass_ms": per_pass,
        "size": [stats.size.0, stats.size.1],
        "output": [stats.output.0, stats.output.1],
        "draws": stats.draws(),
        "triangles": stats.triangles(),
        "instances": stats.instances(),
        "lights": stats.lights,
        "passes": stats.passes.iter().map(|p| json!({
            "pass": p.pass,
            "draws": p.draws,
            "triangles": p.triangles,
            "instances": p.instances,
        })).collect::<Vec<_>>(),
    })
}

/// The moment a view is drawn at (waves, swaying plants and clouds stand still in it).
pub(crate) const VIEW_TIME: f32 = 12.0;
/// A light breeze from the west.
pub(crate) const WIND: [f32; 2] = [2.5, 0.8];

pub(crate) fn convert(vertices: &[mesh::Vertex]) -> Vec<MeshVertex> {
    vertices
        .iter()
        .map(|v| MeshVertex {
            position: v.position,
            normal: v.normal,
            color: v.color,
            occlusion: v.occlusion,
            sway: v.sway,
            params: v.params,
        })
        .collect()
}

/// A little brightness variation per instance, from its yaw (drawn at random per prop).
fn variation(yaw: f32) -> f32 {
    0.9 + 0.2 * ((yaw * 7.31).sin() * 0.5 + 0.5)
}

/// How many variants (seeds) of an integra-props recipe a view builds.
pub(crate) const PROP_VARIANTS: u64 = 4;

/// A prop layer's model, ready to draw.
#[derive(Clone)]
enum Model {
    /// An integra-model recipe, baked: one mesh, its rest-pose bounds in Y and the bake's
    /// warnings.
    Baked { mesh: MeshId, bounds: [f32; 2], warnings: Vec<String> },
    /// An integra-props recipe built from [`PROP_VARIANTS`] seeds.
    Prop { variants: Vec<PropVariant> },
}

/// One seed of a prop recipe: the meshes of its parts at each level of detail
/// ([`integra_props::Detail::ALL`] order), and its full-detail bounds in Y.
#[derive(Clone)]
struct PropVariant {
    meshes: [Vec<MeshId>; integra_props::Detail::COUNT],
    bounds: [f32; 2],
}

/// Read a prop layer's model file: an integra-props recipe (it has a `plant` or a `rock`) is
/// built and uploaded in variants, at the levels of detail from `finest` on; a scan descriptor
/// (`{"scan": "<file>.glb"}`) uploaded as its own levels with its maps; anything else baked as an
/// integra-model recipe.
fn load_model(
    models: Models,
    name: &str,
    finest: integra_props::Detail,
    renderer: &mut Renderer,
) -> Result<Model, String> {
    let text = models.read(name)?;
    let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // A scan (`integra_model::scan`): its GLB beside the descriptor, its own levels and maps.
    if let Some(glb) = value.get("scan").and_then(Value::as_str) {
        let Models::Dir(dir) = models else { return Err(format!("{name}: a scan is read from files on disk")) };
        let path = dir.join(name).parent().map_or_else(|| dir.join(glb), |p| p.join(glb));
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut baked = integra_model::scan::bake(glb, &bytes)?;
        let maps = integra_render::Prepared::new(baked.textures.take(), None);
        let maps = renderer.upload_surface_maps(&maps).ok_or_else(|| format!("{name}: no maps"))?;
        let mut levels = integra_render::scan_levels(&baked).into_iter();
        let meshes = integra_props::Detail::ALL.map(|_| {
            levels
                .next()
                .and_then(|(vertices, indices)| renderer.upload_textured_mesh(&vertices, &indices, maps))
                .into_iter()
                .collect()
        });
        renderer.remove_surface_maps(maps);
        return Ok(Model::Prop {
            variants: vec![PropVariant { meshes, bounds: [baked.bounds.0.y, baked.bounds.1.y] }],
        });
    }
    if integra_props::Recipe::is_prop(&value) {
        let recipe = integra_props::Recipe::from_value(value)?;
        let variants = (1..=PROP_VARIANTS)
            .map(|seed| {
                // The full detail's bounds even when it is not drawn: what the layer's size is checked against.
                let full = integra_props::build(&recipe, seed, integra_props::Detail::Full);
                let bounds = [full.bounds.0[1], full.bounds.1[1]];
                let meshes = integra_props::Detail::ALL.map(|d| {
                    if d.index() < finest.index() {
                        Vec::new()
                    } else if d == integra_props::Detail::Full {
                        crate::prop::upload_prop(renderer, &full)
                    } else {
                        crate::prop::upload_prop(renderer, &integra_props::build(&recipe, seed, d))
                    }
                });
                PropVariant { meshes, bounds }
            })
            .collect();
        return Ok(Model::Prop { variants });
    }
    let baked = match models {
        Models::Dir(dir) => bake_prop(&dir.join(name))?,
        Models::Files(files) => {
            let read = |p: &str| files(p).map(str::to_owned);
            let model = integra_model::load(name, &read).map_err(|e| e.to_string())?;
            integra_model::bake(&model)?
        }
    };
    let mesh = renderer.upload_baked_mesh(&baked);
    Ok(Model::Baked { mesh, bounds: [baked.bounds.0.y, baked.bounds.1.y], warnings: baked.report.warnings })
}

fn bake_prop(path: &Path) -> Result<integra_model::Baked, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let file = absolute.to_string_lossy().replace('\\', "/");
    integra_model::bake_file(&file, &Disk)
}

/// Props are drawn at their layer's size times their scale, standing on their base: warn when a
/// layer's model (its base at `bottom` in Y, `tall` metres tall: the shortest and the tallest of
/// its variants) is not that size or does not stand at 0.
fn check_model_size(layer: &PropLayer, bottom: f32, tall: [f32; 2]) -> Vec<String> {
    let mut warnings = Vec::new();
    let fits = |t: f32| (0.75..=1.33).contains(&(t / layer.height));
    if layer.height > 0.0 && !(fits(tall[0]) && fits(tall[1])) {
        let size = if (tall[1] - tall[0]).abs() < 0.005 {
            format!("{:.2} m", tall[1])
        } else {
            format!("{:.2}–{:.2} m", tall[0], tall[1])
        };
        warnings.push(format!(
            "prop layer `{}`: its model is {size} tall but the layer says {} m at scale 1",
            layer.name, layer.height
        ));
    }
    if bottom.abs() > 0.1 * tall[1].max(0.1) {
        warnings.push(format!(
            "prop layer `{}`: its model's base is at y = {bottom:.2} m, not 0, so it is drawn {:.2} m {} than placed",
            layer.name,
            bottom.abs(),
            if bottom < 0.0 { "lower" } else { "higher" }
        ));
    }
    warnings
}

/// Linear RGB of a placeholder's body (crown, or the whole of a low prop) on ground of colour
/// `ground`: darker for crowns, lighter for rocks and shrubs, as on the --map picture.
fn body_color(ground: [f32; 3], tall: bool) -> [f32; 3] {
    if tall { ground.map(|c| c * 0.55) } else { ground.map(|c| c * 0.8 + 0.03) }
}

/// Linear RGB of a placeholder trunk.
const TRUNK: [f32; 3] = [0.10, 0.06, 0.035];

/// A placeholder mesh for a prop layer, sized to its radius and height at scale 1, base at the
/// origin: a trunk under a cone for tall layers (≥ 2.5 m), a squashed rounded box otherwise.
/// Each vertex says whether it is the body (coloured by the caller) or fixed-colour (a trunk).
fn placeholder(layer: &PropLayer) -> (Vec<(MeshVertex, bool)>, Vec<u32>) {
    let mut out = Shape::default();
    let (radius, height) = (layer.radius.max(0.05), layer.height.max(0.1));
    if layer.height >= 2.5 {
        let crown = (radius * 4.0).max(height * 0.2);
        out.cylinder(radius.min(crown * 0.5), 0.0, height * 0.4, TRUNK);
        out.cone(crown, height * 0.25, height);
    } else {
        out.rounded_box(radius, height);
    }
    (out.vertices, out.indices)
}

/// A mesh under construction: vertices tagged body or not, counter-clockwise triangles.
#[derive(Default)]
struct Shape {
    vertices: Vec<(MeshVertex, bool)>,
    indices: Vec<u32>,
}

const SEGMENTS: u32 = 12;

impl Shape {
    fn push(&mut self, position: [f32; 3], normal: [f32; 3], color: Option<[f32; 3]>) -> u32 {
        let vertex = MeshVertex::new(position, normal, color.unwrap_or([1.0; 3]));
        self.vertices.push((vertex, color.is_none()));
        (self.vertices.len() - 1) as u32
    }

    /// Cosine and sine of `steps` half-segments around +Y.
    fn around(steps: u32) -> (f32, f32) {
        let a = steps as f32 / (2 * SEGMENTS) as f32 * std::f32::consts::TAU;
        (a.cos(), a.sin())
    }

    /// An open cylinder about +Y from `y0` to `y1`, of a fixed colour.
    fn cylinder(&mut self, radius: f32, y0: f32, y1: f32, color: [f32; 3]) {
        let first = self.vertices.len() as u32;
        for j in 0..=SEGMENTS {
            let (c, s) = Shape::around(2 * j);
            self.push([c * radius, y0, s * radius], [c, 0.0, s], Some(color));
            self.push([c * radius, y1, s * radius], [c, 0.0, s], Some(color));
        }
        for j in 0..SEGMENTS {
            let (b0, t0, b1, t1) = (first + 2 * j, first + 2 * j + 1, first + 2 * j + 2, first + 2 * j + 3);
            self.indices.extend_from_slice(&[b0, t0, b1, t0, t1, b1]);
        }
    }

    /// A body-coloured cone about +Y: base of `radius` at `y0` (closed underneath), apex at `y1`.
    fn cone(&mut self, radius: f32, y0: f32, y1: f32) {
        let rise = y1 - y0;
        let slant = |(c, s): (f32, f32)| normalize_or([c * rise, radius, s * rise], UP);
        let first = self.vertices.len() as u32;
        for j in 0..=SEGMENTS {
            let (c, s) = Shape::around(2 * j);
            self.push([c * radius, y0, s * radius], slant((c, s)), None);
            // The apex once per segment, with the normal halfway round it.
            self.push([0.0, y1, 0.0], slant(Shape::around(2 * j + 1)), None);
        }
        for j in 0..SEGMENTS {
            let (b0, apex, b1) = (first + 2 * j, first + 2 * j + 1, first + 2 * j + 2);
            self.indices.extend_from_slice(&[b0, apex, b1]);
        }
        let centre = self.push([0.0, y0, 0.0], [0.0, -1.0, 0.0], None);
        let ring = self.vertices.len() as u32;
        for j in 0..=SEGMENTS {
            let (c, s) = Shape::around(2 * j);
            self.push([c * radius, y0, s * radius], [0.0, -1.0, 0.0], None);
        }
        for j in 0..SEGMENTS {
            self.indices.extend_from_slice(&[centre, ring + j, ring + j + 1]);
        }
    }

    /// A body-coloured rounded box (a superellipsoid) `2·radius` wide and `height` tall, its base
    /// at the origin.
    fn rounded_box(&mut self, radius: f32, height: f32) {
        const RINGS: u32 = 8;
        /// 1: an ellipsoid; towards 0: a box.
        const ROUND: f32 = 0.45;
        let half = [radius, height * 0.5, radius];
        let first = self.vertices.len() as u32;
        for i in 0..=RINGS {
            let lat = (i as f32 / RINGS as f32 - 0.5) * std::f32::consts::PI;
            for j in 0..=SEGMENTS {
                let (c, s) = Shape::around(2 * j);
                let d = [lat.cos() * c, lat.sin(), lat.cos() * s];
                // On the surface Σ|p|^(2/ROUND) = 1, reached from the unit sphere; its gradient
                // (scaled back by the half extents) is the normal.
                let p = d.map(|v| v.signum() * v.abs().powf(ROUND));
                let g = d.map(|v| v.signum() * v.abs().powf(2.0 - ROUND));
                let position = [p[0] * half[0], p[1] * half[1] + half[1], p[2] * half[2]];
                let normal = normalize_or([g[0] / half[0], g[1] / half[1], g[2] / half[2]], UP);
                self.push(position, normal, None);
            }
        }
        let row = SEGMENTS + 1;
        for i in 0..RINGS {
            for j in 0..SEGMENTS {
                let (a, b, c, d) = (
                    first + i * row + j,
                    first + (i + 1) * row + j,
                    first + i * row + j + 1,
                    first + (i + 1) * row + j + 1,
                );
                self.indices.extend_from_slice(&[a, b, c, b, d, c]);
            }
        }
    }
}

/// The sun of a ground view: the game's (`Lighting::default`), high in the south-east.
pub(crate) const SUN: [f32; 3] = [0.55, 0.62, 0.42];
/// The sun of an aerial view: from the north-east, across the camera's view (the game's sun is
/// behind it), so slopes and the props' shadows read from above.
const AERIAL_SUN: [f32; 3] = [0.42, 0.62, -0.55];

/// The camera for a view of `land`, and the lighting that suits it (fog, shadow reach).
fn place_camera(land: &Land, choice: &CameraChoice, size: (u32, u32)) -> (Camera, Lighting) {
    let [x0, z0, x1, z1] = land.frame().bounds();
    let (centre_x, centre_z) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let span = (x1 - x0).max(z1 - z0).max(1.0);
    let aspect = size.0 as f32 / size.1.max(1) as f32;
    match *choice {
        CameraChoice::Aerial => {
            // From the south-east, 40° above the horizon, as close as keeps the whole map in
            // frame (fitted to a sparse grid of its surface points) and centred on it.
            let fov_y = 40f32.to_radians();
            let (pitch, bearing) = (40f32.to_radians(), normalize_or([1.0, 0.0, 1.0], UP));
            let forward = [-bearing[0] * pitch.cos(), -pitch.sin(), -bearing[2] * pitch.cos()];
            let right = normalize_or(cross(forward, UP), UP);
            let up = cross(right, forward);
            let frame = land.frame();
            let step = (frame.nx.max(frame.nz) / 64).max(1);
            let mut points = Vec::new();
            for j in (0..frame.nz).step_by(step).chain([frame.nz - 1]) {
                for i in (0..frame.nx).step_by(step).chain([frame.nx - 1]) {
                    let [x, z] = frame.position(i, j);
                    points.push([x, land.surface_at(x, z).height, z]);
                }
            }
            let margin = 0.95;
            let (tan_y, tan_x) = ((fov_y * 0.5).tan() * margin, (fov_y * 0.5).tan() * aspect * margin);
            // In camera axes, a point p is in frame when |side(p) - side(eye)| ≤ tan · (depth(p) -
            // depth(eye)) on both axes: the tightest eye for each axis meets its two extreme
            // points exactly; take the one further back.
            let fit = |axis: [f32; 3], tan: f32| {
                let (mut a, mut b) = (f32::MIN, f32::MIN);
                for p in &points {
                    let (side, depth) = (dot(*p, axis), dot(*p, forward));
                    a = a.max(side - tan * depth);
                    b = b.max(-side - tan * depth);
                }
                ((a - b) * 0.5, -(a + b) / (2.0 * tan))
            };
            let ((side_x, depth_x), (side_y, depth_y)) = (fit(right, tan_x), fit(up, tan_y));
            let depth = depth_x.min(depth_y);
            let eye = [0, 1, 2].map(|k| right[k] * side_x + up[k] * side_y + forward[k] * depth);
            let reach = points.iter().map(|p| dot(sub(*p, eye), forward)).fold(0.0f32, f32::max);
            let target = [0, 1, 2].map(|k| eye[k] + forward[k] * reach * 0.5);
            // Haze that leaves the far edge about 30% fogged, whatever the map's size, and
            // shadows over all of it.
            let lighting = Lighting {
                fog: Fog { haze: (0.2 / reach).min(0.0011), ..Lighting::daylight(AERIAL_SUN).fog },
                shadow_distance: reach * 1.25,
                ..Lighting::daylight(AERIAL_SUN)
            };
            (Camera { eye, target, fov_y, near: 1.0, far: (reach * 1.2).max(span * 3.0), up: Camera::UP }, lighting)
        }
        CameraChoice::Ground { at, toward, eye } => {
            let [ax, az] = at.unwrap_or([centre_x, centre_z + (z1 - centre_z) / 3.0]);
            let [tx, mut tz] = toward.unwrap_or([centre_x, centre_z]);
            if (tx - ax).abs() + (tz - az).abs() < 1e-3 {
                // Standing on the point to look at: look north instead.
                tz -= span * 0.25;
            }
            let eye = [ax, land.surface_at(ax, az).height + eye, az];
            let target = [tx, land.surface_at(tx, tz).height + EYE, tz];
            // Shadows reach further than the game's: a still has the time.
            let lighting = Lighting { shadow_distance: 120.0, ..Lighting::daylight(SUN) };
            (Camera { eye, target, fov_y: 55f32.to_radians(), near: 0.1, far: span * 2.0, up: Camera::UP }, lighting)
        }
    }
}

// ---- the command ----------------------------------------------------------------------------

pub fn run(args: TerrainArgs) -> Result<Value, String> {
    let mut warnings = Vec::new();
    let mut generated = generate(&args.recipe, args.seed, args.patch.as_deref())?;
    let town = match &args.settlement {
        Some(path) => Some(crate::settlement::plan(&mut generated, path, args.core)?),
        None => None,
    };
    let setpieces = match &args.setpieces {
        Some(book) => Some(setpieces::compose(&mut generated, book, &args.words)?),
        None => None,
    };
    let Terrain { land, props } = &generated.terrain;

    let mut extra = serde_json::Map::new();
    if let Some(composed) = &setpieces {
        extra.insert("setpieces".into(), composed.report());
    }
    if let Some(t) = &town {
        extra.insert("settlement".into(), crate::settlement::report(t));
    }
    if let Some(out) = &args.map {
        let start = Instant::now();
        let (w, h) = match (&town, &setpieces) {
            (Some(t), _) => crate::settlement::write_map(land, props, t, args.px_per_m, out)?,
            (_, Some(composed)) => composed.write_map(land, props, args.px_per_m, out)?,
            _ => write_map(land, props, &[], args.px_per_m, out, &mut warnings)?,
        };
        extra.insert("map".into(), json!(out.display().to_string()));
        extra.insert("map_size".into(), json!([w, h]));
        extra.insert("map_ms".into(), json!(round(ms(start.elapsed()), 1)));
    }
    let matter = match &args.matter {
        Some(file) => {
            let (matter, report) = crate::matter::build(land, file, args.matter_patch.as_deref(), &args.digs)?;
            extra.insert("matter".into(), report);
            Some(matter)
        }
        None => None,
    };
    if let Some(out) = &args.view {
        let camera = match args.camera {
            CameraKind::Aerial => {
                if args.at.is_some() || args.toward.is_some() {
                    warnings.push("--at and --toward only move a --camera ground view".into());
                }
                CameraChoice::Aerial
            }
            CameraKind::Ground => CameraChoice::Ground { at: args.at, toward: args.toward, eye: args.eye_height },
        };
        let models = Models::Dir(args.recipe.parent().unwrap_or(Path::new(".")));
        let start = Instant::now();
        let cover = CoverChoice { density: args.cover.clamp(0.0, 1.0), reach: args.cover_reach.max(0.0) };
        let view = render_view(
            land,
            props,
            models,
            &camera,
            args.size,
            &ViewOptions {
                town: town.as_ref(),
                setpieces: setpieces.as_ref(),
                cover,
                frames: args.frames,
                render_scale: args.render_scale,
                time: args.time,
                wind: args.wind,
                matter: matter.as_ref(),
                outdoors: args.air.as_deref().map(|air| crate::air::outdoors(air, &args.moment)).transpose()?,
                volumetrics: args.volumetrics.map(VolumetricsKind::render),
            },
            &mut warnings,
        )?;
        write_png(out, view.width, view.height, &view.pixels)?;
        extra.insert("view".into(), json!(out.display().to_string()));
        extra.insert("view_ms".into(), json!(round(ms(start.elapsed()), 1)));
        extra.insert("adapter".into(), json!(view.adapter));
        extra.insert("cover".into(), view.stats);
        if let Some(timing) = view.timing {
            extra.insert("frame_ms".into(), timing);
        }
    }

    let mut value = report(&args.recipe, &generated, &warnings);
    if let Value::Object(fields) = &mut value {
        fields.extend(extra);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::cover_squares;

    /// However far cover is said to reach, only the land's own squares are asked for, the eye's first.
    #[test]
    fn cover_beyond_the_land_is_looked_for_on_the_land_alone() {
        let land = [-64.0, -64.0, 64.0, 64.0];
        let all = cover_squares([10.0, 2.0, 10.0], 1e30, land);
        assert_eq!(all, cover_squares([10.0, 2.0, 10.0], 1e4, land));
        assert!(all.iter().all(|c| c.iter().all(|x| (-64..=64).contains(x))), "{all:?}");
        let near = cover_squares([10.0, 2.0, 10.0], 5.0, land);
        assert!(!near.is_empty() && near.len() < all.len());
        assert_eq!(near[0], all[0]);
    }
}
