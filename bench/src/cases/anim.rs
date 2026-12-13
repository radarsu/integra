//! integra's side of the `anim.*` cases: skeletal animation on a real skeleton (the sculpted body's
//! joints, the fixture `characters/body.glb`, as integra-model's base recipe takes them), captured
//! motion (`characters/motion/*.json`) and a game's gait and held action (`characters/gait.json`,
//! `actions.json`): the bench's fixtures, snapshots of Shinobi Society's (`fixtures/SOURCES.md`).
//!
//! Competitors animate the same skeleton with the same keyframes: [`fixture_json`] hands them the
//! skeleton (`anim.skeleton`), every clip as per-bone local rotation keys at the clip's own frame
//! times plus the root's translation keys (`anim.clips`), and the figures of `anim.figure`
//! (`anim.figures`). The keys are what integra's own sampling gives at each frame: the clip's
//! canonical rotations made model-space (`Sample::globals`) and bound to this skeleton
//! (`Rig::local_rotations`), so between two keys the only difference is where each engine
//! interpolates (integra: canonical bones, nlerp; the others: skeleton bones, slerp).

use std::sync::OnceLock;

use integra_math::ease::smoothstep;
use integra_model::anim::clip::Sample;
use integra_model::anim::{ActionLayer, ActionSet, Clip, Gait, Heading, Motion, Moveset, Rig};
use integra_model::pose::skinning;
use integra_model::recipe::Bone;
use integra_model::{Files, Pose, Quat, Rigid, Skeleton};
use serde_json::{Value, json};

use crate::{Agree, Case, Rng, Workload, fixture, param};

/// Where the fixtures are (under `bench/fixtures/`).
const CHARACTERS: &str = "characters";
/// The palette's frame step: one 60 Hz frame per run.
pub const DT: f32 = 1.0 / 60.0;
/// Every clip handed to competitors, by the name they use, and its file under `characters/`.
pub const CLIPS: [(&str, &str); 5] = [
    ("idle", "motion/idle.json"),
    ("walk", "motion/walk.json"),
    ("jog", "motion/jog.json"),
    ("run", "motion/run.json"),
    ("carry", "actions/carry.json"),
];
/// The action some figures of `anim.figure` hold (`carry`, an upper-body loop while moving: its
/// lower body goes to locomotion).
const ACTION: &str = "carry";

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "anim.palette",
            title: "100 figures on a sculpted body's skeleton: sample walk and run, blend, skinning palette",
            mechanism: "integra-model Clip::sample + Sample::blend + Rig::local_rotations/transforms + palette",
            params: json!({ "figures": 100 }),
            // Sum of |palette translation| components. Blending walk into run by nlerp (integra,
            // PlayCanvas) or slerp (Bevy, three) moves it by 0.16% (measured: PlayCanvas within
            // 2e-5 of integra, Bevy and three within 1e-7 of each other); half a percent allows that.
            agree: Agree::Relative(5e-3),
            integra: |p| Box::new(Palette::new(param(p, "figures"))),
        },
        Case {
            id: "anim.figure",
            title: "100 figures' full animation frame: gait, held action, foot IK, lean, palette",
            mechanism: "integra-model Heading + Gait::update + ActionLayer + Gait::pose_actions_into + Pose::skinning_into",
            params: json!({ "figures": 100 }),
            // Figures × bones posed: integra does more per figure by design (foot IK, lean,
            // phase-matched cycles), so only the amount of output is compared.
            agree: Agree::Exact,
            integra: |p| Box::new(Figures::new(param(p, "figures"))),
        },
    ]
}

/// What both cases and the fixtures share, loaded once.
struct Shared {
    skeleton: Skeleton,
    rig: Rig,
    clips: Vec<Clip>,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        // The base recipe takes its skeleton from the body's joints, unrenamed, at neutral morphs
        // (`recipe.rs`, "Imported meshes"): the same bones a look on this body is posed with.
        let body =
            integra_model::parse_glb(&fixture::bytes(&format!("{CHARACTERS}/body.glb"))).expect("the body parses");
        let at = body.joint_positions(&vec![0.0; body.morphs.len()]);
        let bones =
            body.joints.iter().zip(at).map(|(j, at)| Bone { name: j.name.clone(), parent: j.parent, at }).collect();
        let skeleton = Skeleton { bones };
        let rig = Rig::bind(&skeleton);
        let clips = CLIPS
            .iter()
            .map(|(_, file)| Clip::parse_any(&fixture::text(&format!("{CHARACTERS}/{file}"))).expect("a clip parses"))
            .collect();
        Shared { skeleton, rig, clips }
    })
}

