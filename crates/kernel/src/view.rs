//! Who may be sent a component: each one's view policy, declared where it is registered.
//!
//! A server never sends a client the whole world (`docs/architecture/trust.md`): a game's view
//! hides some entities whole and **redacts** others, keeping of them only what anyone may know.
//! What survives a redaction is not a list a game keeps beside its components, which a new one
//! would slip past: every component says it itself, as the [`View`] it is registered with
//! ([`SchemaBuilder::component`], [`Rules::component`]), so one with none does not compile. A
//! redacted entity keeps its [`View::Always`] components and nothing else; a [`View::Never`]
//! component is sent to nobody.
//!
//! **Some state is only ever its owner's** ([`View::Owner`]): a player's purse, what is kept at
//! their house, whom they hunt. Such a component is registered with the relation that names its
//! owner ([`Ownership`]): the entity is the viewer's own ([`Ownership::SELF`]), or stands in some
//! other relation to the viewer the game names (`Ownership("house")`: the viewer's home;
//! `Ownership("tracked")`: whom the viewer tracks). For each viewer, the game says which entity
//! each relation names ([`Owners`]); a row of an owner-only component is sent to a viewer only
//! when its entity is the one the component's relation names for that viewer (and, like
//! [`View::InSight`], only while that entity is not redacted). No list beside the components says
//! which are owner-only, so one cannot be left out of it.
//!
//! **Some rows are shown otherwise than they are** ([`Rewrites`]): a component a viewer may be
//! sent only part of (a rival's hand with what they have not played blanked, a pursuer's memory
//! without whom it pursues) is sent with that part changed, or not at all, to that viewer alone.
//!
//! The kernel only applies the policy: which entities a viewer may not see in full, what each
//! relation names for it and which rows it is shown otherwise are the game's to decide (sight,
//! sides, teams, homes), and it hands them to a [`Redaction`], an [`Owners`] and a [`Rewrites`],
//! which answer the [`SnapshotFilter`] questions for them (what a row keeps, whether a column is
//! unchanged, what the answer depends on) and make a world the same view ([`World::redact`],
//! [`World::keep_owned`], [`World::rewrite`]), so the view sent and the view as a world are made
//! of one object each and cannot drift apart.
//!
//! [`SchemaBuilder::component`]: crate::SchemaBuilder::component
//! [`Rules::component`]: crate::Rules::component
//! [`SnapshotFilter`]: crate::SnapshotFilter

use std::any::TypeId;
use std::sync::Arc;

use crate::component::{Component, ComponentInfo};
use crate::id::EntityId;
use crate::world::World;

/// To whom a component of an entity is sent.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum View {
    /// To everyone the entity is sent to, redacted or not: the environment, what a scoreboard
    /// shows, the definitions and rules everyone plays by.
    Always,
    /// Only while its entity is in full view: dropped from an entity a viewer's view redacts.
    InSight,
    /// Only to the viewer the relation names the entity for ([`Owners`]), and only while it is in
    /// full view: a purse to its own player, a house's chest to its resident.
    Owner(Ownership),
    /// To nobody: server-only state no client reads.
    Never,
}

/// The relation an owner-only component's entity stands in to the one viewer sent it
/// ([`View::Owner`]): a name the game gives it, and for each viewer the entity it names
/// ([`Owners`]).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Ownership(pub &'static str);

impl Ownership {
    /// The entity is the viewer's own (the one it plays: `Game::actor_entity`).
    pub const SELF: Ownership = Ownership("self");
}

impl View {
    pub fn name(self) -> &'static str {
        match self {
            View::Always => "always",
            View::InSight => "in_sight",
            View::Owner(_) => "owner",
            View::Never => "never",
        }
    }

    /// The relation naming its owner, if it is owner-only.
    pub fn ownership(self) -> Option<Ownership> {
        match self {
            View::Owner(ownership) => Some(ownership),
            _ => None,
        }
    }
}

/// What each relation names for one viewer ([`View::Owner`]): of each owner-only component, only
/// the row of that entity is sent to it. A relation naming nothing (the viewer has no home, tracks
/// nobody) sends none.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Owners {
    names: Vec<(Ownership, EntityId)>,
}

