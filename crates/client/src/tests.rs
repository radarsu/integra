//! The predictor keeps its promises on a small game: its own movement is exact whatever else
//! the server changes; lite prediction replays far less for what is not the player's own; a
//! replay over its budget is cut short and recovers; the prediction limit follows the link; a
//! deep queue on the server makes the client back off at once; signals are never compared, the
//! player's own are shown once as predicted, and the rest, and what the prediction missed, from
//! the server.

use std::sync::atomic::{AtomicU64, Ordering};

use bytemuck::{Pod, Zeroable};
use integra_kernel::{ActorCommand, Bot, Component, EntityId, Partition, Schedule, Schema, Signal, SignalKey};
use integra_protocol::{ClientMsg, StateMsg, Travel};
use serde::{Deserialize, Serialize};

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Cmd {
    dx: i32,
}

/// Where the player's body is, moved by its commands only.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Pos(i64);
impl Component for Pos {
    const NAME: &'static str = "test.Pos";
}

/// Something that is not the player's: the server changes it in ways no client foresees.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Weather(u64);
impl Component for Weather {
    const NAME: &'static str = "test.Weather";
}

/// The player's body moved (its own: about [`BODY`]), or anything else happened (`who`).
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Moved {
    who: EntityId,
    by: i64,
}
impl Signal for Moved {
    const NAME: &'static str = "test.Moved";
    fn parties(&self) -> [EntityId; 2] {
        [self.who, EntityId::NONE]
    }
}

const ME: ActorId = ActorId(1);
const BODY: EntityId = EntityId(1);
const SKY: EntityId = EntityId(2);

struct Test;

fn walk(world: &mut World, input: &TickInput<Cmd>) {
    if let Some(cmd) = input.command(ME)
        && let Some(pos) = world.get_mut::<Pos>(BODY)
    {
        pos.0 += cmd.dx as i64;
        world.emit(Moved { who: BODY, by: cmd.dx as i64 });
    }
    // Every tick the sky moves too, on the client as on the server: none of the player's own.
    world.emit(Moved { who: SKY, by: world.tick() as i64 });
}

struct Idle;
impl Bot<Cmd> for Idle {
    fn think(&mut self, _: &World, _: ActorId) -> Cmd {
        Cmd::default()
    }
}

