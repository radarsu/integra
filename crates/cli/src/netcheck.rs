//! `integra netcheck`: real network clients against a live server.
//!
//! Each client is the same code path as the browser (handshake, `Predictor`, one command per
//! local tick, rate control), driven by the game bot instead of a keyboard. Latency and jitter
//! are added on both directions, keeping delivery order as TCP does. The report says how often
//! prediction had to be corrected, which is the number netcode changes should be judged by, and
//! how many states confirmed the prediction as it stood (`confirmed_states`: reconciled without a
//! replay).
//! Corrections that come with a disturbance (`Game::disturbance`: a hit the client could not have
//! known about, say) are counted apart; corrections are measured on `Game::actor_position`; `late_ticks` counts the server's states that report a tick this client's command missed (one state may cover several, the server sending a state every few ticks; each is a
//! misprediction of its own movement). A client the server moves to another partition
//! (`Moved`) starts its prediction over as its new actor, and sends the new epoch from then on.
//! A client sent to another server (`Redirect`, while it signs in or later) connects there at once with its ticket, listing
//! the content it holds, and carries on as a new actor (counted in `moves` and in `redirects`); a
//! ticket that fails signs in again with its token at the address it was given.
//! Each client plays its account's character: the one the server picks, else (a fresh account,
//! told `Characters`) one it makes, named after the account and looking as the game's
//! `Hosting::example_profile`. Where players found places, a character told `PlaceNeeded` joins the
//! open place with the
//! most room (the server's public `/partitions`), or, if there is none and founding is open,
//! founds the game's example place (`Hosting::example_charter`); a founding beaten to its name by
//! another client joins that place once it is listed.
//!
//! The link can be made worse on the server instead (`integra-server --sim-latency-ms
//! --sim-jitter-ms --sim-loss-percent --sim-kbps`: what a browser on it would get too). Each
//! client asks for its own state rate (`--state-interval`) and follows the rate the server
//! adapts it to (`ServerMsg::Rate`), predicts in full or lite mode (`--lite`), with a replay
//! budget if asked (`--replay-budget-ms`), and can drop its connection mid-way and sign in again
//! with its token (`--reconnect-after`), listing the content it holds, to show what a reconnect
//! costs (`content_bytes_after_reconnect`). The report gives corrections and replays per minute,
//! how often the prediction held for a stalled link, and the prediction limit the link set.
//!
//! With `--webtransport` the clients play over WebTransport as a browser that has it does
//! (`Wire::Transport`): `Hello` and everything in order on one stream, each state off a datagram
//! or a stream of its own (one older than a state decoded already is dropped), every state
//! decoded acknowledged, commands as datagrams each with those before it the server has not
//! acknowledged (`integra_protocol::inputs_datagram`). Each client also draws
//! the others through a timeline (`integra_client::Timeline`) as the browser does, and reports how
//! far behind it draws them (`timeline_delay_ms`: the buffer the link's jitter and losses cost)
//! and how late states come (`state_lateness_ms`: past the earliest any came, by tick).

