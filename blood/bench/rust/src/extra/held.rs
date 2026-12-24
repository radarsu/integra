//! A world held, compared and sent (`../../../held.blood`): snapshot, hash, a copy brought up to date, what each viewer
//! is sent of it, that as a delta and back.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use integra_kernel::content::{self, ContentHash};
use integra_kernel::{
    Component, ComponentInfo, EntityId, Owners, Ownership, Record, Redaction, Schedule, Schema, SectionMark, Sections,
    SnapshotFilter, TickInput, View, ViewCache, World,
};
use integra_math::random::Rng;
use integra_protocol::{Cut, Head, ServerMsg, StateCompression, StateDecoder, StateEncoder, Weights, decode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{case, checked, digest, mixed};
use crate::{Case, Workload, param};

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

pub fn cases() -> Vec<Case> {
    let world = || json!({ "entities": 2000, "fingerprint": schema().fingerprint().to_string() });
    let views = |sides: u64| json!({ "entities": 2000, "fingerprint": schema().fingerprint().to_string(), "sides": sides });
    vec![
        case("held.snapshot", "A world of 2,000 written to bytes", "World::snapshot", world(), |p| Box::new(Written(world_of(p)))),
        case("held.hash", "The hash of a world every column of which changed", "World::state_hash", world(), |p| Box::new(HashAll(world_of(p)))),
        case("held.tick_hash", "A tick of a twentieth of a world, and its hash", "World::state_hash", world(), |p| Box::new(TickHash(world_of(p)))),
        case("held.become", "The same tick, and a second world brought up to it", "World::clone_from", world(), |p| {
            let world = world_of(p);
            Box::new(Become { other: world.clone(), world })
        }),
        case("held.holds", "Whether a world is one it shares no stamp with", "World::holds", world(), |p| {
            let world = world_of(p);
            let mut same = World::new(schema());
            same.restore(world.snapshot().as_bytes()).unwrap();
            Box::new(Holds { before: world.sections(None), same })
        }),
        case("held.views", "A tick, and what each of 64 viewers sees of it, each with a sight of its own", "World::shared_snapshot", views(0), |p| Box::new(Views::new(p))),
        case("held.views_sides", "The same for viewers of four sides", "World::view_sections", views(4), |p| Box::new(Views::new(p))),
        case("held.delta_write", "64 states of a world of 2,000 written as deltas", "StateEncoder::encode_cut", json!({}), |_| Box::new(DeltaWrite::new())),
        case("held.delta_read", "The same read", "StateDecoder::decode", json!({}), |_| Box::new(DeltaRead::new())),
        case("held.records", "64 records of 200 bytes read from the wire", "Record", json!({ "records": 64 }), |p| Box::new(Records::new(param(p, "records")))),
        case("held.nodes", "2,000 content nodes made, named and found", "content::put", json!({ "nodes": 2000 }), |p| Box::new(Nodes::new(param(p, "nodes")))),
    ]
}

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::builder()
            .component::<Body>(View::InSight)
            .component::<Look>(View::Always)
            .component::<Life>(View::InSight)
            .component::<Purse>(View::Owner(Ownership::SELF))
            .component::<Brain>(View::Never)
            .component::<Wall>(View::Always)
            .component::<Carry>(View::InSight)
            .component::<Clock>(View::Always)
            .build(),
    )
}

/// Every entity with a body, a look and a life, every other a wall, every third something carried and a brain, every
/// 31st a purse.
fn world_of(p: &Value) -> World {
    let mut w = World::new(schema());
    w.insert_resource(Clock::default());
    for i in 0..param(p, "entities") as u64 {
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
        if i % 31 == 0 {
            w.insert(id, Purse { coins: i, debt: 0 });
        }
    }
    w
}

/// Changes a twentieth of the bodies and lives, others each time.
fn tick(w: &mut World) {
    let n = w.entity_count() as u64 - 1;
    let mut i = w.tick() % 20;
    while i < n {
        let id = EntityId(i + 1);
        w.get_mut::<Body>(id).unwrap().x += 0.5;
        let left = &mut w.get_mut::<Life>(id).unwrap().left;
        *left = left.wrapping_sub(1);
        i += 20;
    }
    w.resource_mut::<Clock>().ticks += 1;
    // Only a step moves the clock.
    Schedule::<()>::new().run(w, &TickInput::new(w.tick()));
}

