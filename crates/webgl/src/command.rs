//! Recording: command encoders, render passes and render bundles write a compact list of
//! [`Command`]s that `Queue::submit` carries out (`execute.rs`). Recording keeps wgpu's ordering
//! (a `write_buffer` before a submit is seen by it) and does the work that does not need the
//! context: bind groups are resolved to the binding slots of the pipeline's layout, `first_instance`
//! and `base_vertex` are folded into the vertex buffer offsets, and a draw's vertex input becomes
//! the key of a cached vertex array. Commands carry raw GL names; what must outlive them is held by
//! the bind groups and bundles they came from (see `resource.rs`).

use crate::caps::{MAX_BIND_GROUPS, MAX_COLOR_ATTACHMENTS, MAX_TEXTURE_SLOTS, MAX_VERTEX_BUFFERS};
use crate::device::{Shared, unsupported};
use crate::resource::{
    self, Aspect, Attachment, BindGroup, BindGroupData, BufferInner, Resource, TextureBinding, TextureInner,
};
use crate::shader::{Pipeline, RenderPipeline};
use crate::sync::Lock;
use crate::vertex::VertexKey;
use std::sync::Arc;

/// Dynamic offsets one bind group may take.
const MAX_DYNAMIC_OFFSETS: usize = 8;

#[derive(Debug)]
pub(crate) enum Command {
    /// Start the pass `passes[index]`: bind its framebuffer, reset what wgpu's GL backend resets,
    /// clear.
    BeginPass(u32),
    /// Resolve and invalidate what the current pass asks.
    EndPass,
    SetPipeline(u32),
    Uniform {
        slot: u8,
        buffer: glow::Buffer,
        offset: u32,
        size: u32,
    },
    Texture {
        unit: u8,
        binding: TextureBinding,
    },
    Sampler {
        unit: u8,
        sampler: Option<glow::Sampler>,
    },
    /// Bind the vertex array for `vertex_keys[index]`.
    Vertex(u32),
    Viewport {
        rect: [i32; 4],
        depth: [f32; 2],
    },
    Scissor([i32; 4]),
    BlendConstant([f32; 4]),
    StencilReference(u32),
    Draw {
        first_vertex: u32,
        count: u32,
        first_instance: u32,
        instances: u32,
    },
    DrawIndexed {
        index_type: u32,
        count: u32,
        offset: u32,
        first_instance: u32,
        instances: u32,
    },
    Bundle(u32),
    Copy(u32),
    ClearBuffer {
        buffer: glow::Buffer,
        target: u32,
        offset: u32,
        size: u32,
    },
}

/// Commands and the side tables their larger operands live in.
#[derive(Debug, Default)]
pub(crate) struct CommandList {
    pub(crate) commands: Vec<Command>,
    pub(crate) pipelines: Vec<Arc<Pipeline>>,
    pub(crate) vertex_keys: Vec<VertexKey>,
    pub(crate) passes: Vec<PassDesc>,
    pub(crate) bundles: Vec<Arc<BundleData>>,
    pub(crate) copies: Vec<Copy>,
}

impl CommandList {
    /// Empty it, keeping its allocations for the next encoder.
    pub(crate) fn clear(&mut self) {
        self.commands.clear();
        self.pipelines.clear();
        self.vertex_keys.clear();
        self.passes.clear();
        self.bundles.clear();
        self.copies.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ClearColor {
    Float([f32; 4]),
    Uint([u32; 4]),
    Sint([i32; 4]),
}

/// The attachments of a framebuffer: per colour slot the image and (for the multisampled
/// render-to-texture extension) its sample count, and the depth/stencil attachment point and
/// image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct FramebufferKey {
    pub(crate) colors: [Option<(Attachment, u8)>; MAX_COLOR_ATTACHMENTS],
    pub(crate) color_count: u8,
    pub(crate) depth: Option<(u32, Attachment)>,
}

impl FramebufferKey {
    pub(crate) fn single(attachment: Attachment) -> FramebufferKey {
        let mut colors = [None; MAX_COLOR_ATTACHMENTS];
        colors[0] = Some((attachment, 1));
        FramebufferKey { colors, color_count: 1, depth: None }
    }

    /// The key with every texture attachment at level 0: attachment sets with the same shape
    /// differ only in mip levels (a mip chain rendered level by level) and share a framebuffer.
    pub(crate) fn shape(&self) -> FramebufferKey {
        let level0 = |attachment: Attachment| match attachment {
            Attachment::Texture { raw, target, layer, .. } => Attachment::Texture { raw, target, level: 0, layer },
            renderbuffer => renderbuffer,
        };
        FramebufferKey {
            colors: self.colors.map(|color| color.map(|(attachment, samples)| (level0(attachment), samples))),
            color_count: self.color_count,
            depth: self.depth.map(|(point, attachment)| (point, level0(attachment))),
        }
    }

