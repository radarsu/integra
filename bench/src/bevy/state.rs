//! `bevy_world_serialization`: Bevy's way to save, load and copy a world, through reflection
//! (`DynamicWorld`), in its binary form (postcard) and its text form (RON). Bevy has no world
//! clone: copying a world is extracting a `DynamicWorld` and writing it into a new one.

use std::any::TypeId;

use bevy_asset::{AssetPath, LoadFromPath, UntypedHandle};
use bevy_ecs::entity::EntityHashMap;
use bevy_ecs::prelude::*;
use bevy_ecs::reflect::AppTypeRegistry;
use bevy_world_serialization::DynamicWorld;
use bevy_world_serialization::serde::{DynamicWorldSerializer, WorldDeserializer};
use serde::de::DeserializeSeed;
use serde_json::Value;

use super::ecs::{Health, Position, Velocity, populate};
use crate::{Workload, param};

pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    let saved = || Saved::new(param(p, "entities"));
    Some(match id {
        "state.snapshot" => Box::new(Snapshot(saved())),
        "state.fork" => Box::new(Fork(saved())),
        "state.document" => Box::new(Document(saved())),
        _ => return None,
    })
}

struct Saved {
    world: World,
    registry: AppTypeRegistry,
    into: World,
    count: bevy_ecs::query::QueryState<&'static Position>,
}

impl Saved {
    fn new(n: usize) -> Saved {
        let (world, _) = populate(n, 2);
        let registry = AppTypeRegistry::default();
        {
            let mut r = registry.write();
            r.register::<Position>();
            r.register::<Velocity>();
            r.register::<Health>();
        }
        let mut into = World::new();
        let count = into.query();
        Saved { world, registry, into, count }
    }

    fn load(&mut self, world: &DynamicWorld) -> f64 {
        self.into.clear_entities();
        world
            .write_to_world_with(&mut self.into, &mut EntityHashMap::default(), &self.registry.read())
            .expect("a world loads");
        self.count.iter(&self.into).len() as f64
    }
}

/// Worlds here hold no asset handles.
struct NoAssets;

impl LoadFromPath for NoAssets {
    fn load_from_path_erased(&mut self, _: TypeId, _: AssetPath<'static>) -> UntypedHandle {
        unreachable!("the benchmark's worlds hold no asset handles")
    }
}

struct Snapshot(Saved);

impl Workload for Snapshot {
    fn run(&mut self) -> f64 {
        let s = &mut self.0;
        let loaded = {
            let registry = s.registry.read();
            let saved = DynamicWorld::from_world_with(&s.world, &registry);
            let bytes = postcard::to_allocvec(&DynamicWorldSerializer::new(&saved, &registry)).expect("a world saves");
            WorldDeserializer { type_registry: &registry, load_from_path: &mut NoAssets }
                .deserialize(&mut postcard::Deserializer::from_bytes(&bytes))
                .expect("a world reads")
        };
        s.load(&loaded)
    }
}

struct Fork(Saved);

impl Workload for Fork {
    fn run(&mut self) -> f64 {
        let s = &mut self.0;
        let copied = DynamicWorld::from_world_with(&s.world, &s.registry.read());
        let mut fork = World::new();
        copied
            .write_to_world_with(&mut fork, &mut EntityHashMap::default(), &s.registry.read())
            .expect("a world copies");
        fork.query::<&Position>().iter(&fork).len() as f64
    }
}

struct Document(Saved);

impl Workload for Document {
    fn run(&mut self) -> f64 {
        let s = &mut self.0;
        let loaded = {
            let registry = s.registry.read();
            let text = DynamicWorld::from_world_with(&s.world, &registry).serialize(&registry).expect("a world saves");
            WorldDeserializer { type_registry: &registry, load_from_path: &mut NoAssets }
                .deserialize(&mut ron::de::Deserializer::from_str(&text).expect("RON"))
                .expect("a world reads")
        };
        s.load(&loaded)
    }
}
