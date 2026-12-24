//! Shaders and render pipelines.
//!
//! **Modules.** A module's WGSL is parsed and validated by naga once, when the module is made
//! (with wgpu-core's capabilities for this adapter's features). Modules with the same WGSL share
//! one parse ([`Source`]) while any of them lives, so a renderer that makes its modules again
//! (to rebuild its pipelines) parses nothing new while the old ones are alive.
//!
//! **Translation.** Each pipeline stage is translated with naga's GLSL writer exactly as wgpu's
//! GL backend does for WebGL2 (`wgpu-hal/src/gles/device.rs`): overrides processed for the one
//! entry point (naga's `process_overrides`, which compacts the module to that entry point and
//! revalidates it), then GLSL ES 3.00 with the same writer flags (`ADJUST_COORDINATE_SPACE`, so
//! clip space is flipped in Y and render targets are stored upside down, and `FORCE_POINT_SIZE`),
//! bounds-check policies and binding numbers (the layout's linear slots), so the programs, and
//! what they draw, are the same. A translation is kept by its source, keyed by stage, entry
//! point, pipeline constants and binding slots, for as long as a program uses it: every
//! pipeline that shares a stage translates it once.
//!
//! **Programs** are keyed by what determines them, their GLSL and binding slots, so identical
//! pipelines share one and a rebuilt pipeline with the same sources reuses it. Pipelines own
//! their program; when the last one goes, the program is deleted after the next submit (as other
//! GL objects are, `resource`). ES 3.00 cannot name bindings in the shader, so after linking,
//! uniform blocks and samplers are pointed at their slots by name, and the `first_instance`
//! uniform is found.
//!
//! **Parallel compilation.** Where the context has `KHR_parallel_shader_compile`, a new program's
//! shaders are compiled and linked without asking for the result: the driver works on them while
//! the caller goes on (the renderer's startup yields to the browser between builds). The link is
//! checked, and the program set up, the first time a draw uses it, which waits only if it is not
//! done by then; a failure is reported then. Without the extension the link is checked at once,
//! and a failure reported when the pipeline is made.
//!
//! Natively the same WebGL2 shaders run (desktop GL 4.3+ and ES 3.0+ both take ES 3.00), so the
//! tests exercise what runs in the browser.

use crate::caps::{Caps, MAX_TEXTURE_SLOTS, MAX_VERTEX_BUFFERS, MAX_VERTEX_STRIDE};
use crate::conv::{self, VertexFormatDesc};
use crate::device::{Runtime, Shared};
use crate::resource::{Garbage, GroupSlots, Layout};
use crate::state::{ColorTarget, GlState, Raster, Stencil, StencilFace, StencilOps, Targets};
use crate::sync::Lock;
use glow::HasContext;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, OnceLock, Weak};

/// A shader module: its shared parse, or the error that made it invalid.
#[derive(Debug)]
pub struct ShaderModule {
    pub(crate) source: Result<Arc<Source>, String>,
}

impl wgpu::custom::ShaderModuleInterface for ShaderModule {
    fn get_compilation_info(&self) -> std::pin::Pin<Box<dyn wgpu::custom::ShaderCompilationInfoFuture>> {
        Box::pin(std::future::ready(wgpu::CompilationInfo { messages: Vec::new() }))
    }
}

/// What identifies a WGSL source without keeping its text: two independent 64-bit hashes and
/// its length.
pub(crate) type SourceKey = (u64, u64, usize);

pub(crate) fn source_key(code: &str) -> SourceKey {
    let mut first = std::hash::DefaultHasher::new();
    code.hash(&mut first);
    let mut second = std::hash::DefaultHasher::new();
    (code.len(), "integra-webgl", code).hash(&mut second);
    (first.finish(), second.finish(), code.len())
}

/// Parsed WGSL shared by every module made from the same source, and the translations of its
/// stages that live programs use.
#[derive(Debug)]
pub(crate) struct Source {
    module: naga::Module,
    info: naga::valid::ModuleInfo,
    translations: Lock<HashMap<TranslationKey, Weak<Translation>>>,
}

