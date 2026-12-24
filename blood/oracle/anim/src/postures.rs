//! The game's quadruped over a small beast: its key poses resolved, blended and solved; and a graph
//! driven through its states.
use crate::{DATA, Hashed, line, vector};
use integra_math::hash::Fnv64;
use integra_math::random::Rng;
use integra_model::anim::graph::{Graph, Nodes, Params};
use integra_model::anim::posture::{self, KeyPose, Poses, Posture, Solver};
use integra_model::anim::rig::Rig;
use integra_model::math::V3;
use integra_model::pose::Pose;
use integra_model::recipe::{Bone, Skeleton};

pub fn beast() -> Skeleton {
    let mut bones: Vec<Bone> = Vec::new();
    let mut add = |name: String, parent: &str, at: [f32; 3]| {
        let parent = bones.iter().position(|b| b.name == parent);
        bones.push(Bone { name, parent, at: at.into() });
    };
    add("hips".into(), "", [0.0, 0.74, -0.4]);
    add("spine".into(), "hips", [0.0, 0.76, -0.04]);
    add("chest".into(), "spine", [0.0, 0.78, 0.3]);
    add("neck".into(), "chest", [0.0, 0.86, 0.46]);
    add("head".into(), "neck", [0.0, 1.0, 0.66]);
    add("tail".into(), "hips", [0.0, 0.76, -0.5]);
    for (s, x) in [("l", 0.14f32), ("r", -0.14)] {
        add(format!("scapula.{s}"), "chest", [x * 0.6, 0.84, 0.36]);
        add(format!("upper_arm.{s}"), &format!("scapula.{s}"), [x, 0.6, 0.44]);
        add(format!("forearm.{s}"), &format!("upper_arm.{s}"), [x, 0.4, 0.32]);
        add(format!("fore_paw.{s}"), &format!("forearm.{s}"), [x, 0.1, 0.34]);
        add(format!("thigh.{s}"), "hips", [x, 0.7, -0.42]);
        add(format!("shin.{s}"), &format!("thigh.{s}"), [x, 0.46, -0.3]);
        add(format!("hock.{s}"), &format!("shin.{s}"), [x, 0.22, -0.48]);
        add(format!("hind_paw.{s}"), &format!("hock.{s}"), [x, 0.05, -0.44]);
    }
    Skeleton { bones }
}

pub fn quadruped() -> (Rig, Poses) {
    let rig = Rig::parse(&std::fs::read_to_string(format!("{DATA}creatures/rigs/quadruped.json")).unwrap(), &beast()).unwrap();
    let text = std::fs::read_to_string(format!("{DATA}creatures/poses/quadruped.json")).unwrap();
    let keys: std::collections::BTreeMap<String, KeyPose> = serde_json::from_str(&text).unwrap();
    let poses = Poses::resolve(&keys, &rig).unwrap();
    (rig, poses)
}

fn write(h: &mut Fnv64, rig: &Rig, p: &Posture) {
    h.v(p.root);
    p.turns[..rig.turns()].iter().for_each(|q| h.q(*q));
    for r in &p.reaches[..rig.limbs.len()] {
        [r.at, r.pole, r.aim, r.meta].iter().for_each(|v| h.v(*v));
        h.q(r.end);
        h.q(r.digits);
        h.f(r.plant);
        h.f(r.swing);
    }
    h.q(p.over);
    h.v(p.settle);
    h.f(p.lie);
}

pub fn postures(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(21);
    let (rig, poses) = quadruped();
    poses.postures.iter().for_each(|p| write(&mut h, &rig, p));
    line(kind, "resolved", h);
    let mut h = Fnv64::default();
    let mut solver = Solver::default();
    let mut pose = Pose { rotations: Vec::new(), root_offset: V3::ZERO };
    let n = poses.postures.len();
    for i in 0..6_000 {
        let (a, b) = (&poses.postures[i % n], &poses.postures[(r.unit() * n as f32) as usize]);
        let mut p = a.blend(b, r.range(-0.1, 1.1));
        p.root += vector(r) * 0.05;
        p.turns[i % rig.turns()] = posture::euler([r.range(-90.0, 90.0), r.range(-60.0, 60.0), r.range(-60.0, 60.0)]);
        p.reaches[i % 4].at += vector(r) * 0.2;
        p.reaches[i % 4].plant = r.unit();
        solver.solve(&rig, &p, &mut pose);
        pose.rotations.iter().for_each(|q| h.q(*q));
        h.v(pose.root_offset);
        h.v(solver.joint(i % 22));
        let placed = p.placement(&rig, vector(r), r.range(-3.0, 3.0));
        h.q(placed.rotation);
        h.v(placed.translation);
        posture::to_euler(pose.rotations[i % 22]).iter().for_each(|x| h.f(*x));
    }
    line(kind, "solved", h);
    let mut h = Fnv64::default();
    for (i, p) in poses.postures.iter().enumerate() {
        let base = (i % 2 == 1).then(|| ("base", &poses.postures[i / 2]));
        let again: KeyPose = serde_json::from_value(serde_json::to_value(KeyPose::capture(&rig, p, base)).unwrap()).unwrap();
        let mut keys = std::collections::BTreeMap::from([("pose".to_string(), again)]);
        if let Some((name, b)) = base {
            keys.insert(name.to_string(), KeyPose::capture(&rig, b, None));
        }
        write(&mut h, &rig, Poses::resolve(&keys, &rig).unwrap().get("pose").unwrap());
    }
    line(kind, "captured", h);
}

