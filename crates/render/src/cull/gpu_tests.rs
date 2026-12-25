use super::*;
use crate::visibility::{MeshView, instance_sphere};

fn counts(
    culling: &Culling,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    profiler: &crate::timing::Profiler,
    occlusion: bool,
) -> Vec<u32> {
    let readback = buffer(device, "cluster test readback", ARGS_BYTES * culling.draw_slots() as u64, READBACK_USAGE);
    let mut encoder = device.create_command_encoder(&Default::default());
    culling.encode_frustum(&mut encoder, profiler);
    culling.encode_main(&mut encoder, profiler, occlusion, None);
    culling.encode_complete(&mut encoder, profiler);
    encoder.copy_buffer_to_buffer(&culling.args, 0, &readback, 0, readback.size());
    queue.submit([encoder.finish()]);
    culling.submitted();
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = readback.slice(..).get_mapped_range().unwrap();
    bytemuck::cast_slice::<_, u32>(&bytes).chunks(5).map(|args| args[1]).collect()
}

#[test]
fn cluster_culling_matches_individual_planes_and_local_lights() {
    let gpu = pollster::block_on(crate::Gpu::headless(1, 1)).expect("opens test adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let mut culling = Culling::new(device, None);
    let mut input = crate::InstanceBuffer::storage(device, "cluster test instances");
    let views = [
        MeshView::new([[0.0; 4]; 6]),
        MeshView::new([[1.0, 0.0, 0.0, 2.0], [-1.0, 0.0, 0.0, 4.0], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]]),
        MeshView::local([[0.0; 4]; 6], [0.0, 0.0, -10.0], 8.0),
    ];
    let camera = CullCamera { view: [[0.0; 4]; 4], scale: [1.0; 2], occlusion: false, temporal: false, eye: [0.0; 3], depth_eye: [0.0; 3] };
    let profiler = crate::timing::Profiler::new(device, queue, crate::Tier::High, false);
    for count in [16, 31, 32, 33, 63, 65, 257, 4097, 8192, 8193] {
        let data: Vec<_> = (0..count)
            .map(|i| {
                let scale = [0.001, 0.1, 1.0, 4.0][i % 4];
                MeshInstance {
                    transform: [
                        [scale, 0.0, 0.0, 0.0],
                        [0.0, scale, 0.0, 0.0],
                        [0.0, 0.0, scale, 0.0],
                        [(i % 17) as f32 - 8.0, (i % 5) as f32, -10.0 - (i % 13) as f32, 1.0],
                    ],
                    color: [1.0; 4],
                }
            })
            .collect();
        let mut set = InstanceSet::new(([0.3, 0.1, 0.0], 0.5), &data);
        let clusters = Clusters::new(device, queue, &set);
        input.upload(device, queue, &set.data);
        for changed in [false, true] {
            if changed {
                // Move instances far outside their original clusters. Update the same buffers.
                let moved: Vec<_> = data
                    .iter()
                    .take(count.min(33))
                    .map(|i| {
                        let mut i = *i;
                        i.transform[3][0] += 1000.0;
                        i
                    })
                    .collect();
                let mut dirty = Vec::new();
                set.write(0, &moved, &mut dirty);
                clusters.write(queue, &set, &dirty);
                for r in dirty {
                    uploads::write_buffer(
                        queue,
                        &input.buffer,
                        r.start as u64 * 80,
                        bytemuck::cast_slice(&set.data[r.start as usize..r.end as usize]),
                    );
                }
            }
            culling.begin(views.len(), false, camera);
            culling.add(device, 0, &input.buffer, Some(&clusters), None, &set, CullLevels::whole(set.len(), 3)).unwrap();
            culling.finish(device, queue, &views, crate::SWAY_MARGIN);
            let actual = counts(&culling, device, queue, &profiler, false);
            for (slot, view) in views.iter().enumerate() {
                let expected = set
                    .data
                    .iter()
                    .filter(|i| {
                        let (c, r) = instance_sphere(i, set.local_bounds);
                        view.sees(c, r)
                    })
                    .count();
                assert_eq!(actual[slot] as usize, expected, "count {count}, slot {slot}, changed {changed}");
            }
        }
        // The next count changes the cluster buffer, sometimes the instance buffer too. Reusing
        // the retained id must refresh the cached input bind group in either case.
    }
    culling.forget(0);
    assert!(culling.inputs.is_empty());
}

