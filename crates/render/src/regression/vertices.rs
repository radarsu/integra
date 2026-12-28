//! Regressions for vertex formats and passes: packed vertices drawing what unpacked ones draw, and
//! drawing depth first drawing the same picture, over one scene of every kind of vertex.

use super::*;

/// A grid of `n` × `n` cells, its vertices made by `vertex` from where they are across it (0..1
/// each way, the second towards +z), wound counter-clockwise seen from +y.
fn grid(n: u32, vertex: impl Fn(f32, f32) -> MeshVertex) -> (Vec<MeshVertex>, Vec<u32>) {
    let vertices = (0..=n).flat_map(|j| (0..=n).map(move |i| (i, j))).map(|(i, j)| vertex(i as f32 / n as f32, j as f32 / n as f32));
    let at = |i: u32, j: u32| j * (n + 1) + i;
    let indices = (0..n)
        .flat_map(|j| (0..n).map(move |i| (i, j)))
        .flat_map(|(i, j)| [at(i, j), at(i, j + 1), at(i + 1, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)])
        .collect();
    (vertices.collect(), indices)
}

/// `mesh`'s placement scaled by `scale` at `at`, tinted (rgb) and glossed (a) as `color`.
fn at(x: f32, y: f32, z: f32, scale: f32, color: [f32; 4]) -> MeshInstance {
    let mut instance = placed(x, y, z);
    for (c, column) in instance.transform.iter_mut().take(3).enumerate() {
        column[c] = scale;
    }
    MeshInstance { color, ..instance }
}

/// What [`vertex_scene`] draws: transient batches, and retained sets (merged).
struct VertexScene {
    transient: Vec<(MeshId, Vec<MeshInstance>)>,
    retained: Vec<MeshInstancesId>,
}

impl VertexScene {
    fn batches(&self) -> Vec<MeshBatch<'_>> {
        let transient = self.transient.iter().map(|(mesh, instances)| MeshBatch::Transient { mesh: *mesh, instances });
        transient.chain(self.retained.iter().map(|&id| MeshBatch::Retained(id))).collect()
    }
}

