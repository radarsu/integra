//! Headless checks that the VFX are drawn, on whichever tier the renderer lands on (run them with
//! `INTEGRA_BACKEND=webgl` for `Fallback`): a flipbook sprite, a ribbon and a mesh each light the
//! picture where they stand, in the library's ramp's colour, and nothing past them.
//!
//! `INTEGRA_VFX_IMAGES=DIR` keeps the pictures, named by the tier they were drawn at;
//! `INTEGRA_VFX_SIDE=N` draws the larger scenes N pixels a side, to look at.

use super::*;

const SIZE: u32 = 96;

pub(crate) fn renderer(size: u32, tweak: impl FnOnce(&mut crate::Settings)) -> Option<Renderer> {
    let mut settings = crate::Settings { shadow_resolution: 64, image_samples: 1, ..crate::Settings::default() };
    tweak(&mut settings);
    match pollster::block_on(Renderer::headless(size, size, settings)) {
        Ok(renderer) => {
            renderer.capture_errors();
            eprintln!("drawing at {:?} on {}", renderer.tier(), renderer.adapter_name());
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

/// The side of a larger scene's picture: `side`, or what `INTEGRA_VFX_SIDE` asks for.
pub(crate) fn side(side: u32) -> u32 {
    std::env::var("INTEGRA_VFX_SIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(side)
}

/// `image` (`size` a side) kept as `DIR/<tier>-<name>.png` when `INTEGRA_VFX_IMAGES=DIR`.
pub(crate) fn keep(renderer: &Renderer, name: &str, image: &[u8], size: u32) {
    let Ok(directory) = std::env::var("INTEGRA_VFX_IMAGES") else { return };
    let tier = match renderer.tier() {
        Tier::High => "high",
        Tier::Fallback => "fallback",
    };
    let file = std::fs::File::create(format!("{directory}/{tier}-{name}.png")).expect("image file");
    let mut png = png::Encoder::new(file, size, size);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header().and_then(|mut w| w.write_image_data(image)).expect("png written");
}

/// A 2×2 flipbook of soft discs (lit evenly, glowing at their hearts) and a flat noise layer.
pub(crate) fn library_layers() -> (Vec<Vec<u8>>, Vec<VfxBook>, Vec<[[f32; 4]; VFX_RAMP_WIDTH]>) {
    let side = 64usize;
    let mut a = vec![0u8; side * side * 4];
    let mut b = vec![0u8; side * side * 4];
    for y in 0..side {
        for x in 0..side {
            let (cx, cy) = ((x % 32) as f32 - 15.5, (y % 32) as f32 - 15.5);
            let disc = (1.0 - (cx * cx + cy * cy).sqrt() / 14.0).clamp(0.0, 1.0);
            let i = (y * side + x) * 4;
            a[i..i + 4].copy_from_slice(&[200, 200, 200, (disc * 255.0) as u8]);
            b[i..i + 4].copy_from_slice(&[200, (disc * disc * 255.0) as u8, 128, 128]);
        }
    }
    let noise = vec![220u8; side * side * 4];
    let book = VfxBook { layer: 0, cols: 2, rows: 2, frames: 4, motion_scale: 0.05, pivot: [0.5, 0.5], looped: true, liquid: false, one_way: false };
    let ramp = vfx_ramp(&[(0.0, [0.0; 3]), (0.5, [3.0, 0.8, 0.1]), (1.0, [6.0, 5.0, 3.0])]);
    (vec![a, b, noise], vec![book], vec![ramp])
}

/// A small library to look at: a 4×4 flipbook of rolling smoke (density from a few octaves of
/// value noise in a soft ball, lit from each of the four ways by marching towards the light, its
/// hot heart glowing), then a tiling noise layer (r: soft billows, g: fine grain, b: rings out
/// from its middle, a: streaks along u). Book 0 is the smoke; layer 2 the noise; ramp 0 fire.
pub(crate) fn smoke_library() -> (u32, Vec<Vec<u8>>, Vec<VfxBook>, Vec<[[f32; 4]; VFX_RAMP_WIDTH]>) {
    const SIDE: usize = 256;
    const CELL: usize = SIDE / 4;
    fn hash(x: i32, y: i32, z: i32) -> f32 {
        let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263) ^ (z as u32).wrapping_mul(2_147_483_647);
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
    }
    // Value noise tiling every `period` cells.
    fn noise(x: f32, y: f32, z: i32, period: i32) -> f32 {
        let (xi, yi) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let at = |i: i32, j: i32| hash(i.rem_euclid(period), j.rem_euclid(period), z);
        let top = at(xi, yi) + (at(xi + 1, yi) - at(xi, yi)) * s(fx);
        let bottom = at(xi, yi + 1) + (at(xi + 1, yi + 1) - at(xi, yi + 1)) * s(fx);
        top + (bottom - top) * s(fy)
    }
    fn fbm(x: f32, y: f32, z: i32, period: i32) -> f32 {
        (0..4).map(|o| noise(x * (1 << o) as f32, y * (1 << o) as f32, z + o, period << o) / (1 << o) as f32).sum::<f32>()
            / 1.875
    }
    let mut a = vec![0u8; SIDE * SIDE * 4];
    let mut b = vec![0u8; SIDE * SIDE * 4];
    let mut density = vec![0f32; CELL * CELL];
    for frame in 0..16usize {
        let grow = 0.55 + 0.45 * frame as f32 / 15.0;
        for y in 0..CELL {
            for x in 0..CELL {
                let (u, v) = ((x as f32 + 0.5) / CELL as f32 - 0.5, (y as f32 + 0.5) / CELL as f32 - 0.5);
                let r = (u * u + v * v).sqrt() / (0.42 * grow);
                let billow = fbm(u * 5.0 + 9.0, v * 5.0 - frame as f32 * 0.12 + 9.0, 3, 1 << 10);
                // A soft ball, nothing at its cell's edges, billowing inside.
                let ball = (1.0 - r).clamp(0.0, 1.0);
                let ball = ball * ball * (3.0 - 2.0 * ball);
                density[y * CELL + x] = (ball * (0.9 + (billow - 0.5) * 1.6) * 1.5).clamp(0.0, 1.0);
            }
        }
        let (ox, oy) = ((frame % 4) * CELL, (frame / 4) * CELL);
        let lit = |x: usize, y: usize, dx: i32, dy: i32| {
            let mut sum = 0.0;
            for step in 1..12 {
                let (sx, sy) = (x as i32 + dx * step * 2, y as i32 + dy * step * 2);
                if sx < 0 || sy < 0 || sx >= CELL as i32 || sy >= CELL as i32 {
                    break;
                }
                sum += density[sy as usize * CELL + sx as usize];
            }
            ((-sum * 0.35f32).exp().powf(1.0 / 2.2) * 255.0) as u8
        };
        for y in 0..CELL {
            for x in 0..CELL {
                let d = density[y * CELL + x];
                let i = ((oy + y) * SIDE + ox + x) * 4;
                let heart = (d * 1.3 - 0.3).clamp(0.0, 1.0) * (1.0 - frame as f32 / 16.0);
                a[i..i + 4].copy_from_slice(&[lit(x, y, 1, 0), lit(x, y, 0, -1), lit(x, y, -1, 0), (d * 255.0) as u8]);
                b[i..i + 4].copy_from_slice(&[lit(x, y, 0, 1), (heart.powf(1.0 / 2.2) * 255.0) as u8, 128, 128]);
            }
        }
    }
    let mut n = vec![0u8; SIDE * SIDE * 4];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (u, v) = (x as f32 / SIDE as f32, y as f32 / SIDE as f32);
            let billows = fbm(u * 4.0, v * 4.0, 11, 4);
            let grain = fbm(u * 16.0, v * 16.0, 17, 16);
            let (cu, cv) = (u - 0.5, v - 0.5);
            let rings = 0.5 + 0.5 * ((cu * cu + cv * cv).sqrt() * 40.0).cos();
            let streaks = fbm(u * 2.0, v * 24.0, 23, 2);
            let i = (y * SIDE + x) * 4;
            n[i..i + 4].copy_from_slice(&[billows, grain, rings, streaks].map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
        }
    }
    let book = VfxBook { layer: 0, cols: 4, rows: 4, frames: 16, motion_scale: 0.0, pivot: [0.5, 0.5], looped: false, liquid: false, one_way: false };
    let fire = vfx_ramp(&[(0.0, [0.0; 3]), (0.3, [1.2, 0.18, 0.02]), (0.7, [5.0, 1.6, 0.25]), (1.0, [9.0, 7.0, 4.0])]);
    (SIDE as u32, vec![a, b, n], vec![book], vec![fire])
}

pub(crate) fn upload_smoke(renderer: &mut Renderer) {
    let (size, layers, books, ramps) = smoke_library();
    let slices: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();
    renderer.upload_vfx(&VfxLibrary { size, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
}

pub(crate) fn frame<'a>(camera: Camera, lighting: Lighting, boxes: &'a [Instance], vfx: Vfx<'a>) -> Frame<'a> {
    Frame {
        camera,
        models: &[],
        boxes,
        box_sets: &[],
        spheres: &[],
        meshes: &[],
        blades: Blades::NONE,
        particles: &[],
        effects: Effects::NONE,
        vfx,
        guides: Guides::NONE,
        lighting,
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
        lens: crate::Lens { exposure: crate::Exposure::OFF, focus: None },
        clearing: crate::Clearing::NONE,
        tags: crate::Tags::NONE,
        handover: Handover::NONE,
    }
}

fn front_camera() -> Camera {
    Camera { eye: [0.0, 1.0, 3.0], target: [0.0, 1.0, 0.0], fov_y: 0.8, near: 0.1, far: 50.0, up: Camera::UP }
}

pub(crate) fn pixel(image: &[u8], size: u32, x: u32, y: u32) -> [f32; 3] {
    let i = ((y * size + x) * 4) as usize;
    [image[i] as f32, image[i + 1] as f32, image[i + 2] as f32]
}

#[test]
fn a_sprite_a_ribbon_and_a_mesh_each_glow_where_they_stand_in_their_ramp_s_colour() {
    // At the best settings, and as the weakest devices draw (the Flat path, lean effects).
    let lean = |s: &mut crate::Settings| {
        (s.flat, s.effects, s.msaa, s.ambient_occlusion) = (true, crate::EffectDetail::Low, false, false);
    };
    glow_where_they_stand("glow", |_| {});
    glow_where_they_stand("glow-flat", lean);
}

/// A BC7 block (mode 6) of one colour: its endpoints 7 bits a channel and a p-bit, every index 0, so
/// the colour is `(c >> 1) << 1 | p` exactly; `c` even so it is exact.
fn bc7_solid(c: [u8; 4]) -> [u8; 16] {
    let mut bits: u128 = 1 << 6; // mode 6
    let mut at = 7;
    let mut put = |value: u128, n: u32| {
        bits |= value << at;
        at += n;
    };
    for ch in c {
        put(u128::from(ch >> 1), 7); // endpoint 0
        put(u128::from(ch >> 1), 7); // endpoint 1
    }
    put(0, 1); // p-bits: 0 (every channel even)
    put(0, 1);
    bits.to_le_bytes()
}

/// `layers` (`side` texels square) as BC7 can hold them exactly: each 4×4 block the (even) colour of
/// its first texel, level by level as the renderer would make them from RGBA8, each level held to
/// whole blocks of one colour. Returns the top levels as RGBA8 and the chains as BC7.
#[allow(clippy::type_complexity)]
fn as_bc7(layers: &[Vec<u8>], side: usize) -> (Vec<Vec<u8>>, Vec<Vec<Vec<u8>>>) {
    let solid = |layer: &[u8], s: usize| -> (Vec<u8>, Vec<u8>) {
        let mut rgba = vec![0u8; s * s * 4];
        let mut blocks = Vec::new();
        for by in 0..s / 4 {
            for bx in 0..s / 4 {
                let i = (by * 4 * s + bx * 4) * 4;
                let c: [u8; 4] = std::array::from_fn(|k| layer[i + k] & !1);
                blocks.extend_from_slice(&bc7_solid(c));
                for y in 0..4 {
                    for x in 0..4 {
                        let o = ((by * 4 + y) * s + bx * 4 + x) * 4;
                        rgba[o..o + 4].copy_from_slice(&c);
                    }
                }
            }
        }
        (rgba, blocks)
    };
    let mut rgba_layers = Vec::new();
    let mut bc7_layers: Vec<Vec<Vec<u8>>> = Vec::new();
    for layer in layers {
        let (top, _) = solid(layer, side);
        let mut levels = Vec::new();
        let (mut level, mut s) = (top.clone(), side);
        for _ in 0..crate::vfx::VFX_MIPS.min(side.trailing_zeros() - 1) {
            let (rgba, blocks) = solid(&level, s);
            levels.push((rgba, blocks));
            level = crate::vfx::halve_for_tests(&levels.last().unwrap().0, s as u32);
            s /= 2;
        }
        rgba_layers.push(levels[0].0.clone());
        bc7_layers.push(levels.into_iter().map(|(_, b)| b).collect());
    }
    (rgba_layers, bc7_layers)
}

/// The library of `library_layers` (a 2×2 flipbook of soft discs, a flat noise layer) as BC7 with its
/// mip chain draws as its RGBA8 self: here each layer quantised to one colour a 4×4 block (what a
/// block of one colour holds exactly), so the two must agree to the last bit.
#[test]
fn a_bc7_library_draws_as_its_rgba8_self() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    if !renderer.compressed_formats().contains(&crate::BlockFormat::Bc7) {
        return eprintln!("skipped: the adapter ({}) decodes no BC7", renderer.adapter_name());
    }
    let (layers, books, ramps) = library_layers();
    let (rgba_layers, bc7_layers) = as_bc7(&layers, 64);
    let wall = [Instance::new([0.0, 1.0, -1.0], [6.0, 6.0, 0.05], [0.3, 0.3, 0.3]).with_pattern(Pattern::Plain, 1.0)];
    let sprites = [VfxSprite::new(0, [0.0, 1.0, 0.0], 0.5).with_frame(1.0).with_glow(0, 2.0).with_soft(0.0).with_lit(1.0)];
    let draw = |renderer: &mut Renderer| {
        renderer.render_image(&frame(front_camera(), Lighting::studio(), &wall, Vfx { sprites: &sprites, ..Vfx::NONE })).expect("rendered")
    };
    let slices: Vec<&[u8]> = rgba_layers.iter().map(Vec::as_slice).collect();
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
    let plain = draw(&mut renderer);
    let chains: Vec<Vec<&[u8]>> = bc7_layers.iter().map(|l| l.iter().map(Vec::as_slice).collect()).collect();
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Bc7(&chains), books: &books, ramps: &ramps });
    let compressed = draw(&mut renderer);
    keep(&renderer, "bc7", &compressed, SIZE);
    let centre = pixel(&plain, SIZE, SIZE / 2, SIZE / 2);
    assert!(centre[0] > 60.0, "the sprite is drawn: {centre:?}");
    let most = plain.iter().zip(&compressed).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
    assert!(most <= 2, "BC7 and RGBA8 draw alike (worst channel {most} apart)");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// Three 2×2 flipbooks of discs, each of its own size and colours (layers 0 to 5, A then B), and two
/// noise layers (6: stripes and rings, 7: gradients): a library larger than a resident array's first
/// slots, any of whose layers drawn from the wrong slot draws visibly otherwise.
#[allow(clippy::type_complexity)]
fn library_of_eight() -> (Vec<Vec<u8>>, Vec<VfxBook>, Vec<[[f32; 4]; VFX_RAMP_WIDTH]>) {
    let side = 64usize;
    let mut layers = Vec::new();
    let mut books = Vec::new();
    for k in 0..3usize {
        let (mut a, mut b) = (vec![0u8; side * side * 4], vec![0u8; side * side * 4]);
        let radius = 14.0 - 3.0 * k as f32;
        for y in 0..side {
            for x in 0..side {
                let (cx, cy) = ((x % 32) as f32 - 15.5, (y % 32) as f32 - 15.5);
                let disc = (1.0 - (cx * cx + cy * cy).sqrt() / radius).clamp(0.0, 1.0);
                let i = (y * side + x) * 4;
                a[i..i + 4].copy_from_slice(&[200 - 60 * k as u8, 90 + 60 * k as u8, 200, (disc * 255.0) as u8]);
                b[i..i + 4].copy_from_slice(&[150, (disc * disc * (255.0 - 70.0 * k as f32)) as u8, 128, 128]);
            }
        }
        layers.extend([a, b]);
        let layer = 2 * k as u32;
        books.push(VfxBook { layer, cols: 2, rows: 2, frames: 4, motion_scale: 0.05, pivot: [0.5, 0.5], looped: true, liquid: false, one_way: false });
    }
    let (mut stripes, mut gradients) = (vec![0u8; side * side * 4], vec![0u8; side * side * 4]);
    for y in 0..side {
        for x in 0..side {
            let i = (y * side + x) * 4;
            let ring = (((x as f32 - 31.5).hypot(y as f32 - 31.5) * 0.6).sin() * 0.5 + 0.5) * 255.0;
            stripes[i..i + 4].copy_from_slice(&[if x % 16 < 8 { 250 } else { 60 }, ring as u8, 180, 255]);
            gradients[i..i + 4].copy_from_slice(&[(x * 4) as u8, (y * 4) as u8, 230, 255]);
        }
    }
    layers.extend([stripes, gradients]);
    let ramp = vfx_ramp(&[(0.0, [0.0; 3]), (0.5, [3.0, 0.8, 0.1]), (1.0, [6.0, 5.0, 3.0])]);
    (layers, books, vec![ramp])
}

/// What `library_of_eight` is drawn with: a sprite of each book side by side, a ribbon of a
/// material drawn from layers 6 and 7 below them and a sphere of one drawn from 7 and 6 above.
struct EightScene {
    sprites: [VfxSprite; 3],
    points: Vec<RibbonPoint>,
    meshes: [VfxMesh; 1],
    materials: [VfxMaterial; 2],
    wall: [Instance; 1],
}

impl EightScene {
    fn new() -> EightScene {
        let sprite = |book: u32, x: f32| {
            VfxSprite::new(book, [x, 1.3, 0.0], 0.45).with_frame(1.0).with_glow(0, 2.0).with_soft(0.0).with_lit(1.0)
        };
        let s = 0.3;
        EightScene {
            sprites: [sprite(0, -1.1), sprite(1, 0.0), sprite(2, 1.1)],
            points: (0..6)
                .map(|i| RibbonPoint { position: [-1.25 + i as f32 * 0.5, 0.35, 0.0], width: 0.35, color: [1.0; 4], u: i as f32 * 0.5 })
                .collect(),
            meshes: [VfxMesh::new(
                VfxShape::Sphere,
                [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 2.3, 0.0, 1.0]],
                1,
            )],
            materials: [
                VfxMaterial::new(6, 0, 0, 2.0).with_second(7, 1, 0.0, 0.0, 0.2, 0.3).with_shape(0.3, 0.0, 0.0),
                VfxMaterial::new(7, 2, 0, 2.0).with_second(6, 1, 0.0, 0.0, 0.1, 0.0).with_opacity(0.5),
            ],
            wall: [Instance::new([0.0, 1.0, -1.0], [8.0, 8.0, 0.05], [0.3, 0.3, 0.3]).with_pattern(Pattern::Plain, 1.0)],
        }
    }

    /// The scene with `books`' sprites, and the ribbon and the sphere when `materials`.
    fn draw(&self, renderer: &mut Renderer, books: &[u32], materials: bool) -> Vec<u8> {
        let sprites: Vec<VfxSprite> = self.sprites.iter().copied().filter(|s| books.contains(&s.book)).collect();
        let ribbons = [VfxRibbon { points: &self.points, material: 0, normal: [0.0; 3] }];
        let vfx = Vfx {
            sprites: &sprites,
            ribbons: if materials { &ribbons } else { &[] },
            meshes: if materials { &self.meshes } else { &[] },
            materials: &self.materials,
            ..Vfx::NONE
        };
        let camera = Camera { eye: [0.0, 1.2, 3.5], target: [0.0, 1.2, 0.0], fov_y: 0.9, near: 0.1, far: 50.0, up: Camera::UP };
        renderer.render_image(&frame(camera, Lighting::studio(), &self.wall, vfx)).expect("rendered")
    }
}

/// The worst channel two pictures differ by.
fn apart(a: &[u8], b: &[u8]) -> i32 {
    a.iter().zip(b).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap()
}

/// A slot of a library of 64² RGBA8 layers: their five levels.
const SLOT_BYTES: u64 = (64 * 64 + 32 * 32 + 16 * 16 + 8 * 8 + 4 * 4) * 4;

/// The bytes the VFX library's array (and ramps) take, as the renderer counts them.
fn table_bytes(renderer: &Renderer) -> u64 {
    renderer.gpu_memory().part(crate::GpuUse::Tables).texture_bytes
}

/// A library held resident (`VfxLayers::Resident`, `upload_vfx_layer`: a client fetching the
/// layers a world may play) draws nothing before its layers are written in, and as the same library
/// uploaded whole once they are, in whatever order they came: its array grown past its first slots
/// on the way, the layers written before kept as they were, and what it takes on the GPU counted
/// slot by slot.
#[test]
fn a_resident_library_draws_as_one_uploaded_whole_whatever_order_its_layers_come_in() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    let (layers, books, ramps) = library_of_eight();
    let scene = EightScene::new();
    let all = [0, 1, 2];
    let plain = scene.draw(&mut renderer, &[], false);
    let slices: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
    let whole = scene.draw(&mut renderer, &all, true);
    let whole_bytes = table_bytes(&renderer);
    let first_two = scene.draw(&mut renderer, &[0, 1], false);
    keep(&renderer, "eight-whole", &whole, SIZE);
    assert!(apart(&plain, &whole) > 60, "the library draws");
    assert_eq!(renderer.vfx.slots().capacity(), 8, "uploaded whole: a slot a layer");

    let resident = VfxLayers::Resident { count: layers.len() as u32, bc7: None };
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: resident, books: &books, ramps: &ramps });
    assert_eq!(renderer.vfx.slots().capacity(), crate::vfx_slots::FIRST, "a small array at first");
    let slot_bytes = (whole_bytes - table_bytes(&renderer)) / u64::from(8 - crate::vfx_slots::FIRST);
    assert_eq!(slot_bytes, SLOT_BYTES, "a slot a 64² layer's five levels");
    assert_eq!(apart(&scene.draw(&mut renderer, &all, true), &plain), 0, "nothing written in: nothing drawn");

    // The first two books' layers, last first: the array full.
    for layer in [3, 2, 1, 0] {
        renderer.upload_vfx_layer(layer, VfxLayer::Rgba8(&layers[layer as usize]));
    }
    assert_eq!(renderer.vfx.slots().capacity(), 4);
    let before = scene.draw(&mut renderer, &all, true);
    assert_eq!(apart(&before, &first_two), 0, "two books in, in slots 3, 2, 1, 0: they draw, the rest nothing");
    // One more grows it, its slots copied over.
    renderer.upload_vfx_layer(7, VfxLayer::Rgba8(&layers[7]));
    assert_eq!(renderer.vfx.slots().capacity(), 7, "grown by half again");
    assert_eq!(table_bytes(&renderer), whole_bytes - slot_bytes, "seven slots counted");
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1], false), &first_two), 0, "what was written before the growth is kept");
    for layer in [5, 6, 4] {
        renderer.upload_vfx_layer(layer, VfxLayer::Rgba8(&layers[layer as usize]));
    }
    assert_eq!(renderer.vfx.slots().capacity(), 8, "never past the library's eight");
    assert_eq!(table_bytes(&renderer), whole_bytes);
    let written = scene.draw(&mut renderer, &all, true);
    keep(&renderer, "eight-resident", &written, SIZE);
    assert_eq!(apart(&written, &whole), 0, "written in out of order, it draws as uploaded whole");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A layer let go draws clear (whatever draws from it draws nothing, the rest as before); written
