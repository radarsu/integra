//! What a render pipeline is made of (`PipelineSpec`: its depth test, targets and blending) and
//! how one is built from it (`pipeline`, `fullscreen_pipeline`), and the compute pipelines built
//! with them (`compute_pipeline`).

use super::*;

/// Which fragments a pipeline's depth test lets through, whatever the target's convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DepthTest {
    /// Nearer the eye than what is there.
    Nearer,
    /// Nearer, or at the same depth (what is drawn over its own prepass, the sky at the far plane).
    NearerOrEqual,
    /// Behind what is there (what is drawn where it is hidden).
    Farther,
    /// Wherever it is (what reads the scene's depth itself: the water's wet band).
    Always,
}

/// One kind of pass's target: colour format (none for depth-only), depth format (none for a
/// pass without depth), samples.
#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub(crate) color: Option<wgpu::TextureFormat>,
    pub(crate) depth: Option<wgpu::TextureFormat>,
    pub(crate) samples: u32,
    /// A shadow map: depth biased for its casters, and the standard depth convention (near 0).
    /// Everything else is reversed (the crate documentation's *Depth*).
    pub(crate) shadow: bool,
}

impl Target {
    pub(crate) fn compare(&self, test: DepthTest) -> wgpu::CompareFunction {
        use wgpu::CompareFunction as C;
        match (test, self.shadow) {
            (DepthTest::Nearer, true) | (DepthTest::Farther, false) => C::Less,
            (DepthTest::NearerOrEqual, true) => C::LessEqual,
            (DepthTest::Nearer, false) | (DepthTest::Farther, true) => C::Greater,
            (DepthTest::NearerOrEqual, false) => C::GreaterEqual,
            (DepthTest::Always, _) => C::Always,
        }
    }

    pub(crate) fn depth_state(&self, write: bool, test: DepthTest) -> Option<wgpu::DepthStencilState> {
        Some(wgpu::DepthStencilState {
            format: self.depth?,
            depth_write_enabled: Some(write),
            depth_compare: Some(self.compare(test)),
            stencil: Default::default(),
            bias: if self.shadow {
                wgpu::DepthBiasState { constant: 2, slope_scale: 1.5, clamp: 0.0 }
            } else {
                Default::default()
            },
        })
    }

    pub(crate) fn colors(
        &self,
        blend: Option<wgpu::BlendState>,
        write_mask: wgpu::ColorWrites,
    ) -> Vec<Option<wgpu::ColorTargetState>> {
        self.color
            .map(|format| wgpu::ColorTargetState { format, blend, write_mask })
            .into_iter()
            .map(Some)
            .collect()
    }
}

pub(crate) struct PipelineSpec<'a> {
    pub(crate) label: &'static str,
    pub(crate) layout: &'a wgpu::PipelineLayout,
    pub(crate) module: &'a Shader,
    pub(crate) vertex: &'static str,
    pub(crate) fragment: Option<&'static str>,
    pub(crate) buffers: &'a [Option<wgpu::VertexBufferLayout<'static>>],
    pub(crate) cull: Option<wgpu::Face>,
    pub(crate) target: Target,
    pub(crate) depth_write: bool,
    pub(crate) depth_test: DepthTest,
    pub(crate) blend: Option<wgpu::BlendState>,
    /// What of the colour target it writes (none: a depth-first draw in a pass with colour).
    pub(crate) color_writes: wgpu::ColorWrites,
    /// Alpha to coverage (multisampled targets only).
    pub(crate) alpha_to_coverage: bool,
    /// Triangle strips instead of lists.
    pub(crate) strip: bool,
    /// Compiled for what leaves out no fragment (common.wgsl `SOLID`).
    pub(crate) solid: bool,
}

