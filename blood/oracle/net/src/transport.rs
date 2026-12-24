//! WebTransport as the engine's server and headless client have it: `wtransport`, on `quinn`.

use std::time::Duration;

use tokio::time::timeout;
use wtransport::error::ConnectingError;
use wtransport::tls::{Sha256Digest, Sha256DigestFmt};
use wtransport::{ClientConfig, Connection, Endpoint, Identity, RecvStream, SendStream, ServerConfig, VarInt};

use crate::{Failure, ensure, sample};

/// How a message is told from the next on a stream: its length first.
pub async fn say(stream: &mut SendStream, message: &[u8]) -> Result<(), Failure> {
    let mut framed = (message.len() as u32).to_le_bytes().to_vec();
    framed.extend_from_slice(message);
    Ok(stream.write_all(&framed).await?)
}

pub async fn hear(stream: &mut RecvStream) -> Result<Vec<u8>, Failure> {
    let mut length = [0; 4];
    stream.read_exact(&mut length).await?;
    let mut message = vec![0; u32::from_le_bytes(length) as usize];
    stream.read_exact(&mut message).await?;
    Ok(message)
}

async fn read_all(mut stream: RecvStream) -> Result<Vec<u8>, Failure> {
    let (mut all, mut buffer) = (Vec::new(), vec![0; 65_536]);
    while let Some(n) = stream.read(&mut buffer).await? {
        all.extend_from_slice(&buffer[..n]);
    }
    Ok(all)
}

/// A server that says back what it is told, on `/wt`: a message on the client's stream there, a
/// datagram as a datagram, a stream of its own on another. Told `close`, it closes.
pub async fn server() -> Result<(u16, String), Failure> {
    let identity = Identity::self_signed(["localhost", "127.0.0.1"])?;
    let hash = identity.certificate_chain().as_slice()[0].hash().fmt(Sha256DigestFmt::DottedHex).replace(':', "");
    let config = ServerConfig::builder()
        .with_bind_address("127.0.0.1:0".parse()?)
        .with_identity(identity)
        .max_idle_timeout(Some(Duration::from_secs(60)))?
        .build();
    let endpoint = Endpoint::server(config)?;
    let port = endpoint.local_addr()?.port();
    tokio::spawn(async move {
        loop {
            let incoming = endpoint.accept().await;
            tokio::spawn(async move {
                let Ok(request) = incoming.await else { return };
                if request.path() != "/wt" {
                    return request.not_found().await;
                }
                let Ok(connection) = request.accept().await else { return };
                if let Err(why) = echo(connection).await {
                    eprintln!("oracle-net: a WebTransport session: {why}");
                }
            });
        }
    });
    Ok((port, hash))
}

async fn echo(connection: Connection) -> Result<(), Failure> {
    let (mut send, mut recv) = connection.accept_bi().await?;
    let datagrams = async {
        while let Ok(datagram) = connection.receive_datagram().await {
            let _ = connection.send_datagram(datagram.payload());
        }
    };
    let alone = async {
        while let Ok(stream) = connection.accept_uni().await {
            let Ok(all) = read_all(stream).await else { continue };
            let Ok(opening) = connection.open_uni().await else { return };
            let Ok(mut back) = opening.await else { return };
            let _ = back.write_all(&all).await;
            let _ = back.finish().await;
        }
    };
    let stream = async {
        while let Ok(message) = hear(&mut recv).await {
            if message == b"close" {
                connection.close(VarInt::from_u32(4001), b"as asked");
                return;
            }
            if say(&mut send, &message).await.is_err() {
                return;
            }
        }
    };
    tokio::join!(datagrams, alone, stream);
    Ok(())
}

pub fn endpoint(hash: &str) -> Result<Endpoint<wtransport::endpoint::endpoint_side::Client>, Failure> {
    let bytes: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&hash[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>()?;
    let config = ClientConfig::builder()
        .with_bind_address("127.0.0.1:0".parse()?)
        .with_server_certificate_hashes([Sha256Digest::new(bytes.try_into().map_err(|_| "a hash of another length")?)])
        .build();
    Ok(Endpoint::client(config)?)
}

/// A client of the echo server at `port`. On a `lossy` way there datagrams may be missing, and
/// nothing else.
pub async fn client(port: u16, hash: &str, lossy: bool) -> Result<(), Failure> {
    let endpoint = endpoint(hash)?;
    let connection = endpoint.connect(format!("https://127.0.0.1:{port}/wt")).await?;
    let (mut send, mut recv) = connection.open_bi().await?.await?;
    for (i, length) in [0, 1, 1000, 70_000, 200_000].into_iter().enumerate() {
        say(&mut send, &sample(length, i)).await?;
        let back = timeout(Duration::from_secs(20), hear(&mut recv)).await.map_err(|_| "no echo on the stream")??;
        ensure(back == sample(length, i), "an echo is another message")?;
    }
    let most = connection.max_datagram_size().ok_or("no datagrams")?;
    ensure(most >= 1100, &format!("datagrams of at most {most} bytes"))?;
    let mut back = 0;
    for i in 0..100 {
        connection.send_datagram(sample(1 + i * 11, i))?;
        let wait = Duration::from_millis(if lossy { 200 } else { 5000 });
        if let Ok(datagram) = timeout(wait, connection.receive_datagram()).await {
            let payload = datagram?.payload();
            // Late ones are of another turn; each is still one of those sent.
            let turn = (payload.len() - 1) / 11;
            ensure(payload == sample(1 + turn * 11, turn), "a datagram came back another")?;
            back += 1;
        }
    }
    ensure(back >= if lossy { 40 } else { 100 }, &format!("{back} of 100 datagrams came back"))?;
    // What is said alone comes back as a datagram where it fits and alone where not.
    let mut alone = connection.open_uni().await?.await?;
    alone.write_all(&sample(50_000, 5)).await?;
    alone.finish().await?;
    let stream = timeout(Duration::from_secs(20), connection.accept_uni()).await.map_err(|_| "no stream came back")??;
    ensure(read_all(stream).await? == sample(50_000, 5), "a stream came back another")?;
    say(&mut send, b"close").await?;
    let closed = timeout(Duration::from_secs(20), connection.closed()).await.map_err(|_| "asked to close, it did not")?;
    let text = closed.to_string();
    ensure(text.contains("4001") && text.contains("as asked"), &format!("closed with {text}"))?;

    match endpoint.connect(format!("https://127.0.0.1:{port}/nowhere")).await {
        Err(ConnectingError::SessionRejected) => Ok(()),
        other => Err(format!("another path was answered by {:?}", other.map(|_| ())).into()),
    }
}
