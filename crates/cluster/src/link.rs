//! A **link**: one secured connection between two members of the fleet, carrying calls and
//! their answers, notices and pushes, in frames.
//!
//! **What a link carries.** From the side that connected (the *client*: a node, to the control
//! plane or to another node) to the side that accepted (the *server*): a *call* (answered, by
//! id, in any order: as many may be in flight as the queue holds) or a *notice* (one way, never
//! answered). From the server to the client, unasked: a *push*. One frame is one of these, as a
//! kind byte, the call's id where it has one, and a body serialized with postcard; on the
//! plaintext stream each frame follows a big-endian 32-bit length (the bytes after it). Over
//! TCP the stream is sealed by [`crate::noise`] into records; between the halves of one process
//! ([`pair`]) it is a pipe in memory, framed the same and bounded the same, with no cipher.
//!
//! **Bounds.** A frame longer than the link kind's [`Bounds::max_frame`] is refused before it is
//! sent, and one arriving closes the link (its length is read first, so the bytes are never
//! buffered). What a side queues and has not yet written is bounded by [`Bounds::max_queued`]
//! bytes: past it, [`Caller::call`], [`Caller::notify`] and [`Session::push`] fail with
//! [`LinkError::Full`] rather than wait. A call waits for its answer at most [`CALL_TIMEOUT`]
//! (or what [`Caller::call_within`] is given). Pushes a client has not yet taken from its
//! receiver queue up to [`MAX_PUSHES`]; past that the link's reader waits for the client, which
//! holds up the answers behind them. A connection must be made within [`CONNECT_TIMEOUT`] and
//! shaken within [`crate::noise::HANDSHAKE_TIMEOUT`].
//!
//! **Latency.** Nothing waits for anything else that is not its own: a call serializes its
//! frame straight into the link's one outgoing buffer under a short lock and wakes the writer
//! task, which takes everything queued since its last wake-up and writes it in one write (so
//! what callers queued while a write was in progress goes out together, without a timer and
//! without a write per frame); `TCP_NODELAY` is set, so the kernel never holds a frame back
//! either. Calls are answered as each handler finishes, each in its own task; notices are
//! handled in the order received, one before the next frame is read (a notice's handler must
//! be quick: hand the mail over, do not wait on it), which is what keeps mail between two
//! partitions in order. Beyond the payload a frame costs no allocation: the buffers are reused,
//! and a reply is deserialized from the read buffer in place; a call costs the channel that
//! carries its answer to the caller.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::marker::PhantomData;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::{sleep, timeout};

use crate::key::FleetKey;
use crate::noise::{self, HANDSHAKE_TIMEOUT, Opener, Sealer, TAG_LEN};

/// How long a call waits for its answer before failing with [`LinkError::Timeout`].
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// How long connecting a TCP link may take (the handshake after it has its own time).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a listener rests when it could not accept before it tries again: while the system has
/// no descriptor left for who comes, they stay at the door, and trying at once would spin.
pub const ACCEPT_REST: Duration = Duration::from_secs(1);

/// The most pushes a client may leave untaken before its link waits for it.
pub const MAX_PUSHES: usize = 1024;

/// The bytes read from a connection at once (the read buffer grows past it only for a frame
/// that needs it).
const READ_CHUNK: usize = 64 * 1024;

/// The in-memory pipe's buffer, each way ([`pair`]).
const PIPE_BUFFER: usize = 256 * 1024;

/// The length prefix of a frame.
const LENGTH: usize = 4;

const CALL: u8 = 1;
const REPLY: u8 = 2;
const UNANSWERED: u8 = 3;
const NOTICE: u8 = 4;
const PUSH: u8 = 5;

/// The bounds of one kind of link ([`crate::link`] says what each bounds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// The most bytes one frame may be, after its length prefix.
    pub max_frame: usize,
    /// The most bytes a side may have queued and not yet written before it refuses more.
    pub max_queued: usize,
}

