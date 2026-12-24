//! The load test's client: the same for every server, which says back what it is told.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::task::JoinSet;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use crate::{Failure, transport};

/// So many connections, each saying `rate` messages of `bytes` a second for `seconds`; at a rate
/// of 0 each says the next as soon as it has heard the last.
#[derive(Clone, Copy)]
pub struct Shape {
    pub connections: usize,
    pub rate: u64,
    pub seconds: u64,
    pub bytes: usize,
}

/// What the connections found together.
struct Tally {
    began: Instant,
    /// Nothing before this is measured, nothing is said after `until`.
    from: Instant,
    until: Instant,
    sent: AtomicU64,
    /// Round trips by their length, in buckets a 32nd of it wide.
    trips: Vec<AtomicU64>,
}

impl Tally {
    fn now(&self) -> u64 {
        self.began.elapsed().as_nanos() as u64
    }

    fn note(&self, back: &[u8]) {
        if Instant::now() < self.from {
            return;
        }
        let said = u64::from_le_bytes(back[..8].try_into().unwrap());
        let took = self.now().saturating_sub(said).max(32);
        let shift = 63 - took.leading_zeros() as u64 - 5;
        self.trips[(shift * 32 + (took >> shift) - 32) as usize].fetch_add(1, Ordering::Relaxed);
    }

    fn say(&self, bytes: usize) -> Vec<u8> {
        let mut message = vec![0; bytes.max(8)];
        message[..8].copy_from_slice(&self.now().to_le_bytes());
        if Instant::now() >= self.from {
            self.sent.fetch_add(1, Ordering::Relaxed);
        }
        message
    }

    /// The round trip `share` of all were no longer than, in milliseconds.
    fn quantile(&self, share: f64) -> f64 {
        let all: u64 = self.trips.iter().map(|n| n.load(Ordering::Relaxed)).sum();
        let mut left = (all as f64 * share).ceil() as u64;
        for (i, n) in self.trips.iter().enumerate() {
            let n = n.load(Ordering::Relaxed);
            if n >= left && n > 0 {
                let (shift, step) = (i as u64 / 32, i as u64 % 32);
                return ((32 + step) << shift) as f64 / 1e6;
            }
            left -= n;
        }
        0.0
    }
}

/// The process's memory in bytes and the processor time it had, in seconds.
fn process(pid: u32) -> Result<(u64, f64), Failure> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:")).ok_or("no VmRSS")?;
    let memory: u64 = line.split_whitespace().nth(1).ok_or("no VmRSS")?.parse()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let fields: Vec<&str> = stat.rsplit(')').next().ok_or("no stat")?.split_whitespace().collect();
    let ticks: u64 = fields[11].parse::<u64>()? + fields[12].parse::<u64>()?;
    Ok((memory * 1024, ticks as f64 / 100.0))
}

