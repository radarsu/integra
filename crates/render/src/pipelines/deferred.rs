//! A pipeline and its cache entry share a single recipe. The first bind consumes the
//! recipe, releasing its device, layout and vertex descriptions. A preview consumes
//! the very same recipes in the paced startup pass, before drawing any frames.

use super::{Builder, PipelineKey, startup};
#[cfg(target_arch = "wasm32")]
use std::rc::Rc as Shared;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc as Shared;
use std::sync::{Mutex, OnceLock};

#[cfg(not(target_arch = "wasm32"))]
type Factory<T> = Box<dyn FnOnce() -> T + Send + Sync>;
#[cfg(target_arch = "wasm32")]
type Factory<T> = Box<dyn Fn() -> T>;

pub(crate) type RenderPipeline = Deferred<wgpu::RenderPipeline>;
pub(crate) type ComputePipeline = Deferred<wgpu::ComputePipeline>;

struct Recipe<T> {
    made: OnceLock<T>,
    make: Mutex<Option<Factory<T>>>,
}

#[derive(Clone)]
pub(crate) struct Deferred<T>(Shared<Recipe<T>>);

impl<T> Deferred<T> {
    pub(crate) fn new(make: Factory<T>) -> Self {
        Self(Shared::new(Recipe { made: OnceLock::new(), make: Mutex::new(Some(make)) }))
    }

    pub(crate) fn get(&self) -> Option<&T> {
        self.0.made.get()
    }

    /// Selective warm-up works on the live cache. Only replay the descriptor in
    /// the browser's first pass. Its stand-in must never enter the OnceLock.
    pub(super) async fn warm(&self, pass: Option<&startup::Pass<'_>>, key: &PipelineKey) {
        startup::pipeline_step(pass, key, || {
            #[cfg(target_arch = "wasm32")]
            if pass.is_some() {
                if let Some(make) = self.0.make.lock().unwrap().as_ref() {
                    drop(make());
                }
                return;
            }
            let _ = &**self;
        })
        .await;
    }

    pub(super) async fn prepare(self, builder: &Builder<'_>, key: &PipelineKey) -> Self {
        if builder.prewarm {
            startup::pipeline_step(builder.pass, key, || {
                let _ = &*self;
            })
            .await;
        }
        self
    }
}

impl<T> std::ops::Deref for Deferred<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.made.get_or_init(|| {
            let make = self.0.make.lock().unwrap().take().expect("unbuilt pipeline has a recipe");
            make()
        })
    }
}

impl<T> PartialEq for Deferred<T> {
    fn eq(&self, other: &Self) -> bool {
        Shared::ptr_eq(&self.0, &other.0)
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Deferred<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}