#[test]
fn cluster_hiz_keeps_every_individually_visible_instance() {
    let gpu = pollster::block_on(crate::Gpu::headless(64, 64)).expect("opens test adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let mut coarse = Culling::new(device, None);
    let mut fine = Culling::new(device, None);
    // The fine pipeline compiles out all cluster tests. Force it for the large-set reference
    // too, so a coarse rejection must preserve the individual tests' result.
    fine.main[1].set(fine.main_pipeline(0).clone()).unwrap();
    let data: Vec<_> = (0..8193)
        .map(|i| {
            let x = (i % 97) as f32 / 48.0 - 1.0;
            let y = ((i * 13) % 89) as f32 / 44.0 - 1.0;
            let z = 0.2 + ((i * 17) % 127) as f32 * 0.5;
            let scale = [0.01, 0.5, 2.0][i % 3];
            MeshInstance {
                transform: [
                    [scale, 0.0, 0.0, 0.0],
                    [0.0, scale, 0.0, 0.0],
                    [0.0, 0.0, scale, 0.0],
                    [x * z, y * z, -z, 1.0],
                ],
                color: [1.0; 4],
            }
        })
        .collect();
    let set = InstanceSet::new(([0.0; 3], 0.2), &data);
    let mut input = crate::InstanceBuffer::storage(device, "HiZ test instances");
    input.upload(device, queue, &set.data);
    let clusters = Clusters::new(device, queue, &set);
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("HiZ test prepass"),
        size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let depth_view = depth.create_view(&Default::default());
    let views = [MeshView::new([[0.0; 4]; 6]); 2];
    let camera = CullCamera {
        view: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        scale: [1.0, 1.5],
        occlusion: true,
        temporal: false,
        eye: [0.0; 3],
        depth_eye: [0.0; 3],
    };
    let profiler = crate::timing::Profiler::new(device, queue, crate::Tier::High, false);
    for pattern in 0..4 {
        let pixels: Vec<[f32; 4]> = (0..4096)
            .map(|i| {
                let (x, y) = (i % 64, i / 64);
                let depth = match pattern {
                    0 => 5.0,
                    1 => {
                        if x == 31 || y == 33 {
                            1000.0
                        } else {
                            5.0
                        }
                    }
                    2 => {
                        if (x / 3 + y / 5) % 2 == 0 {
                            1000.0
                        } else {
                            10.0
                        }
                    }
                    _ => 1000.0,
                };
                [0.0, 0.0, 1.0, depth]
            })
            .collect();
        queue.write_texture(
            depth.as_image_copy(),
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64 * 16), rows_per_image: Some(64) },
            depth.size(),
        );
        let mut actual = Vec::new();
        for culling in [&mut coarse, &mut fine] {
            culling.ensure_hiz(device, &depth_view, (64, 64));
            culling.begin(views.len(), true, camera);
            culling.add(device, 0, &input.buffer, Some(&clusters), None, &set, CullLevels::whole(set.len(), 3)).unwrap();
            culling.finish(device, queue, &views, crate::SWAY_MARGIN);
            actual.push(counts(culling, device, queue, &profiler, true)[0]);
        }
        assert_eq!(actual[0], actual[1], "depth pattern {pattern}: cluster and individual visibility differ");
        if pattern == 0 {
            assert!(actual[0] < data.len() as u32);
        }
        if pattern == 3 {
            assert_eq!(actual[0], data.len() as u32);
        }
    }
}

