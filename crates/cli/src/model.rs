//! `integra model`: bake a recipe and report on it, or render it from four sides (and its face)
//! into one PNG. This is how an author, a language model included, sees what a recipe makes.

use std::path::{Path, PathBuf};
use std::time::Instant;

use integra_kernel::{Backdrop, Partition, Presenter};
use integra_model::cloth::ClothState;
use integra_model::pose::skinning as bone_skinning;
use integra_model::{
    ActionLayer, ActionSet, Baked, Gait, Heading, Motion, Moveset, Pose, Quat, Rig, Rigid, Skeleton, V3, Vertex,
};
use integra_render::{Camera, Frame, Instance, Lighting, MeshBatch, ModelId, ModelInstance, Renderer, Shared, Tints};
use serde_json::{Value, json};

use crate::regions;

mod pose;

pub use self::pose::pose;

/// Recipe files straight from disk, by absolute path.
pub(crate) struct Disk;

impl integra_model::Files for Disk {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
}

fn bake(recipe: &Path) -> Result<(Baked, f64), String> {
    let absolute = std::path::absolute(recipe).map_err(|e| format!("{}: {e}", recipe.display()))?;
    let path = absolute.to_string_lossy().replace('\\', "/");
    let start = Instant::now();
    let baked = integra_model::bake_file(&path, &Disk)?;
    Ok((baked, start.elapsed().as_secs_f64() * 1000.0))
}

fn report(recipe: &Path, baked: &Baked, bake_ms: f64) -> Value {
    let (lo, hi) = baked.bounds;
    // Appeal numbers (distinctiveness per morph group, proportions) need the resolved recipe.
    let appeal = std::path::absolute(recipe)
        .ok()
        .and_then(|p| integra_model::recipe::load(&p.to_string_lossy().replace('\\', "/"), &Disk).ok())
        .map(|m| integra_model::appeal::measure(&m))
        .filter(|a| !a.meshes.is_empty() || a.proportions.is_some());
    json!({
        "appeal": appeal,
        "recipe": recipe.display().to_string(),
        "name": baked.name,
        "bake_ms": (bake_ms * 10.0).round() / 10.0,
        "vertices": baked.report.vertices,
        "triangles": baked.report.triangles,
        "grid": baked.report.grid,
        "bones": baked.skeleton.bones.len(),
        "joints": baked.skeleton.bones.iter()
            .map(|b| (b.name.clone(), json!(b.at.to_array().map(|x| (x as f64 * 1000.0).round() / 1000.0))))
            .collect::<serde_json::Map<_, _>>(),
        "materials": baked.materials.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
        "culled_triangles": baked.report.culled,
        "far": baked.far.as_ref().map(|f| json!({
            "triangles": f.indices.len() / 3,
            "error_mm": (f.error as f64 * 10_000.0).round() / 10.0,
        })),
        "hair_cards": baked.report.hair_cards,
        "cloth": baked.cloth.as_ref().map(|c| json!({
            "pieces": c.pieces.iter().map(|p| json!({ "name": p.name, "particles": p.end - p.start }))
                .collect::<Vec<_>>(),
            "particles": c.particles.len(),
            "pins": c.pins(),
            "constraints": c.constraints.len(),
            "colliders": c.colliders.len(),
            "vertices": c.render.len(),
        })),
        "slings": baked.slings.iter().map(|s| json!({
            "bone": baked.skeleton.bones[s.bone as usize].name,
            "gear": s.gear.len(),
            "sentinels": s.sentinels.len(),
        })).collect::<Vec<_>>(),
        "textures": baked.textures.as_ref().map(|t| [t.width, t.height]),
        "detail": (baked.report.charts > 0).then(|| json!({
            "charts": baked.report.charts,
            "texels": baked.report.texels,
            "texel": baked.report.texel,
            "seams": baked.report.seams,
        })),
        "decals": baked.report.decal_coverage.iter().map(|(n, c)| json!({ "name": n, "vertices": c })).collect::<Vec<_>>(),
        "bounds": { "min": lo.to_array(), "max": hi.to_array(), "height": hi.y - lo.y },
        "warnings": baked.report.warnings,
    })
}

pub fn bake_report(recipe: &Path, textures: Option<&Path>, obj: Option<&Path>) -> Result<Value, String> {
    let (baked, ms) = bake(recipe)?;
    if let (Some(dir), Some(t)) = (textures, &baked.textures) {
        for (name, data) in [("base_color", &t.base_color), ("normal", &t.normal), ("orm", &t.orm)] {
            write_png(&dir.join(format!("{name}.png")), t.width, t.height, data)?;
        }
    }
    if let Some(path) = obj {
        write_obj(path, &baked)?;
    }
    Ok(report(recipe, &baked, ms))
}

/// `baked`'s surface at rest as Wavefront OBJ: its positions and triangles (welded where they
/// share a position), nothing else.
fn write_obj(path: &Path, baked: &Baked) -> Result<(), String> {
    use std::fmt::Write as _;
    let mut index: std::collections::HashMap<[u32; 3], usize> = std::collections::HashMap::new();
    let mut out = String::new();
    let mut of: Vec<usize> = Vec::with_capacity(baked.vertices.len());
    for v in &baked.vertices {
        let key = v.position.map(f32::to_bits);
        let next = index.len() + 1;
        let i = *index.entry(key).or_insert_with(|| {
            let _ = writeln!(out, "v {} {} {}", v.position[0], v.position[1], v.position[2]);
            next
        });
        of.push(i);
    }
    for t in baked.indices.chunks_exact(3) {
        let _ = writeln!(out, "f {} {} {}", of[t[0] as usize], of[t[1] as usize], of[t[2] as usize]);
    }
    std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

/// `integra model critique`: each file's motion measured and judged ([`integra_model::anim::critic`]).
pub fn critique(files: &[PathBuf], plain: bool) -> Result<Value, String> {
    use integra_model::anim::{Body, Clip, Track, critic, keyframe};
    let body = Body::standard();
    let mut out = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let track = if value.get("keys").is_some() {
            let file = keyframe::KeyframeFile::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            if plain { file.track_as(&keyframe::Tuning::NONE) } else { file.track() }
        } else {
            Clip::parse(&text).map(|clip| Track::of(&clip))
        }
        .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut report = serde_json::to_value(critic::critique(&track, &body)).map_err(|e| e.to_string())?;
        report["file"] = json!(path.display().to_string());
        out.push(report);
    }
    Ok(json!({ "critiques": out }))
}

/// `integra model deform`: deformation around the joints across the range-of-motion poses.
pub fn deform(recipe: &Path) -> Result<Value, String> {
    use integra_model::deform::{Skinning, measure, poke_through};
    use integra_model::pose::{RANGE, range_of_motion};
    let (baked, bake_ms) = bake(recipe)?;
    let round = |v: f32| (v * 10000.0).round() / 10000.0;
    let mut out = json!({ "recipe": recipe.display().to_string(), "bake_ms": bake_ms.round(),
                          "poses": RANGE[1..] });
    for (key, how) in [
        ("linear", Skinning::Linear),
        ("dual_quaternion", Skinning::DualQuaternion),
        ("centre_of_rotation", Skinning::CentreOfRotation),
    ] {
        // Hair cards are strips, not a surface with volume: they would only blur the neck's numbers.
        let m = measure(&baked, how, |i| baked.vertices[i].material & integra_model::hair::HAIR == 0);
        let poses: Vec<_> = (1..RANGE.len()).map(|i| range_of_motion(&baked.skeleton, i)).collect();
        let poke = poke_through(&baked, &poses, how);
        out[key] = json!({
            "volume_change": round(m.volume_change),
            "poke_through": poke.iter().map(|p| round(*p)).collect::<Vec<_>>(),
            "poke_through_mean": round(poke.iter().sum::<f32>() / poke.len().max(1) as f32),
            "joints": m.joints.iter().map(|j| json!({
                "joint": j.joint, "triangles": j.triangles, "strain_mean": round(j.strain_mean),
                "strain_p95": round(j.strain_p95), "volume_loss": round(j.volume_loss), "collapsed": round(j.collapsed),
            })).collect::<Vec<_>>(),
        });
    }
    Ok(out)
}

