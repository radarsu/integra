//! The GL context every call goes to: [`Gl::with`] hands out a `&glow::Context` for one
//! operation.
//!
//! - **In the browser** it is the canvas's WebGL2 context, created by
//!   [`Instance::create_surface`](crate::Instance) with `antialias: false` (as wgpu does), and
//!   handed out directly.
//! - **Natively** (tests only) it is borrowed from a device of wgpu's own GLES backend, so the
//!   renderer's test suite can run on this backend over the same driver as wgpu's GL output it
//!   is compared with. The context is locked (made current on this thread) per operation; that
//!   device is never used for anything else, so nothing else touches the context's state.

#[cfg(target_arch = "wasm32")]
pub(crate) struct Gl {
    context: glow::Context,
}

#[cfg(target_arch = "wasm32")]
impl Gl {
    pub(crate) fn new(webgl: web_sys::WebGl2RenderingContext) -> Self {
        // An extension does nothing until it is asked for. glow asks for the ones it has calls of;
        // these, which `caps` reports formats from, it only lists.
        for name in ["EXT_texture_norm16", "EXT_render_snorm"] {
            let _ = webgl.get_extension(name);
        }
        Self { context: glow::Context::from_webgl2_context(webgl) }
    }

    #[inline]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&glow::Context) -> R) -> R {
        f(&self.context)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Gl {
    device: wgpu::Device,
}

#[cfg(not(target_arch = "wasm32"))]
impl Gl {
    /// `device` must be on wgpu's GLES backend.
    pub(crate) fn borrow(device: wgpu::Device) -> Result<Self, String> {
        // SAFETY: only used to check the backend; the guard is dropped at once.
        let gles = unsafe { device.as_hal::<wgpu::hal::api::Gles>() }.is_some();
        if gles { Ok(Self { device }) } else { Err("integra-webgl: the device is not on wgpu's GLES backend".into()) }
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&glow::Context) -> R) -> R {
        // SAFETY: the device is on the GLES backend (checked in `borrow`); its context is used
        // only through this lock, and wgpu's own device never runs commands on it.
        let device = unsafe { self.device.as_hal::<wgpu::hal::api::Gles>() }.expect("a GLES device");
        let gl = device.context().lock();
        f(&gl)
    }
}

impl std::fmt::Debug for Gl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gl")
    }
}