/// in again, in another slot, it draws as before. Let go of most of the library, the array shrinks
/// with the layers left copied down, and what it takes follows.
#[test]
fn layers_let_go_draw_clear_and_written_in_again_draw_as_before() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    let (layers, books, ramps) = library_of_eight();
    let scene = EightScene::new();
    let slices: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
    let whole = scene.draw(&mut renderer, &[0, 1, 2], true);
    let whole_bytes = table_bytes(&renderer);
    let without_middle = scene.draw(&mut renderer, &[0, 2], true);
    let last_alone = scene.draw(&mut renderer, &[2], false);

    // Let go of a book's layers of a library uploaded whole: it draws clear, and comes back.
    renderer.release_vfx_layer(2);
    renderer.release_vfx_layer(3);
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &without_middle), 0, "book 1 let go draws nothing");
    renderer.upload_vfx_layer(3, VfxLayer::Rgba8(&layers[3]));
    renderer.upload_vfx_layer(2, VfxLayer::Rgba8(&layers[2]));
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &whole), 0, "written in again");

    let resident = VfxLayers::Resident { count: layers.len() as u32, bc7: None };
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: resident, books: &books, ramps: &ramps });
    for layer in [6, 1, 4, 7, 0, 3, 5, 2] {
        renderer.upload_vfx_layer(layer, VfxLayer::Rgba8(&layers[layer as usize]));
    }
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &whole), 0);
    // Book 1 let go: it draws nothing, the rest as before; written in again (B first) it is back.
    renderer.release_vfx_layer(2);
    renderer.release_vfx_layer(3);
    assert_eq!(renderer.vfx.slots().capacity(), 8, "six of eight held: kept");
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &without_middle), 0, "a book let go draws clear");
    renderer.upload_vfx_layer(3, VfxLayer::Rgba8(&layers[3]));
    renderer.upload_vfx_layer(2, VfxLayer::Rgba8(&layers[2]));
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &whole), 0, "let go and written in again, as before");

    // All but book 2 let go: two of eight held, the array shrinks to four, the two copied down.
    for layer in [0, 1, 2, 3, 6, 7] {
        renderer.release_vfx_layer(layer);
    }
    assert_eq!(renderer.vfx.slots().capacity(), crate::vfx_slots::FIRST, "shrunk");
    assert_eq!((renderer.vfx.slots().slot(4), renderer.vfx.slots().slot(5)), (Some(0), Some(1)), "copied down in order");
    assert_eq!(table_bytes(&renderer), whole_bytes - 4 * SLOT_BYTES, "four slots counted");
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &last_alone), 0, "what is left draws as before");
    for layer in 0..8 {
        renderer.upload_vfx_layer(layer, VfxLayer::Rgba8(&layers[layer as usize]));
    }
    assert_eq!(apart(&scene.draw(&mut renderer, &[0, 1, 2], true), &whole), 0, "all written in again");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A resident library of BC7 layers draws as the same library uploaded whole as BC7. At `High` its
