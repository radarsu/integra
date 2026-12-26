//! **Effects made of effects.** Before a file is read as an effect ([`crate::format`]) it is
//! worked out as JSON:
//!
//! - its **params** (`"params": { "heat": 1, "ramp": { "default": "fire", "about": "..." } }`) are
//!   put where it names them: `"$ramp"` is the param's value whole (a name, a colour, a curve), and
//!   `"=heat * 2"` is arithmetic over its numbers ([`crate::expr`]; `size` and `duration` are the
//!   effect's own) wherever a number is written;
//! - a layer that **uses** another effect (`{ "use": "fire-burst", "with": { "heat": 1.4 } }`) is
//!   replaced by that effect's layers, with its params set by `with`, started at the layer's
//!   `start`, moved by its `offset`, and fitted to this effect's `size` (or the layer's own `size`
//!   in metres, or a plain `scale`): laid in `k` times as big, exactly as the used effect played
//!   `k` times as big would be (each layer's `scale`, and its places: its `offset`, a ribbon's
//!   `to`). The `use`'s `role` caps what its layers are for, and its `roles` says what a layer of
//!   it is for here. A used effect may use others.
//!
//! What comes out is a plain effect with nothing left to work out, so a part is an effect like
//! any other (previewed, linted and costed alone) and a new variant of one is a few lines. Every
//! error names what is wrong and what was meant where a name is close to one there is.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::eval::Quality;
use crate::format::{Role, Roles, Without};
use crate::inputs::{Input, MOST_INPUTS};

/// One of an effect's params: what a `use` may set by `with`.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Param {
    pub name: String,
    /// What it is when nothing sets it.
    pub default: Value,
    /// What it is for, as its file says.
    pub about: String,
    /// Whether the file names it anywhere (`"$name"`, or in an `"=..."`).
    pub used: bool,
}

/// An effect file worked out ([`expand`]).
#[derive(Clone, Debug)]
pub struct Expanded {
    /// The effect with nothing left to work out: `about`, `duration`, `size`, and `layers` of
    /// the kinds the format reads.
    pub value: Value,
    /// Whether it is made to be used by other effects (its file's `part`).
    pub part: bool,
    /// Whether it is meant to hide who stands in it (its file's `hides`).
    pub hides: bool,
    pub params: Vec<Param>,
    /// The effects it uses, each once, in the order it first names them.
    pub uses: Vec<String>,
    /// What its player may hand over as it plays (`crate::inputs`): its own and those of the
    /// effects it uses, each once, its own first.
    pub inputs: Vec<Input>,
}

/// The name in `names` nearest to `name`, if one is near enough to have been meant.
pub fn nearest<'a>(name: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    // How many slips apart: a letter dropped, added or changed, or two neighbours swapped.
    let distance = |a: &str, b: &str| {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for (i, row) in rows.iter_mut().enumerate() {
            row[0] = i;
        }
        for j in 0..=b.len() {
            rows[0][j] = j;
        }
        for i in 1..=a.len() {
            for j in 1..=b.len() {
                let change = usize::from(a[i - 1] != b[j - 1]);
                let mut least = (rows[i - 1][j] + 1).min(rows[i][j - 1] + 1).min(rows[i - 1][j - 1] + change);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    least = least.min(rows[i - 2][j - 2] + 1);
                }
                rows[i][j] = least;
            }
        }
        rows[a.len()][b.len()]
    };
    names
        .into_iter()
        .map(|n| (distance(name, n), n))
        .filter(|(d, n)| *d <= (name.chars().count().max(n.chars().count()) / 3).max(1))
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n)
}

/// "no `what` `name`", with the one that was meant or all there are.
pub fn unknown<'a>(what: &str, name: &str, names: impl IntoIterator<Item = &'a str> + Clone) -> String {
    match nearest(name, names.clone()) {
        Some(meant) => format!("no {what} `{name}`: did you mean `{meant}`?"),
        None => format!("no {what} `{name}` ({})", names.into_iter().collect::<Vec<_>>().join(", ")),
    }
}

