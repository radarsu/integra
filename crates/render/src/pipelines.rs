//! Bind group layouts and render pipelines: what the settings want built (`Want`), the cache keyed
//! by what a pipeline is made of, and every pipeline the renderer draws with.

use super::*;

mod create;
mod deferred;
mod layouts;
mod spec;
pub(crate) use deferred::{ComputePipeline, Deferred, RenderPipeline};

pub(crate) use create::create_pipelines;
pub(crate) use layouts::{
    create_layouts, same_bindings, sampler_entry, texture_entry, uniform_entry, view_b_entries, view_b_layout, view_entry,
};
#[cfg(test)]
pub(crate) use layouts::scan_entries;
pub(crate) use spec::{DepthTest, PipelineSpec, Target, compute_pipeline, fullscreen_pipeline, pipeline};

/// What the adapter can do, decided once.
#[derive(Clone, Copy)]
pub(crate) struct Capabilities {
    /// The feature level every pass and shader is built for (see [`Tier`]).
    pub(crate) tier: Tier,
    /// Scene colour: float where renderable, else 8-bit.
    pub(crate) hdr: wgpu::TextureFormat,
    /// Whether float targets work (ambient occlusion, bloom, image accumulation).
    pub(crate) float: bool,
    /// Whether 4× MSAA works on the scene target and depth.
    pub(crate) msaa4: bool,
}

#[derive(Clone)]
pub(crate) struct Layouts {
    pub(crate) view_a: wgpu::BindGroupLayout,
    pub(crate) draw: wgpu::BindGroupLayout,
    /// `High`: a model draw's group with its skinned vertices (skinning.rs), the model pipelines'
    /// group 1 while models are skinned in a compute pass.
    pub(crate) draw_skinned: Option<wgpu::BindGroupLayout>,
    pub(crate) model_textures: wgpu::BindGroupLayout,
    pub(crate) post: wgpu::BindGroupLayout,
    /// `High`: the lens (`post`), the post module's group 1 while its variant has the lens.
    pub(crate) lens: Option<wgpu::BindGroupLayout>,
    pub(crate) blades: wgpu::BindGroupLayout,
    /// `High`: the water's group 1 (`water`).
    pub(crate) water: Option<wgpu::BindGroupLayout>,
    /// An impostor's atlas (impostor.rs), the impostor pipelines' group 1.
    pub(crate) impostor: wgpu::BindGroupLayout,
    /// `High`: what was baked of the map's ground (ground_cache.rs), the ground pipeline's group 1.
    pub(crate) land: Option<wgpu::BindGroupLayout>,
    /// A textured mesh's surface maps (`scenery.rs`), the textured pipelines' group 1.
    pub(crate) textured: wgpu::BindGroupLayout,
    /// A layered mesh's: its maps, then its overlay's (`scenery.rs`), the layered pipelines'
    /// group 1.
    pub(crate) layered: wgpu::BindGroupLayout,
    /// `High`: the clouds' half-resolution target, what was marched for it and its schedule
    /// (clouds.rs), the cloud pipelines' group 1; and the march's own.
    pub(crate) clouds: Option<[wgpu::BindGroupLayout; 2]>,
    /// The VFX library and tables (vfx.rs), the VFX pipelines' group 1.
    pub(crate) vfx: wgpu::BindGroupLayout,
    /// The trails' looks (trails.rs), the trail pipelines' group 1.
    pub(crate) trails: wgpu::BindGroupLayout,
    /// `High`: the scene's depth the distortions test against and what laying their pushes over
    /// the scene reads (distortion.rs), their group 2.
    pub(crate) distortion: Option<std::sync::Arc<crate::distortion::DistortionLayouts>>,
    /// The soft sprites at half resolution (soft_half.rs): their depth's and composite's groups.
    pub(crate) soft_half: std::sync::Arc<crate::soft_half::SoftHalfLayouts>,
    /// `High`: the volumes' noise and records (their group 2) and the depth they stop at (their
    /// group 3): volume.rs.
    pub(crate) volumes: Option<std::sync::Arc<crate::volume::VolumeLayouts>>,
    /// `High`: the scene's depth as the tags pass reads it (tags.rs), its group 3.
    pub(crate) tags: Option<std::sync::Arc<crate::tags::TagLayouts>>,
    /// `High`: what the VFX's compute passes bind ([`VfxCompute`]).
    pub(crate) vfx_compute: Option<VfxComputeLayouts>,
}

/// What the VFX's compute passes bind: the emitters' expansion (vfx_emit.rs), and what the
/// simulation's step and draw both do, the step's counters and the looks its draw reads (vfx_sim.rs).
#[derive(Clone)]
pub(crate) struct VfxComputeLayouts {
    pub(crate) emit: wgpu::BindGroupLayout,
    pub(crate) sim: wgpu::BindGroupLayout,
    pub(crate) counters: wgpu::BindGroupLayout,
    pub(crate) looks: wgpu::BindGroupLayout,
}

