//! GPU regression checks for visibility preparation and bloom's actual sampled kernel.
//!
//! The fixtures the checks share are here; the checks, by topic, in `regression/`.

use super::*;

mod ask;
mod clouds;
mod ground;
mod inset;
mod kept;
mod lobes;
mod materials;
mod meshes;
mod occlusion;
mod passes;
mod relief;
mod restore;
mod settings;
mod shadows;
mod skinning;
mod steady;
mod tags;
mod temporal;
mod trails;
mod vertices;
mod wind;
mod written;

fn renderer(size: u32) -> Option<Renderer> {
    let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
    match pollster::block_on(Renderer::headless(size, size, settings)) {
        Ok(renderer) => Some(renderer),
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

fn frame(models: &[ModelInstance]) -> Frame<'_> {
    Frame {
        vfx: crate::Vfx::NONE,
        camera: Camera {
            eye: [0.0, 1.0, 5.0],
            target: [0.0, 1.0, 0.0],
            fov_y: 1.0,
            near: 0.1,
            far: 50.0,
            up: Camera::UP,
        },
        models,
        boxes: &[],
        box_sets: &[],
        spheres: &[],
        meshes: &[],
        blades: Blades::NONE,
        particles: &[],
        effects: Effects::NONE,
        guides: Guides::NONE,
        lighting: Lighting::default(),
        outlines: false,
        ui: None,
        time: 0.0,
        wind: [0.0; 2],
        speed: Speed::NONE,
        engulf: Engulf::NONE,
        slow: Slow::NONE,
        impacts: [ImpactPulse::NONE; 2],
        edge: EdgePulse::NONE,
        weather: Weather::NONE,
        lens: crate::Lens::PLAY,
        clearing: crate::Clearing::NONE,
        tags: crate::Tags::NONE,
        handover: crate::Handover::NONE,
    }
}

/// The passes the last frame drew, in order, but the atmosphere's own (its tables, on `High`), which is
/// the lighting's and no setting's.
fn passes_but_the_air(renderer: &Renderer) -> Vec<&'static str> {
    let passes: Vec<_> = renderer.frame_stats().passes.iter().map(|p| p.pass).collect();
    assert_eq!(passes.first() == Some(&"air"), renderer.tier() >= Tier::High, "{passes:?}");
    passes.into_iter().filter(|&p| p != "air").collect()
}

/// Every optional feature switched off (the cheapest settings there are).
fn all_off(settings: Settings) -> Settings {
    Settings {
        msaa: false,
        shadows: false,
        contact_shadows: false,
        soft_shadows: false,
        ambient_occlusion: false,
        bounce: ScreenDetail::Off,
        surface_reflections: ScreenDetail::Off,
        environment: false,
        surface_detail: false,
        motion_blur: 0.0,
        grain: 0.0,
        occlusion_culling: false,
        probes: false,
        bloom: false,
        volumetrics: Volumetrics::Off,
        sharpen: 0.0,
        auto_exposure: false,
        hero_shadows: 0,
        reflections: Reflections::Off,
        clouds: CloudDetail::Off,
        weather: 0.0,
        strands: 0.0,
        gpu_timing: false,
        compute_skinning: false,
        cloud_reuse: false,
        packed_vertices: false,
        distortion: false,
        vfx_volumes: VolumeDetail::Off,
        ..settings
    }
}

/// `settings` with every frame drawn from its own scene alone: nothing reflected or bounced out of
/// the picture before it, no map of the sky gone round over frames.
fn on_its_own(settings: Settings) -> Settings {
    Settings { bounce: ScreenDetail::Off, surface_reflections: ScreenDetail::Off, environment: false, ..settings }
}

fn mean_difference(a: &[u8], b: &[u8]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs()).sum::<f32>() / a.len() as f32
}

fn mean(image: &[u8]) -> f32 {
    image.chunks(4).map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0).sum::<f32>() / (image.len() / 4) as f32
}

fn boxes() -> [Instance; 2] {
    [
        Instance::new([0.0, 0.0, 0.0], [3.0, 0.1, 3.0], [0.5, 0.5, 0.45]),
        Instance::new([0.0, 1.0, 0.0], [0.5, 0.5, 0.5], [0.8, 0.35, 0.2]),
    ]
}

