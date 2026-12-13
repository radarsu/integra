//! The VFX library's textures: the layer array and the colour ramps, their bind group, mip levels
//! halved on the CPU, and ramps through colour stops ([`ramp`]).

use super::*;

pub(super) fn layer_texture(device: &wgpu::Device, size: u32, layers: u32, mips: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vfx layers"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: layers.max(1) },
        mip_level_count: mips.max(1),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        // Copied out of when a resident array grows or shrinks.
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

pub(super) fn ramp_texture(device: &wgpu::Device, rows: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vfx ramps"),
        size: wgpu::Extent3d { width: RAMP_WIDTH as u32, height: rows.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

pub(super) fn write_ramps(queue: &wgpu::Queue, ramps: &wgpu::Texture, halves: &[u16], rows: u32) {
    uploads::write_texture(
        queue,
        ramps.as_image_copy(),
        bytemuck::cast_slice(halves),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(RAMP_WIDTH as u32 * 8), rows_per_image: Some(rows) },
        wgpu::Extent3d { width: RAMP_WIDTH as u32, height: rows, depth_or_array_layers: 1 },
    );
}

pub(super) fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    layers: &wgpu::Texture,
    ramps: &wgpu::Texture,
    sampler: &wgpu::Sampler,
    tables: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let layers = layers.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let ramps = ramps.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vfx"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&layers) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&ramps) },
            wgpu::BindGroupEntry { binding: 3, resource: tables.as_entire_binding() },
        ],
    })
}

/// An RGBA8 square of side `side` halved: each texel the mean of four, opacity-weighted so a
/// frame's colour does not darken towards its transparent edges (the alpha itself averaged).
#[cfg(test)]
pub(crate) fn halve_for_tests(level: &[u8], side: u32) -> Vec<u8> {
    halve(level, side)
}

pub(super) fn halve(level: &[u8], side: u32) -> Vec<u8> {
    let s = side as usize;
    let h = (s / 2).max(1);
    let mut out = vec![0u8; h * h * 4];
    for y in 0..h {
        for x in 0..h {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = (((y * 2 + dy).min(s - 1)) * s + (x * 2 + dx).min(s - 1)) * 4;
                for c in 0..4 {
                    sum[c] += u32::from(level[i + c]);
                }
            }
            let o = (y * h + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + 2) / 4) as u8;
            }
        }
    }
    out
}

/// `value` as a half float (round to nearest, finite values in range).
pub(super) fn half(value: f32) -> u16 {
    let bits = value.clamp(-65504.0, 65504.0).to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x7f_ffff;
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let m = (mantissa | 0x80_0000) >> (1 - exponent);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    let rounded = mantissa + 0x1000;
    if rounded & 0x80_0000 != 0 {
        return sign | (((exponent + 1) as u16) << 10);
    }
    sign | ((exponent as u16) << 10) | (rounded >> 13) as u16
}

/// A colour ramp through `stops` (position 0..1, linear RGB light), linear between them and
/// held past the ends: what a game's ramp data turns into ([`VfxLibrary::ramps`]).
pub fn ramp(stops: &[(f32, [f32; 3])]) -> [[f32; 4]; RAMP_WIDTH] {
    let mut out = [[0.0; 4]; RAMP_WIDTH];
    for (i, texel) in out.iter_mut().enumerate() {
        let t = i as f32 / (RAMP_WIDTH - 1) as f32;
        let c = match stops.iter().position(|(p, _)| *p >= t) {
            None => stops.last().map_or([0.0; 3], |s| s.1),
            Some(0) => stops[0].1,
            Some(k) => {
                let (a, b) = (stops[k - 1], stops[k]);
                let f = ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
                add(scale(a.1, 1.0 - f), scale(b.1, f))
            }
        };
        *texel = [c[0], c[1], c[2], 1.0];
    }
    out
}
