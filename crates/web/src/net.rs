//! The connection to the server, generic over the game's command (`ClientMsg<C>`): binary frames
//! in and out, decoded into protocol messages. A browser that has WebTransport opens it when the
//! server offers it (`webtransport`), and the WebSocket otherwise, or when WebTransport fails to
//! open (then for the rest of the page's life); everything above the connection is the same either
//! way. Over WebTransport states may come out of order or not at all: one older than a state
//! decoded already is dropped, and each one decoded is acknowledged (`ClientMsg::Ack`), which the
//! server's deltas reference.
//!
//! Browser callbacks only queue what arrives; the frame loop drains the queue once per frame, so
//! all game logic stays in one place and one order. Whatever a socket does (it opens, a message
//! arrives, it closes) reaches the connection's [`Shared`] one way, [`Shared::deliver`], and is
//! journaled on the way ([`crate::journal::wire`]): a replay delivers the same at
//! the same points. A headless client keeps the same contract over a socket of its own (its twin
//! of this module, sharing [`Shared`]): what its socket did is delivered when the frame loop
//! settles the connection at the start of a frame, as a browser's callbacks run between frames.

#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;
#[cfg(target_arch = "wasm32")]
use std::rc::Rc;
#[cfg(target_arch = "wasm32")]
use integra_protocol::Audience;

use integra_protocol::{Arrival, ClientMsg, Inbound, MAX_CLIENT_MESSAGE, ServerMsg, StateInbox, Taken, decode, encode};
#[cfg(target_arch = "wasm32")]
use serde::Serialize;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
#[cfg(target_arch = "wasm32")]
use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

#[cfg(target_arch = "wasm32")]
use crate::journal;
use crate::journal::Wire;

#[cfg(target_arch = "wasm32")]
mod webtransport;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Open,
    Closed(String),
}

/// What a connection keeps for the frame loop, the same on both kinds of page: messages decoded
/// and queued with their [`Arrival`] (the time they reached the page, `performance.now()` in ms,
/// as the socket's callback stamped it, and their bytes on the wire), the status, the last round
/// trip and how long the server held its ping, and every byte that has come down the link.
/// Everything a socket does reaches it through [`Shared::deliver`], and the journal
/// ([`crate::journal::wire`]) records exactly that, so a replay delivers the same
/// and the client cannot tell.
pub struct Shared {
    inbox: StateInbox,
    /// What arrives, decoded; a resync asked for once when it cannot be.
    inbound: Inbound,
    /// Acknowledge each state decoded (WebTransport): the newest, until sent.
    acknowledging: bool,
    ack: Option<u64>,
    status: Status,
    rtt_ms: Option<f64>,
    /// How long the last ping waited on the server (`ServerMsg::Pong`'s `held_ms`).
    pong_held_ms: Option<f64>,
    /// Bytes received on the wire since the connection opened, every message counted.
    received: u64,
    /// Warnings for the page's console.
    notes: Vec<String>,
}

/// What may wait unsent in the socket (the browser's `bufferedAmount`) before an input is sent:
/// past it the link cannot carry even a hold's worth of inputs, and the connection ends rather
/// than queue stale ones. The prediction holds once `Predictor::max_ahead` commands are
/// unacknowledged (never more than [`AHEAD_CEILING`](integra_client::AHEAD_CEILING)) and sends
/// nothing more, so a link that stalls and recovers never reaches it: the inputs held up go out
/// when it does, and the hold ends.
pub const MAX_UNSENT: usize = (integra_client::AHEAD_CEILING + 4) * MAX_CLIENT_MESSAGE;

/// What a send came to (journaled: `sent`): not sent (the socket is not open), sent, or refused
/// (the socket cannot keep up, and the connection ends).
pub const SKIPPED: u8 = 0;
pub const SENT: u8 = 1;
pub const REFUSED: u8 = 2;

impl Shared {
    pub fn new() -> Shared {
        Shared {
            inbox: StateInbox::default(),
            inbound: Inbound::default(),
            acknowledging: false,
            ack: None,
            status: Status::Connecting,
            rtt_ms: None,
            pong_held_ms: None,
            received: 0,
            notes: Vec::new(),
        }
    }

