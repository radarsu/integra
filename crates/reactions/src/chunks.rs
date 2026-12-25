//! The cells of a field by where they are ([`Chunks`]): each chunk's in a row, which of them hold something as a
//! bit each, and the chunks in coordinate order, so a look through the field costs what holds something in it.

use integra_kernel::{EntityId, World};
use integra_math::grid::Grid;

use crate::field::{CHUNK, Cell, Chunk, Coord};

/// Cells per chunk.
const CELLS: usize = (CHUNK * CHUNK) as usize;

/// A set of materials, by index.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Materials([u64; 4]);

impl Materials {
    /// Hold the material of index + 1 `raw`, as a cell keeps it (0: none).
    #[inline]
    pub fn add(&mut self, raw: u8) {
        if let Some(m) = raw.checked_sub(1) {
            self.0[usize::from(m / 64)] |= 1 << (m % 64);
        }
    }

    #[inline]
    pub fn has(self, material: usize) -> bool {
        self.0.get(material / 64).is_some_and(|bits| bits >> (material % 64) & 1 != 0)
    }

    #[inline]
    pub fn meets(self, other: Materials) -> bool {
        self.0.iter().zip(other.0).any(|(a, b)| a & b != 0)
    }

    pub fn iter(self) -> impl Iterator<Item = usize> {
        self.0.into_iter().enumerate().flat_map(|(word, bits)| ones(bits).map(move |bit| word * 64 + bit))
    }
}

/// The bits set in `bits`, lowest first.
#[inline]
pub(crate) fn ones(mut bits: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let bit = bits.trailing_zeros() as usize;
        bits &= bits.wrapping_sub(1);
        (bit < 64).then_some(bit)
    })
}

/// What a look through a chunk's cells finds, kept until one is set: a step asks it instead of looking again.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Survey {
    /// The soonest timer of any cell's layer (`u32::MAX`: none is timed).
    pub soonest: u32,
    /// The materials the cells hold, on either layer.
    pub materials: Materials,
}

impl Survey {
    const EMPTY: Survey = Survey { soonest: u32::MAX, materials: Materials([0; 4]) };

    fn of(cells: &[Cell; CELLS]) -> Survey {
        // One less, wrapping, puts no timer (0) last.
        let soonest = cells
            .iter()
            .fold(u32::MAX, |s, c| s.min(c.ground_until.wrapping_sub(1)).min(c.air_until.wrapping_sub(1)));
        let mut materials = Materials::default();
        for cell in cells {
            materials.add(cell.ground);
            materials.add(cell.air);
        }
        Survey { soonest: soonest.saturating_add(1), materials }
    }

    fn join(self, other: Survey) -> Survey {
        let mut materials = self.materials;
        materials.0.iter_mut().zip(other.materials.0).for_each(|(a, b)| *a |= b);
        Survey { soonest: self.soonest.min(other.soonest), materials }
    }
}

/// Where a chunk is held.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    at: Coord,
    /// Its entity (NONE for one made since the field was read, or gone from the world).
    entity: EntityId,
    /// Which of its cells hold something: bit `row * CHUNK + column`.
    pub held: u64,
    /// Of its cells, unless one was set since (`stale`).
    pub survey: Survey,
    stale: bool,
    /// The cells may not be the world's any more.
    written: bool,
}

impl Place {
    /// Where cell `k` of it is.
    #[inline]
    pub fn cell(&self, k: usize) -> Coord {
        (self.at.0 * CHUNK + k as i32 % CHUNK, self.at.1 * CHUNK + k as i32 / CHUNK)
    }
}

/// The chunks of a field.
#[derive(Clone, Debug, Default)]
pub(crate) struct Chunks {
    /// Which place a chunk is in, by its coordinates, and the places in coordinate order (by `x`, then `z`).
    grid: Grid,
    pub order: Vec<u32>,
    pub places: Vec<Place>,
    pub cells: Vec<[Cell; CELLS]>,
    /// Whether a place's survey is stale.
    stale: bool,
    /// Whether any place was written, or was read with nothing in it (it goes when the field is stored).
    written: bool,
    /// Whether two entities were read for one place (a rewind that kept some of a field): the one not held is
    /// what is there once the other is gone.
    doubled: bool,
}

/// A cell's chunk, and its place there.
#[inline]
fn split((i, j): Coord) -> (Coord, usize) {
    ((i.div_euclid(CHUNK), j.div_euclid(CHUNK)), (j.rem_euclid(CHUNK) * CHUNK + i.rem_euclid(CHUNK)) as usize)
}

