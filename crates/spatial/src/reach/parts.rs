//! What a strike's shape reaches of a [compound body](crate::compound): each shape asked of the
//! capsules a creature is made of instead of one box round its middle.
//!
//! A shape means the same over the ground as it does of a box ([`Reach::holds`]), a part standing
//! for its nearest side: a sector and an arc reach a part wider than their striker to its side and a
//! slender one to its middle; a disc, a strip and a lane to its side; a ball and a capsule to its
//! surface. Which way a body lies from a striker is asked of the whole of it: a sector holds a
//! creature any of whose parts reaches into it, though its middle is out of it. How high a shape
//! holds it is asked of each part, but for its feet ([`Band::Feet`]), which are its own.

use integra_kernel::math::{self, Vec3};

use super::{Band, Reach, facing, swept};
use crate::compound::{Compound, Part, closest_between};
use integra_kernel::math::closest_on_segment;

/// Where a shape holds a compound body ([`Reach::holds_parts`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Held {
    /// Where sight to it is traced from.
    pub from: Vec3,
    /// The middle of the part it holds, where it holds it nearest its origin: where sight is traced
    /// to, and where the strike lands.
    pub at: Vec3,
    /// How far it stands from the shape's origin, as [`Reach::holds`] says.
    pub gap: f32,
}

/// How far over the ground a compound body stands from a striker at `apex`, `own` wide, as
/// [`gap`](super::gap) says of a box: to the side of a part wider than it, to the middle of a slender
/// one, the nearest of them (infinite, of no part).
pub fn gap(apex: Vec3, own: Vec3, body: &Compound) -> f32 {
    let at = apex.horizontal();
    let far = |p: &Part| {
        let (near, _) = closest_on_segment(p.from.horizontal(), p.to.horizontal(), at);
        ((near - at).length() - (p.radius - own.x).max(0.0)).max(0.0)
    };
    body.parts().iter().filter(|p| p.radius > 0.0).map(far).fold(f32::INFINITY, f32::min)
}

/// Thinner than this (metres) a part is held as if it were this wide, so that an edge of a sector
/// crossing its middle line meets it whatever the rounding.
const THIN: f32 = 1e-3;

/// The part's lowest and highest.
fn heights(p: &Part) -> (f32, f32) {
    (p.from.y.min(p.to.y) - p.radius, p.from.y.max(p.to.y) + p.radius)
}

/// Whether a part is within `height` of a striker (or a lane) at height `y`, `own` tall either way,
/// as a box is, centre to centre, more for one taller than it.
fn level(p: &Part, y: f32, height: f32, own: f32) -> bool {
    let (low, high) = heights(p);
    let spare = height - own.min((high - low) * 0.5);
    low <= y + spare && high >= y - spare
}

/// The point of the part's middle line over (or under) the point of it `flat` across the ground.
fn on_line(p: &Part, flat: Vec3) -> Vec3 {
    let t = closest_on_segment(p.from.horizontal(), p.to.horizontal(), flat.horizontal()).1;
    p.from.lerp(p.to, t)
}

/// What a wedge round `apex` (whichever facings `holds` says, its two `edges`), `radius` long, holds
/// of a part `fat` wide either side of its middle line: the nearest point of the line it does, and
/// how far that is.
fn wedge(p: &Part, apex: Vec3, radius: f32, fat: f32, edges: [Vec3; 2], holds: impl Fn(Vec3) -> bool) -> Option<(Vec3, f32)> {
    let apex = apex.horizontal();
    let (a, b) = (p.from.horizontal(), p.to.horizontal());
    let (near, _) = closest_on_segment(a, b, apex);
    let to = near - apex;
    let far = to.length();
    if far <= radius + fat && (far <= fat || holds(to)) {
        return Some((near, (far - fat).max(0.0)));
    }
    // Its nearest is beside the wedge: what else of it is in the wedge crosses one of its edges.
    edges
        .into_iter()
        .filter_map(|edge| {
            let (on, near) = closest_between(apex, apex + edge * radius, a, b);
            ((near - on).length() <= fat.max(THIN)).then(|| (near, (on - apex).length()))
        })
        .min_by(|x, y| x.1.total_cmp(&y.1))
}

/// `facing` turned by `angle` radians about the upright.
fn turned(facing: Vec3, angle: f32) -> Vec3 {
    let (s, c) = (math::sin(angle), math::cos(angle));
    Vec3::new(facing.x * c + facing.z * s, 0.0, facing.z * c - facing.x * s)
}

