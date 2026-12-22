//! The lit arena's integra entry: the town drawn by `integra-render` at its `High` tier, in a
//! winit window, one `Renderer::render` a frame on the event loop's thread (as the cube arena,
//! ../native/src/bin/integra.rs).
//!
//! The renderer's public API for textured scenery: each mesh's maps put on the GPU once
//! (`Renderer::upload_surface_maps`, RGBA8, mip chains made on the GPU), each mesh a textured
//! static mesh (`Renderer::upload_textured_mesh`), each mesh's instances one retained placement
//! set (`Renderer::upload_mesh_instances`), culled on the GPU per view. The sun with 4 cascades of
//! 2048 texels over 150 m, the sky's uniform radiance as ambient light and background, uniform
//! mist as distance fog, the first `--lights` lamps as point lights, 4× MSAA, AgX at a fixed
//! exposure. What Unreal, Godot and Bevy do not do here is off (ambient occlusion, contact
//! shadows, probes, bloom, volumetrics, clouds, weather, reflections, eye adaptation, upscaling);
//! occlusion culling and the shadow cache stay on, being how integra draws a town (lit-arena.md lists
//! each switch); `--config no-shadow-cache` draws every cascade whole every frame.
//!
//! Per measured frame: `interval_ms` (present to present), `cpu_ms` (the frame's thread, its CPU
//! time from the OS: building the frame and `render`, waits excluded), `frame_wall_ms` (the same,
//! wall clock), `process_cpu_ms` (every thread of the process, present to present), and, as they
//! come back, `gpu_ms` (the frame's passes summed, timestamp queries).

use std::sync::Arc;
use std::time::Instant;

use integra_lit_arena::bench::{Args, Plan, Recorder, cpu, machine, ms, shot_name, write_png, write_report};
use integra_lit_arena::scene::Scene;
use integra_render::{
    Blades, Camera, Clearing, DirectionalLight, EdgePulse, Effects, Engulf, Exposure, Fog, Frame, Gpu, Grade, Guides, Handover,
    ImpactPulse, Lens, Lighting, MeshBatch, MeshInstance, MeshInstancesId, MeshVertex, PointLight, Prepared, Renderer,
    Settings, Sky, Slow, Speed, Tags, Vfx, WaterOptics, Weather,
};
use serde_json::json;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

