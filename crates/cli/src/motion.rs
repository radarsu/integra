//! `integra model motion`: the steps between a library's take and a clip that a finishing script
//! (`integra/scripts/motion/`) cannot take itself. A key-pose file compiled to the clip it plays
//! as (to start or end a take on an authored pose exactly), the reference body the compiler and
//! the critic pose every motion on (to measure and reach with), the compiler's anatomy pass over
//! a finished clip (elbows and knees back on their hinges), and a figure's joints frame by frame
//! as the game plays its actions over its gait, foot locks and settling steps included (to see a
//! hand-over from one clip to the figure's own standing as the game makes it, on either body).

use std::path::{Path, PathBuf};

use clap::Subcommand;
use integra_model::anim::humanoid::{BONE_COUNT, BONES, PARENTS, bone};
use integra_model::anim::keyframe::Tuning;
use integra_model::anim::{Body, Clip, ClipFile, KeyframeFile, Track, anatomy, locomotion::flat_ground};
use integra_model::{ActionLayer, ActionSet, Motion, Moveset, Pose, Rig};
use serde_json::{Value, json};

use crate::model::{Disk, gait_for};

#[derive(Subcommand)]
pub enum MotionCommand {
    /// Compile a key-pose file to the clip it plays as, written as clips are.
    Compile {
        file: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// The keys alone, the compiler's passes off.
        #[arg(long)]
        plain: bool,
    },
    /// The reference body: per canonical bone its name, parent and rest offset from its parent's
    /// joint (leg lengths; the hips' from the ground under them), one leg length in metres and
    /// the ankle's height over the sole.
    Body,
    /// The compiler's anatomy pass (`anatomy::hinges`) over a clip's frames from `--from` on:
    /// each upper arm and thigh rolled about its length until its elbow or knee bends about its
    /// hinge. The frames before `--from` are kept bit for bit.
    Hinge {
        clip: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        from: usize,
    },
    /// A figure as the game plays it: `recipe` baked, standing in its gait's idle (`--style`),
    /// holding `--hold` from before its first frame, then at `--at` seconds letting go of it and
    /// playing `--play` once, for `--seconds` in all. Per frame (`--fps`): where its joints are,
    /// metres in its model space (+Z its facing, the actor's point the origin), the foot locks
    /// and the settling steps under way.
    Trace {
        recipe: PathBuf,
        #[arg(long)]
        style: Option<PathBuf>,
        #[arg(long)]
        actions: PathBuf,
        #[arg(long)]
        hold: Option<String>,
        #[arg(long)]
        play: Option<String>,
        #[arg(long, default_value_t = 0.0)]
        at: f32,
        #[arg(long, default_value_t = 4.0)]
        seconds: f32,
        #[arg(long, default_value_t = 30.0)]
        fps: f32,
    },
}

