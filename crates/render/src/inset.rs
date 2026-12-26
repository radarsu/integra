//! Insets: a second, small picture the renderer draws besides its own, onto a canvas of its own
//! (a page's element: a figure standing on a sheet of the page) or, for tools and tests, into an
//! image ([`Renderer::inset`], [`Renderer::inset_image`]).
//!
//! **One renderer, two pictures.** An inset shares everything the renderer has uploaded and
//! built (models, their textures, pipelines, the device) and draws what a [`Frame`] hands it as
//! the renderer's own picture is drawn. What a picture keeps from one frame to the next is its
//! own: an inset has its own targets at its own size, its own sun's shadow atlas (one small
//! cascade: it shows one figure up close), and its own empty sets of what only the world has
//! (static meshes and retained box sets, local lights, probes, decals, a sky panorama) with their
//! histories (culling, held cascades, the eye's adaptation, the scene kept for reuse). While an inset is
//! drawn, those are exchanged with the renderer's ([`Renderer::render_inset`]), so drawing it
//! between two of the renderer's own frames changes nothing the next of them draws.
//!
//! **Transparent where nothing is drawn.** An inset's scene is cleared to nothing and draws no
//! sky, and its picture keeps the scene's cover as alpha, premultiplied (what a page composites:
//! the page shows through around what is drawn, and softly through its antialiased edges). Hair
//! drawn with alpha to coverage lays its alpha over what a sample held (`pipelines`), so a lock
//! over the face covers as the face does. Bloom, the vignette and the screen's effects are not
//! the frame's to ask of an inset: it draws none ([`inset_settings`] and what its frame asks).
//!
//! **On a page** an inset's canvas is a surface of the renderer's own device: on WebGPU a canvas
//! context configured with it, premultiplied; on WebGL2 (integra-webgl: one context can draw on
//! one canvas only) drawn on the context's own canvas and copied onto the inset's
//! (integra-webgl's `surface`). Draw an inset after the renderer's own frame or before it, in the
//! same animation frame or another.

use super::*;

/// A side of an inset's shadow tile at most, texels (`Settings::shadow_resolution`): one cascade
/// round a figure a few metres away.
const INSET_SHADOW_TILE: u32 = 1024;

/// A second picture the renderer draws (see the module documentation). Made by
/// [`Renderer::inset`] (a canvas) or [`Renderer::inset_image`]; drawn with
/// [`Renderer::render_inset`]; let go with [`Renderer::release_inset`], which frees what it holds
/// on the GPU there and then.
pub struct Inset {
    /// The renderer it belongs to (`Renderer::id`).
    renderer: u64,
    targets: Targets,
    own: Own,
    /// What its targets were made for: the settings drawn with, and the renderer's pipelines (the
    /// scene's bindings follow their variant, and its format the Flat path). Made anew when
    /// either changes.
    made: Option<(Settings, Want)>,
}

/// What a picture keeps of its own besides its targets: the renderer's, or an inset's while the
/// renderer draws its own picture.
struct Own {
    output: Output,
    width: u32,
    height: u32,
    settings: Settings,
    scene_key: Option<(SceneKey, u32)>,
    shadow_atlas: Tex,
    shadow_cache: Option<shadow_cache::ShadowCache>,
    held_cascades: shadow::Held,
    meshes: StaticMeshes,
    box_sets: box_sets::BoxSets,
    local: lights::Local,
    indirect: indirect::Indirect,
    decals: decals::Decals,
    decal_buffer: Option<UniformBuffer>,
    sky_harmonics: lighting::SkyHarmonics,
    carried: carried::Carried,
    /// The world's sky ([`Renderer::set_sky_panorama`]) is no light of an inset's: it has none.
    panorama: Option<panorama::Panorama>,
    lens: Option<post::LensGpu>,
    profiler: timing::Profiler,
    glancer: Option<glance::Glancer>,
    submitted_frames: u64,
    transparent: bool,
}

/// The settings an inset is drawn at, from the renderer's `settings`: its own shadow atlas of one
/// small cascade, held by nothing; nothing that only the world uses (probes, hero shadows,
/// occlusion culling, reflections, the clouds carried over, temporal anti-aliasing); no bloom
/// (around what is drawn is the page); drawn at its own size, untimed.
pub(crate) fn inset_settings(settings: &Settings) -> Settings {
    Settings {
        shadow_resolution: settings.shadow_resolution.min(INSET_SHADOW_TILE),
        cascades: 1,
        shadow_cache: false,
        shadow_stagger: false,
        occlusion_culling: false,
        probes: false,
        hero_shadows: 0,
        reflections: Reflections::Off,
        cloud_reuse: false,
        // No history: an inset is drawn when its page asks, not frame after frame.
        temporal: false,
        motion_blur: 0.0,
        // Nor a last frame to reflect and gather light from, nor a sky of the world's to reflect.
        bounce: ScreenDetail::Off,
        surface_reflections: ScreenDetail::Off,
        environment: false,
        bloom: false,
        render_scale: 1.0,
        gpu_timing: false,
        // Tooling of the renderer's own picture (tags.rs, layers.rs).
        tags: false,
        layers: false,
        ..*settings
    }
}

