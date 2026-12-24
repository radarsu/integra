//! `integra vfx bench`: what effects cost a GPU, in milliseconds, pass by pass, from the renderer's
//! timestamp queries ([`Renderer::gpu_timings`]), at each size and preset asked for. Every scene
//! is drawn on the stage (its ground and a figure, at midday) from one camera, the **bench camera**
//! (15 m off, a little above, looking at the stage's middle). Four modes, and a fifth that draws nothing:
//!
//! - **Default**: the stage with 0, 1, 4 and 16 volumes (bursts of smoke and fire a few metres
//!   across, as the shipped effects make them, all in view) and with a heavy load of effects
//!   (several of the library's biggest played at once, as the client plays them): each scene's
//!   median frame and median pass times.
//! - **`--each`** (`--only a,b`: those alone): every effect of the library but its parts (a part
//!   named is played), each alone on the stage at its **densest age**, at its authored size and at
//!   the biggest any of the game's skills plays it for ([`super::Game::sizes`]). Its densest age is
//!   where, of 32 ages over its life, `integra_vfx::measure` from the bench camera weighs most by
//!   `fill + surfaces + distortion + 4 × march` ([`DENSEST`]: a screen marched costs several of blended quads).
//!   What is reported is its **marginal** milliseconds: the frame with it less the empty stage's,
//!   in total and per pass.
//! - **`--features`**: the heavy load whole, then with one kind of thing taken out of what the
//!   frame is handed at a time ([`Feature`]: not by the renderer's settings, which would change
//!   what else is drawn): each kind's marginal milliseconds (whole less without it). The soft
//!   sprites of every kind are drawn in one back-to-front order (`integra_render`'s
//!   `soft_order.rs`), so no pass is any one kind's: subtraction is the only way to split them.
//!   Then `saved`: the load with every volume alike less the load with its volumes ranked as the
//!   client ranks them, and less it with only the first claim marched ([`Claims`]).
//!
//! The heavy load's volumes claim the march as `--claims` says ([`Claims`]): by default as the
//! client's do, each effect's ranked by how big it looks and handed over to its stand-ins where the
//! renderer's march would starve it.
//! - **`--calibrate`**: synthetic scenes that sweep one counted unit at a time (exactly what
//!   [`integra_vfx::Cost`] counts, measured by `integra_vfx::measure` where it counts it), each
//!   at several amounts, and a least-squares line `ms = fixed + slope × x` through the marginal
//!   milliseconds ([`fit`]), with r² and residuals: what turns an effect's `Cost` into an estimate
//!   of milliseconds on that adapter at that size and preset. See *Calibration* below.
//! - **`--fit <each report>`**: no drawing. Every effect of an `--each` report played again as it
//!   was measured (its densest age, its scale, from the bench camera, as its run's preset draws
//!   it), its cost estimated by the cost model of the report's GPU (`integra_vfx::GpuModel::on`, the
//!   GPU its adapter names or `--gpu`'s, at the run's picture; a run at a quality the GPU was not
//!   measured at is left out, saying so) beside its measured marginal: per effect the estimate, its
//!   parts and the error, per run the mean and the worst error of those over the GPU's noise
//!   ([`noise`]: below it the timings' spread is the error) and how they are spread (the median and
//!   the 10th to 90th percentiles, the share within 10, 25 and 50 %). What tells whether the model's
//!   numbers still hold after the renderer changed. Beside it, what the client's significance budget
//!   charges the instance whole (`runtime_ms`: its cost curve, `integra_vfx::bake`, at its age from
//!   the bench camera, at the run's picture; `runtime_parts` by part) and the spread of its errors:
//!   whether the budget weighs what is really drawn. Each effect carries its measured passes and
//!   what its volumes take (`march`: `GpuModel::march`), what `integra/scripts/vfx/gpu_model.py`
//!   fits the model's terms through.
//!
//! **Measuring.** Effects are played as the client plays them (`Output::compact`, volumes, fog,
//! simulation and decals as the renderer draws them, the preset's `Quality`; flipbook emitters
//! expanded by the renderer, simulations stepped on the GPU where it can). A comparison draws batches of the two
//! scenes interleaved (stage, effect; then effect, stage; ...), `--repeats` pairs of them, each of
//! `--frames` timed frames after two to settle, so drift and clock changes fall on both alike. A
//! batch's time is the median of its frames (a frame whose timestamps never come back is not
//! timed); a marginal is the median over the pairs of (effect batch − stage batch), with the least
//! and the most of them and their median absolute deviation as its spread. A scene is drawn
//! `--warmup` frames before its first batch (pipelines compiled). The frame is handed over again
//! and again; a GPU simulation is born in each batch's first frame and stepped once (1/60 s) every
//! frame after, so its stepping is timed and its particles drift that far from the densest age.
//!
//! **Calibration.** A run per size and preset; per unit the sweep's points (amount, marginal ms),
//! the line through them, and the line per megapixel of the scene's drawn size for what scales
//! with pixels. The units (`unit` in the report says each):
//!
//! - `fill`: screens of weighted soft-sprite quads (`Cost::fill`), lit flipbook smoke puffs (one of
//!   the library's own, copied about the stage; never thinned by the fill budget).
//! - `surfaces`: screens of ribbons and meshes (`Cost::surfaces`), discs of one of the library's
//!   mesh materials facing the camera.
//! - `surfaces_lit`: the same discs with the material `lit` (shaded by the sun through its
//!   shadows, the sky and the local lights, with a little relief): what lighting a ribbon or a
//!   mesh adds over the glowing one.
//! - `decals`: decals (`Cost::decals`), glowing scorch marks 3 m across on the stage's ground,
//!   where the renderer draws decals (the `High` tier).
//! - `points`: ribbon points (`Cost::points`), narrow ribbons of one of the library's materials.
//! - `march`: screens of volume box covered (`Cost::march`), the bursts of the default mode. Its
//!   work per pixel depends on the preset's steps (`VolumeDetail::steps`) and on the frame's budget
//!   of pixel-steps past which every volume takes fewer (`VolumeDetail::budget`), so each point
//!   also carries the pixel-steps marched (covered pixels of the half-resolution target times the
//!   steps, held to the budget as the renderer holds it) and `pixel_steps` is a second line, per
//!   million of them.
//! - `distortion`: screens of distorting sprites (`Cost::distortion`: the same screens `measure`
//!   counts a sprite by, unweighted), one of the library's distortions copied about;
//!   `on_ms` is one tiny distortion's marginal, the cost of distortion being on at all (the
//!   frame's copy and its apply).
//! - `simulated`: particles simulated on the GPU (as `measure` counts them: every simulation's
//!   estimate of how many are alive), instances of the library's first effect simulated there,
//!   handed over alone (its simulation's records, nothing else of it); its draw is in the slope.
//! - `lights`: effect lights (`Cost::lights`), point lights round the stage.
//!
//! A unit the preset does not draw (volumes, distortion, decals or simulation off) is `skipped`, saying
//! why. The calibration report's shape, for whatever reads it into `cost.rs`:
//!
//! ```json
//! { "mode": "calibrate", "adapter": "…", "backend": "Vulkan", "commit": "…", "frames": 60,
//!   "warmup": 20, "repeats": 3,
//!   "runs": [{ "size": "1920x1080", "drawn": "1920x1080", "megapixels": 2.0736, "preset": "high",
//!     "quality": "high", "volume_steps": 56, "volume_budget": 11000000,
//!     "units": {
//!       "fill": { "unit": "…", "from": "<effect>", "fixed_ms": 0.05, "ms_per_unit": 0.31,
//!                 "ms_per_unit_per_megapixel": 0.15, "r2": 0.998,
//!                 "points": [[0.52, 0.21], …], "spread": [[0.19, 0.23], …], "residuals": [0.004, …] },
//!       "march": { …, "pixel_steps": { "unit": "million pixel-steps", "fixed_ms": …,
//!                  "ms_per_unit": …, "r2": …, "points": [[…, …]], "residuals": […] } },
//!       "distortion": { …, "on_ms": 0.12 },
//!       "simulated": { "skipped": "the preset does not simulate on the GPU" } } }] }
//! ```
//!
//! `ms_per_unit_per_megapixel` is null for a count (points, simulated, lights, decals), whose cost is not
//! per pixel; `fixed_ms`, `ms_per_unit` and `r2` are null where fewer than two amounts were timed.
//!
//! **Reports.** Every report carries the adapter, its backend, the CLI's build (`commit`, the
//! stamp the binary was built with; null outside git), the frames, warm-up and repeats, and per run
//! its size and preset. `--out <file>` writes it. `--baseline <file>` compares a per-effect report
//! (this run's, or `--report <file>`'s without drawing) with an earlier one and fails (`ok`
//! false) when an effect got dearer by more than `--regress-percent` (15) **and** more than
//! `--regress-ms` (0.05), listing the regressions and the improvements.
//!
//! It needs a real GPU with timestamp queries: on a CPU rasteriser the times measure its emulation
//! and say nothing of a budget (the report says which adapter it ran on). On WSL a renderer opens
//! a GPU only with `INTEGRA_GPU=host`; there it is the host's display GPU, so run it only through
//! `scripts/render.sh` (the sandbox's `gpu-run`, one run at a time; over Dozen, Vulkan translated to
//! Direct3D 12, so its times are not a native driver's). Elsewhere `INTEGRA_ADAPTER=<name>`
//! picks the adapter.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use integra_render::{
    Camera, Decal, DecalKind, MeshBatch, MeshId, MeshInstance, ModelInstance, PointLight, Renderer, RibbonPoint, Shading, Tier,
    Vfx, VfxMaterial, VfxMesh, VfxPieces, VfxRibbon, VfxShape, VfxSimFrame, VfxSprite, VfxVolume, VfxVolumeShape, VolumeDetail,
};
use integra_vfx::{Body, Cost, EffectId, Gpu, GpuModel, Instance, Library, Output, Quality, ShapeKind, What};
use serde_json::{Value, json};

use super::library::Files;
use super::stage::{self, Backdrop, Drawn, Plan, StageArgs};
use super::{Game, round};
use crate::parse_size;

