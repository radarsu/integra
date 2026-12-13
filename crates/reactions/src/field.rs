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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use integra_kernel::math::Vec3;
use integra_kernel::{Component, EntityId, World};
use serde::{Deserialize, Serialize};

use crate::react::Ground;
use crate::rules::{Defs, Settings, fade_ticks};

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

impl Chunk {
    fn is_empty(&self) -> bool {
        self.cells.iter().flatten().all(Cell::is_empty)
    }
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
    /// By chunk coordinates: the chunk's entity (NONE for chunks made since loading) and cells.
    /// Shared with every copy loaded from the same chunks until this one sets a cell.
    chunks: Arc<Chunks>,
    /// What a look through every cell would find ([`Survey`]), while the cells are the ones
    /// read: none once this field set one.
    survey: Option<Survey>,
    /// The chunks whose cells may not be the world's any more (set since loading, or loaded
    /// empty): what [`Field::store`] writes back.
    written: BTreeSet<Coord>,
    /// Floods by region, and their entities (NONE for floods made since loading).
    floods: Vec<Flood>,
    flood_entities: Vec<EntityId>,
    /// Whether any flood was set or drained since loading.
    flooded: bool,
    /// Entities of floods gone since loading.
    drained: Vec<EntityId>,
}

type Chunks = BTreeMap<Coord, (EntityId, Chunk)>;

/// The chunks and floods of a world as last read out of it ([`Field::load`]), with the stamps of
/// those two columns they were read under (`World::column_stamp`): the world's own
/// (`World::derived`), a memo of what its columns hold and nothing else.
#[derive(Default)]
struct Loaded(Mutex<Option<Read>>);

struct Read {
    stamps: [u64; 2],
    chunks: Arc<Chunks>,
    survey: Survey,
    /// The chunks with nothing in them (none, in a field only ever stored).
    empty: BTreeSet<Coord>,
    floods: Vec<Flood>,
    flood_entities: Vec<EntityId>,
}

impl Read {
    fn of(world: &World, stamps: [u64; 2]) -> Read {
        let chunks: Chunks = world.iter::<Chunk>().map(|(e, c)| ((c.x, c.z), (e, *c))).collect();
        let empty = chunks.iter().filter(|(_, (_, c))| c.is_empty()).map(|(&at, _)| at).collect();
        let survey = Survey::of(&chunks);
        let mut floods: Vec<(EntityId, Flood)> = world.iter::<Flood>().map(|(e, f)| (e, *f)).collect();
        floods.sort_by_key(|(e, f)| (f.region, *e));
        floods.dedup_by_key(|(_, f)| f.region);
        let (flood_entities, floods) = floods.into_iter().unzip();
        Read { stamps, chunks: Arc::new(chunks), survey, empty, floods, flood_entities }
    }
}

/// What a look through every cell of a field's chunks finds, worked out once for the chunks as
/// they were read: a step asks it of a field nothing happens in instead of looking again, so a
/// tick costs what the cells holding something are, not what the chunks are.
#[derive(Clone, Debug)]
struct Survey {
    /// The soonest timer of any cell's layer (`u32::MAX`: none is timed).
    soonest: u32,
    /// The materials the cells hold, on either layer: bit `m % 64` of word `m / 64`.
    materials: [u64; 4],
    /// Every cell with something in it, in the order [`Field::cells`] gives them.
    cells: Arc<[(Coord, Cell)]>,
}

impl Survey {
    fn of(chunks: &Chunks) -> Survey {
        let (mut soonest, mut materials) = (u32::MAX, [0u64; 4]);
        for cell in chunks.values().flat_map(|(_, chunk)| chunk.cells.iter().flatten()) {
            for until in [cell.ground_until, cell.air_until] {
                if until != 0 {
                    soonest = soonest.min(until);
                }
            }
            for material in [cell.ground(), cell.air()].into_iter().flatten() {
                materials[material / 64] |= 1 << (material % 64);
            }
        }
        Survey { soonest, materials, cells: walk(chunks).collect() }
    }
}

/// Every cell of `chunks` with something in it, in coordinate order (chunk by chunk, row by row).
fn walk(chunks: &Chunks) -> impl Iterator<Item = (Coord, Cell)> + '_ {
    chunks.iter().flat_map(|(&(cx, cz), (_, chunk))| {
        chunk.cells.iter().enumerate().flat_map(move |(row, cells)| {
            cells
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.is_empty())
                .map(move |(column, c)| ((cx * CHUNK + column as i32, cz * CHUNK + row as i32), *c))
        })
    })
}

