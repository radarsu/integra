//! Whole bodies with everything a game puts on them, hashed (`dressed`) and timed (`bench`): a person's gait
//! with actions over it, jolts, sway, blows and steps after them; a creature's posture touching the ground; a
//! ragdoll limp, and one held up by its own strength.
use crate::figures::{Data, Walk, timed};
use crate::struck::{json, moved, rig_of, skeleton, wall, write_pose};
use crate::line;
use integra_math::hash::Fnv64;
use integra_math::random::Rng;
use crate::moving::{ActionLayer, ActionSet, figure::{Figure, Going}, locomotion::Moveset};
use integra_model::anim::posture::{Posture, Solver};
use integra_model::anim::procedural::{Procedural, ProceduralSpec, Surround};
use integra_model::anim::ragdoll::{Around, FollowSpec, Ragdoll, RagdollSpec, Start};
use integra_model::anim::react::{ChainReact, ChainReactSpec, ChainReaction, ReactSpec, Reaction};
use integra_model::anim::{self, accent, bend, humanoid, secondary, whip};
use integra_model::math::{Quat, Rigid, V3};
use integra_model::pose::Pose;
use serde::Deserialize;
use std::collections::BTreeMap;

const FRAME: f32 = 1.0 / 60.0;

/// A person and everything on it.
struct Dressed {
    moveset: Moveset, set: ActionSet, rig: humanoid::Rig, parts: bend::Parts, accents: Vec<accent::Accent>, step: bend::StepSpec,
    springs: whip::WhipSpec, react: ReactSpec, sways: secondary::SecondarySpec, steps: Vec<(f32, Going)>,
    layer: ActionLayer, figure: Figure, reaction: Reaction, sway: secondary::Secondary, whip: whip::Whip, playing: accent::Accents,
    feet: bend::Feet, bend: bend::Bend, bent: bend::Bent, pose: Pose, scratch: Vec<Rigid>, joints: Vec<Rigid>,
}

impl Dressed {
    fn new() -> Dressed {
        let skeleton = skeleton("person");
        let file = json("creatures/struck.json");
        let of = &file["rigs"]["humanoid"];
        let parts = bend::Parts::bind(&serde_json::from_value(of["parts"].clone()).unwrap(), &skeleton).unwrap();
        let accents: BTreeMap<String, accent::AccentSpec> = serde_json::from_value(of["accents"].clone()).unwrap();
        Dressed {
            moveset: Moveset::load("characters/gait.json", &Data).unwrap(),
            set: ActionSet::Game(anim::ActionSet::load("characters/actions.json", &Data).unwrap()),
            rig: humanoid::Rig::bind(&skeleton), accents: accents.values().map(|a| accent::Accent::bind(a, &parts).unwrap()).collect(),
            step: Deserialize::deserialize(&file["step"]).unwrap(), springs: Deserialize::deserialize(&file["shock"]["springs"]).unwrap(),
            react: Default::default(), sways: Default::default(), steps: { let mut w = Walk::new(30); (0..1000).map(|i| w.step(i)).collect() },
            layer: ActionLayer::Game(Default::default()), figure: Figure::new(0.0), reaction: Default::default(), sway: Default::default(),
            whip: whip::Whip::new(&parts), playing: accent::Accents::new(&parts), feet: Default::default(),
            bend: bend::Bend::straight(parts.parts.len()), bent: Default::default(), pose: Pose::rest(&skeleton),
            scratch: Vec::new(), joints: Vec::new(), parts,
        }
    }

    fn frame(&mut self, i: usize) {
        let (dt, going) = &self.steps[i];
        let (dt, shift) = (*dt, i as f32 * 0.4);
        let (ActionLayer::Game(layer), ActionSet::Game(set)) = (&mut self.layer, &self.set) else { unreachable!() };
        if i % 60 == 5 { layer.play(i / 60 % set.actions.len(), set); }
        layer.update(dt, 1.0, 0.0, set, |_| {});
        self.figure.advance(dt, going, 0.1, &self.rig, &self.moveset);
        self.figure.pose_into(&self.rig, &self.moveset, Some((&self.layer, &self.set)), &|x, _| 0.1 * x, 0.0, &mut self.pose, &mut self.scratch, &mut self.joints);
        if i % 60 == 30 { self.reaction.hit([shift.sin() * 5.0, 0.0, shift.cos() * 5.0], 0.8, &self.react) }
        self.reaction.update(dt, &self.react);
        self.reaction.apply(&self.rig, &mut self.pose, &self.react);
        self.sway.update(dt, [going.velocity[0], going.vertical_speed, going.velocity[1]], 0.1, &self.sways);
        let (layer, set) = (&self.layer, &self.set);
        self.sway.apply(&self.rig, &mut self.pose, &self.sways, |b| 1.0 - layer.weight(b, set));
        self.parts.joints(&self.pose, &mut self.bent.animated);
        if i % 60 == 30 {
            let way = V3::new(shift.sin(), 0.0, shift.cos());
            self.whip.hit(&whip::Shock { at: V3::Y, way, power: 1.0, shove: 0.5, low: 0.3 }, &self.parts, &self.bent.animated, &self.springs);
            self.playing.play(i / 60 % self.accents.len(), accent::Strike { way, strength: 1.0, carry: 0.5, hold: 1.0, mirror: i % 120 < 60 });
        }
        self.whip.update(dt, V3::ZERO, &self.parts, &self.bent.animated, &self.springs);
        self.playing.update(dt, None, &self.accents, &self.parts, &self.bent.animated);
        self.bend.clear();
        self.whip.bend(&mut self.bend);
        self.playing.add(&mut self.bend);
        self.feet.update(dt, self.bend.shift, self.whip.velocity() + self.playing.velocity(), going.grounded, &self.parts, &self.bent.animated, &self.step);
        self.parts.lay(&self.bend, &self.feet, &mut self.pose, &mut self.bent);
    }
}

