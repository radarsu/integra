//! The frame arena's integra page: the arena's scene (`integra-frame-scene`) drawn by
//! `integra-render` on a `<canvas>` in a browser (WebGPU), one call a frame, timed by the page's
//! harness (`www/harness.js`) against three.js's `WebGPURenderer` on the same scene
//! (`www/three-arena.js`). `run.mjs` builds it, carries it to the bench computer and measures it there.
//!
//! How it draws, in the renderer's own idiom:
//!
//! - the two meshes (`cube`, `sphere`: exactly the scene's vertices) are uploaded once
//!   ([`Renderer::upload_mesh`], [`Shading::Plain`], white vertices), each object's palette colour
//!   and gloss on its [`MeshInstance`];
//! - objects that stand (`static`, `orbit`) are two retained placement sets
//!   ([`Renderer::upload_mesh_instances`]), named every frame as [`MeshBatch::Retained`]: nothing is
//!   handed over or uploaded again while they stand, and the renderer culls them as it does a
//!   level's props (merged or clustered and culled on the GPU, as it decides);
//! - objects that move (`dynamic`, `churn`) are, by [`Path`], either two per-frame instance lists
//!   ([`MeshBatch::Transient`]: culled on the CPU against every view and packed for the frame) or
//!   the two retained sets rewritten every frame ([`Renderer::write_mesh_instances`]);
//! - `churn` keeps the live objects as a game's world would (an array, swap-removed and appended):
//!   every frame its churned objects are removed and made again, so the order of what is drawn
//!   changes; with the retained path the sets are then replaced ([`Renderer::set_mesh_instances`]).
//!
//! The settings switch off everything three.js does not do in the run's config ([`settings`]).

#![cfg(target_arch = "wasm32")]

use integra_frame_scene::{self as arena, Kind, Motion, Scene};
use integra_render::{
    Blades, Camera, Clearing, CloudDetail, Clouds, DirectionalLight, EdgePulse, EffectDetail, Effects, Engulf, Exposure,
    Fog, Frame, Grade, Guides, Handover, ImpactPulse, Lens, Lighting, MeshBatch, MeshId, MeshInstance, MeshInstancesId,
    MeshVertex, Reflections, Renderer, Settings, Shading, Sky, Slow, Speed, Tags, Vfx, VfxResolution, VolumeDetail,
    Volumetrics, Weather, WaterOptics,
};
use wasm_bindgen::prelude::*;

/// Gloss for the arena's roughness of 0.8 (static meshes: roughness = 1 − 0.75 · gloss).
const GLOSS: f32 = (1.0 - 0.8) / 0.75;

/// How the objects that move reach the renderer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    /// Instance lists handed over each frame (`MeshBatch::Transient`).
    Transient,
    /// The retained sets written again each frame.
    Retained,
}

/// The settings for config `config` (`lit` or `shadows`): everything three.js does not do in it
/// switched off. What stays on that three.js has no counterpart for is said in the README of the
/// results (`run.mjs`'s report): the HDR scene, the sky's prefiltered reflections,
/// specular anti-aliasing, the composite's AgX grade.
fn settings(config: &str, side: f32, occlusion_culling: bool, gpu_timing: bool) -> Result<Settings, JsValue> {
    let shadows = match config {
        "lit" => false,
        "shadows" => true,
        _ => return Err(JsValue::from_str(&format!("config is lit or shadows, not {config}"))),
    };
    Ok(Settings {
        msaa: true,
        shadows,
        // The renderer's own sun shadow as it ships (2048² cascades, four of them, static casters
        // cached), reaching over everything in view, as three.js's one map is made to cover it.
        shadow_resolution: 2048,
        cascades: 4,
        shadow_distance: reach(side),
        contact_shadows: false,
        ambient_occlusion: false,
        occlusion_culling,
        probes: false,
        bloom: false,
        volumetrics: Volumetrics::Off,
        render_scale: 1.0,
        sharpen: 0.0,
        auto_exposure: false,
        lights: 0,
        hero_shadows: 0,
        reflections: Reflections::Off,
        clouds: CloudDetail::Off,
        weather: 0.0,
        strands: 0.0,
        particles: 0,
        effects: EffectDetail::Low,
        vfx_resolution: VfxResolution::Full,
        distortion: false,
        vfx_volumes: VolumeDetail::Off,
        gpu_timing,
        flat: false,
        tags: false,
        layers: false,
        ..Settings::default()
    })
}

