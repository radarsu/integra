//! A tile as one profile walks it ([`Layer`]): which floors it stands on with room round it
//! (clearance), how it gets from a floor to its neighbours' ([`Layer::step`]: walking, a drop, a
//! climb, a jump), and the tile's entrances and the costs between them (the abstract graph the
//! hierarchical search walks).
//!
//! **Clearance** (Harabor and Botea's annotated grids). A floor's clearance is how many columns
//! out, counted in rings (Chebyshev), the nearest column is that would stop a body standing on it:
//! one with no floor near its feet with the room over it for the profile's height (a wall, a low
//! ceiling). A void or a drop stops nothing. A box `radius` either way stands where the clearance
//! is at least `radius / cell`, rounded up. Clearance is counted no further than `Config::reach`
//! rings, and only from columns within the tile's window, which reaches that far and two columns
//! more past the core: so the clearance of a column of the core, and of the columns just outside
//! it, is the same whichever tile's window it is counted in.
//!
//! **Entrances** (Botea, Müller and Schaeffer's HPA*). Along each side of the core, the columns
//! where the profile crosses to the next tile come in runs (each continuous with the one before on
//! both sides); a short run has one entrance in its middle, a long one two, near its ends. Both
//! tiles beside a side find the same runs from the same columns, so an entrance's floor on one
//! side is an entrance of the tile on the other. Between every two entrances of a tile, the cost
//! of the cheapest way inside its core is found the first time a search asks (Dijkstra from the
//! one it expands) and kept.
//!
//! **Moves found once.** Every move from each floor of the core and the ring of columns round it
//! (where it gets to the eight ways, how, and what it costs) is found as the layer is made and
//! packed in a word ([`Layer::moves`]); what a search, a line walk or a refinement asks after
//! that is a lookup.

use crate::Config;
use crate::profile::{Link, Profile};
use crate::source::surface;
use crate::tile::{Floor, Tile};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::{Arc, OnceLock};

/// What a column's width costs to walk straight across, and diagonally.
pub(crate) const STRAIGHT: u32 = 100;
pub(crate) const DIAGONAL: u32 = 141;
/// What walking along a wall a climber could climb onto costs on top, per column.
pub(crate) const HUG: u32 = 60;

/// The eight neighbours of a column: the four straight ones first.
pub(crate) const AROUND: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];

/// Which of [`AROUND`] `(du, dv)` is.
pub(crate) fn direction(du: i32, dv: i32) -> usize {
    match (du, dv) {
        (1, 0) => 0,
        (-1, 0) => 1,
        (0, 1) => 2,
        (0, -1) => 3,
        (1, 1) => 4,
        (-1, 1) => 5,
        (1, -1) => 6,
        _ => 7,
    }
}

/// A move found to lead nowhere, and one not found yet ([`Layer::moves`]). Any other is the floor it
/// leads to (its low 16 bits), how (2 bits) and what it costs (the top 14, saturating).
const NONE: u32 = u32::MAX;
const UNKNOWN: u32 = u32::MAX - 1;
/// The most a move's cost is kept as.
const MOST_COST: u32 = (1 << 14) - 1;

fn pack(to: u32, link: Link, cost: u32) -> u32 {
    to | (link as u32) << 16 | cost.min(MOST_COST) << 18
}

fn unpack(m: u32) -> (u32, Link, u32) {
    (m & 0xFFFF, Link::from_u8((m >> 16 & 3) as u8), m >> 18)
}

/// Whether floor `f` is the top of a barrier ([`surface::BARRIER`]): no floor at all to anyone.
pub(crate) fn barrier(f: &Floor) -> bool {
    f.surface & surface::BARRIER != 0
}

