//! Why an entity did what it did at a moment of a recording ([`Run::why`], `integra why`): the
//! run replayed from the snapshot before the moment with a sink of notes attached
//! (`integra_kernel::notes`), and what the rules said about it, topic by topic.
//!
//! Nothing is kept while the game plays: a recording replays bit for bit, so its notes are heard
//! only when asked, of the moments asked about.

use std::fs;

use integra_kernel::{EntityId, Game, Note, Notes, Partition};
use serde::Serialize;

use crate::record::snapshot_path;
use crate::run::{Run, RunError};

/// How far back a history is told unless asked ([`Ask::since`]), in seconds of the game.
pub const HISTORY_SECONDS: u64 = 30;

/// What is asked of a recording: why `entity` is as it is at `tick`, since when, on which topic.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub entity: EntityId,
    /// The tick whose step is the last heard (default: the run's last).
    pub tick: Option<u64>,
    /// The first tick of the history told (default: [`HISTORY_SECONDS`] before `tick`).
    pub since: Option<u64>,
    /// One topic alone (`"hunt"`), else every one.
    pub topic: Option<String>,
}

/// What the rules said about an entity, as of a tick.
#[derive(Clone, Debug, Serialize)]
pub struct Why {
    pub entity: EntityId,
    /// The last tick heard: what is said here is as of its step.
    pub tick: u64,
    /// The first tick of the history.
    pub since: u64,
    /// The first tick heard (the snapshot the replay began from): what was said before it is not
    /// known, so a word said since then may have been said before (`or_earlier`).
    pub heard_from: u64,
    /// Whether the entity is in the world after `tick`'s step.
    pub exists: bool,
    /// What is so at `tick`: each topic's last word, the oldest first.
    pub now: Vec<Said>,
    /// Everything said from `since` to `tick`, the oldest first.
    pub history: Vec<Said>,
    /// Every topic heard of it, whether asked for or not.
    pub topics: Vec<&'static str>,
    /// Notes dropped to keep within the sink's bound (none but in a very long history).
    pub dropped: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// One thing said ([`Note`]).
#[derive(Clone, Debug, Serialize)]
pub struct Said {
    pub topic: &'static str,
    pub text: String,
    /// The first tick it was said on, the last, and on how many.
    pub from: u64,
    pub to: u64,
    pub times: u64,
    /// The entities it names, for a tool to link.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<EntityId>,
    /// Said on the first tick heard: it may have been said before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub or_earlier: bool,
}

impl<G: Game> Run<G> {
    /// Why `ask.entity` is as it is at `ask.tick`: the run replayed from the last snapshot at or
    /// before `ask.since`, its notes about the entity heard through `ask.tick`'s step.
    pub fn why(&self, ask: &Ask) -> Result<Why, RunError> {
        let (start, end) = (self.start_tick(), self.end_tick());
        if end == start {
            return Err(RunError::OutOfRange("this run stepped no tick".into()));
        }
        let tick = ask.tick.unwrap_or(end - 1);
        if !(start..end).contains(&tick) {
            return Err(RunError::OutOfRange(format!("tick {tick} was not stepped in this run ({start}..{end})")));
        }
        let since =
            ask.since.unwrap_or(tick.saturating_sub(HISTORY_SECONDS * u64::from(G::TICK_HZ))).clamp(start, tick);
        let from = *self
            .snapshots
            .iter()
            .rev()
            .find(|&&t| t <= since)
            .ok_or_else(|| RunError::Format("no snapshot".into()))?;
        let mut partition = Partition::<G>::from_snapshot(&fs::read(snapshot_path(&self.dir, from))?)?;
        let notes = Notes::about(ask.entity);
        partition.keep_notes(notes.clone());
        for input in &self.inputs[(from - start) as usize..=(tick - start) as usize] {
            partition.step(input);
        }
        let exists = partition.world().contains(ask.entity);
        Ok(explain(&notes, ask, Heard { tick, since, from, exists }))
    }
}

/// When notes were heard, for [`explain`].
#[derive(Clone, Copy, Debug)]
pub struct Heard {
    /// The last tick heard, the first of the history, and the first heard.
    pub tick: u64,
    pub since: u64,
    pub from: u64,
    /// Whether the entity is in the world after `tick`'s step.
    pub exists: bool,
}

/// What `notes` say about `ask.entity` as of `heard.tick` ([`Run::why`]; a session hearing its
/// own notes, `integra rpc`'s `why`).
pub fn explain(notes: &Notes, ask: &Ask, heard: Heard) -> Why {
    let all: Vec<Note> = notes.of(ask.entity).into_iter().filter(|n| n.from <= heard.tick).collect();
    let mut topics: Vec<&'static str> = Vec::new();
    for note in &all {
        if !topics.contains(&note.topic) {
            topics.push(note.topic);
        }
    }
    let asked: Vec<&Note> = all.iter().filter(|n| ask.topic.as_deref().is_none_or(|t| n.topic == t)).collect();
    let said = |n: &Note| Said {
        topic: n.topic,
        text: n.text.clone(),
        from: n.from,
        to: n.to.min(heard.tick),
        times: n.times,
        names: n.names(),
        or_earlier: n.from == heard.from,
    };
    // Each topic's last word, in the order those were first said.
    let mut now: Vec<&Note> = Vec::new();
    for note in &asked {
        match now.iter_mut().find(|n| n.topic == note.topic) {
            Some(last) => *last = note,
            None => now.push(note),
        }
    }
    now.sort_by_key(|n| (n.from, n.to));
    let history = asked.iter().filter(|n| n.to >= heard.since).map(|n| said(n)).collect::<Vec<_>>();
    let hint = match (&ask.topic, asked.is_empty()) {
        (_, false) => None,
        (Some(topic), true) if !all.is_empty() => {
            Some(format!("nothing about `{topic}` was noted of {}; there is: {}", ask.entity, topics.join(", ")))
        }
        _ => Some(format!(
            "nothing was noted of {} from tick {} to {}{}: a rule says why with `World::note`",
            ask.entity,
            heard.from,
            heard.tick,
            if heard.exists { "" } else { ", and it is not in the world then" }
        )),
    };
    Why {
        entity: ask.entity,
        tick: heard.tick,
        since: heard.since,
        heard_from: heard.from,
        exists: heard.exists,
        now: now.into_iter().map(said).collect(),
        history,
        topics,
        dropped: notes.dropped(),
        hint,
    }
}

#[cfg(test)]
mod tests {
    use integra_kernel::{ActorId, Event, TickInput};
    use integra_toy::{PRESS, Press, Toy};

