//! Signals are a tick's output, never state: outside snapshots and hashes, holding no entity id,
//! gone at the next step and after a restore, numbered by kind and parties so the same tick
//! stepped twice emits the same keys, and read back exactly as they were written.

use std::sync::Arc;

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
struct Bang {
    by: EntityId,
    power: f32,
    _pad: u32,
}
impl Signal for Bang {
    const NAME: &'static str = "test.Bang";
    fn parties(&self) -> [EntityId; 2] {
        [self.by, EntityId::NONE]
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Word(u32);
impl Signal for Word {
    const NAME: &'static str = "test.Word";
    fn parties(&self) -> [EntityId; 2] {
        [EntityId::NONE; 2]
    }
}

fn schema() -> Arc<Schema> {
    Arc::new(Schema::builder().component::<Count>(View::Always).signal::<Bang>().signal::<Word>().build())
}

/// Counts its ticks, and on every second one bangs twice for the world and says a word.
fn rules(world: &mut World, _: &TickInput<()>) {
    let n = world.resource::<Count>().0 + 1;
    world.insert_resource(Count(n));
    if n.is_multiple_of(2) {
        world.emit(Bang { by: EntityId::WORLD, power: n as f32, _pad: 0 });
        world.emit(Word(n as u32));
        world.emit(Bang { by: EntityId::WORLD, power: -(n as f32), _pad: 0 });
    }
}

fn start() -> (World, Schedule<()>) {
    let mut world = World::new(schema());
    world.insert_resource(Count(0));
    (world, Schedule::new().add("rules", rules))
}

#[test]
fn signals_are_no_state_and_last_one_tick() {
    let (mut world, schedule) = start();
    schedule.run(&mut world, &TickInput::new(0));
    let quiet = world.snapshot();
    let (mut other, _) = start();
    schedule.run(&mut other, &TickInput::new(0));
    schedule.run(&mut world, &TickInput::new(1));
    schedule.run(&mut other, &TickInput::new(1));
    assert_eq!(world.signals().len(), 3, "tick 1 emitted");
    assert_eq!(world.signals().tick(), 1);
    let bangs: Vec<f32> = world.emitted::<Bang>().map(|b| b.power).collect();
    assert_eq!(bangs, vec![2.0, -2.0]);
    assert_eq!(world.emitted::<Word>().map(|w| w.0).collect::<Vec<_>>(), vec![2]);

    // No id was taken, and the bytes are the world's alone.
    assert_eq!(world.entity_count(), 1);
    let mut without = other.clone();
    without.begin_signals();
    assert_eq!(world.snapshot(), without.snapshot(), "signals are in no snapshot");
    assert_eq!(world.state_hash(), without.state_hash(), "nor in the hash");
    assert!(without.holds(&world.sections(None)), "nor in what a prediction is compared on");

    // The next step starts with none; a restore holds none.
    schedule.run(&mut world, &TickInput::new(2));
    assert!(world.signals().is_empty(), "tick 2 emitted nothing");
    schedule.run(&mut other, &TickInput::new(2));
    schedule.run(&mut other, &TickInput::new(3));
    assert_eq!(other.signals().len(), 3);
    other.restore(quiet.as_bytes()).unwrap();
    assert!(other.signals().is_empty(), "a restored world has emitted nothing");
}

#[test]
fn the_same_tick_emits_the_same_keys_and_reads_back_whole() {
    let (mut a, schedule) = start();
    let (mut b, _) = start();
    for tick in 0..4 {
        schedule.run(&mut a, &TickInput::new(tick));
        schedule.run(&mut b, &TickInput::new(tick));
    }
    let keys = |w: &World| w.signals().iter().map(|s| s.key).collect::<Vec<_>>();
    assert_eq!(keys(&a), keys(&b), "a replay emits the same signals");
    let k = keys(&a);
    assert_eq!(k[0].ordinal, 0);
    assert_eq!(k[1].ordinal, 0, "the word is numbered among words");
    assert_eq!(k[2].ordinal, 1, "the second bang about the same parties is the second");
    assert_eq!(k[0].parties, [EntityId::WORLD, EntityId::NONE]);
    assert_eq!(k[0].tick, 3);

    // Encoded batches, one after another, decode to what they were; a filter keeps its order.
    let first = a.signals().clone();
    let words = first.filtered(|s| s.key.kind as usize == a.schema().signal_index::<Word>());
    let mut bytes = Vec::new();
    first.encode(&mut bytes);
    words.encode(&mut bytes);
    Signals::new(9).encode(&mut bytes);
    let back = Signals::decode(a.schema(), &bytes).unwrap();
    assert_eq!(back, vec![first.clone(), words.clone(), Signals::new(9)]);
    assert_eq!(back[1].iter().map(|s| s.key).collect::<Vec<_>>(), vec![k[1]]);
    assert!(Signals::decode(a.schema(), &bytes[..bytes.len() - 3]).is_err(), "truncated bytes are refused");
}

#[test]
fn a_tick_may_edit_what_it_emitted_but_not_its_parties() {
    let (mut world, _) = start();
    world.begin_signals();
    world.emit(Bang { by: EntityId::WORLD, power: 1.0, _pad: 0 });
    world.edit_signals::<Bang>(|b| b.power += 1.0);
    assert_eq!(world.emitted::<Bang>().next().unwrap().power, 2.0);
    let moved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        world.edit_signals::<Bang>(|b| b.by = EntityId::NONE);
    }));
    assert!(moved.is_err(), "a signal's parties are its key");
}

