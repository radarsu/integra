//! Water standing in the ground's hollows: what a hole holds when water is poured into it, and
//! where what it cannot hold runs on.
//!
//! The ground is read as **cells** ([`CELL`] metres square, cell `(i, k)` from `(i·CELL, k·CELL)`),
//! each a [`Bed`]: the height of the ground under its middle, or a **drain** at a height (off the
//! map, or water already there: the map's own lakes), where water reaching that height runs away.
//!
//! **Pouring** ([`pour`]) is the map generator's fill and spill on a cell grid: water poured onto
//! a cell first runs down to the pit it drains into (the steepest way, cell by cell), then rises
//! there, always over the lowest edge of what it covers, until it has risen as far as its volume
//! goes, or the next step would run downhill (it **spills** there, over its rim), off the map or
//! into a lake, or it covers [`MAX_CELLS`]. What it holds is a level and the cells under it
//! ([`Wet`]); what spilled is said too, with the cell it ran into, so a game can pour it on
//! again from there (into the next hole down).
//!
//! **What is wet** at a level ([`wet`]) is every cell connected to the pit under it: the same
//! cells pouring left under water, so a world need only keep a pool's pit and level (and what
//! its ground was) to know all of it.
//!
//! Deterministic like the rest of matter: basic float operations, cells visited in an order
//! decided by height and then coordinates.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use integra_math::grid::{FOUR, Grid};
use integra_terrain::num::order_key;

/// A cell's edge, metres.
pub const CELL: f32 = 0.5;
/// The most cells one body of water covers (10,000 m²): a pour reaching it stops, like a basin
/// that evaporates below its rim.
pub const MAX_CELLS: usize = 40_000;
/// The most cells water runs down before it rests.
const MAX_DESCENT: usize = 2_000;
/// Heights closer than this are the same, metres.
const EPS: f32 = 1e-4;

/// What lies under a cell's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bed {
    /// Ground, its height.
    Ground(f32),
    /// Water reaching this height runs away here: off the map, or into water that was there.
    Drain(f32),
}

impl Bed {
    /// The height water must reach to cover or leave by it.
    pub fn height(self) -> f32 {
        match self {
            Bed::Ground(h) | Bed::Drain(h) => h,
        }
    }
}

/// The cell `(x, z)` is in.
#[inline]
pub fn cell_of(x: f32, z: f32) -> [i32; 2] {
    [crate::base::floor(x / CELL), crate::base::floor(z / CELL)]
}

/// The middle of cell `c`.
#[inline]
pub fn middle(c: [i32; 2]) -> (f32, f32) {
    ((c[0] as f32 + 0.5) * CELL, (c[1] as f32 + 0.5) * CELL)
}

/// The cells beside `c`.
#[inline]
fn beside(c: [i32; 2]) -> [[i32; 2]; 4] {
    FOUR.map(|(i, k)| [c[0] + i, c[1] + k])
}

/// Cells of the ground, each read once, however often and at however many levels water is asked
/// over it.
struct Beds<B> {
    bed: B,
    /// Which of `cells` a cell is.
    of: Grid,
    cells: Vec<([i32; 2], Bed)>,
    /// The last flood ([`Beds::flood`]) that reached each of `cells`, and how many there were.
    reached: Vec<u32>,
    floods: u32,
}

impl<B: Fn([i32; 2]) -> Bed> Beds<B> {
    fn new(bed: B) -> Beds<B> {
        Beds { bed, of: Grid::default(), cells: Vec::new(), reached: Vec::new(), floods: 0 }
    }

    /// Cell `c`, read if it was not.
    fn cell(&mut self, c: [i32; 2]) -> usize {
        match self.of.get((c[0], c[1])) {
            Some(n) => n as usize,
            None => self.read(c),
        }
    }

    /// The height of cell `c`'s bed.
    fn height(&mut self, c: [i32; 2]) -> f32 {
        let n = self.cell(c);
        self.cells[n].1.height()
    }

    fn read(&mut self, c: [i32; 2]) -> usize {
        let n = self.cells.len();
        self.of.insert((c[0], c[1]), n as u32);
        self.cells.push((c, (self.bed)(c)));
        self.reached.push(0);
        n
    }

    /// The cells beside cell `n`, in the order of [`FOUR`], `None` for those not read yet.
    #[inline]
    fn around(&self, n: usize) -> [Option<usize>; 4] {
        let [i, k] = self.cells[n].0;
        self.of.around((i, k), &FOUR).map(|n| (n != Grid::NONE).then_some(n as usize))
    }