impl Game for Test {
    type Command = Cmd;
    const NAME: &'static str = "test";
    const TICK_HZ: u32 = 60;
    fn schema() -> Schema {
        Schema::builder()
            .component::<Pos>(integra_kernel::View::Always)
            .component::<Weather>(integra_kernel::View::Always)
            .signal::<Moved>()
            .build()
    }
    fn schedule() -> Schedule<Cmd> {
        Schedule::new().add("walk", walk)
    }
    fn init(world: &mut World, _: u64) {
        let body = world.spawn();
        assert_eq!(body, BODY);
        world.insert(body, Pos(0));
        let sky = world.spawn();
        world.insert(sky, Weather(0));
    }
    fn last_commands(_: &World) -> Vec<ActorCommand<Cmd>> {
        Vec::new()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Cmd>> {
        Box::new(Idle)
    }
    fn prediction_scope(_: &World, _: ActorId) -> Option<Vec<EntityId>> {
        Some(vec![BODY])
    }
}

/// A server and a client on a link `delay` ticks each way; every tick the server changes the
/// weather (out of the player's scope) if `storm`. Returns the predictor and how many states
/// replayed, after `ticks` ticks; asserts the player's own position is always predicted exactly.
fn play(prediction: Prediction, storm: bool, ticks: u64, budget: Option<f64>) -> (Predictor<Test>, u32) {
    let mut server = Partition::<Test>::new(1);
    let mut predictor = Predictor::<Test>::new(ME);
    predictor.set_prediction(prediction);
    if let Some(budget) = budget {
        predictor.set_replay_budget(Some(budget), tick_clock);
    }
    let delay = 3usize;
    let mut up: VecDeque<Option<(u32, Cmd)>> = (0..delay).map(|_| None).collect();
    let mut down: VecDeque<Option<StateMsg>> = (0..delay).map(|_| None).collect();
    let (mut acked, mut replays) = (0u32, 0u32);
    let mut first = true;
    let mut commands = Vec::new();
    for t in 0..ticks {
        let cmd = Cmd { dx: (t % 7) as i32 - 3 };
        let sent = predictor.local_tick(cmd).map(|m| match m {
            ClientMsg::Input { seq, command, .. } => (seq, command.command),
            _ => unreachable!(),
        });
        if let Some((_, command)) = sent {
            commands.push(command);
        }
        up.push_back(sent);
        let mut input = TickInput::new(server.tick());
        if let Some((seq, command)) = up.pop_front().flatten() {
            input.set_command(ME, command);
            acked = seq;
        }
        server.step(&input);
        if storm {
            server.world_mut().get_mut::<Weather>(EntityId(2)).unwrap().0 = t * 31 % 17;
        }
        let state = StateMsg {
            ack: acked,
            asked: 0,
            queued: 0,
            buffered_ms: 4.0,
            travel: Travel::default(),
            snapshot: server.snapshot().into_bytes(),
            signals: Vec::new(),
        };
        down.push_back((t % 2 == 0 || first).then_some(state));
        first = false;
        if let Some(state) = down.pop_front().flatten() {
            match predictor.on_state(&state).unwrap() {
                Reconciled::Replaced { .. } => replays += 1,
                Reconciled::Started | Reconciled::Confirmed | Reconciled::Adopted { .. } => {}
            }
            // What the server has for the acknowledged command, the prediction had too.
            let confirmed = predictor.confirmed().unwrap().world().get::<Pos>(BODY).copied();
            assert_eq!(confirmed, server_at(&state).get::<Pos>(BODY).copied());
        }
        if let Some(predicted) = predictor.predicted() {
            // Every pending command applied on what the server confirmed: exactly.
            let mut expected = predictor.confirmed().unwrap().world().get::<Pos>(BODY).unwrap().0;
            let pending = predictor.pending();
            for k in 0..pending {
                let seq = predictor.acked() as usize + 1 + k;
                expected += commands[seq - 1].dx as i64;
            }
            if budget.is_none() {
                assert_eq!(predicted.world().get::<Pos>(BODY).unwrap().0, expected, "tick {t}");
            }
        }
    }
    (predictor, replays)
}

fn server_at(state: &StateMsg) -> World {
    Partition::<Test>::from_snapshot(&state.snapshot).unwrap().world().clone()
}

/// A clock that moves a millisecond on every reading.
static CLOCK: AtomicU64 = AtomicU64::new(0);
fn tick_clock() -> f64 {
    CLOCK.fetch_add(1, Ordering::Relaxed) as f64 / 1000.0
}

#[test]
fn own_movement_is_exact_and_a_quiet_world_never_replays() {
    let (_, replays) = play(Prediction::Full, false, 300, None);
    // Only the first few, which acknowledge nothing new to compare with.
    assert!(replays <= delay_states(), "every later state is what the prediction had: {replays}");
}

#[test]
fn lite_prediction_replays_far_less_for_what_is_not_the_players() {
    let (_, full) = play(Prediction::Full, true, 600, None);
    let (lite, few) = play(Prediction::Lite, true, 600, None);
    assert!(full > 250, "full prediction replays every state the storm changed: {full}");
    let refreshes = (600.0 / (LITE_REFRESH_SECONDS * 60.0)) as u32;
    assert!(few <= refreshes + 2, "lite replays only to refresh: {few} (full {full})");
    assert_eq!(lite.prediction(), Prediction::Lite);
}

#[test]
fn a_replay_over_its_budget_is_cut_short_and_recovers() {
    // A millisecond a reading, a budget of two: every replay of more than a tick or so is cut.
    let (predictor, replays) = play(Prediction::Full, true, 300, Some(0.002));
    let cost = predictor.replay_cost();
    assert!(replays > 0 && cost.replays > 0 && cost.cut > 0, "{cost:?}");
    assert!(cost.per_tick > 0.0);
    assert!(predictor.predicted().is_some(), "the prediction goes on");
    assert!(!predictor.stalled(), "commands cut from the prediction are still in flight, not lost");
}

#[test]
fn the_prediction_limit_follows_the_link() {
    let mut predictor = Predictor::<Test>::new(ME);
    assert_eq!(predictor.max_ahead(), AHEAD_FLOOR, "before the link is measured");
    for _ in 0..50 {
        predictor.observe_rtt(20.0);
    }
    assert_eq!(predictor.max_ahead(), AHEAD_FLOOR, "a near server needs no more");
    let mut far = Predictor::<Test>::new(ME);
    far.set_state_interval(4);
    for i in 0..50 {
        far.observe_rtt(if i % 2 == 0 { 290.0 } else { 310.0 });
    }
    // In flight at 300 ms with a retransmission on top, and the state intervals.
    let needed = ((300.0 + 300.0) * 60.0 / 1000.0) as usize + 8;
    assert!(far.max_ahead() >= needed, "{} < {needed}", far.max_ahead());
    assert!(far.max_ahead() <= AHEAD_CEILING);
    let mut stuck = Predictor::<Test>::new(ME);
    stuck.observe_rtt(10_000.0);
    assert_eq!(stuck.max_ahead(), AHEAD_CEILING);
    // A move keeps what was measured.
    let moved = Predictor::<Test>::moved(ActorId(9), 1).with_settings(far.settings());
    assert_eq!(moved.max_ahead(), far.max_ahead());
}

#[test]
fn a_deep_queue_on_the_server_makes_the_client_back_off_at_once() {
    let mut predictor = Predictor::<Test>::new(ME);
    predictor.set_state_interval(2);
    let snapshot = Partition::<Test>::new(1).snapshot().into_bytes();
    let state = |queued| StateMsg {
        ack: 1,
        asked: 0,
        queued,
        buffered_ms: 10.0,
        travel: Travel::default(),
        snapshot: snapshot.clone(),
        signals: Vec::new(),
    };
    predictor.on_state(&state(1)).unwrap();
    let calm = predictor.tick_rate_scale(1.0 / 60.0);
    assert!(calm > 0.94, "{calm}");
    predictor.on_state(&state(20)).unwrap();
    let backing = predictor.tick_rate_scale(1.0 / 60.0);
    assert!(backing < 0.75, "backs off hard: {backing}");
    assert!(backing >= 1.0 - 0.5);
}

/// States that arrive before the first command they acknowledge could have come back.
fn delay_states() -> u32 {
    4
}

/// The server's state of `server`, acknowledging `ack`, with the signals of its last tick.
fn state_of(server: &Partition<Test>, ack: u32) -> StateMsg {
    let mut signals = Vec::new();
    server.world().signals().encode(&mut signals);
    StateMsg {
        ack,
        asked: 0,
        queued: 0,
        buffered_ms: 4.0,
        travel: Travel::default(),
        snapshot: server.snapshot().into_bytes(),
        signals,
    }
}

#[test]
fn signals_are_never_compared_and_each_is_shown_once() {
    let mut server = Partition::<Test>::new(1);
    let mut predictor = Predictor::<Test>::new(ME);
    predictor.on_state(&state_of(&server, 0)).unwrap();
    let schema = server.world().schema().clone();
    let mut shown = Vec::new();
    for t in 0..120u64 {
        let ClientMsg::Input { seq, command: Sent { command, .. }, .. } = predictor.local_tick(Cmd { dx: 1 }).unwrap() else {
            unreachable!()
        };
        let mut input = TickInput::new(server.tick());
        input.set_command(ME, command);
        server.step(&input);
        // What only the server emits: words about the sky every third tick (none of the
        // player's), and every fifth a blow on the player the prediction knew nothing of.
        if t % 3 == 0 {
            server.world_mut().emit(Moved { who: SKY, by: -1 });
        }
        if t % 5 == 0 {
            server.world_mut().emit(Moved { who: BODY, by: 100 });
        }
        let reconciled = predictor.on_state(&state_of(&server, seq)).unwrap();
        assert!(
            matches!(reconciled, Reconciled::Confirmed),
            "tick {t}: a world that differs only in signals replays nothing"
        );
        shown.extend(predictor.take_signals());
    }
    assert_eq!(predictor.replayed(), 0);
    let of = |who: EntityId, by: Option<i64>, predicted: bool| {
        shown
            .iter()
            .filter(|s| s.predicted == predicted)
            .filter_map(|s| s.get::<Moved>(&schema))
            .filter(|m| m.who == who && by.is_none_or(|by| m.by == by))
            .count()
    };
    assert_eq!(of(BODY, Some(1), true), 120, "every own step shown once, as predicted");
    assert_eq!(of(BODY, Some(1), false), 0, "and never again when the server confirms it");
    assert_eq!(of(BODY, Some(100), false), 24, "an own signal the prediction missed is shown as it arrives");
    assert_eq!(of(SKY, None, true), 0, "what is not the player's is never shown from the prediction");
    assert_eq!(of(SKY, None, false), 120 + 40, "it is shown from the server, all of it");
    let mut keys: Vec<_> = shown.iter().map(|s| s.key).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), shown.len(), "no signal twice");
}

