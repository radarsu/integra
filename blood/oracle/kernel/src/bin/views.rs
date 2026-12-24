//! A world put through a seeded history while eight viewers are shown it, each in its own way: what
//! `kernel/views_golden_tests.blood` must reproduce of the views, the kept sections, the signals on the
//! wire, the inspections and the memos.
use bytemuck::{Pod, Zeroable};
use integra_kernel::{
    Component, ComponentInfo, EntityId, Filter, Memo, Owners, Ownership, Random, Redaction, Rewrites, Schedule, Schema, Sections,
    Signal, Signals, SnapshotFilter, TickInput, View, ViewCache, World,
};
use integra_math::{hash::Fnv64, random::Rng};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

macro_rules! plain {
    ($name:ident { $($field:ident: $ty:ty),* }) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        struct $name { $($field: $ty),* }
    };
}
macro_rules! component {
    ($name:ident, $text:literal, { $($field:ident: $ty:ty),* }) => {
        plain!($name { $($field: $ty),* });
        impl Component for $name { const NAME: &'static str = $text; }
    };
}
component!(Body, "views.Body", { x: f32, y: f32, z: f32, heading: f32 });
component!(Look, "views.Look", { shape: u32, tint: u32 });
component!(Purse, "views.Purse", { coins: u64, debt: u64 });
component!(Chest, "views.Chest", { gems: u64 });
component!(Secret, "views.Secret", { seed: u64 });
component!(Hand, "views.Hand", { low: u32, high: u32 });
component!(Clock, "views.Clock", { ticks: u64, pace: f32, pad: u32 });
component!(Plot, "views.Plot", { next: u64 });
plain!(Blow { by: EntityId, of: EntityId, force: f32, pad: f32 });
plain!(Coin { who: EntityId, gained: u64 });
plain!(Tally { count: u64 });
impl Signal for Blow {
    const NAME: &'static str = "views.Blow";
    fn parties(&self) -> [EntityId; 2] { [self.by, self.of] }
}
impl Signal for Coin {
    const NAME: &'static str = "views.Coin";
    const OWN: bool = true;
    fn parties(&self) -> [EntityId; 2] { [self.who, EntityId::NONE] }
}
impl Signal for Tally {
    const NAME: &'static str = "views.Tally";
    const PRIVATE: bool = true;
    fn parties(&self) -> [EntityId; 2] { [EntityId::NONE; 2] }
}

const HOME: Ownership = Ownership("home");

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<Body>(View::InSight)
            .component::<Look>(View::Always)
            .component::<Purse>(View::Owner(Ownership::SELF))
            .component::<Chest>(View::Owner(HOME))
            .component::<Secret>(View::Never)
            .component::<Hand>(View::InSight)
            .component::<Clock>(View::Always)
            .component::<Plot>(View::Never)
            .signal::<Blow>()
            .signal::<Coin>()
            .signal::<Tally>()
            .build(),
    )
}

fn tick(w: &mut World, rng: &mut Rng) {
    advance(w);
    for _ in 0..rng.below(5) {
        let id = w.spawn();
        let x = w.resource_mut::<Random>().range(-50.0, 50.0);
        w.insert(id, Body { x, y: 0.1, z: 1.0, heading: 0.5 });
        w.insert(id, Look { shape: rng.below(9), tint: id.0 as u32 });
        if rng.below(3) == 0 { w.insert(id, Purse { coins: id.0 * 3, debt: 0 }); }
        if rng.below(4) == 0 { w.insert(id, Chest { gems: id.0 }); }
        if rng.below(2) == 0 { w.insert(id, Secret { seed: id.0 << 40 }); }
        if rng.below(2) == 0 { w.insert(id, Hand { low: 7, high: 9 }); }
    }
    w.begin_signals();
    let ids: Vec<EntityId> = w.entities().collect();
    let pick = |rng: &mut Rng| ids[rng.below(ids.len() as u32) as usize];
    for _ in 0..rng.below(5) {
        let id = pick(rng);
        if id == EntityId::WORLD { continue }
        match rng.below(8) {
            0 => drop(w.despawn(id)),
            1 => drop(w.remove::<Hand>(id)),
            2 if w.contains(id) => drop(w.insert(id, Purse { coins: rng.below(50) as u64, debt: 1 })),
            3 if w.contains(id) => drop(w.insert(id, Hand { low: rng.below(50), high: 1 })),
            4 if w.contains(id) => drop(w.insert(id, Chest { gems: rng.below(5) as u64 })),
            5 => drop(w.amend::<Body>(id, |b| b.heading += 0.25)),
            6 => {
                let of = pick(rng);
                w.emit(Blow { by: id, of, force: 0.1 * rng.below(20) as f32, pad: 0.0 });
                w.emit(Blow { by: id, of, force: 1.5, pad: 0.0 });
            }
            _ => w.emit(Coin { who: id, gained: rng.below(9) as u64 }),
        }
    }
    if rng.below(3) == 0 { w.emit(Tally { count: ids.len() as u64 }); }
    if rng.below(3) == 0 { for (_, b) in w.iter_mut::<Body>() { b.x += 0.5 * b.z; } }
    let clock = w.resource_mut::<Clock>();
    clock.ticks += 1;
    clock.pace *= 1.01;
}

