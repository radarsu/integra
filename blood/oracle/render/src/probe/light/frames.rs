//! Whole small frames that show what light and air draw, one feature a shot: `light_<shot>.bin` is each frame's camera
//! (the first view), then the last frame's other views, its scene's and its composite's blocks, and its picture.
use super::*;

pub const SIZE: [u32; 2] = [80, 48];

/// Everything that takes a pass of its own off.
fn plain() -> Settings {
    Settings {
        shadows: false, contact_shadows: false, ambient_occlusion: false, occlusion_culling: false, probes: false,
        bloom: false, image_samples: 1, volumetrics: Volumetrics::Off, auto_exposure: false, lights: 0,
        hero_shadows: 0, reflections: Reflections::Off, clouds: CloudDetail::Off, weather: 0.0, strands: 0.0,
        distortion: false, vfx_volumes: VolumeDetail::Off, bounce: ScreenDetail::Off,
        surface_reflections: ScreenDetail::Off, environment: false, gpu_timing: false, shadow_resolution: 512,
        shadow_distance: 60.0, ..Settings::default()
    }
}

/// A ground with some boxes on it: a pillar, a roof on four posts, two crates.
pub fn yard() -> (Vec<MeshVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    sheet(&mut vertices, &mut indices, [-20.0, 0.0, -20.0], 5.0, 8, |x, z| {
        let k = ((x + z) % 3) as f32;
        ([0.25 + 0.05 * k, 0.3, 0.2 + 0.04 * k], [0.0; 3])
    });
    let boxes: [([f32; 3], [f32; 3], [f32; 3]); 9] = [
        ([-2.0, 1.5, -1.0], [0.4, 1.5, 0.4], [0.7, 0.3, 0.2]),
        ([2.0, 2.5, -2.0], [1.6, 0.1, 1.6], [0.6, 0.5, 0.35]),
        ([0.6, 1.2, -0.6], [0.1, 1.2, 0.1], [0.4, 0.3, 0.2]),
        ([3.4, 1.2, -0.6], [0.1, 1.2, 0.1], [0.4, 0.3, 0.2]),
        ([0.6, 1.2, -3.4], [0.1, 1.2, 0.1], [0.4, 0.3, 0.2]),
        ([3.4, 1.2, -3.4], [0.1, 1.2, 0.1], [0.4, 0.3, 0.2]),
        ([2.0, 0.4, -2.0], [0.4, 0.4, 0.4], [0.2, 0.4, 0.7]),
        ([-0.6, 0.25, 1.4], [0.25, 0.25, 0.25], [0.8, 0.8, 0.75]),
        ([-7.0, 2.0, -9.0], [1.5, 2.0, 1.5], [0.5, 0.45, 0.4]),
    ];
    for (at, half, color) in boxes {
        for axis in 0..3 {
            for sign in [-1.0f32, 1.0] {
                let first = vertices.len() as u32;
                let mut normal = [0.0; 3];
                normal[axis] = sign;
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                for [a, b] in [[-1.0f32, -1.0f32], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]] {
                    let mut p = at;
                    p[axis] += sign * half[axis];
                    p[u] += a * sign * half[u];
                    p[v] += b * half[v];
                    vertices.push(MeshVertex::new(p, normal, color));
                }
                indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
            }
        }
    }
    (vertices, indices)
}

/// `n` by `n` level squares of `cell` metres from the corner `at`; `of` gives a grid point's colour and parameters.
fn sheet(
    vertices: &mut Vec<MeshVertex>, indices: &mut Vec<u32>, at: [f32; 3], cell: f32, n: u32,
    of: impl Fn(u32, u32) -> ([f32; 3], [f32; 3]),
) {
    let first = vertices.len() as u32;
    for z in 0..=n {
        for x in 0..=n {
            let (color, params) = of(x, z);
            let p = [at[0] + x as f32 * cell, at[1], at[2] + z as f32 * cell];
            vertices.push(MeshVertex { params, ..MeshVertex::new(p, [0.0, 1.0, 0.0], color) });
        }
    }
    for z in 0..n {
        for x in 0..n {
            let i = first + z * (n + 1) + x;
            indices.extend([i, i + n + 1, i + 1, i + 1, i + n + 1, i + n + 2]);
        }
    }
}

/// A pool beside the pillar, shallow at its near edge.
fn pool() -> (Vec<MeshVertex>, Vec<u32>) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    sheet(&mut vertices, &mut indices, [-6.0, 0.12, -6.0], 1.5, 6, |_, z| {
        ([0.05, 0.16, 0.15], [1.2 - z as f32 * 0.22, 0.0, 0.0])
    });
    (vertices, indices)
}

