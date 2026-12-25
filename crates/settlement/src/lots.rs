//! Where buildings stand: the landmarks, then lots along every road's frontage, each with its
//! district, its archetype and a foundation fitted to the ground under it; and, once everything
//! stands, where life happens.
//!
//! A landmark placed by hand ([`Place::Spot`]) stands where its spot says, facing the way it
//! says, whatever the ground: fitted to it where its archetype's foundations fit, else on a pad
//! levelled at the ground's mean, or with its floor at the spot's `floor` (nothing graded or
//! painted round it, its plinth from the lowest land under it). Its ground, and every hand-placed
//! furnishing's, is held before any road is searched ([`hold_spots`]), so the roads and lots
//! the town grows keep off what the author placed.

use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};
use integra_math::ease::smoothstep;
use integra_terrain::num::{lerp, max, min, order_key, within};

use crate::forms::{self, Frame, GardenPlot, Plot, forward, rotate, world_half};
use crate::network::facing_towards;
use crate::planner::{Claim, Later, Planner};
use crate::recipe::{Archetype, Face, Foundation, Frontage, Place, Purpose, Spot};
use crate::{Anchor, AnchorKind, Form, Held, Hook, Hull, Lot, Role, Way, What};

/// Room kept round a building's footprint, metres.
const MARGIN: f32 = 0.5;
/// Room a new footprint needs from anything claimed, metres.
const CLEAR: f32 = 0.25;
/// How far two lots' footprints may overlap and still stand side by side, metres.
const SLIVER: f32 = 0.05;
/// A solid foundation's top stands this far above the ground it is built on (its graded pad,
/// or a game's own ground a spot gives the height of), metres. Coplanar terrain and plinth
/// faces z-fight; this is a real step, shared by drawing and collision.
const FOUNDATION_RISE: f32 = 0.15;

/// A footprint centred at `(x, z)`, `width` across and `depth` deep, facing `facing`:
/// `[min x, min z, max x, max z]`.
fn rect(x: f32, z: f32, width: f32, depth: f32, facing: u8) -> [f32; 4] {
    let [hx, hz] = world_half(width, depth, facing);
    [x - hx, z - hz, x + hx, z + hz]
}

fn grow(r: [f32; 4], by: f32) -> [f32; 4] {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}

/// What a building of archetype `a` on `footprint` (`width` across its front, `depth` deep,
/// facing `facing`) claims: its footprint and a margin round it; one spanning a road
/// ([`crate::FormTraits::spans_road`]) only the ground its supports stand on
/// ([`crate::Style::supports`]).
fn held(
    p: &Planner,
    a: &Archetype,
    footprint: [f32; 4],
    width: f32,
    depth: f32,
    facing: u8,
    margin: f32,
) -> Vec<[f32; 4]> {
    if !p.style.form(a.form.as_deref()).spans_road {
        return vec![grow(footprint, margin)];
    }
    let (cx, cz) = ((footprint[0] + footprint[2]) * 0.5, (footprint[1] + footprint[3]) * 0.5);
    p.style
        .supports(a, width, depth)
        .into_iter()
        .map(|[x0, z0, x1, z1]| {
            let (a, c) = (rotate([x0, 0.0, z0], facing), rotate([x1, 0.0, z1], facing));
            [cx + min(a[0], c[0]), cz + min(a[2], c[2]), cx + max(a[0], c[0]), cz + max(a[2], c[2])]
        })
        .collect()
}

/// How a building is put on its footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stand {
    /// Fitted to the ground ([`fit`]), the way out of its door kept clear: what the town places.
    Fitted,
    /// Placed by hand on the land: fitted to it where its foundations fit, else on a pad
    /// levelled at the ground's mean; the way out of its door is the author's to keep.
    Hand,
    /// Placed by hand on a game's own ground over the land, its face at this height: nothing
    /// fitted, graded or painted, its plinth from the lowest land under it up to a step above
    /// that face ([`FOUNDATION_RISE`]).
    Floor(f32),
    /// Set down by hand on the ground as it lies by then, without a foundation: on the lowest of it
    /// under the footprint.
    Loose,
}

/// How an archetype would stand on a footprint, if it may: the foundation and the floor level.
fn fit(p: &Planner, a: &Archetype, footprint: [f32; 4]) -> Option<(Foundation, f32)> {
    fits(p, a, footprint).first().copied()
}

/// Every way an archetype may stand on a footprint, the one [`fit`] takes first: piles over
/// water; else a pad, a terrace, stilts, as the ground's rise allows.
fn fits(p: &Planner, a: &Archetype, footprint: [f32; 4]) -> Vec<(Foundation, f32)> {
    let g = p.ground_under(footprint);
    let grading = &p.recipe.grading;
    let allows = |f: Foundation| a.foundations.contains(&f);
    if g.wet > 0.0 {
        if allows(Foundation::Piles) && g.deep <= grading.piles && g.wet >= 0.3 {
            return vec![(Foundation::Piles, max(g.level + grading.clearance, g.high + 0.3))];
        }
        return Vec::new();
    }
    let rise = g.high - g.low;
    if p.style.form(a.form.as_deref()).spans_road {
        return vec![(Foundation::Pad, g.mean)];
    }
    let mut out = Vec::new();
    if rise <= grading.pad && allows(Foundation::Pad) {
        out.push((Foundation::Pad, g.mean));
    }
    if rise <= grading.terrace && allows(Foundation::Terrace) {
        out.push((Foundation::Terrace, g.mean));
    }
    if rise <= grading.stilts && allows(Foundation::Stilts) {
        out.push((Foundation::Stilts, g.high + 0.25));
    }
    out
}

/// Put an archetype on a footprint as `stand` says: level or terrace the ground, claim it,
/// build it, and add the terrace's retaining walls. Returns the lot.
#[allow(clippy::too_many_arguments)]
fn settle(
    p: &mut Planner,
    archetype: usize,
    footprint: [f32; 4],
    width: f32,
    depth: f32,
    facing: u8,
    district: u8,
    road: u32,
    height: f32,
    stand: Stand,
    margin: f32,
    rng: &mut Random,
) -> Option<u32> {
    let a = p.recipe.archetypes[archetype].clone();
    // Its garden's ground behind it, if its archetype keeps one: it stands with it or not at all
    // where the town places it, and only where it is free where an author did.
    let garden = match (&a.garden, stand) {
        (Some(g), Stand::Fitted | Stand::Hand) => {
            let r = behind(footprint, facing, g.depth);
            match (garden_free(p, &a, r), stand) {
                (true, _) => Some(r),
                (false, Stand::Fitted) => return None,
                (false, _) => None,
            }
        }
        _ => None,
    };
    // The ground it stands on: its footprint and its garden, levelled together.
    let ground = garden.map_or(footprint, |g| union(footprint, g));
    let form = p.style.form(a.form.as_deref());
    let ways: Vec<(Foundation, f32)> = match stand {
        // A building keeping a front yard tries each way the ground allows for one with a way in.
        Stand::Fitted if a.front.is_some() => fits(p, &a, ground),
        Stand::Fitted => fit(p, &a, ground).into_iter().collect(),
        Stand::Hand => vec![fit(p, &a, ground).unwrap_or_else(|| (Foundation::Pad, p.ground_under(ground).mean))],
        Stand::Floor(y) => vec![(Foundation::Pad, y)],
        Stand::Loose => vec![(Foundation::Pad, p.ground_under(footprint).low)],
    };
    // The first way it may stand where the town places it: its way out clear of what stands
    // about it, and with a front yard, if its archetype keeps one, free and a way in across it
    // from the street to its door.
    let (foundation, floor, front) = ways.into_iter().find_map(|(foundation, floor)| {
        let posts = matches!(foundation, Foundation::Stilts | Foundation::Piles);
        if stand != Stand::Fitted {
            return Some((foundation, floor, None));
        }
        let front = match &a.front {
            Some(f) => {
                let r = before(footprint, facing, f.depth);
                if !front_free(p, r, posts) {
                    return None;
                }
                let mut floor = floor_for(p, foundation, ground, floor, r, facing, f.depth, road);
                // A plinth's floor stands over whatever its grading cannot move under it (a road's
                // or an earlier pad's firm ground), as it is built.
                if !posts && let Some(pin) = pinned(p, grow(footprint, p.land.frame().cell * 0.5)) {
                    floor = max(floor, pin);
                }
                let door = floor + if posts { 0.0 } else { FOUNDATION_RISE };
                Some((floor, r, way_in(p, r, facing, f.depth, posts, door, road)?))
            }
            None => None,
        };
        let floor = front.map_or(floor, |(floor, ..)| floor);
        if form.entrance && p.hits_built(&approach(footprint, facing, floor)) {
            return None;
        }
        Some((foundation, floor, front.map(|(_, r, w)| (r, w))))
    })?;
    let on_land = !matches!(stand, Stand::Floor(_) | Stand::Loose);
    let blend = p.recipe.grading.blend;
    let mut low = p.ground_under(footprint).low;
    let yard = p.zone(&p.recipe.paint.yard);
    // A solid foundation under it: a plinth whose top is its floor.
    let plinth =
        matches!(foundation, Foundation::Pad | Foundation::Terrace) && !form.spans_road && stand != Stand::Loose;
    let grounded = plinth && on_land;
    // Grade every vertex of the terrain triangles touching the footprint, including those
    // just outside it. A fixed apron alone misses corners on coarser heightfields.
    let cell = p.land.frame().cell;
    // The front yard's ramp first: the pad's apron then keeps to it.
    if let Some((r, way)) = &front
        && let Some([near, far]) = way.ramp
    {
        grade_ramp(p, *r, facing, way.length, near, far, cell);
    }
    let pad = grow(ground, if grounded { max(0.6, cell) } else { 0.6 });
    match foundation {
        _ if !on_land => {}
        Foundation::Pad => p.grade_rect(pad, floor, blend),
        Foundation::Terrace => p.grade_rect(pad, floor, 0.01),
        _ => {}
    }
    let floor = if grounded {
        // A road or an earlier pad can hold a sample at a different height. Clear the
        // highest supporting vertex, rather than assuming grading replaced all of them.
        let support = p.ground_under(grow(footprint, cell * 0.5));
        low = min(low, support.low);
        max(floor, support.high) + FOUNDATION_RISE
    } else if plinth {
        // On a game's own ground at `floor`: its plinth's top a step above that ground's face.
        floor + FOUNDATION_RISE
    } else {
        floor
    };
    // Its yard: the trodden ground round it (deeper where its district says), painted
    // wherever no road or plaza paints its own.
    let yard_depth = p.recipe.districts.get(district as usize).map_or(0.0, |d| d.yard);
    if on_land && !form.spans_road && foundation != Foundation::Piles {
        let trodden = front.map_or(ground, |(r, _)| union(ground, r));
        let around: Vec<(usize, usize)> = p.samples_in(grow(trodden, max(1.2, yard_depth))).collect();
        for (i, j) in around {
            let c = p.claim.get(i, j);
            if c != Claim::Road as u8 && c != Claim::Plaza as u8 {
                p.paint_sample(i, j, yard);
            }
        }
    }
    for r in held(p, &a, footprint, width, depth, facing, margin) {
        p.claim_rect(r, Claim::Building);
    }
    if let Some(g) = garden {
        p.claim_rect(g, Claim::Garden);
    }
    // Its front yard, where no road runs (a road's edge it gives onto stays the road's).
    if let Some((r, _)) = front {
        let samples: Vec<(usize, usize)> = p.samples_in(r).collect();
        for (i, j) in samples {
            if p.claim.get(i, j) != Claim::Road as u8 {
                p.claim.set(i, j, Claim::Front as u8);
            }
        }
    }
    let lot_index = p.lots.len() as u32;
    let centre = [(footprint[0] + footprint[2]) * 0.5, floor, (footprint[1] + footprint[3]) * 0.5];
    let frame = Frame { origin: centre, facing };
    let plot = Plot { archetype, lot: lot_index, width, depth, frame, foundation, base: low, height, raise: 0 };
    // What its raised form is built again from: the stream as it was before it.
    let before = *rng;
    let building = forms::build(p, &plot, rng)?;
    let built = p.buildings[building as usize].pieces.len() as u32;
    if foundation == Foundation::Terrace {
        retaining_walls(p, building, ground, floor, &a, front.is_some());
    }
    if let Some((_, way)) = &front {
        way_across(p, building, &plot, way);
    }
    let wealth = p.wealth_at(centre[0], centre[2]);
    let front = front.map(|(r, _)| r);
    p.lots.push(Lot {
        footprint,
        facing,
        district,
        foundation,
        floor,
        base: low,
        road,
        building,
        wealth,
        garden,
        front,
    });
    if a.raise.is_some() || garden.is_some() {
        p.later.push(Later { lot: lot_index, rng: before, built });
    }
    Some(lot_index)
}

