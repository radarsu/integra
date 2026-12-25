//! The device and queue, and the state they share: the context, the state cache and the caches
//! of vertex arrays, framebuffers and programs, error scopes, pending buffer maps, and the GL
//! objects waiting to be deleted.
//!
//! Work runs synchronously: `submit` carries out every command buffer straight into GL, so by
//! the time it returns the work is issued, and a map or work-done callback fires at the next
//! `poll` (or `submit`). `poll` with `Wait` also waits for the GPU (`finish`), as a renderer's
//! "finish the frame" expects.

use crate::caps::Caps;
use crate::command::{CommandBuffer, CommandEncoder, CommandList, FramebufferKey, RenderBundleEncoder};
use crate::conv::{self, describe_texture_format};
use crate::execute;
use crate::gl::Gl;
use crate::hash::FastMap;
use crate::resource::{
    self, Attachment, BindGroup, BindGroupData, BindGroupLayout, Buffer, BufferInner, Garbage, Layout, Mapping,
    PipelineLayout, Raw, Sampler, SamplerInner, Texture, TextureInner,
};
use crate::shader::{
    self, Pipeline, ProgramCache, RenderPipeline, ShaderModule, Source, SourceKey, Stage, VertexLayout,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::state::Flag;
use crate::state::{GlState, SCRATCH_UNIT};
use crate::sync::Lock;
use crate::unsupported;
use crate::upload::{self, BlockLayout};
use crate::vertex::VaoCache;
use glow::HasContext;
use std::collections::HashMap;
use std::sync::Arc;
use wgpu::custom::{BoxDeviceLostCallback, BoxSubmittedWorkDoneCallback, BufferMapCallback};

/// GL state and caches, used with the context while locked.
#[derive(Default)]
pub(crate) struct Runtime {
    pub(crate) state: GlState,
    pub(crate) vaos: VaoCache,
    /// Framebuffers by their attachments with the mip levels left out (`FramebufferKey::shape`),
    /// each with the attachments it has now.
    pub(crate) framebuffers: FastMap<FramebufferKey, (glow::Framebuffer, FramebufferKey)>,
    /// Framebuffers whose images are gone, detached, with their number of draw buffers: the next
    /// attachment set with as many takes one rather than making a framebuffer.
    pub(crate) spare_framebuffers: Vec<(u8, glow::Framebuffer)>,
    staging: Staging,
    pub(crate) programs: ProgramCache,
    pub(crate) programs_linked: u64,
    /// Programs that failed to link when first used, reported once the runtime is unlocked.
    pub(crate) failures: Vec<String>,
    vertex_layouts: HashMap<VertexLayout, (u32, Arc<VertexLayout>)>,
    maps: Vec<PendingMap>,
    work_done: Vec<BoxSubmittedWorkDoneCallback>,
    pub(crate) submissions: u64,
}

/// Texture writes of more than this many bytes go through a staging buffer. Chrome copies a
/// write's bytes into memory its GPU process reads from, and only a few megabytes of it: past
/// that, the caller waits while the GPU process fills textures from it, which for a
/// `texSubImage*` is slow; filling a buffer is a plain copy, and the texture is then filled from
/// the buffer on the GPU. Writes that fit (a 1024² RGBA8 map) are faster straight to the texture.
///
/// The texture is filled from the buffer at the next submit (`Staging::fill`), not with the copy:
/// a fill makes the GPU process read the buffer then and there, and the next large write's copy
/// waits for that. Copies first and fills after, three 2048² RGBA8 maps take a third of the
/// caller's time they take filled one by one, or straight to their textures.
const STAGE_ABOVE: usize = 4 << 20;
/// The most bytes of staging buffers kept: writes past it go straight to their texture.
const STAGE_BUDGET: u64 = 64 << 20;
/// Spare framebuffers kept (`Runtime::spare_framebuffers`); more are deleted.
const SPARE_FRAMEBUFFERS: usize = 4;

/// Pixel unpack buffers for large texture writes, kept while writes keep coming: a submit deletes
/// those no write used since the submit before.
#[derive(Default)]
struct Staging {
    buffers: Vec<UnpackBuffer>,
    /// Texture writes whose bytes are in a staging buffer, in the order they were made, to be
    /// filled from it at the next submit (as wgpu carries out a queue's writes: before the work
    /// submitted next), or before any write that is not staged (so writes land in their order).
    fills: Vec<Fill>,
}

/// A texture write waiting in a staging buffer (from its start) for `Staging::fill`.
struct Fill {
    buffer: glow::Buffer,
    region: crate::command::TextureRegion,
    size: wgpu::Extent3d,
    layout: wgpu::TexelCopyBufferLayout,
    block: u32,
    desc: conv::FormatDesc,
}

struct UnpackBuffer {
    raw: glow::Buffer,
    size: u64,
    used: bool,
}

impl Staging {
    /// A buffer of at least `size` bytes no write used since the last submit, bound for
    /// unpacking; `None` if making one would go past the budget.
    fn take(&mut self, gl: &glow::Context, state: &mut GlState, size: u64) -> Option<glow::Buffer> {
        let fit = self.buffers.iter_mut().filter(|b| !b.used && b.size >= size).min_by_key(|b| b.size);
        let raw = match fit {
            Some(buffer) => {
                buffer.used = true;
                buffer.raw
            }
            None => {
                // Unused buffers too small for this write are no use to the next ones either.
                self.buffers.retain(|b| b.used || b.size >= size || !delete_buffer(gl, state, b.raw));
                if self.buffers.iter().map(|b| b.size).sum::<u64>() + size > STAGE_BUDGET {
                    return None;
                }
                // SAFETY: a new buffer on this context.
                let raw = unsafe { gl.create_buffer() }.expect("integra-webgl: a buffer");
                state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, Some(raw));
                // SAFETY: the new buffer is bound for unpacking.
                unsafe { gl.buffer_data_size(glow::PIXEL_UNPACK_BUFFER, size as i32, glow::STREAM_DRAW) };
                self.buffers.push(UnpackBuffer { raw, size, used: true });
                raw
            }
        };
        state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, Some(raw));
        Some(raw)
    }

    /// Fill the textures of the staged writes from their buffers, in the order they were made.
    fn fill(&mut self, gl: &glow::Context, state: &mut GlState) {
        for fill in self.fills.drain(..) {
            state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, Some(fill.buffer));
            execute::unpack_layout(gl, state, fill.layout, fill.size, fill.block);
            state.bind_texture(gl, SCRATCH_UNIT, fill.region.target, fill.region.raw);
            let data = glow::PixelUnpackData::BufferOffset(0);
            execute::sub_image(gl, &fill.region, fill.size, fill.desc, data);
        }
    }

    /// At a submit, after `fill`: delete the buffers no write used since the one before.
    fn trim(&mut self, gl: &glow::Context, state: &mut GlState) {
        self.buffers.retain_mut(|b| std::mem::take(&mut b.used) || !delete_buffer(gl, state, b.raw));
    }
}

