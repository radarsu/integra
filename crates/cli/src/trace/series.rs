//! One traced value over time, kept as runs (a value and the sample it starts at), so a value
//! that holds still for a thousand ticks costs one entry; and what is said about it: a summary,
//! thinned points, the changes, the jumps.

use serde_json::{Map, Value, json};

/// Where samples were taken: a tick of a recording, or a frame of a flight log (with its time and
/// predicted tick).
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub at: u64,
    pub t_ms: Option<f64>,
    pub tick: Option<u64>,
}

/// The axis every series of one trace shares.
pub struct Axis {
    /// `"tick"` or `"frame"`.
    pub unit: &'static str,
    pub samples: Vec<Sample>,
}

impl Axis {
    /// `{"tick": t}`, or `{"frame": f, "t_ms": ms, "tick": t}`.
    pub fn stamp(&self, i: usize) -> Map<String, Value> {
        let s = self.samples[i];
        let mut m = Map::new();
        m.insert(self.unit.into(), json!(s.at));
        if let Some(t) = s.t_ms {
            m.insert("t_ms".into(), json!((t * 10.0).round() / 10.0));
        }
        if let Some(t) = s.tick {
            m.insert("tick".into(), json!(t));
        }
        m
    }
}

#[derive(Default)]
pub struct Series {
    /// `(first sample, value)`, `None` where the value was absent; consecutive runs differ.
    runs: Vec<(usize, Option<Value>)>,
    len: usize,
}

/// How far apart two values are, when both are numbers or 2- or 3-vectors (`[x, y, z]` or
/// `{"x", "y", "z"}`): the absolute difference, or the Euclidean distance.
pub fn distance(a: &Value, b: &Value) -> Option<f64> {
    match (numbers(a)?, numbers(b)?) {
        (x, y) if x.len() == y.len() => Some(x.iter().zip(&y).map(|(p, q)| (p - q) * (p - q)).sum::<f64>().sqrt()),
        _ => None,
    }
}

/// A value as one number or a vector of 2 or 3 numbers.
pub(crate) fn numbers(v: &Value) -> Option<Vec<f64>> {
    match v {
        Value::Number(n) => Some(vec![n.as_f64()?]),
        Value::Array(items) if (2..=3).contains(&items.len()) => items.iter().map(Value::as_f64).collect(),
        Value::Object(o) if o.contains_key("x") && o.contains_key("y") && (2..=3).contains(&o.len()) => {
            ["x", "y", "z"].iter().filter_map(|k| o.get(*k)).map(Value::as_f64).collect()
        }
        _ => None,
    }
}

impl Series {
    /// A series that starts at sample `at` (absent before it).
    pub fn starting_at(at: usize) -> Series {
        let mut s = Series::default();
        if at > 0 {
            s.runs.push((0, None));
        }
        s.len = at;
        s
    }

    /// The value at the next sample.
    pub fn push(&mut self, value: Option<Value>) {
        if self.runs.last().is_none_or(|(_, v)| *v != value) {
            self.runs.push((self.len, value));
        }
        self.len += 1;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Every run as `(first sample, last sample, value)`.
    fn spans(&self) -> impl Iterator<Item = (usize, usize, Option<&Value>)> + '_ {
        self.runs.iter().enumerate().map(|(i, (from, v))| {
            let to = self.runs.get(i + 1).map_or(self.len, |r| r.0) - 1;
            (*from, to, v.as_ref())
        })
    }

    pub fn value_at(&self, i: usize) -> Option<&Value> {
        let run = self.runs.partition_point(|(from, _)| *from <= i);
        self.runs.get(run.checked_sub(1)?)?.1.as_ref()
    }

