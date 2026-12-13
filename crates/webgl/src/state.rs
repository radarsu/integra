//! A cache of the GL context's state, so a command only reaches GL when it changes something
//! (the way three.js's `WebGLState` works). Every state-changing call this backend makes goes
//! through [`GlState`], which remembers the value it last set; a value it has never set, or one
//! a call outside it may have changed, is *unknown* and always set.
//!
//! The calls go through the small [`Calls`] trait rather than straight to `glow`, so the tests
//! can watch exactly which calls a sequence of state changes makes.

use crate::caps::{MAX_TEXTURE_SLOTS, MAX_UNIFORM_SLOTS};
use crate::conv::Blend;
use crate::hash::FastMap;

/// The GL calls the state cache makes.
pub(crate) trait Calls {
    fn enable(&self, cap: u32, on: bool);
    fn use_program(&self, program: Option<glow::Program>);
    fn bind_vertex_array(&self, vao: Option<glow::VertexArray>);
    fn bind_buffer(&self, target: u32, buffer: Option<glow::Buffer>);
    fn active_texture(&self, unit: u32);
    fn bind_texture(&self, target: u32, texture: Option<glow::Texture>);
    fn tex_parameter(&self, target: u32, parameter: u32, value: i32);
    fn bind_sampler(&self, unit: u32, sampler: Option<glow::Sampler>);
    fn bind_buffer_range(&self, slot: u32, buffer: glow::Buffer, offset: i32, size: i32);
    fn bind_framebuffer(&self, target: u32, framebuffer: Option<glow::Framebuffer>);
    fn viewport(&self, rect: [i32; 4]);
    fn depth_range(&self, range: [f32; 2]);
    fn scissor(&self, rect: [i32; 4]);
    fn depth_func(&self, function: u32);
    fn depth_mask(&self, on: bool);
    fn color_mask(&self, mask: [bool; 4]);
    fn color_mask_draw_buffer(&self, index: u32, mask: [bool; 4]);
    fn stencil_func(&self, face: u32, function: u32, reference: u32, read_mask: u32);
    fn stencil_op(&self, face: u32, ops: StencilOps);
    fn stencil_mask(&self, face: u32, mask: u32);
    fn cull_face(&self, face: u32);
    fn front_face(&self, face: u32);
    fn polygon_offset(&self, factor: f32, units: f32);
    fn blend(&self, blend: Blend);
    fn blend_draw_buffer(&self, index: u32, blend: Option<Blend>);
    fn blend_color(&self, color: [f32; 4]);
    fn pixel_store(&self, parameter: u32, value: i32);
}

