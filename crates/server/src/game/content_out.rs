//! Content nodes for clients: what each session was sent, the budget of what waits for its socket, and the store's collection.

use super::*;

/// How many collections (about one a second) a node a connection was sent may go unnamed before
/// it is forgotten as sent: half of what a client keeps an unnamed node for
/// (`content::RETAIN_EPOCHS`), so a node named again is sent again before the client could have
/// dropped it.
pub const FORGET_COLLECTIONS: u64 = content::RETAIN_EPOCHS / 2;

/// Content nodes for one client, children first, to go out before the state that follows them.
pub type ContentBatch = Vec<(ContentHash, Node)>;

/// What content a connection holds, as far as the server can tell: the nodes it was sent (or said
/// it holds), each with the collection that last named it, and the roots it was last sent content
/// for. A session's is aged by the store's collections ([`Server::collect`]), a screening's
/// watcher's by the screening's own, about as often, whatever the replay's speed; either way a
/// node unnamed for [`FORGET_COLLECTIONS`] is forgotten.
#[derive(Clone, Default)]
pub struct Known {
    sent: hashbrown::HashMap<ContentHash, u64>,
    /// Collections so far.
    collection: u64,
    /// The roots of the last state it was sent content for: while they stay the same, nothing new
    /// can be missing.
    named: Vec<ContentHash>,
}

impl Known {
    /// A connection that says it holds `roots`, and everything under them.
    pub(crate) fn holding(roots: &[ContentHash]) -> Known {
        let held = roots.iter().copied().chain(content::reachable(roots).into_iter().map(|(hash, _)| hash));
        Known { sent: held.map(|hash| (hash, 0)).collect(), ..Known::default() }
    }

    /// The same knowledge, for another world shown on the same connection (a screening's): what
    /// was sent keeps its age, and the next roots are checked whole.
    pub(crate) fn fork(&self) -> Known {
        Known { named: Vec::new(), ..self.clone() }
    }

    /// How many nodes it holds.
    pub fn len(&self) -> usize {
        self.sent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sent.is_empty()
    }

    /// Check the next roots whole (it was shown another world meanwhile).
    pub(crate) fn recheck(&mut self) {
        self.named.clear();
    }

    /// The nodes `roots` name that the connection lacks, children first (none if they are the
    /// roots it was last sent content for), known as sent from now on. Knowing a parent lets
    /// `content::missing` skip its whole subtree, so a parent's knowledge expires no later than
    /// any child's.
    pub(crate) fn missing(&mut self, roots: &[ContentHash]) -> ContentBatch {
        if self.named == roots {
            return Vec::new();
        }
        let missing = content::missing(roots, |h| self.sent.contains_key(&h));
        for (hash, node) in &missing {
            let named =
                node.children.iter().filter_map(|child| self.sent.get(child)).copied().min().unwrap_or(self.collection);
            self.sent.insert(*hash, named);
        }
        self.named = roots.to_vec();
        missing
    }

    /// One collection: the nodes `named` says are named now are refreshed, and those unnamed for
    /// [`FORGET_COLLECTIONS`] forgotten (the next roots then checked whole).
    pub(crate) fn collect(&mut self, named: impl Fn(&ContentHash) -> bool) {
        self.collection += 1;
        let collection = self.collection;
        let before = self.sent.len();
        self.sent.retain(|hash, at| {
            if named(hash) {
                *at = collection;
            }
            *at + FORGET_COLLECTIONS > collection
        });
        if self.sent.len() != before {
            self.named.clear();
        }
    }
}

/// One connection's content budget, shared by the simulation channel, delayed outbox and
/// frame currently being written. Dequeuing content does not release its byte reservation.
pub(crate) const MAX_QUEUED_CONTENT: usize = 256 * 1024 * 1024;
pub(crate) const CONTENT_BATCHES: usize = 120;
/// How many batches of signals (one a state) may wait for a session's writer: far more than a
/// link that still writes leaves waiting before its write deadline ends it.
pub(crate) const SIGNAL_BATCHES: usize = 1024;

pub struct QueuedContent {
    pub(crate) nodes: ContentBatch,
    pub(crate) size: usize,
    pub(crate) _permit: OwnedSemaphorePermit,
}

/// Where a session's content goes: to its socket writer, in order with its states (whatever the
/// simulation sent on `nodes` before a state is written before that state), and how many bytes of
/// it the writer has sent; and the signals of its states (`signals`: what the simulation sent
/// there before a state goes out with that state, or the next one written if it is dropped). A
/// screening holds a copy (`screenings`).
#[derive(Clone)]
pub struct ContentOut {
    pub(crate) nodes: Sender<QueuedContent>,
    pub(crate) budget: Arc<Semaphore>,
    pub sent: Arc<AtomicU64>,
    pub(crate) signals: Sender<Vec<u8>>,
}

impl ContentOut {
    pub fn channel() -> (Self, Receiver<QueuedContent>, Receiver<Vec<u8>>) {
        let (nodes, receiver) = channel(CONTENT_BATCHES);
        let (signals, signal_receiver) = channel(SIGNAL_BATCHES);
        (
            Self {
                nodes,
                budget: Arc::new(Semaphore::new(MAX_QUEUED_CONTENT)),
                sent: Arc::new(AtomicU64::new(0)),
                signals,
            },
            receiver,
            signal_receiver,
        )
    }

    /// Queue the signals of the state about to be published (encoded batches, `Signals::encode`),
    /// without blocking the simulation; nothing to queue if there are none. A full queue means
    /// the writer stopped writing.
    pub fn send_signals(&self, signals: Vec<u8>) -> Result<(), &'static str> {
        if signals.is_empty() {
            return Ok(());
        }
        self.signals.try_send(signals).map_err(|_| "signal queue is full")
    }

    /// Reserve before enqueueing, without blocking the simulation. A full queue ends the
    /// session before a state can name content that was not queued successfully.
    pub fn send(&self, nodes: ContentBatch) -> Result<(), &'static str> {
        let size = nodes
            .iter()
            .try_fold(0usize, |total, (_, node)| {
                total.checked_add(node.bytes.len())?.checked_add(node.children.len().checked_mul(16)?)?.checked_add(16)
            })
            .ok_or("content batch too large")?;
        let count = u32::try_from(size).map_err(|_| "content batch too large")?;
        let permit = self.budget.clone().try_acquire_many_owned(count).map_err(|_| "content queue is full")?;
        self.nodes.try_send(QueuedContent { nodes, size, _permit: permit }).map_err(|_| "content queue is full")
    }
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Collect the content store with every hosted partition's `roots`, and age what each
    /// session was sent ([`Known::collect`]): nodes its displayed partition still names are named
    /// now. While screening, the home partition must not refresh this knowledge: the client may
    /// collect home content while it displays the screening's world instead.
    pub(crate) fn collect(&mut self, roots: &[Vec<ContentHash>]) {
        content::collect(&roots.concat());
        self.frames.retain(content::contains);
        let mut reachable: Vec<(Key, hashbrown::HashSet<ContentHash>)> = Vec::new();
        for (index, roots) in self.hosted.keys().into_iter().zip(roots) {
            if self.sessions.values().any(|s| s.partition == index && s.screening.is_none() && !s.known.is_empty()) {
                reachable.push((index, content::reachable(roots).into_iter().map(|(h, _)| h).collect()));
            }
        }
        for session in self.sessions.values_mut() {
            let named = reachable
                .iter()
                .find(|(index, _)| *index == session.partition && session.screening.is_none())
                .map(|(_, named)| named);
            session.known.collect(|hash| named.is_some_and(|named| named.contains(hash)));
        }
    }
}
