//! Habitat: what the land offers the scatter, read once per land, so that props stand where
//! nature would put them rather than wherever a zone's density allows. The scatter feeds
//! collision, so this is rules geometry: it follows [`crate::num`] (basic IEEE operations, `sqrt`
//! and comparisons; sorts by a total order; no hash maps).
//!
//! Most of it lies on a coarse grid ([`CELL`] metres, its samples on the land's own), each sample
//! standing for the block of the land's samples round it:
//!
//! - **Fall** (talus): blocks break off steep ground and roll down the fall line until the ground
//!   is gentler than their angle of repose, then come to rest, the most near the foot and fewer
//!   farther out. From the highest sample down, each whose block holds ground at least `from`
//!   steep (rise/run) sheds the drop to its steepest lower neighbour, and passes what it sheds and
//!   what reached it to its lower neighbours by the square of their slope, so it gathers in
//!   chutes and fans out below them. Wherever the ground is gentler than `repose`, a share comes
//!   to rest (all of it in still water or a hollow), so that over flat ground about two in three
//!   stop within `runout` metres. What rests is read as the metres of face shed onto a spot, and the mean distance it
//!   ran past the foot (what sorts blocks by size).
//! - **Beds**: the most area drained through any sample of a block and its neighbours: a
//!   stream's bed and its banks.
//! - **Above**: the height over the lowest ground within [`FLOOR_REACH`]: 0 on a valley's floor,
//!   a mesa's height on its top, a ridge's over the valleys either side.
//!
//! And on the land's own grid, **settled**: the distance off whatever a settlement built.

use crate::Land;
use crate::ecology::bilinear;
use crate::grid::{Frame, Grid};
use crate::num::{clamp01, max, min, order_key};
use crate::recipe::{Fall, Recipe};
use crate::water;

/// Side of the coarse grid's cells, metres (the land's own where that is coarser).
pub const CELL: f32 = 4.0;
/// How far round a spot its floor is looked for, metres ([`Habitat::above`]).
pub const FLOOR_REACH: f32 = 60.0;

/// A sample's eight neighbours: steps across and down, and the distance in cells.
const NEIGHBOURS: [(isize, isize, f32); 8] = [
    (-1, 0, 1.0),
    (1, 0, 1.0),
    (0, -1, 1.0),
    (0, 1, 1.0),
    (-1, -1, std::f32::consts::SQRT_2),
    (1, -1, std::f32::consts::SQRT_2),
    (-1, 1, std::f32::consts::SQRT_2),
    (1, 1, std::f32::consts::SQRT_2),
];

/// The fields of one land that its recipe's scatter layers ask for, each made once.
pub struct Habitat {
    /// The coarse grid: its samples are every `step`th of the land's.
    frame: Frame,
    /// Mean ground height of each block, metres.
    height: Grid<f32>,
    /// Whether any of a block's samples is under a lake.
    wet: Vec<bool>,
    /// The steepest of a block's samples (rise/run).
    steep: Vec<f32>,
    /// Coarse samples from the lowest to the highest (index breaking ties).
    order: Vec<u32>,
    above: Option<Grid<f32>>,
    beds: Option<Grid<f32>>,
    /// The land's lowest ground and its range, metres.
    low: f32,
    range: f32,
    /// What came to rest, by the numbers `[from, repose, runout]` (as bits) it fell by.
    falls: Vec<([u32; 3], Fallen)>,
    /// Distance off what a settlement built, metres, on the land's own grid.
    settled: Option<Vec<f32>>,
}

/// Rock come to rest over the coarse grid.
struct Fallen {
    /// Metres of face shed onto each sample.
    face: Grid<f32>,
    /// Mean distance what rests there ran past the foot, metres.
    travel: Grid<f32>,
}

