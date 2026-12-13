//! Values a document binds to: what the game says this frame (health, cooldowns, labels).

use std::sync::atomic::{AtomicU64, Ordering};

pub use integra_math::figures::Figure;

use crate::doc::Bound;

mod write;

/// One bound value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
    Bool(bool),
}

impl Value {
    /// As a number: booleans are 1 or 0, text that parses as a number is that number, else 0.
    pub fn number(&self) -> f64 {
        match self {
            Value::Number(n) => *n,
            Value::Bool(b) => *b as u8 as f64,
            Value::Text(t) => t.trim().parse().unwrap_or(0.0),
        }
    }

    /// Non-zero, `true` or non-empty.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Number(n) => *n != 0.0,
            Value::Bool(b) => *b,
            Value::Text(t) => !t.is_empty(),
        }
    }

    /// As text in a template: a number written as `figure` says (whole by default), text and
    /// booleans as they are.
    pub fn format(&self, figure: Option<Figure>, out: &mut String) {
        match self {
            Value::Number(n) => figure.unwrap_or(Figure::Decimals(0)).write(*n, out),
            Value::Text(t) => out.push_str(t),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        }
    }
}

macro_rules! number_from {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(n: $t) -> Value { Value::Number(n as f64) }
        }
    )*};
}
number_from!(f64, f32, i32, u32, i64, u64, u16, usize);

impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}

impl From<&str> for Value {
    fn from(t: &str) -> Value {
        Value::Text(t.to_owned())
    }
}

impl From<String> for Value {
    fn from(t: String) -> Value {
        Value::Text(t)
    }
}

/// Every value a frame binds, by name (`health`, `skill.q.cooldown`), in name order.
///
/// Its names are what a document's bindings are resolved against once ([`Values::names`]): while
/// they stay the same (a frame names what the frame before did), a binding is an index, not a
/// search by name.
#[derive(Clone, Debug, Default)]
pub struct Values {
    entries: Vec<(String, Value)>,
    names: u64,
    /// What the last refill met ([`Values::refill`]).
    refilled: Refilled,
    /// What the last write under each prefix met ([`Values::write`]).
    written: std::collections::HashMap<String, write::Recording>,
}

/// The leaves the last [`Values::refill`] met, in the order it met them: their names one after
/// another in `names`, each ending at its `ends`, and each one's place among the values it left
/// (two of a name have the same place: the later is written last, and wins). A refill meeting the
/// same names in the same order (a frame naming what the frame before did) need not sort them:
/// while the values hold the names it left (`left`, [`Values::names`]), each goes where it went.
#[derive(Clone, Debug, Default)]
struct Refilled {
    names: String,
    ends: Vec<u32>,
    places: Vec<u32>,
    left: u64,
}

impl PartialEq for Values {
    fn eq(&self, other: &Values) -> bool {
        self.entries == other.entries
    }
}

/// The last number given to a set of names ([`Values::names`]); 0 is no names.
static NAMES: AtomicU64 = AtomicU64::new(0);

impl Values {
    pub fn new() -> Values {
        Values::default()
    }

