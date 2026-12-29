//! Locomotion from motion-captured clips: idle, walk, run, sprint, jump, fall and land, driven by
//! nothing but how the character moves ([`Motion`]), tuned by a game's [`GaitStyle`].
//!
//! - **Cycles** (walk, jog, run, ...) are blended by ground speed and kept in step: they share one
//!   normalised gait phase (0: left foot strikes, 0.5: right foot strikes), each clip warped so
//!   its own strikes land there. The phase advances with distance covered, so planted feet do
//!   not slide: cadence = speed / stride. Beyond the fastest cycle's natural speed, strides
//!   lengthen (feet reach further, by IK) up to [`GaitStyle::max_stride`], cadence takes the rest.
//!   The idle and the cycles cross-fade over a quarter of a second ([`IDLE_BLEND_RATE`]), and a
//!   cycle starts from the idle's own footing ([`START_PHASE`]: the left foot ahead, the right
//!   lifting first), so starting and stopping never pop. Coming to a stand, a foot planted well off
//!   the stance's mark ([`SETTLE_STEP`]) steps there, one foot at a time, instead of standing
//!   mid-stride where the stop left it; so does turning on the spot.
//! - **Air**: leaving the ground with upward speed plays a jump (standing or running, by ground
//!   speed), the airborne part indexed by vertical speed (rising → apex → falling); walking off a
//!   ledge falls with the descending half. A jump pushes off first: the body already flies, so the
//!   figure is drawn below it, feet held on the ground they left, legs bending in a blink and then
//!   driving out, arms swept back, and it catches up with the body in an explosive leap along a
//!   body line tilted the way it faces; from there the jump clip carries it (authored key poses
//!   timed in jump progress give a stylised leap). Landing plays the clip's touchdown, as hard as
//!   the fall was, fading back into locomotion.
//! - **Procedural layers**: the body tilts into its acceleration (forwards on a start, back into a
//!   skid on a stop, into the curve of a turn), on a spring so it follows through, pivoting about
//!   the feet. A cut (a hard change of velocity, or a fast spin) drops the hips into a crouch and
//!   bends the spine; driving out of it sweeps the arms back and quickens the steps; the chest and
//!   head lead a turn. The sprint sweeps the arms back and leans hard (all tuned in the
//!   style), breathing, a head/chest look-at, relaxed hands (the fingers curled, the thumb drawn
//!   in, under every clip) and two-bone foot IK onto the ground under each foot (soft near full
//!   stretch, so a straight knee never pops out), the hips lowered for a foot that must reach down
//!   (a slope, a kerb).
//! - **Heading**: [`Heading`] turns the facing towards where the character heads with momentum (a
//!   damped spring on the yaw), so a reversal is one committed spin, not a dither at 180°.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use integra_math::ease::{approach, smoothstep};
use integra_math::trig::wrap_angle;
use serde::{Deserialize, Serialize};

use super::clip::{Clip, Sample};
use super::humanoid::{BONE_COUNT, Rig, bone};
use super::ik;
use crate::math::{Quat, Rigid, V3};
use crate::pose::Pose;
use crate::recipe::{Files, join};

/// A locomotion cycle in a style: its clip, and the ground speed (m/s) at which it is fully
/// weighted. Between two cycles' speeds they blend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleStyle {
    pub clip: String,
    pub speed: f32,
    /// Extra forward tilt of the whole body (about the feet) while this cycle plays, radians
    /// (negative: more upright than the capture).
    #[serde(default)]
    pub lean: f32,
}

/// How a character moves: which clips, and the numbers for the procedural layers. Clip paths are
/// relative to the style file that names them. Angles in radians, speeds in m/s. A style file
/// may `include` another (a path relative to it) and set only what differs: its fields over the
/// included one's, `posture` and `hands` field by field (see [`Moveset::load`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GaitStyle {
    pub note: String,
    /// Standing loop.
    pub idle: Option<String>,
    /// Locomotion cycles, slowest first.
    pub cycles: Vec<CycleStyle>,
    /// One-shot clips with `takeoff` and `touchdown` events: standing and running jumps (motion
    /// captured, or authored key poses timed in jump progress: 0 take-off, 1 back at its height).
    pub jump: Option<String>,
    pub run_jump: Option<String>,
    /// Ground speed at take-off from which the running jump has fully replaced the standing one.
    pub run_jump_speed: f32,
    /// A typical jump's upward speed: vertical speed is read relative to it in the air.
    pub jump_speed: f32,
    /// How long a landing takes to fade back into locomotion, seconds.
    pub land_seconds: f32,
    /// Beyond the fastest cycle's natural speed, strides grow by up to this factor.
    pub max_stride: f32,
    /// How much of an over-speed goes into stride rather than cadence (0..1).
    pub stride_share: f32,
    /// Body tilt per m/s² of forward acceleration, and banking per m/s² of sideways acceleration
    /// (in a curve: speed × turn rate), both capped at `lean_max`.
    pub lean_accel: f32,
    pub lean_turn: f32,
    pub lean_max: f32,
    /// The tilt follows that target as a damped spring: natural frequency (1/s) and damping ratio
    /// (1: no overshoot; lower rocks past upright as the push ends, as a body's momentum does).
    pub lean_spring: f32,
    pub lean_damping: f32,
    /// Cuts: horizontal acceleration (m/s²) and turn rate (rad/s) at which a cut is at its
    /// fullest (from about a third of either it begins).
    pub cut_accel: f32,
    pub cut_spin: f32,
    /// At the fullest cut the hips drop this far (leg lengths; foot IK bends the knees) and the
    /// spine bends forward this much (radians).
    pub cut_crouch: f32,
    pub cut_bend: f32,
    /// Driving forward out of a cut or a standing start (the tilt forward, relative to
    /// `lean_max`): arms sweep back this much (0..1, as `sprint_arms_back`), and steps quicken
    /// and shorten by up to this fraction.
    pub drive_arms: f32,
    pub drive_steps: f32,
    /// The chest and head lead a turn by this many seconds of it.
    pub turn_lead: f32,
    /// How [`Heading`] turns the facing: natural frequency (1/s) and damping ratio.
    pub heading_rate: f32,
    pub heading_damping: f32,
    /// The sprint: from `sprint_from` to `sprint_speed` the body leans `sprint_lean`
    /// forward and the arms sweep back (`sprint_arms_back`: 0 keeps the clip's swing, 1 trails
    /// them straight back).
    pub sprint_from: f32,
    pub sprint_speed: f32,
    pub sprint_lean: f32,
    pub sprint_arms_back: f32,
    /// A jump taken at a sprint (a bound) keeps this share (0..1) of the sprint's lean and
    /// swept-back arms through the air, by its ground speed at take-off.
    pub sprint_air: f32,
    /// Legs fold up towards a jump's apex: hip and knee bend at the top, radians.
    pub air_tuck: f32,
    /// A jump's push-off (a launch of at least 3/4 of `jump_speed`: the body already flies):
    /// the hips drop `jump_crouch` leg lengths over `jump_load` seconds with the spine folding
    /// `jump_fold` radians and the feet held on the ground they left, the legs drive out over
    /// `jump_push` seconds, and the figure, drawn below the body until then, catches up with it
    /// over `jump_catch` seconds: a quick bend, then an explosive leap. 0 `jump_crouch`: none.
    pub jump_crouch: f32,
    pub jump_fold: f32,
    pub jump_load: f32,
    pub jump_push: f32,
    pub jump_catch: f32,
    /// The leap: the body line tilts `jump_lean` radians into the way it faces (and
    /// `jump_lean_speed` more per m/s it moves that way) while it drives up, and the arms sweep
    /// back (0..1, as `sprint_arms_back`) through the push-off, handing over to the jump clip's
    /// as the figure catches up with the body.
    pub jump_lean: f32,
    pub jump_lean_speed: f32,
    pub jump_arms: f32,
    /// Breathing: chest rise in radians (heavier after running).
    pub breath: f32,
    /// How far the head and chest follow [`Motion::look`] (0..1).
    pub look: f32,
    /// How much of the clips' clavicle (`shoulder`) rotation the skeleton follows (0..1). Capture
    /// skeletons place the clavicle loosely, so following it fully can shrug a body whose
    /// shoulder bones sit anatomically; the arms keep the clip's direction either way.
    pub clavicle: f32,
    /// How much the shoulders go with the arms (0: not at all, 1: as a body's do), whatever a
    /// pose's source: a shoulder rises with an arm raised above where it rests and sinks a little
    /// with one lowered (a third of the arm's angle), and goes forward with a reach and back with
    /// an arm drawn back (a quarter). The arm keeps its direction; only the shoulder joint moves,
    /// by a few centimetres. Two hands on one hilt switch it off, so the grip never tears.
    pub shoulder_rhythm: f32,
    /// Keep planted feet on the ground (and reaching for longer strides).
    pub foot_ik: bool,
    /// Carriage over every clip: how the character holds itself (see [`Posture`]).
    pub posture: Posture,
    /// Relaxed hands under every clip (see [`Hands`]).
    pub hands: Hands,
    /// Going a way other than it faces: hips turned into it, the trunk back, backpedalling (see
    /// [`StrafeStyle`](super::figure::StrafeStyle)).
    pub strafe: super::figure::StrafeStyle,
}

/// Relaxed hands, in place of the clips' own: captures barely record fingers and most rigs
/// rest with them straight and spread, which reads as tense or limp. A relaxed hand curls its
/// fingers towards the palm and draws its thumb in. Radians; 0 keeps the clips' hands. Actions
/// blend over it with their own hands, and the fingers ease open a touch on each in-breath.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hands {
    /// The fingers curled towards the palm at the knuckles.
    pub curl: f32,
    /// The thumb drawn in across the palm and bent towards the fingers.
    pub thumb: f32,
}

/// Carriage, layered over every clip on the ground: motion capture brings its performer's own
/// habits (a forward head, a sunken chest, rounded shoulders), which read as tired or shy. A
/// confident, open posture is a large part of how attractive a figure reads, so a style can lift
/// it once for every clip. Radians; 0 keeps the clips as they are. Torso actions and the air
/// fade it out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Posture {
    /// The chest lifted (spine and chest extended); the neck and head take it back, so the gaze
    /// stays where it was.
    pub chest: f32,
    /// The head carried back over the shoulders: the neck straightens and the head tips forward
    /// as much, so the face stays level.
    pub neck: f32,
    /// Shoulders drawn back (clavicles retracted) and down (depressed).
    pub shoulders_back: f32,
    pub shoulders_down: f32,
    /// Standing still, the weight settles onto one leg (contrapposto): the pelvis tilts down
    /// towards the free leg (whose knee then bends, by foot IK) and the shoulders tilt back the
    /// other way. Fades out as the character moves.
    pub contrapposto: f32,
}