/// Why a link could not do what was asked.
#[derive(Debug)]
pub enum LinkError {
    /// The link is closed: the other side went away, or closed it, or something below failed.
    Closed,
    /// More is queued than the link's bound allows; nothing was sent.
    Full,
    /// The answer did not come within the deadline.
    Timeout,
    /// The peer is down: nothing was sent, and nothing waited ([`crate::peers`]).
    Down,
    /// The handler on the other side answered the call with nothing.
    Unanswered,
    /// A frame longer than the link's bound (the length found); nothing was sent, or the link
    /// is closed if it was the other side's.
    Oversize(usize),
    /// The other side does not hold the fleet key, or is not a member at all.
    Rejected,
    /// The other side broke the framing; the link is closed.
    Protocol(&'static str),
    Io(io::Error),
    /// A body could not be serialized, or one received could not be read as its type (another
    /// build on the other side).
    Codec(postcard::Error),
    /// The cipher failed for a reason other than a wrong key.
    Noise(snow::Error),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("the link is closed"),
            Self::Full => f.write_str("the link's queue is full"),
            Self::Timeout => f.write_str("no answer within the deadline"),
            Self::Down => f.write_str("the peer is down"),
            Self::Unanswered => f.write_str("the call was not answered"),
            Self::Oversize(n) => write!(f, "a frame of {n} bytes is over the link's bound"),
            Self::Rejected => f.write_str("the other side is not a member of the fleet"),
            Self::Protocol(what) => write!(f, "the other side broke the framing: {what}"),
            Self::Io(e) => write!(f, "{e}"),
            Self::Codec(e) => write!(f, "a body could not be coded: {e}"),
            Self::Noise(e) => write!(f, "the cipher failed: {e}"),
        }
    }
}