struct Written(World);
impl Workload for Written {
    fn run(&mut self) -> f64 {
        let bytes = self.0.snapshot();
        let bytes = bytes.as_bytes();
        (bytes.len() as u64 + u64::from(bytes[bytes.len() / 2]) + u64::from(bytes[bytes.len() / 3])) as f64
    }
    fn state(&mut self) -> u64 {
        digest(self.0.snapshot().as_bytes())
    }
}

struct HashAll(World);
impl Workload for HashAll {
    fn run(&mut self) -> f64 {
        fn touched<T: Component + Pod>(w: &mut World, id: u64) {
            std::hint::black_box(w.get_mut::<T>(EntityId(id)).unwrap());
        }
        let w = &mut self.0;
        touched::<Body>(w, 1);
        touched::<Look>(w, 1);
        touched::<Life>(w, 1);
        touched::<Purse>(w, 1);
        touched::<Brain>(w, 1);
        touched::<Wall>(w, 1);
        touched::<Carry>(w, 1);
        checked(w.state_hash().0)
    }
}

struct TickHash(World);
impl Workload for TickHash {
    fn run(&mut self) -> f64 {
        tick(&mut self.0);
        checked(self.0.state_hash().0)
    }
}

struct Become {
    world: World,
    other: World,
}
impl Workload for Become {
    fn run(&mut self) -> f64 {
        tick(&mut self.world);
        self.other.clone_from(&self.world);
        let id = EntityId((self.other.tick() - 1) % 20 + 1);
        f64::from(self.other.get::<Body>(id).unwrap().x) + self.other.tick() as f64
    }
    fn state(&mut self) -> u64 {
        [&self.world, &self.other].into_iter().fold(0, |sum, w| mixed(sum, digest(w.snapshot().as_bytes())))
    }
}

struct Holds {
    before: Sections,
    same: World,
}
impl Workload for Holds {
    fn run(&mut self) -> f64 {
        f64::from(self.same.holds(&self.before))
    }
}

/// A view that hides a tenth of the entities, redacts a fifth and shows the purse of one.
struct Seen {
    hidden: Vec<EntityId>,
    redaction: Redaction,
    owners: Owners,
}

impl SnapshotFilter for Seen {
    fn entity(&self, id: EntityId) -> bool {
        self.hidden.binary_search(&id).is_err()
    }
    fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
        (self.redaction.keeps(info, id) && self.owners.keeps(info, id)).then_some(bytes)
    }
    fn unchanged_column(&self, info: &ComponentInfo) -> bool {
        self.redaction.unchanged_column(info) && self.owners.unchanged_column(info)
    }
    fn hidden(&self) -> Option<&[EntityId]> {
        Some(&self.hidden)
    }
    fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
        self.redaction.component_key(info, key);
        self.owners.component_key(info, key);
    }
}

/// What `v` sees in `round`: who is hidden changes by one entity a round.
fn seen(entities: u64, v: u64, round: u64, me: u64) -> Seen {
    let hash = |i: u64| (i * 2_654_435_761 + v * 7919) % 10;
    let mut hidden: Vec<EntityId> = (1..=entities).filter(|&i| hash(i) == 0).map(EntityId).collect();
    let turn = EntityId((round * 13 + v * 7) % entities + 1);
    if let Err(at) = hidden.binary_search(&turn) {
        hidden.insert(at, turn)
    }
    let redaction = Redaction::of((1..=entities).filter(|&i| hash(i) == 1 || hash(i) == 2).map(EntityId));
    Seen { hidden, redaction, owners: Owners::default().with(Ownership::SELF, EntityId(me * 31 + 1)) }
}

const VIEWERS: u64 = 64;
/// What everyone sees is made beforehand for so many ticks, which then come round again.
const ROUNDS: u64 = 16;

struct Views {
    world: World,
    sides: Vec<Vec<Seen>>,
    own: Vec<Vec<Seen>>,
    shared: Vec<ViewCache>,
    caches: Vec<ViewCache>,
    round: usize,
}

impl Views {
    fn new(p: &Value) -> Views {
        let (entities, sides) = (param(p, "entities") as u64, param(p, "sides") as u64);
        let of = |round: u64, v: u64| seen(entities, if sides > 0 { v % sides } else { v }, round, v);
        Views {
            world: world_of(p),
            sides: (0..ROUNDS).map(|round| (0..sides).map(|s| seen(entities, s, round, 0)).collect()).collect(),
            own: (0..ROUNDS).map(|round| (0..VIEWERS).map(|v| of(round, v)).collect()).collect(),
            shared: (0..sides).map(|_| ViewCache::default()).collect(),
            caches: (0..VIEWERS).map(|_| ViewCache::default()).collect(),
            round: 0,
        }
    }
}

