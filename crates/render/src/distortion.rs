//! **Distortion** at [`Tier::High`](crate::Tier::High) ([`Settings::distortion`](crate::Settings::distortion)):
//! VFX that bend the light of what is behind them, as heat over a fire, a shockwave's front, a warp
//! of chakra or a portal's ripples do (`vfx.rs`: [`VfxSprite::distorting`](crate::VfxSprite::distorting),
//! [`VfxMaterial::distorting`](crate::VfxMaterial::distorting)).
//!
//! ```text
//! scene ... soft sprites, rain and snow   the pass (or the water's) ends there, its samples kept,
//!                                         resolved
//!   ─► copy of the scene's light          what the pushes are taken from
//!   ─► pushes (rg16float)                 each distortion adds how far it pushes the eye's ray
//!                                         (pixels across, down), tested against the scene's
//!                                         depth in its shader
//!   ─► the pushes laid over the scene,    in a pass continuing the scene's
//!      then the guides
//! ```
//!
//! Each distortion is a height (a sprite's flipbook opacity, a material's amount) whose slope on
//! screen sends the eye's ray elsewhere (shaders/vfx_distort.wgsl): a flipbook of rising gas
//! shimmers like heat, a band's soft edges bend like a lens, scrolling noise ripples. The slope is
//! read from the height on either side of each pixel, a little blurred, so it runs smoothly from
//! pixel to pixel (a slope between neighbouring pixels, or of a bilinear read, speckles and breaks
//! lines into steps). Pushes add up, so overlapping distortions bend together without seams. They
//! come after everything soft and see it all (the smoke behind a heat haze is bent with the
//! walls); a distortion pushes nothing where the scene stands in front of it, nor where its push
//! would pull in what stands in front of it.
//!
//! Off, and at `Fallback`: no pipeline, no target, no pass, and distortions are left out of the
//! frame. On, a frame with none in view draws as without it (no copy, no pass).

use crate::Tex;

/// The shader modules the distortions are drawn with (vfx.wgsl and vfx_distort.wgsl), reading
/// a single-sampled or a multisampled scene's depth.
pub(crate) const MODULE: &str = "vfx distortion";
pub(crate) const MODULE_MSAA: &str = "vfx distortion msaa";
/// What the pushes are summed in: pixels across and down.
pub(crate) const PUSHES: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The distortions' groups: the scene's depth they test against (their group 2; single-sampled,
/// multisampled), and what laying the pushes over the scene reads (its group 2).
pub(crate) struct DistortionLayouts {
    pub(crate) depth: [wgpu::BindGroupLayout; 2],
    pub(crate) apply: wgpu::BindGroupLayout,
}

pub(crate) fn layouts(device: &wgpu::Device) -> DistortionLayouts {
    let depth = |multisampled| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distortion depth"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled,
                },
                count: None,
            }],
        })
    };
    let float = wgpu::TextureSampleType::Float { filterable: true };
    DistortionLayouts {
        depth: [depth(false), depth(true)],
        apply: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distortion"),
            entries: &[
                crate::pipelines::texture_entry(1, wgpu::TextureSampleType::Float { filterable: false }),
                crate::pipelines::texture_entry(2, float),
                crate::pipelines::sampler_entry(3, wgpu::SamplerBindingType::Filtering),
            ],
        }),
    }
}

/// The scene's copy and the pushes, sized to the scene, with their groups.
pub(crate) struct DistortionTarget {
    pub(crate) copy: Tex,
    pub(crate) pushes: Tex,
    pub(crate) depth_group: wgpu::BindGroup,
    pub(crate) apply_group: wgpu::BindGroup,
}

impl DistortionTarget {
    /// For a scene of `size` in `format`, its depth `depth` (multisampled or not).
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &DistortionLayouts,
        sampler: &wgpu::Sampler,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        (depth, multisampled): (&wgpu::TextureView, bool),
    ) -> DistortionTarget {
        let copy = Tex::with_usage(device, "distortion copy", size, format, wgpu::TextureUsages::COPY_DST);
        let pushes = Tex::with_usage(device, "distortion pushes", size, PUSHES, wgpu::TextureUsages::empty());
        let view = |binding, view| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
        let depth_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distortion depth"),
            layout: &layouts.depth[usize::from(multisampled)],
            entries: &[view(0, depth)],
        });
        let apply_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distortion"),
            layout: &layouts.apply,
            entries: &[
                view(1, &pushes.view),
                view(2, &copy.view),
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        DistortionTarget { copy, pushes, depth_group, apply_group }
    }
}
