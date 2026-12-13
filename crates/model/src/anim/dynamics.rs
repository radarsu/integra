//! What a body's mass does to authored motion: passes over a motion's frames, after its key poses
//! are joined ([`flow`](super::flow)) and before it is packed as a clip.
//!
//! - [`inertia`]: nothing with mass starts or stops at once. Each bone of the upper body follows
//!   its authored turning through a damped spring, in model space: it drags behind as the motion
//!   takes off, carries on past where the motion stops and settles back, the loose ends (forearm,
//!   hand) more and for longer than the trunk. At an anchor (a blow's contact) every bone is
//!   exactly where it was authored: the lag closes into the blow, which is how a whip works.
//! - [`balance`]: a body holding still keeps its weight over what it stands on, or it falls. Where
//!   a motion is nearly at rest with its centre of mass outside its planted feet, the hips are
//!   carried back over them, a little inside the edge; the feet stay where they are. A body in
//!   quick motion is left alone: a lunge is a fall that is meant, and the rules carry it.
//! - [`plant`]: a foot set down stays where it was set. Whatever the passes above did to the
//!   hips, each planted leg is solved again (two-bone IK) to keep its ankle where its keys put it,
//!   on a straight path where they move it, the foot turned as authored.
//! - [`fly`]: nothing can push a body in the air. Its centre of mass keeps to the path between
//!   where it left the ground and where it comes back (a parabola when the hop is the motion's
//!   own, a straight line when the rules fly the figure), so limbs tucked or thrown move the
//!   body round its weight, not its weight round the hips. And its angular momentum is kept: the
//!   whole body is turned about its centre of mass by whatever makes up the difference, so a tuck
//!   speeds a turn, opening out slows it, and a limb thrown one way turns the rest the other.

use std::f32::consts::TAU;

use super::body::{Body, Posed, solve};
use super::clip::Sample;
use super::flow::ARMS;
use super::humanoid::{BONE_COUNT, PARENTS, bone};
use super::ik;
use crate::math::{Quat, V3};

/// The sprung bones: each one's natural frequency (oscillations a second), damping ratio and the
/// most it may be off its authored direction (radians). The trunk is stiff and well damped, the
/// arm looser link by link; the hand is the loosest and rings the longest. The head is held (a
/// gaze is kept), the hips and legs are not sprung at all (they carry the body).
const SPRUNG: [(usize, f32, f32, f32); 11] = [
    (bone::SPINE, 10.0, 0.8, 0.05),
    (bone::CHEST, 9.0, 0.75, 0.08),
    (bone::NECK, 10.0, 0.85, 0.05),
    (bone::HEAD, 9.0, 0.85, 0.06),
    (bone::SHOULDER_L, 10.0, 0.8, 0.06),
    (bone::UPPER_ARM_L, 8.0, 0.65, 0.14),
    (bone::FOREARM_L, 7.0, 0.6, 0.18),
    (bone::HAND_L, 6.5, 0.55, 0.24),
    (bone::SHOULDER_R, 10.0, 0.8, 0.06),
    (bone::UPPER_ARM_R, 8.0, 0.65, 0.14),
    (bone::FOREARM_R, 7.0, 0.6, 0.18),
];
/// The right hand's spring: the left's.
const HAND_R: (usize, f32, f32, f32) = (bone::HAND_R, 6.5, 0.55, 0.24);
/// Each frame's spring is stepped this many times.
const SUBSTEPS: usize = 8;
/// Seconds either side of an anchor over which the lag closes and opens again.
const CLOSING: f32 = 0.05;
/// Seconds before a one-shot's end over which what is left of the lag is let go.
const LETTING_GO: f32 = 0.05;