/// The module made from `code`: the parse a live module of the same source already has, else a
/// new one (registered in `sources`).
pub(crate) fn module(
    caps: &Caps,
    sources: &Lock<HashMap<SourceKey, Weak<Source>>>,
    label: Option<&str>,
    code: &str,
) -> Result<Arc<Source>, String> {
    let key = source_key(code);
    if let Some(source) = sources.lock().get(&key).and_then(Weak::upgrade) {
        return Ok(source);
    }
    let (module, info) = parse(caps, label, code)?;
    let source = Arc::new(Source { module, info, translations: Lock::default() });
    let mut sources = sources.lock();
    sources.retain(|_, source| source.strong_count() > 0);
    sources.insert(key, Arc::downgrade(&source));
    Ok(source)
}

/// Parse and validate WGSL as wgpu-core does; the error as wgpu-core words it.
pub(crate) fn parse(
    caps: &Caps,
    label: Option<&str>,
    code: &str,
) -> Result<(naga::Module, naga::valid::ModuleInfo), String> {
    crate::work::PARSE.time(|| {
        let capabilities = wgpu_naga_bridge::features_to_naga_capabilities(caps.features, caps.downlevel.flags);
        let mut options = naga::front::wgsl::Options::new();
        options.capabilities = capabilities;
        let module = naga::front::wgsl::Frontend::new_with_options(options).parse(code).map_err(|inner| {
            naga::error::ShaderError {
                source: code.to_string(),
                label: label.map(String::from),
                inner: Box::new(inner),
            }
            .to_string()
        })?;
        let info = wgpu_naga_bridge::create_validator(
            caps.features,
            caps.downlevel.flags,
            naga::valid::ValidationFlags::all(),
        )
        .validate(&module)
        .map_err(|inner| {
            naga::error::ShaderError {
                source: code.to_string(),
                label: label.map(String::from),
                inner: Box::new(inner),
            }
            .to_string()
        })?;
        Ok((module, info))
    })
}

/// The GLSL every program is written in: WebGL2's.
const GLSL: naga::back::glsl::Version = naga::back::glsl::Version::Embedded { version: 300, is_webgl: true };

