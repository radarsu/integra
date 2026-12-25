//! The field: a grid of square cells over the ground (`Settings::cell` metres a side), each with
//! a **ground** layer (a surface: a puddle, a fire, ice) and an **air** layer (a cloud: steam,
//! smoke), stored in chunks of [`CHUNK`]×[`CHUNK`] cells, one entity per chunk with anything in it.
//!
//! A cell remembers the height of the surface its contents lie on, so a puddle spilled on a
//! platform stays on the platform and does not wet the floor under it; one cell holds one level:
//! spilling onto another level replaces what was there. It also remembers who caused what is in
//! it last (its culprit), which statuses and signals it causes are credited to.
//!
//! A whole body of ground (a lake, a pond: what a host calls one *region*) can hold a material
//! too, all of it at once: a [`Flood`] (an electrified lake), one small entity however large the
//! lake, so a current through it costs nothing to keep or to send.
//!
//! Timed contents (a fire, a cloud of smoke) store when they end, as a reading of the field's own
//! [`Clock`], not how long they have left: a cell's bytes change when something happens to it, never
//! just because a tick passed, so a lasting cloud costs nothing to keep or to send. The clock
//! advances once per [`crate::step`] while anything on the field is timed, so the time a layer has
//! left ([`Field::ground_left`]) is exactly the count of steps before it decays, however the game
//! orders its applications around the step, and a world rewound to a moment of itself (field and
//! clock together) goes on as it did.
//!
//! Rules work on a [`Field`], a working copy [`Field::load`]ed from the world and
//! [`Field::store`]d back, so a tick reads and writes cells by coordinates whatever order the
//! chunk entities were made in. Empty chunks are despawned on store.
//!
//! A copy costs what changed, not what the field holds: the chunks and floods are read out of
//! the world once for each state of those columns (kept with the world, `World::derived`, under
//! their stamps: a memo, never state) and shared by every copy loaded while they stand, a copy
//! takes its own only when it first sets a cell, and `store` writes back only the chunks that
//! were set and the floods if any changed. So a field nothing happens to is loaded any number of
//! times a tick for a few reads, and its columns are not written (nothing made from them is made
//! again: a hash, a view, the clouds sight is judged by).

use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use integra_kernel::{Component, EntityId, World};
use serde::{Deserialize, Serialize};

use crate::chunks::{Chunks, ones};
use crate::react::Ground;
use crate::rules::Settings;

/// Cells per chunk side.
pub const CHUNK: i32 = 8;
const N: usize = CHUNK as usize;

/// When the field's clock reaches this, it and every timer on the field go back by [`REBASE`]
/// (nothing any rule sees changes), so it never wraps however long a world runs.
const REBASE_AT: u32 = 1 << 31;
const REBASE: u32 = 1 << 30;

/// The field's clock: the steps it has taken while anything on it was timed. Every timer on the
/// field ([`Cell::ground_until`], [`Flood::until`]) is a reading of it. On the world entity.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Clock {
    pub tick: u32,
}

impl Component for Clock {
    const NAME: &'static str = "reactions.Clock";
}

impl Clock {
    /// The reading of `world`'s field clock (0 before it ever stepped).
    pub fn of(world: &World) -> u32 {
        world.get::<Clock>(EntityId::WORLD).map_or(0, |c| c.tick)
    }
}

/// One cell of the field.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Cell {
    /// The ground and air materials, as index + 1 (0: empty).
    pub ground: u8,
    pub air: u8,
    /// The height of the surface the contents lie on, in centimetres.
    pub height: i16,
    /// The [`Clock`] reading at which each ends (0: lasts until changed).
    pub ground_until: u32,
    pub air_until: u32,
    /// Who caused the contents (the low 32 bits of their entity id; 0: nobody).
    pub source: u32,
}

impl Cell {
    pub fn ground(&self) -> Option<usize> {
        (self.ground as usize).checked_sub(1)
    }

    pub fn air(&self) -> Option<usize> {
        (self.air as usize).checked_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.ground == 0 && self.air == 0
    }

    /// The surface height, in metres.
    pub fn level(&self) -> f32 {
        self.height as f32 * 0.01
    }
}

/// Metres to the centimetres a cell stores (clamped to what an `i16` holds).
pub fn centimetres(metres: f32) -> i16 {
    let cm = (metres * 100.0 + 0.5).floor();
    cm.clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

/// The culprit a cell stores for `entity`.
pub fn culprit(entity: EntityId) -> u32 {
    if entity.is_none() { 0 } else { entity.0 as u32 }
}

/// The live entity a cell's culprit names, if any.
pub fn resolve(world: &World, culprit: u32) -> EntityId {
    if culprit == 0 {
        return EntityId::NONE;
    }
    world.entities().find(|e| e.0 as u32 == culprit && *e != EntityId::WORLD).unwrap_or(EntityId::NONE)
}

/// A chunk of cells: `cells[row][column]`, rows along +Z, columns along +X, the chunk at chunk
/// coordinates (`x`, `z`) starting at cell (`x`·[`CHUNK`], `z`·[`CHUNK`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    pub cells: [[Cell; N]; N],
}

