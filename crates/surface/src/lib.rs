//! What a surface is made of: the procedural dressings a renderer draws a face with (integra-render's
//! `dress.wgsl`), named once, here, for everything that picks one: a game's scenery boxes
//! (integra-kernel's `SceneryBox`), a town's materials (integra-settlement), the renderer's boxes
//! and building meshes. Content names a [`Pattern`] by its lowercase name (`"masonry"`); a name
//! that is not one fails where the content is read, never falls back to some other look.
//!
//! **One standard.** Every dressing is drawn to the same standard, so that a wall, a crag and a
//! cliff side by side read as one world at every distance (`dress.wgsl` says how each is built):
//!
//! - **macro**: tone clouds and hue over metres, in the face's own plane;
//! - **pieces**: the construction or the fracture at the pattern's module (stones, boards, blocks,
//!   courses), each its own tone and lean;
//! - **joints**: joints and cracks as lines of a width in metres, filtered over the pixel, the
//!   piece's edge rounding down into them;
//! - **micro**: grain and crystals in absolute metres, down to millimetres, faded only where they
//!   shrink below a pixel. Never scaled with the module: a big module must not become an enlarged
//!   blur up close;
//! - **weather**: stains, damp, moss and lichen by how the face is turned, scaled by its wear.
//!
//! **Weathering.** Over the dressing go the layers of where the surface stands and how old it is
//! ([`Weathering`]): each building and piece its own tone, value and age within the material's
//! colour; worn arrises; dirt and damp rising from the foot; moss and lichen on faces turned up or
//! away from the sun, or bleaching on those turned to it and sand drifted against the foot; drips
//! under sills and eaves. Their strengths are data: a town's own (its climate's look) and, where a
//! material weathers differently, that material's ([`WeatheringPatch`]), never constants of a
//! renderer.
//!
//! Natural ground drawn in world space (terrain, dug matter) is dressed with the same dressings,
//! seen along each axis, so the rock of a cliff is the rock of a box of [`Pattern::Rock`].
//! integra-render's `materials_hold_the_standard` checks every dressed pattern, on boxes, on
//! building meshes and on the ground, for detail at arm's length.

use integra_math::color;
use serde::{Deserialize, Serialize};

