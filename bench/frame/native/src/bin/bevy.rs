//! The frame arena's Bevy side: the scene as a Bevy game builds it, in Bevy's own default app
//! (`DefaultPlugins`: its multi-threaded executor, pipelined rendering on a thread of its own, its
//! winit runner). Options: the crate's documentation (`src/lib.rs`), and `--visible false`.
//!
//! The idiom: an entity per object with `Mesh3d` (two meshes shared by all, built from the scene's
//! exact vertices and indices) and `MeshMaterial3d<StandardMaterial>` (eight shared materials,
//! perceptual roughness 0.8, not metallic), its `Transform` written by a system every frame where
//! objects move (`par_iter_mut`, Bevy's way with many entities), churn as `despawn` and `spawn` of
//! the churned objects. A `Camera3d` with `Msaa::Sample4` and Bevy's default tone mapping
//! (TonyMcMapface), a `DirectionalLight` along `SUN_DIRECTION` (`shadow_maps_enabled` in the
//! `shadows` config, with its default cascades and map), the `GlobalAmbientLight`, `ClearColor`.
//! Rendering on Vulkan, as integra's `Gpu::surface` picks on the bench computer (wgpu's own order).
//!
//! Per frame it records: `interval_ms` (present to present, on the render thread just after
//! `render_system` presents), `render_ms` (the render world's `Render` schedule, extraction's
//! commands to cleanup: what the render thread spends on a frame, waits for the swap chain's
//! texture included), `main_ms` (the main world's `Main` schedule, `First` to `Last`, on the main
//! thread in parallel with the render thread), `main_interval_ms` (one main update to the next),
//! `process_cpu_ms` (every thread of the process, the driver's included, from one present to the
//! next), and, as they come back, `gpu_ms` (the frame's GPU passes summed, from
//! `RenderDiagnosticsPlugin`'s timestamp queries: its top-level spans).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::app::MainScheduleOrder;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::ViewVisibility;
use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::render_resource::PipelineCache;
use bevy::render::renderer::RenderAdapterInfo;
use bevy::render::settings::{Backends, WgpuSettings};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy::render::{Render, RenderApp, RenderPlugin, RenderSystems};
use bevy::window::{PresentMode, WindowPosition, WindowResolution};
use bevy::winit::{UpdateMode, WinitSettings};
use integra_frame_native::{Args, Clock, Config, Pacing, Recorder, cpu, in_view, machine, ms, write_report};
use integra_frame_scene::{self as scene, Kind, Motion, PALETTE};
use serde_json::{Value, json};

/// The sun's illuminance (lux) and the ambient light's brightness (cd/m², of the scene's
/// background colour) under Bevy's default exposure: set so the two engines' pictures are about
/// as bright.
const SUN_LUX: f32 = 2600.0;
const AMBIENT: f32 = 550.0;

