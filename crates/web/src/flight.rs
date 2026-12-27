//! The flight log: what this client saw and did, frame by frame.
//!
//! The server records the world (every input, every state hash), which replays bit for bit, but
//! it cannot know what a player's screen showed: where the prediction put them, where the
//! timeline drew everyone else, when a state arrived late, a correction snapped them back, the
//! link stalled or the GPU refused a pipeline. A player's "my character was randomly teleported"
//! lives here, on the client. So every frame the client writes a line ([`frame`]): what it holds
//! is the client's to say (the ticks predicted and confirmed, the link, the command sent, what
//! was predicted, confirmed and drawn, the camera, how long the frame's parts took), with what
//! happened during the frame ([`event`]: states arriving, corrections and what caused them,
//! on-screen jumps, sign-in and travel, errors, console warnings).
//!
//! The log is JSONL: a header line (`"flight": 1`, then what the client [`describe`]s: the game,
//! its schema, the tick rate, who played where, the page's journal), then one object per frame
//! with at least `frame` and `t_ms`, and its `events`. In a browser the last [`BROWSER_FRAMES`]
//! frames are kept, for the client to send when a moment is worth looking at ([`dump`],
//! `platform::send_flight`: `POST /api/flight`, which the server keeps next to the session's
//! recording, `flights/`) and for the page to take ([`dump`], [`since`]). A headless client writes
//! every frame to a file as it goes (`stream`). `integra trace` reads either, as it reads
//! recordings. What the client was given, rather than what it saw, is the journal's
//! ([`journal`](crate::journal)).
//!
//! **When it records.** A headless client always does. In a browser it is opt-in: off for
//! players by default ([`set_recording`], the player's choice), on wherever the page needs it
//! ([`require`]: it keeps its journal, which a replay compares itself against, or its address
//! asks for it). While it is off no frame is written and the client makes nothing of one
//! ([`recording`]): no line, no events, no JSON at all.
//!
//! **What any client writes in it** is here too; what a line says of the game (its screens, its
//! figures, its renderer) is the game's:
//!
//! - how long the frame's parts took ([`Laps`], the line's `ms`) and, finer, each layer's share of
//!   a part ([`costs`]);
//! - the link and the netcode now and then, a `net` event ([`network`]), and why a state was not
//!   what the prediction had ([`network::miss`]); each correction of the player's own position
//!   ([`correction`]), each cue played and withdrawn ([`cues`]); the heap ([`heap`]);
//! - what is heavy: whatever goes on in the game weighed by what the frames cost while it does, a
//!   `weighed` event ([`heavy`]);
//! - what looks wrong, noticed as it happens ([`anomalies`]), and when the log goes to the server
//!   by itself, with the journal ([`Reports`]), with pictures of the last moments ([`shots`]);
//! - the pace of the frames, for a stats panel ([`pace`]).

use std::cell::RefCell;
use std::collections::VecDeque;

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Map, Value, json};

pub mod anomalies;
pub mod costs;
pub mod heavy;
pub mod network;
pub mod pace;
mod reports;
pub mod shots;

pub use reports::{AFTERMATH_MS, AUTO_SEND_MS, JOURNAL_EVERY_MS, NOTE_WAIT_MS, Reports};

/// A glance at a picture the renderer presented (`integra_render::Glance`): its frame's number,
/// its mean luma (0..1) and the shares of its pixels nearly black and nearly white
/// ([`anomalies`] judges them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glance {
    pub frame: u64,
    pub mean: f32,
    pub dark: f32,
    pub bright: f32,
}

/// The event a correction of the player's own position is ([`correction`]).
pub const CORRECTION: &str = "correction";

/// How long each part of a frame took, in the page's clock (ms): the line's `ms`, and what the
/// page's thread spent on the frame ([`Laps::cpu_ms`]).
#[derive(Default)]
pub struct Laps {
    laps: Vec<(&'static str, f64)>,
    at: Option<f64>,
}

impl Laps {
    /// The frame starts at `now` (the page's clock; none, not known): its parts are timed from
    /// here, and its [`costs`] counted afresh.
    pub fn start(&mut self, now: Option<f64>) {
        self.laps.clear();
        costs::begin();
        self.at = now;
    }

    /// A part of the frame (`phase`) ended at `now`: one that ends more than once in a frame (its
    /// work done in turns with another's) is all of its turns.
    pub fn lap(&mut self, phase: &'static str, now: Option<f64>) {
        let Some(now) = now else { return };
        let Some(last) = self.at.replace(now) else { return };
        match self.laps.iter_mut().find(|(p, _)| *p == phase) {
            Some((_, ms)) => *ms += now - last,
            None => self.laps.push((phase, now - last)),
        }
    }