impl Reach {
    /// Whether it holds a compound body, `centre` and `half` the box its rules stand it on the
    /// ground by (its feet), and where: the part nearest its origin of those it holds.
    pub fn holds_parts(&self, centre: Vec3, half: Vec3, body: &Compound) -> Option<Held> {
        let feet = |band: &Band, base: f32| match *band {
            Band::Feet { .. } => band.holds(base, centre, half),
            Band::Meets { .. } => true,
        };
        let meets = |band: &Band, base: f32, p: &Part| match *band {
            Band::Feet { .. } => true,
            Band::Meets { low, high } => {
                let (lowest, highest) = heights(p);
                lowest <= base + high && highest >= base + low
            }
        };
        let one = |p: &Part| -> Option<Held> {
            match *self {
                Reach::Sector { apex, half: own, facing: ahead, radius, spread, height, eye } => {
                    if !level(p, apex.y, height, own.y) {
                        return None;
                    }
                    let edges = [turned(ahead, spread), turned(ahead, -spread)];
                    let fat = (p.radius - own.x).max(0.0);
                    let (at, gap) = wedge(p, apex, radius, fat, edges, |to| facing(to, ahead, spread))?;
                    Some(Held { from: eye, at: on_line(p, at), gap })
                }
                Reach::Arc { apex, half: own, from, to, radius, spread, height, eye } => {
                    if !level(p, apex.y, height, own.y) {
                        return None;
                    }
                    // Its outer edges: past `from` on the side away from `to`, and the other way.
                    let side = if from.cross(to).y >= 0.0 { 1.0 } else { -1.0 };
                    let edges = [turned(from, -side * spread), turned(to, side * spread)];
                    let fat = (p.radius - own.x).max(0.0);
                    let (at, gap) = wedge(p, apex, radius, fat, edges, |v| swept(v, from, to, spread))?;
                    Some(Held { from: eye, at: on_line(p, at), gap })
                }
                Reach::Disc { centre: at, radius, band, side: _, eye } => {
                    let near = closest_on_segment(p.from.horizontal(), p.to.horizontal(), at.horizontal()).0;
                    let gap = ((near - at.horizontal()).length() - p.radius).max(0.0);
                    (gap <= radius && meets(&band, at.y, p)).then(|| Held { from: eye, at: on_line(p, near), gap })
                }
                Reach::Ball { centre: at, radius, eye } => {
                    let near = closest_on_segment(p.from, p.to, at).0;
                    let gap = ((near - at).length() - p.radius).max(0.0);
                    (gap <= radius).then_some(Held { from: eye, at: near, gap })
                }
                Reach::Swipe { centre: at, radius, from, facing, back, eye } => {
                    let near = closest_on_segment(p.from, p.to, at).0;
                    let gap = ((near - at).length() - p.radius).max(0.0);
                    (gap <= radius && (near - from).horizontal().dot(facing) > -back)
                        .then_some(Held { from: eye, at: near, gap })
                }
                Reach::Lane { from, way, length, half: wide, height, tall } => {
                    if !level(p, from.y, height, tall) {
                        return None;
                    }
                    let start = from.horizontal();
                    let (on, near) =
                        closest_between(start, start + way * length, p.from.horizontal(), p.to.horizontal());
                    let along = (on - start).length();
                    ((near - on).length() - p.radius <= wide).then(|| Held {
                        from: from + way * along,
                        at: on_line(p, near),
                        gap: along,
                    })
                }
                Reach::Strip { from, to, radius, band, side: _ } => {
                    let (on, near) =
                        closest_between(from.horizontal(), to.horizontal(), p.from.horizontal(), p.to.horizontal());
                    let run = (to - from).horizontal().length();
                    let t = if run > 1e-4 { ((on - from.horizontal()).length() / run).min(1.0) } else { 0.0 };
                    let on = from.lerp(to, t);
                    ((near - on.horizontal()).length() - p.radius <= radius && feet(&band, on.y) && meets(&band, on.y, p))
                        .then(|| Held { from: on, at: on_line(p, near), gap: (on - from).length() })
                }
                Reach::Capsule { from, to, radius } => {
                    let (on, near) = closest_between(from, to, p.from, p.to);
                    ((near - on).length() - p.radius <= radius).then(|| Held {
                        from: on,
                        at: near,
                        gap: (on - from).length(),
                    })
                }
            }
        };
        if let Reach::Disc { centre: at, band, .. } = self
            && !feet(band, at.y)
        {
            return None;
        }
        let mut nearest: Option<Held> = None;
        for held in body.parts().iter().filter(|p| p.radius > 0.0).filter_map(one) {
            if nearest.is_none_or(|n| held.gap < n.gap) {
                nearest = Some(held);
            }
        }
        nearest
    }
}
