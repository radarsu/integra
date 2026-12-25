//! The ground light meets: its samples, and over them the highest of every cell, of every four, of
//! every sixteen and so on, so that a ray passes at one step over whatever it is above (Tevs, Ihrke
//! and Seidel, *Maximum Mipmaps for Fast, Accurate, and Scalable Dynamic Height Field Rendering*,
//! 2008). In a cell the ground is two triangles, split from its first corner to its last, as a
//! terrain's mesh has it, and a ray meets them where they are. It ends with its samples: past them
//! there is none.

use super::Heights;

/// Below this a direction does not move along an axis.
const STILL: f32 = 1e-9;
/// How far a ray may go under the ground it starts under and still get out, metres: a surface
/// sunk a little into it is lit as if it stood on it.
const SUNK: f32 = 0.5;

pub(super) struct Ground {
    heights: Heights,
    samples: Vec<f32>,
    /// By level, the highest sample round each square of 2^level cells a side, and how many
    /// squares there are across.
    peaks: Vec<(usize, Vec<f32>)>,
}

/// Where a ray goes under the ground, and the ground's slope there.
pub(super) struct Crossing {
    pub(super) t: f32,
    pub(super) slope: [f32; 2],
}

impl Ground {
    pub(super) fn new(heights: Heights, sample: impl Fn(usize, usize) -> f32) -> Ground {
        let (nx, nz) = (heights.nx, heights.nz);
        let samples: Vec<f32> = (0..nx * nz).map(|k| sample(k % nx, k / nx)).collect();
        let (mut across, mut along) = (nx - 1, nz - 1);
        let mut level: Vec<f32> = (0..across * along)
            .map(|k| {
                let at = k / across * nx + k % across;
                samples[at].max(samples[at + 1]).max(samples[at + nx]).max(samples[at + nx + 1])
            })
            .collect();
        let mut peaks = Vec::new();
        while level.len() > 1 {
            let (wide, high) = (across.div_ceil(2), along.div_ceil(2));
            let mut over = vec![f32::MIN; wide * high];
            for (k, &h) in level.iter().enumerate() {
                let to = &mut over[k / across / 2 * wide + k % across / 2];
                *to = to.max(h);
            }
            peaks.push((across, std::mem::replace(&mut level, over)));
            (across, along) = (wide, high);
        }
        peaks.push((across, level));
        Ground { heights, samples, peaks }
    }

    /// How high the ground is at `(x, z)`, cells across and along.
    fn height(&self, x: f32, z: f32) -> f32 {
        let (i, j) = ((x as usize).min(self.heights.nx - 2), (z as usize).min(self.heights.nz - 2));
        let (x, z) = (x - i as f32, z - j as f32);
        let (base, [across, along]) = self.triangle([i, j], x >= z);
        base + across * x + along * z
    }

    /// One of a cell's two triangles (`first`: on the side across): its height at the cell's first
    /// corner, and what it rises a cell across and along.
    fn triangle(&self, [i, j]: [usize; 2], first: bool) -> (f32, [f32; 2]) {
        let nx = self.heights.nx;
        let at = j * nx + i;
        let (near, far) = (self.samples[at], self.samples[at + nx + 1]);
        let corner = self.samples[if first { at + 1 } else { at + nx }];
        (near, if first { [corner - near, far - corner] } else { [far - corner, corner - near] })
    }

