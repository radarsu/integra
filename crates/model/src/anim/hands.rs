//! Hands with fingers. The canonical humanoid ([`super::humanoid`]) knows a hand as three bones: the
//! hand, its thumb and its `fingers`, all four as one. Clips are stored so, and a body whose skeleton
//! has no more is posed so. A body that has the fingers themselves is posed finger by finger, here.
//!
//! **The bones** (each side, `.l` and `.r`): `index`, `middle`, `ring` and `little` hang from
//! `fingers` at their knuckles, each followed by its `.mid` (`index.mid.l`) and `.tip` phalanx, and
//! the thumb's `thumb.mid` and `thumb.tip` from `thumb`. [`Digits`] measures them at rest once
//! ([`Digits::bind`]), so a hand is posed by what its fingers do, whatever way the sculpted hand
//! rests: degrees of bend at the knuckle and past it, and how far the fingers are spread.
//!
//! **What a hand does** is a [`Hand`]:
//!
//! - **Said** by a key pose (`"hands": { "r": "seal" }`, [`super::keyframe`]): a [`Shape`], one of
//!   [`SHAPES`] by name or spelled out.
//! - **Not said**: read off how far the `fingers` bone is curled ([`Hand::curled`]), which is all a
//!   captured clip or an older key pose has. A hand curled nowhere is a relaxed one, its fingers
//!   bent a little and more towards the little finger; bent back it is stretched open; at a right
//!   angle it is closed round a hilt, and past that a fist. The thumb goes with them, whatever its
//!   own one bone does.
//!
//! Between the two it blends, as every bone does.

use serde::{Deserialize, Serialize};

use super::humanoid::{Rig, bone};
use super::ik::two_bone;
use crate::math::{Quat, Rigid, V3};
use crate::recipe::Skeleton;

/// The fingers, thumb's side first.
pub const FINGERS: [&str; 4] = ["index", "middle", "ring", "little"];
/// Of a finger's bend at its middle joint, how much its last one bends with it, when a shape says
/// nothing else: one tendon bends both.
const TIP: f32 = 0.6;

/// What a hand's fingers do: radians (positive: bent towards the palm). `said` is how much of it
/// was said (0: nothing, and every other field is 0; 1: all of it), the rest already weighted by it,
/// so hands blend by adding up ([`Hand::blend`]) whether or not either says anything.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hand {
    /// Each finger's bend at its knuckle.
    pub knuckles: [f32; 4],
    /// Each finger's bend at its middle joint.
    pub curls: [f32; 4],
    /// Each finger's bend at its last joint.
    pub tips: [f32; 4],
    /// The thumb ([`Shape::thumb`]).
    pub thumb: [f32; 5],
    /// How far the fingers are spread: 0 pressed together, 1 as far as the hand was sculpted.
    pub spread: f32,
    /// How far its palm goes to meet the other hand's ([`Rig::meet_palms`]).
    pub meets: f32,
    pub said: f32,
}

/// How many numbers a [`Hand`] is.
pub const NUMBERS: usize = 20;

impl Hand {
    pub fn to_array(self) -> [f32; NUMBERS] {
        let mut out = [0.0; NUMBERS];
        out[..4].copy_from_slice(&self.knuckles);
        out[4..8].copy_from_slice(&self.curls);
        out[8..12].copy_from_slice(&self.tips);
        out[12..17].copy_from_slice(&self.thumb);
        [out[17], out[18], out[19]] = [self.spread, self.meets, self.said];
        out
    }

    pub fn from_array(v: [f32; NUMBERS]) -> Hand {
        let four = |at: usize| [v[at], v[at + 1], v[at + 2], v[at + 3]];
        let thumb = std::array::from_fn(|i| v[12 + i]);
        Hand { knuckles: four(0), curls: four(4), tips: four(8), thumb, spread: v[17], meets: v[18], said: v[19] }
    }