impl Default for GaitStyle {
    fn default() -> GaitStyle {
        GaitStyle {
            note: String::new(),
            idle: None,
            cycles: Vec::new(),
            jump: None,
            run_jump: None,
            run_jump_speed: 4.0,
            jump_speed: 8.0,
            land_seconds: 0.4,
            max_stride: 1.3,
            stride_share: 0.5,
            lean_accel: 0.012,
            lean_turn: 0.012,
            lean_max: 0.3,
            lean_spring: 8.0,
            lean_damping: 1.0,
            cut_accel: 50.0,
            cut_spin: 20.0,
            cut_crouch: 0.0,
            cut_bend: 0.0,
            drive_arms: 0.0,
            drive_steps: 0.0,
            turn_lead: 0.0,
            heading_rate: 16.0,
            heading_damping: 0.8,
            sprint_from: 8.0,
            sprint_speed: 12.0,
            sprint_lean: 0.5,
            sprint_arms_back: 0.0,
            sprint_air: 0.0,
            air_tuck: 0.0,
            jump_crouch: 0.0,
            jump_fold: 0.0,
            jump_load: 0.04,
            jump_push: 0.04,
            jump_catch: 0.12,
            jump_lean: 0.0,
            jump_lean_speed: 0.0,
            jump_arms: 0.0,
            breath: 0.02,
            look: 0.0,
            clavicle: 1.0,
            shoulder_rhythm: 0.0,
            foot_ik: true,
            posture: Posture::default(),
            hands: Hands::default(),
            strafe: super::figure::StrafeStyle::default(),
        }
    }
}

impl GaitStyle {
    /// Seconds from leaving the ground until a jump's feet let go of it (the push-off).
    fn jump_lift(&self) -> f32 {
        self.jump_load.max(1e-3) + self.jump_push.max(1e-3)
    }
}

/// A style with its clips loaded: what every character of a game shares.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moveset {
    pub style: GaitStyle,
    pub idle: Option<Clip>,
    /// Cycles with the speed each is fully weighted at and its lean, slowest first.
    pub cycles: Vec<(Clip, f32, f32)>,
    pub jump: Option<Clip>,
    pub run_jump: Option<Clip>,
}

impl Moveset {
    /// The style at `path`, with the style it `include`s under it (and that one's, in turn), and
    /// the clips it names: each relative to the file that names it. The loaded style's clip
    /// names are those paths (as `files` reads them).
    pub fn load(path: &str, files: &dyn Files) -> Result<Moveset, String> {
        let style: GaitStyle =
            serde_json::from_value(style_json(path, files, 0)?).map_err(|e| format!("{path}: {e}"))?;
        Moveset::with_clips(style, |file| {
            let text = files.read(file).ok_or_else(|| format!("{file}: not found"))?;
            Clip::parse_any(&text).map_err(|e| format!("{file}: {e}"))
        })
    }

    /// A style, its clips fetched by `clip` (given the names the style uses).
    pub fn with_clips(style: GaitStyle, clip: impl Fn(&str) -> Result<Clip, String>) -> Result<Moveset, String> {
        let optional = |name: &Option<String>| name.as_deref().map(&clip).transpose();
        let idle = optional(&style.idle)?;
        let mut cycles = Vec::new();
        for cycle in &style.cycles {
            let c = clip(&cycle.clip)?;
            if !c.looping || c.strikes.iter().any(Option::is_none) || c.speed <= 0.0 {
                return Err(format!("{}: a cycle must loop, move forward and strike with both feet", cycle.clip));
            }
            cycles.push((c, cycle.speed, cycle.lean));
        }
        cycles.sort_by(|a, b| a.1.total_cmp(&b.1));
        let jump_clip = |name: &Option<String>| -> Result<Option<Clip>, String> {
            let c = optional(name)?;
            if let Some(c) = &c
                && (c.event("takeoff").is_none() || c.event("touchdown").is_none())
            {
                return Err(format!("{}: a jump needs `takeoff` and `touchdown` events", c.name));
            }
            Ok(c)
        };
        let jump = jump_clip(&style.jump)?;
        let run_jump = jump_clip(&style.run_jump)?;
        Ok(Moveset { style, idle, cycles, jump, run_jump })
    }
}

/// How deep style `include`s may nest.
const MAX_INCLUDES: usize = 8;

/// The style file at `path` as JSON, the style it includes merged under it, its clip names
/// joined to the path of the file that names them.
fn style_json(path: &str, files: &dyn Files, depth: usize) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    if depth > MAX_INCLUDES {
        return Err(format!("{path}: styles include each other more than {MAX_INCLUDES} deep"));
    }
    let text = files.read(path).ok_or_else(|| format!("{path}: not found"))?;
    let mut style: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let Value::Object(fields) = &mut style else { return Err(format!("{path}: a style is a JSON object")) };
    for (key, value) in fields.iter_mut() {
        let names: Vec<&mut Value> = match (key.as_str(), value) {
            ("idle" | "jump" | "run_jump", name) => vec![name],
            ("cycles", Value::Array(cycles)) => cycles.iter_mut().filter_map(|cycle| cycle.get_mut("clip")).collect(),
            _ => Vec::new(),
        };
        for name in names {
            if let Value::String(name) = name {
                *name = join(path, name);
            }
        }
    }
    match fields.remove("include") {
        None => Ok(style),
        Some(Value::String(include)) => {
            let mut base = style_json(&join(path, &include), files, depth + 1)?;
            merge(&mut base, style);
            Ok(base)
        }
        Some(_) => Err(format!("{path}: `include` is the path of a style")),
    }
}

/// `over` set over `base`: objects field by field, anything else replaced.
fn merge(base: &mut serde_json::Value, over: serde_json::Value) {
    match (base, over) {
        (serde_json::Value::Object(base), serde_json::Value::Object(over)) => {
            for (key, value) in over {
                match base.get_mut(&key) {
                    Some(old) if old.is_object() && value.is_object() => merge(old, value),
                    _ => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, over) => *base = over,
    }
}

/// What the gait reads each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    /// Speed along the ground.
    pub speed: f32,
    /// Ground velocity in the model's frame, m/s: x towards its left, z forward (`speed` is its
    /// length). Zero: straight ahead at `speed`. Sliding sideways or backwards (a skid, a
    /// reversal) is read from it.
    pub velocity: [f32; 2],
    /// Upwards speed (negative: falling).
    pub vertical_speed: f32,
    pub grounded: bool,
    /// How fast the facing turns, radians per second (positive: towards the left, +X).
    pub turn_rate: f32,
    /// Height of the model's origin (its feet) where it is drawn, m (any datum: only changes
    /// count): a jump's push-off holds the feet on the ground they left, however the figure has
    /// been drawn since.
    pub height: f32,
    /// Where to look relative to the facing: yaw (positive: left) and pitch (positive: up).
    pub look: [f32; 2],
}

/// The samples a gait blends in, kept from frame to frame so posing allocates nothing.
#[derive(Clone, Debug, Default)]
struct Buffers {
    /// A clip sampled before it is blended in, a jump's, and the pose being made.
    scratch: Sample,
    jump: Sample,
    second: Sample,
    posed: Sample,
    /// An action's pose before it is laid over the gait's.
    action: super::action::Weighted,
}

/// Scratch, not state: any two are alike.
impl PartialEq for Buffers {
    fn eq(&self, _: &Buffers) -> bool {
        true
    }
}

/// A character's locomotion state, advanced every frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Gait {
    /// Its samples (see [`Buffers`]).
    buffers: std::cell::RefCell<Buffers>,
    /// Gait cycle, 0..1 (0: left foot strikes, 0.5: right).
    pub phase: f32,
    /// Smoothed ground speed.
    pub speed: f32,
    /// The idle's share of the locomotion blend (1: standing), following the speed's over a
    /// fraction of a second ([`IDLE_BLEND_RATE`]) so starting and stopping cross-fade rather than
    /// snap; while it is all idle the cycle waits at [`START_PHASE`].
    pub idle: f32,
    /// Ground velocity in the model's frame (as [`Motion::velocity`], never zero for "ahead"),
    /// and the turn rate, as last given.
    pub velocity: [f32; 2],
    pub spin: f32,
    /// Smoothed horizontal acceleration in the model's frame (x: left, z: forward), m/s².
    pub accel: [f32; 2],
    /// The facing as integrated from the turn rate (any origin), and the velocity in that frame
    /// and its smoothed rate of change: acceleration measured in a frame that does not turn.
    pub heading: f32,
    pub world_velocity: [f32; 2],
    pub world_accel: [f32; 2],
    /// How hard the feet work the ground (|acceleration|, slowly smoothed), and the cut it puts
    /// the body in (0..1: quick to drop, slow to rise).
    pub strain: f32,
    pub brace: f32,
    /// Body tilt (bank, pitch) in radians, and how fast it changes: a spring towards the lean
    /// the acceleration asks for.
    pub lean: [f32; 2],
    pub lean_velocity: [f32; 2],
    /// Seconds since creation: the idle's clock.
    pub time: f32,
    /// 0 grounded … 1 airborne, smoothed.
    pub air: f32,
    /// Seconds in the air so far (0 on the ground).
    pub air_time: f32,
    /// Upward speed at take-off (0: walked off an edge), and ground speed then.
    pub launch: f32,
    pub launch_ground_speed: f32,
    pub vertical_speed: f32,
    /// This time in the air is a jump with a push-off ([`GaitStyle::jump_crouch`]);
    /// [`Motion::height`] when last on the ground, how high above that the figure is (m), and how
    /// high it was when the feet let go.
    pub leap: bool,
    pub takeoff: f32,
    pub rise: f32,
    pub lift_rise: f32,
    /// Seconds since landing, and how hard it was (0..1.2).
    pub landing: f32,
    pub land_strength: f32,
    /// Breathing clock, and how winded (0..1).
    pub breath_phase: f32,
    pub exertion: f32,
    pub look: [f32; 2],
    /// Per foot, the height of the ground under it relative to the model's origin, as the ground
    /// given to the pose said (eased: a kerb is stepped onto, not jumped to).
    pub floor: [f32; 2],
    /// How far the hips are lowered so a foot reaches ground lower than the origin (m, eased).
    pub drop: f32,
    /// Per foot, where it is held while planted (model space), if it is.
    pub locks: [Option<V3>; 2],
    /// Per foot, the gap between where a released lock held it and where the clip has it,
    /// fading out so the foot does not pop.
    pub release: [V3; 2],
    /// [`Gait::time`] when the locks were last carried along.
    pub lock_clock: f32,
    /// Per foot, a settling step under way (see [`SETTLE_STEP`]): where it lifted from (model
    /// space, carried along like a lock) and how far through it is (0..1).
    pub steps: [Option<(V3, f32)>; 2],
}