/// Delete a buffer of the backend's own; true (for `retain`).
fn delete_buffer(gl: &glow::Context, state: &mut GlState, raw: glow::Buffer) -> bool {
    state.forget_buffer(raw);
    // SAFETY: a buffer of ours that nothing refers to any more.
    unsafe { gl.delete_buffer(raw) };
    true
}

struct PendingMap {
    buffer: Arc<BufferInner>,
    mode: wgpu::MapMode,
    range: std::ops::Range<u64>,
    callback: BufferMapCallback,
}

#[derive(Default)]
pub(crate) struct Errors {
    scopes: Vec<(wgpu::ErrorFilter, Option<wgpu::Error>)>,
    handler: Option<Arc<dyn wgpu::UncapturedErrorHandler>>,
}

/// An error this backend reports, as wgpu's validation errors carry their source.
#[derive(Debug)]
pub(crate) struct Failure(pub(crate) String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

pub(crate) struct Shared {
    pub(crate) gl: Arc<Gl>,
    pub(crate) caps: Arc<Caps>,
    pub(crate) features: wgpu::Features,
    pub(crate) limits: wgpu::Limits,
    pub(crate) runtime: Lock<Runtime>,
    /// GL objects whose owners are gone, deleted after the next submit.
    pub(crate) garbage: Lock<Vec<Garbage>>,
    /// Emptied command lists, reused by the next encoders.
    pub(crate) pool: Lock<Vec<CommandList>>,
    pub(crate) errors: Lock<Errors>,
    pub(crate) lost: Arc<Lock<Option<BoxDeviceLostCallback>>>,
    /// Parsed WGSL by source, while any module made from it lives.
    pub(crate) sources: Lock<HashMap<SourceKey, std::sync::Weak<Source>>>,
    #[cfg(target_arch = "wasm32")]
    _lost_listener: Option<crate::instance::LostListener>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared").field("adapter", &self.caps.info.name).finish_non_exhaustive()
    }
}

impl Shared {
    pub(crate) fn open(
        gl: Arc<Gl>,
        caps: Arc<Caps>,
        desc: &wgpu::DeviceDescriptor<'_>,
        #[cfg(target_arch = "wasm32")] canvas: Option<web_sys::EventTarget>,
    ) -> Arc<Shared> {
        let lost = Arc::new(Lock::new(None));
        let shared = Arc::new(Shared {
            #[cfg(target_arch = "wasm32")]
            _lost_listener: canvas.map(|canvas| crate::instance::LostListener::new(canvas, lost.clone())),
            gl,
            caps,
            features: desc.required_features,
            limits: desc.required_limits.clone(),
            runtime: Lock::default(),
            garbage: Lock::default(),
            pool: Lock::default(),
            errors: Lock::default(),
            lost,
            sources: Lock::default(),
        });
        shared.with(|gl, rt| {
            // SAFETY: a new vertex array on this context, kept for the device's life.
            rt.state.scratch_vao = Some(unsafe { gl.create_vertex_array() }.expect("integra-webgl: a vertex array"));
            rt.state.pixel_store(gl, glow::UNPACK_ALIGNMENT, 1);
            // SAFETY: a plain state change on the live context.
            unsafe { gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1) };
        });
        shared
    }

    /// Run `f` with the context and the runtime locked.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&glow::Context, &mut Runtime) -> R) -> R {
        let mut runtime = self.runtime.lock();
        self.gl.with(|gl| f(gl, &mut runtime))
    }

    /// Report a validation error: to the innermost validation scope, else the uncaptured error
    /// handler; without either it panics, as wgpu does.
    pub(crate) fn report(&self, message: String) {
        let error =
            wgpu::Error::Validation { source: Box::new(Failure(message.clone())), description: message.clone() };
        let mut errors = self.errors.lock();
        if let Some(scope) = errors.scopes.iter_mut().rev().find(|(filter, _)| *filter == wgpu::ErrorFilter::Validation)
        {
            scope.1.get_or_insert(error);
            return;
        }
        let handler = errors.handler.clone();
        drop(errors);
        match handler {
            Some(handler) => handler(error),
            None => panic!("wgpu error (integra-webgl): {message}"),
        }
    }

    /// Delete the objects whose owners went, and forget them in the caches.
    fn collect_garbage(&self, gl: &glow::Context, rt: &mut Runtime) {
        let garbage = std::mem::take(&mut *self.garbage.lock());
        let mut programs = false;
        for object in garbage {
            // SAFETY (each arm): the object's last owner is gone and every command that named it
            // has run; caches referring to it are emptied first.
            match object {
                Garbage::Buffer(raw) => {
                    for vao in rt.vaos.forget_buffer(raw) {
                        rt.state.forget_vertex_array(vao);
                        unsafe { gl.delete_vertex_array(vao) };
                    }
                    rt.state.forget_buffer(raw);
                    unsafe { gl.delete_buffer(raw) };
                }
                Garbage::Texture(raw) => {
                    forget_framebuffers(gl, rt, |key| {
                        key.uses(Attachment::Texture { raw, target: 0, level: 0, layer: None })
                    });
                    rt.state.forget_texture(raw);
                    unsafe { gl.delete_texture(raw) };
                }
                Garbage::Renderbuffer(raw) => {
                    forget_framebuffers(gl, rt, |key| key.uses(Attachment::Renderbuffer(raw)));
                    unsafe { gl.delete_renderbuffer(raw) };
                }
                Garbage::Sampler(raw) => {
                    rt.state.forget_sampler(raw);
                    unsafe { gl.delete_sampler(raw) };
                }
                Garbage::Program(raw) => {
                    rt.state.forget_program(raw);
                    unsafe { gl.delete_program(raw) };
                    programs = true;
                }
            }
        }
        if programs {
            rt.programs.retain(|_, program| program.strong_count() > 0);
        }
    }

    /// Carry out pending maps; returns their callbacks, to call once nothing is locked.
    fn finish_maps(&self, gl: &glow::Context, rt: &mut Runtime) -> Vec<Box<dyn FnOnce()>> {
        let mut done: Vec<Box<dyn FnOnce()>> = Vec::new();
        for map in rt.maps.drain(..) {
            let size = map.buffer.size as usize;
            // Both modes see the buffer's contents: a write mapping uploads all of it on unmap.
            let mut data = vec![0u8; size].into_boxed_slice();
            rt.state.buffer(gl, map.buffer.target, map.buffer.raw);
            let range = match map.mode {
                wgpu::MapMode::Read => map.range.start as usize..map.range.end as usize,
                wgpu::MapMode::Write => 0..size,
            };
            read_buffer(gl, map.buffer.target, range.start, &mut data[range]);
            *map.buffer.map.lock() =
                Mapping { data: Some(data), write: map.mode == wgpu::MapMode::Write, unallocated: false };
            let callback = map.callback;
            done.push(Box::new(move || callback(Ok(()))));
        }
        for callback in rt.work_done.drain(..) {
            done.push(Box::new(callback));
        }
        done
    }

    fn poll(&self, wait: bool) {
        let done = self.with(|gl, rt| {
            if wait {
                // SAFETY: waits for the context's work.
                unsafe { gl.finish() };
            }
            self.finish_maps(gl, rt)
        });
        for callback in done {
            callback();
        }
    }
}