/// What a viewer is shown: its side's sight with its own over it.
struct Sight { hidden: Vec<EntityId>, redaction: Redaction, owners: Owners, rewrites: Rewrites }

impl SnapshotFilter for Sight {
    fn entity(&self, id: EntityId) -> bool { self.hidden.binary_search(&id).is_err() }
    fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
        if !self.redaction.keeps(info, id) || !self.owners.keeps(info, id) { return None }
        self.rewrites.component(info, id, bytes)
    }
    fn unchanged_column(&self, info: &ComponentInfo) -> bool {
        self.redaction.unchanged_column(info) && self.owners.unchanged_column(info) && self.rewrites.unchanged_column(info)
    }
    fn hidden(&self) -> Option<&[EntityId]> { Some(&self.hidden) }
    fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
        self.redaction.component_key(info, key);
        self.owners.component_key(info, key);
        self.rewrites.component_key(info, key);
    }
}

/// What side `side` sees (2: none, everything).
fn side_sight(w: &World, side: u64) -> Sight {
    let ids: Vec<EntityId> = w.entities().skip(1).collect();
    let mut rewrites = Rewrites::default();
    if side == 2 { return Sight { hidden: Vec::new(), redaction: Redaction::default(), owners: Owners::default(), rewrites } }
    let t = w.tick();
    let hidden = ids.iter().copied().filter(|e| (e.0 * 7 + t / 4 + side * 3) % 6 == 0).collect();
    let redaction = Redaction::of(ids.iter().copied().filter(|e| (e.0 * 5 + t / 3 + side) % 4 == 0));
    let home = ids.iter().copied().find(|e| e.0 % (4 + side) == 1).unwrap_or(EntityId::NONE);
    if side == 0 {
        rewrites.withhold_all::<Hand>();
        for &e in ids.iter().filter(|e| e.0 % 3 == 0) { rewrites.show(e, Hand { low: e.0 as u32, high: 0 }); }
    } else {
        for &e in ids.iter().filter(|e| e.0 % 5 == 0) { rewrites.withhold::<Hand>(e); }
        for &e in ids.iter().filter(|e| e.0 % 7 == 0) {
            if let Some(&b) = w.get::<Body>(e) { rewrites.show(e, Body { heading: 0.0, ..b }); }
        }
    }
    Sight { hidden, redaction, owners: Owners::default().with(HOME, home), rewrites }
}

/// Which side viewer `v` is on, and the entity it plays.
fn side_of(v: u64) -> u64 { if v == 7 { 2 } else { v % 2 } }
fn avatar(w: &World, v: u64) -> EntityId {
    let ids: Vec<EntityId> = w.entities().skip(1).collect();
    if ids.is_empty() { EntityId::NONE } else { ids[(v * 3 + 1) as usize % ids.len()] }
}

fn viewer_sight(w: &World, v: u64) -> Sight {
    let side = side_sight(w, side_of(v));
    let ids: Vec<EntityId> = w.entities().skip(1).collect();
    let me = avatar(w, v);
    let (mut hidden, mut redacted) = (side.hidden, side.redaction.ids().to_vec());
    let mut owners = side.owners.with(Ownership::SELF, me);
    let mut rewrites = Rewrites::over(Arc::new(side.rewrites));
    if v == 3 { hidden.extend(ids.last().copied()); rewrites.show(me, Hand { low: v as u32, high: w.tick() as u32 / 5 }); }
    if v == 5 {
        redacted.extend(ids.first().copied());
        rewrites.withhold_all::<Look>();
        for &e in ids.iter().filter(|e| e.0 % 2 == 0) { rewrites.keep::<Look>(e); }
    }
    if v % 2 == 0 { rewrites.keep::<Hand>(me); }
    if v == 7 { hidden.extend(ids.iter().copied().filter(|e| e.0 % 10 == 7)); owners = owners.with(HOME, me); }
    hidden.sort();
    hidden.dedup();
    Sight { hidden, redaction: Redaction::of(redacted), owners, rewrites }
}

fn print(name: &str, hash: Fnv64) { println!("{name:<12} {:016x}", hash.finish()); }

