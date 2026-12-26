//! Regressions for settings: render targets reused across quality flags, features switched off costing
//! nothing, the flat path, the shelter map, and pipelines built once and upgraded without rebuilding.

use super::*;

#[test]
fn linear_tone_mapping_exposes_then_clips_on_both_paths() {
    let Some(mut renderer) = renderer(32) else { return };
    renderer.capture_errors();
    let mut lighting = Lighting::studio();
    // Two times this radiance gives 0.25, 0.5 and a clipped 1 in display-linear light.
    let color = [0.125, 0.25, 0.75];
    lighting.sky = Sky { zenith: color, horizon: color, ground: color, ..lighting.sky };
    lighting.grade = Grade { exposure: 1.0, temperature: 0.0, saturation: 1.0, vignette: 0.0, ..Grade::default() };
    let scene = Frame { lighting, ..frame(&[]) };
    let settings = all_off(renderer.settings());
    assert_eq!(settings.tone_mapping, ToneMapping::AgX);
    for flat in [false, true] {
        let agx = Settings { flat, ..settings };
        pollster::block_on(renderer.set_settings(agx));
        let original = renderer.render_image(&scene).expect("AgX");
        let linear = Settings { tone_mapping: ToneMapping::Linear, ..agx };
        pollster::block_on(renderer.set_settings(linear));
        let image = renderer.render_image(&scene).expect("linear");
        assert!(mean_difference(&image, &original) > 1.0);
        for pixel in image.as_chunks::<4>().0 {
            for (value, expected) in pixel.iter().zip([137, 188, 255]) {
                assert!(value.abs_diff(expected) <= 3, "flat={flat}, sRGB pixel {pixel:?}");
            }
        }
        pollster::block_on(renderer.set_settings(agx));
        assert_eq!(original, renderer.render_image(&scene).expect("AgX again"));
    }
    assert!(renderer.take_errors().is_empty());
}

#[test]
fn quality_flags_reuse_render_targets() {
    let Some(mut renderer) = renderer(32) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    let initial = renderer.settings();
    let hdr = renderer.targets.hdr.texture.clone();
    let shadow = renderer.shadow_atlas.texture.clone();
    for settings in [Settings { cascades: 1, ..initial }, Settings { lamp_distance: 30.0, ..initial }, initial] {
        assert!(renderer.change_settings(settings).is_none());
        renderer.render_image(&frame(&[])).expect("draws updated quality flags");
        assert_eq!(renderer.targets.hdr.texture, hdr, "quality flags must keep the HDR target");
        assert_eq!(renderer.shadow_atlas.texture, shadow, "cascade count must keep the shadow atlas");
    }
    let before = renderer.submitted_frames();
    renderer.draw(&frame(&[])).expect("draws warmup");
    assert_eq!(renderer.submitted_frames(), before + 1);
    assert!(renderer.take_errors().is_empty());
}

