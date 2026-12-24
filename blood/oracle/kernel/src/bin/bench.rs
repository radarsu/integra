//! What `kernel/world_bench.blood` measures, on the Rust kernel: the same world, the same work.
use bytemuck::{Pod, Zeroable};
use integra_kernel::{Component, ComponentInfo, EntityId, Owners, Redaction, Schedule, Schema, SnapshotFilter, TickInput, View, ViewCache, World};
use serde::{Deserialize, Serialize};
use std::{hint::black_box, sync::Arc, time::Instant};

macro_rules! component {
    ($name:ident, $text:literal, { $($field:ident: $ty:ty),* }) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        struct $name { $($field: $ty),* }
        impl Component for $name { const NAME: &'static str = $text; }
    };
}
component!(Body, "bench.Body", { x: f32, y: f32, z: f32, vx: f32, vy: f32, vz: f32, heading: f32, lean: f32 });
component!(Look, "bench.Look", { shape: u32, tint: u32, scale: f32, name: u32, badge: u32, face: u32 });
component!(Life, "bench.Life", { left: u32, most: u32 });
component!(Purse, "bench.Purse", { coins: u64, debt: u64 });
component!(Brain, "bench.Brain", { goal: u64, foe: u64, fear: u64, plan: u64, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32 });
component!(Wall, "bench.Wall", { x: f32, y: f32, z: f32, turn: f32, w: f32, h: f32, d: f32, tilt: f32, kind: u32, wear: u32, since: u64 });
component!(Carry, "bench.Carry", { what: u64, count: u64 });
component!(Clock, "bench.Clock", { ticks: u64 });

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<Body>(View::InSight)
            .component::<Look>(View::Always)
            .component::<Life>(View::InSight)
            .component::<Purse>(View::Owner(integra_kernel::Ownership::SELF))
            .component::<Brain>(View::Never)
            .component::<Wall>(View::Always)
            .component::<Carry>(View::InSight)
            .component::<Clock>(View::Always)
            .build(),
    )
}

fn world(n: u64) -> World {
    let mut w = World::new(schema());
    w.insert_resource(Clock::default());
    for i in 0..n {
        let id = w.spawn();
        let (at, few) = (i as f32, i as u32);
        w.insert(id, Body { x: at, y: 0.0, z: -at, vx: 1.0, vy: 0.0, vz: 0.5, heading: 0.0, lean: 0.0 });
        w.insert(id, Look { shape: few % 7, tint: few, scale: 1.0, name: few, badge: few, face: 0 });
        w.insert(id, Life { left: 100, most: 100 });
        if i % 2 == 0 {
            w.insert(id, Wall { x: at, y: 0.0, z: at, turn: 0.0, w: 1.0, h: 1.0, d: 1.0, tilt: 0.0, kind: few % 3, wear: 0, since: i });
        }
        if i % 3 == 0 {
            w.insert(id, Carry { what: i / 2, count: 1 });
            w.insert(id, Brain { goal: i, a: at, b: at, c: at, d: at, e: at, f: at, g: at, h: at, ..Brain::default() });
        }
        if i % 31 == 0 { w.insert(id, Purse { coins: i, debt: 0 }); }
    }
    w
}

fn tick(w: &mut World) {
    let n = 2000;
    let mut i = w.tick() % 20;
    while i < n {
        let id = EntityId(i + 1);
        w.get_mut::<Body>(id).unwrap().x += 0.5;
        let left = &mut w.get_mut::<Life>(id).unwrap().left;
        *left = left.wrapping_sub(1);
        i += 20;
    }
    w.resource_mut::<Clock>().ticks += 1;
    advance(w);
}

/// The least a run of `work` took of a dozen batches.
fn measure(name: &str, mut work: impl FnMut()) {
    let at = Instant::now();
    work();
    let batch = (20_000_000 / at.elapsed().as_nanos().max(1)).clamp(1, 100_000);
    let mut least = f64::MAX;
    for _ in 0..12 {
        let at = Instant::now();
        for _ in 0..batch { work(); }
        least = least.min(at.elapsed().as_nanos() as f64 / batch as f64);
    }
    println!("{name:<24} {least:>12.0} ns");
}


/// A view that hides a tenth of the entities, redacts a fifth and shows the purse of one.
struct Seen { hidden: Vec<EntityId>, redaction: Redaction, owners: Owners }

impl SnapshotFilter for Seen {
    fn entity(&self, id: EntityId) -> bool { self.hidden.binary_search(&id).is_err() }
    fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
        (self.redaction.keeps(info, id) && self.owners.keeps(info, id)).then_some(bytes)
    }
    fn unchanged_column(&self, info: &ComponentInfo) -> bool {
        self.redaction.unchanged_column(info) && self.owners.unchanged_column(info)
    }
    fn hidden(&self) -> Option<&[EntityId]> { Some(&self.hidden) }
    fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
        self.redaction.component_key(info, key);
        self.owners.component_key(info, key);
    }
}