/// A procedural surface, drawn in the frame of the face it is on: a box's (joints line up with
/// its edges), a building mesh's face (courses from its lowest edge: tiles from the eaves) or,
/// on the ground, world space seen along each axis. What tops, sides and undersides of that
/// construction look like. Its `u32` value is what the renderer's shaders read.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pattern {
    /// A faint metre grid on boxes large enough to be level geometry (small ones stay plain): a
    /// blocking-out aid, not a finished look.
    #[default]
    Grid = 0,
    /// A flat, untextured surface (lacquer, a lamp's glow).
    Plain = 1,
    /// Fitted rectangular flags on top inside a kerb of edge stones, coursed stone on the sides.
    Paving = 2,
    /// Dressed stone: coursed ashlar on the sides, cut blocks on top.
    Masonry = 3,
    /// Boards along the box's longer side, with grain and staggered butt joints.
    Planks = 4,
    /// Natural rock, fractured into blocks a module across (beds, wider than tall, on the
    /// sides), cracked between them, grained and flecked down to the pixel; lichen on top. The
    /// rock of cliffs and outcrops too.
    Rock = 5,
    /// A paper screen: slender bars in a grid fitted to each face, inside a frame, the paper
    /// between them in the box's colour and the bars a darker wood; only the paper glows
    /// (`emissive`), as a lit room behind it. The module is the bars' spacing across.
    Lattice = 6,
    /// Lime plaster: troweled in clouds of tone and short arcs, sandy up close, hairline cracks
    /// in places, rain streaks under what is above it and damp at its foot. The module is unused.
    Plaster = 7,
    /// Roof tiles in courses from the eaves up: concave pans with a round cap over each joint,
    /// each course lapping over the next with its shadow under it, lichen in the pans; on a
    /// building mesh's upright faces (an eave's front), the bottom course's ends: a round end
    /// tile under each cap, the pans' ends arching between them, over a board. The module is a
    /// pan and its cap's width. Laid out for a slope; on a box's top, from its +z edge.
    Tiles = 8,
    /// Thatch in courses from the eaves up: ragged butts, straw streaking down the slope, greyed
    /// on the open roof and mossy towards the eaves. The module is a course's height.
    Thatch = 9,
    /// Floor matting: mats twice as long as the module is wide, in a running bond, a weave of
    /// rush between dark cloth borders.
    Matting = 10,
    /// A dense mass of leaves a module across (crops in a bed, a hedge): each its own tone, hue
    /// and tilt, dark gaps between them, in clumps; sides darker towards their foot.
    Leaves = 11,
    /// Cloth hung or stretched (a door curtain, an awning): soft folds a module apart running
    /// down it, a fine weave up close, the dye faded towards its top and darker in the folds.
    Cloth = 12,
    /// Adobe: mud plaster smoothed by hand over the wall, in soft swells and palm strokes, chopped
    /// straw and grit in it up close, shrinkage cracks in a net, washed thin over the arrises and
    /// eroded at its foot. The module is unused.
    Adobe = 13,
    /// Rammed earth: lifts of earth a module high, each rammed in its formwork, laid in thin
    /// strata of slightly different earths, pebbles in the mix, the putlog holes of the forms in
    /// a row along each lift, rain-fluted down the face.
    Rammed = 14,
    /// Sun-dried mud brick: bricks a module long in courses, bedded in thick mud mortar, their
    /// arrises worn round and the mortar eroded back, straw in both.
    Mudbrick = 15,
    /// Sandstone ashlar: coursed blocks a module long on the sides (cut blocks on top), each its
    /// own warm shade, fine bedding laminae running through it, its face honeycombed and
    /// scalloped by the weather where the stone is soft.
    Sandstone = 16,
    /// Coral stone: pale blocks a module long cut from reef rock, coursed, their faces pitted with
    /// pores of every size and showing the fossil coral's polyps and brain-like ridges.
    Coral = 17,
    /// Granite ashlar: big blocks a module long, crisp joints, the stone speckled with feldspar,
    /// quartz and mica crystals, tooled with fine pick marks.
    Granite = 18,
    /// Rubble: irregular stones a module across fitted without courses, the gaps chinked with
    /// small stones (battered retaining walls in the manner of ishigaki); dark dry joints, each
    /// stone domed and its own tone.
    Rubble = 19,
    /// Painted plaster with fresco bands: lime plaster washed in the material's colour, a frieze
    /// of painted bands a module tall under its top and a dado over its foot, the paint faded and
    /// flaking back to the plaster.
    Fresco = 20,
    /// Slate: thin dark slates a module wide in courses from the eaves up, each lapping the
    /// next, their lower edges a little ragged, each its own tone and sheen.
    Slate = 21,
    /// Wooden shingles: split shakes a module wide in courses from the eaves up, of uneven widths,
    /// grain running down them, silvering and curling with age.
    Shingles = 22,
    /// Round clay tiles in courses from the eaves up: each a single wave (concave then convex)
    /// running into the next, a module wide, their lower ends rounded off; glazed when the
    /// material is glossy. On a building mesh's upright faces, the courses' wavy ends.
    Kawara = 23,
    /// Bamboo: culms a module across side by side (along the face's grain), each round, its nodes
    /// ringed every few modules, polished and streaked.
    Bamboo = 24,
    /// Woven reed or rattan: strands a module wide woven over and under, in a basket weave.
    Wicker = 25,
    /// Carved and lacquered wood: panels a module across in a frame, carved in low relief (waves
    /// and clouds), lacquered glossy, the lacquer worn through to the wood on what stands proud.
    Carved = 26,
    /// A boardwalk: planks a module wide on joists, open gaps between them, nail heads at the
    /// joists, worn pale down the middle and silvered.
    Boardwalk = 27,
    /// Cobbles: rounded stones a module across set in sand, each domed and its own tone, the sand
    /// between them gritty; on the sides, the same stones in a wall.
    Cobbles = 28,
    /// Flagstones: irregular rectangular flags a module across with a kerb of long stones round
    /// them and a gutter channel inside the kerb along the longer sides; coursed stone on the
    /// sides.
    Flagstones = 29,
    /// Packed earth: trodden earth with grit and small stones, wheel ruts and footpaths worn
    /// along the face's longer side a module apart, damp in the hollows.
    Earth = 30,
    /// Canvas: heavy cloth stretched taut (an awning, a tent), seams a module apart, sagging a
    /// little between them, a coarse weave up close, water-stained and sun-faded.
    Canvas = 31,
    /// Window glass: a clear pane, seen through and drawn after everything opaque, blended over
    /// it (integra-render's glass pass): what it reflects by its Fresnel (the sky, the sun, the
    /// lamps), the faint waves of old drawn glass in it, dust and grime gathered towards its
    /// frame. The colour is its tint at the edges; it casts no shadow and hides nothing from the
    /// ambient occlusion. Not a construction: no module.
    Glass = 32,
}

