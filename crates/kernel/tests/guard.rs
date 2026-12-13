//! A system guarded on a component ([`Placement::when_any`], or any of several:
//! [`Placement::when_any_of`]) runs only on the ticks some entity has one when its turn comes, and
//! skipping it leaves every other system in its place.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

/// Which systems ran, in order: each appends its digit (a resource).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Log(u64);
impl Component for Log {
    const NAME: &'static str = "test.Log";
}

/// What the guarded system waits for.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Marker(u8);
impl Component for Marker {
    const NAME: &'static str = "test.Marker";
}

fn note(world: &mut World, digit: u64) {
    let log = world.resource_mut::<Log>();
    log.0 = log.0 * 10 + digit;
}

fn first(world: &mut World, _: &TickInput<()>) {
    note(world, 1);
}

fn marked(world: &mut World, _: &TickInput<()>) {
    note(world, 2);
}

fn last(world: &mut World, _: &TickInput<()>) {
    note(world, 3);
}

/// Puts a `Marker` down on tick 1, before the guarded system's turn.
fn plant(world: &mut World, _: &TickInput<()>) {
    if world.tick() == 1 {
        let e = world.spawn();
        world.insert(e, Marker(0));
    }
}

fn plugin(rules: &mut Rules<()>) {
    rules.component::<Log>(View::Always).component::<Marker>(View::Always);
    rules.system("first", first);
    rules.system("marked", marked).after("first").when_any::<Marker>();
    rules.system("last", last).after("marked");
}

fn world() -> World {
    let mut world = World::new(Arc::new(Rules::of(&[plugin]).schema()));
    world.insert_resource(Log(0));
    world
}

/// One tick of `schedule`: which systems ran, in order.
fn step(world: &mut World, schedule: &Schedule<()>) -> u64 {
    world.insert_resource(Log(0));
    schedule.run(world, &TickInput::new(world.tick()));
    world.resource::<Log>().0
}

#[test]
fn skipped_while_no_entity_has_the_component() {
    let schedule = Rules::of(&[plugin]).schedule();
    let guard = schedule.systems()[1].guard.expect("`marked` is guarded");
    assert_eq!(guard.components, [Marker::NAME]);
    assert_eq!(step(&mut world(), &schedule), 13);
}

#[test]
fn runs_while_one_does_in_its_place() {
    let schedule = Rules::of(&[plugin]).schedule();
    let mut world = world();
    let e = world.spawn();
    world.insert(e, Marker(0));
    assert_eq!(step(&mut world, &schedule), 123);
}

#[test]
fn follows_the_world_from_tick_to_tick() {
    let schedule = Rules::of(&[plugin]).schedule();
    let mut world = world();
    assert_eq!(step(&mut world, &schedule), 13);
    let e = world.spawn();
    world.insert(e, Marker(0));
    assert_eq!(step(&mut world, &schedule), 123);
    world.remove::<Marker>(e);
    assert_eq!(step(&mut world, &schedule), 13);
}

#[test]
fn asked_when_its_turn_comes() {
    let systems = Rules::of(&[plugin]).schedule();
    let [first, marked, last] = *systems.systems() else { panic!("three systems") };
    let schedule = Schedule::new().push(first).add("plant", plant).push(marked).push(last);
    let mut world = world();
    assert_eq!(step(&mut world, &schedule), 13, "tick 0: no marker yet");
    assert_eq!(step(&mut world, &schedule), 123, "tick 1: planted earlier in the same tick");
}

#[test]
fn the_world_entity_holding_it_as_a_resource_counts() {
    let schedule = Rules::of(&[plugin]).schedule();
    let mut world = world();
    world.insert_resource(Marker(0));
    assert_eq!(step(&mut world, &schedule), 123);
}

#[test]
#[should_panic(expected = "system `marked` already has a guard")]
fn one_guard_a_system() {
    let mut rules = Rules::<()>::of(&[]);
    rules.component::<Log>(View::Always).component::<Marker>(View::Always);
    rules.system("marked", marked).when_any::<Marker>().when_any::<Log>();
}

/// A second marker, for a system that waits for either.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Other(u8);
impl Component for Other {
    const NAME: &'static str = "test.Other";
}

fn either(rules: &mut Rules<()>) {
    rules.component::<Log>(View::Always).component::<Marker>(View::Always).component::<Other>(View::Always);
    rules.system("first", first);
    rules.system("marked", marked).after("first").when_any_of::<(Marker, Other)>();
    rules.system("last", last).after("marked");
}

#[test]
fn any_of_several_lets_it_run() {
    let schedule = Rules::of(&[either]).schedule();
    let guard = schedule.systems()[1].guard.expect("`marked` is guarded");
    assert_eq!(guard.components, [Marker::NAME, Other::NAME]);
    let mut world = World::new(Arc::new(Rules::of(&[either]).schema()));
    assert_eq!(step(&mut world, &schedule), 13, "neither");
    let e = world.spawn();
    world.insert(e, Other(0));
    assert_eq!(step(&mut world, &schedule), 123, "the second");
    world.remove::<Other>(e);
    world.insert(e, Marker(0));
    assert_eq!(step(&mut world, &schedule), 123, "the first");
    world.remove::<Marker>(e);
    assert_eq!(step(&mut world, &schedule), 13, "neither again");
}