    pub(crate) fn uses(&self, raw: Attachment) -> bool {
        let same = |a: &Attachment| match (a, &raw) {
            (Attachment::Texture { raw: a, .. }, Attachment::Texture { raw: b, .. }) => a == b,
            (Attachment::Renderbuffer(a), Attachment::Renderbuffer(b)) => a == b,
            _ => false,
        };
        self.colors.iter().flatten().any(|(a, _)| same(a)) || self.depth.is_some_and(|(_, a)| same(&a))
    }
}

#[derive(Debug)]
pub(crate) struct PassDesc {
    pub(crate) framebuffer: FramebufferKey,
    pub(crate) size: (u32, u32),
    /// Per colour slot, the clear its load op asks for.
    pub(crate) clears: [Option<ClearColor>; MAX_COLOR_ATTACHMENTS],
    pub(crate) clear_depth: Option<f32>,
    pub(crate) clear_stencil: Option<u32>,
    /// Per colour slot, the image it resolves into.
    pub(crate) resolves: [Option<Attachment>; MAX_COLOR_ATTACHMENTS],
    /// Attachment points whose contents are discarded at the end.
    pub(crate) invalidate: Vec<u32>,
}

/// An image region of a copy.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextureRegion {
    pub(crate) raw: glow::Texture,
    pub(crate) target: u32,
    pub(crate) level: u32,
    pub(crate) origin: wgpu::Origin3d,
    pub(crate) format: wgpu::TextureFormat,
}

#[derive(Debug)]
pub(crate) enum Copy {
    BufferToBuffer {
        src: glow::Buffer,
        src_target: u32,
        dst: glow::Buffer,
        dst_target: u32,
        src_offset: u64,
        dst_offset: u64,
        size: u64,
    },
    BufferToTexture {
        src: glow::Buffer,
        layout: wgpu::TexelCopyBufferLayout,
        dst: TextureRegion,
        size: wgpu::Extent3d,
    },
    TextureToBuffer {
        src: TextureRegion,
        dst: glow::Buffer,
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    },
    TextureToTexture {
        src: TextureRegion,
        dst: TextureRegion,
        size: wgpu::Extent3d,
    },
    /// `clear_texture`: each image cleared to zero through a framebuffer.
    ClearTexture {
        images: Vec<Attachment>,
        /// The attachment point the images take (a colour, depth or stencil one).
        point: u32,
        sample: Option<wgpu::TextureSampleType>,
    },
}

// ---- command encoders --------------------------------------------------------------------------

#[derive(Debug, Default)]
pub(crate) struct EncoderInner {
    list: CommandList,
    pass_open: bool,
}

impl EncoderInner {
    fn list(&mut self) -> &mut CommandList {
        assert!(!self.pass_open, "integra-webgl: the encoder is locked while a pass is open");
        &mut self.list
    }
}

#[derive(Debug)]
pub struct CommandEncoder {
    pub(crate) shared: Arc<Shared>,
    pub(crate) inner: Arc<Lock<EncoderInner>>,
}

impl CommandEncoder {
    pub(crate) fn new(shared: Arc<Shared>) -> CommandEncoder {
        let list = shared.pool.lock().pop().unwrap_or_default();
        CommandEncoder { shared, inner: Arc::new(Lock::new(EncoderInner { list, pass_open: false })) }
    }

    fn copy(&self, copy: Copy) {
        let mut inner = self.inner.lock();
        let list = inner.list();
        list.commands.push(Command::Copy(list.copies.len() as u32));
        list.copies.push(copy);
    }
}

fn region(texture: &TextureInner, info: &wgpu::TexelCopyTextureInfo<'_>) -> Result<TextureRegion, String> {
    let (raw, target) = texture.raw_texture()?;
    Ok(TextureRegion { raw, target, level: info.mip_level, origin: info.origin, format: texture.format })
}

/// GL reads texels back only through a framebuffer, which compressed images cannot be.
fn readable(texture: &TextureInner) -> Result<(), String> {
    if texture.format.is_compressed() {
        return Err(format!(
            "integra-webgl: copies out of a compressed texture ({:?}): WebGL2 cannot read one",
            texture.format
        ));
    }
    Ok(())
}

/// A copy's size, clipped to the mip level (for block-compressed sizes that overhang it).
pub(crate) fn clamp(
    texture: &TextureInner,
    level: u32,
    origin: wgpu::Origin3d,
    size: wgpu::Extent3d,
) -> wgpu::Extent3d {
    let (width, height) = texture.level_size(level);
    wgpu::Extent3d {
        width: size.width.min(width.saturating_sub(origin.x)),
        height: size.height.min(height.saturating_sub(origin.y)),
        depth_or_array_layers: size.depth_or_array_layers,
    }
}

