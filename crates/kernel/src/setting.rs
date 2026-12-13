//! Settings: the numbers and lists a world plays by that a game reads from its data (a contract's
//! caps, a reward table, a trade's timings), held by the world as content rather than by the
//! process ([`Setting`]).
//!
//! A game reads such a file once per process, and a world given nothing else plays by that: the
//! build's ([`Setting::build`]). But a number in a process is the same for every world in it,
//! and a world's hash says nothing of it: a fork cannot be retuned alone, a replay cannot tell
//! which numbers it ran by, and a file edited while a server runs reaches nothing. So each kind of
//! setting is a table of its world ([`crate::table`]): one content node, the setting as JSON (any
//! serde type: lists, names, nested sections, no plain-data split), read every tick through the
//! decoded tables ([`World::setting`]: a resource lookup and an `Arc` clone), and changed between
//! ticks or inside one as any table is ([`World::set_setting`], `World::set_table_json`, a dev
//! tool, `--set table/<name>/…`): a new node, a new root, the same on a server, its clients and in
//! a replay, covered by the world's hash, carried by a fork.
//!
//! A world's tables are made, the first time any is set, with every setting the build's, so a
//! world holds its settings from its first tick on; one that holds no tables at all (a bare test
//! world) reads the build's. Each setting names the data file the build's is read from
//! ([`Setting::FILE`]), so what follows a game's data while it runs reloads it in every world
//! like any file ([`SettingFile`], `Rules::setting_files`).

use std::any::TypeId;
use std::sync::Arc;

use integra_math::hash::Fnv64;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::content::{self, ContentHash, Node};
use crate::table::{Erased, TableInfo};
use crate::world::World;

/// A kind of setting (see the module docs): what a world plays by, held as a table of its own.
pub trait Setting: Serialize + DeserializeOwned + Clone + Send + Sync + 'static {
    /// Its table's name, unique in the schema (`game.Fairness`).
    const NAME: &'static str;
    /// Its layout's version: bump it when what its JSON means changes, as a component's.
    const VERSION: u32 = 1;
    /// The data file the build's is read from, relative to the game's data root.
    const FILE: &'static str;
    /// One read from its file's text, checked.
    fn parse(text: &str) -> Result<Self, String>;
    /// The build's: what a world plays by until it is given another (read once per process, from
    /// [`Setting::FILE`]).
    fn build() -> &'static Self;
}

/// A setting's file, as a feature registers it (`Rules::setting`), for what reloads a game's data
/// in a running world (its live data) or gives a restored one the build's.
#[derive(Clone, Copy)]
pub struct SettingFile {
    /// The setting's table name.
    pub name: &'static str,
    /// Its file, relative to the game's data root.
    pub file: &'static str,
    /// Whether this text of its file parses (why not), changing nothing.
    pub check: fn(&str) -> Result<(), String>,
    /// Make a world's setting what this text of its file says: whether that changed it.
    pub apply: fn(&mut World, &str) -> Result<bool, String>,
    /// Make a world's setting the build's: whether that changed it.
    pub rebuild: fn(&mut World) -> bool,
}

impl SettingFile {
    pub(crate) fn of<T: Setting + PartialEq>() -> SettingFile {
        fn set<T: Setting + PartialEq>(world: &mut World, setting: &T) -> bool {
            let changed = *world.setting::<T>() != *setting;
            if changed {
                world.set_setting(setting);
            }
            changed
        }
        SettingFile {
            name: T::NAME,
            file: T::FILE,
            check: |text| T::parse(text).map(|_| ()).map_err(|e| format!("{}: {e}", T::FILE)),
            apply: |world, text| Ok(set(world, &T::parse(text).map_err(|e| format!("{}: {e}", T::FILE))?)),
            rebuild: |world| set(world, T::build()),
        }
    }
}

impl TableInfo {
    pub(crate) fn setting<T: Setting>() -> TableInfo {
        TableInfo {
            name: T::NAME,
            version: T::VERSION,
            size: 0,
            keyed: false,
            setting: true,
            type_id: TypeId::of::<T>(),
            zero_json: || serde_json::to_value(T::build()).unwrap_or(Value::Null),
            empty: || put(T::build()),
            decode: |hash| content::decoded(hash, read::<T>).map(|setting| setting as Erased),
            to_json: |setting| match setting.downcast_ref::<T>() {
                Some(setting) => serde_json::to_value(setting).unwrap_or(Value::Null),
                None => Value::Null,
            },
            from_json: |value, _| {
                let setting: T = serde_json::from_value(value).map_err(|e| format!("{}: {e}", T::NAME))?;
                Ok(put(&setting))
            },
            definitions: None,
        }
    }
}

