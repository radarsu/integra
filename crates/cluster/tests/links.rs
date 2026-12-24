//! The links end to end: over TCP with the cipher, and in one process without it.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use integra_cluster::control::{ControlPush, ControlReply, ControlRequest};
use integra_cluster::fleet::Load;
use integra_cluster::link::{self, Bounds, Caller, Handler, LinkError, Session};
use integra_cluster::peer::{PeerReply, PeerRequest};
use integra_cluster::peers::{self, NoPush, Peers};
use integra_cluster::{FleetKey, control_link};
use integra_protocol::Secret;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const BOUNDS: Bounds = Bounds { max_frame: 8 << 20, max_queued: 16 << 20 };

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Msg {
    Echo(Vec<u8>),
    /// Answered after this many milliseconds.
    Sleep(u64),
    /// Noted in the order received.
    Record(u64),
    /// Never answered (the handler waits forever).
    Never,
    /// Answered with nothing.
    Unanswered,
    Ok,
}

#[derive(Default)]
struct Echo {
    records: Mutex<Vec<u64>>,
    sessions: Mutex<Vec<Session<u64>>>,
    closed: AtomicUsize,
}

impl Handler<Msg, Msg, u64> for Echo {
    async fn opened(&self, session: &Session<u64>) {
        self.sessions.lock().unwrap().push(session.clone());
    }

    async fn handle(&self, _session: &Session<u64>, request: Msg) -> Option<Msg> {
        match request {
            Msg::Echo(bytes) => Some(Msg::Echo(bytes)),
            Msg::Sleep(ms) => {
                sleep(Duration::from_millis(ms)).await;
                Some(Msg::Sleep(ms))
            }
            Msg::Record(n) => {
                self.records.lock().unwrap().push(n);
                Some(Msg::Ok)
            }
            Msg::Never => std::future::pending().await,
            Msg::Unanswered => None,
            Msg::Ok => Some(Msg::Ok),
        }
    }

    async fn closed(&self, _session: &Session<u64>, _error: Option<LinkError>) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
}

type Client = (Caller<Msg, Msg>, mpsc::Receiver<u64>);

/// A server of `handler` on loopback with `bounds`: where it listens, and its accept task.
async fn serve(key: &FleetKey, handler: Arc<Echo>, bounds: Bounds) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let key = key.clone();
    let task = tokio::spawn(async move {
        link::serve(listener, key, handler, bounds).await.unwrap();
    });
    (addr, task)
}

async fn connect(addr: SocketAddr, key: &FleetKey, bounds: Bounds) -> Client {
    link::connect(addr, key, bounds).await.unwrap()
}

