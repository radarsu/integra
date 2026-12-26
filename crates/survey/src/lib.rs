//! # integra-survey
//!
//! A land judged without anybody looking: walk a line over it at eye height and measure what a
//! walker sees. Generated land fails in ways no reachability check notices (a minute with nothing in
//! it, a bald floor, a river that climbs a wall), and a rule a test can hold is one every seed keeps.
//!
//! ```text
//! Site: a land, what stands on it, the road over it, the ways cut in it
//!   ├─ walked there and back ─► a small picture at every step ─► Walked: what comes, when; landmarks; depth
//!   ├─ the ground beside the road ──────────────────────────────► Ground: how bare, how wooded
//!   └─ the land's logic ────────────────────────────────────────► Faults: what cannot be
//! ```
//!
//! The game says what stands there ([`Thing`], each of a [`Kind`] that says what it is to a walker)
//! and how its walker sees ([`Rules`]); the engine knows nothing of either. No GPU and no game: the
//! same site gives the same survey on every machine ([`integra_terrain::num`]).
//!
//! **What a walker sees** is drawn, small: at each step the land and what stands on it are rendered
//! into a picture of a few thousand cells ([`view`]), and every question is asked of it. So what
//! hides what (a wood, a spur, a bend) is told once, for all of them.
//!
//! **What each measure misses** is said where it is defined: [`Walked`], [`Ground`], [`Fault`]. None
//! of them says a place is beautiful. They say when it is empty, flat, bald or impossible.

#![forbid(unsafe_code)]

mod faults;
mod ground;
mod view;
mod walk;

#[cfg(test)]
mod tests;

use integra_terrain::Land;
use serde::{Deserialize, Serialize};

pub use faults::{Fault, Wrong};
pub use ground::Ground;
pub use walk::{News, Shown, Stretch, Walked};

/// What a kind of thing is to a walker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// Growth and rubble, of which there is plenty: part of the scenery, never news by itself.
    Common,
    /// What marks the way, alike on every road the game makes (a milestone, the gate at its end):
    /// new when it is first noticed, but no reason to have come this way.
    Mark,
    /// Something to come upon: news when it is first noticed.
    Beat,
    /// Something to come upon that also calls a walker from afar.
    Landmark,
}

/// A kind of thing that may stand on a land, in the game's words.
#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub name: String,
    pub role: Role,
    /// People made it.
    pub hands: bool,
    /// A tree: what makes a wood.
    pub tree: bool,
    /// A body stops at it: standing in the road it is in the way.
    pub solid: bool,
    /// The road may run through it: a gate, a bridge.
    pub spans: bool,
    /// It may stand in water (reeds, a stream's boulders) or lies on it (a boat).
    pub wet: bool,
    /// Of a colour that is meant to be rare: one red tree in a green wood is an accent, a wood of them is
    /// a colour ([`Walked::accent`]).
    pub accent: bool,
    /// It grows from its middle (a tree, a bush): only the ground there bears it, however wide it
    /// spreads. What is not rests on its whole foot.
    pub rooted: bool,
    /// How much of its height its lowest edge may hang over the ground, and how much of it may be
    /// under it, before it floats or is sunk: a boulder rests on a slope with its lower edge in the
    /// air, a hut does not.
    pub hangs: f32,
    pub sinks: f32,
}

/// One thing standing on the land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    /// Index into [`Site::kinds`].
    pub kind: u16,
    /// Its foot, world metres.
    pub at: [f32; 3],
    pub height: f32,
    /// Its footprint, metres.
    pub radius: f32,
    /// A crown's radius (a tree's: held over [`CROWN_FROM`] of its height), 0 for none.
    pub crown: f32,
    /// What it is a part of: the things of one place come into view as one. None: it is a place
    /// of its own.
    pub place: Option<u32>,
}

/// The share of a thing's height its crown begins at: under it a walker sees between the trunks.
pub const CROWN_FROM: f32 = 0.35;