fn main() {
    let process_start = Instant::now();
    let args = Args::parse();
    let scene = scene::Scene::generate(args.count);
    let timeline = Timeline(Arc::new(Mutex::new(Shared {
        clock: Clock::new(&args, process_start),
        renders: Vec::new(),
        first_whole: None,
        adapter: None,
        cycles_per_ms: cpu::cycles_per_second(100) / 1000.0,
    })));
    let present_mode = match args.pacing {
        Pacing::Uncapped => PresentMode::AutoNoVsync,
        Pacing::Vsync => PresentMode::AutoVsync,
    };
    let window = Window {
        title: "frame-arena bevy".into(),
        resolution: WindowResolution::new(args.width, args.height).with_scale_factor_override(1.0),
        position: WindowPosition::At(IVec2::ZERO),
        present_mode,
        resizable: false,
        decorations: false,
        visible: args.visible,
        ..default()
    };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(window), ..default() }).set(RenderPlugin {
        render_creation: WgpuSettings { backends: Some(Backends::VULKAN), ..default() }.into(),
        ..default()
    }))
    .add_plugins(RenderDiagnosticsPlugin)
    // Frames as fast as they come whether or not the window has the focus (Bevy's default slows an
    // unfocused window to 60 a second).
    .insert_resource(WinitSettings { focused_mode: UpdateMode::Continuous, unfocused_mode: UpdateMode::Continuous })
    .insert_resource(ClearColor(Color::LinearRgba(LinearRgba::rgb(
        scene::BACKGROUND[0],
        scene::BACKGROUND[1],
        scene::BACKGROUND[2],
    ))))
    .insert_resource(GlobalAmbientLight {
        color: Color::LinearRgba(LinearRgba::rgb(scene::BACKGROUND[0], scene::BACKGROUND[1], scene::BACKGROUND[2])),
        brightness: AMBIENT,
        ..default()
    })
    .insert_resource(Run {
        motion: args.motion,
        config: args.config,
        count: args.count,
        aspect: args.width as f32 / args.height as f32,
        shot: args.shot,
        shot_out: args.shot_out.clone(),
        frame: 0,
        main_start: None,
        last_main_start: None,
        t: 0.0,
        measuring: false,
        measured_frames: 0,
        recorder: Recorder::default(),
        gpu_seen: None,
        drawn: None,
        shot_asked: false,
        cpu_start: None,
        args_json: args.json(),
        out: args.out.clone(),
    })
    .insert_resource(Objects { scene, entities: Vec::new() })
    .insert_resource(timeline.clone());

    // The main world's frame, timed from before `First` to after `Last`.
    app.init_schedule(MainStart);
    app.init_schedule(MainEnd);
    {
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_before(First, MainStart);
        order.insert_after(Last, MainEnd);
    }
    app.add_systems(Startup, setup)
        .add_systems(MainStart, begin_main)
        .add_systems(Update, (move_objects, move_camera, churn))
        .add_systems(Last, (gpu_times, count_drawn, shoot))
        .add_systems(MainEnd, end_main);

    let render = app.sub_app_mut(RenderApp);
    render.insert_resource(timeline);
    render
        .add_systems(Render, render_begin.before(RenderSystems::ExtractCommands))
        .add_systems(Render, render_presented.after(RenderSystems::Render).before(RenderSystems::Cleanup))
        .add_systems(Render, render_end.after(RenderSystems::PostCleanup));
    app.run();
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MainStart;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MainEnd;

/// What the render thread and the main thread share: the clock (its first frame is the first
/// present) and every rendered frame's times.
#[derive(Resource, Clone)]
struct Timeline(Arc<Mutex<Shared>>);

struct Shared {
    clock: Clock,
    renders: Vec<RenderFrame>,
    /// The first present after which no pipeline was waiting to compile: the first whole picture.
    first_whole: Option<Instant>,
    adapter: Option<Value>,
    cycles_per_ms: f64,
}

#[derive(Clone, Copy)]
struct RenderFrame {
    start: Instant,
    presented: Option<Instant>,
    end: Option<Instant>,
    cycles: u64,
}

#[derive(Resource)]
struct Run {
    motion: Motion,
    config: Config,
    count: usize,
    aspect: f32,
    shot: Option<f32>,
    shot_out: std::path::PathBuf,
    /// Main updates since the first present (churn's frame).
    frame: u64,
    main_start: Option<Instant>,
    last_main_start: Option<Instant>,
    t: f32,
    measuring: bool,
    measured_frames: u64,
    recorder: Recorder,
    /// The newest GPU measurement taken (its time in the diagnostics store).
    gpu_seen: Option<Instant>,
    drawn: Option<Value>,
    shot_asked: bool,
    cpu_start: Option<(Instant, f64)>,
    args_json: Value,
    out: Option<std::path::PathBuf>,
}

#[derive(Resource)]
struct Objects {
    scene: scene::Scene,
    /// Object `i`'s entity.
    entities: Vec<Entity>,
}

#[derive(Component)]
struct ObjectIndex(u32);

