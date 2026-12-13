//! Pictures of the last moments: what the page's canvas showed, as the player's GPU drew it, a
//! few times a second, kept in a short ring and sent with the flight log ([`send`]: a mark, or an
//! anomaly) to the server, which keeps them beside it
//! (`<recording>/shots/<account>-<ms>/`). For a picture gone wrong that a replay, drawn by another
//! driver, would not show; where the server records the screen too (`--record-screen`), that
//! recording shows more (the page's panels, the browser), for longer.
//!
//! Taking one is the renderer's (`integra_render::Renderer::snap`, asked when [`take`] says one is
//! due, and handed back as a [`Picture`]): the next frame drawn copies
//! evenly spaced rows of its finished picture on the GPU, read back a few frames later without
//! waiting, and keeps every so many pixels of each. The picture's pixels are moved to a worker of
//! their own ([`ENCODER`], made once), which encodes each as JPEG on a canvas in memory (no GPU) and
//! keeps the newest; sending is one message to it, and it posts them. So nothing of a picture
//! waits for the GPU or weighs on the page's thread beyond copying a small picture's pixels four
//! times a second. (Pictures were the canvas's bitmaps, encoded when sent: each encode read its
//! picture back from the GPU there and then, a frame's worth or more each, on the page's thread
//! or, in a worker, in the browser's GPU process that draws the page too; the 32 sent after an
//! anomaly froze the game for over half a second either way.) Pictures are taken only while the
//! flight recorder records. A headless client takes none: its pictures are the replay's own.

/// How often a picture is taken (ms of the page's clock).
pub const EVERY_MS: f64 = 250.0;
/// How wide a picture is (pixels; the height keeps the canvas's shape).
pub const WIDTH: u32 = 640;
/// How many are kept: the newest, the moments before a flight log is sent.
pub const KEPT: usize = 32;
/// JPEG quality of a picture sent (0..1).
#[cfg(target_arch = "wasm32")]
const QUALITY: f64 = 0.75;

/// A picture the renderer took, as it came back: what it was asked for with (the frame's number,
/// [`take`]), its size and its pixels (RGBA, row by row).
pub struct Picture<'a> {
    pub tag: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
}