/// Give `frames` (a motion at `fps`) the lag, overshoot and settling of bones that have mass.
/// `anchors` are the seconds at which every bone must be exactly as authored; `grip` is, per
/// frame, how much the two hands hold one thing (0..1: the arms then move as one with the chest);
/// `strength` scales it all (1: as tuned, 0: nothing).
pub fn inertia(frames: &mut [Sample], fps: f32, looping: bool, anchors: &[f32], grip: &[f32], strength: f32) {
    let n = frames.len();
    if n < 3 || strength <= 0.0 {
        return;
    }
    let dt = 1.0 / fps;
    let globals: Vec<[Quat; BONE_COUNT]> = frames.iter().map(Sample::globals).collect();
    // How a bone turns in model space over the step from frame `f` (a one-shot is at rest before
    // its first frame and after its last).
    let spin = |b: usize, f: isize| -> V3 {
        let (a, c) = if looping {
            (f.rem_euclid(n as isize) as usize, (f + 1).rem_euclid(n as isize) as usize)
        } else if f < 0 || f + 1 >= n as isize {
            return V3::ZERO;
        } else {
            (f as usize, f as usize + 1)
        };
        (globals[c][b] * globals[a][b].conjugate()).to_scaled_axis() * fps
    };
    // Per frame and bone, how far off its authored model-space rotation it is (a rotation vector).
    let mut off = vec![[V3::ZERO; BONE_COUNT]; n];
    for (b, hz, zeta, most) in SPRUNG.into_iter().chain([HAND_R]) {
        let w = TAU * hz;
        let h = dt / SUBSTEPS as f32;
        let (mut x, mut v) = (V3::ZERO, V3::ZERO);
        // A loop is run round twice, so it starts as it ends.
        for lap in 0..if looping { 2 } else { 1 } {
            for (f, bends) in off.iter_mut().enumerate() {
                // The authored turning changes at this frame: the bone, left to itself, keeps the
                // old one. Relative to where it is meant to be, that is a kick the other way.
                v = v - (spin(b, f as isize) - spin(b, f as isize - 1));
                // Of a loop, only the second lap is kept.
                if lap > 0 || !looping {
                    let bent = x * strength;
                    let size = bent.length();
                    bends[b] = if size > 1e-6 { bent * (most * (size / most).tanh() / size) } else { V3::ZERO };
                }
                for _ in 0..SUBSTEPS {
                    v = v - (x * (w * w) + v * (2.0 * zeta * w)) * h;
                    x += v * h;
                }
            }
        }
    }
    let duration = (n - if looping { 0 } else { 1 }) as f32 * dt;
    for (f, frame) in frames.iter_mut().enumerate() {
        let t = f as f32 * dt;
        // Closed at each anchor, and let go into a one-shot's end.
        let mut open = 1.0;
        for a in anchors {
            open *= integra_math::ease::smoothstep(0.0, CLOSING, (t - a).abs());
        }
        if !looping {
            open *= integra_math::ease::smoothstep(0.0, LETTING_GO, duration - t);
        }
        let hold = grip.get(f).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let mut bends = off[f];
        for arm in ARMS {
            bends[arm] = bends[arm] + (bends[bone::CHEST] - bends[arm]) * hold;
        }
        if open <= 0.0 || bends.iter().all(|b| *b == V3::ZERO) {
            continue;
        }
        // A sprung bone is turned off its own authored model-space rotation, whatever its parent
        // did; fingers and thumbs ride their hands, and everything else unsprung its parent.
        let mut turned = globals[f];
        for b in 0..BONE_COUNT {
            let Some(p) = PARENTS[b] else { continue };
            if SPRUNG.iter().any(|s| s.0 == b) || b == bone::HAND_R {
                turned[b] = Quat::from_scaled_axis(bends[b] * open) * globals[f][b];
                frame.rotations[b] = (turned[p].conjugate() * turned[b]).normalize();
            } else {
                turned[b] = turned[p] * frame.rotations[b];
            }
        }
    }
}

/// Where a planted foot is held in a frame: its ankle (leg lengths, model space), its model-space
/// rotation, and how firmly (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plant {
    pub ankle: V3,
    pub rotation: Quat,
    pub weight: f32,
}

/// Solve each planted leg of `frames` again so its foot is where `plants` holds it (per frame,
/// left and right; `None`: that foot is free there).
pub fn plant(frames: &mut [Sample], body: &Body, plants: &[[Option<Plant>; 2]]) {
    let legs = [(bone::THIGH_L, bone::SHIN_L, bone::FOOT_L), (bone::THIGH_R, bone::SHIN_R, bone::FOOT_R)];
    for (frame, held) in frames.iter_mut().zip(plants) {
        if held.iter().all(Option::is_none) {
            continue;
        }
        let posed = body.pose(frame);
        for ((thigh, shin, foot), hold) in legs.into_iter().zip(held) {
            let Some(hold) = hold.filter(|h| h.weight > 0.0) else { continue };
            let (hip, knee, ankle) = (posed.joints[thigh], posed.joints[shin], posed.joints[foot]);
            let target = ankle.lerp(hold.ankle, hold.weight);
            // Already there, turned as held: left exactly as it is.
            if (target - ankle).length() < 1e-5 && posed.globals[foot].dot(hold.rotation).abs() > 1.0 - 1e-6 {
                continue;
            }
            let pole = posed.globals[thigh].rotate(V3::Z);
            let (upper, lower) = ik::two_bone(hip, knee, ankle, target, pole);
            let parent = PARENTS[thigh].map_or(Quat::IDENTITY, |p| posed.globals[p]);
            let (upper, lower) = (upper * posed.globals[thigh], lower * posed.globals[shin]);
            let turned = posed.globals[foot].nlerp(hold.rotation, hold.weight);
            frame.rotations[thigh] = (parent.conjugate() * upper).normalize();
            frame.rotations[shin] = (upper.conjugate() * lower).normalize();
            frame.rotations[foot] = (lower.conjugate() * turned).normalize();
        }
    }
}

