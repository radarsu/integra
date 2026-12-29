//! The humanoid rig clips are stored on, and how it binds to a real skeleton.
//!
//! Clips do not store rotations for one skeleton: they store them for a **canonical humanoid** in
//! a canonical T-pose (spine up, arms straight out along ±X, legs straight down, feet forward, the
//! model facing +Z, left at +X), every bone's rest orientation the identity. A skeleton of any
//! proportions and any rest pose (T, A, anything) binds to it by bone *directions*: each bone gets
//! the shortest rotation taking its rest direction (towards its chain child) onto the canonical
//! one, and a clip's rotations are conjugated through those at runtime. The torso (`hips` to
//! `head`) and the clavicles are the exception: a skeleton's rest torso counts as the canonical
//! upright one, so its own curvature (a forward-leaning neck) is kept rather than straightened,
//! and its clavicles keep their rest slope (lifting a sculpted body's to the horizontal would
//! shrug it). So the same clip drives
//! today's SDF base body, a mesh base body and anything else with these names:
//!
//! `hips` (root), `spine`, `chest`, `neck`, `head`, and per side (`.l`, mirrored `.r`):
//! `shoulder` (clavicle), `upper_arm`, `forearm`, `hand`, `thumb`, `fingers`, `thigh`, `shin`,
//! `foot`, `toe`.
//!
//! Hands follow the captures' convention: in the canonical T-pose the palms face down and the
//! thumbs forward, so `fingers` curl towards the palm about −Z on the left (+Z on the right) and
//! rotating them about Y only bends them sideways, towards the thumb or away.
//!
//! A skeleton may have the fingers themselves under `fingers` and `thumb`: they are no tracks of a
//! clip, and are posed as [`super::hands`] says ([`Rig::pose_hands`]).
//!
//! Missing bones are fine: their motion folds into the nearest present ancestor (a skeleton
//! without `shoulder.l` still gets the arm's full swing, because the clip's rotations are composed
//! along the chain). Bones the rig does not name (a jaw, hair, a scarf) follow their parent.

use super::hands::Digits;
use crate::math::{Quat, Rigid, V3};
use crate::recipe::Skeleton;

/// The canonical bones, parents before children.
pub const BONES: [&str; 25] = [
    "hips",
    "spine",
    "chest",
    "neck",
    "head",
    "shoulder.l",
    "upper_arm.l",
    "forearm.l",
    "hand.l",
    "thumb.l",
    "fingers.l",
    "shoulder.r",
    "upper_arm.r",
    "forearm.r",
    "hand.r",
    "thumb.r",
    "fingers.r",
    "thigh.l",
    "shin.l",
    "foot.l",
    "toe.l",
    "thigh.r",
    "shin.r",
    "foot.r",
    "toe.r",
];

pub const BONE_COUNT: usize = BONES.len();

/// Indices into [`BONES`] for the bones the runtime reaches for by role.
pub mod bone {
    pub const HIPS: usize = 0;
    pub const SPINE: usize = 1;
    pub const CHEST: usize = 2;
    pub const NECK: usize = 3;
    pub const HEAD: usize = 4;
    pub const SHOULDER_L: usize = 5;
    pub const UPPER_ARM_L: usize = 6;
    pub const FOREARM_L: usize = 7;
    pub const HAND_L: usize = 8;
    pub const THUMB_L: usize = 9;
    pub const FINGERS_L: usize = 10;
    pub const SHOULDER_R: usize = 11;
    pub const UPPER_ARM_R: usize = 12;
    pub const FOREARM_R: usize = 13;
    pub const HAND_R: usize = 14;
    pub const THUMB_R: usize = 15;
    pub const FINGERS_R: usize = 16;
    pub const THIGH_L: usize = 17;
    pub const SHIN_L: usize = 18;
    pub const FOOT_L: usize = 19;
    pub const TOE_L: usize = 20;
    pub const THIGH_R: usize = 21;
    pub const SHIN_R: usize = 22;
    pub const FOOT_R: usize = 23;
    pub const TOE_R: usize = 24;
}

/// Each canonical bone's parent.
pub const PARENTS: [Option<usize>; BONE_COUNT] = [
    None,
    Some(0),
    Some(1),
    Some(2),
    Some(3),
    Some(2),
    Some(5),
    Some(6),
    Some(7),
    Some(8),
    Some(8),
    Some(2),
    Some(11),
    Some(12),
    Some(13),
    Some(14),
    Some(14),
    Some(0),
    Some(17),
    Some(18),
    Some(19),
    Some(0),
    Some(21),
    Some(22),
    Some(23),
];