/// The clear of `range` of `texture`: every image it covers, cleared through a framebuffer, so
/// only formats WebGL2 renders to can be cleared.
fn clear_images(shared: &Shared, texture: &TextureInner, range: &wgpu::ImageSubresourceRange) -> Result<Copy, String> {
    let format = texture.format;
    let renderable = matches!(texture.raw, resource::Raw::Renderbuffer(_))
        || shared.caps.format_features(format).allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            && texture.samples == 1;
    if !renderable {
        return Err(unsupported(&format!("clear_texture of {format:?} (WebGL2 cannot render to it)")));
    }
    let aspect = Aspect::new(format, range.aspect);
    let point = match aspect {
        Aspect::Color => glow::COLOR_ATTACHMENT0,
        Aspect::Depth => glow::DEPTH_ATTACHMENT,
        Aspect::Stencil => glow::STENCIL_ATTACHMENT,
        Aspect::DepthStencil => glow::DEPTH_STENCIL_ATTACHMENT,
    };
    let mips =
        range.base_mip_level..range.mip_level_count.map_or(texture.mip_level_count, |n| range.base_mip_level + n);
    let layers = range.base_array_layer
        ..range.array_layer_count.map_or(texture.array_layer_count, |n| range.base_array_layer + n);
    let images = match texture.raw {
        resource::Raw::Renderbuffer(raw) => vec![Attachment::Renderbuffer(raw)],
        resource::Raw::Texture { raw, target } => mips
            .flat_map(|level| {
                let layers = if target == glow::TEXTURE_3D {
                    0..(texture.size.depth_or_array_layers >> level).max(1)
                } else {
                    layers.clone()
                };
                layers.map(move |layer| Attachment::Texture {
                    raw,
                    target,
                    level,
                    layer: (target != glow::TEXTURE_2D).then_some(layer),
                })
            })
            .collect(),
    };
    Ok(Copy::ClearTexture { images, point, sample: format.sample_type(None, None) })
}

impl wgpu::custom::CommandEncoderInterface for CommandEncoder {
    fn copy_buffer_to_buffer(
        &self,
        source: &wgpu::custom::DispatchBuffer,
        source_offset: wgpu::BufferAddress,
        destination: &wgpu::custom::DispatchBuffer,
        destination_offset: wgpu::BufferAddress,
        copy_size: Option<wgpu::BufferAddress>,
    ) {
        let (src, dst) = (resource::buffer(source), resource::buffer(destination));
        let size = copy_size.unwrap_or(src.size - source_offset);
        self.copy(Copy::BufferToBuffer {
            src: src.raw,
            src_target: src.target,
            dst: dst.raw,
            dst_target: dst.target,
            src_offset: source_offset,
            dst_offset: destination_offset,
            size,
        });
    }

    fn copy_buffer_to_texture(
        &self,
        source: wgpu::TexelCopyBufferInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) {
        let texture = resource::api_texture(destination.texture);
        match texture.transferable().and_then(|()| region(texture, &destination)) {
            Ok(dst) => self.copy(Copy::BufferToTexture {
                src: resource::api_buffer(source.buffer).raw,
                layout: source.layout,
                dst,
                size: clamp(texture, destination.mip_level, destination.origin, copy_size),
            }),
            Err(error) => self.shared.report(error),
        }
    }

    fn copy_texture_to_buffer(
        &self,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyBufferInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) {
        let texture = resource::api_texture(source.texture);
        let readable = readable(texture).and_then(|()| texture.transferable());
        match readable.and_then(|()| region(texture, &source)) {
            Ok(src) => self.copy(Copy::TextureToBuffer {
                src,
                dst: resource::api_buffer(destination.buffer).raw,
                layout: destination.layout,
                size: clamp(texture, source.mip_level, source.origin, copy_size),
            }),
            Err(error) => self.shared.report(error),
        }
    }

    fn copy_texture_to_texture(
        &self,
        source: wgpu::TexelCopyTextureInfo<'_>,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        copy_size: wgpu::Extent3d,
    ) {
        let (src, dst) = (resource::api_texture(source.texture), resource::api_texture(destination.texture));
        let size = clamp(src, source.mip_level, source.origin, copy_size);
        let size = clamp(dst, destination.mip_level, destination.origin, size);
        let regions = readable(src).and_then(|()| Ok((region(src, &source)?, region(dst, &destination)?)));
        match regions {
            Ok((src, dst)) => self.copy(Copy::TextureToTexture { src, dst, size }),
            Err(error) => self.shared.report(error),
        }
    }

    fn begin_compute_pass(&self, _desc: &wgpu::ComputePassDescriptor<'_>) -> wgpu::custom::DispatchComputePass {
        self.shared.report(unsupported("compute passes (WebGL2 has no compute shaders)"));
        wgpu::custom::DispatchComputePass::custom(crate::unsupported::ComputePass)
    }

    fn begin_render_pass(&self, desc: &wgpu::RenderPassDescriptor<'_>) -> wgpu::custom::DispatchRenderPass {
        // The pass runs without what WebGL2 lacks.
        if desc.timestamp_writes.is_some() || desc.occlusion_query_set.is_some() {
            self.shared.report(unsupported("queries"));
        }
        if desc.multiview_mask.is_some() {
            self.shared.report(unsupported("multiview"));
        }
        let pass = pass_desc(&self.shared, desc);
        let mut list = {
            let mut inner = self.inner.lock();
            let list = std::mem::take(inner.list());
            inner.pass_open = true;
            list
        };
        list.commands.push(Command::BeginPass(list.passes.len() as u32));
        list.passes.push(pass);
        wgpu::custom::DispatchRenderPass::custom(RenderPass {
            shared: self.shared.clone(),
            encoder: self.inner.clone(),
            list,
            recorder: Recorder::default(),
        })
    }

    fn finish(&mut self) -> wgpu::custom::DispatchCommandBuffer {
        let list = std::mem::take(self.inner.lock().list());
        wgpu::custom::DispatchCommandBuffer::custom(CommandBuffer { list: Lock::new(Some(list)) })
    }

