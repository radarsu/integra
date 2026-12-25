//! The road network: the core and its plaza, the roads laid by hand ([`routes`]), roads out
//! through the passes, to the resources and the landmarks on the heights, streets grown into
//! every part of town, and loops that close dead ends into blocks. Each road is searched on the
//! planner's nodes (or laid by hand through its points), then smoothed, given a profile within
//! its grade (stairs where it climbs too steeply for a road, bridges over water) and graded into
//! the land as it is built, so the roads after it meet it at its height.

use integra_math::ease::smoothstep;
use integra_math::polyline::{resample, simplify};
use integra_terrain::num::{clamp, lerp, max, min, order_key, within};

use crate::planner::{Claim, Frontier, Planner};
use crate::recipe::{Anchor, Foundation, Place};
use crate::{Road, Site, Way};

/// Metres between the points of a finished road.
const STEP: f32 = 1.0;

// ---- the core --------------------------------------------------------------------------------

/// Put the plaza at `core` (or where the town would best have it): a square along the axes,
/// levelled, claimed and painted, and the land kept round it (`keep` from its middle) claimed.
pub fn place_core(p: &mut Planner, core: Option<[f32; 2]>) {
    let spec = &p.recipe.core;
    let [x, z] = core.unwrap_or_else(|| pick_core(p));
    let (plaza, keep) = (spec.plaza, spec.keep);
    let square = [x - plaza, z - plaza, x + plaza, z + plaza];
    let height = p.ground_under(square).mean;
    p.grade_rect(square, height, p.recipe.grading.blend * 2.0);
    p.claim_rect(square, Claim::Plaza);
    p.claim_disc([x, z], keep, Claim::Keep);
    let zone = p.zone(&p.recipe.paint.plaza);
    let samples: Vec<(usize, usize)> = p.samples_in(square).collect();
    for (i, j) in samples {
        p.paint_sample(i, j, zone);
    }
    p.core = [x, height, z];
}