    /// The page's thread's time in the frame so far: its parts' laps together (none before one).
    pub fn cpu_ms(&self) -> Option<f64> {
        (!self.laps.is_empty()).then(|| self.laps.iter().map(|(_, ms)| ms).sum())
    }

    /// The laps for the line (`ms`: each part's, to a hundredth), none before one.
    pub fn line(&self) -> Option<Value> {
        let laps: Map<String, Value> =
            self.laps.iter().map(|(phase, ms)| ((*phase).to_owned(), round(*ms, 2).into())).collect();
        (!laps.is_empty()).then_some(Value::Object(laps))
    }
}

/// A correction of the player's own position (`integra_client::Correction`), into this frame's
/// events: its cause, its tick, how far it moved them and from where to where.
pub fn correction(c: &integra_client::Correction) {
    event(
        CORRECTION,
        json!({
            "cause": c.cause.name(),
            "tick": c.tick,
            "distance": round(c.distance().into(), 3),
            "predicted": point(c.predicted),
            "now": point(c.now),
        }),
    );
}

/// Into this frame's events: every cue whose moment came this frame (`due`,
/// `integra_client::History::due`: its kind as `schema` names it, its tick and parties, whether it
/// is the player's own and came from the prediction), and every one withdrawn
/// (`integra_client::signals`): what a trace reads to tell a cue played twice, or one predicted and
/// never taken back, from what happened.
pub fn cues(schema: &integra_kernel::Schema, due: &[integra_client::Shown], withdrawn: &[integra_kernel::SignalKey]) {
    let kind = |k: u16| schema.signals().get(k as usize).map_or("?", |s| s.name);
    for s in due {
        let key = s.key;
        let fields = json!({
            "signal": kind(key.kind), "tick": key.tick, "parties": [key.parties[0].0, key.parties[1].0],
            "ordinal": key.ordinal, "own": s.own, "predicted": s.predicted,
        });
        event("cue", fields);
    }
    for key in withdrawn {
        let fields = json!({
            "signal": kind(key.kind), "tick": key.tick, "parties": [key.parties[0].0, key.parties[1].0], "ordinal": key.ordinal,
        });
        event("withdrawn", fields);
    }
}

/// The client's heap for the log ([`crate::heap`]): live and peak, MB to a tenth.
pub fn heap() -> Value {
    let mb = |bytes: usize| round(bytes as f64 / 1e6, 1);
    json!({ "live_mb": mb(crate::heap::live()), "peak_mb": mb(crate::heap::peak()) })
}

/// Frames a browser keeps.
pub const BROWSER_FRAMES: usize = 3600;

/// Where frames go as they are written (a headless client's file).
pub type Sink = Box<dyn FnMut(&str)>;

struct Flight {
    /// Whether frames and events are written ([`set_recording`]).
    recording: bool,
    /// Whether the page needs them whatever the player chose ([`require`]).
    required: bool,
    header: Map<String, Value>,
    /// The newest frames as JSON lines, oldest first, at most `keep` (once there are, the oldest
    /// one's room holds the next).
    frames: VecDeque<String>,
    keep: usize,
    sink: Option<Sink>,
    /// Frames written so far (the next frame's number).
    frame: u64,
    /// Frames no longer kept.
    dropped: u64,
    /// What happened since the last frame was written.
    events: Vec<Value>,
    /// The page clock when the first frame was written.
    started_ms: Option<f64>,
}

thread_local! {
    static FLIGHT: RefCell<Flight> = RefCell::new(Flight {
        recording: !cfg!(target_arch = "wasm32"),
        required: false,
        header: Map::new(),
        frames: VecDeque::new(),
        keep: BROWSER_FRAMES,
        sink: None,
        frame: 0,
        dropped: 0,
        events: Vec::new(),
        started_ms: None,
    });
}

fn with<R>(f: impl FnOnce(&mut Flight) -> R) -> R {
    FLIGHT.with(|flight| f(&mut flight.borrow_mut()))
}

/// Whether frames are written: while not, nothing of one need be made.
pub fn recording() -> bool {
    with(|flight| flight.recording)
}

/// Write frames from now on, or stop (what is kept stays, for a report).
pub fn set_recording(on: bool) {
    with(|flight| flight.recording = on);
}

/// The page needs every frame whatever the player chose (its journal is kept, or `?flight=1`):
/// recording starts now and stays on.
pub fn require() {
    with(|flight| {
        flight.required = true;
        flight.recording = true;
    });
}

/// Whether the page needs every frame ([`require`]).
pub fn required() -> bool {
    with(|flight| flight.required)
}

/// Set fields of the header (who plays where, the build): written with every dump, and by a
/// sink when the first frame goes out.
pub fn describe(fields: Value) {
    with(|flight| {
        if let Value::Object(fields) = fields {
            flight.header.extend(fields);
        }
    });
}

/// Keep at most `frames` frames in memory, and hand every line (the header first) to `sink` as
/// it is written (a headless client's file).
#[cfg(not(target_arch = "wasm32"))]
pub fn stream(frames: usize, sink: Sink) {
    with(|flight| {
        flight.keep = frames;
        flight.sink = Some(sink);
    });
}

/// Something happened during this frame: `kind` and its fields, written with the frame.
pub fn event(kind: &str, fields: Value) {
    with(|flight| {
        if !flight.recording {
            return;
        }
        let mut event = match fields {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        // Its own `kind`, unless its fields say one.
        event.entry("kind").or_insert_with(|| kind.into());
        // A runaway source (an error every frame) must not grow a frame without bound.
        if flight.events.len() < 256 {
            flight.events.push(Value::Object(event));
        }
    });
}

/// What happened since the last frame was written, so far, handed to `look` (which must not
/// write to the flight log).
pub fn pending<R>(look: impl FnOnce(&[Value]) -> R) -> R {
    with(|flight| look(&flight.events))
}

/// Write this frame: `fields` (an object), with its number, the page time since the first
/// frame and the events since the last.
pub fn frame(now_ms: f64, fields: Value) {
    with(|flight| {
        if !flight.recording {
            return;
        }
        let started = *flight.started_ms.get_or_insert(now_ms);
        let fields = match fields {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        if flight.frame == 0 {
            let header = header_line(flight);
            if let Some(sink) = flight.sink.as_mut() {
                sink(&header);
            }
        }
        // Once as many frames are kept as can be, the oldest one's room holds this one.
        let oldest = if flight.frames.len() >= flight.keep { flight.frames.pop_front() } else { None };
        if oldest.is_some() {
            flight.dropped += 1;
        }
        let mut bytes = oldest.map(String::into_bytes).unwrap_or_default();
        bytes.clear();
        let line =
            Line { fields: &fields, frame: flight.frame, t_ms: round(now_ms - started, 1), events: &flight.events };
        serde_json::to_writer(&mut bytes, &line).expect("a line of JSON values writes");
        let text = String::from_utf8(bytes).expect("JSON is UTF-8");
        if let Some(sink) = flight.sink.as_mut() {
            sink(&text);
        }
        flight.frame += 1;
        flight.events.clear();
        flight.frames.push_back(text);
        while flight.frames.len() > flight.keep {
            flight.frames.pop_front();
            flight.dropped += 1;
        }
    });
}

/// A frame's line: `fields` with the frame's number (`frame`), its time (`t_ms`) and its
/// `events` (if any) each in its place among them, written as one object of all of them would
/// be (keys in order), `fields`' own `frame` and `t_ms` over the frame's and its events over
/// `fields`' own `events`.
struct Line<'a> {
    fields: &'a Map<String, Value>,
    frame: u64,
    t_ms: f64,
    events: &'a [Value],
}

/// A value of a [`Line`]: one of its fields', or its events.
enum Entry<'a> {
    Value(&'a Value),
    Events(&'a [Value]),
}

impl Serialize for Entry<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Entry::Value(value) => value.serialize(serializer),
            Entry::Events(events) => events.serialize(serializer),
        }
    }
}

