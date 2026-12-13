//! `bevy_ecs`: the same entity work as `cases::ecs`, with Bevy's archetypal storage, its queries,
//! commands and a single-threaded schedule.

use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryState;
use bevy_ecs::schedule::SingleThreadedExecutor;
use bevy_math::Vec3;
use bevy_reflect::Reflect;
use bevy_reflect::std_traits::ReflectDefault;
use serde_json::Value;

use crate::cases::ecs::{self as int, DT, FIRE_EVERY, PROJECTILE_TICKS};
use crate::{Rng, Workload, param};

#[derive(Component, Reflect, Clone, Copy, Default, Debug, PartialEq)]
#[reflect(Component, Default)]
pub struct Position(pub Vec3);

#[derive(Component, Reflect, Clone, Copy, Default, Debug, PartialEq)]
#[reflect(Component, Default)]
pub struct Velocity(pub Vec3);

#[derive(Component, Reflect, Clone, Copy, Default, Debug, PartialEq)]
#[reflect(Component, Default)]
pub struct Health {
    pub hp: f32,
    pub max: f32,
}

#[derive(Component, Clone, Copy, Default)]
pub struct Marker(pub u32);

#[derive(Component, Clone, Copy)]
pub struct Turret {
    pub target: Entity,
    pub cooldown: u32,
}

#[derive(Component, Clone, Copy)]
pub struct Flight {
    pub v: Vec3,
    pub ticks: u32,
}

fn v(v: integra_kernel::math::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// The same world as `cases::ecs::populate`.
pub fn populate(n: usize, moving_every: usize) -> (World, Vec<Entity>) {
    let mut world = World::new();
    let mut rng = Rng::new(1);
    let mut ids = Vec::with_capacity(n);
    for i in 0..n {
        let (at, vel, health) = int::body(i, &mut rng);
        let health = Health { hp: health.hp, max: health.max };
        let e = if i % moving_every == 0 {
            world.spawn((Position(v(at)), Velocity(v(vel)), health)).id()
        } else {
            world.spawn((Position(v(at)), health)).id()
        };
        ids.push(e);
    }
    (world, ids)
}

pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    Some(match id {
        "ecs.spawn" => Box::new(Spawn { n: param(p, "entities") }),
        "ecs.iterate" | "ecs.iterate_sparse" => Box::new(Iterate::new(p)),
        "ecs.get" => Box::new(Get::new(p)),
        "ecs.insert_remove" => Box::new(InsertRemove::new(p)),
        "ecs.despawn" => Box::new(Despawn::new(p)),
        "ecs.tick" => Box::new(Tick::new(p)),
        _ => return None,
    })
}

struct Spawn {
    n: usize,
}

impl Workload for Spawn {
    fn run(&mut self) -> f64 {
        let mut world = World::new();
        for i in 0..self.n {
            world.spawn((Position(Vec3::new(i as f32, 0.0, 0.0)), Velocity(Vec3::X), Health { hp: 100.0, max: 100.0 }));
        }
        world.query::<&Position>().iter(&world).len() as f64
    }
}

struct Iterate {
    world: World,
    query: QueryState<(&'static mut Position, &'static Velocity)>,
}

impl Iterate {
    fn new(p: &Value) -> Iterate {
        let (mut world, _) = populate(param(p, "entities"), param(p, "moving_every"));
        let query = world.query();
        Iterate { world, query }
    }
}

impl Workload for Iterate {
    fn run(&mut self) -> f64 {
        let mut moved = 0u32;
        for (mut p, v) in self.query.iter_mut(&mut self.world) {
            p.0 += v.0 * DT;
            moved += 1;
        }
        moved as f64
    }
}

/// Random access the faster of Bevy's two ways: `World::get` (a cached `QueryState::get` measured
/// slower here, so it is not the reference).
struct Get {
    world: World,
    order: Vec<Entity>,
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
        let mut sum = 0.0f64;
        for &e in &self.order {
            sum += self.world.get::<Position>(e).map_or(0.0, |p| p.0.x as f64);
        }
        sum
    }
}

struct InsertRemove {
    world: World,
    toggled: Vec<Entity>,
}

impl InsertRemove {
    fn new(p: &Value) -> InsertRemove {
        let (world, ids) = populate(param(p, "entities"), 1);
        let step = ids.len() / param(p, "toggled");
        InsertRemove { world, toggled: ids.iter().step_by(step).copied().collect() }
    }
}