    /// Set `name` (a name already here is written over, not made again).
    pub fn set(&mut self, name: impl AsRef<str> + Into<String>, value: impl Into<Value>) {
        let value = value.into();
        match self.find(name.as_ref()) {
            Ok(at) => self.entries[at].1 = value,
            Err(at) => {
                self.entries.insert(at, (name.into(), value));
                self.renamed();
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.find(name).ok().map(|at| &self.entries[at].1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Every value whose name starts with `prefix`, in name order (`"tally."`: the tally's), found
    /// by where they start rather than by looking at every name.
    pub fn under<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a Value)> + 'a {
        let from = self.find(prefix).unwrap_or_else(|at| at);
        self.entries[from..].iter().take_while(move |(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.as_str(), v))
    }

    /// Where `name` is (or would go) among the names.
    pub(crate) fn find(&self, name: &str) -> Result<usize, usize> {
        self.entries.binary_search_by(|(k, _)| k.as_str().cmp(name))
    }

    /// The value at `at` (from [`Values::find`] on the same [`Values::names`]).
    pub(crate) fn at(&self, at: usize) -> &Value {
        &self.entries[at].1
    }

    /// Which set of names these values hold: the same number, the same names in the same places
    /// (any values, even another `Values`' with the same names); a name added or taken away gives
    /// a number no other set of names had.
    pub(crate) fn names(&self) -> u64 {
        self.names
    }

    fn renamed(&mut self) {
        self.names = NAMES.fetch_add(1, Ordering::Relaxed) + 1;
    }

    /// From a JSON object. Nested objects flatten into dotted names:
    /// `{"skill": {"q": {"cooldown": 0.5}}}` sets `skill.q.cooldown`. `null` sets nothing.
    pub fn from_json(json: &serde_json::Value) -> Result<Values, String> {
        let mut values = Values::new();
        values.refill(json)?;
        Ok(values)
    }

    /// Set every leaf of JSON object `json` as [`Values::set`] would (with [`Values::from_json`]'s
    /// dotted names), keeping every other name: what the program places over a refilled frame.
    /// On an error what came before it in `json` is set.
    pub fn merge(&mut self, json: &serde_json::Value) -> Result<(), String> {
        let serde_json::Value::Object(map) = json else { return Err("values must be a JSON object".into()) };
        let (mut entries, mut renamed) = (std::mem::take(&mut self.entries), false);
        let set = flatten(&mut String::new(), map, &mut |name, value| match entries
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
        {
            Ok(at) => write(&mut entries[at].1, value),
            Err(at) => {
                entries.insert(at, (name.to_owned(), leaf(value)));
                renamed = true;
            }
        });
        self.entries = entries;
        if renamed {
            self.renamed();
        }
        set
    }

    /// Become exactly what [`Values::from_json`] makes of `json`, keeping what is already here:
    /// a frame names nearly everything the frame before did, so those names (and the room their
    /// texts take) are not made again, and only what changed is written; one that names exactly
    /// what the last refill met, in the same order, is not even sorted ([`Refilled`]). On an
    /// error nothing changes.
    pub fn refill(&mut self, json: &serde_json::Value) -> Result<(), String> {
        let serde_json::Value::Object(map) = json else { return Err("values must be a JSON object".into()) };
        // Every leaf's name, one after another in `names`, in the order they were met.
        let mut names = String::with_capacity(self.refilled.names.len());
        let mut ends: Vec<u32> = Vec::with_capacity(self.refilled.ends.len());
        let mut leaves: Vec<&serde_json::Value> = Vec::with_capacity(self.refilled.ends.len());
        flatten(&mut String::new(), map, &mut |name, value| {
            names.push_str(name);
            ends.push(names.len() as u32);
            leaves.push(value);
        })?;
        let met_again = names == self.refilled.names && ends == self.refilled.ends;
        if met_again && self.names == self.refilled.left {
            for (&place, value) in self.refilled.places.iter().zip(&leaves) {
                write(&mut self.entries[place as usize].1, value);
            }
            return Ok(());
        }
        let name = |i: u32| {
            let start = if i == 0 { 0 } else { ends[i as usize - 1] as usize };
            &names[start..ends[i as usize] as usize]
        };
        // Each name once, in order, as the leaf (by its place met) that sets it: the last of a
        // name, as setting them in turn would. Where they go is known when they were met in this
        // order before; else they are sorted (they come nearly sorted).
        let (order, places) = if met_again {
            let places = std::mem::take(&mut self.refilled.places);
            let mut order = vec![0; places.iter().max().map_or(0, |&p| p as usize + 1)];
            for (i, &place) in places.iter().enumerate() {
                order[place as usize] = i as u32;
            }
            (order, places)
        } else {
            let mut sorted: Vec<u32> = (0..leaves.len() as u32).collect();
            sorted.sort_by(|&a, &b| name(a).cmp(name(b)));
            let (mut order, mut places) = (Vec::<u32>::with_capacity(sorted.len()), vec![0; sorted.len()]);
            for (j, &i) in sorted.iter().enumerate() {
                if j > 0 && name(sorted[j - 1]) == name(i) {
                    *order.last_mut().expect("one before") = i;
                } else {
                    order.push(i);
                }
                places[i as usize] = order.len() as u32 - 1;
            }
            (order, places)
        };
        let same_names =
            order.len() == self.entries.len() && order.iter().zip(&self.entries).all(|(&i, (key, _))| name(i) == key);
        if same_names {
            for (&i, (_, held)) in order.iter().zip(&mut self.entries) {
                write(held, leaves[i as usize]);
            }
        } else {
            // Walk both in order: what both have is written in place, what only these values
            // have goes, what only `json` has comes.
            let mut old = std::mem::take(&mut self.entries).into_iter().peekable();
            let mut entries = Vec::with_capacity(order.len());
            for &i in &order {
                let (name, value) = (name(i), leaves[i as usize]);
                while old.next_if(|(key, _)| key.as_str() < name).is_some() {}
                match old.next_if(|(key, _)| key == name) {
                    Some((key, mut held)) => {
                        write(&mut held, value);
                        entries.push((key, held));
                    }
                    None => entries.push((name.to_owned(), leaf(value))),
                }
            }
            self.entries = entries;
            self.renamed();
        }
        self.refilled = Refilled { names, ends, places, left: self.names };
        Ok(())
    }
}

/// One value as the program hands it over, borrowed: set into [`Values`] in place (a text written
/// over the text there, nothing made), or made JSON ([`Leaf::json`]) for what a frame's values are
/// made from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leaf<'a> {
    Number(f64),
    /// A whole number: whole in JSON, a [`Value::Number`] as a value.
    Integer(i64),
    Bool(bool),
    Text(&'a str),
}

impl Leaf<'_> {
    /// As JSON (a number JSON cannot hold, NaN or infinite, is `null`, as `serde_json` has it).
    pub fn json(&self) -> serde_json::Value {
        match *self {
            Leaf::Number(n) => n.into(),
            Leaf::Integer(n) => n.into(),
            Leaf::Bool(b) => b.into(),
            Leaf::Text(t) => t.into(),
        }
    }

    /// A JSON object of `leaves`, each under its name.
    pub fn object(leaves: &[(&str, Leaf<'_>)]) -> serde_json::Value {
        serde_json::Value::Object(leaves.iter().map(|(key, leaf)| ((*key).to_owned(), leaf.json())).collect())
    }

    /// `held` becomes this, as [`Values::merge`] would set it from [`Leaf::json`]: a text written
    /// over the text there, and a number JSON cannot hold (its `null`) setting nothing.
    fn write(&self, held: &mut Value) {
        match (*self, held) {
            (Leaf::Text(text), Value::Text(held)) => {
                if held != text {
                    held.clear();
                    held.push_str(text);
                }
            }
            (Leaf::Number(n), _) if !n.is_finite() => {}
            (Leaf::Number(n), held) => *held = Value::Number(n),
            (Leaf::Integer(n), held) => *held = Value::Number(n as f64),
            (Leaf::Bool(b), held) => *held = Value::Bool(b),
            (Leaf::Text(text), held) => *held = Value::Text(text.to_owned()),
        }
    }
}

macro_rules! leaf_from {
    ($variant:ident as $as:ty: $($t:ty),*) => {$(
        impl From<$t> for Leaf<'_> {
            fn from(n: $t) -> Self { Leaf::$variant(n as $as) }
        }
    )*};
}
leaf_from!(Number as f64: f32, f64);
leaf_from!(Integer as i64: i32, u32, i64, u16, u8);

impl From<bool> for Leaf<'_> {
    fn from(b: bool) -> Self {
        Leaf::Bool(b)
    }
}

impl<'a> From<&'a str> for Leaf<'a> {
    fn from(t: &'a str) -> Self {
        Leaf::Text(t)
    }
}

/// Values set row by row, each row a name (`plate.3`) with the same keys under it
/// (`plate.3.health`, `plate.3.name`: a document's repeated slots), without building a tree of
/// them each frame: the names are made once and found among the values once, again only when the
/// values' names change ([`Values::names`]: a frame refilled with what the last named keeps them),
/// so a frame sets each leaf at its place, no name made or searched for, no text made again.
#[derive(Clone, Debug)]
pub struct Table {
    rows: Vec<String>,
    keys: Vec<String>,
    /// The [`Values::names`] `places` were found in (0: none yet).
    names: u64,
    /// Where each row's keys are among those values, row after row.
    places: Vec<u32>,
}

impl Table {
    /// Rows named `rows`, each with `keys` (dotted further as they like: `pip.0.shown`).
    pub fn new(rows: impl IntoIterator<Item = String>, keys: &[&str]) -> Table {
        let keys = keys.iter().map(|&k| k.to_owned()).collect();
        Table { rows: rows.into_iter().collect(), keys, names: 0, places: Vec::new() }
    }

