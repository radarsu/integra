//! A fleet in one process: a control server and two nodes (in regions `a` and `b`) of the toy game,
//! each a server as its binary runs one (`serve_until`, on a thread and a runtime of its own, as
//! if in a process of its own), sharing one worlds directory, and clients speaking the protocol to
//! them over WebSocket. What crosses nodes: sign-ins routed to the node hosting a character's
//! place, moves to instances placed on another node, mail, records, the one session an account
//! plays, tickets, partitions handed to another node by one that stops, and taken by another from
//! one that crashed, with every tick its journal put and none a stale holder wrote after; places
//! moving to the region their people play from (and at an operator's word); episodes watched from
//! another node, live and replayed; words said to a home, heard by its people on every node.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use integra_cluster::control_link::{self, ControlCaller};
use integra_cluster::{ControlReply, ControlRequest, FleetKey, Location};
use integra_kernel::{Game, Profile, Record, Sent};
use integra_protocol::{
    Audience, Auth, ClientMsg, PROTOCOL_VERSION, Play, Refusal, SAY_BURST, SAY_EVERY_MS, ServerMsg, Unsaid, decode,
    encode,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

use integra_toy::{self as toy, ARRIVAL, FIGHT, GO, PEACE, PRESS, Press, RELAY, SETTLE, State, TALLY, Toy};
use integra_protocol::{Listed, ScreenAsk, Screening};
use crate::{Args, Stop};
use integra_cluster::Epoch;
use integra_host::{Authority, Backend, LocalBackend, Store, Stored};
use integra_kernel::Partition;
use std::sync::{Arc, OnceLock};

/// How long anything a test waits for may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// A free address on this machine (as free as it can be known: bound, then let go).
fn free_address() -> SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0").expect("a free port").local_addr().expect("its address")
}

/// A server of the toy game running on a thread of its own until stopped.
struct Running {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<Stop>>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl Running {
    /// Every server of these tests plays by the toy's data (`integra_toy::ROOT`: one process has
    /// one, `integra_data`).
    fn start(args: Vec<String>) -> Running {
        let data = format!("--data={}", integra_toy::ROOT);
        let args = Args::parse_from(["integra-server".to_string(), data].into_iter().chain(args));
        // All toy nodes serve the same assets. Prepare them once, outside the deadlines
        // for opening the control link and registering a node.
        static SERVED: OnceLock<Arc<crate::data::Served>> = OnceLock::new();
        crate::game::state_interval::<Toy>(args.state_hz).unwrap();
        let served = SERVED
            .get_or_init(|| {
                let pack = crate::data::load(&args.data).unwrap();
                Arc::new(crate::data::Served::new(pack).unwrap())
            })
            .clone();
        let addr = args.addr;
        let (stop, stopped) = tokio::sync::oneshot::channel::<Stop>();
        let thread = std::thread::spawn(move || {
            let runtime = crate::runtime(&args).map_err(|e| e.to_string())?;
            let shutdown = async move { stopped.await.unwrap_or(Stop::Clean) };
            runtime.block_on(crate::serve_stopping::<Toy>(args, served, shutdown)).map_err(|e| e.to_string())
        });
        Running { addr, stop: Some(stop), thread: Some(thread) }
    }

    /// Stop it as `how` says, and wait until it has.
    fn end(mut self, how: Stop) {
        let _ = self.stop.take().expect("running").send(how);
        let thread = self.thread.take().expect("running");
        tokio::task::block_in_place(|| thread.join())
            .expect("the server's thread")
            .expect("the server stopped cleanly");
    }

    /// Stop it, and wait until it has saved, handed its partitions back and closed.
    fn stop(self) {
        self.end(Stop::Clean);
    }

