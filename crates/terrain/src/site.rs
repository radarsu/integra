//! Finding places on a map, and asking what can be walked to from where.
//!
//! A game decides what a site is for (a camp, a finish line, a town); the engine finds spots
//! that are open, level and dry enough, well apart from each other, and checks they connect.

use integra_kernel::Random;
use serde::{Deserialize, Serialize};

use crate::Land;
use crate::num::{derive, max, min, salt, within};
use crate::scatter::Props;

/// What a site needs.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteQuery {
    /// Radius of the open, level area, metres.
    pub radius: f32,
    /// Steepest ground anywhere in it (rise/run).
    pub max_slope: f32,
    /// Largest height difference across it, metres.
    pub max_rise: f32,
    /// No water inside it.
    pub dry: bool,
    /// Ground height at its centre, metres.
    pub height: Option<[f32; 2]>,
    /// Signed distance from its centre to the waterline (positive on land), metres.
    pub shore: Option<[f32; 2]>,
    /// Allowed zones at its centre (indices); empty for any.
    pub zones: Vec<usize>,
    /// Keep it this far from the map's edge, metres.
    pub edge_margin: f32,
    /// Keep it this far from each point, metres.
    pub avoid: Vec<([f32; 2], f32)>,
    pub pick: Pick,
}

impl Default for SiteQuery {
    fn default() -> Self {
        SiteQuery {
            radius: 4.0,
            max_slope: 0.3,
            max_rise: 1.5,
            dry: true,
            height: None,
            shore: None,
            zones: Vec::new(),
            edge_margin: 0.0,
            avoid: Vec::new(),
            pick: Pick::Spread,
        }
    }
}

/// How sites are chosen among the spots that qualify.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// As far from each other as possible (the first at random). Each after the first is drawn
    /// to the rim of the ground that qualifies (the farthest point from any set lies on its
    /// boundary): for sites meant to be far apart (rival camps), not for a scatter over the land.
    Spread,
    /// At random, only keeping the separation: an even scatter over the ground that qualifies.
    Random,
    /// The nearest to a point `[x, z]` first (ties in grid order), keeping the separation: a
    /// camp in a corner, a site by a landmark.
    Toward([f32; 2]),
}

/// A chosen site.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub x: f32,
    pub z: f32,
    /// Ground height at the centre.
    pub y: f32,
}

/// Up to `count` sites matching `query`, each at least `separation` metres from the others (as
/// many as fit; fewer means the map cannot hold them). Seeded, so the same map gives the same
/// sites.
pub fn find_sites(land: &Land, query: &SiteQuery, count: usize, separation: f32, seed: u64) -> Vec<Site> {
    let candidates = candidates(land, query);
    let mut rng = Random::seeded(derive(seed, salt("sites")));
    let mut chosen: Vec<Site> = Vec::new();
    let distance = |a: &Site, b: &Site| {
        let (dx, dz) = (a.x - b.x, a.z - b.z);
        (dx * dx + dz * dz).sqrt()
    };
    while chosen.len() < count {
        let open: Vec<&Site> =
            candidates.iter().filter(|c| chosen.iter().all(|s| distance(c, s) >= separation)).collect();
        if open.is_empty() {
            break;
        }
        let next = match (query.pick, chosen.is_empty()) {
            (Pick::Toward([x, z]), _) => {
                let away = |c: &Site| (c.x - x) * (c.x - x) + (c.z - z) * (c.z - z);
                let mut best = open[0];
                for &c in &open[1..] {
                    if away(c) < away(best) {
                        best = c;
                    }
                }
                *best
            }
            (Pick::Random, _) | (Pick::Spread, true) => *open[rng.below(open.len() as u32) as usize],
            (Pick::Spread, false) => {
                let nearest = |c: &Site| chosen.iter().map(|s| distance(c, s)).fold(f32::MAX, min);
                let mut best = open[0];
                for &c in &open[1..] {
                    if nearest(c) > nearest(best) {
                        best = c;
                    }
                }
                *best
            }
        };
        chosen.push(next);
    }
    chosen
}

/// Every spot on a grid (half the radius apart) that meets the query, in grid order.
fn candidates(land: &Land, q: &SiteQuery) -> Vec<Site> {
    let frame = land.ground.frame;
    let step = max(frame.cell, q.radius * 0.5);
    let [x0, z0, x1, z1] = frame.bounds();
    let margin = max(q.edge_margin, q.radius);
    let mut out = Vec::new();
    let mut z = z0 + margin;
    while z <= z1 - margin {
        let mut x = x0 + margin;
        while x <= x1 - margin {
            if let Some(site) = qualifies(land, q, x, z) {
                out.push(site);
            }
            x += step;
        }
        z += step;
    }
    out
}

