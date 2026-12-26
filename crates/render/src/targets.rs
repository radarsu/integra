//! The render targets the passes draw into, sized to the output and built only for the features
//! that are on.

use super::*;

/// What the tests read back besides what is shown (`regression/occlusion.rs`).
const READ_BY_TESTS: wgpu::TextureUsages =
    if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() };

/// Everything sized to the output. A feature switched off has none of its targets here.
pub(crate) struct Targets {
    pub(crate) msaa: Option<wgpu::TextureView>,
    pub(crate) depth: wgpu::TextureView,
    pub(crate) hdr: Tex,
    /// The half-resolution prepass's normals and view depth, and its depth buffer, while
    /// something reads them (ambient occlusion, contact shadows, occlusion culling, depth of
    /// field).
    pub(crate) prepass: Option<(Tex, wgpu::TextureView)>,
    /// Ambient occlusion (and contact shadows): each pixel's own slice of it and the blur over them, with their groups.
    pub(crate) ao: Option<AoTargets>,
    /// The light on screen, while [`Settings::bounce`] or [`Settings::surface_reflections`] is on
    /// (screen_light.rs): the array the occlusion is then a layer of.
    pub(crate) screen: Option<crate::screen_light::ScreenTargets>,
    pub(crate) bloom_down: Vec<Tex>,
    pub(crate) bloom_up: Vec<Tex>,
    /// Still images: this frame's display colour, and the running sum (ping-pong).
    pub(crate) accumulation: Option<(Tex, [Tex; 2])>,
    pub(crate) view_b: wgpu::BindGroup,
    /// What `view_b` binds for ambient occlusion (its target, or a stand-in nothing samples), for
    /// an impostor bake's own `view_b` (`scene_group`).
    pub(crate) ao_view: wgpu::TextureView,
    /// The atmosphere's volume and the bind groups its passes read the frame with (`High`).
    pub(crate) air: Option<air::FrameAir>,
    /// Bloom's second level with the sun shafts over it, while they are drawn
    /// (`Settings::sun_shafts`).
    pub(crate) shafts: Option<ShaftTargets>,
    pub(crate) bloom_down_groups: Vec<wgpu::BindGroup>,
    pub(crate) bloom_up_groups: Vec<wgpu::BindGroup>,
    pub(crate) composite_group: wgpu::BindGroup,
    /// Read (frame, sum[i]) to write sum[1 - i]; copy sum[i] out.
    pub(crate) accumulate_groups: Vec<wgpu::BindGroup>,
    pub(crate) copy_groups: Vec<wgpu::BindGroup>,
    /// Image renderers: depth of field's result, and the composite reading it.
    pub(crate) dof: Option<(Tex, wgpu::BindGroup, wgpu::BindGroup)>,
    /// Under a render scale with sharpening: the composite at the scene's size and its upscale
    /// to the output's.
    pub(crate) scaled: Option<Scaled>,
    /// The water's copy of the scene, depth pyramid and reflections, while reflections are on.
    pub(crate) water: Option<water::FrameWater>,
    /// The sky's clouds at half resolution and what they carry over between frames, while
    /// [`Settings::cloud_reuse`] is on (clouds.rs). Made anew with the rest: no history survives
    /// a resize or a change of settings.
    pub(crate) clouds: Option<clouds::CloudTargets>,
    /// The history, the models' motion and the opaque scene's copy, while [`Settings::temporal`] is
    /// on (temporal.rs): made anew with the rest, so no history survives a resize or a change of
    /// settings.
    pub(crate) temporal: Option<crate::temporal::TemporalTargets>,
    /// The resolved picture blurred along its motion, while [`Settings::motion_blur`] is on
    /// (motion_blur.rs), with what bloom's first level and the composite read of it.
    pub(crate) blur: Option<(crate::motion_blur::BlurTargets, [wgpu::BindGroup; 2])>,
    /// The scene's copy the distortions read, while [`Settings::distortion`] is on (distortion.rs).
    pub(crate) distortion: Option<crate::distortion::DistortionTarget>,
    /// The soft sprites drawn at half resolution and their depth, while
    /// [`Settings::vfx_resolution`] is half (soft_half.rs).
    pub(crate) half: Option<crate::soft_half::SoftHalfTargets>,
    /// The depth the VFX's volumes stop at, as they read it (their group 3), while
    /// [`Settings::vfx_volumes`] is on: the scene's, or the half-resolution target's while the
    /// heavy soft sprites are drawn there (volume.rs).
    pub(crate) volume_depth: Option<wgpu::BindGroup>,
    /// The tags image and its read of the scene's depth, while [`Settings::tags`] is on (tags.rs).
    pub(crate) tags: Option<crate::tags::TagTarget>,
    /// The picture's world and UI layers, the output's size, while [`Settings::layers`] is on in
    /// an image renderer (layers.rs).
    pub(crate) layers: Option<crate::layers::Layers>,
    /// Every texture above, for [`Renderer::footprint`].
    pub(crate) textures: Vec<wgpu::Texture>,
}

