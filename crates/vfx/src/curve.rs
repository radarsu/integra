//! Values over a life: [`Curve`] (a number, keys evenly spaced, keys at times, or an easing
//! between two values) and [`Range`] (a number, or a pick between two made once per particle).

use serde::Deserialize;

use crate::expand::unknown;

/// A value over 0..1 (a particle's life, a layer's window, a ribbon's length): one number; a list
/// of numbers evenly spaced from 0 to 1; `{ "keys": [[t, v], ...] }`; or
/// `{ "ease": "out_cubic", "from": a, "to": b }` (an easing from one value to another, sampled
/// into even keys when it is read: [`EASES`]). Linear between keys, held past the ends.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    Constant(f32),
    Even(Vec<f32>),
    Keys(Vec<(f32, f32)>),
}

impl Default for Curve {
    fn default() -> Curve {
        Curve::Constant(1.0)
    }
}

/// The easings a curve may name: `linear`; `smooth` (slow at both ends); `in_*` (slow, then
/// fast), `out_*` (fast, then slow) and `in_out_*` of `quad`, `cubic` and `expo`, each sharper
/// than the one before.
pub const EASES: [&str; 11] = [
    "linear",
    "smooth",
    "in_quad",
    "out_quad",
    "in_out_quad",
    "in_cubic",
    "out_cubic",
    "in_out_cubic",
    "in_expo",
    "out_expo",
    "in_out_expo",
];

/// How far easing `name` has got (0..1) at `t` (0..1).
fn ease(name: &str, t: f32) -> Option<f32> {
    let power = |p: i32| -> [f32; 3] {
        let inward = t.powi(p);
        let outward = 1.0 - (1.0 - t).powi(p);
        let both = if t < 0.5 { 0.5 * (2.0 * t).powi(p) } else { 1.0 - 0.5 * (2.0 - 2.0 * t).powi(p) };
        [inward, outward, both]
    };
    let expo = || -> [f32; 3] {
        let rise = |x: f32| if x <= 0.0 { 0.0 } else { 2f32.powf(10.0 * x - 10.0) };
        let inward = rise(t);
        let outward = 1.0 - rise(1.0 - t);
        let both = if t < 0.5 { 0.5 * rise(2.0 * t) } else { 1.0 - 0.5 * rise(2.0 - 2.0 * t) };
        [inward, outward, both]
    };
    Some(match name {
        "linear" => t,
        "smooth" => t * t * (3.0 - 2.0 * t),
        "in_quad" => power(2)[0],
        "out_quad" => power(2)[1],
        "in_out_quad" => power(2)[2],
        "in_cubic" => power(3)[0],
        "out_cubic" => power(3)[1],
        "in_out_cubic" => power(3)[2],
        "in_expo" => expo()[0],
        "out_expo" => expo()[1],
        "in_out_expo" => expo()[2],
        _ => return None,
    })
}

/// How many even keys an easing is sampled into.
const EASE_KEYS: usize = 17;

