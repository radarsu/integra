//! What the head wears over the hair, as a map over the scalp: hair is **compressed** under a
//! headband, a plate or a mask instead of being cut off where it meets them.
//!
//! ```text
//! bake:  for each direction d from the scalp's centre (an azimuth × elevation grid), march out from
//!        the scalp along d: the height of the outermost surface of anything worn on the hair's
//!        bone within reach (the band's outside, the mask's outside), or none
//! load:  smooth it into a ceiling (rising `SLOPE` metres per metre away from the gear: hair is
//!        pulled in towards a band above and below it, and flares out again past it) and a floor
//!        (the gear's outside, falling away steeply)
//! grow:  every strand point at (d, height h above the scalp) of a lock that passes *under* the
//!        gear keeps h under the ceiling (a smooth minimum); a lock that passes *over* it (a
//!        ponytail falling clear of the knot, bangs marked `over`) keeps h above the floor
//! ```
//!
//! The same grid holds the **skull**: the height of the outermost skin under the ellipsoid
//! (from the imported head's surface; ears included). Strands are kept just off it rather than
//! off the ellipsoid, which stands well off the skull at the temples: hand-placed hair can lie
//! close to the head.
//!
//! Heights are measured along the line from the scalp's centre through the point, from where it
//! leaves the scalp's ellipsoid, so the map and the strands agree however the head is shaped.

use super::Scalp;
use crate::math::V3;

/// Grid size: azimuths around, elevations from straight down to straight up.
pub const AROUND: usize = 128;
pub const UP: usize = 64;
/// Heights are bytes in this unit (metres) from [`START`]; [`NONE`] where nothing is worn.
pub const UNIT: f32 = 0.0005;
pub const NONE: u8 = 255;
/// How far out from the scalp worn things are looked for (metres), from how far under it.
const REACH: f32 = 0.1;
pub const START: f32 = -0.02;
/// How far the gear's surface the hair stays (metres): under its outside, or over it.
const MARGIN: f32 = 0.002;
/// How fast the ceiling rises (and the floor falls) away from the gear, metres per metre along
/// the scalp: hair runs into a band at a slant rather than a step.
const SLOPE: f32 = 0.45;
/// How fast the floor falls away from the gear (metres per metre).
const FLOOR_SLOPE: f32 = 2.5;
/// Softness of the smooth minimum (maximum) that keeps hair under the ceiling (over the floor).
const SOFT: f32 = 0.004;
/// Hair this far from the gear along the scalp (metres) is pressed fully; past `RELEASE.1` not at
/// all (hair hanging well below a band falls as it would).
const RELEASE: (f32, f32) = (0.012, 0.04);

/// The raw maps, what an asset stores: per grid cell, the height (metres from [`START`],
/// quantised to [`UNIT`]) of the outermost surface of what is worn over the hair, and of the
/// skin (from [`SKULL_START`]); [`NONE`] where there is none. Either may be empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    pub heights: Vec<u8>,
    pub skull: Vec<u8>,
}

/// The lowest skull height the map holds (metres: under the ellipsoid).
pub const SKULL_START: f32 = -0.045;
/// How far off the skin strands are kept (metres).
const SKIN: f32 = 0.0012;

/// A cover ready to use: ceiling and floor per cell (metres; infinite / negative infinite where
/// nothing is worn near).
#[derive(Clone, Debug)]
pub struct Shell {
    scalp: Scalp,
    ceiling: Vec<f32>,
    floor: Vec<f32>,
    /// Distance along the scalp to the nearest covered cell (metres).
    distance: Vec<f32>,
    /// The lowest height hair may have (just off the skin; the ellipsoid where the skin is
    /// unknown).
    skull: Vec<f32>,
}

/// The unit direction of grid cell centre `(i, j)`.
fn cell_direction(i: usize, j: usize) -> V3 {
    let az = (i as f32 + 0.5) / AROUND as f32 * std::f32::consts::TAU;
    let el = ((j as f32 + 0.5) / UP as f32 - 0.5) * std::f32::consts::PI;
    V3::new(az.sin() * el.cos(), el.sin(), az.cos() * el.cos())
}