/// The VFX's compute passes (`High`, [`Settings::vfx_compute`]): the flipbook emitters expanded
/// (vfx_emit.rs), the simulated particles stepped and drawn (vfx_sim.rs), with the layouts their
/// groups are made for. Preview and prewarmed renderers compile them with the world's
/// other passes. Direct construction defers them until first dispatch.
#[derive(Clone)]
pub(crate) struct VfxCompute {
    pub(crate) emit: ComputePipeline,
    pub(crate) step: ComputePipeline,
    pub(crate) draw: ComputePipeline,
    pub(crate) layouts: VfxComputeLayouts,
}

#[derive(Clone)]
pub(crate) struct Pipelines {
    /// What they were built for.
    pub(crate) want: Want,
    pub(crate) prewarm: bool,
    /// Every pipeline below by what it is, for the next build to reuse.
    pub(crate) cache: PipelineCache,
    /// Every shader module by label, each as its variant has it.
    pub(crate) shaders: HashMap<&'static str, Shader>,
    /// The scene's group 0 as the variant binds it (`view_b_layout`): what the scene modules,
    /// the targets' `view_b` and an impostor bake's view are made for.
    pub(crate) view_b: wgpu::BindGroupLayout,
    pub(crate) merged_main: RenderPipeline,
    pub(crate) merged_clear: RenderPipeline,
    pub(crate) merged_ground: Option<RenderPipeline>,
    /// With [`Settings::depth_first`]: the ground's and the foliage's depth alone, drawn first in
    /// the scene pass (`Pass::DepthFirst`), so their shading (drawn over it at equal depth) and
    /// whatever they hide are shaded nowhere they are hidden.
    pub(crate) merged_ground_depth: Option<RenderPipeline>,
    pub(crate) ground_depth: Option<RenderPipeline>,
    pub(crate) rigid_depth: Option<RenderPipeline>,
    pub(crate) rigid_shadow: Option<RenderPipeline>,
    pub(crate) foliage_depth: Option<RenderPipeline>,
    pub(crate) merged_stone: Option<RenderPipeline>,
    pub(crate) merged_pre: Option<RenderPipeline>,
    pub(crate) merged_shadow: Option<RenderPipeline>,
    pub(crate) merged_plain_pre: Option<RenderPipeline>,
    pub(crate) merged_plain_shadow: Option<RenderPipeline>,
    pub(crate) box_main: RenderPipeline,
    pub(crate) box_solid: RenderPipeline,
    /// Panes of glass (boxes of [`Pattern::Glass`](crate::Pattern::Glass)): blended over the
    /// scene after the water, leaving the depth as it is (`fs_glass`).
    pub(crate) glass_main: RenderPipeline,
    pub(crate) sphere_main: RenderPipeline,
    pub(crate) mesh_main: RenderPipeline,
    pub(crate) solid: SolidPipelines,
    /// The depth of solid scans alone, drawn first in the scene pass ([`Settings::depth_first`]).
    pub(crate) solid_depth: SolidPipelines,
    pub(crate) mesh_clear: RenderPipeline,
    pub(crate) model_main: RenderPipeline,
    pub(crate) outline: RenderPipeline,
    /// The sky with its clouds, as [`Settings::clouds`] draws them (none without clouds).
    pub(crate) sky: Option<RenderPipeline>,
    pub(crate) sky_clear: RenderPipeline,
    /// With [`Settings::cloud_reuse`] (clouds.rs): the clouds marched into their half-resolution
    /// target, and the sky drawn over what it holds.
    pub(crate) cloud_march: Option<RenderPipeline>,
    pub(crate) clouds: Option<RenderPipeline>,
    pub(crate) sky_reused: Option<RenderPipeline>,
    pub(crate) box_pre: Option<RenderPipeline>,
    pub(crate) sphere_pre: Option<RenderPipeline>,
    pub(crate) mesh_pre: Option<RenderPipeline>,
    pub(crate) model_pre: Option<RenderPipeline>,
    pub(crate) box_shadow: Option<RenderPipeline>,
    pub(crate) sphere_shadow: Option<RenderPipeline>,
    pub(crate) mesh_shadow: Option<RenderPipeline>,
    pub(crate) model_shadow: Option<RenderPipeline>,
    pub(crate) ground_main: Option<RenderPipeline>,
    pub(crate) bark_main: Option<RenderPipeline>,
    pub(crate) stone_main: Option<RenderPipeline>,
    pub(crate) built_main: Option<RenderPipeline>,
    pub(crate) built_pre: Option<RenderPipeline>,
    pub(crate) built_shadow: Option<RenderPipeline>,
    pub(crate) foliage_main: Option<RenderPipeline>,
    pub(crate) foliage_pre: Option<RenderPipeline>,
    pub(crate) foliage_shadow: Option<RenderPipeline>,
    /// Scanned surfaces with local position/UV decoding and their own maps (`scenery.rs`).
    pub(crate) textured_main: Option<RenderPipeline>,
    pub(crate) textured_pre: Option<RenderPipeline>,
    pub(crate) textured_shadow: Option<RenderPipeline>,
    /// Scans with an overlay (`Shading::Layered`, `scenery.rs`): only with [`Want::layered`].
    pub(crate) layered_main: Option<RenderPipeline>,
    pub(crate) layered_pre: Option<RenderPipeline>,
    pub(crate) layered_shadow: Option<RenderPipeline>,
    pub(crate) water_main: Option<RenderPipeline>,
    /// Waterfalls (`fs_fall`): blended after the water, from both sides.
    pub(crate) fall_main: Option<RenderPipeline>,
    /// `High`, with reflections: the water's trace (at the reflections' size), its wet band and
    /// the water over the scene's copy (`water`).
    pub(crate) water_trace: Option<RenderPipeline>,
    pub(crate) water_band: Option<RenderPipeline>,
    pub(crate) water_screen: Option<RenderPipeline>,
    /// Impostors (`High`): the scene, the prepass, the shadow maps.
    pub(crate) impostor_main: Option<RenderPipeline>,
    pub(crate) impostor_pre: Option<RenderPipeline>,
    pub(crate) impostor_shadow: Option<RenderPipeline>,
    /// The world's: per shading an impostor bake draws, its albedo and its detail pipeline
    /// (impostor.rs). None without the world's passes.
    pub(crate) impostor_bake: HashMap<Shading, [RenderPipeline; 2]>,
    /// Particles: soft sprites, blended, under the guides.
    pub(crate) particle_main: Option<RenderPipeline>,
    /// Guides: where they are in view, and (faint, hatched) where the scene hides those seen
    /// through.
    pub(crate) guide_main: Option<RenderPipeline>,
    pub(crate) guide_hidden: Option<RenderPipeline>,
    /// VFX (vfx.rs): flipbook sprites, ribbons, parametric meshes, blended with the particles.
    pub(crate) vfx_sprite_main: Option<RenderPipeline>,
    pub(crate) vfx_ribbon_main: Option<RenderPipeline>,
    pub(crate) vfx_mesh_main: Option<RenderPipeline>,
    /// With [`Settings::distortion`] (`High`, distortion.rs): distorting sprites, ribbons and
    /// meshes adding their pushes, then the pushes laid over the scene.
    pub(crate) vfx_distort: Option<[RenderPipeline; 4]>,
    /// What blades leave in the air (trails.rs), blended with the VFX; and, where distortions are
    /// drawn, their bodies' pushes.
    pub(crate) trail_main: Option<RenderPipeline>,
    pub(crate) trail_distort: Option<RenderPipeline>,
    /// With [`Settings::vfx_resolution`] at half (soft_half.rs): the half-resolution depth, the
    /// flipbook sprites drawn into their half-resolution target, and laying it back.
    pub(crate) soft_half: Option<[RenderPipeline; 3]>,
    /// With [`Settings::vfx_volumes`] (`High`, volume.rs): volumes marched into the scene, or
    /// into the half-resolution target while the heavy soft sprites are drawn there.
    pub(crate) vfx_volume: Option<RenderPipeline>,
    /// With [`Settings::tags`] (`High`, tags.rs): the tagged models, their hair cards and the
    /// tagged guides drawn into the tags image.
    pub(crate) tags: Option<crate::tags::TagPipelines>,
    /// With [`Settings::vfx_compute`] (`High`): the VFX's compute passes.
    pub(crate) vfx_compute: Option<VfxCompute>,
    /// Effects: surfaces on the ground, then particles, blended over the scene.
    pub(crate) patch_main: Option<RenderPipeline>,
    pub(crate) effect_particle_main: Option<RenderPipeline>,
    /// The weather: rain streaks and snowflakes falling around the camera, blended.
    pub(crate) rain_main: Option<RenderPipeline>,
    pub(crate) snow_main: Option<RenderPipeline>,
    pub(crate) blade_main: Option<RenderPipeline>,
    /// Hair cards: both sides, alpha to coverage (or dithered without MSAA).
    pub(crate) hair_main: RenderPipeline,
    pub(crate) hair_pre: Option<RenderPipeline>,
    pub(crate) hair_shadow: Option<RenderPipeline>,
    /// Strand hair: ribbons facing the eye, alpha to coverage (or dithered without MSAA).
    pub(crate) strand_main: Option<RenderPipeline>,
    pub(crate) strand_pre: Option<RenderPipeline>,
    pub(crate) strand_shadow: Option<RenderPipeline>,
    pub(crate) ssao: Option<RenderPipeline>,
    pub(crate) ao_blur: Option<RenderPipeline>,
    pub(crate) bloom_first: Option<RenderPipeline>,
    pub(crate) bloom_down: Option<RenderPipeline>,
    pub(crate) bloom_up: Option<RenderPipeline>,
    /// The sun shafts, dragged out of bloom's second level and laid over it.
    pub(crate) shafts: Option<[RenderPipeline; 2]>,
    pub(crate) accumulate: Option<RenderPipeline>,
    pub(crate) copy: Option<RenderPipeline>,
    /// The copy of a still into the picture a render scale upscales.
    pub(crate) copy_scaled: Option<RenderPipeline>,
    /// Depth of field (stills), into the HDR format.
    pub(crate) dof: Option<RenderPipeline>,
    /// Upscale under a render scale, into [`SCALED_FORMAT`].
    pub(crate) upscale: Option<RenderPipeline>,
    /// Final composite, per output format (the display's format is made during startup).
    pub(crate) composite: HashMap<wgpu::TextureFormat, CompositePipelines>,
    pub(crate) post_module: Shader,
    pub(crate) post_layout: wgpu::PipelineLayout,
    /// Shattered meshes (shatter.rs), with the rest of the world's passes (`Want::whole`).
    pub(crate) shatter: Option<ShatterSet>,
}

