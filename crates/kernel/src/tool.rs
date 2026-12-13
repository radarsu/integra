//! Tools: what an operator (a developer testing the game, an AI agent, a test) may do to a world
//! that no player command can: put a player somewhere, top up their health, raise a building,
//! change a rule.
//!
//! A game lists its tools once ([`Game::tools`](crate::Game::tools)): a name, a group, a
//! summary, and typed parameters whose choices come from the game's own content. Everything else
//! is derived from that one catalog: the JSON description agents read ([`describe`]), the forms
//! of an in-game panel, and the checking of every use ([`Tool::check`]), so an interface can never
//! offer what the game would refuse, nor the game run what no interface described.
//!
//! A use of a tool is an [`Op`], and it enters a world the way everything does: in a
//! [`TickInput`](crate::TickInput) (`ops`). The partition applies a tick's ops to the world as it
//! stands at the start of that tick, before its systems run ([`Game::apply`](crate::Game::apply)),
//! so ops are recorded, replay bit for bit, fork and inspect like any other input. A client never
//! sees them: it sees what they did, in the next state, like a hit it could not predict.
//!
//! **Read as declared.** What a tool is handed is its [`Args`]: the arguments checked against its
//! parameters, every default filled in, read by kind ([`Args::text`], [`Args::whole`],
//! [`Args::list`], or the whole into a struct of its own with [`Args::parse`]). A default is said
//! once, on its [`Param`], never again where it is read; a parameter a tool reads but does not
//! declare (or an optional one left out, read as given) is an error the tool answers, never a
//! guess.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::game::Game;
use crate::id::{ActorId, EntityId};
use crate::world::World;

/// One use of a tool, as it enters a tick ([`TickInput::ops`](crate::TickInput)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op {
    /// The actor it is done for (whose player `teleport` moves), if any: who asked, when an
    /// operator uses a tool as a player, or whom an agent named.
    pub actor: Option<ActorId>,
    /// The tool, by its name in the game's catalog.
    pub tool: String,
    /// Its arguments: a JSON object, as text (input logs are not self-describing, so they carry
    /// JSON as a string). Checked against the tool's parameters again when it is applied.
    pub args: String,
}

impl Op {
    pub fn new(tool: &str, args: &Value, actor: Option<ActorId>) -> Op {
        let args = if args.is_null() { "{}".to_string() } else { args.to_string() };
        Op { actor, tool: tool.to_string(), args }
    }

    /// Whether a game with these `tools` would take this op: the tool exists, has the actor it
    /// needs and the arguments fit its parameters. Returns the arguments as the tool will see them (defaults
    /// filled in). Drivers call this before queueing an op, so a mistake is answered at once;
    /// whatever the game itself refuses (a place this world does not have) is only known once the
    /// op is applied.
    pub fn check(&self, tools: &[Tool]) -> Result<Args, String> {
        let tool = find(tools, &self.tool)?;
        if tool.actor && self.actor.is_none() {
            return Err(format!("`{}` acts on a player: say whose (an actor or an account)", tool.name));
        }
        let args: Value =
            serde_json::from_str(&self.args).map_err(|e| format!("`{}`: arguments are not JSON: {e}", tool.name))?;
        tool.check(&args)
    }
}

/// The tool named `name` in `tools`.
pub fn find<'a>(tools: &'a [Tool], name: &str) -> Result<&'a Tool, String> {
    tools.iter().find(|t| t.name == name).ok_or_else(|| {
        let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        if names.is_empty() {
            "this game has no tools".to_string()
        } else {
            format!("no tool `{name}` (tools: {})", names.join(", "))
        }
    })
}

/// A catalog as JSON, for agents and interfaces: `{"tools": [Tool::describe…]}`, in order.
pub fn describe(tools: &[Tool]) -> Value {
    json!({ "tools": tools.iter().map(Tool::describe).collect::<Vec<_>>() })
}