/// Drop the cached framebuffers `uses` picks: detached and kept as spares while there is room
/// (a mip chain made per model frees its framebuffer with its textures, and the next model's
/// takes it), else deleted.
fn forget_framebuffers(gl: &glow::Context, rt: &mut Runtime, uses: impl Fn(&FramebufferKey) -> bool) {
    let Runtime { state, framebuffers, spare_framebuffers, .. } = rt;
    framebuffers.retain(|key, (framebuffer, attached)| {
        if !uses(key) {
            return true;
        }
        if spare_framebuffers.len() < SPARE_FRAMEBUFFERS {
            state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(*framebuffer));
            execute::detach(gl, attached);
            spare_framebuffers.push((attached.color_count, *framebuffer));
        } else {
            state.forget_framebuffer(*framebuffer);
            // SAFETY: a framebuffer of ours, no longer cached.
            unsafe { gl.delete_framebuffer(*framebuffer) };
        }
        false
    });
}

/// Read `dst.len()` bytes at `offset` of the buffer bound to `target`.
fn read_buffer(gl: &glow::Context, target: u32, offset: usize, dst: &mut [u8]) {
    if dst.is_empty() {
        return;
    }
    // SAFETY: the buffer is bound to `target` and holds the range read.
    unsafe {
        #[cfg(target_arch = "wasm32")]
        gl.get_buffer_sub_data(target, offset as i32, dst);
        #[cfg(not(target_arch = "wasm32"))]
        {
            // ES has no glGetBufferSubData: map the range for reading (as wgpu's GL backend
            // does on ES).
            let ptr = gl.map_buffer_range(target, offset as i32, dst.len() as i32, glow::MAP_READ_BIT);
            assert!(!ptr.is_null(), "integra-webgl: the buffer cannot be mapped for reading");
            std::ptr::copy_nonoverlapping(ptr, dst.as_mut_ptr(), dst.len());
            gl.unmap_buffer(target);
        }
    }
}

/// The error for a wgpu call WebGL2 cannot carry out.
pub(crate) fn unsupported(what: &str) -> String {
    format!("integra-webgl: not supported: {what}")
}

// ---- the device --------------------------------------------------------------------------------

#[derive(Debug)]
pub struct Device(pub(crate) Arc<Shared>);