    /// `t` of the way from this to `other`.
    pub fn blend(self, other: Hand, t: f32) -> Hand {
        if self == other {
            return self;
        }
        let (a, b) = (self.to_array(), other.to_array());
        Hand::from_array(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
    }

    /// The hand whose `fingers` bone is curled `by` (radians towards the palm) and says nothing more.
    pub fn curled(by: f32) -> Hand {
        let by = by.to_degrees();
        let next = CURLED.partition_point(|c| c.0 <= by).clamp(1, CURLED.len() - 1);
        let ((from, a), (to, b)) = (&CURLED[next - 1], &CURLED[next]);
        a.hand().blend(b.hand(), ((by - from) / (to - from)).clamp(0.0, 1.0))
    }

    /// What it does in all: what it says, and for what it does not say, as curled as its `fingers`
    /// bone (`by` radians).
    pub fn with_curl(self, by: f32) -> Hand {
        if self.said >= 1.0 {
            return self;
        }
        let (own, rest) = (self.to_array(), Hand::curled(by).to_array());
        Hand::from_array(std::array::from_fn(|i| own[i] + rest[i] * (1.0 - self.said)))
    }
}

/// A shape for a hand to take, as an author writes it: degrees, positive towards the palm, index
/// finger first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// Each finger's bend at its knuckle.
    pub knuckles: [f32; 4],
    /// Each finger's bend at its middle joint.
    pub curls: [f32; 4],
    /// Each finger's bend at its last joint (left out: as its middle joint pulls it, [`TIP`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tips: Option<[f32; 4]>,
    /// 0: the fingers pressed together; 1: spread as the hand was sculpted.
    #[serde(default)]
    pub spread: f32,
    /// The thumb, from how it was sculpted: how far its root is turned `over` in front of the palm
    /// (negative: out beside it), then `in` to the fingers, and rolled about itself (positive: its
    /// nail towards the hand's back), and how far its middle and its last joint are bent.
    pub thumb: [f32; 5],
    /// Its palm pressed to the other hand's, which says so too: both arms bring them together on any
    /// body, half way between where the key has them ([`Rig::meet_palms`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meets: bool,
}

impl Shape {
    pub fn hand(&self) -> Hand {
        let radians = |v: [f32; 4]| v.map(f32::to_radians);
        Hand {
            knuckles: radians(self.knuckles),
            curls: radians(self.curls),
            tips: radians(self.tips.unwrap_or(self.curls.map(|c| c * TIP))),
            thumb: self.thumb.map(f32::to_radians),
            spread: self.spread,
            meets: self.meets as u8 as f32,
            said: 1.0,
        }
    }

    /// How a body with no fingers of its own shows it: its `fingers` bone's bend (radians).
    pub fn curl(&self) -> f32 {
        (self.knuckles.iter().sum::<f32>() / 4.0 + self.curls.iter().sum::<f32>() / 12.0).to_radians()
    }

    /// And how such a body's one thumb bone is turned (the left hand's; the right's is its mirror image).
    pub fn thumb_turn(&self) -> Quat {
        let [over, inward, ..] = self.thumb.map(f32::to_radians);
        Quat::from_axis_angle(V3::Y, inward) * Quat::from_axis_angle(V3::X, over)
    }

    pub fn valid(&self) -> bool {
        let all = self.knuckles.iter().chain(&self.curls).chain(self.tips.iter().flatten()).chain(&self.thumb);
        all.chain([&self.spread]).all(|v| v.is_finite())
    }

    /// The shape called `name`.
    pub fn named(name: &str) -> Option<&'static Shape> {
        SHAPES.iter().find(|(n, _)| *n == name).map(|(_, shape)| shape)
    }
}

const fn shape(knuckles: [f32; 4], curls: [f32; 4], spread: f32, thumb: [f32; 5]) -> Shape {
    Shape { knuckles, curls, tips: None, spread, thumb, meets: false }
}