/// A pose to render: the rest pose, or the gait in a state at a phase.
#[derive(Clone)]
pub struct PoseChoice {
    pub action: Option<String>,
    pub actions: Option<PathBuf>,
    pub name: String,
    pub phase: f32,
    pub style: Option<PathBuf>,
    /// Ground speed override, m/s.
    pub speed: Option<f32>,
    /// Phases across the sheet (1: the five-view turnaround at `phase`).
    pub frames: u32,
    /// Views for a multi-frame sheet.
    pub views: Vec<String>,
    /// Face close-ups (front, three-quarter, side) instead of the turnaround's views, with this
    /// many metres more over the head.
    pub portrait: Option<f32>,
    /// Seconds of the motion leading into the pose to simulate cloth over (0: cloth skinned).
    pub settle: f32,
}

const POSES: &str = "rest, range (or one of its poses: arms-down, arms-up, guard, arms-back, squat, kick, twist, stance), idle, walk, jog, run (any cycle by its clip's name), sprint, jump, fall, land, sequence, cut";

/// Seconds the `cut` pose covers (after a second of running ahead).
const CUT_SECONDS: f32 = 2.4;

/// Poses of a looping action's loop that its sheets' framing fits ([`render_turnaround`]).
const LOOP_FRAMING_SAMPLES: usize = 64;

/// The `cut` pose's steering `t` seconds in: run ahead (+Z), reverse (-Z), cut to the left
/// (+X), stop. The way to go: a unit vector, or zero.
fn cut_wish(t: f32) -> V3 {
    match t {
        t if t < 0.5 => V3::new(0.0, 0.0, 1.0),
        t if t < 1.3 => V3::new(0.0, 0.0, -1.0),
        t if t < 1.9 => V3::new(1.0, 0.0, 0.0),
        _ => V3::ZERO,
    }
}

