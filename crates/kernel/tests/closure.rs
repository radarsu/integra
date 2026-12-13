//! The closure (`integra_kernel::closure`): a world holds the definitions its state names, those
//! name in turn, and nothing else; a curator changes that between ticks with one recorded op.

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Spell {
    power: f32,
    then: DefId,
}
impl Component for Spell {
    const NAME: &'static str = "test.Spell";
}
impl Def for Spell {
    fn needs(&self, _: DefId, needs: &mut Needs) {
        needs.add::<Spell>(self.then);
    }
}

/// Something in the world that names a spell.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Wand {
    spell: DefId,
}
impl Component for Wand {
    const NAME: &'static str = "test.Wand";
}

/// A resource that names a spell (the world's own).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Shelf {
    spell: DefId,
}
impl Component for Shelf {
    const NAME: &'static str = "test.Shelf";
}

/// The game's files: fire leads to ice, ice back to fire (a loop), wind to nothing.
fn library(id: DefId) -> Option<Draft<Spell>> {
    let (key, power, then) = [("fire", 1.0, "ice"), ("ice", 2.0, "fire"), ("wind", 3.0, ""), ("bolt", 4.0, "")]
        .into_iter()
        .find(|(key, _, _)| DefId::of(key) == id)?;
    let then = if then.is_empty() { DefId::NONE } else { DefId::of(then) };
    Some(Draft { key: key.into(), provenance: Provenance::Data, row: Spell { power, then }, source: format!("{{\"power\": {power}}}") })
}