/// The highest ground under `rect` that grading no longer moves: levelled firmly already (a
/// road's, an earlier pad's).
fn pinned(p: &Planner, rect: [f32; 4]) -> Option<f32> {
    p.samples_in(rect)
        .filter(|&(i, j)| p.graded.get(i, j) >= 1.0)
        .map(|(i, j)| p.land.ground.heights.get(i, j))
        .fold(None, |best: Option<f32>, h| Some(best.map_or(h, |b| max(b, h))))
}

/// The ground `depth` deep behind a footprint facing `facing`, as wide as it.
fn behind(footprint: [f32; 4], facing: u8, depth: f32) -> [f32; 4] {
    let [x0, z0, x1, z1] = footprint;
    // The back faces the way opposite the front (0 +Z, 1 +X, 2 -Z, 3 -X).
    match facing & 3 {
        0 => [x0, z0 - depth, x1, z0],
        1 => [x0 - depth, z0, x0, z1],
        2 => [x0, z1, x1, z1 + depth],
        _ => [x1, z0, x1 + depth, z1],
    }
}

/// The ground `depth` deep before a footprint facing `facing`, as wide as it.
fn before(footprint: [f32; 4], facing: u8, depth: f32) -> [f32; 4] {
    let [x0, z0, x1, z1] = footprint;
    match facing & 3 {
        0 => [x0, z1, x1, z1 + depth],
        1 => [x1, z0, x1 + depth, z1],
        2 => [x0, z0 - depth, x1, z0],
        _ => [x0 - depth, z0, x0, z1],
    }
}

/// The steepest a front yard's ground is graded, rise over run: what a piece is set down on.
const YARD_SLOPE: f32 = 0.16;
/// How far a floor may stand over the ground before it with no steps up to it, metres (a body
/// walks up half a metre).
const SILL: f32 = 0.3;
/// How steep a building's front steps are, rise over going.
const STEPS_SLOPE: f32 = forms::STAIR_SLOPE;
/// How wide a building's front steps are, metres: its doorway and a margin either side.
const STEPS_WIDTH: f32 = 2.4;
/// How much of the way to the street a building's front steps leave before it, metres.
const STEPS_SHORT: f32 = 0.4;
/// How much of a front deck its steps down to the street leave at its floor, metres.
const DECK_KEPT: f32 = 1.4;
/// How far in from a road's edge its way begins for a building fronting it ([`street`]), metres:
/// a body's width.
const STREET_IN: f32 = 0.3;
/// How far short of where the street's way begins ([`street`]) a front deck over the water ends
/// where the street is a deck there (a bridge's way), metres: at the road's edge, meeting the
/// road's own deck, which runs on under what comes onto it ([`crate::forms::bridges`]), its
/// railing open there.
const DECK_SHORT: f32 = STREET_IN;
/// How far on into the street's way a front deck over the water runs where the street is the
/// ground there, metres: its end, or its steps' foot, on the street.
const DECK_ON: f32 = 0.1;
/// How far beyond a front yard's far edge a road's way may begin for the yard to front it,
/// metres: farther, it gives onto an alley (a row behind).
const FRONTS: f32 = 8.0;

/// How a building's way in is made across its front yard ([`way_in`]).
#[derive(Clone, Copy, Debug)]
struct WayIn {
    /// The yard's ground at the building and `length` metres out (at the street's edge, or the
    /// yard's far edge with no street before it), graded between; none: a deck at the floor, out
    /// over the water to the street.
    ramp: Option<[f32; 2]>,
    /// How far the ramp (or the deck) reaches from the building, metres.
    length: f32,
    /// How far the street lies below a deck's floor: steps down to it at the deck's end.
    drop: f32,
    /// How far short of where the street's way begins a deck ends, metres: at the road's edge
    /// where the road is a deck there ([`DECK_SHORT`]), else on into its way ([`DECK_ON`]).
    short: f32,
}

/// The steps down from a floor at `floor` onto a ramp from `near` (at the building) to `far`
/// (`length` metres out): how far out they reach and how far down, where the floor stands more
/// than a [`SILL`] over the ramp's foot (none where it does not). They meet the ramp where their
/// slope, down from the floor, crosses it.
fn steps_onto(floor: f32, near: f32, far: f32, length: f32) -> Option<(f32, f32)> {
    let rise = floor - near;
    if rise <= SILL + 1e-3 {
        return None;
    }
    let run = rise / (STEPS_SLOPE + (far - near) / length);
    Some((run, run * STEPS_SLOPE))
}

/// Whether a front yard may be kept on `r`: free ground (a view kept open, a work's or a court's
/// yard, a road's edge it gives onto; water too, for a building on posts), on no lot, garden or
/// other front yard, nothing built in it to a body's height and no door opening into it.
fn front_free(p: &Planner, r: [f32; 4], wet_ok: bool) -> bool {
    let inside = grow(r, -(p.land.frame().cell * 0.5 + SLIVER));
    if inside[2] <= inside[0] || inside[3] <= inside[1] {
        return false;
    }
    let ground = p.ground_under(r);
    let volume = Aabb { min: Vec3::new(r[0], ground.low + 0.2, r[1]), max: Vec3::new(r[2], ground.high + 2.6, r[3]) };
    let apart = |o: Option<[f32; 4]>| o.is_none_or(|o| !forms::rects_overlap(o, r, SLIVER));
    p.rect_free(inside, &[Claim::View, Claim::Yard, Claim::Road], wet_ok)
        && p.lots.iter().all(|l| apart(Some(l.footprint)) && apart(l.garden) && apart(l.front))
        && !p.hits_built(&volume)
        && !p.in_doorway(&volume, u32::MAX)
}

