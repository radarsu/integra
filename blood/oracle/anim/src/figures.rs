//! The game's own ways of moving, driven about: turning, sprinting, strafing, cutting, leaping, standing
//! on slopes and steps, with an action over it now and then.
use crate::moving::{ActionLayer, ActionSet, figure::{Figure, Going}, humanoid, locomotion::{Heading, GaitStyle, Moveset}};
use crate::{DATA, Hashed, line};
use integra_math::hash::Fnv64;
use integra_math::random::Rng;
use integra_model::math::V3;
use integra_model::pose::Pose;
use integra_model::recipe::{Bone, Files, Skeleton};

pub struct Data;
impl Files for Data {
    fn read(&self, path: &str) -> Option<String> { std::fs::read_to_string(format!("{DATA}{path}")).ok() }
}

/// An adult 1.75 m tall, the arms at rest sloping `slope` radians below the horizontal.
pub fn person(slope: f32) -> Skeleton {
    let (sin, cos) = slope.sin_cos();
    let bones = (0..humanoid::BONE_COUNT)
        .map(|i| {
            let name = humanoid::BONES[i];
            let side = if name.ends_with(".r") { -1.0 } else { 1.0 };
            let arm = |along: f32| [side * (0.18 + along * cos), 1.45 - along * sin, 0.0];
            let at = match name.trim_end_matches(".l").trim_end_matches(".r") {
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
            Bone { name: name.to_string(), parent: humanoid::PARENTS[i], at: at.into() }
        })
        .collect();
    Skeleton { bones }
}

/// A walk about at random, each step of it as a figure is given it.
pub struct Walk {
    r: Rng,
    aim: f32,
    face: f32,
    speed: f32,
    strafes: bool,
    velocity: [f32; 2],
    height: f32,
    rise: f32,
    taken: [f32; 25],
}

impl Walk {
    pub fn new(seed: u64) -> Walk {
        Walk { r: Rng::seeded(seed), aim: 0.0, face: 0.0, speed: 0.0, strafes: false, velocity: [0.0; 2], height: 0.0, rise: 0.0, taken: [0.0; 25] }
    }

    pub fn step(&mut self, i: usize) -> (f32, Going) {
        let r = &mut self.r;
        let dt = [1.0 / 60.0, 1.0 / 60.0, 1.0 / 30.0, 1.0 / 144.0][i / 400 % 4];
        if i % 50 == 0 {
            self.aim = r.range(-3.1, 3.1);
            self.face = if r.unit() < 0.5 { self.aim } else { r.range(-3.1, 3.1) };
            self.speed = [0.0, 0.0, 1.5, 4.0, 7.5, 12.5][(r.unit() * 6.0) as usize];
            self.strafes = r.unit() < 0.7;
        }
        if i % 90 == 30 {
            self.taken = [0.0; 25];
            if r.unit() < 0.4 {
                let (from, to, w) = ((r.unit() * 20.0) as usize, (r.unit() * 25.0) as usize, r.range(0.2, 1.0));
                (from..to).for_each(|b| self.taken[b] = w);
            }
        }
        if i % 130 == 70 && self.height == 0.0 {
            self.rise = [9.0, 3.0, 12.0][(r.unit() * 3.0) as usize];
        }
        let (s, c) = self.aim.sin_cos();
        for (v, goal) in self.velocity.iter_mut().zip([s * self.speed, c * self.speed]) {
            *v += (goal - *v) * 0.2;
        }
        self.height = (self.height + self.rise * dt).max(0.0);
        self.rise = if self.height > 0.0 { self.rise - 24.0 * dt } else { 0.0 };
        let grounded = self.height == 0.0;
        let going = Going {
            velocity: self.velocity,
            vertical_speed: self.rise,
            grounded,
            height: self.height,
            look: [r.range(-2.5, 2.5), r.range(-1.0, 1.0)],
            strafe: self.strafes,
        };
        (dt, going)
    }
}

pub fn gaits(kind: &str) {
    for (n, name) in ["gait", "gait-female", "gait-headtaker", "gait-kugutsu", "gait-warden"].iter().enumerate() {
        let moveset = Moveset::load(&format!("characters/{name}.json"), &Data).unwrap();
        let rig = humanoid::Rig::bind(&person(n as f32 * 0.2));
        let mut h = Fnv64::default();
        let mut figure = Figure::new(0.3);
        let mut walk = Walk::new(30 + n as u64);
        let (mut pose, mut scratch, mut joints) = (Pose { rotations: Vec::new(), root_offset: V3::ZERO }, Vec::new(), Vec::new());
        for i in 0..4_000 {
            let (dt, going) = walk.step(i);
            let turn = figure.turn(dt, (i % 300 < 280).then_some(walk.face), &moveset.style, if going.grounded { 1.0 } else { 0.4 });
            figure.advance(dt, &going, turn, &rig, &moveset);
            let slope = (i / 700) as f32 * 0.1;
            let ground = move |x: f32, z: f32| slope * x - 0.05 * z + if z > 0.2 && slope > 0.2 { 0.12 } else { 0.0 };
            let action = ActionLayer::One { taken: walk.taken, turn: 0.4 };
            let acts = walk.taken[12] > 0.0;
            let extra = if i % 200 > 150 { 0.3 } else { 0.0 };
            figure.pose_into(&rig, &moveset, acts.then_some((&action, &ActionSet::One)), &ground, extra, &mut pose, &mut scratch, &mut joints);
            pose.rotations.iter().for_each(|q| h.q(*q));
            h.v(pose.root_offset);
            joints.iter().for_each(|j| h.v(j.translation));
            figure.struck().iter().for_each(|s| h.write_u64(*s as u64));
            let g = &figure.gait;
            [turn, figure.yaw(), g.phase, g.speed, g.idle, g.strain, g.brace, g.air, g.landing, g.exertion, g.drop].iter().for_each(|x| h.f(*x));
        }
        line(kind, name, h);
    }
}

pub fn heading(kind: &str) {
    let mut h = Fnv64::default();
    let r = &mut Rng::seeded(41);
    let style = GaitStyle::default();
    let mut heading = Heading::new(0.0);
    for i in 0..20_000 {
        if i % 20 == 0 {
            heading.rate += r.range(-9.0, 9.0);
        }
        let target = (i % 90 < 80).then(|| r.range(-3.2, 3.2) * (i / 40 % 2) as f32);
        heading.update(r.range(0.0, 0.05), target, &style, r.range(0.3, 1.2));
        h.f(heading.yaw);
        h.f(heading.rate);
    }
    line(kind, "heading", h);
}

/// Nanoseconds a call: a figure's step and pose, its clip blend, and a creature's posture.
/// The best of 200 goes at `run`, ns for each of the `per` things it does.
pub fn timed(name: &str, per: usize, mut run: impl FnMut()) {
    run();
    let best = (0..200).map(|_| { let t = std::time::Instant::now(); run(); t.elapsed().as_nanos() as f64 / per as f64 }).fold(f64::MAX, f64::min);
    println!("{name} {best:.0} ns");
}

pub fn bench() {
    use integra_model::anim::{graph::{Graph, Nodes, Params}, inertia::Inertia, posture::{Poses, Posture, Solver}, KeyframeFile, Sample};
    use std::hint::black_box;
    let moveset = Moveset::load("characters/gait.json", &Data).unwrap();
    let rig = humanoid::Rig::bind(&person(0.2));
    let steps: Vec<_> = { let mut w = Walk::new(30); (0..1000).map(|i| w.step(i)).collect() };
    let mut figure = Figure::new(0.0);
    let (mut pose, mut scratch, mut joints) = (Pose { rotations: Vec::new(), root_offset: V3::ZERO }, Vec::new(), Vec::new());
    timed("advance", 1000, || steps.iter().for_each(|(dt, g)| figure.advance(*dt, g, 0.1, &rig, &moveset)));
    timed("figure", 1000, || for (dt, g) in &steps {
        figure.advance(*dt, g, 0.1, &rig, &moveset);
        figure.pose_into(&rig, &moveset, None, &|x, _| 0.1 * x, 0.0, &mut pose, &mut scratch, &mut joints);
    });
    let clip = moveset.idle.as_ref().unwrap();
    let mut s = Sample::new(0);
    timed("sample", 1000, || (0..1000).for_each(|i| clip.sample(black_box(i as f32 * 0.003), &mut s)));
    let (beast, poses) = crate::postures::quadruped();
    let mut solver = Solver::default();
    let n = poses.postures.len();
    timed("blend and solve", 1000, || (0..1000).for_each(|i| {
        let p = poses.postures[i % n].blend(&poses.postures[(i * 7 + 1) % n], 0.3);
        solver.solve(&beast, black_box(&p), &mut pose);
    }));
    struct Quiet;
    impl Nodes for Quiet { fn node(&mut self, _: usize, _: f32, _: &Params, _: &Poses, _: &mut Posture) {} }
    let g = Graph::parse(crate::postures::GRAPH, &beast).unwrap();
    let (mut m, mut p, mut out) = (g.machine(), g.params(), poses.postures[0]);
    let (action, speed) = (g.param("action").unwrap(), g.param("speed").unwrap());
    timed("graph", 1000, || (0..1000).for_each(|i| {
        p.set(action, (i / 20 % 3) as f32);
        p.set(speed, (i % 7) as f32);
        g.step(&mut m, &mut p, 0.016);
        g.evaluate(&m, &p, &mut Quiet, &mut out);
    }));
    let mut inertia = Inertia::default();
    let mut lying = integra_model::math::Rigid::IDENTITY;
    let still = pose.clone();
    timed("inertia", 1000, || (0..1000).for_each(|i| {
        if i % 30 == 0 { inertia.start(&still, &lying, 0.4, None, 0.016) }
        pose.rotations.copy_from_slice(&still.rotations);
        inertia.apply(&mut pose, &mut lying, 0.016);
    }));
    let text = std::fs::read_to_string(format!("{DATA}characters/motion/leap.json")).unwrap();
    let file = KeyframeFile::parse(&text).unwrap();
    timed("compile a leap", 1, || { black_box(file.track().unwrap()); });
}
