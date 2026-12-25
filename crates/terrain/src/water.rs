//! Where water goes and where it stays.
//!
//! **Priority flood** (Barnes et al.): starting from the map's edge, where water leaves, the
//! lowest unvisited sample is always visited next and raised to at least the level of the sample
//! it was reached from. Every hollow ends up filled to exactly the height where it would spill,
//! and the visiting order is a drainage order: each sample drains towards the one that reached
//! it, which also routes flow across flat lakes. From that:
//!
//! - **flow**: the area each sample drains, which marks valleys and streams;
//! - **shore**: the signed distance to the nearest waterline.
//!
//! **Lakes** fill and spill: from every pit (a sample lower than all its neighbours), water rises
//! sample by sample, always over the lowest edge of what it covers, until the next step would
//! run downhill (it spills there) or off the map. A lake that rises into another at the same
//! level merges with it. A lake reaching its share of the map (`max_fraction`) stops rising, the
//! way a closed basin evaporates below its rim. Lakes too small or shallow to keep water dry out,
//! but for the one pond a course may have (`shape.pond`), which is laid to hold it.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use integra_math::ease::smoothstep;
use serde::{Deserialize, Serialize};

use crate::course::River;
use crate::grid::{Grid, Heightfield};
use crate::num::{lerp, max, min, order_key};
use crate::recipe::{PathSpec, Water};

/// One body of standing water.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lake {
    /// Height of the surface, metres.
    pub level: f32,
    /// Surface area, m².
    pub area: f32,
    /// Deepest point below the surface, metres.
    pub depth: f32,
    /// Mean position of its samples, world `(x, z)`.
    pub centre: [f32; 2],
    pub samples: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hydrology {
    /// Per sample: 0 on dry ground, otherwise the lake's index + 1.
    pub lake: Grid<u16>,
    pub lakes: Vec<Lake>,
    /// Per sample: area drained through it, m².
    pub flow: Grid<f32>,
    /// Per sample: signed distance to the waterline, metres (positive on land, negative in water;
    /// very large on a map without water).
    pub shore: Grid<f32>,
}

/// Distance reported on maps without any water.
pub const FAR: f32 = 1e6;

/// Where water goes and stays on `ground`: its hollows' lakes, its sea, a river's pools and the
/// streams' (`river`, `streams`: each pool one more lake, taking its samples from any lake filled
/// there). Where standing water has come up over the course's path (`trail`) the path is raised out of
/// it on a causeway ([`crate::path::raise`]).
pub fn hydrology(
    ground: &mut Heightfield,
    water: &Water,
    river: Option<&River>,
    streams: Option<&crate::streams::Network>,
    pond: Option<&crate::pond::Pool>,
    trail: Option<(&PathSpec, &crate::path::Laid)>,
) -> Hydrology {
    let (nx, nz, n) = (ground.heights.nx, ground.heights.nz, ground.heights.len());
    let cell = ground.frame.cell;
    let cell_area = cell * cell;

    let flow = drainage(&ground.heights, cell_area, None).flow;

    let (mut lake, mut lakes, _) = fill_and_spill(ground, water);
    if let Some(level) = water.sea {
        sea(ground, level, &mut lake, &mut lakes);
    }
    if let Some(p) = pond.filter(|p| lake.data[p.middle] == 0) {
        (lake, lakes) = with_pools(ground, &lake, &lakes, &p.under, &[p.level]);
    }
    let runs = |k: usize| river.is_some_and(|r| r.pools.data[k] != 0) || streams.is_some_and(|s| s.pools.data[k] != 0);
    if let Some((spec, laid)) = trail
        && crate::path::raise(ground, laid, spec, &mut lake, &lakes, &runs)
    {
        (lake, lakes) = with_pools(ground, &lake, &lakes, &Grid::new(nx, nz, 0), &[]);
    }
    if let Some(river) = river {
        (lake, lakes) = with_pools(ground, &lake, &lakes, &river.pools, &river.levels);
    }
    if let Some(s) = streams {
        (lake, lakes) = with_pools(ground, &lake, &lakes, &s.pools, &s.levels);
    }

    let is_water: Vec<bool> = lake.data.iter().map(|&l| l != 0).collect();
    let shore = if lakes.is_empty() {
        Grid::new(nx, nz, FAR)
    } else {
        let to_water = distance(nx, nz, &is_water, cell);
        let is_land: Vec<bool> = is_water.iter().map(|w| !w).collect();
        let to_land = distance(nx, nz, &is_land, cell);
        let half = cell * 0.5;
        let data = (0..n).map(|i| if is_water[i] { -(to_land[i] - half) } else { to_water[i] - half }).collect();
        Grid { nx, nz, data }
    };

    Hydrology { lake, lakes, flow, shore }
}