/// One programmable stage of a pipeline.
pub(crate) struct Stage<'a> {
    pub(crate) stage: naga::ShaderStage,
    pub(crate) source: &'a Arc<Source>,
    pub(crate) entry_point: String,
    pub(crate) constants: &'a [(&'a str, f64)],
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TranslationKey {
    stage: u8,
    entry_point: String,
    /// The pipeline constants, as name and value bytes.
    constants: Vec<u8>,
    slots: Box<[Option<GroupSlots>]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Register {
    Uniform,
    Texture,
}

/// One stage as GLSL, and what linking it needs to know.
#[derive(Debug)]
pub(crate) struct Translation {
    stage: naga::ShaderStage,
    glsl: Arc<str>,
    /// Uniform blocks and samplers by name, and the slot each goes to.
    names: Vec<(String, Register, u8)>,
    /// Texture units and the sampler slot each is sampled with.
    samplers: Vec<(u8, u8)>,
    /// Attributes (vertex) or outputs (fragment) to bind by name, and their locations.
    varyings: Vec<(String, u32)>,
    reads_vertex_index: bool,
}

impl Source {
    /// `stage` as GLSL under `layout`, translated if no live program has it yet.
    pub(crate) fn translation(&self, stage: &Stage<'_>, layout: &Layout) -> Result<Arc<Translation>, String> {
        let mut constants = Vec::new();
        for (name, value) in stage.constants {
            constants.extend_from_slice(name.as_bytes());
            constants.push(0);
            constants.extend_from_slice(&value.to_ne_bytes());
        }
        let key = TranslationKey {
            stage: stage.stage as u8,
            entry_point: stage.entry_point.clone(),
            constants,
            slots: layout.groups.clone(),
        };
        if let Some(translation) = self.translations.lock().get(&key).and_then(Weak::upgrade) {
            return Ok(translation);
        }
        let translation = Arc::new(translate(&self.module, &self.info, stage, layout)?);
        let mut translations = self.translations.lock();
        translations.retain(|_, translation| translation.strong_count() > 0);
        translations.insert(key, Arc::downgrade(&translation));
        Ok(translation)
    }

    /// The entry point of `stage` a pipeline names, or the module's only one.
    pub(crate) fn entry_point(&self, stage: naga::ShaderStage, named: Option<&str>) -> Result<String, String> {
        if let Some(name) = named {
            return Ok(name.to_string());
        }
        let mut entries = self.module.entry_points.iter().filter(|ep| ep.stage == stage);
        match (entries.next(), entries.next()) {
            (Some(ep), None) => Ok(ep.name.clone()),
            _ => Err(format!("integra-webgl: name the {stage:?} entry point; the module has none or several")),
        }
    }
}

/// GLSL for one stage of `module`, with where its uniform blocks and textures go.
fn translate(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    stage: &Stage<'_>,
    layout: &Layout,
) -> Result<Translation, String> {
    if !matches!(stage.stage, naga::ShaderStage::Vertex | naga::ShaderStage::Fragment) {
        return Err(format!("integra-webgl: {:?} shaders (WebGL2 has only vertex and fragment shaders)", stage.stage));
    }
    let mut constants = naga::back::PipelineConstants::default();
    for &(name, value) in stage.constants {
        constants.insert(name.to_string(), value);
    }
    let (module, info) = crate::work::PROCESS.time(|| {
        naga::back::pipeline_constants::process_overrides(
            module,
            info,
            Some((stage.stage, &stage.entry_point)),
            &constants,
        )
        .map_err(|e| format!("integra-webgl: pipeline constants: {e}"))
    })?;
    let entry_index = module
        .entry_points
        .iter()
        .position(|ep| ep.stage == stage.stage && ep.name == stage.entry_point)
        .ok_or_else(|| format!("integra-webgl: no {:?} entry point `{}`", stage.stage, stage.entry_point))?;
    // WebGL2 has no `EXT_texture_shadow_lod` (wgpu-hal looks for the `GL_` name only) and no
    // draw parameters, so neither flag is set.
    let options = naga::back::glsl::Options {
        version: GLSL,
        writer_flags: naga::back::glsl::WriterFlags::ADJUST_COORDINATE_SPACE
            | naga::back::glsl::WriterFlags::FORCE_POINT_SIZE,
        binding_map: layout.binding_map.clone(),
        zero_initialize_workgroup_memory: true,
    };
    use naga::proc::BoundsCheckPolicy as Policy;
    let policies = naga::proc::BoundsCheckPolicies {
        index: Policy::Unchecked,
        buffer: Policy::Unchecked,
        image_load: Policy::Unchecked,
        binding_array: Policy::Unchecked,
    };
    let pipeline_options = naga::back::glsl::PipelineOptions {
        shader_stage: stage.stage,
        entry_point: stage.entry_point.clone(),
        multiview: None,
    };
    let mut glsl = String::new();
    let reflection = crate::work::WRITE
        .time(|| {
            naga::back::glsl::Writer::new(&mut glsl, &module, &info, &options, &pipeline_options, policies)
                .and_then(|mut writer| writer.write())
        })
        .map_err(|e| format!("integra-webgl: GLSL for `{}`: {e}", stage.entry_point))?;
    let mut names = Vec::new();
    let mut samplers = Vec::new();
    let entry_info = info.get_entry_point(entry_index);
    // Validation guarantees that every uniform, texture and sampler a stage uses is bound.
    for (handle, var) in module.global_variables.iter() {
        if entry_info[handle].is_empty() || var.space != naga::AddressSpace::Uniform {
            continue;
        }
        let binding = var.binding.as_ref().expect("uniforms are bound");
        if let Some(name) = reflection.uniforms.get(&handle) {
            names.push((name.clone(), Register::Uniform, layout.slot(binding.group, binding.binding)?));
        }
    }
    for (name, mapping) in reflection.texture_mapping {
        let var = &module.global_variables[mapping.texture];
        if let naga::TypeInner::Image { class: naga::ImageClass::Storage { .. }, .. } = module.types[var.ty].inner {
            return Err("integra-webgl: storage textures (WebGL2 has none)".into());
        }
        let binding = var.binding.as_ref().expect("textures are bound");
        let unit = layout.slot(binding.group, binding.binding)?;
        names.push((name, Register::Texture, unit));
        if let Some(sampler) = mapping.sampler {
            let binding = module.global_variables[sampler].binding.as_ref().expect("samplers are bound");
            samplers.push((unit, layout.slot(binding.group, binding.binding)?));
        }
    }
    let varyings = reflection.varying.into_iter().map(|(name, location)| (name, location.location)).collect();
    let reads_vertex_index = glsl.contains("gl_VertexID");
    Ok(Translation { stage: stage.stage, glsl: glsl.into(), names, samplers, varyings, reads_vertex_index })
}

/// What a program is made of: its stages' GLSL and the slots its bindings go to.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct ProgramKey {
    stages: Vec<(u8, Arc<str>)>,
    slots: Box<[Option<GroupSlots>]>,
}

