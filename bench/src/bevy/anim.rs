//! `bevy_animation`: Bevy's skeletal animation, as a glTF scene sets it up. Bones are entities
//! (`Transform` + `ChildOf`, an `AnimationTargetId` from their name and `AnimatedBy` their
//! figure), each figure an `AnimationPlayer` playing nodes of an `AnimationGraph`; clips are
//! keyframe curves on `Transform::rotation` (the root's on `Transform::translation`), sampled with
//! slerp. An `App` with the plugins that drive it (time, assets, transform propagation,
//! animation) is updated once per run, with a fixed 60 Hz frame time.
//!
//! The skinning palette (`GlobalTransform::affine() * inverse_bindpose` per joint) is what Bevy
//! computes when it extracts skinned meshes for rendering (`bevy_mesh` skinning, in the render
//! app), which a headless app lacks, so the same arithmetic is a system after transform
//! propagation here.
//!
//! The skeleton and keyframes come from integra's side (`cases::anim::fixture_json`): the same
//! bones, rest joints and keys.

use std::time::Duration;

use bevy_animation::animated_field;
use bevy_animation::animation_curves::{AnimatableCurve, AnimatableKeyframeCurve};
use bevy_animation::graph::{AnimationGraph, AnimationGraphHandle};
use bevy_animation::{AnimatedBy, AnimationClip, AnimationPlayer, AnimationPlugin, AnimationTargetId};
use bevy_app::{App, PostUpdate, TaskPoolOptions, TaskPoolPlugin};
use bevy_asset::{AssetPlugin, Assets, Handle};
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::name::Name;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{Schedules, SingleThreadedExecutor};
use bevy_math::{Mat4, Quat, Vec3};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use bevy_transform::TransformSystems;
use bevy_transform::components::{GlobalTransform, Transform};
use bevy_transform::plugins::TransformPlugin;
use serde_json::Value;

use crate::cases::anim::{DT, fixture_json};
use crate::{Workload, param};

pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    Some(match id {
        "anim.palette" => Box::new(Figures::palette(param(p, "figures"))),
        "anim.figure" => Box::new(Figures::locomotion(param(p, "figures"))),
        _ => return None,
    })
}

/// A figure's skin: its joints and their inverse bind matrices (rest joint → origin), and the
/// palette made from them every frame.
#[derive(Component)]
struct Skin {
    joints: Vec<Entity>,
    inverse_bindposes: Vec<Mat4>,
    palette: Vec<Mat4>,
}

/// What Bevy's skinned-mesh extraction computes per joint (`bevy_mesh` skinning:
/// `joint.affine() * inverse_bindpose`).
fn palettes(mut skins: Query<&mut Skin>, joints: Query<&GlobalTransform>) {
    for mut skin in &mut skins {
        let Skin { joints: entities, inverse_bindposes, palette } = &mut *skin;
        for ((out, joint), inverse) in palette.iter_mut().zip(entities.iter()).zip(inverse_bindposes.iter()) {
            *out = joints.get(*joint).expect("a joint").affine() * *inverse;
        }
    }
}

struct Skeleton {
    names: Vec<String>,
    parents: Vec<Option<usize>>,
    rest: Vec<Vec3>,
}

fn skeleton() -> Skeleton {
    let json: Value = serde_json::from_str(&fixture_json("anim.skeleton").expect("anim.skeleton")).unwrap();
    let bones = json["bones"].as_array().unwrap();
    Skeleton {
        names: bones.iter().map(|b| b["name"].as_str().unwrap().to_owned()).collect(),
        parents: bones.iter().map(|b| b["parent"].as_u64().map(|p| p as usize)).collect(),
        rest: bones.iter().map(|b| vec3(&b["rest"], 0)).collect(),
    }
}

fn vec3(v: &Value, i: usize) -> Vec3 {
    let f = |k: usize| v[i * 3 + k].as_f64().unwrap() as f32;
    Vec3::new(f(0), f(1), f(2))
}

