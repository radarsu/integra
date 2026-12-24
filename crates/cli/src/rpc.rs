//! `integra rpc`: JSON-RPC 2.0 over stdin/stdout, one request per line.
//!
//! An agent drives in-memory sessions with the same operations a server and a replay use:
//!
//! ```text
//! {"id":1,"method":"open","params":{"seed":7}}                      -> {"session":1,"tick":0}
//!   (`"level": "<name>"` starts from one of the game's named levels; `"record": "<dir>"`, here
//!   and on `load`, records every step into a run directory, finished on `close` or at the end
//!   of input, for `replay`, `inspect` and `trace`)
//! {"id":2,"method":"join","params":{"session":1,"actor":1}}
//!   (`"identity"`: who the actor is to the game, `"name"`: who they are to people (empty unless
//!   given), `"arrival"`: what another partition handed over; both 0 unless given; `"profile"`: 32 hex digits, none unless given; `"record"`: what
//!   the rules earned for the identity, as an even number of hex digits, none unless given)
//! {"id":3,"method":"say","params":{"session":1,"actor":1,"text":"hello","name":"agent"}}
//!   (words for the game to deliver to whoever it lets hear them, in the next step's input;
//!   `"name"` is who is speaking, empty unless given)
//! {"id":3,"method":"step","params":{"session":1,"ticks":30,
//!     "commands":{"1":{"move":[0,1],"aim":[0,0,1],"jump":true}},"bots":true}}
//!   (`"asks": {"1": [{"game.Trade": {"Buy": {"what": 7}}}]}`: what actors ask of the rules once, in
//!   the first tick stepped, each by its kind's name (`schema` lists them under `"asks"`); the
//!   result says what became of each under `"answers"`)
//! {"id":4,"method":"inspect","params":{"session":1,"components":["game.Player"]}}
//! {"id":5,"method":"snapshot","params":{"session":1}}               -> {"snapshot":0,...}
//! {"id":6,"method":"fork","params":{"session":1}}                   -> {"session":2}
//! {"id":7,"method":"set","params":{"session":2,"target":"world/game.Tuning:gravity","value":9}}
//!   (or a row of a definition table: `"target":"table/game.Skill/12:cooldown_ticks"`)
//! {"id":8,"method":"restore","params":{"session":1,"snapshot":0}}
//! {"id":9,"method":"op","params":{"session":1,"tool":"goto","args":{"place":"plaza"},"actor":1}}
//!   (an operator tool, `tools` lists them: checked now, applied at the start of the next step,
//!   whose result says what each did under `"ops"`; `"actor"` for tools that act on a player)
//! {"id":10,"method":"why","params":{"run":"runs/x","entity":325,"tick":5400,"topic":"hunt"}}
//!   (why an entity did what it did, as `integra why` says it: the run replayed with the rules'
//!   notes heard; `"since"` the first tick of the history)
//! {"id":11,"method":"listen","params":{"session":1,"entity":325}}   -> {"from":120}
//!   (the session hears the rules' notes from now on, about `"entity"` alone if given; then
//!   `{"method":"why","params":{"session":1,"entity":325}}` says what they said, as of its last
//!   step. A fork of it starts deaf; a restore forgets what it heard from the tick restored to)
//! ```
//!
//! Commands are whatever the game's `Toolkit::parse_command` accepts.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::Path;

use integra_host::{Recorder, Run};
use integra_kernel::ask::ActorAsk;
use integra_kernel::{
    ActorId, Answered, Asked, Bot, EntityId, Event, Filter, Game, Notes, Op, Partition, Profile, Record, Schema,
    Snapshot, TickInput, Toolkit, World, tool,
};
use serde_json::{Value, json};

use crate::edit::set_value;
use crate::runs;

struct Session<G: Game> {
    partition: Partition<G>,
    events: Vec<Event>,
    ops: Vec<Op>,
    bots: BTreeMap<ActorId, Box<dyn Bot<G::Command>>>,
    recorder: Option<Recorder>,
    /// The tick it began to hear its notes (`listen`), if it does: what it said before is unknown.
    heard_from: Option<u64>,
}

impl<G: Game> Session<G> {
    fn new(partition: Partition<G>) -> Self {
        Session {
            partition,
            events: Vec::new(),
            ops: Vec::new(),
            bots: BTreeMap::new(),
            recorder: None,
            heard_from: None,
        }
    }

    /// Record from now on into `record` (a new run directory), if given.
    fn recording(mut self, record: &Value, seed: Option<u64>) -> Result<Self, String> {
        if let Some(dir) = record.as_str() {
            let recorder = Recorder::create(
                Path::new(dir),
                &self.partition,
                seed,
                integra_host::snapshot_every::<G>(),
                "integra rpc",
            )
            .map_err(|e| format!("`record`: {e}"))?;
            self.recorder = Some(recorder);
        }
        Ok(self)
    }