/// The gait and its facing (yaw) `phase` (0..1) through the `cut` pose: a runner steered the way
/// the game steers players (velocity towards the way to go at `speed` m/s, default 7, changing
/// by at most 70 m/s²) and faced by a [`Heading`], after a second running ahead.
fn cut_for(rig: &Rig, moveset: &Moveset, phase: f32, speed: Option<f32>) -> (Gait, f32) {
    let run = speed.unwrap_or(7.0);
    let dt = 1.0 / 60.0;
    let mut gait = Gait::default();
    let mut heading = Heading::new(0.0);
    let mut velocity = V3::new(0.0, 0.0, run);
    let until = 1.0 + phase.rem_euclid(1.0) * CUT_SECONDS;
    let mut t = 0.0;
    while t < until {
        let wish = if t < 1.0 { V3::new(0.0, 0.0, 1.0) } else { cut_wish(t - 1.0) };
        let delta = wish * run - velocity;
        let step = 70.0 * dt;
        velocity += if delta.length() > step { delta.normalize() * step } else { delta };
        let before = heading.yaw;
        let target = (wish.length() > 0.0).then(|| wish.x.atan2(wish.z));
        heading.update(dt, target, &moveset.style, 1.0);
        let turn_rate = ((heading.yaw - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI)
            / dt;
        let (sin, cos) = heading.yaw.sin_cos();
        let local = [velocity.x * cos - velocity.z * sin, velocity.x * sin + velocity.z * cos];
        let motion =
            Motion { speed: velocity.length(), velocity: local, grounded: true, turn_rate, ..Motion::default() };
        gait.update(dt, motion, rig, moveset);
        gait.pose(rig, moveset);
        t += dt;
    }
    (gait, heading.yaw)
}

/// `pose` with the whole figure turned `yaw` about +Y through the model's origin (its feet).
fn turned(mut pose: Pose, skeleton: &Skeleton, yaw: f32) -> Pose {
    let q = Quat::from_axis_angle(V3::Y, yaw);
    if let Some(root) = skeleton.bones.iter().position(|b| b.parent.is_none()) {
        let at = skeleton.bones[root].at;
        pose.rotations[root] = q * pose.rotations[root];
        pose.root_offset = q.rotate(at + pose.root_offset) - at;
    }
    pose
}

/// Seconds the `jump` pose covers: push-off, flight, landing and settling back.
const JUMP_SECONDS: f32 = 1.6;

/// Gravity on a jump rising (or falling) at `vertical` m/s, in a stylised arcade jump (22 m/s²,
/// × 1.7 rising, × 0.3 within 4 m/s of the apex, × 2.3 falling).
fn jump_gravity(vertical: f32) -> f32 {
    let far = if vertical > 0.0 { 1.7 } else { 2.3 };
    let x = (vertical.abs() / 4.0).min(1.0);
    22.0 * (0.3 + (far - 0.3) * x * x * (3.0 - 2.0 * x))
}

/// Seconds the `sequence` pose covers.
const SEQUENCE_SECONDS: f32 = 6.0;

/// The `sequence` pose's script at `t` seconds: stand, run off, jump (and fall back), land
/// running, dash, stop. Ground speed, vertical speed, grounded.
fn sequence(style_jump: f32, run: f32, dash: f32, t: f32) -> (f32, f32, bool) {
    let gravity = 2.0 * style_jump / 0.8;
    let ramp = |from: f32, to: f32, start: f32| from + (to - from) * ((t - start) / 0.15).clamp(0.0, 1.0);
    match t {
        t if t < 0.6 => (0.0, 0.0, true),
        t if t < 1.8 => (ramp(0.0, run, 0.6), 0.0, true),
        t if t < 2.6 => (run, style_jump - gravity * (t - 1.8), false),
        t if t < 3.6 => (run, 0.0, true),
        t if t < 4.8 => (ramp(run, dash, 3.6), 0.0, true),
        _ => (ramp(dash, 0.0, 4.8), 0.0, true),
    }
}

/// The style file and its clips, from disk.
fn moveset(style: &Option<PathBuf>) -> Result<Moveset, String> {
    let Some(path) = style else { return Ok(Moveset::default()) };
    let absolute = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Moveset::load(&absolute.to_string_lossy().replace('\\', "/"), &Disk)
}

/// The gait in state `name`, at `phase` (0..1 through the cycle, the jump, the fall or the
/// landing), settled for a couple of seconds first.
pub fn gait_for(rig: &Rig, moveset: &Moveset, name: &str, phase: f32, speed: Option<f32>) -> Result<Gait, String> {
    let style = &moveset.style;
    let cycle_speed = |cycle: &str| {
        style.cycles.iter().find(|c| Path::new(&c.clip).file_stem().is_some_and(|s| s == cycle)).map(|c| c.speed)
    };
    let jump = style.jump_speed;
    let ground_speed = match name {
        "idle" | "jump" | "fall" | "land" | "sequence" => 0.0,
        "sprint" => style.sprint_speed,
        other => cycle_speed(other).ok_or_else(|| format!("unknown pose `{other}` ({POSES})"))?,
    };
    let ground_speed = speed.unwrap_or(ground_speed);
    let mut gait = Gait::default();
    let dt = 1.0 / 60.0;
    if name == "sequence" {
        // Play the script up to the phase's moment, posing every frame (foot locks need it).
        let run = speed.unwrap_or_else(|| style.cycles.last().map_or(6.0, |c| c.speed));
        let until = phase.rem_euclid(1.0) * SEQUENCE_SECONDS;
        let mut t = 0.0;
        while t < until {
            let (speed, vertical_speed, grounded) = sequence(jump, run, style.sprint_speed, t);
            gait.update(dt, Motion { speed, vertical_speed, grounded, ..Motion::default() }, rig, moveset);
            gait.pose(rig, moveset);
            t += dt;
        }
        return Ok(gait);
    }
    let settle = |gait: &mut Gait, motion: Motion, seconds: f32| {
        for _ in 0..(seconds / dt) as usize {
            gait.update(dt, motion, rig, moveset);
        }
    };
    let on_ground = Motion { speed: ground_speed, grounded: true, ..Motion::default() };
    settle(&mut gait, on_ground, 2.0);
    let phase = phase.rem_euclid(1.0);
    match name {
        "jump" => {
            // Take off at the jump speed, fly the arc down to the ground and land, posing every
            // frame (the push-off holds the feet down; landed feet lock).
            let until = phase * JUMP_SECONDS;
            let (mut height, mut vertical, mut airborne, mut t) = (0.0f32, jump, true, 0.0);
            while t < until {
                let step = dt.min(until - t);
                if airborne {
                    vertical -= jump_gravity(vertical) * step;
                    height += vertical * step;
                    airborne = height > 0.0;
                }
                let motion = if airborne {
                    Motion { vertical_speed: vertical, grounded: false, height, ..on_ground }
                } else {
                    on_ground
                };
                gait.update(step, motion, rig, moveset);
                gait.pose(rig, moveset);
                t += step;
            }
        }
        "fall" => {
            // Walk off an edge, then fall ever faster.
            settle(&mut gait, Motion { vertical_speed: -0.1, grounded: false, ..on_ground }, 0.3);
            gait.vertical_speed = -jump * 2.0 * phase;
            gait.air_time = 0.3 + phase;
        }
        "land" => {
            settle(&mut gait, Motion { vertical_speed: jump, grounded: false, ..on_ground }, 0.3);
            gait.vertical_speed = -jump;
            settle(&mut gait, on_ground, 1.0 / 60.0);
            gait.landing = phase * style.land_seconds;
            gait.air = 0.0;
        }
        _ => {
            gait.phase = phase;
            gait.time = phase * moveset.idle.as_ref().map(|c| c.duration()).unwrap_or(4.0);
        }
    }
    Ok(gait)
}

/// The pose at `phase`, and how high the body flies then (a jump's; the camera follows it, as
/// the game's does, and the figure is drawn there).
fn pose_for(baked: &Baked, choice: &PoseChoice, phase: f32) -> Result<(Pose, f32), String> {
    if choice.name == "rest" {
        return Ok((Pose::rest(&baked.skeleton), 0.0));
    }
    // Range-of-motion poses: `range` steps through them by phase, or one by name (`arms-down`).
    let range = integra_model::pose::RANGE;
    if choice.name == "range" {
        let i = (phase.rem_euclid(1.0) * range.len() as f32 + 1e-3) as usize;
        return Ok((integra_model::pose::range_of_motion(&baked.skeleton, i), 0.0));
    }
    if let Some(i) = range.iter().position(|n| n.replace(' ', "-") == choice.name) {
        return Ok((integra_model::pose::range_of_motion(&baked.skeleton, i), 0.0));
    }
    let moveset = moveset(&choice.style)?;
    let rig = Rig::bind(&baked.skeleton);
    if choice.name == "cut" {
        let (mut gait, yaw) = cut_for(&rig, &moveset, phase, choice.speed);
        return Ok((turned(gait.pose(&rig, &moveset), &baked.skeleton, yaw), 0.0));
    }
    let mut gait = gait_for(&rig, &moveset, &choice.name, phase, choice.speed)?;
    let height = if choice.name == "jump" && gait.air_time > 0.0 { gait.rise } else { 0.0 };
    Ok((gait.pose(&rig, &moveset), height))
}

/// Ground speed of a gait state (as `gait_for` sets it).
fn ground_speed(moveset: &Moveset, name: &str, speed: Option<f32>) -> f32 {
    let style = &moveset.style;
    let cycle = style.cycles.iter().find(|c| Path::new(&c.clip).file_stem().is_some_and(|s| s == name));
    speed.unwrap_or(match name {
        "sprint" => style.sprint_speed,
        _ => cycle.map_or(0.0, |c| c.speed),
    })
}

/// A pose with its cloth settled: `settle` seconds of the motion leading into it simulated (the
/// model travelling as it would), cloth vertices posed in model space for the pose's placement.
/// Cycles (idle, walk, run, sprint…) are played into the phase; other states are held while the
/// model moves at their velocity (a jump rising, a fall falling); range-of-motion poses are eased
/// into from rest. With the height the body flies at ([`pose_for`]).
fn settled(baked: &Baked, choice: &PoseChoice, phase: f32) -> Result<(Pose, Option<Vec<Vertex>>, f32), String> {
    if let Some(action) = &choice.action {
        let path = choice.actions.as_ref().ok_or("--action needs --actions")?;
        let path = std::path::absolute(path).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        let set = ActionSet::load(&path, &Disk)?;
        let id = set.index(action).ok_or_else(|| format!("unknown action {action}"))?;
        let clip = &set.actions[id];
        let end = clip.clip.duration() / clip.spec.rate + if clip.clip.looping { 0.0 } else { clip.spec.blend_out };
        // A loop plays on past its first round (phase 2: two loops in); a one-shot ends at 1.
        let until = if clip.clip.looping { phase.max(0.0) } else { phase.clamp(0.0, 1.0) } * end;
        let moveset = moveset(&choice.style)?;
        let rig = Rig::bind(&baked.skeleton);
        let base = if choice.name == "rest" { "idle" } else { &choice.name };
        let speed = ground_speed(&moveset, base, choice.speed);
        let mut gait = gait_for(&rig, &moveset, base, 0.0, choice.speed)?;
        let mut layer = ActionLayer::default();
        layer.play(id, &set);
        let mut pose = Pose::rest(&baked.skeleton);
        let mut scratch = Vec::new();
        let mut cloth = baked.cloth.as_ref().filter(|c| !c.is_empty() && choice.settle > 0.0).map(ClothState::new);
        let mut at = V3::ZERO;
        let mut step = |dt: f32, action: bool| {
            let motion =
                Motion { speed, grounded: !matches!(choice.name.as_str(), "fall" | "jump"), ..Motion::default() };
            gait.update(dt, motion, &rig, &moveset);
            if action {
                layer.update(dt, speed, gait.air, &set, |_| {});
            }
            gait.pose_actions_into(
                &rig,
                &moveset,
                if action { Some((&layer, &set)) } else { None },
                &integra_model::anim::locomotion::flat_ground,
                &mut pose,
                &mut scratch,
            );
            at.z += speed * dt;
            if let (Some(state), Some(data)) = (&mut cloth, &baked.cloth) {
                state.step(data, &skinning(&pose, baked), &Rigid::new(Quat::IDENTITY, at), dt, V3::ZERO);
            }
        };
        for _ in 0..(choice.settle * 60.0).ceil() as usize {
            step(1.0 / 60.0, false);
        }
        let mut elapsed = 0.0;
        while elapsed < until {
            let dt = (until - elapsed).min(1.0 / 120.0);
            step(dt, true);
            elapsed += dt;
        }
        if until == 0.0 {
            step(0.0, true);
        }
        let vertices = match (cloth.as_ref(), baked.cloth.as_ref()) {
            (Some(state), Some(data)) => {
                let mut out = Vec::new();
                state.write(data, &baked.vertices, &mut out);
                Some(out)
            }
            _ => None,
        };
        return Ok((pose, vertices, 0.0));
    }
    let (target, height) = pose_for(baked, choice, phase)?;
    let Some(cloth) = baked.cloth.as_ref().filter(|c| !c.is_empty() && choice.settle > 0.0) else {
        return Ok((target, None, height));
    };
    let dt = 1.0 / 60.0;
    let frames = (choice.settle / dt).round().max(1.0) as usize;
    let mut state = ClothState::new(cloth);
    let mut at = V3::ZERO;
    let mut place = |state: &mut ClothState, pose: &Pose, velocity: V3| {
        at += velocity * dt;
        state.step(cloth, &skinning(pose, baked), &Rigid::new(Quat::IDENTITY, at), dt, V3::ZERO);
    };
    let held = matches!(choice.name.as_str(), "rest" | "jump" | "fall" | "land" | "sequence" | "cut" | "range")
        || integra_model::pose::RANGE.iter().any(|n| n.replace(' ', "-") == choice.name);
    let pose = if held {
        let moveset = moveset(&choice.style)?;
        let velocity = match choice.name.as_str() {
            "jump" | "fall" | "land" => {
                let rig = Rig::bind(&baked.skeleton);
                let gait = gait_for(&rig, &moveset, &choice.name, phase, choice.speed)?;
                V3::new(0.0, gait.vertical_speed, ground_speed(&moveset, "run", choice.speed))
            }
            _ => V3::ZERO,
        };
        let rest = Pose::rest(&baked.skeleton);
        for f in 0..frames {
            let ease = integra_math::ease::smoothstep(0.0, 0.4, f as f32 / frames as f32);
            let pose = if choice.name == "rest" { rest.clone() } else { rest.blend(&target, ease) };
            place(&mut state, &pose, velocity);
        }
        target
    } else {
        let moveset = moveset(&choice.style)?;
        let rig = Rig::bind(&baked.skeleton);
        let speed = ground_speed(&moveset, &choice.name, choice.speed);
        let motion = Motion { speed, grounded: true, ..Motion::default() };
        // Play it once to see how far the cycle moves, then play into the phase.
        let mut probe = gait_for(&rig, &moveset, &choice.name, phase, choice.speed)?;
        for _ in 0..frames {
            probe.update(dt, motion, &rig, &moveset);
        }
        let advance = probe.phase - phase.rem_euclid(1.0);
        let mut gait = gait_for(&rig, &moveset, &choice.name, phase - advance, choice.speed)?;
        let mut pose = gait.pose(&rig, &moveset);
        for _ in 0..frames {
            gait.update(dt, motion, &rig, &moveset);
            pose = gait.pose(&rig, &moveset);
            place(&mut state, &pose, V3::new(0.0, 0.0, speed));
        }
        pose
    };
    let mut out = Vec::new();
    state.write(cloth, &baked.vertices, &mut out);
    Ok((pose, Some(out), height))
}

/// The views of a turnaround sheet: (label, model yaw in degrees, close-up of the head?).
const VIEWS: [(&str, f32, bool); 5] = [
    ("front", 0.0, false),
    ("three-quarter", 35.0, false),
    ("side", 90.0, false),
    ("back", 180.0, false),
    ("face", 20.0, true),
];

/// The views of a portrait sheet: the head and shoulders close up.
const PORTRAIT_VIEWS: [(&str, f32, bool); 3] =
    [("portrait front", 0.0, true), ("portrait three-quarter", 32.0, true), ("portrait side", 82.0, true)];

/// How a turnaround's full-body views are framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Fit {
    /// The standing frame while the pose stays in it; else everything the pose (a contact sheet
    /// row: all its frames) reaches, and the ground under it.
    Fit,
    /// Always the standing frame, following a jump's height.
    Fixed,
}

