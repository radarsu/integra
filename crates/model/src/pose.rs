//! Poses: a rotation per bone, turned into the skinning (a rigid transform per bone) the renderer needs.
//!
//! In the rest pose every bone's orientation is the identity and its joint is where the recipe
//! put it, so a pose is just "how much each joint turns", relative to its parent, plus where the
//! root is. Rotating `thigh.l` about +X by a positive angle swings that leg backwards (the model
//! faces +Z).

use crate::math::{Quat, Rigid, V3};
use crate::recipe::Skeleton;

#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// Per bone, its rotation relative to its parent, about its own joint.
    pub rotations: Vec<Quat>,
    /// Added to the root bone's joint (e.g. a bob while running), model space.
    pub root_offset: V3,
}

impl Pose {
    pub fn rest(skeleton: &Skeleton) -> Pose {
        Pose { rotations: vec![Quat::IDENTITY; skeleton.bones.len()], root_offset: V3::ZERO }
    }

    /// Rotate bone `name` by `q` on top of what it already has (no-op if the skeleton lacks it).
    pub fn turn(&mut self, skeleton: &Skeleton, name: &str, q: Quat) {
        if let Some(i) = skeleton.find(name) {
            self.rotations[i] = self.rotations[i] * q;
        }
    }

    /// Each bone's transform in model space.
    pub fn bone_transforms(&self, skeleton: &Skeleton) -> Vec<Rigid> {
        let mut world = Vec::with_capacity(skeleton.bones.len());
        self.bone_transforms_into(skeleton, &mut world);
        world
    }

    /// Each bone's transform in model space, into `world` (emptied first; kept from frame to
    /// frame, it allocates nothing).
    pub fn bone_transforms_into(&self, skeleton: &Skeleton, world: &mut Vec<Rigid>) {
        world.clear();
        // Most bones hang from the one before them: it is kept at hand, not read back.
        let mut last = Rigid::IDENTITY;
        for (i, bone) in skeleton.bones.iter().enumerate() {
            let rotation = self.rotations.get(i).copied().unwrap_or(Quat::IDENTITY);
            last = match bone.parent {
                Some(p) => (if p + 1 == i { last } else { world[p] })
                    .then(&Rigid::new(rotation, bone.at - skeleton.bones[p].at)),
                None => Rigid::new(rotation, bone.at + self.root_offset),
            };
            world.push(last);
        }
    }

    /// Skinning transforms (rest-pose model space → posed model space, per bone; see
    /// [`skinning`]) into `out`, by way of each bone's transform in `joints` (both emptied first,
    /// then left holding what was posed: kept from frame to frame, they allocate nothing).
    pub fn skinning_into(&self, skeleton: &Skeleton, joints: &mut Vec<Rigid>, out: &mut Vec<Rigid>) {
        self.bone_transforms_into(skeleton, joints);
        skinning_into(joints, skeleton, out);
    }

    /// Blend towards `other` by `t` (0: self, 1: other).
    pub fn blend(&self, other: &Pose, t: f32) -> Pose {
        Pose {
            rotations: self.rotations.iter().zip(&other.rotations).map(|(a, b)| a.slerp(*b, t)).collect(),
            root_offset: self.root_offset.lerp(other.root_offset, t),
        }
    }
}

/// The skinning transform of a bone posed at `joint` (model space) whose joint is at `rest` in the
/// rest pose: rest-pose model space → posed model space, `joint` after moving `rest` to the
/// origin. What the renderer uploads per bone (as rotation and translation) and what cloth, slung
/// gear and the CPU's skinning ([`crate::deform::skin_point`]) take. The joint's rotation is
/// normalized first (a joint composed down a chain, or blended, may be off unit length), and the
/// translation follows from it, so the transform is rigid and takes the bone's own joint exactly
/// where the pose puts it. Inlined: called out of line, each bone's result goes through memory and
/// is read back in pieces that miss store forwarding (≈3 ns a bone).
#[inline]
pub fn skinning(joint: &Rigid, rest: V3) -> Rigid {
    let q = joint.rotation;
    let square = q.dot(q);
    if !crate::math::normalizable(square.to_bits()) {
        // `Quat::normalize`'s rule: no rotation to keep.
        return Rigid::new(Quat::IDENTITY, joint.translation - rest);
    }
    // What rotating `rest` by the unit q/|q| adds to it is quadratic in q (`Quat::rotate`), so it is
    // worked out from q itself while the square root runs, then divided by |q|².
    let length = square.sqrt();
    let axis = V3::new(q.x, q.y, q.z);
    let t = axis.cross(rest) * 2.0;
    let turned = t * q.w + axis.cross(t);
    Rigid::new(
        Quat { x: q.x / length, y: q.y / length, z: q.z / length, w: q.w / length },
        joint.translation - (rest + turned / square),
    )
}