    /// Its rows, to set into `values`: a name of them `values` lack is made first (as 0, until set).
    pub fn rows<'a>(&'a mut self, values: &'a mut Values) -> Rows<'a> {
        if self.names == 0 || self.names != values.names() {
            self.find(values);
        }
        Rows { table: self, values }
    }

    /// Where every name of it is among `values` (made there first if missing).
    fn find(&mut self, values: &mut Values) {
        let mut name = String::new();
        let names = |name: &mut String, row: &str, key: &str| {
            name.clear();
            name.push_str(row);
            name.push('.');
            name.push_str(key);
        };
        for row in &self.rows {
            for key in &self.keys {
                names(&mut name, row, key);
                if values.find(&name).is_err() {
                    values.set(name.clone(), 0);
                }
            }
        }
        self.places.clear();
        for row in &self.rows {
            for key in &self.keys {
                names(&mut name, row, key);
                self.places.push(values.find(&name).expect("made above") as u32);
            }
        }
        self.names = values.names();
    }
}

/// A [`Table`]'s rows, ready to be set into one frame's values ([`Table::rows`]).
pub struct Rows<'a> {
    table: &'a Table,
    values: &'a mut Values,
}

impl Rows<'_> {
    /// Set row `row` (by its place among the table's rows): `leaves`, one for each of the table's
    /// keys in its order, each with the key it is for (checked in debug builds).
    pub fn set(&mut self, row: usize, leaves: &[(&str, Leaf<'_>)]) {
        let keys = self.table.keys.len();
        assert_eq!(leaves.len(), keys, "a row sets every key of its table");
        let places = &self.table.places[row * keys..(row + 1) * keys];
        for ((&place, (key, leaf)), name) in places.iter().zip(leaves).zip(&self.table.keys) {
            debug_assert_eq!(*key, name.as_str(), "a row's leaves in its table's order");
            leaf.write(&mut self.values.entries[place as usize].1);
        }
    }
}

/// Every leaf of `map` (a number, a boolean or a text; `null` is none) with its dotted name
/// ([`Values::from_json`]), in order; `name` holds the names of the objects it is in.
fn flatten<'j>(
    name: &mut String,
    map: &'j serde_json::Map<String, serde_json::Value>,
    out: &mut dyn FnMut(&str, &'j serde_json::Value),
) -> Result<(), String> {
    for (key, value) in map {
        let outer = name.len();
        if outer > 0 {
            name.push('.');
        }
        name.push_str(key);
        match value {
            serde_json::Value::Object(inner) => flatten(name, inner, out)?,
            serde_json::Value::Null => {}
            serde_json::Value::Array(_) => return Err(format!("value `{name}`: arrays are not values")),
            leaf => out(name, leaf),
        }
        name.truncate(outer);
    }
    Ok(())
}

/// A leaf of [`flatten`] as a value.
fn leaf(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::String(s) => Value::Text(s.clone()),
        _ => unreachable!("flatten hands over numbers, booleans and texts"),
    }
}