#[derive(Resource)]
struct Look {
    meshes: [Handle<Mesh>; 2],
    materials: Vec<Handle<StandardMaterial>>,
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut objects: ResMut<Objects>,
    run: Res<Run>,
    timeline: Res<Timeline>,
) {
    let mesh = |m: scene::Mesh| {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, m.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, m.normals)
            .with_inserted_indices(Indices::U32(m.indices))
    };
    let look = Look {
        meshes: [meshes.add(mesh(scene::cube())), meshes.add(mesh(scene::sphere()))],
        materials: PALETTE
            .iter()
            .map(|&[r, g, b]| {
                materials.add(StandardMaterial {
                    base_color: Color::LinearRgba(LinearRgba::rgb(r, g, b)),
                    perceptual_roughness: 0.8,
                    metallic: 0.0,
                    ..default()
                })
            })
            .collect(),
    };
    let t = timeline.0.lock().unwrap().clock.t(Instant::now());
    let objects = &mut *objects;
    objects.entities = (0..objects.scene.objects.len() as u32)
        .map(|i| commands.spawn(object(&look, &objects.scene, run.motion, t, i)).id())
        .collect();
    commands.insert_resource(look);

    let view = scene::camera(&objects.scene, run.motion, t);
    commands.spawn((
        Camera3d::default(),
        Msaa::Sample4,
        Projection::Perspective(PerspectiveProjection {
            fov: view.fov_y,
            near: view.near,
            far: view.far,
            aspect_ratio: run.aspect,
            ..default()
        }),
        Transform::from_translation(Vec3::from(view.eye)).looking_at(Vec3::from(view.target), Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight { illuminance: SUN_LUX, shadow_maps_enabled: run.config == Config::Shadows, ..default() },
        Transform::default().looking_to(Vec3::from(scene::SUN_DIRECTION), Vec3::Y),
    ));
}

/// Object `i` at `t`: its mesh, its material and its transform.
fn object(look: &Look, scene: &scene::Scene, motion: Motion, t: f32, i: u32) -> impl Bundle {
    let o = &scene.objects[i as usize];
    (
        Mesh3d(look.meshes[(o.kind == Kind::Sphere) as usize].clone()),
        MeshMaterial3d(look.materials[o.color as usize].clone()),
        pose(o, motion, t),
        ObjectIndex(i),
    )
}

fn pose(o: &scene::Object, motion: Motion, t: f32) -> Transform {
    let (p, [x, y, z, w]) = scene::pose(o, motion, t);
    Transform { translation: Vec3::from(p), rotation: Quat::from_xyzw(x, y, z, w), scale: Vec3::splat(o.scale) }
}

fn begin_main(mut run: ResMut<Run>, timeline: Res<Timeline>) {
    let now = Instant::now();
    let shared = timeline.0.lock().unwrap();
    run.t = shared.clock.t(now);
    run.measuring = shared.clock.measuring(now);
    let started = shared.clock.first_frame.is_some();
    drop(shared);
    if run.measuring {
        if run.cpu_start.is_none() {
            run.cpu_start = Some((now, cpu::process_seconds()));
        }
        if let Some(last) = run.last_main_start {
            run.recorder.frame("main_interval_ms", ms(now - last));
        }
    }
    run.main_start = Some(now);
    run.last_main_start = Some(now);
    if started {
        run.frame += 1;
    }
}

fn move_objects(run: Res<Run>, objects: Res<Objects>, mut query: Query<(&ObjectIndex, &mut Transform)>) {
    if !run.motion.objects_move() {
        return;
    }
    let (motion, t) = (run.motion, run.t);
    query.par_iter_mut().for_each(|(index, mut transform)| {
        *transform = pose(&objects.scene.objects[index.0 as usize], motion, t);
    });
}

fn move_camera(run: Res<Run>, objects: Res<Objects>, mut camera: Query<&mut Transform, With<Camera3d>>) {
    if !run.motion.camera_moves() {
        return;
    }
    let view = scene::camera(&objects.scene, run.motion, run.t);
    for mut transform in &mut camera {
        *transform = Transform::from_translation(Vec3::from(view.eye)).looking_at(Vec3::from(view.target), Vec3::Y);
    }
}

