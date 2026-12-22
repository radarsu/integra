//! Each client's states: its view of its partition, after the content it names, at a rate of its
//! own.
//!
//! **A state rate per session.** A client asks for the fewest ticks between its states
//! (`Hello::state_interval`, `ClientMsg::Rate`: a weak device asks for fewer states); the server
//! never sends faster than that, nor than its own `--state-hz` ([`Config::state_every`]). Its
//! writer says how the link copes ([`LinkHealth`]: states it had to drop for newer ones, state
//! writes that ran long), and once a second [`Rate::adapt`] slows the session's states down a
//! tick when the link was strained ([`STRAINED`]), and speeds them back up a tick after
//! [`RECOVER_SECONDS`] healthy seconds in a row, never past what the client asked for nor beyond
//! [`MAX_STATE_INTERVAL`]. The client is told every change (`ServerMsg::Rate`) before the states
//! at the new rate. A session's states go on the ticks its interval divides, so sessions at the
//! same rate share each partition's preparation (`Game::replication`).
//!
//! **Views are built over cores.** On a state tick each due session is sent the content it is
//! owed first, here; then the views of every due session of every partition (its snapshot, and
//! the signals it may know of) are built at once on the worker threads (`integra_host::Views`,
//! `--threads`), and each state is queued here after, in session order.

use super::*;

/// Strikes in one second (states dropped, state writes that ran long) that slow a session's
/// states down a tick.
pub(crate) const STRAINED: u32 = 2;
/// Seconds in a row without a strike before a session's states speed back up a tick.
pub(crate) const RECOVER_SECONDS: u32 = 5;

/// What the client and the content it holds want of its states, from its `Hello`.
pub struct Rates {
    /// The fewest ticks between its states it asked for.
    pub wanted: u32,
    /// The content it holds already.
    pub known: Vec<ContentHash>,
}

/// A session's state rate ([module docs](self)).
pub(crate) struct Rate {
    /// The fewest ticks between states the client asked for.
    pub(crate) wanted: u32,
    /// The ticks between the states it is sent now.
    pub(crate) interval: u32,
    /// Healthy seconds in a row.
    pub(crate) healthy: u32,
    pub(crate) health: Arc<LinkHealth>,
}

impl Rate {
    /// A session whose client wants `wanted` ticks between states, on a server that sends at
    /// most every `fastest`.
    pub(crate) fn new(wanted: u32, fastest: u32) -> Rate {
        let mut rate = Rate { wanted, interval: 0, healthy: 0, health: Arc::default() };
        rate.ask(wanted, fastest);
        rate
    }

    /// The client asks for `wanted` from now on: the rate starts there (or at the server's
    /// fastest).
    pub(crate) fn ask(&mut self, wanted: u32, fastest: u32) {
        self.wanted = wanted.clamp(1, MAX_STATE_INTERVAL);
        self.interval = self.floor(fastest);
        self.healthy = 0;
    }

    fn floor(&self, fastest: u32) -> u32 {
        self.wanted.max(fastest).min(MAX_STATE_INTERVAL)
    }

    /// Whether this session is sent a state on tick count `ticks`.
    pub(crate) fn due(&self, ticks: u64) -> bool {
        ticks.is_multiple_of(self.interval as u64)
    }

    /// Once a second: follow what the writer saw of the link since the last call. The new
    /// interval if it changed (to tell the client), else `None`.
    pub(crate) fn adapt(&mut self, fastest: u32) -> Option<u32> {
        let strikes = self.health.dropped.swap(0, Ordering::Relaxed) + self.health.slow.swap(0, Ordering::Relaxed);
        let before = self.interval;
        let floor = self.floor(fastest);
        if strikes >= STRAINED {
            self.healthy = 0;
            self.interval = (self.interval + 1).min(MAX_STATE_INTERVAL);
        } else if strikes == 0 {
            self.healthy += 1;
            if self.healthy >= RECOVER_SECONDS && self.interval > floor {
                self.interval -= 1;
                self.healthy = 0;
            }
        }
        self.interval = self.interval.max(floor);
        (self.interval != before).then_some(self.interval)
    }
}

/// Why a session cannot be sent its state.
pub(crate) type Unsent = (u64, Refusal, String);

