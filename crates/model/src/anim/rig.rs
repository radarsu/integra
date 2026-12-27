//! A rig as data: which bones of a skeleton play which part in a body (chains down its middle,
//! limbs with their girdles, poles and ends, sockets things hang from), declared by name in JSON
//! and bound to a model's skeleton once ([`Rig::bind`]). Nothing is guessed from bone names: a
//! bone the declaration names and the skeleton lacks is an error, unless the declaration marks it
//! optional (a name ending in `?`).
//!
//! It is what a [`Posture`](super::posture::Posture) is written against and solved on, for any
//! body: a great ape, a wolf, a frog, a six-legged insect. The canonical humanoid of the clips is
//! one such rig ([`profile`](super::humanoid::profile)).
//!
//! ```json
//! { "root": "hips",
//!   "scale": { "joint": "chest", "height": 0.78 },
//!   "chains": {
//!     "trunk": { "bones": ["hips", "spine", "chest"] },
//!     "neck":  { "bones": ["neck", "head"] },
//!     "jaw":   { "bones": ["jaw?"], "from": "head" },
//!     "tail":  { "bones": ["tail?", "tail_tip?"], "from": "hips" } },
//!   "limbs": {
//!     "fore.l": { "girdle": "scapula.l", "bones": ["upper_arm.l", "forearm.l"], "end": "fore_paw.l",
//!                 "digits": "fore_toes.l?", "pole": "chest", "side": 1,
//!                 "swing": { "pitch": { "from": "z", "per": 0.4, "degrees": -20, "rest": true } } },
//!     "hind.l": { "bones": ["thigh.l", "shin.l", "hock.l"], "end": "hind_paw.l", "pole": "hips", "side": 1 } },
//!   "sockets": { "bell": "bell?" } }
//! ```
//!
//! - **Chains** are runs of bones a posture turns directly: each bone's turn is in model space, or,
//!   with `from`, relative to that bone's posed turn, each after the one before (a tail bends from
//!   the hips, its tip from the tail; a jaw opens from the head). A model that rests bent (a great
//!   ape modelled as it stands, on its knuckles) says so in `rest`: the turns, as a posture would
//!   write them (Euler degrees), its bones already have at rest. Postures then mean the same body
//!   whichever way it was modelled: a turn of nothing holds its trunk upright.
//! - **Limbs** reach their `end` joint for a target by two-bone IK, bending towards a pole (in model
//!   space, or in the frame of the bone `pole` names); a limb of three bones (a hind leg's thigh,
//!   shin and metatarsus) reaches its middle joint for the target less the posture's line of the
//!   last bone. A `girdle` (a collarbone, a shoulder blade) swings with where its limb reaches:
//!   each of its angles (`swing`: `pitch` about X, `yaw` about Y, `roll` about Z, applied yaw,
//!   roll, pitch) is `degrees` times where the target lies from it along `from` in its parent's
//!   frame (less where the end rests, with `rest`), per `per` metres, held within `range`, turned
//!   the other way on the right side (`side` -1) unless `mirror` is false. `digits` (fingers, toes,
//!   a hoof) follow the end.
//! - **Scale**: postures are written for a body whose `joint` is `height` high at rest, and scaled
//!   to this one (none: 1).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::posture::euler;
use crate::math::{Quat, V3};
use crate::recipe::Skeleton;

/// The most bones the chains of one rig may hold together, and the most limbs: a posture's
/// channels are fixed in size, so posing allocates nothing.
pub const MAX_TURNS: usize = 48;
pub const MAX_LIMBS: usize = 6;