use std::collections::VecDeque;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use integra_client::{Prediction, Predictor, Reconciled, Timeline};
use integra_kernel::content;
use integra_kernel::{Game, Hosting};
use integra_protocol::link::{Delayed, Schedule};
use integra_protocol::{Auth, ClientMsg, Inbound, PROTOCOL_VERSION, Play, Refusal, ServerMsg, Taken, decode, encode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{Instant, sleep_until};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// How netcheck clients sign in: accounts `<prefix>-<index>`, all with one password, registered
/// on first use.
pub struct Accounts {
    pub prefix: String,
    pub password: String,
}

/// What a netcheck run does (see the module docs).
pub struct Options {
    pub webtransport: bool,
    pub clients: u32,
    pub seconds: u64,
    pub latency_ms: u64,
    pub jitter_ms: u64,
    pub state_interval: u8,
    pub lite: bool,
    pub replay_budget_ms: Option<f64>,
    pub reconnect_after: Option<u64>,
    pub accounts: Accounts,
}

pub fn run<G: Hosting>(url: &str, options: &Options) -> Result<Value, String> {
    let Options { clients, seconds, latency_ms, jitter_ms, .. } = *options;
    let accounts = &options.accounts;
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut tasks = Vec::new();
        for index in 0..clients {
            let name = format!("{}-{index}", accounts.prefix);
            let password = accounts.password.clone();
            let setup = Setup {
                webtransport: options.webtransport,
                state_interval: options.state_interval,
                lite: options.lite,
                replay_budget_ms: options.replay_budget_ms,
                reconnect_after: options.reconnect_after,
            };
            tasks.push(tokio::spawn(client::<G>(
                url.to_string(),
                index,
                seconds,
                latency_ms,
                jitter_ms,
                name,
                password,
                setup,
            )));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mut reports = Vec::new();
        for task in tasks {
            reports.push(match task.await {
                Ok(Ok(report)) => report,
                Ok(Err(e)) => json!({ "error": e }),
                Err(e) => json!({ "error": e.to_string() }),
            });
        }
        let sum = |key: &str| reports.iter().filter_map(|r| r[key].as_f64()).sum::<f64>();
        let mean = |key: &str| {
            let values: Vec<f64> = reports.iter().filter_map(|r| r[key].as_f64()).collect();
            if values.is_empty() { Value::Null } else { json!(values.iter().sum::<f64>() / values.len() as f64) }
        };
        let comparable = sum("comparable_states");
        let failed = reports.iter().filter(|r| r.get("error").is_some()).count();
        Ok(json!({
            "ok": failed == 0,
            "url": url,
            "clients": clients,
            "seconds": seconds,
            "latency_ms": latency_ms,
            "jitter_ms": jitter_ms,
            "state_interval": options.state_interval,
            "transport": if options.webtransport { "webtransport" } else { "websocket" },
            "prediction": if options.lite { "lite" } else { "full" },
            "replay_budget_ms": options.replay_budget_ms,
            "reconnect_after": options.reconnect_after,
            "totals": {
                "states": sum("states"),
                "confirmed_states": sum("confirmed_states"),
                "comparable_states": comparable,
                "corrections": sum("corrections"),
                "corrections_from_hits": sum("corrections_from_hits"),
                "late_ticks": sum("late_ticks"),
                "replays": sum("replays"),
                "replays_per_minute": sum("replays") * 60.0 / seconds.max(1) as f64,
                "corrections_per_minute": sum("corrections") * 60.0 / seconds.max(1) as f64,
                "timeline_delay_ms": mean("timeline_delay_ms"),
                "timeline_delay_p95_ms": mean("timeline_delay_p95_ms"),
                "state_lateness_ms": mean("state_lateness_ms"),
                "state_lateness_p95_ms": mean("state_lateness_p95_ms"),
                "stale_states": sum("stale_states"),
                "full_states": sum("full_states"),
                "held_ticks": sum("held_ticks"),
                "content_bytes": sum("content_bytes"),
                "content_bytes_after_reconnect": sum("content_bytes_after_reconnect"),
                "kicked": reports.iter().filter(|r| !r["refused"].is_null()).count(),
                "correction_rate": if comparable > 0.0 { sum("corrections") / comparable } else { 0.0 },
            },
            "per_client": reports,
        }))
    })
}

/// A one-way link that adds latency (and jitter) but keeps order, like TCP
/// (`integra_protocol::link`).
fn delay<T>(latency_ms: u64, jitter_ms: u64, seed: u64) -> Delayed<T, Instant> {
    Delayed::new(Schedule::new(Duration::from_millis(latency_ms), Duration::from_millis(jitter_ms), seed))
}

/// What a `Hello` was answered with, when it was not `Welcome`.
enum NotWelcome {
    Refused(Refusal, String),
    /// Choose a character (the first, the one played last; none: make one), and sign in again
    /// with this token.
    Characters {
        token: String,
        first: Option<u64>,
        why: String,
    },
    /// Choose a place (or found one) for `character`, and sign in again with this token.
    PlaceNeeded {
        token: String,
        character: u64,
        why: String,
    },
}

/// Who a client was welcomed as: its connection, its actor, the partition, its token and character.
type Welcomed<C> = (Wire<C>, integra_kernel::ActorId, String, String, u64);

/// What a client's messages go over (see the module docs).
enum Wire<C> {
    Socket(Box<Socket>),
    Transport(Transport<C>),
}

/// A WebTransport session: its stream's sending half, every message the server sent (from its
/// stream, datagrams and streams of their own), and the commands sent that the server has not
/// acknowledged (the newest `INPUT_REDUNDANCY` of them).
struct Transport<C> {
    connection: wtransport::Connection,
    send: wtransport::SendStream,
    messages: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    inputs: VecDeque<(u8, u32, integra_kernel::Sent<C>)>,
    _readers: Vec<tokio::task::AbortHandle>,
}

impl<C: serde::Serialize + Clone> Wire<C> {
    /// Over WebTransport (states may come out of order, and are acknowledged).
    fn unordered(&self) -> bool {
        matches!(self, Wire::Transport(_))
    }