#[derive(clap::Args)]
pub struct BenchArgs {
    /// The pictures' sizes, WIDTHxHEIGHT, comma-separated.
    #[arg(long, value_delimiter = ',', value_parser = parse_size, default_value = "1920x1080,2560x1440")]
    pub size: Vec<(u32, u32)>,
    /// The game's presets, comma-separated.
    #[arg(long, value_delimiter = ',', default_value = "high,max")]
    pub quality: Vec<String>,
    /// How many volumes each volume scene holds, comma-separated.
    #[arg(long, value_delimiter = ',', default_value = "0,1,4,16")]
    pub volumes: Vec<usize>,
    /// The effects of the heavy scene (the default mode's and `--features`'), comma-separated
    /// (each played at `--age`), beside one another.
    #[arg(long, value_delimiter = ',', default_value = "great-fireball-impact,inferno-pillar,fire-dragon-impact,great-fireball-impact")]
    pub effects: Vec<String>,
    /// The age the heavy scene's effects are played at, seconds.
    #[arg(long, default_value_t = 0.6)]
    pub age: f32,
    /// How the heavy scene's volumes claim the renderer's march ([`Claims`]).
    #[arg(long, value_enum, default_value_t = Claims::Ranked)]
    pub claims: Claims,
    /// Frames drawn before a scene is first measured (pipelines compiled, timestamps flowing).
    #[arg(long, default_value_t = 20)]
    pub warmup: u32,
    /// Frames timed in each batch, their median taken.
    #[arg(long, default_value_t = 60)]
    pub frames: u32,
    /// Batches of each scene compared (`--each`, `--features`, `--calibrate`), interleaved with
    /// those of what it is compared with.
    #[arg(long, default_value_t = 3)]
    pub repeats: u32,
    /// Every effect alone at its densest age, at its authored size and at the biggest a skill
    /// plays it for: its marginal milliseconds over the empty stage.
    #[arg(long, conflicts_with_all = ["features", "calibrate"])]
    pub each: bool,
    /// The effects `--each` plays, comma-separated (default: every one but the parts; a part named
    /// is played).
    #[arg(long, value_delimiter = ',')]
    pub only: Vec<String>,
    /// The heavy scene whole, then without each kind of thing it hands the frame: what each kind
    /// costs.
    #[arg(long, conflicts_with = "calibrate")]
    pub features: bool,
    /// Sweep each unit `integra_vfx::Cost` counts and fit milliseconds per unit.
    #[arg(long)]
    pub calibrate: bool,
    /// Write the report here (JSON).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// An earlier `--each` report: estimate every effect in it with the cost model
    /// (`integra_vfx::GpuModel`, played again at its densest age from the bench camera) beside
    /// its measured milliseconds, and the error. Draws nothing.
    #[arg(long, conflicts_with_all = ["each", "features", "calibrate", "baseline"])]
    pub fit: Option<PathBuf>,
    /// The GPU whose model `--fit` estimates with (`rtx-3080-laptop`, `intel-uhd`; default: the one
    /// the report's adapter names).
    #[arg(long, requires = "fit")]
    pub gpu: Option<String>,
    /// An earlier `--each` report: fail if an effect's marginal milliseconds got dearer than it
    /// past the thresholds.
    #[arg(long)]
    pub baseline: Option<PathBuf>,
    /// Compare this `--each` report with `--baseline` instead of drawing anything.
    #[arg(long, requires = "baseline")]
    pub report: Option<PathBuf>,
    /// A regression is dearer by more than this percentage of the baseline...
    #[arg(long, default_value_t = 15.0)]
    pub regress_percent: f64,
    /// ...and by more than this many milliseconds.
    #[arg(long, default_value_t = 0.05)]
    pub regress_ms: f64,
    /// The library (default: the game's).
    #[arg(long)]
    pub library: Option<PathBuf>,
}

/// What the densest age weighs a moment of an effect by: screens of fill, of surfaces, of distortion
/// and of march (`integra_vfx::Cost`), each times its weight.
pub const DENSEST: [f32; 4] = [1.0, 1.0, 1.0, 4.0];
/// The ages over an effect's life the densest is picked from.
const AGES: u32 = 32;
/// Frames drawn at the start of a batch before its frames are timed.
const SETTLE: u32 = 2;
/// Frames drawn past a batch's last at most, waiting for its timestamps to come back.
const TAIL: u32 = 8;

/// A burst a few metres across, half way through its life: billowing smoke round a fire cooling.
fn burst(at: [f32; 3], radius: f32, seed: f32) -> VfxVolume {
    let transform = [[radius, 0.0, 0.0, 0.0], [0.0, radius, 0.0, 0.0], [0.0, 0.0, radius, 0.0], [at[0], at[1], at[2], 1.0]];
    VfxVolume::new(VfxVolumeShape::Ball, transform, 9.0)
        .with_albedo([0.13, 0.12, 0.11])
        .with_fire(0, 1.8, 0.45)
        .with_noise(2.1, 1.0, 0.05, 0.5)
        .with_flow([0.0, 0.12, 0.0], 0.0)
        .with_shape(0.12, 0.0, 1.0)
        .with_time(seed)
}

/// `count` bursts round the stage's middle, all in view of the bench camera (a ring, then a
/// second).
fn bursts(count: usize) -> Vec<VfxVolume> {
    (0..count)
        .map(|i| {
            let ring = (i / 8) as f32;
            let angle = i as f32 / 8.0 * std::f32::consts::TAU + ring * 0.4;
            let reach = 3.0 + ring * 3.5;
            burst([reach * angle.cos(), 2.0 + ring * 0.8, reach * angle.sin() - 1.0], 1.6, i as f32 * 1.7)
        })
        .collect()
}

const CAMERA: Camera = Camera { eye: [0.0, 4.5, 15.0], target: [0.0, 2.0, 0.0], fov_y: 0.9, near: 0.1, far: 1000.0, up: Camera::UP };

// ---- measuring ----------------------------------------------------------------------------------

/// The median of `values` (none: nothing).
fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    Some(if n % 2 == 1 { sorted[n / 2] } else { (sorted[n / 2 - 1] + sorted[n / 2]) * 0.5 })
}

/// The median absolute deviation of `values` from their median.
fn mad(values: &[f64]) -> Option<f64> {
    let middle = median(values)?;
    median(&values.iter().map(|v| (v - middle).abs()).collect::<Vec<_>>())
}

/// One batch's timed frames: each one's total, and each pass's time.
#[derive(Default)]
struct Batch {
    total: Vec<f64>,
    passes: BTreeMap<&'static str, Vec<f64>>,
}

impl Batch {
    fn pass(&self, pass: &str) -> f64 {
        self.passes.get(pass).and_then(|times| median(times)).unwrap_or(0.0)
    }
}

/// What a frame holds besides the stage's ground and figure: what the effects made, their debris
/// beside the ground, and the body they play on (drawn in both scenes of a comparison).
struct Scene<'a> {
    drawn: Drawn<'a>,
    meshes: Vec<MeshBatch<'a>>,
    models: &'a [ModelInstance],
}

/// The stage every scene is drawn on.
struct Set {
    ground: MeshId,
    ground_instance: [MeshInstance; 1],
    figure: [integra_render::Instance; 1],
}

impl Set {
    /// The stage's meshes: its ground, then `debris`.
    fn meshes<'a>(&'a self, debris: Vec<MeshBatch<'a>>) -> Vec<MeshBatch<'a>> {
        let mut meshes = vec![MeshBatch::Transient { mesh: self.ground, instances: &self.ground_instance }];
        meshes.extend(debris);
        meshes
    }

    /// The empty stage.
    fn empty(&self) -> Scene<'_> {
        Scene { drawn: Drawn::NOTHING, meshes: self.meshes(Vec::new()), models: &[] }
    }
}