impl Field {
    /// The field of `world` (empty, with 1 m cells, if its rules were never spawned).
    pub fn load(world: &World) -> Field {
        let mut settings = world.get::<Settings>(EntityId::WORLD).copied().unwrap_or_default();
        if settings.cell <= 0.0 {
            settings = Settings { cell: 1.0, cloud_height: 2.0, level_tolerance: 0.75, chain_limit: 0 };
        }
        let schema = world.schema();
        let stamps = [schema.index_of::<Chunk>(), schema.index_of::<Flood>()].map(|c| world.column_stamp(c));
        let loaded = world.derived::<Loaded>();
        let mut read = loaded.0.lock().expect("no panic holds it");
        let read = match &mut *read {
            Some(read) if read.stamps == stamps => read,
            stale => stale.insert(Read::of(world, stamps)),
        };
        let clock = Clock::of(world);
        Field {
            settings,
            clock,
            loaded_clock: clock,
            chunks: read.chunks.clone(),
            survey: Some(read.survey.clone()),
            written: read.empty.clone(),
            floods: read.floods.clone(),
            flood_entities: read.flood_entities.clone(),
            flooded: false,
            drained: Vec::new(),
        }
    }

    /// Write the field back: the chunks set since loading updated, new ones spawned (in
    /// coordinate order), empty ones despawned; the floods, if any was set or drained. What was
    /// not set is the world's still, and is not written.
    pub fn store(self, world: &mut World) {
        if self.clock != self.loaded_clock {
            world.insert(EntityId::WORLD, Clock { tick: self.clock });
        }
        for at in &self.written {
            let (entity, chunk) = self.chunks[at];
            match (entity.is_none(), chunk.is_empty()) {
                (true, true) => {}
                (false, true) => {
                    world.despawn(entity);
                }
                (true, false) => {
                    let e = world.spawn();
                    world.insert(e, chunk);
                }
                (false, false) => {
                    world.insert(entity, chunk);
                }
            }
        }
        for e in self.drained {
            world.despawn(e);
        }
        if self.flooded {
            for (entity, flood) in self.flood_entities.into_iter().zip(self.floods) {
                let e = if entity.is_none() { world.spawn() } else { entity };
                world.insert(e, flood);
            }
        }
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
        self.floods.iter().any(|f| f.until != 0)
            || match &self.survey {
                Some(survey) => survey.soonest != u32::MAX,
                None => self
                    .chunks
                    .values()
                    .any(|(_, c)| c.cells.iter().flatten().any(|c| c.ground_until != 0 || c.air_until != 0)),
            }
    }

    /// Whether a cell's timer may be up now: not while the soonest of them is still to come.
    pub(crate) fn due(&self) -> bool {
        self.survey.as_ref().is_none_or(|survey| survey.soonest <= self.clock)
    }