    /// What the socket did: opened, delivered a message (decoded and queued; returns a resync to
    /// send when a delta could not be applied), or closed.
    pub fn deliver(&mut self, wire: Wire) -> Option<Vec<u8>> {
        // Readers of a WebTransport session can finish after another reader closed it.
        // Keep messages already queued, but a closed connection accepts no later events.
        if matches!(self.status, Status::Closed(_)) {
            return None;
        }
        match wire {
            Wire::Open => {
                if self.status == Status::Connecting {
                    self.status = Status::Open;
                }
                None
            }
            Wire::Close(why) => {
                self.close(why.to_owned());
                None
            }
            Wire::Message { at, bytes } => self.arrive(bytes, at),
        }
    }

    fn arrive(&mut self, bytes: &[u8], arrived: f64) -> Option<Vec<u8>> {
        self.received += bytes.len() as u64;
        match self.inbound.take(decode::<ServerMsg>(bytes)) {
            // A state older than one decoded already came too late (only over WebTransport).
            Taken::Stale => {}
            // Pings carry the page clock at sending; time them on arrival.
            Taken::Message(ServerMsg::Pong { client_time, held_ms }) => {
                self.rtt_ms = Some(arrived - client_time);
                self.pong_held_ms = Some(held_ms.into());
            }
            Taken::Message(message) => {
                if matches!(message, ServerMsg::State(_)) && self.acknowledging {
                    self.ack = self.inbound.newest();
                }
                if self.inbox.push(message, Arrival { at: arrived, wire: bytes.len() }).is_err() {
                    self.close("too many pending server messages".into());
                }
            }
            Taken::Failed { error, resync } => {
                if resync {
                    self.notes.push(format!("integra: {error}; requesting a full state"));
                    // A resync carries no command: its bytes are the same whatever the game's.
                    return Some(encode(&ClientMsg::<()>::Resync));
                }
            }
        }
        None
    }

    /// Close the connection, saying `reason`, unless it is closed already: what it says as it
    /// closes is no longer heard.
    pub fn close(&mut self, reason: String) {
        if !matches!(self.status, Status::Closed(_)) {
            self.status = Status::Closed(reason);
        }
    }

    /// Everything received since the last call, in arrival order, with how each arrived.
    pub fn drain(&mut self) -> Vec<(ServerMsg, Arrival)> {
        self.inbox.drain()
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The last measured round trip to the server.
    pub fn rtt_ms(&self) -> Option<f64> {
        self.rtt_ms
    }

    /// How long the server held the last ping answered (`ServerMsg::Pong`'s `held_ms`).
    pub fn pong_held_ms(&self) -> Option<f64> {
        self.pong_held_ms
    }

    /// Bytes received on the wire since the connection opened.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// The warnings for the page's console since the last call.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }
}

impl Default for Shared {
    fn default() -> Shared {
        Shared::new()
    }
}

/// What a browser connection goes over: WebTransport being tried, a WebSocket, or WebTransport.
#[cfg(target_arch = "wasm32")]
enum Link<C> {
    Trying,
    Socket { socket: WebSocket, _handlers: [Closure<dyn FnMut(JsValue)>; 3] },
    Transport(webtransport::Transport<C>),
}

#[cfg(target_arch = "wasm32")]
impl<C> Link<C> {
    /// Send `bytes` in order with the rest (a resync, a word).
    fn send(&self, bytes: &[u8]) -> bool {
        match self {
            Link::Socket { socket, .. } => socket.send_with_u8_array(bytes).is_ok(),
            Link::Transport(transport) => {
                transport.send(bytes);
                true
            }
            Link::Trying => false,
        }
    }

