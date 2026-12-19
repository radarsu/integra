//! The frame arena's integra side: the scene in a winit window, drawn by `integra-render` as the
//! game draws (a `Gpu::surface_with_present_mode` on the window, presenting `AutoNoVsync` when uncapped and
//! `AutoVsync` with vsync, a `Renderer` built for its `Settings`, one
//! `Renderer::render` a frame on the event loop's thread). Options: the crate's documentation
//! (`src/lib.rs`), `--moving transient|retained` and `--drive poll|redraw` (what starts a frame:
//! the event loop running dry, `ControlFlow::Poll`, by default; or the window's redraw, asked for after
//! each frame, which never comes where nobody is signed in).
//!
//! How objects reach the renderer, its idiom for each:
//! - standing objects (`static`, `orbit`) are two retained placement sets
//!   (`Renderer::upload_mesh_instances`, one a mesh), uploaded once: the renderer keeps their
//!   transforms on the GPU, culls them by cluster, and merges a set into one pretransformed mesh
//!   where it fits (static_mesh.rs);
//! - moving objects (`dynamic`, `churn`) are handed over afresh every frame as transient batches
//!   (`MeshBatch::Transient`, one a mesh), culled and packed for that frame; `--moving retained`
//!   instead rewrites the two retained sets every frame (`Renderer::write_mesh_instances`);
//! - `churn` removes the churned objects from the program's own list of live objects and adds them
//!   again at its end (the renderer holds no objects: what a game spawns and despawns is its own).
//!
//! Its settings switch off what Bevy does not do here (ambient occlusion, contact shadows, occlusion
//! culling, probes, bloom, volumetrics, reflections, clouds, weather, distortion, VFX volumes, the
//! eye adapting, upscale and sharpen; shadows but in the `shadows` config, there 4 cascades of 2048
//! texels over 150 m, as Bevy's defaults). What stays, being how integra draws: the scene into a
//! float HDR target with 4× MSAA (Bevy's default camera draws 8-bit and tone maps in its material
//! shader), a constant sky cleared to the background colour (also
//! the ambient light: Bevy clears to the colour), specular anti-aliasing in the shading, and a
//! composite pass (AgX tone mapping and the grade's contrast and saturation; Bevy's upscaling pass
//! is its counterpart). A frame whose retained scene, view and light are unchanged (`static`) draws
//! no scene at all: the renderer composites the HDR image it kept (lib.rs, *Doing no more than the
//! frame asks*); the picture is the same.//!
//! Per frame it records: `interval_ms` (one `render` call's return to the next: present to
//! present), `cpu_ms` (the frame's update and its `render` call, wall time: acquiring the
//! surface's texture, encoding, submitting and presenting, any wait for the GPU included),
//! `update_ms` (the transforms and lists alone), `thread_cpu_ms` (the CPU time the frame's thread
//! ran in it: `cpu_ms` without the waits), `process_cpu_ms` (every thread of the process, the
//! driver's included, from one present to the next) and, as they come back, `gpu_ms` (the frame's
//! passes, summed: `Renderer::gpu_timings`) and `gpu_span_ms` (its first pass's start to its last
//! one's end).

use std::sync::Arc;
use std::time::Instant;

use integra_frame_native::{Args, Clock, Config, Pacing, Recorder, cpu, in_view, machine, ms, write_png, write_report};
use integra_frame_scene::{self as scene, Kind, Motion, PALETTE, Scene};
use integra_render::{
    Blades, Camera, Clearing, DirectionalLight, EdgePulse, Effects, Engulf, Fog, Frame, Gpu, Grade, Guides, Handover,
    ImpactPulse, Lens, Lighting, MeshBatch, MeshId, MeshInstance, MeshInstancesId, MeshVertex, Renderer, Settings,
    Shading, Sky, Slow, Speed, Tags, Vfx, WaterOptics, Weather,
};
use serde_json::json;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// Bevy's `perceptual_roughness` 0.8 as integra's gloss (roughness = 1 − 0.75 · gloss).
const GLOSS: f32 = (1.0 - 0.8) / 0.75;
/// The sun's light on a surface facing it, and the sky's (its colour the scene's background), in
/// integra's relative units: set so the two engines' pictures are about as bright.
const SUN: f32 = 1.6;
const SKY: f32 = 0.4;
/// The grade's contrast and saturation as the engine's default grade has them (AgX alone is greyer than Bevy's
/// TonyMcMapface); no exposure shift, white balance, vignette or bloom.
const GRADE: Grade = Grade {
    exposure: 0.0,
    temperature: 0.0,
    tint: 0.0,
    contrast: 1.22,
    saturation: 1.18,
    bloom: 0.0,
    vignette: 0.0,
    night: 0.0,
};

