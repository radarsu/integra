//! The canvas, in the browser. Its WebGL2 context is created with the surface (`antialias:
//! false`, as wgpu does). The surface's texture is an ordinary texture of the configured format,
//! rendered upside down like every target (see `shader.rs`); presenting draws it onto the
//! canvas's drawing buffer, flipped back, exactly as wgpu's WebGL surface does: an sRGB surface
//! through a small program that encodes sRGB (the drawing buffer is not sRGB), any other with a
//! flipping blit.
//!
//! **Insets.** A WebGL2 context draws on the canvas it was taken from and no other, and shares
//! nothing with another context. So every surface made after the first (an inset: integra-render's
//! `Inset`, a second picture of the same renderer on a canvas of its own) draws through the first
//! one's context ([`Home`]): presented, its picture is drawn onto the first canvas's drawing buffer
//! (its lower left corner) and copied from there onto its own canvas (a 2D context's `drawImage`,
//! in the same task, so the drawing buffer still holds it), and the first canvas is given its own
//! last picture back. The drawing buffer is premultiplied (the context's default), so the inset's
//! premultiplied picture is copied as it is, transparent where it is. An inset larger than the
//! first canvas is cut to it.

use crate::device::Shared;
use crate::gl::Gl;
use crate::resource::{Attachment, Raw, Texture, TextureInner};
use crate::state::Flag;
use crate::sync::Lock;
use glow::HasContext;
use std::sync::Arc;
use wasm_bindgen::JsCast;

#[derive(Clone, Debug)]
enum Canvas {
    Html(web_sys::HtmlCanvasElement),
    Offscreen(web_sys::OffscreenCanvas),
}

impl Canvas {
    fn set_size(&self, width: u32, height: u32) {
        match self {
            Canvas::Html(canvas) => {
                canvas.set_width(width);
                canvas.set_height(height);
            }
            Canvas::Offscreen(canvas) => {
                canvas.set_width(width);
                canvas.set_height(height);
            }
        }
    }

    fn height(&self) -> u32 {
        match self {
            Canvas::Html(canvas) => canvas.height(),
            Canvas::Offscreen(canvas) => canvas.height(),
        }
    }
}

/// What a surface presents: the texture of its configuration, made anew with each.
type Chain = Arc<Lock<Option<Arc<Swapchain>>>>;

/// The first surface's context, canvas and swap chain: what every surface made after it draws
/// through (see the module's *Insets*).
#[derive(Clone, Debug)]
pub(crate) struct Home {
    gl: Arc<Gl>,
    canvas: Canvas,
    swapchain: Chain,
}

/// A surface made after the first: its own canvas's 2D context, and the first's.
#[derive(Clone, Debug)]
struct Inset {
    context: web_sys::CanvasRenderingContext2d,
    home: Home,
}

#[derive(Debug)]
pub struct Surface {
    pub(crate) gl: Arc<Gl>,
    canvas: Canvas,
    swapchain: Chain,
    program: Lock<Option<glow::Program>>,
    /// Made after the first: drawn on the first's canvas, then copied onto its own.
    inset: Option<Inset>,
}

#[derive(Debug)]
struct Swapchain {
    texture: Arc<TextureInner>,
    size: (u32, u32),
    /// The sRGB present program, for an sRGB surface.
    program: Option<glow::Program>,
    /// The page behind the canvas never shows through (`CompositeAlphaMode::Opaque`): the first
    /// surface's.
    opaque: bool,
}

/// The texture handed out for a frame, and what presenting it needs.
#[derive(Debug)]
pub struct SurfaceOutput {
    swapchain: Arc<Swapchain>,
    inset: Option<Inset>,
}

impl wgpu::custom::SurfaceOutputDetailInterface for SurfaceOutput {
    fn texture_discard(&self) {}

    fn texture_release(&self) {}
}

