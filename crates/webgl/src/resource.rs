//! Buffers, textures and their views, samplers, bind group and pipeline layouts, bind groups.
//!
//! Each GL object is owned by one `Arc`ed inner value; views, bind groups and render bundles hold
//! clones of it, so an object lives as long as anything that can still reach it (as in wgpu).
//! Recorded commands hold only the raw GL names. When the last owner goes, the name is queued
//! (`Shared::garbage`) and deleted after the next submit has run, so an encoder recorded before
//! the drop still runs with valid names; caches keyed by the name forget it then.

use crate::conv::{self, FormatDesc};
use crate::device::Shared;
use crate::sync::Lock;
use std::ops::Range;
use std::sync::Arc;

/// A GL object whose last owner is gone, deleted after the next submit.
#[derive(Debug)]
pub(crate) enum Garbage {
    Buffer(glow::Buffer),
    Texture(glow::Texture),
    Renderbuffer(glow::Renderbuffer),
    Sampler(glow::Sampler),
    Program(glow::Program),
}

// ---- buffers -----------------------------------------------------------------------------------

#[derive(Debug)]
pub(crate) struct BufferInner {
    pub(crate) shared: Arc<Shared>,
    pub(crate) raw: glow::Buffer,
    /// The target the buffer is bound to for uploads: index buffers stay index buffers (WebGL
    /// forbids binding them elsewhere).
    pub(crate) target: u32,
    pub(crate) size: u64,
    pub(crate) map: Lock<Mapping>,
}

/// A CPU copy of a buffer's bytes while it is mapped.
#[derive(Debug, Default)]
pub(crate) struct Mapping {
    pub(crate) data: Option<Box<[u8]>>,
    /// Written by the caller, uploaded on unmap (mapped at creation, or for writing).
    pub(crate) write: bool,
    /// Storage not yet allocated: a buffer mapped at creation gets its storage and contents in
    /// one call on unmap.
    pub(crate) unallocated: bool,
}

impl Drop for BufferInner {
    fn drop(&mut self) {
        self.shared.garbage.lock().push(Garbage::Buffer(self.raw));
    }
}

#[derive(Debug)]
pub struct Buffer(pub(crate) Arc<BufferInner>);

pub(crate) fn buffer(buffer: &wgpu::custom::DispatchBuffer) -> &Arc<BufferInner> {
    &buffer.as_custom::<Buffer>().expect("an integra-webgl buffer").0
}

pub(crate) fn api_buffer(buffer: &wgpu::Buffer) -> &Arc<BufferInner> {
    &buffer.as_custom::<Buffer>().expect("an integra-webgl buffer").0
}

/// A range of a mapped buffer's CPU copy.
#[derive(Debug)]
pub struct MappedRange {
    pub(crate) ptr: std::ptr::NonNull<u8>,
    pub(crate) len: usize,
    /// Keeps the copy (owned by the buffer's mapping) from going while the range is out.
    pub(crate) _buffer: Arc<BufferInner>,
}

// SAFETY: the range points into the buffer's CPU copy, which is not reallocated while mapped;
// wgpu hands out non-overlapping ranges and keeps the buffer mapped while any is alive.
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Send for MappedRange {}
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Sync for MappedRange {}

impl wgpu::custom::BufferMappedRangeInterface for MappedRange {
    fn len(&self) -> usize {
        self.len
    }

    unsafe fn read_slice(&self) -> &[u8] {
        // SAFETY: see the type's `Send` impl; the copy outlives the range.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    unsafe fn write_slice(&mut self) -> wgpu::WriteOnly<'_, [u8]> {
        // SAFETY: as `read_slice`; the caller only writes.
        unsafe { wgpu::WriteOnly::new(std::ptr::NonNull::slice_from_raw_parts(self.ptr, self.len)) }
    }

    #[cfg(target_arch = "wasm32")]
    fn as_uint8array(&self) -> &js_sys::Uint8Array {
        unimplemented!("integra-webgl: mapped ranges are not JavaScript arrays (only on WebGPU)")
    }
}