    use super::*;
    use crate::Recorder;

    /// Actor 1 joins with an identity at tick 2 and holds one command from 3 to 11 (it acts
    /// once: the toy lets the repeats go by), another from 12 on; actor 2 joins with none at 6.
    /// A snapshot every 5 ticks.
    fn played(dir: &std::path::Path) -> Run<Toy> {
        let _ = fs::remove_dir_all(dir);
        let mut p = Partition::<Toy>::new(0);
        let mut recorder = Recorder::create(dir, &p, Some(0), 5, "test").unwrap();
        for tick in 0..20 {
            let mut input = TickInput::new(tick);
            match tick {
                2 => {
                    let mut join = Event::join(ActorId(1));
                    if let Event::Join { identity, .. } = &mut join {
                        *identity = 9;
                    }
                    input.events.push(join);
                }
                6 => input.events.push(Event::join(ActorId(2))),
                _ => {}
            }
            if tick >= 3 {
                input.set_command(ActorId(1), Press { buttons: PRESS, arg: if tick < 12 { 1 } else { 2 } });
            }
            p.step(&input);
            recorder.record(&input, &p).unwrap();
        }
        recorder.finish(&p).unwrap();
        Run::open(dir).unwrap()
    }

    fn texts(said: &[Said]) -> Vec<(&str, &str, u64, u64, u64)> {
        said.iter().map(|s| (s.topic, s.text.as_str(), s.from, s.to, s.times)).collect()
    }

    const SEATED: &str = "seats actor 1 (identity 9) in seat 0";
    const NOBODY: &str = "seats nobody for actor 2: it has no identity";
    const IGNORED: &str = "ignores actor 1's command: the same as its last, which acted once";
    const ACTS_1: &str = "acts on actor 1's new command: buttons 0b1, arg 1";
    const ACTS_2: &str = "acts on actor 1's new command: buttons 0b1, arg 2";