impl std::error::Error for LinkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Codec(e) => Some(e),
            Self::Noise(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for LinkError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<postcard::Error> for LinkError {
    fn from(e: postcard::Error) -> Self {
        Self::Codec(e)
    }
}

impl From<snow::Error> for LinkError {
    fn from(e: snow::Error) -> Self {
        Self::Noise(e)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- the link itself: one outgoing buffer, the frames in it ----

/// What both ends of a connection share with the tasks that drive it.
pub(crate) struct Link {
    bounds: Bounds,
    out: Mutex<Outgoing>,
    /// The writer's wake-up: something is queued, or the link closed.
    wake: Notify,
    closed: AtomicBool,
    on_close: Notify,
    next_id: AtomicU32,
}

struct Outgoing {
    /// Whole frames, queued and not yet taken by the writer.
    bytes: Vec<u8>,
    closed: bool,
}

/// Serializes straight into the outgoing buffer.
struct Append<'a>(&'a mut Vec<u8>);

impl postcard::ser_flavors::Flavor for Append<'_> {
    type Output = ();

    fn try_push(&mut self, data: u8) -> postcard::Result<()> {
        self.0.push(data);
        Ok(())
    }

    fn try_extend(&mut self, data: &[u8]) -> postcard::Result<()> {
        self.0.extend_from_slice(data);
        Ok(())
    }

    fn finalize(self) -> postcard::Result<()> {
        Ok(())
    }
}

impl Link {
    pub fn new(bounds: Bounds) -> Self {
        Self {
            bounds,
            out: Mutex::new(Outgoing { bytes: Vec::new(), closed: false }),
            wake: Notify::new(),
            closed: AtomicBool::new(false),
            on_close: Notify::new(),
            next_id: AtomicU32::new(1),
        }
    }

    /// Queue one frame: its kind, its id if it has one, its body serialized in place.
    fn enqueue<T: Serialize + ?Sized>(&self, kind: u8, id: Option<u32>, body: &T) -> Result<(), LinkError> {
        let mut out = lock(&self.out);
        if out.closed {
            return Err(LinkError::Closed);
        }
        if out.bytes.len() >= self.bounds.max_queued {
            return Err(LinkError::Full);
        }
        let start = out.bytes.len();
        out.bytes.extend_from_slice(&[0; LENGTH]);
        out.bytes.push(kind);
        if let Some(id) = id {
            out.bytes.extend_from_slice(&id.to_be_bytes());
        }
        if let Err(e) = postcard::serialize_with_flavor(body, Append(&mut out.bytes)) {
            out.bytes.truncate(start);
            return Err(LinkError::Codec(e));
        }
        let len = out.bytes.len() - start - LENGTH;
        if len > self.bounds.max_frame && !integra_kernel::fault!("cluster.oversize_frame_sent") {
            out.bytes.truncate(start);
            return Err(LinkError::Oversize(len));
        }
        out.bytes[start..start + LENGTH].copy_from_slice(&(len as u32).to_be_bytes());
        drop(out);
        self.wake.notify_one();
        Ok(())
    }

    /// Everything queued since the last take, swapped into `into` (which must be empty);
    /// whether the link is closed.
    fn take(&self, into: &mut Vec<u8>) -> bool {
        let mut out = lock(&self.out);
        std::mem::swap(&mut out.bytes, into);
        out.closed
    }

    fn next_id(&self) -> u32 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Close the link: what is queued is still written, then the connection is shut down;
    /// nothing more is accepted, and every call waiting fails.
    pub fn close(&self) {
        {
            let mut out = lock(&self.out);
            if out.closed {
                return;
            }
            out.closed = true;
        }
        self.closed.store(true, Ordering::Release);
        self.wake.notify_one();
        self.on_close.notify_waiters();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Resolves once the link is closed.
    pub async fn closed(&self) {
        let notified = self.on_close.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.is_closed() {
            return;
        }
        notified.await;
    }
}

// ---- the frames ----

enum Frame<'a> {
    Call { id: u32, body: &'a [u8] },
    Reply { id: u32, body: &'a [u8] },
    Unanswered { id: u32 },
    Notice { body: &'a [u8] },
    Push { body: &'a [u8] },
}

impl<'a> Frame<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, LinkError> {
        let (&kind, rest) = bytes.split_first().ok_or(LinkError::Protocol("an empty frame"))?;
        let with_id = |rest: &'a [u8]| -> Result<(u32, &'a [u8]), LinkError> {
            let (id, body) = rest.split_first_chunk::<4>().ok_or(LinkError::Protocol("a frame without its id"))?;
            Ok((u32::from_be_bytes(*id), body))
        };
        Ok(match kind {
            CALL => {
                let (id, body) = with_id(rest)?;
                Self::Call { id, body }
            }
            REPLY => {
                let (id, body) = with_id(rest)?;
                Self::Reply { id, body }
            }
            UNANSWERED => Self::Unanswered { id: with_id(rest)?.0 },
            NOTICE => Self::Notice { body: rest },
            PUSH => Self::Push { body: rest },
            _ => return Err(LinkError::Protocol("an unknown frame kind")),
        })
    }
}

/// What one side does with each frame that arrives.
trait Dispatch: Send + 'static {
    /// An error closes the link.
    fn frame(&mut self, frame: Frame<'_>) -> impl Future<Output = Result<(), LinkError>> + Send;
    /// The link closed: why, if it was not the other side closing it cleanly.
    fn closed(&mut self, error: Option<LinkError>) -> impl Future<Output = ()> + Send;
}

// ---- the tasks that drive a connection ----

/// Writes what is queued, as it is queued, in one write per wake-up.
async fn write_loop<W: AsyncWrite + Unpin>(mut writer: W, link: Arc<Link>, mut sealer: Option<Sealer>) {
    let mut plain = Vec::new();
    let mut wire = Vec::new();
    loop {
        link.wake.notified().await;
        let closed = link.take(&mut plain);
        if !plain.is_empty() {
            let written = match &mut sealer {
                Some(sealer) => {
                    wire.clear();
                    match sealer.seal(&plain, &mut wire) {
                        Ok(()) => write(&mut writer, &wire).await,
                        Err(e) => Err(e),
                    }
                }
                None => write(&mut writer, &plain).await,
            };
            plain.clear();
            if written.is_err() {
                link.close();
                return;
            }
        }
        if closed {
            let _ = writer.shutdown().await;
            return;
        }
    }
}

async fn write<W: AsyncWrite + Unpin>(writer: &mut W, bytes: &[u8]) -> Result<(), LinkError> {
    writer.write_all(bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads frames and dispatches them until the other side goes away, the link is closed, or
/// something arrives that must not; then says so to the dispatch.
async fn run_reader<R, D>(reader: R, link: Arc<Link>, opener: Option<Opener>, mut dispatch: D)
where
    R: AsyncRead + Unpin,
    D: Dispatch,
{
    let result = read_loop(reader, &link, opener, &mut dispatch).await;
    link.close();
    dispatch.closed(result.err()).await;
}

async fn read_loop<R, D>(mut reader: R, link: &Link, mut opener: Option<Opener>, dispatch: &mut D) -> Result<(), LinkError>
where
    R: AsyncRead + Unpin,
    D: Dispatch,
{
    let mut raw = vec![0u8; READ_CHUNK];
    let mut filled = 0;
    // The plaintext stream opened from the records (with a cipher; without one, `raw` is it).
    let mut plain = Vec::new();
    loop {
        if filled == raw.len() {
            raw.resize(raw.len() * 2, 0);
        }
        let n = tokio::select! {
            _ = link.closed() => return Ok(()),
            read = reader.read(&mut raw[filled..]) => read?,
        };
        if n == 0 {
            return Ok(());
        }
        filled += n;
        let used = match &mut opener {
            Some(opener) => {
                let used = open_records(opener, &raw[..filled], &mut plain)?;
                let parsed = parse_frames(&plain, link.bounds, dispatch).await?;
                plain.drain(..parsed);
                used
            }
            None => parse_frames(&raw[..filled], link.bounds, dispatch).await?,
        };
        if used > 0 {
            raw.copy_within(used..filled, 0);
            filled -= used;
        }
    }
}

/// Open every whole record at the front of `raw` into `plain`: how many bytes of `raw` that was.
fn open_records(opener: &mut Opener, raw: &[u8], plain: &mut Vec<u8>) -> Result<usize, LinkError> {
    let mut used = 0;
    while let Some((length, rest)) = raw[used..].split_first_chunk::<2>() {
        let n = usize::from(u16::from_be_bytes(*length));
        if n < TAG_LEN {
            return Err(LinkError::Protocol("a record shorter than its tag"));
        }
        let Some(record) = rest.get(..n) else { break };
        let start = plain.len();
        plain.resize(start + n, 0);
        let opened = opener.open(record, &mut plain[start..])?;
        plain.truncate(start + opened);
        used += 2 + n;
    }
    Ok(used)
}

/// Dispatch every whole frame at the front of `buffer`: how many bytes that was.
async fn parse_frames<D: Dispatch>(buffer: &[u8], bounds: Bounds, dispatch: &mut D) -> Result<usize, LinkError> {
    let mut used = 0;
    while let Some((length, rest)) = buffer[used..].split_first_chunk::<LENGTH>() {
        let len = u32::from_be_bytes(*length) as usize;
        if len + usize::from(integra_kernel::fault!("cluster.frame_at_bound_refused")) > bounds.max_frame {
            return Err(LinkError::Oversize(len));
        }
        let Some(frame) = rest.get(..len) else { break };
        dispatch.frame(Frame::parse(frame)?).await?;
        used += LENGTH + len;
    }
    Ok(used)
}

// ---- the client side ----

type Pending<Rep> = Mutex<HashMap<u32, oneshot::Sender<Result<Rep, LinkError>>>>;

/// The client side of a link: calls, notices, and whether it is still up. Clone it to call
/// from many places; the link closes when the last clone is gone, on [`Caller::close`], or
/// when the other side goes away. Dropping the push receiver only discards the pushes.
pub struct Caller<Req, Rep> {
    link: Arc<Link>,
    pending: Arc<Pending<Rep>>,
    /// Shared by every clone: the last one gone closes the link.
    guard: Arc<Guard>,
    _req: PhantomData<fn(&Req)>,
}

struct Guard(Arc<Link>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl<Req, Rep> Clone for Caller<Req, Rep> {
    fn clone(&self) -> Self {
        Self { link: self.link.clone(), pending: self.pending.clone(), guard: self.guard.clone(), _req: PhantomData }
    }
}

impl<Req, Rep> fmt::Debug for Caller<Req, Rep> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Caller").field("closed", &self.is_closed()).finish()
    }
}

impl<Req, Rep> Caller<Req, Rep> {
    pub fn is_closed(&self) -> bool {
        self.link.is_closed()
    }

    /// Resolves once the link is closed.
    pub async fn closed(&self) {
        self.link.closed().await;
    }

    /// Close the link: every call waiting fails, nothing more is sent.
    pub fn close(&self) {
        self.link.close();
    }
}

impl<Req: Serialize, Rep> Caller<Req, Rep> {
    /// Ask, and wait for the answer at most [`CALL_TIMEOUT`].
    pub async fn call(&self, request: &Req) -> Result<Rep, LinkError> {
        self.call_within(request, CALL_TIMEOUT).await
    }

    /// Ask, and wait for the answer at most `deadline`.
    pub async fn call_within(&self, request: &Req, deadline: Duration) -> Result<Rep, LinkError> {
        let id = self.link.next_id();
        let (sender, receiver) = oneshot::channel();
        lock(&self.pending).insert(id, sender);
        if let Err(e) = self.link.enqueue(CALL, Some(id), request) {
            lock(&self.pending).remove(&id);
            return Err(e);
        }
        match timeout(deadline, receiver).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(LinkError::Closed),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(LinkError::Timeout)
            }
        }
    }

    /// Say, without waiting: queued at once, or [`LinkError::Full`] when the queue is at its
    /// bound (or [`LinkError::Closed`]).
    pub fn notify(&self, request: &Req) -> Result<(), LinkError> {
        self.link.enqueue(NOTICE, None, request)
    }
}

/// A client end before its connection is attached: callers may already queue into it, and
/// what they queued goes out once it is.
pub(crate) struct ClientEnd<Rep, Push> {
    link: Arc<Link>,
    pending: Arc<Pending<Rep>>,
    pushes: mpsc::Sender<Push>,
    guard: Arc<Guard>,
}

impl<Rep, Push> ClientEnd<Rep, Push>
where
    Rep: DeserializeOwned + Send + 'static,
    Push: DeserializeOwned + Send + 'static,
{
    pub fn new(bounds: Bounds) -> (Self, mpsc::Receiver<Push>) {
        let (pushes, receiver) = mpsc::channel(MAX_PUSHES);
        let link = Arc::new(Link::new(bounds));
        let guard = Arc::new(Guard(link.clone()));
        let end = Self { link, pending: Arc::new(Mutex::new(HashMap::new())), pushes, guard };
        (end, receiver)
    }

    /// A caller on this end. The end itself keeps the link open only until it is attached:
    /// make a caller first, or the link closes as soon as nobody holds one.
    pub fn caller<Req>(&self) -> Caller<Req, Rep> {
        Caller { link: self.link.clone(), pending: self.pending.clone(), guard: self.guard.clone(), _req: PhantomData }
    }

    /// Drive the link over this connection from now on.
    pub fn attach<R, W>(self, reader: R, writer: W, sealer: Option<Sealer>, opener: Option<Opener>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        tokio::spawn(write_loop(writer, self.link.clone(), sealer));
        let dispatch = ClientDispatch { pending: self.pending, pushes: self.pushes };
        tokio::spawn(run_reader(reader, self.link, opener, dispatch));
    }

    /// Connect to `addr` and shake hands with the fleet key, then drive the link over it. A
    /// failure closes the end: everything queued is lost and every call waiting fails.
    pub async fn connect(self, addr: SocketAddr, key: &FleetKey) -> Result<(), LinkError> {
        match connect_stream(addr, key).await {
            Ok((stream, sealer, opener)) => {
                let (reader, writer) = stream.into_split();
                self.attach(reader, writer, Some(sealer), Some(opener));
                Ok(())
            }
            Err(e) => {
                self.link.close();
                let pending = std::mem::take(&mut *lock(&self.pending));
                for (_, waiting) in pending {
                    let _ = waiting.send(Err(LinkError::Closed));
                }
                Err(e)
            }
        }
    }
}

async fn connect_stream(addr: SocketAddr, key: &FleetKey) -> Result<(TcpStream, Sealer, Opener), LinkError> {
    let mut stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await.map_err(|_| LinkError::Timeout)??;
    stream.set_nodelay(true)?;
    let (sealer, opener) =
        timeout(HANDSHAKE_TIMEOUT, noise::initiate(&mut stream, key)).await.map_err(|_| LinkError::Timeout)??;
    Ok((stream, sealer, opener))
}

struct ClientDispatch<Rep, Push> {
    pending: Arc<Pending<Rep>>,
    pushes: mpsc::Sender<Push>,
}

impl<Rep, Push> Dispatch for ClientDispatch<Rep, Push>
where
    Rep: DeserializeOwned + Send + 'static,
    Push: DeserializeOwned + Send + 'static,
{
    async fn frame(&mut self, frame: Frame<'_>) -> Result<(), LinkError> {
        match frame {
            Frame::Reply { id, body } => {
                let reply = postcard::from_bytes::<Rep>(body)?;
                if let Some(waiting) = lock(&self.pending).remove(&id) {
                    let _ = waiting.send(Ok(reply));
                }
            }
            Frame::Unanswered { id } => {
                if let Some(waiting) = lock(&self.pending).remove(&id) {
                    let _ = waiting.send(Err(LinkError::Unanswered));
                }
            }
            Frame::Push { body } => {
                let push = postcard::from_bytes::<Push>(body)?;
                // A client that dropped its receiver takes no pushes, and that is its business.
                let _ = self.pushes.send(push).await;
            }
            Frame::Call { .. } | Frame::Notice { .. } => return Err(LinkError::Protocol("a call to the client side")),
        }
        Ok(())
    }

    async fn closed(&mut self, _error: Option<LinkError>) {
        let pending = std::mem::take(&mut *lock(&self.pending));
        for (_, waiting) in pending {
            let _ = waiting.send(Err(LinkError::Closed));
        }
    }
}

/// Connect to a server, shake hands with the fleet key, and drive a link over it: the caller,
/// and the pushes the server sends.
pub async fn connect<Req, Rep, Push>(
    addr: SocketAddr,
    key: &FleetKey,
    bounds: Bounds,
) -> Result<(Caller<Req, Rep>, mpsc::Receiver<Push>), LinkError>
where
    Req: Serialize,
    Rep: DeserializeOwned + Send + 'static,
    Push: DeserializeOwned + Send + 'static,
{
    let (end, pushes) = ClientEnd::new(bounds);
    let caller = end.caller();
    end.connect(addr, key).await?;
    Ok((caller, pushes))
}

// ---- the server side ----

/// What a server does with each connection: a [`Session`] per connection, and an answer to
/// each request. One handler serves every connection, so it is shared (`&self`) and must
/// synchronize what it keeps.
pub trait Handler<Req, Rep, Push>: Send + Sync + 'static {
    /// A connection opened (keep a clone of the session to push to it later).
    fn opened(&self, session: &Session<Push>) -> impl Future<Output = ()> + Send {
        let _ = session;
        async {}
    }

    /// A call or a notice: the answer to a call (`None` fails the call on the other side with
    /// [`LinkError::Unanswered`]); for a notice, whatever is answered is dropped. Calls run
    /// concurrently, each in its own task; notices run one at a time, in order, before the
    /// next frame is read.
    fn handle(&self, session: &Session<Push>, request: Req) -> impl Future<Output = Option<Rep>> + Send;

    /// The connection closed: why, if not cleanly by the other side.
    fn closed(&self, session: &Session<Push>, error: Option<LinkError>) -> impl Future<Output = ()> + Send {
        let _ = (session, error);
        async {}
    }
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// One connection, as the server side sees it: its number (unique while the process runs),
/// where it came from, and the way to push to it. Clone it to keep it.
pub struct Session<Push> {
    inner: Arc<SessionInner>,
    _push: PhantomData<fn(&Push)>,
}

struct SessionInner {
    id: u64,
    peer: Option<SocketAddr>,
    link: Arc<Link>,
}

impl<Push> Clone for Session<Push> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone(), _push: PhantomData }
    }
}