/// The centre of mass slower than this is at rest: a pose held, balanced in full (metres a second).
const AT_REST: f32 = 0.15;
/// And faster than this it is going somewhere: not balanced at all (metres a second).
const UNDER_WAY: f32 = 0.5;
/// How far outside its support a held body's weight may stay, metres: the reference body is
/// not the character's own, and a weight within this of its feet's edge is within that
/// difference. Only what is out past it is brought back.
const SLACK: f32 = 0.05;
/// The furthest the hips are carried to balance a pose, leg lengths: a pose further out than that
/// is taken to be meant (a body hanging off something, a fall), and gets this much and no more.
const MOST_LEAN: f32 = 0.12;
/// Seconds either side over which the carrying is spread (twice over), so it never jerks.
const EASED: f32 = 0.1;

/// Carry the hips of `frames` over the ground so that wherever the motion holds nearly still, its
/// weight is over what it stands on. `on_time` is the motion as authored, frame for frame: what
/// is measured (how still it is, where its weight and its planted feet are); `air` says, per
/// frame, that it is off the ground (nothing is done there). Feet on the ground stay where they
/// are while the hips move over them. `strength`: 1 all of it, 0 nothing.
pub fn balance(frames: &mut [Sample], body: &Body, on_time: &[Sample], air: &[bool], fps: f32, looping: bool, strength: f32) {
    let n = on_time.len();
    if n < 2 || strength <= 0.0 {
        return;
    }
    let posed: Vec<Posed> = on_time.iter().map(|s| body.pose(s)).collect();
    let at = |f: isize| if looping { f.rem_euclid(n as isize) } else { f.clamp(0, n as isize - 1) } as usize;
    let mut lean: Vec<V3> = (0..n)
        .map(|f| {
            let planted = on_time[f].contact.map(|c| c >= 0.5);
            let (before, after) = (at(f as isize - 1), at(f as isize + 1));
            let steps = if looping { 2 } else { (after - before).max(1) };
            let speed = (posed[after].com - posed[before].com).length() * fps / steps as f32 * body.leg;
            let still = 1.0 - integra_math::ease::smoothstep(AT_REST, UNDER_WAY, speed);
            if air[f] || still <= 0.0 {
                return V3::ZERO;
            }
            upright(body, &on_time[f], planted) * (still * strength.min(1.0))
        })
        .collect();
    if lean.iter().all(|l| *l == V3::ZERO) {
        return;
    }
    let reach = ((EASED * fps).round() as isize).max(1);
    for _ in 0..2 {
        let rough = lean.clone();
        for (f, l) in lean.iter_mut().enumerate() {
            let sum = (-reach..=reach).fold(V3::ZERO, |a, k| a + rough[at(f as isize + k)]);
            *l = sum * (1.0 / (2 * reach + 1) as f32);
        }
    }
    let feet = [bone::FOOT_L, bone::FOOT_R];
    for ((frame, lean), authored) in frames.iter_mut().zip(lean).zip(on_time) {
        if lean.length() <= 1e-6 {
            continue;
        }
        // The hips go; a foot on the ground stays where it is, one in the air goes with them.
        let stood = body.pose(frame);
        let held: [Option<Plant>; 2] = std::array::from_fn(|foot| {
            // Held in full from the moment it counts as down, taken hold of as it comes down.
            let weight = integra_math::ease::smoothstep(0.0, 0.5, authored.contact[foot]);
            (weight > 0.0).then(|| Plant { ankle: stood.joints[feet[foot]], rotation: stood.globals[feet[foot]], weight })
        });
        frame.root += lean;
        plant(std::slice::from_mut(frame), body, &[held]);
    }
}

