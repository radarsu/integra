//! Secondary motion: the inertia of being carried through the world, laid over a finished pose.
//!
//! A game's rules move a figure as a whole (a dash, a dodge, a knock-back, a hard stop, a snap
//! turn, a jump and its landing) and the model is drawn in that moving, turning frame. A body
//! carried in an accelerating frame lags it: the arms swing back as a dash starts and forward as
//! it stops, arms held out drop on a landing, the chest and head trail a snap turn and catch up.
//! No clip can know any of this, so it is made here, small and springy.
//!
//! **What it does not react to** is the pose's own motion: an authored clip has its
//! follow-through baked in and a captured one was performed with it. This layer reads only how
//! the figure as a whole moves ([`Secondary::update`]: its velocity in its own frame and its yaw
//! rate, which it differentiates itself), and the finished pose only for which way each bone
//! points.
//!
//! **How.** The figure's acceleration is found from one update's velocity to the next's (the
//! earlier one turned into the later one's frame first, so turning on the spot while carried
//! steadily along is no acceleration, and running a circle is the centripetal one it is),
//! low-passed ([`SecondarySpec::cutoff`]: other players' velocities arrive in steps) and held
//! within [`SecondarySpec::max_acceleration`]; the yaw acceleration likewise. Each joint group
//! (spine, chest, neck, head, clavicles, upper arms, forearms, hands) then carries a damped
//! spring that *follows* that acceleration: its state is the acceleration as the group feels it,
//! late and overshooting once (the group's own second-order response, [`Joint::frequency`] and
//! [`Joint::damping`]), and the same for the yaw acceleration. Keeping the response as an
//! acceleration, not as an angle, is what lets one spring serve bones pointing any way:
//! [`Secondary::apply`] turns it into each bone's rotation from the bone's direction in the pose
//! at hand. A bone is a rod pivoting at its joint, so the acceleration `a` it feels turns it about
//! `dir × −a` by [`Joint::lag`] radians per m/s²: a hanging arm swings back on a forward start,
//! an arm held out sideways drops on a landing, an arm pointing along the acceleration is left
//! alone. A yaw acceleration turns each group about the vertical against the turn
//! ([`Joint::turn`]), and reaches the arms as what it is at their joints too, a shove along the
//! circle they are swung round (a hanging arm cannot show a turn about its own length; it shows
//! this). Each bone's turn is bent smoothly into [`Joint::max`], which it never exceeds.
//!
//! **What it leaves alone.** The hips, the legs and the feet, always: planted feet stay planted.
//! Arms an action owns ([`Secondary::apply`]'s `keep`). And both arms while the hands are
//! together ([`SecondarySpec::grip`]): a weapon held in both fists is placed there by the clip,
//! and arms swinging each their own way would tear the grip apart, so they ride the chest's sway
//! instead.
//!
//! Per figure: [`Secondary::update`] each time it is posed, [`Secondary::apply`] after the pose is
//! made (after [`Gait::pose_actions_into`]), before a [`Reaction`](super::Reaction) and skinning;
//! [`Secondary::reset`] when it is placed anew. At rest it costs nothing; nothing allocates. The
//! tuning ([`SecondarySpec`]) is data a game keeps in JSON.
//!
//! **Model space** is the rig's: +Y up, the figure facing +Z, its left side at +X (see
//! [`humanoid`](super::humanoid)).
//!
//! [`Gait::pose_actions_into`]: super::Gait::pose_actions_into

use integra_math::ease::approach;
use serde::{Deserialize, Serialize};

use super::humanoid::{CHAIN, Rig, bone};
use crate::math::{Quat, V3};
use crate::pose::Pose;

/// Joint groups, each with its own springs.
const SPINE: usize = 0;
const CHEST: usize = 1;
const NECK: usize = 2;
const HEAD: usize = 3;
const CLAVICLES: usize = 4;
const UPPER_ARMS: usize = 5;
const FOREARMS: usize = 6;
const HANDS: usize = 7;
const GROUPS: usize = 8;

/// The canonical bones it turns and their groups, parents before children. Never the hips, the
/// legs or the feet.
const SPRUNG: [(usize, usize); 12] = [
    (bone::SPINE, SPINE),
    (bone::CHEST, CHEST),
    (bone::NECK, NECK),
    (bone::HEAD, HEAD),
    (bone::SHOULDER_L, CLAVICLES),
    (bone::UPPER_ARM_L, UPPER_ARMS),
    (bone::FOREARM_L, FOREARMS),
    (bone::HAND_L, HANDS),
    (bone::SHOULDER_R, CLAVICLES),
    (bone::UPPER_ARM_R, UPPER_ARMS),
    (bone::FOREARM_R, FOREARMS),
    (bone::HAND_R, HANDS),
];

/// The longest a frame may be stepped by, seconds (a stalled frame is not a long one).
const LONGEST_STEP: f32 = 0.25;
/// Each update is integrated in substeps no longer than this, seconds.
const SUBSTEP: f32 = 1.0 / 240.0;
/// At rest: every acceleration it holds below this (m/s²: a thousandth of a radian or so at the
/// loosest joint) and changing slower than [`SETTLED_JERK`].
const SETTLED_ACCELERATION: f32 = 0.1;
/// Metres per second cubed.
const SETTLED_JERK: f32 = 3.0;
/// At rest: every yaw acceleration it holds below this (rad/s²) and changing slower than
/// [`SETTLED_TURN_JERK`].
const SETTLED_TURN: f32 = 0.3;
/// Radians per second cubed.
const SETTLED_TURN_JERK: f32 = 9.0;

