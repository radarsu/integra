//! The lit arena's Bevy entry (0.20, the cube arena's pin): the town as Bevy draws a glTF-like
//! scene, one entity an instance (`Mesh3d` + `MeshMaterial3d<StandardMaterial>`: Bevy batches
//! and instances them itself), the maps as `Image`s with their mip chains (made here, box
//! filtered: Bevy makes none), Vulkan as integra picks on this computer.
//!
//! Matched to the scene: an HDR camera (float target and a tone mapping pass, as integra draws)
//! with 4× MSAA, AgX at the scene's EV100, the sun with 4 cascades of 2048 texels over 150 m, the
//! sky as `GlobalAmbientLight` (its radiance) and the clear colour, `DistanceFog` exponential at
//! the scene's density, the first `--lights` lamps as `PointLight`s without shadows.
//!
//! Per measured frame: `interval_ms` (present to present, timed in the render app), `main_ms`
//! (the main world's update, wall), `render_ms` (the render app's frame, wall: extraction,
//! preparing, encoding, presenting), `cpu_ms` (the larger of the two: the pipelined frame's
//! critical CPU path, waits included), `process_cpu_ms` (every thread of the process, present to
//! present), and `gpu_ms` (the render diagnostics' top-level GPU spans, summed).

use std::sync::{Arc, Mutex};
use std::time::Instant;

use bevy::app::MainScheduleOrder;
use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::{CascadeShadowConfigBuilder, DirectionalLightShadowMap};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy::render::diagnostic::RenderDiagnosticsPlugin;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::renderer::RenderAdapterInfo;
use bevy::render::settings::{Backends, WgpuSettings};
use bevy::camera::Hdr;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy::render::{Render, RenderApp, RenderPlugin, RenderSystems};
use bevy::window::{PresentMode, WindowPosition, WindowResolution};
use bevy::winit::{UpdateMode, WinitSettings};
use integra_lit_arena::bench::{Args, Plan, Recorder, cpu, machine, ms, shot_name, write_report};
use integra_lit_arena::scene::{Scene, mip_chain};
use serde_json::{Value, json};

fn main() {
    let process_start = Instant::now();
    let args = Args::parse();
    let scene = Scene::load(&args.scene);
    let plan = Plan::new(&args, scene.desc.camera.path.len(), &scene.desc.camera.shots);
    let d = &scene.desc;
    let k = d.exposure();
    let sky = LinearRgba::rgb(d.sky.color[0], d.sky.color[1], d.sky.color[2]);
    let window = Window {
        title: "lit-arena bevy".into(),
        resolution: WindowResolution::new(d.width, d.height).with_scale_factor_override(1.0),
        position: WindowPosition::At(IVec2::ZERO),
        present_mode: PresentMode::AutoNoVsync,
        resizable: false,
        decorations: false,
        visible: args.visible,
        ..default()
    };
    let shared = Timeline(Arc::new(Mutex::new(Shared {
        presents: Vec::new(),
        cycles_per_ms: cpu::cycles_per_second(100) / 1000.0,
        adapter: None,
        whole: None,
        render_start: None,
    })));
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(window), ..default() }).set(RenderPlugin {
        render_creation: WgpuSettings { backends: Some(Backends::VULKAN), ..default() }.into(),
        ..default()
    }))
    .add_plugins(RenderDiagnosticsPlugin)
    .insert_resource(WinitSettings { focused_mode: UpdateMode::Continuous, unfocused_mode: UpdateMode::Continuous })
    .insert_resource(ClearColor(Color::LinearRgba(sky * (d.sky.nits * k))))
    .insert_resource(GlobalAmbientLight { color: Color::LinearRgba(sky), brightness: d.sky.nits, ..default() })
    .insert_resource(DirectionalLightShadowMap { size: d.shadows.resolution as usize })
    .insert_resource(Run {
        plan,
        k: 0,
        started: None,
        main_start: None,
        recorder: Recorder::default(),
        gpu_seen: None,
        shots_asked: 0,
        shots_saved: Arc::new(Mutex::new(0)),
        load_ms: ms(process_start.elapsed()),
        process_start,
        lights: args.lights.min(d.lights.len()),
        args_config: args.config.clone(),
        shots: args.shots.clone(),
        out: args.out.clone(),
    })
    .insert_resource(Town(scene))
    .insert_resource(shared.clone());
    app.init_schedule(MainStart);
    app.init_schedule(MainEnd);
    {
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_before(First, MainStart);
        order.insert_after(Last, MainEnd);
    }
    app.add_systems(Startup, setup)
        .add_systems(MainStart, begin_main)
        .add_systems(Update, move_camera)
        .add_systems(Last, (gpu_times, shoot))
        .add_systems(MainEnd, end_main);
    let render = app.sub_app_mut(RenderApp);
    render.insert_resource(shared);
    render
        .add_systems(Render, render_begin.before(RenderSystems::ExtractCommands))
        .add_systems(Render, render_presented.after(RenderSystems::Render).before(RenderSystems::Cleanup));
    app.run();
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MainStart;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct MainEnd;