pub const GRAPH: &str = r#"{
    "params": { "defeated": "bool", "struck": "trigger", "speed": "float", "progress": "float",
                "action": { "enum": ["none", "bite", "stagger", "toppled"] }, "phase": { "enum": ["windup", "active", "recover"] } },
    "curves": { "eye": 1, "hot": 0 },
    "poses": { "stand": { "root": [0, 0.74, -0.4] }, "low": { "base": "stand", "root": [0, 0.5, -0.4], "turns": { "trunk": [[20, 0, 0]] } },
               "down": { "base": "stand", "root": [0, 0.2, -0.4], "lie": { "over": [0, 0, 80], "settle": [0, 0.1, 0] } } },
    "layers": [ {
        "states": [
            { "name": "down", "when": { "defeated": true }, "node": { "pose": "down" } },
            { "name": "crash", "hold": { "action": "toppled" }, "node": { "pose": "down" } },
            { "name": "reel", "when": { "action": "stagger" }, "restart": "struck", "restart_blend": 0.05, "node": { "pose": "low" } },
            { "name": "bite.windup", "when": { "action": "bite", "phase": "windup" },
              "node": { "sequence": [ { "at": 0, "pose": "stand" }, { "at": 0.6, "pose": "low", "ease": "smooth" }, { "at": 1, "pose": "stand" } ] } },
            { "name": "bite.active", "when": { "action": "bite", "phase": { "in": ["active", "recover"] } },
              "node": { "sequence": [ { "at": 0.1, "pose": "low" }, { "at": 0.4, "pose": "stand" } ], "by": "time" } },
            { "name": "move", "when": {}, "node": { "blend": { "by": "speed", "points": [ [0, { "pose": "stand" }], [4, { "node": "run" }] ] } } } ],
        "transitions": [ { "from": "bite.*", "to": "crash", "when": { "action": "toppled" }, "blend": 0.06 } ],
        "blends": [ { "to": "down", "seconds": 0.8 }, { "from": ["bite.windup", "reel"], "to": "*.active", "seconds": 0.03 } ],
        "curves": [ { "when": { "defeated": true }, "values": { "eye": { "keys": [[0, 0.5], [2, 0]], "by": "time" } } },
                    { "states": "bite.*", "values": { "eye": { "keys": [[0, 1], [1, 3]], "ease": "smooth" } } },
                    { "states": "reel", "values": { "eye": { "value": 2, "waves": [{ "amp": 0.5, "hz": 1, "phase": 0.25 }, { "amp": 0.2, "hz": 3, "half": true }] } } } ] },
      { "name": "over", "mask": { "chains": ["tail", "neck"], "limbs": ["fore.l"] }, "blend": 0.1,
        "states": [ { "name": "bow", "when": { "speed": { "gt": 3 }, "phase": { "not": "windup" } }, "node": { "pose": "low" } },
                    { "name": "calm", "when": {}, "node": { "pass": true } } ],
        "curves": [ { "when": { "speed": { "ge": 5 } }, "values": { "hot": 1, "eye": 4 } } ] } ] }"#;

struct Run;
impl Nodes for Run {
    fn node(&mut self, index: usize, since: f32, params: &Params, poses: &Poses, out: &mut Posture) {
        *out = *poses.get("stand").unwrap();
        out.root.y = 0.9 + index as f32 + since * 0.1 + params.get(5) * 0.01;
    }
}

pub fn graph(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(22);
    let (rig, _) = quadruped();
    let g = Graph::parse(GRAPH, &rig).unwrap();
    let (mut m, mut p, mut out) = (g.machine(), g.params(), g.poses.postures[0]);
    let id = |name: &str| g.param(name).unwrap();
    g.layers.iter().for_each(|l| l.bones.iter().for_each(|b| h.write_u64(*b as u64)));
    for i in 0..5_000 {
        if i % 7 == 0 {
            p.set(id("speed"), r.range(0.0, 6.0));
            p.set(id("action"), (r.unit() * 4.0).floor());
            p.set(id("phase"), (r.unit() * 3.0).floor());
            p.set_bool(id("defeated"), r.unit() < 0.1);
        }
        if r.unit() < 0.1 {
            p.trigger(id("struck"));
        }
        p.set(id("progress"), r.unit());
        g.step(&mut m, &mut p, r.range(0.0, 0.05));
        for l in &m.layers {
            let (from, over) = l.changed.map_or((99, -1.0), |(from, over)| (from.unwrap_or(98), over));
            h.write_u64(l.state as u64);
            h.write_u64(from as u64);
            h.f(over);
            h.f(l.since);
        }
        g.evaluate(&m, &p, &mut Run, &mut out);
        write(&mut h, &rig, &out);
        for c in ["eye", "hot"] {
            h.f(g.sample(&m, &p, g.curve(c).unwrap(), i as f32 * 0.03));
        }
    }
    line(kind, "graph", h);
}