pub(crate) struct AoTargets {
    pub(crate) raw: Tex,
    /// The blurred result: a target of its own, or a layer of the light on screen's.
    pub(crate) ao: wgpu::TextureView,
    own: Option<wgpu::Texture>,
    pub(crate) ssao_group: wgpu::BindGroup,
    pub(crate) blur_group: wgpu::BindGroup,
}

/// The sun shafts' (post.wgsl).
pub(crate) struct ShaftTargets {
    /// The first pass's, then bloom's second level with the shafts over it.
    pub(crate) dragged: Tex,
    pub(crate) over: Tex,
    /// What each of the two passes reads, and what bloom's way up reads at that level instead.
    pub(crate) groups: [wgpu::BindGroup; 2],
    pub(crate) up_group: wgpu::BindGroup,
}

/// The pictures a render scale and the sharpen go through, display-encoded.
pub(crate) struct Scaled {
    /// Under a render scale the composite, at the scene's size, and its group for the upscale (none
    /// where the temporal resolve upscales, or the sizes are the same).
    pub(crate) low: Option<(Tex, wgpu::BindGroup)>,
    /// The upscale, or the composite of a picture resolved temporally, at the output's size, and
    /// its group for the sharpen.
    pub(crate) full: Tex,
    pub(crate) full_group: wgpu::BindGroup,
}

pub(crate) struct TargetInputs<'a> {
    /// The output's size (the scene's is `create_targets`' own size: they differ under a render
    /// scale).
    pub(crate) output: (u32, u32),
    pub(crate) view_buffer: &'a wgpu::Buffer,
    pub(crate) scene_buffer: &'a wgpu::Buffer,
    pub(crate) post_buffer: &'a wgpu::Buffer,
    pub(crate) shadow: &'a wgpu::TextureView,
    pub(crate) shadow_sampler: &'a wgpu::Sampler,
    pub(crate) linear_sampler: &'a wgpu::Sampler,
    pub(crate) baked: &'a crate::baked::Baked,
    pub(crate) burns: &'a wgpu::TextureView,
    pub(crate) shelter: &'a wgpu::TextureView,
    pub(crate) air: Option<&'a air::AirTables>,
    pub(crate) weathering: &'a wgpu::Buffer,
    /// The decals drawn, at `High`.
    pub(crate) decals: Option<&'a wgpu::Buffer>,
    /// The probe volume, at `High`.
    pub(crate) indirect: Option<&'a indirect::Gpu>,
    /// The light list and hero shadows, at `High`.
    pub(crate) lights: Option<&'a lights::Gpu>,
    /// The water's passes, at `High` with float targets.
    pub(crate) water: Option<&'a water::WaterPasses>,
    /// Temporal anti-aliasing's layouts, while [`Settings::temporal`] is on.
    pub(crate) temporal: Option<&'a crate::temporal::TemporalGpu>,
    /// The light on screen's passes, while it is drawn (screen_light.rs).
    pub(crate) screen: Option<&'a crate::screen_light::ScreenLight>,
    /// Motion blur's, while [`Settings::motion_blur`] is on.
    pub(crate) blur: Option<&'a crate::motion_blur::MotionBlur>,
    /// What the scene is drawn into ([`scene_format`]).
    pub(crate) scene_format: wgpu::TextureFormat,
    /// The scene's group 0 as the installed pipelines bind it, and their variant, which says
    /// what it holds (`view_b_layout`).
    pub(crate) view_b: (&'a wgpu::BindGroupLayout, Variant),
}