/// How much of a sample terraces must cut (0..1) for its bed to be puddled whole ([`puddle`]).
const PUDDLED: f32 = 0.4;

/// Fill the beds of the lakes standing on terraced ground (`cut`, how much of each sample the terraces
/// cut, 0..1) up to `bed` metres under their level: a paddy's bed is level, its water a hand or two deep.
pub fn puddle(ground: &mut Heightfield, hydrology: &mut Hydrology, cut: &Grid<f32>, bed: f32) {
    let Hydrology { lake, lakes, .. } = hydrology;
    let mut depth = vec![0.0f32; lakes.len()];
    for (k, (&l, h)) in lake.data.iter().zip(&mut ground.heights.data).enumerate() {
        if l == 0 {
            continue;
        }
        let level = lakes[l as usize - 1].level;
        *h = max(*h, lerp(*h, level - bed, smoothstep(0.0, PUDDLED, cut.data[k])));
        depth[l as usize - 1] = max(depth[l as usize - 1], level - *h);
    }
    for (l, depth) in lakes.iter_mut().zip(depth) {
        l.depth = depth;
    }
}

/// The sea at `level`: every dry sample below it reached from the map's edge through samples below
/// it, added as one lake (see `Water::sea`).
fn sea(ground: &Heightfield, level: f32, lake: &mut Grid<u16>, lakes: &mut Vec<Lake>) {
    let heights = &ground.heights;
    let (nx, nz) = (heights.nx, heights.nz);
    let id = lakes.len() as u16 + 1;
    let wet = |index: usize, lake: &Grid<u16>| lake.data[index] == 0 && heights.data[index] < level;
    let mut stack: Vec<usize> = Vec::new();
    for index in 0..heights.len() {
        let (i, j) = heights.coords(index);
        if (i == 0 || j == 0 || i == nx - 1 || j == nz - 1) && wet(index, lake) {
            lake.data[index] = id;
            stack.push(index);
        }
    }
    let (mut samples, mut depth, mut sx, mut sz) = (0u32, 0.0f32, 0.0f32, 0.0f32);
    while let Some(index) = stack.pop() {
        let (i, j) = heights.coords(index);
        let [x, z] = ground.frame.position(i, j);
        samples += 1;
        depth = max(depth, level - heights.data[index]);
        sx += x;
        sz += z;
        for next in heights.neighbours4(index) {
            if wet(next, lake) {
                lake.data[next] = id;
                stack.push(next);
            }
        }
    }
    if samples > 0 {
        let cell = ground.frame.cell;
        let n = samples as f32;
        lakes.push(Lake { level, area: n * cell * cell, depth, centre: [sx / n, sz / n], samples });
    }
}

