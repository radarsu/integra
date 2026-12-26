//! One lit triangle through the whole renderer: what its uniform blocks held, then its picture.
use super::*;

pub const SIZE: u32 = 64;

pub fn run(directory: &str) {
    let settings = Settings {
        shadows: false, contact_shadows: false, ambient_occlusion: false, occlusion_culling: false, probes: false,
        bloom: false, image_samples: 1, volumetrics: Volumetrics::Off, auto_exposure: false, lights: 0,
        hero_shadows: 0, reflections: Reflections::Off, clouds: CloudDetail::Off, weather: 0.0, strands: 0.0,
        distortion: false, vfx_volumes: VolumeDetail::Off, bounce: ScreenDetail::Off,
        surface_reflections: ScreenDetail::Off, environment: false, gpu_timing: false, ..Settings::default()
    };
    let mut renderer = pollster::block_on(Renderer::headless(SIZE, SIZE, settings)).expect("a device");
    renderer.capture_errors();
    eprintln!("{:?} on {}", renderer.tier(), renderer.adapter_name());
    let vertices: Vec<MeshVertex> = [[-1.2, 0.1, 0.3], [1.3, -0.2, 0.0], [0.1, 1.6, -0.4]]
        .into_iter()
        .zip([[0.7, 0.3, 0.2], [0.2, 0.6, 0.3], [0.2, 0.3, 0.8]])
        .map(|(p, color)| MeshVertex::new(p, [0.1, 0.2, 0.97], color))
        .collect();
    let mesh = renderer.upload_mesh(&vertices, &[0, 1, 2], Shading::Plain);
    let (s, c) = 0.3f32.sin_cos();
    let transform = [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let instances = [MeshInstance { transform, color: [1.0, 0.9, 0.8, 0.4] }];
    let camera = Camera { eye: [0.4, 1.4, 3.0], target: [0.0, 0.6, 0.0], fov_y: 0.8, near: 0.1, far: 50.0, up: Camera::UP };
    let frame = Frame { meshes: &[MeshBatch::Transient { mesh, instances: &instances }], ..vfx_frame(camera) };
    renderer.draw(&frame).expect("drawn");
    let picture = renderer.read_image().expect("read");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    let mut bytes = renderer.view_buffer.bytes[..size_of::<gpu::ViewUniform>()].to_vec();
    bytes.extend_from_slice(&renderer.scene_buffer.bytes);
    bytes.extend_from_slice(&renderer.post_buffer.bytes);
    println!("view {} scene {} post {} picture {}", size_of::<gpu::ViewUniform>(), renderer.scene_buffer.bytes.len(),
        renderer.post_buffer.bytes.len(), picture.len());
    bytes.extend_from_slice(&picture);
    std::fs::write(format!("{directory}/triangle.bin"), &bytes).unwrap();
    let file = std::fs::File::create(format!("{directory}/triangle.png")).unwrap();
    let mut png = png::Encoder::new(file, SIZE, SIZE);
    png.set_color(png::ColorType::Rgba);
    png.write_header().and_then(|mut w| w.write_image_data(&picture)).unwrap();
    println!("clear surface {}", bytemuck::pod_read_unaligned::<gpu::SceneUniform>(&renderer.scene_buffer.bytes).clear_surface());
}

/// An empty frame in the studio's light.
pub fn vfx_frame(camera: Camera) -> Frame<'static> {
    Frame {
        camera, meshes: &[], blades: Blades::NONE, boxes: &[], box_sets: &[], spheres: &[], models: &[],
        particles: &[], guides: Guides::NONE, effects: Effects::NONE, vfx: Vfx::NONE, lighting: Lighting::studio(),
        outlines: false, ui: None, time: 0.0, wind: [0.0; 2], speed: Speed::NONE, engulf: Engulf::NONE,
        slow: Slow::NONE, impacts: [ImpactPulse::NONE; 2], edge: EdgePulse::NONE, weather: Weather::NONE,
        lens: Lens::default(), handover: Handover::NONE, clearing: Clearing::NONE, tags: Tags::NONE,
    }
}