/// Standing, a planted foot further than this (m) from where the stance puts it (where a stop
/// left it mid-stride, or a turn on the spot) steps there rather than staying put or sliding.
pub const SETTLE_STEP: f32 = 0.05;
/// Seconds a settling step takes.
pub const SETTLE_SECONDS: f32 = 0.26;
/// The furthest the ground under a foot is taken to lie above or below the model's origin, in leg
/// lengths: past it (the edge of a drop, a wall) the foot stays at that.
pub const FLOOR_REACH: f32 = 0.3;
/// The furthest the hips are lowered for a foot to reach ground below the origin, in leg lengths.
pub const DROP_MOST: f32 = 0.2;
/// How quickly the ground under a foot, and the hips lowered for it, follow (per second): a foot
/// swung over a kerb rises onto it within a few hundredths of a second.
const FLOOR_RATE: f32 = 25.0;
const DROP_RATE: f32 = 14.0;

/// Level ground under the whole figure, for [`Gait::pose_actions_into`]: no height anywhere.
pub fn flat_ground(_x: f32, _z: f32) -> f32 {
    0.0
}

impl Default for Gait {
    fn default() -> Gait {
        Gait {
            buffers: std::cell::RefCell::default(),
            phase: START_PHASE,
            speed: 0.0,
            idle: 1.0,
            velocity: [0.0, 0.0],
            spin: 0.0,
            accel: [0.0, 0.0],
            heading: 0.0,
            world_velocity: [0.0, 0.0],
            world_accel: [0.0, 0.0],
            strain: 0.0,
            brace: 0.0,
            lean: [0.0, 0.0],
            lean_velocity: [0.0, 0.0],
            time: 0.0,
            air: 0.0,
            air_time: 0.0,
            launch: 0.0,
            launch_ground_speed: 0.0,
            vertical_speed: 0.0,
            leap: false,
            takeoff: 0.0,
            rise: 0.0,
            lift_rise: 0.0,
            landing: f32::MAX,
            land_strength: 0.0,
            breath_phase: 0.0,
            exertion: 0.0,
            look: [0.0, 0.0],
            floor: [0.0, 0.0],
            drop: 0.0,
            locks: [None, None],
            release: [V3::ZERO, V3::ZERO],
            lock_clock: 0.0,
            steps: [None, None],
        }
    }
}

/// Of the angle an arm is raised above where it rests, the clavicle's share: of every three
/// degrees an arm rises one is the shoulder blade's, and about half of that shows at the clavicle.
const RHYTHM_RAISE: f32 = 1.0 / 6.0;
/// Of the angle an arm reaches forward of where it rests (or is drawn back), the clavicle's share.
const RHYTHM_REACH: f32 = 0.2;
/// The furthest a clavicle goes up, down, forward and back, radians (20, 1, 20 and 12 degrees):
/// approached ever more slowly, never met with a jolt. Hardly any way down: a rig's rest pose
/// has its shoulders as low as they are drawn, and arms hanging below it must not sink them.
const RHYTHM_MOST: [f32; 4] = [0.35, 0.02, 0.35, 0.21];
/// Two wrists nearer than the first hold one thing, and the shoulders are left alone; further
/// apart than the second they are free (metres on the character's own skeleton).
const RHYTHM_GRIP: [f32; 2] = [0.14, 0.22];

/// The shoulders going with the arms: each clavicle of `globals` (the canonical bones'
/// model-space rotations) turned in the chest by a share of how far its upper arm is from where
/// it rests on `rig`, whose own rest pose is where its shoulders are neutral. The upper arms and
/// all below keep their model-space rotations. `amount` scales it (1: as a body's).
fn shoulder_rhythm(rig: &Rig, globals: &mut [Quat; BONE_COUNT], amount: f32) {
    let apart = rig
        .span(globals, bone::CHEST, bone::HAND_L)
        .zip(rig.span(globals, bone::CHEST, bone::HAND_R))
        .map_or(f32::MAX, |(left, right)| (left - right).length());
    let free = smoothstep(RHYTHM_GRIP[0], RHYTHM_GRIP[1], apart) * amount;
    if free <= 0.0 {
        return;
    }
    // `x` held within `-low..high`, untouched near nothing.
    let within = |x: f32, low: f32, high: f32| if x >= 0.0 { high * (x / high).tanh() } else { low * (x / low).tanh() };
    let chest = globals[bone::CHEST];
    for (side, shoulder, upper, fore) in [
        (1.0f32, bone::SHOULDER_L, bone::UPPER_ARM_L, bone::FOREARM_L),
        (-1.0, bone::SHOULDER_R, bone::UPPER_ARM_R, bone::FOREARM_R),
    ] {
        let (Some(a), Some(b)) = (rig.bones[upper], rig.bones[fore]) else { continue };
        let rest = (rig.rest[b] - rig.rest[a]).normalize_or(V3::new(side, 0.0, 0.0));
        let arm = chest.conjugate().rotate(globals[upper].rotate(V3::new(side, 0.0, 0.0)));
        let angle = |v: f32| v.clamp(-1.0, 1.0).asin();
        let [up, down, forward, back] = RHYTHM_MOST;
        let raise = within((angle(arm.y) - angle(rest.y)) * RHYTHM_RAISE, down, up) * free;
        let reach = within((angle(arm.z) - angle(rest.z)) * RHYTHM_REACH, back, forward) * free;
        // The left clavicle lies along +X: up is a turn about +Z, forward one about −Y.
        let turn = Quat::from_axis_angle(V3::Y, -side * reach) * Quat::from_axis_angle(V3::Z, side * raise);
        globals[shoulder] = chest * turn * chest.conjugate() * globals[shoulder];
    }
}

/// The share of the way a value following its target at `rate` per second closes in `dt`.
fn ease(dt: f32, rate: f32) -> f32 {
    approach(dt, rate.recip())
}

/// `v` (x, z) turned `yaw` radians about +Y (+Z towards +X).
fn turn2(v: [f32; 2], yaw: f32) -> [f32; 2] {
    let (s, c) = yaw.sin_cos();
    [c * v[0] + s * v[1], -s * v[0] + c * v[1]]
}

/// Advance a damped spring (`value` with `velocity`, natural frequency `rate` 1/s, damping
/// ratio `damping`) by `dt`, in steps short enough to stay stable. `error` gives the distance
/// still to go from a value and its velocity (for angles: the way round to turn).
fn spring(value: &mut f32, velocity: &mut f32, rate: f32, damping: f32, dt: f32, error: impl Fn(f32, f32) -> f32) {
    let steps = (dt * 240.0).ceil().max(1.0);
    let h = dt / steps;
    for _ in 0..steps as usize {
        let pull = rate * rate * error(*value, *velocity) - 2.0 * damping * rate * *velocity;
        *velocity += pull * h;
        *value += *velocity * h;
    }
}

/// Which way a character faces, turned towards where it heads with momentum: a damped spring
/// on the yaw. Turning from rest it winds up, and a reversal is one committed spin: once
/// spinning, a target almost behind is reached by spinning on, not by dithering back.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heading {
    /// Radians about +Y (0: facing +Z; positive turns towards +X), -π..π.
    pub yaw: f32,
    /// How fast it turns, radians per second (what [`Motion::turn_rate`] wants).
    pub rate: f32,
}

impl Heading {
    /// The fastest a heading spins, radians per second.
    pub const MAX_RATE: f32 = 30.0;

    pub fn new(yaw: f32) -> Heading {
        Heading { yaw: wrap_angle(yaw), rate: 0.0 }
    }

    /// Turn for `dt` seconds towards `target` (a yaw; `None`: come to rest where it is), as
    /// briskly as the style's `heading_rate` times `agility` (e.g. less in the air).
    pub fn update(&mut self, dt: f32, target: Option<f32>, style: &GaitStyle, agility: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let rate = (style.heading_rate * agility).max(0.0);
        if dt == 0.0 || rate == 0.0 {
            return;
        }
        let damping = style.heading_damping.max(0.05);
        let (mut yaw, mut spin) = (self.yaw, self.rate);
        spring(&mut yaw, &mut spin, rate, damping, dt, |yaw, spin| {
            let Some(target) = target else { return 0.0 };
            let error = wrap_angle(target - yaw);
            // Nearly behind and already spinning the other way: spin on round.
            if error.abs() > 0.8 * PI && spin * error < 0.0 && spin.abs() > 2.0 {
                error - TAU * error.signum()
            } else {
                error
            }
        });
        self.rate = spin.clamp(-Self::MAX_RATE, Self::MAX_RATE);
        self.yaw = wrap_angle(yaw);
    }
}

/// Where a jump is ([`Gait::leap`]): weights 0..1 of its stages.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Leap {
    /// How deep the legs are bent loading the push-off (of [`GaitStyle::jump_crouch`]).
    bend: f32,
    /// The feet still push off the ground they left.
    planted: bool,
    /// Where the figure is drawn relative to the body (m, ≤ 0): held down by the push-off, then
    /// catching up.
    lag: f32,
    /// Driving up off the ground, until the rise slows.
    drive: f32,
    /// The feet have let go and the figure has caught up with the body.
    flying: f32,
    /// Folded up about the apex, and reaching down for the landing.
    tuck: f32,
    reach: f32,
}

/// How fast (1/s) the idle and the cycles cross-fade as the speed changes: about a quarter of a
/// second, the time of a first step.
pub const IDLE_BLEND_RATE: f32 = 9.0;

/// Where a cycle starts from the idle: just past the left foot's strike, the left foot ahead and
/// the right behind about to lift, as the idle stands; the first step is the right foot's.
pub const START_PHASE: f32 = 0.15;

/// The cycle blend at a ground speed: (index, weight) of up to two cycles, and the idle's weight.
fn cycle_weights(moveset: &Moveset, speed: f32) -> ([(usize, f32); 2], f32) {
    let cycles = &moveset.cycles;
    if cycles.is_empty() {
        return ([(0, 0.0), (0, 0.0)], 1.0);
    }
    let first = cycles[0].1.max(0.1);
    let idle = if moveset.idle.is_some() { 1.0 - smoothstep(0.05, 0.5 * first, speed) } else { 0.0 };
    let moving = 1.0 - idle;
    let mut pair = [(0, moving), (0, 0.0)];
    for i in 0..cycles.len() - 1 {
        let (lo, hi) = (cycles[i].1, cycles[i + 1].1);
        if speed > lo {
            let t = smoothstep(lo, hi, speed);
            pair = [(i, moving * (1.0 - t)), (i + 1, moving * t)];
        }
    }
    (pair, idle)
}

