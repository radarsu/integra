//! Content nodes, definition tables, settings, the closure's curator and documents put through
//! seeded histories, what came of each folded: what `kernel/content_golden_tests.blood` must
//! reproduce. `content bench` times what `kernel/content_bench.blood` times.
use bytemuck::{Pod, Zeroable};
use integra_kernel::content::{self, ContentHash};
use integra_kernel::*;
use integra_math::{hash::Fnv64, random::Rng};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

macro_rules! component {
    ($name:ident, $text:literal, $version:literal, { $($field:ident: $ty:ty),* }) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        struct $name { $($field: $ty),* }
        impl Component for $name { const NAME: &'static str = $text; const VERSION: u32 = $version; }
    };
}
component!(Spell, "golden.Spell", 2, { power: f32, kind: u32, then: DefId, charm: DefId });
component!(Charm, "golden.Charm", 1, { charge: f32, a: DefId, b: DefId });
component!(Rule, "golden.Rule", 1, { a: f32, on: u32 });
component!(Wand, "golden.Wand", 1, { spell: DefId, uses: u32 });
component!(Chest, "golden.Chest", 1, { charm: DefId, spell: DefId });
component!(Shelf, "golden.Shelf", 1, { spell: DefId, uses: u32 });
component!(Page, "golden.Page", 1, { x: i32, z: i32, node: ContentHash });

