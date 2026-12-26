//! Walking a world's floors as its walker does ([`Land`]): the floor nearest a point, a straight line walked
//! column by column, and a way over columns pulled into the corners it bends at ([`Land::pull`]).

use crate::layer::{Layer, direction};
use crate::profile::Link;
use crate::query::{Corner, Path};
use crate::tile::{column_at, middle};
use crate::{Asked, Land, Spot, at_height};
use integra_kernel::math::Vec3;

/// The furthest a corner's line is tried ahead, in columns.
const AHEAD: usize = 160;

/// How many squeezes cells lead through after the one at `a` up to the one at `b`, of how many up to each
/// ([`Land::squeezed`]).
fn between(squeezed: &[u32], a: usize, b: usize) -> u32 {
    squeezed.get(b).map_or(0, |so_far| so_far - squeezed[a])
}

/// Where a straight walk is: the window floor and column it stands on, how many columns are left along each
/// axis, and the line's two sides of the comparison that says which way it goes next.
struct Line {
    f: usize,
    u: i32,
    v: i32,
    along: u32,
    across: u32,
    lhs: i64,
    rhs: i64,
    /// Which way it goes along each axis, and how much a step along each adds to its side.
    step: (i32, i32),
    adds: (i64, i64),
    /// How many more squeezes it may go through ([`Layer::squeezes`]).
    spare: u32,
}

impl Line {
    /// Walk on for as long as it stays in `layer`'s core and each step is walked (and no squeeze more than it
    /// may go through): false once one is not.
    fn stride(&mut self, layer: &Layer) -> bool {
        let (sx, sz) = self.step;
        let (x, z, both) = (direction(sx, 0), direction(0, sz), direction(sx, sz));
        while self.along > 0 || self.across > 0 {
            let d = if self.lhs == self.rhs && !integra_kernel::fault!("navigation.line_corner_steps_sideways") {
                both
            } else if self.lhs < self.rhs {
                x
            } else {
                z
            };
            let m = layer.moves(self.f).to[d];
            if !m.walks() {
                return false;
            }
            if layer.squeezes(m.floor()) {
                if self.spare == 0 {
                    return false;
                }
                self.spare -= 1;
            }
            self.f = m.floor();
            if d != z {
                self.along -= 1;
                self.lhs += self.adds.0;
                self.u += sx;
            }
            if d != x {
                self.across -= 1;
                self.rhs += self.adds.1;
                self.v += sz;
            }
            if !layer.in_core(self.u, self.v) {
                return true;
            }
        }
        true
    }
}

/// The highest (or lowest) floor of global column `(i, k)` the profile stands on from height `low` up to `high`.
fn standing(layer: &Layer, i: i32, k: i32, low: f32, high: f32, highest: bool) -> Option<Spot> {
    let tile = &*layer.tile;
    let floors = tile.column(tile.column_of(i - tile.origin.0, k - tile.origin.1));
    let stands = |f: &usize| layer.passable(*f) && (low..=high).contains(&tile.floors[*f].y);
    let first = floors.start;
    let f = if highest { floors.rev().find(stands) } else { floors.into_iter().find(stands) }?;
    Some(Spot { i, k, n: (f - first) as u8 })
}

impl Land {
    /// Where `spot` is: its column's middle, on the floor.
    pub fn point(&mut self, asked: Asked, spot: Spot) -> Vec3 {
        let at = self.at(asked, spot.i, spot.k);
        let tile = &self.layers[at].tile;
        let y = tile.floor_of(spot).map_or(0.0, |f| tile.floors[f].y);
        Vec3::new(middle(spot.i, tile.cell), y, middle(spot.k, tile.cell))
    }

    /// Where a way to `goal` (asked for as `to`) ends: `to` itself, on the goal's floor, if it is
    /// over the goal's column; else the middle of that column.
    pub fn end(&mut self, asked: Asked, goal: Spot, to: Vec3) -> Vec3 {
        let p = self.point(asked, goal);
        let cell = asked.mesh.config.cell;
        if (column_at(to.x, cell), column_at(to.z, cell)) == (goal.i, goal.k) { at_height(to, p.y) } else { p }
    }