async fn until(what: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited too long for {what}");
        sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn round_trip_over_tcp() {
    let key = FleetKey::generate();
    let handler = Arc::new(Echo::default());
    let (addr, _server) = serve(&key, handler.clone(), BOUNDS).await;
    let (caller, _pushes) = connect(addr, &key, BOUNDS).await;

    assert_eq!(caller.call(&Msg::Echo(b"hello".to_vec())).await.unwrap(), Msg::Echo(b"hello".to_vec()));
    caller.notify(&Msg::Record(7)).unwrap();
    assert_eq!(caller.call(&Msg::Record(8)).await.unwrap(), Msg::Ok);
    assert_eq!(*handler.records.lock().unwrap(), vec![7, 8]);
    assert!(matches!(caller.call(&Msg::Unanswered).await, Err(LinkError::Unanswered)));
    assert!(matches!(caller.call_within(&Msg::Never, Duration::from_millis(50)).await, Err(LinkError::Timeout)));
    assert!(!caller.is_closed());
    let session = handler.sessions.lock().unwrap()[0].clone();
    assert_eq!(session.peer().map(|p| p.ip()), Some(addr.ip()));

    caller.close();
    until("the server to see the close", || handler.closed.load(Ordering::SeqCst) == 1).await;
    assert!(session.is_closed());
    assert!(matches!(caller.call(&Msg::Ok).await, Err(LinkError::Closed)));

    // The last caller gone closes its link too.
    let (caller, _pushes) = connect(addr, &key, BOUNDS).await;
    let clone = caller.clone();
    assert_eq!(clone.call(&Msg::Ok).await.unwrap(), Msg::Ok);
    drop(caller);
    assert!(!clone.is_closed());
    drop(clone);
    until("the server to see the second close", || handler.closed.load(Ordering::SeqCst) == 2).await;
}

#[tokio::test]
async fn round_trip_in_process() {
    let handler = Arc::new(Echo::default());
    let (caller, mut pushes) = link::pair(handler.clone(), BOUNDS);

    assert_eq!(caller.call(&Msg::Echo(vec![1, 2, 3])).await.unwrap(), Msg::Echo(vec![1, 2, 3]));
    caller.notify(&Msg::Record(1)).unwrap();
    assert_eq!(caller.call(&Msg::Record(2)).await.unwrap(), Msg::Ok);
    assert_eq!(*handler.records.lock().unwrap(), vec![1, 2]);
    assert!(matches!(caller.call(&Msg::Unanswered).await, Err(LinkError::Unanswered)));

    let session = handler.sessions.lock().unwrap()[0].clone();
    assert_eq!(session.peer(), None);
    session.push(&42).unwrap();
    assert_eq!(pushes.recv().await, Some(42));

    session.close();
    until("the client to see the close", || caller.is_closed()).await;
    assert_eq!(pushes.recv().await, None);
    assert!(matches!(caller.notify(&Msg::Ok), Err(LinkError::Closed)));
}

#[tokio::test]
async fn many_calls_in_flight_answered_out_of_order() {
    let key = FleetKey::generate();
    let (addr, _server) = serve(&key, Arc::new(Echo::default()), BOUNDS).await;
    let (caller, _pushes) = connect(addr, &key, BOUNDS).await;

    // The first calls sleep longest, so the answers come back in the reverse order.
    let started = Instant::now();
    let requests: Vec<_> = (0..64u64).map(|i| Msg::Sleep(64 - i)).collect();
    let answers = join_all(requests.iter().map(|request| caller.call(request))).await;
    for (i, answer) in answers.into_iter().enumerate() {
        assert_eq!(answer.unwrap(), Msg::Sleep(64 - i as u64));
    }
    // Concurrent, not one after another.
    assert!(started.elapsed() < Duration::from_millis(1500), "took {:?}", started.elapsed());
}

#[tokio::test]
async fn notices_to_one_peer_keep_their_order() {
    let key = FleetKey::generate();
    let handler = Arc::new(Echo::default());
    let (addr, _server) = serve(&key, handler.clone(), BOUNDS).await;
    let (caller, _pushes) = connect(addr, &key, BOUNDS).await;

    for i in 0..2000 {
        caller.notify(&Msg::Record(i)).unwrap();
    }
    // A call behind the notices is answered after them (notices run in order, before the
    // next frame is read).
    assert_eq!(caller.call(&Msg::Ok).await.unwrap(), Msg::Ok);
    let records = handler.records.lock().unwrap().clone();
    assert_eq!(records, (0..2000).collect::<Vec<_>>());
}

#[tokio::test]
async fn pushes_reach_the_client() {
    let key = FleetKey::generate();
    let handler = Arc::new(Echo::default());
    let (addr, _server) = serve(&key, handler.clone(), BOUNDS).await;
    let (caller, mut pushes) = connect(addr, &key, BOUNDS).await;
    assert_eq!(caller.call(&Msg::Ok).await.unwrap(), Msg::Ok);

    let session = handler.sessions.lock().unwrap()[0].clone();
    for i in 0..100 {
        session.push(&i).unwrap();
    }
    for i in 0..100 {
        assert_eq!(pushes.recv().await, Some(i));
    }
}

#[tokio::test]
async fn a_wrong_key_cannot_connect_and_learns_nothing() {
    let key = FleetKey::generate();
    let handler = Arc::new(Echo::default());
    let (addr, _server) = serve(&key, handler.clone(), BOUNDS).await;

    let wrong = FleetKey::generate();
    let result = link::connect::<Msg, Msg, u64>(addr, &wrong, BOUNDS).await;
    assert!(matches!(result, Err(LinkError::Rejected)), "{result:?}");

    // A stranger's own attempt: a handshake-shaped message under no key, and then garbage.
    // The server closes without sending a byte either time, and never opened a session.
    for message in [vec![0u8; 48], b"GET / HTTP/1.1\r\n\r\n".to_vec()] {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let mut framed = (message.len() as u16).to_be_bytes().to_vec();
        framed.extend_from_slice(&message);
        stream.write_all(&framed).await.unwrap();
        let mut received = Vec::new();
        let n = timeout(Duration::from_secs(5), stream.read_to_end(&mut received)).await.unwrap().unwrap();
        assert_eq!(n, 0, "the server answered a stranger: {received:?}");
    }
    assert!(handler.sessions.lock().unwrap().is_empty());

    // The right key still works afterwards.
    let (caller, _pushes) = connect(addr, &key, BOUNDS).await;
    assert_eq!(caller.call(&Msg::Ok).await.unwrap(), Msg::Ok);
}

#[tokio::test]
async fn an_oversize_frame_is_refused_and_closes_the_link() {
    let key = FleetKey::generate();
    let handler = Arc::new(Echo::default());
    let small = Bounds { max_frame: 1024, max_queued: 1 << 20 };
    let (addr, _server) = serve(&key, handler.clone(), small).await;

    // The sender refuses what is over its own bound, and the link stays up.
    let (caller, _pushes) = connect(addr, &key, small).await;
    assert!(matches!(caller.call(&Msg::Echo(vec![0; 2048])).await, Err(LinkError::Oversize(_))));
    assert!(matches!(caller.notify(&Msg::Echo(vec![0; 2048])), Err(LinkError::Oversize(_))));
    assert_eq!(caller.call(&Msg::Ok).await.unwrap(), Msg::Ok);

    // A receiver closes the link on one over its bound (a client with a laxer bound).
    let (lax, _pushes) = connect(addr, &key, BOUNDS).await;
    assert_eq!(lax.call(&Msg::Ok).await.unwrap(), Msg::Ok);
    let result = lax.call(&Msg::Echo(vec![0; 2048])).await;
    assert!(matches!(result, Err(LinkError::Closed)), "{result:?}");
    until("the lax link to close", || lax.is_closed()).await;
    until("the server to see the close", || handler.closed.load(Ordering::SeqCst) == 1).await;
    assert!(!caller.is_closed());
}

#[tokio::test]
async fn a_frame_larger_than_one_record_arrives_whole() {
    let key = FleetKey::generate();
    let (addr, _server) = serve(&key, Arc::new(Echo::default()), BOUNDS).await;
    let (caller, _pushes) = connect(addr, &key, BOUNDS).await;

    // Many records each way, and the records cut wherever they fall.
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    assert_eq!(caller.call(&Msg::Echo(big.clone())).await.unwrap(), Msg::Echo(big));
    assert_eq!(caller.call(&Msg::Echo(vec![7; 65519])).await.unwrap(), Msg::Echo(vec![7; 65519]));
    assert_eq!(caller.call(&Msg::Echo(vec![8; 65536])).await.unwrap(), Msg::Echo(vec![8; 65536]));
}

#[tokio::test]
async fn a_full_notify_queue_errors_instead_of_blocking() {
    let handler = Arc::new(Echo::default());
    let tight = Bounds { max_frame: 1 << 20, max_queued: 4096 };
    let (caller, _pushes) = link::pair(handler.clone(), tight);

    // The server stops reading on a notice it never finishes, so the pipe fills, then the
    // queue: from then on each notice fails at once, and nothing here ever waits.
    caller.notify(&Msg::Never).unwrap();
    let started = Instant::now();
    let mut sent = 0;
    let full = loop {
        match caller.notify(&Msg::Echo(vec![0; 1000])) {
            Ok(()) => sent += 1,
            Err(e) => break e,
        }
        assert!(sent < 100_000, "the queue never filled");
    };
    assert!(matches!(full, LinkError::Full), "{full:?}");
    assert!(sent > 0);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(caller.notify(&Msg::Ok), Err(LinkError::Full)));
    assert!(!caller.is_closed());
}

