//! Carrying out recorded commands at `Queue::submit`, through the state cache, with the
//! conventions of wgpu's GL backend (`wgpu-hal/src/gles/queue.rs`) so the pixels are the same:
//!
//! - a pass binds its framebuffer (made once per attachment set and kept), sets the viewport to
//!   the whole target (not flipped: the shaders flip clip space instead) and turns the scissor
//!   test off (wgpu's GL backend scissors to the whole target instead, which passes the same
//!   pixels; `set_scissor_rect` turns it on), and clears with `clearBuffer*` and, for depth and
//!   stencil, `clear` with every mask on;
//! - multisampled attachments resolve with `blitFramebuffer` at the end of the pass, and
//!   attachments stored with `Discard` are invalidated;
//! - every draw is instanced (ANGLE ignores the instance divisor of non-instanced draws), with
//!   the `first_instance` uniform set for shaders that read the instance index;
//! - texture views bind their texture with `TEXTURE_BASE_LEVEL`/`TEXTURE_MAX_LEVEL` from their
//!   mip range, and each texture unit gets the sampler its program pairs it with.

use crate::command::{ClearColor, Command, CommandList, Copy, FramebufferKey, PassDesc};
use crate::conv::{self, describe_texture_format};
use crate::device::Runtime;
use crate::resource::Attachment;
use crate::shader::Pipeline;
use crate::state::{Flag, GlState, SCRATCH_UNIT};
use crate::upload::{BlockLayout, compressed_sub_image};
use crate::vertex;
use glow::HasContext;

/// What the executor knows of the pass being carried out.
#[derive(Default)]
struct Pass {
    index: Option<u32>,
    framebuffer: Option<glow::Framebuffer>,
    stencil_reference: u32,
}

pub(crate) fn run(gl: &glow::Context, rt: &mut Runtime, list: &CommandList) {
    let mut pass = Pass::default();
    run_list(gl, rt, list, &mut pass);
}

/// Natively, `INTEGRA_WEBGL_CHECK=1` checks for a GL error after every command (for debugging).
#[cfg(not(target_arch = "wasm32"))]
fn check(gl: &glow::Context, command: &Command) {
    static CHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *CHECK.get_or_init(|| std::env::var_os("INTEGRA_WEBGL_CHECK").is_some()) {
        // SAFETY: a plain query.
        let error = unsafe { gl.get_error() };
        assert_eq!(error, glow::NO_ERROR, "integra-webgl: GL error {error:#x} after {command:?}");
    }
}

