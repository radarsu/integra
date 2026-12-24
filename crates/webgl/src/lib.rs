//! # integra-webgl
//!
//! A [wgpu](https://wgpu.rs) backend written straight over WebGL2 (through [`glow`]), plugged in
//! through wgpu's `custom` backend API. In browsers without WebGPU, integra-render draws on it
//! instead of wgpu's own WebGL backend: every wgpu call the renderer makes comes here directly,
//! with no wgpu-core (validation, resource tracking, per-submit maintenance) or wgpu-hal
//! (command buffers recorded, then replayed with a full GL state reset each) in between. The
//! renderer's code stays wgpu code.
//!
//! A frame is carried out the way three.js's WebGL renderer carries out its own:
//!
//! - **Recording** (`command`) writes a compact list of commands. Bind groups resolve to binding
//!   slots, and a draw's vertex input to the key of a cached vertex array, as they are recorded.
//! - **Submitting** (`execute`) runs the list into GL through a **state cache** (`state`) that
//!   skips every call that would set what is already set (program, bindings, blend, depth,
//!   masks, viewport, …), with **vertex arrays** made once per vertex input and kept (`vertex`),
//!   and **framebuffers** made once per attachment set, mip levels aside (a chain rendered level
//!   by level re-attaches levels to one framebuffer).
//! - **Uploads** go straight to GL: `write_buffer` is one `bufferSubData`, `write_texture` one
//!   `texSubImage*` from the caller's bytes, but for writes of more than a few megabytes: those
//!   are copied into a staging buffer at once and their textures filled from it at the next
//!   submit, after every copy (`device`, `STAGE_ABOVE`). Block-compressed textures (BC,
//!   ETC2, ASTC, each where its feature is reported: `caps`) take their blocks through
//!   `compressedTexSubImage*`, packed tight as WebGL2 needs them (`upload`).
//! - **Programs** are shared by every pipeline made of the same GLSL and binding slots, compiled
//!   in parallel where the context has `KHR_parallel_shader_compile`, and deleted with the last
//!   pipeline that uses them; parsed WGSL and translated stages are shared the same way
//!   (`shader`). [`shader_work`] counts what that costs.
//!
//! **Same pixels as wgpu's WebGL backend.** Shaders are translated by the same naga GLSL writer
//! with the same options and binding numbers (`shader`); adapter limits, features and format
//! capabilities are probed as wgpu-hal probes them (`caps`), but for the count and stride of vertex
//! buffers, held to what this backend and WebGL2 take; and the conventions that shape the
//! output are wgpu-hal's: render targets stored upside down (`ADJUST_COORDINATE_SPACE`) with the
//! front face swapped to match, viewport and scissor not flipped, `first_instance` emulated by
//! offsetting per-instance buffers plus a uniform, clears through `clearBuffer*`, multisampled
//! targets as renderbuffers resolved with a blit, and an sRGB surface presented through wgpu's
//! own encoding program (`surface`). Natively, with `INTEGRA_BACKEND=webgl`, headless renderers
//! (and so the renderer's tests) run on this backend over a GL context borrowed from one of
//! wgpu's GL devices (desktop GL or ES: the shaders and conventions are WebGL2's either way).
//! `INTEGRA_WEBGL_CHECK=1` makes it check for a GL error after every command there.
//!
//! **Lifetimes** follow wgpu's: an object lives while anything (a view, a bind group, a bundle)
//! can reach it, and its GL name is deleted after the next submit once nothing can (`resource`).
//! Errors (a shader that does not parse, a program that does not link) go to wgpu's error
//! scopes and uncaptured-error handler.
//!
//! **Not supported**, because WebGL2 lacks them or the renderer does not use them: compute,
//! queries, indirect draws, ray tracing, mesh shaders, immediates, multiview, external textures,
//! passthrough shaders, pipeline caches, storage buffers and textures, cube views, colour targets
//! blending differently from one another, copies into, out of and readbacks of BGRA textures, copies
//! out of compressed ones, a base vertex where the shader reads the vertex's index, and `clear_texture`
//! of a format WebGL2 cannot render to. Asking for one reports a validation error naming what is
//! missing; an object asked for is a stand-in that does nothing (`unsupported`), a command is
//! dropped. Panics are left for broken invariants and for what wgpu gives a custom backend no way
//! to refuse (a canvas without a WebGL2 context, `get_mapped_range` of an unmapped buffer).
//!
//! In the browser: wrap an [`Instance`] with [`wgpu::Instance::from_custom`], create the surface
//! on the canvas, request the adapter for that surface. Natively (tests): [`native_instance`].

mod caps;
mod command;
mod conv;
mod device;
mod execute;
mod gl;
mod hash;
mod instance;
mod resource;
mod shader;
mod state;
#[cfg(target_arch = "wasm32")]
mod surface;
mod sync;
mod unsupported;
mod upload;
mod vertex;
mod work;

pub use instance::Instance;
#[cfg(not(target_arch = "wasm32"))]
pub use instance::native_instance;
pub use work::{ShaderWork, shader_work};

/// What the backend has made so far, for tests and benchmarks: draws reuse vertex arrays and
/// framebuffers rather than making new ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Vertex arrays made.
    pub vertex_arrays: u64,
    /// Vertex arrays alive.
    pub vertex_arrays_alive: usize,
    /// Framebuffers alive.
    pub framebuffers: usize,
    /// Parsed WGSL sources alive (each shared by the modules made from it).
    pub sources: usize,
    /// Programs linked.
    pub programs_linked: u64,
    /// Programs alive (each owned by the pipelines that use it).
    pub programs: usize,
    /// Programs alive whose link is not yet checked (with parallel compilation, until first use).
    pub programs_pending: usize,
}

/// `device`'s [`Stats`], if it is an integra-webgl device.
pub fn stats(device: &wgpu::Device) -> Option<Stats> {
    let device = device.as_custom::<device::Device>()?;
    let rt = device.0.runtime.lock();
    let programs: Vec<_> = rt.programs.values().filter_map(std::sync::Weak::upgrade).collect();
    let stats = Stats {
        vertex_arrays: rt.vaos.created,
        vertex_arrays_alive: rt.vaos.len(),
        framebuffers: rt.framebuffers.len(),
        sources: device.0.sources.lock().values().filter(|s| s.strong_count() > 0).count(),
        programs_linked: rt.programs_linked,
        programs: programs.len(),
        programs_pending: programs.iter().filter(|p| p.pending()).count(),
    };
    drop(rt);
    // A program last held here goes to the garbage queue, which takes its own lock.
    drop(programs);
    Some(stats)
}