/// How far the hips of `pose` must be carried over the ground, its `planted` feet staying where
/// they are, for its weight to be within [`SLACK`] of what it stands on: nothing when it is there already
/// or stands on nothing, and never more than [`MOST_LEAN`].
fn upright(body: &Body, pose: &Sample, planted: [bool; 2]) -> V3 {
    let stood = body.pose(pose);
    let feet = [bone::FOOT_L, bone::FOOT_R];
    let held: [Option<Plant>; 2] = std::array::from_fn(|foot| {
        planted[foot].then(|| Plant { ankle: stood.joints[feet[foot]], rotation: stood.globals[feet[foot]], weight: 1.0 })
    });
    let mut carried = V3::ZERO;
    let out_at_first = body.support_gap(&stood, planted).unwrap_or(0.0);
    let mut now = stood;
    // The legs take some of the weight with them and some stays over the feet, so the weight
    // moves less than the hips do: step until it is in.
    for _ in 0..5 {
        let Some(step) = body.support_step(&now, planted, now.com) else { break };
        let out = step.length();
        if out < 1e-5 {
            break;
        }
        // Only what is out past the slack: a weight just over the edge is left alone.
        let slack = SLACK / body.leg;
        if out <= slack {
            break;
        }
        carried += step * ((out - slack) / out);
        let far = carried.length();
        if far > MOST_LEAN {
            carried = carried * (MOST_LEAN / far);
        }
        let mut moved = [Sample { root: pose.root + carried, ..pose.clone() }];
        plant(&mut moved, body, &[held]);
        now = body.pose(&moved[0]);
        if far > MOST_LEAN {
            break;
        }
    }
    // A body down on the ground rests on knees and hands that go where the hips go: carrying
    // them gains nothing, and nothing is done.
    let gained = out_at_first - body.support_gap(&now, planted).unwrap_or(0.0);
    if gained > 0.25 * carried.length() { carried } else { V3::ZERO }
}

/// A flight shorter than this many frames is a flicker of the contact marks, not a flight.
const SHORTEST_FLIGHT: usize = 3;
/// The most the whole body is turned to keep its angular momentum, radians: past it the authored
/// spin is taken to be meant (a body pitched into a slam, a thrown body's tumble) and the
/// correction is scaled down to fit: the pass leans a flight, it does not pose it again.
const MOST_TURN: f32 = 0.35;

/// Make each stretch of `frames` (a motion at `fps`) in the air (`air`, per frame) fly as a body
/// must: its centre of mass on one path, its angular momentum kept. `hops` says the motion's own
/// hops fall under gravity (false when the rules fly the figure: its path there is theirs).
/// `strength`: 1 all of it, 0 nothing.
pub fn fly(frames: &mut [Sample], body: &Body, air: &[bool], fps: f32, looping: bool, hops: bool, strength: f32) {
    let n = frames.len();
    if strength <= 0.0 || n < SHORTEST_FLIGHT + 1 {
        return;
    }
    if looping && air.iter().all(|a| *a) {
        // In the air all the way round: one stretch with no ends.
        flight(frames, body, 0, n - 1, fps, Ends::Round, strength);
        return;
    }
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
        if to + 1 - from < SHORTEST_FLIGHT {
            continue;
        }
        let ends = if from > 0 && to + 1 < n && !looping && hops { Ends::Hop } else { Ends::Carried };
        flight(frames, body, from, to, fps, ends, strength);
    }
}

/// How a stretch in the air begins and ends.
#[derive(Clone, Copy, PartialEq)]
enum Ends {
    /// Off the ground and back within the motion, under gravity.
    Hop,
    /// Flown by the rules or cut off by the motion's ends: the path between its ends is straight.
    Carried,
    /// A loop in the air throughout.
    Round,
}

