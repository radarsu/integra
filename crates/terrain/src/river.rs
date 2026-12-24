//! A river along the course (`shape.river`), in pools.
//!
//! Its line follows the course's, offset and meandering, on the other side of the course from its
//! path ([`crate::course::Ways`]). It flows whichever way has it cut the least into the land, and the
//! course's floor is let down with it before the weather comes ([`grade`]). Its water lies `sunk` below
//! the lowest ground upstream of each point (so it never climbs), and is held level in pools, a new
//! pool beginning where that falls at least `step` below the last: a long
//! pool where the land is gentle, small drops (riffles) where it slopes, a fall where it steps, none
//! higher than [`FALL`]: where the land steps more the river has cut its fall back into it. A pool's
//! bed is a channel `depth` deep, rising to a sill just under its water at its downstream end, so
//! each fall pours over a lip. Its banks are laid just above the water, and the land beside lies back
//! from them at `lay` and steepens beyond into whatever stands there; land lower than its water is
//! kept out by a levee over `bank` metres, so no pool's water stands above the ground beside it.
//!
//! What its course's stretches ask ([`crate::pace`]): it is as wide as they say, and where they
//! part it, it runs in two arms round an island: a low back of ground tapering to a point up and
//! down stream, as high as the land was, no higher than its size carries. Where it crosses the path
//! (a ford) its bed comes up under the path to [`WADE`] below the water, and its banks run down to
//! it no steeper than a trail's.
//!
//! Each pool is a [`crate::Lake`] of its own (`water::hydrology` adds them), so what stands on,
//! swims in or draws water treats a river as any water.

use integra_math::ease::smoothstep;

use crate::course::{self, Course, Line, River, Way};
use crate::grid::{Grid, Heightfield};
use crate::noise::Fractal;
use crate::num::{clamp01, derive, lerp, max, min, salt};
use crate::pace::Pace;
use crate::path::{ROUND, laid_back, soft_max, soft_min};
use crate::recipe::RiverSpec;

/// How far the banks stand above the water, metres.
const FREEBOARD: f32 = 0.25;
/// How far its water falls at the most, metres, within how many metres of its line.
const FALL: f32 = 2.4;
const FALL_RUN: f32 = 10.0;
/// How far under its water a pool's sill lies, metres.
const SILL: f32 = 0.08;
/// How deep a ford is, metres, how far beyond the path's edges it is no deeper, and over how many
/// more it falls away to the river's own bed.
const WADE: f32 = 0.1;
const FORD: f32 = 1.2;
const FORD_ENDS: f32 = 4.0;
/// How far along the map from where they cross a ford may be, metres.
const FORD_ROWS: f32 = 34.0;
/// How steeply a river's banks run down to a ford at the most (rise over run), and how far from the
/// path they do.
const FORD_BANK: f32 = 0.2;
const FORD_BANKS: f32 = 9.0;
/// How rounded the foot of its banks is, metres.
const FOOT: f32 = 1.2;
/// How far a valley's floor may rise over its river's water ahead of it, metres ([`grade`]), and how
/// far beyond the floor's edge the walls come down with it, metres.
const HUMP: f32 = 1.2;
const WALLS: f32 = 36.0;
/// How many places along the course [`grade`] lets the floor down at, and over how many it eases.
const PLACES: usize = 512;
const EASED: usize = 5;

/// The river's half width at every point of `line`: its own, wandering between `width`'s bounds, by
/// what its stretch makes of it, and half its island's more where it has one.
pub fn half_widths(spec: &RiverSpec, pace: &Pace, line: &Line, seed: u64) -> Vec<f32> {
    let noise = Fractal::fbm(derive(seed, salt("river width")) as u32, 2);
    let own = |s: f32| 0.5 * lerp(spec.width[0], spec.width[1], clamp01(0.5 + 0.6 * noise.sample(s / 40.0, 0.7)));
    line.s.iter().zip(&pace.water).zip(&pace.island).map(|((&s, water), island)| own(s) * water + island).collect()
}

