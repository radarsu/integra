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
//! 33 layers of 256² R8 with their mips: 2.9 MB, made with one pass per layer and level on
//! the first foliage upload or during prewarming.

use crate::Tier;

/// Shapes of each kind of card that has more than one (`LEAF_VARIANTS` in leaf_cards.wgsl).
pub(crate) const VARIANTS: u32 = 16;
/// Broad leaves' variants, needles', the blade.
const LAYERS: u32 = 2 * VARIANTS + 1;
/// Level 0's side in texels (`LEAF_SIZE` in leaf_bake.wgsl).
const SIZE: u32 = 256;
/// Levels down to one texel (`LEAF_LEVELS` in leaf_bake.wgsl).
const LEVELS: u32 = SIZE.ilog2() + 1;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// The depth passes share this layout even with no foliage. Use two 1×1 layers until
/// there are cards to draw. WebGL2 infers TEXTURE_2D for a single layer, but this
/// binding is a TEXTURE_2D_ARRAY.
pub(crate) fn depth_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    views: &wgpu::Buffer,
    scene: &wgpu::Buffer,
    bake: Option<(&wgpu::Queue, Tier)>,
) -> wgpu::BindGroup {
    let (side, layers, levels) = if bake.is_some() { (SIZE, LAYERS, LEVELS) } else { (1, 2, 1) };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("leaf cards"),
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    if let Some((queue, tier)) = bake {
        bake_shapes(device, queue, tier, &texture);
    }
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
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("view"),
        layout,
        entries: &[
            crate::view_entry(views),
            wgpu::BindGroupEntry { binding: 1, resource: scene.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 17, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 18, resource: wgpu::BindingResource::Sampler(&sampler) },
        ],
    })
}

impl crate::Renderer {
    pub(crate) fn ensure_leaf_cards(&mut self) {
        if !self.leaf_cards_ready {
            self.view_a = depth_group(
                &self.device,
                &self.layouts.view_a,
                &self.view_buffer,
                &self.scene_buffer,
                Some((&self.queue, self.caps.tier)),
            );
            self.leaf_cards_ready = true;
        }
    }
}

fn bake_shapes(device: &wgpu::Device, queue: &wgpu::Queue, tier: Tier, texture: &wgpu::Texture) {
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
