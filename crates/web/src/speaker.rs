//! Where a game's sound comes out, in a browser: an `AudioContext` with one `AudioWorkletNode`
//! running `integra_audio`'s mixer (`speaker.js`, `integra_audio::worklet`) on the browser's audio
//! thread. Samples and each frame's commands are posted to it, moved rather than copied.
//!
//! A page may not make sound until the player has done something on it (a click, a key), so
//! the context and worklet are opened by the first press, then resumed by every press after
//! until it runs. A hidden tab is suspended too (its frames stop: nothing would steer the sound)
//! and resumed when it is shown again. Until the context runs, [`Speaker::running`] says so,
//! and the game starts no one-shots that would all play at once later.
//!
//! The worklet's script is the engine's (`speaker.js`, made a blob by the page, as the pool's
//! workers are: no file of the game's). The mixer's module (its URL in `<html data-audio-wasm>`,
//! set by the page's script) is fetched and posted to the node once it exists, compiled
//! asynchronously before it reaches the audio thread; whatever is posted before that waits, in
//! order. If anything fails (no Web Audio, an old browser) the game runs silent and the console
//! says why ([`Speaker::failed`]).

use std::cell::RefCell;
use std::rc::Rc;

use integra_audio::Pcm;
use integra_audio::mixer::MixStats;
use js_sys::{Array, Float32Array, Object, Reflect, Uint32Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{AudioContext, AudioContextOptions, AudioContextState, AudioWorkletNode, AudioWorkletNodeOptions};

use crate::platform;

/// The worklet's script (`registerProcessor('integra-mixer', …)`), made a blob by the page.
const SCRIPT: &str = include_str!("speaker.js");

/// The rate made sounds are made at when there is no context to ask.
const FALLBACK_RATE: f32 = 48_000.0;

struct Inner {
    context: Option<AudioContext>,
    node: Option<AudioWorkletNode>,
    /// Messages (and what they move) waiting for the node.
    waiting: Vec<(JsValue, Array)>,
    ready: bool,
    stats: Option<MixStats>,
    failed: Option<String>,
    /// The player turned the master volume all the way down: the context is suspended (the
    /// audio thread renders nothing) until it comes up again.
    muted: bool,
}

/// The page's speakers: the mixer on the audio thread, once a press has opened it.
pub struct Speaker {
    inner: Rc<RefCell<Inner>>,
}

impl Speaker {
    /// The speakers, opened by the page's first press from now on (none while not `enabled`: the
    /// game runs silent).
    pub fn open(enabled: bool) -> Speaker {
        let inner = Rc::new(RefCell::new(Inner {
            context: None,
            node: None,
            waiting: Vec::new(),
            ready: false,
            stats: None,
            failed: None,
            muted: false,
        }));
        if enabled {
            resume_on_presses(&inner);
            follow_visibility(&inner);
        }
        Speaker { inner }
    }

    /// The rate the speakers play at: what sounds are made at.
    pub fn rate(&self) -> f32 {
        FALLBACK_RATE
    }

    /// Whether sound comes out now (the player has pressed something, the tab is shown, the
    /// mixer runs).
    pub fn running(&self) -> bool {
        let inner = self.inner.borrow();
        inner.ready && inner.context.as_ref().is_some_and(|c| c.state() == AudioContextState::Running)
    }

    /// Whether it gave up (and why): the game is silent.
    pub fn failed(&self) -> Option<String> {
        self.inner.borrow().failed.clone()
    }

    /// Give the mixer sample `id`.
    pub fn load(&mut self, id: u32, pcm: Pcm) {
        let data = Float32Array::from(pcm.data.as_slice());
        let message = object(&[
            ("sample", id.into()),
            ("channels", (pcm.channels as u32).into()),
            ("rate", pcm.rate.into()),
            ("data", data.clone().into()),
        ]);
        post(&self.inner, message, Array::of1(&data.buffer()));
    }

    /// Give the mixer a frame's commands.
    pub fn send(&mut self, words: &[u32]) {
        if words.is_empty() || self.inner.borrow().failed.is_some() {
            return;
        }
        let words = Uint32Array::from(words);
        post(&self.inner, object(&[("commands", words.clone().into())]), Array::of1(&words.buffer()));
    }

    /// What the mixer said it was doing, about twice a second.
    pub fn stats(&self) -> Option<MixStats> {
        self.inner.borrow().stats
    }

    /// Suspend the context while `muted` (the master volume at 0: nothing would be heard), and
    /// resume it once it is not, if a press ever started it and the tab is shown.
    pub fn set_muted(&mut self, muted: bool) {
        let mut inner = self.inner.borrow_mut();
        inner.muted = muted;
        let hidden = web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden());
        if let Some(context) = inner.context.as_ref() {
            if muted {
                let _ = context.suspend();
            } else if inner.ready && !hidden {
                let _ = context.resume();
            }
        }
    }

    /// Nothing to keep of the page's clock: the audio thread plays on its own.
    pub fn clock(&mut self, _now_ms: f64) {}

    /// Nothing to do each frame: the audio thread renders by itself.
    pub fn frame(&mut self) {}
}