/// The points of a river's line from its source to its mouth: whichever way has it cut the least into
/// the land of heights `ground` it crosses, never rising, whatever that does at the map's very ends.
fn downstream(ground: &[f32]) -> Vec<usize> {
    let down: Vec<usize> = (0..ground.len()).collect();
    let up: Vec<usize> = (0..ground.len()).rev().collect();
    let cut = |order: &[usize]| {
        let mut least = f32::MAX;
        order.iter().fold(0.0f32, |cut, &k| {
            least = min(least, ground[k]);
            cut + ground[k] - least
        })
    };
    if cut(&up) <= cut(&down) { up } else { down }
}

/// The ground along a river's line, the hollows shorter than its `pits` filled to their lips.
fn along(ground: &Heightfield, spec: &RiverSpec, line: &Line) -> Vec<f32> {
    let profile = course::profile(ground, line, 1);
    let n = line.points.len();
    if spec.pits > 0.0 && n > 1 {
        filled(&profile, (spec.pits * 0.5 * (n - 1) as f32 / max(line.s[n - 1], 1e-3)).round() as usize)
    } else {
        profile
    }
}

/// A valley's floor falls with the river that made it: let the floor of `course` down wherever, along
/// the river's line, it stands more than [`HUMP`] over the lowest ground upstream, by what it stands
/// over that. The walls beside it come down by less and less out to [`WALLS`] metres beyond the floor.
/// Before weathering, so the land weathers as the river's: its line's points from its source to its
/// mouth, which it keeps whatever the weather leaves of the land.
pub fn grade(ground: &mut Heightfield, spec: &RiverSpec, way: &Way, course: &Course) -> Vec<usize> {
    let frame = ground.frame;
    let line = &way.line;
    let at = |k: usize| {
        let (i, j) = frame.nearest(line.points[k][0], line.points[k][1]);
        j * frame.nx + i
    };
    let mut lie = along(ground, spec, line);
    for (k, lie) in lie.iter_mut().enumerate() {
        *lie += course.steps.data[at(k)];
    }
    let mut over = vec![0.0f32; lie.len()];
    let mut least = f32::MAX;
    let order = downstream(&lie);
    for &k in &order {
        least = min(least, lie[k]);
        over[k] = max(lie[k] - least - HUMP, 0.0);
    }
    if over.iter().all(|&o| o <= 0.0) {
        return order;
    }
    // By how far along the course it is (from its lines' last point), eased so that no edge shows where a hump begins.
    let mut down = vec![0.0f32; PLACES];
    let mut reached = 0;
    for (k, over) in over.iter().enumerate().rev() {
        let place = (clamp01(course.along.data[at(k)]) * (PLACES - 1) as f32) as usize;
        for d in &mut down[reached.min(place)..=place] {
            *d = max(*d, *over);
        }
        reached = place + 1;
    }
    let down = course::averaged(&most(&down, 2 * EASED), EASED);
    for (h, (&along, &beyond)) in ground.heights.data.iter_mut().zip(course.along.data.iter().zip(&course.beyond.data))
    {
        let by = 1.0 - smoothstep(0.0, WALLS, beyond);
        if by > 0.0 {
            let u = clamp01(along) * (PLACES - 1) as f32;
            let i = (u as usize).min(PLACES - 2);
            *h -= by * lerp(down[i], down[i + 1], u - i as f32);
        }
    }
    order
}