/// A tile as one profile walks it (see the module docs).
pub(crate) struct Layer {
    pub tile: Arc<Tile>,
    pub profile: Profile,
    /// The clearance a floor needs for the profile to stand on it.
    pub need: u8,
    /// Every floor of the window's clearance (0: no room to stand there at all).
    pub clear: Vec<u8>,
    /// For a profile that climbs (whose clearance does not count the walls it climbs onto): the
    /// clearance counting them, so a way that keeps off them costs less than one along them.
    pub tight: Vec<u8>,
    /// Every move of [`Layer::step`] from each floor of the core and the ring of columns round it,
    /// found once ([`pack`]ed, or [`NONE`]): a column's floors' moves from `moves[ring[c]]`
    /// (`u32::MAX` for a column of the rest of the window, whose moves are found when asked).
    pub ring: Vec<u32>,
    pub moves: Vec<[u32; 8]>,
    /// The core's first and one-past-last column along each axis, in the window.
    pub core: [i32; 2],
    /// The entrances' floors in the core, ascending (window floors).
    pub nodes: Vec<u32>,
    /// From an entrance (index into `nodes`) across a side: to the window floor just outside, how,
    /// and what it costs.
    pub inter: Vec<(u32, u32, Link, u32)>,
    /// From each entrance, the cost of the cheapest way inside the core to every other it reaches:
    /// `(entrance, cost)`, ascending by entrance.
    pub intra: Vec<OnceLock<Vec<(u32, u32)>>>,
    /// Into each entrance, the cost of the cheapest way inside the core from every other that
    /// reaches it: `(entrance, cost)`, ascending by entrance ([`Layer::intra_in`]).
    pub intra_in: Vec<OnceLock<Vec<(u32, u32)>>>,
}

/// The cheapest ways from one floor (or to one) inside a window: every floor's cost (`u32::MAX`:
/// not reached), the floor it was reached from, and how.
pub(crate) struct Field {
    pub dist: Vec<u32>,
    pub from: Vec<u32>,
    pub link: Vec<Link>,
}

impl Layer {
    pub fn new(config: &Config, tile: Arc<Tile>, profile: Profile) -> Layer {
        let reach = config.reach as u8;
        let need = ((profile.radius / config.cell).ceil() as i32).clamp(1, i32::from(reach)) as u8;
        let (t, m) = (config.tile as i32, config.margin() as i32);
        let mut layer = Layer {
            clear: Vec::new(),
            tight: Vec::new(),
            ring: Vec::new(),
            moves: Vec::new(),
            tile,
            profile,
            need,
            core: [m, m + t],
            nodes: Vec::new(),
            inter: Vec::new(),
            intra: Vec::new(),
            intra_in: Vec::new(),
        };
        let climbs = profile.cling || profile.climb > 0.0;
        layer.clear = layer.clearance(config.cell, reach, climbs);
        if climbs {
            layer.tight = layer.clearance(config.cell, reach, false);
        }
        layer.found_moves(config.cell);
        layer.entrances(config.cell);
        layer.intra = (0..layer.nodes.len()).map(|_| OnceLock::new()).collect();
        layer.intra_in = (0..layer.nodes.len()).map(|_| OnceLock::new()).collect();
        layer
    }

    /// Whether the profile stands on window floor `f`.
    pub fn passable(&self, f: u32) -> bool {
        self.clear[f as usize] >= self.need
    }

    /// Whether window column `c` (its `(u, v)`) is in the core.
    pub fn in_core(&self, c: u32) -> bool {
        let w = self.tile.width;
        let (u, v) = (c as i32 % w, c as i32 / w);
        u >= self.core[0] && u < self.core[1] && v >= self.core[0] && v < self.core[1]
    }

    /// The window column `(du, dv)` from column `c`, if in the window.
    pub fn beside(&self, c: u32, du: i32, dv: i32) -> Option<u32> {
        let w = self.tile.width;
        let (u, v) = (c as i32 % w + du, c as i32 / w + dv);
        (u >= 0 && v >= 0 && u < w && v < w).then(|| (v * w + u) as u32)
    }

    /// How the profile gets from floor `a` to floor `b` of a column `dist` metres across, if it
    /// does: both with the room for it (and neither a barrier's top), and between them a walk (no
    /// higher than a step, or up the land no steeper than its slope), a drop, or a climb (up a wall
    /// that rises from about `a`'s level, or down one).
    pub fn classify(&self, a: &Floor, b: &Floor, dist: f32) -> Option<Link> {
        let p = &self.profile;
        if a.room < p.height || b.room < p.height || barrier(a) || barrier(b) {
            return None;
        }
        let dy = b.y - a.y;
        let land = a.surface & b.surface & surface::LAND != 0;
        if dy > 0.0 {
            if (dy <= p.step || (land && dy <= p.slope * dist)) && a.y + a.room >= b.y + p.height {
                return Some(Link::Walk);
            }
            // A wall rising from about its feet, with room beside it to go up.
            let wall = b.base <= a.y + p.step && a.y + a.room >= b.y + p.height * 0.5;
            return (p.climbs(dy) && wall).then_some(Link::Climb);
        }
        let down = -dy;
        // Down through the other column's room from its own head's height.
        if b.y + b.room < a.y + p.height {
            return None;
        }
        if down <= p.step || (land && down <= p.slope * dist) {
            Some(Link::Walk)
        } else if down <= p.drop {
            Some(Link::Drop)
        } else if p.climbs(down) {
            Some(Link::Climb)
        } else {
            None
        }
    }