/// What draws shattered meshes (shatter.rs): the scene's by shading, the prepass's and the shadow
/// maps' for meshes and for buildings (none where that pass is not drawn).
#[derive(Clone)]
pub(crate) struct ShatterSet {
    pub(crate) plain: RenderPipeline,
    pub(crate) stone: RenderPipeline,
    pub(crate) ground: RenderPipeline,
    pub(crate) built: RenderPipeline,
    pub(crate) mesh_pre: Option<RenderPipeline>,
    pub(crate) built_pre: Option<RenderPipeline>,
    pub(crate) mesh_shadow: Option<RenderPipeline>,
    pub(crate) built_shadow: Option<RenderPipeline>,
}

/// A shader module and the variant it was assembled for (`tier::module_variant`), which tells
/// the pipelines made from it apart ([`PipelineKey`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shader {
    pub(crate) module: Deferred<(wgpu::ShaderModule, usize)>,
    /// The module it is (its label: `tier.rs`'s list), which the variant alone does not say: a
    /// module and its counterpart for a multisampled depth share a variant.
    pub(crate) source: &'static str,
    pub(crate) variant: Variant,
}

/// Pipelines for one [`Want`], built by a [`PipelineBuild`] for
/// [`Renderer::install_pipelines`].
pub struct PipelineSet {
    /// The renderer they were built for ([`Renderer::id`]): only its device can draw with them.
    pub(crate) renderer: u64,
    pub(crate) pipelines: Pipelines,
    /// What was compiled ahead for them, timed.
    pub(crate) compiles: Vec<startup::Compile>,
}