/// Where `p` is over the scalp: its direction in the scalp's normalised space (unit), and its
/// height above the ellipsoid along the line from the centre (metres; negative inside).
pub fn locate(scalp: &Scalp, p: V3) -> (V3, f32) {
    let q = (p - scalp.c).div_elem(scalp.r);
    let n = q.length();
    if n < 1e-6 {
        return (V3::Y, -scalp.r.y);
    }
    let d = q / n;
    (d, (n - 1.0) * scalp.r.mul_elem(d).length())
}

/// The point at direction `d` (normalised space) and `height` above the scalp.
pub fn place(scalp: &Scalp, d: V3, height: f32) -> V3 {
    let base = scalp.r.mul_elem(d);
    let len = base.length().max(1e-6);
    scalp.c + base * ((len + height) / len)
}

impl Cover {
    /// March out from the scalp in every direction of the grid; `gear` is the signed distance
    /// (negative inside) of what is worn on the hair's bone, `skin` how far a point is above the
    /// head's skin (negative under it; infinite far from it). `None` when neither is known.
    pub fn build(scalp: &Scalp, gear: &dyn Fn(V3) -> f32, skin: Option<&dyn Fn(V3) -> f32>) -> Option<Cover> {
        let step = 0.001;
        let mut skull = Vec::new();
        if let Some(skin) = skin {
            skull = vec![NONE; AROUND * UP];
            let top = 0.03;
            let steps = ((top - SKULL_START) / step) as usize;
            for j in 0..UP {
                for i in 0..AROUND {
                    let d = cell_direction(i, j);
                    // In from outside: the first point under the skin.
                    if skin(place(scalp, d, top)) <= 0.0 {
                        continue;
                    }
                    for k in 1..=steps {
                        let h = top - k as f32 * step;
                        if skin(place(scalp, d, h)) <= 0.0 {
                            skull[j * AROUND + i] =
                                (((h - SKULL_START) / UNIT).round() as u32).min(NONE as u32 - 1) as u8;
                            break;
                        }
                    }
                }
            }
            if skull.iter().all(|&h| h == NONE) {
                skull.clear();
            }
        }
        let steps = ((REACH - START) / step) as usize;
        let mut heights = vec![NONE; AROUND * UP];
        let mut any = false;
        for j in 0..UP {
            for i in 0..AROUND {
                let d = cell_direction(i, j);
                let floor = match skull.get(j * AROUND + i) {
                    Some(&h) if h != NONE => SKULL_START + h as f32 * UNIT - 0.001,
                    _ => 0.0,
                };
                // The outermost place where the ray leaves the gear.
                let mut outer = None;
                let mut was_inside = false;
                for k in 0..=steps {
                    // From under the scalp's ellipsoid: a band hugging the head may stand
                    // inside it.
                    let h = START + k as f32 * step;
                    let inside = gear(place(scalp, d, h)) < 0.0;
                    // (Only where the gear stands over the skin: a band's top face runs on into
                    // the head, and leaving the band through it under the skin is not its outside.)
                    // Its outside, that is, where it faces away from the head: leaving through a
                    // band's top or bottom edge is not standing over the hair.
                    if was_inside && !inside && h > floor {
                        let at = place(scalp, d, h);
                        let e = 0.0007;
                        let n = V3::new(
                            gear(at + V3::X * e) - gear(at - V3::X * e),
                            gear(at + V3::Y * e) - gear(at - V3::Y * e),
                            gear(at + V3::Z * e) - gear(at - V3::Z * e),
                        );
                        let ray = scalp.r.mul_elem(d).normalize();
                        outer = (n.length() > 1e-9 && n.normalize().dot(ray) > 0.5).then_some(h).or(outer);
                    }
                    if inside && k == steps {
                        outer = Some(h);
                    }
                    was_inside = inside;
                }
                if let Some(h) = outer {
                    heights[j * AROUND + i] = (((h - START) / UNIT).round() as u32).min(NONE as u32 - 1) as u8;
                    any = true;
                }
            }
        }
        if !any {
            heights.clear();
        }
        (!heights.is_empty() || !skull.is_empty()).then_some(Cover { heights, skull })
    }

    /// The outermost gear surface's height in the cell holding direction `d` (normalised space).
    pub fn raw(&self, d: V3) -> Option<f32> {
        let (i, j) = cell_of(d);
        let h = *self.heights.get(j * AROUND + i)?;
        (h != NONE).then_some(START + h as f32 * UNIT)
    }

