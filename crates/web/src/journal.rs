//! The journal: everything that reached the client from its page, in order, so the very same
//! client can live a session again, frame by frame, without the browser (a headless client
//! replaying it, a game's `integra replay-client`).
//!
//! The flight log ([`flight`](crate::flight)) says what the client saw; the journal says what it
//! was given. A client is a function of its page: the clock, the controls, what the socket
//! delivered, what the page's own scripts asked of it (a sign-in form, a menu), what the asset
//! workers handed back. Recorded at that boundary, nothing else is needed to run it again: the
//! rules, the prediction, the camera and everything drawn are the client's own code, run on the
//! same inputs.
//!
//! **What is in it.** A header line (`"journal"`: [`VERSION`], then the client's own fields: the
//! game and schema, the page's query and size, whether a session was saved), then lines in the
//! order things happened:
//!
//! - **spans**, each one call into the client: `{"span": "new"}` (the client made),
//!   `{"span": "frame", "t": <ms>}` (one animation frame), `{"span": "call", "name", "args"}` (a
//!   call from the page: `resume_session`, `enter`, `resize`…). A span carries what the client read from
//!   the page while it ran (its *taps*, [`tap`]: the controls' snapshot, whether the mouse is
//!   captured, every reading of the clock, the assets handed over, words typed, the panels), each as
//!   `[call index, value]` and only when it differs from the value before, and, for frames, a
//!   `check` ([`check`]: the tick, you and the camera as drawn) the replay compares itself against;
//! - **wire** lines, what a connection delivered ([`wire`]): `{"wire": <connection>, "open": true}`,
//!   `{"wire": n, "at": <ms>, "b": <base64>}` (a message, its bytes as they came, before any
//!   decoding) and `{"wire": n, "close": <why>}`;
//! - **marks**: `{"mark": <kind>, "frame": n, ...}` ([`mark`]), the moments worth looking at (the
//!   player's own, the anomalies the client noticed), for the replay to report and take pictures of.
//!
//! **When it is kept.** In a browser, on pages served from this machine (`localhost`, `127.*`,
//! `[::1]`) or with `?journal=1`; never with `?journal=0` (`platform::start_journal`). Lines go to
//! the server every so often once signed in (`POST /api/journal`, `platform::send_journal`,
//! appended to `journals/<page>.journal.jsonl` next to the session's recording), so a whole
//! session is kept however long it runs; the page holds what has not gone yet, and stops
//! recording if that grows past [`MAX_UNSENT_BYTES`] (a server that never takes it). A headless
//! client writes it to a file as it goes (a [`Sink`]).
//!
//! **Replaying** ([`replay`]) runs a fresh client on a headless page whose clock, controls, sockets
//! and assets answer from the journal: every span is run again in order ([`enter`], [`leave`]),
//! every tap answered with what the browser answered, every message delivered at the point it was
//! delivered. What the replay cannot redo is the browser's GPU (pictures are drawn natively: the
//! same scene, another driver).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// The journal's format.
pub const VERSION: u32 = 1;

/// The most a page keeps that the server has not taken yet: past it the journal stops (a
/// replay of a session needs all of it).
pub const MAX_UNSENT_BYTES: usize = 128 << 20;

/// The most sent in one upload.
pub const MAX_UPLOAD_BYTES: usize = 4 << 20;

/// What a connection delivered, as the page saw it.
#[derive(Clone, Copy)]
pub enum Wire<'a> {
    Open,
    /// A message's bytes, as they came, and when (page clock, ms).
    Message {
        at: f64,
        bytes: &'a [u8],
    },
    Close(&'a str),
}

/// Where a headless client's journal goes as it is written (a file).
pub type Sink = Box<dyn FnMut(&str)>;

/// One call into the client, while it runs.
#[derive(Default)]
struct Span {
    kind: &'static str,
    fields: Map<String, Value>,
    /// What was read through each tap: `[call index, value]`, only when the value changed.
    taps: BTreeMap<String, Vec<Value>>,
    /// Calls of each tap so far in this span.
    calls: BTreeMap<String, u32>,
}

impl Span {
    fn index(&mut self, name: &str) -> u32 {
        let calls = self.calls.entry(name.to_owned()).or_default();
        let index = *calls;
        *calls += 1;
        index
    }
}

struct Recorder {
    /// Lines not yet handed on (the browser's upload), oldest first, and their bytes.
    outbox: VecDeque<String>,
    outbox_bytes: usize,
    /// The bytes of the outbox's first lines on their way to the server, if an upload is.
    in_flight: Option<usize>,
    /// Bytes the server has taken: where the next upload goes in its file.
    sent: u64,
    sink: Option<Sink>,
    span: Option<Span>,
    /// Every tap's last value written.
    last: BTreeMap<String, Value>,
    frames: u64,
    connections: u32,
}

impl Recorder {
    fn write(&mut self, line: Value) {
        let text = line.to_string();
        match self.sink.as_mut() {
            Some(sink) => sink(&text),
            None => {
                self.outbox_bytes += text.len() + 1;
                self.outbox.push_back(text);
            }
        }
    }
}

