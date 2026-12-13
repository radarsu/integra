//! The episodes there are to watch: those going on in the hosted partitions (`Observed::episodes`,
//! asked every [`EPISODES_EVERY`] ticks), and those over that the game kept and the recordings
//! hold, newest first.
//!
//! A kept episode is written to its partition's run, a line of `episodes.jsonl` beside the inputs
//! it replays from. A server starting reads every run of the recordings' directory this build
//! can replay (`integra_host::replayable`): replays expire with the build.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use integra_kernel::{Episode, Game, Participant};

use crate::game::Key;
use integra_cluster::Shown;
use integra_protocol::Listed;
use serde::{Deserialize, Serialize};

/// How often the episodes of a partition are asked for, in ticks.
pub(crate) const EPISODES_EVERY: u64 = 15;
/// How many episodes over are listed (the newest).
const MAX_PAST: usize = 200;
/// How many replays a listing sends.
const LISTED_PAST: usize = 60;
/// The file of a run's kept episodes.
pub(crate) const EPISODES_FILE: &str = "episodes.jsonl";
/// The directory of a run's kept episodes' chronicles (`Observed::chronicler`): `<id>.jsonl`, a line
/// for each thing that happened in it.
pub(crate) const CHRONICLES_DIR: &str = "episodes";

/// An episode going on in a hosted partition.
pub(crate) struct Live {
    pub key: u64,
    pub partition: Key,
    pub episode: Episode,
    /// Everyone who has taken part so far (the game lists only those still in the world).
    pub participants: Vec<Participant>,
    /// When it began, in Unix seconds.
    pub began: u64,
}

/// An episode over, kept to replay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Kept {
    #[serde(skip)]
    pub key: u64,
    /// The run it replays from.
    #[serde(skip)]
    pub run: PathBuf,
    pub partition: String,
    pub id: u64,
    pub started: u64,
    pub ended: u64,
    pub began: u64,
    pub participants: Vec<Participant>,
    pub notable: bool,
    pub about: String,
}

/// What changed when a partition's episodes were asked for.
#[derive(Default)]
pub(crate) struct Changes {
    /// Episodes (their keys) someone new took part in, or that began.
    pub joined: Vec<u64>,
    /// Episodes over: their keys, the tick they ended, and whether they are kept.
    pub ended: Vec<(u64, u64, bool)>,
}

#[derive(Default)]
pub(crate) struct Catalogue {
    next_key: u64,
    pub live: BTreeMap<u64, Live>,
    /// Oldest first.
    pub past: VecDeque<Kept>,
}

impl Catalogue {
    /// The episodes kept by the runs in `runs` (a recordings directory: one directory per
    /// session, one per partition in it) that this build can replay.
    pub fn load<G: Game>(runs: &Path) -> Catalogue {
        let mut catalogue = Catalogue::default();
        let Ok(sessions) = fs::read_dir(runs) else { return catalogue };
        let mut kept = Vec::new();
        for session in sessions.flatten() {
            let Ok(partitions) = fs::read_dir(session.path()) else { continue };
            for run in partitions.flatten().map(|e| e.path()) {
                if integra_host::replayable::<G>(&run).is_err() {
                    continue;
                }
                let Ok(text) = fs::read_to_string(run.join(EPISODES_FILE)) else { continue };
                for line in text.lines() {
                    match serde_json::from_str::<Kept>(line) {
                        Ok(mut episode) => {
                            episode.run.clone_from(&run);
                            kept.push(episode);
                        }
                        Err(e) => eprintln!("integra-server: {}: {e}", run.join(EPISODES_FILE).display()),
                    }
                }
            }
        }
        kept.sort_by_key(|k| (k.began, k.started));
        for mut episode in kept.into_iter().rev().take(MAX_PAST).rev() {
            episode.key = catalogue.key();
            catalogue.past.push_back(episode);
        }
        catalogue
    }

    fn key(&mut self) -> u64 {
        self.next_key += 1;
        self.next_key
    }