impl Device {
    pub(crate) fn create_texture_inner(&self, desc: &wgpu::TextureDescriptor<'_>) -> TextureInner {
        let shared = &self.0;
        let format = describe_texture_format(desc.format);
        let render_only = (wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT)
            .contains(desc.usage)
            && desc.dimension == wgpu::TextureDimension::D2
            && desc.size.depth_or_array_layers == 1;
        let array_layer_count = match desc.dimension {
            wgpu::TextureDimension::D2 => desc.size.depth_or_array_layers,
            _ => 1,
        };
        let raw = shared.with(|gl, rt| {
            let (w, h) = (desc.size.width as i32, desc.size.height as i32);
            // SAFETY (all `unsafe` here): new objects on this context, sized as described.
            if render_only {
                unsafe {
                    let raw = gl.create_renderbuffer().expect("integra-webgl: a renderbuffer");
                    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(raw));
                    if desc.sample_count > 1 {
                        gl.renderbuffer_storage_multisample(
                            glow::RENDERBUFFER,
                            desc.sample_count as i32,
                            format.internal,
                            w,
                            h,
                        );
                    } else {
                        gl.renderbuffer_storage(glow::RENDERBUFFER, format.internal, w, h);
                    }
                    gl.bind_renderbuffer(glow::RENDERBUFFER, None);
                    Raw::Renderbuffer(raw)
                }
            } else {
                let raw = unsafe { gl.create_texture() }.expect("integra-webgl: a texture");
                let target = conv::texture_target(desc);
                rt.state.created_texture(raw);
                rt.state.bind_texture(gl, SCRATCH_UNIT, target, raw);
                unsafe {
                    // What cannot be filtered starts unfiltered: a texture with a filter it cannot
                    // have reads as black, even where its texels are only loaded.
                    if !matches!(
                        desc.format.sample_type(None, Some(shared.caps.features)),
                        Some(wgpu::TextureSampleType::Float { filterable: true })
                    ) {
                        gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, glow::NEAREST_MIPMAP_NEAREST as i32);
                        gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
                    }
                    let levels = desc.mip_level_count as i32;
                    if conv::is_layered_target(target) {
                        gl.tex_storage_3d(
                            target,
                            levels,
                            format.internal,
                            w,
                            h,
                            desc.size.depth_or_array_layers as i32,
                        );
                    } else if desc.sample_count > 1 {
                        gl.tex_storage_2d_multisample(target, desc.sample_count as i32, format.internal, w, h, true);
                    } else {
                        gl.tex_storage_2d(target, levels, format.internal, w, h);
                    }
                }
                Raw::Texture { raw, target }
            }
        });
        let texture = TextureInner {
            shared: shared.clone(),
            raw,
            format: desc.format,
            desc: format,
            mip_level_count: desc.mip_level_count,
            array_layer_count,
            size: desc.size,
            samples: desc.sample_count,
        };
        #[cfg(not(target_arch = "wasm32"))]
        shared.with(|gl, rt| zero_texture(gl, rt, &texture));
        texture
    }

    fn create_render_pipeline_inner(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> Result<Pipeline, String> {
        let shared = &self.0;
        let layout = desc
            .layout
            .ok_or("integra-webgl: pipelines need an explicit layout")?
            .as_custom::<PipelineLayout>()
            .expect("an integra-webgl pipeline layout")
            .0
            .clone();
        fn source(m: &wgpu::ShaderModule) -> Result<&Arc<Source>, String> {
            let module = m.as_custom::<ShaderModule>().expect("an integra-webgl shader module");
            module.source.as_ref().map_err(|e| format!("integra-webgl: the shader module is invalid: {e}"))
        }
        let vertex_source = source(desc.vertex.module)?;
        let mut stages = vec![Stage {
            stage: naga::ShaderStage::Vertex,
            source: vertex_source,
            entry_point: vertex_source.entry_point(naga::ShaderStage::Vertex, desc.vertex.entry_point)?,
            constants: desc.vertex.compilation_options.constants,
        }];
        if let Some(fragment) = &desc.fragment {
            let fragment_source = source(fragment.module)?;
            stages.push(Stage {
                stage: naga::ShaderStage::Fragment,
                source: fragment_source,
                entry_point: fragment_source.entry_point(naga::ShaderStage::Fragment, fragment.entry_point)?,
                constants: fragment.compilation_options.constants,
            });
        }
        let translations =
            stages.iter().map(|stage| stage.source.translation(stage, &layout)).collect::<Result<Vec<_>, _>>()?;
        let (vertex, instance_mask) = shader::vertex_layout(desc.vertex.buffers)?;
        let raster = shader::raster(desc);
        shader::can_blend(&raster, shared.caps.downlevel.flags)?;
        let topology = conv::map_primitive_topology(desc.primitive.topology);
        shared.with(|gl, rt| {
            let program = shader::program(gl, rt, shared, translations, &layout)?;
            let next = rt.vertex_layouts.len() as u32;
            let (vertex_id, vertex) = rt
                .vertex_layouts
                .entry(vertex)
                .or_insert_with_key(|layout| {
                    (
                        next,
                        Arc::new(VertexLayout {
                            buffers: layout.buffers.clone(),
                            attributes: layout.attributes.clone(),
                        }),
                    )
                })
                .clone();
            Ok(Pipeline {
                program: Some(program),
                layout: layout.clone(),
                vertex,
                vertex_id,
                instance_mask,
                topology,
                raster,
            })
        })
    }
}

/// Clear every image of a new texture to zero, as wgpu-core does before a texture's first use.
/// Natively only: WebGL already hands out zeroed storage.
#[cfg(not(target_arch = "wasm32"))]
fn zero_texture(gl: &glow::Context, rt: &mut Runtime, texture: &TextureInner) {
    let format = texture.format;
    let (color, depth, stencil) =
        (!format.is_depth_stencil_format(), format.has_depth_aspect(), format.has_stencil_aspect());
    let point = match (depth, stencil) {
        (true, true) => glow::DEPTH_STENCIL_ATTACHMENT,
        (true, false) => glow::DEPTH_ATTACHMENT,
        (false, true) => glow::STENCIL_ATTACHMENT,
        _ => glow::COLOR_ATTACHMENT0,
    };
    let renderable = match texture.raw {
        Raw::Renderbuffer(_) => true,
        Raw::Texture { .. } => {
            let features = texture.shared.caps.format_features(format);
            features.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) && texture.samples == 1
        }
    };
    if !renderable {
        return;
    }
    // SAFETY: a temporary framebuffer on this context, deleted below.
    let framebuffer = unsafe { gl.create_framebuffer() }.expect("integra-webgl: a framebuffer");
    rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(framebuffer));
    rt.state.flag(gl, Flag::ScissorTest, false);
    rt.state.color_mask(gl, [true; 4]);
    rt.state.depth_mask(gl, true);
    rt.state.stencil_mask(gl, !0);
    let images: Vec<Attachment> = match texture.raw {
        Raw::Renderbuffer(raw) => vec![Attachment::Renderbuffer(raw)],
        Raw::Texture { raw, target } => (0..texture.mip_level_count)
            .flat_map(|level| {
                let layers = if target == glow::TEXTURE_3D {
                    (texture.size.depth_or_array_layers >> level).max(1)
                } else {
                    texture.array_layer_count
                };
                (0..layers).map(move |layer| Attachment::Texture {
                    raw,
                    target,
                    level,
                    layer: (target != glow::TEXTURE_2D).then_some(layer),
                })
            })
            .collect(),
    };
    let sample = format.sample_type(None, None);
    for attachment in images {
        // SAFETY: the temporary framebuffer is bound for drawing.
        unsafe {
            if color {
                execute_attach(gl, point, attachment);
                gl.draw_buffers(&[glow::COLOR_ATTACHMENT0]);
                match sample {
                    Some(wgpu::TextureSampleType::Uint) => gl.clear_buffer_u32_slice(glow::COLOR, 0, &[0; 4]),
                    Some(wgpu::TextureSampleType::Sint) => gl.clear_buffer_i32_slice(glow::COLOR, 0, &[0; 4]),
                    _ => gl.clear_buffer_f32_slice(glow::COLOR, 0, &[0.0; 4]),
                }
            } else {
                execute_attach(gl, point, attachment);
                gl.clear_depth_f32(0.0);
                gl.clear_stencil(0);
                gl.clear(glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
            }
        }
    }
    rt.state.forget_framebuffer(framebuffer);
    // SAFETY: the temporary framebuffer, unbound from the cache's record.
    unsafe {
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
        gl.delete_framebuffer(framebuffer);
    }
    rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, None);
}