fn run_list(gl: &glow::Context, rt: &mut Runtime, list: &CommandList, pass: &mut Pass) {
    let mut pipeline: Option<&Pipeline> = None;
    #[cfg(not(target_arch = "wasm32"))]
    let mut last = None;
    // A texture binding carried out ahead of its turn (see `Command::Texture`).
    let mut early = None;
    for (i, command) in list.commands.iter().enumerate() {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(last) = last.replace(command) {
            check(gl, last);
        }
        match *command {
            Command::BeginPass(index) => {
                begin_pass(gl, rt, &list.passes[index as usize], pass);
                pass.index = Some(index);
            }
            Command::EndPass => {
                let index = pass.index.take().expect("a pass to end");
                end_pass(gl, rt, &list.passes[index as usize], pass);
                pipeline = None;
            }
            Command::SetPipeline(index) => {
                let p = &list.pipelines[index as usize];
                // A program that fails to link at its first use draws nothing, as one that failed
                // when the pipeline was made.
                let ready = p.program.as_ref().filter(|program| program.ready(gl, &mut rt.state, &mut rt.failures));
                if let Some(program) = ready {
                    rt.state.program(gl, Some(program.raw));
                    rt.state.apply_raster(gl, &p.raster, pass.stencil_reference);
                    pipeline = Some(p);
                } else {
                    pipeline = None;
                }
            }
            Command::Uniform { slot, buffer, offset, size } => {
                rt.state.uniform_buffer(gl, slot as u32, buffer, offset as i32, size as i32);
            }
            Command::Texture { unit, binding } => {
                if early == Some(i) {
                    continue;
                }
                if i == 0 || !matches!(list.commands[i - 1], Command::Texture { .. }) {
                    early = bind_active_unit_first(gl, rt, &list.commands, i);
                }
                rt.state.texture(gl, unit as u32, binding.target, binding.raw, (binding.base_level, binding.max_level))
            }
            Command::Sampler { unit, sampler } => rt.state.sampler(gl, unit as u32, sampler),
            Command::Vertex(index) => {
                let key = &list.vertex_keys[index as usize];
                // Without a pipeline (none set, or its program failed) the pass draws nothing.
                let Some(pipeline) = pipeline else { continue };
                bind_vertex_array(gl, rt, pipeline, key);
            }
            Command::Viewport { rect, depth } => rt.state.viewport(gl, rect, depth),
            Command::Scissor(rect) => rt.state.scissor(gl, rect),
            Command::BlendConstant(color) => rt.state.blend_color(gl, color),
            Command::StencilReference(reference) => {
                pass.stencil_reference = reference;
                if let Some(stencil) = pipeline.and_then(|p| p.raster.stencil) {
                    rt.state.stencil_reference(gl, &stencil, reference);
                }
            }
            Command::Draw { first_vertex, count, first_instance, instances } => {
                let Some(p) = pipeline else { continue };
                if !set_first_instance(gl, p, first_instance) {
                    continue;
                }
                // SAFETY: the program, vertex array and framebuffer of the draw are bound.
                unsafe {
                    gl.draw_arrays_instanced(p.topology, first_vertex as i32, count as i32, instances as i32);
                }
            }
            Command::DrawIndexed { index_type, count, offset, base_vertex, first_instance, instances } => {
                let Some(p) = pipeline else { continue };
                if !set_first_instance(gl, p, first_instance) {
                    continue;
                }
                // SAFETY: as for `Draw`, with the index buffer bound in the vertex array.
                unsafe {
                    if base_vertex == 0 {
                        gl.draw_elements_instanced(
                            p.topology,
                            count as i32,
                            index_type,
                            offset as i32,
                            instances as i32,
                        );
                    } else {
                        gl.draw_elements_instanced_base_vertex(
                            p.topology,
                            count as i32,
                            index_type,
                            offset as i32,
                            instances as i32,
                            base_vertex,
                        );
                    }
                }
            }
            Command::Bundle(index) => {
                run_list(gl, rt, &list.bundles[index as usize].list, pass);
                pipeline = None;
            }
            Command::Copy(index) => copy(gl, rt, &list.copies[index as usize]),
            Command::ClearBuffer { buffer, target, offset, size } => {
                rt.state.buffer(gl, target, buffer);
                // SAFETY: the buffer is bound to its own target.
                unsafe { gl.buffer_sub_data_u8_slice(target, offset as i32, &vec![0; size as usize]) };
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(last) = last {
        check(gl, last);
    }
}

/// The bindings of a run of `Texture` commands (starting at `first`) are independent of each
/// other's order: carry out first the one on the unit already active, so a run that changes every
/// unit's levels (a mip chain's sources) switches units one time fewer. Returns its index.
fn bind_active_unit_first(gl: &glow::Context, rt: &mut Runtime, commands: &[Command], first: usize) -> Option<usize> {
    let active = rt.state.active_unit()?;
    let mut units = 0u64;
    for (i, command) in commands.iter().enumerate().skip(first) {
        let Command::Texture { unit, binding } = *command else { return None };
        // A unit bound twice in the run keeps its order.
        if units & (1 << unit) != 0 {
            return None;
        }
        units |= 1 << unit;
        if unit as u32 == active {
            if i == first {
                return None;
            }
            rt.state.texture(gl, active, binding.target, binding.raw, (binding.base_level, binding.max_level));
            return Some(i);
        }
    }
    None
}

/// Set the program's `first_instance` uniform; false if the pipeline has no program (it failed
/// to build, and its draws are skipped).
fn set_first_instance(gl: &glow::Context, pipeline: &Pipeline, first_instance: u32) -> bool {
    use std::sync::atomic::Ordering;
    let Some(program) = &pipeline.program else { return false };
    if let Some(location) = program.first_instance_location()
        && program.first_instance.swap(first_instance, Ordering::Relaxed) != first_instance
    {
        // SAFETY: the program is current.
        unsafe { gl.uniform_1_u32(Some(location), first_instance) };
    }
    true
}

fn bind_vertex_array(gl: &glow::Context, rt: &mut Runtime, pipeline: &Pipeline, key: &vertex::VertexKey) {
    if key.index.is_none() && key.buffers[..key.len as usize].iter().all(Option::is_none) {
        // Nothing to read: the scratch vertex array, which never has an attribute array on.
        rt.state.scratch_vertex_array(gl);
        return;
    }
    if let Some(vao) = rt.vaos.get(key) {
        rt.state.vertex_array(gl, Some(vao));
        return;
    }
    let vao = vertex::create(gl, &pipeline.vertex, key);
    rt.state.created_vertex_array(vao);
    if let Some(evicted) = rt.vaos.insert(*key, vao) {
        rt.state.forget_vertex_array(evicted);
        // SAFETY: not bound (the new array is), and no longer referenced by the cache.
        unsafe { gl.delete_vertex_array(evicted) };
    }
}

/// The framebuffer with `key`'s attachments. One framebuffer serves every attachment set of the
/// same shape (`FramebufferKey::shape`): it is set up the first time the shape is asked for (from
/// a spare left by images that are gone, if one has as many draw buffers, else made), and when
/// asked for other mip levels of the same images, only the attachments whose level changed are
/// attached again (a mip chain rendered level by level sets up one framebuffer, not one per
/// level). It is left bound for drawing whenever it was set up or changed.
pub(crate) fn framebuffer(gl: &glow::Context, rt: &mut Runtime, key: &FramebufferKey) -> glow::Framebuffer {
    let shape = key.shape();
    if let Some((framebuffer, attached)) = rt.framebuffers.get_mut(&shape) {
        let framebuffer = *framebuffer;
        if attached != key {
            rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(framebuffer));
            // Same shape: the same slots hold images, and only levels can differ.
            for (i, (now, wanted)) in attached.colors.iter().zip(&key.colors).enumerate() {
                if let Some((attachment, samples)) = wanted
                    && now != wanted
                {
                    attach(gl, glow::COLOR_ATTACHMENT0 + i as u32, *attachment, *samples);
                }
            }
            if let Some((point, attachment)) = key.depth
                && attached.depth != key.depth
            {
                attach(gl, point, attachment, 1);
            }
            *attached = *key;
        }
        return framebuffer;
    }
    // A spare with as many draw buffers has them set already: it needs only the attachments.
    let spare = rt.spare_framebuffers.iter().position(|(count, _)| *count == key.color_count);
    let framebuffer = match spare {
        Some(i) => rt.spare_framebuffers.swap_remove(i).1,
        // SAFETY: a new framebuffer on this context.
        None => unsafe { gl.create_framebuffer() }.expect("integra-webgl: a framebuffer"),
    };
    rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(framebuffer));
    for (i, color) in key.colors.iter().enumerate() {
        if let Some((attachment, samples)) = color {
            attach(gl, glow::COLOR_ATTACHMENT0 + i as u32, *attachment, *samples);
        }
    }
    if let Some((point, attachment)) = key.depth {
        attach(gl, point, attachment, 1);
    }
    if spare.is_none() {
        let buffers: Vec<u32> = (0..key.color_count as u32).map(|i| glow::COLOR_ATTACHMENT0 + i).collect();
        // SAFETY: the framebuffer is bound for drawing.
        unsafe { gl.draw_buffers(&buffers) };
    }
    rt.framebuffers.insert(shape, (framebuffer, *key));
    framebuffer
}

/// Detach every image of `key` from the framebuffer bound for drawing.
pub(crate) fn detach(gl: &glow::Context, key: &FramebufferKey) {
    let points = key
        .colors
        .iter()
        .enumerate()
        .filter_map(|(i, color)| color.map(|(attachment, _)| (glow::COLOR_ATTACHMENT0 + i as u32, attachment)));
    for (point, attachment) in points.chain(key.depth) {
        // SAFETY: the framebuffer is bound for drawing; no image detaches whatever is attached.
        unsafe {
            match attachment {
                Attachment::Renderbuffer(_) => {
                    gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER, point, glow::RENDERBUFFER, None)
                }
                Attachment::Texture { .. } => {
                    gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, point, glow::TEXTURE_2D, None, 0)
                }
            }
        }
    }
}

