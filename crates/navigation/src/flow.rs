//! Flow fields: from every floor within a reach of one goal, which way to go to get there the
//! cheapest way, worked out once for everyone bound for it instead of a path each ([`Flow`]: fine,
//! for a goal near); and from every entrance, however far, the next one on the cheapest way
//! ([`Beacon`]: a goal a whole map away, its floors worked out only where an agent asks).

use crate::layer::Layer;
use crate::profile::{Link, Profile};
use crate::query::{Corner, GOAL, Limits, Path, Query, Via, end, pulled};
use crate::{Map, Spot};
use integra_kernel::math::Vec3;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Arc, Mutex};

/// Which way to go from each floor reached, towards one goal (see the module docs).
#[derive(Clone, Debug, Default)]
pub struct Flow {
    goal: Option<Spot>,
    /// Per floor reached: the column it moves to next (`(du, dv)`), and what is left to pay.
    next: Map<u64, (i8, i8, u32)>,
}

impl Flow {
    /// Whether it reaches anything at all.
    pub fn is_empty(&self) -> bool {
        self.next.is_empty()
    }

    /// How many floors it reaches.
    pub fn len(&self) -> usize {
        self.next.len()
    }

    /// Which way (flat, unit) to go from `at` (an agent's feet), and what is left to pay to the
    /// goal: `None` where it reaches no floor `at` stands on, or `at` is on the goal.
    pub fn way(&self, query: &Query, at: Vec3) -> Option<(Vec3, u32)> {
        let spot = query.locate(at, 0.0)?;
        if Some(spot) == self.goal {
            return None;
        }
        let &(du, dv, left) = self.next.get(&spot.key())?;
        Some((Vec3::new(f32::from(du), 0.0, f32::from(dv)).normalize_or_zero(), left))
    }
}

impl Query<'_> {
    /// The flow towards `goal` (a floor's point) from every floor within `reach` metres of it
    /// across (in rings of columns), at most `most` floors: Dijkstra outwards from the goal over
    /// the moves into each floor, ties by cost then floor.
    pub fn flow(&self, goal: Vec3, reach: f32, most: usize) -> Flow {
        let mut flow = Flow::default();
        let Some(g) = self.locate(goal, 1.0) else { return flow };
        flow.goal = Some(g);
        let rings = (reach / self.cell()).ceil() as i32;
        let mut cost: Map<u64, u32> = Map::default();
        cost.insert(g.key(), 0);
        let mut open = BinaryHeap::new();
        open.push(Reverse((0u32, g.key())));
        while let Some(Reverse((d, key))) = open.pop() {
            if cost.get(&key).is_some_and(|&c| c < d) {
                continue;
            }
            if flow.next.len() >= most {
                break;
            }
            let here = Spot::of_key(key);
            let layer = self.layer_at(here.i, here.k);
            let Some(f) = Self::floor_in(&layer, here) else { continue };
            let cell = self.cell();
            layer.each_move(f, cell, false, true, |from, _, c| {
                let s = Self::spot_in(&layer, from);
                if (s.i - g.i).abs() > rings || (s.k - g.k).abs() > rings {
                    return;
                }
                let nd = d.saturating_add(c);
                let sk = s.key();
                if cost.get(&sk).is_none_or(|&old| nd < old) {
                    cost.insert(sk, nd);
                    let (du, dv) = ((here.i - s.i).clamp(-1, 1), (here.k - s.k).clamp(-1, 1));
                    flow.next.insert(sk, (du as i8, dv as i8, nd));
                    open.push(Reverse((nd, sk)));
                }
            });
        }
        flow
    }
}

