//! What the operator API says about this node and the partitions it hosts, and the network
//! telemetry a recorded session keeps (`telemetry`).

use super::*;

/// Where the network telemetry goes in a session's recording ([`Server::telemetry`]).
pub const TELEMETRY_FILE: &str = "network.jsonl";

impl<G: Observed + Hosting + Toolkit> Server<G> {
    pub(crate) fn status(&self) -> Value {
        let partitions: Vec<Value> = self
            .hosted
            .iter()
            .map(|h| {
                let partition = h.authority.partition();
                let connected: Vec<Value> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.partition == h.key)
                    .map(|(id, s)| {
                        json!({
                            "session": id,
                            "actor": s.actor,
                            "account": s.account,
                            "character": s.name,
                            "content_bytes": s.content.sent.load(Ordering::Relaxed),
                            "content_known": s.known.len(),
                            "network": s.peer.status(s.since.elapsed().as_secs_f64(), h.authority.counts(s.actor), &s.commands),
                        })
                    })
                    .collect();
                json!({
                    "name": h.name,
                    "key": h.key.0,
                    "tick": partition.tick(),
                    "hash": partition.hash(),
                    "connected": connected,
                    "actors": h.authority.actors().collect::<Vec<_>>(),
                    "summary": G::summary(partition.world()),
                    "recording": h.recorder.as_ref().and_then(Recording::dir).map(|dir| dir.display().to_string()),
                    "store_epoch": h.store.as_ref().map(|s| s.epoch().0),
                    "on_demand": h.on_demand,
                    "founded": h.founded,
                    "epoch": h.epoch.map(|e| e.0),
                    "unhosting": h.unhosting.is_some(),
                    "last_save_tick": h.last_saved,
                })
            })
            .collect();
        json!({
            "game": G::NAME,
            "me": self.me.as_ref().map(|me| json!({ "node": me.node.0, "region": me.region.name })),
            "tick_hz": G::TICK_HZ,
            "state_hz": G::TICK_HZ / self.state_every,
            "connected": self.sessions.len(),
            "network": {
                "wire_bytes": self.metrics.wire_bytes.load(Ordering::Relaxed),
                "full_snapshot_bytes": self.metrics.full_bytes.load(Ordering::Relaxed),
                "frames": self.metrics.frames.load(Ordering::Relaxed),
                "coalesced_states": self.metrics.coalesced.load(Ordering::Relaxed),
                "input_overflows": self.metrics.input_overflows.load(Ordering::Relaxed),
                "content_bytes": self.metrics.content_bytes.load(Ordering::Relaxed),
            },
            "ticks": self.metrics.ticks.lock().unwrap().status(),
            "rules": self.rules.status(&self.hosted),
            "content": { "nodes": content::usage().0, "bytes": content::usage().1 },
            "screenings": {
                "episodes": self.catalogue.live.len(),
                "replays_kept": self.catalogue.past.len(),
                "live": self.live_screens.len(),
                "replaying": self.replays.len(),
                "watching": self.sessions.values().filter(|s| s.screening.is_some()).count(),
            },
            "partitions": partitions,
            "let_go": self.released,
            "building": self.building.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
            "tickets": self.tickets.len(),
            "moving_away": self.away.len(),
        })
    }

    /// A line of every window (`telemetry`) into the session's recording, [`TELEMETRY_FILE`]: the
    /// ticks' parts and every client's link, commands and states since the line before; and
    /// beside it one into [`RULES_FILE`]: what every level's rules cost in the window (`costs`).
    pub(crate) fn telemetry(&mut self, writes: &Writes) {
        let ticks = self.metrics.ticks.lock().unwrap().take_window();
        let mut rules = self.rules.take_window(&self.hosted);
        let Some(dir) = &self.record else { return };
        let tick = self.hosted.first().map(|h| h.authority.partition().tick());
        rules["unix"] = json!(unix_now());
        rules["tick"] = json!(tick);
        rules["window_seconds"] = json!(TELEMETRY_EVERY);
        if !writes.offer(Save::Telemetry(dir.join(RULES_FILE), rules.to_string())).unwrap_or(false) {
            eprintln!("integra-server: a line of rule costs was dropped: the writer is behind");
        }
        let sessions: Vec<Value> = self
            .sessions
            .iter_mut()
            .map(|(id, s)| {
                let hosted = &self.hosted[s.partition];
                json!({
                    "session": id,
                    "account": s.account,
                    "character": s.name,
                    "partition": hosted.name,
                    "actor": s.actor,
                    "window": s.peer.take_window(hosted.authority.counts(s.actor), &mut s.commands),
                })
            })
            .collect();
        let line = json!({
            "unix": unix_now(),
            "tick": tick,
            "window_seconds": TELEMETRY_EVERY,
            "partitions": self.hosted.len(),
            "let_go": self.released,
            "ticks": ticks,
            "sessions": sessions,
        });
        if !writes.offer(Save::Telemetry(dir.join(TELEMETRY_FILE), line.to_string())).unwrap_or(false) {
            eprintln!("integra-server: a line of network telemetry was dropped: the writer is behind");
        }
    }
}
