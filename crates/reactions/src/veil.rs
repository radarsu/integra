//! Sight through clouds: whether a line passes through enough of the clouds with some tags (smoke, for sight), asked
//! of the field for one line ([`Field::blocks_line`]), or of the clouds gathered once for every line of a tick
//! ([`Veil`]).

use integra_kernel::math::Vec3;
use integra_math::grid::Grid;

use crate::field::{Cell, Coord, Field, floor};
use crate::rules::{Defs, fade_ticks};

impl Field {
    /// Whether any cloud with one of `tags` exists at all (a fast test before line queries).
    pub fn any_cloud_tagged(&self, defs: &Defs, tags: u32) -> bool {
        tags != 0 && self.cells().any(|(_, c)| defs.material_tags(c.air()) & tags != 0)
    }

    /// Whether the straight line from `from` to `to` passes through at least `depth` metres of
    /// cloud with any of `tags` (smoke, for sight), leaving out `margin` metres at both ends: two
    /// bodies touching inside a cloud still see each other, and a wisp or the edge of a cloud
    /// grazed does not hide what is past it. A cloud past the first half of its fade-out
    /// ([`fade_ticks`]) counts for nothing. Sampled every half cell, each sample in such a cloud
    /// counting for the stretch of line between samples.
    pub fn blocks_line(&self, defs: &Defs, tags: u32, from: Vec3, to: Vec3, margin: f32, depth: f32) -> bool {
        let delta = to - from;
        let length = delta.length();
        if tags == 0 || !(length > 2.0 * margin && length.is_finite()) {
            return false;
        }
        let span = length - 2.0 * margin;
        let steps = ((span / (self.cell_size() * 0.5)).floor() as u32).saturating_add(1);
        let step = span / steps as f32;
        let mut count = 0u32;
        (0..=steps).any(|k| {
            let t = (margin + span * (k as f32 / steps as f32)) / length;
            let inside = self
                .air_at(from + delta * t)
                .and_then(|(_, cell)| thins(defs, tags, &cell))
                .is_some_and(|until| hides(until, self.now()));
            count += inside as u32;
            inside && deep(count, step, depth)
        })
    }

    /// The clouds with any of `tags`, gathered once for many [`Veil::blocks_line`] queries (every
    /// sight line of a tick); `None` when there are none.
    pub fn veil(&self, defs: &Defs, tags: u32) -> Option<Veil> {
        if tags == 0 {
            return None;
        }
        let (at, clouds): (Vec<Coord>, Vec<Hiding>) = self
            .cells()
            .filter_map(|(at, c)| Some((at, Hiding { level: c.level(), until: thins(defs, tags, &c)? })))
            .unzip();
        let &first = at.first()?;
        let (min, max) = at.iter().fold((first, first), |(lo, hi), c| {
            ((lo.0.min(c.0), lo.1.min(c.1)), (hi.0.max(c.0), hi.1.max(c.1)))
        });
        let cloud_height = self.settings().cloud_height;
        let low = clouds.iter().map(|c| c.level).fold(f32::INFINITY, f32::min);
        let high = clouds.iter().map(|c| c.level + cloud_height).fold(f32::NEG_INFINITY, f32::max);
        let (w, h) = (max.0.abs_diff(min.0) as usize + 1, max.1.abs_diff(min.1) as usize + 1);
        let cell = self.cell_size();
        let veil = Veil { cell, cloud_height, clouds, sparse: None, min, max, low, high };
        Some(if w.saturating_mul(h) <= DENSE_VEIL {
            let mut dense = vec![Hiding { level: f32::NAN, until: 0 }; w * h];
            for (&(i, j), &cloud) in at.iter().zip(&veil.clouds) {
                dense[(j - min.1) as usize * w + (i - min.0) as usize] = cloud;
            }
            Veil { clouds: dense, ..veil }
        } else {
            let mut sparse = Grid::default();
            at.iter().zip(0..).for_each(|(&c, k)| sparse.insert(c, k));
            Veil { sparse: Some(sparse), ..veil }
        })
    }
}

/// When `cell`'s cloud, if it has any of `tags`, stops hiding: the [`Clock`] reading halfway
/// through its fade-out ([`fade_ticks`]; 0: it hides until changed). None: no such cloud.
fn thins(defs: &Defs, tags: u32, cell: &Cell) -> Option<u32> {
    let material = cell.air()?;
    if defs.material_tags(Some(material)) & tags == 0 {
        return None;
    }
    if cell.air_until == 0 {
        return Some(0);
    }
    let fading = fade_ticks(defs.material_duration(material)) / 2;
    Some(cell.air_until.saturating_sub(fading).max(1))
}

/// Whether a cloud that stops hiding at clock reading `until` ([`thins`]) still hides at `now`.
#[inline]
fn hides(until: u32, now: u32) -> bool {
    until == 0 || now < until
}

/// Whether `count` samples of a line `step` metres apart are `depth` metres of cloud.
#[inline]
fn deep(count: u32, step: f32, depth: f32) -> bool {
    count as f32 * step >= depth
}

/// The most cells a [`Veil`] lays out densely (a quarter of a square kilometre of metre cells).
const DENSE_VEIL: usize = 1 << 18;

/// Where a cloud that hides is: the height of the surface under it (NaN: no cloud), and when it stops hiding
/// ([`thins`]).
#[derive(Clone, Copy, Debug)]
struct Hiding {
    level: f32,
    until: u32,
}