    /// What it costs to get from `a` to `b`, `dist` metres across (`straight` for a column's
    /// width, else diagonal), by `link`.
    pub fn cost(&self, a: &Floor, b: &Floor, link: Link, straight: bool, cell: f32) -> u32 {
        let across = if straight || integra_kernel::fault!("navigation.diagonal_cheap") { STRAIGHT } else { DIAGONAL };
        let rise = (b.y - a.y).abs() / cell;
        across
            + match link {
                Link::Walk => (rise * 20.0) as u32,
                Link::Drop => 100 + (rise * 25.0) as u32,
                Link::Climb => 100 + (rise * 120.0) as u32,
                Link::Jump => 300,
            }
    }

    /// Where the profile on window floor `f` gets to in the column `(du, dv)` from it (one of
    /// [`AROUND`]), if it does: the floor, how and what it costs. Of the floors there it stands
    /// on, the one it walks to with the least rise or fall; else the highest it drops to; else
    /// the lowest it climbs to. A diagonal step is taken only where both columns beside it are
    /// walked to as well (no corner is cut). Found when the layer was made for the floors of the
    /// core and the ring round it ([`Layer::moves`]), else now.
    pub fn step(&self, f: u32, du: i32, dv: i32, cell: f32) -> Option<(u32, Link, u32)> {
        let c = self.tile.column_of(f);
        if let Some(&first) = self.ring.get(c as usize).filter(|&&r| r != u32::MAX) {
            let m = self.moves[(first + f - self.tile.starts[c as usize]) as usize][direction(du, dv)];
            if m == NONE {
                return None;
            }
            if m != UNKNOWN {
                return Some(unpack(m));
            }
        }
        self.compute(f, du, dv, cell)
    }

    /// [`Layer::step`], found now.
    fn compute(&self, f: u32, du: i32, dv: i32, cell: f32) -> Option<(u32, Link, u32)> {
        let tile = &*self.tile;
        let c = tile.column_of(f);
        let n = self.beside(c, du, dv)?;
        let straight = du == 0 || dv == 0;
        if !straight {
            let side = |eu: i32, ev: i32| self.step(f, eu, ev, cell).is_some_and(|(_, link, _)| link == Link::Walk);
            if !side(du, 0) || (!side(0, dv) && !integra_kernel::fault!("navigation.diagonal_cuts_corner")) {
                return None;
            }
        }
        let dist = if straight { cell } else { cell * std::f32::consts::SQRT_2 };
        let a = &tile.floors[f as usize];
        let mut best: Option<(u32, Link, f32)> = None;
        for g in tile.column(n) {
            if !self.passable(g) {
                continue;
            }
            let b = &tile.floors[g as usize];
            let Some(link) = self.classify(a, b, dist) else { continue };
            let dy = b.y - a.y;
            let better = match best {
                None => true,
                Some((_, l, bdy)) => match (link, l) {
                    (Link::Walk, Link::Walk) => dy.abs() < bdy.abs(),
                    (Link::Walk, _) => true,
                    (_, Link::Walk) => false,
                    (Link::Drop, Link::Drop) => dy > bdy,
                    (Link::Drop, _) => true,
                    (_, Link::Drop) => false,
                    _ => dy.abs() < bdy.abs(),
                },
            };
            if better {
                best = Some((g, link, dy));
            }
        }
        if best.is_none()
            && straight
            && let Some(landing) = self.landing(f, du, dv, cell)
        {
            return Some(landing);
        }
        best.map(|(g, link, _)| {
            let along = self.tight.get(g as usize).is_some_and(|&t| t < self.need);
            (g, link, self.cost(a, &tile.floors[g as usize], link, straight, cell) + if along { HUG } else { 0 })
        })
    }

    /// The gaps the profile jumps from window floor `f`: to the floor, and what it costs.
    pub fn jumps(&self, f: u32, cell: f32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let jumps = &self.tile.jumps;
        let first = jumps.partition_point(|j| j.from < f);
        jumps[first..]
            .iter()
            .take_while(move |j| j.from == f)
            .filter(move |j| {
                let gap = (j.cells as f32 - 1.0) * cell;
                self.profile.jump > 0.0 && gap <= self.profile.jump && self.passable(j.to) && self.passable(j.from)
            })
            .map(|j| (j.to, j.cells as u32 * STRAIGHT + 300))
    }