/// array grows by copying compressed slots on the GPU; at `Fallback` (where a compressed texture
/// cannot be copied out of) it has a slot for every layer from the start and never moves.
#[test]
fn a_resident_bc7_library_draws_as_one_uploaded_whole() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    if !renderer.compressed_formats().contains(&crate::BlockFormat::Bc7) {
        return eprintln!("skipped: the adapter ({}) decodes no BC7", renderer.adapter_name());
    }
    let (layers, books, ramps) = library_of_eight();
    let (_, bc7_layers) = as_bc7(&layers, 64);
    let scene = EightScene::new();
    let chains: Vec<Vec<&[u8]>> = bc7_layers.iter().map(|l| l.iter().map(Vec::as_slice).collect()).collect();
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Bc7(&chains), books: &books, ramps: &ramps });
    let whole = scene.draw(&mut renderer, &[0, 1, 2], true);
    let levels = chains[0].len() as u32;
    let resident = VfxLayers::Resident { count: layers.len() as u32, bc7: Some(levels) };
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: resident, books: &books, ramps: &ramps });
    let first = renderer.vfx.slots().capacity();
    for layer in [7, 2, 5, 0, 3, 6, 1, 4] {
        renderer.upload_vfx_layer(layer, VfxLayer::Bc7(&chains[layer as usize]));
    }
    match renderer.tier() {
        Tier::High => assert_eq!((first, renderer.vfx.slots().capacity()), (crate::vfx_slots::FIRST, 8), "grown"),
        Tier::Fallback => assert_eq!((first, renderer.vfx.slots().capacity()), (8, 8), "a slot a layer from the start"),
    }
    let written = scene.draw(&mut renderer, &[0, 1, 2], true);
    assert_eq!(apart(&written, &whole), 0, "written in out of order, it draws as uploaded whole");
    renderer.release_vfx_layer(0);
    renderer.release_vfx_layer(1);
    let without_first = scene.draw(&mut renderer, &[0, 1, 2], true);
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Bc7(&chains), books: &books, ramps: &ramps });
    assert_eq!(apart(&without_first, &scene.draw(&mut renderer, &[1, 2], true)), 0, "a book let go draws clear");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

