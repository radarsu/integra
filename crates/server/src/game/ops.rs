//! Operator tools: the server's own and the game's, from the API and admin clients.

use super::*;

/// Who an operator's op is answered to.
pub(crate) enum Asker {
    Api(oneshot::Sender<OpAnswer>),
    Session {
        session: u64,
        id: u32,
    },
    /// Nobody waits: the answer goes to the server's log (live data, `live_data`).
    Log,
}

/// What an operator is told about an op: `{"ok": true, "tool", "partition", "tick", "result"}`,
/// or an HTTP status (400: not a use the catalog allows, 404: no such place or player, 422: the
/// game refused it) and why.
pub type OpAnswer = Result<Value, (u16, String)>;

/// An op from the API (`POST /api/op`).
pub struct OpRequest {
    pub tool: String,
    pub args: Value,
    /// The partition (the first hosted if none, or the account's if it names one).
    pub partition: Option<String>,
    pub target: Target,
}

/// Whom an API op is for.
pub enum Target {
    /// Nobody: a tool that acts on the world.
    Nobody,
    /// The player an account signed in as plays, wherever that is.
    Account(String),
    /// An actor of the partition (a bot, say).
    Actor(ActorId),
}

/// The driver tool that takes a player to another level (see the module docs).
pub const VISIT: &str = "visit";

/// The tools a server offers besides the game's: what only a driver can do.
pub fn driver_tools<G: Game>() -> Vec<Tool> {
    let mut tools = vec![
        Tool::new("bots", "server", "Make this many of the game's bots play in this place, adding or removing them")
            .param(Param::integer("count", "how many bots", 0, 32)),
    ];
    let levels = G::levels();
    if !levels.is_empty() {
        tools.push(
            Tool::new(
                VISIT,
                "places",
                "Go to any level now: where this server hosts it, else it builds the level (fresh, never saved) and takes you there once ready",
            )
            .on_actor()
            .param(Param::choice("level", "which level", levels))
            .param(
                Param::integer(
                    "seed",
                    "a copy of it built from this seed, its own place (left out: the level as hosted, or from the server's seed)",
                    0,
                    i64::MAX,
                )
                .optional(),
            ),
        );
    }
    tools.push(crate::reset::tool());
    tools
}