/// Every shading's mesh, each with colours, occlusion, sway and params of its own: wavy ground,
/// stones with moss, plain balls (merged with tints past 1, and transient), a bark trunk, leaf
/// and needle cards, a tuft of blade cards, water over the ground, a building's face, and an
/// impostor baked of a stone and the leaves.
fn vertex_scene(renderer: &mut Renderer) -> VertexScene {
    use std::f32::consts::TAU;
    let wave = |x: f32, z: f32| 0.15 * (x * 1.3).sin() * (z * 0.9).cos();
    let (ground, indices) = grid(16, |u, v| {
        let (x, z) = (u * 8.0 - 4.0, v * 6.0 - 4.0);
        let (dx, dz) = (0.15 * 1.3 * (x * 1.3).cos() * (z * 0.9).cos(), -0.15 * 0.9 * (x * 1.3).sin() * (z * 0.9).sin());
        MeshVertex {
            occlusion: 0.6 + 0.4 * u,
            params: [u * (1.0 - v), (1.0 - u) * v, u * v],
            ..MeshVertex::new([x, wave(x, z), z], [-dx, 1.0, -dz], [0.35 + 0.2 * u, 0.3 + 0.1 * v, 0.2])
        }
    });
    let ground = renderer.upload_mesh(&ground, &indices, Shading::Ground);
    let ball = |moss: bool| {
        let data = mesh::sphere(10, 16);
        let vertices: Vec<MeshVertex> = data
            .vertices
            .iter()
            .map(|v| {
                let n = v.normal;
                MeshVertex {
                    occlusion: 0.5 + 0.5 * n[1].max(0.0),
                    params: [if moss { n[1].max(0.0) } else { 0.0 }, 0.0, 0.0],
                    ..MeshVertex::new(v.position, n, [0.5 + 0.4 * n[0], 0.45 + 0.3 * n[1], 0.02 + 0.03 * n[2].abs()])
                }
            })
            .collect();
        (vertices, data.indices.iter().map(|&i| i as u32).collect::<Vec<u32>>())
    };
    let (stone_vertices, stone_indices) = ball(true);
    let stone = renderer.upload_mesh(&stone_vertices, &stone_indices, Shading::Stone);
    let (plain_vertices, plain_indices) = ball(false);
    let plain = renderer.upload_mesh(&plain_vertices, &plain_indices, Shading::Plain);
    // A trunk: params metres around and along it.
    let (segments, rows) = (12u32, 6u32);
    let mut bark = Vec::new();
    for j in 0..=rows {
        for i in 0..=segments {
            let (angle, y) = (i as f32 / segments as f32 * TAU, j as f32 / rows as f32 * 2.2);
            let (c, s) = (angle.cos(), angle.sin());
            let radius = 0.16 - 0.03 * y / 2.2;
            bark.push(MeshVertex {
                occlusion: 0.7 + 0.1 * y,
                sway: 0.05 * y,
                params: [angle * radius, y, 0.0],
                ..MeshVertex::new([radius * c, y, radius * s], [c, 0.1, s], [0.25, 0.18, 0.12])
            });
        }
    }
    let at_ring = |i: u32, j: u32| j * (segments + 1) + i;
    let bark_indices: Vec<u32> = (0..rows)
        .flat_map(|j| (0..segments).map(move |i| (i, j)))
        .flat_map(|(i, j)| [at_ring(i, j), at_ring(i, j + 1), at_ring(i + 1, j), at_ring(i + 1, j), at_ring(i, j + 1), at_ring(i + 1, j + 1)])
        .collect();
    let bark = renderer.upload_mesh(&bark, &bark_indices, Shading::Bark);
    // A crown of leaf and needle cards round a point, their normals out of it.
    let (mut leaves, mut leaf_indices) = (Vec::new(), Vec::new());
    for k in 0..8u32 {
        let angle = k as f32 / 8.0 * TAU;
        let (c, s) = (angle.cos(), angle.sin());
        let centre = [0.35 * c, 2.0 + 0.1 * (k % 3) as f32, 0.35 * s];
        let base = leaves.len() as u32;
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let position = [centre[0] + (u - 0.5) * 0.8 * -s, centre[1] + (v - 0.5) * 0.8, centre[2] + (u - 0.5) * 0.8 * c];
            leaves.push(MeshVertex {
                occlusion: 0.5 + 0.5 * v,
                sway: 0.4 * v,
                params: [u + k as f32, v + 2.0, (k % 2) as f32],
                ..MeshVertex::new(position, [c, 0.4, s], [0.12, 0.3 + 0.02 * k as f32, 0.08])
            });
        }
        leaf_indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    let leaves = renderer.upload_mesh(&leaves, &leaf_indices, Shading::Foliage);
    // A tuft of blades, two centimetres wide, each two vertices across per row.
    let (mut blades, mut blade_indices) = (Vec::new(), Vec::new());
    for b in 0..12u32 {
        let angle = b as f32 * 2.4;
        let (c, s) = (angle.cos(), angle.sin());
        let root = [0.25 * c, 0.0, 0.25 * s];
        let side = [-s * 0.02, 0.0, c * 0.02];
        let base = blades.len() as u32;
        for row in 0..4u32 {
            let v = row as f32 / 3.0;
            for u in [0.0, 1.0] {
                let position = [root[0] + c * 0.2 * v * v + side[0] * u, 0.8 * v, root[2] + s * 0.2 * v * v + side[2] * u];
                blades.push(MeshVertex {
                    occlusion: 0.6 + 0.4 * v,
                    sway: v * v,
                    params: [u + 3.0 * b as f32, v + 7.0, 2.0],
                    ..MeshVertex::new(position, [c, 1.0, s], [0.2, 0.35, 0.1])
                });
            }
            if row < 3 {
                let r = base + row * 2;
                blade_indices.extend([r, r + 1, r + 3, r, r + 3, r + 2]);
            }
        }
    }
    let blades = renderer.upload_mesh(&blades, &blade_indices, Shading::Foliage);
    let (water, water_indices) = grid(6, |u, v| MeshVertex {
        params: [0.05 + 0.4 * u * v, if u == 0.0 || v == 0.0 { 1.0 } else { 0.0 }, 0.0],
        ..MeshVertex::new([u * 3.0 - 1.0, 0.08, v * 2.0 - 0.5], [0.0, 1.0, 0.0], [0.05, 0.18, 0.2])
    });
    let water = renderer.upload_mesh(&water, &water_indices, Shading::Water);
    let built = Built {
        pattern: Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: true,
        seed: 7,
        ground: -1.5,
    };
    let (built_vertices, built_indices) = built_quad(&built);
    let built_vertices: Vec<BuiltVertex> =
        built_vertices.into_iter().enumerate().map(|(k, v)| v.with_light(0.6 + 0.1 * k as f32, 0.8)).collect();
    let built = renderer.upload_built(&built_vertices, &built_indices);
    // Curved scanned geometry exercises interior quantization values, tiled UVs, shadows,
    // prepass normals and the textured impostor bake, alongside the procedural shadings.
    let mut textured_vertices = plain_vertices.clone();
    for v in &mut textured_vertices {
        v.params = [v.position[0] * 1.3 - 0.4, v.position[1] * 0.7 + 0.1, 0.0];
        v.color = [0.8, 0.9, 1.0];
    }
    let mut maps = crate::scenery::tests::maps(32, [160, 135, 100]);
    for (i, pixel) in maps.surface.as_mut().unwrap().base_color.chunks_exact_mut(4).enumerate() {
        pixel[0] = 60 + (i % 32) as u8 * 5;
        pixel[1] = 60 + (i / 32) as u8 * 5;
    }
    let maps = renderer.upload_surface_maps(&maps).unwrap();
    let textured = renderer.upload_textured_mesh(&textured_vertices, &plain_indices, maps).unwrap();
    let impostor = renderer.bake_impostor(&[stone, leaves]).expect("every tier bakes impostors");
    let textured_impostor = renderer.bake_impostor(&[textured]).expect("textured impostor");
    let white = [1.0, 1.0, 1.0, 0.3];
    let retained = vec![
        renderer.upload_mesh_instances(ground, &[at(0.0, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0, 0.0]), at(0.0, 0.0, -6.0, 1.0, [0.9, 1.0, 0.9, 0.0])]),
        renderer.upload_mesh_instances(stone, &[at(-2.5, 0.3, 0.5, 0.45, white), at(-1.6, 0.2, 1.2, 0.3, [1.2, 1.1, 1.0, 0.3])]),
        renderer.upload_mesh_instances(plain, &[at(2.2, 0.35, 0.8, 0.35, [1.6, 1.3, 1.0, 0.6]), at(2.9, 0.3, -0.2, 0.3, [0.8, 1.9, 1.2, 0.6])]),
    ];
    let transient = vec![
        (textured, vec![at(0.1, 0.5, -1.8, 0.5, white)]),
        (textured_impostor, vec![at(0.9, 0.5, -3.0, 0.5, white)]),
        (stone, vec![at(-0.9, 0.25, 1.8, 0.3, white)]),
        (plain, vec![at(1.2, 0.3, 1.9, 0.3, [1.0, 0.9, 0.8, 0.8])]),
        (bark, vec![at(-1.2, 0.0, -1.0, 1.0, white)]),
        (leaves, vec![at(-1.2, 0.0, -1.0, 1.0, [1.0, 1.0, 1.0, 0.2])]),
        (blades, vec![at(0.3, 0.0, 2.2, 1.0, [1.0, 1.0, 1.0, 0.1]), at(-0.4, 0.0, 2.6, 0.8, [1.0, 1.0, 1.0, 0.1])]),
        (water, vec![at(0.0, 0.0, 0.0, 1.0, [1.0, 1.0, 1.0, 0.5])]),
        (built, vec![at(1.8, 0.45, -2.0, 0.3, [1.0, 1.0, 1.0, 0.2])]),
        (impostor, vec![at(-2.8, 0.0, -2.5, 1.0, [1.0, 1.0, 1.0, 0.0])]),
    ];
    VertexScene { transient, retained }
}