// SAFETY (every call below): the state cache is only used with the live context it belongs to,
// with objects created on it.
impl Calls for glow::Context {
    fn enable(&self, cap: u32, on: bool) {
        unsafe { if on { glow::HasContext::enable(self, cap) } else { glow::HasContext::disable(self, cap) } }
    }
    fn use_program(&self, program: Option<glow::Program>) {
        unsafe { glow::HasContext::use_program(self, program) }
    }
    fn bind_vertex_array(&self, vao: Option<glow::VertexArray>) {
        unsafe { glow::HasContext::bind_vertex_array(self, vao) }
    }
    fn bind_buffer(&self, target: u32, buffer: Option<glow::Buffer>) {
        unsafe { glow::HasContext::bind_buffer(self, target, buffer) }
    }
    fn active_texture(&self, unit: u32) {
        unsafe { glow::HasContext::active_texture(self, glow::TEXTURE0 + unit) }
    }
    fn bind_texture(&self, target: u32, texture: Option<glow::Texture>) {
        unsafe { glow::HasContext::bind_texture(self, target, texture) }
    }
    fn tex_parameter(&self, target: u32, parameter: u32, value: i32) {
        unsafe { glow::HasContext::tex_parameter_i32(self, target, parameter, value) }
    }
    fn bind_sampler(&self, unit: u32, sampler: Option<glow::Sampler>) {
        unsafe { glow::HasContext::bind_sampler(self, unit, sampler) }
    }
    fn bind_buffer_range(&self, slot: u32, buffer: glow::Buffer, offset: i32, size: i32) {
        unsafe { glow::HasContext::bind_buffer_range(self, glow::UNIFORM_BUFFER, slot, Some(buffer), offset, size) }
    }
    fn bind_framebuffer(&self, target: u32, framebuffer: Option<glow::Framebuffer>) {
        unsafe { glow::HasContext::bind_framebuffer(self, target, framebuffer) }
    }
    fn viewport(&self, [x, y, w, h]: [i32; 4]) {
        unsafe { glow::HasContext::viewport(self, x, y, w, h) }
    }
    fn depth_range(&self, [near, far]: [f32; 2]) {
        unsafe { glow::HasContext::depth_range_f32(self, near, far) }
    }
    fn scissor(&self, [x, y, w, h]: [i32; 4]) {
        unsafe { glow::HasContext::scissor(self, x, y, w, h) }
    }
    fn depth_func(&self, function: u32) {
        unsafe { glow::HasContext::depth_func(self, function) }
    }
    fn depth_mask(&self, on: bool) {
        unsafe { glow::HasContext::depth_mask(self, on) }
    }
    fn color_mask(&self, [r, g, b, a]: [bool; 4]) {
        unsafe { glow::HasContext::color_mask(self, r, g, b, a) }
    }
    fn color_mask_draw_buffer(&self, index: u32, [r, g, b, a]: [bool; 4]) {
        unsafe { glow::HasContext::color_mask_draw_buffer(self, index, r, g, b, a) }
    }
    fn stencil_func(&self, face: u32, function: u32, reference: u32, read_mask: u32) {
        unsafe { glow::HasContext::stencil_func_separate(self, face, function, reference as i32, read_mask) }
    }
    fn stencil_op(&self, face: u32, ops: StencilOps) {
        unsafe { glow::HasContext::stencil_op_separate(self, face, ops.fail, ops.depth_fail, ops.pass) }
    }
    fn stencil_mask(&self, face: u32, mask: u32) {
        unsafe { glow::HasContext::stencil_mask_separate(self, face, mask) }
    }
    fn cull_face(&self, face: u32) {
        unsafe { glow::HasContext::cull_face(self, face) }
    }
    fn front_face(&self, face: u32) {
        unsafe { glow::HasContext::front_face(self, face) }
    }
    fn polygon_offset(&self, factor: f32, units: f32) {
        unsafe { glow::HasContext::polygon_offset(self, factor, units) }
    }
    fn blend(&self, blend: Blend) {
        use glow::HasContext;
        unsafe {
            if blend.color != blend.alpha {
                self.blend_equation_separate(blend.color.equation, blend.alpha.equation);
                self.blend_func_separate(blend.color.src, blend.color.dst, blend.alpha.src, blend.alpha.dst);
            } else {
                self.blend_equation(blend.color.equation);
                self.blend_func(blend.color.src, blend.color.dst);
            }
        }
    }
    fn blend_draw_buffer(&self, index: u32, blend: Option<Blend>) {
        use glow::HasContext;
        unsafe {
            let Some(blend) = blend else {
                self.disable_draw_buffer(glow::BLEND, index);
                return;
            };
            self.enable_draw_buffer(glow::BLEND, index);
            if blend.color != blend.alpha {
                self.blend_equation_separate_draw_buffer(index, blend.color.equation, blend.alpha.equation);
                self.blend_func_separate_draw_buffer(
                    index,
                    blend.color.src,
                    blend.color.dst,
                    blend.alpha.src,
                    blend.alpha.dst,
                );
            } else {
                self.blend_equation_draw_buffer(index, blend.color.equation);
                self.blend_func_draw_buffer(index, blend.color.src, blend.color.dst);
            }
        }
    }
    fn blend_color(&self, [r, g, b, a]: [f32; 4]) {
        unsafe { glow::HasContext::blend_color(self, r, g, b, a) }
    }
    fn pixel_store(&self, parameter: u32, value: i32) {
        unsafe { glow::HasContext::pixel_store_i32(self, parameter, value) }
    }
}

/// A value the context holds, or `None` while it is not known.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tracked<T>(Option<T>);

impl<T> Default for Tracked<T> {
    fn default() -> Self {
        Tracked(None)
    }
}

impl<T: PartialEq + Copy> Tracked<T> {
    /// Remember `value`; whether the context must be told (it held something else, or nothing
    /// known).
    #[inline]
    pub(crate) fn set(&mut self, value: T) -> bool {
        if self.0 == Some(value) {
            return false;
        }
        self.0 = Some(value);
        true
    }

    pub(crate) fn get(&self) -> Option<T> {
        self.0
    }