/// The worker that keeps the pictures (made a blob by the page, once). It is handed
/// `{ shot: { frame, t_ms, width, height, pixels, quality, kept } }`, a picture's RGBA pixels moved
/// over, which it encodes as JPEG on a canvas in memory (`willReadFrequently`: drawn and read by
/// the CPU, never the GPU) and keeps, the newest `kept`; and `{ send: { url, token } }`, on which
/// it posts what it keeps (then lets go of it: the ring starts again) as the account `token`
/// signs in, each one a JSON line (`frame`, `t_ms`: the page's clock, `bytes`) followed by that many
/// bytes of JPEG, and answers `{ status, answer }` (or `{ error }`). Messages are handled in turn.
#[cfg(target_arch = "wasm32")]
const ENCODER: &str = r#"
let kept = [];
let turn = Promise.resolve();
self.onmessage = ({ data }) => {
  turn = turn
    .then(() => (data.send ? send(data.send) : keep(data.shot)))
    .catch((error) => self.postMessage({ error: String(error) }));
};
async function keep({ frame, t_ms, width, height, pixels, quality, kept: most }) {
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext('2d', { willReadFrequently: true });
  context.putImageData(new ImageData(new Uint8ClampedArray(pixels), width, height), 0, 0);
  const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality });
  kept.push({ frame, t_ms, jpeg: new Uint8Array(await blob.arrayBuffer()) });
  while (kept.length > most) kept.shift();
}
async function send({ url, token }) {
  const shots = kept;
  kept = [];
  if (shots.length === 0) return;
  const text = new TextEncoder();
  const parts = [];
  for (const { frame, t_ms, jpeg } of shots) {
    parts.push(text.encode(JSON.stringify({ frame, t_ms, bytes: jpeg.length }) + '\n'), jpeg);
  }
  const response = await fetch(url, {
    method: 'POST',
    body: new Blob(parts),
    headers: { authorization: 'Bearer ' + token, 'content-type': 'application/octet-stream' },
  });
  self.postMessage({ status: response.status, answer: await response.text() });
}
"#;

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    use super::{ENCODER, EVERY_MS, KEPT, Picture, QUALITY, WIDTH};

    /// Pictures asked for and not yet back: their frame (the renderer's tag) and the page's clock.
    const ASKED: usize = 8;

    thread_local! {
        /// The worker ([`ENCODER`]): `None` until the first picture, `Some(None)` if it cannot be made.
        static WORKER: RefCell<Option<Option<web_sys::Worker>>> = const { RefCell::new(None) };
        static LAST_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
        static ASKING: RefCell<VecDeque<(u64, f64)>> = const { RefCell::new(VecDeque::new()) };
    }

    /// Hand the pictures that came back (`came`) to the worker, and say how wide this frame's
    /// picture is to be (this is frame `frame` at the page's `now_ms`) if one is due: the caller
    /// asks its renderer for it, tagged with `frame`.
    pub fn take<'a>(came: impl IntoIterator<Item = Picture<'a>>, frame: u64, now_ms: f64) -> Option<u32> {
        let worker = worker()?;
        for snap in came {
            let Some(t_ms) = ASKING.with(|asking| {
                let mut asking = asking.borrow_mut();
                let at = asking.iter().position(|&(f, _)| f == snap.tag)?;
                asking.remove(at).map(|(_, t)| t)
            }) else {
                continue;
            };
            if let Err(why) = keep(&worker, &snap, t_ms) {
                crate::platform::warn(&format!("integra: a picture cannot be kept: {why}"));
            }
        }
        if now_ms - LAST_MS.get() < EVERY_MS {
            return None;
        }
        LAST_MS.set(now_ms);
        ASKING.with(|asking| {
            let mut asking = asking.borrow_mut();
            asking.push_back((frame, now_ms));
            while asking.len() > ASKED {
                asking.pop_front();
            }
        });
        Some(WIDTH)
    }

    /// Have the worker post the pictures it keeps to the server as the signed-in account
    /// (`token`), `why` they go (`POST /api/shots`).
    pub fn send(token: String, why: &str) {
        let Some(worker) = WORKER.with(|w| w.borrow().clone().flatten()) else { return };
        let Some(origin) = web_sys::window().and_then(|w| w.location().origin().ok()) else { return };
        let send = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&send, &"url".into(), &format!("{origin}/api/shots?why={why}").into());
        let _ = js_sys::Reflect::set(&send, &"token".into(), &token.into());
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &"send".into(), &send);
        if let Err(why) = worker.post_message(&message) {
            crate::platform::warn(&format!("integra: pictures not sent: {why:?}"));
        }
    }

    /// `snap`'s pixels, moved to `worker` to be encoded and kept.
    fn keep(worker: &web_sys::Worker, snap: &Picture<'_>, t_ms: f64) -> Result<(), String> {
        let pixels = js_sys::Uint8Array::from(snap.rgba).buffer();
        let shot = js_sys::Object::new();
        let set = |key: &str, value: wasm_bindgen::JsValue| {
            js_sys::Reflect::set(&shot, &key.into(), &value).map(|_| ()).map_err(|e| format!("{e:?}"))
        };
        set("frame", (snap.tag as f64).into())?;
        set("t_ms", t_ms.into())?;
        set("width", snap.width.into())?;
        set("height", snap.height.into())?;
        set("pixels", pixels.clone().into())?;
        set("quality", QUALITY.into())?;
        set("kept", (KEPT as u32).into())?;
        let message = js_sys::Object::new();
        js_sys::Reflect::set(&message, &"shot".into(), &shot).map_err(|e| format!("{e:?}"))?;
        worker.post_message_with_transfer(&message, &js_sys::Array::of1(&pixels)).map_err(|e| format!("{e:?}"))
    }

    /// The worker, made on first use; none if the page cannot make one (said once).
    fn worker() -> Option<web_sys::Worker> {
        WORKER.with(|w| {
            let mut w = w.borrow_mut();
            if w.is_none() {
                let made = make();
                if let Err(why) = &made {
                    crate::platform::warn(&format!("integra: no pictures: {why}"));
                }
                *w = Some(made.ok());
            }
            w.clone().flatten()
        })
    }

    fn make() -> Result<web_sys::Worker, String> {
        let parts = js_sys::Array::of1(&ENCODER.into());
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("text/javascript");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).map_err(|e| format!("{e:?}"))?;
        // The blob's address is kept for the page's life: the worker may load it after this.
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|e| format!("{e:?}"))?;
        let worker = web_sys::Worker::new(&url).map_err(|e| format!("{e:?}"))?;
        let answered = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|event: web_sys::MessageEvent| {
            let data = event.data();
            let get = |key: &str| js_sys::Reflect::get(&data, &key.into()).ok().filter(|v| !v.is_undefined());
            match (get("status").and_then(|s| s.as_f64()), get("answer").and_then(|a| a.as_string()), get("error")) {
                (Some(200.0), Some(answer), _) => {
                    crate::platform::info(&format!("integra: pictures sent: {answer}"))
                }
                (Some(status), answer, _) => crate::platform::warn(&format!(
                    "integra: pictures not sent ({status}): {}",
                    answer.unwrap_or_default()
                )),
                (_, _, Some(error)) => {
                    crate::platform::warn(&format!("integra: pictures: {}", error.as_string().unwrap_or_default()))
                }
                _ => {}
            }
        });
        worker.set_onmessage(Some(answered.as_ref().unchecked_ref()));
        // Answered for the page's life.
        answered.forget();
        Ok(worker)
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::Picture;

    /// A headless client takes no pictures: a replay draws its own.
    pub fn take<'a>(_came: impl IntoIterator<Item = Picture<'a>>, _frame: u64, _now_ms: f64) -> Option<u32> {
        None
    }

    pub fn send(_token: String, _why: &str) {}
}

pub use imp::{send, take};
