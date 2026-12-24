//! The ground: how bare the road's floor is, how wooded the woods are.

use std::collections::BTreeMap;

use integra_terrain::num::{max, min};
use serde::Serialize;

use crate::{Rules, Site, Thing, to_segment};

/// The ground of a site.
///
/// **What it misses.** Grass and litter: ground the eye reads as meadow may count as bare, for
/// nothing stands there. Which bareness is meant: a fight wants open floor, so a road is not better
/// for having none, and a game bounds it from both sides. Whether what stands there belongs there.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Ground {
    /// The share of the road's floor (dry, no wall, within `Rules::floor` of the road) with nothing
    /// standing within `Rules::bare` of it.
    pub bare: f32,
    /// How far the emptiest of the floor is from anything, metres, up to four times `Rules::bare`.
    pub emptiest: f32,
    /// Trees a hectare over all the ground of the zones that are woods, glades and all; none where
    /// a site has no woods.
    pub trees: Option<f32>,
    /// The share of that ground under a crown: the same trees make a wood or an orchard by how
    /// wide they are.
    pub shade: Option<f32>,
    /// The woods' share of the whole map.
    pub woods: f32,
}

pub(crate) fn ground(site: &Site<'_>, rules: &Rules) -> Ground {
    let frame = site.land.frame();
    let low = |t: &&Thing| t.height >= rules.low;
    let standing = Near::of(site.things.iter().filter(low), |t| t.radius);
    let farthest = rules.bare * 4.0;
    let (mut floor, mut bare, mut emptiest) = (0usize, 0usize, 0.0f32);
    let crowns = Near::of(site.things.iter().filter(|t| site.kinds[t.kind as usize].tree), |t| max(t.crown, t.radius));
    let (mut wooded, mut shaded, mut trees) = (0usize, 0usize, 0usize);

    // The road's floor, sample by sample.
    let reach = rules.floor;
    let mut near_road = vec![false; frame.nx * frame.nz];
    for w in site.road.windows(2) {
        let (i0, j0) = frame.nearest(min(w[0][0], w[1][0]) - reach, min(w[0][1], w[1][1]) - reach);
        let (i1, j1) = frame.nearest(max(w[0][0], w[1][0]) + reach, max(w[0][1], w[1][1]) + reach);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = j * frame.nx + i;
                if !near_road[k] && to_segment(frame.position(i, j), w[0], w[1]).0 <= reach * reach {
                    near_road[k] = true;
                }
            }
        }
    }
    for j in 0..frame.nz {
        for i in 0..frame.nx {
            let [x, z] = frame.position(i, j);
            let dry = site.land.hydrology.lake.get(i, j) == 0;
            if near_road[j * frame.nx + i] && dry && site.land.slope.get(i, j) <= rules.steep {
                floor += 1;
                let off = standing.nearest(x, z, farthest);
                bare += usize::from(off > rules.bare);
                emptiest = max(emptiest, off);
            }
            if site.woods.contains(&(site.land.zones.get(i, j) as usize)) {
                wooded += 1;
                shaded += usize::from(crowns.nearest(x, z, 1.0) <= 0.0);
            }
        }
    }
    for thing in site.things.iter().filter(|t| site.kinds[t.kind as usize].tree) {
        trees += usize::from(site.woods.contains(&site.land.zone_at(thing.at[0], thing.at[2])));
    }
    let hectares = wooded as f32 * frame.cell * frame.cell / 10_000.0;
    let share = |n: usize, of: usize| if of == 0 { 0.0 } else { n as f32 / of as f32 };
    Ground {
        bare: share(bare, floor),
        emptiest,
        trees: (wooded > 0).then(|| trees as f32 / hectares),
        shade: (wooded > 0).then(|| share(shaded, wooded)),
        woods: share(wooded, frame.nx * frame.nz),
    }
}

/// Circles on the ground, by where they are.
pub(crate) struct Near {
    cells: BTreeMap<(i32, i32), Vec<[f32; 3]>>,
    largest: f32,
}

/// How wide a cell of [`Near`] is, metres.
const CELL: f32 = 8.0;

impl Near {
    pub(crate) fn of<'a>(things: impl Iterator<Item = &'a Thing>, radius: impl Fn(&Thing) -> f32) -> Near {
        let mut out = Near { cells: BTreeMap::new(), largest: 0.0 };
        for t in things {
            let r = radius(t);
            out.largest = max(out.largest, r);
            out.cells.entry(cell(t.at[0], t.at[2])).or_default().push([t.at[0], t.at[2], r]);
        }
        out
    }

    /// How far `(x, z)` is from the nearest circle's edge, 0 or less inside one, `most` at the most.
    pub(crate) fn nearest(&self, x: f32, z: f32, most: f32) -> f32 {
        let (cx, cz) = cell(x, z);
        let mut best = most;
        // Ring by ring outwards, until no farther cell can hold a nearer edge.
        for ring in 0.. {
            if (ring - 1) as f32 * CELL - self.largest > best {
                break;
            }
            for j in cz - ring..=cz + ring {
                let edge = j == cz - ring || j == cz + ring;
                let mut i = cx - ring;
                while i <= cx + ring {
                    for [px, pz, r] in self.cells.get(&(i, j)).into_iter().flatten() {
                        let (dx, dz) = (px - x, pz - z);
                        best = min(best, (dx * dx + dz * dz).sqrt() - r);
                    }
                    i += if edge || ring == 0 { 1 } else { 2 * ring };
                }
            }
        }
        best
    }
}

fn cell(x: f32, z: f32) -> (i32, i32) {
    ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
}