// ---- textures ----------------------------------------------------------------------------------

/// A texture's GL storage: a texture object, or a renderbuffer for render-only targets (as
/// wgpu's GL backend does, which is also how multisampled targets are made).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Raw {
    Texture { raw: glow::Texture, target: u32 },
    Renderbuffer(glow::Renderbuffer),
}

#[derive(Debug)]
pub(crate) struct TextureInner {
    pub(crate) shared: Arc<Shared>,
    pub(crate) raw: Raw,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) desc: FormatDesc,
    pub(crate) mip_level_count: u32,
    pub(crate) array_layer_count: u32,
    pub(crate) size: wgpu::Extent3d,
    pub(crate) samples: u32,
}

impl Drop for TextureInner {
    fn drop(&mut self) {
        let garbage = match self.raw {
            Raw::Texture { raw, .. } => Garbage::Texture(raw),
            Raw::Renderbuffer(raw) => Garbage::Renderbuffer(raw),
        };
        self.shared.garbage.lock().push(garbage);
    }
}

impl TextureInner {
    /// An error if WebGL2 has no way to write this texture's texels, or to read them back: a BGRA
    /// one's, whose order it has no name for (what is drawn into it and read by shaders is right).
    pub(crate) fn transferable(&self) -> Result<(), String> {
        if self.desc.external == 0 {
            return Err(crate::device::unsupported(&format!(
                "writing or reading back the texels of {:?} (WebGL2 has only RGBA ones)",
                self.format
            )));
        }
        Ok(())
    }

    /// The texture object and its target; an error for a render-only texture (a renderbuffer),
    /// which cannot be copied, written or sampled.
    pub(crate) fn raw_texture(&self) -> Result<(glow::Texture, u32), String> {
        match self.raw {
            Raw::Texture { raw, target } => Ok((raw, target)),
            Raw::Renderbuffer(_) => Err(
                "integra-webgl: a texture made only to render into (no COPY or TEXTURE_BINDING usage) cannot be copied or written".into(),
            ),
        }
    }

    /// The size of mip `level`.
    pub(crate) fn level_size(&self, level: u32) -> (u32, u32) {
        ((self.size.width >> level).max(1), (self.size.height >> level).max(1))
    }
}

#[derive(Debug)]
pub struct Texture(pub(crate) Arc<TextureInner>);

pub(crate) fn api_texture(texture: &wgpu::Texture) -> &Arc<TextureInner> {
    &texture.as_custom::<Texture>().expect("an integra-webgl texture").0
}

/// One image of a texture a framebuffer can attach.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Attachment {
    /// `layer` is `None` for a plain 2D texture, else the layer attached.
    Texture {
        raw: glow::Texture,
        target: u32,
        level: u32,
        layer: Option<u32>,
    },
    Renderbuffer(glow::Renderbuffer),
}

/// How a view is bound for sampling: the texture, its target, and the texture parameters its
/// mip range and aspect set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextureBinding {
    pub(crate) raw: glow::Texture,
    pub(crate) target: u32,
    pub(crate) base_level: i32,
    pub(crate) max_level: i32,
}

#[derive(Debug)]
pub struct TextureView {
    pub(crate) texture: Arc<TextureInner>,
    pub(crate) mips: Range<u32>,
    pub(crate) layers: Range<u32>,
    /// Which aspects the view sees, for clears and depth-stencil attachments.
    pub(crate) aspect: Aspect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aspect {
    Color,
    Depth,
    Stencil,
    DepthStencil,
}

impl Aspect {
    pub(crate) fn new(format: wgpu::TextureFormat, aspect: wgpu::TextureAspect) -> Aspect {
        let (depth, stencil) = (format.has_depth_aspect(), format.has_stencil_aspect());
        match aspect {
            wgpu::TextureAspect::DepthOnly if depth => Aspect::Depth,
            wgpu::TextureAspect::StencilOnly if stencil => Aspect::Stencil,
            _ if depth && stencil => Aspect::DepthStencil,
            _ if depth => Aspect::Depth,
            _ if stencil => Aspect::Stencil,
            _ => Aspect::Color,
        }
    }