impl Def for Spell {
    fn needs(&self, _: DefId, needs: &mut Needs) {
        needs.add::<Spell>(self.then);
        needs.add::<Charm>(self.charm);
    }
}
impl Def for Charm {
    fn needs(&self, _: DefId, needs: &mut Needs) {
        needs.all::<Spell>([self.a, self.b]);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place { name: String, x: f32 }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Prices { coins: u32, rate: f64, tint: f32, places: Vec<Place> }
impl Setting for Prices {
    const NAME: &'static str = "golden.Prices";
    const VERSION: u32 = 3;
    const FILE: &'static str = "prices.json";
    fn parse(text: &str) -> Result<Prices, String> { serde_json::from_str(text).map_err(|e| e.to_string()) }
    fn build() -> &'static Prices {
        static BUILD: LazyLock<Prices> = LazyLock::new(|| Prices {
            coins: 5, rate: 0.1, tint: 0.3, places: vec![Place { name: "tea \"house\"\n".into(), x: 1e-7 }],
        });
        &BUILD
    }
}

fn spell_row(i: u32) -> Spell {
    Spell {
        power: i as f32 * 0.3 + 0.1,
        kind: i % 5,
        then: if i % 3 == 0 { DefId::NONE } else { DefId::of(&format!("spell-{}", (i * 7 + 1) % 40)) },
        charm: if i % 4 == 1 { DefId::of(&format!("charm-{}", i % 20)) } else { DefId::NONE },
    }
}
fn spell(i: u32, row: Spell, provenance: Provenance) -> Draft<Spell> {
    let source = format!("{{\"power\": {}, \"says\": \"l{i}\n\t\\é \u{1}\"}}", row.kind);
    Draft { key: format!("spell-{i}"), provenance, row, source }
}
fn charm(i: u32, provenance: Provenance) -> Draft<Charm> {
    let b = if i % 2 == 0 { DefId::NONE } else { DefId::of(&format!("nowhere-{i}")) };
    let row = Charm { charge: i as f32 / 3.0, a: DefId::of(&format!("spell-{}", i * 3 % 40)), b };
    Draft { key: format!("charm-{i}"), provenance, row, source: "{}".into() }
}
fn spells(id: DefId) -> Option<Draft<Spell>> {
    static ALL: LazyLock<BTreeMap<DefId, u32>> =
        LazyLock::new(|| (0..40).map(|i| (DefId::of(&format!("spell-{i}")), i)).collect());
    ALL.get(&id).map(|&i| spell(i, spell_row(i), Provenance::Data))
}
fn charms(id: DefId) -> Option<Draft<Charm>> {
    (0..20).map(|i| charm(i, Provenance::Data)).find(|d| DefId::of(&d.key) == id)
}
fn read_spell(_: &str, text: &str) -> Result<Spell, String> { serde_json::from_str(text).map_err(|e| e.to_string()) }

fn arrival(record: &Record, needs: &mut Needs) {
    for key in std::str::from_utf8(&record.0).unwrap_or_default().lines() { needs.add::<Spell>(DefId::of(key)); }
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
struct Nothing(u8);

fn feature(r: &mut Rules<Nothing>) {
    r.component::<Wand>(View::Always).component::<Chest>(View::Always).component::<Shelf>(View::Always);
    r.component::<Page>(View::Always);
    r.table::<Rule>();
    r.definitions::<Spell>(spells).files("spells", read_spell);
    r.definitions::<Charm>(charms);
    r.setting::<Prices>();
    r.needs::<Wand>(|w, needs| needs.add::<Spell>(w.spell));
    r.needs::<Chest>(|c, needs| { needs.add::<Charm>(c.charm); needs.add::<Spell>(c.spell); });
    r.needs::<Shelf>(|s, needs| needs.add::<Spell>(s.spell));
    r.arrival_needs(arrival);
}
fn rules() -> Rules<Nothing> { Rules::of(&[feature]) }

struct Toy;
impl Game for Toy {
    type Command = Nothing;
    const NAME: &'static str = "golden";
    const TICK_HZ: u32 = 20;
    fn schema() -> Schema { rules().schema() }
    fn schedule() -> Schedule<Nothing> { rules().schedule() }
    fn init(_: &mut World, _: u64) {}
    fn last_commands(_: &World) -> Vec<ActorCommand<Nothing>> { Vec::new() }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Nothing>> { unimplemented!() }
}

fn fold(h: &mut Fnv64, x: ContentHash) { h.write_u64(x.0[0]); h.write_u64(x.0[1]); }
fn some_bytes(rng: &mut Rng, n: u32) -> Vec<u8> { (0..n).map(|_| rng.next_u64() as u8).collect() }

/// The names of random nodes.
fn names() {
    let (mut rng, mut h) = (Rng::seeded(1), Fnv64::new());
    for _ in 0..600 {
        let children: Vec<ContentHash> = (0..rng.below(20)).map(|_| ContentHash([rng.next_u64(), rng.next_u64()])).collect();
        let n = rng.below(700);
        fold(&mut h, content::hash_of(&children, &some_bytes(&mut rng, n)));
    }
    println!("names 0x{:016x}", h.finish());
}

/// Nodes made, received, touched, walked and collected (first: the process's store starts empty).
fn store() {
    let (mut rng, mut h) = (Rng::seeded(2), Fnv64::new());
    let (mut made, mut roots): (Vec<ContentHash>, Vec<ContentHash>) = (Vec::new(), Vec::new());
    let mut dropped = 0;
    for _ in 0..9000 {
        match rng.below(60) {
            0..=2 => {
                let wanted = if made.is_empty() { 0 } else { rng.below(4) };
                let children: Vec<ContentHash> = (0..wanted)
                    .map(|_| made[rng.below(made.len() as u32) as usize])
                    .filter(|&c| content::contains(c))
                    .collect();
                let n = rng.below(40);
                made.push(content::put(&children, some_bytes(&mut rng, n)));
            }
            3 => {
                let bytes = some_bytes(&mut rng, 9);
                let right = rng.below(2) == 0;
                let hash = content::hash_of(&[], if right { &bytes } else { &bytes[1..] });
                h.write_u64(content::receive(hash, &[], bytes).is_ok() as u64);
                if right { made.push(hash) }
            }
            4 if !made.is_empty() => h.write_u64(content::touch(made[rng.below(made.len() as u32) as usize]) as u64),
            5 | 6 if !made.is_empty() => {
                roots = (0..rng.below(5)).map(|_| made[rng.below(made.len() as u32) as usize]).collect();
            }
            7 if !made.is_empty() => {
                let from: Vec<ContentHash> = (0..3).map(|_| made[rng.below(made.len() as u32) as usize]).collect();
                let modulus = rng.below(6) as u64 + 2;
                for (hash, node) in content::missing(&from, |c| c.0[0] % modulus == 0) {
                    fold(&mut h, hash);
                    h.write_u64(node.bytes.len() as u64);
                }
                h.write_u64(content::held_whole(from[0]) as u64);
                h.write_u64(content::reachable(&from).len() as u64);
            }
            _ => { let gone = content::collect(&roots); dropped += gone; h.write_u64(gone as u64); }
        }
        let (nodes, bytes) = content::usage();
        h.write_u64(nodes as u64);
        h.write_u64(bytes as u64);
    }
    println!("store 0x{:016x} {} made, {dropped} dropped", h.finish(), made.len());
}

fn fold_tables(w: &World, h: &mut Fnv64) {
    fold(h, w.tables_root().unwrap_or_default());
    h.write_u64(w.state_hash().0);
    for (d, row) in w.defs::<Spell>().entries() { h.write_u64(d.id.0 as u64); fold(h, d.node); h.write_f32(row.power); }
    for (d, _) in w.defs::<Charm>().entries() { fold(h, d.node); }
    h.write(serde_json::to_string(&*w.setting::<Prices>()).unwrap().as_bytes());
}
fn drawn_spell(rng: &mut Rng) -> Draft<Spell> {
    let i = rng.below(60);
    let mut row = spell_row(i);
    if rng.below(2) == 0 { row.power = rng.range(0.0, 10.0) }
    spell(i, row, if rng.below(4) == 0 { Provenance::World } else { Provenance::Data })
}
fn drawn_prices(rng: &mut Rng) -> Prices {
    Prices {
        coins: rng.below(1000), rate: rng.unit() as f64 * 1e-3, tint: rng.range(-1e14, 1e14),
        places: (0..rng.below(4)).map(|i| Place { name: format!("p{i}/\t\u{7f}"), x: rng.unit() }).collect(),
    }
}
fn drawn_rules(rng: &mut Rng) -> Vec<Rule> { (0..rng.below(5)).map(|on| Rule { a: rng.unit(), on }).collect() }

/// A world's tables retuned every way there is.
fn tables() {
    let schema = Arc::new(Toy::schema());
    println!("fingerprint 0x{:016x} tables 0x{:016x}", schema.fingerprint(), schema.tables_fingerprint());
    let mut w = World::new(schema);
    let (mut rng, mut h) = (Rng::seeded(3), Fnv64::new());
    let file = rules().setting_files().remove(0);
    let files = rules().definition_files().remove(0);
    fold_tables(&w, &mut h);
    for _ in 0..500 {
        match rng.below(14) {
            0 | 1 => { let drafts: Vec<_> = (0..rng.below(6) + 1).map(|_| drawn_spell(&mut rng)).collect(); w.put_defs(drafts).unwrap(); }
            2 => {
                let drafts: Vec<_> = (0..rng.below(4) + 1).map(|_| charm(rng.below(30), Provenance::Data)).collect();
                for id in w.put_defs(drafts).unwrap() { h.write_u64(id.0 as u64); }
            }
            3 => { let ids: Vec<_> = (0..4).map(|_| DefId::of(&format!("spell-{}", rng.below(60)))).collect(); w.remove_defs::<Spell>(&ids); }
            4 => { let kind = rng.below(5); w.edit_defs::<Spell>(|_, row| if row.kind == kind { row.power += 0.25 }); }
            5 => w.edit_defs::<Charm>(|_, _| {}),
            6 => { let rows = drawn_rules(&mut rng); w.set_table(&rows); }
            7 => { let on = rng.below(9); w.edit_table::<Rule>(|rows| rows.push(Rule { a: 0.5, on })); }
            8 => { let prices = drawn_prices(&mut rng); w.set_setting(&prices); }
            9 => {
                let row = drawn_spell(&mut rng);
                let mut rows = serde_json::Map::new();
                rows.insert(row.key.clone(), serde_json::to_value(row.row).unwrap());
                h.write_u64(w.set_table_json("golden.Spell", rows.into()).is_ok() as u64);
            }
            10 => { let rows = drawn_rules(&mut rng); w.set_table_json("golden.Rule", serde_json::to_value(rows).unwrap()).unwrap(); }
            11 => {
                let text = serde_json::to_string(&drawn_prices(&mut rng)).unwrap();
                h.write_u64((file.apply)(&mut w, &text).unwrap() as u64);
                h.write_u64((file.apply)(&mut w, &text[1..]).is_err() as u64);
                if rng.below(3) == 0 { h.write_u64((file.rebuild)(&mut w) as u64); }
            }
            12 => {
                let mut build = Vec::new();
                for i in 0..40 { if rng.below(3) > 0 { let mut row = spell_row(i); if rng.below(4) == 0 { row.power = rng.unit() } build.push(spell(i, row, Provenance::Data)); } }
                let added: Vec<String> = (0..4).map(|_| format!("spell-{}", rng.below(60))).collect();
                let added: Vec<&str> = added.iter().map(String::as_str).collect();
                let changed = w.follow_build(&Defs::from_drafts(build).unwrap(), &added, rng.below(2) == 0).unwrap();
                h.write(changed.join(",").as_bytes());
            }
            _ => {
                let mut texts = Vec::new();
                for i in 0..40 { let mut row = spell_row(i); if rng.below(6) == 0 { row.kind = 7 } texts.push((format!("spell-{i}.json"), serde_json::to_string(&row).unwrap())); }
                if rng.below(4) == 0 { texts.remove(5); }
                let named: Vec<(&str, &str)> = texts.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
                match files.read(&w, &named) {
                    Ok(follow) => h.write(follow.apply(&mut w).unwrap().join(",").as_bytes()),
                    Err(why) => h.write(why.as_bytes()),
                }
                if rng.below(3) == 0 { let build = files.build(&w); h.write(build.apply(&mut w).unwrap().join(",").as_bytes()); }
            }
        }
        w.spawn();
        fold_tables(&w, &mut h);
    }
    println!("tables 0x{:016x} {} spells, {} charms", h.finish(), w.defs::<Spell>().len(), w.defs::<Charm>().len());
    let rows = |keyed: BTreeMap<String, String>| format!("{{{}}}", keyed.iter().map(|(k, r)| format!("\"{k}\":{r}")).collect::<Vec<_>>().join(","));
    let spells = rows(w.defs::<Spell>().entries().map(|(d, r)| (d.key.to_string(), serde_json::to_string(r).unwrap())).collect());
    let mut h = Fnv64::new();
    h.write(spells.as_bytes());
    println!("json 0x{:016x} {} bytes", h.finish(), spells.len());
    let shown = w.inspect(&Filter { components: Vec::new(), entities: vec![EntityId::WORLD] }).to_string();
    let mut h = Fnv64::new();
    h.write(shown.as_bytes());
    println!("inspected 0x{:016x} {} bytes", h.finish(), shown.len());
}

fn fold_needed(needed: &Needed, h: &mut Fnv64) {
    for (table, ids) in needed.wanted.iter().enumerate() { for id in ids { h.write_u64(table as u64); h.write_u64(id.0 as u64); } }
    for (table, _, draft) in &needed.incoming { h.write_u64(*table as u64); h.write(draft.key.as_bytes()); h.write(&draft.row); h.write(draft.source.as_bytes()); }
    for (table, id) in &needed.missing { h.write_u64(*table as u64); h.write_u64(id.0 as u64); }
}

/// A world whose entities come, go and turn to other definitions, curated.
fn curated() {
    let mut p = Partition::<Toy>::new(0);
    p.world_mut().insert_resource(Shelf { spell: DefId::of("spell-7"), uses: 0 });
    let mut curator = Curator::new(6);
    let (mut rng, mut ops, mut worlds, mut asked) = (Rng::seeded(4), Fnv64::new(), Fnv64::new(), Fnv64::new());
    let mut live: Vec<EntityId> = Vec::new();
    let mut made = 0;
    let named = |rng: &mut Rng| DefId::of(&format!("spell-{}", rng.below(44)));
    for tick in 0..2500u32 {
        let w = p.world_mut();
        match rng.below(20) {
            0 => { let e = w.spawn(); w.insert(e, Wand { spell: named(&mut rng), uses: 0 }); live.push(e); }
            1 => { let e = w.spawn(); let charm = DefId::of(&format!("charm-{}", rng.below(22))); w.insert(e, Chest { charm, spell: DefId::NONE }); live.push(e); }
            2 | 3 if !live.is_empty() => { let e = live.swap_remove(rng.below(live.len() as u32) as usize); w.despawn(e); }
            4 if !live.is_empty() => { let e = live[rng.below(live.len() as u32) as usize]; let spell = named(&mut rng); w.insert(e, Wand { spell, uses: 1 }); }
            5 => { let spell = named(&mut rng); w.insert_resource(Shelf { spell, uses: tick }); }
            6 if rng.below(4) == 0 => { let mut own = drawn_spell(&mut rng); own.provenance = Provenance::World; w.put_defs([own]).unwrap(); }
            7 | 8 => {}
            _ => { for (_, wand) in w.iter_mut::<Wand>() { wand.uses += 1; } }
        }
        let record = Record(format!("spell-{}\nspell-{}", rng.below(44), rng.below(44)).into_bytes());
        let arrivals: Vec<&Record> = if rng.below(50) == 0 { vec![&record] } else { Vec::new() };
        let op = curator.op(p.world(), &arrivals);
        let mut input = TickInput::new(p.tick());
        if let Some(op) = op {
            made += 1;
            ops.write(op.args.as_bytes());
            // A driver loses an op now and then.
            if rng.below(5) > 0 { input.ops.push(op); }
        }
        for report in p.step_reporting(&input) { ops.write(report.unwrap().to_string().as_bytes()); }
        worlds.write_u64(p.hash().0);
        if tick % 25 == 0 {
            fold_needed(&p.world().needed(|needs| needs.add::<Charm>(DefId::of("charm-3"))), &mut asked);
            fold_needed(&p.world().closure_of(|needs| needs.add::<Spell>(DefId::of("spell-1")), false), &mut asked);
            p.world().named(|entity, table, id| { asked.write_u64(entity.0); asked.write_u64(table as u64); asked.write_u64(id.0 as u64); });
        }
    }
    let schema = Toy::schema();
    for i in 0..44 { fold_needed(&schema.needed_by(1, DefId::of(&format!("spell-{i}"))), &mut asked); }
    println!("ops 0x{:016x} {made}\nworlds 0x{:016x}\nasked 0x{:016x}", ops.finish(), worlds.finish(), asked.finish());
    let mut filled = World::new(Arc::new(Toy::schema()));
    for i in 0..9 { let e = filled.spawn(); filled.insert(e, Chest { charm: DefId::of(&format!("charm-{i}")), spell: DefId::of("spell-50") }); }
    for (table, id) in filled.fill_definitions() { print!("missing {table} {id:?}; "); }
    println!("filled 0x{:016x}", filled.state_hash().0);
}

/// A world as a document, with every kind of number in it.
fn document() {
    let schema = Arc::new(Schema::builder().component::<Wand>(View::Always).component::<Rule>(View::Always).component::<Page>(View::Always).component::<Shelf>(View::Never).build());
    let mut w = World::new(schema.clone());
    let mut rng = Rng::seeded(5);
    w.insert_resource(Shelf { spell: DefId(9), uses: 3 });
    for i in 0..3000 {
        let e = w.spawn();
        if rng.below(2) == 0 { w.insert(e, Wand { spell: DefId(rng.next_u64() as u32), uses: i }); }
        let a = f32::from_bits(rng.next_u64() as u32);
        w.insert(e, Rule { a: if a.is_finite() { a } else { 0.5 }, on: i });
        if rng.below(9) == 0 { w.insert(e, Page { x: -(i as i32), z: 4, node: ContentHash::NONE }); }
        if rng.below(5) == 0 { w.despawn(e); }
    }
    let text = w.to_document_text();
    let mut h = Fnv64::new();
    h.write(&text);
    println!("document 0x{:016x} {} bytes, state 0x{:016x}", h.finish(), text.len(), w.state_hash().0);
    assert_eq!(World::from_document_text(schema, &text).unwrap().state_hash(), w.state_hash());
}

fn time<R>(what: &str, rounds: u32, mut each: impl FnMut() -> R) {
    let mut best = f64::MAX;
    for _ in 0..12 {
        let from = std::time::Instant::now();
        for _ in 0..rounds { std::hint::black_box(each()); }
        best = best.min(from.elapsed().as_nanos() as f64 / rounds as f64);
    }
    println!("{what}: {best:.1} ns");
}

fn bench() {
    let mut w = World::new(Arc::new(Toy::schema()));
    w.insert_resource(Shelf { spell: DefId::of("spell-1"), uses: 0 });
    w.put_defs((0..300).map(|i| spell(i, spell_row(i), Provenance::Data))).unwrap();
    let ids: Vec<DefId> = w.defs::<Spell>().ids().to_vec();
    let mut s = 1u64;
    let mut at = || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ids[(s >> 33) as usize % ids.len()]
    };
    time("definition by id, its table looked up", 2_000_000, || w.defs::<Spell>().get(at()).unwrap().power);
    let defs = w.defs::<Spell>();
    time("definition by id, its table held", 2_000_000, || defs.get(at()).unwrap().power);

    let mut a = World::new(Arc::new(Toy::schema()));
    for i in 0..5000 { let e = a.spawn(); let node = content::put(&[], vec![i as u8; 64 + i % 200]); a.insert(e, Page { x: i as i32, z: 0, node }); }
    let mut b = a.clone();
    for i in [40u64, 2000, 4000] { let node = content::put(&[], vec![7; 1000 + i as usize]); a.insert(EntityId(i), Page { x: 0, z: 0, node }); }
    let (one, two) = (b.clone(), a.clone());
    let mut turn = false;
    time("a copy in place, 3 of 5000 nodes other", 2000, || { turn = !turn; b.clone_from(if turn { &two } else { &one }) });
    b.clone_from(&one);
    time("a copy in place, nothing other", 200_000, || b.clone_from(&one));

    let mut p = Partition::<Toy>::new(0);
    p.world_mut().insert_resource(Shelf { spell: DefId::of("spell-1"), uses: 0 });
    for i in 0..500u32 { let w = p.world_mut(); let e = w.spawn(); w.insert(e, Wand { spell: DefId::of(&format!("spell-{}", i % 40)), uses: 0 }); let c = w.spawn(); w.insert(c, Chest { charm: DefId::of(&format!("charm-{}", i % 20)), spell: DefId::NONE }); }
    p.world_mut().fill_definitions();
    let mut curator = Curator::new(100);
    curator.op(p.world(), &[]);
    time("the curator, nothing written", 200_000, || curator.op(p.world(), &[]).is_none());
    time("the curator, 500 wands written", 5000, || {
        for (_, wand) in p.world_mut().iter_mut::<Wand>() { wand.uses += 1; }
        curator.op(p.world(), &[]).is_none()
    });
    time("500 wands written", 5000, || { for (_, wand) in p.world_mut().iter_mut::<Wand>() { wand.uses += 1; } });
    time("the curator, the world walked", 2000, || { let mut c = Curator::new(100); c.op(p.world(), &[]).is_none() });
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("bench") { return bench(); }
    store();
    names();
    tables();
    curated();
    document();
}