/// What a state tick's replication took, by part ([`Server::send_states`]): the content owed,
/// and how the views were built (`integra_host::Built`).
#[derive(Default)]
pub(crate) struct Replicated {
    pub(crate) content: Duration,
    pub(crate) views: Built,
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Build and queue the state of every client due one on tick count `ticks` ([`Rate::due`]),
    /// which started at `started`: its view of its partition, after the content it names that it
    /// has not been sent (`roots`: each partition's), with the signals of every tick since its
    /// last state that its view lets it know, and its ack, queue and worst margin since its last
    /// state. The views of every partition (snapshots and signals) are cut on the worker threads
    /// ([`Views`]), all at once, while this thread waits; every other part runs here, client after
    /// client in session order. Returns the sessions that cannot be sent theirs, and why, and what
    /// the parts took.
    pub(crate) fn send_states(
        &mut self,
        roots: &[Vec<ContentHash>],
        ticks: u64,
        started: Instant,
    ) -> (Vec<Unsent>, Replicated) {
        let mut spent = Replicated::default();
        let mut unsent = Vec::new();
        let mut owed = Vec::new();
        let mut jobs = Vec::new();
        for (&id, session) in &mut self.sessions {
            // While it watches, its states are the screening's.
            if session.screening.is_some() || !session.rate.due(ticks) {
                continue;
            }
            let at = Instant::now();
            let at_world = self.hosted.position(session.partition).expect("a session plays in a hosted partition");
            let sent = send_content(session, id, &roots[at_world]);
            spent.content += at.elapsed();
            if let Err(why) = sent {
                unsent.push(why);
                continue;
            }
            // The signals of every tick since its last state, as its view lets it know them.
            let batches = self.hosted[session.partition].signals.iter().filter(|s| s.tick() >= session.signals_from);
            owed.push(id);
            jobs.push(Job::new(at_world, session.actor, &mut session.view, batches.collect()));
        }
        let worlds: Vec<&World> = self.hosted.iter().map(|h| h.authority.partition().world()).collect();
        spent.views = self.views.build::<G>(&self.pool, &worlds, &mut jobs);
        // Each snapshot with the marks its view's cache has of it: what the session's encoder
        // tells the sections it need not read by.
        let built: Vec<(Cut, Vec<u8>)> =
            jobs.into_iter().map(|job| (Cut::marked(job.snapshot, job.marks), job.signals)).collect();
        for (id, (cut, signals)) in owed.into_iter().zip(built) {
            let session = self.sessions.get_mut(&id).expect("owed a state above");
            if let Err(why) = send_state(session, id, &self.hosted[session.partition], cut, signals, started) {
                unsent.push(why);
            }
        }
        (unsent, spent)
    }
}

/// Send `session` the content `named` (its partition's roots) names that it lacks, if its roots
/// changed since its last state.
fn send_content(session: &mut Session, id: u64, named: &[ContentHash]) -> Result<(), Unsent> {
    let missing = session.known.missing(named);
    if missing.is_empty() {
        return Ok(());
    }
    session
        .content
        .send(missing)
        .map_err(|why| (id, Refusal::SlowLink, format!("your connection could not take the world in time ({why})")))
}

/// Queue `session`'s state of the tick that started at `started`, in `hosted`: its view's
/// snapshot (`cut`) and the `signals` it may know of since its last state, as the worker threads
/// built them.
fn send_state<G: Game>(
    session: &mut Session,
    id: u64,
    hosted: &Hosted<G>,
    cut: Cut,
    signals: Vec<u8>,
    started: Instant,
) -> Result<(), Unsent> {
    let authority = &hosted.authority;
    session.signals_from = authority.partition().tick();
    if cut.snapshot().len() > MAX_SNAPSHOT_BYTES {
        let why = format!(
            "your view of `{}` is {} bytes, more than a state may carry ({MAX_SNAPSHOT_BYTES})",
            hosted.name,
            cut.snapshot().len()
        );
        return Err((id, Refusal::Oversize, why));
    }
    let margin = session.margin.take();
    if let Some(margin) = margin {
        session.commands.margin.record((margin.max(0.0) * 1000.0) as u64);
        session.commands.late_states += (margin < 0.0) as u64;
    }
    let head = Head {
        ack: authority.acked(session.actor),
        asked: authority.asked(session.actor),
        queued: authority.queued(session.actor),
        buffered_ms: margin.unwrap_or(integra_protocol::LATE_MARGIN_MS),
        travel: Travel::default(),
    };
    if let Err(why) = session.content.send_signals(signals) {
        let why = format!("your connection could not take the game's events in time ({why})");
        return Err((id, Refusal::SlowLink, why));
    }
    session.rate.health.publish();
    session.states.send(head, Arc::new(cut), started);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strain(rate: &Rate, dropped: u32, slow: u32) {
        rate.health.dropped.store(dropped, Ordering::Relaxed);
        rate.health.slow.store(slow, Ordering::Relaxed);
    }

    #[test]
    fn a_strained_link_is_sent_fewer_states_and_a_healthy_one_gets_them_back() {
        let mut rate = Rate::new(1, 2);
        assert_eq!(rate.interval, 2, "never faster than the server sends");
        strain(&rate, STRAINED, 0);
        assert_eq!(rate.adapt(2), Some(3));
        strain(&rate, 1, 1);
        assert_eq!(rate.adapt(2), Some(4));
        strain(&rate, 100, 100);
        assert_eq!(rate.adapt(2), None, "at most MAX_STATE_INTERVAL");
        assert_eq!(rate.interval, MAX_STATE_INTERVAL);
        // A strike short of strained neither slows nor counts as healthy.
        strain(&rate, 1, 0);
        assert_eq!(rate.adapt(2), None);
        for _ in 1..RECOVER_SECONDS {
            assert_eq!(rate.adapt(2), None);
        }
        assert_eq!(rate.adapt(2), Some(3), "back up a tick after healthy seconds in a row");
        for _ in 0..10 * RECOVER_SECONDS {
            rate.adapt(2);
        }
        assert_eq!(rate.interval, 2, "never faster than the server's fastest");
    }

    #[test]
    fn never_faster_than_the_client_asked() {
        let mut rate = Rate::new(4, 1);
        for _ in 0..10 * RECOVER_SECONDS {
            assert_eq!(rate.adapt(1), None);
        }
        rate.ask(1, 1);
        assert_eq!(rate.interval, 1);
        assert!(rate.due(7) && Rate::new(2, 1).due(8) && !Rate::new(2, 1).due(7));
    }
}