#[test]
fn predicted_visibility_is_retested_with_current_depth() {
    let gpu = pollster::block_on(crate::Gpu::headless(64, 64)).expect("adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let profiler = crate::timing::Profiler::new(device, queue, crate::Tier::High, false);
    let camera = CullCamera { view: crate::IDENTITY, scale: [1.0; 2], occlusion: true, temporal: true, eye: [0.0; 3], depth_eye: [0.0; 3] };
    let views = [MeshView::new([[0.0; 4]; 6]); 2];
    for count in [64, 8193] {
        let mut culling = Culling::new(device, None);
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("temporal test depth"),
            size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let source = depth.create_view(&Default::default());
        culling.ensure_hiz(device, &source, (64, 64));
        let write_depth = |z| {
            queue.write_texture(
                depth.as_image_copy(),
                bytemuck::cast_slice(&vec![[0.0f32, 0.0, 1.0, z]; 4096]),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(64 * 16), rows_per_image: Some(64) },
                depth.size(),
            )
        };
        let instances: Vec<_> = (0..count)
            .map(|i| {
                let mut transform = crate::IDENTITY;
                transform[3] = [0.0, 0.0, if i % 2 == 0 { -4.0 } else { -20.0 }, 1.0];
                MeshInstance { transform, color: [1.0; 4] }
            })
            .collect();
        let set = InstanceSet::new(([0.0; 3], 0.2), &instances);
        let mut input = crate::InstanceBuffer::storage(device, "temporal test instances");
        input.upload(device, queue, &set.data);
        let clusters = Clusters::new(device, queue, &set);
        write_depth(5.0);
        culling.begin(2, true, camera);
        culling.add(device, 0, &input.buffer, Some(&clusters), None, &set, CullLevels::whole(set.len(), 3)).unwrap();
        culling.finish(device, queue, &views, crate::SWAY_MARGIN);
        assert!(!culling.two_phase());
        let visible = (count + 1) / 2;
        assert_eq!(counts(&culling, device, queue, &profiler, true), [visible, count]);
        culling.collect(device);
        assert!(culling.history.get().is_some());
        // Force the work threshold: these compute tests have no triangles to render, but both
        // the fine and clustered specializations must execute the temporal path.
        culling.hidden_triangles = MIN_HIDDEN_TRIANGLES;
        write_depth(1000.0);
        culling.begin(2, true, camera);
        culling.add(device, 0, &input.buffer, Some(&clusters), None, &set, CullLevels::whole(set.len(), 3)).unwrap();
        culling.finish(device, queue, &views, crate::SWAY_MARGIN);
        assert!(culling.two_phase());
        assert_eq!(
            counts(&culling, device, queue, &profiler, true),
            [count, visible, count - visible],
            "every newly visible instance is in the same-frame retry"
        );
        culling.collect(device);
        let stats = culling.stats();
        assert_eq!(
            (stats.in_frustum, stats.prepassed, stats.retried),
            (count as u64, visible as u64, (count - visible) as u64)
        );
        culling.hidden_triangles = MIN_HIDDEN_TRIANGLES;
        culling.begin(2, true, camera);
        culling.add(device, 0, &input.buffer, Some(&clusters), None, &set, CullLevels::whole(set.len(), 3)).unwrap();
        culling.finish(device, queue, &views, crate::SWAY_MARGIN);
        assert_eq!(
            counts(&culling, device, queue, &profiler, true),
            [count, count, 0],
            "the complete pyramid, including disoccluded geometry, becomes history"
        );
        let mut cut = camera;
        cut.view[3][0] = -100.0;
        culling.begin(2, true, cut);
        assert!(!culling.two_phase, "a camera cut skips prediction");
        culling.ensure_hiz(device, &depth.create_view(&Default::default()), (64, 64));
        assert!(culling.history.get().is_none(), "a replacement prepass invalidates history");
    }
}

/// Every draw's instance count, and the output buffer, as `culling` leaves them after a frame.
fn frame_of(
    culling: &Culling,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    profiler: &crate::timing::Profiler,
) -> (Vec<u32>, Vec<MeshInstance>) {
    let args = buffer(device, "lod test args", culling.args_used as u64 * ARGS_BYTES, READBACK_USAGE);
    let size = culling.out_used * size_of::<MeshInstance>() as u64;
    let out = buffer(device, "lod test out", size, READBACK_USAGE);
    let mut encoder = device.create_command_encoder(&Default::default());
    culling.encode_frustum(&mut encoder, profiler);
    culling.encode_main(&mut encoder, profiler, false, None);
    encoder.copy_buffer_to_buffer(&culling.args, 0, &args, 0, args.size());
    encoder.copy_buffer_to_buffer(&culling.out, 0, &out, 0, size);
    queue.submit([encoder.finish()]);
    culling.submitted();
    args.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    out.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let words: Vec<u32> = bytemuck::cast_slice::<_, u32>(&args.slice(..).get_mapped_range().unwrap()).to_vec();
    let instances = bytemuck::cast_slice::<_, MeshInstance>(&out.slice(..).get_mapped_range().unwrap()).to_vec();
    (words.chunks(5).map(|a| a[1]).collect(), instances)
}

