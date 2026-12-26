//! # integra-setpieces
//!
//! Set pieces as data. Generated land has a natural history and no human one: it says how the
//! water cut it, not who came by. A **book** (JSON, [`Book`]) holds what may have happened there:
//! **pieces** (a wayside shrine, a charcoal burner's clearing, a toppled giant with its root pit),
//! each saying where on the land it makes sense and how its parts stand to one another, and
//! **tales**, the pieces that belong to one story, so a road tells one thing and not a sprinkle of
//! everything.
//!
//! ```text
//! Scene (land, growth, road) + Book + seed ─► tale ─► beats paced along the road ─► a site for each (scored on the land)
//!                              ─► its trail, its parts laid out on its ground ─► Composition (things, trails, ground kept clear)
//! ```
//!
//! - **A reason to be there.** A piece's [`Site`] asks the land: the foot of a cliff, a shore, the
//!   outside of a bend (what a walker looks straight at), a crest seen from afar. A piece whose
//!   reason the land does not give is not placed: its beat goes to the next that fits.
//! - **Paced for a walker.** Beats come every so many *seconds* at the walker's speed ([`Pace`]),
//!   of different kinds ([`Beat`]): a landmark that calls from afar, waysides that are passed,
//!   hidden places found by leaving the road, nature's own vignettes, and quiet between them.
//! - **Parts that belong together.** Parts are laid out by relation ([`Lay`]): round the middle,
//!   along a row, beside another part, strewn about; facing the road, the water, the middle.
//! - **Engine and game.** Things are names in the game's words. The game says what each is (a prop
//!   of its scatter, a building of its settlement style, a kit), what blocks and what breaks; the
//!   book says only how much room each takes ([`Body`]).
//! - **Deterministic like the terrain.** Players collide with what is placed, so composing keeps to
//!   the simulation's math ([`integra_terrain::num`]) and draws from seeded streams of its own: one
//!   for each beat, piece, part and thing, so a piece added to a tale changes only the beats it wins.
//!
//! # How a game stands what is composed
//!
//! [`compose`] runs between shaping the land and scattering its props, once the game has chosen
//! what the road needs (its camps, its marks: [`Scene::reserved`]):
//!
//! ```text
//! land ─► the game's sites ─► scatter(reserved) ─► compose ─► scatter(reserved + Composition::clear) ─► things stood
//! ```
//!
//! The first scatter tells it where the woods are (the clearings among them, what hides behind them);
//! the second is the same scatter but for the ground kept clear. Then each [`Thing`] is one of:
//!
//! - **a scatter prop**: `Props::plant(recipe, layer, [[x, y, z, scale, turn]])`, in any way it faces;
//! - **a building or furnishing of a settlement**: `Spot { at: [x, z], facing: thing.quarter(), size:
//!   its body's width and depth }`, `loose` where it has no foundation. Such a thing is [`Body::square`] in the book: it and
//!   its whole piece are laid out on the quarters of the compass, so nothing is turned out of its
//!   place by the rounding;
//! - **a kit of the game's own**, at [`Thing::at`], turned [`Thing::turn`] about +Y.
//!
//! and each [`Trail`] a settlement's road, `Route { road: trail.way, through: trail.through, .. }`, or a
//! strip the game paints itself. A settlement grades the ground along its routes and under its
//! buildings: read the ground's height again for what stands beside them. More, and how to look at a
//! book on a land: `docs/architecture/setpieces.md`.

#![forbid(unsafe_code)]

mod book;
mod compose;
mod draw;
mod ground;
mod lay;
mod sight;
mod site;
mod trail;

#[cfg(test)]
mod tests;

pub use book::{Beat, Body, Book, Faces, Lay, MOST_RADIUS, Near, Pace, Part, Piece, Seen, Site, Tale, Way};
pub use sight::Sight;

use integra_terrain::num::max;
use integra_terrain::{Clearing, Frame, Grid, Land, Props};
use serde::{Deserialize, Serialize};