#[test]
fn a_replay_shows_again_nothing_it_predicted() {
    let mut server = Partition::<Test>::new(1);
    let mut predictor = Predictor::<Test>::new(ME);
    predictor.on_state(&state_of(&server, 0)).unwrap();
    // Three ticks predicted before the server applies any.
    let sent: Vec<(u32, Cmd)> = (0..3)
        .map(|_| match predictor.local_tick(Cmd { dx: 2 }).unwrap() {
            ClientMsg::Input { seq, command, .. } => (seq, command.command),
            _ => unreachable!(),
        })
        .collect();
    let first = predictor.take_signals();
    assert_eq!(first.iter().filter(|s| s.predicted).count(), 3, "each step shown as it is predicted");
    // The server applies the first and changes the weather: the rest is replayed.
    let mut input = TickInput::new(server.tick());
    input.set_command(ME, sent[0].1);
    server.step(&input);
    server.world_mut().get_mut::<Weather>(SKY).unwrap().0 = 9;
    assert!(matches!(predictor.on_state(&state_of(&server, sent[0].0)).unwrap(), Reconciled::Replaced { .. }));
    let after = predictor.take_signals();
    assert!(after.iter().all(|s| !s.predicted), "the replayed ticks' own signals were shown already: {after:?}");
    assert_eq!(after.len(), 1, "only the sky's, from the server");
}