    /// Send `message`: over WebTransport a command as a datagram with those before it, an
    /// acknowledgement as a datagram, the rest on the stream.
    async fn send(&mut self, message: &ClientMsg<C>) -> Result<(), String> {
        match self {
            Wire::Socket(socket) => socket.send(Message::Binary(encode(message).into())).await.map_err(|e| e.to_string()),
            Wire::Transport(t) => match message {
                ClientMsg::Input { epoch, seq, command } => {
                    t.inputs.retain(|(e, s, _)| e == epoch && s < seq);
                    t.inputs.push_back((*epoch, *seq, command.clone()));
                    while t.inputs.len() > integra_protocol::INPUT_REDUNDANCY {
                        t.inputs.pop_front();
                    }
                    let first = seq + 1 - t.inputs.len() as u32;
                    let unbroken = t.inputs.iter().zip(first..).all(|((_, s, _), n)| *s == n);
                    let commands: Vec<integra_kernel::Sent<C>> = if unbroken {
                        t.inputs.iter().map(|(_, _, c)| c.clone()).collect()
                    } else {
                        vec![command.clone()]
                    };
                    // A datagram the link cannot take now is lost, as on a network.
                    let datagram = integra_protocol::inputs_datagram(*epoch, *seq, &commands, None);
                    let _ = t.connection.send_datagram(datagram);
                    Ok(())
                }
                ClientMsg::Ack { .. } => {
                    let _ = t.connection.send_datagram(encode(message));
                    Ok(())
                }
                message => {
                    t.send.write_all(&integra_protocol::framing::frame(&encode(message))).await.map_err(|e| e.to_string())
                }
            },
        }
    }

    /// The server applied the commands of `epoch` up to `seq`: over WebTransport they go in no
    /// more datagrams.
    fn acknowledged(&mut self, epoch: u8, seq: u32) {
        if let Wire::Transport(t) = self {
            t.inputs.retain(|(e, s, _)| *e != epoch || *s > seq);
        }
    }

    /// The next message's bytes; none once the connection has ended.
    async fn next(&mut self) -> Option<Result<Vec<u8>, String>> {
        match self {
            Wire::Socket(socket) => loop {
                match socket.next().await? {
                    Ok(Message::Binary(bytes)) => return Some(Ok(bytes.to_vec())),
                    Ok(_) => continue,
                    Err(e) => return Some(Err(e.to_string())),
                }
            },
            Wire::Transport(t) => t.messages.recv().await.map(Ok),
        }
    }

    async fn close(&mut self) {
        match self {
            Wire::Socket(socket) => _ = tokio::time::timeout(Duration::from_secs(1), socket.send(Message::Close(None))).await,
            Wire::Transport(t) => t.connection.close(wtransport::VarInt::from_u32(0), b"done"),
        }
    }
}