/// The street a front yard on `r` (before a building facing `facing`) gives onto: straight out
/// from the middle of its far edge, how far road `road`'s way (short of its edges by a body's
/// width: [`STREET_IN`]) begins, found to a millimetre, the road's height there (its deck's over
/// the water) and whether it is a deck there (a bridge's way); none where it begins farther than
/// [`FRONTS`].
fn street(p: &Planner, road: u32, r: [f32; 4], facing: u8) -> Option<(f32, f32, bool)> {
    let road = p.roads.get(road as usize)?;
    let f = forward(facing);
    let (hx, hz) = ((r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5);
    let edge = [(r[0] + r[2]) * 0.5 + f[0] * hx, (r[1] + r[3]) * 0.5 + f[1] * hz];
    let on = |q: [f32; 2]| {
        let mut best = (f32::MAX, 0.0f32, false);
        for (k, w) in road.points.windows(2).enumerate() {
            let (a, c) = (w[0], w[1]);
            let (dx, dz) = (c[0] - a[0], c[2] - a[2]);
            let length = dx * dx + dz * dz;
            let t =
                if length > 0.0 { (((q[0] - a[0]) * dx + (q[1] - a[2]) * dz) / length).clamp(0.0, 1.0) } else { 0.0 };
            let (px, pz) = (a[0] + dx * t - q[0], a[2] + dz * t - q[1]);
            let d = (px * px + pz * pz).sqrt();
            if d < best.0 {
                best = (d, lerp(a[1], c[1], t), road.ways.get(k) == Some(&Way::Bridge));
            }
        }
        (best.0 <= road.width * 0.5 - STREET_IN).then_some((best.1, best.2))
    };
    let out = |d: f32| on([edge[0] + f[0] * d, edge[1] + f[1] * d]);
    let (d, there) = (0..=((FRONTS + STREET_IN) / 0.1) as usize).find_map(|k| {
        let d = k as f32 * 0.1;
        out(d).map(|there| (d, there))
    })?;
    // Where between the last step short of it and this one it begins.
    let (mut short, mut on_it, mut there) = ((d - 0.1).max(0.0), d, there);
    for _ in 0..7 {
        let mid = (short + on_it) * 0.5;
        match out(mid) {
            Some(h) => (on_it, there) = (mid, h),
            None => short = mid,
        }
    }
    Some((on_it, there.0, there.1))
}

/// The way in to a building on posts (`posts`) or a plinth across its front yard `r` (`depth`
/// deep before it, facing `facing`), its door's floor at `door`, fronting road `road`, if one
/// fits (see [`crate::recipe::Front`]):
///
/// - over the water (any of it), a deck at the floor out to the street, steps down at its end
///   where the street lies lower (only a building on posts stands over the water);
/// - else the yard's ground graded from the building's ground (as near its floor as the yard may
///   slope) to the street's height at its edge (or the ground at the yard's far edge, with no
///   street before it), never steeper than [`YARD_SLOPE`] and never above the floor; and where the
///   floor stands more than a [`SILL`] over the yard, steps down onto it, their foot on the ramp
///   at least [`STEPS_SHORT`] before the street (or the yard's far edge).
fn way_in(p: &Planner, r: [f32; 4], facing: u8, depth: f32, posts: bool, door: f32, road: u32) -> Option<WayIn> {
    let (far, length, street, decked) = yard_end(p, r, facing, depth, road);
    if p.ground_under(r).wet > 0.0 {
        // A deck at the floor; where the street lies lower, steps down to it at the deck's end,
        // leaving the deck room before them.
        let drop = door - far;
        let short = if decked { DECK_SHORT } else { -DECK_ON };
        let fits = street && posts && drop >= -SILL && (drop <= SILL || drop / STEPS_SLOPE <= length - short - DECK_KEPT);
        return fits.then_some(WayIn { ramp: None, length, drop: max(drop, 0.0), short });
    }
    // The ground at the building: up to its plinth's foot (a sill under a deck on posts), as near
    // as the yard's slope lets it come to the street.
    let top = door - if posts { SILL } else { FOUNDATION_RISE };
    let fall = YARD_SLOPE * length;
    let near = top.clamp(far - fall, far + fall);
    if near > top + 1e-3 {
        // The street stands higher than the floor and the yard may slope to it.
        return None;
    }
    // Steps down from the door, if it stands high, must meet the ground short of the street.
    if let Some((run, _)) = steps_onto(door, near, far, length)
        && !(run > 0.0 && run <= length - STEPS_SHORT)
    {
        return None;
    }
    Some(WayIn { ramp: Some([near, far]), length, drop: 0.0, short: 0.0 })
}

/// Where a front yard on `r` (before a building facing `facing`, `depth` deep) ends: the height
/// there, how far out from the building that is, whether it is a street (road `road`'s way,
/// [`street`]: its height there), else the yard's far edge (the ground's height there), and
/// whether the street is a deck there.
fn yard_end(p: &Planner, r: [f32; 4], facing: u8, depth: f32, road: u32) -> (f32, f32, bool, bool) {
    match street(p, road, r, facing) {
        Some((gap, y, decked)) => (y, depth + gap, true, decked),
        None => {
            let f = forward(facing);
            let (hx, hz) = ((r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5);
            let edge = [(r[0] + r[2]) * 0.5 + f[0] * hx, (r[1] + r[3]) * 0.5 + f[1] * hz];
            (p.land.ground.height_at(edge[0], edge[1]), depth, false, false)
        }
    }
}

/// The floor a building on `foundation` (its floor `floor` as fitted to `ground`, its footprint
/// and garden) takes with a dry front yard on `r` before it (`depth` deep, facing `facing`,
/// fronting road `road`): on a plinth (a pad, a terrace), as near the fitted floor as lies within
/// the yard's slope of its far end and no more than a sill over it, the ground levelled to it
/// lying between the lowest and the highest under it; on stilts, raised to a sill over the yard's
/// far end where that stands higher, its posts no longer than the grading lets them be. Over
/// water, as fitted, or on piles raised to the street it gives onto where that stands higher.
#[allow(clippy::too_many_arguments)]
fn floor_for(
    p: &Planner,
    foundation: Foundation,
    ground: [f32; 4],
    floor: f32,
    r: [f32; 4],
    facing: u8,
    depth: f32,
    road: u32,
) -> f32 {
    let (far, length, street, _) = yard_end(p, r, facing, depth, road);
    if p.ground_under(r).wet > 0.0 {
        // A deck on posts over the water meets a street that stands higher.
        return if street && foundation == Foundation::Piles { max(floor, far) } else { floor };
    }
    let g = p.ground_under(ground);
    match foundation {
        Foundation::Pad | Foundation::Terrace => {
            let fall = YARD_SLOPE * length;
            floor.clamp(far - fall, far + fall + SILL).clamp(g.low, max(g.high, g.low))
        }
        Foundation::Stilts => max(floor, min(far + SILL, g.low + p.recipe.grading.stilts)),
        Foundation::Piles => floor,
    }
}

/// Grade a front yard `r` (before a building facing `facing`) from `near` at the building to
/// `far` at `length` metres out (on past the yard's far edge to there, where nothing has graded
/// it already), blending back into the land beside it; `inset` metres in under the building too,
/// so the ground meets its plinth's or its deck's edge, not a sample of the land under it.
fn grade_ramp(p: &mut Planner, r: [f32; 4], facing: u8, length: f32, near: f32, far: f32, inset: f32) {
    for (i, j, height, w) in ramp(p, r, facing, length, near, far, inset) {
        p.grade_sample(i, j, height, w);
    }
}

/// The land samples a front yard's ramp grades ([`grade_ramp`]): each with the height it is
/// graded to and how firmly (1 across the yard's width, blending out beside it).
fn ramp(
    p: &Planner,
    r: [f32; 4],
    facing: u8,
    length: f32,
    near: f32,
    far: f32,
    inset: f32,
) -> Vec<(usize, usize, f32, f32)> {
    let f = forward(facing);
    let (cx, cz) = ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
    let (hx, hz) = ((r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5);
    let (reach, half) = if facing & 1 == 0 { (hz, hx) } else { (hx, hz) };
    // Its building's edge, along the way out.
    let start = [cx - f[0] * reach, cz - f[1] * reach];
    let blend = 0.8;
    let whole =
        grow(union(union(r, before(r, facing, max(length - 2.0 * reach, 0.0))), behind(r, facing, inset)), blend);
    let frame = p.land.frame();
    p.samples_in(whole)
        .filter_map(|(i, j)| {
            let [x, z] = frame.position(i, j);
            let (dx, dz) = (x - start[0], z - start[1]);
            let out = dx * f[0] + dz * f[1];
            let across = (dx * f[1] - dz * f[0]).abs();
            if !(-inset..=length).contains(&out) {
                return None;
            }
            let aside = max(across - half, 0.0);
            let w = if aside <= 0.0 { 1.0 } else { 1.0 - smoothstep(0.0, blend, aside) };
            Some((i, j, lerp(near, far, max(out, 0.0) / length), w))
        })
        .collect()
}

/// The way in across lot `plot`'s front yard, appended to its building (so its raised form has
/// it too): its steps down from the door (at its floor as built) onto the yard's ramp, or its
/// deck out over the water to the street, on posts where the ground lies below it.
fn way_across(p: &mut Planner, building: u32, plot: &Plot, way: &WayIn) {
    let frame = plot.frame;
    let (hw, hd) = (plot.width * 0.5, plot.depth * 0.5);
    let range = p.buildings[building as usize].pieces.clone();
    let material = |role: Role| {
        p.pieces[range.start as usize..range.end as usize].iter().find(|q| q.role == role).map(|q| q.material)
    };
    let posts = plot.foundation == Foundation::Stilts || plot.foundation == Foundation::Piles;
    let first = p.pieces[range.start as usize].material;
    let (deck_m, post_m) = (material(Role::Deck).unwrap_or(first), material(Role::Post).unwrap_or(first));
    let base = range.end - range.start;
    let mut pieces = Vec::new();
    let mut hooks = Vec::new();
    let piece = |hull: Hull, material: u16, role: Role, hidden: bool| crate::Piece {
        hull,
        material,
        trim: material,
        round: None,
        building,
        rests_on: Vec::new(),
        role,
        hidden,
        joined: false,
    };
    match way.ramp {
        None => {
            // A deck at the floor from the building's own (a quarter metre past its footprint)
            // to the street's edge, on posts no wider apart than 2.8 m; where the street lies
            // lower, steps down to it from the deck's end.
            let run = if way.drop > SILL { way.drop / STEPS_SLOPE } else { 0.0 };
            let end = hd + way.length - way.short;
            let (z0, z1) = (hd, end - run);
            if run > 0.0 {
                let (x0, x1) = (-STEPS_WIDTH * 0.5, STEPS_WIDTH * 0.5);
                let lowest = [x0, x1]
                    .iter()
                    .flat_map(|&x| [z1, end].map(|z| frame.point([x, 0.0, z])))
                    .map(|w| p.land.ground.height_at(w[0], w[2]))
                    .fold(f32::MAX, min)
                    - frame.origin[1];
                let rise = way.drop;
                let bottom = min(lowest, -rise) - 0.3;
                let len = (1.0 + STEPS_SLOPE * STEPS_SLOPE).sqrt();
                let cut = frame.plane([0.0, -rise, end], [0.0, 1.0 / len, STEPS_SLOPE / len]);
                if let Some(ramp) = Hull::cut(frame.aabb([x0, bottom, z1], [x1, 0.0, end]), &[cut]) {
                    let at = base + pieces.len() as u32;
                    pieces.push(piece(ramp, deck_m, Role::Floor, true));
                    hooks.push(Hook::new(forms::FrontSteps {
                        x: [x0, x1],
                        head: z1,
                        foot: end,
                        bottom,
                        rise,
                        material: deck_m,
                        ramp: at as u16,
                    }));
                }
            }
            let deck = Hull::boxed(frame.aabb([-hw, -0.3, z0], [hw, 0.0, z1]));
            let nx = forms::divide(plot.width, 2.8, forms::Rounding::Up).max(1);
            let nz = forms::divide(z1 - z0, 2.8, forms::Rounding::Up).max(1);
            for kz in 0..=nz {
                for kx in 0..=nx {
                    let x = lerp(-hw + 0.15, hw - 0.15, kx as f32 / nx as f32);
                    let z = lerp(z0 + 0.15, z1 - 0.15, kz as f32 / nz as f32);
                    let at = frame.point([x, 0.0, z]);
                    let ground = p.land.ground.height_at(at[0], at[2]) - frame.origin[1];
                    if ground > -0.4 {
                        continue;
                    }
                    let hull = Hull::boxed(frame.aabb([x - 0.14, ground - 0.3, z - 0.14], [x + 0.14, -0.3, z + 0.14]));
                    pieces.push(piece(hull, post_m, Role::Post, false));
                }
            }
            pieces.push(piece(deck, deck_m, Role::Deck, false));
        }
        Some(_) => {
            // From the edge of what the door opens onto (its plinth, or its deck a quarter metre
            // past its footprint), down at their slope until they meet the ground as graded,
            // across their whole width; none where it is within a sill of the floor there.
            let (x0, x1) = (-STEPS_WIDTH * 0.5, STEPS_WIDTH * 0.5);
            let head = hd + if posts { forms::GARDEN_DECK_GAP } else { 0.0 };
            let ground = |p: &Planner, z: f32| {
                [x0, 0.0, x1]
                    .map(|x| frame.point([x, 0.0, z]))
                    .iter()
                    .map(|w| p.land.ground.height_at(w[0], w[2]))
                    .fold(f32::MIN, max)
                    - frame.origin[1]
            };
            // None where the ground before the door keeps within a sill of the floor and falls
            // no faster than the yard may slope.
            if (0..=20).map(|k| k as f32 * 0.05).all(|s| ground(p, head + s) >= -SILL - YARD_SLOPE * s) {
                return;
            }
            let Some(run) = (1..=((way.length + 1.0) / 0.05) as usize)
                .map(|k| k as f32 * 0.05)
                .find(|&s| -STEPS_SLOPE * s <= ground(p, head + s))
            else {
                return;
            };
            let (foot, rise) = (head + run, run * STEPS_SLOPE);
            let lowest = [head, foot].iter().map(|&z| ground(p, z)).fold(f32::MAX, min);
            let bottom = min(lowest, -rise) - 0.3;
            let slope = STEPS_SLOPE;
            let len = (1.0 + slope * slope).sqrt();
            let cut = frame.plane([0.0, -rise, foot], [0.0, 1.0 / len, slope / len]);
            let Some(ramp) = Hull::cut(frame.aabb([x0, bottom, head], [x1, 0.0, foot]), &[cut]) else { return };
            let m = if posts { deck_m } else { first };
            pieces.push(piece(ramp, m, Role::Floor, true));
            hooks.push(Hook::new(forms::FrontSteps {
                x: [x0, x1],
                head,
                foot,
                bottom,
                rise,
                material: m,
                ramp: base as u16,
            }));
        }
    }
    if !pieces.is_empty() {
        p.append(building, pieces, hooks);
    }
}

pub(crate) fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3])]
}

/// Whether a garden of an archetype `a` may be kept on `r`: free ground (water too, for one that
/// may stand on piles), on no lot or other garden, nothing built in it to a body's height and no
/// other door opening into it. Neighbouring gardens and lots may touch it.
fn garden_free(p: &Planner, a: &Archetype, r: [f32; 4]) -> bool {
    let inside = grow(r, -(p.land.frame().cell * 0.5 + SLIVER));
    if inside[2] <= inside[0] || inside[3] <= inside[1] {
        return false;
    }
    let ground = p.ground_under(r);
    let volume = Aabb { min: Vec3::new(r[0], ground.low + 0.2, r[1]), max: Vec3::new(r[2], ground.high + 2.6, r[3]) };
    p.rect_free(inside, &[], a.foundations.contains(&Foundation::Piles))
        && p.lots.iter().all(|l| {
            !forms::rects_overlap(l.footprint, r, SLIVER)
                && l.garden.is_none_or(|g| !forms::rects_overlap(g, r, SLIVER))
                && l.front.is_none_or(|f| !forms::rects_overlap(f, r, SLIVER))
        })
        && !p.hits_built(&volume)
        && !p.in_doorway(&volume, u32::MAX)
}

/// How deep the garden an archetype keeps behind it is (0: none).
fn garden_depth(a: &Archetype) -> f32 {
    a.garden.as_ref().map_or(0.0, |g| g.depth)
}

/// How deep the front yard an archetype keeps before it is (0: none).
fn front_depth(a: &Archetype) -> f32 {
    a.front.as_ref().map_or(0.0, |f| f.depth)
}

/// Where a body walks out of the front door of a building on `footprint` facing `facing` with
/// its floor at about `floor`: what nothing may stand in.
fn approach(footprint: [f32; 4], facing: u8, floor: f32) -> Aabb {
    let f = forward(facing);
    let (cx, cz) = ((footprint[0] + footprint[2]) * 0.5, (footprint[1] + footprint[3]) * 0.5);
    let reach = if facing & 1 == 0 { (footprint[3] - footprint[1]) * 0.5 } else { (footprint[2] - footprint[0]) * 0.5 };
    let (half, out) = (1.6, 3.0);
    let (a, b) = (
        [cx + f[0] * reach - f[1] * half, cz + f[1] * reach + f[0] * half],
        [cx + f[0] * (reach + out) + f[1] * half, cz + f[1] * (reach + out) - f[0] * half],
    );
    Aabb {
        min: Vec3::new(min(a[0], b[0]), floor + 0.1, min(a[1], b[1])),
        max: Vec3::new(max(a[0], b[0]), floor + 3.4, max(a[1], b[1])),
    }
}

