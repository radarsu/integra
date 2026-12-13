//! The page's frame loop (browser only): what runs a client's frames ([`Host`]).
//!
//! A client draws on every animation frame the browser gives it, its canvas's drawing buffer kept
//! at the canvas's displayed size in physical pixels (CSS size × `devicePixelRatio`,
//! [`physical_size`]): when that changes the buffer follows and the client is told
//! ([`Frames::resized`]) before the frame. A hidden page gets no animation frames and has its
//! timers held to one a second, so what a client loads behind its veil, or ahead on a form, would
//! wait for the player to come back; a worker's timer is not held back, so while the page is
//! hidden and the client is still making something ready ([`Frames::busy`]) each beat of a worker
//! of the engine's own (a blob, `BEAT`) runs a frame instead. Once the client stops for good
//! ([`Frames::stopped`]: a WebAssembly trap leaves its borrows unwound) no frame of it runs again.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use web_sys::{HtmlCanvasElement, Window};

/// The worker that beats for a hidden page: a message every 33 ms.
const BEAT: &str = "setInterval(() => postMessage(0), 33);";

/// A client whose frames a page runs ([`Host`]).
pub trait Frames {
    /// A frame, at `now_ms` on the page's clock (an animation frame's timestamp, or the page's
    /// clock on a hidden page's beat).
    fn frame(&mut self, now_ms: f64);
    /// The canvas's drawing buffer is now `width` × `height` physical pixels.
    fn resized(&mut self, width: u32, height: u32);
    /// Whether the client is still making something ready: a hidden page runs its frames then.
    fn busy(&self) -> bool {
        false
    }
    /// Whether the client stopped for good: none of its frames runs again.
    fn stopped(&self) -> bool {
        false
    }
}

/// What runs a client's frames on a page, for the page's life (see the [module docs](self)).
pub struct Host;

impl Host {
    /// Run `client`'s frames on `canvas` in `window` from the next animation frame on. The loop
    /// and the hidden page's beat live as long as the page.
    pub fn start<F: Frames + 'static>(window: &Window, canvas: HtmlCanvasElement, client: F) {
        type FrameCallback = Closure<dyn FnMut(f64)>;
        let client = Rc::new(RefCell::new(client));
        let frame_window = window.clone();
        let frame_client = client.clone();
        let frame: Rc<dyn Fn(f64)> = Rc::new(move |now_ms: f64| {
            if frame_client.borrow().stopped() {
                return;
            }
            let size = physical_size(&frame_window, &canvas);
            if size != (canvas.width(), canvas.height()) {
                canvas.set_width(size.0);
                canvas.set_height(size.1);
                frame_client.borrow_mut().resized(size.0, size.1);
            }
            frame_client.borrow_mut().frame(now_ms);
        });
        let callback: Rc<RefCell<Option<FrameCallback>>> = Rc::new(RefCell::new(None));
        let reschedule = callback.clone();
        let animated = frame.clone();
        let animation_window = window.clone();
        let animated_client = client.clone();
        *callback.borrow_mut() = Some(Closure::new(move |now_ms: f64| {
            animated(now_ms);
            if animated_client.borrow().stopped() {
                return;
            }
            if let Some(next) = reschedule.borrow().as_ref() {
                let _ = animation_window.request_animation_frame(next.as_ref().unchecked_ref());
            }
        }));
        hidden_beat(window, client, frame);
        if let Some(first) = callback.borrow().as_ref() {
            let _ = window.request_animation_frame(first.as_ref().unchecked_ref());
        }
    }
}

/// Frames for a hidden page whose client is still making something ready, on a worker's beat
/// (see the [module docs](self)). The worker beats as long as the page lives.
fn hidden_beat<F: Frames + 'static>(window: &Window, client: Rc<RefCell<F>>, frame: Rc<dyn Fn(f64)>) {
    let Some(url) = crate::urls::object_url("integra/beat.js", "text/javascript", || Some(BEAT)) else { return };
    let Ok(worker) = web_sys::Worker::new(&url) else { return };
    let document = window.document();
    let performance = window.performance();
    let on_beat = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |_: web_sys::MessageEvent| {
        let hidden = document.as_ref().is_some_and(web_sys::Document::hidden);
        let busy = || {
            let client = client.borrow();
            !client.stopped() && client.busy()
        };
        if hidden && busy() {
            frame(performance.as_ref().map_or(0.0, web_sys::Performance::now));
        }
    });
    worker.set_onmessage(Some(on_beat.as_ref().unchecked_ref()));
    on_beat.forget();
    std::mem::forget(worker);
}

/// `canvas`'s displayed size in physical pixels (CSS size × `devicePixelRatio`), at least one.
pub fn physical_size(window: &Window, canvas: &HtmlCanvasElement) -> (u32, u32) {
    let ratio = window.device_pixel_ratio();
    let scale = |css: i32| ((css.max(1) as f64) * ratio).round() as u32;
    (scale(canvas.client_width()), scale(canvas.client_height()))
}