/// Open a WebTransport session with the server whose WebSocket is `url`, as its
/// `GET /webtransport` offers it.
async fn transport<C>(url: &str) -> Result<Transport<C>, String> {
    let offer = http_get(url, "/webtransport").await?;
    let port = offer["port"].as_u64().ok_or("the server offers no WebTransport")?;
    let hashes: Vec<wtransport::tls::Sha256Digest> = offer["hashes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| h.as_str())
        .filter_map(|hex| {
            let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect();
            Some(wtransport::tls::Sha256Digest::new(bytes.try_into().ok()?))
        })
        .collect();
    let config = if hashes.is_empty() {
        wtransport::ClientConfig::builder().with_bind_default().with_native_certs().build()
    } else {
        wtransport::ClientConfig::builder().with_bind_default().with_server_certificate_hashes(hashes).build()
    };
    let endpoint = wtransport::Endpoint::client(config).map_err(|e| e.to_string())?;
    let host = host_of(url)?;
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let address = format!("https://{name}:{port}{}", offer["path"].as_str().unwrap_or("/wt"));
    let connection = endpoint.connect(&address).await.map_err(|e| format!("WebTransport {address}: {e}"))?;
    let (send, mut recv) = connection
        .open_bi()
        .await
        .map_err(|e| e.to_string())?
        .await
        .map_err(|e| e.to_string())?;
    let (tx, messages) = tokio::sync::mpsc::unbounded_channel();
    let mut readers = Vec::new();
    let on_stream = tx.clone();
    readers.push(
        tokio::spawn(async move {
            let mut frames = integra_protocol::framing::Frames::new(3 * integra_protocol::MAX_SNAPSHOT_BYTES);
            let mut buffer = vec![0; 65536];
            while let Ok(Some(n)) = recv.read(&mut buffer).await {
                frames.push(&buffer[..n]);
                while let Ok(Some(message)) = frames.message() {
                    let _ = on_stream.send(message);
                }
            }
        })
        .abort_handle(),
    );
    let (datagrams, c) = (tx.clone(), connection.clone());
    readers.push(
        tokio::spawn(async move {
            while let Ok(datagram) = c.receive_datagram().await {
                let _ = datagrams.send(datagram.payload().to_vec());
            }
        })
        .abort_handle(),
    );
    let (streams, c) = (tx, connection.clone());
    readers.push(
        tokio::spawn(async move {
            while let Ok(mut stream) = c.accept_uni().await {
                let streams = streams.clone();
                tokio::spawn(async move {
                    let mut bytes = Vec::new();
                    let mut buffer = vec![0; 65536];
                    loop {
                        match stream.read(&mut buffer).await {
                            Ok(Some(n)) => bytes.extend_from_slice(&buffer[..n]),
                            Ok(None) => break,
                            Err(_) => return, // reset: a newer state went
                        }
                    }
                    let _ = streams.send(bytes);
                });
            }
        })
        .abort_handle(),
    );
    Ok(Transport { connection, send, messages, inputs: VecDeque::new(), _readers: readers })
}

/// How often one sign-in may be sent on to another node.
const REDIRECTS: u32 = 4;

/// Open a connection to `url`, a server's WebSocket.
async fn open<C>(webtransport: bool, url: &str) -> Result<Wire<C>, String> {
    if webtransport {
        return Ok(Wire::Transport(transport(url).await?));
    }
    // Game traffic is many small frames: no Nagle (the server disables it on its side too).
    let (socket, _) =
        connect_async_with_config(url, None, true).await.map_err(|e| format!("connect {url}: {e}"))?;
    Ok(Wire::Socket(Box::new(socket)))
}

/// Open a connection and say hello (playing `play`, asking for `partition`, or to found `found`):
/// who we were welcomed as, or why not. Sent on to the node that hosts its place, it goes there.
#[allow(clippy::too_many_arguments)]
async fn connect<G: Hosting>(
    webtransport: bool,
    url: &str,
    auth: Auth,
    play: Play,
    partition: Option<String>,
    found: Option<String>,
    state_interval: u8,
    known: Vec<content::ContentHash>,
) -> Result<Result<Welcomed<G::Command>, NotWelcome>, String> {
    let mut wire = open(webtransport, url).await?;
    let data = integra_data::fingerprint().ok_or("the game's data is not loaded (`integra_data`): a client names it")?;
    let hello = |auth, partition, found| ClientMsg::<G::Command>::Hello {
        protocol: PROTOCOL_VERSION,
        game: G::NAME.into(),
        schema: G::schema().fingerprint(),
        data,
        auth,
        partition,
        play: play.clone(),
        found,
        state_interval,
        known: known.clone(),
    };
    wire.send(&hello(auth, partition, found)).await?;
    let mut sent_on = 0;
    loop {
        match wire.next().await {
            Some(Ok(bytes)) => match decode::<ServerMsg>(&bytes) {
                Ok(ServerMsg::Welcome { actor, partition, token, character, .. }) => {
                    return Ok(Ok((wire, actor, partition, token.0, character)));
                }
                Ok(ServerMsg::Refused { kind, reason }) => return Ok(Err(NotWelcome::Refused(kind, reason))),
                Ok(ServerMsg::Characters { token, characters, why, .. }) => {
                    let first = characters.first().map(|c| c.id);
                    return Ok(Err(NotWelcome::Characters { token: token.0, first, why }));
                }
                Ok(ServerMsg::PlaceNeeded { token, character, why, .. }) => {
                    return Ok(Err(NotWelcome::PlaceNeeded { token: token.0, character, why }));
                }
                // Another node hosts its place: the ticket signs the character in there.
                Ok(ServerMsg::Redirect { url: node, ticket, partition: place, .. }) => {
                    wire.close().await;
                    sent_on += 1;
                    if sent_on > REDIRECTS {
                        return Err(format!("sent on {REDIRECTS} times while signing in, last to `{place}` on {node}"));
                    }
                    eprintln!("netcheck: signing in, sent to `{place}` on {node}");
                    wire = open(webtransport, &node).await?;
                    wire.send(&hello(Auth::Ticket(ticket.0), None, None)).await?;
                }
                _ => continue,
            },
            Some(Err(e)) => return Err(e),
            None => return Err("closed during handshake".into()),
        }
    }
}

/// Sign in as `name`, making its character or choosing a place, or founding one, if the server
/// asks (see the module docs).
async fn sign_in<G: Hosting>(
    webtransport: bool,
    url: &str,
    name: &str,
    password: String,
    state_interval: u8,
) -> Result<Welcomed<G::Command>, String> {
    let auth = Auth::Enter { name: name.into(), password };
    let mut answer = connect::<G>(webtransport, url, auth, Play::Auto, None, None, state_interval, Vec::new()).await?;
    for _ in 0..20 {
        let (token, character, why) = match answer {
            Ok(signed_in) => return Ok(signed_in),
            Err(NotWelcome::Refused(kind, reason)) => return Err(format!("`{name}` refused ({kind:?}): {reason}")),
            Err(NotWelcome::Characters { token, first, why }) => {
                if !why.is_empty() {
                    return Err(format!("`{name}` cannot play: {why}"));
                }
                let play = match first {
                    Some(id) => Play::Character(id),
                    None => Play::New { name: name.into(), profile: G::example_profile() },
                };
                answer = connect::<G>(webtransport, url, Auth::Token(token), play, None, None, state_interval, Vec::new())
                    .await?;
                continue;
            }
            Err(NotWelcome::PlaceNeeded { token, character, why }) => (token, character, why),
        };
        let listing = places(url).await?;
        let open = listing["places"].as_array().into_iter().flatten().filter(|p| p["open"] == true).max_by_key(|p| {
            p["vacancies"].as_u64().unwrap_or(u64::MAX) // null: unlimited
        });
        let play = Play::Character(character);
        answer = if let Some(place) = open {
            let place = place["name"].as_str().map(String::from);
            connect::<G>(webtransport, url, Auth::Token(token), play, place, None, state_interval, Vec::new()).await?
        } else if listing["founding"]["open"] == true
            && let Some(charter) = G::example_charter()
        {
            let founded =
                connect::<G>(webtransport, url, Auth::Token(token), play, None, Some(charter), state_interval, Vec::new())
                    .await?;
            if matches!(founded, Err(NotWelcome::PlaceNeeded { .. })) {
                // Another client is founding it: wait for it to be listed.
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            founded
        } else {
            return Err(format!("`{name}` needs a place and none is open (the server said: {why:?})"));
        };
    }
    Err(format!("`{name}` found no place to play in"))
}

/// The server's public listing (`GET /partitions`), from the host of the WebSocket `url`.
async fn places(url: &str) -> Result<Value, String> {
    http_get(url, "/partitions").await
}

/// `host:port` of the WebSocket `url` (ws:// only).
fn host_of(url: &str) -> Result<&str, String> {
    Ok(url
        .strip_prefix("ws://")
        .ok_or_else(|| format!("cannot reach `{url}` over HTTP: only ws:// is supported"))?
        .split('/')
        .next()
        .unwrap_or_default())
}

/// `GET path` as JSON from the host of the WebSocket `url`.
async fn http_get(url: &str, path: &str) -> Result<Value, String> {
    let host = host_of(url)?;
    let mut stream = tokio::net::TcpStream::connect(host).await.map_err(|e| format!("connect {host}: {e}"))?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.map_err(|e| e.to_string())?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.map_err(|e| e.to_string())?;
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n").ok_or("the listing is not HTTP")?;
    if !head.starts_with("HTTP/1.1 200") {
        return Err(format!("GET {path} answered {}", head.lines().next().unwrap_or_default()));
    }
    serde_json::from_str(body).map_err(|e| format!("GET {path} is not JSON: {e}"))
}

/// How each client plays (see [`Options`]).
#[derive(Clone, Copy)]
struct Setup {
    webtransport: bool,
    state_interval: u8,
    lite: bool,
    replay_budget_ms: Option<f64>,
    reconnect_after: Option<u64>,
}

/// Seconds since this process started, for replay budgets.
fn clock() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// The content roots `predictor`'s worlds name whose every node this process holds: what a
/// reconnecting client lists as known.
fn held<G: Game>(predictor: &Predictor<G>) -> Vec<content::ContentHash> {
    let mut roots = predictor.content();
    roots.sort();
    roots.dedup();
    roots.retain(|&root| content::held_whole(root));
    roots.truncate(integra_protocol::MAX_KNOWN_CONTENT);
    roots
}

#[allow(clippy::too_many_arguments)]
async fn client<G: Hosting>(
    url: String,
    index: u32,
    seconds: u64,
    latency_ms: u64,
    jitter_ms: u64,
    name: String,
    password: String,
    setup: Setup,
) -> Result<Value, String> {
    // Sign in; the first time, the account does not exist yet and is created.
    let webtransport = setup.webtransport;
    let (mut wire, mut actor, mut partition, mut token, character) =
        sign_in::<G>(webtransport, &url, &name, password, setup.state_interval).await?;
    // How far behind the others are drawn, and how late each state came, as the browser's
    // timeline sees them.
    let mut timeline = Timeline::<G>::new();
    let (mut delays, mut lateness): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut earliest = f64::INFINITY;
    let (mut stale, mut full_states) = (0u64, 0u64);
    let mut drawn = Instant::now();

    let mut predictor = Predictor::<G>::new(actor);
    if setup.lite {
        predictor.set_prediction(Prediction::Lite);
    }
    predictor.set_replay_budget(setup.replay_budget_ms.map(|ms| ms / 1000.0), clock);
    let (mut replays, mut held_ticks, mut content_bytes, mut content_after) = (0u64, 0u64, 0u64, 0u64);
    let mut reconnected = false;
    let (mut reconnected_at, mut content_soon_after): (Option<Instant>, u64) = (None, 0);
    let mut refused: Option<String> = None;
    let mut max_ahead = 0usize;
    let mut intervals: Vec<u8> = Vec::new();
    let mut decoder = Inbound::default();
    let (mut wire_bytes, mut full_bytes) = (0u64, 0u64);
    let mut reconcile_us = Vec::new();
    let mut brain = G::bot(actor, 1000 + index as u64);
    let mut inbound: Delayed<ServerMsg, Instant> = delay(latency_ms, jitter_ms, 2 * index as u64 + 1);
    let mut outbound: Delayed<ClientMsg<G::Command>, Instant> = delay(latency_ms, jitter_ms, 2 * index as u64 + 2);

    let started = Instant::now();
    let end = started + Duration::from_secs(seconds);
    let mut reconnect_at = setup.reconnect_after.map(|s| started + Duration::from_secs(s));
    let tick = Duration::from_secs_f64(1.0 / G::TICK_HZ as f64);
    let (mut next_tick, mut next_ping) = (started, started);
    let (mut states, mut comparable, mut corrections, mut inputs, mut hits) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut worst, mut total_error) = (0f32, 0f64);
    let mut confirmed = 0u64;
    let (mut pending_sum, mut pending_samples) = (0usize, 0usize);
    let mut rtts: Vec<f64> = Vec::new();
    let mut moves = 0u32;
    let mut redirects = 0u32;

    loop {
        let now = Instant::now();
        if now >= end {
            break;
        }
        if reconnect_at.is_some_and(|at| now >= at) {
            // The link drops; the page signs in again with its token, saying what it holds.
            reconnect_at = None;
            wire.close().await;
            let known = held(&predictor);
            eprintln!("netcheck: `{name}` reconnects, holding {} content roots", known.len());
            let auth = Auth::Token(token.clone());
            let play = Play::Character(character);
            let reconnect = connect::<G>(webtransport, &url, auth, play, None, None, setup.state_interval, known);
            let answer = tokio::time::timeout(Duration::from_secs(30), reconnect)
                .await
                .map_err(|_| format!("`{name}` could not sign in again within 30 s"))??;
            let (new_wire, new_actor, place, new_token, _) = match answer {
                Ok(welcomed) => welcomed,
                Err(NotWelcome::Refused(kind, reason)) => {
                    return Err(format!("reconnect refused ({kind:?}): {reason}"));
                }
                Err(NotWelcome::Characters { why, .. }) => {
                    return Err(format!("reconnect asked for a character: {why}"));
                }
                Err(NotWelcome::PlaceNeeded { .. }) => return Err("reconnect asked for a place".into()),
            };
            eprintln!("netcheck: `{name}` is back");
            wire = new_wire;
            timeline = Timeline::new();
            (actor, partition, token) = (new_actor, place, new_token);
            let settings = predictor.settings();
            predictor = Predictor::<G>::moved(actor, 0).with_settings(settings);
            decoder = Inbound::default();
            inbound = delay(latency_ms, jitter_ms, 2 * index as u64 + 11);
            outbound = delay(latency_ms, jitter_ms, 2 * index as u64 + 12);
            reconnected = true;
            reconnected_at = Some(Instant::now());
            continue;
        }
        while let Some((_, message)) = inbound.pop_due(now) {
            match message {
                ServerMsg::State(state) => {
                    states += 1;
                    full_bytes += state.snapshot.len() as u64;
                    let at = (now - started).as_secs_f64();
                    if timeline.push_snapshot(&state.snapshot, at).is_ok()
                        && let Some(tick) = timeline.newest().map(|newest| newest.tick())
                    {
                        let offset = at - tick as f64 / G::TICK_HZ as f64;
                        earliest = earliest.min(offset);
                        if now - started > Duration::from_secs(1) {
                            lateness.push((offset - earliest) * 1000.0);
                        }
                    }
                    let reconcile_started = Instant::now();
                    let reconciled = predictor.on_state(&state).map_err(|e| e.to_string())?;
                    reconcile_us.push(reconcile_started.elapsed().as_secs_f64() * 1e6);
                    wire.acknowledged(predictor.epoch(), predictor.acked());
                    if matches!(reconciled, Reconciled::Replaced { .. }) {
                        replays += 1;
                    }
                    // Compare where we predicted ourselves with where the corrected prediction
                    // puts us, at the same tick.
                    if matches!(reconciled, Reconciled::Confirmed | Reconciled::Adopted { .. }) {
                        confirmed += 1;
                        if now - started > Duration::from_secs(1) {
                            comparable += 1; // the prediction stood: no error
                        }
                    }
                    if let (Reconciled::Replaced { .. }, Some(previous), Some(current)) =
                        (reconciled, predictor.replaced(), predictor.predicted())
                        && now - started > Duration::from_secs(1)
                        && let Some(moved) = crate::predict::moved(previous, current, actor)
                    {
                        comparable += 1;
                        let error = moved.error;
                        if error > 0.0 && moved.explained {
                            hits += 1;
                        } else if error > 0.0 {
                            corrections += 1;
                            total_error += error as f64;
                            worst = worst.max(error);
                        }
                    }
                }
                ServerMsg::Pong { client_time, .. } => {
                    let rtt = (now - started).as_secs_f64() - client_time;
                    rtts.push(rtt);
                    predictor.observe_rtt(rtt * 1000.0);
                }
                ServerMsg::Rate { interval } => {
                    predictor.set_state_interval(interval as u32);
                    intervals.push(interval);
                }
                ServerMsg::Refused { kind, reason } => {
                    refused = Some(format!("{kind:?}: {reason}"));
                    break;
                }
                ServerMsg::Redirect { url: node, ticket, partition: place, token: new_token } => {
                    // Played on another server now: connect there at once with the ticket, holding
                    // the content roots; a ticket that fails signs in again at the front door.
                    wire.close().await;
                    let known = held(&predictor);
                    eprintln!("netcheck: `{name}` is sent to `{place}` on {node}");
                    let play = Play::Character(character);
                    let ticketed =
                        connect::<G>(webtransport, &node, Auth::Ticket(ticket.0), play.clone(), None, None, setup.state_interval, known.clone());
                    let answer = match tokio::time::timeout(Duration::from_secs(30), ticketed).await {
                        Ok(Ok(Ok(welcomed))) => welcomed,
                        failed => {
                            eprintln!("netcheck: `{name}` could not follow the redirect ({}); signing in at the front door", describe(&failed));
                            let auth = Auth::Token(new_token.0);
                            let again = connect::<G>(webtransport, &url, auth, play, None, None, setup.state_interval, known);
                            match tokio::time::timeout(Duration::from_secs(30), again)
                                .await
                                .map_err(|_| format!("`{name}` could not sign in again within 30 s"))??
                            {
                                Ok(welcomed) => welcomed,
                                Err(NotWelcome::Refused(kind, reason)) => {
                                    return Err(format!("redirect fallback refused ({kind:?}): {reason}"));
                                }
                                Err(NotWelcome::Characters { why, .. }) => {
                                    return Err(format!("redirect fallback asked for a character: {why}"));
                                }
                                Err(NotWelcome::PlaceNeeded { .. }) => {
                                    return Err("redirect fallback asked for a place".into());
                                }
                            }
                        }
                    };
                    let (new_wire, new_actor, place, new_token, _) = answer;
                    wire = new_wire;
                    timeline = Timeline::new();
                    earliest = f64::INFINITY;
                    (actor, partition, token) = (new_actor, place, new_token);
                    let settings = predictor.settings();
                    predictor = Predictor::<G>::moved(actor, 0).with_settings(settings);
                    decoder = Inbound::default();
                    inbound = delay(latency_ms, jitter_ms, 2 * index as u64 + 21 + moves as u64 * 2);
                    outbound = delay(latency_ms, jitter_ms, 2 * index as u64 + 22 + moves as u64 * 2);
                    moves += 1;
                    redirects += 1;
                    break;
                }
                ServerMsg::Welcome { .. }
                | ServerMsg::Characters { .. }
                | ServerMsg::PlaceNeeded { .. }
                | ServerMsg::Tools { .. }
                | ServerMsg::OpResult { .. }
                | ServerMsg::Episodes { .. }
                | ServerMsg::Screening(_)
                | ServerMsg::Watched { .. }
                | ServerMsg::Secured { .. }
                | ServerMsg::NotSecured { .. }
                | ServerMsg::Heard { .. }
                | ServerMsg::Unsaid { .. } => {}
                ServerMsg::Update(_) => unreachable!("wire states decoded before delay"),
                ServerMsg::Content(_) => {} // kept by the decoder
                ServerMsg::Moved { actor: new_actor, partition: place, epoch } => {
                    // Another world, another actor: predict afresh, and say which epoch we are in.
                    actor = new_actor;
                    partition = place;
                    predictor = Predictor::<G>::moved(actor, epoch).with_settings(predictor.settings());
                    timeline = Timeline::new();
                    earliest = f64::INFINITY;
                    moves += 1;
                }
            }
        }
        while let Some((_, message)) = outbound.pop_due(now) {
            wire.send(&message).await?;
        }
        // A frame: the timeline drawn as the browser draws it, a sixtieth of a second apart.
        if now - drawn >= Duration::from_millis(16) {
            let at = (now - started).as_secs_f64();
            timeline.advance((now - drawn).as_secs_f64(), at);
            drawn = now;
            if now - started > Duration::from_secs(1) && timeline.sample().is_some() {
                delays.push(timeline.delay_ticks() * 1000.0 / G::TICK_HZ as f64);
            }
        }
        if now >= next_tick {
            if let Some(predicted) = predictor.predicted() {
                let command = brain.think(predicted.world(), actor);
                if let Some(message) = predictor.local_tick(command) {
                    outbound.push(message, 1, Instant::now());
                    inputs += 1;
                } else if predictor.stalled() {
                    held_ticks += 1;
                }
                max_ahead = max_ahead.max(predictor.max_ahead());
                pending_sum += predictor.pending();
                pending_samples += 1;
            }
            next_tick += tick.div_f64(predictor.tick_rate_scale(0.0));
        }
        if now >= next_ping {
            outbound.push(ClientMsg::Ping { client_time: (now - started).as_secs_f64() }, 1, Instant::now());
            next_ping += Duration::from_secs(1);
        }

        let wake = [Some(next_tick), Some(next_ping), Some(end), inbound.next_due(), outbound.next_due()]
            .into_iter()
            .flatten()
            .min()
            .expect("at least one deadline");
        tokio::select! {
            message = wire.next() => match message {
                Some(Ok(bytes)) => {
                    wire_bytes += bytes.len() as u64;
                    let message = decode::<ServerMsg>(&bytes);
                    if matches!(&message, Ok(ServerMsg::Update(update)) if update.base.is_none()) {
                        full_states += 1;
                    }
                    if matches!(message, Ok(ServerMsg::Content(_))) {
                        content_bytes += bytes.len() as u64;
                        if reconnected {
                            content_after += bytes.len() as u64;
                            if reconnected_at.is_some_and(|at| now - at < Duration::from_secs(5)) {
                                content_soon_after += bytes.len() as u64;
                            }
                        }
                    }
                    let now = Instant::now();
                    match decoder.take(message) {
                        Taken::Message(message) => {
                            // Over WebTransport every state decoded is acknowledged.
                            if wire.unordered() && matches!(message, ServerMsg::State(_)) {
                                outbound.push(ClientMsg::Ack { state: decoder.newest().unwrap_or(0) }, 1, now);
                            }
                            inbound.push(message, bytes.len(), now);
                        }
                        // Overtaken by a newer state: of no use.
                        Taken::Stale => stale += 1,
                        // A whole state asked for once, as the browser does, until one comes.
                        Taken::Failed { resync, .. } => {
                            if resync {
                                outbound.push(ClientMsg::Resync, 1, now);
                            }
                        }
                    }
                }
                Some(Err(e)) => return Err(e),
                None if refused.is_some() => break,
                None => return Err("server closed the connection".into()),
            },
            _ = sleep_until(wake) => {}
        }
    }
    if refused.is_none() {
        wire.close().await;
    }
    let percentile = |values: &mut Vec<f64>, p: usize| {
        values.sort_by(f64::total_cmp);
        values.get(values.len().saturating_sub(1) * p / 100).copied()
    };
    let average = |values: &[f64]| (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64);
    let cost = predictor.replay_cost();
    reconcile_us.sort_by(f64::total_cmp);
    Ok(json!({
        "actor": actor,
        "wire_bytes": wire_bytes,
        "full_snapshot_bytes": full_bytes,
        "download_mbps": wire_bytes as f64 * 8.0 / (seconds.max(1) as f64 * 1e6),
        "reconcile_p95_us": reconcile_us.get(reconcile_us.len() * 95 / 100),
        "partition": partition,
        "moves": moves,
        "redirects": redirects,
        "states": states,
        "confirmed_states": confirmed,
        "inputs_sent": inputs,
        "acked": predictor.acked(),
        "comparable_states": comparable,
        "corrections": corrections,
        "corrections_from_hits": hits,
        "late_ticks": predictor.late_ticks(),
        "server_buffer_ms": predictor.server_buffer_ms(),
        "mean_correction_m": if corrections > 0 { total_error / corrections as f64 } else { 0.0 },
        "worst_correction_m": worst,
        "mean_pending_inputs": if pending_samples > 0 { pending_sum as f64 / pending_samples as f64 } else { 0.0 },
        "refused": refused,
        "prediction": format!("{:?}", predictor.prediction()),
        "replays": replays,
        "replays_per_minute": replays as f64 * 60.0 / seconds.max(1) as f64,
        "corrections_per_minute": corrections as f64 * 60.0 / seconds.max(1) as f64,
        "replay_cost": { "replays": cost.replays, "last_ms": cost.last * 1000.0, "per_tick_us": cost.per_tick * 1e6, "cut": cost.cut },
        "held_ticks": held_ticks,
        "max_ahead": max_ahead,
        "state_intervals": intervals,
        "reconnected": reconnected,
        "content_bytes": content_bytes,
        "content_bytes_after_reconnect": content_after,
        "content_bytes_within_5s_of_reconnect": content_soon_after,
        "timeline_delay_ms": average(&delays),
        "timeline_delay_p95_ms": percentile(&mut delays, 95),
        "state_lateness_ms": average(&lateness),
        "state_lateness_p95_ms": percentile(&mut lateness, 95),
        "stale_states": stale,
        "full_states": full_states,
        "rtt_ms": if rtts.is_empty() { Value::Null } else { json!(1000.0 * rtts.iter().sum::<f64>() / rtts.len() as f64) },
    }))
}

/// Why a redirect's connection did not bring the client in, for the log.
fn describe<C>(failed: &Result<Result<Result<Welcomed<C>, NotWelcome>, String>, tokio::time::error::Elapsed>) -> String {
    match failed {
        Ok(Ok(Err(NotWelcome::Refused(kind, reason)))) => format!("refused ({kind:?}): {reason}"),
        Ok(Ok(Err(_))) => "asked for a character or a place".into(),
        Ok(Ok(Ok(_))) => "welcomed".into(),
        Ok(Err(error)) => error.clone(),
        Err(_) => "no answer within 30 s".into(),
    }
}
