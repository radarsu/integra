//! A river along the course (`shape.river`), in pools.
//!
//! Its line follows the course's, offset and meandering. It flows from whichever end of the line
//! the ground is higher at: its water lies `sunk` below the lowest ground upstream of each point
//! (so it never climbs), and is held level in pools, a new pool beginning where that falls at
//! least `step` below the last: a long pool where the land is gentle, small drops (riffles)
//! where it slopes, a fall where it steps. A pool's bed is a channel `depth` deep, rising to a
//! sill just under its water at its downstream end, so each fall pours over a lip. Its banks
//! are laid just above the water and blended into the land over `bank` metres, so no pool's
//! water stands above the ground beside it.
//!
//! Each pool is a [`crate::Lake`] of its own (`water::hydrology` adds them), so what stands on,
//! swims in or draws water treats a river as any water.

use integra_math::ease::smoothstep;

use crate::course::{self, Course, River};
use crate::grid::{Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp01, derive, lerp, max, min, salt};
use crate::recipe::RiverSpec;

/// How far the banks stand above the water, metres.
const FREEBOARD: f32 = 0.25;
/// How far under its water a pool's sill lies, metres.
const SILL: f32 = 0.08;

/// Carve the river into `ground`, recording its line and pools in `course`.
pub fn carve(ground: &mut Heightfield, spec: &RiverSpec, course: &mut Course, seed: u64) {
    let frame = ground.frame;
    let line = course.line.offset(frame, spec.offset, spec.meander.as_ref(), derive(seed, salt("river")), spec.width[1]);
    let n = line.points.len();
    let noise = Fractal::fbm(derive(seed, salt("river width")) as u32, 2);
    let half: Vec<f32> = line
        .s
        .iter()
        .map(|&s| 0.5 * lerp(spec.width[0], spec.width[1], clamp01(0.5 + 0.6 * noise.sample(s / 40.0, 0.7))))
        .collect();
    let mut ground_along = course::profile(ground, &line, 1);
    if spec.pits > 0.0 && n > 1 {
        let reach = (spec.pits * 0.5 * (n - 1) as f32 / max(line.s[n - 1], 1e-3)).round() as usize;
        ground_along = filled(&ground_along, reach);
    }

    // From the source (the higher end) down to the mouth.
    let order: Vec<usize> = if ground_along[n - 1] >= ground_along[0] { (0..n).rev().collect() } else { (0..n).collect() };
    let mut level = vec![0.0f32; n];
    let mut pool = vec![0u16; n];
    let mut lowest = f32::MAX;
    let mut current = f32::MAX;
    let mut levels: Vec<f32> = Vec::new();
    // How far the ground along the line has risen over the lowest upstream of each point.
    let mut rise = vec![0.0f32; n];
    for &k in &order {
        lowest = min(lowest, ground_along[k] - spec.sunk);
        rise[k] = ground_along[k] - spec.sunk - lowest;
        if levels.is_empty() || lowest < current - spec.step {
            current = lowest;
            levels.push(current);
        }
        level[k] = current;
        pool[k] = levels.len() as u16;
    }
    // Kept from cutting deeper than `incision` into ground rising ahead of it: it ends where it would.
    let kept = spec.incision.map_or(n, |cut| order.iter().position(|&k| rise[k] > cut).unwrap_or(n));
    if kept < 2 {
        return;
    }
    let (line, half, level, pool, order) = if kept < n {
        let range = if order[0] == 0 { 0..kept } else { n - kept..n };
        let first = line.s[range.start];
        let line = crate::course::Line {
            points: line.points[range.clone()].to_vec(),
            s: line.s[range.clone()].iter().map(|s| s - first).collect(),
        };
        levels.truncate(pool[order[kept - 1]] as usize);
        let order: Vec<usize> = if order[0] == 0 { (0..kept).collect() } else { (0..kept).rev().collect() };
        (line, half[range.clone()].to_vec(), level[range.clone()].to_vec(), pool[range].to_vec(), order)
    } else {
        (line, half, level, pool, order)
    };
    let n = line.points.len();
    // Each pool's sill: its bed rising towards its water over its last stretch downstream.
    let mut depth = vec![spec.depth; n];
    let mut start = 0;
    while start < order.len() {
        let mut end = start;
        while end + 1 < order.len() && pool[order[end + 1]] == pool[order[start]] {
            end += 1;
        }
        let run = (line.s[order[start]] - line.s[order[end]]).abs();
        let sill = min(spec.width[1], run / 3.0);
        if end + 1 < order.len() && sill > 0.0 {
            for &k in &order[start..=end] {
                let to_end = (line.s[k] - line.s[order[end]]).abs();
                depth[k] = lerp(SILL, spec.depth, smoothstep(0.0, sill, to_end));
            }
        }
        start = end + 1;
    }

    let nearest = line.field(frame);
    let mut pools = Grid::new(frame.nx, frame.nz, 0u16);
    for (k, near) in nearest.iter().enumerate() {
        let i = near.index + usize::from(near.t >= 0.5);
        let (w, l) = (line.interpolate(&half, near), level[i]);
        let d = near.distance;
        if d >= w + spec.bank {
            continue;
        }
        let h = ground.heights.data[k];
        if d < w {
            let u = d / w;
            let bed = l - lerp(depth[near.index], depth[near.index + 1], near.t) * (1.0 - u * u);
            ground.heights.data[k] = min(h, bed);
            if ground.heights.data[k] < l {
                pools.data[k] = pool[i];
            }
        } else {
            let t = smoothstep(0.0, 1.0, (d - w) / spec.bank);
            // Never below the water anywhere on the bank: a levee where the land beside is lower.
            ground.heights.data[k] = max(lerp(l + FREEBOARD, h, t), l + FREEBOARD * (1.0 - t));
        }
    }
    course.river = Some(River { line, pools, levels, surface: level });
}

/// `profile` with every dip narrower than about `2 r + 1` points filled to its lips (a closing:
/// the most within `r` of each point, then the least of that within `r`); never lower.
fn filled(profile: &[f32], r: usize) -> Vec<f32> {
    let n = profile.len();
    let window = |k: usize| k.saturating_sub(r)..(k + r + 1).min(n);
    let most: Vec<f32> = (0..n).map(|k| profile[window(k)].iter().fold(f32::MIN, |a, &b| max(a, b))).collect();
    (0..n).map(|k| most[window(k)].iter().fold(f32::MAX, |a, &b| min(a, b))).collect()
}

#[cfg(test)]
mod tests {
    use super::filled;

    #[test]
    fn a_dip_narrower_than_the_reach_is_filled_to_its_lips_and_nothing_else_moves() {
        // Floor at 1, a dip 5 points wide to -2, a rise, and a dip 15 points wide.
        let mut p = vec![1.0f32; 60];
        p[10..15].fill(-2.0);
        p[25..30].fill(3.0);
        p[40..55].fill(-1.0);
        let f = filled(&p, 4);
        assert!(f.iter().zip(&p).all(|(a, b)| a >= b), "never lower");
        assert!(f[10..15].iter().all(|&v| v == 1.0), "the narrow dip filled to its lips: {:?}", &f[8..17]);
        assert_eq!(&f[25..30], &p[25..30], "the rise kept");
        assert!(f[44..51].iter().all(|&v| v == -1.0), "the wide dip kept: {:?}", &f[40..55]);
        assert_eq!(filled(&p, 0), p);
    }
}