pub(crate) fn create_targets(
    device: &wgpu::Device,
    layouts: &Layouts,
    caps: Capabilities,
    settings: &Settings,
    (width, height): (u32, u32),
    image: bool,
    inputs: TargetInputs,
) -> Targets {
    let output = inputs.output;
    let samples = if settings.msaa && caps.msaa4 { 4 } else { 1 };
    let post_format = if caps.float { FLOAT_FORMAT } else { caps.hdr };
    // Everything the scene goes through is at its own size; only an upscale is at the output's.
    let full = (width, height);
    let half = (width.div_ceil(2).max(1), height.div_ceil(2).max(1));
    let msaa_texture = (samples > 1).then(|| Tex::new(device, "msaa colour", full, inputs.scene_format, samples));
    let msaa = msaa_texture.as_ref().map(|t| t.view.clone());
    let msaa_texture = msaa_texture.map(|t| t.texture);
    // The water reads the scene's depth and copies its light (`water`).
    let water_on = inputs.water.is_some() && settings.reflections != Reflections::Off && layouts.water.is_some();
    // So do the distortions (distortion.rs) and the soft sprites drawn at half resolution
    // (soft_half.rs).
    let distortion_on = settings.distortion && layouts.distortion.is_some();
    let half_on = VfxResolution::wanted(settings);
    // And the volumes, which stop at it (volume.rs), and the tags pass (tags.rs).
    let volumes = layouts.volumes.as_ref().filter(|_| settings.vfx_volumes != VolumeDetail::Off);
    let tag_layouts = layouts.tags.as_ref().filter(|_| settings.tags);
    // And the temporal resolve (temporal.rs), which reads its light at the scene's size and takes a
    // copy of it before the light that writes no depth, once the pipelines drawn with are
    // single-sampled (until a change of settings builds them, the multisampling it has is drawn).
    let temporal_on = settings.temporal && samples == 1 && inputs.temporal.is_some();
    let read = if water_on || distortion_on || half_on || volumes.is_some() || tag_layouts.is_some() || temporal_on {
        wgpu::TextureUsages::TEXTURE_BINDING
    } else {
        wgpu::TextureUsages::empty()
    };
    let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth"),
        size: wgpu::Extent3d { width: full.0.max(1), height: full.1.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | read,
        view_formats: &[],
    });
    let depth = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let tags = tag_layouts.map(|layouts| crate::tags::TagTarget::new(device, layouts, full, (&depth, samples > 1)));
    let layers = (image && settings.layers).then(|| crate::layers::Layers::new(device, output));
    // The distortions copy the scene's light too.
    let distortion = layouts.distortion.as_ref().filter(|_| distortion_on).map(|layouts| {
        crate::distortion::DistortionTarget::new(
            device,
            layouts,
            inputs.linear_sampler,
            full,
            inputs.scene_format,
            (&depth, samples > 1),
        )
    });
    let soft_half = half_on.then(|| {
        crate::soft_half::SoftHalfTargets::new(
            device,
            &layouts.soft_half,
            full,
            inputs.scene_format,
            (&depth, samples > 1),
            inputs.view_buffer,
        )
    });
    // They are marched at half resolution, stopping at that target's depth.
    let volume_depth = volumes
        .zip(soft_half.as_ref())
        .map(|(layouts, half)| crate::volume::depth_group(device, layouts, &half.depth.view));
    let hdr = Tex::with_usage(
        device,
        "hdr",
        full,
        inputs.scene_format,
        if water_on || distortion.is_some() || temporal_on {
            wgpu::TextureUsages::COPY_SRC
        } else {
            wgpu::TextureUsages::empty()
        },
    );
    let water = match (inputs.water, &layouts.water) {
        (Some(passes), Some(layout)) if water_on => Some(passes.frame(
            device,
            layout,
            view_entry(inputs.view_buffer),
            &depth,
            samples > 1,
            full,
            caps.hdr,
            settings.reflections,
        )),
        _ => None,
    };
    let key = TargetKey::of(settings);
    let prepass = (key.prepass || (image && !settings.flat)).then(|| {
        (Tex::new(device, "prepass", half, post_format, 1), Tex::new(device, "prepass depth", half, DEPTH_FORMAT, 1))
    });
    // What the scene's bindings name for a feature that is off: nothing samples it.
    let stand_in = Tex::new(device, "stand-in", (1, 1), wgpu::TextureFormat::Rgba8Unorm, 1);
    let temporal = inputs.temporal.filter(|_| temporal_on).map(|gpu| {
        let scene = crate::temporal::SceneReads { colour: &hdr.view, depth: &depth, sampler: inputs.linear_sampler };
        crate::temporal::TemporalTargets::new(device, gpu, scene, inputs.scene_format, full, output)
    });
    // The light on screen: the occlusion is a layer of it, and what bounces is gathered with it.
    let bounce = settings.bounce != ScreenDetail::Off;
    let screen = inputs.screen.zip(prepass.as_ref()).filter(|_| settings.screen_light()).map(|(gpu, (normals, _))| {
        // (A still is not resolved temporally: it reads the scene itself.)
        let histories = temporal.iter().flat_map(|t| t.history.iter());
        let pictures: Vec<_> = histories.map(|h| &h.view).chain([&hdr.view]).collect();
        crate::screen_light::ScreenTargets::new(gpu, half, &normals.view, &pictures, bounce)
    });
    let ao_texs = (key.ao && !screen.as_ref().is_some_and(|s| s.gathers())).then(|| {
        let raw = Tex::with_usage(device, "ao raw", half, post_format, READ_BY_TESTS);
        match &screen {
            Some(screen) => (raw, screen.occlusion.clone(), None),
            None => {
                let ao = Tex::with_usage(device, "ao", half, post_format, READ_BY_TESTS);
                (raw, ao.view, Some(ao.texture))
            }
        }
    });

    let mut bloom_down = Vec::new();
    // Under temporal anti-aliasing bloom spreads the resolved picture, at the output's size.
    let mut size = if temporal_on { (output.0.div_ceil(2).max(1), output.1.div_ceil(2).max(1)) } else { half };
    for _ in 0..if key.bloom { BLOOM_LEVELS } else { 0 } {
        bloom_down.push(Tex::new(device, "bloom down", size, post_format, 1));
        if size.0 < 8 || size.1 < 8 {
            break;
        }
        size = (size.0.div_ceil(2), size.1.div_ceil(2));
    }
    let bloom_up: Vec<Tex> = bloom_down[..bloom_down.len().saturating_sub(1)]
        .iter()
        .map(|t| Tex::new(device, "bloom up", (t.texture.width(), t.texture.height()), post_format, 1))
        .collect();
    // (Not on the Flat path, which has no float target: its stills are one sample.)
    let accumulation = (image && caps.float && !settings.flat).then(|| {
        (
            Tex::new(device, "image frame", full, FLOAT_FORMAT, 1),
            [
                Tex::new(device, "image sum", full, FLOAT_FORMAT, 1),
                Tex::new(device, "image sum", full, FLOAT_FORMAT, 1),
            ],
        )
    });

    let post_group = |a: &wgpu::TextureView, b: &wgpu::TextureView| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: &layouts.post,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(inputs.linear_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: inputs.post_buffer.as_entire_binding() },
            ],
        })
    };
    let air = inputs.air.map(|tables| {
        let grid = if settings.shadows { settings.volumetrics.grid(width, height) } else { None };
        let lights = inputs.lights.expect("the air is drawn at High, which has a light list");
        tables.frame(
            device,
            view_entry(inputs.view_buffer),
            inputs.scene_buffer,
            (inputs.shadow, inputs.shadow_sampler),
            lights,
            grid,
        )
    });
    // As the installed pipelines bind it: the whole array with the light on screen, else the
    // occlusion alone.
    let ao_view = match (inputs.view_b.1.screen, &screen, &ao_texs) {
        (true, Some(screen), _) => screen.view.clone(),
        (true, None, _) => stand_in.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        }),
        (false, Some(screen), _) => screen.occlusion.clone(),
        (false, None, Some((_, ao, _))) => ao.clone(),
        (false, None, None) => stand_in.view.clone(),
    };
    let view_b = scene_group(device, &inputs, &ao_view, air.as_ref(), inputs.view_buffer, "view and lighting");
    let bloom_down_groups = (0..bloom_down.len())
        .map(|i| {
            let source = if i == 0 { &hdr.view } else { &bloom_down[i - 1].view };
            post_group(source, source)
        })
        .collect();
    let bloom_up_groups = (0..bloom_up.len())
        .map(|i| {
            let coarser = if i + 1 == bloom_up.len() { &bloom_down[i + 1].view } else { &bloom_up[i + 1].view };
            post_group(coarser, &bloom_down[i].view)
        })
        .collect();
    let shafts = (settings.sun_shafts() && bloom_up.len() > 2).then(|| {
        let level = &bloom_down[1];
        let size = (level.texture.width(), level.texture.height());
        let [dragged, over] =
            ["sun shafts", "bloom with shafts"].map(|label| Tex::new(device, label, size, post_format, 1));
        ShaftTargets {
            groups: [post_group(&level.view, &level.view), post_group(&dragged.view, &level.view)],
            up_group: post_group(&bloom_up[2].view, &over.view),
            dragged,
            over,
        }
    });
    let bloom_result = bloom_up.first().or(bloom_down.first()).unwrap_or(&stand_in);
    let composite_group = post_group(&hdr.view, &bloom_result.view);
    let (accumulate_groups, copy_groups) = match &accumulation {
        Some((frame, sums)) => (
            vec![post_group(&frame.view, &sums[0].view), post_group(&frame.view, &sums[1].view)],
            vec![post_group(&sums[0].view, &sums[0].view), post_group(&sums[1].view, &sums[1].view)],
        ),
        None => (Vec::new(), Vec::new()),
    };
    // Depth of field reads the prepass's depths (an image renderer's, but on the Flat path).
    let dof = prepass.as_ref().filter(|_| image).map(|(pre_color, _)| {
        let dof = Tex::new(device, "depth of field", full, caps.hdr, 1);
        let group = post_group(&hdr.view, &pre_color.view);
        let composite = post_group(&dof.view, &bloom_result.view);
        (dof, group, composite)
    });
    let sharpened = settings.sharpen > 0.0;
    let upscaled = output != full && ((sharpened && !temporal_on) || (image && !settings.flat));
    let scaled = (upscaled || (sharpened && temporal_on)).then(|| {
        let up = Tex::new(device, "upscaled", output, SCALED_FORMAT, 1);
        Scaled {
            low: upscaled.then(|| {
                let low = Tex::new(device, "scaled composite", full, SCALED_FORMAT, 1);
                let group = post_group(&low.view, &low.view);
                (low, group)
            }),
            full_group: post_group(&up.view, &up.view),
            full: up,
        }
    });
    let ao = match (ao_texs, &prepass) {
        (Some((raw, ao, own)), Some((pre_color, _))) => Some(AoTargets {
            ssao_group: post_group(&pre_color.view, &pre_color.view),
            blur_group: post_group(&raw.view, &pre_color.view),
            raw,
            ao,
            own,
        }),
        _ => None,
    };
    let clouds = layouts
        .clouds
        .as_ref()
        .filter(|_| settings.cloud_reuse)
        .map(|[layout, march]| clouds::CloudTargets::new(device, [layout, march], inputs.linear_sampler, full));
    let temporal = temporal.map(|mut targets| {
        // What reads the resolved picture, for each history it is written into.
        targets.bloom_first = targets.history.iter().map(|h| post_group(&h.view, &h.view)).collect();
        targets.composite = targets.history.iter().map(|h| post_group(&h.view, &bloom_result.view)).collect();
        targets
    });
    let blur = inputs.blur.zip(temporal.as_ref()).filter(|_| settings.motion_blur > 0.0).map(|(gpu, temporal)| {
        let blur = crate::motion_blur::BlurTargets::new(gpu, temporal, output);
        let picture = &blur.blurred.view;
        let groups = [post_group(picture, picture), post_group(picture, &bloom_result.view)];
        (blur, groups)
    });
    let mut textures = vec![depth_texture, hdr.texture.clone(), stand_in.texture.clone()];
    textures.extend(msaa_texture);
    textures.extend(prepass.iter().flat_map(|(c, d)| [c.texture.clone(), d.texture.clone()]));
    textures.extend(ao.iter().flat_map(|a| std::iter::once(a.raw.texture.clone()).chain(a.own.clone())));
    textures.extend(screen.iter().flat_map(crate::screen_light::ScreenTargets::textures).cloned());
    textures.extend(blur.iter().flat_map(|(b, _)| b.textures()).cloned());
    textures.extend(bloom_down.iter().chain(&bloom_up).map(|t| t.texture.clone()));
    textures.extend(shafts.iter().flat_map(|s| [&s.dragged, &s.over]).map(|t| t.texture.clone()));
    textures.extend(accumulation.iter().flat_map(|(f, s)| [&f.texture, &s[0].texture, &s[1].texture]).cloned());
    textures.extend(dof.iter().map(|(t, _, _)| t.texture.clone()));
    textures.extend(
        scaled.iter().flat_map(|s| s.low.iter().map(|(low, _)| low).chain([&s.full])).map(|t| t.texture.clone()),
    );
    textures.extend(clouds.iter().flat_map(clouds::CloudTargets::textures).cloned());
    textures.extend(temporal.iter().flat_map(crate::temporal::TemporalTargets::textures).cloned());
    textures.extend(distortion.iter().flat_map(|d| [d.copy.texture.clone(), d.pushes.texture.clone()]));
    textures.extend(soft_half.iter().flat_map(|h| [h.colour.texture.clone(), h.depth.texture.clone()]));
    textures.extend(tags.iter().map(|t| t.image.texture.clone()));
    textures.extend(layers.iter().flat_map(crate::layers::Layers::textures));
    Targets {
        temporal,
        screen,
        blur,
        tags,
        layers,
        clouds,
        distortion,
        half: soft_half,
        volume_depth,
        water,
        dof,
        scaled,
        msaa,
        depth,
        hdr,
        prepass: prepass.map(|(color, depth)| (color, depth.view)),
        ao,
        bloom_down,
        bloom_up,
        accumulation,
        view_b,
        ao_view,
        air,
        bloom_down_groups,
        shafts,
        bloom_up_groups,
        composite_group,
        accumulate_groups,
        copy_groups,
        textures,
    }
}

