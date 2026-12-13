//! What differs between two worlds of one schema, in the JSON every tool reads them as: which
//! entities, which components, which fields. A replay that diverges uses it to say *what*
//! diverged, not only when, by comparing the world it replayed to the snapshot the recording
//! kept at the same tick.
//!
//! The report is capped, because it is read by agents in a context window: a few entries with
//! their differing fields (values longer than a line are cut), and counts for the rest.

use std::collections::BTreeMap;

use integra_kernel::{EntityId, World};
use serde::Serialize;
use serde_json::{Map, Value, json};

/// Entries listed in full; the rest are counted.
const ENTRIES: usize = 16;
/// Differing fields listed per entry.
const FIELDS: usize = 8;
/// Longest value shown, in characters of compact JSON.
const VALUE_CHARS: usize = 160;

/// How two worlds differ.
#[derive(Debug, Clone, Default, Serialize)]
pub struct WorldDiff {
    /// Entities that differ in any way (alive in one only, or any component).
    pub entities: usize,
    /// Per component: how many entities differ in it.
    pub components: BTreeMap<String, usize>,
    /// The first differences, by entity: `{"entity", "component", "fields": {path: {"recorded",
    /// "replayed"}}}`, or `{"entity", "only_in"}` for an entity alive in one world only.
    pub diverged: Vec<Value>,
    /// Differences not listed in `diverged`.
    pub more: usize,
}

impl WorldDiff {
    pub fn is_empty(&self) -> bool {
        self.entities == 0
    }
}

/// Compare `recorded` with `replayed` (same schema).
pub fn diff(recorded: &World, replayed: &World) -> WorldDiff {
    let mut ids: Vec<EntityId> = recorded.entities().chain(replayed.entities()).collect();
    ids.sort_unstable();
    ids.dedup();
    let names: Vec<&str> = recorded.schema().components().iter().map(|c| c.name).collect();
    let mut out = WorldDiff::default();
    let push = |out: &mut WorldDiff, entry: Value| {
        if out.diverged.len() < ENTRIES {
            out.diverged.push(entry);
        } else {
            out.more += 1;
        }
    };
    for id in ids {
        let label = if id == EntityId::WORLD { json!("world") } else { json!(id.0) };
        match (recorded.contains(id), replayed.contains(id)) {
            (true, false) => {
                out.entities += 1;
                push(&mut out, json!({ "entity": label, "only_in": "recorded" }));
                continue;
            }
            (false, true) => {
                out.entities += 1;
                push(&mut out, json!({ "entity": label, "only_in": "replayed" }));
                continue;
            }
            _ => {}
        }
        let mut differs = false;
        for &name in &names {
            let a = recorded.get_json(id, name).ok();
            let b = replayed.get_json(id, name).ok();
            if a == b {
                continue;
            }
            differs = true;
            *out.components.entry(name.to_string()).or_default() += 1;
            let mut fields = Map::new();
            let mut extra = 0;
            fields_of(&mut fields, &mut extra, String::new(), a.as_ref(), b.as_ref());
            let mut entry = json!({ "entity": label, "component": name, "fields": fields });
            if extra > 0 {
                entry["more_fields"] = json!(extra);
            }
            push(&mut out, entry);
        }
        if differs {
            out.entities += 1;
        }
    }
    out
}

/// The differing leaves of two values, by dotted path (objects are descended; anything else is
/// compared whole).
fn fields_of(fields: &mut Map<String, Value>, extra: &mut usize, path: String, a: Option<&Value>, b: Option<&Value>) {
    if a == b {
        return;
    }
    if let (Some(Value::Object(a)), Some(Value::Object(b))) = (a, b) {
        let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
        keys.sort_unstable();
        keys.dedup();
        for key in keys {
            let sub = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
            fields_of(fields, extra, sub, a.get(key), b.get(key));
        }
        return;
    }
    if fields.len() >= FIELDS {
        *extra += 1;
        return;
    }
    let path = if path.is_empty() { ".".to_string() } else { path };
    fields.insert(path, json!({ "recorded": shown(a), "replayed": shown(b) }));
}

/// A value as shown in a report: as is, or cut to a string when it is long.
fn shown(value: Option<&Value>) -> Value {
    let Some(value) = value else { return Value::Null };
    let text = value.to_string();
    if text.len() <= VALUE_CHARS {
        return value.clone();
    }
    let cut: String = text.chars().take(VALUE_CHARS).collect();
    json!(format!("{cut}… ({} chars)", text.len()))
}