impl Owners {
    /// `relation` names `entity` for this viewer (none: [`EntityId::NONE`]).
    pub fn with(mut self, relation: Ownership, entity: EntityId) -> Owners {
        self.names.retain(|(r, _)| *r != relation || crate::fault!("kernel.owners_rebind_keeps_old_entity"));
        if entity != EntityId::NONE {
            self.names.push((relation, entity));
        }
        self
    }

    /// The entity `relation` names for this viewer, if any.
    pub fn of(&self, relation: Ownership) -> Option<EntityId> {
        self.names.iter().find(|(r, _)| *r == relation).map(|(_, e)| *e)
    }

    /// Whether entity `id`'s row of `info`'s column may go to this viewer, as far as ownership
    /// goes: always, unless the component is owner-only and `id` is not what its relation names.
    pub fn keeps(&self, info: &ComponentInfo, id: EntityId) -> bool {
        info.view.ownership().is_none_or(|relation| self.of(relation) == Some(id))
    }

    /// Whether every row of `info`'s column is sent whole as far as ownership goes (see
    /// `SnapshotFilter::unchanged_column`): not for an owner-only one, which keeps one row at most.
    pub fn unchanged_column(&self, info: &ComponentInfo) -> bool {
        info.view.ownership().is_none()
    }

    /// What [`Owners::keeps`] reads for `info`'s column besides the row, for
    /// `SnapshotFilter::component_key`: the entity its relation names, where it is owner-only.
    pub fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
        if let Some(relation) = info.view.ownership() {
            key.extend_from_slice(&self.of(relation).unwrap_or(EntityId::NONE).0.to_le_bytes());
        }
    }
}

/// The entities one view redacts, ascending: of each, only what is [`View::Always`] is sent.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Redaction {
    ids: Vec<EntityId>,
}

impl Redaction {
    /// The redaction of `ids` (any order, duplicates allowed).
    pub fn of(ids: impl IntoIterator<Item = EntityId>) -> Redaction {
        let mut ids: Vec<EntityId> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.dedup();
        Redaction { ids }
    }

    /// The entities redacted, ascending.
    pub fn ids(&self) -> &[EntityId] {
        &self.ids
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.ids.binary_search(&id).is_ok()
    }

    /// Whether entity `id`'s row of `info`'s column is sent at all.
    pub fn keeps(&self, info: &ComponentInfo, id: EntityId) -> bool {
        match info.view {
            View::Always => true,
            View::InSight | View::Owner(_) => !self.contains(id),
            View::Never => false,
        }
    }

    /// Whether every row of `info`'s column that is sent is sent whole (see
    /// `SnapshotFilter::unchanged_column`), as far as the redaction goes.
    pub fn unchanged_column(&self, info: &ComponentInfo) -> bool {
        match info.view {
            View::Always => true,
            View::InSight | View::Owner(_) => self.ids.is_empty(),
            View::Never => false,
        }
    }

    /// What [`Redaction::keeps`] reads for `info`'s column besides the row, for
    /// `SnapshotFilter::component_key`: the redacted ids where the policy depends on them, count
    /// first, so a game may write more after it.
    pub fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
        if matches!(info.view, View::InSight | View::Owner(_)) && !crate::fault!("kernel.redaction_key_omits_ids") {
            key.extend_from_slice(&(self.ids.len() as u32).to_le_bytes());
            for id in &self.ids {
                key.extend_from_slice(&id.0.to_le_bytes());
            }
        }
    }
}