impl<Push> fmt::Debug for Session<Push> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").field("id", &self.inner.id).field("peer", &self.inner.peer).finish()
    }
}

impl<Push: Serialize> Session<Push> {
    fn new(link: Arc<Link>, peer: Option<SocketAddr>) -> Self {
        let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        Self { inner: Arc::new(SessionInner { id, peer, link }), _push: PhantomData }
    }

    pub fn id(&self) -> u64 {
        self.inner.id
    }

    /// Where the connection came from (none for an in-process [`pair`]).
    pub fn peer(&self) -> Option<SocketAddr> {
        self.inner.peer
    }

    /// Tell the client something unasked, without waiting: queued at once, or
    /// [`LinkError::Full`] when the queue is at its bound (or [`LinkError::Closed`]).
    pub fn push(&self, push: &Push) -> Result<(), LinkError> {
        self.inner.link.enqueue(PUSH, None, push)
    }

    pub fn is_closed(&self) -> bool {
        self.inner.link.is_closed()
    }

    /// Resolves once the connection is closed.
    pub async fn closed(&self) {
        self.inner.link.closed().await;
    }

    /// Close the connection: what is queued is still written.
    pub fn close(&self) {
        self.inner.link.close();
    }
}

struct ServerDispatch<H, Req, Rep, Push> {
    handler: Arc<H>,
    session: Session<Push>,
    _types: PhantomData<fn(Req) -> Rep>,
}