fn glow_where_they_stand(label: &str, tweak: impl FnOnce(&mut crate::Settings)) {
    // (What glows lights the picture round it, by bloom and by the light on screen: off, so that
    // what it leaves alone is seen.)
    let alone = |s: &mut crate::Settings| {
        tweak(s);
        (s.bloom, s.bounce, s.surface_reflections) = (false, crate::ScreenDetail::Off, crate::ScreenDetail::Off);
    };
    let Some(mut renderer) = renderer(SIZE, alone) else { return };
    let (layers, books, ramps) = library_layers();
    let slices: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps });
    let wall = [Instance::new([0.0, 1.0, -1.0], [6.0, 6.0, 0.05], [0.3, 0.3, 0.3]).with_pattern(Pattern::Plain, 1.0)];
    let plain = renderer.render_image(&frame(front_camera(), Lighting::studio(), &wall, Vfx::NONE)).expect("rendered");
    keep(&renderer, &format!("{label}-plain"), &plain, SIZE);

    let sprites = [VfxSprite::new(0, [0.0, 1.0, 0.0], 0.5).with_frame(1.5).with_glow(0, 2.0).with_soft(0.0)];
    let material = [VfxMaterial::new(2, 0, 0, 2.0).with_shape(0.3, 0.0, 0.0)];
    let points: Vec<RibbonPoint> = (0..5)
        .map(|i| RibbonPoint { position: [-1.0 + i as f32 * 0.5, 1.0, 0.0], width: 0.3, color: [1.0; 4], u: i as f32 })
        .collect();
    let ribbons = [VfxRibbon { points: &points, material: 0, normal: [0.0; 3] }];
    let s = 0.4;
    let meshes = [VfxMesh::new(
        VfxShape::Sphere,
        [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 1.0, 0.0, 1.0]],
        0,
    )];
    let cases: [(&str, Vfx); 3] = [
        ("sprite", Vfx { sprites: &sprites, ..Vfx::NONE }),
        ("ribbon", Vfx { ribbons: &ribbons, materials: &material, ..Vfx::NONE }),
        ("mesh", Vfx { meshes: &meshes, materials: &material, ..Vfx::NONE }),
    ];
    let (centre, corner) = (SIZE / 2, 4);
    for (name, vfx) in cases {
        let image = renderer.render_image(&frame(front_camera(), Lighting::studio(), &wall, vfx)).expect("rendered");
        keep(&renderer, &format!("{label}-{name}"), &image, SIZE);
        let (before, after) = (pixel(&plain, SIZE, centre, centre), pixel(&image, SIZE, centre, centre));
        assert!(after[0] > before[0] + 30.0, "{label} {name} lights its middle: {before:?} → {after:?}");
        assert!(after[0] > after[2] + 20.0, "{label} {name} glows warm, as its ramp: {after:?}");
        let (a, b) = (pixel(&plain, SIZE, corner, corner), pixel(&image, SIZE, corner, corner));
        assert!((0..3).all(|c| (a[c] - b[c]).abs() < 3.0), "{label} {name} leaves the corner alone: {a:?} → {b:?}");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A flame's flipbook (opaque, dark lightmaps, its light its own) and thin smoke's (bright
/// lightmaps), with the sun behind them: lit, the flame is just as it is unlit (the sun through it
/// is not laid over it as smoke's light), while the smoke glows with the light behind it.
#[test]
fn a_flame_is_not_lit_as_smoke_when_the_sun_is_behind_it() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    let side = 64usize;
    let (mut a, mut b) = (vec![0u8; side * side * 4], vec![0u8; side * side * 4]);
    for y in 0..side {
        for x in 0..side {
            let (cx, cy) = ((x % 32) as f32 - 15.5, (y % 32) as f32 - 15.5);
            let disc = (1.0 - (cx * cx + cy * cy).sqrt() / 14.0).clamp(0.0, 1.0);
            // Frame 0 (left) a flame, frame 1 (right) thin smoke.
            let (lit, glow) = if x < 32 { (0, (disc * 255.0) as u8) } else { (230, 0) };
            let i = (y * side + x) * 4;
            a[i..i + 4].copy_from_slice(&[lit, lit, lit, (disc * 255.0) as u8]);
            b[i..i + 4].copy_from_slice(&[lit, glow, 128, 128]);
        }
    }
    let book = VfxBook { layer: 0, cols: 2, rows: 2, frames: 2, motion_scale: 0.0, pivot: [0.5, 0.5], looped: false, liquid: false, one_way: false };
    let ramp = vfx_ramp(&[(0.0, [0.0; 3]), (0.5, [3.0, 0.8, 0.1]), (1.0, [6.0, 5.0, 3.0])]);
    let layers: [&[u8]; 2] = [&a, &b];
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&layers), books: &[book], ramps: &[ramp] });
    let wall = [Instance::new([0.0, 1.0, -3.0], [8.0, 8.0, 0.05], [0.05, 0.05, 0.05]).with_pattern(Pattern::Plain, 1.0)];
    // The sun behind what is drawn, low over the wall.
    let lighting = Lighting::daylight([0.0, 0.3, -1.0]);
    let draw = |renderer: &mut Renderer, sprite: VfxSprite| {
        let sprites = [sprite.with_soft(0.0)];
        renderer.render_image(&frame(front_camera(), lighting, &wall, Vfx { sprites: &sprites, ..Vfx::NONE })).expect("rendered")
    };
    let flame = VfxSprite::new(0, [0.0, 1.0, 0.0], 0.5).with_frame(0.0).with_glow(0, 1.5);
    let (lit, unlit) = (draw(&mut renderer, flame.with_lit(1.0)), draw(&mut renderer, flame.with_lit(0.0)));
    keep(&renderer, "backlit-flame", &lit, SIZE);
    let (c, d) = (pixel(&lit, SIZE, SIZE / 2, SIZE / 2), pixel(&unlit, SIZE, SIZE / 2, SIZE / 2));
    assert!((0..3).all(|k| (c[k] - d[k]).abs() < 3.0), "the flame is as it is unlit: {c:?} against {d:?}");
    let smoke = VfxSprite::new(0, [0.0, 1.0, 0.0], 0.5).with_frame(1.0).with_alpha(0.4).with_tint([0.7; 3]);
    let (lit, unlit) = (draw(&mut renderer, smoke.with_lit(1.0)), draw(&mut renderer, smoke.with_lit(0.0)));
    keep(&renderer, "backlit-smoke", &lit, SIZE);
    let (c, d) = (pixel(&lit, SIZE, SIZE / 2, SIZE / 2), pixel(&unlit, SIZE, SIZE / 2, SIZE / 2));
    assert!(c[1] > d[1] + 10.0, "the thin smoke glows with the sun behind it: {c:?} against {d:?}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A liquid book (a drop of water: a sphere's normals, thick in its middle; its second frame all
/// foam) in sunlight from the upper right: a glow draws nothing on it (water gives off no light), the
/// sun glints off its side turned towards the sun and not off the other, foam is brighter than clear
/// water, and a dense liquid hides what is behind it, its foam its own colour.
#[test]
fn water_glints_where_it_faces_the_sun_and_foam_is_lit_white() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    let side = 64usize;
    let (mut a, mut b) = (vec![0u8; side * side * 4], vec![0u8; side * side * 4]);
    for y in 0..side {
        for x in 0..side {
            let (cx, cy) = (((x % 32) as f32 - 15.5) / 14.0, ((y % 32) as f32 - 15.5) / 14.0);
            let r2 = cx * cx + cy * cy;
            let inside = (1.0 - r2).max(0.0);
            let (opacity, thick) = (if r2 < 1.0 { 1.0 } else { 0.0 }, inside.sqrt());
            let foam = if x >= 32 { 255 } else { 0 };
            let n = |v: f32| ((0.5 + 0.5 * v.clamp(-1.0, 1.0)) * 255.0) as u8;
            let i = (y * side + x) * 4;
            a[i..i + 4].copy_from_slice(&[n(cx), n(-cy), (thick * 255.0) as u8, (opacity * 255.0) as u8]);
            b[i..i + 4].copy_from_slice(&[foam, 0, 128, 128]);
        }
    }
    let book = VfxBook { layer: 0, cols: 2, rows: 2, frames: 2, motion_scale: 0.0, pivot: [0.5, 0.5], looped: false, liquid: true, one_way: false };
    let ramp = vfx_ramp(&[(0.0, [0.0; 3]), (0.5, [3.0, 0.8, 0.1]), (1.0, [6.0, 5.0, 3.0])]);
    let layers: [&[u8]; 2] = [&a, &b];
    renderer.upload_vfx(&VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&layers), books: &[book], ramps: &[ramp] });
    let wall = [Instance::new([0.0, 1.0, -3.0], [8.0, 8.0, 0.05], [0.1, 0.1, 0.1]).with_pattern(Pattern::Plain, 1.0)];
    let lighting = Lighting::daylight([0.6, 0.6, 1.0]);
    let draw = |renderer: &mut Renderer, sprite: VfxSprite| {
        let sprites = [sprite.with_soft(0.0)];
        renderer.render_image(&frame(front_camera(), lighting, &wall, Vfx { sprites: &sprites, ..Vfx::NONE })).expect("rendered")
    };
    let water = VfxSprite::new(0, [0.0, 1.0, 0.0], 0.5).with_frame(0.0).with_tint([0.15, 0.4, 0.45]);
    let clear = draw(&mut renderer, water);
    keep(&renderer, "water", &clear, SIZE);
    let ramped = draw(&mut renderer, water.with_glow(0, 0.0));
    let (c, g) = (pixel(&clear, SIZE, SIZE / 2, SIZE / 2), pixel(&ramped, SIZE, SIZE / 2, SIZE / 2));
    assert!((0..3).all(|k| (c[k] - g[k]).abs() < 3.0), "a ramp draws nothing on water: {c:?} against {g:?}");
    let (towards, away) = (pixel(&clear, SIZE, SIZE / 2 + 7, SIZE / 2 - 7), pixel(&clear, SIZE, SIZE / 2 - 7, SIZE / 2 + 7));
    assert!(towards.iter().sum::<f32>() > away.iter().sum::<f32>() + 30.0, "it glints towards the sun: {towards:?} against {away:?}");
    let foam = draw(&mut renderer, water.with_frame(1.0));
    keep(&renderer, "foam", &foam, SIZE);
    let (f, w) = (pixel(&foam, SIZE, SIZE / 2, SIZE / 2), pixel(&clear, SIZE, SIZE / 2, SIZE / 2));
    assert!(f[0] > w[0] + 40.0 && f[1] > w[1] + 20.0, "foam is lit white over the water: {f:?} against {w:?}");
    // Blood: its own dark red where water showed the wall, and where it breaks up too.
    let blood = water.with_tint([0.1, 0.004, 0.004]).with_density(1.0);
    for (name, frame) in [("blood", 0.0), ("blood-broken", 1.0)] {
        let drawn = draw(&mut renderer, blood.with_frame(frame));
        keep(&renderer, name, &drawn, SIZE);
        // Off the glint: its lower left, away from the sun.
        let p = pixel(&drawn, SIZE, SIZE / 2 - 5, SIZE / 2 + 5);
        assert!(p[0] > 2.0 * p[1].max(p[2]) && p[1] < 60.0, "{name}: dark and red, nothing of the wall through it: {p:?}");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// Lit smoke, a burning flipbook, a ribbon and a shell, before a wall on a floor in daylight: the
/// smoke darker on its shaded side than on its sunlit one, the fire glowing through its ramp.
#[test]
fn smoke_is_lit_by_the_sun_from_its_side_and_fire_glows_through_its_ramp() {
    let side = side(160);
    let Some(mut renderer) = renderer(side, |_| {}) else { return };
    upload_smoke(&mut renderer);
    let scene = [
        Instance::new([0.0, 2.0, -2.0], [8.0, 4.0, 0.1], [0.45, 0.42, 0.38]).with_pattern(Pattern::Plain, 1.0),
        Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.3, 0.32, 0.28]).with_pattern(Pattern::Plain, 1.0),
    ];
    let camera = Camera { eye: [0.0, 1.4, 4.0], target: [0.0, 1.0, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
    // The sun from the right.
    let lighting = Lighting::daylight([0.9, 0.45, 0.2]);
    let plain = renderer.render_image(&frame(camera, lighting, &scene, Vfx::NONE)).expect("rendered");
    keep(&renderer, "lit-plain", &plain, side);
    let sprites = [
        VfxSprite::new(0, [-0.9, 1.2, 0.0], 0.7).with_frame(9.0).with_tint([0.6, 0.6, 0.6]).with_lit(1.0),
        VfxSprite::new(0, [0.9, 0.9, 0.0], 0.55).with_frame(3.0).with_tint([0.2, 0.2, 0.2]).with_glow(0, 3.0),
    ];
    let materials = [VfxMaterial::new(2, 0, 0, 2.5).with_second(2, 1, 0.0, 0.3, 0.15, 0.4).with_shape(0.4, 0.0, 2.0)];
    let s = 0.35;
    let meshes = [VfxMesh::new(
        VfxShape::Sphere,
        [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 2.1, 0.0, 1.0]],
        0,
    )];
    let points: Vec<RibbonPoint> = (0..9)
        .map(|i| {
            let t = i as f32 / 8.0;
            RibbonPoint { position: [-1.6 + 3.2 * t, 0.35 + 0.25 * (t * 6.0).sin(), 0.6], width: 0.25, color: [1.0, 1.0, 1.0, 1.0 - t], u: t * 3.0 }
        })
        .collect();
    let ribbons = [VfxRibbon { points: &points, material: 0, normal: [0.0; 3] }];
    let vfx = Vfx { sprites: &sprites, ribbons: &ribbons, meshes: &meshes, materials: &materials, ..Vfx::NONE };
    let image = renderer.render_image(&frame(camera, lighting, &scene, vfx)).expect("rendered");
    keep(&renderer, "lit-vfx", &image, side);
    // The smoke's sunlit (right) edge is brighter than its shaded (left) one.
    let at = |x: f32, y: f32| pixel(&image, side, (x * side as f32) as u32, (y * side as f32) as u32);
    let luma = |p: [f32; 3]| 0.3 * p[0] + 0.6 * p[1] + 0.1 * p[2];
    let (lit, shaded) = (luma(at(0.33, 0.44)), luma(at(0.1, 0.44)));
    assert!(lit > shaded + 12.0, "the smoke's sunlit side is brighter: {lit} against {shaded}");
    let fire = at(0.76, 0.5);
    assert!(fire[0] > fire[2] + 40.0, "the fire glows warm: {fire:?}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// How many pixels of `a` and `b` (`size` a side) differ by more than `by` in any channel, within
/// the share `[x0, y0, x1, y1]` of the picture.
pub(crate) fn differing(a: &[u8], b: &[u8], size: u32, [x0, y0, x1, y1]: [f32; 4], by: u8) -> usize {
    let s = size as f32;
    let mut n = 0;
    for y in (y0 * s) as u32..((y1 * s) as u32).min(size) {
        for x in (x0 * s) as u32..((x1 * s) as u32).min(size) {
            let i = ((y * size + x) * 4) as usize;
            if (0..3).any(|c| a[i + c].abs_diff(b[i + c]) > by) {
                n += 1;
            }
        }
    }
    n
}

/// Of a book whose light is all on its frames' right, some sprites are drawn mirrored, so that no two are
/// alike; of one that reads one way alone, none is.
#[test]
fn a_book_is_mirrored_at_random_unless_it_reads_one_way() {
    let Some(mut renderer) = renderer(SIZE, |_| {}) else { return };
    let side = 64;
    let (mut a, mut b) = (vec![0u8; side * side * 4], vec![0u8; side * side * 4]);
    for (i, (a, b)) in a.chunks_exact_mut(4).zip(b.chunks_exact_mut(4)).enumerate() {
        let there = if i % side % 32 >= 18 && i % side % 32 < 30 { 255 } else { 0 };
        a.copy_from_slice(&[0, 0, 0, there]);
        b.copy_from_slice(&[0, there, 128, 128]);
    }
    let ramp = vfx_ramp(&[(0.0, [0.0; 3]), (1.0, [2.0; 3])]);
    let wall = [Instance::new([0.0, 1.0, -3.0], [8.0, 8.0, 0.05], [0.05, 0.05, 0.05]).with_pattern(Pattern::Plain, 1.0)];
    let mut mirrored = |one_way: bool| {
        let book = VfxBook { layer: 0, cols: 2, rows: 2, frames: 4, motion_scale: 0.0, pivot: [0.5, 0.5], looped: true, liquid: false, one_way };
        let layers: [&[u8]; 2] = [&a, &b];
        renderer.upload_vfx(&VfxLibrary { size: side as u32, layers: VfxLayers::Rgba8(&layers), books: &[book], ramps: &[ramp] });
        (0..12)
            .filter(|k| {
                let sprites = [VfxSprite::new(0, [0.0, 1.0, 0.0], 0.8).with_glow(0, 1.0).with_seed(*k as f32 * 0.083).with_soft(0.0)];
                let image = renderer
                    .render_image(&frame(front_camera(), Lighting::daylight([0.4, 0.7, 0.6]), &wall, Vfx { sprites: &sprites, ..Vfx::NONE }))
                    .expect("rendered");
                let light = |x: u32| pixel(&image, SIZE, x, SIZE / 2)[1];
                light(SIZE / 2 - SIZE / 7) > light(SIZE / 2 + SIZE / 7) + 20.0
            })
            .count()
    };
    let (any, one) = (mirrored(false), mirrored(true));
    assert!((3..=9).contains(&any), "about half of them: {any} of 12");
    assert_eq!(one, 0, "a wave breaks the way it was baked");
}

/// Heat rising over a fire, a shockwave's ring on the ground and a warp of chakra bend the
/// masonry behind them (`High`, `Settings::distortion`): the picture changes where they stand
/// and nowhere else; switched off, and at `Fallback`, they are left out.
#[test]
fn distortions_bend_what_is_behind_them_and_nothing_else() {
    let side = side(192);
    let Some(mut renderer) = renderer(side, |_| {}) else { return };
    upload_smoke(&mut renderer);
    let scene = [
        Instance::new([0.0, 2.0, -1.5], [8.0, 4.0, 0.1], [0.55, 0.5, 0.45]).with_pattern(Pattern::Masonry, 0.6),
        Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.4, 0.38, 0.33]).with_pattern(Pattern::Paving, 0.8),
    ];
    let camera = Camera { eye: [0.0, 1.5, 4.5], target: [0.0, 1.0, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
    let lighting = Lighting::daylight([0.4, 0.7, 0.6]);
    let fire = VfxSprite::new(0, [-1.1, 0.45, 0.0], 0.5).with_frame(3.0).with_tint([0.15; 3]).with_glow(0, 3.0).with_lit(0.0);
    // Heat: rising gas from the smoke's frames, bending what is behind it.
    let mut sprites = vec![fire];
    sprites.extend((0..5).map(|i| {
        let i = i as f32;
        VfxSprite::new(0, [-1.1 + 0.08 * (i * 1.7).sin(), 1.0 + 0.32 * i, 0.0], 0.38 + 0.05 * i)
            .with_frame(4.0 + 2.0 * i)
            .with_spin(i * 0.9)
            .with_alpha(0.9 - 0.12 * i)
            .distorting(0.006)
    }));
    let materials = [
        // A shockwave's front: billows round a band whose soft edges bend like a lens.
        VfxMaterial::new(2, 0, 0, 0.0).tiled(2.0, 0.5).with_shape(1.0, 0.0, 0.0).distorting(0.012),
        // A warp: a lens of a shell, thickest where it is seen face on.
        VfxMaterial::new(2, 0, 0, 0.0).tiled(1.0, 0.5).with_shape(0.0, 0.0, -1.0).distorting(0.012),
    ];
    let (r, w) = (1.1, 0.45);
    let meshes = [
        VfxMesh::new(VfxShape::Band, [[r, 0.0, 0.0, 0.0], [0.0, r, 0.0, 0.0], [0.0, 0.0, r, 0.0], [0.5, 0.03, 0.2, 1.0]], 0)
            .with_params([1.0, 0.7, 0.0, 0.0]),
        VfxMesh::new(VfxShape::Sphere, [[w, 0.0, 0.0, 0.0], [0.0, w, 0.0, 0.0], [0.0, 0.0, w, 0.0], [1.3, 1.9, 0.2, 1.0]], 1),
    ];
    let only_fire = Vfx { sprites: &sprites[..1], ..Vfx::NONE };
    let bending = Vfx { sprites: &sprites, meshes: &meshes, materials: &materials, ..Vfx::NONE };
    let base = renderer.render_image(&frame(camera, lighting, &scene, only_fire)).expect("rendered");
    keep(&renderer, "distort-base", &base, side);
    let bent = renderer.render_image(&frame(camera, lighting, &scene, bending)).expect("rendered");
    keep(&renderer, "distort-bent", &bent, side);
    let corners = [[0.0, 0.0, 0.08, 0.08], [0.92, 0.0, 1.0, 0.08], [0.0, 0.92, 0.08, 1.0], [0.92, 0.92, 1.0, 1.0]];
    for corner in corners {
        assert_eq!(differing(&base, &bent, side, corner, 2), 0, "nothing bends at {corner:?}");
    }
    let regions = [("heat", [0.2, 0.15, 0.4, 0.5]), ("ring", [0.55, 0.7, 0.95, 0.95]), ("warp", [0.62, 0.15, 0.85, 0.4])];
    if renderer.tier() >= Tier::High {
        renderer.draw(&frame(camera, lighting, &scene, bending)).expect("drawn");
        assert!(renderer.frame_stats().passes.iter().any(|p| p.pass == "distortion"), "a distortion pass is drawn");
        renderer.draw(&frame(camera, lighting, &scene, only_fire)).expect("drawn");
        assert!(!renderer.frame_stats().passes.iter().any(|p| p.pass == "distortion"), "none without distortions");
        for (name, region) in regions {
            let n = differing(&base, &bent, side, region, 6);
            assert!(n > 40, "the {name} bends what is behind it: {n} pixels changed");
        }
    } else {
        assert_eq!(differing(&base, &bent, side, [0.0, 0.0, 1.0, 1.0], 0), 0, "no distortion at Fallback");
    }
    // Off, distortions are left out.
    let mut settings = renderer.settings();
    settings.distortion = false;
    pollster::block_on(renderer.set_settings(settings));
    let off = renderer.render_image(&frame(camera, lighting, &scene, bending)).expect("rendered");
    assert_eq!(differing(&base, &off, side, [0.0, 0.0, 1.0, 1.0], 0), 0, "switched off, nothing bends");
    assert!(renderer.pipelines.vfx_distort.is_none() && renderer.targets.distortion.is_none(), "nothing held while off");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// The standard deviation of the luma of `image` (`size` a side) within the share
/// `[x0, y0, x1, y1]` of the picture: how much pattern shows there.
pub(crate) fn contrast(image: &[u8], size: u32, [x0, y0, x1, y1]: [f32; 4]) -> f32 {
    let s = size as f32;
    let mut values = Vec::new();
    for y in (y0 * s) as u32..((y1 * s) as u32).min(size) {
        for x in (x0 * s) as u32..((x1 * s) as u32).min(size) {
            let p = pixel(image, size, x, y);
            values.push(0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]);
        }
    }
    let mean = values.iter().sum::<f32>() / values.len().max(1) as f32;
    (values.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / values.len().max(1) as f32).sqrt()
}

/// The mean of the per-channel differences of `a` and `b` (`size` a side) within the share
/// `[x0, y0, x1, y1]` of the picture.
pub(crate) fn mean_difference(a: &[u8], b: &[u8], size: u32, [x0, y0, x1, y1]: [f32; 4]) -> f32 {
    let s = size as f32;
    let (mut sum, mut n) = (0.0f32, 0.0f32);
    for y in (y0 * s) as u32..((y1 * s) as u32).min(size) {
        for x in (x0 * s) as u32..((x1 * s) as u32).min(size) {
            let i = ((y * size + x) * 4) as usize;
            sum += (0..3).map(|c| f32::from(a[i + c].abs_diff(b[i + c]))).sum::<f32>() / 3.0;
            n += 1.0;
        }
    }
    sum / n.max(1.0)
}

/// A wall of smoke filling the view behind a pillar, drawn at full and at half resolution
/// (`Settings::vfx_resolution`, without multisampling so that `Fallback` draws it too): the half
/// resolution picture is the full one's to within its blur, the pillar in front keeps its edge
/// (no smoke laid over it, no clear rim round it), and only half resolution draws its passes.
/// Prints what each costs on this renderer.
#[test]
fn a_smoke_wall_at_half_resolution_is_the_full_one_softened_with_sharp_edges() {
    let side = side(192);
    let open = |resolution| {
        renderer(side, |s| {
            s.msaa = false;
            s.vfx_resolution = resolution;
        })
    };
    let scene = [
        Instance::new([0.0, 2.0, -1.5], [8.0, 4.0, 0.1], [0.5, 0.45, 0.4]).with_pattern(Pattern::Masonry, 0.6),
        Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.4, 0.38, 0.33]).with_pattern(Pattern::Paving, 0.8),
        // The pillar, in front of the smoke.
        Instance::new([0.3, 1.2, 1.2], [0.15, 1.2, 0.15], [0.25, 0.2, 0.18]).with_pattern(Pattern::Plain, 1.0),
    ];
    let camera = Camera { eye: [0.0, 1.2, 4.0], target: [0.0, 1.2, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    let mut sprites = Vec::new();
    for j in 0..5 {
        for i in 0..9 {
            let (x, y) = (-2.4 + 0.6 * i as f32 + 0.15 * (j % 2) as f32, 0.2 + 0.5 * j as f32);
            let seed = (i * 5 + j) as f32;
            sprites.push(
                VfxSprite::new(0, [x, y, -0.2 + 0.05 * (seed * 1.3).sin()], 0.55)
                    .with_frame(4.0 + (seed * 7.0) % 11.0)
                    .with_spin(seed * 0.7)
                    .with_tint([0.55, 0.53, 0.5])
                    .with_alpha(0.85),
            );
        }
    }
    let vfx = Vfx { sprites: &sprites, ..Vfx::NONE };
    // What the wall costs on this renderer: the median of frames with it less without it, taken
    // by turns; and the fragments its quads cover (each 2·size across, facing the eye, clipped
    // to the screen roughly by its share of it).
    let tan_half = (camera.fov_y * 0.5).tan();
    let fragments: f64 = sprites
        .iter()
        .map(|s| {
            let depth = camera.eye[2] - s.position[2];
            let across = f64::from(2.0 * s.size * side as f32 / (2.0 * depth * tan_half));
            across * across
        })
        .sum();
    eprintln!(
        "the wall: {} sprites, {:.0} fragments shaded and blended at full resolution ({:.1} screens), {:.0} at half",
        sprites.len(),
        fragments,
        fragments / f64::from(side * side),
        fragments / 4.0
    );
    let time = |renderer: &mut Renderer, vfx: Vfx| {
        let start = std::time::Instant::now();
        renderer.draw(&frame(camera, lighting, &scene, vfx)).expect("drawn");
        renderer.finish().expect("finished");
        start.elapsed().as_secs_f64() * 1e3
    };
    // Full, then half resolution, one renderer at a time (each holds its own pipelines).
    let (mut pictures, mut costs) = (Vec::new(), Vec::new());
    for (resolution, name) in [(VfxResolution::Full, "full"), (VfxResolution::Half, "half")] {
        let Some(mut renderer) = open(resolution) else { return };
        let renderer = &mut renderer;
        upload_smoke(renderer);
        let image = renderer.render_image(&frame(camera, lighting, &scene, vfx)).expect("rendered");
        keep(renderer, &format!("smoke-wall-{name}"), &image, side);
        pictures.push(image);
        // Only half resolution draws its passes.
        renderer.draw(&frame(camera, lighting, &scene, vfx)).expect("drawn");
        let drawn = renderer.frame_stats().passes.iter().any(|p| p.pass == "soft half");
        assert_eq!(drawn, name == "half", "{name}: {:?}", renderer.frame_stats().passes);
        assert!(renderer.take_errors().is_empty(), "{name}: {:?}", renderer.take_errors());
        let (mut with, mut without) = (Vec::new(), Vec::new());
        for _ in 0..9 {
            with.push(time(renderer, vfx));
            without.push(time(renderer, Vfx::NONE));
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let (with, without) = (median(&mut with), median(&mut without));
        eprintln!("{name} resolution at {side}²: {with:.1} ms a frame with the wall, {without:.1} ms without");
        costs.push(with - without);
    }
    let (at_full, at_half) = (&pictures[0], &pictures[1]);
    let everywhere = mean_difference(at_full, at_half, side, [0.0, 0.0, 1.0, 1.0]);
    let pillar = mean_difference(at_full, at_half, side, [0.6, 0.15, 0.68, 0.85]);
    let beside = mean_difference(at_full, at_half, side, [0.5, 0.15, 0.55, 0.85]);
    eprintln!("mean difference full → half: everywhere {everywhere:.2}, on the pillar {pillar:.2}, beside it {beside:.2}");
    assert!(everywhere < 6.0, "the half resolution smoke is the full one's, softened: {everywhere}");
    assert!(pillar < 2.0, "nothing of the smoke behind it is laid over the pillar: {pillar}");
    assert!(beside < 10.0, "the smoke beside the pillar keeps up to its edge: {beside}");
    eprintln!("the wall costs {:.1} ms at full resolution, {:.1} ms at half", costs[0], costs[1]);
}

/// A grey smoke screen and a glowing cloud of embers fill the air before a wall in daylight
/// (`Vfx::fog`, `High` with volumetric light): the smoke hides the wall behind it and takes the
/// sun's light, the glowing one lights the air warm; the picture is unchanged away from them, and
/// at `Fallback` (no volume) fog is left out.
#[test]
fn fog_from_effects_fills_the_air_lit_and_glowing() {
    let side = side(160);
    let Some(mut renderer) = renderer(side, |s| s.volumetrics = Volumetrics::Full) else { return };
    let scene = [
        Instance::new([0.0, 2.0, -2.0], [8.0, 4.0, 0.1], [0.5, 0.45, 0.4]).with_pattern(Pattern::Masonry, 0.6),
        Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.4, 0.38, 0.33]).with_pattern(Pattern::Paving, 0.8),
    ];
    let camera = Camera { eye: [0.0, 1.4, 5.0], target: [0.0, 1.2, 0.0], fov_y: 0.8, near: 0.1, far: 80.0, up: Camera::UP };
    let lighting = Lighting::daylight([0.5, 0.6, 0.4]);
    let fog = [
        FogBlob::new([-1.1, 1.2, 0.0], 1.4, 1.6).with_albedo([0.55, 0.55, 0.58]).with_noise(0.6),
        FogBlob::new([1.3, 1.0, 0.0], 1.1, 0.4).with_albedo([0.3, 0.2, 0.15]).with_emission([3.0, 0.9, 0.2]).with_noise(0.4),
        // Behind the camera: culled.
        FogBlob::new([0.0, 1.0, 9.0], 1.0, 5.0),
    ];
    let clear = renderer.render_image(&frame(camera, lighting, &scene, Vfx::NONE)).expect("rendered");
    keep(&renderer, "fog-clear", &clear, side);
    let foggy = renderer.render_image(&frame(camera, lighting, &scene, Vfx { fog: &fog, ..Vfx::NONE })).expect("rendered");
    keep(&renderer, "fog-filled", &foggy, side);
    let corners = [[0.0, 0.0, 0.08, 0.08], [0.92, 0.0, 1.0, 0.08], [0.0, 0.92, 0.08, 1.0], [0.92, 0.92, 1.0, 1.0]];
    if renderer.tier() < Tier::High {
        assert_eq!(differing(&clear, &foggy, side, [0.0, 0.0, 1.0, 1.0], 0), 0, "no fog without the volume");
        return;
    }
    for corner in corners {
        assert!(differing(&clear, &foggy, side, corner, 3) == 0, "no fog at {corner:?}");
    }
    let at = |image: &[u8], x: f32, y: f32| pixel(image, side, (x * side as f32) as u32, (y * side as f32) as u32);
    // The smoke: what is behind it is hidden (the masonry's contrast goes), its own light (the
    // sun's, the sky's) laid over it.
    let region = [0.22, 0.38, 0.38, 0.55];
    let (before, after) = (contrast(&clear, side, region), contrast(&foggy, side, region));
    assert!(after < before * 0.6, "the smoke screen hides the wall behind it: contrast {before} → {after}");
    // The glow: warmer and brighter.
    let (before, after) = (at(&clear, 0.68, 0.5), at(&foggy, 0.68, 0.5));
    assert!(after[0] > before[0] + 15.0 && after[0] - after[2] > before[0] - before[2] + 10.0, "it glows warm: {before:?} → {after:?}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A curves row: size, alpha, glow and erosion over a life.
fn curves_row(size: impl Fn(f32) -> f32, alpha: impl Fn(f32) -> f32, glow: f32) -> VfxRow {
    std::array::from_fn(|i| {
        let u = i as f32 / (VFX_ROW - 1) as f32;
        [size(u), alpha(u), glow * (1.0 - u), 0.6 * u * u]
    })
}

/// A still emitter of book 0 at `origin`: everything else as `tweak` makes it.
fn emitter_at(origin: [f32; 3], tweak: impl FnOnce(&mut VfxEmitter)) -> VfxEmitter {
    let mut e = VfxEmitter {
        origin,
        age: 1.2,
        right: [1.0, 0.0, 0.0],
        scale: 1.0,
        up: [0.0, 1.0, 0.0],
        intensity: 1.0,
        forward: [0.0, 0.0, 1.0],
        keep: 1.0,
        drawn: u32::MAX,
        seed: 0x1234_5678,
        life: [0.8, 1.6],
        speed: [0.3, 0.9],
        size_random: [0.8, 1.2],
        lit: 1.0,
        color: [0.6, 0.55, 0.5],
        soft: -1.0,
        color_end: [0.3, 0.3, 0.3],
        fps: -1.0,
        frame_span: 4.0,
        path: VfxEmitter::NO_PATH,
        ..VfxEmitter::zeroed()
    };
    tweak(&mut e);
    e
}

/// Emitters of every shape, direction and motion, a burst, rates, a path, a cut and thinning.
fn test_emitters() -> (Vec<VfxEmitter>, Vec<VfxRow>) {
    let mut rows = vec![
        curves_row(|u| 0.15 + 0.2 * u, |u| (1.0 - u) * 0.9, 1.5),
        curves_row(|u| 0.1 * (1.0 - u) + 0.02, |_| 1.0, 3.0),
    ];
    // A path bending away behind the fourth.
    rows.push(std::array::from_fn(|i| {
        let ago = 1.0 * i as f32 / (VFX_ROW - 1) as f32;
        [0.6 + 0.8 * ago, 1.4 - 0.3 * ago * ago, 0.2 * ago, if ago < 0.9 { 1.0 } else { 0.0 }]
    }));
    let emitters = vec![
        // A burst from a ball, dragged down by gravity, wandering, turning about its up.
        emitter_at([-0.8, 1.0, 0.0], |e| {
            (e.bursts, e.flags, e.radius) = (40, VfxEmitter::SPHERE, 0.3);
            (e.gravity, e.drag, e.turbulence, e.orbit) = ([0.0, -2.0, 0.0], 1.5, [0.2, 1.3], 0.8);
            // And curling: eddies half a metre across.
            (e.curl, e.curl_evolve) = ([0.4, 0.5], 0.3);
            (e.spin, e.spin_rate, e.ramp) = ([0.0, 3.0], [-1.0, 1.0], 0.0);
        }),
        // A rate up a cone, stretched along its velocity, its frames at a rate.
        emitter_at([0.0, 0.6, 0.0], |e| {
            (e.rate, e.newest, e.rates, e.flags) = (120.0, 143, 144, VfxEmitter::CONE);
            (e.forward, e.right, e.angle, e.spread) = ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 0.4, 0.1);
            (e.stretch, e.fps, e.frame_span, e.curves, e.age) = (0.05, 12.0, 4.0, 1, 1.2);
        }),
        // A ring lying flat round a moving origin, attached, attracted, thinned to 0.6.
        emitter_at([0.8, 0.4, 0.0], |e| {
            (e.bursts, e.rate, e.newest, e.rates) = (20, 50.0, 59, 60);
            (e.flags, e.radius, e.attract, e.keep) =
                (VfxEmitter::RING | VfxEmitter::FLAT | VfxEmitter::ATTACHED, 0.4, 0.7, 0.6);
            e.velocity = [0.5, 0.0, 0.0];
        }),
        // Along a line from where a path says the origin was, a frame's direction, a cut at 70,
        // let go a while ago, inheriting the origin's velocity.
        emitter_at([0.6, 1.4, 0.0], |e| {
            (e.rate, e.newest, e.rates, e.flags) = (300.0, 299, 300, VfxEmitter::LINE | VfxEmitter::FRAME);
            (e.length, e.direction, e.drawn, e.path, e.path_span) = (0.5, [0.0, 0.6, 0.8], 70, 2, 1.0);
            (e.velocity, e.inherit, e.still, e.age, e.life) = ([1.0, 0.0, 0.0], 0.3, 0.2, 1.0, [0.5, 1.0]);
        }),
        // Many: a disc's rate over two chunks and more, any direction.
        emitter_at([0.0, 1.6, -0.5], |e| {
            (e.rate, e.newest, e.rates, e.flags, e.radius) =
                (500.0, 699, 700, VfxEmitter::DISC | VfxEmitter::RANDOM, 0.6);
            (e.life, e.age, e.soft) = ([0.6, 1.4], 1.4, 0.25);
        }),
    ];
    (emitters, rows)
}

/// The same emitters drawn with their sprites made on the GPU and on the CPU: the GPU's are the
/// CPU's (every position, size, colour, frame, within a float's rounding), sorted farthest first
/// within each chunk, and the pictures are the same. At `Fallback` the CPU's are drawn.
#[test]
fn emitters_expanded_on_the_gpu_are_the_cpu_s_particles() {
    let open = |compute| {
        renderer(SIZE, |s| {
            s.vfx_compute = compute;
            s.fill = 1e6;
        })
    };
    let (layers, books, ramps) = library_layers();
    let slices: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();
    let library = VfxLibrary { size: 64, layers: VfxLayers::Rgba8(&slices), books: &books, ramps: &ramps };
    let (emitters, rows) = test_emitters();
    let wall = [Instance::new([0.0, 1.0, -1.5], [6.0, 6.0, 0.05], [0.3, 0.3, 0.3]).with_pattern(Pattern::Plain, 1.0)];
    let vfx = Vfx { emitters: &emitters, rows: &rows, ..Vfx::NONE };
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    // On the CPU, then on the GPU, one renderer at a time (each holds its own pipelines).
    let Some(mut cpu) = open(false) else { return };
    cpu.upload_vfx(&library);
    let plain = cpu.render_image(&frame(front_camera(), lighting, &wall, Vfx::NONE)).expect("rendered");
    let on_cpu = cpu.render_image(&frame(front_camera(), lighting, &wall, vfx)).expect("rendered");
    keep(&cpu, "emitters-cpu", &on_cpu, SIZE);
    let drawn = differing(&plain, &on_cpu, SIZE, [0.0, 0.0, 1.0, 1.0], 8);
    assert!(drawn > (SIZE * SIZE / 8) as usize, "the emitters draw: {drawn} pixels");
    assert!(cpu.take_errors().is_empty(), "{:?}", cpu.take_errors());
    drop(cpu);
    let Some(mut gpu) = open(true) else { return };
    gpu.upload_vfx(&library);
    if gpu.tier() < Tier::High {
        assert!(gpu.vfx.emitted().is_none(), "no compute at Fallback");
        return;
    }
    let on_gpu = gpu.render_image(&frame(front_camera(), lighting, &wall, vfx)).expect("rendered");
    keep(&gpu, "emitters-gpu", &on_gpu, SIZE);
    assert!(gpu.take_errors().is_empty(), "{:?}", gpu.take_errors());
    let difference = mean_difference(&on_cpu, &on_gpu, SIZE, [0.0, 0.0, 1.0, 1.0]);
    assert!(difference < 1.5, "the GPU's picture is the CPU's: {difference}");

    let (buffer, chunks, records) = gpu.vfx.emitted().expect("expanded on the GPU");
    let bytes = read_buffer(&gpu, buffer);
    let made: &[VfxSprite] = bytemuck::cast_slice(&bytes);
    assert_eq!(records.len(), emitters.len(), "every emitter is in view");
    let eye = front_camera().eye;
    let (mut compared, mut worst) = (0, 0.0f32);
    for (i, e) in records.iter().enumerate() {
        let mut theirs: Vec<VfxSprite> = Vec::new();
        for chunk in chunks.iter().filter(|c| c.emitter == i as u32) {
            let slots = &made[chunk.base as usize..(chunk.base + chunk.count) as usize];
            let live: Vec<&VfxSprite> = slots.iter().filter(|s| s.size > 0.0).collect();
            // Farthest first along the view (the camera looks down -z).
            let depths: Vec<f32> = live.iter().map(|s| eye[2] - s.position[2]).collect();
            assert!(depths.windows(2).all(|w| w[0] >= w[1] - 1e-5), "emitter {i}: a chunk is sorted farthest first");
            assert!(
                slots.iter().take_while(|s| s.size <= 0.0).count() + live.len() == slots.len(),
                "nothing is at the back"
            );
            theirs.extend(live.into_iter().copied());
        }
        let mut ours = Vec::new();
        e.expand(&rows, &mut ours);
        assert_eq!(theirs.len(), ours.len(), "emitter {i}: as many sprites on the GPU as on the CPU");
        assert!(!ours.is_empty(), "emitter {i} draws");
        let by_seed = |a: &VfxSprite, b: &VfxSprite| a.seed.total_cmp(&b.seed);
        theirs.sort_by(by_seed);
        ours.sort_by(by_seed);
        for (a, b) in theirs.iter().zip(&ours) {
            let mut near = |x: f32, y: f32, by: f32| {
                let off = (x - y).abs() / (1.0 + y.abs());
                worst = worst.max(off);
                off <= by
            };
            let fields = |s: &VfxSprite| {
                let mut v =
                    vec![s.size, s.alpha, s.spin, s.frame, s.ramp, s.emissive, s.erosion, s.seed, s.soft, s.lit];
                v.extend(s.position.iter().chain(&s.tint).chain(&s.axis));
                v
            };
            assert_eq!(a.book, b.book, "emitter {i}: the book");
            assert!(
                fields(a).iter().zip(fields(b)).all(|(&x, y)| near(x, y, 2e-4)),
                "emitter {i}: the GPU's sprite is the CPU's:\n{a:?}\n{b:?}"
            );
            compared += 1;
        }
    }
    eprintln!("{compared} sprites compared, the largest difference {worst:e} (relative)");
}

/// `buffer` read back from `renderer`'s GPU (tests only).
fn read_buffer(renderer: &Renderer, buffer: &wgpu::Buffer) -> Vec<u8> {
    let readback = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
    renderer.queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    renderer.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
    let bytes = readback.slice(..).get_mapped_range().unwrap().to_vec();
    bytes
}

/// A smoke field of 20 000 particles (twenty columns of a thousand a second, living a second),
/// drawn with its sprites made on the GPU and on the CPU: what each costs the CPU a frame (the
/// particles' evaluation, sorting, budgeting and uploading against a few records), and the
/// pictures, the same.
#[test]
fn twenty_thousand_particles_expanded_on_the_gpu_cost_the_cpu_a_few_records() {
    let side = side(192);
    let open = |compute| {
        renderer(side, |s| {
            s.vfx_compute = compute;
            s.fill = 1e6;
            s.msaa = false;
        })
    };
    let rows = vec![curves_row(|u| 0.12 + 0.25 * u, |u| (4.0 * u).min(1.0) * (1.0 - u) * 0.5, 0.0)];
    let emitters: Vec<VfxEmitter> = (0..20)
        .map(|i| {
            let (x, z) = (-2.4 + 0.25 * i as f32, -0.6 + 0.3 * (i % 3) as f32);
            emitter_at([x, 0.1, z], |e| {
                (e.rate, e.newest, e.rates, e.age, e.life) = (1000.0, 2999, 1000, 3.0, [0.999, 1.0]);
                (e.flags, e.radius, e.speed, e.gravity, e.drag) =
                    (VfxEmitter::DISC, 0.15, [0.2, 0.5], [0.0, 1.6, 0.0], 0.8);
                (e.turbulence, e.frame_span, e.color, e.color_end) =
                    ([0.15, 0.8], 15.0, [0.55, 0.53, 0.5], [0.4, 0.4, 0.4]);
                e.seed = 77 + i;
            })
        })
        .collect();
    let candidates: u32 = emitters.iter().map(VfxEmitter::candidates).sum();
    let scene = [
        Instance::new([0.0, 2.0, -1.5], [8.0, 4.0, 0.1], [0.5, 0.45, 0.4]).with_pattern(Pattern::Masonry, 0.6),
        Instance::new([0.0, -0.05, 0.0], [8.0, 0.05, 8.0], [0.4, 0.38, 0.33]).with_pattern(Pattern::Paving, 0.8),
    ];
    let camera =
        Camera { eye: [0.0, 1.2, 4.0], target: [0.0, 1.0, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    let vfx = Vfx { emitters: &emitters, rows: &rows, ..Vfx::NONE };
    // The CPU's time a frame: the particles worked out alone (what the CPU path adds), and the
    // whole of a frame's drawing on the CPU (the GPU's work waited for outside of it).
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let time = |renderer: &mut Renderer, vfx: Vfx| {
        renderer.finish().expect("finished");
        let start = std::time::Instant::now();
        renderer.draw(&frame(camera, lighting, &scene, vfx)).expect("drawn");
        let cpu = start.elapsed().as_secs_f64() * 1e3;
        renderer.finish().expect("finished");
        cpu
    };
    // Expanded on the GPU, then on the CPU, one renderer at a time (each holds its own pipelines):
    // each draws the field, then is timed.
    let (mut pictures, mut costs, mut slots) = (Vec::new(), Vec::new(), 0);
    for (compute, name) in [(true, "GPU"), (false, "CPU")] {
        let Some(mut renderer) = open(compute) else { return };
        let renderer = &mut renderer;
        if compute && renderer.tier() < Tier::High {
            return;
        }
        upload_smoke(renderer);
        let image = renderer.render_image(&frame(camera, lighting, &scene, vfx)).expect("rendered");
        keep(renderer, &format!("smoke-field-{}", name.to_lowercase()), &image, side);
        assert!(renderer.take_errors().is_empty(), "{}: {:?}", name.to_lowercase(), renderer.take_errors());
        pictures.push(image);
        if compute {
            slots = renderer.vfx.emitted_depths().len() as u32;
        }
        let with = median((0..9).map(|_| time(renderer, vfx)).collect());
        let without = median((0..9).map(|_| time(renderer, Vfx::NONE)).collect());
        eprintln!("expanded on the {name}: {with:.2} ms of the CPU a frame with the field, {without:.2} ms without");
        costs.push(with - without);
    }
    let difference = mean_difference(&pictures[0], &pictures[1], side, [0.0, 0.0, 1.0, 1.0]);
    eprintln!("mean difference GPU → CPU: {difference:.2}");
    assert!(difference < 2.0, "the GPU's field is the CPU's: {difference}");
    assert_eq!(slots, candidates, "every candidate expanded");
    // At half resolution, the GPU's sprites are drawn there as the frame's own are.
    let Some(mut half) = renderer(side, |s| {
        (s.fill, s.msaa, s.vfx_resolution) = (1e6, false, VfxResolution::Half);
    }) else {
        return;
    };
    upload_smoke(&mut half);
    let at_half = half.render_image(&frame(camera, lighting, &scene, vfx)).expect("rendered");
    keep(&half, "smoke-field-gpu-half", &at_half, side);
    half.draw(&frame(camera, lighting, &scene, vfx)).expect("drawn");
    assert!(half.frame_stats().passes.iter().any(|p| p.pass == "soft half"), "{:?}", half.frame_stats().passes);
    let softened = mean_difference(&pictures[0], &at_half, side, [0.0, 0.0, 1.0, 1.0]);
    eprintln!("mean difference full → half resolution: {softened:.2}");
    assert!(softened < 4.0, "the half resolution field is the full one's, softened: {softened}");
    assert!(half.take_errors().is_empty(), "{:?}", half.take_errors());
    drop(half);

    let mut made = Vec::with_capacity(candidates as usize);
    let expand = median(
        (0..9)
            .map(|_| {
                made.clear();
                let start = std::time::Instant::now();
                emitters.iter().for_each(|e| e.expand(&rows, &mut made));
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect(),
    );
    let drawn = made.len();
    eprintln!(
        "{candidates} candidates, {drawn} drawn: worked out on the CPU in {expand:.2} ms; the field costs the CPU {:.2} ms \
         a frame expanded on the GPU, {:.2} ms on the CPU ({} bytes of records and rows against {} of sprites)",
        costs[0],
        costs[1],
        emitters.len() * size_of::<VfxEmitter>() + rows.len() * size_of::<VfxRow>(),
        drawn * size_of::<VfxSprite>(),
    );
}

/// A lit material (`VfxMaterial::lit`) is a body in the scene's light: a sphere of it with the sun
/// from its right is brighter on its right than on its left, as its unlit twin (a glow, the same
/// all round) is not.
#[test]
fn a_lit_material_is_shaded_by_the_sun_as_a_body_is() {
    let side = side(128);
    let Some(mut renderer) = renderer(side, |_| {}) else { return };
    upload_smoke(&mut renderer);
    let wall = [Instance::new([0.0, 1.0, -2.0], [8.0, 6.0, 0.1], [0.05, 0.05, 0.05]).with_pattern(Pattern::Plain, 1.0)];
    let camera = Camera { eye: [0.0, 1.0, 3.0], target: [0.0, 1.0, 0.0], fov_y: 0.6, near: 0.1, far: 60.0, up: Camera::UP };
    // The sun from the right, a little in front.
    let lighting = Lighting::daylight([0.8, 0.5, 0.3]);
    let s = 0.6;
    let meshes =
        [VfxMesh::new(VfxShape::Sphere, [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 1.0, 0.0, 1.0]], 0)
            .with_color([0.5, 0.45, 0.4, 1.0])];
    let shade = |material: VfxMaterial, renderer: &mut Renderer, name: &str| {
        // A closed body shows its outside alone (its inside, drawn too, would be laid over it unsorted).
        let materials = [material.with_opacity(1.0).with_shape(0.0, 0.0, 0.0).one_sided()];
        let image =
            renderer.render_image(&frame(camera, lighting, &wall, Vfx { meshes: &meshes, materials: &materials, ..Vfx::NONE })).expect("rendered");
        keep(renderer, name, &image, side);
        let luma = |p: [f32; 3]| p[0] * 0.2126 + p[1] * 0.7152 + p[2] * 0.0722;
        // A patch on each side, the mean of it.
        let patch = |x: u32| (0..5).flat_map(|j| (0..5).map(move |i| (i, j))).map(|(i, j)| luma(pixel(&image, side, x + i - 2, side / 2 + j * side / 16))).sum::<f32>() / 25.0;
        let (left, right) = (patch(side / 2 - side / 5), patch(side / 2 + side / 5));
        eprintln!("{name}: left {left}, right {right}");
        (left, right)
    };
    let (left, right) = shade(VfxMaterial::new(2, 0, 0, 1.0).lit(1.0, 0.0), &mut renderer, "lit-sphere");
    let (glow_left, glow_right) = shade(VfxMaterial::new(2, 0, 0, 1.0), &mut renderer, "unlit-sphere");
    // (Its texture differs a little from side to side: the glow's difference is that alone.)
    assert!(right - left > (glow_right - glow_left).abs() + 50.0, "lit by the sun from its right: {left} → {right}, as a glow {glow_left} → {glow_right}");
    // With relief it is drawn, and differs from the smooth body.
    let (l2, r2) = shade(VfxMaterial::new(2, 0, 0, 1.0).lit(1.0, 0.2), &mut renderer, "relief-sphere");
    assert!(r2 > l2 && l2.is_finite(), "relief keeps it lit from its right: {l2} {r2}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A splatter covers the ground in its own colour, thickest at its middle and in drops round it,
/// and leaves the ground between them and past its rim as it was.
#[test]
fn a_splatter_lies_on_the_ground_in_its_own_colour_and_in_drops() {
    let side = side(128);
    let Some(mut renderer) = renderer(side, |_| {}) else { return };
    let ground = [Instance::new([0.0, -0.05, 0.0], [10.0, 0.05, 10.0], [0.5, 0.45, 0.38]).with_pattern(Pattern::Plain, 1.0)];
    let camera = Camera { eye: [0.0, 4.0, 0.5], target: [0.0, 0.0, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    let plain = renderer.render_image(&frame(camera, lighting, &ground, Vfx::NONE)).expect("rendered");
    let mut covered = Vec::new();
    for seed in [1, 7, 90] {
        let blood = [crate::Decal::on(crate::DecalKind::Splatter, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3.0, 3.0)
            .with_color([0.05, 0.003, 0.003])
            .with_seed(seed)
            .with_depth(0.4)];
        let marked = renderer.render_image(&frame(camera, lighting, &ground, Vfx { decals: &blood, ..Vfx::NONE })).expect("rendered");
        keep(&renderer, &format!("splatter-{seed}"), &marked, side);
        if renderer.tier() != Tier::High {
            continue;
        }
        let red = |x: u32, y: u32| {
            let (m, p) = (pixel(&marked, side, x, y), pixel(&plain, side, x, y));
            m[1] < p[1] * 0.7 && m[0] > m[1] * 1.3
        };
        let of = |all: Vec<(u32, u32)>| all.iter().filter(|(x, y)| red(*x, *y)).count() as f32 / all.len() as f32;
        let ring = |least: f32, most: f32| -> Vec<(u32, u32)> {
            let c = side as f32 / 2.0;
            let at = |x: u32, y: u32| ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt() / side as f32;
            (0..side).flat_map(|y| (0..side).map(move |x| (x, y))).filter(|&(x, y)| (least..most).contains(&at(x, y))).collect()
        };
        let (heart, round, past) = (of(ring(0.0, 0.05)), of(ring(0.2, 0.34)), of(ring(0.48, 0.6)));
        assert!(heart > 0.8, "seed {seed}: thick at its middle: {heart}");
        assert!((0.01..0.5).contains(&round), "seed {seed}: in drops round it: {round}");
        assert_eq!(past, 0.0, "seed {seed}: nothing past its rim");
        covered.push(marked);
    }
    assert!(covered.windows(2).all(|w| w[0] != w[1]), "no two alike");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// An effect's mark handed over with the frame (`Vfx::decals`) is projected onto the ground it
/// lies on at `High`, charring it, its embers glowing; it goes with the frame; and where the
/// renderer draws no decals (`Fallback`) the ground is as it was.
#[test]
fn an_effects_scorch_is_laid_on_the_ground_where_decals_are_drawn() {
    let side = side(128);
    let Some(mut renderer) = renderer(side, |_| {}) else { return };
    let ground = [Instance::new([0.0, -0.05, 0.0], [10.0, 0.05, 10.0], [0.5, 0.45, 0.38]).with_pattern(Pattern::Plain, 1.0)];
    let camera = Camera { eye: [0.0, 4.0, 3.0], target: [0.0, 0.0, 0.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
    let lighting = Lighting::daylight([0.5, 0.7, 0.5]);
    let luma = |p: [f32; 3]| p[0] * 0.2126 + p[1] * 0.7152 + p[2] * 0.0722;
    let middle = |image: &[u8]| luma(pixel(image, side, side / 2, side / 2));
    let plain = renderer.render_image(&frame(camera, lighting, &ground, Vfx::NONE)).expect("rendered");
    let scorch = [crate::Decal::on(crate::DecalKind::Scorch, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3.0, 3.0)
        .with_color([0.02, 0.016, 0.014])
        .with_depth(0.4)];
    let marked = renderer.render_image(&frame(camera, lighting, &ground, Vfx { decals: &scorch, ..Vfx::NONE })).expect("rendered");
    keep(&renderer, "scorch", &marked, side);
    let glowing = [scorch[0].with_glow([3.0, 0.9, 0.15])];
    let hot = renderer.render_image(&frame(camera, lighting, &ground, Vfx { decals: &glowing, ..Vfx::NONE })).expect("rendered");
    keep(&renderer, "scorch-hot", &hot, side);
    let after = renderer.render_image(&frame(camera, lighting, &ground, Vfx::NONE)).expect("rendered");
    let corner = |image: &[u8]| luma(pixel(image, side, 2, 2));
    if renderer.tier() == Tier::High {
        assert!(middle(&marked) < middle(&plain) * 0.6, "charred: {} → {}", middle(&plain), middle(&marked));
        let glow: f32 = (0..side).flat_map(|y| (0..side).map(move |x| (x, y))).map(|(x, y)| {
            let (a, b) = (pixel(&hot, side, x, y), pixel(&marked, side, x, y));
            (a[0] - b[0]).max(0.0) - (a[2] - b[2]).max(0.0) * 0.5
        }).sum();
        assert!(glow > 200.0, "its embers glow warm: {glow}");
        assert!((corner(&marked) - corner(&plain)).abs() < 3.0, "nothing past its rim");
    } else {
        assert!((middle(&marked) - middle(&plain)).abs() < 3.0, "no decals at {:?}", renderer.tier());
    }
    assert!((middle(&after) - middle(&plain)).abs() < 3.0, "gone with the frame it was handed over in");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}
