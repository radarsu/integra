//! **Soft sprites at half resolution**: the VFX's volumes always, and with
//! [`Settings::vfx_resolution`](crate::Settings::vfx_resolution) at half its flipbook sprites (those
//! the GPU expands from emitters too: smoke walls, fire, explosions), drawn into a target
//! of half the scene's resolution per side, a quarter of the pixels to shade and blend, then laid
//! back over the scene.
//!
//! ```text
//! scene ... soft sprites in front of none of the     the pass ends there (its samples kept)
//!           half-resolution ones (see below)
//!   ─► half-resolution depth                          the farthest of each 2×2 pixels' depths
//!                                                     (and their samples)
//!   ─► the half-resolution sprites and volumes        into a target of their own, cleared to
//!                                                     nothing, depth-tested against it (and
//!                                                     read by the volumes, to stop at)
//!   ─► laid back over the scene                       each pixel from the four texels round it,
//!                                                     weighted by how near their depth is to its own
//!   ─► the other soft sprites, rain and snow, guides  in a pass continuing the scene's
//! ```
//!
//! **Edges.** The half-resolution depth is each block's farthest, so a sprite behind the edge of
//! something nearer is drawn into the texels the edge crosses, not cut back from them; laying them
//! back, a pixel takes only the texels whose depth is near its own (bilinear among those), and
//! where none is near, the nearest in depth. So a pillar before a smoke wall keeps its edge sharp:
//! its pixels take the texels behind which nothing was drawn in front of it, the wall's pixels the
//! smoke beside it, and nothing halos.
//!
//! **Order.** Every soft sprite is drawn in one back-to-front order across its kinds
//! (`soft_order.rs`); the half-resolution sprites are laid over the scene at one place in it.
//! Among themselves they keep their order exactly (they are blended in it into their target, and
//! premultiplied "over" is associative: the target laid over the scene is the same as drawing them
//! one by one over it). The other kinds' runs are split at the place that leaves the fewest pairs
//! of sprites drawn the wrong way round (`soft_order::cut`): those before it drawn before (behind
//! every half-resolution sprite), those after it over them. Where the kinds do not overlap in
//! depth (a smoke wall, and ribbons and sparks in front of or behind it) nothing is wrong; where
//! they interleave (a ribbon threading through the smoke), each of the other kind's sprites is
//! wholly in front of or wholly behind all of the smoke. That is the trade made for one target
//! and one composite a frame rather than a pass switch at every crossing.
//!
//! **Cost.** Two targets of half the scene's size (its colour format, and depth) while the setting
//! is on or volumes are, and the scene's depth readable; on a frame with nothing drawn at half
//! resolution in view, nothing more than without it. Where only volumes are (the flipbooks at
//! full), the depth brought down and the composite are cut to the pixels the volumes cover
//! (`VolumeBuffers::bounds`). At `Fallback`, only where the scene is not multisampled (WebGL2 cannot read a
//! multisampled depth buffer): the setting is clamped to full resolution otherwise. The fill
//! budget (`fill.rs`) is counted at full resolution either way.

use crate::Tex;

/// The shader modules (soft_half.wgsl and the scene depth's reader): single-sampled, and
/// multisampled (`High`).
pub(crate) const MODULE: &str = "soft half";
pub(crate) const MODULE_MSAA: &str = "soft half msaa";

/// Where the flipbook sprites are drawn: at the scene's resolution, or at half of it per side.
/// Volumes are marched at half resolution either way ([`VfxResolution::halves`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum VfxResolution {
    #[default]
    Full,
    Half,
}