/// Live programs by what they are made of. A program is owned by the pipelines that use it;
/// the entries of programs gone are dropped as programs are deleted.
pub(crate) type ProgramCache = HashMap<ProgramKey, Weak<Program>>;

/// A program and what draws need to know of it.
pub(crate) struct Program {
    shared: Arc<Shared>,
    pub(crate) raw: glow::Program,
    /// Each texture unit it reads, and the sampler slot of the layout it is sampled with: none
    /// where texels are only loaded.
    pub(crate) units: Vec<(u8, Option<u8>)>,
    /// Whether its vertex shader asks for the vertex index, which no `base_vertex` reaches.
    pub(crate) reads_vertex_index: bool,
    /// The link, until it is checked and the program set up.
    pending: Lock<Option<Pending>>,
    /// Once linked and set up: the `first_instance` uniform, if the program reads it.
    linked: OnceLock<Option<glow::UniformLocation>>,
    /// The `first_instance` uniform's value, as last set.
    pub(crate) first_instance: AtomicU32,
    /// Keeps the translations cached while the program lives.
    _translations: Vec<Arc<Translation>>,
}

/// A program linked but not yet checked.
struct Pending {
    shaders: Vec<glow::Shader>,
    names: Vec<(String, Register, u8)>,
    vertex: bool,
}

// SAFETY: natively GL names and uniform locations are plain integers.
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Send for Program {}
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Sync for Program {}

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Program").field("raw", &self.raw).finish_non_exhaustive()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.shared.garbage.lock().push(Garbage::Program(self.raw));
    }
}

impl Program {
    /// Whether the program is linked and set up, finishing that now (waiting for the driver if
    /// it is still compiling) if it was pending. False if it failed to link; the error goes to
    /// `failures`, once.
    pub(crate) fn ready(&self, gl: &glow::Context, state: &mut GlState, failures: &mut Vec<String>) -> bool {
        if self.linked.get().is_some() {
            return true;
        }
        let Some(pending) = self.pending.lock().take() else { return false };
        match crate::work::LINK.time_more(|| finish(gl, state, self.raw, pending)) {
            Ok(first_instance) => {
                let _ = self.linked.set(first_instance);
                true
            }
            Err(error) => {
                failures.push(error);
                false
            }
        }
    }

    /// The `first_instance` uniform, once the program is ready.
    pub(crate) fn first_instance_location(&self) -> Option<&glow::UniformLocation> {
        self.linked.get().and_then(Option::as_ref)
    }

    /// Whether the program is not yet checked and set up.
    pub(crate) fn pending(&self) -> bool {
        self.pending.lock().is_some()
    }
}

