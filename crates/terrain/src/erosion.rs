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

fn hydraulic(field: &mut Heightfield, e: &Droplets, seed: u64) {
    let (nx, nz) = (field.heights.nx, field.heights.nz);
    // Nothing is cut deeper than `max_cut` below where it started: without a floor, droplets
    // funnelled into one gully (where water leaves the map, above all) cut it without end.
    let floor: Vec<f32> = field.heights.data.iter().map(|h| h - e.max_cut).collect();
    let h = &mut field.heights.data;
    let brush = Brush::new(e.radius.max(1) as i32);

    let droplets = (e.per_sample * (nx * nz) as f32) as u64;
    let mut rng = Random::seeded(derive(seed, salt("erosion")));
    let (limit_x, limit_z) = ((nx - 1) as f32, (nz - 1) as f32);
    for _ in 0..droplets {
        let (mut px, mut pz) = (rng.range(0.0, limit_x), rng.range(0.0, limit_z));
        let (mut dx, mut dz) = (0.0f32, 0.0f32);
        let (mut speed, mut water, mut sediment) = (1.0f32, 1.0f32, 0.0f32);
        for _ in 0..e.lifetime {
            let (ci, cj) = (px as usize, pz as usize);
            let (u, v) = (px - ci as f32, pz - cj as f32);
            let c = cj * nx + ci;
            let (h00, h10, h01, h11) = (h[c], h[c + 1], h[c + nx], h[c + nx + 1]);
            let gx = (h10 - h00) * (1.0 - v) + (h11 - h01) * v;
            let gz = (h01 - h00) * (1.0 - u) + (h11 - h10) * u;
            let height = h00 * (1.0 - u) * (1.0 - v) + h10 * u * (1.0 - v) + h01 * (1.0 - u) * v + h11 * u * v;

            dx = dx * e.inertia - gx * (1.0 - e.inertia);
            dz = dz * e.inertia - gz * (1.0 - e.inertia);
            let length = (dx * dx + dz * dz).sqrt();
            if length < 1e-6 {
                break; // a perfectly flat spot: the droplet soaks in
            }
            dx /= length;
            dz /= length;
            px += dx;
            pz += dz;
            if !(px >= 0.0 && px < limit_x && pz >= 0.0 && pz < limit_z) {
                break; // off the map, with whatever it carries
            }

            let new_height = sample(h, nx, px, pz);
            let dh = new_height - height;
            let capacity = max(-dh * speed * water * e.capacity, e.min_capacity);
            if sediment > capacity || dh > 0.0 {
                // Uphill, it fills the hollow it left (at most what it carries); otherwise it
                // drops part of what it cannot hold.
                let amount = if dh > 0.0 { min(dh, sediment) } else { (sediment - capacity) * e.deposit };
                sediment -= amount;
                h[c] += amount * (1.0 - u) * (1.0 - v);
                h[c + 1] += amount * u * (1.0 - v);
                h[c + nx] += amount * (1.0 - u) * v;
                h[c + nx + 1] += amount * u * v;
            } else {
                // Never dig deeper than the drop it just made, or it would carve pits.
                let amount = min((capacity - sediment) * e.erode, -dh);
                // The brush's cells in its order (rows, then along each row), clipped to the
                // map: each row a contiguous run, walked without per-cell bounds checks.
                for row in &brush.rows {
                    let bj = cj as i32 + row.dj;
                    if bj < 0 || bj >= nz as i32 {
                        continue;
                    }
                    let (lo, hi) = (ci as i32 + row.di, ci as i32 + row.di + row.weights.len() as i32);
                    let (a, b) = (lo.max(0), hi.min(nx as i32));
                    if a >= b {
                        continue;
                    }
                    let start = bj as usize * nx;
                    let span = start + a as usize..start + b as usize;
                    let weights = &row.weights[(a - lo) as usize..(b - lo) as usize];
                    for ((cell, &bottom), &weight) in h[span.clone()].iter_mut().zip(&floor[span]).zip(weights) {
                        let take = min(amount * weight, max(0.0, *cell - bottom));
                        *cell -= take;
                        sediment += take;
                    }
                }
            }
            speed = min((max(0.0, speed * speed - dh * e.gravity)).sqrt(), MAX_SPEED);
            water *= 1.0 - e.evaporate;
        }
    }
}