impl Workload for Views {
    fn run(&mut self) -> f64 {
        tick(&mut self.world);
        for (side, cache) in self.sides[self.round].iter().zip(&mut self.shared) {
            self.world.view_sections(side, cache);
        }
        let mut bytes = 0;
        for (v, (seen, cache)) in self.own[self.round].iter().zip(&mut self.caches).enumerate() {
            let shared = (!self.shared.is_empty()).then(|| &self.shared[v % self.shared.len()]);
            let cut = self.world.shared_snapshot(seen, shared, cache);
            let cut = cut.as_bytes();
            bytes += cut.len() as u64 + u64::from(cut[cut.len() / 2]) + u64::from(cut[cut.len() / 3]);
        }
        self.round = (self.round + 1) % ROUNDS as usize;
        bytes as f64
    }
    /// Every byte each viewer was last sent (cut again: the world is as it was then), and the world.
    fn state(&mut self) -> u64 {
        let round = (self.round + ROUNDS as usize - 1) % ROUNDS as usize;
        let world = digest(self.world.snapshot().as_bytes());
        self.own[round].iter().zip(&mut self.caches).enumerate().fold(world, |sum, (v, (seen, cache))| {
            let shared = (!self.shared.is_empty()).then(|| &self.shared[v % self.shared.len()]);
            mixed(sum, digest(self.world.shared_snapshot(seen, shared, cache).as_bytes()))
        })
    }
}

// ---- Deltas ----

const CROWD: usize = 2000;
const SIZES: [usize; 5] = [24, 48, 8, 24, 8];
const STATES: usize = 64;

/// Columns of a world as bytes: seven in ten of its entities move from one state to the next, one in ten is posed
/// anew.
struct Crowd {
    values: Vec<Vec<u8>>,
    tokens: [u64; 5],
    tick: u64,
}

impl Crowd {
    fn new(r: &mut Rng) -> Crowd {
        let values = (0..5)
            .map(|k| {
                (0..CROWD * SIZES[k] / 4)
                    .flat_map(|_| if k < 2 { r.range(-100.0, 100.0).to_bits() } else { r.below(50) }.to_le_bytes())
                    .collect()
            })
            .collect();
        Crowd { values, tokens: [1, 2, 3, 4, 5], tick: 0 }
    }

    fn nudge(&mut self, r: &mut Rng, k: usize, row: usize, i: usize) {
        let at = row * SIZES[k] + i * 4;
        let x = f32::from_le_bytes(self.values[k][at..at + 4].try_into().unwrap()) + r.range(-0.1, 0.1);
        self.values[k][at..at + 4].copy_from_slice(&x.to_le_bytes());
    }

    fn step(&mut self, r: &mut Rng) {
        self.tick += 1;
        self.tokens[0] += 100;
        self.tokens[1] += 100;
        for row in 0..CROWD {
            if r.below(10) < 7 {
                [0, 2, 3, 5].into_iter().for_each(|i| self.nudge(r, 0, row, i));
            }
            if r.below(10) == 0 {
                (0..12).for_each(|i| self.nudge(r, 1, row, i));
            }
        }
    }

