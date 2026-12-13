//! A/B the previous range-count cap against byte-cost coalescing, including real queue writes.
use super::*;
use std::time::Instant;

#[test]
#[ignore = "measures queue writes on an actual adapter; run by hand"]
fn sparse_upload_cost() {
    let gpu = pollster::block_on(crate::Gpu::headless(1, 1)).expect("opens adapter");
    let (device, queue) = (&gpu.device, &gpu.queue);
    println!("adapter: {}", gpu.adapter_name());
    for (stride, streams) in [(80, 1), (4096, 4)] {
        let count = if stride == 80 { 262_144 } else { 16_384 };
        let data = vec![17u8; count * stride];
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sparse upload benchmark"),
            size: data.len() as u64,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut patterns = vec![
            ("dense", vec![0..256]),
            ("close", (0..64).map(|i| i * 4..i * 4 + 1).collect()),
            ("scattered24", (0..24).map(|i| i * 256..i * 256 + 1).collect()),
            ("scattered64", (0..64).map(|i| i * 256..i * 256 + 1).collect()),
            ("wide64", (0..64).map(|i| i * 1024.min(count as u32 / 64)..i * 1024.min(count as u32 / 64) + 1).collect()),
        ];
        if stride == 80 {
            patterns.push(("far64", (0..64).map(|i| i * 4096..i * 4096 + 1).collect()));
        }
        for (name, dirty) in patterns {
            let mut old = dirty.clone();
            if old.len() > 32 {
                old = vec![old[0].start..old.last().unwrap().end];
            }
            let mut new = dirty.clone();
            coalesce(&mut new, stride, streams);
            let mut samples: [Vec<f64>; 2] = Default::default();
            for iteration in 0..50 {
                // Alternate order so a strategy does not always inherit the other's warmup.
                for index in [iteration % 2, 1 - iteration % 2] {
                    let ranges = if index == 0 { &old } else { &new };
                    let start = Instant::now();
                    for range in ranges {
                        for stream in 0..streams {
                            let offset = (stream * count + range.start as usize) * (stride / streams);
                            let len = (range.end - range.start) as usize * (stride / streams);
                            write_buffer(queue, &buffer, offset as u64, &data[offset..offset + len]);
                        }
                    }
                    queue.submit([]);
                    let us = start.elapsed().as_secs_f64() * 1e6;
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    if iteration >= 10 {
                        samples[index].push(us);
                    }
                }
            }
            for (i, ranges) in [&old, &new].into_iter().enumerate() {
                samples[i].sort_unstable_by(f64::total_cmp);
                let bytes: usize = ranges.iter().map(|r| (r.end - r.start) as usize * stride).sum();
                println!(
                    "upload {name}, stride {stride}, streams {streams}, {}: {} writes, {bytes} bytes, CPU p50 {:.3} us, p95 {:.3} us",
                    ["cap32", "cost"][i],
                    ranges.len() * streams,
                    samples[i][20],
                    samples[i][38]
                );
            }
            // Planning is reported separately from allocation, copying and submission.
            let start = Instant::now();
            for _ in 0..10_000 {
                let mut ranges = std::hint::black_box(dirty.clone());
                coalesce(&mut ranges, stride, streams);
                std::hint::black_box(ranges);
            }
            println!("planning {name}, stride {stride}: {:.3} us", start.elapsed().as_secs_f64() * 100.0);
        }
    }
}