    /// The floor the profile stands on nearest `at` (on or just over a floor: an agent's feet):
    /// in its column the highest floor it stands on no more than a step over `at` and no more
    /// than `snap` under it; else within `snap` across, the nearest column (rings outwards, then
    /// by distance, then by spot) with one within a metre and a half of `at`'s height.
    pub fn locate(&mut self, asked: Asked, at: Vec3, snap: f32) -> Option<Spot> {
        let cell = asked.mesh.config.cell;
        let (i, k) = (column_at(at.x, cell), column_at(at.z, cell));
        let lift = asked.profile.step.max(0.3);
        let here = self.at(asked, i, k);
        if let found @ Some(_) = standing(&self.layers[here], i, k, at.y - snap.max(lift), at.y + lift, true) {
            return found;
        }
        let rings = (snap / cell).ceil() as i32;
        for r in 1..=rings {
            let mut best: Option<(i32, Spot)> = None;
            for dk in -r..=r {
                // The ring's columns: all of its first and last rows, the ends of the others.
                let across = if dk.abs() == r { 1 } else { 2 * r };
                for di in (-r..=r).step_by(across as usize) {
                    let d = di * di + dk * dk;
                    if best.is_some_and(|(near, _)| d > near) {
                        continue;
                    }
                    let layer = self.at(asked, i + di, k + dk);
                    let (low, high) = (at.y - 1.5, at.y + lift.max(1.5));
                    let found = standing(&self.layers[layer], i + di, k + dk, low, high, false).map(|spot| (d, spot));
                    best = best.into_iter().chain(found).min();
                }
            }
            if let Some((_, spot)) = best {
                return Some(spot);
            }
        }
        None
    }

    /// Walk the straight line from `a`'s column to `(bi, bk)`, column by column (an integer line: where
    /// it passes exactly through a corner it steps diagonally, and the step checks both columns
    /// beside), as long as each step is walked and it goes through no more than `spare` squeezes: the spot
    /// it ended on, and whether that was all the way.
    pub fn walk_line(&mut self, asked: Asked, a: Spot, bi: i32, bk: i32, spare: u32) -> (Spot, bool) {
        let (dx, dz) = (bi - a.i, bk - a.k);
        let (nx, nz) = (dx.unsigned_abs(), dz.unsigned_abs());
        let mut line = Line {
            f: 0,
            u: 0,
            v: 0,
            along: nx,
            across: nz,
            lhs: i64::from(nz),
            rhs: i64::from(nx),
            step: (if dx > 0 { 1 } else { -1 }, if dz > 0 { 1 } else { -1 }),
            adds: (2 * i64::from(nz), 2 * i64::from(nx)),
            spare,
        };
        let mut at = a;
        while line.along > 0 || line.across > 0 {
            let place = self.at(asked, at.i, at.k);
            let layer = &*self.layers[place];
            let Some(f) = layer.tile.floor_of(at) else { return (at, false) };
            (line.f, line.u, line.v) = (f, at.i - layer.tile.origin.0, at.k - layer.tile.origin.1);
            let walked = line.stride(layer);
            at = layer.tile.spot(line.f);
            if !walked {
                return (at, false);
            }
        }
        (at, true)
    }

    /// Whether the straight line from `a` to `b` is walked, ending on `b`'s floor, through no more than
    /// `spare` squeezes.
    pub fn walkable(&mut self, asked: Asked, a: Spot, b: Spot, spare: u32) -> bool {
        self.walk_line(asked, a, b.i, b.k, spare) == (b, true)
    }

    /// How many squeezes `cells` go through up to each of them (empty: the profile knows none).
    fn squeezed(&mut self, asked: Asked, cells: &[(Spot, Link)]) -> Vec<u32> {
        if asked.profile.berth <= asked.profile.radius {
            return Vec::new();
        }
        let mut so_far = 0;
        let mut count = |&(spot, _): &(Spot, Link)| {
            let at = self.at(asked, spot.i, spot.k);
            let layer = &self.layers[at];
            so_far += u32::from(layer.tile.floor_of(spot).is_some_and(|f| layer.squeezes(f)));
            so_far
        };
        cells.iter().map(&mut count).collect()
    }

