//! What the client says of how it is played, to the page's analytics (a script of the page's own,
//! loaded before the client: `window.integraAnalytics.track(kind, props)`), which keeps it and
//! sends it to the server in batches, never waited on. An event is a `kind` and its `props`, as
//! the game's analytics catalogue names them, among them play's pace each minute ([`Minute`],
//! `perf`); how the server takes them is `docs/architecture/analytics.md`, *Browser events*.
//!
//! It never holds the client up nor stops it: a page (or a worker) without the script, a script
//! that throws, a value that will not convert, are all the same nothing. Headless there is no page
//! to tell, and it does nothing at all.

/// Say `kind` happened, with `props` (a JSON object), to the page's analytics, if it has any.
#[cfg(target_arch = "wasm32")]
pub fn track(kind: &str, props: serde_json::Value) {
    use wasm_bindgen::{JsCast, JsValue};
    let Ok(analytics) = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("integraAnalytics")) else {
        return;
    };
    if !analytics.is_object() {
        return;
    }
    let Ok(track) = js_sys::Reflect::get(&analytics, &JsValue::from_str("track")) else { return };
    let Some(track) = track.dyn_ref::<js_sys::Function>() else { return };
    // A throw comes back as an error (wasm-bindgen catches it), never as a panic.
    let _ = track.call2(&analytics, &JsValue::from_str(kind), &to_js(&props));
}

/// Headless: no page, nobody to tell.
#[cfg(not(target_arch = "wasm32"))]
pub fn track(_kind: &str, _props: serde_json::Value) {}

/// `value` as the page's own (an object, an array, a number…), built in place: no text between.
#[cfg(target_arch = "wasm32")]
fn to_js(value: &serde_json::Value) -> wasm_bindgen::JsValue {
    use serde_json::Value;
    use wasm_bindgen::JsValue;
    match value {
        Value::Null => JsValue::NULL,
        Value::Bool(b) => JsValue::from_bool(*b),
        Value::Number(n) => n.as_f64().map_or(JsValue::NULL, JsValue::from_f64),
        Value::String(s) => JsValue::from_str(s),
        Value::Array(items) => items.iter().map(to_js).collect::<js_sys::Array>().into(),
        Value::Object(fields) => {
            let object = js_sys::Object::new();
            for (key, field) in fields {
                let _ = js_sys::Reflect::set(&object, &JsValue::from_str(key), &to_js(field));
            }
            object.into()
        }
    }
}

/// How long play gathers its pace before saying it ([`Minute`], `perf`), ms.
pub const PERF_MS: f64 = 60_000.0;
/// A wait between two frames this long is no frame of play (the tab was hidden, the page asleep):
/// the minute starts over after it.
pub const PAUSE_MS: f64 = 5_000.0;
/// The most windows of pace (`flight::pace::FramePace`'s, half a second each) one minute gathers.
const WINDOWS: usize = 128;

/// A minute of play's pace, said once it is whole (`perf`, [`Minute::frame`]): the frame rate of
/// each window of pace in it (the middle and the low tenth), the longest wait between two frames,
/// what a frame cost the page's thread and the GPU on average, the link's round trip and the
/// player's corrections within it. None begun while there is no play.
pub struct Minute {
    start_ms: Option<f64>,
    fps: [f32; WINDOWS],
    windows: usize,
    worst_ms: f64,
    cpu_ms: f64,
    cpu_windows: u32,
    gpu_ms: f64,
    gpu_windows: u32,
    corrections: u32,
}

impl Default for Minute {
    fn default() -> Minute {
        Minute {
            start_ms: None,
            fps: [0.0; WINDOWS],
            windows: 0,
            worst_ms: 0.0,
            cpu_ms: 0.0,
            cpu_windows: 0,
            gpu_ms: 0.0,
            gpu_windows: 0,
            corrections: 0,
        }
    }
}