impl Curve {
    pub fn at(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::Constant(v) => *v,
            Curve::Even(values) => match values.len() {
                0 => 0.0,
                1 => values[0],
                n => {
                    let x = t * (n - 1) as f32;
                    let i = (x.floor() as usize).min(n - 2);
                    let f = x - i as f32;
                    values[i] + (values[i + 1] - values[i]) * f
                }
            },
            Curve::Keys(keys) => match keys.iter().position(|(k, _)| *k >= t) {
                None => keys.last().map_or(0.0, |k| k.1),
                Some(0) => keys[0].1,
                Some(i) => {
                    let (a, b) = (keys[i - 1], keys[i]);
                    let f = ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
                    a.1 + (b.1 - a.1) * f
                }
            },
        }
    }

    /// The largest value it takes.
    /// Whether it is not the same all along.
    pub fn varies(&self) -> bool {
        match self {
            Curve::Constant(_) => false,
            Curve::Even(values) => values.windows(2).any(|pair| pair[0] != pair[1]),
            Curve::Keys(keys) => keys.windows(2).any(|pair| pair[0].1 != pair[1].1),
        }
    }

    pub fn most(&self) -> f32 {
        match self {
            Curve::Constant(v) => *v,
            Curve::Even(values) => values.iter().copied().fold(f32::MIN, f32::max),
            Curve::Keys(keys) => keys.iter().map(|k| k.1).fold(f32::MIN, f32::max),
        }
    }

    /// `name`'s easing from `from` to `to`, as even keys.
    pub fn eased(name: &str, from: f32, to: f32) -> Result<Curve, String> {
        let values = (0..EASE_KEYS)
            .map(|i| ease(name, i as f32 / (EASE_KEYS - 1) as f32).map(|k| from + (to - from) * k))
            .collect::<Option<Vec<f32>>>()
            .ok_or_else(|| unknown("ease", name, EASES))?;
        Ok(Curve::Even(values))
    }

    /// A curve as a file writes it (see [`Curve`]).
    pub fn from_json(value: &serde_json::Value) -> Result<Curve, String> {
        const FORMS: &str =
            "a curve is a number, a list of numbers, { \"keys\": [[t, v], ...] } or { \"ease\": name, \"from\": a, \"to\": b }";
        let number = |v: &serde_json::Value| v.as_f64().map(|n| n as f32).ok_or_else(|| format!("{v} is not a number: {FORMS}"));
        match value {
            serde_json::Value::Number(_) => Ok(Curve::Constant(number(value)?)),
            serde_json::Value::Array(values) if values.is_empty() => Err("a curve needs at least one value".into()),
            serde_json::Value::Array(values) => Ok(Curve::Even(values.iter().map(number).collect::<Result<_, _>>()?)),
            serde_json::Value::Object(fields) if fields.contains_key("keys") => {
                if let Some(extra) = fields.keys().find(|k| *k != "keys") {
                    return Err(unknown("field of a curve's keys", extra, ["keys"]));
                }
                let keys: Vec<(f32, f32)> = serde_json::from_value(fields["keys"].clone()).map_err(|e| format!("`keys`: {e}: {FORMS}"))?;
                if keys.is_empty() || keys.windows(2).any(|w| w[1].0 < w[0].0) {
                    return Err("a curve's keys must be some, in order of time".into());
                }
                Ok(Curve::Keys(keys))
            }
            serde_json::Value::Object(fields) if fields.contains_key("ease") => {
                if let Some(extra) = fields.keys().find(|k| !["ease", "from", "to"].contains(&k.as_str())) {
                    return Err(unknown("field of an eased curve", extra, ["ease", "from", "to"]));
                }
                let name = fields["ease"].as_str().ok_or("`ease` names an easing")?;
                let end = |key: &str| fields.get(key).ok_or_else(|| format!("an eased curve has `{key}`")).and_then(number);
                Curve::eased(name, end("from")?, end("to")?)
            }
            _ => Err(FORMS.into()),
        }
    }
}

impl<'de> Deserialize<'de> for Curve {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Curve, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Curve::from_json(&value).map_err(serde::de::Error::custom)
    }
}

/// A value picked once (per particle): one number, or `[least, most]`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Range {
    pub least: f32,
    pub most: f32,
}

impl Range {
    pub const fn constant(v: f32) -> Range {
        Range { least: v, most: v }
    }

    /// The value `k` (0..1) of the way from least to most.
    pub fn pick(&self, k: f32) -> f32 {
        self.least + (self.most - self.least) * k
    }

    /// Both ends times `k`.
    pub fn times(&self, k: f32) -> Range {
        Range { least: self.least * k, most: self.most * k }
    }
}

impl<'de> Deserialize<'de> for Range {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Range, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            One(f32),
            Two([f32; 2]),
        }
        Ok(match Raw::deserialize(d).map_err(|_| serde::de::Error::custom("a range is a number or [least, most]"))? {
            Raw::One(v) => Range::constant(v),
            Raw::Two([a, b]) => Range { least: a, most: b },
        })
    }
}