/// A record names spells by their keys, one per line.
fn arrival(record: &Record, needs: &mut Needs) {
    for key in std::str::from_utf8(&record.0).unwrap_or_default().lines() {
        needs.add::<Spell>(DefId::of(key));
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Nothing(u8);

struct Toy;

impl Game for Toy {
    type Command = Nothing;
    const NAME: &'static str = "toy";
    const TICK_HZ: u32 = 20;

    fn schema() -> Schema {
        Schema::builder()
            .needs::<Wand>(|w, needs| needs.add::<Spell>(w.spell))
            .definitions::<Spell>(library)
            .component::<Wand>(View::Always)
            .needs::<Shelf>(|s, needs| needs.add::<Spell>(s.spell))
            .component::<Shelf>(View::Always)
            .arrival_needs(arrival)
            .build()
    }
    fn schedule() -> Schedule<Nothing> {
        Schedule::new()
    }
    fn init(_: &mut World, _: u64) {}
    fn last_commands(_: &World) -> Vec<ActorCommand<Nothing>> {
        Vec::new()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Nothing>> {
        unimplemented!()
    }
}

fn keys(world: &World) -> Vec<String> {
    let mut keys: Vec<String> = world.defs::<Spell>().entries().map(|(d, _)| d.key.to_string()).collect();
    keys.sort();
    keys
}

fn wand(p: &mut Partition<Toy>, spell: &str) -> EntityId {
    let e = p.world_mut().spawn();
    p.world_mut().insert(e, Wand { spell: DefId::of(spell) });
    e
}

/// Step with what the curator says (and nothing else).
fn step(p: &mut Partition<Toy>, curator: &mut Curator, arrivals: &[&Record]) -> Option<Op> {
    let op = curator.op(p.world(), arrivals);
    let mut input = TickInput::new(p.tick());
    input.ops.extend(op.clone());
    let reports = p.step_reporting(&input);
    assert!(reports.iter().all(Result::is_ok), "{reports:?}");
    op
}

#[test]
fn a_world_needs_what_its_state_names_and_what_that_names() {
    let mut p = Partition::<Toy>::new(0);
    assert!(p.world().needed(|_| {}).wanted[0].is_empty());
    wand(&mut p, "fire");
    let needed = p.world().needed(|_| {});
    let wanted: Vec<DefId> = needed.wanted[0].iter().copied().collect();
    let mut expected = vec![DefId::of("fire"), DefId::of("ice")];
    expected.sort();
    assert_eq!(wanted, expected, "fire, and ice that fire names (and the loop back ends)");
    assert_eq!(needed.incoming.len(), 2);
    assert!(needed.missing.is_empty());

    wand(&mut p, "nothing-at-all");
    let missing = p.world_mut().fill_definitions();
    assert_eq!(missing, vec![("test.Spell", DefId::of("nothing-at-all"))]);
    assert_eq!(keys(p.world()), ["fire", "ice"]);
    assert!(p.world().needed(|_| {}).incoming.is_empty(), "filled: nothing more to put in");
}

#[test]
fn a_curator_puts_in_what_comes_to_be_needed_and_takes_away_what_stays_unneeded() {
    let mut p = Partition::<Toy>::new(0);
    let mut curator = Curator::new(3);
    assert!(step(&mut p, &mut curator, &[]).is_none(), "nothing needed, nothing done");

    let w = wand(&mut p, "wind");
    let op = step(&mut p, &mut curator, &[]).expect("wind comes in");
    assert!(op.args.contains("\"wind\"") && op.args.contains("\"source\""), "{}", op.args);
    assert_eq!(keys(p.world()), ["wind"]);
    assert!(step(&mut p, &mut curator, &[]).is_none(), "held: nothing more");

    // A made-up spell of the world's own stays for good.
    let own = Draft { key: "mine".into(), provenance: Provenance::World, row: Spell { power: 9.0, then: DefId::NONE }, source: "{}".into() };
    p.world_mut().put_defs([own]).unwrap();

    p.world_mut().despawn(w);
    for _ in 0..3 {
        assert!(step(&mut p, &mut curator, &[]).is_none(), "within the grace, kept");
    }
    // Stepping back in within the grace costs nothing.
    let w = wand(&mut p, "wind");
    assert!(step(&mut p, &mut curator, &[]).is_none());
    p.world_mut().despawn(w);
    for _ in 0..3 {
        assert!(step(&mut p, &mut curator, &[]).is_none());
    }
    let op = step(&mut p, &mut curator, &[]).expect("past the grace, wind goes");
    assert!(op.args.contains("\"remove\":[{"), "{}", op.args);
    assert_eq!(keys(p.world()), ["mine"], "its own stays");
}

#[test]
fn an_arrival_brings_what_its_record_names_before_it_joins() {
    let mut p = Partition::<Toy>::new(0);
    let mut curator = Curator::new(100);
    let record = Record(b"bolt\nfire".to_vec());
    step(&mut p, &mut curator, &[&record]).expect("its spells come in with it");
    assert_eq!(keys(p.world()), ["bolt", "fire", "ice"]);
}

#[test]
fn the_op_replays_without_the_library() {
    let mut p = Partition::<Toy>::new(0);
    let mut curator = Curator::new(0);
    wand(&mut p, "fire");
    let op = curator.op(p.world(), &[]).expect("fire and ice come in");
    // Another world of the same state, given the recorded op (as a replay is).
    let mut replay = p.clone();
    let mut input = TickInput::new(p.tick());
    input.ops.push(op);
    p.step(&input);
    replay.step(&input);
    assert_eq!(p.hash(), replay.hash());
    assert_eq!(keys(replay.world()), ["fire", "ice"]);
    assert_eq!(replay.world().defs::<Spell>().by_key("ice").unwrap().1.then, DefId::of("fire"));

    let bad = Op::new(integra_kernel::closure::OP, &serde_json::json!({ "put": [{ "table": "test.Spell", "key": "x", "row": "zz", "source": "" }] }), None);
    let mut input = TickInput::new(p.tick());
    input.ops.push(bad);
    let before = p.world().tables_root();
    assert!(p.step_reporting(&input)[0].is_err());
    assert_eq!(p.world().tables_root(), before, "a refused op changes nothing");
}

#[test]
fn an_absent_id_is_noted() {
    let mut p = Partition::<Toy>::new(0);
    wand(&mut p, "fire");
    p.world_mut().fill_definitions();
    take_misses();
    let defs = p.world().defs::<Spell>();
    assert!(defs.get(DefId::of("fire")).is_some());
    assert!(defs.get(DefId::of("wind")).is_none());
    assert!(defs.get(DefId::NONE).is_none());
    assert!(!defs.contains(DefId::of("bolt")));
    let (misses, more) = take_misses();
    assert_eq!(misses, vec![("test.Spell", DefId::of("wind"))], "only a lookup by an id held nowhere, not none, not a check");
    assert_eq!(more, 0);
}

fn take_misses() -> (Vec<(&'static str, DefId)>, usize) {
    integra_kernel::def::take_misses()
}

#[test]
fn one_definition_needs_what_it_names_with_no_world() {
    let schema = Toy::schema();
    let table = schema.table_index::<Spell>();
    let keys = |needed: &Needed| needed.incoming.iter().map(|(_, _, d)| d.key.clone()).collect::<Vec<_>>();

    let fire = schema.needed_by(table, DefId::of("fire"));
    let mut expected = vec![DefId::of("fire"), DefId::of("ice")];
    expected.sort();
    assert_eq!(fire.wanted[table].iter().copied().collect::<Vec<_>>(), expected, "fire, and ice that fire names (the loop ends)");
    assert_eq!(fire.incoming.len(), 2, "{:?}", keys(&fire));
    assert!(fire.missing.is_empty());

    assert_eq!(keys(&schema.needed_by(table, DefId::of("wind"))), ["wind"], "wind names nothing");

    let nothing = schema.needed_by(table, DefId::of("nothing-at-all"));
    assert!(nothing.incoming.is_empty());
    assert_eq!(nothing.missing, vec![(table, DefId::of("nothing-at-all"))], "no library has it");
}

/// The curator that walks the whole world whenever a column naming definitions was written (what
/// [`Curator`] is held to, op for op): its op's keys put in and taken away, each list in order.
struct Whole {
    grace: u64,
    unneeded: std::collections::BTreeMap<DefId, (String, u64)>,
    seen: Option<(u64, Option<integra_kernel::content::ContentHash>)>,
}

impl Whole {
    fn op(&mut self, world: &World, arrivals: &[&Record]) -> Option<(Vec<String>, Vec<String>)> {
        let now = world.tick();
        let seen = (world.column_stamp(world.schema().index_of::<Wand>()), world.tables_root());
        let mut put = Vec::new();
        if !arrivals.is_empty() || self.seen != Some(seen) {
            self.seen = Some(seen);
            let needed = world.needed(|needs| arrivals.iter().for_each(|record| arrival(record, needs)));
            put = needed.incoming.iter().map(|(_, _, d)| d.key.clone()).collect();
            let mut still = std::collections::BTreeMap::new();
            for (d, _) in world.defs::<Spell>().entries() {
                if d.provenance == Provenance::Data && !needed.wanted[0].contains(&d.id) {
                    let since = self.unneeded.get(&d.id).map_or(now, |(_, since)| *since);
                    still.insert(d.id, (d.key.to_string(), since));
                }
            }
            self.unneeded = still;
        }
        let gone: Vec<(DefId, String)> = self
            .unneeded
            .iter()
            .filter(|(_, (_, since))| now >= since.saturating_add(self.grace))
            .map(|(id, (key, _))| (*id, key.clone()))
            .collect();
        for (id, _) in &gone {
            self.unneeded.remove(id);
        }
        (!put.is_empty() || !gone.is_empty()).then(|| (put, gone.into_iter().map(|(_, key)| key).collect()))
    }
}

/// The keys an op puts in and takes away.
fn keys_of(op: &Op) -> (Vec<String>, Vec<String>) {
    let args: serde_json::Value = serde_json::from_str(&op.args).unwrap();
    let key = |e: &serde_json::Value| e["key"].as_str().unwrap().to_string();
    let keys = |list: &str| args[list].as_array().unwrap().iter().map(key).collect();
    (keys("put"), keys("remove"))
}

#[test]
fn a_curator_reading_only_what_was_written_makes_the_ops_of_one_that_walks_the_world() {
    const SPELLS: [&str; 5] = ["fire", "ice", "wind", "bolt", "nothing-at-all"];
    for (seed, dropped) in [(1, false), (2, false), (3, false), (4, true), (5, true)] {
        let mut p = Partition::<Toy>::new(0);
        let (mut curator, mut whole) = (Curator::new(4), Whole { grace: 4, unneeded: Default::default(), seen: None });
        let mut rng = Random::seeded(seed);
        let mut wands: Vec<EntityId> = Vec::new();
        let mut ops = 0;
        for tick in 0..3000 {
            // Most ticks write the wands and change nothing they name (as a fight writes its
            // monsters); some reorder them, add or drop one, turn one to another spell.
            match rng.below(16) {
                0 => wands.push(wand(&mut p, SPELLS[rng.below(5) as usize])),
                1 if !wands.is_empty() => {
                    let gone = wands.swap_remove(rng.below(wands.len() as u32) as usize);
                    p.world_mut().despawn(gone);
                }
                2 if !wands.is_empty() => {
                    let e = wands[rng.below(wands.len() as u32) as usize];
                    p.world_mut().insert(e, Wand { spell: DefId::of(SPELLS[rng.below(5) as usize]) });
                }
                3 if wands.len() >= 2 => {
                    // Two wands trade spells: the same spells named, in another order.
                    let (a, b) = (wands[0], wands[wands.len() - 1]);
                    let (sa, sb) = (*p.world().get::<Wand>(a).unwrap(), *p.world().get::<Wand>(b).unwrap());
                    p.world_mut().insert(a, sb);
                    p.world_mut().insert(b, sa);
                }
                4 | 5 => {}
                _ => {
                    for &e in &wands {
                        let same = *p.world().get::<Wand>(e).unwrap();
                        p.world_mut().insert(e, same);
                    }
                }
            }
            let record = Record(SPELLS[rng.below(4) as usize].as_bytes().to_vec());
            let arrivals: Vec<&Record> = if rng.below(40) == 0 { vec![&record] } else { Vec::new() };
            let op = curator.op(p.world(), &arrivals);
            let expected = whole.op(p.world(), &arrivals);
            assert_eq!(op.as_ref().map(keys_of), expected, "seed {seed}, tick {tick}");
            ops += usize::from(op.is_some());
            let mut input = TickInput::new(p.tick());
            // A driver that loses an op now and then is answered alike by both.
            if !(dropped && rng.below(3) == 0) {
                input.ops.extend(op);
            }
            assert!(p.step_reporting(&input).iter().all(Result::is_ok));
        }
        assert!(ops > 50, "seed {seed}: the worlds' definitions came and went ({ops} ops)");
    }
}

#[test]
fn named_says_which_entity_names_which_definition() {
    let mut p = Partition::<Toy>::new(0);
    let (a, b, c) = (wand(&mut p, "fire"), wand(&mut p, "fire"), wand(&mut p, "wind"));
    p.world_mut().insert_resource(Shelf { spell: DefId::of("bolt") });
    let none = wand(&mut p, "fire");
    p.world_mut().insert(none, Wand { spell: DefId::NONE });
    let table = p.world().schema().table_index::<Spell>();
    let mut named = Vec::new();
    p.world().named(|entity, table, id| named.push((entity, table, id)));
    assert_eq!(
        named,
        [
            (a, table, DefId::of("fire")),
            (b, table, DefId::of("fire")),
            (c, table, DefId::of("wind")),
            (EntityId::WORLD, table, DefId::of("bolt")),
        ],
        "both wands naming fire, in the order registered, a resource as the world's, none never"
    );
    assert!(p.world().defs::<Spell>().is_empty(), "named is read without putting anything in");
}

#[test]
fn what_is_named_followed_is_what_the_world_needs() {
    let mut p = Partition::<Toy>::new(0);
    wand(&mut p, "fire");
    wand(&mut p, "wind");
    p.world_mut().insert_resource(Shelf { spell: DefId::of("bolt") });
    let seed = |world: &World| {
        let mut named = Vec::new();
        world.named(|_, table, id| named.push((table, id)));
        world.closure_of(|needs| named.iter().for_each(|&(table, id)| needs.add_at(table, id)), false)
    };
    let table = p.world().schema().table_index::<Spell>();

    // Nothing held yet: no library is asked, so fire's ice is not found and every name is missing.
    let bare = seed(p.world());
    assert!(bare.incoming.is_empty());
    let mut missing = vec![(table, DefId::of("fire")), (table, DefId::of("wind")), (table, DefId::of("bolt"))];
    missing.sort();
    assert_eq!(bare.missing, missing);

    p.world_mut().fill_definitions();
    let followed = seed(p.world());
    let needed = p.world().needed(|_| {});
    assert_eq!(followed.wanted, needed.wanted, "what each entity names, followed, is what the world needs");
    assert!(followed.wanted[table].contains(&DefId::of("ice")), "followed through fire, held");
    assert!(followed.missing.is_empty() && followed.incoming.is_empty());

    let ice = p.world().closure_of(|needs| needs.add::<Spell>(DefId::of("ice")), false);
    let mut expected = vec![DefId::of("fire"), DefId::of("ice")];
    expected.sort();
    assert_eq!(ice.wanted[table].iter().copied().collect::<Vec<_>>(), expected, "ice names fire back, and the loop ends");
}

#[test]
fn a_closure_reads_what_the_world_lacks_from_the_library_only_when_asked() {
    let mut p = Partition::<Toy>::new(0);
    wand(&mut p, "wind");
    p.world_mut().fill_definitions();
    let table = p.world().schema().table_index::<Spell>();
    let seed = |needs: &mut Needs| {
        needs.add::<Spell>(DefId::of("wind"));
        needs.add::<Spell>(DefId::of("fire"));
        needs.add::<Spell>(DefId::of("nothing-at-all"));
    };

    let held = p.world().closure_of(seed, false);
    assert!(held.incoming.is_empty());
    let mut missing = vec![(table, DefId::of("fire")), (table, DefId::of("nothing-at-all"))];
    missing.sort();
    assert_eq!(held.missing, missing, "fire is not held, and ice behind it is never reached");

    let read = p.world().closure_of(seed, true);
    let incoming: Vec<&str> = read.incoming.iter().map(|(_, _, d)| d.key.as_str()).collect();
    let mut expected = [(DefId::of("fire"), "fire"), (DefId::of("ice"), "ice")];
    expected.sort();
    assert_eq!(incoming, expected.map(|(_, k)| k), "fire from the library, and ice it names; wind is held");
    assert_eq!(read.missing, vec![(table, DefId::of("nothing-at-all"))], "no library has it");
    assert_eq!(keys(p.world()), ["wind"], "nothing is put in");
}
