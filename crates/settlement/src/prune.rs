//! Every way laid for a reason ([`crate::recipe::Prune`]). The streets grow over the whole valley
//! floor before a building is placed, and the buildings then stand only where they fit, so once
//! the lots stand the roads that serve nothing are taken up again, as a town's unused tracks
//! grass over:
//!
//! - **What a road serves**: the buildings fronting it (as far along it as their frontage, and
//!   [`crate::recipe::Prune::past`] on), a resource's yard or a landmark it comes to, an exit, a
//!   gate, the plaza, and the roads it meets that are kept.
//! - **Dead ends** are cut back to the last thing they serve, again and again, so a branch of
//!   empty piers is taken up branch by branch.
//! - **Links** with nothing along them (a stretch between two junctions) stay only where the way
//!   round without them is more than [`crate::recipe::Prune::detour`] times as long.
//! - **The land** a taken-up road graded, claimed and painted goes back to what it was, except
//!   where a kept road reaches.
//!
//! What refers to a road (a lot, a gate) is pointed at what is left of it; a road cut in the
//! middle becomes two. It runs between the frontage and the bridges, so nothing is built on a
//! road taken up.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use integra_terrain::Grid;
use integra_terrain::num::{max, order_key};

use crate::planner::{Claim, Planner};
use crate::{Lot, Road};

/// How near a road's end comes to another road's centre line to meet it, past that road's half
/// width, metres.
const MEET: f32 = 2.5;
/// How near a road comes to a resource's yard, a landmark, an exit or the plaza to serve it,
/// metres past its edge.
const REACH: f32 = 4.0;
/// How far from a building's plot (past its road's width and `past`) the road beside it is
/// still what its frontage serves, metres.
const BESIDE: f32 = 4.0;

