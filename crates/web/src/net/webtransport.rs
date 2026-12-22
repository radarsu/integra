//! WebTransport in the browser, where it has it and the server offers it (`GET /webtransport`):
//! the page's connection opens it first and falls back to its WebSocket when it cannot
//! ([`Connection`](super::Connection)).
//!
//! `Hello` and everything that must arrive in order go on one bidirectional stream, each message
//! framed by its length (`integra_protocol::framing`); the server's states come as datagrams and
//! on unidirectional streams of their own, each read whole; the client's commands go as
//! datagrams, each with the ones before it the server has not acknowledged (`ClientMsg::Inputs`,
//! `integra_protocol::inputs_datagram`), and so does its acknowledgement
//! of the newest state it decoded, with the commands or alone (`ClientMsg::Ack`): one datagram at
//! a time, each with whatever is newest when it goes ([`Datagrams`]), which the browser keeps
//! queued while the link is busy rather than dropping it ([`DATAGRAM_MAX_AGE_MS`]). The browser's
//! API is reached through `Reflect`, so `web-sys`'s unstable bindings are not needed.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use integra_kernel::Sent;
use integra_protocol::framing::{self, Frames};
use integra_protocol::{ClientMsg, INPUT_REDUNDANCY, MAX_SNAPSHOT_BYTES, encode, inputs_datagram};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use serde::Serialize;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::journal::Wire;

/// How long the page waits for a session before it falls back to the WebSocket, in ms.
const READY_MS: i32 = 3000;
/// How long a datagram the page writes may wait in the browser's queue before it is dropped, in
/// ms (`datagrams.outgoingMaxAge`). Left unset, Chrome drops one after a little over the link's
/// shortest round trip: on a near link, while the server's states stream in, that drops nearly
/// every command and acknowledgement (the server then hears none, the prediction holds, and
/// deltas grow against an old baseline). A command is still worth delivering late (the server
/// takes it on the next tick), and the page writes one datagram at a time ([`Datagrams`]), so
/// none queue behind it: only a link that has gone needs one dropped.
const DATAGRAM_MAX_AGE_MS: f64 = 1000.0;
/// The longest message the server's stream may frame (a state that goes in order with the
/// messages, or a large content node), in bytes.
const MAX_FRAMED: usize = 3 * MAX_SNAPSHOT_BYTES;

thread_local! {
    /// WebTransport failed on this page once: every connection after goes straight to the
    /// WebSocket.
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

/// Whether to try WebTransport: the browser has it, and it has not failed on this page.
pub(super) fn worth_trying() -> bool {
    !FAILED.with(Cell::get) && web_sys::window().is_some_and(|w| get(&w, "WebTransport").is_ok_and(|c| c.is_function()))
}

/// It did not work: from now on the page uses its WebSocket.
pub(super) fn failed() {
    FAILED.with(|f| f.set(true));
}

fn get(value: &JsValue, key: &str) -> Result<JsValue, JsValue> {
    Reflect::get(value, &JsValue::from_str(key))
}

fn call(value: &JsValue, method: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let function: Function = get(value, method)?.dyn_into()?;
    function.apply(value, &args.iter().collect::<Array>())
}

async fn wait(promise: JsValue) -> Result<JsValue, JsValue> {
    JsFuture::from(promise.dyn_into::<Promise>()?).await
}

fn text(error: JsValue) -> String {
    error.as_string().or_else(|| js_sys::JSON::stringify(&error).ok().and_then(|s| s.as_string())).unwrap_or_default()
}

/// A WebTransport session to the server: its stream's writer, what goes as datagrams (the game's
/// commands `C` among them), and the readers of what comes.
pub(super) struct Transport<C> {
    session: JsValue,
    stream: JsValue,
    datagrams: Rc<RefCell<Datagrams<C>>>,
    /// The stream's reader, the datagrams' and the incoming streams', for [`Transport::start`].
    readers: [JsValue; 3],
}

/// What the page says in datagrams: its newest commands and its newest acknowledgement, one
/// datagram at a time ([`flush`]). The browser takes a datagram write only once the one before it
/// is done, and finishes each on the page's main thread, so a busy page that wrote one per command
/// and per state would queue them for seconds; written one at a time, each datagram carries
/// whatever is newest when it goes, and none waits behind stale ones.
struct Datagrams<C> {
    writer: JsValue,
    /// The commands the server has not acknowledged (epoch, number, command), oldest first, the
    /// newest [`INPUT_REDUNDANCY`] of them: each datagram carries them again.
    inputs: VecDeque<(u8, u32, Sent<C>)>,
    /// A command came since the last datagram that carried commands.
    unsent: bool,
    /// The newest state decoded and not yet acknowledged.
    ack: Option<u64>,
    /// A write the browser has not finished yet.
    writing: bool,
}

/// Write the next datagram, unless one is being written (then this runs again once it is
/// done): the newest commands, the newest acknowledgement with them, or that alone.
fn flush<C: Serialize + Clone + 'static>(datagrams: &Rc<RefCell<Datagrams<C>>>) {
    let mut d = datagrams.borrow_mut();
    if d.writing {
        return;
    }
    let bytes = match d.inputs.back() {
        Some(&(epoch, seq, _)) if d.unsent => {
            // Only an unbroken run ending with the newest: the server numbers them from the last.
            let mut commands: Vec<Sent<C>> = Vec::with_capacity(d.inputs.len());
            let mut expected = seq;
            for (_, s, command) in d.inputs.iter().rev() {
                if *s != expected {
                    break;
                }
                commands.push(command.clone());
                expected = expected.wrapping_sub(1);
            }
            commands.reverse();
            d.unsent = false;
            inputs_datagram(epoch, seq, &commands, d.ack.take())
        }
        _ => match d.ack.take() {
            Some(state) => encode(&ClientMsg::<C>::Ack { state }),
            None => return,
        },
    };
    let Ok(written) = call(&d.writer, "write", &[Uint8Array::from(&bytes[..]).into()]) else { return };
    d.writing = true;
    drop(d);
    let datagrams = datagrams.clone();
    spawn_local(async move {
        // A write that fails means the session is over: nothing more is written.
        if wait(written).await.is_ok() {
            datagrams.borrow_mut().writing = false;
            flush(&datagrams);
        }
    });
}

