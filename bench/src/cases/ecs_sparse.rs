//! Sparse membership, irregular lookup and insertion regressions, shared by both arenas.

use crate::cases::ecs as int;
use crate::{Agree, Case, Rng, Workload, param};
use integra_kernel::{EntityId, World as IntWorld};
use serde_json::{Value, json};

pub fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    for (id, op, n, sparse) in [
        ("ecs.read_join_10k", "read", 10_000, false),
        ("ecs.read_join_100k", "read", 100_000, false),
        ("ecs.read_join_sparse_10k", "read", 10_000, true),
        ("ecs.mutate_join_sparse_10k", "mutate", 10_000, true),
        ("ecs.mutate_join_10k", "mutate", 10_000, false),
        ("ecs.lookup_sparse_10k", "lookup", 10_000, true),
        ("ecs.lookup_sparse_100k", "lookup", 100_000, true),
        ("ecs.lookup_irregular_10k", "lookup", 10_000, true),
        ("ecs.lookup_irregular_100k", "lookup", 100_000, true),
        ("ecs.attach_random_1k", "attach", 10_000, false),
        ("ecs.attach_random_5k", "attach", 10_000, false),
    ] {
        out.push(Case { id, title:id, mechanism:"integra-kernel vs reference bevy_ecs", params:json!({"op":op,"entities":n,"sparse":sparse,"irregular":id.contains("irregular"),"attached":if id.ends_with("5k"){5000}else{1000}}), agree:Agree::Relative(1e-9), integra: |p| Box::new(Int::new(p)) });
    }
    out
}
pub(crate) fn presence(i: usize, sparse: bool, irregular: bool) -> (bool, bool) {
    if irregular {
        let mut h = (i as u32).wrapping_mul(2654435761);
        h ^= h >> 16;
        h = h.wrapping_mul(2246822519);
        h ^= h >> 13;
        (h % 100 < 50, (h >> 8) % 100 < 67)
    } else {
        (!sparse || i % 2 == 0, !sparse || i % 3 != 0)
    }
}
pub(crate) fn attach_order(p: &Value) -> Vec<usize> {
    let n = param(p, "entities");
    let mut rng = Rng::new(91);
    rng.permutation(n).into_iter().take(param(p, "attached")).collect()
}

pub(crate) struct Int {
    pub(crate) world: IntWorld,
    order: Vec<EntityId>,
    descending: Vec<EntityId>,
    op: String,
}
impl Int {
    pub(crate) fn new(p: &Value) -> Self {
        let n = param(p, "entities");
        let sparse = p["sparse"].as_bool().unwrap();
        let mut world = IntWorld::new(int::schema());
        let mut ids = Vec::new();
        let mut rng = Rng::new(1);
        for i in 0..n {
            let e = world.spawn();
            let (at, v, h) = int::body(i, &mut rng);
            let (pos, vel) = presence(i, sparse, p["irregular"].as_bool().unwrap_or(false));
            if pos {
                world.insert(e, int::Position { at });
            }
            if vel {
                world.insert(e, int::Velocity { v });
            }
            world.insert(e, h);
            ids.push(e);
        }
        let op = p["op"].as_str().unwrap().to_owned();
        let available: Vec<_> =
            (0..n).filter(|&i| presence(i, sparse, p["irregular"].as_bool().unwrap_or(false)).0).collect();
        let order: Vec<EntityId> = if op == "attach" {
            attach_order(p).into_iter().map(|i| ids[i]).collect()
        } else {
            let mut rng = Rng::new(7);
            (0..10_000).map(|_| ids[available[rng.below(available.len())]]).collect()
        };
        let mut descending = order.clone();
        descending.sort_unstable_by(|a, b| b.cmp(a));
        Self { world, order, descending, op }
    }
}
impl Workload for Int {
    fn run(&mut self) -> f64 {
        match self.op.as_str() {
            "read" => self.world.join::<int::Position, int::Velocity>().map(|(_, p, v)| (p.at.x + v.v.x) as f64).sum(),
            "mutate" => {
                let mut count = 0;
                self.world.join_mut::<int::Position, int::Velocity>(|_, p, v| {
                    p.at += v.v * int::DT;
                    count += 1;
                });
                std::hint::black_box(&self.world);
                count as f64
            }
            "lookup" => {
                let positions = self.world.lookup::<int::Position>();
                self.order.iter().map(|&e| positions.get(e).unwrap().at.x as f64).sum()
            }
            "attach" => {
                for &e in &self.order {
                    self.world.insert(e, int::Marker { value: 1 });
                }
                let count = self.world.count::<int::Marker>();
                for &e in &self.descending {
                    assert!(self.world.remove::<int::Marker>(e).is_some());
                }
                count as f64
            }
            _ => unreachable!(),
        }
    }
}