impl Component for Chunk {
    const NAME: &'static str = "reactions.Chunk";
    /// 2: timers are [`Clock`] readings, not ticks left.
    const VERSION: u32 = 2;
}

/// A whole region of ground (a lake, a pond: [`Ground::region`]) holding a material at once,
/// where no cell covers it: an electrified lake. What the ground is made of there is this
/// material instead of its base, until its time is up.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Pod, Zeroable, Serialize, Deserialize)]
#[repr(C)]
pub struct Flood {
    /// The host's region.
    pub region: u32,
    /// The material, and the base material it covers, as index + 1.
    pub material: u8,
    pub native: u8,
    /// The height of the region's surface, in centimetres.
    pub height: i16,
    /// The [`Clock`] reading at which it ends (0: lasts until changed).
    pub until: u32,
    /// Who caused it (as a cell's culprit).
    pub source: u32,
}

impl Component for Flood {
    const NAME: &'static str = "reactions.Flood";
    /// 2: its timer is a [`Clock`] reading, not ticks left.
    const VERSION: u32 = 2;
}

impl Flood {
    pub fn material(&self) -> Option<usize> {
        (self.material as usize).checked_sub(1)
    }

    pub fn native(&self) -> Option<usize> {
        (self.native as usize).checked_sub(1)
    }

    /// The surface height, in metres.
    pub fn level(&self) -> f32 {
        self.height as f32 * 0.01
    }
}

/// Cell coordinates: (column along X, row along Z).
pub type Coord = (i32, i32);

/// A working copy of a world's field.
#[derive(Clone, Debug)]
pub struct Field {
    settings: Settings,
    /// The clock, and its reading when loaded.
    clock: u32,
    loaded_clock: u32,
    /// The stamps of the columns it was loaded from.
    stamps: [u64; 2],
    /// Shared with every copy loaded from the same chunks until this one sets a cell.
    chunks: Arc<Chunks>,
    floods: Floods,
    /// Whether any flood was set or drained since loading.
    flooded: bool,
    /// Entities of floods gone since loading.
    drained: Vec<EntityId>,
}

/// Floods by region, and their entities (NONE for floods made since they were read).
#[derive(Clone, Debug, Default)]
struct Floods {
    all: Vec<Flood>,
    entities: Vec<EntityId>,
    /// Whether two were read for one region: the first in id order stands.
    doubled: bool,
}

impl Floods {
    fn of(world: &World) -> Floods {
        let mut floods = Floods::default();
        for (entity, &flood) in world.iter::<Flood>() {
            match floods.find(flood.region) {
                Ok(_) => floods.doubled = true,
                Err(i) => floods.insert(i, flood, entity),
            }
        }
        floods
    }

    fn find(&self, region: u32) -> Result<usize, usize> {
        self.all.binary_search_by_key(&region, |f| f.region)
    }

    fn insert(&mut self, i: usize, flood: Flood, entity: EntityId) {
        self.all.insert(i, flood);
        self.entities.insert(i, entity);
    }
}

/// The chunks and floods of a world as last read out of it ([`Field::load`]) or left in it ([`Field::store`]), with
/// the stamps of those two columns then (`World::column_stamp`): the world's own (`World::derived`), a memo of what
/// its columns hold and nothing else.
#[derive(Default)]
struct Loaded(Mutex<Option<Read>>);

struct Read {
    stamps: [u64; 2],
    /// None of them stale.
    chunks: Arc<Chunks>,
    floods: Floods,
}

impl Read {
    /// What `world` holds: `kept`, if that is it still.
    fn of(world: &World, kept: Option<Read>) -> Read {
        let stamps = world.stamps::<(Chunk, Flood)>();
        kept.filter(|read| read.stamps == stamps).unwrap_or_else(|| Read {
            stamps,
            chunks: Arc::new(Chunks::of(world)),
            floods: Floods::of(world),
        })
    }
}

impl Field {
    /// The field of `world` (empty, with 1 m cells, if its rules were never spawned).
    pub fn load(world: &World) -> Field {
        let loaded = world.derived::<Loaded>();
        let mut kept = loaded.0.lock().expect("no panic holds it");
        let read = Read::of(world, kept.take());
        let (chunks, floods) = (read.chunks.clone(), read.floods.clone());
        let stamps = kept.insert(read).stamps;
        Field::new(world, Read { stamps, chunks, floods })
    }