    /// Finish its recording, if it has one.
    fn finish(&mut self) -> Result<(), String> {
        match self.recorder.take() {
            Some(recorder) => recorder.finish(&self.partition).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}

struct Server<G: Game> {
    sessions: BTreeMap<u64, Session<G>>,
    next_session: u64,
    snapshots: Vec<Snapshot>,
}

pub fn serve<G: Toolkit>() -> Result<(), String> {
    let mut server = Server::<G> { sessions: BTreeMap::new(), next_session: 1, snapshots: Vec::new() };
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(request) => {
                let id = request.get("id").cloned().unwrap_or(Value::Null);
                let method = request["method"].as_str().unwrap_or_default();
                let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
                match server.call(method, &params) {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    Err(message) => {
                        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } })
                    }
                }
            }
            Err(e) => json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }),
        };
        writeln!(stdout, "{response}").map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
    }
    for session in server.sessions.values_mut() {
        session.finish()?;
    }
    Ok(())
}

impl<G: Toolkit> Server<G> {
    fn call(&mut self, method: &str, p: &Value) -> Result<Value, String> {
        match method {
            "schema" => Ok(runs::schema::<G>()),
            "tools" => Ok(tool::describe(&G::tools())),
            "op" => {
                let name = p["tool"].as_str().ok_or("`tool` is required (see `tools`)")?;
                let actor = p["actor"].as_u64().map(|a| ActorId(a as u32));
                let op = Op::new(name, p.get("args").unwrap_or(&Value::Null), actor);
                let args = op.check(&G::tools())?;
                let session = self.session(p)?;
                session.ops.push(op);
                Ok(json!({ "queued": true, "applies_at_tick": session.partition.tick(), "args": args }))
            }
            "open" => {
                let seed = p["seed"].as_u64().unwrap_or(1);
                let partition = Partition::<G>::start(p["level"].as_str(), seed)?;
                let session = Session::new(partition).recording(&p["record"], Some(seed))?;
                Ok(self.add(session))
            }
            "load" => {
                let run = Run::<G>::open(Path::new(p["run"].as_str().ok_or("`run` is required")?))
                    .map_err(|e| e.to_string())?;
                let tick = p["tick"].as_u64().unwrap_or(run.end_tick());
                let partition = run.state_at(tick).map_err(|e| e.to_string())?;
                Ok(self.add(Session::new(partition).recording(&p["record"], None)?))
            }
            "join" | "leave" => {
                let actor = ActorId(p["actor"].as_u64().ok_or("`actor` is required")? as u32);
                let event = if method == "join" {
                    let identity = p["identity"].as_u64().unwrap_or(0);
                    let name = p["name"].as_str().unwrap_or("").to_owned();
                    let arrival = p["arrival"].as_u64().unwrap_or(0);
                    let profile = match p["profile"].as_str() {
                        Some(hex) => hex.parse().map_err(|e| format!("`profile`: {e}"))?,
                        None => Profile::NONE,
                    };
                    let record = match p["record"].as_str() {
                        Some(hex) => hex.parse().map_err(|e| format!("`record`: {e}"))?,
                        None => Record::NONE,
                    };
                    let origin = integra_kernel::Origin {
                        region: p["region"].as_u64().unwrap_or(0) as u16,
                        latitude: p["latitude"].as_i64().unwrap_or(0) as i16,
                        longitude: p["longitude"].as_i64().unwrap_or(0) as i16,
                    };
                    Event::Join { actor, identity, name, arrival, profile, record, origin, provisional: false }
                } else {
                    Event::Leave(actor)
                };
                let session = self.session(p)?;
                session.events.push(event);
                Ok(json!({ "queued": true, "applies_at_tick": session.partition.tick() }))
            }
            "say" => {
                let actor = ActorId(p["actor"].as_u64().ok_or("`actor` is required")? as u32);
                let text = p["text"].as_str().ok_or("`text` is required")?.to_string();
                let name = p["name"].as_str().unwrap_or_default().to_string();
                let session = self.session(p)?;
                session.events.push(Event::Say { actor, name, text });
                Ok(json!({ "queued": true, "applies_at_tick": session.partition.tick() }))
            }
            "step" => {
                let ticks = p["ticks"].as_u64().unwrap_or(1);
                let use_bots = p["bots"].as_bool().unwrap_or(false);
                let mut commands = BTreeMap::new();
                if let Some(map) = p["commands"].as_object() {
                    for (actor, command) in map {
                        let actor = ActorId(actor.parse().map_err(|_| format!("`{actor}` is not an actor id"))?);
                        commands.insert(actor, G::parse_command(command)?);
                    }
                }
                let session = self.session(p)?;
                // Made once: in the first tick's input.
                let mut asks = asks(session.partition.world().schema(), &p["asks"])?;
                let mut answers = Vec::new();
                let mut ops = Vec::new();
                for _ in 0..ticks {
                    let world = session.partition.world();
                    let mut input = TickInput::new(world.tick());
                    input.events = std::mem::take(&mut session.events);
                    input.ops = std::mem::take(&mut session.ops);
                    for (&actor, &command) in &commands {
                        input.set_command(actor, command);
                    }
                    for (actor, ask) in std::mem::take(&mut asks) {
                        input.add_ask(actor, ask);
                    }
                    if use_bots {
                        for seat in G::last_commands(world) {
                            if !commands.contains_key(&seat.actor) {
                                let bot = session
                                    .bots
                                    .entry(seat.actor)
                                    .or_insert_with(|| G::bot(seat.actor, seat.actor.0 as u64));
                                input.set_command(seat.actor, bot.think(world, seat.actor));
                            }
                        }
                    }
                    let reports = session.partition.step_reporting(&input);
                    if let Some(recorder) = &mut session.recorder {
                        recorder.record(&input, &session.partition).map_err(|e| e.to_string())?;
                    }
                    answers.extend(input.asks.iter().map(|a| answered(session.partition.world(), a)));
                    for (op, report) in input.ops.iter().zip(reports) {
                        ops.push(match report {
                            Ok(result) => json!({ "tool": op.tool, "tick": input.tick, "ok": true, "result": result }),
                            Err(error) => json!({ "tool": op.tool, "tick": input.tick, "ok": false, "error": error }),
                        });
                    }
                }
                if let Some(recorder) = &mut session.recorder {
                    recorder.flush().map_err(|e| e.to_string())?;
                }
                let partition = &session.partition;
                let mut result = json!({ "tick": partition.tick(), "hash": partition.hash(), "summary": G::summary(partition.world()) });
                if !ops.is_empty() {
                    result["ops"] = ops.into();
                }
                if !answers.is_empty() {
                    result["answers"] = answers.into();
                }
                Ok(result)
            }
            "inspect" => {
                let filter = Filter {
                    components: strings(&p["components"]),
                    entities: p["entities"]
                        .as_array()
                        .map_or(Vec::new(), |a| a.iter().filter_map(Value::as_u64).map(EntityId).collect()),
                };
                Ok(self.session(p)?.partition.inspect(&filter))
            }
            "set" => {
                let target = p["target"].as_str().ok_or("`target` is required (ENTITY/COMPONENT[:FIELD.PATH])")?;
                let value = p.get("value").cloned().ok_or("`value` is required")?;
                let session = self.session(p)?;
                set_value(session.partition.world_mut(), target, value)?;
                let mut result = json!({ "hash": session.partition.hash() });
                if session.recorder.is_some() {
                    result["warning"] =
                        json!("an edit is not input: replaying this recording diverges here (an `op` is recorded)");
                }
                Ok(result)
            }
            "snapshot" => {
                let partition = &self.session(p)?.partition;
                let (snapshot, hash) = (partition.snapshot(), partition.hash());
                let result = json!({ "snapshot": self.snapshots.len(), "hash": hash, "bytes": snapshot.as_bytes().len() });
                self.snapshots.push(snapshot);
                Ok(result)
            }
            "restore" => {
                let index = p["snapshot"].as_u64().ok_or("`snapshot` is required")? as usize;
                let snapshot = self.snapshots.get(index).ok_or_else(|| format!("no snapshot {index}"))?.clone();
                let session = self.session(p)?;
                if session.recorder.is_some() {
                    return Err("this session is recording: a recording only goes forward (fork it first)".into());
                }
                session.partition.restore(snapshot.as_bytes()).map_err(|e| e.to_string())?;
                let tick = session.partition.tick();
                session.heard_from = session.heard_from.map(|from| from.min(tick));
                Ok(json!({ "tick": tick, "hash": session.partition.hash() }))
            }
            "fork" => {
                let partition = self.session(p)?.partition.fork();
                Ok(self.add(Session::new(partition)))
            }
            "listen" => {
                let session = self.session(p)?;
                let notes = match p["entity"].as_u64() {
                    Some(entity) => Notes::about(EntityId(entity)),
                    None => Notes::new(),
                };
                session.partition.keep_notes(notes);
                session.heard_from = Some(session.partition.tick());
                Ok(json!({ "listening": true, "from": session.partition.tick() }))
            }
            "why" => {
                let ask = integra_host::why::Ask {
                    entity: EntityId(p["entity"].as_u64().ok_or("`entity` is required")?),
                    tick: p["tick"].as_u64(),
                    since: p["since"].as_u64(),
                    topic: p["topic"].as_str().map(String::from),
                };
                if let Some(run) = p["run"].as_str() {
                    return runs::why::<G>(Path::new(run), &ask);
                }
                let session = self.session(p).map_err(|e| format!("{e} (or `run`: a recording to replay)"))?;
                let (Some(notes), Some(from)) = (session.partition.notes(), session.heard_from) else {
                    return Err("this session hears no notes: `listen` first, then step".into());
                };
                let last = session.partition.tick().checked_sub(1).filter(|&t| t >= from);
                let tick = last.ok_or("nothing stepped since it began to listen")?;
                if ask.tick.is_some_and(|t| t != tick) {
                    return Err(format!("a session says why as of its last step ({tick}): `tick` is for a `run`"));
                }
                let since = ask.since.unwrap_or(0).clamp(from, tick);
                let exists = session.partition.world().contains(ask.entity);
                let heard = integra_host::why::Heard { tick, since, from, exists };
                serde_json::to_value(integra_host::why::explain(notes, &ask, heard)).map_err(|e| e.to_string())
            }
            "close" => {
                let id = p["session"].as_u64().ok_or("`session` is required")?;
                let mut session = self.sessions.remove(&id);
                if let Some(session) = &mut session {
                    session.finish()?;
                }
                Ok(json!({ "closed": session.is_some() }))
            }
            _ => Err(format!("unknown method `{method}`")),
        }
    }

