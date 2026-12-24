//! What cannot be: ways that climb what they could not, things that hang in the air.

use integra_terrain::num::{max, min, sin_cos_turns};
use serde::Serialize;

use crate::{Site, Thing, Way, to_segment};

/// What is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wrong {
    /// A way rises or falls more than its kind may ([`Way::climbs`]): a river up a wall.
    Climbs,
    /// A way lies deeper than its kind may under the land on both sides of it ([`Way::cut`]): a
    /// trench through a hill.
    Trench,
    /// A way lies under deeper water than its kind may ([`Way::wades`]): a road through a pond.
    Drowned,
    /// A thing's lowest edge hangs over the ground.
    Floats,
    /// A thing is sunk in the ground.
    Sunk,
    /// Something solid stands in a way kept clear.
    InTheWay,
    /// Something stands in water it is not of.
    InWater,
}

/// One fault of a land's logic.
///
/// **What they miss.** Faults of sense rather than of place: a bridge over nothing, a shrine facing
/// a wall, a stream that starts from no spring. A way is judged by its line alone, so a trench
/// one side of which is open passes for the terrace it is. Two things standing in one another.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fault {
    pub wrong: Wrong,
    /// The way or the kind of thing.
    pub what: String,
    /// Where it is worst, `[x, z]`.
    pub at: [f32; 2],
    /// How bad it is there, metres: risen over the way's run, deep under its sides, over or in the
    /// ground, into the road, under water.
    pub by: f32,
    /// How long it goes on, metres (a way's; 0 for a thing).
    pub length: f32,
}

/// How far apart the points of a way looked at are, metres.
const STEP: f32 = 2.0;
/// How deep water must stand round a foot for the thing to be in it, metres.
const WET: f32 = 0.3;
/// How far a thing's edge may hang, or it may be sunk, whatever its kind, metres: the land between
/// its samples.
const SLACK: f32 = 0.25;
/// How far out from its middle a thing's foot is looked at, as a share of its footprint.
const EDGE: f32 = 0.7;

pub(crate) fn faults(site: &Site<'_>) -> Vec<Fault> {
    let mut out = Vec::new();
    for way in site.ways {
        ways(site, way, &mut out);
    }
    for thing in site.things {
        stands(site, thing, &mut out);
    }
    out.sort_by(|a, b| a.wrong.cmp(&b.wrong).then(b.by.total_cmp(&a.by)));
    out
}

/// A point of a way: how far along it, where, and the way it runs there (level, unit).
struct Point {
    along: f32,
    at: [f32; 3],
    ahead: [f32; 2],
}

fn points(line: &[[f32; 3]]) -> Vec<Point> {
    let mut out = Vec::new();
    let (mut along, mut next) = (0.0f32, 0.0f32);
    for w in line.windows(2) {
        let d: [f32; 3] = std::array::from_fn(|k| w[1][k] - w[0][k]);
        let length = (d[0] * d[0] + d[2] * d[2]).sqrt();
        while length > 0.0 && next <= along + length {
            let t = (next - along) / length;
            let at = std::array::from_fn(|k| w[0][k] + d[k] * t);
            out.push(Point { along: next, at, ahead: [d[0] / length, d[2] / length] });
            next += STEP;
        }
        along += length;
    }
    out
}

fn ways(site: &Site<'_>, way: &Way, out: &mut Vec<Fault>) {
    let points = points(&way.line);
    // The most it rises or falls from each point over the run it is given.
    let climbs = points.iter().enumerate().map(|(k, p)| {
        points[k..]
            .iter()
            .take_while(|q| q.along - p.along <= way.climbs.run)
            .fold(0.0f32, |most, q| max(most, (q.at[1] - p.at[1]).abs()))
    });
    stretches(way, &points, climbs.collect(), way.climbs.rise, Wrong::Climbs, out);
    // How deep it lies under the lower of its two sides.
    let frame = site.land.frame();
    let cut = points.iter().map(|p| {
        let side = |s: f32| {
            let (x, z) = (p.at[0] - p.ahead[1] * s, p.at[2] + p.ahead[0] * s);
            if frame.contains(x, z) { site.land.surface_at(x, z).height - p.at[1] } else { 0.0 }
        };
        min(side(way.beside), side(-way.beside))
    });
    stretches(way, &points, cut.collect(), way.cut, Wrong::Trench, out);
    if let Some(wades) = way.wades {
        let deep = points.iter().map(|p| {
            let s = site.land.surface_at(p.at[0], p.at[2]);
            s.water.map_or(0.0, |w| max(w - s.ground, 0.0))
        });
        stretches(way, &points, deep.collect(), wades, Wrong::Drowned, out);
    }
}

/// A fault for every unbroken stretch of `way` where `by` is over `most`.
fn stretches(way: &Way, points: &[Point], by: Vec<f32>, most: f32, wrong: Wrong, out: &mut Vec<Fault>) {
    let mut k = 0;
    while k < by.len() {
        if by[k] <= most {
            k += 1;
            continue;
        }
        let from = k;
        let mut worst = k;
        while k < by.len() && by[k] > most {
            if by[k] > by[worst] {
                worst = k;
            }
            k += 1;
        }
        let at = points[worst].at;
        out.push(Fault {
            wrong,
            what: way.name.clone(),
            at: [at[0], at[2]],
            by: by[worst],
            length: points[k - 1].along - points[from].along + STEP,
        });
    }
}

fn stands(site: &Site<'_>, thing: &Thing, out: &mut Vec<Fault>) {
    let kind = &site.kinds[thing.kind as usize];
    let [x, y, z] = thing.at;
    let mut found = |wrong: Wrong, by: f32| {
        out.push(Fault { wrong, what: kind.name.clone(), at: [x, z], by, length: 0.0 });
    };
    // The ground in the middle of its foot, and round it.
    let around = (0..if kind.rooted { 0 } else { 8 }).map(|k| {
        let (sin, cos) = sin_cos_turns(k as f32 / 8.0);
        let r = thing.radius * EDGE;
        site.land.surface_at(x + r * cos, z + r * sin)
    });
    let middle = site.land.surface_at(x, z);
    // What lies on the water rests on it, not on its bed.
    let rests = |s: integra_terrain::Surface| if kind.wet && y > s.ground + SLACK { s.height } else { s.ground };
    let (low, high) =
        around.fold((rests(middle), rests(middle)), |(low, high), s| (min(low, rests(s)), max(high, rests(s))));
    let hangs = y - low;
    if hangs > max(SLACK, kind.hangs * thing.height) {
        found(Wrong::Floats, hangs);
    }
    let sinks = high - y;
    if sinks > max(SLACK, kind.sinks * thing.height) {
        found(Wrong::Sunk, sinks);
    }
    let deep = middle.water.map_or(0.0, |w| w - max(middle.ground, y));
    if !kind.wet && deep > WET {
        found(Wrong::InWater, deep);
    }
    if kind.solid && !kind.spans {
        for way in site.ways.iter().filter(|w| w.clear) {
            let off = way.line.windows(2).map(|w| to_segment([x, z], [w[0][0], w[0][2]], [w[1][0], w[1][2]]).0);
            let into = way.width * 0.5 + thing.radius - off.fold(f32::INFINITY, min).sqrt();
            if into > SLACK {
                found(Wrong::InTheWay, into);
            }
        }
    }
}
