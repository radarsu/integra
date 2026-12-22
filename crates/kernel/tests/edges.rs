//! Edges: the rules emit the moments a component changes as signals, compared over each whole
//! step (everything every system did), only for what changed, as it began and ended, with the
//! same keys wherever the same tick is stepped.

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Lamp {
    on: u32,
    /// Changed every tick: a change that is no edge.
    flicker: u32,
}
impl Component for Lamp {
    const NAME: &'static str = "test.Lamp";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Lit {
    lamp: EntityId,
    /// 1 lit, 0 put out, 2 gone, 3 new.
    how: u32,
    _pad: u32,
}
impl Signal for Lit {
    const NAME: &'static str = "test.Lit";
    fn parties(&self) -> [EntityId; 2] {
        [self.lamp, EntityId::NONE]
    }
}

struct Lighting;
impl Edge for Lighting {
    type Of = Lamp;
    fn changed(_: &World, lamp: EntityId, before: Option<&Lamp>, after: Option<&Lamp>, emit: &mut Emits<'_>) {
        let how = match (before, after) {
            (Some(b), Some(a)) if b.on == a.on => return,
            (Some(_), Some(a)) => a.on,
            (Some(_), None) => 2,
            (None, _) => 3,
        };
        emit.emit(Lit { lamp, how, _pad: 0 });
    }
}

/// Every tick flickers every lamp; tick 2 lights the first in one system and a later system
/// puts it out again (no edge over the step); tick 3 lights it; tick 4 takes the second away and
/// brings a third.
fn flicker(world: &mut World, input: &TickInput<()>) {
    let lamps: Vec<EntityId> = world.iter::<Lamp>().map(|(e, _)| e).collect();
    for e in &lamps {
        world.get_mut::<Lamp>(*e).unwrap().flicker += 1;
    }
    if matches!(input.tick, 2 | 3) {
        world.get_mut::<Lamp>(lamps[0]).unwrap().on = 1;
    }
    if input.tick == 4 {
        world.despawn(lamps[1]);
        let third = world.spawn();
        world.insert(third, Lamp::default());
    }
}

fn unlight(world: &mut World, input: &TickInput<()>) {
    if input.tick == 2 {
        let first = world.iter::<Lamp>().next().unwrap().0;
        world.get_mut::<Lamp>(first).unwrap().on = 0;
    }
}

fn plugin(rules: &mut Rules<()>) {
    rules.component::<Lamp>(View::Always).signal::<Lit>().edge::<Lighting>();
    rules.system("flicker", flicker);
    rules.system("unlight", unlight).after("flicker");
}

fn start() -> (World, Schedule<()>) {
    let mut world = World::new(std::sync::Arc::new(Rules::of(&[plugin]).schema()));
    for _ in 0..2 {
        let e = world.spawn();
        world.insert(e, Lamp::default());
    }
    (world, Rules::of(&[plugin]).schedule())
}

#[test]
fn an_edge_is_emitted_over_the_whole_step_and_only_where_it_changed() {
    let (mut world, schedule) = start();
    let names: Vec<&str> = schedule.systems().iter().map(|s| s.name).collect();
    assert_eq!(names, ["edges.before", "flicker", "unlight", "edges"], "kept first, compared last");
    let lamps: Vec<EntityId> = world.iter::<Lamp>().map(|(e, _)| e).collect();
    let mut said = Vec::new();
    for tick in 0..5 {
        schedule.run(&mut world, &TickInput::new(tick));
        said.push(world.emitted::<Lit>().map(|l| (l.lamp, l.how)).collect::<Vec<_>>());
    }
    assert!(said[0].is_empty() && said[1].is_empty(), "a flicker is no edge: {said:?}");
    assert!(said[2].is_empty(), "lit and put out within one step is no edge");
    assert_eq!(said[3], vec![(lamps[0], 1)]);
    let third = world.iter::<Lamp>().last().unwrap().0;
    assert_eq!(said[4], vec![(lamps[1], 2), (third, 3)], "gone and new, in id order");
}

#[test]
fn the_same_tick_emits_the_same_edges_wherever_it_is_stepped() {
    let (mut world, schedule) = start();
    for tick in 0..3 {
        schedule.run(&mut world, &TickInput::new(tick));
    }
    // A copy of the world (no kept columns of its own) steps the same tick to the same signals.
    let mut copy = world.clone();
    schedule.run(&mut world, &TickInput::new(3));
    schedule.run(&mut copy, &TickInput::new(3));
    let keys = |w: &World| w.signals().iter().map(|s| s.key).collect::<Vec<_>>();
    assert_eq!(keys(&world).len(), 1);
    assert_eq!(keys(&world), keys(&copy));
    assert_eq!(world.snapshot(), copy.snapshot());
}

/// Tick 1 puts away the last lamp, in id order, and brings none after it.
fn put_away(world: &mut World, input: &TickInput<()>) {
    if input.tick == 1 {
        let last = world.iter::<Lamp>().last().unwrap().0;
        world.despawn(last);
    }
}

fn putting_away(rules: &mut Rules<()>) {
    rules.component::<Lamp>(View::Always).signal::<Lit>().edge::<Lighting>();
    rules.system("put_away", put_away);
}

#[test]
fn the_last_entity_to_lose_the_component_is_an_edge_too() {
    let mut world = World::new(std::sync::Arc::new(Rules::of(&[putting_away]).schema()));
    let lamps: Vec<EntityId> = (0..2).map(|_| world.spawn()).collect();
    for &lamp in &lamps {
        world.insert(lamp, Lamp::default());
    }
    let schedule = Rules::of(&[putting_away]).schedule();
    schedule.run(&mut world, &TickInput::new(0));
    assert!(world.signals().is_empty(), "nothing changed");
    schedule.run(&mut world, &TickInput::new(1));
    let said: Vec<(EntityId, u32)> = world.emitted::<Lit>().map(|l| (l.lamp, l.how)).collect();
    assert_eq!(said, vec![(lamps[1], 2)], "gone, with nothing after it");
}
