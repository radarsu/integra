//! What is heavy, found by measuring and never declared: whatever goes on in the game (a technique
//! used, an effect playing, a weather, a building burning or coming down) weighed by what the frames
//! cost while it goes on, against what they cost right before it began.
//!
//! The client says every frame what goes on, by name ([`Happenings::observe`]'s `going`), from what
//! its world holds: nothing has to say of itself that it is heavy, so a new technique or event is
//! weighed the first time it happens. From the frame's line come its costs: its laps (`ms`, together
//! the page's thread), each layer's share of them (`costs`) and the GPU's passes (`gpu`).
//!
//! Each happening is weighed once it is over ([`LINGERS_MS`] after it was last named, so what it leaves
//! is counted with it), or [`LONGEST_MS`] into one that goes on, as a `weighed` event:
//!
//! - `cpu_ms`, `gpu_ms`: what the mean frame cost over the frames before it; `spike_ms`, what its
//!   dearest frame cost the page's thread over them; `seconds`, how long it went on;
//! - `heavy`: whether any of them is past [`HEAVY_MS`] (the means) or [`SPIKE_MS`] (one frame);
//! - `parts`: where it went, the most first;
//! - `with`: what else began while it went on. A frame has one cost and several things may go on in
//!   it, so a happening is weighed alone only where it happened alone (a bench's stretch, a quiet
//!   moment); among others, read it with these.
//!
//! A heavy one is said each time it happens (at most every [`HEAVY_EVERY_MS`]), a light one now and then
//! ([`LIGHT_EVERY_MS`]): a name never said never happened.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

/// The event a happening weighed is.
pub const WEIGHED: &str = "weighed";

/// Milliseconds a frame a happening adds, on the page's thread or on the GPU, to be heavy: a
/// sixteenth of a frame at 60 frames a second.
pub const HEAVY_MS: f64 = 1.0;
/// Milliseconds one frame of it adds to the page's thread to be heavy whatever its mean: half such a
/// frame, which with the half the rest of a game takes is a frame missed.
pub const SPIKE_MS: f64 = 8.0;
/// How long after it was last named a happening is over, ms.
pub const LINGERS_MS: f64 = 400.0;
/// How long one that goes on is watched before it is weighed, ms: a storm's onset, not its hour.
pub const LONGEST_MS: f64 = 10_000.0;
/// How often one name is said while it is heavy, and while it is light, ms.
pub const HEAVY_EVERY_MS: f64 = 2_000.0;
pub const LIGHT_EVERY_MS: f64 = 20_000.0;

/// How long the frames before a happening are looked back over, ms (a running mean's time).
const USUAL_MS: f64 = 1_000.0;
/// How long the frames must have been judged before anything is weighed against them, ms.
const SETTLED_MS: f64 = 2_000.0;
/// The parts a verdict names, and the least of one named, ms.
const PARTS_SAID: usize = 4;
const LEAST_PART_MS: f64 = 0.05;
/// The most of what else began a verdict names.
const WITH_SAID: usize = 6;

/// One thing a frame's time goes to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// All of the page's thread, all of the GPU.
    Cpu,
    Gpu,
    /// One part of either, as a verdict names it.
    Of(String),
}

/// What is going on, and what the frames cost without it.
#[derive(Default)]
pub struct Happenings {
    /// Every part met, by its place in the lists below.
    places: BTreeMap<Part, usize>,
    names: Vec<Part>,
    /// What each part has cost a frame lately.
    usual: Vec<f64>,
    going: BTreeMap<String, Going>,
    /// When each name was last said.
    said: BTreeMap<String, f64>,
    /// When the frames began to be judged, and the last one.
    since: Option<f64>,
    last: f64,
}

/// One happening, from its first frame.
struct Going {
    since: f64,
    /// When it was last named.
    named: f64,
    /// What each part cost a frame before it, and has cost since: the frames summed, and how many
    /// held the part's half (the GPU times only some).
    before: Vec<f64>,
    sums: Vec<f64>,
    frames: [u32; 2],
    /// The page's thread's dearest frame since.
    spike: f64,
    with: Vec<String>,
    /// Weighed already, and still going on.
    said: bool,
}

