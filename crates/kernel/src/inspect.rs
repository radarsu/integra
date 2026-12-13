//! A JSON view of a world, for agents, tools and debugging.
//!
//! Components are addressed by their schema name, so a tool needs no Rust types to read or edit a
//! world: `{"id": 7, "game.Body": {...}}` is the same entity whether it came from a live server,
//! a replay or a fork.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::id::EntityId;
use crate::world::World;

/// Which part of a world to show. Empty lists mean "all".
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Filter {
    /// Only these components (by schema name); entities with none of them are left out.
    #[serde(default)]
    pub components: Vec<String>,
    /// Only these entities.
    #[serde(default)]
    pub entities: Vec<EntityId>,
}

/// Set the value at dotted `path` inside `whole` to `to`, and say what it was and what it is now: how tools edit a
/// component, a resource or a definition's row as JSON (`pos.y`; a key into a list is its index,
/// `attacks.11.max_range`; an empty path is `whole` itself). A number set where an integer was
/// is rounded to one, so a tool may say `12.0` of a count.
pub fn set_at(whole: &mut Value, path: &str, to: Value) -> Result<(Value, Value), String> {
    let slot = if path.is_empty() {
        whole
    } else {
        path.split('.')
            .try_fold(whole, |at, key| match key.parse::<usize>() {
                Ok(i) if at.is_array() => at.get_mut(i),
                _ => at.get_mut(key),
            })
            .ok_or_else(|| format!("no field `{path}`"))?
    };
    let to = match to.as_f64() {
        Some(x) if to.is_f64() && (slot.is_u64() || slot.is_i64()) => json!(x.round() as i64),
        _ => to,
    };
    Ok((std::mem::replace(slot, to), slot.clone()))
}

impl World {
    /// `{"tick", "hash", "resources": {...}, "tables": {"<table>": [rows]}, "entities": [{"id",
    /// "<component>": {...}}]}`. A filter's components may name tables.
    pub fn inspect(&self, filter: &Filter) -> Value {
        let wanted: Vec<usize> = if filter.components.is_empty() {
            (0..self.columns.len()).collect()
        } else {
            filter.components.iter().filter_map(|name| self.schema.index_of_name(name)).collect()
        };
        let mut resources = Map::new();
        let mut entities = Vec::new();
        for id in self.entities.iter() {
            if !filter.entities.is_empty() && !filter.entities.contains(&id) {
                continue;
            }
            let mut object = Map::new();
            for &index in &wanted {
                if let Some(value) = self.columns[index].get_json(id) {
                    object.insert(self.schema.components()[index].name.to_string(), value);
                }
            }
            if object.is_empty() {
                continue;
            }
            if id == EntityId::WORLD {
                resources = object;
            } else {
                object.insert("id".into(), json!(id.0));
                entities.push(Value::Object(object));
            }
        }
        // Definition tables (`table`) are the world's, like its resources.
        let mut tables = Map::new();
        if filter.entities.is_empty() || filter.entities.contains(&EntityId::WORLD) {
            for info in self.schema.tables() {
                if filter.components.is_empty() || filter.components.iter().any(|c| c == info.name) {
                    tables.insert(info.name.to_string(), self.table_json(info.name).unwrap_or(Value::Null));
                }
            }
        }
        json!({
            "tick": self.tick,
            "hash": self.state_hash(),
            "resources": resources,
            "tables": tables,
            "entities": entities,
        })
    }

    /// One component of one entity as JSON.
    pub fn get_json(&self, id: EntityId, component: &str) -> Result<Value, String> {
        let index = self.schema.index_of_name(component).ok_or_else(|| format!("no component `{component}`"))?;
        self.columns[index].get_json(id).ok_or_else(|| format!("entity {id} has no `{component}`"))
    }

    /// One component of one entity as JSON, by the component's index in the schema; `None` if the
    /// entity has none. For tools that read the same few components tick after tick (`integra
    /// trace`), so names are looked up once and absence costs no error message.
    pub fn json_at(&self, id: EntityId, index: usize) -> Option<Value> {
        self.columns.get(index)?.get_json(id)
    }

    /// Set one component of one entity from JSON. This is how tools and agents edit a world
    /// between ticks; inside a tick, only systems change it.
    pub fn set_json(&mut self, id: EntityId, component: &str, value: Value) -> Result<(), String> {
        if !self.contains(id) {
            return Err(format!("entity {id} is not alive"));
        }
        let index = self.schema.index_of_name(component).ok_or_else(|| format!("no component `{component}`"))?;
        self.columns[index].set_json(id, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_at_walks_objects_and_lists_and_keeps_integers_integers() {
        let mut v = json!({ "pos": { "y": 1.5 }, "attacks": [{ "range": 2 }, { "range": 3 }] });
        assert_eq!(set_at(&mut v, "pos.y", json!(5)).unwrap(), (json!(1.5), json!(5)));
        assert_eq!(set_at(&mut v, "attacks.1.range", json!(7.6)).unwrap(), (json!(3), json!(8)));
        assert_eq!(v["attacks"][1]["range"], json!(8));
        assert_eq!(v["pos"]["y"], json!(5));
        assert!(set_at(&mut v, "pos.z", json!(1)).is_err());
        assert!(set_at(&mut v, "attacks.2.range", json!(1)).is_err());
        set_at(&mut v, "", json!(null)).unwrap();
        assert_eq!(v, json!(null));
    }
}
