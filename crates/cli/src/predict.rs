//! `integra predict`: what a player's client saw of their own movement during a recording.
//!
//! A server recording holds every tick's input and enough snapshots to rebuild every state, so
//! the client can be rebuilt too: the states the server sent the player (only what they may
//! see: `Partition::view_snapshot`) are fed to the game's own [`Predictor`] over a link of
//! `latency` ticks each way, with the commands the server applied for them as their own. Every
//! state that moves the player's own predicted position at a tick it had already predicted is a
//! **correction**: what the player saw as a jump, a jitter or a rubber band.
//!
//! Corrections that come with a change in what the game calls a disturbance (`Game::disturbance`:
//! being hit, a respawn) are *explained*: the client could not have known. The rest are
//! *unexplained*: the client's simulation and the server's disagreed, which is a bug (hidden
//! information the rules depend on, a guess about others that the rules let reach the player,
//! nondeterminism).
//!
//! Each run of corrections close together is an **episode**, and each episode says where it
//! began: the first tick the client's guess went wrong. The client predicted that tick from the
//! state before it with its own command and everyone else extrapolated (`Game::extrapolate`);
//! the server's state at that tick says what really happened, and every field that differs is
//! listed, the player's own first. That is the cause, or the first thing it touched.
//!
//! What this cannot see: the link itself (late or lost inputs, a stalled connection) and the
//! browser (frame times, drawing). Those are the client's own telemetry.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

use integra_client::{Predictor, Reconciled};
use integra_host::Run;
use integra_kernel::{ActorId, Filter, Game, Partition, TickInput};
use integra_protocol::{ClientMsg, StateMsg, Travel};
use serde_json::{Value, json};

/// How far apart (ticks) two corrections may be and still belong to one episode.
const EPISODE_GAP: u64 = 30;
/// The most differing fields listed for one episode's cause.
const MAX_FIELDS: usize = 40;

pub struct Options {
    pub actor: ActorId,
    /// One-way latency in ticks (the client is `2 * latency` ahead of what it has confirmed).
    pub latency: u64,
    pub from: Option<u64>,
    pub to: Option<u64>,
    /// Corrections smaller than this (metres) are ignored.
    pub min_error: f32,
    /// The most episodes reported in full (all are counted).
    pub limit: usize,
}

struct Correction {
    /// The tick whose prediction moved.
    tick: u64,
    /// The confirmed state that moved it.
    confirmed: u64,
    error: f32,
    delta: [f32; 3],
    explained: bool,
}

/// Where a replayed state moved `actor` in the prediction, at the tick the prediction had reached
/// already (`previous`, the prediction it replaced, and `current` are at the same tick).
pub(crate) struct Moved {
    pub delta: [f32; 3],
    /// How far, in metres: a correction when more than nothing.
    pub error: f32,
    /// A disturbance explains it (`Game::disturbance` differs: a hit, a respawn), which the client
    /// could not have known about; else the client's simulation and the server's disagreed.
    pub explained: bool,
}

/// What a replay that replaced `previous` with `current` did to where `actor` stands, if the two
/// can be compared: at the same tick, and `actor` somewhere in both. The one judgement of a
/// correction every tool makes (`integra predict`, `integra netcheck`).
pub(crate) fn moved<G: Game>(previous: &Partition<G>, current: &Partition<G>, actor: ActorId) -> Option<Moved> {
    if previous.tick() != current.tick() {
        return None;
    }
    let before = G::actor_position(previous.world(), actor)?;
    let after = G::actor_position(current.world(), actor)?;
    let explained = G::disturbance(previous.world(), actor) != G::disturbance(current.world(), actor);
    let delta = after - before;
    Some(Moved { delta: delta.into_array(), error: delta.length(), explained })
}