impl Minute {
    /// A frame shown at `now_ms`, `gap_ms` after the one before, `playing` or not (behind a veil,
    /// in no world), with the pace after it (`pace`: the window of it that closed with this frame,
    /// if one did, `FramePace::closed`) and the player's corrections so far: gathered into the
    /// minute, and once the minute is whole what it says (`perf`'s props, the link's round trip
    /// `rtt_ms` beside them), the next begun. Out of play, or after a pause, it starts over.
    pub fn frame(
        &mut self,
        now_ms: f64,
        gap_ms: f64,
        playing: bool,
        pace: &crate::flight::pace::FramePace,
        corrections: u32,
        rtt_ms: impl FnOnce() -> Option<f64>,
    ) -> Option<serde_json::Value> {
        if !playing || gap_ms > PAUSE_MS {
            self.start_ms = None;
            return None;
        }
        let Some(start_ms) = self.start_ms else {
            self.begin(now_ms, corrections);
            return None;
        };
        self.worst_ms = self.worst_ms.max(gap_ms);
        // Only windows wholly within the minute: one begun before a pause counts the pause.
        if pace.closed().is_some_and(|began| began >= start_ms) && self.windows < WINDOWS {
            self.fps[self.windows] = pace.fps;
            self.windows += 1;
            if let Some(cpu) = pace.cpu {
                self.cpu_ms += cpu;
                self.cpu_windows += 1;
            }
            if let Some(gpu) = pace.gpu {
                self.gpu_ms += gpu;
                self.gpu_windows += 1;
            }
        }
        if now_ms - start_ms < PERF_MS {
            return None;
        }
        let said = self.said(corrections, rtt_ms());
        self.begin(now_ms, corrections);
        Some(said)
    }

    fn begin(&mut self, now_ms: f64, corrections: u32) {
        *self = Minute { start_ms: Some(now_ms), corrections, ..Minute::default() };
    }

    /// What it says (`perf`), the link's round trip `rtt_ms` and the corrections now beside it.
    fn said(&self, corrections: u32, rtt_ms: Option<f64>) -> serde_json::Value {
        let round = |ms: f64| (ms * 10.0).round() / 10.0;
        let mut fps = self.fps;
        let fps = &mut fps[..self.windows];
        fps.sort_by(f32::total_cmp);
        let at = |share: usize| fps.get(fps.len() * share / 100).map(|&f| round(f64::from(f)));
        serde_json::json!({
            "fps_p50": at(50),
            "fps_p10": at(10),
            "worst_ms": round(self.worst_ms),
            "cpu_ms": (self.cpu_windows > 0).then(|| round(self.cpu_ms / f64::from(self.cpu_windows))),
            "gpu_ms": (self.gpu_windows > 0).then(|| round(self.gpu_ms / f64::from(self.gpu_windows))),
            "rtt_ms": rtt_ms.map(round),
            "corrections": corrections.saturating_sub(self.corrections),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_says_its_frame_rates_low_and_middle_and_the_corrections_within_it() {
        let mut minute = Minute::default();
        minute.begin(0.0, 3);
        for fps in 1..=100 {
            minute.fps[minute.windows] = fps as f32;
            minute.windows += 1;
        }
        let said = minute.said(5, None);
        assert_eq!((said["fps_p50"].as_f64(), said["fps_p10"].as_f64()), (Some(51.0), Some(11.0)));
        assert_eq!(said["corrections"], 2);
        assert!(said["gpu_ms"].is_null() && said["rtt_ms"].is_null());
        assert!(Minute::default().said(0, None)["fps_p50"].is_null());
    }

    #[test]
    fn a_minute_of_play_is_said_once_whole_and_a_pause_starts_it_over() {
        let mut pace = crate::flight::pace::FramePace::default();
        let mut minute = Minute::default();
        let mut frame = |now: f64, gap: f64| {
            pace.tick(now, gap, None, None, None);
            minute.frame(now, gap, true, &pace, 0, || Some(40.0))
        };
        // Two frames a second: each half-second window of pace closes with a frame.
        let mut said: Vec<serde_json::Value> = (0..60).flat_map(|i| frame(f64::from(i) * 500.0, 500.0)).collect();
        // The tab hidden for 6.5 s: the minute starts over at the frame after.
        said.extend(frame(36_000.0, 6_500.0));
        said.extend((0..120).flat_map(|i| frame(36_500.0 + f64::from(i) * 500.0, 500.0)));
        assert!(said.is_empty(), "the pause started it over at 36.5 s");
        said.extend(frame(96_500.0, 500.0));
        assert_eq!(said.len(), 1);
        assert_eq!((said[0]["fps_p50"].as_f64(), said[0]["rtt_ms"].as_f64()), (Some(2.0), Some(40.0)));
    }
}