/// Take up the roads that serve nothing, if the recipe asks.
pub fn prune(p: &mut Planner) {
    let Some(spec) = p.recipe.prune.clone() else { return };
    if p.roads.is_empty() {
        return;
    }
    let roads = p.roads.clone();
    let arcs: Vec<Vec<f32>> = roads.iter().map(arc).collect();
    let n = roads.len();
    // Per road: the point ranges it serves, the points it must keep, where it breaks.
    let mut served: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut anchored: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut breaks: Vec<Vec<usize>> = roads.iter().map(|r| vec![0, r.points.len() - 1]).collect();

    // The roads out through the passes carry what the town lives by: kept whole.
    let out = p.recipe.exits.as_ref().and_then(|e| p.recipe.road(&e.road));
    for (r, road) in roads.iter().enumerate() {
        if out == Some(road.kind as usize) {
            served[r].push((0, road.points.len() - 1));
        }
    }
    // The buildings fronting a road, as far as their frontage and `past` on.
    for lot in &p.lots {
        if lot.road == u32::MAX {
            continue;
        }
        let r = lot.road as usize;
        served[r].push(frontage(&roads[r], &arcs[r], lot, spec.past));
    }
    // What a road comes to: the nearest point of it within reach of each (a place's rectangle,
    // a point's a degenerate one).

    let mut near: Vec<([f32; 4], f32)> = Vec::new();
    for lot in p.lots.iter().filter(|l| l.road == u32::MAX) {
        near.push((lot.front.map_or(lot.footprint, |f| union(lot.footprint, f)), REACH));
    }
    for s in &p.sites {
        near.push((point([s.x, s.z]), s.radius + REACH));
    }
    for e in &p.exits {
        near.push((point([e[0], e[2]]), REACH));
    }
    // The plaza: what every way is measured from.
    let plaza = (p.plaza().rect(), MEET);
    let mut hub: Vec<(usize, usize)> = Vec::new();
    // A road coming to a place runs on into it as far as it reaches (onto the plaza, into a yard,
    // out to the map's edge): all of it within reach is served, its nearest point anchored.
    for (r, road) in roads.iter().enumerate() {
        for (i, &(at, reach)) in near.iter().chain([&plaza]).enumerate() {
            let (k, d) = nearest(road, at);
            if d > reach {
                continue;
            }
            anchored[r].push(k);
            if i == near.len() {
                hub.push((r, k));
            }
            let inside = |q: &[f32; 3]| outside(at, [q[0], q[2]]) <= reach;
            let k0 = (0..k).rev().take_while(|&j| inside(&road.points[j])).last().unwrap_or(k);
            let k1 = (k + 1..road.points.len()).take_while(|&j| inside(&road.points[j])).last().unwrap_or(k);
            if k1 > k0 {
                served[r].push((k0, k1));
            }
        }
    }
    if let Some(b) = &p.boundary {
        for g in &b.gates {
            let r = g.road as usize;
            anchored[r].push(nearest(&roads[r], point([g.at[0], g.at[2]])).0);
        }
    }
    // Where roads meet: each road's ends on the roads they come to.
    let mut meets: Vec<((usize, usize), (usize, usize))> = Vec::new();
    for (a, road) in roads.iter().enumerate() {
        for end in [0, road.points.len() - 1] {
            let q = road.points[end];
            for (b, other) in roads.iter().enumerate() {
                if a == b {
                    continue;
                }
                let (k, d) = nearest(other, point([q[0], q[2]]));
                if d <= other.width * 0.5 + MEET {
                    meets.push(((a, end), (b, k)));
                    breaks[b].push(k);
                }
            }
        }
    }
    for r in 0..n {
        for &(k0, k1) in &served[r] {
            breaks[r].push(k0);
            breaks[r].push(k1);
        }
        breaks[r].extend(anchored[r].iter().copied());
        breaks[r].sort_unstable();
        breaks[r].dedup();
    }

    // The network: a vertex at every break of every road, an edge along each stretch between two
    // breaks, and where a road's end meets another road a short edge joining them (taken up with
    // the road whose end it is, so a junction goes when the road that made it does).
    let mut first = Vec::with_capacity(n);
    let mut count = 0usize;
    for b in &breaks {
        first.push(count);
        count += b.len();
    }
    let id = |r: usize, k: usize| first[r] + breaks[r].binary_search(&k).expect("a break");
    // The plaza's middle, one more vertex: every road reaching the plaza is joined to it, as far
    // as the walk across the plaza to it (what the town is entered and crossed by is measured
    // from there).
    let core = count;
    let mut anchor = vec![false; count + 1];
    anchor[core] = true;
    for r in 0..n {
        for &k in &anchored[r] {
            anchor[id(r, k)] = true;
        }
    }
    let between = |(a, ka): (usize, usize), (b, kb): (usize, usize)| {
        let (q, w) = (roads[a].points[ka], roads[b].points[kb]);
        ((q[0] - w[0]).powi(2) + (q[2] - w[2]).powi(2)).sqrt()
    };
    let mut edges: Vec<Edge> = hub
        .iter()
        .map(|&(r, k)| {
            let q = roads[r].points[k];
            let across = ((q[0] - p.core[0]).powi(2) + (q[2] - p.core[2]).powi(2)).sqrt();
            Edge { road: usize::MAX, k: [k, k], ends: [id(r, k), core], length: across, served: true, kept: true }
        })
        .collect();
    // One join between two places, whichever road's end found the other.
    let mut joined = std::collections::BTreeSet::new();
    for &(end, on) in &meets {
        let (a, b) = (id(end.0, end.1), id(on.0, on.1));
        if a == b || !joined.insert((a.min(b), a.max(b))) {
            continue;
        }
        let length = between(end, on);
        edges.push(Edge {
            road: usize::MAX,
            k: [end.1, end.1],
            ends: [id(end.0, end.1), id(on.0, on.1)],
            length,
            served: false,
            kept: true,
        });
    }
    for r in 0..n {
        for w in breaks[r].windows(2) {
            let (k0, k1) = (w[0], w[1]);
            edges.push(Edge {
                road: r,
                k: [k0, k1],
                ends: [id(r, k0), id(r, k1)],
                length: arcs[r][k1] - arcs[r][k0],
                served: served[r].iter().any(|&(s0, s1)| s0 <= k0 && k1 <= s1),
                kept: true,
            });
        }
    }
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); count + 1];
    for (e, edge) in edges.iter().enumerate() {
        at[edge.ends[0]].push(e);
        if edge.ends[1] != edge.ends[0] {
            at[edge.ends[1]].push(e);
        }
    }
    let mut net = Net { edges, at, anchor };

    // Dead ends cut back; then the links nothing needs, each followed by the dead ends it leaves.
    // The way from the plaza to everything served (its shortest, the trunk) is never one of them.
    let leaves: Vec<usize> = (0..count).collect();
    net.trim(leaves);
    let trunk = net.trunk(&[core]);
    let link = |e: &Edge, t: bool| e.kept && !e.served && !t && e.road != usize::MAX;
    let mut links: Vec<usize> = (0..net.edges.len()).filter(|&e| link(&net.edges[e], trunk[e])).collect();
    links.sort_by(|&a, &b| net.edges[b].length.total_cmp(&net.edges[a].length).then(a.cmp(&b)));
    for e in links {
        if !net.edges[e].kept {
            continue;
        }
        net.edges[e].kept = false;
        let [a, b] = net.edges[e].ends;
        if net.distance(a, b, net.edges[e].length * spec.detour).is_some() {
            net.trim(vec![a, b]);
        } else {
            net.edges[e].kept = true;
        }
    }

    // What is left of each road: its kept stretches, joined.
    let mut pieces: Vec<Vec<(usize, usize, u32)>> = vec![Vec::new(); n];
    let mut kept_roads: Vec<Road> = Vec::new();
    for (r, road) in roads.iter().enumerate() {
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for e in net.edges.iter().filter(|e| e.road == r && e.kept) {
            match spans.last_mut() {
                Some(last) if last.1 == e.k[0] => last.1 = e.k[1],
                _ => spans.push((e.k[0], e.k[1])),
            }
        }
        for (k0, k1) in spans {
            pieces[r].push((k0, k1, kept_roads.len() as u32));
            kept_roads.push(Road {
                kind: road.kind,
                points: road.points[k0..=k1].to_vec(),
                ways: road.ways[k0..k1].to_vec(),
                width: road.width,
            });
        }
    }
    if kept_roads.len() == n
        && pieces.iter().zip(&roads).all(|(ps, r)| ps.len() == 1 && ps[0].0 == 0 && ps[0].1 == r.points.len() - 1)
    {
        return;
    }

    restore(p, &roads, &pieces, &kept_roads);

    // Everything that names a road names what is left of it.
    let piece_at = |r: usize, k: usize| -> u32 {
        pieces[r]
            .iter()
            .min_by_key(|&&(k0, k1, _)| if k < k0 { k0 - k } else { k.saturating_sub(k1) })
            .map_or(u32::MAX, |&(_, _, i)| i)
    };
    for lot in &mut p.lots {
        if lot.road != u32::MAX {
            let r = lot.road as usize;
            let (k0, k1) = frontage(&roads[r], &arcs[r], lot, 0.0);
            lot.road = piece_at(r, (k0 + k1) / 2);
        }
    }
    if let Some(b) = &mut p.boundary {
        for g in &mut b.gates {
            let r = g.road as usize;
            g.road = piece_at(r, nearest(&roads[r], point([g.at[0], g.at[2]])).0);
        }
    }
    p.roads = kept_roads;

    // The nodes on the roads, how far every node is from them, and from the core along them.
    p.on_road.fill(0);
    p.road_distance.fill(f32::MAX);
    for r in 0..p.roads.len() {
        let mut nodes: Vec<u32> = p.roads[r].points.iter().map(|q| p.node_at(q[0], q[2])).collect();
        nodes.sort_unstable();
        nodes.dedup();
        p.mark_road(r as u32, &nodes);
    }
    p.measure_centrality();
}

