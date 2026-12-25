//! WebTransport: the game over QUIC (HTTP/3), on UDP beside the HTTP server, for browsers that
//! have it (the page falls back to the WebSocket otherwise).
//!
//! A client opens a session at [`PATH`] and one bidirectional stream, on which it says `Hello`
//! and the server says everything that must arrive in order (content, `Welcome`, moves, rates,
//! answers), each message framed by its length (`integra_protocol::framing`). Each state goes on
//! its own: a datagram when it fits in one, else a unidirectional stream of its own, which is
//! reset when a newer state is written before it was delivered, so a lost packet delays only
//! the state it was part of and never the ones after it (the stream is opened and written beside
//! the writer, which never waits for the client's stream credit). The states that follow a message go on
//! the bidirectional stream behind it until the client acknowledges one of them (`writer`), and
//! deltas reference what the client acknowledged (`Baseline::Acknowledged`). The client sends its
//! inputs and acknowledgements as datagrams, everything else on its stream.
//!
//! The server's identity is a real certificate and key (`--webtransport-cert`,
//! `--webtransport-key`), or, for development, a self-signed one made at start-up, valid for
//! [`SELF_SIGNED_DAYS`] (browsers take a certificate by its hash, `serverCertificateHashes`, only
//! if it is valid for at most two weeks) and made again every [`RENEW_SELF_SIGNED`]. The page asks
//! for what it needs at `GET /webtransport` ([`Offer`]): the port and path, and the hashes of a
//! self-signed certificate.
//!
//! A simulated link (`--sim-*`) holds each frame as it goes: the messages on their stream in
//! order, as on TCP (the writer's schedule, each lost packet a QUIC probe timeout); each state on
//! its own, lost with a packet as a datagram, or sent again a probe timeout later on a stream
//! ([`alone`](super::alone)), a state behind the messages on their stream likewise but in order; the
//! client's datagrams as the server's.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::RwLock;

use axum::body::Bytes;
use futures_util::stream::{select, unfold};
use integra_protocol::framing::{self, Frames};
use wtransport::config::QuicTransportConfig;
use wtransport::endpoint::endpoint_side::Server;
use wtransport::{Connection, Endpoint, Identity, RecvStream, SendStream, ServerConfig, VarInt};

use super::*;

/// Where a session is opened.
pub const PATH: &str = "/wt";
/// How long a self-signed certificate is valid, in days: browsers refuse one valid for longer
/// than two weeks when they take it by its hash.
pub const SELF_SIGNED_DAYS: u32 = 13;
/// How often a self-signed certificate is made again, well before it expires.
pub const RENEW_SELF_SIGNED: Duration = Duration::from_secs(7 * 24 * 3600);
/// How long a QUIC connection may hear nothing before it is closed (the link is gone), and how
/// often a silent one is kept alive.
const IDLE_TIMEOUT: Duration = IDLE;
const KEEP_ALIVE: Duration = PROBE;
/// The round trip QUIC takes a link to have before it has measured one, as the handshake goes:
/// a packet lost before the first sample is sent again after about three of these. The default,
/// the spec's 333 ms, is for paths across the world; a player is nearly always nearer, and one
/// that is not has its round trip measured within the handshake anyway.
const INITIAL_RTT: Duration = Duration::from_millis(100);
/// How many bytes of states sent as datagrams may wait for the link (its congestion window)
/// before the oldest are dropped for newer ones: a few dozen states. The default (1 MiB) would
/// queue a congested link's states for seconds, each stale by the time it went and each going
/// before the newest; the client wants only the newest, and acknowledges what it decoded.
const DATAGRAM_SEND_BUFFER: usize = 64 * 1024;
/// Frames waiting to be written on a session's stream, past which its writer waits.
const QUEUED_MESSAGES: usize = 64;
/// How many bytes of a client's datagrams may wait for its session, past which the oldest are dropped (its stream waits:
/// flow control). A command comes again until it is acknowledged, so the newest are worth the most.
const DATAGRAM_RECEIVE_BUFFER: usize = 64 * 1024;