    /// [`Field::load`] to change and [`Field::store`] at once: what the world keeps is taken out for it rather than
    /// shared, so setting a cell copies nothing.
    pub(crate) fn take(world: &mut World) -> Field {
        let kept = world.derived::<Loaded>().0.lock().expect("no panic holds it").take();
        Field::new(world, Read::of(world, kept))
    }

    fn new(world: &World, Read { stamps, chunks, floods }: Read) -> Field {
        let mut settings = world.get::<Settings>(EntityId::WORLD).copied().unwrap_or_default();
        if settings.cell <= 0.0 {
            settings = Settings { cell: 1.0, cloud_height: 2.0, level_tolerance: 0.75, chain_limit: 0 };
        }
        let clock = Clock::of(world);
        Field { settings, clock, loaded_clock: clock, stamps, chunks, floods, flooded: false, drained: Vec::new() }
    }

    /// Write the field back: the chunks set since loading updated, new ones spawned (in coordinate order), empty
    /// ones despawned; the floods, if any was set or drained. What was not set is the world's still, and is not
    /// written.
    pub fn store(mut self, world: &mut World) {
        // What it was not told of since it was loaded, it does not hold.
        let mut whole = world.stamps::<(Chunk, Flood)>() == self.stamps;
        if self.clock != self.loaded_clock {
            world.insert(EntityId::WORLD, Clock { tick: self.clock });
        }
        if self.chunks.is_written() {
            whole &= Arc::make_mut(&mut self.chunks).store(world);
        }
        world.despawn_many(&self.drained);
        if self.flooded {
            whole &= !self.floods.doubled;
            for (entity, flood) in self.floods.entities.iter_mut().zip(&self.floods.all) {
                if entity.is_none() {
                    *entity = world.spawn();
                }
                world.insert(*entity, *flood);
            }
        }
        if whole {
            self.look();
            let read = Read { stamps: world.stamps::<(Chunk, Flood)>(), chunks: self.chunks, floods: self.floods };
            *world.derived::<Loaded>().0.lock().expect("no panic holds it") = Some(read);
        }
    }

    /// Survey the chunks set since that was last done.
    pub(crate) fn look(&mut self) {
        if self.chunks.is_stale() {
            Arc::make_mut(&mut self.chunks).look();
        }
    }

    /// The chunks, surveyed as they were last looked through ([`Field::look`]).
    pub(crate) fn chunks(&self) -> &Chunks {
        &self.chunks
    }

    /// The clock's reading now.
    pub fn now(&self) -> u32 {
        self.clock
    }

    /// The timer of something lasting `ticks` from now (0: until changed).
    pub fn until(&self, ticks: u32) -> u32 {
        if ticks == 0 { 0 } else { self.clock + ticks }
    }

    /// Steps left before a timer runs out (0: it lasts until changed).
    pub fn left(&self, until: u32) -> u32 {
        until.saturating_sub(self.clock)
    }

    /// Steps left on a cell's ground layer, and on its cloud (0: lasts until changed).
    pub fn ground_left(&self, cell: &Cell) -> u32 {
        self.left(cell.ground_until)
    }

    pub fn air_left(&self, cell: &Cell) -> u32 {
        self.left(cell.air_until)
    }

    /// Steps left on a flood (0: lasts until changed).
    pub fn flood_left(&self, flood: &Flood) -> u32 {
        self.left(flood.until)
    }

    /// Whether anything on the field is timed.
    pub fn timed(&self) -> bool {
        self.floods.all.iter().any(|f| f.until != 0) || self.chunks.survey().soonest != u32::MAX
    }

    /// Whether a cell holds, on either layer, a material `is` says yes to.
    pub fn may_hold(&self, is: impl Fn(usize) -> bool) -> bool {
        self.chunks.survey().materials.iter().any(is)
    }