/// One stretch of a road between two breaks.
struct Edge {
    road: usize,
    /// Its first and last point on the road.
    k: [usize; 2],
    /// The vertices at its ends.
    ends: [usize; 2],
    length: f32,
    /// Whether something stands along it.
    served: bool,
    kept: bool,
}

/// The road network as stretches between breaks.
struct Net {
    edges: Vec<Edge>,
    /// Per vertex: the edges at it.
    at: Vec<Vec<usize>>,
    /// Per vertex: whether something there must be reached (a site, an exit, a gate, the plaza).
    anchor: Vec<bool>,
}

impl Net {
    fn degree(&self, v: usize) -> usize {
        self.at[v].iter().filter(|&&e| self.edges[e].kept).count()
    }

    /// Cut back every dead end among `from` (and those cutting leaves) that serves nothing. A
    /// place no road reaches any more joins nothing either: its joins go with it.
    fn trim(&mut self, mut from: Vec<usize>) {
        while let Some(v) = from.pop() {
            let road_here = self.at[v].iter().any(|&e| self.edges[e].kept && self.edges[e].road != usize::MAX);
            if !road_here {
                for i in 0..self.at[v].len() {
                    let e = self.at[v][i];
                    let edge = &mut self.edges[e];
                    if edge.kept && !edge.served {
                        edge.kept = false;
                        let [a, b] = edge.ends;
                        from.push(if a == v { b } else { a });
                    }
                }
                continue;
            }
            if self.anchor[v] || self.degree(v) != 1 {
                continue;
            }
            let e = *self.at[v].iter().find(|&&e| self.edges[e].kept).expect("degree one");
            if self.edges[e].served {
                continue;
            }
            self.edges[e].kept = false;
            from.extend(self.edges[e].ends);
        }
    }