fn attach(gl: &glow::Context, point: u32, attachment: Attachment, samples: u8) {
    let target = glow::DRAW_FRAMEBUFFER;
    // SAFETY: the framebuffer being made is bound for drawing.
    unsafe {
        match attachment {
            Attachment::Renderbuffer(raw) => gl.framebuffer_renderbuffer(target, point, glow::RENDERBUFFER, Some(raw)),
            Attachment::Texture { raw, target: kind, level, layer } => match (kind, layer) {
                (glow::TEXTURE_2D, _) if samples > 1 => gl.framebuffer_texture_2d_multisample(
                    target,
                    point,
                    glow::TEXTURE_2D,
                    Some(raw),
                    level as i32,
                    samples as i32,
                ),
                (glow::TEXTURE_2D, _) => {
                    gl.framebuffer_texture_2d(target, point, glow::TEXTURE_2D, Some(raw), level as i32)
                }
                (glow::TEXTURE_CUBE_MAP, layer) => gl.framebuffer_texture_2d(
                    target,
                    point,
                    glow::TEXTURE_CUBE_MAP_POSITIVE_X + layer.unwrap_or(0),
                    Some(raw),
                    level as i32,
                ),
                (_, layer) => {
                    gl.framebuffer_texture_layer(target, point, Some(raw), level as i32, layer.unwrap_or(0) as i32)
                }
            },
        }
    }
}

