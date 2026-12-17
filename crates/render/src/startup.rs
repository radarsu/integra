//! Give the browser a turn between expensive graphics initialization steps. An async function
//! alone does not yield when wgpu's shader and pipeline creation calls are synchronous (WebGL2
//! in particular can wait on the graphics driver). Native tools need no event-loop turns.
//!
//! A page can also hold the steps back ([`hold_while`]): one the player is using right now (typing
//! into a form) would stutter at every step, so the steps wait until it is left alone.
//!
//! **Compiled ahead** ([`compiled_ahead`]). In a Chromium browser (its WebGPU is Dawn) a pipeline
//! made the way wgpu makes one (`createRenderPipeline`, `createComputePipeline`) is compiled on the
//! main thread of the browser's GPU process, which every tab and the browser's own window draw
//! through: while it compiles, the whole browser stands still, and a build compiles one pipeline
//! after another. One asked for with `createRenderPipelineAsync` (`createComputePipelineAsync`) is
//! compiled on that process's worker threads, several at once, and Dawn answers a later ask for an
//! identical pipeline (the same shader code, layout and states) with the one it already holds. So
//! there a build runs twice: first only to ask for each of its pipelines asynchronously (wgpu's
//! call answered with a stand-in, thrown away with that pass), then, once every one is compiled,
//! for real, each pipeline taken from Dawn's cache. Other browsers, WebGL2 and native builds run a
//! build once, as it is.
//!
//! So a pipeline the frames draw with belongs in a build (`pipelines::create_pipelines`), never
//! made on first use: the VFX's compute passes were (`Pipelines::vfx_compute` now), and the page
//! stood still for 0.36 s the first time a fight handed over a flipbook emitter and 0.8 s the
//! first time it simulated particles (RTX 3080 Laptop, Chrome). The pipelines still made outside a
//! build are made with the renderer (GPU culling, skinning, the air's tables, the water's depth,
//! the lens, mipmaps, the UI, the shadow cache) or with the first impostor baked (its atlas's
//! mipmaps: as a world's props load): on the GPU process's main thread, but not mid-fight.
//!
//! The compiles are held by one [`Ahead`] per renderer, by what each pipeline is
//! ([`PipelineKey`]), for every build on it: a pipeline asked for once is compiled once, however
//! many builds ask for it, and a build waits only for its own. So a preview's renderer, once its
//! own pipelines are asked for, asks for the world's next ([`ask_ahead`]: the essential ones
//! first, then the rest, `Renderer::prepare_world`), and they compile while the preview draws and
//! the player signs in: the world's build later finds them compiled, or compiling. Every compile
//! is timed from the ask to the answer ([`Compile`]), what the flight log's `pipelines` events
//! show.

use std::cell::Cell;

/// How often held steps look again whether they may go on (milliseconds).
#[cfg(target_arch = "wasm32")]
const HOLD_RETRY_MS: i32 = 100;

thread_local! {
    static HOLD: Cell<Option<fn() -> bool>> = const { Cell::new(None) };
}

/// Hold every step to come while `hold` answers true (asked before each step, and again every
/// little while until it answers false). Native steps never wait.
pub fn hold_while(hold: fn() -> bool) {
    HOLD.with(|h| h.set(Some(hold)));
}