    /// Whether the gear covers the cells all around direction `d` (`ring` cells each way).
    pub fn covers_around(&self, d: V3, ring: isize) -> bool {
        let (i, j) = cell_of(d);
        (-ring..=ring).all(|dj| {
            (-ring..=ring).all(|di| {
                let jj = (j as isize + dj).clamp(0, UP as isize - 1) as usize;
                let ii = (i as isize + di).rem_euclid(AROUND as isize) as usize;
                self.heights.get(jj * AROUND + ii).is_some_and(|&h| h != NONE)
            })
        })
    }

    /// Smooth the map into a ceiling and a floor for `scalp` (see the module docs).
    pub fn shell(&self, scalp: &Scalp) -> Shell {
        let n = AROUND * UP;
        let mut ceiling = vec![f32::INFINITY; n];
        let mut floor = vec![f32::NEG_INFINITY; n];
        let mut distance = vec![f32::INFINITY; n];
        for (k, &h) in self.heights.iter().enumerate().take(n) {
            if h != NONE {
                distance[k] = 0.0;
                let h = START + h as f32 * UNIT;
                ceiling[k] = h - MARGIN;
                floor[k] = h + MARGIN;
            }
        }
        // Metres between neighbouring cells, per row (azimuth steps shrink towards the poles).
        let radius = (scalp.r.x + scalp.r.y + scalp.r.z) / 3.0;
        let d_el = std::f32::consts::PI / UP as f32 * radius;
        let d_az: Vec<f32> = (0..UP)
            .map(|j| {
                let el = ((j as f32 + 0.5) / UP as f32 - 0.5) * std::f32::consts::PI;
                (std::f32::consts::TAU / AROUND as f32 * radius * el.cos()).max(d_el * 0.05)
            })
            .collect();
        // Chamfer distance transform, forwards and backwards until nothing changes.
        for _ in 0..24 {
            let mut changed = false;
            for pass in 0..2 {
                let rows: Box<dyn Iterator<Item = usize>> =
                    if pass == 0 { Box::new(0..UP) } else { Box::new((0..UP).rev()) };
                for j in rows {
                    let cols: Vec<usize> = if pass == 0 { (0..AROUND).collect() } else { (0..AROUND).rev().collect() };
                    for i in cols {
                        let k = j * AROUND + i;
                        for (di, dj) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)]
                        {
                            let jj = j as isize + dj;
                            if !(0..UP as isize).contains(&jj) {
                                continue;
                            }
                            let ii = (i as isize + di).rem_euclid(AROUND as isize) as usize;
                            let o = jj as usize * AROUND + ii;
                            let az = d_az[j].min(d_az[jj as usize]) * di.abs() as f32;
                            let el = d_el * dj.abs() as f32;
                            let metres = (az * az + el * el).sqrt();
                            if distance[o] + metres < distance[k] - 1e-6 {
                                distance[k] = distance[o] + metres;
                                changed = true;
                            }
                            let dist = metres * SLOPE;
                            if ceiling[o] + dist < ceiling[k] - 1e-6 {
                                ceiling[k] = ceiling[o] + dist;
                                changed = true;
                            }
                            // (The floor falls away steeply: hair passing over a band is lifted over
                            // it, not over everything near it.)
                            let drop = metres * FLOOR_SLOPE;
                            if floor[o] - drop > floor[k] + 1e-6 {
                                floor[k] = floor[o] - drop;
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        // The skull: just off the skin (blurred a little: the skin is sampled from vertices),
        // the ellipsoid where it is not known.
        let raw: Vec<Option<f32>> =
            (0..n).map(|k| self.skull.get(k).filter(|&&h| h != NONE).map(|&h| SKULL_START + h as f32 * UNIT)).collect();
        let skull = (0..n)
            .map(|k| {
                let (i, j) = (k % AROUND, k / AROUND);
                let (mut sum, mut weight) = (0.0, 0.0);
                for dj in -1isize..=1 {
                    for di in -1isize..=1 {
                        let jj = (j as isize + dj).clamp(0, UP as isize - 1) as usize;
                        let ii = (i as isize + di).rem_euclid(AROUND as isize) as usize;
                        if let Some(h) = raw[jj * AROUND + ii] {
                            let w = if di == 0 && dj == 0 { 2.0 } else { 1.0 };
                            sum += h * w;
                            weight += w;
                        }
                    }
                }
                if weight > 0.0 { sum / weight + SKIN } else { SKIN }
            })
            .collect();
        Shell { scalp: *scalp, ceiling, floor, distance, skull }
    }
}

fn cell_of(d: V3) -> (usize, usize) {
    let az = d.x.atan2(d.z).rem_euclid(std::f32::consts::TAU);
    let el = d.y.clamp(-1.0, 1.0).asin();
    let i = ((az / std::f32::consts::TAU * AROUND as f32) as usize).min(AROUND - 1);
    let j = (((el / std::f32::consts::PI + 0.5) * UP as f32) as usize).min(UP - 1);
    (i, j)
}

/// Smooth minimum (polynomial, `k` wide).
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

impl Shell {
    /// Bilinear sample of `grid` at direction `d` (normalised space).
    fn sample(&self, grid: &[f32], d: V3) -> f32 {
        let az = d.x.atan2(d.z).rem_euclid(std::f32::consts::TAU);
        let el = d.y.clamp(-1.0, 1.0).asin();
        let x = az / std::f32::consts::TAU * AROUND as f32 - 0.5;
        let y = ((el / std::f32::consts::PI + 0.5) * UP as f32 - 0.5).clamp(0.0, (UP - 1) as f32);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let i0 = (x0 as isize).rem_euclid(AROUND as isize) as usize;
        let i1 = (i0 + 1) % AROUND;
        let j0 = y0 as usize;
        let j1 = (j0 + 1).min(UP - 1);
        let at = |i: usize, j: usize| grid[j * AROUND + i];
        let (a, b, c, e) = (at(i0, j0), at(i1, j0), at(i0, j1), at(i1, j1));
        // Infinite neighbours (nothing worn) win outright: no interpolating with infinity.
        if !(a.is_finite() && b.is_finite() && c.is_finite() && e.is_finite()) {
            let near = [(a, (1.0 - fx) * (1.0 - fy)), (b, fx * (1.0 - fy)), (c, (1.0 - fx) * fy), (e, fx * fy)];
            return near.iter().max_by(|x, y| x.1.total_cmp(&y.1)).map_or(a, |n| n.0);
        }
        let top = a + (b - a) * fx;
        let bottom = c + (e - c) * fx;
        top + (bottom - top) * fy
    }

    /// The ceiling (metres above the scalp) at direction `d`.
    pub fn ceiling(&self, d: V3) -> f32 {
        self.sample(&self.ceiling, d)
    }

    /// The floor (metres above the scalp) at direction `d`.
    pub fn floor(&self, d: V3) -> f32 {
        self.sample(&self.floor, d)
    }

    /// `p` kept under what is worn (`over`: kept over it), fully near it, letting go of the hair
    /// further away along the scalp.
    pub fn apply(&self, p: V3, over: bool) -> V3 {
        let (d, h) = locate(&self.scalp, p);
        let away = self.sample(&self.distance, d);
        if !away.is_finite() || away >= RELEASE.1 {
            return p;
        }
        let pressed = if over {
            let f = self.floor(d);
            if !f.is_finite() || h > f + SOFT {
                return p;
            }
            -smin(-h, -f, SOFT)
        } else {
            let c = self.ceiling(d);
            if !c.is_finite() || h < c - SOFT {
                return p;
            }
            smin(h, c, SOFT).max(self.sample(&self.skull, d))
        };
        let release = integra_math::ease::smoothstep(RELEASE.0, RELEASE.1, away);
        place(&self.scalp, d, pressed + (h - pressed) * release)
    }

    /// The lowest height hair may have at direction `d` (just off the skin).
    pub fn skull(&self, d: V3) -> f32 {
        self.sample(&self.skull, d)
    }

    /// `p` moved onto the skin, `gap` off it (where the skin is known), along the line from the
    /// scalp's centre.
    pub fn onto_skin(&self, p: V3, gap: f32) -> V3 {
        let (d, _) = locate(&self.scalp, p);
        place(&self.scalp, d, self.sample(&self.skull, d) - SKIN + gap)
    }

    /// `p` kept just off the skin (off the ellipsoid where the skin is not known).
    pub fn keep_out(&self, p: V3) -> V3 {
        let (d, h) = locate(&self.scalp, p);
        let floor = self.sample(&self.skull, d);
        if h < floor { place(&self.scalp, d, floor) } else { p }
    }
}