fn main() {
    let schema = schema();
    println!("fingerprint  {:016x}", schema.fingerprint());
    let mut w = World::new(schema.clone());
    w.insert_resource(Clock { ticks: 0, pace: 1.0, pad: 0 });
    w.insert_resource(Plot { next: 9 });
    let mut rng = Rng::seeded(99);
    let mut caches: Vec<ViewCache> = (0..8).map(|_| ViewCache::default()).collect();
    let mut sides: Vec<ViewCache> = (0..2).map(|_| ViewCache::default()).collect();
    let mut kept: Vec<Sections> = Vec::new();
    let (mut views, mut marks, mut sections, mut differences) = (Fnv64::new(), Fnv64::new(), Fnv64::new(), Fnv64::new());
    let (mut wire, mut told, mut inspected) = (Fnv64::new(), Fnv64::new(), Fnv64::new());
    let (mut sent, mut heard) = (0usize, 0usize);
    for t in 0..300u64 {
        tick(&mut w, &mut rng);
        for (s, cache) in sides.iter_mut().enumerate() { w.view_sections(&side_sight(&w, s as u64), cache); }
        for v in 0..8u64 {
            let sight = viewer_sight(&w, v);
            let shared = sides.get(side_of(v) as usize);
            let snapshot = w.shared_snapshot(&sight, shared, &mut caches[v as usize]);
            assert_eq!(snapshot, w.filtered_snapshot(&sight));
            sent += snapshot.as_bytes().len();
            views.write(snapshot.as_bytes());
            for mark in caches[v as usize].take_marks(snapshot.as_bytes()).unwrap() { marks.write_u64(mark.end as u64); }
            let me = Some(avatar(&w, v)).filter(|e| !e.is_none());
            let mut bytes = Vec::new();
            w.signals().without_private(&schema).own_to(&schema, me).encode(&mut bytes);
            heard += bytes.len();
            wire.write(&bytes);
        }
        assert_eq!(viewer_sight(&w, 0).owners.of(HOME), side_sight(&w, 0).owners.of(HOME));

        let mut bytes = Vec::new();
        w.signals().encode(&mut bytes);
        assert_eq!(Signals::decode(&schema, &bytes).unwrap(), vec![w.signals().clone()]);
        told.write(w.signals().json(&schema).to_string().as_bytes());

        kept.push(w.sections(kept.last()));
        if kept.len() > 4 { kept.remove(0); }
        sections.write(kept[0].to_snapshot().as_bytes());
        let d = w.differences(&kept[0]);
        differences.write_u64(d.tick as u64 + 2 * d.sequence as u64);
        for id in &d.entities { differences.write_u64(id.0); }
        for (name, ids) in &d.columns {
            differences.write(name.as_bytes());
            for id in ids { differences.write_u64(id.0); }
        }

        if t % 10 == 0 {
            let some = vec!["views.Purse".to_string(), "nope".into(), "views.Clock".into(), "views.Body".into()];
            let few = vec![EntityId(0), EntityId(5), EntityId(6), EntityId(21), EntityId(9999)];
            for (components, entities) in [(vec![], vec![]), (some.clone(), vec![]), (vec![], few.clone()), (some, few)] {
                inspected.write(w.inspect(&Filter { components, entities }).to_string().as_bytes());
            }
        }
    }
    print("views", views);
    print("marks", marks);
    print("sections", sections);
    print("differences", differences);
    print("wire", wire);
    print("told", told);
    print("inspected", inspected);
    println!("{sent} bytes sent, {heard} heard, last {:016x}", w.state_hash().0);
    let few = Filter { components: vec![], entities: vec![EntityId(0), w.entities().nth(3).unwrap()] };
    println!("{}", w.inspect(&few));
    let alive = w.entities().nth(1).unwrap();
    println!("{}\n{:?}\n{:?}", w.get_json(alive, "views.Look").unwrap(), w.get_json(alive, "x"), w.get_json(EntityId::WORLD, "views.Look"));
    println!("{:?}", w.set_json(EntityId(1 << 40), "views.Look", serde_json_null()));
    println!("{:?} {:?}", Signals::decode(&schema, &[1, 2]), Signals::decode(&schema, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0]));

    // Which keys a memo makes anew, which it keeps and how many, over keys asked for in phases.
    let memo: Memo<u64, u64> = Memo::new(3);
    let mut memos = Fnv64::new();
    for step in 0..3000u64 {
        let key = rng.below(4 + (step / 500) as u32 * 3) as u64;
        let made = std::cell::Cell::new(0);
        let value = memo.get(key, || { made.set(1); key * 10 });
        memos.write_u64(value + made.get());
        memos.write_u64(memo.kept() as u64);
        for k in 0..20 { memos.write_u64(memo.holds(&k) as u64); }
    }
    println!("memos        {:016x} {} kept", memos.finish(), memo.kept());

    // Numbers of every size, of either width.
    let mut floats = Fnv64::new();
    for _ in 0..20000 {
        let bits = rng.next_u64();
        for x in [serde_json::to_value(f64::from_bits(bits)), serde_json::to_value(f32::from_bits((bits >> 32) as u32))] {
            floats.write(x.unwrap().to_string().as_bytes());
        }
    }
    println!("floats       {:016x}", floats.finish());
}

fn serde_json_null() -> integra_kernel::serde_json::Value { integra_kernel::serde_json::Value::Null }

/// On to the next tick: only a step moves the clock.
fn advance(w: &mut World) {
    Schedule::<()>::new().run(w, &TickInput::new(w.tick()));
}