fn begin_pass(gl: &glow::Context, rt: &mut Runtime, desc: &PassDesc, pass: &mut Pass) {
    let framebuffer = framebuffer(gl, rt, &desc.framebuffer);
    rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(framebuffer));
    pass.framebuffer = Some(framebuffer);
    pass.stencil_reference = 0;
    let rect = [0, 0, desc.size.0 as i32, desc.size.1 as i32];
    // Scissoring to the whole target passes every pixel: no test is the same, without setting a
    // rectangle for every target size.
    rt.state.flag(gl, Flag::ScissorTest, false);
    rt.state.viewport(gl, rect, [0.0, 1.0]);
    // Clears write through the masks: open them, as wgpu's GL backend does at every pass.
    if desc.clears.iter().any(Option::is_some) {
        rt.state.color_mask(gl, [true; 4]);
    }
    for (i, clear) in desc.clears.iter().enumerate() {
        let Some(clear) = clear else { continue };
        // SAFETY: the pass's framebuffer is bound; `i` is one of its draw buffers.
        unsafe {
            match clear {
                ClearColor::Float(color) => gl.clear_buffer_f32_slice(glow::COLOR, i as u32, color),
                ClearColor::Uint(color) => gl.clear_buffer_u32_slice(glow::COLOR, i as u32, color),
                ClearColor::Sint(color) => gl.clear_buffer_i32_slice(glow::COLOR, i as u32, color),
            }
        }
    }
    let mut bits = 0;
    if let Some(depth) = desc.clear_depth {
        rt.state.depth_mask(gl, true);
        // SAFETY: as above.
        unsafe { gl.clear_depth_f32(depth) };
        bits |= glow::DEPTH_BUFFER_BIT;
    }
    if let Some(stencil) = desc.clear_stencil {
        rt.state.stencil_mask(gl, !0);
        // SAFETY: as above.
        unsafe { gl.clear_stencil(stencil as i32) };
        bits |= glow::STENCIL_BUFFER_BIT;
    }
    if bits != 0 {
        // SAFETY: as above.
        unsafe { gl.clear(bits) };
    }
}