/// `serde`'s "unknown field `x`, expected one of `a`, `b`" said as [`unknown`] says it (what was
/// meant, among the fields it lists and `also`); any other error as it is.
pub fn said(error: &str, also: &[&str]) -> String {
    let field = error.strip_prefix("unknown field `").and_then(|rest| rest.split_once('`'));
    let Some((field, expected)) = field else { return error.to_string() };
    let mut names: Vec<&str> = expected.split('`').skip(1).step_by(2).collect();
    names.extend(also);
    unknown("field", field, names)
}

/// The fields an effect file has.
pub const EFFECT_FIELDS: [&str; 11] = ["about", "duration", "size", "part", "hides", "params", "inputs", "layers", "beats", "low", "reference"];

/// The effects an effect file (as written, JSON) may use, each once, in the order it names them:
/// each layer's `use` (one that is a `"$param"`, by the param's default), and every name a `use`
/// hands on in its `with` (to a used effect whose own `use` is that param). What a reader that has
/// an effect's file before the files of the effects it uses fetches next; a name among them that
/// is no effect's is the reader's to leave out, so it is never one too few.
pub fn uses_of(file: &Value) -> Vec<String> {
    let defaults = file.get("params").and_then(Value::as_object);
    let default = |param: &str| {
        let value = defaults?.get(param)?;
        value.get("default").unwrap_or(value).as_str()
    };
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    };
    for layer in file.get("layers").and_then(Value::as_array).into_iter().flatten() {
        let Some(used) = layer.get("use").and_then(Value::as_str) else { continue };
        match used.strip_prefix('$') {
            Some(param) => default(param).into_iter().for_each(&mut add),
            None => add(used),
        }
        // Arithmetic, a param of its own and a colour are never an effect's name.
        let named = |text: &&str| !text.starts_with(['=', '$', '#']);
        for handed in layer.get("with").and_then(Value::as_object).into_iter().flat_map(|with| with.values()) {
            handed.as_str().filter(named).into_iter().for_each(&mut add);
        }
    }
    out
}

/// Effect `name` of `files` (every effect file by name, as JSON) worked out.
pub fn expand(name: &str, files: &BTreeMap<&str, Value>) -> Result<Expanded, String> {
    expand_with(name, None, files, &mut Vec::new())
}