/// The shapes a key pose names.
pub const SHAPES: [(&str, Shape); 8] = [
    // Hanging or held ready, no strength in it.
    ("relaxed", shape([14.0, 19.0, 24.0, 29.0], [22.0, 29.0, 35.0, 39.0], 0.26, [2.0, 14.0, 0.0, 14.0, 18.0])),
    // A blade of a hand: fingers straight and pressed together, the thumb laid along them.
    ("flat", shape([2.0, 2.0, 3.0, 4.0], [3.0, 3.0, 4.0, 5.0], 0.0, [-36.0, 34.0, 0.0, 8.0, 2.0])),
    // Two of them pressed together, a clap or a prayer.
    (
        "pressed",
        Shape { meets: true, ..shape([2.0, 2.0, 3.0, 4.0], [3.0, 3.0, 4.0, 5.0], 0.0, [-36.0, 34.0, 0.0, 8.0, 2.0]) },
    ),
    // A palm driven out: bent back at the knuckles behind its heel, fingers together and firm.
    ("palm", shape([-8.0, -7.0, -6.0, -4.0], [12.0, 12.0, 14.0, 16.0], 0.05, [-16.0, 24.0, -4.0, 16.0, 18.0])),
    // The sword seal (tōin): index and middle finger straight and together, the ring and little
    // finger folded under the thumb.
    (
        "seal",
        Shape {
            knuckles: [0.0, 0.0, 74.0, 78.0],
            curls: [1.0, 1.0, 101.0, 99.0],
            tips: Some([0.0, 0.0, 50.0, 50.0]),
            spread: 0.0,
            thumb: [9.0, 60.0, 8.0, 23.0, 20.0],
            meets: false,
        },
    ),
    // Round something a hand closes on, the thumb against its fingertips: a lid's edge, a strap, a
    // mask's rim.
    ("hold", shape([46.0, 50.0, 54.0, 57.0], [44.0, 46.0, 48.0, 50.0], 0.04, [30.0, 14.0, -8.0, 14.0, 24.0])),
    // About to close on it.
    ("reach", shape([14.0, 17.0, 21.0, 26.0], [20.0, 23.0, 27.0, 31.0], 0.41, [14.0, 6.0, 0.0, 6.0, 8.0])),
    ("fist", FIST),
];

/// The thumb across the index and middle finger.
const FIST: Shape = Shape {
    knuckles: [78.0, 82.0, 85.0, 86.0],
    curls: [98.0, 100.0, 100.0, 98.0],
    tips: Some([52.0, 54.0, 54.0, 54.0]),
    spread: 0.0,
    thumb: [10.0, 25.0, -9.0, 20.0, 44.0],
    meets: false,
};

/// What a hand that says nothing does, by how far its `fingers` bone is curled (degrees): the
/// shapes between which it is read ([`Hand::curled`]). At 90 it is closed round a hilt as thick as a
/// sword's, lying across the palm and out past the first knuckle (each phalanx on the wood, the thumb
/// over it); past that it is a fist.
const CURLED: [(f32, Shape); 6] = [
    (-20.0, shape([-6.0, -5.0, -5.0, -6.0], [6.0, 7.0, 8.0, 10.0], 0.58, [-6.0, 2.0, 0.0, 2.0, 4.0])),
    (0.0, shape([6.0, 9.0, 12.0, 16.0], [12.0, 16.0, 20.0, 24.0], 0.32, [-4.0, 10.0, 0.0, 8.0, 10.0])),
    (25.0, shape([16.0, 21.0, 26.0, 31.0], [24.0, 31.0, 37.0, 41.0], 0.26, [2.0, 15.0, 0.0, 15.0, 20.0])),
    (50.0, shape([36.0, 42.0, 47.0, 51.0], [44.0, 52.0, 58.0, 61.0], 0.15, [8.0, 16.0, -6.0, 20.0, 26.0])),
    (
        90.0,
        Shape {
            knuckles: [53.0, 66.0, 76.0, 84.0],
            curls: [48.0, 65.0, 64.0, 63.0],
            tips: Some([35.0, 33.0, 27.0, 25.0]),
            spread: 0.0,
            thumb: [35.0, 13.0, -2.0, 2.0, 30.0],
            meets: false,
        },
    ),
    (110.0, FIST),
];

/// How far the palm's skin is from the hand's line, wrist to knuckles, of that line's length.
const PALM: f32 = 0.24;

/// Where fingers pressed together point, degrees from the hand's own line towards the thumb: at the
/// knuckle, and how much of that their middle joint takes back. Knuckles stand further apart than
/// fingers are thick, so they lean on the middle one, meet at the middle joint and run on side by side.
const CLOSED: [(f32, f32); 4] = [(-14.0, 6.0), (1.5, -1.5), (8.5, -4.5), (15.5, -6.5)];