    /// Where the ray from `o` along `d` first goes under the ground within `reach`. One that starts
    /// under it goes on if it is out within [`SUNK`], and else meets it at once.
    pub(super) fn cross(&self, o: [f32; 3], d: [f32; 3], reach: f32) -> Option<Crossing> {
        let Heights { origin, cell, nx, nz } = self.heights;
        // In cells across and along; along the ray it stays in metres.
        let from = [(o[0] - origin[0]) / cell, (o[2] - origin[1]) / cell];
        let to = [d[0] / cell, d[2] / cell];
        let count = [nx - 1, nz - 1];
        let (mut t, mut end) = (0.0f32, reach);
        for k in 0..2 {
            let last = count[k] as f32;
            if to[k].abs() < STILL {
                if !(from[k] >= 0.0 && from[k] <= last) {
                    return None;
                }
            } else {
                let (a, b) = (-from[k] / to[k], (last - from[k]) / to[k]);
                t = t.max(a.min(b));
                end = end.min(a.max(b));
            }
        }
        if !(t < end) {
            return None;
        }
        let under =
            |t: f32| o[1] + d[1] * t < self.height((from[0] + to[0] * t).max(0.0), (from[1] + to[1] * t).max(0.0));
        if t == 0.0 && under(0.0) {
            t = SUNK.min(end);
            if under(t) {
                return Some(Crossing { t: 0.0, slope: [0.0; 2] });
            }
        }
        let within = |k: usize, t: f32, first: usize, last: usize| ((from[k] + to[k] * t) as usize).clamp(first, last);
        let mut at = [within(0, t, 0, count[0] - 1), within(1, t, 0, count[1] - 1)];
        let (mut level, top) = (0, self.peaks.len() - 1);
        loop {
            // Where the ray leaves the square it is in, and by which side.
            let square = at.map(|c| c >> level);
            let side = |k: usize| {
                if to[k].abs() < STILL {
                    return f32::INFINITY;
                }
                (((square[k] + usize::from(to[k] > 0.0)) << level) as f32 - from[k]) / to[k]
            };
            let (across, along) = (side(0), side(1));
            let leave = across.min(along).min(end).max(t);
            let (wide, peaks) = &self.peaks[level];
            if (o[1] + d[1] * t).min(o[1] + d[1] * leave) <= peaks[square[1] * wide + square[0]] {
                if level > 0 {
                    level -= 1;
                    continue;
                }
                let start = [from[0] - at[0] as f32, o[1], from[1] - at[1] as f32];
                if let Some(met) = self.cross_cell(at, start, [to[0], d[1], to[1]], t, leave) {
                    return Some(met);
                }
            }
            if leave >= end {
                return None;
            }
            // On into the square past that side.
            t = leave;
            let (k, other) = if across <= along { (0, 1) } else { (1, 0) };
            let first = square[other] << level;
            at[other] = within(other, t, first, (first + (1 << level) - 1).min(count[other] - 1));
            let next = if to[k] > 0.0 { square[k] + 1 } else { square[k].wrapping_sub(1) };
            at[k] = if to[k] > 0.0 { next << level } else { (square[k] << level).wrapping_sub(1) };
            if at[k] >= count[k] {
                return None;
            }
            // Out of the four it was one of, whose peak it is not over: over what is next it may be.
            if level < top && next >> 1 != square[k] >> 1 {
                level += 1;
            }
        }
    }