/// Stone walls along a terrace's edges where the land falls away below it or rises above it,
/// appended to its building; none along its front where it keeps a front `yard`.
fn retaining_walls(p: &mut Planner, building: u32, footprint: [f32; 4], floor: f32, a: &Archetype, yard: bool) {
    // The plinth's material: the building's first piece.
    let first_piece = p.buildings[building as usize].pieces.start as usize;
    let base = p
        .pieces
        .get(first_piece)
        .map_or_else(|| p.recipe.material(a.materials.base.pick(0)).expect("validated") as u16, |piece| piece.material);
    let [x0, z0, x1, z1] = grow(footprint, 0.6);
    // Each side: (outside sample line, the wall's box across the 1 m transition band).
    let sides = [
        ([x0, z0 - 1.0, x1, z0 - 1.0], [x0 - 0.3, z0 - 1.0, x1 + 0.3, z0]),
        ([x0, z1 + 1.0, x1, z1 + 1.0], [x0 - 0.3, z1, x1 + 0.3, z1 + 1.0]),
        ([x0 - 1.0, z0, x0 - 1.0, z1], [x0 - 1.0, z0, x0, z1]),
        ([x1 + 1.0, z0, x1 + 1.0, z1], [x1, z0, x1 + 1.0, z1]),
    ];
    // The side the building's door is on: a wall holding back the ground above the floor
    // leaves a way out of the door through it.
    let facing = p.buildings[building as usize].facing;
    let front = match facing & 3 {
        0 => 1,
        1 => 3,
        2 => 0,
        _ => 2,
    };
    let (cx, cz) = ((footprint[0] + footprint[2]) * 0.5, (footprint[1] + footprint[3]) * 0.5);
    let mut added = Vec::new();
    for (side, (line, band)) in sides.into_iter().enumerate() {
        // A front yard holds the ground before its door itself, graded to its floor.
        if yard && side == front {
            continue;
        }
        let g = p.ground_under(line);
        let (lo, hi) = if g.mean < floor - 0.4 {
            (g.low - 0.3, floor)
        } else if g.mean > floor + 0.4 {
            (floor - 0.3, g.high + 0.1)
        } else {
            continue;
        };
        let mut parts = vec![band];
        if side == front && hi > floor {
            parts = if side < 2 {
                vec![[band[0], band[1], cx - 1.2, band[3]], [cx + 1.2, band[1], band[2], band[3]]]
            } else {
                vec![[band[0], band[1], band[2], cz - 1.2], [band[0], cz + 1.2, band[2], band[3]]]
            };
        }
        for r in parts {
            let bounds = Aabb { min: Vec3::new(r[0], lo, r[1]), max: Vec3::new(r[2], hi, r[3]) };
            // Where a neighbour stands in the way, it holds the ground itself.
            if r[2] - r[0] < 0.2
                || r[3] - r[1] < 0.2
                || p.in_doorway(&bounds, building)
                || p.hits_other(&bounds, building)
            {
                continue;
            }
            added.push(crate::Piece {
                hull: crate::Hull::boxed(bounds),
                material: base,
                trim: base,
                round: None,
                building,
                rests_on: Vec::new(),
                role: Role::Retaining,
                hidden: false,
                joined: false,
            });
        }
    }
    if !added.is_empty() {
        p.append(building, added, Vec::new());
    }
}

/// An archetype's size, drawn from its ranges.
fn size(a: &Archetype, rng: &mut Random) -> (f32, f32) {
    let half_metres = |r: [f32; 2], t: f32| (lerp(r[0], r[1], t) * 2.0).floor() * 0.5;
    (max(half_metres(a.width, rng.next_f32()), a.width[0]), max(half_metres(a.depth, rng.next_f32()), a.depth[0]))
}

// ---- landmarks -----------------------------------------------------------------------------------

/// A spot's building's width and depth: as it says, else its archetype's largest.
fn spot_size(a: &Archetype, spot: &Spot) -> (f32, f32) {
    let [w, d] = spot.size.unwrap_or([a.width[1], a.depth[1]]);
    (w, d)
}

/// Hold the ground of everything placed by hand before any road is searched: landmarks' spots
/// (as their buildings will claim it) and furnishings' (as far as the style says each item
/// reaches, [`crate::Style::reach`]).
pub fn hold_spots(p: &mut Planner) {
    for landmark in p.recipe.landmarks.clone() {
        let a = p.recipe.archetypes[p.recipe.archetype(&landmark.archetype).expect("validated")].clone();
        for spot in &landmark.spots {
            let (w, d) = spot_size(&a, spot);
            for r in held(p, &a, rect(spot.at[0], spot.at[1], w, d, spot.facing), w, d, spot.facing, MARGIN) {
                p.claim_rect(r, Claim::Building);
            }
        }
    }
    for spec in p.recipe.furnish.clone() {
        let r = p.style.reach(&spec.item) + 0.2;
        for spot in &spec.spots {
            let [x, z] = spot.at;
            p.claim_rect([x - r, z - r, x + r, z + r], Claim::Building);
        }
    }
}

/// A run of the plaza's frame ([`crate::recipe::Frame`]): the ground held along one side of the
/// plaza from a corner to its mouth, its buildings facing the plaza.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FrameRun {
    /// The ground held, world `[min x, min z, max x, max z]` (its margin included).
    pub rect: [f32; 4],
    /// The way its buildings face (towards the plaza).
    pub facing: u8,
    /// Where it starts along the side (at the plaza's corner) and which way it runs (towards the
    /// mouth): a world coordinate along its lateral axis (x for a side facing ±z, z otherwise),
    /// and -1 or 1.
    pub from: f32,
    pub sign: f32,
    /// How long it is, metres.
    pub length: f32,
    /// How far from the plaza's middle its buildings' fronts stand (along the facing's axis).
    pub front: f32,
}

/// Hold the ground the plaza's frame is built on ([`crate::recipe::Frame`]), before any road is
/// searched: along every side but the head's, from each corner to the side's mouth, as deep as
/// its deepest archetype, so the roads leaving the plaza go out through its mouths.
pub fn hold_frame(p: &mut Planner) {
    let Some(spec) = p.recipe.core.frame.clone() else { return };
    let plaza = p.plaza();
    let Some(mouth) = plaza.mouth else { return };
    let depth = spec
        .archetypes
        .keys()
        .map(|n| p.recipe.archetypes[p.recipe.archetype(n).expect("validated")].depth[1])
        .fold(0.0, max);
    let [cx, cz] = plaza.centre;
    let h = plaza.half;
    for side in plaza.mouths() {
        let f = forward(side);
        let facing = (side + 2) & 3;
        // Along the side (lateral) from each corner (`-h`, `h`) to the mouth's edge.
        for corner in [-1.0f32, 1.0] {
            let (from, to) = (corner * h, corner * mouth * 0.5);
            let (near, far) = (h + spec.setback, h + spec.setback + depth);
            let (l0, l1) = (min(from, to), max(from, to));
            // World rect: x and z of the along (outward) and lateral axes.
            let rect = if f[0] != 0.0 {
                let (a0, a1) = if f[0] > 0.0 { (cx + near, cx + far) } else { (cx - far, cx - near) };
                [a0, cz + l0, a1, cz + l1]
            } else {
                let (a0, a1) = if f[1] > 0.0 { (cz + near, cz + far) } else { (cz - far, cz - near) };
                [cx + l0, a0, cx + l1, a1]
            };
            let rect = grow(rect, MARGIN);
            p.claim_rect(rect, Claim::Building);
            let lateral = if f[0] != 0.0 { cz } else { cx };
            p.frame.push(FrameRun { rect, facing, from: lateral + from, sign: -corner, length: l1 - l0, front: near });
        }
    }
}

/// The buildings framing the plaza ([`crate::recipe::Frame`]) on the ground held for them: along
/// each run from its corner, one beside the other `gap` apart, each of an archetype drawn from the
/// frame's weights (no wider than the run has left), facing the plaza, where it fits the ground.
pub fn frame(p: &mut Planner) {
    let Some(spec) = p.recipe.core.frame.clone() else { return };
    let runs = std::mem::take(&mut p.frame);
    let weights: Vec<(usize, f32)> =
        spec.archetypes.iter().map(|(n, w)| (p.recipe.archetype(n).expect("validated"), *w)).collect();
    let total: f32 = weights.iter().map(|w| w.1).sum();
    let [cx, cz] = p.plaza().centre;
    for (k, run) in runs.iter().enumerate() {
        // Its ground is the frame's again: kept, as round the core's landmarks.
        let held: Vec<(usize, usize)> = p.samples_in(run.rect).collect();
        for (i, j) in held {
            if p.claim.get(i, j) == Claim::Building as u8 {
                p.claim.set(i, j, Claim::Keep as u8);
            }
        }
        let mut rng = Random::seeded(p.stream("frame", k as u64));
        let f = forward((run.facing + 2) & 3);
        let mut along = 0.0f32;
        let mut tries = 0;
        while along < run.length - 1.0 && tries < 12 {
            tries += 1;
            let left = run.length - along;
            let mut roll = rng.next_f32() * total;
            let archetype = weights.iter().find(|(_, w)| {
                let hit = roll < *w;
                roll -= w;
                hit
            });
            let archetype = archetype.unwrap_or(&weights[weights.len() - 1]).0;
            let a = p.recipe.archetypes[archetype].clone();
            let (w, d) = size(&a, &mut rng);
            let w = min(w, left);
            if w < a.width[0] {
                // Room for none of this one: the narrowest of the frame's, or the run is done.
                let narrowest = weights.iter().map(|&(i, _)| p.recipe.archetypes[i].width[0]).fold(f32::MAX, min);
                if left < narrowest {
                    break;
                }
                continue;
            }
            let (l0, l1) = if run.sign > 0.0 {
                (run.from + along, run.from + along + w)
            } else {
                (run.from - along - w, run.from - along)
            };
            let fp = if f[0] != 0.0 {
                let (a0, a1) = if f[0] > 0.0 {
                    (cx + run.front, cx + run.front + d)
                } else {
                    (cx - run.front - d, cx - run.front)
                };
                [a0, l0, a1, l1]
            } else {
                let (a0, a1) = if f[1] > 0.0 {
                    (cz + run.front, cz + run.front + d)
                } else {
                    (cz - run.front - d, cz - run.front)
                };
                [l0, a0, l1, a1]
            };
            let placed = p.rect_free(grow(fp, CLEAR), &[Claim::Keep], false)
                && settle(p, archetype, fp, w, d, run.facing, u8::MAX, u32::MAX, 1.0, Stand::Fitted, 0.0, &mut rng)
                    .is_some();
            along += if placed { w + spec.gap } else { 1.0 };
        }
    }
}