/// `(scheme, host)` of a WebSocket URL (`ws://host:port/ws`).
fn origin(url: &str) -> Result<(&'static str, String), String> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| format!("{url} is no URL"))?;
    let host = rest.split('/').next().unwrap_or_default().to_owned();
    Ok((if scheme == "wss" { "https" } else { "http" }, host))
}

/// The host of `host:port` (or `[v6]:port`), without its port.
fn hostname(host: &str) -> &str {
    match host.rfind(':') {
        Some(colon) if !host[colon..].contains(']') => &host[..colon],
        _ => host,
    }
}

impl<C: Serialize + Clone + 'static> Transport<C> {
    /// Open a session with the server the WebSocket `url` names, if it offers one, and say
    /// `hello` on its stream.
    pub(super) async fn open(url: &str, hello: &ClientMsg<C>) -> Result<Transport<C>, String> {
        let window: JsValue = web_sys::window().ok_or("no window")?.into();
        let (scheme, host) = origin(url)?;
        let response = wait(call(&window, "fetch", &[format!("{scheme}://{host}/webtransport").into()]).map_err(text)?)
            .await
            .map_err(text)?;
        if get(&response, "ok").ok().and_then(|ok| ok.as_bool()) != Some(true) {
            return Err("the server offers no WebTransport".into());
        }
        let offer = wait(call(&response, "json", &[]).map_err(text)?).await.map_err(text)?;
        let port = get(&offer, "port").ok().and_then(|p| p.as_f64()).ok_or("no port offered")?;
        let path = get(&offer, "path").ok().and_then(|p| p.as_string()).ok_or("no path offered")?;
        let hashes = Array::new();
        if let Ok(offered) = get(&offer, "hashes").and_then(|h| h.dyn_into::<Array>()) {
            for hex in offered.iter().filter_map(|h| h.as_string()) {
                let bytes: Vec<u8> =
                    (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect();
                let hash = Object::new();
                Reflect::set(&hash, &"algorithm".into(), &"sha-256".into()).map_err(text)?;
                Reflect::set(&hash, &"value".into(), &Uint8Array::from(&bytes[..])).map_err(text)?;
                hashes.push(&hash);
            }
        }
        let options = Object::new();
        if hashes.length() > 0 {
            Reflect::set(&options, &"serverCertificateHashes".into(), &hashes).map_err(text)?;
        }
        Reflect::set(&options, &"requireUnreliable".into(), &true.into()).map_err(text)?;
        Reflect::set(&options, &"congestionControl".into(), &"low-latency".into()).map_err(text)?;
        let constructor: Function = get(&window, "WebTransport").map_err(text)?.dyn_into().map_err(text)?;
        let address = format!("https://{}:{port}{path}", hostname(&host));
        let session = Reflect::construct(&constructor, &Array::of2(&address.into(), &options)).map_err(text)?;
        // Ready, or given up on: a server whose UDP does not get through never answers.
        let timeout = Promise::new(&mut |_, reject| {
            let _ =
                web_sys::window().map(|w| w.set_timeout_with_callback_and_timeout_and_arguments_0(&reject, READY_MS));
        });
        let ready = get(&session, "ready").map_err(text)?;
        if let Err(error) = wait(Promise::race(&Array::of2(&ready, &timeout)).into()).await {
            let _ = call(&session, "close", &[]);
            return Err(format!("no WebTransport session: {}", text(error)));
        }
        let pair = wait(call(&session, "createBidirectionalStream", &[]).map_err(text)?).await.map_err(text)?;
        let stream = call(&get(&pair, "writable").map_err(text)?, "getWriter", &[]).map_err(text)?;
        let reader = call(&get(&pair, "readable").map_err(text)?, "getReader", &[]).map_err(text)?;
        let datagrams = get(&session, "datagrams").map_err(text)?;
        Reflect::set(&datagrams, &"outgoingMaxAge".into(), &DATAGRAM_MAX_AGE_MS.into()).map_err(text)?;
        let writable = match call(&datagrams, "createWritable", &[]) {
            Ok(writable) => writable,
            Err(_) => get(&datagrams, "writable").map_err(text)?,
        };
        let datagram_writer = call(&writable, "getWriter", &[]).map_err(text)?;
        let datagram_reader = call(&get(&datagrams, "readable").map_err(text)?, "getReader", &[]).map_err(text)?;
        let incoming =
            call(&get(&session, "incomingUnidirectionalStreams").map_err(text)?, "getReader", &[]).map_err(text)?;
        let transport = Transport {
            session,
            stream,
            datagrams: Rc::new(RefCell::new(Datagrams {
                writer: datagram_writer,
                inputs: VecDeque::new(),
                unsent: false,
                ack: None,
                writing: false,
            })),
            readers: [reader, datagram_reader, incoming],
        };
        transport.send(&encode(hello));
        Ok(transport)
    }

    /// Send the command numbered `seq`, with those before it in its epoch.
    pub(super) fn input(&self, epoch: u8, seq: u32, command: Sent<C>) {
        let mut datagrams = self.datagrams.borrow_mut();
        let inputs = &mut datagrams.inputs;
        inputs.retain(|(e, s, _)| *e == epoch && *s < seq);
        inputs.push_back((epoch, seq, command));
        while inputs.len() > INPUT_REDUNDANCY {
            inputs.pop_front();
        }
        datagrams.unsent = true;
        drop(datagrams);
        flush(&self.datagrams);
    }

    /// Say that the state numbered `state` was decoded.
    pub(super) fn ack(&self, state: u64) {
        let mut datagrams = self.datagrams.borrow_mut();
        datagrams.ack = datagrams.ack.max(Some(state));
        drop(datagrams);
        flush(&self.datagrams);
    }
}

