//! Which levels of each look's surface maps the GPU holds, by what the screen needs of it
//! ([`Sharpness`]).
//!
//! A look's maps come in a few sizes ([`Level`]: a texture tier, each its own file), the smallest
//! of them its **tail**, held for as long as the look is: a crowd of looks costs a crowd of tails,
//! small. Finer levels are held by need, within a budget in bytes (above the tails): a look
//! needs the size at which a texel of its maps covers a pixel where it is seen largest (the
//! caller's measure: the pixels a metre of it covers on screen over the maps' texels a metre
//! of its surface), foreseen a moment ahead from how fast that has been growing ([`Tuning::ahead_s`]:
//! walking up to someone, the next level is there when it is wanted). What the budget cannot
//! hold goes to those that need it most: a look gives up a level only to one that needs clearly
//! more than it does ([`Tuning::rather`]), and keeps its level until it needs clearly less
//! ([`Tuning::keep`]) and has held it a while ([`Tuning::dwell_ms`]), so a crowd milling about
//! does not make levels come and go. Changes begin a few a second at most
//! ([`Tuning::changes_per_s`]); a look waits for one to end before the next begins.
//!
//! The caller carries each change out (fetches the maps of the level, puts them on the GPU,
//! fading new levels in and old out so none is seen to come or go) and says when it is done
//! ([`Sharpness::done`]) or could not be ([`Sharpness::abandon`]). A level's bytes count against
//! the budget from when its change begins to when the one leaving it is done, so what is held
//! never passes the budget, even while maps are swapped.
//!
//! Nothing here fetches, uploads or reads a clock; the keys are the caller's.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How [`Sharpness`] is tuned: a game's data (Shinobi Society's `data/characters/sharpness.json`).
/// Every field has a default (`#[serde(default)]`), so data names only what it tunes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    /// How finely a look wears its maps is measured over all but the coarsest share of its
    /// textured surface (`integra_model::tiers::uv_per_metre`): what is left out may look a
    /// little softer than the rest close up.
    pub coarse: f32,
    /// How far ahead a look's need is foreseen from how it has been growing (s).
    pub ahead_s: f32,
    /// Over how long that growth is averaged (s).
    pub trend_s: f32,
    /// How much coarser than the screen needs a level may be and still be enough (levels): a
    /// texel spread over at most 2^this pixels.
    pub slack: f32,
    /// How far below the next smaller level a look's need must be before it gives a level up
    /// (levels).
    pub keep: f32,
    /// How much more a look must need than the one whose level it would take (levels).
    pub rather: f32,
    /// How long a look keeps a level it changed to before it may give it up (ms).
    pub dwell_ms: f64,
    /// Changes begun a second at most, and at once after a quiet while.
    pub changes_per_s: f32,
    pub burst: f32,
    /// How fast new levels fade in and old ones out on screen (levels a second).
    pub fade: f32,
    /// The bytes finer levels than the tails may take (`loading::sharpness_budget`): MB per GB of
    /// the device's memory, within a floor and a cap (MB).
    pub budget_mb_per_gb: f64,
    pub budget_mb: [f64; 2],
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning {
            coarse: 0.25,
            ahead_s: 0.5,
            trend_s: 0.25,
            slack: 0.25,
            keep: 0.5,
            rather: 0.5,
            dwell_ms: 2_000.0,
            changes_per_s: 4.0,
            burst: 4.0,
            fade: 4.0,
            budget_mb_per_gb: 32.0,
            budget_mb: [64.0, 256.0],
        }
    }
}

/// One size a look's maps come in: their longest side (texels) and what they take on the GPU
/// (bytes, the whole mip chain).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub size: u32,
    pub bytes: u64,
}

/// A change [`Sharpness::plan`] begins: look `key`'s maps from its level `from` to `to` (indices
/// into the levels it was given, [`Sharpness::insert`]), whose size is `size`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change<K> {
    pub key: K,
    pub from: usize,
    pub to: usize,
    pub size: u32,
}

/// What [`Sharpness`] has done and holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Changes begun to a finer level, and to a coarser one.
    pub grown: u64,
    pub shrunk: u64,
    /// Bytes of levels finer than the tails held now, and counted against the budget (held, or
    /// changed to and not done).
    pub held: u64,
    pub committed: u64,
    /// The most ever committed.
    pub peak: u64,
    /// Looks held, and of those, how many need a level clearly finer than they hold (by
    /// [`Tuning::rather`]).
    pub looks: usize,
    pub soft: usize,
}

