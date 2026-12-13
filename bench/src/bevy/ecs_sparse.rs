//! Bevy's idiomatic cached queries and direct entity lookup on identical sparse populations.
use crate::bevy::ecs as bev;
use crate::cases::ecs as int;
use crate::cases::ecs_sparse::{attach_order, presence};
use crate::{Rng, Workload, param};
use bevy_ecs::prelude::*;
use serde_json::Value;
pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    crate::cases::ecs_sparse::cases().iter().any(|c| c.id == id).then(|| Box::new(Bev::new(p)) as Box<dyn Workload>)
}
pub(crate) struct Bev {
    world: World,
    read: QueryState<(&'static bev::Position, &'static bev::Velocity)>,
    write: QueryState<(&'static mut bev::Position, &'static bev::Velocity)>,
    order: Vec<Entity>,
    descending: Vec<Entity>,
    op: String,
}
impl Bev {
    pub(crate) fn new(p: &Value) -> Self {
        let n = param(p, "entities");
        let sparse = p["sparse"].as_bool().unwrap();
        let mut world = World::new();
        let mut ids = Vec::new();
        let mut rng = Rng::new(1);
        for i in 0..n {
            let (at, v, h) = int::body(i, &mut rng);
            let (pos, vel) = presence(i, sparse, p["irregular"].as_bool().unwrap_or(false));
            let mut e = world.spawn(bev::Health { hp: h.hp, max: h.max });
            if pos {
                e.insert(bev::Position(bevy_math::Vec3::from_array(at.into_array())));
            }
            if vel {
                e.insert(bev::Velocity(bevy_math::Vec3::from_array(v.into_array())));
            }
            ids.push(e.id());
        }
        let op = p["op"].as_str().unwrap().to_owned();
        let available: Vec<_> =
            (0..n).filter(|&i| presence(i, sparse, p["irregular"].as_bool().unwrap_or(false)).0).collect();
        let indices = if op == "attach" {
            attach_order(p)
        } else {
            let mut rng = Rng::new(7);
            (0..10_000).map(|_| available[rng.below(available.len())]).collect()
        };
        let order = indices.iter().map(|&i| ids[i]).collect();
        let mut descending_indices = indices;
        descending_indices.sort_unstable_by(|a, b| b.cmp(a));
        let descending = descending_indices.iter().map(|&i| ids[i]).collect();
        let read = world.query();
        let write = world.query();
        Self { world, read, write, order, descending, op }
    }
}
impl Workload for Bev {
    fn run(&mut self) -> f64 {
        match self.op.as_str() {
            "read" => self.read.iter(&self.world).map(|(p, v)| (p.0.x + v.0.x) as f64).sum(),
            "mutate" => {
                let mut count = 0;
                self.write.iter_mut(&mut self.world).for_each(|(mut p, v)| {
                    p.0 += v.0 * int::DT;
                    count += 1;
                });
                std::hint::black_box(&self.world);
                count as f64
            }
            "lookup" => self.order.iter().map(|&e| self.world.get::<bev::Position>(e).unwrap().0.x as f64).sum(),
            "attach" => {
                for &e in &self.order {
                    self.world.entity_mut(e).insert(bev::Marker(1));
                }
                let count = self.order.len();
                for &e in &self.descending {
                    assert!(self.world.entity_mut(e).take::<bev::Marker>().is_some());
                }
                count as f64
            }
            _ => unreachable!(),
        }
    }
}