impl VfxResolution {
    /// Whether soft sprites of `kind` (`soft_order`) are drawn at half resolution: the volumes
    /// always (a march costs every pixel its steps: a quarter of the pixels is the largest saving
    /// there is, and gas has no edge a half-resolution texel would blur), the flipbooks (the
    /// frame's own and the emitters') at [`VfxResolution::Half`].
    pub(crate) fn halves(self, kind: usize) -> bool {
        use crate::soft_order::{VFX_EMITTED, VFX_SIM_SPRITES, VFX_SPRITES, VFX_VOLUMES};
        kind == VFX_VOLUMES
            || (self == VfxResolution::Half && (kind == VFX_SPRITES || kind == VFX_EMITTED || kind == VFX_SIM_SPRITES))
    }

    /// Whether the half-resolution targets and passes are wanted with `settings`: for the
    /// flipbooks at half, or for volumes.
    pub(crate) fn wanted(settings: &crate::Settings) -> bool {
        settings.vfx_resolution == VfxResolution::Half || settings.vfx_volumes != crate::VolumeDetail::Off
    }
}

/// The groups of the passes here (each single-sampled, multisampled): the half-resolution depth's
/// (the view, the scene's depth) and the composite's (those, the half-resolution depth and colour).
pub(crate) struct SoftHalfLayouts {
    pub(crate) depth: [wgpu::BindGroupLayout; 2],
    pub(crate) composite: [wgpu::BindGroupLayout; 2],
}

/// A depth texture read with `textureLoad`: single-sampled as an unfilterable float texture
/// (WebGL2's GLSL reads no depth texture so), multisampled as depth (`High` only).
fn depth_entry(binding: u32, multisampled: bool) -> wgpu::BindGroupLayoutEntry {
    let sample_type =
        if multisampled { wgpu::TextureSampleType::Depth } else { wgpu::TextureSampleType::Float { filterable: false } };
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled },
        count: None,
    }
}

pub(crate) fn layouts(device: &wgpu::Device) -> SoftHalfLayouts {
    let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
    };
    let view = wgpu::BindGroupLayoutEntry {
        visibility: wgpu::ShaderStages::FRAGMENT,
        ..crate::pipelines::uniform_entry(0, false)
    };
    let half = |multisampled| {
        layout(
            "soft half composite",
            &[
                view,
                depth_entry(1, multisampled),
                depth_entry(2, false),
                crate::pipelines::texture_entry(3, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        )
    };
    SoftHalfLayouts {
        depth: [layout("soft half depth", &[view, depth_entry(1, false)]), layout("soft half depth", &[view, depth_entry(1, true)])],
        composite: [half(false), half(true)],
    }
}

/// The half-resolution targets and the groups reading them.
pub(crate) struct SoftHalfTargets {
    pub(crate) colour: Tex,
    pub(crate) depth: Tex,
    pub(crate) depth_group: wgpu::BindGroup,
    pub(crate) composite_group: wgpu::BindGroup,
}

impl SoftHalfTargets {
    /// For a scene of `size` in `format`, its depth `depth` (multisampled or not), its main view in
    /// `views` (slot 0).
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &SoftHalfLayouts,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        (depth, multisampled): (&wgpu::TextureView, bool),
        views: &wgpu::Buffer,
    ) -> SoftHalfTargets {
        let half = (size.0.div_ceil(2).max(1), size.1.div_ceil(2).max(1));
        let colour = Tex::new(device, "soft half", half, format, 1);
        let half_depth = Tex::new(device, "soft half depth", half, crate::DEPTH_FORMAT, 1);
        let view = wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: views,
                offset: 0,
                size: wgpu::BufferSize::new(size_of::<crate::ViewUniform>() as u64),
            }),
        };
        let texture = |binding, view| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
        let m = usize::from(multisampled);
        let depth_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soft half depth"),
            layout: &layouts.depth[m],
            entries: &[view.clone(), texture(1, depth)],
        });
        let composite_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soft half composite"),
            layout: &layouts.composite[m],
            entries: &[view, texture(1, depth), texture(2, &half_depth.view), texture(3, &colour.view)],
        });
        SoftHalfTargets { colour, depth: half_depth, depth_group, composite_group }
    }
}