/// `images` written as PNGs into the directory the environment's `variable` names, if it does.
pub(crate) fn write_images(variable: &str, images: &[(&str, &[u8])], width: u32, height: u32) {
    let Ok(directory) = std::env::var(variable) else { return };
    for (name, image) in images {
        let file = std::fs::File::create(format!("{directory}/{name}.png")).unwrap();
        let mut png = png::Encoder::new(file, width, height);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header().unwrap().write_image_data(image).unwrap();
    }
}

/// The difference of two images, scaled up by `gain` so it shows, opaque.
fn difference_image(a: &[u8], b: &[u8], gain: f32) -> Vec<u8> {
    a.chunks(4)
        .zip(b.chunks(4))
        .flat_map(|(p, q)| {
            let d = |c: usize| (p[c].abs_diff(q[c]) as f32 * gain).min(255.0) as u8;
            [d(0), d(1), d(2), 255]
        })
        .collect()
}

/// How much detail a picture holds at the scale of a few millimetres: the mean absolute
/// Laplacian of its luminance (sRGB values), sampled every two pixels, over its mean; the middle
/// three quarters of it only.
fn fine_detail(rgba: &[u8], size: usize) -> f32 {
    let half = size / 2;
    let luma = |x: usize, y: usize| {
        let mut sum = 0.0;
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let i = ((y * 2 + dy) * size + x * 2 + dx) * 4;
            sum += 0.2126 * rgba[i] as f32 + 0.7152 * rgba[i + 1] as f32 + 0.0722 * rgba[i + 2] as f32;
        }
        sum * 0.25
    };
    let (lo, hi) = (half / 8, half - half / 8);
    let (mut edges, mut light) = (0.0, 0.0);
    for y in lo..hi {
        for x in lo..hi {
            let c = luma(x, y);
            edges += (4.0 * c - luma(x - 1, y) - luma(x + 1, y) - luma(x, y - 1) - luma(x, y + 1)).abs();
            light += c;
        }
    }
    edges / light.max(1.0)
}

/// A building's upright face at z = 0, 6 m wide and 6 m tall from y = -1.5, dressed as `built`
/// says, its arrises far off the picture.
fn built_quad(built: &Built) -> (Vec<BuiltVertex>, Vec<u32>) {
    let corners = [[-3.0f32, -1.5f32], [3.0, -1.5], [3.0, 4.5], [-3.0, 4.5]];
    let vertices = corners
        .iter()
        .map(|&[x, y]| {
            let (u, rise) = (x, y + 1.5);
            built.vertex([x, y, 0.0], [0.0, 0.0, 1.0], [0.3, 0.3, 0.3], u, rise, 6.0, [u + 3.0, 3.0 - u])
        })
        .collect();
    (vertices, vec![0u32, 1, 2, 0, 2, 3])
}

/// A unit cube as a static mesh.
fn cube_mesh(renderer: &mut Renderer, shading: Shading) -> MeshId {
    let data = mesh::cube();
    let vertices: Vec<MeshVertex> =
        data.vertices.iter().map(|v| MeshVertex::new(v.position, v.normal, [0.6, 0.55, 0.5])).collect();
    let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
    renderer.upload_mesh(&vertices, &indices, shading)
}

fn placed(x: f32, y: f32, z: f32) -> MeshInstance {
    let mut transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    transform[3][..3].copy_from_slice(&[x, y, z]);
    MeshInstance { transform, color: [1.0, 1.0, 1.0, 0.0] }
}

/// A model shaped like a ball (for what moves in the shadow maps).
fn ball(renderer: &mut Renderer) -> ModelId {
    let recipe = r##"{ "name": "ball", "resolution": 0.04,
        "bones": [ { "name": "hips", "at": [0, 1, 0] } ],
        "materials": { "skin": { "color": "#9a9a9a", "roughness": 0.7 } },
        "parts": [ { "name": "ball", "bone": "hips", "material": "skin",
                     "shape": { "sphere": { "c": [0, 0, 0], "r": 0.4 } } } ] }"##;
    let read = |p: &str| (p == "ball.json").then(|| recipe.to_string());
    let baked = integra_model::bake(&integra_model::load("ball.json", &read).expect("recipe")).expect("bakes");
    renderer.upload_model(&baked)
}
