//! What a hinge decides for the author: the roll of an upper arm and of a thigh.
//!
//! An author aims a limb's two bones at things (an upper arm out, a forearm up) and gives each a
//! `twist` about its own length. For the lower bone the twist is real: it turns the hand or the
//! foot. For the upper bone it is not a choice at all. An elbow and a knee are hinges, and a hinge
//! bends about one axis only, so the plane the limb bends in already says how the upper bone is
//! rolled: its hinge axis stands square to that plane. Any other roll leaves the elbow bending
//! sideways through its own bone, and on a skinned body wrings the shoulder and puts the biceps on
//! the wrong side of the arm.
//!
//! [`hinge`] rolls each upper bone of a pose about its own length until its hinge lies where the
//! bend puts it. Nothing else moves: the upper bone still points where it pointed, and the lower
//! bone, the hand or foot and whatever they hold keep their place and their turn in the model. A
//! limb that is straight says nothing about its plane, so there the roll is the one a body at
//! ease has: an elbow that would fold the hand up before the face, a knee that would fold the
//! shin back. Between straight and bent the two are blended by the bend, so a limb straightening
//! rolls smoothly. A knee bent a little the wrong way round is a leg stretched past straight, not
//! a thigh turned back to front, and keeps the roll of a body at ease; bent far that way, the
//! leg is taken to be turned.
//!
//! A motion is hinged frame by frame once it is made ([`hinges`]), not key by key: only the upper
//! bones are rolled, so every hand, foot and blade keeps the path its keys gave it, and bones
//! that each took their own curve, lagged and overshot are hinged all the same.
//!
//! The hinge's axis, in the upper bone's frame at rest, is its long axis crossed with the way its
//! lower bone folds: down (−Y) for the left elbow, whose forearm (+X) folds forward (+Z), up (+Y)
//! for the right elbow, and +X for both knees, whose shins (−Y) fold back (−Z). Captured people
//! sit within some thirty degrees of it.

use std::f32::consts::{PI, TAU};

use super::body::{Body, Posed};
use super::clip::Sample;
use super::humanoid::{CHAIN, PARENTS, bone};
use crate::math::{Quat, V3};
use integra_math::ease::smoothstep;

/// A hinged limb: its upper bone, its lower bone, the hinge's axis in the upper bone's frame at
/// rest, and whether it is an arm (else a leg).
const LIMBS: [(usize, usize, V3, bool); 4] = [
    (bone::UPPER_ARM_L, bone::FOREARM_L, V3::new(0.0, -1.0, 0.0), true),
    (bone::UPPER_ARM_R, bone::FOREARM_R, V3::new(0.0, 1.0, 0.0), true),
    (bone::THIGH_L, bone::SHIN_L, V3::new(1.0, 0.0, 0.0), false),
    (bone::THIGH_R, bone::SHIN_R, V3::new(1.0, 0.0, 0.0), false),
];
/// A limb bent less than the first is straight: its bend says nothing of its plane. Bent more
/// than the second it is bent: its plane alone decides the roll (radians: 10 and 35 degrees).
const BENT: [f32; 2] = [10.0 * PI / 180.0, 35.0 * PI / 180.0];
/// The same for a knee that bends the wrong way round: stretched past straight up to the first,
/// a leg turned round from the second (radians: 40 and 70 degrees).
const BENT_BACK: [f32; 2] = [40.0 * PI / 180.0, 70.0 * PI / 180.0];
/// A knee bends the wrong way round when its plane is further than the second from a body at
/// ease's, the right way when nearer than the first (radians: 90 and 120 degrees).
const WRONG_WAY: [f32; 2] = [90.0 * PI / 180.0, 120.0 * PI / 180.0];
/// A straight arm's elbow would fold its hand towards a point this far ahead of the head's joint,
/// leg lengths: close to the rest pose's own hinge with the arms out, the inside of the elbow
/// forward and a little in with the arms hanging.
const FACE: f32 = 0.8;

/// Roll the upper arms and thighs of `s` (posed on `body`) about their own lengths so that each
/// elbow and knee bends about its hinge. `strength`: 1 all the way, 0 nothing.
pub fn hinge(body: &Body, s: &mut Sample, strength: f32) {
    if strength > 0.0 {
        let posed = body.pose(s);
        let limbs: [Limb; 4] = std::array::from_fn(|i| Limb::of(&posed, i, &mut None));
        turn(&posed, s, limbs.map(|l| l.roll(l.round) * strength.min(1.0)));
    }
}