/// Tests send every state on a stream of its own, to try that path with small states.
#[cfg(test)]
pub(crate) static DATAGRAMS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether states that fit in a datagram go as one.
fn datagrams() -> bool {
    #[cfg(test)]
    return DATAGRAMS.load(Ordering::Relaxed);
    #[cfg(not(test))]
    true
}

/// How the WebTransport endpoint is set up (`--webtransport-*`).
#[derive(Clone, Debug)]
pub struct Options {
    /// Where it listens (UDP).
    pub addr: SocketAddr,
    /// A real certificate chain and its key (PEM files); none: a self-signed one.
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
}

/// What a page needs to open a session ([`offer`], `GET /webtransport`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct Offer {
    /// The UDP port, on the page's own host.
    pub port: u16,
    pub path: &'static str,
    /// The SHA-256 hashes (hex) of the self-signed certificate, for `serverCertificateHashes`;
    /// empty with a real certificate, which the browser checks as any other.
    pub hashes: Vec<String>,
}

/// The endpoint and what a page is told about it.
pub(crate) struct Listening {
    pub(crate) endpoint: Endpoint<Server>,
    pub(crate) offer: Arc<RwLock<Offer>>,
    self_signed: bool,
    addr: SocketAddr,
}

/// A self-signed identity for this machine, valid from now for [`SELF_SIGNED_DAYS`].
fn self_signed() -> Result<Identity, String> {
    Identity::self_signed_builder()
        .subject_alt_names(["localhost", "127.0.0.1", "::1"])
        .from_now_utc()
        .validity_days(SELF_SIGNED_DAYS)
        .build()
        .map_err(|e| format!("a self-signed certificate: {e}"))
}

fn hex(identity: &Identity) -> Vec<String> {
    identity
        .certificate_chain()
        .as_slice()
        .iter()
        .map(|c| c.hash().as_ref().iter().map(|b| format!("{b:02x}")).collect())
        .collect()
}

/// The endpoint's configuration: QUIC's defaults (Cubic, MTU discovery) but for the first round
/// trip ([`INITIAL_RTT`]) and the datagrams it holds ([`DATAGRAM_SEND_BUFFER`], [`DATAGRAM_RECEIVE_BUFFER`]).
fn config(addr: SocketAddr, identity: Identity) -> Result<ServerConfig, String> {
    let mut transport = QuicTransportConfig::default();
    transport
        .initial_rtt(INITIAL_RTT)
        .datagram_send_buffer_size(DATAGRAM_SEND_BUFFER)
        .datagram_receive_buffer_size(Some(DATAGRAM_RECEIVE_BUFFER));
    Ok(ServerConfig::builder()
        .with_bind_address(addr)
        .with_custom_transport(identity, transport)
        .max_idle_timeout(Some(IDLE_TIMEOUT))
        .map_err(|e| format!("--webtransport: {e}"))?
        .keep_alive_interval(Some(KEEP_ALIVE))
        .build())
}

/// Open the endpoint.
pub(crate) async fn listen(options: &Options) -> Result<Listening, String> {
    let (identity, self_signed) = match (&options.cert, &options.key) {
        (Some(cert), Some(key)) => {
            let identity = Identity::load_pemfiles(cert, key)
                .await
                .map_err(|e| format!("--webtransport-cert {}: {e}", cert.display()))?;
            (identity, false)
        }
        (None, None) => (self_signed()?, true),
        _ => return Err("--webtransport-cert and --webtransport-key go together".into()),
    };
    let hashes = if self_signed { hex(&identity) } else { Vec::new() };
    let endpoint = Endpoint::server(config(options.addr, identity)?)
        .map_err(|e| format!("WebTransport on UDP {}: {e}", options.addr))?;
    let port = endpoint.local_addr().map_err(|e| e.to_string())?.port();
    let offer = Arc::new(RwLock::new(Offer { port, path: PATH, hashes }));
    Ok(Listening { endpoint, offer, self_signed, addr: options.addr })
}

/// `GET /webtransport`: what the page needs to open a session ([`Offer`]).
pub(crate) async fn offer(offer: Arc<RwLock<Offer>>) -> axum::Json<Offer> {
    axum::Json(offer.read().unwrap().clone())
}

