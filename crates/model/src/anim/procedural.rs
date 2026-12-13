//! Procedural touches laid over any rig's posture, after its graph and before it is solved: its
//! feet set on the ground under them and its body tilted and raised to stand on them
//! ([`legs::plant`]), chains swinging on springs as the body moves and turns ([`Springs`]: a tail),
//! and a chain turned to look at a point ([`chain::look`]: a neck and head toward what it
//! watches).
//!
//! Each is data ([`ProceduralSpec`], in a body's file) bound to a rig ([`Procedural::bind`]), each
//! fades in and out over its own time as the states it is kept out of come and go (`except`, state
//! names or globs), and nothing here allocates per frame. What the body stands on is asked of
//! whoever poses it ([`Surround::ground`]: the height of the highest surface at a point no higher
//! than a height, the way a game's floor answers it).
//!
//! **Ground.** Each foot (its limb's reach) is set on the ground under it, measured from where the
//! body stands and held within [`GroundSpec::step`] of it; the body's tilt (pitch and roll) and
//! height are the plane through the feet's ground ([`legs::plant`]), followed over
//! [`GroundSpec::follow`]. [`Procedural::apply`] returns the tilt as a rigid transform of the
//! model about the middle of its feet, which goes between where the body stands and how it lies
//! (`placement = stand.then(tilt).then(lying)`); each foot's reach is moved by its inverse, so the
//! tilted body's feet still land on the ground under them. A lying body tilts with the ground; its
//! feet are left where its posture has them.
//!
//! **Springs.** A chain's springs are driven by the body's acceleration in its own frame (how it
//! moves in the world, and how its root bobs in its posture: a gallop's heave) and its yaw
//! acceleration, both low-passed; each bone lags about `acceleration × along`, the chain's rest
//! direction. A chain bending from a bone takes each lag relative to the bone before.
//!
//! **Look.** The chain's end turns toward the point (from the bone it ends at, as the body stands),
//! its gaze following the point over [`LookSpec::follow`], shared down the chain by its weights and
//! held within [`LookSpec::limit`]: a point behind is looked at as far round as the neck goes.

use integra_math::ease::approach;
use serde::Deserialize;

use super::chain::{self, SpringSpec, Springs};
use super::graph::glob;
use super::legs::{self, Lean, MAX_LEGS};
use super::posture::Posture;
use super::rig::Rig;
use crate::math::{Quat, Rigid, V3};

/// The most bones of a chain its springs swing.
pub const MAX_SPRUNG: usize = 12;
/// The body's acceleration and yaw acceleration as the springs feel them: low-passed over this
/// many seconds, and held within these (m/s², rad/s²).
const ACCEL_SMOOTHING: f32 = 0.06;
const MOST_ACCEL: f32 = 40.0;
const MOST_TURN_ACCEL: f32 = 120.0;

/// A body's procedural touches (see the module docs); each is optional.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProceduralSpec {
    pub ground: Option<GroundSpec>,
    pub springs: Vec<SpringChainSpec>,
    pub look: Option<LookSpec>,
}

/// Feet set on the ground and the body fitted to them.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GroundSpec {
    /// The limbs it stands on (none named: every limb).
    pub feet: Vec<String>,
    /// The highest and the lowest ground a foot is set on, from where the body stands (m): a step.
    pub step: f32,
    /// Seconds its tilt and height take to follow the ground most of the way.
    pub follow: f32,
    /// The shares of the ground's slope it pitches and rolls by.
    pub pitch: f32,
    pub roll: f32,
    /// States (names or globs) it is not stood on the ground in.
    pub except: Vec<String>,
}

impl Default for GroundSpec {
    fn default() -> GroundSpec {
        GroundSpec { feet: Vec::new(), step: 0.5, follow: 0.15, pitch: 1.0, roll: 0.8, except: Vec::new() }
    }
}

/// A chain swinging on springs.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpringChainSpec {
    pub chain: String,
    /// Oscillations a second, the damping ratio, and how much more each bone down it lags.
    pub frequency: f32,
    pub damping: f32,
    pub falloff: f32,
    /// The most any bone lags, degrees.
    pub limit: f32,
    /// Which way it runs at rest (model space): a tail's back.
    pub along: [f32; 3],
    /// How much of its swing is drawn (1: all of it).
    pub gain: f32,
    /// States (names or globs) it is held still in.
    pub except: Vec<String>,
}