impl Habitat {
    /// The fields `recipe`'s scatter layers ask of `land`, with `blocked` what a settlement built
    /// (when given).
    pub fn new(land: &Land, recipe: &Recipe, blocked: Option<&Grid<bool>>) -> Habitat {
        let layers = &recipe.scatter;
        let fine = land.ground.frame;
        let step = ((CELL / fine.cell).round() as usize).max(1);
        let frame = Frame {
            origin: fine.origin,
            cell: fine.cell * step as f32,
            nx: (fine.nx - 1).div_ceil(step) + 1,
            nz: (fine.nz - 1).div_ceil(step) + 1,
        };
        let coarse = layers
            .iter()
            .any(|l| l.fall.is_some() || l.niche.as_ref().is_some_and(|n| n.above.is_some() || n.drained.is_some()));
        let wants_beds = layers.iter().any(|l| {
            l.fall.as_ref().is_some_and(|f| f.beds.is_some()) || l.niche.as_ref().is_some_and(|n| n.drained.is_some())
        });
        let wants_above = layers.iter().any(|l| l.niche.as_ref().is_some_and(|n| n.above.is_some()));
        let (low, range) = if layers.iter().any(|l| l.niche.as_ref().is_some_and(|n| n.height.is_some())) {
            let (low, high) = land.ground.range();
            (low, max(high - low, 1e-3))
        } else {
            (0.0, 1.0)
        };
        let mut habitat = Habitat {
            frame,
            height: Grid::new(0, 0, 0.0),
            wet: Vec::new(),
            steep: Vec::new(),
            order: Vec::new(),
            above: None,
            beds: None,
            low,
            range,
            falls: Vec::new(),
            settled: None,
        };
        if coarse {
            habitat.blocks(land, step, wants_beds);
            if wants_above {
                habitat.above = Some(habitat.floor());
            }
            if layers.iter().any(|l| l.fall.is_some()) {
                habitat.order = by_height(&habitat.height.data);
            }
            for f in layers.iter().filter_map(|l| l.fall.as_ref()) {
                let key = Habitat::key(f);
                if !habitat.falls.iter().any(|(k, _)| *k == key) {
                    let fallen = habitat.fall(f);
                    habitat.falls.push((key, fallen));
                }
            }
        }
        if let Some(blocked) = blocked
            && layers.iter().any(|l| l.settled > 0.0)
        {
            habitat.settled = Some(water::distance(blocked.nx, blocked.nz, &blocked.data, fine.cell));
        }
        habitat
    }

    fn key(f: &Fall) -> [u32; 3] {
        [f.from.to_bits(), f.repose.to_bits(), f.runout.to_bits()]
    }

    /// Each block's mean height and whether it is wet, and (`beds`) the most area drained through
    /// a block or its neighbours.
    fn blocks(&mut self, land: &Land, step: usize, beds: bool) {
        let fine = land.ground.frame;
        let (nx, nz) = (self.frame.nx, self.frame.nz);
        let (heights, lake, flow) = (&land.ground.heights.data, &land.hydrology.lake.data, &land.hydrology.flow.data);
        let slope = &land.slope.data;
        let mut height = Grid::new(nx, nz, 0.0f32);
        let mut wet = vec![false; nx * nz];
        let mut steep = vec![0.0f32; nx * nz];
        let mut drained = vec![0.0f32; if beds { nx * nz } else { 0 }];
        let half = step / 2;
        for cj in 0..nz {
            let j0 = (cj * step).saturating_sub(half).min(fine.nz - 1);
            let j1 = (cj * step + step - half).min(fine.nz).max(j0 + 1);
            for ci in 0..nx {
                let i0 = (ci * step).saturating_sub(half).min(fine.nx - 1);
                let i1 = (ci * step + step - half).min(fine.nx).max(i0 + 1);
                let (mut sum, mut any, mut most, mut steepest) = (0.0f32, false, 0.0f32, 0.0f32);
                for j in j0..j1 {
                    let row = j * fine.nx;
                    for k in row + i0..row + i1 {
                        sum += heights[k];
                        any |= lake[k] != 0;
                        steepest = max(steepest, slope[k]);
                    }
                    if beds {
                        for &f in &flow[row + i0..row + i1] {
                            most = max(most, f);
                        }
                    }
                }
                let c = cj * nx + ci;
                height.data[c] = sum / ((j1 - j0) * (i1 - i0)) as f32;
                wet[c] = any;
                steep[c] = steepest;
                if beds {
                    drained[c] = most;
                }
            }
        }
        if beds {
            // A bed and its banks: the most of a block and its eight neighbours (across, then down).
            let mut across = vec![0.0f32; nx * nz];
            for j in 0..nz {
                for i in 0..nx {
                    let k = j * nx + i;
                    let mut most = drained[k];
                    if i > 0 {
                        most = max(most, drained[k - 1]);
                    }
                    if i + 1 < nx {
                        most = max(most, drained[k + 1]);
                    }
                    across[k] = most;
                }
            }
            let mut spread = Grid::new(nx, nz, 0.0f32);
            for j in 0..nz {
                for i in 0..nx {
                    let k = j * nx + i;
                    let mut most = across[k];
                    if j > 0 {
                        most = max(most, across[k - nx]);
                    }
                    if j + 1 < nz {
                        most = max(most, across[k + nx]);
                    }
                    spread.data[k] = most;
                }
            }
            self.beds = Some(spread);
        }
        self.height = height;
        self.wet = wet;
        self.steep = steep;
    }