pub async fn run(carrier: &str, port: u16, hash: &str, pid: u32, shape: Shape) -> Result<(), Failure> {
    let (memory_before, _) = process(pid)?;
    let opening = Instant::now();
    let mut sockets = Vec::new();
    let mut sessions = Vec::new();
    // A few dozen at once: how fast doors open is no part of this.
    for batch in (0..shape.connections).collect::<Vec<_>>().chunks(32) {
        let mut opening = JoinSet::new();
        for _ in batch {
            // Each with a socket of its own, as players have: what a server says in a burst to all of
            // them does not have to fit one.
            let endpoint = if carrier == "ws" { None } else { Some(transport::endpoint(hash)?) };
            opening.spawn(async move {
                Ok::<_, Failure>(match endpoint {
                    None => (Some(connect_async(format!("ws://127.0.0.1:{port}/ws")).await?.0), None),
                    Some(endpoint) => {
                        let connection = endpoint.connect(format!("https://127.0.0.1:{port}/wt")).await?;
                        let stream = connection.open_bi().await?.await?;
                        (None, Some((endpoint, connection, stream)))
                    }
                })
            });
        }
        while let Some(opened) = opening.join_next().await {
            let (socket, session) = opened??;
            sockets.extend(socket);
            sessions.extend(session);
        }
    }
    let opened = opening.elapsed();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (memory_open, _) = process(pid)?;

    let began = Instant::now();
    let tally = Arc::new(Tally {
        began,
        from: began + Duration::from_secs(1),
        until: began + Duration::from_secs(1 + shape.seconds),
        sent: AtomicU64::new(0),
        trips: (0..64 * 32).map(|_| AtomicU64::new(0)).collect(),
    });
    let mut talking = JoinSet::new();
    let gap = Duration::from_nanos(1_000_000_000 / shape.rate.max(1));
    let first = |i: usize| began + gap.mul_f64(i as f64 / shape.connections as f64);
    for (i, socket) in sockets.into_iter().enumerate() {
        let (tally, start) = (tally.clone(), first(i));
        talking.spawn(async move {
            let (mut send, mut hear) = socket.split();
            if shape.rate == 0 {
                while Instant::now() < tally.until {
                    if send.send(Message::Binary(tally.say(shape.bytes).into())).await.is_err() {
                        return;
                    }
                    // Past the pings of who asks whether we are there.
                    let back = loop {
                        match hear.next().await {
                            Some(Ok(Message::Binary(back))) => break back,
                            Some(Ok(_)) => {}
                            _ => return,
                        }
                    };
                    tally.note(&back);
                }
                return;
            }
            let saying = async {
                let mut ticks = tokio::time::interval_at(start.into(), gap);
                while Instant::now() < tally.until {
                    ticks.tick().await;
                    if send.send(Message::Binary(tally.say(shape.bytes).into())).await.is_err() {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            };
            let hearing = async {
                while let Some(Ok(message)) = hear.next().await {
                    if let Message::Binary(back) = message {
                        tally.note(&back);
                    }
                }
            };
            tokio::select! { () = saying => {}, () = hearing => {} }
        });
    }
    let on_stream = carrier == "wt-stream";
    for (i, (endpoint, connection, (mut send, mut recv))) in sessions.into_iter().enumerate() {
        let (tally, start) = (tally.clone(), first(i));
        talking.spawn(async move {
            let _endpoint = endpoint;
            // The server waits for the stream every session has.
            if transport::say(&mut send, &tally.say(shape.bytes)).await.is_err() || transport::hear(&mut recv).await.is_err() {
                return;
            }
            if shape.rate == 0 {
                while Instant::now() < tally.until {
                    let message = tally.say(shape.bytes);
                    let back = if on_stream {
                        if transport::say(&mut send, &message).await.is_err() {
                            return;
                        }
                        transport::hear(&mut recv).await.ok()
                    } else {
                        let _ = connection.send_datagram(&message);
                        let wait = tokio::time::timeout(Duration::from_millis(500), connection.receive_datagram());
                        wait.await.ok().and_then(Result::ok).map(|d| d.payload().to_vec())
                    };
                    if let Some(back) = back {
                        tally.note(&back);
                    }
                }
                return;
            }
            let saying = async {
                let mut ticks = tokio::time::interval_at(start.into(), gap);
                while Instant::now() < tally.until {
                    ticks.tick().await;
                    let message = tally.say(shape.bytes);
                    if on_stream {
                        if transport::say(&mut send, &message).await.is_err() {
                            return;
                        }
                    } else {
                        let _ = connection.send_datagram(&message);
                    }
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            };
            let hearing = async {
                if on_stream {
                    while let Ok(back) = transport::hear(&mut recv).await {
                        tally.note(&back);
                    }
                } else {
                    while let Ok(back) = connection.receive_datagram().await {
                        tally.note(&back.payload());
                    }
                }
            };
            tokio::select! { () = saying => {}, () = hearing => {} }
        });
    }
    tokio::time::sleep_until(tally.from.into()).await;
    let (_, time_from) = process(pid)?;
    tokio::time::sleep_until(tally.until.into()).await;
    let (memory_busy, time_until) = process(pid)?;
    while talking.join_next().await.is_some() {}

    let back: u64 = tally.trips.iter().map(|n| n.load(Ordering::Relaxed)).sum();
    let sent = tally.sent.load(Ordering::Relaxed);
    let each = |memory: u64| memory.saturating_sub(memory_before) as f64 / shape.connections as f64 / 1024.0;
    println!(
        "{carrier:9} {:5} connections in {:4.1} s, {:4.1} KiB each ({:4.1} busy) | {:7.0} msg/s, {:.2}% back | \
         ms p50 {:.3} p99 {:.3} p99.9 {:.3} max {:.3} | {:4.1} us of processor each",
        shape.connections,
        opened.as_secs_f64(),
        each(memory_open),
        each(memory_busy),
        back as f64 / shape.seconds as f64,
        100.0 * back as f64 / sent.max(1) as f64,
        tally.quantile(0.5),
        tally.quantile(0.99),
        tally.quantile(0.999),
        tally.quantile(1.0),
        (time_until - time_from) * 1e6 / back.max(1) as f64,
    );
    Ok(())
}