/// `sim` as it is handed over in a batch's frame `k`: born in the first, stepped once in each
/// after (a new serial every frame, so it is stepped rather than drawn again).
fn stepped(sim: VfxSimFrame<'_>, k: u32, serial: u64) -> VfxSimFrame<'_> {
    if sim.layers.is_empty() {
        return sim;
    }
    if k == 0 { VfxSimFrame { serial, ..sim } } else { VfxSimFrame { births: &[], clears: &[], steps: 1, serial, ..sim } }
}

/// The renderer, and how it times scenes.
struct Timer {
    renderer: Renderer,
    warmup: u32,
    frames: u32,
    repeats: u32,
    serial: u64,
    time: f32,
}

/// What one scene costs over another: the median over the pairs of batches of (its batch's
/// median − the other's), in total and per pass, with its spread.
#[derive(Default)]
struct Marginal {
    deltas: Vec<f64>,
    base: Vec<f64>,
    with: Vec<f64>,
    passes: BTreeMap<&'static str, Vec<f64>>,
    timed: [usize; 2],
}

impl Marginal {
    /// A pair more: a batch of the scene taken as given and one of the scene with more in it. A pass counts once a
    /// pair, in every pair either drew it in.
    fn pair(&mut self, a: &Batch, b: &Batch) {
        self.timed[0] += a.total.len();
        self.timed[1] += b.total.len();
        let (Some(before), Some(after)) = (median(&a.total), median(&b.total)) else { return };
        self.base.push(before);
        self.with.push(after);
        self.deltas.push(after - before);
        for &pass in a.passes.keys().chain(b.passes.keys()).collect::<BTreeSet<_>>() {
            self.passes.entry(pass).or_default().push(b.pass(pass) - a.pass(pass));
        }
    }

    fn ms(&self) -> Option<f64> {
        median(&self.deltas)
    }

    fn json(&self) -> serde_json::Map<String, Value> {
        let r = |v: Option<f64>| v.map(|v| round(v, 4));
        let mut map = serde_json::Map::new();
        map.insert("ms".into(), json!(r(self.ms())));
        map.insert("min_ms".into(), json!(r(self.deltas.iter().copied().reduce(f64::min))));
        map.insert("max_ms".into(), json!(r(self.deltas.iter().copied().reduce(f64::max))));
        map.insert("mad_ms".into(), json!(r(mad(&self.deltas))));
        map.insert("base_ms".into(), json!(r(median(&self.base))));
        map.insert("with_ms".into(), json!(r(median(&self.with))));
        let passes: serde_json::Map<String, Value> =
            self.passes.iter().filter_map(|(p, d)| Some((p.to_string(), json!(round(median(d)?, 4))))).collect();
        map.insert("passes".into(), Value::Object(passes));
        map.insert("timed".into(), json!(self.timed));
        map
    }
}

impl Timer {
    fn draw(&mut self, set: &Set, scene: &Scene, k: u32) -> Result<(), String> {
        self.serial += 1;
        let mut drawn = scene.drawn;
        drawn.vfx.sim = stepped(drawn.vfx.sim, k, self.serial);
        let frame =
            stage::frame(CAMERA, &scene.meshes, &set.figure, scene.models, drawn, stage::lighting(Backdrop::Bright), self.time);
        self.renderer.draw(&frame).map_err(|e| e.to_string())?;
        self.renderer.finish().map_err(|e| e.to_string())
    }

    /// `scene` drawn `--warmup` frames, untimed.
    fn warm(&mut self, set: &Set, scene: &Scene) -> Result<(), String> {
        for k in 0..self.warmup {
            self.draw(set, scene, k)?;
            self.renderer.gpu_timings();
        }
        Ok(())
    }

    /// A batch of `scene`: two frames to settle, then `--frames` timed (the frames are told by
    /// their numbers: a timing that comes back late belongs to the frame it names), then as many
    /// more as its last frame's timing takes to come back, up to [`TAIL`].
    fn batch(&mut self, set: &Set, scene: &Scene) -> Result<Batch, String> {
        let mut batch = Batch::default();
        // Frames are numbered as submitted: those after `from` up to `to` are timed.
        let from = self.renderer.submitted_frames() + SETTLE as u64;
        let to = from + self.frames as u64;
        let mut newest = 0;
        for k in 0..SETTLE + self.frames + TAIL {
            self.draw(set, scene, k)?;
            if let Some(t) = self.renderer.gpu_timings()
                && t.frame > newest
            {
                newest = t.frame;
                if t.frame > from && t.frame <= to {
                    batch.total.push(t.total_ms as f64);
                    for p in &t.passes {
                        batch.passes.entry(p.pass).or_default().push(p.ms as f64);
                    }
                }
            }
            if k + 1 >= SETTLE + self.frames && newest >= to {
                break;
            }
        }
        Ok(batch)
    }

    /// What `with` costs over `base`: `--repeats` pairs of batches, the order turned each pair.
    /// `base` is taken as warm; `with` is warmed first.
    fn marginal(&mut self, set: &Set, base: &Scene, with: &Scene) -> Result<Marginal, String> {
        self.warm(set, with)?;
        let mut m = Marginal::default();
        for r in 0..self.repeats.max(1) {
            let (a, b) = if r % 2 == 0 {
                let a = self.batch(set, base)?;
                (a, self.batch(set, with)?)
            } else {
                let b = self.batch(set, with)?;
                (self.batch(set, base)?, b)
            };
            m.pair(&a, &b);
        }
        Ok(m)
    }

    /// A scene alone: `--warmup` frames, then one batch.
    fn alone(&mut self, set: &Set, scene: &Scene) -> Result<Batch, String> {
        self.warm(set, scene)?;
        self.batch(set, scene)
    }
}

/// How the renderer of a preset draws effects, by its settings as its adapter keeps them: what an
/// effect is played as for it.
#[derive(Clone, Copy)]
struct Draws {
    volumes: bool,
    fog: bool,
    simulated: bool,
    /// Whether it draws decals (the `High` tier's: WebGPU), their stand-ins where not.
    decals: bool,
    quality: Quality,
}

impl Draws {
    /// What it draws, as the client's budget bakes an effect's cost for it.
    fn kinds(&self) -> integra_vfx::Draws {
        integra_vfx::Draws { volumes: self.volumes, fog: self.fog, decals: self.decals, simulated: self.simulated }
    }

    /// An output to play into as the client does (`compact`: flipbook emitters handed over as
    /// records), or with them expanded, as `integra_vfx::measure` counts them.
    fn output(&self, compact: bool) -> Output {
        let mut out = self.kinds().output();
        out.compact = compact;
        out
    }
}

/// A renderer for one size and preset, with the stage on it and the library's textures and
/// debris pieces.
struct Rig {
    timer: Timer,
    set: Set,
    pieces: VfxPieces,
    draws: Draws,
    aspect: f32,
}

impl Rig {
    fn new(args: &BenchArgs, game: &Game, files: &Files, library: &Library, layers: &integra_vfx::Layers, size: (u32, u32), preset: &str) -> Result<Rig, String> {
        let (mut settings, quality) = (game.preset)(preset)?;
        settings.gpu_timing = true;
        settings.auto_exposure = false;
        let mut renderer = pollster::block_on(Renderer::headless(size.0, size.1, settings)).map_err(|e| e.to_string())?;
        renderer.capture_errors();
        if !renderer.gpu_timed() {
            return Err(format!("{}: no timestamp queries (tier {:?}), nothing can be timed", renderer.adapter_name(), renderer.tier()));
        }
        layers.upload(library, &mut renderer);
        let mut pieces = VfxPieces::default();
        for (index, piece) in library.pieces.iter().enumerate() {
            let path = files.dir.join("debris").join(&piece.scan);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut baked = integra_model::scan::bake(&piece.scan, &bytes)?;
            pieces.upload(&mut renderer, index, &mut baked).map_err(|e| format!("debris `{}`: {e}", piece.name))?;
        }
        let (vertices, indices) = stage::ground(120.0, 200);
        let ground = renderer.upload_mesh(&vertices, &indices, Shading::Ground);
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let set = Set {
            ground,
            ground_instance: [MeshInstance { transform: identity, color: [1.0, 1.0, 1.0, 0.0] }],
            figure: [integra_render::Instance::new([1.2, 0.875, 1.5], [0.2, 0.875, 0.14], [0.32, 0.3, 0.28]).with_roughness(0.8)],
        };
        let s = renderer.settings();
        let draws = Draws {
            volumes: s.vfx_volumes != VolumeDetail::Off,
            fog: s.volumetrics != integra_render::Volumetrics::Off,
            simulated: stage::simulated(&s),
            decals: renderer.tier() >= Tier::High,
            quality,
        };
        let timer = Timer { renderer, warmup: args.warmup, frames: args.frames.max(1), repeats: args.repeats.max(1), serial: 0, time: stage::time(args.age) };
        Ok(Rig { timer, set, pieces, draws, aspect: size.0 as f32 / size.1 as f32 })
    }

    /// The renderer's own complaints, if it made any: nothing it timed is to be trusted then.
    fn check(&self) -> Result<(), String> {
        let errors = self.timer.renderer.take_errors();
        if !errors.is_empty() {
            return Err(format!("the renderer: {errors:?}"));
        }
        Ok(())
    }

    /// What every run says of where it ran.
    fn run_json(&self, size: (u32, u32), preset: &str) -> serde_json::Map<String, Value> {
        let (w, h) = self.timer.renderer.render_size();
        let mut map = serde_json::Map::new();
        map.insert("size".into(), json!(format!("{}x{}", size.0, size.1)));
        map.insert("drawn".into(), json!(format!("{w}x{h}")));
        map.insert("megapixels".into(), json!(round(w as f64 * h as f64 / 1e6, 4)));
        map.insert("preset".into(), json!(preset));
        map.insert("quality".into(), json!(self.draws.quality.name()));
        map.insert("volumes".into(), json!(self.draws.volumes));
        map.insert("fog".into(), json!(self.draws.fog));
        map.insert("simulated".into(), json!(self.draws.simulated));
        map.insert("decals".into(), json!(self.draws.decals));
        map
    }
}

/// What every report says of the run: where, which build, how measured.
fn envelope(mode: &str, args: &BenchArgs, adapter: &str, backend: &str, runs: Vec<Value>) -> Value {
    json!({
        "mode": mode,
        "adapter": adapter,
        "backend": backend,
        "commit": integra_host::commit(),
        "frames": args.frames,
        "warmup": args.warmup,
        "repeats": args.repeats,
        "runs": runs,
    })
}

fn passes_json(batch: &Batch) -> serde_json::Map<String, Value> {
    batch.passes.iter().filter_map(|(p, t)| Some((p.to_string(), json!(round(median(t)?, 3))))).collect()
}

pub fn bench(args: BenchArgs, game: &Game) -> Result<Value, String> {
    if let (Some(baseline), Some(report)) = (&args.baseline, &args.report) {
        return compare_files(baseline, report, &args);
    }
    if args.baseline.is_some() && !args.each {
        return Err("--baseline compares `--each` reports".into());
    }
    let files = Files::read(args.library.as_deref().unwrap_or(&game.library))?;
    if let Some(path) = &args.fit {
        return fit_model(&read_report(path)?, args.gpu.as_deref(), game, &files);
    }
    let mut report = if args.each {
        each(&args, game, &files)?
    } else if args.features {
        features(&args, game, &files)?
    } else if args.calibrate {
        calibrate(&args, game, &files)?
    } else {
        default(&args, game, &files)?
    };
    if let Some(path) = &args.out {
        std::fs::write(path, serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Some(baseline) = &args.baseline {
        let earlier = read_report(baseline)?;
        let compared = compare(&earlier, &report, args.regress_percent, args.regress_ms);
        report["ok"] = compared["ok"].clone();
        report["baseline"] = compared;
        report["baseline"]["file"] = json!(baseline.display().to_string());
    }
    Ok(report)
}

/// The library read whole, its textures decoded, and the effects `specs` name in it.
fn open(files: &Files, specs: &[String]) -> Result<(Library, integra_vfx::Layers, Vec<EffectId>), String> {
    let (library, ids, _) = files.chosen(specs)?;
    let layers = files.layers(&library)?;
    Ok((library, layers, ids))
}

// ---- the default mode -----------------------------------------------------------------------------

/// How the heavy scene's volumes claim the renderer's march (`--claims`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Claims {
    /// As the client plays them: each effect's volumes ranked by how big it looks from the bench
    /// camera (its cost curve's reach over its distance: the significance order, every one a
    /// threat), and those the march would starve beside the claims before them handed over to
    /// their stand-ins (`VolumeDetail::marched`).
    Ranked,
    /// Every volume of one rank and none handed over: the march shared alike, as it was before
    /// volumes were ranked.
    Alike,
    /// Ranked, and every claim but the first handed over to its stand-ins: what a frame saves by
    /// marching only the volume that matters most.
    First,
}

impl Claims {
    fn name(self) -> &'static str {
        match self {
            Claims::Ranked => "ranked",
            Claims::Alike => "alike",
            Claims::First => "first",
        }
    }
}

/// The heavy load: `named` side by side across the stage at `age`, played as `rig` draws, their
/// volumes claiming the march as `claims` says.
fn heavy(library: &Library, named: &[EffectId], age: f32, rig: &Rig, claims: Claims) -> Output {
    let draws = &rig.draws;
    let n = named.len() as f32;
    let place = |i: usize| [(i as f32 - (n - 1.0) * 0.5) * 5.0, 0.0, -1.0];
    let instance = |i: usize, rank: u32, volumes: f32| Instance {
        ground: Some(&stage::level),
        rank,
        volumes,
        ..Instance::at(named[i], i as u64 + 1, age, place(i), [1.0, 0.0, 0.0])
    };
    // The client's order: the biggest on the picture first.
    let mut order: Vec<(f32, usize)> = named
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let reach = integra_vfx::bake(library, id, draws.quality, draws.kinds()).reach;
            (reach / integra_math::vec::distance(CAMERA.eye, place(i)), i)
        })
        .collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Each that has volumes claims the pixels they cover of the target they are marched into.
    let (w, h) = rig.timer.renderer.render_size();
    let half = (w / 2).max(1) as f32 * (h / 2).max(1) as f32;
    let claiming: Vec<(usize, f32)> = order
        .iter()
        .filter_map(|&(_, i)| {
            let mut alone = draws.output(true);
            integra_vfx::play(library, &instance(i, 0, 1.0), draws.quality, &mut alone);
            let pixels = alone.volumes.iter().map(|v| v.screens(&CAMERA, rig.aspect)).sum::<f32>() * half;
            (pixels > 0.0).then_some((i, pixels))
        })
        .collect();
    let claimed: Vec<f32> = claiming.iter().map(|c| c.1).collect();
    let mut marched = vec![true; claimed.len()];
    match claims {
        Claims::Ranked => rig.timer.renderer.settings().vfx_volumes.marched(&claimed, &mut marched),
        Claims::Alike => {}
        Claims::First => marched.iter_mut().skip(1).for_each(|m| *m = false),
    }
    let mut output = draws.output(true);
    for (rank, &(_, i)) in order.iter().enumerate() {
        let rank = if claims == Claims::Alike { 0 } else { rank as u32 };
        let kept = claiming.iter().zip(&marched).find(|(c, _)| c.0 == i).is_none_or(|(_, m)| *m);
        integra_vfx::play(library, &instance(i, rank, if kept { 1.0 } else { 0.0 }), draws.quality, &mut output);
    }
    output
}

/// Everything `out` made, as the frame is handed it (anything `Drawn` gains beyond these left as
/// the empty stage's).
#[allow(clippy::needless_update)]
fn drawn<'a>(out: &'a Output, ribbons: &'a [VfxRibbon<'a>]) -> Drawn<'a> {
    Drawn { particles: &out.particles, effects: &out.effects, lights: &out.lights, vfx: out.vfx(ribbons), ..Drawn::NOTHING }
}

