//! The kernel's world as state: its canonical byte snapshot (what the server sends and the
//! client restores every tick, and what is checkpointed), forking a world, and the portable
//! JSON document used to inspect and export worlds.

use integra_kernel::World;
use serde_json::{Value, json};

use super::ecs::populate;
use crate::{Agree, Case, Workload, param};

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "state.snapshot",
            title: "save a 10k-entity world to bytes and load it back into a world",
            mechanism: "integra-kernel World::snapshot + restore",
            params: json!({ "entities": 10_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Snapshot::new(p)),
        },
        Case {
            id: "state.fork",
            title: "fork a 10k-entity world: an independent copy that carries on from the same state",
            mechanism: "integra-kernel Partition::fork (World::clone)",
            params: json!({ "entities": 10_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Fork { world: populate(param(p, "entities"), 2).0 }),
        },
        Case {
            id: "state.document",
            title: "save a 10k-entity world as a portable text document and load it back",
            mechanism: "integra-kernel World::to_document_text + from_document_text (JSON, as storage keeps it)",
            params: json!({ "entities": 10_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Document { world: populate(param(p, "entities"), 2).0 }),
        },
    ]
}

struct Snapshot {
    world: World,
    into: World,
}

impl Snapshot {
    fn new(p: &Value) -> Snapshot {
        let world = populate(param(p, "entities"), 2).0;
        let into = World::new(world.schema().clone());
        Snapshot { world, into }
    }
}

impl Workload for Snapshot {
    fn run(&mut self) -> f64 {
        let bytes = self.world.snapshot();
        self.into.restore(bytes.as_bytes()).expect("a snapshot restores");
        self.into.entity_count() as f64 - 1.0
    }
}

struct Fork {
    world: World,
}

impl Workload for Fork {
    fn run(&mut self) -> f64 {
        let fork = self.world.clone();
        fork.entity_count() as f64 - 1.0
    }
}

struct Document {
    world: World,
}

impl Workload for Document {
    fn run(&mut self) -> f64 {
        let text = self.world.to_document_text();
        let world = World::from_document_text(self.world.schema().clone(), &text).expect("a document loads");
        world.entity_count() as f64 - 1.0
    }
}