/// Churn: the churned objects' entities despawned, and spawned again.
fn churn(mut commands: Commands, run: Res<Run>, mut objects: ResMut<Objects>, look: Res<Look>) {
    if run.motion != Motion::Churn || run.frame == 0 {
        return;
    }
    let objects = &mut *objects;
    let n = objects.scene.objects.len();
    let [first, len] = scene::churned(n, run.motion, run.frame - 1);
    for k in 0..len {
        let i = (first + k) % n;
        commands.entity(objects.entities[i]).despawn();
        objects.entities[i] = commands.spawn(object(&look, &objects.scene, run.motion, run.t, i as u32)).id();
    }
}

/// The frame's GPU time as Bevy's render diagnostics report it: its top-level spans
/// (`render/<span>/elapsed_gpu`) summed, each time a newer frame's come back.
fn gpu_times(mut run: ResMut<Run>, store: Res<DiagnosticsStore>) {
    let gpu: Vec<_> = store
        .iter()
        .filter(|d| {
            let path = d.path().as_str();
            path.starts_with("render/") && path.ends_with("/elapsed_gpu") && path.matches('/').count() == 2
        })
        .collect();
    let Some(newest) = gpu.iter().filter_map(|d| d.measurement().map(|m| m.time)).max() else { return };
    if run.gpu_seen.is_some_and(|seen| seen >= newest) {
        return;
    }
    run.gpu_seen = Some(newest);
    if !run.measuring {
        return;
    }
    let mut total = 0.0;
    for d in gpu {
        let span: f64 = d.measurements().filter(|m| m.time == newest).map(|m| m.value).sum();
        total += span;
        if span > 0.0 {
            let name = d.path().as_str().trim_start_matches("render/").trim_end_matches("/elapsed_gpu").to_string();
            run.recorder.sample(format!("gpu_pass/{name}"), span);
        }
    }
    run.recorder.sample("gpu_ms", total);
}

/// What the measured stretch's first frame drew: the objects Bevy's visibility kept, and the
/// triangles of the main pass's pipeline statistics.
fn count_drawn(
    mut run: ResMut<Run>,
    objects: Res<Objects>,
    query: Query<(&ObjectIndex, &ViewVisibility)>,
    store: Res<DiagnosticsStore>,
) {
    if !run.measuring || run.drawn.is_some() {
        return;
    }
    let (cube, sphere) = (scene::cube().indices.len() / 3, scene::sphere().indices.len() / 3);
    let (mut visible, mut triangles) = (0usize, 0usize);
    for (index, visibility) in &query {
        if visibility.get() {
            visible += 1;
            triangles += if objects.scene.objects[index.0 as usize].kind == Kind::Cube { cube } else { sphere };
        }
    }
    let (objects_in_view, triangles_in_view) = in_view(&objects.scene, run.motion, run.t, run.aspect);
    let statistics: serde_json::Map<String, Value> = store
        .iter()
        .filter(|d| {
            d.path().as_str().ends_with("clipper_invocations")
                || d.path().as_str().ends_with("vertex_shader_invocations")
        })
        .filter_map(|d| d.value().map(|v| (d.path().as_str().to_string(), json!(v))))
        .collect();
    run.drawn = Some(json!({
        "visible_entities": visible,
        "visible_triangles": triangles,
        "in_view": { "objects": objects_in_view, "triangles": triangles_in_view },
        "pipeline_statistics": statistics,
    }));
}

/// The parity picture (`--shot`): asked for once every pipeline has compiled and the frozen scene
/// has been drawn a while; the app exits once it is written.
fn shoot(mut commands: Commands, mut run: ResMut<Run>, timeline: Res<Timeline>) {
    let Some(t) = run.shot else { return };
    let whole = timeline.0.lock().unwrap().first_whole;
    if run.shot_asked || whole.is_none_or(|w| w.elapsed() < Duration::from_secs(1)) {
        return;
    }
    run.shot_asked = true;
    let path = run.shot_out.clone();
    eprintln!("bevy: t = {t} drawn into {}", path.display());
    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path)).observe(
        |_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
            exit.write(AppExit::Success);
        },
    );
}