/// `lake` and `lakes` with a river's, the streams' or the pond's pools (`pools`: per sample, 0 or a pool's index + 1
/// into `levels`) laid over them: every sample of a pool is that pool's,
/// lakes left with no samples are dropped, and every lake is measured again.
fn with_pools(
    ground: &Heightfield,
    lake: &Grid<u16>,
    lakes: &[Lake],
    pools: &Grid<u16>,
    levels: &[f32],
) -> (Grid<u16>, Vec<Lake>) {
    let mut level: Vec<f32> = lakes.iter().map(|l| l.level).collect();
    level.extend(levels);
    let pools_count = levels.len();
    let mut label: Vec<usize> = lake.data.iter().map(|&l| l as usize).collect();
    for (k, &p) in pools.data.iter().enumerate() {
        if p != 0 {
            label[k] = lakes.len() + p as usize;
        }
    }
    let total = lakes.len() + pools_count;
    let (mut samples, mut floor) = (vec![0u32; total + 1], vec![f32::MAX; total + 1]);
    let (mut sx, mut sz) = (vec![0.0f64; total + 1], vec![0.0f64; total + 1]);
    for (k, &l) in label.iter().enumerate() {
        if l == 0 {
            continue;
        }
        let (i, j) = ground.heights.coords(k);
        let [x, z] = ground.frame.position(i, j);
        samples[l] += 1;
        floor[l] = min(floor[l], ground.heights.data[k]);
        sx[l] += x as f64;
        sz[l] += z as f64;
    }
    let mut renumber = vec![0u16; total + 1];
    let mut out = Vec::new();
    let cell_area = ground.frame.cell * ground.frame.cell;
    for l in 1..=total {
        if samples[l] == 0 || out.len() >= u16::MAX as usize - 1 {
            continue;
        }
        let n = samples[l] as f64;
        out.push(Lake {
            level: level[l - 1],
            area: samples[l] as f32 * cell_area,
            depth: level[l - 1] - floor[l],
            centre: [(sx[l] / n) as f32, (sz[l] / n) as f32],
            samples: samples[l],
        });
        renumber[l] = out.len() as u16;
    }
    let data = label.iter().map(|&l| renumber[l]).collect();
    (Grid { nx: lake.nx, nz: lake.nz, data }, out)
}

/// One growing lake while filling.
struct Filling {
    level: f32,
    cells: Vec<usize>,
    /// Merged into another (whose index this is), or still its own.
    merged: Option<usize>,
    /// Whether it rose to its rim and spills on (rather than stopping at its share of the map).
    spills: bool,
}

/// The lowest edge of a filling lake: samples around it, keyed by the height water must reach
/// to cover them (the ground, or another lake's surface).
struct Boundary<'a> {
    id: usize,
    heap: &'a mut BinaryHeap<Reverse<(u32, u32)>>,
    queued: &'a mut [u32],
}

impl Boundary<'_> {
    fn around(&mut self, cell: usize, heights: &Grid<f32>, owner: &[u32], fills: &[Filling]) {
        for (next, _) in heights.neighbours8(cell) {
            if owner[next] == self.id as u32 || self.queued[next] == self.id as u32 {
                continue;
            }
            self.queued[next] = self.id as u32;
            let mut height = heights.data[next];
            if owner[next] != u32::MAX {
                height = max(height, fills[root(fills, owner[next] as usize)].level);
            }
            self.heap.push(Reverse((order_key(height), next as u32)));
        }
    }
}

fn root(fills: &[Filling], mut id: usize) -> usize {
    while let Some(next) = fills[id].merged {
        id = next;
    }
    id
}