fn clip(name: &str) -> &'static Clip {
    &shared().clips[CLIPS.iter().position(|(n, _)| *n == name).expect("a known clip")]
}

/// Per figure of `anim.palette`: where in the cycle it starts (a fraction) and how much of the
/// run it blends in. The same numbers on every engine's side (the same [`Rng`]).
pub fn palette_figures(n: usize) -> Vec<(f32, f32)> {
    let mut rng = Rng::new(1);
    (0..n).map(|_| (rng.next() as f32, rng.next() as f32)).collect()
}

/// Advance a clip clock by one frame the way every engine's player does (wrapping a loop).
fn tick(time: &mut f32, duration: f32) {
    *time += DT;
    if *time >= duration {
        *time %= duration;
    }
}

/// The palette translation's components, summed as magnitudes: the check value of `anim.palette`.
fn translation_sum(palette: &[Rigid]) -> f64 {
    palette.iter().map(|m| (m.translation.x.abs() + m.translation.y.abs() + m.translation.z.abs()) as f64).sum()
}

/// `anim.palette`: per figure, sample walk and run at its own clocks, blend them by its weight,
/// bind the result to the skeleton and make every bone's skinning transform (rest model space →
/// posed model space), as `Pose::skinning_into` does, into one palette buffer for all figures:
/// what each engine's renderer uploads (integra: rotation and translation; Bevy, three.js and
/// PlayCanvas: a 4×4 matrix).
struct Palette {
    figures: Vec<(f32, f32, f32)>,
    walk: &'static Clip,
    run: &'static Clip,
    a: Sample,
    b: Sample,
    locals: Vec<Quat>,
    transforms: Vec<Rigid>,
    palette: Vec<Rigid>,
}

impl Palette {
    fn new(n: usize) -> Palette {
        let (walk, run) = (clip("walk"), clip("run"));
        let figures = palette_figures(n)
            .into_iter()
            .map(|(phase, w)| (phase * walk.duration(), phase * run.duration(), w))
            .collect();
        let bones = shared().skeleton.bones.len();
        Palette {
            figures,
            walk,
            run,
            a: Sample::default(),
            b: Sample::default(),
            locals: Vec::with_capacity(bones),
            transforms: Vec::with_capacity(bones),
            palette: vec![Rigid::IDENTITY; n * bones],
        }
    }
}

impl Workload for Palette {
    fn run(&mut self) -> f64 {
        let Shared { rig, .. } = shared();
        let bones = rig.rest.len();
        let (walk_duration, run_duration) = (self.walk.duration(), self.run.duration());
        for (f, (walk_time, run_time, weight)) in self.figures.iter_mut().enumerate() {
            tick(walk_time, walk_duration);
            tick(run_time, run_duration);
            self.walk.sample(*walk_time, &mut self.a);
            self.run.sample(*run_time, &mut self.b);
            self.a.blend(&self.b, *weight);
            rig.local_rotations(&self.a.globals(), &mut self.locals);
            rig.transforms(&self.locals, self.a.root * rig.leg_length, &mut self.transforms);
            for ((out, t), rest) in self.palette[f * bones..][..bones].iter_mut().zip(&self.transforms).zip(&rig.rest) {
                *out = skinning(t, *rest);
            }
        }
        translation_sum(&self.palette)
    }
}

/// One figure of `anim.figure`: how it moves, all engines alike.
#[derive(Clone, Copy, Debug)]
pub struct FigureSpec {
    /// Ground speed, m/s (0: standing).
    pub speed: f32,
    /// How fast where it heads turns, rad/s (0: straight on).
    pub turn: f32,
    /// Holds the action ([`ACTION`]) over its locomotion.
    pub action: bool,
    /// Where in its cycles it starts (a fraction).
    pub phase: f32,
}

pub fn figure_specs(n: usize) -> Vec<FigureSpec> {
    let mut rng = Rng::new(2);
    (0..n)
        .map(|i| FigureSpec {
            // From standing to a full run, a tenth of them standing.
            speed: if i % 10 == 0 { 0.0 } else { rng.range(0.6, 7.0) as f32 },
            turn: if i % 4 == 1 { rng.range(-2.0, 2.0) as f32 } else { 0.0 },
            action: i % 3 == 2,
            phase: rng.next() as f32,
        })
        .collect()
}

