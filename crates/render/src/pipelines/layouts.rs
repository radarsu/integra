//! The bind group layouts: the entries they are made of, the scene's group 0 as each variant binds
//! it (`view_b_layout`), and every layout the pipelines bind (`create_layouts`).

use super::*;

pub(crate) fn uniform_entry(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

pub(crate) fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

pub(crate) fn sampler_entry(binding: u32, kind: wgpu::SamplerBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(kind),
        count: None,
    }
}

pub(crate) fn view_entry(buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding: 0,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: NonZeroU64::new(size_of::<ViewUniform>() as u64),
        }),
    }
}

/// The scene's group 0 (view and lighting) for a variant: what every scene module binds, less
/// what the variant leaves out (the sun's shadow maps, ambient occlusion, the shelter map), so a
/// feature off for the session is neither bound nor sampled.
pub(crate) fn view_b_layout(device: &wgpu::Device, tier: Tier, variant: Variant) -> wgpu::BindGroupLayout {
    let entries = view_b_entries(tier, variant);
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("view and lighting"), entries: &entries })
}

/// [`view_b_layout`]'s entries.
pub(crate) fn view_b_entries(tier: Tier, variant: Variant) -> Vec<wgpu::BindGroupLayoutEntry> {
    let float = wgpu::TextureSampleType::Float { filterable: true };
    [
        Some(uniform_entry(0, true)),
        Some(uniform_entry(1, false)),
        // The sun's shadow maps and the depth views' comparison sampler (the shadow maps', the
        // shelter's and, at `High`, the hero shadows'): read in the vertex stage too, where soft
        // things gather the light they are lit by (particles.wgsl, effects.wgsl).
        variant.shadows.then(|| wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ..texture_entry(2, wgpu::TextureSampleType::Depth)
        }),
        Some(wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ..sampler_entry(3, wgpu::SamplerBindingType::Comparison)
        }),
        // With the light on screen, an array: the occlusion, then what it bounces and the picture.
        variant.ao.then(|| wgpu::BindGroupLayoutEntry {
            ty: wgpu::BindingType::Texture {
                sample_type: float,
                view_dimension: match variant.screen {
                    true => wgpu::TextureViewDimension::D2Array,
                    false => wgpu::TextureViewDimension::D2,
                },
                multisampled: false,
            },
            ..texture_entry(4, float)
        }),
        // Where the grass is burnt (`Burns`): blades are placed by it, in the vertex stage alone,
        // so it takes none of the fragment stage's textures (`scan_entries`).
        Some(wgpu::BindGroupLayoutEntry { visibility: wgpu::ShaderStages::VERTEX, ..texture_entry(5, float) }),
        // What is overhead (`weather`): the shelter map, read in the vertex stage too, where a drop
        // landing finds the ground (weather.wgsl).
        variant.shelter.then(|| wgpu::BindGroupLayoutEntry {
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ..texture_entry(6, wgpu::TextureSampleType::Depth)
        }),
        // The weathering table (dress.wgsl), the decals round the camera (decals.wgsl, `High`).
        Some(wgpu::BindGroupLayoutEntry { visibility: wgpu::ShaderStages::FRAGMENT, ..uniform_entry(7, false) }),
        (tier >= Tier::High)
            .then(|| wgpu::BindGroupLayoutEntry { visibility: wgpu::ShaderStages::FRAGMENT, ..uniform_entry(8, false) }),
    ]
    .into_iter()
    .flatten()
    // The noise lattice and the leaf cards' shapes (baked.rs).
    .chain(crate::baked::layout_entries())
    // The atmosphere's tables (`air`), on `High`.
    .chain(air::layout_entries().into_iter().filter(|_| tier >= Tier::High))
    // The probe volume (indirect.wgsl), at `High`.
    .chain((tier >= Tier::High).then(indirect::layout_entries).into_iter().flatten())
    // The light list and hero shadows (lights_high.wgsl), at `High`.
    .chain(
        (tier >= Tier::High)
            .then(|| lights::layout_entries(wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT))
            .into_iter()
            .flatten(),
    )
    .collect()
}

/// Whether two variants bind the scene's group 0 alike ([`view_b_layout`]).
pub(crate) fn same_bindings(a: Variant, b: Variant) -> bool {
    (a.shadows, a.ao, a.screen, a.shelter) == (b.shadows, b.ao, b.screen, b.shelter)
}