impl Chunks {
    /// Those of `world`.
    pub fn of(world: &World) -> Chunks {
        let mut chunks = Chunks::default();
        for (entity, chunk) in world.iter::<Chunk>() {
            let at = (chunk.x, chunk.z);
            let p = match chunks.grid.get(at) {
                Some(p) => {
                    chunks.doubled = true;
                    p as usize
                }
                None => chunks.open(at),
            };
            let cells: &[Cell] = chunk.cells.as_flattened();
            chunks.cells[p].copy_from_slice(cells);
            let held = (0..CELLS).fold(0, |held, k| held | u64::from(!cells[k].is_empty()) << k);
            let survey = Survey::of(&chunks.cells[p]);
            chunks.places[p] = Place { at, entity, held, survey, stale: false, written: held == 0 };
        }
        chunks.written = chunks.places.iter().any(|p| p.written);
        chunks
    }

    /// A place for the chunk at `at`, which has none.
    fn open(&mut self, at: Coord) -> usize {
        let p = self.places.len();
        let n = self.order.partition_point(|&o| self.places[o as usize].at < at);
        self.order.insert(n, p as u32);
        self.grid.insert(at, p as u32);
        let (entity, survey) = (EntityId::NONE, Survey::EMPTY);
        self.places.push(Place { at, entity, held: 0, survey, stale: false, written: false });
        self.cells.push([Cell::default(); CELLS]);
        p
    }

    /// Every chunk's place and cells, in coordinate order.
    pub fn iter(&self) -> impl Iterator<Item = (&Place, &[Cell; CELLS])> {
        self.order.iter().map(|&p| (&self.places[p as usize], &self.cells[p as usize]))
    }

    /// The cell at `at` (empty where nothing is).
    #[inline]
    pub fn get(&self, at: Coord) -> Cell {
        let (chunk, k) = split(at);
        self.grid.get(chunk).map_or(Cell::default(), |p| self.cells[p as usize][k])
    }

    /// Have the cell at `at` be `cell`, which is another than is there.
    pub fn set(&mut self, at: Coord, cell: Cell) {
        let (chunk, k) = split(at);
        let p = self.grid.get(chunk).map_or_else(|| self.open(chunk), |p| p as usize);
        self.cells[p][k] = cell;
        let place = &mut self.places[p];
        place.held = place.held & !(1 << k) | u64::from(!cell.is_empty()) << k;
        (place.stale, place.written) = (true, true);
        (self.stale, self.written) = (true, true);
    }

    /// Whether any chunk a cell from `lo` to `hi` (both inclusive) is in holds anything.
    pub fn holds(&self, lo: Coord, hi: Coord) -> bool {
        let ((x0, z0), (x1, z1)) = (split(lo).0, split(hi).0);
        !self.places.is_empty()
            && (x0..=x1).any(|x| {
                (z0..=z1).any(|z| self.grid.get((x, z)).is_some_and(|p| self.places[p as usize].held != 0))
            })
    }

    pub fn is_empty(&self) -> bool {
        self.places.iter().all(|p| p.held == 0)
    }

    /// The survey of them all.
    pub fn survey(&self) -> Survey {
        let of = |(place, cells): (&Place, _)| if place.stale { Survey::of(cells) } else { place.survey };
        self.places.iter().zip(&self.cells).map(of).fold(Survey::EMPTY, Survey::join)
    }

    /// Look again through those set since they were last looked through.
    pub fn look(&mut self) {
        if !self.stale {
            return;
        }
        for (place, cells) in self.places.iter_mut().zip(&self.cells).filter(|(p, _)| p.stale) {
            place.survey = Survey::of(cells);
            place.stale = false;
        }
        self.stale = false;
    }

    /// Whether [`Chunks::look`] would find any to look through.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Have every timer be what `back` makes of it.
    pub fn retime(&mut self, back: impl Fn(&mut u32)) {
        for cell in self.cells.as_flattened_mut() {
            back(&mut cell.ground_until);
            back(&mut cell.air_until);
        }
        for place in &mut self.places {
            (place.stale, place.written) = (true, true);
        }
        (self.stale, self.written) = (true, true);
    }

    /// Whether [`Chunks::store`] has anything to write.
    pub fn is_written(&self) -> bool {
        self.written
    }

    /// Write back those set since they were read: new ones spawned (in coordinate order), empty ones despawned.
    /// Whether they are `world`'s from then on, as [`Chunks::of`] it would be, if the others were.
    pub fn store(&mut self, world: &mut World) -> bool {
        let mut gone = Vec::new();
        for &p in &self.order {
            let place = &mut self.places[p as usize];
            if !std::mem::take(&mut place.written) {
                continue;
            }
            if place.held == 0 {
                gone.extend(Some(std::mem::replace(&mut place.entity, EntityId::NONE)).filter(|e| !e.is_none()));
                continue;
            }
            if place.entity.is_none() {
                place.entity = world.spawn();
            }
            let mut chunk = Chunk { x: place.at.0, z: place.at.1, ..Chunk::default() };
            chunk.cells.as_flattened_mut().copy_from_slice(&self.cells[p as usize]);
            world.insert(place.entity, chunk);
        }
        world.despawn_many(&gone);
        self.written = false;
        // Places of chunks long gone are let go of when they are most of them.
        !self.doubled && self.places.len() <= 2 * world.count::<Chunk>() + 32
    }
}