#[test]
fn levels_picked_on_the_gpu_are_the_cpus() {
    use crate::static_mesh::lods::{LodSet, UNKNOWN, pick, placed};
    use crate::{Level, Lods, MAX_LEVELS};
    let gpu = pollster::block_on(crate::Gpu::headless(1, 1)).expect("opens test adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let profiler = crate::timing::Profiler::new(device, queue, crate::Tier::High, false);
    let mesh = crate::MeshId::of;
    let lods = Lods::new(vec![
        Level::new(vec![mesh(0)], 20.0),
        Level::new(vec![mesh(1), mesh(2)], 50.0).fading(0.2),
        Level::new(vec![mesh(3)], 100.0).within(90.0),
        // A level that draws nothing: its instances are counted in no draw.
        Level::new(Vec::new(), 125.0),
    ])
    .sized([0.5, 0.4, 1.0])
    .reaching(110.0)
    .giving_way_within(3.0);
    let draws: Vec<(usize, u32)> = vec![(0, 3), (1, 6), (1, 9), (2, 12)];
    let open = MeshView::new([[0.0; 4]; 6]);
    let outside = MeshView::new([[1.0, 0.0, 0.0, -1000.0]; 6]);
    let eye = [0.3, 1.0, 0.2];
    let depth_eye = [8.0, 0.0, -4.0];
    let camera = CullCamera { view: crate::IDENTITY, scale: [1.0; 2], occlusion: false, temporal: false, eye, depth_eye };
    for count in [100usize, MIN_CLUSTERED_INSTANCES + 1] {
        let data: Vec<MeshInstance> = (0..count)
            .map(|i| {
                let s = [0.5, 1.0, 2.0, 3.0][i % 4];
                let mut t = crate::IDENTITY;
                (0..3).for_each(|c| t[c][c] = s);
                let a = i as f32 * 2.399;
                let r = (i * 7919 % 1300) as f32 * 0.1;
                t[3] = [r * a.cos(), (i % 3) as f32, r * a.sin(), [1.0, 0.7][i % 2]];
                MeshInstance { transform: t, color: [1.0; 4] }
            })
            .collect();
        let set = InstanceSet::new(([0.0, 0.5, 0.0], 1.0), &data);
        let mut input = crate::InstanceBuffer::storage(device, "lod test instances");
        input.upload(device, queue, &set.data);
        let clusters = Clusters::new(device, queue, &set);
        let mut lod = LodSet::new(device, &lods, &set, true);
        let mut culling = Culling::new(device, None);
        let distance = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
        let mut memory = vec![UNKNOWN; count];
        // Two frames: the second from an eye moved a little, so some keep their level by the
        // band; then one whose bounds are short of what comes.
        for (frame, eye) in [eye, [eye[0] + 1.3, eye[1], eye[2] - 0.7], [eye[0] + 1.3, eye[1], eye[2] - 0.7]].into_iter().enumerate() {
            let camera = CullCamera { eye, ..camera };
            // Skip the first cascade, then reuse one depth pick for two cascades. On the
            // middle frame only the prepass survives and must pick from the camera instead.
            let cascade = if frame == 1 { outside } else { open };
            // The last frame has no prepass. Its last cascade must still use the
            // depth eye, even though it occupies the last slot.
            let has_prepass = frame != 2;
            let views = [open, outside, cascade, cascade, open];
            let views = &views[..4 + usize::from(has_prepass)];
            let mut bounds = [0; MAX_LEVELS];
            lod.bounds(&set, &[eye, depth_eye], &mut bounds);
            if frame == 2 {
                bounds = bounds.map(|b| b / 3);
            }
            let (until, size, near) = lods.uniform();
            let levels = CullLevels { levels: 4, until, size, near, bounds, draws: draws.clone() };
            culling.begin(views.len(), has_prepass, camera);
            culling.add(device, 0, &input.buffer, Some(&clusters), lod.state.as_ref(), &set, levels).unwrap();
            culling.finish(device, queue, views, crate::SWAY_MARGIN);
            let (counts, out) = frame_of(&culling, device, queue, &profiler);
            // What the CPU picks: per level, the camera's (remembering) and the depth view's.
            let mut camera_levels = [0u32; MAX_LEVELS + 1];
            let mut depth_levels = [0u32; MAX_LEVELS + 1];
            let mut gives_way = 0;
            for (instance, memory) in set.data.iter().zip(&mut memory) {
                let (origin, scale, share) = placed(instance);
                let p = pick(&lods, distance(origin, eye), scale, share, *memory);
                *memory = p.state;
                camera_levels[p.level] += p.drawn as u32;
                if p.next {
                    camera_levels[p.level + 1] += 1;
                }
                gives_way += (p.gives_way && p.drawn && p.level == 0) as u32;
                let q = pick(&lods, distance(origin, depth_eye), scale, share, UNKNOWN);
                depth_levels[q.level] += q.drawn as u32;
                if q.next {
                    depth_levels[q.level + 1] += 1;
                }
            }
            let stride = views.len();
            for (d, &(level, _)) in draws.iter().enumerate() {
                let (want, want_depth) = if frame == 2 {
                    (camera_levels[level].min(bounds[level]), depth_levels[level].min(bounds[level]))
                } else {
                    assert!(bounds[level] >= camera_levels[level].max(depth_levels[level]), "count {count} level {level}");
                    (camera_levels[level], depth_levels[level])
                };
                let depth = if frame == 1 { 0 } else { want_depth };
                assert_eq!(
                    &counts[d * stride..][..stride],
                    &[want, 0, depth, depth, want][..stride],
                    "count {count}, frame {frame}, draw {d}: camera, cascades and prepass"
                );
            }
            // What the camera's level-0 run holds gives way near the eye; a fade's two halves
            // are complementary (the level-1 run's dissolves and the level-2 run's of those).
            let run = culling.sets[0].runs[0];
            let first = &out[(culling.sets[0].out + run[0]) as usize..][..counts[0] as usize];
            assert_eq!(first.iter().filter(|i| i.transform[1][3] == 1.0).count() as u32, gives_way.min(counts[0]));
            if frame == 0 {
                let fading = |level: usize| {
                    let run = culling.sets[0].runs[level];
                    let n = counts[draws.iter().position(|&(l, _)| l == level).unwrap() * stride] as usize;
                    let all = &out[(culling.sets[0].out + run[0]) as usize..][..n];
                    let mut shares: Vec<f32> = all.iter().map(|i| i.transform[0][3]).filter(|&w| w > 0.0).collect();
                    shares.sort_by(f32::total_cmp);
                    shares
                };
                // Each one inside the fade is at level 1 dissolved t and at level 2 by 1 - t (> 0).
                let (mid, far) = (fading(1), fading(2));
                assert!(!far.is_empty() && mid.len() <= far.len(), "some are inside the fade");
                let sum: f32 = mid.iter().sum::<f32>() + far.iter().sum::<f32>();
                assert!((sum - far.len() as f32).abs() < 1e-3 * far.len() as f32, "complementary: {sum} over {}", far.len());
            }
        }
    }
}

/// A set of more instances than a storage binding of the device holds is left to the CPU; one that
/// fits, in a buffer that has grown past the binding, is culled (as an LOD set's may be, whose runs
/// are short).
#[test]
fn a_set_is_culled_while_a_binding_holds_its_instances() {
    let instance = size_of::<MeshInstance>();
    let limit = 3000 * instance;
    let _held = crate::gpu::tight::Storage::of(limit as u64);
    let gpu = pollster::block_on(crate::Gpu::headless(1, 1)).expect("opens test adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let profiler = crate::timing::Profiler::new(device, queue, crate::Tier::High, false);
    let camera = CullCamera {
        view: crate::IDENTITY,
        scale: [1.0; 2],
        occlusion: false,
        temporal: false,
        eye: [0.0; 3],
        depth_eye: [0.0; 3],
    };
    let views = [MeshView::new([[0.0; 4]; 6]); 2];
    for count in [2900usize, 3001] {
        let set = InstanceSet::new(
            ([0.0; 3], 1.0),
            &vec![MeshInstance { transform: crate::IDENTITY, color: [1.0; 4] }; count],
        );
        let mut input = crate::InstanceBuffer::storage(device, "large test instances");
        input.upload(device, queue, &set.data);
        assert!(input.buffer.size() > limit as u64, "the buffer has room for more than a binding");
        let mut culling = Culling::new(device, None);
        culling.begin(views.len(), false, camera);
        // Of an LOD set far off: its bound says that few of them are drawn.
        let levels = CullLevels { bounds: [500, 0, 0, 0], ..CullLevels::whole(count, 3) };
        let added = culling.add(device, 0, &input.buffer, None, None, &set, levels);
        assert_eq!(added, (count == 2900).then_some(0), "{count} instances");
        if added.is_some() {
            culling.finish(device, queue, &views, crate::SWAY_MARGIN);
            assert_eq!(frame_of(&culling, device, queue, &profiler).0, [500, 500]);
        }
    }
}