impl<H, Req, Rep, Push> Dispatch for ServerDispatch<H, Req, Rep, Push>
where
    H: Handler<Req, Rep, Push>,
    Req: DeserializeOwned + Send + 'static,
    Rep: Serialize + Send + 'static,
    Push: Serialize + Send + Sync + 'static,
{
    async fn frame(&mut self, frame: Frame<'_>) -> Result<(), LinkError> {
        match frame {
            Frame::Call { id, body } => {
                let request = postcard::from_bytes::<Req>(body)?;
                let handler = self.handler.clone();
                let session = self.session.clone();
                tokio::spawn(async move {
                    let link = &session.inner.link;
                    // A reply that does not fit the queue is lost, and the call times out.
                    let _ = match handler.handle(&session, request).await {
                        Some(reply) => link.enqueue(REPLY, Some(id), &reply),
                        None => link.enqueue(UNANSWERED, Some(id), &()),
                    };
                });
            }
            Frame::Notice { body } => {
                let request = postcard::from_bytes::<Req>(body)?;
                self.handler.handle(&self.session, request).await;
            }
            Frame::Reply { .. } | Frame::Unanswered { .. } | Frame::Push { .. } => {
                return Err(LinkError::Protocol("an answer or a push to the server side"));
            }
        }
        Ok(())
    }

    async fn closed(&mut self, error: Option<LinkError>) {
        self.handler.closed(&self.session, error).await;
    }
}