impl Default for SpringChainSpec {
    fn default() -> SpringChainSpec {
        SpringChainSpec {
            chain: String::new(),
            frequency: 1.8,
            damping: 0.4,
            falloff: 1.3,
            limit: 35.0,
            along: [0.0, 0.0, -1.0],
            gain: 1.0,
            except: Vec::new(),
        }
    }
}

/// A chain looking at a point.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LookSpec {
    pub chain: String,
    /// Each bone's share of the turn, root first (none: the end turns alone).
    pub weights: Vec<f32>,
    /// Which way its end faces at rest, in its own frame.
    pub forward: [f32; 3],
    /// The most it turns, degrees.
    pub limit: f32,
    /// Seconds its gaze takes to follow the point most of the way.
    pub follow: f32,
    /// States (names or globs) it does not look in.
    pub except: Vec<String>,
}

impl Default for LookSpec {
    fn default() -> LookSpec {
        LookSpec {
            chain: String::new(),
            weights: Vec::new(),
            forward: [0.0, 0.0, 1.0],
            limit: 60.0,
            follow: 0.2,
            except: Vec::new(),
        }
    }
}

/// A chain's place among a posture's turns.
#[derive(Clone, Copy, Debug)]
struct Slots {
    first: usize,
    len: usize,
}

/// A spring chain bound to a rig.
struct Sprung {
    spec: SpringChainSpec,
    springs: SpringSpec,
    slots: Slots,
    relative: bool,
}

/// A body's touches bound to its rig.
pub struct Procedural {
    ground: Option<(GroundSpec, Vec<usize>)>,
    springs: Vec<Sprung>,
    look: Option<(LookSpec, Slots, usize, Vec<f32>)>,
}

/// One body's touches as they stand, kept from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct Touches {
    /// The body's tilt and height as drawn, and how much it stands on the ground (0..1).
    lean: Lean,
    grounded: f32,
    springs: Vec<(Springs<MAX_SPRUNG>, f32)>,
    /// Where it looks (model space, unit) and how much.
    gaze: V3,
    looking: f32,
    /// Its velocity (world) and yaw rate last frame, its root and the root's velocity in its
    /// posture (model space, m), and the accelerations its springs feel.
    velocity: Option<V3>,
    turn: f32,
    root: Option<(V3, V3)>,
    accel: V3,
    turn_accel: f32,
}

/// What the touches are told of the world this frame.
pub struct Surround<'a> {
    pub dt: f32,
    /// The state its base layer is in (what `except` names).
    pub state: &'a str,
    /// It was moved without moving (a teleport): everything snaps.
    pub snap: bool,
    /// Where it stands (world: its own ground under its middle) and which way it faces (radians
    /// about +Y, 0: +Z).
    pub at: V3,
    pub yaw: f32,
    /// It stands on the ground (not in the air, not on a wall).
    pub grounded: bool,
    /// The height of the highest surface at `(x, z)` no higher than `top` (world), if any.
    pub ground: &'a dyn Fn(f32, f32, f32) -> Option<f32>,
    /// How it moves (world, m/s) and turns (radians a second about +Y).
    pub velocity: V3,
    pub turn: f32,
    /// What it looks at (world), if anything.
    pub target: Option<V3>,
}

/// Level ground everywhere: no surface, so every foot stays where its posture has it.
pub fn level(_: f32, _: f32, _: f32) -> Option<f32> {
    None
}

fn excluded(globs: &[String], state: &str) -> bool {
    globs.iter().any(|g| glob(g, state))
}

/// `value` eased toward `to` over `seconds` (most of the way), or snapped.
fn ease(value: f32, to: f32, dt: f32, seconds: f32, snap: bool) -> f32 {
    if snap || seconds <= 0.0 { to } else { value + (to - value) * approach(dt, seconds) }
}