/// A flow field over the entrances ([`Query::beacon`]): from every entrance that reaches one goal,
/// what is left to pay to get there the cheapest way and the next entrance on it, worked out once
/// for everyone bound for it, however far (a camp, a shrine across a whole battlefield) — where a
/// fine [`Flow`] over every floor would be hundreds of thousands of them. The floors between are
/// worked out a tile at a time, the first time an agent in that tile asks ([`Query::lead`]), and
/// kept with it.
pub struct Beacon {
    /// The goal asked for, and who walks to it.
    to: Vec3,
    profile: Profile,
    /// The goal's floor.
    goal: Option<Spot>,
    /// Per entrance reached (by key): what is left to pay, and the next entrance (or the goal).
    lead: Map<u64, Lead>,
    /// Every tile it read, and which tile it was ([`Query::holds`]).
    read: Vec<([i32; 2], u64)>,
    /// Each tile's floors' way on, found when first asked ([`Beacon::within`]).
    tiles: Mutex<Map<[i32; 2], Arc<Within>>>,
}

/// An entrance's way to a beacon's goal: what is left to pay, the next entrance ([`GOAL`]: the
/// goal itself, inside its tile), how that is reached, and whether this is the cheapest (settled).
#[derive(Clone, Copy, Debug)]
struct Lead {
    left: u32,
    next: u64,
    via: Via,
    settled: bool,
}

/// A beacon's way on from every floor of one tile's core ([`Beacon::within`]): the tile as it
/// was walked, and per window floor the next floor towards the goal and how (`u32::MAX`: none:
/// where it leaves the tile, or is the goal, or reaches neither).
struct Within {
    layer: Arc<Layer>,
    next: Vec<u32>,
    link: Vec<Link>,
}

impl Beacon {
    /// The goal it leads to, as asked for.
    pub fn goal(&self) -> Vec3 {
        self.to
    }

    /// Who it leads.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Whether it leads from anywhere at all.
    pub fn is_empty(&self) -> bool {
        self.lead.is_empty()
    }

    /// How many entrances it leads from.
    pub fn len(&self) -> usize {
        self.lead.len()
    }

    /// Where entrance `key` leaves its tile on the way to the goal: the floor just across and how
    /// it is reached, if its way on leaves its tile at once.
    fn across(&self, key: u64) -> Option<(u64, Link)> {
        self.lead.get(&key).and_then(|l| match l.via {
            Via::Across(link) => Some((l.next, link)),
            _ => None,
        })
    }

    /// The way on from every floor of the core of the tile `spot` is in, as `query` walks it:
    /// the cheapest way into the tile's entrances that leave it at once (each costing what is
    /// left from it) and into the goal, if it is there (Dijkstra into them all), found the first
    /// time it is asked and kept.
    fn within(&self, query: &Query, spot: Spot) -> Arc<Within> {
        let layer = query.layer_at(spot.i, spot.k);
        let coord = layer.tile.coord;
        if let Some(w) = self.tiles.lock().expect("no panic holds it").get(&coord) {
            return w.clone();
        }
        let mut seeds: Vec<(u32, u32)> = layer
            .nodes
            .iter()
            .filter_map(|&n| {
                let key = Query::spot_in(&layer, n).key();
                self.across(key).and(self.lead.get(&key)).map(|l| (n, l.left))
            })
            .collect();
        if let Some(g) = self.goal
            && let Some(f) =
                Query::floor_in(&layer, g).filter(|_| layer.tile.local(g.i, g.k).is_some_and(|c| layer.in_core(c)))
        {
            seeds.push((f, 0));
        }
        let field = layer.field_from(&seeds, query.cell(), true, true, None);
        let within = Arc::new(Within { next: field.from, link: field.link, layer });
        self.tiles.lock().expect("no panic holds it").entry(coord).or_insert(within).clone()
    }
}

/// Note that entrance `key` reaches the goal for `left` through `next` (by `via`), if that is
/// cheaper than it was known to.
fn offer(
    lead: &mut Map<u64, Lead>,
    open: &mut BinaryHeap<Reverse<(u32, u64)>>,
    key: u64,
    left: u32,
    next: u64,
    via: Via,
) {
    if lead.get(&key).is_some_and(|l| l.settled || l.left <= left) {
        return;
    }
    lead.insert(key, Lead { left, next, via, settled: false });
    open.push(Reverse((left, key)));
}