impl Workload for InsertRemove {
    fn run(&mut self) -> f64 {
        for &e in &self.toggled {
            self.world.entity_mut(e).insert(Marker(1));
        }
        let mut removed = 0u32;
        for &e in &self.toggled {
            let mut entity = self.world.entity_mut(e);
            removed += entity.contains::<Marker>() as u32;
            entity.remove::<Marker>();
        }
        removed as f64
    }
}

struct Despawn {
    n: usize,
    despawned: usize,
    ready: Vec<(World, Vec<Entity>)>,
}

impl Despawn {
    fn new(p: &Value) -> Despawn {
        Despawn { n: param(p, "entities"), despawned: param(p, "despawned"), ready: Vec::new() }
    }
}

impl Workload for Despawn {
    fn prepare(&mut self, runs: usize) {
        // Bevy has no world clone: build each world afresh (untimed).
        self.ready.clear();
        self.ready.extend((0..runs).map(|_| populate(self.n, 1)));
    }

    fn run(&mut self) -> f64 {
        let (mut world, ids) = self.ready.pop().unwrap_or_else(|| populate(self.n, 1));
        for &e in ids.iter().step_by(self.n / self.despawned) {
            world.despawn(e);
        }
        world.query::<&Position>().iter(&world).len() as f64
    }
}

// ---- a tick -------------------------------------------------------------------------------------

struct Tick {
    world: World,
    schedule: Schedule,
    count: QueryState<&'static Position>,
}

impl Tick {
    fn new(p: &Value) -> Tick {
        let (bodies, turrets) = (param(p, "bodies"), param(p, "turrets"));
        let (mut world, ids) = populate(bodies, 1);
        let mut rng = Rng::new(2);
        for i in 0..turrets {
            let (target, cooldown) = int::turret(i, bodies);
            let at = Vec3::new(
                rng.range(-int::BOUNDS as f64, int::BOUNDS as f64) as f32,
                2.0,
                rng.range(-int::BOUNDS as f64, int::BOUNDS as f64) as f32,
            );
            world.spawn((Position(at), Turret { target: ids[target], cooldown }));
        }
        let mut schedule = Schedule::default();
        schedule.set_executor(SingleThreadedExecutor::new());
        schedule.add_systems((drift, fire, fly, expire, regen).chain());
        let count = world.query();
        Tick { world, schedule, count }
    }
}

impl Workload for Tick {
    fn run(&mut self) -> f64 {
        self.schedule.run(&mut self.world);
        self.count.iter(&self.world).len() as f64
    }
}

/// `cases::ecs::drift`, in glam.
fn drift(mut bodies: Query<(&mut Position, &mut Velocity)>) {
    for (mut p, mut vel) in &mut bodies {
        p.0 += vel.0 * DT;
        if p.0.x.abs() > int::BOUNDS {
            vel.0.x = -vel.0.x;
        }
        if p.0.z.abs() > int::BOUNDS {
            vel.0.z = -vel.0.z;
        }
    }
}

fn fire(
    mut commands: Commands,
    mut turrets: Query<(&Position, &mut Turret)>,
    targets: Query<&Position, Without<Turret>>,
) {
    for (p, mut t) in &mut turrets {
        t.cooldown -= 1;
        if t.cooldown == 0 {
            t.cooldown = FIRE_EVERY;
            if let Ok(to) = targets.get(t.target) {
                let v = (to.0 - p.0).normalize_or_zero() * int::PROJECTILE_SPEED;
                commands.spawn((Position(p.0), Flight { v, ticks: PROJECTILE_TICKS }));
            }
        }
    }
}

fn fly(mut shots: Query<(&mut Position, &mut Flight)>) {
    for (mut p, mut f) in &mut shots {
        p.0 += f.v * DT;
        f.ticks -= 1;
    }
}

fn expire(mut commands: Commands, shots: Query<(Entity, &Flight)>) {
    for (e, f) in &shots {
        if f.ticks == 0 {
            commands.entity(e).despawn();
        }
    }
}

fn regen(mut healths: Query<&mut Health>) {
    for mut h in &mut healths {
        h.hp = (h.hp + 0.1).min(h.max);
    }
}
