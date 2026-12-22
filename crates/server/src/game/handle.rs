//! The network side's only way into the simulation.

use integra_kernel::Sent;

use super::*;

pub(crate) enum ToGame {
    Join(Box<Joining>),
    Leave {
        session: u64,
        why: Ended,
    },
    Inspect {
        partition: Option<String>,
        filter: Filter,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    Status {
        reply: oneshot::Sender<Value>,
    },
    Op {
        request: OpRequest,
        reply: oneshot::Sender<OpAnswer>,
    },
    SessionOp {
        session: u64,
        id: u32,
        tool: String,
        args: String,
    },
    /// Changed data files (`live_data`): the `files` of [`LIVE_DATA_TOOL`], as text.
    LiveData {
        files: String,
    },
    /// Who an unexpired ticket this node issued admitted, and where (once).
    Redeem {
        ticket: String,
        reply: oneshot::Sender<Option<(Traveller, String)>>,
    },
    Screen {
        session: u64,
        ask: ScreenAsk,
    },
    /// The fewest ticks between states a session wants from now on.
    Rate {
        session: u64,
        interval: u32,
    },
}

/// A client to seat: `who` in `partition`, or in the place `found` says to make for it; where its
/// states, content and controls go, how to end it, what is measured of it, and whom to answer.
pub(crate) struct Joining {
    pub(crate) who: Playing,
    pub(crate) partition: String,
    pub(crate) found: Option<PartitionSpec>,
    pub(crate) rates: Rates,
    pub(crate) states: States,
    pub(crate) content: ContentOut,
    pub(crate) controls: Sender<Control>,
    pub(crate) kick: Arc<Kick>,
    pub(crate) peer: Arc<Peer>,
    pub(crate) reply: JoinReply,
}

pub(crate) struct Input<C> {
    pub(crate) session: u64,
    pub(crate) epoch: u8,
    pub(crate) seq: u32,
    pub(crate) command: Sent<C>,
    pub(crate) arrived: Instant,
}

/// Words a session said.
pub(crate) struct Said {
    pub(crate) session: u64,
    pub(crate) text: String,
}

/// The network side's only way into the simulation.
pub struct GameHandle<C> {
    pub(crate) tx: Sender<ToGame>,
    pub(crate) inputs: Sender<Input<C>>,
    pub(crate) says: Sender<Said>,
    pub(crate) stopping: Arc<AtomicBool>,
    /// Tests: stop as a crash would ([`GameHandle::crash`]).
    #[cfg(test)]
    pub(crate) crash: Arc<AtomicBool>,
    pub metrics: Arc<Metrics>,
    pub link: SimLink,
    /// Content nodes as they go on the wire, made once for every session (`ContentFrames`).
    pub frames: Arc<ContentFrames>,
    /// The operator tools ([`catalog`]), as JSON.
    pub catalog: Arc<Value>,
}

impl<C> Clone for GameHandle<C> {
    fn clone(&self) -> Self {
        GameHandle {
            tx: self.tx.clone(),
            inputs: self.inputs.clone(),
            says: self.says.clone(),
            stopping: self.stopping.clone(),
            #[cfg(test)]
            crash: self.crash.clone(),
            metrics: self.metrics.clone(),
            link: self.link,
            frames: self.frames.clone(),
            catalog: self.catalog.clone(),
        }
    }
}

impl<C: Command> GameHandle<C> {
    /// Seat a signed-in client playing `who` in `partition` (hosted here, or being made here), or
    /// in the place `found` says to make for it (founded: answered once it is hosted). Its states
    /// go to `states` (the content they name to `content`, first), and `kick` ends its session if
    /// it cannot keep up. `None` if the simulation is gone.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn join(
        &self,
        who: Playing,
        partition: String,
        found: Option<PartitionSpec>,
        rates: Rates,
        states: States,
        content: ContentOut,
        controls: Sender<Control>,
        kick: Arc<Kick>,
        peer: Arc<Peer>,
    ) -> Option<Result<Joined, NotSeated>> {
        let (reply, answer) = oneshot::channel();
        let join = ToGame::Join(Box::new(Joining {
            who,
            partition,
            found,
            rates,
            states,
            content,
            controls,
            kick,
            peer,
            reply,
        }));
        self.tx.send(join).await.ok()?;
        answer.await.ok()
    }