/// How far a packed renderer's picture of [`vertex_scene`] may be off an unpacked one's, per
/// channel of the 8-bit output. The 8-bit sRGB vertex colours are within half a code of the f32
/// ones (what a texture's albedo is), octahedral normals and half floats far closer: nearly every
/// pixel is within [`PACKED_NEAR`]. Only where a value lands the other side of a rounding in a
/// stored 8-bit target does a pixel move further: an impostor's baked atlas (its normal, its
/// coverage at the edge), which then shades a few pixels of the card differently, and a pixel
/// at its edge may show the card or what is behind it.
const PACKED_NEAR: u8 = 2;
/// The share of pixels further off than [`PACKED_NEAR`], at most.
const PACKED_FAR_SHARE: f32 = 0.002;
const PACKED_MOST: u8 = 32;
const PACKED_MEAN: f32 = 0.05;

/// Static meshes' packed vertices (`Settings::packed_vertices`) draw every shading as unpacked
/// ones do (within [`PACKED_NEAR`] nearly everywhere: see there), and take less of the GPU's memory.
/// `INTEGRA_VERTEX_IMAGES` names a directory to write both pictures and their difference to.
#[test]
fn packed_vertices_draw_what_unpacked_ones_draw() {
    let (width, height) = (256u32, 160u32);
    let base = Settings { shadow_resolution: 256, image_samples: 1, ..Settings::default() };
    let open = |packed_vertices| pollster::block_on(Renderer::headless(width, height, Settings { packed_vertices, ..base }));
    // One renderer at a time, packed then unpacked: each holds its own pipelines.
    let (mut images, mut bytes, mut packed, mut empty, mut tier) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), None);
    for packed_vertices in [true, false] {
        let Ok(mut renderer) = open(packed_vertices) else { return eprintln!("skipped: no adapter") };
        renderer.capture_errors();
        let before = renderer.gpu_memory().part(GpuUse::Meshes).buffer_bytes;
        let scene = vertex_scene(&mut renderer);
        bytes.push(renderer.gpu_memory().part(GpuUse::Meshes).buffer_bytes - before);
        let batches = scene.batches();
        // (Aimed past `Camera::SUBJECT_REACH`, so no foliage is cleared from the way to a subject.)
        let camera = Camera { eye: [0.0, 2.6, 6.5], target: [0.0, -3.1, -13.0], fov_y: 0.9, near: 0.1, far: 60.0, up: Camera::UP };
        let frame = Frame { camera, meshes: &batches, wind: [1.5, 0.5], time: 2.0, ..frame(&[]) };
        images.push(renderer.render_image(&frame).expect("draws"));
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        packed.push(renderer.settings().packed_vertices);
        tier.get_or_insert(renderer.tier());
        if !packed_vertices {
            // The sky alone, to compare the scene with.
            empty = renderer.render_image(&super::frame(&[])).expect("draws");
        }
    }
    assert_eq!(packed, [true, false]);
    let (a, b) = (&images[0], &images[1]);
    let most = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
    let mean = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f32).sum::<f32>() / a.len() as f32;
    let differ = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p != q).count();
    let far = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > PACKED_NEAR)).count();
    let far_share = far as f32 / (width * height) as f32;
    let sky = mean_difference(a, &empty);
    eprintln!(
        "packed vs unpacked ({:?}): most {most}, mean {mean:.4}, {differ} of {} pixels differ, {far} by more than {PACKED_NEAR}; the scene differs from the sky by {sky:.1}; \
         mesh buffers {} bytes packed, {} unpacked",
        tier.unwrap(),
        width * height,
        bytes[0],
        bytes[1]
    );
    write_images(
        "INTEGRA_VERTEX_IMAGES",
        &[("unpacked", b), ("packed", a), ("difference-x16", &difference_image(a, b, 16.0))],
        width,
        height,
    );
    assert!(sky > 5.0, "the scene is drawn ({sky})");
    assert!(most <= PACKED_MOST && mean <= PACKED_MEAN, "packed vertices differ by up to {most}, {mean} on average");
    assert!(far_share <= PACKED_FAR_SHARE, "{far} pixels differ by more than {PACKED_NEAR}");
    assert!(bytes[0] < bytes[1], "packed meshes take {} bytes, unpacked {}", bytes[0], bytes[1]);
}