fn main() {
    let process_start = Instant::now();
    let args = Args::parse();
    let event_loop = EventLoop::new().expect("an event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let scene = Scene::generate(args.count);
    let mut app = App { clock: Clock::new(&args, process_start), args, scene, state: None, exit: None };
    event_loop.run_app(&mut app).expect("the event loop");
    if let Some(message) = app.exit {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

struct App {
    args: Args,
    scene: Scene,
    clock: Clock,
    state: Option<State>,
    /// Why the run failed, if it did.
    exit: Option<String>,
}

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    meshes: [MeshId; 2],
    /// Standing objects' retained sets (or, with `--moving retained`, the moving ones'), by kind.
    retained: Option<[MeshInstancesId; 2]>,
    /// The program's own live objects, in its order (churn reorders them), and each one's slot.
    live: Vec<u32>,
    slot: Vec<u32>,
    lists: [Vec<MeshInstance>; 2],
    recorder: Recorder,
    last_present: Option<Instant>,
    last_cycles: u64,
    cycles_per_ms: f64,
    /// Frames presented since the first; measured frames since the stretch began.
    frames: u64,
    measured: u64,
    /// The newest frame whose GPU times were taken.
    gpu_frame: u64,
    measure_start: Option<(Instant, f64)>,
    /// The renderer's number of the measured stretch's first frame (its GPU times' `frame`).
    first_gpu_frame: Option<u64>,
    adapter: String,
    stats: Option<serde_json::Value>,
    built_ms: f64,
    surface_ms: f64,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        eprintln!("integra: resumed at {:.0} ms", ms(self.clock.process_start.elapsed()));
        let attributes = Window::default_attributes()
            .with_title("frame-arena integra")
            .with_inner_size(PhysicalSize::new(self.args.width, self.args.height))
            .with_position(PhysicalPosition::new(0, 0))
            .with_resizable(false)
            .with_decorations(false)
            .with_visible(self.args.visible);
        let window = Arc::new(event_loop.create_window(attributes).expect("a window"));
        let size = window.inner_size();
        let monitor = window.current_monitor().map(|m| {
            format!(
                "{} {}x{} at {:?} mHz",
                m.name().unwrap_or_default(),
                m.size().width,
                m.size().height,
                m.refresh_rate_millihertz()
            )
        });
        eprintln!(
            "integra: window {}x{} on {monitor:?} at {:.0} ms",
            size.width,
            size.height,
            ms(self.clock.process_start.elapsed())
        );
        let present_mode = match self.args.pacing {
            Pacing::Uncapped => integra_render::wgpu::PresentMode::AutoNoVsync,
            Pacing::Vsync => integra_render::wgpu::PresentMode::AutoVsync,
        };
        let t0 = Instant::now();
        let gpu = match pollster::block_on(Gpu::surface_with_present_mode(
            window.clone().into(),
            size.width,
            size.height,
            present_mode,
        )) {
            Ok(gpu) => gpu,
            Err(e) => {
                self.exit = Some(format!("no GPU surface: {e}"));
                return event_loop.exit();
            }
        };
        let surface_ms = ms(t0.elapsed());
        let t1 = Instant::now();
        let mut renderer = pollster::block_on(Renderer::new(gpu, settings(&self.args)));
        let built_ms = ms(t1.elapsed());
        let meshes = [scene::cube(), scene::sphere()].map(|m| {
            let vertices: Vec<MeshVertex> =
                m.positions.iter().zip(&m.normals).map(|(&p, &n)| MeshVertex::new(p, n, [1.0; 3])).collect();
            renderer.upload_mesh(&vertices, &m.indices, Shading::Plain)
        });
        let n = self.scene.objects.len();
        let mut state = State {
            adapter: renderer.adapter_name().to_string(),
            window,
            renderer,
            meshes,
            retained: None,
            live: (0..n as u32).collect(),
            slot: (0..n as u32).collect(),
            lists: [Vec::with_capacity(n), Vec::with_capacity(n)],
            recorder: Recorder::default(),
            last_present: None,
            last_cycles: 0,
            cycles_per_ms: cpu::cycles_per_second(100) / 1000.0,
            frames: 0,
            measured: 0,
            gpu_frame: 0,
            measure_start: None,
            first_gpu_frame: None,
            stats: None,
            built_ms,
            surface_ms,
        };
        let motion = self.args.motion;
        if !motion.objects_move() || self.args.moving == "retained" {
            state.fill_lists(&self.scene, motion, self.clock.t(Instant::now()));
            let [cubes, spheres] =
                [0, 1].map(|k| state.renderer.upload_mesh_instances(state.meshes[k], &state.lists[k]));
            state.retained = Some([cubes, spheres]);
        }
        eprintln!(
            "integra: {} ({:?}), surface {:.0} ms, renderer {:.0} ms, settings {:?}",
            state.adapter,
            state.renderer.tier(),
            surface_ms,
            built_ms,
            state.renderer.settings()
        );
        eprintln!("integra: ready at {:.0} ms", ms(self.clock.process_start.elapsed()));
        state.window.request_redraw();
        self.state = Some(state);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // `--drive poll`: a frame each time the loop runs dry, not on the window's redraw.
        if self.args.drive == "poll"
            && self.state.is_some()
            && let Err(e) = self.frame(event_loop)
        {
            self.exit = Some(e);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested if self.args.drive != "poll" => {
                if let Err(e) = self.frame(event_loop) {
                    self.exit = Some(e);
                    event_loop.exit();
                }
                if let Some(state) = &self.state {
                    state.window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

impl App {
    fn frame(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let Some(state) = &mut self.state else { return Ok(()) };
        let (args, scene, clock) = (&self.args, &self.scene, &mut self.clock);
        let motion = args.motion;
        let start = Instant::now();
        let thread_start = cpu::thread_cycles();
        let t = clock.t(start);
        let measuring = clock.measuring(start);
        // The program's own world: churn's objects removed and made again, the moving ones posed.
        if motion == Motion::Churn && clock.first_frame.is_some() {
            let [first, len] = scene::churned(scene.objects.len(), motion, state.frames);
            for k in 0..len {
                let i = ((first + k) % scene.objects.len()) as u32;
                state.despawn(i);
                state.spawn(i);
            }
        }
        if motion.objects_move() {
            state.fill_lists(scene, motion, t);
            if let Some(sets) = state.retained {
                for k in 0..2 {
                    state.renderer.write_mesh_instances(sets[k], 0, &state.lists[k]);
                }
            }
        }
        let batches: Vec<MeshBatch> = match state.retained {
            Some(sets) => sets.iter().map(|&id| MeshBatch::Retained(id)).collect(),
            None => {
                (0..2).map(|k| MeshBatch::Transient { mesh: state.meshes[k], instances: &state.lists[k] }).collect()
            }
        };
        let view = scene::camera(scene, motion, t);
        let frame = frame(
            &batches,
            Camera {
                eye: view.eye,
                target: view.target,
                fov_y: view.fov_y,
                near: view.near,
                far: view.far,
                up: Camera::UP,
            },
            args.config,
        );
        let updated = Instant::now();
        let before = state.renderer.submitted_frames();
        state.renderer.render(&frame).map_err(|e| format!("render: {e:?}"))?;
        let presented = state.renderer.submitted_frames() > before;
        let end = Instant::now();
        let thread_end = cpu::thread_cycles();
        if state.frames < 8 || !presented {
            eprintln!(
                "integra: frame {} {} in {:.1} ms (update {:.1}, render {:.1})",
                state.frames,
                if presented { "presented" } else { "not presented" },
                ms(end - start),
                ms(updated - start),
                ms(end - updated)
            );
        }
        if !presented {
            // An occluded or outdated surface: nothing drawn, nothing to count.
            return Ok(());
        }
        let cycles = cpu::process_cycles();
        if clock.first_frame.is_none() {
            clock.first_frame = Some(end);
            eprintln!("integra: first frame at {:.0} ms", clock.first_frame_ms().unwrap_or(0.0));
        }
        if measuring {
            if state.measure_start.is_none() {
                state.measure_start = Some((end, cpu::process_seconds()));
                // What the measured stretch's first frame drew (the renderer counts it as it encodes).
                let stats = state.renderer.frame_stats();
                let (objects, triangles) = in_view(scene, motion, t, args.width as f32 / args.height as f32);
                state.stats = Some(json!({
                    "draws": stats.draws(),
                    "triangles": stats.triangles(),
                    "instances": stats.instances(),
                    "passes": stats.passes.iter().map(|p| json!({"pass": p.pass, "draws": p.draws, "triangles": p.triangles, "instances": p.instances})).collect::<Vec<_>>(),
                    "in_view": { "objects": objects, "triangles": triangles },
                }));
            }
            if let Some(last) = state.last_present {
                let r = &mut state.recorder;
                r.frame("interval_ms", ms(end - last));
                r.frame("cpu_ms", ms(end - start));
                r.frame("update_ms", ms(updated - start));
                r.frame("render_call_ms", ms(end - updated));
                r.frame("thread_cpu_ms", (thread_end - thread_start) as f64 / state.cycles_per_ms);
                r.frame("process_cpu_ms", (cycles - state.last_cycles) as f64 / state.cycles_per_ms);
                state.measured += 1;
            }
        }
        // GPU times come back a few frames late: those of the measured stretch's frames are kept.
        if measuring && state.first_gpu_frame.is_none() {
            state.first_gpu_frame = Some(state.renderer.submitted_frames());
        }
        let first_gpu_frame = state.first_gpu_frame;
        if let Some(timings) = state.renderer.gpu_timings()
            && timings.frame > state.gpu_frame
        {
            state.gpu_frame = timings.frame;
            if first_gpu_frame.is_some_and(|first| timings.frame >= first) {
                let sum: f32 = timings.passes.iter().map(|p| p.ms).sum();
                state.recorder.sample("gpu_ms", sum as f64);
                state.recorder.sample("gpu_span_ms", timings.total_ms as f64);
                for p in &timings.passes {
                    state.recorder.sample(format!("gpu_pass/{}", p.pass), p.ms as f64);
                }
            }
        }
        state.last_present = Some(end);
        state.last_cycles = cycles;
        state.frames += 1;

        if let Some(shot) = args.shot {
            // The parity picture: asked for once the scene has been drawn a while, taken when it comes back.
            if state.frames == 30 {
                state.renderer.snap(args.width, 1);
            }
            if let Some(snap) = state.renderer.snaps().into_iter().next() {
                write_png(&args.shot_out, snap.width, snap.height, &snap.rgba);
                eprintln!("integra: t = {shot} drawn into {}", args.shot_out.display());
                event_loop.exit();
            }
            return Ok(());
        }
        if clock.done(end) {
            let Some((measure_start, cpu_start)) = state.measure_start else {
                return Err("no frame began inside the measured stretch".into());
            };
            let wall = (end - measure_start).as_secs_f64();
            let cores = (cpu::process_seconds() - cpu_start) / wall;
            let window = state.window.inner_size();
            let monitor = state.window.current_monitor().map(|m| json!({"name": m.name(), "size": [m.size().width, m.size().height], "refresh_mhz": m.refresh_rate_millihertz()}));
            let path = match (state.retained.is_some(), motion.objects_move()) {
                (true, true) => "retained, rewritten every frame",
                (true, false) => "retained",
                _ => "transient",
            };
            let report = json!({
                "engine": "integra",
                "run": args.json(),
                "adapter": state.adapter,
                "backend": format!("{:?}", state.renderer.backend()),
                "tier": format!("{:?}", state.renderer.tier()),
                "settings": format!("{:?}", state.renderer.settings()),
                "footprint": format!("{:?}", state.renderer.footprint()),
                "path": path,
                "machine": machine(),
                "window": [window.width, window.height],
                "monitor": monitor,
                "first_frame_ms": clock.first_frame_ms(),
                "surface_ms": state.surface_ms,
                "renderer_ms": state.built_ms,
                "measured_s": wall,
                "cores": cores,
                "cycles_per_ms": state.cycles_per_ms,
                "drawn": state.stats,
                "gpu_timed": state.renderer.gpu_timed(),
                "errors": state.renderer.take_errors(),
                "recorded": state.recorder.json(),
            });
            write_report(args.out.as_deref(), &report);
            event_loop.exit();
        }
        Ok(())
    }
}

impl State {
    /// Every live object's instance at `t`, by kind, in the live list's order.
    fn fill_lists(&mut self, scene: &Scene, motion: Motion, t: f32) {
        for list in &mut self.lists {
            list.clear();
        }
        for &i in &self.live {
            let o = &scene.objects[i as usize];
            let [r, g, b] = PALETTE[o.color as usize];
            let instance = MeshInstance { transform: scene::transform(o, motion, t), color: [r, g, b, GLOSS] };
            self.lists[(o.kind == Kind::Sphere) as usize].push(instance);
        }
    }

    fn despawn(&mut self, i: u32) {
        let s = self.slot[i as usize] as usize;
        self.live.swap_remove(s);
        if s < self.live.len() {
            self.slot[self.live[s] as usize] = s as u32;
        }
    }

    fn spawn(&mut self, i: u32) {
        self.slot[i as usize] = self.live.len() as u32;
        self.live.push(i);
    }
}

/// The renderer's settings: what Bevy does not do in this config switched off (the module's
/// documentation lists what stays).
fn settings(args: &Args) -> Settings {
    use integra_render::{CloudDetail, Reflections, VfxResolution, VolumeDetail, Volumetrics};
    let shadows = args.config == Config::Shadows;
    Settings {
        msaa: true,
        shadows,
        // Bevy's DirectionalLightShadowMap and CascadeShadowConfig defaults: 2048 texels, 4 cascades, 150 m.
        shadow_resolution: 2048,
        cascades: 4,
        shadow_distance: 150.0,
        contact_shadows: false,
        ambient_occlusion: false,
        occlusion_culling: false,
        probes: false,
        bloom: false,
        volumetrics: Volumetrics::Off,
        render_scale: 1.0,
        sharpen: 0.0,
        auto_exposure: false,
        hero_shadows: 0,
        reflections: Reflections::Off,
        clouds: CloudDetail::Off,
        cloud_reuse: false,
        weather: 0.0,
        strands: 0.0,
        distortion: false,
        vfx_volumes: VolumeDetail::Off,
        vfx_resolution: VfxResolution::Full,
        gpu_timing: true,
        flat: false,
        tags: false,
        layers: false,
        ..Settings::default()
    }
}

/// The frame: the meshes, the camera, the sun and a sky of the scene's background colour lighting
/// it evenly, no fog, a neutral grade (AgX, integra's default tone mapping).
fn frame<'a>(meshes: &'a [MeshBatch<'a>], camera: Camera, config: Config) -> Frame<'a> {
    let [dx, dy, dz] = scene::SUN_DIRECTION;
    let sky = scene::BACKGROUND.map(|c| c * SKY);
    let lighting = Lighting {
        sun: DirectionalLight { direction: [-dx, -dy, -dz], color: [1.0; 3], intensity: SUN },
        lights: [None; 3],
        sky: Sky {
            zenith: sky,
            horizon: sky,
            ground: sky,
            haze: 0.0,
            sun_disc: false,
            clouds: integra_render::Clouds::NONE,
            air: None,
        },
        fog: Fog::NONE,
        shadow_distance: if config == Config::Shadows { 150.0 } else { f32::INFINITY },
        rim: 0.0,
        ambient_occlusion: 0.0,
        occlusion_radius: 0.0,
        eye_light: 0.0,
        lamps: 0.0,
        grade: Grade {
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            contrast: GRADE.contrast,
            saturation: GRADE.saturation,
            bloom: 0.0,
            vignette: 0.0,
            night: 0.0,
        },
        water: WaterOptics::CLEAR,
    };
    Frame {
        camera,
        meshes,
        blades: Blades::NONE,
        boxes: &[],
        box_sets: &[],
        spheres: &[],
        models: &[],
        particles: &[],
        guides: Guides::NONE,
        effects: Effects::NONE,
        vfx: Vfx::NONE,
        lighting,
        outlines: false,
        ui: None,
        time: 0.0,
        wind: [0.0, 0.0],
        speed: Speed::NONE,
        engulf: Engulf::NONE,
        slow: Slow::NONE,
        impacts: [ImpactPulse::NONE; 2],
        edge: EdgePulse::NONE,
        weather: Weather::NONE,
        lens: Lens::PLAY,
        handover: Handover::NONE,
        clearing: Clearing::NONE,
        tags: Tags::NONE,
    }
}