impl Surface {
    /// The surface on the canvas `target` names: with its own WebGL2 context, or, made after the
    /// first surface (`home`), drawn through that one's and copied onto its canvas.
    ///
    /// # Safety
    ///
    /// `target`'s handle points at a canvas value that lives through this call.
    pub(crate) unsafe fn from_target(target: wgpu::SurfaceTargetUnsafe, home: Option<&Home>) -> Surface {
        use wgpu::rwh::RawWindowHandle;
        let wgpu::SurfaceTargetUnsafe::RawHandle { raw_window_handle, .. } = target else {
            panic!("integra-webgl: draws on a canvas")
        };
        if let Some(home) = home {
            let RawWindowHandle::WebCanvas(handle) = raw_window_handle else {
                panic!("integra-webgl: an inset draws on a canvas element, not {raw_window_handle:?}")
            };
            // SAFETY: as the function requires.
            let value: &wasm_bindgen::JsValue = unsafe { handle.obj.cast().as_ref() };
            let canvas: web_sys::HtmlCanvasElement = value.clone().unchecked_into();
            let context = match canvas.get_context("2d") {
                Ok(Some(context)) => context.unchecked_into::<web_sys::CanvasRenderingContext2d>(),
                other => panic!("integra-webgl: an inset's canvas.getContext('2d') gave {other:?}"),
            };
            return Surface {
                gl: home.gl.clone(),
                canvas: Canvas::Html(canvas),
                swapchain: Chain::default(),
                program: Lock::default(),
                inset: Some(Inset { context, home: home.clone() }),
            };
        }
        let options = js_sys::Object::new();
        js_sys::Reflect::set(&options, &"antialias".into(), &wasm_bindgen::JsValue::FALSE).expect("context options");
        let (canvas, context) = match raw_window_handle {
            RawWindowHandle::WebCanvas(handle) => {
                // SAFETY: as the function requires.
                let value: &wasm_bindgen::JsValue = unsafe { handle.obj.cast().as_ref() };
                let canvas: web_sys::HtmlCanvasElement = value.clone().unchecked_into();
                let context = canvas.get_context_with_context_options("webgl2", &options);
                (Canvas::Html(canvas), context)
            }
            RawWindowHandle::WebOffscreenCanvas(handle) => {
                // SAFETY: as the function requires.
                let value: &wasm_bindgen::JsValue = unsafe { handle.obj.cast().as_ref() };
                let canvas: web_sys::OffscreenCanvas = value.clone().unchecked_into();
                let context = canvas.get_context_with_context_options("webgl2", &options);
                (Canvas::Offscreen(canvas), context)
            }
            other => panic!("integra-webgl: draws on a canvas, not {other:?}"),
        };
        // wgpu offers no way for a custom backend to return this error, and nothing can be drawn
        // without the context.
        let context = match context {
            Ok(Some(context)) => context,
            Ok(None) => panic!(
                "integra-webgl: canvas.getContext('webgl2') returned null: no WebGL2, or the canvas has another context"
            ),
            Err(error) => panic!("integra-webgl: canvas.getContext('webgl2') threw {error:?}"),
        };
        let webgl: web_sys::WebGl2RenderingContext =
            context.dyn_into().expect("canvas context is a WebGl2RenderingContext");
        Surface {
            gl: Arc::new(Gl::new(webgl)),
            canvas,
            swapchain: Chain::default(),
            program: Lock::default(),
            inset: None,
        }
    }

    /// What surfaces made after this one (the first) draw through.
    pub(crate) fn home(&self) -> Home {
        Home { gl: self.gl.clone(), canvas: self.canvas.clone(), swapchain: self.swapchain.clone() }
    }

    pub(crate) fn event_target(&self) -> web_sys::EventTarget {
        match &self.canvas {
            Canvas::Html(canvas) => canvas.clone().into(),
            Canvas::Offscreen(canvas) => canvas.clone().into(),
        }
    }
}