/// Where a composition is made.
pub struct Scene<'a> {
    pub land: &'a Land,
    /// What grows and lies there, as it would without anything composed: woods make edges and
    /// clearings and close views.
    pub growth: &'a Props,
    /// The road's middle, `[x, z]`, over the stretch that is walked: from its first end to its second.
    pub road: &'a [[f32; 2]],
    /// How wide it is, shoulders and all, metres: nothing stands in it but what spans it.
    pub width: f32,
    /// Ground that is taken (camps, marks, ways in): nothing stands in it and no trail crosses it.
    pub reserved: &'a [Clearing],
    /// What the road is, in the game's words: which tales may be told on it ([`Tale::on`]).
    pub words: &'a [&'a str],
}

/// What a road tells: the places along it, what stands in them, the trails to them, and the
/// ground they need free. Plain data any serde format carries.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Composition {
    /// The tale told, by name; none where the book has none for such a road.
    pub tale: Option<String>,
    /// In the order they are come to from the road's first end.
    pub places: Vec<Place>,
    pub things: Vec<Thing>,
    pub trails: Vec<Trail>,
    /// Discs to keep clear of scatter, `[x, z, radius]` ([`Composition::clearings`],
    /// [`Composition::mark`]).
    pub clear: Vec<[f32; 3]>,
    /// The views of its landmarks kept open through what grows ([`Composition::open`]).
    pub sights: Vec<Sight>,
    /// The share of the road from which a landmark is in sight ahead, walked the worse way.
    pub called: f32,
    /// The tale's pieces that stand nowhere, and why.
    pub missed: Vec<Missed>,
    /// Tales drawn before this one that the land could not tell as well.
    pub untold: Vec<String>,
}

/// A piece where it stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub piece: String,
    pub beat: Beat,
    /// Its middle on the ground, world metres.
    pub at: [f32; 3],
    /// The way it faces, as [`Thing::turn`].
    pub turn: f32,
    pub radius: f32,
    /// Metres along the road to the point of it nearest, and how far off that is.
    pub along: f32,
    pub off: f32,
    /// How good a site it is, 0..1, and what for.
    pub score: f32,
    pub why: Vec<Reason>,
}

/// One thing standing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thing {
    /// What, in the game's words ([`Book::things`]).
    pub name: String,
    /// Index into [`Composition::places`], and the part of the piece it is.
    pub place: usize,
    pub part: String,
    /// Its foot, world metres: the middle of it, at the lowest ground under it (so no edge of it
    /// hangs in the air), or on the water it lies on.
    pub at: [f32; 3],
    /// How far it is turned about +Y, of a full turn, 0..1: facing +Z at 0, +X at a quarter.
    pub turn: f32,
    pub scale: f32,
}

impl Thing {
    /// The quarter turn it faces (0 +Z, 1 +X, 2 -Z, 3 -X), as a settlement's `Spot::facing`:
    /// exact for a [`Body::square`] thing, the nearest for any other.
    pub fn quarter(&self) -> u8 {
        (self.turn * 4.0).round() as u8 & 3
    }

    /// The way it faces, a unit `[x, z]`.
    pub fn front(&self) -> [f32; 2] {
        let (sin, cos) = integra_terrain::num::sin_cos_turns(self.turn);
        [sin, cos]
    }
}

/// A trail laid to a place from the road, or from a trail that leads to another on its way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trail {
    /// Index into [`Composition::places`].
    pub place: usize,
    /// The kind of way, in the game's words ([`Book::ways`]).
    pub way: String,
    pub width: f32,
    /// The points it passes, `[x, z]`, from the middle of the road or of the trail it forks from.
    pub through: Vec<[f32; 2]>,
}

/// Why a place is where it is, each with how much it is so, 0..1 but where it says.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    /// The feature of the land it is at.
    Near(Near, f32),
    /// The habitat it asks for.
    Niche(f32),
    /// The share of the road before it that sees it.
    Seen(f32),
    /// The share of the road past it that does not.
    Hidden(f32),
    /// How near where the pace wanted a beat.
    Paced(f32),
    /// How level its ground is (1: as a floor).
    Level(f32),
    /// Its trail's length, metres.
    Trail(f32),
}

/// A piece of the tale that stands nowhere.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Missed {
    pub piece: String,
    pub beat: Beat,
    pub why: Miss,
}