    /// One step of the clock (taken only while something is timed). Far from wrapping, the clock
    /// and every timer go back together.
    pub(crate) fn advance(&mut self) {
        self.clock += 1;
        if self.clock < REBASE_AT {
            return;
        }
        self.clock -= REBASE;
        let back = |until: &mut u32| {
            if *until != 0 {
                *until = until.saturating_sub(REBASE).max(1);
            }
        };
        Arc::make_mut(&mut self.chunks).retime(back);
        self.flooded = true;
        for flood in &mut self.floods.all {
            back(&mut flood.until);
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn cell_size(&self) -> f32 {
        self.settings.cell
    }

    /// The cell a point is over.
    #[inline]
    pub fn coord(&self, x: f32, z: f32) -> Coord {
        let c = self.settings.cell;
        (floor(x / c), floor(z / c))
    }

    /// The centre of a cell, `(x, z)`.
    #[inline]
    pub fn centre(&self, (i, j): Coord) -> (f32, f32) {
        let c = self.settings.cell;
        ((i as f32 + 0.5) * c, (j as f32 + 0.5) * c)
    }

    /// A cell (empty where nothing is).
    #[inline]
    pub fn get(&self, at: Coord) -> Cell {
        self.chunks.get(at)
    }

    /// Whether any cell from `lo` to `hi` (both inclusive, `lo` no higher than `hi`) may hold
    /// anything: whether a chunk one of them is in does.
    pub fn holds(&self, lo: Coord, hi: Coord) -> bool {
        self.chunks.holds(lo, hi)
    }

    /// Set a cell. An emptied layer forgets its timer, and an empty cell everything, so the same
    /// contents are always the same bytes.
    pub fn set(&mut self, at: Coord, mut cell: Cell) {
        if cell.ground == 0 {
            cell.ground_until = 0;
        }
        if cell.air == 0 {
            cell.air_until = 0;
        }
        if cell.is_empty() {
            cell = Cell::default();
        }
        if self.chunks.get(at) != cell {
            Arc::make_mut(&mut self.chunks).set(at, cell);
        }
    }

    /// Every cell with something in it, in coordinate order (chunk by chunk, row by row).
    pub fn cells(&self) -> impl Iterator<Item = (Coord, Cell)> + '_ {
        self.chunks.iter().flat_map(|(place, cells)| ones(place.held).map(|k| (place.cell(k), cells[k])))
    }

    pub fn is_empty(&self) -> bool {
        self.floods.all.is_empty() && self.chunks.is_empty()
    }

    /// Every flood, by region.
    pub fn floods(&self) -> &[Flood] {
        &self.floods.all
    }

    /// The flood over `region`, if any.
    pub fn flood(&self, region: u32) -> Option<&Flood> {
        self.floods.find(region).ok().map(|i| &self.floods.all[i])
    }

    /// Flood a region (replacing what flooded it before).
    pub fn set_flood(&mut self, flood: Flood) {
        self.flooded = true;
        match self.floods.find(flood.region) {
            Ok(i) => self.floods.all[i] = flood,
            Err(i) => self.floods.insert(i, flood, EntityId::NONE),
        }
    }

    /// The flood over `region` is gone.
    pub fn drain(&mut self, region: u32) {
        if let Ok(i) = self.floods.find(region) {
            self.flooded = true;
            self.floods.all.remove(i);
            let e = self.floods.entities.remove(i);
            if !e.is_none() {
                self.drained.push(e);
            }
        }
    }

    /// What `ground` is made of now where no cell covers it, and who caused that: the material
    /// flooding its region (at its level), else its base, caused by nobody.
    pub fn under(&self, ground: &Ground) -> Option<(usize, u32)> {
        if ground.region != 0
            && let Some(f) = self.flood(ground.region)
            && (f.level() - ground.height).abs() <= self.settings.level_tolerance
            && let Some(m) = f.material()
        {
            return Some((m, f.source));
        }
        ground.base.map(|b| (b, 0))
    }

    /// The ground material at a point, if a surface lies there at about height `y` (within the
    /// level tolerance), with the cell.
    pub fn ground_at(&self, x: f32, z: f32, y: f32) -> Option<(usize, Cell)> {
        let cell = self.get(self.coord(x, z));
        let material = cell.ground()?;
        ((cell.level() - y).abs() <= self.settings.level_tolerance).then_some((material, cell))
    }

    /// The cloud at a point, if one hangs there (between its cell's surface and `cloud_height`
    /// above it), with the cell.
    pub fn air_at(&self, p: Vec3) -> Option<(usize, Cell)> {
        let cell = self.get(self.coord(p.x, p.z));
        let material = cell.air()?;
        let base = cell.level();
        (p.y >= base && p.y <= base + self.settings.cloud_height).then_some((material, cell))
    }
}

/// The cell `x` cells along an axis is in: `x.floor() as i32`, exactly, without a call to `floorf`
/// (see `integra_matter`'s own), but none further out than [`FARTHEST`], so there is always a cell
/// beside a cell, and a number of them between two.
#[inline]
pub(crate) fn floor(x: f32) -> i32 {
    let i = x as i32;
    (if (i as f32) > x { i.saturating_sub(1) } else { i }).clamp(-FARTHEST, FARTHEST)
}

const FARTHEST: i32 = 1 << 29;