fn default(args: &BenchArgs, game: &Game, files: &Files) -> Result<Value, String> {
    let (library, layers, named) = open(files, &args.effects)?;
    let mut runs = Vec::new();
    let (mut adapter, mut backend) = (String::new(), String::new());
    for &size in &args.size {
        for preset in &args.quality {
            let mut rig = Rig::new(args, game, files, &library, &layers, size, preset)?;
            adapter = rig.timer.renderer.adapter_name().to_string();
            backend = format!("{:?}", rig.timer.renderer.backend());
            let mut scenes = Vec::new();
            for &count in &args.volumes {
                let volumes = if rig.draws.volumes { bursts(count) } else { Vec::new() };
                let scene = Scene { drawn: Drawn { vfx: Vfx { volumes: &volumes, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                scenes.push((format!("{count} volumes"), rig.timer.alone(&rig.set, &scene)?));
            }
            let output = heavy(&library, &named, args.age, &rig, args.claims);
            let ribbons = output.ribbons();
            let mut sorted = Vec::new();
            let debris = rig.pieces.batches(&output.debris, &mut sorted);
            let scene = Scene { drawn: drawn(&output, &ribbons), meshes: rig.set.meshes(debris), models: &[] };
            let batch = rig.timer.alone(&rig.set, &scene)?;
            scenes.push((format!("effects ({} volumes)", output.volumes.len()), batch));
            rig.check()?;
            for (scene, batch) in scenes {
                let mut run = rig.run_json(size, preset);
                run.insert("scene".into(), json!(scene));
                run.insert("claims".into(), json!(args.claims.name()));
                run.insert("frames".into(), json!(batch.total.len()));
                run.insert("total_ms".into(), json!(median(&batch.total).map(|v| round(v, 3))));
                run.insert("passes".into(), Value::Object(passes_json(&batch)));
                runs.push(Value::Object(run));
            }
        }
    }
    Ok(envelope("default", args, &adapter, &backend, runs))
}

// ---- --each -----------------------------------------------------------------------------------------

/// Where and how an effect is played alone: at the stage's middle (a body's effect at its feet),
/// facing the camera; one that trails flies along +x at 30 m/s, let go where its life as authored
/// ends (as the game's cost test plays a flight), its origin held in view and its wake behind it.
struct Staged {
    origin: [f32; 3],
    forward: [f32; 3],
    velocity: [f32; 3],
    until: f32,
    scale: f32,
}

impl Staged {
    fn new(library: &Library, id: EffectId, scale: f32, body: bool) -> Staged {
        let effect = library.effect(id);
        let origin = if body { [0.0; 3] } else { [0.0, 1.0, 0.0] };
        if effect.trails() {
            Staged { origin, forward: [1.0, 0.0, 0.0], velocity: [30.0, 0.0, 0.0], until: effect.duration, scale }
        } else {
            Staged { origin, forward: [0.0, 0.0, 1.0], velocity: [0.0; 3], until: f32::INFINITY, scale }
        }
    }

    fn instance<'a>(&self, id: EffectId, age: f32, body: Option<&'a dyn Body>) -> Instance<'a> {
        Instance {
            velocity: self.velocity,
            scale: self.scale,
            until: self.until,
            ground: Some(&stage::level),
            body,
            ..Instance::at(id, 1, age, self.origin, self.forward)
        }
    }

    /// How long it is looked at: until the last of it is gone (a few seconds of one kept).
    fn span(&self, library: &Library, id: EffectId) -> f32 {
        let lasts = integra_vfx::lasts_until(library, id, self.until);
        if lasts.is_finite() { lasts.min(6.0) } else { 4.0 }
    }
}

/// What the densest age weighs `cost` by ([`DENSEST`]).
fn weight(cost: &Cost) -> f32 {
    DENSEST[0] * cost.fill + DENSEST[1] * cost.surfaces + DENSEST[2] * cost.distortion + DENSEST[3] * cost.march
}

/// The first of the heaviest of `scores` (none: nothing).
fn densest_of(scores: &[f32]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, s) in scores.iter().enumerate() {
        if best.is_none_or(|b| *s > scores[b]) {
            best = Some(i);
        }
    }
    best
}

/// The densest age of `id` staged as `staged`, and what it costs then.
fn densest(library: &Library, id: EffectId, staged: &Staged, body: Option<&dyn Body>, draws: &Draws, aspect: f32) -> (f32, Cost) {
    let span = staged.span(library, id);
    // One output over increasing ages: a simulation steps on from one to the next.
    let mut out = draws.output(false);
    let mut samples = Vec::new();
    for k in 0..AGES {
        let age = span * (k as f32 + 0.5) / AGES as f32;
        out.clear();
        integra_vfx::play(library, &staged.instance(id, age, body), draws.quality, &mut out);
        samples.push((age, integra_vfx::measure(&out, &CAMERA, aspect)));
    }
    let scores: Vec<f32> = samples.iter().map(|(_, c)| weight(c)).collect();
    densest_of(&scores).map_or((0.0, Cost::default()), |i| samples[i])
}

/// Whether `id` spawns on a body.
fn on_body(library: &Library, id: EffectId) -> bool {
    library.effect(id).layers.iter().any(|l| matches!(&l.what, What::Sprites(e) if e.shape == ShapeKind::Body))
}

/// The game's character standing at the stage's middle, for an effect that spawns on a body (none
/// without the game's figure).
fn standing(library: &Library, id: EffectId, game: &Game) -> Result<Option<Plan>, String> {
    if game.figure.is_none() || !on_body(library, id) {
        return Ok(None);
    }
    let mut args = StageArgs::defaults();
    (args.speed, args.frames, args.fps) = (Some(0.0), 1, 0);
    let name = library.effect(id).name.clone();
    Plan::new(library, std::slice::from_ref(&name), &args, game, &["high"], &name).map(Some)
}

fn each(args: &BenchArgs, game: &Game, files: &Files) -> Result<Value, String> {
    let (library, layers, chosen) = open(files, &args.only)?;
    let ids: Vec<EffectId> = if args.only.is_empty() { chosen.into_iter().filter(|id| !library.effect(*id).part).collect() } else { chosen };
    let sizes = (game.sizes)();
    let mut runs = Vec::new();
    let (mut adapter, mut backend) = (String::new(), String::new());
    for &size in &args.size {
        for preset in &args.quality {
            let mut rig = Rig::new(args, game, files, &library, &layers, size, preset)?;
            adapter = rig.timer.renderer.adapter_name().to_string();
            backend = format!("{:?}", rig.timer.renderer.backend());
            let empty = rig.set.empty();
            let stage_batch = rig.timer.alone(&rig.set, &empty)?;
            // The body, uploaded once: the first effect that spawns on one.
            let mut model: Option<ModelInstance> = None;
            let mut effects = Vec::new();
            for &id in &ids {
                let effect = library.effect(id);
                let plan = standing(&library, id, game)?;
                let body = plan.as_ref().and_then(|p| p.stage.body.as_ref());
                if let Some(body) = body
                    && model.is_none()
                {
                    let renderer = &mut rig.timer.renderer;
                    let uploaded = renderer.upload_prepared(body.baked(), &integra_render::Prepared::of(body.baked()));
                    model = Some(ModelInstance {
                        model: uploaded,
                        transform: body.transform,
                        bones: body.bones().to_vec().into(),
                        tints: integra_render::Tints::NONE,
                        cloth: integra_render::Shared::EMPTY,
                        flash: ModelInstance::NO_FLASH,
                        dissolve: ModelInstance::SOLID,
                    });
                }
                let models: &[ModelInstance] = match (&model, body) {
                    (Some(m), Some(_)) => std::slice::from_ref(m),
                    _ => &[],
                };
                let base = Scene { drawn: Drawn::NOTHING, meshes: rig.set.meshes(Vec::new()), models };
                let biggest = sizes.get(&effect.name).map(|s| effect.scale_for(*s)).filter(|s| *s > 1.0);
                let scales = std::iter::once(("authored", 1.0)).chain(biggest.map(|s| ("biggest", s)));
                for (label, scale) in scales {
                    let staged = Staged::new(&library, id, scale, body.is_some());
                    let as_body = body.map(|b| b as &dyn Body);
                    let (age, cost) = densest(&library, id, &staged, as_body, &rig.draws, rig.aspect);
                    let mut output = rig.draws.output(true);
                    integra_vfx::play(&library, &staged.instance(id, age, as_body), rig.draws.quality, &mut output);
                    let ribbons = output.ribbons();
                    let mut sorted = Vec::new();
                    let debris = rig.pieces.batches(&output.debris, &mut sorted);
                    let scene = Scene { drawn: drawn(&output, &ribbons), meshes: rig.set.meshes(debris), models };
                    let m = rig.timer.marginal(&rig.set, &base, &scene)?;
                    let mut entry = serde_json::Map::new();
                    entry.insert("effect".into(), json!(effect.name));
                    entry.insert("scale".into(), json!(label));
                    entry.insert("factor".into(), json!(round(scale as f64, 3)));
                    entry.insert("age".into(), json!(round(age as f64, 3)));
                    entry.insert("span".into(), json!(round(staged.span(&library, id) as f64, 3)));
                    entry.insert("moving".into(), json!(staged.velocity != [0.0; 3]));
                    entry.insert("body".into(), json!(body.is_some()));
                    entry.insert("weight".into(), json!(round(weight(&cost) as f64, 4)));
                    entry.insert("cost".into(), json!(cost));
                    entry.extend(m.json());
                    effects.push(Value::Object(entry));
                }
            }
            rig.check()?;
            let mut run = rig.run_json(size, preset);
            run.insert("stage_ms".into(), json!(median(&stage_batch.total).map(|v| round(v, 3))));
            run.insert("stage_passes".into(), Value::Object(passes_json(&stage_batch)));
            run.insert("densest".into(), json!(format!("of {AGES} ages over its life, the first where fill × {} + surfaces × {} + distortion × {} + march × {} (integra_vfx::measure from the bench camera) is most", DENSEST[0], DENSEST[1], DENSEST[2], DENSEST[3])));
            run.insert("effects".into(), json!(effects));
            runs.push(Value::Object(run));
        }
    }
    Ok(envelope("each", args, &adapter, &backend, runs))
}

// ---- --features -------------------------------------------------------------------------------------

/// A kind of thing a frame's effects hand the renderer, taken out of the frame alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Feature {
    /// Flipbook sprites handed over one by one (`Vfx::sprites`, distortions aside).
    Sprites,
    /// Flipbook emitters the renderer expands (`Vfx::emitters`: on the GPU at `High`).
    Emitters,
    /// Procedural soft particles and effect particles (fire, smoke, sparks).
    Particles,
    /// Ribbons and meshes (distorting ones among them).
    Surfaces,
    Volumes,
    /// Distorting sprites, ribbons and meshes.
    Distortions,
    /// Particles simulated on the GPU (`Vfx::sim`).
    Simulated,
    /// Effects' point lights.
    Lights,
    /// Fog in the air (`Vfx::fog`).
    Fog,
    /// Pieces of debris (drawn with the scene's meshes).
    Debris,
}

