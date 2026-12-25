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
//! The kernel only applies the policy: which entities a viewer may not see at all or in full, what each
//! relation names for it and which rows it is shown otherwise are the game's to decide (sight,
//! sides, teams, homes). It says so as data, a [`Shown`], and both what a server sends
//! ([`World::shared_snapshot`]) and the view as a world ([`World::shown`]) are made of it, so they
//! cannot drift apart.
//!
//! [`SchemaBuilder::component`]: crate::SchemaBuilder::component
//! [`Rules::component`]: crate::Rules::component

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
#[derive(Clone, Copy)]
pub(crate) enum Said<'a> {
    Shown(&'a [u8]),
    Withheld,
    AsIs,
}

impl Rewritten {
    fn said(&self, id: EntityId) -> Option<Said<'_>> {
        match self.rows.binary_search_by_key(&id, |&(e, _)| e) {
            Ok(at) => Some(self.says(self.rows[at].1)),
            Err(_) => self.all.then_some(Said::Withheld),
        }
    }

    fn says(&self, row: Row) -> Said<'_> {
        match row {
            Row::Shown(from) => Said::Shown(&self.values[from as usize..from as usize + self.size]),
            Row::Withheld => Said::Withheld,
            Row::AsIs => Said::AsIs,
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

    /// Every component a layer says anything of, some more than once.
    pub(crate) fn components(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.layers().flat_map(|layer| layer.columns.iter().map(|column| column.type_id))
    }

    /// What the layers say of a component's rows, the top-most that says anything of one first: written to `said`,
    /// ascending by entity, and whether every row they do not name is withheld.
    pub(crate) fn resolve<'a>(&'a self, type_id: TypeId, said: &mut Vec<(EntityId, Said<'a>)>) -> bool {
        said.clear();
        for column in self.layers().filter_map(|layer| layer.rewritten(type_id)) {
            let above = said.len();
            for &(id, row) in &column.rows {
                if said[..above].binary_search_by_key(&id, |&(e, _)| e).is_err() {
                    said.push((id, column.says(row)));
                }
            }
            if above > 0 {
                said.sort_unstable_by_key(|&(id, _)| id);
            }
            if column.all {
                return true;
            }
        }
        false
    }

    /// All these rewrites say of `info`'s column, appended to `key`: what each layer that says anything of it says, top
    /// first. Two that write the same show its rows the same.
    pub(crate) fn component_key(&self, info: &ComponentInfo, key: &mut Vec<u8>) {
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

/// What one viewer is sent of a world, as its game decides it: the snapshot a server sends it
/// ([`World::shared_snapshot`]) and the world as it sees it ([`World::shown`]) are made of this.
/// By default everything that is not server-only or somebody's own.
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    /// The entities it is sent nothing of, ascending, each once.
    pub hidden: &'a [EntityId],
    /// The entities it is sent only what is [`View::Always`] of.
    pub redaction: &'a Redaction,
    /// What each relation names for it: of an owner-only component it is sent that entity's row alone. None: every
    /// row, whosoever it is (someone looking back at a world, who plays nobody in it).
    pub owners: Option<&'a Owners>,
    /// The rows it is shown otherwise than they are.
    pub rewrites: &'a Rewrites,
}

impl Default for Shown<'_> {
    fn default() -> Self {
        const NOBODY: &Redaction = &Redaction { ids: Vec::new() };
        const NOTHING: &Owners = &Owners { names: Vec::new() };
        const AS_THEY_ARE: &Rewrites = &Rewrites { under: None, columns: Vec::new() };
        Shown { hidden: &[], redaction: NOBODY, owners: Some(NOTHING), rewrites: AS_THEY_ARE }
    }
}

impl World {
    /// This world as a viewer shown `shown` of it sees it: [`World::filtered_snapshot`] is its snapshot.
    pub fn shown(&self, shown: &Shown<'_>) -> World {
        let mut world = self.clone();
        world.remove_components(|info| info.view == View::Never);
        for (info, column) in self.schema.components().iter().zip(&mut world.columns) {
            if info.view != View::Always {
                column.remove_entities(shown.redaction.ids());
            }
            if let Some((relation, owners)) = info.view.ownership().zip(shown.owners) {
                let owner = owners.of(relation);
                let ids: Vec<EntityId> = column.rows().alive().filter(|id| Some(*id) != owner).collect();
                column.remove_entities(if crate::fault!("kernel.owned_leaks") { &ids[ids.len().min(1)..] } else { &ids });
            }
        }
        world.rewrite(shown.rewrites);
        world.despawn_many(shown.hidden);
        world
    }