/// The best place for a core: level and dry over the plaza, well inside the map, near water but
/// not on it, sheltered by higher ground round it.
fn pick_core(p: &Planner) -> [f32; 2] {
    let spec = &p.recipe.core;
    let frame = p.land.frame();
    let [x0, z0, x1, z1] = frame.bounds();
    let (cx, cz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let half = min(x1 - x0, z1 - z0) * 0.5;
    let margin = min(p.recipe.extent * 0.4, half * 0.6);
    let mut best: Option<(u32, u32, [f32; 2])> = None;
    let step = ((8.0 / p.nodes.cell) as usize).max(1);
    for b in (0..p.nodes.nz).step_by(step) {
        for a in (0..p.nodes.nx).step_by(step) {
            let n = p.nodes.node(a, b);
            if !p.inside(n, margin) {
                continue;
            }
            let [x, z] = p.pos(n);
            let r = spec.plaza;
            let under = p.ground_under([x - r, z - r, x + r, z + r]);
            if under.wet > 0.0 || under.high - under.low > spec.max_rise {
                continue;
            }
            let steep =
                p.samples_in([x - r, z - r, x + r, z + r]).any(|(i, j)| p.land.slope.get(i, j) > spec.max_slope);
            if steep {
                continue;
            }
            let (i, j) = frame.nearest(x, z);
            let shore = p.land.hydrology.shore.get(i, j);
            let water = if within(shore, [r + 4.0, r + 90.0]) { 25.0 * (1.0 - (shore - r) / 90.0) } else { 0.0 };
            // Shelter: how much higher the ground is 50..90 m out than here.
            let mut ring = 0.0;
            for (dx, dz) in [
                (1.0f32, 0.0f32),
                (-1.0, 0.0),
                (0.0, 1.0),
                (0.0, -1.0),
                (0.7, 0.7),
                (-0.7, 0.7),
                (0.7, -0.7),
                (-0.7, -0.7),
            ] {
                for d in [50.0f32, 70.0, 90.0] {
                    ring += p.land.ground.height_at(x + dx * d, z + dz * d);
                }
            }
            let shelter = clamp(ring / 24.0 - under.mean, 0.0, 30.0);
            let (dx, dz) = (x - cx, z - cz);
            let score = water + shelter * 0.8 - (dx * dx + dz * dz).sqrt() * 0.3 - (under.high - under.low) * 4.0;
            let key = order_key(-score);
            if best.is_none_or(|(k, m, _)| (key, n) < (k, m)) {
                best = Some((key, n, [x, z]));
            }
        }
    }
    best.map_or([cx, cz], |(_, _, at)| at)
}

/// The nodes round the plaza's edge roads start from: in its mouths, the middle of every side
/// but its head's ([`crate::Plaza`]), where it has mouths; else all round it.
fn plaza_ring(p: &Planner) -> Vec<u32> {
    mouth_nodes(p, &[])
}

/// The nodes along the plaza's edge roads start from, in the mouths of `only` these sides
/// (quarter turns as [`crate::forms::forward`]; none: every mouth).
fn mouth_nodes(p: &Planner, only: &[u8]) -> Vec<u32> {
    let plaza = p.plaza();
    let band = p.nodes.cell;
    let [cx, cz] = plaza.centre;
    // How far either way of a side's middle a road may start: inside its mouth by a margin.
    let lateral = plaza.mouth.map(|m| max(m * 0.5 - 2.0, band));
    let mut sides: Vec<u8> = plaza.mouths().collect();
    if !only.is_empty() {
        sides.retain(|m| only.contains(m));
    }
    (0..p.nodes.len() as u32)
        .filter(|&n| {
            let [x, z] = p.pos(n);
            let (dx, dz) = (x - cx, z - cz);
            // Just off its edge, where it is open to roads.
            let out = max(dx.abs(), dz.abs());
            if out <= plaza.half || out > plaza.half + band || p.wet(n) || p.claim_of(n) == Claim::Plaza as u8 {
                return false;
            }
            let Some(lateral) = lateral else { return only.is_empty() };
            sides.iter().any(|&s| {
                let f = crate::forms::forward(s);
                let (along, across) = (dx * f[0] + dz * f[1], dx * f[1] - dz * f[0]);
                along > plaza.half && across.abs() <= lateral
            })
        })
        .collect()
}

/// Where a search for a new road starts from: the roads, else the plaza's edge.
fn network(p: &Planner) -> Vec<u32> {
    let mut nodes = p.road_nodes();
    nodes.extend(plaza_ring(p));
    nodes.sort_unstable();
    nodes.dedup();
    nodes
}

// ---- exits -------------------------------------------------------------------------------------

/// Roads out of the map through its lowest passes: the border nodes cheapest to reach from the
/// plaza, well apart.
pub fn exits(p: &mut Planner) {
    let Some(spec) = p.recipe.exits.clone() else { return };
    let kind_index = p.recipe.road(&spec.road).expect("validated");
    let mut kind = p.recipe.roads[kind_index].clone();
    let direct = p.recipe.composition.direct_exits;
    if direct {
        // Each its own way: no discount along the exits before it.
        kind.reuse = 1.0;
    }
    // Across the town's edge, if it has one: at a toll, squarely, once (`crate::structure`).
    let crossing = crate::structure::open_crossings(p);
    let passable = |p: &Planner, n: u32| p.open_for_roads(n) || (crossing && p.on_edge(n));
    let sources = plaza_ring(p);
    let (search, _) = p.search(&kind, &sources, &|_| false, f32::MAX, &|n| passable(p, n));
    let m = ((spec.margin / p.nodes.cell).ceil() as usize).max(1);
    let (nx, nz) = (p.nodes.nx, p.nodes.nz);
    let mut border: Vec<((u32, u32), u32)> = (0..p.nodes.len() as u32)
        .filter(|&n| {
            let (a, b) = p.nodes.coords(n);
            (a == m || b == m || a + 1 + m == nx || b + 1 + m == nz)
                && a >= m
                && b >= m
                && a + 1 + m <= nx
                && b + 1 + m <= nz
        })
        .filter(|&n| search.reached(n) && !p.wet(n))
        .map(|n| {
            // How much longer the way there is than the straight line: an exit farther round
            // than `detour` comes after every one that is not.
            let path = search.path(n);
            let mut length = 0.0f32;
            for w in path.windows(2) {
                length += p.distance(w[0], w[1]);
            }
            let straight = max(p.from_core(n) - p.recipe.core.plaza, 1.0);
            let roundabout = spec.detour.is_some_and(|d| length > straight * d);
            (u32::from(roundabout), order_key(search.cost[n as usize]), n)
        })
        .map(|(r, c, n)| ((r, c), n))
        .collect();
    border.sort_unstable();
    let mut chosen: Vec<u32> = Vec::new();
    for (_, n) in border {
        if chosen.len() >= spec.count as usize {
            break;
        }
        if chosen.iter().all(|&c| p.distance(c, n) >= spec.separation) {
            chosen.push(n);
        }
    }
    // The main way in: the exit farthest out along the plaza's axis opposite its head leaves it
    // through the mouth there, so the core's landmark is approached head on.
    let axial = p.head.and_then(|head| {
        let f = crate::forms::forward((head + 2) & 3);
        let out = |n: u32| {
            let [x, z] = p.pos(n);
            (x - p.core[0]) * f[0] + (z - p.core[2]) * f[1]
        };
        let best = chosen.iter().copied().max_by(|&a, &b| out(a).total_cmp(&out(b)).then(b.cmp(&a)))?;
        (out(best) > 0.0).then_some((best, (head + 2) & 3))
    });
    // The mouths ways out have left the plaza by: a direct one leaves by one no other has where
    // one is left.
    let mut used: Vec<u8> = Vec::new();
    let mut order = chosen.clone();
    order.sort_by_key(|&n| u8::from(axial.is_none_or(|a| a.0 != n)));
    for exit in order {
        // Searched again from the network so far, so later exits share the first ones' trunks
        // (unless each is to be direct: from the plaza).
        let opposite = axial.filter(|a| a.0 == exit).map(|a| mouth_nodes(p, &[a.1])).filter(|m| !m.is_empty());
        let free: Vec<u8> = p.plaza().mouths().filter(|m| !used.contains(m)).collect();
        let sources = match opposite {
            Some(mouth) => mouth,
            None if direct && !free.is_empty() && !mouth_nodes(p, &free).is_empty() => mouth_nodes(p, &free),
            None if direct => plaza_ring(p),
            None => network(p),
        };
        let (search, found) = p.search(&kind, &sources, &|n| n == exit, f32::MAX, &|n| passable(p, n) || n == exit);
        if found.is_none() {
            continue;
        }
        let path = search.path(exit);
        // Through the town's edge square to the axes, where a gate stands across it.
        let path =
            if crossing { crate::structure::square_crossing(p, &kind, &path, &|n| p.open_for_roads(n)) } else { path };
        if add_road(p, kind_index, &path).is_some() {
            let [x, z] = p.pos(exit);
            let y = p.height(exit);
            p.exits.push([x, y, z]);
            let [sx, sz] = p.pos(path[0]);
            used.push(facing_towards([sx - p.core[0], sz - p.core[2]]));
        }
    }
    crate::structure::close_crossings(p);
}

// ---- resources ---------------------------------------------------------------------------------

/// Sites for every resource where the land offers it, nearest the core first, each joined to
/// the roads; all but those planned after the town ([`after_town`]).
pub fn resources(p: &mut Planner) {
    for (r_index, resource) in p.recipe.resources.clone().iter().enumerate() {
        if resource.after_town {
            continue;
        }
        let kind_index = p.recipe.road(&resource.road).expect("validated");
        let kind = p.recipe.roads[kind_index].clone();
        let mut placed: Vec<u32> = Vec::new();
        let whole = resource.radius + resource.open;
        // A plot kept for a building to come is never left out: where its band (and its side of
        // the edge) has no room, it is sought out to the map's edge, then on either side.
        let far = [resource.distance[0], f32::MAX];
        let passes: &[([f32; 2], bool)] = if resource.grade {
            &[(resource.distance, true), (far, true), (far, false)]
        } else {
            &[(resource.distance, true)]
        };
        let seek = |p: &Planner, &(band, sided): &([f32; 2], bool)| {
            let found = candidates(p, resource, band, sided);
            if resource.overlook > 0.0 { overlooks(p, resource, found) } else { found }
        };
        // A later pass is sought once the ones before had no room. Lookouts are ranked by the land
        // as it is before any of them is levelled into it: several of them all at once.
        let mut ranked = if resource.overlook > 0.0 && resource.count > 1 {
            passes.iter().map(|pass| seek(p, pass)).collect()
        } else {
            Vec::new()
        }
        .into_iter();
        let mut passes = passes.iter();
        let mut tried = vec![false; p.nodes.len()];
        let mut found = Vec::new().into_iter();
        while placed.len() < resource.count as usize {
            let Some(n) = found.next() else {
                let Some(pass) = passes.next() else { break };
                found = ranked.next().unwrap_or_else(|| seek(p, pass)).into_iter();
                continue;
            };
            if std::mem::replace(&mut tried[n as usize], true)
                || !apart(p, resource, &placed, n)
                || p.claim_of(n) != Claim::Free as u8
                || (resource.grade && !open_yard(p, p.pos(n), resource.radius))
                || (resource.open > 0.0 && !open_disc(p, p.pos(n), whole))
            {
                continue;
            }
            let [x, z] = p.pos(n);
            // A yard to level is levelled before its road is laid to it, so the road comes in
            // on its level; undone if no road reaches it.
            let graded = resource.grade.then(|| grade_yard(p, [x, z], resource.radius));
            // A yard kept open all round is held before its road is sought, which comes to its
            // rim (the side towards what it is sought nearest to) rather than across it.
            let held = (resource.open > 0.0).then(|| hold_disc(p, [x, z], whole));
            let from = match held {
                Some(_) => rim(p, resource, [x, z], whole),
                None => Some(n),
            };
            if !from.is_some_and(|from| link(p, kind_index, &kind, from)) {
                if let Some((_, before)) = graded {
                    give_back(p, before);
                }
                for (i, j) in held.unwrap_or_default() {
                    p.claim.set(i, j, Claim::Free as u8);
                }
                continue;
            }
            let y = graded.map_or_else(|| p.land.surface_at(x, z).height, |(level, _)| level);
            p.claim_disc([x, z], resource.radius, Claim::Yard);
            p.sites.push(Site { resource: r_index as u16, x, y, z, radius: resource.radius });
            placed.push(n);
        }
    }
}

/// Sites for the resources planned after the town (`after_town`), once everything else stands:
/// each a yard on ground the finished town left untouched (no claim of any kind, no lot, no
/// piece of a building, wall or furnishing anywhere its levelling reaches), joined to the
/// nearest road by a lane of its own kind laid only over such ground (bridging water where its
/// kind may) and ending where it meets that road, with the bridges, stairs and paving of any
/// road of its kind; nearest the core first within its `distance`, and, where none is, out to
/// the map's edge from the band's near end. Nothing placed before moves: the stage draws on no
/// random stream, and levels, claims and paints only ground nothing stands on, its pieces
/// added after every other.
pub fn after_town(p: &mut Planner) {
    let late: Vec<(usize, crate::recipe::Resource)> =
        p.recipe.resources.iter().cloned().enumerate().filter(|(_, r)| r.after_town).collect();
    if late.is_empty() {
        return;
    }
    // The samples under a lot or a piece's box: what the town built, its small things included.
    let frame = p.land.frame();
    let mut stood = integra_terrain::Grid::new(frame.nx, frame.nz, false);
    let rects = p
        .lots
        .iter()
        .map(|l| l.footprint)
        .chain(p.pieces.iter().map(|q| {
            let b = q.bounds();
            [b.min.x, b.min.z, b.max.x, b.max.z]
        }))
        .collect::<Vec<_>>();
    for rect in rects {
        for (i, j) in p.samples_in(rect).collect::<Vec<_>>() {
            stood.set(i, j, true);
        }
    }
    // Whether nothing stands on the ground within `reach` of `(x, z)` and nothing but `also`
    // claims it, and it is dry unless `wet_ok`.
    let untouched = |p: &Planner, [x, z]: [f32; 2], reach: f32, also: &[Claim], wet_ok: bool| {
        let rect = [x - reach, z - reach, x + reach, z + reach];
        p.rect_free(rect, also, wet_ok) && !p.samples_in(rect).any(|(i, j)| stood.get(i, j))
    };
    let blend = p.recipe.grading.blend;
    for (r_index, resource) in late {
        let reach = resource.radius + blend * 2.0;
        let kind_index = p.recipe.road(&resource.road).expect("validated");
        let kind = p.recipe.roads[kind_index].clone();
        let lane_reach = kind.width * 0.5 + blend;
        let [near, far] = resource.distance;
        let mut placed: Vec<u32> = Vec::new();
        for band in [[near, far], [near, f32::MAX]] {
            for n in candidates(p, &resource, band, true) {
                if placed.len() >= resource.count as usize {
                    break;
                }
                if !apart(p, &resource, &placed, n) || !untouched(p, p.pos(n), reach, &[], false) {
                    continue;
                }
                let [x, z] = p.pos(n);
                let (y, before) = grade_yard(p, [x, z], resource.radius);
                // The lane: from the yard over untouched ground (beside a road's way, across a
                // protected view, or bridging water, as any road of its kind may) to the first
                // road it meets.
                let goal = |m: u32| p.on_road[m as usize] != 0;
                let passable = |m: u32| {
                    p.on_road[m as usize] != 0 || untouched(p, p.pos(m), lane_reach, &[Claim::Road, Claim::View], true)
                };
                let (search, found) = p.search(&kind, &[n], &goal, p.recipe.extent * 6.0, &passable);
                let laid = found.and_then(|end| {
                    let mut path = search.path(end);
                    path.reverse();
                    let raw: Vec<[f32; 2]> = path.iter().map(|&m| p.pos(m)).collect();
                    let line = simplify(&raw, p.nodes.cell * 0.45);
                    let road = lay(p, kind_index, &line, &path)?;
                    // Its bridges, stairs and paving, as every road of its kind has them.
                    crate::forms::road_pieces(p, road as usize);
                    Some(road)
                });
                if laid.is_none() {
                    give_back(p, before);
                    continue;
                }
                p.claim_disc([x, z], resource.radius, Claim::Yard);
                p.sites.push(Site { resource: r_index as u16, x, y, z, radius: resource.radius });
                placed.push(n);
            }
            if placed.len() >= resource.count as usize {
                break;
            }
        }
    }
}

/// The free nodes the land offers `resource` on within `band` metres of the core (straight), on
/// its side of the town's edge (if `sided`), nearest what it is sought nearest to first.
fn candidates(p: &Planner, resource: &crate::recipe::Resource, band: [f32; 2], sided: bool) -> Vec<u32> {
    let frame = p.land.frame();
    let zones: Vec<u8> = resource.zones.iter().filter_map(|z| p.land.recipe.zone(z)).map(|z| z as u8).collect();
    let in_zone = |i: usize, j: usize| zones.is_empty() || zones.contains(&p.land.zones.get(i, j));
    let gates = crate::structure::gate_points(p);
    let wet_ok = resource.shore.is_some_and(|s| s[0] < 0.0);
    let mut candidates: Vec<(u32, u32)> = Vec::new();
    for n in 0..p.nodes.len() as u32 {
        if !p.inside(n, resource.radius + 4.0) || p.claim_of(n) != Claim::Free as u8 {
            continue;
        }
        let d = p.from_core(n);
        if !within(d, band) || (!wet_ok && p.wet(n)) || (sided && !p.on_side(resource.side, n)) {
            continue;
        }
        let (i, j) = p.nodes.sample(n);
        if !in_zone(i, j)
            || resource.shore.is_some_and(|r| !within(p.land.hydrology.shore.get(i, j), r))
            || resource.slope.is_some_and(|r| !within(p.land.slope.get(i, j), r))
            || resource.flow.is_some_and(|r| !within(p.land.hydrology.flow.get(i, j), r))
        {
            continue;
        }
        if let Some(edge) = resource.edge {
            let [x, z] = p.pos(n);
            let near_other = p.samples_in([x - edge, z - edge, x + edge, z + edge]).any(|(a, b)| {
                let [sx, sz] = frame.position(a, b);
                (sx - x) * (sx - x) + (sz - z) * (sz - z) <= edge * edge && !in_zone(a, b)
            });
            if !near_other {
                continue;
            }
        }
        let near = match resource.anchor {
            Anchor::Core => d,
            Anchor::Gate => {
                let at = p.pos(n);
                gates.iter().map(|&g| integra_math::plane::distance(at, g)).fold(d, min)
            }
        };
        candidates.push((order_key(near), n));
    }
    candidates.sort_unstable();
    candidates.into_iter().map(|(_, n)| n).collect()
}

/// `found` (a resource's candidates, nearest first) ranked again for a lookout over the town
/// ([`crate::recipe::Resource::overlook`]): the highest of them first, then by height over the
/// core and how much of the town's viewpoints see an eye at their middle.
fn overlooks(p: &Planner, resource: &crate::recipe::Resource, mut found: Vec<u32>) -> Vec<u32> {
    found.sort_unstable_by_key(|&n| (order_key(-p.height(n)), n));
    found.truncate(SALIENT);
    let salience = crate::compose::Salience::of(p);
    let mut ranked: Vec<(u32, u32)> = found
        .into_iter()
        .map(|n| {
            let [x, z] = p.pos(n);
            let h = p.height(n);
            let seen = salience.seen_from(p, [x, h + 1.7, z]);
            (order_key(-(h - p.core[1] + resource.overlook * seen)), n)
        })
        .collect();
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, n)| n).collect()
}