/// The rows one view shows otherwise than they are: of a component, an entity's row shown as
/// another value ([`Rewrites::show`]), withheld ([`Rewrites::withhold`]: every row of it,
/// [`Rewrites::withhold_all`]), or as it is whatever the rewrites under say ([`Rewrites::keep`]).
/// A rewrite never adds a row: of an entity without the component there is nothing to show.
///
/// **In layers** ([`Rewrites::over`]): what a group of viewers is shown alike is one layer, made
/// once and shared, and each viewer's own lies over it, so a viewer's rewrites cost only what is
/// theirs alone. A row is shown as the top-most layer that says anything of it says; within a
/// layer, what it says of a row before what it says of the whole column.
///
/// **One object, every question.** The same lookup answers what a [`SnapshotFilter`] asks of a
/// column (a row's bytes for this viewer, [`Rewrites::component`]; whether the column is sent
/// whole, [`Rewrites::unchanged_column`]; what the answer depends on, for a view cache,
/// [`Rewrites::component_key`]) and rewrites a world as that view shows it ([`World::rewrite`]),
/// so the bytes a server sends and the world a game's `view` makes are the same view.
///
/// [`SnapshotFilter`]: crate::SnapshotFilter
#[derive(Clone, Default, Debug)]
pub struct Rewrites {
    /// The layers under this one, asked of a row this one says nothing of.
    under: Option<Arc<Rewrites>>,
    /// What this layer says, of each component it says anything of (in the order first said).
    columns: Vec<Rewritten>,
}

/// What one layer of [`Rewrites`] says of one component's rows.
#[derive(Clone, Debug)]
struct Rewritten {
    /// The component's type: one integer comparison instead of a string comparison per lookup.
    type_id: TypeId,
    /// The component's size: of each value in `values`.
    size: usize,
    /// Every row the layer says nothing of is withheld ([`Rewrites::withhold_all`]).
    all: bool,
    /// What it says of each row, ascending by entity.
    rows: Vec<(EntityId, Row)>,
    /// The values rows are shown as, `size` bytes each ([`Row::Shown`] says where each starts).
    values: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// As the value at this offset of [`Rewritten::values`].
    Shown(u32),
    Withheld,
    /// As it is.
    AsIs,
}

/// What [`Rewrites`] say of one row.
enum Said<'a> {
    Shown(&'a [u8]),
    Withheld,
    AsIs,
}

impl Rewritten {
    fn said(&self, id: EntityId) -> Option<Said<'_>> {
        match self.rows.binary_search_by_key(&id, |&(e, _)| e) {
            Ok(at) => Some(match self.rows[at].1 {
                Row::Shown(from) => Said::Shown(&self.values[from as usize..from as usize + self.size]),
                Row::Withheld => Said::Withheld,
                Row::AsIs => Said::AsIs,
            }),
            Err(_) => self.all.then_some(Said::Withheld),
        }
    }

    fn set(&mut self, id: EntityId, row: Row) {
        match self.rows.binary_search_by_key(&id, |&(e, _)| e) {
            Ok(at) => self.rows[at].1 = row,
            Err(at) => self.rows.insert(at, (id, row)),
        }
    }
}

impl Rewrites {
    /// Rewrites lying over `under`: a row these say nothing of is shown as `under` shows it.
    pub fn over(under: Arc<Rewrites>) -> Rewrites {
        Rewrites { under: Some(under), columns: Vec::new() }
    }

    /// Show entity `id`'s `C` as `value` (if it has one).
    pub fn show<C: Component>(&mut self, id: EntityId, value: C) {
        let column = self.column::<C>();
        let bytes = bytemuck::bytes_of(&value);
        if let Ok(at) = column.rows.binary_search_by_key(&id, |&(e, _)| e)
            && let Row::Shown(from) = column.rows[at].1
        {
            column.values[from as usize..from as usize + bytes.len()].copy_from_slice(bytes);
            return;
        }
        let from = u32::try_from(column.values.len()).expect("rewrites fit in 4 GiB");
        column.values.extend_from_slice(bytes);
        column.set(id, Row::Shown(from));
    }

    /// Send none of entity `id`'s `C`.
    pub fn withhold<C: Component>(&mut self, id: EntityId) {
        self.column::<C>().set(id, Row::Withheld);
    }

    /// Send no row of `C` but those this layer says otherwise of.
    pub fn withhold_all<C: Component>(&mut self) {
        self.column::<C>().all = true;
    }

    /// Send entity `id`'s `C` as it is, whatever the rewrites under these say of it.
    pub fn keep<C: Component>(&mut self, id: EntityId) {
        self.column::<C>().set(id, Row::AsIs);
    }

