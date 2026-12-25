//! Weathering. Running water wears the ground by one of two methods, as the recipe chooses
//! ([`Hydraulic`]). Droplets: simulated rain droplets run downhill, pick up material where they
//! speed up and drop it where they slow down, cutting gullies into slopes and laying fans and
//! flat floors below them. Gullies: the erosion filter ([`crate::gullies`]) carves branching
//! gullies and ridges down every slope as noise, sample by sample. Thermal: wherever the ground
//! is steeper than its talus slope, material slides down until it is not, softening what noise
//! makes too sharp; droplets run before it, gullies after it, so the slide does not flatten
//! their walls into planes.
//!
//! All are seeded and evaluated in a fixed order, so they give the same ground on every target.

use integra_kernel::Random;

use crate::grid::Heightfield;
use crate::num::{derive, max, min, salt};
use crate::recipe::{Droplets, Erosion, Hydraulic};

/// Every weathering stage of a recipe, in order: [`droplets`], [`thermal`], [`gullies`].
pub fn erode(field: &mut Heightfield, erosion: &Erosion, seed: u64) {
    droplets(field, erosion, seed);
    thermal(field, erosion);
    gullies(field, erosion, seed);
}

/// The erosion filter, where the recipe's water works by gullies.
pub fn gullies(field: &mut Heightfield, erosion: &Erosion, seed: u64) {
    if let Some(Hydraulic::Gullies(gullies)) = &erosion.hydraulic {
        crate::gullies::carve(field, gullies, derive(seed, salt("gullies")));
    }
}

/// Hydraulic erosion by droplets, where the recipe's water works by droplets.
pub fn droplets(field: &mut Heightfield, erosion: &Erosion, seed: u64) {
    if let Some(Hydraulic::Droplets(droplets)) = &erosion.hydraulic {
        hydraulic(field, droplets, seed);
    }
}

/// Thermal erosion, where the recipe has a talus slope and passes.
pub fn thermal(field: &mut Heightfield, erosion: &Erosion) {
    if erosion.talus > 0.0 && erosion.talus_passes > 0 {
        slide(field, erosion);
    }
}

/// Fastest a droplet may go, in cells per step squared terms (keeps capacity bounded).
const MAX_SPEED: f32 = 12.0;

/// Droplets that take their steps together ([`hydraulic`]).
const ABREAST: usize = 4;

/// Droplets looked over for those that may ([`fly`]).
const WINDOW: usize = 8;

/// A number of each droplet abreast.
type Each = [f32; ABREAST];

/// The droplets, as if one ran after the other.
///
/// A step waits on the one before it for nearly all of its time: what a droplet carries is a sum over the cells of its
/// brush, one after another, and the next bite depends on it. So [`ABREAST`] droplets take their steps together, one
/// in each lane of the processor's registers. A droplet takes a step only where none that started before it, wherever
/// that may still run, can come to read or change what the step reads or changes ([`Droplet::room`]): so every step
/// finds and leaves the ground as it would one droplet at a time, to the bit.
fn hydraulic(field: &mut Heightfield, e: &Droplets, seed: u64) {
    // A brush of a side the machine code is written for; a smaller one weighs nothing at its rim.
    match e.radius {
        0..=2 => fly::<3, 4>(field, e, seed),
        3 => fly::<5, 8>(field, e, seed),
        _ => fly::<15, 16>(field, e, seed),
    }
}