    fn add(&mut self, session: Session<G>) -> Value {
        let id = self.next_session;
        self.next_session += 1;
        let result = json!({ "session": id, "tick": session.partition.tick(), "hash": session.partition.hash() });
        self.sessions.insert(id, session);
        result
    }

    fn session(&mut self, p: &Value) -> Result<&mut Session<G>, String> {
        let id = p["session"].as_u64().ok_or("`session` is required")?;
        self.sessions.get_mut(&id).ok_or_else(|| format!("no session {id}"))
    }
}

/// The asks `value` says (`{ "<actor>": [{ "<kind's name>": <the ask> }] }`; null: none), numbered
/// from 1 through all of them: an answer says an ask's number and not who made it ([`answered`]).
fn asks(schema: &Schema, value: &Value) -> Result<Vec<(ActorId, Asked)>, String> {
    let mut asks = Vec::new();
    for (actor, made) in value.as_object().into_iter().flatten() {
        let actor = ActorId(actor.parse().map_err(|_| format!("`{actor}` is not an actor id"))?);
        let made = made.as_array().ok_or("`asks` holds a list for each actor")?;
        for ask in made {
            let one = ask.as_object().filter(|o| o.len() == 1).and_then(|o| o.iter().next());
            let (name, ask) = one.ok_or_else(|| format!("an ask is `{{ \"<name>\": … }}`, not {ask}"))?;
            let kind = schema.asks().iter().find(|k| k.name == name).ok_or_else(|| {
                let names: Vec<&str> = schema.asks().iter().map(|k| k.name).collect();
                format!("no ask `{name}` (asks: {})", names.join(", "))
            })?;
            asks.push((actor, kind.parse(asks.len() as u32 + 1, ask)?));
        }
    }
    Ok(asks)
}

