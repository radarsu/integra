//! World edits from text.

use integra_kernel::{EntityId, World, set_at};
use serde_json::Value;

/// Apply `ENTITY/COMPONENT[:FIELD.PATH]=JSON` to a world, e.g. `world/game.Tuning:gravity=12`
/// or `14/game.Body:pos.y=5`, or `table/TABLE/ROW[:FIELD.PATH]=JSON` to a row of one of its
/// definition tables (`integra_kernel::table`): a dense table's row by index, e.g.
/// `table/reactions.Rule/12:radius=3`, a keyed table's definition by key, e.g.
/// `table/game.Skill/kunai:cooldown_ticks=30`.
/// Without a field path the whole component (or row) is replaced; a key into a list is its index
/// (`table/game.MonsterKind/oni:attacks.1.max_range=9`), and a number set where an integer was is
/// rounded (`integra_kernel::set_at`).
pub fn apply_set(world: &mut World, edit: &str) -> Result<(), String> {
    let (target, value) = edit.split_once('=').ok_or_else(|| format!("`{edit}`: expected TARGET=JSON"))?;
    let value: Value = serde_json::from_str(value).map_err(|e| format!("`{edit}`: value is not JSON: {e}"))?;
    set_value(world, target, value)
}

/// Set `ENTITY/COMPONENT[:FIELD.PATH]` or `table/TABLE/ROW[:FIELD.PATH]` to a JSON value.
pub fn set_value(world: &mut World, target: &str, value: Value) -> Result<(), String> {
    let (entity, rest) = target.split_once('/').ok_or_else(|| format!("`{target}`: expected ENTITY/COMPONENT"))?;
    let (name, path) = match rest.split_once(':') {
        Some((name, path)) => (name, Some(path)),
        None => (rest, None),
    };
    if entity == "table" {
        // A retuned definition is a new table node the world is pointed at.
        let (table, row) = name.split_once('/').ok_or_else(|| format!("`{target}`: expected table/TABLE/ROW"))?;
        let mut rows = world.table_json(table)?;
        let slot = match &mut rows {
            Value::Array(rows) => {
                let index: usize = row.parse().map_err(|_| format!("`{row}` is not a row index"))?;
                rows.get_mut(index)
            }
            Value::Object(rows) => rows.get_mut(row),
            _ => None,
        };
        let slot = slot.ok_or_else(|| format!("`{table}` has no row `{row}`"))?;
        set_at(slot, path.unwrap_or_default(), value).map_err(|e| format!("`{table}`: {e}"))?;
        let rows = match rows {
            // Only the one row: the rest stay as they are.
            Value::Object(mut all) => Value::Object(all.remove_entry(row).into_iter().collect()),
            rows => rows,
        };
        return world.set_table_json(table, rows);
    }
    let entity = match entity {
        "world" => EntityId::WORLD,
        id => EntityId(id.parse().map_err(|_| format!("`{id}` is not an entity id, `world` or `table`"))?),
    };
    let mut whole = world.get_json(entity, name)?;
    set_at(&mut whole, path.unwrap_or_default(), value).map_err(|e| format!("`{name}`: {e}"))?;
    world.set_json(entity, name, whole)
}