/// [`hydraulic`] with a brush of `ROWS` by `ROWS` cells, worked at in rows of `COLUMNS` (what is past the brush is left as
/// it was).
fn fly<const ROWS: usize, const COLUMNS: usize>(field: &mut Heightfield, e: &Droplets, seed: u64) {
    let (nx, nz) = (field.heights.nx, field.heights.nz);
    // Nothing is cut deeper than `max_cut` below where it started: without a floor, droplets
    // funnelled into one gully (where water leaves the map, above all) cut it without end.
    // Round the map lies ground no droplet finds anything on, so a brush may hang over the edge.
    let margin = ROWS / 2 + 2;
    let wide = nx + 2 * margin;
    let mut ground = vec![0.0f32; wide * (nz + 2 * margin)];
    let mut floor = vec![f32::INFINITY; ground.len()];
    let inside = |j: usize| (j + margin) * wide + margin..(j + margin) * wide + margin + nx;
    for (j, row) in field.heights.data.chunks_exact(nx).enumerate() {
        ground[inside(j)].copy_from_slice(row);
        for (bottom, height) in floor[inside(j)].iter_mut().zip(row) {
            *bottom = height - e.max_cut;
        }
    }
    let rain = Rain {
        e,
        weights: brush::<ROWS, COLUMNS>(e.radius.max(1)),
        floor: &floor,
        wide,
        origin: margin * wide + margin,
    };

    let mut left = if e.lifetime == 0 { 0 } else { (e.per_sample * (nx * nz) as f32) as u64 };
    let mut rng = Random::seeded(derive(seed, salt("erosion")));
    let (limit_x, limit_z) = ((nx - 1) as f32, (nz - 1) as f32);
    // A step's length in cells along either axis, its direction and the place it leads to rounded; and how far apart
    // two droplets are when neither step reads or changes a cell the other changes: it changes `COLUMNS` cells of a
    // row and reads from the second before its own to the third after.
    let stride = 1.0 + (nx.max(nz) + 8) as f32 * f32::EPSILON;
    let apart = (COLUMNS.max(5) + 1) as f32;
    // Those under way and the next to fall, in the order they start.
    let mut falling: Vec<Droplet> = Vec::with_capacity(WINDOW);
    loop {
        while falling.len() < WINDOW && left > 0 {
            left -= 1;
            let (x, z) = (rng.range(0.0, limit_x), rng.range(0.0, limit_z));
            falling.push(Droplet::falling(x, z, e.lifetime));
        }
        if falling.is_empty() {
            break;
        }
        // The first that have room for a few steps go on together, until one ends or runs out of room.
        let mut abreast = Abreast::nobody(limit_z);
        let (mut lanes, mut taken) = ([0; ABREAST], 0);
        let mut steps = u32::MAX;
        for k in 0..falling.len() {
            let room = falling[k].room(&falling[..k], stride, apart);
            if room >= falling[k].steps.min(4) {
                abreast.board(taken, &falling[k], limit_x);
                lanes[taken] = k;
                steps = steps.min(room);
                taken += 1;
                if taken == ABREAST {
                    break;
                }
            }
        }
        let lanes = &lanes[..taken];
        let nobody = (ABREAST - taken) as u32;
        let mut walked = 0;
        loop {
            rain.look(&mut abreast, &ground);
            rain.wear(&mut abreast, &mut ground);
            walked += 1;
            if walked == steps || abreast.ended.iter().sum::<u32>() != nobody {
                break;
            }
        }
        for (lane, &k) in lanes.iter().enumerate() {
            let steps = if abreast.ended[lane] == 1 { 0 } else { falling[k].steps - walked };
            falling[k] = abreast.droplet(lane, steps);
        }
        falling.retain(|d| d.steps > 0);
    }

    for (j, row) in field.heights.data.chunks_exact_mut(nx).enumerate() {
        row.copy_from_slice(&ground[inside(j)]);
    }
}

/// The cells a droplet erodes around itself, by their weights (`radius - distance`, summing to 1): the disc of cells
/// closer than `radius`, in a square of `ROWS` by `ROWS` (and columns of nothing past it).
fn brush<const ROWS: usize, const COLUMNS: usize>(radius: u32) -> [[f32; COLUMNS]; ROWS] {
    let off = |i: usize| i as i32 - (ROWS / 2) as i32;
    let mut weights: [[f32; COLUMNS]; ROWS] = std::array::from_fn(|j| {
        std::array::from_fn(|i| max(0.0, radius as f32 - ((off(i) * off(i) + off(j) * off(j)) as f32).sqrt()))
    });
    let total: f32 = weights.iter().flatten().sum();
    for w in weights.iter_mut().flatten() {
        *w /= total;
    }
    weights
}

/// A droplet under way.
#[derive(Clone, Copy)]
struct Droplet {
    x: f32,
    z: f32,
    dx: f32,
    dz: f32,
    speed: f32,
    water: f32,
    sediment: f32,
    /// Steps it may still take (0: it has ended).
    steps: u32,
}