/// Frames either side over which a motion's hinges are eased, twice over.
const EASED: usize = 2;

/// [`hinge`] for every frame of a motion. Where a limb is neither straight nor bent its hinge is
/// part way round from a body at ease's to its bend's; from frame to frame that way round stays
/// the same one, so it never jumps as a bend plane swings past the far side. A limb clearly bent
/// has its hinge exactly on its bend, however fast that turns. A limb nearly straight says
/// little about where its hinge belongs, and what it says can jump from one frame to the next
/// (an arm passing through straight, bending one way before and another after): there the hinge
/// is eased over the frames around instead, so an upper arm does not twitch. A one-shot's first
/// and last frames are each hinged for themselves alone.
pub fn hinges(body: &Body, frames: &mut [Sample], looping: bool, strength: f32) {
    let n = frames.len();
    if strength <= 0.0 || n == 0 {
        return;
    }
    // Per frame and limb, how far round from at ease its hinge belongs.
    let mut last = [None; 4];
    let exact: Vec<[(f32, f32); 4]> = frames
        .iter()
        .map(|s| {
            let posed = body.pose(s);
            std::array::from_fn(|i| {
                let limb = Limb::of(&posed, i, &mut last[i]);
                (limb.round, limb.bent)
            })
        })
        .collect();
    let mut round: Vec<[f32; 4]> = exact.iter().map(|limbs| limbs.map(|l| l.0)).collect();
    for _ in 0..2 {
        let from = round.clone();
        for (f, eased) in round.iter_mut().enumerate() {
            let reach = if looping { EASED.min(n / 2) } else { EASED.min(f).min(n - 1 - f) };
            for (limb, angle) in eased.iter_mut().enumerate() {
                let here = from[f][limb];
                // A neighbour's is taken the way round nearest this frame's.
                let near = |k: usize| {
                    let other = from[(f + n + k - reach) % n][limb];
                    other - TAU * ((other - here) / TAU).round()
                };
                *angle = (0..=2 * reach).map(near).sum::<f32>() / (2 * reach + 1) as f32;
            }
        }
    }
    for ((s, eased), exact) in frames.iter_mut().zip(round).zip(exact) {
        let posed = body.pose(s);
        let rolls = std::array::from_fn(|i| {
            // Eased while straight, exact once bent (the nearest way round between the two).
            let (on_bend, bent) = exact[i];
            let apart = on_bend - eased[i];
            let round = eased[i] + (apart - TAU * (apart / TAU).round()) * bent;
            Limb::of(&posed, i, &mut None).roll(round) * strength.min(1.0)
        });
        turn(&posed, s, rolls);
    }
}

/// One limb of [`LIMBS`] as posed: its upper bone's direction, where its hinge is and where a
/// body at ease has it (both square to the bone), and how far round the bone from at ease its
/// hinge belongs, radians (all the way to its bend plane when it is bent, not at all when it is
/// straight), and how bent it is by that measure (0 straight .. 1 bent).
struct Limb {
    along: V3,
    now: V3,
    at_ease: V3,
    round: f32,
    bent: f32,
}

impl Limb {
    /// Limb `index` of `posed`, its way round from at ease kept next to `last` time's (`None`:
    /// the shortest way), which is left there for the next.
    fn of(posed: &Posed, index: usize, last: &mut Option<f32>) -> Limb {
        let (upper, lower, rest, arm) = LIMBS[index];
        let long = |b: usize| CHAIN[b].map_or(V3::X, |(_, d)| V3::from(d).normalize());
        let (turned, below) = (posed.globals[upper], posed.globals[lower]);
        let (u, f) = (turned.rotate(long(upper)), below.rotate(long(lower)));
        let now = turned.rotate(rest);
        // The part of a direction square to the upper bone.
        let square = |v: V3| (v - u * v.dot(u)).normalize_or(now);
        let at_ease = if arm {
            let face = posed.joints[bone::HEAD] + posed.globals[bone::CHEST].rotate(V3::Z) * FACE;
            square(u.cross(face - posed.joints[lower]))
        } else {
            // The thigh swung from straight down by the shortest way, with no roll of its own.
            let hips = posed.globals[bone::HIPS];
            square(Quat::from_rotation_arc(hips.rotate(-V3::Y), u).rotate(hips.rotate(V3::X)))
        };
        let plane = u.cross(f);
        let bend = plane.length().atan2(u.dot(f));
        let shortest = if plane.length() > 1e-5 { at_ease.cross(plane).dot(u).atan2(at_ease.dot(plane)) } else { 0.0 };
        let wrong = if arm { 0.0 } else { smoothstep(WRONG_WAY[0], WRONG_WAY[1], shortest.abs()) };
        let [straight, bent] = [0, 1].map(|k| BENT[k] + (BENT_BACK[k] - BENT[k]) * wrong);
        let follow = smoothstep(straight, bent, bend);
        // Which way round only matters part way: straight or bent, it is the shortest again.
        let part_way = follow > 0.0 && follow < 1.0;
        let off = last.filter(|_| part_way).map_or(shortest, |last| shortest + TAU * ((last - shortest) / TAU).round());
        *last = Some(off);
        Limb { along: u, now, at_ease, round: off * follow, bent: follow }
    }