/// Take sessions until the endpoint is dropped (the task aborted), each a game session like a
/// WebSocket's; a self-signed certificate is made again every [`RENEW_SELF_SIGNED`].
pub(crate) async fn serve<G: Hosting>(listening: Listening, state: AppState<G::Command>) {
    let Listening { endpoint, offer, self_signed: renew, addr } = listening;
    let mut renewal = interval_at(Instant::now() + RENEW_SELF_SIGNED, RENEW_SELF_SIGNED);
    loop {
        let incoming = tokio::select! {
            incoming = endpoint.accept() => incoming,
            _ = renewal.tick(), if renew => {
                // Connections open keep the certificate they were made with.
                match self_signed().and_then(|identity| {
                    let hashes = hex(&identity);
                    let config = config(addr, identity)?;
                    endpoint.reload_config(config, false).map_err(|e| e.to_string())?;
                    Ok(hashes)
                }) {
                    Ok(hashes) => offer.write().unwrap().hashes = hashes,
                    Err(why) => eprintln!("integra-server: WebTransport kept its certificate: {why}"),
                }
                continue;
            }
        };
        let state = state.clone();
        tokio::spawn(async move {
            let Ok(Ok(request)) = timeout(HANDSHAKE, incoming).await else { return };
            if request.path() != PATH {
                request.not_found().await;
                return;
            }
            let ip = request.remote_address().ip();
            let Some(slot) = state.guard.connect(ip) else {
                request.too_many_requests().await;
                return;
            };
            let Ok(connection) = request.accept().await else { return };
            // The client's stream, which it opens with its `Hello`.
            let Ok(Ok((send, recv))) = timeout(HANDSHAKE, connection.accept_bi()).await else { return };
            let link = state.game.link;
            let seed = connection.stable_id() as u64;
            let sink = outlet(connection.clone(), send, link, seed);
            let stream = inlet(connection.clone(), recv);
            session::<G>(sink, stream, ip, None, state, Some(connection)).await;
            drop(slot);
        });
    }
}

/// What a datagram carries to the session `session`: HTTP/3 puts the id of its session, over four, before it (RFC 9297).
fn payload(datagram: Bytes, session: u64) -> Option<Bytes> {
    let first = *datagram.first()?;
    let length = 1 << (first >> 6);
    let id = datagram.get(1..length)?.iter().fold(u64::from(first & 0x3f), |id, byte| id << 8 | u64::from(*byte));
    (id == session / 4).then(|| datagram.slice(length..))
}

/// The client's datagrams, taken from QUIC itself rather than from `wtransport`'s task: that one builds its whole wait anew
/// for each, and hands it on through a queue. It takes the first and then waits for somebody to ask for it, which
/// nobody does: that one is lost, as a network may lose any (commands come again until they are acknowledged).
async fn datagram(connection: Connection) -> Option<(Incoming, Connection)> {
    loop {
        let datagram = connection.quic_connection().read_datagram().await.ok()?;
        if let Some(bytes) = payload(datagram, connection.session_id().into_u64()) {
            return Some((Incoming::Message { bytes, datagram: true }, connection));
        }
    }
}

/// The messages of the client's stream, and how it ended.
struct Said {
    recv: RecvStream,
    frames: Frames,
    buffer: Vec<u8>,
}

impl Said {
    async fn next(&mut self) -> Incoming {
        loop {
            match self.frames.message() {
                Ok(Some(bytes)) => return Incoming::Message { bytes: bytes.into(), datagram: false },
                Ok(None) => {}
                Err(error) => return Incoming::Gone(format!("the client's stream is garbled: {error}")),
            }
            match self.recv.read(&mut self.buffer).await {
                Ok(Some(read)) => self.frames.push(&self.buffer[..read]),
                Ok(None) => return Incoming::Gone("the client ended its stream".into()),
                Err(error) => return Incoming::Gone(format!("the stream failed: {error}")),
            }
        }
    }
}