/// Rolling ground, and the samples of it.
fn land() -> (Vec<MeshVertex>, Vec<u32>, crate::Land) {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    sheet(&mut vertices, &mut indices, [-18.0, 0.0, -18.0], 0.75, 48, |x, z| {
        let (rock, soil) = (((x + z) % 7) as f32 * 0.07, ((x * 3 + z) % 5) as f32 * 0.1);
        ([0.3 + 0.02 * ((x * 7 + z * 3) % 5) as f32, 0.32, 0.2], [rock, soil, 1.0 - rock - soil])
    });
    for (i, v) in vertices.iter_mut().enumerate() {
        let (u, w) = ((i % 49) as f32 - 24.0, (i / 49) as f32 - 24.0);
        v.position[1] = 0.003 * u * w;
        v.normal = integra_math::vec::normalize_or_zero([-0.004 * w, 1.0, -0.004 * u]);
    }
    let samples = vertices.iter().map(|v| crate::LandSample::new(v.position[1], v.normal, v.color, v.params)).collect();
    (vertices, indices, crate::Land { origin: [-18.0; 2], cell: 0.75, across: 49, deep: 49, samples })
}

/// A handful of surfels and probes round the roof.
pub fn probes(r: &mut Lcg) -> crate::ProbeSet {
    let surfels = (0..40)
        .map(|k| crate::Surfel {
            albedo: [r.unit(), r.unit(), r.unit()],
            normal: integra_math::vec::normalize_or_zero([r.signed(), r.unit(), r.signed()]), open: r.unit(),
            sun: r.next(), lamp: [r.unit() * 0.2, 0.1, 0.0], always: [0.0, 0.0, r.unit() * 0.1],
            probe: if k % 3 == 0 { crate::Surfel::ALONE } else { r.next() >> 26 }, fill: if k % 5 == 0 { 0.2 } else { 0.0 },
        })
        .collect();
    let probes = (0..64)
        .map(|k| crate::Probe {
            cell: [k % 4 - 1, k / 16, (k / 4) % 4 - 3],
            rays: std::array::from_fn(|_| {
                let v = r.next() >> 25;
                if v < 40 { v as u16 } else { crate::indirect::SKY }
            }),
        })
        .collect();
    let fills = (0..16).map(|k| ([k % 4 - 1, -1, k / 4 - 3], k as u32)).collect();
    // A wall between every other pair, at another place in each.
    let walls = (0..64)
        .filter(|k| k % 2 == 0)
        .map(|k| crate::ProbeWalls {
            cell: [k % 4 - 1, k / 16, (k / 4) % 4 - 3],
            at: [0, 1, 2].map(|axis| ((k * 37 + axis * 53) % 128) as u8),
        })
        .collect();
    crate::ProbeSet { surfels, probes, fills, walls }
}

pub struct Shot {
    settings: Settings,
    lighting: Lighting,
    eye: [f32; 3],
    /// Where it looks from there.
    to: [f32; 3],
    /// How far the eye moves, and turns, a frame.
    step: [f32; 3],
    turn: [f32; 3],
    frames: u32,
    weather: Weather,
    lens: Lens,
    water: bool,
    points: Vec<PointLight>,
    lamps: Vec<Lamp>,
    veil: Option<crate::Veil>,
    fog: Vec<crate::FogBlob>,
    probes: Option<crate::ProbeSet>,
    panorama: Option<Vec<u32>>,
    land: bool,
    burnt: Vec<u8>,
}

fn day(sun: [f32; 2], moon: [f32; 2]) -> Outdoors {
    let of = |b: [f32; 2]| Bearing { elevation: b[0], azimuth: b[1] };
    Outdoors::fair(Daytime { sun: of(sun), moon: of(moon), moon_light: 0.6 })
}