/// The landmarks: at the core, across the exit roads, on the sites claimed for them, and where
/// their spots say.
pub fn landmarks(p: &mut Planner) {
    for (l_index, landmark) in p.recipe.landmarks.clone().iter().enumerate() {
        let archetype = p.recipe.archetype(&landmark.archetype).expect("validated");
        let a = p.recipe.archetypes[archetype].clone();
        let mut rng = Random::seeded(p.stream("landmark", l_index as u64));
        match landmark.at {
            Place::Core => {
                let sites: Vec<(usize, [f32; 2], u8)> =
                    p.landmark_sites.iter().filter(|s| s.0 == l_index).copied().collect();
                let (w, d) = (a.width[1], a.depth[1]);
                for (_, [x, z], facing) in sites {
                    let fp = rect(x, z, w, d, facing);
                    let claimed: Vec<(usize, usize)> = p.samples_in(grow(fp, 1.5)).collect();
                    for (i, j) in claimed {
                        if p.claim.get(i, j) == Claim::Building as u8 {
                            p.claim.set(i, j, Claim::Keep as u8);
                        }
                    }
                    settle(p, archetype, fp, w, d, facing, u8::MAX, u32::MAX, 1.0, Stand::Fitted, MARGIN, &mut rng);
                }
            }
            Place::Gates if p.boundary.is_some() => {
                // Where the town's edge has its gates: across each road through it.
                let gates = p.boundary.as_ref().map_or_else(Vec::new, |b| b.gates.clone());
                for g in gates {
                    gate_at(p, archetype, g.road as usize, [g.at[0], g.at[2]], &mut rng);
                }
            }
            Place::Gates => {
                for r in 0..p.roads.len() {
                    let ends_at_exit = p.roads[r].points.last().is_some_and(|e| {
                        p.exits.iter().any(|x| (x[0] - e[0]).abs() < 1.5 && (x[2] - e[2]).abs() < 1.5)
                    });
                    if ends_at_exit {
                        gate_on(p, archetype, r, landmark.distance, &mut rng);
                    }
                }
            }
            Place::Hilltop | Place::Lookout => {
                let sites: Vec<(usize, [f32; 2], u8)> =
                    p.landmark_sites.iter().filter(|s| s.0 == l_index).copied().collect();
                for (_, [x, z], facing) in sites {
                    let (w, d) = size(&a, &mut rng);
                    let fp = rect(x, z, w, d, facing);
                    // Its site was claimed whole: free it for the building.
                    let claimed: Vec<(usize, usize)> = p.samples_in(grow(fp, 1.5)).collect();
                    for (i, j) in claimed {
                        if p.claim.get(i, j) == Claim::Building as u8 {
                            p.claim.set(i, j, Claim::Free as u8);
                        }
                    }
                    settle(p, archetype, fp, w, d, facing, u8::MAX, u32::MAX, 1.0, Stand::Fitted, MARGIN, &mut rng);
                }
            }
            Place::Spot => {
                for spot in &landmark.spots {
                    let (w, d) = spot_size(&a, spot);
                    let fp = rect(spot.at[0], spot.at[1], w, d, spot.facing);
                    let stand = match spot.floor {
                        Some(y) => Stand::Floor(y),
                        None if spot.loose => Stand::Loose,
                        None => Stand::Hand,
                    };
                    settle(p, archetype, fp, w, d, spot.facing, u8::MAX, u32::MAX, 1.0, stand, MARGIN, &mut rng);
                }
            }
        }
    }
}

/// A gate across road `r` where it leaves the town: the most nearly axis-aligned stretch of
/// ground within `distance` of the core.
fn gate_on(p: &mut Planner, archetype: usize, r: usize, distance: [f32; 2], rng: &mut Random) {
    let road = p.roads[r].clone();
    let mut best: Option<(u32, usize)> = None;
    let [bx0, bz0, bx1, bz1] = p.land.frame().bounds();
    for (k, w) in road.points.windows(2).enumerate() {
        // On the ground, with room past it before the map's border for the way out.
        let [x, _, z] = w[0];
        let border = min(min(x - bx0, bx1 - x), min(z - bz0, bz1 - z));
        if road.ways[k] != Way::Ground || border < GATE_ROOM {
            continue;
        }
        let (dx, dz) = (w[0][0] - p.core[0], w[0][2] - p.core[2]);
        if !within((dx * dx + dz * dz).sqrt(), distance) {
            continue;
        }
        let (tx, tz) = (w[1][0] - w[0][0], w[1][2] - w[0][2]);
        let len = max((tx * tx + tz * tz).sqrt(), 1e-4);
        let straightness = max(tx.abs(), tz.abs()) / len;
        let key = order_key(-straightness);
        if best.is_none_or(|(b, i)| (key, k) < (b, i)) {
            best = Some((key, k));
        }
    }
    let Some((_, k)) = best else { return };
    build_gate(p, archetype, r, k, rng);
}

/// A gate across road `r` where it crosses the town's edge at `at`: on the stretch of its way
/// nearest there that is not a bridge (on the ground or its stairs), square to it (the crossing
/// was laid square: `crate::structure`).
fn gate_at(p: &mut Planner, archetype: usize, r: usize, at: [f32; 2], rng: &mut Random) {
    let road = &p.roads[r];
    let mut near: Vec<(u32, usize)> = Vec::new();
    for (k, w) in road.points.windows(2).enumerate() {
        if road.ways[k] == Way::Bridge {
            continue;
        }
        let (dx, dz) = (w[0][0] - at[0], w[0][2] - at[1]);
        let d = (dx * dx + dz * dz).sqrt();
        if d <= GATE_SLIDE {
            near.push((order_key(d), k));
        }
    }
    near.sort_unstable();
    // The nearest stretch whose gate stands on dry ground (an edge often runs along a shore).
    if let Some(&(_, k)) = near.iter().find(|&&(_, k)| gate_plot(p, archetype, r, k).is_some()) {
        build_gate(p, archetype, r, k, rng);
    }
}

/// Where a gate of archetype `archetype` across road `r` at its point `k` would stand: its
/// facing, width, depth and footprint, if on dry ground.
fn gate_plot(p: &Planner, archetype: usize, r: usize, k: usize) -> Option<(u8, f32, f32, [f32; 4])> {
    let road = &p.roads[r];
    let (a0, a1) = (road.points[k], road.points[k + 1]);
    let facing = facing_towards([a1[0] - a0[0], a1[2] - a0[2]]);
    let width = road.width + 2.0 * 1.1 + 1.0;
    let depth = p.recipe.archetypes[archetype].depth[0];
    let fp = rect(a0[0], a0[2], width, depth, facing);
    (p.ground_under(fp).wet <= 0.0).then_some((facing, width, depth, fp))
}

/// How far from the map's border a gate on a road out of a town without an edge stands at
/// least, metres: room past it for the way out and what stands along it.
const GATE_ROOM: f32 = 20.0;

/// How far along its road from where it crosses the town's edge a gate may stand, metres (where
/// the crossing itself is on stairs or a bridge).
const GATE_SLIDE: f32 = 6.0;

/// A gate of archetype `archetype` across road `r` at its point `k`, facing along it.
fn build_gate(p: &mut Planner, archetype: usize, r: usize, k: usize, rng: &mut Random) {
    let Some((facing, width, depth, fp)) = gate_plot(p, archetype, r, k) else { return };
    let a0 = p.roads[r].points[k];
    let lot = p.lots.len() as u32;
    let frame = Frame { origin: a0, facing };
    let plot = Plot {
        archetype,
        lot,
        width,
        depth,
        frame,
        foundation: Foundation::Pad,
        base: p.ground_under(fp).low,
        height: 1.0,
        raise: 0,
    };
    if let Some(building) = forms::build(p, &plot, rng) {
        // The pillars stand beside the road: claim them, not the way.
        let [hx, hz] = world_half(width, depth, facing);
        let side = if facing & 1 == 0 { [hx, 0.0] } else { [0.0, hz] };
        for s in [-1.0f32, 1.0] {
            let (x, z) = (a0[0] + side[0] * s * 0.9, a0[2] + side[1] * s * 0.9);
            p.claim_rect([x - 1.0, z - 1.0, x + 1.0, z + 1.0], Claim::Building);
        }
        let wealth = p.wealth_at(a0[0], a0[2]);
        p.lots.push(Lot {
            footprint: fp,
            facing,
            district: u8::MAX,
            foundation: Foundation::Pad,
            floor: a0[1],
            base: a0[1],
            road: r as u32,
            building,
            wealth,
            garden: None,
            front: None,
        });
    }
}

// ---- frontage ----------------------------------------------------------------------------------------

/// Which district a lot at `(x, z)` fronting a road of kind `kind` is in, if any.
pub(crate) fn district_at(p: &Planner, x: f32, z: f32, kind: u16) -> Option<usize> {
    let centrality = p.centrality_at(x, z);
    if centrality > p.recipe.extent {
        return None;
    }
    let (i, j) = p.land.frame().nearest(x, z);
    let slope = p.land.slope.get(i, j);
    let shore = p.land.hydrology.shore.get(i, j);
    let height = p.land.ground.heights.get(i, j) - p.core[1];
    let kind_name = &p.recipe.roads[kind as usize].name;
    p.recipe.districts.iter().position(|d| {
        d.distance.is_none_or(|r| within(centrality, r))
            && (d.roads.is_empty() || d.roads.iter().any(|r| r == kind_name))
            && d.slope.is_none_or(|r| within(slope, r))
            && d.shore.is_none_or(|r| within(shore, r))
            && d.height.is_none_or(|r| within(height, r))
            && p.on_side_at(d.side, x, z)
            && d.near.as_ref().is_none_or(|n| {
                let resource = p.recipe.resource(&n.resource).expect("validated") as u16;
                p.sites.iter().any(|s| {
                    s.resource == resource && (s.x - x) * (s.x - x) + (s.z - z) * (s.z - z) <= n.within * n.within
                })
            })
    })
}

/// Pick an archetype from a district's weights.
fn pick(p: &Planner, district: usize, rng: &mut Random) -> Option<usize> {
    let d = &p.recipe.districts[district];
    let total: f32 = d.archetypes.values().sum();
    if total <= 0.0 {
        return None;
    }
    let mut roll = rng.next_f32() * total;
    for (name, w) in &d.archetypes {
        if roll < *w {
            return p.recipe.archetype(name);
        }
        roll -= w;
    }
    d.archetypes.keys().last().and_then(|n| p.recipe.archetype(n))
}

/// Metres within which a building of the same archetype makes a lot draw its archetype again.
const ALIKE: f32 = 18.0;

/// Whether a building of archetype `archetype` stands within [`ALIKE`] of `at`.
fn alike_near(p: &Planner, archetype: usize, at: [f32; 2]) -> bool {
    p.lots.iter().any(|l| {
        let b = &p.buildings[l.building as usize];
        let (dx, dz) = (b.origin[0] - at[0], b.origin[2] - at[1]);
        b.what == What::Archetype(archetype as u16) && dx * dx + dz * dz <= ALIKE * ALIKE
    })
}

/// Where a row's next building begins beside lot `last`, if that one stands in the same row
/// (the same district, facing the same way): `(axis, edge, sign)`, the lateral axis (0 x, 1 z),
/// the coordinate past its eaves by `gap` and which way along it the road runs (`t`).
fn row_edge(p: &Planner, last: u32, facing: u8, district: usize, t: [f32; 2], gap: f32) -> Option<(usize, f32, f32)> {
    let lot = &p.lots[last as usize];
    if lot.facing != facing || lot.district != district as u8 {
        return None;
    }
    let b = &p.buildings[lot.building as usize];
    let axis = if facing & 1 == 0 { 0 } else { 1 };
    let sign = if t[axis] >= 0.0 { 1.0 } else { -1.0 };
    let (lo, hi) = if axis == 0 { (b.bounds.min.x, b.bounds.max.x) } else { (b.bounds.min.z, b.bounds.max.z) };
    Some((axis, if sign > 0.0 { hi + gap } else { lo - gap }, sign))
}

/// A party wall closing the gap between the walls of two neighbours of a row, lots `a` and `b`
/// (`b` the last built), along their lateral axis (0 x, 1 z): a block over the depth they share,
/// as high as stays clear of their eaves; part of `b`'s building.
fn party_wall(p: &mut Planner, a: u32, b: u32, lateral: usize) {
    let (fa, fb) = (p.lots[a as usize].footprint, p.lots[b as usize].footprint);
    let (u0, u1, v0, v1) = if lateral == 0 { (0, 2, 1, 3) } else { (1, 3, 0, 2) };
    let (left, right) = if fa[u0] < fb[u0] { (fa, fb) } else { (fb, fa) };
    let (gap0, gap1) = (left[u1], right[u0]);
    let (d0, d1) = (max(fa[v0], fb[v0]), min(fa[v1], fb[v1]));
    if gap1 - gap0 < 0.05 || d1 - d0 < 1.0 {
        return;
    }
    let rect = if lateral == 0 { [gap0, d0, gap1, d1] } else { [d0, gap0, d1, gap1] };
    let building = p.lots[b as usize].building;
    let floor = max(p.lots[a as usize].floor, p.lots[b as usize].floor);
    let low = p.ground_under(rect).low - 0.3;
    let pieces = p.buildings[building as usize].pieces.clone();
    let material = p.pieces[pieces.start as usize..pieces.end as usize]
        .iter()
        .find(|q| q.role == Role::Wall)
        .or(p.pieces.get(pieces.start as usize))
        .map(|q| q.material);
    let Some(material) = material else { return };
    for rise in [2.6f32, 1.8, 1.2] {
        let bounds = Aabb { min: Vec3::new(rect[0], low, rect[1]), max: Vec3::new(rect[2], floor + rise, rect[3]) };
        let hull = crate::Hull::boxed(bounds);
        if p.hull_hits_built(&hull) || p.in_doorway(&bounds, u32::MAX) {
            continue;
        }
        let piece = crate::Piece {
            hull,
            material,
            trim: material,
            round: None,
            building,
            rests_on: Vec::new(),
            role: Role::Enclosure,
            hidden: false,
            joined: false,
        };
        crate::enclosure::append(p, building, vec![piece], Vec::new());
        return;
    }
}