/// What `v` sees at `tick`: who is hidden changes by one entity a tick.
fn seen(v: u64, tick: u64, me: u64) -> Seen {
    let hash = |i: u64| (i * 2_654_435_761 + v * 7919) % 10;
    let mut hidden: Vec<EntityId> = (1..2001).filter(|&i| hash(i) == 0).map(EntityId).collect();
    let turn = EntityId((tick * 13 + v * 7) % 2000 + 1);
    if let Err(at) = hidden.binary_search(&turn) { hidden.insert(at, turn) }
    let redaction = Redaction::of((1..2001).filter(|&i| hash(i) == 1 || hash(i) == 2).map(EntityId));
    Seen { hidden, redaction, owners: Owners::default().with(integra_kernel::Ownership::SELF, EntityId(me * 31 + 1)) }
}

/// What a view of 64 costs each tick, the ticks and the making of what each sees not counted.
fn views(name: &str, sides: u64) {
    let mut w = world(2000);
    let mut caches: Vec<ViewCache> = (0..64).map(|_| ViewCache::default()).collect();
    let mut shared: Vec<ViewCache> = (0..sides).map(|_| ViewCache::default()).collect();
    let mut least = f64::MAX;
    for round in 0..200u64 {
        tick(&mut w);
        let of_sides: Vec<Seen> = (0..sides).map(|s| seen(s, round, 0)).collect();
        let seen: Vec<Seen> = (0..64).map(|v| seen(if sides > 0 { v % sides } else { v }, round, v)).collect();
        let at = Instant::now();
        for (side, cache) in of_sides.iter().zip(&mut shared) { w.view_sections(side, cache); }
        for (v, (seen, cache)) in seen.iter().zip(&mut caches).enumerate() {
            let shared = (sides > 0).then(|| &shared[v % sides.max(1) as usize]);
            black_box(w.shared_snapshot(seen, shared, cache));
        }
        least = least.min(at.elapsed().as_nanos() as f64 / 64.0);
    }
    println!("{name:<24} {least:>12.0} ns a viewer");
}

fn main() {
    let w = world(2000);
    measure("snapshot", || { black_box(w.snapshot()); });
    let mut w = world(2000);
    measure("tick", || tick(&mut w));
    let mut w = world(2000);
    measure("tick_and_hash", || { tick(&mut w); black_box(w.state_hash()); });
    let mut w = world(2000);
    let mut other = w.clone();
    measure("tick_and_become", || { tick(&mut w); other.clone_from(&w); });
    let mut w = world(2000);
    measure("hash_all", || {
        for (_, b) in w.iter_mut::<Body>() { black_box(b); break }
        for (_, b) in w.iter_mut::<Look>() { black_box(b); break }
        for (_, b) in w.iter_mut::<Life>() { black_box(b); break }
        for (_, b) in w.iter_mut::<Purse>() { black_box(b); break }
        for (_, b) in w.iter_mut::<Brain>() { black_box(b); break }
        for (_, b) in w.iter_mut::<Wall>() { black_box(b); break }
        for (_, b) in w.iter_mut::<Carry>() { black_box(b); break }
        black_box(w.state_hash());
    });
    let mut w = world(10_000);
    measure("each_mut", || for (_, b) in w.iter_mut::<Body>() { b.x += b.vx * 0.016; });
    measure("join_dense", || w.join_mut::<Body, Life>(|_, b, l| b.y += b.vx * l.left as f32));
    measure("join_half", || w.join_mut::<Body, Wall>(|_, b, l| b.y += b.vx * l.h));

    // A world the same as another with no stamp in common, and one a tick on from it.
    let mut w = world(2000);
    let mut same = World::new(schema());
    same.restore(w.snapshot().as_bytes()).unwrap();
    let before = w.sections(None);
    measure("holds_all", || assert!(black_box(same.holds(&before))));
    tick(&mut w);
    same.restore(w.snapshot().as_bytes()).unwrap();
    measure("differences_tick", || assert_eq!(black_box(w.differences(&before)).columns.len(), 3));
    let mut apart = World::new(schema());
    apart.restore(w.snapshot().as_bytes()).unwrap();
    measure("differences_all", || assert_eq!(black_box(apart.differences(&before)).columns.len(), 3));
    let mut sections = w.sections(None);
    measure("tick_and_sections", || { tick(&mut w); sections = w.sections(Some(&sections)); });
    views("view_alone", 0);
    views("view_of_a_side", 4);
}

/// On to the next tick: only a step moves the clock.
fn advance(w: &mut World) {
    Schedule::<()>::new().run(w, &TickInput::new(w.tick()));
}