/// The program for `stages` under `layout`: a live one made of the same GLSL and slots, else a
/// new one, linked (and with parallel compilation, left to the driver to finish).
pub(crate) fn program(
    gl: &glow::Context,
    rt: &mut Runtime,
    shared: &Arc<Shared>,
    translations: Vec<Arc<Translation>>,
    layout: &Layout,
) -> Result<Arc<Program>, String> {
    let key = ProgramKey {
        stages: translations.iter().map(|t| (t.stage as u8, t.glsl.clone())).collect(),
        slots: layout.groups.clone(),
    };
    if let Some(program) = rt.programs.get(&key).and_then(Weak::upgrade) {
        return Ok(program);
    }
    let program = Arc::new(crate::work::LINK.time(|| link(gl, shared, translations))?);
    rt.programs_linked += 1;
    if !shared.caps.private.parallel_shader_compile {
        let mut failures = Vec::new();
        if !program.ready(gl, &mut rt.state, &mut failures) {
            return Err(failures.concat());
        }
    }
    rt.programs.insert(key, Arc::downgrade(&program));
    Ok(program)
}

/// Compile the stages and link them, without asking how either went.
fn link(gl: &glow::Context, shared: &Arc<Shared>, translations: Vec<Arc<Translation>>) -> Result<Program, String> {
    // SAFETY (all `unsafe` here): objects are created on, and used with, this context.
    let raw = unsafe { gl.create_program() }?;
    let mut names = Vec::new();
    let mut units = [None; MAX_TEXTURE_SLOTS];
    let mut sources: Vec<(u32, &str)> = Vec::new();
    for translation in &translations {
        let kind = match translation.stage {
            naga::ShaderStage::Vertex => glow::VERTEX_SHADER,
            _ => glow::FRAGMENT_SHADER,
        };
        for (name, location) in &translation.varyings {
            match translation.stage {
                naga::ShaderStage::Vertex => unsafe { gl.bind_attrib_location(raw, *location, name) },
                _ => unsafe { gl.bind_frag_data_location(raw, *location, name) },
            }
        }
        names.extend(translation.names.iter().cloned());
        for (_, register, unit) in &translation.names {
            if *register == Register::Texture {
                units[*unit as usize].get_or_insert(None);
            }
        }
        for &(unit, sampler) in &translation.samplers {
            units[unit as usize] = Some(Some(sampler));
        }
        sources.push((kind, &translation.glsl));
    }
    if translations.iter().all(|t| t.stage == naga::ShaderStage::Vertex) {
        sources.push((glow::FRAGMENT_SHADER, "#version 300 es\n void main(void) {}"));
    }
    let mut shaders = Vec::new();
    for (kind, source) in sources {
        match unsafe { gl.create_shader(kind) } {
            Ok(shader) => unsafe {
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                gl.attach_shader(raw, shader);
                shaders.push(shader);
            },
            Err(error) => {
                unsafe {
                    for shader in shaders {
                        gl.delete_shader(shader);
                    }
                    gl.delete_program(raw);
                }
                return Err(error);
            }
        }
    }
    unsafe { gl.link_program(raw) };
    let vertex = translations.iter().any(|t| t.stage == naga::ShaderStage::Vertex);
    Ok(Program {
        shared: shared.clone(),
        raw,
        units: (0..).zip(units).filter_map(|(unit, sampler)| Some((unit, sampler?))).collect(),
        reads_vertex_index: translations.iter().any(|t| t.reads_vertex_index),
        pending: Lock::new(Some(Pending { shaders, names, vertex })),
        linked: OnceLock::new(),
        first_instance: AtomicU32::new(0),
        _translations: translations,
    })
}