    /// The cells water at `level` covers, connected to `pit` ([`wet`]).
    fn flood(&mut self, pit: [i32; 2], level: f32) -> Wet {
        self.floods += 1;
        let mut under: Vec<[i32; 2]> = Vec::new();
        let mut todo: Vec<usize> = Vec::new();
        let pit = self.cell(pit);
        self.reached[pit] = self.floods;
        let lower = |bed: Bed| matches!(bed, Bed::Ground(g) if g < level);
        if lower(self.cells[pit].1) {
            todo.push(pit);
        }
        while let Some(n) = todo.pop() {
            under.push(self.cells[n].0);
            if under.len() >= MAX_CELLS {
                break;
            }
            for (known, c) in self.around(n).into_iter().zip(beside(self.cells[n].0)) {
                let n = known.unwrap_or_else(|| self.read(c));
                if std::mem::replace(&mut self.reached[n], self.floods) != self.floods && lower(self.cells[n].1) {
                    todo.push(n);
                }
            }
        }
        Wet::of(level, &under)
    }

    /// Water standing at `level` over every cell connected to `at` below it ([`stand`]).
    fn stand(&mut self, at: [i32; 2], level: f32) -> Option<Poured> {
        let wet = self.flood(at, level);
        let mut pit: Option<([i32; 2], f32)> = None;
        let mut held = 0.0f32;
        for c in wet.cells() {
            let h = self.height(c);
            held += (level - h) * CELL * CELL;
            if pit.is_none_or(|(_, p)| h < p) {
                pit = Some((c, h));
            }
        }
        let (pit, _) = pit?;
        Some(Poured { pit, wet, held, excess: 0.0, spill: None })
    }
}

/// The places of the bits set in `bits`, ascending.
fn ones(mut bits: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let at = bits.trailing_zeros();
        bits &= bits.wrapping_sub(1);
        (at < 64).then_some(at as usize)
    })
}

/// The cells under water: a bounding box of cells and which of them are wet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wet {
    /// The water's surface.
    pub level: f32,
    /// The lowest wet cell's coordinates (inclusive), and how many cells the box spans.
    pub min: [i32; 2],
    pub size: [i32; 2],
    bits: Vec<u64>,
    count: usize,
}

impl Wet {
    /// Of these cells, each once.
    fn of(level: f32, cells: &[[i32; 2]]) -> Wet {
        let Some(first) = cells.first() else { return Wet { level, ..Wet::default() } };
        let (mut lo, mut hi) = (*first, *first);
        for c in cells {
            lo = [lo[0].min(c[0]), lo[1].min(c[1])];
            hi = [hi[0].max(c[0]), hi[1].max(c[1])];
        }
        let size = [hi[0] - lo[0] + 1, hi[1] - lo[1] + 1];
        let n = (size[0] as usize) * (size[1] as usize);
        let mut bits = vec![0u64; n.div_ceil(64)];
        for c in cells {
            let at = ((c[1] - lo[1]) * size[0] + (c[0] - lo[0])) as usize;
            bits[at / 64] |= 1 << (at % 64);
        }
        Wet { level, min: lo, size, bits, count: cells.len() }
    }

    /// How many cells are wet.
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The water's surface area, m².
    pub fn area(&self) -> f32 {
        self.count as f32 * CELL * CELL
    }

    /// The wet cells' box, `[i0, k0, i1, k1]` inclusive.
    pub fn bounds(&self) -> [i32; 4] {
        [self.min[0], self.min[1], self.min[0] + self.size[0] - 1, self.min[1] + self.size[1] - 1]
    }

    /// Whether cell `c` is under water.
    #[inline]
    pub fn contains(&self, c: [i32; 2]) -> bool {
        let (dx, dz) = (c[0].wrapping_sub(self.min[0]) as u32, c[1].wrapping_sub(self.min[1]) as u32);
        if dx >= self.size[0] as u32 || dz >= self.size[1] as u32 {
            return false;
        }
        let at = dz as usize * self.size[0] as usize + dx as usize;
        self.bits[at / 64] & (1 << (at % 64)) != 0
    }