/// One joint group's spring and how far it lets its bones swing.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    /// How fast the group follows the figure's acceleration and swings back: its spring's natural
    /// frequency, oscillations per second. Lower is heavier, later.
    pub frequency: f32,
    /// The spring's damping ratio: 1 comes back without overshooting, below 1 swings past rest
    /// once or more, above 1 creeps back.
    pub damping: f32,
    /// How far a bone square to an acceleration swings while it lasts, radians per m/s² (a brief
    /// shove swings it less, by how brief against `frequency`).
    pub lag: f32,
    /// How far the group turns about the vertical against a yaw acceleration while it lasts,
    /// radians per rad/s².
    pub turn: f32,
    /// The most a bone of the group turns from where its pose has it, radians, however hard the
    /// figure is shoved.
    pub max: f32,
}

impl Joint {
    /// The spring's stiffness (per second squared) and damping coefficient (per second).
    fn spring(&self) -> (f32, f32) {
        let omega = std::f32::consts::TAU * self.frequency.max(0.01);
        (omega * omega, 2.0 * self.damping.max(0.0) * omega)
    }
}

/// A [`Joint`] as data names it: only what it tunes, the rest its group's default.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct JointData {
    frequency: Option<f32>,
    damping: Option<f32>,
    lag: Option<f32>,
    turn: Option<f32>,
    max: Option<f32>,
}

impl JointData {
    fn over(self, joint: Joint) -> Joint {
        Joint {
            frequency: self.frequency.unwrap_or(joint.frequency),
            damping: self.damping.unwrap_or(joint.damping),
            lag: self.lag.unwrap_or(joint.lag),
            turn: self.turn.unwrap_or(joint.turn),
            max: self.max.unwrap_or(joint.max),
        }
    }
}

/// How loosely a body is carried: how its acceleration is read, and each joint group's spring.
/// Every field has a default, each field of a group too (`{ "upper_arms": { "lag": 0.008 } }`
/// keeps the upper arms' other defaults), so data names only what it tunes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(from = "SpecData")]
pub struct SecondarySpec {
    /// The figure's acceleration is low-passed at this many oscillations per second before
    /// anything follows it: velocities that arrive in steps (the network's, a rule setting a
    /// speed at once) become shoves a few hundredths of a second long.
    pub cutoff: f32,
    /// The hardest acceleration anything follows, m/s²: a harder one counts as this.
    pub max_acceleration: f32,
    /// The hardest yaw acceleration anything follows, rad/s².
    pub max_turn_acceleration: f32,
    /// A velocity changing by more than this between two updates (m/s) is the figure being
    /// placed anew (a teleport, a respawn), not shoved: nothing follows it.
    pub max_jump: f32,
    /// The same for the yaw rate, rad/s.
    pub max_turn_jump: f32,
    /// How much of the vertical acceleration (a jump, a landing, a step up) is followed, against
    /// the horizontal.
    pub vertical: f32,
    /// With the wrists closer than this (metres) the hands hold one thing: the arms get no swing
    /// of their own and ride the chest's.
    pub grip: f32,
    /// The arms' swing comes back over this much more distance between the wrists, metres.
    pub grip_band: f32,
    pub spine: Joint,
    pub chest: Joint,
    pub neck: Joint,
    pub head: Joint,
    /// Both clavicles (`shoulder.l`, `shoulder.r`).
    pub clavicles: Joint,
    /// Both upper arms: with the forearms, most of what shows.
    pub upper_arms: Joint,
    pub forearms: Joint,
    pub hands: Joint,
}

impl Default for SecondarySpec {
    fn default() -> SecondarySpec {
        // The torso and head sway little (people steady their heads, and `Gait` already leans the
        // whole body into an acceleration) and quickly; the arms hang loose, each part of them a
        // little later than the one above.
        let joint = |frequency, damping, lag, turn, max| Joint { frequency, damping, lag, turn, max };
        SecondarySpec {
            cutoff: 10.0,
            max_acceleration: 60.0,
            max_turn_acceleration: 80.0,
            max_jump: 60.0,
            max_turn_jump: 40.0,
            vertical: 0.6,
            grip: 0.14,
            grip_band: 0.08,
            spine: joint(5.0, 0.65, 0.0003, 0.0004, 0.06),
            chest: joint(4.5, 0.65, 0.0005, 0.0008, 0.08),
            neck: joint(5.5, 0.65, 0.0005, 0.0006, 0.08),
            head: joint(5.0, 0.6, 0.0006, 0.001, 0.1),
            clavicles: joint(4.5, 0.6, 0.001, 0.0, 0.12),
            upper_arms: joint(3.2, 0.5, 0.0065, 0.001, 0.45),
            forearms: joint(2.8, 0.5, 0.003, 0.0008, 0.4),
            hands: joint(3.5, 0.55, 0.002, 0.0005, 0.3),
        }
    }
}