    pub(crate) fn forget(&mut self) {
        self.0 = None;
    }
}

/// Stencil operations of one face: `(fail, depth fail, pass)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StencilOps {
    pub(crate) fail: u32,
    pub(crate) depth_fail: u32,
    pub(crate) pass: u32,
}

/// One face of a pipeline's stencil test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StencilFace {
    pub(crate) function: u32,
    pub(crate) ops: StencilOps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Stencil {
    pub(crate) front: StencilFace,
    pub(crate) back: StencilFace,
    pub(crate) read_mask: u32,
    pub(crate) write_mask: u32,
}

/// One colour target's write mask and blending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ColorTarget {
    pub(crate) mask: [bool; 4],
    pub(crate) blend: Option<Blend>,
}

impl ColorTarget {
    /// What a pipeline without colour targets leaves in place: wgpu-hal sets this.
    pub(crate) const DEFAULT: ColorTarget = ColorTarget { mask: [true; 4], blend: None };
}

/// The fixed-function state of a render pipeline, applied with [`GlState::apply_raster`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Raster {
    pub(crate) front_face: u32,
    /// `0` for none.
    pub(crate) cull_face: u32,
    /// Depth function and write mask, if the depth test is on.
    pub(crate) depth: Option<(u32, bool)>,
    /// Polygon offset `(slope factor, constant units)`, if any.
    pub(crate) bias: Option<(f32, f32)>,
    pub(crate) stencil: Option<Stencil>,
    pub(crate) alpha_to_coverage: bool,
    /// One state for every target, or one per target where they differ.
    pub(crate) targets: Targets,
}

