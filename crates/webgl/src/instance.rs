//! The instance and adapter: where the context comes from, and what it can do.

use crate::caps::Caps;
use crate::device::{Device, Queue, Shared};
use crate::gl::Gl;
use std::sync::Arc;

/// The integra-webgl instance; wrap it with [`wgpu::Instance::from_custom`].
///
/// In the browser, [`wgpu::Instance::create_surface`] on it takes the canvas's WebGL2 context, and
/// [`wgpu::Instance::request_adapter`] with that surface as `compatible_surface` gives the adapter.
/// Every surface made after the first draws through the first's context (`surface`, *Insets*).
/// Natively make it with [`Instance::borrowing`].
#[derive(Debug, Default)]
pub struct Instance {
    #[cfg(not(target_arch = "wasm32"))]
    gl: Option<Arc<Gl>>,
    /// In the browser, the first surface's context, canvas and swap chain: every surface made
    /// after it draws through them (`surface`, *Insets*).
    #[cfg(target_arch = "wasm32")]
    home: crate::sync::Lock<Option<crate::surface::Home>>,
}

impl Instance {
    /// Natively, an instance whose one adapter draws on the GL context of `device`, a device of
    /// wgpu's own GLES backend that is used for nothing else (for tests: the same driver wgpu's
    /// GL output is compared with).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn borrowing(device: wgpu::Device) -> Result<Instance, String> {
        Ok(Instance { gl: Some(Arc::new(Gl::borrow(device)?)) })
    }

    /// The adapter on `gl`, or why the context is not enough (older than ES 3.0 or GL 3.3).
    fn adapter(
        &self,
        gl: Arc<Gl>,
        #[cfg(target_arch = "wasm32")] canvas: Option<web_sys::EventTarget>,
    ) -> Result<Adapter, String> {
        let caps = gl.with(Caps::probe)?;
        Ok(Adapter {
            gl,
            caps: Arc::new(caps),
            #[cfg(target_arch = "wasm32")]
            canvas,
        })
    }
}

/// Natively: wgpu's GL adapter that `choose` picks among the GL adapters' infos (the headless
/// renderer's adapter policy, which may refuse them all), a device opened on it, and an
/// [`Instance`] borrowing its context.
#[cfg(not(target_arch = "wasm32"))]
pub async fn native_instance(
    choose: impl Fn(&[wgpu::AdapterInfo]) -> Result<usize, String>,
) -> Result<wgpu::Instance, String> {
    let gl = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let mut adapters = gl.enumerate_adapters(wgpu::Backends::GL).await;
    let infos: Vec<_> = adapters.iter().map(|a| a.get_info()).collect();
    let adapter = adapters.swap_remove(choose(&infos).map_err(|e| format!("integra-webgl: {e}"))?);
    let (device, _queue) = adapter.request_device(&Default::default()).await.map_err(|e| e.to_string())?;
    Ok(wgpu::Instance::from_custom(Instance::borrowing(device)?))
}

impl wgpu::custom::InstanceInterface for Instance {
    fn new(_desc: wgpu::InstanceDescriptor) -> Self {
        Instance::default()
    }

    unsafe fn create_surface(
        &self,
        target: wgpu::SurfaceTargetUnsafe,
    ) -> Result<wgpu::custom::DispatchSurface, wgpu::CreateSurfaceError> {
        #[cfg(target_arch = "wasm32")]
        {
            let mut home = self.home.lock();
            // SAFETY: wgpu passes a handle to a canvas value that lives through this call.
            let surface = unsafe { crate::surface::Surface::from_target(target, home.as_ref()) };
            if home.is_none() {
                *home = Some(surface.home());
            }
            Ok(wgpu::custom::DispatchSurface::custom(surface))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = target;
            unimplemented!("integra-webgl: natively it only draws into textures (no surfaces)")
        }
    }

    fn request_adapter(
        &self,
        options: &wgpu::RequestAdapterOptions<'_, '_>,
    ) -> std::pin::Pin<Box<dyn wgpu::custom::RequestAdapterFuture>> {
        #[cfg(target_arch = "wasm32")]
        let adapter = {
            let surface = options
                .compatible_surface
                .and_then(|s| s.as_custom::<crate::surface::Surface>())
                .expect("integra-webgl: in the browser, request the adapter for a surface (its canvas's context)");
            self.adapter(surface.gl.clone(), Some(surface.event_target()))
        };
        #[cfg(not(target_arch = "wasm32"))]
        let adapter = {
            let _ = options;
            self.adapter(self.gl.clone().expect("integra-webgl: natively, make the instance with `borrowing`"))
        };
        // A context too old for this backend is no adapter (wgpu's error has no room for why).
        let adapter =
            adapter.map(wgpu::custom::DispatchAdapter::custom).map_err(|_| wgpu::RequestAdapterError::NotFound {
                active_backends: wgpu::Backends::GL,
                requested_backends: wgpu::Backends::GL,
                supported_backends: wgpu::Backends::GL,
                no_fallback_backends: wgpu::Backends::empty(),
                no_adapter_backends: wgpu::Backends::GL,
                incompatible_surface_backends: wgpu::Backends::empty(),
            });
        Box::pin(std::future::ready(adapter))
    }