#[cfg(not(target_arch = "wasm32"))]
fn execute_attach(gl: &glow::Context, point: u32, attachment: Attachment) {
    // SAFETY: the bound draw framebuffer takes an image of this context.
    unsafe {
        match attachment {
            Attachment::Renderbuffer(raw) => {
                gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER, point, glow::RENDERBUFFER, Some(raw))
            }
            Attachment::Texture { raw, target, level, layer } => match layer {
                Some(layer) => {
                    gl.framebuffer_texture_layer(glow::DRAW_FRAMEBUFFER, point, Some(raw), level as i32, layer as i32)
                }
                None => gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, point, target, Some(raw), level as i32),
            },
        }
    }
}

impl wgpu::custom::DeviceInterface for Device {
    fn features(&self) -> wgpu::Features {
        self.0.features
    }

    fn limits(&self) -> wgpu::Limits {
        self.0.limits.clone()
    }

    fn adapter_info(&self) -> wgpu::AdapterInfo {
        self.0.caps.info.clone()
    }

    fn create_shader_module(
        &self,
        desc: wgpu::ShaderModuleDescriptor<'_>,
        _checks: wgpu::ShaderRuntimeChecks,
    ) -> wgpu::custom::DispatchShaderModule {
        let source = match &desc.source {
            wgpu::ShaderSource::Wgsl(code) => shader::module(&self.0.caps, &self.0.sources, desc.label, code),
            _ => Err("integra-webgl: shader sources other than WGSL".to_string()),
        };
        let source = source.inspect_err(|error| self.0.report(error.clone()));
        wgpu::custom::DispatchShaderModule::custom(ShaderModule { source })
    }

    unsafe fn create_shader_module_passthrough(
        &self,
        _desc: &wgpu::ShaderModuleDescriptorPassthrough<'_>,
    ) -> wgpu::custom::DispatchShaderModule {
        let error = unsupported("passthrough shaders");
        self.0.report(error.clone());
        wgpu::custom::DispatchShaderModule::custom(ShaderModule { source: Err(error) })
    }