pub fn dressed(kind: &str) {
    let mut h = Fnv64::default();
    let mut d = Dressed::new();
    for i in 0..1000 {
        d.frame(i);
        write_pose(&mut h, &d.pose);
    }
    line(kind, "person", h);
}

pub fn bench() {
    let mut d = Dressed::new();
    timed("figure with everything", 1000, || (0..1000).for_each(|i| d.frame(i)));

    let skeleton = skeleton("alpha-wolf");
    let file = json("creatures/wolf.json");
    let rig = rig_of(&file, &skeleton);
    let react = ChainReact::bind(&ChainReactSpec::deserialize(&file["react"]).unwrap(), &rig).unwrap();
    let touching = Procedural::bind(&ProceduralSpec::deserialize(&file["procedural"]).unwrap(), &rig).unwrap();
    let (mut touches, mut reaction, mut solver, mut pose) = (touching.touches(), ChainReaction::default(), Solver::default(), Pose::rest(&skeleton));
    timed("creature with everything", 1000, || (0..1000).for_each(|i| {
        let mut posture = Posture::rest(&rig);
        if i % 60 == 10 { reaction.hit([3.0, 0.0, 2.0], 0.5, &react) }
        reaction.update(FRAME, &react);
        reaction.apply(&mut posture, &react);
        let at = V3::Z * (i as f32 * 0.05);
        let surround = Surround {
            dt: FRAME, state: "move", snap: i == 0, at, yaw: 0.0, grounded: true, ground: &|x, z, _| Some(0.1 * (x + z)), velocity: V3::Z * 3.0,
            turn: 0.2, target: Some(V3::new(3.0, 1.0, 30.0)),
        };
        touching.apply(&rig, &mut touches, &surround, &mut posture);
        solver.solve(&rig, &posture, &mut pose);
    }));

    let spec = RagdollSpec::deserialize(&json("creatures/ragdolls.json")["ragdolls"]["quadruped"]).unwrap();
    let mut doll = Ragdoll::bind(&spec, &skeleton).unwrap();
    let r = &mut Rng::seeded(90);
    let joints = moved(&skeleton, r);
    let walls: Vec<_> = (0..6).map(|_| wall(r)).collect();
    timed("ragdoll", 120, || {
        let placement = Rigid::new(Quat::from_axis_angle(V3::Y, 2.0), V3::Y * 0.5);
        doll.begin(&Start { joints: &joints, placement, before: None, velocity: Some(V3::new(3.0, 1.0, 1.0)) });
        for _ in 0..120 {
            doll.step(FRAME, &Around { ground: &|_, _, _| Some(0.0), walls: &walls, gravity: 9.8, tie: None });
            doll.pose_into(&placement, &mut pose);
        }
    });
    doll.begin(&Start { joints: &joints, placement: Rigid::IDENTITY, before: None, velocity: None });
    let (hips, foot) = (skeleton.find("hips").unwrap(), skeleton.find("fore_paw.l").unwrap());
    doll.follow(&FollowSpec::default(), &[(hips, 1.0), (foot, 0.8)]);
    timed("ragdoll alive", 120, || for i in 0..120 {
        doll.aim(&joints, &Rigid::IDENTITY, FRAME);
        if i == 20 {
            doll.loosen(V3::Y, 0.6, 0.5, 0.3);
            doll.push(V3::Y, V3::X * 2.0, 0.3, 8.0, false);
        }
        doll.brace(FRAME, 0.5, 1.6, |_| 1.0);
        doll.step(FRAME, &Around { ground: &|_, _, _| Some(0.0), walls: &[], gravity: 9.8, tie: None });
        doll.blend_into(&Rigid::IDENTITY, FRAME, &mut pose);
    });
}