/// What the client says, as [`Incoming`]: the messages on its stream, its datagrams, every
/// [`PROBE`] that the connection holds (with QUIC's round trip), and how it ended. All of it is waited for by the
/// session's own task: a task for each, and a queue between, would be woken for every datagram.
fn inlet(connection: Connection, recv: RecvStream) -> impl Stream<Item = Incoming> + Unpin + Send {
    let said = Said { recv, frames: Frames::new(MAX_HELLO_MESSAGE), buffer: vec![0; 4096] };
    let said = unfold(said, |mut said| async move { Some((said.next().await, said)) });
    let datagrams = unfold(connection.clone(), datagram);
    let ticks = interval_at(Instant::now() + PROBE, PROBE);
    let alive = unfold((ticks, connection), |(mut ticks, connection)| async move {
        let incoming = tokio::select! {
            _ = ticks.tick() => Incoming::Alive(connection.rtt()),
            closed = connection.closed() => Incoming::Gone(format!("the connection closed: {closed}")),
        };
        Some((incoming, (ticks, connection)))
    });
    Box::pin(select(datagrams, select(said, alive)))
}

/// What became of the states written on their own: how far they got ([`Newest`]), and the stream
/// of the newest written, if it went on one (reset when a newer one is written: it is of no use
/// any more).
#[derive(Default)]
struct Alone {
    newest: watch::Sender<Newest>,
    stream: Mutex<Option<SendStream>>,
}

#[derive(Clone, Copy, Default)]
struct Newest {
    /// The newest state handed on to be written: an older one still waiting for a stream of its
    /// own gives up.
    handed: u64,
    /// The newest state written: an older one still being written gives up.
    written: u64,
}

impl Alone {
    /// State `id` is to be written now: false if a newer one was already.
    fn hand(&self, id: u64) -> bool {
        self.newest.send_if_modified(|newest| {
            let newer = newest.handed < id;
            if newer {
                newest.handed = id;
            }
            newer
        })
    }

    /// State `id` went, on `stream` if it went on one: the stream of the newest before it is
    /// reset, or `id`'s own if a newer one went first.
    fn went(&self, id: u64, stream: Option<SendStream>) {
        let mut newest = self.stream.lock().unwrap();
        let useless = if self.newest.borrow().written > id {
            stream
        } else {
            self.newest.send_modify(|newest| newest.written = id);
            std::mem::replace(&mut *newest, stream)
        };
        if let Some(mut useless) = useless {
            let _ = useless.reset(VarInt::from_u32(0));
        }
    }

    /// Resolves once the state `past` says got furthest is newer than `id`.
    async fn overtaken(&self, id: u64, past: fn(&Newest) -> u64) {
        let _ = self.newest.subscribe().wait_for(|newest| past(newest) > id).await;
    }
}

/// The session's sending side: frames to the writer task of its stream, states each on its own.
struct Out {
    connection: Connection,
    /// To the task writing the stream: each frame, and when it is due past a simulated link.
    messages: mpsc::Sender<(Option<Instant>, Vec<u8>)>,
    /// The simulated link a state on its own takes its chances on (QUIC's: a lost packet costs a
    /// probe timeout).
    link: integra_protocol::link::Schedule<Instant>,
    alone: Arc<Alone>,
}

impl Out {
    async fn send(&mut self, frame: Frame) -> Result<(), ()> {
        match frame {
            // Held already by the writer's schedule.
            Frame::Message(bytes) | Frame::Reply(bytes) => {
                self.messages.send((None, framing::frame(&bytes))).await.map_err(|_| ())
            }
            // Behind the messages, in order: a lost packet holds it (and what follows) up.
            Frame::State { bytes, ordered: true, .. } => {
                let due = match alone(&mut self.link, bytes.len(), false) {
                    Fate::At(due) => Some(due),
                    _ => None,
                };
                self.messages.send((due, framing::frame(&bytes))).await.map_err(|_| ())
            }
            // Never waited for: a stream of its own is opened and written by a task of its own.
            Frame::State { bytes, id, ordered: false } => {
                let datagram = datagrams() && self.connection.max_datagram_size().is_some_and(|max| bytes.len() <= max);
                match alone(&mut self.link, bytes.len(), datagram) {
                    Fate::Lost => {}
                    Fate::Now => deliver(&self.connection, &self.alone, id, bytes, datagram),
                    Fate::At(due) => {
                        let (connection, alone) = (self.connection.clone(), self.alone.clone());
                        tokio::spawn(async move {
                            sleep_until(due).await;
                            deliver(&connection, &alone, id, bytes, datagram);
                        });
                    }
                }
                Ok(())
            }
            // QUIC measures the round trip, and keeps the connection alive.
            Frame::Probe(_) => Ok(()),
        }
    }
}

