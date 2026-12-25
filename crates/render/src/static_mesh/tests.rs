//! Tests of static meshes: merged sets written a chunk at a time, the views that draw what they
//! reach, and blade cards' way across.

use super::retained::{merge, transformed};
use super::upload::{ACROSS_LENGTHS, ACROSS_STEP, ACROSS_TURNS, BLADE_PATTERN, with_blade_partners};

/// Read `buffer` back (tests only).
pub(crate) fn read(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> Vec<u8> {
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
    queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
    let bytes = readback.slice(..).get_mapped_range().unwrap().to_vec();
    bytes
}

#[test]
fn a_merged_set_written_a_chunk_at_a_time_is_the_whole_set() {
    let settings = crate::Settings { shadow_resolution: 64, image_samples: 1, ..crate::Settings::default() };
    let Ok(renderer) = pollster::block_on(crate::Renderer::headless(8, 8, settings)) else { return };
    let (device, queue) = (&renderer.device, &renderer.queue);
    for (plain, packed) in [(true, false), (false, false), (true, true), (false, true)] {
        let source = MergeSource {
            vertices: (0..3).map(|i| MeshVertex::new([i as f32, 1.0, 0.0], [0.0, 1.0, 0.0], [0.5; 3])).collect(),
            indices: vec![0, 1, 2],
            plain,
            packed,
        };
        // Several chunks, the last one short.
        let count = MERGE_CHUNK_BYTES / (3 * size_of::<MeshVertex>()) * 2 + 5;
        let data: Vec<MeshInstance> = (0..count)
            .map(|k| MeshInstance {
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, k as f32, 1.0]],
                color: [1.0, 1.0, 1.0, 0.5],
            })
            .collect();
        let merged = merge(device, queue, &source, &data).expect("merged");
        let vertices = read(device, queue, &merged.mesh.vertices);
        let indices: Vec<u32> = bytemuck::cast_slice(&read(device, queue, &merged.mesh.indices)).to_vec();
        let expected: Vec<MeshVertex> =
            data.iter().flat_map(|i| source.vertices.iter().map(move |v| transformed(v, i))).collect();
        let mut streams: [Vec<u8>; 4] = Default::default();
        merged_bytes(&expected, &source, &mut streams);
        assert_eq!(vertices.len(), expected.len() * merged_vertex_bytes(&source));
        assert!(vertices == streams.concat(), "plain {plain}, packed {packed}: the vertices differ");
        let expected_indices: Vec<u32> = (0..count as u32).flat_map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect();
        assert_eq!(indices, expected_indices);
        assert_eq!(merged.mesh.index_count as usize, expected_indices.len());
    }
}

/// A set merged into one mesh is taken apart as soon as one of its instances is written that the
/// merged mesh cannot draw: of another gloss, dissolving, or giving way to the subject. What was
/// written is what is drawn.
#[test]
fn a_merged_set_is_taken_apart_for_an_instance_it_cannot_draw() {
    let settings = crate::Settings { shadow_resolution: 64, image_samples: 1, ..crate::Settings::default() };
    let Ok(mut renderer) = pollster::block_on(crate::Renderer::headless(8, 8, settings)) else { return };
    let vertices: Vec<MeshVertex> = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        .map(|p| MeshVertex::new(p, [0.0, 0.0, 1.0], [0.5; 3]))
        .into();
    let mesh = renderer.upload_mesh(&vertices, &[0, 1, 2], Shading::Plain);
    let at = |x: f32| MeshInstance {
        transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]],
        color: [1.0; 4],
    };
    let glossier = MeshInstance { color: [1.0, 1.0, 1.0, 0.25], ..at(1.0) };
    for (what, written, merged) in [
        ("moved", at(3.0), true),
        ("glossier", glossier, false),
        ("dissolving", at(1.0).dissolved(0.5), false),
        ("giving way", at(1.0).giving_way(), false),
    ] {
        let set = renderer.upload_mesh_instances(mesh, &[at(0.0), at(1.0), at(2.0)]);
        let retained = |renderer: &crate::Renderer| {
            let r = renderer.meshes.retained[set.0].as_ref().expect("kept");
            (r.merged.is_some(), r.set.in_callers_order())
        };
        assert!(retained(&renderer).0, "alike, they are one mesh");
        renderer.write_mesh_instances(set, 1, &[written]);
        let (is_merged, data) = retained(&renderer);
        assert_eq!(is_merged, merged, "one of them {what}");
        assert_eq!(data[1].transform, written.transform, "one of them {what}");
        renderer.remove_mesh_instances(set);
    }
}

