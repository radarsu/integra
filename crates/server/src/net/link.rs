//! Simulated network conditions on every client's connection (testing: `--sim-latency-ms`,
//! `--sim-jitter-ms`, `--sim-loss-percent`, `--sim-kbps`), so any client, a browser or
//! `integra netcheck`, can be put on a poor link without leaving the machine.
//!
//! A WebSocket's link is TCP's: order is kept, a lost packet is sent again a retransmission
//! timeout later and holds back everything after it (head-of-line blocking), and a capped link
//! carries its bytes one after the other, so a large frame delays what follows it. WebTransport's
//! messages and content are on one QUIC stream, which is the same; but each of its states, and
//! every datagram, travels on its own ([`Schedule::datagram`], [`alone`]): a datagram that
//! loses a packet is lost, a state on a stream of its own that does is sent again a probe timeout
//! later ([`SimLink::probe_timeout`]) without holding back any other. Every delay and loss is
//! drawn as `integra_protocol::link` says, as every simulated link is.

use integra_protocol::link as sim;

use super::*;

/// How a client's link is made worse, both ways: [`Link`]'s latency and jitter, a share of packets
/// lost, and a bandwidth cap.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SimLink {
    pub link: Link,
    /// Packets lost, in percent: each costs a retransmission ([`SimLink::retransmission`]).
    pub loss_percent: f32,
    /// The most the link carries each way, in kilobits a second; 0 is no cap.
    pub kbps: u32,
}

impl SimLink {
    pub fn is_none(&self) -> bool {
        self.link.is_none() && self.loss_percent <= 0.0 && self.kbps == 0
    }

    /// How long `bytes` take to cross the capped link (none without a cap).
    pub(crate) fn transfer(&self, bytes: usize) -> Duration {
        if self.kbps == 0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(bytes as f64 * 8.0 / (self.kbps as f64 * 1000.0))
    }

    /// How long a lost packet holds the link up: TCP's retransmission timeout
    /// (`integra_protocol::link::retransmission`).
    pub(crate) fn retransmission(&self) -> Duration {
        sim::retransmission(Duration::from_millis(self.link.latency_ms), Duration::from_millis(self.link.jitter_ms))
    }

    /// How long QUIC waits before sending a lost packet again: its probe timeout, about a round
    /// trip and a half with the jitter's spread on top, at least [`MIN_PROBE_TIMEOUT`].
    pub(crate) fn probe_timeout(&self) -> Duration {
        MIN_PROBE_TIMEOUT.max(Duration::from_millis(3 * self.link.latency_ms + 4 * self.link.jitter_ms))
    }

    /// One way of this link (`integra_protocol::link`), losing packets as it does, each sent again
    /// `resend` later, drawn from `seed`.
    pub(crate) fn schedule(&self, resend: Duration, seed: u64) -> sim::Schedule<Instant> {
        self.link.schedule(seed).with_loss(self.loss_percent, resend)
    }
}

/// The fate of one WebTransport state of `bytes` written now on its own, as `schedule` (QUIC's:
/// [`SimLink::probe_timeout`] a lost packet) says: as a datagram (`datagram`) lost with any packet
/// of it, on a stream of its own sent again for every packet lost; never waiting for another.
pub(crate) fn alone(schedule: &mut sim::Schedule<Instant>, bytes: usize, datagram: bool) -> Fate {
    if schedule.is_none() {
        return Fate::Now;
    }
    let trip = schedule.trip();
    match schedule.lost(bytes) {
        0 => Fate::At(Instant::now() + trip),
        _ if datagram => Fate::Lost,
        lost => Fate::At(Instant::now() + trip + schedule.resend() * lost),
    }
}

/// What becomes of something sent on its own over a simulated link: there at once, there at a
/// moment, or lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fate {
    Now,
    At(Instant),
    Lost,
}

/// The shortest probe timeout QUIC waits for a lost packet (its granularity and acknowledgement
/// delay).
pub(crate) const MIN_PROBE_TIMEOUT: Duration = Duration::from_millis(25);

/// One direction of a client's simulated link: messages delivered in order, a lost packet sent
/// again TCP's retransmission timeout later (on a QUIC stream, WebTransport's messages, its probe
/// timeout), and datagrams each lost or not on their own.
pub(crate) struct Schedule {
    pub(crate) link: SimLink,
    stream: sim::Schedule<Instant>,
    /// When the last datagram is due: datagrams keep their order on the simulated link (each
    /// is lost or not on its own), whatever the stream holds.
    last_datagram: Instant,
}

impl Schedule {
    pub(crate) fn new(link: SimLink, seed: u64) -> Self {
        Schedule { link, stream: link.schedule(link.retransmission(), seed), last_datagram: Instant::now() }
    }

    /// The schedule of a QUIC stream (WebTransport's messages): in order, as TCP, but each lost
    /// packet costs a probe timeout.
    pub(crate) fn quic(link: SimLink, seed: u64) -> Self {
        Schedule { stream: link.schedule(link.probe_timeout(), seed), ..Schedule::new(link, seed) }
    }

    /// When a message of `bytes` sent now arrives; `None` on a link with neither delay nor loss
    /// (at once).
    pub(crate) fn due(&mut self, bytes: usize) -> Option<Instant> {
        (!self.stream.is_none()).then(|| self.stream.arrival(Instant::now(), bytes))
    }

    /// The fate of a datagram of `bytes` sent now: lost with its packet, else there after the
    /// latency and the jitter, never before the datagram before it.
    pub(crate) fn datagram(&mut self, bytes: usize) -> Fate {
        if self.stream.is_none() {
            return Fate::Now;
        }
        let trip = self.stream.trip();
        if self.stream.lost(bytes) > 0 {
            return Fate::Lost;
        }
        self.last_datagram = self.last_datagram.max(Instant::now() + trip);
        Fate::At(self.last_datagram)
    }
}

/// The capped link's sending side: frames go out one after the other, each taking its
/// [`SimLink::transfer`] time, as a socket whose buffers are full does.
pub(crate) struct Pacer {
    link: SimLink,
    free: Instant,
}

impl Pacer {
    pub(crate) fn new(link: SimLink) -> Self {
        Pacer { link, free: Instant::now() }
    }

    /// Wait until a frame of `bytes` has crossed the link.
    pub(crate) async fn carry(&mut self, bytes: usize) {
        if self.link.kbps == 0 {
            return;
        }
        self.free = self.free.max(Instant::now()) + self.link.transfer(bytes);
        sleep_until(self.free).await;
    }
}