/// The farthest anything in view is from the eye, metres: from the camera's circle (radius
/// 0.55 · side, height 0.3 · side) to the field's far corner.
fn reach(side: f32) -> f32 {
    let across = 0.55 * side + std::f32::consts::FRAC_1_SQRT_2 * side;
    (across * across + 0.09 * side * side).sqrt()
}

/// The light: the sun along the arena's `SUN_DIRECTION` at `sun` (irradiance facing it, white),
/// and a sky of the arena's `BACKGROUND` everywhere (backdrop and ambient light: a white surface
/// reflects it), neither haze nor clouds nor fog, a neutral grade at `exposure` stops.
fn lighting(sun: f32, exposure: f32) -> Lighting {
    let toward = arena::SUN_DIRECTION.map(|c| -c);
    Lighting {
        sun: DirectionalLight { direction: toward, color: [1.0; 3], intensity: sun },
        lights: [None; 3],
        sky: Sky {
            zenith: arena::BACKGROUND,
            horizon: arena::BACKGROUND,
            ground: arena::BACKGROUND,
            haze: 0.0,
            sun_disc: false,
            clouds: Clouds::NONE,
            air: None,
        },
        fog: Fog::NONE,
        shadow_distance: f32::INFINITY,
        rim: 0.0,
        ambient_occlusion: 0.0,
        occlusion_radius: 0.5,
        eye_light: 0.0,
        lamps: 0.0,
        grade: Grade {
            exposure,
            temperature: 0.0,
            tint: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            bloom: 0.0,
            vignette: 0.0,
            night: 0.0,
        },
        water: WaterOptics::CLEAR,
    }
}

/// The page's clock, ms.
fn now() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
}

fn upload(renderer: &mut Renderer, mesh: arena::Mesh) -> MeshId {
    let vertices: Vec<MeshVertex> =
        mesh.positions.iter().zip(&mesh.normals).map(|(&p, &n)| MeshVertex::new(p, n, [1.0; 3])).collect();
    renderer.upload_mesh(&vertices, &mesh.indices, Shading::Plain)
}

/// The arena on a canvas: the renderer, the scene and what it keeps between frames.
#[wasm_bindgen]
pub struct Arena {
    renderer: Renderer,
    scene: Scene,
    motion: Motion,
    path: Path,
    lighting: Lighting,
    meshes: [MeshId; 2],
    /// The retained sets, one a kind (where objects stand, or the path is `Retained`).
    sets: Option<[MeshInstancesId; 2]>,
    /// The live objects, in the order they were made (`churn` removes and makes them again).
    live: Vec<u32>,
    /// Where each object is in `live`.
    slot: Vec<u32>,
    /// This frame's instances, a list a kind (reused).
    lists: [Vec<MeshInstance>; 2],
    /// Per pass of the frames timed on the GPU: its name, ms summed and frames.
    passes: Vec<(&'static str, f64, u32)>,
    /// The renderer's frame whose GPU times were handed over last.
    timed: u64,
    first_done: std::sync::Arc<std::sync::OnceLock<f64>>,
    /// The last frame's own work before the renderer is called (churn and placing every object), ms.
    update_ms: f64,
}

/// Open the GPU on `canvas` (drawn at `width × height`) and set the arena up on it: `count`
/// objects playing `motion` (`static`, `orbit`, `dynamic`, `churn`) in `config` (`lit`,
/// `shadows`); `path` (`transient`, `retained`) is how moving objects are handed over;
/// `occlusion_culling` the renderer's switch of that name; `gpu_timing` whether the GPU times its
/// passes; `sun` and `exposure` the look (`www/look.json`).
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub async fn create(
    canvas: web_sys::HtmlCanvasElement,
    width: u32,
    height: u32,
    count: u32,
    motion: String,
    config: String,
    path: String,
    occlusion_culling: bool,
    gpu_timing: bool,
    sun: f32,
    exposure: f32,
) -> Result<Arena, JsValue> {
    console_error_panic_hook::set_once();
    let motion = Motion::parse(&motion).ok_or_else(|| JsValue::from_str(&format!("no motion {motion}")))?;
    let path = match path.as_str() {
        "transient" => Path::Transient,
        "retained" => Path::Retained,
        _ => return Err(JsValue::from_str(&format!("path is transient or retained, not {path}"))),
    };
    let scene = Scene::generate(count as usize);
    let settings = settings(&config, scene.side, occlusion_culling, gpu_timing)?;
    let gpu = integra_render::Gpu::surface(integra_render::wgpu::SurfaceTarget::Canvas(canvas), width, height)
        .await
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let mut renderer = Renderer::new(gpu, settings).await;
    let meshes = [upload(&mut renderer, arena::cube()), upload(&mut renderer, arena::sphere())];
    let n = scene.objects.len();
    let mut arena = Arena {
        renderer,
        motion,
        path,
        lighting: lighting(sun, exposure),
        meshes,
        sets: None,
        live: (0..n as u32).collect(),
        slot: (0..n as u32).collect(),
        lists: [Vec::with_capacity(n), Vec::with_capacity(n)],
        passes: Vec::new(),
        timed: 0,
        first_done: Default::default(),
        update_ms: 0.0,
        scene,
    };
    if !motion.objects_move() || path == Path::Retained {
        arena.place(0.0);
        let sets = [0, 1].map(|k| arena.renderer.upload_mesh_instances(meshes[k], &arena.lists[k]));
        arena.sets = Some(sets);
    }
    Ok(arena)
}

#[wasm_bindgen]
impl Arena {
    /// Optional loading phase to exercise the renderer's selective warm-up.
    pub async fn prewarm(&mut self) {
        self.renderer.prewarm_mesh_shadings(&[Shading::Plain]).await;
    }