pub fn predict<G: Game>(run_dir: &Path, options: &Options) -> Result<Value, String> {
    let run = Run::<G>::open(run_dir).map_err(|e| e.to_string())?;
    let me = options.actor;
    let latency = options.latency.max(1);
    let from = options.from.unwrap_or(run.start_tick()).max(run.start_tick());
    let to = options.to.unwrap_or(run.end_tick()).min(run.end_tick());
    if from >= to {
        return Err(format!("nothing to replay between ticks {from} and {to}"));
    }
    let mut server = run.state_at(from).map_err(|e| e.to_string())?;
    let mut client = Predictor::<G>::new(me);
    // States on their way down: (arrival tick, message, the server tick it is of).
    let mut down: VecDeque<(u64, StateMsg, u64)> = VecDeque::new();
    // Each command the client sent: (seq, the tick it is for). The recording says what the server
    // applied at every tick, so a command counts as applied once the server is past its tick.
    let mut sent: VecDeque<(u32, u64)> = VecDeque::new();
    let mut acked = 0u32;
    let mut corrections: Vec<Correction> = Vec::new();
    let mut states = 0u64;
    let mut present = 0u64;
    let command_at = run_command_at::<G>(&run, me);

    for t in from..to {
        // The client: take what arrived, then predict ahead to where its commands reach the
        // server in time (a link's latency past the tick being stepped now).
        while down.front().is_some_and(|(at, ..)| *at <= t) {
            let (_, state, of) = down.pop_front().expect("checked");
            let reconciled = client.on_state(&state).map_err(|e| e.to_string())?;
            let current = client.predicted().expect("a state arrived");
            states += 1;
            let (Reconciled::Replaced { .. }, Some(previous)) = (reconciled, client.replaced()) else { continue };
            let Some(moved) = moved(previous, current, me) else { continue };
            if moved.error >= options.min_error && moved.error > 0.0 {
                corrections.push(Correction {
                    tick: current.tick(),
                    confirmed: of,
                    error: moved.error,
                    delta: moved.delta,
                    explained: moved.explained,
                });
            }
        }
        while let Some(ahead) = client.predicted().map(Partition::tick)
            && ahead <= t.saturating_add(latency)
            && !client.stalled()
        {
            if let Some(ClientMsg::Input { seq, .. }) = client.local_tick(command_at(ahead)) {
                sent.push_back((seq, ahead));
            }
        }
        // The server steps tick `t` as recorded, and sends what the player may see of it.
        server.step(&run.inputs[(t - run.start_tick()) as usize]);
        while sent.front().is_some_and(|(_, tick)| *tick < server.tick()) {
            acked = sent.pop_front().expect("checked").0;
        }
        if G::actor_position(server.world(), me).is_some() {
            present += 1;
        }
        let state = StateMsg {
            ack: acked,
            asked: 0,
            queued: 0,
            buffered_ms: 1.0,
            travel: Travel::default(),
            snapshot: server.view_snapshot(me).into_bytes(),
            signals: Vec::new(),
        };
        down.push_back((t.saturating_add(latency), state, server.tick()));
    }

    let episodes = episodes(&corrections);
    let mut reported = Vec::new();
    // Causes need the views around them: replay again to each episode's start.
    for episode in episodes.iter().take(options.limit) {
        let first = &corrections[episode.0];
        let cause = cause::<G>(&run, me, first.confirmed, &command_at)?;
        let items: Vec<&Correction> = corrections[episode.0..=episode.1].iter().collect();
        let worst = items.iter().map(|c| c.error).fold(0.0f32, f32::max);
        reported.push(json!({
            "from_tick": first.tick,
            "to_tick": items.last().map(|c| c.tick),
            "corrections": items.len(),
            "unexplained": items.iter().filter(|c| !c.explained).count(),
            "worst_m": round(worst),
            "first": {
                "tick": first.tick,
                "confirmed_tick": first.confirmed,
                "error_m": round(first.error),
                "delta": first.delta.map(round),
                "explained": first.explained,
            },
            "ticks": items.iter().map(|c| json!([c.tick, round(c.error), c.explained])).collect::<Vec<_>>(),
            "cause": cause,
        }));
    }
    let worst = corrections.iter().map(|c| c.error).fold(0.0f32, f32::max);
    Ok(json!({
        "ok": true,
        "run": run_dir.display().to_string(),
        "actor": me.0,
        "latency_ticks": latency,
        "from_tick": from,
        "to_tick": to,
        "ticks_present": present,
        "states": states,
        "corrections": corrections.len(),
        "unexplained": corrections.iter().filter(|c| !c.explained).count(),
        "worst_m": round(worst),
        "episodes": episodes.len(),
        "reported": reported,
        "note": "corrections: a server state moved your own predicted position at a tick already predicted. \
                 explained: something you could not have known hit you (Game::disturbance). \
                 cause: the first tick the client got wrong, predicted from the state before it with your \
                 command and everyone else extrapolated, against what the server sent for that tick.",
    }))
}

/// Runs of corrections no more than [`EPISODE_GAP`] apart, as index ranges (inclusive).
fn episodes(corrections: &[Correction]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, c) in corrections.iter().enumerate() {
        match out.last_mut() {
            Some((_, end)) if c.tick <= corrections[*end].tick + EPISODE_GAP => *end = i,
            _ => out.push((i, i)),
        }
    }
    out
}

/// The command the server applied for `actor` at each tick of `run`.
fn run_command_at<G: Game>(run: &Run<G>, actor: ActorId) -> impl Fn(u64) -> G::Command + '_ {
    move |tick: u64| {
        let i = tick.checked_sub(run.start_tick()).map(|i| i as usize);
        i.and_then(|i| run.inputs.get(i))
            .and_then(|input| input.commands.iter().find(|c| c.actor == actor).map(|c| c.command))
            .unwrap_or_default()
    }
}

