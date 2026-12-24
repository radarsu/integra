//! Animation graphs: data-driven state machines over typed parameters, in layers, whose states
//! play key poses, sequences of them, blends, or a game's own procedural nodes, and whose
//! transitions are inertialized ([`inertia`](super::inertia)) rather than crossfaded.
//!
//! A game turns what its rules replicate into a graph's [`Params`] each frame (one small function
//! per body family) and steps the graph ([`Graph::step`]); which state each layer is in, and when
//! it changed, is the graph's to say, from data:
//!
//! ```json
//! { "params": { "defeated": "bool", "struck": "trigger", "speed": "float",
//!               "action": { "enum": ["none", "smash", "stagger"] }, "phase": { "enum": ["windup", "active", "recover"] } },
//!   "layers": [ {
//!     "states": [
//!       { "name": "down", "when": { "defeated": true }, "node": { "pose": "collapse" } },
//!       { "name": "reel", "when": { "action": "stagger" }, "restart": "struck", "node": { "node": "reel" } },
//!       { "name": "smash.windup", "when": { "action": "smash", "phase": "windup" },
//!         "node": { "sequence": [ { "at": 0, "pose": "stance" }, { "at": 0.5, "pose": "raised", "ease": "smooth" } ], "by": "progress" } },
//!       { "name": "move", "when": {}, "node": { "blend": { "by": "speed", "points": [ [0, { "pose": "stance" }], [4, { "node": "gallop" }] ] } } } ],
//!     "transitions": [ { "from": "rush.active", "to": "crash", "when": { "action": "toppled" } } ],
//!     "blends": [ { "to": "down", "seconds": 0.85 }, { "from": "rest", "seconds": 0.45 }, { "to": "*.active", "seconds": 0.04 } ],
//!     "blend": 0.22 } ] }
//! ```
//!
//! - **Params** are `bool`, `float`, `int`, `trigger` (true for the one step it is set in) or an
//!   `enum` of names (an `int` data may compare by name).
//! - **Entering a state.** Each step, a layer first takes the first of its `transitions` whose
//!   `from` names the state it is in and whose `when` holds; else stays while its state's `hold`
//!   holds; else enters the first state, in order, whose `when` holds (`{}` always holds: the
//!   default, last). A state without `when` is entered only by a transition. Entering the state it
//!   is in already does nothing, unless its `restart` trigger fired: then it starts over.
//! - **Conditions** map params to a value (equal), or to `{"gt": x}`, `{"lt": x}`, `{"ge": x}`,
//!   `{"le": x}`, `{"in": [...]}` or `{"not": v}`, or several of these at once; all must hold.
//! - **Blends.** A change of state is inertialized over the first of the layer's `blends` whose
//!   `from` and `to` (names, with `*` matching any run of characters, or lists of them; either
//!   left out matches anything) match, else over its `blend`; a transition may say its own.
//! - **Nodes**: `{"pose": name}` (a key pose of the graph's [`Poses`]), `{"sequence": keys, "by":
//!   "progress" | "time" | param}` (poses at moments, eased between: `linear` or `smooth`), `{"blend":
//!   {"by": param, "points": [[value, node], ...]}}` (a blend space over one param), `{"node":
//!   name}` (the game's own, [`Nodes::node`]), `{"pass": true}` (an upper layer leaving what is
//!   under it).
//! - **Layers** after the first lay their nodes over what is under them, but only on what their
//!   `mask` names: chains and limbs by name, the root, lying.
//! - **Curves** are named scalars the states drive besides the posture (how bright a glow burns,
//!   how far a light is pushed towards another colour), read with [`Graph::sample`]: the graph's
//!   `curves` names each with the value it rests at, and a layer's `curves` rules say what its
//!   states make of them. A rule holds in the `states` it names (patterns; left out: any) while
//!   its `when` holds, and gives each curve it names a value: a number, or
//!   `{"keys": [[x, value], ...], "by": "progress" | "time" | param, "ease": ...}` (clamped past
//!   its ends), either times `1 + Σ waves` on the caller's clock (`{"amp", "hz", "phase"}`, the
//!   phase in turns; `"half": true` keeps only its upper half): a flicker, a pulse. A curve takes
//!   the value of the first rule that holds and names it, upper layers before lower; else it rests.
//!
//! ```json
//! { "curves": { "eye": 1.0 },
//!   "layers": [ { "curves": [
//!     { "when": { "defeated": true }, "values": { "eye": 0.1 } },
//!     { "states": "*.windup", "values": { "eye": { "keys": [[0, 1], [1, 3]], "ease": "smooth", "waves": [{ "amp": 0.1, "hz": 4 }] } } } ],
//!     "states": [ ... ] } ] }
//! ```
//!
//! Stepping, evaluating and sampling allocate nothing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::posture::{KeyPose, Poses, Posture};
use super::rig::Rig;

/// Which of a posture's channels a layer lays over the layers under it: the root, chain bones (by
/// their turns' places), limbs, and lying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channels {
    pub root: bool,
    pub turns: u64,
    pub limbs: u32,
    pub lie: bool,
}

impl Channels {
    pub const ALL: Channels = Channels { root: true, turns: u64::MAX, limbs: u32::MAX, lie: true };
}