impl Droplet {
    fn falling(x: f32, z: f32, steps: u32) -> Droplet {
        Droplet { x, z, dx: 0.0, dz: 0.0, speed: 1.0, water: 1.0, sediment: 0.0, steps }
    }

    /// How many steps it may take while none of `before`, however it runs on, comes nearer than `apart` along both
    /// axes: a step goes at most `stride` along either. 0: it has to wait.
    fn room(&self, before: &[Droplet], stride: f32, apart: f32) -> u32 {
        let mut room = self.steps;
        for b in before {
            let between = max((self.x - b.x).abs(), (self.z - b.z).abs());
            let spare = between - (b.steps - 1) as f32 * stride - apart;
            room = room.min(if spare > 0.0 { 1 + (spare / stride) as u32 } else { 0 });
        }
        room
    }
}

/// Droplets that take their steps together, one to a lane.
struct Abreast {
    x: Each,
    z: Each,
    dx: Each,
    dz: Each,
    speed: Each,
    water: Each,
    sediment: Each,
    /// Where the map ends (before it starts, for a lane without a droplet: it is off the map wherever it goes).
    limit_x: Each,
    limit_z: Each,
    /// What the step under way does ([`Rain::look`]): the cell each droplet left, what it digs out round that, what it
    /// drops into the corners of that (the cell, the next, the two below them), and whether it has ended (1, else 0).
    cells: [usize; ABREAST],
    dug: Each,
    dropped: [[Each; 2]; 2],
    ended: [u32; ABREAST],
}

impl Abreast {
    fn nobody(limit_z: f32) -> Abreast {
        let none = [0.0; ABREAST];
        Abreast {
            x: none,
            z: none,
            dx: none,
            dz: none,
            speed: none,
            water: none,
            sediment: none,
            limit_x: [-1.0; ABREAST],
            limit_z: [limit_z; ABREAST],
            cells: [0; ABREAST],
            dug: none,
            dropped: [[none; 2]; 2],
            ended: [0; ABREAST],
        }
    }

    fn board(&mut self, lane: usize, d: &Droplet, limit_x: f32) {
        (self.x[lane], self.z[lane], self.dx[lane], self.dz[lane]) = (d.x, d.z, d.dx, d.dz);
        (self.speed[lane], self.water[lane], self.sediment[lane]) = (d.speed, d.water, d.sediment);
        self.limit_x[lane] = limit_x;
    }

    fn droplet(&self, lane: usize, steps: u32) -> Droplet {
        Droplet {
            x: self.x[lane],
            z: self.z[lane],
            dx: self.dx[lane],
            dz: self.dz[lane],
            speed: self.speed[lane],
            water: self.water[lane],
            sediment: self.sediment[lane],
            steps,
        }
    }
}

#[inline(always)]
fn each<T>(f: impl FnMut(usize) -> T) -> [T; ABREAST] {
    std::array::from_fn(f)
}

/// What every droplet of a map falls by.
struct Rain<'a, const ROWS: usize, const COLUMNS: usize> {
    e: &'a Droplets,
    weights: [[f32; COLUMNS]; ROWS],
    /// As deep as each cell may be cut.
    floor: &'a [f32],
    /// Cells in a row, the margins with them, and the map's first cell.
    wide: usize,
    origin: usize,
}

