//! Worlds as JSON documents addressed by schema names.
//!
//! Documents preserve entity ids, tick and the id counter. Reading requires this build's exact
//! schema, component versions and complete component set; incompatible data is an error.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::column::Entities;
use crate::component::Schema;
use crate::id::EntityId;
use crate::world::World;

const FORMAT: u64 = 1;

impl World {
    /// The world as a portable document (see the module docs).
    pub fn to_document(&self) -> Value {
        let mut components = Map::new();
        for (info, column) in self.schema.components().iter().zip(&self.columns) {
            let values: Vec<Value> =
                column.rows().alive().map(|id| json!([id.0, column.get_json(id).unwrap_or(Value::Null)])).collect();
            components.insert(info.name.to_string(), json!({ "version": info.version, "values": values }));
        }
        json!({
            "format": FORMAT,
            "schema": format!("{:016x}", self.schema.fingerprint()),
            "partition": self.partition,
            "tick": self.tick,
            "next_sequence": self.next_sequence,
            "entities": self.entities.iter().map(|e| e.0).collect::<Vec<_>>(),
            "components": components,
        })
    }

    /// Read a document written by this schema. Incompatible or malformed data is an error.
    pub fn from_document(schema: Arc<Schema>, document: &Value) -> Result<World, String> {
        Self::from_document_text(schema, &serde_json::to_vec(document).map_err(|e| e.to_string())?)
    }

    /// [`World::to_document`] as JSON text, written straight from the columns: what storage
    /// keeps (and [`World::from_document_text`] reads back), without building the document's
    /// tree first. Reads back as the same document (each value's fields in declaration order).
    pub fn to_document_text(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.entity_count() * 64);
        out.extend_from_slice(b"{\"components\":{");
        let mut components: Vec<usize> = (0..self.columns.len()).collect();
        components.sort_by_key(|&i| self.schema.components()[i].name);
        for (k, &i) in components.iter().enumerate() {
            let info = &self.schema.components()[i];
            if k > 0 {
                out.push(b',');
            }
            serde_json::to_writer(&mut out, info.name).expect("a name serialises");
            out.extend_from_slice(b":{\"values\":");
            self.columns[i].write_json(&mut out);
            out.extend_from_slice(format!(",\"version\":{}}}", info.version).as_bytes());
        }
        out.extend_from_slice(b"},\"entities\":[");
        for (k, id) in self.entities.iter().enumerate() {
            if k > 0 {
                out.push(b',');
            }
            out.extend_from_slice(id.0.to_string().as_bytes());
        }
        out.extend_from_slice(
            format!(
                "],\"format\":{FORMAT},\"next_sequence\":{},\"partition\":{},\"schema\":\"{:016x}\",\"tick\":{}}}",
                self.next_sequence,
                self.partition,
                self.schema.fingerprint(),
                self.tick
            )
            .as_bytes(),
        );
        out
    }

    /// Read JSON text directly into this schema's component columns.
    pub fn from_document_text(schema: Arc<Schema>, text: &[u8]) -> Result<World, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Head<'a> {
            format: u64,
            schema: String,
            partition: u64,
            tick: u64,
            next_sequence: u64,
            entities: Vec<u64>,
            #[serde(borrow)]
            components: BTreeMap<String, Entry<'a>>,
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Entry<'a> {
            version: u32,
            #[serde(borrow)]
            values: &'a serde_json::value::RawValue,
        }
        let head: Head<'_> = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        if head.format != FORMAT {
            return Err(format!("document format {}, this build reads {FORMAT}", head.format));
        }
        let ours = format!("{:016x}", schema.fingerprint());
        if head.schema != ours {
            return Err(format!("document schema {}, this build reads {ours}", head.schema));
        }
        if head.components.len() != schema.components().len() {
            return Err("document components do not match this schema".into());
        }
        let partition = u16::try_from(head.partition).map_err(|_| "`partition` is out of range")?;
        let entities: Vec<EntityId> = head.entities.into_iter().map(EntityId).collect();
        if !entities.is_sorted_by(|a, b| a < b) {
            return Err("entity ids are not strictly increasing".into());
        }
        if entities.first() != Some(&EntityId::WORLD) {
            return Err("the world entity is missing".into());
        }
        if entities.contains(&EntityId::NONE) {
            return Err("an entity id is out of range".into());
        }
        let mut world = World::new(schema.clone());
        world.partition = partition;
        world.tick = head.tick;
        world.next_sequence = head.next_sequence;
        world.entities = Entities::from_sorted(entities);
        for (index, info) in schema.components().iter().enumerate() {
            let entry = head.components.get(info.name).ok_or_else(|| format!("missing component `{}`", info.name))?;
            if entry.version != info.version {
                return Err(format!("`{}` version {}, this build reads {}", info.name, entry.version, info.version));
            }
            world.columns[index].read_json(entry.values.get(), &world.entities)?;
        }
        Ok(world)
    }
}