/// Apply a tick's ops to `world`, in order, and say what became of each (parallel to `ops`). An
/// op that fails changes nothing (games check before they change) and does not stop the next.
pub(crate) fn apply<G: Game>(world: &mut World, ops: &[Op]) -> Vec<Result<Value, String>> {
    if ops.is_empty() {
        return Vec::new();
    }
    let tools = G::tools();
    let tick = world.tick;
    let results = ops
        .iter()
        .map(|op| {
            if op.tool == crate::closure::OP {
                return crate::closure::apply(world, &op.args);
            }
            let args = op.check(&tools)?;
            G::apply(world, op.actor, &op.tool, &args)
        })
        .collect();
    assert_eq!(world.tick, tick, "Game::apply must not advance the world");
    results
}

/// What using a tool does ([`Game::apply`](crate::Game::apply) for one tool, as a feature
/// registers it with [`Rules::tool`](crate::Rules::tool)): the world, the op's actor, and its
/// arguments, already checked (defaults filled in: [`Args`]).
pub type ToolFn = fn(&mut World, Option<ActorId>, &Args) -> Result<Value, String>;

/// One number a [`Tool::numbers`] sets: its field's name, what it is, and its bounds.
pub type Number = (&'static str, &'static str, f64, f64);

/// A tool a game offers ([`Game::tools`](crate::Game::tools)).
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// How it is called: lowercase, `_` between words (`teleport`, `spawn_prop`).
    pub name: &'static str,
    /// Which part of the game it is about (`places`, `you`, `world`), for interfaces to group by.
    pub group: &'static str,
    /// What it does, in a sentence.
    pub summary: &'static str,
    /// Whether it acts on a player (the op's actor): an op without one is refused.
    pub actor: bool,
    pub params: Vec<Param>,
}

impl Tool {
    pub fn new(name: &'static str, group: &'static str, summary: &'static str) -> Tool {
        Tool { name, group, summary, actor: false, params: Vec::new() }
    }

    /// A tool that sets numbers of a value of plain data (a view's own tuning): each of `numbers`
    /// an optional parameter, the field of its name (blank keeps it), and `reset`, every field
    /// back to its default. Add parameters of its own after them; [`Tool::apply_to`] uses it.
    pub fn numbers(name: &'static str, group: &'static str, summary: &'static str, numbers: &[Number]) -> Tool {
        numbers
            .iter()
            .fold(Tool::new(name, group, summary), |tool, &(field, what, min, max)| {
                tool.param(Param::number(field, what, min, max).optional())
            })
            .param(Param::bool("reset", "every one back to its default").default(false))
    }

    /// Use a [`Tool::numbers`] on `value`: `args` (JSON text) checked, `default` taken instead of
    /// `value` on `reset`, and each number given set as the field of its name (through the value's
    /// serde form). The value it makes, and the arguments checked (for the tool's own parameters).
    pub fn apply_to<T: Serialize + DeserializeOwned>(
        &self,
        value: &T,
        default: &T,
        args: &str,
    ) -> Result<(T, Args), String> {
        let args: Value = serde_json::from_str(args).map_err(|e| format!("{}: invalid JSON: {e}", self.name))?;
        let args = self.check(&args)?;
        let from = if args.flag("reset")? { default } else { value };
        let mut fields = serde_json::to_value(from).map_err(|e| format!("{}: {e}", self.name))?;
        for param in self.params.iter().filter(|p| matches!(p.kind, Kind::Number { .. })) {
            if let Some(number) = args.get(param.name) {
                fields[param.name] = number.clone();
            }
        }
        let made = serde_json::from_value(fields).map_err(|e| format!("{}: {e}", self.name))?;
        Ok((made, args))
    }

    /// The fields of `value` a [`Tool::numbers`] sets, by name: what it answers.
    pub fn numbers_of<T: Serialize>(&self, value: &T) -> Value {
        let fields = serde_json::to_value(value).unwrap_or(Value::Null);
        Value::Object(
            self.params
                .iter()
                .filter(|p| matches!(p.kind, Kind::Number { .. }))
                .map(|p| (p.name.to_string(), fields[p.name].clone()))
                .collect(),
        )
    }

    /// It acts on the op's actor (its player), so it needs one.
    pub fn on_actor(mut self) -> Tool {
        self.actor = true;
        self
    }

    pub fn param(mut self, param: Param) -> Tool {
        assert!(self.params.iter().all(|p| p.name != param.name), "`{}` has two `{}`", self.name, param.name);
        self.params.push(param);
        self
    }