pub fn run(command: MotionCommand) -> Result<Value, String> {
    match command {
        MotionCommand::Compile { file, out, plain } => compile(&file, &out, plain),
        MotionCommand::Body => Ok(body()),
        MotionCommand::Hinge { clip, out, from } => hinge(&clip, &out, from),
        MotionCommand::Trace { recipe, style, actions, hold, play, at, seconds, fps } => {
            trace(&recipe, style.as_deref(), &actions, hold.as_deref(), play.as_deref(), at, seconds, fps)
        }
    }
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn absolute(path: &Path) -> Result<String, String> {
    let absolute = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(absolute.to_string_lossy().replace('\\', "/"))
}

fn compile(file: &Path, out: &Path, plain: bool) -> Result<Value, String> {
    let keys = KeyframeFile::parse(&read(file)?).map_err(|e| format!("{}: {e}", file.display()))?;
    let track = if plain { keys.track_as(&Tuning::NONE) } else { keys.track() }?;
    let clip = track.file(&keys.name, &keys.note);
    std::fs::write(out, clip.to_json()).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(json!({ "clip": out.display().to_string(), "frames": track.frames.len(), "fps": track.fps }))
}

fn body() -> Value {
    let body = Body::standard();
    json!({
        "leg": body.leg,
        "ankle": body.ankle,
        "bones": BONES,
        "parents": PARENTS,
        "offsets": body.offsets.iter().map(|v| v.to_array()).collect::<Vec<_>>(),
    })
}

fn hinge(path: &Path, out: &Path, from: usize) -> Result<Value, String> {
    let file: ClipFile = serde_json::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    let clip = Clip::from_file(&file)?;
    let mut track = Track::of(&clip);
    let from = from.min(track.frames.len());
    anatomy::hinges(&Body::standard(), &mut track.frames[from..], false, 1.0);
    let mut hinged = track.file(&file.name, &file.source);
    // What the pass did not touch stays as it was written, bit for bit.
    let kept = from * BONE_COUNT * 3;
    hinged.rotations[..kept].copy_from_slice(&file.rotations[..kept]);
    hinged.speed = file.speed;
    hinged.contacts = file.contacts.clone();
    std::fs::write(out, hinged.to_json()).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(json!({ "clip": out.display().to_string(), "frames": track.frames.len(), "hinged_from": from }))
}

#[allow(clippy::too_many_arguments)]
fn trace(
    recipe: &Path,
    style: Option<&Path>,
    actions: &Path,
    hold: Option<&str>,
    play: Option<&str>,
    at: f32,
    seconds: f32,
    fps: f32,
) -> Result<Value, String> {
    let baked = integra_model::bake_file(&absolute(recipe)?, &Disk)?;
    let moveset = match style {
        Some(path) => Moveset::load(&absolute(path)?, &Disk)?,
        None => Moveset::default(),
    };
    let set = ActionSet::load(&absolute(actions)?, &Disk)?;
    let index = |name: &str| set.index(name).ok_or_else(|| format!("unknown action {name}"));
    let held = hold.map(index).transpose()?;
    let played = play.map(index).transpose()?;
    let rig = Rig::bind(&baked.skeleton);
    let mut gait = gait_for(&rig, &moveset, "idle", 0.0, None)?;
    let mut layer = ActionLayer::default();
    // Held from before the first frame, as a cut-scene's hold is: never played into.
    if let Some(id) = held {
        layer.hold(Some(id), &set);
        layer.update(1.0, 0.0, 0.0, &set, |_| {});
    }
    let mut pose = Pose::rest(&baked.skeleton);
    let (mut scratch, mut transforms) = (Vec::new(), Vec::new());
    let named = [
        ("hips", bone::HIPS),
        ("chest", bone::CHEST),
        ("head", bone::HEAD),
        ("hand.l", bone::HAND_L),
        ("hand.r", bone::HAND_R),
        ("knee.l", bone::SHIN_L),
        ("knee.r", bone::SHIN_R),
        ("ankle.l", bone::FOOT_L),
        ("ankle.r", bone::FOOT_R),
        ("toe.l", bone::TOE_L),
        ("toe.r", bone::TOE_R),
    ];
    let round = |v: f32| (v * 10000.0).round() / 10000.0;
    let point = |v: integra_model::V3| json!([round(v.x), round(v.y), round(v.z)]);
    let step = 1.0 / 120.0;
    let every = (1.0 / fps.max(1.0) / step).round().max(1.0) as usize;
    let count = (seconds.max(0.0) / step).round() as usize;
    let mut frames = Vec::new();
    let mut started = false;
    for n in 0..=count {
        let t = n as f32 * step;
        if !started && t >= at {
            started = true;
            if let Some(id) = played {
                layer.hold(None, &set);
                layer.play(id, &set);
            }
        }
        let dt = if n == 0 { 0.0 } else { step };
        gait.update(dt, Motion { speed: 0.0, grounded: true, ..Motion::default() }, &rig, &moveset);
        layer.update(dt, 0.0, gait.air, &set, |_| {});
        gait.pose_actions_into(&rig, &moveset, Some((&layer, &set)), &flat_ground, &mut pose, &mut scratch);
        if n % every != 0 {
            continue;
        }
        rig.transforms(&pose.rotations, pose.root_offset, &mut transforms);
        let mut joints = serde_json::Map::new();
        for (name, b) in named {
            if let Some(i) = rig.bones[b] {
                joints.insert(name.into(), point(transforms[i].translation));
            }
        }
        frames.push(json!({
            "t": round(t),
            "playing": layer.playing().map(|(id, time)| json!([set.actions[id].name, round(time)])),
            "joints": joints,
            "locks": gait.locks.map(|l| l.map(point)),
            "steps": gait.steps.map(|s| s.map(|(_, t)| round(t))),
        }));
    }
    Ok(json!({ "recipe": recipe.display().to_string(), "leg": rig.leg_length, "frames": frames }))
}
