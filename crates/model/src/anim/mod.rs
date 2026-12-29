//! Animation for any skeleton: rigs as data, postures solved by IK, data-driven animation graphs
//! with inertialized transitions, procedural nodes (chain IK, look-at chains, springs, hit
//! reactions, N-legged locomotion); and, as one rig profile on top, the canonical humanoid's
//! motion capture: BVH import, retargeting onto any skeleton that names its bones like the
//! [`humanoid`] rig, clip playback and the locomotion that blends it.
//!
//! **Any skeleton** (ozz's runtime skeleton and pose, Unreal's AnimGraph and IK Rig, Unity's
//! Animation Rigging, in this engine's terms):
//!
//! ```text
//! once per model:   rig.json ──bind(Skeleton)──► rig::Rig          chains, limbs, girdles, poles, sockets, scale
//!                   graph.json ──compile(Rig)──► graph::Graph      params, layers, states, blends, key poses, curves
//! every frame:      game state ──params──► Graph::step ──► Machine (which state, what changed)
//!                   Graph::evaluate (key poses, sequences, blend spaces, the game's nodes) ──► posture::Posture
//!                   + react::ChainReaction + inertia::Inertia ──► posture::Solver ──► Pose ──► skinning
//!                   Graph::sample (named curves by state and condition) ──► what the game lights by them
//! ```
//!
//! - [`rig`]: a rig as data, bound by declared names (never guessed): chains a posture turns,
//!   limbs reaching by IK with girdles that swing with them, three-bone legs, sockets.
//! - [`posture`]: [`posture::Posture`] (where the root is, how chains turn, where limbs reach,
//!   lying over), channel-by-channel blending, the generic solver, key poses as data
//!   ([`posture::KeyPose`], [`posture::Poses`]; `KeyPose::capture` turns a posture made in code
//!   into data).
//! - [`graph`]: state machines over typed params (bools, floats, ints, enums, triggers), in
//!   layers with masks; states play key poses, sequences, blend spaces or the game's own nodes.
//! - [`inertia`]: inertialized transitions (Bollo, GDC 2016) over postures, per channel group.
//! - [`legs`]: procedural locomotion for any number of legs (gait patterns of per-leg strike
//!   offsets and duty factors, strides, swing arcs, footfalls, feet planted on the ground with the
//!   body fitted to them) and a legless body's trail.
//! - [`chain`]: FABRIK and CCD chain IK, weighted look-at chains, spring-damped secondary
//!   motion, a chain laid along a path with parallel-transported frames. [`ik`]: two-bone IK.
//! - [`procedural`]: procedural touches over any rig's posture, as data: feet set on the ground
//!   under them and the body tilted to stand on them, chains on springs, a chain looking at a point.
//! - [`react`]: hit reactions as springs kicked by blows: over any rig's chains
//!   ([`react::ChainReaction`]) and the humanoid's ([`Reaction`]), on one spring core.
//! - [`tumble`]: a body thrown through the air turning about its centre of mass, pitch and roll
//!   fitted every frame so it lies as it should exactly as it touches down ([`Tumble`]).
//! - [`ragdoll`]: a body gone limp over any skeleton: its bones rigid bodies jointed and limited
//!   as data, falling, tumbling and settling on the ground, its pose rebuilt from them
//!   ([`Ragdoll`]); begun from an animated pose and its motion, and asleep once it lies still.
//! - [`clip`]: clips over any skeleton: its bones' tracks stored ozz-style, structure of arrays
//!   four tracks to a group ([`SoaQuat`](crate::math::SoaQuat)), sampled four at a time into a
//!   [`Sample`] as long as the skeleton ([`Clip::from_file_on`], [`Sample::pose_into`]); the
//!   humanoid's clips are one profile of it. Root motion extraction ([`Clip::root_motion`]).
//! - [`figure`]: a humanoid driven through the stack ([`Figure`]): facing with momentum, going any
//!   way while facing one (hips turned into it, the trunk back, backpedalling), gait, actions.
//!
//! **The humanoid profile** (motion capture on the canonical humanoid's bones):
//!
//! ```text
//! offline:  capture.bvh ──import──► clip.json         canonical humanoid, 30 fps, quantised,
//!                                                      loop trimmed, root motion → speed, contacts
//! runtime:  style.json + clips ──load──► Moveset       (once per game)
//!           Skeleton ──bind──► Rig                     (once per character model)
//!           Motion ──update──► Gait ──pose(Rig)──► Pose ──► skinning   (every frame)
//! ```
//!
//! - [`bvh`]: the file format. [`import`]: BVH → [`ClipFile`] (`integra model import-bvh`, from a
//!   manifest listing source files, frame ranges and loop settings).
//! - [`humanoid`]: the canonical rig and [`Rig`], a skeleton bound to it by bone directions (any
//!   rest pose, any proportions, missing bones folded into their parents).
//! - [`hands`]: a hand's fingers, on a skeleton that has them ([`Hand`], [`Shape`]): shaped by an
//!   action, else read off how far the canonical `fingers` bone is curled.
//! - [`clip`]: the clip format and sampling (the humanoid's tracks its [`BONES`](humanoid::BONES)).
//! - [`locomotion`]: [`Gait`] (per character state), [`Motion`] (what it reads each frame),
//!   [`GaitStyle`] (a game's tuning, JSON), [`Moveset`] (a style with its clips loaded) and
//!   [`Heading`] (the facing, turned with momentum towards where the character heads).
//!
//! - [`keyframe`]: authored JSON key poses (local degrees, model-space limb directions and twist,
//!   or intent: hands and feet reached to points, the weight placed between the feet, a point
//!   looked at; easing, root and contact keys, named events), compiled to the same [`Clip`] by
//!   passes that move them as a body moves: [`anatomy`] (upper arms and thighs rolled so elbows
//!   and knees bend about their hinges, whatever `twist` they were given), [`flow`] (each joint
//!   on its own curve through its keys, the hips leading and the hands following) and
//!   [`dynamics`] (drag, overshoot and settling; a held pose's weight brought back over its feet;
//!   planted feet held; flight that keeps its path and its angular momentum), on the
//!   reference [`body`] (joints, segment masses, inertia, support). A [`Track`] is a motion laid
//!   open as frames for them.
//! - [`critic`]: what numbers can say about a motion (joints moving in unison, whole-body stops,
//!   velocity breaks, balance, flight, planted feet, joint limits), as findings an author acts on:
//!   `integra model critique`.
//! - [`react`]: [`Reaction`], a figure's hit reaction: damped springs kicked by a blow, bending
//!   the upper body along the push (twisting it for a push from the side, the arms lagging),
//!   added over the finished pose with the feet kept planted; tuned by [`ReactSpec`] (JSON).
//! - [`secondary`]: [`Secondary`], the inertia of being carried through the world: springs that
//!   follow the figure's own acceleration and yaw acceleration (never the pose's motion), swinging
//!   the arms and swaying the torso and head over the finished pose; tuned by [`SecondarySpec`].
//! - [`action`]: shared [`ActionSet`] clips and tuning; per-figure [`ActionLayer`] supports
//!   masked one-shots over sustained loops, rate, blend in/out, event crossings and priority
//!   interruption. Per-bone weights are explicit (not inherited); moving-lower weights release
//!   the root and legs to locomotion, compensating missing hip rotation at the spine so a
//!   running gait cannot tip an upper-body strike down. No per-frame allocation after pose buffers warm up.
//!   A pose being replaced keeps its momentum: it coasts on at the velocity it had, dying away,
//!   under an eased fade, so chained actions do not stop and start at each switch.
//!
//! An action set is a JSON object of names to specs, e.g.
//! `{"wave":{"clip":"wave.json","blend_in":0.04,"blend_out":0.15,"priority":10,"moving_lower":0}}`.
//! Load it with `ActionSet::load(path, files)` once. `play(index, set)` starts a shot
//! (`play_fitted(index, set, fit)`: fitted to fill a span exactly, its contact frame on a moment);
//! `hold(Some(index), set)` maintains a loop without restarting it, `hold(None, set)` fades it out.
//! `update(dt, speed, set, |event| ...)` emits borrowed event names once per crossing.
//! `gait.pose_actions_into(rig, moveset, Some((&layer, set)), pose, scratch)` applies actions
//! before procedural lean, look-at and foot IK; locomotion lean, sprint arms and airborne flail yield to masked
//! bones. `layer.playing()` is the one-shot playing and its clip time. A hit reaction goes on last:
//! `reaction.hit(push, height, &spec)` when a blow lands, `reaction.update(dt, &spec)` every frame,
//! `reaction.apply(rig, pose, &spec)` after posing. Cloth consumes the final skinning as usual.
//! Animation events are presentation only.
//!
//! A style, with clip paths relative to it (every field is optional; see [`GaitStyle`]):
//!
//! ```json
//! { "idle": "motion/idle.json",
//!   "cycles": [ { "clip": "motion/walk.json", "speed": 1.6 },
//!               { "clip": "motion/run.json", "speed": 6.5, "lean": -0.12 } ],
//!   "jump": "motion/jump.json", "run_jump": "motion/run-jump.json", "jump_speed": 12.0,
//!   "sprint_from": 8, "sprint_speed": 13, "sprint_lean": 0.6, "sprint_arms_back": 1,
//!   "air_tuck": 0.7, "look": 0.6,
//!   "posture": { "chest": 0.1, "neck": 0.12, "shoulders_back": 0.08 },
//!   "hands": { "curl": 0.85, "thumb": 0.6 } }
//! ```
//!
//! `posture` ([`Posture`]) is carriage layered over every clip: captured performers bring their own
//! slouch, and an open, upright posture is much of what makes a figure attractive. `hands`
//! ([`Hands`]) relaxes the hands under every clip (actions bring their own).
//!
//! A style may build on another: `{ "include": "gait.json", "idle": "motion/idle-female.json",
//! "posture": { "shoulders_back": 0.12 } }` is that style with its own standing loop and its
//! shoulders drawn back, everything else (and the rest of `posture`) as included.
//!
//! Per frame, for each character:
//!
//! ```ignore
//! let before = heading.yaw;
//! heading.update(dt, Some(where_it_heads), &moveset.style, 1.0); // the model's placement turns by heading.yaw
//! let turn_rate = wrap(heading.yaw - before) / dt;
//! let velocity = [left, forward]; // ground velocity in the model's frame
//! gait.update(dt, Motion { speed, velocity, vertical_speed, grounded, turn_rate, ground: 0.0, height, look }, &rig, &moveset);
//! gait.pose_into(&rig, &moveset, &mut pose, &mut scratch); // pose.skinning_into(..) for the GPU
//! ```