/// Whether every sample within `radius` of `centre` is free, dry ground inside the map.
fn open_disc(p: &Planner, centre: [f32; 2], radius: f32) -> bool {
    let [x, z] = centre;
    let frame = p.land.frame();
    p.rect_free([x - radius, z - radius, x + radius, z + radius], &[], true)
        && p.samples_in([x - radius, z - radius, x + radius, z + radius]).all(|(i, j)| {
            let [sx, sz] = frame.position(i, j);
            let inside = (sx - x) * (sx - x) + (sz - z) * (sz - z) <= radius * radius;
            !inside || p.land.hydrology.lake.get(i, j) == 0
        })
}

/// Claim the free samples within `radius` of `centre` as a yard: which it claimed.
fn hold_disc(p: &mut Planner, centre: [f32; 2], radius: f32) -> Vec<(usize, usize)> {
    let frame = p.land.frame();
    let [x, z] = centre;
    let samples: Vec<(usize, usize)> = p.samples_in([x - radius, z - radius, x + radius, z + radius]).collect();
    let mut held = Vec::new();
    for (i, j) in samples {
        let [sx, sz] = frame.position(i, j);
        if (sx - x) * (sx - x) + (sz - z) * (sz - z) <= radius * radius && p.claim.get(i, j) == Claim::Free as u8 {
            p.claim.set(i, j, Claim::Yard as u8);
            held.push((i, j));
        }
    }
    held
}

