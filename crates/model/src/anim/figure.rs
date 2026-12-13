//! A humanoid figure driven through the locomotion stack: what every caller that walks a
//! humanoid about did for itself (a player's figure, a monster drawn as a character), once.
//!
//! - **Facing** ([`Figure::turn`]): the [`Heading`] turned towards a target with momentum, and how
//!   fast it turned (what the gait leans by).
//! - **Going any way while facing one** ([`Figure::advance`]): a gait's cycles play forwards
//!   only, so a figure that faces one way and goes another (keeping range from a quarry, strafing
//!   round an aim) turns its hips up to [`StrafeStyle::twist`] into the way it goes while its trunk
//!   turns the rest of the way back (`counter`); going backwards (further round than
//!   [`StrafeStyle::back_from`], until back under [`StrafeStyle::forward_from`]) it backpedals:
//!   the cycle played in reverse with its feet carried forwards under it. The turn eases in and out
//!   ([`StrafeStyle::rate`]); standing, lying or not free to (`Going::strafe`), it turns back.
//! - **Posing** ([`Figure::pose_into`]): the gait with its actions and foot IK, the trunk turned
//!   back onto the face (and by any extra yaw the caller asks: an aim).
//! - **Footfalls** ([`Figure::struck`]): which feet struck in the last advance, either way round.
//!
//! The model is placed at [`Figure::yaw`]: the hips' facing. Hit reactions and secondary motion
//! ([`super::Reaction`], [`super::Secondary`]) go over the pose as before.

use integra_math::ease::approach;
use serde::{Deserialize, Serialize};

use super::action::{ActionLayer, ActionSet};
use super::humanoid::{Rig, bone};
use super::locomotion::{Gait, GaitStyle, Heading, Motion, Moveset};
use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;

/// How a figure goes a way other than the way it faces (`strafe` in a [`GaitStyle`]; every field
/// has a default).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StrafeStyle {
    /// The furthest its hips turn from its face into the way it goes (radians; 0: never).
    pub twist: f32,
    /// Going further round than this from its face (radians) it backpedals; back under
    /// `forward_from`, it goes forwards again.
    pub back_from: f32,
    pub forward_from: f32,
    /// How fast the hips' turn closes on where it is going (per second).
    pub rate: f32,
    /// Slower than this (m/s) it stands: no turn.
    pub standing: f32,
    /// How the trunk's turn back onto the face is shared out: spine, chest, neck.
    pub counter: [f32; 3],
}

impl Default for StrafeStyle {
    fn default() -> StrafeStyle {
        StrafeStyle {
            twist: 1.05,
            back_from: 1.92,
            forward_from: 1.66,
            rate: 7.0,
            standing: 0.35,
            counter: [0.35, 0.45, 0.2],
        }
    }
}

/// How a figure goes this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Going {
    /// Ground velocity in the world (x, z), m/s.
    pub velocity: [f32; 2],
    pub vertical_speed: f32,
    pub grounded: bool,
    /// Height of its feet where it is drawn (any datum).
    pub height: f32,
    /// Where it looks relative to its face: yaw (positive: left) and pitch (positive: up).
    pub look: [f32; 2],
    /// Whether it may go a way other than it faces (not lying, not turned on a turntable).
    pub strafe: bool,
}

/// One figure's facing, gait and strafe.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub heading: Heading,
    pub gait: Gait,
    /// The hips' turn from the face (radians), and whether it backpedals.
    pub twist: f32,
    pub backwards: bool,
    /// The gait's phase before the last advance, and whether that advance was on the ground.
    before: f32,
    footing: bool,
}

/// The ground velocity `v` (world x, z) in a frame facing `yaw`: x towards its left, z ahead.
pub fn in_frame(v: [f32; 2], yaw: f32) -> [f32; 2] {
    let (sin, cos) = yaw.sin_cos();
    [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos]
}

