//! World edits from text.

use integra_kernel::{EntityId, World, set_at};
use serde_json::Value;

/// Apply `ENTITY/COMPONENT[:FIELD.PATH]=JSON` to a world, e.g. `world/game.Tuning:gravity=12`
/// or `14/game.Body:pos.y=5`, or `table/TABLE/ROW[:FIELD.PATH]=JSON` to a row of one of its
/// definition tables (`integra_kernel::table`): a dense table's row by index, e.g.
/// `table/reactions.Rule/12:radius=3`, a keyed table's definition by key, e.g.
/// `table/game.Skill/kunai:cooldown_ticks=30`, a setting's field by name, e.g. `table/game.Prices/coins=3`.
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
        let setting = world.schema().tables().iter().any(|t| t.name == table && t.setting);
        let rows = match rows {
            // Only the one row: the rest stay as they are. A setting is one document, given whole.
            Value::Object(mut all) if !setting => Value::Object(all.remove_entry(row).into_iter().collect()),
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, LazyLock};

    use integra_kernel::{Schema, Setting};
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Prices {
        coins: u32,
        names: Vec<String>,
    }

    impl Setting for Prices {
        const NAME: &'static str = "test.Prices";
        const FILE: &'static str = "prices.json";
        fn parse(text: &str) -> Result<Prices, String> {
            serde_json::from_str(text).map_err(|e| e.to_string())
        }
        fn build() -> &'static Prices {
            static BUILD: LazyLock<Prices> = LazyLock::new(|| Prices { coins: 5, names: vec!["rice".into()] });
            &BUILD
        }
    }

    #[test]
    fn a_settings_field_is_set_and_its_others_stay() {
        let mut world = World::new(Arc::new(Schema::builder().setting::<Prices>().build()));
        world.set_setting(Prices::build());
        apply_set(&mut world, "table/test.Prices/coins=9").expect("set");
        assert_eq!(*world.setting::<Prices>(), Prices { coins: 9, names: vec!["rice".into()] });
        apply_set(&mut world, "table/test.Prices/names:0=\"tea\"").expect("set");
        assert_eq!(*world.setting::<Prices>(), Prices { coins: 9, names: vec!["tea".into()] });
    }
}