/// Lakes by fill-and-spill from every pit (see the module docs), and whether each kept lake rose to
/// its rim and spills on (false: it stopped at its share of the map, its water evaporating).
pub(crate) fn fill_and_spill(ground: &Heightfield, water: &Water) -> (Grid<u16>, Vec<Lake>, Vec<bool>) {
    const NONE: u32 = u32::MAX;
    /// Levels this close count as one water surface.
    const SAME: f32 = 1e-4;
    let heights = &ground.heights;
    let h = &heights.data;
    let (nx, nz, n) = (heights.nx, heights.nz, heights.len());
    let cell_area = ground.frame.cell * ground.frame.cell;
    let cap = ((water.max_fraction * n as f32) as usize).max(1);
    let on_edge = |index: usize| {
        let (i, j) = heights.coords(index);
        i == 0 || j == 0 || i == nx - 1 || j == nz - 1
    };
    // Pits, lowest first: interior samples below all neighbours (ties broken by index).
    let below = |a: usize, b: usize| (order_key(h[a]), a) < (order_key(h[b]), b);
    let mut pits: Vec<usize> =
        (0..n).filter(|&i| !on_edge(i) && heights.neighbours8(i).all(|(j, _)| below(i, j))).collect();
    pits.sort_by_key(|&i| (order_key(h[i]), i));

    let mut owner = vec![NONE; n];
    let mut queued = vec![NONE; n];
    let mut fills: Vec<Filling> = Vec::new();
    for pit in pits {
        if owner[pit] != NONE {
            continue;
        }
        let id = fills.len();
        fills.push(Filling { level: h[pit], cells: vec![pit], merged: None, spills: false });
        owner[pit] = id as u32;
        let mut heap = BinaryHeap::new();
        let mut boundary = Boundary { id, heap: &mut heap, queued: &mut queued };
        boundary.around(pit, heights, &owner, &fills);
        while let Some(Reverse((_, next))) = boundary.heap.pop() {
            let next = next as usize;
            if owner[next] == id as u32 {
                continue;
            }
            let level = fills[id].level;
            if owner[next] != NONE {
                // Another lake's water: its surface is the height here.
                let other = root(&fills, owner[next] as usize);
                if fills[other].level < level - SAME {
                    fills[id].spills = true;
                    break; // it spills down into a lower lake
                }
                // Risen to a neighbour's surface: one lake from here on.
                fills[id].level = max(level, fills[other].level);
                let cells = std::mem::take(&mut fills[other].cells);
                fills[other].merged = Some(id);
                for &c in &cells {
                    owner[c] = id as u32;
                }
                for &c in &cells {
                    boundary.around(c, heights, &owner, &fills);
                }
                fills[id].cells.extend(cells);
                if fills[id].cells.len() >= cap {
                    break;
                }
                continue;
            }
            if on_edge(next) || h[next] < level {
                fills[id].spills = true;
                break; // it spills: downhill, or off the map
            }
            fills[id].level = h[next];
            fills[id].cells.push(next);
            owner[next] = id as u32;
            if fills[id].cells.len() >= cap {
                break; // as large as it may grow: it evaporates as fast as it fills
            }
            boundary.around(next, heights, &owner, &fills);
        }
    }

    let mut lake = Grid::new(nx, nz, 0u16);
    let mut lakes = Vec::new();
    let mut spills = Vec::new();
    for fill in fills.iter().filter(|f| f.merged.is_none()) {
        let wet: Vec<usize> = fill.cells.iter().copied().filter(|&c| h[c] < fill.level).collect();
        let floor = wet.iter().fold(f32::MAX, |m, &c| min(m, h[c]));
        let area = wet.len() as f32 * cell_area;
        if wet.is_empty() || area < water.min_area || fill.level - floor < water.min_depth {
            continue;
        }
        if lakes.len() >= u16::MAX as usize - 1 {
            break;
        }
        let (mut sx, mut sz) = (0.0f64, 0.0f64);
        for &c in &wet {
            let (a, b) = heights.coords(c);
            let [x, z] = ground.frame.position(a, b);
            sx += x as f64;
            sz += z as f64;
        }
        lakes.push(Lake {
            level: fill.level,
            area,
            depth: fill.level - floor,
            centre: [(sx / wet.len() as f64) as f32, (sz / wet.len() as f64) as f32],
            samples: wet.len() as u32,
        });
        spills.push(fill.spills);
        for &c in &wet {
            lake.data[c] = lakes.len() as u16;
        }
    }
    (lake, lakes, spills)
}