impl Serialize for Line<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (frame, t_ms) = (Value::from(self.frame), Value::from(self.t_ms));
        // The frame's own, in order.
        let events = (!self.events.is_empty()).then_some(Entry::Events(self.events));
        let own = [("events", events), ("frame", Some(Entry::Value(&frame))), ("t_ms", Some(Entry::Value(&t_ms)))];
        let mut own = own.into_iter().peekable();
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.fields {
            while let Some((name, entry)) = own.next_if(|(name, _)| *name < key.as_str()) {
                if let Some(entry) = entry {
                    map.serialize_entry(name, &entry)?;
                }
            }
            match own.next_if(|(name, _)| *name == key.as_str()) {
                Some(("events", Some(events))) => map.serialize_entry(key, &events)?,
                _ => map.serialize_entry(key, value)?,
            }
        }
        for (name, entry) in own {
            if let Some(entry) = entry {
                map.serialize_entry(name, &entry)?;
            }
        }
        map.end()
    }
}

/// The log as kept: the header line, then the frames, one JSON object per line.
pub fn dump() -> String {
    with(|flight| dump_of(flight))
}

/// The log as kept, ending with why the client stopped (`{"stopped": why}`), for its panic hook:
/// the header alone if the panic struck while the log was being written (it is borrowed).
pub fn dump_stopped(why: &str) -> String {
    let last = serde_json::json!({ "stopped": why }).to_string();
    let kept = FLIGHT.with(|flight| flight.try_borrow().map(|flight| dump_of(&flight)).ok());
    kept.unwrap_or_else(|| format!("{}\n", serde_json::json!({ "flight": 1 }))) + &last + "\n"
}