/// The node just past the rim of an open yard of `radius` round `centre` its road starts from:
/// on the side facing what the resource is sought nearest to (the core, or the nearest gate),
/// else the nearest way round to it that is open, dry ground.
fn rim(p: &Planner, resource: &crate::recipe::Resource, centre: [f32; 2], radius: f32) -> Option<u32> {
    let toward = match resource.anchor {
        Anchor::Core => [p.core[0], p.core[2]],
        Anchor::Gate => crate::structure::gate_points(p)
            .into_iter()
            .min_by(|a, b| {
                integra_math::plane::distance(*a, centre).total_cmp(&integra_math::plane::distance(*b, centre))
            })
            .unwrap_or([p.core[0], p.core[2]]),
    };
    let (dx, dz) = (toward[0] - centre[0], toward[1] - centre[1]);
    let len = max((dx * dx + dz * dz).sqrt(), 1e-6);
    let want = [dx / len, dz / len];
    let mut ways: Vec<(u32, usize)> = crate::forms::ROUND
        .iter()
        .enumerate()
        .map(|(k, d)| (order_key(-(d[0] * want[0] + d[1] * want[1])), k))
        .collect();
    ways.sort_unstable();
    let out = radius + p.nodes.cell * 1.5;
    ways.into_iter().find_map(|(_, k)| {
        let d = crate::forms::ROUND[k];
        let n = p.node_at(centre[0] + d[0] * out, centre[1] + d[1] * out);
        (p.inside(n, 4.0) && !p.wet(n) && p.open_for_roads(n)).then_some(n)
    })
}

/// Whether a site of `resource` at node `n` keeps its distance from the resource's sites
/// `placed` so far, from every other site, and from the landmarks.
fn apart(p: &Planner, resource: &crate::recipe::Resource, placed: &[u32], n: u32) -> bool {
    let [x, z] = p.pos(n);
    let whole = resource.radius + resource.open;
    !placed.iter().any(|&q| p.distance(q, n) < resource.separation)
        && !p.sites.iter().any(|s| {
            let (dx, dz) = (s.x - x, s.z - z);
            (dx * dx + dz * dz).sqrt() < s.radius + p.recipe.resources[s.resource as usize].open + whole + 4.0
        })
        && p.clear_of_sites(p.pos(n), whole, resource.clear)
}

/// Whether the ground a levelled yard of `radius` round `centre` is built on (the square within
/// three quarters of its radius) is free and dry: no road, building or other yard crosses it.
fn open_yard(p: &Planner, centre: [f32; 2], radius: f32) -> bool {
    let [x, z] = centre;
    let r = radius * 0.75;
    // Its levelling blends into the land round it: never into ground claimed for a building
    // (a core landmark's, a hilltop's), whose own ground it would move.
    let reach = radius + p.recipe.grading.blend * 2.0;
    p.rect_free([x - r, z - r, x + r, z + r], &[], false)
        && p.samples_in([x - reach, z - reach, x + reach, z + reach])
            .all(|(i, j)| p.claim.get(i, j) != Claim::Building as u8)
}

/// A sample of the ground as it was before a yard was levelled: `(i, j, height, graded, graded_by)`.
type Was = (usize, usize, f32, f32, u32);

/// Level a yard of `radius` round `centre` to the mean ground under it, blending into the land
/// round it: the level, and the ground it changed as it was (see [`give_back`]).
fn grade_yard(p: &mut Planner, centre: [f32; 2], radius: f32) -> (f32, Vec<Was>) {
    let [x, z] = centre;
    let reach = radius + p.recipe.grading.blend * 2.0;
    let before: Vec<Was> = p
        .samples_in([x - reach, z - reach, x + reach, z + reach])
        .map(|(i, j)| (i, j, p.land.ground.heights.get(i, j), p.graded.get(i, j), p.graded_by.get(i, j)))
        .collect();
    let level = p.ground_under([x - radius, z - radius, x + radius, z + radius]).mean;
    p.grade_disc(centre, radius, level, p.recipe.grading.blend * 2.0);
    (level, before)
}

/// Give a levelled yard up: the ground as it was `before`, whoever graded it included, so a road
/// taken up later still gives back what it had graded there (`crate::prune`).
fn give_back(p: &mut Planner, before: Vec<Was>) {
    for (i, j, height, weight, by) in before {
        p.land.ground.heights.set(i, j, height);
        p.graded.set(i, j, weight);
        p.graded_by.set(i, j, by);
    }
}

/// Join node `n` to the network (searched from `n`, so only the ground round it is explored):
/// whether it could be.
fn link(p: &mut Planner, kind_index: usize, kind: &crate::recipe::RoadKind, n: u32) -> bool {
    let sources = [n];
    let has_roads = p.on_road.iter().any(|&r| r != 0);
    let ring = if has_roads { Vec::new() } else { plaza_ring(p) };
    let goal = |m: u32| if has_roads { p.on_road[m as usize] != 0 } else { ring.binary_search(&m).is_ok() };
    let limit = p.recipe.extent * 6.0;
    let (search, found) = p.search(kind, &sources, &goal, limit, &|m| p.open_for_roads(m));
    let Some(end) = found else { return false };
    let mut path = search.path(end);
    path.reverse();
    add_road(p, kind_index, &path).is_some()
}

// ---- landmarks off the roads -------------------------------------------------------------------

/// Sites for the landmarks at the core: on the plaza's edge, on its highest side, facing it;
/// claimed before any road, so the roads go round them.
pub fn core_sites(p: &mut Planner) {
    let plaza = p.recipe.core.plaza;
    let [cx, _, cz] = p.core;
    // Only where the land kept round the plaza is on the map: a core against the map's border
    // (a game's own site) has no room for the town's heart, and its landmarks are not sited (a
    // game asking for them looks elsewhere).
    let keep = p.recipe.core.keep + KEEP_MARGIN;
    let [bx0, bz0, bx1, bz1] = p.land.frame().bounds();
    if cx - keep < bx0 || cz - keep < bz0 || cx + keep > bx1 || cz + keep > bz1 {
        crate::lots::hold_frame(p);
        return;
    }
    for (l_index, landmark) in p.recipe.landmarks.clone().iter().enumerate() {
        if landmark.at != Place::Core {
            continue;
        }
        let a = &p.recipe.archetypes[p.recipe.archetype(&landmark.archetype).expect("validated")];
        let (w, d) = (a.width[1], a.depth[1]);
        let rise_ok = if a.foundations.contains(&Foundation::Stilts) {
            p.recipe.grading.stilts
        } else {
            p.recipe.grading.terrace
        };
        for _ in 0..landmark.count {
            type Candidate = (u32, usize, [f32; 2], u8, [f32; 4]);
            let mut best: Option<Candidate> = None;
            // At the middle of a side of the square plaza, on its axis, facing it: at its edge
            // where it fits the ground on some side, else a little farther out along the axis.
            let sides = crate::forms::ROUND.iter().enumerate().step_by(4);
            for (k, dir) in (0..=HEAD_SLIDES).flat_map(|slide| sides.clone().map(move |(k, dir)| (k + 16 * slide, dir)))
            {
                if best.is_some_and(|b: Candidate| b.1 / 16 < k / 16) {
                    break;
                }
                let facing = facing_towards([-dir[0], -dir[1]]);
                let [hx, hz] = crate::forms::world_half(w, d, facing);
                let reach = if facing & 1 == 0 { hz } else { hx };
                let off = plaza + reach + 1.5 + (k / 16) as f32 * p.nodes.cell;
                let (x, z) = (cx + dir[0] * off, cz + dir[1] * off);
                let rect = [x - hx - 1.0, z - hz - 1.0, x + hx + 1.0, z + hz + 1.0];
                let under = p.ground_under(rect);
                if under.wet > 0.0
                    || under.high - under.low > rise_ok
                    || !p.rect_free(rect, &[Claim::Keep, Claim::Plaza], false)
                    || !p.clear_of_sites([x, z], max(w, d) * 0.5, landmark.clear)
                {
                    continue;
                }
                let key = order_key(-under.mean);
                if best.is_none_or(|(b, i, ..)| (key, k) < (b, i)) {
                    best = Some((key, k, [x, z], facing, rect));
                }
            }
            if let Some((_, _, at, facing, rect)) = best {
                p.claim_rect(rect, Claim::Building);
                p.landmark_sites.push((l_index, at, facing));
                // The first stands at the plaza's head.
                p.head.get_or_insert((facing + 2) & 3);
            }
        }
    }
    crate::lots::hold_frame(p);
}