impl PipelineSet {
    /// What was compiled ahead for these pipelines (`startup::compiled_ahead`), each timed: none
    /// where nothing is compiled ahead.
    pub fn compiles(&self) -> &[startup::Compile] {
        &self.compiles
    }

    /// The shader modules already compiled for these pipelines, with their assembled WGSL
    /// sizes in label order. Does not force unused modules.
    pub fn shader_bytes(&self) -> Vec<(&'static str, usize)> {
        self.pipelines.shader_bytes()
    }
}

/// What building a [`PipelineSet`] needs, owned by it, so the build runs (yielding to the
/// browser between shaders, as startup does) while the renderer goes on drawing with the
/// pipelines it has. From [`Renderer::change_settings`].
pub struct PipelineBuild {
    pub(crate) renderer: u64,
    pub(crate) device: wgpu::Device,
    pub(crate) pipeline_cache: Option<wgpu::PipelineCache>,
    /// What its pipelines are compiled ahead on (the renderer's).
    pub(crate) ahead: Option<startup::Shared>,
    pub(crate) layouts: Layouts,
    pub(crate) caps: Capabilities,
    /// The output's format as `want` draws onto it (`Renderer::output_format`).
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) want: Want,
    pub(crate) previous: Pipelines,
}

impl PipelineBuild {
    pub async fn build(self) -> PipelineSet {
        let (pipelines, compiles) = startup::compiled_ahead(
            self.ahead.as_deref().filter(|_| self.previous.prewarm),
            async |pass| {
                create_pipelines(
                    &self.device,
                    &self.layouts,
                    self.caps,
                    self.want,
                    self.format,
                    Some(&self.previous),
                    pass,
                    self.previous.prewarm,
                    self.pipeline_cache.as_ref(),
                )
                .await
            },
            || (),
        )
        .await;
        PipelineSet { renderer: self.renderer, pipelines, compiles }
    }
}