    fn clear_texture(&self, texture: &wgpu::custom::DispatchTexture, range: &wgpu::ImageSubresourceRange) {
        let texture = &texture.as_custom::<crate::resource::Texture>().expect("an integra-webgl texture").0;
        match clear_images(&self.shared, texture, range) {
            Ok(copy) => self.copy(copy),
            Err(error) => self.shared.report(error),
        }
    }

    fn clear_buffer(
        &self,
        buffer: &wgpu::custom::DispatchBuffer,
        offset: wgpu::BufferAddress,
        size: Option<wgpu::BufferAddress>,
    ) {
        let buffer = resource::buffer(buffer);
        let size = size.unwrap_or(buffer.size - offset);
        let mut inner = self.inner.lock();
        inner.list().commands.push(Command::ClearBuffer {
            buffer: buffer.raw,
            target: buffer.target,
            offset: offset as u32,
            size: size as u32,
        });
    }

    fn insert_debug_marker(&self, _label: &str) {}

    fn push_debug_group(&self, _label: &str) {}

    fn pop_debug_group(&self) {}

    fn write_timestamp(&self, _query_set: &wgpu::custom::DispatchQuerySet, _query_index: u32) {
        self.shared.report(unsupported("queries"));
    }

    fn resolve_query_set(
        &self,
        _query_set: &wgpu::custom::DispatchQuerySet,
        _first_query: u32,
        _query_count: u32,
        _destination: &wgpu::custom::DispatchBuffer,
        _destination_offset: wgpu::BufferAddress,
    ) {
        self.shared.report(unsupported("queries"))
    }

    fn mark_acceleration_structures_built<'a>(
        &self,
        _blas: &mut dyn Iterator<Item = &'a wgpu::Blas>,
        _tlas: &mut dyn Iterator<Item = &'a wgpu::Tlas>,
    ) {
        self.shared.report(unsupported("ray tracing"))
    }

    fn build_acceleration_structures<'a>(
        &self,
        _blas: &mut dyn Iterator<Item = &'a wgpu::BlasBuildEntry<'a>>,
        _tlas: &mut dyn Iterator<Item = &'a wgpu::Tlas>,
    ) {
        self.shared.report(unsupported("ray tracing"))
    }

    fn transition_resources<'a>(
        &mut self,
        _buffer_transitions: &mut dyn Iterator<Item = wgpu::wgt::BufferTransition<&'a wgpu::custom::DispatchBuffer>>,
        _texture_transitions: &mut dyn Iterator<Item = wgpu::wgt::TextureTransition<&'a wgpu::custom::DispatchTexture>>,
    ) {
        // GL synchronizes everything this backend does by itself.
    }
}

/// A pass's framebuffer, clears, resolves and discards, as wgpu's GL backend sets them up.
fn pass_desc(shared: &Shared, desc: &wgpu::RenderPassDescriptor<'_>) -> PassDesc {
    assert!(desc.color_attachments.len() <= MAX_COLOR_ATTACHMENTS, "integra-webgl: too many colour attachments");
    let mut framebuffer = FramebufferKey { color_count: desc.color_attachments.len() as u8, ..Default::default() };
    let mut clears = [None; MAX_COLOR_ATTACHMENTS];
    let mut resolves = [None; MAX_COLOR_ATTACHMENTS];
    let mut invalidate = Vec::new();
    let mut size = None;
    for (i, attachment) in desc.color_attachments.iter().enumerate() {
        let Some(attachment) = attachment else { continue };
        let view = resource::view(attachment.view);
        size.get_or_insert(view.texture.level_size(view.mips.start));
        let discard = attachment.ops.store == wgpu::StoreOp::Discard;
        let point = glow::COLOR_ATTACHMENT0 + i as u32;
        // With the multisampled render-to-texture extension, a transient multisampled target
        // renders straight into its resolve texture (attachment 0 only, as the extension says).
        let resolve = attachment.resolve_target.map(resource::view);
        match resolve {
            Some(target)
                if shared.caps.private.multisampled_render_to_texture
                    && matches!(target.texture.raw, resource::Raw::Texture { .. })
                    && discard
                    && i == 0 =>
            {
                let samples = view.texture.samples as u8;
                framebuffer.colors[i] = Some((target.attachment(None), samples));
            }
            _ => {
                framebuffer.colors[i] = Some((view.attachment(attachment.depth_slice), 1));
                resolves[i] = resolve.map(|target| target.attachment(None));
                if discard {
                    invalidate.push(point);
                }
            }
        }
        if let wgpu::LoadOp::Clear(c) = attachment.ops.load {
            clears[i] = Some(match view.texture.format.sample_type(None, None) {
                Some(wgpu::TextureSampleType::Uint) => {
                    ClearColor::Uint([c.r as u32, c.g as u32, c.b as u32, c.a as u32])
                }
                Some(wgpu::TextureSampleType::Sint) => {
                    ClearColor::Sint([c.r as i32, c.g as i32, c.b as i32, c.a as i32])
                }
                _ => ClearColor::Float([c.r as f32, c.g as f32, c.b as f32, c.a as f32]),
            });
        }
    }
    let (mut clear_depth, mut clear_stencil) = (None, None);
    if let Some(attachment) = &desc.depth_stencil_attachment {
        let view = resource::view(attachment.view);
        size.get_or_insert(view.texture.level_size(view.mips.start));
        let point = match view.aspect {
            Aspect::Depth => glow::DEPTH_ATTACHMENT,
            Aspect::Stencil => glow::STENCIL_ATTACHMENT,
            _ => glow::DEPTH_STENCIL_ATTACHMENT,
        };
        framebuffer.depth = Some((point, view.attachment(None)));
        if let Some(ops) = attachment.depth_ops
            && view.aspect.has_depth()
        {
            if let wgpu::LoadOp::Clear(value) = ops.load {
                clear_depth = Some(value);
            }
            if ops.store == wgpu::StoreOp::Discard {
                invalidate.push(glow::DEPTH_ATTACHMENT);
            }
        }
        if let Some(ops) = attachment.stencil_ops
            && view.aspect.has_stencil()
        {
            if let wgpu::LoadOp::Clear(value) = ops.load {
                clear_stencil = Some(value);
            }
            if ops.store == wgpu::StoreOp::Discard {
                invalidate.push(glow::STENCIL_ATTACHMENT);
            }
        }
    }
    PassDesc {
        framebuffer,
        size: size.expect("integra-webgl: a render pass needs an attachment"),
        clears,
        clear_depth,
        clear_stencil,
        resolves,
        invalidate,
    }
}