fn expand_with(name: &str, with: Option<&Map<String, Value>>, files: &BTreeMap<&str, Value>, stack: &mut Vec<String>) -> Result<Expanded, String> {
    if stack.iter().any(|s| s == name) {
        return Err(format!("it uses itself ({} → {name})", stack.join(" → ")));
    }
    let file = files.get(name).ok_or_else(|| unknown("effect", name, files.keys().copied()))?;
    let file = file.as_object().ok_or("an effect file is an object")?;
    if let Some(extra) = file.keys().find(|k| !EFFECT_FIELDS.contains(&k.as_str())) {
        return Err(unknown("field", extra, EFFECT_FIELDS));
    }
    // Its params: the defaults, then what the `use` sets.
    let mut params = Vec::new();
    let mut values = BTreeMap::new();
    if let Some(declared) = file.get("params") {
        let declared = declared.as_object().ok_or("`params` is an object: name to default")?;
        for (key, value) in declared {
            if key == "size" || key == "duration" || key == "pi" {
                return Err(format!("param `{key}`: `size`, `duration` and `pi` are the effect's own"));
            }
            let (default, about) = match value.as_object().filter(|o| o.contains_key("default")) {
                Some(described) => {
                    if let Some(extra) = described.keys().find(|k| *k != "default" && *k != "about") {
                        return Err(format!("param `{key}`: {}", unknown("field", extra, ["default", "about"])));
                    }
                    let about = described.get("about").and_then(Value::as_str).unwrap_or_default().to_string();
                    (described["default"].clone(), about)
                }
                None => (value.clone(), String::new()),
            };
            values.insert(key.clone(), default.clone());
            params.push(Param { name: key.clone(), default, about, used: false });
        }
    }
    for (key, value) in with.into_iter().flatten() {
        if !values.contains_key(key) {
            return Err(unknown(&format!("param of `{name}`"), key, values.keys().map(String::as_str)));
        }
        values.insert(key.clone(), value.clone());
    }
    // Its inputs: what its player hands over as it plays, kept as they are named.
    let mut inputs = Vec::new();
    if let Some(declared) = file.get("inputs") {
        let declared = declared.as_object().ok_or("`inputs` is an object: name to default")?;
        for (key, value) in declared {
            if values.contains_key(key) {
                return Err(format!("input `{key}` is a param too: a name is one or the other"));
            }
            inputs.push(Input::read(key, value)?);
        }
    }
    let mut scope = Scope { values, inputs: inputs.iter().map(|i| i.name.clone()).collect(), used: RefCell::new(BTreeSet::new()) };
    // Its own duration and size, which its layers' arithmetic may name.
    let mut out = Map::new();
    if let Some(about) = file.get("about") {
        out.insert("about".into(), about.clone());
    }
    for key in ["duration", "size"] {
        if let Some(value) = file.get(key) {
            let value = scope.substitute(value).map_err(|e| format!("`{key}`: {e}"))?;
            if !value.is_number() {
                return Err(format!("`{key}` is a number"));
            }
            scope.values.insert(key.to_string(), value.clone());
            out.insert(key.to_string(), value);
        }
    }
    // Its visual target, its own alone (an effect using it does not take it on): its beats, what
    // must still be seen at `low`, the reference it was matched against.
    for key in ["beats", "low", "reference"] {
        if let Some(value) = file.get(key) {
            out.insert(key.to_string(), scope.substitute(value).map_err(|e| format!("`{key}`: {e}"))?);
        }
    }
    let part = match file.get("part") {
        None => false,
        Some(part) => part.as_bool().ok_or("`part` is true or false")?,
    };
    let hides = match file.get("hides") {
        None => false,
        Some(hides) => hides.as_bool().ok_or("`hides` is true or false")?,
    };
    let size = scope.values.entry("size".to_string()).or_insert(Value::from(1.0)).as_f64().unwrap_or(1.0);
    let layers = file.get("layers").and_then(Value::as_array).ok_or("an effect has `layers`, a list")?;
    let mut flat = Vec::new();
    let mut uses: Vec<String> = Vec::new();
    stack.push(name.to_string());
    for (index, layer) in layers.iter().enumerate() {
        let named = layer.get("name").and_then(Value::as_str);
        // In errors: its name, or the effect it uses, or its place.
        let said = named.or(layer.get("use").and_then(Value::as_str)).map_or_else(|| layer_name("", index), str::to_string);
        let layer = scope.substitute(layer).map_err(|e| format!("layer `{said}`: {e}"))?;
        let Value::Object(layer) = layer else { return Err(format!("layer `{said}` is an object")) };
        let Some(used) = layer.get("use") else {
            flat.push(Value::Object(layer));
            continue;
        };
        let used = used.as_str().ok_or_else(|| format!("layer `{said}`: `use` names an effect"))?.to_string();
        let placed = Use::read(&layer, &used).map_err(|e| format!("layer `{said}`: {e}"))?;
        let part = expand_with(&used, placed.with, files, stack).map_err(|e| format!("layer `{said}` uses `{used}`: {e}"))?;
        placed.names(&used, &part.value).map_err(|e| format!("layer `{said}`: {e}"))?;
        for u in std::iter::once(&used).chain(&part.uses) {
            if !uses.contains(u) {
                uses.push(u.clone());
            }
        }
        // Its inputs are this effect's too, named alike.
        for input in part.inputs {
            match inputs.iter().find(|i: &&Input| i.name == input.name) {
                Some(own) if std::mem::discriminant(&own.default) != std::mem::discriminant(&input.default) => {
                    return Err(format!(
                        "layer `{said}` uses `{used}`, whose input `{}` is a {}: here it is a {}",
                        input.name,
                        input.default.kind(),
                        own.default.kind()
                    ));
                }
                Some(_) => {}
                None => inputs.push(input),
            }
        }
        let part_size = part.value.get("size").and_then(Value::as_f64).unwrap_or(1.0);
        let part_duration = part.value.get("duration").and_then(Value::as_f64);
        // Fitted to this effect's size, unless the layer says how big.
        let k = placed.scale.unwrap_or(placed.size.unwrap_or(size) / part_size);
        if !(k > 0.0) || !k.is_finite() {
            return Err(format!("layer `{said}` uses `{used}` {k} times its size: sizes are above 0"));
        }
        for inner in part.value["layers"].as_array().into_iter().flatten() {
            let mut inner = inner.as_object().cloned().unwrap_or_default();
            if placed.place(&mut inner, k, part_duration).map_err(|e| format!("layer `{said}` uses `{used}`: {e}"))? {
                flat.push(Value::Object(inner));
            }
        }
    }
    stack.pop();
    if inputs.len() > MOST_INPUTS {
        return Err(format!("it has {} inputs (its own and its parts'): at most {MOST_INPUTS}", inputs.len()));
    }
    if !inputs.is_empty() {
        out.insert("inputs".into(), Value::Object(inputs.iter().map(|i| (i.name.clone(), i.to_json())).collect()));
    }
    out.insert("layers".into(), Value::Array(flat));
    let named = scope.used.into_inner();
    for param in &mut params {
        param.used = named.contains(&param.name);
    }
    Ok(Expanded { value: Value::Object(out), part, hides, params, uses, inputs })
}