/// Ask for the pipelines of each of `wants` in turn to be compiled ahead on `ahead`, in the
/// background (`startup::ask_ahead`): what a preview's renderer does for the world's passes, so
/// they compile while the preview draws.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn ask_ahead(
    ahead: startup::Shared,
    device: wgpu::Device,
    layouts: Layouts,
    caps: Capabilities,
    wants: Vec<Want>,
    format: wgpu::TextureFormat,
) {
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(async move {
        for want in wants {
            startup::ask_ahead(&ahead, async |pass| {
                create_pipelines(&device, &layouts, caps, want, format, None, pass, true, None).await
            })
            .await;
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (ahead, device, layouts, caps, wants, format);
}

#[derive(Clone)]
pub(crate) struct CompositePipelines {
    pub(crate) effects: RenderPipeline,
    pub(crate) still: RenderPipeline,
    /// Sharpen the upscaled picture into this format (under a render scale).
    pub(crate) sharpen: Option<RenderPipeline>,
}

/// What a set of pipelines is built for: the multisampling, the world's passes, and each optional
/// feature that is on. A feature off has no pipeline (and no shader module it alone needs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Want {
    pub(crate) world: bool,
    /// With the world's passes: all of them, else only what its first frame needs (the module
    /// documentation's *Essential first*). A pass not built yet is not drawn.
    pub(crate) whole: bool,
    pub(crate) msaa: bool,
    /// Depth-only views of the scene: the sun's cascades, the hero shadows, the shelter map.
    pub(crate) shadow: bool,
    /// Both local lights and the irradiance volume are switched off.
    pub(crate) directional_only: bool,
    /// The half-resolution prepass (ambient occlusion, contact shadows, occlusion culling, depth
    /// of field).
    pub(crate) prepass: bool,
    /// Ambient occlusion and its blur (also what contact shadows are drawn by).
    pub(crate) ao: bool,
    /// The scene reads the last frame's picture (screen_light.rs, `High`): its reflections, its
    /// bounced light.
    pub(crate) screen: bool,
    /// The occlusion and the bounced light gathered together (screen_light.rs), in occlusion.wgsl's place.
    pub(crate) bounce: bool,
    /// The sun's shadows soft with the distance to what casts them (`High`, shadows_soft.wgsl).
    pub(crate) soft_shadows: bool,
    /// What moves blurred along its way (motion_blur.rs).
    pub(crate) motion_blur: bool,
    pub(crate) bloom: bool,
    /// The sun shafts bloom spreads ([`Settings::sun_shafts`]).
    pub(crate) shafts: bool,
    /// Image renderers: the accumulation of jittered samples, their copies, depth of field.
    pub(crate) image: bool,
    /// With sharpening (or for stills): the upscale and the sharpen, drawn under a render scale.
    pub(crate) scaled: bool,
    /// The picture is sharpened on its way out ([`Settings::sharpen`]): composited display-encoded
    /// first ([`SCALED_FORMAT`]).
    pub(crate) sharpened: bool,
    pub(crate) strands: bool,
    /// Rain and snow.
    pub(crate) weather: bool,
    /// The water's trace over the scene's copy.
    pub(crate) reflections: bool,
    pub(crate) clouds: CloudDetail,
    /// The Flat path's shader variants and display-format scene ([`Settings::flat`]).
    pub(crate) flat: bool,
    /// The sun's shadow maps: bound and sampled by the scene (`shadow` also draws the
    /// shelter's and the hero shadows' depth views).
    pub(crate) sun_shadows: bool,
    /// The shelter map: bound and sampled by the scene.
    pub(crate) shelter: bool,
    /// The lens's resources (`High`): the eye adapting, the look table.
    pub(crate) lens: bool,
    pub(crate) effects: EffectDetail,
    /// Models skinned once a frame in a compute pass (`High`, skinning.rs).
    pub(crate) skin: bool,
    /// The sky's clouds marched at half resolution and carried over between frames (`High`,
    /// clouds.rs): the march and the sky drawn over its result.
    pub(crate) cloud_reuse: bool,
    /// Static meshes' vertices packed ([`Settings::packed_vertices`]): fixed for a renderer's life.
    pub(crate) packed: bool,
    /// VFX bending what is behind them (`High`, distortion.rs): their module and pipelines.
    pub(crate) distortion: bool,
    /// The heavy soft sprites at half resolution (soft_half.rs): its module and pipelines.
    pub(crate) half: bool,
    /// The VFX's volumes (`High`, volume.rs): their module and pipeline.
    pub(crate) volumes: bool,
    /// The ground's and the foliage's depth drawn first in the scene pass ([`Settings::depth_first`]).
    pub(crate) depth_first: bool,
    /// The tags pass ([`Settings::tags`], `High`, tags.rs): its module and pipelines.
    pub(crate) tags: bool,
    /// The VFX's emitters expanded and particles simulated on the GPU ([`Settings::vfx_compute`],
    /// `High`): their modules and compute pipelines.
    pub(crate) vfx_compute: bool,
    /// With the world's passes, the layered scans' (`Shading::Layered`): wanted once the renderer
    /// is given its first layered mesh (`Renderer::upload_layered_mesh`), not by any setting, so
    /// a world without one builds none of them.
    pub(crate) layered: bool,
}

impl Want {
    /// The shader variant these pipelines are made of (each module's own: `tier::module_variant`).
    pub(crate) fn variant(&self, tier: Tier) -> Variant {
        Variant {
            flat: self.flat,
            clouds: self.clouds,
            shadows: self.sun_shadows,
            soft: self.soft_shadows && tier >= Tier::High,
            ao: self.ao,
            screen: self.screen && tier >= Tier::High,
            shelter: self.shelter,
            lens: self.lens && tier >= Tier::High,
            effects: self.effects,
            skin: self.skin && tier >= Tier::High,
            packed: self.packed,
        }
    }
}

/// What tells two pipelines apart across builds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PipelineKey {
    pub(crate) label: String,
    pub(crate) vertex: String,
    pub(crate) fragment: Option<String>,
    pub(crate) samples: u32,
    pub(crate) color: Option<wgpu::TextureFormat>,
    pub(crate) depth: Option<wgpu::TextureFormat>,
    /// The module it is made from, and its variant (and so the layouts that module binds).
    pub(crate) source: &'static str,
    pub(crate) module: Variant,
}

pub(crate) type PipelineCache = HashMap<PipelineKey, RenderPipeline>;

/// Builds pipelines, taking those an earlier build made for the same key.
pub(crate) struct Builder<'a> {
    pub(crate) device: &'a wgpu::Device,
    pub(crate) pipeline_cache: Option<&'a wgpu::PipelineCache>,
    pub(crate) prewarm: bool,
    pub(crate) old: &'a PipelineCache,
    pub(crate) new: RefCell<PipelineCache>,
    /// In a build's pass that only asks for its pipelines to be compiled (`startup::compiled_ahead`).
    pub(crate) pass: Option<&'a startup::Pass<'a>>,
}