fn end_pass(gl: &glow::Context, rt: &mut Runtime, desc: &PassDesc, pass: &mut Pass) {
    let framebuffer = pass.framebuffer.take();
    if desc.resolves.iter().any(Option::is_some) {
        // Resolves cover the whole target, whatever scissor the pass ended with.
        rt.state.flag(gl, Flag::ScissorTest, false);
        for (i, resolve) in desc.resolves.iter().enumerate() {
            let Some(dst) = resolve else { continue };
            let dst = self::framebuffer(gl, rt, &FramebufferKey::single(*dst));
            rt.state.framebuffer(gl, glow::READ_FRAMEBUFFER, framebuffer);
            rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(dst));
            let (w, h) = (desc.size.0 as i32, desc.size.1 as i32);
            // SAFETY: both framebuffers are bound and complete, of the same size.
            unsafe {
                gl.read_buffer(glow::COLOR_ATTACHMENT0 + i as u32);
                gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            }
        }
    }
    if !desc.invalidate.is_empty() {
        rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, framebuffer);
        // SAFETY: the pass's framebuffer is bound for drawing.
        unsafe { gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, &desc.invalidate) };
    }
}

/// The framebuffer to read an image of `region` from.
fn read_framebuffer(gl: &glow::Context, rt: &mut Runtime, raw: glow::Texture, target: u32, level: u32, layer: u32) {
    let layer = if target == glow::TEXTURE_2D { None } else { Some(layer) };
    let key = FramebufferKey::single(Attachment::Texture { raw, target, level, layer });
    let framebuffer = framebuffer(gl, rt, &key);
    rt.state.framebuffer(gl, glow::READ_FRAMEBUFFER, Some(framebuffer));
}