/// What a layer with no name is called in errors: its place among its effect's layers.
pub fn layer_name(name: &str, index: usize) -> String {
    if name.is_empty() { format!("#{}", index + 1) } else { name.to_string() }
}

/// An effect's params (and its own `size` and `duration`) by name, and which of them its file
/// has named.
struct Scope {
    values: BTreeMap<String, Value>,
    /// The inputs its file declares: named, they are kept as they are (worked out as it plays).
    inputs: BTreeSet<String>,
    used: RefCell<BTreeSet<String>>,
}

impl Scope {
    fn get(&self, name: &str) -> Result<&Value, String> {
        self.used.borrow_mut().insert(name.to_string());
        self.values.get(name).ok_or_else(|| {
            let what = if self.inputs.is_empty() { "param" } else { "param or input" };
            unknown(what, name, self.values.keys().chain(&self.inputs).map(String::as_str))
        })
    }

    /// `value` with every `"$name"` replaced by that param and every `"=..."` worked out.
    fn substitute(&self, value: &Value) -> Result<Value, String> {
        let number_of = |name: &str| {
            let value = self.get(name)?;
            value.as_f64().ok_or_else(|| format!("`{name}` is not a number ({value})"))
        };
        Ok(match value {
            Value::String(text) => match (text.strip_prefix('$'), text.strip_prefix('=')) {
                // An input's colour (with a gain, `"$tint*2"`) is had as it plays.
                (Some(name), _) if self.inputs.contains(name.split('*').next().unwrap_or(name).trim()) => value.clone(),
                (Some(named), _) => match named.split_once('*') {
                    Some((name, gain)) => gained(self.get(name.trim())?, gain).map_err(|e| format!("`{text}`: {e}"))?,
                    None => self.get(named)?.clone(),
                },
                (_, Some(source)) => {
                    let expr = crate::expr::parse(source)?;
                    if expr.names().iter().any(|n| self.inputs.contains(*n)) {
                        // Naming an input: kept, its params put in, worked out as it plays.
                        let bound = expr.bind(&|name| if self.inputs.contains(name) { Ok(None) } else { number_of(name).map(Some) })?;
                        Value::from(format!("={bound}"))
                    } else {
                        number(crate::expr::eval(source, &number_of)?)
                    }
                }
                _ => value.clone(),
            },
            Value::Array(items) => Value::Array(items.iter().map(|v| self.substitute(v)).collect::<Result<_, _>>()?),
            Value::Object(fields) => {
                Value::Object(fields.iter().map(|(k, v)| Ok((k.clone(), self.substitute(v)?))).collect::<Result<_, String>>()?)
            }
            other => other.clone(),
        })
    }
}

/// `v` as JSON: whole numbers as integers (so a count may be worked out too), the rest without
/// arithmetic's dust.
fn number(v: f64) -> Value {
    let tidy = (v * 1e9).round() / 1e9;
    if tidy.fract() == 0.0 && tidy.abs() < 1e15 { Value::from(tidy as i64) } else { Value::from(tidy) }
}