    /// Whether a cell may hold, on either layer, a material `is` says yes to: no, where none of
    /// the materials the cells were read holding is one.
    pub fn may_hold(&self, is: impl Fn(usize) -> bool) -> bool {
        match &self.survey {
            Some(survey) => (0..256).filter(|m| survey.materials[m / 64] >> (m % 64) & 1 != 0).any(is),
            None => !self.chunks.is_empty(),
        }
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
        self.written.extend(self.chunks.keys().copied());
        self.survey = None;
        for (_, chunk) in Arc::make_mut(&mut self.chunks).values_mut() {
            for cell in chunk.cells.iter_mut().flatten() {
                back(&mut cell.ground_until);
                back(&mut cell.air_until);
            }
        }
        self.flooded = true;
        for flood in &mut self.floods {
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
    pub fn coord(&self, x: f32, z: f32) -> Coord {
        let c = self.settings.cell;
        ((x / c).floor() as i32, (z / c).floor() as i32)
    }

    /// The centre of a cell, `(x, z)`.
    pub fn centre(&self, (i, j): Coord) -> (f32, f32) {
        let c = self.settings.cell;
        ((i as f32 + 0.5) * c, (j as f32 + 0.5) * c)
    }

    fn split((i, j): Coord) -> (Coord, usize, usize) {
        ((i.div_euclid(CHUNK), j.div_euclid(CHUNK)), i.rem_euclid(CHUNK) as usize, j.rem_euclid(CHUNK) as usize)
    }

    /// A cell (empty where nothing is).
    pub fn get(&self, at: Coord) -> Cell {
        let (chunk, column, row) = Self::split(at);
        self.chunks.get(&chunk).map_or_else(Cell::default, |(_, c)| c.cells[row][column])
    }

    /// Whether any cell from `lo` to `hi` (both inclusive, `lo` no higher than `hi`) may hold
    /// anything: whether the field has a chunk there.
    pub fn holds(&self, lo: Coord, hi: Coord) -> bool {
        if self.chunks.is_empty() {
            return false;
        }
        let ((x0, z0), (x1, z1)) = (Self::split(lo).0, Self::split(hi).0);
        (x0..=x1).any(|x| self.chunks.range((x, z0)..=(x, z1)).next().is_some())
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
        let (key, column, row) = Self::split(at);
        match self.chunks.get(&key) {
            None if cell.is_empty() => return,
            Some((_, chunk)) if chunk.cells[row][column] == cell => return,
            _ => {}
        }
        self.survey = None;
        let (_, chunk) = Arc::make_mut(&mut self.chunks)
            .entry(key)
            .or_insert_with(|| (EntityId::NONE, Chunk { x: key.0, z: key.1, ..Chunk::default() }));
        chunk.cells[row][column] = cell;
        self.written.insert(key);
    }

    /// Every cell with something in it, in coordinate order (chunk by chunk, row by row).
    pub fn cells(&self) -> impl Iterator<Item = (Coord, Cell)> + '_ {
        // As they were listed when the chunks were read, while they are those; else by a walk.
        let listed = self.survey.as_ref().map(|survey| survey.cells.iter().copied());
        let walked = self.survey.is_none().then(|| walk(&self.chunks));
        listed.into_iter().flatten().chain(walked.into_iter().flatten())
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.values().all(|(_, c)| c.is_empty()) && self.floods.is_empty()
    }

    /// Every flood, by region.
    pub fn floods(&self) -> &[Flood] {
        &self.floods
    }

    /// The flood over `region`, if any.
    pub fn flood(&self, region: u32) -> Option<&Flood> {
        self.floods.binary_search_by_key(&region, |f| f.region).ok().map(|i| &self.floods[i])
    }

    /// Flood a region (replacing what flooded it before).
    pub fn set_flood(&mut self, flood: Flood) {
        self.flooded = true;
        match self.floods.binary_search_by_key(&flood.region, |f| f.region) {
            Ok(i) => self.floods[i] = flood,
            Err(i) => {
                self.floods.insert(i, flood);
                self.flood_entities.insert(i, EntityId::NONE);
            }
        }
    }

    /// The flood over `region` is gone.
    pub fn drain(&mut self, region: u32) {
        if let Ok(i) = self.floods.binary_search_by_key(&region, |f| f.region) {
            self.flooded = true;
            self.floods.remove(i);
            let e = self.flood_entities.remove(i);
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

    /// Whether any cloud with one of `tags` exists at all (a fast test before line queries).
    pub fn any_cloud_tagged(&self, defs: &Defs, tags: u32) -> bool {
        tags != 0 && self.cells().any(|(_, c)| defs.material_tags(c.air()) & tags != 0)
    }

    /// Whether the straight line from `from` to `to` passes through at least `depth` metres of
    /// cloud with any of `tags` (smoke, for sight), leaving out `margin` metres at both ends: two
    /// bodies touching inside a cloud still see each other, and a wisp or the edge of a cloud
    /// grazed does not hide what is past it. A cloud past the first half of its fade-out
    /// ([`fade_ticks`]) counts for nothing. Sampled every half cell, each sample in such a cloud
    /// counting for the stretch of line between samples.
    pub fn blocks_line(&self, defs: &Defs, tags: u32, from: Vec3, to: Vec3, margin: f32, depth: f32) -> bool {
        let delta = to - from;
        let length = delta.length();
        if tags == 0 || length <= 2.0 * margin {
            return false;
        }
        let span = length - 2.0 * margin;
        let steps = (span / (self.settings.cell * 0.5)).floor() as u32 + 1;
        let step = span / steps as f32;
        let mut count = 0u32;
        (0..=steps).any(|k| {
            let t = (margin + span * (k as f32 / steps as f32)) / length;
            let inside = self
                .air_at(from + delta * t)
                .and_then(|(_, cell)| thins(defs, tags, &cell))
                .is_some_and(|until| hides(until, self.clock));
            count += inside as u32;
            inside && deep(count, step, depth)
        })
    }

    /// The clouds with any of `tags`, gathered once for many [`Veil::blocks_line`] queries (every
    /// sight line of a tick); `None` when there are none.
    pub fn veil(&self, defs: &Defs, tags: u32) -> Option<Veil> {
        if tags == 0 {
            return None;
        }
        let cells: BTreeMap<Coord, (f32, u32)> =
            self.cells().filter_map(|(at, c)| Some((at, (c.level(), thins(defs, tags, &c)?)))).collect();
        let (&first, _) = cells.first_key_value()?;
        let (mut min, mut max) = (first, first);
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for (&(i, j), &(level, _)) in &cells {
            min = (min.0.min(i), min.1.min(j));
            max = (max.0.max(i), max.1.max(j));
            let top = level + self.settings.cloud_height;
            low = if level < low { level } else { low };
            high = if top > high { top } else { high };
        }
        let (w, h) = ((max.0 - min.0 + 1) as usize, (max.1 - min.1 + 1) as usize);
        let dense = (w * h <= DENSE_VEIL).then(|| {
            let mut levels = vec![(f32::NAN, 0); w * h];
            for (&(i, j), &cell) in &cells {
                levels[(j - min.1) as usize * w + (i - min.0) as usize] = cell;
            }
            levels
        });
        Some(Veil {
            cell: self.settings.cell,
            cloud_height: self.settings.cloud_height,
            cells,
            dense,
            min,
            max,
            low,
            high,
        })
    }
}

/// When `cell`'s cloud, if it has any of `tags`, stops hiding: the [`Clock`] reading halfway
/// through its fade-out ([`fade_ticks`]; 0: it hides until changed). None: no such cloud.
fn thins(defs: &Defs, tags: u32, cell: &Cell) -> Option<u32> {
    let material = cell.air()?;
    if defs.material_tags(Some(material)) & tags == 0 {
        return None;
    }
    if cell.air_until == 0 {
        return Some(0);
    }
    let fading = fade_ticks(defs.material_duration(material)) / 2;
    Some(cell.air_until.saturating_sub(fading).max(1))
}

/// Whether a cloud that stops hiding at clock reading `until` ([`thins`]) still hides at `now`.
#[inline]
fn hides(until: u32, now: u32) -> bool {
    until == 0 || now < until
}

/// Whether `count` samples of a line `step` metres apart are `depth` metres of cloud.
#[inline]
fn deep(count: u32, step: f32, depth: f32) -> bool {
    count as f32 * step >= depth
}

/// `x.floor() as i32`, exactly, without a call to `floorf` (see `integra_matter`'s own).
#[inline]
fn floor(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i.saturating_sub(1) } else { i }
}

/// The most cells a [`Veil`] lays out densely (a quarter of a square kilometre of metre cells).
const DENSE_VEIL: usize = 1 << 18;

/// The clouds of a field with some tags, gathered once ([`Field::veil`]): answers
/// [`Field::blocks_line`] for those tags exactly (the same samples, the same test), without
/// looking a cell up for samples that lie outside every such cloud. Bounds clip the sample
/// indices using their original arithmetic, so rounding at a cloud's edge stays the same.
#[derive(Clone, Debug)]
pub struct Veil {
    cell: f32,
    cloud_height: f32,
    /// Cells with such a cloud: their surface heights, and when each stops hiding ([`thins`]).
    cells: BTreeMap<Coord, (f32, u32)>,
    /// The same over the cells' bounds, row by row (a NaN height: none), unless that is too many
    /// cells.
    dense: Option<Vec<(f32, u32)>>,
    /// Their cell bounds, and the heights their clouds span.
    min: Coord,
    max: Coord,
    low: f32,
    high: f32,
}

impl Veil {
    /// [`Field::blocks_line`] for the veil's tags, at the field's [`Clock`] reading `now`.
    pub fn blocks_line(&self, from: Vec3, to: Vec3, margin: f32, depth: f32, now: u32) -> bool {
        let delta = to - from;
        let length = delta.length();
        if length <= 2.0 * margin {
            return false;
        }
        // Samples lie on the segment (to rounding): one well clear of the clouds has none in them.
        let c = self.cell;
        let least = |a: f32, b: f32| if a < b { a } else { b };
        let most = |a: f32, b: f32| if a > b { a } else { b };
        let lo = |a: f32, b: f32| floor(least(a, b) / c) - 1;
        let hi = |a: f32, b: f32| floor(most(a, b) / c) + 1;
        if hi(from.x, to.x) < self.min.0
            || lo(from.x, to.x) > self.max.0
            || hi(from.z, to.z) < self.min.1
            || lo(from.z, to.z) > self.max.1
            || most(from.y, to.y) + 0.01 < self.low
            || least(from.y, to.y) - 0.01 > self.high
        {
            return false;
        }
        let span = length - 2.0 * margin;
        let steps = (span / (c * 0.5)).floor() as u32 + 1;
        let step = span / steps as f32;
        let mut count = 0u32;
        // The first sample is left out of the clipped range: test it with the same arithmetic as
        // any other sample, inside the bounds.
        let first = from + delta * ((margin + span * (0.0 / steps as f32)) / length);
        let at = (floor(first.x / c), floor(first.z / c));
        if first.y >= self.low
            && first.y <= self.high
            && at.0 >= self.min.0
            && at.0 <= self.max.0
            && at.1 >= self.min.1
            && at.1 <= self.max.1
            && self.blocks_at(at, first.y, now)
        {
            count += 1;
            if deep(count, step, depth) {
                return true;
            }
        }
        let Some(mut samples) = self.sample_range(from, delta, length, margin, span, steps) else { return false };
        samples.any(|k| {
            let t = (margin + span * (k as f32 / steps as f32)) / length;
            let p = from + delta * t;
            let at = (floor(p.x / c), floor(p.z / c));
            let inside = self.blocks_at(at, p.y, now);
            count += inside as u32;
            inside && deep(count, step, depth)
        })
    }

    /// Whether the point (its cell inside the veil's bounds) is in a cloud that hides at `now`.
    fn blocks_at(&self, at: Coord, y: f32, now: u32) -> bool {
        let (level, until) = match &self.dense {
            Some(levels) => {
                let w = (self.max.0 - self.min.0 + 1) as usize;
                let cell = levels[(at.1 - self.min.1) as usize * w + (at.0 - self.min.0) as usize];
                if cell.0.is_nan() {
                    return false;
                }
                cell
            }
            None => match self.cells.get(&at) {
                Some(&cell) => cell,
                None => return false,
            },
        };
        y >= level && y <= level + self.cloud_height && hides(until, now)
    }

    /// Each axis of the sampled line is monotone. Binary searches discard only indices whose
    /// exact samples fall outside the clouds' cell or height bounds; analytic ray clipping
    /// would round differently at cell edges. All returned samples are inside those bounds.
    fn sample_range(
        &self,
        from: Vec3,
        delta: Vec3,
        length: f32,
        margin: f32,
        span: f32,
        steps: u32,
    ) -> Option<std::ops::RangeInclusive<u32>> {
        let (mut first, mut last) = (1, steps);
        for axis in 0..3 {
            let (origin, direction) = (from.axis(axis), delta.axis(axis));
            let outside = |k: u32| {
                let value = origin + direction * ((margin + span * (k as f32 / steps as f32)) / length);
                match axis {
                    0 => {
                        let i = floor(value / self.cell);
                        (i < self.min.0, i > self.max.0)
                    }
                    2 => {
                        let j = floor(value / self.cell);
                        (j < self.min.1, j > self.max.1)
                    }
                    _ => (value < self.low, value > self.high),
                }
            };
            if direction == 0.0 {
                let (low, high) = outside(first);
                if low || high {
                    return None;
                }
                continue;
            }
            let before = |k| {
                let (low, high) = outside(k);
                if direction > 0.0 { low } else { high }
            };
            let after = |k| {
                let (low, high) = outside(k);
                if direction > 0.0 { high } else { low }
            };
            if after(first) || before(last) {
                return None;
            }
            if before(first) {
                let (mut lo, mut hi) = (first, last);
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if before(mid) { lo = mid + 1 } else { hi = mid }
                }
                first = lo;
            }
            if after(last) {
                let (mut lo, mut hi) = (first, last);
                while lo < hi {
                    let mid = lo + (hi - lo).div_ceil(2);
                    if after(mid) { hi = mid - 1 } else { lo = mid }
                }
                last = lo;
            }
        }
        Some(first..=last)
    }
}