impl Pattern {
    pub const ALL: [Pattern; 33] = [
        Pattern::Grid,
        Pattern::Plain,
        Pattern::Paving,
        Pattern::Masonry,
        Pattern::Planks,
        Pattern::Rock,
        Pattern::Lattice,
        Pattern::Plaster,
        Pattern::Tiles,
        Pattern::Thatch,
        Pattern::Matting,
        Pattern::Leaves,
        Pattern::Cloth,
        Pattern::Adobe,
        Pattern::Rammed,
        Pattern::Mudbrick,
        Pattern::Sandstone,
        Pattern::Coral,
        Pattern::Granite,
        Pattern::Rubble,
        Pattern::Fresco,
        Pattern::Slate,
        Pattern::Shingles,
        Pattern::Kawara,
        Pattern::Bamboo,
        Pattern::Wicker,
        Pattern::Carved,
        Pattern::Boardwalk,
        Pattern::Cobbles,
        Pattern::Flagstones,
        Pattern::Earth,
        Pattern::Canvas,
        Pattern::Glass,
    ];

    /// The pattern's lowercase name (`"paving"`), as content names it.
    pub fn name(self) -> &'static str {
        match self {
            Pattern::Grid => "grid",
            Pattern::Plain => "plain",
            Pattern::Paving => "paving",
            Pattern::Masonry => "masonry",
            Pattern::Planks => "planks",
            Pattern::Rock => "rock",
            Pattern::Lattice => "lattice",
            Pattern::Plaster => "plaster",
            Pattern::Tiles => "tiles",
            Pattern::Thatch => "thatch",
            Pattern::Matting => "matting",
            Pattern::Leaves => "leaves",
            Pattern::Cloth => "cloth",
            Pattern::Adobe => "adobe",
            Pattern::Rammed => "rammed",
            Pattern::Mudbrick => "mudbrick",
            Pattern::Sandstone => "sandstone",
            Pattern::Coral => "coral",
            Pattern::Granite => "granite",
            Pattern::Rubble => "rubble",
            Pattern::Fresco => "fresco",
            Pattern::Slate => "slate",
            Pattern::Shingles => "shingles",
            Pattern::Kawara => "kawara",
            Pattern::Bamboo => "bamboo",
            Pattern::Wicker => "wicker",
            Pattern::Carved => "carved",
            Pattern::Boardwalk => "boardwalk",
            Pattern::Cobbles => "cobbles",
            Pattern::Flagstones => "flagstones",
            Pattern::Earth => "earth",
            Pattern::Canvas => "canvas",
            Pattern::Glass => "glass",
        }
    }

    /// The pattern called `name`, if there is one.
    pub fn named(name: &str) -> Option<Pattern> {
        Pattern::ALL.into_iter().find(|p| p.name() == name)
    }

    /// Whether it is a construction drawn to the standard (every pattern but [`Pattern::Grid`]
    /// and [`Pattern::Plain`], which are flat, and [`Pattern::Glass`], which is seen through).
    pub fn dressed(self) -> bool {
        !matches!(self, Pattern::Grid | Pattern::Plain | Pattern::Glass)
    }
}

/// A colour as content writes it (`"#rrggbb"` or `"#rgb"`, sRGB: `integra_math::color::hex_rgb`),
/// held linear.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rgb(pub [f32; 3]);

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(text: String) -> Result<Rgb, String> {
        color::hex_linear(&text).map(Rgb).map_err(|e| format!("`{text}`: {e}"))
    }
}

impl From<Rgb> for String {
    fn from(c: Rgb) -> String {
        let [r, g, b] = c.0.map(color::linear_to_srgb8);
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// How a surface has aged where it stands: the layers drawn over its dressing, each by the
/// geometry and placement of what it is on. Strengths are 0..1 (0: none of it). The default is
/// no weathering at all: the dressing as its own wear draws it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Weathering {
    /// What content says about it, for people; not drawn.
    #[serde(skip_serializing)]
    pub note: Option<serde::de::IgnoredAny>,
    /// How worn the dressing itself is (rounded piece edges, stains, moss and lichen in its
    /// joints), the least a surface of it is drawn with.
    pub wear: f32,
    /// Worn arrises: how far convex edges and corners are rounded, chipped and paler.
    pub edges: f32,
    /// How far each building, and each piece of it, departs from the material's colour in tone,
    /// value and hue, and from its age (some newer, some older).
    pub variation: f32,
    /// Dirt and damp rising from the ground.
    pub foot: f32,
    /// How high above the ground dirt, damp and drifted sand reach, metres.
    pub foot_height: f32,
    /// Moss and lichen on faces turned up or away from the sun (a wet climate).
    pub growth: f32,
    /// Sun bleaching of faces turned to the sun and up (a dry climate).
    pub bleach: f32,
    /// Sand drifted against the foot of walls (a dry climate).
    pub drift: f32,
    /// Drips and streaks hanging from a face's top edge: under sills, beams and eaves.
    pub streaks: f32,
    /// Soot over openings (windows, doors, hearths): what a town places as decals over the
    /// openings of a wall of this.
    pub soot: f32,
    /// The level direction (x, z) the sun shines from most: which faces bleach, which grow moss.
    pub sun: [f32; 2],
    /// The colour of the dirt and damp at the foot and of streaks.
    pub dirt: Rgb,
    /// The colour of moss and lichen.
    pub moss: Rgb,
    /// The colour of drifted sand.
    pub sand: Rgb,
}

impl Weathering {
    /// No weathering: the dressing as its own wear draws it.
    pub const NONE: Weathering = Weathering {
        note: None,
        wear: 0.0,
        edges: 0.0,
        variation: 0.0,
        foot: 0.0,
        foot_height: 1.0,
        growth: 0.0,
        bleach: 0.0,
        drift: 0.0,
        streaks: 0.0,
        soot: 0.0,
        sun: [0.0, -1.0],
        dirt: Rgb([0.05, 0.04, 0.03]),
        moss: Rgb([0.09, 0.13, 0.04]),
        sand: Rgb([0.45, 0.36, 0.24]),
    };