/// Serve one connection until it closes.
async fn serve_connection<R, W, Req, Rep, Push, H>(
    reader: R,
    writer: W,
    sealer: Option<Sealer>,
    opener: Option<Opener>,
    handler: Arc<H>,
    peer: Option<SocketAddr>,
    bounds: Bounds,
) where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
    H: Handler<Req, Rep, Push>,
    Req: DeserializeOwned + Send + 'static,
    Rep: Serialize + Send + 'static,
    Push: Serialize + Send + Sync + 'static,
{
    let link = Arc::new(Link::new(bounds));
    let session = Session::new(link.clone(), peer);
    handler.opened(&session).await;
    tokio::spawn(write_loop(writer, link.clone(), sealer));
    let dispatch = ServerDispatch { handler, session, _types: PhantomData };
    run_reader(reader, link, opener, dispatch).await;
}

/// Accept connections and serve each: a handshake with the fleet key first (a connection that
/// fails it is dropped without a word), then a link, in a task of its own. Never returns: when it
/// cannot accept (the system is out of descriptors), it says so and tries again after
/// [`ACCEPT_REST`].
pub async fn serve<Req, Rep, Push, H>(listener: TcpListener, key: FleetKey, handler: Arc<H>, bounds: Bounds) -> io::Result<()>
where
    H: Handler<Req, Rep, Push>,
    Req: DeserializeOwned + Send + 'static,
    Rep: Serialize + Send + 'static,
    Push: Serialize + Send + Sync + 'static,
{
    loop {
        let (mut stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                eprintln!("integra-cluster: cannot accept a connection now: {e}");
                sleep(ACCEPT_REST).await;
                continue;
            }
        };
        if stream.set_nodelay(true).is_err() {
            continue; // It is gone already.
        }
        let key = key.clone();
        let handler = handler.clone();
        tokio::spawn(async move {
            let Ok(Ok((sealer, opener))) = timeout(HANDSHAKE_TIMEOUT, noise::respond(&mut stream, &key)).await else {
                return;
            };
            let (reader, writer) = stream.into_split();
            serve_connection(reader, writer, Some(sealer), Some(opener), handler, Some(peer), bounds).await;
        });
    }
}

/// A client and a server in one process, with no socket and no cipher between them (a lone
/// server runs the control plane in its own process over this): the same frames, the same
/// bounds, the same semantics. Must be called within a tokio runtime.
pub fn pair<Req, Rep, Push, H>(handler: Arc<H>, bounds: Bounds) -> (Caller<Req, Rep>, mpsc::Receiver<Push>)
where
    H: Handler<Req, Rep, Push>,
    Req: Serialize + DeserializeOwned + Send + 'static,
    Rep: Serialize + DeserializeOwned + Send + 'static,
    Push: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    let (client, server) = tokio::io::duplex(PIPE_BUFFER);
    let (server_reader, server_writer) = tokio::io::split(server);
    tokio::spawn(serve_connection(server_reader, server_writer, None, None, handler, None, bounds));
    let (client_reader, client_writer) = tokio::io::split(client);
    let (end, pushes) = ClientEnd::new(bounds);
    let caller = end.caller();
    end.attach(client_reader, client_writer, None, None);
    (caller, pushes)
}