/// Why a piece could not stand: what stopped the site that came nearest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Miss {
    /// No free ground within its band of the road.
    Ground,
    /// None of it in its habitat.
    Niche,
    /// None of that at any feature it asks for.
    Near,
    /// None of that level enough, or beside the road rather than over it or under it.
    Level,
    /// The ground that suits it was taken, or lay where no beat was wanted.
    Crowded,
    /// It would be seen from only this share of the road.
    Unseen(f32),
    /// It would be seen from as much as this share of the road.
    Exposed(f32),
    /// It would stand before a landmark where the road shows that.
    Hiding,
    /// No trail within its grade led to it.
    Way,
    /// This part of it found no place to stand.
    Part(String),
    /// Nothing: its beats went to others.
    Spare,
}

impl Miss {
    /// The one of two that came nearer to standing.
    fn or(self, other: Miss) -> Miss {
        let rank = |m: &Miss| match m {
            Miss::Ground => 0,
            Miss::Niche => 1,
            Miss::Near => 2,
            Miss::Level => 3,
            Miss::Crowded => 4,
            Miss::Unseen(_) | Miss::Exposed(_) | Miss::Hiding => 5,
            Miss::Way => 6,
            Miss::Part(_) => 7,
            Miss::Spare => 8,
        };
        match (&self, &other) {
            (Miss::Unseen(a), Miss::Unseen(b)) => Miss::Unseen(max(*a, *b)),
            _ if rank(&other) > rank(&self) => other,
            _ => self,
        }
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let percent = |v: f32| (v * 100.0).round();
        match *self {
            Reason::Near(near, v) => write!(f, "at {} ({v:.2})", near.said()),
            Reason::Niche(v) => write!(f, "in its habitat ({v:.2})"),
            Reason::Seen(v) => write!(f, "seen from {}% of the road before it", percent(v)),
            Reason::Hidden(v) => write!(f, "out of sight from {}% of the road past it", percent(v)),
            Reason::Paced(v) => write!(f, "where a beat was wanted ({v:.2})"),
            Reason::Level(v) => write!(f, "on level ground ({v:.2})"),
            Reason::Trail(v) => write!(f, "{v:.0} m by trail"),
        }
    }
}

impl std::fmt::Display for Miss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Miss::Ground => write!(f, "no free ground as far from the road as it asks"),
            Miss::Niche => write!(f, "none of that ground is its habitat"),
            Miss::Near => write!(f, "nothing it asks to be at is there"),
            Miss::Level => write!(f, "no such ground is level enough, or beside the road"),
            Miss::Crowded => write!(f, "such ground was taken, or lay where no beat was wanted"),
            Miss::Unseen(v) => write!(f, "seen from {:.0}% of the road at most", v * 100.0),
            Miss::Exposed(v) => write!(f, "seen from {:.0}% of the road past it", v * 100.0),
            Miss::Hiding => write!(f, "it would hide a landmark"),
            Miss::Way => write!(f, "no trail within its grade leads there"),
            Miss::Part(part) => write!(f, "no room for its {part}"),
            Miss::Spare => write!(f, "its beats went to others"),
        }
    }
}

/// Compose a tale of `book` along the road of `scene`: the same scene, book and seed give the same
/// composition on every machine. A road no tale may be told on, or of no length, has none.
///
/// `book` is one [`Book::from_json`] accepted.
pub fn compose(scene: &Scene, book: &Book, seed: u64) -> Composition {
    compose::compose(scene, book, seed)
}

impl Composition {
    /// The ground kept clear, as the scatter takes it ([`Land::scatter`]).
    pub fn clearings(&self) -> impl Iterator<Item = Clearing> + '_ {
        self.clear.iter().map(|&[x, z, radius]| Clearing { x, z, radius })
    }

    /// Mark the ground kept clear on `grid`, a grid of `frame` ([`Land::scatter_avoiding`]'s
    /// `blocked`): cheaper than [`Composition::clearings`] on a road of many places, as the scatter
    /// tests every prop against every disc. A layer that keeps `settled` metres off what a town
    /// built keeps them off this too.
    pub fn mark(&self, frame: Frame, grid: &mut Grid<bool>) {
        for &[x, z, radius] in &self.clear {
            let (i0, j0) = frame.nearest(x - radius, z - radius);
            let (i1, j1) = frame.nearest(x + radius, z + radius);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let [a, b] = frame.position(i, j);
                    if (a - x) * (a - x) + (b - z) * (b - z) <= radius * radius {
                        grid.set(i, j, true);
                    }
                }
            }
        }
    }
}
