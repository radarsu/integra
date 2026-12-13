//! Stepping the hosted partitions on the worker threads.
//!
//! **Partitions nobody is in wait.** A partition with nobody seated (no player, no bot), no event
//! queued (a join, a message, the time) and no op does not step: its tick, its recording and
//! its store stand still with it, and it goes on from there the moment anything arrives (the
//! time comes once a minute, so it steps then too). Nothing is skipped that a replay would have:
//! a recording holds the ticks that ran, in order, and a stored world is the world as it stood.
//! What a world that did not step would say again (`Hosting::messages`, `departures`, `records`:
//! pure functions of the world) is not asked of it, so nothing is sent or moved twice. Its map's
//! own time pauses meanwhile, as it does while the server is down (*Days the server was down are
//! not seen*), rather than being made up later: a burst of catch-up ticks would cost the CPU the
//! wait saved, and a partition simply stepped less often would replay the same but run its rules
//! on a rate they were not tuned for.
//!
//! **Partitions step side by side.** They are independent worlds: nothing in one reads another,
//! and everything that crosses between them (`Hosting::messages`, `departures`, records, routing)
//! is collected after every partition has stepped, on the simulation thread, in hosted order. So
//! each partition's tick (its `Authority::step`, recording, chronicle and history) is a task of
//! one batch on the server's worker threads (`integra_host::Pool`: made once, asleep between
//! ticks, the simulation thread working through the batch with as many of them as stepping has
//! been costing warrants, so one partition, or a few light ones, step right here), with exactly
//! the result it has alone: the kernel keeps no state between worlds but the content store (nodes
//! named by their bytes' hash, the same whoever puts them first) and stamps (process-wide numbers
//! that are not state). The clients' views are built on the same threads (`integra_host::Views`,
//! `replication`): every partition's at once, and the work inside one partition split as well.

use super::*;

impl<G: Observed> Hosted<G> {
    /// One tick: decide the input, step, record it, take it for the journal if the partition is
    /// stored (the bytes and hash the recording took, when it took them; `saves`), show it to the
    /// chronicler and keep it while the partition could be watched live (`watched`, `delay`).
    /// Every part is timed, the step system by system, and the tick put in its level's table
    /// (`costs`); what it cost is in `self.costs` until the next.
    pub(crate) fn tick(&mut self, watched: bool, delay: u64) -> TickInput<G::Command> {
        let mut meter = Meter::start();
        let mut costs = std::mem::take(&mut self.costs);
        let input = self.authority.step_metered(&mut meter.clock(), &mut costs.step);
        meter.stepped(&mut costs);
        self.routed = 0;
        let partition = self.authority.partition();
        let journaling = self.store.is_some();
        let recording = self.recorder.as_mut().is_some_and(|r| r.ready(partition));
        // Taken once, for the recording and the journal alike.
        let hash = (recording || journaling).then(|| partition.hash());
        if hash.is_some() {
            meter.lap(&mut costs, HASH);
        }
        let recorded = match (self.recorder.as_mut(), hash) {
            (Some(recorder), Some(hash)) if recording => {
                let recorded = recorder.record(&input, partition, hash, journaling);
                meter.lap(&mut costs, RECORD);
                recorded
            }
            _ => None,
        };
        if let Some(hash) = hash.filter(|_| journaling) {
            match recorded.map_or_else(|| JournalTick::hashed(&input, hash), Ok) {
                Ok(tick) => self.journal.push(tick),
                Err(e) => self.journal_error = Some(e.to_string()),
            }
            meter.lap(&mut costs, JOURNAL);
        }
        if let Some(c) = self.chronicler.as_mut() {
            c.observe(partition.world(), &mut self.chronicle);
            meter.lap(&mut costs, CHRONICLE);
        }
        self.history.record(&input, partition, watched, delay);
        let world = partition.world();
        while self.signals.front().is_some_and(|s| s.tick() + KEPT_SIGNAL_TICKS < world.tick()) {
            self.signals.pop_front();
        }
        // What a client may be sent of them: never the private ones (analytics' facts, read off
        // the world after the step: `analytics`).
        if !world.signals().is_empty() {
            self.signals.push_back(world.signals().without_private(world.schema()));
        }
        meter.lap(&mut costs, HISTORY);
        if let Some(tally) = &self.tally {
            meter.fold(&mut costs, tally);
        }
        self.costs = costs;
        input
    }
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// One tick of every partition that has anything to do (see the module docs), side by side;
    /// then, in hosted order, each one's input to its live screening and its ops' answers.
    pub(crate) fn step_partitions(&mut self) {
        let delay = G::watching().delay;
        let (screens, catalogue) = (&self.live_screens, &self.catalogue);
        let watched = |key: Key| screens.contains_key(&key) || catalogue.live.values().any(|l| l.partition == key);
        // A partition being watched steps whatever it holds: its screening follows it tick by tick.
        let mut stepping: Vec<(Key, bool, &mut Hosted<G>)> = Vec::new();
        for hosted in &mut self.hosted {
            let watched = watched(hosted.key);
            hosted.stepped = watched || !hosted.authority.idle();
            if hosted.stepped {
                hosted.unreported = true;
                stepping.push((hosted.key, watched, hosted));
            }
        }
        let inputs =
            self.pool.map(&self.stepping, stepping, |(key, watched, hosted)| (key, hosted.tick(watched, delay)));
        let mut answers = Vec::new();
        let mut lost = Vec::new();
        for (index, input) in inputs {
            let hosted = &mut self.hosted[index];
            if let Some(screen) = self.live_screens.get(&index)
                && screen.tx.try_send(ToScreen::Input(input.clone())).is_err()
            {
                lost.push(index);
            }
            for (asker, report) in std::mem::take(&mut hosted.asked).into_iter().zip(hosted.authority.reports()) {
                answers.push((asker, index, input.tick, report.clone().map_err(|why| (422, why))));
            }
        }
        for (asker, index, tick, answer) in answers {
            self.answer(asker, index, tick, answer);
        }
        for index in lost {
            self.lose_screen(index, "The screening fell behind");
        }
    }
}
