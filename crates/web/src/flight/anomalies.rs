//! Anomalies: the moments a player would call a bug, noticed by the client itself as they
//! happen, so nobody has to remember to mark the moment in time.
//!
//! Every frame the client hands [`Anomalies::observe`] what the frame was (how long it took, where
//! the camera and your figure were drawn, what happened during it); it answers with what looks
//! wrong:
//!
//! - `long_frame`: a frame that took over [`LONG_FRAME_MS`] (the page froze), and `stutter`: at
//!   least [`STUTTER_FRAMES`] frames over [`SLOW_FRAME_MS`] within [`WINDOW_MS`];
//! - `camera_jump`: the camera moved over [`CAMERA_JUMP_M`] in one frame while you did not
//!   (a teleport, a travel, a respawn: not counted); `camera_flicker`: it went back and forth at
//!   least [`FLICKER_REVERSALS`] times in [`FLICKER_FRAMES`] frames (pulled in and out by a wall,
//!   fighting the soft lock), by steps over [`FLICKER_STEP_M`];
//! - `correction_storm`: at least [`STORM_CORRECTIONS`] of your own position's corrections within
//!   [`WINDOW_MS`] (rubber-banding);
//! - `loop`: the same thing happening at least [`LOOP_EVENTS`] times within [`LOOP_MS`]
//!   (reconnecting, travelling, refusals: a client caught in a loop);
//! - `stall`: prediction stalled for over [`STALL_MS`] (the server stopped answering);
//! - `error`: the app's or the GPU's;
//! - `blank_frame`: at most [`BLANK_FRAMES`] frames in a row whose picture was nearly all dark or
//!   all bright (over [`BLANK_SHARE`] of its pixels) between ordinary ones: a frame drawn black or
//!   white (a fade lasts longer and is not one); `picture_flicker`: the picture's brightness went
//!   up and down at least [`PICTURE_REVERSALS`] times within [`PICTURE_FRAMES`] frames, by steps
//!   over [`PICTURE_STEP`]. Both judge the renderer's glances at the presented pictures
//!   ([`Glance`]: a renderer's, such as `Glance`), which come back a few frames
//!   late and skip a frame now and then; only frames in a row are compared.
//!
//! Frames right after the page was hidden, lost the focus or changed size are not judged (the
//! browser pauses a hidden page's frames), nor anything behind the loading veil.
//!
//! Each kind is said at most once every [`QUIET_MS`]. What is said goes into the flight log (an
//! `anomaly` event) and the journal (a mark, which `integra replay-client` takes a picture of);
//! on a page that keeps a journal the flight log is also sent to the server by itself a moment
//! later, with what followed ([`super::Reports`]).
//!
//! What a client calls the happenings among a frame's events is its own ([`Vocabulary`]): which
//! are routine (never a loop), which a travel (the camera may jump with it) and which an error. A
//! correction of the player's own position is the engine's ([`super::correction`]).

use std::collections::{BTreeMap, VecDeque};

use integra_math::vec::distance;
use serde_json::{Value, json};

use super::Glance;

pub const LONG_FRAME_MS: f64 = 150.0;
pub const SLOW_FRAME_MS: f64 = 50.0;
pub const STUTTER_FRAMES: usize = 10;
pub const WINDOW_MS: f64 = 2_000.0;
pub const CAMERA_JUMP_M: f32 = 3.0;
pub const FLICKER_FRAMES: usize = 60;
pub const FLICKER_REVERSALS: usize = 8;
pub const FLICKER_STEP_M: f32 = 0.02;
pub const STORM_CORRECTIONS: usize = 5;
pub const LOOP_EVENTS: usize = 10;
pub const LOOP_MS: f64 = 5_000.0;
pub const STALL_MS: f64 = 1_000.0;
pub const QUIET_MS: f64 = 30_000.0;
pub const BLANK_SHARE: f32 = 0.97;
pub const BLANK_FRAMES: u64 = 3;
pub const PICTURE_STEP: f32 = 0.12;
pub const PICTURE_FRAMES: u64 = 30;
pub const PICTURE_REVERSALS: usize = 6;

/// What one frame was, as the app saw it.
pub struct Facts<'a> {
    pub now_ms: f64,
    /// The gap since the frame before.
    pub dt_ms: f64,
    /// In the world, the veil down: frames worth judging for speed and the camera.
    pub playing: bool,
    /// The page was hidden or shown, lost or got the focus, or changed size since the last frame.
    pub disturbed: bool,
    pub eye: Option<[f32; 3]>,
    pub target: Option<[f32; 3]>,
    /// Your figure, as drawn.
    pub own: Option<[f32; 3]>,
    /// Prediction is stalled (waiting for the server).
    pub stalled: bool,
    /// What happened during the frame (the flight log's events).
    pub events: &'a [Value],
    /// The glances at presented pictures that came back during the frame, oldest first.
    pub glances: &'a [Glance],
}