fn qualifies(land: &Land, q: &SiteQuery, x: f32, z: f32) -> Option<Site> {
    let frame = land.ground.frame;
    let (ci, cj) = frame.nearest(x, z);
    let centre = land.zones.index(ci, cj);
    let y = land.ground.height_at(x, z);
    if q.height.is_some_and(|r| !within(y, r))
        || q.shore.is_some_and(|r| !within(land.hydrology.shore.data[centre], r))
        || (!q.zones.is_empty() && !q.zones.contains(&(land.zones.data[centre] as usize)))
        || q.avoid.iter().any(|&([ax, az], d)| (ax - x) * (ax - x) + (az - z) * (az - z) < d * d)
    {
        return None;
    }
    // Every sample within the radius: level, gentle and (if asked) dry.
    let reach = (q.radius / frame.cell).ceil() as isize;
    let (mut low, mut high) = (y, y);
    for dj in -reach..=reach {
        for di in -reach..=reach {
            let (i, j) = (ci as isize + di, cj as isize + dj);
            if i < 0 || j < 0 || i >= frame.nx as isize || j >= frame.nz as isize {
                return None;
            }
            let [sx, sz] = frame.position(i as usize, j as usize);
            if (sx - x) * (sx - x) + (sz - z) * (sz - z) > q.radius * q.radius {
                continue;
            }
            let index = land.zones.index(i as usize, j as usize);
            if land.slope.data[index] > q.max_slope || (q.dry && land.hydrology.lake.data[index] != 0) {
                return None;
            }
            let h = land.ground.heights.data[index];
            low = min(low, h);
            high = max(high, h);
        }
    }
    (high - low <= q.max_rise).then_some(Site { x, z, y })
}

/// How the ground round a point holds a body on its feet ([`footing`]): what share of it can be
/// stood and moved on, whether that is one even floor (a slope or a ramp included) or ledges and
/// benches one above the other, and how near the map's edge it lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footing {
    /// The share (0..1) of the samples within the radius that are no steeper than the slope asked
    /// (water counting as level where it is asked to: a walker that runs on it). Samples beyond
    /// the map's edge count, as ground nobody stands on.
    pub level: f32,
    /// The plane through the level samples (least squares; a lake's at its surface, or at its
    /// ground where that is higher): its height at the point measured, and how much it rises a
    /// metre along x and along z ([`height`]).
    ///
    /// [`height`]: Footing::height
    pub plane: [f32; 3],
    /// How far the level samples stray from that plane at most, metres: small on one floor,
    /// however it slopes; as tall as the step between them over benches and ledges.
    pub rough: f32,
    /// How far the point is from the map's nearest edge, metres.
    pub edge: f32,
    /// The point measured, `[x, z]`.
    pub at: [f32; 2],
}

impl Footing {
    /// The height of its plane at `(x, z)`.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let [h, sx, sz] = self.plane;
        h + sx * (x - self.at[0]) + sz * (z - self.at[1])
    }
}

/// The [`Footing`] within `radius` of `(x, z)`: its samples no steeper than `max_slope` (rise
/// over run) count as level, and so does water if `wet` (its surface, whatever the slope under
/// it). Where [`SiteQuery`] asks the whole of a site to be level, this measures how much is and
/// how even, for a game that weighs a spot by it (room to fight in, to build on) rather than
/// refusing it.
pub fn footing(land: &Land, x: f32, z: f32, radius: f32, max_slope: f32, wet: bool) -> Footing {
    let frame = land.ground.frame;
    let [x0, z0, x1, z1] = frame.bounds();
    let edge = min(min(x - x0, x1 - x), min(z - z0, z1 - z));
    let (ci, cj) = frame.nearest(x, z);
    let reach = (radius / frame.cell).ceil() as isize;
    let mut total = 0u32;
    // The level samples: offset from the point and surface height.
    let mut level: Vec<(f32, f32, f32)> = Vec::new();
    for dj in -reach..=reach {
        for di in -reach..=reach {
            let (i, j) = (ci as isize + di, cj as isize + dj);
            let (dx, dz) = (di as f32 * frame.cell, dj as f32 * frame.cell);
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            total += 1;
            if i < 0 || j < 0 || i >= frame.nx as isize || j >= frame.nz as isize {
                continue;
            }
            let index = land.zones.index(i as usize, j as usize);
            let stands = match land.hydrology.lake.data[index] {
                0 => land.slope.data[index] <= max_slope,
                _ => wet,
            };
            if stands {
                level.push((dx, dz, top(land, index)));
            }
        }
    }
    let plane = fit_plane(&level);
    let off = |&(dx, dz, h): &(f32, f32, f32)| (h - (plane[0] + plane[1] * dx + plane[2] * dz)).abs();
    let rough = level.iter().map(off).fold(0.0, max);
    let share = if total == 0 { 0.0 } else { level.len() as f32 / total as f32 };
    Footing { level: share, plane, rough, edge, at: [x, z] }
}