impl Happenings {
    /// A frame's `line` as it goes into the flight log, at `now_ms`, with the names of what is `going`
    /// on in it; what is over, weighed (each a [`WEIGHED`] event's fields). A frame not `judged` (behind
    /// the veil, the page hidden) starts everything again.
    pub fn observe(&mut self, now_ms: f64, judged: bool, line: &Value, going: Vec<String>) -> Vec<Value> {
        if !judged {
            *self = Happenings { said: std::mem::take(&mut self.said), ..Happenings::default() };
            return Vec::new();
        }
        let since = *self.since.get_or_insert(now_ms);
        let settled = now_ms - since >= SETTLED_MS;
        let (costs, timed) = self.read(line);
        // What began: against the frames before this one.
        for name in going {
            if let Some(g) = self.going.get_mut(&name) {
                g.named = now_ms;
                continue;
            }
            for other in self.going.values_mut().filter(|g| g.with.len() < WITH_SAID && !g.with.contains(&name)) {
                other.with.push(name.clone());
            }
            let begun = Going {
                since: now_ms,
                named: now_ms,
                before: self.usual.clone(),
                sums: Vec::new(),
                frames: [0, 0],
                spike: 0.0,
                with: Vec::new(),
                said: !settled,
            };
            self.going.insert(name, begun);
        }
        for g in self.going.values_mut().filter(|g| !g.said) {
            g.sums.resize(self.names.len(), 0.0);
            g.frames[0] += 1;
            g.frames[1] += u32::from(timed);
            for &(at, ms) in &costs {
                g.sums[at] += ms;
                if self.names[at] == Part::Cpu {
                    g.spike = g.spike.max(ms - g.before.get(at).copied().unwrap_or(0.0));
                }
            }
        }
        self.follow(now_ms, &costs, timed);
        self.weigh(now_ms)
    }

    /// The frame's costs by part, and whether the GPU's are among them.
    fn read(&mut self, line: &Value) -> (Vec<(usize, f64)>, bool) {
        let mut costs = Vec::new();
        let mut add = |part: Part, ms: f64| {
            let at = *self.places.entry(part.clone()).or_insert_with(|| {
                self.names.push(part);
                self.names.len() - 1
            });
            costs.push((at, ms));
        };
        let object = |v: &Value| v.as_object().cloned().unwrap_or_default();
        let finer = object(&line["costs"]);
        let mut cpu = 0.0;
        for (phase, ms) in object(&line["ms"]) {
            let ms = ms.as_f64().unwrap_or(0.0);
            cpu += ms;
            // A phase told part by part says where it went better than the whole of it does.
            if !finer.contains_key(&phase) {
                add(Part::Of(phase), ms);
            }
        }
        for (phase, parts) in &finer {
            for (part, ms) in object(parts) {
                add(Part::Of(format!("{phase} {part}")), ms.as_f64().unwrap_or(0.0));
            }
        }
        add(Part::Cpu, cpu);
        let gpu = line["gpu"]["total_ms"].as_f64();
        if let Some(all) = gpu {
            add(Part::Gpu, all);
            for (pass, ms) in object(&line["gpu"]["ms"]) {
                add(Part::Of(format!("gpu {pass}")), ms.as_f64().unwrap_or(0.0));
            }
        }
        (costs, gpu.is_some())
    }

    /// The frame into what frames usually cost. A part it did not have cost it nothing.
    fn follow(&mut self, now_ms: f64, costs: &[(usize, f64)], timed: bool) {
        let first = self.last == 0.0;
        let share = if first { 1.0 } else { 1.0 - (-(now_ms - self.last).max(0.0) / USUAL_MS).exp() };
        self.last = now_ms;
        let mut now = vec![0.0; self.names.len()];
        for &(at, ms) in costs {
            now[at] = ms;
        }
        let known = self.usual.len();
        self.usual.resize(self.names.len(), 0.0);
        for (at, ms) in now.into_iter().enumerate() {
            if on_gpu(&self.names[at]) && !timed {
                continue;
            }
            // The GPU's first timing comes some frames in: it is all there is to go by.
            let share = if at >= known && on_gpu(&self.names[at]) { 1.0 } else { share };
            self.usual[at] += (ms - self.usual[at]) * share;
        }
    }

    /// What is over, or has gone on long enough, weighed.
    fn weigh(&mut self, now_ms: f64) -> Vec<Value> {
        let mut found = Vec::new();
        for (name, g) in &mut self.going {
            let over = now_ms - g.named >= LINGERS_MS;
            if g.said || !(over || now_ms - g.since >= LONGEST_MS) {
                continue;
            }
            g.said = true;
            let verdict = g.verdict(name, &self.names);
            let every = if verdict["heavy"] == true { HEAVY_EVERY_MS } else { LIGHT_EVERY_MS };
            if self.said.get(name).is_none_or(|at| now_ms - at >= every) {
                self.said.insert(name.clone(), now_ms);
                found.push(verdict);
            }
        }
        self.going.retain(|_, g| now_ms - g.named < LINGERS_MS);
        found
    }
}

