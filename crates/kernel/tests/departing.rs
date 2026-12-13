//! What a game's features write or register for a driver hosting several partitions
//! ([`integra_kernel::Hosting`]): the actors the rules send away ([`World::depart`],
//! [`integra_kernel::departing`]), reported once, after the tick that sent them, and kept until
//! they go; the instances each feature builds by its own names ([`Rules::instance`]); and what
//! every feature does to a world loaded from storage ([`Rules::restored`]), in registration order.

use std::sync::Arc;

use integra_kernel::bytemuck::{Pod, Zeroable};
use integra_kernel::departing;
use integra_kernel::serde::{Deserialize, Serialize};
use integra_kernel::serde_json::{Value, json};
use integra_kernel::*;

/// Who the tests' one system sends away this tick (a resource the test sets): the entity, its
/// actor (0: nobody) and where to (a village's number).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Send {
    entity: EntityId,
    actor: u32,
    to: u32,
}
impl Component for Send {
    const NAME: &'static str = "test.Send";
}

/// Something a session leaves behind, which a restored world is rid of.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Spark(u32);
impl Component for Spark {
    const NAME: &'static str = "test.Spark";
}

fn send(world: &mut World, _: &TickInput<()>) {
    let Some(s) = world.get::<Send>(EntityId::WORLD).copied() else { return };
    if s.actor != 0 {
        world.depart(s.entity, ActorId(s.actor), &format!("village-{}", s.to), 100 + s.to as u64);
    }
    world.insert_resource(Send::default());
}

fn sparks_gone(world: &mut World, _: Option<&str>) -> Result<Value, String> {
    let sparks: Vec<EntityId> = world.iter::<Spark>().map(|(e, _)| e).collect();
    for &e in &sparks {
        world.despawn(e);
    }
    Ok(json!(sparks.len()))
}

fn quiet(_: &mut World, _: Option<&str>) -> Result<Value, String> {
    Ok(Value::Null)
}

fn refuse_others(world: &mut World, level: Option<&str>) -> Result<Value, String> {
    match level {
        Some("arena") | None => Ok(json!({ "sparks_left": world.count::<Spark>() })),
        Some(other) => Err(format!("`{other}` is no level of this build")),
    }
}

fn courses(name: &str) -> Option<Instance> {
    let n = name.strip_prefix("course-")?.parse().ok()?;
    Some(Instance { level: "course".into(), seed: n, keep: false })
}

fn anything(name: &str) -> Option<Instance> {
    Some(Instance { level: format!("any-{name}"), seed: 0, keep: true })
}

fn plugin(rules: &mut Rules<()>) {
    rules.component::<Departing>(View::Always).component::<Send>(View::Always).component::<Spark>(View::Always);
    rules.system("send", send);
    rules.restored("sparks", sparks_gone).restored("quiet", quiet).restored("level", refuse_others);
    rules.instance(courses).instance(anything);
}

/// A game of that one plugin, for the defaults of [`Hosting`] to be asked of.
struct Toy;

impl Game for Toy {
    type Command = ();
    const NAME: &'static str = "toy";
    const TICK_HZ: u32 = 30;
    fn schema() -> Schema {
        Rules::of(&[plugin]).schema()
    }
    fn schedule() -> Schedule<()> {
        Rules::of(&[plugin]).schedule()
    }
    fn init(_: &mut World, _: u64) {}
    fn last_commands(_: &World) -> Vec<ActorCommand<()>> {
        Vec::new()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<()>> {
        unimplemented!("no bots")
    }
}

impl Hosting for Toy {}

struct Place {
    world: World,
    schedule: Schedule<()>,
}

impl Place {
    fn new() -> Place {
        Place { world: World::new(Arc::new(Toy::schema())), schedule: Toy::schedule() }
    }