#[derive(Debug)]
pub struct CommandBuffer {
    pub(crate) list: Lock<Option<CommandList>>,
}

impl wgpu::custom::CommandBufferInterface for CommandBuffer {}

// ---- the draw state recorder -------------------------------------------------------------------

/// The pass state a draw depends on, turned into commands only when a draw needs them.
#[derive(Default)]
struct Recorder {
    pipeline: Option<Arc<Pipeline>>,
    groups: [Option<(Arc<BindGroupData>, [u32; MAX_DYNAMIC_OFFSETS])>; MAX_BIND_GROUPS],
    /// Groups set (or invalidated by a layout change) since the last draw.
    dirty_groups: u8,
    /// Samplers by the layout's sampler slots, from the groups.
    sampler_slots: [Option<glow::Sampler>; MAX_TEXTURE_SLOTS],
    /// Per texture unit, the sampler last bound (`None`: not known).
    unit_samplers: [Option<Option<glow::Sampler>>; MAX_TEXTURE_SLOTS],
    samplers_dirty: bool,
    vertex: [Option<(glow::Buffer, u64)>; MAX_VERTEX_BUFFERS],
    index: Option<(glow::Buffer, u64, wgpu::IndexFormat)>,
    vertex_dirty: bool,
    /// The first instance and base vertex the last vertex array was made for.
    vertex_from: (u32, i32),
    last_vertex: Option<VertexKey>,
}

impl Recorder {
    fn set_pipeline(&mut self, list: &mut CommandList, pipeline: &RenderPipeline) {
        let pipeline = &pipeline.0;
        if self.pipeline.as_ref().is_some_and(|p| Arc::ptr_eq(p, pipeline)) {
            return;
        }
        match &self.pipeline {
            Some(previous) => {
                if !Arc::ptr_eq(&previous.layout, &pipeline.layout) {
                    self.dirty_groups = !0;
                }
                if previous.vertex_id != pipeline.vertex_id {
                    self.vertex_dirty = true;
                }
            }
            None => {
                self.dirty_groups = !0;
                self.vertex_dirty = true;
            }
        }
        self.samplers_dirty = true;
        list.commands.push(Command::SetPipeline(list.pipelines.len() as u32));
        list.pipelines.push(pipeline.clone());
        self.pipeline = Some(pipeline.clone());
    }

    fn set_bind_group(&mut self, index: u32, group: Option<&wgpu::custom::DispatchBindGroup>, offsets: &[u32]) {
        let group = group.map(|group| {
            let data = group.as_custom::<BindGroup>().expect("an integra-webgl bind group").0.clone();
            assert!(offsets.len() <= MAX_DYNAMIC_OFFSETS, "integra-webgl: too many dynamic offsets");
            let mut fixed = [0; MAX_DYNAMIC_OFFSETS];
            fixed[..offsets.len()].copy_from_slice(offsets);
            (data, fixed)
        });
        self.groups[index as usize] = group;
        self.dirty_groups |= 1 << index;
    }

    fn set_vertex_buffer(&mut self, slot: u32, buffer: Option<&BufferInner>, offset: u64) {
        assert!(
            (slot as usize) < MAX_VERTEX_BUFFERS,
            "integra-webgl: at most {MAX_VERTEX_BUFFERS} vertex buffer slots"
        );
        self.vertex[slot as usize] = buffer.map(|b| (b.raw, offset));
        self.vertex_dirty = true;
    }

    fn set_index_buffer(&mut self, buffer: &BufferInner, format: wgpu::IndexFormat, offset: u64) {
        self.index = Some((buffer.raw, offset, format));
        self.vertex_dirty = true;
    }

