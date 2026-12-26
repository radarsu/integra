//! Ambient occlusion (`occlusion.wgsl`) against the truth: the same boxes with rays traced over every
//! pixel's hemisphere.

use super::*;

const SIDE: u32 = 512;
const RADIUS: f32 = 0.6;
/// The last share of the radius over which an occluder fades out (`FALLOFF` in occlusion.wgsl).
const FALLOFF: f32 = 0.6;

type V = [f32; 3];

fn add(a: V, b: V, k: f32) -> V {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: V) -> V {
    add([0.0; 3], a, 1.0 / dot(a, a).sqrt())
}

/// A courtyard: a floor and a wall, steps, thin posts, a rail, a shelf held out over the floor, a
/// block standing close by another.
fn courtyard() -> Vec<Instance> {
    let stone = [0.6, 0.6, 0.6];
    let mut boxes = vec![
        Instance::new([0.0, -0.1, 0.0], [8.0, 0.1, 8.0], stone),
        Instance::new([0.0, 1.5, -2.2], [8.0, 1.6, 0.2], stone),
        Instance::new([-1.6, 0.1, -1.7], [0.7, 0.1, 0.5], stone),
        Instance::new([-1.6, 0.3, -1.85], [0.7, 0.1, 0.3], stone),
        Instance::new([0.4, 0.9, -1.75], [0.7, 0.04, 0.25], stone),
        Instance::new([1.9, 0.35, -1.2], [0.35, 0.35, 0.35], stone),
        Instance::new([1.35, 0.2, -1.1], [0.12, 0.2, 0.3], stone),
        Instance::new([-0.2, 0.45, 0.4], [1.2, 0.02, 0.02], stone),
    ];
    boxes.extend((0..4).map(|i| Instance::new([-1.4 + i as f32 * 0.8, 0.25, 0.4], [0.03, 0.25, 0.03], stone)));
    boxes
}

/// The nearest face of `boxes` along `way` (a unit vector) from `from`: how far, and its normal.
fn nearest(boxes: &[Instance], from: V, way: V) -> Option<(f32, V)> {
    let mut found: Option<(f32, V)> = None;
    for b in boxes {
        let (mut enter, mut leave, mut axis) = (f32::MIN, f32::MAX, 0);
        for i in 0..3 {
            let inverse = 1.0 / way[i];
            let (a, z) = ((b.center[i] - b.half[i] - from[i]) * inverse, (b.center[i] + b.half[i] - from[i]) * inverse);
            if a.min(z) > enter {
                (enter, axis) = (a.min(z), i);
            }
            leave = leave.min(a.max(z));
        }
        if enter <= leave && enter > 1e-4 && found.is_none_or(|(t, _)| enter < t) {
            let mut n = [0.0; 3];
            n[axis] = -way[axis].signum();
            found = Some((enter, n));
        }
    }
    found
}