    /// Stop it as if its process died: nothing more saved, flushed or said.
    fn crash(self) {
        self.end(Stop::Crash);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A node, and how clients reach it.
struct Node {
    server: Running,
    url: String,
}

/// A control server and its nodes, with what they share.
struct Fleet {
    dir: PathBuf,
    key: FleetKey,
    control_addr: SocketAddr,
    /// The control server's HTTP.
    http_addr: SocketAddr,
    /// The test's own link to the control plane (never registered: it only asks).
    control: ControlCaller,
    _control: Running,
}

impl Fleet {
    /// A control plane losing a silent node after `lease` seconds.
    async fn start(name: &str, lease: u64) -> Fleet {
        Fleet::start_with(name, lease, &[]).await
    }

    /// [`Fleet::start`], the control server with `more` options.
    async fn start_with(name: &str, lease: u64, more: &[&str]) -> Fleet {
        let dir = temporary(name);
        let regions = r#"[{"id": 1, "name": "a", "latitude": 5000, "longitude": 1000},
                          {"id": 2, "name": "b", "latitude": 4000, "longitude": -7000}]"#;
        std::fs::write(dir.join("regions.json"), regions).expect("the regions");
        let key = FleetKey::generate();
        let control_addr = free_address();
        let http_addr = free_address();
        let server = Running::start(vec![
            "--role=control".into(),
            format!("--addr={http_addr}"),
            format!("--control-addr={control_addr}"),
            format!("--regions={}", dir.join("regions.json").display()),
            "--home-region=a".into(),
            format!("--fleet-key={}", key.to_hex()),
            "--ephemeral".into(),
            format!("--lease-secs={lease}"),
            "--grace-secs=1".into(),
            "--state-hz=10".into(),
            format!("--www={}", dir.join("www").display()),
        ]
        .into_iter()
        .chain(more.iter().map(|o| o.to_string()))
        .collect());
        let deadline = Instant::now() + PATIENCE;
        let control = loop {
            match control_link::connect(control_addr, &key).await {
                Ok((caller, _pushes)) => break caller,
                Err(e) if Instant::now() < deadline => {
                    let _ = e;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => panic!("the control plane never listened: {e:?}"),
            }
        };
        Fleet { dir, key, control_addr, http_addr, control, _control: server }
    }

    /// A node in `region`.
    fn node(&self, region: &str) -> Node {
        self.node_with(region, &[])
    }

    /// A node in `region`, with `more` options; recording only if `more` says where (`--runs`).
    fn node_with(&self, region: &str, more: &[&str]) -> Node {
        let addr = free_address();
        let url = format!("ws://{addr}/ws");
        let recording = more.iter().any(|o| o.starts_with("--runs="));
        let server = Running::start(vec![
            "--role=node".into(),
            format!("--addr={addr}"),
            format!("--control={}", self.control_addr),
            format!("--region={region}"),
            format!("--public-url={url}"),
            format!("--peer-addr={}", free_address()),
            format!("--fleet-key={}", self.key.to_hex()),
            format!("--worlds={}", self.dir.join("worlds").display()),
            format!("--www={}", self.dir.join("www").display()),
            "--state-hz=10".into(),
        ]
        .into_iter()
        .chain((!recording).then(|| "--no-record".to_string()))
        .chain(more.iter().map(|o| o.to_string()))
        .collect());
        Node { server, url }
    }

    /// The worlds every node keeps, as a backend.
    fn worlds(&self) -> Arc<dyn Backend> {
        Arc::new(LocalBackend::new(self.dir.join("worlds")))
    }

    async fn ask(&self, request: ControlRequest) -> ControlReply {
        self.control.call(&request).await.expect("the control plane answers")
    }

    /// Where `partition` is hosted, once it is.
    async fn locate(&self, partition: &str) -> Option<Location> {
        match self.ask(ControlRequest::Locate { partition: partition.into() }).await {
            ControlReply::Located(location) => location,
            other => panic!("not a location: {other:?}"),
        }
    }

    /// The places the public listing lists.
    async fn listed(&self) -> Vec<String> {
        let ControlReply::Json(text) = self.ask(ControlRequest::Listing).await else { panic!("no listing") };
        let listing: Value = serde_json::from_str(&text).expect("JSON");
        listing["places"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str().map(String::from))
            .collect()
    }
}

impl Drop for Fleet {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Wait until `done` holds, asking it again and again.
async fn until<T, F: Future<Output = Option<T>>>(what: &str, mut done: impl FnMut() -> F) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(value) = done().await {
            return value;
        }
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A directory under the system's temporary one, emptied.
pub(crate) fn temporary(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("integra-fleet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

#[test]
fn seeded_admin_reuses_the_generated_password() {
    let dir = temporary("seeded-admin");
    let path = dir.join("control.db.admin-password");
    let password = crate::saved_admin_password(&path).unwrap();
    assert!(integra_protocol::check_password(&password).is_ok());
    assert!(crate::saved_admin_password(&path).unwrap() == password);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// `GET path` of the server at `addr`, as JSON; none while it does not listen yet.
async fn get(addr: SocketAddr, path: &str) -> Option<Value> {
    let mut stream = tokio::net::TcpStream::connect(addr).await.ok()?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("asked");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("answered");
    let response = String::from_utf8(response).expect("text");
    let (head, body) = response.split_once("\r\n\r\n").expect("an HTTP answer");
    assert!(head.starts_with("HTTP/1.1 200"), "GET {path}: {head}");
    Some(serde_json::from_str(body).expect("JSON"))
}

/// `POST path` of the server at `addr` with the JSON `body`: the status and the JSON answered.
async fn post(addr: SocketAddr, path: &str, body: &Value) -> (u16, Value) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("the server listens");
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.expect("asked");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("answered");
    let response = String::from_utf8(response).expect("text");
    let (head, body) = response.split_once("\r\n\r\n").expect("an HTTP answer");
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

/// What the node at `addr` says partition `name`'s world sums up as (`Toolkit::summary`), if it
/// hosts it.
async fn summary(addr: SocketAddr, name: &str) -> Option<Value> {
    let status = get(addr, "/api/status").await?;
    let partitions = status["partitions"].as_array()?.clone();
    partitions.into_iter().find(|p| p["name"] == name).map(|p| p["summary"].clone())
}

/// This node's number in the fleet, once registered.
async fn node_id(addr: SocketAddr) -> Option<u64> {
    get(addr, "/api/status").await?["me"]["node"].as_u64()
}

/// The fingerprint of the data every server here plays by, which a client names.
fn data_fingerprint() -> u64 {
    integra_data::get_or_load(integra_toy::ROOT).fingerprint(integra_data::MAIN).expect("the main part")
}

/// A client of the toy game.
struct Client {
    ws: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    seq: u32,
}

impl Client {
    /// Connect to `url` and say `Hello`.
    async fn hello(url: &str, auth: Auth, play: Play, partition: Option<&str>, found: Option<&str>) -> Client {
        Client::hello_by(url, auth, play, partition, found, data_fingerprint()).await
    }

    /// [`Client::hello`], playing by the data of fingerprint `data`.
    async fn hello_by(
        url: &str,
        auth: Auth,
        play: Play,
        partition: Option<&str>,
        found: Option<&str>,
        data: u64,
    ) -> Client {
        let (ws, _) = tokio_tungstenite::connect_async(url).await.expect("the node takes WebSockets");
        let mut client = Client { ws, seq: 0 };
        let hello = ClientMsg::<Press>::Hello {
            protocol: PROTOCOL_VERSION,
            game: Toy::NAME.into(),
            schema: Toy::schema().fingerprint(),
            data,
            auth,
            partition: partition.map(String::from),
            play,
            found: found.map(String::from),
            state_interval: 1,
            known: Vec::new(),
        };
        client.ws.send(Message::Binary(encode(&hello).into())).await.expect("said hello");
        client
    }

    /// The next message, skipping states and what goes with them; none once the connection
    /// closed.
    async fn next(&mut self) -> Option<ServerMsg> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            assert!(Instant::now() < deadline, "the server says nothing but states");
            let message = tokio::time::timeout(PATIENCE, self.ws.next()).await.expect("the server says something");
            match message {
                Some(Ok(Message::Binary(bytes))) => match decode::<ServerMsg>(&bytes).expect("a server message") {
                    ServerMsg::State(_)
                    | ServerMsg::Update(_)
                    | ServerMsg::Content(_)
                    | ServerMsg::Rate { .. }
                    | ServerMsg::Pong { .. } => continue,
                    message => return Some(message),
                },
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return None,
            }
        }
    }

    /// Signed in: the partition it plays in.
    async fn welcome(&mut self) -> (String, u64, String) {
        match self.next().await {
            Some(ServerMsg::Welcome { partition, character, token, .. }) => (partition, character, token.0),
            other => panic!("not welcomed: {other:?}"),
        }
    }

    /// Told to go on elsewhere: where, and with which ticket.
    async fn redirect(&mut self) -> (String, String, String) {
        match self.next().await {
            Some(ServerMsg::Redirect { url, ticket, partition, .. }) => (url, ticket.0, partition),
            other => panic!("not redirected: {other:?}"),
        }
    }

    async fn refused(&mut self) -> Refusal {
        match self.next().await {
            Some(ServerMsg::Refused { kind, .. }) => kind,
            other => panic!("not refused: {other:?}"),
        }
    }

    /// Do `buttons` with `arg` once (then nothing, so the next one acts too).
    async fn press(&mut self, buttons: u32, arg: u32) {
        for command in [Press { buttons, arg }, Press::default()] {
            self.seq += 1;
            let input = ClientMsg::Input { epoch: 0, seq: self.seq, command: command.into() };
            self.ws.send(Message::Binary(encode(&input).into())).await.expect("sent");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }

    /// Say `text` to `to`.
    async fn say(&mut self, to: Audience, text: &str) {
        let say = ClientMsg::<Press>::Say { to, text: text.into() };
        self.ws.send(Message::Binary(encode(&say).into())).await.expect("sent");
    }

    /// The next words said to this client's home, or why its own were said to nobody (skipping
    /// everything else).
    async fn words(&mut self) -> ServerMsg {
        loop {
            match self.next().await {
                Some(words @ (ServerMsg::Heard { .. } | ServerMsg::Unsaid { .. })) => return words,
                Some(_) => continue,
                None => panic!("closed before any words"),
            }
        }
    }

    async fn screen(&mut self, ask: ScreenAsk) {
        self.ws.send(Message::Binary(encode(&ClientMsg::<Press>::Screen(ask)).into())).await.expect("sent");
    }

    /// The episodes listed (asked for first).
    async fn episodes(&mut self) -> Vec<Listed> {
        self.screen(ScreenAsk::List).await;
        loop {
            match self.next().await {
                Some(ServerMsg::Episodes { episodes, .. }) => return episodes,
                Some(ServerMsg::Watched { .. }) => continue,
                other => panic!("no listing: {other:?}"),
            }
        }
    }

    /// The next word about the client's screening.
    async fn screening(&mut self) -> Screening {
        loop {
            match self.next().await {
                Some(ServerMsg::Screening(screening)) => return screening,
                Some(ServerMsg::Watched { .. }) => continue,
                other => panic!("not about a screening: {other:?}"),
            }
        }
    }

    /// Wait for a state (skipping everything else).
    async fn state(&mut self) {
        loop {
            let message = tokio::time::timeout(PATIENCE, self.ws.next()).await.expect("a state comes");
            match message {
                Some(Ok(Message::Binary(bytes))) => match decode::<ServerMsg>(&bytes).expect("a server message") {
                    ServerMsg::State(_) | ServerMsg::Update(_) => return,
                    _ => continue,
                },
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => panic!("closed before a state"),
            }
        }
    }

    /// How many watch this client's fight, as it is next told.
    async fn watched(&mut self) -> u32 {
        match self.next().await {
            Some(ServerMsg::Watched { watchers }) => watchers,
            other => panic!("not told who watches: {other:?}"),
        }
    }
}

/// The listed episode of `partition`, live or not as `live` says, once it is listed.
async fn listed(client: &mut Client, partition: &str, live: bool) -> Listed {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(e) = client.episodes().await.into_iter().find(|e| e.partition == partition && e.live == live) {
            return e;
        }
        assert!(Instant::now() < deadline, "`{partition}`'s episode (live: {live}) is never listed");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn enter(name: &str) -> Auth {
    Auth::Enter { name: name.into(), password: "a good password".into() }
}

fn new(name: &str) -> Play {
    Play::New { name: name.into(), profile: Profile::NONE }
}

/// A fleet losing silent nodes after `lease` seconds, whose node `a` (with `more` options) hosts
/// the game's own partition (and has reported it), and node `b`.
async fn two_nodes_with(name: &str, lease: u64, more: &[&str]) -> (Fleet, Node, Node) {
    let fleet = Fleet::start(name, lease).await;
    let a = fleet.node_with("a", more);
    until("node a hosts the square", || summary(a.server.addr, toy::SQUARE)).await;
    until("the square is listed", || async { fleet.listed().await.contains(&toy::SQUARE.to_string()).then_some(()) })
        .await;
    let b = fleet.node("b");
    until("node b registers", || node_id(b.server.addr)).await;
    (fleet, a, b)
}

/// [`two_nodes_with`], losing silent nodes soon, a with no options.
async fn two_nodes(name: &str) -> (Fleet, Node, Node) {
    two_nodes_with(name, 2, &[]).await
}

#[tokio::test(flavor = "multi_thread")]
async fn players_mail_and_records_cross_the_nodes_of_a_fleet() {
    let (fleet, a, b) = two_nodes("crossing").await;
    let (a_id, b_id) = (node_id(a.server.addr).await.expect("a"), node_id(b.server.addr).await.expect("b"));
    assert_eq!(
        fleet.locate(toy::SQUARE).await.expect("hosted").node.0,
        a_id,
        "the game's own place is in its home region"
    );

    // Pat founds the sink from b: founded on b, Pat's home.
    let mut pat = Client::hello(&b.url, enter("pat"), new("Pat"), None, Some(toy::SINK)).await;
    let (partition, pat_id, token) = pat.welcome().await;
    assert_eq!(partition, toy::SINK);
    pat.close().await;
    assert_eq!(fleet.locate(toy::SINK).await.expect("hosted").node.0, b_id);

    // Signing in on a, Pat is sent home to b with a ticket, which signs Pat in there once.
    let mut pat = Client::hello(&a.url, Auth::Token(token.clone()), Play::Character(pat_id), None, None).await;
    let (url, ticket, partition) = pat.redirect().await;
    assert_eq!((url.as_str(), partition.as_str()), (b.url.as_str(), toy::SINK));
    assert!(pat.next().await.is_none(), "the redirect is the last word");
    let mut pat = Client::hello(&url, Auth::Ticket(ticket.clone()), Play::Auto, None, None).await;
    let (partition, character, _) = pat.welcome().await;
    assert_eq!((partition.as_str(), character), (toy::SINK, pat_id));
    pat.close().await;
    let mut used = Client::hello(&url, Auth::Ticket(ticket), Play::Auto, None, None).await;
    assert_eq!(used.refused().await, Refusal::Unauthorized, "a ticket is good once");

    // Quinn signs in on b for the square, on a: sent there, playing from b.
    let mut quinn = Client::hello(&b.url, enter("quinn"), new("Quinn"), Some(toy::SQUARE), None).await;
    let (url, ticket, partition) = quinn.redirect().await;
    assert_eq!((url.as_str(), partition.as_str()), (a.url.as_str(), toy::SQUARE));
    let mut quinn = Client::hello(&url, Auth::Ticket(ticket), Play::Auto, None, None).await;
    let (_, quinn_id, quinn_token) = quinn.welcome().await;

    // A record earned on a; mail from the square on a to the sink on b.
    quinn.press(PRESS, 0).await;
    quinn.press(RELAY, 3).await;
    until("the sink on b hears the square on a", || async {
        summary(b.server.addr, toy::SINK).await.filter(|s| s["heard"] == 3)
    })
    .await;

    // Off to a battle, placed in the region Quinn plays from: on b.
    quinn.press(GO, 5).await;
    let (url, ticket, partition) = quinn.redirect().await;
    assert_eq!((url.as_str(), partition.as_str()), (b.url.as_str(), toy::instance_name(5).as_str()));
    let mut quinn = Client::hello(&url, Auth::Ticket(ticket), Play::Auto, None, None).await;
    assert_eq!(quinn.welcome().await.0, toy::instance_name(5));
    let battle = summary(b.server.addr, &toy::instance_name(5)).await.expect("the battle is on b");
    assert_eq!(battle["arrival"], ARRIVAL, "it arrives with what its departure handed over");

    // The record came along: one more press makes two.
    quinn.press(PRESS, 0).await;
    quinn.close().await;
    let two = Record(2u64.to_le_bytes().to_vec());
    until("the control plane keeps the record earned on both nodes", || async {
        let ControlReply::Characters(kept) = fleet.ask(ControlRequest::Characters { account: "quinn".into() }).await
        else {
            return None;
        };
        kept.iter().any(|c| c.id == quinn_id && c.record == two).then_some(())
    })
    .await;
    let mut listed = Client::hello(&b.url, Auth::Token(quinn_token), Play::List, None, None).await;
    match listed.next().await {
        Some(ServerMsg::Characters { characters, .. }) => assert_eq!(characters[0].record, two),
        other => panic!("no characters: {other:?}"),
    }

    // An account plays one character at a time: Pat's second, on a, ends when Pat signs in on b.
    let mut second = Client::hello(&a.url, Auth::Token(token.clone()), new("PatTwo"), Some(toy::SQUARE), None).await;
    assert_eq!(second.welcome().await.0, toy::SQUARE);
    let mut pat = Client::hello(&b.url, Auth::Token(token), Play::Character(pat_id), None, None).await;
    assert_eq!(pat.welcome().await.0, toy::SINK);
    assert_eq!(second.refused().await, Refusal::Replaced);
    pat.close().await;
    a.server.stop();
    b.server.stop();
}

/// What a client is told the character called `from` said to its home.
fn heard(from: &str, text: &str) -> ServerMsg {
    ServerMsg::Heard { from: from.into(), text: text.into() }
}

#[tokio::test(flavor = "multi_thread")]
async fn words_said_to_a_home_reach_its_people_on_every_node_and_nobody_else() {
    let (fleet, a, b) = two_nodes("words").await;

    // Pat founds the dojo on a, and plays there.
    let mut pat = Client::hello(&a.url, enter("pat"), new("Pat"), None, Some("dojo")).await;
    assert_eq!(pat.welcome().await.0, "dojo");
    // Quinn, first here on b, settles in the dojo on a, then goes to a battle placed on b.
    let mut quinn = Client::hello(&b.url, enter("quinn"), new("Quinn"), Some("dojo"), None).await;
    let (url, ticket, _) = quinn.redirect().await;
    assert_eq!(url, a.url);
    let mut quinn = Client::hello(&url, Auth::Ticket(ticket), Play::Auto, None, None).await;
    let (_, quinn_id, _) = quinn.welcome().await;
    quinn.press(SETTLE, 0).await;
    until("the dojo calls Quinn home", || async {
        let ControlReply::Characters(kept) = fleet.ask(ControlRequest::Characters { account: "quinn".into() }).await
        else {
            return None;
        };
        kept.iter().any(|c| c.id == quinn_id && c.home.as_deref() == Some("dojo")).then_some(())
    })
    .await;
    quinn.press(GO, 5).await;
    let (url, ticket, _) = quinn.redirect().await;
    assert_eq!(url, b.url);
    let mut quinn = Client::hello(&url, Auth::Ticket(ticket), Play::Auto, None, None).await;
    assert_eq!(quinn.welcome().await.0, toy::instance_name(5));
    // Rae plays in the square, on a, and lives nowhere.
    let mut rae = Client::hello(&a.url, enter("rae"), new("Rae"), Some(toy::SQUARE), None).await;
    assert_eq!(rae.welcome().await.0, toy::SQUARE);

    // Pat's words, cleaned up, reach Pat on a and Quinn on b.
    pat.say(Audience::Home, "  hello\n\tthere ").await;
    assert_eq!(pat.words().await, heard("Pat", "hello there"), "the speaker hears its own words back");
    assert_eq!(quinn.words().await, heard("Pat", "hello there"));
    // Rae's are said to nobody (and Pat's never reached her).
    rae.say(Audience::Home, "anyone?").await;
    assert_eq!(rae.words().await, ServerMsg::Unsaid { why: Unsaid::Homeless });

    // Words near and words to the home take from one bucket: past it, either is dropped.
    for n in 0..SAY_BURST {
        pat.say(Audience::Near, &format!("near {n}")).await;
    }
    pat.say(Audience::Home, "dropped").await;
    tokio::time::sleep(Duration::from_millis(2 * SAY_EVERY_MS)).await;
    pat.say(Audience::Home, "kept").await;
    assert_eq!(pat.words().await, heard("Pat", "kept"), "the words past the bucket were never said");
    assert_eq!(quinn.words().await, heard("Pat", "kept"));
    for client in [pat, quinn, rae] {
        client.close().await;
    }
    a.server.stop();
    b.server.stop();
}

/// What partition `name`'s world on the node at `addr` counted (`toy::State::counter`), and its
/// tick, if it hosts it.
async fn counted(addr: SocketAddr, name: &str) -> Option<(u64, u64)> {
    let status = get(addr, "/api/status").await?;
    let partition = status["partitions"].as_array()?.iter().find(|p| p["name"] == name)?.clone();
    Some((partition["summary"]["counter"].as_u64()?, partition["tick"].as_u64()?))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_stops_hands_its_partitions_to_another_well_within_its_lease() {
    // A lease far longer than the hand-over may take.
    let (fleet, a, b) = two_nodes_with("handed", 60, &["--bots=1"]).await;
    let b_id = node_id(b.server.addr).await.expect("b");
    let before = fleet.locate(toy::SQUARE).await.expect("hosted on a");
    let (count, _) = until("a's bot is counted", || async {
        counted(a.server.addr, toy::SQUARE).await.filter(|(count, _)| *count > 0)
    })
    .await;
    let stopped = Instant::now();
    a.server.stop();
    let after =
        until("the square is hosted on b", || async { fleet.locate(toy::SQUARE).await.filter(|l| l.node.0 == b_id) })
            .await;
    assert!(stopped.elapsed() < Duration::from_secs(15), "handed over in {:?}", stopped.elapsed());
    assert!(after.epoch > before.epoch, "{:?} after {:?}", after.epoch, before.epoch);
    let (on_b, _) = until("b hosts it", || counted(b.server.addr, toy::SQUARE)).await;
    assert!(on_b >= count, "b has what a saved last: {on_b} counted, {count} seen on a");
    b.server.stop();
}

/// The last tick journaled under `epoch` for partition `name` in `worlds` (the last of the
/// segments put), if any.
fn journaled(worlds: &dyn Backend, name: &str, epoch: Epoch) -> Option<u64> {
    let prefix = format!("{name}/{:020}/journal/", epoch.0);
    let keys = worlds.list(&prefix).expect("the worlds list");
    keys.iter().filter_map(|key| key.strip_suffix(".seg")?.rsplit_once('-')?.1.parse().ok()).max()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crashed_node_s_place_comes_back_with_every_tick_journaled_and_no_stale_write() {
    // A save only as the square is first hosted: what follows is the journal's.
    let (fleet, a, b) = two_nodes_with("crashed", 2, &["--bots=1", "--save-every-secs=3600"]).await;
    let b_id = node_id(b.server.addr).await.expect("b");
    let held = fleet.locate(toy::SQUARE).await.expect("hosted on a");

    // Tal credits the square's count to their character, and leaves: from then on it is credited
    // with nobody of Tal's playing on a.
    let mut tal = Client::hello(&a.url, enter("tal"), new("Tal"), Some(toy::SQUARE), None).await;
    let (_, tal_id, _) = tal.welcome().await;
    tal.press(TALLY, 0).await;
    tal.close().await;
    until("the square credits Tal", || async {
        summary(a.server.addr, toy::SQUARE).await.filter(|s| s["tally"] == tal_id)
    })
    .await;

    // What a counted at some tick, once its journal has put that tick; then a dies.
    let worlds = fleet.worlds();
    let (count, tick) = counted(a.server.addr, toy::SQUARE).await.expect("a hosts it");
    until("a's journal holds that tick", || async {
        journaled(worlds.as_ref(), toy::SQUARE, held.epoch).filter(|&last| last >= tick)
    })
    .await;
    a.server.crash();
    let last = journaled(worlds.as_ref(), toy::SQUARE, held.epoch).expect("journaled");
    let (_, meta) = Store::new(worlds.clone(), toy::SQUARE, held.epoch).newest().expect("readable").expect("saved");
    assert!(meta.tick < tick, "the snapshot (tick {}) is older than the ticks journaled", meta.tick);

    // Its lease runs out: b has the square under a newer epoch, as of a's last tick journaled
    // (and at most the tick it was told the time in, and one the minute turned in, since).
    let after =
        until("the square is hosted on b", || async { fleet.locate(toy::SQUARE).await.filter(|l| l.node.0 == b_id) })
            .await;
    assert!(after.epoch > held.epoch);
    let (on_b, at) = until("b hosts it", || counted(b.server.addr, toy::SQUARE)).await;
    assert!(on_b >= count, "b counted {on_b}, a had counted {count} at a tick its journal put");
    assert!(at > last && at <= last + 3, "b is at tick {at}, a journaled up to {last}");

    // The records the replay earned reach the control plane under b's lease.
    until("the control plane keeps Tal's count as b has it", || async {
        let ControlReply::Characters(kept) = fleet.ask(ControlRequest::Characters { account: "tal".into() }).await
        else {
            return None;
        };
        let record = &kept.iter().find(|c| c.id == tal_id)?.record;
        let kept = u64::from_le_bytes(record.0.as_slice().try_into().ok()?);
        (kept >= count).then_some(())
    })
    .await;

    // A comes back to life believing it still holds the square: what it writes under its old
    // epoch (a save marking the world) is never what anyone loads.
    let mut stale = Authority::new(Partition::<Toy>::from_level(toy::SQUARE, 0).expect("the level builds"));
    stale.message("a", b"mark 999".to_vec());
    stale.step();
    let old = Store::new(worlds.clone(), toy::SQUARE, held.epoch);
    Stored::of(stale.partition(), Some(toy::SQUARE), held.epoch).write(&old).expect("written");
    b.server.stop();
    let next = Store::new(worlds, toy::SQUARE, Epoch(u64::MAX));
    let loaded = next.load::<Toy>(Some(toy::SQUARE), |_, _| {}).expect("loads").expect("stored");
    assert!(loaded.epoch > held.epoch, "loaded from {:?}, not a's {:?}", loaded.epoch, held.epoch);
    let state = *loaded.partition.world().resource::<State>();
    assert_eq!(state.mark, 0, "a's stale save is not read");
    assert!(state.counter >= on_b);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_standalone_server_is_a_fleet_of_one_that_keeps_its_places() {
    let dir = temporary("standalone");
    let addr = free_address();
    let url = format!("ws://{addr}/ws");
    let args = || {
        vec![
            format!("--addr={addr}"),
            format!("--worlds={}", dir.join("worlds").display()),
            format!("--control-db={}", dir.join("control.db").display()),
            format!("--www={}", dir.join("www").display()),
            "--no-record".into(),
            "--state-hz=10".into(),
        ]
    };
    let server = Running::start(args());
    until("it hosts the square", || summary(addr, toy::SQUARE)).await;
    // It serves the data it plays by, and refuses a client playing by other data.
    assert_eq!(status_of(addr, "/data/main.idata").await, 200);
    assert_eq!(status_of(addr, "/data/nothing.idata").await, 404);
    let mut stale = Client::hello_by(&url, enter("kim"), new("Kim"), None, None, data_fingerprint() ^ 1).await;
    match stale.next().await {
        Some(ServerMsg::Refused { kind: Refusal::Incompatible, reason }) => assert!(reason.contains("reload"), "{reason}"),
        other => panic!("a client of other data is not refused: {other:?}"),
    }
    let mut kim = Client::hello(&url, enter("kim"), new("Kim"), None, Some("dojo")).await;
    let (partition, kim_id, token) = kim.welcome().await;
    assert_eq!(partition, "dojo");
    kim.close().await;
    server.stop();

    // Started again: the account, its token, the place founded and who lives there are kept.
    let server = Running::start(args());
    until("it hosts the dojo again", || summary(addr, "dojo")).await;
    let mut kim = Client::hello(&url, Auth::Token(token), Play::Character(kim_id), None, None).await;
    assert_eq!(kim.welcome().await.0, "dojo");
    kim.close().await;
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The lines of the first file called `name` in a session's recording under `runs`, as JSON.
fn recorded_lines(runs: &std::path::Path, name: &str) -> Option<Vec<Value>> {
    let session = std::fs::read_dir(runs).ok()?.flatten().find(|e| e.path().join(name).is_file())?;
    let text = std::fs::read_to_string(session.path().join(name)).ok()?;
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).expect("a line of JSON")).collect();
    (!lines.is_empty()).then_some(lines)
}

#[tokio::test(flavor = "multi_thread")]
async fn what_each_rule_costs_is_in_the_status_and_in_every_window_of_the_recording() {
    let dir = temporary("rules");
    let addr = free_address();
    let url = format!("ws://{addr}/ws");
    let runs = dir.join("runs");
    let server = Running::start(vec![
        format!("--addr={addr}"),
        format!("--worlds={}", dir.join("worlds").display()),
        format!("--control-db={}", dir.join("control.db").display()),
        format!("--www={}", dir.join("www").display()),
        format!("--runs={}", runs.display()),
        "--state-hz=10".into(),
    ]);
    until("it hosts the square", || summary(addr, toy::SQUARE)).await;
    // Somebody in the square, so that it steps.
    let mut kim = Client::hello(&url, enter("kim"), new("Kim"), Some(toy::SQUARE), None).await;
    assert_eq!(kim.welcome().await.0, toy::SQUARE);
    let rules = until("the square's ticks are costed", || async {
        let rules = get(addr, "/api/status").await?["rules"].clone();
        (rules["partition_ticks"].as_u64()? >= 5).then_some(rules)
    })
    .await;

    // Since the server started: every level that stepped, each part of its partitions' tick by
    // name, the costliest first, adding up to the tick.
    assert!(rules["spent_ms"].as_f64().expect("the time of every tick") > 0.0, "{rules}");
    let levels = rules["levels"].as_array().expect("the levels");
    let level = levels.iter().find(|l| l["level"] == toy::SQUARE).unwrap_or_else(|| panic!("no square: {rules}"));
    assert_eq!(level["partitions"], 1);
    assert!(level["ticks"].as_u64().expect("its ticks") >= 5);
    assert!(level["tick_us"]["mean"].as_f64().expect("a tick's mean") > 0.0, "{level}");
    let parts = level["parts"].as_array().expect("its parts");
    let named = |name: &str| parts.iter().find(|p| p["name"] == name).unwrap_or_else(|| panic!("no `{name}`: {level}"));
    // The toy's one system, and what is around the step: recorded and stored, so hashed.
    assert_eq!(named("rules")["kind"], "rule");
    assert_eq!(named("rules")["ran"], level["ticks"]);
    // And this telemetry itself, a tick behind.
    for part in ["input", "hash", "record", "journal", "history", "metering"] {
        assert_eq!(named(part)["kind"], "part", "{level}");
    }
    for part in parts {
        for field in ["mean_us", "p95_us", "p99_us", "max_us", "share", "share_of_all"] {
            assert!(part[field].as_f64().is_some_and(|v| v >= 0.0), "`{field}` of {part}");
        }
        assert!(part["max_us"].as_f64() >= part["mean_us"].as_f64(), "{part}");
    }
    let share = |part: &Value| part["share"].as_f64().expect("a share");
    assert!(parts.windows(2).all(|pair| share(&pair[0]) >= share(&pair[1])), "the costliest first: {level}");
    let whole: f64 = parts.iter().map(share).sum();
    assert!((whole - 1.0).abs() < 0.01, "the parts are the whole tick, not {whole}: {level}");
    let of_all: f64 = levels.iter().map(|l| l["share_of_all"].as_f64().expect("its share")).sum();
    assert!((of_all - 1.0).abs() < 0.01, "the levels are all of it, not {of_all}: {rules}");

    // Every window, a line beside the network's: the same table, a part a row under `columns`.
    let lines = until("a window of rule costs is recorded", || async { recorded_lines(&runs, crate::game::RULES_FILE) }).await;
    let line = &lines[0];
    assert_eq!(line["window_seconds"], crate::telemetry::TELEMETRY_EVERY);
    assert!(line["partition_ticks"].as_u64().expect("the window's ticks") >= 5, "{line}");
    let level = line["levels"].as_array().expect("levels").iter().find(|l| l["level"] == toy::SQUARE).expect("the square");
    let columns: Vec<&str> = level["columns"].as_array().expect("columns").iter().map(|c| c.as_str().unwrap()).collect();
    assert_eq!(columns, integra_host::costs::COLUMNS);
    let rows = level["parts"].as_array().expect("rows");
    assert!(rows.iter().all(|r| r.as_array().is_some_and(|r| r.len() == columns.len())), "{level}");
    assert!(rows.iter().any(|r| r[0] == "rules" && r[1] == "rule"), "{level}");
    until("a window of the network's is recorded beside it", || async { recorded_lines(&runs, "network.jsonl") }).await;
    kim.close().await;
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn episodes_are_watched_across_nodes_live_and_replayed_until_they_end_or_their_node_is_gone() {
    let fleet = Fleet::start("watching", 2).await;
    let a = fleet.node("a");
    until("node a hosts the square", || summary(a.server.addr, toy::SQUARE)).await;
    until("the square is listed", || async { fleet.listed().await.contains(&toy::SQUARE.to_string()).then_some(()) })
        .await;
    // B records, so the fights there are kept to replay.
    let runs = format!("--runs={}", fleet.dir.join("runs-b").display());
    let b = fleet.node_with("b", &[&runs]);
    until("node b registers", || node_id(b.server.addr)).await;

    // Fay founds the arena on b and starts a fight there; Wes plays in the square on a.
    let mut fay = Client::hello(&b.url, enter("fay"), new("Fay"), None, Some("arena")).await;
    let (_, fay_id, _) = fay.welcome().await;
    let mut wes = Client::hello(&a.url, enter("wes"), new("Wes"), Some(toy::SQUARE), None).await;
    assert_eq!(wes.welcome().await.0, toy::SQUARE);
    fay.press(FIGHT, 0).await;

    // Wes, on a, lists the fight on b and watches it: live, delayed, through Fay's eyes.
    let fight = listed(&mut wes, "arena", true).await;
    assert_eq!(fight.participants.len(), 1);
    assert_eq!(fight.participants[0].identity, fay_id);
    wes.screen(ScreenAsk::Watch { key: fight.key }).await;
    match wes.screening().await {
        Screening::Started { key, partition, live, delay_ms, participants, .. } => {
            assert_eq!((key, partition.as_str(), live), (fight.key, "arena", true));
            assert_eq!(delay_ms, (toy::WATCHING.delay * 1000 / Toy::TICK_HZ as u64) as u32, "delayed as the game says");
            assert_eq!(participants[0].identity, fay_id);
        }
        other => panic!("not started: {other:?}"),
    }
    match wes.screening().await {
        Screening::Following { actor } => assert_eq!(actor, fight.participants[0].actor, "through Fay's eyes"),
        other => panic!("not following: {other:?}"),
    }
    wes.state().await;
    // Fay, on b, hears Wes watches.
    let deadline = Instant::now() + PATIENCE;
    while fay.watched().await != 1 {
        assert!(Instant::now() < deadline, "Fay is never told of the watcher");
    }
    let deadline = Instant::now() + PATIENCE;
    while listed(&mut wes, "arena", true).await.watchers != 1 {
        assert!(Instant::now() < deadline, "the listing never counts the watcher on another node");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // The fight ends: so does the screening, once its tail is shown.
    fay.press(PEACE, 0).await;
    assert_eq!(wes.screening().await, Screening::Ended { why: "The battle is over".into() });

    // The fight is kept on b: Wes replays it from a, and stops.
    let kept = listed(&mut wes, "arena", false).await;
    assert_eq!(kept.key, fight.key, "kept under the key it was watched by");
    wes.screen(ScreenAsk::Watch { key: kept.key }).await;
    match wes.screening().await {
        Screening::Started { key, live, to, .. } => {
            assert_eq!((key, live), (kept.key, false));
            assert!(to.is_some());
        }
        other => panic!("not started: {other:?}"),
    }
    wes.state().await;
    wes.screen(ScreenAsk::Play { speed: 0 }).await;
    let deadline = Instant::now() + PATIENCE;
    loop {
        match wes.screening().await {
            Screening::Playing { speed: 0, .. } => break,
            Screening::Playing { .. } | Screening::Following { .. } => {}
            other => panic!("{other:?}"),
        }
        assert!(Instant::now() < deadline, "the replay is never held still");
    }
    wes.screen(ScreenAsk::Stop).await;
    assert_eq!(wes.screening().await, Screening::Ended { why: "You stopped watching".into() });

    // Another fight, watched live; b dies: the watch ends with a reason.
    fay.press(FIGHT, 0).await;
    let again = listed(&mut wes, "arena", true).await;
    assert_ne!(again.key, fight.key);
    wes.screen(ScreenAsk::Watch { key: again.key }).await;
    assert!(matches!(wes.screening().await, Screening::Started { live: true, .. }));
    wes.state().await;
    b.server.crash();
    let deadline = Instant::now() + PATIENCE;
    loop {
        match wes.screening().await {
            Screening::Ended { why } => {
                assert!(why.contains("unreachable"), "{why}");
                break;
            }
            Screening::Following { .. } | Screening::Followable(_) => {}
            other => panic!("{other:?}"),
        }
        assert!(Instant::now() < deadline);
    }
    // Wes is back in the square: its own states again. The arena, lost with b, is given to a,
    // fight and all: listed again, from a this time.
    wes.state().await;
    let a_id = node_id(a.server.addr).await.expect("a");
    let deadline = Instant::now() + PATIENCE;
    while listed(&mut wes, "arena", true).await.key >> 32 != a_id {
        assert!(Instant::now() < deadline, "the arena's fight is never listed from a");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    wes.close().await;
    a.server.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_follows_its_people_when_empty_keeps_its_world_and_moves_at_an_operator_s_word() {
    // A drift counts at once; a lease far longer than a move takes.
    let fleet = Fleet::start_with("follows", 60, &["--follow-secs=0"]).await;
    let a = fleet.node("a");
    until("node a hosts the square", || summary(a.server.addr, toy::SQUARE)).await;
    until("the square is listed", || async { fleet.listed().await.contains(&toy::SQUARE.to_string()).then_some(()) })
        .await;
    let b = fleet.node("b");
    let (a_id, b_id) = (node_id(a.server.addr).await.expect("a"), until("node b registers", || node_id(b.server.addr)).await);

    // Pat founds the dojo from a: its home, in region a.
    let mut pat = Client::hello(&a.url, enter("pat"), new("Pat"), None, Some("dojo")).await;
    let (_, pat_id, token) = pat.welcome().await;
    pat.close().await;
    let founded = fleet.locate("dojo").await.expect("hosted");
    assert_eq!(founded.node.0, a_id);

    // Pat plays from b now: sent home to a, where the dojo is. While Pat is in, it stays.
    let mut pat = Client::hello(&b.url, Auth::Token(token.clone()), Play::Character(pat_id), None, None).await;
    let (url, ticket, _) = pat.redirect().await;
    assert_eq!(url, a.url);
    let mut pat = Client::hello(&url, Auth::Ticket(ticket), Play::Auto, None, None).await;
    assert_eq!(pat.welcome().await.0, "dojo");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(fleet.locate("dojo").await.expect("hosted").node.0, a_id, "never moved with someone in it");
    let (count, _) = counted(a.server.addr, "dojo").await.expect("a hosts it");
    assert!(count > 0);

    // Pat leaves: the dojo follows Pat to b, world and all, under a newer epoch.
    pat.close().await;
    let moved =
        until("the dojo is hosted on b", || async { fleet.locate("dojo").await.filter(|l| l.node.0 == b_id) }).await;
    assert!(moved.epoch > founded.epoch);
    let (on_b, _) = until("b hosts it", || counted(b.server.addr, "dojo")).await;
    assert!(on_b >= count, "b has every tick a counted: {on_b} of {count}");
    let fleet_json = get(fleet.http_addr, "/api/fleet").await.expect("the fleet");
    let dojo = fleet_json["partitions"].as_array().unwrap().iter().find(|p| p["name"] == "dojo").unwrap();
    assert_eq!(dojo["region"], 2, "in region b for good");

    // What a writes under its old epoch after letting go is never read.
    let worlds = fleet.worlds();
    let mut stale = Authority::new(Partition::<Toy>::from_level(toy::LEVEL, 0).expect("the level builds"));
    stale.message("a", b"mark 999".to_vec());
    stale.step();
    let old = Store::new(worlds.clone(), "dojo", founded.epoch);
    Stored::of(stale.partition(), Some(toy::LEVEL), founded.epoch).write(&old).expect("written");
    let next = Store::new(worlds.clone(), "dojo", Epoch(u64::MAX));
    let loaded = next.load::<Toy>(Some(toy::LEVEL), |_, _| {}).expect("loads").expect("stored");
    assert!(loaded.epoch > founded.epoch);
    assert_eq!(loaded.partition.world().resource::<State>().mark, 0, "a's stale save is not read");

    // An operator moves it back to a.
    let (status, answer) =
        post(fleet.http_addr, "/api/fleet/move", &serde_json::json!({ "partition": "dojo", "region": "mars" })).await;
    assert_eq!((status, answer["ok"].as_bool()), (400, Some(false)));
    let (status, answer) =
        post(fleet.http_addr, "/api/fleet/move", &serde_json::json!({ "partition": "dojo", "region": "a" })).await;
    assert_eq!((status, answer["ok"].as_bool()), (200, Some(true)));
    let back =
        until("the dojo is hosted on a again", || async { fleet.locate("dojo").await.filter(|l| l.node.0 == a_id) })
            .await;
    assert!(back.epoch > moved.epoch);
    let (on_a, _) = until("a hosts it", || counted(a.server.addr, "dojo")).await;
    assert!(on_a >= on_b);
    // Pat, back from b, is seated in it there (its home followed Pat once, then the operator).
    let mut pat = Client::hello(&b.url, Auth::Token(token), Play::Character(pat_id), None, None).await;
    let (url, _, partition) = pat.redirect().await;
    assert_eq!((url.as_str(), partition.as_str()), (a.url.as_str(), "dojo"));
    a.server.stop();
    b.server.stop();
}

/// The status of a raw HTTP request to `addr` (its head, without the blank line ending it), and the
/// connection, still open (a WebSocket's, once upgraded).
async fn raw(addr: SocketAddr, head: &str) -> (u16, tokio::net::TcpStream) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("the server listens");
    stream.write_all(format!("{head}\r\nHost: {addr}\r\n\r\n").as_bytes()).await.expect("asked");
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        assert_eq!(stream.read(&mut byte).await.expect("answered"), 1, "the answer ended early");
        answer.push(byte[0]);
    }
    let status = String::from_utf8_lossy(&answer).split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    (status, stream)
}

#[tokio::test(flavor = "multi_thread")]
async fn behind_a_trusted_proxy_every_rule_reads_the_client_it_names() {
    let dir = temporary("proxied");
    let addr = free_address();
    // The tests' connections come from loopback: here, a proxy's.
    let server = Running::start(vec![
        format!("--addr={addr}"),
        format!("--www={}", dir.join("www").display()),
        "--ephemeral".into(),
        "--no-record".into(),
        "--state-hz=10".into(),
        "--trusted-proxy=127.0.0.1".into(),
        "--client-ip-header=x-client".into(),
        "--max-connections-per-ip=1".into(),
    ]);
    until("it serves", || get(addr, "/partitions")).await;
    let status = |client: &str| format!("GET /api/status HTTP/1.1\r\nConnection: close\r\nx-client: {client}");
    // The operator API: a client on this machine through the proxy is answered, one elsewhere not.
    assert_eq!(raw(addr, &status("127.0.0.1")).await.0, 200);
    assert_eq!(raw(addr, &status("203.0.113.7")).await.0, 403);
    // A proxy that names nobody is refused.
    assert_eq!(raw(addr, "GET /api/status HTTP/1.1\r\nConnection: close").await.0, 400);
    // One connection per address: per the client's, not the proxy's.
    let upgrade = |client: &str| {
        format!(
            "GET /ws HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nx-client: {client}"
        )
    };
    let (first, _open) = raw(addr, &upgrade("198.51.100.1")).await;
    assert_eq!(first, 101);
    assert_eq!(raw(addr, &upgrade("198.51.100.1")).await.0, 429, "a second connection from one address");
    assert_eq!(raw(addr, &upgrade("198.51.100.2")).await.0, 101, "another address behind the same proxy");
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `GET path` of the server at `addr`: its status alone.
async fn status_of(addr: SocketAddr, path: &str) -> u16 {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("the server listens");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("asked");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("answered");
    let response = String::from_utf8_lossy(&response);
    response.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status")
}

/// A client of the toy game over WebTransport, as a browser's: `Hello` on its stream, states off
/// datagrams and streams of their own, decoded as they come ([`StateDecoder::accept`]) and
/// acknowledged with the next command (or alone, [`Transported::acknowledge`]), commands as
/// datagrams with those before them.
struct Transported {
    connection: wtransport::Connection,
    send: wtransport::SendStream,
    /// Every message the server sent, from wherever it came, and whether it came on the stream
    /// (else a datagram or a stream of its own).
    messages: tokio::sync::mpsc::UnboundedReceiver<(Vec<u8>, bool)>,
    decoder: integra_protocol::StateDecoder,
    inputs: std::collections::VecDeque<Press>,
    seq: u32,
    /// The newest state decoded and not yet acknowledged.
    ack: Option<u64>,
    _readers: Vec<tokio::task::AbortHandle>,
}

impl Transported {
    async fn hello(addr: SocketAddr, auth: Auth, play: Play, found: Option<&str>) -> Transported {
        let offer = get(addr, "/webtransport").await.expect("WebTransport is offered");
        let port = offer["port"].as_u64().expect("a port") as u16;
        let hashes: Vec<wtransport::tls::Sha256Digest> = offer["hashes"]
            .as_array()
            .expect("hashes")
            .iter()
            .map(|h| {
                let hex = h.as_str().unwrap();
                let bytes: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
                wtransport::tls::Sha256Digest::new(bytes.try_into().unwrap())
            })
            .collect();
        let config = wtransport::ClientConfig::builder().with_bind_default().with_server_certificate_hashes(hashes).build();
        let endpoint = wtransport::Endpoint::client(config).expect("a client endpoint");
        let url = format!("https://127.0.0.1:{port}{}", offer["path"].as_str().unwrap());
        let connection = endpoint.connect(&url).await.expect("a WebTransport session");
        let (mut send, mut recv) = connection.open_bi().await.expect("a stream").await.expect("opened");
        let hello = ClientMsg::<Press>::Hello {
            protocol: PROTOCOL_VERSION,
            game: Toy::NAME.into(),
            schema: Toy::schema().fingerprint(),
            data: data_fingerprint(),
            auth,
            partition: None,
            play,
            found: found.map(String::from),
            state_interval: 1,
            known: Vec::new(),
        };
        send.write_all(&integra_protocol::framing::frame(&encode(&hello))).await.expect("said hello");
        let (tx, messages) = tokio::sync::mpsc::unbounded_channel();
        let mut readers = Vec::new();
        let on_stream = tx.clone();
        readers.push(
            tokio::spawn(async move {
                let mut frames = integra_protocol::framing::Frames::new(usize::MAX >> 1);
                let mut buffer = vec![0; 65536];
                while let Ok(Some(n)) = recv.read(&mut buffer).await {
                    frames.push(&buffer[..n]);
                    while let Some(message) = frames.message().unwrap() {
                        let _ = on_stream.send((message, true));
                    }
                }
            })
            .abort_handle(),
        );
        let (datagrams, c) = (tx.clone(), connection.clone());
        readers.push(
            tokio::spawn(async move {
                while let Ok(datagram) = c.receive_datagram().await {
                    let _ = datagrams.send((datagram.payload().to_vec(), false));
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
                        let _ = streams.send((bytes, false));
                    });
                }
            })
            .abort_handle(),
        );
        Transported {
            connection,
            send,
            messages,
            decoder: Default::default(),
            inputs: Default::default(),
            seq: 0,
            ack: None,
            _readers: readers,
        }
    }

    /// The next message decoded (a state to be acknowledged), with whether it came on the
    /// stream; none for a state that came too late.
    async fn next(&mut self) -> Option<(ServerMsg, bool)> {
        let (bytes, ordered) = tokio::time::timeout(PATIENCE, self.messages.recv()).await.expect("a message").expect("open");
        let message = self.decoder.accept(decode::<ServerMsg>(&bytes).expect("a server message")).expect("decoded")?;
        if matches!(message, ServerMsg::State(_)) {
            self.ack = self.decoder.newest();
        }
        Some((message, ordered))
    }

    /// Acknowledge the newest state decoded on its own, if it has not been.
    fn acknowledge(&mut self) {
        if let Some(state) = self.ack.take() {
            self.connection.send_datagram(encode(&ClientMsg::<Press>::Ack { state })).expect("acknowledged");
        }
    }

    /// Send the next command, with those before it and the acknowledgement due.
    fn input(&mut self, command: Press) {
        self.seq += 1;
        self.inputs.push_back(command);
        if self.inputs.len() > integra_protocol::INPUT_REDUNDANCY {
            self.inputs.pop_front();
        }
        let commands: Vec<Sent<Press>> = self.inputs.iter().map(|&command| command.into()).collect();
        let inputs = integra_protocol::inputs_datagram(0, self.seq, &commands, self.ack.take());
        self.connection.send_datagram(inputs).expect("sent");
    }
}

/// A client over WebTransport plays on a link that loses packets: every state it decodes decodes
/// (deltas against what it acknowledged, which the decoder holds), states come both off datagrams
/// and off streams of their own, the commands it sent all apply although datagrams were lost, and
/// a server that offers no WebTransport says so (the page falls back to the WebSocket).
#[tokio::test(flavor = "multi_thread")]
async fn webtransport_plays_through_lost_packets_and_is_not_offered_when_off() {
    let dir = temporary("webtransport");
    let addr = free_address();
    let args = |more: &[&str]| {
        let mut args = vec![
            format!("--addr={addr}"),
            format!("--worlds={}", dir.join("worlds").display()),
            format!("--control-db={}", dir.join("control.db").display()),
            format!("--www={}", dir.join("www").display()),
            "--no-record".into(),
            "--ephemeral".into(),
            "--state-hz=10".into(),
            "--sim-latency-ms=10".into(),
            "--sim-jitter-ms=10".into(),
            "--sim-loss-percent=10".into(),
        ];
        args.extend(more.iter().map(|s| s.to_string()));
        args
    };
    let server = Running::start(args(&[]));
    until("it hosts the square", || summary(addr, toy::SQUARE)).await;
    for (round, datagrams) in [true, false].into_iter().enumerate() {
        crate::net::webtransport::DATAGRAMS.store(datagrams, std::sync::atomic::Ordering::Relaxed);
        let name = format!("wes{round}");
        let place = format!("dojo{round}");
        let mut wes = Transported::hello(addr, enter(&name), new(&format!("Wes{round}")), Some(&place)).await;
        loop {
            match wes.next().await {
                Some((ServerMsg::Welcome { .. }, ordered)) => {
                    assert!(ordered, "messages come on the stream");
                    break;
                }
                Some((ServerMsg::Refused { reason, .. }, _)) => panic!("refused: {reason}"),
                _ => continue,
            }
        }
        let (mut states, mut unordered, mut acked) = (0, 0, 0u32);
        let started = Instant::now();
        let mut next_input = Instant::now();
        // A command a tick (the toy's are a tenth of a second), for three seconds.
        while Instant::now() < started + Duration::from_secs(5) {
            if wes.seq < 30 + integra_protocol::INPUT_REDUNDANCY as u32 {
                if Instant::now() >= next_input {
                    let buttons = if wes.seq % 5 == 0 { toy::PRESS } else { 0 };
                    wes.input(Press { buttons, arg: 0 });
                    next_input += Duration::from_millis(100);
                }
            } else {
                wes.acknowledge();
            }
            let Ok(Some((message, ordered))) = tokio::time::timeout(Duration::from_millis(5), wes.next()).await else {
                continue;
            };
            if let ServerMsg::State(state) = message {
                states += 1;
                acked = acked.max(state.ack);
                unordered += !ordered as u32;
            }
        }
        assert!(states > 20, "round {round}: {states} states");
        assert!(unordered > states / 2, "round {round}: states travel on their own ({unordered} of {states})");
        // The last datagrams may be lost with nothing after them; the 30th was carried by those.
        assert!(acked >= 30, "round {round}: every command applied ({acked} acknowledged)");
        wes.connection.close(wtransport::VarInt::from_u32(0), b"done");
        let _ = wes.send.finish().await;
    }
    crate::net::webtransport::DATAGRAMS.store(true, std::sync::atomic::Ordering::Relaxed);
    server.stop();

    // Off: the page is told there is none, and plays over the WebSocket.
    let server = Running::start(args(&["--no-webtransport"]));
    until("it hosts the square", || summary(addr, toy::SQUARE)).await;
    assert_eq!(status_of(addr, "/webtransport").await, 404);
    let mut kim = Client::hello(&format!("ws://{addr}/ws"), enter("kim"), new("Kim"), None, Some("dojo")).await;
    kim.welcome().await;
    kim.state().await;
    kim.close().await;
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