    /// Every floor's clearance (see the module docs): what stops a body is a column it could not
    /// stand beside, unless (`lenient`) it climbs onto it.
    fn clearance(&self, cell: f32, reach: u8, lenient: bool) -> Vec<u8> {
        let tile = &*self.tile;
        let p = self.profile;
        let w = tile.width;
        let mut clear = vec![0u8; tile.floors.len()];
        let mut queue = VecDeque::new();
        for c in 0..(w * w) as u32 {
            for f in tile.column(c) {
                let a = &tile.floors[f as usize];
                if a.room < p.height || barrier(a) {
                    continue;
                }
                let stopped = AROUND.iter().any(|&(du, dv)| {
                    let Some(n) = self.beside(c, du, dv) else { return false };
                    let dist = if du == 0 || dv == 0 { cell } else { cell * std::f32::consts::SQRT_2 };
                    // A barrier stops a body beside it as a wall does, whatever its height, unless
                    // it lies lower than a step (a drop, which stops nothing).
                    let open = tile.column(n).is_empty()
                        || tile.column(n).any(|g| {
                            let b = &tile.floors[g as usize];
                            if barrier(b) {
                                return b.y < a.y - p.step;
                            }
                            let land = a.surface & b.surface & surface::LAND != 0;
                            let rise = b.y - a.y;
                            let beside = (rise <= p.step || (land && rise <= p.slope * dist))
                                && b.y + b.room >= a.y.max(b.y) + p.height;
                            beside || (lenient && rise > 0.0 && p.climbs(rise) && b.base <= a.y + p.step)
                        });
                    !open
                });
                if stopped {
                    clear[f as usize] = 1;
                    queue.push_back(f);
                } else {
                    clear[f as usize] = reach;
                }
            }
        }
        while let Some(f) = queue.pop_front() {
            let next = clear[f as usize] + 1;
            if next >= reach {
                continue;
            }
            let c = tile.column_of(f);
            let a = tile.floors[f as usize];
            for &(du, dv) in &AROUND {
                let Some(n) = self.beside(c, du, dv) else { continue };
                let dist = if du == 0 || dv == 0 { cell } else { cell * std::f32::consts::SQRT_2 };
                for g in tile.column(n) {
                    let b = tile.floors[g as usize];
                    if clear[g as usize] > next && self.classify(&a, &b, dist) == Some(Link::Walk) {
                        clear[g as usize] = next;
                        queue.push_back(g);
                    }
                }
            }
        }
        clear
    }