    /// The tool as JSON: its name, group, summary, whether it acts on a player, its parameters in
    /// order (each a JSON Schema fragment with its `name`, `description` and whether it is
    /// `required`) and an example of its arguments.
    pub fn describe(&self) -> Value {
        let example: Map<String, Value> = self
            .params
            .iter()
            .filter(|p| p.presence != Presence::Optional)
            .map(|p| (p.name.to_string(), p.example()))
            .collect();
        json!({
            "name": self.name,
            "group": self.group,
            "summary": self.summary,
            "actor": self.actor,
            "params": self.params.iter().map(Param::describe).collect::<Vec<_>>(),
            "example": example,
        })
    }

    /// Check arguments (a JSON object, or null for none) against the parameters: no unknown
    /// names, every value of its kind and within its range or choices, every required one given.
    /// Returns them with defaults filled in, and optional ones left out when not given.
    pub fn check(&self, args: &Value) -> Result<Args, String> {
        let empty = Map::new();
        let given = match args {
            Value::Null => &empty,
            Value::Object(map) => map,
            other => return Err(format!("`{}` takes an object of arguments, not {other}", self.name)),
        };
        if let Some(unknown) = given.keys().find(|k| self.params.iter().all(|p| p.name != k.as_str())) {
            let names: Vec<&str> = self.params.iter().map(|p| p.name).collect();
            return Err(if names.is_empty() {
                format!("`{}` takes no arguments (got `{unknown}`)", self.name)
            } else {
                format!("`{}` has no parameter `{unknown}` (parameters: {})", self.name, names.join(", "))
            });
        }
        let mut checked = Map::new();
        for param in &self.params {
            match given.get(param.name).filter(|v| !v.is_null()) {
                Some(value) => {
                    let value =
                        param.kind.check(value).map_err(|why| format!("`{}`: `{}` {why}", self.name, param.name))?;
                    checked.insert(param.name.to_string(), value);
                }
                None => match &param.presence {
                    Presence::Default(value) => {
                        checked.insert(param.name.to_string(), value.clone());
                    }
                    Presence::Optional => {}
                    Presence::Required => {
                        return Err(format!("`{}` needs `{}`: {}", self.name, param.name, param.summary));
                    }
                },
            }
        }
        Ok(Args { tool: self.name, values: checked })
    }
}

/// A tool's arguments as it is handed them: checked against its parameters ([`Tool::check`]),
/// every one given or defaulted, by name, each of its parameter's kind. Read by kind: a required
/// parameter or one with a default by the plain reader (`text`, `number`, `whole`, `flag`,
/// `entity`, `list`: an error if it is not there, which is a tool reading what it did not
/// declare), an optional one by `maybe_…` (`None` when left out).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    tool: &'static str,
    values: Map<String, Value>,
}

impl Args {
    /// The tool they are for.
    pub fn tool(&self) -> &'static str {
        self.tool
    }

    /// Parameter `name`'s value as checked, if it is there (given, or defaulted).
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    /// Whether parameter `name` is there (given, or defaulted).
    pub fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    fn read<'a, T>(&'a self, name: &str, kind: &str, read: impl FnOnce(&'a Value) -> Option<T>) -> Result<T, String> {
        let value = self.values.get(name).ok_or_else(|| format!("`{}`: `{name}` was not given", self.tool))?;
        read(value).ok_or_else(|| format!("`{}`: `{name}` is {value}, not {kind}", self.tool))
    }

    /// A text or a choice.
    pub fn text(&self, name: &str) -> Result<&str, String> {
        self.read(name, "text", Value::as_str)
    }

    pub fn maybe_text(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Value::as_str)
    }

    /// A number (a whole one too).
    pub fn number(&self, name: &str) -> Result<f64, String> {
        self.read(name, "a number", Value::as_f64)
    }

    pub fn maybe_number(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(Value::as_f64)
    }

    /// A whole number, as `T` (its parameter's range is what makes it fit).
    pub fn whole<T: TryFrom<i64>>(&self, name: &str) -> Result<T, String> {
        self.read(name, "a whole number that fits", |v| T::try_from(v.as_i64()?).ok())
    }

    pub fn maybe_whole<T: TryFrom<i64>>(&self, name: &str) -> Option<T> {
        self.get(name).and_then(Value::as_i64).and_then(|v| T::try_from(v).ok())
    }

    /// True or false.
    pub fn flag(&self, name: &str) -> Result<bool, String> {
        self.read(name, "true or false", Value::as_bool)
    }

    pub fn maybe_flag(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(Value::as_bool)
    }

    /// An entity of the world, by id.
    pub fn entity(&self, name: &str) -> Result<EntityId, String> {
        self.read(name, "an entity", |v| v.as_u64().map(EntityId))
    }

    pub fn maybe_entity(&self, name: &str) -> Option<EntityId> {
        self.get(name).and_then(Value::as_u64).map(EntityId)
    }

    /// A list of texts or choices ([`Param::list`]), in the order given.
    pub fn list(&self, name: &str) -> Result<Vec<&str>, String> {
        self.read(name, "a list of texts", |v| v.as_array()?.iter().map(Value::as_str).collect())
    }

    /// The arguments as a struct of the tool's own (its fields named as its parameters).
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T, String> {
        T::deserialize(&Value::Object(self.values.clone())).map_err(|e| format!("`{}`: {e}", self.tool))
    }

    /// The arguments as JSON: an object of every one there, by name.
    pub fn to_json(&self) -> Value {
        Value::Object(self.values.clone())
    }
}

