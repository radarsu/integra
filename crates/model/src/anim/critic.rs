//! What numbers can say about whether a motion moves like a body: the critic an author (a person
//! or a language model) reads between writing key poses and watching them.
//!
//! Nobody can watch motion from its data, and a model cannot watch it at all. But the ways
//! authored motion goes wrong are few and each leaves a mark that can be measured against what
//! captured people do ([`Measures`]):
//!
//! - **Unison.** Interpolating whole poses moves every joint on the same curve: all start, peak
//!   and stop together. A body never does; its parts overlap. [`Measures::unison`] is how alike
//!   the joints' speed profiles are, [`Measures::stops`] how often the whole body halts between
//!   two movements, [`Measures::corners`] how often its joints change speed in a single frame.
//! - **Order.** Force comes from the ground up: hips, chest, shoulder, elbow, wrist, each a few
//!   hundredths of a second after the last. [`Measures::sequence_ms`] is that lag in a blow.
//! - **Weight.** Standing, the centre of mass stays over the feet ([`Measures::off_balance_cm`]).
//!   In the air it flies a parabola and the body's angular momentum cannot change
//!   ([`Measures::flight_cm`], [`Measures::spin_drift`]). Planted feet neither slide nor sink
//!   ([`Measures::slide_cm_s`], [`Measures::sink_cm`]).
//! - **Anatomy.** Elbows and knees bend one way, and no joint turns further than a joint can
//!   ([`Measures::limit_deg`]).
//! - **Life.** A living body is never perfectly still ([`Measures::frozen_s`]); a blow is fastest
//!   as it lands ([`Measures::contact_speed`], measured, not judged: a seal or a cast need not be).
//!
//! [`critique`] measures a [`Track`] on a [`Body`] and turns what it finds into [`Finding`]s: what
//! is wrong, when, by how much, and what to change. `integra model critique` prints them. It can
//! say a motion is broken or stiff; it cannot say a clean one is good: that is what watching it,
//! captured in the game, is for.

use serde::Serialize;

use super::body::{Body, Posed};
use super::humanoid::{BONE_COUNT, BONES, bone};
use super::track::Track;
use crate::math::{Quat, V3};

/// What was measured. Distances in centimetres on the reference body, times in seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Measures {
    /// How alike the moving joints' speed profiles are (the mean correlation between them, 0..1):
    /// near 1 they all speed up and slow down as one. `None` when fewer than four joints move.
    pub unison: Option<f32>,
    /// Whole-body stops between two movements, per second of motion.
    pub stops: f32,
    /// Frames in which a third or more of the moving joints change speed abruptly, per second.
    pub corners: f32,
    /// With a hand faster than [`BLOW_SPEED`]: how long after the hips that hand does its
    /// turning, milliseconds. Negative: the hand leads.
    pub sequence_ms: Option<f32>,
    /// The fastest a hand moves, metres per second, and when.
    pub hand_speed: f32,
    pub hand_speed_at: f32,
    /// With a `key` event: the fastest hand's speed at it as a share of its fastest (0..1): a
    /// blow is fastest as it lands (a seal or a cast need not be).
    pub contact_speed: Option<f32>,
    /// The longest the whole body is perfectly still.
    pub frozen_s: f32,
    /// How fast two planted feet move against each other (the mean over all such contact, and
    /// the worst), cm per second.
    pub slide_cm_s: f32,
    pub slide_worst_cm_s: f32,
    /// The deepest a foot goes below the ground.
    pub sink_cm: f32,
    /// The furthest the centre of mass stays outside what the body stands on (planted feet, a
    /// knee or hand on the ground) through a hold.
    pub off_balance_cm: f32,
    /// In a hop (off the ground and back within the motion): the furthest the centre of mass
    /// strays from the parabola gravity allows.
    pub flight_cm: f32,
    /// In the air: how much the body's angular momentum changes, as the turning rate that change
    /// would give the whole body, radians per second.
    pub spin_drift: f32,
    /// The furthest a joint turns past what it can, degrees.
    pub limit_deg: f32,
}

/// One thing wrong.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// What kind: `unison`, `stop`, `corner`, `order`, `frozen`, `slide`, `sink`, `balance`,
    /// `flight`, `spin`, `limit`.
    pub kind: &'static str,
    /// When, seconds from the start (the worst moment of it).
    pub at: f32,
    /// How bad: 0 a blemish .. 1 broken.
    pub severity: f32,
    /// What was measured, and what to change.
    pub what: String,
}