    /// Show every row as `rewrites` show it.
    fn rewrite(&mut self, rewrites: &Rewrites) {
        let schema = self.schema().clone();
        let (mut ids, mut values) = (Vec::new(), Vec::new());
        for (info, column) in schema.components().iter().zip(&mut self.columns) {
            if rewrites.layers().all(|layer| layer.rewritten(info.type_id).is_none()) {
                continue;
            }
            ids.clear();
            values.clear();
            let (rows, bytes) = (column.rows(), column.bytes());
            for (row, &id) in rows.ids.iter().enumerate() {
                if rows.is_gone(row) {
                    continue;
                }
                let value = match rewrites.said(info.type_id, id) {
                    None | Some(Said::AsIs) => &bytes[row * info.size..(row + 1) * info.size],
                    Some(Said::Shown(value)) => value,
                    Some(Said::Withheld) => continue,
                };
                ids.extend_from_slice(&id.0.to_le_bytes());
                values.extend_from_slice(value);
            }
            column.update(&ids, &values);
        }
    }

    /// Take every component `gone` picks off every entity.
    pub fn remove_components(&mut self, gone: impl Fn(&ComponentInfo) -> bool) {
        let schema = self.schema().clone();
        for (info, column) in schema.components().iter().zip(&mut self.columns) {
            if gone(info) {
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
    use crate::{Component, Schema, ViewCache};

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

    fn redacting(redaction: &Redaction) -> Shown<'_> {
        Shown { redaction, ..Shown::default() }
    }

    fn world() -> (World, EntityId, EntityId) {
        let schema = Schema::builder()
            .component::<Score>(View::Always)
            .component::<Pos>(View::InSight)
            .component::<Plan>(View::Never)
            .component::<Purse>(View::Always)
            .build();
        let mut world = World::new(Arc::new(schema));
        let (a, b) = (world.spawn(), world.spawn());
        for (e, n) in [(a, 1), (b, 2)] {
            world.insert(e, Score(n));
            world.insert(e, Pos(n as f32));
            world.insert(e, Plan(n));
            world.insert(e, Purse(n + 4));
        }
        (world, a, b)
    }

    #[test]
    fn a_redacted_entity_keeps_only_what_is_always_sent() {
        let (world, a, b) = world();
        let redaction = Redaction::of([b]);
        let expected = world.shown(&redacting(&redaction));
        assert_eq!(expected.get::<Plan>(a), None);
        assert_eq!(expected.get::<Score>(b), Some(&Score(2)));
        assert_eq!(expected.get::<Pos>(b), None);
        assert_eq!(expected.get::<Pos>(a), Some(&Pos(1.0)));
        assert_eq!(world.filtered_snapshot(&redacting(&redaction)), expected.snapshot());
        // Through a cache, a redaction that changes changes the bytes.
        let mut cache = ViewCache::default();
        assert_eq!(world.cached_snapshot(&redacting(&redaction), &mut cache), expected.snapshot());
        let mut neither = world.clone();
        for e in [a, b] {
            neither.remove::<Plan>(e);
        }
        assert_eq!(world.cached_snapshot(&Shown::default(), &mut cache), neither.snapshot());
    }

    /// A view cut through what another kept (`World::shared_snapshot`) is the view cut
    /// alone, whether the other is like it, redacts someone else, or was brought up to a
    /// world that has changed since; and what it borrowed it does not keep past a change.
    #[test]
    fn a_view_through_a_shared_cache_is_the_view() {
        let (mut world, a, b) = world();
        let columns = world.schema().components().len();
        let of = |ids: &[EntityId]| Redaction::of(ids.iter().copied());
        let fresh = |world: &World, ids: &[EntityId]| world.filtered_snapshot(&redacting(&of(ids)));
        let through = |world: &World, ids: &[EntityId], shared: &ViewCache, cache: &mut ViewCache| {
            world.shared_snapshot(&redacting(&of(ids)), Some(shared), cache)
        };
        let mut shared = ViewCache::default();
        world.view_sections(&redacting(&of(&[b])), &mut shared);
        let mut cache = ViewCache::default();
        // The same view: every column is the shared cache's.
        assert_eq!(through(&world, &[b], &shared, &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (columns, 0));
        // Another redaction: the column it takes rows of is cut here, the others borrowed.
        assert_eq!(through(&world, &[a], &shared, &mut cache), fresh(&world, &[a]));
        assert_eq!(cache.last(), (columns - 1, 1));
        // The world moved on and the shared cache did not: its stale column is not taken.
        world.get_mut::<Score>(a).unwrap().0 = 7;
        assert_eq!(through(&world, &[b], &shared, &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (columns - 1, 1));
        // Brought up again, it lends all of it; and alone again, the cache keeps nothing stale.
        world.view_sections(&redacting(&of(&[b])), &mut shared);
        assert_eq!(through(&world, &[b], &shared, &mut cache), fresh(&world, &[b]));
        assert_eq!(cache.last(), (columns, 0));
        assert_eq!(world.cached_snapshot(&redacting(&of(&[b])), &mut cache), fresh(&world, &[b]));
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
        let owned = |owners| Shown { owners: Some(owners), ..Shown::default() };
        let expected = world.shown(&owned(&owners));
        assert_eq!(expected.get::<Purse>(a), Some(&Purse(1)));
        assert_eq!(expected.get::<Purse>(b), None);
        assert_eq!(expected.get::<Chest>(house), Some(&Chest(9)));
        assert_eq!(world.filtered_snapshot(&owned(&owners)), expected.snapshot());
        // Homeless, b is sent its purse and no chest.
        let homeless = Owners::default().with(Ownership::SELF, b).with(HOUSE, EntityId::NONE);
        let mut cache = ViewCache::default();
        let theirs = world.shown(&owned(&homeless));
        assert_eq!((theirs.get::<Purse>(b), theirs.get::<Chest>(house)), (Some(&Purse(2)), None));
        assert_eq!(world.cached_snapshot(&owned(&owners), &mut cache), expected.snapshot());
        assert_eq!(world.cached_snapshot(&owned(&homeless), &mut cache), theirs.snapshot());
        // Redacted, not even its owner is sent it.
        let redaction = Redaction::of([b]);
        let redacted = Shown { redaction: &redaction, ..owned(&homeless) };
        let hidden = world.shown(&redacted);
        assert_eq!(hidden.count::<Purse>(), 0);
        assert_eq!(world.filtered_snapshot(&redacted), hidden.snapshot());
        assert_eq!(world.cached_snapshot(&redacted, &mut cache), hidden.snapshot());
        // Whoever looks back at the world is sent everyone's.
        let back = Shown { owners: None, ..Shown::default() };
        assert_eq!(world.filtered_snapshot(&back), world.snapshot());
        assert_eq!(world.cached_snapshot(&back, &mut cache), world.snapshot());
        assert_eq!(world.shown(&back).snapshot(), world.snapshot());
    }

    /// Everything, owner-only state and all, but what `rewrites` say.
    fn rewriting(rewrites: &Rewrites) -> Shown<'_> {
        Shown { rewrites, owners: None, ..Shown::default() }
    }

    /// `world` as `rewrites` show it, made both ways: as a world, and as the bytes sent
    /// (fresh, and through `cache`), held to be the same.
    fn rewritten(world: &World, rewrites: &Rewrites, cache: &mut ViewCache) -> World {
        let shown = world.shown(&rewriting(rewrites));
        assert_eq!(world.filtered_snapshot(&rewriting(rewrites)), shown.snapshot());
        assert_eq!(world.cached_snapshot(&rewriting(rewrites), cache), shown.snapshot());
        shown
    }

    /// A row shown otherwise, withheld or (over a layer that says otherwise) as it is: the world
    /// rewritten is the bytes sent, through a cache too, and no rewrite adds a row.
    #[test]
    fn rows_shown_otherwise_are_the_view_sent_and_the_view_as_a_world() {
        let (mut world, a, b) = world();
        let c = world.spawn();
        world.insert(c, Score(3));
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
        // A viewer's own layer: its `a` as it is, and none of `Purse` but `b`'s.
        let group = Arc::new(group);
        let mut mine = Rewrites::over(group.clone());
        mine.keep::<Score>(a);
        mine.withhold_all::<Purse>();
        mine.keep::<Purse>(b);
        let shown = rewritten(&world, &mine, &mut cache);
        assert_eq!(shown.get::<Score>(a), Some(&Score(1)));
        assert_eq!(shown.get::<Pos>(b), None, "what it says nothing of is as the group's");
        assert_eq!(shown.iter::<Purse>().map(|(e, p)| (e, p.0)).collect::<Vec<_>>(), [(b, 6)]);
        assert_eq!(mine.shown::<Score>(a), None);
        assert_eq!((mine.shown::<Purse>(a), mine.shown::<Purse>(b)), (Some(None), None));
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
        world.view_sections(&rewriting(&first), &mut shared);
        let mut cache = ViewCache::default();
        let through = world.shared_snapshot(&rewriting(&first), Some(&shared), &mut cache);
        assert_eq!(cache.last(), (columns, 0), "the first is all shared");
        assert_eq!(through, world.shown(&rewriting(&group)).snapshot());
        let mut cache = ViewCache::default();
        let through = world.shared_snapshot(&rewriting(&second), Some(&shared), &mut cache);
        assert_eq!(cache.last(), (columns - 1, 1), "the second cuts its own `Score` alone");
        let expected = world.shown(&rewriting(&second));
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
        let theirs = world.shown(&Shown { owners: Some(&moved), ..Shown::default() });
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