    /// The tile's entrances along the four sides of its core (see the module docs).
    fn entrances(&mut self, cell: f32) {
        let tile = self.tile.clone();
        let w = tile.width;
        let [lo, hi] = self.core;
        // Each side: the column inside at a place along it, and which way is out.
        let sides: [(i32, i32, bool); 4] = [(0, -1, false), (1, 0, true), (0, 1, false), (-1, 0, true)];
        // Each entrance: its floor inside, the floor across, and the move across (if any).
        type Found = (u32, u32, Option<(Link, u32)>);
        // A run: its start, its length, its last floors inside and across, every place's floors.
        type Run = (i32, i32, u32, u32, Vec<(u32, u32)>);
        let mut found: Vec<Found> = Vec::new();
        for (du, dv, along_z) in sides {
            let fixed = if du + dv > 0 { hi - 1 } else { lo };
            let mut runs: Vec<Run> = Vec::new();
            let mut open: Vec<usize> = Vec::new();
            for p in lo..hi {
                let (u, v) = if along_z { (fixed, p) } else { (p, fixed) };
                let a = (v * w + u) as u32;
                let Some(o) = self.beside(a, du, dv) else { continue };
                let mut pairs: Vec<(u32, u32)> = Vec::new();
                for fa in tile.column(a).filter(|&f| self.passable(f)) {
                    if let Some((fo, _, _)) = self.step(fa, du, dv, cell) {
                        pairs.push((fa, fo));
                    }
                }
                for fo in tile.column(o).filter(|&f| self.passable(f)) {
                    if let Some((fa, _, _)) = self.step(fo, -du, -dv, cell)
                        && !pairs.contains(&(fa, fo))
                    {
                        pairs.push((fa, fo));
                    }
                }
                pairs.sort_unstable();
                let mut still = Vec::new();
                for (fa, fo) in pairs {
                    let walked = |x: u32, y: u32| {
                        let (a, b) = (&tile.floors[x as usize], &tile.floors[y as usize]);
                        self.classify(a, b, cell) == Some(Link::Walk) && self.classify(b, a, cell) == Some(Link::Walk)
                    };
                    let run = open.iter().copied().find(|&r| {
                        let (_, _, la, lo_, _) = &runs[r];
                        !still.contains(&r) && walked(*la, fa) && walked(*lo_, fo)
                    });
                    match run {
                        Some(r) => {
                            let run = &mut runs[r];
                            run.1 += 1;
                            run.2 = fa;
                            run.3 = fo;
                            run.4.push((fa, fo));
                            still.push(r);
                        }
                        None => {
                            runs.push((p, 1, fa, fo, vec![(fa, fo)]));
                            still.push(runs.len() - 1);
                        }
                    }
                }
                open = still;
            }
            for (_, len, _, _, places) in &runs {
                let picks: Vec<usize> =
                    if *len < 10 { vec![(*len / 2) as usize] } else { vec![1, (*len - 2) as usize] };
                for i in picks {
                    let (fa, fo) = places[i];
                    let out = self.step(fa, du, dv, cell).filter(|(g, _, _)| *g == fo).map(|(_, l, c)| (l, c));
                    found.push((fa, fo, out));
                }
            }
        }
        let mut nodes: Vec<u32> = found.iter().map(|e| e.0).collect();
        nodes.sort_unstable();
        nodes.dedup();
        self.inter = found
            .iter()
            .filter_map(|&(fa, fo, out)| {
                let (link, cost) = out?;
                Some((nodes.binary_search(&fa).expect("listed") as u32, fo, link, cost))
            })
            .collect();
        self.inter.sort_unstable_by_key(|e| (e.0, e.1));
        self.inter.dedup_by_key(|e| (e.0, e.1));
        self.nodes = nodes;
    }

    /// The entrance window floor `f` is, if it is one.
    pub fn node(&self, f: u32) -> Option<u32> {
        self.nodes.binary_search(&f).ok().map(|i| i as u32)
    }

    /// The cheapest ways from window floor `start` (or, `reverse`, to it) over passable floors
    /// (only the core's, if `core`), stopping once every floor of `targets` is found (with none,
    /// once every floor is).
    pub fn field(&self, start: u32, cell: f32, core: bool, reverse: bool, targets: Option<&[u32]>) -> Field {
        self.field_from(&[(start, 0)], cell, core, reverse, targets)
    }

    /// [`Layer::field`] from (or, `reverse`, to) several window floors at once, each costing what
    /// it is given to begin with (ties by floor): the cheapest way from (to) whichever of them.
    pub fn field_from(
        &self,
        seeds: &[(u32, u32)],
        cell: f32,
        core: bool,
        reverse: bool,
        targets: Option<&[u32]>,
    ) -> Field {
        let n = self.tile.floors.len();
        let mut field = Field { dist: vec![u32::MAX; n], from: vec![u32::MAX; n], link: vec![Link::Walk; n] };
        let mut open = BinaryHeap::new();
        for &(f, d) in seeds.iter().filter(|&&(f, _)| self.passable(f)) {
            if d < field.dist[f as usize] {
                field.dist[f as usize] = d;
                open.push(Reverse((d, f)));
            }
        }
        let mut left = targets.map_or(usize::MAX, <[u32]>::len);
        while let Some(Reverse((d, f))) = open.pop() {
            if d > field.dist[f as usize] {
                continue;
            }
            if targets.is_some_and(|t| t.binary_search(&f).is_ok()) {
                left -= 1;
                if left == 0 {
                    break;
                }
            }
            self.each_move(f, cell, core, reverse, |g, link, cost| {
                let nd = d.saturating_add(cost);
                if nd < field.dist[g as usize] {
                    field.dist[g as usize] = nd;
                    field.from[g as usize] = f;
                    field.link[g as usize] = link;
                    open.push(Reverse((nd, g)));
                }
            });
        }
        field
    }