impl SecondarySpec {
    fn joints(&self) -> [Joint; GROUPS] {
        [self.spine, self.chest, self.neck, self.head, self.clavicles, self.upper_arms, self.forearms, self.hands]
    }
}

/// A [`SecondarySpec`] as data names it.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SpecData {
    cutoff: Option<f32>,
    max_acceleration: Option<f32>,
    max_turn_acceleration: Option<f32>,
    max_jump: Option<f32>,
    max_turn_jump: Option<f32>,
    vertical: Option<f32>,
    grip: Option<f32>,
    grip_band: Option<f32>,
    spine: JointData,
    chest: JointData,
    neck: JointData,
    head: JointData,
    clavicles: JointData,
    upper_arms: JointData,
    forearms: JointData,
    hands: JointData,
}

impl From<SpecData> for SecondarySpec {
    fn from(data: SpecData) -> SecondarySpec {
        let spec = SecondarySpec::default();
        SecondarySpec {
            cutoff: data.cutoff.unwrap_or(spec.cutoff),
            max_acceleration: data.max_acceleration.unwrap_or(spec.max_acceleration),
            max_turn_acceleration: data.max_turn_acceleration.unwrap_or(spec.max_turn_acceleration),
            max_jump: data.max_jump.unwrap_or(spec.max_jump),
            max_turn_jump: data.max_turn_jump.unwrap_or(spec.max_turn_jump),
            vertical: data.vertical.unwrap_or(spec.vertical),
            grip: data.grip.unwrap_or(spec.grip),
            grip_band: data.grip_band.unwrap_or(spec.grip_band),
            spine: data.spine.over(spec.spine),
            chest: data.chest.over(spec.chest),
            neck: data.neck.over(spec.neck),
            head: data.head.over(spec.head),
            clavicles: data.clavicles.over(spec.clavicles),
            upper_arms: data.upper_arms.over(spec.upper_arms),
            forearms: data.forearms.over(spec.forearms),
            hands: data.hands.over(spec.hands),
        }
    }
}

/// One figure's secondary motion: what it last knew of the figure's movement, and the springs'
/// state. [`Secondary::default`] is at rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Secondary {
    /// The velocity (model frame, m/s) and yaw rate (rad/s) of the last update, once there was
    /// one: what the next is differentiated against.
    last: Option<(V3, f32)>,
    /// The figure's acceleration, low-passed and not yet held within the most (model frame, m/s²).
    acceleration: V3,
    /// Its yaw acceleration, low-passed, rad/s².
    turn: f32,
    /// Per joint group, the acceleration as it feels it (m/s²), and how fast that changes.
    felt: [V3; GROUPS],
    felt_rate: [V3; GROUPS],
    /// Per joint group, the yaw acceleration as it feels it (rad/s²), and how fast that changes.
    turned: [f32; GROUPS],
    turned_rate: [f32; GROUPS],
}

impl Secondary {
    /// Forget everything: at rest, and the next update is not measured against the last. For a
    /// figure placed anew (a respawn, another body) or one that must hold still.
    pub fn reset(&mut self) {
        *self = Secondary::default();
    }

    /// Advance `dt` seconds, the figure now moving at `velocity` (in its own model frame: x its
    /// left, y up, z forward, m/s) and turning at `turn_rate` (its yaw rate, rad/s, positive
    /// towards its left). A `dt` that is no time, or a change no shove explains
    /// ([`SecondarySpec::max_jump`]), moves nothing.
    pub fn update(&mut self, dt: f32, velocity: [f32; 3], turn_rate: f32, spec: &SecondarySpec) {
        let velocity = V3::from(velocity);
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        if !(velocity.length().is_finite() && turn_rate.is_finite()) {
            self.reset();
            return;
        }
        let (mut shove, mut spin) = (V3::ZERO, 0.0);
        if let Some((before, turning)) = self.last {
            // The last velocity, in the frame the figure has turned to since.
            let carried = Quat::from_axis_angle(V3::Y, -turn_rate * dt).rotate(before);
            let change = velocity - carried;
            if change.length() <= spec.max_jump && (turn_rate - turning).abs() <= spec.max_turn_jump {
                shove = V3::new(change.x, change.y * spec.vertical, change.z) / dt;
                spin = (turn_rate - turning) / dt;
            }
        }
        self.last = Some((velocity, turn_rate));
        let dt = dt.min(LONGEST_STEP);
        let pass = approach(dt, (std::f32::consts::TAU * spec.cutoff.max(0.01)).recip());
        self.acceleration += (shove - self.acceleration) * pass;
        self.turn += (spin - self.turn) * pass;
        if self.settled() {
            self.rest();
            return;
        }
        let most = spec.max_acceleration.max(0.0);
        let hard = self.acceleration.length();
        let followed = if hard > most { self.acceleration * (most / hard) } else { self.acceleration };
        let most = spec.max_turn_acceleration.max(0.0);
        let followed_turn = self.turn.clamp(-most, most);
        let joints = spec.joints();
        let steps = (dt / SUBSTEP).ceil().max(1.0);
        let h = dt / steps;
        for _ in 0..steps as usize {
            for (g, joint) in joints.iter().enumerate() {
                let (stiffness, damping) = joint.spring();
                // Semi-implicit Euler: rate first, then the value with the new rate.
                let pull = (followed - self.felt[g]) * stiffness - self.felt_rate[g] * damping;
                self.felt_rate[g] += pull * h;
                self.felt[g] += self.felt_rate[g] * h;
                let pull = (followed_turn - self.turned[g]) * stiffness - self.turned_rate[g] * damping;
                self.turned_rate[g] += pull * h;
                self.turned[g] += self.turned_rate[g] * h;
            }
        }
        if self.settled() {
            self.rest();
        }
    }