impl Builder<'_> {
    pub(crate) async fn reuse_or(
        &self,
        key: PipelineKey,
        build: impl AsyncFnOnce(&PipelineKey) -> RenderPipeline,
    ) -> RenderPipeline {
        debug_assert!(!self.new.borrow().contains_key(&key), "two pipelines named alike: {key:?}");
        let pipeline = match self.old.get(&key) {
            Some(pipeline) => pipeline.clone(),
            None => build(&key).await,
        };
        self.new.borrow_mut().insert(key, pipeline.clone());
        pipeline
    }

    pub(crate) async fn pipeline(&self, spec: PipelineSpec<'_>) -> RenderPipeline {
        let key = PipelineKey {
            label: spec.label.to_string(),
            vertex: spec.vertex.to_string(),
            fragment: spec.fragment.map(str::to_string),
            samples: spec.target.samples,
            color: spec.target.color,
            depth: spec.target.depth,
            source: spec.module.source,
            module: spec.module.variant,
        };
        self.reuse_or(key, async |key| pipeline(self, spec, key).await).await
    }

    pub(crate) async fn full(
        &self,
        layout: &wgpu::PipelineLayout,
        module: &Shader,
        fragment: &'static str,
        format: wgpu::TextureFormat,
    ) -> RenderPipeline {
        self.reuse_or(full_key(fragment, format, module), async |key| {
            let pipeline = fullscreen_pipeline(self.device, layout, module, fragment, format, self.pipeline_cache);
            pipeline.prepare(self, key).await
        })
        .await
    }
}

pub(crate) fn full_key(fragment: &str, format: wgpu::TextureFormat, module: &Shader) -> PipelineKey {
    PipelineKey {
        label: fragment.to_string(),
        vertex: "vs_full".to_string(),
        fragment: Some(fragment.to_string()),
        samples: 1,
        color: Some(format),
        depth: None,
        source: module.source,
        module: module.variant,
    }
}

/// The scene pass's pipelines for the draws that leave out no fragment (static_mesh.rs, *Solid
/// draws*), by shading: those that would otherwise discard.
#[derive(Clone, Default)]
pub(crate) struct SolidPipelines {
    pub(crate) plain: Option<RenderPipeline>,
    pub(crate) bark: Option<RenderPipeline>,
    pub(crate) stone: Option<RenderPipeline>,
    pub(crate) textured: Option<RenderPipeline>,
    pub(crate) layered: Option<RenderPipeline>,
    pub(crate) built: Option<RenderPipeline>,
}

/// Which static-mesh pipelines a pass draws with.
#[derive(Clone, Copy)]
pub(crate) enum Pass {
    Shadow,
    Prepass,
    /// What the scene pass draws first, its depth alone (`Settings::depth_first`).
    DepthFirst,
    Opaque { clear: bool },
    Blended,
}

impl Renderer {
    /// Compile the installed static mesh passes for the given materials before they enter
    /// view. Call during loading after choosing settings. This includes merged variants,
    /// depth and shadow passes when available, and the leaf bake for [`Shading::Foliage`].
    /// Repeated calls skip ready pipelines. Unrelated passes (sky, post, culling, effects)
    /// still build on demand. See [`Self::new_prewarmed`] to warm the whole renderer.
    ///
    /// Yields between builds on the web. Chromium WebGPU also waits for asynchronous
    /// pipeline compilation. This does not wait for submitted GPU work to finish.
    pub async fn prewarm_mesh_shadings(&mut self, shadings: &[Shading]) {
        if shadings.contains(&Shading::Foliage) && !self.baked.leaves {
            startup::step(|| self.ensure_leaf_cards()).await;
        }
        let mut selected = Vec::new();
        for pass in [
            Pass::Opaque { clear: true },
            Pass::Opaque { clear: false },
            Pass::Blended,
            Pass::Shadow,
            Pass::Prepass,
            Pass::DepthFirst,
        ] {
            let pipelines = self.pipelines.mesh_passes(pass);
            for &shading in shadings {
                for (merged, solid) in [(false, true), (false, false), (true, true)] {
                    if let Some(pipeline) = pipelines.of(shading, merged, solid)
                        && pipeline.get().is_none()
                        && !selected.contains(&pipeline)
                    {
                        selected.push(pipeline);
                    }
                }
            }
        }
        if selected.is_empty() {
            return;
        }
        let ahead = startup::Ahead::new(&self.device);
        let (_, compiles) = startup::compiled_ahead(
            ahead.as_deref(),
            async |pass| {
                for (key, pipeline) in &self.pipelines.cache {
                    if selected.contains(&pipeline) {
                        pipeline.warm(pass, key).await;
                    }
                }
            },
            || (),
        )
        .await;
        self.compiles.extend(compiles);
    }
}