/// A way cut in the land or laid on it: a trail, a river.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub name: String,
    /// Its middle at its surface, world metres, from one end to the other.
    pub line: Vec<[f32; 3]>,
    pub width: f32,
    /// The most metres it may rise or fall over how many of its run: a river's falls, a trail's
    /// grade.
    pub climbs: Climb,
    /// The deepest it may lie under the land on both sides of it, `beside` metres out from its
    /// middle: deeper it is a trench.
    pub cut: f32,
    pub beside: f32,
    /// Nothing solid may stand in it: a road is, a river is not.
    pub clear: bool,
    /// The deepest water it may lie under: a ford's. None: it is water.
    pub wades: Option<f32>,
}

/// `rise` metres over `run` metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Climb {
    pub rise: f32,
    pub run: f32,
}

/// A land as it stands, and the road over it.
pub struct Site<'a> {
    pub land: &'a Land,
    pub kinds: &'a [Kind],
    pub things: &'a [Thing],
    /// The line walked, `[x, z]`, from its first end to its second.
    pub road: &'a [[f32; 2]],
    pub ways: &'a [Way],
    /// The zones that are woods, by index into the land's recipe.
    pub woods: &'a [usize],
}

/// How the walker goes and sees, and what counts as what. Every number is the game's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Metres a second, and metres of the road between one look and the next.
    pub speed: f32,
    pub step: f32,
    /// Metres from the ground to the eye.
    pub eye: f32,
    /// How wide the walker sees ahead, degrees.
    pub view: f32,
    /// How large a thing must look to be noticed, and a landmark to call: its height over its
    /// distance (0.05: three metres at sixty).
    pub notice: f32,
    pub calls: f32,
    /// How large a landmark must look for its standing clear to count ([`Walked::shown`]).
    pub shows: f32,
    /// How much of the view must be filled by something else than when the scenery last changed for
    /// it to have changed again (0..1), measured over the last `settles` seconds, so a gap between
    /// two trees is no change.
    pub change: f32,
    pub settles: f32,
    /// Metres of clear sight straight ahead from which a view is open.
    pub open: f32,
    /// Metres either side of the road that are its floor.
    pub floor: f32,
    /// Rise over run past which ground is a wall: no floor, nothing to stand on.
    pub steep: f32,
    /// Metres to the nearest thing, at least `low` metres high, past which ground is bare.
    pub bare: f32,
    pub low: f32,
}

/// What a site is like to walk.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Survey {
    /// The road walked from its first end to its second, and back.
    pub there: Walked,
    pub back: Walked,
    pub ground: Ground,
    pub faults: Vec<Fault>,
}

impl Survey {
    /// The worse of the two ways' `measure`, more being better (`f32::min`) or worse
    /// (`f32::max`): a road is walked from both its ends.
    pub fn worse(&self, measure: impl Fn(&Walked) -> f32, worse: impl Fn(f32, f32) -> f32) -> f32 {
        worse(measure(&self.there), measure(&self.back))
    }
}

/// Survey `site` as a walker of `rules` finds it.
pub fn survey(site: &Site<'_>, rules: &Rules) -> Survey {
    let back: Vec<[f32; 2]> = site.road.iter().rev().copied().collect();
    Survey {
        there: walk::walk(site, rules, site.road),
        back: walk::walk(site, rules, &back),
        ground: ground::ground(site, rules),
        faults: faults::faults(site),
    }
}

/// Points every `step` metres along `line`, its last point too, each with how far along it is.
fn paced(line: &[[f32; 2]], step: f32) -> Vec<(f32, [f32; 2])> {
    let mut out = Vec::new();
    let (mut along, mut next) = (0.0f32, 0.0f32);
    for w in line.windows(2) {
        let (dx, dz) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
        let length = (dx * dx + dz * dz).sqrt();
        while length > 0.0 && next <= along + length {
            let t = (next - along) / length;
            out.push((next, [w[0][0] + dx * t, w[0][1] + dz * t]));
            next += step;
        }
        along += length;
    }
    if let Some(&last) = line.last()
        && out.last().is_some_and(|(s, _)| along - s > step * 0.5)
    {
        out.push((along, last));
    }
    out
}

/// The distance from `(x, z)` to the segment from `a` to `b`, squared, and how far along it the
/// nearest point is (0..1).
fn to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let (q, t) = integra_math::plane::closest_on_segment(p, a, b);
    let (dx, dz) = (q[0] - p[0], q[1] - p[1]);
    (dx * dx + dz * dz, t)
}
