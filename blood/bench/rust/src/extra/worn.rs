//! What a figure wears and how it changes what it does (`../../../worn.blood`): cloth simulated, a pose's change blended.

use integra_model::anim::inertia::Inertia;
use integra_model::cloth::ClothState;
use integra_model::{Baked, Pose, Quat, Rigid, V3, asset};
use integra_math::random::Rng;
use serde_json::json;

use super::{case, checked, mixed};
use crate::{Case, Workload, fixture};

pub fn cases() -> Vec<Case> {
    vec![
        case("worn.cloth", "A figure's clothes over 40 frames of a dance", "ClothState::step", json!({ "drawn": false }), |_| Box::new(Cloth::new(false))),
        case("worn.cloth_drawn", "The same, its vertices written each frame", "ClothState::write", json!({ "drawn": true }), |_| Box::new(Cloth::new(true))),
        case("worn.inertia", "A figure turning to another pose every 20 of 400 frames", "Inertia", json!({}), |_| Box::new(Turning::new())),
    ]
}

const FRAMES: usize = 40;

fn figure() -> Baked {
    asset::read(&fixture::bytes("figure.model")).unwrap()
}

/// Every bone turned a little some way.
fn drawn_pose(r: &mut Rng, figure: &Baked) -> Pose {
    let mut pose = Pose::rest(&figure.skeleton);
    for q in &mut pose.rotations {
        let turned = Quat { x: r.range(-0.2, 0.2), y: r.range(-0.2, 0.2), z: r.range(-0.2, 0.2), w: 1.0 };
        *q = turned.normalize();
    }
    pose
}

struct Cloth {
    figure: Baked,
    state: ClothState,
    dance: Vec<Vec<Rigid>>,
    drawn: bool,
    out: Vec<integra_model::Vertex>,
}

impl Cloth {
    fn new(drawn: bool) -> Cloth {
        let figure = figure();
        let mut r = Rng::seeded(31);
        let (a, b) = (drawn_pose(&mut r, &figure), drawn_pose(&mut r, &figure));
        let dance = (0..FRAMES)
            .map(|k| {
                let t = (if k < FRAMES / 2 { k } else { FRAMES - k }) as f32 / (FRAMES / 2) as f32;
                let (mut joints, mut bones) = (Vec::new(), Vec::new());
                a.blend(&b, t).skinning_into(&figure.skeleton, &mut joints, &mut bones);
                bones
            })
            .collect();
        Cloth { state: ClothState::new(figure.cloth.as_ref().unwrap()), figure, dance, drawn, out: Vec::new() }
    }
}

impl Workload for Cloth {
    fn run(&mut self) -> f64 {
        let cloth = self.figure.cloth.as_ref().unwrap();
        for bones in &self.dance {
            self.state.step(cloth, bones, &Rigid::IDENTITY, 1.0 / 59.0, V3::X);
            if self.drawn {
                self.state.write(cloth, &self.figure.vertices, &mut self.out);
            }
        }
        let sum = self.state.positions().iter().fold(0, |sum, p| mixed(mixed(sum, u64::from(p.x.to_bits())), u64::from(p.y.to_bits())));
        checked(self.out.iter().step_by(7).fold(sum, |sum, v| mixed(sum, u64::from(v.position[2].to_bits()))))
    }
}

struct Turning {
    poses: Vec<Pose>,
    pose: Pose,
    inertia: Inertia,
}

impl Turning {
    fn new() -> Turning {
        let (figure, mut r) = (figure(), Rng::seeded(32));
        let poses: Vec<Pose> = (0..5).map(|_| drawn_pose(&mut r, &figure)).collect();
        Turning { pose: poses[0].clone(), poses, inertia: Inertia::default() }
    }
}

impl Workload for Turning {
    fn run(&mut self) -> f64 {
        let dt = 1.0 / 60.0;
        self.inertia.reset();
        let mut sum = 0;
        for frame in 0..400 {
            let target = &self.poses[frame / 20 % self.poses.len()];
            self.pose.rotations.copy_from_slice(&target.rotations);
            self.pose.root_offset = target.root_offset;
            let mut lying = Rigid::IDENTITY;
            if frame > 0 && frame % 20 == 0 {
                self.inertia.start(&self.pose, &lying, 0.25, None, dt);
            }
            self.inertia.apply(&mut self.pose, &mut lying, dt);
            sum = mixed(sum, u64::from(self.pose.rotations[frame % self.pose.rotations.len()].x.to_bits()));
        }
        checked(sum)
    }
}