/// The cells a droplet erodes around itself and their weights (`radius - distance`, summing to
/// 1): the disc of cells closer than `radius`, as runs along rows, in row order.
struct Brush {
    rows: Vec<BrushRow>,
}

struct BrushRow {
    /// Row offset, and the column offset of the run's first cell.
    dj: i32,
    di: i32,
    weights: Vec<f32>,
}

impl Brush {
    fn new(radius: i32) -> Brush {
        let mut rows: Vec<BrushRow> = Vec::new();
        for dj in -radius..=radius {
            let mut row = BrushRow { dj, di: 0, weights: Vec::new() };
            for di in -radius..=radius {
                let d = ((di * di + dj * dj) as f32).sqrt();
                if d < radius as f32 {
                    if row.weights.is_empty() {
                        row.di = di;
                    }
                    row.weights.push(radius as f32 - d);
                }
            }
            if !row.weights.is_empty() {
                rows.push(row);
            }
        }
        // Normalised in the order the cells were listed (the sum's order matters to the bit).
        let total: f32 = rows.iter().flat_map(|r| &r.weights).sum();
        for w in rows.iter_mut().flat_map(|r| &mut r.weights) {
            *w /= total;
        }
        Brush { rows }
    }
}

/// Bilinear height at grid coordinates (inside the grid).
fn sample(h: &[f32], nx: usize, px: f32, pz: f32) -> f32 {
    let (ci, cj) = (px as usize, pz as usize);
    let (u, v) = (px - ci as f32, pz - cj as f32);
    let c = cj * nx + ci;
    h[c] * (1.0 - u) * (1.0 - v) + h[c + 1] * u * (1.0 - v) + h[c + nx] * (1.0 - u) * v + h[c + nx + 1] * u * v
}

/// Thermal erosion's passes: material slides from every sample to lower neighbours past the
/// talus limit.
fn slide(field: &mut Heightfield, e: &Erosion) {
    let cell = field.frame.cell;
    let grid = &mut field.heights;
    let (nx, nz) = (grid.nx, grid.nz);
    // The eight neighbours in `Grid::neighbours8`'s order, with their talus limits: every
    // operation and its order as there, so the result is the same to the bit.
    const OFFSETS: [(isize, isize, f32); 8] = [
        (-1, 0, 1.0),
        (1, 0, 1.0),
        (0, -1, 1.0),
        (0, 1, 1.0),
        (-1, -1, std::f32::consts::SQRT_2),
        (1, -1, std::f32::consts::SQRT_2),
        (-1, 1, std::f32::consts::SQRT_2),
        (1, 1, std::f32::consts::SQRT_2),
    ];
    let limits = OFFSETS.map(|(_, _, distance)| e.talus * distance * cell);
    let steps = OFFSETS.map(|(di, dj, _)| dj * nx as isize + di);
    let mut delta = vec![0.0f32; grid.len()];
    for _ in 0..e.talus_passes {
        delta.iter_mut().for_each(|d| *d = 0.0);
        let h = &grid.data;
        for j in 0..nz {
            let interior_row = j > 0 && j + 1 < nz;
            for i in 0..nx {
                let index = j * nx + i;
                let here = h[index];
                if interior_row && i > 0 && i + 1 < nx {
                    // All eight neighbours are on the map.
                    for k in 0..8 {
                        let next = index.wrapping_add_signed(steps[k]);
                        let drop = here - h[next];
                        let limit = limits[k];
                        if drop > limit {
                            // Split between up to eight lower neighbours, so a peak never overshoots.
                            let moved = e.talus_rate * (drop - limit) * 0.5 / 8.0;
                            delta[index] -= moved;
                            delta[next] += moved;
                        }
                    }
                } else {
                    for (k, &(di, dj, _)) in OFFSETS.iter().enumerate() {
                        let (a, b) = (i as isize + di, j as isize + dj);
                        if a < 0 || b < 0 || a >= nx as isize || b >= nz as isize {
                            continue;
                        }
                        let next = b as usize * nx + a as usize;
                        let drop = here - h[next];
                        let limit = limits[k];
                        if drop > limit {
                            let moved = e.talus_rate * (drop - limit) * 0.5 / 8.0;
                            delta[index] -= moved;
                            delta[next] += moved;
                        }
                    }
                }
            }
        }
        for (h, d) in grid.data.iter_mut().zip(&delta) {
            *h += d;
        }
    }
}
