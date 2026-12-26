//! Building every pipeline the renderer draws with (`create_pipelines`): the shader modules a
//! build needs, then each pass's pipelines, reused from the previous build where they are made of
//! the same.

use super::spec::{COVER_OVER, depth_first, over_depth, solid};
use super::*;
use crate::vfx::{MESH_BUFFERS, RIBBON_BUFFERS, SPRITE_BUFFERS};

/// The half-resolution soft sprites' module for a scene multisampled or not (soft_half.rs).
fn soft_half_module(multisampled: bool) -> &'static str {
    if multisampled { crate::soft_half::MODULE_MSAA } else { crate::soft_half::MODULE }
}

/// The distortions' module for a scene multisampled or not (distortion.rs).
fn distortion_module(multisampled: bool) -> &'static str {
    if multisampled { crate::distortion::MODULE_MSAA } else { crate::distortion::MODULE }
}

pub(crate) async fn create_pipelines(
    device: &wgpu::Device,
    layouts: &Layouts,
    caps: Capabilities,
    want: Want,
    format: wgpu::TextureFormat,
    previous: Option<&Pipelines>,
    pass: Option<&startup::Pass<'_>>,
    prewarm: bool,
    pipeline_cache: Option<&wgpu::PipelineCache>,
) -> Pipelines {
    let world = want.world;
    // What the world's first frame does not need (`Want::whole`): built once that frame is drawn.
    let rest = world && want.whole;
    // The VFX's compute passes (`High`): with the world's rest, as the effects they work out.
    let vfx_compute = rest && want.vfx_compute && layouts.vfx_compute.is_some();
    let msaa = want.msaa;
    // The Flat path's shader variants share nothing with the others.
    let variant = want.variant(caps.tier);
    let empty = PipelineCache::new();
    let b = Builder {
        device,
        prewarm,
        pipeline_cache,
        old: previous.map_or(&empty, |p| &p.cache),
        new: RefCell::new(PipelineCache::new()),
        pass,
    };
    let pipeline_layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: groups,
            immediate_size: 0,
        })
    };
    // The scene's group 0 as this variant binds it: the previous build's while it binds alike.
    let view_b = match previous {
        Some(p) if same_bindings(p.want.variant(caps.tier), variant) => p.view_b.clone(),
        _ => view_b_layout(device, caps.tier, variant),
    };
    let scene_main = pipeline_layout("scene", &[Some(&view_b)]);
    let scene_depth = pipeline_layout("scene depth", &[Some(&layouts.view_a)]);
    // Group 1 with the skinned vertices while models are skinned in a compute pass.
    let draw = match (&layouts.draw_skinned, variant.skin) {
        (Some(skinned), true) => skinned,
        _ => &layouts.draw,
    };
    let model_main = pipeline_layout("model", &[Some(&view_b), Some(draw), Some(&layouts.model_textures)]);
    let model_depth =
        pipeline_layout("model depth", &[Some(&layouts.view_a), Some(draw), Some(&layouts.model_textures)]);
    let blade_layout = pipeline_layout("blades", &[Some(&view_b), Some(&layouts.blades)]);
    // At `High` the water over the scene's copy also reads its own group (`water`).
    let water_layout = layouts
        .water
        .as_ref()
        .filter(|_| rest && caps.float && want.reflections)
        .map(|water| pipeline_layout("water", &[Some(&view_b), Some(water)]));
    let impostor_main_layout = pipeline_layout("impostor", &[Some(&view_b), Some(&layouts.impostor)]);
    // The clouds carried over between frames (clouds.rs) read their target in group 1.
    let clouds_layout = layouts.clouds.as_ref().filter(|_| want.cloud_reuse).map(|[clouds, march]| {
        let layout = |label, group| pipeline_layout(label, &[Some(&view_b), Some(group)]);
        (layout("clouds", clouds), layout("cloud march", march))
    });
    let impostor_depth_layout = pipeline_layout("impostor depth", &[Some(&layouts.view_a), Some(&layouts.impostor)]);
    let textured_layout = pipeline_layout("textured", &[Some(&view_b), Some(&layouts.textured)]);
    // At `High` the ground may read what was baked of it (ground_cache.rs).
    let land_layout = layouts.land.as_ref().map(|land| pipeline_layout("land", &[Some(&view_b), Some(land)]));
    // Neither depth pass samples surface maps. Only packed scans need group 1
    // for the vertex shader's position/UV decode (see mesh_passes).
    let scan_depth = |label, maps: &wgpu::BindGroupLayout| {
        if want.packed {
            pipeline_layout(label, &[Some(&layouts.view_a), Some(maps)])
        } else {
            scene_depth.clone()
        }
    };
    let textured_depth = scan_depth("textured depth", &layouts.textured);
    // The layered scans' (`Shading::Layered`): only once there is one (`Want::layered`).
    let layered_layouts = (world && want.layered).then(|| {
        (
            pipeline_layout("layered", &[Some(&view_b), Some(&layouts.layered)]),
            scan_depth("layered depth", &layouts.layered),
        )
    });

    // Shader modules are kept across builds: a new multisampling or feature set compiles only the
    // pipelines it changes.
    let previous_shaders = previous.map(|p| p.shaders.clone()).unwrap_or_default();
    let mut shaders: HashMap<&'static str, Shader> = HashMap::new();
    let rest_shaders = ["guides", "particles", "effects", "vfx", "trails"];
    let plain_label = if want.directional_only { "mesh directional" } else { "mesh plain" };
    for label in ["scene", "static mesh", "model", "sky", "post"]
        .into_iter()
        .chain((!prewarm).then_some([plain_label, "post still"]).into_iter().flatten())
        .chain((!prewarm && want.directional_only && !variant.flat).then_some("mesh directional clear"))
        .chain(world.then_some("blades"))
        .chain(rest.then_some(rest_shaders).into_iter().flatten())
        .chain((rest && want.weather).then_some("weather"))
        .chain(want.cloud_reuse.then_some(clouds::MODULE))
        .chain((rest && want.distortion && caps.tier >= Tier::High).then_some(distortion_module(msaa && caps.msaa4)))
        .chain((rest && want.half).then_some(soft_half_module(msaa && caps.msaa4)))
        .chain((rest && want.volumes && caps.tier >= Tier::High).then_some(crate::volume::MODULE))
        .chain((want.tags && caps.tier >= Tier::High).then_some(crate::tags::module(msaa && caps.msaa4)))
        .chain(vfx_compute.then_some(["vfx emit", "vfx sim"]).into_iter().flatten())
    {
        let variant = tier::module_variant(caps.tier, label, variant);
        let shader = match previous_shaders.get(label) {
            Some(shader) if shader.variant == variant => shader.clone(),
            _ => {
                let device = device.clone();
                let module =
                    Deferred::new(Box::new(move || tier::sized_shader_module(&device, caps.tier, label, variant)));
                if prewarm {
                    startup::step(|| {
                        let _ = &*module;
                    })
                    .await;
                }
                Shader { module, source: label, variant }
            }
        };
        shaders.insert(label, shader);
    }
    let scene_module = shaders["scene"].clone();
    let mesh_module = shaders["static mesh"].clone();
    let plain = shaders.get(plain_label).unwrap_or(&mesh_module);
    let (clear, clear_vertex, clear_merged, clear_fragment) = match shaders.get("mesh directional clear") {
        Some(shader) => (shader, "vs_plain", "vs_plain_merged", "fs_mesh_directional"),
        None => (plain, "vs_mesh", "vs_merged_plain", "fs_mesh_clear"),
    };
    let model_module = shaders["model"].clone();
    let sky_module = shaders["sky"].clone();
    let post_module = shaders["post"].clone();
    // At `High`, with the lens, the post module also reads it (`post`) in group 1; the previous
    // build's layout while its module is the same.
    let post_layout = match (previous, layouts.lens.as_ref().filter(|_| post_module.variant.lens)) {
        (Some(p), _) if p.post_module.variant == post_module.variant => p.post_layout.clone(),
        (_, Some(lens)) => pipeline_layout("post", &[Some(&layouts.post), Some(lens)]),
        (_, None) => pipeline_layout("post", &[Some(&layouts.post)]),
    };
    let blade_module = shaders.get("blades");
    let guide_module = shaders.get("guides");
    let particle_module = shaders.get("particles");
    let effects_module = shaders.get("effects");
    let vfx_module = shaders.get("vfx");
    let vfx_layout = pipeline_layout("vfx", &[Some(&view_b), Some(&layouts.vfx)]);
    let half_module = shaders.get(soft_half_module(msaa && caps.msaa4));
    let half_layouts = half_module.map(|_| {
        let m = usize::from(msaa && caps.msaa4);
        (
            pipeline_layout("soft half depth", &[Some(&layouts.soft_half.depth[m])]),
            pipeline_layout("soft half composite", &[Some(&layouts.soft_half.composite[m])]),
        )
    });
    let distort_module = shaders.get(distortion_module(msaa && caps.msaa4));
    let distort_layouts = layouts.distortion.as_ref().filter(|_| distort_module.is_some()).map(|distortion| {
        let depth = &distortion.depth[usize::from(msaa && caps.msaa4)];
        (
            pipeline_layout("vfx distortion", &[Some(&view_b), Some(&layouts.vfx), Some(depth)]),
            pipeline_layout("vfx distortion apply", &[Some(&view_b), None, Some(&distortion.apply)]),
        )
    });
    let trail_layout = pipeline_layout("trails", &[Some(&view_b), Some(&layouts.trails)]);
    let trail_distort_layout = layouts.distortion.as_ref().filter(|_| distort_module.is_some()).map(|distortion| {
        let depth = &distortion.depth[usize::from(msaa && caps.msaa4)];
        pipeline_layout("trail distortion", &[Some(&view_b), Some(&layouts.trails), Some(depth)])
    });
    let volume_shader = shaders.get(crate::volume::MODULE);
    let volume_layout = layouts.volumes.as_ref().filter(|_| volume_shader.is_some()).map(|volumes| {
        pipeline_layout("vfx volumes", &[Some(&view_b), Some(&layouts.vfx), Some(&volumes.records), Some(&volumes.depth)])
    });
    let weather_module = shaders.get("weather");
    let clouds_module = shaders.get(clouds::MODULE);
    // The tags pass (tags.rs): the depth-only passes' view, and the scene's depth in group 3 (the
    // models' draw and textures before it; nothing for the guides).
    let tags_module = shaders.get(crate::tags::module(msaa && caps.msaa4));
    let tags_layouts = layouts.tags.as_ref().filter(|_| tags_module.is_some()).map(|tags| {
        let depth = &tags.depth[usize::from(msaa && caps.msaa4)];
        (
            pipeline_layout(
                "model tags",
                &[Some(&layouts.view_a), Some(draw), Some(&layouts.model_textures), Some(depth)],
            ),
            pipeline_layout("guide tags", &[Some(&layouts.view_a), None, None, Some(depth)]),
        )
    });

    const MODEL: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 7 => Float32x4, 8 => Float32x2,
        2 => Uint8x4, 3 => Unorm8x4, 4 => Float32x2, 5 => Float32, 6 => Uint32, 9 => Float32x3
    ];
    const SHAPE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
        Some(gpu::rows(size_of::<Vertex>(), wgpu::VertexStepMode::Vertex, &SHAPE_VERTEX)),
        Some(gpu::rows(size_of::<Instance>(), wgpu::VertexStepMode::Instance, &SHAPE_INSTANCE)),
    ];
    const GUIDES: wgpu::VertexBufferLayout<'static> =
        gpu::rows(size_of::<GuideVertex>(), wgpu::VertexStepMode::Vertex, &guides::ATTRIBUTES);
    const GUIDE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(GUIDES)];
    // The guides' tags, one per vertex, beside them (the tags pass's only: tags.rs).
    const TAG: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![8 => Uint32];
    const TAG_GUIDE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] =
        [Some(GUIDES), Some(gpu::rows(size_of::<u32>(), wgpu::VertexStepMode::Vertex, &TAG))];
    const EFFECT_PARTICLE_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
        [Some(gpu::rows(size_of::<EffectParticle>(), wgpu::VertexStepMode::Instance, &effects::PARTICLE_ATTRIBUTES))];
    const PATCH_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
        [Some(gpu::rows(size_of::<Patch>(), wgpu::VertexStepMode::Instance, &effects::PATCH_ATTRIBUTES))];
    const MODEL_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] =
        [Some(gpu::rows(size_of::<ModelVertex>(), wgpu::VertexStepMode::Vertex, &MODEL))];

    let samples = if msaa && caps.msaa4 { 4 } else { 1 };
    let main =
        Target { color: Some(scene_format(want.flat, format, caps.hdr)), depth: Some(DEPTH_FORMAT), samples, shadow: false };
    let pre = Target { color: Some(caps.hdr), depth: Some(DEPTH_FORMAT), samples: 1, shadow: false };
    let shadow = Target { color: None, depth: Some(SHADOW_FORMAT), samples: 1, shadow: true };
    let back = Some(wgpu::Face::Back);
    let spec = |label, layout, module, vertex, fragment, buffers, cull, target| PipelineSpec {
        label,
        layout,
        module,
        vertex,
        fragment,
        buffers,
        cull,
        target,
        depth_write: true,
        depth_test: DepthTest::Nearer,
        blend: None,
        color_writes: wgpu::ColorWrites::ALL,
        alpha_to_coverage: false,
        strip: false,
        solid: false,
    };
    let shapes = &SHAPE_BUFFERS[..];
    // Static meshes in the format they are uploaded in.
    let static_mesh::VertexLayouts { meshes, built, textured, merged, merged_plain, merged_plain_positions } =
        static_mesh::vertex_layouts(want.packed);
    let chunks = !static_mesh::multi_draw_features(device.features()).is_empty();
    let rigid = [merged_plain_positions[0].clone(), meshes[1].clone()];
    // Shattered meshes': a static mesh's vertices, then their fragments' and their launches.
    let shatter_mesh = [meshes[0].clone(), Some(crate::shatter::gpu::FRAGMENT_BUFFER), Some(crate::shatter::gpu::LAUNCH_BUFFER)];
    let shatter_built = [built[0].clone(), Some(crate::shatter::gpu::FRAGMENT_BUFFER), Some(crate::shatter::gpu::LAUNCH_BUFFER)];
    let models = &MODEL_BUFFERS[..];
    let strand_points = &strands::BUFFERS[..];

    let post_target = if caps.float { FLOAT_FORMAT } else { caps.hdr };
    let full = async |fragment, format| {
        let module = match fragment {
            "fs_composite_still" => shaders.get("post still").unwrap_or(&post_module),
            _ => &post_module,
        };
        b.full(&post_layout, module, fragment, format).await
    };
    let mut composite = HashMap::new();
    // (What was composited to be sharpened goes with the sharpening.)
    let kept = |format: &wgpu::TextureFormat| *format != SCALED_FORMAT || want.sharpened;
    let formats: Vec<_> = previous.map(|p| p.composite.keys().copied().filter(kept).collect()).unwrap_or_default();
    for format in formats.into_iter().chain([format]) {
        if let std::collections::hash_map::Entry::Vacant(slot) = composite.entry(format) {
            slot.insert(CompositePipelines {
                effects: full("fs_composite", format).await,
                still: full("fs_composite_still", format).await,
                sharpen: if want.scaled { Some(full("fs_sharpen", format).await) } else { None },
            });
        }
    }

    // The longest compiles of the world's first frame are asked for first, so the rest compile
    // beside them (`startup`, *Compiled ahead*).
    let built_main = if world {
        Some(
            b.pipeline(spec("built", &scene_main, &mesh_module, "vs_built", Some("fs_built"), built, back, main))
                .await,
        )
    } else {
        None
    };
    let built_solid = if world {
        let spec = spec("built solid", &scene_main, &mesh_module, "vs_built", Some("fs_built"), built, back, main);
        Some(b.pipeline(solid(spec)).await)
    } else {
        None
    };
    let ground_main = if world {
        Some(
            b.pipeline(over_depth(spec(
                "ground",
                land_layout.as_ref().unwrap_or(&scene_main),
                &mesh_module,
                "vs_mesh",
                Some(if land_layout.is_some() { "fs_land" } else { "fs_ground" }),
                meshes,
                back,
                main,
            )))
            .await,
        )
    } else {
        None
    };

    // The VFX's compute passes: asked for first of the world's rest, beside its longest compiles,
    // rather than made (and in a browser compiled on the GPU process's main thread, the page
    // standing still) in the frame that first hands over an emitter or a simulated layer. The
    // previous build's while their modules are the same.
    let vfx_compute = match &layouts.vfx_compute {
        Some(l) if vfx_compute => {
            let same = |p: &&Pipelines| ["vfx emit", "vfx sim"].iter().all(|m| p.shaders.get(m) == shaders.get(m));
            match previous.filter(same) {
                Some(Pipelines { vfx_compute: Some(made), .. }) => Some(made.clone()),
                _ => {
                    let (emit, sim) = (&shaders["vfx emit"], &shaders["vfx sim"]);
                    let emit_layout = pipeline_layout("vfx emitters", &[Some(&l.emit)]);
                    let step_layout = pipeline_layout("vfx sim step", &[Some(&l.sim), Some(&l.counters)]);
                    let draw_layout = pipeline_layout("vfx sim draw", &[Some(&l.sim), Some(&l.looks)]);
                    Some(VfxCompute {
                        step: compute_pipeline(&b, "vfx sim step", &step_layout, sim, "cs_step").await,
                        draw: compute_pipeline(&b, "vfx sim draw", &draw_layout, sim, "cs_draw").await,
                        emit: compute_pipeline(&b, "vfx emitters", &emit_layout, emit, "cs_emit").await,
                        layouts: l.clone(),
                    })
                }
            }
        }
        _ => None,
    };

    // What an impostor bake draws a prop's parts with (impostor.rs): the world's, compiled with its
    // passes rather than in the frame the first prop is baked in.
    let mut impostor_bake = HashMap::new();
    if world {
        for (shading, fragment) in impostor::BAKED {
            let bake = |format| PipelineSpec {
                cull: (shading != Shading::Foliage).then_some(wgpu::Face::Back),
                ..spec(
                    "impostor bake",
                    &scene_main,
                    &mesh_module,
                    "vs_mesh",
                    Some(fragment),
                    meshes,
                    None,
                    Target { color: Some(format), depth: Some(DEPTH_FORMAT), samples: 1, shadow: false },
                )
            };
            let albedo = b.pipeline(bake(impostor::ALBEDO_FORMAT)).await;
            let detail = b.pipeline(bake(impostor::DETAIL_FORMAT)).await;
            impostor_bake.insert(shading, [albedo, detail]);
        }
        // A scan's own maps, bound as group 1.
        let bake = |format| {
            spec(
                "impostor bake textured",
                &textured_layout,
                &mesh_module,
                "vs_textured",
                Some("fs_textured"),
                textured,
                back,
                Target { color: Some(format), depth: Some(DEPTH_FORMAT), samples: 1, shadow: false },
            )
        };
        let albedo = b.pipeline(bake(impostor::ALBEDO_FORMAT)).await;
        let detail = b.pipeline(bake(impostor::DETAIL_FORMAT)).await;
        impostor_bake.insert(Shading::Textured, [albedo, detail]);
        // A layered scan's, its overlay with them.
        if let Some((layered_layout, _)) = &layered_layouts {
            let bake = |format| {
                spec(
                    "impostor bake layered",
                    layered_layout,
                    &mesh_module,
                    "vs_layered",
                    Some("fs_layered"),
                    textured,
                    back,
                    Target { color: Some(format), depth: Some(DEPTH_FORMAT), samples: 1, shadow: false },
                )
            };
            let albedo = b.pipeline(bake(impostor::ALBEDO_FORMAT)).await;
            let detail = b.pipeline(bake(impostor::DETAIL_FORMAT)).await;
            impostor_bake.insert(Shading::Layered, [albedo, detail]);
        }
    }

    // The tags pass (tags.rs): no depth buffer (each fragment tests itself against the scene's),
    // models writing the tags image's R, guides its G.
    let tags = match (tags_module, &tags_layouts) {
        (Some(module), Some((model_layout, guide_layout))) => {
            let into = Target { color: Some(crate::tags::FORMAT), depth: None, samples: 1, shadow: false };
            let red = wgpu::ColorWrites::RED;
            let model = |label, fragment, cull| PipelineSpec {
                color_writes: red,
                ..spec(label, model_layout, module, "vs_model_depth", Some(fragment), models, cull, into)
            };
            Some(crate::tags::TagPipelines {
                models: b.pipeline(model("model tags", "fs_tag_model", back)).await,
                hair: b.pipeline(model("hair tags", "fs_tag_hair", None)).await,
                guides: if rest {
                    Some(
                        b.pipeline(PipelineSpec {
                            color_writes: wgpu::ColorWrites::GREEN,
                            ..spec(
                                "guide tags",
                                guide_layout,
                                module,
                                "vs_tag_guide",
                                Some("fs_tag_guide"),
                                &TAG_GUIDE_BUFFERS,
                                None,
                                into,
                            )
                        })
                        .await,
                    )
                } else {
                    None
                },
            })
        }
        _ => None,
    };

    // Shattered meshes (shatter.rs): their own vertices in the format static meshes go up in, a
    // record of their fragment per vertex, the frame's launches per instance.
    let shatter = if rest {
        let main_with = async |label, vertex, fragment, buffers| {
            b.pipeline(spec(label, &scene_main, &mesh_module, vertex, Some(fragment), buffers, back, main)).await
        };
        let depth_with = async |label, vertex, fragment, buffers, target| {
            b.pipeline(spec(label, &scene_depth, &mesh_module, vertex, fragment, buffers, back, target)).await
        };
        Some(ShatterSet {
            plain: main_with("shattered plain", "vs_shatter", "fs_mesh", &shatter_mesh[..]).await,
            stone: main_with("shattered stone", "vs_shatter", "fs_shatter_stone", &shatter_mesh[..]).await,
            ground: main_with("shattered ground", "vs_shatter", "fs_shatter_ground", &shatter_mesh[..]).await,
            built: main_with("shattered built", "vs_shatter_built", "fs_shatter_built", &shatter_built[..]).await,
            mesh_pre: match want.prepass {
                true => Some(depth_with("shattered prepass", "vs_shatter", Some("fs_mesh_prepass"), &shatter_mesh[..], pre).await),
                false => None,
            },
            built_pre: match want.prepass {
                true => Some(
                    depth_with("shattered built prepass", "vs_shatter_built", Some("fs_shatter_built_prepass"), &shatter_built[..], pre)
                        .await,
                ),
                false => None,
            },
            mesh_shadow: match want.shadow {
                true => Some(depth_with("shattered shadow", "vs_shatter_shadow", None, &shatter_mesh[..], shadow).await),
                false => None,
            },
            built_shadow: match want.shadow {
                true => Some(depth_with("shattered built shadow", "vs_shatter_built_shadow", None, &shatter_built[..], shadow).await),
                false => None,
            },
        })
    } else {
        None
    };

    let mut pipelines = Pipelines {
        prewarm,
        want,
        cache: PipelineCache::new(),
        impostor_bake,
        tags,
        vfx_compute,
        merged_clear: {
            b.pipeline(spec(
                "merged static mesh clear",
                &scene_main,
                clear,
                clear_merged,
                Some(clear_fragment),
                merged_plain,
                back,
                main,
            ))
            .await
        },
        merged_main: {
            // (A set that fades is not merged.)
            b.pipeline(solid(spec(
                "merged static mesh",
                &scene_main,
                plain,
                "vs_merged_plain",
                Some("fs_mesh"),
                merged_plain,
                back,
                main,
            )))
            .await
        },
        merged_plain_pre: if want.prepass {
            Some({
                b.pipeline(spec(
                    "merged plain prepass",
                    &scene_depth,
                    plain,
                    "vs_merged_plain",
                    Some("fs_mesh_prepass"),
                    merged_plain,
                    back,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        merged_plain_shadow: if want.shadow {
            Some({
                b.pipeline(spec(
                    "merged plain shadow",
                    &scene_depth,
                    plain,
                    "vs_merged_plain_shadow",
                    None,
                    merged_plain_positions,
                    back,
                    shadow,
                ))
                .await
            })
        } else {
            None
        },
        merged_ground: if world {
            Some(
                b.pipeline(over_depth(spec(
                    "merged ground",
                    &scene_main,
                    &mesh_module,
                    "vs_merged",
                    Some("fs_ground"),
                    merged,
                    back,
                    main,
                )))
                .await,
            )
        } else {
            None
        },
        merged_ground_depth: if world && want.depth_first {
            Some(
                b.pipeline(depth_first(spec(
                    "merged ground depth",
                    &scene_main,
                    &mesh_module,
                    "vs_merged",
                    Some("fs_depth_first"),
                    merged,
                    back,
                    main,
                )))
                .await,
            )
        } else {
            None
        },
        rigid_depth: if chunks && world && want.depth_first {
            Some(b.pipeline(depth_first(spec(
                "rigid ground depth", &scene_main, &mesh_module, "vs_rigid_depth", Some("fs_depth_first"), &rigid, back, main,
            ))).await)
        } else {
            None
        },
        ground_depth: if world && want.depth_first {
            Some(
                b.pipeline(depth_first(spec(
                    "ground depth",
                    &scene_main,
                    &mesh_module,
                    "vs_mesh",
                    Some("fs_depth_first"),
                    meshes,
                    back,
                    main,
                )))
                .await,
            )
        } else {
            None
        },
        foliage_depth: if world && want.depth_first {
            Some(
                b.pipeline(depth_first(PipelineSpec {
                    alpha_to_coverage: true,
                    ..spec(
                        "foliage depth",
                        &scene_main,
                        &mesh_module,
                        "vs_mesh",
                        Some("fs_foliage_depth"),
                        meshes,
                        None,
                        main,
                    )
                }))
                .await,
            )
        } else {
            None
        },
        merged_stone: if world {
            Some(
                b.pipeline(solid(spec(
                    "merged stone",
                    &scene_main,
                    &mesh_module,
                    "vs_merged",
                    Some("fs_stone"),
                    merged,
                    back,
                    main,
                )))
                .await,
            )
        } else {
            None
        },
        merged_pre: if world && want.prepass {
            Some(
                b.pipeline(spec(
                    "merged prepass",
                    &scene_depth,
                    &mesh_module,
                    "vs_merged",
                    Some("fs_mesh_prepass"),
                    merged,
                    back,
                    pre,
                ))
                .await,
            )
        } else {
            None
        },
        merged_shadow: if world && want.shadow {
            Some(
                b.pipeline(spec(
                    "merged shadow",
                    &scene_depth,
                    &mesh_module,
                    "vs_merged_shadow",
                    None,
                    merged,
                    back,
                    shadow,
                ))
                .await,
            )
        } else {
            None
        },
        box_main: {
            b.pipeline(spec("box", &scene_main, &scene_module, "vs_box", Some("fs_scene"), shapes, back, main)).await
        },
        box_solid: {
            let spec = spec("box solid", &scene_main, &scene_module, "vs_box", Some("fs_scene"), shapes, back, main);
            b.pipeline(solid(spec)).await
        },
        glass_main: {
            b.pipeline(PipelineSpec {
                depth_write: false,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                ..spec("glass", &scene_main, &scene_module, "vs_box", Some("fs_glass"), shapes, back, main)
            })
            .await
        },
        sphere_main: {
            // (A sphere has no part in a handover.)
            let spec = spec("sphere", &scene_main, &scene_module, "vs_sphere", Some("fs_scene"), shapes, back, main);
            b.pipeline(solid(spec)).await
        },
        mesh_clear: {
            b.pipeline(spec(
                "static mesh clear",
                &scene_main,
                clear,
                clear_vertex,
                Some(clear_fragment),
                meshes,
                back,
                main,
            ))
            .await
        },
        mesh_main: {
            b.pipeline(spec("static mesh", &scene_main, plain, "vs_mesh", Some("fs_mesh"), meshes, back, main)).await
        },
        solid: SolidPipelines {
            plain: {
                let spec =
                    spec("static mesh solid", &scene_main, plain, "vs_mesh", Some("fs_mesh"), meshes, back, main);
                Some(b.pipeline(solid(spec)).await)
            },
            bark: if world {
                let spec =
                    spec("bark solid", &scene_main, &mesh_module, "vs_mesh", Some("fs_bark"), meshes, back, main);
                Some(b.pipeline(solid(spec)).await)
            } else {
                None
            },
            stone: if world {
                let spec =
                    spec("stone solid", &scene_main, &mesh_module, "vs_mesh", Some("fs_stone"), meshes, back, main);
                Some(b.pipeline(solid(spec)).await)
            } else {
                None
            },
            textured: if world {
                Some(
                    b.pipeline(over_depth(solid(spec(
                        "textured solid",
                        &textured_layout,
                        &mesh_module,
                        "vs_textured",
                        Some("fs_textured"),
                        textured,
                        back,
                        main,
                    ))))
                    .await,
                )
            } else {
                None
            },
            layered: match &layered_layouts {
                Some((layout, _)) => {
                    let spec = spec(
                        "layered solid",
                        layout,
                        &mesh_module,
                        "vs_layered",
                        Some("fs_layered"),
                        textured,
                        back,
                        main,
                    );
                    Some(b.pipeline(solid(spec)).await)
                }
                None => None,
            },
            built: built_solid,
        },
        solid_depth: SolidPipelines {
            textured: if world && want.depth_first {
                // Only packed scans need group 1, for their vertices' decode (see mesh_passes).
                let layout = if want.packed { &textured_layout } else { &scene_main };
                Some(
                    b.pipeline(depth_first(spec(
                        "textured first",
                        layout,
                        &mesh_module,
                        "vs_textured_first",
                        Some("fs_depth_first"),
                        textured,
                        back,
                        main,
                    )))
                    .await,
                )
            } else {
                None
            },
            ..SolidPipelines::default()
        },
        ground_main,
        bark_main: if world {
            Some(
                b.pipeline(spec("bark", &scene_main, &mesh_module, "vs_mesh", Some("fs_bark"), meshes, back, main))
                    .await,
            )
        } else {
            None
        },
        stone_main: if world {
            Some(
                b.pipeline(spec("stone", &scene_main, &mesh_module, "vs_mesh", Some("fs_stone"), meshes, back, main))
                    .await,
            )
        } else {
            None
        },
        built_main,
        built_pre: if world && want.prepass {
            Some(
                b.pipeline(spec(
                    "built prepass",
                    &scene_depth,
                    &mesh_module,
                    "vs_built",
                    Some("fs_built_prepass"),
                    built,
                    back,
                    pre,
                ))
                .await,
            )
        } else {
            None
        },
        built_shadow: if world && want.shadow {
            Some(
                b.pipeline(spec(
                    "built shadow",
                    &scene_depth,
                    &mesh_module,
                    "vs_built_shadow",
                    None,
                    built,
                    back,
                    shadow,
                ))
                .await,
            )
        } else {
            None
        },
        foliage_main: if world {
            Some(
                b.pipeline(over_depth(PipelineSpec {
                    alpha_to_coverage: true,
                    // Over its own depth (`Settings::depth_first`) it writes none: a shader that
                    // discards and writes depth is tested late, after it has run, so every leaf of
                    // every crown behind the front one would be lit and then thrown away; one
                    // that writes no depth is tested first, and lights the front leaf alone.
                    depth_write: !want.depth_first,
                    ..spec("foliage", &scene_main, &mesh_module, "vs_mesh", Some("fs_foliage"), meshes, None, main)
                }))
                .await,
            )
        } else {
            None
        },
        textured_main: if world {
            Some(
                b.pipeline(over_depth(spec(
                    "textured",
                    &textured_layout,
                    &mesh_module,
                    "vs_textured",
                    Some("fs_textured"),
                    textured,
                    back,
                    main,
                )))
                .await,
            )
        } else {
            None
        },
        textured_pre: if world && want.prepass {
            Some(
                b.pipeline(spec(
                    "textured prepass",
                    &textured_depth,
                    &mesh_module,
                    "vs_textured",
                    Some("fs_mesh_prepass"),
                    textured,
                    back,
                    pre,
                ))
                .await,
            )
        } else {
            None
        },
        textured_shadow: if world && want.shadow {
            Some(
                b.pipeline(spec(
                    "textured shadow",
                    &textured_depth,
                    &mesh_module,
                    "vs_textured_shadow",
                    None,
                    textured,
                    back,
                    shadow,
                ))
                .await,
            )
        } else {
            None
        },
        layered_main: match &layered_layouts {
            Some((layout, _)) => Some(
                b.pipeline(spec("layered", layout, &mesh_module, "vs_layered", Some("fs_layered"), textured, back, main))
                    .await,
            ),
            None => None,
        },
        // Depth needs neither set of maps: a textured mesh's prepass shading, and its vertex
        // decoded as a layered one's (`vs_layered_depth`), so the overlay's coordinates never
        // move it as sway would.
        layered_pre: match &layered_layouts {
            Some((_, depth)) if want.prepass => Some(
                b.pipeline(spec(
                    "layered prepass",
                    depth,
                    &mesh_module,
                    "vs_layered_depth",
                    Some("fs_mesh_prepass"),
                    textured,
                    back,
                    pre,
                ))
                .await,
            ),
            _ => None,
        },
        layered_shadow: match &layered_layouts {
            Some((_, depth)) if want.shadow => Some(
                b.pipeline(spec("layered shadow", depth, &mesh_module, "vs_layered_shadow", None, textured, back, shadow))
                    .await,
            ),
            _ => None,
        },
        water_main: if world {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec("water", &scene_main, &mesh_module, "vs_mesh", Some("fs_water"), meshes, back, main)
                })
                .await,
            )
        } else {
            None
        },
        fall_main: if world {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec("fall", &scene_main, &mesh_module, "vs_mesh", Some("fs_fall"), meshes, None, main)
                })
                .await,
            )
        } else {
            None
        },
        water_trace: match &water_layout {
            Some(layout) => Some(
                b.pipeline(spec(
                    "water trace",
                    layout,
                    &mesh_module,
                    "vs_water",
                    Some("fs_water_trace"),
                    meshes,
                    back,
                    Target { color: Some(water::REFLECTIONS_FORMAT), depth: Some(DEPTH_FORMAT), samples: 1, shadow: false },
                ))
                .await,
            ),
            None => None,
        },
        water_band: match &water_layout {
            Some(layout) => Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::Always,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec("water band", layout, &mesh_module, "vs_water", Some("fs_water_band"), meshes, back, main)
                })
                .await,
            ),
            None => None,
        },
        water_screen: match &water_layout {
            Some(layout) => Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    ..spec(
                        "water screen",
                        layout,
                        &mesh_module,
                        "vs_water",
                        Some("fs_water_screen"),
                        meshes,
                        back,
                        main,
                    )
                })
                .await,
            ),
            None => None,
        },
        impostor_main: match world {
            true => Some(
                b.pipeline(PipelineSpec {
                    alpha_to_coverage: true,
                    ..spec("impostor", &impostor_main_layout, &mesh_module, "vs_impostor", Some("fs_impostor"), meshes, None, main)
                })
                .await,
            ),
            _ => None,
        },
        impostor_pre: match world {
            true if want.prepass => Some(
                b.pipeline(spec(
                    "impostor prepass",
                    &impostor_depth_layout,
                    &mesh_module,
                    "vs_impostor",
                    Some("fs_impostor_prepass"),
                    meshes,
                    None,
                    pre,
                ))
                .await,
            ),
            _ => None,
        },
        impostor_shadow: match world {
            true if want.shadow => Some(
                b.pipeline(spec(
                    "impostor shadow",
                    &impostor_depth_layout,
                    &mesh_module,
                    "vs_impostor",
                    Some("fs_impostor_shadow"),
                    meshes,
                    None,
                    shadow,
                ))
                .await,
            ),
            _ => None,
        },
        particle_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    strip: true,
                    ..spec(
                        "particles",
                        &scene_main,
                        particle_module.expect("world shader requested"),
                        "vs_particle",
                        Some("fs_particle"),
                        &particles::BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        guide_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "guides",
                        &scene_main,
                        guide_module.expect("world shader requested"),
                        "vs_guide",
                        Some("fs_guide"),
                        &GUIDE_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        guide_hidden: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::Farther,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "hidden guides",
                        &scene_main,
                        guide_module.expect("world shader requested"),
                        "vs_guide_hidden",
                        Some("fs_guide_hidden"),
                        &GUIDE_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        patch_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "patches",
                        &scene_main,
                        effects_module.expect("world shader requested"),
                        "vs_patch",
                        Some("fs_patch"),
                        &PATCH_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        vfx_sprite_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    strip: true,
                    ..spec(
                        "vfx sprites",
                        &vfx_layout,
                        vfx_module.expect("world shader requested"),
                        "vs_sprite",
                        Some("fs_sprite"),
                        &SPRITE_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        vfx_ribbon_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "vfx ribbons",
                        &vfx_layout,
                        vfx_module.expect("world shader requested"),
                        "vs_ribbon",
                        Some("fs_ribbon"),
                        &RIBBON_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        vfx_mesh_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "vfx meshes",
                        &vfx_layout,
                        vfx_module.expect("world shader requested"),
                        "vs_mesh",
                        Some("fs_mesh"),
                        &MESH_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        vfx_distort: match (&distort_layouts, distort_module) {
            (Some((layout, apply)), Some(module)) => {
                // The pushes add up, in a target of their own without depth (each tests the
                // scene's depth itself).
                let pushes = Target { color: Some(crate::distortion::PUSHES), depth: None, samples: 1, shadow: false };
                let add = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                };
                let distort = |label, vertex, fragment, buffers, strip| PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::Always,
                    blend: Some(wgpu::BlendState { color: add, alpha: add }),
                    strip,
                    ..spec(label, layout, module, vertex, Some(fragment), buffers, None, pushes)
                };
                Some([
                    b.pipeline(distort("vfx distort sprites", "vs_sprite", "fs_distort_sprite", &SPRITE_BUFFERS, true))
                        .await,
                    b.pipeline(distort("vfx distort ribbons", "vs_ribbon", "fs_distort_ribbon", &RIBBON_BUFFERS, false))
                        .await,
                    b.pipeline(distort("vfx distort meshes", "vs_mesh", "fs_distort_mesh", &MESH_BUFFERS, false))
                        .await,
                    b.pipeline(PipelineSpec {
                        depth_write: false,
                        depth_test: DepthTest::Always,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..spec("vfx distort apply", apply, module, "vs_distort_apply", Some("fs_distort_apply"), &[], None, main)
                    })
                    .await,
                ])
            }
            _ => None,
        },
        trail_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec("trails", &trail_layout, &shaders["trails"], "vs_trail", Some("fs_trail"), &crate::trails::BUFFERS, None, main)
                })
                .await,
            )
        } else {
            None
        },
        trail_distort: match (&trail_distort_layout, distort_module) {
            (Some(layout), Some(module)) => {
                let pushes = Target { color: Some(crate::distortion::PUSHES), depth: None, samples: 1, shadow: false };
                let add = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                };
                Some(
                    b.pipeline(PipelineSpec {
                        depth_write: false,
                        depth_test: DepthTest::Always,
                        blend: Some(wgpu::BlendState { color: add, alpha: add }),
                        ..spec("trail distortion", layout, module, "vs_trail", Some("fs_distort_trail"), &crate::trails::BUFFERS, None, pushes)
                    })
                    .await,
                )
            }
            _ => None,
        },
        soft_half: match (half_module, vfx_module, &half_layouts) {
            (Some(module), Some(vfx), Some((depth_layout, composite_layout))) => {
                let half = Target { samples: 1, ..main };
                Some([
                    b.pipeline(PipelineSpec {
                        depth_write: true,
                        depth_test: DepthTest::Always,
                        ..spec(
                            "soft half depth",
                            depth_layout,
                            module,
                            "vs_half",
                            Some("fs_half_depth"),
                            &[],
                            None,
                            Target { color: None, ..half },
                        )
                    })
                    .await,
                    b.pipeline(PipelineSpec {
                        depth_write: false,
                        depth_test: DepthTest::NearerOrEqual,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        strip: true,
                        ..spec("vfx sprites half", &vfx_layout, vfx, "vs_sprite", Some("fs_sprite"), &SPRITE_BUFFERS, None, half)
                    })
                    .await,
                    b.pipeline(PipelineSpec {
                        depth_write: false,
                        depth_test: DepthTest::Always,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..spec(
                            "soft half composite",
                            composite_layout,
                            module,
                            "vs_half",
                            Some("fs_half_composite"),
                            &[],
                            None,
                            Target { depth: None, ..main },
                        )
                    })
                    .await,
                ])
            }
            _ => None,
        },
        vfx_volume: match (&volume_layout, volume_shader) {
            (Some(layout), Some(module)) => {
                // Its box's far faces, wherever the depth is: its fragment writes the depth its ray
                // enters at, and reads the half-resolution target's to stop at (it is marched there).
                let target = Target { samples: 1, ..main };
                Some(
                    b.pipeline(PipelineSpec {
                        depth_write: false,
                        depth_test: DepthTest::NearerOrEqual,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        ..spec("vfx volumes", layout, module, "vs_volume", Some("fs_volume"), &[], Some(wgpu::Face::Front), target)
                    })
                    .await,
                )
            }
            _ => None,
        },
        effect_particle_main: if rest {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "effect particles",
                        &scene_main,
                        effects_module.expect("world shader requested"),
                        "vs_particle",
                        Some("fs_particle"),
                        &EFFECT_PARTICLE_BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        rain_main: if rest && want.weather {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "rain",
                        &scene_main,
                        weather_module.expect("world shader requested"),
                        "vs_rain",
                        Some("fs_rain"),
                        &[],
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        snow_main: if rest && want.weather {
            Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    ..spec(
                        "snow",
                        &scene_main,
                        weather_module.expect("world shader requested"),
                        "vs_snow",
                        Some("fs_snow"),
                        &[],
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        blade_main: if world {
            Some(
                b.pipeline(PipelineSpec {
                    alpha_to_coverage: true,
                    strip: true,
                    ..spec(
                        "blades",
                        &blade_layout,
                        blade_module.expect("world shader requested"),
                        "vs_blade",
                        Some("fs_blade"),
                        &blades::BUFFERS,
                        None,
                        main,
                    )
                })
                .await,
            )
        } else {
            None
        },
        model_main: {
            b.pipeline(
                // Back faces culled: baked SDF meshes are closed, and imported double-sided
                // materials come with their own back-face triangles.
                spec("model", &model_main, &model_module, "vs_model", Some("fs_model"), models, back, main),
            )
            .await
        },
        outline: {
            b.pipeline(spec(
                "outline",
                &model_main,
                &model_module,
                "vs_outline",
                Some("fs_outline"),
                models,
                Some(wgpu::Face::Front),
                main,
            ))
            .await
        },
        sky: match want.clouds {
            CloudDetail::Off => None,
            clouds => {
                // `fs_sky` draws the clouds as the sky module's variant has them.
                let label = if clouds == CloudDetail::Flat { "flat sky" } else { "sky" };
                Some(
                    b.pipeline(PipelineSpec {
                        depth_write: false,
                        depth_test: DepthTest::NearerOrEqual,
                        ..spec(label, &scene_main, &sky_module, "vs_sky", Some("fs_sky"), &[], None, main)
                    })
                    .await,
                )
            }
        },
        sky_clear: {
            b.pipeline(PipelineSpec {
                depth_write: false,
                depth_test: DepthTest::NearerOrEqual,
                ..spec("clear sky", &scene_main, &sky_module, "vs_sky", Some("fs_sky_clear"), &[], None, main)
            })
            .await
        },
        cloud_march: match (&clouds_layout, clouds_module) {
            (Some((_, layout)), Some(module)) => {
                Some(clouds::pipeline(&b, "cloud march", layout, module, "fs_cloud_march").await)
            }
            _ => None,
        },
        clouds: match (&clouds_layout, clouds_module) {
            (Some((layout, _)), Some(module)) => {
                Some(clouds::pipeline(&b, "clouds", layout, module, "fs_clouds").await)
            }
            _ => None,
        },
        sky_reused: match (&clouds_layout, clouds_module) {
            (Some((layout, _)), Some(module)) => Some(
                b.pipeline(PipelineSpec {
                    depth_write: false,
                    depth_test: DepthTest::NearerOrEqual,
                    ..spec("reused sky", layout, module, "vs_clouds", Some("fs_sky_reused"), &[], None, main)
                })
                .await,
            ),
            _ => None,
        },
        box_pre: if want.prepass {
            Some({
                b.pipeline(spec(
                    "box prepass",
                    &scene_depth,
                    &scene_module,
                    "vs_box",
                    Some("fs_scene_prepass"),
                    shapes,
                    back,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        sphere_pre: if want.prepass {
            Some({
                b.pipeline(spec(
                    "sphere prepass",
                    &scene_depth,
                    &scene_module,
                    "vs_sphere",
                    Some("fs_scene_prepass"),
                    shapes,
                    back,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        mesh_pre: if want.prepass {
            Some({
                b.pipeline(spec(
                    "static mesh prepass",
                    &scene_depth,
                    plain,
                    "vs_mesh",
                    Some("fs_mesh_prepass"),
                    meshes,
                    back,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        foliage_pre: if world && want.prepass {
            Some(
                b.pipeline(spec(
                    "foliage prepass",
                    &scene_depth,
                    &mesh_module,
                    "vs_mesh",
                    Some("fs_foliage_prepass"),
                    meshes,
                    None,
                    pre,
                ))
                .await,
            )
        } else {
            None
        },
        model_pre: if want.prepass {
            Some({
                b.pipeline(spec(
                    "model prepass",
                    &model_depth,
                    &model_module,
                    "vs_model_depth",
                    Some("fs_model_prepass"),
                    models,
                    back,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        box_shadow: if want.shadow {
            Some({
                b.pipeline(spec("box shadow", &scene_depth, &scene_module, "vs_box_shadow", None, shapes, back, shadow))
                    .await
            })
        } else {
            None
        },
        sphere_shadow: if want.shadow {
            Some({
                b.pipeline(spec(
                    "sphere shadow",
                    &scene_depth,
                    &scene_module,
                    "vs_sphere_shadow",
                    None,
                    shapes,
                    back,
                    shadow,
                ))
                .await
            })
        } else {
            None
        },
        rigid_shadow: if chunks && world && want.shadow {
            Some(b.pipeline(spec(
                "rigid chunk shadow", &scene_depth, plain, "vs_rigid_shadow", None, &rigid, back, shadow,
            )).await)
        } else {
            None
        },
        mesh_shadow: if want.shadow {
            Some({
                b.pipeline(spec(
                    "static mesh shadow",
                    &scene_depth,
                    plain,
                    "vs_mesh_shadow",
                    None,
                    meshes,
                    back,
                    shadow,
                ))
                .await
            })
        } else {
            None
        },
        foliage_shadow: if world && want.shadow {
            Some(
                b.pipeline(spec(
                    "foliage shadow",
                    &scene_depth,
                    &mesh_module,
                    "vs_foliage_shadow",
                    Some("fs_foliage_shadow"),
                    meshes,
                    None,
                    shadow,
                ))
                .await,
            )
        } else {
            None
        },
        model_shadow: if want.shadow {
            Some({
                b.pipeline(spec(
                    "model shadow",
                    &model_depth,
                    &model_module,
                    "vs_model_depth",
                    Some("fs_model_shadow"),
                    models,
                    back,
                    shadow,
                ))
                .await
            })
        } else {
            None
        },
        hair_main: {
            b.pipeline(PipelineSpec {
                alpha_to_coverage: true,
                blend: Some(COVER_OVER),
                ..spec(
                    "hair",
                    &model_main,
                    &model_module,
                    "vs_model",
                    Some(if samples > 1 { "fs_hair" } else { "fs_hair_dithered" }),
                    models,
                    None,
                    main,
                )
            })
            .await
        },
        hair_pre: if want.prepass {
            Some({
                b.pipeline(spec(
                    "hair prepass",
                    &model_depth,
                    &model_module,
                    "vs_model_depth",
                    Some("fs_hair_prepass"),
                    models,
                    None,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        hair_shadow: if want.shadow {
            Some({
                b.pipeline(spec(
                    "hair shadow",
                    &model_depth,
                    &model_module,
                    "vs_model_depth",
                    Some("fs_hair_shadow"),
                    models,
                    None,
                    shadow,
                ))
                .await
            })
        } else {
            None
        },
        strand_main: if want.strands {
            Some({
                b.pipeline(PipelineSpec {
                    alpha_to_coverage: true,
                    blend: Some(COVER_OVER),
                    ..spec(
                        "strands",
                        &model_main,
                        &model_module,
                        "vs_strand",
                        Some(if samples > 1 { "fs_strand" } else { "fs_strand_dithered" }),
                        strand_points,
                        None,
                        main,
                    )
                })
                .await
            })
        } else {
            None
        },
        strand_pre: if want.prepass && want.strands {
            Some({
                b.pipeline(spec(
                    "strands prepass",
                    &model_depth,
                    &model_module,
                    "vs_strand",
                    Some("fs_strand_prepass"),
                    strand_points,
                    None,
                    pre,
                ))
                .await
            })
        } else {
            None
        },
        strand_shadow: if want.shadow && want.strands {
            Some({
                b.pipeline(spec(
                    "strands shadow",
                    &model_depth,
                    &model_module,
                    "vs_strand_shadow",
                    Some("fs_strand_shadow"),
                    strand_points,
                    None,
                    shadow,
                ))
                .await
            })
        } else {
            None
        },
        ssao: if want.ao && !want.bounce { Some(full("fs_ssao", post_target).await) } else { None },
        ao_blur: if want.ao && !want.bounce { Some(full("fs_ao_blur", post_target).await) } else { None },
        bloom_first: if want.bloom { Some(full("fs_bloom_first", post_target).await) } else { None },
        bloom_down: if want.bloom { Some(full("fs_bloom_down", post_target).await) } else { None },
        bloom_up: if want.bloom { Some(full("fs_bloom_up", post_target).await) } else { None },
        shafts: if want.shafts {
            Some([full("fs_shafts", post_target).await, full("fs_shafts_over", post_target).await])
        } else {
            None
        },
        accumulate: if want.image { Some(full("fs_accumulate", post_target).await) } else { None },
        copy: if want.image { Some(full("fs_copy", IMAGE_FORMAT).await) } else { None },
        copy_scaled: if want.image { Some(full("fs_copy", SCALED_FORMAT).await) } else { None },
        dof: if want.image { Some(full("fs_dof", caps.hdr).await) } else { None },
        upscale: if want.scaled { Some(full("fs_upscale", SCALED_FORMAT).await) } else { None },
        composite,
        post_module,
        post_layout,
        shaders,
        view_b,
        shatter,
    };
    pipelines.cache = b.new.into_inner();
    pipelines
}