/// A colour as a file writes it (`crate::Color`), `gain` times as bright.
fn gained(colour: &Value, gain: &str) -> Result<Value, String> {
    let gain: f64 = gain.trim().parse().map_err(|_| format!("its gain `{}` is not a number", gain.trim()))?;
    match colour {
        Value::Array(_) => curve_times(colour, gain),
        Value::String(text) => {
            let (base, own) = text.split_once('*').unwrap_or((text, "1"));
            let own: f64 = own.trim().parse().map_err(|_| format!("the gain of `{text}` is not a number"))?;
            Ok(Value::from(format!("{}*{}", base.trim(), number(own * gain))))
        }
        other => Err(format!("{other} is not a colour, and only a colour takes a gain (write \"=...\" for a number)")),
    }
}

/// A curve as a file writes it (`crate::Curve`), every value of it times `k`.
fn curve_times(curve: &Value, k: f64) -> Result<Value, String> {
    let times = |v: &Value| v.as_f64().map(|n| number(n * k)).ok_or_else(|| format!("{v} is not a number"));
    match curve {
        Value::Number(_) => times(curve),
        Value::Array(values) => Ok(Value::Array(values.iter().map(times).collect::<Result<_, _>>()?)),
        Value::Object(fields) if fields.contains_key("keys") => {
            let keys = fields["keys"].as_array().ok_or("`keys` is a list of [t, v]")?;
            let keys = keys.iter().map(|key| match key.as_array().map(Vec::as_slice) {
                Some([t, v]) => Ok(Value::Array(vec![t.clone(), times(v)?])),
                _ => Err("`keys` is a list of [t, v]".to_string()),
            });
            Ok(Value::Object(Map::from_iter([("keys".to_string(), Value::Array(keys.collect::<Result<_, _>>()?))])))
        }
        Value::Object(fields) if fields.contains_key("ease") => {
            let mut eased = fields.clone();
            for end in ["from", "to"] {
                if let Some(v) = fields.get(end) {
                    eased.insert(end.to_string(), times(v)?);
                }
            }
            Ok(Value::Object(eased))
        }
        other => Err(format!("{other} is not a curve")),
    }
}

/// A `use` layer's own fields: where, when and how big the used effect's layers go.
struct Use<'a> {
    name: String,
    with: Option<&'a Map<String, Value>>,
    start: f64,
    end: Option<f64>,
    offset: [f64; 3],
    scale: Option<f64>,
    size: Option<f64>,
    intensity: f64,
    role: Option<Role>,
    /// What layers of the used effect are for here: each by its name there (or the name of a
    /// `use` of its own, for every layer that brought).
    roles: Vec<(String, Roles)>,
    /// Layers of the used effect simulated here (`crate::sim`): each by its name there (or a
    /// `use` of its own's), its `simulate` (its events' layers named as this effect names them).
    simulate: Vec<(String, Value)>,
    at_least: Option<Quality>,
    below: Option<Quality>,
    without: Option<Without>,
}

/// The fields a `use` layer has.
pub const USE_FIELDS: [&str; 15] = [
    "use", "with", "name", "start", "end", "offset", "scale", "size", "intensity", "role", "roles", "at_least", "below", "without", "simulate",
];

fn quality(layer: &Map<String, Value>, key: &str) -> Result<Option<Quality>, String> {
    let named = |v: &Value| v.as_str().ok_or_else(|| format!("`{key}` names a quality")).and_then(Quality::named);
    layer.get(key).map(named).transpose().map_err(|e| format!("`{key}`: {e}"))
}

fn number_of(layer: &Map<String, Value>, key: &str) -> Result<Option<f64>, String> {
    layer.get(key).map(|v| v.as_f64().ok_or_else(|| format!("`{key}` is a number"))).transpose()
}