    #[test]
    fn a_moment_of_a_run_is_explained_by_what_its_rules_said_then() {
        let dir = std::env::temp_dir().join(format!("integra-host-why-{}", std::process::id()));
        let run = played(&dir);
        let ask = |tick: u64, since: Option<u64>, topic: Option<&str>| {
            let topic = topic.map(String::from);
            run.why(&Ask { entity: EntityId::WORLD, tick: Some(tick), since, topic }).unwrap()
        };

        // At tick 8: each topic's last word, and since when; everything said since the start.
        let why = ask(8, None, None);
        assert_eq!((why.tick, why.since, why.heard_from, why.exists), (8, 0, 0, true));
        assert_eq!(texts(&why.now), [("press", IGNORED, 4, 8, 5), ("seat", NOBODY, 6, 6, 1)]);
        assert_eq!(
            texts(&why.history),
            [
                ("seat", SEATED, 2, 2, 1),
                ("press", ACTS_1, 3, 3, 1),
                ("press", IGNORED, 4, 8, 5),
                ("seat", NOBODY, 6, 6, 1)
            ]
        );
        assert_eq!(why.topics, ["seat", "press"]);
        assert!(why.hint.is_none());

        // At tick 15: the command changed at 12 and acted; its repeats were let go by from 13.
        let why = ask(15, None, Some("press"));
        assert_eq!(texts(&why.now), [("press", IGNORED, 13, 15, 3)]);
        assert_eq!(
            texts(&why.history),
            [
                ("press", ACTS_1, 3, 3, 1),
                ("press", IGNORED, 4, 11, 8),
                ("press", ACTS_2, 12, 12, 1),
                ("press", IGNORED, 13, 15, 3)
            ]
        );
        assert_eq!(why.topics, ["seat", "press"], "every topic heard, whatever was asked");

        // Since 12: heard from the snapshot at 10; what was said then may have been said before.
        let why = ask(15, Some(12), None);
        assert_eq!((why.since, why.heard_from), (12, 10));
        assert_eq!(texts(&why.history), [("press", ACTS_2, 12, 12, 1), ("press", IGNORED, 13, 15, 3)]);
        assert_eq!(texts(&why.now), [("press", IGNORED, 13, 15, 3)]);
        let why = ask(11, Some(10), None);
        assert_eq!(texts(&why.now), [("press", IGNORED, 10, 11, 2)]);
        assert!(why.now[0].or_earlier, "{:?}", why.now);

        // Nothing about a topic said: what there is.
        let why = ask(8, None, Some("door"));
        assert!(why.now.is_empty() && why.hint.as_deref().is_some_and(|h| h.contains("seat, press")), "{why:?}");
        // Of an entity nobody spoke of.
        let why = run.why(&Ask { entity: EntityId(99), tick: Some(8), ..Ask::default() }).unwrap();
        assert!(!why.exists && why.hint.as_deref().is_some_and(|h| h.contains("not in the world")), "{why:?}");
        assert!(run.why(&Ask { entity: EntityId::WORLD, tick: Some(20), ..Ask::default() }).is_err(), "never stepped");
        let _ = fs::remove_dir_all(&dir);
    }

    /// The notes heard change nothing: a run replays to the hashes it recorded with a sink on.
    #[test]
    fn a_run_replayed_with_its_notes_heard_reaches_every_recorded_hash() {
        let dir = std::env::temp_dir().join(format!("integra-host-why-hashes-{}", std::process::id()));
        let run = played(&dir);
        let mut p = Partition::<Toy>::from_snapshot(&fs::read(snapshot_path(&dir, 0)).unwrap()).unwrap();
        let notes = Notes::new();
        p.keep_notes(notes.clone());
        for (input, &(tick, hash)) in run.inputs.iter().zip(&run.hashes) {
            p.step(input);
            assert_eq!((p.tick(), p.hash()), (tick, hash));
        }
        assert!(notes.len() >= 3, "{notes:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}