impl Renderer {
    /// An inset drawn onto `target` (on the web, a `<canvas>` of the page), `width × height`
    /// physical pixels: a surface of this renderer's device, in its format, composited
    /// premultiplied.
    pub fn inset(
        &mut self,
        target: wgpu::SurfaceTarget<'static>,
        width: u32,
        height: u32,
    ) -> Result<Inset, RenderError> {
        let surface = self.instance.create_surface(target).map_err(|e| RenderError::Surface(e.to_string()))?;
        let capabilities = surface.get_capabilities(&self.adapter);
        if !capabilities.formats.contains(&self.format) {
            return Err(RenderError::Surface(format!("an inset cannot be drawn in {:?}", self.format)));
        }
        // The browser's backends composite a canvas premultiplied whatever they report: WebGPU's
        // canvas configuration takes it, integra-webgl's insets copy their pictures.
        let premultiplied =
            cfg!(target_arch = "wasm32") || capabilities.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied);
        if !premultiplied {
            return Err(RenderError::Surface("the surface cannot be composited with transparency".into()));
        }
        let (width, height) = (width.clamp(1, self.max_dimension), height.clamp(1, self.max_dimension));
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: self.format,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            view_formats: self.srgb_view.into_iter().collect(),
            ..surface
                .get_default_config(&self.adapter, width, height)
                .ok_or_else(|| RenderError::Surface("the adapter cannot present to the inset's canvas".into()))?
        };
        surface.configure(&self.device, &config);
        Ok(self.make_inset(Output::Surface { surface, config }, width, height))
    }

    /// An inset drawn into an image of `width × height`, read back with
    /// [`Renderer::read_inset`] (tools and tests). Its pixels are RGBA8, sRGB, premultiplied.
    pub fn inset_image(&mut self, width: u32, height: u32) -> Inset {
        let (width, height) = (width.clamp(1, self.max_dimension), height.clamp(1, self.max_dimension));
        let texture = create_image(&self.device, width, height);
        self.make_inset(Output::Image { texture }, width, height)
    }

    fn make_inset(&mut self, output: Output, width: u32, height: u32) -> Inset {
        let settings = inset_settings(&self.settings);
        let high = self.caps.tier >= Tier::High;
        let own = Own {
            output,
            width,
            height,
            settings,
            scene_key: None,
            shadow_atlas: create_shadow_atlas(&self.device, shadow_atlas_tile(&settings)),
            shadow_cache: None,
            held_cascades: shadow::Held::default(),
            meshes: StaticMeshes::new(
                &self.device,
                self.caps.tier,
                settings.packed_vertices,
                self.pipeline_cache.clone(),
            ),
            box_sets: box_sets::BoxSets::default(),
            local: lights::Local::new(&self.device, high, false),
            indirect: indirect::Indirect::new(&self.device, high, false),
            decals: decals::Decals::new(),
            decal_buffer: high.then(|| UniformBuffer::new(&self.device, "inset decals", decals::BLOCK_BYTES)),
            sky_harmonics: lighting::SkyHarmonics::default(),
            carried: carried::Carried::default(),
            panorama: None,
            lens: None,
            profiler: timing::Profiler::new(&self.device, &self.queue, self.caps.tier, false),
            glancer: None,
            submitted_frames: 0,
            transparent: true,
        };
        let mut own = own;
        // Its targets are made from its own (its size, settings, shadow atlas, lights, probes and
        // decals), taken in for the while.
        self.exchange_own(&mut own);
        let targets = self.new_targets();
        self.exchange_own(&mut own);
        Inset { renderer: self.id, targets, own, made: Some((settings, self.pipelines.want)) }
    }

    /// Match `inset` to a new size in physical pixels.
    pub fn resize_inset(&mut self, inset: &mut Inset, width: u32, height: u32) {
        let (width, height) = (width.clamp(1, self.max_dimension), height.clamp(1, self.max_dimension));
        let own = &mut inset.own;
        if (width, height) == (own.width, own.height) || inset.renderer != self.id {
            return;
        }
        (own.width, own.height) = (width, height);
        match &mut own.output {
            Output::Surface { surface, config } => {
                config.width = width;
                config.height = height;
                surface.configure(&self.device, config);
            }
            Output::Image { texture } => {
                std::mem::replace(texture, create_image(&self.device, width, height)).destroy()
            }
        }
        inset.made = None;
    }

    /// The size `inset` is drawn at, physical pixels.
    pub fn inset_size(&self, inset: &Inset) -> (u32, u32) {
        (inset.own.width, inset.own.height)
    }

    /// Draw `frame` as `inset`'s picture (see the module documentation): onto its canvas, or into
    /// its image. An inset of another renderer (one lost since) is the wrong target.
    pub fn render_inset(&mut self, inset: &mut Inset, frame: &Frame) -> Result<(), RenderError> {
        if inset.renderer != self.id {
            return Err(RenderError::WrongTarget);
        }
        self.enter(inset);
        let result = self.render(frame);
        self.exchange(inset);
        result
    }

    /// Read back what `inset`'s image holds now: RGBA8, sRGB, premultiplied, rows top to bottom.
    pub fn read_inset(&mut self, inset: &mut Inset) -> Result<Vec<u8>, RenderError> {
        if inset.renderer != self.id {
            return Err(RenderError::WrongTarget);
        }
        self.exchange(inset);
        let result = self.read_image();
        self.exchange(inset);
        result
    }

    /// Let go of `inset`, freeing what it holds on the GPU (gpu.rs, *What is let go is
    /// destroyed*).
    pub fn release_inset(&mut self, inset: Inset) {
        let Inset { targets, own, .. } = inset;
        targets.destroy();
        own.shadow_atlas.texture.destroy();
        if let Output::Image { texture } = &own.output {
            texture.destroy();
        }
    }

    /// Take `inset`'s own in place of the renderer's, its targets (and shadow atlas, and lens)
    /// made anew first where the renderer's settings or pipelines changed since they were made.
    fn enter(&mut self, inset: &mut Inset) {
        let settings = inset_settings(&self.settings);
        let want = self.pipelines.want;
        self.exchange(inset);
        if inset.made != Some((settings, want)) {
            if shadow_atlas_tile(&self.settings) != shadow_atlas_tile(&settings) {
                let atlas = create_shadow_atlas(&self.device, shadow_atlas_tile(&settings));
                std::mem::replace(&mut self.shadow_atlas, atlas).texture.destroy();
            }
            self.settings = settings;
            self.held_cascades.clear();
            self.rebuild_targets();
            inset.made = Some((settings, want));
        }
        // The lens's resources live while the post module reads them, as the renderer's own do.
        let lens = self.pipelines.post_module.variant.lens;
        if lens != self.lens.is_some() {
            self.lens = self.layouts.lens.as_ref().filter(|_| lens).map(|layout| {
                let mut gpu = post::LensGpu::new(&self.device, &self.queue, layout, self.pipeline_cache.clone(), false);
                gpu.bind(&self.device, &self.targets.metered());
                gpu
            });
        }
    }

    /// Exchange what a picture keeps of its own between the renderer and `inset`.
    fn exchange(&mut self, inset: &mut Inset) {
        std::mem::swap(&mut self.targets, &mut inset.targets);
        self.exchange_own(&mut inset.own);
    }

    /// [`Renderer::exchange`] but for the targets.
    fn exchange_own(&mut self, own: &mut Own) {
        use std::mem::swap;
        swap(&mut self.output, &mut own.output);
        swap(&mut self.width, &mut own.width);
        swap(&mut self.height, &mut own.height);
        swap(&mut self.settings, &mut own.settings);
        swap(&mut self.scene_key, &mut own.scene_key);
        swap(&mut self.shadow_atlas, &mut own.shadow_atlas);
        swap(&mut self.shadow_cache, &mut own.shadow_cache);
        swap(&mut self.held_cascades, &mut own.held_cascades);
        swap(&mut self.meshes, &mut own.meshes);
        swap(&mut self.box_sets, &mut own.box_sets);
        swap(&mut self.local, &mut own.local);
        swap(&mut self.indirect, &mut own.indirect);
        swap(&mut self.decals, &mut own.decals);
        swap(&mut self.decal_buffer, &mut own.decal_buffer);
        swap(&mut self.sky_harmonics, &mut own.sky_harmonics);
        swap(&mut self.carried, &mut own.carried);
        if let Some(tables) = &mut self.air {
            swap(&mut tables.panorama, &mut own.panorama);
        }
        swap(&mut self.lens, &mut own.lens);
        swap(&mut self.profiler, &mut own.profiler);
        swap(&mut self.glancer, &mut own.glancer);
        swap(&mut self.submitted_frames, &mut own.submitted_frames);
        swap(&mut self.transparent, &mut own.transparent);
    }
}
