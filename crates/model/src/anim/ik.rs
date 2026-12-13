//! Two-bone inverse kinematics (a thigh and shin reaching a foot target, an arm reaching a hand
//! target), analytic: the chain keeps bending in the plane it already bends in.

use crate::math::{Quat, V3};

/// Of a chain's full reach, where reaching eases off ([`two_bone`]).
pub const SOFT_REACH: f32 = 0.97;

/// Model-space rotations to apply (pre-multiply) to the upper and lower bone's model-space
/// rotations so the chain `a` (root joint) → `b` (middle) → `c` (end) reaches `target`, bending
/// towards `pole` (used when the chain is straight). Out-of-reach targets are reached towards.
///
/// Reaching is soft: past [`SOFT_REACH`] of the chain's length (or past how far it already
/// reaches, if further) the end closes on its target ever more slowly, and the chain only
/// straightens fully at infinity. Near full stretch the
/// middle joint swings a long way for a little change in distance (a tenth of a metre for a
/// percent), so a hard limit makes a straight leg's knee pop out the moment its foot comes in.
pub fn two_bone(a: V3, b: V3, c: V3, target: V3, pole: V3) -> (Quat, Quat) {
    let eps = 1e-5;
    let (lab, lcb) = ((b - a).length(), (c - b).length());
    if lab < eps || lcb < eps {
        return (Quat::IDENTITY, Quat::IDENTITY);
    }
    let (reach, distance) = (lab + lcb, (target - a).length());
    // Never softer than the chain already is: a target it reaches as posed is reached exactly.
    let soft = (reach * SOFT_REACH).max((c - a).length().min(reach * 0.999));
    let lat = if distance > soft {
        soft + (reach - soft) * (1.0 - (-(distance - soft) / (reach - soft)).exp())
    } else {
        distance
    };
    let lat = lat.clamp(eps.max((lab - lcb).abs()), reach * 0.9999);
    let angle = |x: V3, y: V3| x.normalize().dot(y.normalize()).clamp(-1.0, 1.0).acos();
    let ac_ab_0 = angle(c - a, b - a);
    let ba_bc_0 = angle(a - b, c - b);
    let ac_at_0 = angle(c - a, target - a);
    let ac_ab_1 = ((lcb * lcb - lab * lab - lat * lat) / (-2.0 * lab * lat)).clamp(-1.0, 1.0).acos();
    let ba_bc_1 = ((lat * lat - lab * lab - lcb * lcb) / (-2.0 * lab * lcb)).clamp(-1.0, 1.0).acos();
    // The bend plane: where the middle joint sits off the root-end line, or the pole if straight.
    let ac = (c - a).normalize();
    let off = (b - a) - ac * (b - a).dot(ac);
    let bend = if off.length() > 1e-4 * lab { off } else { pole - ac * pole.dot(ac) };
    let axis0 = ac.cross(bend).normalize();
    let axis1 = ac.cross(target - a);
    let r0 = Quat::from_axis_angle(axis0, ac_ab_1 - ac_ab_0);
    let r1 = Quat::from_axis_angle(axis0, ba_bc_1 - ba_bc_0);
    let r2 = if axis1.length() > 1e-7 { Quat::from_axis_angle(axis1.normalize(), ac_at_0) } else { Quat::IDENTITY };
    (r2 * r0, r2 * r0 * r1)
}

/// Two-bone IK by joint positions: from `root`, bones `upper` and `lower` long, reaching for
/// `target` with the middle joint bent towards `pole`. The middle joint and the end (on the way
/// to `target`, kept a hair short of full stretch and of folding shut), for a caller that turns
/// its own bones to them (a planar leg, a limb of blocks). A target on the root reaches
/// straight down; a pole along the reach bends towards +X across it, else +Z.
pub fn two_bone_joints(root: V3, target: V3, upper: f32, lower: f32, pole: V3) -> (V3, V3) {
    let to = target - root;
    let length = to.length();
    let dir = if length > 1e-5 { to * (1.0 / length) } else { V3::new(0.0, -1.0, 0.0) };
    let d = length.clamp((upper - lower).abs() + 1e-3, (upper + lower) * 0.999);
    let end = root + dir * d;
    let cos = ((upper * upper + d * d - lower * lower) / (2.0 * upper * d)).clamp(-1.0, 1.0);
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let mut side = pole - dir * pole.dot(dir);
    if side.length() < 1e-4 {
        side = dir.cross(V3::X);
        if side.length() < 1e-4 {
            side = dir.cross(V3::Z);
        }
    }
    let side = side.normalize();
    (root + dir * (upper * cos) + side * (upper * sin), end)
}