impl<'a> Use<'a> {
    fn read(layer: &'a Map<String, Value>, used: &str) -> Result<Use<'a>, String> {
        if let Some(extra) = layer.keys().find(|k| !USE_FIELDS.contains(&k.as_str())) {
            return Err(unknown("field of a `use`", extra, USE_FIELDS));
        }
        let with = match layer.get("with") {
            None => None,
            Some(with) => Some(with.as_object().ok_or("`with` is an object: param to value")?),
        };
        if layer.contains_key("scale") && layer.contains_key("size") {
            return Err("a `use` is fitted by `size` (metres) or by `scale` (a multiple), not both".into());
        }
        let offset = match layer.get("offset") {
            None => [0.0; 3],
            Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("`offset`: {e}"))?,
        };
        let role = match layer.get("role") {
            None => None,
            Some(v) => Some(Role::named(v.as_str().ok_or("a `use`'s `role` is one role: the highest its layers may have")?)?),
        };
        let roles = match layer.get("roles") {
            None => Vec::new(),
            Some(v) => {
                let named = v.as_object().ok_or("`roles` is an object: a layer of the used effect to what it is for here")?;
                let read = |(name, role): (&String, &Value)| {
                    let role = serde_json::from_value::<Roles>(role.clone()).map_err(|e| format!("`roles`: `{name}`: {e}"))?;
                    Ok((name.clone(), role))
                };
                named.iter().map(read).collect::<Result<_, String>>()?
            }
        };
        let without = layer.get("without").map(|v| Without::named(v.as_str().unwrap_or_default())).transpose()?;
        let simulate = match layer.get("simulate") {
            None => Vec::new(),
            Some(v) => {
                let named = v.as_object().ok_or("`simulate` is an object: a layer of the used effect to its `simulate`")?;
                named.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            }
        };
        Ok(Use {
            name: layer.get("name").and_then(Value::as_str).unwrap_or(used).to_string(),
            with,
            start: number_of(layer, "start")?.unwrap_or(0.0),
            end: number_of(layer, "end")?,
            offset,
            scale: number_of(layer, "scale")?,
            size: number_of(layer, "size")?,
            intensity: number_of(layer, "intensity")?.unwrap_or(1.0),
            role,
            roles,
            simulate,
            at_least: quality(layer, "at_least")?,
            below: quality(layer, "below")?,
            without,
        })
    }

