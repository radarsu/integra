//! The kernel's world as an entity store (integra-kernel): spawning, iterating, joining, looking
//! up, adding and removing components, despawning, and a realistic tick of systems doing all of
//! that at once.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::{Component, EntityId, Schedule, Schema, TickInput, World};
use serde_json::{Value, json};

use crate::{Agree, Case, Rng, Workload, param};

pub const DT: f32 = 1.0 / 60.0;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Position {
    pub at: Vec3,
}
impl Component for Position {
    const NAME: &'static str = "bench.Position";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Velocity {
    pub v: Vec3,
}
impl Component for Velocity {
    const NAME: &'static str = "bench.Velocity";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Health {
    pub hp: f32,
    pub max: f32,
}
impl Component for Health {
    const NAME: &'static str = "bench.Health";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Marker {
    pub value: u32,
}
impl Component for Marker {
    const NAME: &'static str = "bench.Marker";
}

/// A turret aims at a body and fires a projectile at it every [`FIRE_EVERY`] ticks.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Turret {
    pub target: EntityId,
    pub cooldown: u32,
    pub _pad: u32,
}
impl Component for Turret {
    const NAME: &'static str = "bench.Turret";
}

/// A projectile in flight: its velocity and the ticks it has left.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Flight {
    pub v: Vec3,
    pub ticks: u32,
}
impl Component for Flight {
    const NAME: &'static str = "bench.Flight";
}

pub const FIRE_EVERY: u32 = 30;
pub const PROJECTILE_TICKS: u32 = 60;
pub const PROJECTILE_SPEED: f32 = 20.0;
pub const BOUNDS: f32 = 100.0;

pub fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<Position>(integra_kernel::View::Always)
            .component::<Velocity>(integra_kernel::View::Always)
            .component::<Health>(integra_kernel::View::Always)
            .component::<Marker>(integra_kernel::View::Always)
            .component::<Turret>(integra_kernel::View::Always)
            .component::<Flight>(integra_kernel::View::Always)
            .build(),
    )
}

/// The starting state of entity `i` of a populated world (every engine's side builds the same).
pub fn body(i: usize, rng: &mut Rng) -> (Vec3, Vec3, Health) {
    let at = Vec3::new(
        rng.range(-BOUNDS as f64, BOUNDS as f64) as f32,
        0.0,
        rng.range(-BOUNDS as f64, BOUNDS as f64) as f32,
    );
    let v = Vec3::new(rng.range(-5.0, 5.0) as f32, 0.0, rng.range(-5.0, 5.0) as f32);
    (at, v, Health { hp: (i % 100) as f32, max: 100.0 })
}