/// A motion's critique.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Critique {
    pub seconds: f32,
    pub frames: usize,
    pub measures: Measures,
    /// Worst first.
    pub findings: Vec<Finding>,
    /// 100 nothing found .. 0.
    pub score: f32,
}

/// A hand faster than this (m/s) is striking or throwing.
pub const BLOW_SPEED: f32 = 3.0;
/// A joint turning slower than this (rad/s) at its fastest is not counted as moving.
const MOVING: f32 = 0.6;
/// Bones whose turning is read: the body's, not its fingers' or toes'.
const READ: [usize; 17] = [
    bone::HIPS,
    bone::SPINE,
    bone::CHEST,
    bone::NECK,
    bone::HEAD,
    bone::UPPER_ARM_L,
    bone::FOREARM_L,
    bone::HAND_L,
    bone::UPPER_ARM_R,
    bone::FOREARM_R,
    bone::HAND_R,
    bone::THIGH_L,
    bone::SHIN_L,
    bone::FOOT_L,
    bone::THIGH_R,
    bone::SHIN_R,
    bone::FOOT_R,
];

/// The motion read once: every frame posed, every joint's turning between frames.
struct Read<'a> {
    track: &'a Track,
    body: &'a Body,
    posed: Vec<Posed>,
    dt: f32,
    /// Steps from one frame to the next.
    steps: usize,
    /// Per step and bone, how it turns in its parent (rad/s, as a rotation vector).
    local: Vec<[V3; BONE_COUNT]>,
    /// Per step and bone, how it turns in model space.
    global: Vec<[V3; BONE_COUNT]>,
}

impl<'a> Read<'a> {
    fn new(track: &'a Track, body: &'a Body) -> Read<'a> {
        let posed: Vec<Posed> = track.frames.iter().map(|s| body.pose(s)).collect();
        let (dt, steps) = (track.dt(), track.intervals());
        let turn = |a: Quat, b: Quat| (a.conjugate() * b).to_scaled_axis() * (1.0 / dt);
        let next = |f: usize| (f + 1) % track.frames.len();
        let local = (0..steps)
            .map(|f| std::array::from_fn(|b| turn(track.frames[f].rotations[b], track.frames[next(f)].rotations[b])))
            .collect();
        let global =
            (0..steps).map(|f| std::array::from_fn(|b| turn(posed[f].globals[b], posed[next(f)].globals[b]))).collect();
        Read { track, body, posed, dt, steps, local, global }
    }

    fn next(&self, f: usize) -> usize {
        (f + 1) % self.posed.len()
    }

    /// Seconds at the middle of step `f`.
    fn mid(&self, f: usize) -> f32 {
        (f as f32 + 0.5) * self.dt
    }

    /// A joint's speed over step `f`, metres per second.
    fn joint_speed(&self, joint: usize, f: usize) -> f32 {
        (self.posed[self.next(f)].joints[joint] - self.posed[f].joints[joint]).length() / self.dt * self.body.leg
    }

    /// The bones that move, with each one's fastest turning.
    fn moving(&self) -> Vec<(usize, f32)> {
        READ.iter()
            .map(|&b| (b, self.local.iter().map(|w| w[b].length()).fold(0.0, f32::max)))
            .filter(|(_, peak)| *peak > MOVING)
            .collect()
    }
}

/// Measure `track` on `body` and say what is wrong with it.
pub fn critique(track: &Track, body: &Body) -> Critique {
    let read = Read::new(track, body);
    let mut measures = Measures::default();
    let mut findings = Vec::new();
    if read.steps >= 2 {
        together(&read, &mut measures, &mut findings);
        blow(&read, &mut measures, &mut findings);
        still(&read, &mut measures, &mut findings);
        feet(&read, &mut measures, &mut findings);
        balance(&read, &mut measures, &mut findings);
        flight(&read, &mut measures, &mut findings);
        limits(&read, &mut measures, &mut findings);
    }
    findings.sort_by(|a, b| b.severity.total_cmp(&a.severity));
    let score = (100.0 - findings.iter().map(|f| 6.0 + 24.0 * f.severity).sum::<f32>()).max(0.0);
    Critique { seconds: track.duration(), frames: track.frames.len(), measures, findings, score }
}

fn finding(findings: &mut Vec<Finding>, kind: &'static str, at: f32, severity: f32, what: String) {
    findings.push(Finding { kind, at, severity: severity.clamp(0.0, 1.0), what });
}

/// How far `x` is from `ok` towards `bad`, 0..1.
fn towards(x: f32, ok: f32, bad: f32) -> f32 {
    ((x - ok) / (bad - ok)).clamp(0.0, 1.0)
}

