use crate::bevy::ecs as bev;
use crate::cases::ecs_status::indices;
use crate::{Workload, param};
use bevy_ecs::prelude::*;
use integra_reactions::Statuses;
use serde_json::Value;
#[derive(Component, Clone, Copy)]
struct BStatus(Statuses);
pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    id.starts_with("ecs.attach_status_").then(|| Box::new(Bev::new(p)) as Box<dyn Workload>)
}
struct Bev {
    world: World,
    order: Vec<Entity>,
    descending: Vec<Entity>,
    query: QueryState<&'static BStatus>,
}
impl Bev {
    fn new(p: &Value) -> Self {
        let (mut world, ids) = bev::populate(param(p, "entities"), 1);
        let indices = indices(p);
        let order = indices.iter().map(|&i| ids[i]).collect();
        let mut desc = indices;
        desc.sort_unstable_by(|a, b| b.cmp(a));
        let descending = desc.iter().map(|&i| ids[i]).collect();
        let query = world.query();
        Self { world, order, descending, query }
    }
}
impl Workload for Bev {
    fn run(&mut self) -> f64 {
        for &e in &self.order {
            self.world.entity_mut(e).insert(BStatus(Statuses::new(1)));
        }
        let sum: u64 = self.query.iter(&self.world).map(|s| s.0.immune as u64).sum();
        assert_eq!(sum, self.order.len() as u64);
        for &e in &self.descending {
            assert_eq!(self.world.entity_mut(e).take::<BStatus>().unwrap().0.immune, 1);
        }
        assert_eq!(self.query.iter(&self.world).len(), 0);
        sum as f64
    }
}