impl Gait {
    /// Stride length (m) of the current cycle blend for a leg of `leg` metres, and the stride
    /// warp (≥ 1) at the current speed.
    fn stride(&self, moveset: &Moveset, leg: f32) -> (f32, f32) {
        let (pair, _) = cycle_weights(moveset, self.speed);
        let total = pair[0].1 + pair[1].1;
        if total <= 0.0 {
            return (1.0, 1.0);
        }
        let mut stride = 0.0;
        let mut natural = 0.0;
        for (i, w) in pair {
            let clip = &moveset.cycles[i].0;
            stride += w / total * clip.stride() * leg;
            natural += w / total * clip.speed * leg;
        }
        let style = &moveset.style;
        let over = (self.speed / natural.max(0.01)).max(1.0);
        let warp = over.powf(style.stride_share.clamp(0.0, 1.0)).clamp(1.0, style.max_stride.max(1.0));
        // Driving hard: quicker, shorter steps.
        let quick = 1.0 + style.drive_steps.max(0.0) * self.drive(style);
        (stride.max(0.05), warp / quick)
    }

    /// How hard the body drives forward (0..1): its forward tilt into acceleration, relative to
    /// the most it tilts.
    pub fn drive(&self, style: &GaitStyle) -> f32 {
        (self.lean[1] / style.lean_max.max(0.01)).clamp(0.0, 1.0) * (1.0 - self.air)
    }

    /// Advance by `dt` seconds, for a character bound as `rig` (cadence depends on its legs).
    pub fn update(&mut self, dt: f32, motion: Motion, rig: &Rig, moveset: &Moveset) {
        let leg = rig.leg_length;
        let style = &moveset.style;
        let dt = dt.clamp(0.0, 0.1);
        self.speed += (motion.speed - self.speed) * ease(dt, 10.0);
        self.spin = motion.turn_rate;
        // Acceleration, measured where the ground does not turn (a curve accelerates sideways),
        // then read in the model's frame.
        self.velocity = if motion.velocity == [0.0, 0.0] { [0.0, motion.speed] } else { motion.velocity };
        self.heading = wrap_angle(self.heading + motion.turn_rate * dt);
        let world = turn2(self.velocity, self.heading);
        if dt > 0.0 && self.time > 0.0 {
            let raw = [(world[0] - self.world_velocity[0]) / dt, (world[1] - self.world_velocity[1]) / dt];
            let k = ease(dt, 14.0);
            for (a, r) in self.world_accel.iter_mut().zip(raw) {
                *a += (r - *a) * k;
            }
            let strain = if motion.grounded { raw[0].hypot(raw[1]) } else { 0.0 };
            self.strain += (strain - self.strain) * ease(dt, 8.0);
        }
        self.world_velocity = world;
        self.accel = turn2(self.world_accel, -self.heading);
        // A cut: the body drops at once and rises as the push eases.
        let cut = if motion.grounded {
            let accel = smoothstep(0.3 * style.cut_accel, style.cut_accel.max(0.01), self.strain);
            accel.max(smoothstep(0.25 * style.cut_spin, style.cut_spin.max(0.01), self.spin.abs()))
        } else {
            0.0
        };
        self.brace += (cut - self.brace) * ease(dt, if cut > self.brace { 30.0 } else { 4.5 });
        // The tilt the acceleration asks for (none in the air), followed on a spring.
        let max = style.lean_max.max(0.0);
        let target = if motion.grounded {
            [(style.lean_turn * self.accel[0]).clamp(-max, max), (style.lean_accel * self.accel[1]).clamp(-max, max)]
        } else {
            [0.0, 0.0]
        };
        for ((lean, velocity), goal) in self.lean.iter_mut().zip(&mut self.lean_velocity).zip(target) {
            if style.lean_spring > 0.0 {
                let damping = style.lean_damping.max(0.05);
                spring(lean, velocity, style.lean_spring, damping, dt, |value, _| goal - value);
                *lean = lean.clamp(-1.5 * max, 1.5 * max);
            } else {
                (*lean, *velocity) = (goal, 0.0);
            }
        }
        // Look where asked, unless it is behind: the head gives up rather than flip sides.
        let ahead = 1.0 - smoothstep(1.5, 2.1, motion.look[0].abs());
        for (l, m) in self.look.iter_mut().zip(motion.look) {
            *l += (m * ahead - *l) * ease(dt, 10.0);
        }
        if motion.grounded {
            if self.air_time > 0.12 {
                self.landing = 0.0;
                let speed = style.jump_speed.max(1.0);
                self.land_strength = (-self.vertical_speed / speed).clamp(0.25, 1.2);
            }
            self.air_time = 0.0;
            self.takeoff = motion.height;
            self.air += (0.0 - self.air) * ease(dt, 25.0);
        } else {
            if self.air_time == 0.0 {
                self.launch = if motion.vertical_speed > 0.5 { motion.vertical_speed } else { 0.0 };
                self.launch_ground_speed = self.speed;
                self.leap = style.jump_crouch > 0.0 && self.launch >= 0.75 * style.jump_speed;
            }
            self.air_time += dt;
            self.vertical_speed = motion.vertical_speed;
            // (A figure put somewhere else in the air is not held to a ground far away.)
            self.rise = (motion.height - self.takeoff).clamp(0.0, 2.0);
            if self.air_time <= style.jump_lift() {
                self.lift_rise = self.rise;
            }
            // A tiny hop off a bump is not a jump: ease in.
            self.air += (1.0 - self.air) * ease(dt, 14.0);
        }
        self.landing = (self.landing + dt).min(1e6);
        self.time += dt;
        let (_, idle) = cycle_weights(moveset, self.speed);
        self.idle += (idle - self.idle) * ease(dt, IDLE_BLEND_RATE);
        let (stride, warp) = self.stride(moveset, leg);
        self.phase = if self.idle > 0.995 && idle > 0.995 {
            START_PHASE
        } else {
            (self.phase + dt * self.speed / (stride * warp)).rem_euclid(1.0)
        };
        let effort = smoothstep(2.0, 8.0, self.speed);
        self.exertion += (effort - self.exertion) * ease(dt, if effort > self.exertion { 0.5 } else { 0.12 });
        self.breath_phase = (self.breath_phase + dt * (0.28 + 0.4 * self.exertion)).fract();
    }

    /// Sample the clip blend (no procedural layers) into `out`. Root offsets are leg lengths.
    pub fn sample(&self, moveset: &Moveset, out: &mut Sample) {
        let mut buffers = self.buffers.borrow_mut();
        let Buffers { scratch, jump, second, .. } = &mut *buffers;
        // Locomotion: idle and up to two cycles, cross-fading at the pace of `self.idle` (a cycle
        // fading out after the speed has gone keeps the first one's pose).
        let (mut pair, mut idle) = cycle_weights(moveset, self.speed);
        if moveset.idle.is_some() && !moveset.cycles.is_empty() {
            let moving = pair[0].1 + pair[1].1;
            pair = if moving > 1e-4 {
                pair.map(|(i, w)| (i, w * (1.0 - self.idle) / moving))
            } else {
                [(0, 1.0 - self.idle), (0, 0.0)]
            };
            idle = self.idle;
        }
        // The first contributing clip replaces every channel. Only a second clip needs scratch.
        let mut total = 0.0;
        if let Some(clip) = &moveset.idle
            && idle > 1e-4
        {
            clip.sample(self.time, out);
            total = idle;
        }
        for (i, w) in pair {
            if w > 1e-4 {
                let clip = &moveset.cycles[i].0;
                let time = clip.time_at_phase(self.phase);
                if total == 0.0 {
                    clip.sample(time, out);
                } else {
                    clip.sample(time, scratch);
                    out.blend(scratch, w / (total + w));
                }
                total += w;
            }
        }
        if total == 0.0 {
            out.reset(BONE_COUNT);
        }
        // Air: the jump clips' airborne stretch, indexed by vertical speed.
        if self.air > 1e-3 && (moveset.jump.is_some() || moveset.run_jump.is_some()) {
            let u = self.air_progress(&moveset.style);
            let sampled = self.jump_sample(
                moveset,
                |clip| {
                    let (takeoff, touchdown) = (clip.event("takeoff").unwrap(), clip.event("touchdown").unwrap());
                    takeoff + (touchdown - takeoff) * u
                },
                jump,
                second,
            );
            if sampled {
                let air = &mut *jump;
                // The game moves the body through the air: keep the clip's hips over the feet.
                air.root = V3::new(0.0, air.root.y.min(0.0) * 0.5, 0.0);
                air.contact = [0.0, 0.0];
                out.blend(air, self.air);
            }
        }
        // Landing: from touchdown, fading out.
        let land_seconds = moveset.style.land_seconds.max(0.05);
        if self.landing < land_seconds {
            let landing = self.landing;
            if self.jump_sample(moveset, |clip| clip.event("touchdown").unwrap() + landing, jump, second) {
                let land = &mut *jump;
                land.root = V3::new(0.0, land.root.y, 0.0);
                let fade = 1.0 - smoothstep(0.0, land_seconds, landing);
                let moving = smoothstep(1.0, 6.0, self.speed);
                let weight = (self.land_strength.min(1.0) * fade * (1.0 - 0.45 * moving)).clamp(0.0, 1.0);
                out.blend(land, weight * (1.0 - self.air));
            }
        }
    }

    /// The style's relaxed hands ([`Hands`]) in place of the clips' own, breathing with the body.
    fn relax_hands(&self, style: &GaitStyle, s: &mut Sample) {
        let hands = &style.hands;
        if hands.curl == 0.0 && hands.thumb == 0.0 {
            return;
        }
        s.hands = Default::default();
        let curl = hands.curl * (1.0 - 0.08 * (self.breath_phase * TAU).sin());
        for (side, fingers, thumb) in [(1.0f32, bone::FINGERS_L, bone::THUMB_L), (-1.0, bone::FINGERS_R, bone::THUMB_R)]
        {
            s.rotations[fingers] = Quat::from_axis_angle(V3::Z, -side * curl);
            s.rotations[thumb] =
                Quat::from_axis_angle(V3::Z, -side * 0.6 * hands.thumb) * Quat::from_axis_angle(V3::X, hands.thumb);
        }
    }

    /// How far through a jump (0: take-off, 0.5: apex, 1: back at take-off height), from vertical
    /// speed; a fall without a jump starts at the apex.
    fn air_progress(&self, style: &GaitStyle) -> f32 {
        if self.launch > 0.0 {
            (self.launch - self.vertical_speed) / (2.0 * self.launch)
        } else {
            0.5 + 0.5 * (-self.vertical_speed / style.jump_speed.max(1.0))
        }
        .clamp(0.0, 0.97)
    }