async fn start(inner: &Rc<RefCell<Inner>>, context: &AudioContext) -> Result<(), String> {
    let root: Option<web_sys::HtmlElement> =
        web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()).and_then(|e| e.dyn_into().ok());
    let wasm = root
        .as_ref()
        .and_then(|r| r.dataset().get("audioWasm"))
        .ok_or("the page names no mixer module (data-audio-wasm)")?;
    let worklet = crate::urls::object_url("integra/speaker.js", "text/javascript", || Some(SCRIPT))
        .ok_or("the worklet's script has no address")?;
    let added = context.audio_worklet().and_then(|w| w.add_module(&worklet)).map_err(|e| describe(&e))?;
    wasm_bindgen_futures::JsFuture::from(added).await.map_err(|e| format!("{worklet}: {}", describe(&e)))?;
    let options = AudioWorkletNodeOptions::new();
    options.set_number_of_inputs(0);
    options.set_number_of_outputs(1);
    options.set_output_channel_count(&Array::of1(&2.into()));
    let node = AudioWorkletNode::new_with_options(context, "integra-mixer", &options).map_err(|e| describe(&e))?;
    node.connect_with_audio_node(&context.destination()).map_err(|e| describe(&e))?;
    let listening = Rc::downgrade(inner);
    let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
        if let Some(inner) = listening.upgrade() {
            fail(&inner, "the audio processor failed");
        }
    });
    node.set_onprocessorerror(Some(on_error.as_ref().unchecked_ref()));
    on_error.forget();
    let port = node.port().map_err(|e| describe(&e))?;
    let listening = Rc::downgrade(inner);
    let on_message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
        let Some(inner) = listening.upgrade() else { return };
        let data = event.data();
        let field = |key: &str| Reflect::get(&data, &key.into()).ok().filter(|v| !v.is_undefined());
        if field("ready").is_some() {
            inner.borrow_mut().ready = true;
            platform::info("integra: sound is on (the mixer runs on the audio thread)");
        } else if let Some(error) = field("error") {
            fail(&inner, &format!("the mixer stopped: {}", error.as_string().unwrap_or_default()));
        } else if let Some(stats) = field("stats") {
            let s: Vec<f32> = Array::from(&stats).iter().filter_map(|v| v.as_f64()).map(|v| v as f32).collect();
            if let [voices, peak, limited] = s[..] {
                inner.borrow_mut().stats = Some(MixStats { voices: voices as u32, peak, limited });
            }
        }
    });
    port.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();

    // The mixer first, then everything that waited, in order.
    let window = web_sys::window().ok_or("no window")?;
    let response =
        wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(&wasm)).await.map_err(|e| describe(&e))?;
    let response: web_sys::Response = response.dyn_into().map_err(|_| "not a response")?;
    if !response.ok() {
        return Err(format!("{wasm}: HTTP {}", response.status()));
    }
    let bytes = wasm_bindgen_futures::JsFuture::from(response.array_buffer().map_err(|e| describe(&e))?)
        .await
        .map_err(|e| describe(&e))?;
    let module =
        wasm_bindgen_futures::JsFuture::from(js_sys::WebAssembly::compile(&bytes)).await.map_err(|e| describe(&e))?;
    port.post_message(&object(&[("module", module)])).map_err(|e| describe(&e))?;
    let waiting = std::mem::take(&mut inner.borrow_mut().waiting);
    for (message, moved) in waiting {
        port.post_message_with_transferable(&message, &moved).map_err(|e| describe(&e))?;
    }
    inner.borrow_mut().node = Some(node);
    Ok(())
}