fn on_gpu(part: &Part) -> bool {
    match part {
        Part::Gpu => true,
        Part::Cpu => false,
        Part::Of(name) => name.starts_with("gpu "),
    }
}

impl Going {
    /// What it weighed (see the module docs), its parts by `names`.
    fn verdict(&self, name: &str, names: &[Part]) -> Value {
        let mut added: Vec<(&Part, f64)> = names
            .iter()
            .zip(&self.sums)
            .enumerate()
            .filter_map(|(at, (part, sum))| {
                let frames = self.frames[usize::from(on_gpu(part))];
                let before = self.before.get(at);
                // The GPU not timed before it began says nothing of what it added.
                if frames == 0 || on_gpu(part) && before.is_none() {
                    return None;
                }
                Some((part, sum / f64::from(frames) - before.copied().unwrap_or(0.0)))
            })
            .collect();
        let of = |whole: Part| added.iter().find(|(part, _)| **part == whole).map(|&(_, ms)| ms);
        let (cpu, gpu) = (of(Part::Cpu).unwrap_or(0.0), of(Part::Gpu));
        let heavy = cpu >= HEAVY_MS || gpu.is_some_and(|ms| ms >= HEAVY_MS) || self.spike >= SPIKE_MS;
        added.sort_by(|a, b| b.1.total_cmp(&a.1));
        let parts: Map<String, Value> = added
            .iter()
            .filter(|(_, ms)| *ms >= LEAST_PART_MS)
            .filter_map(|(part, ms)| match part {
                Part::Of(name) => Some((name.clone(), super::round(*ms, 2).into())),
                Part::Cpu | Part::Gpu => None,
            })
            .take(PARTS_SAID)
            .collect();
        json!({
            "name": name,
            "heavy": heavy,
            "seconds": super::round((self.named - self.since) / 1e3, 2),
            "cpu_ms": super::round(cpu, 2),
            "gpu_ms": gpu.map(|ms| super::round(ms, 2)),
            "spike_ms": super::round(self.spike, 1),
            "parts": parts,
            "with": self.with,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_MS: f64 = 1000.0 / 60.0;

    /// A frame's line: `predict` and `effects` ms on the page's thread (`fire`, what of `effects` the
    /// elements took), and the GPU's `scene`.
    fn line(predict: f64, fire: f64, scene: f64) -> Value {
        json!({
            "ms": { "predict": predict, "effects": 1.0 + fire },
            "costs": { "effects": { "elements::Elements": fire } },
            "gpu": { "total_ms": 2.0 + scene, "ms": { "scene": scene } },
        })
    }

    /// Frames from `from` on for `seconds`, each `line`, with `going` on: what was weighed.
    fn play(h: &mut Happenings, from: &mut f64, seconds: f64, line: &Value, going: &[&str]) -> Vec<Value> {
        let mut found = Vec::new();
        for _ in 0..(seconds * 60.0).round() as usize {
            *from += FRAME_MS;
            found.extend(h.observe(*from, true, line, going.iter().map(|n| (*n).to_owned()).collect()));
        }
        found
    }

    #[test]
    fn a_thing_that_costs_a_frame_is_heavy_and_says_where_it_went() {
        let (mut h, mut now) = (Happenings::default(), 0.0);
        let calm = line(1.0, 0.0, 3.0);
        assert!(play(&mut h, &mut now, 4.0, &calm, &[]).is_empty());
        assert!(play(&mut h, &mut now, 3.0, &line(1.5, 2.0, 3.0), &["burning buildings"]).is_empty(), "not over yet");
        let found = play(&mut h, &mut now, 1.0, &calm, &[]);
        assert_eq!(found.len(), 1);
        let v = &found[0];
        assert_eq!((v["name"].as_str(), v["heavy"].as_bool()), (Some("burning buildings"), Some(true)));
        assert!((v["seconds"].as_f64().unwrap() - 3.0).abs() < 0.05, "{v}");
        assert!((2.0..2.6).contains(&v["cpu_ms"].as_f64().unwrap()), "2.5 ms more a frame, its last calm ones counted: {v}");
        assert_eq!(v["gpu_ms"], 0.0);
        let parts: Vec<&String> = v["parts"].as_object().unwrap().keys().collect();
        assert_eq!(parts, ["effects elements::Elements", "predict"]);
    }

    #[test]
    fn a_light_thing_is_said_to_be_and_not_over_and_over() {
        let (mut h, mut now) = (Happenings::default(), 0.0);
        play(&mut h, &mut now, 4.0, &line(1.0, 0.0, 3.0), &[]);
        let mut said = 0;
        for _ in 0..10 {
            for v in play(&mut h, &mut now, 0.5, &line(1.1, 0.0, 3.0), &["dash"])
                .into_iter()
                .chain(play(&mut h, &mut now, 0.6, &line(1.0, 0.0, 3.0), &[]))
            {
                assert_eq!(v["heavy"], false, "{v}");
                said += 1;
            }
        }
        assert_eq!(said, 1, "once in eleven seconds");
        // The same thing turned heavy is said at once.
        play(&mut h, &mut now, 0.5, &line(6.0, 0.0, 3.0), &["dash"]);
        let found = play(&mut h, &mut now, 0.6, &line(1.0, 0.0, 3.0), &[]);
        assert_eq!(found.iter().filter(|v| v["heavy"] == true).count(), 1);
    }

    #[test]
    fn one_long_frame_is_heavy_however_light_the_rest() {
        let (mut h, mut now) = (Happenings::default(), 0.0);
        let calm = line(1.0, 0.0, 3.0);
        play(&mut h, &mut now, 4.0, &calm, &[]);
        play(&mut h, &mut now, 1.0 / 60.0, &line(14.0, 0.0, 3.0), &["collapse"]);
        let found = play(&mut h, &mut now, 1.0, &calm, &[]);
        assert_eq!(found[0]["heavy"], true);
        assert!((found[0]["spike_ms"].as_f64().unwrap() - 13.0).abs() < 0.2, "{}", found[0]);
        assert!(found[0]["cpu_ms"].as_f64().unwrap() < HEAVY_MS);
    }

    #[test]
    fn the_gpu_alone_makes_a_thing_heavy_and_its_timings_may_skip_frames() {
        let (mut h, mut now) = (Happenings::default(), 0.0);
        let untimed = json!({ "ms": { "predict": 1.0 }, "gpu": { "draws": 3 } });
        let mut found = Vec::new();
        for k in 0..600 {
            now += FRAME_MS;
            let storm = (300..500).contains(&k);
            let timed = line(0.0, 0.0, if storm { 5.0 } else { 3.0 });
            let going = if storm { vec!["weather thunderstorm".to_owned()] } else { Vec::new() };
            found.extend(h.observe(now, true, if k % 3 == 0 { &timed } else { &untimed }, going));
        }
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["heavy"], true);
        assert!((1.6..=2.05).contains(&found[0]["gpu_ms"].as_f64().unwrap()), "{}", found[0]);
        assert_eq!(found[0]["parts"].as_object().unwrap().keys().next().unwrap(), "gpu scene");
    }

    #[test]
    fn what_goes_on_and_on_is_weighed_by_how_it_began_and_what_began_with_it_is_named() {
        let (mut h, mut now) = (Happenings::default(), 0.0);
        play(&mut h, &mut now, 4.0, &line(1.0, 0.0, 3.0), &[]);
        play(&mut h, &mut now, 1.0, &line(3.0, 0.0, 3.0), &["burning buildings"]);
        let found = play(&mut h, &mut now, 12.0, &line(3.0, 0.0, 3.0), &["burning buildings", "effect explosion"]);
        let fire = found.iter().find(|v| v["name"] == "burning buildings").expect("weighed while it goes on");
        assert!((fire["cpu_ms"].as_f64().unwrap() - 2.0).abs() < 0.1, "{fire}");
        assert_eq!(fire["with"], json!(["effect explosion"]));
        // What began into it is weighed against the frames it began in, not against calm ones.
        let blast = found.iter().find(|v| v["name"] == "effect explosion").unwrap();
        assert!(blast["cpu_ms"].as_f64().unwrap() < HEAVY_MS, "{blast}");
        assert_eq!(found.len(), 2, "each once: {found:?}");
    }

    #[test]
    fn nothing_is_weighed_as_a_world_is_entered() {
        let (mut h, mut now) = (Happenings::default(), 0.0);
        play(&mut h, &mut now, 1.0, &line(20.0, 0.0, 3.0), &["weather rain"]);
        assert!(play(&mut h, &mut now, 1.0, &line(1.0, 0.0, 3.0), &[]).is_empty(), "no frames to weigh it against");
        play(&mut h, &mut now, 3.0, &line(1.0, 0.0, 3.0), &[]);
        play(&mut h, &mut now, 0.5, &line(9.0, 0.0, 3.0), &["weather rain"]);
        assert!(h.observe(now + 1.0, false, &line(9.0, 0.0, 3.0), Vec::new()).is_empty());
        assert!(play(&mut h, &mut now, 3.0, &line(1.0, 0.0, 3.0), &[]).is_empty(), "the veil forgets what went on");
    }
}