/// Weights of idle, walk, jog and run at `speed` for competitors' blends, the way integra's
/// gait style weighs them (`locomotion.rs`, `cycle_weights`: idle fades out by half the walk's speed,
/// then neighbouring cycles cross-fade between their speeds).
fn cycle_weights(moveset: &Moveset, speed: f32) -> [f32; 4] {
    let speeds: Vec<f32> = moveset.cycles.iter().map(|c| c.1).collect();
    let idle = 1.0 - smoothstep(0.05, 0.5 * speeds[0].max(0.1), speed);
    let mut w = [idle, 1.0 - idle, 0.0, 0.0];
    for i in 0..speeds.len() - 1 {
        if speed > speeds[i] {
            let t = smoothstep(speeds[i], speeds[i + 1], speed);
            w[1..].fill(0.0);
            w[1 + i] = (1.0 - idle) * (1.0 - t);
            w[2 + i] = (1.0 - idle) * t;
        }
    }
    w
}

fn files() -> impl Files {
    |path: &str| fixture::read(path).and_then(|b| String::from_utf8(b).ok())
}

fn moveset() -> Moveset {
    Moveset::load(&format!("{CHARACTERS}/gait.json"), &files()).expect("the gait loads")
}

struct Figure {
    spec: FigureSpec,
    heading: Heading,
    /// Where it heads (turning figures turn it).
    target: f32,
    gait: Gait,
    actions: ActionLayer,
    pose: Pose,
    scratch: Vec<Rigid>,
    /// Its bones posed and its skinning palette, kept from frame to frame as the client keeps them.
    joints: Vec<Rigid>,
    palette: Vec<Rigid>,
}

/// `anim.figure`: what a browser client does per figure per frame (as Shinobi Society's posing its
/// cast does): turn the heading towards where it heads, advance the gait (speed, cadence,
/// acceleration lean, cuts), advance its action layer, pose locomotion plus the masked action
/// with procedural lean, look and foot IK, and make the skinning palette.
struct Figures {
    moveset: Moveset,
    set: ActionSet,
    figures: Vec<Figure>,
}

impl Figures {
    fn new(n: usize) -> Figures {
        let Shared { skeleton, rig, .. } = shared();
        let moveset = moveset();
        let set = ActionSet::load(&format!("{CHARACTERS}/actions.json"), &files()).expect("the actions load");
        let action = set.index(ACTION).expect("the action is in the set");
        let figures = figure_specs(n)
            .into_iter()
            .map(|spec| {
                let mut gait = Gait::default();
                gait.phase = spec.phase;
                // Up to speed already: the figure is mid-stride, not starting off.
                gait.speed = spec.speed;
                let mut actions = ActionLayer::default();
                if spec.action {
                    actions.hold(Some(action), &set);
                }
                let mut figure = Figure {
                    spec,
                    heading: Heading::new(0.0),
                    target: 0.0,
                    gait,
                    actions,
                    pose: Pose::rest(skeleton),
                    scratch: Vec::new(),
                    joints: Vec::new(),
                    palette: Vec::new(),
                };
                // Settle (untimed): springs, blends and foot locks in their running state.
                for _ in 0..30 {
                    figure.frame(rig, &moveset, &set, skeleton);
                }
                figure
            })
            .collect();
        Figures { moveset, set, figures }
    }
}