struct Player {
    /// The page whose journal it is.
    page: Option<String>,
    span: Option<Span>,
    /// The taps of the span being replayed: by name, `[call index, value]`.
    answers: BTreeMap<String, Vec<(u32, Value)>>,
    last: BTreeMap<String, Value>,
    connections: u32,
    /// The replay's own check of the frame just run.
    check: Option<Value>,
}

enum Mode {
    Off,
    Record(Box<Recorder>),
    Replay(Box<Player>),
}

thread_local! {
    static JOURNAL: RefCell<Mode> = const { RefCell::new(Mode::Off) };
}

fn with<R>(f: impl FnOnce(&mut Mode) -> R) -> R {
    JOURNAL.with(|mode| f(&mut mode.borrow_mut()))
}

/// Start recording: `header`'s fields go into the header line. With a `sink` every line goes to
/// it as written; without, lines wait for [`take_upload`].
pub fn record(header: Value, sink: Option<Sink>) {
    let mut recorder = Recorder {
        outbox: VecDeque::new(),
        outbox_bytes: 0,
        in_flight: None,
        sent: 0,
        sink,
        span: None,
        last: BTreeMap::new(),
        frames: 0,
        connections: 0,
    };
    let mut line = Map::new();
    line.insert("journal".into(), VERSION.into());
    if let Value::Object(fields) = header {
        line.extend(fields);
    }
    recorder.write(Value::Object(line));
    with(|mode| *mode = Mode::Record(Box::new(recorder)));
}

/// Replay the journal of `page` from here on: taps answer from the spans the driver [`enter`]s.
pub fn replay(page: Option<String>) {
    let player =
        Player { page, span: None, answers: BTreeMap::new(), last: BTreeMap::new(), connections: 0, check: None };
    with(|mode| *mode = Mode::Replay(Box::new(player)));
}

pub fn replaying() -> bool {
    with(|mode| matches!(mode, Mode::Replay(_)))
}

/// Replaying: the page whose journal it is (the client keeps "its" journal as that page did).
pub fn replayed_page() -> Option<String> {
    with(|mode| match mode {
        Mode::Replay(player) => player.page.clone(),
        _ => None,
    })
}

/// While recording, a call into the client is one span (`kind`: `new`, `frame`, `call`; `fields`
/// such as the frame's time or the call's name and arguments, made only then), written when the
/// guard drops. A call made while a span is open belongs to it. Replaying, spans are the driver's ([`enter`]).
#[must_use]
pub fn span(kind: &'static str, fields: impl FnOnce() -> Value) -> Guard {
    let opened = with(|mode| match mode {
        Mode::Record(recorder) if recorder.span.is_none() => {
            let fields = match fields() {
                Value::Object(fields) => fields,
                _ => Map::new(),
            };
            recorder.span = Some(Span { kind, fields, ..Span::default() });
            true
        }
        _ => false,
    });
    Guard { opened }
}

/// Closes the span it opened, if it opened one.
pub struct Guard {
    opened: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.opened {
            return;
        }
        with(|mode| {
            let Mode::Record(recorder) = mode else { return };
            let Some(span) = recorder.span.take() else { return };
            let mut line = Map::new();
            line.insert("span".into(), span.kind.into());
            if span.kind == "frame" {
                line.insert("f".into(), recorder.frames.into());
                recorder.frames += 1;
            }
            line.extend(span.fields);
            if !span.taps.is_empty() {
                line.insert("tap".into(), json!(span.taps));
            }
            recorder.write(Value::Object(line));
        });
    }
}

/// What the page answers to the client: `live()` while recording (and written into the open span
/// when it differs from the last answer), the browser's answer while replaying (or the last one,
/// unchanged since). Outside a span (between frames) it is only `live()`.
pub fn tap<T: Serialize + DeserializeOwned>(name: &str, live: impl FnOnce() -> T) -> T {
    let recorded = with(|mode| match mode {
        Mode::Replay(player) => {
            let index = player.span.as_mut()?.index(name);
            let answer = player
                .answers
                .get(name)
                .and_then(|answers| answers.iter().find(|(at, _)| *at == index).map(|(_, value)| value.clone()));
            match answer {
                Some(value) => {
                    player.last.insert(name.to_owned(), value.clone());
                    Some(value)
                }
                None => player.last.get(name).cloned(),
            }
        }
        _ => None,
    });
    if let Some(value) = recorded
        && let Ok(value) = serde_json::from_value(value)
    {
        return value;
    }
    let value = live();
    with(|mode| {
        let Mode::Record(recorder) = mode else { return };
        let Some(span) = recorder.span.as_mut() else { return };
        let index = span.index(name);
        let Ok(json) = serde_json::to_value(&value) else { return };
        if recorder.last.get(name) != Some(&json) {
            span.taps.entry(name.to_owned()).or_default().push(json!([index, json]));
            recorder.last.insert(name.to_owned(), json);
        }
    });
    value
}