impl<const ROWS: usize, const COLUMNS: usize> Rain<'_, ROWS, COLUMNS> {
    /// The first half of a step of every droplet abreast: where it goes over the ground `h`, and what it will do there.
    #[inline(never)]
    fn look(&self, d: &mut Abreast, h: &[f32]) {
        let e = self.e;
        let (cells, u, v) = self.under(&d.x, &d.z);
        let [h00, h10, h01, h11] = self.corners(h, &cells);
        let (nu, nv) = (each(|l| 1.0 - u[l]), each(|l| 1.0 - v[l]));
        let gx = each(|l| (h10[l] - h00[l]) * nv[l] + (h11[l] - h01[l]) * v[l]);
        let gz = each(|l| (h01[l] - h00[l]) * nu[l] + (h11[l] - h10[l]) * u[l]);
        let height = bilinear([&h00, &h10, &h01, &h11], [&u, &nu, &v, &nv]);

        let turn = 1.0 - e.inertia;
        let dx = each(|l| d.dx[l] * e.inertia - gx[l] * turn);
        let dz = each(|l| d.dz[l] * e.inertia - gz[l] * turn);
        let length = each(|l| (dx[l] * dx[l] + dz[l] * dz[l]).sqrt());
        d.dx = each(|l| dx[l] / length[l]);
        d.dz = each(|l| dz[l] / length[l]);
        let x = each(|l| d.x[l] + d.dx[l]);
        let z = each(|l| d.z[l] + d.dz[l]);
        // On a perfectly flat spot a droplet soaks in; off the map it is gone, with whatever it carries. One that
        // has ended stays where it is and does nothing to the ground.
        let flat = each(|l| u32::from(length[l] < 1e-6));
        let west = each(|l| u32::from(x[l] < 0.0));
        let east = each(|l| u32::from(x[l] >= d.limit_x[l]));
        let north = each(|l| u32::from(z[l] < 0.0));
        let south = each(|l| u32::from(z[l] >= d.limit_z[l]));
        let ended = each(|l| flat[l] | west[l] | east[l] | north[l] | south[l]);
        d.ended = ended;
        d.x = each(|l| if ended[l] == 0 { x[l] } else { d.x[l] });
        d.z = each(|l| if ended[l] == 0 { z[l] } else { d.z[l] });

        let (next, in_x, in_z) = self.under(&d.x, &d.z);
        let (to_x, to_z) = (each(|l| 1.0 - in_x[l]), each(|l| 1.0 - in_z[l]));
        let [c00, c10, c01, c11] = self.corners(h, &next);
        let below = bilinear([&c00, &c10, &c01, &c11], [&in_x, &to_x, &in_z, &to_z]);
        let dh = each(|l| below[l] - height[l]);
        let capacity = each(|l| max(-dh[l] * d.speed[l] * d.water[l] * e.capacity, e.min_capacity));
        // Uphill, it fills the hollow it left (at most what it carries); carrying more than it can hold, it drops part
        // of the rest; else it digs, never deeper than the drop it just made, or it would carve pits. What gives
        // nothing gives -0, which leaves a zero its sign.
        let carried = d.sediment;
        let filled = each(|l| min(dh[l], carried[l]));
        let excess = each(|l| (carried[l] - capacity[l]) * e.deposit);
        let left = each(|l| if carried[l] > capacity[l] { excess[l] } else { -0.0 });
        let left = each(|l| if dh[l] > 0.0 { filled[l] } else { left[l] });
        let left = each(|l| if ended[l] == 0 { left[l] } else { -0.0 });
        let free = each(|l| (capacity[l] - carried[l]) * e.erode);
        let dug = each(|l| min(free[l], -dh[l]));
        let dug = each(|l| if carried[l] > capacity[l] { 0.0 } else { dug[l] });
        let dug = each(|l| if dh[l] > 0.0 { 0.0 } else { dug[l] });
        d.dug = each(|l| if ended[l] == 0 { dug[l] } else { 0.0 });
        d.sediment = each(|l| carried[l] - left[l]);
        let (near, far) = (each(|l| left[l] * nu[l]), each(|l| left[l] * u[l]));
        d.dropped = [
            [each(|l| near[l] * nv[l]), each(|l| far[l] * nv[l])],
            [each(|l| near[l] * v[l]), each(|l| far[l] * v[l])],
        ];
        d.cells = cells;
        d.speed = each(|l| min(max(0.0, d.speed[l] * d.speed[l] - dh[l] * e.gravity).sqrt(), MAX_SPEED));
        d.water = each(|l| d.water[l] * (1.0 - e.evaporate));
    }

    /// The cells at the points `x`, `z` of the map, and how far into them those are.
    #[inline(always)]
    fn under(&self, x: &Each, z: &Each) -> ([usize; ABREAST], Each, Each) {
        // A number this large has no place for a fraction: its last bits are the whole part.
        const WHOLE: f32 = 8_388_608.0;
        let (i, j) = (each(|l| x[l].floor()), each(|l| z[l].floor()));
        let column = each(|l| (i[l] + WHOLE).to_bits() - WHOLE.to_bits());
        let row = each(|l| (j[l] + WHOLE).to_bits() - WHOLE.to_bits());
        let cells = each(|l| self.origin + row[l] as usize * self.wide + column[l] as usize);
        (cells, each(|l| x[l] - i[l]), each(|l| z[l] - j[l]))
    }

    /// The heights at the corners of `cells`: at each, to its right, below it and below that.
    #[inline(always)]
    fn corners(&self, h: &[f32], cells: &[usize; ABREAST]) -> [Each; 4] {
        let (top, bottom) = (each(|l| two(h, cells[l])), each(|l| two(h, cells[l] + self.wide)));
        [each(|l| top[l][0]), each(|l| top[l][1]), each(|l| bottom[l][0]), each(|l| bottom[l][1])]
    }

    /// The second half of a step: the ground `h` changed as [`Rain::look`] found, no two droplets at the same cells.
    ///
    /// What a droplet digs is shared out over the brush, and what the cells give (none below its `floor`) is added to
    /// what it carries in the brush's order.
    #[inline(never)]
    fn wear(&self, d: &mut Abreast, h: &mut [f32]) {
        let first = each(|l| d.cells[l] - ROWS / 2 * (self.wide + 1));
        let floor = &self.floor[..h.len()];
        let (dug, mut sediment) = (d.dug, d.sediment);
        for (j, weights) in self.weights.iter().enumerate() {
            let takes = each(|l| {
                let start = first[l] + j * self.wide;
                let cells = h[start..].first_chunk_mut::<COLUMNS>().expect("a brush over the map");
                let bottoms = floor[start..].first_chunk::<COLUMNS>().expect("a brush over the map");
                let mut takes = [0.0; COLUMNS];
                for i in 0..COLUMNS {
                    takes[i] = min(dug[l] * weights[i], max(0.0, cells[i] - bottoms[i]));
                    cells[i] -= takes[i];
                }
                takes
            });
            let taken = |i: usize| each(|l| takes[l][i]);
            for i in 0..ROWS {
                let taken = taken(i);
                sediment = each(|l| sediment[l] + taken[l]);
            }
        }
        d.sediment = sediment;
        for l in 0..ABREAST {
            for (row, dropped) in d.dropped.iter().enumerate() {
                let cells = h[d.cells[l] + row * self.wide..].first_chunk_mut::<2>().expect("a cell of the map");
                cells[0] += dropped[0][l];
                cells[1] += dropped[1][l];
            }
        }
    }
}