    /// The episodes of hosted partition `partition` (named `name`) as the game lists them at
    /// `tick` (`now` in Unix seconds, ticking at `hz`); those no longer listed are over. An episode
    /// over that the game keeps, and `run` holds (the run being recorded), is kept.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        partition: Key,
        name: &str,
        episodes: Vec<Episode>,
        tick: u64,
        now: u64,
        hz: u32,
        run: Option<&Path>,
    ) -> (Changes, Vec<Kept>) {
        let mut changes = Changes::default();
        let mut listed = Vec::new();
        for episode in episodes {
            let found = self.live.iter_mut().find(|(_, l)| l.partition == partition && l.episode.id == episode.id);
            let key = match found {
                Some((&key, live)) => {
                    let mut joined = false;
                    for p in &episode.participants {
                        if let Some(known) = live.participants.iter_mut().find(|k| k.actor == p.actor) {
                            known.clone_from(p);
                        } else {
                            live.participants.push(p.clone());
                            joined = true;
                        }
                    }
                    if joined {
                        changes.joined.push(key);
                    }
                    live.episode = episode;
                    key
                }
                None => {
                    let key = self.key();
                    let ago = tick.saturating_sub(episode.started) / hz.max(1) as u64;
                    let participants = episode.participants.clone();
                    self.live
                        .insert(key, Live { key, partition, episode, participants, began: now.saturating_sub(ago) });
                    changes.joined.push(key);
                    key
                }
            };
            listed.push(key);
        }
        let over: Vec<u64> = self
            .live
            .iter()
            .filter(|(k, l)| l.partition == partition && !listed.contains(k))
            .map(|(k, _)| *k)
            .collect();
        let mut kept = Vec::new();
        for key in over {
            let live = self.live.remove(&key).expect("listed above");
            let keep = live.episode.keep && run.is_some();
            changes.ended.push((key, live.episode.last, keep));
            if let (true, Some(run)) = (keep, run) {
                let episode = Kept {
                    key,
                    run: run.to_path_buf(),
                    partition: name.to_string(),
                    id: live.episode.id,
                    started: live.episode.started,
                    ended: live.episode.last,
                    began: live.began,
                    participants: live.participants,
                    notable: live.episode.notable,
                    about: live.episode.about,
                };
                self.past.push_back(episode.clone());
                while self.past.len() > MAX_PAST {
                    self.past.pop_front();
                }
                kept.push(episode);
            }
        }
        (changes, kept)
    }

    /// Every episode, as a listing: those going on (with how many watch each), then the newest
    /// kept. `place` names a hosted partition, with the tick it is at.
    pub fn listing(
        &self,
        place: impl Fn(Key) -> Option<(String, u64)>,
        hz: u32,
        watchers: impl Fn(u64) -> u32,
    ) -> Vec<Listed> {
        let hz = hz.max(1) as u64;
        let live = self.live.values().filter_map(|l| {
            let (partition, tick) = place(l.partition)?;
            Some(Listed {
                key: l.key,
                partition,
                live: true,
                began: l.began,
                seconds: (tick.saturating_sub(l.episode.started) / hz) as u32,
                participants: l.participants.clone(),
                notable: l.episode.notable,
                about: l.episode.about.clone(),
                watchers: watchers(l.key),
            })
        });
        let past = self.past.iter().rev().take(LISTED_PAST).map(|k| Listed {
            key: k.key,
            partition: k.partition.clone(),
            live: false,
            began: k.began,
            seconds: (k.ended.saturating_sub(k.started) / hz) as u32,
            participants: k.participants.clone(),
            notable: k.notable,
            about: k.about.clone(),
            watchers: watchers(k.key),
        });
        live.chain(past).collect()
    }
}

impl Catalogue {
    /// Every episode, for the control plane (`ControlRequest::Showing`): as [`Catalogue::listing`]
    /// lists them, with this node's own keys.
    pub fn shown(
        &self,
        place: impl Fn(Key) -> Option<(String, u64)>,
        hz: u32,
        watchers: impl Fn(u64) -> u32,
    ) -> Vec<Shown> {
        self.listing(place, hz, watchers)
            .into_iter()
            .map(|l| Shown {
                key: l.key,
                partition: l.partition,
                live: l.live,
                began: l.began,
                seconds: if l.live { 0 } else { l.seconds },
                participants: l.participants,
                notable: l.notable,
                about: l.about,
                watchers: l.watchers,
            })
            .collect()
    }
}
