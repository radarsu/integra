//! Texture writes large enough to go through a staging buffer (filled into their textures at the
//! next submit, `device.rs`'s `STAGE_ABOVE`) land as written, and in the order they were made:
//! a staged write, a small direct write over part of it, then another staged write to a second
//! texture, read back with `copy_texture_to_buffer`. Runs over a CPU GL context only
//! (`scripts/soft.sh`):
//!
//!   scripts/soft.sh cargo test -p integra-webgl --test staged

mod common;

/// Over the staging threshold (4 MiB) as RGBA8, with rows that are not a multiple of 256 bytes.
const SIDE: u32 = 1100;

fn texel(seed: u32, x: u32, y: u32) -> [u8; 4] {
    let v = (x.wrapping_mul(73) ^ y.wrapping_mul(151)).wrapping_add(seed.wrapping_mul(97));
    [v as u8, (v >> 8) as u8, (v >> 3) as u8, 255]
}

fn image(seed: u32, width: u32, height: u32) -> Vec<u8> {
    (0..height).flat_map(|y| (0..width).flat_map(move |x| texel(seed, x, y))).collect()
}

fn texture(device: &wgpu::Device) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, origin: (u32, u32), size: (u32, u32), bytes: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: origin.0, y: origin.1, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.0 * 4), rows_per_image: Some(size.1) },
        wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
    );
}

/// The texture's texels, row by row.
fn read(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
    let row = (SIDE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * SIDE),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(SIDE) },
        },
        wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("mapped"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("polled");
    let mapped = buffer.slice(..).get_mapped_range().expect("the readback is mapped");
    mapped.chunks(row as usize).flat_map(|r| &r[..(SIDE * 4) as usize]).copied().collect()
}

#[test]
fn staged_writes_land_in_the_order_they_were_made() {
    let Some((device, queue)) = common::device() else { return };
    let (first, second) = (texture(&device), texture(&device));
    let patch = ((100, 200), (64, 32));
    write(&queue, &first, (0, 0), (SIDE, SIDE), &image(1, SIDE, SIDE));
    write(&queue, &first, patch.0, patch.1, &image(2, patch.1.0, patch.1.1));
    write(&queue, &second, (0, 0), (SIDE, SIDE), &image(3, SIDE, SIDE));
    queue.submit([]);

    let texels = read(&device, &queue, &first);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let inside =
                (patch.0.0..patch.0.0 + patch.1.0).contains(&x) && (patch.0.1..patch.0.1 + patch.1.1).contains(&y);
            let expected = if inside { texel(2, x - patch.0.0, y - patch.0.1) } else { texel(1, x, y) };
            let at = ((y * SIDE + x) * 4) as usize;
            assert_eq!(texels[at..at + 4], expected, "first texture at ({x}, {y})");
        }
    }
    assert_eq!(read(&device, &queue, &second), image(3, SIDE, SIDE), "second texture");
}