/// Write state `id` on its own, unless a newer one was already: a datagram there and then, else a
/// stream of its own, opened and written by a task of its own ([`stream`]), so that a client out
/// of stream credit, or a stream short of flow control, holds up nothing else the writer writes.
fn deliver(connection: &Connection, alone: &Arc<Alone>, id: u64, bytes: Vec<u8>, datagram: bool) {
    if !alone.hand(id) {
        return;
    }
    if datagram && connection.send_datagram(&bytes).is_ok() {
        alone.went(id, None);
        return;
    }
    tokio::spawn(stream(connection.clone(), alone.clone(), id, bytes));
}

/// Write state `id` on a stream of its own, unless it is of no use first: while it waits for the
/// stream (the client's credit), once a newer state is handed on; while it is written, once a
/// newer one went (its stream is then reset, and the client drops a state it did not read whole).
/// A connection that fails ends the session through its reader.
async fn stream(connection: Connection, alone: Arc<Alone>, id: u64, bytes: Vec<u8>) {
    let opening = tokio::select! {
        opening = connection.open_uni() => opening,
        () = alone.overtaken(id, |newest| newest.handed) => return,
    };
    // Its header goes as it opens, never cut short (it would close the stream half made).
    let Ok(opening) = opening else { return };
    let Ok(mut stream) = opening.await else { return };
    let wrote = tokio::select! {
        wrote = stream.write_all(&bytes) => wrote.is_ok(),
        () = alone.overtaken(id, |newest| newest.written) => false,
    };
    if !wrote {
        let _ = stream.reset(VarInt::from_u32(0));
        return;
    }
    let _ = stream.quic_stream_mut().finish();
    alone.went(id, Some(stream));
}