    /// Where between `t` and `leave` the ray (from `from` along `to`, in cells from this one's first
    /// corner) goes under one of the cell's triangles.
    fn cross_cell(&self, at: [usize; 2], from: [f32; 3], to: [f32; 3], t: f32, leave: f32) -> Option<Crossing> {
        // Where it passes from one to the other.
        let over = (from[2] - from[0]) / (to[0] - to[2]);
        let over = if over > t && over < leave { over } else { leave };
        for (a, b) in [(t, over), (over, leave)] {
            if a >= b && a != t {
                continue;
            }
            let middle = 0.5 * (a + b);
            let (base, rise) = self.triangle(at, from[0] + to[0] * middle >= from[2] + to[2] * middle);
            // How far over it the ray is: `high + sinks * t`.
            let high = from[1] - base - rise[0] * from[0] - rise[1] * from[2];
            let sinks = to[1] - rise[0] * to[0] - rise[1] * to[2];
            let met = if high + sinks * a < 0.0 {
                a
            } else if high + sinks * b < 0.0 {
                (-high / sinks).clamp(a, b)
            } else {
                continue;
            };
            return Some(Crossing { t: met, slope: rise.map(|r| r / self.heights.cell) });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(seed: u32) -> impl FnMut() -> f32 {
        let mut state = seed;
        move || {
            state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            ((state >> 12 ^ state) >> 8) as f32 / 16_777_216.0
        }
    }

    /// The first point of a ray under the ground, looked for a hundredth of a metre at a time.
    fn marched(ground: &Ground, o: [f32; 3], d: [f32; 3], reach: f32) -> Option<f32> {
        let Heights { origin, cell, nx, nz } = ground.heights;
        (0..(reach * 100.0) as usize).map(|k| k as f32 * 0.01).find(|t| {
            let (x, z) = ((o[0] + d[0] * t - origin[0]) / cell, (o[2] + d[2] * t - origin[1]) / cell);
            let over = x >= 0.0 && z >= 0.0 && x <= (nx - 1) as f32 && z <= (nz - 1) as f32;
            over && o[1] + d[1] * t < ground.height(x, z)
        })
    }

    #[test]
    fn a_ray_meets_the_ground_where_it_first_goes_under_it() {
        let mut next = numbers(3);
        for (nx, nz) in [(2, 2), (2, 9), (17, 17), (40, 23)] {
            let hills: Vec<f32> = (0..nx * nz).map(|_| next() * next() * 6.0).collect();
            let heights = Heights { origin: [-7.0, 3.0], cell: 1.5, nx, nz };
            let ground = Ground::new(heights, |i, j| hills[j * nx + i]);
            let size = [(nx - 1) as f32 * 1.5, (nz - 1) as f32 * 1.5];
            for ray in 0..300 {
                let at = |k: usize, n: f32| heights.origin[k] + n * size[k];
                let o = [at(0, next() * 1.4 - 0.2), next() * 9.0, at(1, next() * 1.4 - 0.2)];
                let to = match ray % 4 {
                    0 => [0.0, -1.0, 0.0],
                    1 => [[1.0, -0.1, 0.0], [0.0, -0.1, 1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]][ray / 4 % 4],
                    _ => [next() - 0.5, (next() - 0.7) * 0.6, next() - 0.5],
                };
                let d = integra_math::vec::normalize_or(to, [0.0, -1.0, 0.0]);
                let reach = 5.0 + next() * 40.0;
                let found = marched(&ground, o, d, reach);
                if found == Some(0.0) {
                    continue;
                }
                let met = ground.cross(o, d, reach);
                let far = |t: f32| {
                    (o[1] + d[1] * t
                        - ground.height(
                            ((o[0] + d[0] * t - heights.origin[0]) / 1.5).clamp(0.0, (nx - 1) as f32),
                            ((o[2] + d[2] * t - heights.origin[1]) / 1.5).clamp(0.0, (nz - 1) as f32),
                        ))
                    .abs()
                };
                match (met, found) {
                    (Some(met), Some(t)) => {
                        assert!(
                            met.t <= t + 1e-3 && (far(met.t) < 5e-3 || met.t < t),
                            "{o:?} {d:?}: {} for {t}",
                            met.t
                        );
                    }
                    // What it clips by less than a step the march may not see.
                    (Some(met), None) => assert!(far(met.t) < 5e-3, "{o:?} {d:?} meets nothing at {}", met.t),
                    (None, Some(t)) => panic!("{o:?} {d:?} goes under at {t}"),
                    (None, None) => {}
                }
            }
        }
    }

    #[test]
    fn a_ray_from_a_little_under_the_ground_gets_out_and_from_deep_under_does_not() {
        let ground = Ground::new(Heights { origin: [0.0; 2], cell: 1.0, nx: 9, nz: 9 }, |_, _| 0.0);
        assert!(ground.cross([4.0, -0.1, 4.0], [0.0, 1.0, 0.0], 9.0).is_none());
        assert_eq!(ground.cross([4.0, -2.0, 4.0], [0.0, 1.0, 0.0], 9.0).map(|c| c.t), Some(0.0));
        // Past the edge there is none.
        assert!(ground.cross([-1.0, 1.0, 4.0], [0.0, -1.0, 0.0], 9.0).is_none());
    }
}