    pub(crate) fn has_depth(self) -> bool {
        matches!(self, Aspect::Depth | Aspect::DepthStencil)
    }

    pub(crate) fn has_stencil(self) -> bool {
        matches!(self, Aspect::Stencil | Aspect::DepthStencil)
    }
}

impl TextureView {
    pub(crate) fn attachment(&self, depth_slice: Option<u32>) -> Attachment {
        match self.texture.raw {
            Raw::Renderbuffer(raw) => Attachment::Renderbuffer(raw),
            Raw::Texture { raw, target } => {
                let layer = if target == glow::TEXTURE_3D {
                    Some(depth_slice.unwrap_or(0))
                } else if target == glow::TEXTURE_2D {
                    None
                } else {
                    Some(self.layers.start)
                };
                Attachment::Texture { raw, target, level: self.mips.start, layer }
            }
        }
    }

    /// As WebGL2 binds it: with the view's mip range (a depth-stencil texture samples its depth,
    /// as ES 3.0 has no other choice).
    pub(crate) fn binding(&self) -> TextureBinding {
        // A texture with TEXTURE_BINDING usage is never a renderbuffer.
        let (raw, target) = self.texture.raw_texture().expect("a sampled texture");
        TextureBinding { raw, target, base_level: self.mips.start as i32, max_level: self.mips.end as i32 - 1 }
    }
}

pub(crate) fn view(view: &wgpu::TextureView) -> &TextureView {
    view.as_custom::<TextureView>().expect("an integra-webgl texture view")
}

// ---- samplers ----------------------------------------------------------------------------------

#[derive(Debug)]
pub(crate) struct SamplerInner {
    pub(crate) shared: Arc<Shared>,
    pub(crate) raw: glow::Sampler,
}

impl Drop for SamplerInner {
    fn drop(&mut self) {
        self.shared.garbage.lock().push(Garbage::Sampler(self.raw));
    }
}

#[derive(Debug)]
pub struct Sampler(pub(crate) Arc<SamplerInner>);

// ---- layouts and bind groups -------------------------------------------------------------------

#[derive(Debug)]
pub struct BindGroupLayout {
    /// Sorted by binding (as wgpu-core keeps them).
    pub(crate) entries: Arc<[wgpu::BindGroupLayoutEntry]>,
}

/// Where each binding of one group goes in the pipeline layout's linear spaces, by binding
/// number: a uniform buffer slot, a texture unit, or a sampler index; `!0` if unused.
pub(crate) type GroupSlots = Box<[u8]>;

#[derive(Debug)]
pub struct PipelineLayout(pub(crate) Arc<Layout>);

/// A pipeline layout: its groups' entries and where their bindings go.
#[derive(Debug)]
pub(crate) struct Layout {
    pub(crate) groups: Box<[Option<GroupSlots>]>,
    pub(crate) layouts: Box<[Option<Arc<[wgpu::BindGroupLayoutEntry]>>]>,
    pub(crate) binding_map: naga::back::glsl::BindingMap,
}

impl Layout {
    pub(crate) fn new(groups: &[Option<Arc<[wgpu::BindGroupLayoutEntry]>>]) -> Layout {
        let entries: Vec<Option<&[wgpu::BindGroupLayoutEntry]>> = groups.iter().map(|g| g.as_deref()).collect();
        let (slots, binding_map) = assign_slots(&entries);
        Layout { groups: slots.into(), layouts: groups.into(), binding_map }
    }