use super::*;

/// What merging costs the CPU per vertex, packed and unpacked: [`write_merged`]'s work without
/// its upload, over a million vertices of rotated, scaled, tinted placements. Run by hand in a
/// release build (`--ignored --nocapture`).
#[test]
#[ignore]
fn merging_costs_per_vertex() {
    let vertices: Vec<MeshVertex> = (0..500)
        .map(|k| {
            let a = k as f32 * 0.37;
            MeshVertex {
                occlusion: 0.8,
                params: [0.2, 0.5, 0.3],
                ..MeshVertex::new([a.cos(), (k as f32 * 0.01).sin(), a.sin()], [a.sin(), 0.3, a.cos()], [0.4, 0.3, 0.2])
            }
        })
        .collect();
    let instances: Vec<MeshInstance> = (0..2000)
        .map(|k| {
            let (c, s) = ((k as f32).cos() * 1.3, (k as f32).sin() * 1.3);
            MeshInstance {
                transform: [[c, 0.0, -s, 0.0], [0.0, 1.3, 0.0, 0.0], [s, 0.0, c, 0.0], [k as f32, 0.0, 2.0, 1.0]],
                color: [1.1, 0.9, 1.0, 0.4],
            }
        })
        .collect();
    let settings = crate::Settings { shadow_resolution: 64, image_samples: 1, ..crate::Settings::default() };
    let renderer = pollster::block_on(crate::Renderer::headless(8, 8, settings)).ok();
    let indices: Vec<u32> = (0..vertices.len() as u32).collect();
    for plain in [true, false] {
        for packed in [false, true] {
            let source = MergeSource { vertices: vertices.clone(), indices: indices.clone(), plain, packed };
            let per = MERGE_CHUNK_BYTES / (vertices.len() * size_of::<MeshVertex>());
            let mut chunk = Vec::new();
            let mut bytes: [Vec<u8>; 4] = Default::default();
            let mut best = f64::MAX;
            for _ in 0..5 {
                let start = std::time::Instant::now();
                for group in instances.chunks(per) {
                    chunk.clear();
                    chunk.extend(group.iter().flat_map(|i| source.vertices.iter().map(move |v| transformed(v, i))));
                    merged_bytes(&chunk, &source, &mut bytes);
                    std::hint::black_box(&bytes);
                }
                best = best.min(start.elapsed().as_secs_f64());
            }
            let count = (vertices.len() * instances.len()) as f64;
            // The whole merge with its uploads (`queue.write_buffer` copies on the CPU), where
            // a device opens.
            let uploaded = renderer.as_ref().map_or(f64::NAN, |r| {
                (0..5)
                    .map(|_| {
                        let start = std::time::Instant::now();
                        std::hint::black_box(merge(&r.device, &r.queue, &source, &instances));
                        let time = start.elapsed().as_secs_f64();
                        r.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
                        time
                    })
                    .fold(f64::MAX, f64::min)
            });
            eprintln!(
                "merging, plain {plain}, packed {packed}: {:.2} ns per vertex, {:.2} with its uploads, {} bytes per vertex",
                best * 1e9 / count,
                uploaded * 1e9 / count,
                merged_vertex_bytes(&source)
            );
        }
    }
}

/// A box from -100 to 100 every way.
fn wide() -> [[f32; 4]; 6] {
    [
        [1.0, 0.0, 0.0, 100.0],
        [-1.0, 0.0, 0.0, 100.0],
        [0.0, 1.0, 0.0, 100.0],
        [0.0, -1.0, 0.0, 100.0],
        [0.0, 0.0, 1.0, 100.0],
        [0.0, 0.0, -1.0, 100.0],
    ]
}