#[derive(Resource)]
struct Town(Scene);

#[derive(Resource, Clone)]
struct Timeline(Arc<Mutex<Shared>>);

struct Shared {
    /// Each presented frame: when its render began, when it was presented, the process's cycles then.
    presents: Vec<(Instant, Instant, u64)>,
    cycles_per_ms: f64,
    adapter: Option<Value>,
    /// The first present with no pipeline left to compile.
    whole: Option<Instant>,
    render_start: Option<Instant>,
}

#[derive(Resource)]
struct Run {
    plan: Plan,
    /// Rendered frames since the picture was first whole.
    k: usize,
    /// The main frame `k` = 0 began at, and how many presents had come by then.
    started: Option<(Instant, usize)>,
    main_start: Option<Instant>,
    recorder: Recorder,
    gpu_seen: Option<Instant>,
    shots_asked: usize,
    shots_saved: Arc<Mutex<usize>>,
    load_ms: f64,
    process_start: Instant,
    lights: usize,
    args_config: String,
    shots: Option<std::path::PathBuf>,
    out: Option<std::path::PathBuf>,
}

fn image(maps: &integra_lit_arena::scene::Maps, rgba: &[u8], srgb: bool, anisotropy: u16) -> Image {
    let levels = mip_chain(maps.size, rgba, srgb);
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let mut image = Image::new(
        Extent3d { width: maps.size, height: maps.size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        levels[0].clone(),
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = levels.len() as u32;
    image.data = Some(levels.concat());
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: anisotropy,
        ..default()
    });
    image
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    town: Res<Town>,
    run: Res<Run>,
) {
    let scene = &town.0;
    let d = &scene.desc;
    let aniso = d.anisotropy as u16;
    let mut look = Vec::new();
    for (mesh, maps) in scene.meshes.iter().zip(&scene.maps) {
        let m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, mesh.positions.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, mesh.normals.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, mesh.uvs.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, mesh.tangents.clone())
            .with_inserted_indices(Indices::U32(mesh.indices.clone()));
        let orm = images.add(image(maps, &maps.orm, false, aniso));
        let material = StandardMaterial {
            base_color_texture: Some(images.add(image(maps, &maps.base, true, aniso))),
            normal_map_texture: Some(images.add(image(maps, &maps.normal, false, aniso))),
            metallic_roughness_texture: Some(orm.clone()),
            occlusion_texture: Some(orm),
            perceptual_roughness: 1.0,
            metallic: 1.0,
            ..default()
        };
        look.push((meshes.add(m), materials.add(material)));
    }
    for i in &d.instances {
        let (mesh, material) = &look[i.mesh];
        commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform {
                translation: Vec3::from(i.position),
                rotation: Quat::from_rotation_y(i.yaw),
                scale: Vec3::splat(i.scale),
            },
        ));
    }
    let view = d.camera.path[0];
    let fog = LinearRgba::rgb(d.sky.color[0], d.sky.color[1], d.sky.color[2]) * (d.sky.nits * d.exposure());
    commands.spawn((
        Camera3d::default(),
        Hdr,
        Msaa::Sample4,
        Tonemapping::AgX,
        bevy::camera::Exposure { ev100: d.exposure_ev100 },
        Projection::Perspective(PerspectiveProjection {
            fov: d.camera.fov_y_deg.to_radians(),
            near: d.camera.near,
            far: d.camera.far,
            aspect_ratio: d.width as f32 / d.height as f32,
            ..default()
        }),
        Transform::from_translation(Vec3::from(view.eye)).looking_at(Vec3::from(view.target), Vec3::Y),
        DistanceFog {
            color: Color::LinearRgba(fog),
            directional_light_color: Color::NONE,
            directional_light_exponent: 1.0,
            falloff: FogFalloff::Exponential { density: d.fog_density },
        },
    ));
    let [r, g, b] = d.sun.color;
    commands.spawn((
        DirectionalLight {
            illuminance: d.sun.lux,
            color: Color::LinearRgba(LinearRgba::rgb(r, g, b)),
            shadow_maps_enabled: true,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: d.shadows.cascades as usize,
            maximum_distance: d.shadows.distance,
            ..default()
        }
        .build(),
        Transform::default().looking_to(Vec3::from(d.sun.direction), Vec3::Y),
    ));
    for l in &d.lights[..run.lights] {
        let [r, g, b] = l.color;
        commands.spawn((
            PointLight {
                intensity: l.lumens,
                range: l.radius,
                color: Color::LinearRgba(LinearRgba::rgb(r, g, b)),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_translation(Vec3::from(l.position)),
        ));
    }
}