    /// The roll about the upper bone that puts the hinge `round` radians round from at ease.
    fn roll(&self, round: f32) -> f32 {
        let wanted = Quat::from_axis_angle(self.along, round).rotate(self.at_ease);
        self.now.cross(wanted).dot(self.along).atan2(self.now.dot(wanted))
    }
}

/// Roll each limb of [`LIMBS`] of `s` (posed as `posed`) about its upper bone by `rolls`
/// (radians); the lower bone and all below it keep their model-space rotations.
fn turn(posed: &Posed, s: &mut Sample, rolls: [f32; 4]) {
    for ((upper, lower, _, _), roll) in LIMBS.into_iter().zip(rolls) {
        if roll.abs() < 1e-6 {
            continue;
        }
        let (turned, below) = (posed.globals[upper], posed.globals[lower]);
        let u = turned.rotate(CHAIN[upper].map_or(V3::X, |(_, d)| V3::from(d).normalize()));
        let rolled = Quat::from_axis_angle(u, roll) * turned;
        let parent = PARENTS[upper].map_or(Quat::IDENTITY, |p| posed.globals[p]);
        s.rotations[upper] = (parent.conjugate() * rolled).normalize();
        s.rotations[lower] = (rolled.conjugate() * below).normalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::humanoid::{BONE_COUNT, mirror};
    use crate::anim::import::mirror_rotation;

    /// A pose with the left arm's bones aimed in model space, each with a twist about its length
    /// (degrees), as a key file's `directions` aim them.
    fn left_arm(upper: (V3, f32), fore: (V3, f32)) -> Sample {
        let mut s = Sample::default();
        let aim = |(toward, twist): (V3, f32)| {
            Quat::from_rotation_arc(V3::X, toward.normalize()) * Quat::from_axis_angle(V3::X, twist.to_radians())
        };
        let (up, low) = (aim(upper), aim(fore));
        s.rotations[bone::UPPER_ARM_L] = up;
        s.rotations[bone::FOREARM_L] = up.conjugate() * low;
        s
    }

    /// How far the hinge of limb `limb` of [`LIMBS`] is from square to the plane the limb bends
    /// in, degrees.
    fn astray(s: &Sample, limb: usize) -> f32 {
        let (upper, lower, rest, _) = LIMBS[limb];
        let globals = s.globals();
        let along = |b: usize| globals[b].rotate(V3::from(CHAIN[b].unwrap().1).normalize());
        let plane = along(upper).cross(along(lower)).normalize();
        globals[upper].rotate(rest).dot(plane).clamp(-1.0, 1.0).acos().to_degrees()
    }

    /// `s` seen in a mirror: left for right.
    fn mirrored(s: &Sample) -> Sample {
        let mut m = Sample::default();
        for b in 0..BONE_COUNT {
            m.rotations[mirror(b)] = mirror_rotation(s.rotations[b]);
        }
        m
    }

    #[test]
    fn a_bent_arm_twisted_wrongly_is_rolled_onto_its_hinge_and_its_hand_stays_put() {
        let body = Body::standard();
        // The upper arm out and a little down, the forearm up and forward, the upper arm's twist
        // anything: the elbow as authored bends far off its hinge.
        let authored = left_arm((V3::new(1.0, -0.4, 0.2), 140.0), (V3::new(0.1, 1.0, 0.5), 25.0));
        assert!(astray(&authored, 0) > 60.0, "{}", astray(&authored, 0));
        let mut rolled = authored.clone();
        hinge(&body, &mut rolled, 1.0);
        assert!(astray(&rolled, 0) < 1.0, "{}", astray(&rolled, 0));
        // What the critic reads: the forearm's swing in the upper arm, off the hinge's axis.
        let q = rolled.rotations[bone::FOREARM_L];
        let swing = (q * q.twist(V3::X).conjugate()).to_scaled_axis();
        assert!(swing.dot(-V3::Y) > 1.0 && (swing + V3::Y * swing.dot(-V3::Y)).length().to_degrees() < 1.0, "{swing:?}");
        let (before, after) = (body.pose(&authored), body.pose(&rolled));
        for b in [bone::FOREARM_L, bone::HAND_L, bone::FINGERS_L] {
            assert!(before.globals[b].dot(after.globals[b]).abs() > 1.0 - 1e-6, "bone {b} keeps its turn");
            assert!((before.joints[b] - after.joints[b]).length() < 1e-4, "joint {b} keeps its place");
        }
        let aim = |p: &crate::anim::body::Posed| p.globals[bone::UPPER_ARM_L].rotate(V3::X);
        assert!((aim(&before) - aim(&after)).length() < 1e-4, "the upper arm still points where it did");
        // No strength: nothing at all. Half: half the roll.
        let mut untouched = authored.clone();
        hinge(&body, &mut untouched, 0.0);
        assert_eq!(untouched, authored);
        let mut half = authored.clone();
        hinge(&body, &mut half, 0.5);
        let rolled_by = |s: &Sample| (s.rotations[bone::UPPER_ARM_L] * authored.rotations[bone::UPPER_ARM_L].conjugate()).angle();
        assert!((rolled_by(&half) - 0.5 * rolled_by(&rolled)).abs() < 1e-3);
    }

    #[test]
    fn an_arm_straightening_rolls_smoothly_and_a_straight_one_rests_as_a_body_at_ease() {
        let body = Body::standard();
        // The forearm swings up from straight along the arm to a right angle above it, a degree
        // at a time; the upper arm's authored twist is wrong throughout.
        let mut last: Option<Quat> = None;
        for degrees in 0..=90 {
            let a = (degrees as f32).to_radians();
            let mut s = left_arm((V3::X, 100.0), (V3::new(a.cos(), a.sin(), 0.0), 0.0));
            hinge(&body, &mut s, 1.0);
            if let Some(last) = last {
                let step = (s.rotations[bone::UPPER_ARM_L] * last.conjugate()).angle().to_degrees();
                assert!(step < 8.0, "at {degrees} degrees of bend the upper arm jumps {step} degrees");
            }
            last = Some(s.rotations[bone::UPPER_ARM_L]);
        }
        // Straight arms, whatever their twist: out to the sides the hinge is close to the rest
        // pose's own; hanging, reaching forward and overhead, the elbow would fold the hand
        // towards the face.
        let hinge_of = |toward: V3| {
            let mut s = left_arm((toward, 77.0), (toward, 0.0));
            hinge(&body, &mut s, 1.0);
            s.globals()[bone::UPPER_ARM_L].rotate(-V3::Y)
        };
        assert!(hinge_of(V3::X).dot(-V3::Y) > 0.96, "arms out: {:?}", hinge_of(V3::X));
        // Folding about its hinge takes the forearm from along the arm towards `hinge × arm`.
        let folds = |toward: V3| hinge_of(toward).cross(toward.normalize());
        assert!(folds(-V3::Y).z > 0.85, "hanging, it folds forward: {:?}", folds(-V3::Y));
        assert!(folds(-V3::Y).x < 0.0, "and a little in: {:?}", folds(-V3::Y));
        assert!(folds(V3::Z).y > 0.3 && folds(V3::Z).x < -0.3, "reaching forward, up and in: {:?}", folds(V3::Z));
        assert!(folds(V3::Y).z > 0.85, "overhead, forward and down before the face: {:?}", folds(V3::Y));
        // An arm left in the rest pose barely rolls.
        let mut rest = Sample::default();
        hinge(&body, &mut rest, 1.0);
        assert!(rest.rotations[bone::UPPER_ARM_L].angle().to_degrees() < 15.0);
        for leg in [bone::THIGH_L, bone::THIGH_R, bone::SHIN_L, bone::SHIN_R] {
            assert_eq!(rest.rotations[leg], Quat::IDENTITY, "a standing leg's knee already folds back");
        }
    }

    #[test]
    fn through_a_motion_the_roll_never_jumps_as_a_bend_swings_round_the_far_side() {
        let body = Body::standard();
        // The arm hangs, its forearm bent a little (20 degrees: neither straight nor bent) and
        // swung all the way round the upper arm, past the side an elbow cannot fold to.
        let swung = |turn: f32| {
            let fore = Quat::from_axis_angle(V3::Y, turn).rotate(V3::new(0.0, -0.94, 0.34));
            left_arm((-V3::Y, 0.0), (fore, 0.0))
        };
        let mut frames: Vec<Sample> = (0..=72).map(|k| swung((k as f32 * 5.0).to_radians())).collect();
        let mut alone = frames.clone();
        hinges(&body, &mut frames, false, 1.0);
        for s in alone.iter_mut() {
            hinge(&body, s, 1.0);
        }
        let step = |frames: &[Sample]| {
            frames.windows(2).map(|w| (w[1].rotations[bone::UPPER_ARM_L] * w[0].rotations[bone::UPPER_ARM_L].conjugate()).angle().to_degrees()).fold(0.0, f32::max)
        };
        assert!(step(&alone) > 60.0, "pose by pose, the roll flips where the bend passes the far side: {}", step(&alone));
        assert!(step(&frames) < 10.0, "as one motion it carries on round: {}", step(&frames));
    }

    #[test]
    fn a_pose_and_its_mirror_image_are_rolled_alike() {
        let body = Body::standard();
        let mut pose = left_arm((V3::new(0.6, 0.5, 0.6), -110.0), (V3::new(-0.5, 0.2, 0.8), 40.0));
        pose.rotations[bone::THIGH_L] = Quat::from_axis_angle(V3::X, -1.0) * Quat::from_axis_angle(V3::Y, 0.9);
        pose.rotations[bone::SHIN_L] = Quat::from_axis_angle(V3::X, 1.2);
        pose.rotations[bone::CHEST] = Quat::from_axis_angle(V3::Y, 0.4);
        let mut other = mirrored(&pose);
        hinge(&body, &mut pose, 1.0);
        hinge(&body, &mut other, 1.0);
        let back = mirrored(&other);
        for b in 0..BONE_COUNT {
            assert!(pose.rotations[b].dot(back.rotations[b]).abs() > 1.0 - 1e-5, "bone {b}");
        }
        assert!(astray(&other, 1) < 1.0 && astray(&other, 3) < 1.0);
    }

    #[test]
    fn a_knee_follows_its_bend_but_one_stretched_past_straight_does_not_flip_the_thigh() {
        let body = Body::standard();
        // The thigh forward and out with a twist of its own, the shin hanging straight down in
        // the model: the knee as authored bends off its hinge.
        let mut crouch = Sample::default();
        let thigh = Quat::from_rotation_arc(-V3::Y, V3::new(0.5, -0.5, 0.7).normalize()) * Quat::from_axis_angle(V3::Y, 2.0);
        crouch.rotations[bone::THIGH_L] = thigh;
        crouch.rotations[bone::SHIN_L] = thigh.conjugate();
        assert!(astray(&crouch, 2) > 60.0, "{}", astray(&crouch, 2));
        let before = body.pose(&crouch);
        hinge(&body, &mut crouch, 1.0);
        let after = body.pose(&crouch);
        assert!(astray(&crouch, 2) < 1.0, "{}", astray(&crouch, 2));
        assert!((before.joints[bone::FOOT_L] - after.joints[bone::FOOT_L]).length() < 1e-4);
        assert!(before.globals[bone::FOOT_L].dot(after.globals[bone::FOOT_L]).abs() > 1.0 - 1e-6);
        // A standing leg whose shin is bent forwards at the knee: past straight. The thigh stays
        // as a standing thigh is, and the critic can still say the knee is broken.
        let mut broken = Sample::default();
        broken.rotations[bone::SHIN_R] = Quat::from_axis_angle(V3::X, -0.5);
        let authored = broken.clone();
        hinge(&body, &mut broken, 1.0);
        for leg in [bone::THIGH_R, bone::SHIN_R] {
            assert_eq!(broken.rotations[leg], authored.rotations[leg]);
        }
    }
}