    /// Where in a jump the body is: the push-off by time since leaving the ground, the flight by
    /// vertical speed (all 0 on the ground).
    fn leap(&self, style: &GaitStyle) -> Leap {
        if self.air_time <= 0.0 || self.launch <= 0.0 {
            return Leap::default();
        }
        let reference = style.jump_speed.max(1.0);
        let vertical = self.vertical_speed / reference;
        // Folded up about the apex, reaching down for the ground on the way down: a jump's, not
        // a hop's (a dash's lift).
        let big = smoothstep(0.25, 0.6, self.launch / reference);
        let tuck = (1.0 - smoothstep(0.12, 0.55, vertical.abs())) * big;
        let reach = smoothstep(0.25, 0.7, -vertical) * big;
        if !self.leap {
            return Leap { tuck, reach, ..Leap::default() };
        }
        let t = self.air_time;
        let (load, lift) = (style.jump_load.max(1e-3), style.jump_lift());
        // The legs bend fast (easing into the bottom), then drive out ever faster.
        let bend = if t < load {
            let x = t / load;
            1.0 - (1.0 - x) * (1.0 - x)
        } else {
            let x = ((t - load) / (lift - load)).min(1.0);
            1.0 - x * x
        };
        let planted = t < lift;
        let lag = if planted {
            -self.rise
        } else {
            let u = 1.0 - ((t - lift) / style.jump_catch.max(1e-3)).min(1.0);
            -self.lift_rise * u * u
        };
        let drive = smoothstep(load, lift, t) * smoothstep(0.3, 0.7, vertical);
        let flying = smoothstep(lift, lift + style.jump_catch.max(1e-3), t);
        Leap { bend, planted, lag, drive, flying, tuck: tuck * (1.0 - drive), reach }
    }

    /// The jump clips (standing and running, blended by ground speed at take-off) at the time
    /// `at` picks in each.
    /// (Into `out`, `second` scratch; whether there was a jump clip.)
    fn jump_sample(&self, moveset: &Moveset, at: impl Fn(&Clip) -> f32, out: &mut Sample, second: &mut Sample) -> bool {
        let running =
            smoothstep(0.3 * moveset.style.run_jump_speed, moveset.style.run_jump_speed, self.launch_ground_speed);
        let mut any = false;
        for (clip, w) in [(&moveset.jump, 1.0 - running), (&moveset.run_jump, running)] {
            let Some(clip) = clip else { continue };
            if any {
                clip.sample(at(clip), second);
                out.blend(second, w);
            } else {
                clip.sample(at(clip), out);
                any = true;
            }
        }
        any
    }

    /// The pose for a skeleton bound as `rig`. Posing carries planted feet along (foot locks),
    /// so pose once per [`Gait::update`].
    pub fn pose(&mut self, rig: &Rig, moveset: &Moveset) -> Pose {
        let mut pose = Pose { rotations: Vec::new(), root_offset: V3::ZERO };
        self.pose_into(rig, moveset, &mut pose, &mut Vec::new());
        pose
    }

    /// [`Gait::pose`] into reusable buffers (`scratch` holds bone transforms), on level ground.
    pub fn pose_into(&mut self, rig: &Rig, moveset: &Moveset, pose: &mut Pose, scratch: &mut Vec<Rigid>) {
        self.pose_actions_into(rig, moveset, None, &flat_ground, pose, scratch);
    }

    /// Pose locomotion plus an optional masked action, before procedural layers and foot IK.
    /// `under` is the height of the ground at a point of the model's floor (x towards its left,
    /// z ahead, metres from its origin) relative to the origin ([`flat_ground`]: flat under it): each
    /// foot is set on the ground under it, and the hips lowered as far as a foot must reach down.
    pub fn pose_actions_into(
        &mut self,
        rig: &Rig,
        moveset: &Moveset,
        actions: Option<(&super::ActionLayer, &super::ActionSet)>,
        under: &dyn Fn(f32, f32) -> f32,
        pose: &mut Pose,
        scratch: &mut Vec<Rigid>,
    ) {
        let style = &moveset.style;
        let leg = rig.leg_length;
        let mut s = std::mem::replace(&mut self.buffers.get_mut().posed, Sample::new(0));
        self.sample(moveset, &mut s);
        self.relax_hands(style, &mut s);
        if let Some((layer, set)) = actions {
            layer.apply(set, &mut s, &mut self.buffers.get_mut().action);
        }
        // How much of each bone the actions have taken over from the gait.
        let owned = actions.map_or([0.0; BONE_COUNT], |(layer, set)| layer.weights(set));
        let action_weight = |bone: usize| owned[bone];
        let ground = 1.0 - self.air;
        let (_, warp) = self.stride(moveset, leg);
        // An action that drives the legs (a lunge) authors its own strides: none of the gait's warp.
        let driven = [action_weight(bone::THIGH_L), action_weight(bone::THIGH_R)];
        let warp = 1.0 + (warp - 1.0) * ground * (1.0 - driven[0].max(driven[1]));
        let leap = self.leap(style);

        // ---- procedural layers, on canonical local rotations --------------------------------
        let r = &mut s.rotations;
        let sprinting = |speed| smoothstep(style.sprint_from, style.sprint_speed.max(style.sprint_from + 0.01), speed);
        // On the ground by speed; in the air, a bound holds on to the sprint it took off from.
        let bound = style.sprint_air.clamp(0.0, 1.0) * sprinting(self.launch_ground_speed) * self.air;
        let sprint = (sprinting(self.speed) * ground).max(bound);
        // Tilt the whole body about the feet: into acceleration, into turns, into the sprint.
        let (pair, _) = cycle_weights(moveset, self.speed);
        let cycle_lean: f32 = pair.iter().map(|(i, w)| moveset.cycles.get(*i).map_or(0.0, |c| c.2) * w).sum();
        let locomotion_torso = 1.0 - action_weight(bone::CHEST);
        let pitch =
            (self.lean[1] * ground + style.sprint_lean * 0.45 * sprint + cycle_lean * ground) * locomotion_torso;
        let bank = self.lean[0] * ground * locomotion_torso;
        let tilt = Quat::from_axis_angle(V3::Z, -bank) * Quat::from_axis_angle(V3::X, pitch);
        r[bone::HIPS] = tilt * r[bone::HIPS];
        // A leap drives up along a body line tilted the way it faces (about the hips: the feet
        // swing back under it, pushing off behind).
        let leap_pitch = (style.jump_lean + style.jump_lean_speed * self.velocity[1].max(0.0)).max(0.0)
            * leap.drive
            * locomotion_torso;
        r[bone::HIPS] = Quat::from_axis_angle(V3::X, leap_pitch) * r[bone::HIPS];
        // A cut crouches (the hips drop below, foot IK bends the knees) over a bent spine.
        let brace = if style.foot_ik { self.brace * ground * (1.0 - action_weight(bone::HIPS)) } else { 0.0 };
        // The rest of the sprint lean bends the spine, as does loading a jump; the head stays up
        // to look ahead.
        let bend =
            (style.sprint_lean * 0.55 * sprint + style.cut_bend * self.brace * ground + style.jump_fold * leap.bend)
                * locomotion_torso;
        let level = bend + pitch + 0.8 * leap_pitch;
        r[bone::SPINE] = Quat::from_axis_angle(V3::X, bend * 0.45) * r[bone::SPINE];
        r[bone::CHEST] = Quat::from_axis_angle(V3::X, bend * 0.55) * r[bone::CHEST];
        r[bone::NECK] = Quat::from_axis_angle(V3::X, -level * 0.45) * r[bone::NECK];
        r[bone::HEAD] = Quat::from_axis_angle(V3::X, -level * 0.35) * r[bone::HEAD];
        // Into a turn the chest and head lead the hips round.
        if style.turn_lead > 0.0 {
            let lead = (self.spin * style.turn_lead).clamp(-0.8, 0.8) * locomotion_torso;
            for (b, share) in [(bone::SPINE, 0.2), (bone::CHEST, 0.3), (bone::NECK, 0.2), (bone::HEAD, 0.3)] {
                r[b] = r[b] * Quat::from_axis_angle(V3::Y, lead * share);
            }
        }
        // A jump's legs fold up about the apex and reach down for the landing.
        let legs = (1.0 - action_weight(bone::THIGH_L)) * self.air;
        if legs > 0.0 && style.air_tuck > 0.0 {
            let (tuck, reach) = (style.air_tuck * leap.tuck, 0.3 * style.air_tuck * leap.reach);
            for (thigh, shin) in [(bone::THIGH_L, bone::SHIN_L), (bone::THIGH_R, bone::SHIN_R)] {
                r[thigh] = r[thigh] * Quat::from_axis_angle(V3::X, -(tuck + reach) * legs);
                r[shin] = r[shin] * Quat::from_axis_angle(V3::X, (1.7 * tuck + 1.2 * reach) * legs);
            }
        }
        // Falling for a while: arms come up and out.
        if self.air_time > 0.0 {
            let reference = style.jump_speed.max(1.0);
            let flail = (1.0 - action_weight(bone::UPPER_ARM_L))
                * smoothstep(1.0, 1.8, -self.vertical_speed / reference)
                * self.air;
            if flail > 0.0 {
                let wave = (self.time * 5.0).sin() * 0.15;
                for (side, upper, fore) in
                    [(1.0f32, bone::UPPER_ARM_L, bone::FOREARM_L), (-1.0, bone::UPPER_ARM_R, bone::FOREARM_R)]
                {
                    let up = Quat::from_axis_angle(V3::Z, side * (0.35 + wave)) * Quat::from_axis_angle(V3::X, -0.3);
                    r[upper] = r[upper].nlerp(up, flail);
                    r[fore] = r[fore].nlerp(Quat::from_axis_angle(V3::Y, side * 0.5), flail);
                }
            }
        }
        // Carriage: chest up, head back over the shoulders, shoulders back and down, and when
        // standing, the weight on one leg.
        let carriage = locomotion_torso * ground;
        let posture = &style.posture;
        if carriage > 0.0 {
            let lift = posture.chest * carriage;
            let neck = posture.neck * carriage;
            r[bone::SPINE] = Quat::from_axis_angle(V3::X, -lift * 0.4) * r[bone::SPINE];
            r[bone::CHEST] = Quat::from_axis_angle(V3::X, -lift * 0.6) * r[bone::CHEST];
            r[bone::NECK] = Quat::from_axis_angle(V3::X, lift * 0.5 - neck) * r[bone::NECK];
            r[bone::HEAD] = Quat::from_axis_angle(V3::X, lift * 0.5 + neck) * r[bone::HEAD];
            let arms = 1.0 - action_weight(bone::UPPER_ARM_L).max(action_weight(bone::UPPER_ARM_R));
            let (back, down) = (posture.shoulders_back * carriage * arms, posture.shoulders_down * carriage * arms);
            r[bone::SHOULDER_L] =
                Quat::from_axis_angle(V3::Y, back) * Quat::from_axis_angle(V3::Z, -down) * r[bone::SHOULDER_L];
            r[bone::SHOULDER_R] =
                Quat::from_axis_angle(V3::Y, -back) * Quat::from_axis_angle(V3::Z, down) * r[bone::SHOULDER_R];
            let standing = 1.0 - smoothstep(0.15, 1.2, self.speed);
            let shift = posture.contrapposto * carriage * standing * (1.0 - action_weight(bone::THIGH_L));
            if shift > 0.0 {
                r[bone::HIPS] = Quat::from_axis_angle(V3::Z, -shift) * r[bone::HIPS];
                r[bone::SPINE] = Quat::from_axis_angle(V3::Z, shift * 0.5) * r[bone::SPINE];
                r[bone::CHEST] = Quat::from_axis_angle(V3::Z, shift * 0.8) * r[bone::CHEST];
                r[bone::NECK] = Quat::from_axis_angle(V3::Z, -shift * 0.3) * r[bone::NECK];
            }
        }
        // Breathing: the chest rises, the shoulders with it.
        let breath = (self.breath_phase * TAU).sin() * style.breath * (1.0 + 1.5 * self.exertion);
        r[bone::CHEST] = r[bone::CHEST] * Quat::from_axis_angle(V3::X, -breath);
        r[bone::NECK] = r[bone::NECK] * Quat::from_axis_angle(V3::X, breath * 0.7);
        r[bone::SHOULDER_L] = r[bone::SHOULDER_L] * Quat::from_axis_angle(V3::Z, breath * 0.6);
        r[bone::SHOULDER_R] = r[bone::SHOULDER_R] * Quat::from_axis_angle(V3::Z, -breath * 0.6);
        // Look: chest, neck and head share the turn.
        if style.look > 0.0 {
            // A cut looks where it goes.
            let look = style.look * (1.0 - 0.6 * self.brace);
            let yaw = self.look[0].clamp(-1.2, 1.2) * look;
            let pitch = self.look[1].clamp(-0.7, 0.7) * look;
            for (b, share) in [(bone::CHEST, 0.2), (bone::NECK, 0.3), (bone::HEAD, 0.5)] {
                let q = Quat::from_axis_angle(V3::Y, yaw * share) * Quat::from_axis_angle(V3::X, -pitch * share);
                r[b] = r[b] * q;
            }
        }

        // Sprint arms: trailing straight back in model space whatever the lean, a little out,
        // palms up, swaying a touch with the stride.
        let mut globals = s.globals();
        let arms = ((1.0 - action_weight(bone::UPPER_ARM_L).max(action_weight(bone::UPPER_ARM_R)))
            * (sprint * style.sprint_arms_back)
                .max(self.drive(style) * style.drive_arms)
                .max(leap.bend.max(leap.drive * (1.0 - leap.flying)) * style.jump_arms))
        .clamp(0.0, 1.0);
        if arms > 0.0 {
            let sway = (self.phase * TAU).sin() * 0.05;
            for (side, upper) in [(1.0f32, bone::UPPER_ARM_L), (-1.0, bone::UPPER_ARM_R)] {
                let along = V3::new(side, 0.0, 0.0);
                let palms = Quat::from_axis_angle(along, side * FRAC_PI_2);
                let trail = V3::new(0.24 * side, -0.12 + sway * side, -0.96).normalize();
                let wrist = V3::new(0.18 * side, -0.02 + sway * side, -0.98).normalize();
                let trailing = Quat::from_rotation_arc(along, trail) * palms;
                let folded = Quat::from_rotation_arc(along, wrist) * palms;
                // The upper arm, the forearm and the hand follow one another, then the hand's
                // thumb and fingers.
                let mut above = globals[upper - 1];
                for (b, target) in (upper..).zip([trailing, folded, folded]) {
                    let turned = above.conjugate() * (above * s.rotations[b]).nlerp(target, arms);
                    s.rotations[b] = turned;
                    above = above * turned;
                    globals[b] = above;
                }
                for digit in upper + 3..upper + 5 {
                    globals[digit] = above * s.rotations[digit];
                }
            }
        }

        if style.clavicle < 1.0 {
            // Damp the clavicles; the upper arms (set above) keep their model-space rotation.
            let weight = style.clavicle.clamp(0.0, 1.0);
            for shoulder in [bone::SHOULDER_L, bone::SHOULDER_R] {
                globals[shoulder] = globals[bone::CHEST] * Quat::IDENTITY.nlerp(s.rotations[shoulder], weight);
            }
        }

        if style.shoulder_rhythm > 0.0 {
            shoulder_rhythm(rig, &mut globals, style.shoulder_rhythm);
        }

        // ---- onto the skeleton ---------------------------------------------------------------
        rig.local_rotations(&globals, &mut pose.rotations);
        rig.pose_hands(&s.rotations, &s.hands, &mut pose.rotations);
        rig.meet_palms(&s.hands, &mut pose.rotations, scratch);
        let hips_rest = rig.bones[bone::HIPS].map(|h| rig.rest[h]).unwrap_or(V3::ZERO);
        let mut root = s.root * leg;
        root.z *= warp;
        root.y -= (style.cut_crouch.max(0.0) * brace + style.jump_crouch.max(0.0) * leap.bend) * leg;
        // Pivot the tilt about the feet: move the hips as the tilt swings them.
        let pivoted = tilt.rotate(hips_rest + root) - hips_rest;
        // A jump's push-off holds the figure down, its feet on the ground it leaves.
        pose.root_offset = pivoted + V3::new(0.0, leap.lag, 0.0);
        let sampled = s.contact;
        self.buffers.get_mut().posed = s;

        let elapsed = (self.time - self.lock_clock).clamp(0.0, 0.1);
        self.lock_clock = self.time;
        if style.foot_ik && (self.air < 0.5 || leap.planted) {
            let contact = if leap.planted { [1.0, 1.0] } else { sampled };
            // Pushing off, the feet are held on the ground they leave, wherever that now is.
            let under: &dyn Fn(f32, f32) -> f32 = if leap.planted { &flat_ground } else { under };
            self.feet(rig, pose, scratch, &contact, driven, warp, elapsed, leap.lag, under);
        } else {
            self.locks = [None, None];
            self.release = [V3::ZERO, V3::ZERO];
            self.steps = [None, None];
            // Off the ground, hips lowered for it come back up.
            self.drop -= self.drop * ease(elapsed, DROP_RATE);
            pose.root_offset.y -= self.drop;
        }
    }