pub(crate) async fn step<T>(work: impl FnOnce() -> T) -> T {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        use wasm_bindgen::prelude::*;

        #[wasm_bindgen]
        extern "C" {
            #[wasm_bindgen(js_name = setTimeout)]
            fn set_timeout(callback: &js_sys::Function, delay: i32);
        }

        // A resolved promise (or spawn_local) only queues a microtask: input and paint still
        // cannot run. A message to itself is another task, in a worker without a Window too, and
        // one a hidden page gets at once, where its timers wait a second.
        let next_task = || {
            let turn = js_sys::Promise::new(&mut |resolve, _| {
                let get = |of: &JsValue, key: &str| js_sys::Reflect::get(of, &JsValue::from_str(key)).ok();
                let channel = get(&js_sys::global(), "MessageChannel")
                    .and_then(|c| c.dyn_into::<js_sys::Function>().ok())
                    .and_then(|c| js_sys::Reflect::construct(&c, &js_sys::Array::new()).ok());
                let port = |key| channel.as_ref().and_then(|channel| get(channel, key));
                match (port("port1"), port("port2").and_then(|p| Some((get(&p, "postMessage")?, p)))) {
                    (Some(receiver), Some((post, sender))) => {
                        let _ = js_sys::Reflect::set(&receiver, &JsValue::from_str("onmessage"), &resolve);
                        let _ = post.unchecked_into::<js_sys::Function>().call1(&sender, &JsValue::NULL);
                    }
                    _ => set_timeout(&resolve, 0),
                }
            });
            wasm_bindgen_futures::JsFuture::from(turn)
        };
        let held = |delay| {
            let turn = js_sys::Promise::new(&mut |resolve, _| set_timeout(&resolve, delay));
            wasm_bindgen_futures::JsFuture::from(turn)
        };
        next_task().await.unwrap();
        while HOLD.with(Cell::get).is_some_and(|hold| hold()) {
            held(HOLD_RETRY_MS).await.unwrap();
        }
    }
    work()
}

/// `future` (a build of pipelines) run to its end now: natively its steps never wait ([`step`]
/// runs its work at once, and nothing is compiled ahead), so it ends on its first poll.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn now<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(made) => made,
        std::task::Poll::Pending => unreachable!("a native build of pipelines never waits"),
    }
}

/// One pipeline compiled ahead ([`compiled_ahead`]): what it is, when it was asked for and how
/// long the browser took to answer (ms on the page's clock, from the ask to the answer; NaN while
/// unanswered).
#[derive(Clone, Debug)]
pub struct Compile {
    /// The pipeline's label.
    pub label: String,
    /// The shader module's label, and its entry points.
    pub module: String,
    pub vertex: String,
    pub fragment: Option<String>,
    /// When it was asked for, and how long it took to compile.
    pub asked_ms: f64,
    pub ms: f64,
}

/// Run `build`, a build of pipelines, with its pipelines compiled ahead on `ahead` where that
/// keeps the browser going (the module documentation's *Compiled ahead*): `build(Some(pass))`
/// only asks for them, `build(None)` makes them, once every one asked for is compiled. With what
/// was compiled ahead for it, each timed (also a pipeline an earlier [`ask_ahead`] asked for).
/// `asked` runs once every pipeline is asked for, before they are waited for.
pub(crate) async fn compiled_ahead<T>(
    ahead: Option<&Ahead>,
    build: impl AsyncFn(Option<&Pass<'_>>) -> T,
    asked: impl FnOnce(),
) -> (T, Vec<Compile>) {
    #[cfg(target_arch = "wasm32")]
    if let Some(ahead) = ahead {
        let pass = Pass::new(ahead);
        drop(build(Some(&pass)).await);
        asked();
        pass.finish().await;
        // `ahead` holds what it compiled until the real build has taken it.
        let built = build(None).await;
        let compiles = pass.compiles();
        pass.release();
        return (built, compiles);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (ahead, asked);
    (build(None).await, Vec::new())
}

/// Ask for `build`'s pipelines to be compiled ahead on `ahead`, and wait for nothing more: a later
/// build of them ([`compiled_ahead`]) on the same `ahead` finds them compiled, or compiling.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) async fn ask_ahead<T>(ahead: &Ahead, build: impl AsyncFnOnce(Option<&Pass<'_>>) -> T) {
    #[cfg(target_arch = "wasm32")]
    drop(build(Some(&Pass::new(ahead))).await);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = build;
        match *ahead {}
    }
}

/// A [`step`] that makes one pipeline (`create`, the pipeline `key` names), in a build's pass that
/// only asks for its pipelines (`pass`) answered with a stand-in.
pub(crate) async fn pipeline_step<T>(pass: Option<&Pass<'_>>, key: &PipelineKey, create: impl FnOnce() -> T) -> T {
    match pass {
        #[cfg(target_arch = "wasm32")]
        Some(pass) => {
            let made = step(|| pass.ask(key, create)).await;
            pass.ahead.pace().await;
            made
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(pass) => match pass.never {},
        None => {
            let _ = key;
            step(create).await
        }
    }
}

use crate::pipelines::PipelineKey;

/// Natively nothing is compiled ahead.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) enum Ahead {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Pass<'a> {
    never: std::convert::Infallible,
    _ahead: std::marker::PhantomData<&'a Ahead>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Ahead {
    pub(crate) fn new(_: &wgpu::Device) -> Option<Shared> {
        None
    }
}