/// Unison, whole-body stops and corners.
fn together(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let moving = read.moving();
    if moving.len() < 4 {
        return;
    }
    let seconds = read.steps as f32 * read.dt;
    // Each moving bone's speed profile, its fastest 1.
    let profiles: Vec<Vec<f32>> =
        moving.iter().map(|&(b, peak)| read.local.iter().map(|w| w[b].length() / peak).collect()).collect();
    let mean = |p: &[f32]| p.iter().sum::<f32>() / p.len() as f32;
    let (mut sum, mut pairs) = (0.0, 0);
    for i in 0..profiles.len() {
        for j in i + 1..profiles.len() {
            let (a, b) = (&profiles[i], &profiles[j]);
            let (ma, mb) = (mean(a), mean(b));
            let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
            for (x, y) in a.iter().zip(b) {
                ab += (x - ma) * (y - mb);
                aa += (x - ma) * (x - ma);
                bb += (y - mb) * (y - mb);
            }
            if aa > 1e-9 && bb > 1e-9 {
                sum += ab / (aa * bb).sqrt();
                pairs += 1;
            }
        }
    }
    if pairs > 0 {
        let unison = sum / pairs as f32;
        measures.unison = Some(unison);
        if unison > UNISON_OK {
            let what = format!(
                "the joints move in unison ({unison:.2}; captured people: {UNISON_OK:.2} or less): every joint speeds up \
                 and slows down on one curve, the mark of whole poses interpolated. Let the hips and chest lead and \
                 the arms follow (raise `motion.overlap`), or offset limbs between keys"
            );
            finding(findings, "unison", 0.0, towards(unison, UNISON_OK, 0.95), what);
        }
    }
    // The whole body's activity: the mean of the profiles.
    let activity: Vec<f32> =
        (0..read.steps).map(|f| profiles.iter().map(|p| p[f]).sum::<f32>() / profiles.len() as f32).collect();
    let span = ((0.3 / read.dt) as usize).max(2);
    let mut stops = Vec::new();
    for f in 1..read.steps.saturating_sub(1) {
        let lowest = activity[f] <= activity[f - 1] && activity[f] < activity[f + 1];
        let before = activity[f.saturating_sub(span)..f].iter().copied().fold(0.0, f32::max);
        let after = activity[f + 1..(f + 1 + span).min(read.steps)].iter().copied().fold(0.0, f32::max);
        if lowest && activity[f] < 0.12 && before > 0.35 && after > 0.35 {
            stops.push(read.mid(f));
        }
    }
    measures.stops = stops.len() as f32 / seconds;
    for at in stops {
        let what = format!(
            "the whole body halts at {at:.2} s between two movements: every joint turns back in the same frame. \
             Let some of it carry on through that pose (the hips already returning, a hand still arriving: put \
             their extremes on the keys either side), or hold the pose on purpose"
        );
        finding(findings, "stop", at, 0.5, what);
    }
    // Corners: a bone's turning jumps in one frame, its neighbours' changes small beside it.
    let mut corners = Vec::new();
    for f in 2..read.steps.saturating_sub(1) {
        let jump = |b: usize, f: usize| (read.local[f][b] - read.local[f - 1][b]).length();
        let cornering = moving
            .iter()
            .filter(|&&(b, _)| {
                let here = jump(b, f);
                here > 2.0 && here > 3.0 * 0.5 * (jump(b, f - 1) + jump(b, f + 1))
            })
            .count();
        // A blow landing is a break that is meant.
        let landing = read.track.events.get("key").is_some_and(|key| (f as f32 * read.dt - key).abs() < 1.5 * read.dt);
        if cornering * 3 >= moving.len() && !landing {
            corners.push(f as f32 * read.dt);
        }
    }
    measures.corners = corners.len() as f32 / seconds;
    if measures.corners > CORNERS_OK {
        let listed: Vec<String> = corners.iter().take(6).map(|t| format!("{t:.2}")).collect();
        let what = format!(
            "the joints change speed in a single frame {} times ({:.1} a second; captured people: under \
             {CORNERS_OK:.1}), at {} s: the velocity breaks where one key's easing meets the next",
            corners.len(),
            measures.corners,
            listed.join(", ")
        );
        finding(findings, "corner", corners[0], towards(measures.corners, CORNERS_OK, 6.0), what);
    }
}

/// Captured motion's unison stays under this.
const UNISON_OK: f32 = 0.6;
/// Captured motion corners less often than this, per second.
const CORNERS_OK: f32 = 1.0;