/// The skinning transforms of `skeleton`'s bones posed at `joints` (model space, one per bone; see
/// [`skinning`]) into `out` (emptied first).
pub fn skinning_into(joints: &[Rigid], skeleton: &Skeleton, out: &mut Vec<Rigid>) {
    out.clear();
    out.extend(joints.iter().zip(&skeleton.bones).map(|(joint, bone)| skinning(joint, bone.at)));
}

/// The poses of a range-of-motion sheet, by name: what deformation is checked against (shoulders,
/// elbows, wrists, hips, knees and twists near the ends of their mocap range).
pub const RANGE: [&str; 9] = ["rest", "arms down", "arms up", "guard", "arms back", "squat", "kick", "twist", "stance"];

/// Range-of-motion pose `i` of [`RANGE`] (wrapping) for any humanoid skeleton named like rig v2.
/// Directions are taken from the skeleton's own joints, so any rest pose (A or T) works; bones
/// it lacks are skipped.
pub fn range_of_motion(skeleton: &Skeleton, i: usize) -> Pose {
    use std::f32::consts::PI;
    let deg = |d: f32| d * PI / 180.0;
    let at = |name: &str| skeleton.find(name).map(|b| skeleton.bones[b].at);
    let dir = |a: &str, b: &str| match (at(a), at(b)) {
        (Some(a), Some(b)) if (b - a).length() > 1e-5 => (b - a).normalize(),
        _ => V3::new(0.0, -1.0, 0.0),
    };
    let mirror = |q: Quat| Quat { x: q.x, y: -q.y, z: -q.z, w: q.w };
    let mut world: Vec<(String, Quat)> = Vec::new();
    let mut root = V3::ZERO;
    // Both sides from the left one's world rotations (`.l` names), mirrored for `.r`.
    let sym = |world: &mut Vec<(String, Quat)>, name: &str, q: Quat| {
        world.push((format!("{name}.l"), q));
        world.push((format!("{name}.r"), mirror(q)));
    };
    let upper = dir("upper_arm.l", "forearm.l");
    let fore = dir("forearm.l", "hand.l");
    // Elbow and knee hinges in the rest pose: the forearm folds towards the front, the shin back.
    let elbow = |angle: f32| Quat::from_axis_angle(fore.cross(V3::Z).normalize(), deg(angle));
    let knee = |angle: f32| Quat::from_axis_angle(V3::X, deg(angle));
    let hip =
        |forward: f32, out: f32| Quat::from_axis_angle(V3::Z, deg(out)) * Quat::from_axis_angle(V3::X, -deg(forward));
    // The rotation pointing the left upper arm along `to` (model space).
    let arm = |to: V3| Quat::from_rotation_arc(upper, to);
    match i % RANGE.len() {
        0 => {}
        1 => {
            let a = arm(V3::new(0.2, -1.0, 0.03));
            sym(&mut world, "shoulder", a.scale(0.2));
            sym(&mut world, "upper_arm", a);
            sym(&mut world, "forearm", a * elbow(15.0));
            sym(&mut world, "hand", a * elbow(15.0));
        }
        2 => {
            let a = arm(V3::new(0.3, 1.0, 0.15));
            sym(&mut world, "shoulder", Quat::from_axis_angle(V3::Z, deg(25.0)));
            sym(&mut world, "upper_arm", a);
            sym(&mut world, "forearm", a * elbow(20.0));
            sym(&mut world, "hand", a * elbow(20.0));
        }
        3 => {
            let a = arm(V3::new(0.3, -0.25, 1.0));
            let f = a * elbow(125.0) * Quat::from_axis_angle(fore, deg(-60.0));
            sym(&mut world, "shoulder", a.scale(0.15));
            sym(&mut world, "upper_arm", a);
            sym(&mut world, "forearm", f);
            sym(&mut world, "hand", f);
            sym(&mut world, "fingers", f * Quat::from_axis_angle(fore.cross(V3::Z).normalize(), deg(80.0)));
        }
        4 => {
            let a = arm(V3::new(0.25, -0.75, -0.65));
            let f = a * Quat::from_axis_angle(fore, deg(80.0));
            sym(&mut world, "shoulder", a.scale(0.2));
            sym(&mut world, "upper_arm", a);
            sym(&mut world, "forearm", f);
            sym(&mut world, "hand", f);
        }
        5 => {
            let lean = Quat::from_axis_angle(V3::X, deg(35.0));
            world.push(("hips".into(), lean));
            world.push(("spine".into(), lean));
            world.push(("chest".into(), lean.scale(0.8)));
            world.push(("neck".into(), Quat::IDENTITY));
            let t = hip(110.0, 18.0);
            sym(&mut world, "thigh", t);
            sym(&mut world, "shin", t * knee(125.0));
            sym(&mut world, "foot", Quat::from_axis_angle(V3::Z, deg(8.0)));
            let a = arm(V3::new(0.15, -0.3, 1.0));
            sym(&mut world, "upper_arm", a);
            root = V3::new(0.0, -0.42, 0.0);
        }
        6 => {
            // A high front kick: the left leg straight up to the front, the right planted.
            world.push(("hips".into(), Quat::from_axis_angle(V3::X, deg(-15.0))));
            world.push(("spine".into(), Quat::IDENTITY));
            let t = hip(95.0, 5.0);
            world.push(("thigh.l".into(), t));
            world.push(("shin.l".into(), t * knee(10.0)));
            world.push(("foot.l".into(), t * Quat::from_axis_angle(V3::X, deg(30.0))));
            world.push(("thigh.r".into(), mirror(hip(-15.0, 3.0))));
            world.push(("shin.r".into(), mirror(hip(-15.0, 3.0)) * knee(25.0)));
            world.push(("foot.r".into(), Quat::IDENTITY));
            let a = arm(V3::new(0.6, -0.5, 0.4));
            sym(&mut world, "upper_arm", a);
            sym(&mut world, "forearm", a * elbow(90.0));
        }
        7 => {
            // Twists: the chest turned on the hips, the arms twisted along themselves, wrists bent.
            world.push(("spine".into(), Quat::from_axis_angle(V3::Y, deg(20.0))));
            world.push(("chest".into(), Quat::from_axis_angle(V3::Y, deg(45.0))));
            world.push(("neck".into(), Quat::from_axis_angle(V3::Y, deg(20.0))));
            let a = arm(V3::new(0.5, -0.6, 0.6)) * Quat::from_axis_angle(upper, deg(50.0));
            let f = a * elbow(45.0) * Quat::from_axis_angle(fore, deg(-85.0));
            world.push(("upper_arm.l".into(), a));
            world.push(("forearm.l".into(), f));
            world.push(("hand.l".into(), f * Quat::from_axis_angle(V3::Z, deg(-60.0))));
            let b = mirror(arm(V3::new(0.5, -0.6, -0.4)) * Quat::from_axis_angle(upper, deg(-50.0)));
            let g = b * mirror(Quat::from_axis_angle(fore, deg(85.0)));
            world.push(("upper_arm.r".into(), b));
            world.push(("forearm.r".into(), g));
            world.push(("hand.r".into(), g * mirror(Quat::from_axis_angle(V3::Z, deg(50.0)))));
        }
        _ => {
            // A wide horse stance: hips abducted, knees bent out over the feet.
            let t = hip(30.0, 40.0);
            sym(&mut world, "thigh", t);
            sym(&mut world, "shin", t * knee(70.0));
            sym(&mut world, "foot", Quat::IDENTITY);
            let a = arm(V3::new(1.0, 0.05, 0.1));
            sym(&mut world, "shoulder", Quat::from_axis_angle(V3::Z, deg(8.0)));
            sym(&mut world, "upper_arm", a);
            sym(&mut world, "forearm", a * elbow(10.0));
            root = V3::new(0.0, -0.22, 0.0);
        }
    }
    Pose::from_model_space(skeleton, &world, root)
}