/// A landing from the door of the building on lot `lot` (on piles, the last built) out to the
/// pier it fronts, `reach` metres before it: a deck at its floor, part of its building.
fn landing(p: &mut Planner, lot: u32, reach: f32) {
    if reach <= 0.05 {
        return;
    }
    let l = p.lots[lot as usize];
    let f = forward(l.facing);
    let (cx, cz) = ((l.footprint[0] + l.footprint[2]) * 0.5, (l.footprint[1] + l.footprint[3]) * 0.5);
    let front = if l.facing & 1 == 0 {
        (l.footprint[3] - l.footprint[1]) * 0.5
    } else {
        (l.footprint[2] - l.footprint[0]) * 0.5
    };
    let (half, out) = (1.4, front + reach);
    let a = [cx + f[0] * front - f[1] * half, cz + f[1] * front + f[0] * half];
    let b = [cx + f[0] * out + f[1] * half, cz + f[1] * out - f[0] * half];
    let bounds = Aabb {
        min: Vec3::new(min(a[0], b[0]), l.floor - 0.3, min(a[1], b[1])),
        max: Vec3::new(max(a[0], b[0]), l.floor, max(a[1], b[1])),
    };
    let hull = crate::Hull::boxed(bounds);
    if p.hull_hits_built(&hull) {
        return;
    }
    let pieces = p.buildings[l.building as usize].pieces.clone();
    let material = p.pieces[pieces.start as usize..pieces.end as usize]
        .iter()
        .find(|q| q.role == Role::Deck)
        .or(p.pieces.get(pieces.start as usize))
        .map_or(0, |q| q.material);
    let piece = crate::Piece {
        hull,
        material,
        trim: material,
        round: None,
        building: l.building,
        rests_on: Vec::new(),
        role: Role::Deck,
        hidden: false,
        joined: false,
    };
    crate::enclosure::append(p, l.building, vec![piece], Vec::new());
}

/// The court of a courtyard block whose main building stands on `fp` facing `facing`: before
/// its front, as wide as it (along `lateral`, 0 x or 1 z) and `depth` deep.
fn court_of(fp: [f32; 4], facing: u8, depth: f32, lateral: usize) -> [f32; 4] {
    let f = forward(facing);
    let d = max(depth - 0.05, 0.5);
    match (lateral, f[0] + f[1] > 0.0) {
        (0, true) => [fp[0], fp[3], fp[2], fp[3] + d],
        (0, false) => [fp[0], fp[1] - d, fp[2], fp[1]],
        (_, true) => [fp[2], fp[1], fp[2] + d, fp[3]],
        (_, false) => [fp[0] - d, fp[1], fp[0], fp[3]],
    }
}

/// A courtyard block's wings: either side of `court`, a building of the district facing into
/// it, as deep along the court as leaves room for the court's front and the main building's
/// margin: `(side, archetype, footprint, width, depth, facing)` for each that fits now.
type Wing = (f32, usize, [f32; 4], f32, f32, u8);
fn wings_of(
    p: &Planner,
    district: usize,
    court: [f32; 4],
    facing: u8,
    lateral: usize,
    thickness: f32,
    rng: &mut Random,
) -> Vec<Wing> {
    let f = forward(facing);
    let mut out = Vec::new();
    // Along the court (away from the main building): from past its margin to short of the front.
    let (c0, c1) = if lateral == 0 { (court[1], court[3]) } else { (court[0], court[2]) };
    let toward = f[0] + f[1] > 0.0;
    let (start, end) = if toward {
        (c0 + MARGIN + CLEAR + 0.1, c1 - thickness - 0.4)
    } else {
        (c0 + thickness + 0.4, c1 - MARGIN - CLEAR - 0.1)
    };
    let room = end - start;
    for side in [-1.0f32, 1.0] {
        let Some(archetype) = pick(p, district, rng) else { continue };
        let a = &p.recipe.archetypes[archetype];
        let (w, d) = size(a, rng);
        let w = min(w, room);
        if w < a.width[0] {
            continue;
        }
        // Its front faces into the court: across the lateral axis, towards the court's middle.
        let wing_facing = if lateral == 0 {
            if side > 0.0 { 3 } else { 1 }
        } else if side > 0.0 {
            2
        } else {
            0
        };
        let (l0, l1) = if lateral == 0 { (court[0], court[2]) } else { (court[1], court[3]) };
        let (a0, a1) = if side > 0.0 { (l1 + 0.05, l1 + 0.05 + d) } else { (l0 - 0.05 - d, l0 - 0.05) };
        let (b0, b1) = if toward { (start, start + w) } else { (end - w, end) };
        let fp = if lateral == 0 { [a0, b0, a1, b1] } else { [b0, a0, b1, a1] };
        if p.rect_free(grow(fp, CLEAR), &[], false) {
            out.push((side, archetype, fp, w, d, wing_facing));
        }
    }
    out
}

/// Finish a courtyard block whose main building (on lot `lot`, `building`) was just built: the
/// court's front closed by the district's enclosure, a gate before the main door, its open sides
/// walled back to the main building; the court a yard; the wings built. Returns the block's
/// width along the road.
#[allow(clippy::too_many_arguments)]
fn courtyard(
    p: &mut Planner,
    district: usize,
    lot: u32,
    building: u32,
    court: [f32; 4],
    wings: &[Wing],
    facing: u8,
    lateral: usize,
    rng: &mut Random,
) -> f32 {
    let spec = p.recipe.districts[district].enclosure.clone().expect("validated: a courtyard has an enclosure");
    let f = forward(facing);
    let toward = f[0] + f[1] > 0.0;
    let t = spec.thickness;
    let (l0, l1) = if lateral == 0 { (court[0], court[2]) } else { (court[1], court[3]) };
    let (c0, c1) = if lateral == 0 { (court[1], court[3]) } else { (court[0], court[2]) };
    let wide = |side: f32| wings.iter().find(|w| w.0 == side).map_or(0.0, |w| w.4 + 0.05);
    let (w0, w1) = (l0 - wide(-1.0), l1 + wide(1.0));
    // The front line, just inside the court, and the main building's front.
    let (front, back) = if toward { (c1 - t * 0.5, c0 + 0.1) } else { (c0 + t * 0.5, c1 - 0.1) };
    let mid = (l0 + l1) * 0.5;
    let g = spec.gate * 0.5;
    let at = |u: f32, v: f32| if lateral == 0 { [u, v] } else { [v, u] };
    let mut lines = vec![(at(w0, front), at(mid - g, front)), (at(mid + g, front), at(w1, front))];
    for side in [-1.0f32, 1.0] {
        if wide(side) == 0.0 {
            let u = if side > 0.0 { l1 - t * 0.5 } else { l0 + t * 0.5 };
            lines.push((at(u, front), at(u, back)));
        }
    }
    let first = (p.buildings[building as usize].pieces.end - p.buildings[building as usize].pieces.start) as u16;
    let (mut pieces, mut hooks) = (Vec::new(), Vec::new());
    for (a, c) in lines {
        let n = first + pieces.len() as u16;
        let fits = |h: &crate::Hull| {
            crate::enclosure::clear(p, h) && !pieces.iter().any(|q: &crate::Piece| q.hull.bounds.overlaps(&h.bounds))
        };
        let (more, more_hooks) = crate::enclosure::barrier(p, &spec, a, c, building, n, &fits);
        pieces.extend(more);
        hooks.extend(more_hooks);
    }
    crate::enclosure::append(p, building, pieces, hooks);
    // The court: a yard.
    let yard = p.zone(&p.recipe.paint.yard);
    let samples: Vec<(usize, usize)> = p.samples_in(court).collect();
    for (i, j) in samples {
        p.paint_sample(i, j, yard);
    }
    p.claim_rect(court, Claim::Yard);
    let (road, height) = (p.lots[lot as usize].road, 0.6);
    for &(_, archetype, fp, w, d, wing_facing) in wings {
        if p.rect_free(grow(fp, CLEAR), &[Claim::Yard], false) {
            settle(p, archetype, fp, w, d, wing_facing, district as u8, road, height, Stand::Fitted, MARGIN, rng);
        }
    }
    w1 - w0
}

