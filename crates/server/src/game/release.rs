//! Letting go of partitions hosted on demand that nobody needs any more.
//!
//! A partition hosted on demand (an instance the rules sent someone to, a level an operator
//! visited) is *vacant* while nobody is seated in it (no player, no bot), it calls nobody home
//! (`Hosting::homes`: a battle still holding a place for a player whose connection dropped is not
//! vacant), nothing is queued for its next tick, nobody waits to leave it for a partition being
//! made, and no admission's ticket names it. Once it has been vacant for [`LET_GO_AFTER`]
//! (checked about once a second) it is let go: saved first if it is kept (`Instance::keep`, on a
//! server keeping worlds), its episodes going on ended (kept ones written with its run), its live
//! screening stopped, its recording finished, and the partition dropped; the control plane hears
//! it is let go (`Unhosted`) when it was hosted under a lease. The next departure there builds it
//! again, or loads what was saved, and records it as a new run beside the last (`recording`);
//! building it ahead of travellers (`prewarm`) waits `prewarm::COOL_DOWN` first. An instance
//! built ahead that nobody entered is vacant from the start, so it is let go the same way.
//!
//! The save of a kept instance goes through the writer thread like every other (its journal
//! flushed, then a last snapshot, `saves`): this thread never waits for it. Should the writer be
//! behind, letting go waits for the next check; hosting it again before the save is written loads
//! it only once it is (`Server::written`).

use super::*;

/// How long a partition hosted on demand stays hosted once it is vacant (see the module docs).
pub(crate) const LET_GO_AFTER: Duration = Duration::from_secs(30);

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Whether `hosted` is vacant (see the module docs).
    pub(crate) fn vacant(&self, hosted: &Hosted<G>) -> bool {
        hosted.on_demand
            && hosted.authority.idle()
            && hosted.asked.is_empty()
            && !self.sessions.values().any(|s| s.partition == hosted.key)
            && !self.building.iter().any(|b| b.waiting.iter().any(|w| w.from() == Some(hosted.key)))
            && !self.parked.iter().any(|p| p.bound.from() == Some(hosted.key))
            && !self.tickets.values().any(|t| t.partition == hosted.name)
            && G::homes(hosted.authority.partition().world()).is_empty()
    }

    /// Let go every partition that has been vacant for [`LET_GO_AFTER`], at the server's tick
    /// `ticks`. Fails only if the save writer has stopped.
    pub(crate) fn release(&mut self, ticks: u64, writes: &Writes) -> Result<(), SaveError> {
        self.written.retain(|_, written| !written.is_set());
        let grace = LET_GO_AFTER.as_secs() * G::TICK_HZ.max(1) as u64;
        let mut due = Vec::new();
        for key in self.hosted.keys() {
            let vacant = self.vacant(&self.hosted[key]);
            let hosted = &mut self.hosted[key];
            if !vacant {
                hosted.vacant_since = None;
                continue;
            }
            let since = *hosted.vacant_since.get_or_insert(ticks);
            if ticks.saturating_sub(since) >= grace {
                due.push(key);
            }
        }
        for key in due {
            let name = self.hosted[key].name.clone();
            self.let_go(key, writes)?;
            if self.hosted.get(key).is_none() {
                self.cooling.insert(name, ticks);
            }
        }
        Ok(())
    }

    /// Let partition `key` go now (see the module docs). Kept while the writer's queue is full.
    pub(crate) fn let_go(&mut self, key: Key, writes: &Writes) -> Result<(), SaveError> {
        let hosted = &self.hosted[key];
        let name = hosted.name.clone();
        if let Some(store) = &hosted.store {
            let written = Done::new();
            let stored = Stored::of(hosted.authority.partition(), hosted.level.as_deref(), store.epoch());
            if !writes.offer(Save::Close(name.clone(), stored, written.clone()))? {
                eprintln!("integra-server: letting `{name}` go waits: the disk is behind");
                return Ok(());
            }
            self.written.insert(name.clone(), written);
        }
        if let Some(epoch) = hosted.epoch {
            self.to_fleet(ToFleet::Notice(ControlRequest::Unhosted { partition: name.clone(), epoch }));
        }
        let hosted = self.drop_hosted(key);
        let saved = hosted.store.as_ref().map_or(String::new(), |s| format!(", saved to {s}"));
        println!(
            "integra-server: let `{name}` go at tick {} (nobody needed it{saved}; {} hosted)",
            hosted.authority.partition().tick(),
            self.hosted.len()
        );
        Ok(())
    }

    /// Stop hosting partition `key`, without saving it: its episodes going on are over (those
    /// the game keeps go into its run), its live screening stops, its recording is finished. The
    /// partition is handed back.
    pub(crate) fn drop_hosted(&mut self, key: Key) -> Hosted<G> {
        let hosted = &self.hosted[key];
        let name = hosted.name.clone();
        let world = hosted.authority.partition().world();
        let run = hosted.recorder.as_ref().and_then(Recording::dir).map(Path::to_path_buf);
        let (_, kept) =
            self.catalogue.update(key, &name, Vec::new(), world.tick(), unix_now(), G::TICK_HZ, run.as_deref());
        self.lose_screen(key, "That place is no longer there to watch");
        let mut hosted = self.hosted.remove(key);
        for episode in kept {
            let line = serde_json::to_string(&episode).expect("an episode is JSON");
            let chronicle = hosted.chronicle.take(episode.id);
            if let Some(recorder) = hosted.recorder.as_mut() {
                recorder.episode(episode.id, line, chronicle);
            }
        }
        if let Some(recorder) = hosted.recorder.take() {
            recorder.finish(hosted.authority.partition());
        }
        self.directory.retain(|report| report.name != name);
        self.released += 1;
        self.hosting_changed();
        hosted
    }
}
