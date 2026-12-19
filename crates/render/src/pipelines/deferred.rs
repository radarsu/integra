//! A pipeline and its cache entry share a single recipe. The first bind consumes the
//! recipe, releasing its device, layout and vertex descriptions. A preview consumes
//! the very same recipes in the paced startup pass, before drawing any frames.

use super::{Builder, PipelineKey, startup};
#[cfg(target_arch = "wasm32")]
use std::rc::Rc as Shared;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc as Shared;
use std::sync::LazyLock;

#[cfg(not(target_arch = "wasm32"))]
type Factory<T> = Box<dyn FnOnce() -> T + Send + Sync>;
#[cfg(target_arch = "wasm32")]
type Factory<T> = Box<dyn FnOnce() -> T>;

pub(crate) type RenderPipeline = Deferred<wgpu::RenderPipeline>;
pub(crate) type ComputePipeline = Deferred<wgpu::ComputePipeline>;

#[derive(Clone)]
pub(crate) struct Deferred<T>(Shared<LazyLock<T, Factory<T>>>);

impl<T> Deferred<T> {
    pub(crate) fn new(make: Factory<T>) -> Self {
        Self(Shared::new(LazyLock::new(make)))
    }

    pub(crate) fn get(&self) -> Option<&T> {
        LazyLock::get(&self.0)
    }

    pub(super) async fn prepare(self, builder: &Builder<'_>, key: &PipelineKey) -> Self {
        if builder.prewarm {
            startup::pipeline_step(builder.pass, key, || {
                LazyLock::force(&self.0);
            })
            .await;
        }
        self
    }
}

impl<T> std::ops::Deref for Deferred<T> {
    type Target = T;
    fn deref(&self) -> &T {
        LazyLock::force(&self.0)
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