/// A private signal (analytics' [`Fact`]) stays with the driver: what leaves it has the others
/// alone, in order, with their keys.
#[test]
fn private_signals_never_leave_the_driver() {
    let schema = Arc::new(Schema::builder().signal::<Bang>().signal::<Fact>().build());
    let mut world = World::new(schema.clone());
    world.begin_signals();
    world.emit(Bang { by: EntityId::WORLD, power: 1.0, _pad: 0 });
    world.emit(Fact { kind: 7, _pad: 0, identity: 3, entity: EntityId::WORLD, values: [1, 2, 0, 0, 0, 0] });
    world.emit(Bang { by: EntityId::WORLD, power: 2.0, _pad: 0 });
    let all = world.signals();
    assert_eq!(all.len(), 3);
    assert_eq!(all.of::<Fact>(&schema).map(|f| f.values[1]).collect::<Vec<_>>(), vec![2]);
    let sent = all.without_private(&schema);
    assert_eq!(sent.of::<Bang>(&schema).map(|b| b.power).collect::<Vec<_>>(), vec![1.0, 2.0]);
    assert_eq!(sent.of::<Fact>(&schema).count(), 0);
    let keys: Vec<_> = all.iter().filter(|s| s.get::<Bang>(&schema).is_some()).map(|s| s.key).collect();
    assert_eq!(sent.iter().map(|s| s.key).collect::<Vec<_>>(), keys);
    // Nothing private, the same signals.
    assert_eq!(sent.without_private(&schema), sent);
}

/// A signal's seed is made of its whole key: the same signal stepped again draws the same dice,
/// and keys that differ in any part (two bangs about the same parties in one tick are told apart
/// by their ordinal alone) draw different ones.
#[test]
fn a_seed_is_made_of_the_whole_key() {
    let (mut a, schedule) = start();
    let (mut b, _) = start();
    for tick in 0..2 {
        schedule.run(&mut a, &TickInput::new(tick));
        schedule.run(&mut b, &TickInput::new(tick));
    }
    let seeds = |w: &World| w.signals().iter().map(|s| s.key.seed()).collect::<Vec<_>>();
    assert_eq!(seeds(&a), seeds(&b), "the same keys, the same seeds");
    let keys: Vec<SignalKey> = a.signals().iter().map(|s| s.key).collect();
    let (first, second) = (keys[0], keys[2]);
    assert_eq!((first.ordinal, second.ordinal), (0, 1), "two bangs about the same parties");
    assert_ne!(first.seed(), second.seed(), "the second bang is not the first");
    let others = [
        SignalKey { tick: first.tick + 1, ..first },
        SignalKey { kind: first.kind + 1, ..first },
        SignalKey { parties: [EntityId::WORLD, EntityId::WORLD], ..first },
        SignalKey { ordinal: 2, ..first },
    ];
    for other in others {
        assert_ne!(other.seed(), first.seed(), "{other:?}");
    }
}
