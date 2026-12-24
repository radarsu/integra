//! # integra-setpieces
//!
//! Set pieces as data. Generated land has a natural history and no human one: it says how the
//! water cut it, not who came by. A **book** (JSON) holds what may have happened there: **pieces**
//! (a wayside shrine, a charcoal burner's clearing, a toppled giant with its root pit), each saying
//! where on the land it makes sense and how its parts stand to one another, and **tales**, the
//! pieces that belong to one story, so a road tells one thing and not a sprinkle of everything.
//!
//! ```text
//! Land + road + Book + seed ─► tale ─► beats paced along the road ─► a site for each (scored on the land)
//!                              ─► parts laid out on its ground ─► Composition (things, trails, ground kept clear)
//! ```
//!
//! - **A reason to be there.** A piece's [`Site`] asks the land: the foot of a cliff, a shore, the
//!   outside of a bend (what a walker looks straight at), a crest seen from afar. A piece whose
//!   reason the land does not give is not placed.
//! - **Paced for a walker.** Beats come every so many *seconds* at the walker's speed ([`Pace`]),
//!   of different kinds ([`Beat`]): a landmark that calls from afar, waysides that are passed,
//!   hidden places found by leaving the road, nature's own vignettes, and quiet between them.
//! - **Parts that belong together.** Parts are laid out by relation ([`Lay`]): round the middle,
//!   along a row, beside another part, strewn about; facing the road, the water, the middle.
//! - **Engine and game.** Things are names in the game's words. The game says what each is (a prop
//!   of its scatter, a building of its settlement style, a kit), what blocks and what breaks.
//! - **Deterministic like the terrain.** Players collide with what is placed, so composing keeps to
//!   the simulation's math ([`integra_terrain::num`]) and draws from seeded streams of its own.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use integra_terrain::recipe::Niche;
use serde::{Deserialize, Serialize};

/// Everything that may be composed on a land: how it is paced, its pieces and its tales.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub pace: Pace,
    pub pieces: Vec<Piece>,
    pub tales: Vec<Tale>,
}

/// How a road is paced: what a walker meets, how often.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pace {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// How fast the walker goes, metres a second: what turns the seconds below into metres.
    pub walker: f32,
    /// Seconds between one wayside beat and the next, drawn anew for each.
    pub every: [f32; 2],
    /// How many landmarks, hidden places and natural vignettes a road has.
    pub landmarks: [u32; 2],
    pub hidden: [u32; 2],
    pub natural: [u32; 2],
}

/// What a piece is to whoever walks the road.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Beat {
    /// Seen from far along the road, calling the walker on.
    Landmark,
    /// Beside the road, passed.
    Wayside,
    /// Off the road, found by leaving it; its trail may lead there.
    Hidden,
    /// Nature's own: nobody made it.
    Natural,
}

/// One kind of place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub beat: Beat,
    pub site: Site,
    /// The ground it takes, metres round its middle: level enough for it (`max_slope`, rise over
    /// run, and `max_rise` metres across), kept clear of scatter and of other pieces.
    pub radius: f32,
    pub max_slope: f32,
    pub max_rise: f32,
    /// The most of it on one road.
    #[serde(default = "one")]
    pub most: u32,
    /// The kind of way (in the game's words) laid from the road to it, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trail: Option<String>,
    pub parts: Vec<Part>,
}

/// Where a piece makes sense.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// Metres from the road's middle, `[nearest, farthest]`.
    pub road: [f32; 2],
    /// The land's habitat there, as a scatter layer asks for it.
    #[serde(default)]
    pub niche: Niche,
    /// What it must be at, any of these (none: anywhere the rest allows).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<Near>,
    /// The least share of the road, over the metres `[from, to]` of it before the piece, from
    /// which its top (`height` metres over its ground) must be seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    #[serde(default)]
    pub faces: Faces,
}

/// How a piece must be seen from the road.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seen {
    pub height: f32,
    pub before: [f32; 2],
    pub share: f32,
}

/// A feature of the land.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Near {
    /// The foot of steep ground.
    CliffFoot,
    /// Beside standing or running water.
    Shore,
    /// The outside of a bend of the road: what a walker looks straight at.
    Bend,
    /// Ground standing over what lies round it.
    Crest,
    /// The edge of a wood.
    WoodEdge,
    /// Open ground among trees.
    Clearing,
}

/// The way something faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Faces {
    #[default]
    Road,
    /// Along the road, the way a walker goes.
    Along,
    Water,
    Downhill,
    /// The piece's middle (parts only), or away from it.
    Middle,
    Outward,
    /// Any way at all.
    Any,
}

/// Some of what stands in a piece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// What stands there, in the game's words, one drawn by weight for each.
    pub things: BTreeMap<String, f32>,
    pub lay: Lay,
    #[serde(default = "once")]
    pub count: [u32; 2],
    #[serde(default = "always")]
    pub chance: f32,
    #[serde(default)]
    pub faces: Faces,
    /// Degrees it is turned either way at random.
    #[serde(default)]
    pub turn: f32,
    #[serde(default = "full_size")]
    pub scale: [f32; 2],
    /// Metres kept between it and every other part.
    #[serde(default)]
    pub gap: f32,
    /// It lies on the water; anything else is never placed in it.
    #[serde(default)]
    pub floats: bool,
}

/// How a part's things are laid out in the piece's frame (+z the way the piece faces, +x to its
/// right), metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Lay {
    /// At a point of the frame.
    At([f32; 2]),
    /// Round the middle, `radius` out, over `arc` degrees centred on the front.
    Ring { radius: [f32; 2], arc: f32 },
    /// Evenly from one point to another.
    Row { from: [f32; 2], to: [f32; 2] },
    /// Beside the things of an earlier part.
    Beside { part: String, distance: [f32; 2] },
    /// Anywhere within `radius` of the middle, thickest at it.
    Strewn { radius: f32 },
    /// Along both sides of the piece's trail.
    Trail { every: f32, out: f32 },
}

/// The pieces of one story: what the road was for, and what became of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tale {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub weight: f32,
    /// Its pieces by weight.
    pub pieces: BTreeMap<String, f32>,
}

fn one() -> u32 {
    1
}
fn once() -> [u32; 2] {
    [1, 1]
}
fn always() -> f32 {
    1.0
}
fn full_size() -> [f32; 2] {
    [1.0, 1.0]
}