/// The clouds of a field with some tags, gathered once ([`Field::veil`]): answers
/// [`Field::blocks_line`] for those tags exactly (the same samples, the same test), without
/// looking a cell up for samples that lie outside every such cloud. Bounds clip the sample
/// indices using their original arithmetic, so rounding at a cloud's edge stays the same.
#[derive(Clone, Debug)]
pub struct Veil {
    cell: f32,
    cloud_height: f32,
    /// The clouds. Over the cells' bounds, row by row, or, if that is too many cells, only those
    /// there are, each in its slot of `sparse`.
    clouds: Vec<Hiding>,
    sparse: Option<Grid>,
    /// Their cell bounds, and the heights their clouds span.
    min: Coord,
    max: Coord,
    low: f32,
    high: f32,
}

impl Veil {
    /// [`Field::blocks_line`] for the veil's tags, at the field's [`Clock`] reading `now`.
    pub fn blocks_line(&self, from: Vec3, to: Vec3, margin: f32, depth: f32, now: u32) -> bool {
        let delta = to - from;
        let length = delta.length();
        if !(length > 2.0 * margin && length.is_finite()) {
            return false;
        }
        // Samples lie on the segment (to rounding): one well clear of the clouds has none in them.
        let c = self.cell;
        let least = |a: f32, b: f32| if a < b { a } else { b };
        let most = |a: f32, b: f32| if a > b { a } else { b };
        let lo = |a: f32, b: f32| floor(least(a, b) / c) - 1;
        let hi = |a: f32, b: f32| floor(most(a, b) / c) + 1;
        if hi(from.x, to.x) < self.min.0
            || lo(from.x, to.x) > self.max.0
            || hi(from.z, to.z) < self.min.1
            || lo(from.z, to.z) > self.max.1
            || most(from.y, to.y) + 0.01 < self.low
            || least(from.y, to.y) - 0.01 > self.high
        {
            return false;
        }
        let span = length - 2.0 * margin;
        let steps = ((span / (c * 0.5)).floor() as u32).saturating_add(1);
        let step = span / steps as f32;
        let mut count = 0u32;
        // The first sample is left out of the clipped range: test it with the same arithmetic as
        // any other sample, inside the bounds.
        let first = from + delta * ((margin + span * (0.0 / steps as f32)) / length);
        let at = (floor(first.x / c), floor(first.z / c));
        if first.y >= self.low
            && first.y <= self.high
            && at.0 >= self.min.0
            && at.0 <= self.max.0
            && at.1 >= self.min.1
            && at.1 <= self.max.1
            && self.blocks_at(at, first.y, now)
        {
            count += 1;
            if deep(count, step, depth) {
                return true;
            }
        }
        let Some(mut samples) = self.sample_range(from, delta, length, margin, span, steps) else { return false };
        samples.any(|k| {
            let t = (margin + span * (k as f32 / steps as f32)) / length;
            let p = from + delta * t;
            let at = (floor(p.x / c), floor(p.z / c));
            let inside = self.blocks_at(at, p.y, now);
            count += inside as u32;
            inside && deep(count, step, depth)
        })
    }

    /// Whether the point (its cell inside the veil's bounds) is in a cloud that hides at `now`.
    fn blocks_at(&self, at: Coord, y: f32, now: u32) -> bool {
        let k = match &self.sparse {
            None => {
                let w = (self.max.0 - self.min.0 + 1) as usize;
                (at.1 - self.min.1) as usize * w + (at.0 - self.min.0) as usize
            }
            Some(sparse) => match sparse.get(at) {
                Some(slot) => slot as usize,
                None => return false,
            },
        };
        let cloud = self.clouds[k];
        // No height is within one that is not a number: no cloud there.
        y >= cloud.level && y <= cloud.level + self.cloud_height && hides(cloud.until, now)
    }

    /// Each axis of the sampled line is monotone. Binary searches discard only indices whose
    /// exact samples fall outside the clouds' cell or height bounds; analytic ray clipping
    /// would round differently at cell edges. All returned samples are inside those bounds.
    fn sample_range(
        &self,
        from: Vec3,
        delta: Vec3,
        length: f32,
        margin: f32,
        span: f32,
        steps: u32,
    ) -> Option<std::ops::RangeInclusive<u32>> {
        let (mut first, mut last) = (1, steps);
        for axis in 0..3 {
            let (origin, direction) = (from.axis(axis), delta.axis(axis));
            let outside = |k: u32| {
                let value = origin + direction * ((margin + span * (k as f32 / steps as f32)) / length);
                match axis {
                    0 => {
                        let i = floor(value / self.cell);
                        (i < self.min.0, i > self.max.0)
                    }
                    2 => {
                        let j = floor(value / self.cell);
                        (j < self.min.1, j > self.max.1)
                    }
                    _ => (value < self.low, value > self.high),
                }
            };
            if direction == 0.0 {
                let (low, high) = outside(first);
                if low || high {
                    return None;
                }
                continue;
            }
            let before = |k| {
                let (low, high) = outside(k);
                if direction > 0.0 { low } else { high }
            };
            let after = |k| {
                let (low, high) = outside(k);
                if direction > 0.0 { high } else { low }
            };
            if after(first) || before(last) {
                return None;
            }
            if before(first) {
                let (mut lo, mut hi) = (first, last);
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if before(mid) { lo = mid + 1 } else { hi = mid }
                }
                first = lo;
            }
            if after(last) {
                let (mut lo, mut hi) = (first, last);
                while lo < hi {
                    let mid = lo + (hi - lo).div_ceil(2);
                    if after(mid) { hi = mid - 1 } else { lo = mid }
                }
                last = lo;
            }
        }
        Some(first..=last)
    }
}