    fn cut(&self) -> Arc<Cut> {
        let (mut out, mut marks) = (Vec::new(), Vec::new());
        out.extend(b"INTG");
        out.extend(1u32.to_le_bytes());
        out.extend(7u64.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(self.tick.to_le_bytes());
        out.extend((CROWD as u64 + 1).to_le_bytes());
        out.extend((CROWD as u32 + 1).to_le_bytes());
        (0..=CROWD as u64).for_each(|id| out.extend(id.to_le_bytes()));
        marks.push(SectionMark { end: out.len(), token: 99 });
        out.extend(5u32.to_le_bytes());
        for k in 0..5 {
            out.extend(12u16.to_le_bytes());
            out.extend(b"bench.Column");
            out.extend((k as u32).to_le_bytes());
            out.extend((SIZES[k] as u32).to_le_bytes());
            out.extend((CROWD as u32).to_le_bytes());
            (1..=CROWD as u64).for_each(|id| out.extend(id.to_le_bytes()));
            out.extend(&self.values[k]);
            marks.push(SectionMark { end: out.len(), token: self.tokens[k] });
        }
        Arc::new(Cut::marked(out, marks))
    }
}

fn cuts() -> Vec<Arc<Cut>> {
    let mut r = Rng::seeded(1);
    let mut crowd = Crowd::new(&mut r);
    (0..STATES)
        .map(|_| {
            crowd.step(&mut r);
            crowd.cut()
        })
        .collect()
}

struct DeltaWrite {
    cuts: Vec<Arc<Cut>>,
}

impl DeltaWrite {
    fn new() -> DeltaWrite {
        DeltaWrite { cuts: cuts() }
    }
}

impl Workload for DeltaWrite {
    fn run(&mut self) -> f64 {
        let mut encoder = StateEncoder::new(StateCompression::Lz4);
        let (last, before) = self.cuts.split_last().unwrap();
        let written = before.iter().filter(|c| !encoder.encode_cut(c, Head::default(), &[], None).is_empty()).count();
        // What LZ4 makes of a payload depends on how wide `usize` is: the last is weighed before it.
        let mut weights = Weights::default();
        encoder.encode_cut(last, Head::default(), &[], Some(&mut weights));
        (weights.payload * 100 + written) as f64
    }
}

struct DeltaRead {
    messages: Vec<Vec<u8>>,
}

impl DeltaRead {
    fn new() -> DeltaRead {
        let mut encoder = StateEncoder::new(StateCompression::Lz4);
        DeltaRead { messages: cuts().iter().map(|c| encoder.encode_cut(c, Head::default(), &[], None)).collect() }
    }
}

impl Workload for DeltaRead {
    fn run(&mut self) -> f64 {
        let mut decoder = StateDecoder::default();
        let mut bytes = 0;
        for message in &self.messages {
            let ServerMsg::State(state) = decoder.decode(decode::<ServerMsg>(message).unwrap()).unwrap() else { panic!("no state") };
            bytes += state.snapshot.len();
        }
        bytes as f64
    }
}

// ---- What crosses the wire, and content ----

fn drawn_bytes(r: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| r.next_u64() as u8).collect()
}

struct Records {
    bytes: Vec<u8>,
}

impl Records {
    fn new(n: usize) -> Records {
        let mut r = Rng::seeded(9);
        let records: Vec<Record> = (0..n).map(|_| Record(drawn_bytes(&mut r, 200))).collect();
        Records { bytes: postcard::to_allocvec(&records).unwrap() }
    }
}

impl Workload for Records {
    fn run(&mut self) -> f64 {
        let read: Vec<Record> = postcard::from_bytes(&self.bytes).unwrap();
        read.iter().map(|r| r.0.len() as u64 + u64::from(r.0[7])).sum::<u64>() as f64
    }
    fn state(&mut self) -> u64 {
        let read: Vec<Record> = postcard::from_bytes(&self.bytes).unwrap();
        read.iter().fold(0, |sum, r| mixed(sum, digest(&r.0)))
    }
}

/// Nodes of three children (the ones before them) and 40 bytes, put where they already are: each is hashed and found.
struct Nodes {
    bytes: Vec<Vec<u8>>,
}

impl Nodes {
    fn new(n: usize) -> Nodes {
        let mut r = Rng::seeded(4);
        Nodes { bytes: (0..n).map(|_| drawn_bytes(&mut r, 40)).collect() }
    }
}

impl Workload for Nodes {
    fn run(&mut self) -> f64 {
        let mut last = [ContentHash::default(); 3];
        let mut sum = 0;
        for (i, bytes) in self.bytes.iter().enumerate() {
            let hash = content::put(&last[..i.min(3)], bytes.clone());
            sum = mixed(sum, hash.0[0]);
            last = [hash, last[0], last[1]];
        }
        checked(sum)
    }
    /// Every node as it is kept: its name, its bytes and its children's names.
    fn state(&mut self) -> u64 {
        let mut last = [ContentHash::default(); 3];
        let mut sum = 0;
        for (i, bytes) in self.bytes.iter().enumerate() {
            let hash = content::put(&last[..i.min(3)], bytes.clone());
            let node = content::get(hash).unwrap();
            sum = mixed(mixed(mixed(sum, hash.0[0]), hash.0[1]), digest(&node.bytes));
            sum = node.children.iter().fold(sum, |sum, c| mixed(mixed(sum, c.0[0]), c.0[1]));
            last = [hash, last[0], last[1]];
        }
        sum
    }
}