    /// One tick sending `s` (if any); who it sent away.
    fn step(&mut self, s: Send) -> Vec<Departure> {
        self.world.insert_resource(s);
        let input = TickInput::new(self.world.tick());
        self.schedule.run(&mut self.world, &input);
        Toy::departures(&self.world)
    }
}

#[test]
fn an_actor_sent_away_is_reported_once_after_its_tick_and_stays_departing_until_it_goes() {
    let mut p = Place::new();
    let e = p.world.spawn();
    assert!(p.step(Send::default()).is_empty(), "nobody sent: nobody leaves");
    let sent = p.world.tick();
    let gone = p.step(Send { entity: e, actor: 7, to: 3 });
    assert_eq!(gone, [Departure { actor: ActorId(7), to: "village-3".into(), arrival: 103 }]);
    let d = *p.world.get::<Departing>(e).expect("departing");
    assert_eq!((d.tick, d.waited(sent), d.waited(sent + 1)), (sent, 0, 1));
    // The driver did not move it (a destination nobody hosts): still departing, reported no more.
    assert!(p.step(Send::default()).is_empty(), "reported once");
    assert!(p.world.has::<Departing>(e), "it stays while the actor is here");
    // Sent again: the new journey replaces the old, and is reported.
    let again = p.step(Send { entity: e, actor: 7, to: 4 });
    assert_eq!(again.iter().map(|d| d.to.as_str()).collect::<Vec<_>>(), ["village-4"]);
    assert_eq!(p.world.get::<Departing>(e).unwrap().to.as_str(), "village-4");
    // Moved: its entity goes, and with it the departure.
    p.world.despawn(e);
    assert_eq!(p.world.count::<Departing>(), 0);
}

#[test]
fn several_sent_in_one_tick_are_reported_by_entity() {
    let mut p = Place::new();
    let (a, b) = (p.world.spawn(), p.world.spawn());
    p.world.depart(b, ActorId(2), "there", 1);
    p.world.depart(a, ActorId(1), "here", 1);
    let input = TickInput::new(p.world.tick());
    p.schedule.run(&mut p.world, &input);
    let gone: Vec<u32> = departing::departures(&p.world).iter().map(|d| d.actor.0).collect();
    assert_eq!(gone, [1, 2]);
}

#[test]
#[should_panic(expected = "arrival 0")]
fn an_arrival_of_zero_is_refused() {
    let mut p = Place::new();
    let e = p.world.spawn();
    p.world.depart(e, ActorId(1), "there", 0);
}

#[test]
fn a_schema_without_departing_reports_nobody() {
    fn bare(rules: &mut Rules<()>) {
        rules.component::<Spark>(View::Always);
    }
    let mut world = World::new(Arc::new(Rules::of(&[bare]).schema()));
    Rules::of(&[bare]).schedule().run(&mut world, &TickInput::new(0));
    assert!(departing::departures(&world).is_empty());
}

#[test]
fn an_instance_is_built_by_the_first_feature_that_builds_one_by_its_name() {
    assert_eq!(Toy::instance("course-12"), Some(Instance { level: "course".into(), seed: 12, keep: false }));
    assert_eq!(Toy::instance("cave").map(|i| i.level), Some("any-cave".into()), "the next feature, asked in turn");
    fn none(_: &mut Rules<()>) {}
    assert_eq!(Rules::of(&[none]).schema().instance("course-1"), None, "nobody builds anything");
}

#[test]
fn a_restored_world_is_what_every_feature_s_cleanup_leaves_in_order_and_says_what_each_did() {
    let mut world = World::new(Arc::new(Toy::schema()));
    for n in 0..3 {
        let e = world.spawn();
        world.insert(e, Spark(n));
    }
    let report = Toy::restored(&mut world, Some("arena")).expect("restores");
    // `quiet` said nothing; `level` ran after `sparks`, so saw none left.
    assert_eq!(report, json!({ "sparks": 3, "level": { "sparks_left": 0 } }));
    assert_eq!(world.count::<Spark>(), 0);
    assert_eq!(Toy::restored(&mut world, Some("moon")), Err("`moon` is no level of this build".into()));
    fn none(_: &mut Rules<()>) {}
    let mut bare = World::new(Arc::new(Rules::of(&[none]).schema()));
    assert_eq!(integra_kernel::hosting::restore(&mut bare, None), Ok(Value::Null), "nothing done, nothing said");
}

#[test]
#[should_panic(expected = "registered twice")]
fn a_restore_name_is_registered_once() {
    fn twice(rules: &mut Rules<()>) {
        rules.restored("quiet", quiet).restored("quiet", quiet);
    }
    let _ = Rules::of(&[twice]).schema();
}