/// A scan's group (`scenery.rs`), the textured pipelines' group 1: its maps, their sampler and
/// its position/UV decode, in the bindings after the impostor's (the static mesh module declares
/// both groups); with `overlay` the layered pipelines', an overlay's maps after them
/// (`fs_layered`, sampled with the scan's sampler).
///
/// The layered group is a layout of its own, so the single-layer scans bind and count three
/// textures, not six: at `High` with every feature on, the scene's group shows the fragment stage
/// ten sampled textures (`view_b_entries`: 2, 4, 6, the air's 10..=13, the probes' 16, the baked
/// maps' 17, the hero shadows' 22), so a textured pipeline's sees 13 and a layered one's exactly 16, WebGPU's default
/// `maxSampledTexturesPerShaderStage` (the floor `Tier::of` takes for `High`). Acceptable for the
/// opt-in layered path alone: a texture more in the scene's group would need one of the
/// overlay's bound elsewhere (scenery.rs `the_layered_pipelines_fit_the_sampled_texture_limit`
/// holds the count). `Fallback` (WebGL2's 16 units) binds fewer.
pub(crate) fn scan_entries(overlay: bool) -> Vec<wgpu::BindGroupLayoutEntry> {
    let float = wgpu::TextureSampleType::Float { filterable: true };
    let maps = |bindings: [u32; 3]| bindings.map(|binding| texture_entry(binding, float));
    maps([3, 4, 5])
        .into_iter()
        .chain([
            sampler_entry(6, wgpu::SamplerBindingType::Filtering),
            wgpu::BindGroupLayoutEntry { visibility: wgpu::ShaderStages::VERTEX, ..uniform_entry(7, false) },
        ])
        .chain(overlay.then(|| maps([8, 9, 10])).into_iter().flatten())
        .collect()
}

pub(crate) fn create_layouts(device: &wgpu::Device, tier: Tier) -> Layouts {
    let float = wgpu::TextureSampleType::Float { filterable: true };
    let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
    };
    Layouts {
        // Depth-only passes (shadows, prepass) see the scene too: plants sway in them. And the
        // leaf cards' baked shapes (leaf_cards.rs), the outline foliage casts and fills in with.
        view_a: layout(
            "view",
            &[
                uniform_entry(0, true),
                uniform_entry(1, false),
                crate::baked::layout_entries()[0],
                crate::baked::layout_entries()[1],
            ],
        ),
        draw: layout("model draw", &[uniform_entry(0, true)]),
        draw_skinned: (tier >= Tier::High).then(|| {
            layout(
                "model draw, skinned",
                &[
                    uniform_entry(0, true),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            )
        }),
        model_textures: layout(
            "model textures",
            &[
                texture_entry(0, float),
                sampler_entry(1, wgpu::SamplerBindingType::Filtering),
                texture_entry(2, float),
                texture_entry(3, float),
                texture_entry(4, float),
                sampler_entry(5, wgpu::SamplerBindingType::Filtering),
            ],
        ),
        post: layout(
            "post",
            &[
                texture_entry(0, float),
                texture_entry(1, float),
                sampler_entry(2, wgpu::SamplerBindingType::Filtering),
                uniform_entry(3, false),
            ],
        ),
        lens: (tier >= Tier::High).then(|| post::lens_layout(device)),
        blades: blades::layout(device),
        water: (tier >= Tier::High).then(|| water::mesh_layout(device)),
        impostor: layout(
            "impostor",
            &[texture_entry(0, float), texture_entry(1, float), sampler_entry(2, wgpu::SamplerBindingType::Filtering)],
        ),
        land: (tier >= Tier::High).then(|| crate::ground_cache::layout(device)),
        textured: layout("surface maps", &scan_entries(false)),
        layered: layout("layered surface maps", &scan_entries(true)),
        clouds: (tier >= Tier::High).then(|| [clouds::layout(device), clouds::march_layout(device)]),
        vfx: crate::vfx::layout(device),
        trails: crate::trails::layout(device),
        distortion: (tier >= Tier::High).then(|| std::sync::Arc::new(crate::distortion::layouts(device))),
        soft_half: std::sync::Arc::new(crate::soft_half::layouts(device)),
        volumes: (tier >= Tier::High).then(|| std::sync::Arc::new(crate::volume::layouts(device))),
        tags: (tier >= Tier::High).then(|| std::sync::Arc::new(crate::tags::layouts(device))),
        vfx_compute: (tier >= Tier::High).then(|| {
            let [sim, counters, looks] = crate::vfx_sim::layouts(device);
            VfxComputeLayouts { emit: crate::vfx_emit::layout(device), sim, counters, looks }
        }),
    }
}
