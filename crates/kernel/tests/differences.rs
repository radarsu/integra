//! `World::differences` names exactly where a world is not a snapshot's sections: the tick, the id
//! counter, the entities in one list and not the other, and per column the rows that differ.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct A(u32);
impl Component for A {
    const NAME: &'static str = "test.A";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct B(u64);
impl Component for B {
    const NAME: &'static str = "test.B";
}

fn world() -> (World, Vec<EntityId>) {
    let mut world = World::new(Arc::new(Schema::builder().component::<A>(View::Always).component::<B>(View::Always).build()));
    let ids: Vec<EntityId> = (0..4).map(|_| world.spawn()).collect();
    for (i, &e) in ids.iter().enumerate() {
        world.insert(e, A(i as u32));
        if i % 2 == 0 {
            world.insert(e, B(10 * i as u64));
        }
    }
    (world, ids)
}

#[test]
fn a_world_its_sections_hold_has_no_differences() {
    let (world, _) = world();
    let sections = world.sections(None);
    assert!(world.holds(&sections));
    assert!(world.differences(&sections).is_empty());
    // Restored from the bytes elsewhere (other stamps), still none.
    let mut other = World::new(world.schema().clone());
    other.restore(world.snapshot().as_bytes()).unwrap();
    assert!(other.differences(&sections).is_empty());
}

#[test]
fn differences_name_the_rows_entities_and_counter_that_changed() {
    let (mut world, ids) = world();
    let sections = world.sections(None);
    world.get_mut::<A>(ids[1]).unwrap().0 = 99;
    world.remove::<B>(ids[2]);
    world.insert(ids[3], B(7));
    let spawned = world.spawn();
    let d = world.differences(&sections);
    assert!(!world.holds(&sections));
    assert!(!d.tick, "the tick is the same");
    assert!(d.sequence, "an id was handed out");
    assert_eq!(d.entities, vec![spawned]);
    assert_eq!(d.columns, vec![("test.A", vec![ids[1]]), ("test.B", vec![ids[2], ids[3]])]);
}

#[test]
fn adopting_entities_takes_every_row_of_them_and_nothing_else() {
    let (mut state, ids) = world();
    let mut predicted = state.clone();
    // The prediction moved on its own: an entity of its own (ids[0]) and one it only guessed at
    // (ids[1], ids[2]).
    predicted.get_mut::<A>(ids[0]).unwrap().0 = 50;
    predicted.get_mut::<A>(ids[1]).unwrap().0 = 51;
    predicted.remove::<B>(ids[2]);
    // The state says otherwise of those it guessed at.
    state.get_mut::<A>(ids[1]).unwrap().0 = 61;
    state.insert(ids[1], B(62));
    let untouched =
        predicted.column_stamp(predicted.schema().components().iter().position(|c| c.name == "test.A").unwrap());
    predicted.adopt(&state, &[ids[2]]);
    assert_eq!(
        untouched,
        predicted.column_stamp(predicted.schema().components().iter().position(|c| c.name == "test.A").unwrap()),
        "a column whose rows of them already agree keeps its stamp"
    );
    predicted.adopt(&state, &[ids[1], ids[2]]);
    assert_eq!(predicted.get::<A>(ids[1]), Some(&A(61)));
    assert_eq!(predicted.get::<B>(ids[1]), Some(&B(62)), "a row the state has and the prediction did not");
    assert_eq!(predicted.get::<B>(ids[2]), state.get::<B>(ids[2]), "a row the prediction lost, back");
    assert_eq!(predicted.get::<A>(ids[0]), Some(&A(50)), "what was not named stays the prediction's");
    let d = predicted.differences(&state.sections(None));
    assert_eq!(d.columns, vec![("test.A", vec![ids[0]])]);
}