    fn create_bind_group_layout(
        &self,
        desc: &wgpu::BindGroupLayoutDescriptor<'_>,
    ) -> wgpu::custom::DispatchBindGroupLayout {
        let mut entries = desc.entries.to_vec();
        entries.retain(|entry| {
            let lacks = match entry.ty {
                wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { .. }, .. }
                | wgpu::BindingType::StorageTexture { .. } => "storage buffers and textures (WebGL2 has none)",
                wgpu::BindingType::AccelerationStructure { .. } => "acceleration structures",
                wgpu::BindingType::ExternalTexture => "external textures",
                wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, .. }
                | wgpu::BindingType::Sampler(_)
                | wgpu::BindingType::Texture { .. } => return true,
            };
            self.0.report(format!("binding {}: {}", entry.binding, unsupported(lacks)));
            false
        });
        entries.sort_by_key(|e| e.binding);
        wgpu::custom::DispatchBindGroupLayout::custom(BindGroupLayout { entries: entries.into() })
    }

    fn create_bind_group(&self, desc: &wgpu::BindGroupDescriptor<'_>) -> wgpu::custom::DispatchBindGroup {
        let (data, errors) = BindGroupData::new(desc);
        for error in errors {
            self.0.report(error);
        }
        wgpu::custom::DispatchBindGroup::custom(BindGroup(Arc::new(data)))
    }

    fn create_pipeline_layout(
        &self,
        desc: &wgpu::PipelineLayoutDescriptor<'_>,
    ) -> wgpu::custom::DispatchPipelineLayout {
        if desc.immediate_size != 0 {
            self.0.report(unsupported("immediates"));
        }
        let groups: Vec<_> = desc
            .bind_group_layouts
            .iter()
            .map(|layout| {
                layout.map(|l| {
                    l.as_custom::<BindGroupLayout>().expect("an integra-webgl bind group layout").entries.clone()
                })
            })
            .collect();
        wgpu::custom::DispatchPipelineLayout::custom(PipelineLayout(Arc::new(Layout::new(&groups))))
    }

    fn create_render_pipeline(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> wgpu::custom::DispatchRenderPipeline {
        let pipeline = match desc.multiview_mask {
            Some(_) => Err(unsupported("multiview")),
            None => self.create_render_pipeline_inner(desc),
        };
        let pipeline = pipeline.unwrap_or_else(|error| {
            let label = desc.label.unwrap_or_default();
            self.0.report(format!("render pipeline `{label}`: {error}"));
            let layout = desc.layout.and_then(|l| l.as_custom::<PipelineLayout>()).map(|l| l.0.clone());
            Pipeline {
                program: None,
                layout: layout.unwrap_or_else(|| Arc::new(Layout::new(&[]))),
                vertex: Arc::new(VertexLayout { buffers: Vec::new(), attributes: Vec::new() }),
                vertex_id: u32::MAX,
                instance_mask: 0,
                topology: glow::TRIANGLES,
                raster: shader::raster(desc),
            }
        });
        wgpu::custom::DispatchRenderPipeline::custom(RenderPipeline(Arc::new(pipeline)))
    }

    fn create_mesh_pipeline(&self, desc: &wgpu::MeshPipelineDescriptor<'_>) -> wgpu::custom::DispatchRenderPipeline {
        self.0.report(unsupported("mesh shaders"));
        let layout = desc.layout.and_then(|l| l.as_custom::<PipelineLayout>()).map(|l| l.0.clone());
        wgpu::custom::DispatchRenderPipeline::custom(RenderPipeline(Arc::new(Pipeline {
            program: None,
            layout: layout.unwrap_or_else(|| Arc::new(Layout::new(&[]))),
            vertex: Arc::new(VertexLayout { buffers: Vec::new(), attributes: Vec::new() }),
            vertex_id: u32::MAX,
            instance_mask: 0,
            topology: glow::TRIANGLES,
            raster: crate::state::Raster::unused(),
        })))
    }

    fn create_compute_pipeline(
        &self,
        _desc: &wgpu::ComputePipelineDescriptor<'_>,
    ) -> wgpu::custom::DispatchComputePipeline {
        self.0.report(unsupported("compute pipelines (WebGL2 has no compute shaders)"));
        wgpu::custom::DispatchComputePipeline::custom(unsupported::ComputePipeline)
    }

    unsafe fn create_pipeline_cache(
        &self,
        _desc: &wgpu::PipelineCacheDescriptor<'_>,
    ) -> wgpu::custom::DispatchPipelineCache {
        self.0.report(unsupported("pipeline caches"));
        wgpu::custom::DispatchPipelineCache::custom(unsupported::PipelineCache)
    }

    fn create_buffer(&self, desc: &wgpu::BufferDescriptor<'_>) -> wgpu::custom::DispatchBuffer {
        let target = if desc.usage.contains(wgpu::BufferUsages::INDEX) {
            glow::ELEMENT_ARRAY_BUFFER
        } else {
            glow::ARRAY_BUFFER
        };
        let raw = self.0.with(|gl, rt| {
            // SAFETY: a new buffer on this context.
            let raw = unsafe { gl.create_buffer() }.expect("integra-webgl: a buffer");
            if !desc.mapped_at_creation {
                rt.state.buffer(gl, target, raw);
                allocate(gl, target, desc.size, desc.usage);
            }
            raw
        });
        let map = if desc.mapped_at_creation {
            Mapping { data: Some(vec![0; desc.size as usize].into_boxed_slice()), write: true, unallocated: true }
        } else {
            Mapping::default()
        };
        wgpu::custom::DispatchBuffer::custom(Buffer(Arc::new(BufferInner {
            shared: self.0.clone(),
            raw,
            target,
            size: desc.size,
            map: Lock::new(map),
        })))
    }

    fn create_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> wgpu::custom::DispatchTexture {
        wgpu::custom::DispatchTexture::custom(Texture(Arc::new(self.create_texture_inner(desc))))
    }

    fn create_external_texture(
        &self,
        _desc: &wgpu::ExternalTextureDescriptor<'_>,
        _planes: &[&wgpu::TextureView],
    ) -> wgpu::custom::DispatchExternalTexture {
        self.0.report(unsupported("external textures"));
        wgpu::custom::DispatchExternalTexture::custom(unsupported::ExternalTexture)
    }

    fn create_blas(
        &self,
        _desc: &wgpu::CreateBlasDescriptor<'_>,
        _sizes: wgpu::BlasGeometrySizeDescriptors,
    ) -> (Option<u64>, wgpu::custom::DispatchBlas) {
        self.0.report(unsupported("ray tracing"));
        (None, wgpu::custom::DispatchBlas::custom(unsupported::Blas))
    }

    fn create_tlas(&self, _desc: &wgpu::CreateTlasDescriptor<'_>) -> wgpu::custom::DispatchTlas {
        self.0.report(unsupported("ray tracing"));
        wgpu::custom::DispatchTlas::custom(unsupported::Tlas)
    }

    fn create_sampler(&self, desc: &wgpu::SamplerDescriptor<'_>) -> wgpu::custom::DispatchSampler {
        let raw = self.0.with(|gl, _| {
            // SAFETY: a new sampler on this context.
            let raw = unsafe { gl.create_sampler() }.expect("integra-webgl: a sampler");
            resource::sampler_parameters(gl, raw, desc);
            raw
        });
        wgpu::custom::DispatchSampler::custom(Sampler(Arc::new(SamplerInner { shared: self.0.clone(), raw })))
    }

    fn create_query_set(&self, _desc: &wgpu::QuerySetDescriptor<'_>) -> wgpu::custom::DispatchQuerySet {
        self.0.report(unsupported("queries"));
        wgpu::custom::DispatchQuerySet::custom(unsupported::QuerySet)
    }

    fn create_command_encoder(
        &self,
        _desc: &wgpu::CommandEncoderDescriptor<'_>,
    ) -> wgpu::custom::DispatchCommandEncoder {
        wgpu::custom::DispatchCommandEncoder::custom(CommandEncoder::new(self.0.clone()))
    }

    fn create_render_bundle_encoder(
        &self,
        _desc: &wgpu::RenderBundleEncoderDescriptor<'_>,
    ) -> wgpu::custom::DispatchRenderBundleEncoder {
        wgpu::custom::DispatchRenderBundleEncoder::custom(RenderBundleEncoder::new(self.0.clone()))
    }

    fn set_device_lost_callback(&self, device_lost_callback: BoxDeviceLostCallback) {
        *self.0.lost.lock() = Some(device_lost_callback);
    }

    fn on_uncaptured_error(&self, handler: Arc<dyn wgpu::UncapturedErrorHandler>) {
        self.0.errors.lock().handler = Some(handler);
    }

    fn push_error_scope(&self, filter: wgpu::ErrorFilter) -> u32 {
        let mut errors = self.0.errors.lock();
        errors.scopes.push((filter, None));
        errors.scopes.len() as u32 - 1
    }

    fn pop_error_scope(&self, index: u32) -> std::pin::Pin<Box<dyn wgpu::custom::PopErrorScopeFuture>> {
        let mut errors = self.0.errors.lock();
        assert_eq!(errors.scopes.len() as u32, index + 1, "integra-webgl: error scopes pop in order");
        let (_, error) = errors.scopes.pop().expect("an error scope");
        Box::pin(std::future::ready(error))
    }

    unsafe fn start_graphics_debugger_capture(&self) {}

    unsafe fn stop_graphics_debugger_capture(&self) {}

    fn poll(&self, poll_type: wgpu::wgt::PollType<u64>) -> Result<wgpu::PollStatus, wgpu::PollError> {
        let wait = matches!(poll_type, wgpu::wgt::PollType::Wait { .. });
        self.0.poll(wait);
        Ok(wgpu::PollStatus::QueueEmpty)
    }

    fn get_internal_counters(&self) -> wgpu::InternalCounters {
        wgpu::InternalCounters::default()
    }

    fn generate_allocator_report(&self) -> Option<wgpu::AllocatorReport> {
        None
    }

    fn destroy(&self) {}
}