impl Targets {
    /// Free every texture of its own now (gpu.rs, *What is let go is destroyed*).
    pub(crate) fn destroy(&self) {
        for texture in &self.textures {
            texture.destroy();
        }
        if let Some(water) = &self.water {
            water.destroy();
        }
        if let Some(air) = &self.air {
            air.destroy();
        }
    }
}

/// The scene's group 0 (view and lighting) as the installed pipelines bind it
/// (`TargetInputs::view_b`), its views from `views`: the frame's ([`Targets::view_b`]) or an
/// impostor bake's. `ao` is what binding 4 names (`Targets::ao_view`).
pub(crate) fn scene_group(
    device: &wgpu::Device,
    inputs: &TargetInputs,
    ao: &wgpu::TextureView,
    air: Option<&air::FrameAir>,
    views: &wgpu::Buffer,
    label: &str,
) -> wgpu::BindGroup {
    // What the variant binds (`view_b_layout`): ambient occlusion's target names a stand-in
    // until the targets for it are made (settings lead the pipelines while they build).
    let (layout, bound) = inputs.view_b;
    let mut entries: Vec<wgpu::BindGroupEntry> = [
        Some(view_entry(views)),
        Some(wgpu::BindGroupEntry { binding: 1, resource: inputs.scene_buffer.as_entire_binding() }),
        bound
            .shadows
            .then_some(wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(inputs.shadow) }),
        Some(wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(inputs.shadow_sampler) }),
        bound.ao.then_some(wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(ao) }),
        Some(wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(inputs.burns) }),
        bound
            .shelter
            .then_some(wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(inputs.shelter) }),
        Some(wgpu::BindGroupEntry { binding: 7, resource: inputs.weathering.as_entire_binding() }),
        inputs.decals.map(|decals| wgpu::BindGroupEntry { binding: 8, resource: decals.as_entire_binding() }),
    ]
    .into_iter()
    .flatten()
    .collect();
    entries.extend(inputs.baked.entries());
    if let (Some(tables), Some(frame)) = (inputs.air, air) {
        entries.extend(tables.entries(frame));
    }
    if let Some(probes) = inputs.indirect {
        entries.extend(probes.entries());
    }
    if let Some(lights) = inputs.lights {
        entries.extend(lights.entries());
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries: &entries })
}