/// One stretch in the air, frames `from..=to`.
fn flight(frames: &mut [Sample], body: &Body, from: usize, to: usize, fps: f32, ends: Ends, strength: f32) {
    let dt = 1.0 / fps;
    // The frames either side that the path joins (the last on the ground and the first back on
    // it), or the stretch's own ends.
    let (first, last) = match ends {
        Ends::Round => (from, to),
        _ => (from.saturating_sub(1), (to + 1).min(frames.len() - 1)),
    };
    let count = last - first + 1;
    let mut posed: Vec<Posed> = frames[first..=last].iter().map(|s| body.pose(s)).collect();

    // ---- angular momentum: turn the whole body about its centre of mass to keep it ----------
    // Steps between the frames (round a loop: back to the first).
    let steps = if ends == Ends::Round { count } else { count - 1 };
    let momenta: Vec<V3> =
        (0..steps).map(|k| body.angular_momentum(&posed[k], &posed[(k + 1) % count], dt)).collect();
    let inertias: Vec<_> = (0..steps).map(|k| body.inertia(&posed[k])).collect();
    // The momentum to keep: the one for which the turns added come back to nothing by the end
    // (the sum over the steps of I⁻¹ (L − Lₖ) is zero), so the body lands as authored.
    let mut resistance = [[0.0f32; 3]; 3];
    let mut carried = V3::ZERO;
    for (inertia, momentum) in inertias.iter().zip(&momenta) {
        for (axis, unit) in [V3::X, V3::Y, V3::Z].into_iter().enumerate() {
            let column = solve(inertia, unit).to_array();
            for row in 0..3 {
                resistance[row][axis] += column[row];
            }
        }
        carried += solve(inertia, *momentum);
    }
    let kept = solve(&resistance, carried);
    let mut turns = vec![V3::ZERO; count];
    let mut most = 0.0f32;
    for k in 0..steps {
        if k + 1 < count {
            turns[k + 1] = turns[k] + solve(&inertias[k], kept - momenta[k]) * dt;
            most = most.max(turns[k + 1].length());
        }
    }
    let scale = strength * if most > MOST_TURN { MOST_TURN / most } else { 1.0 };
    // Whatever rounding leaves at the far end is spread back over the stretch: it ends as authored.
    let left = if ends == Ends::Round { V3::ZERO } else { turns[count - 1] };
    for (k, turn) in turns.iter().enumerate() {
        let turn = (*turn - left * (k as f32 / (count - 1) as f32)) * scale;
        if turn.length() < 1e-7 {
            continue;
        }
        let q = Quat::from_scaled_axis(turn);
        let frame = &mut frames[first + k];
        let hips = posed[k].com + q.rotate(posed[k].joints[bone::HIPS] - posed[k].com);
        frame.root += hips - posed[k].joints[bone::HIPS];
        frame.rotations[bone::HIPS] = (q * frame.rotations[bone::HIPS]).normalize();
        posed[k] = body.pose(frame);
    }

    // ---- the centre of mass: on the path between where it leaves and where it lands ---------
    let (c0, c1) = (posed[0].com, posed[count - 1].com);
    let mean = posed.iter().fold(V3::ZERO, |a, p| a + p.com) * (1.0 / count as f32);
    let gravity = if ends == Ends::Hop { body.gravity() } else { 0.0 };
    let span = (count - 1) as f32 * dt;
    for (k, p) in posed.iter().enumerate() {
        let t = k as f32 * dt;
        let path = match ends {
            Ends::Round => mean,
            _ => c0.lerp(c1, t / span) + V3::Y * (0.5 * gravity * t * (span - t)),
        };
        let ground = ends != Ends::Round && (k == 0 || k == count - 1);
        if !ground {
            frames[first + k].root += (path - p.com) * strength;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 60 frames a second of `pose` by its time in seconds.
    fn frames(count: usize, pose: impl Fn(f32) -> Sample) -> Vec<Sample> {
        (0..count).map(|f| pose(f as f32 / 60.0)).collect()
    }

    /// The model-space direction of canonical bone `b`'s rest +X axis.
    fn aim(s: &Sample, b: usize) -> V3 {
        s.globals()[b].rotate(V3::X)
    }

    #[test]
    fn a_swing_that_stops_dead_drags_carries_on_past_its_end_and_settles() {
        // The chest swings a quarter turn about the vertical in 0.1 s and stops dead; the arm
        // hangs off it, authored rigid.
        let swing = |t: f32| {
            let mut s = Sample::default();
            s.rotations[bone::CHEST] = Quat::from_axis_angle(V3::Y, 1.5 * (t / 0.1).clamp(0.0, 1.0));
            s
        };
        let authored = frames(60, swing);
        let mut moved = authored.clone();
        inertia(&mut moved, 60.0, false, &[], &[], 1.0);
        // How far round the vertical the forearm is, against where it was authored.
        let ahead = |f: usize| {
            let (a, b) = (aim(&authored[f], bone::FOREARM_L), aim(&moved[f], bone::FOREARM_L));
            a.cross(b).y
        };
        assert!(ahead(3) < -0.03, "dragging behind as the swing takes off: {}", ahead(3));
        let past = (7..20).map(ahead).fold(f32::MIN, f32::max);
        assert!(past > 0.03, "carrying on past where the swing stops: {past}");
        assert!(past < 0.2, "within what its spring allows: {past}");
        assert!(ahead(45).abs() < 0.01, "settled: {}", ahead(45));
        assert_eq!(moved[0], authored[0], "it starts as authored");
        assert_eq!(moved[59].rotations, authored[59].rotations, "and ends as authored");
        // The hand is looser than the upper arm; the hips and legs are not sprung.
        let off = |b: usize| (7..20).map(|f| aim(&authored[f], b).cross(aim(&moved[f], b)).length()).fold(0.0, f32::max);
        assert!(off(bone::HAND_L) > off(bone::UPPER_ARM_L), "{} against {}", off(bone::HAND_L), off(bone::UPPER_ARM_L));
        for f in 0..60 {
            for b in [bone::HIPS, bone::THIGH_L, bone::SHIN_R, bone::FOOT_L] {
                assert_eq!(moved[f].rotations[b], authored[f].rotations[b]);
            }
        }
        // No strength, no change; an anchor, and every bone is on it there.
        let mut still = authored.clone();
        inertia(&mut still, 60.0, false, &[], &[], 0.0);
        assert_eq!(still, authored);
        let mut anchored = authored.clone();
        inertia(&mut anchored, 60.0, false, &[0.05], &[], 1.0);
        assert!(aim(&anchored[3], bone::HAND_L).cross(aim(&authored[3], bone::HAND_L)).length() < 1e-4);
        assert!(aim(&moved[3], bone::HAND_L).cross(aim(&authored[3], bone::HAND_L)).length() > 0.02);
    }

    #[test]
    fn two_hands_on_one_hilt_stay_on_it() {
        let body = Body::standard();
        // Both arms brought forward, the hands together; the left arm then jerks on its own.
        let swing = |t: f32| {
            let mut s = Sample::default();
            s.rotations[bone::UPPER_ARM_L] = Quat::from_axis_angle(V3::Y, -1.3 + 0.5 * (t / 0.1).clamp(0.0, 1.0));
            s.rotations[bone::UPPER_ARM_R] = Quat::from_axis_angle(V3::Y, 1.3);
            s
        };
        let authored = frames(40, swing);
        let apart = |s: &Sample| {
            let p = body.pose(s);
            (p.joints[bone::HAND_L] - p.joints[bone::HAND_R]).length()
        };
        let mut loose = authored.clone();
        inertia(&mut loose, 60.0, false, &[], &[], 1.0);
        let mut gripped = authored.clone();
        inertia(&mut gripped, 60.0, false, &[], &vec![1.0; 40], 1.0);
        let worst = |frames: &[Sample]| {
            frames.iter().zip(&authored).map(|(a, b)| (apart(a) - apart(b)).abs()).fold(0.0, f32::max)
        };
        assert!(worst(&loose) > 0.01, "left to itself the arm's lag moves the hands apart: {}", worst(&loose));
        assert!(worst(&gripped) < 1e-4, "gripping, both arms take the chest's: {}", worst(&gripped));
    }

    #[test]
    fn a_planted_foot_stays_where_it_is_held_under_hips_that_move() {
        let body = Body::standard();
        let standing = body.pose(&Sample::default());
        // The hips sink and sway; the left foot is held where it stood, the right is free.
        let mut moved = frames(30, |t| Sample { root: V3::new(0.1 * (t * 9.0).sin(), -0.15, 0.08), ..Sample::default() });
        let hold = Plant { ankle: standing.joints[bone::FOOT_L], rotation: Quat::IDENTITY, weight: 1.0 };
        plant(&mut moved, &body, &vec![[Some(hold), None]; 30]);
        for s in &moved {
            let p = body.pose(s);
            assert!((p.joints[bone::FOOT_L] - hold.ankle).length() < 2e-3, "{:?}", p.joints[bone::FOOT_L]);
            assert!((p.globals[bone::FOOT_L].rotate(V3::Z) - V3::Z).length() < 1e-3, "the foot stays flat");
            assert!((p.joints[bone::FOOT_R] - standing.joints[bone::FOOT_R] - s.root).length() < 1e-4, "the free foot rides along");
            let knee = p.joints[bone::SHIN_L].z - 0.5 * (p.joints[bone::THIGH_L].z + p.joints[bone::FOOT_L].z);
            assert!(knee > 0.0, "the knee bends forwards: {knee}");
        }
    }

    /// Leaning forward from the ankles like a plank by `lean` radians, the feet flat.
    fn leaning(lean: f32) -> Sample {
        let mut s = Sample::default();
        s.rotations[bone::HIPS] = Quat::from_axis_angle(V3::X, lean);
        for foot in [bone::FOOT_L, bone::FOOT_R] {
            s.rotations[foot] = Quat::from_axis_angle(V3::X, -lean);
        }
        s
    }

    /// `frames` balanced against themselves.
    fn balanced(authored: &[Sample], body: &Body, looping: bool) -> Vec<Sample> {
        let mut moved = authored.to_vec();
        balance(&mut moved, body, authored, &vec![false; authored.len()], 60.0, looping, 1.0);
        moved
    }

    #[test]
    fn a_held_pose_leaning_past_its_toes_is_brought_back_over_its_feet() {
        use crate::anim::{critic::critique, track::Track};
        let body = Body::standard();
        // Held leaning far forward, swaying a touch.
        let authored = frames(40, |t| leaning(0.4 + 0.01 * (t * 6.0).sin()));
        let moved = balanced(&authored, &body, false);
        let off = |frames: &[Sample]| {
            let track = Track { fps: 60.0, looping: false, frames: frames.to_vec(), events: Default::default() };
            critique(&track, &body).measures.off_balance_cm
        };
        // The critic calls a hold more than 8 cm out a fall.
        assert!(off(&authored) > 8.0, "as authored it would fall: {} cm", off(&authored));
        assert!(off(&moved) < 6.0, "brought back to within its slack, it stands: {} cm", off(&moved));
        for (a, b) in authored.iter().zip(&moved) {
            let (pa, pb) = (body.pose(a), body.pose(b));
            for foot in [bone::FOOT_L, bone::FOOT_R] {
                assert!((pa.joints[foot] - pb.joints[foot]).length() < 2e-3, "the feet stay where they stood");
            }
            assert_eq!(a.root.y, b.root.y, "the hips keep their height");
            assert!(b.root.z < a.root.z - 0.05 && (b.root.z - a.root.z).abs() <= MOST_LEAN + 1e-4, "{}", b.root.z - a.root.z);
        }
        // The same pose passed through at speed is a lunge: left alone.
        let lunge = frames(40, |t| Sample { root: V3::new(0.0, 0.0, 2.0 * t), ..leaning(0.4) });
        let mut left = lunge.clone();
        balance(&mut left, &body, &lunge, &vec![false; 40], 60.0, false, 1.0);
        assert_eq!(left, lunge);
        // A foot off the ground goes with the hips; the one that stands stays.
        let one_foot = frames(40, |t| Sample { contact: [1.0, 0.0], ..leaning(0.4 + 0.01 * (t * 6.0).sin()) });
        let hopped = balanced(&one_foot, &body, false);
        let (pa, pb) = (body.pose(&one_foot[20]), body.pose(&hopped[20]));
        assert!((pa.joints[bone::FOOT_L] - pb.joints[bone::FOOT_L]).length() < 2e-3);
        let rode = pb.joints[bone::FOOT_R] - pa.joints[bone::FOOT_R];
        assert!((rode - (hopped[20].root - one_foot[20].root)).length() < 1e-4 && rode.length() > 0.02, "{rode:?}");
        // So is a pose held in the air, a hold that is balanced already, and any with no strength.
        let mut flown = authored.clone();
        balance(&mut flown, &body, &authored, &vec![true; 40], 60.0, false, 1.0);
        assert_eq!(flown, authored);
        let standing = frames(40, |t| Sample { root: V3::new(0.0, 0.002 * (t * 6.0).sin(), 0.0), ..Sample::default() });
        let mut stood = standing.clone();
        balance(&mut stood, &body, &standing, &vec![false; 40], 60.0, false, 1.0);
        assert_eq!(stood, standing);
        let mut off_switch = authored.clone();
        balance(&mut off_switch, &body, &authored, &vec![false; 40], 60.0, false, 0.0);
        assert_eq!(off_switch, authored);
    }

    #[test]
    fn balancing_comes_and_goes_smoothly_and_a_loop_stays_a_loop() {
        let body = Body::standard();
        // Standing, then slowly out into a lean past the toes and held there.
        let ease = |u: f32| u.clamp(0.0, 1.0) * u.clamp(0.0, 1.0) * (3.0 - 2.0 * u.clamp(0.0, 1.0));
        let authored = frames(150, |t| leaning(0.4 * ease((t - 0.3) / 1.6)));
        let moved = balanced(&authored, &body, false);
        let carried: Vec<f32> = moved.iter().zip(&authored).map(|(b, a)| (b.root - a.root).length()).collect();
        assert_eq!(carried[0], 0.0, "standing, nothing is done");
        assert!(carried[149] > 0.08, "held out past the toes, the hips are carried back: {}", carried[149]);
        let jump = carried.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // The feet go out from under the weight at some pace; the hips follow at much the same.
        let under = |s: &Sample| {
            let p = body.pose(s);
            p.joints[bone::FOOT_L] - p.com
        };
        let pace = authored.windows(2).map(|w| (under(&w[1]) - under(&w[0])).length()).fold(0.0, f32::max);
        assert!(jump < 1.5 * pace, "never much faster than the lean itself comes on: {jump} against {pace}");
        // A slow sway round a loop, furthest out where the loop joins: the join is as smooth as
        // the rest.
        let sway = frames(240, |t| leaning(0.2 + 0.2 * (t * std::f32::consts::TAU / 4.0).cos()));
        let round = balanced(&sway, &body, true);
        let carried: Vec<V3> = round.iter().zip(&sway).map(|(b, a)| b.root - a.root).collect();
        assert!(carried[0].length() > 0.08, "{:?}", carried[0]);
        let seam = (carried[0] - carried[239]).length();
        let within = carried.windows(2).map(|w| (w[1] - w[0]).length()).fold(0.0, f32::max);
        assert!(seam <= within + 1e-6, "the seam steps {seam}, the rest at most {within}");
    }

    #[test]
    fn in_the_air_the_weight_keeps_its_path_and_the_spin_its_momentum() {
        let body = Body::standard();
        // Off the ground from frame 6 to frame 30: the legs tuck up hard and open again while
        // the hips, authored naively, hold one height and turn forwards at a steady rate.
        let tucked = |t: f32| {
            let mut s = Sample::default();
            let u = ((t - 0.1) / 0.4).clamp(0.0, 1.0);
            let tuck = 0.8 * (u * std::f32::consts::PI).sin();
            for (thigh, shin) in [(bone::THIGH_L, bone::SHIN_L), (bone::THIGH_R, bone::SHIN_R)] {
                s.rotations[thigh] = Quat::from_axis_angle(V3::X, -tuck);
                s.rotations[shin] = Quat::from_axis_angle(V3::X, 1.5 * tuck);
            }
            s.rotations[bone::HIPS] = Quat::from_axis_angle(V3::X, 2.0 * u);
            s.root = V3::new(0.0, 0.6, 0.0);
            s
        };
        let authored = frames(37, tucked);
        let air: Vec<bool> = (0..37).map(|f| (6..=30).contains(&f)).collect();
        let mut flown = authored.clone();
        fly(&mut flown, &body, &air, 60.0, false, true, 1.0);
        let posed = |frames: &[Sample]| frames.iter().map(|s| body.pose(s)).collect::<Vec<_>>();
        let (before, after) = (posed(&authored), posed(&flown));
        // The centre of mass is on the parabola between where it leaves and where it lands.
        let g = body.gravity() / 3600.0;
        let off = |p: &[Posed]| {
            (6..=30)
                .map(|k| {
                    let (t, span) = ((k - 5) as f32, 26.0);
                    let path = p[5].com.lerp(p[31].com, t / span) + V3::Y * (0.5 * g * t * (span - t));
                    (p[k].com - path).length()
                })
                .fold(0.0, f32::max)
        };
        assert!(off(&before) > 0.08, "authored, it is far off: {}", off(&before));
        assert!(off(&after) < 5e-3, "flown, it is on it: {}", off(&after));
        // Its angular momentum hardly changes; authored, it swung with the tuck.
        let drift = |p: &[Posed]| {
            let l: Vec<V3> = (6..30).map(|k| body.angular_momentum(&p[k], &p[k + 1], 1.0 / 60.0)).collect();
            let mean = l.iter().fold(V3::ZERO, |a, b| a + *b) * (1.0 / l.len() as f32);
            l.iter().map(|x| (*x - mean).length()).fold(0.0, f32::max)
        };
        assert!(drift(&after) < 0.6 * drift(&before), "{} against {}", drift(&after), drift(&before));
        // The legs thrown forwards turn the trunk on faster; thrown back, they hold it up.
        let rate = |k: usize| (after[k + 1].globals[bone::HIPS] * after[k].globals[bone::HIPS].conjugate()).to_scaled_axis().x;
        let authored_rate = 2.0 / 24.0;
        assert!(rate(9) > authored_rate && rate(27) < authored_rate, "{} {} {}", rate(9), authored_rate, rate(27));
        // It leaves the ground and lands as authored.
        for k in [0, 5, 31, 36] {
            assert!((flown[k].root - authored[k].root).length() < 1e-4 && flown[k].rotations == authored[k].rotations, "frame {k}");
        }
        // On the ground throughout, or with no strength: nothing changes.
        let mut grounded = authored.clone();
        fly(&mut grounded, &body, &vec![false; 37], 60.0, false, true, 1.0);
        assert_eq!(grounded, authored);
        let mut off_switch = authored.clone();
        fly(&mut off_switch, &body, &air, 60.0, false, true, 0.0);
        assert_eq!(off_switch, authored);
    }
}