/// The height of what is at a sample: its ground, or the surface of the lake over it where that is
/// higher (a bank may stand above it).
fn top(land: &Land, index: usize) -> f32 {
    let ground = land.ground.heights.data[index];
    match land.hydrology.lake.data[index] {
        0 => ground,
        lake => max(ground, land.hydrology.lakes[lake as usize - 1].level),
    }
}

/// The least-squares plane `h = a + b·dx + c·dz` through `points` (`(dx, dz, h)`): `[a, b, c]`.
/// Flat at their mean height where they do not span a plane (fewer than three, or in a line).
fn fit_plane(points: &[(f32, f32, f32)]) -> [f32; 3] {
    if points.is_empty() {
        return [0.0; 3];
    }
    let n = points.len() as f64;
    let mean = |f: fn(&(f32, f32, f32)) -> f64| points.iter().map(f).sum::<f64>() / n;
    let (mx, mz, mh) = (mean(|p| p.0 as f64), mean(|p| p.1 as f64), mean(|p| p.2 as f64));
    let (mut xx, mut zz, mut xz, mut xh, mut zh) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &(dx, dz, h) in points {
        let (x, z, h) = (dx as f64 - mx, dz as f64 - mz, h as f64 - mh);
        (xx, zz, xz, xh, zh) = (xx + x * x, zz + z * z, xz + x * z, xh + x * h, zh + z * h);
    }
    let det = xx * zz - xz * xz;
    if det.abs() < 1e-9 {
        return [mh as f32, 0.0, 0.0];
    }
    let (b, c) = ((xh * zz - zh * xz) / det, (zh * xx - xh * xz) / det);
    [(mh - b * mx - c * mz) as f32, b as f32, c as f32]
}

/// How a walker gets around, for [`reachable`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walk {
    /// Steepest climb or descent between neighbouring samples (rise/run).
    pub max_slope: f32,
    /// Whether water can be crossed (on its surface); otherwise it is a wall.
    pub water: bool,
    /// Extra room a walker needs around solid props, metres (its own radius); `None` ignores
    /// props.
    pub props: Option<f32>,
}

/// The samples a walker can reach from a point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reach {
    frame: crate::grid::Frame,
    reached: Vec<bool>,
}

impl Reach {
    /// Whether the sample nearest `(x, z)` can be reached.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let (i, j) = self.frame.nearest(x, z);
        self.reached[j * self.frame.nx + i]
    }

    /// The share of all samples reached, 0..1.
    pub fn fraction(&self) -> f32 {
        self.reached.iter().filter(|&&r| r).count() as f32 / self.reached.len() as f32
    }
}

/// Flood the walkable samples from `from` (8-connected; a step is allowed if both ends are
/// walkable and the surface between them is no steeper than `walk.max_slope`).
pub fn reachable(land: &Land, props: Option<&Props>, from: [f32; 2], walk: &Walk) -> Reach {
    let frame = land.ground.frame;
    let n = frame.nx * frame.nz;
    let mut open = vec![true; n];
    if !walk.water {
        for (i, o) in open.iter_mut().enumerate() {
            *o = land.hydrology.lake.data[i] == 0;
        }
    }
    if let (Some(props), Some(room)) = (props, walk.props) {
        for prop in props.items.iter().filter(|p| props.layers[p.layer as usize].solid) {
            let r = props.radius(prop) + room;
            let (i0, j0) = frame.nearest(prop.x - r, prop.z - r);
            let (i1, j1) = frame.nearest(prop.x + r, prop.z + r);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let [sx, sz] = frame.position(i, j);
                    if (sx - prop.x) * (sx - prop.x) + (sz - prop.z) * (sz - prop.z) < r * r {
                        open[j * frame.nx + i] = false;
                    }
                }
            }
        }
    }
    let surface: Vec<f32> = (0..n).map(|i| top(land, i)).collect();
    let mut reached = vec![false; n];
    let (si, sj) = frame.nearest(from[0], from[1]);
    let start = sj * frame.nx + si;
    if open[start] {
        reached[start] = true;
        let mut queue = vec![start];
        let mut next = 0;
        while next < queue.len() {
            let index = queue[next];
            next += 1;
            for (neighbour, distance) in land.zones.neighbours8(index) {
                if reached[neighbour] || !open[neighbour] {
                    continue;
                }
                let rise = (surface[neighbour] - surface[index]).abs() / (distance * frame.cell);
                if rise <= walk.max_slope {
                    reached[neighbour] = true;
                    queue.push(neighbour);
                }
            }
        }
    }
    Reach { frame, reached }
}