/// Each bone's chain child (the bone whose joint its own points at), and the direction from the
/// bone's joint to that child's in the canonical T-pose. Bones without one (ends of chains) take
/// their parent's alignment.
pub const CHAIN: [Option<(usize, [f32; 3])>; BONE_COUNT] = [
    Some((1, [0.0, 1.0, 0.0])),
    Some((2, [0.0, 1.0, 0.0])),
    Some((3, [0.0, 1.0, 0.0])),
    Some((4, [0.0, 1.0, 0.0])),
    None,
    Some((6, [1.0, 0.0, 0.0])),
    Some((7, [1.0, 0.0, 0.0])),
    Some((8, [1.0, 0.0, 0.0])),
    Some((10, [1.0, 0.0, 0.0])),
    None,
    None,
    Some((12, [-1.0, 0.0, 0.0])),
    Some((13, [-1.0, 0.0, 0.0])),
    Some((14, [-1.0, 0.0, 0.0])),
    Some((16, [-1.0, 0.0, 0.0])),
    None,
    None,
    Some((18, [0.0, -1.0, 0.0])),
    Some((19, [0.0, -1.0, 0.0])),
    Some((20, [0.0, -0.3, 0.95])),
    None,
    Some((22, [0.0, -1.0, 0.0])),
    Some((23, [0.0, -1.0, 0.0])),
    Some((24, [0.0, -0.3, 0.95])),
    None,
];

/// The canonical bone mirrored to the other side (itself on the midline).
pub fn mirror(index: usize) -> usize {
    let name = BONES[index];
    let other = if let Some(base) = name.strip_suffix(".l") {
        format!("{base}.r")
    } else if let Some(base) = name.strip_suffix(".r") {
        format!("{base}.l")
    } else {
        return index;
    };
    BONES.iter().position(|b| *b == other).unwrap_or(index)
}

pub fn index(name: &str) -> Option<usize> {
    BONES.iter().position(|b| *b == name)
}

/// For each canonical bone, the rotation taking a skeleton's rest bone direction onto the
/// canonical one: `positions[i]` is canonical bone `i`'s joint in the skeleton's rest pose, `None`
/// where the skeleton lacks it.
pub fn alignment(positions: &[Option<V3>; BONE_COUNT]) -> [Quat; BONE_COUNT] {
    let mut align = [Quat::IDENTITY; BONE_COUNT];
    for i in 0..BONE_COUNT {
        let inherited = PARENTS[i].map(|p| align[p]).unwrap_or(Quat::IDENTITY);
        align[i] = match (positions[i], CHAIN[i]) {
            (Some(at), Some((child, canonical))) => match chain_target(positions, child) {
                Some(to) if (to - at).length() > 1e-4 => Quat::from_rotation_arc(to - at, V3::from(canonical)),
                _ => inherited,
            },
            _ => inherited,
        };
    }
    align
}

/// Where the chain continues from `child`: its own joint, or (if absent) the next one down.
fn chain_target(positions: &[Option<V3>; BONE_COUNT], child: usize) -> Option<V3> {
    positions[child].or_else(|| CHAIN[child].and_then(|(next, _)| chain_target(positions, next)))
}

/// A skeleton bound to the canonical humanoid: what turns clip rotations into its [`Pose`].
///
/// [`Pose`]: crate::pose::Pose
#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    /// Per skeleton bone, the canonical bone it is (if any).
    pub canonical: Vec<Option<usize>>,
    /// Per canonical bone, the skeleton bone (if present).
    pub bones: [Option<usize>; BONE_COUNT],
    /// Per canonical bone, rest direction → canonical direction.
    pub align: [Quat; BONE_COUNT],
    /// Per skeleton bone, its parent (copied, so posing needs no skeleton).
    pub parents: Vec<Option<usize>>,
    /// Per skeleton bone, its rest joint.
    pub rest: Vec<V3>,
    /// Hip joint to ankle along the leg, metres: the length clips are measured in.
    pub leg_length: f32,
    /// Rest height of each ankle (`foot.l`, `foot.r`) above the feet's ground (y = 0).
    pub ankle_height: [f32; 2],
    /// Each hand's fingers (left, right), where the skeleton has them.
    pub digits: [Option<Digits>; 2],
}

