//! An audited step ([`Schedule::run_audited`]) computes exactly what the plain one does, and says
//! which columns each system stamped and which of those writes left the column's bytes as they
//! were ([`WriteAudit`]).

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Count(u64);
impl Component for Count {
    const NAME: &'static str = "test.Count";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Since(u64);
impl Component for Since {
    const NAME: &'static str = "test.Since";
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Nothing(u8);

/// Counts every tick: a write that always changes the bytes.
fn count(world: &mut World, _: &TickInput<Nothing>) {
    world.resource_mut::<Count>().0 += 1;
}

/// Writes the value already there through `get_mut`: a write for nothing, every tick.
fn rewrite(world: &mut World, _: &TickInput<Nothing>) {
    let since = world.resource_mut::<Since>();
    since.0 = since.0.max(1);
}

/// The same settled through `put`: never stamped unless it changes.
fn settle(world: &mut World, _: &TickInput<Nothing>) {
    let at = world.resource::<Since>().0;
    world.put_resource(Since(at.max(1)));
}

/// Takes the column to write every tick with `iter_mut` and changes it every other tick.
fn sometimes(world: &mut World, input: &TickInput<Nothing>) {
    for (_, c) in world.iter_mut::<Count>() {
        if input.tick.is_multiple_of(2) {
            c.0 += 10;
        }
    }
}

fn plugin(rules: &mut Rules<Nothing>) {
    rules.component::<Count>(View::Always).component::<Since>(View::Always);
    rules.system("count", count);
    rules.system("rewrite", rewrite).after("count");
    rules.system("settle", settle).after("rewrite");
    rules.system("sometimes", sometimes).after("settle");
}

fn world() -> (Schedule<Nothing>, World) {
    let mut world = World::new(std::sync::Arc::new(Rules::of(&[plugin]).schema()));
    world.insert_resource(Count(0));
    world.insert_resource(Since(1));
    (Rules::of(&[plugin]).schedule(), world)
}

#[test]
fn an_audited_step_leaves_the_world_a_plain_one_does() {
    let (schedule, mut plain) = world();
    let mut audited = plain.clone();
    let mut audit = WriteAudit::new();
    for tick in 0..12 {
        let input = TickInput::new(tick);
        schedule.run(&mut plain, &input);
        schedule.run_audited(&mut audited, &input, &mut audit);
        assert_eq!(audited.state_hash(), plain.state_hash(), "tick {tick}");
        assert_eq!(audited.snapshot().as_bytes(), plain.snapshot().as_bytes());
    }
}

#[test]
fn it_names_every_write_and_those_that_changed_nothing() {
    let (schedule, mut world) = world();
    let systems: Vec<&str> = schedule.systems().iter().map(|s| s.name).collect();
    let columns: Vec<&str> = world.schema().components().iter().map(|c| c.name).collect();
    let mut audit = WriteAudit::new();
    for tick in 0..10 {
        // What is done between steps is no system's.
        world.resource_mut::<Count>().0 += 100;
        schedule.run_audited(&mut world, &TickInput::new(tick), &mut audit);
    }
    let named = |(rule, column, w): (usize, usize, Written)| (systems[rule], columns[column], w.stamped, w.changed);
    let written: Vec<_> = audit.written().map(named).collect();
    assert_eq!(
        written,
        [("count", "test.Count", 10, 10), ("rewrite", "test.Since", 10, 0), ("sometimes", "test.Count", 10, 5),],
        "`settle` puts what is there already: no write at all"
    );
    let idle: Vec<_> = audit.idle().map(named).map(|(s, c, stamped, changed)| (s, c, stamped - changed)).collect();
    assert_eq!(idle, [("rewrite", "test.Since", 10), ("sometimes", "test.Count", 5)]);
}
