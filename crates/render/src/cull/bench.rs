//! Isolated GPU culling costs, including the fully visible and small-set cases. Run the ignored
//! test on a real adapter; a software adapter's times describe only its emulation.

use super::*;
use crate::visibility::{InstanceSet, MeshView};
use crate::{FrameStats, Gpu, InstanceBuffer, Tier};

fn percentile(samples: &mut [f32], share: f32) -> f32 {
    samples.sort_unstable_by(f32::total_cmp);
    samples[((samples.len() - 1) as f32 * share).round() as usize]
}

fn grid(count: usize) -> InstanceSet {
    let side = (count as f32).sqrt().ceil() as usize;
    let instances: Vec<_> = (0..count)
        .map(|i| MeshInstance {
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [i as f32 % side as f32 - side as f32 * 0.5, (i / side) as f32 - side as f32 * 0.5, -300.0, 1.0],
            ],
            color: [1.0; 4],
        })
        .collect();
    InstanceSet::new(([0.0; 3], 0.25), &instances)
}

fn view(half: f32) -> MeshView {
    MeshView::new([
        [1.0, 0.0, 0.0, half],
        [-1.0, 0.0, 0.0, half],
        [0.0, 1.0, 0.0, half],
        [0.0, -1.0, 0.0, half],
        [0.0, 0.0, 1.0, 1000.0],
        [0.0, 0.0, -1.0, 0.0],
    ])
}

#[test]
#[ignore = "measures an actual adapter; run by hand"]
fn retained_culling_cost() {
    let gpu = pollster::block_on(Gpu::headless(64, 64)).expect("opens adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let mut profiler = crate::timing::Profiler::new(device, queue, Tier::High, true);
    assert!(profiler.timed(), "the benchmark requires GPU timestamps");
    println!("adapter: {}", gpu.adapter_name());
    let mut culling = Culling::new(device, None);
    // A synthetic, completely covering occluder five metres from the camera.
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("culling benchmark depth"),
        size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth = depth.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &depth,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 1.0, a: 5.0 }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    }));
    queue.submit([encoder.finish()]);
    culling.ensure_hiz(device, &depth, (64, 64));
    let camera = CullCamera {
        view: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        scale: [1.0; 2],
        occlusion: false,
        temporal: false,
        eye: [0.0; 3],
        depth_eye: [0.0; 3],
    };
    let mut frame = 0;
    for count in [64, 4096, 65_536] {
        let set = grid(count);
        let mut input = InstanceBuffer::storage(device, "culling benchmark instances");
        input.upload(device, queue, &set.data);
        let clusters = Clusters::new(device, queue, &set);
        for slots in [2, 6] {
            for case in ["visible", "narrow", "occluded"] {
                let half = if case == "narrow" { (count as f32).sqrt() / 8.0 } else { 1000.0 };
                let views = vec![view(half); slots];
                let occlusion = case == "occluded";
                culling.begin(slots, true, CullCamera { occlusion, ..camera });
                culling.add(device, 0, &input.buffer, Some(&clusters), None, &set, CullLevels::whole(set.len(), 3)).unwrap();
                culling.finish(device, queue, &views, crate::SWAY_MARGIN);
                let mut samples = Vec::new();
                for iteration in 0..80 {
                    frame += 1;
                    profiler.begin();
                    let mut encoder = device.create_command_encoder(&Default::default());
                    // Repeat to make the small cases measurable without timing CPU submission.
                    for _ in 0..8 {
                        culling.encode_frustum(&mut encoder, &profiler);
                        culling.encode_main(&mut encoder, &profiler, occlusion, None);
                    }
                    profiler.finish(&mut encoder, FrameStats { frame, ..Default::default() });
                    queue.submit([encoder.finish()]);
                    profiler.submitted();
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    let timing = profiler.collect(device).expect("timestamps returned");
                    assert_eq!(timing.frame, frame);
                    if iteration >= 20 {
                        samples.push(timing.passes.iter().map(|p| p.ms).sum::<f32>() / 8.0);
                    }
                }
                let p50 = percentile(&mut samples, 0.5);
                let p95 = percentile(&mut samples, 0.95);
                println!("cull {case}, instances {count}, views {slots}: p50 {p50:.6} ms, p95 {p95:.6} ms");
            }
        }
    }
}
