//! Keyed definitions (`integra_kernel::def`): a world holds each definition as its own node,
//! named by the stable id of its key; what it holds depends on which definitions it has, never on
//! the order they were put in; and changing one leaves every other definition's node as it was.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::content;
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::serde_json::json;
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
impl Def for Spell {}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Rule(u32);
impl Component for Rule {
    const NAME: &'static str = "test.Rule";
}

fn schema() -> Arc<Schema> {
    Arc::new(Schema::builder().table::<Rule>().definitions::<Spell>(def::no_library).build())
}

fn draft(key: &str, power: f32) -> Draft<Spell> {
    Draft {
        key: key.into(),
        provenance: Provenance::Data,
        row: Spell { power, then: DefId::NONE },
        source: format!("{{\"power\": {power}}}"),
    }
}

#[test]
fn definitions_are_read_by_id_and_key() {
    let mut world = World::new(schema());
    assert!(world.defs::<Spell>().is_empty());
    let ids = world.put_defs([draft("fire", 1.0), draft("ice", 2.0)]).unwrap();
    assert_eq!(ids, vec![DefId::of("fire"), DefId::of("ice")]);
    let defs = world.defs::<Spell>();
    assert_eq!(defs.len(), 2);
    assert_eq!(defs.get(DefId::of("ice")).unwrap().power, 2.0);
    assert_eq!(defs.by_key("fire").unwrap().1.power, 1.0);
    assert!(defs.by_key("water").is_none());
    assert!(defs.get(DefId::NONE).is_none());
    let (def, _) = defs.entry(DefId::of("fire")).unwrap();
    assert_eq!(&*def.key, "fire");
    assert_eq!(def.source(), "{\"power\": 1}");
    assert_eq!(def.provenance, Provenance::Data);
    let ids: Vec<DefId> = defs.iter().map(|(id, _)| id).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "iteration is ordered by id");
    // The dense table beside it is untouched.
    assert!(world.table::<Rule>().is_empty());
}

#[test]
fn what_a_world_holds_does_not_depend_on_the_order_definitions_came_in() {
    let mut a = World::new(schema());
    a.put_defs([draft("fire", 1.0), draft("ice", 2.0), draft("wind", 3.0)]).unwrap();
    let mut b = World::new(schema());
    b.put_defs([draft("wind", 3.0)]).unwrap();
    b.put_defs([draft("ice", 9.0), draft("fire", 1.0)]).unwrap();
    b.put_defs([draft("ice", 2.0)]).unwrap();
    assert_eq!(a.tables_root(), b.tables_root());
    assert_eq!(a.state_hash(), b.state_hash());

    b.remove_defs::<Spell>(&[DefId::of("wind")]);
    let mut c = World::new(schema());
    c.put_defs([draft("ice", 2.0), draft("fire", 1.0)]).unwrap();
    assert_eq!(b.tables_root(), c.tables_root());
}

#[test]
fn changing_one_definition_makes_one_new_definition_node() {
    let mut world = World::new(schema());
    world.put_defs((0..100).map(|i| draft(&format!("spell-{i}"), i as f32))).unwrap();
    let before = content::reachable(&world.tables_root().into_iter().collect::<Vec<_>>());
    world.put_defs([draft("spell-7", 70.0)]).unwrap();
    let after = content::reachable(&world.tables_root().into_iter().collect::<Vec<_>>());
    let new: Vec<_> = after.iter().filter(|(h, _)| !before.iter().any(|(b, _)| b == h)).map(|(h, _)| *h).collect();
    // The definition, its table, and the root of tables.
    assert_eq!(new.len(), 3, "{new:?}");
    assert_eq!(world.defs::<Spell>().by_key("spell-7").unwrap().1.power, 70.0);
}