/// A graph as data (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphSpec {
    #[serde(default)]
    pub params: BTreeMap<String, ParamSpec>,
    pub layers: Vec<LayerSpec>,
    /// The key poses its nodes play.
    #[serde(default)]
    pub poses: BTreeMap<String, KeyPose>,
    /// The curves its layers drive, each with the value it rests at where no rule gives one.
    #[serde(default)]
    pub curves: BTreeMap<String, f32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ParamSpec {
    Kind(ParamKind),
    Enum { r#enum: Vec<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamKind {
    Bool,
    Float,
    Int,
    Trigger,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayerSpec {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mask: Option<MaskSpec>,
    pub states: Vec<StateSpec>,
    #[serde(default)]
    pub transitions: Vec<TransitionSpec>,
    #[serde(default)]
    pub blends: Vec<BlendSpec>,
    /// Seconds a change of state blends over when no `blends` entry matches.
    #[serde(default = "default_blend")]
    pub blend: f32,
    /// What its states make of the graph's curves (see the module docs).
    #[serde(default)]
    pub curves: Vec<CurveRuleSpec>,
}

fn default_blend() -> f32 {
    0.2
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MaskSpec {
    #[serde(default)]
    pub chains: Vec<String>,
    #[serde(default)]
    pub limbs: Vec<String>,
    #[serde(default)]
    pub root: bool,
    #[serde(default)]
    pub lie: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StateSpec {
    pub name: String,
    #[serde(default)]
    pub when: Option<BTreeMap<String, CondSpec>>,
    #[serde(default)]
    pub hold: Option<BTreeMap<String, CondSpec>>,
    /// A trigger that starts it over when it is entered again.
    #[serde(default)]
    pub restart: Option<String>,
    /// Seconds it blends over when started over.
    #[serde(default)]
    pub restart_blend: Option<f32>,
    pub node: NodeSpec,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionSpec {
    pub from: Names,
    pub to: String,
    #[serde(default)]
    pub when: BTreeMap<String, CondSpec>,
    #[serde(default)]
    pub blend: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlendSpec {
    #[serde(default)]
    pub from: Option<Names>,
    #[serde(default)]
    pub to: Option<Names>,
    pub seconds: f32,
}

/// A name pattern or a list of them (`*` matches any run of characters).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Names {
    One(String),
    Many(Vec<String>),
}

impl Names {
    fn matches(&self, name: &str) -> bool {
        match self {
            Names::One(p) => glob(p, name),
            Names::Many(ps) => ps.iter().any(|p| glob(p, name)),
        }
    }
}

/// Whether `name` matches `pattern`, `*` matching any run of characters.
pub fn glob(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, rest)) => {
            let Some(tail) = name.strip_prefix(head) else { return false };
            if rest.is_empty() {
                return true;
            }
            (0..=tail.len()).any(|i| tail.is_char_boundary(i) && glob(rest, &tail[i..]))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum CondSpec {
    Bool(bool),
    Number(f32),
    Name(String),
    Op(OpSpec),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpSpec {
    #[serde(default)]
    pub gt: Option<f32>,
    #[serde(default)]
    pub lt: Option<f32>,
    #[serde(default)]
    pub ge: Option<f32>,
    #[serde(default)]
    pub le: Option<f32>,
    #[serde(default)]
    pub r#in: Option<Vec<CondSpec>>,
    #[serde(default)]
    pub not: Option<Box<CondSpec>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum NodeSpec {
    Pose {
        pose: String,
    },
    Sequence {
        sequence: Vec<KeySpec>,
        #[serde(default = "progress")]
        by: String,
    },
    Blend {
        blend: BlendNodeSpec,
    },
    Node {
        node: String,
    },
    Pass {
        pass: bool,
    },
}

fn progress() -> String {
    "progress".into()
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KeySpec {
    pub at: f32,
    pub pose: String,
    #[serde(default)]
    pub ease: Ease,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ease {
    #[default]
    Linear,
    Smooth,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlendNodeSpec {
    pub by: String,
    pub points: Vec<(f32, NodeSpec)>,
}

/// A layer's rule for the graph's curves: the states it holds in (none named: any) and while
/// what holds, and the value it gives each curve it names.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CurveRuleSpec {
    #[serde(default)]
    pub states: Option<Names>,
    #[serde(default)]
    pub when: BTreeMap<String, CondSpec>,
    pub values: BTreeMap<String, CurveSpec>,
}

/// A curve's value under a rule: a number, or a shape.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum CurveSpec {
    Value(f32),
    Shape(ShapeSpec),
}

/// A number (`value`) or keys eased between by the state's progress, its seconds or a param,
/// either times `1 + Σ waves`.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeSpec {
    #[serde(default)]
    pub value: Option<f32>,
    /// `[x, value]`, x rising.
    #[serde(default)]
    pub keys: Vec<(f32, f32)>,
    #[serde(default = "progress")]
    pub by: String,
    #[serde(default)]
    pub ease: Ease,
    #[serde(default)]
    pub waves: Vec<WaveSpec>,
}

/// A sine on the caller's clock: `amp · sin(2π (hz · t + phase))`, only its upper half if `half`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WaveSpec {
    pub amp: f32,
    pub hz: f32,
    #[serde(default)]
    pub phase: f32,
    #[serde(default)]
    pub half: bool,
}

/// A param's place in a graph's [`Params`].
pub type ParamId = usize;

/// A graph's params as a figure has them this step.
#[derive(Clone, Debug, Default)]
pub struct Params {
    values: Vec<f32>,
    triggers: Vec<bool>,
}

impl Params {
    pub fn set(&mut self, id: ParamId, value: f32) {
        self.values[id] = value;
    }

    pub fn set_bool(&mut self, id: ParamId, value: bool) {
        self.values[id] = if value { 1.0 } else { 0.0 };
    }

    /// Fire trigger `id`: it holds for the next step only.
    pub fn trigger(&mut self, id: ParamId) {
        self.triggers[id] = true;
    }

    pub fn get(&self, id: ParamId) -> f32 {
        self.values[id]
    }

    fn holds(&self, cond: &Cond) -> bool {
        let v = self.values[cond.param];
        match &cond.test {
            Test::Eq(x) => v == *x,
            Test::Ne(x) => v != *x,
            Test::Gt(x) => v > *x,
            Test::Lt(x) => v < *x,
            Test::Ge(x) => v >= *x,
            Test::Le(x) => v <= *x,
            Test::In(xs) => xs.contains(&v),
            Test::Fired(want) => self.triggers[cond.param] == *want,
        }
    }

    fn all(&self, conds: &[Cond]) -> bool {
        conds.iter().all(|c| self.holds(c))
    }
}

#[derive(Clone, Debug)]
struct Cond {
    param: ParamId,
    test: Test,
}

#[derive(Clone, Debug)]
enum Test {
    Eq(f32),
    Ne(f32),
    Gt(f32),
    Lt(f32),
    Ge(f32),
    Le(f32),
    In(Vec<f32>),
    Fired(bool),
}

/// What a node plays, compiled.
#[derive(Clone, Debug)]
pub enum Node {
    Pose(usize),
    Sequence {
        keys: Vec<(f32, usize, Ease)>,
        by: By,
    },
    Blend {
        by: ParamId,
        points: Vec<(f32, Node)>,
    },
    /// The game's own, by its index in [`Graph::nodes`].
    Custom(usize),
    Pass,
}

/// What a sequence runs by: the state's progress (a param named `progress`, 0..1), seconds in
/// the state, or another param.
#[derive(Clone, Copy, Debug)]
pub enum By {
    Time,
    Param(ParamId),
}

/// A curve's place in a graph's [`Graph::curves`].
pub type CurveId = usize;

/// A curve's value under a rule, compiled (see [`ShapeSpec`]).
#[derive(Clone, Debug)]
pub struct Curve {
    keys: Vec<(f32, f32)>,
    by: By,
    ease: Ease,
    waves: Vec<Wave>,
}

#[derive(Clone, Copy, Debug)]
struct Wave {
    amp: f32,
    /// Radians a second, and radians.
    rate: f32,
    phase: f32,
    half: bool,
}

impl Curve {
    /// Its value `since` seconds into its state under `params`, at `clock` seconds.
    pub fn at(&self, since: f32, params: &Params, clock: f32) -> f32 {
        let x = match self.by {
            By::Time => since,
            By::Param(p) => params.get(p),
        };
        let keys = &self.keys;
        let base = match keys.iter().position(|k| k.0 > x) {
            Some(0) => keys[0].1,
            None => keys[keys.len() - 1].1,
            Some(i) => {
                let (a, b) = (keys[i - 1], keys[i]);
                let t = ((x - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
                a.1 + (b.1 - a.1) * eased(self.ease, t)
            }
        };
        if self.waves.is_empty() {
            return base;
        }
        let wobble: f32 = self
            .waves
            .iter()
            .map(|w| {
                let s = (clock * w.rate + w.phase).sin();
                w.amp * if w.half { s.max(0.0) } else { s }
            })
            .sum();
        base * (1.0 + wobble)
    }
}

fn eased(ease: Ease, t: f32) -> f32 {
    match ease {
        Ease::Linear => t,
        Ease::Smooth => t * t * (3.0 - 2.0 * t),
    }
}

/// A layer's curve rule, compiled: per state of its layer whether it holds there, what else must
/// hold, and its curves' values.
#[derive(Clone, Debug)]
struct CurveRule {
    states: Vec<bool>,
    when: Vec<Cond>,
    values: Vec<(CurveId, Curve)>,
}

#[derive(Clone, Debug)]
pub struct State {
    pub name: String,
    when: Option<Vec<Cond>>,
    hold: Option<Vec<Cond>>,
    restart: Option<ParamId>,
    restart_blend: Option<f32>,
    pub node: Node,
}

#[derive(Clone, Debug)]
struct Transition {
    from: Vec<usize>,
    to: usize,
    when: Vec<Cond>,
    blend: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub states: Vec<State>,
    transitions: Vec<Transition>,
    /// Per (from, to), the seconds a change blends over.
    blends: Vec<f32>,
    /// What it lays over the layers under it, and the skeleton's bones that moves (a chain's, a
    /// limb's, and every bone hanging from them): what a change of its state blends.
    pub channels: Channels,
    pub bones: Vec<bool>,
    curves: Vec<CurveRule>,
}

/// A graph compiled against a rig (see the module docs).
#[derive(Clone, Debug)]
pub struct Graph {
    params: Vec<(String, ParamKind, Vec<String>)>,
    pub layers: Vec<Layer>,
    pub poses: Poses,
    /// The game's nodes it names, by name: [`Nodes::node`] is asked for them by index.
    pub nodes: Vec<String>,
    /// Its curves by name, each with the value it rests at.
    pub curves: Vec<(String, f32)>,
}

/// A figure's place in a graph: each layer's state, since when, and what changed this step.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub layers: Vec<LayerState>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LayerState {
    pub state: usize,
    /// Seconds in it.
    pub since: f32,
    /// Changed into it this step (or started over), from which state and over how long.
    pub changed: Option<(Option<usize>, f32)>,
    started: bool,
}

/// What evaluating a graph asks of the game: its own nodes.
pub trait Nodes {
    /// Node `index` of [`Graph::nodes`] for a figure `since` seconds in its state, into `out`
    /// (which holds the layers' posture under it so far).
    fn node(&mut self, index: usize, since: f32, params: &Params, poses: &Poses, out: &mut Posture);
}

impl Graph {
    pub fn parse(json: &str, rig: &Rig) -> Result<Graph, String> {
        let spec: GraphSpec = serde_json::from_str(json).map_err(|e| e.to_string())?;
        Graph::compile(&spec, rig)
    }

    /// `spec` compiled for `rig`: an unknown param, state, pose, chain or limb is an error.
    pub fn compile(spec: &GraphSpec, rig: &Rig) -> Result<Graph, String> {
        let poses = Poses::resolve(&spec.poses, rig)?;
        let params: Vec<(String, ParamKind, Vec<String>)> = spec
            .params
            .iter()
            .map(|(name, p)| match p {
                ParamSpec::Kind(kind) => (name.clone(), *kind, Vec::new()),
                ParamSpec::Enum { r#enum } => (name.clone(), ParamKind::Int, r#enum.clone()),
            })
            .collect();
        let curves = spec.curves.iter().map(|(name, rest)| (name.clone(), *rest)).collect();
        let mut graph = Graph { params, layers: Vec::new(), poses, nodes: Vec::new(), curves };
        if spec.layers.is_empty() {
            return Err("a graph has at least one layer".into());
        }
        for (l, layer) in spec.layers.iter().enumerate() {
            let named = |what: String| format!("layer {l} ({}): {what}", layer.name);
            let mut states = Vec::new();
            for s in &layer.states {
                let conds = |c: &Option<BTreeMap<String, CondSpec>>| -> Result<Option<Vec<Cond>>, String> {
                    c.as_ref().map(|c| graph.conditions(c)).transpose()
                };
                let restart = s.restart.as_deref().map(|t| graph.param(t).ok_or(format!("no param `{t}`"))).transpose();
                states.push(State {
                    name: s.name.clone(),
                    when: conds(&s.when).map_err(named)?,
                    hold: conds(&s.hold).map_err(named)?,
                    restart: restart.map_err(named)?,
                    restart_blend: s.restart_blend,
                    node: graph.node(&s.node).map_err(|e| named(format!("state `{}`: {e}", s.name)))?,
                });
            }
            let index = |name: &str| states.iter().position(|s: &State| s.name == name);
            let mut transitions = Vec::new();
            for t in &layer.transitions {
                let from: Vec<usize> =
                    states.iter().enumerate().filter(|(_, s)| t.from.matches(&s.name)).map(|(i, _)| i).collect();
                let to = index(&t.to).ok_or_else(|| named(format!("no state `{}`", t.to)))?;
                transitions.push(Transition {
                    from,
                    to,
                    when: graph.conditions(&t.when).map_err(named)?,
                    blend: t.blend,
                });
            }
            let n = states.len();
            let mut blends = vec![layer.blend; n * n];
            for (from, a) in states.iter().enumerate() {
                for (to, b) in states.iter().enumerate() {
                    let found = layer.blends.iter().find(|bl| {
                        bl.from.as_ref().is_none_or(|f| f.matches(&a.name))
                            && bl.to.as_ref().is_none_or(|t| t.matches(&b.name))
                    });
                    if let Some(found) = found {
                        blends[from * n + to] = found.seconds;
                    }
                }
            }
            let channels = match &layer.mask {
                None => Channels::ALL,
                Some(mask) => {
                    let mut c = Channels { root: mask.root, turns: 0, limbs: 0, lie: mask.lie };
                    for chain in &mask.chains {
                        let found = rig.chain(chain).ok_or_else(|| named(format!("no chain `{chain}`")))?;
                        for k in 0..found.bones.len() {
                            c.turns |= 1u64 << (found.first + k);
                        }
                    }
                    for limb in &mask.limbs {
                        c.limbs |= 1 << rig.limb(limb).ok_or_else(|| named(format!("no limb `{limb}`")))?;
                    }
                    c
                }
            };
            let bones = moved(rig, &channels);
            let curves = layer
                .curves
                .iter()
                .map(|rule| graph.curve_rule(rule, &states))
                .collect::<Result<Vec<_>, String>>()
                .map_err(named)?;
            graph.layers.push(Layer { name: layer.name.clone(), states, transitions, blends, channels, bones, curves });
        }
        Ok(graph)
    }

    fn conditions(&self, conds: &BTreeMap<String, CondSpec>) -> Result<Vec<Cond>, String> {
        let mut all = Vec::new();
        for (name, c) in conds {
            let param = self.param(name).ok_or_else(|| format!("no param `{name}`"))?;
            let (_, kind, names) = &self.params[param];
            let value = |c: &CondSpec| -> Result<f32, String> {
                match c {
                    CondSpec::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
                    CondSpec::Number(x) => Ok(*x),
                    CondSpec::Name(n) => names
                        .iter()
                        .position(|v| v == n)
                        .map(|i| i as f32)
                        .ok_or_else(|| format!("param `{name}` has no value `{n}`")),
                    CondSpec::Op(_) => Err(format!("param `{name}`: a value, not a test")),
                }
            };
            let tests = match (kind, c) {
                (ParamKind::Trigger, CondSpec::Bool(b)) => vec![Test::Fired(*b)],
                (ParamKind::Trigger, _) => return Err(format!("trigger `{name}`: true or false")),
                (_, CondSpec::Op(op)) => {
                    let mut tests: Vec<Test> =
                        [op.gt.map(Test::Gt), op.lt.map(Test::Lt), op.ge.map(Test::Ge), op.le.map(Test::Le)]
                            .into_iter()
                            .flatten()
                            .collect();
                    if let Some(xs) = &op.r#in {
                        tests.push(Test::In(xs.iter().map(value).collect::<Result<_, _>>()?));
                    }
                    if let Some(x) = &op.not {
                        tests.push(Test::Ne(value(x)?));
                    }
                    if tests.is_empty() {
                        return Err(format!("param `{name}`: an empty test"));
                    }
                    tests
                }
                (_, c) => vec![Test::Eq(value(c)?)],
            };
            all.extend(tests.into_iter().map(|test| Cond { param, test }));
        }
        Ok(all)
    }

    fn node(&mut self, spec: &NodeSpec) -> Result<Node, String> {
        Ok(match spec {
            NodeSpec::Pose { pose } => Node::Pose(self.poses.index(pose).ok_or_else(|| format!("no pose `{pose}`"))?),
            NodeSpec::Sequence { sequence, by } => {
                if sequence.is_empty() {
                    return Err("an empty sequence".into());
                }
                let keys = sequence
                    .iter()
                    .map(|k| {
                        Ok((k.at, self.poses.index(&k.pose).ok_or_else(|| format!("no pose `{}`", k.pose))?, k.ease))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                if keys.windows(2).any(|w| w[1].0 < w[0].0) {
                    return Err("a sequence's keys go back in time".into());
                }
                let by = match by.as_str() {
                    "time" => By::Time,
                    name => By::Param(self.param(name).ok_or_else(|| format!("no param `{name}`"))?),
                };
                Node::Sequence { keys, by }
            }
            NodeSpec::Blend { blend } => {
                let by = self.param(&blend.by).ok_or_else(|| format!("no param `{}`", blend.by))?;
                let points =
                    blend.points.iter().map(|(at, n)| Ok((*at, self.node(n)?))).collect::<Result<Vec<_>, String>>()?;
                if points.is_empty() || points.windows(2).any(|w| w[1].0 <= w[0].0) {
                    return Err("a blend's points rise".into());
                }
                Node::Blend { by, points }
            }
            NodeSpec::Node { node } => match self.nodes.iter().position(|n| n == node) {
                Some(i) => Node::Custom(i),
                None => {
                    self.nodes.push(node.clone());
                    Node::Custom(self.nodes.len() - 1)
                }
            },
            NodeSpec::Pass { .. } => Node::Pass,
        })
    }

    fn curve_rule(&self, rule: &CurveRuleSpec, states: &[State]) -> Result<CurveRule, String> {
        let held: Vec<bool> = states.iter().map(|s| rule.states.as_ref().is_none_or(|n| n.matches(&s.name))).collect();
        if !held.contains(&true) {
            let names = serde_json::to_string(&rule.states).unwrap_or_default();
            return Err(format!("a curve rule for {names} holds in no state"));
        }
        let values = rule
            .values
            .iter()
            .map(|(name, spec)| {
                let id = self.curve(name).ok_or_else(|| format!("no curve `{name}`"))?;
                Ok((id, self.shape(spec).map_err(|e| format!("curve `{name}`: {e}"))?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(CurveRule { states: held, when: self.conditions(&rule.when)?, values })
    }

    fn shape(&self, spec: &CurveSpec) -> Result<Curve, String> {
        let constant =
            |value: f32| Curve { keys: vec![(0.0, value)], by: By::Time, ease: Ease::Linear, waves: Vec::new() };
        let shape = match spec {
            CurveSpec::Value(value) => return Ok(constant(*value)),
            CurveSpec::Shape(shape) => shape,
        };
        let mut curve = match (shape.value, shape.keys.is_empty()) {
            (Some(value), true) => constant(value),
            (None, false) => {
                if shape.keys.windows(2).any(|w| w[1].0 < w[0].0) {
                    return Err("its keys go back".into());
                }
                let by = match shape.by.as_str() {
                    "time" => By::Time,
                    name => By::Param(self.param(name).ok_or_else(|| format!("no param `{name}`"))?),
                };
                Curve { keys: shape.keys.clone(), by, ease: shape.ease, waves: Vec::new() }
            }
            _ => return Err("one of a `value` and `keys`".into()),
        };
        curve.waves = shape
            .waves
            .iter()
            .map(|w| Wave {
                amp: w.amp,
                rate: std::f32::consts::TAU * w.hz,
                phase: std::f32::consts::TAU * w.phase,
                half: w.half,
            })
            .collect();
        Ok(curve)
    }

    /// Curve `name`'s place, if the graph has it.
    pub fn curve(&self, name: &str) -> Option<CurveId> {
        self.curves.iter().position(|(n, _)| n == name)
    }

    /// Curve `curve`'s value for `machine` under `params`, at `clock` seconds (what its waves
    /// run on): the first rule that holds and names it, upper layers before lower; else its
    /// resting value.
    pub fn sample(&self, machine: &Machine, params: &Params, curve: CurveId, clock: f32) -> f32 {
        for (layer, state) in self.layers.iter().zip(&machine.layers).rev() {
            for rule in &layer.curves {
                let Some((_, value)) = rule.values.iter().find(|(id, _)| *id == curve) else { continue };
                if rule.states[state.state] && params.all(&rule.when) {
                    return value.at(state.since, params, clock);
                }
            }
        }
        self.curves[curve].1
    }

    pub fn param(&self, name: &str) -> Option<ParamId> {
        self.params.iter().position(|(n, _, _)| n == name)
    }

    /// Enum param `param`'s value named `name`.
    pub fn value(&self, param: ParamId, name: &str) -> Option<f32> {
        self.params.get(param)?.2.iter().position(|v| v == name).map(|i| i as f32)
    }

    /// Fresh params for this graph (all 0).
    pub fn params(&self) -> Params {
        Params { values: vec![0.0; self.params.len()], triggers: vec![false; self.params.len()] }
    }

    pub fn machine(&self) -> Machine {
        Machine { layers: vec![LayerState::default(); self.layers.len()] }
    }

    /// The state layer `layer` is in.
    pub fn state<'a>(&'a self, machine: &Machine, layer: usize) -> &'a State {
        &self.layers[layer].states[machine.layers[layer].state]
    }

    /// Move `machine` on by `dt` seconds under `params` (see the module docs): each layer's
    /// `changed` says whether it changed state this step. Triggers are spent.
    pub fn step(&self, machine: &mut Machine, params: &mut Params, dt: f32) {
        for (layer, state) in self.layers.iter().zip(&mut machine.layers) {
            state.changed = None;
            let current = state.state;
            let chosen = if !state.started {
                None
            } else {
                layer
                    .transitions
                    .iter()
                    .find(|t| t.from.contains(&current) && params.all(&t.when))
                    .map(|t| (t.to, t.blend))
                    .or_else(|| {
                        layer.states[current].hold.as_ref().is_some_and(|h| params.all(h)).then_some((current, None))
                    })
            };
            let (next, blend) = match chosen {
                Some(found) => found,
                None => {
                    let found = layer.states.iter().position(|s| s.when.as_ref().is_some_and(|w| params.all(w)));
                    (found.unwrap_or(if state.started { current } else { 0 }), None)
                }
            };
            if !state.started {
                *state = LayerState { state: next, since: 0.0, changed: Some((None, 0.0)), started: true };
            } else if next != current {
                let seconds = blend.unwrap_or(layer.blends[current * layer.states.len() + next]);
                *state = LayerState { state: next, since: 0.0, changed: Some((Some(current), seconds)), started: true };
            } else if layer.states[current].restart.is_some_and(|t| params.triggers[t]) {
                let seconds =
                    layer.states[current].restart_blend.unwrap_or(layer.blends[current * layer.states.len() + current]);
                *state =
                    LayerState { state: current, since: 0.0, changed: Some((Some(current), seconds)), started: true };
            } else {
                state.since += dt;
            }
        }
        params.triggers.iter_mut().for_each(|t| *t = false);
    }

    /// Every layer's node for `machine` into `out`, the game's own from `nodes`.
    pub fn evaluate(&self, machine: &Machine, params: &Params, nodes: &mut impl Nodes, out: &mut Posture) {
        for (l, (layer, state)) in self.layers.iter().zip(&machine.layers).enumerate() {
            let node = &layer.states[state.state].node;
            if matches!(node, Node::Pass) {
                continue;
            }
            if l == 0 || layer.channels == Channels::ALL {
                self.play(node, state.since, params, nodes, out);
            } else {
                let mut over = *out;
                self.play(node, state.since, params, nodes, &mut over);
                lay(&layer.channels, &over, out);
            }
        }
    }

    fn play(&self, node: &Node, since: f32, params: &Params, nodes: &mut impl Nodes, out: &mut Posture) {
        match node {
            Node::Pose(i) => *out = self.poses.postures[*i],
            Node::Sequence { keys, by } => {
                let x = match by {
                    By::Time => since,
                    By::Param(p) => params.get(*p),
                };
                let after = keys.iter().position(|k| k.0 > x);
                *out = match after {
                    Some(0) => self.poses.postures[keys[0].1],
                    None => self.poses.postures[keys[keys.len() - 1].1],
                    Some(i) => {
                        let (a, b) = (keys[i - 1], keys[i]);
                        let t = ((x - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
                        self.poses.postures[a.1].blend(&self.poses.postures[b.1], eased(b.2, t))
                    }
                };
            }
            Node::Blend { by, points } => {
                let x = params.get(*by);
                let after = points.iter().position(|p| p.0 > x);
                match after {
                    Some(0) => self.play(&points[0].1, since, params, nodes, out),
                    None => self.play(&points[points.len() - 1].1, since, params, nodes, out),
                    Some(i) => {
                        let t = (x - points[i - 1].0) / (points[i].0 - points[i - 1].0);
                        let mut b = *out;
                        self.play(&points[i - 1].1, since, params, nodes, out);
                        self.play(&points[i].1, since, params, nodes, &mut b);
                        *out = out.blend(&b, t);
                    }
                }
            }
            Node::Custom(i) => nodes.node(*i, since, params, &self.poses, out),
            Node::Pass => {}
        }
    }
}

/// The bones of `rig` that `channels` move: every chain bone and limb bone (girdle, bones, end,
/// digits) it names, every bone hanging from them, and everything for the root or lying.
pub fn moved(rig: &Rig, channels: &Channels) -> Vec<bool> {
    let n = rig.rest.len();
    if channels.root || channels.lie {
        return vec![true; n];
    }
    let mut out = vec![false; n];
    for chain in &rig.chains {
        for (k, bone) in chain.bones.iter().enumerate() {
            if channels.turns >> (chain.first + k) & 1 == 1
                && let Some(b) = bone
            {
                out[*b] = true;
            }
        }
    }
    for (l, limb) in rig.limbs.iter().enumerate() {
        if channels.limbs >> l & 1 == 1 {
            for b in limb.girdle.iter().chain(&limb.bones).chain([&limb.end]).chain(limb.digits.iter()) {
                out[*b] = true;
            }
        }
    }
    // Parents come before their children.
    for i in 0..n {
        if let Some(p) = rig.parents[i]
            && out[p]
        {
            out[i] = true;
        }
    }
    out
}

/// `over`'s `channels` laid onto `out`.
pub fn lay(channels: &Channels, over: &Posture, out: &mut Posture) {
    if channels.root {
        out.root = over.root;
    }
    for i in 0..out.used.0 {
        if channels.turns >> i & 1 == 1 {
            out.turns[i] = over.turns[i];
        }
    }
    for i in 0..out.used.1 {
        if channels.limbs >> i & 1 == 1 {
            out.reaches[i] = over.reaches[i];
        }
    }
    if channels.lie {
        out.over = over.over;
        out.settle = over.settle;
        out.lie = over.lie;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::rig::tests::{BEAST, beast};
    use crate::math::V3;

    const GRAPH: &str = r#"{
        "params": { "defeated": "bool", "struck": "trigger", "speed": "float", "progress": "float",
                    "action": { "enum": ["none", "bite", "stagger", "toppled"] }, "phase": { "enum": ["windup", "active", "recover"] } },
        "poses": { "stand": { "root": [0, 0.74, -0.4] }, "low": { "base": "stand", "root": [0, 0.5, -0.4] },
                   "down": { "base": "stand", "root": [0, 0.2, -0.4] } },
        "layers": [ {
            "states": [
                { "name": "down", "when": { "defeated": true }, "node": { "pose": "down" } },
                { "name": "crash", "hold": { "action": "toppled" }, "node": { "pose": "down" } },
                { "name": "reel", "when": { "action": "stagger" }, "restart": "struck", "restart_blend": 0.05, "node": { "pose": "low" } },
                { "name": "bite.windup", "when": { "action": "bite", "phase": "windup" },
                  "node": { "sequence": [ { "at": 0, "pose": "stand" }, { "at": 1, "pose": "low" } ] } },
                { "name": "bite.active", "when": { "action": "bite", "phase": "active" }, "node": { "pose": "low" } },
                { "name": "move", "when": {}, "node": { "blend": { "by": "speed", "points": [ [0, { "pose": "stand" }], [4, { "node": "run" }] ] } } } ],
            "transitions": [ { "from": "bite.*", "to": "crash", "when": { "action": "toppled" }, "blend": 0.06 } ],
            "blends": [ { "to": "down", "seconds": 0.8 }, { "to": "*.active", "seconds": 0.03 } ],
            "blend": 0.2 } ] }"#;

    struct Run;
    impl Nodes for Run {
        fn node(&mut self, _: usize, _: f32, _: &Params, poses: &Poses, out: &mut Posture) {
            *out = *poses.get("stand").unwrap();
            out.root.y = 0.9;
        }
    }

    fn graph() -> Graph {
        Graph::parse(GRAPH, &Rig::parse(BEAST, &beast()).unwrap()).unwrap()
    }

    #[test]
    fn states_are_entered_by_their_conditions_in_order() {
        let g = graph();
        let mut m = g.machine();
        let mut p = g.params();
        let (action, phase, defeated) =
            (g.param("action").unwrap(), g.param("phase").unwrap(), g.param("defeated").unwrap());
        g.step(&mut m, &mut p, 0.016);
        assert_eq!(g.state(&m, 0).name, "move");
        p.set(action, g.value(action, "bite").unwrap());
        g.step(&mut m, &mut p, 0.016);
        assert_eq!(g.state(&m, 0).name, "bite.windup");
        assert_eq!(m.layers[0].changed, Some((Some(5), 0.2)));
        p.set(phase, 1.0);
        g.step(&mut m, &mut p, 0.016);
        assert_eq!(m.layers[0].changed.unwrap().1, 0.03, "blends match by pattern");
        p.set_bool(defeated, true);
        g.step(&mut m, &mut p, 0.016);
        assert_eq!((g.state(&m, 0).name.as_str(), m.layers[0].changed.unwrap().1), ("down", 0.8));
        g.step(&mut m, &mut p, 0.016);
        assert!(m.layers[0].changed.is_none() && (m.layers[0].since - 0.016).abs() < 1e-6);
    }

    #[test]
    fn several_tests_of_one_param_must_all_hold() {
        let g = graph();
        let within = serde_json::from_str(r#"{ "speed": { "gt": 1, "lt": 3, "not": 2 } }"#).unwrap();
        let within = g.conditions(&within).unwrap();
        let mut p = g.params();
        for (speed, holds) in [(0.5, false), (1.5, true), (2.0, false), (2.5, true), (3.5, false)] {
            p.set(g.param("speed").unwrap(), speed);
            assert_eq!(p.all(&within), holds, "{speed}");
        }
    }

    #[test]
    fn a_state_entered_by_a_transition_holds_while_its_hold_does() {
        let g = graph();
        let mut m = g.machine();
        let mut p = g.params();
        let action = g.param("action").unwrap();
        p.set(action, 1.0);
        g.step(&mut m, &mut p, 0.016);
        p.set(action, 3.0);
        g.step(&mut m, &mut p, 0.016);
        assert_eq!((g.state(&m, 0).name.as_str(), m.layers[0].changed.unwrap().1), ("crash", 0.06));
        g.step(&mut m, &mut p, 0.016);
        assert_eq!(g.state(&m, 0).name, "crash", "held");
        p.set(action, 0.0);
        g.step(&mut m, &mut p, 0.016);
        assert_eq!(g.state(&m, 0).name, "move");
    }

    #[test]
    fn a_restart_trigger_starts_a_state_over() {
        let g = graph();
        let mut m = g.machine();
        let mut p = g.params();
        p.set(g.param("action").unwrap(), 2.0);
        g.step(&mut m, &mut p, 0.016);
        g.step(&mut m, &mut p, 0.016);
        assert!(m.layers[0].changed.is_none());
        p.trigger(g.param("struck").unwrap());
        g.step(&mut m, &mut p, 0.016);
        assert_eq!(m.layers[0].changed, Some((Some(2), 0.05)));
        g.step(&mut m, &mut p, 0.016);
        assert!(m.layers[0].changed.is_none(), "a trigger holds for one step");
    }

    #[test]
    fn nodes_play_poses_sequences_blends_and_the_games_own() {
        let g = graph();
        let mut m = g.machine();
        let mut p = g.params();
        let mut out = g.poses.postures[0];
        p.set(g.param("speed").unwrap(), 2.0);
        g.step(&mut m, &mut p, 0.016);
        g.evaluate(&m, &p, &mut Run, &mut out);
        assert!((out.root.y - (0.74 + 0.9) / 2.0).abs() < 1e-5, "{}", out.root.y);
        p.set(g.param("action").unwrap(), 1.0);
        p.set(g.param("progress").unwrap(), 0.5);
        g.step(&mut m, &mut p, 0.016);
        g.evaluate(&m, &p, &mut Run, &mut out);
        assert!((out.root - V3::new(0.0, 0.62, -0.4)).length() < 1e-5);
    }

    #[test]
    fn curves_take_the_first_rule_that_holds_upper_layers_first() {
        let mut spec: GraphSpec = serde_json::from_str(GRAPH).unwrap();
        spec.curves = [("eye".to_string(), 1.0), ("hot".to_string(), 0.0)].into();
        spec.layers[0].curves = serde_json::from_str(
            r#"[ { "when": { "defeated": true }, "values": { "eye": { "keys": [[0, 0.5], [2, 0]], "by": "time" } } },
                 { "states": "bite.*", "values": { "eye": { "keys": [[0, 1], [1, 3]], "ease": "smooth" } } },
                 { "states": "reel", "values": { "eye": { "value": 2, "waves": [{ "amp": 0.5, "hz": 1, "phase": 0.25 }, { "amp": 0.2, "hz": 1, "half": true }] } } } ]"#,
        )
        .unwrap();
        spec.layers.push(
            serde_json::from_str(
                r#"{ "name": "rage", "mask": {}, "states": [ { "name": "calm", "when": {}, "node": { "pass": true } } ],
                     "curves": [ { "when": { "speed": { "gt": 9 } }, "values": { "hot": 1, "eye": 4 } } ] }"#,
            )
            .unwrap(),
        );
        let g = Graph::compile(&spec, &Rig::parse(BEAST, &beast()).unwrap()).unwrap();
        let (eye, hot) = (g.curve("eye").unwrap(), g.curve("hot").unwrap());
        let mut m = g.machine();
        let mut p = g.params();
        let at = |m: &Machine, p: &Params, c, clock| g.sample(m, p, c, clock);
        g.step(&mut m, &mut p, 0.016);
        assert_eq!((at(&m, &p, eye, 0.0), at(&m, &p, hot, 0.0)), (1.0, 0.0), "at rest where no rule holds");
        p.set(g.param("action").unwrap(), 1.0);
        p.set(g.param("progress").unwrap(), 0.5);
        g.step(&mut m, &mut p, 0.016);
        assert!((at(&m, &p, eye, 0.0) - 2.0).abs() < 1e-6, "by progress, eased: {}", at(&m, &p, eye, 0.0));
        p.set(g.param("action").unwrap(), 2.0);
        g.step(&mut m, &mut p, 0.016);
        // 2 · (1 + 0.5 sin(2π (t + 1/4)) + 0.2 max(sin 2πt, 0)): at t = 0, 2 · 1.5; at t = 3/4, 2 · 1.
        assert!((at(&m, &p, eye, 0.0) - 3.0).abs() < 1e-5 && (at(&m, &p, eye, 0.75) - 2.0).abs() < 1e-5);
        p.set(g.param("speed").unwrap(), 10.0);
        assert_eq!((at(&m, &p, eye, 0.0), at(&m, &p, hot, 0.0)), (4.0, 1.0), "the upper layer first");
        p.set(g.param("speed").unwrap(), 0.0);
        p.set_bool(g.param("defeated").unwrap(), true);
        g.step(&mut m, &mut p, 0.016);
        g.step(&mut m, &mut p, 1.0);
        assert!((at(&m, &p, eye, 0.0) - 0.25).abs() < 1e-6, "by its seconds in the state");
        let mut bad = spec.clone();
        bad.layers[0].curves[0].values.insert("glare".into(), CurveSpec::Value(1.0));
        assert!(Graph::compile(&bad, &Rig::parse(BEAST, &beast()).unwrap()).unwrap_err().contains("glare"));
        let mut bad = spec;
        bad.layers[0].curves[1].states = Some(Names::One("smash.*".into()));
        assert!(Graph::compile(&bad, &Rig::parse(BEAST, &beast()).unwrap()).unwrap_err().contains("no state"));
    }

    #[test]
    fn names_match_with_stars() {
        assert!(glob("*.active", "smash.active"));
        assert!(glob("smash.*", "smash.windup"));
        assert!(!glob("smash.*", "swipe.windup"));
        assert!(glob("*", "x"));
        assert!(glob("a*c*e", "abcde"));
    }

    #[test]
    fn an_unknown_name_is_an_error() {
        let rig = Rig::parse(BEAST, &beast()).unwrap();
        let bad = GRAPH.replace(r#""pose": "low" } },"#, r#""pose": "lower" } },"#);
        assert!(Graph::parse(&bad, &rig).unwrap_err().contains("lower"));
        let bad = GRAPH.replace(r#"{ "defeated": true }"#, r#"{ "dead": true }"#);
        assert!(Graph::parse(&bad, &rig).unwrap_err().contains("dead"));
    }
}