fn end_main(mut run: ResMut<Run>, timeline: Res<Timeline>, mut exit: MessageWriter<AppExit>) {
    let now = Instant::now();
    if run.measuring
        && let Some(start) = run.main_start
    {
        run.recorder.frame("main_ms", ms(now - start));
        run.measured_frames += 1;
    }
    if run.shot.is_some() {
        return;
    }
    let shared = timeline.0.lock().unwrap();
    if !shared.clock.done(now) {
        return;
    }
    let Some((cpu_from, cpu_seconds)) = run.cpu_start else {
        eprintln!("bevy: no frame began inside the measured stretch");
        std::process::exit(1);
    };
    let first = shared.clock.first_frame.expect("started");
    let (from, to) = (
        first + Duration::from_secs_f64(shared.clock.warmup),
        first + Duration::from_secs_f64(shared.clock.warmup + shared.clock.seconds),
    );
    let cores = (cpu::process_seconds() - cpu_seconds) / ms(now - cpu_from) * 1000.0;
    let mut recorder = std::mem::take(&mut run.recorder);
    // The render thread's frames presented inside the measured stretch, each against the one before.
    let done: Vec<RenderFrame> =
        shared.renders.iter().copied().filter(|r| r.presented.is_some() && r.end.is_some()).collect();
    for pair in done.windows(2) {
        let (before, frame) = (pair[0], pair[1]);
        let presented = frame.presented.unwrap();
        if presented < from || presented >= to {
            continue;
        }
        recorder.frame("interval_ms", ms(presented - before.presented.unwrap()));
        recorder.frame("render_ms", ms(frame.end.unwrap() - frame.start));
        recorder.frame("process_cpu_ms", (frame.cycles - before.cycles) as f64 / shared.cycles_per_ms);
    }
    let report = json!({
        "engine": "bevy",
        "run": run.args_json,
        "adapter": shared.adapter,
        "machine": machine(),
        "first_frame_ms": shared.clock.first_frame_ms(),
        "first_whole_frame_ms": shared.first_whole.map(|w| ms(w - shared.clock.process_start)),
        "measured_s": ms(now - cpu_from) / 1000.0,
        "cores": cores,
        "cycles_per_ms": shared.cycles_per_ms,
        "drawn": run.drawn,
        "count": run.count,
        "recorded": recorder.json(),
    });
    drop(shared);
    write_report(run.out.as_deref(), &report);
    exit.write(AppExit::Success);
}

fn render_begin(timeline: Res<Timeline>) {
    let mut shared = timeline.0.lock().unwrap();
    shared.renders.push(RenderFrame { start: Instant::now(), presented: None, end: None, cycles: 0 });
}

fn render_presented(timeline: Res<Timeline>, pipelines: Res<PipelineCache>, adapter: Res<RenderAdapterInfo>) {
    let now = Instant::now();
    let cycles = cpu::process_cycles();
    let mut shared = timeline.0.lock().unwrap();
    if let Some(frame) = shared.renders.last_mut() {
        frame.presented = Some(now);
        frame.cycles = cycles;
    }
    if shared.clock.first_frame.is_none() {
        shared.clock.first_frame = Some(now);
        eprintln!("bevy: first frame at {:.0} ms", shared.clock.first_frame_ms().unwrap_or(0.0));
        let a: &bevy::render::render_resource::WgpuAdapterInfo = &adapter;
        shared.adapter = Some(json!({
            "name": a.name, "backend": format!("{:?}", a.backend), "driver": a.driver, "driver_info": a.driver_info,
            "device_type": format!("{:?}", a.device_type),
        }));
    }
    if shared.first_whole.is_none() && shared.renders.len() > 1 && pipelines.waiting_pipelines().next().is_none() {
        shared.first_whole = Some(now);
        eprintln!("bevy: first whole frame at {:.0} ms", ms(now - shared.clock.process_start));
    }
}

fn render_end(timeline: Res<Timeline>) {
    let mut shared = timeline.0.lock().unwrap();
    if let Some(frame) = shared.renders.last_mut() {
        frame.end = Some(Instant::now());
    }
}