impl Procedural {
    /// `spec` bound to `rig`: an error naming a chain or limb it lacks, or a look down a chain that
    /// bends from a bone.
    pub fn bind(spec: &ProceduralSpec, rig: &Rig) -> Result<Procedural, String> {
        let slots = |name: &str| {
            let chain = rig.chain(name).ok_or_else(|| format!("no chain `{name}` in the rig"))?;
            Ok::<_, String>((Slots { first: chain.first, len: chain.bones.len() }, chain))
        };
        let ground = match &spec.ground {
            Some(g) => {
                let feet = if g.feet.is_empty() {
                    (0..rig.limbs.len()).collect()
                } else {
                    g.feet
                        .iter()
                        .map(|f| rig.limb(f).ok_or_else(|| format!("no limb `{f}` in the rig")))
                        .collect::<Result<_, _>>()?
                };
                Some((g.clone(), feet))
            }
            None => None,
        };
        let mut springs = Vec::new();
        for s in &spec.springs {
            let (mut slots, chain) = slots(&s.chain)?;
            slots.len = slots.len.min(MAX_SPRUNG);
            let along = V3::from(s.along).normalize_or(V3::new(0.0, 0.0, -1.0));
            // Its length: from its first joint through each to the end of its last bone (where a
            // bone after it joins), at rest.
            let joints: Vec<V3> = chain.bones.iter().flatten().map(|&b| rig.rest[b]).collect();
            let mut length: f32 = joints.windows(2).map(|w| (w[1] - w[0]).length()).sum();
            if let Some(&last) = chain.bones.iter().flatten().last()
                && let Some(after) = rig.parents.iter().position(|p| *p == Some(last))
            {
                length += (rig.rest[after] - rig.rest[last]).length();
            }
            let springs_spec = SpringSpec {
                frequency: s.frequency,
                damping: s.damping,
                falloff: s.falloff,
                limit: s.limit.to_radians(),
                along,
                length: length.max(0.05),
            };
            springs.push(Sprung { spec: s.clone(), springs: springs_spec, slots, relative: chain.from.is_some() });
        }
        let look = match &spec.look {
            Some(l) => {
                let (slots, chain) = slots(&l.chain)?;
                if chain.from.is_some() {
                    return Err(format!("a look turns a chain in model space: `{}` bends from a bone", l.chain));
                }
                let end = chain
                    .bones
                    .iter()
                    .rev()
                    .find_map(|b| *b)
                    .ok_or_else(|| format!("chain `{}` has no bones", l.chain))?;
                let mut weights = l.weights.clone();
                if weights.is_empty() {
                    weights = vec![0.0; slots.len];
                    weights[slots.len - 1] = 1.0;
                }
                if weights.len() != slots.len {
                    return Err(format!("a look down `{}` weighs {} bones of {}", l.chain, weights.len(), slots.len));
                }
                Some((l.clone(), slots, end, weights))
            }
            None => None,
        };
        Ok(Procedural { ground, springs, look })
    }

    /// A body's touches at rest.
    pub fn touches(&self) -> Touches {
        Touches { springs: vec![(Springs::default(), 0.0); self.springs.len()], ..Touches::default() }
    }

