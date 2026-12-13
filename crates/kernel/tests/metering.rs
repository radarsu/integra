//! A metered step ([`Schedule::run_metered`], [`Partition::step_metered`]) computes exactly what
//! the unmetered one does, and says what each system that ran cost by the clock it is given.

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::*;

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Sum(u64);
impl Component for Sum {
    const NAME: &'static str = "test.Sum";
}

/// What the guarded system waits for.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Marker(u8);
impl Component for Marker {
    const NAME: &'static str = "test.Marker";
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Nothing(u8);

fn grow(world: &mut World, input: &TickInput<Nothing>) {
    let sum = world.resource_mut::<Sum>();
    sum.0 = sum.0.wrapping_mul(6364136223846793005).wrapping_add(input.tick + 1);
}

/// Plants a `Marker` on every third tick and takes it away on the next.
fn plant(world: &mut World, _: &TickInput<Nothing>) {
    match world.tick() % 3 {
        0 => world.insert_resource(Marker(0)),
        1 => {
            world.remove::<Marker>(EntityId::WORLD);
        }
        _ => {}
    }
}

fn marked(world: &mut World, _: &TickInput<Nothing>) {
    world.resource_mut::<Sum>().0 ^= 0xABCD;
    let e = world.spawn();
    world.insert(e, Sum(world.tick()));
}

fn last(world: &mut World, _: &TickInput<Nothing>) {
    world.resource_mut::<Sum>().0 += 1;
}

fn plugin(rules: &mut Rules<Nothing>) {
    rules.component::<Sum>(View::Always).component::<Marker>(View::Always);
    rules.system("grow", grow);
    rules.system("plant", plant).after("grow");
    rules.system("marked", marked).after("plant").when_any::<Marker>();
    rules.system("last", last).after("marked");
}

struct Toy;

impl Game for Toy {
    type Command = Nothing;
    const NAME: &'static str = "metered";
    const TICK_HZ: u32 = 20;

    fn schema() -> Schema {
        Rules::of(&[plugin]).schema()
    }
    fn schedule() -> Schedule<Nothing> {
        Rules::of(&[plugin]).schedule()
    }
    fn init(world: &mut World, seed: u64) {
        world.insert_resource(Sum(seed));
    }
    fn last_commands(_: &World) -> Vec<ActorCommand<Nothing>> {
        Vec::new()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Nothing>> {
        unimplemented!()
    }
}

/// A clock that goes on by `step` every reading.
fn ticking(step: u64) -> impl FnMut() -> u64 {
    let mut now = 1000;
    move || {
        now += step;
        now
    }
}

#[test]
fn the_same_world_metered_or_not() {
    let mut plain = Partition::<Toy>::new(7);
    let mut metered = plain.fork();
    let mut clock = ticking(3);
    let mut costs = StepCosts::default();
    for _ in 0..30 {
        let input = TickInput::new(plain.tick());
        let reports = plain.step_reporting(&input);
        assert_eq!(metered.step_metered(&input, &mut clock, &mut costs), reports);
        assert_eq!(metered.hash(), plain.hash(), "tick {}", plain.tick());
        assert_eq!(metered.snapshot().as_bytes(), plain.snapshot().as_bytes());
        assert_eq!(metered.world().signals(), plain.world().signals());
    }
    assert_eq!(metered.tick(), 30);
}

#[test]
fn every_system_that_ran_and_only_those() {
    let mut partition = Partition::<Toy>::new(7);
    let names: Vec<&str> = partition.schedule().systems().iter().map(|s| s.name).collect();
    assert_eq!(names, ["grow", "plant", "marked", "last"]);
    let mut clock = ticking(5);
    let mut costs = StepCosts::default();
    for tick in 0..6 {
        partition.step_metered(&TickInput::new(tick), &mut clock, &mut costs);
        let ran: Vec<&str> = costs.systems.iter().map(|c| names[c.system]).collect();
        // The marker is there on every third tick when the guarded system's turn comes.
        let expected: &[&str] = if tick % 3 == 0 { &["grow", "plant", "marked", "last"] } else { &["grow", "plant", "last"] };
        assert_eq!(ran, expected, "tick {tick}");
        // One reading when the step begins and one after each system: every cost one step of the
        // clock, no ops so no reading for them, and the costs add up to the whole.
        assert!(costs.systems.iter().all(|c| c.spent == 5));
        assert_eq!(costs.ops, 0);
        assert_eq!(costs.total(), 5 * ran.len() as u64);
        assert_eq!(costs.total(), costs.ops + costs.systems.iter().map(|c| c.spent).sum::<u64>());
    }
}

#[test]
fn a_schedule_alone_is_metered_the_same() {
    let schedule = Toy::schedule();
    let start = Partition::<Toy>::new(3);
    let (mut plain, mut metered) = (start.world().clone(), start.world().clone());
    let mut clock = ticking(1);
    let mut costs = StepCosts::default();
    for tick in 0..9 {
        let input = TickInput::new(tick);
        schedule.run(&mut plain, &input);
        schedule.run_metered(&mut metered, &input, &mut clock, &mut costs);
        assert_eq!(metered.state_hash(), plain.state_hash());
        assert_eq!(costs.began + costs.systems.len() as u64, costs.ended);
    }
}

#[test]
fn names_are_unique_and_the_same_every_time() {
    let names = |schedule: Schedule<Nothing>| schedule.systems().iter().map(|s| s.name).collect::<Vec<_>>();
    let first = names(Toy::schedule());
    assert_eq!(first, names(Toy::schedule()));
    let mut unique = first.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), first.len());
}

#[test]
#[should_panic(expected = "system `grow` is registered twice")]
fn a_name_is_one_systems() {
    let mut rules = Rules::<Nothing>::of(&[plugin]);
    rules.system("grow", last);
}