impl Serialize for Args {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.values.serialize(s)
    }
}

/// One parameter of a [`Tool`].
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub summary: &'static str,
    pub kind: Kind,
    pub presence: Presence,
    /// Where an interface finds values to offer for it ([`Param::suggest`]).
    pub suggest: Option<Suggest>,
}

/// Values to offer for a parameter, answered by another tool against the world as it is (what a
/// fixed [`Kind::Choice`] cannot list: the world's own skills, say). An interface runs `tool`
/// with `args` and, over them, the values its form holds for the parameters `tool` also has, and
/// offers what it answers: `{ "options": [{ "value": .., "label": .. }] }`. Only offered: the
/// parameter still takes what its [`Kind`] does.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggest {
    pub tool: &'static str,
    pub args: Value,
}

/// What a parameter takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Number {
        min: f64,
        max: f64,
    },
    Integer {
        min: i64,
        max: i64,
    },
    /// One of these (the game's content: blueprints, prop kinds, places).
    Choice(Vec<String>),
    /// Free text, at most this many bytes.
    Text {
        max: usize,
    },
    /// An entity of the world, by id.
    Entity,
    /// Values of the kind it holds, in order ([`Param::list`]): a JSON array, or, of text or
    /// choices, one text of them separated by commas (what a text field gives), empty ones dropped.
    List(Box<Kind>),
}

/// Whether a parameter must be given.
#[derive(Clone, Debug, PartialEq)]
pub enum Presence {
    Required,
    /// Taken as this when not given.
    Default(Value),
    /// May be left out; the tool decides what that means (`y`: on the ground).
    Optional,
}

impl Param {
    fn new(name: &'static str, summary: &'static str, kind: Kind) -> Param {
        Param { name, summary, kind, presence: Presence::Required, suggest: None }
    }

    pub fn bool(name: &'static str, summary: &'static str) -> Param {
        Param::new(name, summary, Kind::Bool)
    }

    pub fn number(name: &'static str, summary: &'static str, min: f64, max: f64) -> Param {
        Param::new(name, summary, Kind::Number { min, max })
    }

    pub fn integer(name: &'static str, summary: &'static str, min: i64, max: i64) -> Param {
        Param::new(name, summary, Kind::Integer { min, max })
    }

    pub fn choice(
        name: &'static str,
        summary: &'static str,
        options: impl IntoIterator<Item = impl Into<String>>,
    ) -> Param {
        Param::new(name, summary, Kind::Choice(options.into_iter().map(Into::into).collect()))
    }

    pub fn text(name: &'static str, summary: &'static str, max: usize) -> Param {
        Param::new(name, summary, Kind::Text { max })
    }

    pub fn entity(name: &'static str, summary: &'static str) -> Param {
        Param::new(name, summary, Kind::Entity)
    }