/// What the tick `world` was just stepped to made of `ask`: done, refused and why, or nothing
/// (nobody to carry it out for).
fn answered(world: &World, ask: &ActorAsk) -> Value {
    let kind = world.schema().asks().iter().find(|k| k.kind == ask.ask.kind).expect("parsed as one");
    let answer = world.emitted::<Answered>().find(|a| a.kind == ask.ask.kind && a.serial == ask.ask.serial);
    let mut said = answer.map_or_else(|| json!({ "done": false }), |a| kind.answer(&a));
    said["actor"] = ask.actor.0.into();
    said["ask"] = kind.name.into();
    said
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().map_or(Vec::new(), |a| a.iter().filter_map(Value::as_str).map(String::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use integra_toy::Toy;

    #[test]
    fn what_two_players_ask_in_one_tick_is_answered_each_their_own() {
        let mut server = Server::<Toy> { sessions: BTreeMap::new(), next_session: 1, snapshots: Vec::new() };
        let session = server.call("open", &json!({})).expect("opened")["session"].clone();
        for actor in [1, 2] {
            server.call("join", &json!({ "session": session, "actor": actor, "identity": actor })).expect("joined");
        }
        server.call("step", &json!({ "session": session })).expect("stepped");
        // The first has nothing to give; the second gives to nobody there is.
        let asks = json!({ "1": [{ "toy.Gift": { "to": 1, "presses": 5 } }], "2": [{ "toy.Gift": { "to": 9, "presses": 5 } }] });
        let stepped = server.call("step", &json!({ "session": session, "asks": asks })).expect("stepped");
        let answers = stepped["answers"].as_array().expect("answered");
        assert_eq!(answers.len(), 2, "{stepped}");
        assert!(answers[0].to_string().contains("TooFew"), "{stepped}");
        assert!(answers[1].to_string().contains("Nobody"), "{stepped}");
    }
}