/// One frame remembered.
struct Seen {
    t: f64,
    dt: f64,
    eye: Option<[f32; 3]>,
    /// The camera's distance from what it looks at.
    reach: Option<f32>,
}

pub struct Anomalies {
    frames: VecDeque<Seen>,
    corrections: VecDeque<f64>,
    /// Lifecycle events by kind, when they happened.
    happened: BTreeMap<String, VecDeque<f64>>,
    stalled_since: Option<f64>,
    last_own: Option<[f32; 3]>,
    /// Frames since the page was last disturbed (none judged until some have passed).
    calm: u32,
    said: BTreeMap<&'static str, f64>,
    /// The latest glances judged, frames in a row (a gap starts them again).
    pictures: VecDeque<Glance>,
    vocabulary: Vocabulary,
}

/// Frames remembered.
const KEPT_FRAMES: usize = 240;

/// The recorder's own events, part of every frame's life, never a loop: what any client's
/// [`Vocabulary::routine`] adds to.
const ROUTINE: [&str; 6] = [super::CORRECTION, "sent", "anomaly", "cue", "withdrawn", super::heavy::WEIGHED];

/// What a client calls the happenings the anomalies read among a frame's events (their `kind`).
#[derive(Clone, Copy, Debug)]
pub struct Vocabulary {
    /// Part of every frame's life, never a loop (states arriving, ops answered), besides the
    /// recorder's own.
    pub routine: &'static [&'static str],
    /// The player went somewhere on purpose (a travel, a welcome, entering a world): the camera
    /// jumping with it is no anomaly.
    pub travels: &'static [&'static str],
    /// Something failed (its `message` says what): each is an `error` anomaly.
    pub errors: &'static [&'static str],
}

impl Anomalies {
    /// None noticed yet, reading a frame's events as `vocabulary` names them.
    pub fn new(vocabulary: Vocabulary) -> Anomalies {
        Anomalies {
            frames: VecDeque::new(),
            corrections: VecDeque::new(),
            happened: BTreeMap::new(),
            stalled_since: None,
            last_own: None,
            calm: 0,
            said: BTreeMap::new(),
            pictures: VecDeque::new(),
            vocabulary,
        }
    }