impl Pose {
    /// A pose from model-space bone rotations by name; a bone not named keeps its parent's (the
    /// last of a name wins).
    pub fn from_model_space(skeleton: &Skeleton, world: &[(String, Quat)], root_offset: V3) -> Pose {
        let named = |name: &str| world.iter().rev().find(|(n, _)| n == name).map(|(_, q)| *q);
        let model: Vec<Option<Quat>> = skeleton.bones.iter().map(|b| named(&b.name)).collect();
        let parents: Vec<Option<usize>> = skeleton.bones.iter().map(|b| b.parent).collect();
        let mut pose = Pose::rest(skeleton);
        pose.set_model_space(&parents, &model, &mut Vec::new());
        pose.root_offset = root_offset;
        pose
    }

    /// Set each bone's rotation (relative to its parent, normalized) from model-space rotations
    /// by bone index: `model[i]`, or where that is `None` its parent's (the identity for a root),
    /// `parents[i]` being bone `i`'s parent (parents before their children). A root's rotation is
    /// its model-space one as given. `world` is scratch (left holding each bone's model-space
    /// rotation; kept from frame to frame, it allocates nothing).
    pub fn set_model_space(&mut self, parents: &[Option<usize>], model: &[Option<Quat>], world: &mut Vec<Quat>) {
        world.clear();
        for (i, parent) in parents.iter().enumerate() {
            let parent = parent.map(|p| world[p]);
            let own = model[i].unwrap_or(parent.unwrap_or(Quat::IDENTITY));
            world.push(own);
            self.rotations[i] = match parent {
                Some(parent) => (parent.conjugate() * own).normalize(),
                None => own,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Pose, skinning, skinning_into};
    use crate::math::{Quat, Rigid, V3};
    use crate::recipe::{Bone, Skeleton};

    /// A chain of bones bent a little at every joint, as deep as an arm's end: composed rotations
    /// drift off unit length, and the skinning keeps them unit.
    #[test]
    fn skinning_takes_rest_to_posed_with_unit_rotations() {
        let bones = 32usize;
        let skeleton = Skeleton {
            bones: (0..bones)
                .map(|i| Bone {
                    name: format!("b{i}"),
                    parent: i.checked_sub(1),
                    at: V3::new(0.1 * i as f32, 1.0 + 0.05 * i as f32, -0.02 * i as f32),
                })
                .collect(),
        };
        let mut pose = Pose::rest(&skeleton);
        for (i, r) in pose.rotations.iter_mut().enumerate() {
            *r = Quat::from_euler(0.11 + 0.01 * i as f32, -0.07, 0.05);
        }
        pose.root_offset = V3::new(0.3, -0.2, 1.5);
        let (mut joints, mut out) = (Vec::new(), Vec::new());
        pose.skinning_into(&skeleton, &mut joints, &mut out);
        assert_eq!(out.len(), bones);
        let mut again = Vec::new();
        skinning_into(&joints, &skeleton, &mut again);
        assert_eq!(again, out);
        let drift = joints.iter().map(|j| (j.rotation.dot(j.rotation) - 1.0).abs()).fold(0.0, f32::max);
        assert!(drift > 0.0, "the chain should drift for this test to mean anything");
        for ((s, joint), bone) in out.iter().zip(&joints).zip(&skeleton.bones) {
            assert!((s.rotation.dot(s.rotation) - 1.0).abs() < 4e-7, "{s:?}");
            // The bone's own joint goes to where the pose holds it, and every rest point moves
            // with the joint (the old matrix path, applied as a matrix, agrees).
            let at = (s.apply(bone.at) - joint.translation).abs().max_element();
            assert!(at < 1e-6, "{at:e}");
            let m = joint.then(&Rigid::new(Quat::IDENTITY, -bone.at)).to_cols();
            for p in [V3::ZERO, V3::X, V3::new(-0.4, 2.0, 0.7)] {
                let by_matrix = V3::new(
                    m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
                    m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
                    m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
                );
                let off = (s.apply(p) - by_matrix).abs().max_element();
                assert!(off < 1e-5, "{p:?}: {off:e}");
            }
        }
        // A joint well off unit length (blended, say) still takes its own joint where it is posed.
        let long = Rigid::new(Quat { x: 0.3, y: -0.2, z: 0.1, w: 1.1 }, V3::new(1.0, 2.0, 3.0));
        let rest = V3::new(0.4, 1.2, -0.3);
        let s = skinning(&long, rest);
        assert!((s.apply(rest) - long.translation).abs().max_element() < 1e-6);
        assert!((s.rotation.dot(s.rotation) - 1.0).abs() < 4e-7);
    }
}