fn shot(name: &str) -> Shot {
    let base = plain();
    let studio = Lighting::studio();
    let fair = Lighting::outdoors(&day([28.0, 130.0], [-30.0, 40.0]));
    let of = Shot {
        settings: base, lighting: fair, eye: [1.0, 1.7, 6.0], to: [-0.1, -0.12, -1.0], step: [0.0; 3], turn: [0.0; 3],
        frames: 4, weather: Weather::NONE, lens: Lens::default(), water: false, points: vec![], lamps: vec![], veil: None,
        fog: vec![], probes: None, panorama: None, land: false,
        burnt: vec![],
    };
    match name {
        "sun" => Shot {
            settings: Settings {
                shadows: true, cascades: 3, volumetrics: Volumetrics::Half, clouds: CloudDetail::Flat, ..base
            },
            fog: vec![crate::FogBlob {
                centre: [-1.5, 0.8, 1.0], radius: 2.0, albedo: [0.8, 0.8, 0.9], density: 0.5, emission: [0.1, 0.02, 0.0],
                noise: 0.4,
            }],
            step: [0.002, 0.0, 0.0], ..of
        },
        "clouds" => {
            let mut o = day([14.0, 200.0], [30.0, 20.0]);
            o.clouds.coverage = 0.55;
            o.clouds.storm = Storm {
                centre: [900.0, -2600.0], base: 700.0, thickness: 900.0, reach: 1500.0, hole: 120.0, edge: 0.3,
                relief: 0.5, size: 500.0, albedo: [0.7, 0.72, 0.8], under: [0.3, 0.32, 0.4], spin: 0.2, rain: 0.4,
                above: [0.1; 3], heart: 0.5, sink: 0.2, heart_dark: 0.4, glows: Storm::NONE.glows,
            };
            Shot {
                settings: Settings { clouds: CloudDetail::Marched, ..base }, lighting: Lighting::outdoors(&o),
                to: [0.1, 0.3, -1.0], turn: [0.004, 0.0, 0.0], frames: 6, ..of
            }
        }
        "lamps" => {
            let mut r = Lcg(77);
            let mut light = |spread: f32| PointLight {
                position: [r.signed() * spread, 0.4 + r.unit() * 2.5, r.signed() * spread], radius: 1.5 + r.unit() * 6.0,
                color: [0.4 + 0.6 * r.unit(), 0.3 + 0.5 * r.unit(), 0.2 + 0.4 * r.unit()], intensity: 0.4 + r.unit() * 2.0,
            };
            let points = (0..40).map(|_| light(12.0)).collect();
            let lamps = (0..10)
                .map(|k| Lamp {
                    light: light(4.0),
                    cone: (k % 3 == 0).then(|| Cone { direction: [0.2, -1.0, 0.1], inner: 0.4, outer: 0.9 }),
                    shape: if k % 2 == 0 { LampShape::Bare } else { LampShape::Paper }, flicker: 0.2 * (k % 4) as f32,
                    seed: k, shadow: k < 6,
                })
                .collect();
            Shot {
                settings: Settings { lights: 256, shadows: true, hero_shadows: 4, ..base },
                lighting: Lighting::outdoors(&day([-18.0, 300.0], [35.0, 60.0])), points, lamps, ..of
            }
        }
        "room" => Shot {
            settings: Settings { probes: true, ..base }, probes: Some(probes(&mut Lcg(31))), ..of
        },
        "water" => Shot {
            settings: Settings { shadows: true, cascades: 2, reflections: Reflections::Full, ..base }, water: true,
            step: [0.0, 0.0, -0.05], ..of
        },
        "storm" => {
            let mut lighting = studio;
            lighting.fog = Fog {
                haze: 0.002, density: 0.02, height: 0.5, falloff: 0.3, sun_glow: 0.4,
                deck: Deck { height: 0.8, relief: 0.6, size: 9.0, clear: [0.0, 0.0, 3.0] },
            };
            Shot {
                settings: Settings { weather: 1.0, ..base }, lighting,
                weather: Weather { rain: 0.7, snow: 0.4, wetness: 0.8, cover: 0.5, flash: 0.3 },
                veil: Some(crate::Veil { color: [0.5, 0.45, 0.4], density: 0.03 }),
                burnt: vec![90; 16 * 16 * 2], ..of
            }
        }
        "land" => Shot { land: true, step: [0.3, 0.0, -0.3], frames: 6, ..of },
        "lens" => {
            let mut lighting = fair;
            lighting.grade.bloom = 0.4;
            lighting.grade.night = 0.5;
            Shot {
                settings: Settings { bloom: true, auto_exposure: true, ..base }, lighting,
                lens: Lens { focus: Some(Focus { distance: 7.0, aperture: 0.25 }), ..Lens::default() },
                step: [0.1, 0.0, 0.0], ..of
            }
        }
        "temporal" => Shot {
            settings: Settings { temporal: true, render_scale: 0.67, sharpen: 0.0, bloom: true, ..base },
            step: [0.03, 0.0, 0.01], turn: [0.004, 0.001, 0.0], frames: 6, ..of
        },
        "panorama" => {
            let mut r = Lcg(5);
            let pixels = (0..32 * 16)
                .map(|i| {
                    let mantissa = |v: f32| (v * 511.0) as u32;
                    let up = 1.0 - (i / 32) as f32 / 16.0;
                    mantissa(up * r.unit()) | mantissa(up) << 9 | mantissa(1.0 - up) << 18 | 15 << 27
                })
                .collect();
            Shot { settings: Settings { clouds: CloudDetail::Marched, ..base }, panorama: Some(pixels), ..of }
        }
        "fallback" => {
            let mut r = Lcg(12);
            let points = points(&mut r, [0.0, 1.0, 0.0], 9.0, 30);
            Shot {
                settings: Settings {
                    shadows: true, cascades: 3, clouds: CloudDetail::Marched, lights: 8, weather: 1.0, bloom: true, ..base
                },
                weather: Weather { rain: 0.3, snow: 0.0, wetness: 0.5, cover: 0.0, flash: 0.0 }, points, ..of
            }
        }
        _ => unreachable!("{name}"),
    }
}