    /// Steps between consecutive samples that are both present: `(sample, before, after, distance)`.
    fn steps(&self) -> impl Iterator<Item = (usize, &Value, &Value, Option<f64>)> + '_ {
        self.runs.windows(2).filter_map(|w| {
            let (Some(a), Some(b)) = (&w[0].1, &w[1].1) else { return None };
            Some((w[1].0, a, b, distance(a, b)))
        })
    }

    /// First and last values, how often it changed, ranges and the biggest step.
    pub fn summary(&self, axis: &Axis, show: &dyn Fn(&Value) -> Value) -> Value {
        let mut out = Map::new();
        let present: Vec<_> = self.spans().filter_map(|(f, t, v)| Some((f, t, v?))).collect();
        let Some(&(first_at, _, first)) = present.first() else {
            out.insert("present".into(), json!(0));
            return Value::Object(out);
        };
        let &(_, last_at, last) = present.last().expect("non-empty");
        let at = |i: usize, v: &Value| {
            let mut m = axis.stamp(i);
            m.insert("value".into(), show(v));
            Value::Object(m)
        };
        out.insert("first".into(), at(first_at, first));
        out.insert("last".into(), at(last_at, last));
        out.insert("changes".into(), json!(self.runs.len() - 1));
        let absent: usize = self.spans().filter(|s| s.2.is_none()).map(|(f, t, _)| t + 1 - f).sum();
        if absent > 0 {
            out.insert("absent_samples".into(), json!(absent));
        }
        // Ranges, per axis for vectors.
        if let Some(all) = present.iter().map(|p| numbers(p.2)).collect::<Option<Vec<_>>>()
            && all.iter().all(|n| n.len() == all[0].len())
        {
            let dims = all[0].len();
            let integers = present.iter().all(|p| p.2.is_i64() || p.2.is_u64());
            let fold = |pick: fn(f64, f64) -> f64| {
                let v: Vec<f64> = (0..dims).map(|d| all.iter().map(|n| n[d]).reduce(pick).unwrap_or(0.0)).collect();
                match dims {
                    1 if integers => json!(v[0] as i64),
                    1 => show(&json!(v[0])),
                    _ => show(&json!(v)),
                }
            };
            out.insert("min".into(), fold(f64::min));
            out.insert("max".into(), fold(f64::max));
            if let Some((i, _, _, d)) =
                self.steps().filter(|s| s.3.is_some()).max_by(|a, b| a.3.partial_cmp(&b.3).expect("no NaN in JSON"))
            {
                let mut m = axis.stamp(i);
                m.insert("by".into(), show(&json!(d.unwrap_or(0.0))));
                out.insert("max_step".into(), Value::Object(m));
            }
        }
        Value::Object(out)
    }

    /// At most `limit` points, evenly spread, first and last included: `[at, value]` each.
    pub fn points(&self, axis: &Axis, limit: usize, show: &dyn Fn(&Value) -> Value) -> Vec<Value> {
        let n = self.len;
        let picks: Vec<usize> = if n <= limit || limit < 2 {
            (0..n.min(limit.max(1))).collect()
        } else {
            (0..limit).map(|k| k * (n - 1) / (limit - 1)).collect()
        };
        picks.into_iter().map(|i| json!([axis.samples[i].at, self.value_at(i).map_or(Value::Null, show)])).collect()
    }

    /// Every run: `{"from", "to", "value"}` (from/to on the axis).
    pub fn changes(&self, axis: &Axis, show: &dyn Fn(&Value) -> Value) -> Vec<Value> {
        self.spans()
            .map(|(f, t, v)| {
                json!({ "from": axis.samples[f].at, "to": axis.samples[t].at, "value": v.map_or(Value::Null, show) })
            })
            .collect()
    }

    /// Steps farther than `threshold` between consecutive present samples.
    pub fn jumps(&self, axis: &Axis, threshold: f64, show: &dyn Fn(&Value) -> Value) -> Vec<Value> {
        self.steps()
            .filter(|s| s.3.is_some_and(|d| d > threshold))
            .map(|(i, a, b, d)| {
                let mut m = axis.stamp(i);
                m.insert("by".into(), show(&json!(d.unwrap_or(0.0))));
                m.insert("from".into(), show(a));
                m.insert("to".into(), show(b));
                Value::Object(m)
            })
            .collect()
    }
}