/// Something spawned, changed and despawned by the rules on the server and in the prediction
/// alike, and by the server alone now and then.
#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Mark(u64);
impl Component for Mark {
    const NAME: &'static str = "test.Mark";
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
struct Tag(u32);
impl Component for Tag {
    const NAME: &'static str = "test.Tag";
}

/// [`Test`] with rules that spawn, despawn, insert, remove and join every few ticks.
struct Churn;

fn churn(world: &mut World, input: &TickInput<Cmd>) {
    let t = world.tick();
    if let Some(cmd) = input.command(ME)
        && let Some(pos) = world.get_mut::<Pos>(BODY)
    {
        pos.0 += cmd.dx as i64;
        world.emit(Moved { who: BODY, by: cmd.dx as i64 });
    }
    if t.is_multiple_of(3) {
        let e = world.spawn();
        world.insert(e, Mark(t));
        if t.is_multiple_of(2) {
            world.insert(e, Tag(t as u32));
        }
    }
    if t.is_multiple_of(5)
        && let Some(&oldest) = world.ids_with::<Mark>().first()
    {
        world.despawn(oldest);
    }
    let marked = world.ids_with::<Mark>();
    if t.is_multiple_of(4)
        && let Some(&e) = marked.get((t as usize / 4) % marked.len().max(1))
    {
        world.remove::<Tag>(e);
    }
    if t.is_multiple_of(7)
        && let Some(&e) = marked.last()
    {
        world.insert(e, Tag(7));
    }
    world.join_mut::<Mark, Tag>(|_, mark, tag| mark.0 = mark.0.wrapping_add(tag.0 as u64));
}

impl Game for Churn {
    type Command = Cmd;
    const NAME: &'static str = "churn";
    const TICK_HZ: u32 = 60;
    fn schema() -> Schema {
        Schema::builder()
            .component::<Pos>(integra_kernel::View::Always)
            .component::<Weather>(integra_kernel::View::Always)
            .component::<Mark>(integra_kernel::View::Always)
            .component::<Tag>(integra_kernel::View::Always)
            .signal::<Moved>()
            .build()
    }
    fn schedule() -> Schedule<Cmd> {
        Schedule::new().add("churn", churn)
    }
    fn init(world: &mut World, seed: u64) {
        Test::init(world, seed);
    }
    fn last_commands(_: &World) -> Vec<ActorCommand<Cmd>> {
        Vec::new()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Cmd>> {
        Box::new(Idle)
    }
}

/// A replay rebuilds the prediction in the storage of the one the last replay replaced, copying
/// only the columns whose stamps are not the confirmed world's: what it rebuilds is exactly a
/// fresh copy of the confirmed world with every pending command applied again, its signals too,
/// whatever the rules and the server spawned, despawned, inserted and removed in between, and the
/// prediction it replaced is there to read as it was.
#[test]
fn a_replay_into_the_storage_it_had_is_a_replay_on_a_fresh_copy() {
    let mut server = Partition::<Churn>::new(1);
    let mut predictor = Predictor::<Churn>::new(ME);
    let delay = 4usize;
    let mut up: VecDeque<Option<(u32, Cmd)>> = (0..delay).map(|_| None).collect();
    let mut down: VecDeque<Option<StateMsg>> = (0..delay).map(|_| None).collect();
    let mut commands: Vec<Cmd> = Vec::new();
    let (mut acked, mut replays) = (0u32, 0);
    let mut rng = integra_kernel::Random::seeded(5);
    for t in 0..900u64 {
        let cmd = Cmd { dx: (t % 5) as i32 - 2 };
        let sent = predictor.local_tick(cmd).map(|m| match m {
            ClientMsg::Input { seq, command, .. } => (seq, command.command),
            _ => unreachable!(),
        });
        if let Some((_, command)) = sent {
            commands.push(command);
        }
        up.push_back(sent);
        let mut input = TickInput::new(server.tick());
        if let Some((seq, command)) = up.pop_front().flatten() {
            input.set_command(ME, command);
            acked = seq;
        }
        server.step(&input);
        // What only the server does, now and then: the client cannot foresee it.
        let world = server.world_mut();
        match rng.below(12) {
            0 => {
                let e = world.spawn();
                world.insert(e, Tag(1));
            }
            1 => {
                if let Some(&e) = world.ids_with::<Mark>().get(1) {
                    world.despawn(e);
                }
            }
            2 => {
                if let Some(&e) = world.ids_with::<Mark>().first() {
                    world.insert(e, Weather(t));
                }
            }
            3 => world.get_mut::<Weather>(SKY).unwrap().0 = t,
            _ => {}
        }
        down.push_back((t % 2 == 0).then(|| state_of_churn(&server, acked)));
        let Some(state) = down.pop_front().flatten() else { continue };
        let before = predictor.predicted().map(|p| p.snapshot());
        match predictor.on_state(&state).unwrap() {
            Reconciled::Replaced { .. } => {
                replays += 1;
                assert_eq!(predictor.replaced().map(|p| p.snapshot()), before, "tick {t}: the one replaced");
            }
            Reconciled::Started => {}
            Reconciled::Confirmed | Reconciled::Adopted { .. } => continue,
        }
        let confirmed = predictor.confirmed().unwrap();
        let mut fresh = confirmed.fork();
        for &command in &commands[predictor.acked() as usize..] {
            let mut input = TickInput::new(fresh.tick());
            input.set_command(ME, command);
            fresh.step(&input);
        }
        let predicted = predictor.predicted().unwrap().world();
        assert_eq!(predicted.snapshot(), fresh.snapshot(), "tick {t}: the replay is a fresh one");
        assert_eq!(predicted.signals(), fresh.world().signals(), "tick {t}");
    }
    assert!(replays > 100, "the server's changes replayed: {replays}");
}

fn state_of_churn(server: &Partition<Churn>, ack: u32) -> StateMsg {
    StateMsg {
        ack,
        asked: 0,
        queued: 0,
        buffered_ms: 4.0,
        travel: Travel::default(),
        snapshot: server.snapshot().into_bytes(),
        signals: Vec::new(),
    }
}

// ---- presentation: withdrawal, the history, the maps kept per entity, the session ------------

/// How [`Test`] is drawn: its body the player's avatar, the sky interpolated.
struct TestPresent;
impl Present for TestPresent {
    type Game = Test;
    const FASTEST: f32 = 30.0;
    fn avatar(_: &World, _: ActorId) -> Option<EntityId> {
        Some(BODY)
    }
    fn motion(world: &World, id: EntityId) -> Option<(integra_kernel::math::Vec3, integra_kernel::math::Vec3)> {
        use integra_kernel::math::Vec3;
        match world.get::<Pos>(id) {
            Some(p) => Some((Vec3::new(p.0 as f32, 0.0, 0.0), Vec3::ZERO)),
            None => world.get::<Weather>(id).map(|w| (Vec3::new(0.0, w.0 as f32, 0.0), Vec3::ZERO)),
        }
    }
    fn interpolated(_: &World, id: EntityId) -> bool {
        id == SKY
    }
}

fn step_server(server: &mut Partition<Test>, command: Option<Cmd>) {
    let mut input = TickInput::new(server.tick());
    if let Some(command) = command {
        input.set_command(ME, command);
    }
    server.step(&input);
}

fn sent(message: ClientMsg<Cmd>) -> (u32, Cmd) {
    match message {
        ClientMsg::Input { seq, command, .. } => (seq, command.command),
        _ => unreachable!(),
    }
}

#[test]
fn a_predicted_signal_the_server_never_emitted_is_withdrawn() {
    let mut server = Partition::<Test>::new(1);
    let mut predictor = Predictor::<Test>::new(ME);
    predictor.on_state(&state_of(&server, 0)).unwrap();
    let schema = server.world().schema().clone();
    let commands: Vec<(u32, Cmd)> = (0..3).map(|_| sent(predictor.local_tick(Cmd { dx: 1 }).unwrap())).collect();
    let predicted: Vec<SignalKey> = predictor
        .take_signals()
        .iter()
        .filter(|s| s.get::<Moved>(&schema).is_some_and(|m| m.who == BODY))
        .map(|s| s.key)
        .collect();
    assert_eq!(predicted.len(), 3);
    // The server applies the first, then repeats nothing for a tick (the second came late).
    step_server(&mut server, Some(commands[0].1));
    predictor.on_state(&state_of(&server, commands[0].0)).unwrap();
    assert!(predictor.take_withdrawn().is_empty(), "the first is confirmed");
    step_server(&mut server, None);
    predictor.on_state(&state_of(&server, commands[0].0)).unwrap();
    assert_eq!(predictor.take_withdrawn(), vec![predicted[1]], "the step the server never took is withdrawn");
    let again = predictor.take_signals();
    assert!(
        again.iter().all(|s| s.key != predicted[2]),
        "the replay steps the third at the same tick: shown already, not again"
    );
    assert!(predictor.take_withdrawn().is_empty(), "each once");
}

fn shown_at(schema: &Schema, tick: u64, who: EntityId, own: bool) -> Shown {
    let value = Moved { who, by: tick as i64 };
    let key = SignalKey { tick, kind: schema.signal_index::<Moved>() as u16, parties: value.parties(), ordinal: 0 };
    Shown { key, bytes: bytemuck::bytes_of(&value).to_vec(), predicted: own, own }
}

#[test]
fn the_history_releases_each_signal_once_on_its_clock() {
    let schema = Test::schema();
    let mut history = History::new(600);
    // Own ones on the present's clock (at 20), the rest on the timeline's (at 12).
    let clock = |s: &Shown| if s.own { 20.0 } else { 12.0 };
    history.take(vec![
        shown_at(&schema, 18, BODY, true),
        shown_at(&schema, 15, SKY, false),
        shown_at(&schema, 10, SKY, false),
    ]);
    history.release(clock);
    let due: Vec<u64> = history.due().iter().map(Shown::tick).collect();
    assert_eq!(due, vec![10, 18], "each when its own clock reaches it, in tick order");
    assert_eq!(history.last_shown::<Moved>(&schema, SKY).map(|(s, _)| s.tick()), Some(10), "the last seen");
    assert_eq!(history.last::<Moved>(&schema, SKY, 14.5).map(|(s, _)| s.tick()), Some(10), "not one from its future");
    assert_eq!(history.last::<Moved>(&schema, SKY, 15.0).map(|(s, _)| s.tick()), Some(15), "as of then, due or not");
    history.release(clock);
    assert!(history.due().is_empty(), "each once");
    history.release(|_| 16.0);
    assert_eq!(history.due().iter().map(Shown::tick).collect::<Vec<_>>(), vec![15]);
    assert_eq!(history.last_shown::<Moved>(&schema, SKY).map(|(s, _)| s.tick()), Some(15));
    // Withdrawn after it was due: said once, and gone.
    history.withdraw(&[shown_at(&schema, 18, BODY, true).key]);
    history.release(clock);
    assert_eq!(history.withdrawn().len(), 1);
    assert!(history.last_shown::<Moved>(&schema, BODY).is_none());
    history.release(clock);
    assert!(history.withdrawn().is_empty());
}

#[test]
fn an_entity_map_forgets_what_is_gone_and_another_world() {
    let mut server = Partition::<Test>::new(1);
    let mut map = EntityMap::new();
    let presence = Presence::new(1, [Some(server.world()), None]);
    *map.sweep(&presence).entry(BODY, || 0) += 1;
    *map.sweep(&presence).entry(BODY, || 0) += 1;
    map.entry(EntityId(99), || 7);
    assert_eq!(map.sweep(&presence).get(BODY), Some(&2), "kept while it is there");
    assert!(!map.contains(EntityId(99)), "dropped once it is in no world drawn");
    let mut field: PerWorld<Vec<u32>> = PerWorld::default();
    field.at(&presence).push(3);
    assert_eq!(field.at(&presence).len(), 1);
    server.world_mut().despawn(BODY);
    assert!(map.sweep(&Presence::new(1, [Some(server.world()), None])).is_empty(), "gone with its entity");
    let world = Partition::<Test>::new(1);
    map.entry(BODY, || 5);
    assert!(map.sweep(&Presence::new(2, [Some(world.world()), None])).is_empty(), "another world: nothing kept");
    assert!(field.at(&Presence::new(2, [None, None])).is_empty(), "made anew in another era");
}

#[test]
fn a_session_runs_its_ticks_reconciles_the_newest_and_draws_each_on_its_clock() {
    use integra_kernel::math::Vec3;
    const DT: f64 = 1.0 / 60.0;
    let mut server = Partition::<Test>::new(1);
    let mut session = ClientSession::<TestPresent>::new(ME, 0, Settings::default());
    assert!(session.receive(&state_of(&server, 0), 0.0, true).unwrap().is_some());
    let mut outbox = Vec::new();
    let mut now = 0.0;
    // A hitch: a whole second owes 60 ticks, a tenth of them run.
    let ran = session.advance(1.0, 1.0, |_| Cmd { dx: 1 }, |m| outbox.push(sent(m.clone())));
    assert_eq!(ran, 6);
    assert_eq!(outbox.len(), 6, "each sent as it is predicted");
    // The server applies them; two states arrive in one frame: the older only buffered.
    let mut states = Vec::new();
    for &(seq, command) in &outbox {
        step_server(&mut server, Some(command));
        server.world_mut().get_mut::<Weather>(SKY).unwrap().0 = seq as u64;
        states.push(state_of(&server, seq));
    }
    for (i, state) in states.iter().enumerate() {
        now += DT;
        let newest = i + 1 == states.len();
        let done = session.receive(state, now, newest).unwrap();
        assert_eq!(done.is_some(), newest, "only the newest is reconciled");
    }
    assert_eq!(session.timeline().newest().map(Partition::tick), Some(server.tick()), "every state buffered");
    for _ in 0..30 {
        now += DT;
        session.advance(DT, now, |_| Cmd { dx: 0 }, |_| {});
    }
    let frame = session.frame();
    assert_eq!(frame.clock(BODY), Clock::Predicted, "the player's own in the present");
    assert_eq!(frame.clock(SKY), Clock::Timeline, "the rest from the timeline");
    assert_eq!(frame.position(BODY), Some(Vec3::new(6.0, 0.0, 0.0)));
    assert!(frame.tick(Clock::Timeline) <= frame.tick(Clock::Predicted));
    // The game's own time is the kernel's here: its ages are the ticks', the timeline's `behind` later.
    let stamp = server.tick() - 3;
    assert!((frame.time_age(BODY, stamp) - frame.age(BODY, stamp)).abs() < 1e-6);
    let shown = frame.time_age_on(Clock::Predicted, stamp) - frame.behind();
    assert!((frame.shown_age(stamp, SKY, EntityId::NONE) - shown).abs() < 1e-6);
    assert!(frame.behind() >= 0.0 && frame.is_yours(SKY, BODY) && !frame.is_yours(SKY, EntityId::NONE));
    let schema = Test::schema();
    // The last own step shown, as it is drawn: the newest, a moment ago.
    let (moved, age) = frame.last::<Moved>(&schema, BODY).unwrap();
    assert_eq!(moved.by, 0);
    assert!((0.0..=1.0 / 60.0 + 1e-4).contains(&age), "{age}");
    assert_eq!(session.corrections(), (0, 0), "a right prediction moves nothing");
}


/// [`TestPresent`] whose game's time stood still for ten ticks.
struct HeldPresent;
impl Present for HeldPresent {
    type Game = Test;
    const FASTEST: f32 = 30.0;
    fn motion(world: &World, id: EntityId) -> Option<(integra_kernel::math::Vec3, integra_kernel::math::Vec3)> {
        TestPresent::motion(world, id)
    }
    fn interpolated(_: &World, _: EntityId) -> bool {
        false
    }
    fn time(world: &World) -> u64 {
        world.tick().saturating_sub(10)
    }
}

#[test]
fn ages_in_the_games_own_time_skip_the_ticks_it_stood_still() {
    let mut server = Partition::<Test>::new(1);
    for _ in 0..30 {
        step_server(&mut server, None);
    }
    let history = History::new(60);
    let frame = Frame::<HeldPresent>::present(server.world(), 1.0, &history);
    // Drawn at the kernel's tick 30, the game's 20: what the game stamped at its 14 is 6 ticks old.
    assert!((frame.time_age(BODY, 14) - 6.0 / 60.0).abs() < 1e-6, "{}", frame.time_age(BODY, 14));
    assert!((frame.age(BODY, 14) - 16.0 / 60.0).abs() < 1e-6, "the kernel's ticks went on");
    assert_eq!(frame.behind(), 0.0, "no timeline");
    assert_eq!(frame.shown_age(14, BODY, EntityId::NONE), frame.time_age(BODY, 14), "one clock");
    assert!(!frame.is_yours(BODY, EntityId::NONE), "nobody's own in a present alone");
}
#[test]
fn a_correction_with_nothing_to_explain_it_is_a_misprediction() {
    let mut server = Partition::<Test>::new(1);
    let mut session = ClientSession::<TestPresent>::new(ME, 0, Settings::default());
    session.receive(&state_of(&server, 0), 0.0, true).unwrap();
    let mut outbox = Vec::new();
    session.advance(3.0 / 60.0 + 1e-6, 0.05, |_| Cmd { dx: 1 }, |m| outbox.push(sent(m.clone())));
    assert_eq!(outbox.len(), 3);
    step_server(&mut server, Some(outbox[0].1));
    // Something only the server knew moved the body.
    server.world_mut().get_mut::<Pos>(BODY).unwrap().0 += 5;
    let done = session.receive(&state_of(&server, outbox[0].0), 0.06, true).unwrap().unwrap();
    let correction = done.correction.expect("the body moved");
    assert_eq!(correction.cause, Cause::Misprediction);
    assert!((correction.distance() - 5.0).abs() < 1e-4);
    assert_eq!(session.corrections(), (1, 0));
}

#[test]
fn the_last_signal_about_an_entity_is_one_it_is_the_subject_of() {
    let schema = Test::schema();
    let mut history = History::new(600);
    // At 10 something happened to BODY; at 12, to SKY, by BODY (BODY its second party: a blow it
    // dealt, not one it took).
    let mut by_body = shown_at(&schema, 12, SKY, false);
    by_body.key.parties = [SKY, BODY];
    history.take(vec![shown_at(&schema, 10, BODY, false), by_body]);
    history.release(|_| 20.0);
    assert_eq!(
        history.last::<Moved>(&schema, BODY, 20.0).map(|(s, _)| s.tick()),
        Some(10),
        "not what it did to another"
    );
    assert_eq!(history.last_shown::<Moved>(&schema, BODY).map(|(s, _)| s.tick()), Some(10));
    assert_eq!(history.last::<Moved>(&schema, SKY, 20.0).map(|(s, _)| s.tick()), Some(12), "what was done to it");
    assert_eq!(history.about::<Moved>(&schema, BODY).count(), 2, "both are about it");
}

#[test]
fn a_correction_is_drawn_from_where_the_thing_was_and_fades_to_where_it_is() {
    use integra_kernel::math::Vec3;
    let mut smoother = Smoother::default();
    smoother.step(Vec3::ZERO);
    smoother.step(Vec3::new(1.0, 0.0, 0.0));
    // The server puts it half a unit back: drawn where it was, the difference left to fade.
    smoother.correct(Vec3::new(0.5, 0.0, 0.0));
    assert_eq!(smoother.offset(), Vec3::new(0.5, 0.0, 0.0));
    assert_eq!(smoother.position(0.0), Some(Vec3::ZERO), "no jump at the previous tick");
    assert_eq!(smoother.position(1.0), Some(Vec3::new(1.0, 0.0, 0.0)), "nor at the current");
    smoother.update(10.0);
    assert_eq!(smoother.offset(), Vec3::ZERO);
    assert_eq!(smoother.position(1.0), Some(Vec3::new(0.5, 0.0, 0.0)), "faded to the corrected place");
}

/// [`Test`] where the sky is another actor's body, only guessed at while the player's is short of it (at 10).
struct Reach;
impl Game for Reach {
    type Command = Cmd;
    const NAME: &'static str = "reach";
    const TICK_HZ: u32 = 60;
    fn schema() -> Schema {
        Test::schema()
    }
    fn schedule() -> Schedule<Cmd> {
        Test::schedule()
    }
    fn init(world: &mut World, seed: u64) {
        Test::init(world, seed);
    }
    fn last_commands(_: &World) -> Vec<ActorCommand<Cmd>> {
        Vec::new()
    }
    fn bot(_: ActorId, _: u64) -> Box<dyn Bot<Cmd>> {
        Box::new(Idle)
    }
    fn extrapolated(_: &World, predicted: &World, _: ActorId) -> Vec<EntityId> {
        if predicted.get::<Pos>(BODY).is_some_and(|p| p.0 < 10) { vec![SKY] } else { Vec::new() }
    }
}

#[test]
fn what_was_taken_from_a_state_is_not_rebuilt_again_after_a_replay_rebuilt_it() {
    let mut server = Partition::<Reach>::new(1);
    let mut predictor = Predictor::<Reach>::new(ME);
    let state = |server: &Partition<Reach>, ack| StateMsg {
        ack,
        asked: 0,
        queued: 0,
        buffered_ms: 4.0,
        travel: Travel::default(),
        snapshot: server.snapshot().into_bytes(),
        signals: Vec::new(),
    };
    let step = |server: &mut Partition<Reach>, predictor: &mut Predictor<Reach>| {
        let (seq, command) = sent(predictor.local_tick(Cmd { dx: 1 }).unwrap());
        let mut input = TickInput::new(server.tick());
        input.set_command(ME, command);
        server.step(&input);
        seq
    };
    assert!(matches!(predictor.on_state(&state(&server, 0)).unwrap(), Reconciled::Started));
    let seq = step(&mut server, &mut predictor);
    // The sky moved where only the server knew: taken from the state as it is.
    server.world_mut().get_mut::<Weather>(SKY).unwrap().0 = 5;
    let taken = predictor.on_state(&state(&server, seq)).unwrap();
    assert!(matches!(&taken, Reconciled::Adopted { others } if *others == [SKY]));
    let seq = step(&mut server, &mut predictor);
    // Something only the server knew moved the body: the prediction is rebuilt from the state.
    server.world_mut().get_mut::<Pos>(BODY).unwrap().0 += 1;
    assert!(matches!(predictor.on_state(&state(&server, seq)).unwrap(), Reconciled::Replaced { .. }));
    let replayed = predictor.replayed();
    // The body comes within reach of the sky, which the prediction has from the state the replay started from.
    predictor.local_tick(Cmd { dx: 10 }).unwrap();
    assert_eq!(predictor.replayed(), replayed, "nothing taken from a state is left to rebuild");
    assert_eq!(predictor.predicted().unwrap().world().get::<Weather>(SKY), Some(&Weather(5)));
}

#[test]
fn a_link_stalls_after_exactly_as_many_commands_in_flight_as_it_may_run_ahead() {
    let server = Partition::<Test>::new(1);
    let mut predictor = Predictor::<Test>::new(ME);
    assert!(predictor.local_tick(Cmd { dx: 1 }).is_none(), "nothing to predict from before the first state");
    predictor.on_state(&state_of(&server, 0)).unwrap();
    let ahead = predictor.max_ahead();
    let sent = (0..ahead + 5).map_while(|_| predictor.local_tick(Cmd { dx: 1 })).count();
    assert_eq!(sent, ahead, "every command up to the limit is predicted and sent, and not one more");
    assert_eq!(predictor.in_flight(), ahead);
    assert!(predictor.stalled());
}