/// One of integra's clips as a Bevy `AnimationClip`: a rotation curve per tracked bone, a
/// translation curve per root bone (`only`: the bones it may animate, all when `None`).
fn clip(json: &Value, skeleton: &Skeleton, ids: &[AnimationTargetId]) -> AnimationClip {
    let times: Vec<f32> = json["times"].as_array().unwrap().iter().map(|t| t.as_f64().unwrap() as f32).collect();
    let mut clip = AnimationClip::default();
    for track in json["tracks"].as_array().unwrap() {
        let bone = track["bone"].as_u64().unwrap() as usize;
        let r = track["rotations"].as_array().unwrap();
        let keys = times.iter().enumerate().map(|(k, t)| {
            let c = |i: usize| r[k * 4 + i].as_f64().unwrap() as f32;
            (*t, Quat::from_xyzw(c(0), c(1), c(2), c(3)))
        });
        let curve = AnimatableKeyframeCurve::new(keys).expect("two keys or more");
        clip.add_curve_to_target(ids[bone], AnimatableCurve::new(animated_field!(Transform::rotation), curve));
    }
    for (bone, parent) in skeleton.parents.iter().enumerate() {
        if parent.is_none() {
            let keys = times.iter().enumerate().map(|(k, t)| (*t, skeleton.rest[bone] + vec3(&json["root"], k)));
            let curve = AnimatableKeyframeCurve::new(keys).expect("two keys or more");
            clip.add_curve_to_target(ids[bone], AnimatableCurve::new(animated_field!(Transform::translation), curve));
        }
    }
    clip
}

/// The figures of a case: an `App`, each figure a player over a bone hierarchy with a skin.
struct Figures {
    app: App,
    skins: QueryState<&'static Skin>,
    check: fn(&Skin) -> f64,
}

impl Figures {
    /// `anim.palette`: walk and run under one graph root, each figure weighting them by its own
    /// blend (`ActiveAnimation::set_weight`) and starting at its own phase.
    fn palette(n: usize) -> Figures {
        let mut setup = Setup::new();
        let (walk, run) = (setup.clip("walk"), setup.clip("run"));
        let mut graph = AnimationGraph::new();
        let root = graph.root;
        let nodes = [graph.add_clip(walk.0, 1.0, root), graph.add_clip(run.0, 1.0, root)];
        let graph = setup.app.world_mut().resource_mut::<Assets<AnimationGraph>>().add(graph);
        let figures: Vec<(f32, f32)> = serde_json::from_str(&fixture_json("anim.palette").unwrap()).unwrap();
        for &(phase, weight) in &figures[..n] {
            let mut player = AnimationPlayer::default();
            player.play(nodes[0]).repeat().set_weight(1.0 - weight).seek_to(phase * walk.1);
            player.play(nodes[1]).repeat().set_weight(weight).seek_to(phase * run.1);
            setup.figure(player, graph.clone());
        }
        setup.finish(|skin| {
            skin.palette.iter().map(|m| (m.w_axis.x.abs() + m.w_axis.y.abs() + m.w_axis.z.abs()) as f64).sum()
        })
    }

    /// `anim.figure`: a locomotion blend (idle, walk, jog, run weighted by the figure's speed)
    /// and, on the figures holding it, the action over it with the hips and legs masked out.
    fn locomotion(n: usize) -> Figures {
        let mut setup = Setup::new();
        let cycles = ["idle", "walk", "jog", "run"].map(|name| setup.clip(name));
        let carry = setup.clip("carry");
        let mut graph = AnimationGraph::new();
        let root = graph.root;
        let blend = graph.add_blend(1.0, root);
        let nodes = cycles.clone().map(|(clip, _)| graph.add_clip(clip, 1.0, blend));
        // Mask group 0: the bones an upper-body action leaves to locomotion.
        let lower: Vec<usize> = serde_json::from_value(
            serde_json::from_str::<Value>(&fixture_json("anim.skeleton").unwrap()).unwrap()["lower"].clone(),
        )
        .unwrap();
        for bone in lower {
            graph.add_target_to_mask_group(setup.ids[bone], 0);
        }
        let action = graph.add_clip_with_mask(carry.0, 1, 1.0, root);
        let graph = setup.app.world_mut().resource_mut::<Assets<AnimationGraph>>().add(graph);
        let figures: Vec<Value> = serde_json::from_str(&fixture_json("anim.figures").unwrap()).unwrap();
        for figure in &figures[..n] {
            let phase = figure["phase"].as_f64().unwrap() as f32;
            let mut player = AnimationPlayer::default();
            for (k, node) in nodes.iter().enumerate() {
                let weight = figure["weights"][k].as_f64().unwrap() as f32;
                player.play(*node).repeat().set_weight(weight).seek_to(phase * cycles[k].1);
            }
            if figure["action"].as_bool().unwrap() {
                player.play(action).repeat();
            }
            setup.figure(player, graph.clone());
        }
        setup.finish(|skin| skin.palette.len() as f64)
    }
}

