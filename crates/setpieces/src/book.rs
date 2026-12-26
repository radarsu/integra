//! The book: everything that may be composed on a land, as data ([`Book`]), and what makes one
//! refused ([`Book::from_json`]).

use std::collections::BTreeMap;

use integra_terrain::num::max;
use integra_terrain::recipe::Niche;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Everything that may be composed on a land: how it is paced, the things and ways it is made of,
/// its pieces and its tales.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub pace: Pace,
    /// The room each thing takes, by its name (the game's word for it).
    pub things: BTreeMap<String, Body>,
    /// The ways laid from the road to a piece, by name (the game's word: a settlement's kind of road).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ways: BTreeMap<String, Way>,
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
    /// Seconds the longest road takes: every tale needs waysides enough for it.
    pub longest: f32,
    /// How large a thing must look to be noticed: its height over its distance (0.05: three metres
    /// at sixty). Under it nothing calls, and nothing hidden is given away.
    #[serde(default = "noticed")]
    pub notice: f32,
    /// Seconds between one wayside beat and the next, drawn anew for each.
    pub every: [f32; 2],
    /// The longest a walker goes, either way, with nothing of the tale coming in sight for the first
    /// time, seconds: what is quieter than that once every beat has its place is given one more.
    pub quiet: f32,
    /// The least landmarks a road has and the most: past the least, one more is looked for as long as
    /// they do not call along `calling` of it.
    pub landmarks: [u32; 2],
    /// The share of the road, walked either way, a landmark is to be in sight from.
    pub calling: f32,
    /// How many hidden places and natural vignettes a road has.
    pub hidden: [u32; 2],
    pub natural: [u32; 2],
}

/// The room a thing takes, at scale 1. What it is stays the game's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Its width (across its front), height and depth, metres: the foot it stands on, for what
    /// spreads over it (a tree, its trunk).
    pub size: [f32; 3],
    /// How far its crown spreads over that, metres from its middle: what of a tree is seen, and hides what
    /// is behind it (0: it is as wide as its foot all the way up).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub crown: f32,
    /// It faces only the quarters of the compass, and so does the whole piece it stands in: a
    /// building a settlement places ([`crate::Thing::quarter`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub square: bool,
    /// The road may run through it (a gate, a rope across the way): only such a thing ever stands
    /// over the road.
    #[serde(default, skip_serializing_if = "is_false")]
    pub spans: bool,
    /// In a part that `floats` it stands on the bed under the water, not on the water (a gate out in a
    /// lake): the depth it bears, metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wades: Option<f32>,
    /// How far at most the ground may rise under it, metres, where a quarter of its height is more: on a
    /// slope it stands on the lowest of it, let into the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sinks: Option<f32>,
    /// Metres round it kept clear of scatter; none: a quarter of its height, 0.4 to 3 m (a tall
    /// thing needs room for the crowns beside it, a stone has ferns against it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<f32>,
}

/// A kind of way laid from the road to a piece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Way {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Metres across.
    pub width: f32,
    /// The steepest it climbs, rise over run.
    pub grade: f32,
}

/// What a piece is to whoever walks the road.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Beat {
    /// Seen from far along the road, calling the walker on.
    Landmark,
    /// Beside the road, passed.
    Wayside,
    /// Off the road and out of its sight, found by leaving it; its trail may lead there.
    Hidden,
    /// Nature's own: nobody made it.
    Natural,
}

impl Beat {
    pub const ALL: [Beat; 4] = [Beat::Landmark, Beat::Wayside, Beat::Hidden, Beat::Natural];

    /// Its name, as a book writes it.
    pub fn name(self) -> &'static str {
        match self {
            Beat::Landmark => "landmark",
            Beat::Wayside => "wayside",
            Beat::Hidden => "hidden",
            Beat::Natural => "natural",
        }
    }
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
    /// run, and `max_rise` metres across) and kept clear of other pieces.
    pub radius: f32,
    pub max_slope: f32,
    pub max_rise: f32,
    /// Metres round its middle kept clear of all scatter (a clearing, ragged at its rim). None:
    /// only what its things and its trail take, so the wood comes up to them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub open: f32,
    /// The most of it on one road.
    #[serde(default = "one")]
    pub most: u32,
    /// The kind of way ([`Book::ways`]) laid from the road to it, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trail: Option<String>,
    /// What stands there, in the order it is laid out: the first is its heart, which its trail
    /// leads to.
    pub parts: Vec<Part>,
}

