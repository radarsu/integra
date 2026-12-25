//! Bodies of any few bones, moved at any pace of time: a skeleton of one bone or of parts of a
//! figure, frames of no time, of a hitch and of hours, are posed with finite numbers and unit turns.

use integra_math::random::Rng;
use integra_model::anim::humanoid::{BONES, PARENTS, Rig};
use integra_model::anim::locomotion::{CycleStyle, GaitStyle, Moveset};
use integra_model::anim::ragdoll::{Around, Ragdoll, Start};
use integra_model::anim::react::{ReactSpec, Reaction};
use integra_model::anim::secondary::{Secondary, SecondarySpec};
use integra_model::anim::{Clip, Figure, Going};
use integra_model::math::{Quat, Rigid, V3};
use integra_model::pose::Pose;
use integra_model::recipe::{Bone, Skeleton};

/// Frames' lengths, seconds: none, next to none, a frame, a hitch, a tab left for a day.
const TIMES: [f32; 7] = [0.0, 1e-7, 1.0 / 240.0, 1.0 / 60.0, 0.3, 9.0, 90_000.0];

/// The canonical bones `keep` keeps (each hanging from the nearest kept above it), about where a
/// body has them.
fn skeleton(keep: impl Fn(&str) -> bool) -> Skeleton {
    let mut kept: Vec<Option<usize>> = Vec::new();
    let mut bones = Vec::new();
    for (i, name) in BONES.iter().enumerate() {
        let mut parent = PARENTS[i];
        while parent.is_some_and(|p| kept[p].is_none()) {
            parent = PARENTS[parent.unwrap()];
        }
        kept.push(keep(name).then_some(bones.len()));
        if keep(name) {
            let side = if name.ends_with(".r") { -1.0 } else { 1.0 };
            let at = match name.trim_end_matches(".l").trim_end_matches(".r") {
                "hips" => [0.0, 1.0, 0.0],
                "spine" => [0.0, 1.12, 0.0],
                "chest" => [0.0, 1.3, 0.0],
                "neck" => [0.0, 1.5, 0.0],
                "head" => [0.0, 1.6, 0.0],
                "shoulder" => [side * 0.04, 1.45, 0.0],
                "upper_arm" => [side * 0.18, 1.45, 0.0],
                "forearm" => [side * 0.46, 1.45, 0.0],
                "hand" => [side * 0.72, 1.45, 0.0],
                "thigh" => [side * 0.1, 0.95, 0.0],
                "shin" => [side * 0.1, 0.52, 0.0],
                "foot" => [side * 0.1, 0.08, 0.0],
                _ => [side * 0.1, 0.02, 0.12],
            };
            bones.push(Bone { name: name.to_string(), parent: parent.map(|p| kept[p].unwrap()), at: at.into() });
        }
    }
    Skeleton { bones }
}

fn bodies() -> Vec<(&'static str, Skeleton)> {
    let one = |name: &str, at: [f32; 3]| Skeleton { bones: vec![Bone { name: name.into(), parent: None, at: at.into() }] };
    vec![
        ("one bone, a hip", one("hips", [0.0, 1.0, 0.0])),
        ("one bone of its own at the ground", one("stone", [0.0; 3])),
        ("one shin", one("shin.l", [0.1, 0.5, 0.0])),
        ("legs", skeleton(|b| ["hips", "thigh", "shin", "foot", "toe"].iter().any(|k| b.starts_with(k)))),
        ("no legs", skeleton(|b| !["thigh", "shin", "foot", "toe"].iter().any(|k| b.starts_with(k)))),
        ("one leg", skeleton(|b| !b.ends_with(".r"))),
        ("no feet", skeleton(|b| !["foot", "toe"].iter().any(|k| b.starts_with(k)))),
        ("whole", skeleton(|_| true)),
    ]
}

fn sound(what: &str, pose: &Pose) {
    for (b, q) in pose.rotations.iter().enumerate() {
        assert!((q.dot(*q) - 1.0).abs() < 1e-3, "{what}: bone {b} turned {q:?}");
    }
    let r = pose.root_offset;
    assert!(r.dot(r).is_finite() && r.length() < 50.0, "{what}: its root at {r:?}");
}