impl<C> Transport<C> {
    /// Read everything the server sends, handing each message to `deliver` as it comes (with
    /// the page clock), and how the session ended.
    pub(super) fn start(&self, deliver: Rc<dyn Fn(Wire<'_>)>, clock: fn() -> f64) {
        let [stream, datagrams, incoming] = self.readers.clone();
        let on_stream = deliver.clone();
        spawn_local(async move {
            let mut frames = Frames::new(MAX_FRAMED);
            let ended = loop {
                let Ok(chunk) = read(&stream).await else { break "the stream failed".to_owned() };
                let Some(chunk) = chunk else { break "the server ended its stream".to_owned() };
                frames.push(&chunk);
                loop {
                    match frames.message() {
                        Ok(Some(bytes)) => on_stream(Wire::Message { at: clock(), bytes: &bytes }),
                        Ok(None) => break,
                        Err(error) => {
                            on_stream(Wire::Close(&error.to_string()));
                            return;
                        }
                    }
                }
            };
            on_stream(Wire::Close(&ended));
        });
        let on_datagram = deliver.clone();
        spawn_local(async move {
            while let Ok(Some(bytes)) = read(&datagrams).await {
                on_datagram(Wire::Message { at: clock(), bytes: &bytes });
            }
        });
        spawn_local(async move {
            loop {
                let Ok(next) = wait(call(&incoming, "read", &[]).unwrap_or_default()).await else { return };
                if get(&next, "done").ok().and_then(|d| d.as_bool()) == Some(true) {
                    return;
                }
                let Ok(state) = get(&next, "value") else { return };
                let Ok(reader) = call(&state, "getReader", &[]) else { continue };
                let on_state = deliver.clone();
                // Each state whole, or not at all (reset: a newer one went).
                spawn_local(async move {
                    let mut bytes = Vec::new();
                    loop {
                        match read(&reader).await {
                            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
                            Ok(None) => break,
                            Err(_) => return,
                        }
                    }
                    on_state(Wire::Message { at: clock(), bytes: &bytes });
                });
            }
        });
    }

    /// Send `message` on the stream, in order with the others.
    pub(super) fn send(&self, message: &[u8]) {
        let chunk = Uint8Array::from(&framing::frame(message)[..]);
        let _ = call(&self.stream, "write", &[chunk.into()]);
    }

    /// The server applied the commands of `epoch` up to `seq`: they go in no more datagrams.
    pub(super) fn acknowledged(&self, epoch: u8, seq: u32) {
        self.datagrams.borrow_mut().inputs.retain(|(e, s, _)| *e != epoch || *s > seq);
    }

    pub(super) fn close(&self) {
        let _ = call(&self.session, "close", &[]);
    }
}

/// The next chunk a stream reader reads (none once it is done).
async fn read(reader: &JsValue) -> Result<Option<Vec<u8>>, JsValue> {
    let next = wait(call(reader, "read", &[])?).await?;
    if get(&next, "done")?.as_bool() == Some(true) {
        return Ok(None);
    }
    Ok(Some(get(&next, "value")?.dyn_into::<Uint8Array>()?.to_vec()))
}