pub const SHOTS: [&str; 10] = ["sun", "land", "clouds", "lamps", "room", "water", "storm", "lens", "temporal", "panorama"];

pub fn run(directory: &str) {
    let fallback = std::env::var("INTEGRA_BACKEND").as_deref() == Ok("webgl");
    for name in if fallback { &["fallback"][..] } else { &SHOTS } {
        draw(directory, name, &shot(name));
    }
}

fn draw(directory: &str, name: &str, s: &Shot) {
    let [width, height] = SIZE;
    let mut renderer = pollster::block_on(Renderer::headless(width, height, s.settings)).expect("a device");
    renderer.capture_errors();
    let (vertices, indices) = yard();
    let yard = renderer.upload_mesh(&vertices, &indices, Shading::Plain);
    let (vertices, indices) = pool();
    let pool = renderer.upload_mesh(&vertices, &indices, Shading::Water);
    if let Some(set) = &s.probes {
        renderer.add_probes(set.clone());
    }
    if let Some(pixels) = &s.panorama {
        renderer.set_sky_panorama(32, 16, pixels).unwrap();
    }
    let (vertices, indices, ground) = land();
    let land = renderer.upload_mesh(&vertices, &indices, Shading::Ground);
    if s.land {
        let id = renderer.upload_land(ground);
        renderer.draw_land(id);
    }
    let here = [MeshInstance { transform: gpu::IDENTITY, color: [1.0; 4] }];
    let of_land = here.map(MeshInstance::of_land);
    let all = [MeshBatch::Transient { mesh: yard, instances: &here }, MeshBatch::Transient { mesh: pool, instances: &here }];
    let ground = [MeshBatch::Transient { mesh: land, instances: &of_land }];
    let meshes = if s.land { &ground[..] } else { &all[..1 + s.water as usize] };
    let each = size_of::<gpu::ViewUniform>();
    let mut bytes = Vec::new();
    for k in 0..s.frames {
        let along = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| a[i] + b[i] * k as f32);
        let eye = along(s.eye, s.step);
        let to = along(s.to, s.turn);
        let target = [0, 1, 2].map(|i| eye[i] + to[i] * 6.0);
        let camera = Camera { eye, target, fov_y: 0.9, near: 0.1, far: 300.0, up: Camera::UP };
        let burns = (!s.burnt.is_empty())
            .then(|| crate::Burns { origin: [-4.0, -4.0], cell: 0.5, size: 16, texels: &s.burnt });
        let frame = Frame {
            camera, meshes, blades: Blades::NONE, boxes: &[], box_sets: &[], spheres: &[],
            models: &[], particles: &[], guides: Guides::NONE,
            effects: Effects { lights: &s.points, lamps: &s.lamps, veil: s.veil, burns, ..Effects::NONE },
            vfx: Vfx { fog: &s.fog, ..Vfx::NONE }, lighting: s.lighting, outlines: false, ui: None,
            time: 3.0 + k as f32 * 0.05, wind: [1.5, 0.5], speed: Speed::NONE, engulf: Engulf::NONE, slow: Slow::NONE,
            impacts: [ImpactPulse::NONE; 2], edge: EdgePulse::NONE, weather: s.weather, lens: s.lens,
            handover: Handover::NONE, clearing: Clearing::NONE, tags: Tags::NONE,
        };
        renderer.draw(&frame).expect("drawn");
        bytes.extend_from_slice(&renderer.view_buffer.bytes[..each]);
    }
    for i in 1..VIEW_SLOTS as usize {
        let at = i * VIEW_STRIDE as usize;
        bytes.extend_from_slice(&renderer.view_buffer.bytes[at..at + each]);
    }
    bytes.extend_from_slice(&renderer.scene_buffer.bytes);
    bytes.extend_from_slice(&renderer.post_buffer.bytes);
    let picture = renderer.read_image().expect("read");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    bytes.extend_from_slice(&picture);
    std::fs::write(format!("{directory}/light_{name}.bin"), &bytes).unwrap();
    let file = std::fs::File::create(format!("{directory}/light_{name}.png")).unwrap();
    let mut png = png::Encoder::new(file, width, height);
    png.set_color(png::ColorType::Rgba);
    png.write_header().and_then(|mut w| w.write_image_data(&picture)).unwrap();
    println!("{name}: {:?}, {} bytes, clear {}", renderer.tier(), bytes.len(),
        bytemuck::pod_read_unaligned::<gpu::SceneUniform>(&renderer.scene_buffer.bytes).clear_surface());
}