impl Pipelines {
    /// [`PipelineSet::shader_bytes`].
    pub(crate) fn shader_bytes(&self) -> Vec<(&'static str, usize)> {
        let mut bytes: Vec<_> =
            self.shaders.iter().filter_map(|(label, shader)| Some((*label, shader.module.get()?.1))).collect();
        bytes.sort();
        bytes
    }

    /// The sky's pipeline: the clear sky's where no cloud is drawn.
    pub(crate) fn sky_for(&self, clear: bool) -> &RenderPipeline {
        match &self.sky {
            Some(sky) if !clear => sky,
            _ => &self.sky_clear,
        }
    }

    /// What draws shattered meshes in `pass`: the scene's (whatever clears it), the prepass's and
    /// the shadow maps' (none in the others, or before the world's rest is built).
    pub(crate) fn shatter_passes(&self, pass: Pass) -> crate::shatter::gpu::ShatterPipelines<'_> {
        let none = crate::shatter::gpu::ShatterPipelines { plain: None, stone: None, ground: None, built: None };
        let Some(s) = &self.shatter else { return none };
        match pass {
            Pass::Opaque { .. } => crate::shatter::gpu::ShatterPipelines {
                plain: Some(&s.plain),
                stone: Some(&s.stone),
                ground: Some(&s.ground),
                built: Some(&s.built),
            },
            Pass::Prepass => crate::shatter::gpu::ShatterPipelines {
                plain: s.mesh_pre.as_ref(),
                stone: s.mesh_pre.as_ref(),
                ground: s.mesh_pre.as_ref(),
                built: s.built_pre.as_ref(),
            },
            Pass::Shadow => crate::shatter::gpu::ShatterPipelines {
                plain: s.mesh_shadow.as_ref(),
                stone: s.mesh_shadow.as_ref(),
                ground: s.mesh_shadow.as_ref(),
                built: s.built_shadow.as_ref(),
            },
            Pass::DepthFirst | Pass::Blended => none,
        }
    }

    pub(crate) fn mesh_passes(&self, pass: Pass) -> static_mesh::PassPipelines<'_> {
        use static_mesh::PassPipelines;
        match pass {
            Pass::Shadow => PassPipelines {
                scan_group: self.want.packed,
                land_group: false,
                rigid: self.rigid_shadow.as_ref(),
                merged_plain: self.merged_plain_shadow.as_ref(),
                merged_positions: true,
                merged_ground: self.merged_shadow.as_ref(),
                merged_stone: self.merged_shadow.as_ref(),
                plain: self.mesh_shadow.as_ref(),
                ground: self.mesh_shadow.as_ref(),
                bark: self.mesh_shadow.as_ref(),
                stone: self.mesh_shadow.as_ref(),
                foliage: self.foliage_shadow.as_ref(),
                textured: self.textured_shadow.as_ref(),
                layered: self.layered_shadow.as_ref(),
                water: None,
                fall: None,
                built: self.built_shadow.as_ref(),
                impostor: self.impostor_shadow.as_ref(),
                solid: None,
            },
            Pass::Prepass => PassPipelines {
                scan_group: self.want.packed,
                land_group: false,
                rigid: None,
                merged_plain: self.merged_plain_pre.as_ref(),
                merged_positions: false,
                merged_ground: self.merged_pre.as_ref(),
                merged_stone: self.merged_pre.as_ref(),
                plain: self.mesh_pre.as_ref(),
                ground: self.mesh_pre.as_ref(),
                bark: self.mesh_pre.as_ref(),
                stone: self.mesh_pre.as_ref(),
                foliage: self.foliage_pre.as_ref(),
                textured: self.textured_pre.as_ref(),
                layered: self.layered_pre.as_ref(),
                water: None,
                fall: None,
                built: self.built_pre.as_ref(),
                impostor: self.impostor_pre.as_ref(),
                solid: None,
            },
            Pass::DepthFirst => PassPipelines {
                rigid: self.rigid_depth.as_ref(),
                merged_ground: self.merged_ground_depth.as_ref(),
                ground: self.ground_depth.as_ref(),
                foliage: self.foliage_depth.as_ref(),
                scan_group: self.want.packed,
                solid: Some(&self.solid_depth),
                ..PassPipelines::NONE
            },
            Pass::Opaque { clear } => PassPipelines {
                scan_group: true,
                land_group: true,
                rigid: None,
                merged_plain: Some(if clear { &self.merged_clear } else { &self.merged_main }),
                merged_positions: false,
                merged_ground: self.merged_ground.as_ref(),
                merged_stone: self.merged_stone.as_ref(),
                plain: Some(if clear { &self.mesh_clear } else { &self.mesh_main }),
                ground: self.ground_main.as_ref(),
                bark: self.bark_main.as_ref(),
                stone: self.stone_main.as_ref(),
                foliage: self.foliage_main.as_ref(),
                textured: self.textured_main.as_ref(),
                layered: self.layered_main.as_ref(),
                water: None,
                fall: None,
                built: self.built_main.as_ref(),
                impostor: self.impostor_main.as_ref(),
                solid: Some(&self.solid).filter(|_| !clear),
            },
            Pass::Blended => PassPipelines {
                scan_group: false,
                land_group: false,
                rigid: None,
                merged_plain: None,
                merged_positions: false,
                merged_ground: None,
                merged_stone: None,
                plain: None,
                ground: None,
                bark: None,
                stone: None,
                foliage: None,
                textured: None,
                layered: None,
                water: self.water_main.as_ref(),
                fall: self.fall_main.as_ref(),
                built: None,
                impostor: None,
                solid: None,
            },
        }
    }
}