/// Drawing the ground's and the foliage's depth first (`Settings::depth_first`) draws the same
/// picture as without: every shading of [`vertex_scene`], leaf cards with their coverage, the
/// ground under and behind them. Only a sample whose leaf coverage lands on the other side of a
/// rounding may differ. `INTEGRA_DEPTH_FIRST_IMAGES` names a directory to write both pictures
/// and their difference to.
#[test]
fn drawing_depth_first_draws_the_same_picture() {
    let (width, height) = (256u32, 160u32);
    let base = Settings { shadow_resolution: 256, image_samples: 1, ..Settings::default() };
    let open = |depth_first| pollster::block_on(Renderer::headless(width, height, Settings { depth_first, ..base }));
    // One renderer at a time, depth first then plain: each holds its own pipelines.
    let (mut images, mut counted, mut empty, mut tier) = (Vec::new(), Vec::new(), Vec::new(), None);
    for depth_first in [true, false] {
        let Ok(mut renderer) = open(depth_first) else { return eprintln!("skipped: no adapter") };
        renderer.capture_errors();
        let scene = vertex_scene(&mut renderer);
        let batches = scene.batches();
        // (Aimed past `Camera::SUBJECT_REACH`, so no foliage is cleared from the way to a subject.)
        let camera = Camera { eye: [0.0, 2.6, 6.5], target: [0.0, -3.1, -13.0], fov_y: 0.9, near: 0.1, far: 60.0, up: Camera::UP };
        let frame = Frame { camera, meshes: &batches, wind: [1.5, 0.5], time: 2.0, ..frame(&[]) };
        images.push(renderer.render_image(&frame).expect("draws"));
        renderer.draw(&frame).expect("draws");
        renderer.finish().expect("finishes");
        counted.push(renderer.frame_stats().passes.iter().find(|p| p.pass == "scene").map_or(0, |p| p.draws));
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        tier.get_or_insert(renderer.tier());
        if !depth_first {
            // The sky alone, to compare the scene with.
            empty = renderer.render_image(&super::frame(&[])).expect("draws");
        }
    }
    let (a, b) = (&images[0], &images[1]);
    let most = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
    let differ =
        a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > 1)).count();
    let sky = mean_difference(a, &empty);
    eprintln!(
        "depth first vs not ({:?}): most {most}, {differ} of {} pixels differ by more than 1; scene draws {} and {}",
        tier.unwrap(),
        width * height,
        counted[0],
        counted[1]
    );
    write_images(
        "INTEGRA_DEPTH_FIRST_IMAGES",
        &[("plain", b), ("depth-first", a), ("difference-x16", &difference_image(a, b, 16.0))],
        width,
        height,
    );
    assert!(sky > 5.0, "the scene is drawn ({sky})");
    assert!(counted[0] > counted[1], "the ground and the leaves are drawn first: {counted:?}");
    assert!(differ as f32 <= 0.0005 * (width * height) as f32, "{differ} pixels differ (by up to {most})");
}