fn wrap(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    let a = (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI;
    if a <= -std::f32::consts::PI { a + t } else { a }
}

/// Whether going from phase `before` on to `after` passed `mark`.
pub fn crossed(before: f32, after: f32, mark: f32) -> bool {
    let moved = (after - before).rem_euclid(1.0);
    let to = (mark - before).rem_euclid(1.0);
    to > 0.0 && to <= moved
}

impl Figure {
    pub fn new(yaw: f32) -> Figure {
        Figure {
            heading: Heading::new(yaw),
            gait: Gait::default(),
            twist: 0.0,
            backwards: false,
            before: 0.0,
            footing: false,
        }
    }

    /// Turn its face towards `target` (radians about +Y; none: keep it), `agility` as fast as on
    /// its feet: how fast it turned (radians a second).
    pub fn turn(&mut self, dt: f32, target: Option<f32>, style: &GaitStyle, agility: f32) -> f32 {
        let before = self.heading.yaw;
        self.heading.update(dt, target, style, agility);
        if dt > 0.0 { wrap(self.heading.yaw - before) / dt } else { 0.0 }
    }

    /// Face `yaw` at once, without turning itself (a turntable).
    pub fn face(&mut self, yaw: f32) {
        self.heading = Heading::new(yaw);
    }

    /// Where its model faces: its hips'.
    pub fn yaw(&self) -> f32 {
        self.heading.yaw + self.twist
    }

    /// Advance its gait by `dt` going as `going` (turning at `turn_rate`: [`Figure::turn`]'s).
    pub fn advance(&mut self, dt: f32, going: &Going, turn_rate: f32, rig: &Rig, moveset: &Moveset) {
        let style = &moveset.style.strafe;
        let face = self.heading.yaw;
        let local = in_frame(going.velocity, face);
        let speed = (local[0] * local[0] + local[1] * local[1]).sqrt();
        let way = local[0].atan2(local[1]);
        let goal = if speed < style.standing || !going.strafe || style.twist <= 0.0 {
            self.backwards = false;
            0.0
        } else {
            self.backwards = if self.backwards { way.abs() > style.forward_from } else { way.abs() > style.back_from };
            let toward = if self.backwards { wrap(way - std::f32::consts::PI) } else { way };
            toward.clamp(-style.twist, style.twist)
        };
        self.twist += (goal - self.twist) * approach(dt, style.rate.recip());
        let motion = Motion {
            speed,
            velocity: in_frame(going.velocity, face + self.twist),
            vertical_speed: going.vertical_speed,
            grounded: going.grounded,
            turn_rate,
            height: going.height,
            look: going.look,
        };
        let before = self.gait.phase;
        self.gait.update(dt, motion, rig, moveset);
        if self.backwards {
            // The cycle played in reverse: a stride back.
            let moved = wrap((self.gait.phase - before) * std::f32::consts::TAU) / std::f32::consts::TAU;
            self.gait.phase = (before - moved).rem_euclid(1.0);
        }
        self.before = before;
        self.footing = going.grounded && self.gait.air < 0.5 && self.gait.speed > 0.3;
    }

    /// Which feet (left, right) struck the ground in the last advance: its cycle passing a strike
    /// (the left's at 0, the right's at a half), either way round, on the ground and moving.
    pub fn struck(&self) -> [bool; 2] {
        if !self.footing {
            return [false, false];
        }
        let (from, to) = if self.backwards { (self.gait.phase, self.before) } else { (self.before, self.gait.phase) };
        [crossed(from, to, 0.0), crossed(from, to, 0.5)]
    }

    /// Pose it into `pose` (its gait, `actions` over it, feet on `ground`), its trunk turned back
    /// onto its face, and `yaw` further (radians: an aim); `joints` is left holding every bone's
    /// transform as posed.
    #[allow(clippy::too_many_arguments)]
    pub fn pose_into(
        &mut self,
        rig: &Rig,
        moveset: &Moveset,
        actions: Option<(&ActionLayer, &ActionSet)>,
        ground: &dyn Fn(f32, f32) -> f32,
        yaw: f32,
        pose: &mut Pose,
        scratch: &mut Vec<Rigid>,
        joints: &mut Vec<Rigid>,
    ) {
        self.gait.pose_actions_into(rig, moveset, actions, ground, pose, scratch);
        let turn = -self.twist + yaw;
        rig.transforms(&pose.rotations, pose.root_offset, joints);
        if turn.abs() > 1e-5 {
            let shares = moveset.style.strafe.counter;
            trunk(
                rig,
                pose,
                joints,
                V3::Y,
                turn,
                &[(bone::SPINE, shares[0]), (bone::CHEST, shares[1]), (bone::NECK, shares[2])],
            );
            rig.transforms(&pose.rotations, pose.root_offset, joints);
        }
    }
}

/// Turn the trunk's bones of `pose` about model-space `axis` by `angle`, each its share
/// (`(canonical bone, share)`, root first), each about its own joint; `joints` holds every bone's
/// transform as posed before (left stale: pose them again after).
pub fn trunk(rig: &Rig, pose: &mut Pose, joints: &[Rigid], axis: V3, angle: f32, shares: &[(usize, f32)]) {
    for &(canonical, share) in shares {
        let Some(b) = rig.bones[canonical] else { continue };
        let parent = rig.parents[b].and_then(|p| joints.get(p)).map_or(Quat::IDENTITY, |j| j.rotation);
        let local = parent.conjugate().rotate(axis);
        pose.rotations[b] = Quat::from_axis_angle(local, angle * share) * pose.rotations[b];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn velocities_turn_into_a_facing_frame() {
        // Facing +X (yaw a quarter turn left), going +X is straight ahead.
        let v = in_frame([1.0, 0.0], std::f32::consts::FRAC_PI_2);
        assert!((v[0]).abs() < 1e-6 && (v[1] - 1.0).abs() < 1e-6, "{v:?}");
    }

    /// A 1.75 m humanoid rig (its arms out level).
    fn rig() -> Rig {
        use crate::anim::humanoid::{BONE_COUNT, BONES, PARENTS};
        use crate::recipe::{Bone, Skeleton};
        let bones = (0..BONE_COUNT)
            .map(|i| {
                let side = if BONES[i].ends_with(".r") { -1.0 } else { 1.0 };
                let at = match BONES[i].trim_end_matches(".l").trim_end_matches(".r") {
                    "hips" => [0.0, 1.0, 0.0],
                    "spine" => [0.0, 1.12, 0.0],
                    "chest" => [0.0, 1.3, 0.0],
                    "neck" => [0.0, 1.5, 0.0],
                    "head" => [0.0, 1.6, 0.0],
                    "shoulder" => [side * 0.04, 1.45, 0.0],
                    "upper_arm" => [side * 0.18, 1.45, 0.0],
                    "forearm" => [side * 0.46, 1.45, 0.0],
                    "hand" => [side * 0.72, 1.45, 0.0],
                    "thumb" => [side * 0.76, 1.44, 0.04],
                    "fingers" => [side * 0.8, 1.45, 0.0],
                    "thigh" => [side * 0.1, 0.95, 0.0],
                    "shin" => [side * 0.1, 0.52, 0.0],
                    "foot" => [side * 0.1, 0.08, 0.0],
                    _ => [side * 0.1, 0.02, 0.12],
                };
                Bone { name: BONES[i].to_string(), parent: PARENTS[i], at: at.into() }
            })
            .collect();
        Rig::bind(&Skeleton { bones })
    }

    fn going(velocity: [f32; 2]) -> Going {
        Going { velocity, grounded: true, strafe: true, ..Going::default() }
    }

    #[test]
    fn going_sideways_turns_the_hips_into_it_and_backwards_backpedals() {
        let rig = rig();
        let moveset = Moveset::with_clips(GaitStyle::default(), |name| Err(format!("no clip {name}"))).unwrap();
        let mut figure = Figure::new(0.0);
        let dt = 1.0 / 60.0;
        // Facing +Z, going to its left (+X): the hips turn left, as far as they turn.
        for _ in 0..120 {
            figure.advance(dt, &going([2.0, 0.0]), 0.0, &rig, &moveset);
        }
        let style = StrafeStyle::default();
        assert!((figure.twist - style.twist).abs() < 1e-3 && !figure.backwards, "{}", figure.twist);
        assert!((figure.yaw() - style.twist).abs() < 1e-3, "the model faces its hips");
        // Going straight back: it backpedals, its hips square again.
        for _ in 0..120 {
            figure.advance(dt, &going([0.0, -2.0]), 0.0, &rig, &moveset);
        }
        assert!(figure.backwards && figure.twist.abs() < 1e-2, "{} {}", figure.backwards, figure.twist);
        // Not free to (lying): no turn.
        let mut lying = going([2.0, 0.0]);
        lying.strafe = false;
        for _ in 0..120 {
            figure.advance(dt, &lying, 0.0, &rig, &moveset);
        }
        assert!(figure.twist.abs() < 1e-3 && !figure.backwards);
    }

    #[test]
    fn strikes_are_crossed_either_way_round() {
        assert!(crossed(0.9, 0.1, 0.0));
        assert!(!crossed(0.1, 0.4, 0.5));
        assert!(crossed(0.4, 0.6, 0.5));
    }
}
