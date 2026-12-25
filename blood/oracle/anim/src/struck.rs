//! What bodies do beyond their clips: struck, thrown, felled, swaying, set on uneven ground; the game's
//! actions over a gait; and what the critic makes of every motion of the game.
use crate::figures::{Data, person};
use crate::{DATA, Hashed, line, vector};
use integra_math::hash::{Fnv64, fnv64};
use integra_math::random::Rng;
use integra_model::anim::humanoid::{self, BONE_COUNT};
use integra_model::anim::posture::Posture;
use integra_model::anim::procedural::{Procedural, ProceduralSpec, Surround};
use integra_model::anim::ragdoll::{Around, FollowSpec, Ragdoll, RagdollSpec, Start, Tie, Wall};
use integra_model::anim::react::{ChainReact, ChainReactSpec, ChainReaction, ReactSpec, Reaction};
use integra_model::anim::rig::Rig;
use integra_model::anim::action::Weighted;
use integra_model::anim::{accent, bend, critic, secondary, tumble, whip};
use integra_model::anim::{ActionLayer, ActionSet, Air, Body, Clip, ClipFile, Fit, KeyframeFile, Lie, Sample, Track, Tumble};
use integra_model::math::{Quat, Rigid, V3};
use integra_model::pose::Pose;
use integra_model::recipe::{Bone, Files, Skeleton};
use serde::Deserialize;
use std::collections::BTreeMap;

fn read(path: &str) -> String { std::fs::read_to_string(format!("{DATA}{path}")).unwrap() }
pub fn json(path: &str) -> serde_json::Value { serde_json::from_str(&read(path)).unwrap() }

/// The bodies ragdolls are hashed on: each creature's model, its file, and its ragdoll.
const CREATURES: [(&str, &str, &str); 5] = [
    ("alpha-wolf", "wolf.json", "quadruped"), ("crag-ape", "ape.json", "ape"), ("frog", "frog.json", "frog"),
    ("nue", "nue.json", "nue"), ("rope-serpent", "serpent.json", "serpent"),
];

/// `skeletons.txt`: every creature's skeleton, a bone a line (`body bone parent x y z`).
pub fn skeletons() {
    struct Models;
    impl Files for Models {
        fn read(&self, path: &str) -> Option<String> { self.read_bytes(path).and_then(|b| String::from_utf8(b).ok()) }
        fn read_bytes(&self, path: &str) -> Option<Vec<u8>> { ["monsters/", ""].iter().find_map(|f| std::fs::read(format!("{DATA}{f}{path}")).ok()) }
    }
    let mut bodies = CREATURES.map(|(model, ..)| (model, integra_model::recipe::load(&format!("models/{model}.json"), &Models).unwrap().skeleton)).to_vec();
    // Its elbows and knees a little bent, as every body's are at rest.
    let mut adult = person(0.2);
    for b in &mut adult.bones {
        let over = |names: [&str; 3]| names.iter().any(|n| b.name.starts_with(n));
        b.at.z += if over(["hand", "thumb", "fingers"]) { 0.06 } else if over(["foot", "toe", "-"]) { -0.05 } else { 0.0 };
    }
    bodies.push(("person", adult));
    for (model, skeleton) in bodies {
        for b in &skeleton.bones {
            println!("{model} {} {} {} {} {}", b.name, b.parent.map_or(-1, |p| p as i64), b.at.x, b.at.y, b.at.z);
        }
    }
}

pub fn skeleton(model: &str) -> Skeleton {
    let bones = include_str!("../skeletons.txt")
        .lines()
        .map(|l| l.split(' ').collect::<Vec<_>>())
        .filter(|w| w[0] == model)
        .map(|w| Bone {
            name: w[1].into(),
            parent: w[2].parse().ok(),
            at: V3::new(w[3].parse().unwrap(), w[4].parse().unwrap(), w[5].parse().unwrap()),
        })
        .collect();
    Skeleton { bones }
}