    /// Where binding `binding` of group `group` goes; an error if the layout has no such binding
    /// (a shader that does not match its pipeline layout).
    pub(crate) fn slot(&self, group: u32, binding: u32) -> Result<u8, String> {
        self.groups
            .get(group as usize)
            .and_then(Option::as_ref)
            .and_then(|slots| slots.get(binding as usize))
            .copied()
            .filter(|&slot| slot != !0)
            .ok_or_else(|| format!("integra-webgl: the pipeline layout has no binding {binding} in group {group}"))
    }
}

/// wgpu-hal's `create_pipeline_layout`: number the uniform buffers, textures and samplers of all
/// groups in order, one counter per kind across the groups, and tell naga the same numbers.
pub(crate) fn assign_slots(
    groups: &[Option<&[wgpu::BindGroupLayoutEntry]>],
) -> (Vec<Option<GroupSlots>>, naga::back::glsl::BindingMap) {
    let mut binding_map = naga::back::glsl::BindingMap::default();
    let (mut samplers, mut textures, mut uniforms) = (0u8, 0u8, 0u8);
    let slots = groups
        .iter()
        .enumerate()
        .map(|(group, entries)| {
            let entries = (*entries)?;
            let len = entries.iter().map(|e| e.binding as usize + 1).max().unwrap_or(0);
            let mut slots = vec![!0u8; len].into_boxed_slice();
            for entry in entries {
                let counter = match entry.ty {
                    wgpu::BindingType::Sampler(_) => &mut samplers,
                    wgpu::BindingType::Texture { .. } => &mut textures,
                    wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, .. } => &mut uniforms,
                    // Left out of the bind group layout when it is made, and reported.
                    other => unreachable!("bind group layouts keep no {other:?}"),
                };
                slots[entry.binding as usize] = *counter;
                binding_map.insert(naga::ResourceBinding { group: group as u32, binding: entry.binding }, *counter);
                *counter += entry.count.map_or(1, |c| c.get() as u8);
            }
            Some(slots)
        })
        .collect();
    (slots, binding_map)
}

/// One resource of a bind group, ready to bind.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Resource {
    Buffer { raw: glow::Buffer, offset: u32, size: u32, dynamic: bool },
    Texture(TextureBinding),
    Sampler(glow::Sampler),
}