impl Feature {
    const ALL: [Feature; 10] = [
        Feature::Sprites,
        Feature::Emitters,
        Feature::Particles,
        Feature::Surfaces,
        Feature::Volumes,
        Feature::Distortions,
        Feature::Simulated,
        Feature::Lights,
        Feature::Fog,
        Feature::Debris,
    ];

    fn name(self) -> &'static str {
        match self {
            Feature::Sprites => "sprites",
            Feature::Emitters => "emitters",
            Feature::Particles => "particles",
            Feature::Surfaces => "surfaces",
            Feature::Volumes => "volumes",
            Feature::Distortions => "distortions",
            Feature::Simulated => "simulated",
            Feature::Lights => "lights",
            Feature::Fog => "fog",
            Feature::Debris => "debris",
        }
    }
}

/// A frame's effects split by kind, to hand over with one kind left out.
struct Split<'a> {
    whole: Drawn<'a>,
    /// Its sprites but the distortions, and the distortions alone.
    plain_sprites: Vec<VfxSprite>,
    distort_sprites: Vec<VfxSprite>,
    /// Its ribbons and meshes but the distorting ones.
    plain_ribbons: Vec<VfxRibbon<'a>>,
    plain_meshes: Vec<VfxMesh>,
}

impl<'a> Split<'a> {
    fn new(whole: Drawn<'a>) -> Split<'a> {
        let v = whole.vfx;
        let distorts = |material: u32| v.materials.get(material as usize).is_some_and(|m| m.flags() & VfxMaterial::DISTORT != 0);
        let (distort_sprites, plain_sprites) = v.sprites.iter().partition(|s| s.book & VfxSprite::DISTORT != 0);
        Split {
            whole,
            plain_sprites,
            distort_sprites,
            plain_ribbons: v.ribbons.iter().filter(|r| !distorts(r.material)).copied().collect(),
            plain_meshes: v.meshes.iter().filter(|m| !distorts(m.material)).copied().collect(),
        }
    }

    /// The frame without `feature`, and how many things that took out.
    fn without(&'a self, feature: Feature, debris: usize) -> (Drawn<'a>, usize) {
        let w = self.whole;
        let v = w.vfx;
        match feature {
            Feature::Sprites => (Drawn { vfx: Vfx { sprites: &self.distort_sprites, ..v }, ..w }, self.plain_sprites.len()),
            Feature::Emitters => (Drawn { vfx: Vfx { emitters: &[], ..v }, ..w }, v.emitters.len()),
            Feature::Particles => (Drawn { particles: &[], effects: &[], ..w }, w.particles.len() + w.effects.len()),
            Feature::Surfaces => (Drawn { vfx: Vfx { ribbons: &[], meshes: &[], ..v }, ..w }, v.ribbons.len() + v.meshes.len()),
            Feature::Volumes => (Drawn { vfx: Vfx { volumes: &[], ..v }, ..w }, v.volumes.len()),
            Feature::Distortions => {
                let gone = self.distort_sprites.len() + v.ribbons.len() - self.plain_ribbons.len() + v.meshes.len() - self.plain_meshes.len();
                (Drawn { vfx: Vfx { sprites: &self.plain_sprites, ribbons: &self.plain_ribbons, meshes: &self.plain_meshes, ..v }, ..w }, gone)
            }
            Feature::Simulated => {
                let alive = v.sim.looks.iter().map(|l| (l.count * l.keep).round() as usize).sum();
                (Drawn { vfx: Vfx { sim: VfxSimFrame::NONE, ..v }, ..w }, alive)
            }
            Feature::Lights => (Drawn { lights: &[], ..w }, w.lights.len()),
            Feature::Fog => (Drawn { vfx: Vfx { fog: &[], ..v }, ..w }, v.fog.len()),
            // Debris is the scene's meshes, not the frame's VFX: left out by the caller.
            Feature::Debris => (w, debris),
        }
    }
}

fn features(args: &BenchArgs, game: &Game, files: &Files) -> Result<Value, String> {
    let (library, layers, named) = open(files, &args.effects)?;
    let mut runs = Vec::new();
    let (mut adapter, mut backend) = (String::new(), String::new());
    for &size in &args.size {
        for preset in &args.quality {
            let mut rig = Rig::new(args, game, files, &library, &layers, size, preset)?;
            adapter = rig.timer.renderer.adapter_name().to_string();
            backend = format!("{:?}", rig.timer.renderer.backend());
            let output = heavy(&library, &named, args.age, &rig, args.claims);
            let ribbons = output.ribbons();
            let mut sorted = Vec::new();
            let debris = rig.pieces.batches(&output.debris, &mut sorted);
            let split = Split::new(drawn(&output, &ribbons));
            let whole = Scene { drawn: split.whole, meshes: rig.set.meshes(debris.clone()), models: &[] };
            let empty = rig.set.empty();
            rig.timer.warm(&rig.set, &empty)?;
            let total = rig.timer.marginal(&rig.set, &empty, &whole)?;
            let mut list = Vec::new();
            for feature in Feature::ALL {
                let (without, gone) = split.without(feature, output.debris.len());
                let mut entry = serde_json::Map::new();
                entry.insert("feature".into(), json!(feature.name()));
                entry.insert("taken".into(), json!(gone));
                if gone == 0 {
                    entry.insert("ms".into(), json!(0.0));
                    entry.insert("note".into(), json!("the heavy scene hands none over"));
                    list.push(Value::Object(entry));
                    continue;
                }
                let meshes = if feature == Feature::Debris { rig.set.meshes(Vec::new()) } else { rig.set.meshes(debris.clone()) };
                let base = Scene { drawn: without, meshes, models: &[] };
                rig.timer.warm(&rig.set, &base)?;
                // Whole less without it.
                let m = rig.timer.marginal(&rig.set, &base, &whole)?;
                entry.extend(m.json());
                list.push(Value::Object(entry));
            }
            // What ranking the volumes' claims saves, and what marching only the first would: the
            // scene with every volume alike less the scene played each way.
            let alike = heavy(&library, &named, args.age, &rig, Claims::Alike);
            let alike_ribbons = alike.ribbons();
            let mut alike_sorted = Vec::new();
            let alike_debris = rig.pieces.batches(&alike.debris, &mut alike_sorted);
            let mut saved = serde_json::Map::new();
            for claims in [Claims::Ranked, Claims::First] {
                let played = heavy(&library, &named, args.age, &rig, claims);
                let played_ribbons = played.ribbons();
                let mut played_sorted = Vec::new();
                let played_debris = rig.pieces.batches(&played.debris, &mut played_sorted);
                let with = Scene { drawn: drawn(&alike, &alike_ribbons), meshes: rig.set.meshes(alike_debris.clone()), models: &[] };
                let without = Scene { drawn: drawn(&played, &played_ribbons), meshes: rig.set.meshes(played_debris), models: &[] };
                rig.timer.warm(&rig.set, &without)?;
                let mut entry = rig.timer.marginal(&rig.set, &without, &with)?.json();
                entry.insert("volumes".into(), json!(played.volumes.len()));
                entry.insert("alike_volumes".into(), json!(alike.volumes.len()));
                saved.insert(claims.name().into(), Value::Object(entry));
            }
            rig.check()?;
            let mut run = rig.run_json(size, preset);
            run.insert("scene".into(), json!(args.effects));
            run.insert("age".into(), json!(args.age));
            run.insert("claims".into(), json!(args.claims.name()));
            run.insert("effects".into(), Value::Object(total.json()));
            run.insert("features".into(), json!(list));
            run.insert("saved".into(), Value::Object(saved));
            runs.push(Value::Object(run));
        }
    }
    Ok(envelope("features", args, &adapter, &backend, runs))
}

// ---- --calibrate ------------------------------------------------------------------------------------

/// A least-squares line through points (x, y): `y = fixed + slope × x`.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub fixed: f64,
    pub slope: f64,
    /// The share of the points' variance the line explains (1 where they have none and it fits).
    pub r2: f64,
    /// Each point's y less the line's there.
    pub residuals: Vec<f64>,
}

/// The line through `points` (none with fewer than two different x).
pub fn fit(points: &[(f64, f64)]) -> Option<Fit> {
    let n = points.len() as f64;
    if points.len() < 2 {
        return None;
    }
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx <= f64::EPSILON * mx.abs().max(1.0) {
        return None;
    }
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let slope = sxy / sxx;
    let fixed = my - slope * mx;
    let residuals: Vec<f64> = points.iter().map(|p| p.1 - (fixed + slope * p.0)).collect();
    let ss_res: f64 = residuals.iter().map(|r| r * r).sum();
    let ss_tot: f64 = points.iter().map(|p| (p.1 - my).powi(2)).sum();
    let r2 = if ss_tot > 0.0 { 1.0 - ss_res / ss_tot } else if ss_res <= 1e-12 { 1.0 } else { 0.0 };
    Some(Fit { fixed, slope, r2, residuals })
}

/// A unit's sweep: per amount, the amount and its marginal (and, for the march, its pixel-steps).
struct Sweep {
    unit: &'static str,
    from: Option<String>,
    points: Vec<(f64, Marginal, Option<f64>)>,
    /// Whether its cost is per pixel (then also per megapixel).
    per_pixel: bool,
}

impl Sweep {
    fn json(&self, megapixels: f64) -> Value {
        let timed: Vec<(f64, f64, &Marginal, Option<f64>)> = self.points.iter().filter_map(|(x, m, s)| Some((*x, m.ms()?, m, *s))).collect();
        let line = fit(&timed.iter().map(|t| (t.0, t.1)).collect::<Vec<_>>());
        let r = |v: f64| round(v, 5);
        let mut map = serde_json::Map::new();
        map.insert("unit".into(), json!(self.unit));
        map.insert("from".into(), json!(self.from));
        map.insert("fixed_ms".into(), json!(line.as_ref().map(|f| r(f.fixed))));
        map.insert("ms_per_unit".into(), json!(line.as_ref().map(|f| r(f.slope))));
        map.insert(
            "ms_per_unit_per_megapixel".into(),
            json!(line.as_ref().filter(|_| self.per_pixel && megapixels > 0.0).map(|f| r(f.slope / megapixels))),
        );
        map.insert("r2".into(), json!(line.as_ref().map(|f| round(f.r2, 4))));
        map.insert("points".into(), json!(timed.iter().map(|t| [r(t.0), r(t.1)]).collect::<Vec<_>>()));
        let spread = |m: &Marginal| [m.deltas.iter().copied().reduce(f64::min).map(r), m.deltas.iter().copied().reduce(f64::max).map(r)];
        map.insert("spread".into(), json!(timed.iter().map(|t| spread(t.2)).collect::<Vec<_>>()));
        map.insert("residuals".into(), json!(line.as_ref().map(|f| f.residuals.iter().map(|v| r(*v)).collect::<Vec<_>>())));
        // The march again, per million pixel-steps.
        let steps: Vec<(f64, f64)> = timed.iter().filter_map(|t| Some((t.3? / 1e6, t.1))).collect();
        if !steps.is_empty() {
            let line = fit(&steps);
            map.insert(
                "pixel_steps".into(),
                json!({
                    "unit": "million pixel-steps (covered pixels of the half-resolution target × steps, held to the budget)",
                    "fixed_ms": line.as_ref().map(|f| r(f.fixed)),
                    "ms_per_unit": line.as_ref().map(|f| r(f.slope)),
                    "r2": line.as_ref().map(|f| round(f.r2, 4)),
                    "points": steps.iter().map(|p| [r(p.0), r(p.1)]).collect::<Vec<_>>(),
                    "residuals": line.as_ref().map(|f| f.residuals.iter().map(|v| r(*v)).collect::<Vec<_>>()),
                }),
            );
        }
        Value::Object(map)
    }
}