    /// Whether the water reaches a point: a wet cell's middle is one of the four around it (so
    /// the water meets the shore between cells, where the ground rises out of it).
    pub fn covers(&self, x: f32, z: f32) -> bool {
        if self.count == 0 {
            return false;
        }
        let [i, k] = cell_of(x - CELL * 0.5, z - CELL * 0.5);
        let (i1, k1) = (i.saturating_add(1), k.saturating_add(1));
        self.contains([i, k]) || self.contains([i1, k]) || self.contains([i, k1]) || self.contains([i1, k1])
    }

    /// Whether [`Wet::covers`] may hold anywhere over a rectangle (`[x0, z0, x1, z1]`, metres, its
    /// edges too): whether the box of its cells reaches the rectangle. Never no where it does.
    pub fn reaches(&self, [x0, z0, x1, z1]: [f32; 4]) -> bool {
        if self.count == 0 {
            return false;
        }
        // The cells `covers` looks at for a point are `cell_of` of it less half a cell and the
        // next one each way, and `cell_of` never goes down as its point goes up.
        let [i0, k0] = cell_of(x0 - CELL * 0.5, z0 - CELL * 0.5);
        let [i1, k1] = cell_of(x1 - CELL * 0.5, z1 - CELL * 0.5);
        let [i, k] = self.min;
        let [w, h] = self.size;
        i1.saturating_add(1) >= i && i0 < i + w && k1.saturating_add(1) >= k && k0 < k + h
    }

    /// Every wet cell, row by row.
    pub fn cells(&self) -> impl Iterator<Item = [i32; 2]> + '_ {
        let ([i, k], width) = (self.min, self.size[0]);
        self.bits.iter().enumerate().flat_map(move |(word, &bits)| {
            ones(bits).map(move |bit| {
                let at = word * 64 + bit;
                [i + (at % width as usize) as i32, k + (at / width as usize) as i32]
            })
        })
    }

    /// Whether any cell is wet in both.
    pub fn overlaps(&self, other: &Wet) -> bool {
        if self.count == 0 || other.count == 0 {
            return false;
        }
        let (a, b) = (self.bounds(), other.bounds());
        let (i0, k0, i1, k1) = (a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3]));
        (k0..=k1).any(|k| (i0..=i1).any(|i| self.contains([i, k]) && other.contains([i, k])))
    }
}

/// What a pour left: see the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct Poured {
    /// The pit the water ran down into, which it rose from.
    pub pit: [i32; 2],
    /// What it covers, at its level.
    pub wet: Wet,
    /// The volume it holds, m³.
    pub held: f32,
    /// What it could not hold, m³, and the cell it ran on into (none for a drain, the map's
    /// edge or [`MAX_CELLS`]: gone).
    pub excess: f32,
    pub spill: Option<[i32; 2]>,
}

/// Where water poured onto cell `at` comes to rest: the pit it runs down into, or `None` if it
/// runs into a drain.
pub fn descend(bed: impl Fn([i32; 2]) -> Bed, at: [i32; 2]) -> Option<[i32; 2]> {
    let Bed::Ground(mut h) = bed(at) else { return None };
    let mut c = at;
    for _ in 0..MAX_DESCENT {
        let mut next: Option<([i32; 2], Bed)> = None;
        for n in beside(c) {
            let b = bed(n);
            if b.height() < h - EPS && next.is_none_or(|(_, m)| b.height() < m.height()) {
                next = Some((n, b));
            }
        }
        match next {
            Some((_, Bed::Drain(_))) => return None,
            Some((n, Bed::Ground(g))) => {
                c = n;
                h = g;
            }
            None => return Some(c),
        }
    }
    Some(c)
}