    /// This weathering, with what `patch` says in its place.
    pub fn patched(&self, patch: &WeatheringPatch) -> Weathering {
        let p = patch;
        Weathering {
            note: None,
            wear: p.wear.unwrap_or(self.wear),
            edges: p.edges.unwrap_or(self.edges),
            variation: p.variation.unwrap_or(self.variation),
            foot: p.foot.unwrap_or(self.foot),
            foot_height: p.foot_height.unwrap_or(self.foot_height),
            growth: p.growth.unwrap_or(self.growth),
            bleach: p.bleach.unwrap_or(self.bleach),
            drift: p.drift.unwrap_or(self.drift),
            streaks: p.streaks.unwrap_or(self.streaks),
            soot: p.soot.unwrap_or(self.soot),
            sun: self.sun,
            dirt: p.dirt.unwrap_or(self.dirt),
            moss: p.moss.unwrap_or(self.moss),
            sand: p.sand.unwrap_or(self.sand),
        }
    }

    /// Whether every strength is 0..1 and the foot's height positive: `Err` names the field.
    pub fn check(&self) -> Result<(), String> {
        for (name, v) in [
            ("wear", self.wear),
            ("edges", self.edges),
            ("variation", self.variation),
            ("foot", self.foot),
            ("growth", self.growth),
            ("bleach", self.bleach),
            ("drift", self.drift),
            ("streaks", self.streaks),
            ("soot", self.soot),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} must be 0..1"));
            }
        }
        if self.foot_height.is_nan() || self.foot_height <= 0.0 {
            return Err("foot_height must be more than 0".into());
        }
        Ok(())
    }
}

impl Default for Weathering {
    fn default() -> Weathering {
        Weathering::NONE
    }
}

/// How one material weathers apart from the rest of its town: any of [`Weathering`]'s fields,
/// each in place of the town's (its sun is always the town's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeatheringPatch {
    #[serde(default, skip_serializing)]
    pub note: Option<serde::de::IgnoredAny>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foot: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foot_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub growth: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bleach: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaks: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soot: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirt: Option<Rgb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moss: Option<Rgb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sand: Option<Rgb>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_names_are_the_names() {
        for p in Pattern::ALL {
            assert_eq!(Pattern::named(p.name()), Some(p));
            assert_eq!(serde_json::to_string(&p).unwrap(), format!("\"{}\"", p.name()));
            assert_eq!(serde_json::from_str::<Pattern>(&format!("\"{}\"", p.name())).unwrap(), p);
        }
        assert!(serde_json::from_str::<Pattern>("\"marble\"").is_err(), "an unknown name is an error, not a default");
        assert_eq!(Pattern::named(""), None);
    }

    #[test]
    fn weathering_reads_as_content_writes_it() {
        let town: Weathering =
            serde_json::from_str(r##"{"wear": 0.4, "growth": 0.6, "sun": [0.3, -0.9], "moss": "#3a5a20"}"##).unwrap();
        assert_eq!(town.growth, 0.6);
        assert_eq!(town.edges, Weathering::NONE.edges, "what it leaves out is none");
        let patch: WeatheringPatch = serde_json::from_str(r#"{"growth": 0.0, "edges": 0.8}"#).unwrap();
        let stone = town.patched(&patch);
        assert_eq!((stone.growth, stone.edges, stone.wear, stone.sun), (0.0, 0.8, 0.4, [0.3, -0.9]));
        assert_eq!(String::from(town.moss), "#3a5a20");
        assert!(serde_json::from_str::<Weathering>(r#"{"mud": 1}"#).is_err(), "an unknown field is an error");
        assert!(serde_json::from_str::<Rgb>(r#""3a5a20""#).is_err());
        // Six bytes that are not six characters: an error, not a panic slicing inside one.
        assert!(serde_json::from_str::<Rgb>(r##""#éaéa""##).is_err());
        assert!(Weathering { growth: 1.5, ..town }.check().is_err());
    }
}