/// What the synthetic scenes are made of, taken from the library's own effects (the first of each
/// kind, effects in name order, at evenly spaced ages at `Max`): representative of what ships.
#[derive(Default)]
struct Templates {
    puff: Option<(String, VfxSprite)>,
    distortion: Option<(String, VfxSprite)>,
    mesh: Option<(String, VfxMaterial)>,
    ribbon: Option<(String, VfxMaterial)>,
    /// An effect simulated on the GPU, and the age of the most alive in it.
    sim: Option<(EffectId, f32)>,
}

impl Templates {
    fn of(library: &Library) -> Templates {
        let mut t = Templates::default();
        let draws = Draws { volumes: false, fog: false, simulated: false, decals: false, quality: Quality::Max };
        let mut out = draws.output(false);
        for (id, effect) in library.effects() {
            let span = integra_vfx::span(library, id);
            let name = || effect.name.clone();
            for k in 0..8 {
                out.clear();
                integra_vfx::play(library, &Instance::at(id, 1, span * (k as f32 + 0.5) / 8.0, [0.0; 3], [0.0, 0.0, 1.0]), Quality::Max, &mut out);
                for s in &out.sprites {
                    let distorts = s.book & VfxSprite::DISTORT != 0;
                    if t.puff.is_none() && !distorts && s.lit > 0.5 && s.book & VfxSprite::FLAT == 0 && s.alpha > 0.1 {
                        t.puff = Some((name(), *s));
                    }
                    if t.distortion.is_none() && distorts && s.book & VfxSprite::FLAT == 0 {
                        t.distortion = Some((name(), *s));
                    }
                }
                let plain = |m: u32| out.materials.get(m as usize).filter(|m| m.flags() & VfxMaterial::DISTORT == 0).copied();
                if t.mesh.is_none() && let Some(m) = out.meshes.iter().find_map(|m| plain(m.material)) {
                    t.mesh = Some((name(), m));
                }
                if t.ribbon.is_none() && let Some(m) = out.ribbons().iter().find_map(|r| plain(r.material)) {
                    t.ribbon = Some((name(), m));
                }
            }
            if t.sim.is_none() && effect.simulates() {
                let mut out = Draws { volumes: true, fog: true, simulated: true, decals: false, quality: Quality::Max }.output(false);
                let mut most = (0.0f32, 0.0f32);
                for k in 0..8 {
                    let age = span * (k as f32 + 0.5) / 8.0;
                    out.clear();
                    let instance = Instance { ground: Some(&stage::level), ..Instance::at(id, 1, age, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]) };
                    integra_vfx::play(library, &instance, Quality::Max, &mut out);
                    let alive = alive(out.vfx(&[]).sim);
                    if alive > most.0 {
                        most = (alive, age);
                    }
                }
                if most.0 > 0.0 {
                    t.sim = Some((id, most.1));
                }
            }
        }
        t
    }
}

/// How many particles a GPU simulation has alive, by its own estimate (as `integra_vfx::measure`
/// counts them).
fn alive(sim: VfxSimFrame<'_>) -> f32 {
    sim.looks.iter().map(|l| (l.count * l.keep).round()).sum()
}

/// The `i`th of `n` places spread over the stage in front of the bench camera, all in view: a
/// grid across it, a little deeper each row.
fn spot(i: usize, n: usize, aspect: f32) -> [f32; 3] {
    let cols = ((n as f32 * 2.0).sqrt().ceil() as usize).max(1);
    let rows = n.div_ceil(cols).max(1);
    let (c, r) = (i % cols, i / cols);
    let wide = 7.0 * aspect.min(1.8);
    let x = if cols > 1 { -wide + 2.0 * wide * c as f32 / (cols - 1) as f32 } else { 0.0 };
    let y = if rows > 1 { 0.8 + 4.4 * r as f32 / (rows - 1) as f32 } else { 2.5 };
    // A little jitter in depth, so none lies exactly over another.
    [x, y, -(((i * 7919) % 13) as f32) * 0.08]
}

/// `n` copies of `template` `size` metres across their half, spread over the stage, never thinned
/// by the fill budget.
fn copies(template: &VfxSprite, n: usize, size: f32, aspect: f32) -> Vec<VfxSprite> {
    (0..n).map(|i| VfxSprite { position: spot(i, n, aspect), size, seed: 0.0, ..*template }).collect()
}

/// An output holding `sprites`, `meshes` and their `materials`, and what `integra_vfx::measure`
/// counts of it from the bench camera.
fn measured(sprites: Vec<VfxSprite>, meshes: Vec<VfxMesh>, materials: Vec<VfxMaterial>, aspect: f32) -> (Cost, Output) {
    let mut out = Output::default();
    out.sprites = sprites;
    out.meshes = meshes;
    out.materials = materials;
    (integra_vfx::measure(&out, &CAMERA, aspect), out)
}

/// A disc `radius` across facing the bench camera at `at`.
fn disc(at: [f32; 3], radius: f32) -> VfxMesh {
    // The disc lies in its xz: its y turned to face +z.
    let transform = [[radius, 0.0, 0.0, 0.0], [0.0, 0.0, radius, 0.0], [0.0, -radius, 0.0, 0.0], [at[0], at[1], at[2], 1.0]];
    VfxMesh::new(VfxShape::Disc, transform, 0)
}

/// `count` ribbons of `points` points each, narrow, across the stage.
fn ribbon_points(count: usize, points: usize, aspect: f32) -> Vec<Vec<RibbonPoint>> {
    (0..count)
        .map(|i| {
            let at = spot(i, count, aspect);
            (0..points)
                .map(|k| {
                    let t = k as f32 / (points - 1).max(1) as f32;
                    RibbonPoint { position: [at[0] - 1.5 + 3.0 * t, at[1] + 0.3 * (t * 6.0).sin(), at[2]], width: 0.05, color: [1.0; 4], u: t * 3.0 }
                })
                .collect()
        })
        .collect()
}

/// The pixel-steps the renderer marches `volumes` with, seen by the bench camera: the share of
/// the half-resolution target their boxes cover times the setting's steps, held to its budget as
/// the renderer holds it (`integra_vfx::pixel_steps`, as the cost model counts them).
fn pixel_steps(volumes: &[VfxVolume], detail: VolumeDetail, drawn: (u32, u32), aspect: f32) -> f64 {
    let nearest = &volumes[volumes.len().saturating_sub(integra_render::MAX_VOLUMES)..];
    let covered: f32 = nearest.iter().map(|v| v.screens(&CAMERA, aspect)).sum();
    integra_vfx::pixel_steps(covered, detail, drawn) as f64
}