    fn close(&self) {
        match self {
            Link::Socket { socket, .. } => _ = socket.close(),
            Link::Transport(transport) => transport.close(),
            Link::Trying => {}
        }
    }
}

/// A browser's connection to the server, saying the game's commands `C`.
#[cfg(target_arch = "wasm32")]
pub struct Connection<C> {
    link: Rc<RefCell<Link<C>>>,
    shared: Rc<RefCell<Shared>>,
}

/// What a browser connection did: journaled, then delivered; a resync it calls for is sent, and
/// an acknowledgement, and warnings go to the console.
#[cfg(target_arch = "wasm32")]
fn happen<C: Serialize + Clone + 'static>(id: u32, link: &RefCell<Link<C>>, shared: &RefCell<Shared>, wire: Wire) {
    journal::wire(id, wire);
    let mut shared = shared.borrow_mut();
    let resync = shared.deliver(wire);
    let link = link.borrow();
    if let Some(resync) = resync {
        link.send(&resync);
    }
    if let (Some(state), Link::Transport(transport)) = (shared.ack.take(), &*link) {
        transport.ack(state);
    }
    for note in shared.notes.drain(..) {
        web_sys::console::warn_1(&note.into());
    }
    let closed = matches!(shared.status, Status::Closed(_));
    drop(shared);
    if closed {
        link.close();
    }
}

/// Open the WebSocket to `url`, sending `hello` as soon as it opens, as `link`.
#[cfg(target_arch = "wasm32")]
fn open_socket<C: Serialize + Clone + 'static>(
    id: u32,
    url: &str,
    hello: Vec<u8>,
    link: &Rc<RefCell<Link<C>>>,
    shared: &Rc<RefCell<Shared>>,
) -> Result<(), String> {
    let socket = WebSocket::new(url).map_err(|e| format!("cannot open {url}: {e:?}"))?;
    socket.set_binary_type(BinaryType::Arraybuffer);
    let on_open = {
        let (socket, link, shared) = (socket.clone(), link.clone(), shared.clone());
        Closure::<dyn FnMut(JsValue)>::new(move |_| {
            happen(id, &link, &shared, Wire::Open);
            if socket.send_with_u8_array(&hello).is_err() {
                happen(id, &link, &shared, Wire::Close("could not send handshake"));
            }
        })
    };
    let on_message = {
        let (link, shared) = (link.clone(), shared.clone());
        Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
            let event: MessageEvent = event.unchecked_into();
            let Ok(buffer) = event.data().dyn_into::<js_sys::ArrayBuffer>() else { return };
            // When the message reached the page: the event's own time stamp, taken when the
            // browser queued it, not when a busy main thread got round to dispatching it, so
            // neither a slow frame nor a starved CPU looks like a slow network (round trips,
            // the timeline's arrival times). Same clock as `performance.now()`.
            let stamp = event.time_stamp();
            let at = journal::tap("clock", || Some(stamp)).unwrap_or_default();
            let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
            happen(id, &link, &shared, Wire::Message { at, bytes: &bytes });
        })
    };
    let on_close = {
        let (link, shared) = (link.clone(), shared.clone());
        Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
            let event: CloseEvent = event.unchecked_into();
            let reason = if event.reason().is_empty() { format!("code {}", event.code()) } else { event.reason() };
            if !matches!(shared.borrow().status, Status::Closed(_)) {
                happen(id, &link, &shared, Wire::Close(&reason));
            }
        })
    };
    socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    *link.borrow_mut() = Link::Socket { socket, _handlers: [on_open, on_message, on_close] };
    Ok(())
}