    /// Emit what the next draw needs; false if it cannot draw (no valid pipeline).
    fn flush(&mut self, list: &mut CommandList, first_instance: u32, base_vertex: i32) -> Result<bool, String> {
        let Some(pipeline) = self.pipeline.clone() else { return Ok(false) };
        let Some(program) = pipeline.program.as_ref() else { return Ok(false) };
        if base_vertex != 0 && program.reads_vertex_index {
            return Err(unsupported("a base vertex for a shader that asks for the vertex index"));
        }
        if self.dirty_groups != 0 {
            for group in 0..MAX_BIND_GROUPS {
                if self.dirty_groups & (1 << group) == 0 {
                    continue;
                }
                let (Some((data, offsets)), Some(Some(slots))) =
                    (&self.groups[group], pipeline.layout.groups.get(group))
                else {
                    continue;
                };
                let mut dynamic = 0;
                for &(binding, resource) in data.entries.iter() {
                    let slot = slots.get(binding as usize).copied().unwrap_or(!0);
                    match resource {
                        Resource::Buffer { raw, offset, size, dynamic: is_dynamic } => {
                            let offset = if is_dynamic {
                                dynamic += 1;
                                offset + offsets[dynamic - 1]
                            } else {
                                offset
                            };
                            if slot != !0 {
                                list.commands.push(Command::Uniform { slot, buffer: raw, offset, size });
                            }
                        }
                        Resource::Texture(binding) if slot != !0 => {
                            list.commands.push(Command::Texture { unit: slot, binding });
                        }
                        Resource::Sampler(sampler) if slot != !0 => self.sampler_slots[slot as usize] = Some(sampler),
                        _ => {}
                    }
                }
            }
            self.dirty_groups = 0;
            self.samplers_dirty = true;
        }
        if self.samplers_dirty {
            for &(unit, slot) in &program.units {
                // A texture whose texels are only loaded takes no sampler: one left on its unit,
                // filtering what cannot be filtered, would have it read as black.
                let sampler = slot.and_then(|slot| self.sampler_slots[slot as usize]);
                if self.unit_samplers[unit as usize] != Some(sampler) {
                    self.unit_samplers[unit as usize] = Some(sampler);
                    list.commands.push(Command::Sampler { unit, sampler });
                }
            }
            self.samplers_dirty = false;
        }
        let instanced = pipeline.instance_mask != 0;
        let (made_instance, made_vertex) = self.vertex_from;
        if self.vertex_dirty || (instanced && first_instance != made_instance) || base_vertex != made_vertex {
            let mut key = VertexKey {
                layout: pipeline.vertex_id,
                len: pipeline.vertex.buffers.len() as u8,
                buffers: [None; MAX_VERTEX_BUFFERS],
                index: self.index.map(|i| i.0),
            };
            for (slot, layout) in pipeline.vertex.buffers.iter().enumerate() {
                if let (Some(layout), Some((buffer, offset))) = (layout, self.vertex[slot]) {
                    let from = if layout.instance { i64::from(first_instance) } else { i64::from(base_vertex) };
                    let start = offset as i64 + from * i64::from(layout.stride);
                    if !(0..=i64::from(i32::MAX)).contains(&start) {
                        return Err(format!("integra-webgl: vertex buffer {slot} is read from byte {start} on"));
                    }
                    key.buffers[slot] = Some((buffer, start as u32));
                }
            }
            if self.last_vertex != Some(key) {
                list.commands.push(Command::Vertex(list.vertex_keys.len() as u32));
                list.vertex_keys.push(key);
                self.last_vertex = Some(key);
            }
            self.vertex_dirty = false;
            self.vertex_from = (first_instance, base_vertex);
        }
        Ok(true)
    }

    fn draw(
        &mut self,
        list: &mut CommandList,
        vertices: std::ops::Range<u32>,
        instances: std::ops::Range<u32>,
    ) -> Result<(), String> {
        if self.flush(list, instances.start, 0)? {
            list.commands.push(Command::Draw {
                first_vertex: vertices.start,
                count: vertices.end - vertices.start,
                first_instance: instances.start,
                instances: instances.end - instances.start,
            });
        }
        Ok(())
    }

    fn draw_indexed(
        &mut self,
        list: &mut CommandList,
        indices: std::ops::Range<u32>,
        base_vertex: i32,
        instances: std::ops::Range<u32>,
    ) -> Result<(), String> {
        let Some((_, offset, format)) = self.index else {
            return Err("integra-webgl: an indexed draw without an index buffer".into());
        };
        if self.flush(list, instances.start, base_vertex)? {
            let (size, index_type) = match format {
                wgpu::IndexFormat::Uint16 => (2, glow::UNSIGNED_SHORT),
                wgpu::IndexFormat::Uint32 => (4, glow::UNSIGNED_INT),
            };
            list.commands.push(Command::DrawIndexed {
                index_type,
                count: indices.end - indices.start,
                offset: (offset + size * indices.start as u64) as u32,
                first_instance: instances.start,
                instances: instances.end - instances.start,
            });
        }
        Ok(())
    }
}

// ---- render passes -----------------------------------------------------------------------------

#[derive(Debug)]
pub struct RenderPass {
    shared: Arc<Shared>,
    encoder: Arc<Lock<EncoderInner>>,
    list: CommandList,
    recorder: Recorder,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recorder")
    }
}

impl Drop for RenderPass {
    fn drop(&mut self) {
        self.list.commands.push(Command::EndPass);
        let mut inner = self.encoder.lock();
        inner.list = std::mem::take(&mut self.list);
        inner.pass_open = false;
    }
}

