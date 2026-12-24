//! A world put through a seeded history, its snapshot bytes and state hash folded after every tick:
//! what `kernel/golden_tests.blood` must reproduce.
use bytemuck::{Pod, Zeroable};
use integra_kernel::{Component, EntityId, Random, Schema, Signal, View, World};
use integra_math::{hash::Fnv64, random::Rng};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

macro_rules! component {
    ($name:ident, $text:literal, $version:literal, { $($field:ident: $ty:ty),* }) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        struct $name { $($field: $ty),* }
        impl Component for $name { const NAME: &'static str = $text; const VERSION: u32 = $version; }
    };
}
component!(Body, "golden.Body", 1, { x: f32, y: f32, z: f32, heading: f32 });
component!(Life, "golden.Life", 2, { left: u32, most: u32 });
component!(Bond, "golden.Bond", 1, { with: u64, since: u64 });
component!(Score, "golden.Score", 1, { spawned: u64, lost: u64 });

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Blow { by: EntityId, of: EntityId, force: f32, pad: f32 }
impl Signal for Blow {
    const NAME: &'static str = "golden.Blow";
    fn parties(&self) -> [EntityId; 2] { [self.by, self.of] }
}

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<Body>(View::Always)
            .component::<Life>(View::InSight)
            .component::<Bond>(View::Never)
            .component::<Score>(View::Always)
            .signal::<Blow>()
            .build(),
    )
}

fn tick(w: &mut World, rng: &mut Rng) {
    for _ in 0..rng.below(6) {
        let id = w.spawn();
        let x = w.resource_mut::<Random>().range(-50.0, 50.0);
        w.insert(id, Body { x, y: 0.0, z: 1.0, heading: 0.5 });
        if rng.below(2) == 0 { w.insert(id, Life { left: 100, most: 100 }); }
        if rng.below(5) == 0 { w.insert(id, Bond { with: id.0 / 2, since: w.tick() }); }
        w.resource_mut::<Score>().spawned += 1;
    }
    let ids: Vec<EntityId> = w.entities().skip(1).collect();
    for _ in 0..rng.below(4) {
        let id = ids[rng.below(ids.len() as u32) as usize];
        match rng.below(5) {
            0 => { if w.despawn(id) { w.resource_mut::<Score>().lost += 1 } }
            1 => { w.remove::<Life>(id); }
            2 => { if w.contains(id) { w.insert(id, Life { left: 7, most: 9 }); } }
            3 => { let more = [id, EntityId(id.0 + 1), EntityId(id.0 + 3)]; let n = w.despawn_many(&more); w.resource_mut::<Score>().lost += n as u64; }
            _ => { w.amend::<Body>(id, |b| b.heading += 0.25); }
        }
    }
    w.join_mut::<Body, Life>(|_, b, l| { b.y += b.heading * 0.125; l.left = l.left.saturating_sub(1); });
    for (_, b) in w.iter_mut::<Body>() { b.x += 0.5 * b.z; }
}

fn main() {
    let schema = schema();
    println!("fingerprint 0x{:016x}", schema.fingerprint());
    let mut w = World::new(schema.clone());
    w.insert_resource(Score::default());
    let mut rng = Rng::seeded(77);
    let (mut bytes, mut hashes) = (Fnv64::new(), Fnv64::new());
    let mut early = None;
    for t in 0..400u64 {
        tick(&mut w, &mut rng);
        let snapshot = w.snapshot();
        bytes.write(snapshot.as_bytes());
        hashes.write_u64(w.state_hash().0);
        assert_eq!(snapshot.hash().unwrap(), w.state_hash());
        if t == 200 { early = Some(snapshot); }
    }
    println!("bytes 0x{:016x}\nhashes 0x{:016x}\nlast 0x{:016x} {} bytes", bytes.finish(), hashes.finish(), w.state_hash().0, w.snapshot().as_bytes().len());
    w.rewind(early.unwrap().as_bytes(), |id| id.0 % 3 == 0).unwrap();
    println!("rewound 0x{:016x}", w.state_hash().0);
    let ids: Vec<EntityId> = (0..900u64).rev().step_by(7).map(EntityId).collect();
    let mut subset = Fnv64::new();
    subset.write(format!("{:?}", w.subset(&ids)).as_bytes());
    println!("subset {} bytes", w.subset(&ids).len());
    let document = w.to_document_text();
    let mut h = Fnv64::new();
    h.write(&document);
    println!("document 0x{:016x} {} bytes", h.finish(), document.len());
}