    /// Taken as `value` when not given (checked: a default the parameter would refuse is a bug).
    pub fn default(mut self, value: impl Into<Value>) -> Param {
        let value = value.into();
        if let Err(why) = self.kind.check(&value) {
            panic!("the default of `{}` {why}", self.name);
        }
        self.presence = Presence::Default(value);
        self
    }

    /// It takes a list of what it took ([`Kind::List`]), in order: say so before its default.
    pub fn list(mut self) -> Param {
        assert!(self.presence == Presence::Required, "`{}`: make it a list before giving its default", self.name);
        self.kind = Kind::List(Box::new(self.kind));
        self
    }

    /// May be left out.
    pub fn optional(mut self) -> Param {
        self.presence = Presence::Optional;
        self
    }

    /// Values for it are offered by tool `tool`, run with `args` (see [`Suggest`]).
    pub fn suggest(mut self, tool: &'static str, args: Value) -> Param {
        assert!(args.is_object(), "the args `{}` is suggested with are an object", self.name);
        self.suggest = Some(Suggest { tool, args });
        self
    }

    fn describe(&self) -> Value {
        let mut schema = self.kind.schema();
        schema["name"] = self.name.into();
        schema["description"] = self.summary.into();
        schema["required"] = (self.presence == Presence::Required).into();
        if let Presence::Default(value) = &self.presence {
            schema["default"] = value.clone();
        }
        if let Some(suggest) = &self.suggest {
            schema["suggest"] = json!({ "tool": suggest.tool, "args": suggest.args });
        }
        schema
    }

    fn example(&self) -> Value {
        if let Presence::Default(value) = &self.presence {
            return value.clone();
        }
        self.kind.example()
    }
}

impl Kind {
    /// Its JSON Schema fragment.
    fn schema(&self) -> Value {
        match self {
            Kind::Bool => json!({ "type": "boolean" }),
            Kind::Number { min, max } => json!({ "type": "number", "minimum": min, "maximum": max }),
            Kind::Integer { min, max } => json!({ "type": "integer", "minimum": min, "maximum": max }),
            Kind::Choice(options) => json!({ "type": "string", "enum": options }),
            Kind::Text { max } => json!({ "type": "string", "maxLength": max }),
            Kind::Entity => json!({ "type": "integer", "format": "entity", "minimum": 1 }),
            Kind::List(item) => json!({ "type": "array", "items": item.schema() }),
        }
    }

    fn example(&self) -> Value {
        match self {
            Kind::Bool => true.into(),
            Kind::Number { min, max } => (if *min <= 0.0 && 0.0 <= *max { 0.0 } else { *min }).into(),
            Kind::Integer { min, max } => (if *min <= 0 && 0 <= *max { 0 } else { *min }).into(),
            Kind::Choice(options) => options.first().cloned().unwrap_or_default().into(),
            Kind::Text { .. } => "".into(),
            Kind::Entity => 1.into(),
            Kind::List(_) => Value::Array(Vec::new()),
        }
    }