    /// The springs and what they follow, at rest; what the next update is measured against kept.
    fn rest(&mut self) {
        *self = Secondary { last: self.last, ..Secondary::default() };
    }

    /// At rest: applying it changes nothing that shows.
    pub fn settled(&self) -> bool {
        self.acceleration.length() < SETTLED_ACCELERATION
            && self.turn.abs() < SETTLED_TURN
            && self.felt.iter().all(|a| a.length() < SETTLED_ACCELERATION)
            && self.felt_rate.iter().all(|j| j.length() < SETTLED_JERK)
            && self.turned.iter().all(|a| a.abs() < SETTLED_TURN)
            && self.turned_rate.iter().all(|j| j.abs() < SETTLED_TURN_JERK)
    }

    /// Add the sway to `pose` (a skeleton bound as `rig`), on top of what it holds. `keep` says,
    /// per canonical bone ([`bone`]), how much of its sway to keep, 0..1: less where something
    /// that must stay precise owns the bone (an action's arm: a game might keep
    /// `1 − 0.7 × ActionLayer::weights`), 1 elsewhere. It is asked only when there is something
    /// to add. A bone the rig lacks is skipped (its children still get their own).
    pub fn apply(&self, rig: &Rig, pose: &mut Pose, spec: &SecondarySpec, keep: impl Fn(usize) -> f32) {
        if self.settled() {
            return;
        }
        // Each sprung bone's place in model space as posed, before any of them is turned.
        let mut placed = [None; SPRUNG.len()];
        for (slot, (canonical, _)) in placed.iter_mut().zip(SPRUNG) {
            *slot = rig.bones[canonical].map(|b| (b, model_transform(rig, pose, b)));
        }
        // Hands together hold one thing: the arms then swing only as the chest carries them.
        let wrist = |canonical: usize| {
            let at = SPRUNG.iter().position(|(c, _)| *c == canonical)?;
            placed[at].map(|(_, (_, joint))| joint)
        };
        let arms = match (wrist(bone::HAND_L), wrist(bone::HAND_R)) {
            (Some(l), Some(r)) => {
                integra_math::ease::smoothstep(spec.grip, spec.grip + spec.grip_band.max(1e-4), (l - r).length())
            }
            _ => 1.0,
        };
        let joints = spec.joints();
        for ((canonical, g), slot) in SPRUNG.iter().zip(&placed) {
            let Some((b, (world, joint))) = *slot else { continue };
            let limb = *g >= CLAVICLES;
            let share = keep(*canonical).clamp(0.0, 1.0) * if limb { arms } else { 1.0 };
            if share == 0.0 {
                continue;
            }
            let spring = &joints[*g];
            // Which way the bone points as posed (the head, which leads nowhere, up its own axis).
            let towards = CHAIN[*canonical].map_or(V3::Y, |(_, d)| V3::from(d));
            let dir = world.rotate(rig.align[*canonical].conjugate().rotate(towards));
            // A yaw acceleration reaches an arm's joint as a shove along the circle it is swung
            // round, the figure's vertical axis at the model's origin.
            let swung = if limb { V3::Y.cross(V3::new(joint.x, 0.0, joint.z)) * self.turned[*g] } else { V3::ZERO };
            let sway = dir.cross(-(self.felt[*g] + swung)) * spring.lag - V3::Y * (self.turned[*g] * spring.turn);
            let angle = sway.length();
            let most = spring.max.max(0.0);
            if angle < 1e-6 || most == 0.0 {
                continue;
            }
            // Bent smoothly into the most it may turn: as asked while small, never past it.
            let turn = Quat::from_scaled_axis(sway * (most * (angle / most).tanh() * share / angle));
            // Turning a bone by R about its joint in model space, under parents already turned by
            // theirs: its local rotation takes W⁻¹ R W on its own side.
            if let Some(local) = pose.rotations.get_mut(b) {
                *local = (*local * (world.conjugate() * turn * world)).normalize();
            }
        }
    }
}

