//! What a session's messages travel on: a WebSocket, or WebTransport (`webtransport`).
//!
//! The session and its writer speak [`Frame`]s out and [`Incoming`] in, whatever carries them. A
//! WebSocket carries every frame in order on one TCP connection (a probe is a WebSocket ping,
//! which a browser answers by itself). WebTransport carries messages and content in order on one
//! bidirectional stream, each state on its own (a datagram, or a unidirectional stream when it is
//! larger than a datagram may be), and the client's inputs and acknowledgements as datagrams; its
//! round trip is QUIC's own.

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket};
use futures_util::stream::{SplitSink, SplitStream};

use super::*;

/// Something the writer sends.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Frame {
    /// A message the states after it may depend on (content, a move, a rate, an answer): in
    /// order with every other, and before the states written after it.
    Message(Vec<u8>),
    /// A message nothing after it waits for (a ping's answer): in order with the other messages,
    /// but the states after it need not wait for it.
    Reply(Vec<u8>),
    /// The state numbered `id` (`StateUpdate::id`). `ordered`: in order with the messages (the
    /// client has not acknowledged a state written after the last message yet). A WebSocket
    /// sends every state in order.
    State { bytes: Vec<u8>, id: u64, ordered: bool },
    /// A link probe numbered so (a WebSocket ping); a transport that measures its own round
    /// trip (QUIC) sends nothing.
    Probe(u64),
}

impl Frame {
    /// Its bytes on the wire, about.
    pub(crate) fn len(&self) -> usize {
        match self {
            Frame::Message(bytes) | Frame::Reply(bytes) | Frame::State { bytes, .. } => bytes.len(),
            Frame::Probe(_) => 8,
        }
    }
}

/// Something that came off a session's transport.
#[derive(Debug)]
pub(crate) enum Incoming {
    /// A client message; `datagram`: it came as a datagram (may have been lost or overtaken).
    Message { bytes: Bytes, datagram: bool },
    /// The answer to a probe ([`Frame::Probe`]), its payload.
    Pong(Vec<u8>),
    /// The transport says the link still holds (QUIC, every [`PROBE`]), and its round trip.
    Alive(Duration),
    /// Something to ignore (a ping the transport answers by itself, text).
    Other,
    /// The link ended: how, for the log.
    Gone(String),
}

/// A WebSocket's sending half, taking [`Frame`]s.
pub(crate) fn socket_sink(sink: SplitSink<WebSocket, Message>) -> impl Sink<Frame> + Unpin + Send {
    sink.with(|frame: Frame| {
        futures_util::future::ready(Ok::<_, axum::Error>(match frame {
            Frame::Message(bytes) | Frame::Reply(bytes) | Frame::State { bytes, .. } => Message::Binary(bytes.into()),
            Frame::Probe(number) => Message::Ping(number.to_le_bytes().to_vec().into()),
        }))
    })
}

/// A WebSocket's receiving half, as [`Incoming`]: its end is [`Incoming::Gone`] too.
pub(crate) fn socket_stream(stream: SplitStream<WebSocket>) -> impl futures_util::Stream<Item = Incoming> + Unpin + Send {
    stream
        .map(Some)
        .chain(futures_util::stream::once(futures_util::future::ready(None)))
        .map(|message| match message {
            Some(Ok(Message::Binary(bytes))) => Incoming::Message { bytes, datagram: false },
            Some(Ok(Message::Pong(payload))) => Incoming::Pong(payload.to_vec()),
            Some(Ok(Message::Close(Some(frame)))) => Incoming::Gone(format!("closed by the client ({})", frame.code)),
            Some(Ok(Message::Close(None))) => Incoming::Gone("closed by the client".to_owned()),
            Some(Ok(_)) => Incoming::Other,
            Some(Err(error)) => Incoming::Gone(format!("the link failed: {error}")),
            None => Incoming::Gone("the link ended without a close (a dropped connection)".to_owned()),
        })
}