/// A real-time renderer built with every optional feature off holds none of their pipelines,
/// targets or passes; switching them all on builds them, and off again returns to the same
/// footprint.
#[test]
fn features_switched_off_cost_nothing() {
    let gpu = match pollster::block_on(Gpu::headless(64, 64)) {
        Ok(gpu) => gpu,
        Err(error) => return eprintln!("skipped: {error}"),
    };
    let cheap = all_off(Settings { image_samples: 1, ..Settings::default() });
    // An image renderer (all a test can open) keeps what its stills need whatever the settings:
    // the prepass (depth of field reads it), the accumulation and its copies, the upscale and the
    // sharpen (a still under a render scale is upscaled). Everything else is
    // as a real-time renderer has it, and frames (not stills) are drawn.
    let mut renderer = pollster::block_on(Renderer::new_prewarmed(gpu, cheap));
    assert!(renderer.baked.leaves);
    let renderer = &mut renderer;
    renderer.capture_errors();
    let check_off = |renderer: &Renderer| {
        let p = &renderer.pipelines;
        for (name, pipeline) in [
            ("box shadow", &p.box_shadow),
            ("mesh shadow", &p.mesh_shadow),
            ("model shadow", &p.model_shadow),
            ("ssao", &p.ssao),
            ("ao blur", &p.ao_blur),
            ("bloom", &p.bloom_first),
            ("bloom down", &p.bloom_down),
            ("bloom up", &p.bloom_up),
            ("strands", &p.strand_main),
            ("strand shadow", &p.strand_shadow),
            ("rain", &p.rain_main),
            ("snow", &p.snow_main),
            ("water trace", &p.water_trace),
        ] {
            assert!(pipeline.is_none(), "{name} built while off");
        }
        assert!(!p.shaders.contains_key("weather"), "the weather's shaders compiled while off");
        // Nothing bound, and no code, for what is off: the sun's shadow maps, ambient occlusion,
        // the shelter map, the marched clouds, the lens.
        let tier = renderer.tier();
        let bound = crate::pipelines::view_b_entries(tier, p.want.variant(tier));
        for binding in [2, 4, 6] {
            assert!(!bound.iter().any(|e| e.binding == binding), "binding {binding} while its feature is off");
        }
        for (label, shader) in &p.shaders {
            let code = crate::tier::module_code(tier, label, shader.variant);
            // (`SOFT_TAPS`, `REFLECT_REFINE`: the soft shadows' search and a reflection's march.)
            for name in
                ["shadow_map", "ao_map", "shelter_map", "cloud_near", "look_table", "SOFT_TAPS", "REFLECT_REFINE"]
            {
                assert!(!code.contains(name), "{label} has `{name}` while it is off");
            }
        }
        assert!(renderer.lens.is_none(), "the lens's resources while the eye does not adapt");
        assert!(renderer.screen.is_none() && renderer.targets.screen.is_none(), "the light on screen while off");
        assert!(renderer.blur.is_none() && renderer.targets.blur.is_none(), "motion blur while off");
        assert!(renderer.temporal.is_none() && renderer.targets.temporal.is_none(), "the history while off");
        assert_eq!(renderer.air.as_ref().map_or(0, |air| air.environment_levels()), 0, "the sky's map while off");
        assert!(renderer.shadow_cache.is_none() && renderer.skin.is_none(), "kept shadows or compute skinning while off");
        assert!(renderer.targets.clouds.is_none() && p.cloud_march.is_none() && p.sky_reused.is_none(), "cloud reuse while off");
        assert!(!p.shaders.contains_key(crate::clouds::MODULE), "the clouds' module while reuse is off");
        assert!(p.vfx_distort.is_none() && !p.shaders.contains_key(crate::distortion::MODULE), "distortion while off");
        assert!(renderer.targets.distortion.is_none(), "the distortions' copy of the scene while off");
        assert!(renderer.targets.half.is_none() && p.soft_half.is_none(), "half-resolution soft sprites while off");
        assert!(p.vfx_volume.is_none() && !p.shaders.contains_key(crate::volume::MODULE), "volumes while off");
        assert!(renderer.targets.volume_depth.is_none() && !renderer.volumes.made(), "the volumes' depth or noise while off");
        assert!(renderer.impostors.is_none(), "impostor bakes' resources before any bake");
        assert!(p.tags.is_none() && !p.shaders.contains_key(crate::tags::MODULE), "the tags pass while off");
        assert!(!p.shaders.contains_key(crate::tags::MODULE_MSAA), "the tags pass while off");
        assert!(renderer.targets.tags.is_none() && renderer.targets.layers.is_none(), "the tags image or layers while off");
        let t = &renderer.targets;
        assert!(t.msaa.is_none() && t.ao.is_none() && t.scaled.is_none());
        assert!(t.bloom_down.is_empty() && t.bloom_up.is_empty() && t.water.is_none());
        assert!(t.air.as_ref().is_none_or(|air| !air.has_volume()), "a light-shaft volume while off");
        assert_eq!(renderer.shadow_atlas.texture.width(), 2, "the shadow atlas is a stand-in");
        assert_eq!(renderer.shelter.texture.width(), 1, "the shelter map is a stand-in");
        assert_eq!(renderer.probe_stats().volume_bytes, 0, "the probe volume is a stand-in");
        assert!(!renderer.gpu_timed());
    };
    check_off(renderer);
    let off = renderer.footprint();
    // The first frame bakes the look table (`High`, once per grade); the next draws what every
    // frame does.
    renderer.draw(&frame(&[])).expect("draws with everything off");
    renderer.draw(&frame(&[])).expect("draws with everything off");
    assert_eq!(passes_but_the_air(renderer), ["scene", "composite"], "only the scene and its composite are drawn");

    let rich = Settings {
        weather: 1.0,
        hero_shadows: 1,
        tags: true,
        layers: true,
        temporal: true,
        motion_blur: 0.5,
        ..Settings::default()
    };
    pollster::block_on(renderer.set_settings(rich));
    // Meshes stay in the vertex format the renderer was built with.
    assert!(!renderer.settings().packed_vertices && !renderer.pipelines.want.packed, "vertices packed once built unpacked");
    renderer.draw(&frame(&[])).expect("draws with everything on");
    let on = renderer.footprint();
    assert!(on.pipelines > off.pipelines && on.target_bytes > off.target_bytes, "{on:?} vs {off:?}");
    assert!(on.bindings > off.bindings && on.shader_bytes > off.shader_bytes, "{on:?} vs {off:?}");
    assert_eq!(renderer.lens.is_some(), renderer.tier() >= Tier::High, "the lens, at `High`, while the eye adapts");
    assert!(renderer.pipelines.box_shadow.is_some() && !renderer.targets.bloom_down.is_empty());
    assert_eq!(renderer.probe_stats().volume_bytes > 0, renderer.tier() >= Tier::High, "the probe volume, at `High`");
    let high = renderer.tier() >= Tier::High;
    // Where light bounces the occlusion is gathered with it, and its own passes are not there.
    assert_eq!(renderer.screen.is_some() && renderer.targets.screen.is_some(), high, "the light on screen, at `High`");
    assert_eq!(renderer.pipelines.ssao.is_some() && renderer.targets.ao.is_some(), !high, "occlusion's own passes, where nothing bounces");
    assert_eq!(renderer.blur.is_some() && renderer.targets.blur.is_some(), high, "motion blur, at `High`");
    assert_eq!(renderer.air.as_ref().is_some_and(|air| air.environment_levels() > 0), high, "the sky's map, at `High`");
    assert_eq!(renderer.pipelines.vfx_distort.is_some() && renderer.targets.distortion.is_some(), high, "distortion, at `High`");
    assert_eq!(renderer.pipelines.vfx_volume.is_some() && renderer.targets.volume_depth.is_some(), high, "volumes, at `High`");
    assert_eq!(renderer.pipelines.tags.is_some() && renderer.targets.tags.is_some(), high, "the tags pass, at `High`");
    assert!(renderer.targets.layers.is_some(), "the layers, in an image renderer");

    pollster::block_on(renderer.set_settings(cheap));
    check_off(renderer);
    assert_eq!(renderer.footprint(), off, "switched off again, the renderer holds what it held");
    renderer.draw(&frame(&[])).expect("draws with everything off again");
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// The Flat path draws the scene straight into the output (no composite without a screen
/// effect), holds no float target, and compiles its own shader variants.
#[test]
fn the_flat_path_draws_straight_to_the_output() {
    let gpu = match pollster::block_on(Gpu::headless(64, 64)) {
        Ok(gpu) => gpu,
        Err(error) => return eprintln!("skipped: {error}"),
    };
    let flat = Settings { flat: true, image_samples: 1, ..all_off(Settings::default()) };
    let mut renderer = pollster::block_on(Renderer::new(gpu, flat));
    let renderer = &mut renderer;
    renderer.capture_errors();
    assert!(renderer.settings().flat && !renderer.settings().ambient_occlusion);
    assert_eq!(renderer.targets.hdr.texture.format(), IMAGE_FORMAT, "the scene is drawn in the display's format");
    for texture in &renderer.targets.textures {
        let format = texture.format();
        assert!(format == DEPTH_FORMAT || !matches!(format, wgpu::TextureFormat::Rgba16Float), "a float target: {texture:?}");
    }
    renderer.draw(&frame(&[])).expect("draws flat");
    renderer.draw(&frame(&[])).expect("draws flat");
    assert_eq!(passes_but_the_air(renderer), ["scene"], "nothing but the scene, straight to the output");
    let still = renderer.render_image(&frame(&[])).expect("a flat still");
    assert!(still.chunks(4).any(|p| p[..3] != [0, 0, 0]), "the flat still is drawn");
    // And back to the full path: its own shader variants and float storage again.
    pollster::block_on(renderer.set_settings(Settings { flat: false, ..renderer.settings() }));
    assert!(!renderer.settings().flat);
    assert_eq!(renderer.targets.hdr.texture.format(), renderer.caps.hdr);
    renderer.draw(&frame(&[])).expect("draws the full path again");
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// The weather's shelter map is held only once a frame's weather needs it: a renderer that draws
/// weather holds a single texel until rain falls, then the map at its size (drawn that very
/// frame), kept after the rain stops, and a single texel again once the settings draw no weather.
#[test]
fn the_shelter_map_is_made_when_rain_first_falls() {
    let Some(mut renderer) = renderer(32) else { return };
    let renderer = &mut renderer;
    renderer.capture_errors();
    assert!(renderer.settings().weather > 0.0, "the settings draw weather");
    let shelter = |r: &Renderer| (r.shelter.texture.width(), r.gpu_memory().part(GpuUse::Shadows).texture_bytes);
    let (clear, held) = shelter(renderer);
    assert_eq!(clear, 1, "no weather yet: a stand-in");
    renderer.draw(&frame(&[])).expect("draws a clear sky");
    assert_eq!(shelter(renderer), (1, held), "a clear sky makes no shelter map");
    let rain = Frame { weather: Weather { rain: 0.6, ..Weather::NONE }, ..frame(&[]) };
    renderer.draw(&rain).expect("draws the rain");
    let (size, with) = shelter(renderer);
    assert_eq!(size, 1024.min(renderer.max_dimension), "made at its size when rain first falls");
    assert_eq!(with - held, size as u64 * size as u64 * 4 - 4, "its bytes, and the stand-in's gone");
    assert!(renderer.frame_stats().passes.iter().any(|p| p.pass == "shelter"), "drawn the frame it was made");
    renderer.draw(&frame(&[])).expect("draws a clear sky again");
    assert_eq!(shelter(renderer), (size, with), "kept once made");
    pollster::block_on(renderer.set_settings(Settings { weather: 0.0, ..renderer.settings() }));
    assert_eq!(shelter(renderer).0, 1, "no weather drawn: a stand-in again");
    pollster::block_on(renderer.set_settings(Settings { weather: 1.0, ..renderer.settings() }));
    assert_eq!(shelter(renderer).0, size, "drawn again: at its size, the weather having needed it");
    renderer.draw(&rain).expect("draws the rain again");
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// Settings given at construction are what the renderer is built for: no rebuild follows.
#[test]
fn settings_at_construction_build_once() {
    let Some(mut renderer) = renderer(32) else { return };
    let renderer = &mut renderer;
    let settings = renderer.settings();
    assert!(renderer.change_settings(settings).is_none(), "the settings built with need no build");
    let flipped = Settings { msaa: !settings.msaa, ..settings };
    if let Some(build) = renderer.change_settings(flipped) {
        let before = renderer.pipelines.shaders.clone();
        let shadow = renderer.pipelines.box_shadow.clone();
        renderer.install_pipelines(pollster::block_on(build.build()));
        assert_eq!(renderer.settings().msaa, flipped.msaa);
        // What reads the scene's depth as it is sampled has a module for each (the distortions',
        // the half-resolution sprites'): swapped for its counterpart, every other kept.
        let sampled = [
            (crate::distortion::MODULE_MSAA, crate::distortion::MODULE),
            (crate::soft_half::MODULE_MSAA, crate::soft_half::MODULE),
        ];
        for (label, module) in &before {
            match sampled.iter().find(|(a, b)| a == label || b == label) {
                Some(&(a, b)) => {
                    let other = if *label == a { b } else { a };
                    assert!(renderer.pipelines.shaders.contains_key(other), "{label} swapped for {other}");
                }
                None => {
                    assert_eq!(
                        renderer.pipelines.shaders.get(label),
                        Some(module),
                        "{label} recompiled for multisampling"
                    )
                }
            }
        }
        assert_eq!(renderer.pipelines.box_shadow, shadow, "a shadow pipeline does not depend on multisampling");
    }
}

#[test]
fn preview_upgrades_to_world_without_rebuilding_character_pipelines() {
    let mut renderer = pollster::block_on(async {
        Renderer::new_preview(
            Gpu::headless_on(32, 32, HeadlessBackend::Wgpu).await.expect("preview GPU"),
            Settings::default(),
        )
        .await
    });
    let renderer = &mut renderer;
    renderer.capture_errors();
    let model = renderer.pipelines.model_main.clone();
    let hair = renderer.pipelines.hair_main.clone();
    assert!(model.get().is_some() && hair.get().is_some(), "preview prewarms both character pipelines");
    assert!(!renderer.world_ready());
    assert!(renderer.pipelines.built_main.is_none());
    assert!(!renderer.pipelines.shaders.contains_key("weather"));
    renderer.draw(&frame(&[])).expect("preview frame");
    let build = renderer.prepare_world().expect("world preparation");
    renderer.draw(&frame(&[])).expect("preview keeps drawing during preparation");
    renderer.install_pipelines(pollster::block_on(build.build()));
    // The essential passes first: the world is drawn, without what its first frame can do without.
    assert!(renderer.world_ready() && !renderer.world_whole());
    assert!(renderer.pipelines.built_main.is_some());
    assert_eq!(renderer.pipelines.model_main, model);
    assert_eq!(renderer.pipelines.hair_main, hair);
    assert!(renderer.pipelines.rain_main.is_none() && renderer.pipelines.guide_main.is_none());
    assert!(!renderer.pipelines.shaders.contains_key("weather"));
    renderer.draw(&frame(&[])).expect("world frame without the rest of its passes");
    let essential = renderer.pipelines.built_main.clone();
    let build = renderer.prepare_world().expect("the rest of the world's passes");
    assert!(renderer.prepare_world().is_none(), "one build of them at a time");
    renderer.install_pipelines(pollster::block_on(build.build()));
    assert!(renderer.world_whole());
    assert_eq!(renderer.pipelines.built_main, essential, "the essential passes are kept");
    assert!(renderer.pipelines.rain_main.is_some() && renderer.pipelines.guide_main.is_some());
    assert!(renderer.pipelines.shaders.contains_key("weather"));
    assert!(renderer.prepare_world().is_none());
    renderer.draw(&frame(&[])).expect("world frame");
    let settings = renderer.settings();
    pollster::block_on(renderer.set_settings(Settings { msaa: !settings.msaa, ..settings }));
    pollster::block_on(renderer.set_settings(settings));
    assert!(renderer.world_whole(), "cached quality settings must preserve world passes");
    renderer.draw(&frame(&[])).expect("world frame after quality change");
    renderer.finish().unwrap();
    assert!(renderer.take_errors().is_empty());
}

/// A plain scene should only pay for its material and composite, including when
/// the same scene is drawn again. A gradient then needs just the sky in addition.
#[test]
fn first_draw_compiles_only_bound_pipelines() {
    let settings = all_off(Settings { image_samples: 1, lights: 0, ..Settings::default() });
    let Ok(mut r) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return };
    r.capture_errors();
    assert_eq!(r.footprint().pipelines, 0);
    assert!(r.shader_bytes().is_empty());
    let mesh = cube_mesh(&mut r, Shading::Plain);
    let instances = [placed(0.0, 1.0, 0.0)];
    let meshes = [MeshBatch::Transient { mesh, instances: &instances }];
    let mut scene = Frame { meshes: &meshes, lighting: Lighting::studio(), ..frame(&[]) };
    let sky = &mut scene.lighting.sky;
    sky.zenith = [0.25, 0.5, 1.0];
    sky.ground = sky.zenith;
    sky.horizon = sky.zenith;
    r.draw(&scene).unwrap();
    let first = r.footprint();
    assert_eq!((first.pipelines, first.shader_modules), (2, 2), "{:?}", r.shader_bytes());
    assert!(r.pipelines.sky_clear.get().is_none());
    assert!(r.pipelines.mesh_clear.get().is_some());
    assert!(!r.baked.leaves);
    let original = r.read_image().unwrap();
    let mesh = r.pipelines.mesh_clear.clone();
    r.draw(&scene).unwrap();
    assert_eq!(first, r.footprint());
    assert_eq!(mesh, r.pipelines.mesh_clear);
    scene.lighting.sky.zenith = [1.0, 0.0, 0.0];
    r.draw(&scene).unwrap();
    assert!(r.pipelines.sky_clear.get().is_some());
    assert_eq!(r.footprint().pipelines, first.pipelines + 1);
    assert_ne!(original, r.read_image().unwrap());
    scene.lighting.sky.zenith = scene.lighting.sky.horizon;
    r.draw(&scene).unwrap();
    assert_eq!(original, r.read_image().unwrap());
    // Rebuilding with local lighting available must not reuse the directional-only
    // shader. With no lights in this frame, the result must still be identical.
    assert!(r.shader_bytes().iter().any(|&(label, _)| label == "mesh directional clear"));
    let composite = r.pipelines.composite[&r.format].still.clone();
    pollster::block_on(r.set_settings(Settings { lights: 4, ..settings }));
    assert_ne!(mesh, r.pipelines.mesh_clear);
    assert!(r.pipelines.mesh_clear.get().is_none());
    assert_eq!(composite, r.pipelines.composite[&r.format].still);
    r.draw(&scene).unwrap();
    assert!(r.shader_bytes().iter().any(|&(label, _)| label == "mesh plain"));
    assert_eq!(original, r.read_image().unwrap());
    // The empty-grid shortcut must clear a previously lit frame and allow the
    // exact same light to return with no other changes to the scene. Below `High` there is no
    // grid, and a light fades in over time (lights.rs `Steady`).
    if r.tier() < Tier::High {
        return;
    }
    let lights = [PointLight { position: [0.0, 1.0, 2.0], radius: 5.0, color: [1.0, 0.1, 0.0], intensity: 10.0 }];
    scene.effects.lights = &lights;
    r.draw(&scene).unwrap();
    let lit = r.read_image().unwrap();
    assert_ne!(original, lit);
    scene.effects.lights = &[];
    r.draw(&scene).unwrap();
    assert_eq!(original, r.read_image().unwrap());
    scene.effects.lights = &lights;
    r.draw(&scene).unwrap();
    assert_eq!(lit, r.read_image().unwrap());
    assert!(r.take_errors().is_empty());
}

#[test]
fn directional_clear_matches_general_lighting_after_layout_changes() {
    let settings = Settings {
        packed_vertices: true,
        ..all_off(Settings { image_samples: 1, lights: 0, shadow_resolution: 64, ..Settings::default() })
    };
    let Ok(mut r) = pollster::block_on(Renderer::headless(96, 64, settings)) else { return };
    r.capture_errors();
    let mesh = cube_mesh(&mut r, Shading::Plain);
    let glossy = |x| {
        let mut instance = placed(x, 1.0, 0.0);
        instance.color[3] = 0.9;
        instance
    };
    let set = r.upload_mesh_instances(mesh, &[glossy(-1.5), glossy(1.5)]);
    let instances = [glossy(0.0)];
    let meshes = [MeshBatch::Retained(set), MeshBatch::Transient { mesh, instances: &instances }];
    let mut scene = Frame { meshes: &meshes, lighting: Lighting::studio(), ..frame(&[]) };
    // Keep the fill lights and gradient reflections, but leave the sun off so
    // toggling shadow bindings must preserve the frame and the clear pass.
    scene.lighting.sun.intensity = 0.0;
    r.draw(&scene).unwrap();
    let original = r.read_image().unwrap();
    let instanced = r.pipelines.mesh_clear.clone();
    let merged = r.pipelines.merged_clear.clone();
    assert!(instanced.get().is_some() && merged.get().is_some());
    pollster::block_on(r.set_settings(Settings { shadows: true, ..settings }));
    assert_ne!(instanced, r.pipelines.mesh_clear);
    assert_ne!(merged, r.pipelines.merged_clear);
    r.draw(&scene).unwrap();
    assert_eq!(original, r.read_image().unwrap());
    pollster::block_on(r.set_settings(Settings { lights: 4, ..settings }));
    r.draw(&scene).unwrap();
    assert_eq!(original, r.read_image().unwrap());
    assert!(r.take_errors().is_empty());
}

#[test]
fn selective_prewarm_reuses_the_live_mesh_pipelines() {
    let settings = all_off(Settings { image_samples: 1, lights: 0, ..Settings::default() });
    let Ok(mut r) = pollster::block_on(Renderer::headless(64, 64, settings)) else { return };
    r.capture_errors();
    // Load the sky and composite. No material has been drawn yet.
    let scene = frame(&[]);
    r.draw(&scene).unwrap();
    let empty = r.read_image().unwrap();
    let before = r.footprint();
    pollster::block_on(r.prewarm_mesh_shadings(&[]));
    assert_eq!(before, r.footprint());
    pollster::block_on(r.prewarm_mesh_shadings(&[Shading::Bark, Shading::Bark]));
    let warm = r.footprint();
    assert!(warm.pipelines > before.pipelines);
    assert!(r.pipelines.bark_main.as_ref().unwrap().get().is_some());
    assert!(r.pipelines.mesh_clear.get().is_none());
    assert!(r.pipelines.foliage_main.as_ref().unwrap().get().is_none());
    assert!(!r.baked.leaves);
    let mesh = cube_mesh(&mut r, Shading::Bark);
    let instances = [placed(0.0, 1.0, 0.0)];
    let meshes = [MeshBatch::Transient { mesh, instances: &instances }];
    r.draw(&Frame { meshes: &meshes, ..scene }).unwrap();
    assert_ne!(empty, r.read_image().unwrap());
    assert_eq!(warm, r.footprint());
    pollster::block_on(r.prewarm_mesh_shadings(&[Shading::Bark]));
    assert_eq!(warm, r.footprint());
    pollster::block_on(r.prewarm_mesh_shadings(&[Shading::Foliage]));
    assert!(r.baked.leaves);
    let depth = r.view_a.clone();
    cube_mesh(&mut r, Shading::Foliage);
    assert_eq!(depth, r.view_a);
    assert!(r.take_errors().is_empty());
}