/// `held` becomes leaf `json`, a text written over the text there.
fn write(held: &mut Value, json: &serde_json::Value) {
    match (held, json) {
        (Value::Text(t), serde_json::Value::String(s)) => t.clone_from(s),
        (held, json) => *held = leaf(json),
    }
}

/// A text template: literal text with `{name}` holes, a number written whole; or with the figure
/// it is written as after a colon ([`Figure::parse`]): `{speed:1}` (one decimal), `{left:clock}`
/// ("4:05"), `{left:clock.1}` ("0:12.3"), `{left:countdown}` ("2.7", "24"), `{price:compact}`
/// ("12k"), `{coins:grouped}` ("12,345").
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Template(Vec<Piece>);

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(String),
    Hole { bound: Bound, figure: Option<Figure> },
}

impl Template {
    pub fn parse(source: &str) -> Result<Template, String> {
        let mut pieces = Vec::new();
        let mut rest = source;
        while let Some(open) = rest.find('{') {
            if open > 0 {
                pieces.push(Piece::Text(rest[..open].to_owned()));
            }
            let close = rest[open..].find('}').ok_or_else(|| format!("unclosed `{{` in text {source:?}"))? + open;
            let hole = &rest[open + 1..close];
            let (name, figure) = match hole.split_once(':') {
                Some((name, f)) => (name, Some(Figure::parse(f).ok_or_else(|| format!("no figure `{f}` in `{{{hole}}}`: a count of decimals, or clock, clock.1, countdown, compact or grouped"))?)),
                None => (hole, None),
            };
            if name.is_empty() {
                return Err(format!("empty `{{}}` in text {source:?}"));
            }
            pieces.push(Piece::Hole { bound: Bound::new(name), figure });
            rest = &rest[close + 1..];
        }
        if !rest.is_empty() {
            pieces.push(Piece::Text(rest.to_owned()));
        }
        Ok(Template(pieces))
    }

