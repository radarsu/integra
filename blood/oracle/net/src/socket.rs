//! WebSockets as the engine's server and headless client have them: `axum`'s and
//! `tokio-tungstenite`'s.

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocketUpgrade};
use axum::routing::any;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::tungstenite::Message as Said;
use tokio_tungstenite::tungstenite::protocol::CloseFrame as SaidClose;
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};

use crate::{Failure, ensure, sample};

/// A server that says back what it is told, on `/ws`; told `close`, it closes.
pub async fn server() -> Result<u16, Failure> {
    let echo = |upgrade: WebSocketUpgrade| async move {
        upgrade.on_upgrade(|mut socket| async move {
            while let Some(Ok(message)) = socket.recv().await {
                let sent = match message {
                    Message::Binary(bytes) if &bytes[..] == b"close" => {
                        let frame = CloseFrame { code: 4001, reason: "as asked".into() };
                        let _ = socket.send(Message::Close(Some(frame))).await;
                        return;
                    }
                    Message::Binary(bytes) => socket.send(Message::Binary(bytes)).await,
                    _ => Ok(()),
                };
                if sent.is_err() {
                    return;
                }
            }
        })
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let app = Router::new().route("/ws", any(echo));
    let listener = axum::serve::ListenerExt::tap_io(listener, |stream| {
        let _ = stream.set_nodelay(true);
    });
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(port)
}

/// A client of the echo server at `port`, which takes messages of up to 256 KiB.
pub async fn client(port: u16) -> Result<(), Failure> {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let (mut socket, _) = connect_async(&url).await?;
    for (i, length) in [0, 1, 125, 126, 65_535, 65_536, 200_000].into_iter().enumerate() {
        socket.send(Said::Binary(sample(length, i).into())).await?;
        match socket.next().await {
            Some(Ok(Said::Binary(back))) => ensure(back == sample(length, i), "an echo is another message")?,
            other => return Err(format!("{length} bytes were answered by {other:?}").into()),
        }
    }
    // A message in three frames, a ping between them.
    let whole = sample(3000, 9);
    let piece = |at: usize, code, last| Said::Frame(Frame::message(whole[at..at + 1000].to_vec(), code, last));
    socket.send(piece(0, OpCode::Data(Data::Binary), false)).await?;
    socket.send(piece(1000, OpCode::Data(Data::Continue), false)).await?;
    socket.send(Said::Ping(b"there?".to_vec().into())).await?;
    socket.send(piece(2000, OpCode::Data(Data::Continue), true)).await?;
    let mut is_ponged = false;
    loop {
        match socket.next().await {
            Some(Ok(Said::Pong(back))) => is_ponged = &back[..] == b"there?",
            Some(Ok(Said::Ping(_))) => {}
            Some(Ok(Said::Binary(back))) => {
                ensure(is_ponged, "the ping was not answered first")?;
                break ensure(back == whole, "a message in pieces came back another")?;
            }
            other => return Err(format!("a message in pieces was answered by {other:?}").into()),
        }
    }
    socket.close(Some(SaidClose { code: 4000.into(), reason: "done".into() })).await?;
    match socket.next().await {
        Some(Ok(Said::Close(Some(frame)))) => ensure(u16::from(frame.code) == 4000, "the close came back another")?,
        other => return Err(format!("the close was answered by {other:?}").into()),
    }

    let (mut socket, _) = connect_async(&url).await?;
    socket.send(Said::Binary(vec![0; 300_000].into())).await?;
    match socket.next().await {
        Some(Ok(Said::Close(Some(frame)))) => ensure(u16::from(frame.code) == 1009, "too long is not said to be")?,
        other => return Err(format!("300000 bytes were answered by {other:?}").into()),
    }
    let (mut socket, _) = connect_async(&url).await?;
    socket.send(Said::Binary(b"close".to_vec().into())).await?;
    match socket.next().await {
        Some(Ok(Said::Close(Some(frame)))) => {
            ensure(u16::from(frame.code) == 4001 && frame.reason == "as asked", "the server's close is another")?
        }
        other => return Err(format!("asked to close, it said {other:?}").into()),
    }
    match connect_async(format!("ws://127.0.0.1:{port}/nowhere")).await {
        Err(Error::Http(answer)) => ensure(answer.status() == 404, "another path is not 404"),
        other => Err(format!("another path was answered by {:?}", other.map(|_| ())).into()),
    }
}