fn copy(gl: &glow::Context, rt: &mut Runtime, copy: &Copy) {
    let state: &mut GlState = &mut rt.state;
    match *copy {
        Copy::BufferToBuffer { src, src_target, dst, dst_target, src_offset, dst_offset, size } => {
            // WebGL keeps index buffers apart: copies between them use their own target.
            let element = src_target == glow::ELEMENT_ARRAY_BUFFER || dst_target == glow::ELEMENT_ARRAY_BUFFER;
            if element {
                state.scratch_vertex_array(gl);
            }
            let read = if src_target == glow::ELEMENT_ARRAY_BUFFER {
                glow::ELEMENT_ARRAY_BUFFER
            } else {
                glow::COPY_READ_BUFFER
            };
            let write = if dst_target == glow::ELEMENT_ARRAY_BUFFER && read != glow::ELEMENT_ARRAY_BUFFER {
                glow::ELEMENT_ARRAY_BUFFER
            } else {
                glow::COPY_WRITE_BUFFER
            };
            // SAFETY: both buffers are bound to the targets copied between.
            unsafe {
                gl.bind_buffer(read, Some(src));
                gl.bind_buffer(write, Some(dst));
                gl.copy_buffer_sub_data(read, write, src_offset as i32, dst_offset as i32, size as i32);
            }
        }
        Copy::BufferToTexture { src, layout, dst, size } => {
            let desc = describe_texture_format(dst.format);
            if let Some(blocks) = BlockLayout::new(dst.format, size, layout) {
                state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, Some(src));
                state.bind_texture(gl, SCRATCH_UNIT, dst.target, dst.raw);
                for upload in blocks.buffer_uploads() {
                    let bytes = upload.bytes.start as u32..upload.bytes.end as u32;
                    let data = glow::CompressedPixelUnpackData::BufferRange(bytes);
                    let extent = (size.width, upload.height);
                    compressed_sub_image(gl, &dst, desc.internal, upload.image, upload.images, upload.y, extent, data);
                }
                state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, None);
                return;
            }
            let block = dst.format.block_copy_size(None).expect("an uncompressed colour format");
            state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, Some(src));
            unpack_layout(gl, state, layout, size, block);
            state.bind_texture(gl, SCRATCH_UNIT, dst.target, dst.raw);
            let data = glow::PixelUnpackData::BufferOffset(layout.offset as u32);
            sub_image(gl, &dst, size, desc, data);
            state.pixel_buffer(gl, glow::PIXEL_UNPACK_BUFFER, None);
        }
        Copy::TextureToBuffer { src, dst, layout, size } => {
            let desc = describe_texture_format(src.format);
            let block = src.format.block_copy_size(None).expect("an uncompressed colour format");
            let row = layout.bytes_per_row.map_or(size.width, |b| b / block);
            let rows = layout.rows_per_image.unwrap_or(size.height);
            for z in 0..size.depth_or_array_layers {
                read_framebuffer(gl, rt, src.raw, src.target, src.level, src.origin.z + z);
                let state = &mut rt.state;
                state.pixel_buffer(gl, glow::PIXEL_PACK_BUFFER, Some(dst));
                state.pixel_store(gl, glow::PACK_ROW_LENGTH, row as i32);
                let offset = layout.offset + (z * block * row * rows) as u64;
                // SAFETY: the source image is the read framebuffer's attachment, the
                // destination the bound pixel pack buffer.
                unsafe {
                    gl.read_pixels(
                        src.origin.x as i32,
                        src.origin.y as i32,
                        size.width as i32,
                        size.height as i32,
                        desc.external,
                        desc.data_type,
                        glow::PixelPackData::BufferOffset(offset as u32),
                    );
                }
            }
            rt.state.pixel_buffer(gl, glow::PIXEL_PACK_BUFFER, None);
        }
        Copy::ClearTexture { ref images, point, sample } => {
            rt.state.flag(gl, Flag::ScissorTest, false);
            rt.state.color_mask(gl, [true; 4]);
            rt.state.depth_mask(gl, true);
            rt.state.stencil_mask(gl, !0);
            for &image in images {
                let key = if point == glow::COLOR_ATTACHMENT0 {
                    FramebufferKey::single(image)
                } else {
                    FramebufferKey { depth: Some((point, image)), ..Default::default() }
                };
                let framebuffer = framebuffer(gl, rt, &key);
                rt.state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, Some(framebuffer));
                // SAFETY: the framebuffer holding the image is bound for drawing, every mask open.
                unsafe {
                    match (point, sample) {
                        (glow::COLOR_ATTACHMENT0, Some(wgpu::TextureSampleType::Uint)) => {
                            gl.clear_buffer_u32_slice(glow::COLOR, 0, &[0; 4])
                        }
                        (glow::COLOR_ATTACHMENT0, Some(wgpu::TextureSampleType::Sint)) => {
                            gl.clear_buffer_i32_slice(glow::COLOR, 0, &[0; 4])
                        }
                        (glow::COLOR_ATTACHMENT0, _) => gl.clear_buffer_f32_slice(glow::COLOR, 0, &[0.0; 4]),
                        (glow::DEPTH_ATTACHMENT, _) => gl.clear_buffer_f32_slice(glow::DEPTH, 0, &[0.0]),
                        (glow::STENCIL_ATTACHMENT, _) => gl.clear_buffer_i32_slice(glow::STENCIL, 0, &[0]),
                        _ => gl.clear_buffer_depth_stencil(glow::DEPTH_STENCIL, 0, 0.0, 0),
                    }
                }
            }
        }
        Copy::TextureToTexture { src, dst, size } => {
            for z in 0..size.depth_or_array_layers {
                read_framebuffer(gl, rt, src.raw, src.target, src.level, src.origin.z + z);
                rt.state.bind_texture(gl, SCRATCH_UNIT, dst.target, dst.raw);
                // SAFETY: the source is the read framebuffer's image, the destination bound.
                unsafe {
                    if conv::is_layered_target(dst.target) {
                        gl.copy_tex_sub_image_3d(
                            dst.target,
                            dst.level as i32,
                            dst.origin.x as i32,
                            dst.origin.y as i32,
                            (dst.origin.z + z) as i32,
                            src.origin.x as i32,
                            src.origin.y as i32,
                            size.width as i32,
                            size.height as i32,
                        );
                    } else {
                        let target = if dst.target == glow::TEXTURE_CUBE_MAP {
                            glow::TEXTURE_CUBE_MAP_POSITIVE_X + dst.origin.z + z
                        } else {
                            dst.target
                        };
                        gl.copy_tex_sub_image_2d(
                            target,
                            dst.level as i32,
                            dst.origin.x as i32,
                            dst.origin.y as i32,
                            src.origin.x as i32,
                            src.origin.y as i32,
                            size.width as i32,
                            size.height as i32,
                        );
                    }
                }
            }
        }
    }
}