/// A new connection's number (the same, recording and replaying, as long as the client opens
/// its connections at the same points).
pub fn connection() -> u32 {
    with(|mode| match mode {
        Mode::Record(recorder) => {
            recorder.connections += 1;
            recorder.connections - 1
        }
        Mode::Replay(player) => {
            player.connections += 1;
            player.connections - 1
        }
        Mode::Off => 0,
    })
}

/// What connection `id` delivered, written as it happened.
pub fn wire(id: u32, wire: Wire) {
    with(|mode| {
        let Mode::Record(recorder) = mode else { return };
        let line = match wire {
            Wire::Open => json!({ "wire": id, "open": true }),
            Wire::Message { at, bytes } => json!({ "wire": id, "at": at, "b": base64(bytes) }),
            Wire::Close(why) => json!({ "wire": id, "close": why }),
        };
        recorder.write(line);
    });
}

/// A moment worth looking at (`kind`: `mark` for the player's own, an anomaly's name), with
/// `fields`.
pub fn mark(kind: &str, fields: Value) {
    with(|mode| {
        let Mode::Record(recorder) = mode else { return };
        let mut line = Map::new();
        line.insert("mark".into(), kind.into());
        line.insert("frame".into(), recorder.frames.into());
        if let Value::Object(fields) = fields {
            line.extend(fields);
        }
        recorder.write(Value::Object(line));
    });
}

/// The frame's check: what the replay compares itself against (the tick, you and the camera).
pub fn check(value: Value) {
    with(|mode| match mode {
        Mode::Record(recorder) => {
            if let Some(span) = recorder.span.as_mut() {
                span.fields.insert("check".into(), value);
            }
        }
        Mode::Replay(player) => player.check = Some(value),
        Mode::Off => {}
    });
}

/// Replaying: run the span of journal line `line` next; its taps answer what the client reads.
pub fn enter(line: &Value) {
    with(|mode| {
        let Mode::Replay(player) = mode else { return };
        player.answers.clear();
        if let Some(taps) = line["tap"].as_object() {
            for (name, answers) in taps {
                let answers = answers
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| Some((a[0].as_u64()? as u32, a.get(1)?.clone())))
                    .collect();
                player.answers.insert(name.clone(), answers);
            }
        }
        player.check = None;
        player.span = Some(Span::default());
    });
}

/// Replaying: the span entered is done; the replay's own check of it, if it was a frame.
pub fn leave() -> Option<Value> {
    with(|mode| {
        let Mode::Replay(player) = mode else { return None };
        player.span.take()?;
        player.check.take()
    })
}

/// The next upload, if one is due: where it goes in the server's file (the bytes taken so far)
/// and the lines, at most about [`MAX_UPLOAD_BYTES`]. Nothing while one is on its way.
pub fn take_upload() -> Option<(u64, String)> {
    with(|mode| {
        let Mode::Record(recorder) = mode else { return None };
        if recorder.in_flight.is_some() || recorder.outbox.is_empty() {
            return None;
        }
        let mut text = String::new();
        for line in &recorder.outbox {
            if !text.is_empty() && text.len() + line.len() > MAX_UPLOAD_BYTES {
                break;
            }
            text.push_str(line);
            text.push('\n');
        }
        recorder.in_flight = Some(text.len());
        Some((recorder.sent, text))
    })
}

/// How the upload went: taken (its lines are dropped), not taken but worth trying again, or
/// refused for good (recording stops, saying `why`).
pub enum Uploaded {
    Taken,
    Retry,
    Refused(String),
}

pub fn uploaded(outcome: Uploaded) {
    with(|mode| {
        let Mode::Record(recorder) = mode else { return };
        let Some(bytes) = recorder.in_flight.take() else { return };
        match outcome {
            Uploaded::Taken => {
                let mut left = bytes;
                while left > 0
                    && let Some(line) = recorder.outbox.pop_front()
                {
                    left = left.saturating_sub(line.len() + 1);
                    recorder.outbox_bytes -= line.len() + 1;
                }
                recorder.sent += bytes as u64;
            }
            Uploaded::Retry => {}
            Uploaded::Refused(_) => *mode = Mode::Off,
        }
    });
    with(|mode| {
        if let Mode::Record(recorder) = mode
            && recorder.outbox_bytes > MAX_UNSENT_BYTES
        {
            *mode = Mode::Off;
        }
    });
}

/// Recording with nowhere to send it (never signed in, a server that does not take it): stop
/// once it has grown past [`MAX_UNSENT_BYTES`]. Whether it stopped.
pub fn overflowed() -> bool {
    let over = with(|mode| matches!(mode, Mode::Record(r) if r.sink.is_none() && r.outbox_bytes > MAX_UNSENT_BYTES));
    if over {
        with(|mode| *mode = Mode::Off);
    }
    over
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` as standard base64, padded.
pub fn base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for k in 0..4 {
            if k <= chunk.len() {
                text.push(ALPHABET[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// The bytes of base64 `text`, or why it is not.
pub fn unbase64(text: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut n, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        if c == b'=' {
            break;
        }
        let value = ALPHABET.iter().position(|&a| a == c).ok_or_else(|| format!("not base64: {:?}", c as char))?;
        n = (n << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Ok(bytes)
}