    /// Each sample's height over the lowest ground within [`FLOOR_REACH`] (a square: across its
    /// rows, then its columns).
    fn floor(&self) -> Grid<f32> {
        let (nx, nz) = (self.frame.nx, self.frame.nz);
        let r = ((FLOOR_REACH / self.frame.cell).round() as usize).max(1);
        Grid { nx, nz, data: above_floor(&self.height.data, nx, nz, r) }
    }
}

/// How far each sample of `heights` (`nx` by `nz`, rows of `nx`) stands above the lowest within
/// `r` samples of it (a square), metres: 0 on a floor, a mesa's height on its top.
pub(crate) fn above_floor(heights: &[f32], nx: usize, nz: usize, r: usize) -> Vec<f32> {
    let mut rows = vec![0.0f32; nx * nz];
    let (mut line, mut low) = (Vec::new(), Vec::new());
    for j in 0..nz {
        line.clear();
        line.extend_from_slice(&heights[j * nx..(j + 1) * nx]);
        window_min(&line, r, &mut low);
        rows[j * nx..(j + 1) * nx].copy_from_slice(&low);
    }
    let mut above = vec![0.0f32; nx * nz];
    for i in 0..nx {
        line.clear();
        line.extend((0..nz).map(|j| rows[j * nx + i]));
        window_min(&line, r, &mut low);
        for (j, &lowest) in low.iter().enumerate() {
            above[j * nx + i] = heights[j * nx + i] - lowest;
        }
    }
    above
}

/// The least of `line` within `r` of each place (`[i - r, i + r]`, cut at its ends), into `out`:
/// van Herk and Gil-Werman's running minimum, three comparisons a place whatever `r`. The line is
/// cut into blocks of the window's width; a window is the end of one block and the start of the
/// next, so its least is the least of the minimum from its start to its block's end and the
/// minimum from the next block's start to its end.
fn window_min(line: &[f32], r: usize, out: &mut Vec<f32>) {
    let m = line.len();
    let w = 2 * r + 1;
    let mut ahead = line.to_vec();
    let mut behind = line.to_vec();
    for i in 1..m {
        if i % w != 0 {
            ahead[i] = min(ahead[i - 1], line[i]);
        }
    }
    for i in (0..m.saturating_sub(1)).rev() {
        if i % w != w - 1 {
            behind[i] = min(behind[i + 1], line[i]);
        }
    }
    out.clear();
    out.extend((0..m).map(|i| {
        let (a, b) = (i.saturating_sub(r), (i + r).min(m - 1));
        if a / w == b / w {
            // Within one block (only at the line's ends, where the window is cut): the minimum
            // from a block's start, or to its end, covers it exactly.
            if a % w == 0 { ahead[b] } else { behind[a] }
        } else {
            min(behind[a], ahead[b])
        }
    }));
}

