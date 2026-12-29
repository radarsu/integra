//! Regressions for static meshes: the GPU culling what the camera cannot see, impostors, meshes let
//! go of, compressed and textured surfaces.

use integra_model::tiers::{BlockFormat, Blocks};

use super::*;

/// GPU culling (`High`): of a grid in front of the camera and one behind it, the one behind is
/// culled from every view of the camera's; behind a wall, the one in front is culled from the
/// camera's own view too, and the picture is the same as with nothing behind the wall at all.
#[test]
fn the_gpu_culls_what_the_camera_cannot_see() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    if renderer.tier() < Tier::High {
        return;
    }
    renderer.capture_errors();
    let settings = Settings { ambient_occlusion: true, ..renderer.settings() };
    pollster::block_on(renderer.set_settings(settings));
    // Bark: a plain cube would be merged (pretransformed), which the CPU culls.
    let cube = cube_mesh(renderer, Shading::Bark);
    let mut grid = Vec::new();
    for i in 0..10 {
        for j in 0..10 {
            let (x, y) = (i as f32 * 0.6 - 2.7, j as f32 * 0.6 - 1.7);
            grid.push(placed(x, y + 1.0, -6.0));
            grid.push(placed(x, y + 1.0, 12.0));
        }
    }
    let set = renderer.upload_mesh_instances(cube, &grid);
    let batches = [MeshBatch::Retained(set)];
    let lighting = Lighting { ambient_occlusion: 1.0, ..Lighting::default() };
    let open = Frame { meshes: &batches, lighting, ..frame(&[]) };
    let wall = [Instance::new([0.0, 1.0, -2.0], [20.0, 20.0, 0.2], [0.4, 0.4, 0.4])];
    let walled = Frame { boxes: &wall, ..open };
    let mut counted = |frame: &Frame| {
        let mut stats = None;
        for _ in 0..12 {
            renderer.draw(frame).expect("draws");
            renderer.finish().expect("finishes");
            stats = renderer.cull_stats();
        }
        let stats = stats.expect("High culls on the GPU");
        assert!(stats.frame > 6, "counts keep coming back: {stats:?}");
        stats
    };
    let seen = counted(&open);
    assert_eq!((seen.sets, seen.instances), (1, 200), "{seen:?}");
    assert_eq!(seen.in_frustum, 100, "the grid behind the camera is out of its frustum: {seen:?}");
    assert_eq!(seen.drawn, 100, "nothing hides the grid in front: {seen:?}");
    let hidden = counted(&walled);
    assert_eq!(hidden.in_frustum, 100, "{hidden:?}");
    assert_eq!(hidden.drawn, 0, "the wall hides the whole grid: {hidden:?}");
    renderer.draw(&walled).expect("draws");
    let culled = renderer.read_image().expect("reads back");
    let only_wall = Frame { meshes: &[], ..walled };
    renderer.draw(&only_wall).expect("draws");
    let bare = renderer.read_image().expect("reads back");
    assert!(mean_difference(&culled, &bare) < 0.5, "culling changed the picture");
    let scene = renderer.frame_stats().passes.iter().find(|p| p.pass == "cull").cloned();
    assert!(scene.is_none() || renderer.gpu_timed(), "the cull pass is a pass of the frame");
    // Sparse writes cross the original Morton clusters' bounds. Their GPU bounds must follow
    // both expansion and contraction, without a replacement of the whole placement set.
    let moved: Vec<_> = (0..65).map(|_| placed(0.0, 1.0, -6.0)).collect();
    renderer.write_mesh_instances(set, 0, &moved);
    let moved_seen = counted_frame(renderer, &open);
    assert_eq!(moved_seen.drawn, 132, "33 formerly behind-camera instances moved into view");
    let outside: Vec<_> = (0..65).map(|_| placed(1000.0, 1.0, -6.0)).collect();
    renderer.write_mesh_instances(set, 0, &outside);
    assert_eq!(counted_frame(renderer, &open).drawn, 67);
    // Resize both ways, including a partial last cluster and a cluster-buffer reallocation.
    for count in [8193, 33, 1, 65] {
        let replacements: Vec<_> = (0..count).map(|_| placed(0.0, 1.0, -6.0)).collect();
        renderer.set_mesh_instances(set, &replacements);
        if count >= crate::cull::MIN_INSTANCES {
            assert_eq!(counted_frame(renderer, &open).drawn, count as u64);
            if count >= crate::cull::MIN_CLUSTERED_INSTANCES {
                renderer.write_mesh_instances(set, 0, &outside);
                assert_eq!(counted_frame(renderer, &open).drawn, (count - outside.len()) as u64);
                renderer.write_mesh_instances(set, 0, &moved);
                assert_eq!(counted_frame(renderer, &open).drawn, count as u64);
            }
        } else {
            renderer.draw(&open).expect("small replacement draws on CPU");
            renderer.finish().expect("finishes");
        }
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

fn counted_frame(renderer: &mut Renderer, frame: &Frame) -> CullStats {
    for _ in 0..4 {
        renderer.draw(frame).expect("draws");
        renderer.finish().expect("finishes");
    }
    renderer.cull_stats().expect("High culling returns counts")
}

/// An impostor (every tier) is baked from a prop's own meshes and drawn where they would be,
/// about as they would look; in the hand-over, the mesh and its impostor share the pixels between
/// them.
#[test]
fn an_impostor_stands_in_for_its_prop() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let cube = cube_mesh(renderer, Shading::Stone);
    assert!(renderer.impostors.is_none(), "nothing held for impostors before the first bake");
    let impostor = renderer.bake_impostor(&[cube]).expect("every tier bakes impostors");
    assert_eq!(renderer.impostor_stats(), ImpostorStats { impostors: 1, bytes: IMPOSTOR_BYTES });
    let at = [placed(0.0, 1.0, 0.0)];
    let sky = renderer.render_image(&frame(&[])).expect("draws");
    let draw = |renderer: &mut Renderer, batches: &[MeshBatch]| {
        renderer.render_image(&Frame { meshes: batches, ..frame(&[]) }).expect("draws")
    };
    let meshed = draw(renderer, &[MeshBatch::Transient { mesh: cube, instances: &at }]);
    let carded = draw(renderer, &[MeshBatch::Transient { mesh: impostor, instances: &at }]);
    let drawn = |image: &[u8]| {
        image.chunks(4).zip(sky.chunks(4)).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8)).count()
    };
    let (mesh_pixels, card_pixels) = (drawn(&meshed), drawn(&carded));
    assert!(mesh_pixels > 100, "{mesh_pixels}");
    let ratio = card_pixels as f32 / mesh_pixels as f32;
    assert!((0.8..1.25).contains(&ratio), "the impostor covers {card_pixels} pixels, its mesh {mesh_pixels}");
    assert!(mean_difference(&meshed, &carded) < 12.0, "{}", mean_difference(&meshed, &carded));
    // Half handed over: each pixel is one or the other, so the prop is whole.
    let halves = [at[0].dissolved(0.5)];
    let both = draw(
        renderer,
        &[
            MeshBatch::Transient { mesh: cube, instances: &halves },
            MeshBatch::Transient { mesh: impostor, instances: &halves },
        ],
    );
    let both_pixels = drawn(&both) as f32;
    assert!((both_pixels / mesh_pixels as f32 - 1.0).abs() < 0.2, "{both_pixels} pixels in the hand-over");
    renderer.remove_mesh(impostor);
    assert_eq!(renderer.impostor_stats().impostors, 0);
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A building's mesh (a kit's: [`Shading::Built`]) dissolves as any other does: that share of its
/// pixels is left out, by the renderer's own levels of detail as by a frame's placements, all of it
/// dissolved as if it were not there.
#[test]
fn a_dissolved_kit_leaves_out_its_share_of_pixels() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let (vertices, indices) = built_quad(&Built {
        pattern: Pattern::Masonry,
        unit: 0.6,
        roughness: 0.7,
        emissive: 0.0,
        weathering: WeatheringId::NONE,
        along_level: true,
        seed: 3,
        ground: -1.5,
    });
    let mesh = renderer.upload_built(&vertices, &indices);
    let lods = Lods::new(vec![Level::new(vec![mesh], 50.0)]);
    let sky = renderer.render_image(&frame(&[])).expect("draws");
    let mut shown = |instance: MeshInstance, retained: bool| {
        let set = renderer.upload_lod_instances(&lods, &[instance]);
        let placements = [instance];
        let batches = if retained {
            [MeshBatch::Retained(set)]
        } else {
            [MeshBatch::Transient { mesh, instances: &placements }]
        };
        let image = renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws");
        renderer.remove_mesh_instances(set);
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
        image.chunks(4).zip(sky.chunks(4)).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8)).count()
    };
    let at = placed(0.0, 1.0, 0.0);
    for retained in [false, true] {
        let whole = shown(at, retained);
        assert!(whole > 400, "{whole} pixels of it");
        for share in [0.25, 0.6, 0.85] {
            let left = shown(at.dissolved(share), retained) as f32 / whole as f32;
            assert!((left - (1.0 - share)).abs() < 0.12, "retained {retained}: {share} dissolved, {left} of it shows");
        }
        assert_eq!(shown(at.dissolved(1.0), retained), 0, "retained {retained}: all of it dissolved");
    }
}