    /// How these rewrites show entity `id`'s `C`, if otherwise than it is: `Some(Some(value))`
    /// shown as `value`, `Some(None)` withheld, `None` as it is.
    pub fn shown<C: Component>(&self, id: EntityId) -> Option<Option<C>> {
        match self.said(TypeId::of::<C>(), id)? {
            Said::Shown(bytes) => Some(Some(bytemuck::pod_read_unaligned(bytes))),
            Said::Withheld => Some(None),
            Said::AsIs => None,
        }
    }

    /// Entity `id`'s row of `info`'s column as these rewrites show it, its bytes as they are
    /// `bytes`: those, other bytes, or none (withheld). For `SnapshotFilter::component`.
    pub fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
        match self.said(info.type_id, id) {
            None | Some(Said::AsIs) => Some(bytes),
            Some(Said::Withheld) => None,
            Some(Said::Shown(value)) => Some(value),
        }
    }

    /// Whether every row of `info`'s column is shown as it is, as far as these rewrites go (see
    /// `SnapshotFilter::unchanged_column`): no layer says anything of it.
    pub fn unchanged_column(&self, info: &ComponentInfo) -> bool {
        self.layers().all(|layer| layer.rewritten(info.type_id).is_none())
    }

    /// What [`Rewrites::component`] reads for `info`'s column besides the row, for
    /// `SnapshotFilter::component_key`: what each layer that says anything of it says, top first.
    pub fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
        for column in self.layers().filter_map(|layer| layer.rewritten(info.type_id)) {
            key.push(if crate::fault!("kernel.rewrite_key_omits_withhold_all") { 0 } else { column.all as u8 });
            key.extend_from_slice(&(column.rows.len() as u32).to_le_bytes());
            for &(id, row) in &column.rows {
                key.extend_from_slice(&id.0.to_le_bytes());
                match row {
                    Row::Shown(from) => {
                        key.push(0);
                        key.extend_from_slice(&column.values[from as usize..from as usize + column.size]);
                    }
                    Row::Withheld => key.push(1),
                    Row::AsIs => key.push(2),
                }
            }
        }
    }

    /// This layer, then each under it.
    fn layers(&self) -> impl Iterator<Item = &Rewrites> {
        std::iter::successors(Some(self), |layer| layer.under.as_deref())
    }

    fn rewritten(&self, type_id: TypeId) -> Option<&Rewritten> {
        self.columns.iter().find(|column| column.type_id == type_id)
    }

    /// What the top-most layer that says anything of entity `id`'s row of the component says of it.
    fn said(&self, type_id: TypeId, id: EntityId) -> Option<Said<'_>> {
        self.layers().find_map(|layer| layer.rewritten(type_id)?.said(id))
    }

    fn column<C: Component>(&mut self) -> &mut Rewritten {
        let type_id = TypeId::of::<C>();
        let at = match self.columns.iter().position(|column| column.type_id == type_id) {
            Some(at) => at,
            None => {
                let size = size_of::<C>();
                self.columns.push(Rewritten { type_id, size, all: false, rows: Vec::new(), values: Vec::new() });
                self.columns.len() - 1
            }
        };
        &mut self.columns[at]
    }
}

impl World {
    /// Show every row as `rewrites` show it ([`Rewrites::component`]): what a view made with them
    /// is sent of the world.
    pub fn rewrite(&mut self, rewrites: &Rewrites) {
        let schema = self.schema().clone();
        let (mut ids, mut values) = (Vec::new(), Vec::new());
        for (info, column) in schema.components().iter().zip(&mut self.columns) {
            if rewrites.unchanged_column(info) {
                continue;
            }
            ids.clear();
            values.clear();
            let (rows, bytes) = (column.rows(), column.bytes());
            for (row, &id) in rows.ids.iter().enumerate() {
                if rows.is_gone(row) {
                    continue;
                }
                if let Some(value) = rewrites.component(info, id, &bytes[row * info.size..(row + 1) * info.size]) {
                    ids.extend_from_slice(&id.0.to_le_bytes());
                    values.extend_from_slice(value);
                }
            }
            column.update(&ids, &values);
        }
    }