pub(crate) fn create_burns(device: &wgpu::Device) -> Tex {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("burns"),
        size: wgpu::Extent3d { width: BURNS_SIZE, height: BURNS_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Tex { texture, view }
}

/// What the targets sized to the output are made for: a change of any of it makes them anew.
#[derive(PartialEq)]
pub(crate) struct TargetKey {
    pub(crate) flat: bool,
    pub(crate) msaa: bool,
    pub(crate) volumetrics: Volumetrics,
    pub(crate) reflections: Reflections,
    pub(crate) render_scale: u32,
    pub(crate) scaled: bool,
    pub(crate) prepass: bool,
    pub(crate) ao: bool,
    pub(crate) screen: bool,
    pub(crate) bounce: bool,
    pub(crate) motion_blur: bool,
    pub(crate) bloom: bool,
    pub(crate) shadows: bool,
    pub(crate) cloud_reuse: bool,
    pub(crate) temporal: bool,
    pub(crate) distortion: bool,
    pub(crate) vfx_resolution: VfxResolution,
    pub(crate) volumes: bool,
    pub(crate) tags: bool,
    pub(crate) layers: bool,
}

impl TargetKey {
    pub(crate) fn of(settings: &Settings) -> TargetKey {
        TargetKey {
            flat: settings.flat,
            msaa: settings.msaa,
            volumetrics: settings.volumetrics,
            reflections: settings.reflections,
            render_scale: settings.render_scale.to_bits(),
            scaled: settings.sharpen > 0.0,
            prepass: settings.screen_occlusion() || settings.occlusion_culling,
            ao: settings.screen_occlusion(),
            screen: settings.screen_light(),
            bounce: settings.bounce != ScreenDetail::Off,
            motion_blur: settings.motion_blur > 0.0,
            bloom: settings.bloom,
            shadows: settings.shadows,
            cloud_reuse: settings.cloud_reuse,
            temporal: settings.temporal,
            distortion: settings.distortion,
            vfx_resolution: settings.vfx_resolution,
            volumes: settings.vfx_volumes != VolumeDetail::Off,
            tags: settings.tags,
            layers: settings.layers,
        }
    }
}

/// A side of one cascade's tile in the sun's shadow atlas: a single texel while shadows are off
/// (the scene's bindings still name an atlas; nothing samples it).
pub(crate) fn shadow_atlas_tile(settings: &Settings) -> u32 {
    if settings.shadows { settings.shadow_resolution } else { 1 }
}

/// A side of the shelter map, texels: a single texel while the settings draw no weather, or
/// until a frame's weather first `needed` it (rain or snow falling or lying: `Weather::sheltered`).
pub(crate) fn shelter_size(settings: &Settings, lean: bool, max_dimension: u32, needed: bool) -> u32 {
    if settings.weather > 0.0 && needed { if lean { 512 } else { 1024 }.min(max_dimension) } else { 1 }
}

/// What the scene is drawn into: its HDR storage (`hdr`), or on the Flat path the display, in
/// the output's own format where that is sRGB (so the scene can go straight to it) and an sRGB
/// 8-bit picture otherwise.
pub(crate) fn scene_format(flat: bool, output: wgpu::TextureFormat, hdr: wgpu::TextureFormat) -> wgpu::TextureFormat {
    match flat {
        false => hdr,
        true if output.is_srgb() => output,
        true => wgpu::TextureFormat::Rgba8UnormSrgb,
    }
}

pub(crate) fn create_shadow_atlas(device: &wgpu::Device, tile: u32) -> Tex {
    Tex::new(device, "shadow atlas", (tile * 2, tile * 2), SHADOW_FORMAT, 1)
}

impl Targets {
    pub(crate) fn walk(&self, walk: &mut crate::memory::Walk) {
        for texture in &self.textures {
            walk.texture(GpuUse::Targets, texture);
        }
        walk.view(GpuUse::Targets, &self.ao_view);
        if let Some(water) = &self.water {
            water.walk(walk);
        }
        if let Some(air) = &self.air {
            air.walk(walk);
        }
        if let Some(clouds) = &self.clouds {
            clouds.walk(walk);
        }
        if let Some(temporal) = &self.temporal {
            temporal.walk(walk);
        }
        if let Some(screen) = &self.screen {
            screen.walk(walk);
        }
        if let Some((blur, _)) = &self.blur {
            blur.walk(walk);
        }
    }
}

impl Targets {
    /// The images the eye meters: the scene's light, or under temporal anti-aliasing each history it
    /// is resolved into (one a frame, `TemporalWork::into`).
    pub(crate) fn metered(&self) -> Vec<&wgpu::TextureView> {
        match &self.temporal {
            Some(temporal) => temporal.history.iter().map(|h| &h.view).collect(),
            None => vec![&self.hdr.view],
        }
    }
}