impl Figure {
    fn frame(&mut self, rig: &Rig, moveset: &Moveset, set: &ActionSet, skeleton: &Skeleton) -> usize {
        self.target += self.spec.turn * DT;
        let before = self.heading.yaw;
        self.heading.update(DT, Some(self.target), &moveset.style, 1.0);
        let turn_rate =
            (self.heading.yaw - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        let motion = Motion {
            speed: self.spec.speed,
            velocity: [0.0, self.spec.speed],
            vertical_speed: 0.0,
            grounded: true,
            turn_rate: turn_rate / DT,
            height: 0.0,
            look: [0.0, 0.0],
        };
        self.gait.update(DT, motion, rig, moveset);
        self.actions.update(DT, self.spec.speed, 0.0, set, |_| {});
        self.gait.pose_actions_into(
            rig,
            moveset,
            Some((&self.actions, set)),
            &integra_model::anim::locomotion::flat_ground,
            &mut self.pose,
            &mut self.scratch,
        );
        self.pose.skinning_into(skeleton, &mut self.joints, &mut self.palette);
        self.palette.len()
    }
}

impl Workload for Figures {
    fn run(&mut self) -> f64 {
        let Shared { skeleton, rig, .. } = shared();
        let mut bones = 0;
        for figure in &mut self.figures {
            bones += figure.frame(rig, &self.moveset, &self.set, skeleton);
        }
        bones as f64
    }
}

/// A clip as competitors take it: per bone that the clip moves (the skeleton's canonical bones),
/// its local rotation at every frame time (plus the first again at the end of a loop, so the wrap
/// interpolates as integra's does), and the root bones' translations.
fn clip_json(clip: &Clip) -> Value {
    let Shared { rig, .. } = shared();
    let keys = clip.frames + usize::from(clip.looping);
    let times: Vec<f32> = (0..keys).map(|f| f as f32 / clip.fps).collect();
    let bones = rig.rest.len();
    let mut rotations: Vec<Vec<f32>> = vec![Vec::with_capacity(keys * 4); bones];
    let mut previous = vec![Quat::IDENTITY; bones];
    let mut root = Vec::with_capacity(keys * 3);
    let mut locals = Vec::new();
    for f in 0..keys {
        let frame = f % clip.frames;
        let mut sample = Sample::default();
        for (track, slot) in sample.rotations.iter_mut().enumerate() {
            *slot = clip.rotation(frame, track);
        }
        sample.root = clip.root[frame];
        rig.local_rotations(&sample.globals(), &mut locals);
        for (b, q) in locals.iter().enumerate() {
            // Keep neighbouring keys on one hemisphere, so every interpolation takes the short way.
            let q = if q.dot(previous[b]) < 0.0 { Quat { x: -q.x, y: -q.y, z: -q.z, w: -q.w } } else { *q };
            previous[b] = q;
            rotations[b].extend([q.x, q.y, q.z, q.w]);
        }
        let offset = sample.root * rig.leg_length;
        root.extend([offset.x, offset.y, offset.z]);
    }
    let tracks: Vec<Value> = (0..bones)
        .filter(|&b| rig.canonical[b].is_some())
        .map(|b| json!({ "bone": b, "rotations": rotations[b] }))
        .collect();
    json!({ "name": clip.name, "duration": clip.duration(), "looping": clip.looping, "times": times, "tracks": tracks, "root": root })
}

/// Data this group's competitor sides need from integra's side, as JSON, by name (see
/// `cases::fixture_json`):
///
/// - `anim.skeleton`: `{ bones: [{ name, parent, rest: [x, y, z] }] }`, rest joints in model space
///   (rest orientations are the identity), parents before children; plus `lower`, the bones an
///   upper-body action leaves to locomotion (hips, legs).
/// - `anim.clips`: `{ <name>: { duration, looping, times, tracks: [{ bone, rotations }], root } }`
///   for every clip in [`CLIPS`]: `rotations` are `x, y, z, w` per key, `root` the offset added
///   to every root bone's rest joint, `x, y, z` per key.
/// - `anim.palette`: per figure `[phase, run weight]`.
/// - `anim.figures`: per figure `{ speed, turn, action, phase, weights: [idle, walk, jog, run] }`.
pub fn fixture_json(name: &str) -> Option<String> {
    let value = match name {
        "anim.skeleton" => {
            let Shared { skeleton, rig, .. } = shared();
            let bones: Vec<Value> = skeleton
                .bones
                .iter()
                .map(|b| json!({ "name": b.name, "parent": b.parent, "rest": [b.at.x, b.at.y, b.at.z] }))
                .collect();
            // As an upper-body action masks them (`ActionLayer`: the root and the legs while moving).
            let lower: Vec<usize> =
                (0..skeleton.bones.len()).filter(|&b| rig.canonical[b].is_some_and(|c| c == 0 || c >= 17)).collect();
            json!({ "bones": bones, "lower": lower })
        }
        "anim.clips" => {
            let clips: serde_json::Map<String, Value> =
                CLIPS.iter().map(|(name, _)| (name.to_string(), clip_json(clip(name)))).collect();
            Value::Object(clips)
        }
        "anim.palette" => json!(palette_figures(1000).iter().map(|(p, w)| [p, w]).collect::<Vec<_>>()),
        "anim.figures" => {
            let moveset = moveset();
            let figures: Vec<Value> = figure_specs(1000)
                .iter()
                .map(|s| {
                    json!({ "speed": s.speed, "turn": s.turn, "action": s.action, "phase": s.phase,
                            "weights": cycle_weights(&moveset, s.speed) })
                })
                .collect();
            json!(figures)
        }
        _ => return None,
    };
    Some(value.to_string())
}