#[cfg(target_arch = "wasm32")]
impl<C: Serialize + Clone + 'static> Connection<C> {
    /// Connect and send `hello` as soon as the connection opens: over WebTransport if the browser
    /// has it and the server offers it, else (or if it fails to open) over the WebSocket.
    pub fn open(url: &str, hello: &ClientMsg<C>) -> Result<Connection<C>, String> {
        let id = journal::connection();
        if !journal::tap("opened", || true) {
            return Err(format!("cannot open {url}"));
        }
        let shared = Rc::new(RefCell::new(Shared::new()));
        let link = Rc::new(RefCell::new(Link::Trying));
        let hello_bytes = encode(hello);
        if !webtransport::worth_trying() {
            open_socket(id, url, hello_bytes, &link, &shared)?;
            return Ok(Connection { link, shared });
        }
        let (url, hello) = (url.to_owned(), hello.clone());
        let (trying, sharing) = (link.clone(), shared.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let opened = webtransport::Transport::open(&url, &hello).await;
            // Let go of meanwhile (the page moved on): nothing more to open.
            if matches!(sharing.borrow().status, Status::Closed(_)) {
                if let Ok(transport) = opened {
                    transport.close();
                }
                return;
            }
            match opened {
                Ok(transport) => {
                    let deliver: Rc<dyn Fn(Wire<'_>)> = {
                        let (link, shared) = (trying.clone(), sharing.clone());
                        Rc::new(move |wire: Wire<'_>| {
                            if let Wire::Close(_) = wire
                                && matches!(shared.borrow().status, Status::Closed(_))
                            {
                                return;
                            }
                            happen(id, &link, &shared, wire)
                        })
                    };
                    transport.start(deliver, || page_time().unwrap_or_default());
                    web_sys::console::info_1(&"integra: playing over WebTransport".into());
                    sharing.borrow_mut().acknowledging = true;
                    *trying.borrow_mut() = Link::Transport(transport);
                    happen(id, &trying, &sharing, Wire::Open);
                }
                Err(why) => {
                    web_sys::console::info_1(&format!("integra: {why}; playing over the WebSocket").into());
                    webtransport::failed();
                    if let Err(error) = open_socket(id, &url, hello_bytes, &trying, &sharing) {
                        happen(id, &trying, &sharing, Wire::Close(&error));
                    }
                }
            }
        });
        Ok(Connection { link, shared })
    }

    /// Nothing to do in a browser: what the connection did was delivered as it happened.
    pub fn settle(&self) {}

    pub fn send(&self, message: &ClientMsg<C>) {
        let link = self.link.borrow();
        let sent = journal::tap("sent", || match &*link {
            Link::Trying => SKIPPED,
            Link::Socket { socket, .. } => {
                if self.shared.borrow().status != Status::Open || socket.ready_state() != WebSocket::OPEN {
                    return SKIPPED;
                }
                let bytes = encode(message);
                // Old inputs cannot be replaced without changing their tick/action semantics: a
                // link that cannot carry a hold's worth of them ends (`MAX_UNSENT`).
                if socket.buffered_amount() as usize + bytes.len() > MAX_UNSENT
                    || socket.send_with_u8_array(&bytes).is_err()
                {
                    return REFUSED;
                }
                SENT
            }
            Link::Transport(transport) => {
                if self.shared.borrow().status != Status::Open {
                    return SKIPPED;
                }
                // Commands as datagrams, each with those before it; the rest in order.
                match message {
                    ClientMsg::Input { epoch, seq, command } => transport.input(*epoch, *seq, command.clone()),
                    message => transport.send(&encode(message)),
                }
                SENT
            }
        });
        if sent == REFUSED {
            self.shared.borrow_mut().close("connection cannot keep up with inputs".into());
            link.close();
        }
    }

    /// The server has applied this client's commands of `epoch` up to `seq` (`StateMsg::ack`):
    /// over WebTransport they go in no more datagrams (each carries those it has not).
    pub fn acknowledged(&self, epoch: u8, seq: u32) {
        if let Link::Transport(transport) = &*self.link.borrow() {
            transport.acknowledged(epoch, seq);
        }
    }

    /// Say `text` (chat) to `to`. False if the connection is not open, or too backed up to take
    /// words now: unlike a stalled input, unsaid words are no reason to close the connection.
    pub fn say(&self, to: Audience, text: String) -> bool {
        let link = self.link.borrow();
        journal::tap("said", || match &*link {
            Link::Socket { socket, .. } => {
                if self.shared.borrow().status != Status::Open
                    || socket.ready_state() != WebSocket::OPEN
                    || socket.buffered_amount() > 4096
                {
                    return false;
                }
                socket.send_with_u8_array(&encode(&ClientMsg::<C>::Say { to, text })).is_ok()
            }
            Link::Transport(_) if self.shared.borrow().status == Status::Open => {
                link.send(&encode(&ClientMsg::<C>::Say { to, text }))
            }
            _ => false,
        })
    }

    /// Measure the round trip: the server echoes the page clock at the moment of sending.
    pub fn ping(&self) {
        if let Some(client_time) = page_time() {
            self.send(&ClientMsg::Ping { client_time });
        }
    }

    /// Everything received since the last call, in arrival order, with how each arrived.
    pub fn drain(&self) -> Vec<(ServerMsg, Arrival)> {
        self.shared.borrow_mut().drain()
    }

    pub fn status(&self) -> Status {
        self.shared.borrow().status.clone()
    }

    /// The last measured round trip to the server.
    pub fn rtt_ms(&self) -> Option<f64> {
        self.shared.borrow().rtt_ms
    }

    /// How long the server held the last ping answered (`ServerMsg::Pong`'s `held_ms`).
    pub fn pong_held_ms(&self) -> Option<f64> {
        self.shared.borrow().pong_held_ms
    }

    /// Bytes received on the wire since the connection opened.
    pub fn received(&self) -> u64 {
        self.shared.borrow().received
    }
}