/// Skeleton bone `b`'s rotation and its joint's place in model space, as `pose` holds it.
fn model_transform(rig: &Rig, pose: &Pose, b: usize) -> (Quat, V3) {
    let local = |i: usize| pose.rotations.get(i).copied().unwrap_or(Quat::IDENTITY);
    let rest = |i: usize| rig.rest.get(i).copied().unwrap_or(V3::ZERO);
    let (mut q, mut at) = (local(b), V3::ZERO);
    let mut bone = b;
    while let Some(p) = rig.parents.get(bone).copied().flatten() {
        at = local(p).rotate(rest(bone) - rest(p) + at);
        q = local(p) * q;
        bone = p;
    }
    (q, rest(bone) + pose.root_offset + at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::humanoid::{BONES, PARENTS, index, mirror};
    use crate::math::Rigid;
    use crate::recipe::{Bone, Skeleton};

    const DT: f32 = 1.0 / 60.0;

    /// A canonical humanoid in its T-pose, symmetric about x = 0.
    fn skeleton() -> Skeleton {
        let at = |i: usize| -> [f32; 3] {
            let side = |x: f32| if BONES[i].ends_with(".r") { -x } else { x };
            match BONES[i].trim_end_matches(".l").trim_end_matches(".r") {
                "hips" => [0.0, 1.0, 0.0],
                "spine" => [0.0, 1.12, 0.0],
                "chest" => [0.0, 1.3, 0.0],
                "neck" => [0.0, 1.5, 0.0],
                "head" => [0.0, 1.6, 0.0],
                "shoulder" => [side(0.04), 1.45, 0.0],
                "upper_arm" => [side(0.18), 1.45, 0.0],
                "forearm" => [side(0.46), 1.45, 0.0],
                "hand" => [side(0.72), 1.45, 0.0],
                "thumb" => [side(0.76), 1.44, 0.04],
                "fingers" => [side(0.8), 1.45, 0.0],
                "thigh" => [side(0.1), 0.95, 0.0],
                "shin" => [side(0.1), 0.52, 0.0],
                "foot" => [side(0.1), 0.08, 0.0],
                _ => [side(0.1), 0.02, 0.12],
            }
        };
        let bones = (0..BONES.len())
            .map(|i| Bone { name: BONES[i].to_string(), parent: PARENTS[i], at: at(i).into() })
            .collect();
        Skeleton { bones }
    }

    /// The T-pose.
    fn spread(skeleton: &Skeleton) -> Pose {
        Pose::rest(skeleton)
    }

    /// Standing with the arms hanging straight down.
    fn hanging(skeleton: &Skeleton) -> Pose {
        let mut pose = Pose::rest(skeleton);
        let quarter = std::f32::consts::FRAC_PI_2;
        pose.turn(skeleton, "upper_arm.l", Quat::from_axis_angle(V3::Z, -quarter));
        pose.turn(skeleton, "upper_arm.r", Quat::from_axis_angle(V3::Z, quarter));
        pose
    }

    /// Both fists together in front of the chest, as on one hilt.
    fn gripping(skeleton: &Skeleton) -> Pose {
        let mut pose = Pose::rest(skeleton);
        for (side, sign) in [("l", 1.0f32), ("r", -1.0)] {
            pose.turn(skeleton, &format!("upper_arm.{side}"), Quat::from_axis_angle(V3::Y, sign * -60f32.to_radians()));
            pose.turn(skeleton, &format!("forearm.{side}"), Quat::from_axis_angle(V3::Y, sign * -115f32.to_radians()));
        }
        pose
    }

    fn posed(secondary: &Secondary, skeleton: &Skeleton, pose: &Pose, spec: &SecondarySpec) -> Vec<Rigid> {
        let rig = Rig::bind(skeleton);
        let mut pose = pose.clone();
        secondary.apply(&rig, &mut pose, spec, |_| 1.0);
        pose.bone_transforms(skeleton)
    }

    fn of<'a>(transforms: &'a [Rigid], skeleton: &Skeleton, name: &str) -> &'a Rigid {
        &transforms[skeleton.find(name).unwrap()]
    }

    /// Where `name`'s joint is with the sway on, against where the pose alone has it.
    fn moved(secondary: &Secondary, skeleton: &Skeleton, pose: &Pose, spec: &SecondarySpec, name: &str) -> V3 {
        let swayed = posed(secondary, skeleton, pose, spec);
        let plain = pose.bone_transforms(skeleton);
        of(&swayed, skeleton, name).translation - of(&plain, skeleton, name).translation
    }

    /// How far bone `name` is turned in `swayed` from where `pose` has it, radians, by itself
    /// (whatever its parents did).
    fn turned(swayed: &Pose, pose: &Pose, skeleton: &Skeleton, name: &str) -> f32 {
        let b = skeleton.find(name).unwrap();
        (pose.rotations[b].conjugate() * swayed.rotations[b]).to_scaled_axis().length()
    }

    /// A figure that has stood still for a moment.
    fn standing(spec: &SecondarySpec) -> Secondary {
        let mut secondary = Secondary::default();
        secondary.update(DT, [0.0; 3], 0.0, spec);
        secondary
    }

    /// A full-effort start: 30 m/s² along `along` (a unit vector) for a quarter of a second, the
    /// state after each frame handed to `each`.
    fn started(along: [f32; 3], spec: &SecondarySpec, mut each: impl FnMut(&Secondary)) -> Secondary {
        let mut secondary = standing(spec);
        for frame in 1..=15 {
            let speed = 30.0 * frame as f32 * DT;
            secondary.update(DT, along.map(|a| a * speed), 0.0, spec);
            each(&secondary);
        }
        secondary
    }

    #[test]
    fn steady_movement_sways_nothing() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let pose = hanging(&skeleton);
        let plain = pose.bone_transforms(&skeleton);
        for (velocity, turn_rate) in
            [([0.0, 0.0, 0.0], 0.0), ([0.0, 0.0, 6.0], 0.0), ([3.0, -20.0, 40.0], 0.0), ([0.0, 0.0, 0.0], 5.0)]
        {
            let mut secondary = Secondary::default();
            for _ in 0..120 {
                secondary.update(DT, velocity, turn_rate, &spec);
                assert!(secondary.settled(), "{velocity:?} turning {turn_rate}");
                assert_eq!(posed(&secondary, &skeleton, &pose, &spec), plain);
            }
        }
        // Carried steadily along while turning on the spot: its velocity swings round in its own
        // frame, and that is no acceleration either.
        let mut secondary = Secondary::default();
        let turn_rate = 6.0f32;
        for frame in 0..120 {
            let yaw = turn_rate * frame as f32 * DT;
            secondary.update(DT, [-8.0 * yaw.sin(), 0.0, 8.0 * yaw.cos()], turn_rate, &spec);
            assert!(secondary.settled(), "frame {frame}: {secondary:?}");
        }
    }

    #[test]
    fn a_forward_start_swings_hanging_arms_back_and_they_settle_having_overshot_once() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let pose = hanging(&skeleton);
        // How far back each joint's bone swings, as its child's joint shows it.
        let back = |s: &Secondary, name: &str| -moved(s, &skeleton, &pose, &spec, name).z;
        let (mut elbow, mut wrist, mut head) = (0.0f32, 0.0f32, 0.0f32);
        let mut secondary = started([0.0, 0.0, 1.0], &spec, |s| {
            elbow = elbow.max(back(s, "forearm.l"));
            wrist = wrist.max(back(s, "hand.l"));
            let swayed = posed(s, &skeleton, &pose, &spec);
            head = head.max(of(&swayed, &skeleton, "head").rotation.to_scaled_axis().length());
        });
        // The upper arm is 0.28 m long, the forearm 0.26 m.
        let shoulder = (elbow / 0.28).asin().to_degrees();
        assert!((10.0..=15.0).contains(&shoulder), "the upper arm swings back {shoulder} degrees");
        let forearm = ((wrist - elbow) / 0.26).asin().to_degrees();
        assert!(forearm > shoulder && forearm < shoulder + 12.0, "the forearm a bit more: {forearm} degrees");
        assert!((2.0..=4.0).contains(&head.to_degrees()), "the head tips {} degrees", head.to_degrees());
        let swayed = posed(&secondary, &skeleton, &pose, &spec);
        assert!(of(&swayed, &skeleton, "head").rotation.rotate(V3::Y).z < 0.0, "the head tips back");
        let (l, r) = (
            moved(&secondary, &skeleton, &pose, &spec, "hand.l"),
            moved(&secondary, &skeleton, &pose, &spec, "hand.r"),
        );
        assert!((l - V3::new(-r.x, r.y, r.z)).length() < 1e-5, "both arms alike: {l:?} {r:?}");
        // Then it runs on steadily: the arms come forward past where they hang, once, and rest.
        let (mut most_forward, mut back_again, mut elapsed) = (0.0f32, 0.0f32, 0.0);
        while !secondary.settled() {
            secondary.update(DT, [0.0, 0.0, 7.5], 0.0, &spec);
            elapsed += DT;
            let at = back(&secondary, "forearm.l");
            if -at > most_forward {
                (most_forward, back_again) = (-at, 0.0);
            }
            back_again = back_again.max(at);
            assert!(elapsed < 2.0, "never settles");
        }
        assert!(elapsed <= 1.0, "at rest after {elapsed} s");
        assert!(most_forward > 0.002 && most_forward < 0.4 * elbow, "past rest a little: {most_forward} of {elbow}");
        assert!(back_again < 0.1 * elbow, "and not back again to speak of: {back_again} of {elbow}");
        assert_eq!(posed(&secondary, &skeleton, &pose, &spec), pose.bone_transforms(&skeleton), "at rest, the pose");
    }

    #[test]
    fn a_hard_stop_swings_hanging_arms_forward() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let pose = hanging(&skeleton);
        let mut secondary = Secondary::default();
        for _ in 0..30 {
            secondary.update(DT, [0.0, 0.0, 9.0], 0.0, &spec);
        }
        // Stopped dead, as a rule stops a dash: within one update.
        let mut furthest = 0.0f32;
        for _ in 0..12 {
            secondary.update(DT, [0.0; 3], 0.0, &spec);
            furthest = furthest.max(moved(&secondary, &skeleton, &pose, &spec, "hand.l").z);
        }
        assert!(furthest > 0.03, "the hands swing forward: {furthest} m");
        assert!(furthest < 0.3, "not wildly: {furthest} m");
    }

    #[test]
    fn a_landing_drops_arms_held_out_and_leaves_hanging_ones() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let mut secondary = Secondary::default();
        for _ in 0..30 {
            secondary.update(DT, [0.0, -10.0, 0.0], 0.0, &spec);
        }
        for _ in 0..4 {
            secondary.update(DT, [0.0; 3], 0.0, &spec);
        }
        let out = moved(&secondary, &skeleton, &spread(&skeleton), &spec, "hand.l");
        assert!(out.y < -0.02, "an arm held out drops: {out:?}");
        let rig = Rig::bind(&skeleton);
        let pose = hanging(&skeleton);
        let mut swayed = pose.clone();
        secondary.apply(&rig, &mut swayed, &spec, |_| 1.0);
        for arm in ["upper_arm.l", "forearm.r"] {
            let by = turned(&swayed, &pose, &skeleton, arm);
            assert!(by < 1e-4, "{arm}, hanging along the shove, is left alone: {by} rad");
        }
    }

    #[test]
    fn mirrored_movement_gives_mirrored_poses() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        for pose in [hanging(&skeleton), spread(&skeleton)] {
            for (to, turn) in [([4.0, 2.0, 7.0], 0.0), ([-6.0, 0.0, -3.0], 5.0), ([0.0, 0.0, 0.0], -9.0)] {
                let (mut a, mut b) = (standing(&spec), standing(&spec));
                for frame in 1..=6 {
                    let k = frame as f32 / 6.0;
                    a.update(DT, [to[0] * k, to[1] * k, to[2] * k], turn * k, &spec);
                    b.update(DT, [-to[0] * k, to[1] * k, to[2] * k], -turn * k, &spec);
                }
                assert!(!a.settled());
                let (a, b) = (posed(&a, &skeleton, &pose, &spec), posed(&b, &skeleton, &pose, &spec));
                for (i, bone) in skeleton.bones.iter().enumerate() {
                    let other = skeleton.find(BONES[mirror(index(&bone.name).unwrap())]).unwrap();
                    let (p, q) = (a[i].translation, b[other].translation);
                    assert!(
                        (p - V3::new(-q.x, q.y, q.z)).length() < 1e-4,
                        "{}: {p:?} against {q:?} mirrored",
                        bone.name
                    );
                }
            }
        }
    }

    #[test]
    fn a_snap_turn_leaves_the_chest_and_head_behind_then_they_catch_up() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let pose = hanging(&skeleton);
        let mut secondary = standing(&spec);
        // Turning to its left (yaw rising), up to speed in a tenth of a second.
        let (mut chest, mut head, mut hand) = (0.0f32, 0.0f32, 0.0f32);
        for frame in 1..=6 {
            secondary.update(DT, [0.0; 3], 8.0 * frame as f32 / 6.0, &spec);
            let bones = posed(&secondary, &skeleton, &pose, &spec);
            // Facing +Z turned about +Y by a positive angle gains +X: lagging is losing it.
            chest = chest.min(of(&bones, &skeleton, "chest").rotation.rotate(V3::Z).x);
            head = head.min(of(&bones, &skeleton, "head").rotation.rotate(V3::Z).x);
            hand = hand.max(moved(&secondary, &skeleton, &pose, &spec, "hand.l").z);
        }
        assert!(chest < -0.01, "the chest trails the turn: {chest}");
        assert!(head < chest, "the head further: {head} against {chest}");
        assert!(head > -0.2, "a little: {head}");
        assert!(hand > 0.005, "the left arm, its shoulder pulled back, is left ahead: {hand} m");
        let mut elapsed = 0.0;
        while !secondary.settled() {
            secondary.update(DT, [0.0; 3], 8.0, &spec);
            elapsed += DT;
            assert!(elapsed < 1.0, "never catches up");
        }
        assert_eq!(posed(&secondary, &skeleton, &pose, &spec), pose.bone_transforms(&skeleton));
    }

    #[test]
    fn nothing_turns_past_its_most_however_hard_it_is_shoved_and_the_legs_never_move() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let rig = Rig::bind(&skeleton);
        let joints = spec.joints();
        let mut secondary = Secondary::default();
        let mut swayed = false;
        for pose in [hanging(&skeleton), spread(&skeleton)] {
            let plain = pose.bone_transforms(&skeleton);
            for frame in 0..240 {
                // Thrown about as hard as anything short of being placed anew.
                let k = if frame % 7 < 3 { 1.0 } else { -1.0 };
                let velocity = [25.0 * k, 18.0 * -k, 28.0 * if frame % 5 < 2 { 1.0 } else { -1.0 }];
                secondary.update(DT, velocity, 19.0 * k, &spec);
                let mut out = pose.clone();
                secondary.apply(&rig, &mut out, &spec, |_| 1.0);
                for (canonical, g) in SPRUNG {
                    let by = turned(&out, &pose, &skeleton, BONES[canonical]);
                    assert!(by <= joints[g].max + 1e-5, "frame {frame}: {} turned {by}", BONES[canonical]);
                    swayed |= by > 0.5 * joints[g].max;
                }
                let bones = out.bone_transforms(&skeleton);
                for name in ["hips", "thigh.l", "thigh.r", "shin.l", "shin.r", "foot.l", "foot.r", "toe.l", "toe.r"] {
                    assert_eq!(of(&bones, &skeleton, name), of(&plain, &skeleton, name), "{name} is left alone");
                }
            }
        }
        assert!(swayed, "it was shoved hard enough to reach for the most");
    }

    #[test]
    fn hands_together_stay_together_while_shoved() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let pose = gripping(&skeleton);
        let apart = |bones: &[Rigid]| {
            (of(bones, &skeleton, "hand.l").translation - of(bones, &skeleton, "hand.r").translation).length()
        };
        let held = apart(&pose.bone_transforms(&skeleton));
        assert!(held < spec.grip, "the pose has the wrists {held} m apart");
        let mut secondary = standing(&spec);
        let mut carried = 0.0f32;
        for frame in 1..=40 {
            // Shoved sideways and forward, turning, then stopped dead.
            let k = if frame <= 12 { frame as f32 / 12.0 } else { 0.0 };
            secondary.update(DT, [9.0 * k, 3.0 * k, 12.0 * k], 7.0 * k, &spec);
            let bones = posed(&secondary, &skeleton, &pose, &spec);
            assert!((apart(&bones) - held).abs() < 1e-3, "frame {frame}: {} m apart, held {held}", apart(&bones));
            carried = carried.max(moved(&secondary, &skeleton, &pose, &spec, "hand.l").length());
        }
        assert!(carried > 0.003, "the arms still ride the chest's sway: {carried} m");
        // Apart, the same shove swings each arm its own way.
        let mut secondary = standing(&spec);
        secondary.update(DT, [0.0, 0.0, 0.5], 0.0, &spec);
        secondary.update(DT, [0.0, 0.0, 1.0], 0.0, &spec);
        let loose = moved(&secondary, &skeleton, &hanging(&skeleton), &spec, "hand.l").length();
        let gripped = moved(&secondary, &skeleton, &pose, &spec, "hand.l").length();
        assert!(loose > 3.0 * gripped, "{loose} m loose, {gripped} m gripping");
    }

    #[test]
    fn what_an_action_owns_keeps_only_its_share() {
        let spec = SecondarySpec::default();
        let skeleton = skeleton();
        let rig = Rig::bind(&skeleton);
        let pose = hanging(&skeleton);
        let secondary = started([0.0, 0.0, 1.0], &spec, |_| {});
        let swing = |keep: f32| {
            let mut out = pose.clone();
            secondary.apply(&rig, &mut out, &spec, |b| if b == bone::UPPER_ARM_L { keep } else { 1.0 });
            turned(&out, &pose, &skeleton, "upper_arm.l")
        };
        assert!((swing(0.3) - 0.3 * swing(1.0)).abs() < 1e-4, "{} against {}", swing(0.3), swing(1.0));
        assert_eq!(swing(0.0), 0.0);
    }

    #[test]
    fn no_time_and_being_placed_anew_shove_nothing() {
        let spec = SecondarySpec::default();
        let mut secondary = started([0.0, 0.0, 1.0], &spec, |_| {});
        let before = secondary.clone();
        secondary.update(0.0, [50.0, 0.0, 0.0], 3.0, &spec);
        secondary.update(f32::NAN, [50.0, 0.0, 0.0], 3.0, &spec);
        secondary.update(-1.0, [50.0, 0.0, 0.0], 3.0, &spec);
        assert_eq!(secondary, before, "no time changes nothing");
        // A velocity no shove explains (a respawn falling out of the sky, a teleport's step).
        let mut secondary = standing(&spec);
        secondary.update(DT, [0.0, -300.0, 900.0], 0.0, &spec);
        assert!(secondary.settled(), "{secondary:?}");
        secondary.update(DT, [0.0, 0.0, 0.0], 150.0, &spec);
        assert!(secondary.settled(), "{secondary:?}");
        // A velocity that is not a number leaves it at rest, and the next one is not measured
        // against it.
        let mut secondary = started([0.0, 0.0, 1.0], &spec, |_| {});
        secondary.update(DT, [f32::NAN, 0.0, 0.0], 0.0, &spec);
        assert_eq!(secondary, Secondary::default());
        secondary.update(DT, [0.0, 0.0, 9.0], 0.0, &spec);
        assert!(secondary.settled());
        // A stalled frame is stepped as a short one.
        let mut secondary = standing(&spec);
        secondary.update(30.0, [0.0, 0.0, 2.0], 0.0, &spec);
        assert!(secondary.settled(), "two metres a second gained over half a minute is no shove");
        let mut secondary = started([0.0, 0.0, 1.0], &spec, |_| {});
        secondary.reset();
        assert_eq!(secondary, Secondary::default());
    }

    #[test]
    fn a_spec_reads_from_partial_data() {
        let spec: SecondarySpec = serde_json::from_str(
            r#"{ "cutoff": 8, "upper_arms": { "lag": 0.01 }, "head": { "max": 0.05, "turn": 0 } }"#,
        )
        .unwrap();
        let default = SecondarySpec::default();
        let expected = SecondarySpec {
            cutoff: 8.0,
            upper_arms: Joint { lag: 0.01, ..default.upper_arms },
            head: Joint { max: 0.05, turn: 0.0, ..default.head },
            ..default.clone()
        };
        assert_eq!(spec, expected);
        assert_eq!(serde_json::from_str::<SecondarySpec>("{}").unwrap(), default);
        assert!(serde_json::from_str::<SecondarySpec>(r#"{ "stiffness": 1 }"#).is_err());
        assert!(serde_json::from_str::<SecondarySpec>(r#"{ "hands": { "gain": 1 } }"#).is_err());
        // What it writes, it reads back.
        let written = serde_json::to_string(&expected).unwrap();
        assert_eq!(serde_json::from_str::<SecondarySpec>(&written).unwrap(), expected);
    }
}
