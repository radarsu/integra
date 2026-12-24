//! A yard with rocks, wind and people who run into one another: a game with what the toy has not (entities, places,
//! definitions, a table, a setting, notes of entities, episodes, an auditor), so that the tools have something to say.
//! `cli/yard_tests.blood` is the same game.
use std::sync::LazyLock;

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use integra_kernel::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

macro_rules! plain {
    ($name:ident { $($field:ident: $ty:ty),* }) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
        pub struct $name { $(pub $field: $ty),* }
    };
}
plain!(Walk { dx: f32, dz: f32, jump: u32 });
plain!(Body { actor: u32, bumps: u32, pos: Vec3, vel: Vec3 });
plain!(Last { walk: Walk });
plain!(Rock { pos: Vec3, size: f32, kind: DefId, age: u32, holder: EntityId });
plain!(Sky { seed: u64, wind: f32, gusts: u32 });
plain!(Kind { weight: f32, hue: u32 });
plain!(Gust { every: u32, push: f32 });
plain!(Bumped { who: EntityId, by: EntityId, hard: f64 });

impl Component for Body { const NAME: &'static str = "yard.Body"; }
impl Component for Last { const NAME: &'static str = "yard.Last"; }
impl Component for Rock { const NAME: &'static str = "yard.Rock"; }
impl Component for Sky { const NAME: &'static str = "yard.Sky"; }
impl Component for Kind { const NAME: &'static str = "yard.Kind"; }
impl Component for Gust { const NAME: &'static str = "yard.Gust"; }
impl Def for Kind {}
impl Signal for Bumped {
    const NAME: &'static str = "yard.Bumped";
    fn parties(&self) -> [EntityId; 2] { [self.who, self.by] }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gate { name: String, x: f32 }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fence { width: f32, gates: Vec<Gate>, high: bool }
impl setting::Setting for Fence {
    const NAME: &'static str = "yard.Fence";
    const VERSION: u32 = 1;
    const FILE: &'static str = "fence.json";
    fn parse(text: &str) -> Result<Fence, String> { serde_json::from_str(text).map_err(|e| e.to_string()) }
    fn build() -> &'static Fence {
        static BUILD: LazyLock<Fence> = LazyLock::new(|| Fence {
            width: 12.5, gates: vec![Gate { name: "north".into(), x: 0.0 }, Gate { name: "south".into(), x: 1.5 }], high: false,
        });
        &BUILD
    }
}

const KINDS: [(&str, Kind); 3] = [
    ("granite", Kind { weight: 40.0, hue: 3 }),
    ("pumice", Kind { weight: 2.5, hue: 9 }),
    ("slate", Kind { weight: 12.25, hue: 5 }),
];
fn kinds(id: DefId) -> Option<Draft<Kind>> {
    KINDS.iter().find(|(key, _)| DefId::of(key) == id).map(|(key, row)| Draft {
        key: key.to_string(), provenance: Provenance::Data, row: *row, source: "{}".into(),
    })
}

/// Lift the rock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Lift { rock: EntityId }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum NotLifted { Nothing, TooHeavy { kilos: u32 } }
impl Ask for Lift {
    const NAME: &'static str = "yard.Lift";
    type Refused = NotLifted;
    fn carry_out(self, world: &mut World, who: EntityId) -> Result<(), NotLifted> {
        let Some(rock) = world.get::<Rock>(self.rock).copied() else { return Err(NotLifted::Nothing) };
        let kilos = world.defs::<Kind>().get(rock.kind).map_or(0.0, |k| k.weight);
        if kilos > 20.0 { return Err(NotLifted::TooHeavy { kilos: kilos as u32 }) }
        world.get_mut::<Rock>(self.rock).unwrap().holder = who;
        Ok(())
    }
}

fn body_of(world: &World, actor: ActorId) -> Option<EntityId> {
    world.iter::<Body>().find(|(_, b)| b.actor == actor.0).map(|(id, _)| id)
}
/// Whole centimetres.
fn cm(x: f32) -> i64 { (x * 100.0).round() as i64 }

fn enter(world: &mut World, input: &TickInput<Walk>) {
    for event in &input.events {
        match event {
            Event::Join { actor, .. } => {
                let id = world.spawn();
                let pos = Vec3::new(actor.0 as f32 * 0.7 - 1.0, 0.0, 0.0);
                world.insert(id, Body { actor: actor.0, pos, ..Body::default() });
                world.insert(id, Last::default());
                let who = actor.0;
                world.note(id, "life", || format!("comes in as actor {who} at {} cm", cm(pos.x)));
            }
            Event::Leave(actor) => {
                if let Some(id) = body_of(world, *actor) { world.despawn(id); }
            }
            Event::Say { text, .. } => world.resource_mut::<Sky>().gusts += text.len() as u32,
            _ => {}
        }
    }
}

fn walk(world: &mut World, input: &TickInput<Walk>) {
    let half = world.setting::<Fence>().width * 0.5;
    for id in world.ids_with::<Body>() {
        let mut b = *world.get::<Body>(id).unwrap();
        let told = match input.command(ActorId(b.actor)) {
            Some(&told) => { world.get_mut::<Last>(id).unwrap().walk = told; told }
            None => world.get::<Last>(id).unwrap().walk,
        };
        b.vel.x = b.vel.x * 0.75 + told.dx.clamp(-4.0, 4.0) * 0.25;
        b.vel.z = b.vel.z * 0.75 + told.dz.clamp(-4.0, 4.0) * 0.25;
        if b.pos.y > 0.0 || b.vel.y > 0.0 {
            b.vel.y -= 0.5;
        } else if told.jump != 0 {
            b.vel.y = 3.0;
            world.note(id, "jump", || format!("jumps at {} cm", cm(b.pos.x)));
        }
        b.pos.x = (b.pos.x + b.vel.x * 0.05).clamp(-half, half);
        b.pos.z = (b.pos.z + b.vel.z * 0.05).clamp(-half, half);
        b.pos.y = (b.pos.y + b.vel.y * 0.05).max(0.0);
        if b.pos.x.abs() == half { world.note(id, "fence", || "stands at the fence") }
        *world.get_mut::<Body>(id).unwrap() = b;
    }
    for id in world.ids_with::<Rock>() {
        let rock = *world.get::<Rock>(id).unwrap();
        let Some(holder) = world.get::<Body>(rock.holder).copied() else { continue };
        if rock.pos != holder.pos { world.get_mut::<Rock>(id).unwrap().pos = holder.pos }
    }
}

fn bump(world: &mut World, _: &TickInput<Walk>) {
    let ids = world.ids_with::<Body>();
    for i in 1..ids.len() {
        let (a, b) = (*world.get::<Body>(ids[i - 1]).unwrap(), *world.get::<Body>(ids[i]).unwrap());
        let gap = b.pos.x - a.pos.x;
        if gap.abs() >= 0.4 || (b.pos.z - a.pos.z).abs() >= 0.4 { continue }
        let push = if gap < 0.0 { -0.3 } else { 0.3 };
        let hit = world.get_mut::<Body>(ids[i]).unwrap();
        hit.pos.x += push;
        hit.bumps += (hit.pos.y == 0.0) as u32;
        world.emit(Bumped { who: ids[i], by: ids[i - 1], hard: (push * 2.0) as f64 });
        let by = ids[i - 1];
        world.note(ids[i], "bump", || format!("is pushed {} cm by {by}", cm(push)));
    }
}

fn blow(world: &mut World, input: &TickInput<Walk>) {
    let rows = world.table::<Gust>();
    let gust = rows[(input.tick / 60) as usize % rows.len()];
    if input.tick % gust.every as u64 != 0 { return }
    let sky = world.resource_mut::<Sky>();
    sky.seed = sky.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    sky.wind = ((sky.seed >> 40) % 2001) as f32 / 1000.0 - 1.0;
    sky.gusts += 1;
    let wind = sky.wind;
    for id in world.ids_with::<Body>() {
        if world.get::<Body>(id).unwrap().pos.y > 0.0 { world.get_mut::<Body>(id).unwrap().vel.x += wind * gust.push }
    }
}

fn register(rules: &mut Rules<Walk>) {
    rules.component::<Body>(View::Always).component::<Last>(View::Always).component::<Rock>(View::Always);
    rules.component::<Sky>(View::Never);
    rules.definitions::<Kind>(kinds);
    rules.table::<Gust>();
    rules.setting::<Fence>();
    rules.needs::<Rock>(|r, needs| needs.add::<Kind>(r.kind));
    rules.signal::<Bumped>();
    rules.askers(body_of);
    rules.system("enter", enter);
    rules.system("walk", walk).after("enter");
    rules.system("bump", bump).after("walk");
    rules.system("blow", blow).after("bump");
    rules.ask::<Lift>().after("blow");
    rules.tool(
        Tool::new("shove", "you", "push a player along").on_actor().param(Param::number("by", "metres", -5.0, 5.0).default(1.0)),
        |world, actor, args| {
            let by = args.number("by")?;
            let id = body_of(world, actor.ok_or("nobody")?).ok_or("they are not in the yard")?;
            world.get_mut::<Body>(id).unwrap().pos.x += by as f32;
            Ok(json!({ "shoved": id, "by": by }))
        },
    );
    rules.tool(
        Tool::new("drop", "world", "a rock, somewhere").param(Param::choice("kind", "of what", KINDS.map(|(k, _)| k.to_string()).to_vec())),
        |world, _, args| {
            let kind = DefId::of(&args.text("kind")?);
            let id = world.spawn();
            world.insert(id, Rock { size: 0.25, kind, holder: EntityId::NONE, ..Rock::default() });
            Ok(json!({ "dropped": id }))
        },
    );
}

/// Walks to and fro and jumps now and then, as its seed and the tick say.
struct Rover { seed: u64 }
impl Bot<Walk> for Rover {
    fn think(&mut self, world: &World, actor: ActorId) -> Walk {
        let n = (world.tick() / 8 + 1).wrapping_mul(self.seed * 2 + actor.0 as u64 * 7 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        Walk { dx: (n % 9) as f32 - 4.0, dz: (n / 9 % 5) as f32 * 0.5 - 1.0, jump: (n / 45 % 4 == 0) as u32 }
    }
}

pub struct Yard;

fn furnish(world: &mut World, seed: u64, rocks: u32) {
    world.insert_resource(Sky { seed, wind: 0.0, gusts: 0 });
    world.set_table(&[Gust { every: 10, push: 1.5 }, Gust { every: 25, push: 4.0 }]);
    world.set_setting(Fence::build());
    for i in 0..rocks {
        let id = world.spawn();
        let kind = DefId::of(KINDS[i as usize % 3].0);
        world.insert(id, Rock { pos: Vec3::new(i as f32 * 1.1, 0.0, -2.0), size: 0.3 + i as f32 * 0.1, kind, holder: EntityId::NONE, ..Rock::default() });
    }
    world.fill_definitions();
}

impl Game for Yard {
    type Command = Walk;
    const NAME: &'static str = "yard";
    const TICK_HZ: u32 = 20;
    fn schema() -> Schema { Rules::of(&[register]).schema() }
    fn schedule() -> Schedule<Walk> { Rules::of(&[register]).schedule() }
    fn init(world: &mut World, seed: u64) { furnish(world, seed, 2) }
    fn levels() -> Vec<&'static str> { vec!["quarry", "field"] }
    fn init_level(world: &mut World, level: &str, seed: u64) -> Result<(), String> {
        furnish(world, seed, if level == "quarry" { 6 } else { 0 });
        Ok(())
    }
    fn last_commands(world: &World) -> Vec<ActorCommand<Walk>> {
        world.iter::<Body>().map(|(id, b)| ActorCommand { actor: ActorId(b.actor), command: world.get::<Last>(id).unwrap().walk }).collect()
    }
    fn extrapolate(command: Walk) -> Walk { Walk { jump: 0, ..command } }
    fn bot(_: ActorId, seed: u64) -> Box<dyn Bot<Walk>> { Box::new(Rover { seed }) }
    fn actor_position(world: &World, actor: ActorId) -> Option<Vec3> { Some(world.get::<Body>(body_of(world, actor)?)?.pos) }
    fn actor_entity(world: &World, actor: ActorId) -> Option<EntityId> { body_of(world, actor) }
    fn disturbance(world: &World, actor: ActorId) -> u64 {
        body_of(world, actor).and_then(|id| world.get::<Body>(id)).map_or(0, |b| b.bumps as u64)
    }
    fn tools() -> Vec<Tool> { Rules::of(&[register]).tools().into_iter().map(|(tool, _)| tool).collect() }
    fn apply(world: &mut World, actor: Option<ActorId>, tool: &str, args: &tool::Args) -> Result<Value, String> {
        let (_, run) = Rules::of(&[register]).tools().into_iter().find(|(t, _)| t.name == tool).ok_or("no such tool")?;
        run(world, actor, args)
    }
}

impl Hosting for Yard {}
impl Toolkit for Yard {
    fn summary(world: &World) -> Value {
        json!({ "people": world.iter::<Body>().count(), "bumps": world.iter::<Body>().map(|(_, b)| b.bumps).sum::<u32>() })
    }
}

/// Everyone's bumps, a line each, all in one fight per hundred ticks.
#[derive(Default)]
struct Teller { lines: u64 }
impl Chronicler for Teller {
    fn observe(&mut self, world: &World, chronicle: &mut Chronicle) {
        for bumped in world.signals().of::<Bumped>(world.schema()) {
            self.lines += 1;
            chronicle.write(world.tick() / 100 + 1, world.tick(), json!({ "tick": world.tick(), "who": bumped.who, "hard": bumped.hard }));
        }
    }
    fn summarize(&self, lines: &[Value]) -> Value {
        json!({ "bumps": lines.len(), "hard": lines.iter().filter_map(|l| l["hard"].as_f64()).sum::<f64>() })
    }
}

#[derive(Default)]
struct Surveyor { ticks: u64, commands: u64, farthest: f32 }
impl Auditor<Walk> for Surveyor {
    fn observe(&mut self, world: &World, input: &TickInput<Walk>) {
        self.ticks += 1;
        self.commands += input.commands.len() as u64;
        for (_, b) in world.iter::<Body>() { self.farthest = self.farthest.max(b.pos.x.abs()) }
    }
    fn report(&self) -> Value { json!({ "ticks": self.ticks, "commands": self.commands, "farthest": self.farthest }) }
}

impl Observed for Yard {
    fn auditor() -> Option<Box<dyn Auditor<Walk>>> { Some(Box::new(Surveyor::default())) }
    fn chronicler() -> Option<Box<dyn Chronicler>> { Some(Box::new(Teller::default())) }
}

pub struct Shown;
impl Presenter for Shown { type Game = Yard; }