/// Set the unpack row length and image height for uploading `size` texels laid out as `layout`.
/// A tightly packed layout leaves both at GL's default (0, "as wide and as high as the upload"),
/// so uploads of different sizes do not set them back and forth.
pub(crate) fn unpack_layout(
    gl: &glow::Context,
    state: &mut GlState,
    layout: wgpu::TexelCopyBufferLayout,
    size: wgpu::Extent3d,
    block: u32,
) {
    let row = layout.bytes_per_row.map_or(0, |bytes| bytes / block);
    let rows = layout.rows_per_image.unwrap_or(0);
    let row = if row == size.width { 0 } else { row };
    let rows = if rows == size.height || size.depth_or_array_layers <= 1 { 0 } else { rows };
    state.pixel_store(gl, glow::UNPACK_ROW_LENGTH, row as i32);
    state.pixel_store(gl, glow::UNPACK_IMAGE_HEIGHT, rows as i32);
}

/// Upload `size` texels at `region` from the bound unpack source (`data`), with the row length
/// and image height already set (`unpack_layout`).
pub(crate) fn sub_image(
    gl: &glow::Context,
    region: &crate::command::TextureRegion,
    size: wgpu::Extent3d,
    desc: conv::FormatDesc,
    data: glow::PixelUnpackData<'_>,
) {
    let origin = region.origin;
    // SAFETY: the texture is bound on the active unit, and `data` holds the texels.
    unsafe {
        if conv::is_layered_target(region.target) {
            gl.tex_sub_image_3d(
                region.target,
                region.level as i32,
                origin.x as i32,
                origin.y as i32,
                origin.z as i32,
                size.width as i32,
                size.height as i32,
                size.depth_or_array_layers as i32,
                desc.external,
                desc.data_type,
                data,
            );
        } else {
            let target = if region.target == glow::TEXTURE_CUBE_MAP {
                glow::TEXTURE_CUBE_MAP_POSITIVE_X + origin.z
            } else {
                region.target
            };
            gl.tex_sub_image_2d(
                target,
                region.level as i32,
                origin.x as i32,
                origin.y as i32,
                size.width as i32,
                size.height as i32,
                desc.external,
                desc.data_type,
                data,
            );
        }
    }
}