fn calibrate(args: &BenchArgs, game: &Game, files: &Files) -> Result<Value, String> {
    let (library, layers, _) = open(files, &[])?;
    let templates = Templates::of(&library);
    let mut runs = Vec::new();
    let (mut adapter, mut backend) = (String::new(), String::new());
    for &size in &args.size {
        for preset in &args.quality {
            let mut rig = Rig::new(args, game, files, &library, &layers, size, preset)?;
            adapter = rig.timer.renderer.adapter_name().to_string();
            backend = format!("{:?}", rig.timer.renderer.backend());
            let settings = rig.timer.renderer.settings();
            let drawn_size = rig.timer.renderer.render_size();
            let megapixels = drawn_size.0 as f64 * drawn_size.1 as f64 / 1e6;
            let aspect = rig.aspect;
            let empty = rig.set.empty();
            rig.timer.warm(&rig.set, &empty)?;
            let mut units = serde_json::Map::new();
            let skip = |why: &str| json!({ "skipped": why });

            // Fill: lit puffs, as many as make each amount of screens.
            match &templates.puff {
                None => _ = units.insert("fill".into(), skip("no lit flipbook sprite in the library")),
                Some((from, puff)) => {
                    let mut sweep = Sweep { unit: "screens of weighted soft-sprite quads (Cost::fill)", from: Some(from.clone()), points: Vec::new(), per_pixel: true };
                    let one = measured(copies(puff, 1, 1.5, aspect), Vec::new(), Vec::new(), aspect).0.fill.max(1e-4);
                    for target in [0.5f32, 1.0, 2.0, 4.0, 8.0] {
                        let n = (target / one).ceil() as usize;
                        let (cost, out) = measured(copies(puff, n, 1.5, aspect), Vec::new(), Vec::new(), aspect);
                        let scene = Scene { drawn: Drawn { vfx: Vfx { sprites: &out.sprites, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                        sweep.points.push((cost.fill as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                    }
                    units.insert("fill".into(), sweep.json(megapixels));
                }
            }

            // Surfaces: discs of a mesh material facing the camera.
            match &templates.mesh {
                None => _ = units.insert("surfaces".into(), skip("no mesh in the library")),
                Some((from, material)) => {
                    let material = VfxMaterial { look: [material.look[0], material.look[1], material.look[2], (material.flags() & !VfxMaterial::ONE_SIDED) as f32], ..*material };
                    let mut sweep = Sweep { unit: "screens of ribbons and meshes (Cost::surfaces)", from: Some(from.clone()), points: Vec::new(), per_pixel: true };
                    let discs = |n: usize| (0..n).map(|i| disc(spot(i, n, aspect), 1.5)).collect::<Vec<_>>();
                    let one = measured(Vec::new(), discs(1), vec![material], aspect).0.surfaces.max(1e-4);
                    for target in [0.25f32, 0.5, 1.0, 2.0, 4.0] {
                        let n = (target / one).ceil() as usize;
                        let (cost, out) = measured(Vec::new(), discs(n), vec![material], aspect);
                        let scene = Scene { drawn: Drawn { vfx: Vfx { meshes: &out.meshes, materials: &out.materials, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                        sweep.points.push((cost.surfaces as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                    }
                    units.insert("surfaces".into(), sweep.json(megapixels));

                    // The same discs lit by the scene (`lit` 1, a little relief): what a lit
                    // material adds over the glowing one above.
                    let lit = material.lit(1.0, 0.1);
                    let mut sweep = Sweep { unit: "screens of lit ribbons and meshes (Cost::surfaces, a `lit` material)", from: Some(from.clone()), points: Vec::new(), per_pixel: true };
                    for target in [0.25f32, 0.5, 1.0, 2.0, 4.0] {
                        let n = (target / one).ceil() as usize;
                        let (cost, out) = measured(Vec::new(), discs(n), vec![lit], aspect);
                        let scene = Scene { drawn: Drawn { vfx: Vfx { meshes: &out.meshes, materials: &out.materials, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                        sweep.points.push((cost.surfaces as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                    }
                    units.insert("surfaces_lit".into(), sweep.json(megapixels));
                }
            }

            // Decals: glowing scorch marks 3 m across on the stage's ground, where the renderer
            // draws decals (`High` tier).
            if rig.timer.renderer.tier() < Tier::High {
                units.insert("decals".into(), skip("the renderer draws no decals below the High tier"));
            } else {
                let mut sweep = Sweep { unit: "decals 3 m across on the ground (Cost::decals)", from: None, points: Vec::new(), per_pixel: false };
                for count in [1usize, 2, 4, 8, 16] {
                    let decals: Vec<Decal> = (0..count)
                        .map(|i| {
                            let at = spot(i, count, aspect);
                            Decal::on(DecalKind::Scorch, [at[0], 0.0, at[1] - 4.0], [0.0, 1.0, 0.0], 3.0, 3.0)
                                .with_glow([2.0, 0.6, 0.1])
                                .with_seed(i as u32)
                        })
                        .collect();
                    let scene = Scene { drawn: Drawn { vfx: Vfx { decals: &decals, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                    sweep.points.push((count as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                }
                units.insert("decals".into(), sweep.json(megapixels));
            }

            // Points: narrow ribbons of 32 points.
            match templates.ribbon.as_ref().or(templates.mesh.as_ref()) {
                None => _ = units.insert("points".into(), skip("no ribbon or mesh material in the library")),
                Some((from, material)) => {
                    let materials = [*material];
                    let mut sweep = Sweep { unit: "ribbon points (Cost::points), ribbons 5 cm wide", from: Some(from.clone()), points: Vec::new(), per_pixel: false };
                    for count in [8usize, 16, 32, 64, 128] {
                        let strips = ribbon_points(count, 32, aspect);
                        let ribbons: Vec<VfxRibbon> = strips.iter().map(|p| VfxRibbon { points: p, material: 0, normal: [0.0, 0.0, 0.0] }).collect();
                        let x = strips.iter().map(Vec::len).sum::<usize>() as f64;
                        let scene = Scene { drawn: Drawn { vfx: Vfx { ribbons: &ribbons, materials: &materials, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                        sweep.points.push((x, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                    }
                    units.insert("points".into(), sweep.json(megapixels));
                }
            }

            // March: the bursts.
            if !rig.draws.volumes {
                units.insert("march".into(), skip("the preset draws no volumes"));
            } else {
                let mut sweep = Sweep { unit: "screens of volume box covered (Cost::march)", from: None, points: Vec::new(), per_pixel: true };
                for count in [1usize, 2, 4, 8, 16] {
                    let volumes = bursts(count);
                    let x: f32 = volumes.iter().map(|v| v.screens(&CAMERA, aspect)).sum();
                    let steps = pixel_steps(&volumes, settings.vfx_volumes, drawn_size, aspect);
                    let scene = Scene { drawn: Drawn { vfx: Vfx { volumes: &volumes, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                    sweep.points.push((x as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, Some(steps)));
                }
                units.insert("march".into(), sweep.json(megapixels));
            }

            // Distortion: a distortion copied about, and one tiny one (distortion on at all).
            match (&templates.distortion, settings.distortion) {
                (_, false) => _ = units.insert("distortion".into(), skip("the preset draws no distortion")),
                (None, _) => _ = units.insert("distortion".into(), skip("no distorting sprite in the library")),
                (Some((from, template)), true) => {
                    let mut sweep = Sweep { unit: "screens of distorting sprites (Cost::distortion)", from: Some(from.clone()), points: Vec::new(), per_pixel: true };
                    let screens = |sprites: Vec<VfxSprite>| {
                        let (cost, out) = measured(sprites, Vec::new(), Vec::new(), aspect);
                        (cost.distortion, out)
                    };
                    let one = screens(copies(template, 1, 1.5, aspect)).0.max(1e-4);
                    let mut on = None;
                    for target in [0.0f32, 0.25, 0.5, 1.0, 2.0, 4.0] {
                        let sprites = if target == 0.0 { copies(template, 1, 0.05, aspect) } else { copies(template, (target / one).ceil() as usize, 1.5, aspect) };
                        let (x, out) = screens(sprites);
                        let scene = Scene { drawn: Drawn { vfx: Vfx { sprites: &out.sprites, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                        let m = rig.timer.marginal(&rig.set, &empty, &scene)?;
                        if target == 0.0 {
                            on = m.ms();
                        }
                        sweep.points.push((x as f64, m, None));
                    }
                    let mut value = sweep.json(megapixels);
                    value["on_ms"] = json!(on.map(|v| round(v, 5)));
                    units.insert("distortion".into(), value);
                }
            }

            // Simulated: instances of the library's simulated effect, its simulation alone.
            match templates.sim {
                _ if !rig.draws.simulated || rig.draws.quality < Quality::High => _ = units.insert("simulated".into(), skip("the preset does not simulate on the GPU")),
                None => _ = units.insert("simulated".into(), skip("no effect of the library simulates on the GPU")),
                Some((id, age)) => {
                    let mut sweep = Sweep { unit: "particles simulated on the GPU (as measure counts them)", from: Some(library.effect(id).name.clone()), points: Vec::new(), per_pixel: false };
                    for count in [1usize, 2, 4, 8] {
                        let mut out = rig.draws.output(true);
                        for i in 0..count {
                            let at = spot(i, count, aspect);
                            let instance = Instance { ground: Some(&stage::level), ..Instance::at(id, i as u64 + 1, age, [at[0], 0.5, at[2]], [0.0, 0.0, 1.0]) };
                            integra_vfx::play(&library, &instance, rig.draws.quality, &mut out);
                        }
                        let sim = out.vfx(&[]).sim;
                        let scene = Scene { drawn: Drawn { vfx: Vfx { sim, ..Vfx::NONE }, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                        sweep.points.push((alive(sim) as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                    }
                    units.insert("simulated".into(), sweep.json(megapixels));
                }
            }

            // Lights: point lights over the stage.
            {
                let mut sweep = Sweep { unit: "effect lights (Cost::lights), 6 m reach", from: None, points: Vec::new(), per_pixel: false };
                for count in [1usize, 2, 4, 8, 16, 32] {
                    let lights: Vec<PointLight> = (0..count)
                        .map(|i| {
                            let at = spot(i, count, aspect);
                            PointLight { position: [at[0], 1.2, at[2] + 1.0], radius: 6.0, color: [1.0, 0.55, 0.25], intensity: 4.0 }
                        })
                        .collect();
                    let scene = Scene { drawn: Drawn { lights: &lights, ..Drawn::NOTHING }, meshes: rig.set.meshes(Vec::new()), models: &[] };
                    sweep.points.push((count as f64, rig.timer.marginal(&rig.set, &empty, &scene)?, None));
                }
                units.insert("lights".into(), sweep.json(megapixels));
            }

            rig.check()?;
            let mut run = rig.run_json(size, preset);
            run.insert("volume_steps".into(), json!(settings.vfx_volumes.steps().0));
            run.insert("volume_budget".into(), json!(settings.vfx_volumes.budget()));
            run.insert("units".into(), Value::Object(units));
            runs.push(Value::Object(run));
        }
    }
    Ok(envelope("calibrate", args, &adapter, &backend, runs))
}

// ---- --fit ------------------------------------------------------------------------------------------

/// The marginal under which an effect is noise on `gpu`: its error is reported, not summed. About
/// twice the timings' spread: ±0.15 ms on the RTX; on the Intel UHD up to ±0.5 (its median absolute
/// deviations reach 0.2 to 0.7 ms between batches), and most effects there cost about a
/// millisecond, near what a frame pays once any soft sprite is drawn.
pub fn noise(gpu: Gpu) -> f64 {
    match gpu {
        Gpu::Rtx3080Laptop => 0.3,
        Gpu::IntelUhd => 1.0,
    }
}

/// Every effect of an `--each` report played again as it was measured (at its densest age, its
/// scale, from the bench camera, as its run's preset draws it) and its cost estimated by the model
/// of `gpu` (named, or the report's adapter's) at that run's picture, beside its measured marginal:
/// per run every effect's estimate, measured and error, and the mean and worst error of those over
/// the GPU's [`noise`].
fn fit_model(report: &Value, gpu: Option<&str>, game: &Game, files: &Files) -> Result<Value, String> {
    let (library, _, _) = files.chosen(&[])?;
    let named = gpu.or(report["adapter"].as_str()).unwrap_or_default();
    let gpu = Gpu::named(named).ok_or_else(|| {
        let known = Gpu::ALL.map(Gpu::name).join(", ");
        format!("no model of the GPU `{named}`: name one of {known} with --gpu")
    })?;
    let heavy_ms = noise(gpu);
    let mut runs = Vec::new();
    for run in report["runs"].as_array().into_iter().flatten() {
        let quality = Quality::named(run["quality"].as_str().unwrap_or_default())?;
        let drawn = parse_size(run["drawn"].as_str().unwrap_or_default())?;
        let size = parse_size(run["size"].as_str().unwrap_or_default())?;
        let aspect = size.0 as f32 / size.1 as f32;
        let Some(model) = GpuModel::on(gpu, quality) else {
            runs.push(json!({
                "size": run["size"], "drawn": run["drawn"], "preset": run["preset"],
                "unmodelled": format!("{} is not measured at {}", gpu.name(), quality.name()),
            }));
            continue;
        };
        let model = model.at(drawn);
        let draws = Draws {
            volumes: run["volumes"] == true,
            fog: run["fog"] == true,
            simulated: run["simulated"] == true,
            decals: run["decals"] == true,
            quality,
        };
        let mut curves = BTreeMap::new();
        let mut effects = Vec::new();
        let (mut heavy, mut charged) = (Vec::new(), Vec::new());
        for e in run["effects"].as_array().into_iter().flatten() {
            let name = e["effect"].as_str().unwrap_or_default();
            let Some(id) = library.id(name) else { continue };
            let Some(measured) = e["ms"].as_f64() else { continue };
            let plan = standing(&library, id, game)?;
            let body = plan.as_ref().and_then(|p| p.stage.body.as_ref()).map(|b| b as &dyn Body);
            let staged = Staged::new(&library, id, e["factor"].as_f64().unwrap_or(1.0) as f32, body.is_some());
            let age = e["age"].as_f64().unwrap_or(0.0) as f32;
            let cost = cost_at(&library, id, &staged, body, &draws, aspect, age);
            let ms = model.ms(&cost);
            let estimated = ms.total() as f64;
            // What the client's significance budget charges it whole (at a keep of one), as near and
            // as big as it is from the bench camera: its cost curve at its age, looking ahead, at the
            // run's picture.
            let curve = curves.entry(id).or_insert_with(|| integra_vfx::bake(&library, id, quality, draws.kinds()));
            let tan_half = (CAMERA.fov_y * 0.5).tan();
            let distance = integra_math::vec::distance(CAMERA.eye, staged.origin);
            let price = curve.at(age, integra_vfx::grown(staged.scale, distance, tan_half), &model);
            let priced = model.ms(&price.all());
            let runtime = priced.total() as f64;
            let over = |estimate: f64| (measured > heavy_ms).then(|| (estimate - measured) / measured * 100.0);
            let (error, runtime_error) = (over(estimated), over(runtime));
            if let (Some(error), Some(runtime_error)) = (error, runtime_error) {
                heavy.push((name.to_string(), error));
                charged.push((name.to_string(), runtime_error));
            }
            effects.push(json!({
                "effect": name, "scale": e["scale"], "age": round(age as f64, 3), "measured_ms": round(measured, 3),
                "estimated_ms": round(estimated, 3), "error_percent": error.map(|e| round(e, 1)),
                "runtime_ms": round(runtime, 3), "runtime_error_percent": runtime_error.map(|e| round(e, 1)),
                "parts": ms, "march": model.march(&cost), "runtime_parts": priced, "cost": cost, "passes": e["passes"],
            }));
        }
        let mean = heavy.iter().map(|(_, e)| e.abs()).sum::<f64>() / heavy.len().max(1) as f64;
        let worst = heavy.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        runs.push(json!({
            "size": run["size"], "drawn": run["drawn"], "preset": run["preset"], "model": model,
            "heavy": heavy.len(), "mean_error_percent": round(mean, 1),
            "worst": worst.map(|(n, e)| json!({ "effect": n, "error_percent": round(*e, 1) })),
            "errors": distribution(&heavy),
            "runtime_errors": distribution(&charged),
            "effects": effects,
        }));
    }
    Ok(json!({ "mode": "fit", "adapter": report["adapter"], "gpu": gpu.name(), "heavy_ms": heavy_ms, "runs": runs }))
}

/// How signed percentage errors (an estimate over a measurement) are spread: how many, the mean
/// of their sizes, the median and the 10th, 25th, 75th and 90th percentiles of the signed errors,
/// the share within 10, 25 and 50 % either way, and the worst.
fn distribution(errors: &[(String, f64)]) -> Value {
    let mut signed: Vec<f64> = errors.iter().map(|(_, e)| *e).collect();
    signed.sort_by(f64::total_cmp);
    let at = |q: f64| {
        (!signed.is_empty()).then(|| {
            let x = q * (signed.len() - 1) as f64;
            let (lo, hi) = (x.floor() as usize, x.ceil() as usize);
            round(signed[lo] + (signed[hi] - signed[lo]) * (x - lo as f64), 1)
        })
    };
    let within = |p: f64| round(signed.iter().filter(|e| e.abs() <= p).count() as f64 / signed.len().max(1) as f64, 3);
    let worst = errors.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
    json!({
        "n": signed.len(),
        "mean_abs_percent": round(signed.iter().map(|e| e.abs()).sum::<f64>() / signed.len().max(1) as f64, 1),
        "p10": at(0.1), "p25": at(0.25), "median": at(0.5), "p75": at(0.75), "p90": at(0.9),
        "within_10": within(10.0), "within_25": within(25.0), "within_50": within(50.0),
        "worst": worst.map(|(n, e)| json!({ "effect": n, "error_percent": round(*e, 1) })),
    })
}

/// What `id` staged as `staged` costs at the one of the densest search's ages nearest `age` (played
/// over them in turn, as `densest` does, so a simulation steps on as it did when it was measured).
fn cost_at(library: &Library, id: EffectId, staged: &Staged, body: Option<&dyn Body>, draws: &Draws, aspect: f32, age: f32) -> Cost {
    let span = staged.span(library, id);
    let mut out = draws.output(false);
    let mut best = (f32::INFINITY, Cost::default());
    for k in 0..AGES {
        let at = span * (k as f32 + 0.5) / AGES as f32;
        if at > age + span / AGES as f32 {
            break;
        }
        out.clear();
        integra_vfx::play(library, &staged.instance(id, at, body), draws.quality, &mut out);
        if (at - age).abs() < best.0 {
            best = ((at - age).abs(), integra_vfx::measure(&out, &CAMERA, aspect));
        }
    }
    best.1
}

// ---- --baseline -------------------------------------------------------------------------------------

fn read_report(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn compare_files(baseline: &Path, report: &Path, args: &BenchArgs) -> Result<Value, String> {
    let mut compared = compare(&read_report(baseline)?, &read_report(report)?, args.regress_percent, args.regress_ms);
    compared["file"] = json!(baseline.display().to_string());
    compared["report"] = json!(report.display().to_string());
    Ok(compared)
}

/// Every effect's marginal milliseconds in a `--each` report, by (size, preset, effect, scale).
fn marginals(report: &Value) -> BTreeMap<(String, String, String, String), f64> {
    let mut found = BTreeMap::new();
    for run in report["runs"].as_array().into_iter().flatten() {
        let (size, preset) = (run["size"].as_str().unwrap_or_default(), run["preset"].as_str().unwrap_or_default());
        for e in run["effects"].as_array().into_iter().flatten() {
            let (Some(effect), Some(ms)) = (e["effect"].as_str(), e["ms"].as_f64()) else { continue };
            let scale = e["scale"].as_str().unwrap_or("authored");
            found.insert((size.to_string(), preset.to_string(), effect.to_string(), scale.to_string()), ms);
        }
    }
    found
}

/// `now` (a `--each` report) against `was`: an effect regressed when its marginal grew by more
/// than `percent` of what it was **and** by more than `ms` (one that cost nothing or less before
/// by the milliseconds alone), and improved the other way round. `ok` unless one regressed.
pub fn compare(was: &Value, now: &Value, percent: f64, ms: f64) -> Value {
    let (before, after) = (marginals(was), marginals(now));
    let mut regressions = Vec::new();
    let mut improvements = Vec::new();
    let mut compared = 0;
    let past = |from: f64, to: f64| to - from > ms && (from <= 0.0 || (to - from) / from * 100.0 > percent);
    for (key, &to) in &after {
        let Some(&from) = before.get(key) else { continue };
        compared += 1;
        let line = json!({
            "size": key.0, "preset": key.1, "effect": key.2, "scale": key.3,
            "was_ms": round(from, 4), "now_ms": round(to, 4), "delta_ms": round(to - from, 4),
            "percent": (from > 0.0).then(|| round((to - from) / from * 100.0, 1)),
        });
        if past(from, to) {
            regressions.push(line);
        } else if past(to, from) {
            improvements.push(line);
        }
    }
    let name = |k: &(String, String, String, String)| format!("{} {} {} {}", k.2, k.3, k.0, k.1);
    let mut notes = Vec::new();
    for field in ["adapter", "backend", "frames", "repeats"] {
        if was[field] != now[field] {
            notes.push(format!("{field} differs: {} then, {} now", was[field], now[field]));
        }
    }
    json!({
        "ok": regressions.is_empty(),
        "threshold": { "percent": percent, "ms": ms },
        "compared": compared,
        "regressions": regressions,
        "improvements": improvements,
        "gone": before.keys().filter(|k| !after.contains_key(*k)).map(name).collect::<Vec<_>>(),
        "new": after.keys().filter(|k| !before.contains_key(*k)).map(name).collect::<Vec<_>>(),
        "notes": notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_through_points_on_it_fits_exactly() {
        let f = fit(&[(0.0, 1.0), (1.0, 3.0), (2.0, 5.0), (4.0, 9.0)]).unwrap();
        assert!((f.fixed - 1.0).abs() < 1e-9 && (f.slope - 2.0).abs() < 1e-9, "{f:?}");
        assert!((f.r2 - 1.0).abs() < 1e-9);
        assert!(f.residuals.iter().all(|r| r.abs() < 1e-9));
    }

    #[test]
    fn a_noisy_line_is_fitted_by_least_squares() {
        // y = 2x with ±1 about it: the line through the middle, r² short of one.
        let f = fit(&[(0.0, 1.0), (1.0, 1.0), (2.0, 5.0), (3.0, 5.0)]).unwrap();
        assert!((f.slope - 1.6).abs() < 1e-9 && (f.fixed - 0.6).abs() < 1e-9, "{f:?}");
        assert!(f.r2 > 0.7 && f.r2 < 1.0, "{f:?}");
        assert!((f.residuals.iter().sum::<f64>()).abs() < 1e-9);
    }

    #[test]
    fn no_line_without_two_different_amounts() {
        assert_eq!(fit(&[(1.0, 2.0)]), None);
        assert_eq!(fit(&[(1.0, 2.0), (1.0, 3.0)]), None);
    }

    #[test]
    fn the_densest_age_is_the_first_heaviest() {
        assert_eq!(densest_of(&[0.1, 0.5, 0.3, 0.5]), Some(1));
        assert_eq!(densest_of(&[]), None);
        let fill = Cost { fill: 1.0, ..Cost::default() };
        let march = Cost { march: 0.3, ..Cost::default() };
        // A third of a screen marched outweighs a screen of fill.
        assert_eq!(densest_of(&[weight(&fill), weight(&march)]), Some(1));
    }

    #[test]
    fn a_pass_first_drawn_in_a_later_pair_counts_once_a_pair() {
        let batch = |total: f64, passes: &[(&'static str, f64)]| Batch {
            total: vec![total],
            passes: passes.iter().map(|&(pass, ms)| (pass, vec![ms])).collect(),
        };
        let mut m = Marginal::default();
        m.pair(&batch(1.0, &[("main", 1.0)]), &batch(2.0, &[("main", 2.0)]));
        m.pair(&batch(1.0, &[("main", 1.0), ("bloom", 0.2)]), &batch(3.0, &[("main", 2.5), ("bloom", 0.5)]));
        assert_eq!(m.passes["main"], [1.0, 1.5]);
        assert_eq!(m.passes["bloom"], [0.3]);
        assert_eq!((m.ms(), m.timed), (Some(1.5), [2, 2]));
    }

    #[test]
    fn medians_and_their_spread() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(&[]), None);
        assert_eq!(mad(&[1.0, 2.0, 3.0, 100.0]), Some(1.0));
    }

    fn report(ms: &[(&str, f64)]) -> Value {
        let effects: Vec<Value> = ms.iter().map(|(e, ms)| json!({ "effect": e, "scale": "authored", "ms": ms })).collect();
        json!({ "mode": "each", "adapter": "a", "runs": [{ "size": "1920x1080", "preset": "high", "effects": effects }] })
    }

    #[test]
    fn a_report_compared_with_itself_passes() {
        let r = report(&[("a", 0.4), ("b", 1.2)]);
        let c = compare(&r, &r, 15.0, 0.05);
        assert_eq!(c["ok"], true);
        assert_eq!(c["compared"], 2);
        assert!(c["regressions"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_regression_must_pass_both_thresholds() {
        let was = report(&[("small", 0.1), ("big", 2.0), ("worse", 1.0), ("better", 1.0), ("free", 0.0)]);
        // small: +50 % but +0.05 ms only; big: +0.2 ms but +10 % only; worse: +30 %, +0.3 ms;
        // free: from nothing, +0.06 ms.
        let now = report(&[("small", 0.15), ("big", 2.2), ("worse", 1.3), ("better", 0.5), ("free", 0.06), ("added", 1.0)]);
        let c = compare(&was, &now, 15.0, 0.05);
        assert_eq!(c["ok"], false);
        let names = |k: &str| c[k].as_array().unwrap().iter().map(|r| r["effect"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names("regressions"), ["free", "worse"]);
        assert_eq!(names("improvements"), ["better"]);
        assert_eq!(c["new"].as_array().unwrap().len(), 1);
    }
}