/// One finger of a skeleton, measured at rest (model space: rest turns are the identity).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Digit {
    /// Its phalanges' bones, knuckle first.
    bones: [usize; 3],
    /// What takes its first phalanx from how it rests onto the hand's own line, unbent.
    straight: Quat,
    /// How far towards the thumb it rests from that line, spread as sculpted (radians).
    yaw: f32,
    /// The hinge its middle and last joints bend about.
    hinge: V3,
    /// Out of its own back, signed as [`Digits::aside`].
    aside: V3,
    /// How far its middle joint is bent at rest.
    bent: f32,
}

/// A hand's fingers on a skeleton.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Digits {
    fingers: [Digit; 4],
    /// The thumb's own bone and its middle and last phalanx.
    thumb: [usize; 3],
    /// What the thumb's root turns about: in to the fingers, over in front of the palm, about itself.
    root: [V3; 3],
    /// What its other two joints bend about.
    fold: V3,
    /// Out of the back of the hand, signed so that a positive turn about it goes to the thumb.
    aside: V3,
    /// The line of the knuckles: a positive turn about it bends a finger to the palm.
    across: V3,
    /// The `fingers` bone, whose bend the fingers themselves take over.
    row: usize,
    /// The arm: its upper bone, its forearm and its hand.
    arm: [usize; 3],
    /// The middle of the palm's skin, from the wrist.
    palm: V3,
}

impl Digits {
    /// The fingers of `skeleton`'s hand on `side` (`l`, `r`), if it has them all.
    pub fn bind(skeleton: &Skeleton, side: &str) -> Option<Digits> {
        let find = |name: &str| skeleton.find(&format!("{name}.{side}"));
        let at = |bone: usize| skeleton.bones[bone].at;
        let (hand, row) = (find("hand")?, find("fingers")?);
        let arm = [find("upper_arm")?, find("forearm")?, hand];
        let mut bones = [[0; 3]; 4];
        for (finger, bones) in FINGERS.iter().zip(&mut bones) {
            *bones = [find(finger)?, find(&format!("{finger}.mid"))?, find(&format!("{finger}.tip"))?];
        }
        let thumb = [find("thumb")?, find("thumb.mid")?, find("thumb.tip")?];
        let knuckles = bones.map(|b| at(b[0]));
        // The hand's own frame: along it to the knuckles, out of its back, and across to the thumb.
        let length = (at(row) - at(hand)).length();
        let along = (at(row) - at(hand)).normalize();
        let to_thumb = knuckles[0] - knuckles[3];
        let to_thumb = (to_thumb - along * to_thumb.dot(along)).normalize();
        let back = to_thumb.cross(along) * if side == "l" { 1.0 } else { -1.0 };
        let across = back.cross(along);
        let aside = along.cross(to_thumb);
        let fingers = std::array::from_fn(|f| {
            let [knuckle, mid, tip] = bones[f];
            let first = (at(mid) - at(knuckle)).normalize();
            let second = (at(tip) - at(mid)).normalize();
            let yaw = first.dot(to_thumb).atan2(first.dot(along));
            let flat = (first - back * first.dot(back)).length();
            let bend = (-first.dot(back)).atan2(flat);
            let hinge = back.cross(first).normalize();
            let straight = (Quat::from_axis_angle(aside, yaw) * Quat::from_axis_angle(across, bend)).conjugate();
            let bent = first.cross(second).dot(hinge).atan2(first.dot(second));
            Digit { bones: bones[f], straight, yaw, hinge, aside: straight.conjugate().rotate(aside), bent }
        });
        // The thumb folds across the palm, towards the little finger's root.
        let first = (at(thumb[1]) - at(thumb[0])).normalize();
        let fold = first.cross(knuckles[3] - at(thumb[0])).normalize();
        let over = back.cross(to_thumb);
        let root = [aside * -1.0, over, first * over.dot(along).signum()];
        let palm = along * (0.6 * length) - back * (PALM * length);
        Some(Digits { fingers, thumb, root, fold, aside, across, row, arm, palm })
    }