    /// Take from `id` every component that is not [`View::Always`]: what a view that redacts it
    /// is sent of it ([`Redaction`]).
    pub fn redact(&mut self, id: EntityId) {
        let schema = self.schema().clone();
        for (info, column) in schema.components().iter().zip(&mut self.columns) {
            if info.view != View::Always {
                column.remove_entity(id);
            }
        }
    }

    /// Take off every owner-only component ([`View::Owner`]) every row but the one its relation
    /// names in `owners`: what a viewer with those owners is sent of them.
    pub fn keep_owned(&mut self, owners: &Owners) {
        let schema = self.schema().clone();
        for (info, column) in schema.components().iter().zip(&mut self.columns) {
            let Some(relation) = info.view.ownership() else { continue };
            let owner = owners.of(relation);
            let ids: Vec<EntityId> = column.rows().alive().filter(|id| Some(*id) != owner).collect();
            column.remove_entities(if crate::fault!("kernel.owned_leaks") { &ids[ids.len().min(1)..] } else { &ids });
        }
    }

    /// Take every [`View::Never`] component off every entity: what no view is sent.
    pub fn remove_unsent(&mut self) {
        let schema = self.schema().clone();
        for (info, column) in schema.components().iter().zip(&mut self.columns) {
            if info.view == View::Never {
                let ids: Vec<EntityId> = column.rows().alive().collect();
                column.remove_entities(&ids);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bytemuck::{Pod, Zeroable};
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;

    use super::*;
    use crate::{Component, Schema, SnapshotFilter, ViewCache};

    #[derive(Clone, Copy, Default, Pod, Zeroable, Serialize, Deserialize, PartialEq, Debug)]
    #[repr(C)]
    struct Score(u32);
    impl Component for Score {
        const NAME: &'static str = "test.Score";
    }

    #[derive(Clone, Copy, Default, Pod, Zeroable, Serialize, Deserialize, PartialEq, Debug)]
    #[repr(C)]
    struct Pos(f32);
    impl Component for Pos {
        const NAME: &'static str = "test.Pos";
    }

    #[derive(Clone, Copy, Default, Pod, Zeroable, Serialize, Deserialize, PartialEq, Debug)]
    #[repr(C)]
    struct Plan(u32);
    impl Component for Plan {
        const NAME: &'static str = "test.Plan";
    }

    struct Redacting(Redaction);

    impl SnapshotFilter for Redacting {
        fn entity(&self, _: EntityId) -> bool {
            true
        }
        fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
            self.0.keeps(info, id).then_some(bytes)
        }
        fn unchanged_column(&self, info: &ComponentInfo) -> bool {
            self.0.unchanged_column(info)
        }
        fn hidden(&self) -> Option<&[EntityId]> {
            Some(&[])
        }
        fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
            self.0.component_key(info, key);
        }
    }

    fn world() -> (World, EntityId, EntityId) {
        let schema = Schema::builder()
            .component::<Score>(View::Always)
            .component::<Pos>(View::InSight)
            .component::<Plan>(View::Never)
            .build();
        let mut world = World::new(Arc::new(schema));
        let (a, b) = (world.spawn(), world.spawn());
        for (e, n) in [(a, 1), (b, 2)] {
            world.insert(e, Score(n));
            world.insert(e, Pos(n as f32));
            world.insert(e, Plan(n));
        }
        (world, a, b)
    }

    #[test]
    fn a_redacted_entity_keeps_only_what_is_always_sent() {
        let (world, a, b) = world();
        let redaction = Redaction::of([b]);
        let mut expected = world.clone();
        expected.redact(b);
        expected.remove_unsent();
        assert_eq!(expected.get::<Plan>(a), None);
        assert_eq!(expected.get::<Score>(b), Some(&Score(2)));
        assert_eq!(expected.get::<Pos>(b), None);
        assert_eq!(expected.get::<Pos>(a), Some(&Pos(1.0)));
        assert_eq!(world.filtered_snapshot(&Redacting(redaction.clone())), expected.snapshot());
        // Through a cache, a redaction that changes changes the bytes.
        let mut cache = ViewCache::default();
        assert_eq!(world.cached_snapshot(&Redacting(redaction), &mut cache), expected.snapshot());
        let mut neither = world.clone();
        for e in [a, b] {
            neither.remove::<Plan>(e);
        }
        assert_eq!(world.cached_snapshot(&Redacting(Redaction::default()), &mut cache), neither.snapshot());
    }

    /// A view cut through what another filter kept (`World::shared_snapshot`) is the view cut
    /// alone, whether the other filter is like it, redacts someone else, or was brought up to a
    /// world that has changed since; and what it borrowed it does not keep past a change.
    #[test]
    fn a_view_through_a_shared_cache_is_the_view() {
        let (mut world, a, b) = world();
        let columns = world.schema().components().len();
        let fresh =
            |world: &World, of: &[EntityId]| world.filtered_snapshot(&Redacting(Redaction::of(of.iter().copied())));
        let through = |world: &World, of: &[EntityId], shared: &ViewCache, cache: &mut ViewCache| {
            world.shared_snapshot(&Redacting(Redaction::of(of.iter().copied())), Some(shared), cache)
        };
        let mut shared = ViewCache::default();
        world.view_sections(&Redacting(Redaction::of([b])), &mut shared);
        let mut cache = ViewCache::default();
        // The same filter: every column is the shared cache's.
        assert_eq!(through(&world, &[b], &shared, &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (columns, 0));
        // Another redaction: the column it reads is filtered here, the others borrowed.
        assert_eq!(through(&world, &[a], &shared, &mut cache), fresh(&world, &[a]));
        assert_eq!(cache.last(), (columns - 1, 1));
        // The world moved on and the shared cache did not: its stale column is not taken.
        world.get_mut::<Score>(a).unwrap().0 = 7;
        assert_eq!(through(&world, &[b], &shared, &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (columns - 1, 1));
        // Brought up again, it lends all of it; and alone again, the cache keeps nothing stale.
        world.view_sections(&Redacting(Redaction::of([b])), &mut shared);
        assert_eq!(through(&world, &[b], &shared, &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (columns, 0));
        assert_eq!(world.cached_snapshot(&Redacting(Redaction::of([b])), &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (0, columns));
    }

    #[derive(Clone, Copy, Default, Pod, Zeroable, Serialize, Deserialize, PartialEq, Debug)]
    #[repr(C)]
    struct Purse(u32);
    impl Component for Purse {
        const NAME: &'static str = "test.Purse";
    }

    #[derive(Clone, Copy, Default, Pod, Zeroable, Serialize, Deserialize, PartialEq, Debug)]
    #[repr(C)]
    struct Chest(u32);
    impl Component for Chest {
        const NAME: &'static str = "test.Chest";
    }

    const HOUSE: Ownership = Ownership("house");

    struct Owning(Redaction, Owners);

    impl SnapshotFilter for Owning {
        fn entity(&self, _: EntityId) -> bool {
            true
        }
        fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
            (self.0.keeps(info, id) && self.1.keeps(info, id)).then_some(bytes)
        }
        fn unchanged_column(&self, info: &ComponentInfo) -> bool {
            self.0.unchanged_column(info) && self.1.unchanged_column(info)
        }
        fn hidden(&self) -> Option<&[EntityId]> {
            Some(&[])
        }
        fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
            self.0.component_key(info, key);
            self.1.component_key(info, key);
        }
    }

    /// An owner-only component goes to the one viewer its relation names the entity for, and to
    /// nobody while that entity is redacted; through a cache, another owner changes the bytes.
    #[test]
    fn an_owner_only_component_goes_to_its_owner_alone() {
        let schema = Schema::builder()
            .component::<Score>(View::Always)
            .component::<Purse>(View::Owner(Ownership::SELF))
            .component::<Chest>(View::Owner(HOUSE))
            .build();
        let mut world = World::new(Arc::new(schema));
        let (a, b, house) = (world.spawn(), world.spawn(), world.spawn());
        for (e, n) in [(a, 1), (b, 2)] {
            world.insert(e, Score(n));
            world.insert(e, Purse(n));
        }
        world.insert(house, Chest(9));
        let owners = Owners::default().with(Ownership::SELF, a).with(HOUSE, house);
        let mut expected = world.clone();
        expected.keep_owned(&owners);
        assert_eq!(expected.get::<Purse>(a), Some(&Purse(1)));
        assert_eq!(expected.get::<Purse>(b), None);
        assert_eq!(expected.get::<Chest>(house), Some(&Chest(9)));
        assert_eq!(world.filtered_snapshot(&Owning(Redaction::default(), owners.clone())), expected.snapshot());
        // Homeless, b is sent its purse and no chest.
        let homeless = Owners::default().with(Ownership::SELF, b).with(HOUSE, EntityId::NONE);
        let mut cache = ViewCache::default();
        let mut theirs = world.clone();
        theirs.keep_owned(&homeless);
        assert_eq!(theirs.get::<Chest>(house), None);
        assert_eq!(world.cached_snapshot(&Owning(Redaction::default(), owners), &mut cache), expected.snapshot());
        assert_eq!(world.cached_snapshot(&Owning(Redaction::default(), homeless.clone()), &mut cache), theirs.snapshot());
        // Redacted, not even its owner is sent it.
        let mut hidden = world.clone();
        hidden.keep_owned(&homeless);
        hidden.redact(b);
        assert_eq!(world.filtered_snapshot(&Owning(Redaction::of([b]), homeless)), hidden.snapshot());
    }

    struct Rewriting(Rewrites);

    impl SnapshotFilter for Rewriting {
        fn entity(&self, _: EntityId) -> bool {
            true
        }
        fn component<'a>(&'a self, info: &ComponentInfo, id: EntityId, bytes: &'a [u8]) -> Option<&'a [u8]> {
            self.0.component(info, id, bytes)
        }
        fn unchanged_column(&self, info: &ComponentInfo) -> bool {
            self.0.unchanged_column(info)
        }
        fn hidden(&self) -> Option<&[EntityId]> {
            Some(&[])
        }
        fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
            self.0.component_key(info, key);
        }
    }

    /// `world` as `rewrites` show it, made both ways: as a world, and as the bytes a filter sends
    /// (fresh, and through `cache`), held to be the same.
    fn rewritten(world: &World, rewrites: &Rewrites, cache: &mut ViewCache) -> World {
        let mut shown = world.clone();
        shown.rewrite(rewrites);
        let filter = Rewriting(rewrites.clone());
        assert_eq!(world.filtered_snapshot(&filter), shown.snapshot());
        assert_eq!(world.cached_snapshot(&filter, cache), shown.snapshot());
        shown
    }

    /// A row shown otherwise, withheld or (over a layer that says otherwise) as it is: the world
    /// rewritten is the bytes sent, through a cache too, and no rewrite adds a row.
    #[test]
    fn rows_shown_otherwise_are_the_view_sent_and_the_view_as_a_world() {
        let (mut world, a, b) = world();
        let c = world.spawn();
        world.insert(c, Score(3));
        let schema = world.schema().clone();
        let info = |name: &str| &schema.components()[schema.index_of_name(name).unwrap()];
        let mut group = Rewrites::default();
        group.show(a, Score(10));
        group.withhold::<Pos>(b);
        group.show(c, Pos(9.0));
        let mut cache = ViewCache::default();
        let shown = rewritten(&world, &group, &mut cache);
        assert_eq!(shown.get::<Score>(a), Some(&Score(10)));
        assert_eq!(shown.get::<Pos>(b), None);
        assert_eq!(shown.get::<Pos>(c), None, "a rewrite adds no row");
        assert_eq!((shown.get::<Score>(b), shown.get::<Pos>(a)), (Some(&Score(2)), Some(&Pos(1.0))));
        assert_eq!(group.shown::<Score>(a), Some(Some(Score(10))));
        assert_eq!(group.shown::<Pos>(b), Some(None));
        assert_eq!(group.shown::<Score>(b), None);
        assert!(!group.unchanged_column(info(Score::NAME)) && group.unchanged_column(info(Plan::NAME)));
        // A viewer's own layer: its `a` as it is, and none of `Plan`.
        let group = Arc::new(group);
        let mut mine = Rewrites::over(group.clone());
        mine.keep::<Score>(a);
        mine.withhold_all::<Plan>();
        let shown = rewritten(&world, &mine, &mut cache);
        assert_eq!(shown.get::<Score>(a), Some(&Score(1)));
        assert_eq!(shown.get::<Pos>(b), None, "what it says nothing of is as the group's");
        assert_eq!(shown.count::<Plan>(), 0);
        assert_eq!(mine.shown::<Score>(a), None);
        assert_eq!(mine.shown::<Plan>(b), Some(None));
        // Shown as something else, the bytes through the cache change with it.
        let mut other = Rewrites::default();
        other.show(a, Score(11));
        other.withhold::<Pos>(b);
        assert_eq!(rewritten(&world, &other, &mut cache).get::<Score>(a), Some(&Score(11)));
        // A later word of a layer on a row is its word.
        other.show(a, Score(12));
        other.keep::<Pos>(b);
        let shown = rewritten(&world, &other, &mut cache);
        assert_eq!((shown.get::<Score>(a), shown.get::<Pos>(b)), (Some(&Score(12)), Some(&Pos(2.0))));
    }

    /// Two viewers over one group's layer share every column but those their own layers say
    /// something of (`World::shared_snapshot`).
    #[test]
    fn viewers_over_one_layer_share_what_they_are_shown_alike() {
        let (world, a, b) = world();
        let columns = world.schema().components().len();
        let mut group = Rewrites::default();
        group.show(a, Score(10));
        group.show(b, Pos(7.0));
        let group = Arc::new(group);
        let first = Rewrites::over(group.clone());
        let mut second = Rewrites::over(group.clone());
        second.keep::<Score>(a);
        let mut shared = ViewCache::default();
        world.view_sections(&Rewriting(first.clone()), &mut shared);
        let mut cache = ViewCache::default();
        let through = world.shared_snapshot(&Rewriting(first), Some(&shared), &mut cache);
        assert_eq!(cache.last(), (columns, 0), "the first is all shared");
        let mut expected = world.clone();
        expected.rewrite(&group);
        assert_eq!(through, expected.snapshot());
        let mut cache = ViewCache::default();
        let through = world.shared_snapshot(&Rewriting(second.clone()), Some(&shared), &mut cache);
        assert_eq!(cache.last(), (columns - 1, 1), "the second filters its own `Score` alone");
        let mut expected = world.clone();
        expected.rewrite(&second);
        assert_eq!(through, expected.snapshot());
        assert_eq!(expected.get::<Score>(a), Some(&Score(1)));
        assert_eq!(expected.get::<Pos>(b), Some(&Pos(7.0)));
    }

    /// A relation named again names the new entity alone (a viewer who moved house is sent the
    /// new house's chest, not the old one's), and named as nothing names none.
    #[test]
    fn a_relation_named_again_names_the_new_entity_alone() {
        let schema = Schema::builder().component::<Chest>(View::Owner(HOUSE)).build();
        let mut world = World::new(Arc::new(schema));
        let (old, new) = (world.spawn(), world.spawn());
        world.insert(old, Chest(1));
        world.insert(new, Chest(2));
        let moved = Owners::default().with(HOUSE, old).with(HOUSE, new);
        assert_eq!(moved.of(HOUSE), Some(new));
        assert_eq!(moved, Owners::default().with(HOUSE, new));
        let mut theirs = world.clone();
        theirs.keep_owned(&moved);
        assert_eq!(theirs.iter::<Chest>().map(|(e, c)| (e, *c)).collect::<Vec<_>>(), [(new, Chest(2))]);
        assert_eq!(moved.with(HOUSE, EntityId::NONE).of(HOUSE), None);
    }

    /// Withholding every row of a column is a word of its own: through a cache that saw the column
    /// with one row withheld, the same row withheld and all the rest too is another view.
    #[test]
    fn a_column_withheld_whole_is_another_view_than_one_row_of_it_withheld() {
        let (world, a, b) = world();
        let mut one = Rewrites::default();
        one.withhold::<Score>(a);
        let mut whole = one.clone();
        whole.withhold_all::<Score>();
        let mut cache = ViewCache::default();
        assert_eq!(rewritten(&world, &one, &mut cache).get::<Score>(b), Some(&Score(2)));
        assert_eq!(rewritten(&world, &whole, &mut cache).count::<Score>(), 0);
    }
}