/// Which of a model's levels of detail a turnaround draws (`integra_model::far`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Level {
    /// The one the renderer picks by its size on screen (the far level where that strays under
    /// half a pixel).
    Auto,
    /// Its full mesh, however small.
    Full,
    /// Its far level (its recipe's `far`), however close: to look at it.
    Far,
}

/// What each view of a turnaround frames.
#[derive(Clone, Debug)]
pub struct Shot {
    /// A body region (`regions::REGIONS`) to frame every view on, at full resolution.
    pub focus: Option<String>,
    pub fit: Fit,
    /// A plain sky of this colour (`#rrggbb`) and no floor, instead of the grey studio.
    pub backdrop: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn turnaround(
    recipe: &Path,
    asset: Option<&Path>,
    with: &[PathBuf],
    tint: &[String],
    out: Option<PathBuf>,
    size: u32,
    shot: Shot,
    choice: PoseChoice,
    outlines: bool,
    level: Level,
) -> Result<Value, String> {
    let backdrop = match &shot.backdrop {
        Some(hex) => {
            Some(integra_math::color::hex_linear(hex).map_err(|e| format!("--backdrop {hex}: {e}"))?)
        }
        None => None,
    };
    let mut renderer = pollster::block_on(Renderer::headless(
        size,
        (size as f32 * 1.4).round() as u32,
        integra_render::Settings::default(),
    ))
    .map_err(|e| e.to_string())?;
    let (mut baked, bake_ms, prepared, surface) = match asset {
        None => {
            let (baked, bake_ms) = bake(recipe)?;
            let prepared = integra_render::Prepared::of(&baked);
            (baked, bake_ms, prepared, "baked".to_string())
        }
        Some(path) => packed(path, &renderer)?,
    };
    match (level, &mut baked.far) {
        (Level::Auto, _) => {}
        (Level::Full, far) => *far = None,
        // Straying nothing, it stands in for the full mesh at any distance.
        (Level::Far, Some(far)) => far.error = 0.0,
        (Level::Far, None) => return Err(format!("{}: no far level (`far` in its recipe)", recipe.display())),
    }
    let tints: Vec<(String, [f32; 3])> = tint
        .iter()
        .map(|t| {
            let (name, hex) = t.split_once('=').ok_or_else(|| format!("--tint {t}: MATERIAL=#rrggbb"))?;
            let colour = integra_math::color::hex_linear(hex).map_err(|e| format!("--tint {t}: {e}"))?;
            Ok((name.to_string(), colour))
        })
        .collect::<Result<_, String>>()?;
    let tinted = |b: &Baked| -> Tints {
        let index = |name: &str| b.materials.iter().position(|m| m.name == name).map(|i| i as u8);
        tints.iter().filter_map(|(name, colour)| Some((index(name)?, *colour))).collect()
    };
    let mut attachments = Vec::new();
    for path in with {
        let (attachment, _) = bake(path)?;
        let bones = attachment.skeleton.bones.iter().map(|b| baked.skeleton.find(&b.name).map(|i| (i, b.at))).collect();
        attachments.push(Attachment { model: renderer.upload_model(&attachment), bones, tints: tinted(&attachment) });
    }
    let model = renderer.upload_prepared(&baked, &prepared);
    let masks = regions::masks(&baked);
    let tints = tinted(&baked);
    let mut context =
        SheetRenderer { recipe, bake_ms, size, outlines, renderer, model, tints, attachments, shot, backdrop, masks };
    if choice.action.as_deref() == Some("all") && choice.frames > 1 {
        let path = std::path::absolute(choice.actions.as_ref().ok_or("--action all needs --actions")?)
            .map_err(|e| e.to_string())?;
        let set = ActionSet::load(&path.to_string_lossy().replace('\\', "/"), &Disk)?;
        let out = out.unwrap_or_else(|| recipe.with_extension("actions.png"));
        let stem = out.file_stem().unwrap_or_default().to_string_lossy();
        let mut reports = Vec::new();
        for action in &set.actions {
            let mut c = choice.clone();
            c.action = Some(action.name.clone());
            let file = out.with_file_name(format!("{stem}-{}.png", action.name));
            reports.push(render_turnaround(&baked, Some(file), c, &mut context)?);
        }
        let mut overview = choice;
        overview.frames = 1;
        reports.push(render_turnaround(&baked, Some(out), overview, &mut context)?);
        return Ok(json!({"sheets":reports, "surface": surface}));
    }
    let mut report = render_turnaround(&baked, out, choice, &mut context)?;
    report["surface"] = json!(surface);
    Ok(report)
}

/// A packed asset as a client has it: its model, its maps as the renderer takes them (block
/// compressed where the adapter samples the format, else decoded on the CPU), and which.
fn packed(path: &Path, renderer: &Renderer) -> Result<(Baked, f64, integra_render::Prepared, String), String> {
    use integra_model::tiers::BlockFormat;
    use integra_render::{Compressed, CompressedSurface};
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut decoded = integra_model::asset::decode(&bytes)?;
    let blocks = decoded.blocks.take();
    let baked = decoded.assemble()?;
    let mut prepared = integra_render::Prepared::of(&baked);
    let Some(blocks) = blocks else {
        let size = baked.textures.as_ref().map_or(0, |t| t.width.max(t.height));
        return Ok((baked, 0.0, prepared, format!("rgba8 {size}")));
    };
    let format = match blocks.format {
        BlockFormat::Bc7 => Compressed::Bc7,
        BlockFormat::Astc4x4 => Compressed::Astc4x4,
    };
    let what = format!("{} {}", blocks.format.name(), blocks.width.max(blocks.height));
    if renderer.compressed_formats().contains(&format) {
        let integra_model::tiers::Blocks { width, height, base_color, normal, orm, .. } = blocks;
        prepared.compressed = Some(CompressedSurface { format, width, height, base_color, normal, orm });
        prepared.surface = None;
        Ok((baked, 0.0, prepared, format!("{what}, sampled compressed")))
    } else {
        prepared.surface = Some(integra_assets::blocks::decode(&blocks)?);
        Ok((baked, 0.0, prepared, format!("{what}, decoded on the CPU (the adapter cannot sample it)")))
    }
}

struct SheetRenderer<'a> {
    recipe: &'a Path,
    bake_ms: f64,
    size: u32,
    outlines: bool,
    renderer: Renderer,
    model: ModelId,
    /// Its material tints (`--tint`).
    tints: Tints,
    /// What is drawn over it (`--with`).
    attachments: Vec<Attachment>,
    shot: Shot,
    /// The plain sky drawn behind it (linear RGB), if not the studio's.
    backdrop: Option<[f32; 3]>,
    /// Per vertex, the regions it belongs to (`regions::masks`).
    masks: Vec<u16>,
}

/// A model drawn over the turnaround's, posed by its bones: per attachment bone, the model's bone
/// of that name and the attachment's joint at rest (it follows the model's joint).
struct Attachment {
    model: ModelId,
    bones: Vec<Option<(usize, V3)>>,
    tints: Tints,
}