/// Lots along both sides of every road, the most important roads first: walk the frontage, and
/// where the district builds, put an archetype facing the road with a foundation the ground
/// allows.
pub fn frontage(p: &mut Planner) {
    let mut order: Vec<(u16, usize)> = p.roads.iter().enumerate().map(|(i, r)| (r.kind, i)).collect();
    order.sort_unstable();
    for (_, r) in order {
        let road = p.roads[r].clone();
        let half = road.width * 0.5;
        // Arc length at each point.
        let mut arc = vec![0.0f32];
        for w in road.points.windows(2) {
            let last = *arc.last().expect("one");
            arc.push(last + crate::horizontal_distance(w[0], w[1]));
        }
        let total = *arc.last().expect("one");
        // Where it turns sharply (a squared street's corner): no group of frontage begins within
        // a road's half width and a little past it, so what closes their plots to the street
        // starts along it, not round the turn.
        let corners: Vec<f32> = (1..road.points.len().saturating_sub(1))
            .filter(|&k| {
                let (a, c) = (
                    road.points[k.saturating_sub(CORNER_SPAN)],
                    road.points[(k + CORNER_SPAN).min(road.points.len() - 1)],
                );
                let b = road.points[k];
                let (u, v) = ([b[0] - a[0], b[2] - a[2]], [c[0] - b[0], c[2] - b[2]]);
                let (lu, lv) = ((u[0] * u[0] + u[1] * u[1]).sqrt(), (v[0] * v[0] + v[1] * v[1]).sqrt());
                lu > 1e-3 && lv > 1e-3 && (u[0] * v[0] + u[1] * v[1]) / (lu * lv) < SHARP
            })
            .map(|k| arc[k])
            .collect();
        let off_corners = |from: f32, to: f32| {
            let margin = half + 2.0;
            !corners.iter().any(|&c| c >= from - margin && c <= to + margin)
        };
        for (side_index, side) in [1.0f32, -1.0].into_iter().enumerate() {
            let mut rng = Random::seeded(p.stream("frontage", (r as u64) << 1 | side_index as u64));
            let pier = p.recipe.roads[road.kind as usize].pier;
            // Along a street running square inside the edge, one setback for the whole side: its
            // fronts in one line.
            let squared = p.squared(&p.recipe.roads[road.kind as usize]).is_some();
            let side_setback = rng.next_f32();
            let mut s = 3.0;
            let mut k = 0usize;
            // The lot placed last on this side, while its run goes on unbroken.
            let mut last: Option<u32> = None;
            // The archetype placed last on this side: the next is drawn again (twice at most)
            // while it is the same or one of the same stands near ([`alike_near`]), so
            // neighbours seldom repeat one another.
            let mut before: Option<usize> = None;
            while s < total - 2.0 {
                while k + 1 < arc.len() - 1 && arc[k + 1] < s {
                    k += 1;
                }
                if road.ways[k] == Way::Bridge && !pier {
                    last = None;
                    s += 2.0;
                    continue;
                }
                let (a, b) = (road.points[k], road.points[k + 1]);
                let seg = max(arc[k + 1] - arc[k], 1e-4);
                let t = ((s - arc[k]) / seg).clamp(0.0, 1.0);
                let at = [lerp(a[0], b[0], t), lerp(a[2], b[2], t)];
                let (tx, tz) = ((b[0] - a[0]) / seg, (b[2] - a[2]) / seg);
                // Outward normal on this side.
                let (nx, nz) = (-tz * side, tx * side);
                let probe = [at[0] + nx * (half + 5.0), at[1] + nz * (half + 5.0)];
                let Some(district) = district_at(p, probe[0], probe[1], road.kind) else {
                    last = None;
                    s += 4.0;
                    continue;
                };
                let d = p.recipe.districts[district].clone();
                let gap = lerp(d.gap[0], d.gap[1], rng.next_f32());
                if rng.next_f32() >= d.fill {
                    last = None;
                    s += 4.0 + gap;
                    continue;
                }
                let Some(mut archetype) = pick(p, district, &mut rng) else {
                    last = None;
                    s += 4.0;
                    continue;
                };
                for _ in 0..2 {
                    if before != Some(archetype) && !alike_near(p, archetype, probe) {
                        break;
                    }
                    if let Some(again) = pick(p, district, &mut rng) {
                        archetype = again;
                    }
                }
                let a = p.recipe.archetypes[archetype].clone();
                let (mut w, dp) = size(&a, &mut rng);
                // Never the twin of the building before it: half a metre wider or narrower.
                if let Some(l) = last
                    && p.buildings[p.lots[l as usize].building as usize].what == What::Archetype(archetype as u16)
                {
                    let fp = p.lots[l as usize].footprint;
                    let before = if p.lots[l as usize].facing & 1 == 0 { fp[2] - fp[0] } else { fp[3] - fp[1] };
                    if (before - w).abs() < 0.25 {
                        w = if w + 0.5 <= a.width[1] { w + 0.5 } else { max(w - 0.5, a.width[0]) };
                    }
                }
                let inside = p.side_at(probe[0], probe[1]) == crate::recipe::Side::Inside;
                // Outside the edge, an archetype that faces the sun turns its front to it,
                // wherever its road runs; any other faces its road.
                let sun = match (&p.recipe.composition.sun, a.face) {
                    (Some(sun), Face::Sun) if !inside => Some(facing_towards(sun.toward)),
                    _ => None,
                };
                // The first of a group: its frontage (centred where it stands along the road) clear
                // of the road's turns.
                if last.is_none() && !off_corners(s - w * 0.5, s - w * 0.5) {
                    last = None;
                    s += 2.0;
                    continue;
                }
                let facing = sun.unwrap_or_else(|| facing_towards([-nx, -nz]));
                let f = forward(facing);
                // The snapped front leans off the road by the angle between the axis and the
                // normal: push the footprint back so its near corner clears the way.
                let along = (f[0] * tx + f[1] * tz).abs();
                let drawn = rng.next_f32();
                // Along a squared street one setback for the whole side, from the middle of the
                // district's range (neither hard on the way nor far from it).
                let setback =
                    lerp(d.setback[0], d.setback[1], if squared && inside { 0.25 + side_setback * 0.5 } else { drawn });
                // Room for its front yard between it and the road's shoulder (one facing the sun keeps
                // its whole plot off the road by the setback, whichever way it faces).
                let plot_setback = setback;
                let setback = max(setback, front_depth(&a));
                let centrality = p.centrality_at(at[0], at[1]);
                let height =
                    1.0 - (centrality / p.recipe.extent).clamp(0.0, 1.0) * (1.0 - d.rise) - (1.0 - d.rise) * 0.3;
                let mut placed: Option<u32> = None;
                let wet_ok = a.foundations.contains(&Foundation::Piles);
                // A row's next building stands beside the last one placed on this side.
                let beside = match (d.frontage, last) {
                    (Frontage::Row, Some(l)) if sun.is_none() => row_edge(p, l, facing, district, [tx, tz], gap),
                    _ => None,
                };
                // As drawn, pushed back a little, then at the archetype's smallest.
                let small = (a.width[0], a.depth[0]);
                let mut block = 0.0f32;
                for (push, (w, dp)) in [(0.0f32, (w, dp)), (1.5, (w, dp)), (0.0, small)] {
                    let back = half + 0.75 + CLEAR + setback + dp * 0.5 + w * 0.5 * along + push;
                    let (mut cx, mut cz) = match sun {
                        // Out from the road by its plot's nearest reach towards it: its front
                        // yard, its footprint's side or its garden.
                        Some(_) => {
                            let (cf, cl) = (nx * f[0] + nz * f[1], nx * f[1] - nz * f[0]);
                            let reach = w * 0.5 * cl.abs()
                                + max(cf * (dp * 0.5 + garden_depth(&a)), -cf * (dp * 0.5 + front_depth(&a)));
                            let out = half + 0.75 + CLEAR + plot_setback + reach + push;
                            (at[0] + nx * out, at[1] + nz * out)
                        }
                        None => (at[0] - f[0] * back, at[1] - f[1] * back),
                    };
                    let row = beside.and_then(|(axis, edge, sign)| {
                        let centre = edge + sign * w * 0.5;
                        let near = if axis == 0 { cx } else { cz };
                        ((centre - near).abs() <= w).then_some(centre)
                    });
                    match (row, beside) {
                        (Some(c), Some((0, ..))) => cx = c,
                        (Some(c), Some(_)) => cz = c,
                        _ => {}
                    }
                    let fp = rect(cx, cz, w, dp, facing);
                    let lateral = if facing & 1 == 0 { 0 } else { 1 };
                    let ok = if row.is_some() {
                        // Beside its neighbour: the neighbour's margin is no gap here, the
                        // neighbour's pieces and every other footprint are.
                        let volume = Aabb {
                            min: Vec3::new(fp[0], p.ground_under(fp).low + 0.2, fp[1]),
                            max: Vec3::new(fp[2], p.ground_under(fp).high + 60.0, fp[3]),
                        };
                        // A row stands on gentle, dry ground: pads and terraces, wall to wall.
                        let ground = p.ground_under(fp);
                        ground.wet == 0.0
                            && ground.high - ground.low <= p.recipe.grading.terrace
                            && p.rect_free(grow(fp, CLEAR), &[Claim::Building, Claim::Garden], wet_ok)
                            && p.lots.iter().all(|l| {
                                !forms::rects_overlap(l.footprint, fp, SLIVER)
                                    && l.garden.is_none_or(|g| !forms::rects_overlap(g, fp, SLIVER))
                                    && l.front.is_none_or(|g| !forms::rects_overlap(g, fp, SLIVER))
                            })
                            && !p.hits_built(&volume)
                            && !p.in_doorway(&volume, u32::MAX)
                    } else {
                        // Clear of everything, and the gap from other buildings (whose claims
                        // already hold their margin).
                        p.rect_free(grow(fp, CLEAR), &[], wet_ok)
                            && p.rect_clear_of(grow(fp, CLEAR + gap * 0.5), Claim::Building)
                    };
                    if !ok {
                        continue;
                    }
                    // A courtyard block: its court before the main building, its wings either
                    // side of the court.
                    let court = (d.frontage == Frontage::Courtyard).then(|| court_of(fp, facing, setback, lateral));
                    let wings = match court {
                        Some(c) => {
                            if !p.rect_free(c, &[], false) {
                                continue;
                            }
                            wings_of(
                                p,
                                district,
                                c,
                                facing,
                                lateral,
                                d.enclosure.as_ref().map_or(0.0, |e| e.thickness),
                                &mut rng,
                            )
                        }
                        None => Vec::new(),
                    };
                    let margin = if d.frontage == Frontage::Row { 0.0 } else { MARGIN };
                    let Some(lot) = settle(
                        p,
                        archetype,
                        fp,
                        w,
                        dp,
                        facing,
                        district as u8,
                        r as u32,
                        height.clamp(0.0, 1.0),
                        Stand::Fitted,
                        margin,
                        &mut rng,
                    ) else {
                        continue;
                    };
                    placed = Some(lot);
                    let building = p.lots[lot as usize].building;
                    if pier
                        && p.lots[lot as usize].foundation == Foundation::Piles
                        && p.lots[lot as usize].front.is_none()
                    {
                        landing(p, lot, back - dp * 0.5 - half);
                    }
                    if row.is_some()
                        && let Some(l) = last
                    {
                        party_wall(p, l, lot, lateral);
                    }
                    block = if lateral == 0 { fp[2] - fp[0] } else { fp[3] - fp[1] };
                    if let Some(c) = court {
                        block = courtyard(p, district, lot, building, c, &wings, facing, lateral, &mut rng);
                    }
                    // Facing the sun (not its road), it fronts no road: a path from its road to its
                    // front serves it.
                    if sun.is_some() && f[0] * nx + f[1] * nz > -0.7 {
                        path_to_front(p, lot, r as u32);
                        p.lots[lot as usize].road = u32::MAX;
                    }
                    // Rows behind it (and its garden), facing the same way, an alley's width apart.
                    let mut behind = back + dp * 0.5 + garden_depth(&a);
                    let mut ahead = archetype;
                    let rows = if sun.is_some() { 1 } else { d.rows };
                    for _ in 1..rows {
                        let Some(mut archetype) = pick(p, district, &mut rng) else { break };
                        // Not the one in front of it, if the district builds another.
                        for _ in 0..2 {
                            if archetype != ahead
                                && !alike_near(p, archetype, [cx - f[0] * (behind + 6.0), cz - f[1] * (behind + 6.0)])
                            {
                                break;
                            }
                            if let Some(again) = pick(p, district, &mut rng) {
                                archetype = again;
                            }
                        }
                        ahead = archetype;
                        let a = p.recipe.archetypes[archetype].clone();
                        let (w2, d2) = size(&a, &mut rng);
                        // Wide enough for a door to open on and a camera to follow, and for its
                        // front yard with a way along it.
                        let alley = max(3.4 + gap, front_depth(&a) + 1.2);
                        let back2 = behind + alley + d2 * 0.5;
                        let (bx, bz) = (cx + f[0] * back - f[0] * back2, cz + f[1] * back - f[1] * back2);
                        // No wider than the one before it by more than a metre, and never
                        // narrower than its archetype is built.
                        let w2 = min(w2, w + 1.0);
                        if w2 < a.width[0] {
                            break;
                        }
                        let fp2 = rect(bx, bz, w2, d2, facing);
                        let probe = district_at(p, bx, bz, road.kind);
                        if probe != Some(district)
                            || !p.rect_free(grow(fp2, CLEAR), &[], a.foundations.contains(&Foundation::Piles))
                            || settle(
                                p,
                                archetype,
                                fp2,
                                w2,
                                d2,
                                facing,
                                district as u8,
                                r as u32,
                                height.clamp(0.0, 1.0) * 0.8,
                                Stand::Fitted,
                                MARGIN,
                                &mut rng,
                            )
                            .is_none()
                        {
                            break;
                        }
                        behind = back2 + d2 * 0.5 + garden_depth(&a);
                    }
                    break;
                }
                last = placed;
                if placed.is_some() {
                    before = Some(archetype);
                }
                // Along the road, the footprint takes its width across and its depth along the
                // slant (a courtyard block its whole width).
                let deep = if sun.is_some() { dp + front_depth(&a) + garden_depth(&a) } else { dp };
                let taken = max(w * (1.0 - along) + deep * along, block);
                s += if placed.is_some() { taken + gap } else { 2.0 };
            }
        }
    }
    // The resources' own buildings, in their yards, facing the road that reached them.
    for site_index in 0..p.sites.len() {
        let site = p.sites[site_index];
        let resource = &p.recipe.resources[site.resource as usize];
        let Some(name) = resource.archetype.clone() else { continue };
        let archetype = p.recipe.archetype(&name).expect("validated");
        let a = p.recipe.archetypes[archetype].clone();
        let mut rng = Random::seeded(p.stream("works", site_index as u64));
        let (w, d) = size(&a, &mut rng);
        // Facing the nearest road, as near the yard's middle as it is clear of the road that
        // comes in: ring by ring out from the middle, sixteen ways round each.
        let roads: Vec<[f32; 2]> =
            (0..p.nodes.len() as u32).filter(|&n| p.on_road[n as usize] != 0).map(|n| p.pos(n)).collect();
        let toward = |x: f32, z: f32| -> u8 {
            let mut best = (f32::MAX, [x, z + 1.0]);
            for q in &roads {
                let dd = (q[0] - x) * (q[0] - x) + (q[1] - z) * (q[1] - z);
                if dd < best.0 {
                    best = (dd, *q);
                }
            }
            facing_towards([best.1[0] - x, best.1[1] - z])
        };
        // Outside the edge, one that faces the sun turns its front to it, a path to its front.
        let sun = match (&p.recipe.composition.sun, a.face) {
            (Some(sun), Face::Sun) if p.side_at(site.x, site.z) == crate::recipe::Side::Outside => {
                Some(facing_towards(sun.toward))
            }
            _ => None,
        };
        let rings = (site.radius / 2.0) as usize;
        'placing: for ring in 0..=rings {
            let dirs: &[[f32; 2]] = if ring == 0 { &[[0.0, 0.0]] } else { &forms::ROUND };
            for dir in dirs {
                let (cx, cz) = (site.x + dir[0] * ring as f32 * 2.0, site.z + dir[1] * ring as f32 * 2.0);
                let facing = sun.unwrap_or_else(|| toward(cx, cz));
                let fp = rect(cx, cz, w, d, facing);
                let wet_ok = a.foundations.contains(&Foundation::Piles);
                if p.rect_free(grow(fp, 0.3), &[Claim::Yard], wet_ok)
                    && let Some(lot) =
                        settle(p, archetype, fp, w, d, facing, u8::MAX, u32::MAX, 0.0, Stand::Fitted, MARGIN, &mut rng)
                {
                    if sun.is_some() {
                        path_to_front(p, lot, u32::MAX);
                    }
                    break 'placing;
                }
            }
        }
    }
}