fn post(inner: &Rc<RefCell<Inner>>, message: JsValue, moved: Array) {
    let mut inner = inner.borrow_mut();
    if inner.failed.is_some() {
        return;
    }
    match inner.node.as_ref().and_then(|n| n.port().ok()) {
        Some(port) => {
            if let Err(error) = port.post_message_with_transferable(&message, &moved) {
                platform::warn(&format!("integra: sound: {}", describe(&error)));
            }
        }
        None => inner.waiting.push((message, moved)),
    }
}

fn fail(inner: &Rc<RefCell<Inner>>, why: &str) {
    let mut inner = inner.borrow_mut();
    if inner.failed.is_none() {
        platform::warn(&format!("integra: no sound: {why}"));
        inner.failed = Some(why.to_owned());
        inner.waiting.clear();
        inner.ready = false;
    }
}

/// Resume the context on any press until it runs (a page may make sound only after one).
fn resume_on_presses(inner: &Rc<RefCell<Inner>>) {
    let Some(window) = web_sys::window() else { return };
    let weak = Rc::downgrade(inner);
    let on_press = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        let Some(inner) = weak.upgrade() else { return };
        let hidden = web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden());
        if hidden || inner.borrow().failed.is_some() || inner.borrow().muted {
            return;
        }
        if inner.borrow().context.is_none() {
            let options = AudioContextOptions::new();
            options.set_latency_hint(&"interactive".into());
            // Samples can be prepared before the first press; request that same rate.
            options.set_sample_rate(FALLBACK_RATE);
            let context = match AudioContext::new_with_context_options(&options) {
                Ok(context) => context,
                Err(error) => {
                    fail(&inner, &format!("no Web Audio: {}", describe(&error)));
                    return;
                }
            };
            inner.borrow_mut().context = Some(context.clone());
            let starting = inner.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = start(&starting, &context).await {
                    fail(&starting, &error);
                }
            });
        }
        if let Some(context) = inner.borrow().context.as_ref()
            && context.state() != AudioContextState::Running
            && !hidden
        {
            let _ = context.resume();
        }
    });
    for kind in ["pointerdown", "keydown", "touchend"] {
        let _ = window.add_event_listener_with_callback(kind, on_press.as_ref().unchecked_ref());
    }
    on_press.forget();
}

/// Suspend while the tab is hidden, resume when it is shown (if a press ever started it).
fn follow_visibility(inner: &Rc<RefCell<Inner>>) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    let weak = Rc::downgrade(inner);
    let on_change = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        let Some(inner) = weak.upgrade() else { return };
        let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
        if let Some(context) = inner.borrow().context.as_ref() {
            if document.hidden() {
                let _ = context.suspend();
            } else if inner.borrow().ready && !inner.borrow().muted {
                let _ = context.resume();
            }
        }
    });
    let _ = document.add_event_listener_with_callback("visibilitychange", on_change.as_ref().unchecked_ref());
    on_change.forget();
}

fn object(fields: &[(&str, JsValue)]) -> JsValue {
    let object = Object::new();
    for (key, value) in fields {
        let _ = Reflect::set(&object, &(*key).into(), value);
    }
    object.into()
}

fn describe(error: &JsValue) -> String {
    error
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| error.as_string())
        .unwrap_or_else(|| format!("{error:?}"))
}