#[tokio::test]
async fn a_peer_reconnects_after_its_server_restarts() {
    let key = FleetKey::generate();
    let handler = Arc::new(Relay::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(peers::serve(listener, key.clone(), handler.clone()));

    let peers = Peers::new(key.clone());
    let admit = PeerRequest::Admit { to: "field".into(), traveller: traveller() };
    // Lazily connected on first use; what is asked while connecting goes out once it is up.
    assert_eq!(peers.call(addr, &admit).await.unwrap(), PeerReply::Admitted { ticket: Secret("field".into()) });
    peers.notify(addr, &PeerRequest::Bot { to: "a".into(), arrival: 1 }).unwrap();
    until("the notice to arrive", || handler.notices.load(Ordering::SeqCst) == 1).await;
    assert!(peers.is_up(addr));
    assert_eq!(peers.dropped(), 0);

    // The server goes down: its listener and every session.
    server.abort();
    for session in handler.sessions.lock().unwrap().drain(..) {
        session.close();
    }
    until("the peer to be down", || !peers.is_up(addr)).await;
    let started = Instant::now();
    assert!(matches!(peers.call(addr, &admit).await, Err(LinkError::Down)));
    assert!(started.elapsed() < Duration::from_millis(50), "a down peer made a caller wait");
    assert!(matches!(peers.notify(addr, &PeerRequest::Bot { to: "a".into(), arrival: 2 }), Err(LinkError::Down)));
    assert_eq!(peers.dropped(), 1);

    // It comes back on the same address, and the pool finds it by itself.
    let listener = TcpListener::bind(addr).await.unwrap();
    let _server = tokio::spawn(peers::serve(listener, key.clone(), handler.clone()));
    until("the peer to be up again", || peers.is_up(addr)).await;
    assert_eq!(peers.call(addr, &admit).await.unwrap(), PeerReply::Admitted { ticket: Secret("field".into()) });
    peers.notify(addr, &PeerRequest::Bot { to: "a".into(), arrival: 3 }).unwrap();
    until("the notice to arrive", || handler.notices.load(Ordering::SeqCst) == 2).await;

    // A peer nobody listens on is down after its first failed connection, and costs no wait.
    let nobody: SocketAddr = "127.0.0.1:1".parse().unwrap();
    assert!(peers.call(nobody, &admit).await.is_err());
    until("the absent peer to be down", || !peers.is_up(nobody)).await;
    let started = Instant::now();
    assert!(matches!(peers.call(nobody, &admit).await, Err(LinkError::Down)));
    assert!(started.elapsed() < Duration::from_millis(50));
}

#[derive(Default)]
struct Relay {
    notices: AtomicUsize,
    sessions: Mutex<Vec<Session<NoPush>>>,
}

impl Handler<PeerRequest, PeerReply, NoPush> for Relay {
    async fn opened(&self, session: &Session<NoPush>) {
        self.sessions.lock().unwrap().push(session.clone());
    }

    async fn handle(&self, _session: &Session<NoPush>, request: PeerRequest) -> Option<PeerReply> {
        match request {
            PeerRequest::Admit { to, .. } => Some(PeerReply::Admitted { ticket: Secret(to) }),
            PeerRequest::Mail { .. } | PeerRequest::Bot { .. } => {
                self.notices.fetch_add(1, Ordering::SeqCst);
                None
            }
            PeerRequest::Watch { .. } | PeerRequest::Screened { .. } => Some(PeerReply::Ok),
            PeerRequest::Screen { .. } | PeerRequest::Unwatch { .. } => None,
        }
    }
}

fn traveller() -> integra_cluster::peer::Traveller {
    integra_cluster::peer::Traveller {
        account: "ada".into(),
        account_id: 1,
        token: Secret("t".into()),
        admin: false,
        identity: 1,
        name: "Ada".into(),
        profile: Default::default(),
        record: Default::default(),
        arrival: 0,
        origin: Default::default(),
        provisional: false,
    }
}

struct Control;

impl Handler<ControlRequest, ControlReply, ControlPush> for Control {
    async fn handle(&self, session: &Session<ControlPush>, request: ControlRequest) -> Option<ControlReply> {
        match request {
            ControlRequest::Heartbeat { load } => {
                session.push(&ControlPush::Forget { identity: u64::from(load.players) }).unwrap();
                Some(ControlReply::Ok)
            }
            ControlRequest::Listing => Some(ControlReply::Json("[]".into())),
            _ => Some(ControlReply::Error("not in this test".into())),
        }
    }
}

#[tokio::test]
async fn the_control_link_carries_its_vocabulary() {
    let key = FleetKey::generate();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = tokio::spawn(control_link::serve(listener, key.clone(), Arc::new(Control)));
    let heartbeat = ControlRequest::Heartbeat { load: Load { players: 3, partitions: 1, tick_ms: 0.5 } };

    let (caller, mut pushes) = control_link::connect(addr, &key).await.unwrap();
    assert_eq!(caller.call(&heartbeat).await.unwrap(), ControlReply::Ok);
    assert_eq!(pushes.recv().await, Some(ControlPush::Forget { identity: 3 }));
    assert_eq!(caller.call(&ControlRequest::Listing).await.unwrap(), ControlReply::Json("[]".into()));

    let (lone, mut pushes) = control_link::pair(Arc::new(Control));
    assert_eq!(lone.call(&heartbeat).await.unwrap(), ControlReply::Ok);
    assert_eq!(pushes.recv().await, Some(ControlPush::Forget { identity: 3 }));
}

/// Prints the median round trip of a call, over loopback TCP with the cipher and over the
/// in-process pipe, on the multi-thread runtime a server runs. No assertion on the time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_latency() {
    let key = FleetKey::generate();
    let (addr, _server) = serve(&key, Arc::new(Echo::default()), BOUNDS).await;
    let (tcp, _pushes) = connect(addr, &key, BOUNDS).await;
    let (pipe, _pushes) = link::pair(Arc::new(Echo::default()), BOUNDS);
    for (name, caller) in [("loopback tcp", tcp), ("in-process pipe", pipe)] {
        let mut times = Vec::with_capacity(2000);
        for _ in 0..200 {
            caller.call(&Msg::Ok).await.unwrap();
        }
        for _ in 0..2000 {
            let started = Instant::now();
            caller.call(&Msg::Ok).await.unwrap();
            times.push(started.elapsed());
        }
        times.sort();
        println!(
            "{name}: median round trip {:?} (p90 {:?}, p99 {:?})",
            times[times.len() / 2],
            times[times.len() * 9 / 10],
            times[times.len() * 99 / 100]
        );
    }
}