    /// Fill the holes, appended to `out`.
    pub fn render_into(&self, values: Lookup<'_>, missing: &mut dyn FnMut(&str), out: &mut String) {
        for piece in &self.0 {
            match piece {
                Piece::Text(t) => out.push_str(t),
                Piece::Hole { bound, figure } => match values.get(bound) {
                    Some(value) => value.format(*figure, out),
                    None => missing(&bound.name),
                },
            }
        }
    }

    /// What its holes bind, in order.
    pub fn bounds(&self) -> impl Iterator<Item = &Bound> {
        self.0.iter().filter_map(|piece| match piece {
            Piece::Hole { bound, .. } => Some(bound),
            Piece::Text(_) => None,
        })
    }

    pub fn bounds_mut(&mut self) -> impl Iterator<Item = &mut Bound> {
        self.0.iter_mut().filter_map(|piece| match piece {
            Piece::Hole { bound, .. } => Some(bound),
            Piece::Text(_) => None,
        })
    }
}

/// A document's bindings ([`Bound`]) resolved against one set of names ([`Values::names`]):
/// each one's place among the values, or none. Resolved again only when the names change.
#[derive(Default)]
pub(crate) struct Resolved {
    names: Option<u64>,
    at: Vec<Option<u32>>,
}

impl Resolved {
    /// `values` as a document binding `bindings` (by slot) reads them.
    pub fn lookup<'a>(&'a mut self, bindings: &[String], values: &'a Values) -> Lookup<'a> {
        if self.names != Some(values.names()) || self.at.len() != bindings.len() {
            self.at.clear();
            self.at.extend(bindings.iter().map(|name| values.find(name).ok().map(|at| at as u32)));
            self.names = Some(values.names());
        }
        Lookup { values, at: &self.at }
    }
}

/// The values a document reads this frame, its bindings already found among them.
#[derive(Clone, Copy)]
pub(crate) struct Lookup<'a> {
    values: &'a Values,
    at: &'a [Option<u32>],
}