    /// Foot IK: stretch strides by `warp` (along Z, about the model's origin), never through the
    /// ground (`base` above the origin, plus the ground under each foot: `under`, as for
    /// [`Gait::pose_actions_into`]), and planted feet held where they landed while the body moves
    /// on (`elapsed` seconds since the last pose). A foot an action drives (`driven`: how much it
    /// owns each leg) stays held for as long as its leg reaches it, however far the body is carried
    /// meanwhile: the action plants it, the rules carry the body, and it never slides.
    ///
    /// Each foot is placed as on level ground and then lifted (or lowered) by the ground under
    /// where it ends up; the hips come down as far as the lowest foot needs to reach it with the
    /// knee as bent as on level ground, never further than [`DROP_MOST`].
    #[allow(clippy::too_many_arguments)]
    fn feet(
        &mut self,
        rig: &Rig,
        pose: &mut Pose,
        transforms: &mut Vec<Rigid>,
        contact: &[f32; 2],
        driven: [f32; 2],
        warp: f32,
        elapsed: f32,
        base: f32,
        under: &dyn Fn(f32, f32) -> f32,
    ) {
        let most = FLOOR_REACH * rig.leg_length;
        let ground = |x: f32, z: f32| under(x, z).clamp(-most, most);
        rig.transforms(&pose.rotations, pose.root_offset, transforms);
        // How the ground moves under the body since the last pose: back by the distance covered
        // (sideways or forwards in a skid), round by the turn.
        let carry = Quat::from_axis_angle(V3::Y, -self.spin * elapsed);
        let travel = V3::new(-self.velocity[0] * elapsed, 0.0, -self.velocity[1] * elapsed);
        let fade = (-elapsed * 12.0).exp();
        let mut targets: [Option<V3>; 2] = [None, None];
        let mut drop = 0.0f32;
        for (foot, (thigh, shin, ankle)) in
            [(bone::THIGH_L, bone::SHIN_L, bone::FOOT_L), (bone::THIGH_R, bone::SHIN_R, bone::FOOT_R)]
                .into_iter()
                .enumerate()
        {
            let (Some(t), Some(k), Some(a)) = (rig.bones[thigh], rig.bones[shin], rig.bones[ankle]) else { continue };
            let (hip, knee, at) = (transforms[t].translation, transforms[k].translation, transforms[a].translation);
            let mut target = V3::new(at.x, at.y, at.z * warp);
            // Never through the ground; a planted foot hovering just above it settles onto it
            // (a heel well up is a toe-off, and stays).
            let floor = base + rig.ankle_height[foot];
            let above = target.y - floor;
            target.y = if above <= 0.0 {
                floor
            } else {
                floor + above * (1.0 - contact[foot] * (1.0 - smoothstep(0.015, 0.05, above)))
            };
            // Coming to a stand (or standing), a foot planted well off its mark steps onto it, one
            // foot at a time: it lifts, swings over and is set down, rather than staying where a
            // stop left it or sliding there. The other waits, held where it is.
            let settling =
                self.idle > 0.5 && self.speed < 0.6 && self.air_time == 0.0 && self.air < 0.05 && contact[foot] > 0.5;
            if let (true, Some(lock), None, None) = (settling, self.locks[foot], self.steps[foot], self.steps[1 - foot])
            {
                let from = carry.rotate(lock) + travel;
                if V3::new(from.x - target.x, 0.0, from.z - target.z).length() > SETTLE_STEP {
                    // As it was: a step under way is carried with the ground just below.
                    self.steps[foot] = Some((lock, 0.0));
                    self.locks[foot] = None;
                    self.release[foot] = V3::ZERO;
                }
            }
            let mut set_down = false;
            if let Some((from, t)) = self.steps[foot] {
                let from = carry.rotate(from) + travel;
                let t = (t + elapsed / SETTLE_SECONDS).min(1.0);
                let distance = V3::new(target.x - from.x, 0.0, target.z - from.z).length();
                let mut drawn = from.lerp(target, smoothstep(0.0, 1.0, t));
                drawn.y += (0.3 * distance).min(0.07) * (PI * t).sin();
                self.release[foot] = V3::ZERO;
                if t >= 1.0 {
                    self.steps[foot] = None;
                    self.locks[foot] = Some(target);
                    set_down = true;
                } else if settling {
                    self.steps[foot] = Some((from, t));
                    target = drawn;
                } else {
                    // Off again before it is down: the step eases out like a released lock.
                    self.steps[foot] = None;
                    self.release[foot] = drawn - target;
                }
            }
            // Lock a flat, planted foot where it landed; let go when the heel lifts (or the clip
            // has wandered off: a sudden change of speed), easing the gap out.
            let flat = contact[foot] > 0.5 && target.y - floor < 0.03 && self.steps[foot].is_none();
            self.locks[foot] = match (flat, self.locks[foot]) {
                // Where the ground is now: not carried until it next moves.
                (true, Some(lock)) if set_down => Some(lock),
                (true, Some(lock)) => {
                    let lock = carry.rotate(lock) + travel;
                    let held = V3::new(lock.x, target.y, lock.z);
                    let reach = (knee - hip).length() + (at - knee).length();
                    let reaches = driven[foot] > 0.5 && (held - hip).length() < 0.98 * reach;
                    if (held - target).length() < 0.3 || settling || reaches { Some(held) } else { None }
                }
                // Where the foot is drawn: one still easing back from a released lock is set down
                // there, not snapped onto the clip's mark.
                (true, None) => {
                    let drawn = target + self.release[foot] * fade;
                    Some(V3::new(drawn.x, target.y, drawn.z))
                }
                (false, _) => None,
            };
            match self.locks[foot] {
                Some(lock) => {
                    self.release[foot] = lock - target;
                    target = lock;
                }
                None => {
                    self.release[foot] = self.release[foot] * fade;
                    target += self.release[foot];
                    target.y = target.y.max(floor);
                }
            }
            // Onto the ground under where it ends up.
            self.floor[foot] += (ground(target.x, target.z) - self.floor[foot]) * ease(elapsed, FLOOR_RATE);
            target.y += self.floor[foot];
            targets[foot] = Some(target);
            // How far the hips must come down for this foot to be reached as on level ground:
            // what the leg lacks reaching the target, less what it lacked on the level.
            let reach = ik::SOFT_REACH * ((knee - hip).length() + (at - knee).length());
            let across = V3::new(target.x - hip.x, 0.0, target.z - hip.z).length();
            if across < reach {
                let lacks = |y: f32| hip.y - (y + (reach * reach - across * across).sqrt());
                drop = drop.max(lacks(target.y) - lacks(target.y - self.floor[foot]).max(0.0));
            }
        }
        let drop = drop.clamp(0.0, DROP_MOST * rig.leg_length);
        self.drop += (drop - self.drop) * ease(elapsed, DROP_RATE);
        pose.root_offset.y -= self.drop;
        rig.transforms(&pose.rotations, pose.root_offset, transforms);
        for (foot, (thigh, shin, ankle)) in
            [(bone::THIGH_L, bone::SHIN_L, bone::FOOT_L), (bone::THIGH_R, bone::SHIN_R, bone::FOOT_R)]
                .into_iter()
                .enumerate()
        {
            let (Some(t), Some(k), Some(a), Some(target)) =
                (rig.bones[thigh], rig.bones[shin], rig.bones[ankle], targets[foot])
            else {
                continue;
            };
            let (hip, knee, at) = (transforms[t].translation, transforms[k].translation, transforms[a].translation);
            if (target - at).length() < 1e-4 {
                continue;
            }
            let pole = transforms[t].rotation.rotate(V3::Z);
            let (upper, lower) = ik::two_bone(hip, knee, at, target, pole);
            let foot_world = transforms[a].rotation;
            let parent = rig.parents[t].map(|p| transforms[p].rotation).unwrap_or(Quat::IDENTITY);
            let thigh_world = upper * transforms[t].rotation;
            let shin_world = lower * transforms[k].rotation;
            pose.rotations[t] = parent.conjugate() * thigh_world;
            // The shin's parent is the thigh (or a bone between; assume the thigh).
            let shin_parent = rig.parents[k].filter(|p| *p != t).map(|p| transforms[p].rotation);
            pose.rotations[k] = match shin_parent {
                Some(p) => (upper * p).conjugate() * shin_world,
                None => thigh_world.conjugate() * shin_world,
            };
            // The foot keeps its model-space orientation (flat stays flat).
            pose.rotations[a] = shin_world.conjugate() * foot_world;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::humanoid::{BONES, PARENTS};
    use crate::recipe::{Bone, Skeleton};

    #[test]
    fn sampling_replaces_the_previous_pose_and_blends_only_contributing_clips() {
        let clip = |x: f32| {
            let mut c = Clip::new("test", 30.0, true, 1.0, &BONES, &[Quat::IDENTITY; BONE_COUNT]);
            c.root[0] = V3::new(x, 0.0, 0.0);
            c.contacts[0] = [x == 0.0, x == 2.0];
            c
        };
        let mut moves = Moveset {
            style: GaitStyle::default(),
            idle: Some(clip(0.0)),
            cycles: vec![(clip(2.0), 1.0, 0.0), (clip(4.0), 3.0, 0.0)],
            jump: None,
            run_jump: None,
        };
        let mut out = Sample::new(0);
        let mut gait = Gait::default();
        for (speed, idle, x, contact) in [
            (3.0, 0.0, 4.0, [0.0, 0.0]),
            (1.0, 1e-4, 2.0, [0.0, 1.0]),
            (2.0, 0.0, 3.0, [0.0, 0.5]),
            (2.0, 0.5, 1.5, [0.5, 0.25]),
            (0.0, 1.0, 0.0, [1.0, 0.0]),
        ] {
            gait.speed = speed;
            gait.idle = idle;
            gait.sample(&moves, &mut out);
            assert!((out.root.x - x).abs() < 1e-6);
            assert!(out.contact.iter().zip(contact).all(|(a, b)| (a - b).abs() < 1e-6));
            assert_eq!(out.rotations.len(), BONE_COUNT);
        }
        moves.idle = None;
        moves.cycles.clear();
        gait.sample(&moves, &mut out);
        assert_eq!(out, Sample::default());
    }

    /// A 1.75 m humanoid bound as a rig, its arms at rest sloping `slope` radians below the
    /// horizontal (0: a T-pose).
    fn rig(slope: f32) -> Rig {
        let bones = (0..BONE_COUNT)
            .map(|i| {
                let side = if BONES[i].ends_with(".r") { -1.0 } else { 1.0 };
                let arm = |along: f32| [side * (0.18 + along * slope.cos()), 1.45 - along * slope.sin(), 0.0];
                let at = match BONES[i].trim_end_matches(".l").trim_end_matches(".r") {
                    "hips" => [0.0, 1.0, 0.0],
                    "spine" => [0.0, 1.12, 0.0],
                    "chest" => [0.0, 1.3, 0.0],
                    "neck" => [0.0, 1.5, 0.0],
                    "head" => [0.0, 1.6, 0.0],
                    "shoulder" => [side * 0.04, 1.45, 0.0],
                    "upper_arm" => arm(0.0),
                    "forearm" => arm(0.28),
                    "hand" => arm(0.54),
                    "thumb" => arm(0.58),
                    "fingers" => arm(0.62),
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

    /// Where every bone of `rig` is, and how it is turned, with the canonical bones turned as
    /// `globals` says.
    fn drawn(rig: &Rig, globals: &[Quat; BONE_COUNT]) -> Vec<Rigid> {
        let (mut rotations, mut out) = (Vec::new(), Vec::new());
        rig.local_rotations(globals, &mut rotations);
        rig.transforms(&rotations, V3::ZERO, &mut out);
        out
    }

    /// The rest pose's canonical rotations with the left upper arm (and all below it) pointing
    /// along `toward`.
    fn left_arm(toward: V3) -> [Quat; BONE_COUNT] {
        let mut globals = [Quat::IDENTITY; BONE_COUNT];
        for b in [bone::UPPER_ARM_L, bone::FOREARM_L, bone::HAND_L, bone::THUMB_L, bone::FINGERS_L] {
            globals[b] = Quat::from_rotation_arc(V3::X, toward.normalize());
        }
        globals
    }

    /// `globals` seen in a mirror.
    fn mirrored(globals: &[Quat; BONE_COUNT]) -> [Quat; BONE_COUNT] {
        std::array::from_fn(|b| crate::anim::import::mirror_rotation(globals[crate::anim::humanoid::mirror(b)]))
    }

    #[test]
    fn a_shoulder_rises_with_a_raised_arm_and_goes_forward_with_a_reach() {
        let rig = rig(0.0);
        let rest = drawn(&rig, &[Quat::IDENTITY; BONE_COUNT]);
        let moved = |globals: &[Quat; BONE_COUNT], joint: usize| {
            drawn(&rig, globals)[joint].translation - rest[joint].translation
        };
        // Overhead: the shoulder joint lifts a few centimetres, and the arm still points up.
        let authored = left_arm(V3::Y);
        let mut raised = authored;
        shoulder_rhythm(&rig, &mut raised, 1.0);
        let lift = moved(&raised, bone::UPPER_ARM_L);
        assert!((0.01..0.06).contains(&lift.y) && lift.z.abs() < 1e-4, "{lift:?}");
        for b in [bone::UPPER_ARM_L, bone::FOREARM_L, bone::HAND_L] {
            assert_eq!(raised[b], authored[b], "the arm keeps its direction");
        }
        let hand = drawn(&rig, &raised)[bone::HAND_L].rotation.rotate(V3::X);
        assert!((hand - V3::Y).length() < 1e-4, "{hand:?}");
        let carried = moved(&raised, bone::HAND_L) - moved(&authored, bone::HAND_L);
        assert!((carried - lift).length() < 1e-4, "the arm goes with its shoulder: {carried:?}");
        assert_eq!(raised[bone::SHOULDER_R], Quat::IDENTITY, "the other arm is at rest: its shoulder too");
        // Reaching forward brings it forward, drawing the arm back takes it back, less far.
        let mut reaching = left_arm(V3::Z);
        shoulder_rhythm(&rig, &mut reaching, 1.0);
        let forward = moved(&reaching, bone::UPPER_ARM_L);
        assert!((0.01..0.06).contains(&forward.z) && forward.y.abs() < 1e-3, "{forward:?}");
        let mut drawing = left_arm(-V3::Z);
        shoulder_rhythm(&rig, &mut drawing, 1.0);
        let back = moved(&drawing, bone::UPPER_ARM_L);
        assert!(back.z < -0.01 && back.z > -forward.z, "{back:?}");
        // An arm hanging hardly sinks its shoulder: a rig rests with its shoulders as low as they go.
        let mut hanging = left_arm(-V3::Y);
        shoulder_rhythm(&rig, &mut hanging, 1.0);
        let sunk = moved(&hanging, bone::UPPER_ARM_L).y;
        assert!((-0.005..=0.0).contains(&sunk), "{sunk}");
        let mut half = left_arm(V3::Y);
        shoulder_rhythm(&rig, &mut half, 0.5);
        assert!((moved(&half, bone::UPPER_ARM_L).y - 0.5 * lift.y).abs() < 0.003);
        // A mirrored pose gives the mirrored shoulders.
        let pose = left_arm(V3::new(0.3, 0.8, 0.5));
        let (mut one, mut other) = (pose, mirrored(&pose));
        shoulder_rhythm(&rig, &mut one, 1.0);
        shoulder_rhythm(&rig, &mut other, 1.0);
        let back = mirrored(&other);
        assert!(one[bone::SHOULDER_L].dot(back[bone::SHOULDER_L]).abs() > 1.0 - 1e-6);
        assert!(one[bone::SHOULDER_L].angle() > 0.1);
    }

    #[test]
    fn shoulders_are_neutral_where_the_skeleton_rests_and_still_under_two_hands_on_one_hilt() {
        // A skeleton resting with its arms sloping down: in its own rest pose nothing moves.
        let sloping = rig(0.7);
        let down = V3::new(0.7f32.cos(), -(0.7f32.sin()), 0.0);
        let mut globals = left_arm(down);
        for b in [bone::UPPER_ARM_R, bone::FOREARM_R, bone::HAND_R] {
            globals[b] = Quat::from_rotation_arc(-V3::X, down.mirror_x());
        }
        let resting = globals;
        shoulder_rhythm(&sloping, &mut globals, 1.0);
        for shoulder in [bone::SHOULDER_L, bone::SHOULDER_R] {
            assert!(globals[shoulder].angle() < 1e-4, "{}", globals[shoulder].angle());
        }
        assert_eq!(globals[bone::UPPER_ARM_L], resting[bone::UPPER_ARM_L]);
        // On that skeleton arms straight out are raised, and lift their shoulders.
        let mut out = [Quat::IDENTITY; BONE_COUNT];
        shoulder_rhythm(&sloping, &mut out, 1.0);
        let lifted = out[bone::SHOULDER_L].rotate(V3::X).y;
        assert!(lifted > 0.1 && (out[bone::SHOULDER_R].rotate(-V3::X).y - lifted).abs() < 1e-6, "{lifted}");
        // Both hands brought together ahead of the chest and up, as on a hilt: the wrists are a
        // hand's breadth apart, and the shoulders are left exactly as they were.
        let rig = rig(0.0);
        let mut gripping = [Quat::IDENTITY; BONE_COUNT];
        for (side, arm) in [(1.0, [bone::UPPER_ARM_L, bone::FOREARM_L, bone::HAND_L]), (-1.0, [bone::UPPER_ARM_R, bone::FOREARM_R, bone::HAND_R])] {
            for b in arm {
                gripping[b] = Quat::from_rotation_arc(V3::new(side, 0.0, 0.0), V3::new(-side * 0.27, 0.5, 0.82).normalize());
            }
        }
        let wrists = |globals: &[Quat; BONE_COUNT]| {
            let at = drawn(&rig, globals);
            (at[bone::HAND_L].translation - at[bone::HAND_R].translation).length()
        };
        let authored = gripping;
        assert!(wrists(&authored) < RHYTHM_GRIP[0], "{}", wrists(&authored));
        shoulder_rhythm(&rig, &mut gripping, 1.0);
        assert_eq!(gripping, authored);
        assert_eq!(wrists(&gripping), wrists(&authored));
        // The same arms a little apart are free again, and their shoulders come up and forward.
        let mut apart = authored;
        for b in [bone::UPPER_ARM_L, bone::FOREARM_L, bone::HAND_L] {
            apart[b] = Quat::from_rotation_arc(V3::X, V3::new(0.3, 0.5, 0.82).normalize());
        }
        assert!(wrists(&apart) > RHYTHM_GRIP[1]);
        shoulder_rhythm(&rig, &mut apart, 1.0);
        assert!(apart[bone::SHOULDER_L].angle() > 0.1);
    }

    /// Stand `frames` sixtieths of a second on `ground` (as [`Gait::pose_actions_into`] takes it):
    /// the gait as it ends, and where each ankle is then (model space).
    fn stood_on(rig: &Rig, ground: &dyn Fn(f32, f32) -> f32, frames: usize) -> (Gait, [V3; 2]) {
        let moveset = Moveset { style: GaitStyle { breath: 0.0, ..GaitStyle::default() }, ..Moveset::default() };
        let (mut gait, mut pose, mut scratch) =
            (Gait::default(), Pose { rotations: Vec::new(), root_offset: V3::ZERO }, Vec::new());
        for _ in 0..frames {
            gait.update(1.0 / 60.0, Motion { grounded: true, ..Motion::default() }, rig, &moveset);
            gait.pose_actions_into(rig, &moveset, None, ground, &mut pose, &mut scratch);
        }
        let mut out = Vec::new();
        rig.transforms(&pose.rotations, pose.root_offset, &mut out);
        let ankle = |b: usize| out[rig.bones[b].unwrap()].translation;
        (gait, [ankle(bone::FOOT_L), ankle(bone::FOOT_R)])
    }

    #[test]
    fn each_foot_stands_on_the_ground_under_it_and_the_hips_come_down_to_the_lower() {
        let rig = rig(0.0);
        // Level: nothing lowered, both ankles at their height over the origin.
        let (gait, ankles) = stood_on(&rig, &flat_ground, 60);
        assert_eq!(gait.drop, 0.0);
        for (foot, at) in ankles.iter().enumerate() {
            assert!((at.y - rig.ankle_height[foot]).abs() < 1e-3, "{at:?}");
        }
        // Across a slope rising to the left (+X) half a metre a metre: the left foot stands 5 cm
        // up it, the right 5 cm down, each on the ground under it, and the hips are lowered for
        // the right leg (straight at rest) to reach down.
        let slope = |x: f32, _z: f32| 0.5 * x;
        let (gait, ankles) = stood_on(&rig, &slope, 60);
        for (foot, at) in ankles.iter().enumerate() {
            let on = rig.ankle_height[foot] + slope(at.x, at.z);
            assert!((at.y - on).abs() < 5e-3, "foot {foot} at {at:?}, the ground {on}");
        }
        assert!(gait.drop > 0.04 && gait.drop < 0.07, "{}", gait.drop);
    }

    #[test]
    fn the_hips_come_down_no_further_than_drop_most_however_far_the_ground_falls() {
        let rig = rig(0.0);
        let cliff = |x: f32, _z: f32| if x < 0.0 { -5.0 } else { 0.0 };
        let (gait, ankles) = stood_on(&rig, &cliff, 120);
        assert!((gait.drop - DROP_MOST * rig.leg_length).abs() < 1e-3, "{}", gait.drop);
        // The foot over the drop reaches down no further than its leg does.
        assert!(ankles[1].y > rig.ankle_height[1] - FLOOR_REACH * rig.leg_length - 1e-3, "{:?}", ankles[1]);
    }

    #[test]
    fn a_foot_starting_or_ending_a_settling_step_moves_with_the_ground_once_that_frame() {
        let rig = rig(0.0);
        let moveset = Moveset::default();
        let (mut gait, mut pose, mut scratch) =
            (Gait::default(), Pose { rotations: Vec::new(), root_offset: V3::ZERO }, Vec::new());
        gait.pose_into(&rig, &moveset, &mut pose, &mut scratch);
        // Coming to a stand while turning, the left foot 20 cm ahead of its mark.
        (gait.idle, gait.speed, gait.velocity, gait.spin) = (1.0, 0.5, [0.0, 0.5], 3.0);
        let elapsed = 1.0 / 60.0;
        let mut feet = |gait: &mut Gait| {
            gait.feet(&rig, &mut pose.clone(), &mut scratch, &[1.0, 1.0], [0.0, 0.0], 1.0, elapsed, 0.0, &flat_ground);
        };
        let carried = |at: V3| {
            Quat::from_axis_angle(V3::Y, -3.0 * elapsed).rotate(at) + V3::new(0.0, 0.0, -0.5 * elapsed)
        };
        let lock = V3::new(0.1, rig.ankle_height[0], 0.2);
        (gait.locks, gait.steps) = ([Some(lock), None], [None, None]);
        feet(&mut gait);
        let (from, _) = gait.steps[0].expect("the foot steps onto its mark");
        assert!((from - carried(lock)).length() < 1e-6, "{from:?}, not {:?}", carried(lock));
        // Set down, it stands on its mark (a planted foot of the same clip, just landed), not beside it.
        gait.steps[0] = Some((from, 1.0));
        feet(&mut gait);
        assert_eq!(gait.steps[0], None);
        let set_down = gait.locks[0].expect("the foot is held where it is set down");
        (gait.locks[0], gait.release[0]) = (None, V3::ZERO);
        gait.speed = 1.0;
        feet(&mut gait);
        assert_eq!(gait.locks[0], Some(set_down));
    }

    #[test]
    fn a_style_without_shoulder_rhythm_poses_exactly_as_before() {
        let rig = rig(0.0);
        let pose_with = |rhythm: f32| {
            let moveset = Moveset { style: GaitStyle { shoulder_rhythm: rhythm, breath: 0.0, ..GaitStyle::default() }, ..Moveset::default() };
            let (mut pose, mut scratch) = (Pose { rotations: Vec::new(), root_offset: V3::ZERO }, Vec::new());
            Gait::default().pose_into(&rig, &moveset, &mut pose, &mut scratch);
            pose
        };
        // With no clips the figure stands in the canonical rest pose, which is this skeleton's
        // own: nothing for the shoulders to follow either way, and the default style has none.
        assert_eq!(GaitStyle::default().shoulder_rhythm, 0.0);
        assert_eq!(pose_with(0.0), pose_with(1.0));
        // On a skeleton that rests with its arms down, the same pose has its arms raised.
        let sloping = self::rig(0.7);
        let pose_on = |rhythm: f32| {
            let moveset = Moveset { style: GaitStyle { shoulder_rhythm: rhythm, ..GaitStyle::default() }, ..Moveset::default() };
            let (mut pose, mut scratch) = (Pose { rotations: Vec::new(), root_offset: V3::ZERO }, Vec::new());
            Gait::default().pose_into(&sloping, &moveset, &mut pose, &mut scratch);
            pose.rotations[sloping.bones[bone::SHOULDER_L].unwrap()]
        };
        assert_eq!(pose_on(0.0), Quat::IDENTITY);
        assert!(pose_on(1.0).angle() > 0.1);
    }
}