impl Raster {
    /// GL's defaults, for a pipeline that never draws (it failed to build).
    pub(crate) fn unused() -> Raster {
        Raster {
            front_face: glow::CCW,
            cull_face: 0,
            depth: None,
            bias: None,
            stencil: None,
            alpha_to_coverage: false,
            targets: Targets::All(ColorTarget::DEFAULT),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Targets {
    All(ColorTarget),
    Each(Vec<ColorTarget>),
}

/// Capabilities toggled with `glEnable`, by index into [`GlState::flags`].
#[derive(Clone, Copy)]
pub(crate) enum Flag {
    DepthTest,
    StencilTest,
    Blend,
    CullFace,
    PolygonOffsetFill,
    AlphaToCoverage,
    ScissorTest,
}

const FLAGS: [u32; 7] = [
    glow::DEPTH_TEST,
    glow::STENCIL_TEST,
    glow::BLEND,
    glow::CULL_FACE,
    glow::POLYGON_OFFSET_FILL,
    glow::SAMPLE_ALPHA_TO_COVERAGE,
    glow::SCISSOR_TEST,
];

/// The texture targets a unit tracks, by index.
const TEXTURE_TARGETS: [u32; 4] = [glow::TEXTURE_2D, glow::TEXTURE_2D_ARRAY, glow::TEXTURE_CUBE_MAP, glow::TEXTURE_3D];

fn target_index(target: u32) -> usize {
    TEXTURE_TARGETS.iter().position(|&t| t == target).expect("a texture target the state cache tracks")
}

/// Texture object parameters set when a view is bound: `(base level, max level)`.
type Levels = (i32, i32);

#[derive(Default)]
pub(crate) struct GlState {
    /// A vertex array with no attributes, for draws that read none and for binding index buffers
    /// to upload to (desktop GL's core profile, natively, has no default vertex array).
    pub(crate) scratch_vao: Option<glow::VertexArray>,
    program: Tracked<Option<glow::Program>>,
    vao: Tracked<Option<glow::VertexArray>>,
    array_buffer: Tracked<Option<glow::Buffer>>,
    pack_buffer: Tracked<Option<glow::Buffer>>,
    unpack_buffer: Tracked<Option<glow::Buffer>>,
    active_unit: Tracked<u32>,
    textures: [[Tracked<Option<glow::Texture>>; 4]; MAX_TEXTURE_SLOTS + 1],
    samplers: [Tracked<Option<glow::Sampler>>; MAX_TEXTURE_SLOTS],
    uniforms: [Tracked<(glow::Buffer, i32, i32)>; MAX_UNIFORM_SLOTS],
    draw_framebuffer: Tracked<Option<glow::Framebuffer>>,
    read_framebuffer: Tracked<Option<glow::Framebuffer>>,
    viewport: Tracked<[i32; 4]>,
    depth_range: Tracked<[f32; 2]>,
    scissor: Tracked<[i32; 4]>,
    flags: [Tracked<bool>; 7],
    depth_func: Tracked<u32>,
    depth_mask: Tracked<bool>,
    color_mask: Tracked<[bool; 4]>,
    /// Front, back: `(function, reference, read mask)`.
    stencil_func: [Tracked<(u32, u32, u32)>; 2],
    stencil_ops: [Tracked<StencilOps>; 2],
    stencil_mask: [Tracked<u32>; 2],
    cull_face: Tracked<u32>,
    front_face: Tracked<u32>,
    polygon_offset: Tracked<(f32, f32)>,
    blend: Tracked<Blend>,
    blend_color: Tracked<[f32; 4]>,
    pixel_store: [Tracked<i32>; 4],
    levels: FastMap<glow::Texture, Levels>,
}

/// Pixel store parameters, by index into [`GlState::pixel_store`].
const PIXEL_STORE: [u32; 4] =
    [glow::UNPACK_ROW_LENGTH, glow::UNPACK_IMAGE_HEIGHT, glow::PACK_ROW_LENGTH, glow::UNPACK_ALIGNMENT];

/// The unit the cache binds textures on for uploads and copies, past the units shaders use, so
/// those bindings stay as the draws left them.
pub(crate) const SCRATCH_UNIT: u32 = MAX_TEXTURE_SLOTS as u32;

impl GlState {
    pub(crate) fn flag(&mut self, gl: &impl Calls, flag: Flag, on: bool) {
        if self.flags[flag as usize].set(on) {
            gl.enable(FLAGS[flag as usize], on);
        }
    }

    pub(crate) fn program(&mut self, gl: &impl Calls, program: Option<glow::Program>) {
        if self.program.set(program) {
            gl.use_program(program);
        }
    }

    pub(crate) fn vertex_array(&mut self, gl: &impl Calls, vao: Option<glow::VertexArray>) {
        if self.vao.set(vao) {
            gl.bind_vertex_array(vao);
        }
    }

    pub(crate) fn scratch_vertex_array(&mut self, gl: &impl Calls) {
        let scratch = self.scratch_vao;
        self.vertex_array(gl, scratch);
    }

    /// A vertex array was just made and left bound (`vertex::create`), which also rebound the
    /// array buffer.
    pub(crate) fn created_vertex_array(&mut self, vao: glow::VertexArray) {
        self.vao.set(Some(vao));
        self.array_buffer.forget();
    }

    /// Bind `buffer` to its own target for an upload. Index buffers are bound on the scratch
    /// vertex array, so the one a draw uses keeps its own.
    pub(crate) fn buffer(&mut self, gl: &impl Calls, target: u32, buffer: glow::Buffer) {
        match target {
            glow::ELEMENT_ARRAY_BUFFER => {
                self.scratch_vertex_array(gl);
                gl.bind_buffer(target, Some(buffer));
            }
            glow::ARRAY_BUFFER => {
                if self.array_buffer.set(Some(buffer)) {
                    gl.bind_buffer(target, Some(buffer));
                }
            }
            _ => gl.bind_buffer(target, Some(buffer)),
        }
    }

    pub(crate) fn pixel_buffer(&mut self, gl: &impl Calls, target: u32, buffer: Option<glow::Buffer>) {
        let tracked = match target {
            glow::PIXEL_PACK_BUFFER => &mut self.pack_buffer,
            glow::PIXEL_UNPACK_BUFFER => &mut self.unpack_buffer,
            _ => unreachable!("not a pixel buffer target"),
        };
        if tracked.set(buffer) {
            gl.bind_buffer(target, buffer);
        }
    }

    pub(crate) fn pixel_store(&mut self, gl: &impl Calls, parameter: u32, value: i32) {
        let index = PIXEL_STORE.iter().position(|&p| p == parameter).expect("a tracked pixel store parameter");
        if self.pixel_store[index].set(value) {
            gl.pixel_store(parameter, value);
        }
    }

    /// Bind `texture` on `unit` with the levels of the view a shader samples it through.
    pub(crate) fn texture(&mut self, gl: &impl Calls, unit: u32, target: u32, texture: glow::Texture, levels: Levels) {
        let bound = self.textures[unit as usize][target_index(target)].get() == Some(Some(texture));
        if bound && self.levels.get(&texture) == Some(&levels) {
            // Nothing to set, so no reason to make the unit active either.
            return;
        }
        self.bind_texture(gl, unit, target, texture);
        let current = self.levels.insert(texture, levels);
        if current.map(|c| c.0) != Some(levels.0) {
            gl.tex_parameter(target, glow::TEXTURE_BASE_LEVEL, levels.0);
        }
        if current.map(|c| c.1) != Some(levels.1) {
            gl.tex_parameter(target, glow::TEXTURE_MAX_LEVEL, levels.1);
        }
    }

    /// The active texture unit, if known.
    pub(crate) fn active_unit(&self) -> Option<u32> {
        self.active_unit.get()
    }

    /// Bind `texture` on `unit` (for uploads and copies: [`SCRATCH_UNIT`]).
    pub(crate) fn bind_texture(&mut self, gl: &impl Calls, unit: u32, target: u32, texture: glow::Texture) {
        if self.active_unit.set(unit) {
            gl.active_texture(unit);
        }
        if self.textures[unit as usize][target_index(target)].set(Some(texture)) {
            gl.bind_texture(target, Some(texture));
        }
    }

    pub(crate) fn sampler(&mut self, gl: &impl Calls, unit: u32, sampler: Option<glow::Sampler>) {
        if self.samplers[unit as usize].set(sampler) {
            gl.bind_sampler(unit, sampler);
        }
    }

    pub(crate) fn uniform_buffer(&mut self, gl: &impl Calls, slot: u32, buffer: glow::Buffer, offset: i32, size: i32) {
        if self.uniforms[slot as usize].set((buffer, offset, size)) {
            gl.bind_buffer_range(slot, buffer, offset, size);
        }
    }

    pub(crate) fn framebuffer(&mut self, gl: &impl Calls, target: u32, framebuffer: Option<glow::Framebuffer>) {
        let changed = match target {
            glow::DRAW_FRAMEBUFFER => self.draw_framebuffer.set(framebuffer),
            glow::READ_FRAMEBUFFER => self.read_framebuffer.set(framebuffer),
            _ => unreachable!("bind the draw and read framebuffers separately"),
        };
        if changed {
            gl.bind_framebuffer(target, framebuffer);
        }
    }

    pub(crate) fn viewport(&mut self, gl: &impl Calls, rect: [i32; 4], depth: [f32; 2]) {
        if self.viewport.set(rect) {
            gl.viewport(rect);
        }
        if self.depth_range.set(depth) {
            gl.depth_range(depth);
        }
    }

    /// A scissor rectangle, with the scissor test on.
    pub(crate) fn scissor(&mut self, gl: &impl Calls, rect: [i32; 4]) {
        if self.scissor.set(rect) {
            gl.scissor(rect);
        }
        self.flag(gl, Flag::ScissorTest, true);
    }

    pub(crate) fn blend_color(&mut self, gl: &impl Calls, color: [f32; 4]) {
        if self.blend_color.set(color) {
            gl.blend_color(color);
        }
    }

    pub(crate) fn color_mask(&mut self, gl: &impl Calls, mask: [bool; 4]) {
        if self.color_mask.set(mask) {
            gl.color_mask(mask);
        }
    }

    pub(crate) fn depth_mask(&mut self, gl: &impl Calls, on: bool) {
        if self.depth_mask.set(on) {
            gl.depth_mask(on);
        }
    }

    pub(crate) fn stencil_mask(&mut self, gl: &impl Calls, mask: u32) {
        for (face, mask) in faces(&mut self.stencil_mask, [mask; 2]).into_iter().flatten() {
            gl.stencil_mask(face, mask);
        }
    }

    /// Apply a pipeline's fixed-function state, with `reference` as its stencil reference.
    pub(crate) fn apply_raster(&mut self, gl: &impl Calls, raster: &Raster, reference: u32) {
        if self.front_face.set(raster.front_face) {
            gl.front_face(raster.front_face);
        }
        self.flag(gl, Flag::CullFace, raster.cull_face != 0);
        if raster.cull_face != 0 && self.cull_face.set(raster.cull_face) {
            gl.cull_face(raster.cull_face);
        }
        self.flag(gl, Flag::DepthTest, raster.depth.is_some());
        if let Some((function, mask)) = raster.depth {
            if self.depth_func.set(function) {
                gl.depth_func(function);
            }
            self.depth_mask(gl, mask);
        }
        self.flag(gl, Flag::PolygonOffsetFill, raster.bias.is_some());
        if let Some((slope, constant)) = raster.bias
            && self.polygon_offset.set((slope, constant))
        {
            gl.polygon_offset(slope, constant);
        }
        self.flag(gl, Flag::StencilTest, raster.stencil.is_some());
        if let Some(stencil) = raster.stencil {
            self.stencil_reference(gl, &stencil, reference);
            for (face, ops) in faces(&mut self.stencil_ops, [stencil.front.ops, stencil.back.ops]).into_iter().flatten()
            {
                gl.stencil_op(face, ops);
            }
            self.stencil_mask(gl, stencil.write_mask);
        }
        self.flag(gl, Flag::AlphaToCoverage, raster.alpha_to_coverage);
        match &raster.targets {
            Targets::All(target) => {
                self.color_mask(gl, target.mask);
                self.flag(gl, Flag::Blend, target.blend.is_some());
                if let Some(blend) = target.blend
                    && self.blend.set(blend)
                {
                    gl.blend(blend);
                }
            }
            Targets::Each(targets) => {
                for (index, target) in targets.iter().enumerate() {
                    gl.color_mask_draw_buffer(index as u32, target.mask);
                    gl.blend_draw_buffer(index as u32, target.blend);
                }
                // Per-buffer calls leave the global values unknown.
                self.color_mask.forget();
                self.flags[Flag::Blend as usize].forget();
                self.blend.forget();
            }
        }
    }

    pub(crate) fn stencil_reference(&mut self, gl: &impl Calls, stencil: &Stencil, reference: u32) {
        let values = [
            (stencil.front.function, reference, stencil.read_mask),
            (stencil.back.function, reference, stencil.read_mask),
        ];
        for (face, (function, reference, mask)) in faces(&mut self.stencil_func, values).into_iter().flatten() {
            gl.stencil_func(face, function, reference, mask);
        }
    }

    /// A texture just made: its levels are GL's defaults, base 0 and max 1000.
    pub(crate) fn created_texture(&mut self, texture: glow::Texture) {
        self.levels.insert(texture, (0, 1000));
    }

    /// Forget what is known of a deleted texture.
    pub(crate) fn forget_texture(&mut self, texture: glow::Texture) {
        self.levels.remove(&texture);
        for unit in &mut self.textures {
            for bound in unit {
                if bound.get() == Some(Some(texture)) {
                    bound.forget();
                }
            }
        }
    }

    pub(crate) fn forget_buffer(&mut self, buffer: glow::Buffer) {
        for tracked in [&mut self.array_buffer, &mut self.pack_buffer, &mut self.unpack_buffer] {
            if tracked.get() == Some(Some(buffer)) {
                tracked.forget();
            }
        }
        for slot in &mut self.uniforms {
            if slot.get().is_some_and(|(b, ..)| b == buffer) {
                slot.forget();
            }
        }
    }

    pub(crate) fn forget_framebuffer(&mut self, framebuffer: glow::Framebuffer) {
        for tracked in [&mut self.draw_framebuffer, &mut self.read_framebuffer] {
            if tracked.get() == Some(Some(framebuffer)) {
                tracked.forget();
            }
        }
    }

    pub(crate) fn forget_vertex_array(&mut self, vao: glow::VertexArray) {
        if self.vao.get() == Some(Some(vao)) {
            self.vao.forget();
        }
    }

    pub(crate) fn forget_program(&mut self, program: glow::Program) {
        if self.program.get() == Some(Some(program)) {
            self.program.forget();
        }
    }

    pub(crate) fn forget_sampler(&mut self, sampler: glow::Sampler) {
        for unit in &mut self.samplers {
            if unit.get() == Some(Some(sampler)) {
                unit.forget();
            }
        }
    }
}

/// The calls that set a per-face value: one `FRONT_AND_BACK` call where both faces change to the
/// same value, else one per face that changes.
fn faces<T: PartialEq + Copy>(tracked: &mut [Tracked<T>; 2], values: [T; 2]) -> [Option<(u32, T)>; 2] {
    let changed = [tracked[0].set(values[0]), tracked[1].set(values[1])];
    match changed {
        [true, true] if values[0] == values[1] => [Some((glow::FRONT_AND_BACK, values[0])), None],
        [front, back] => [front.then_some((glow::FRONT, values[0])), back.then_some((glow::BACK, values[1]))],
    }
}