impl wgpu::custom::SurfaceInterface for Surface {
    fn get_capabilities(&self, adapter: &wgpu::custom::DispatchAdapter) -> wgpu::SurfaceCapabilities {
        let adapter = adapter.as_custom::<crate::instance::Adapter>().expect("an integra-webgl adapter");
        let mut formats = vec![wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb];
        if adapter.caps.private.color_buffer_half_float {
            formats.push(wgpu::TextureFormat::Rgba16Float);
        }
        let format_capabilities = formats
            .iter()
            .map(|&format| wgpu::SurfaceFormatCapabilities { format, color_spaces: wgpu::SurfaceColorSpaces::SRGB })
            .collect();
        wgpu::SurfaceCapabilities {
            formats,
            format_capabilities,
            present_modes: vec![wgpu::PresentMode::Fifo],
            // An inset's picture is copied onto its canvas as the drawing buffer holds it.
            alpha_modes: vec![if self.inset.is_some() {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else {
                wgpu::CompositeAlphaMode::Opaque
            }],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        }
    }

    fn configure(&self, device: &wgpu::custom::DispatchDevice, config: &wgpu::SurfaceConfiguration) {
        let device = device.as_custom::<crate::device::Device>().expect("an integra-webgl device");
        self.canvas.set_size(config.width, config.height);
        let texture = device.create_texture_inner(&wgpu::TextureDescriptor {
            label: Some("surface"),
            size: wgpu::Extent3d { width: config.width, height: config.height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let program = config
            .format
            .is_srgb()
            .then(|| *self.program.lock().get_or_insert_with(|| device.0.with(|gl, _| present_program(gl))));
        let Raw::Texture { raw, target } = texture.raw else { unreachable!("the surface texture is sampled") };
        device.0.with(|gl, rt| {
            rt.state.bind_texture(gl, crate::state::SCRATCH_UNIT, target, raw);
            // SAFETY: the surface texture is bound.
            unsafe {
                gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
                gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            }
        });
        *self.swapchain.lock() = Some(Arc::new(Swapchain {
            texture: Arc::new(texture),
            size: (config.width, config.height),
            program,
            opaque: self.inset.is_none(),
        }));
    }

    fn get_current_texture(
        &self,
    ) -> (Option<wgpu::custom::DispatchTexture>, wgpu::SurfaceStatus, wgpu::custom::DispatchSurfaceOutputDetail) {
        let swapchain = self.swapchain.lock().clone().expect("integra-webgl: configure the surface first");
        let texture = wgpu::custom::DispatchTexture::custom(Texture(swapchain.texture.clone()));
        let detail =
            wgpu::custom::DispatchSurfaceOutputDetail::custom(SurfaceOutput { swapchain, inset: self.inset.clone() });
        (Some(texture), wgpu::SurfaceStatus::Good, detail)
    }
}

impl SurfaceOutput {
    pub(crate) fn present(&self, shared: &Shared) {
        draw(&self.swapchain, shared);
        if let Some(inset) = &self.inset {
            inset.copy(&self.swapchain, shared);
        }
    }
}

impl Inset {
    /// Copy what `swapchain` (this inset's) was just drawn as, in the first canvas's lower left
    /// corner, onto this inset's canvas; then give the first canvas its own last picture back.
    fn copy(&self, swapchain: &Swapchain, shared: &Shared) {
        let (w, h) = (swapchain.size.0 as f64, swapchain.size.1 as f64);
        let below = self.home.canvas.height() as f64 - h;
        let _ = self.context.clear_rect(0.0, 0.0, w, h);
        let _ = match &self.home.canvas {
            Canvas::Html(home) => {
                self.context.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                    home, 0.0, below, w, h, 0.0, 0.0, w, h,
                )
            }
            Canvas::Offscreen(home) => {
                self.context.draw_image_with_offscreen_canvas_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                    home, 0.0, below, w, h, 0.0, 0.0, w, h,
                )
            }
        };
        let own = self.home.swapchain.lock().clone();
        if let Some(own) = own {
            draw(&own, shared);
        }
    }
}

/// Draw `swapchain`'s texture onto the context's drawing buffer, from its lower left corner,
/// flipped back the right way up.
fn draw(swapchain: &Swapchain, shared: &Shared) {
    let (raw, target) = swapchain.texture.raw_texture().expect("the surface texture is sampled");
    let (w, h) = (swapchain.size.0 as i32, swapchain.size.1 as i32);
    shared.with(|gl, rt| {
        let state = &mut rt.state;
        state.flag(gl, Flag::ScissorTest, false);
        state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, None);
        match swapchain.program {
            Some(program) => {
                state.viewport(gl, [0, 0, w, h], [0.0, 1.0]);
                state.sampler(gl, 0, None);
                state.texture(gl, 0, target, raw, (0, 0));
                state.program(gl, Some(program));
                for flag in [Flag::DepthTest, Flag::StencilTest, Flag::Blend, Flag::CullFace, Flag::AlphaToCoverage] {
                    state.flag(gl, flag, false);
                }
                state.color_mask(gl, [true; 4]);
                state.scratch_vertex_array(gl);
                // SAFETY: the default framebuffer and the present program are bound.
                unsafe {
                    gl.draw_buffers(&[glow::BACK]);
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                }
            }
            None => {
                let key =
                    crate::command::FramebufferKey::single(Attachment::Texture { raw, target, level: 0, layer: None });
                let framebuffer = crate::execute::framebuffer(gl, rt, &key);
                let state = &mut rt.state;
                state.framebuffer(gl, glow::READ_FRAMEBUFFER, Some(framebuffer));
                state.framebuffer(gl, glow::DRAW_FRAMEBUFFER, None);
                // SAFETY: both framebuffers are bound; the blit flips Y back.
                unsafe { gl.blit_framebuffer(0, h, w, 0, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST) };
            }
        }
        if swapchain.opaque {
            // The drawing buffer's alpha is what the browser lays the canvas over the page with.
            rt.state.color_mask(gl, [false, false, false, true]);
            // SAFETY: the default framebuffer is bound for drawing, the scissor test off.
            unsafe { gl.clear_buffer_f32_slice(glow::COLOR, 0, &[0.0, 0.0, 0.0, 1.0]) };
        }
    });
}

/// wgpu's WebGL sRGB present program: a full-screen triangle sampling the surface texture with
/// Y flipped, encoding sRGB with integra-render's curve (post.wgsl's `srgb_encode`, which is
/// integra_math::color's; `mix` on a `bvec3` selects as WGSL's `select` does), in `highp`, the
/// texture read included: WebGL2 promises it in fragment shaders, and `mediump` (a sampler's
/// default is `lowp`) may be half precision, where the encode of a decoded byte can miss it by
/// one.
fn present_program(gl: &glow::Context) -> glow::Program {
    // SAFETY: objects made and linked on this context.
    unsafe {
        let program = gl.create_program().expect("integra-webgl: a program");
        for (kind, source) in [(glow::VERTEX_SHADER, PRESENT_VERTEX), (glow::FRAGMENT_SHADER, PRESENT_FRAGMENT)] {
            let shader = gl.create_shader(kind).expect("integra-webgl: a shader");
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        program
    }
}

const PRESENT_VERTEX: &str = "#version 300 es
precision mediump float;
// A triangle that fills the whole screen
const vec2[3] TRIANGLE_POS = vec2[](
  vec2( 0.0, -3.0),
  vec2(-3.0,  1.0),
  vec2( 3.0,  1.0)
);
const vec2[3] TRIANGLE_UV = vec2[](
  vec2( 0.5,  1.),
  vec2( -1.0,  -1.0),
  vec2( 2.0,  -1.0)
);
out vec2 uv;
void main() {
  uv = TRIANGLE_UV[gl_VertexID];
  gl_Position = vec4(TRIANGLE_POS[gl_VertexID], 0.0, 1.0);
}";

const PRESENT_FRAGMENT: &str = "#version 300 es
precision highp float;
in vec2 uv;
uniform highp sampler2D present_texture;
out vec4 frag;
vec3 srgb_encode(vec3 c) {
    vec3 l = clamp(c, 0.0, 1.0);
    return mix(1.055 * pow(l, vec3(1.0 / 2.4)) - 0.055, l * 12.92, lessThanEqual(l, vec3(0.0031308)));
}
void main() {
  vec4 linear = texture(present_texture, uv);
  frag = vec4(srgb_encode(linear.rgb), linear.a);
}";
