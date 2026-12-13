//! Attach and remove the game's actual 104-byte status payload in shuffled order.
use crate::cases::ecs as int;
use crate::{Agree, Case, Rng, Workload, param};
use integra_kernel::{EntityId, Schema, World as IWorld};
use integra_reactions::Statuses;
use serde_json::{Value, json};
use std::sync::Arc;
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "ecs.attach_status_1k",
            title: "attach and remove 1k real 104-byte Statuses components in shuffled order",
            mechanism: "kernel shuffled component insertion",
            params: json!({"entities":10000,"attached":1000,"bytes":size_of::<Statuses>()}),
            agree: Agree::Exact,
            integra: |p| Box::new(Int::new(p)),
        },
        Case {
            id: "ecs.attach_status_5k",
            title: "attach and remove 5k real 104-byte Statuses components in shuffled order",
            mechanism: "kernel shuffled component insertion",
            params: json!({"entities":10000,"attached":5000,"bytes":size_of::<Statuses>()}),
            agree: Agree::Exact,
            integra: |p| Box::new(Int::new(p)),
        },
    ]
}
pub(crate) fn indices(p: &Value) -> Vec<usize> {
    Rng::new(91).permutation(param(p, "entities")).into_iter().take(param(p, "attached")).collect()
}
struct Int {
    world: IWorld,
    order: Vec<EntityId>,
    descending: Vec<EntityId>,
}
impl Int {
    fn new(p: &Value) -> Self {
        let schema = Arc::new(
            Schema::builder()
                .component::<int::Position>(integra_kernel::View::Always)
                .component::<int::Velocity>(integra_kernel::View::Always)
                .component::<int::Health>(integra_kernel::View::Always)
                .component::<Statuses>(integra_kernel::View::Always)
                .build(),
        );
        let mut world = IWorld::new(schema);
        let mut ids = Vec::new();
        let mut rng = Rng::new(1);
        for i in 0..param(p, "entities") {
            let e = world.spawn();
            let (at, v, h) = int::body(i, &mut rng);
            world.insert(e, int::Position { at });
            world.insert(e, int::Velocity { v });
            world.insert(e, h);
            ids.push(e);
        }
        let order: Vec<_> = indices(p).into_iter().map(|i| ids[i]).collect();
        let mut descending = order.clone();
        descending.sort_unstable_by(|a, b| b.cmp(a));
        Self { world, order, descending }
    }
}
impl Workload for Int {
    fn run(&mut self) -> f64 {
        for &e in &self.order {
            self.world.insert(e, Statuses::new(1));
        }
        let count = self.world.count::<Statuses>();
        let sum: u64 = self.world.iter::<Statuses>().map(|(_, s)| s.immune as u64).sum();
        assert_eq!(count as u64, sum);
        for &e in &self.descending {
            assert_eq!(self.world.remove::<Statuses>(e).unwrap().immune, 1);
        }
        assert_eq!(self.world.count::<Statuses>(), 0);
        sum as f64
    }
}