pub mod accent;
pub mod action;
pub mod anatomy;
pub mod bend;
pub mod body;
pub mod bvh;
pub mod chain;
pub mod clip;
pub mod critic;
pub mod dynamics;
pub mod figure;
pub mod flow;
pub mod graph;
pub mod hands;
pub mod humanoid;
pub mod ik;
pub mod import;
pub mod inertia;
pub mod keyframe;
pub mod legs;
pub mod locomotion;
pub mod posture;
pub mod procedural;
pub mod ragdoll;
pub mod react;
pub mod rig;
pub mod secondary;
pub mod track;
pub mod tumble;
pub mod whip;

pub use action::{ActionLayer, ActionSet, ActionSpec, Fit};
pub use body::Body;
pub use bvh::Bvh;
pub use clip::{Clip, ClipFile, Sample};
pub use figure::{Figure, Going, StrafeStyle};
pub use hands::{Hand, Shape};
pub use humanoid::Rig;
pub use keyframe::KeyframeFile;
pub use locomotion::{CycleStyle, Gait, GaitStyle, Hands, Heading, Motion, Moveset, Posture, SETTLE_STEP};
pub use ragdoll::{Ragdoll, RagdollSpec};
pub use react::{ReactSpec, Reaction};
pub use secondary::{Secondary, SecondarySpec};
pub use track::Track;
pub use tumble::{Air, Lie, Tumble, TumbleSpec};