    /// The touches laid over `posture` (of `rig`) for a frame of `surround`; the tilt the body is
    /// drawn with (model space: `placement = stand.then(tilt).then(lying)`).
    pub fn apply(&self, rig: &Rig, touches: &mut Touches, surround: &Surround, posture: &mut Posture) -> Rigid {
        let dt = surround.dt.clamp(0.0, 0.1);
        let snap = surround.snap;
        let facing = Quat::from_axis_angle(V3::Y, surround.yaw);
        let s = rig.scale;

        // How the body accelerates in its own frame: through the world, and its root in its posture.
        if !self.springs.is_empty() {
            let root = posture.root * s;
            let (accel, turn_accel) = match (touches.velocity, touches.root) {
                (Some(v), Some((r, rv))) if !snap && dt > 0.0 => {
                    let rv_now = (root - r) * (1.0 / dt);
                    let world = facing.conjugate().rotate((surround.velocity - v) * (1.0 / dt));
                    touches.root = Some((root, rv_now));
                    (world + (rv_now - rv) * (1.0 / dt), (surround.turn - touches.turn) / dt)
                }
                _ => {
                    touches.root = Some((root, V3::ZERO));
                    (V3::ZERO, 0.0)
                }
            };
            let accel = if accel.length() > MOST_ACCEL { accel * (MOST_ACCEL / accel.length()) } else { accel };
            let k = if snap { 1.0 } else { approach(dt, ACCEL_SMOOTHING) };
            touches.accel = touches.accel + (accel - touches.accel) * k;
            touches.turn_accel += (turn_accel.clamp(-MOST_TURN_ACCEL, MOST_TURN_ACCEL) - touches.turn_accel) * k;
            touches.velocity = Some(surround.velocity);
            touches.turn = surround.turn;
            for (sprung, (springs, weight)) in self.springs.iter().zip(&mut touches.springs) {
                if snap {
                    *springs = Springs::default();
                }
                springs.update(dt, touches.accel, V3::Y * touches.turn_accel, &sprung.springs);
                let on = !excluded(&sprung.spec.except, surround.state);
                *weight = ease(*weight, if on { 1.0 } else { 0.0 }, dt, 0.2, snap);
                let turns = &mut posture.turns[sprung.slots.first..][..sprung.slots.len];
                let w = *weight * sprung.spec.gain;
                if sprung.relative {
                    springs.apply_relative(turns, w);
                } else {
                    springs.apply(turns, w);
                }
            }
        }

        // Where it looks: from its end as it stands, toward the point.
        if let Some((spec, slots, end, weights)) = &self.look {
            let on = surround.target.is_some() && !excluded(&spec.except, surround.state);
            touches.looking = ease(touches.looking, if on { 1.0 } else { 0.0 }, dt, spec.follow, snap);
            if let Some(target) = surround.target {
                let head = surround.at + facing.rotate(rig.rest_at(*end) * s);
                let toward = facing.conjugate().rotate(target - head).normalize_or(V3::Z);
                let fresh = snap || touches.gaze.length() < 0.5;
                let k = if fresh { 1.0 } else { approach(dt, spec.follow.max(1e-3)) };
                touches.gaze = (touches.gaze + (toward - touches.gaze) * k).normalize_or(toward);
            }
            if touches.looking > 1e-3 {
                let turns = &mut posture.turns[slots.first..][..slots.len];
                chain::look(
                    turns,
                    weights,
                    V3::from(spec.forward),
                    touches.gaze,
                    spec.limit.to_radians(),
                    touches.looking,
                );
            }
        }

        // The ground under its feet, and the body tilted and raised to stand on them.
        let Some((spec, feet)) = &self.ground else { return Rigid::IDENTITY };
        let on = surround.grounded && !excluded(&spec.except, surround.state);
        touches.grounded = ease(touches.grounded, if on { 1.0 } else { 0.0 }, dt, spec.follow, snap);
        let n = feet.len().min(MAX_LEGS);
        let mut placed = [V3::ZERO; MAX_LEGS];
        for (p, &limb) in placed.iter_mut().zip(feet) {
            *p = posture.reaches[limb].at * s;
        }
        let mut raised = placed;
        let at = surround.at;
        let step = spec.step;
        let under = |x: f32, z: f32| {
            let p = at + facing.rotate(V3::new(x, 0.0, z));
            (surround.ground)(p.x, p.z, at.y + step).map_or(0.0, |h| (h - at.y).clamp(-step, step))
        };
        let fitted = legs::plant(&mut raised[..n], &[1.0; MAX_LEGS][..n], under);
        let target = if on {
            Lean { up: fitted.up, pitch: fitted.pitch * spec.pitch, roll: fitted.roll * spec.roll }
        } else {
            Lean::default()
        };
        touches.lean = Lean {
            up: ease(touches.lean.up, target.up, dt, spec.follow, snap),
            pitch: ease(touches.lean.pitch, target.pitch, dt, spec.follow, snap),
            roll: ease(touches.lean.roll, target.roll, dt, spec.follow, snap),
        };
        let lean = touches.lean;
        let middle = placed[..n].iter().fold(V3::ZERO, |sum, p| sum + V3::new(p.x, 0.0, p.z)) * (1.0 / n.max(1) as f32);
        let turn = Quat::from_axis_angle(V3::Z, lean.roll) * Quat::from_axis_angle(V3::X, lean.pitch);
        let tilt = Rigid::new(turn, middle + V3::Y * lean.up - turn.rotate(middle));
        let back = tilt.inverse();
        let share = touches.grounded * (1.0 - posture.lie.clamp(0.0, 1.0));
        if share > 0.0 {
            for k in 0..n {
                let reach = &mut posture.reaches[feet[k]];
                reach.at = placed[k].lerp(back.apply(raised[k]), share) * (1.0 / s);
            }
        }
        tilt
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{Bone, Skeleton};

    /// A four-legged box of a body with a two-bone tail and a neck.
    fn rig() -> Rig {
        let mut bones = vec![Bone { name: "hips".into(), parent: None, at: V3::new(0.0, 0.6, -0.4) }];
        let mut add = |name: &str, parent: usize, at: V3| {
            bones.push(Bone { name: name.into(), parent: Some(parent), at });
            bones.len() - 1
        };
        let chest = add("chest", 0, V3::new(0.0, 0.6, 0.4));
        let neck = add("neck", chest, V3::new(0.0, 0.8, 0.6));
        add("head", neck, V3::new(0.0, 1.0, 0.8));
        let tail = add("tail", 0, V3::new(0.0, 0.6, -0.5));
        add("tail_tip", tail, V3::new(0.0, 0.55, -0.8));
        for (side, x) in [("l", 0.2), ("r", -0.2)] {
            for (end, z, root) in [("fore", 0.4, chest), ("hind", -0.4, 0)] {
                let upper = add(&format!("{end}_upper.{side}"), root, V3::new(x, 0.6, z));
                let lower = add(&format!("{end}_lower.{side}"), upper, V3::new(x, 0.3, z));
                add(&format!("{end}_foot.{side}"), lower, V3::new(x, 0.0, z));
            }
        }
        let skeleton = Skeleton { bones };
        let limb = |end: &str, side: &str| {
            format!(
                r#""{end}.{side}": {{ "bones": ["{end}_upper.{side}", "{end}_lower.{side}"], "end": "{end}_foot.{side}" }}"#
            )
        };
        let limbs = [limb("fore", "l"), limb("fore", "r"), limb("hind", "l"), limb("hind", "r")].join(",");
        let json = format!(
            r#"{{ "root": "hips", "chains": {{ "trunk": {{ "bones": ["hips", "chest"] }}, "neck": {{ "bones": ["neck", "head"] }},
                 "tail": {{ "bones": ["tail", "tail_tip"], "from": "hips" }} }}, "limbs": {{ {limbs} }} }}"#
        );
        Rig::parse(&json, &skeleton).unwrap()
    }

    fn surround<'a>(ground: &'a dyn Fn(f32, f32, f32) -> Option<f32>, state: &'a str) -> Surround<'a> {
        Surround {
            dt: 1.0 / 60.0,
            state,
            snap: false,
            at: V3::ZERO,
            yaw: 0.0,
            grounded: true,
            ground,
            velocity: V3::ZERO,
            turn: 0.0,
            target: None,
        }
    }

    #[test]
    fn on_a_slope_its_feet_land_on_the_ground_and_its_body_pitches_to_it() {
        let rig = rig();
        let spec: ProceduralSpec = serde_json::from_str(r#"{ "ground": { "follow": 0.0 } }"#).unwrap();
        let touches_of = Procedural::bind(&spec, &rig).unwrap();
        let mut touches = touches_of.touches();
        // Rising 0.25 m a metre ahead.
        let slope = |_: f32, z: f32, _: f32| Some(0.25 * z);
        let mut posture = Posture::rest(&rig);
        let tilt = touches_of.apply(&rig, &mut touches, &surround(&slope, "move"), &mut posture);
        for limb in 0..4 {
            let foot = tilt.apply(posture.reaches[limb].at * rig.scale);
            assert!((foot.y - 0.25 * foot.z).abs() < 0.02, "foot {limb} on the slope: {foot:?}");
        }
        // Nose up by the slope's angle.
        let nose = tilt.rotation.rotate(V3::Z);
        assert!((nose.y.atan2(nose.z) - 0.25f32.atan()).abs() < 0.01, "{nose:?}");
        // Kept out of it, it stands level.
        let mut spec = spec;
        spec.ground.as_mut().unwrap().except = vec!["cl*".into()];
        let kept = Procedural::bind(&spec, &rig).unwrap();
        let tilt = kept.apply(&rig, &mut kept.touches(), &surround(&slope, "climb"), &mut Posture::rest(&rig));
        assert!(tilt.rotation.angle() < 1e-5);
    }

    #[test]
    fn a_tail_swings_against_a_turn_and_settles_and_a_neck_looks_at_its_target() {
        let rig = rig();
        let spec: ProceduralSpec = serde_json::from_str(
            r#"{ "springs": [{ "chain": "tail" }], "look": { "chain": "neck", "weights": [0.4, 0.6], "follow": 0.01 } }"#,
        )
        .unwrap();
        let touches_of = Procedural::bind(&spec, &rig).unwrap();
        let mut touches = touches_of.touches();
        let mut swung = 0.0f32;
        for frame in 0..240 {
            let mut s = surround(&level, "move");
            // Turning hard left for a quarter second, then on straight.
            s.turn = if (10..25).contains(&frame) { 4.0 } else { 0.0 };
            s.target = Some(V3::new(5.0, 1.0, 0.8));
            let mut posture = Posture::rest(&rig);
            touches_of.apply(&rig, &mut touches, &s, &mut posture);
            let tail = rig.turn("tail", 0).unwrap();
            swung = swung.max(posture.turns[tail].angle());
            if frame == 239 {
                assert!(posture.turns[tail].angle() < 0.01, "settled: {}", posture.turns[tail].angle());
                let head = rig.turn("neck", 1).unwrap();
                let facing = posture.turns[head].rotate(V3::Z);
                assert!(facing.x > 0.8, "looking left at its target: {facing:?}");
            }
        }
        assert!(swung > 0.05, "the tail swung: {swung}");
    }
}