    /// Every move from window floor `f` (or, `reverse`, into it): its neighbours' floors and the
    /// gaps it jumps, each with how and what it costs, inside the core only if `core`.
    pub fn each_move(&self, f: u32, cell: f32, core: bool, reverse: bool, mut each: impl FnMut(u32, Link, u32)) {
        let tile = &*self.tile;
        let c = tile.column_of(f);
        for &(du, dv) in &AROUND {
            let Some(n) = self.beside(c, du, dv) else { continue };
            if core && !self.in_core(n) {
                continue;
            }
            if reverse && (du == 0 || dv == 0) {
                // Drops landing further out than the column beside (`Layer::landing`).
                for k in 2..=i32::from(self.need) + 1 {
                    let Some(m) = self.beside(c, du * k, dv * k) else { break };
                    if core && !self.in_core(m) {
                        break;
                    }
                    for g in tile.column(m).filter(|&g| self.passable(g)) {
                        if let Some((to, Link::Drop, cost)) = self.step(g, -du, -dv, cell)
                            && to == f
                        {
                            each(g, Link::Drop, cost);
                        }
                    }
                }
            }
            if reverse {
                for g in tile.column(n).filter(|&g| self.passable(g)) {
                    if let Some((to, link, cost)) = self.step(g, -du, -dv, cell)
                        && to == f
                    {
                        each(g, link, cost);
                    }
                }
            } else if let Some((g, link, cost)) = self.step(f, du, dv, cell) {
                each(g, link, cost);
            }
        }
        if reverse {
            for j in tile.jumps.iter().filter(|j| j.to == f) {
                if (!core || self.in_core(tile.column_of(j.from))) && self.jumps(j.from, cell).any(|(to, _)| to == f) {
                    each(j.from, Link::Jump, j.cells as u32 * STRAIGHT + 300);
                }
            }
        } else {
            for (g, cost) in self.jumps(f, cell) {
                if !core || self.in_core(tile.column_of(g)) {
                    each(g, Link::Jump, cost);
                }
            }
        }
    }
}

impl Layer {
    /// The cheapest way inside the core from window floor `from` to `to` (A*, octile distance in
    /// columns, ties by floor): every floor after `from` with how it is reached, if there is one.
    pub fn route(&self, from: u32, to: u32, cell: f32) -> Option<Vec<(u32, Link)>> {
        if !self.passable(from) || !self.passable(to) {
            return None;
        }
        let tile = &*self.tile;
        let goal = tile.global(tile.column_of(to));
        let h = |f: u32| {
            let (i, k) = tile.global(tile.column_of(f));
            octile(i - goal.0, k - goal.1)
        };
        let n = tile.floors.len();
        let (mut dist, mut back, mut link) = (vec![u32::MAX; n], vec![u32::MAX; n], vec![Link::Walk; n]);
        dist[from as usize] = 0;
        let mut open = BinaryHeap::new();
        open.push(Reverse((h(from), from)));
        while let Some(Reverse((score, f))) = open.pop() {
            let d = dist[f as usize];
            if score > d.saturating_add(h(f)) {
                continue;
            }
            if f == to {
                let mut way = Vec::new();
                let mut at = to;
                while at != from {
                    way.push((at, link[at as usize]));
                    at = back[at as usize];
                }
                way.reverse();
                return Some(way);
            }
            self.each_move(f, cell, true, false, |g, l, cost| {
                let nd = d.saturating_add(cost);
                if nd < dist[g as usize] {
                    dist[g as usize] = nd;
                    back[g as usize] = f;
                    link[g as usize] = l;
                    open.push(Reverse((nd.saturating_add(h(g)), g)));
                }
            });
        }
        None
    }
}

/// The octile distance across `(di, dk)` columns, in costs: never more than the cheapest way.
pub(crate) fn octile(di: i32, dk: i32) -> u32 {
    let (a, b) = (di.unsigned_abs(), dk.unsigned_abs());
    let (long, short) = if a > b { (a, b) } else { (b, a) };
    long * STRAIGHT + short * (DIAGONAL - STRAIGHT)
}