/// How much of the cosine-weighted hemisphere over `at` (normal `n`) is open within the radius,
/// occluders fading out over the last of it as the shader's do; `turn` in 0..1 turns the rays.
fn open_share(boxes: &[Instance], at: V, n: V, turn: f32) -> f32 {
    const RAYS: u32 = 192;
    let from = add(at, n, 1e-3);
    let side = unit(cross(n, if n[0].abs() < 0.5 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
    let up = cross(n, side);
    let shut: f32 = (0..RAYS)
        .map(|i| {
            let u = (i as f32 + 0.5) / RAYS as f32;
            let angle = std::f32::consts::TAU * (i as f32 * 0.618_034 + turn).fract();
            let r = u.sqrt();
            let way = add(add(add([0.0; 3], n, (1.0 - u).sqrt()), side, r * angle.cos()), up, r * angle.sin());
            nearest(boxes, from, way).map_or(0.0, |(t, _)| ((RADIUS - t) / (FALLOFF * RADIUS)).clamp(0.0, 1.0))
        })
        .sum();
    1.0 - shut / RAYS as f32
}

/// `texture` (four 16-bit floats a texel) read back.
fn read_halves(renderer: &Renderer, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let (width, height) = (texture.width(), texture.height());
    let row = (width * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = crate::readback::buffer(&renderer.device, "test readback", u64::from(row * height));
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        texture.size(),
    );
    renderer.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |mapped| mapped.expect("maps"));
    renderer.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("polls");
    let half = |bytes: &[u8]| {
        let bits = u16::from_le_bytes([bytes[0], bytes[1]]);
        let (sign, exponent, fraction) = (bits >> 15, i32::from(bits >> 10 & 31), f32::from(bits & 1023) / 1024.0);
        let size = match exponent {
            0 => fraction * 2.0f32.powi(-14),
            31 if fraction == 0.0 => f32::INFINITY,
            31 => f32::NAN,
            _ => (1.0 + fraction) * 2.0f32.powi(exponent - 15),
        };
        if sign == 1 { -size } else { size }
    };
    let mapped = buffer.get_mapped_range(..).expect("mapped");
    mapped
        .chunks_exact(row as usize)
        .flat_map(|r| r[..width as usize * 8].as_chunks::<8>().0.iter().map(|t| std::array::from_fn(|c| half(&t[2 * c..]))).collect::<Vec<_>>())
        .collect()
}

/// What the occlusion drawn is off by, against rays traced over the hemispheres.
struct Error {
    /// The mean of drawn less traced, its root mean square, and their correlation.
    bias: f32,
    rms: f32,
    alike: f32,
}

fn measure(boxes: &[Instance], camera: Camera, picture: &str) -> Option<Error> {
    let settings = Settings { ambient_occlusion: true, ..all_off(Settings::default()) };
    let mut renderer = match pollster::block_on(Renderer::headless(SIDE, SIDE, settings)) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("skipped: {error}");
            return None;
        }
    };
    let lighting = Lighting { occlusion_radius: RADIUS, ..Lighting::default() };
    let frame = Frame { camera, boxes, lighting, ..frame(&[]) };
    renderer.draw(&frame).expect("draws");
    renderer.draw(&frame).expect("draws");
    let ao = renderer.targets.ao.as_ref().expect("ambient occlusion is drawn");
    let drawn = read_halves(&renderer, ao.ao.texture());
    let side = ao.ao.texture().width() as usize;

    let forward = unit(add(camera.target, camera.eye, -1.0));
    let right = unit(cross(forward, camera.up));
    let up = cross(right, forward);
    let reach = (camera.fov_y * 0.5).tan();
    let mut truth = vec![f32::NAN; side * side];
    let mut pairs = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let across = |i: usize| (i as f32 + 0.5) / side as f32 * 2.0 - 1.0;
            let way = unit(add(add(forward, right, across(x) * reach), up, -across(y) * reach));
            let Some((far, n)) = nearest(boxes, camera.eye, way) else { continue };
            let at = add(camera.eye, way, far);
            let turn = (x as f32 * 0.754_877_7 + y as f32 * 0.569_840_3).fract();
            let open = open_share(boxes, at, n, turn);
            truth[y * side + x] = open;
            // Where the pixel holds the very surface (not across an edge from the ray's), away from
            // the picture's border, past which nothing is known.
            let depth = far * dot(way, forward);
            let [ao, seen, ..] = drawn[y * side + x];
            if (seen - depth).abs() < 0.01 * depth && x.min(y).min(side - 1 - x.max(y)) > 24 {
                pairs.push((ao, open));
            }
        }
    }
    let grey = |values: &mut dyn Iterator<Item = f32>| -> Vec<u8> {
        values.flat_map(|v| { let g = (v.clamp(0.0, 1.0) * 255.0) as u8; [g, g, g, 255] }).collect()
    };
    let (shown, real) = (grey(&mut drawn.iter().map(|t| t[0])), grey(&mut truth.iter().copied()));
    let off = difference_image(&shown, &real, 2.0);
    write_images(
        "INTEGRA_OCCLUSION_IMAGES",
        &[
            (&format!("{picture}-drawn"), &shown),
            (&format!("{picture}-traced"), &real),
            (&format!("{picture}-off-twice"), &off),
        ],
        side as u32,
        side as u32,
    );
    let count = pairs.len() as f32;
    let mean = |of: &dyn Fn(&(f32, f32)) -> f32| pairs.iter().map(of).sum::<f32>() / count;
    let (a, b) = (mean(&|p| p.0), mean(&|p| p.1));
    let spread = |of: &dyn Fn(&(f32, f32)) -> f32| mean(&|p| of(p).powi(2)).sqrt();
    Some(Error {
        bias: a - b,
        rms: spread(&|p| p.0 - p.1),
        alike: mean(&|p| (p.0 - a) * (p.1 - b)) / (spread(&|p| p.0 - a) * spread(&|p| p.1 - b)),
    })
}

/// From standing height, from low and near, and from far off: the occlusion drawn is what the
/// hemispheres' rays say. (Scalable ambient obscurance, twelve samples a pixel as here, was off by
/// 0.079, 0.110 and 0.040, and alike by 0.86, 0.77 and 0.87.)
#[test]
fn ambient_occlusion_is_what_rays_over_the_hemisphere_see() {
    let boxes = courtyard();
    let view = |eye: V, target: V| Camera { eye, target, fov_y: 1.0, near: 0.1, far: 60.0, up: Camera::UP };
    for (name, camera, rms, alike) in [
        ("standing", view([0.6, 1.7, 3.2], [0.0, 0.4, -1.2]), 0.055, 0.92),
        ("near", view([0.9, 0.7, 0.9], [0.0, 0.3, -1.6]), 0.085, 0.89),
        ("far", view([3.0, 3.5, 9.0], [0.0, 0.3, -1.0]), 0.036, 0.93),
    ] {
        let Some(error) = measure(&boxes, camera, name) else { return };
        eprintln!("{name}: bias {:.4}, rms {:.4}, correlation {:.4}", error.bias, error.rms, error.alike);
        assert!(error.rms < rms && error.alike > alike, "{name}: off by {}, alike by {}", error.rms, error.alike);
        assert!(error.bias.abs() < 0.06, "{name}: brighter by {}", error.bias);
    }
}
