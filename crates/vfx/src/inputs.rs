//! **Inputs**: what an instance's player hands over as it plays it, for its file to read. An
//! effect declares them (`"inputs": { "tint": { "default": "#ffffff", "about": "..." },
//! "progress": { "default": 1, "range": [0, 1] } }`), each a number or a colour with its default;
//! a player hands its own values over by name ([`Inputs`], `Instance::inputs`), the rest playing
//! at their defaults. A colour input is named where a colour is written (`"$tint"`, `"$tint*3"`:
//! a sprite's `color` over its life, a trail's, a ribbon's, a mesh's or a light's `color`); a
//! number input in an `"=..."` written for a layer's `intensity` or `scale` or an emitter's
//! `spawn.rate` (`"=40 * progress"`), worked out as each instance is played ([`Formula`]). So one
//! file draws a firework in any shell's colours, dust in the colour of the ground it rises from,
//! or sparks as thick as a channel is far along, where code would otherwise draw each by hand.
//!
//! What an effect costs is held to its inputs at their dearest: a number at whichever end of its
//! `range` makes each formula most (`Inputs::dearest`, what `crate::bake` plays). An effect's
//! inputs are its own and those of every effect it uses (a part's inputs are named alike in the
//! effect using it, and handed over to it by name).

use crate::color::Color;
use crate::expr::Expr;

/// The most inputs an effect may declare (its own and its parts' together), and an instance be
/// handed.
pub const MOST_INPUTS: usize = 8;

/// An input's value: a number or a colour (linear RGB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Number(f32),
    Color([f32; 3]),
}

impl Value {
    /// As a file writes it.
    pub fn to_json(self) -> serde_json::Value {
        match self {
            Value::Number(n) => serde_json::Value::from(n as f64),
            Value::Color(c) => serde_json::Value::from(c.map(f64::from).to_vec()),
        }
    }

    /// What it is: `"number"` or `"colour"`.
    pub fn kind(self) -> &'static str {
        match self {
            Value::Number(_) => "number",
            Value::Color(_) => "colour",
        }
    }
}

/// One input an effect declares (its file's `inputs`).
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub name: String,
    /// What it is for, as its file says.
    pub about: String,
    /// What it plays at where its player hands nothing over.
    pub default: Value,
    /// A number's least and most it is played at (what its cost is held to: [`Formula::most`]).
    /// Absent in its file: from 0 (or its default, if less) to 1 (or its default, if more).
    pub range: [f32; 2],
}

/// The fields of an input as a file writes it.
pub const INPUT_FIELDS: [&str; 3] = ["default", "about", "range"];

impl Input {
    /// Input `name` as a file writes it: its default (a number or a colour) alone, or
    /// `{ "default": ..., "about": "...", "range": [least, most] }`.
    pub fn read(name: &str, value: &serde_json::Value) -> Result<Input, String> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("input `{name}`: a name is letters, digits and `_`"));
        }
        if ["size", "duration", "pi"].contains(&name) {
            return Err(format!("input `{name}`: `size`, `duration` and `pi` are the effect's own"));
        }
        let (default, about, range) = match value.as_object().filter(|o| o.contains_key("default")) {
            Some(described) => {
                if let Some(extra) = described.keys().find(|k| !INPUT_FIELDS.contains(&k.as_str())) {
                    return Err(format!("input `{name}`: {}", crate::expand::unknown("field", extra, INPUT_FIELDS)));
                }
                let about = described.get("about").map(|a| a.as_str().map(str::to_string).ok_or("`about` is text")).transpose()?;
                let range = described
                    .get("range")
                    .map(|r| serde_json::from_value::<[f32; 2]>(r.clone()).map_err(|_| "`range` is [least, most]".to_string()))
                    .transpose()?;
                (&described["default"], about.unwrap_or_default(), range)
            }
            None => (value, String::new(), None),
        };
        let default = match default {
            serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0) as f32),
            colour => Value::Color(Color::from_json(colour).map_err(|e| format!("input `{name}`: its default is a number or {e}"))?.0),
        };
        let range = match (default, range) {
            (Value::Color(_), Some(_)) => return Err(format!("input `{name}`: a colour has no `range`")),
            (Value::Number(n), None) => [n.min(0.0), n.max(1.0)],
            (Value::Number(n), Some([least, most])) if least <= n && n <= most => [least, most],
            (Value::Number(n), Some(r)) => return Err(format!("input `{name}`: its default {n} is outside its `range` {r:?}")),
            (Value::Color(_), None) => [0.0; 2],
        };
        Ok(Input { name: name.to_string(), about, default, range })
    }

    /// As a file writes it, every field said.
    pub fn to_json(&self) -> serde_json::Value {
        let mut fields = serde_json::Map::new();
        fields.insert("default".into(), self.default.to_json());
        if !self.about.is_empty() {
            fields.insert("about".into(), serde_json::Value::from(self.about.as_str()));
        }
        if let Value::Number(_) = self.default {
            fields.insert("range".into(), serde_json::Value::from(self.range.map(f64::from).to_vec()));
        }
        serde_json::Value::Object(fields)
    }
}