impl Query<'_> {
    /// The beacon towards `goal` (a floor's point) from every entrance within `reach` metres of
    /// it across (in rings of columns) that reaches it, at most `most` entrances: Dijkstra
    /// outwards from the goal over the ways into each entrance (inside its tile: its
    /// [`Layer::intra_in`]; across a side: from the entrances of the tiles beside it), ties by
    /// cost then entrance. It builds every tile it reaches, once.
    pub fn beacon(&self, goal: Vec3, reach: f32, most: usize) -> Beacon {
        let mut beacon = Beacon {
            to: goal,
            profile: *self.profile(),
            goal: None,
            lead: Map::default(),
            read: Vec::new(),
            tiles: Mutex::new(Map::default()),
        };
        let Some(g) = self.locate(goal, 1.0) else { return beacon };
        let cell = self.cell();
        let rings = (reach / cell).ceil().min(i32::MAX as f32 / 2.0) as i32;
        let within = |s: Spot| (s.i - g.i).abs() <= rings && (s.k - g.k).abs() <= rings;
        let home = self.layer_at(g.i, g.k);
        let gf = Self::floor_in(&home, g).expect("located");
        let field = home.field(gf, cell, true, true, Some(&home.nodes));
        let (mut lead, mut open) = (Map::default(), BinaryHeap::new());
        for &n in &home.nodes {
            let d = field.dist[n as usize];
            if d != u32::MAX {
                offer(&mut lead, &mut open, Self::spot_in(&home, n).key(), d, GOAL, Via::Goal);
            }
        }
        // Into each floor just across a side, from the entrances of the tiles beside it: the
        // goal's tile (from behind a wall in it, the way is out of it and back in) and those beside
        // every one an entrance settled in, read once.
        let mut across: Map<u64, Vec<(u64, u32, Link)>> = Map::default();
        let mut read: Map<[i32; 2], u64> = Map::default();
        let ways_out = |side: &Layer, across: &mut Map<u64, Vec<(u64, u32, Link)>>| {
            for &(y, fo, link, c) in &side.inter {
                let from = Self::spot_in(side, side.nodes[y as usize]).key();
                across.entry(Self::spot_in(side, fo).key()).or_default().push((from, c, link));
            }
        };
        read.insert(home.tile.coord, home.tile.id);
        ways_out(&home, &mut across);
        let mut settled = 0;
        while let Some(Reverse((left, key))) = open.pop() {
            let Some(l) = lead.get_mut(&key) else { continue };
            if l.settled || l.left < left {
                continue;
            }
            if settled >= most {
                break;
            }
            l.settled = true;
            settled += 1;
            let spot = Spot::of_key(key);
            let here = self.layer_at(spot.i, spot.k);
            read.insert(here.tile.coord, here.tile.id);
            let Some(e) = Self::floor_in(&here, spot).and_then(|f| here.node(f)) else { continue };
            for &(y, c) in here.intra_in(e, cell) {
                let from = Self::spot_in(&here, here.nodes[y as usize]);
                if within(from) {
                    offer(&mut lead, &mut open, from.key(), left.saturating_add(c), key, Via::Inside);
                }
            }
            let [ti, tk] = here.tile.coord;
            for coord in [[ti + 1, tk], [ti - 1, tk], [ti, tk + 1], [ti, tk - 1]] {
                if let std::collections::hash_map::Entry::Vacant(slot) = read.entry(coord) {
                    let side = self.layer_of(coord);
                    slot.insert(side.tile.id);
                    ways_out(&side, &mut across);
                }
            }
            for &(from, c, link) in across.get(&key).map_or(&[][..], Vec::as_slice) {
                if within(Spot::of_key(from)) {
                    offer(&mut lead, &mut open, from, left.saturating_add(c), key, Via::Across(link));
                }
            }
        }
        lead.retain(|_, l| l.settled);
        beacon.goal = Some(g);
        beacon.lead = lead;
        beacon.read = read.into_iter().collect();
        beacon.read.sort_unstable();
        beacon
    }

    /// Find the ways out of every entrance `beacon` leads from ([`Layer::intra`], kept with its
    /// tile), which a search over the same ground asks for: all at once, ahead (as the ground
    /// loads), rather than an entrance at a time in the middle of the searches after it.
    pub fn ready(&self, beacon: &Beacon) {
        let mut keys: Vec<u64> = beacon.lead.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let spot = Spot::of_key(key);
            let layer = self.layer_at(spot.i, spot.k);
            if let Some(e) = Self::floor_in(&layer, spot).and_then(|f| layer.node(f)) {
                let _ = layer.intra(e, self.cell());
            }
        }
    }

    /// Whether `beacon` holds here as it was made: every tile it read is the same tile now, so
    /// making it again would make the same (a world whose navigation changed elsewhere).
    pub fn holds(&self, beacon: &Beacon) -> bool {
        *self.profile() == beacon.profile
            && beacon.read.iter().all(|&(coord, id)| self.mesh.tile(self.source, coord).id == id)
    }

    /// The way from `from` (an agent's feet) along `beacon` (to its goal): straight where that
    /// is walked; else from floor to floor of each tile it crosses (the tile's way on, worked out
    /// once: [`Beacon::within`]) and across into the next, as far as `limits` refine, pulled into
    /// corners (`refine`, `corners`, `snap`; it searches nothing, so `nodes` and `room` are not
    /// asked). None where the beacon leads from nowhere it stands.
    pub fn lead(&self, beacon: &Beacon, from: Vec3, limits: Limits) -> Path {
        let Some(goal) = beacon.goal else { return Path::default() };
        let Some(start) = self.locate(from, limits.snap) else { return Path::default() };
        if start == goal || self.walkable(start, goal) {
            let corners = vec![Corner { at: end(self, goal, beacon.to), link: Link::Walk }];
            return Path { corners, whole: true, expanded: 0 };
        }
        let refine = (limits.refine / self.cell()).ceil();
        let mut ask = if refine.is_finite() && refine < u32::MAX as f32 { refine as usize } else { usize::MAX };
        let enough = |cells: &[(Spot, Link)], ask: &mut usize| {
            if cells.len() <= *ask || limits.corners == usize::MAX {
                return false;
            }
            *ask = ask.saturating_mul(2);
            self.pull(cells, limits.corners + 1).len() > limits.corners
        };
        let mut cells = vec![(start, Link::Walk)];
        let mut at = start;
        // However it goes, no further than every floor of every tile it read once.
        for _ in 0..beacon.read.len().max(1) {
            let tile = beacon.within(self, at);
            let Some(mut f) = Self::floor_in(&tile.layer, at) else { return Path::default() };
            while tile.next[f as usize] != u32::MAX {
                let to = tile.next[f as usize];
                cells.push((Self::spot_in(&tile.layer, to), tile.link[f as usize]));
                f = to;
                if enough(&cells, &mut ask) {
                    return pulled(self, &cells, limits, goal, beacon.to, false, true);
                }
            }
            let key = Self::spot_in(&tile.layer, f).key();
            if key == goal.key() {
                return pulled(self, &cells, limits, goal, beacon.to, true, true);
            }
            // Across into the next tile, or nowhere it leads from.
            let Some((next, link)) = beacon.across(key) else {
                return if cells.len() > 1 {
                    pulled(self, &cells, limits, goal, beacon.to, false, false)
                } else {
                    Path::default()
                };
            };
            at = Spot::of_key(next);
            cells.push((at, link));
            if enough(&cells, &mut ask) {
                return pulled(self, &cells, limits, goal, beacon.to, false, true);
            }
        }
        pulled(self, &cells, limits, goal, beacon.to, false, false)
    }
}