    fn poll_all_devices(&self, _force_wait: bool) -> bool {
        true
    }

    fn wgsl_language_features(&self) -> wgpu::WgslLanguageFeatures {
        use naga::front::wgsl::ImplementedLanguageExtension as E;
        E::all().iter().fold(wgpu::WgslLanguageFeatures::empty(), |all, extension| {
            all | match extension {
                E::ReadOnlyAndReadWriteStorageTextures => {
                    wgpu::WgslLanguageFeatures::ReadOnlyAndReadWriteStorageTextures
                }
                E::Packed4x8IntegerDotProduct => wgpu::WgslLanguageFeatures::Packed4x8IntegerDotProduct,
                E::PointerCompositeAccess => wgpu::WgslLanguageFeatures::PointerCompositeAccess,
            }
        })
    }

    fn enumerate_adapters(
        &self,
        backends: wgpu::Backends,
    ) -> std::pin::Pin<Box<dyn wgpu::custom::EnumerateAdapterFuture>> {
        #[cfg(not(target_arch = "wasm32"))]
        let adapters = match &self.gl {
            Some(gl) if backends.contains(wgpu::Backends::GL) => {
                self.adapter(gl.clone()).map(wgpu::custom::DispatchAdapter::custom).into_iter().collect()
            }
            _ => Vec::new(),
        };
        // In the browser an adapter needs a surface's context.
        #[cfg(target_arch = "wasm32")]
        let adapters = {
            let _ = backends;
            Vec::new()
        };
        Box::pin(std::future::ready(adapters))
    }
}

#[derive(Debug)]
pub struct Adapter {
    gl: Arc<Gl>,
    pub(crate) caps: Arc<Caps>,
    #[cfg(target_arch = "wasm32")]
    canvas: Option<web_sys::EventTarget>,
}

impl wgpu::custom::AdapterInterface for Adapter {
    fn request_device(
        &self,
        desc: &wgpu::DeviceDescriptor<'_>,
    ) -> std::pin::Pin<Box<dyn wgpu::custom::RequestDeviceFuture>> {
        let shared = Shared::open(
            self.gl.clone(),
            self.caps.clone(),
            desc,
            #[cfg(target_arch = "wasm32")]
            self.canvas.clone(),
        );
        let device = wgpu::custom::DispatchDevice::custom(Device(shared.clone()));
        let queue = wgpu::custom::DispatchQueue::custom(Queue(shared));
        Box::pin(std::future::ready(Ok((device, queue))))
    }

    fn is_surface_supported(&self, surface: &wgpu::custom::DispatchSurface) -> bool {
        #[cfg(target_arch = "wasm32")]
        return surface.as_custom::<crate::surface::Surface>().is_some_and(|s| Arc::ptr_eq(&s.gl, &self.gl));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = surface;
            false
        }
    }

    fn features(&self) -> wgpu::Features {
        self.caps.features
    }

    fn limits(&self) -> wgpu::Limits {
        self.caps.limits.clone()
    }

    fn downlevel_capabilities(&self) -> wgpu::DownlevelCapabilities {
        self.caps.downlevel.clone()
    }

    fn get_info(&self) -> wgpu::AdapterInfo {
        self.caps.info.clone()
    }

    fn get_texture_format_features(&self, format: wgpu::TextureFormat) -> wgpu::TextureFormatFeatures {
        self.caps.format_features(format)
    }

    fn get_presentation_timestamp(&self) -> wgpu::PresentationTimestamp {
        wgpu::PresentationTimestamp::INVALID_TIMESTAMP
    }

    fn cooperative_matrix_properties(&self) -> Vec<wgpu::wgt::CooperativeMatrixProperties> {
        Vec::new()
    }
}

/// Fires the device's lost callback when the browser takes the canvas's context away
/// (`webglcontextlost`); removed when the device goes.
#[cfg(target_arch = "wasm32")]
pub(crate) struct LostListener {
    target: web_sys::EventTarget,
    closure: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

#[cfg(target_arch = "wasm32")]
impl LostListener {
    pub(crate) fn new(
        target: web_sys::EventTarget,
        lost: Arc<crate::sync::Lock<Option<wgpu::custom::BoxDeviceLostCallback>>>,
    ) -> LostListener {
        use wasm_bindgen::JsCast;
        let closure = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
            let callback = lost.lock().take();
            if let Some(callback) = callback {
                callback(wgpu::DeviceLostReason::Unknown, "the WebGL context was lost".into());
            }
        });
        let _ = target.add_event_listener_with_callback("webglcontextlost", closure.as_ref().unchecked_ref());
        LostListener { target, closure }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for LostListener {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        let _ =
            self.target.remove_event_listener_with_callback("webglcontextlost", self.closure.as_ref().unchecked_ref());
    }
}