impl Layer {
    /// Where the profile on window floor `f` lands dropping off a ledge the way `(du, dv)` (a
    /// straight one) when the column below the ledge is too near its wall to stand in: the first
    /// floor it stands on further out, within its clearance's need and a column, lower than `f`
    /// by more than a step and no more than its drop, with nothing between rising over that floor
    /// by more than a step. The floor, a [`Link::Drop`], and what it costs.
    fn landing(&self, f: u32, du: i32, dv: i32, cell: f32) -> Option<(u32, Link, u32)> {
        let tile = &*self.tile;
        let a = tile.floors[f as usize];
        let c = tile.column_of(f);
        let p = &self.profile;
        let below = |g: &Floor| a.y - g.y > p.step && a.y - g.y <= p.drop;
        // Over a ledge: the column beside has nothing as high as a step under its feet.
        let next = self.beside(c, du, dv)?;
        if tile.column(next).any(|g| tile.floors[g as usize].y >= a.y - p.step) {
            return None;
        }
        for k in 2..=i32::from(self.need) + 1 {
            let col = self.beside(c, du * k, dv * k)?;
            let found = tile.column(col).filter(|&g| self.passable(g)).find(|&g| {
                let b = tile.floors[g as usize];
                below(&b)
                    && b.y + b.room >= a.y + p.height
                    && (1..k).all(|j| {
                        self.beside(c, du * j, dv * j).is_some_and(|m| {
                            tile.column(m).all(|h| {
                                let h = tile.floors[h as usize];
                                h.y <= b.y + p.step || h.base >= a.y + p.height
                            })
                        })
                    })
            });
            if let Some(g) = found {
                let b = tile.floors[g as usize];
                return Some((g, Link::Drop, self.cost(&a, &b, Link::Drop, true, cell) + (k as u32 - 1) * STRAIGHT));
            }
        }
        None
    }
}

impl Layer {
    /// Every move from each floor of the core and the ring of columns round it ([`Layer::moves`]):
    /// the straight ones first, then the diagonal ones (which ask the straight ones beside them).
    fn found_moves(&mut self, cell: f32) {
        let tile = self.tile.clone();
        let w = tile.width;
        let (lo, hi) = (self.core[0] - 1, self.core[1] + 1);
        let mut ring = vec![u32::MAX; (w * w) as usize];
        let mut count = 0u32;
        for v in lo..hi {
            for u in lo..hi {
                let c = (v * w + u) as u32;
                ring[c as usize] = count;
                count += tile.column(c).len() as u32;
            }
        }
        self.ring = ring;
        self.moves = vec![[UNKNOWN; 8]; count as usize];
        let encode = |m: Option<(u32, Link, u32)>| m.map_or(NONE, |(g, link, cost)| pack(g, link, cost));
        for pass in [0..4, 4..8] {
            let mut found = self.moves.clone();
            for v in lo..hi {
                for u in lo..hi {
                    let c = (v * w + u) as u32;
                    let first = self.ring[c as usize];
                    for f in tile.column(c) {
                        let at = (first + f - tile.starts[c as usize]) as usize;
                        for d in pass.clone() {
                            let (du, dv) = AROUND[d];
                            found[at][d] = encode(self.compute(f, du, dv, cell));
                        }
                    }
                }
            }
            self.moves = found;
        }
    }
}

impl Layer {
    /// From entrance `e`, the cost of the cheapest way inside the core to every other entrance it
    /// reaches (`(entrance, cost)`, ascending by entrance): found the first time it is asked
    /// (Dijkstra from it, stopping once every entrance is found), and kept.
    pub fn intra(&self, e: u32, cell: f32) -> &[(u32, u32)] {
        self.intra[e as usize].get_or_init(|| {
            let field = self.field(self.nodes[e as usize], cell, true, false, Some(&self.nodes));
            (0..self.nodes.len() as u32)
                .filter(|&j| j != e)
                .filter_map(|j| {
                    let d = field.dist[self.nodes[j as usize] as usize];
                    (d != u32::MAX).then_some((j, d))
                })
                .collect()
        })
    }
}

impl Layer {
    /// Into entrance `e`, the cost of the cheapest way inside the core from every other entrance
    /// that reaches it (`(entrance, cost)`, ascending by entrance): what [`Layer::intra`] says of
    /// the ways the other way round, found the first time it is asked (Dijkstra into it, stopping
    /// once every entrance is found), and kept.
    pub fn intra_in(&self, e: u32, cell: f32) -> &[(u32, u32)] {
        self.intra_in[e as usize].get_or_init(|| {
            let field = self.field(self.nodes[e as usize], cell, true, true, Some(&self.nodes));
            (0..self.nodes.len() as u32)
                .filter(|&j| j != e)
                .filter_map(|j| {
                    let d = field.dist[self.nodes[j as usize] as usize];
                    (d != u32::MAX).then_some((j, d))
                })
                .collect()
        })
    }
}