pub fn rig_of(file: &serde_json::Value, skeleton: &Skeleton) -> Rig {
    let text = match &file["rig"] {
        serde_json::Value::String(path) => read(&format!("creatures/{path}")),
        rig => rig.to_string(),
    };
    Rig::parse(&text, skeleton).unwrap()
}

pub fn write_pose(h: &mut Fnv64, pose: &Pose) {
    pose.rotations.iter().for_each(|q| h.q(*q));
    h.v(pose.root_offset);
}

pub fn critiques(kind: &str) {
    let body = Body::standard();
    for folder in ["characters/actions", "characters/motion", "emotes/clips", "cutscenes"] {
        let mut h = Fnv64::default();
        let mut names: Vec<_> = std::fs::read_dir(format!("{DATA}{folder}")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        for name in names.iter().filter(|n| n.ends_with(".json")) {
            let text = read(&format!("{folder}/{name}"));
            let clip = match KeyframeFile::parse(&text) {
                Ok(keyed) => keyed.clip().unwrap(),
                Err(_) if serde_json::from_str::<ClipFile>(&text).is_ok() => Clip::parse(&text).unwrap(),
                Err(_) => continue,
            };
            let c = critic::critique(&Track::of(&clip), &body);
            let m = &c.measures;
            for x in [m.unison, m.sequence_ms, m.contact_speed] { h.f(x.unwrap_or(-1.0)) }
            for x in [
                c.seconds, m.stops, m.corners, m.hand_speed, m.hand_speed_at, m.frozen_s, m.slide_cm_s, m.slide_worst_cm_s, m.sink_cm,
                m.off_balance_cm, m.flight_cm, m.spin_drift, m.limit_deg, c.score,
            ] { h.f(x) }
            for f in &c.findings {
                h.f(f.at);
                h.f(f.severity);
                h.write_u64(fnv64(format!("{}: {}", f.kind, f.what).as_bytes()));
            }
        }
        line(kind, folder, h);
    }
}

/// The game's actions played, held, fitted, re-timed and cut at random over an idle body.
pub fn actions(kind: &str) {
    let set = ActionSet::load("characters/actions.json", &Data).unwrap();
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(51);
    let mut layer = ActionLayer::default();
    let (mut s, mut scratch) = (Sample::default(), Weighted::default());
    for i in 0..12_000 {
        let any = (r.unit() * set.actions.len() as f32) as usize;
        let fit = Fit {
            from: r.range(-0.1, 0.4), hold: (r.unit() < 0.5).then(|| r.range(0.0, 0.5)), mark: r.range(0.0, 0.8), at: r.range(0.0, 1.5),
            end: r.range(0.0, 2.5),
        };
        let playing = layer.active().unwrap_or(any);
        match i % 40 {
            3 => h.write_u64(layer.play(any, &set) as u64),
            11 | 14 => h.write_u64(layer.play_fitted(any, &set, fit) as u64),
            19 => h.write_u64(layer.refit(playing, fit) as u64),
            27 if r.unit() < 0.5 => h.write_u64(layer.cut(playing, &set) as u64),
            33 => layer.hold((r.unit() < 0.7).then_some(any), &set),
            _ => {}
        }
        layer.update(r.range(0.0, 0.05), r.range(0.0, 2.0), r.range(-0.2, 1.2), &set, |e| h.write_u64(fnv64(e.as_bytes())));
        s.rotations.iter_mut().for_each(|q| *q = Quat::IDENTITY);
        s.rotations[i % 25] = Quat::from_scaled_axis(vector(r));
        (s.root, s.contact) = (vector(r) * 0.1, [r.unit(), 1.0]);
        layer.apply(&set, &mut s, &mut scratch);
        s.rotations.iter().for_each(|q| h.q(*q));
        h.v(s.root);
        s.contact.iter().for_each(|c| h.f(*c));
        layer.weights(&set).iter().for_each(|w| h.f(*w));
        h.f(layer.playing().map_or(-1.0, |p| p.1));
        h.write_u64(layer.held().map_or(0, |id| id as u64 + 1));
    }
    line(kind, "actions", h);
}

pub fn tumbles(kind: &str) {
    let spec: tumble::TumbleSpec = serde_json::from_value(json("characters/thrown.json")["tumble"].clone()).unwrap();
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(52);
    for _ in 0..600 {
        let mut t = Tumble::default();
        let (mut height, mut rise) = (r.range(0.0, 3.0), r.range(-2.0, 9.0));
        let push = vector(r) * 9.0;
        t.launch(push, Lie::of(push).angles(r.unit() < 0.5), r.range(0.3, 4.0), &spec);
        for i in 0..90 {
            let dt = r.range(0.0, 0.05);
            if i % 30 == 17 { t.retarget([r.range(-3.0, 3.0), r.range(-3.0, 3.0)]) }
            if i % 45 == 29 {
                rise = r.range(0.0, 6.0);
                t.launch(vector(r) * 8.0, t.angles(), 1.0, &spec);
            }
            t.update(dt, Air { height, vertical: rise, gravity: 9.8 }, &spec);
            (height, rise) = (height + rise * dt, rise - 9.8 * dt);
            h.q(t.rotation());
            t.angles().iter().chain(&t.spin()).for_each(|x| h.f(*x));
            h.f(t.remaining());
            h.write_u64(t.down() as u64);
        }
    }
    line(kind, "thrown", h);
}

/// A person jolted and swaying as it goes: turning, stopping, jumping.
pub fn jolts(kind: &str) {
    let rig = humanoid::Rig::bind(&person(0.2));
    let (specs, sways) = (
        [ReactSpec::default(), serde_json::from_str(r#"{ "frequency": 2.5, "damping": 0.4, "hips": 0.6, "upper_arms": -0.2 }"#).unwrap()],
        [secondary::SecondarySpec::default(), serde_json::from_str(r#"{ "cutoff": 8, "upper_arms": { "lag": 0.01 }, "head": { "max": 0.05 } }"#).unwrap()],
    );
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(53);
    let (mut reaction, mut sway) = (Reaction::default(), secondary::Secondary::default());
    for i in 0..6_000 {
        let (spec, swaying) = (&specs[i / 700 % 2], &sways[i / 900 % 2]);
        let mut pose = Pose { rotations: (0..BONE_COUNT).map(|_| Quat::from_scaled_axis(vector(r) * 0.6)).collect(), root_offset: V3::ZERO };
        if i % 90 == 10 { reaction.hit((vector(r) * 7.0).to_array(), r.range(-0.2, 1.2), spec) }
        let dt = r.range(0.0, 0.05);
        reaction.update(dt, spec);
        reaction.apply(&rig, &mut pose, spec);
        if i % 1100 == 900 { sway.reset() }
        let gait = (i / 60 % 4) as f32;
        sway.update(dt, [r.range(-0.1, 0.1), r.range(-0.2, 0.2) * gait, gait * 2.0], (i / 45 % 3) as f32 * 2.0 - 2.0, swaying);
        sway.apply(&rig, &mut pose, swaying, |b| if b % 7 == 3 { 0.4 } else { 1.0 });
        write_pose(&mut h, &pose);
        h.write_u64(reaction.settled() as u64 * 2 + sway.settled() as u64);
    }
    line(kind, "person", h);
    h = Fnv64::default();
    specs.iter().for_each(|s| h.f(s.settle_time()));
    line(kind, "settle", h);
    for (model, file, _) in CREATURES {
        let (skeleton, file) = (skeleton(model), json(&format!("creatures/{file}")));
        let rig = rig_of(&file, &skeleton);
        let react = ChainReact::bind(&ChainReactSpec::deserialize(&file["react"]).unwrap(), &rig).unwrap();
        let mut h = Fnv64::default();
        let mut reaction = ChainReaction::default();
        for i in 0..1_500 {
            if i % 90 == 10 { reaction.hit((vector(r) * 7.0).to_array(), r.range(-0.2, 1.2), &react) }
            reaction.update(r.range(0.0, 0.05), &react);
            let mut posture = Posture::rest(&rig);
            reaction.apply(&mut posture, &react);
            posture.turns[..rig.turns()].iter().for_each(|q| h.q(*q));
            h.write_u64(reaction.settled() as u64);
        }
        line(kind, model, h);
    }
}

/// Each creature walking about over steps, looking at things.
pub fn touches(kind: &str) {
    for (n, (model, file, _)) in CREATURES.iter().enumerate() {
        let (skeleton, file) = (skeleton(model), json(&format!("creatures/{file}")));
        let rig = rig_of(&file, &skeleton);
        let Ok(spec) = ProceduralSpec::deserialize(&file["procedural"]) else { continue };
        let touching = Procedural::bind(&spec, &rig).unwrap();
        let mut touches = touching.touches();
        let mut h = Fnv64::default();
        let r = &mut Rng::seeded(60 + n as u64);
        let (mut at, mut yaw, mut turn, mut speed) = (V3::ZERO, 0.0f32, 0.0, 0.0);
        let mut target = None;
        for i in 0..2_000 {
            let dt = r.range(0.0, 0.05);
            if i % 40 == 0 { (turn, speed) = (r.range(-3.0, 3.0), r.range(0.0, 9.0)) }
            if i % 150 == 0 { target = (r.unit() < 0.7).then(|| at + vector(r) * 6.0) }
            yaw += turn * dt;
            let velocity = Quat::from_axis_angle(V3::Y, yaw).rotate(V3::Z * speed);
            at += velocity * dt;
            let mut posture = Posture::rest(&rig);
            posture.root += V3::Y * (r.unit() * 0.05);
            posture.lie = if i % 500 > 470 { 0.7 } else { 0.0 };
            let ground = |x: f32, z: f32, top: f32| {
                let step = ((x * 0.7).floor() + (z * 0.4).floor()) * 0.12;
                (step <= top).then_some(step)
            };
            at.y = ground(at.x, at.z, f32::MAX).unwrap();
            let surround = Surround {
                dt, state: ["move", "climb", "idle", "attack", "dead"][i / 90 % 5], snap: i % 700 == 650, at, yaw, grounded: i % 300 < 240,
                ground: &ground, velocity, turn, target,
            };
            let tilt = touching.apply(&rig, &mut touches, &surround, &mut posture);
            h.q(tilt.rotation);
            h.v(tilt.translation);
            posture.turns[..rig.turns()].iter().for_each(|q| h.q(*q));
            posture.reaches[..rig.limbs.len()].iter().for_each(|r| h.v(r.at));
        }
        line(kind, model, h);
    }
}

/// Every figure of `struck.json` struck: whipped, its accents played, its feet stepping after it.
pub fn blows(kind: &str) {
    let file = json("creatures/struck.json");
    let step = bend::StepSpec::deserialize(&file["step"]).unwrap();
    let springs = whip::WhipSpec::deserialize(&file["shock"]["springs"]).unwrap();
    let bodies = CREATURES.map(|(model, _, rig)| (model, rig, skeleton(model))).into_iter().chain([("person", "humanoid", skeleton("person"))]);
    for (n, (name, rig, skeleton)) in bodies.enumerate() {
        let of = &file["rigs"][rig];
        let parts = bend::Parts::bind(&serde_json::from_value(of["parts"].clone()).unwrap(), &skeleton).unwrap();
        let accents: BTreeMap<String, accent::AccentSpec> = Option::deserialize(&of["accents"]).unwrap().unwrap_or_default();
        let accents: Vec<_> = accents.values().map(|a| accent::Accent::bind(a, &parts).unwrap()).collect();
        let mut h = Fnv64::default();
        let r = &mut Rng::seeded(70 + n as u64);
        accents.iter().for_each(|a| h.f(a.seconds(r.range(0.5, 2.0))));
        let (mut whip, mut playing, mut feet) = (whip::Whip::new(&parts), accent::Accents::new(&parts), bend::Feet::default());
        let (mut bend, mut bent) = (bend::Bend::straight(parts.parts.len()), bend::Bent::default());
        for i in 0..2_500 {
            let dt = r.range(0.0, 0.04);
            let t = i as f32 * 0.05;
            let mut pose = Pose::rest(&skeleton);
            for (b, q) in pose.rotations.iter_mut().enumerate() { *q = Quat::from_scaled_axis(V3::new((t + b as f32).sin() * 0.15, 0.0, 0.05)) }
            pose.root_offset = V3::Y * (0.02 * t.cos());
            parts.joints(&pose, &mut bent.animated);
            if i % 70 == 5 {
                let power = r.range(0.2, 2.0);
                let shock = whip::Shock { at: vector(r) + V3::Y, way: vector(r).normalize(), power, shove: power * r.unit(), low: r.unit() };
                whip.hit(&shock, &parts, &bent.animated, &springs);
            }
            if i % 110 == 40 && !accents.is_empty() {
                let strike = accent::Strike { way: vector(r), strength: r.range(0.3, 1.5), carry: r.unit(), hold: r.range(0.5, 2.0), mirror: r.unit() < 0.5 };
                playing.play((r.unit() * accents.len() as f32) as usize, strike);
            }
            if i % 900 == 880 { (whip.rest(), playing.rest()).0 }
            whip.update(dt, V3::X * ((i / 200 % 3) as f32 * 3.0), &parts, &bent.animated, &springs);
            playing.update(dt, (i % 300 > 200).then_some(1), &accents, &parts, &bent.animated);
            bend.clear();
            whip.bend(&mut bend);
            playing.add(&mut bend);
            feet.update(dt, bend.shift, whip.velocity() + playing.velocity(), i % 400 < 330, &parts, &bent.animated, &step);
            parts.lay(&bend, &feet, &mut pose, &mut bent);
            if i % 2 == 0 { parts.over_ground(&mut pose, &mut bent) }
            write_pose(&mut h, &pose);
            bent.joints.iter().for_each(|j| h.v(j.translation));
            (0..parts.legs.len()).for_each(|leg| h.v(feet.off(leg)));
            h.f(playing.since().unwrap_or(-1.0));
            h.write_u64(whip.settled() as u64 * 4 + playing.settled() as u64 * 2 + feet.settled() as u64);
        }
        line(kind, name, h);
    }
}

pub fn wall(r: &mut Rng) -> Wall {
    let (x, z, turn) = (r.range(-3.0, 3.0), r.range(-3.0, 3.0), r.range(-3.0, 3.0));
    let (s, c) = turn.sin_cos();
    let planes = [[c, 0.0, -s], [-c, 0.0, s], [s, 0.0, c], [-s, 0.0, -c], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
    let along = |n: [f32; 3], by: f32| (n, n[0] * x + n[2] * z + by);
    Wall::new(planes.into_iter().zip([0.2, 0.2, 1.5, 1.5, 2.0, 0.0]).map(|(n, by)| along(n, by)))
}

/// Every bone of `skeleton` turned a little at random.
pub fn moved(skeleton: &Skeleton, r: &mut Rng) -> Vec<Rigid> {
    let mut pose = Pose::rest(skeleton);
    pose.rotations.iter_mut().for_each(|q| *q = Quat::from_scaled_axis(vector(r) * 0.2));
    pose.bone_transforms(skeleton)
}

/// Each body of the game's felled and thrown about among walls, over steps, tied and not; then struck and
/// staying on its feet.
pub fn ragdolls(kind: &str) {
    let file = json("creatures/ragdolls.json");
    let bodies = CREATURES.map(|(model, _, rig)| (model, rig, skeleton(model))).into_iter().chain([("person", "humanoid", skeleton("person"))]);
    for (n, (name, rig, skeleton)) in bodies.enumerate() {
        let spec = RagdollSpec::deserialize(&file["ragdolls"][rig]).unwrap();
        let mut doll = Ragdoll::bind(&spec, &skeleton).unwrap();
        let r = &mut Rng::seeded(80 + n as u64);
        let mut pose = Pose::rest(&skeleton);
        let mut h = Fnv64::default();
        for run in 0..6 {
            let (before, joints) = (moved(&skeleton, r), moved(&skeleton, r));
            let placement = Rigid::new(Quat::from_axis_angle(V3::Y, r.range(-3.0, 3.0)), V3::Y * r.range(0.0, 1.0));
            doll.begin(&Start {
                joints: &joints, placement, before: (run % 3 != 0).then_some((&before[..], placement, 1.0 / 30.0)),
                velocity: (run % 2 == 0).then(|| vector(r) * 7.0),
            });
            doll.push(vector(r) + V3::Y, vector(r) * 5.0, r.range(0.0, 0.5), 8.0, run % 2 == 0);
            let walls: Vec<Wall> = (0..run * 2).map(|_| wall(r)).collect();
            let ground = |x: f32, _: f32, top: f32| (run != 4 || x < 1.0).then_some(if run % 2 == 1 && x > 0.4 && top > 0.3 { 0.3 } else { 0.0 });
            let tie = (run >= 3).then(|| Tie { at: vector(r), slack: 0.4, time: 0.3 });
            for i in 0..240 {
                let dt = [1.0 / 60.0, 1.0 / 60.0, 1.0 / 30.0, 1.0 / 144.0, 0.1][i / 40 % 5];
                doll.step(dt, &Around { ground: &ground, walls: &walls, gravity: 9.8, tie });
                doll.pose_into(&placement, &mut pose);
                write_pose(&mut h, &pose);
            }
            h.v(doll.centre());
            h.v(doll.velocity());
            for x in [doll.widest_gap(), doll.deepest(), doll.worst_limit(), doll.fastest(), doll.age()] { h.f(x) }
            h.write_u64(doll.asleep() as u64);
        }
        line(kind, name, h);
        let mut h = Fnv64::default();
        let (joints, first) = (moved(&skeleton, r), moved(&skeleton, r));
        doll.begin(&Start { joints: &first, placement: Rigid::IDENTITY, before: None, velocity: None });
        let bodied: Vec<usize> = spec.bones.keys().filter_map(|b| skeleton.find(b)).collect();
        let (hips, foot) = (bodied[0], bodied[bodied.len() / 2]);
        doll.follow(&FollowSpec::default(), &[(hips, 1.0), (foot, 0.8)]);
        for i in 0..600 {
            let t = i as f32 / 60.0;
            let placement = Rigid::new(Quat::from_axis_angle(V3::Y, 0.3 * t), V3::new(0.4 * t, if i % 200 > 150 { 0.5 } else { 0.0 }, 0.0));
            let joints = if i < 300 { &joints } else { &first };
            doll.aim(joints, &placement, 1.0 / 60.0);
            if i % 120 == 20 {
                let at = placement.apply(joints[foot].translation) + vector(r) * 0.2;
                doll.loosen(at, r.range(0.3, 1.0), r.unit(), 0.3);
                doll.push(at, vector(r) * 3.0, 0.3, 8.0, false);
                doll.stand(foot, vector(r) * 0.1);
            }
            doll.aloft(i % 200 > 150);
            doll.brace(if i % 120 < 26 { 0.0 } else { 1.0 / 60.0 }, 0.5, 1.6, |b| if b % 5 == 4 && i % 120 < 60 { 0.5 } else { 1.0 });
            doll.step(1.0 / 60.0, &Around { ground: &|_, _, _| Some(0.0), walls: &[], gravity: 9.8, tie: None });
            doll.blend_into(&placement, 1.0 / 60.0, &mut pose);
            write_pose(&mut h, &pose);
            let (off, going) = doll.astray(hips);
            (h.v(off), h.v(going)).0;
            (h.f(doll.tone()), h.f(doll.shown())).0;
        }
        line(kind, &format!("{name}-alive"), h);
    }
}