    /// Who the unexpired `ticket` this node issued admitted, and into which partition; none if
    /// it is unknown, used or expired (or the simulation is gone).
    pub(crate) async fn redeem(&self, ticket: String) -> Option<(Traveller, String)> {
        let (reply, answer) = oneshot::channel();
        self.tx.send(ToGame::Redeem { ticket, reply }).await.ok()?;
        answer.await.ok().flatten()
    }

    /// A command, stamped with when it came off the socket (the simulation thread only looks at
    /// its inbox once per tick, so it could not tell). Dropped unless `epoch` is the session's
    /// current one, and dropped (counted: `input_overflows`) while the inbox, everyone's, is full.
    pub fn input(&self, session: u64, epoch: u8, seq: u32, command: Sent<C>) {
        if self.inputs.try_send(Input { session, epoch, seq, command, arrived: Instant::now() }).is_err() {
            self.metrics.input_overflows.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Words the session's client said, to be said where its actor is when the simulation takes
    /// them, as its account. False if too many words from everyone are waiting already (they
    /// are dropped, like a late word in a crowd).
    pub fn say(&self, session: u64, text: String) -> bool {
        self.says.try_send(Said { session, text }).is_ok()
    }

    /// Session `session` is over, `why`.
    pub(crate) fn leave(&self, session: u64, why: Ended) {
        let _ = self.tx.try_send(ToGame::Leave { session, why });
    }

    /// The JSON view of a partition's world (the first hosted if `partition` is `None`); `Err`
    /// names a partition that is not hosted.
    pub async fn inspect(&self, partition: Option<String>, filter: Filter) -> Option<Result<Value, String>> {
        let (reply, answer) = oneshot::channel();
        self.tx.try_send(ToGame::Inspect { partition, filter, reply }).ok()?;
        answer.await.ok()
    }

    pub async fn status(&self) -> Option<Value> {
        let (reply, answer) = oneshot::channel();
        self.tx.try_send(ToGame::Status { reply }).ok()?;
        answer.await.ok()
    }

    /// Use an operator tool (`POST /api/op`); answered once it has been applied (or refused).
    /// `None` if the simulation is gone.
    pub async fn op(&self, request: OpRequest) -> Option<OpAnswer> {
        let (reply, answer) = oneshot::channel();
        self.tx.try_send(ToGame::Op { request, reply }).ok()?;
        answer.await.ok()
    }

    /// An admin client's op, as its session's actor; answered with an `OpResult` on its
    /// controls. False if the simulation cannot take it now.
    pub fn session_op(&self, session: u64, id: u32, tool: String, args: String) -> bool {
        self.tx.try_send(ToGame::SessionOp { session, id, tool, args }).is_ok()
    }

    /// Changed data files (`live_data`), for every hosted partition: whether the simulation took
    /// them (not while it is busy: offer them again), `None` once it is gone.
    pub fn live_data(&self, files: String) -> Option<bool> {
        match self.tx.try_send(ToGame::LiveData { files }) {
            Ok(()) => Some(true),
            Err(TrySendError::Full(_)) => Some(false),
            Err(TrySendError::Closed(_)) => None,
        }
    }

    /// What a session asks about watching episodes (`screenings`). False if the simulation
    /// cannot take it now.
    pub fn screen(&self, session: u64, ask: ScreenAsk) -> bool {
        self.tx.try_send(ToGame::Screen { session, ask }).is_ok()
    }

    /// The fewest ticks between states a session's client wants from now on (`ClientMsg::Rate`).
    /// False if the simulation cannot take it now.
    pub fn rate(&self, session: u64, interval: u32) -> bool {
        self.tx.try_send(ToGame::Rate { session, interval }).is_ok()
    }

    /// Save, finish the recordings, close every session and stop. The thread returns once the
    /// final saves are written.
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::Relaxed);
    }

    /// Tests: stop the simulation as if the process died: nothing more saved, no journal flushed,
    /// nothing said to the control plane.
    #[cfg(test)]
    pub(crate) fn crash(&self) {
        self.crash.store(true, Ordering::Relaxed);
        self.shutdown();
    }
}