/// A texel an edge crosses holds less of the prop, not a darker prop: an impostor of slats an
/// atlas texel or two wide, all edge, is as bright as they are.
#[test]
fn an_impostor_of_thin_slats_is_as_bright_as_they_are() {
    let Some(mut renderer) = renderer(256) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for i in 0..13 {
        let data = mesh::cube();
        let base = vertices.len() as u32;
        let middle = (i as f32 - 6.0) * 0.1;
        vertices.extend(data.vertices.iter().map(|v| {
            let [x, y, z] = v.position;
            MeshVertex::new([middle + x * 0.02, y * 0.6, z * 0.02], v.normal, [0.7, 0.7, 0.7])
        }));
        indices.extend(data.indices.iter().map(|&k| base + k as u32));
    }
    let slats = renderer.upload_mesh(&vertices, &indices, Shading::Plain);
    let impostor = renderer.bake_impostor(&[slats]).expect("every tier bakes impostors");
    let at = [placed(0.0, 1.0, 2.0)];
    let mut draw = |mesh: Option<MeshId>| {
        let batches = mesh.map(|mesh| MeshBatch::Transient { mesh, instances: &at });
        renderer.render_image(&Frame { meshes: batches.as_slice(), ..frame(&[]) }).expect("draws")
    };
    let (sky, meshed, carded) = (draw(None), draw(Some(slats)), draw(Some(impostor)));
    let (mesh, card, pixels) = brightness_of_both(&sky, &meshed, &carded);
    assert!(pixels > 2000, "{pixels}");
    assert!((card / mesh - 1.0).abs() < 0.1, "the slats are {mesh}, their impostor {card}");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// The mean brightness of two pictures over the pixels both show something else than `sky` in, and
/// how many those are.
fn brightness_of_both(sky: &[u8], a: &[u8], b: &[u8]) -> (f32, f32, usize) {
    let shown = |image: &[u8], i: usize| (0..3).any(|c| image[i + c].abs_diff(sky[i + c]) > 8);
    let both: Vec<usize> = (0..sky.len()).step_by(4).filter(|&i| shown(a, i) && shown(b, i)).collect();
    let mean = |image: &[u8]| {
        both.iter().map(|&i| image[i..i + 3].iter().map(|&c| f32::from(c)).sum::<f32>()).sum::<f32>()
            / (both.len() * 3) as f32
    };
    (mean(a), mean(b), both.len())
}

/// A crown: `cards` of leaves of the `pattern` all over a ball, each across its own way out of it.
fn crown(renderer: &mut Renderer, cards: u32, pattern: f32) -> MeshId {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for k in 0..cards {
        let (y, turn) = (1.0 - (2 * k + 1) as f32 / cards as f32, k as f32 * 2.399_963);
        let ring = (1.0 - y * y).sqrt();
        let (c, s) = (turn.cos(), turn.sin());
        let base = vertices.len() as u32;
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let (across, up) = ((u - 0.5) * 0.5, (v - 0.5) * 0.5);
            let position = [0.6 * ring * c - s * across, 0.6 * y + up, 0.6 * ring * s + c * across];
            vertices.push(MeshVertex {
                params: [u + k as f32, v, pattern],
                ..MeshVertex::new(position, [ring * c, y, ring * s], [0.25, 0.3, 0.1])
            });
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    renderer.upload_mesh(&vertices, &indices, Shading::Foliage)
}

/// Where a [`crown`] is shown: beside what the camera looks at, for no leaf shows in the way of
/// that, and as many pixels wide as its impostor's frames have texels, for leaves swell with a pixel.
fn beside() -> [MeshInstance; 1] {
    let mut at = placed(3.0, 2.0, -5.0);
    for axis in 0..3 {
        at.transform[axis][axis] = 1.6;
    }
    [at]
}

/// A wild crown opens where it stands between the camera and what it follows; a tended one
/// (`Pattern::TENDED` in its cards) beside the same subject keeps its leaves, being no larger than
/// the way that is kept clear in the wild.
#[test]
fn a_tended_plant_beside_the_subject_keeps_its_leaves() {
    let Some(mut renderer) = renderer(128) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let (wild, tended) = (crown(renderer, 90, 0.0), crown(renderer, 90, 0.25));
    // (Its near side 1.4 m from the subject, its far one 2.6 m.)
    let at = [placed(2.0, 1.0, 0.0)];
    let mut leaves = |mesh: MeshId, followed: bool| {
        let batches = [MeshBatch::Transient { mesh, instances: &at }];
        // The same view, of a subject 5 m away or of nothing within reach.
        let mut camera = frame(&[]).camera;
        if !followed {
            camera.target[2] = -20.0;
        }
        let mut draw = |meshes| renderer.render_image(&Frame { meshes, camera, ..frame(&[]) }).expect("draws");
        let (sky, image) = (draw(&[]), draw(&batches));
        (0..sky.len()).step_by(4).filter(|&i| (0..3).any(|c| image[i + c].abs_diff(sky[i + c]) > 8)).count() as f32
    };
    let (open, full) = (leaves(wild, true), leaves(wild, false));
    assert!(full > 400.0, "{full}");
    assert!(open < full * 0.5, "a wild crown keeps {open} of its {full} pixels beside the subject");
    let (kept, whole) = (leaves(tended, true), leaves(tended, false));
    assert!(kept > whole * 0.95, "a tended crown keeps {kept} of its {whole} pixels beside the subject");
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A bake is of the prop alone: whatever was drawn before it, or nothing yet, and however the
/// scene's own edges are drawn, leaves are cut out of their cards where they end.
#[test]
fn an_impostor_is_baked_the_same_whenever_it_is() {
    for msaa in [false, true] {
        let Some(mut renderer) = renderer(256) else { return };
        let renderer = &mut renderer;
        renderer.capture_errors();
        pollster::block_on(renderer.set_settings(Settings { msaa, ..renderer.settings() }));
        // (Few enough that the sky shows between them.)
        let leaves = crown(renderer, 14, 0.0);
        let at = beside();
        let first = renderer.bake_impostor(&[leaves]).expect("every tier bakes impostors");
        let mut pictures = Vec::new();
        for mesh in [None, Some(leaves), Some(first)] {
            let batches = mesh.map(|mesh| MeshBatch::Transient { mesh, instances: &at });
            pictures.push(renderer.render_image(&Frame { meshes: batches.as_slice(), ..frame(&[]) }).expect("draws"));
        }
        let later = renderer.bake_impostor(&[leaves]).expect("every tier bakes impostors");
        let batches = [MeshBatch::Transient { mesh: later, instances: &at }];
        let again = renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws");
        assert!(again == pictures[2], "baked before the first frame and after some, multisampled {msaa}");
        let ratio = mean_difference(&pictures[2], &pictures[0]) / mean_difference(&pictures[1], &pictures[0]);
        // (Where edges are not multisampled, a pixel half the frames show a leaf in is all leaf.)
        assert!(!msaa || (0.8..1.3).contains(&ratio), "the impostor shows {ratio} of its leaves");
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}

/// Leaves pass light on, and so does what stands in for them, and for nothing else: against the
/// sun, where a tree is lit by little else, its impostor's crown is as bright as its cards and its
/// trunk as dark as its trunk.
#[test]
fn an_impostor_of_leaves_passes_light_on_as_they_do() {
    let Some(mut renderer) = renderer(256) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let leaves = crown(renderer, 90, 0.0);
    let data = mesh::cube();
    let post = data.vertices.iter().map(|v| {
        let [x, y, z] = v.position;
        MeshVertex::new([x * 0.3, y * 0.8 - 1.2, z * 0.3], v.normal, [0.25, 0.3, 0.1])
    });
    let indices: Vec<u32> = data.indices.iter().map(|&i| u32::from(i)).collect();
    let trunk = renderer.upload_mesh(&post.collect::<Vec<_>>(), &indices, Shading::Bark);
    let impostor = renderer.bake_impostor(&[leaves, trunk]).expect("every tier bakes impostors");
    let at = beside();
    let mut draw = |mesh: Option<MeshId>| {
        let batches = mesh.map(|mesh| MeshBatch::Transient { mesh, instances: &at });
        let lighting = Lighting::daylight([0.1, 0.35, -0.93]);
        renderer.render_image(&Frame { meshes: batches.as_slice(), lighting, ..frame(&[]) }).expect("draws")
    };
    let (sky, carded) = (draw(None), draw(Some(impostor)));
    // (A trunk's own edges are half sky, a frame's texel wide.)
    for (part, name, least, within) in [(leaves, "leaves", 2000, 0.12), (trunk, "trunk", 1000, 0.35)] {
        let (mesh, card, pixels) = brightness_of_both(&sky, &draw(Some(part)), &carded);
        assert!(pixels > least, "{pixels}");
        assert!((card / mesh - 1.0).abs() < within, "the {name}: {mesh}, their impostor's: {card}");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// An impostor's normals are the prop's whichever side it is seen from: a ball turned about looks
/// as it did, though the directions it is baked from lie on every side of the code its normals are
/// kept in.
#[test]
fn an_impostor_is_lit_as_its_prop_from_every_side() {
    let Some(mut renderer) = renderer(128) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let data = mesh::sphere(24, 32);
    let vertices: Vec<MeshVertex> =
        data.vertices.iter().map(|v| MeshVertex::new(v.position, v.normal, [0.5; 3])).collect();
    let indices: Vec<u32> = data.indices.iter().map(|&i| u32::from(i)).collect();
    let ball = renderer.upload_mesh(&vertices, &indices, Shading::Plain);
    let impostor = renderer.bake_impostor(&[ball]).expect("every tier bakes impostors");
    let mut draw = |mesh: MeshId, turn: f32| {
        let mut at = [placed(0.0, 1.0, 0.0)];
        let (s, c) = turn.sin_cos();
        at[0].transform[0] = [c, 0.0, -s, 0.0];
        at[0].transform[2] = [s, 0.0, c, 0.0];
        let batches = [MeshBatch::Transient { mesh, instances: &at }];
        renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws")
    };
    for eighth in 0..8 {
        let turn = eighth as f32 * std::f32::consts::FRAC_PI_4;
        let (meshed, carded) = (draw(ball, turn), draw(impostor, turn));
        // Within the ball's outline, where both are drawn whole.
        let mut worst = 0;
        for y in 0..128i32 {
            for x in 0..128i32 {
                let inside = (x - 64).pow(2) + (y - 64).pow(2) < 16 * 16;
                let i = ((y * 128 + x) * 4) as usize;
                if inside {
                    worst = (0..3).map(|c| meshed[i + c].abs_diff(carded[i + c])).fold(worst, u8::max);
                }
            }
        }
        assert!(worst < 40, "turned {eighth} eighths, a pixel of the ball is {worst} off");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// What is let go is destroyed (gpu.rs), and the frames after draw without it: placements grown
/// and merged anew, a set released, an impostor and its prop removed, a model released and the
/// targets made anew at another size, each followed by frames that must not name what went.
#[test]
fn what_is_let_go_is_destroyed_and_the_frames_after_draw_without_it() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let draw = |renderer: &mut Renderer, models: &[ModelInstance], batches: &[MeshBatch]| {
        renderer.render_image(&Frame { meshes: batches, ..frame(models) }).expect("draws");
    };
    let model = ball(renderer);
    let bark = cube_mesh(renderer, Shading::Bark);
    let stone = cube_mesh(renderer, Shading::Stone);
    let row = |n: usize| (0..n).map(|i| placed(i as f32 * 0.5 - 2.0, 1.0, -2.0)).collect::<Vec<_>>();
    // Bark is drawn from its instances (grown past their buffer), stone merged (merged anew).
    let instanced = renderer.upload_mesh_instances(bark, &row(2));
    let merged = renderer.upload_mesh_instances(stone, &row(3));
    let mut transform = IDENTITY;
    transform[3] = [0.0, 0.0, 1.5, 1.0];
    let ball = [ModelInstance {
        model,
        transform,
        bones: Shared::EMPTY,
        tints: Tints::NONE,
        cloth: Shared::EMPTY,
        flash: ModelInstance::NO_FLASH,
        dissolve: ModelInstance::SOLID,
    }];
    let both = [MeshBatch::Retained(instanced), MeshBatch::Retained(merged)];
    draw(renderer, &ball, &both);
    renderer.set_mesh_instances(instanced, &row(200));
    renderer.set_mesh_instances(merged, &row(5));
    draw(renderer, &ball, &both);
    draw(renderer, &ball, &both);
    let impostor = renderer.bake_impostor(&[stone]).expect("every tier bakes impostors");
    let at = [placed(1.0, 1.0, 0.0)];
    draw(renderer, &ball, &[MeshBatch::Retained(instanced), MeshBatch::Transient { mesh: impostor, instances: &at }]);
    renderer.remove_mesh(impostor);
    renderer.remove_mesh_instances(merged);
    draw(renderer, &ball, &[MeshBatch::Retained(instanced)]);
    renderer.release_model(model);
    renderer.resize(48, 40);
    draw(renderer, &[], &[MeshBatch::Retained(instanced)]);
    renderer.remove_mesh(bark);
    renderer.resize(64, 64);
    draw(renderer, &[], &[MeshBatch::Transient { mesh: stone, instances: &at }]);
    draw(renderer, &[], &[MeshBatch::Transient { mesh: stone, instances: &at }]);
    let errors = renderer.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

/// A surface the caller compressed uploads with its own mip chain, its top levels dropped under the
/// texture-size cap, in every block format the adapter decodes (lavapipe, both).
#[test]
fn a_compressed_surface_uploads() {
    let Some(mut renderer) = renderer(16) else { return };
    let renderer = &mut renderer;
    let formats = renderer.compressed_formats();
    if formats.is_empty() {
        return eprintln!("skipped: the adapter ({}) decodes no blocks", renderer.adapter_name());
    }
    renderer.capture_errors();
    for format in formats {
        let srgb = match format {
            BlockFormat::Bc7 => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
            BlockFormat::Astc4x4 => {
                wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel: wgpu::AstcChannel::UnormSrgb }
            }
        };
        // 8×8, four levels: 2×2 blocks, then one block each (16 bytes a block).
        let chain = || vec![vec![0x42u8; 64], vec![0x42u8; 16], vec![0x42u8; 16], vec![0x42u8; 16]];
        let surface = Blocks { format, width: 8, height: 8, base_color: chain(), normal: chain(), orm: chain() };
        assert!(surface.valid());
        assert!(!Blocks { width: 6, ..surface.clone() }.valid(), "a size not in whole blocks");
        assert!(!Blocks { orm: chain()[..3].to_vec(), ..surface.clone() }.valid(), "chains that differ");
        let full = upload_compressed(&renderer.device, &renderer.queue, &surface, u32::MAX);
        assert_eq!(full[0].texture().size().width, 8);
        assert_eq!(full[0].texture().mip_level_count(), 4);
        // Capped at 4 texels: the top level is left out.
        let capped = upload_compressed(&renderer.device, &renderer.queue, &surface, 4);
        assert_eq!(capped[0].texture().size().width, 4);
        assert_eq!(capped[0].texture().mip_level_count(), 3);
        assert_eq!(capped[0].texture().format(), srgb);
    }
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// A scanned surface (`scenery.rs`): a cube whose maps are `rgb`, its texture coordinates its
/// faces' own.
fn textured_cube(renderer: &mut Renderer, rgb: [u8; 3]) -> (MeshId, SurfaceMapsId) {
    let data = mesh::cube();
    let vertices: Vec<MeshVertex> = data
        .vertices
        .iter()
        .map(|v| {
            // Across the face: the two coordinates the normal does not point along.
            let n = v.normal.map(f32::abs);
            let (a, b) = if n[0] > 0.5 { (1, 2) } else if n[1] > 0.5 { (0, 2) } else { (0, 1) };
            MeshVertex { params: [v.position[a] + 0.5, 0.5 - v.position[b], 0.0], ..MeshVertex::new(v.position, v.normal, [1.0; 3]) }
        })
        .collect();
    let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
    let maps = renderer.upload_surface_maps(&crate::scenery::tests::maps(64, rgb)).expect("maps");
    (renderer.upload_textured_mesh(&vertices, &indices, maps).expect("a mesh"), maps)
}

/// A textured mesh is drawn in its maps' colour, lit, and its impostor (baked with its maps)
/// looks as it does.
#[test]
fn a_textured_mesh_is_drawn_in_its_maps_and_baked_with_them() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let at = [placed(0.0, 1.0, 0.0)];
    let sky = renderer.render_image(&frame(&[])).expect("draws");
    let drawn = |image: &[u8]| -> (usize, [f32; 3]) {
        let mut sum = [0.0; 3];
        let mut count = 0;
        for (a, b) in image.chunks(4).zip(sky.chunks(4)) {
            if a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 8) {
                count += 1;
                for k in 0..3 {
                    sum[k] += a[k] as f32;
                }
            }
        }
        (count, sum.map(|s| s / count.max(1) as f32))
    };
    let (red, red_maps) = textured_cube(renderer, [200, 40, 30]);
    let (green, green_maps) = textured_cube(renderer, [40, 190, 30]);
    let draw = |renderer: &mut Renderer, mesh: MeshId| {
        let batches = [MeshBatch::Transient { mesh, instances: &at }];
        renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws")
    };
    let (red_pixels, r) = drawn(&draw(renderer, red));
    let (_, g) = drawn(&draw(renderer, green));
    assert!(red_pixels > 100, "{red_pixels}");
    assert!(r[0] > r[1] + 40.0 && g[1] > g[0] + 40.0, "the maps' colour shows: {r:?} {g:?}");
    let impostor = renderer.bake_impostor(&[red]).expect("baked with its maps");
    let (card_pixels, c) = drawn(&draw(renderer, impostor));
    let ratio = card_pixels as f32 / red_pixels as f32;
    assert!((0.8..1.25).contains(&ratio), "the impostor covers {card_pixels} pixels, its mesh {red_pixels}");
    assert!(c[0] > c[1] + 40.0, "the impostor keeps the maps' colour: {c:?}");
    for mesh in [red, green, impostor] {
        renderer.remove_mesh(mesh);
    }
    renderer.remove_surface_maps(red_maps);
    renderer.remove_surface_maps(green_maps);
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// A scan in clear air (no shadow, fog, cloud or weather: `SceneUniform::clear_surface`) is drawn
/// over its own depth where that is drawn first (`Settings::depth_first`), not hidden by it: the
/// picture is the one drawn without.
#[test]
fn a_scan_in_clear_air_is_drawn_over_its_own_depth() {
    for packed_vertices in [false, true] {
        let [first, plain] = [true, false].map(|depth_first| {
            let settings =
                Settings { image_samples: 1, depth_first, packed_vertices, ..all_off(Settings::default()) };
            let Ok(mut renderer) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return None };
            renderer.capture_errors();
            let (mesh, _) = textured_cube(&mut renderer, [200, 120, 90]);
            let set = renderer.upload_mesh_instances(mesh, &[placed(0.0, 1.0, 0.0), placed(1.2, 1.0, -0.4)]);
            let batches = [MeshBatch::Retained(set)];
            let scene = Frame { meshes: &batches, lighting: Lighting::studio(), ..frame(&[]) };
            let image = renderer.render_image(&scene).expect("draws");
            assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
            let empty = renderer.render_image(&Frame { meshes: &[], ..scene }).expect("draws");
            Some((image, empty))
        });
        let (Some((first, empty)), Some((plain, _))) = (first, plain) else { return eprintln!("skipped: no adapter") };
        assert!(mean_difference(&plain, &empty) > 5.0, "the scans are in the picture");
        let most = first.iter().zip(&plain).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(most <= Some(1), "packed {packed_vertices}: drawn depth first, the scans differ by up to {most:?}");
    }
}

/// A textured mesh samples its maps as glTF lays them out: texture coordinate `v` 0 at the
/// image's first row (a scan drawn upside down in its maps reads as noise).
#[test]
fn a_textured_mesh_samples_its_maps_the_right_way_up() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    // The top half of the image red, the bottom half green.
    let side = 64usize;
    let mut maps = crate::scenery::tests::maps(side as u32, [0, 0, 0]);
    let surface = maps.surface.as_mut().unwrap();
    for (i, texel) in surface.base_color.chunks_mut(4).enumerate() {
        let top = i / side < side / 2;
        texel.copy_from_slice(if top { &[220, 30, 30, 255] } else { &[30, 220, 30, 255] });
    }
    let id = renderer.upload_surface_maps(&maps).unwrap();
    // A quad facing the camera, two metres tall, `v` 0 along its top.
    let corner = |x: f32, y: f32| MeshVertex {
        params: [x * 0.5 + 0.5, 0.5 - y * 0.5, 0.0],
        ..MeshVertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [1.0; 3])
    };
    let vertices = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
    let mesh = renderer.upload_textured_mesh(&vertices, &[0, 1, 2, 0, 2, 3], id).unwrap();
    let at = [placed(0.0, 1.0, 0.0)];
    let batches = [MeshBatch::Transient { mesh, instances: &at }];
    let image = renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws");
    let pixel = |x: usize, y: usize| {
        let i = (y * 64 + x) * 4;
        [image[i] as i32, image[i + 1] as i32, image[i + 2] as i32]
    };
    // The camera looks at the quad's middle: above it, the top of the image.
    let (top, bottom) = (pixel(32, 24), pixel(32, 40));
    assert!(top[0] > top[1] + 40 && bottom[1] > bottom[0] + 40, "top {top:?}, bottom {bottom:?}");
    renderer.remove_mesh(mesh);
    renderer.remove_surface_maps(id);
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// An LOD set (`Renderer::upload_lod_instances`) draws each instance at the level its distance
/// calls for, and nothing past its last: the picture two sets of the instances sorted by hand
/// draw, each of one level's mesh. On the GPU (`High`: a set large enough to cull there) and on
/// the CPU (one too small; every set at `Fallback`), from where it stands and from where it moved
/// (more than the CPU's step: each instance near a boundary keeps the level it had, by the band).
#[test]
fn an_lod_set_draws_what_sets_sorted_by_hand_draw() {
    use crate::static_mesh::lods::{UNKNOWN, pick, placed as origin};
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let cube = |renderer: &mut Renderer, color: [f32; 3]| {
        let data = mesh::cube();
        let vertices: Vec<MeshVertex> =
            data.vertices.iter().map(|v| MeshVertex::new(v.position, v.normal, color)).collect();
        let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
        renderer.upload_mesh(&vertices, &indices, Shading::Bark)
    };
    let (near, far) = (cube(renderer, [0.8, 0.2, 0.1]), cube(renderer, [0.1, 0.3, 0.8]));
    let (until, last) = (11.5, 27.0);
    let lods = Lods::new(vec![Level::new(vec![near], until), Level::new(vec![far], last)]);
    for count in [8usize, crate::static_mesh::lods::LOD_GPU_MIN + 40] {
        // A column of cubes going away from the eye, a metre or so apart, none on a boundary.
        let column: Vec<MeshInstance> = (0..count)
            .map(|i| placed((i % 4) as f32 * 0.8 - 1.2, 0.6 + (i % 3) as f32 * 0.5, 2.6 - i as f32 * (34.0 / count as f32)))
            .collect();
        let set = renderer.upload_lod_instances(&lods, &column);
        let mut memory = vec![UNKNOWN; count];
        for eye in [[0.0, 1.0, 5.0], [0.4, 1.0, 2.6]] {
            // What each instance's level is from here (remembering the last).
            let levels: Vec<usize> = column
                .iter()
                .zip(&mut memory)
                .map(|(i, memory)| {
                    let (at, scale, share) = origin(i);
                    let d = ((at[0] - eye[0]).powi(2) + (at[1] - eye[1]).powi(2) + (at[2] - eye[2]).powi(2)).sqrt();
                    let p = pick(&lods, d, scale, share, *memory);
                    *memory = p.state;
                    if p.drawn { p.level } else { 2 }
                })
                .collect();
            let at = |level: usize| -> Vec<MeshInstance> {
                column.iter().zip(&levels).filter(|(_, l)| **l == level).map(|(i, _)| *i).collect()
            };
            let (a, b) = (at(0), at(1));
            assert!(!a.is_empty() && !b.is_empty() && a.len() + b.len() < count, "both levels and beyond drawn");
            let sorted = [renderer.upload_mesh_instances(near, &a), renderer.upload_mesh_instances(far, &b)];
            let camera = Camera { eye, ..frame(&[]).camera };
            let picture = |renderer: &mut Renderer, batches: &[MeshBatch]| {
                let frame = Frame { meshes: batches, camera, ..frame(&[]) };
                for _ in 0..3 {
                    renderer.draw(&frame).expect("draws");
                }
                renderer.read_image().expect("reads back")
            };
            let picked = picture(renderer, &[MeshBatch::Retained(set)]);
            let by_hand = picture(renderer, &[MeshBatch::Retained(sorted[0]), MeshBatch::Retained(sorted[1])]);
            let differ = picked.chunks(4).zip(by_hand.chunks(4)).filter(|(p, q)| p != q).count();
            assert!(
                mean_difference(&picked, &by_hand) < 0.25,
                "{count} cubes from {eye:?}: {differ} pixels differ from the sets sorted by hand"
            );
            for id in sorted {
                renderer.remove_mesh_instances(id);
            }
        }
        renderer.remove_mesh_instances(set);
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// An LOD set given other levels (`Renderer::set_lods`) is culled with its new meshes' sphere, on
/// the CPU and on the GPU: what a set made with them draws.
#[test]
fn an_lod_set_is_culled_with_its_new_levels_meshes() {
    let Some(mut renderer) = renderer(64) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    // The same cube, round its instance's origin and thirty metres to its side.
    let mut cube = |x: f32| {
        let data = mesh::cube();
        let vertices: Vec<MeshVertex> = data
            .vertices
            .iter()
            .map(|v| MeshVertex::new([v.position[0] + x, v.position[1], v.position[2]], v.normal, [0.8, 0.3, 0.1]))
            .collect();
        let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
        renderer.upload_mesh(&vertices, &indices, Shading::Bark)
    };
    let (round, aside) = (cube(0.0), cube(30.0));
    let levels = |mesh| Lods::new(vec![Level::new(vec![mesh], 60.0)]);
    for count in [4usize, crate::static_mesh::lods::LOD_GPU_MIN + 40] {
        // Their origins out of view to the left, the aside cubes in the middle of the picture.
        let instances: Vec<MeshInstance> =
            (0..count).map(|i| placed(-30.6 + (i % 4) as f32 * 0.4, 1.0, -((i / 4) as f32) * 0.2)).collect();
        let picture = |renderer: &mut Renderer, set| {
            renderer.render_image(&Frame { meshes: &[MeshBatch::Retained(set)], ..frame(&[]) }).expect("draws")
        };
        let set = renderer.upload_lod_instances(&levels(round), &instances);
        let nothing = picture(renderer, set);
        renderer.set_lods(set, &levels(aside));
        let changed = picture(renderer, set);
        let made = renderer.upload_lod_instances(&levels(aside), &instances);
        let made = picture(renderer, made);
        assert!(mean_difference(&made, &nothing) > 1.0, "{count}: the cubes are in the picture");
        let differ = mean_difference(&changed, &made);
        assert!(differ < 0.05, "{count}: culled with the sphere of the levels it had: {differ}");
    }
    assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
}

/// Maps for a layered quad: the base red, the overlay green where it is opaque (its bottom half:
/// its top half transparent), both 32 texels across.
fn layered_maps(renderer: &mut Renderer) -> [SurfaceMapsId; 2] {
    let base = renderer.upload_surface_maps(&crate::scenery::tests::maps(32, [220, 30, 30])).unwrap();
    let mut maps = crate::scenery::tests::maps(32, [30, 220, 30]);
    for pixel in maps.surface.as_mut().unwrap().base_color[..16 * 32 * 4].as_chunks_mut::<4>().0 {
        pixel[3] = 0;
    }
    [base, renderer.upload_surface_maps(&maps).unwrap()]
}

/// A quad facing the camera, two metres tall about its middle, `v` 0 along its top.
fn quad() -> [MeshVertex; 4] {
    let corner = |x: f32, y: f32| MeshVertex {
        params: [x * 0.5 + 0.5, 0.5 - y * 0.5, 0.0],
        ..MeshVertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [1.0; 3])
    };
    [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]
}

/// A layered mesh (`Renderer::upload_layered_mesh`) lays its overlay over its maps at coordinates
/// of its own (here flipped, so the overlay's opaque bottom half shows at the quad's top), in
/// either vertex format, with pipelines built with the first one; it keeps both sets of maps
/// after they are let go, and is baked into an impostor with them. Coordinates missing,
/// non-finite or past a half float's range, and swaying vertices, are refused.
#[test]
fn an_overlay_uses_its_own_uvs_and_keeps_both_sets_of_maps_alive() {
    for packed_vertices in [true, false] {
        let settings = Settings { packed_vertices, image_samples: 1, ..all_off(Settings::default()) };
        let mut renderer = match pollster::block_on(Renderer::headless(64, 64, settings)) {
            Ok(renderer) => renderer,
            Err(error) => return eprintln!("skipped: {error}"),
        };
        renderer.capture_errors();
        let [base, overlay] = layered_maps(&mut renderer);
        let vertices = quad();
        let uv2 = vertices.map(|v| [v.params[0], 1.0 - v.params[1]]);
        let indices = [0, 1, 2, 0, 2, 3];
        let mut upload = |vertices: &[MeshVertex], uv2: &[[f32; 2]]| {
            renderer.upload_layered_mesh(vertices, &indices, base, overlay, uv2)
        };
        assert!(upload(&vertices, &uv2[..3]).is_none());
        for bad in [f32::NAN, f32::INFINITY, 65520.0] {
            let mut wrong = uv2;
            wrong[2][1] = bad;
            assert!(upload(&vertices, &wrong).is_none(), "{bad}");
        }
        let mut swaying = vertices;
        swaying[1].sway = 0.5;
        assert!(upload(&swaying, &uv2).is_none());
        assert!(renderer.pipelines.layered_main.is_none(), "nothing built before the first layered mesh");
        let mesh = renderer.upload_layered_mesh(&vertices, &indices, base, overlay, &uv2).unwrap();
        assert!(renderer.pipelines.layered_main.is_some() && renderer.world_whole(), "built with it");
        renderer.remove_surface_maps(overlay);
        assert!(renderer.upload_layered_mesh(&vertices, &indices, base, overlay, &uv2).is_none());
        renderer.remove_surface_maps(base);
        let at = [placed(0.0, 1.0, 0.0)];
        let draw = |renderer: &mut Renderer, mesh: MeshId| {
            let batches = [MeshBatch::Transient { mesh, instances: &at }];
            let image = renderer.render_image(&Frame { meshes: &batches, ..frame(&[]) }).expect("draws");
            let pixel = |y: usize| -> [u8; 3] { image[(y * 64 + 32) * 4..][..3].try_into().unwrap() };
            (pixel(24), pixel(40))
        };
        let (top, bottom) = draw(&mut renderer, mesh);
        assert!(top[1] > top[0] + 40 && bottom[0] > bottom[1] + 40, "packed {packed_vertices}: {top:?} {bottom:?}");
        let impostor = renderer.bake_impostor(&[mesh]).expect("baked with both sets of maps");
        let (top, bottom) = draw(&mut renderer, impostor);
        assert!(top[1] > top[0] && bottom[0] > bottom[1], "its impostor, packed {packed_vertices}: {top:?} {bottom:?}");
        renderer.remove_mesh(impostor);
        renderer.remove_mesh(mesh);
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}

/// The first layered mesh adds the layered pipelines and nothing else: the single-layer scans
/// keep the very pipelines they had, and draw the same pixels as before it came, beside it (it
/// on the shadowed side, away from the sun) and without it, with shadows, ambient occlusion
/// and contact shadows on (bloom and the eye's adaptation, which would spread any change over
/// the whole picture, off with the rest).
#[test]
fn a_layered_mesh_leaves_the_single_layer_scans_as_they_were() {
    for packed_vertices in [true, false] {
        let settings = Settings {
            packed_vertices,
            shadows: true,
            ambient_occlusion: true,
            contact_shadows: true,
            shadow_resolution: 256,
            image_samples: 1,
            ..all_off(Settings::default())
        };
        let mut renderer = match pollster::block_on(Renderer::headless(64, 64, settings)) {
            Ok(renderer) => renderer,
            Err(error) => return eprintln!("skipped: {error}"),
        };
        let renderer = &mut renderer;
        renderer.capture_errors();
        let ground = [Instance::new([0.0, -0.05, 0.0], [6.0, 0.05, 6.0], [0.5, 0.5, 0.45])];
        let (cube, cube_maps) = textured_cube(renderer, [150, 120, 90]);
        let right = [placed(1.2, 0.5, 0.0)];
        let scan = [MeshBatch::Transient { mesh: cube, instances: &right }];
        let alone = Frame { boxes: &ground, meshes: &scan, ..frame(&[]) };
        let before = renderer.render_image(&alone).expect("draws");
        let pipelines = |r: &Renderer| [r.pipelines.textured_main.clone(), r.pipelines.textured_pre.clone(), r.pipelines.textured_shadow.clone()];
        let (textured, built) = (pipelines(renderer), renderer.pipelines.cache.len());
        assert!(textured.iter().all(Option::is_some), "with shadows and the prepass");

        let maps = layered_maps(renderer);
        let small: Vec<MeshVertex> =
            quad().iter().map(|v| MeshVertex { position: v.position.map(|x| x * 0.4), ..*v }).collect();
        let uv2: Vec<[f32; 2]> = small.iter().map(|v| [v.params[0], 1.0 - v.params[1]]).collect();
        let layered = renderer.upload_layered_mesh(&small, &[0, 1, 2, 0, 2, 3], maps[0], maps[1], &uv2).unwrap();
        assert!(pipelines(renderer) == textured, "the textured pipelines are the ones they were");
        // The scene's, the prepass's and the shadow maps', and the impostor bake's two.
        assert_eq!(renderer.pipelines.cache.len() - built, 6, "the layered pipelines alone are built");
        assert!(renderer.pipelines.layered_pre.is_some() && renderer.pipelines.layered_shadow.is_some());

        let left = [placed(-1.3, 0.6, 0.5)];
        let both = [scan[0], MeshBatch::Transient { mesh: layered, instances: &left }];
        let beside = renderer.render_image(&Frame { meshes: &both, ..alone }).expect("draws");
        let after = renderer.render_image(&alone).expect("draws");
        assert!(after == before, "packed {packed_vertices}: the scan alone, after a layered mesh came");
        let columns = |image: &[u8], from: usize| -> Vec<u8> {
            image.chunks(64 * 4).flat_map(|row| row[from * 4..].to_vec()).collect()
        };
        assert!(beside != before, "the layered mesh is drawn");
        assert!(columns(&beside, 36) == columns(&before, 36), "packed {packed_vertices}: the scan beside it");
        for id in [cube, layered] {
            renderer.remove_mesh(id);
        }
        for id in maps.into_iter().chain([cube_maps]) {
            renderer.remove_surface_maps(id);
        }
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}

/// A layered mesh's sway slot holds its overlay's coordinates (`static_mesh.rs`, *Vertex
/// formats*): no pass reads them as sway. Coordinates far past 1 would throw it metres in a
/// stiff wind, yet it casts the same shadow, fills the same prepass and draws the same picture
/// as in still air, in either vertex format, retained (culled on the GPU at `High`) or
/// transient.
#[test]
fn a_layered_mesh_stands_still_in_the_wind_in_every_pass() {
    for packed_vertices in [true, false] {
        let settings = Settings {
            packed_vertices,
            shadows: true,
            ambient_occlusion: true,
            shadow_resolution: 256,
            shadow_cache: false,
            image_samples: 1,
            ..all_off(Settings::default())
        };
        let mut renderer = match pollster::block_on(Renderer::headless(64, 64, settings)) {
            Ok(renderer) => renderer,
            Err(error) => return eprintln!("skipped: {error}"),
        };
        let renderer = &mut renderer;
        renderer.capture_errors();
        let [base, overlay] = layered_maps(renderer);
        let vertices = quad();
        // The overlay tiled forty times over: sway of 40, read as one, would move it metres.
        let uv2 = vertices.map(|v| [v.params[0] * 40.0, v.params[1] * 40.0 + 1.0]);
        let mesh = renderer.upload_layered_mesh(&vertices, &[0, 1, 2, 0, 2, 3], base, overlay, &uv2).unwrap();
        let at = [placed(0.0, 1.0, 0.0)];
        let set = renderer.upload_mesh_instances(mesh, &at);
        let ground = [Instance::new([0.0, -0.05, 0.0], [6.0, 0.05, 6.0], [0.5, 0.5, 0.45])];
        for batch in [MeshBatch::Retained(set), MeshBatch::Transient { mesh, instances: &at }] {
            let batches = [batch];
            let still = Frame { boxes: &ground, meshes: &batches, time: 3.0, ..frame(&[]) };
            let windy = Frame { wind: [6.0, 2.0], ..still };
            let mut triangles = |frame: &Frame| -> [u64; 2] {
                renderer.draw(frame).expect("draws");
                let passes = &renderer.frame_stats().passes;
                ["shadows", "prepass"].map(|pass| passes.iter().filter(|p| p.pass == pass).map(|p| p.triangles).sum())
            };
            let [shadows, prepass] = triangles(&still);
            let bare = triangles(&Frame { meshes: &[], ..still });
            assert!(shadows >= bare[0] + 2 && prepass >= bare[1] + 2, "drawn in both: {shadows} {prepass} {bare:?}");
            let calm = renderer.render_image(&still).expect("draws");
            let blown = renderer.render_image(&windy).expect("draws");
            assert!(renderer.meshes.windy, "the wind is strong enough to sway what sways");
            let bare = renderer.render_image(&Frame { meshes: &[], ..still }).expect("draws");
            assert!(calm != bare, "it is drawn");
            assert!(blown == calm, "packed {packed_vertices}: moved by the wind ({})", mean_difference(&blown, &calm));
        }
        renderer.remove_mesh(mesh);
        renderer.remove_surface_maps(base);
        renderer.remove_surface_maps(overlay);
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());
    }
}

#[test]
fn occlusion_only_draws_depth_for_registered_sets() {
    let Some(mut r) = renderer(48) else { return };
    if r.tier() < Tier::High {
        return;
    }
    r.capture_errors();
    pollster::block_on(r.set_settings(Settings {
        occlusion_culling: true,
        vfx_compute: true,
        ..all_off(r.settings())
    }));
    let mesh = cube_mesh(&mut r, Shading::Bark);
    let at = placed(0.0, 1.0, 0.0);
    let set = r.upload_mesh_instances(mesh, &[at]);
    let lods = Lods::new(vec![Level::new(vec![mesh], 50.0)]);
    let lod = r.upload_lod_instances(&lods, &[at]);
    for (id, threshold) in [(set, crate::cull::MIN_INSTANCES), (lod, crate::static_mesh::lods::LOD_GPU_MIN)] {
        for count in [threshold - 1, threshold, 0, threshold, 1] {
            r.set_mesh_instances(id, &vec![at; count]);
            let batches = [MeshBatch::Retained(id)];
            let f = Frame { meshes: &batches, ..frame(&[]) };
            r.draw(&f).unwrap();
            let pass = r.frame_stats().passes.iter().any(|p| p.pass == "prepass");
            assert_eq!(pass, count >= threshold, "{count} instances (threshold {threshold})");
            assert!(!r.meshes.two_phase_occlusion());
            r.finish().unwrap();
        }
    }
    // The simulation reads the previous frame's depth, even with no eligible cull set.
    for (serial, depth) in [0, 1, 1, 0].into_iter().enumerate() {
        let mut layer = crate::VfxSimLayer::new([0.0; 3], 0.0, 1.0);
        layer.depth = depth;
        layer.capacity = 64;
        let mut f = frame(&[]);
        let layers = [layer];
        f.vfx.sim = crate::VfxSimFrame { layers: &layers, serial: serial as _, ..crate::VfxSimFrame::NONE };
        r.draw(&f).unwrap();
        assert_eq!(r.frame_stats().passes.iter().any(|p| p.pass == "prepass"), depth != 0);
        r.finish().unwrap();
    }
    pollster::block_on(r.set_settings(Settings { ambient_occlusion: true, ..r.settings() }));
    let f =
        Frame { boxes: &boxes(), lighting: Lighting { ambient_occlusion: 1.0, ..Lighting::default() }, ..frame(&[]) };
    r.draw(&f).unwrap();
    assert!(r.frame_stats().passes.iter().any(|p| p.pass == "prepass"));
    r.finish().unwrap();
    let errors = r.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn shared_chunks_match_separate_draws_across_views_and_updates() {
    for packed_vertices in [false, true] {
        let settings = Settings {
            packed_vertices,
            shadow_resolution: 64,
            image_samples: 1,
            shadows: true,
            depth_first: true,
            ambient_occlusion: true,
            ..all_off(Settings::default())
        };
        let Ok(mut r) = pollster::block_on(Renderer::headless(96, 96, settings)) else { return };
        r.capture_errors();
        let data = mesh::cube();
        let cells = (0..5)
            .map(|i| {
                data.vertices
                    .iter()
                    .map(|v| {
                        let mut p = v.position;
                        p[0] *= 0.3 + i as f32 * 0.12;
                        p[1] *= 0.9 + i as f32 * 0.16;
                        MeshVertex::new(p, v.normal, [0.2, 0.3 + 0.1 * i as f32, 0.7])
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let ix: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
        let input: Vec<_> = cells.iter().map(|v| (v.as_slice(), ix.as_slice())).collect();
        let chunks = r.upload_mesh_chunks(&input, Shading::Ground);
        let singles: Vec<_> = cells.iter().map(|v| r.upload_mesh(v, &ix, Shading::Ground)).collect();
        let mut place = |meshes: &[MeshId]| {
            meshes
                .iter()
                .enumerate()
                .map(|(i, &id)| {
                    let x = if i == 2 { 200.0 } else { i as f32 - 2.0 };
                    r.upload_mesh_instances(id, &[placed(x, 1.0, -0.07 * i as f32)])
                })
                .collect::<Vec<_>>()
        };
        let a = place(&chunks);
        let b = place(&singles);
        let render = |r: &mut Renderer, ids: &[MeshInstancesId]| {
            let batches = ids.iter().copied().map(MeshBatch::Retained).collect::<Vec<_>>();
            let f = Frame {
                meshes: &batches,
                lighting: Lighting { ambient_occlusion: 1.0, ..Lighting::default() },
                ..frame(&[])
            };
            r.draw(&f).unwrap();
            let image = r.read_image().unwrap();
            let errors = r.take_errors();
            assert!(errors.is_empty(), "{errors:?}");
            image
        };
        let compare = |r: &mut Renderer, stage: &str| {
            let reference = render(r, &b);
            let actual = render(r, &a);
            assert_eq!(mean_difference(&actual, &reference), 0.0, "{stage}, packed={packed_vertices}");
        };
        compare(&mut r, "initial");
        let multi = !crate::static_mesh::multi_draw_features(r.device.features()).is_empty();
        if multi {
            assert_eq!(r.meshes.chunk_draws(), 4, "the middle chunk is out of view");
        }
        // A GPU-culled LOD uses its own indirect arguments with first_index = 0.
        // Its index binding must start at the chunk, even after a multi-draw on the same page.
        let mut column = vec![placed(100.0, 1.0, 0.0); crate::static_mesh::lods::LOD_GPU_MIN];
        column[0] = placed(0.0, 1.0, 0.0);
        let [ordinary, shared] = [singles[4], chunks[4]].map(|mesh| {
            r.upload_lod_instances(&Lods::new(vec![Level::new(vec![mesh], 50.0)]), &column)
        });
        let reference = render(&mut r, &[b[0], b[1], ordinary]);
        assert!(reference != render(&mut r, &b[..2]), "LOD sample must be visible");
        assert!(reference == render(&mut r, &[a[0], a[1], shared]));
        if multi {
            assert_eq!(r.meshes.chunk_draws(), 2);
        }
        let placements = [placed(-1.0, 1.0, 0.0), placed(1.0, 1.0, 0.0)];
        let transient = |r: &mut Renderer, meshes: &[MeshId], retained: MeshInstancesId| {
            let batches = [
                MeshBatch::Transient { mesh: meshes[1], instances: &placements },
                MeshBatch::Transient { mesh: meshes[3], instances: &placements[..1] },
                MeshBatch::Retained(retained),
            ];
            r.draw(&Frame { meshes: &batches, ..frame(&[]) }).unwrap();
            r.read_image().unwrap()
        };
        assert!(transient(&mut r, &singles, b[4]) == transient(&mut r, &chunks, a[4]));
        if multi {
            assert_eq!(r.meshes.chunk_draws(), 2, "a retained caster has its own shadow layer");
        }
        for ids in [&a, &b] {
            r.write_mesh_instances(ids[2], 0, &[placed(0.0, 0.6, 0.335)]);
            r.set_mesh_instances(ids[3], &[placed(1.0, 0.8, 0.0), placed(1.3, 1.6, 0.0)]);
        }
        compare(&mut r, "updated");
        r.remove_mesh(chunks[0]);
        r.remove_mesh(singles[0]);
        compare(&mut r, "removed");
        let maps = r.upload_surface_maps(&crate::scenery::tests::maps(32, [200, 80, 50])).unwrap();
        let q = quad();
        let triangles: &[u32] = &[0, 1, 2, 0, 2, 3];
        let scans = r.upload_textured_chunks(&[(q.as_slice(), triangles); 2], maps).unwrap();
        let single = r.upload_textured_mesh(&q, triangles, maps).unwrap();
        let mut shifted = q;
        for vertex in &mut shifted {
            vertex.position[0] += 0.125;
            vertex.params[0] *= 3.0;
        }
        let different = r.upload_textured_chunks(&[(&q, triangles), (&shifted, triangles)], maps).unwrap();
        let other = r.upload_textured_mesh(&shifted, triangles, maps).unwrap();
        r.remove_surface_maps(maps);
        assert!(r.upload_textured_chunks(&[(&q, triangles)], maps).is_none());
        let at = [placed(-1.0, 1.0, 0.0), placed(1.0, 1.0, 0.0)];
        let ids = [0, 1].map(|i| r.upload_mesh_instances(scans[i], &at[i..=i]));
        let reference = r.upload_mesh_instances(single, &at);
        assert!(render(&mut r, &[reference]) == render(&mut r, &ids));
        if multi {
            assert_eq!(r.meshes.chunk_draws(), 2, "compatible texture decodes, packed={packed_vertices}");
        }
        let separate = [single, other];
        let reference = [0, 1].map(|i| r.upload_mesh_instances(separate[i], &at[i..=i]));
        let mixed = [0, 1].map(|i| r.upload_mesh_instances(different[i], &at[i..=i]));
        assert!(render(&mut r, &reference) == render(&mut r, &mixed));
        assert_eq!(r.meshes.chunk_draws(), if multi && !packed_vertices { 2 } else { 0 });
        r.remove_mesh(scans[0]);
        assert!(render(&mut r, &ids) == render(&mut r, &ids[1..]));
        assert!(r.bake_impostor(&[scans[1]]).is_some());
        assert!(r.take_errors().is_empty());
    }
}

/// What reaches the picture's right and bottom edges is not taken for hidden: the pyramid's levels
/// are rounded down, so past their last texel there is nothing, which read as nearer than
/// anything (a tree at the edge of the picture went missing).
#[test]
fn what_stands_at_the_pictures_edge_is_not_hidden() {
    let settings = Settings { ambient_occlusion: true, image_samples: 1, ..all_off(Settings::default()) };
    // Half of it is 127 texels a side, odd over and over: the coarsest levels lose a quarter of it.
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(254, 254, settings)) else { return };
    if renderer.tier() < Tier::High {
        return;
    }
    renderer.capture_errors();
    let data = mesh::sphere(16, 24);
    let vertices: Vec<MeshVertex> =
        data.vertices.iter().map(|v| MeshVertex::new(v.position, v.normal, [0.6, 0.5, 0.4])).collect();
    let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
    let ball = renderer.upload_mesh(&vertices, &indices, Shading::Bark);
    // A ball reaching in past the right edge, tall in the picture and narrow, then one past the
    // bottom one, each among enough behind the camera for the GPU to cull them.
    let mut shown = 0;
    for [x, y] in [[11.6, 1.0], [0.0, -10.6]] {
        let mut balls = vec![placed(0.0, 1.0, 40.0); 16];
        balls[0] = placed(x, y, -15.0);
        for b in &mut balls {
            (0..3).for_each(|k| b.transform[k][k] = 4.0);
        }
        let set = renderer.upload_mesh_instances(ball, &balls);
        let batches = [MeshBatch::Retained(set)];
        let lighting = Lighting { ambient_occlusion: 1.0, ..Lighting::default() };
        let frame = Frame { meshes: &batches, lighting, ..frame(&[]) };
        let mut draw = |occlusion_culling| {
            pollster::block_on(renderer.set_settings(Settings { occlusion_culling, ..settings }));
            renderer.draw(&frame).unwrap();
            renderer.read_image().unwrap()
        };
        let (culled, all) = (draw(true), draw(false));
        assert!(culled == all, "at {x}, {y}: differs by {}", mean_difference(&culled, &all));
        renderer.draw(&Frame { meshes: &[], ..frame }).unwrap();
        let bare = renderer.read_image().unwrap();
        shown += all.chunks(4).zip(bare.chunks(4)).filter(|(a, b)| a != b).count();
    }
    assert!(shown > 1000, "the balls are in the picture: {shown} pixels");
    assert!(renderer.take_errors().is_empty());
}

/// Chunks hidden behind what the prepass drew (cull.wgsl `cs_chunks`) draw nothing in the scene, and
/// the picture is the one drawing them all gives: with some behind a wall, some peeping out past
/// its edges, one round the eye and one placed twice.
#[test]
fn chunks_behind_a_wall_draw_nothing() {
    let settings = Settings { ambient_occlusion: true, image_samples: 1, ..all_off(Settings::default()) };
    let mut images = Vec::new();
    for occlusion_culling in [true, false] {
        let settings = Settings { occlusion_culling, ..settings };
        let Ok(mut r) = pollster::block_on(Renderer::headless(128, 128, settings)) else { return };
        r.capture_errors();
        if crate::static_mesh::multi_draw_features(r.device.features()).is_empty() {
            return eprintln!("skipped: no multi-draw");
        }
        let data = mesh::cube();
        let vertices: Vec<MeshVertex> =
            data.vertices.iter().map(|v| MeshVertex::new(v.position, v.normal, [0.3, 0.6, 0.4])).collect();
        let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
        let chunks = r.upload_mesh_chunks(&vec![(vertices.as_slice(), indices.as_slice()); 14], Shading::Stone);
        // Eleven in a row far behind the wall, the outer ones beside it; one round the eye; one
        // on the wall's near side; one placed twice, behind it.
        let mut at: Vec<Vec<MeshInstance>> = (0..11).map(|i| vec![placed(i as f32 * 1.6 - 8.0, 1.0, -7.0)]).collect();
        at.push(vec![placed(0.0, 1.0, 5.2)]);
        at.push(vec![placed(0.8, 0.6, 0.8)]);
        at.push(vec![placed(-0.6, 1.0, -4.0), placed(0.6, 1.0, -4.0)]);
        let sets: Vec<_> = chunks.iter().zip(&at).map(|(&mesh, at)| r.upload_mesh_instances(mesh, at)).collect();
        let batches: Vec<_> = sets.iter().copied().map(MeshBatch::Retained).collect();
        let wall = [Instance::new([0.0, 1.0, -1.0], [2.0, 6.0, 0.2], [0.5, 0.4, 0.4])];
        let lighting = Lighting { ambient_occlusion: 1.0, ..Lighting::default() };
        let f = Frame { meshes: &batches, boxes: &wall, lighting, ..frame(&[]) };
        r.draw(&f).unwrap();
        images.push(r.read_image().unwrap());
        let errors = r.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        let (commands, tested) = r.meshes.chunk_commands().unwrap();
        if !occlusion_culling {
            assert_eq!(tested, 0);
            continue;
        }
        let words = crate::static_mesh::tests::read(&r.device, &r.queue, commands);
        let drawn: Vec<bool> =
            bytemuck::cast_slice::<u8, [u32; 5]>(&words)[..tested].iter().map(|c| c[1] > 0).collect();
        let hidden = drawn.iter().filter(|d| !**d).count();
        // (Those the frustum leaves out have no command at all.)
        assert!(hidden >= 3 && drawn.len() - hidden >= 4, "{drawn:?}");
        // Looked at past the wall's end, all of the row is drawn again.
        let open = Frame { boxes: &[], ..f };
        r.draw(&open).unwrap();
        r.finish().unwrap();
        let (commands, tested) = r.meshes.chunk_commands().unwrap();
        let words = crate::static_mesh::tests::read(&r.device, &r.queue, commands);
        let shown = bytemuck::cast_slice::<u8, [u32; 5]>(&words)[..tested].iter().filter(|c| c[1] > 0).count();
        assert!(shown > drawn.len() - hidden, "{shown} drawn without the wall");
    }
    assert!(images[0] == images[1], "differs by {}", mean_difference(&images[0], &images[1]));
}

/// Compare against transient, independently uploaded geometry so no reference draw
/// uses the shared placement buffer. A gap must not put a missing quad back on screen.
#[test]
fn adjacent_chunks_join_only_for_the_same_placement() {
    let settings = Settings { image_samples: 1, ..all_off(Settings::default()) };
    let Ok(mut r) = pollster::block_on(Renderer::headless(96, 96, settings)) else { return };
    r.capture_errors();
    let quads = [0, 1, 2, 3, 4].map(|i| {
        quad().map(|mut v| {
            v.position[0] = v.position[0] * 0.4 + (i as f32 - 2.0);
            v
        })
    });
    let indices: &[u32] = &[0, 1, 2, 0, 2, 3];
    let cells = quads.each_ref().map(|q| (q.as_slice(), indices));
    let meshes = r.upload_mesh_chunks(&cells, Shading::Plain);
    let separate = cells.map(|(v, ix)| r.upload_mesh(v, ix, Shading::Plain));
    let at = placed(0.0, 1.0, 0.0);
    let ids = meshes.iter().map(|&m| r.upload_mesh_instances(m, &[at])).collect::<Vec<_>>();
    let multi = !crate::static_mesh::multi_draw_features(r.device.features()).is_empty();
    let check = |r: &mut Renderer, middle: &[MeshInstance], runs: &[(u32, u32)]| {
        let reference = separate
            .iter()
            .enumerate()
            .map(|(i, &mesh)| MeshBatch::Transient {
                mesh,
                instances: if i == 2 { middle } else { std::slice::from_ref(&at) },
            })
            .collect::<Vec<_>>();
        let retained = ids.iter().copied().map(MeshBatch::Retained).collect::<Vec<_>>();
        let draw = |r: &mut Renderer, meshes: &[MeshBatch]| {
            r.draw(&Frame { meshes, ..frame(&[]) }).unwrap();
            r.read_image().unwrap()
        };
        // First reuse the previous check's slots, then repopulate them after
        // a frame with no retained batches. Both must show the same update.
        let reused = draw(r, &retained);
        let expected = draw(r, &reference);
        let actual = draw(r, &retained);
        let errors = r.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(reused == expected);
        assert!(actual == expected);
        if multi {
            assert_eq!(r.meshes.chunk_runs(), runs);
        }
        actual
    };
    let initial = check(&mut r, &[at], &[(5, 0)]);
    let tint = MeshInstance { color: [1.0, 0.1, 0.1, 0.0], ..at };
    r.write_mesh_instances(ids[2], 0, &[tint]);
    assert!(initial != check(&mut r, &[tint], &[(5, 3)]));
    r.set_mesh_instances(ids[2], &[]);
    let gap = check(&mut r, &[], &[(4, 2)]);
    assert!(gap != initial);
    let pair = [placed(0.0, 0.0, 0.0), placed(0.0, 2.0, 0.0)];
    r.set_mesh_instances(ids[2], &pair);
    check(&mut r, &pair, &[(2, 0), (2, 0)]);
    r.set_mesh_instances(ids[2], &[at]);
    assert!(initial == check(&mut r, &[at], &[(5, 0)]));
}