/// A rig as data (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigSpec {
    /// The bone whose joint a posture places (the hips).
    pub root: String,
    #[serde(default)]
    pub scale: Option<ScaleSpec>,
    #[serde(default)]
    pub chains: BTreeMap<String, ChainSpec>,
    #[serde(default)]
    pub limbs: BTreeMap<String, LimbSpec>,
    /// Named bones things are hung from or drawn at (a throat sac, a bell, a held bow).
    #[serde(default)]
    pub sockets: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScaleSpec {
    pub joint: String,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChainSpec {
    pub bones: Vec<String>,
    /// The bone the chain bends from (none: its turns are model space).
    #[serde(default)]
    pub from: Option<String>,
    /// The turns its bones have at rest (Euler degrees; none, or fewer than its bones: no turn).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rest: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LimbSpec {
    #[serde(default)]
    pub girdle: Option<String>,
    /// Two bones (upper, lower) or three (upper, lower, and the one the end hangs from).
    pub bones: Vec<String>,
    pub end: String,
    #[serde(default)]
    pub digits: Option<String>,
    /// The bone whose frame the posture's pole is in (none: model space).
    #[serde(default)]
    pub pole: Option<String>,
    /// 1 on the left, -1 on the right.
    #[serde(default = "one")]
    pub side: f32,
    /// How the end turns: to a direction the posture gives (`aim`: a hand put down on its
    /// knuckles), or to a rotation it gives (a foot laid flat).
    #[serde(default)]
    pub aim: bool,
    #[serde(default)]
    pub swing: SwingSpec,
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SwingSpec {
    #[serde(default)]
    pub pitch: Option<Follow>,
    #[serde(default)]
    pub yaw: Option<Follow>,
    #[serde(default)]
    pub roll: Option<Follow>,
}

/// One of a girdle's angles following where its limb reaches.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Follow {
    /// `x`, `y` or `z`: which way of the target's offset (in the girdle's parent's frame) it follows.
    pub from: Axis,
    /// Metres (scaled with the rig) for `degrees`.
    pub per: f32,
    pub degrees: f32,
    #[serde(default = "unit_range")]
    pub range: [f32; 2],
    /// Measured from where the limb's end rests rather than from the girdle.
    #[serde(default)]
    pub rest: bool,
    /// Turned the other way on the right side.
    #[serde(default = "yes")]
    pub mirror: bool,
}

fn unit_range() -> [f32; 2] {
    [-1.0, 1.0]
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn of(self, v: V3) -> f32 {
        match self {
            Axis::X => v.x,
            Axis::Y => v.y,
            Axis::Z => v.z,
        }
    }
}

/// A rig bound to a skeleton: bone indices, the rest pose, and what solving needs.
#[derive(Clone, Debug)]
pub struct Rig {
    pub parents: Vec<Option<usize>>,
    /// Every joint at rest (model space, metres).
    pub rest: Vec<V3>,
    /// How each bone is turned at rest (model space), as its chain's `rest` says or as its parent is:
    /// the frame its postures and its girdles' and poles' directions are in.
    pub stands: Vec<Quat>,
    pub root: usize,
    /// Postures are scaled by this.
    pub scale: f32,
    pub chains: Vec<Chain>,
    pub limbs: Vec<Limb>,
    pub sockets: Vec<(String, Option<usize>)>,
}

/// A chain bound: its bones (none where an optional one is missing) and where its turns start in
/// a posture's [`turns`](super::posture::Posture::turns).
#[derive(Clone, Debug)]
pub struct Chain {
    pub name: String,
    pub bones: Vec<Option<usize>>,
    pub from: Option<usize>,
    pub first: usize,
    /// Its bones' turns at rest, as a posture has them.
    pub rest: Vec<Quat>,
}

#[derive(Clone, Debug)]
pub struct Limb {
    pub name: String,
    pub girdle: Option<usize>,
    /// Two or three bones, then the end.
    pub bones: Vec<usize>,
    pub end: usize,
    pub digits: Option<usize>,
    pub pole: Option<usize>,
    pub side: f32,
    pub aim: bool,
    pub swing: SwingSpec,
    /// Each bone's length (to the next joint, the last to the end).
    pub lengths: Vec<f32>,
}

impl Rig {
    pub fn parse(json: &str, skeleton: &Skeleton) -> Result<Rig, String> {
        let spec: RigSpec = serde_json::from_str(json).map_err(|e| e.to_string())?;
        Rig::bind(&spec, skeleton)
    }

    /// `spec` bound to `skeleton`: an error names every bone it declares and the skeleton lacks.
    pub fn bind(spec: &RigSpec, skeleton: &Skeleton) -> Result<Rig, String> {
        let mut missing = Vec::new();
        let mut find = |name: &str| -> Option<usize> {
            let (name, optional) = match name.strip_suffix('?') {
                Some(n) => (n, true),
                None => (name, false),
            };
            let found = skeleton.find(name);
            if found.is_none() && !optional {
                missing.push(name.to_string());
            }
            found
        };
        let rest: Vec<V3> = skeleton.bones.iter().map(|b| b.at).collect();
        let root = find(&spec.root);
        let scale = match &spec.scale {
            Some(s) => find(&s.joint).map(|j| (rest[j].y / s.height).max(0.1)),
            None => Some(1.0),
        };
        let mut chains = Vec::new();
        let mut first = 0;
        for (name, chain) in &spec.chains {
            let bones: Vec<Option<usize>> = chain.bones.iter().map(|b| find(b)).collect();
            let from = chain.from.as_deref().and_then(&mut find);
            if chain.rest.len() > bones.len() {
                return Err(format!("chain `{name}`: {} turns at rest for {} bones", chain.rest.len(), bones.len()));
            }
            let rest = (0..bones.len()).map(|k| chain.rest.get(k).map_or(Quat::IDENTITY, |t| euler(*t))).collect();
            chains.push(Chain { name: name.clone(), first, from, bones, rest });
            first += chain.bones.len();
        }
        let mut limbs = Vec::new();
        for (name, limb) in &spec.limbs {
            let bones: Vec<Option<usize>> = limb.bones.iter().map(|b| find(b)).collect();
            let end = find(&limb.end);
            let girdle = limb.girdle.as_deref().and_then(&mut find);
            let digits = limb.digits.as_deref().and_then(&mut find);
            let pole = limb.pole.as_deref().and_then(&mut find);
            if !(2..=3).contains(&limb.bones.len()) {
                return Err(format!("limb `{name}`: two or three bones, not {}", limb.bones.len()));
            }
            let (Some(bones), Some(end)) = (bones.into_iter().collect::<Option<Vec<usize>>>(), end) else { continue };
            let joints: Vec<usize> = bones.iter().copied().chain([end]).collect();
            let lengths = joints.windows(2).map(|w| (rest[w[1]] - rest[w[0]]).length()).collect();
            limbs.push(Limb {
                name: name.clone(),
                girdle,
                bones,
                end,
                digits,
                pole,
                side: limb.side,
                aim: limb.aim,
                swing: limb.swing.clone(),
                lengths,
            });
        }
        let sockets = spec.sockets.iter().map(|(name, bone)| (name.clone(), find(bone))).collect();
        if !missing.is_empty() {
            return Err(format!("the skeleton has no {}", missing.join(", ")));
        }
        if first > MAX_TURNS {
            return Err(format!("{first} chain bones, more than {MAX_TURNS}"));
        }
        if limbs.len() > MAX_LIMBS {
            return Err(format!("{} limbs, more than {MAX_LIMBS}", limbs.len()));
        }
        let parents: Vec<Option<usize>> = skeleton.bones.iter().map(|b| b.parent).collect();
        Ok(Rig {
            stands: stands(&parents, &chains),
            parents,
            rest,
            root: root.expect("missing bones are reported"),
            scale: scale.expect("missing bones are reported"),
            chains,
            limbs,
            sockets,
        })
    }

    pub fn chain(&self, name: &str) -> Option<&Chain> {
        self.chains.iter().find(|c| c.name == name)
    }

    /// Where chain `name`'s bone `k` turns in a posture.
    pub fn turn(&self, name: &str, k: usize) -> Option<usize> {
        self.chain(name).filter(|c| k < c.bones.len()).map(|c| c.first + k)
    }

    pub fn limb(&self, name: &str) -> Option<usize> {
        self.limbs.iter().position(|l| l.name == name)
    }

    pub fn socket(&self, name: &str) -> Option<usize> {
        self.sockets.iter().find(|(n, _)| n == name).and_then(|(_, b)| *b)
    }

    /// How many turns its chains hold.
    pub fn turns(&self) -> usize {
        self.chains.iter().map(|c| c.bones.len()).sum()
    }

    /// Joint `bone` at rest, in the postures' units.
    pub fn rest_at(&self, bone: usize) -> V3 {
        self.rest[bone] * (1.0 / self.scale)
    }
}

/// How each bone is turned at rest: a chain's as it says (from the bone it bends from), any other's as
/// its parent's. Parents come before their children in a skeleton.
fn stands(parents: &[Option<usize>], chains: &[Chain]) -> Vec<Quat> {
    let mut stands: Vec<Quat> = Vec::with_capacity(parents.len());
    for (i, parent) in parents.iter().enumerate() {
        let chained = chains.iter().find_map(|c| c.bones.iter().position(|b| *b == Some(i)).map(|k| (c, k)));
        stands.push(match chained {
            Some((chain, k)) => match chain.from {
                None => chain.rest[k],
                Some(from) => chain.rest[..=k].iter().fold(stands[from], |turn, t| turn * *t).normalize(),
            },
            None => parent.map_or(Quat::IDENTITY, |p| stands[p]),
        });
    }
    stands
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::recipe::Bone;

    /// A small four-legged skeleton: hips, spine, chest, neck, head, a tail, and four legs (the
    /// hind ones of three bones).
    pub(crate) fn beast() -> Skeleton {
        let mut bones = Vec::new();
        let add = |name: &str, parent: Option<&str>, at: [f32; 3], bones: &mut Vec<Bone>| {
            let parent = parent.map(|p| bones.iter().position(|b: &Bone| b.name == p).unwrap());
            bones.push(Bone { name: name.into(), parent, at: V3::from(at) });
        };
        add("hips", None, [0.0, 0.74, -0.4], &mut bones);
        add("spine", Some("hips"), [0.0, 0.76, -0.04], &mut bones);
        add("chest", Some("spine"), [0.0, 0.78, 0.3], &mut bones);
        add("neck", Some("chest"), [0.0, 0.86, 0.46], &mut bones);
        add("head", Some("neck"), [0.0, 1.0, 0.66], &mut bones);
        add("tail", Some("hips"), [0.0, 0.76, -0.5], &mut bones);
        for (s, x) in [("l", 0.14f32), ("r", -0.14)] {
            add(&format!("scapula.{s}"), Some("chest"), [x * 0.6, 0.84, 0.36], &mut bones);
            add(&format!("upper_arm.{s}"), Some(&format!("scapula.{s}")), [x, 0.6, 0.44], &mut bones);
            add(&format!("forearm.{s}"), Some(&format!("upper_arm.{s}")), [x, 0.4, 0.32], &mut bones);
            add(&format!("fore_paw.{s}"), Some(&format!("forearm.{s}")), [x, 0.1, 0.34], &mut bones);
            add(&format!("thigh.{s}"), Some("hips"), [x, 0.7, -0.42], &mut bones);
            add(&format!("shin.{s}"), Some(&format!("thigh.{s}")), [x, 0.46, -0.3], &mut bones);
            add(&format!("hock.{s}"), Some(&format!("shin.{s}")), [x, 0.22, -0.48], &mut bones);
            add(&format!("hind_paw.{s}"), Some(&format!("hock.{s}")), [x, 0.05, -0.44], &mut bones);
        }
        Skeleton { bones }
    }

    pub(crate) const BEAST: &str = r#"{
        "root": "hips",
        "scale": { "joint": "chest", "height": 0.78 },
        "chains": {
            "trunk": { "bones": ["hips", "spine", "chest"] },
            "neck": { "bones": ["neck", "head"] },
            "tail": { "bones": ["tail", "tail_tip?"], "from": "hips" } },
        "limbs": {
            "fore.l": { "girdle": "scapula.l", "bones": ["upper_arm.l", "forearm.l"], "end": "fore_paw.l", "pole": "chest",
                        "swing": { "pitch": { "from": "z", "per": 0.4, "degrees": -20, "rest": true, "mirror": false } } },
            "fore.r": { "girdle": "scapula.r", "bones": ["upper_arm.r", "forearm.r"], "end": "fore_paw.r", "pole": "chest", "side": -1,
                        "swing": { "pitch": { "from": "z", "per": 0.4, "degrees": -20, "rest": true, "mirror": false } } },
            "hind.l": { "bones": ["thigh.l", "shin.l", "hock.l"], "end": "hind_paw.l", "pole": "hips" },
            "hind.r": { "bones": ["thigh.r", "shin.r", "hock.r"], "end": "hind_paw.r", "pole": "hips", "side": -1 } },
        "sockets": { "bell": "bell?" } }"#;

    #[test]
    fn a_rig_binds_by_the_names_it_declares() {
        let rig = Rig::parse(BEAST, &beast()).unwrap();
        assert_eq!(rig.limbs.len(), 4);
        assert_eq!(rig.turns(), 7);
        assert_eq!(rig.turn("tail", 1), Some(3), "chains are laid out in name order: neck, tail, trunk");
        assert!(rig.chain("tail").unwrap().bones[1].is_none(), "an optional bone it lacks is left out");
        assert_eq!(rig.limbs[rig.limb("hind.l").unwrap()].lengths.len(), 3);
        assert!((rig.scale - 1.0).abs() < 1e-6);
        assert_eq!(rig.socket("bell"), None);
    }

    #[test]
    fn a_bone_it_declares_and_the_skeleton_lacks_is_an_error() {
        let json = BEAST.replace("\"hips\", \"spine\"", "\"pelvis\", \"spine\"");
        let error = Rig::parse(&json, &beast()).unwrap_err();
        assert!(error.contains("pelvis"), "{error}");
    }
}