/// Carve the river into `ground` along `way`, down its points in `order` ([`grade`]), recording its
/// line and pools in `course`, whose path is `path_half` wide either side of its line (where it
/// fords it).
pub fn carve(
    ground: &mut Heightfield,
    spec: &RiverSpec,
    way: Way,
    order: &[usize],
    course: &mut Course,
    path_half: f32,
) {
    let frame = ground.frame;
    let Way { line, half, near } = way;
    let n = line.points.len();
    let ground_along = along(ground, spec, &line);
    let mut lowest = Vec::with_capacity(n);
    let mut least = f32::MAX;
    for &k in order {
        least = min(least, ground_along[k] - spec.sunk);
        lowest.push(least);
    }
    // One water at a ford, bank to bank: what falls there falls above it.
    let forded = |k: usize| {
        let [x, z] = line.points[k];
        let at = course.pace.fords.iter().any(|at| (frame.bounds()[3] - z - at).abs() < FORD_ROWS);
        at && course.path_distance.as_ref().is_some_and(|d| {
            let (i, j) = frame.nearest(x, z);
            d.get(i, j) < path_half + FORD + FORD_ENDS
        })
    };
    for at in (1..n).rev() {
        if forded(order[at]) && forded(order[at - 1]) {
            lowest[at - 1] = lowest[at];
        }
    }
    // From the mouth back up: a fall higher than it can be has cut itself back into the step over it.
    let mut below = n - 1;
    for at in (0..n).rev() {
        while (line.s[order[below]] - line.s[order[at]]).abs() > FALL_RUN {
            below -= 1;
        }
        lowest[at] = min(lowest[at], lowest[below] + FALL);
    }
    let mut level = vec![0.0f32; n];
    let mut pool = vec![0u16; n];
    let mut current = f32::MAX;
    let mut levels: Vec<f32> = Vec::new();
    for (&k, &lowest) in order.iter().zip(&lowest) {
        if levels.is_empty() || lowest < current - spec.step {
            current = lowest;
            levels.push(current);
        }
        level[k] = current;
        pool[k] = levels.len() as u16;
    }
    // Each pool's sill: its bed rising towards its water over its last stretch downstream.
    let mut depth = vec![spec.depth; n];
    let mut start = 0;
    while start < n {
        let mut end = start;
        while end + 1 < n && pool[order[end + 1]] == pool[order[start]] {
            end += 1;
        }
        let run = (line.s[order[start]] - line.s[order[end]]).abs();
        let sill = min(spec.width[1], run / 3.0);
        if end + 1 < n && sill > 0.0 {
            for &k in &order[start..=end] {
                let to_end = (line.s[k] - line.s[order[end]]).abs();
                depth[k] = lerp(SILL, spec.depth, smoothstep(0.0, sill, to_end));
            }
        }
        start = end + 1;
    }

    // Where the path fords it, by the distance to the path's line: only about where they cross.
    let to_path = course.path_distance.as_ref().filter(|_| !course.pace.fords.is_empty());
    let [_, _, _, z1] = frame.bounds();
    let mut pools = Grid::new(frame.nx, frame.nz, 0u16);
    let reach = max(spec.bank, 20.0);
    for (k, near) in near.iter().enumerate() {
        let w = line.interpolate(&half, near);
        let e = near.distance - w;
        if e >= reach {
            continue;
        }
        let i = near.index + usize::from(near.t >= 0.5);
        let l = level[i];
        // How much of a ford is here, 0..1, and how far from the path's edge.
        let (ford, from_path) = match to_path {
            Some(distance) => {
                let (gi, gj) = ground.heights.coords(k);
                let from_edge = z1 - frame.position(gi, gj)[1];
                let at = course.pace.fords.iter().fold(f32::MAX, |least, at| min(least, (from_edge - at).abs()));
                (1.0 - smoothstep(FORD_ROWS - 8.0, FORD_ROWS, at), distance.data[k] - path_half)
            }
            None => (0.0, f32::MAX),
        };
        let h = ground.heights.data[k];
        if e < 0.0 {
            let island = lerp(course.pace.island[near.index], course.pace.island[near.index + 1], near.t);
            let deep = lerp(depth[near.index], depth[near.index + 1], near.t);
            // Its bed: one channel, or an arm either side of the island.
            let u = near.distance / w;
            let mut under = deep * (1.0 - u * u);
            let mut back = None;
            if island > 0.05 {
                let own = w - island;
                let aside = lerp(course.pace.aside[near.index], course.pace.aside[near.index + 1], near.t);
                let off = near.across - aside * own * 0.5;
                let from_island = off.abs() - island;
                if from_island < 0.0 {
                    let v = off / island;
                    back = Some(l + FREEBOARD * 0.4 + min(1.6, 0.42 * island) * (1.0 - v * v));
                } else {
                    // Across the arm from the island's shore (0) to the bank (1).
                    let v = from_island / max(from_island - e, 1e-3);
                    let arm = deep * 4.0 * v * (1.0 - v);
                    under = lerp(under, arm, smoothstep(0.0, 1.0, island));
                }
            }
            let mut bed = min(h, l - under);
            if ford > 0.0 {
                // Shoaled under the path, over whatever hollow it runs through there.
                let shoal = ford * (1.0 - smoothstep(FORD, FORD + FORD_ENDS, from_path));
                bed = lerp(bed, max(bed, l - WADE), shoal);
            }
            match back {
                Some(back) => ground.heights.data[k] = max(min(h, back), l + FREEBOARD * 0.4),
                None => {
                    ground.heights.data[k] = bed;
                    if bed < l {
                        pools.data[k] = pool[i];
                    }
                }
            }
        } else {
            let mut off = laid_back(e, spec.lay, FOOT);
            if ford > 0.0 && from_path < FORD_BANKS {
                let by = ford * (1.0 - smoothstep(FORD, FORD_BANKS, from_path));
                off = lerp(off, min(off, FORD_BANK * e - FREEBOARD), by);
            }
            // Never below the water anywhere on the bank (but where a ford comes out of it): a levee
            // where the land beside is lower.
            let t = smoothstep(0.0, 1.0, e / spec.bank);
            let laid = soft_min(h, l + FREEBOARD + off, ROUND);
            let levee = l + FREEBOARD * (1.0 - t);
            ground.heights.data[k] = if e >= spec.bank {
                laid
            } else if ford > 0.0 && from_path < FORD + FORD_ENDS {
                max(laid, l + 0.03)
            } else {
                soft_max(laid, levee, ROUND)
            };
        }
    }

    course.river = Some(River { line, pools, levels, surface: level });
}