/// Box and sphere vertices: position, normal.
pub(crate) const SHAPE_VERTEX: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];

/// [`Instance`]: centre, half extents, colour, material, pattern, pattern scale and wear,
/// weathering and seed, ground.
pub(crate) const SHAPE_INSTANCE: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
    2 => Float32x3, 3 => Float32x3, 4 => Float32x3, 5 => Float32x3, 6 => Uint32, 7 => Float32x2, 8 => Uint32x2,
    9 => Float32, 10 => Uint32x3
];

#[cfg(test)]
mod tests {
    use super::*;

    fn configured(renderer: &Renderer) -> [bool; 3] {
        let p = &renderer.pipelines;
        [p.vfx_compute.is_some(), p.shaders.contains_key("vfx emit"), p.shaders.contains_key("vfx sim")]
    }

    fn compiled(renderer: &Renderer) -> [bool; 3] {
        let compute = renderer.pipelines.vfx_compute.as_ref().unwrap();
        [compute.emit.get().is_some(), compute.step.get().is_some(), compute.draw.get().is_some()]
    }

    fn draw(renderer: &mut Renderer) {
        let camera =
            Camera { eye: [0.0, 1.0, 3.0], target: [0.0, 1.0, 0.0], fov_y: 0.8, near: 0.1, far: 50.0, up: Camera::UP };
        let frame = crate::vfx_render::frame(camera, Lighting::daylight([0.5, 0.7, 0.5]), &[], Vfx::NONE);
        renderer.render_image(&frame).expect("rendered");
    }

    /// Direct construction leaves unused VFX passes uncompiled. A preview must compile
    /// all three with the world's remaining passes, before an emitter enters play.
    #[test]
    fn the_vfx_compute_passes_are_built_with_the_world_s_rest_where_the_tier_runs_them() {
        let Some(mut renderer) = crate::vfx_render::renderer(32, |_| {}) else { return };
        if renderer.tier() < Tier::High {
            assert_eq!(configured(&renderer), [false; 3], "no compute at Fallback");
            return;
        }
        assert_eq!(configured(&renderer), [true; 3]);
        assert_eq!(compiled(&renderer), [false; 3]);
        assert_eq!(renderer.vfx.compute_made(), [false; 2], "nothing made before a frame is drawn");
        draw(&mut renderer);
        assert_eq!(compiled(&renderer), [false; 3], "no dispatch on an empty frame");
        assert_eq!(renderer.vfx.compute_made(), [true; 2], "made with the first frame, which hands over no effect");
        assert!(renderer.take_errors().is_empty(), "{:?}", renderer.take_errors());

        // Off: neither the pipelines nor their modules.
        let mut settings = renderer.settings();
        settings.vfx_compute = false;
        pollster::block_on(renderer.set_settings(settings));
        assert_eq!(configured(&renderer), [false; 3], "switched off");
        draw(&mut renderer);
        settings.vfx_compute = true;
        pollster::block_on(renderer.set_settings(settings));
        assert_eq!(configured(&renderer), [true; 3], "switched on again");

        drop(renderer);
        // A preview's renderer: none, nor with the world's essential passes; then with its rest.
        let gpu = pollster::block_on(Gpu::headless(32, 32)).expect("a second headless device");
        let mut preview = pollster::block_on(Renderer::new_preview(gpu, Settings::default()));
        assert_eq!(configured(&preview), [false; 3], "a preview draws no VFX");
        for whole in [false, true] {
            let build = preview.prepare_world().expect("the world's next passes");
            let set = pollster::block_on(build.build());
            preview.install_pipelines(set);
            assert_eq!(preview.world_whole(), whole);
            assert_eq!(configured(&preview), [whole; 3], "with the world's rest only (whole: {whole})");
        }
        assert_eq!(compiled(&preview), [true; 3], "world upgrade must prewarm compute");
        draw(&mut preview);
        assert_eq!(preview.vfx.compute_made(), [true; 2]);
    }

    /// `Fallback` (WebGL2: no compute) neither wants the VFX's compute passes nor has layouts for
    /// them, whatever the settings say.
    #[test]
    fn fallback_wants_no_vfx_compute() {
        let caps =
            Capabilities { tier: Tier::Fallback, hdr: wgpu::TextureFormat::Rgba8Unorm, float: false, msaa4: false };
        let settings = Settings { vfx_compute: true, ..Settings::default() }.clamped(caps, 4096);
        assert!(!settings.want(true, false).vfx_compute);
        let Ok(gpu) = pollster::block_on(Gpu::headless(8, 8)) else { return };
        assert!(create_layouts(&gpu.device, Tier::Fallback).vfx_compute.is_none());
        // The device's own tier: `High`'s bind storage buffers, which a WebGL2 device refuses.
        let tier = Tier::of(&gpu.adapter);
        assert_eq!(create_layouts(&gpu.device, tier).vfx_compute.is_some(), tier == Tier::High);
    }
}