fn pipeline(pipeline: &wgpu::custom::DispatchRenderPipeline) -> &RenderPipeline {
    pipeline.as_custom::<RenderPipeline>().expect("an integra-webgl render pipeline")
}

impl wgpu::custom::RenderPassInterface for RenderPass {
    fn set_pipeline(&mut self, pipeline: &wgpu::custom::DispatchRenderPipeline) {
        self.recorder.set_pipeline(&mut self.list, self::pipeline(pipeline));
    }

    fn set_bind_group(&mut self, index: u32, group: Option<&wgpu::custom::DispatchBindGroup>, offsets: &[u32]) {
        self.recorder.set_bind_group(index, group, offsets);
    }

    fn set_index_buffer(
        &mut self,
        buffer: &wgpu::custom::DispatchBuffer,
        index_format: wgpu::IndexFormat,
        offset: wgpu::BufferAddress,
        _size: Option<wgpu::BufferSize>,
    ) {
        self.recorder.set_index_buffer(resource::buffer(buffer), index_format, offset);
    }

    fn set_vertex_buffer(
        &mut self,
        slot: u32,
        buffer: Option<&wgpu::custom::DispatchBuffer>,
        offset: wgpu::BufferAddress,
        _size: Option<wgpu::BufferSize>,
    ) {
        self.recorder.set_vertex_buffer(slot, buffer.map(|b| &**resource::buffer(b)), offset);
    }

    fn set_immediates(&mut self, _offset: u32, _data: &[u8]) {
        self.shared.report(unsupported("immediates"))
    }

    fn set_blend_constant(&mut self, color: wgpu::Color) {
        let c = [color.r as f32, color.g as f32, color.b as f32, color.a as f32];
        self.list.commands.push(Command::BlendConstant(c));
    }

    fn set_scissor_rect(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.list.commands.push(Command::Scissor([x as i32, y as i32, width as i32, height as i32]));
    }

    fn set_viewport(&mut self, x: f32, y: f32, width: f32, height: f32, min_depth: f32, max_depth: f32) {
        // Whole pixels, as wgpu's GL backend passes them.
        let rect = [x as i32, y as i32, width as i32, height as i32];
        self.list.commands.push(Command::Viewport { rect, depth: [min_depth, max_depth] });
    }

    fn set_stencil_reference(&mut self, reference: u32) {
        self.list.commands.push(Command::StencilReference(reference));
    }

    fn draw(&mut self, vertices: std::ops::Range<u32>, instances: std::ops::Range<u32>) {
        if let Err(error) = self.recorder.draw(&mut self.list, vertices, instances) {
            self.shared.report(error);
        }
    }

    fn draw_indexed(&mut self, indices: std::ops::Range<u32>, base_vertex: i32, instances: std::ops::Range<u32>) {
        if let Err(error) = self.recorder.draw_indexed(&mut self.list, indices, base_vertex, instances) {
            self.shared.report(error);
        }
    }

    fn draw_mesh_tasks(&mut self, _x: u32, _y: u32, _z: u32) {
        self.shared.report(unsupported("mesh shaders"))
    }

    fn draw_indirect(&mut self, _buffer: &wgpu::custom::DispatchBuffer, _offset: wgpu::BufferAddress) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn draw_indexed_indirect(&mut self, _buffer: &wgpu::custom::DispatchBuffer, _offset: wgpu::BufferAddress) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn draw_mesh_tasks_indirect(&mut self, _buffer: &wgpu::custom::DispatchBuffer, _offset: wgpu::BufferAddress) {
        self.shared.report(unsupported("mesh shaders"))
    }

    fn multi_draw_indirect(
        &mut self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _count: u32,
    ) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn multi_draw_indexed_indirect(
        &mut self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _count: u32,
    ) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn multi_draw_indirect_count(
        &mut self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _count_buffer: &wgpu::custom::DispatchBuffer,
        _count_offset: wgpu::BufferAddress,
        _max_count: u32,
    ) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn multi_draw_mesh_tasks_indirect(
        &mut self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _count: u32,
    ) {
        self.shared.report(unsupported("mesh shaders"))
    }

    fn multi_draw_indexed_indirect_count(
        &mut self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _count_buffer: &wgpu::custom::DispatchBuffer,
        _count_offset: wgpu::BufferAddress,
        _max_count: u32,
    ) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn multi_draw_mesh_tasks_indirect_count(
        &mut self,
        _buffer: &wgpu::custom::DispatchBuffer,
        _offset: wgpu::BufferAddress,
        _count_buffer: &wgpu::custom::DispatchBuffer,
        _count_offset: wgpu::BufferAddress,
        _max_count: u32,
    ) {
        self.shared.report(unsupported("mesh shaders"))
    }

    fn insert_debug_marker(&mut self, _label: &str) {}

    fn push_debug_group(&mut self, _group_label: &str) {}

    fn pop_debug_group(&mut self) {}

    fn write_timestamp(&mut self, _query_set: &wgpu::custom::DispatchQuerySet, _query_index: u32) {
        self.shared.report(unsupported("queries"))
    }

    fn begin_occlusion_query(&mut self, _query_index: u32) {
        self.shared.report(unsupported("queries"))
    }

    fn end_occlusion_query(&mut self) {
        self.shared.report(unsupported("queries"))
    }