fn main() {
    let process_start = Instant::now();
    let args = Args::parse();
    let scene = Scene::load(&args.scene);
    eprintln!("integra: scene loaded in {:.0} ms", ms(process_start.elapsed()));
    let plan = Plan::new(&args, scene.desc.camera.path.len(), &scene.desc.camera.shots);
    let event_loop = EventLoop::new().expect("an event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App { args, scene, plan, process_start, state: None, exit: None };
    event_loop.run_app(&mut app).expect("the event loop");
    if let Some(message) = app.exit {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

struct App {
    args: Args,
    scene: Scene,
    plan: Plan,
    process_start: Instant,
    state: Option<State>,
    exit: Option<String>,
}

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    sets: Vec<MeshInstancesId>,
    lights: Vec<PointLight>,
    recorder: Recorder,
    frames: usize,
    last_present: Option<Instant>,
    last_cycles: u64,
    cycles_per_ms: f64,
    gpu_frame: u64,
    first_gpu_frame: Option<u64>,
    measure_start: Option<Instant>,
    /// Stills asked for and not yet back: the renderer's tag → path frame.
    pending: Vec<(u64, usize)>,
    written: usize,
    load_ms: f64,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let d = &self.scene.desc;
        let attributes = Window::default_attributes()
            .with_title("lit-arena integra")
            .with_inner_size(PhysicalSize::new(d.width, d.height))
            .with_position(PhysicalPosition::new(0, 0))
            .with_resizable(false)
            .with_decorations(false)
            .with_visible(self.args.visible);
        let window = Arc::new(event_loop.create_window(attributes).expect("a window"));
        let size = window.inner_size();
        let gpu = match pollster::block_on(Gpu::surface_with_present_mode(
            window.clone().into(),
            size.width,
            size.height,
            integra_render::wgpu::PresentMode::AutoNoVsync,
        )) {
            Ok(gpu) => gpu,
            Err(e) => {
                self.exit = Some(format!("no GPU surface: {e}"));
                return event_loop.exit();
            }
        };
        let mut renderer = pollster::block_on(Renderer::new(gpu, settings(&self.scene, &self.args.config)));
        let mut meshes = Vec::new();
        for (mesh, maps) in self.scene.meshes.iter().zip(&self.scene.maps) {
            let prepared = Prepared {
                surface: Some(integra_model::bake::Textures {
                    width: maps.size,
                    height: maps.size,
                    base_color: maps.base.clone(),
                    normal: maps.normal.clone(),
                    orm: maps.orm.clone(),
                }),
                compressed: None,
                strands: None,
            };
            let surface = renderer.upload_surface_maps(&prepared).expect("the maps upload");
            let vertices: Vec<MeshVertex> = (0..mesh.positions.len())
                .map(|i| {
                    let [u, v] = mesh.uvs[i];
                    MeshVertex { params: [u, v, 0.0], ..MeshVertex::new(mesh.positions[i], mesh.normals[i], [1.0; 3]) }
                })
                .collect();
            meshes.push(renderer.upload_textured_mesh(&vertices, &mesh.indices, surface).expect("a textured mesh"));
        }
        let sets = meshes
            .iter()
            .enumerate()
            .map(|(m, &mesh)| {
                let list: Vec<MeshInstance> = d
                    .instances
                    .iter()
                    .filter(|i| i.mesh == m)
                    .map(|i| MeshInstance { transform: i.matrix(), color: [1.0, 1.0, 1.0, 0.0] })
                    .collect();
                renderer.upload_mesh_instances(mesh, &list)
            })
            .collect();
        let k = d.exposure();
        let lights = d.lights[..self.args.lights.min(d.lights.len())]
            .iter()
            .map(|l| PointLight {
                position: l.position,
                radius: l.radius,
                color: l.color,
                // Lux at 1 m (candela: lumens over 4π) at the scene's exposure.
                intensity: l.lumens / (4.0 * std::f32::consts::PI) * k,
            })
            .collect();
        eprintln!(
            "integra: {} ({:?}, {:?}) ready at {:.0} ms, settings {:?}",
            renderer.adapter_name(),
            renderer.backend(),
            renderer.tier(),
            ms(self.process_start.elapsed()),
            renderer.settings()
        );
        self.state = Some(State {
            window,
            renderer,
            sets,
            lights,
            recorder: Recorder::default(),
            frames: 0,
            last_present: None,
            last_cycles: cpu::process_cycles(),
            cycles_per_ms: cpu::cycles_per_second(100) / 1000.0,
            gpu_frame: 0,
            first_gpu_frame: None,
            measure_start: None,
            pending: Vec::new(),
            written: 0,
            load_ms: ms(self.process_start.elapsed()),
        });
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some()
            && let Err(e) = self.frame(event_loop)
        {
            self.exit = Some(e);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let WindowEvent::CloseRequested = event {
            event_loop.exit();
        }
    }
}

impl App {
    fn frame(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let Some(state) = &mut self.state else { return Ok(()) };
        let (args, plan, d) = (&self.args, &self.plan, &self.scene.desc);
        let k = state.frames;
        let start = Instant::now();
        let thread_start = cpu::thread_cycles();
        let view = d.camera.path[plan.view(k)];
        let batches: Vec<MeshBatch> = state.sets.iter().map(|&id| MeshBatch::Retained(id)).collect();
        let camera = Camera {
            eye: view.eye,
            target: view.target,
            fov_y: d.camera.fov_y_deg.to_radians(),
            near: d.camera.near,
            far: d.camera.far,
            up: Camera::UP,
        };
        let frame = frame(&batches, camera, &state.lights, &self.scene);
        let before = state.renderer.submitted_frames();
        state.renderer.render(&frame).map_err(|e| format!("render: {e:?}"))?;
        if state.renderer.submitted_frames() == before {
            // An occluded or outdated surface: nothing drawn, the frame is drawn again.
            return Ok(());
        }
        let end = Instant::now();
        let thread_end = cpu::thread_cycles();
        let cycles = cpu::process_cycles();
        let measuring = plan.measuring(k);
        if measuring {
            state.measure_start.get_or_insert(end);
            if state.first_gpu_frame.is_none() {
                state.first_gpu_frame = Some(state.renderer.submitted_frames());
            }
            if let Some(last) = state.last_present {
                let r = &mut state.recorder;
                r.frame("interval_ms", ms(end - last));
                r.frame("cpu_ms", (thread_end - thread_start) as f64 / state.cycles_per_ms);
                r.frame("frame_wall_ms", ms(end - start));
                r.frame("process_cpu_ms", (cycles - state.last_cycles) as f64 / state.cycles_per_ms);
            }
        }
        // GPU times come back a few frames late: the measured loop's are kept.
        let first = state.first_gpu_frame;
        let last_measured = first.map(|f| f + plan.path_frames as u64);
        if let Some(timings) = state.renderer.gpu_timings()
            && timings.frame > state.gpu_frame
        {
            state.gpu_frame = timings.frame;
            if first.is_some_and(|f| timings.frame >= f) && last_measured.is_some_and(|l| timings.frame < l) {
                let sum: f32 = timings.passes.iter().map(|p| p.ms).sum();
                state.recorder.sample("gpu_ms", sum as f64);
                for p in &timings.passes {
                    state.recorder.sample(format!("gpu_pass/{}", p.pass), p.ms as f64);
                }
            }
        }
        state.last_present = Some(end);
        state.last_cycles = cycles;
        state.frames += 1;

        if let Some(dir) = &args.shots {
            if let Some(j) = plan.shot(k) {
                let tag = j as u64 + 1;
                state.renderer.snap(d.width, tag);
                state.pending.push((tag, plan.view(k)));
            }
            for snap in state.renderer.snaps() {
                if let Some(&(_, path_frame)) = state.pending.iter().find(|(t, _)| *t == snap.tag) {
                    let file = dir.join(shot_name("integra", &args.config, args.lights, path_frame));
                    write_png(&file, snap.width, snap.height, &snap.rgba);
                    state.written += 1;
                }
            }
            if plan.done(state.frames) && state.written == state.pending.len() {
                eprintln!("integra: {} stills into {}", state.written, dir.display());
                event_loop.exit();
            }
            return Ok(());
        }
        // Done once the last measured frame's GPU time is back (or long after).
        let gpu_back = state.gpu_frame >= last_measured.unwrap_or(u64::MAX) - 1;
        if plan.done(state.frames) && (gpu_back || state.frames > plan.warmup + plan.path_frames + 30) {
            let wall = state.measure_start.map_or(0.0, |s| (end - s).as_secs_f64());
            let report = json!({
                "engine": "integra",
                "config": args.config,
                "lights": state.lights.len(),
                "adapter": state.renderer.adapter_name(),
                "backend": format!("{:?}", state.renderer.backend()),
                "tier": format!("{:?}", state.renderer.tier()),
                "settings": format!("{:?}", state.renderer.settings()),
                "machine": machine(),
                "window": [state.window.inner_size().width, state.window.inner_size().height],
                "load_ms": state.load_ms,
                "path_frames": plan.path_frames,
                "warmup_frames": plan.warmup,
                "measured_s": wall,
                "drawn": {
                    "draws": state.renderer.frame_stats().draws(),
                    "triangles": state.renderer.frame_stats().triangles(),
                    "instances": state.renderer.frame_stats().instances(),
                },
                "errors": state.renderer.take_errors(),
                "recorded": state.recorder.json(),
            });
            write_report(args.out.as_deref(), &report);
            event_loop.exit();
        }
        Ok(())
    }
}

/// The renderer's settings: the scene's shadows, MSAA and lamps; what the other engines do not do
/// here switched off.
fn settings(scene: &Scene, config: &str) -> Settings {
    use integra_render::{CloudDetail, Reflections, VfxResolution, VolumeDetail, Volumetrics};
    let d = &scene.desc;
    // `no-shadow-cache`: the sun's cascades drawn whole every frame, as the other engines draw them.
    let cache = match config {
        "matched" => true,
        "no-shadow-cache" => false,
        other => panic!("--config is matched or no-shadow-cache, not {other}"),
    };
    Settings {
        shadow_cache: cache,
        shadow_stagger: cache,
        msaa: d.msaa > 1,
        shadows: true,
        shadow_resolution: d.shadows.resolution,
        cascades: d.shadows.cascades,
        shadow_distance: d.shadows.distance,
        contact_shadows: false,
        ambient_occlusion: false,
        probes: false,
        bloom: false,
        volumetrics: Volumetrics::Off,
        render_scale: 1.0,
        sharpen: 0.0,
        auto_exposure: false,
        hero_shadows: 0,
        lights: d.lights.len() as u32,
        lamp_distance: d.camera.far,
        texture_size: scene.maps.iter().map(|m| m.size).max().unwrap_or(1024),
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

/// The frame: the sets, the sun, the sky's uniform radiance (ambient and background), mist of the
/// scene's density, the lamps; neutral grade, AgX, fixed exposure (the scene's EV100 folded into
/// the lights' values: lit-arena.md).
fn frame<'a>(meshes: &'a [MeshBatch<'a>], camera: Camera, lights: &'a [PointLight], scene: &Scene) -> Frame<'a> {
    let d = &scene.desc;
    let k = d.exposure();
    let sky = d.sky.color.map(|c| c * d.sky.nits * k);
    let lighting = Lighting {
        sun: DirectionalLight {
            direction: d.sun.direction.map(|c| -c),
            color: d.sun.color,
            intensity: d.sun.lux * k,
        },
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
        fog: Fog { sun_glow: 0.0, ..Fog::uniform(d.fog_density) },
        shadow_distance: d.shadows.distance,
        rim: 0.0,
        ambient_occlusion: 0.0,
        occlusion_radius: 0.0,
        eye_light: 0.0,
        lamps: 0.0,
        grade: Grade {
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            contrast: 1.0,
            saturation: 1.0,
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
        effects: Effects { lights, ..Effects::NONE },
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
        lens: Lens { exposure: Exposure { auto: false, bias: 0.0, ..Exposure::DEFAULT }, focus: None },
        handover: Handover::NONE,
        clearing: Clearing::NONE,
        tags: Tags::NONE,
    }
}