/// Which level of its maps each look holds ([module docs](self)), by key `K`.
#[derive(Clone, Debug)]
pub struct Sharpness<K> {
    looks: BTreeMap<K, Held>,
    /// Changes that may begin now ([`Tuning::changes_per_s`]).
    tokens: f32,
    last_ms: Option<f64>,
    stats: Stats,
}

#[derive(Clone, Debug)]
struct Held {
    levels: Vec<Level>,
    /// The levels' sizes, log2 texels on a side: asked many times a plan.
    logs: Vec<f32>,
    /// The level held, and the one it is changing to.
    at: usize,
    to: Option<usize>,
    /// When it last changed (or came).
    changed_ms: f64,
    /// The size it needs (log2 texels on a side) as last seen (none: not seen), and how fast that
    /// grows (levels a second).
    need: Option<f32>,
    trend: f32,
    /// What it needs foreseen a moment ahead, as the last plan saw it, and the level that would
    /// hold.
    foreseen: Option<f32>,
    want: usize,
}

impl Held {
    /// What level `level` costs above the tail.
    fn cost(&self, level: usize) -> u64 {
        self.levels[level].bytes.saturating_sub(self.levels[0].bytes)
    }

    fn log_size(&self, level: usize) -> f32 {
        self.logs[level]
    }

    /// The level it holds or is changing to, whichever is finer: what counts against the budget.
    fn committed(&self) -> u64 {
        self.cost(self.at.max(self.to.unwrap_or(self.at)))
    }
}

impl<K> Default for Sharpness<K> {
    fn default() -> Self {
        Sharpness { looks: BTreeMap::new(), tokens: 0.0, last_ms: None, stats: Stats::default() }
    }
}

impl<K: Ord + Clone> Sharpness<K> {
    pub fn new() -> Self {
        Sharpness::default()
    }

    /// Look `key` is on the GPU at its tail (`levels[0]`), its maps coming in `levels` (smallest
    /// first; none given is a tail alone). Again for a look held: it starts over at its tail.
    pub fn insert(&mut self, key: K, mut levels: Vec<Level>, now_ms: f64) {
        levels.sort_by_key(|l| l.size);
        levels.dedup_by_key(|l| l.size);
        if levels.is_empty() {
            levels.push(Level { size: 1, bytes: 0 });
        }
        let held = Held {
            logs: levels.iter().map(|l| (l.size.max(1) as f32).log2()).collect(),
            levels,
            at: 0,
            to: None,
            changed_ms: now_ms,
            need: None,
            trend: 0.0,
            foreseen: None,
            want: 0,
        };
        self.looks.insert(key, held);
    }

    /// Look `key` is gone from the GPU.
    pub fn remove(&mut self, key: &K) {
        self.looks.remove(key);
    }

    /// Every look is gone (a lost GPU).
    pub fn clear(&mut self) {
        self.looks.clear();
    }

    /// The level look `key` holds, and the one it is changing to.
    pub fn level(&self, key: &K) -> Option<(usize, Option<usize>)> {
        self.looks.get(key).map(|h| (h.at, h.to))
    }

    /// The sizes look `key`'s maps come in ([`Sharpness::insert`]).
    pub fn levels(&self, key: &K) -> Option<&[Level]> {
        self.looks.get(key).map(|h| h.levels.as_slice())
    }

    /// The change of look `key` begun is done: it holds level `level` now.
    pub fn done(&mut self, key: &K, level: usize, now_ms: f64) {
        if let Some(held) = self.looks.get_mut(key) {
            held.at = level.min(held.levels.len() - 1);
            held.to = None;
            held.changed_ms = now_ms;
        }
    }

    /// The change of look `key` begun cannot be carried out (its maps could not be had): it holds
    /// what it held, and may be changed again.
    pub fn abandon(&mut self, key: &K) {
        if let Some(held) = self.looks.get_mut(key) {
            held.to = None;
        }
    }

    /// What it has done and holds.
    pub fn stats(&self) -> Stats {
        Stats { looks: self.looks.len(), ..self.stats }
    }