/// How many points (metres) either way a road's turn is judged over, and the cosine below which
/// it is sharp ([`frontage`]).
const CORNER_SPAN: usize = 3;
const SHARP: f32 = 0.7;

/// How far a path to a sun-facing building's front is sought, metres of road.
const PATH_REACH: f32 = 90.0;
/// How far past half a sun-facing building's size its path may meet the road it stands along,
/// metres: within what that road keeps for the building's frontage.
const PATH_BESIDE: f32 = 4.0;

/// A path from the front of the building on lot `lot` (one turned to the sun, [`Face::Sun`]) to
/// the nearest road, of the sun's `path` kind, laid as any road is ([`crate::network::add_road`])
/// from just before its front yard (or its front), round its plot where it faces away, to the
/// road it stands along (`along`) beside it where it may. The building fronts no road: the way
/// from the plaza to it, this path its last stretch, is what keeps it served ([`crate::prune`]).
/// Nothing where the front already gives onto a road, or no way is open.
fn path_to_front(p: &mut Planner, lot: u32, along: u32) {
    let Some(sun) = p.recipe.composition.sun.clone() else { return };
    let l = p.lots[lot as usize];
    let f = forward(l.facing);
    let [a, c] = l.frontage();
    let out = p.nodes.cell;
    let start = p.node_at((a[0] + c[0]) * 0.5 + f[0] * out, (a[1] + c[1]) * 0.5 + f[1] * out);
    if p.on_road[start as usize] != 0 || p.wet(start) {
        return;
    }
    let kind_index = p.recipe.road(&sun.path).expect("validated");
    let kind = p.recipe.roads[kind_index].clone();
    // To the road it stands along, beside it, where it has one; else to the nearest road.
    let [x0, z0, x1, z1] = l.footprint;
    let (cx, cz, reach) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5, max(x1 - x0, z1 - z0) * 0.5 + PATH_BESIDE);
    let own = |m: u32| {
        let [x, z] = p.pos(m);
        along != u32::MAX
            && p.on_road[m as usize] == along + 1
            && (x - cx) * (x - cx) + (z - cz) * (z - cz) <= reach * reach
    };
    let any = |m: u32| p.on_road[m as usize] != 0;
    let passable = |m: u32| p.open_for_roads(m);
    let (search, found) = match p.search(&kind, &[start], &own, PATH_REACH, &passable) {
        (search, Some(end)) => (search, Some(end)),
        _ => p.search(&kind, &[start], &any, PATH_REACH, &passable),
    };
    let Some(end) = found else { return };
    let path = search.path(end);
    crate::network::add_road(p, kind_index, &path);
}

// ---- later forms ---------------------------------------------------------------------------------

/// Build the held forms ([`crate::Held`]) of every lot whose archetype has them, once the whole
/// town stands, so they reshape nothing of it: its building raised ([`Form::Raised`]: the same
/// plot built again from the same stream, its archetype's `raise` storeys more, with what was
/// appended to it as planned, a terrace's retaining walls, a landing, a party wall), and its
/// garden at each size ([`Form::Garden`], [`crate::Style::garden`]). Nothing planned asks about
/// them ([`Planner::holding`]): each is built as if the others were not there, and a raised
/// form as if its own building were not either.
pub fn later(p: &mut Planner) {
    let later = std::mem::take(&mut p.later);
    p.holding = true;
    for l in later {
        let lot = p.lots[l.lot as usize];
        let base = lot.building;
        let Some(plot) = p.buildings[base as usize].plot else { continue };
        let a = p.recipe.archetypes[plot.archetype].clone();
        if let Some(r) = &a.raise {
            raised(p, base, plot, r.floors, l);
        }
        if let Some(g) = &a.garden {
            for (k, &share) in g.sizes.iter().enumerate() {
                garden(p, base, l.lot, plot.archetype, k as u8, share);
            }
        }
    }
}

/// Mark building `building` held, form `form` of building `of`, with a stable key of its own.
fn hold(p: &mut Planner, building: u32, of: u32, form: Form) {
    let mut h = integra_math::hash::Fnv64::default();
    h.write(&p.buildings[of as usize].stable.to_le_bytes());
    h.write(&[form.code()]);
    let b = &mut p.buildings[building as usize];
    b.held = Some(Held { of, form });
    b.stable = h.finish();
    p.later_index.push((of, form, building));
}

/// Building `base` on `plot` raised by `floors` storeys ([`Form::Raised`]).
fn raised(p: &mut Planner, base: u32, plot: Plot, floors: u32, l: Later) {
    p.twin = base;
    let mut rng = l.rng;
    let built = forms::build(p, &Plot { raise: floors, ..plot }, &mut rng);
    p.twin = u32::MAX;
    let Some(building) = built else { return };
    let range = p.buildings[base as usize].pieces.clone();
    let appended: Vec<crate::Piece> = p.pieces[(range.start + l.built) as usize..range.end as usize]
        .iter()
        .map(|q| crate::Piece { building, ..q.clone() })
        .collect();
    debug_assert!(
        appended.iter().all(|q| q.rests_on.is_empty()),
        "what is appended to a building stands on the ground"
    );
    if !appended.is_empty() {
        p.append(building, appended, Vec::new());
    }
    hold(p, building, base, Form::Raised);
}

/// The garden of building `base` on lot `lot` at size `size` (`share` of its depth).
fn garden(p: &mut Planner, base: u32, lot: u32, archetype: usize, size: u8, share: f32) {
    let l = p.lots[lot as usize];
    let Some(r) = l.garden_at(share) else { return };
    let (width, depth) = if l.facing & 1 == 0 { (r[2] - r[0], r[3] - r[1]) } else { (r[3] - r[1], r[2] - r[0]) };
    let frame = Frame { origin: [(r[0] + r[2]) * 0.5, l.floor, (r[1] + r[3]) * 0.5], facing: l.facing };
    let plot =
        GardenPlot { archetype, lot, width, depth, frame, foundation: l.foundation, base: p.ground_under(r).low, size };
    let style = p.style;
    let mut b = forms::Builder::new(p, What::Garden(archetype as u16), lot, frame);
    style.garden(&mut b, &plot);
    if let Some(building) = b.finish() {
        hold(p, building, base, Form::Garden(size));
    }
}

// ---- life --------------------------------------------------------------------------------------------

/// Where life happens: homes and workplaces from the buildings, gathering places, fields for
/// animals, and wild places away from the town.
pub fn life(p: &mut Planner) {
    let mut anchors = Vec::new();
    anchors.push(Anchor {
        kind: AnchorKind::Gathering,
        x: p.core[0],
        y: p.core[1],
        z: p.core[2],
        capacity: 40,
        building: u32::MAX,
    });
    let mut shops = 0;
    for (index, b) in p.buildings.iter().enumerate() {
        let What::Archetype(_) = b.what else { continue };
        let size = b.bounds.max - b.bounds.min;
        let area = max(size.x * size.z, 1.0);
        let floors = max(b.floors as f32, 1.0);
        let f = forward(b.facing);
        let reach = if b.facing & 1 == 0 { size.z * 0.5 } else { size.x * 0.5 };
        let (x, z) = (b.origin[0] + f[0] * (reach + 1.0), b.origin[2] + f[1] * (reach + 1.0));
        let y = p.land.surface_at(x, z).height;
        let at = |kind, capacity: f32| Anchor {
            kind,
            x,
            y,
            z,
            capacity: capacity.clamp(1.0, 500.0) as u16,
            building: index as u32,
        };
        match b.purpose {
            Purpose::Home => anchors.push(at(AnchorKind::Home, floors * area / 30.0)),
            Purpose::Shop => {
                anchors.push(at(AnchorKind::Work(u16::MAX), floors * area / 45.0));
                shops += 1;
                if shops % 4 == 0 {
                    anchors.push(at(AnchorKind::Gathering, 8.0));
                }
            }
            Purpose::Work | Purpose::Civic => anchors.push(at(AnchorKind::Work(u16::MAX), floors * area / 40.0)),
            Purpose::Storage | Purpose::None => {}
        }
    }
    let crops: Vec<u16> = p
        .recipe
        .furnish
        .iter()
        .filter(|f| p.style.grazed(&f.item))
        .filter_map(|f| f.resource.as_deref().and_then(|r| p.recipe.resource(r)).map(|r| r as u16))
        .collect();
    for site in &p.sites {
        anchors.push(Anchor {
            kind: AnchorKind::Work(site.resource),
            x: site.x,
            y: site.y,
            z: site.z,
            capacity: 4,
            building: u32::MAX,
        });
        if crops.contains(&site.resource) {
            anchors.push(Anchor {
                kind: AnchorKind::Pasture,
                x: site.x,
                y: site.y,
                z: site.z,
                capacity: 6,
                building: u32::MAX,
            });
        }
    }
    // Wild places: far from the town by its roads, dry, gentle, damp (forest), well apart.
    let far = p.recipe.extent * 1.3;
    let mut wild: Vec<(u32, u32)> = (0..p.nodes.len() as u32)
        .filter(|&n| {
            p.centrality[n as usize] > far
                && p.centrality[n as usize] < f32::MAX
                && !p.wet(n)
                && p.slope(n) < 0.5
                && p.inside(n, 10.0)
        })
        .map(|n| {
            let (i, j) = p.nodes.sample(n);
            (order_key(-p.land.moisture.get(i, j)), n)
        })
        .collect();
    wild.sort_unstable();
    let mut chosen: Vec<u32> = Vec::new();
    for (_, n) in wild {
        if chosen.len() >= 6 {
            break;
        }
        if chosen.iter().all(|&c| p.distance(c, n) >= 60.0) {
            chosen.push(n);
            let [x, z] = p.pos(n);
            anchors.push(Anchor { kind: AnchorKind::Wild, x, y: p.height(n), z, capacity: 3, building: u32::MAX });
        }
    }
    p.anchors = anchors;
}
