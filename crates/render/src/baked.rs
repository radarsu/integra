//! What the scene's shaders read rather than work out, in one texture array (`baked_maps`, group 0
//! bindings 17 and 18): the noise lattice every procedural surface is drawn from
//! (noise_baked.wgsl), and the leaf cards' shapes (leaf_cards.rs).
//!
//! The lattice is two layers of 256² hashed values, written from the CPU when the renderer is made:
//! an octave of value noise loads one texel where hashing it took 8 rounds of integer multiplies, a
//! cell pattern nine where it took 54. Surfaces interpolate between its points as they did, so they
//! are as smooth and as crisp at any distance; their pattern repeats every 256 cells. The leaf
//! cards' layers follow it once there is foliage to draw.
//!
//! One array, not one texture each: a layered scan's fragment stage reads 16 sampled textures at
//! `High`, WebGPU's floor (scenery.rs `the_layered_pipelines_fit_the_sampled_texture_limit`).

use crate::leaf_cards;
use crate::shatter::pcg;

/// Every layer's side in texels at level 0, and the lattice's period (`NOISE_PERIOD` in
/// noise_baked.wgsl, `LEAF_SIZE` in leaf_bake.wgsl).
pub(crate) const SIZE: u32 = 256;
/// The lattice's layers, before the leaf cards' (`LATTICE_LAYER`, `SITES_LAYER`).
pub(crate) const LATTICE_LAYERS: u32 = 2;
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub(crate) struct Baked {
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// Whether the leaf cards' layers are there.
    pub(crate) leaves: bool,
}

impl Baked {
    /// The lattice alone, or with `leaves` the leaf cards' shapes after it.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, tier: crate::Tier, leaves: bool) -> Baked {
        let (layers, levels) =
            if leaves { (LATTICE_LAYERS + leaf_cards::LAYERS, leaf_cards::LEVELS) } else { (LATTICE_LAYERS, 1) };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("baked maps"),
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: layers },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &lattice(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE * 4), rows_per_image: Some(SIZE) },
            wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: LATTICE_LAYERS },
        );
        if leaves {
            leaf_cards::bake(device, queue, tier, &texture);
        }
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("baked maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Baked { view, sampler, leaves }
    }

    /// Its bindings in a group 0.
    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 2] {
        [
            wgpu::BindGroupEntry { binding: 17, resource: wgpu::BindingResource::TextureView(&self.view) },
            wgpu::BindGroupEntry { binding: 18, resource: wgpu::BindingResource::Sampler(&self.sampler) },
        ]
    }

    /// The depth passes' group 0.
    pub(crate) fn depth_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        views: &wgpu::Buffer,
        scene: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let [maps, sampler] = self.entries();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view"),
            layout,
            entries: &[
                crate::view_entry(views),
                wgpu::BindGroupEntry { binding: 1, resource: scene.as_entire_binding() },
                maps,
                sampler,
            ],
        })
    }
}

/// Its bindings in a group 0's layout.
pub(crate) fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        wgpu::BindGroupLayoutEntry {
            binding: 17,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        crate::pipelines::sampler_entry(18, wgpu::SamplerBindingType::Filtering),
    ]
}

/// A lattice point's value (common.wgsl `hash2`), in 8 bits.
fn value(x: u32, y: u32) -> u8 {
    (pcg(x.wrapping_add(pcg(y.wrapping_add(0x9e37_79b9)))) >> 24) as u8
}

/// The lattice's two layers: at each point the values at it, one along x, one along y and one along
/// both (round the edges, so it repeats); then a cell's centre and its id (`cell_site`).
fn lattice() -> Vec<u8> {
    let points = |texel: fn(u32, u32) -> [u8; 4]| (0..SIZE).flat_map(move |y| (0..SIZE).flat_map(move |x| texel(x, y)));
    points(|x, y| {
        let (right, down) = ((x + 1) % SIZE, (y + 1) % SIZE);
        [value(x, y), value(right, y), value(x, down), value(right, down)]
    })
    .chain(points(|x, y| [value(x, y), value(x + 91, y + 37), value(x + 13, y + 71), 255]))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_read_the_layers_it_has() {
        let text =
            |file| std::fs::read_to_string(format!("{}/src/shaders/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let noise = text("noise_baked.wgsl");
        assert!(noise.contains(&format!("const NOISE_PERIOD: i32 = {SIZE};")));
        assert!(noise.contains("const LATTICE_LAYER: i32 = 0;"));
        assert!(noise.contains(&format!("const SITES_LAYER: i32 = {};", LATTICE_LAYERS - 1)));
        assert!(text("static_mesh.wgsl").contains(&format!("const LEAF_LAYER: i32 = {LATTICE_LAYERS};")));
    }

    #[test]
    fn the_lattice_repeats_and_spreads_evenly() {
        let texels = lattice();
        let side = SIZE as usize;
        assert_eq!(texels.len(), side * side * 4 * LATTICE_LAYERS as usize);
        let at = |x: usize, y: usize, c: usize| texels[(y % side * side + x % side) * 4 + c];
        for (x, y) in [(0, 0), (255, 3), (17, 255), (255, 255)] {
            assert_eq!(
                [at(x, y, 1), at(x, y, 2), at(x, y, 3)],
                [at(x + 1, y, 0), at(x, y + 1, 0), at(x + 1, y + 1, 0)]
            );
        }
        let mean = (0..side * side).map(|i| f64::from(texels[i * 4])).sum::<f64>() / (side * side) as f64;
        assert!((mean - 127.5).abs() < 1.0, "{mean}");
    }
}