/// Where the client first went wrong for a correction confirmed at `tick`: the view of the tick
/// before, stepped once as the client steps it, against the view of `tick`.
fn cause<G: Game>(
    run: &Run<G>,
    me: ActorId,
    tick: u64,
    command_at: &impl Fn(u64) -> G::Command,
) -> Result<Value, String> {
    if tick <= run.start_tick() {
        return Ok(Value::Null);
    }
    let server = run.state_at(tick - 1).map_err(|e| e.to_string())?;
    let mut guess = Partition::<G>::from_snapshot(&server.view_snapshot(me).into_bytes()).map_err(|e| e.to_string())?;
    let mut input = TickInput::new(guess.tick());
    for other in G::last_commands(guess.world()) {
        if other.actor != me {
            input.set_command(other.actor, G::extrapolate(other.command));
        }
    }
    input.set_command(me, command_at(tick - 1));
    guess.step(&input);
    let mut truth = server;
    truth.step(&run.inputs[(tick - 1 - run.start_tick()) as usize]);
    let truth = Partition::<G>::from_snapshot(&truth.view_snapshot(me).into_bytes()).map_err(|e| e.to_string())?;

    let own = G::actor_entity(truth.world(), me);
    let all = Filter::default();
    let (guessed, real) = (by_entity(&guess.inspect(&all)), by_entity(&truth.inspect(&all)));
    let mut fields: Vec<Value> = Vec::new();
    let mut entities: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut ids: Vec<&String> = guessed.keys().chain(real.keys()).collect();
    ids.sort();
    ids.dedup();
    // The player's own entity first, then the world's resources, then everything else.
    ids.sort_by_key(|id| (own.map(|o| o.0.to_string()) != Some((*id).clone()), id.as_str() != "world"));
    for id in ids {
        let (a, b) = (guessed.get(id), real.get(id));
        let mut differing = Vec::new();
        match (a, b) {
            (Some(a), Some(b)) => diff(a, b, String::new(), &mut differing),
            (Some(_), None) => differing.push(("".into(), json!("predicted"), json!("absent"))),
            (None, Some(_)) => differing.push(("".into(), json!("absent"), json!("present"))),
            (None, None) => {}
        }
        if differing.is_empty() {
            continue;
        }
        entities
            .entry(id.clone())
            .or_default()
            .extend(differing.iter().map(|(path, ..)| path.split('.').next().unwrap_or_default().to_string()));
        for (path, predicted, actual) in differing {
            if fields.len() < MAX_FIELDS {
                fields.push(json!({ "entity": id, "field": path, "predicted": predicted, "server": actual }));
            }
        }
    }
    for components in entities.values_mut() {
        components.sort();
        components.dedup();
    }
    Ok(json!({
        "tick": tick,
        "own_entity": own.map(|e| e.0),
        "own_command": format!("{:?}", command_at(tick - 1)),
        "entities_differing": entities.len(),
        "components": entities,
        "fields": fields,
    }))
}

/// An inspected world's entities by id ("world" for the resources).
fn by_entity(inspected: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if let Some(resources) = inspected.get("resources") {
        out.insert("world".to_string(), resources.clone());
    }
    for e in inspected["entities"].as_array().into_iter().flatten() {
        let mut e = e.clone();
        let id = e.as_object_mut().and_then(|o| o.remove("id")).and_then(|v| v.as_u64());
        if let Some(id) = id {
            out.insert(id.to_string(), e);
        }
    }
    out
}

/// Every leaf where `a` and `b` differ, as (dotted path, a, b). Floats within a millionth agree.
fn diff(a: &Value, b: &Value, path: String, out: &mut Vec<(String, Value, Value)>) {
    let join = |k: &str| if path.is_empty() { k.to_string() } else { format!("{path}.{k}") };
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => diff(p, q, join(k), out),
                    (p, q) => out.push((join(k), p.cloned().unwrap_or(Value::Null), q.cloned().unwrap_or(Value::Null))),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() && x.iter().all(Value::is_number) => {
            if x.iter().zip(y).any(|(p, q)| !close(p, q)) {
                out.push((path, a.clone(), b.clone()));
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(p, q, join(&i.to_string()), out);
            }
        }
        (Value::Number(_), Value::Number(_)) if close(a, b) => {}
        _ if a == b => {}
        _ => out.push((path, a.clone(), b.clone())),
    }
}

fn close(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * (1.0 + x.abs().max(y.abs())),
        _ => a == b,
    }
}

fn round(x: f32) -> f32 {
    (x * 1000.0).round() / 1000.0
}