    /// Draw the frame at `t` seconds, frame `frame` of the run (what `churn` removes and makes
    /// again): the objects moved and handed over, the frame rendered and presented. Answers the
    /// renderer's number for the frame (its frames drawn so far).
    pub fn frame(&mut self, t: f32, frame: u32) -> Result<f64, JsValue> {
        if self.motion.objects_move() {
            let begun = now();
            self.churn(frame);
            self.place(t);
            self.update_ms = now() - begun;
            if let Some(sets) = self.sets {
                for k in 0..2 {
                    if self.motion == Motion::Churn {
                        self.renderer.set_mesh_instances(sets[k], &self.lists[k]);
                    } else {
                        self.renderer.write_mesh_instances(sets[k], 0, &self.lists[k]);
                    }
                }
            }
        }
        let view = arena::camera(&self.scene, self.motion, t);
        let camera = Camera { eye: view.eye, target: view.target, fov_y: view.fov_y, near: view.near, far: view.far, up: Camera::UP };
        let batches = match self.sets {
            Some(sets) => sets.map(MeshBatch::Retained),
            None => [0, 1].map(|k| MeshBatch::Transient { mesh: self.meshes[k], instances: &self.lists[k] }),
        };
        let frame = Frame {
            camera,
            meshes: &batches,
            blades: Blades::NONE,
            boxes: &[],
            box_sets: &[],
            spheres: &[],
            models: &[],
            particles: &[],
            guides: Guides::NONE,
            effects: Effects::NONE,
            vfx: Vfx::NONE,
            lighting: self.lighting,
            outlines: false,
            ui: None,
            // Nothing in the arena animates with the renderer's clock (waves, plants, clouds).
            time: 0.0,
            wind: [0.0; 2],
            speed: Speed::NONE,
            engulf: Engulf::NONE,
            slow: Slow::NONE,
            impacts: [ImpactPulse::NONE; 2],
            edge: EdgePulse::NONE,
            weather: Weather::NONE,
            lens: Lens { exposure: Exposure::OFF, focus: None },
            handover: Handover::NONE,
            clearing: Clearing::NONE,
            tags: Tags::NONE,
        };
        let initial = self.renderer.submitted_frames() == 0;
        self.renderer.render(&frame).map_err(|e| JsValue::from_str(&e.to_string()))?;
        if initial && self.renderer.submitted_frames() == 1 {
            let time = self.first_done.clone();
            self.renderer.on_submitted_work_done(move || {
                let _ = time.set(now());
            });
        }
        Ok(self.renderer.submitted_frames() as f64)
    }

    /// Time on the page clock when the first submission's completion callback ran.
    pub fn first_done_ms(&self) -> Option<f64> {
        self.first_done.get().copied()
    }

    /// The GPU times of a frame not handed over before, if one has come back:
    /// `[renderer frame, sum of its passes ms, first pass's start to last pass's end ms]`; empty
    /// when none has. Each pass's time is summed for [`Arena::gpu_passes`].
    pub fn gpu(&mut self) -> Vec<f64> {
        let Some(timings) = self.renderer.gpu_timings() else { return Vec::new() };
        if timings.frame <= self.timed {
            return Vec::new();
        }
        let (frame, span) = (timings.frame, timings.total_ms as f64);
        let mut sum = 0.0;
        for pass in &timings.passes {
            sum += pass.ms as f64;
            match self.passes.iter_mut().find(|(name, ..)| *name == pass.pass) {
                Some(entry) => {
                    entry.1 += pass.ms as f64;
                    entry.2 += 1;
                }
                None => self.passes.push((pass.pass, pass.ms as f64, 1)),
            }
        }
        self.timed = frame;
        vec![frame as f64, sum, span]
    }