/// Give the bound buffer its storage, zeroed (as wgpu promises).
fn allocate(gl: &glow::Context, target: u32, size: u64, usage: wgpu::BufferUsages) {
    let hint = if usage.contains(wgpu::BufferUsages::MAP_READ) { glow::STREAM_READ } else { glow::DYNAMIC_DRAW };
    // SAFETY: the buffer is bound to `target`.
    unsafe {
        // WebGL zeroes new storage by itself.
        #[cfg(target_arch = "wasm32")]
        gl.buffer_data_size(target, size as i32, hint);
        #[cfg(not(target_arch = "wasm32"))]
        gl.buffer_data_u8_slice(target, &vec![0; size as usize], hint);
    }
}

impl wgpu::custom::BufferInterface for Buffer {
    fn map_async(&self, mode: wgpu::MapMode, range: std::ops::Range<wgpu::BufferAddress>, callback: BufferMapCallback) {
        self.0.shared.runtime.lock().maps.push(PendingMap { buffer: self.0.clone(), mode, range, callback });
    }

    fn get_mapped_range(
        &self,
        sub_range: std::ops::Range<wgpu::BufferAddress>,
    ) -> Result<wgpu::custom::DispatchBufferMappedRange, wgpu::MapRangeError> {
        let mut map = self.0.map.lock();
        let data = map.data.as_mut().expect("integra-webgl: the buffer is not mapped");
        let range = &mut data[sub_range.start as usize..sub_range.end as usize];
        let ptr = std::ptr::NonNull::new(range.as_mut_ptr()).unwrap_or(std::ptr::NonNull::dangling());
        Ok(wgpu::custom::DispatchBufferMappedRange::custom(resource::MappedRange {
            ptr,
            len: range.len(),
            _buffer: self.0.clone(),
        }))
    }

    fn unmap(&self) {
        let mapping = std::mem::take(&mut *self.0.map.lock());
        let (Some(data), true) = (mapping.data, mapping.write) else { return };
        let buffer = &self.0;
        buffer.shared.with(|gl, rt| {
            rt.state.buffer(gl, buffer.target, buffer.raw);
            // SAFETY: the buffer is bound to its target.
            unsafe {
                if mapping.unallocated {
                    gl.buffer_data_u8_slice(buffer.target, &data, glow::DYNAMIC_DRAW);
                } else {
                    gl.buffer_sub_data_u8_slice(buffer.target, 0, &data);
                }
            }
        });
    }

    fn destroy(&self) {}
}

impl wgpu::custom::TextureInterface for Texture {
    fn create_view(&self, desc: &wgpu::TextureViewDescriptor<'_>) -> wgpu::custom::DispatchTextureView {
        if let Some(wgpu::TextureViewDimension::Cube | wgpu::TextureViewDimension::CubeArray) = desc.dimension {
            self.0.shared.report(unsupported("views of a texture's layers as a cube (they are an array)"));
        }
        wgpu::custom::DispatchTextureView::custom(resource::create_view(&self.0, desc))
    }

    fn destroy(&self) {}
}

impl wgpu::custom::TextureViewInterface for resource::TextureView {}
impl wgpu::custom::SamplerInterface for Sampler {}
impl wgpu::custom::BindGroupLayoutInterface for BindGroupLayout {}
impl wgpu::custom::BindGroupInterface for BindGroup {}
impl wgpu::custom::PipelineLayoutInterface for PipelineLayout {}

// ---- the queue ---------------------------------------------------------------------------------

#[derive(Debug)]
pub struct Queue(pub(crate) Arc<Shared>);

/// The bytes of a `write_buffer_with`, uploaded by `write_staging_buffer`.
#[derive(Debug)]
pub struct StagingBuffer(Box<[u8]>);

impl wgpu::custom::QueueWriteBufferInterface for StagingBuffer {
    fn len(&self) -> usize {
        self.0.len()
    }

    unsafe fn write_slice(&mut self) -> wgpu::WriteOnly<'_, [u8]> {
        wgpu::WriteOnly::from(&mut self.0[..])
    }
}

impl Queue {
    fn write(&self, buffer: &BufferInner, offset: u64, data: &[u8]) {
        self.0.with(|gl, rt| {
            rt.state.buffer(gl, buffer.target, buffer.raw);
            // SAFETY: the buffer is bound to its target; WebGL reads the bytes during the call.
            unsafe { gl.buffer_sub_data_u8_slice(buffer.target, offset as i32, data) };
        });
    }
}

impl wgpu::custom::QueueInterface for Queue {
    fn write_buffer(&self, buffer: &wgpu::custom::DispatchBuffer, offset: wgpu::BufferAddress, data: &[u8]) {
        self.write(resource::buffer(buffer), offset, data);
    }

    fn create_staging_buffer(&self, size: wgpu::BufferSize) -> Option<wgpu::custom::DispatchQueueWriteBuffer> {
        let staging = StagingBuffer(vec![0; size.get() as usize].into_boxed_slice());
        Some(wgpu::custom::DispatchQueueWriteBuffer::custom(staging))
    }