/// What a bind group keeps alive.
#[derive(Debug)]
pub(crate) enum Owner {
    Buffer(#[allow(dead_code)] Arc<BufferInner>),
    Texture(#[allow(dead_code)] Arc<TextureInner>),
    Sampler(#[allow(dead_code)] Arc<SamplerInner>),
}

#[derive(Debug)]
pub(crate) struct BindGroupData {
    /// Sorted by binding, so dynamic offsets apply in order (as wgpu-core sorts them).
    pub(crate) entries: Box<[(u32, Resource)]>,
    pub(crate) _owners: Box<[Owner]>,
}

#[derive(Debug)]
pub struct BindGroup(pub(crate) Arc<BindGroupData>);

impl BindGroupData {
    /// The bind group `desc` describes, and the errors of entries left out (bindings its layout
    /// lacks, resources WebGL2 cannot bind).
    pub(crate) fn new(desc: &wgpu::BindGroupDescriptor<'_>) -> (BindGroupData, Vec<String>) {
        let layout = desc.layout.as_custom::<BindGroupLayout>().expect("an integra-webgl bind group layout");
        let mut entries = Vec::with_capacity(desc.entries.len());
        let mut owners = Vec::with_capacity(desc.entries.len());
        let mut errors = Vec::new();
        for entry in desc.entries {
            let Some(layout_entry) = layout.entries.iter().find(|e| e.binding == entry.binding) else {
                errors.push(format!("integra-webgl: binding {} is not in the bind group layout", entry.binding));
                continue;
            };
            let resource = match &entry.resource {
                wgpu::BindingResource::Buffer(binding) => {
                    let inner = api_buffer(binding.buffer);
                    let size = binding.size.map_or(inner.size - binding.offset, |s| s.get());
                    let dynamic = matches!(layout_entry.ty, wgpu::BindingType::Buffer { has_dynamic_offset: true, .. });
                    owners.push(Owner::Buffer(inner.clone()));
                    Resource::Buffer { raw: inner.raw, offset: binding.offset as u32, size: size as u32, dynamic }
                }
                wgpu::BindingResource::Sampler(sampler) => {
                    let inner = &sampler.as_custom::<Sampler>().expect("an integra-webgl sampler").0;
                    owners.push(Owner::Sampler(inner.clone()));
                    Resource::Sampler(inner.raw)
                }
                wgpu::BindingResource::TextureView(texture_view) => {
                    let view = view(texture_view);
                    if let Err(error) = view.texture.raw_texture() {
                        errors.push(error);
                        continue;
                    }
                    owners.push(Owner::Texture(view.texture.clone()));
                    Resource::Texture(view.binding())
                }
                other => {
                    errors.push(crate::device::unsupported(&format!("binding arrays and {other:?} bindings")));
                    continue;
                }
            };
            entries.push((entry.binding, resource));
        }
        entries.sort_by_key(|(binding, _)| *binding);
        (BindGroupData { entries: entries.into(), _owners: owners.into() }, errors)
    }
}

/// The view of `texture` that `desc` describes.
pub(crate) fn create_view(texture: &Arc<TextureInner>, desc: &wgpu::TextureViewDescriptor<'_>) -> TextureView {
    let mip_end = desc.mip_level_count.map_or(texture.mip_level_count, |count| desc.base_mip_level + count);
    let layer_end = desc.array_layer_count.map_or(texture.array_layer_count, |count| desc.base_array_layer + count);
    TextureView {
        texture: texture.clone(),
        mips: desc.base_mip_level..mip_end,
        layers: desc.base_array_layer..layer_end,
        aspect: Aspect::new(texture.format, desc.aspect),
    }
}

/// A sampler object as `desc` describes it.
pub(crate) fn sampler_parameters(gl: &glow::Context, raw: glow::Sampler, desc: &wgpu::SamplerDescriptor<'_>) {
    use glow::HasContext;
    let (min, mag) = conv::map_filter_modes(desc.min_filter, desc.mag_filter, desc.mipmap_filter);
    // SAFETY: a sampler created on this context.
    unsafe {
        gl.sampler_parameter_i32(raw, glow::TEXTURE_MIN_FILTER, min as i32);
        gl.sampler_parameter_i32(raw, glow::TEXTURE_MAG_FILTER, mag as i32);
        for (parameter, mode) in [
            (glow::TEXTURE_WRAP_S, desc.address_mode_u),
            (glow::TEXTURE_WRAP_T, desc.address_mode_v),
            (glow::TEXTURE_WRAP_R, desc.address_mode_w),
        ] {
            gl.sampler_parameter_i32(raw, parameter, conv::map_address_mode(mode) as i32);
        }
        if let Some(border) = desc.border_color {
            let color = match border {
                wgpu::SamplerBorderColor::TransparentBlack | wgpu::SamplerBorderColor::Zero => [0.0; 4],
                wgpu::SamplerBorderColor::OpaqueBlack => [0.0, 0.0, 0.0, 1.0],
                wgpu::SamplerBorderColor::OpaqueWhite => [1.0; 4],
            };
            gl.sampler_parameter_f32_slice(raw, glow::TEXTURE_BORDER_COLOR, &color);
        }
        gl.sampler_parameter_f32(raw, glow::TEXTURE_MIN_LOD, desc.lod_min_clamp);
        gl.sampler_parameter_f32(raw, glow::TEXTURE_MAX_LOD, desc.lod_max_clamp);
        if desc.anisotropy_clamp != 1 {
            gl.sampler_parameter_i32(raw, glow::TEXTURE_MAX_ANISOTROPY, desc.anisotropy_clamp as i32);
        }
        if let Some(compare) = desc.compare {
            gl.sampler_parameter_i32(raw, glow::TEXTURE_COMPARE_MODE, glow::COMPARE_REF_TO_TEXTURE as i32);
            gl.sampler_parameter_i32(raw, glow::TEXTURE_COMPARE_FUNC, conv::map_compare_func(compare) as i32);
        }
    }
}