    /// The last frame's own work before the renderer was called, ms: the churn and every object's
    /// pose and instance (the motion's math, what three.js's page does in its update).
    pub fn update_ms(&self) -> f64 {
        self.update_ms
    }

    /// Every pass timed so far: its mean ms over the frames it was timed in, as JSON.
    pub fn gpu_passes(&self) -> String {
        let passes: Vec<String> =
            self.passes.iter().map(|(name, ms, n)| format!("\"{name}\":{:.4}", ms / *n as f64)).collect();
        format!("{{{}}}", passes.join(","))
    }

    /// What the renderer compiled as it started, as JSON: each pipeline's label and module, when it
    /// was asked for (ms on the page's clock) and how long the browser took to answer.
    pub fn compiles(&mut self) -> String {
        let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let compiles: Vec<String> = self
            .renderer
            .take_compiles()
            .iter()
            .map(|c| {
                let ms = |v: f64| if v.is_finite() { format!("{v:.1}") } else { "null".into() };
                format!("{{\"label\":\"{}\",\"module\":\"{}\",\"asked_ms\":{},\"ms\":{}}}", quote(&c.label), quote(&c.module), ms(c.asked_ms), ms(c.ms))
            })
            .collect();
        format!("[{}]", compiles.join(","))
    }

    /// What the last frame drew, pass by pass, as JSON: draw calls, triangles and instances.
    pub fn stats(&self) -> String {
        let stats = self.renderer.frame_stats();
        let passes: Vec<String> = stats
            .passes
            .iter()
            .map(|p| format!("{{\"pass\":\"{}\",\"draws\":{},\"triangles\":{},\"instances\":{}}}", p.pass, p.draws, p.triangles, p.instances))
            .collect();
        format!(
            "{{\"draws\":{},\"triangles\":{},\"instances\":{},\"size\":[{},{}],\"uploaded\":{},\"passes\":[{}]}}",
            stats.draws(),
            stats.triangles(),
            stats.instances(),
            stats.size.0,
            stats.size.1,
            stats.uploaded,
            passes.join(",")
        )
    }

    /// What it draws with, as JSON: the adapter, the tier, the settings and their footprint.
    pub fn info(&self) -> String {
        let footprint = self.renderer.footprint();
        let quote = |s: String| s.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            "{{\"adapter\":\"{}\",\"tier\":\"{:?}\",\"path\":\"{:?}\",\"settings\":\"{}\",\"footprint\":{{\"pipelines\":{},\"shader_modules\":{},\"shader_bytes\":{},\"targets\":{},\"target_bytes\":{}}},\"triangles_all\":{}}}",
            quote(self.renderer.adapter_name().to_string()),
            self.renderer.tier(),
            if self.sets.is_some() && !self.motion.objects_move() { Path::Retained } else { self.path },
            quote(format!("{:?}", self.renderer.settings())),
            footprint.pipelines,
            footprint.shader_modules,
            footprint.shader_bytes,
            footprint.targets,
            footprint.target_bytes,
            self.scene.triangles()
        )
    }
}

impl Arena {
    /// Frame `frame`'s churned objects removed (swapped out of the live array) and made again
    /// (appended): nothing for other motions.
    fn churn(&mut self, frame: u32) {
        let [start, len] = arena::churned(self.scene.objects.len(), self.motion, frame as u64);
        let n = self.scene.objects.len();
        for k in 0..len {
            let object = ((start + k) % n) as u32;
            let at = self.slot[object as usize] as usize;
            self.live.swap_remove(at);
            if let Some(&moved) = self.live.get(at) {
                self.slot[moved as usize] = at as u32;
            }
        }
        for k in 0..len {
            let object = ((start + k) % n) as u32;
            self.slot[object as usize] = self.live.len() as u32;
            self.live.push(object);
        }
    }

    /// Every live object's instance at `t`, into its kind's list.
    fn place(&mut self, t: f32) {
        let [cubes, spheres] = &mut self.lists;
        cubes.clear();
        spheres.clear();
        for &i in &self.live {
            let o = &self.scene.objects[i as usize];
            let [r, g, b] = arena::PALETTE[o.color as usize];
            let instance = MeshInstance { transform: arena::transform(o, self.motion, t), color: [r, g, b, GLOSS] };
            match o.kind {
                Kind::Cube => cubes.push(instance),
                Kind::Sphere => spheres.push(instance),
            }
        }
    }
}