    /// The kept edges on the shortest way from `hubs` (the plaza) to every vertex that must be
    /// reached and every edge something stands along: what the town is entered and crossed by.
    fn trunk(&self, hubs: &[usize]) -> Vec<bool> {
        let mut cost = vec![f32::MAX; self.at.len()];
        let mut via = vec![usize::MAX; self.at.len()];
        let mut heap = BinaryHeap::new();
        for &h in hubs {
            cost[h] = 0.0;
            heap.push(Reverse((order_key(0.0), h)));
        }
        while let Some(Reverse((key, v))) = heap.pop() {
            let c = cost[v];
            if order_key(c) != key {
                continue;
            }
            for &e in &self.at[v] {
                let edge = &self.edges[e];
                if !edge.kept {
                    continue;
                }
                let next = if edge.ends[0] == v { edge.ends[1] } else { edge.ends[0] };
                let total = c + edge.length;
                if total < cost[next] {
                    cost[next] = total;
                    via[next] = e;
                    heap.push(Reverse((order_key(total), next)));
                }
            }
        }
        let mut trunk = vec![false; self.edges.len()];
        let mut targets: Vec<usize> = (0..self.at.len()).filter(|&v| self.anchor[v]).collect();
        for edge in self.edges.iter().filter(|e| e.kept && e.served) {
            targets.extend(edge.ends);
        }
        for mut v in targets {
            while via[v] != usize::MAX && !trunk[via[v]] {
                let e = via[v];
                trunk[e] = true;
                let [a, b] = self.edges[e].ends;
                v = if a == v { b } else { a };
            }
        }
        trunk
    }

    /// The shortest way from `a` to `b` along the kept edges, if one is no longer than `limit`.
    fn distance(&self, a: usize, b: usize, limit: f32) -> Option<f32> {
        if a == b {
            return Some(0.0);
        }
        let mut cost = vec![f32::MAX; self.at.len()];
        let mut heap = BinaryHeap::new();
        cost[a] = 0.0;
        heap.push(Reverse((order_key(0.0), a)));
        while let Some(Reverse((key, v))) = heap.pop() {
            let c = cost[v];
            if order_key(c) != key {
                continue;
            }
            if v == b {
                return Some(c);
            }
            for &e in &self.at[v] {
                let edge = &self.edges[e];
                if !edge.kept {
                    continue;
                }
                let next = if edge.ends[0] == v { edge.ends[1] } else { edge.ends[0] };
                let total = c + edge.length;
                if total <= limit && total < cost[next] {
                    cost[next] = total;
                    heap.push(Reverse((order_key(total), next)));
                }
            }
        }
        None
    }
}

/// Metres along a road at each of its points.
fn arc(road: &Road) -> Vec<f32> {
    let mut out = vec![0.0f32];
    for w in road.points.windows(2) {
        let last = *out.last().expect("one");
        out.push(last + crate::horizontal_distance(w[0], w[1]));
    }
    out
}

/// The point of a road nearest `at`, and how far it is.
fn nearest(road: &Road, at: [f32; 4]) -> (usize, f32) {
    let mut best = (0usize, f32::MAX);
    for (k, q) in road.points.iter().enumerate() {
        let d = outside(at, [q[0], q[2]]);
        if d < best.1 {
            best = (k, d);
        }
    }
    best
}