/// `spec` for draws that leave out no fragment, so it is depth-tested before it is shaded.
pub(super) fn solid(spec: PipelineSpec<'_>) -> PipelineSpec<'_> {
    PipelineSpec { solid: true, ..spec }
}

/// `spec` drawn over its own depth, drawn first (`Pass::DepthFirst`): at equal depth.
pub(super) fn over_depth(spec: PipelineSpec<'_>) -> PipelineSpec<'_> {
    PipelineSpec { depth_test: DepthTest::NearerOrEqual, ..spec }
}

/// `spec` writing its depth alone, first in the scene pass (`Pass::DepthFirst`).
pub(super) fn depth_first(spec: PipelineSpec<'_>) -> PipelineSpec<'_> {
    PipelineSpec { color_writes: wgpu::ColorWrites::empty(), ..spec }
}

/// How hair drawn with alpha to coverage writes a sample: its light in place of what was there
/// (as without blending), its alpha laid over what was there. The alpha it covers with is its
/// coverage, so written as it is it would leave a lock over the face less opaque than the face; an
/// inset keeps the scene's alpha as its picture's (`inset`), and the renderer's own picture reads
/// none of it.
pub(super) const COVER_OVER: wgpu::BlendState =
    wgpu::BlendState { color: wgpu::BlendComponent::REPLACE, alpha: wgpu::BlendComponent::OVER };

/// Build one render pipeline synchronously from `spec`, sharing `cache` when the driver offers one.
pub(crate) fn create_render_pipeline_sync(
    device: &wgpu::Device,
    spec: &PipelineSpec<'_>,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    let colors = spec.target.colors(spec.blend, spec.color_writes);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(spec.layout),
        vertex: wgpu::VertexState {
            module: &spec.module.module.0,
            entry_point: Some(spec.vertex),
            compilation_options: Default::default(),
            buffers: spec.buffers,
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: spec.cull,
            topology: if spec.strip {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            ..Default::default()
        },
        depth_stencil: spec.target.depth_state(spec.depth_write, spec.depth_test),
        multisample: wgpu::MultisampleState {
            count: spec.target.samples,
            alpha_to_coverage_enabled: spec.alpha_to_coverage && spec.target.samples > 1,
            ..Default::default()
        },
        fragment: spec.fragment.map(|entry| wgpu::FragmentState {
            module: &spec.module.module.0,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: if spec.solid { &[("SOLID", 1.0)] } else { &[] },
                ..Default::default()
            },
            targets: &colors,
        }),
        multiview_mask: None,
        cache,
    })
}

pub(crate) async fn pipeline(b: &Builder<'_>, spec: PipelineSpec<'_>, key: &PipelineKey) -> RenderPipeline {
    let PipelineSpec {
        label,
        layout,
        module,
        vertex,
        fragment,
        buffers,
        cull,
        target,
        depth_write,
        depth_test,
        blend,
        color_writes,
        alpha_to_coverage,
        strip,
        solid,
    } = spec;
    let (device, cache) = (b.device.clone(), b.pipeline_cache.cloned());
    let (layout, module, buffers) = (layout.clone(), module.clone(), buffers.to_vec());
    Deferred::new(Box::new(move || {
        let spec = PipelineSpec {
            label,
            layout: &layout,
            module: &module,
            vertex,
            fragment,
            buffers: &buffers,
            cull,
            target,
            depth_write,
            depth_test,
            blend,
            color_writes,
            alpha_to_coverage,
            strip,
            solid,
        };
        create_render_pipeline_sync(&device, &spec, cache.as_ref())
    }))
    .prepare(b, key)
    .await
}

pub(crate) fn fullscreen_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &Shader,
    fragment: &'static str,
    format: wgpu::TextureFormat,
    cache: Option<&wgpu::PipelineCache>,
) -> RenderPipeline {
    let (device, layout, module, cache) = (device.clone(), layout.clone(), module.clone(), cache.cloned());
    Deferred::new(Box::new(move || {
        create_render_pipeline_sync(
            &device,
            &PipelineSpec {
                label: fragment,
                layout: &layout,
                module: &module,
                vertex: "vs_full",
                fragment: Some(fragment),
                buffers: &[],
                cull: None,
                target: Target { color: Some(format), depth: None, samples: 1, shadow: false },
                depth_write: false,
                depth_test: DepthTest::Always,
                blend: None,
                color_writes: wgpu::ColorWrites::ALL,
                alpha_to_coverage: false,
                strip: false,
                solid: false,
            },
            cache.as_ref(),
        )
    }))
}

/// Build one compute pipeline synchronously, sharing `cache` when the driver offers one.
pub(crate) fn create_compute_pipeline_sync(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &Shader,
    entry: &str,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        module: &module.module.0,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache,
    })
}

/// The compute pipeline running `entry` of `module` with `layout`, labelled `label`: compiled
/// ahead with the build's render pipelines (`startup::pipeline_step`), as `create_pipelines`
/// builds every pipeline the world draws with.
pub(crate) async fn compute_pipeline(
    b: &Builder<'_>,
    label: &'static str,
    layout: &wgpu::PipelineLayout,
    module: &Shader,
    entry: &'static str,
) -> ComputePipeline {
    let key = PipelineKey {
        label: label.to_string(),
        vertex: entry.to_string(),
        fragment: None,
        samples: 1,
        color: None,
        depth: None,
        source: module.source,
        module: module.variant,
    };
    let (device, cache) = (b.device.clone(), b.pipeline_cache.cloned());
    let (layout, module) = (layout.clone(), module.clone());
    Deferred::new(Box::new(move || {
        create_compute_pipeline_sync(&device, label, &layout, &module, entry, cache.as_ref())
    }))
    .prepare(b, &key)
    .await
}