/// Check a link and set the program up: bindings pointed at their slots, the `first_instance`
/// uniform found. The error names the shader that did not compile, else gives the link's log.
fn finish(
    gl: &glow::Context,
    state: &mut GlState,
    raw: glow::Program,
    pending: Pending,
) -> Result<Option<glow::UniformLocation>, String> {
    // SAFETY (all `unsafe` here): the program and its shaders belong to this context; shaders
    // deleted while attached go with the program.
    unsafe {
        let linked = gl.get_program_link_status(raw);
        let mut error = None;
        for &shader in &pending.shaders {
            if !linked && error.is_none() && !gl.get_shader_compile_status(shader) {
                let log = gl.get_shader_info_log(shader);
                error = Some(format!("integra-webgl: a shader does not compile: {log}"));
            }
            gl.delete_shader(shader);
        }
        if !linked {
            let log = gl.get_program_info_log(raw);
            return Err(error.unwrap_or_else(|| format!("integra-webgl: the program does not link: {log}")));
        }
    }
    state.program(gl, Some(raw));
    for (name, register, slot) in pending.names {
        // SAFETY: the program is linked and current.
        unsafe {
            match register {
                Register::Uniform => {
                    let index = gl
                        .get_uniform_block_index(raw, &name)
                        .ok_or_else(|| format!("integra-webgl: no uniform block {name}"))?;
                    gl.uniform_block_binding(raw, index, slot as u32);
                }
                Register::Texture => {
                    let location = gl.get_uniform_location(raw, &name);
                    gl.uniform_1_i32(location.as_ref(), slot as i32);
                }
            }
        }
    }
    // SAFETY: as above.
    Ok(if pending.vertex {
        unsafe { gl.get_uniform_location(raw, naga::back::glsl::FIRST_INSTANCE_BINDING) }
    } else {
        None
    })
}

// ---- pipelines ---------------------------------------------------------------------------------

/// One vertex buffer slot of a vertex layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct VertexBuffer {
    pub(crate) stride: u32,
    pub(crate) instance: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Attribute {
    pub(crate) location: u32,
    pub(crate) offset: u32,
    pub(crate) buffer: u32,
    pub(crate) format: VertexFormatDesc,
}

/// A pipeline's vertex input, shared by every pipeline that reads the same layout (its `id`
/// keys the vertex array cache).
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct VertexLayout {
    pub(crate) buffers: Vec<Option<VertexBuffer>>,
    pub(crate) attributes: Vec<Attribute>,
}

#[derive(Debug)]
pub(crate) struct Pipeline {
    /// `None` if the pipeline failed to build (its draws are skipped; the error was reported).
    pub(crate) program: Option<Arc<Program>>,
    pub(crate) layout: Arc<Layout>,
    pub(crate) vertex: Arc<VertexLayout>,
    pub(crate) vertex_id: u32,
    /// Vertex buffer slots that step per instance.
    pub(crate) instance_mask: u32,
    pub(crate) topology: u32,
    pub(crate) raster: Raster,
}

#[derive(Debug)]
pub struct RenderPipeline(pub(crate) Arc<Pipeline>);

impl wgpu::custom::RenderPipelineInterface for RenderPipeline {
    fn get_bind_group_layout(&self, index: u32) -> wgpu::custom::DispatchBindGroupLayout {
        let entries = self.0.layout.layouts[index as usize].clone().expect("a group of the pipeline's layout");
        wgpu::custom::DispatchBindGroupLayout::custom(crate::resource::BindGroupLayout { entries })
    }
}