/// The longest request a browser finishes once its page is gone, in bytes: one longer that asks to
/// (`keepalive`, in the Fetch standard) is refused at once.
const MAX_OUTLIVING: usize = 64 << 10;

/// Whether a browser takes `log` as a request that outlives its page: a longer one is sent as any
/// other request.
pub fn outlives_page(log: &str) -> bool {
    log.len() <= MAX_OUTLIVING
}

/// The frames kept from frame number `from` on, as JSONL, header first: what a tool that reads
/// the log as it grows takes each time (frames let go before it read them are not there).
pub fn since(from: u64) -> String {
    with(|flight| {
        let mut text = header_line(flight);
        let skip = from.saturating_sub(flight.dropped).min(flight.frames.len() as u64) as usize;
        for line in flight.frames.iter().skip(skip) {
            text.push('\n');
            text.push_str(line);
        }
        text.push('\n');
        text
    })
}

fn dump_of(flight: &Flight) -> String {
    let mut text = header_line(flight);
    for line in &flight.frames {
        text.push('\n');
        text.push_str(line);
    }
    text.push('\n');
    text
}

/// The header line as it stands now (who played where, as far as known).
#[cfg(not(target_arch = "wasm32"))]
pub fn header() -> String {
    with(|flight| header_line(flight))
}

/// Frames written so far.
pub fn frames() -> u64 {
    with(|flight| flight.frame)
}

fn header_line(flight: &Flight) -> String {
    let mut header = Map::new();
    header.insert("flight".into(), 1.into());
    header.extend(flight.header.clone());
    header.insert("frames_dropped".into(), flight.dropped.into());
    Value::Object(header).to_string()
}

/// `value` rounded to `places` decimals: positions to the millimetre keep lines short.
pub fn round(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}

/// A point as the log writes it: `[x, y, z]` to the millimetre.
pub fn point(p: integra_kernel::math::Vec3) -> Value {
    json!([round(p.x.into(), 3), round(p.y.into(), 3), round(p.z.into(), 3)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_written_as_one_object_of_all_of_it_would_be() {
        let events = [json!({ "kind": "state", "ack": 3, "margin_ms": 1.5 }), json!({ "kind": "mark" })];
        let cases = [
            json!({}),
            json!({ "dt_ms": 16.67, "camera": { "eye": [1.0, 2.5, -3.0] }, "tick": null, "screen": "world" }),
            json!({ "a": 1, "events": "its own", "eventz": 2, "frame": "its own", "f": [1.5, null], "t_ms": "x", "z": "\"é" }),
            json!({ "e": 1, "event": 2, "frame0": 3, "t": 4, "t_m": 5, "t_ms0": 6, "u": 7 }),
            json!("not an object"),
        ];
        for fields in &cases {
            let map = fields.as_object().cloned().unwrap_or_default();
            for events in [&events[..0], &events[..]] {
                for (frame, t_ms) in [(0, 0.0), (12, 16.7), (u64::MAX, f64::NAN), (4, -0.0)] {
                    let mut all = Map::new();
                    all.insert("frame".into(), frame.into());
                    all.insert("t_ms".into(), t_ms.into());
                    all.extend(map.clone());
                    if !events.is_empty() {
                        all.insert("events".into(), Value::Array(events.to_vec()));
                    }
                    let line = Line { fields: &map, frame, t_ms, events };
                    assert_eq!(serde_json::to_string(&line).unwrap(), Value::Object(all).to_string());
                }
            }
        }
    }

    /// A stopped client's log asks to outlive its page only where the browser would take it: over
    /// 64 KiB, asking is what keeps it from ever being sent.
    #[test]
    fn a_log_outlives_its_page_up_to_what_a_browser_takes() {
        assert!(outlives_page("{}\n") && outlives_page(&" ".repeat(64 * 1024)));
        assert!(!outlives_page(&" ".repeat(64 * 1024 + 1)));
    }

    #[test]
    fn an_event_is_its_fields_and_its_kind_unless_they_say_one() {
        event("state", json!({ "a": 1 }));
        event("state", json!({ "kind": "its own" }));
        event("state", json!(3));
        let events = pending(<[Value]>::to_vec);
        assert_eq!(
            events,
            [json!({ "kind": "state", "a": 1 }), json!({ "kind": "its own" }), json!({ "kind": "state" })]
        );
    }
}