fn begin_main(mut run: ResMut<Run>, timeline: Res<Timeline>) {
    let now = Instant::now();
    run.main_start = Some(now);
    if run.started.is_none() {
        let shared = timeline.0.lock().unwrap();
        // The path starts a second after the picture is first whole (every pipeline compiled).
        if shared.whole.is_some_and(|w| now.duration_since(w).as_secs_f64() > 1.0) {
            let presents = shared.presents.len();
            drop(shared);
            run.started = Some((now, presents));
            eprintln!("bevy: path starts at {:.0} ms", ms(now - run.process_start));
        }
    }
}

fn move_camera(run: Res<Run>, town: Res<Town>, mut camera: Query<&mut Transform, With<Camera3d>>) {
    let view = town.0.desc.camera.path[run.plan.view(run.k)];
    for mut transform in &mut camera {
        *transform = Transform::from_translation(Vec3::from(view.eye)).looking_at(Vec3::from(view.target), Vec3::Y);
    }
}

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
    // GPU times come back a few frames late: those of the measured loop, give or take the lag.
    let lag = 3;
    if run.started.is_none() || !run.plan.measuring(run.k.saturating_sub(lag)) || run.k < lag {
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

fn shoot(mut commands: Commands, mut run: ResMut<Run>) {
    let (Some(dir), Some(_)) = (run.shots.clone(), run.started) else { return };
    let Some(j) = run.plan.shot(run.k) else { return };
    let frame = run.plan.view(run.k);
    let path = dir.join(shot_name("bevy", &run.args_config, run.lights, frame));
    run.shots_asked += 1;
    let saved = run.shots_saved.clone();
    eprintln!("bevy: still {j} (path frame {frame}) into {}", path.display());
    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path)).observe(
        move |_: On<ScreenshotCaptured>| {
            *saved.lock().unwrap() += 1;
        },
    );
}

fn end_main(mut run: ResMut<Run>, timeline: Res<Timeline>, mut exit: MessageWriter<AppExit>) {
    let now = Instant::now();
    let Some((_, presents_at_start)) = run.started else { return };
    if run.plan.measuring(run.k)
        && let Some(start) = run.main_start
    {
        run.recorder.frame("main_ms", ms(now - start));
    }
    run.k += 1;
    if !run.plan.done(run.k) {
        return;
    }
    if run.shots.is_some() {
        if *run.shots_saved.lock().unwrap() >= run.shots_asked {
            exit.write(AppExit::Success);
        }
        return;
    }
    // Wait for the last measured frame's present (pipelined: a frame behind).
    let shared = timeline.0.lock().unwrap();
    let (from, to) = (presents_at_start + run.plan.warmup, presents_at_start + run.plan.warmup + run.plan.path_frames);
    if shared.presents.len() < to + 1 {
        return;
    }
    let mut recorder = std::mem::take(&mut run.recorder);
    let main = recorder.columns.remove("main_ms").unwrap_or_default();
    for (n, pair) in shared.presents[from..to + 1].windows(2).enumerate() {
        let ((_, before, cycles0), (start, presented, cycles1)) = (pair[0], pair[1]);
        let render = ms(presented - start);
        recorder.frame("interval_ms", ms(presented - before));
        recorder.frame("render_ms", render);
        recorder.frame("process_cpu_ms", (cycles1 - cycles0) as f64 / shared.cycles_per_ms);
        let m = main.get(n).copied().unwrap_or(0.0);
        recorder.frame("main_ms", m);
        recorder.frame("cpu_ms", m.max(render));
    }
    let report = json!({
        "engine": "bevy",
        "config": run.args_config,
        "lights": run.lights,
        "adapter": shared.adapter,
        "machine": machine(),
        "load_ms": run.load_ms,
        "path_frames": run.plan.path_frames,
        "warmup_frames": run.plan.warmup,
        "recorded": recorder.json(),
    });
    drop(shared);
    write_report(run.out.as_deref(), &report);
    exit.write(AppExit::Success);
}

fn render_begin(timeline: Res<Timeline>) {
    timeline.0.lock().unwrap().render_start = Some(Instant::now());
}

fn render_presented(
    timeline: Res<Timeline>,
    pipelines: Res<bevy::render::render_resource::PipelineCache>,
    adapter: Res<RenderAdapterInfo>,
) {
    let now = Instant::now();
    let cycles = cpu::process_cycles();
    let mut shared = timeline.0.lock().unwrap();
    let start = shared.render_start.unwrap_or(now);
    shared.presents.push((start, now, cycles));
    if shared.adapter.is_none() {
        let a: &bevy::render::render_resource::WgpuAdapterInfo = &adapter;
        shared.adapter = Some(json!({
            "name": a.name, "backend": format!("{:?}", a.backend), "driver": a.driver, "driver_info": a.driver_info,
        }));
    }
    if shared.whole.is_none() && shared.presents.len() > 1 && pipelines.waiting_pipelines().next().is_none() {
        shared.whole = Some(now);
    }
}