    fn begin_pipeline_statistics_query(&mut self, _query_set: &wgpu::custom::DispatchQuerySet, _query_index: u32) {
        self.shared.report(unsupported("queries"))
    }

    fn end_pipeline_statistics_query(&mut self) {
        self.shared.report(unsupported("queries"))
    }

    fn execute_bundles(&mut self, render_bundles: &mut dyn Iterator<Item = &wgpu::custom::DispatchRenderBundle>) {
        for bundle in render_bundles {
            let bundle = bundle.as_custom::<RenderBundle>().expect("an integra-webgl render bundle");
            self.list.commands.push(Command::Bundle(self.list.bundles.len() as u32));
            self.list.bundles.push(bundle.0.clone());
        }
        // As in WebGPU, a pass starts over after bundles: pipeline, bind groups and buffers are
        // set again, and what the bundles bound is no longer known here.
        self.recorder = Recorder::default();
    }
}

// ---- render bundles ----------------------------------------------------------------------------

/// What a bundle keeps alive besides its commands' pipelines.
#[derive(Debug)]
pub(crate) enum Kept {
    Group(#[allow(dead_code)] Arc<BindGroupData>),
    Buffer(#[allow(dead_code)] Arc<BufferInner>),
}

#[derive(Debug)]
pub(crate) struct BundleData {
    pub(crate) list: CommandList,
    pub(crate) _kept: Vec<Kept>,
}

#[derive(Debug)]
pub struct RenderBundle(pub(crate) Arc<BundleData>);

impl wgpu::custom::RenderBundleInterface for RenderBundle {}

#[derive(Debug)]
pub struct RenderBundleEncoder {
    shared: Arc<Shared>,
    list: CommandList,
    recorder: Recorder,
    kept: Vec<Kept>,
}

impl RenderBundleEncoder {
    pub(crate) fn new(shared: Arc<Shared>) -> RenderBundleEncoder {
        RenderBundleEncoder { shared, list: CommandList::default(), recorder: Recorder::default(), kept: Vec::new() }
    }
}

impl wgpu::custom::RenderBundleEncoderInterface for RenderBundleEncoder {
    fn set_pipeline(&mut self, pipeline: &wgpu::custom::DispatchRenderPipeline) {
        self.recorder.set_pipeline(&mut self.list, self::pipeline(pipeline));
    }

    fn set_bind_group(&mut self, index: u32, group: Option<&wgpu::custom::DispatchBindGroup>, offsets: &[u32]) {
        if let Some(group) = group {
            let data = &group.as_custom::<BindGroup>().expect("an integra-webgl bind group").0;
            self.kept.push(Kept::Group(data.clone()));
        }
        self.recorder.set_bind_group(index, group, offsets);
    }

    fn set_index_buffer(
        &mut self,
        buffer: &wgpu::custom::DispatchBuffer,
        index_format: wgpu::IndexFormat,
        offset: wgpu::BufferAddress,
        _size: Option<wgpu::BufferSize>,
    ) {
        let buffer = resource::buffer(buffer);
        self.kept.push(Kept::Buffer(buffer.clone()));
        self.recorder.set_index_buffer(buffer, index_format, offset);
    }

    fn set_vertex_buffer(
        &mut self,
        slot: u32,
        buffer: Option<&wgpu::custom::DispatchBuffer>,
        offset: wgpu::BufferAddress,
        _size: Option<wgpu::BufferSize>,
    ) {
        let buffer = buffer.map(resource::buffer);
        if let Some(buffer) = buffer {
            self.kept.push(Kept::Buffer(buffer.clone()));
        }
        self.recorder.set_vertex_buffer(slot, buffer.map(|b| &**b), offset);
    }

    fn set_immediates(&mut self, _offset: u32, _data: &[u8]) {
        self.shared.report(unsupported("immediates"))
    }

    fn draw(&mut self, vertices: std::ops::Range<u32>, instances: std::ops::Range<u32>) {
        if let Err(error) = self.recorder.draw(&mut self.list, vertices, instances) {
            self.shared.report(error);
        }
    }

    fn draw_indexed(&mut self, indices: std::ops::Range<u32>, base_vertex: i32, instances: std::ops::Range<u32>) {
        if let Err(error) = self.recorder.draw_indexed(&mut self.list, indices, base_vertex, instances) {
            self.shared.report(error);
        }
    }

    fn draw_indirect(&mut self, _buffer: &wgpu::custom::DispatchBuffer, _offset: wgpu::BufferAddress) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn draw_indexed_indirect(&mut self, _buffer: &wgpu::custom::DispatchBuffer, _offset: wgpu::BufferAddress) {
        self.shared.report(unsupported("indirect draws (WebGL2 has none)"))
    }

    fn finish(self, _desc: &wgpu::RenderBundleDescriptor<'_>) -> wgpu::custom::DispatchRenderBundle {
        wgpu::custom::DispatchRenderBundle::custom(RenderBundle(Arc::new(BundleData {
            list: self.list,
            _kept: self.kept,
        })))
    }

    fn finish_boxed(self: Box<Self>, desc: &wgpu::RenderBundleDescriptor<'_>) -> wgpu::custom::DispatchRenderBundle {
        (*self).finish(desc)
    }
}