    /// `cells` (each spot after the first with how it is reached) pulled straight, into `out`: a corner
    /// where the line bends round what is not walked straight, and at both ends of every link
    /// that is not a walk; at most `want` corners. No line goes through more squeezes than the cells it
    /// stands for. The first so many corners are the same however many are wanted.
    pub fn pull(&mut self, asked: Asked, cells: &[(Spot, Link)], want: usize, out: &mut Vec<Corner>) {
        out.clear();
        let n = cells.len();
        let squeezed = self.squeezed(asked, cells);
        let (mut anchor, mut i) = (0, 1);
        while i < n && out.len() < want {
            let (spot, link) = cells[i];
            if link != Link::Walk {
                if i - 1 != anchor {
                    self.corner(asked, cells[i - 1].0, Link::Walk, out);
                }
                self.corner(asked, spot, link, out);
                anchor = i;
                i += 1;
            } else if i - anchor <= AHEAD && self.walkable(asked, cells[anchor].0, spot, between(&squeezed, anchor, i))
            {
                i = self.furthest(asked, cells, &squeezed, anchor, i) + 1;
            } else if anchor == i - 1 {
                self.corner(asked, spot, Link::Walk, out);
                anchor = i;
                i += 1;
            } else {
                self.corner(asked, cells[i - 1].0, Link::Walk, out);
                anchor = i - 1;
            }
        }
        if out.len() < want && n > 1 && anchor != n - 1 {
            self.corner(asked, cells[n - 1].0, Link::Walk, out);
        }
        out.truncate(want);
    }

    fn corner(&mut self, asked: Asked, spot: Spot, link: Link, out: &mut Vec<Corner>) {
        out.push(Corner { at: self.point(asked, spot), link });
    }

    /// The furthest cell on from `i` still walked straight from `anchor`, before the next link that is not a
    /// walk and within the furthest tried: galloping out (one, two, four... cells on) and halving
    /// back, not every cell's line walked in turn.
    fn furthest(&mut self, asked: Asked, cells: &[(Spot, Link)], squeezed: &[u32], anchor: usize, i: usize) -> usize {
        let end = cells.len().min(anchor + AHEAD + 1);
        let stop = (i + 1..end).find(|&j| cells[j].1 != Link::Walk).unwrap_or(end);
        let from = cells[anchor].0;
        let mut walked = |j: usize| self.walkable(asked, from, cells[j].0, between(squeezed, anchor, j));
        let (mut ok, mut bad, mut step) = (i, stop, 1);
        while ok + step < stop {
            if !walked(ok + step) {
                bad = ok + step;
                break;
            }
            ok += step;
            step *= 2;
        }
        while bad - ok > 1 {
            let mid = (ok + bad) / 2;
            if walked(mid) {
                ok = mid;
            } else {
                bad = mid;
            }
        }
        ok
    }

    /// `cells` pulled into a path (at most `most` corners); the last one at the goal itself where
    /// `to_goal` (`to` on `goal`'s floor: [`Land::end`]), and whole if `whole`.
    #[allow(clippy::too_many_arguments)]
    pub fn pulled(
        &mut self,
        asked: Asked,
        cells: &[(Spot, Link)],
        most: usize,
        goal: Spot,
        to: Vec3,
        to_goal: bool,
        whole: bool,
    ) -> Path {
        let mut corners = Vec::new();
        self.pull(asked, cells, most, &mut corners);
        let all = corners.len() < most.max(1);
        if to_goal
            && all
            && cells.last().is_some_and(|c| c.0 == goal)
            && let Some(last) = corners.last_mut()
        {
            last.at = self.end(asked, goal, to);
        }
        Path { corners, whole, expanded: 0 }
    }
}

/// How many cells of a way are worked out before it is asked whether they pull into all the corners wanted.
pub(crate) struct Ask {
    most: usize,
    cells: usize,
}

impl Ask {
    /// For at most `most` corners, not before `refine` metres of columns `cell` wide.
    pub fn new(refine: f32, cell: f32, most: usize) -> Ask {
        // Past what a number holds (`f32::INFINITY`: all of it), never.
        Ask { most, cells: (refine / cell).ceil() as usize }
    }

    /// Whether `cells` pull into more corners than wanted: those are then the whole way's first ones, and
    /// this is the path. Asked again only when they are twice as many.
    pub fn enough(&mut self, land: &mut Land, asked: Asked, cells: &[(Spot, Link)]) -> Option<Vec<Corner>> {
        if cells.len() <= self.cells || self.most == usize::MAX {
            return None;
        }
        self.cells = self.cells.saturating_mul(2);
        let mut corners = Vec::new();
        land.pull(asked, cells, self.most + 1, &mut corners);
        (corners.len() > self.most).then(|| {
            corners.truncate(self.most);
            corners
        })
    }
}