impl Rig {
    pub fn bind(skeleton: &Skeleton) -> Rig {
        let mut bones = [None; BONE_COUNT];
        let mut positions = [None; BONE_COUNT];
        let canonical: Vec<Option<usize>> = skeleton.bones.iter().map(|b| index(&b.name)).collect();
        for (i, c) in canonical.iter().enumerate() {
            if let Some(c) = *c {
                bones[c] = Some(i);
                positions[c] = Some(skeleton.bones[i].at);
            }
        }
        let leg = |thigh: usize, shin: usize, foot: usize| match (positions[thigh], positions[shin], positions[foot]) {
            (Some(t), Some(s), Some(f)) => (s - t).length() + (f - s).length(),
            (Some(t), _, Some(f)) => (f - t).length(),
            _ => 0.0,
        };
        let legs = [leg(bone::THIGH_L, bone::SHIN_L, bone::FOOT_L), leg(bone::THIGH_R, bone::SHIN_R, bone::FOOT_R)];
        let leg_length = if legs.iter().any(|l| *l > 0.0) {
            legs.iter().copied().fold(0.0, f32::max)
        } else {
            // No legs: guess from the hips' height.
            positions[bone::HIPS].map(|h| h.y * 0.9).unwrap_or(0.9)
        }
        .max(0.05);
        let ankle_height = [positions[bone::FOOT_L], positions[bone::FOOT_R]].map(|p| p.map(|p| p.y).unwrap_or(0.0));
        // The torso keeps its own rest curvature: a skeleton standing at rest stands as the
        // canonical one does, whatever the angles between its spine bones (a sculpted body's
        // neck leans forward; matching its direction to a capture's would tip the head back).
        // Limbs bind by direction, which is what makes T- and A-poses alike. The clavicles keep
        // their rest slope too: a sculpted body's clavicles run a little downwards, and lifting
        // them to the canonical horizontal would shrug its shoulders in every pose (squaring
        // them off), whatever the arms do.
        let mut align = alignment(&positions);
        for torso in [bone::HIPS, bone::SPINE, bone::CHEST, bone::NECK, bone::HEAD, bone::SHOULDER_L, bone::SHOULDER_R]
        {
            align[torso] = Quat::IDENTITY;
        }
        Rig {
            canonical,
            bones,
            align,
            parents: skeleton.bones.iter().map(|b| b.parent).collect(),
            rest: skeleton.bones.iter().map(|b| b.at).collect(),
            leg_length,
            ankle_height,
            digits: ["l", "r"].map(|side| Digits::bind(skeleton, side)),
        }
    }

    pub fn has(&self, canonical: usize) -> bool {
        self.bones[canonical].is_some()
    }

    /// Model-space rotations (canonical bones, canonical rest) → the skeleton's local rotations.
    pub fn local_rotations(&self, global: &[Quat; BONE_COUNT], out: &mut Vec<Quat>) {
        out.clear();
        // Most bones hang from the one before them: its turn is kept at hand, not worked out again.
        let mut last = Quat::IDENTITY;
        out.extend(self.parents.iter().zip(&self.canonical).enumerate().map(|(i, (&parent, &canonical))| {
            let above = if parent.is_some_and(|p| p + 1 == i) { last } else { self.turned(global, parent) };
            last = canonical.map_or(above, |c| global[c] * self.align[c]);
            above.conjugate() * last
        }));
    }

    /// The model-space turn of skeleton bone `from`: its nearest canonical bone's up the chain (an
    /// extra bone turns with it), none above the root.
    fn turned(&self, global: &[Quat; BONE_COUNT], mut from: Option<usize>) -> Quat {
        while let Some(b) = from {
            if let Some(c) = self.canonical[b] {
                return global[c] * self.align[c];
            }
            from = self.parents[b];
        }
        Quat::IDENTITY
    }

    /// From canonical bone `from`'s joint to canonical bone `to`'s (one further out on the same
    /// chain) with the canonical bones turned as `global` says: the rest offsets between them,
    /// each carried by the bone above it, as [`Rig::transforms`] composes them. `None` when the
    /// skeleton lacks either bone or `to` does not hang off `from`.
    pub fn span(&self, global: &[Quat; BONE_COUNT], from: usize, to: usize) -> Option<V3> {
        let (from, mut at) = (self.bones[from]?, self.bones[to]?);
        let mut span = V3::ZERO;
        while at != from {
            let parent = self.parents[at]?;
            span += self.turned(global, Some(parent)).rotate(self.rest[at] - self.rest[parent]);
            at = parent;
        }
        Some(span)
    }