/// An [`Ahead`] as builds share it: on one thread in a browser, and (never made) natively.
#[cfg(target_arch = "wasm32")]
pub(crate) type Shared = std::rc::Rc<Ahead>;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Shared = std::sync::Arc<Ahead>;

#[cfg(target_arch = "wasm32")]
pub(crate) use web::{Ahead, Pass};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;

    use js_sys::{Array, Function, Object, Promise, Reflect};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    use super::{Compile, PipelineKey};

    /// The `GPUDevice` methods a pipeline is made with, each with the one that compiles it off the
    /// GPU process's main thread.
    const METHODS: [(&str, &str); 2] =
        [("createRenderPipeline", "createRenderPipelineAsync"), ("createComputePipeline", "createComputePipelineAsync")];

    /// The most compiles asked for at once: each takes a worker thread of the browser's GPU process
    /// and the shader compiler's memory while it runs. A page may ask for another number with
    /// `?compiles=N` in its address (to measure what the browser runs at once).
    const IN_FLIGHT: usize = 8;

    fn in_flight() -> usize {
        let search = Reflect::get(&js_sys::global(), &JsValue::from_str("location"))
            .and_then(|l| Reflect::get(&l, &JsValue::from_str("search")))
            .ok()
            .and_then(|s| s.as_string())
            .unwrap_or_default();
        search
            .trim_start_matches('?')
            .split('&')
            .find_map(|pair| pair.strip_prefix("compiles=").and_then(|n| n.parse().ok()))
            .unwrap_or(IN_FLIGHT)
    }

    /// The page's clock, ms.
    fn now() -> f64 {
        Reflect::get(&js_sys::global(), &JsValue::from_str("performance"))
            .ok()
            .and_then(|p| {
                let now: Function = Reflect::get(&p, &JsValue::from_str("now")).ok()?.dyn_into().ok()?;
                now.call0(&p).ok()?.as_f64()
            })
            .unwrap_or_else(js_sys::Date::now)
    }

    /// One pipeline asked for.
    struct Asked {
        /// Its fragment stage (its module's label and its entry point), if it has one.
        stage: Option<(String, String)>,
        /// Settles (never failing) once the browser answered.
        settled: Promise,
        /// Whether it was asked of the browser yet (one waits for a compile of its fragment stage
        /// already under way), and answered.
        issued: Rc<Cell<bool>>,
        done: Rc<Cell<bool>>,
        /// What it made, once made, held so Dawn keeps it for the real build to take.
        _made: Rc<RefCell<Option<JsValue>>>,
        timed: Rc<RefCell<Compile>>,
        /// What asks for it and what answers it, kept until it is answered.
        _issue: Option<Closure<dyn FnMut(JsValue) -> JsValue>>,
        _answer: Closure<dyn FnMut(JsValue)>,
    }

    /// Pipelines being compiled ahead on one device, by what they are ([`PipelineKey`]), for every
    /// build on it: one asked for twice (by [`super::ask_ahead`], then by the build that makes
    /// it) is compiled once.
    pub(crate) struct Ahead {
        device: JsValue,
        asked: RefCell<HashMap<PipelineKey, Asked>>,
        in_flight: usize,
    }

    impl Ahead {
        /// For `device` where compiling ahead pays: on WebGPU in a Chromium browser.
        pub(crate) fn new(device: &wgpu::Device) -> Option<super::Shared> {
            let device: JsValue = device.as_webgpu()?.clone().into();
            dawn().then(|| Rc::new(Ahead { device, asked: RefCell::default(), in_flight: in_flight() }))
        }

        /// Wait while more than [`IN_FLIGHT`] compiles are under way.
        pub(crate) async fn pace(&self) {
            loop {
                let compiling: Array = self
                    .asked
                    .borrow()
                    .values()
                    .filter(|a| a.issued.get() && !a.done.get())
                    .map(|a| JsValue::from(a.settled.clone()))
                    .collect();
                if compiling.length() as usize <= self.in_flight {
                    return;
                }
                let _ = JsFuture::from(Promise::race(&compiling)).await;
            }
        }

        /// Ask for the pipeline `descriptor` describes (made with `METHODS[method]`) as `key`. Dawn
        /// keeps a compiled stage for every pipeline made of the same one, but two compiles of one
        /// stage under way at once both compile it: one whose fragment stage is being compiled
        /// already is asked for once that compile is done.
        fn compile(&self, key: &PipelineKey, method: usize, descriptor: JsValue) {
            let timed = Rc::new(RefCell::new(described(&descriptor, f64::NAN)));
            let stage = {
                let timed = timed.borrow();
                timed.fragment.clone().map(|entry| (timed.module.clone(), entry))
            };
            let twin = stage.as_ref().and_then(|stage| {
                self.asked.borrow().values().find(|a| !a.done.get() && a.stage.as_ref() == Some(stage)).map(|a| a.settled.clone())
            });
            let issued: Rc<Cell<bool>> = Rc::default();
            let issue = {
                let (device, timed, issued) = (self.device.clone(), timed.clone(), issued.clone());
                move || -> Promise {
                    let compile: Function = Reflect::get(&device, &JsValue::from_str(METHODS[method].1))
                        .expect("WebGPU compiles pipelines asynchronously")
                        .unchecked_into();
                    timed.borrow_mut().asked_ms = now();
                    issued.set(true);
                    compile.call1(&device, &descriptor).expect("a compile is asked for").unchecked_into()
                }
            };
            let (promise, deferred) = match twin {
                None => (issue(), None),
                Some(twin) => {
                    let mut issue = Some(issue);
                    let deferred = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |_| {
                        issue.take().map_or(JsValue::UNDEFINED, |issue| issue().into())
                    });
                    let then: Function =
                        Reflect::get(&twin, &JsValue::from_str("then")).expect("a promise has then").unchecked_into();
                    let promise: Promise = then.call1(&twin, deferred.as_ref()).expect("a promise is chained").unchecked_into();
                    (promise, Some(deferred))
                }
            };
            let made: Rc<RefCell<Option<JsValue>>> = Rc::default();
            let done: Rc<Cell<bool>> = Rc::default();
            let answer = {
                let (made, done, timed) = (made.clone(), done.clone(), timed.clone());
                // One that fails fails again in the real build, which reports it as any error.
                Closure::new(move |pipeline: JsValue| {
                    let mut timed = timed.borrow_mut();
                    timed.ms = now() - timed.asked_ms;
                    if pipeline.is_object() {
                        *made.borrow_mut() = Some(pipeline);
                    }
                    done.set(true);
                })
            };
            let settled = promise.then2(&answer, &answer);
            self.asked.borrow_mut().insert(
                key.clone(),
                Asked { stage, settled, issued, done, _made: made, timed, _issue: deferred, _answer: answer },
            );
        }
    }

    /// One build's pass over its pipelines that only asks for them ([`super::compiled_ahead`]).
    pub(crate) struct Pass<'a> {
        pub(crate) ahead: &'a Ahead,
        /// What it asked for, or found asked for.
        keys: RefCell<Vec<PipelineKey>>,
    }

    impl<'a> Pass<'a> {
        pub(crate) fn new(ahead: &'a Ahead) -> Pass<'a> {
            Pass { ahead, keys: RefCell::default() }
        }

        /// Run `create` with the device's pipeline methods answering a stand-in, and ask for what
        /// it described (the pipeline `key`) to be compiled asynchronously, unless it was already.
        pub(crate) fn ask<T>(&self, key: &PipelineKey, create: impl FnOnce() -> T) -> T {
            let device = &self.ahead.device;
            let asked: Rc<RefCell<Vec<(usize, JsValue)>>> = Rc::default();
            let stand_ins: Vec<Closure<dyn FnMut(JsValue) -> JsValue>> = (0..METHODS.len())
                .map(|method| {
                    let asked = asked.clone();
                    Closure::new(move |descriptor: JsValue| {
                        asked.borrow_mut().push((method, descriptor));
                        JsValue::from(Object::new())
                    })
                })
                .collect();
            // Own properties of the device, over its prototype's methods, for this call only.
            for ((made_with, _), stand_in) in METHODS.iter().zip(&stand_ins) {
                Reflect::set(device, &JsValue::from_str(made_with), stand_in.as_ref())
                    .expect("a GPUDevice takes a property");
            }
            let made = create();
            for (made_with, _) in METHODS {
                Reflect::delete_property(device.unchecked_ref::<Object>(), &JsValue::from_str(made_with))
                    .expect("a GPUDevice lets go of a property");
            }
            if !self.ahead.asked.borrow().contains_key(key) {
                for (method, descriptor) in asked.take() {
                    self.ahead.compile(key, method, descriptor);
                }
            }
            self.keys.borrow_mut().push(key.clone());
            made
        }

        /// Wait for every compile this pass asked for, or found asked for.
        pub(crate) async fn finish(&self) {
            let compiling: Array = {
                let asked = self.ahead.asked.borrow();
                self.keys
                    .borrow()
                    .iter()
                    .filter_map(|key| asked.get(key))
                    .filter(|a| !a.done.get())
                    .map(|a| JsValue::from(a.settled.clone()))
                    .collect()
            };
            let _ = JsFuture::from(Promise::all(&compiling)).await;
        }

        /// Let go of what this pass's pipelines compiled into, once the real build has made them.
        pub(crate) fn release(&self) {
            let mut asked = self.ahead.asked.borrow_mut();
            for key in self.keys.borrow().iter() {
                if asked.get(key).is_some_and(|a| a.done.get()) {
                    asked.remove(key);
                }
            }
        }

        /// What this pass's pipelines took to compile.
        pub(crate) fn compiles(&self) -> Vec<Compile> {
            let asked = self.ahead.asked.borrow();
            self.keys.borrow().iter().filter_map(|key| asked.get(key)).map(|a| a.timed.borrow().clone()).collect()
        }
    }

    /// A compile of the pipeline `descriptor` describes, asked for at `asked_ms`, not answered yet.
    fn described(descriptor: &JsValue, asked_ms: f64) -> Compile {
        let get = |of: &JsValue, key: &str| Reflect::get(of, &JsValue::from_str(key)).ok().filter(|v| !v.is_undefined());
        let text = |of: &JsValue, key: &str| get(of, key).and_then(|v| v.as_string());
        let vertex = get(descriptor, "vertex").or_else(|| get(descriptor, "compute"));
        let fragment = get(descriptor, "fragment");
        Compile {
            label: text(descriptor, "label").unwrap_or_default(),
            module: vertex.as_ref().and_then(|v| get(v, "module")).and_then(|m| text(&m, "label")).unwrap_or_default(),
            vertex: vertex.as_ref().and_then(|v| text(v, "entryPoint")).unwrap_or_default(),
            fragment: fragment.as_ref().and_then(|f| text(f, "entryPoint")),
            asked_ms,
            ms: f64::NAN,
        }
    }

    /// Whether the browser is a Chromium one (its WebGPU is Dawn): the only one that names a
    /// "Chromium" brand (`navigator.userAgentData`, which only Chromium browsers have).
    fn dawn() -> bool {
        let get = |of: &JsValue, key: &str| Reflect::get(of, &JsValue::from_str(key)).ok().filter(|v| !v.is_undefined());
        get(&js_sys::global(), "navigator")
            .and_then(|navigator| get(&navigator, "userAgentData"))
            .and_then(|data| get(&data, "brands"))
            .and_then(|brands| brands.dyn_into::<js_sys::Array>().ok())
            .is_some_and(|brands| {
                brands.iter().any(|brand| get(&brand, "brand").and_then(|b| b.as_string()).as_deref() == Some("Chromium"))
            })
    }
}