    /// Judge one frame: what looks wrong, each with what shows it.
    pub fn observe(&mut self, facts: &Facts) -> Vec<(&'static str, Value)> {
        let mut found = Vec::new();
        let now = facts.now_ms;
        self.calm = if facts.disturbed { 0 } else { self.calm.saturating_add(1) };
        let judged = facts.playing && self.calm >= 2;

        // Speed.
        if judged && facts.dt_ms > LONG_FRAME_MS {
            found.push(("long_frame", json!({ "dt_ms": round(facts.dt_ms) })));
        }
        let reach = facts.eye.zip(facts.target).map(|(e, t)| distance(e, t));
        self.frames.push_back(Seen { t: now, dt: if judged { facts.dt_ms } else { 0.0 }, eye: facts.eye, reach });
        while self.frames.len() > KEPT_FRAMES {
            self.frames.pop_front();
        }
        let slow: Vec<f64> =
            self.frames.iter().filter(|f| now - f.t <= WINDOW_MS && f.dt > SLOW_FRAME_MS).map(|f| f.dt).collect();
        if judged && slow.len() >= STUTTER_FRAMES {
            let worst = slow.iter().copied().fold(0.0, f64::max);
            found.push(("stutter", json!({ "slow_frames": slow.len(), "worst_ms": round(worst) })));
        }

        // The camera.
        let travels = self.vocabulary.travels;
        let travelled = facts.events.iter().any(|e| e["kind"].as_str().is_some_and(|kind| travels.contains(&kind)));
        let own_step = facts.own.zip(self.last_own).map_or(0.0, |(a, b)| distance(a, b));
        let n = self.frames.len();
        if judged && !travelled && n >= 2 {
            let (before, now_seen) = (&self.frames[n - 2], &self.frames[n - 1]);
            if let (Some(a), Some(b)) = (before.eye, now_seen.eye) {
                let step = distance(a, b);
                if step > CAMERA_JUMP_M && own_step < 1.0 {
                    found.push((
                        "camera_jump",
                        json!({ "step_m": round(step.into()), "own_step_m": round(own_step.into()) }),
                    ));
                }
            }
        }
        if judged && n >= FLICKER_FRAMES {
            let recent: Vec<&Seen> = self.frames.iter().skip(n - FLICKER_FRAMES).collect();
            let reach: Vec<f32> = recent.iter().filter_map(|f| f.reach).collect();
            let eyes: Vec<[f32; 3]> = recent.iter().filter_map(|f| f.eye).collect();
            let pulled = reversals(reach.windows(2).map(|w| w[1] - w[0]));
            let shaken = eye_reversals(&eyes);
            if pulled >= FLICKER_REVERSALS || shaken >= FLICKER_REVERSALS {
                found.push((
                    "camera_flicker",
                    json!({ "frames": FLICKER_FRAMES, "reach_reversals": pulled, "eye_reversals": shaken }),
                ));
            }
        }
        self.last_own = facts.own;

        // The picture.
        for glance in facts.glances {
            if !judged {
                self.pictures.clear();
                continue;
            }
            if self.pictures.back().is_some_and(|last| last.frame + 1 != glance.frame) {
                self.pictures.clear();
            }
            self.pictures.push_back(*glance);
            while self.pictures.front().is_some_and(|first| glance.frame - first.frame >= PICTURE_FRAMES) {
                self.pictures.pop_front();
            }
            if let Some(blank) = blank_run(&self.pictures) {
                found.push(("blank_frame", blank));
            }
            let steps = self.pictures.iter().zip(self.pictures.iter().skip(1)).map(|(a, b)| b.mean - a.mean);
            let turned = reversals_over(steps, PICTURE_STEP);
            if turned >= PICTURE_REVERSALS {
                let means: Vec<f64> = self.pictures.iter().map(|g| round(g.mean.into())).collect();
                found.push(("picture_flicker", json!({ "frame": glance.frame, "reversals": turned, "means": means })));
            }
        }

        // The link and the rules.
        for event in facts.events {
            let Some(kind) = event["kind"].as_str() else { continue };
            if kind == super::CORRECTION && event["cause"] == integra_client::Cause::Misprediction.name() {
                self.corrections.push_back(now);
            }
            if self.vocabulary.errors.contains(&kind) {
                found.push(("error", json!({ "message": event["message"] })));
            }
            if !ROUTINE.contains(&kind) && !self.vocabulary.routine.contains(&kind) {
                self.happened.entry(kind.to_owned()).or_default().push_back(now);
            }
        }
        while self.corrections.front().is_some_and(|t| now - t > WINDOW_MS) {
            self.corrections.pop_front();
        }
        if self.corrections.len() >= STORM_CORRECTIONS {
            found.push(("correction_storm", json!({ "corrections": self.corrections.len(), "within_ms": WINDOW_MS })));
        }
        for (kind, times) in &mut self.happened {
            while times.front().is_some_and(|t| now - t > LOOP_MS) {
                times.pop_front();
            }
            if times.len() >= LOOP_EVENTS {
                found.push(("loop", json!({ "event": kind, "times": times.len(), "within_ms": LOOP_MS })));
            }
        }
        self.happened.retain(|_, times| !times.is_empty());
        self.stalled_since = if facts.stalled { self.stalled_since.or(Some(now)) } else { None };
        if let Some(since) = self.stalled_since
            && now - since > STALL_MS
        {
            found.push(("stall", json!({ "for_ms": round(now - since) })));
        }

        // Each kind once in a while.
        found.retain(|(kind, _)| {
            let quiet = self.said.get(kind).is_none_or(|at| now - at >= QUIET_MS);
            if quiet {
                self.said.insert(kind, now);
            }
            quiet
        });
        found
    }
}

/// How many times a series of steps turns back, counting only steps over [`FLICKER_STEP_M`].
fn reversals(steps: impl Iterator<Item = f32>) -> usize {
    reversals_over(steps, FLICKER_STEP_M)
}

/// How many times a series of steps turns back, counting only steps over `least`.
fn reversals_over(steps: impl Iterator<Item = f32>, least: f32) -> usize {
    let mut last = 0.0f32;
    let mut count = 0;
    for step in steps.filter(|s| s.abs() > least) {
        if last != 0.0 && step.signum() != last.signum() {
            count += 1;
        }
        last = step;
    }
    count
}

/// How many times the camera's eye turns back on its path (a step against the one before).
fn eye_reversals(eyes: &[[f32; 3]]) -> usize {
    let steps: Vec<[f32; 3]> =
        eyes.windows(2).map(|w| [w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]]).collect();
    let long = |s: &[f32; 3]| distance(*s, [0.0; 3]) > FLICKER_STEP_M;
    let mut count = 0;
    let mut last: Option<[f32; 3]> = None;
    for step in steps.iter().filter(|s| long(s)) {
        if let Some(before) = last {
            let dot = before[0] * step[0] + before[1] * step[1] + before[2] * step[2];
            let cos = dot / (distance(before, [0.0; 3]) * distance(*step, [0.0; 3]));
            if cos < -0.5 {
                count += 1;
            }
        }
        last = Some(*step);
    }
    count
}