/// Building a case's `App` and figures.
struct Setup {
    app: App,
    skeleton: Skeleton,
    ids: Vec<AnimationTargetId>,
    clips: Value,
}

impl Setup {
    fn new() -> Setup {
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin { task_pool_options: TaskPoolOptions::with_num_threads(1) },
            TimePlugin,
            AssetPlugin::default(),
            TransformPlugin,
            AnimationPlugin,
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(DT)))
        .add_systems(PostUpdate, palettes.after(TransformSystems::Propagate));
        app.finish();
        app.cleanup();
        let skeleton = skeleton();
        let ids = skeleton.names.iter().map(|n| AnimationTargetId::from_name(&Name::new(n.clone()))).collect();
        let clips = serde_json::from_str(&fixture_json("anim.clips").unwrap()).unwrap();
        Setup { app, skeleton, ids, clips }
    }

    /// Clip `name` as an asset, and its duration.
    fn clip(&mut self, name: &str) -> (Handle<AnimationClip>, f32) {
        let clip = clip(&self.clips[name], &self.skeleton, &self.ids);
        let duration = clip.duration();
        (self.app.world_mut().resource_mut::<Assets<AnimationClip>>().add(clip), duration)
    }

    fn figure(&mut self, player: AnimationPlayer, graph: Handle<AnimationGraph>) {
        let world = self.app.world_mut();
        let figure = world.spawn((Transform::IDENTITY, player, AnimationGraphHandle(graph))).id();
        let s = &self.skeleton;
        let mut joints: Vec<Entity> = Vec::with_capacity(s.names.len());
        for (b, name) in s.names.iter().enumerate() {
            let (parent, local) = match s.parents[b] {
                Some(p) => (joints[p], s.rest[b] - s.rest[p]),
                None => (figure, s.rest[b]),
            };
            let joint = world
                .spawn((
                    Transform::from_translation(local),
                    Name::new(name.clone()),
                    self.ids[b],
                    AnimatedBy(figure),
                    ChildOf(parent),
                ))
                .id();
            joints.push(joint);
        }
        let inverse_bindposes = s.rest.iter().map(|r| Mat4::from_translation(-*r)).collect();
        let palette = vec![Mat4::IDENTITY; joints.len()];
        world.entity_mut(figure).insert(Skin { joints, inverse_bindposes, palette });
    }

    fn finish(mut self, check: fn(&Skin) -> f64) -> Figures {
        // Everything single-threaded, as in every Bevy case here.
        for (_, schedule) in self.app.world_mut().resource_mut::<Schedules>().iter_mut() {
            schedule.set_executor(SingleThreadedExecutor::new());
        }
        // The first update only starts the clock (a zero frame time): after it, every run is one
        // 60 Hz frame on from the figures' starting phases, as in integra's side.
        self.app.update();
        let skins = self.app.world_mut().query::<&Skin>();
        Figures { app: self.app, skins, check }
    }
}

impl Workload for Figures {
    fn run(&mut self) -> f64 {
        self.app.update();
        let check = self.check;
        self.skins.iter(self.app.world()).map(check).sum()
    }
}