    /// Model-space transform of each skeleton bone for local rotations and a root offset (what
    /// [`crate::pose::Pose::bone_transforms`] computes, without needing the skeleton).
    pub fn transforms(&self, rotations: &[Quat], root_offset: V3, out: &mut Vec<Rigid>) {
        out.clear();
        // Most bones hang from the one before them: it is kept at hand, not read back.
        let mut last = Rigid::IDENTITY;
        for (i, (parent, &rotation)) in self.parents.iter().zip(rotations).enumerate() {
            last = match *parent {
                Some(p) => {
                    (if p + 1 == i { last } else { out[p] }).then(&Rigid::new(rotation, self.rest[i] - self.rest[p]))
                }
                None => Rigid::new(rotation, self.rest[i] + root_offset),
            };
            out.push(last);
        }
    }
}

/// Canonical bone → joint name in BVH files that follow the MotionBuilder naming convention
/// (Mixamo, the CMU "cgspeed" conversion and many others). Joints sharing a position with their
/// parent (`LeftFingerBase`) are skipped for the chain child that actually points somewhere.
/// The canonical humanoid as a rig on the generic core ([`super::rig`]): the trunk (hips, spine,
/// chest) and neck (neck, head) as model-space chains, arms reaching their wrists from their
/// collarbones (hands aimed, fingers following), legs reaching their ankles (toes following). What
/// postures, graphs and chain reactions over a humanoid are written against; clips keep playing on
/// [`Rig`], the same bones bound by direction.
pub fn profile() -> super::rig::RigSpec {
    use super::rig::{ChainSpec, LimbSpec, SwingSpec};
    let chain = |bones: &[&str]| ChainSpec {
        bones: bones.iter().map(|b| b.to_string()).collect(),
        from: None,
        rest: Vec::new(),
    };
    let limb = |girdle: Option<&str>, bones: [&str; 2], end: &str, digits: &str, side: f32, aim: bool| LimbSpec {
        girdle: girdle.map(str::to_owned),
        bones: bones.iter().map(|b| b.to_string()).collect(),
        end: end.into(),
        digits: Some(format!("{digits}?")),
        pole: None,
        side,
        aim,
        swing: SwingSpec::default(),
    };
    let mut spec = super::rig::RigSpec { root: "hips".into(), ..Default::default() };
    spec.chains.insert("trunk".into(), chain(&["hips", "spine", "chest"]));
    spec.chains.insert("neck".into(), chain(&["neck", "head"]));
    for (s, side) in [("l", 1.0), ("r", -1.0)] {
        let n = |b: &str| format!("{b}.{s}");
        spec.limbs.insert(
            n("arm"),
            limb(
                Some(&format!("{}?", n("shoulder"))),
                [&n("upper_arm"), &n("forearm")],
                &n("hand"),
                &n("fingers"),
                side,
                true,
            ),
        );
        spec.limbs.insert(n("leg"), limb(None, [&n("thigh"), &n("shin")], &n("foot"), &n("toe"), side, false));
    }
    spec
}

pub const MOTIONBUILDER_NAMES: [(&str, &str); BONE_COUNT] = [
    ("hips", "Hips"),
    ("spine", "Spine"),
    ("chest", "Spine1"),
    ("neck", "Neck1"),
    ("head", "Head"),
    ("shoulder.l", "LeftShoulder"),
    ("upper_arm.l", "LeftArm"),
    ("forearm.l", "LeftForeArm"),
    ("hand.l", "LeftHand"),
    ("thumb.l", "LThumb"),
    ("fingers.l", "LeftHandIndex1"),
    ("shoulder.r", "RightShoulder"),
    ("upper_arm.r", "RightArm"),
    ("forearm.r", "RightForeArm"),
    ("hand.r", "RightHand"),
    ("thumb.r", "RThumb"),
    ("fingers.r", "RightHandIndex1"),
    ("thigh.l", "LeftUpLeg"),
    ("shin.l", "LeftLeg"),
    ("foot.l", "LeftFoot"),
    ("toe.l", "LeftToeBase"),
    ("thigh.r", "RightUpLeg"),
    ("shin.r", "RightLeg"),
    ("foot.r", "RightFoot"),
    ("toe.r", "RightToeBase"),
];