#[test]
fn two_keys_of_one_id_are_refused_and_change_nothing() {
    // Find two keys whose ids collide.
    let mut seen = std::collections::HashMap::new();
    let (a, b) = (0u64..)
        .find_map(|i| {
            let key = format!("k{i}");
            seen.insert(DefId::of(&key), key.clone()).map(|other| (other, key))
        })
        .unwrap();
    let mut world = World::new(schema());
    world.put_defs([draft(&a, 1.0)]).unwrap();
    let root = world.tables_root();
    let err = world.put_defs([draft("fine", 2.0), draft(&b, 3.0)]).unwrap_err();
    assert!(err.contains(&a) && err.contains(&b), "{err}");
    assert_eq!(world.tables_root(), root);
}

#[test]
fn rows_are_edited_by_key_and_keep_their_sources() {
    let mut world = World::new(schema());
    world.put_defs([draft("fire", 1.0), draft("ice", 2.0)]).unwrap();
    world.set_table_json("test.Spell", json!({ "ice": { "power": 5.0, "then": DefId::of("fire").0 } })).unwrap();
    let defs = world.defs::<Spell>();
    let (def, ice) = defs.entry(DefId::of("ice")).unwrap();
    assert_eq!(ice.power, 5.0);
    assert_eq!(ice.then, DefId::of("fire"));
    assert_eq!(def.source(), "{\"power\": 2}");
    assert!(world.set_table_json("test.Spell", json!({ "water": { "power": 1.0, "then": 0 } })).is_err());
    let json = world.table_json("test.Spell").unwrap();
    assert_eq!(json["fire"]["power"], 1.0);

    let root = world.tables_root();
    world.edit_defs::<Spell>(|_, _| {});
    assert_eq!(world.tables_root(), root, "an edit that changes nothing makes nothing");
    world.edit_defs::<Spell>(|def, row| {
        if &*def.key == "fire" {
            row.power = 4.0
        }
    });
    assert_eq!(world.defs::<Spell>().by_key("fire").unwrap().1.power, 4.0);
}

#[test]
fn a_restored_world_reads_the_same_definitions() {
    let mut world = World::new(schema());
    world.put_defs([draft("fire", 1.0)]).unwrap();
    let snapshot = world.snapshot();
    let mut restored = World::new(schema());
    restored.restore(snapshot.as_bytes()).unwrap();
    assert_eq!(restored.defs::<Spell>().by_key("fire").unwrap().1.power, 1.0);
}

#[test]
fn a_world_follows_the_build_and_keeps_its_own() {
    let mut world = World::new(schema());
    world.put_defs([draft("fire", 1.0), draft("ice", 2.0), draft("wind", 3.0)]).unwrap();
    let own = Draft { provenance: Provenance::World, ..draft("bolt", 4.0) };
    let mine = Draft { provenance: Provenance::World, ..draft("wind", 5.0) };
    world.put_defs([own, mine]).unwrap();
    // The build now: ice changed, fire gone, a new storm, its own bolt and wind.
    let build = Defs::from_drafts([draft("ice", 9.0), draft("storm", 6.0), draft("bolt", 7.0), draft("wind", 3.0)]).unwrap();
    let changed = world.follow_build(&build, &[], false).unwrap();
    assert_eq!(changed, vec!["fire".to_string(), "ice".to_string()]);
    let defs = world.defs::<Spell>();
    assert!(defs.by_key("fire").is_none(), "what the build no longer has is taken away");
    assert_eq!(defs.by_key("ice").unwrap().1.power, 9.0);
    assert!(defs.by_key("storm").is_none(), "only what is added is put in");
    assert_eq!((defs.by_key("bolt").unwrap().1.power, defs.by_key("wind").unwrap().1.power), (4.0, 5.0), "its own kept");
    let changed = world.follow_build(&build, &["storm"], true).unwrap();
    assert_eq!(changed, vec!["bolt".to_string(), "storm".to_string(), "wind".to_string()]);
    let defs = world.defs::<Spell>();
    assert_eq!(defs.by_key("bolt").unwrap().1.power, 7.0, "the build wins");
    assert_eq!(defs.definition(DefId::of("bolt")).unwrap().provenance, Provenance::Data);
    assert_eq!(defs.by_key("storm").unwrap().1.power, 6.0);
    assert!(world.follow_build(&build, &["storm"], true).unwrap().is_empty(), "nothing left to follow");
}
