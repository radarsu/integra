//! The leaf cards' shapes, baked once (leaf_cards.wgsl, leaf_bake.wgsl): every shape a
//! foliage card can show (`VARIANTS` of broad leaves, as many of needles, the one blade), its
//! coverage alone, in the layers of one R8 texture array with a full mip chain.
//!
//! The scene's draws trace a card's shape exactly (static_mesh.wgsl `leaf_card`): a loop over its
//! leaves or shoots per fragment, crisp at any magnification. The passes that need no more than a
//! card's outline read it from here instead (`baked_cover`): the sun's shadow maps, where a crown
//! covers tens of thousands of texels in each of four cascades and tracing it was most of what
//! the shadows cost, and the prepass. Each level is traced at its own texels' size, so the bake
//! keeps what the traced shape does far away (leaves swelling to close their gaps, needles
//! merging into the spray) where a box-filtered chain would thin a crown into a haze. Level 0's
//! coverage ramps over about a texel and a half, a clamped distance to the edge: bilinear reads of
//! it put the edge where tracing does to within a fraction of a texel when a shadow map magnifies
//! a card (Green 2007, *Improved Alpha-Tested Magnification for Vector Textures*).
//!
//! 33 layers of 256² R8 with their mips: 2.9 MB, made with one pass per layer and level at
//! startup.

use crate::Tier;

/// Shapes of each kind of card that has more than one (`LEAF_VARIANTS` in leaf_cards.wgsl).
pub(crate) const VARIANTS: u32 = 16;
/// Broad leaves' variants, needles', the blade.
const LAYERS: u32 = 2 * VARIANTS + 1;
/// Level 0's side in texels (`LEAF_SIZE` in leaf_bake.wgsl).
const SIZE: u32 = 256;
/// Levels down to one texel (`LEAF_LEVELS` in leaf_bake.wgsl).
const LEVELS: u32 = SIZE.ilog2() + 1;

/// The baked shapes and how they are read: what the view group's bindings 17 and 18 hold.
pub(crate) struct LeafCards {
    pub(crate) view: wgpu::TextureView,
    pub(crate) sampler: wgpu::Sampler,
}

impl LeafCards {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, tier: Tier) -> Self {
        const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("leaf cards"),
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: LAYERS },
            mip_level_count: LEVELS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let module = crate::tier::shader_module(device, tier, "leaf cards", crate::Variant::FULL);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("leaf cards"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("leaf cards"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_leaf_bake"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_leaf_bake"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("leaf cards") });
        for layer in 0..LAYERS {
            for level in 0..LEVELS {
                let target = texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("leaf card level"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // SAFETY: the triangle covers the whole level, without blending, so
                            // every texel is written before it is stored.
                            load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&pipeline);
                // The vertex range names the layer and the level (leaf_bake.wgsl).
                let draw = layer * LEVELS + level;
                pass.draw(3 * draw..3 * draw + 3, 0..1);
            }
        }
        queue.submit([encoder.finish()]);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("leaf cards"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self { view, sampler }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bake_and_its_shaders_agree_on_its_shape() {
        let text =
            |file| std::fs::read_to_string(format!("{}/src/shaders/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let bake = text("leaf_bake.wgsl");
        assert!(bake.contains(&format!("const LEAF_SIZE: u32 = {SIZE}u;")));
        assert!(bake.contains(&format!("const LEAF_LEVELS: u32 = {LEVELS}u;")));
        assert!(text("leaf_cards.wgsl").contains(&format!("const LEAF_VARIANTS: i32 = {VARIANTS};")));
    }
}