#[tokio::test]
async fn a_frame_as_long_as_the_bound_is_carried() {
    let bounds = Bounds { max_frame: 64, max_queued: 1 << 20 };
    let (caller, _pushes) = link::pair(Arc::new(Echo::default()), bounds);
    // A call's frame: its kind, its id, the variant, the length and the bytes; its answer's the same.
    let at_bound = Msg::Echo(vec![7; 64 - 7]);
    assert_eq!(caller.call(&at_bound).await.unwrap(), at_bound);
    assert!(matches!(caller.call(&Msg::Echo(vec![7; 64 - 6])).await, Err(LinkError::Oversize(_))), "one past it");
    assert!(!caller.is_closed());
}

/// Runs itself again in a process that may have few files open, where the system soon has no
/// descriptor left for who connects.
#[cfg(unix)]
#[tokio::test]
async fn a_listener_that_could_not_accept_accepts_again() {
    const FEW: &str = "INTEGRA_TEST_FEW_DESCRIPTORS";
    if std::env::var_os(FEW).is_none() {
        let alone = std::process::Command::new("sh")
            .args(["-c", "ulimit -n 64 && exec \"$0\" --exact a_listener_that_could_not_accept_accepts_again"])
            .arg(std::env::current_exe().unwrap())
            .env(FEW, "1")
            .output()
            .unwrap();
        assert!(alone.status.success(), "{}", String::from_utf8_lossy(&alone.stdout));
        return;
    }
    let key = FleetKey::generate();
    let (addr, server) = serve(&key, Arc::new(Echo::default()), BOUNDS).await;
    let mut files = Vec::new();
    while let Ok(file) = std::fs::File::open("/dev/null") {
        files.push(file);
    }
    // Room for the client's end, none for the server's.
    files.pop();
    let connecting = tokio::spawn(async move { connect(addr, &key, BOUNDS).await });
    sleep(Duration::from_millis(200)).await;
    assert!(!server.is_finished(), "the listener is gone for good");
    assert!(!connecting.is_finished());

    files.clear();
    let (caller, _pushes) = connecting.await.unwrap();
    assert_eq!(caller.call(&Msg::Ok).await.unwrap(), Msg::Ok);
}