/// The catalog the server offers operators: its own tools, then the game's.
pub fn catalog<G: Game>() -> Value {
    tool::describe(&[driver_tools::<G>(), G::tools()].concat())
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// An op from the API: find whom and where it is for, then [`Server::request_op`].
    pub(crate) fn api_op(&mut self, request: OpRequest, reply: oneshot::Sender<OpAnswer>) {
        let place = |server: &Self, partition: &Option<String>| match partition {
            Some(name) => server.index_of(name).ok_or_else(|| (404, format!("no partition `{name}`"))),
            None => server.hosted.first().map(|h| h.key).ok_or_else(|| (404, "no partition is hosted".to_string())),
        };
        let found = match &request.target {
            Target::Nobody => place(self, &request.partition).map(|i| (i, None)),
            Target::Actor(actor) => place(self, &request.partition).map(|i| (i, Some(*actor))),
            Target::Account(name) => self
                .sessions
                .values()
                .find(|s| s.account.eq_ignore_ascii_case(name))
                .map(|s| (s.partition, Some(s.actor)))
                .ok_or_else(|| (404, format!("`{name}` is not playing"))),
        };
        match found {
            Ok((index, actor)) => {
                let by = match &request.target {
                    Target::Account(name) => format!("the API, as `{name}`,"),
                    _ => "the API".to_string(),
                };
                self.request_op(index, actor, &request.tool, &request.args, Asker::Api(reply), &by);
            }
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        }
    }

    /// An admin client's op, for its own actor where it plays now.
    pub(crate) fn session_op(&mut self, session: u64, id: u32, tool: String, args: String) {
        let Some(s) = self.sessions.get(&session) else { return };
        let (index, actor, by) = (s.partition, s.actor, format!("`{}`", s.account));
        let asker = Asker::Session { session, id };
        let tick = self.hosted[index].authority.partition().tick();
        match serde_json::from_str::<Value>(&args) {
            Ok(args) => self.request_op(index, Some(actor), &tool, &args, asker, &by),
            Err(e) => self.answer(asker, index, tick, Err((400, format!("arguments are not JSON: {e}")))),
        }
    }

    /// Do a driver tool now, or check a game tool and queue it for partition `index`'s next tick.
    pub(crate) fn request_op(&mut self, index: Key, actor: Option<ActorId>, name: &str, args: &Value, asker: Asker, by: &str) {
        let tick = self.hosted[index].authority.partition().tick();
        if let Ok(driver) = tool::find(&self.driver, name) {
            println!("integra-server: {by} used `{name}` in `{}`", self.hosted[index].name);
            match driver.check(args) {
                Ok(args) if name == VISIT => self.visit(index, actor, &args, asker),
                Ok(args) => {
                    let done = self.driver_op(index, name, &args);
                    self.answer(asker, index, tick, done);
                }
                Err(why) => self.answer(asker, index, tick, Err((400, why))),
            }
            return;
        }
        let op = Op::new(name, args, actor);
        if let Err(why) = op.check(&self.tools) {
            self.answer(asker, index, tick, Err((400, why)));
            return;
        }
        // Arguments as long as a reload's files are not worth a log line.
        let shown = if op.args.len() > 400 { "{…}" } else { op.args.as_str() };
        println!("integra-server: {by} uses `{name}` in `{}` {shown}", self.hosted[index].name);
        let hosted = &mut self.hosted[index];
        hosted.authority.op(op);
        hosted.asked.push(asker);
    }

    /// The server's own tools ([`driver_tools`]).
    pub(crate) fn driver_op(
        &mut self,
        index: Key,
        name: &str,
        args: &integra_kernel::Args,
    ) -> Result<Value, (u16, String)> {
        match name {
            "bots" => {
                let want: usize = args.whole("count").map_err(|why| (400, why))?;
                let hosted = &mut self.hosted[index];
                let bots: Vec<ActorId> = hosted.authority.bots().collect();
                for &bot in bots.iter().skip(want) {
                    hosted.authority.leave(bot);
                }
                let tick = hosted.authority.partition().tick();
                for k in bots.len()..want {
                    let seed = self.seed ^ name_hash(&hosted.name) ^ (tick << 20) ^ k as u64;
                    hosted.authority.join_bot(seed, self.bot_link);
                }
                Ok(json!({ "bots": want, "were": bots.len() }))
            }
            _ => Err((400, format!("no server tool `{name}`"))),
        }
    }

    /// Tell whoever asked what became of their op, applied (or refused) at `tick` in partition
    /// `index`.
    pub(crate) fn answer(&mut self, asker: Asker, index: Key, tick: u64, answer: OpAnswer) {
        let partition = self.hosted[index].name.clone();
        match asker {
            Asker::Api(reply) => {
                let _ = reply.send(
                    answer.map(|result| json!({ "ok": true, "partition": partition, "tick": tick, "result": result })),
                );
            }
            Asker::Session { session, id } => {
                let Some(s) = self.sessions.get(&session) else { return };
                let (ok, result) = match answer {
                    Ok(result) => (true, result.to_string()),
                    Err((_, why)) => (false, why),
                };
                let _ = s.controls.try_send(Control::Message(ServerMsg::OpResult { id, ok, tick, result }));
            }
            Asker::Log => match answer {
                Ok(result) => println!("integra-server: applied in `{partition}` at tick {tick}: {result}"),
                Err((_, why)) => eprintln!("integra-server: refused in `{partition}` at tick {tick}: {why}"),
            },
        }
    }
}