    fn validate_write_buffer(
        &self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _size: wgpu::BufferSize,
    ) -> Option<()> {
        Some(())
    }

    fn write_staging_buffer(
        &self,
        buffer: &wgpu::custom::DispatchBuffer,
        offset: wgpu::BufferAddress,
        staging_buffer: &wgpu::custom::DispatchQueueWriteBuffer,
    ) {
        let staging = staging_buffer.as_custom::<StagingBuffer>().expect("an integra-webgl staging buffer");
        self.write(resource::buffer(buffer), offset, &staging.0);
    }

    fn write_texture(
        &self,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) {
        let inner = resource::api_texture(texture.texture);
        let (raw, target) = match inner.transferable().and_then(|()| inner.raw_texture()) {
            Ok(texture) => texture,
            Err(error) => return self.0.report(error),
        };
        let region = crate::command::TextureRegion {
            raw,
            target,
            level: texture.mip_level,
            origin: texture.origin,
            format: inner.format,
        };
        let size = crate::command::clamp(inner, texture.mip_level, texture.origin, size);
        let Some(blocks) = BlockLayout::new(inner.format, size, layout) else {
            return self
                .0
                .report(format!("integra-webgl: write_texture into {:?} (no single copy aspect)", inner.format));
        };
        let needed = blocks.offset + blocks.source_len();
        if (data.len() as u64) < needed {
            return self.0.report(format!(
                "integra-webgl: write_texture: {needed} bytes needed for the copy, {} given",
                data.len()
            ));
        }
        if inner.format.is_compressed() {
            let blocks_data = blocks.pack(data);
            return self.0.with(|gl, rt| {
                rt.staging.fill(gl, &mut rt.state);
                rt.state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, None);
                rt.state.bind_texture(gl, SCRATCH_UNIT, target, raw);
                let data = glow::CompressedPixelUnpackData::Slice(&blocks_data);
                let extent = (size.width, size.height);
                upload::compressed_sub_image(
                    gl,
                    &region,
                    inner.desc.internal,
                    0,
                    size.depth_or_array_layers,
                    0,
                    extent,
                    data,
                );
            });
        }
        let block = blocks.block_bytes;
        let packed;
        let (bytes, layout) = if blocks.whole_rows() {
            (&data[blocks.offset as usize..needed as usize], layout)
        } else {
            packed = blocks.pack(data);
            (&packed[..], wgpu::TexelCopyBufferLayout::default())
        };
        self.0.with(|gl, rt| {
            let staging =
                (bytes.len() > STAGE_ABOVE).then(|| rt.staging.take(gl, &mut rt.state, bytes.len() as u64)).flatten();
            if let Some(buffer) = staging {
                // SAFETY: the staging buffer is bound for unpacking and holds as many bytes.
                unsafe { gl.buffer_sub_data_u8_slice(glow::PIXEL_UNPACK_BUFFER, 0, bytes) };
                let desc = inner.desc;
                rt.staging.fills.push(Fill { buffer, region, size, layout, block, desc });
                return;
            }
            rt.staging.fill(gl, &mut rt.state);
            let state = &mut rt.state;
            execute::unpack_layout(gl, state, layout, size, block);
            state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, None);
            state.bind_texture(gl, SCRATCH_UNIT, target, raw);
            execute::sub_image(gl, &region, size, inner.desc, glow::PixelUnpackData::Slice(Some(bytes)));
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn copy_external_image_to_texture(
        &self,
        _source: &wgpu::CopyExternalImageSourceInfo,
        _dest: wgpu::CopyExternalImageDestInfo<&wgpu::Texture>,
        _size: wgpu::Extent3d,
    ) {
        self.0.report(unsupported("external image copies"));
    }

    fn submit(&self, command_buffers: &mut dyn Iterator<Item = wgpu::custom::DispatchCommandBuffer>) -> u64 {
        let shared = &self.0;
        let mut lists = Vec::new();
        for buffer in command_buffers {
            let buffer = buffer.as_custom::<CommandBuffer>().expect("an integra-webgl command buffer");
            if let Some(list) = buffer.list.lock().take() {
                lists.push(list);
            }
        }
        let (index, done, failures) = shared.with(|gl, rt| {
            rt.staging.fill(gl, &mut rt.state);
            for list in &lists {
                execute::run(gl, rt, list);
            }
            shared.collect_garbage(gl, rt);
            rt.staging.trim(gl, &mut rt.state);
            for vao in rt.vaos.sweep(rt.submissions) {
                rt.state.forget_vertex_array(vao);
                // SAFETY: a vertex array of ours that the cache no longer holds.
                unsafe { gl.delete_vertex_array(vao) };
            }
            rt.submissions += 1;
            (rt.submissions, shared.finish_maps(gl, rt), std::mem::take(&mut rt.failures))
        });
        for failure in failures {
            shared.report(failure);
        }
        {
            let mut pool = shared.pool.lock();
            for mut list in lists {
                list.clear();
                pool.push(list);
            }
        }
        for callback in done {
            callback();
        }
        index
    }

    fn get_timestamp_period(&self) -> f32 {
        1.0
    }

    fn on_submitted_work_done(&self, callback: BoxSubmittedWorkDoneCallback) {
        self.0.runtime.lock().work_done.push(callback);
    }

    fn compact_blas(&self, _blas: &wgpu::custom::DispatchBlas) -> (Option<u64>, wgpu::custom::DispatchBlas) {
        self.0.report(unsupported("ray tracing"));
        (None, wgpu::custom::DispatchBlas::custom(unsupported::Blas))
    }

    fn present(&self, detail: &wgpu::custom::DispatchSurfaceOutputDetail) {
        #[cfg(target_arch = "wasm32")]
        detail.as_custom::<crate::surface::SurfaceOutput>().expect("an integra-webgl surface texture").present(&self.0);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = detail;
            unreachable!("integra-webgl has no surfaces natively")
        }
    }
}
