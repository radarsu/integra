//! Where the cells' sites lie: scattered through a region from a seed, denser round an impact.

use integra_kernel::math::Vec3;
use integra_math::random::Rng;

use crate::Region;
use crate::cell::{Grid, cbrt};

/// Share of the sites drawn round the impact (the rest anywhere in the region), when there is one.
pub const IMPACT_SHARE: f32 = 0.55;
/// How close two sites may lie, as a share of the spacing the region's volume over their count
/// gives (where they are this close, a cell would be a sliver). Relaxed step by step if the
/// region cannot hold them so far apart.
pub const SPACING: f32 = 0.6;
/// Near an impact sites lie this share of their spacing apart, far from it up to
/// [`FAR_SPACING`]: small pieces where the blow landed, big ones away from it.
pub const NEAR_SPACING: f32 = 0.45;
pub const FAR_SPACING: f32 = 1.5;
/// Draws tried a site before the spacing is relaxed.
const TRIES: usize = 24;

/// The sites a region is broken round: one cell, one piece, each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sites {
    pub(crate) points: Vec<Vec3>,
}

impl Sites {
    /// Exactly these sites.
    pub fn of(points: impl IntoIterator<Item = [f32; 3]>) -> Sites {
        Sites { points: points.into_iter().map(Vec3::from_array).collect() }
    }

    /// `count` sites scattered through `region` from `seed` (the same seed, the same sites, on
    /// every target), at least [`SPACING`] of their spacing apart so no cell is a sliver. With an
    /// `impact` (where a blow landed, on or in the region), [`IMPACT_SHARE`] of them gather round
    /// it and the spacing grows away from it ([`NEAR_SPACING`] to [`FAR_SPACING`]): small pieces
    /// where it struck, big ones far from it. Fewer than `count` only if the region is empty.
    pub fn scatter(region: &Region, count: usize, seed: u64, impact: Option<[f32; 3]>) -> Sites {
        let mut points: Vec<Vec3> = Vec::with_capacity(count);
        let volume = region.volume();
        if count == 0 || volume <= 0.0 {
            return Sites { points };
        }
        let mut rng = Rng::seeded(seed);
        let (lo, hi) = (region.lo, region.hi);
        let reach = (hi - lo).length() * 0.5;
        let spacing = cbrt(volume / count as f32);
        let impact = impact.map(Vec3::from_array);
        // How far apart sites lie at `p`, before the share `SPACING`.
        let local = |p: Vec3| match impact {
            Some(at) => spacing * (NEAR_SPACING + (FAR_SPACING - NEAR_SPACING) * ((p - at).length() / reach).min(1.0)),
            None => spacing,
        };
        let inset = spacing * 0.08;
        let mut share = SPACING;
        let mut tries = 0usize;
        while points.len() < count {
            let p = match impact {
                // Round the impact: a random way, nearer more often than farther.
                Some(at) if rng.unit() < IMPACT_SHARE => {
                    let u = rng.unit();
                    let away = Vec3::from_array(rng.direction()) * (reach * u * u);
                    // A blow lands on the outside: of a way and its opposite, the one into it.
                    if region.contains((at + away).into_array(), 0.0) { at + away } else { at - away }
                }
                _ => Vec3::new(rng.range(lo.x, hi.x), rng.range(lo.y, hi.y), rng.range(lo.z, hi.z)),
            };
            tries += 1;
            if tries > TRIES * count {
                // The region holds no more this far apart: closer, then any.
                share *= 0.7;
                tries = 0;
                if share < 0.05 {
                    share = 0.0;
                }
            }
            if !region.contains(p.into_array(), inset.min(share * spacing)) {
                // A region too thin for the inset still takes sites.
                if share > 0.0 || !region.contains(p.into_array(), 0.0) {
                    continue;
                }
            }
            let gap = share * local(p);
            if points.iter().any(|q| (*q - p).length_squared() < gap * gap) {
                continue;
            }
            points.push(p);
        }
        Sites { points }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Site `i`.
    pub fn point(&self, i: usize) -> [f32; 3] {
        self.points[i].into_array()
    }

    /// Every site, in order.
    pub fn iter(&self) -> impl Iterator<Item = [f32; 3]> + '_ {
        self.points.iter().map(|p| p.into_array())
    }

    /// Them laid out over `region` for many nearest-site queries ([`Nearest::nearest`]: a cell
    /// for every voxel of a lump, say): a grid of [`NEAREST_FINENESS`] cubes a site, each with
    /// the few sites that may be nearest to a point of it, so a query within `region` compares
    /// those alone (a handful, however unevenly the sites lie). Its making costs the cubes times
    /// the sites: for many queries, not a few.
    pub fn nearest(&self, region: &Region) -> Nearest<'_> {
        let mut grid = Grid::default();
        grid.build_in(&self.points, region.lo, region.hi, self.points.len() * NEAREST_FINENESS);
        let (mut start, mut items) = (Vec::new(), Vec::new());
        grid.candidates(&self.points, &mut start, &mut items);
        Nearest { sites: self, grid, start, items }
    }
}

/// Cubes a site in [`Sites::nearest`]'s grid: finer, fewer sites to compare in each.
pub const NEAREST_FINENESS: usize = 8;

/// [`Sites`] laid out for nearest-site queries ([`Sites::nearest`]).
pub struct Nearest<'a> {
    sites: &'a Sites,
    grid: Grid,
    /// Each cube's sites that may be nearest to a point of it: `items[start[c]..start[c + 1]]`.
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Nearest<'_> {
    /// The index of the site nearest `p` (of two as near, the lower): the cell `p` lies in.
    pub fn nearest(&self, p: [f32; 3]) -> usize {
        let p = Vec3::from_array(p);
        let Some(c) = self.grid.cube_within(p) else {
            // Outside the region: ring by ring.
            return self.grid.nearest(&self.sites.points, p);
        };
        let (mut best, mut best_d) = (usize::MAX, f32::INFINITY);
        // In index order: of two as near, the first kept.
        for &i in &self.items[self.start[c] as usize..self.start[c + 1] as usize] {
            let d = (self.sites.points[i as usize] - p).length_squared();
            if d < best_d {
                best = i as usize;
                best_d = d;
            }
        }
        best
    }
}