/// Pour `volume` m³ of water onto cell `at` (`f32::INFINITY`: as much as the hole holds, up to
/// its rim): see the module docs. `None` if it runs into a drain at once.
pub fn pour(bed: impl Fn([i32; 2]) -> Bed, at: [i32; 2], volume: f32) -> Option<Poured> {
    let pit = descend(&bed, at)?;
    let Bed::Ground(bottom) = bed(pit) else { return None };
    let area = CELL * CELL;
    let mut level = bottom;
    let mut held = 0.0f32;
    // The cells beside the water, the lowest first and then by their coordinates (each with its
    // place among those read), and what is covered, with its ground's height. A cell is beside
    // the water from when it is first read.
    let mut beds = Beds::new(bed);
    let mut shore: BinaryHeap<Reverse<(u32, [i32; 2], usize)>> = BinaryHeap::new();
    let mut floors: Vec<([i32; 2], f32)> = vec![(pit, bottom)];
    let mut last = beds.read(pit);
    let mut excess = 0.0;
    let mut spill = None;
    loop {
        for (known, c) in beds.around(last).into_iter().zip(beside(beds.cells[last].0)) {
            if known.is_none() {
                let n = beds.read(c);
                shore.push(Reverse((order_key(beds.cells[n].1.height()), c, n)));
            }
        }
        let Some(Reverse((_, c, next))) = shore.pop() else { break };
        let b = beds.cells[next].1;
        let h = b.height();
        if h < level - EPS {
            // Downhill of the rim: what is left runs on from here (or away, into a drain).
            excess = (volume - held).max(0.0);
            spill = matches!(b, Bed::Ground(_)).then_some(c);
            break;
        }
        let n = floors.len() as f32;
        let need = (h - level) * n * area;
        if held + need >= volume {
            let rise = (volume - held) / (n * area);
            level = if level + rise < h { level + rise } else { h };
            held = volume;
            break;
        }
        held += need;
        level = if h > level { h } else { level };
        if matches!(b, Bed::Drain(_)) || floors.len() >= MAX_CELLS {
            excess = (volume - held).max(0.0);
            break;
        }
        floors.push((c, h));
        last = next;
    }
    // Under water: the cells lower than the level (the rim's own are dry).
    let under: Vec<[i32; 2]> = floors.iter().filter(|(_, f)| *f < level).map(|(c, _)| *c).collect();
    let excess = if excess.is_finite() { excess } else { 0.0 };
    Some(Poured { pit, wet: Wet::of(level, &under), held, excess, spill })
}

/// Water standing at `level` over every cell connected to `at` below it ([`wet`]): what a lake
/// beside a hole fills it with, all of it level with the lake however many hollows it covers.
/// Its pit is the lowest cell under it. `None` if `at` is not below `level`.
pub fn stand(bed: impl Fn([i32; 2]) -> Bed, at: [i32; 2], level: f32) -> Option<Poured> {
    Beds::new(bed).stand(at, level)
}

/// `volume` m³ of water standing level over the cells connected to `at` below it, never above
/// `top`: one body of water however many hollows it spreads over (unlike [`pour`], which stops
/// at the first rim it crosses into a lower one), so what a lake of the map holds is a pool too.
/// What it cannot hold is its excess: over `top`, or over a rim beyond which lies more than it
/// has left to fill (it spills there: the lowest cell past the rim, for a game to pour it on
/// from). `None` if `at` is not below `top`.
pub fn settle(bed: impl Fn([i32; 2]) -> Bed, at: [i32; 2], top: f32, volume: f32) -> Option<Poured> {
    let mut beds = Beds::new(bed);
    let full = beds.stand(at, top)?;
    if full.held <= volume {
        return Some(Poured { excess: volume - full.held, ..full });
    }
    let (mut lo, mut hi) = (beds.height(at), top);
    let mut best: Option<Poured> = None;
    for _ in 0..SETTLE_STEPS {
        let mid = (lo + hi) * 0.5;
        match beds.stand(at, mid) {
            Some(p) if p.held <= volume => {
                lo = mid;
                best = Some(p);
            }
            _ => hi = mid,
        }
    }
    let best = best?;
    // Short of what it has: it rose to a rim and what lies past it is more than is left.
    let past = if volume - best.held > EPS { beds.stand(at, hi) } else { None };
    let spill = past.and_then(|past| {
        let beyond = past.wet.cells().filter(|c| !best.wet.contains(*c)).map(|c| (c, beds.height(c)));
        beyond.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(c, _)| c)
    });
    Some(Poured { excess: volume - best.held, spill, ..best })
}

/// How many halvings [`settle`] finds a level in (a millimetre in 20 m).
const SETTLE_STEPS: usize = 16;

/// Whether water `wet` lies level with a drain beside it (a lake of the map it is joined to).
pub fn joined(bed: impl Fn([i32; 2]) -> Bed, wet: &Wet) -> bool {
    wet.cells().flat_map(beside).any(|c| {
        // (Water covers no drain.)
        !wet.contains(c) && matches!(bed(c), Bed::Drain(h) if (h - wet.level).abs() <= EPS)
    })
}

/// The cells water at `level` covers, connected to `pit` (see the module docs): empty if the pit
/// is not under it.
pub fn wet(bed: impl Fn([i32; 2]) -> Bed, pit: [i32; 2], level: f32) -> Wet {
    Beds::new(bed).flood(pit, level)
}