#[test]
fn a_figure_of_any_bones_walks_at_any_pace_of_time() {
    // Clips of one frame, a jump over as it begins; and no clips.
    let clip = |name: &str| -> Result<Clip, String> {
        let frames = if name == "walk" { 2 } else { 1 };
        let turns = vec![Quat::from_axis_angle(V3::X, 0.3); frames * BONES.len()];
        let mut clip = Clip::new(name, 30.0, name != "jump", 1.2, &BONES, &turns);
        clip.strikes = [Some(0.0), Some(0.5)];
        clip.events = [("takeoff".to_string(), 0.0), ("touchdown".to_string(), 0.0)].into();
        Ok(clip)
    };
    let cycle = |clip: &str, speed| CycleStyle { clip: clip.into(), speed, lean: 0.0 };
    let style = GaitStyle {
        idle: Some("idle".into()),
        cycles: vec![cycle("walk", 1.0), cycle("run", 4.0)],
        jump: Some("jump".into()),
        run_jump: Some("jump".into()),
        ..GaitStyle::default()
    };
    let movesets = [
        Moveset::with_clips(style, clip).unwrap(),
        Moveset::with_clips(GaitStyle::default(), clip).unwrap(),
    ];
    let (react, sway) = (ReactSpec::default(), SecondarySpec::default());
    for (name, skeleton) in bodies() {
        let rig = Rig::bind(&skeleton);
        for (m, moveset) in movesets.iter().enumerate() {
            let mut r = Rng::seeded(m as u64 + 1);
            let mut figure = Figure::new(0.0);
            let (mut struck, mut swayed) = (Reaction::default(), Secondary::default());
            let mut pose = Pose { rotations: Vec::new(), root_offset: V3::ZERO };
            let (mut scratch, mut joints) = (Vec::new(), Vec::new());
            for f in 0..600 {
                let dt = TIMES[r.below(TIMES.len() as u32) as usize];
                let fast = if r.below(9) == 0 { 60.0 } else { 6.0 };
                let velocity = [r.range(-fast, fast), r.range(-fast, fast)];
                let going = Going {
                    velocity,
                    vertical_speed: r.range(-30.0, 30.0),
                    grounded: r.below(3) > 0,
                    height: r.range(-2.0, 2.0),
                    look: [r.range(-3.0, 3.0), r.range(-2.0, 2.0)],
                    strafe: r.below(2) == 0,
                };
                let target = (r.below(4) > 0).then(|| r.range(-9.0, 9.0));
                let turn = figure.turn(dt, target, &moveset.style, 1.0);
                figure.advance(dt, &going, turn, &rig, moveset);
                if r.below(20) == 0 {
                    struck.hit([r.range(-9.0, 9.0), 2.0, r.range(-9.0, 9.0)], r.unit(), &react);
                }
                struck.update(dt, &react);
                swayed.update(dt, [velocity[0], going.vertical_speed, velocity[1]], turn, &sway);
                let slope = r.range(-1.0, 1.0);
                figure.pose_into(&rig, moveset, None, &|x, z| (x + z) * slope, 0.4, &mut pose, &mut scratch, &mut joints);
                struck.apply(&rig, &mut pose, &react);
                swayed.apply(&rig, &mut pose, &sway, |_| 0.0);
                sound(&format!("{name}, moveset {m}, frame {f} of {dt} s"), &pose);
            }
        }
    }
}

#[test]
fn a_ragdoll_of_any_bones_falls_at_any_pace_of_time() {
    let specs = [
        r#"{ "bones": { "hips?": { "radius": 0.1 }, "stone?": { "radius": 0.2 }, "shin.l?": { "radius": 0.05, "hinge": [-5, 110] },
             "thigh.l?": { "radius": 0.06 }, "chest?": { "radius": 0.15, "cone": 20 }, "head?": { "radius": 0.09 },
             "upper_arm.l?": { "radius": 0.04 }, "forearm.l?": { "radius": 0.04, "hinge": [0, 140] } } }"#,
        // Next to no size and weight, no room to turn.
        r#"{ "bones": { "hips?": { "radius": 1e-4 }, "stone?": { "radius": 1e-4 }, "shin.l?": { "radius": 1e-3, "hinge": [0, 0] },
             "chest?": { "radius": 0.001, "cone": 0, "twist": [0, 0] }, "head?": { "radius": 1e-4 } } }"#,
    ];
    // One of no size at all is refused (it has nothing to turn about).
    let hip = &bodies()[0].1;
    for radius in ["0", "-0.1"] {
        let refused = Ragdoll::parse(&format!(r#"{{ "bones": {{ "hips": {{ "radius": {radius} }} }} }}"#), hip);
        assert_eq!(refused.err().as_deref(), Some("hips: its `radius` must be above 0"));
    }
    for (name, skeleton) in bodies() {
        for (s, spec) in specs.iter().enumerate() {
            let Ok(mut ragdoll) = Ragdoll::parse(spec, &skeleton) else { continue };
            let mut r = Rng::seeded(7);
            let rest = Pose::rest(&skeleton);
            let joints = rest.bone_transforms(&skeleton);
            let before = Rigid::new(Quat::IDENTITY, V3::new(-0.1, 0.0, 0.0));
            for since in [1.0 / 60.0, 0.0] {
                ragdoll.begin(&Start {
                    joints: &joints,
                    placement: Rigid::IDENTITY,
                    before: Some((&joints, before, since)),
                    velocity: None,
                });
                ragdoll.push(V3::new(0.0, 1.0, 0.0), V3::new(300.0, 50.0, 0.0), 0.3, 12.0, false);
                let mut pose = rest.clone();
                let around = Around { ground: &|_, _, _| Some(0.0), walls: &[], gravity: 9.81, tie: None };
                for f in 0..200 {
                    let dt = TIMES[r.below(TIMES.len() as u32) as usize];
                    ragdoll.step(dt, &around);
                    ragdoll.pose_into(&Rigid::IDENTITY, &mut pose);
                    sound(&format!("{name}, ragdoll {s}, frame {f} of {dt} s"), &pose);
                }
            }
        }
    }
}