/// What a player hands an instance as it plays it (`Instance::inputs`): values by name, at most
/// [`MOST_INPUTS`]. A name the effect does not declare is not read; an input not handed over plays
/// at its default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inputs {
    given: [(&'static str, Value); MOST_INPUTS],
    len: u8,
    /// Every formula at its most over its inputs' ranges, every colour its default: what an
    /// effect's cost is held to ([`Inputs::dearest`]).
    dearest: bool,
}

impl Default for Inputs {
    fn default() -> Inputs {
        Inputs::NONE
    }
}

impl Inputs {
    /// Nothing handed over: every input at its default.
    pub const NONE: Inputs = Inputs { given: [("", Value::Number(0.0)); MOST_INPUTS], len: 0, dearest: false };

    /// What an effect's cost is held to: each formula at its most over its inputs' ranges.
    pub const fn dearest() -> Inputs {
        Inputs { dearest: true, ..Inputs::NONE }
    }

    /// These with `name` set to `value` (past [`MOST_INPUTS`] names, the last is replaced).
    pub fn with(mut self, name: &'static str, value: Value) -> Inputs {
        match self.given[..self.len as usize].iter().position(|(n, _)| *n == name) {
            Some(i) => self.given[i].1 = value,
            None => {
                let i = (self.len as usize).min(MOST_INPUTS - 1);
                self.given[i] = (name, value);
                self.len = (i + 1) as u8;
            }
        }
        self
    }

    /// These with number input `name` set to `value`.
    pub fn number(self, name: &'static str, value: f32) -> Inputs {
        self.with(name, Value::Number(value))
    }

    /// These with colour input `name` set to `rgb` (linear).
    pub fn color(self, name: &'static str, rgb: [f32; 3]) -> Inputs {
        self.with(name, Value::Color(rgb))
    }

    /// What is handed over as `name`.
    pub fn get(&self, name: &str) -> Option<Value> {
        self.given[..self.len as usize].iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    /// Whether these are [`Inputs::dearest`].
    pub fn is_dearest(&self) -> bool {
        self.dearest
    }
}

/// An effect's inputs as an instance plays it: each its value handed over or its default, by its
/// place among the effect's inputs (a colour's light where it is one, a number where it is one).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Values {
    pub numbers: [f32; MOST_INPUTS],
    pub colors: [[f32; 3]; MOST_INPUTS],
    pub dearest: bool,
}

impl Values {
    pub const DEFAULT: Values = Values { numbers: [0.0; MOST_INPUTS], colors: [[1.0; 3]; MOST_INPUTS], dearest: false };

    /// `inputs` (an effect's) as `given` hands them over. A value of the other kind than its input
    /// is not read (in a debug build, it is an error of the player's).
    pub fn of(inputs: &[Input], given: &Inputs) -> Values {
        let mut values = Values { dearest: given.dearest, ..Values::DEFAULT };
        for (slot, input) in inputs.iter().enumerate().take(MOST_INPUTS) {
            let value = match given.get(&input.name) {
                Some(v) if std::mem::discriminant(&v) == std::mem::discriminant(&input.default) => v,
                Some(v) => {
                    debug_assert!(false, "input `{}` is a {}, handed a {}", input.name, input.default.kind(), v.kind());
                    input.default
                }
                None => input.default,
            };
            match value {
                Value::Number(n) => values.numbers[slot] = n,
                Value::Color(c) => values.colors[slot] = c,
            }
        }
        values
    }
}

/// A number worked out as an instance plays (an `"=..."` naming an effect's number inputs), and
/// the most it is over its inputs' ranges (what its cost is held to).
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    pub expr: Expr,
    pub most: f32,
}

impl Formula {
    /// `source` (an `"=..."` without its `=`, its params put in) over `inputs`: its names each a
    /// number input among them.
    pub fn read(source: &str, inputs: &[Input]) -> Result<Formula, String> {
        let expr = crate::expr::parse(source)?;
        for name in expr.names() {
            match inputs.iter().find(|i| i.name == name) {
                Some(Input { default: Value::Color(_), .. }) => {
                    return Err(format!("`={source}`: `{name}` is a colour input: a formula names number inputs"));
                }
                Some(_) => {}
                None => {
                    let numbers = inputs.iter().filter(|i| matches!(i.default, Value::Number(_))).map(|i| i.name.as_str());
                    return Err(format!("`={source}`: {}", crate::expand::unknown("number input", name, numbers)));
                }
            }
        }
        let used: Vec<usize> = expr.names().iter().filter_map(|n| inputs.iter().position(|i| i.name == *n)).collect();
        let names: Vec<&str> = inputs.iter().map(|i| i.name.as_str()).collect();
        let expr = expr.slots(&names)?;
        // The most it is: at every corner of its inputs' ranges, and at their defaults.
        let mut most = f32::MIN;
        for corner in 0..(1u32 << used.len()).max(1) + 1 {
            let mut slots = [0.0; MOST_INPUTS];
            for (slot, input) in inputs.iter().enumerate().take(MOST_INPUTS) {
                if let Value::Number(n) = input.default {
                    slots[slot] = n;
                }
            }
            if corner > 0 {
                for (bit, &slot) in used.iter().enumerate() {
                    slots[slot] = inputs[slot].range[((corner - 1) >> bit & 1) as usize];
                }
            }
            most = most.max(expr.at(&slots));
        }
        Ok(Formula { expr, most })
    }

    /// Its value as `values` play it (at its most, where they are the dearest).
    pub fn at(&self, values: &Values) -> f32 {
        if values.dearest { self.most } else { self.expr.at(&values.numbers) }
    }
}