    /// The value, as the tool will see it, or why it is not one of this kind.
    fn check(&self, value: &Value) -> Result<Value, String> {
        match self {
            Kind::Bool => value.as_bool().map(Value::from).ok_or_else(|| format!("is true or false, not {value}")),
            Kind::Number { min, max } => match value.as_f64() {
                Some(x) if x.is_finite() && *min <= x && x <= *max => Ok(x.into()),
                _ => Err(format!("is a number from {min} to {max}, not {value}")),
            },
            Kind::Integer { min, max } => match value.as_i64() {
                Some(x) if *min <= x && x <= *max => Ok(x.into()),
                _ => Err(format!("is a whole number from {min} to {max}, not {value}")),
            },
            Kind::Choice(options) => match value.as_str() {
                Some(s) if options.iter().any(|o| o == s) => Ok(s.into()),
                _ => {
                    let shown: Vec<&str> = options.iter().take(24).map(String::as_str).collect();
                    let more = if options.len() > shown.len() { ", …" } else { "" };
                    Err(format!("is one of {}{more}, not {value}", shown.join(", ")))
                }
            },
            Kind::Text { max } => match value.as_str() {
                Some(s) if s.len() <= *max => Ok(s.into()),
                _ => Err(format!("is text of at most {max} bytes, not {value}")),
            },
            Kind::Entity => match value.as_u64() {
                Some(id) if id > 0 => Ok(id.into()),
                _ => Err(format!("is an entity id, not {value}")),
            },
            Kind::List(item) => {
                let split: Vec<Value>;
                let items = match value {
                    Value::Array(items) => items,
                    Value::String(text) if matches!(**item, Kind::Text { .. } | Kind::Choice(_)) => {
                        split = text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(Value::from).collect();
                        &split
                    }
                    _ => return Err(format!("is a list, not {value}")),
                };
                let checked =
                    items.iter().enumerate().map(|(i, v)| item.check(v).map_err(|why| format!("[{i}] {why}")));
                Ok(Value::Array(checked.collect::<Result<_, _>>()?))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Lens {
        near: f64,
        far: f64,
        label: String,
    }

    #[test]
    fn numbers_set_the_fields_given_and_reset_puts_the_default_back() {
        let tool = Tool::numbers("lens", "view", "a lens", &[("near", "near", 0.0, 10.0), ("far", "far", 0.0, 100.0)])
            .param(Param::bool("flip", "flip it").default(false));
        let default = Lens { near: 1.0, far: 50.0, label: "a".into() };
        let now = Lens { near: 2.0, far: 60.0, label: "b".into() };
        let (made, args) = tool.apply_to(&now, &default, r#"{"far": 70, "flip": true}"#).unwrap();
        assert_eq!(made, Lens { near: 2.0, far: 70.0, label: "b".into() });
        assert_eq!(args.flag("flip"), Ok(true));
        let (made, _) = tool.apply_to(&now, &default, r#"{"reset": true, "near": 3}"#).unwrap();
        assert_eq!(made, Lens { near: 3.0, far: 50.0, label: "a".into() });
        assert!(tool.apply_to(&now, &default, r#"{"near": 11}"#).is_err());
        assert_eq!(tool.numbers_of(&now), json!({ "near": 2.0, "far": 60.0 }));
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Bind {
        key: String,
        skills: Vec<String>,
        times: u32,
    }

    #[test]
    fn arguments_are_read_by_kind_with_their_defaults_and_a_list_from_an_array_or_a_text() {
        let tool = Tool::new("bind", "skills", "put skills on a key")
            .param(Param::choice("key", "which key", ["q", "e"]))
            .param(Param::text("skills", "skill ids, in order", 16).list().default(json!([])))
            .param(Param::integer("times", "how often", 1, 9).default(1))
            .param(Param::entity("on", "whose").optional());
        let args = tool.check(&json!({ "key": "q", "skills": ["kunai", "dash"] })).unwrap();
        assert_eq!((args.text("key"), args.list("skills")), (Ok("q"), Ok(vec!["kunai", "dash"])));
        assert_eq!(args.whole::<u32>("times"), Ok(1), "its default, said once");
        assert_eq!((args.maybe_entity("on"), args.has("on")), (None, false), "optional, left out");
        assert!(args.text("missing").unwrap_err().contains("not given"));
        assert!(args.whole::<u8>("key").is_err(), "a text is no number");
        let typed = tool.check(&json!({ "key": "e", "skills": " kunai, ,dash ", "on": 7 })).unwrap();
        assert_eq!(typed.list("skills"), Ok(vec!["kunai", "dash"]), "a text field's commas, empties dropped");
        assert_eq!(typed.maybe_entity("on"), Some(EntityId(7)));
        assert_eq!(
            typed.parse::<Bind>(),
            Ok(Bind { key: "e".into(), skills: vec!["kunai".into(), "dash".into()], times: 1 })
        );
        assert!(tool.check(&json!({ "key": "q", "skills": ["far-too-long-a-skill-id"] })).unwrap_err().contains("[0]"));
        assert!(tool.check(&json!({ "key": "q", "skills": 3 })).is_err());
        assert_eq!(tool.describe()["params"][1]["type"], "array");
        assert_eq!(tool.describe()["params"][1]["items"]["maxLength"], 16);
        assert_eq!(
            serde_json::to_value(&args).unwrap(),
            json!({ "key": "q", "skills": ["kunai", "dash"], "times": 1 })
        );
    }
}