/// How far past the land kept round the plaza the map reaches at least for the core's landmarks
/// to be sited, metres.
const KEEP_MARGIN: f32 = 4.0;

/// How many nodes farther out along the plaza's axis a core landmark is sought where it fits the
/// ground on no side at the plaza's edge.
const HEAD_SLIDES: usize = 8;

/// Sites for the landmarks that stand off the roads (hilltops, lookouts), claimed before the
/// streets grow, and joined to the network.
pub fn landmark_sites(p: &mut Planner) {
    for (l_index, landmark) in p.recipe.landmarks.clone().iter().enumerate() {
        if !matches!(landmark.at, Place::Hilltop | Place::Lookout) {
            continue;
        }
        let archetype = &p.recipe.archetypes[p.recipe.archetype(&landmark.archetype).expect("validated")];
        let (w, d) = (archetype.width[1], archetype.depth[1]);
        let half = max(w, d) * 0.5 + 1.0;
        let terrace = p.recipe.grading.terrace;
        let stilts = archetype.foundations.contains(&Foundation::Stilts);
        let rise_ok = if stilts { p.recipe.grading.stilts } else { terrace };
        let mut candidates: Vec<(u32, u32)> = Vec::new();
        for n in 0..p.nodes.len() as u32 {
            if !p.inside(n, half + 4.0) || p.claim_of(n) != Claim::Free as u8 || p.wet(n) {
                continue;
            }
            if !within(p.from_core(n), landmark.distance) {
                continue;
            }
            let h = p.height(n);
            if landmark.at == Place::Lookout {
                // A local top: nothing higher within 12 m.
                let [x, z] = p.pos(n);
                let r = 12.0;
                let higher =
                    p.samples_in([x - r, z - r, x + r, z + r]).any(|(i, j)| p.land.ground.heights.get(i, j) > h + 0.05);
                if higher {
                    continue;
                }
            }
            candidates.push((order_key(-h), n));
        }
        candidates.sort_unstable();
        if landmark.seen > 0.0 {
            // The highest ground first, then re-ranked by how much of the town sees a top there.
            let salience = crate::compose::Salience::of(p);
            let top = archetype.floors[1] as f32 * archetype.floor_height;
            candidates.truncate(SALIENT);
            for (key, n) in candidates.iter_mut() {
                let [x, z] = p.pos(*n);
                let h = p.height(*n);
                let seen = salience.seen_from(p, [x, h + top, z]);
                *key = order_key(-(h + landmark.seen * seen));
            }
            candidates.sort_unstable();
        }
        let separation = if landmark.at == Place::Lookout { 50.0 } else { 40.0 };
        let mut placed: Vec<u32> = Vec::new();
        for (_, n) in candidates {
            if placed.len() >= landmark.count as usize {
                break;
            }
            if placed.iter().any(|&q| p.distance(q, n) < separation)
                || !p.clear_of_sites(p.pos(n), max(w, d) * 0.5, landmark.clear)
            {
                continue;
            }
            let [x, z] = p.pos(n);
            let rect = [x - half, z - half, x + half, z + half];
            let under = p.ground_under(rect);
            if under.wet > 0.0 || under.high - under.low > rise_ok || !p.rect_free(rect, &[], false) {
                continue;
            }
            // Facing the core: the axis it lies most along.
            let facing = facing_towards([p.core[0] - x, p.core[2] - z]);
            if let Some(road) = &landmark.road {
                let kind_index = p.recipe.road(road).expect("validated");
                let kind = p.recipe.roads[kind_index].clone();
                // The road comes to the front.
                let ahead = crate::forms::forward(facing);
                let front = p.node_at(x + ahead[0] * (half + 1.5), z + ahead[1] * (half + 1.5));
                p.claim_rect(rect, Claim::Building);
                if !link(p, kind_index, &kind, front) {
                    continue;
                }
            } else {
                p.claim_rect(rect, Claim::Building);
            }
            p.landmark_sites.push((l_index, [x, z], facing));
            placed.push(n);
        }
    }
}

/// How many of the highest candidates for a landmark that should be seen are judged by it.
const SALIENT: usize = 160;

/// The quarter turn whose front (see [`crate::forms::forward`]) points most along `(dx, dz)`.
pub fn facing_towards(d: [f32; 2]) -> u8 {
    let options = [(0u8, d[1]), (1, d[0]), (2, -d[1]), (3, -d[0])];
    let mut best = options[0];
    for o in &options[1..] {
        if o.1 > best.1 {
            best = *o;
        }
    }
    best.0
}

// ---- streets -----------------------------------------------------------------------------------

/// Grow the streets, pass by pass: every place that wants a road (in reach, gentle enough, dry,
/// free, and at least `spacing` from any road), nearest the core first, joined to the network
/// the cheapest way.
pub fn grow(p: &mut Planner) {
    for pass in p.recipe.growth.clone() {
        let kind_index = p.recipe.road(&pass.road).expect("validated");
        let kind = p.recipe.roads[kind_index].clone();
        let piles = p.recipe.grading.piles;
        let mut candidates: Vec<(u32, u32)> = (0..p.nodes.len() as u32)
            .filter(|&n| {
                let ground = if p.wet(n) {
                    pass.water && depth(p, n) <= piles
                } else {
                    !pass.water && p.slope(n) <= pass.max_slope
                };
                within(p.from_core(n), pass.reach)
                    && p.inside(n, 6.0)
                    && ground
                    && p.claim_of(n) == Claim::Free as u8
                    && p.on_side(pass.side, n)
            })
            .map(|n| (order_key(p.from_core(n)), n))
            .collect();
        candidates.sort_unstable();
        for (_, n) in candidates {
            if p.road_distance[n as usize] < pass.spacing || p.claim_of(n) != Claim::Free as u8 {
                continue;
            }
            let sources = [n];
            let goal = |m: u32| p.on_road[m as usize] != 0;
            let limit = pass.spacing * 6.0;
            let (search, found) = p.search(&kind, &sources, &goal, limit, &|m| p.open_for_roads(m));
            let Some(end) = found else { continue };
            let mut path = search.path(end);
            path.reverse();
            add_road(p, kind_index, &path);
        }
    }
}

/// How deep the water is over node `n`, metres (0 on land).
fn depth(p: &Planner, n: u32) -> f32 {
    let (i, j) = p.nodes.sample(n);
    let lake = p.land.hydrology.lake.get(i, j);
    if lake == 0 {
        return 0.0;
    }
    p.land.hydrology.lakes[lake as usize - 1].level - p.land.ground.heights.get(i, j)
}