/// Distance from every sample to the nearest source sample, metres (two-pass chamfer with
/// weights 1 and √2: at most about 8% over Euclidean).
pub fn distance(nx: usize, nz: usize, sources: &[bool], cell: f32) -> Vec<f32> {
    const D: f32 = std::f32::consts::SQRT_2;
    let big = FAR;
    let mut d: Vec<f32> = sources.iter().map(|&s| if s { 0.0 } else { big }).collect();
    let at = |i: usize, j: usize| j * nx + i;
    for j in 0..nz {
        for i in 0..nx {
            let mut v = d[at(i, j)];
            if i > 0 {
                v = min(v, d[at(i - 1, j)] + 1.0);
            }
            if j > 0 {
                v = min(v, d[at(i, j - 1)] + 1.0);
                if i > 0 {
                    v = min(v, d[at(i - 1, j - 1)] + D);
                }
                if i + 1 < nx {
                    v = min(v, d[at(i + 1, j - 1)] + D);
                }
            }
            d[at(i, j)] = v;
        }
    }
    for j in (0..nz).rev() {
        for i in (0..nx).rev() {
            let mut v = d[at(i, j)];
            if i + 1 < nx {
                v = min(v, d[at(i + 1, j)] + 1.0);
            }
            if j + 1 < nz {
                v = min(v, d[at(i, j + 1)] + 1.0);
                if i + 1 < nx {
                    v = min(v, d[at(i + 1, j + 1)] + D);
                }
                if i > 0 && !integra_kernel::fault!("terrain.distance_skips_back_diagonal") {
                    v = min(v, d[at(i - 1, j + 1)] + D);
                }
            }
            d[at(i, j)] = v;
        }
    }
    d.into_iter().map(|v| if v >= big { big } else { v * cell }).collect()
}

/// How water drains over a grid of heights: every hollow filled to where it spills.
pub(crate) struct Drainage {
    /// The visiting order of a priority flood from the edge: every sample after the one its water
    /// runs to.
    pub order: Vec<u32>,
    /// Where each sample's water runs (itself on the edge).
    pub parent: Vec<u32>,
    /// The heights with every hollow filled to its spill point.
    pub filled: Vec<f32>,
    /// The area each sample drains, m² (`cell_area` a sample).
    pub flow: Grid<f32>,
}

/// **Priority flood** (Barnes et al.) from the edge of `heights` and its `sinks` (samples where water
/// stays: lakes kept below their spill points), and the area each sample drains passed down its
/// order.
pub(crate) fn drainage(heights: &Grid<f32>, cell_area: f32, sinks: Option<&Grid<u16>>) -> Drainage {
    let (nx, nz, n) = (heights.nx, heights.nz, heights.len());
    let mut filled = heights.data.clone();
    let mut visited = vec![false; n];
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut order: Vec<u32> = Vec::with_capacity(n);
    let mut heap = BinaryHeap::new();
    for index in 0..n {
        let (i, j) = heights.coords(index);
        let sink = sinks.is_some_and(|s| s.data[index] != 0);
        if i == 0 || j == 0 || i == nx - 1 || j == nz - 1 || sink {
            visited[index] = true;
            heap.push(Reverse((order_key(filled[index]), index as u32)));
        }
    }
    while let Some(Reverse((_, index))) = heap.pop() {
        let index = index as usize;
        order.push(index as u32);
        for (next, _) in heights.neighbours8(index) {
            if !visited[next] {
                visited[next] = true;
                filled[next] = max(heights.data[next], filled[index]);
                parent[next] = index as u32;
                heap.push(Reverse((order_key(filled[next]), next as u32)));
            }
        }
    }
    let mut flow = Grid::new(nx, nz, cell_area);
    for &index in order.iter().rev() {
        let (index, down) = (index as usize, parent[index as usize] as usize);
        if down != index {
            flow.data[down] += flow.data[index];
        }
    }
    Drainage { order, parent, filled, flow }
}