fn render_turnaround(
    baked: &Baked,
    out: Option<PathBuf>,
    choice: PoseChoice,
    context: &mut SheetRenderer<'_>,
) -> Result<Value, String> {
    let (recipe, bake_ms, size, outlines) = (context.recipe, context.bake_ms, context.size, context.outlines);
    // Panels: (view, phase), row by row.
    let overview = choice.action.as_deref() == Some("all");
    let overview_set = if overview {
        let path = std::path::absolute(choice.actions.as_ref().ok_or("--action all needs --actions")?)
            .map_err(|e| e.to_string())?;
        ActionSet::load(&path.to_string_lossy().replace('\\', "/"), &Disk)?
    } else {
        ActionSet::default()
    };
    let names = overview_set.actions.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
    // A looping action's sheet may start past its first loop (`--phase 1`: a whole loop after the
    // blend-in from idle; `--phase 2`: the loop after that), so its seam can be watched; a
    // one-shot's phases stop at its end.
    let action_loops = match &choice.action {
        Some(name) if !overview => {
            let path = std::path::absolute(choice.actions.as_ref().ok_or("--action needs --actions")?)
                .map_err(|e| e.to_string())?;
            let set = ActionSet::load(&path.to_string_lossy().replace('\\', "/"), &Disk)?;
            set.index(name).is_some_and(|i| set.actions[i].clip.looping)
        }
        _ => false,
    };
    let frames = if overview { names.len() as u32 } else { choice.frames.max(1) };
    let focused = context.shot.focus.is_some();
    let views: Vec<(&str, f32, bool)> = if choice.portrait.is_some() && frames == 1 {
        PORTRAIT_VIEWS.to_vec()
    } else if frames == 1 && !(focused && !choice.views.is_empty()) {
        // Focused on a region, the head close-up says nothing more: the four sides.
        VIEWS[..if focused { 4 } else { 5 }].to_vec()
    } else {
        let names = if choice.views.is_empty() { vec!["side".to_string()] } else { choice.views.clone() };
        names
            .iter()
            .map(|n| VIEWS.iter().find(|v| v.0 == n).copied().ok_or_else(|| format!("unknown view `{n}`")))
            .collect::<Result<_, _>>()?
    };
    let phases: Vec<f32> = (0..frames)
        .map(|i| {
            if overview {
                let a = &overview_set.actions[i as usize];
                let seconds = a
                    .clip
                    .event("key")
                    .map(|t| t / a.spec.rate)
                    .unwrap_or_else(|| a.clip.event("release").unwrap_or(0.0) / a.spec.rate + 0.12);
                seconds / (a.clip.duration() / a.spec.rate + if a.clip.looping { 0.0 } else { a.spec.blend_out })
            } else if choice.action.is_some() {
                let phase = (choice.phase + if frames > 1 { i as f32 / (frames - 1) as f32 } else { 0.0 }).max(0.0);
                if action_loops { phase } else { phase.min(1.0) }
            } else {
                choice.phase + i as f32 / frames as f32
            }
        })
        .collect();
    let start = Instant::now();
    let posed: Vec<(Pose, Option<Vec<Vertex>>, f32)> = phases
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut c = choice.clone();
            if overview {
                c.action = Some(names[i].clone());
            }
            settled(baked, &c, *p)
        })
        .collect::<Result<_, _>>()?;
    let settle_ms = start.elapsed().as_secs_f64() * 1000.0;
    let (lo, hi) = baked.bounds;
    let height = (hi.y - lo.y).max(0.1);
    let (panel_w, panel_h) = (size, (size as f32 * 1.4).round() as u32);
    let (columns, rows) = if frames == 1 { (views.len() as u32, 1) } else { (frames, views.len() as u32) };
    // Every frame's posed vertices (model space): what regions are projected from and framing fits.
    let points: Vec<Vec<V3>> =
        posed.iter().map(|(pose, cloth, _)| regions::posed(baked, pose, cloth.as_deref())).collect();
    // A looping action's rows are framed on its whole second loop (sampled, cloth skinned) rather
    // than on the sheet's own frames: every sheet of it gets the same camera, whichever phases it
    // draws, so sheets offset in phase interleave into one steady sequence.
    let loop_points: Vec<Vec<V3>> = if action_loops {
        let still = PoseChoice { settle: 0.0, ..choice.clone() };
        (0..LOOP_FRAMING_SAMPLES)
            .map(|i| {
                let (pose, _, _) = settled(baked, &still, 1.0 + i as f32 / LOOP_FRAMING_SAMPLES as f32)?;
                Ok(regions::posed(baked, &pose, None))
            })
            .collect::<Result<_, String>>()?
    } else {
        Vec::new()
    };
    let masks = &context.masks;
    let fov = 24f32.to_radians();
    let aspect = panel_w as f32 / panel_h as f32;
    let place = |view: (&str, f32, bool), frame: usize| {
        Rigid::new(Quat::from_axis_angle(V3::Y, view.1.to_radians()), V3::new(0.0, posed[frame].2, 0.0))
    };
    let in_world = |view, frame: usize, bit: Option<usize>| {
        let place = place(view, frame);
        points[frame]
            .iter()
            .zip(masks)
            .filter(move |(_, m)| bit.is_none_or(|b| *m >> b & 1 == 1))
            .map(move |(p, _)| place.apply(*p))
    };
    let focus_bit = match &context.shot.focus {
        Some(name) => Some(
            regions::REGIONS
                .iter()
                .position(|r| r == name)
                .ok_or_else(|| format!("unknown --focus `{name}` ({})", regions::REGIONS.join(", ")))?,
        ),
        None => None,
    };
    // The standing frame: the whole rest figure, from a little above its middle.
    let standing = |lift: f32| regions::Framing {
        focus: V3::new(0.0, lo.y + height * 0.5 + lift, 0.0),
        distance: height * 1.12 * 0.5 / (fov * 0.5).tan(),
    };
    // Full-body views (not close-ups, not focused): one framing per view, shared by its row's
    // frames so motion stays comparable. `fit` keeps the standing frame (unmoving, so a jump is
    // seen rising off the ground) while everything is in it, else frames all of the row's poses
    // and the ground under them.
    let mut framing_report = serde_json::Map::new();
    let mut row_framing: Vec<Option<regions::Framing>> = Vec::new();
    for view in &views {
        let frames_of_row = 0..posed.len();
        let how = if view.2 || focus_bit.is_some() || context.shot.fit == Fit::Fixed {
            None
        } else {
            let turn = Rigid::new(Quat::from_axis_angle(V3::Y, view.1.to_radians()), V3::ZERO);
            let all = || {
                let own = if loop_points.is_empty() { frames_of_row.clone() } else { 0..0 };
                own.flat_map(|f| in_world(*view, f, None))
                    .chain(loop_points.iter().flatten().map(move |p| turn.apply(*p)))
            };
            let still = standing(0.0);
            let lens = regions::Lens::new(&still.camera(fov), panel_w, panel_h);
            if regions::all_in_view(all(), &lens, 0.02) {
                framing_report.insert(view.0.to_string(), json!("standing"));
                Some(still)
            } else {
                let (x0, x1, z) =
                    all().fold((f32::MAX, f32::MIN, 0.0f32), |(a, b, z), p| (a.min(p.x), b.max(p.x), z.max(p.z)));
                let ground = [V3::new(x0, lo.y, z), V3::new(x1, lo.y, z)];
                framing_report.insert(view.0.to_string(), json!("fitted"));
                Some(regions::fit(all().chain(ground), fov, aspect, 0.04, 0.2))
            }
        };
        row_framing.push(how);
    }

    let start = Instant::now();
    let renderer = &mut context.renderer;
    let model = context.model;
    // A neutral studio floor, wide enough to read as a horizon, catching the key light's shadow;
    // none against a backdrop.
    let floor = [Instance::new([0.0, lo.y - 0.05, 0.0], [30.0, 0.05, 30.0], [0.2, 0.2, 0.21]).with_roughness(0.65)];
    let floor: &[Instance] = if context.backdrop.is_some() { &[] } else { &floor };
    let mut lighting = Lighting::portrait();
    if let Some(colour) = context.backdrop {
        lighting.sky.zenith = colour;
        lighting.sky.horizon = colour;
        lighting.sky.ground = colour;
    }
    let head = baked.skeleton.find("head");
    let sheet_row = (panel_w * columns * 4) as usize;
    let mut sheet = vec![0u8; sheet_row * (panel_h * rows) as usize];
    let mut cells = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let (view_index, frame_index) =
                if frames == 1 { (column as usize, 0) } else { (row as usize, column as usize) };
            let view = views[view_index];
            let (pose, cloth, flying) = &posed[frame_index];
            let (label, yaw, close_up) = view;
            let turn = Quat::from_axis_angle(V3::Y, yaw.to_radians());
            // Close-ups follow the posed head.
            let head = head.map(|h| turn.rotate(pose.bone_transforms(&baked.skeleton)[h].translation));
            let lift = V3::new(0.0, *flying, 0.0);
            let framing = if let Some(bit) = focus_bit {
                let region = in_world(view, frame_index, Some(bit));
                if region.clone().next().is_none() {
                    return Err(format!("{}: the model has no `{}` region", recipe.display(), regions::REGIONS[bit]));
                }
                regions::fit(region, fov, aspect, 0.12, 0.06)
            } else if let Some(f) = row_framing[view_index] {
                f
            } else {
                // A portrait frames the face from brow to collarbones, centred a little above the eyes.
                let (focus, frame_height) = match (close_up, head, choice.portrait) {
                    (true, Some(h), Some(headroom)) => {
                        (V3::new(h.x, h.y + 0.075 + headroom * 0.5, h.z) + lift, 0.36 + headroom)
                    }
                    (true, Some(h), None) => (V3::new(h.x, h.y + 0.1, h.z) + lift, 0.42),
                    _ => (standing(0.0).focus + lift, height * 1.12),
                };
                regions::Framing { focus, distance: frame_height * 0.5 / (fov * 0.5).tan() }
            };
            let camera = framing.camera(fov);
            let placed = Rigid::new(turn, lift);
            let rect = [column * panel_w, row * panel_h, panel_w, panel_h];
            let lens = regions::Lens::new(&camera, panel_w, panel_h);
            let view_name = label.trim_start_matches("portrait ").to_string();
            cells.push(regions::Cell {
                name: if frames == 1 { view_name.clone() } else { format!("{view_name}/{frame_index}") },
                view: view_name,
                frame: (frames > 1).then_some(frame_index as u32),
                phase: (frames > 1).then(|| {
                    let p = phases[frame_index];
                    if choice.action.is_some() { p } else { p.rem_euclid(1.0) }
                }),
                action: overview.then(|| names[frame_index].clone()),
                rect,
                camera: (&camera).into(),
                regions: regions::project(&points[frame_index], masks, &placed, &lens, rect),
            });
            let transform = placed.to_cols();
            let bones = skinning(pose, baked);
            let tints = context.tints;
            let mut instances = vec![ModelInstance {
                model,
                transform,
                bones: Shared::from(bones),
                tints,
                cloth: cloth.as_deref().map_or(Shared::EMPTY, Shared::from),
                flash: ModelInstance::NO_FLASH,
                dissolve: ModelInstance::SOLID,
            }];
            if !context.attachments.is_empty() {
                let joints = pose.bone_transforms(&baked.skeleton);
                for attachment in &context.attachments {
                    let bones = attachment
                        .bones
                        .iter()
                        .map(|bone| match bone.and_then(|(i, at)| Some((joints.get(i)?, at))) {
                            Some((joint, at)) => bone_skinning(joint, at),
                            None => Rigid::IDENTITY,
                        })
                        .collect::<Vec<_>>();
                    let tints = attachment.tints;
                    instances.push(ModelInstance {
                        model: attachment.model,
                        transform,
                        bones: Shared::from(bones),
                        tints,
                        cloth: Shared::EMPTY,
                        flash: ModelInstance::NO_FLASH,
                        dissolve: ModelInstance::SOLID,
                    });
                }
            }
            let frame = Frame {
                vfx: integra_render::Vfx::NONE,
                camera,
                meshes: &[],
                blades: integra_render::Blades::NONE,
                boxes: floor,
                box_sets: &[],
                spheres: &[],
                models: &instances,
                particles: &[],
                guides: integra_render::Guides::NONE,
                effects: integra_render::Effects::NONE,
                lighting,
                outlines,
                ui: None,
                time: 0.0,
                wind: [0.0, 0.0],
                speed: integra_render::Speed::NONE,
                engulf: integra_render::Engulf::NONE,
                slow: integra_render::Slow::NONE,
                impacts: [integra_render::ImpactPulse::NONE; 2],
                edge: integra_render::EdgePulse::NONE,
                weather: integra_render::Weather::NONE,
                lens: integra_render::Lens::PLAY,
                clearing: integra_render::Clearing::NONE,
                tags: integra_render::Tags::NONE,
                handover: integra_render::Handover::NONE,
            };
            let pixels = renderer.render_image(&frame).map_err(|e| e.to_string())?;
            let panel_row = (panel_w * 4) as usize;
            for y in 0..panel_h as usize {
                let dst = (row as usize * panel_h as usize + y) * sheet_row + column as usize * panel_row;
                sheet[dst..dst + panel_row].copy_from_slice(&pixels[y * panel_row..(y + 1) * panel_row]);
            }
        }
    }
    let render_ms = start.elapsed().as_secs_f64() * 1000.0;

    let out = out.unwrap_or_else(|| recipe.with_extension("turnaround.png"));
    write_png(&out, panel_w * columns, panel_h * rows, &sheet)?;
    let regions = regions::Sheet {
        regions: 1,
        image: out.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        size: [panel_w * columns, panel_h * rows],
        cells,
    };
    let regions_file = regions.write(&out)?;
    let mut value = report(recipe, baked, bake_ms);
    value["out"] = json!(out.display().to_string());
    value["pose"] = json!(choice.name);
    value["action"] = json!(choice.action);
    value["actions"] = json!(names);
    value["phases"] = if choice.action.is_some() {
        json!(phases)
    } else {
        json!(phases.iter().map(|p| p.rem_euclid(1.0)).collect::<Vec<_>>())
    };
    value["views"] = json!(views.iter().map(|v| v.0).collect::<Vec<_>>());
    value["frame"] = json!(match (&context.shot.focus, context.shot.fit) {
        (Some(region), _) => json!({ "focus": region }),
        (None, Fit::Fixed) => json!("fixed"),
        (None, Fit::Fit) => json!({ "fit": framing_report }),
    });
    value["regions"] = json!({ "file": regions_file.display().to_string(), "cells": regions.cells });
    value["adapter"] = json!(renderer.adapter_name());
    value["tier"] = json!(format!("{:?}", renderer.tier()));
    value["render_ms"] = json!((render_ms * 10.0).round() / 10.0);
    if baked.cloth.is_some() {
        value["cloth_settle"] = json!({ "seconds": choice.settle, "ms": (settle_ms * 10.0).round() / 10.0 });
    }
    Ok(value)
}

pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())
}

/// `integra model import-bvh`: every clip of a manifest, converted and reported.
pub fn import_bvh(manifest: &Path, bvh_dir: &Path, only: &[String], dry_run: bool) -> Result<Value, String> {
    use integra_model::anim::{Bvh, humanoid::MOTIONBUILDER_NAMES, import};
    let text = std::fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let manifest_data: import::Manifest =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let mut joints: Vec<(String, String)> =
        MOTIONBUILDER_NAMES.iter().map(|(c, s)| (c.to_string(), s.to_string())).collect();
    for (canonical, source) in &manifest_data.joints {
        match joints.iter_mut().find(|(c, _)| c == canonical) {
            Some(entry) => entry.1 = source.clone(),
            None => return Err(format!("{}: `{canonical}` is not a humanoid bone", manifest.display())),
        }
    }
    let out_dir = manifest.parent().unwrap_or(Path::new("."));
    let mut reports = Vec::new();
    for spec in manifest_data.clips.iter().filter(|c| only.is_empty() || only.contains(&c.name)) {
        let path = bvh_dir.join(&spec.bvh);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bvh = Bvh::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let (clip, report) = match import::import(&bvh, spec, &joints, manifest_data.fps) {
            Ok(done) => done,
            Err(error) => {
                reports.push(json!({ "name": spec.name, "error": error }));
                continue;
            }
        };
        let mut value = serde_json::to_value(&report).map_err(|e| e.to_string())?;
        if !dry_run {
            let out = out_dir.join(format!("{}.json", spec.name));
            let json = clip.to_json();
            std::fs::write(&out, &json).map_err(|e| format!("{}: {e}", out.display()))?;
            value["out"] = json!(out.display().to_string());
            value["bytes"] = json!(json.len());
        }
        reports.push(value);
    }
    Ok(json!({ "clips": reports }))
}