    /// Whether `key` of `roles` names the layer called `name` in the used effect: that layer
    /// itself, or a `use` of the used effect's own that brought it (`name` is `<key>/...`).
    fn names_layer(key: &str, name: &str) -> bool {
        name.strip_prefix(key).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// Every name in `roles` is a layer of `used` (worked out: `part`), or a `use` of its own.
    fn names(&self, used: &str, part: &Value) -> Result<(), String> {
        let layers: Vec<&str> = part["layers"].as_array().into_iter().flatten().filter_map(|l| l["name"].as_str()).collect();
        for (field, keys) in [("roles", self.roles.iter().map(|(k, _)| k).collect::<Vec<_>>()), ("simulate", self.simulate.iter().map(|(k, _)| k).collect())] {
            if let Some(key) = keys.into_iter().find(|key| !layers.iter().any(|name| Use::names_layer(key, name))) {
                return Err(format!("`{field}`: {}", unknown(&format!("layer of `{used}`"), key, layers.iter().copied())));
            }
        }
        Ok(())
    }

    /// One of the used effect's layers as this effect's: named under the `use`, started with it,
    /// moved and sized by it (`k` times), its role what the `use`'s `roles` says or no higher
    /// than the `use`'s `role`, drawn only where both say (false: nowhere, so it is left out).
    fn place(&self, layer: &mut Map<String, Value>, k: f64, part_duration: Option<f64>) -> Result<bool, String> {
        let own = layer.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let name = if own.is_empty() { self.name.clone() } else { format!("{}/{own}", self.name) };
        layer.insert("name".into(), Value::from(name));
        // A simulation's events name layers as the used effect names them: here, under the `use`
        // as those layers now are. One this effect sets names them as it does already.
        let prefix = |events: &mut Value| {
            for key in ["on_hit", "on_death"] {
                if let Some(spawn) = events.get_mut(key).and_then(|e| e.get_mut("spawn")) {
                    if let Some(n) = spawn.as_str() {
                        *spawn = Value::from(format!("{}/{n}", self.name));
                    }
                }
            }
        };
        if let Some(simulate) = layer.get_mut("simulate") {
            prefix(simulate);
        }
        if let Some((_, simulate)) = self.simulate.iter().filter(|(key, _)| Use::names_layer(key, &own)).max_by_key(|(key, _)| key.len()) {
            layer.insert("simulate".into(), simulate.clone());
        }
        let start = number_of(layer, "start")?.unwrap_or(0.0);
        if self.start + start != 0.0 {
            layer.insert("start".into(), number(self.start + start));
        }
        let end = number_of(layer, "end")?.or(part_duration).map(|end| self.start + end);
        let end = match (end, self.end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(end) = end {
            // The use's `end` before it would start: it is not there.
            if end <= self.start + start {
                return Ok(false);
            }
            layer.insert("end".into(), number(end));
        }
        let offset: [f64; 3] = match layer.get("offset") {
            None => [0.0; 3],
            Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("`offset`: {e}"))?,
        };
        let moved: Vec<Value> = (0..3).map(|i| number(self.offset[i] + offset[i] * k)).collect();
        if moved.iter().any(|v| v.as_f64() != Some(0.0)) {
            layer.insert("offset".into(), Value::Array(moved));
        }
        // Where a line or an arc ends is a place in the effect's frame, as its offset is.
        if let Some(to) = layer.get("to") {
            let to: [f64; 3] = serde_json::from_value(to.clone()).map_err(|e| format!("`to`: {e}"))?;
            layer.insert("to".into(), Value::Array((0..3).map(|i| number(self.offset[i] + to[i] * k)).collect()));
        }
        // A mesh's and a volume's scale and a light's intensity are curves over their windows.
        let kind = layer.get("kind").and_then(Value::as_str).unwrap_or_default().to_string();
        for (key, by, curve) in [("scale", k, kind == "mesh" || kind == "volume"), ("intensity", self.intensity, kind == "light")] {
            if by == 1.0 {
                continue;
            }
            let value = match layer.get(key) {
                // A formula over the effect's inputs, times as much.
                Some(Value::String(formula)) if formula.starts_with('=') => Value::from(format!("=({}) * {}", &formula[1..], number(by))),
                Some(value) if curve => curve_times(value, by).map_err(|e| format!("`{key}`: {e}"))?,
                Some(value) => number(value.as_f64().ok_or_else(|| format!("`{key}` is a number"))? * by),
                None => number(by),
            };
            layer.insert(key.into(), value);
        }
        // A mesh's fitting is in its `scale` curve, which the player cannot tell from its growing:
        // its distortion is sized with it here, as the player sizes any other (`eval::sized`).
        if kind == "mesh"
            && k != 1.0
            && let Some(strength) = number_of(layer, "distort")?
        {
            layer.insert("distort".into(), number(strength * k * k));
        }
        // What this effect says it is for (the longest name that names it), else its own role, no
        // higher than the `use`'s.
        let said = self.roles.iter().filter(|(key, _)| Use::names_layer(key, &own)).max_by_key(|(key, _)| key.len());
        match (said, self.role) {
            (Some((_, roles)), _) => {
                layer.insert("role".into(), roles.to_json());
            }
            (None, Some(cap)) => {
                let roles: Roles = match layer.get("role") {
                    None => Roles::default(),
                    Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("`role`: {e}"))?,
                };
                layer.insert("role".into(), roles.at_most(cap).to_json());
            }
            (None, None) => {}
        }
        let at_least = [quality(layer, "at_least")?, self.at_least].into_iter().flatten().max();
        let below = [quality(layer, "below")?, self.below].into_iter().flatten().min();
        if let Some(q) = at_least {
            layer.insert("at_least".into(), Value::from(q.name()));
        }
        if let Some(q) = below {
            layer.insert("below".into(), Value::from(q.name()));
        }
        // A stand-in stands in for one thing: what the part marked is not marked again otherwise.
        if let Some(without) = self.without {
            if let Some(already) = layer.get("without").and_then(Value::as_str).filter(|own| *own != without.name()) {
                return Err(format!(
                    "its layer `{own}` is drawn `without` {already} already: a layer stands in for one thing, so it cannot be used `without` {}",
                    without.name()
                ));
            }
            layer.insert("without".into(), Value::from(without.name()));
        }
        Ok(below.is_none_or(|b| at_least.is_none_or(|a| a < b)))
    }
}