/// The vertex layout of `buffers`.
pub(crate) fn vertex_layout(buffers: &[Option<wgpu::VertexBufferLayout<'_>>]) -> Result<(VertexLayout, u32), String> {
    if buffers.len() > MAX_VERTEX_BUFFERS {
        return Err(format!("integra-webgl: at most {MAX_VERTEX_BUFFERS} vertex buffers"));
    }
    let mut layout = VertexLayout { buffers: Vec::new(), attributes: Vec::new() };
    let mut instance_mask = 0;
    for (index, buffer) in buffers.iter().enumerate() {
        let Some(buffer) = buffer else {
            layout.buffers.push(None);
            continue;
        };
        if buffer.array_stride > u64::from(MAX_VERTEX_STRIDE) {
            return Err(format!(
                "integra-webgl: vertex buffer {index}: {} bytes a vertex, of at most {MAX_VERTEX_STRIDE} (WebGL's)",
                buffer.array_stride
            ));
        }
        let instance = buffer.step_mode == wgpu::VertexStepMode::Instance;
        if instance {
            instance_mask |= 1 << index;
        }
        for attribute in buffer.attributes {
            layout.attributes.push(Attribute {
                location: attribute.shader_location,
                offset: attribute.offset as u32,
                buffer: index as u32,
                format: conv::describe_vertex_format(attribute.format),
            });
        }
        layout.buffers.push(Some(VertexBuffer { stride: buffer.array_stride as u32, instance }));
    }
    Ok((layout, instance_mask))
}

/// An error for colour targets that differ in their blending or write mask where the context blends
/// them all alike: WebGL2, but for an extension glow has no calls of.
pub(crate) fn can_blend(raster: &Raster, flags: wgpu::DownlevelFlags) -> Result<(), String> {
    if matches!(raster.targets, Targets::Each(_)) && !flags.contains(wgpu::DownlevelFlags::INDEPENDENT_BLEND) {
        return Err(crate::device::unsupported("colour targets that blend or mask differently"));
    }
    Ok(())
}

/// A pipeline's fixed-function state, as wgpu's GL backend sets it.
pub(crate) fn raster(desc: &wgpu::RenderPipelineDescriptor<'_>) -> Raster {
    let depth_stencil = desc.depth_stencil.as_ref();
    let targets: Vec<ColorTarget> = desc
        .fragment
        .iter()
        .flat_map(|f| f.targets.iter().flatten())
        .map(|t| {
            let w = t.write_mask;
            ColorTarget {
                mask: [
                    w.contains(wgpu::ColorWrites::RED),
                    w.contains(wgpu::ColorWrites::GREEN),
                    w.contains(wgpu::ColorWrites::BLUE),
                    w.contains(wgpu::ColorWrites::ALPHA),
                ],
                blend: t.blend.as_ref().map(conv::map_blend),
            }
        })
        .collect();
    let targets = match targets.first() {
        None => Targets::All(ColorTarget::DEFAULT),
        Some(first) if targets.iter().all(|t| t == first) => Targets::All(*first),
        Some(_) => Targets::Each(targets),
    };
    // A stencil test with no stencil buffer, or one that keeps everything, changes nothing: it is
    // left off rather than set up.
    let stencil = depth_stencil.filter(|ds| ds.format.has_stencil_aspect() && ds.stencil.is_enabled()).map(|ds| {
        let face = |f: &wgpu::StencilFaceState| StencilFace {
            function: conv::map_compare_func(f.compare),
            ops: StencilOps {
                fail: conv::map_stencil_op(f.fail_op),
                depth_fail: conv::map_stencil_op(f.depth_fail_op),
                pass: conv::map_stencil_op(f.pass_op),
            },
        };
        Stencil {
            front: face(&ds.stencil.front),
            back: face(&ds.stencil.back),
            read_mask: ds.stencil.read_mask,
            write_mask: ds.stencil.write_mask,
        }
    });
    Raster {
        front_face: conv::map_front_face(desc.primitive.front_face),
        cull_face: conv::map_cull_face(desc.primitive.cull_mode),
        depth: depth_stencil.map(|ds| {
            (conv::map_compare_func(ds.depth_compare.unwrap_or_default()), ds.depth_write_enabled.unwrap_or_default())
        }),
        bias: depth_stencil
            .map(|ds| ds.bias)
            .filter(|bias| bias.is_enabled())
            .map(|bias| (bias.slope_scale, bias.constant as f32)),
        stencil,
        alpha_to_coverage: desc.multisample.alpha_to_coverage_enabled,
        targets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_that_blend_differently_are_refused_where_they_blend_alike() {
        let blended =
            ColorTarget { blend: Some(conv::map_blend(&wgpu::BlendState::ALPHA_BLENDING)), ..ColorTarget::DEFAULT };
        let alike = Raster { targets: Targets::All(blended), ..Raster::unused() };
        let apart = Raster { targets: Targets::Each(vec![blended, ColorTarget::DEFAULT]), ..Raster::unused() };
        let (webgl, more) = (wgpu::DownlevelFlags::empty(), wgpu::DownlevelFlags::INDEPENDENT_BLEND);
        assert_eq!((can_blend(&alike, webgl), can_blend(&apart, more)), (Ok(()), Ok(())));
        assert!(can_blend(&apart, webgl).unwrap_err().contains("blend or mask differently"));
    }
}