impl Piece {
    /// The tallest of what is always there, metres.
    pub(crate) fn tall(&self, book: &Book) -> f32 {
        self.parts
            .iter()
            .filter(|p| p.chance >= 1.0)
            .fold(0.0, |m, p| max(m, p.things.keys().fold(0.0, |m, t| max(m, book.things[t].size[1])) * p.scale[1]))
    }

    /// Whether some of it may be over water: a shore's piece need not be dry all round.
    pub(crate) fn wades(&self) -> bool {
        self.site.near.contains(&Near::Shore) || self.parts.iter().any(|p| p.floats)
    }
}

/// Where a piece makes sense.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// Metres from the road's middle, `[nearest, farthest]`.
    pub road: [f32; 2],
    /// The stretch of the road it may be on, shares of its length from its first end to its
    /// second (a rest house halfway).
    #[serde(default = "whole")]
    pub along: [f32; 2],
    /// The land's habitat there, as a scatter layer asks for it.
    #[serde(default)]
    pub niche: Niche,
    /// What it must be at, any of these (none: anywhere the rest allows).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<Near>,
    /// From how much of the road it must be seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    #[serde(default)]
    pub faces: Faces,
}

/// How a piece must be seen from the road: its top, `height` metres over its ground, from at least
/// `share` of the road over the metres `before` (`[from, to]`) one comes to it, walking either way.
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
    /// Ground closed in on most sides: a cove, a side valley's end.
    Hollow,
    /// Where the steep ground either side comes closest to the road.
    Narrows,
    /// The top of the road's climb.
    Pass,
    /// The edge of a wood.
    WoodEdge,
    /// Open ground among trees.
    Clearing,
}

impl Near {
    pub const ALL: [Near; 9] = [
        Near::CliffFoot,
        Near::Shore,
        Near::Bend,
        Near::Crest,
        Near::Hollow,
        Near::Narrows,
        Near::Pass,
        Near::WoodEdge,
        Near::Clearing,
    ];

    /// What it is, to put in a sentence.
    pub fn said(self) -> &'static str {
        match self {
            Near::CliffFoot => "a cliff's foot",
            Near::Shore => "a shore",
            Near::Bend => "the outside of a bend",
            Near::Crest => "a crest",
            Near::Hollow => "a hollow",
            Near::Narrows => "the narrows",
            Near::Pass => "the road's pass",
            Near::WoodEdge => "a wood's edge",
            Near::Clearing => "a clearing",
        }
    }
}

/// The way something faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Faces {
    /// The nearest of the road.
    #[default]
    Road,
    /// Along the road, from its first end to its second.
    Along,
    /// The nearest water (the road, where there is none near).
    Water,
    /// The way the ground falls (the road, where it is level).
    Downhill,
    /// Any way at all; something long lies the way the ground is most even.
    Any,
    /// The way its piece faces (parts only).
    Front,
    /// The piece's middle, or away from it (parts only).
    Middle,
    Outward,
    /// Square to the row or the trail it is laid along (parts only): a fence's panel, a lantern
    /// beside a path (which faces the path).
    Row,
}

/// Some of what stands in a piece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// What stands there ([`Book::things`]), one drawn by weight for each.
    pub things: BTreeMap<String, f32>,
    pub lay: Lay,
    /// How many are laid. Fewer than the first number standing (no room, no ground), and a part
    /// that is always there gives its piece up at that site; one with a `chance` is left out.
    #[serde(default = "once")]
    pub count: [u32; 2],
    /// The chance that the part is there at all.
    #[serde(default = "always")]
    pub chance: f32,
    /// The chance of each of its things to be gone (a fence with gaps in it).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub missing: f32,
    #[serde(default = "front")]
    pub faces: Faces,
    /// Degrees it is turned either way at random.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turn: f32,
    /// Metres it is moved any way at random.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub loose: f32,
    #[serde(default = "full_size")]
    pub scale: [f32; 2],
    /// Metres kept between each of its things and everything else that stands.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gap: f32,
    /// It lies on the water, or stands in it ([`Body::wades`]); anything else is never placed in it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub floats: bool,
}