impl Habitat {
    /// Where rock falling by `f` comes to rest (see the module's docs).
    fn fall(&self, f: &Fall) -> Fallen {
        let (nx, nz) = (self.frame.nx, self.frame.nz);
        let n = nx * nz;
        let c = self.frame.cell;
        let h = &self.height.data;
        // What reaches each sample and the sum of how far each share of it ran past the foot.
        let mut carried = vec![0.0f32; n];
        let mut ran = vec![0.0f32; n];
        let mut face = Grid::new(nx, nz, 0.0f32);
        let mut travel = Grid::new(nx, nz, 0.0f32);
        let keep = c / f.runout;
        for &k in self.order.iter().rev() {
            let k = k as usize;
            // Nothing to pass on and nothing to shed: the gentle ground nothing reaches.
            if carried[k] <= 0.0 && self.steep[k] < f.from {
                continue;
            }
            let (i, j) = ((k % nx) as isize, (k / nx) as isize);
            // Lower neighbours and their slopes; the steepest and its drop.
            let mut lower = [(0usize, 0.0f32, 0.0f32); 8];
            let (mut count, mut steepest, mut drop) = (0, 0.0f32, 0.0f32);
            for (di, dj, cells) in NEIGHBOURS {
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= nx as isize || b >= nz as isize {
                    continue;
                }
                let m = b as usize * nx + a as usize;
                let d = h[k] - h[m];
                if d > 0.0 {
                    let length = cells * c;
                    let s = d / length;
                    lower[count] = (m, s, length);
                    count += 1;
                    if s > steepest {
                        steepest = s;
                        drop = d;
                    }
                }
            }
            if self.steep[k] >= f.from {
                carried[k] += drop;
            }
            let here = carried[k];
            if here <= 0.0 {
                continue;
            }
            let stop = if self.wet[k] || count == 0 {
                1.0
            } else if steepest >= f.repose {
                0.0
            } else {
                clamp01(keep * (1.0 - steepest / f.repose))
            };
            face.data[k] = here * stop;
            travel.data[k] = ran[k] * stop;
            let on = here * (1.0 - stop);
            if on <= 0.0 {
                continue;
            }
            // On to the lower neighbours by the square of their slope.
            let mut total = 0.0f32;
            for &(_, s, _) in &lower[..count] {
                total += s * s;
            }
            let run = ran[k] * (1.0 - stop);
            let gentle = steepest < f.repose;
            for &(m, s, length) in &lower[..count] {
                let share = s * s / total;
                carried[m] += on * share;
                ran[m] += (run + if gentle { on * length } else { 0.0 }) * share;
            }
        }
        // As metres of face shed onto a spot (over flat ground, a share `keep` of what passes
        // rests at each sample), and the mean distance run.
        for k in 0..n {
            let rested = face.data[k];
            travel.data[k] = if rested > 0.0 { travel.data[k] / rested } else { 0.0 };
            face.data[k] = rested / keep;
        }
        Fallen { face, travel }
    }

    /// Metres of face fallen by `f` shed onto a point, and how far what rests there ran past the
    /// foot, metres. Nothing without the field (a layer the habitat was not made for).
    pub fn fallen(&self, f: &Fall, x: f32, z: f32) -> (f32, f32) {
        let key = Habitat::key(f);
        match self.falls.iter().find(|(k, _)| *k == key) {
            Some((_, fallen)) => {
                (bilinear(&self.frame, &fallen.face, x, z), bilinear(&self.frame, &fallen.travel, x, z))
            }
            None => (0.0, 0.0),
        }
    }

    /// Area drained by the stream bed nearest a point within a block or so, m² (0 without the
    /// field).
    pub fn drained(&self, x: f32, z: f32) -> f32 {
        self.beds.as_ref().map_or(0.0, |b| bilinear(&self.frame, b, x, z))
    }

    /// Height of a point over its floor, metres (0 without the field).
    pub fn above(&self, x: f32, z: f32) -> f32 {
        self.above.as_ref().map_or(0.0, |a| bilinear(&self.frame, a, x, z))
    }

    /// A ground height as a share of the land's range (0 its lowest ground, 1 its highest).
    pub fn height_share(&self, height: f32) -> f32 {
        (height - self.low) / self.range
    }

    /// Distance from sample `k` of the land's grid to whatever a settlement built, metres
    /// (unbounded without it).
    pub fn settled(&self, k: usize) -> f32 {
        self.settled.as_ref().map_or(f32::MAX, |d| d[k])
    }
}