    /// Pose them as `hand` into a pose's local `rotations`.
    fn pose(&self, hand: &Hand, rotations: &mut [Quat]) {
        rotations[self.row] = Quat::IDENTITY;
        for (f, digit) in self.fingers.iter().enumerate() {
            let (closed, back) = (CLOSED[f].0.to_radians(), CLOSED[f].1.to_radians());
            let yaw = closed + (digit.yaw - closed) * hand.spread;
            let [knuckle, mid, tip] = digit.bones;
            rotations[knuckle] = Quat::from_axis_angle(self.aside, yaw)
                * Quat::from_axis_angle(self.across, hand.knuckles[f])
                * digit.straight;
            rotations[mid] = Quat::from_axis_angle(digit.aside, back * (1.0 - hand.spread))
                * Quat::from_axis_angle(digit.hinge, hand.curls[f] - digit.bent);
            rotations[tip] = Quat::from_axis_angle(digit.hinge, hand.tips[f]);
        }
        let ([root, mid, tip], [inward, across, about]) = (self.thumb, self.root);
        let [over, into, roll, middle, last] = hand.thumb;
        rotations[root] = Quat::from_axis_angle(inward, into)
            * Quat::from_axis_angle(across, over)
            * Quat::from_axis_angle(about, roll);
        rotations[mid] = Quat::from_axis_angle(self.fold, middle);
        rotations[tip] = Quat::from_axis_angle(self.fold, last);
    }
}