#[inline(always)]
fn two(h: &[f32], at: usize) -> [f32; 2] {
    *h[at..].first_chunk::<2>().expect("a cell of the map")
}

/// The height between four corners, `u` and `v` of a cell in, `nu` and `nv` short of the next.
#[inline(always)]
fn bilinear([h00, h10, h01, h11]: [&Each; 4], [u, nu, v, nv]: [&Each; 4]) -> Each {
    each(|l| h00[l] * nu[l] * nv[l] + h10[l] * u[l] * nv[l] + h01[l] * nu[l] * v[l] + h11[l] * u[l] * v[l])
}

/// Thermal erosion's passes: material slides from every sample to lower neighbours past the talus limit, split
/// between up to eight of them, so a peak never overshoots.
///
/// Each two neighbours are looked at once, a row of pairs at a time, and what slides either way is kept for both;
/// then each sample's change is gathered from its eight pairs ([`gather`]).
fn slide(field: &mut Heightfield, e: &Erosion) {
    let cell = field.frame.cell;
    let (nx, nz) = (field.heights.nx, field.heights.nz);
    let (side, corner) = (e.talus * cell, e.talus * std::f32::consts::SQRT_2 * cell);
    // What slides between the samples of a row, and between those of a row and the next ([`gather`]). A slant or a
    // step off the map has a place too, where nothing ever slides.
    let width = nx + 1;
    let mut along = vec![0.0f32; 2 * width];
    let (mut above, mut below) = (vec![0.0f32; 6 * width], vec![0.0f32; 6 * width]);
    for _ in 0..e.talus_passes {
        above.fill(0.0);
        for j in 0..nz {
            let (rows, next) = field.heights.data.split_at_mut((j + 1) * nx);
            let here = &mut rows[j * nx..];
            pairs(&mut along, 1, &here[..nx - 1], &here[1..], side, e.talus_rate);
            if j + 1 < nz {
                let next = &next[..nx];
                let (down, slants) = below.split_at_mut(2 * width);
                let (east, west) = slants.split_at_mut(2 * width);
                pairs(down, 0, here, next, side, e.talus_rate);
                pairs(east, 1, &here[..nx - 1], &next[1..], corner, e.talus_rate);
                pairs(west, 1, &here[1..], &next[..nx - 1], corner, e.talus_rate);
            } else {
                below.fill(0.0);
            }
            gather(here, &along, &above, &below);
            std::mem::swap(&mut above, &mut below);
        }
    }
}