/// Whether the newest picture of `pictures` (frames in a row) ends a short run of blank ones
/// between ordinary pictures: what it was, if so.
fn blank_run(pictures: &VecDeque<Glance>) -> Option<Value> {
    let blank = |g: &Glance| g.dark > BLANK_SHARE || g.bright > BLANK_SHARE;
    let mut newest_first = pictures.iter().rev();
    if blank(newest_first.next()?) {
        return None;
    }
    let run: Vec<&Glance> = newest_first.by_ref().take_while(|g| blank(g)).collect();
    // The ordinary picture before the run (`take_while` consumed it).
    let before = pictures.len().checked_sub(run.len() + 2).map(|i| &pictures[i])?;
    if run.is_empty() || run.len() as u64 > BLANK_FRAMES || blank(before) {
        return None;
    }
    let first = run.last()?;
    Some(json!({
        "frame": first.frame,
        "frames": run.len(),
        "picture": if first.dark > BLANK_SHARE { "black" } else { "white" },
        "mean_before": round(before.mean.into()),
    }))
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOCABULARY: Vocabulary = Vocabulary { routine: &["state"], travels: &["moved"], errors: &["error"] };

    fn glance(frame: u64, mean: f32) -> Glance {
        let dark = if mean < 0.01 { 1.0 } else { 0.0 };
        let bright = if mean > 0.99 { 1.0 } else { 0.0 };
        Glance { frame, mean, dark, bright }
    }

    fn judge(anomalies: &mut Anomalies, frame: u64, glances: &[Glance]) -> Vec<&'static str> {
        let facts = Facts {
            now_ms: frame as f64 * 16.0,
            dt_ms: 16.0,
            playing: true,
            disturbed: false,
            eye: Some([0.0, 2.0, 5.0]),
            target: Some([0.0, 1.0, 0.0]),
            own: Some([0.0, 0.0, 0.0]),
            stalled: false,
            events: &[],
            glances,
        };
        anomalies.observe(&facts).into_iter().map(|(kind, _)| kind).collect()
    }

    #[test]
    fn one_black_frame_between_ordinary_ones_is_noticed_once_it_has_passed() {
        let mut anomalies = Anomalies::new(VOCABULARY);
        let mut said = Vec::new();
        for frame in 1..20 {
            let mean = if frame == 10 { 0.0 } else { 0.4 };
            said.extend(judge(&mut anomalies, frame, &[glance(frame, mean)]));
        }
        assert_eq!(said, vec!["blank_frame"]);
    }

    #[test]
    fn a_fade_to_black_is_not_a_blank_frame() {
        let mut anomalies = Anomalies::new(VOCABULARY);
        let mut said = Vec::new();
        for frame in 1..40 {
            let mean = if (10..30).contains(&frame) { 0.0 } else { 0.4 };
            said.extend(judge(&mut anomalies, frame, &[glance(frame, mean)]));
        }
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn a_picture_strobing_bright_and_dark_flickers() {
        let mut anomalies = Anomalies::new(VOCABULARY);
        let mut said = Vec::new();
        for frame in 1..40 {
            let mean = if frame % 2 == 0 { 0.7 } else { 0.3 };
            said.extend(judge(&mut anomalies, frame, &[glance(frame, mean)]));
        }
        assert_eq!(said, vec!["picture_flicker"]);
    }

    #[test]
    fn events_are_read_as_the_vocabulary_names_them() {
        let mut anomalies = Anomalies::new(VOCABULARY);
        let mut said = Vec::new();
        for frame in 1..40u64 {
            let events = [json!({ "kind": "state" }), json!({ "kind": if frame == 30 { "error" } else { "state" } })];
            // The camera leaps at frame 20 while you stand still, with a travel: no jump.
            let eye = if frame < 20 { [0.0, 2.0, 5.0] } else { [50.0, 2.0, 5.0] };
            let travel = [json!({ "kind": "moved" })];
            let facts = Facts {
                now_ms: frame as f64 * 16.0,
                dt_ms: 16.0,
                playing: true,
                disturbed: false,
                eye: Some(eye),
                target: Some([eye[0], 1.0, 0.0]),
                own: Some([0.0, 0.0, 0.0]),
                stalled: false,
                events: if frame == 20 { &travel[..] } else { &events[..] },
                glances: &[],
            };
            said.extend(anomalies.observe(&facts).into_iter().map(|(kind, _)| kind));
        }
        // Two routine states a frame are never a loop; the error is said.
        assert_eq!(said, vec!["error"]);
    }

    #[test]
    fn frames_not_in_a_row_are_not_compared() {
        let mut anomalies = Anomalies::new(VOCABULARY);
        let mut said = Vec::new();
        for frame in (1..60).step_by(2) {
            let mean = if frame == 21 { 0.0 } else { 0.4 };
            said.extend(judge(&mut anomalies, frame, &[glance(frame, mean)]));
        }
        assert!(said.is_empty(), "{said:?}");
    }
}