/// How far a point lies outside a rectangle `[min x, min z, max x, max z]`.
fn outside(r: [f32; 4], q: [f32; 2]) -> f32 {
    let dx = max(max(r[0] - q[0], q[0] - r[2]), 0.0);
    let dz = max(max(r[1] - q[1], q[1] - r[3]), 0.0);
    (dx * dx + dz * dz).sqrt()
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The points of a road a lot fronting it stands along: from where its frontage begins to where it
/// ends along the road, and `past` on either way.
fn frontage(road: &Road, arc: &[f32], lot: &Lot, past: f32) -> (usize, usize) {
    let [a, b] = lot.frontage();
    let (ka, kb) = road.along(a, b);
    let (lo, hi) = (arc[ka] - past, arc[kb] + past);
    let last = road.points.len() - 1;
    let mut k0 = arc.partition_point(|&s| s <= lo).saturating_sub(1);
    let mut k1 = arc.partition_point(|&s| s < hi).min(last);
    // Only as far as the road runs beside it: where it bends away from a building squared to
    // the axes, not on past it.
    let plot = lot.front.map_or(lot.footprint, |f| union(lot.footprint, f));
    let beside = road.width + past + BESIDE;
    let near = |k: usize| outside(plot, [road.points[k][0], road.points[k][2]]) <= beside;
    while k1 > k0 + 1 && !near(k1) {
        k1 -= 1;
    }
    while k0 + 1 < k1 && !near(k0) {
        k0 += 1;
    }
    (k0, k1.max((k0 + 1).min(last)))
}

/// Give the land a taken-up road graded, claimed and painted back what it was, except where a
/// kept road reaches.
fn restore(p: &mut Planner, roads: &[Road], pieces: &[Vec<(usize, usize, u32)>], kept: &[Road]) {
    let blend = p.recipe.grading.blend;
    let frame = p.land.frame();
    // Every sample a kept road reaches (its way, shoulders and blend).
    let mut keep = Grid::new(frame.nx, frame.nz, false);
    for road in kept {
        let reach = road.width * 0.5 + blend;
        for w in road.points.windows(2) {
            for (i, j) in within(p, w[0], w[1], reach) {
                keep.set(i, j, true);
            }
        }
    }
    let zone = p.zone(&p.recipe.paint.road);
    for (r, road) in roads.iter().enumerate() {
        // The stretches not kept: between the pieces, and before and after them.
        let last = road.points.len() - 1;
        let mut gone: Vec<(usize, usize)> = Vec::new();
        let mut from = 0usize;
        for &(k0, k1, _) in &pieces[r] {
            if k0 > from {
                gone.push((from, k0));
            }
            from = k1;
        }
        if from < last || pieces[r].is_empty() {
            gone.push((if pieces[r].is_empty() { 0 } else { from }, last));
        }
        let reach = road.width * 0.5 + blend;
        let mine = r as u32 + 1;
        for (k0, k1) in gone {
            for w in road.points[k0..=k1].windows(2) {
                for (i, j) in within(p, w[0], w[1], reach) {
                    if keep.get(i, j) {
                        continue;
                    }
                    // Open ground kept round the core is given back its ground and paint, and
                    // stays kept.
                    let claim = p.claim.get(i, j);
                    let kept_open = claim == Claim::Keep as u8;
                    if claim != Claim::Free as u8 && claim != Claim::Road as u8 && !kept_open {
                        continue;
                    }
                    if p.graded_by.get(i, j) == mine {
                        p.land.ground.heights.set(i, j, p.original.ground.heights.get(i, j));
                        p.graded.set(i, j, 0.0);
                        p.graded_by.set(i, j, 0);
                    }
                    if !kept_open {
                        p.claim.set(i, j, Claim::Free as u8);
                    }
                    if zone.is_some_and(|z| p.paint.get(i, j) == z) {
                        p.paint.set(i, j, u8::MAX);
                    }
                }
            }
        }
    }
}

/// The land samples within `reach` of the segment from `a` to `b` (horizontally).
fn within(p: &Planner, a: [f32; 3], b: [f32; 3], reach: f32) -> Vec<(usize, usize)> {
    let frame = p.land.frame();
    let rect = [a[0].min(b[0]) - reach, a[2].min(b[2]) - reach, a[0].max(b[0]) + reach, a[2].max(b[2]) + reach];
    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
    let len2 = max(dx * dx + dz * dz, 1e-6);
    p.samples_in(rect)
        .filter(|&(i, j)| {
            let [x, z] = frame.position(i, j);
            let t = (((x - a[0]) * dx + (z - a[2]) * dz) / len2).clamp(0.0, 1.0);
            let (px, pz) = (a[0] + dx * t - x, a[2] + dz * t - z);
            px * px + pz * pz <= reach * reach
        })
        .collect()
}

/// A point as a degenerate rectangle (what [`nearest`] measures from).
fn point([x, z]: [f32; 2]) -> [f32; 4] {
    [x, z, x, z]
}