/// `profile` with every dip narrower than about `2 r + 1` points filled to its lips (a closing:
/// the most within `r` of each point, then the least of that within `r`); never lower.
fn filled(profile: &[f32], r: usize) -> Vec<f32> {
    let least = most(&most(profile, r).iter().map(|h| -h).collect::<Vec<_>>(), r);
    least.iter().map(|h| -h).collect()
}

/// The most of `values` within `r` of each.
fn most(values: &[f32], r: usize) -> Vec<f32> {
    let window = |k: usize| k.saturating_sub(r)..(k + r + 1).min(values.len());
    (0..values.len()).map(|k| values[window(k)].iter().fold(f32::MIN, |a, &b| max(a, b))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Frame;

    #[test]
    fn a_valleys_floor_comes_down_to_the_river_wherever_it_humps_over_it() {
        let mut road = crate::tests_road::road();
        road.shape.layers[0].amplitude = 7.0;
        let frame = Frame::centred(road.size, road.cell);
        let (spec, course) = (road.shape.river.clone().unwrap(), road.shape.course.clone().unwrap());
        let mut humped = 0;
        for seed in 0..6 {
            let (course, ways) = Course::new(&course, &road.shape, frame, seed);
            let way = ways.river.unwrap();
            let before = crate::shape::shape(&road, frame, seed, Some(&course));
            let mut ground = before.clone();
            let order = grade(&mut ground, &spec, &way, &course);
            // How far the land along the river rises over what it has come down to, at the most.
            let hump = |ground: &Heightfield| {
                let lie = |k: usize| {
                    let [x, z] = way.line.points[k];
                    let (i, j) = frame.nearest(x, z);
                    ground.height_at(x, z) + course.steps.get(i, j)
                };
                order.iter().fold((f32::MAX, 0.0f32), |(least, most), &k| {
                    let least = min(least, lie(k));
                    (least, max(most, lie(k) - least))
                })
            };
            let ((_, was), (_, is)) = (hump(&before), hump(&ground));
            humped += usize::from(was > 3.0 * HUMP);
            assert!(is < 3.0 * HUMP, "seed {seed}: the river's land humps {is} m, {was} m before");
            for (k, &beyond) in course.beyond.data.iter().enumerate() {
                assert!(ground.heights.data[k] <= before.heights.data[k]);
                assert!(beyond < WALLS || ground.heights.data[k] == before.heights.data[k], "a wall came down");
            }
        }
        assert!(humped > 2, "only {humped} of 6 had a hump to bring down");
    }

    #[test]
    fn a_river_runs_the_way_that_cuts_the_least() {
        // Falling to the end, but for a rise at its very mouth higher than where it began.
        let mut ground: Vec<f32> = (0..100).map(|k| 10.0 - 0.1 * k as f32).collect();
        ground[95..].fill(12.0);
        assert_eq!(downstream(&ground)[0], 0);
        ground.reverse();
        assert_eq!(downstream(&ground)[0], 99);
    }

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