    /// Say at `now_ms` what each look needs (`need`: the size, texels on its maps' longest side,
    /// at which a texel of them covers a pixel where it was seen largest since the last plan; 0:
    /// not seen), and begin the changes that bring what is held towards it within `budget` bytes
    /// above the tails ([module docs](self)). Each look's need is followed every time, so plan
    /// every frame or so.
    pub fn plan(&mut self, tuning: &Tuning, budget: u64, now_ms: f64, need: impl Fn(&K) -> f32) -> Vec<Change<K>> {
        let dt = self.last_ms.map_or(0.0, |last| ((now_ms - last).max(0.0) / 1000.0) as f32);
        // The first plan may begin a burst at once.
        let tokens = if self.last_ms.is_none() { tuning.burst } else { self.tokens + dt * tuning.changes_per_s };
        self.tokens = tokens.min(tuning.burst);
        self.last_ms = Some(now_ms);
        // What each needs, foreseen.
        let follow = if tuning.trend_s > 0.0 { (dt / tuning.trend_s).min(1.0) } else { 1.0 };
        for (key, held) in &mut self.looks {
            let texels = need(key);
            let now = (texels > 0.0).then(|| texels.max(1.0).log2());
            match (held.need, now) {
                (Some(before), Some(now)) if dt > 0.0 => {
                    let rate = ((now - before) / dt).clamp(-MOST_TREND, MOST_TREND);
                    held.trend += (rate - held.trend) * follow;
                }
                _ => held.trend -= held.trend * follow,
            }
            held.need = now;
            held.foreseen = now.map(|n| n + held.trend.max(0.0) * tuning.ahead_s);
        }
        // What each would hold: the smallest level enough for what it foresees, but that it keeps
        // a finer one until it needs clearly less and has held it a while.
        for held in self.looks.values_mut() {
            let current = held.to.unwrap_or(held.at);
            let enough = |f: f32| {
                (0..held.levels.len()).find(|&l| held.log_size(l) >= f - tuning.slack).unwrap_or(held.levels.len() - 1)
            };
            let want = held.foreseen.map_or(0, enough);
            let settled = now_ms - held.changed_ms >= tuning.dwell_ms;
            let clearly_less = current > 0
                && held.foreseen.is_none_or(|f| f < held.log_size(current - 1) + tuning.slack - tuning.keep);
            held.want = if want < current && !(settled && clearly_less) { current } else { want };
        }
        // Within the budget: the level that would be missed least goes first, again and again; a
        // level held (or on its way) is missed by `rather` more than one only wanted.
        let mut sum: u64 = self.looks.values().map(|h| h.cost(h.want)).sum();
        while sum > budget {
            let missed = |held: &Held| {
                let short = held.foreseen.map_or(f32::NEG_INFINITY, |f| f - held.log_size(held.want - 1));
                let incumbent = if held.at.max(held.to.unwrap_or(0)) >= held.want { tuning.rather } else { 0.0 };
                short + incumbent
            };
            let least = self.looks.values_mut().filter(|h| h.want > 0).min_by(|a, b| missed(a).total_cmp(&missed(b)));
            let Some(held) = least else { break };
            sum -= held.cost(held.want) - held.cost(held.want - 1);
            held.want -= 1;
        }
        // Begin what changes: what gives up a level first, then what gains one, the most short of
        // its need first, each only once its bytes fit beside what is held and on its way.
        let mut committed: u64 = self.looks.values().map(Held::committed).sum();
        let changing = |held: &Held| held.to.is_none() && held.want != held.at;
        let down = self.looks.iter().filter(|(_, h)| changing(h) && h.want < h.at).map(|(k, _)| k.clone());
        let mut up: Vec<(f32, K)> = self
            .looks
            .iter()
            .filter(|(_, h)| changing(h) && h.want > h.at)
            .map(|(k, h)| (h.foreseen.unwrap_or(0.0) - h.log_size(h.at), k.clone()))
            .collect();
        up.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let down: Vec<K> = down.collect();
        let mut changes = Vec::new();
        for key in down.into_iter().chain(up.into_iter().map(|(_, key)| key)) {
            if self.tokens < 1.0 {
                break;
            }
            let held = self.looks.get_mut(&key).expect("listed above");
            let to = held.want;
            if to > held.at {
                let more = held.cost(to) - held.cost(held.at);
                if committed + more > budget {
                    continue;
                }
                committed += more;
                self.stats.grown += 1;
            } else {
                self.stats.shrunk += 1;
            }
            self.tokens -= 1.0;
            held.to = Some(to);
            changes.push(Change { key, from: held.at, to, size: held.levels[to].size });
        }
        self.stats.held = self.looks.values().map(|h| h.cost(h.at)).sum();
        self.stats.committed = committed;
        self.stats.peak = self.stats.peak.max(committed);
        self.stats.soft = self
            .looks
            .values()
            .filter(|h| {
                h.foreseen
                    .is_some_and(|f| h.at + 1 < h.levels.len() && f - tuning.slack > h.log_size(h.at) + tuning.rather)
            })
            .count();
        changes
    }
}