/// The tag a setting's node starts with: its name and version, so a node is read only as the
/// setting it holds.
fn tag<T: Setting>() -> u64 {
    let mut h = Fnv64::new();
    h.write(b"setting ");
    h.write(T::NAME.as_bytes());
    h.write(&T::VERSION.to_le_bytes());
    h.finish()
}

/// Keep `setting` as a node; its name.
fn put<T: Setting>(setting: &T) -> ContentHash {
    let mut bytes = tag::<T>().to_le_bytes().to_vec();
    serde_json::to_writer(&mut bytes, setting).expect("a setting serialises");
    content::put(&[], bytes)
}

/// The setting a node holds, if it is one of `T`.
fn read<T: Setting>(node: &Node) -> Option<T> {
    let (head, json) = node.bytes.split_at_checked(8)?;
    if !node.children.is_empty() || u64::from_le_bytes(head.try_into().ok()?) != tag::<T>() {
        return None;
    }
    serde_json::from_slice(json).ok()
}

impl World {
    /// The world's setting `T` (the build's until it was given another). Panics if `T` is not a
    /// setting of this world's schema.
    pub fn setting<T: Setting>(&self) -> Arc<T> {
        let index = self.schema.table_index_of(TypeId::of::<T>(), T::NAME);
        match self.table_set() {
            Some(set) => set.tables[index].clone().downcast::<T>().expect("a setting decodes to itself"),
            None => Arc::new(T::build().clone()),
        }
    }

    /// Make `setting` the world's `T`: a new node, and the world pointed at a new root.
    pub fn set_setting<T: Setting>(&mut self, setting: &T) {
        let index = self.schema.table_index_of(TypeId::of::<T>(), T::NAME);
        self.set_table_node(index, put(setting));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use serde::{Deserialize, Serialize};

    use super::*;
    use crate::component::Schema;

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

    #[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable, Serialize, Deserialize)]
    #[repr(C)]
    struct Row {
        n: u32,
    }

    impl crate::Component for Row {
        const NAME: &'static str = "test.Row";
    }

    fn world() -> World {
        World::new(Arc::new(Schema::builder().table::<Row>().setting::<Prices>().build()))
    }

    #[test]
    fn a_world_plays_by_the_build_s_until_it_is_given_its_own_and_its_hash_says_which() {
        let mut world = world();
        assert_eq!(*world.setting::<Prices>(), *Prices::build(), "no tables yet: the build's");
        world.set_table(&[Row { n: 1 }]);
        let first = world.tables_root();
        assert_eq!(*world.setting::<Prices>(), *Prices::build(), "its tables made with the build's");
        let mut fork = world.clone();
        fork.set_setting(&Prices { coins: 9, names: vec!["rice".into(), "tea".into()] });
        assert_eq!(fork.setting::<Prices>().coins, 9);
        assert_eq!(world.setting::<Prices>().coins, 5, "a fork retuned alone");
        assert_ne!(fork.tables_root(), first, "the hash says which");
        assert_eq!(fork.table::<Row>().to_vec(), vec![Row { n: 1 }], "the other tables as they were");
        assert_eq!(fork.table_json("test.Prices").unwrap()["names"][1], "tea");
        fork.set_table_json("test.Prices", serde_json::json!({ "coins": 5, "names": ["rice"] })).unwrap();
        assert_eq!(fork.tables_root(), first, "the same setting is the same node");
        assert!(fork.set_table_json("test.Prices", serde_json::json!({ "coins": "many" })).is_err());
        let file = SettingFile::of::<Prices>();
        assert_eq!((file.apply)(&mut fork, r#"{"coins": 7, "names": []}"#), Ok(true), "its file reloaded");
        assert_eq!((file.apply)(&mut fork, r#"{"coins": 7, "names": []}"#), Ok(false), "unchanged");
        assert!((file.apply)(&mut fork, "{").unwrap_err().starts_with("prices.json"));
        assert!((file.check)("{").is_err() && (file.check)(r#"{"coins": 1, "names": []}"#).is_ok());
        assert_eq!(fork.setting::<Prices>().coins, 7, "a file that does not parse changes nothing");
        assert!((file.rebuild)(&mut fork) && fork.tables_root() == first, "the build's again");
    }
}