/// Join dead ends to nearby roads that are far away by road, so streets make blocks.
pub fn loops(p: &mut Planner) {
    let Some(spec) = p.recipe.loops.clone() else { return };
    let kind_index = p.recipe.road(&spec.road).expect("validated");
    let kind = p.recipe.roads[kind_index].clone();
    let count = p.roads.len();
    for r in 0..count {
        let Some(&last) = p.roads[r].points.last() else { continue };
        let end = p.node_at(last[0], last[2]);
        if !dead_end(p, r as u32, end) {
            continue;
        }
        // How far every road node is from the end, by road.
        let along = along_roads(p, end, spec.reach * spec.detour * 1.5);
        let reach = spec.reach;
        let detour = spec.detour;
        let goal = |m: u32| {
            if p.on_road[m as usize] == 0 {
                return false;
            }
            let straight = p.distance(end, m);
            straight <= reach && straight >= p.nodes.cell * 3.0 && along[m as usize] > straight * detour
        };
        let passable = |m: u32| p.open_for_roads(m) && (p.on_road[m as usize] == 0 || goal(m));
        let (search, found) = p.search(&kind, &[end], &goal, reach * 2.5, &passable);
        let Some(to) = found else { continue };
        let path = search.path(to);
        add_road(p, kind_index, &path);
    }
}

/// Whether the end of road `road` at `end` leads nowhere: no other road within a step.
fn dead_end(p: &Planner, road: u32, end: u32) -> bool {
    let mine = road + 1;
    let others = |n: u32| {
        let r = p.on_road[n as usize];
        r != 0 && r != mine
    };
    if others(end) || p.from_core(end) <= p.recipe.core.plaza + p.nodes.cell * 1.5 {
        return false;
    }
    !p.neighbours(end).any(|(n, _)| others(n))
        && !p.sites.iter().any(|s| {
            let [x, z] = p.pos(end);
            let (dx, dz) = (s.x - x, s.z - z);
            dx * dx + dz * dz <= (s.radius + 3.0) * (s.radius + 3.0)
        })
}

/// Metres from `from` to every road node along the roads, up to `limit` (`f32::MAX` beyond).
fn along_roads(p: &Planner, from: u32, limit: f32) -> Vec<f32> {
    let mut cost = vec![f32::MAX; p.nodes.len()];
    let mut front = Frontier::default();
    cost[from as usize] = 0.0;
    front.put(0.0, from);
    while let Some((node, c)) = front.next(&cost).filter(|&(_, c)| c <= limit) {
        for (next, length) in p.neighbours(node) {
            if p.on_road[next as usize] == 0 {
                continue;
            }
            let d = p.nodes.cell * length;
            if c + d < cost[next as usize] {
                cost[next as usize] = c + d;
                front.put(c + d, next);
            }
        }
    }
    cost
}

// ---- building a road -----------------------------------------------------------------------------

/// Turn a path of nodes into a road of kind `kind`: smoothed, profiled, graded into the land,
/// claimed and painted. Returns its index, or `None` for a path too short to be one.
pub fn add_road(p: &mut Planner, kind_index: usize, path: &[u32]) -> Option<u32> {
    if path.len() < 2 {
        return None;
    }
    let raw: Vec<[f32; 2]> = path.iter().map(|&n| p.pos(n)).collect();
    // A path searched on the nodes zig-zags between them: straightened first, then bent at the
    // composition's cadence.
    let simple = simplify(&raw, p.nodes.cell * 0.45);
    let bent = crate::compose::break_straights(p, kind_index, crate::compose::bend(p, kind_index, &simple));
    // A road running square keeps its corners inside the edge: sampled a node apart there, so
    // its smoothing eases them over about a node, not over a quarter of each run.
    let bent = if p.squared(&p.recipe.roads[kind_index]).is_some() { square_corners(p, &bent) } else { bent };
    lay(p, kind_index, &bent, path)
}

/// `line` with points about a node apart along every stretch of it inside the town's edge.
fn square_corners(p: &Planner, line: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let cell = p.nodes.cell;
    let inside = |q: [f32; 2]| p.side_at(q[0], q[1]) == crate::recipe::Side::Inside;
    let mut out = vec![line[0]];
    for w in line.windows(2) {
        let (a, c) = (w[0], w[1]);
        if inside(a) && inside(c) {
            let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
            let n = max(((dx * dx + dz * dz).sqrt() / cell).floor(), 1.0) as usize;
            for k in 1..n {
                let t = k as f32 / n as f32;
                out.push([lerp(a[0], c[0], t), lerp(a[1], c[1], t)]);
            }
        }
        out.push(c);
    }
    out
}

/// The roads laid by hand ([`crate::recipe::Route`]), in the recipe's order, as any road is
/// ([`lay`]): each through its own points, sampled about a node apart so its corners are eased
/// only over about a node, on the nodes nearest them.
pub fn routes(p: &mut Planner) {
    for route in p.recipe.routes.clone() {
        let kind_index = p.recipe.road(&route.road).expect("validated");
        let cell = p.nodes.cell;
        let mut line = vec![route.through[0]];
        for w in route.through.windows(2) {
            let (a, c) = (w[0], w[1]);
            let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
            let n = max(((dx * dx + dz * dz).sqrt() / cell).ceil(), 1.0) as usize;
            for k in 1..=n {
                let t = k as f32 / n as f32;
                let q = [lerp(a[0], c[0], t), lerp(a[1], c[1], t)];
                if line.last() != Some(&q) {
                    line.push(q);
                }
            }
        }
        let mut nodes: Vec<u32> = line.iter().map(|q| p.node_at(q[0], q[1])).collect();
        nodes.dedup();
        lay(p, kind_index, &line, &nodes);
    }
}

/// Metres of deck a road runs on over dry ground coming down off the water before what is left
/// of its way down is ramped into the land.
const OVER_DRY: f32 = 12.0;
/// How near the ground a deck coming down has to be to meet it, metres: its last stretch comes
/// down onto the ground there.
const MEET: f32 = 0.1;
/// The lowest a deck's top comes over the water, metres, where it has to come down sooner than
/// its grade lets it: its slab (0.3 m) still clear of the swell.
const LOWEST: f32 = 0.45;

