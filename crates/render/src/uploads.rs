//! What the renderer sends the GPU: every byte written to a buffer or a texture, or given to a
//! buffer as it is made, counted on its way, so each frame's stats say how much it uploaded
//! ([`crate::FrameStats::uploaded`]). Work that should follow change but runs every frame (a set
//! of instances gathered and re-sent while nothing moved, a volume re-sent whole when a slab of it
//! changed) shows here first, long before it shows in frame times.
//!
//! The count is the process's: every renderer in it adds to it, and each frame takes what was
//! added since the one before. A process runs one renderer, but for tests.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

/// Join sorted dirty ranges when resending the gap costs less than another queue write.
/// A write's fixed cost is budgeted as 128 KiB of copying (uploads/bench.rs, native D3D12).
/// Unlike a range-count cap this never turns distant edits into an arbitrarily large upload.
/// Multi-stream layouts save one write per stream; `bytes_per_item` includes CPU rebuilding
/// traffic too when resending a gap requires transforming its vertices.
pub(crate) fn coalesce(ranges: &mut Vec<Range<u32>>, bytes_per_item: usize, streams: usize) {
    let Some(first) = ranges.first().cloned() else { return };
    let mut span = first;
    let mut out = 0;
    for i in 1..ranges.len() {
        let next = &ranges[i];
        let gap = next.start.saturating_sub(span.end) as usize;
        if gap.saturating_mul(bytes_per_item) <= 128 * 1024 * streams {
            span.end = span.end.max(next.end);
        } else {
            ranges[out] = span;
            out += 1;
            span = ranges[i].clone();
        }
    }
    ranges[out] = span;
    ranges.truncate(out + 1);
}

static UPLOADED: AtomicU64 = AtomicU64::new(0);

fn count(bytes: usize) {
    UPLOADED.fetch_add(bytes as u64, Ordering::Relaxed);
}

/// `queue.write_buffer`, counted.
pub(crate) fn write_buffer(queue: &wgpu::Queue, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
    count(data.len());
    queue.write_buffer(buffer, offset, data);
}

/// `queue.write_texture`, counted.
pub(crate) fn write_texture(
    queue: &wgpu::Queue,
    texture: wgpu::TexelCopyTextureInfo<'_>,
    data: &[u8],
    layout: wgpu::TexelCopyBufferLayout,
    size: wgpu::Extent3d,
) {
    count(data.len());
    queue.write_texture(texture, data, layout, size);
}

/// Create an unmapped buffer and upload its initial contents, counted once. WebGPU can throw
/// synchronously for mapped-at-creation buffers (including after device loss), trapping the
/// browser's frame before it can recover the device. Queue writes need no mapped ArrayBuffer.
pub(crate) fn buffer_init(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    descriptor: &wgpu::util::BufferInitDescriptor<'_>,
) -> wgpu::Buffer {
    let contents = descriptor.contents;
    count(contents.len());
    let align = wgpu::COPY_BUFFER_ALIGNMENT as usize;
    let size = contents.len().next_multiple_of(align);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: descriptor.label,
        size: size as u64,
        usage: descriptor.usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let whole = contents.len() / align * align;
    if whole != 0 {
        queue.write_buffer(&buffer, 0, &contents[..whole]);
    }
    if whole != contents.len() {
        let mut tail = [0; wgpu::COPY_BUFFER_ALIGNMENT as usize];
        tail[..contents.len() - whole].copy_from_slice(&contents[whole..]);
        queue.write_buffer(&buffer, whole as u64, &tail);
    }
    buffer
}

/// The bytes uploaded since the last call.
pub(crate) fn take() -> u64 {
    UPLOADED.swap(0, Ordering::Relaxed)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "uploads/bench.rs"]
mod bench;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn dirty_ranges_pay_for_the_gap_and_the_number_of_streams() {
        let mut empty = vec![];
        coalesce(&mut empty, 80, 1);
        assert!(empty.is_empty());
        let mut ranges = vec![0..1, 1639..1640, 3279..3280];
        coalesce(&mut ranges, 80, 1);
        assert_eq!(ranges, [0..1640, 3279..3280]); // 131,040 bytes saved a write; 131,120 did not.
        let mut ranges: Vec<_> = (0..64).map(|i| i * 2048..i * 2048 + 1).collect();
        let exact = ranges.clone();
        coalesce(&mut ranges, 80, 1);
        assert_eq!(ranges, exact, "many scattered edits must not upload their entire span");
        let mut ranges = vec![0..1, 129..130, 259..260];
        coalesce(&mut ranges, 4096, 4);
        assert_eq!(ranges, [0..130, 259..260]);
        let mut overlapping = vec![0..2, 0..1, 1..4, 4..5];
        coalesce(&mut overlapping, 16, 1);
        assert_eq!(overlapping, [0..5]);
    }

    #[test]
    fn queued_initial_contents_preserve_bytes_and_zero_padding() {
        let gpu = match pollster::block_on(crate::Gpu::headless(1, 1)) {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("skipped: {error}");
                return;
            }
        };
        let (device, queue) = (&gpu.device, &gpu.queue);
        for len in [0usize, 1, 2, 3, 4, 5, 16, 1024 * 1024 + 1] {
            let contents: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let buffer = buffer_init(
                device,
                queue,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("queued upload test"),
                    contents: &contents,
                    usage: wgpu::BufferUsages::COPY_SRC,
                },
            );
            assert_eq!(buffer.size(), len.next_multiple_of(4) as u64);
            assert!(buffer.usage().contains(wgpu::BufferUsages::COPY_DST));
            if len == 0 {
                continue;
            }
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("queued upload readback"),
                size: buffer.size(),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.copy_buffer_to_buffer(&buffer, 0, &readback, 0, buffer.size());
            queue.submit([encoder.finish()]);
            readback.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = readback.slice(..).get_mapped_range().unwrap();
            assert_eq!(&bytes[..len], contents);
            assert!(bytes[len..].iter().all(|&byte| byte == 0));
            drop(bytes);
            readback.unmap();
        }
    }
}