/// The session's sending side as a sink of [`Frame`]s: messages through a task writing its
/// stream in order (which finishes it, waits for the client to have it all, and closes the
/// connection once the sink is gone), states on their own.
fn outlet(connection: Connection, mut send: SendStream, link: SimLink, seed: u64) -> impl Sink<Frame> + Unpin + Send {
    let (messages, mut queued) = mpsc::channel::<(Option<Instant>, Vec<u8>)>(QUEUED_MESSAGES);
    {
        let connection = connection.clone();
        tokio::spawn(async move {
            while let Some((due, bytes)) = queued.recv().await {
                if let Some(due) = due {
                    sleep_until(due).await;
                }
                if send.write_all(&bytes).await.is_err() {
                    return;
                }
            }
            // The last words reach the client before the connection closes.
            let _ = timeout(Duration::from_secs(2), send.finish()).await;
            connection.close(VarInt::from_u32(0), b"session over");
        });
    }
    let out = Out {
        connection,
        messages,
        link: link.schedule(link.probe_timeout(), seed.wrapping_mul(2) + 1),
        alone: Arc::default(),
    };
    Box::pin(futures_util::sink::unfold(out, |mut out, frame: Frame| async move {
        out.send(frame).await?;
        Ok::<_, ()>(out)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state too large for a datagram: it goes on a stream of its own.
    fn state(id: u64) -> Frame {
        Frame::State { bytes: vec![id as u8; 4000], id, ordered: false }
    }

    #[test]
    fn quic_assumes_a_near_round_trip_and_keeps_few_datagrams_waiting() {
        let config = config("127.0.0.1:0".parse().unwrap(), self_signed().unwrap()).unwrap();
        let transport = format!("{:?}", config.quic_config().transport);
        let set = [
            "initial_rtt: 100ms",
            "datagram_send_buffer_size: 65536",
            "datagram_receive_buffer_size: Some(65536)",
            "mtu_discovery_config: Some(",
            "max_idle_timeout: Some(60000)",
            "keep_alive_interval: Some(",
        ];
        for setting in set {
            assert!(transport.contains(setting), "{setting} in {transport}");
        }
    }

    #[test]
    fn a_datagram_is_read_for_its_own_session_and_a_cut_one_is_none() {
        let read = |bytes: &[u8], session| payload(Bytes::copy_from_slice(bytes), session);
        assert_eq!(read(&[0, 7, 8], 0).as_deref(), Some(&[7, 8][..]));
        assert_eq!(read(&[1, 7], 0), None, "another session's");
        // Session 1200, over four: 300, in two bytes.
        assert_eq!(read(&[0x41, 0x2c, 9], 1200).as_deref(), Some(&[9][..]));
        assert_eq!(read(&[0x41], 1200), None, "cut short");
        assert_eq!(read(&[], 0), None);
        assert_eq!(read(&[0], 0).as_deref(), Some(&[][..]), "nothing said");
    }

    async fn whole(mut stream: RecvStream) -> Vec<u8> {
        stream.quic_stream_mut().read_to_end(1 << 16).await.expect("read whole")
    }

    /// A client out of stream credit (it has taken none of what it was sent on the one stream it
    /// lets the server open for states) holds up nothing else the writer writes; a state waiting
    /// for a stream gives up for a newer one, which goes as soon as the client gives credit back.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_out_of_stream_credit_holds_up_nothing_else() {
        let options = Options { addr: "127.0.0.1:0".parse().unwrap(), cert: None, key: None };
        let listening = listen(&options).await.expect("listening");
        let offer = listening.offer.read().unwrap().clone();
        let hashes = offer.hashes.iter().map(|hex| {
            let bytes: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
            wtransport::tls::Sha256Digest::new(bytes.try_into().unwrap())
        });
        let mut config =
            wtransport::ClientConfig::builder().with_bind_default().with_server_certificate_hashes(hashes).build();
        let mut transport = QuicTransportConfig::default();
        // The server's control stream, and one for states.
        transport.max_concurrent_uni_streams(2u32.into());
        config.quic_config_mut().transport_config(Arc::new(transport));
        let client = Endpoint::client(config).expect("a client");
        let url = format!("https://127.0.0.1:{}{PATH}", offer.port);
        let accepted =
            async { listening.endpoint.accept().await.await.expect("asked").accept().await.expect("accepted") };
        let (client, server) = tokio::join!(client.connect(&url), accepted);
        let client = client.expect("connected");
        let (_hello, mut messages) = client.open_bi().await.expect("a stream").await.expect("opened");
        let (send, _) = server.accept_bi().await.expect("its stream");
        let mut sink = outlet(server.clone(), send, SimLink::default(), 1);

        assert!(sink.send(state(1)).await.is_ok(), "handed on");
        let first = timeout(Duration::from_secs(5), client.accept_uni()).await.expect("in time").expect("a stream");
        // Out of credit now, until the client has taken the first state whole.
        let written = timeout(Duration::from_secs(5), async {
            assert!(sink.send(state(2)).await.is_ok(), "handed on");
            assert!(sink.send(state(3)).await.is_ok(), "handed on");
            assert!(sink.send(Frame::Message(b"after".to_vec())).await.is_ok(), "handed on");
        })
        .await;
        assert!(written.is_ok(), "states waiting for a stream held up the writer");
        let mut frames = Frames::new(64);
        let mut buffer = [0u8; 64];
        let said = timeout(Duration::from_secs(5), async {
            loop {
                if let Some(message) = frames.message().expect("framed") {
                    return message;
                }
                let read = messages.read(&mut buffer).await.expect("read").expect("open");
                frames.push(&buffer[..read]);
            }
        })
        .await
        .expect("the message came while the states waited");
        assert_eq!(said, b"after");

        assert_eq!(whole(first).await, [1; 4000]);
        let next = timeout(Duration::from_secs(5), client.accept_uni()).await.expect("in time").expect("a stream");
        assert_eq!(whole(next).await, [3; 4000], "the state between gave up for the newer one");
    }
}