/// What leaves out no fragment is drawn with pipelines that cannot (static_mesh.rs, *Solid
/// draws*): the same picture as the ones that discard draw of it, for every shading that has
/// both, buildings and boxes near the camera in a handover among them.
#[test]
fn solid_draws_are_the_picture_discarding_ones_draw() {
    let (width, height) = (256u32, 160u32);
    let settings = Settings { shadow_resolution: 256, image_samples: 1, ..Settings::default() };
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(width, height, settings)) else {
        return eprintln!("skipped: no adapter");
    };
    renderer.capture_errors();
    let mut scene = vertex_scene(&mut renderer);
    let face = Built {
        pattern: Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: true,
        seed: 3,
        ground: -1.5,
    };
    let (face, indices) = built_quad(&face);
    let face: Vec<BuiltVertex> = face.into_iter().map(BuiltVertex::near).collect();
    let near = renderer.upload_built(&face, &indices);
    scene.transient.push((near, vec![at(-0.4, 0.5, -2.6, 0.4, [1.0, 1.0, 1.0, 0.2])]));
    let boxes = [Instance::new([2.6, 0.4, -1.2], [0.3, 0.4, 0.3], [0.5, 0.4, 0.3]).near()];
    let set = [renderer.upload_boxes(&[Instance::new([-2.4, 0.5, -1.4], [0.3, 0.5, 0.3], [0.3, 0.4, 0.5]).near()])];
    // So little of it dissolved, and so little of the band behind the camera's near side, that
    // the dither leaves nothing out: whole, but not known to be.
    let (hair, wide) = (1.0e-6, crate::Handover { from: 0.0, to: 1.0e6 });
    let far = crate::Handover { from: 1.0e5, to: 1.0e6 };
    let mut draw = |scene: &VertexScene, handover| {
        let batches = scene.batches();
        let camera =
            Camera { eye: [0.0, 1.4, 6.0], target: [0.0, 0.4, -1.0], fov_y: 0.8, near: 0.1, far: 60.0, up: Camera::UP };
        let frame =
            Frame { camera, meshes: &batches, boxes: &boxes, box_sets: &set, handover, time: 2.0, ..frame(&[]) };
        let image = renderer.render_image(&frame).expect("draws");
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        (image, renderer.meshes.solid_draws(), renderer.box_instances.solid)
    };
    let (solid, whole, boxes_whole) = draw(&scene, far);
    for (_, instances) in &mut scene.transient {
        for i in instances.iter_mut() {
            // (An impostor's dissolve is the complement of a mesh's.)
            if i.color[3] != 0.0 {
                *i = i.dissolved(hair);
            }
        }
    }
    let (discarding, fading, boxes_fading) = draw(&scene, wide);
    // Stone, plain, bark, textured, the building and the one drawn near.
    assert_eq!((whole - fading, boxes_whole, boxes_fading), (6, true, false), "{whole} solid, then {fading}");
    let most = solid.iter().zip(&discarding).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(most <= 1, "the pictures differ by up to {most}");
    // Past the band's end what is drawn near is gone, however it is drawn.
    let (gone, ..) = draw(&scene, crate::Handover { from: 0.5, to: 1.0 });
    assert!(mean_difference(&gone, &solid) > 0.1);
}