/// The fastest a look's need is taken to grow or shrink (levels a second): a look coming into
/// view from afar is not taken to rush on.
const MOST_TREND: f32 = 8.0;

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    /// A figure's maps: a tail of 268 texels and tiers of 536, 1072 and 2144 (BC7's bytes).
    fn figure() -> Vec<Level> {
        [(268, 290_000), (536, 1_100_000), (1072, 4_390_000), (2144, 17_560_000)]
            .map(|(size, bytes)| Level { size, bytes })
            .to_vec()
    }

    fn tuning() -> Tuning {
        Tuning { changes_per_s: 1000.0, burst: 1000.0, dwell_ms: 0.0, ..Tuning::default() }
    }

    /// Plan at `now_ms` with `needs` (by key), and carry out every change at once.
    fn step(
        s: &mut Sharpness<u32>,
        tuning: &Tuning,
        budget: u64,
        now_ms: f64,
        needs: &[(u32, f32)],
    ) -> Vec<Change<u32>> {
        let need = |k: &u32| needs.iter().find(|(key, _)| key == k).map_or(0.0, |n| n.1);
        let changes = s.plan(tuning, budget, now_ms, need);
        for c in &changes {
            s.done(&c.key, c.to, now_ms);
        }
        changes
    }

    #[test]
    fn each_look_holds_the_smallest_level_enough_for_what_it_needs() {
        let mut s = Sharpness::new();
        for key in 0..4 {
            s.insert(key, figure(), 0.0);
        }
        // Far (a tail is enough), a little nearer, near, and right in front of the camera.
        step(&mut s, &tuning(), 100 * MB, 0.0, &[(0, 40.0), (1, 500.0), (2, 1000.0), (3, 5000.0)]);
        let levels: Vec<usize> = (0..4).map(|k| s.level(&k).unwrap().0).collect();
        assert_eq!(levels, [0, 1, 2, 3], "500 texels within a quarter level of 536; 1000 of 1072");
        assert!(s.stats().held <= 100 * MB);
    }

    #[test]
    fn what_is_held_never_passes_the_budget_and_goes_to_who_needs_it_most() {
        let mut s = Sharpness::new();
        for key in 0..30 {
            s.insert(key, figure(), 0.0);
        }
        // Thirty figures from 2 m to 80 m: who is nearer needs more.
        let needs: Vec<(u32, f32)> = (0..30).map(|k| (k, 2400.0 / (1.0 + k as f32))).collect();
        let budget = 30 * MB;
        for frame in 0..10 {
            step(&mut s, &tuning(), budget, frame as f64 * 16.0, &needs);
            assert!(s.stats().committed <= budget && s.stats().peak <= budget, "{:?}", s.stats());
        }
        let levels: Vec<usize> = (0..30).map(|k| s.level(&k).unwrap().0).collect();
        assert_eq!(levels[0], 3, "the nearest is sharpest: {levels:?}");
        assert!(levels.windows(2).all(|w| w[0] >= w[1]), "nobody further holds more than one nearer: {levels:?}");
        assert!(levels[10..].iter().all(|&l| l == 0), "the far ones keep their tails: {levels:?}");
    }

    #[test]
    fn a_crowd_milling_about_changes_nothing_once_settled() {
        let tuning = Tuning { dwell_ms: 2000.0, ..tuning() };
        let mut s = Sharpness::new();
        for key in 0..20 {
            s.insert(key, figure(), 0.0);
        }
        let budget = 20 * MB;
        let mut changes = 0;
        // Everyone shuffles about where they stand, for a minute.
        for frame in 0..3600u32 {
            let t = frame as f32 / 60.0;
            let needs: Vec<(u32, f32)> = (0..20)
                .map(|k| {
                    let distance = 2.0 + k as f32 * 3.0 + 0.3 * (t * 0.7 + k as f32).sin();
                    (k, 2000.0 / distance)
                })
                .collect();
            let begun = step(&mut s, &tuning, budget, f64::from(frame) * 1000.0 / 60.0, &needs);
            if frame >= 60 {
                changes += begun.len();
            }
        }
        assert_eq!(changes, 0, "after the first second nothing comes or goes: {:?}", s.stats());
    }

    #[test]
    fn a_need_wavering_about_a_level_changes_it_once() {
        let tuning = Tuning { dwell_ms: 2000.0, ..tuning() };
        let mut s = Sharpness::new();
        s.insert(0, figure(), 0.0);
        let mut changes = 0;
        // About the size where 1072 stops being enough, a third of a level up and down, for a
        // minute.
        for frame in 0..3600u32 {
            let t = frame as f32 / 60.0;
            let need = 1072.0 * 2f32.powf(0.25 + 0.33 * (t * 2.0).sin());
            changes += step(&mut s, &tuning, 100 * MB, f64::from(frame) * 1000.0 / 60.0, &[(0, need)]).len();
        }
        assert!(changes <= 2, "{changes} changes");
    }

    #[test]
    fn a_level_changes_hands_only_for_a_clearly_greater_need() {
        // A tail of 256 and one level of 512 that the budget holds for one look alone.
        let levels = || vec![Level { size: 256, bytes: 0 }, Level { size: 512, bytes: 1000 }];
        let mut s = Sharpness::new();
        s.insert(0, levels(), 0.0);
        s.insert(1, levels(), 0.0);
        let budget = 1000;
        step(&mut s, &tuning(), budget, 0.0, &[(0, 500.0)]);
        assert_eq!(s.level(&0).unwrap().0, 1);
        // The other needs a little more now: not enough to take it.
        step(&mut s, &tuning(), budget, 16.0, &[(0, 500.0), (1, 560.0)]);
        assert_eq!((s.level(&0).unwrap().0, s.level(&1).unwrap().0), (1, 0), "a tenth more takes nothing");
        // Four times as much: it is taken (the first gives it up, then the second grows).
        step(&mut s, &tuning(), budget, 32.0, &[(0, 500.0), (1, 2000.0)]);
        step(&mut s, &tuning(), budget, 48.0, &[(0, 500.0), (1, 2000.0)]);
        assert_eq!((s.level(&0).unwrap().0, s.level(&1).unwrap().0), (0, 1));
    }

    #[test]
    fn walking_up_to_someone_the_next_level_comes_before_it_is_needed() {
        // From 20 m to 1 m at 4 m/s, the need growing as 1 / distance: the need at which 1072
        // came, looking ahead and not.
        let came = |tuning: &Tuning| {
            let mut s = Sharpness::new();
            s.insert(0, figure(), 0.0);
            for frame in 0..300u32 {
                let t = frame as f32 / 60.0;
                let need = 2000.0 / (20.0 - 4.0 * t).max(1.0);
                step(&mut s, tuning, 100 * MB, f64::from(frame) * 1000.0 / 60.0, &[(0, need)]);
                if s.levels(&0).unwrap()[s.level(&0).unwrap().0].size >= 1072 {
                    return need;
                }
            }
            panic!("1072 never came");
        };
        let (ahead, now) = (came(&tuning()), came(&Tuning { ahead_s: 0.0, ..tuning() }));
        assert!(ahead < now * 0.75, "1072 came at a need of {ahead} texels, {now} without looking ahead");
    }

    #[test]
    fn changes_begin_a_few_a_second() {
        let tuning = Tuning { changes_per_s: 4.0, burst: 4.0, dwell_ms: 0.0, ..Tuning::default() };
        let mut s = Sharpness::new();
        for key in 0..30 {
            s.insert(key, figure(), 0.0);
        }
        let mut begun = 0;
        // Everybody comes near at once; for one second.
        for frame in 0..=60u32 {
            let needs: Vec<(u32, f32)> = (0..30).map(|k| (k, 3000.0)).collect();
            begun += step(&mut s, &tuning, 1000 * MB, f64::from(frame) * 1000.0 / 60.0, &needs).len();
        }
        assert!(begun <= 4 + 4 + 1, "{begun} changes in a second");
    }

    #[test]
    fn a_change_holds_its_bytes_until_the_level_left_is_gone() {
        let mut s = Sharpness::new();
        s.insert(0, figure(), 0.0);
        s.insert(1, figure(), 0.0);
        let tuning = tuning();
        let budget = 4_200_000;
        let need = |a: f32, b: f32| move |k: &u32| if *k == 0 { a } else { b };
        let first = s.plan(&tuning, budget, 0.0, need(1000.0, 0.0));
        assert_eq!(first.len(), 1);
        s.done(&0, 2, 0.0);
        // The second needs it far more now: the first begins to give it up, and the second waits.
        let changes = s.plan(&tuning, budget, 16.0, need(100.0, 2000.0));
        assert_eq!(changes, [Change { key: 0, from: 2, to: 0, size: 268 }]);
        let changes = s.plan(&tuning, budget, 32.0, need(100.0, 2000.0));
        assert!(changes.is_empty(), "nothing grows into bytes not given back yet: {changes:?}");
        s.done(&0, 0, 32.0);
        let changes = s.plan(&tuning, budget, 48.0, need(100.0, 2000.0));
        assert_eq!(changes, [Change { key: 1, from: 0, to: 2, size: 1072 }]);
        assert!(s.stats().peak <= budget);
    }
}
