//! Ending one client's session from anywhere, and the slot its states go through.

use super::*;

/// A session's slot for its newest state: its socket writer takes what is there when it can, so a
/// state handed over before the writer took the one before replaces it.
pub struct States {
    slot: watch::Sender<Option<Outgoing>>,
}

/// A state on its way to a client's writer: what it says (`head`; how it travelled is the
/// writer's to say), its snapshot as it was cut (shared with the encoder, which keeps it as a
/// baseline: never copied), when the tick it was built on started and when it was handed over
/// (what `Travel::held_ms` and the writer's wait are measured from).
#[derive(Clone)]
pub struct Outgoing {
    pub head: Head,
    pub cut: Arc<Cut>,
    pub started: Instant,
    pub handed: Instant,
}

impl States {
    pub fn channel() -> (States, watch::Receiver<Option<Outgoing>>) {
        let (slot, receiver) = watch::channel(None);
        (States { slot }, receiver)
    }

    /// Hand the state that says `head` and holds `cut`, built on the tick that started at
    /// `started`, to the writer.
    pub fn send(&self, head: Head, cut: Arc<Cut>, started: Instant) {
        self.slot.send_replace(Some(Outgoing { head, cut, started, handed: Instant::now() }));
    }

    /// [`States::send`] of a state that came as a message (from another node), which says
    /// nothing of its snapshot's sections: they are read.
    pub fn send_message(&self, state: StateMsg, started: Instant) {
        self.send(Head::of(&state, state.travel), Arc::new(Cut::new(state.snapshot)), started);
    }

    /// Empty the slot: what was in it is of a world the client no longer gets states of.
    pub fn clear(&self) {
        self.slot.send_replace(None);
    }

    pub fn is_closed(&self) -> bool {
        self.slot.is_closed()
    }
}

/// A way to end one client's session from anywhere (the simulation thread, a newer sign-in).
pub struct Kick {
    notify: Notify,
    ending: Mutex<Option<Ending>>,
}

/// How a session is ended from outside.
#[derive(Clone)]
pub(crate) enum Ending {
    /// With a `Refused` that says why.
    Refused(Refusal, String),
    /// With this message last (a `Redirect`: the client goes on on another server).
    Last(ServerMsg),
    /// Quietly: the server is going away, and the client will see the socket close.
    Closed,
}

impl Kick {
    pub fn new() -> Arc<Kick> {
        Arc::new(Kick { notify: Notify::new(), ending: Mutex::new(None) })
    }

    /// End the session (the first reason given is the one the client hears).
    pub fn kick(&self, kind: Refusal, reason: impl Into<String>) {
        self.end(Ending::Refused(kind, reason.into()));
    }

    /// End the session with `message` as the last thing its client hears (unless it was ended
    /// already).
    pub(crate) fn finish(&self, message: ServerMsg) {
        self.end(Ending::Last(message));
    }

    /// End the session without a word (the server is shutting down).
    pub fn close(&self) {
        self.end(Ending::Closed);
    }

    fn end(&self, ending: Ending) {
        self.ending.lock().unwrap().get_or_insert(ending);
        self.notify.notify_one();
    }

    /// Resolves once the session is to end: with the last message to send its client, or
    /// nothing.
    pub async fn kicked(&self) -> Option<ServerMsg> {
        self.notify.notified().await;
        match self.ending.lock().unwrap().clone() {
            Some(Ending::Refused(kind, reason)) => Some(ServerMsg::Refused { kind, reason }),
            Some(Ending::Last(message)) => Some(message),
            Some(Ending::Closed) | None => None,
        }
    }
}