/// What `integra model scene` renders: the game's level (its static geometry, `Presenter::scenery`)
/// and a crowd of characters seen from a third-person camera, optionally timed over many frames.
pub struct SceneChoice {
    pub recipes: Vec<PathBuf>,
    /// Seed of the world whose level is drawn.
    pub seed: u64,
    pub count: usize,
    pub width: u32,
    pub height: u32,
    pub resolution: f32,
    pub frames: u32,
    pub style: Option<PathBuf>,
    pub outlines: bool,
    /// Renderer features to turn off: shadows, ao, bloom, msaa.
    pub disable: Vec<String>,
    /// Seconds of each character's motion to simulate its cloth over (0: cloth skinned).
    pub settle: f32,
    /// Camera position and the point it looks at; the default is a third-person view of the crowd.
    pub eye: Option<[f32; 3]>,
    pub target: Option<[f32; 3]>,
}

pub fn scene<P: Presenter>(choice: SceneChoice, out: Option<PathBuf>) -> Result<Value, String> {
    let world = Partition::<P::Game>::new(choice.seed);
    let mut baked = Vec::new();
    for recipe in &choice.recipes {
        let absolute = std::path::absolute(recipe).map_err(|e| format!("{}: {e}", recipe.display()))?;
        let path = absolute.to_string_lossy().replace('\\', "/");
        let mut model = integra_model::load(&path, &Disk).map_err(|e| e.to_string())?;
        model.resolution = model.resolution.max(choice.resolution);
        baked.push(integra_model::bake(&model)?);
    }
    if baked.is_empty() {
        return Err("no recipes".into());
    }
    let moveset = moveset(&choice.style)?;
    let mut settings = integra_render::Settings::default();
    for feature in &choice.disable {
        match feature.as_str() {
            "shadows" => settings.shadows = false,
            "ao" => settings.ambient_occlusion = false,
            "bloom" => settings.bloom = false,
            "msaa" => settings.msaa = false,
            other => return Err(format!("unknown feature `{other}` (shadows, ao, bloom, msaa)")),
        }
    }
    let mut renderer =
        pollster::block_on(Renderer::headless(choice.width, choice.height, settings)).map_err(|e| e.to_string())?;
    let ids: Vec<_> = baked.iter().map(|b| renderer.upload_model(b)).collect();
    let boxes: Vec<Instance> = P::scenery(world.world())
        .iter()
        .map(|b| {
            Instance::new(b.bounds.center().into_array(), b.bounds.half_extents().into_array(), b.color)
                .with_roughness(b.roughness)
                .with_pattern(b.pattern, b.scale)
                .with_wear(b.wear)
        })
        .collect();

    // Characters on a loose grid in front of the camera, alternating idle, walk and run poses.
    let mut instances = Vec::new();
    let masks: Vec<Vec<u16>> = baked.iter().map(regions::masks).collect();
    // Per character: its posed vertices (model space) and placement, for the regions file.
    let mut placed = Vec::new();
    for i in 0..choice.count {
        let which = i % baked.len();
        let b = &baked[which];
        let (row, col) = (i / 4, (i % 4) as f32);
        let x = (col - 1.5) * 1.7 + if row % 2 == 1 { 0.6 } else { 0.0 };
        let z = [5.2, 3.4, -2.4, -4.4][row % 4] - (row / 4) as f32 * 4.0;
        let cycles = &moveset.style.cycles;
        let walk = cycles.first().map_or(1.4, |c| c.speed);
        let run = cycles.last().map_or(4.0, |c| c.speed);
        let speed = [0.0, walk, run, 0.0][i % 4];
        let rig = Rig::bind(&b.skeleton);
        let mut gait = gait_for(&rig, &moveset, "idle", (i as f32 * 0.37).rem_euclid(1.0), Some(speed))?;
        let yaw = (i as f32 * 1.3).sin() * 0.9;
        let turn = Quat::from_axis_angle(V3::Y, yaw);
        let place = Rigid::new(turn, V3::new(x, 0.0, z));
        // Cloth: the last `settle` seconds of its motion, travelling up to where it stands.
        let mut pose = gait.pose(&rig, &moveset);
        let mut cloth = None;
        if let Some(c) = b.cloth.as_ref().filter(|c| !c.is_empty() && choice.settle > 0.0) {
            let dt = 1.0 / 60.0;
            let frames = (choice.settle / dt).round() as usize;
            let mut state = ClothState::new(c);
            let motion = Motion { speed, grounded: true, ..Motion::default() };
            for f in 0..frames {
                gait.update(dt, motion, &rig, &moveset);
                pose = gait.pose(&rig, &moveset);
                let back = (frames - 1 - f) as f32 * dt * speed;
                let at = Rigid::new(turn, place.translation - turn.rotate(V3::Z) * back);
                state.step(c, &skinning(&pose, b), &at, dt, V3::ZERO);
            }
            let mut out = Vec::new();
            state.write(c, &b.vertices, &mut out);
            cloth = Some(out);
        }
        placed.push((which, regions::posed(b, &pose, cloth.as_deref()), place));
        let bones = skinning(&pose, b);
        let transform = place.to_cols();
        instances.push(ModelInstance {
            model: ids[which],
            transform,
            bones: Shared::from(bones),
            tints: Tints::NONE,
            cloth: cloth.map_or(Shared::EMPTY, Shared::from),
            flash: ModelInstance::NO_FLASH,
            dissolve: ModelInstance::SOLID,
        });
    }
    let mut camera = Camera {
        eye: choice.eye.unwrap_or([0.6, 2.1, 9.8]),
        target: choice.target.unwrap_or([0.0, 1.05, 0.0]),
        fov_y: 60f32.to_radians(),
        near: 0.1,
        far: 400.0,
        up: Camera::UP,
    };
    let mut lighting = Lighting::default();
    let mut warnings = Vec::new();
    let mut backdrop_report = Value::Null;
    let mut batches = Vec::new();
    if let Some(backdrop) = P::backdrop(world.world()) {
        let drawn = draw_backdrop(&mut renderer, &backdrop, &mut camera, &mut lighting, &mut warnings)?;
        batches = drawn.0;
        backdrop_report = drawn.1;
    }
    let meshes: Vec<MeshBatch> =
        batches.iter().map(|(mesh, instances)| MeshBatch::Transient { mesh: *mesh, instances }).collect();
    let frame = Frame {
        vfx: integra_render::Vfx::NONE,
        camera,
        meshes: &meshes,
        blades: integra_render::Blades::NONE,
        boxes: &boxes,
        box_sets: &[],
        spheres: &[],
        models: &instances,
        particles: &[],
        guides: integra_render::Guides::NONE,
        effects: integra_render::Effects::NONE,
        lighting,
        outlines: choice.outlines,
        ui: None,
        time: 0.0,
        wind: [0.0, 0.0],
        speed: integra_render::Speed::NONE,
        engulf: integra_render::Engulf::NONE,
        slow: integra_render::Slow::NONE,
        impacts: [integra_render::ImpactPulse::NONE; 2],
        edge: integra_render::EdgePulse::NONE,
        weather: integra_render::Weather::NONE,
        lens: integra_render::Lens::PLAY,
        clearing: integra_render::Clearing::NONE,
        tags: integra_render::Tags::NONE,
        handover: integra_render::Handover::NONE,
    };

    let start = Instant::now();
    let pixels = renderer.render_image(&frame).map_err(|e| e.to_string())?;
    let first_ms = start.elapsed().as_secs_f64() * 1000.0;
    let out = out.unwrap_or_else(|| PathBuf::from("scene.png"));
    let (width, height) = renderer.size();
    write_png(&out, width, height, &pixels)?;
    // One cell per character: the whole image, its regions where that character is.
    let lens = regions::Lens::new(&frame.camera, width, height);
    let cells = placed
        .iter()
        .enumerate()
        .map(|(i, (which, points, place))| regions::Cell {
            name: format!("character/{i}"),
            view: choice.recipes[*which].file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            frame: None,
            phase: None,
            action: None,
            rect: [0, 0, width, height],
            camera: (&frame.camera).into(),
            regions: regions::project(points, &masks[*which], place, &lens, [0, 0, width, height]),
        })
        .collect();
    let sheet = regions::Sheet {
        regions: 1,
        image: out.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        size: [width, height],
        cells,
    };
    let regions_file = sheet.write(&out)?;

    // Real-time frames (one sample, as on a screen), each waited for: the time includes the CPU
    // side (culling, uniforms, submission) and the GPU.
    let mut times = Vec::new();
    for _ in 0..choice.frames {
        let start = Instant::now();
        renderer.draw(&frame).map_err(|e| e.to_string())?;
        renderer.finish().map_err(|e| e.to_string())?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    // Throughput: frames submitted back to back (as a browser pipelines them), waited for once.
    let throughput = (choice.frames > 0)
        .then(|| {
            let start = Instant::now();
            for _ in 0..choice.frames {
                renderer.draw(&frame).map_err(|e| e.to_string())?;
            }
            renderer.finish().map_err(|e| e.to_string())?;
            Ok::<f64, String>(start.elapsed().as_secs_f64() * 1000.0 / choice.frames as f64)
        })
        .transpose()?;
    times.sort_by(f64::total_cmp);
    let triangles: usize =
        instances.iter().map(|m| baked[ids.iter().position(|i| *i == m.model).unwrap_or(0)].report.triangles).sum();
    let round = |v: f64| (v * 100.0).round() / 100.0;
    Ok(json!({
        "out": out.display().to_string(),
        "regions": regions_file.display().to_string(),
        "adapter": renderer.adapter_name(),
        "tier": format!("{:?}", renderer.tier()),
        "size": [renderer.size().0, renderer.size().1],
        "characters": choice.count,
        "settings": format!("{:?}", renderer.settings()),
        "character_triangles": triangles,
        "backdrop": backdrop_report,
        "warnings": warnings,
        "first_frame_ms": round(first_ms),
        "frames": times.len(),
        "pipelined_frame_ms": throughput.map(round),
        "frame_ms": if times.is_empty() { Value::Null } else { json!({
            "mean": round(times.iter().sum::<f64>() / times.len() as f64),
            "median": round(times[times.len() / 2]),
            "p95": round(times[(times.len() * 95 / 100).min(times.len() - 1)]),
        }) },
    }))
}

/// `integra model cloth`: how long simulating a recipe's cloth takes, per character and for a
/// crowd, over a motion (natively; the browser runs the same code compiled to WebAssembly).
pub fn cloth_bench(
    recipe: &Path,
    style: &Option<PathBuf>,
    pose: &str,
    characters: usize,
    seconds: f32,
) -> Result<Value, String> {
    let (baked, bake_ms) = bake(recipe)?;
    let Some(cloth) = baked.cloth.as_ref().filter(|c| !c.is_empty()) else {
        return Err(format!("{}: no cloth", recipe.display()));
    };
    let moveset = moveset(style)?;
    let rig = Rig::bind(&baked.skeleton);
    let speed = ground_speed(&moveset, pose, None);
    let dt = 1.0 / 60.0;
    let frames = (seconds / dt).round().max(1.0) as usize;
    // Every character at another phase, the same motion: a crowd's worth of work.
    let mut crowd: Vec<(Gait, ClothState, Rigid)> = (0..characters.max(1))
        .map(|i| {
            let gait = gait_for(&rig, &moveset, pose, i as f32 / characters.max(1) as f32, None)?;
            Ok((gait, ClothState::new(cloth), Rigid::new(Quat::IDENTITY, V3::new(i as f32 * 2.0, 0.0, 0.0))))
        })
        .collect::<Result<_, String>>()?;
    let motion = Motion { speed, grounded: true, ..Motion::default() };
    let (mut step_times, mut write_times, mut frame_times) = (Vec::new(), Vec::new(), Vec::new());
    let mut out = Vec::new();
    let mut substeps = 0;
    for _ in 0..frames {
        let frame_start = Instant::now();
        for (gait, state, at) in &mut crowd {
            gait.update(dt, motion, &rig, &moveset);
            let bones = skinning(&gait.pose(&rig, &moveset), &baked);
            at.translation += V3::new(0.0, 0.0, speed * dt);
            let start = Instant::now();
            let before = state.stats.substeps;
            state.step(cloth, &bones, at, dt, V3::new(1.0, 0.0, 0.0));
            substeps += state.stats.substeps - before;
            step_times.push(start.elapsed().as_secs_f64() * 1e6);
            let start = Instant::now();
            state.write(cloth, &baked.vertices, &mut out);
            write_times.push(start.elapsed().as_secs_f64() * 1e6);
        }
        frame_times.push(frame_start.elapsed().as_secs_f64() * 1000.0);
    }
    let stats = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let round = |x: f64| (x * 100.0).round() / 100.0;
        json!({ "mean": round(v.iter().sum::<f64>() / v.len().max(1) as f64), "median": round(v[v.len() / 2]),
                "p95": round(v[(v.len() * 95 / 100).min(v.len() - 1)]) })
    };
    let mut value = report(recipe, &baked, bake_ms);
    value["bench"] = json!({
        "pose": pose,
        "characters": crowd.len(),
        "frames": frames,
        "substeps_per_frame": substeps as f64 / (frames * crowd.len()) as f64,
        "step_us_per_character": stats(step_times),
        "write_us_per_character": stats(write_times),
        "frame_ms_all_characters_with_animation": stats(frame_times),
        "bytes_uploaded_per_character": cloth.render.len() * std::mem::size_of::<Vertex>(),
    });
    Ok(value)
}