/// How far the `fingers` bone, turned `rotation` from its hand (canonical), is curled towards the
/// palm: the left hand's about −Z, the right's about +Z.
fn curl(rotation: Quat, left: bool) -> f32 {
    let by = 2.0 * rotation.z.atan2(rotation.w);
    let by = (by + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    if left { -by } else { by }
}

impl Rig {
    /// Pose the fingers this rig has as `hands` (left, right) say, and as `canonical` (the
    /// humanoid's local rotations) curls them where they say nothing, into a pose's local
    /// `rotations` ([`Rig::local_rotations`]'s).
    pub fn pose_hands(&self, canonical: &[Quat], hands: &[Hand; 2], rotations: &mut [Quat]) {
        for (side, digits) in self.digits.iter().enumerate() {
            let Some(digits) = digits else { continue };
            let fingers = [bone::FINGERS_L, bone::FINGERS_R][side];
            digits.pose(&hands[side].with_curl(curl(canonical[fingers], side == 0)), rotations);
        }
    }

    /// Bring palms that press each other ([`Shape::meets`]) together, into a pose's local `rotations`:
    /// a clip turns joints, so how far apart it brings two hands is its reader's shoulders' to say.
    /// Both arms reach half the way from palm to palm, the hands turned as they were. `transforms` is
    /// scratch.
    pub fn meet_palms(&self, hands: &[Hand; 2], rotations: &mut [Quat], transforms: &mut Vec<Rigid>) {
        let by = hands[0].meets.min(hands[1].meets).min(1.0);
        let [Some(left), Some(right)] = &self.digits else { return };
        if by <= 0.0 {
            return;
        }
        self.transforms(rotations, V3::ZERO, transforms);
        let palm = |digits: &Digits| {
            let hand = &transforms[digits.arm[2]];
            hand.translation + hand.rotation.rotate(digits.palm)
        };
        let apart = palm(right) - palm(left);
        for (digits, half) in [(left, 0.5), (right, -0.5)] {
            let [upper, fore, hand] = digits.arm;
            let [a, b, c] = digits.arm.map(|bone| transforms[bone]);
            let to = c.translation + apart * (half * by);
            let (turn_upper, turn_fore) = two_bone(a.translation, b.translation, c.translation, to, V3::Y * -1.0);
            let above = self.parents[upper].map_or(Quat::IDENTITY, |p| transforms[p].rotation);
            let (new_upper, new_fore) = (turn_upper * a.rotation, turn_fore * b.rotation);
            rotations[upper] = above.conjugate() * new_upper;
            rotations[fore] = new_upper.conjugate() * new_fore;
            rotations[hand] = new_fore.conjugate() * c.rotation;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::humanoid::BONE_COUNT;
    use crate::recipe::Bone;

    /// Two hands resting palm down along X, fingers splayed and a little bent, as a sculpted
    /// hand's are (centimetres here, metres in the skeleton).
    fn skeleton() -> Skeleton {
        let mut bones: Vec<Bone> = Vec::new();
        for (side, x) in [("l", 1.0f32), ("r", -1.0)] {
            let mut add = |name: &str, parent: Option<&str>, at: [f32; 3]| {
                let parent = parent.map(|p| bones.iter().position(|b| b.name == format!("{p}.{side}")).unwrap());
                let at = V3::new((70.0 + at[0]) * x, 100.0 + at[1], at[2]) * 0.01;
                bones.push(Bone { name: format!("{name}.{side}"), parent, at });
            };
            add("upper_arm", None, [-52.0, 0.0, 0.0]);
            add("forearm", Some("upper_arm"), [-26.0, 0.0, -1.0]);
            add("hand", Some("forearm"), [0.0, 0.0, 0.0]);
            add("thumb", Some("hand"), [2.0, -1.0, 2.5]);
            add("thumb.mid", Some("thumb"), [5.0, -1.8, 4.5]);
            add("thumb.tip", Some("thumb.mid"), [7.5, -2.2, 6.0]);
            add("fingers", Some("hand"), [9.0, 0.0, 0.0]);
            for (finger, z, out) in
                [("index", 3.0, 0.25), ("middle", 1.0, 0.06), ("ring", -1.0, -0.12), ("little", -3.0, -0.3)]
            {
                add(finger, Some("fingers"), [9.0, 0.0, z]);
                add(&format!("{finger}.mid"), Some(finger), [13.0, -0.6, z + 4.0 * out]);
                add(&format!("{finger}.tip"), Some(&format!("{finger}.mid")), [15.5, -1.3, z + 6.5 * out]);
            }
        }
        Skeleton { bones }
    }

    /// Where a finger's phalanges point with its hand posed: knuckle to middle joint, and on to its last.
    fn pointing(skeleton: &Skeleton, rig: &Rig, hands: &[Hand; 2], canonical: &[Quat], finger: &str) -> [V3; 2] {
        let mut rotations = vec![Quat::IDENTITY; skeleton.bones.len()];
        rig.pose_hands(canonical, hands, &mut rotations);
        let mut out: Vec<Rigid> = Vec::new();
        rig.transforms(&rotations, V3::ZERO, &mut out);
        let at = |name: String| out[skeleton.find(&name).unwrap()].translation;
        let (name, side) = finger.split_once('.').unwrap();
        let [a, b, c] = ["", ".mid", ".tip"].map(|joint| at(format!("{name}{joint}.{side}")));
        [(b - a).normalize(), (c - b).normalize()]
    }

    const AT_REST: [Quat; BONE_COUNT] = [Quat::IDENTITY; BONE_COUNT];

    #[test]
    fn a_shape_bends_each_finger_as_it_says_whatever_way_the_hand_was_sculpted() {
        let skeleton = skeleton();
        let rig = Rig::bind(&skeleton);
        let straight = shape([0.0; 4], [0.0; 4], 0.0, [0.0; 5]);
        let seal = Shape::named("seal").unwrap();
        for (side, x) in [("l", 1.0), ("r", -1.0)] {
            for finger in FINGERS {
                let of = |shape: &Shape| {
                    pointing(&skeleton, &rig, &[shape.hand(); 2], &AT_REST, &format!("{finger}.{side}"))
                };
                let [first, second] = of(&straight);
                // Pressed together they lean on the middle one, and past their middle joint run on beside it.
                assert!(first.x * x > 0.96 && second.x * x > 0.98, "{finger}.{side}: {first:?} {second:?}");
                // The seal's two fingers stand, the others are folded: past the palm and back.
                let [first, second] = of(seal);
                if ["index", "middle"].contains(&finger) {
                    assert!(first.x * x > 0.96 && second.x * x > 0.98, "{finger}.{side}: {first:?} {second:?}");
                } else {
                    assert!(first.y < -0.9 && second.x * x < -0.8, "{finger}.{side}: {first:?} {second:?}");
                }
            }
        }
    }

    #[test]
    fn a_hand_that_says_nothing_is_relaxed_and_closes_as_its_fingers_are_curled() {
        let skeleton = skeleton();
        let rig = Rig::bind(&skeleton);
        let nothing = [Hand::default(); 2];
        let down = |curl: f32, finger: &str| {
            let mut canonical = AT_REST;
            canonical[bone::FINGERS_L] = Quat::from_axis_angle(V3::Z, -curl.to_radians());
            canonical[bone::FINGERS_R] = Quat::from_axis_angle(V3::Z, curl.to_radians());
            let [left, right] =
                ["l", "r"].map(|side| pointing(&skeleton, &rig, &nothing, &canonical, &format!("{finger}.{side}")));
            assert!((left[1] - right[1].mirror_x()).length() < 1e-3, "both hands alike: {left:?} {right:?}");
            (left[1].x, left[1].y)
        };
        // Bent a little, and more towards the little finger; never the sculpted splay.
        let bends = FINGERS.map(|finger| -down(0.0, finger).1);
        assert!(bends[0] > 0.2 && bends.windows(2).all(|w| w[1] > w[0]), "{bends:?}");
        // Closed round a hilt they come down beside it, and a fist's fingertips back to the palm.
        assert!(FINGERS.iter().all(|finger| down(90.0, finger).1 < -0.5));
        assert!(FINGERS.iter().all(|finger| down(110.0, finger).0 < -0.9));
        // Bent back it is open.
        assert!(FINGERS.iter().all(|finger| down(-20.0, finger).1 > -0.1));
        // Half said, it is half way there.
        let seal = Shape::named("seal").unwrap().hand();
        let half = Hand::default().blend(seal, 0.5).with_curl(0.0);
        assert!((half.said - 1.0).abs() < 1e-6);
        assert!((half.curls[3] - 0.5 * (seal.curls[3] + Hand::curled(0.0).curls[3])).abs() < 1e-5);
    }

    #[test]
    fn palms_that_press_each_other_meet_whatever_the_shoulders_between_them() {
        for wide in [0.6f32, 1.0, 1.3] {
            let mut skeleton = skeleton();
            for bone in &mut skeleton.bones {
                bone.at.x += bone.at.x.signum() * 0.18 * (wide - 1.0);
            }
            let rig = Rig::bind(&skeleton);
            // The arms ahead of the chest, bent in, the palms facing each other some way apart.
            let mut rotations = vec![Quat::IDENTITY; skeleton.bones.len()];
            for (side, x) in [("l", 1.0f32), ("r", -1.0)] {
                let turn = |axis: V3, degrees: f32| Quat::from_axis_angle(axis, degrees.to_radians());
                rotations[skeleton.find(&format!("upper_arm.{side}")).unwrap()] = turn(V3::Y, -35.0 * x);
                rotations[skeleton.find(&format!("forearm.{side}")).unwrap()] = turn(V3::Y, -80.0 * x);
                rotations[skeleton.find(&format!("hand.{side}")).unwrap()] = turn(V3::Y, 25.0 * x) * turn(V3::X, -90.0);
            }
            let mut transforms = Vec::new();
            let mut palms = |rotations: &[Quat]| {
                rig.transforms(rotations, V3::ZERO, &mut transforms);
                let of = |d: &Option<Digits>| {
                    let (d, hand) = (d.unwrap(), transforms[d.unwrap().arm[2]]);
                    (hand.translation + hand.rotation.rotate(d.palm), hand.rotation)
                };
                rig.digits.each_ref().map(of)
            };
            let [before_l, before_r] = palms(&rotations);
            let together = [Shape::named("pressed").unwrap().hand(); 2];
            rig.meet_palms(&together.map(|h| Hand { meets: 0.0, ..h }), &mut rotations, &mut Vec::new());
            assert_eq!(palms(&rotations), [before_l, before_r], "hands that do not press are left alone");
            rig.meet_palms(&together, &mut rotations, &mut Vec::new());
            let [left, right] = palms(&rotations);
            assert!((left.0 - right.0).length() < 2e-3, "{wide}: {left:?} {right:?}");
            assert!((left.0 - (before_l.0 + before_r.0) * 0.5).length() < 2e-3, "half way between");
            assert!((left.1 * before_l.1.conjugate()).angle() < 1e-2, "turned as it was");
        }
    }

    #[test]
    fn a_skeleton_without_fingers_has_none_to_pose() {
        let mut skeleton = skeleton();
        for bone in &mut skeleton.bones {
            bone.name = bone.name.replace("little", "sixth");
        }
        assert_eq!(Rig::bind(&skeleton).digits, [None, None]);
    }
}