impl<'a> Lookup<'a> {
    pub fn get(&self, bound: &Bound) -> Option<&'a Value> {
        self.at[bound.slot].map(|at| self.values.at(at as usize))
    }

    /// A value named at paint time (a bound icon's `src`), looked up by its name.
    pub fn named(&self, name: &str) -> Option<&'a Value> {
        self.values.get(name)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// `source` filled from `json`, its holes given their places as a document would.
    fn filled(source: &str, json: serde_json::Value) -> Result<String, String> {
        let mut template = Template::parse(source)?;
        let mut bindings = Vec::new();
        for (slot, bound) in template.bounds_mut().enumerate() {
            bound.slot = slot;
            bindings.push(bound.name.clone());
        }
        let values = Values::from_json(&json)?;
        let mut resolved = Resolved::default();
        let mut out = String::new();
        template.render_into(resolved.lookup(&bindings, &values), &mut |_| {}, &mut out);
        Ok(out)
    }

    #[test]
    fn a_hole_writes_a_number_as_the_figure_it_names() {
        let json = json!({ "left": 72.4, "price": 12_550, "coins": 1_234_567, "speed": 2.26, "name": "Ume" });
        let text = "{name}: {left:clock} · {left:clock.1} · {left:countdown} · {price:compact} · {coins:grouped} · {speed:1} · {speed}";
        assert_eq!(filled(text, json.clone()).unwrap(), "Ume: 1:13 · 1:12.4 · 73 · 12k · 1,234,567 · 2.3 · 2");
        // Text is written as it is, whatever the figure.
        assert_eq!(filled("{name:clock}", json.clone()).unwrap(), "Ume");
        assert!(filled("{left:hours}", json).unwrap_err().contains("no figure `hours`"));
    }

    #[test]
    fn refilled_values_are_what_the_json_makes_whatever_was_there() {
        let frames = [
            json!({ "a": { "b": 1, "c": "one" }, "a-b": true, "z": null }),
            json!({ "a": { "b": 2, "c": "two", "d": { "e": false } }, "a.b": 3, "y": "new" }),
            json!({ "a": { "c": "two" }, "a-b": "now a text" }),
            json!({}),
            json!({ "b": 0.5 }),
        ];
        let mut kept = Values::new();
        kept.set("set.by.hand", 1);
        for json in &frames {
            kept.refill(json).unwrap();
            assert_eq!(kept, Values::from_json(json).unwrap(), "after {json}");
        }
        // The later of two leaves with one name wins, as setting them in turn would.
        assert_eq!(Values::from_json(&frames[1]).unwrap().get("a.b"), Some(&Value::Number(3.0)));
        // A refill that fails leaves the values as they were.
        assert!(kept.refill(&json!({ "a": [1] })).is_err());
        assert_eq!(kept, Values::from_json(&frames[4]).unwrap());
    }

    #[test]
    fn a_refill_naming_what_the_last_did_is_what_the_json_makes_whatever_came_between() {
        // Frames naming the same (twice a name among them: the later wins), others naming more,
        // fewer or other names; between some, names set and merged over them.
        let same =
            |n: f64, t: &str| json!({ "a": { "b": n, "c": t, "d": { "e": n > 1.0 } }, "a.b": n * 2.0, "z": null });
        let frames = [
            same(1.0, "one"),
            same(2.0, "two"),
            same(3.0, ""),
            json!({ "a": { "b": 4, "c": "four" }, "a.b": 8 }),
            json!({ "a": { "b": 4, "c": "four" }, "a.b": 8 }),
            same(5.0, "five"),
            same(6.0, "six"),
            json!({ "q": 1, "a": { "c": "first?" } }),
            same(7.0, "seven"),
        ];
        let mut kept = Values::new();
        let mut names = None;
        for (frame, json) in frames.iter().enumerate() {
            kept.refill(json).unwrap();
            assert_eq!(kept, Values::from_json(json).unwrap(), "frame {frame}: {json}");
            if [2, 6].contains(&frame) {
                assert_eq!(Some(kept.names()), names, "frame {frame}: the same names, the same set of names");
            }
            names = Some(kept.names());
            // What the program sets over a frame: a value it named (the set of names kept), and
            // on some frames a name of its own (a new set of names, gone with the next refill).
            kept.set("a.c", "set over");
            if frame % 3 == 0 {
                kept.merge(&json!({ "own": { "mark": frame } })).unwrap();
                names = None;
            }
        }
        // A refill that fails leaves them as they were, and the next one still knows its names.
        let before = kept.clone();
        assert!(kept.refill(&json!({ "a": { "b": [1] } })).is_err());
        assert_eq!(kept, before);
        kept.refill(&same(8.0, "eight")).unwrap();
        assert_eq!(kept, Values::from_json(&same(8.0, "eight")).unwrap());
    }

    #[test]
    fn a_table_sets_what_merging_its_rows_as_json_would_and_keeps_the_names() {
        let row = |n: f32, name: &'static str| -> [(&'static str, Leaf<'static>); 5] {
            [
                ("shown", (n > 1.0).into()),
                ("x", n.into()),
                ("id", (n as u32).into()),
                ("name", name.into()),
                ("pip.0.on", true.into()),
            ]
        };
        let keys: Vec<&str> = row(0.0, "").iter().map(|(k, _)| *k).collect();
        let mut table = Table::new((0..3).map(|n| format!("plate.{n}")), &keys);
        // What a frame's values are made from: every row there, hidden (a HUD's slots, before the
        // program places them).
        let hidden = Leaf::object(&row(0.0, ""));
        let frame = json!({ "a": 1, "plate": { "0": hidden.clone(), "1": hidden.clone(), "2": hidden } });
        let (mut set, mut merged) = (Values::from_json(&frame).unwrap(), Values::from_json(&frame).unwrap());
        for (k, (n, name)) in [(1.5, "Kaito"), (2.0, "Rin"), (0.25, "")].into_iter().enumerate() {
            set.refill(&frame).unwrap();
            merged.refill(&frame).unwrap();
            let names = set.names();
            let mut rows = table.rows(&mut set);
            for r in 0..3 {
                rows.set(r, &row(n + r as f32, name));
            }
            let json: serde_json::Map<String, serde_json::Value> =
                (0..3).map(|r| (r.to_string(), Leaf::object(&row(n + r as f32, name)))).collect();
            merged.merge(&json!({ "plate": json })).unwrap();
            assert_eq!(set, merged, "frame {k}");
            assert_eq!(set.names(), names, "frame {k}: no name made");
        }
        // Names the values lack are made.
        let mut fresh = Values::new();
        table.rows(&mut fresh).set(1, &row(3.0, "Aoi"));
        assert_eq!(fresh.get("plate.1.name"), Some(&Value::Text("Aoi".into())));
        assert_eq!(fresh.get("plate.0.x"), Some(&Value::Number(0.0)), "made as 0, not set");
        assert_eq!(set.get("plate.1.name"), Some(&Value::Text(String::new())));
        assert_eq!(set.get("plate.2.id"), Some(&Value::Number(2.0)));
        // A number JSON cannot hold sets nothing, as its `null` would not.
        let mut rows = table.rows(&mut set);
        let leaves = [("shown", true.into()), ("x", f32::NAN.into()), ("id", 1.into()), ("name", "".into())];
        rows.set(0, &[leaves[0], leaves[1], leaves[2], leaves[3], ("pip.0.on", true.into())]);
        assert_eq!(set.get("plate.0.x"), Some(&Value::Number(0.25)));
        assert_eq!(Leaf::Number(f64::NAN).json(), serde_json::Value::Null);
    }

    #[test]
    fn merged_values_are_set_over_the_rest_and_a_new_name_is_a_new_set_of_names() {
        let mut values = Values::from_json(&json!({ "a": 1, "plate": { "0": { "x": 0.5, "name": "" } } })).unwrap();
        let names = values.names();
        values.merge(&json!({ "plate": { "0": { "x": 0.25, "name": "Kaito" } } })).unwrap();
        assert_eq!(values.names(), names, "the same names");
        assert_eq!(
            values,
            Values::from_json(&json!({ "a": 1, "plate": { "0": { "x": 0.25, "name": "Kaito" } } })).unwrap()
        );
        values.merge(&json!({ "b": true })).unwrap();
        assert_ne!(values.names(), names);
        assert_eq!(values.get("b"), Some(&Value::Bool(true)));
        values.refill(&json!({ "a": 2, "b": false })).unwrap();
        let names = values.names();
        values.refill(&json!({ "a": 3, "b": true })).unwrap();
        assert_eq!(values.names(), names, "a refill naming the same keeps the set of names");
    }
}