#[test]
fn a_local_lights_view_draws_what_it_reaches_and_what_shows() {
    let view = MeshView::local(wide(), [0.0, 3.0, 0.0], 8.0);
    // Culling spheres, as `instance_sphere` gives them: widened by the sway margin.
    assert!(view.sees([2.0, 0.0, 0.0], 0.5 + SWAY_MARGIN));
    // Inside the planes, out of the light's reach.
    assert!(!view.sees([40.0, 0.0, 0.0], 0.5 + SWAY_MARGIN));
    assert_eq!(view.classify(([40.0, 0.0, 0.0], 0.5)), None);
    // Within reach but too small to show from the light (by its own size, not the margin's).
    assert!(!view.sees([0.0, -3.0, 0.0], crate::lights::HERO_LEAST * 0.5 * 6.0 + SWAY_MARGIN));
    // Never wholly inside: every instance is told by its size.
    assert_eq!(view.classify(([0.0, 3.0, 0.0], 0.1)), Some(crate::visibility::LOCAL));
    assert!(!view.draws(Shading::Ground) && !view.draws(Shading::Impostor) && view.draws(Shading::Foliage));
}

#[test]
fn other_views_draw_everything_inside_them() {
    let all = MeshView::new(wide());
    assert!(all.sees([0.0; 3], 0.01) && all.draws(Shading::Ground) && all.draws(Shading::Impostor));
    assert_eq!(all.classify(([0.0; 3], 1.0)), Some(0));
    assert_eq!(all.classify(([150.0, 0.0, 0.0], 1.0)), None);
}

/// The way across a vertex's blade card, as static_mesh.wgsl `blade_across` reads it.
fn across(v: &MeshVertex) -> Option<[f32; 3]> {
    let code = ((v.params[2] - BLADE_PATTERN) * (ACROSS_TURNS * ACROSS_LENGTHS) as f32) as u32;
    let turn = (code / ACROSS_LENGTHS) as f32 / ACROSS_TURNS as f32 * std::f32::consts::TAU;
    let length = (code % ACROSS_LENGTHS) as f32 * ACROSS_STEP;
    (length > 0.0).then(|| [turn.cos() * length, 0.0, turn.sin() * length])
}

#[test]
fn each_blade_vertex_knows_the_way_across_its_card() {
    // One blade card of two rows, a centimetre wide, its width running along -x and +z.
    let side = [-0.006, 0.0, 0.008];
    let vertex = |u: f32, v: f32| {
        let base = [0.1 * v, v, 0.0];
        MeshVertex {
            params: [u + 3.0, v + 7.0, BLADE_PATTERN],
            ..MeshVertex::new(std::array::from_fn(|i| base[i] + side[i] * u), [0.0, 1.0, 0.0], [0.5; 3])
        }
    };
    let vertices = [vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0), vertex(1.0, 1.0)];
    let indices = [0, 1, 3, 0, 3, 2];
    let coded = with_blade_partners(&vertices, &indices).expect("a blade card");
    for (k, v) in coded.iter().enumerate() {
        assert!(v.params[2] > 1.5 && v.params[2] < 3.0, "still a blade to the fragment shader");
        let way = across(v).expect("the way across");
        assert_eq!(bytemuck::bytes_of(&packed::vertex(v))[24..36], *bytemuck::bytes_of(&v.params), "packed, the code is kept");
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        for i in 0..3 {
            assert!((way[i] - sign * side[i]).abs() < 4e-4, "vertex {k}: {way:?}");
        }
    }
    // Not a blade: left alone.
    let leaf = [MeshVertex { params: [0.5, 0.5, 0.0], ..vertices[0] }; 3];
    assert!(with_blade_partners(&leaf, &[0, 1, 2]).is_none());
}

#[test]
fn packet_compaction_matches_scalar_culling_in_order() {
    let views = [MeshView::new(wide()), MeshView::local(wide(), [95.0, 0.0, 0.0], 4.0)];
    let make = |i: i32| {
        let mut transform = crate::IDENTITY;
        transform[3][0] = 100.0 + ((i * 13) % 17 - 8) as f32;
        transform[0][0] = 0.5 + (i % 3) as f32;
        MeshInstance { transform, color: [i as f32; 4] }
    };
    let instances: Vec<_> = (0..67).map(make).collect();
    for centre in [[0.0; 3], [3.0, -0.5, 0.25]] {
        for view in &views {
            for end in 0..=instances.len() {
                let bounds = (centre, 1.0);
                let mut reference = vec![make(-1)];
                let mut actual = reference.clone();
                reference.extend(instances[..end].iter().filter(|i| {
                    let (c, r) = instance_sphere(i, bounds);
                    view.sees(c, r)
                }));
                view.cull_instances(&instances[..end], bounds, &mut actual);
                assert_eq!(actual, reference);
            }
        }
    }
}