/// What slides in a pass between each sample of `from` and that of `to` it is paired with, their heights apart held
/// to `limit`, into `out`: a row of what `from` gives, then one of what it takes, each from the place `at` on.
#[inline(never)]
fn pairs(out: &mut [f32], at: usize, from: &[f32], to: &[f32], limit: f32, rate: f32) {
    let n = from.len();
    let (given, taken) = out.split_at_mut(out.len() / 2);
    let (to, given, taken) = (&to[..n], &mut given[at..][..n], &mut taken[at..][..n]);
    let moved = |drop: f32| if drop > limit { rate * (drop - limit) * 0.5 / 8.0 } else { 0.0 };
    for i in 0..n {
        let drop = from[i] - to[i];
        given[i] = moved(drop);
        taken[i] = moved(-drop);
    }
}

/// A row of samples changed by what slid between them and their neighbours: `along` the row, from the row `above`
/// and to the row `below` (straight down, down and to the right, down and to the left). The terms of a sample's
/// change go in the order in which the samples of a row by row sweep would hand them out, so the sum is that
/// sweep's to the bit.
#[inline(never)]
fn gather(here: &mut [f32], along: &[f32], above: &[f32], below: &[f32]) {
    let n = here.len();
    let (w, to_e) = (&along[..n], &along[1..][..n]);
    let (to_w, from_e) = (&along[n + 1..][..n], &along[n + 2..][..n]);
    let of = |rows: &[f32], k: usize| k * (rows.len() / 6);
    let (a, b) = (|k| of(above, k), |k| of(below, k));
    let (north, to_n) = (&above[a(0)..][..n], &above[a(1)..][..n]);
    let (nw, to_nw) = (&above[a(2)..][..n], &above[a(3)..][..n]);
    let (ne, to_ne) = (&above[a(4) + 1..][..n], &above[a(5) + 1..][..n]);
    let (to_s, south) = (&below[b(0)..][..n], &below[b(1)..][..n]);
    let (to_se, se) = (&below[b(2) + 1..][..n], &below[b(3) + 1..][..n]);
    let (to_sw, sw) = (&below[b(4)..][..n], &below[b(5)..][..n]);
    for i in 0..n {
        let from_before = nw[i] + north[i] + ne[i] + w[i];
        let given = from_before - to_w[i] - to_e[i] - to_n[i] - to_s[i] - to_nw[i] - to_ne[i] - to_sw[i] - to_se[i];
        here[i] += given + from_e[i] + sw[i] + south[i] + se[i];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Frame;

    /// The droplets written plainly, one after the other: what [`hydraulic`] has to come out as.
    fn in_turn(field: &mut Heightfield, e: &Droplets, seed: u64) {
        let (nx, nz) = (field.heights.nx as i32, field.heights.nz as i32);
        let floor: Vec<f32> = field.heights.data.iter().map(|h| h - e.max_cut).collect();
        let h = &mut field.heights.data;
        let reach = e.radius.max(1) as i32;
        let mut brush = Vec::new();
        for dj in -reach..=reach {
            for di in -reach..=reach {
                let weight = reach as f32 - ((di * di + dj * dj) as f32).sqrt();
                if weight > 0.0 {
                    brush.push((di, dj, weight));
                }
            }
        }
        let total: f32 = brush.iter().map(|cell| cell.2).sum();
        let bilinear = |h: &[f32], c: usize, u: f32, v: f32| {
            let below = c + nx as usize;
            h[c] * (1.0 - u) * (1.0 - v) + h[c + 1] * u * (1.0 - v) + h[below] * (1.0 - u) * v + h[below + 1] * u * v
        };
        let mut rng = Random::seeded(derive(seed, salt("erosion")));
        let (limit_x, limit_z) = ((nx - 1) as f32, (nz - 1) as f32);
        for _ in 0..(e.per_sample * (nx * nz) as f32) as u64 {
            let (mut x, mut z) = (rng.range(0.0, limit_x), rng.range(0.0, limit_z));
            let (mut dx, mut dz, mut speed, mut water, mut sediment) = (0.0f32, 0.0f32, 1.0f32, 1.0f32, 0.0f32);
            for _ in 0..e.lifetime {
                let (i, j) = (x as i32, z as i32);
                let (u, v, c) = (x - i as f32, z - j as f32, (j * nx + i) as usize);
                let below = c + nx as usize;
                let gx = (h[c + 1] - h[c]) * (1.0 - v) + (h[below + 1] - h[below]) * v;
                let gz = (h[below] - h[c]) * (1.0 - u) + (h[below + 1] - h[c + 1]) * u;
                let height = bilinear(h, c, u, v);
                dx = dx * e.inertia - gx * (1.0 - e.inertia);
                dz = dz * e.inertia - gz * (1.0 - e.inertia);
                let length = (dx * dx + dz * dz).sqrt();
                if length < 1e-6 {
                    break;
                }
                (dx, dz) = (dx / length, dz / length);
                (x, z) = (x + dx, z + dz);
                if !(x >= 0.0 && x < limit_x && z >= 0.0 && z < limit_z) {
                    break;
                }
                let next = z as usize * nx as usize + x as usize;
                let dh = bilinear(h, next, x - x.floor(), z - z.floor()) - height;
                let capacity = max(-dh * speed * water * e.capacity, e.min_capacity);
                if sediment > capacity || dh > 0.0 {
                    let left = if dh > 0.0 { min(dh, sediment) } else { (sediment - capacity) * e.deposit };
                    sediment -= left;
                    h[c] += left * (1.0 - u) * (1.0 - v);
                    h[c + 1] += left * u * (1.0 - v);
                    h[below] += left * (1.0 - u) * v;
                    h[below + 1] += left * u * v;
                } else {
                    let dug = min((capacity - sediment) * e.erode, -dh);
                    for &(di, dj, weight) in &brush {
                        if (0..nx).contains(&(i + di)) && (0..nz).contains(&(j + dj)) {
                            let k = ((j + dj) * nx + i + di) as usize;
                            let take = min(dug * (weight / total), max(0.0, h[k] - floor[k]));
                            h[k] -= take;
                            sediment += take;
                        }
                    }
                }
                speed = min(max(0.0, speed * speed - dh * e.gravity).sqrt(), MAX_SPEED);
                water *= 1.0 - e.evaporate;
            }
        }
    }

    #[test]
    fn droplets_abreast_leave_the_ground_as_droplets_in_turn() {
        // A bowl with ripples across it: droplets from all over the map crowd its floor and leave over its rim.
        let frame = Frame::centred([90.0, 60.0], 1.0);
        let mut bowl = Heightfield::flat(frame, 0.0);
        for j in 0..frame.nz {
            for i in 0..frame.nx {
                let [x, z] = frame.position(i, j);
                bowl.heights.set(i, j, 0.01 * (x * x + z * z) + ((i * 7 + j * 5) % 11) as f32 * 0.2);
            }
        }
        for radius in 0..=8 {
            for lifetime in [0, 1, 3, 40] {
                let rain = Droplets { per_sample: 0.4, lifetime, radius, max_cut: 1.0, ..Droplets::default() };
                let (mut abreast, mut plain) = (bowl.clone(), bowl.clone());
                hydraulic(&mut abreast, &rain, 7);
                in_turn(&mut plain, &rain, 7);
                let bits = |field: &Heightfield| field.heights.data.iter().map(|h| h.to_bits()).collect::<Vec<_>>();
                assert!(bits(&abreast) == bits(&plain), "radius {radius}, lifetime {lifetime}");
                assert_eq!(abreast == bowl, lifetime == 0, "radius {radius}, lifetime {lifetime}");
            }
        }
    }
}