/// The indices of `heights` from the lowest to the highest, ties by index: a stable radix sort of
/// their order keys ([`order_key`]), four passes of a byte each.
fn by_height(heights: &[f32]) -> Vec<u32> {
    let keys: Vec<u32> = heights.iter().map(|&h| order_key(h)).collect();
    let mut order: Vec<u32> = (0..heights.len() as u32).collect();
    let mut next = vec![0u32; heights.len()];
    for shift in [0, 8, 16, 24] {
        let mut start = [0usize; 257];
        for &k in &order {
            start[((keys[k as usize] >> shift) & 0xff) as usize + 1] += 1;
        }
        for b in 1..257 {
            start[b] += start[b - 1];
        }
        for &k in &order {
            let b = ((keys[k as usize] >> shift) & 0xff) as usize;
            next[start[b]] = k;
            start[b] += 1;
        }
        std::mem::swap(&mut order, &mut next);
    }
    order
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_running_minimum_is_the_least_within_reach() {
        let mut out = Vec::new();
        for m in [1usize, 2, 5, 13, 40] {
            let line: Vec<f32> = (0..m).map(|i| ((i * 7919) % 31) as f32 - 15.0).collect();
            for r in [1usize, 2, 3, 7, 50] {
                window_min(&line, r, &mut out);
                for (i, &got) in out.iter().enumerate() {
                    let (lo, hi) = (i.saturating_sub(r), (i + r).min(m - 1));
                    let least = line[lo..=hi].iter().fold(f32::MAX, |a, &b| min(a, b));
                    assert_eq!(got, least, "{m} long, reach {r}, at {i}");
                }
            }
        }
    }

    #[test]
    fn heights_are_ordered_lowest_first_ties_by_index() {
        let heights = [3.0, -1.0, 3.0, 0.0, -0.0, 2.5, -7.25, 1e6, -1e6, 3.0, 0.0];
        let mut sorted: Vec<u32> = (0..heights.len() as u32).collect();
        sorted.sort_by_key(|&k| (order_key(heights[k as usize]), k));
        assert_eq!(by_height(&heights), sorted);
    }

    /// A plateau, a face 27 m high and gentle ground below it, on a coarse grid of its own.
    fn below_a_face() -> Habitat {
        let (nx, nz) = (40, 6);
        let frame = Frame { origin: [0.0, 0.0], cell: 4.0, nx, nz };
        let mut height = Grid::new(nx, nz, 0.0f32);
        let mut steep = vec![0.0f32; nx * nz];
        for j in 0..nz {
            for i in 0..nx {
                let h = match i {
                    0..=9 => 30.0,
                    10..=12 => 30.0 - (i - 9) as f32 * 9.0,
                    _ => 3.0 - (i - 12) as f32 * 0.2,
                };
                height.set(i, j, h);
                steep[j * nx + i] = if (9..=12).contains(&i) { 2.25 } else { 0.05 };
            }
        }
        let order = by_height(&height.data);
        Habitat {
            frame,
            height,
            wet: vec![false; nx * nz],
            steep,
            order,
            above: None,
            beds: None,
            low: 0.0,
            range: 1.0,
            falls: Vec::new(),
            settled: None,
        }
    }

    #[test]
    fn rock_rests_below_the_face_it_fell_from_the_farthest_run_farthest() {
        let habitat = below_a_face();
        let f: Fall = serde_json::from_value(json!({ "from": 1.0, "repose": 0.6, "runout": 16 })).unwrap();
        let fallen = habitat.fall(&f);
        let row = 3;
        let face = |i: usize| fallen.face.get(i, row);
        let travel = |i: usize| fallen.travel.get(i, row);
        // Nothing on the plateau above, nothing on the face itself.
        assert!((0..=11).all(|i| face(i) == 0.0), "{:?}", (0..14).map(face).collect::<Vec<_>>());
        // Most at the foot, about the face's height there, fewer farther out.
        let most = (12..40).max_by(|&a, &b| face(a).total_cmp(&face(b))).unwrap();
        assert!(most <= 14 && face(most) > 15.0 && face(most) < 40.0, "the most, {}, at {most}", face(most));
        assert!(
            (most + 1..37).all(|i| face(i + 1) < face(i)),
            "thinning out: {:?}",
            (12..40).map(face).collect::<Vec<_>>()
        );
        assert!(face(most + 8) < face(most) * 0.25, "a few runouts on, little: {}", face(most + 8));
        // What rests farther out ran farther.
        assert!((most..38).all(|i| travel(i + 1) > travel(i)), "{:?}", (12..30).map(travel).collect::<Vec<_>>());
    }
}