/// Bring a road's way from the deck at point `edge` (the last held point of a run, the way
/// leaving it `outward`, -1 or 1) down onto the ground (`floor`): over lower ground the deck runs
/// on (bridge stretches, on posts) coming down at the road's `grade` until it meets the ground,
/// so no ground is raised to meet it; over a road on the ground, or where the line ends, it comes
/// down there (as gently as it can: coming down over the last of the `water` too, never lower
/// than [`LOWEST`] over it); after [`OVER_DRY`] metres the rest is ramped into the land at the
/// grade. Where
/// the bank stands higher than another road's deck the way runs off (a deck of its own over the
/// water has risen to its banks already), the way is cut down to it at the grade.
#[allow(clippy::too_many_arguments)]
fn come_down(
    height: &mut [f32],
    ways: &mut [Way],
    floor: &[f32],
    water: &[Option<f32>],
    held: &[bool],
    under: &[Option<(f32, bool)>],
    run: &[f32],
    grade: f32,
    edge: usize,
    outward: isize,
) {
    let n = height.len();
    let next = |k: usize| -> Option<usize> {
        let j = k as isize + outward;
        (j >= 0 && (j as usize) < n).then_some(j as usize)
    };
    let pinned = matches!(under[edge], Some((_, true)));
    let top = height[edge];
    let (mut k, mut over) = (edge, 0.0f32);
    // Where the deck had to come down sooner than its grade lets it.
    let mut sudden = None;
    while let Some(j) = next(k) {
        if held[j] {
            return; // another deck: its own way down meets this one's
        }
        let s = k.min(j);
        let down = height[k] - grade * run[s];
        if down <= floor[j] + MEET {
            ways[s] = Way::Bridge;
            if pinned && k == edge && floor[j] > top + grade * run[s] {
                // A bank higher than the deck the way joins: cut down to it.
                let (mut at, mut h) = (j, top);
                loop {
                    h += grade * run[at.min(at.wrapping_add_signed(-outward))];
                    if height[at] <= h {
                        break;
                    }
                    height[at] = h;
                    let Some(m) = next(at) else { break };
                    if held[m] {
                        break;
                    }
                    at = m;
                }
            }
            return;
        }
        ways[s] = Way::Bridge;
        if under[j].is_some() || next(j).is_none() {
            sudden = Some(j);
            break;
        }
        if over >= OVER_DRY {
            // The low ground runs on too far: what is left is ramped into the land.
            height[j] = max(height[j], down);
            let (mut at, mut h) = (j, down);
            while let Some(m) = next(at) {
                h -= grade * run[at.min(m)];
                if held[m] || height[m] >= h {
                    break;
                }
                height[m] = h;
                at = m;
            }
            return;
        }
        height[j] = max(height[j], down);
        over += run[s];
        k = j;
    }
    // Down onto the road (or the end) at `j`: the deck over the water before it comes down at
    // the grade towards it, as low as it may, then evenly from the edge.
    if let Some(j) = sudden {
        let back = |k: usize| -> Option<usize> {
            let i = k as isize - outward;
            (i >= 0 && (i as usize) < n).then_some(i as usize)
        };
        let span: f32 = (edge.min(j)..edge.max(j)).map(|s| run[s]).sum();
        let (mut at, mut along) = (edge, span);
        while let Some(w) = water[at].filter(|_| !matches!(under[at], Some((_, true)))) {
            let lowest = max(floor[j] + grade * along, w + LOWEST);
            if lowest >= height[at] {
                break;
            }
            height[at] = lowest;
            let Some(m) = back(at) else { break };
            along += run[at.min(m)];
            at = m;
        }
        let top = height[edge];
        let (mut at, mut along) = (edge, 0.0f32);
        while at != j {
            let m = next(at).expect("on the way to j");
            along += run[at.min(m)];
            height[m] = max(lerp(top, floor[j], along / span), floor[m]);
            at = m;
        }
    }
}

/// Hold the dry ground under road `index`'s decks as it is: graded firmly where it lies, so
/// nothing graded after it (another road's shoulders, a yard) heaps it up round a deck.
fn hold_under_decks(p: &mut Planner, index: u32) {
    let road = &p.roads[index as usize];
    let half = road.width * 0.5;
    let frame = p.land.frame();
    let mut held: Vec<(usize, usize)> = Vec::new();
    for (s, w) in road.points.windows(2).enumerate() {
        if road.ways[s] != Way::Bridge {
            continue;
        }
        let (a, c) = ([w[0][0], w[0][2]], [w[1][0], w[1][2]]);
        let rect = [min(a[0], c[0]) - half, min(a[1], c[1]) - half, max(a[0], c[0]) + half, max(a[1], c[1]) + half];
        held.extend(p.samples_in(rect).filter(|&(i, j)| {
            p.land.hydrology.lake.get(i, j) == 0
                && integra_math::plane::segment_distance(frame.position(i, j), a, c) <= half
        }));
    }
    for (i, j) in held {
        p.graded.set(i, j, 1.0);
        p.graded_by.set(i, j, index + 1);
    }
}

/// For each point of `line`, the road laid before it there (the one whose centre line is
/// nearest, within its half width), if any: its height there, and whether it is a deck there
/// (one of its bridge stretches).
fn roads_under(p: &Planner, line: &[[f32; 2]]) -> Vec<Option<(f32, bool)>> {
    let mut out = vec![None; line.len()];
    let widest = p.roads.iter().map(|r| r.width * 0.5).fold(0.0, max);
    let reach = widest + p.nodes.cell * 1.5;
    let near: Vec<usize> =
        (0..line.len()).filter(|&i| p.road_distance[p.node_at(line[i][0], line[i][1]) as usize] <= reach).collect();
    if near.is_empty() {
        return out;
    }
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for &i in &near {
        let [x, z] = line[i];
        bounds = [min(bounds[0], x), min(bounds[1], z), max(bounds[2], x), max(bounds[3], z)];
    }
    let mut best = vec![f32::MAX; line.len()];
    for road in &p.roads {
        let half = road.width * 0.5;
        for (s, w) in road.points.windows(2).enumerate() {
            let (a, c) = (w[0], w[1]);
            if min(a[0], c[0]) - half > bounds[2]
                || max(a[0], c[0]) + half < bounds[0]
                || min(a[2], c[2]) - half > bounds[3]
                || max(a[2], c[2]) + half < bounds[1]
            {
                continue;
            }
            for &i in &near {
                let (foot, t) = integra_math::plane::closest_on_segment(line[i], [a[0], a[2]], [c[0], c[2]]);
                let d = integra_math::plane::distance(line[i], foot);
                if d <= half && d < best[i] {
                    best[i] = d;
                    out[i] = Some((lerp(a[1], c[1], t), road.ways[s] == Way::Bridge));
                }
            }
        }
    }
    out
}