/// A blow: the order the body turns in, and how fast the hand is as it lands.
fn blow(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let hands = [(bone::HAND_L, bone::FOREARM_L, bone::UPPER_ARM_L), (bone::HAND_R, bone::FOREARM_R, bone::UPPER_ARM_R)];
    let fastest = |hand: usize| {
        (0..read.steps).map(|f| (read.joint_speed(hand, f), f)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
    };
    let (left, right) = (fastest(hands[0].0), fastest(hands[1].0));
    let (side, (speed, peak)) = if left.0 > right.0 { (0, left) } else { (1, right) };
    measures.hand_speed = speed;
    measures.hand_speed_at = read.mid(peak);
    if speed < BLOW_SPEED {
        return;
    }
    let (hand, forearm, upper) = hands[side];
    // Each link's turning in model space within a quarter of a second of the hand's fastest
    // moment: when, on average, it does it.
    let span = (0.25 / read.dt) as usize;
    let (from, to) = (peak.saturating_sub(span), (peak + span + 1).min(read.steps));
    let when = |b: usize| {
        let (mut sum, mut total) = (0.0, 0.0);
        for f in from..to {
            let w = read.global[f][b].length().powi(2);
            sum += w * read.mid(f);
            total += w;
        }
        (total > 1e-6).then(|| sum / total)
    };
    if let (Some(hips), Some(end)) = (when(bone::HIPS), when(hand)) {
        let chain = [bone::CHEST, upper, forearm].map(when);
        let lag = (end - hips) * 1000.0;
        measures.sequence_ms = Some(lag);
        if lag < SEQUENCE_OK && read.track.events.contains_key("key") {
            let times: Vec<String> = [Some(hips)]
                .into_iter()
                .chain(chain)
                .chain([Some(end)])
                .map(|t| t.map_or("-".into(), |t| format!("{:.0}", t * 1000.0)))
                .collect();
            let what = format!(
                "the blow at {:.2} s starts from the hand: it turns {:.0} ms before the hips (hips, chest, upper \
                 arm, forearm, hand at {} ms; force comes from the ground up, each link after the last). Turn the \
                 hips first and let the arm come late",
                read.mid(peak),
                -lag,
                times.join(" ")
            );
            finding(findings, "order", read.mid(peak), towards(-lag, -SEQUENCE_OK, 120.0), what);
        }
    }
    if let Some(&key) = read.track.events.get("key") {
        let f = ((key / read.dt - 0.5).round().max(0.0) as usize).min(read.steps - 1);
        // The frame it lands in or the one before: a blow stopped by its target is slow after.
        let at_contact = read.joint_speed(hand, f).max(read.joint_speed(hand, f.saturating_sub(1)));
        measures.contact_speed = Some(at_contact / speed);
    }
}

/// A blow's hand may turn this long before its hips (it leads by a negative lag), milliseconds.
const SEQUENCE_OK: f32 = -30.0;

/// The body perfectly still.
fn still(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let (mut longest, mut ending, mut run) = (0usize, 0usize, 0usize);
    for f in 0..read.steps {
        let turning = READ.iter().map(|&b| read.local[f][b].length()).fold(0.0, f32::max);
        let travel = (read.track.frames[read.next(f)].root - read.track.frames[f].root).length() / read.dt;
        run = if turning < 0.01 && travel < 0.002 { run + 1 } else { 0 };
        if run > longest {
            (longest, ending) = (run, f);
        }
    }
    measures.frozen_s = longest as f32 * read.dt;
    if measures.frozen_s > FROZEN_OK {
        let from = (ending + 1 - longest) as f32 * read.dt;
        let what = format!(
            "the body is perfectly still for {:.2} s from {from:.2} s: a held pose still breathes, sways and \
             settles. Drift the pose a little across the hold (two keys a few degrees apart)",
            measures.frozen_s
        );
        finding(findings, "frozen", from, towards(measures.frozen_s, FROZEN_OK, 1.0), what);
    }
}

/// A body may be perfectly still this long, seconds.
const FROZEN_OK: f32 = 0.25;

/// Planted feet: moving against each other, and sinking into the ground.
fn feet(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let cm = read.body.leg * 100.0;
    let (mut slid, mut planted, mut worst, mut worst_at) = (0.0, 0usize, 0.0f32, 0.0);
    let (mut sink, mut sink_at) = (0.0f32, 0.0);
    let apart = |f: usize| read.posed[f].joints[bone::FOOT_L] - read.posed[f].joints[bone::FOOT_R];
    for f in 0..read.steps {
        let (a, b) = (&read.track.frames[f], &read.track.frames[read.next(f)]);
        // Authored motion plays in place while the rules carry the body, so one planted foot may
        // travel; two cannot travel apart.
        if a.contact.iter().chain(&b.contact).all(|c| *c >= 0.5) {
            let d = apart(read.next(f)) - apart(f);
            let speed = V3::new(d.x, 0.0, d.z).length() / read.dt * cm;
            slid += speed;
            planted += 1;
            if speed > worst {
                (worst, worst_at) = (speed, read.mid(f));
            }
        }
        for (foot, ankle) in [bone::FOOT_L, bone::FOOT_R].into_iter().enumerate() {
            if a.contact[foot] >= 0.5 {
                let under = (read.body.ankle - read.posed[f].joints[ankle].y) * cm;
                if under > sink {
                    (sink, sink_at) = (under, f as f32 * read.dt);
                }
            }
        }
    }
    if planted > 0 {
        measures.slide_cm_s = slid / planted as f32;
        measures.slide_worst_cm_s = worst;
    }
    measures.sink_cm = sink;
    if worst > SLIDE_OK {
        let what = format!(
            "with both feet planted they move against each other at up to {worst:.0} cm/s (at {worst_at:.2} s; \
             {:.0} cm/s over all such contact): a foot marked in contact stays where it is set down. Keep its place \
             from key to key (`plant`), or unmark the foot that moves",
            measures.slide_cm_s
        );
        finding(findings, "slide", worst_at, towards(worst, SLIDE_OK, 150.0), what);
    }
    if sink > SINK_OK {
        let what = format!(
            "a planted foot is {sink:.0} cm under the ground at {sink_at:.2} s: raise the hips (`root` y) or bend \
             the knee more"
        );
        finding(findings, "sink", sink_at, towards(sink, SINK_OK, 20.0), what);
    }
}

/// Two planted feet move against each other slower than this, cm per second, at their worst.
const SLIDE_OK: f32 = 30.0;
/// And go no deeper than this, centimetres.
const SINK_OK: f32 = 6.0;

/// Held nearly still, the weight is over what the body stands on.
fn balance(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let cm = read.body.leg * 100.0;
    let (mut worst, mut at) = (0.0f32, 0.0);
    let held = ((HELD / read.dt).round() as usize).max(2);
    let still = |f: usize| {
        (read.posed[read.next(f)].com - read.posed[f].com).length() / read.dt * read.body.leg < 0.15
    };
    let mut f = 0;
    while f < read.steps {
        if !still(f) {
            f += 1;
            continue;
        }
        let from = f;
        while f < read.steps && still(f) {
            f += 1;
        }
        if f - from < held {
            continue;
        }
        // The best the hold does: a body can catch itself for a moment, not for the whole of it.
        let gap = (from..f)
            .filter_map(|k| read.body.support_gap(&read.posed[k], read.track.frames[k].contact.map(|c| c >= 0.5)))
            .fold(f32::MAX, f32::min);
        if gap < f32::MAX && gap * cm > worst {
            (worst, at) = (gap * cm, from as f32 * read.dt);
        }
    }
    measures.off_balance_cm = worst;
    if worst > BALANCE_OK {
        let what = format!(
            "from {at:.2} s the body holds nearly still with its weight {worst:.0} cm outside what it stands on: it \
             would fall. Bring the hips back over the feet (`weight`), widen the stance, or put a hand or knee down"
        );
        finding(findings, "balance", at, towards(worst, BALANCE_OK, 30.0), what);
    }
}

/// A hold is this long or longer, seconds.
const HELD: f32 = 0.25;
/// A body held still may carry its weight this far outside its support (the reference body is
/// not the character's own), centimetres.
const BALANCE_OK: f32 = 8.0;

/// In the air: a parabola, and no change of angular momentum.
fn flight(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let cm = read.body.leg * 100.0;
    let air = read.body.airborne(read.track, &read.posed);
    let flown = read.track.events.contains_key("takeoff");
    let n = read.posed.len();
    let mut f = 0;
    while f < n {
        if !air[f] {
            f += 1;
            continue;
        }
        let from = f;
        while f < n && air[f] {
            f += 1;
        }
        let to = f - 1;
        // A hop: it leaves the ground and comes back to it within the motion, by itself (a jump
        // the rules fly is drawn on their arc).
        let hop = !read.track.looping && !flown && from > 0 && to + 1 < n;
        if hop && to > from {
            let (t0, t1) = (from as f32 - 1.0, to as f32 + 1.0);
            let (c0, c1) = (read.posed[from - 1].com, read.posed[to + 1].com);
            let g = read.body.gravity() * read.dt * read.dt;
            for k in from..=to {
                let u = (k as f32 - t0) / (t1 - t0);
                let path = c0.lerp(c1, u) + V3::Y * (0.5 * g * (k as f32 - t0) * (t1 - k as f32));
                let off = (read.posed[k].com - path).length() * cm;
                if off > measures.flight_cm {
                    measures.flight_cm = off;
                    if off > FLIGHT_OK {
                        findings.retain(|f| f.kind != "flight");
                        let what = format!(
                            "in the air from {:.2} to {:.2} s the centre of mass is {off:.0} cm off the parabola \
                             gravity allows (at {:.2} s): nothing can push a body in flight. Carry the hips so the \
                             whole body, limbs tucked or thrown, keeps to one arc (`motion.flight`)",
                            from as f32 * read.dt,
                            (to + 1) as f32 * read.dt,
                            k as f32 * read.dt
                        );
                        finding(findings, "flight", k as f32 * read.dt, towards(off, FLIGHT_OK, 25.0), what);
                    }
                }
            }
        }
        // Angular momentum through the stretch, against its mean.
        if to > from + 1 {
            let momenta: Vec<V3> =
                (from..to).map(|k| read.body.angular_momentum(&read.posed[k], &read.posed[k + 1], read.dt)).collect();
            let mean = momenta.iter().fold(V3::ZERO, |a, b| a + *b) * (1.0 / momenta.len() as f32);
            for (k, l) in momenta.iter().enumerate() {
                let inertia = read.body.inertia(&read.posed[from + k]);
                let drift = super::body::solve(&inertia, *l - mean).length();
                if drift > measures.spin_drift {
                    measures.spin_drift = drift;
                    if drift > SPIN_OK {
                        findings.retain(|f| f.kind != "spin");
                        let at = read.mid(from + k);
                        let what = format!(
                            "in the air the body's spin changes by {drift:.1} rad/s (at {at:.2} s) with nothing to \
                             push against: tucking must speed a turn and opening slow it, and a limb thrown one way \
                             turns the rest the other (`motion.flight`)"
                        );
                        finding(findings, "spin", at, towards(drift, SPIN_OK, 6.0), what);
                    }
                }
            }
        }
    }
}

/// A hop's centre of mass keeps within this of its parabola, centimetres.
const FLIGHT_OK: f32 = 5.0;
/// And its spin within this, radians per second.
const SPIN_OK: f32 = 1.5;

/// A hinge: the bone, its name, the axis it bends about in its parent and its own long axis
/// (canonical rest), and how far it may bend, degrees. The left side's; the right's are mirrored.
const HINGES: [(usize, &str, V3, V3, f32); 2] = [
    (bone::FOREARM_L, "elbow", V3::new(0.0, -1.0, 0.0), V3::X, 155.0),
    (bone::SHIN_L, "knee", V3::X, V3::new(0.0, -1.0, 0.0), 160.0),
];
/// How far each ball joint may swing from rest (its roll about its own length apart), degrees.
const BALLS: [(usize, &str, V3, f32); 6] = [
    (bone::SPINE, "spine", V3::Y, 40.0),
    (bone::CHEST, "chest", V3::Y, 40.0),
    (bone::NECK, "neck", V3::Y, 45.0),
    (bone::HEAD, "head", V3::Y, 50.0),
    (bone::HAND_L, "wrist (l)", V3::X, 90.0),
    (bone::HAND_R, "wrist (r)", V3::X, 90.0),
];
/// How far the spine's joints and the neck's may roll about their own length, degrees.
const ROLL: f32 = 50.0;
/// A hinge may bend the wrong way by this much before it reads as broken, degrees: an elbow or a
/// knee stretched past straight, as many are. No captured clip bends one backwards at all.
const HINGE_SLACK: f32 = 10.0;
/// And off its axis by this much, degrees, and by 0.3 more for every degree it is bent (a limb's
/// roll is shared loosely between its two bones in captures: the worst of them is 33 by this
/// measure, the orb cast's elbow). Authored key poses are rolled onto their hinges by the
/// compiler ([`anatomy`](super::anatomy)), so one flagged here is a pose no arm or leg can take.
const SIDEWAYS: f32 = 30.0;

/// Joints past what a joint can do.
fn limits(read: &Read, measures: &mut Measures, findings: &mut Vec<Finding>) {
    let mut worst: Option<(f32, f32, String)> = None;
    let mut note = |over: f32, at: f32, what: String| {
        if over > worst.as_ref().map_or(0.0, |w| w.0) {
            worst = Some((over, at, what));
        }
    };
    // A rotation as its swing (a rotation vector across `long`) and its roll about `long`, degrees.
    let split = |q: Quat, long: V3| {
        let roll = q.twist_cardinal(long);
        ((q * roll.conjugate()).to_scaled_axis(), roll.to_scaled_axis().dot(long).to_degrees())
    };
    for (f, s) in read.track.frames.iter().enumerate() {
        let at = f as f32 * read.dt;
        for (left, name, hinge, long, most) in HINGES {
            let right = (super::humanoid::mirror(left), V3::new(hinge.x, -hinge.y, -hinge.z), long.mirror_x());
            for (b, hinge, long) in [(left, hinge, long), right] {
                let (swing, _) = split(s.rotations[b], long);
                let bend = swing.dot(hinge).to_degrees();
                let off = (swing - hinge * swing.dot(hinge)).length().to_degrees();
                let side = BONES[b].rsplit('.').next().unwrap_or("");
                if -bend > HINGE_SLACK {
                    note(-bend - HINGE_SLACK, at, format!("the {name} ({side}) bends {:.0} degrees backwards", -bend));
                }
                if bend > most {
                    note(bend - most, at, format!("the {name} ({side}) folds {bend:.0} degrees, past {most:.0}"));
                }
                if off > SIDEWAYS + 0.3 * bend.abs() {
                    let over = off - SIDEWAYS - 0.3 * bend.abs();
                    note(over, at, format!("the {name} ({side}) bends {off:.0} degrees sideways, off its hinge"));
                }
            }
        }
        for (b, name, long, most) in BALLS {
            let (swing, roll) = split(s.rotations[b], long);
            let swung = swing.length().to_degrees();
            if swung > most {
                note(swung - most, at, format!("the {name} bends {swung:.0} degrees, past {most:.0}"));
            }
            if long == V3::Y && roll.abs() > ROLL {
                note(roll.abs() - ROLL, at, format!("the {name} twists {:.0} degrees, past {ROLL:.0}", roll.abs()));
            }
        }
    }
    if let Some((over, at, what)) = worst {
        measures.limit_deg = over;
        if over > LIMIT_OK {
            let what = format!("at {at:.2} s {what}: no joint goes there. Share the turn with the joints next to it");
            finding(findings, "limit", at, towards(over, LIMIT_OK, 60.0), what);
        }
    }
}

/// A joint past its range by less than this is within the body's own variety, degrees.
const LIMIT_OK: f32 = 10.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::clip::Sample;

    /// A track of `frames` frames at 60 a second, each made by `pose` from its time in seconds.
    fn track(frames: usize, pose: impl Fn(f32) -> Sample) -> Track {
        Track {
            fps: 60.0,
            looping: false,
            frames: (0..frames).map(|f| pose(f as f32 / 60.0)).collect(),
            events: Default::default(),
        }
    }

    fn kinds(c: &Critique) -> Vec<&'static str> {
        c.findings.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn joints_swung_on_one_curve_are_called_out_and_joints_that_overlap_are_not() {
        let body = Body::standard();
        let bones = [bone::SPINE, bone::CHEST, bone::UPPER_ARM_L, bone::FOREARM_L, bone::UPPER_ARM_R, bone::HEAD];
        // Stop and go, every joint on the same ease: two moves with a dead stop between them.
        let ease = |t: f32| {
            let u = (t / 0.4).fract();
            (t / 0.4).floor() + u * u * (3.0 - 2.0 * u)
        };
        let stiff = track(49, |t| {
            let mut s = Sample::default();
            for (k, b) in bones.into_iter().enumerate() {
                s.rotations[b] = Quat::from_axis_angle(V3::X, 0.3 * (1.0 + 0.2 * k as f32) * ease(t));
            }
            s
        });
        let c = critique(&stiff, &body);
        assert!(c.measures.unison.unwrap() > 0.95, "{:?}", c.measures);
        assert!(kinds(&c).contains(&"unison") && kinds(&c).contains(&"stop"), "{:?}", c.findings);
        assert!((c.findings.iter().find(|f| f.kind == "stop").unwrap().at - 0.4).abs() < 0.03);
        // The same turns, each joint on its own beat.
        let loose = track(49, |t| {
            let mut s = Sample::default();
            for (k, b) in bones.into_iter().enumerate() {
                let phase = t * (5.0 + 1.3 * k as f32) + 0.9 * k as f32;
                s.rotations[b] = Quat::from_axis_angle(V3::X, 0.3 * phase.sin());
            }
            s
        });
        let c = critique(&loose, &body);
        assert!(c.measures.unison.unwrap() < UNISON_OK, "{:?}", c.measures);
        assert!(!kinds(&c).contains(&"unison") && !kinds(&c).contains(&"stop"), "{:?}", c.findings);
    }

    #[test]
    fn a_still_body_a_sliding_foot_and_a_lean_past_the_toes_are_found() {
        let body = Body::standard();
        let frozen = track(40, |_| Sample::default());
        let c = critique(&frozen, &body);
        assert!(c.measures.frozen_s > 0.6 && kinds(&c) == ["frozen"], "{:?}", c);
        // The whole body carried sideways over planted feet: the rules may do that. One leg swung
        // out from under it while both feet are marked planted: they cannot.
        let carried = track(30, |t| Sample { root: V3::new(0.6 * t, 0.0, 0.0), ..Sample::default() });
        assert!(critique(&carried, &body).measures.slide_worst_cm_s < 0.5);
        let sliding = track(30, |t| {
            let mut s = Sample::default();
            s.rotations[bone::THIGH_L] = Quat::from_axis_angle(V3::Z, t);
            s
        });
        let c = critique(&sliding, &body);
        assert!(c.measures.slide_cm_s > 60.0 && kinds(&c).contains(&"slide"), "{c:?}");
        // Leaning far forward like a plank, feet flat, swaying a little so it is not frozen.
        let leaning = track(40, |t| {
            let mut s = Sample::default();
            let lean = 0.5 + 0.01 * (t * 6.0).sin();
            s.rotations[bone::HIPS] = Quat::from_axis_angle(V3::X, lean);
            for foot in [bone::FOOT_L, bone::FOOT_R] {
                s.rotations[foot] = Quat::from_axis_angle(V3::X, -lean);
            }
            s
        });
        let c = critique(&leaning, &body);
        assert!(c.measures.off_balance_cm > 10.0 && kinds(&c).contains(&"balance"), "{c:?}");
        assert!(c.score < 100.0);
    }

    #[test]
    fn a_knee_bent_backwards_is_past_what_a_joint_can_do() {
        let body = Body::standard();
        let broken = track(20, |t| {
            let mut s = Sample::default();
            s.rotations[bone::SHIN_R] = Quat::from_axis_angle(V3::X, -(0.9 + t));
            s
        });
        let c = critique(&broken, &body);
        assert!(c.measures.limit_deg > 30.0, "{:?}", c.measures);
        let limit = c.findings.iter().find(|f| f.kind == "limit").expect("a limit finding");
        assert!(limit.what.contains("knee (r)") && limit.what.contains("backwards"), "{}", limit.what);
        // Bent the way a knee bends, it is fine.
        let fine = track(20, |t| {
            let mut s = Sample::default();
            s.rotations[bone::SHIN_R] = Quat::from_axis_angle(V3::X, 0.9 + t);
            s
        });
        assert_eq!(critique(&fine, &body).measures.limit_deg, 0.0);
    }

    #[test]
    fn a_hop_must_fly_a_parabola() {
        let body = Body::standard();
        let g = body.gravity();
        // Off the ground from 0.1 s for 0.4 s, the body rigid.
        let hop = |arc: bool| {
            track(37, move |t| {
                let air = t > 0.1 - 1e-4 && t < 0.5 + 1e-4;
                let u = (t - 0.1 + 1.0 / 60.0).max(0.0);
                let span = 0.4 + 2.0 / 60.0;
                let lift = if !air { 0.0 } else if arc { 0.5 * g * u * (span - u) } else { 0.3 };
                Sample {
                    root: V3::new(0.0, lift + 0.002 * (t * 9.0).sin(), 0.0),
                    contact: if air { [0.0, 0.0] } else { [1.0, 1.0] },
                    ..Sample::default()
                }
            })
        };
        let c = critique(&hop(true), &body);
        assert!(c.measures.flight_cm < 1.0 && !kinds(&c).contains(&"flight"), "{:?}", c.measures);
        // Hanging in the air at one height: no parabola at all.
        let c = critique(&hop(false), &body);
        assert!(c.measures.flight_cm > 15.0 && kinds(&c).contains(&"flight"), "{:?}", c.measures);
    }
}