/// Headless: ms since the client first read this clock, never journaled, for timing what its work
/// costs.
#[cfg(not(target_arch = "wasm32"))]
pub fn wall_ms() -> f64 {
    static OPENED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    OPENED.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_closed_connections_keep_queued_messages_and_ignore_late_readers() {
        let mut shared = Shared::new();
        shared.deliver(Wire::Open);
        let bytes = encode(&ServerMsg::Tools { catalog: "queued before closing".into() });
        shared.deliver(Wire::Message { at: 1.0, bytes: &bytes });
        shared.deliver(Wire::Close("first reason"));
        let received = shared.received;
        shared.deliver(Wire::Open);
        shared.deliver(Wire::Message { at: 2.0, bytes: &bytes });
        let pong = encode(&ServerMsg::Pong { client_time: 0.0, held_ms: 0.0 });
        shared.deliver(Wire::Message { at: 3.0, bytes: &pong });
        shared.deliver(Wire::Close("late reason"));
        assert_eq!(shared.status, Status::Closed("first reason".into()));
        assert_eq!(shared.received, received);
        assert_eq!(shared.rtt_ms, None);
        let queued = shared.drain();
        assert_eq!(queued.len(), 1, "messages accepted before closing still reach the screen");
        assert!(matches!(&queued[0].0, ServerMsg::Tools { catalog } if catalog == "queued before closing"));
    }

    #[test]
    fn a_resync_is_the_same_bytes_whatever_the_game_commands() {
        assert_eq!(encode(&ClientMsg::<()>::Resync), encode(&ClientMsg::<[f32; 4]>::Resync));
        assert_eq!(encode(&ClientMsg::<()>::Resync), encode(&ClientMsg::<(u8, String)>::Resync));
    }
}

#[cfg(target_arch = "wasm32")]
impl<C> Drop for Connection<C> {
    fn drop(&mut self) {
        // The status first: what the link says as it closes is no longer heard.
        self.shared.borrow_mut().close("closed".into());
        let link = std::mem::replace(&mut *self.link.borrow_mut(), Link::Trying);
        match link {
            // The handlers die with this struct: detach them first, or the socket's close event
            // would call a dropped closure.
            Link::Socket { socket, _handlers } => {
                socket.set_onopen(None);
                socket.set_onmessage(None);
                socket.set_onclose(None);
                let _ = socket.close();
            }
            Link::Transport(transport) => transport.close(),
            Link::Trying => {}
        }
    }
}

/// The page's own clock, in ms, never journaled: for timing what the client's work costs, never
/// for what it does.
#[cfg(target_arch = "wasm32")]
pub fn wall_ms() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
}

/// The page clock, in ms: the same clock as animation frame timestamps.
#[cfg(target_arch = "wasm32")]
pub fn page_time() -> Option<f64> {
    journal::tap("clock", || web_sys::window().and_then(|w| w.performance()).map(|p| p.now()))
}

/// `ws://<this page's host>/ws` (or `wss://` on https pages).
#[cfg(target_arch = "wasm32")]
pub fn server_url() -> Result<String, String> {
    let location = web_sys::window().ok_or("no window")?.location();
    let protocol = location.protocol().map_err(|_| "no location")?;
    let host = location.host().map_err(|_| "no location")?;
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    Ok(format!("{scheme}://{host}/ws"))
}