/// Lay a road of kind `kind` along `points` (its centre line before smoothing) over `nodes`
/// (marked as on it, with every node its line passes): smoothed, profiled, graded into the
/// land, claimed and painted. Returns its index, or `None` for a line too short to be one.
fn lay(p: &mut Planner, kind_index: usize, points: &[[f32; 2]], nodes: &[u32]) -> Option<u32> {
    let kind = p.recipe.roads[kind_index].clone();
    let smooth = integra_math::polyline::chaikin(points, false, 2);
    let line = resample(&smooth, STEP);
    if line.len() < 2 {
        return None;
    }

    // What lies under the line: the ground, the water, and the roads laid before it.
    let mut ground: Vec<f32> = Vec::with_capacity(line.len());
    let mut water: Vec<Option<f32>> = Vec::with_capacity(line.len());
    for &[x, z] in &line {
        let s = p.land.surface_at(x, z);
        ground.push(s.ground);
        water.push(if s.on_water() { s.water } else { None });
    }
    let n = line.len();
    let under = roads_under(p, &line);
    // Where the way is held to a deck: over the water, or on another road's deck.
    let on_deck = |i: usize| matches!(under[i], Some((_, true)));
    let held: Vec<bool> = (0..n).map(|i| water[i].is_some() || on_deck(i)).collect();
    // The ground smoothed along the way, each point over as many points on either side (up to
    // three) as it has before a held one: a bank keeps its own height to the water's edge.
    let mut height = ground.clone();
    for i in 0..n {
        if held[i] {
            continue;
        }
        let r = (1..=3).find(|&k| (i >= k && held[i - k]) || (i + k < n && held[i + k])).map_or(3, |k| k - 1);
        let (lo, hi) = (i.saturating_sub(r), (i + r).min(n - 1));
        height[i] = ground[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32;
    }
    // Where the smoothed ground climbs too steeply for the kind: stairs (where it may), else the
    // profile is held to its grade.
    let run: Vec<f32> = line
        .windows(2)
        .map(|w| {
            let (dx, dz) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
            max((dx * dx + dz * dz).sqrt(), 0.05)
        })
        .collect();
    let mut ways: Vec<Way> = (0..n - 1)
        .map(|i| {
            if water[i].is_some() || water[i + 1].is_some() || (held[i] && held[i + 1]) {
                Way::Bridge
            } else {
                let g = (height[i + 1] - height[i]).abs() / run[i];
                if g > kind.max_grade * 1.05 && kind.stairs.is_some() { Way::Stairs } else { Way::Ground }
            }
        })
        .collect();
    // A lone stretch of ground between stairs is stairs too (no landings shorter than 2 m).
    for i in 1..ways.len().saturating_sub(1) {
        if ways[i] == Way::Ground && ways[i - 1] == Way::Stairs && ways[i + 1] == Way::Stairs {
            ways[i] = Way::Stairs;
        }
    }
    let grade = kind.max_grade;
    let on_ground = |i: usize, ways: &[Way]| ways[i] == Way::Ground && !held[i] && !held[i + 1];
    for i in 1..n {
        if on_ground(i - 1, &ways) {
            let r = grade * run[i - 1];
            height[i] = clamp(height[i], height[i - 1] - r, height[i - 1] + r);
        }
    }
    for i in (0..n - 1).rev() {
        if on_ground(i, &ways) {
            let r = grade * run[i];
            height[i] = clamp(height[i], height[i + 1] - r, height[i + 1] + r);
        }
    }
    // The way on the ground, before any deck.
    let floor = height.clone();

    // Decks: from bank to bank clear of the water (or as high as a bank above that), at another
    // road's deck's height where the way runs onto it; each comes down off the water at the
    // road's grade on posts until it meets the ground.
    let clearance = p.recipe.grading.clearance;
    let mut i = 0;
    while i < n {
        if !held[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && held[i] {
            i += 1;
        }
        let end = i; // the first point after the run (or n)
        let level = (start..end).filter_map(|k| water[k]).fold(f32::MIN, max);
        let deck = level + clearance;
        // What the deck is held to: each bank (at the deck's height, or the bank's if higher),
        // every point on another road's deck, and the deck's own height at an open end.
        let mut anchors: Vec<(f32, f32)> = Vec::new();
        if start > 0 {
            anchors.push(((start - 1) as f32, max(floor[start - 1], deck)));
        } else if !on_deck(start) {
            anchors.push((-1.0, deck));
        }
        anchors.extend((start..end).filter_map(|k| under[k].filter(|u| u.1).map(|u| (k as f32, u.0))));
        if end < n {
            anchors.push((end as f32, max(floor[end], deck)));
        } else if !on_deck(end - 1) {
            anchors.push((end as f32, deck));
        }
        let mut a = 0;
        for k in start..end {
            if let Some((h, true)) = under[k] {
                height[k] = h;
                continue;
            }
            let x = k as f32;
            while a + 2 < anchors.len() && anchors[a + 1].0 <= x {
                a += 1;
            }
            let ((x0, h0), (x1, h1)) = (anchors[a], anchors[(a + 1).min(anchors.len() - 1)]);
            let t = if x1 > x0 { (x - x0) / (x1 - x0) } else { 0.0 };
            height[k] = max(lerp(h0, h1, t), deck);
        }
        for (edge, outward) in [(start, -1isize), (end - 1, 1)] {
            come_down(&mut height, &mut ways, &floor, &water, &held, &under, &run, grade, edge, outward);
        }
    }

    let points: Vec<[f32; 3]> = line.iter().zip(&height).map(|(&[x, z], &y)| [x, y, z]).collect();
    let index = p.roads.len() as u32;
    p.roads.push(Road { kind: kind_index as u16, points, ways, width: kind.width });
    grade_road(p, index);
    hold_under_decks(p, index);
    let mut nodes: Vec<u32> = nodes.to_vec();
    for &[x, z] in &line {
        nodes.push(p.node_at(x, z));
    }
    nodes.sort_unstable();
    nodes.dedup();
    p.mark_road(index, &nodes);
    Some(index)
}

/// Grade road `index` into the land (its way level with its profile, blended over the
/// shoulders), claim it and paint it.
fn grade_road(p: &mut Planner, index: u32) {
    let road = p.roads[index as usize].clone();
    let half = road.width * 0.5;
    let blend = p.recipe.grading.blend;
    let reach = half + blend;
    let frame = p.land.frame();
    let mut touched: Vec<usize> = Vec::new();
    for (s, w) in road.points.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let bridge = road.ways[s] == Way::Bridge;
        let rect = [min(a[0], b[0]) - reach, min(a[2], b[2]) - reach, max(a[0], b[0]) + reach, max(a[2], b[2]) + reach];
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let len2 = max(dx * dx + dz * dz, 1e-6);
        let samples: Vec<(usize, usize)> = p.samples_in(rect).collect();
        for (i, j) in samples {
            let [x, z] = frame.position(i, j);
            let t = clamp(((x - a[0]) * dx + (z - a[2]) * dz) / len2, 0.0, 1.0);
            let (px, pz) = (a[0] + dx * t, a[2] + dz * t);
            let d = ((x - px) * (x - px) + (z - pz) * (z - pz)).sqrt();
            if d > reach {
                continue;
            }
            let k = j * frame.nx + i;
            let slot = &mut p.scratch[k];
            if slot.0 == f32::MAX {
                touched.push(k);
            }
            if d < slot.0 {
                *slot = (d, lerp(a[1], b[1], t), bridge);
            }
        }
    }
    let zone = p.zone(&p.recipe.paint.road);
    p.grading = index + 1;
    for k in touched {
        let (d, h, bridge) = p.scratch[k];
        p.scratch[k] = (f32::MAX, 0.0, false);
        let (i, j) = (k % frame.nx, k / frame.nx);
        if d <= half + 0.75 && p.claim.get(i, j) == Claim::Free as u8 {
            p.claim.set(i, j, Claim::Road as u8);
        }
        if bridge {
            continue;
        }
        let core = half + 0.3;
        let weight = if d <= core { 1.0 } else { 1.0 - smoothstep(core, reach, d) };
        // The plaza keeps its own level.
        if p.claim.get(i, j) != Claim::Plaza as u8 {
            p.grade_sample(i, j, h, weight);
        }
        if d <= half + 0.2 && p.claim.get(i, j) != Claim::Plaza as u8 {
            p.paint_sample(i, j, zone);
        }
    }
    p.grading = 0;
}

#[cfg(test)]
mod tests {
    use integra_terrain::Land;
    use serde_json::json;

    use super::*;
    use crate::tests::{town_json, valley};
    use crate::{Blocks, Recipe};

    /// A yard is levelled before its road is sought, and given up again where none reaches it: a
    /// road whose shoulder it reached over still owns the ground it graded, so taken up later it
    /// gives it back.
    #[test]
    fn a_yard_given_up_leaves_a_road_the_ground_it_graded() {
        let land = Land::shape(&valley(), 3);
        let patch = json!({ "prune": { "detour": 2.0, "past": 2.0 } });
        let recipe = Recipe::patched(&town_json().to_string(), &patch).unwrap();
        let mut p = Planner::new(&land, &recipe, &Blocks, 3);
        place_core(&mut p, None);
        let untouched = p.land.ground.heights.clone();
        // A lane that serves nothing, and a yard whose edge reaches over its shoulder.
        let [cx, _, cz] = p.core;
        let start = [cx - 12.0, cz + recipe.core.keep + 12.0];
        let lane = recipe.roads.iter().position(|r| r.name == "lane").unwrap();
        lay(&mut p, lane, &[start, [start[0] + 24.0, start[1]]], &[]).expect("a lane");
        let (heights, graded, graded_by) = (p.land.ground.heights.clone(), p.graded.clone(), p.graded_by.clone());
        let (_, before) = grade_yard(&mut p, [start[0] + 12.0, start[1] + 8.0], 6.0);
        assert!(p.graded_by.data != graded_by.data, "the yard reaches the lane's shoulder");
        give_back(&mut p, before);
        assert!(p.graded_by.data == graded_by.data, "the lane's ground is the lane's again");
        assert!(p.land.ground.heights.data == heights.data && p.graded.data == graded.data);
        crate::prune::prune(&mut p);
        assert!(p.roads.is_empty());
        assert!(p.land.ground.heights.data == untouched.data, "the lane taken up gave its ground back");
    }
}