/// A world of `n` bodies (position, health; a velocity on every `moving_every`-th).
pub fn populate(n: usize, moving_every: usize) -> (World, Vec<EntityId>) {
    let mut world = World::new(schema());
    let mut rng = Rng::new(1);
    let mut ids = Vec::with_capacity(n);
    for i in 0..n {
        let (at, v, health) = body(i, &mut rng);
        let e = world.spawn();
        world.insert(e, Position { at });
        if i % moving_every == 0 {
            world.insert(e, Velocity { v });
        }
        world.insert(e, health);
        ids.push(e);
    }
    (world, ids)
}

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "ecs.spawn",
            title: "spawn 10k entities with 3 components each into an empty world",
            mechanism: "integra-kernel World::spawn + insert",
            params: json!({ "entities": 10_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Spawn { n: param(p, "entities") }),
        },
        Case {
            id: "ecs.iterate",
            title: "move 10k entities: position += velocity · dt (a 2-component join)",
            mechanism: "integra-kernel World::join_mut",
            params: json!({ "entities": 10_000, "moving_every": 1 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Iterate::new(p)),
        },
        Case {
            id: "ecs.iterate_sparse",
            title: "move the half of 10k entities that have a velocity (a join over unequal columns)",
            mechanism: "integra-kernel World::join_mut",
            params: json!({ "entities": 10_000, "moving_every": 2 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Iterate::new(p)),
        },
        Case {
            id: "ecs.get",
            title: "10k lookups of a component by entity id, in random order, in a 10k world (integra's \
                    World::lookup; Bevy's World::get, faster than its cached query here)",
            mechanism: "integra-kernel World::lookup",
            params: json!({ "entities": 10_000, "lookups": 10_000 }),
            agree: Agree::Relative(1e-9),
            integra: |p| Box::new(Get::new(p)),
        },
        Case {
            id: "ecs.insert_remove",
            title: "add then remove a component on 1k entities spread through a 10k world",
            mechanism: "integra-kernel World::insert / remove",
            params: json!({ "entities": 10_000, "toggled": 1_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(InsertRemove::new(p)),
        },
        Case {
            id: "ecs.despawn",
            title: "despawn 1k entities spread through a 10k world",
            mechanism: "integra-kernel World::despawn",
            params: json!({ "entities": 10_000, "despawned": 1_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Despawn::new(p)),
        },
        Case {
            id: "ecs.despawn_wide",
            title: "despawn 1k of 10k entities individually with 32 sparse columns",
            mechanism: "integra-kernel World::despawn",
            params: json!({ "entities": 10_000, "despawned": 1_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Despawn::wide(p, false)),
        },
        Case {
            id: "ecs.despawn_many_wide",
            title: "despawn the same 1k entities as a batch with 32 sparse columns",
            mechanism: "integra-kernel World::despawn_many",
            params: json!({ "entities": 10_000, "despawned": 1_000 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Despawn::wide(p, true)),
        },
        Case {
            id: "ecs.tick",
            title: "one tick of a village-sized world: 3k bodies drift, 300 turrets look up their \
                    targets and fire, ~600 projectiles fly and expire (spawn/despawn churn)",
            mechanism: "integra-kernel Schedule + World",
            params: json!({ "bodies": 3_000, "turrets": 300 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Tick::new(p)),
        },
    ]
}

// ---- spawn ------------------------------------------------------------------------------------

struct Spawn {
    n: usize,
}

impl Workload for Spawn {
    fn run(&mut self) -> f64 {
        let mut world = World::new(schema());
        for i in 0..self.n {
            let e = world.spawn();
            world.insert(e, Position { at: Vec3::new(i as f32, 0.0, 0.0) });
            world.insert(e, Velocity { v: Vec3::new(1.0, 0.0, 0.0) });
            world.insert(e, Health { hp: 100.0, max: 100.0 });
        }
        world.count::<Position>() as f64
    }
}

// ---- iterate ----------------------------------------------------------------------------------

struct Iterate {
    world: World,
}

impl Iterate {
    fn new(p: &Value) -> Iterate {
        Iterate { world: populate(param(p, "entities"), param(p, "moving_every")).0 }
    }
}

impl Workload for Iterate {
    fn run(&mut self) -> f64 {
        let mut moved = 0u32;
        self.world.join_mut::<Position, Velocity>(|_, p, v| {
            p.at += v.v * DT;
            moved += 1;
        });
        moved as f64
    }
}

// ---- get ----------------------------------------------------------------------------------------

struct Get {
    world: World,
    order: Vec<EntityId>,
}

impl Get {
    fn new(p: &Value) -> Get {
        let (world, ids) = populate(param(p, "entities"), 1);
        let mut rng = Rng::new(7);
        let order = (0..param(p, "lookups")).map(|_| ids[rng.below(ids.len())]).collect();
        Get { world, order }
    }
}

impl Workload for Get {
    fn run(&mut self) -> f64 {
        let positions = self.world.lookup::<Position>();
        let mut sum = 0.0f64;
        for &e in &self.order {
            sum += positions.get(e).map_or(0.0, |p| p.at.x as f64);
        }
        sum
    }
}

// ---- insert / remove ----------------------------------------------------------------------------

struct InsertRemove {
    world: World,
    toggled: Vec<EntityId>,
}

impl InsertRemove {
    fn new(p: &Value) -> InsertRemove {
        let (world, ids) = populate(param(p, "entities"), 1);
        let step = ids.len() / param(p, "toggled");
        let toggled = ids.iter().step_by(step).copied().collect();
        InsertRemove { world, toggled }
    }
}

impl Workload for InsertRemove {
    fn run(&mut self) -> f64 {
        for &e in &self.toggled {
            self.world.insert(e, Marker { value: 1 });
        }
        let mut removed = 0u32;
        for &e in &self.toggled {
            removed += self.world.remove::<Marker>(e).is_some() as u32;
        }
        removed as f64
    }
}

// ---- despawn ------------------------------------------------------------------------------------

// Sparse columns span the whole ID range, so a min/max test alone cannot skip them.
fn wide_world(n: usize) -> (World, Vec<EntityId>) {
    #[derive(Clone, Copy, Pod, Zeroable, Serialize, Deserialize)]
    #[repr(transparent)]
    struct Tag<const I: usize>(u32);
    macro_rules! tags {
        ($($i:literal),*) => {{
            $(impl Component for Tag<$i> {
                const NAME: &'static str = concat!("bench.Tag", stringify!($i));
            })*
            let schema = Schema::builder().component::<Position>(integra_kernel::View::Always)
                $(.component::<Tag<$i>>(integra_kernel::View::Always))*;
            let mut world = World::new(Arc::new(schema.build()));
            let ids: Vec<_> = (0..n).map(|_| world.spawn()).collect();
            let mut rng = Rng::new(7);
            for &id in &ids {
                world.insert(id, Position { at: Vec3::ZERO });
                $(if rng.below(16) == 0 { world.insert(id, Tag::<$i>($i)); })*
            }
            (world, ids)
        }};
    }
    tags!(
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
        30, 31
    )
}

struct Despawn {
    step: usize,
    batch: bool,
    template: World,
    ids: Vec<EntityId>,
    ready: Vec<World>,
}

impl Despawn {
    fn new(p: &Value) -> Despawn {
        let n = param(p, "entities");
        let (template, ids) = populate(n, 1);
        Despawn { step: n / param(p, "despawned"), batch: false, template, ids, ready: Vec::new() }
    }

    fn wide(p: &Value, batch: bool) -> Despawn {
        let n = param(p, "entities");
        let (template, ids) = wide_world(n);
        // Both sides receive the same ready list, as when a system expires a set of entities.
        let ids = ids.into_iter().step_by(n / param(p, "despawned")).collect();
        Despawn { step: 1, batch, template, ids, ready: Vec::new() }
    }
}

impl Workload for Despawn {
    fn prepare(&mut self, runs: usize) {
        self.ready.clear();
        self.ready.extend((0..runs).map(|_| self.template.clone()));
    }

    fn run(&mut self) -> f64 {
        let mut world = self.ready.pop().unwrap_or_else(|| self.template.clone());
        if self.batch {
            world.despawn_many(&self.ids);
        } else {
            for &e in self.ids.iter().step_by(self.step) {
                world.despawn(e);
            }
        }
        world.count::<Position>() as f64
    }
}

// ---- a tick -------------------------------------------------------------------------------------

/// A turret's starting state: which body it aims at, and its first cooldown.
pub fn turret(i: usize, bodies: usize) -> (usize, u32) {
    ((i * 7919) % bodies, 1 + (i as u32 % FIRE_EVERY))
}

/// A projectile from `from` at `to`: its velocity.
pub fn aim(from: Vec3, to: Vec3) -> Vec3 {
    (to - from).normalize_or_zero() * PROJECTILE_SPEED
}

/// A body's move: drift, bouncing off the bounds.
pub fn drift(at: &mut Vec3, v: &mut Vec3) {
    *at += *v * DT;
    if at.x.abs() > BOUNDS {
        v.x = -v.x;
    }
    if at.z.abs() > BOUNDS {
        v.z = -v.z;
    }
}

struct Tick {
    schedule: Schedule<u8>,
    world: World,
    input: TickInput<u8>,
}

impl Tick {
    fn new(p: &Value) -> Tick {
        let (bodies, turrets) = (param(p, "bodies"), param(p, "turrets"));
        let (mut world, ids) = populate(bodies, 1);
        let mut rng = Rng::new(2);
        for i in 0..turrets {
            let (target, cooldown) = turret(i, bodies);
            let e = world.spawn();
            let at = Vec3::new(
                rng.range(-BOUNDS as f64, BOUNDS as f64) as f32,
                2.0,
                rng.range(-BOUNDS as f64, BOUNDS as f64) as f32,
            );
            world.insert(e, Position { at });
            world.insert(e, Turret { target: ids[target], cooldown, _pad: 0 });
        }
        let schedule = Schedule::new()
            .add("drift", drift_system)
            .add("fire", fire_system)
            .add("fly", fly_system)
            .add("expire", expire_system)
            .add("regen", regen_system);
        Tick {
            schedule,
            world,
            input: TickInput { tick: 0, events: Vec::new(), ops: Vec::new(), commands: Vec::new(), asks: Vec::new() },
        }
    }
}

impl Workload for Tick {
    fn run(&mut self) -> f64 {
        self.input.tick = self.world.tick();
        self.schedule.run(&mut self.world, &self.input);
        self.world.entity_count() as f64 - 1.0
    }
}

fn drift_system(world: &mut World, _: &TickInput<u8>) {
    world.join_mut::<Position, Velocity>(|_, p, v| drift(&mut p.at, &mut v.v));
}

fn fire_system(world: &mut World, _: &TickInput<u8>) {
    let mut firing = Vec::new();
    for (e, t) in world.iter_mut::<Turret>() {
        t.cooldown -= 1;
        if t.cooldown == 0 {
            t.cooldown = FIRE_EVERY;
            firing.push((e, t.target));
        }
    }
    for (turret, target) in firing {
        let from = world.get::<Position>(turret).expect("a turret has a position").at;
        let Some(to) = world.get::<Position>(target).map(|p| p.at) else { continue };
        let shot = world.spawn();
        world.insert(shot, Position { at: from });
        world.insert(shot, Flight { v: aim(from, to), ticks: PROJECTILE_TICKS });
    }
}

fn fly_system(world: &mut World, _: &TickInput<u8>) {
    world.join_mut::<Position, Flight>(|_, p, f| {
        p.at += f.v * DT;
        f.ticks -= 1;
    });
}

fn expire_system(world: &mut World, _: &TickInput<u8>) {
    let expired: Vec<EntityId> = world.iter::<Flight>().filter(|(_, f)| f.ticks == 0).map(|(e, _)| e).collect();
    world.despawn_many(&expired);
}

fn regen_system(world: &mut World, _: &TickInput<u8>) {
    for (_, h) in world.iter_mut::<Health>() {
        h.hp = (h.hp + 0.1).min(h.max);
    }
}