/// Generate a world's backdrop and upload it as the game's clients draw it (props from the far
/// detail on, up to its range; no ground cover), widening the camera's reach to all of it and
/// lighting the air as it asks. Returns what to draw and a report (counts, timings).
fn draw_backdrop(
    renderer: &mut Renderer,
    backdrop: &Backdrop,
    camera: &mut Camera,
    lighting: &mut Lighting,
    warnings: &mut Vec<String>,
) -> Result<(crate::terrain::Batches, Value), String> {
    let start = Instant::now();
    let generated = integra_terrain::backdrop::generate(backdrop).map_err(|e| format!("backdrop: {e}"))?;
    let terrain = &generated.terrain;
    let generate_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let offset = backdrop.offset.into_array();
    let placement =
        crate::terrain::Placement { offset, finest: integra_props::Detail::Far, prop_range: backdrop.prop_range };
    let models = crate::terrain::Models::Files(backdrop.files);
    let batches = crate::terrain::upload_terrain(
        renderer,
        &terrain.land,
        &terrain.props,
        models,
        camera.eye,
        &placement,
        None,
        &mut Value::Null,
        warnings,
    );
    let upload_ms = start.elapsed().as_secs_f64() * 1000.0;
    camera.far = camera.far.max(crate::terrain::reach(&terrain.land, offset, camera.eye));
    if let Some(haze) = backdrop.haze {
        lighting.fog.haze = haze;
    }
    if let Some(height) = backdrop.mist_height {
        lighting.fog.height = height;
    }
    let instances: usize = batches.iter().map(|(_, i)| i.len()).sum();
    let round = |v: f64| (v * 10.0).round() / 10.0;
    let frame = terrain.land.frame();
    Ok((
        batches,
        json!({
            "name": generated.name,
            "seed": backdrop.seed,
            "samples": [frame.nx, frame.nz],
            "props": terrain.props.items.len(),
            "instances_drawn": instances,
            "generate_ms": round(generate_ms),
            "upload_ms": round(upload_ms),
            "far": camera.far,
        }),
    ))
}

/// `pose`'s skinning for `baked` (`Pose::skinning_into`, for a one-off pose), its slung
/// gear pushed out of the body (`sling::settle`).
/// A figure as an effect's preview stands it (`integra vfx preview`: the body an effect spawns on):
/// `recipe` baked and standing in its idle (`style`'s, else the default moveset's), and its skinning.
pub(crate) fn standing(recipe: &Path, style: Option<PathBuf>) -> Result<(Baked, Vec<Rigid>), String> {
    let (baked, _) = bake(recipe)?;
    let choice = PoseChoice {
        action: None,
        actions: None,
        name: "idle".into(),
        phase: 0.25,
        style,
        speed: None,
        frames: 1,
        views: Vec::new(),
        portrait: None,
        settle: 0.0,
    };
    let (pose, _, _) = settled(&baked, &choice, choice.phase)?;
    let bones = skinning(&pose, &baked);
    Ok((baked, bones))
}

fn skinning(pose: &Pose, baked: &Baked) -> Vec<Rigid> {
    let (mut joints, mut bones) = (Vec::new(), Vec::new());
    pose.skinning_into(&baked.skeleton, &mut joints, &mut bones);
    integra_model::sling::settle(&baked.slings, &baked.skeleton, &mut joints, &mut bones);
    bones
}
