//! Clients of a small arena over bad links: what `client/golden_tests.blood` must reproduce, bit for bit.
use std::collections::VecDeque;
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use integra_client::*;
use integra_kernel::math::Vec3;
use integra_kernel::*;
use integra_math::{hash::Fnv64, random::Rng};
use integra_protocol::link::{Delayed, Schedule as Trips};
use integra_protocol::*;
use serde::{Deserialize, Serialize};

const HZ: u32 = 60;
const TICKS: u64 = 1500;
const PERIOD: u64 = 16_666_667;
const REACH: i32 = 24;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Push { dx: i32, fire: u32 }

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Body { actor: u32, x: i32, v: i32, hp: i32, hits: u32, dx: i32, fire: u32 }
impl Component for Body { const NAME: &'static str = "arena.Body"; }

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Shot { by: EntityId, x: i32, left: i32 }
impl Component for Shot { const NAME: &'static str = "arena.Shot"; }

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Purse { coins: u32 }
impl Component for Purse { const NAME: &'static str = "arena.Purse"; }

/// Blown by the server's clock: what no client foresees.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Wind { force: i32 }
impl Component for Wind { const NAME: &'static str = "arena.Wind"; }

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Struck { who: EntityId, by: EntityId, hp: i64 }
impl Signal for Struck {
    const NAME: &'static str = "arena.Struck";
    fn parties(&self) -> [EntityId; 2] { [self.who, self.by] }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Fired { by: EntityId, x: i64 }
impl Signal for Fired {
    const NAME: &'static str = "arena.Fired";
    fn parties(&self) -> [EntityId; 2] { [self.by, EntityId::NONE] }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Gust { force: i64 }
impl Signal for Gust {
    const NAME: &'static str = "arena.Gust";
    fn parties(&self) -> [EntityId; 2] { [EntityId::NONE, EntityId::NONE] }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
struct Logged { who: EntityId }
impl Signal for Logged {
    const NAME: &'static str = "arena.Logged";
    const PRIVATE: bool = true;
    fn parties(&self) -> [EntityId; 2] { [self.who, EntityId::NONE] }
}

/// Mend for coins.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Mend { hp: u32 }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Dear { Coins { has: u32 } }
impl Ask for Mend {
    const NAME: &'static str = "arena.Mend";
    type Refused = Dear;
    fn carry_out(self, world: &mut World, who: EntityId) -> Result<(), Dear> {
        let has = world.get::<Purse>(who).map_or(0, |p| p.coins);
        if has < self.hp { return Err(Dear::Coins { has }) }
        world.get_mut::<Purse>(who).unwrap().coins -= self.hp;
        world.get_mut::<Body>(who).unwrap().hp += self.hp as i32;
        Ok(())
    }
}

struct Arena;

fn body_of(world: &World, actor: ActorId) -> Option<EntityId> {
    world.iter::<Body>().find(|(_, b)| b.actor == actor.0).map(|(id, _)| id)
}

fn enter(world: &mut World, input: &TickInput<Push>) {
    for event in &input.events {
        match event {
            Event::Join { actor, .. } => {
                let id = world.spawn();
                let body = Body { actor: actor.0, x: actor.0 as i32 * 30, hp: 100, ..Body::default() };
                world.insert(id, body);
                world.insert(id, Purse { coins: 5 });
            }
            Event::Leave(actor) => {
                if let Some(id) = body_of(world, *actor) { world.despawn(id); }
            }
            Event::Time { unix } => {
                world.resource_mut::<Wind>().force = *unix as i32;
                world.emit(Gust { force: *unix as i64 });
            }
            _ => {}
        }
    }
}

fn push(world: &mut World, input: &TickInput<Push>) {
    let wind = world.resource::<Wind>().force;
    let tick = world.tick();
    for id in world.ids_with::<Body>() {
        let body = *world.get::<Body>(id).unwrap();
        let Some(push) = input.command(ActorId(body.actor)) else { continue };
        let v = (body.v + push.dx).clamp(-3, 3);
        let mut x = body.x + v;
        if tick % 16 == 0 { x += wind }
        if x.abs() > 150 { x = -x.signum() * 140 }
        *world.get_mut::<Body>(id).unwrap() = Body { v, x, dx: push.dx, fire: push.fire, ..body };
        if push.fire != 0 && body.fire == 0 {
            let shot = world.spawn();
            world.insert(shot, Shot { by: id, x, left: 12 });
            world.emit(Fired { by: id, x: x as i64 });
            world.emit(Logged { who: id });
        }
        if tick % 90 == 0 { world.get_mut::<Purse>(id).unwrap().coins += 1 }
    }
}

fn fly(world: &mut World, _: &TickInput<Push>) {
    for id in world.ids_with::<Shot>() {
        let mut shot = *world.get::<Shot>(id).unwrap();
        shot.x += 4;
        shot.left -= 1;
        let struck = world
            .iter::<Body>()
            .find(|(who, b)| *who != shot.by && (b.x - shot.x).abs() <= 3)
            .map(|(who, _)| who);
        if let Some(who) = struck {
            let body = world.get_mut::<Body>(who).unwrap();
            body.hp -= 7;
            body.hits += 1;
            body.v = 3;
            let hp = body.hp as i64;
            world.emit(Struck { who, by: shot.by, hp });
        }
        if struck.is_some() || shot.left == 0 { world.despawn(id); } else { *world.get_mut::<Shot>(id).unwrap() = shot }
    }
}

fn register(rules: &mut Rules<Push>) {
    rules.component::<Body>(View::Always).component::<Shot>(View::Always).component::<Purse>(View::Always);
    rules.component::<Wind>(View::Always);
    rules.signal::<Struck>().signal::<Fired>().signal::<Gust>().signal::<Logged>();
    rules.askers(body_of);
    rules.system("enter", enter);
    rules.system("push", push).after("enter");
    rules.system("fly", fly).after("push");
    rules.ask::<Mend>().after("fly");
}

struct Idle;
impl Bot<Push> for Idle { fn think(&mut self, _: &World, _: ActorId) -> Push { Push::default() } }

impl Game for Arena {
    type Command = Push;
    const NAME: &'static str = "arena";
    const TICK_HZ: u32 = HZ;
    fn schema() -> Schema { Rules::of(&[register]).schema() }
    fn schedule() -> Schedule<Push> { Rules::of(&[register]).schedule() }
    fn init(world: &mut World, _: u64) { world.insert_resource(Wind::default()); }
    fn last_commands(world: &World) -> Vec<ActorCommand<Push>> {
        world.iter::<Body>().map(|(_, b)| ActorCommand { actor: ActorId(b.actor), command: Push { dx: b.dx, fire: b.fire } }).collect()
    }
    fn extrapolate(command: Push) -> Push { Push { fire: 0, ..command } }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Push>> { Box::new(Idle) }
    fn actor_entity(world: &World, actor: ActorId) -> Option<EntityId> { body_of(world, actor) }
    fn disturbance(world: &World, actor: ActorId) -> u64 {
        body_of(world, actor).and_then(|id| world.get::<Body>(id)).map_or(0, |b| b.hits as u64)
    }
    fn prediction_scope(world: &World, actor: ActorId) -> Option<Vec<EntityId>> {
        let Some(me) = body_of(world, actor) else { return Some(Vec::new()) };
        let mut own = vec![me];
        own.extend(world.iter::<Shot>().filter(|(_, s)| s.by == me).map(|(id, _)| id));
        own.sort();
        Some(own)
    }
    fn extrapolated(_: &World, predicted: &World, actor: ActorId) -> Vec<EntityId> {
        let Some(me) = body_of(predicted, actor).and_then(|id| predicted.get::<Body>(id)) else { return Vec::new() };
        predicted.iter::<Body>().filter(|(_, b)| b.actor != actor.0 && (b.x - me.x).abs() > REACH).map(|(id, _)| id).collect()
    }
}

struct Drawn;
impl Present for Drawn {
    type Game = Arena;
    const FASTEST: f32 = 12.0;
    fn motion(world: &World, id: EntityId) -> Option<(Vec3, Vec3)> {
        if let Some(b) = world.get::<Body>(id) {
            let v = b.v as f32 * HZ as f32 / 16.0;
            return Some((Vec3::new(b.x as f32 / 16.0, 0.0, 0.0), Vec3::new(v, 0.0, 0.0)));
        }
        let s = world.get::<Shot>(id)?;
        Some((Vec3::new(s.x as f32 / 16.0, 1.0, 0.0), Vec3::new(4.0 * HZ as f32 / 16.0, 0.0, 0.0)))
    }
    fn interpolated(world: &World, id: EntityId) -> bool { world.get::<Body>(id).is_some() }
    fn stepped(world: &World) -> Vec<(EntityId, Vec3, Vec3)> {
        world.iter::<Body>().map(|(id, _)| Self::motion(world, id).map(|(at, v)| (id, at, v)).unwrap()).collect()
    }
}

/// One client: its session, its link both ways, and what the server keeps of it.
struct Client {
    actor: ActorId,
    session: ClientSession<Drawn>,
    inbound: Inbound,
    up: Delayed<ClientMsg<Push>, Duration>,
    /// Two ways down, so states overtake one another.
    down: [Delayed<Vec<u8>, Duration>; 2],
    push: Push,
    seen: u64,
    // The server's side.
    encoder: StateEncoder,
    queue: VecDeque<(u32, Sent<Push>, Duration)>,
    last: Push,
    last_queued: u32,
    acked: u32,
    asked: u32,
    margin: Option<f32>,
    signals: Vec<u8>,
}

#[derive(Default)]
struct Told { confirmed: Fnv64, predicted: Fnv64, reconciled: Fnv64, drawn: Fnv64, cues: Fnv64, asks: Fnv64, n: [u32; 8] }

/// The bits of a drawn number to a thousandth: what an exponential of the platform's may round otherwise is not told.
fn thousandths(x: f32) -> u64 { (x as f64 * 1000.0).round() as i64 as u64 }

fn ids(told: &mut Fnv64, ids: &[EntityId]) { told.write_u64(ids.len() as u64); for id in ids { told.write_u64(id.0) } }

fn play(name: &str, prediction: Prediction, seed: u64, latency_ms: u64, jitter_ms: u64, every: u64) {
    let mut rng = Rng::seeded(seed);
    let mut server = Partition::<Arena>::new(seed);
    let mut told = Told::default();
    let trips = |seed: u64, more: u64| {
        Trips::<Duration>::new(Duration::from_millis(latency_ms + more), Duration::from_millis(jitter_ms), seed)
            .with_loss(1.0, Duration::from_millis(200))
    };
    let mut clients: Vec<Client> = (1..=3u32)
        .map(|n| {
            let mut session = ClientSession::<Drawn>::new(ActorId(n), n as u8, Settings::default());
            session.predictor_mut().set_prediction(prediction);
            session.predictor_mut().set_state_interval(every as u32);
            session.declare_interval(every);
            Client {
                actor: ActorId(n),
                session,
                inbound: Inbound::default(),
                up: Delayed::new(trips(seed + n as u64 * 10, 0)),
                down: [Delayed::new(trips(seed + n as u64 * 10 + 1, 0)), Delayed::new(trips(seed + n as u64 * 10 + 2, 30))],
                push: Push::default(),
                seen: 0,
                encoder: StateEncoder::acknowledged(StateCompression::Lz4),
                queue: VecDeque::new(),
                last: Push::default(),
                last_queued: 0,
                acked: 0,
                asked: 0,
                margin: None,
                signals: Vec::new(),
            }
        })
        .collect();
    let mut idle = Push::default();
    for t in 0..TICKS {
        let at = Duration::from_nanos(t * PERIOD);
        let now = t as f64 / HZ as f64;
        for client in &mut clients {
            client_frame(client, &mut rng, &mut told, t, at, now, latency_ms, jitter_ms);
        }
        // The server.
        let mut input = TickInput::new(t);
        if t == 0 {
            for n in 1..=4 { input.events.push(join(n)) }
        }
        if t % 200 == 150 { input.events.push(Event::Leave(ActorId(4))) }
        if t > 0 && t % 200 == 0 { input.events.push(join(4)) }
        if rng.below(70) == 0 { input.events.push(Event::Time { unix: rng.below(5) as u64 }) }
        if rng.below(20) == 0 { idle = Push { dx: rng.below(3) as i32 - 1, fire: rng.below(2) } }
        input.set_command(ActorId(4), idle);
        for client in &mut clients {
            while let Some((came, message)) = client.up.pop_due(at) {
                match message {
                    ClientMsg::Input { epoch, seq, command } => {
                        assert_eq!(epoch as u32, client.actor.0);
                        if seq > client.last_queued {
                            client.last_queued = seq;
                            client.queue.push_back((seq, command, came));
                        }
                    }
                    ClientMsg::Ack { state } => client.encoder.acknowledge(state),
                    ClientMsg::Resync => client.encoder.reset(),
                    _ => unreachable!(),
                }
            }
            let margin = match client.queue.pop_front() {
                Some((seq, Sent { command, asks }, came)) => {
                    client.acked = seq;
                    client.last = command;
                    for ask in asks {
                        if ask.serial == client.asked + 1 { client.asked = ask.serial; input.add_ask(client.actor, ask); }
                    }
                    Some(((at - came).as_secs_f64() * 1000.0) as f32)
                }
                None => (client.acked > 0).then_some(LATE_MARGIN_MS),
            };
            if let Some(margin) = margin { client.margin = Some(client.margin.map_or(margin, |m| m.min(margin))) }
            input.set_command(client.actor, client.last);
        }
        server.step(&input);
        let world = server.world();
        for client in &mut clients {
            world.signals().without_private(world.schema()).encode(&mut client.signals);
            if (t + 1) % every != 0 { continue }
            let state = StateMsg {
                ack: client.acked,
                asked: client.asked,
                queued: client.queue.len() as u16,
                buffered_ms: client.margin.take().unwrap_or(0.0),
                travel: Travel::default(),
                snapshot: server.snapshot().into_bytes(),
                signals: std::mem::take(&mut client.signals),
            };
            let bytes = client.encoder.encode(&state, Travel::default());
            // Some never come; the next carries what they said again.
            if rng.below(25) == 0 { continue }
            let way = usize::from(rng.below(4) == 0);
            client.down[way].push(bytes.clone(), bytes.len(), at);
        }
    }
    let mut end = Fnv64::new();
    for client in &clients {
        let p = client.session.predictor();
        end.write(format!(
            "{} {} {} {} {:?} {:?} {} {}", p.replayed(), p.late_ticks(), p.acked(), p.in_flight(), client.session.corrections(),
            client.session.jumps(), client.session.timeline().waits(), client.asked
        ).as_bytes());
    }
    println!(
        "{name:<6} server {:016x} confirmed {:016x} predicted {:016x} reconciled {:016x} drawn {:016x} cues {:016x} asks {:016x} end {:016x}",
        server.hash().0, told.confirmed.finish(), told.predicted.finish(), told.reconciled.finish(), told.drawn.finish(), told.cues.finish(),
        told.asks.finish(), end.finish()
    );
    println!("       counts {:?}", told.n);
}

fn join(n: u32) -> Event {
    Event::Join {
        actor: ActorId(n), identity: n as u64, name: String::new(), arrival: 0, profile: Profile::NONE, record: Record::default(),
        origin: Origin::default(), provisional: false,
    }
}

/// A client's frame: the states that came, the local ticks it owes, what it draws.
#[allow(clippy::too_many_arguments)]
fn client_frame(c: &mut Client, rng: &mut Rng, told: &mut Told, t: u64, at: Duration, now: f64, latency_ms: u64, jitter_ms: u64) {
    if t % 60 == 0 { c.session.predictor_mut().observe_rtt((2 * latency_ms) as f64 + rng.unit() as f64 * jitter_ms as f64) }
    let mut states = Vec::new();
    for way in &mut c.down {
        while let Some((_, bytes)) = way.pop_due(at) {
            match c.inbound.take(decode::<ServerMsg>(&bytes)) {
                Taken::Message(ServerMsg::State(state)) => states.push(state),
                Taken::Message(_) => unreachable!(),
                Taken::Stale => told.n[0] += 1,
                Taken::Failed { resync, .. } => {
                    told.n[1] += 1;
                    if resync { c.up.push(ClientMsg::Resync, 1, at) }
                }
            }
        }
    }
    let count = states.len();
    for (i, state) in states.iter().enumerate() {
        let done = c.session.receive(state, now, i + 1 == count).unwrap();
        let Some(done) = done else { continue };
        let p = c.session.predictor();
        told.confirmed.write_u64(p.confirmed().unwrap().hash().0);
        told.reconciled.write_u64(done.replayed);
        match &done.reconciled {
            Reconciled::Started => { told.n[2] += 1; told.reconciled.write_u64(1) }
            Reconciled::Confirmed => { told.n[3] += 1; told.reconciled.write_u64(2) }
            Reconciled::Adopted { others } => { told.n[4] += 1; told.reconciled.write_u64(3); ids(&mut told.reconciled, others) }
            Reconciled::Replaced { miss: Miss::Unacknowledged } => { told.n[5] += 1; told.reconciled.write_u64(4) }
            Reconciled::Replaced { miss: Miss::Differs { then, differences } } => {
                told.n[6] += 1;
                let mut bytes = Vec::new();
                bytes.extend_from_slice(then.to_snapshot().as_bytes());
                told.reconciled.write(&bytes);
                told.reconciled.write_u64(u64::from(differences.tick) * 2 + u64::from(differences.sequence));
                ids(&mut told.reconciled, &differences.entities);
                for (name, of) in &differences.columns { told.reconciled.write(name.as_bytes()); ids(&mut told.reconciled, of) }
            }
        }
        if let Some(k) = done.correction {
            told.n[7] += 1;
            told.reconciled.write(k.cause.name().as_bytes());
            told.reconciled.write_u64(k.tick);
            told.reconciled.write_u64(k.predicted.x.to_bits() as u64);
            told.reconciled.write_u64(k.now.x.to_bits() as u64);
        }
    }
    if let Some(id) = c.inbound.newest() && id != c.seen { c.seen = id; c.up.push(ClientMsg::Ack { state: id }, 1, at) }
    if rng.below(12) == 0 { c.push = Push { dx: rng.below(3) as i32 - 1, fire: rng.below(2) } }
    if rng.below(40) == 0 { c.session.predictor_mut().ask(&Mend { hp: rng.below(5) }); }
    let dt = if t == 0 { 0.0 } else { 1.0 / HZ as f64 };
    let (push, up, seen) = (c.push, &mut c.up, &mut told.drawn);
    c.session.advance(
        dt,
        now,
        |clock| { seen.write_u64(clock.map_or(0, |c| (c * 1000.0).round() as u64)); push },
        |message| up.push(message.clone(), 1, at),
    );
    let p = c.session.predictor();
    if let Some(w) = p.predicted() { told.predicted.write_u64(w.hash().0) }
    if let Some(answer) = p.asks().last::<Mend>() { told.asks.write(format!("{answer:?}").as_bytes()) }
    told.asks.write_u64(p.asks().unsettled() as u64);
    let started = p.predicted().is_some();
    let frame = c.session.frame();
    let mut drawn = Vec::new();
    let ids = |bodies: bool| {
        let world = frame.present_world();
        if !started { return Vec::new() }
        if bodies { world.ids_with::<Body>() } else { world.ids_with::<Shot>() }
    };
    for id in ids(true) {
        let Some(place) = frame.position(id) else { continue };
        told.drawn.write_u64(id.0);
        told.drawn.write_u64(thousandths(place.x));
        told.drawn.write_u64(thousandths(frame.velocity(id).unwrap_or(Vec3::ZERO).x));
        drawn.push((id, place, frame.is_own(id)));
    }
    for id in ids(false) { told.drawn.write_u64(thousandths(frame.position(id).unwrap().x)) }
    told.drawn.write_u64(thousandths(frame.behind()));
    // Which of a tick's signals comes first is their kinds' order, not told.
    let mut sum = 0u64;
    let schema = frame.present_world().schema().clone();
    for one in c.session.cues() {
        let mut of = Fnv64::new();
        of.write(schema.signals()[one.key.kind as usize].name.as_bytes());
        of.write_u64(one.key.tick);
        of.write_u64(one.key.ordinal as u64);
        of.write(&one.bytes);
        of.write_u64(u64::from(one.own) * 2 + u64::from(one.predicted));
        of.write_u64(thousandths(frame.signal_age(one)));
        sum = sum.wrapping_add(of.finish());
    }
    for key in c.session.withdrawn() { sum = sum.wrapping_add(key.tick * 31 + key.ordinal as u64 + key.parties[0].0 * 7) }
    if let Some(me) = frame.avatar() {
        if let Some((struck, age)) = frame.last::<Struck>(&schema, me) { sum = sum.wrapping_add((struck.hp as u64).wrapping_mul(3).wrapping_add(thousandths(age))) }
        if let Some((fired, age)) = frame.last_shown::<Fired>(&schema, me) { sum = sum.wrapping_add((fired.x as u64).wrapping_mul(5).wrapping_add(thousandths(age))) }
    }
    told.cues.write_u64(sum);
    drop(frame);
    for jump in c.session.observe(&drawn, 1.0 / HZ as f64) { told.drawn.write_u64(jump.entity.0 * 2 + u64::from(jump.own)) }
}

/// How many bodies share the arena with the client's, how many states are made before the first frame, and how far behind the client's next
/// command each says the server is.
const CROWD: u32 = 64;
const FRAMES: u64 = 2048;
const LEAD: u32 = 6;

fn own_push(seq: u32) -> Push { Push { dx: (seq / 20 % 3) as i32 - 1, fire: u32::from(seq % 31 == 0) } }

/// The states of a play whose wind changes every tick, so that none is as the client predicted it.
fn bench_states() -> Vec<Vec<u8>> {
    let mut server = Partition::<Arena>::new(1);
    let mut encoder = StateEncoder::acknowledged(StateCompression::Lz4);
    let mut out = Vec::new();
    for t in 0..FRAMES {
        let mut input = TickInput::new(t);
        if t == 0 {
            for n in 1..CROWD + 2 { input.events.push(join(n)) }
        }
        input.events.push(Event::Time { unix: t % 5 });
        let ack = (t as u32).saturating_sub(LEAD);
        input.set_command(ActorId(1), own_push(ack));
        for n in 2..CROWD + 2 {
            let push = Push { dx: ((t as u32 / 37 + n) % 3) as i32 - 1, fire: u32::from((t as u32 + n) % 29 == 0) };
            input.set_command(ActorId(n), push);
        }
        server.step(&input);
        let world = server.world();
        let mut signals = Vec::new();
        world.signals().without_private(world.schema()).encode(&mut signals);
        let state = StateMsg {
            ack, asked: 0, queued: 1, buffered_ms: 8.0, travel: Travel::default(), snapshot: server.snapshot().into_bytes(), signals,
        };
        out.push(encoder.encode(&state, Travel::default()).to_vec());
        // Every state is on the one before it: the client has it by the time the next is made.
        encoder.acknowledge(t + 1);
    }
    out
}

fn bench() {
    let states = bench_states();
    let mut rounds = Vec::new();
    for round in 0..12 {
        let mut p = Predictor::<Arena>::new(ActorId(1));
        p.observe_rtt(100.0);
        let mut inbound = Inbound::default();
        let mut told = 0;
        let at = std::time::Instant::now();
        for state in &states {
            if let Taken::Message(ServerMsg::State(state)) = inbound.take(decode::<ServerMsg>(state)) {
                p.on_state(&state).unwrap();
            }
            let seq = p.acked() + p.pending() as u32 + 1;
            p.local_tick(own_push(seq));
            told += p.take_signals().len();
        }
        rounds.push(at.elapsed().as_nanos() as f64 / FRAMES as f64);
        if round == 0 {
            println!("replayed {} predicted {:016x} told {told}", p.replayed(), p.predicted().unwrap().hash().0);
        }
    }
    rounds.sort_by(f64::total_cmp);
    println!("frame {:.0} ns (best {:.0})", rounds[rounds.len() / 2], rounds[0]);
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("bench") { return bench() }
    println!("fingerprint {:016x}", Arena::schema().fingerprint());
    play("near", Prediction::Full, 1, 15, 5, 1);
    play("far", Prediction::Full, 2, 70, 40, 2);
    play("lite", Prediction::Lite, 3, 50, 25, 2);
}