/// How a part's things are laid out in the piece's frame, metres: +z the way the piece faces, +x
/// to the right of whoever looks at it from there (one side or the other at random: every piece
/// is laid out as it is written or as in a mirror).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Lay {
    /// At a point of the frame.
    At([f32; 2]),
    /// Round the middle, `radius` out, over `arc` degrees centred on the front.
    Ring { radius: [f32; 2], arc: f32 },
    /// Evenly from one point to another.
    Row { from: [f32; 2], to: [f32; 2] },
    /// Beside the things of an earlier part, `distance` metres from their edge.
    Beside { part: String, distance: [f32; 2] },
    /// Anywhere within `radius` of the middle, thickest at it.
    Strewn { radius: f32 },
    /// Along both sides of the piece's trail, `every` so many metres, `out` from its middle.
    Trail { every: f32, out: f32 },
    /// Over the piece's trail, `every` so many metres of it from the piece down: the gates its way
    /// passes under, each of which must span it ([`Body::spans`]).
    Over { every: f32 },
    /// Where the piece's trail leaves the road, `out` from its middle, one side after the other:
    /// what tells whoever passes that something is up there.
    Mouth { out: f32 },
}

/// The pieces of one story: what the road was for, and what became of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tale {
    pub name: String,
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub weight: f32,
    /// The roads it is told on, any of these words ([`crate::Scene::words`]: the game's for a road's
    /// kind of land, its season, its ends); none: any road.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<String>,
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
fn whole() -> [f32; 2] {
    [0.0, 1.0]
}
fn noticed() -> f32 {
    0.05
}
fn front() -> Faces {
    Faces::Front
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_false(v: &bool) -> bool {
    !*v
}

/// The largest a piece may be, metres round its middle: larger is a settlement's work.
pub const MOST_RADIUS: f32 = 40.0;

impl Book {
    /// Read a book, refusing one that makes no sense with a sentence saying what and where.
    pub fn from_json(text: &str) -> Result<Book, String> {
        let book: Book = serde_json::from_str(text).map_err(|e| e.to_string())?;
        book.validate()?;
        Ok(book)
    }

    /// [`Book::from_json`] of JSON read already (a book patched, or gathered from several files).
    pub fn from_value(value: Value) -> Result<Book, String> {
        let book: Book = serde_json::from_value(value).map_err(|e| e.to_string())?;
        book.validate()?;
        Ok(book)
    }

    /// The index of a piece by name.
    pub fn piece(&self, name: &str) -> Option<usize> {
        self.pieces.iter().position(|p| p.name == name)
    }

    fn validate(&self) -> Result<(), String> {
        self.pace.validate()?;
        for (name, body) in &self.things {
            let at = |field: &str| format!("thing `{name}`: {field}");
            for (k, axis) in ["width", "height", "depth"].iter().enumerate() {
                positive(&at(&format!("size's {axis}")), body.size[k])?;
            }
            least(&at("crown"), body.crown, 0.0)?;
            if let Some(room) = body.room {
                least(&at("room"), room, 0.0)?;
            }
            if let Some(sinks) = body.sinks {
                least(&at("sinks"), sinks, 0.0)?;
            }
            if let Some(deep) = body.wades {
                positive(&at("wades"), deep)?;
            }
        }
        for (name, way) in &self.ways {
            positive(&format!("way `{name}`: width"), way.width)?;
            positive(&format!("way `{name}`: grade"), way.grade)?;
        }
        unique("piece", self.pieces.iter().map(|p| &p.name))?;
        for piece in &self.pieces {
            piece.validate(self)?;
        }
        if self.tales.is_empty() {
            return Err("the book tells no tale: give `tales` at least one".into());
        }
        unique("tale", self.tales.iter().map(|t| &t.name))?;
        for tale in &self.tales {
            tale.validate(self)?;
        }
        Ok(())
    }
}

impl Pace {
    fn validate(&self) -> Result<(), String> {
        positive("pace.walker", self.walker)?;
        positive("pace.longest", self.longest)?;
        positive("pace.notice", self.notice)?;
        ordered("pace.every", self.every)?;
        positive("pace.every", self.every[0])?;
        positive("pace.quiet", self.quiet)?;
        if !(0.0..=1.0).contains(&self.calling) {
            return Err(format!("pace.calling is {}, not a share of the road, 0 to 1", self.calling));
        }
        for (name, n) in [("landmarks", self.landmarks), ("hidden", self.hidden), ("natural", self.natural)] {
            counts(&format!("pace.{name}"), n)?;
        }
        Ok(())
    }

    /// The waysides the longest road is sure to want: one every so often at the slowest.
    fn waysides(&self) -> u32 {
        (self.longest / self.every[1]).floor() as u32
    }
}

impl Piece {
    fn validate(&self, book: &Book) -> Result<(), String> {
        let name = &self.name;
        let at = |field: &str| format!("piece `{name}`: {field}");
        positive(&at("radius"), self.radius)?;
        if self.radius > MOST_RADIUS {
            return Err(format!("{} is {} m: at most {MOST_RADIUS}", at("radius"), self.radius));
        }
        positive(&at("max_slope"), self.max_slope)?;
        positive(&at("max_rise"), self.max_rise)?;
        least(&at("open"), self.open, 0.0)?;
        if self.most == 0 {
            return Err(format!("{} is 0: it would never stand", at("most")));
        }
        self.site.validate(name, self.beat)?;
        if let Some(way) = &self.trail
            && !book.ways.contains_key(way)
        {
            return Err(format!(
                "{} `{way}` is no way of the book's (`ways`: {})",
                at("trail"),
                listed(book.ways.keys())
            ));
        }
        if self.parts.is_empty() {
            return Err(format!("{} is empty: nothing would stand there", at("parts")));
        }
        for (k, part) in self.parts.iter().enumerate() {
            if self.parts[..k].iter().any(|p| p.name == part.name) {
                return Err(format!("piece `{name}` has two parts called `{}`", part.name));
            }
            part.validate(book, self, &self.parts[..k])?;
        }
        let heart = &self.parts[0];
        if heart.chance < 1.0 {
            return Err(format!(
                "piece `{name}`: its first part `{}` is its heart, and must always be there (its chance is {})",
                heart.name, heart.chance
            ));
        }
        Ok(())
    }
}

impl Site {
    fn validate(&self, piece: &str, beat: Beat) -> Result<(), String> {
        let at = |field: &str| format!("piece `{piece}`: site.{field}");
        ordered(&at("road"), self.road)?;
        least(&at("road"), self.road[0], 0.0)?;
        positive(&at("road's farthest"), self.road[1])?;
        ordered(&at("along"), self.along)?;
        fraction(&at("along"), self.along[0])?;
        fraction(&at("along"), self.along[1])?;
        let n = &self.niche;
        for (field, band) in [
            ("moisture", n.moisture),
            ("slope", n.slope),
            ("height", n.height),
            ("above", n.above),
            ("shore", n.shore),
            ("drained", n.drained),
        ] {
            if let Some(b) = band
                && !(b.iter().all(|v| v.is_finite()) && b[0] <= b[1] && b[1] <= b[2] && b[2] <= b[3])
            {
                return Err(format!(
                    "{} must be [from, full, until, to] in order, is {b:?}",
                    at(&format!("niche.{field}"))
                ));
            }
        }
        for (k, near) in self.near.iter().enumerate() {
            if self.near[..k].contains(near) {
                return Err(format!("{} names {} twice", at("near"), near.said()));
            }
        }
        match &self.seen {
            Some(seen) => {
                positive(&at("seen.height"), seen.height)?;
                ordered(&at("seen.before"), seen.before)?;
                least(&at("seen.before"), seen.before[0], 0.0)?;
                positive(&at("seen.before's farthest"), seen.before[1])?;
                fraction(&at("seen.share"), seen.share)?;
            }
            None if beat == Beat::Landmark => {
                return Err(format!(
                    "piece `{piece}` is a landmark that need not be seen: give site.seen its height, from how far before it and from what share of the road"
                ));
            }
            None => {}
        }
        if matches!(self.faces, Faces::Front | Faces::Middle | Faces::Outward | Faces::Row) {
            return Err(format!("{} is a way only a part may face", at("faces")));
        }
        Ok(())
    }
}

impl Part {
    fn validate(&self, book: &Book, piece: &Piece, earlier: &[Part]) -> Result<(), String> {
        let at = |field: &str| format!("piece `{}`, part `{}`: {field}", piece.name, self.name);
        if self.things.is_empty() {
            return Err(format!("{} is empty", at("things")));
        }
        for (thing, &weight) in &self.things {
            if !book.things.contains_key(thing) {
                return Err(format!("{} names `{thing}`, whose size the book does not give (`things`)", at("things")));
            }
            positive(&at(&format!("things.{thing}")), weight)?;
        }
        counts(&at("count"), self.count)?;
        if self.count[1] == 0 {
            return Err(format!("{} is none at all", at("count")));
        }
        fraction(&at("chance"), self.chance)?;
        if self.chance <= 0.0 {
            return Err(format!("{} is 0: it would never be there", at("chance")));
        }
        fraction(&at("missing"), self.missing)?;
        least(&at("turn"), self.turn, 0.0)?;
        least(&at("loose"), self.loose, 0.0)?;
        least(&at("gap"), self.gap, 0.0)?;
        ordered(&at("scale"), self.scale)?;
        positive(&at("scale"), self.scale[0])?;
        let mut reach = 0.0f32;
        let far = |p: [f32; 2]| (p[0] * p[0] + p[1] * p[1]).sqrt();
        for v in match &self.lay {
            Lay::At(p) => vec![p[0], p[1]],
            Lay::Ring { radius, arc } => vec![radius[0], radius[1], *arc],
            Lay::Row { from, to } => vec![from[0], from[1], to[0], to[1]],
            Lay::Beside { distance, .. } => distance.to_vec(),
            Lay::Strewn { radius } => vec![*radius],
            Lay::Trail { every, out } => vec![*every, *out],
            Lay::Over { every } => vec![*every],
            Lay::Mouth { out } => vec![*out],
        } {
            if !v.is_finite() {
                return Err(format!("{} must be of finite numbers, is {:?}", at("lay"), self.lay));
            }
        }
        match &self.lay {
            Lay::At(p) => reach = far(*p),
            Lay::Ring { radius, arc } => {
                ordered(&at("lay.ring.radius"), *radius)?;
                least(&at("lay.ring.radius"), radius[0], 0.0)?;
                positive(&at("lay.ring.arc"), *arc)?;
                if *arc > 360.0 {
                    return Err(format!("{} is {arc} degrees: at most 360", at("lay.ring.arc")));
                }
                reach = radius[1];
            }
            Lay::Row { from, to } => reach = max(far(*from), far(*to)),
            Lay::Beside { part, distance } => {
                if !earlier.iter().any(|p| p.name == *part) {
                    return Err(format!(
                        "{} is beside `{part}`, which is no earlier part of its piece ({})",
                        at("lay"),
                        listed(earlier.iter().map(|p| &p.name))
                    ));
                }
                ordered(&at("lay.beside.distance"), *distance)?;
                least(&at("lay.beside.distance"), distance[0], 0.0)?;
            }
            Lay::Strewn { radius } => {
                positive(&at("lay.strewn.radius"), *radius)?;
                reach = *radius;
            }
            Lay::Trail { .. } | Lay::Over { .. } | Lay::Mouth { .. } if piece.trail.is_none() => {
                return Err(format!("{} is by the piece's trail, and it has none (`trail`)", at("lay")));
            }
            Lay::Trail { every, out } => {
                positive(&at("lay.trail.every"), *every)?;
                positive(&at("lay.trail.out"), *out)?;
            }
            Lay::Over { every } => {
                positive(&at("lay.over.every"), *every)?;
                if let Some(thing) = self.things.keys().find(|t| !book.things[*t].spans) {
                    return Err(format!("{} is over the trail, and `{thing}` does not span it (`spans`)", at("lay")));
                }
            }
            Lay::Mouth { out } => positive(&at("lay.mouth.out"), *out)?,
        }
        // What floats lies as far out as the water is.
        if reach > piece.radius && !self.floats {
            return Err(format!(
                "{} reaches {reach} m from the middle, outside the {} m of ground its piece takes (`radius`)",
                at("lay"),
                piece.radius
            ));
        }
        if self.faces == Faces::Row
            && !matches!(self.lay, Lay::Row { .. } | Lay::Trail { .. } | Lay::Over { .. } | Lay::Mouth { .. })
        {
            return Err(format!("{} is `row`, and it is laid along neither a row nor a trail", at("faces")));
        }
        Ok(())
    }
}

impl Tale {
    fn validate(&self, book: &Book) -> Result<(), String> {
        let name = &self.name;
        positive(&format!("tale `{name}`: weight"), self.weight)?;
        let mut of = [0u32; Beat::ALL.len()];
        for (piece, &weight) in &self.pieces {
            let Some(k) = book.piece(piece) else {
                return Err(format!("tale `{name}` is told with `{piece}`, which is no piece of the book's"));
            };
            positive(&format!("tale `{name}`: the weight of `{piece}`"), weight)?;
            of[book.pieces[k].beat as usize] += book.pieces[k].most;
        }
        let pace = &book.pace;
        for (beat, wants, why) in [
            (Beat::Landmark, pace.landmarks[0].max(pace.landmarks[1].min(1)), "pace.landmarks"),
            (Beat::Wayside, pace.waysides(), "pace.longest at one every pace.every"),
            (Beat::Hidden, pace.hidden[0], "pace.hidden"),
            (Beat::Natural, pace.natural[0], "pace.natural"),
        ] {
            let has = of[beat as usize];
            if has < wants {
                return Err(format!(
                    "tale `{name}` has too few {} pieces: a road wants {wants} ({why}), and all of them together stand at most {has} times (`most`)",
                    beat.name()
                ));
            }
        }
        Ok(())
    }
}

fn positive(what: &str, x: f32) -> Result<(), String> {
    if x.is_finite() && x > 0.0 { Ok(()) } else { Err(format!("{what} must be over 0, is {x}")) }
}
fn least(what: &str, x: f32, low: f32) -> Result<(), String> {
    if x.is_finite() && x >= low { Ok(()) } else { Err(format!("{what} must be at least {low}, is {x}")) }
}
fn fraction(what: &str, x: f32) -> Result<(), String> {
    if (0.0..=1.0).contains(&x) { Ok(()) } else { Err(format!("{what} must be within 0..1, is {x}")) }
}
fn ordered(what: &str, r: [f32; 2]) -> Result<(), String> {
    if r[0].is_finite() && r[1].is_finite() && r[0] <= r[1] {
        Ok(())
    } else {
        Err(format!("{what} must be [low, high] with low <= high, is {r:?}"))
    }
}
fn counts(what: &str, n: [u32; 2]) -> Result<(), String> {
    if n[0] <= n[1] { Ok(()) } else { Err(format!("{what} must be [fewest, most] in order, is {n:?}")) }
}
fn unique<'a>(what: &str, names: impl Iterator<Item = &'a String>) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(format!("the book has two {what}s called `{name}`"));
        }
    }
    Ok(())
}
fn listed<'a>(names: impl Iterator<Item = &'a String>) -> String {
    let all: Vec<&str> = names.map(String::as_str).collect();
    if all.is_empty() { "none".into() } else { all.join(", ") }
}
