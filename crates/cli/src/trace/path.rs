//! Field paths: where in a JSON value a traced series reads, e.g. `pos.y`, `own.drawn`,
//! `actors[entity=9].drawn`, `events[0].kind`.
//!
//! Dotted keys descend objects; `[n]` takes an array's element `n`; `[key=value]` takes the first
//! element of an array whose `key` equals `value` (read as JSON when it parses, else as a
//! string), because the things a frame lists (actors, events) come and go and their positions
//! in the list mean nothing.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Key(String),
    Index(usize),
    Match(String, Value),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldPath {
    text: String,
    steps: Vec<Step>,
}

impl FieldPath {
    pub fn parse(text: &str) -> Result<FieldPath, String> {
        let bad = |why: &str| format!("field path {text:?}: {why}");
        let mut steps = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix('[') {
                let end = after.find(']').ok_or_else(|| bad("`[` without `]`"))?;
                let inside = after[..end].trim();
                steps.push(match inside.split_once('=') {
                    Some((key, value)) => {
                        let value = value.trim();
                        let value = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_string()));
                        Step::Match(key.trim().to_string(), value)
                    }
                    None => Step::Index(inside.parse().map_err(|_| bad("`[...]` takes an index or key=value"))?),
                });
                rest = &after[end + 1..];
            } else {
                let rest_key = rest.strip_prefix('.').unwrap_or(rest);
                let end = rest_key.find(['.', '[']).unwrap_or(rest_key.len());
                let key = &rest_key[..end];
                if key.is_empty() {
                    return Err(bad("empty key"));
                }
                steps.push(Step::Key(key.to_string()));
                rest = &rest_key[end..];
            }
        }
        if steps.is_empty() {
            return Err(bad("empty"));
        }
        Ok(FieldPath { text: text.to_string(), steps })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The value at this path in `value`, if there is one.
    pub fn get<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        self.steps.iter().try_fold(value, |at, step| match step {
            Step::Key(key) => at.get(key),
            Step::Index(i) => at.get(i),
            Step::Match(key, wanted) => at.as_array()?.iter().find(|e| e.get(key) == Some(wanted)),
        })
    }
}
