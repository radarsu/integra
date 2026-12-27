//! Plants: a trunk, branches in levels (each level grows from the one before), leaf cards on the
//! twigs, or a tuft of blades.
//!
//! The shape is decided first, as polylines, from the seed alone; the level of detail only
//! decides what of it is built: thin twigs become geometry only up close, and far away fewer,
//! larger cards cover the same crown. So the same seed is the same plant at every distance.

use std::sync::OnceLock;

use integra_math::color::hex_linear;
use integra_math::ease::smoothstep;
use integra_math::random::Rng;
use serde::Deserialize;

use crate::culm::{self, Culm, Culms};
use crate::math::{UP, V3, lerp, min, seeded, sin_cos, sin_cos_near, v3};
use crate::{Bounds, Detail, Part, Shading, Vertex, check_colors, check_positive, check_range, colors};

/// A plant recipe (`"plant": {…}`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plant {
    /// Length of the trunk, metres (a range: each seed picks one). For a tuft of blades without
    /// a trunk, the blades' height.
    pub height: [f32; 2],
    #[serde(default)]
    pub trunk: Option<Trunk>,
    /// Several stems grown in sections (bamboo) instead of one trunk; the branches grow from each.
    #[serde(default)]
    pub culms: Option<Culms>,
    /// Levels of branches: the first grows from the trunk, each next one from the one before.
    #[serde(default)]
    pub branches: Vec<Level>,
    #[serde(default)]
    pub leaves: Option<Leaves>,
    #[serde(default)]
    pub blades: Option<Blades>,
    /// Scales how far it all sways (1: a big tree's branch tips move about a quarter metre in a
    /// fresh breeze).
    #[serde(default = "one")]
    pub sway: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trunk {
    /// Radius just above the roots, metres.
    pub radius: f32,
    /// Radius at the top, as a share of `radius`.
    #[serde(default = "taper")]
    pub taper: f32,
    /// Roots: how much wider it is at the ground (0.6: 1.6 times), in buttresses.
    #[serde(default)]
    pub flare: f32,
    /// Most it leans from upright, degrees.
    #[serde(default)]
    pub lean: f32,
    /// How far it meanders sideways, metres.
    #[serde(default)]
    pub wobble: f32,
    /// Bark colours `#rrggbb`; each plant mixes them its own way.
    pub colors: Vec<String>,
    #[serde(default = "eight")]
    pub sides: u32,
}

/// One level of branches.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    /// How many on each parent.
    pub count: [u32; 2],
    /// Where along the parent they start and stop growing, 0 (its base) to 1 (its tip).
    #[serde(default)]
    pub from: f32,
    #[serde(default = "one")]
    pub to: f32,
    /// Branches in whorls of this many around the parent (pines, spruces); 0 for a spiral.
    #[serde(default)]
    pub whorls: u32,
    /// Angle from the parent's direction, degrees, low on the parent…
    pub angle: [f32; 2],
    /// …and high on it (default: as low).
    #[serde(default)]
    pub angle_top: Option<[f32; 2]>,
    /// Length, metres, times `profile` and the parent's own length share.
    pub length: [f32; 2],
    /// Length factor along the parent: points `[position 0..1 between from and to, factor]`,
    /// linear between them (a cone: `[[0, 1], [1, 0.15]]`). Empty: 1 everywhere.
    #[serde(default)]
    pub profile: Vec<[f32; 2]>,
    /// How far the tip sags, as a share of the length.
    #[serde(default)]
    pub droop: f32,
    /// How far the tip turns up, as a share of the length.
    #[serde(default)]
    pub rise: f32,
    /// 0..1: how much they keep to the sides (level) instead of any direction round the parent.
    #[serde(default)]
    pub flat: f32,
    /// Random bends along it, radians.
    #[serde(default)]
    pub kink: f32,
    /// Radius where it starts, as a share of the parent's radius there.
    #[serde(default = "half")]
    pub radius: f32,
    #[serde(default = "five")]
    pub sides: u32,
}

/// What a leaf card shows (the renderer cuts it out).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    /// Broad leaves along a twig.
    Broad,
    /// Needles along a twig.
    Needles,
    /// One tapering blade.
    Blade,
}

impl Pattern {
    /// Added to the code of a tended plant's cards (a yard's tree, a pine in its pot): as small as it
    /// is and standing where one walks, it is cleared from the camera's way no wider than grass is.
    pub const TENDED: f32 = 0.25;

    pub fn code(self) -> f32 {
        match self {
            Pattern::Broad => 0.0,
            Pattern::Needles => 1.0,
            Pattern::Blade => 2.0,
        }
    }
}

/// Leaf cards along branches.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leaves {
    pub pattern: Pattern,
    /// A card's length (along its twig) and width, metres.
    pub size: [f32; 2],
    /// Random size factor per card.
    #[serde(default = "size_range")]
    pub scale: [f32; 2],
    /// Cards per metre of branch.
    pub density: f32,
    /// Which levels carry them (1: the first level of branches); empty: the last.
    #[serde(default)]
    pub levels: Vec<usize>,
    /// Where along a branch they start, 0..1.
    #[serde(default = "fifth")]
    pub from: f32,
    /// One more card at each branch's tip.
    #[serde(default)]
    pub tips: bool,
    /// Angle from the branch, degrees.
    pub angle: [f32; 2],
    /// How far a card's tip sags, as a share of its length.
    #[serde(default)]
    pub droop: f32,
    /// Up close, rows of quads along a card for its sag to bend at (1: a flat card at half the
    /// triangles, for small ones by the thousand).
    #[serde(default = "two")]
    pub rows: u32,
    /// 0: cards turn any way round their twig; 1: they lie flat, facing up.
    #[serde(default)]
    pub flat: f32,
    /// Colours `#rrggbb`; each card mixes two of them.
    pub colors: Vec<String>,
    /// 0..1: how much a card shades as part of the whole crown rather than by its own facing.
    #[serde(default = "volume")]
    pub volume: f32,
}

/// A tuft of blades from the base (reeds, grasses), with stalks and seed heads among them.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blades {
    pub count: [u32; 2],
    /// Width at the base, metres.
    pub width: [f32; 2],
    /// Height as a share of the plant's height.
    #[serde(default = "size_range")]
    pub height: [f32; 2],
    /// Most a blade leans from upright, degrees.
    #[serde(default = "spread")]
    pub spread: f32,
    /// How far blades arch over, as a share of their height.
    #[serde(default)]
    pub bend: f32,
    /// Radius of the tuft's base, metres.
    #[serde(default = "base_radius")]
    pub radius: f32,
    pub colors: Vec<String>,
    #[serde(default)]
    pub heads: Option<Heads>,
    #[serde(default)]
    pub ears: Option<Ears>,
    /// The tuft stands at every crossing of a grid instead of once: a crop set out by hand.
    #[serde(default)]
    pub planted: Option<Planted>,
}

/// Ears of grain among a tuft's blades: each a ribbon of grain that leaves them at their tops and bows
/// over under its weight.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ears {
    pub count: [u32; 2],
    /// An ear's length and width, metres.
    pub length: f32,
    pub width: f32,
    /// How far over the ear hangs: 0 upright, 1 bowed right down.
    pub droop: f32,
    pub colors: Vec<String>,
}

/// A bed of tufts in rows, the middle of it at the origin.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planted {
    /// How many tufts along x and along z.
    pub rows: [u32; 2],
    /// Metres between two of them, along x and along z.
    pub spacing: [f32; 2],
    /// How far each strays from its crossing, metres.
    #[serde(default)]
    pub stray: f32,
}

/// Stalks standing out of a tuft, each with a seed head (bulrush, grass panicle).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heads {
    pub count: [u32; 2],
    /// Length and radius of a head, metres.
    pub length: f32,
    pub radius: f32,
    pub color: String,
    pub stalk: String,
}

pub(crate) fn one() -> f32 {
    1.0
}
fn half() -> f32 {
    0.5
}
fn fifth() -> f32 {
    0.2
}
fn taper() -> f32 {
    0.15
}
fn volume() -> f32 {
    0.8
}
fn spread() -> f32 {
    20.0
}
fn base_radius() -> f32 {
    0.12
}
fn size_range() -> [f32; 2] {
    [0.8, 1.2]
}
fn eight() -> u32 {
    8
}
fn two() -> u32 {
    2
}
fn five() -> u32 {
    5
}

impl Plant {
    pub(crate) fn validate(&self) -> Result<(), String> {
        check_range("height", self.height)?;
        check_positive("height", self.height[0])?;
        if self.trunk.is_none() && self.culms.is_none() && self.blades.is_none() {
            return Err("needs a `trunk`, `culms` or `blades`".into());
        }
        if let Some(c) = &self.culms {
            if self.trunk.is_some() {
                return Err("either a `trunk` or `culms`".into());
            }
            c.validate()?;
        }
        if let Some(t) = &self.trunk {
            check_positive("trunk.radius", t.radius)?;
            check_colors("trunk.colors", &t.colors)?;
            if t.sides < 3 {
                return Err("trunk.sides: at least 3".into());
            }
        }
        if !self.branches.is_empty() && self.trunk.is_none() && self.culms.is_none() {
            return Err("branches need a trunk or culms".into());
        }
        for (i, l) in self.branches.iter().enumerate() {
            let what = |f: &str| format!("branches[{i}].{f}");
            check_range(&what("angle"), l.angle)?;
            if let Some(a) = l.angle_top {
                check_range(&what("angle_top"), a)?;
            }
            check_range(&what("length"), l.length)?;
            if l.count[0] > l.count[1] || l.count[1] > 400 {
                return Err(format!("{}: [low, high], at most 400", what("count")));
            }
            if !(0.0..=1.0).contains(&l.from) || !(l.from..=1.0).contains(&l.to) {
                return Err(format!("{}: from and to must be 0 ≤ from ≤ to ≤ 1", what("from")));
            }
            if l.sides < 3 {
                return Err(format!("{}: at least 3", what("sides")));
            }
        }
        if let Some(leaves) = &self.leaves {
            check_positive("leaves.size", leaves.size[0].min(leaves.size[1]))?;
            check_range("leaves.scale", leaves.scale)?;
            check_range("leaves.angle", leaves.angle)?;
            check_colors("leaves.colors", &leaves.colors)?;
            if !(leaves.density.is_finite() && leaves.density >= 0.0) || leaves.density > 100.0 {
                return Err("leaves.density: 0 to 100 cards per metre".into());
            }
            if self.branches.is_empty() {
                return Err("leaves grow on branches: add a level".into());
            }
            if leaves.rows == 0 {
                return Err("leaves.rows: at least 1".into());
            }
            if leaves.levels.iter().any(|&l| l == 0 || l > self.branches.len()) {
                return Err(format!("leaves.levels: 1 to {}", self.branches.len()));
            }
        }
        if let Some(b) = &self.blades {
            check_range("blades.width", b.width)?;
            check_range("blades.height", b.height)?;
            check_colors("blades.colors", &b.colors)?;
            if b.count[0] > b.count[1] || b.count[1] > 500 {
                return Err("blades.count: [low, high], at most 500".into());
            }
            if let Some(e) = &b.ears {
                check_colors("blades.ears.colors", &e.colors)?;
                check_positive("blades.ears.length", e.length.min(e.width))?;
                if e.count[0] > e.count[1] || e.count[1] > 100 {
                    return Err("blades.ears.count: [low, high], at most 100".into());
                }
            }
            if let Some(p) = &b.planted {
                check_positive("blades.planted.spacing", p.spacing[0].min(p.spacing[1]))?;
                if p.rows.contains(&0) || p.rows[0] * p.rows[1] > 200 {
                    return Err("blades.planted.rows: 1 to 200 tufts in all".into());
                }
            }
            if let Some(h) = &b.heads {
                check_colors("blades.heads.color", std::slice::from_ref(&h.color))?;
                check_colors("blades.heads.stalk", std::slice::from_ref(&h.stalk))?;
            }
        }
        Ok(())
    }
}

/// The most points a branch has: a trunk of 18 sections.
pub(crate) const MAX_POINTS: usize = 19;

/// Up to [`MAX_POINTS`] values kept in place (a plant has hundreds of branches: three heap
/// allocations each cost more than building them), read as a slice.
#[derive(Clone, Copy)]
pub(crate) struct Points<T> {
    len: usize,
    items: [T; MAX_POINTS],
}

impl<T: Copy + Default> Points<T> {
    pub(crate) fn new() -> Self {
        Points { len: 0, items: [T::default(); MAX_POINTS] }
    }

    fn of(items: &[T]) -> Self {
        let mut out = Self::new();
        for &item in items {
            out.push(item);
        }
        out
    }

    pub(crate) fn push(&mut self, item: T) {
        assert!(self.len < MAX_POINTS, "a branch has at most {MAX_POINTS} points");
        self.items[self.len] = item;
        self.len += 1;
    }
}

impl<T> std::ops::Deref for Points<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.items[..self.len]
    }
}

/// A branch (or the trunk) as built: a polyline with radius and sway at every point.
#[derive(Clone, Copy)]
pub(crate) struct Branch {
    pub(crate) level: usize,
    pub(crate) points: Points<V3>,
    pub(crate) radii: Points<f32>,
    pub(crate) sway: Points<f32>,
    pub(crate) length: f32,
    /// Its length over the longest its level grows (how much room its own branches get).
    pub(crate) share: f32,
}

impl Branch {
    /// The segment `t` (0 base, 1 tip) is on, and how far along it.
    fn segment(&self, t: f32) -> (usize, f32) {
        let last = self.points.len() - 1;
        let x = t.clamp(0.0, 1.0) * last as f32;
        let i = (x.floor() as usize).min(last - 1);
        (i, x - i as f32)
    }

    /// Point, direction, radius and sway at `t` (0 base, 1 tip), by segment.
    fn at(&self, t: f32) -> (V3, V3, f32, f32) {
        let (i, f) = self.segment(t);
        let (a, b) = (self.points[i], self.points[i + 1]);
        let r = lerp(self.radii[i], self.radii[i + 1], f);
        let s = lerp(self.sway[i], self.sway[i + 1], f);
        (a.lerp(b, f), (b - a).normalize_or(UP), r, s)
    }
}

/// Piecewise-linear lookup of `profile` at `t` (1 when empty).
fn profile_at(profile: &[[f32; 2]], t: f32) -> f32 {
    match profile {
        [] => 1.0,
        [only] => only[1],
        _ => {
            if t <= profile[0][0] {
                return profile[0][1];
            }
            for w in profile.windows(2) {
                let ([t0, v0], [t1, v1]) = (w[0], w[1]);
                if t <= t1 {
                    return lerp(v0, v1, ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0));
                }
            }
            profile[profile.len() - 1][1]
        }
    }
}

/// Settings that follow from the level of detail.
struct Lod {
    /// Branches thinner than this at their base are not built as geometry (cards still grow on
    /// them).
    min_radius: f32,
    /// Built branches (not the trunk) get at most this many sides.
    max_sides: u32,
    /// Leaf cards: how many (share), how large (factor).
    cards: f32,
    card_size: f32,
    /// Rows of quads along a card (2: its tip can sag).
    card_rows: u32,
}

fn lod(detail: Detail) -> Lod {
    match detail {
        Detail::Full => Lod { min_radius: 0.008, max_sides: 12, cards: 1.0, card_size: 1.0, card_rows: 2 },
        Detail::Far => Lod { min_radius: 0.025, max_sides: 4, cards: 0.42, card_size: 1.5, card_rows: 1 },
        Detail::Distant => Lod { min_radius: f32::INFINITY, max_sides: 3, cards: 0.18, card_size: 2.3, card_rows: 1 },
        Detail::Horizon => Lod { min_radius: f32::INFINITY, max_sides: 3, cards: 0.032, card_size: 4.0, card_rows: 1 },
    }
}

/// The parts, each with its bounds where they are already known.
pub(crate) fn build(plant: &Plant, seed: u64, detail: Detail) -> Vec<(Part, Option<Bounds>)> {
    let lod = lod(detail);
    let rng = seeded(seed);
    let height = rng.fork(1).range(plant.height[0], plant.height[1]);
    let mut bark = Part::new(Shading::Bark);
    let mut plain = Part::new(Shading::Plain);
    let mut foliage = Part::new(Shading::Foliage);

    // The shape: every branch of every level.
    let mut branches: Vec<Branch> = Vec::new();
    let mut bark_color = [0.3, 0.25, 0.2];
    let mut culms: Vec<Culm> = Vec::new();
    let mut parents: Vec<usize> = Vec::new();
    if let Some(trunk) = &plant.trunk {
        let mut r = rng.fork(2);
        let palette = colors(&trunk.colors);
        bark_color = mix(&palette, &mut r);
        branches.push(grow_trunk(trunk, height, &mut r));
        parents.push(0);
    } else if let Some(stand) = &plant.culms {
        culms = culm::grow(stand, plant.height, &mut rng.fork(6));
        branches.extend(culms.iter().filter(|c| c.leafy).map(Culm::branch));
        parents.extend(0..branches.len());
    }
    if !parents.is_empty() {
        for (index, level) in plant.branches.iter().enumerate() {
            let mut r = rng.fork(100 + index as u64);
            let mut next = Vec::new();
            for &p in &parents {
                let (parent, first) = (branches[p], branches.len());
                grow_level(level, index + 1, &parent, &mut r, &mut branches);
                next.extend(first..branches.len());
            }
            parents = next;
        }
    }

    // Leaf cards on the branches, then shaded as one crown.
    let mut crown = None;
    let mut foliage_bounds = None;
    if let Some(leaves) = &plant.leaves {
        let levels: Vec<usize> =
            if leaves.levels.is_empty() { vec![plant.branches.len()] } else { leaves.levels.clone() };
        let mut r = rng.fork(3);
        let palette = colors(&leaves.colors);
        let mut card = 0u32;
        // Room for every card at once (whole cards, plus one for a fraction and one at the tip).
        let cards: usize = branches
            .iter()
            .filter(|b| levels.contains(&b.level))
            .map(|b| (b.length * (1.0 - leaves.from) * leaves.density * lod.cards) as usize + 2)
            .sum();
        let rows = lod.card_rows.min(leaves.rows) as usize;
        foliage.vertices.reserve(cards * (rows + 1) * 2);
        foliage.indices.reserve(cards * rows * 6);
        for b in branches.iter().filter(|b| levels.contains(&b.level)) {
            add_cards(&mut foliage, leaves, b, &palette, &lod, &mut r, &mut card);
        }
        // Shading moves no card: the crown is the same before and after, and its bounds are
        // the foliage's (until blades join it).
        foliage_bounds = (!foliage.vertices.is_empty()).then(|| crate::bounds(&foliage.vertices));
        crown = foliage_bounds.map(crown_of);
        if let Some(crown) = crown {
            shade_crown(&mut foliage, crown, leaves.volume, plant.sway);
        }
    }

    // Bark: the trunk always (but across kilometres, where it is less than a pixel inside its
    // crown), branches as thick as the detail allows.
    if let Some(trunk) = plant.trunk.as_ref().filter(|_| detail != Detail::Horizon || plant.leaves.is_none()) {
        // Which branches are built, and with how many sides.
        let built: Vec<(usize, u32)> = branches
            .iter()
            .enumerate()
            .filter(|&(i, b)| i == 0 || b.radii[0] >= lod.min_radius)
            .map(|(i, b)| {
                let sides = if i == 0 {
                    match detail {
                        Detail::Full => trunk.sides,
                        Detail::Far => (trunk.sides * 2 / 3).max(5),
                        Detail::Distant => 4,
                        Detail::Horizon => 3,
                    }
                } else {
                    let level = &plant.branches[b.level - 1];
                    level.sides.min(lod.max_sides).max(3)
                };
                (i, sides)
            })
            .collect();
        let rings = |&(i, sides): &(usize, u32)| branches[i].points.len() * (sides as usize + 1);
        bark.vertices.reserve(built.iter().map(rings).sum());
        bark.indices.reserve(built.iter().map(|&(i, sides)| (branches[i].points.len() - 1) * sides as usize * 6).sum());
        let mut ring = Vec::new();
        for (i, sides) in built {
            let flare = if i == 0 { trunk.flare } else { 0.0 };
            tube(&mut bark, &mut ring, &branches[i], sides, bark_color, flare, crown, plant.sway);
        }
    }

    if let Some(stand) = &plant.culms {
        let shade = |p: V3| crown.map_or(1.0, |c| lerp(0.55, 1.0, smoothstep(0.3, 1.1, c.depth(p).length())));
        for c in &culms {
            culm::build(&mut plain, stand, c, detail, plant.sway, &shade);
        }
    }

    if let Some(blades) = &plant.blades {
        let mut r = rng.fork(4);
        match &blades.planted {
            None => add_blades(
                &mut foliage,
                &mut plain,
                blades,
                V3::default(),
                height,
                &lod,
                lod.cards.max(0.35),
                &mut r,
                plant.sway,
            ),
            Some(bed) => {
                // Dozens of tufts to a bed: far off, a few wide blades stand for each.
                let share = match detail {
                    Detail::Full => 1.0,
                    Detail::Far => 0.3,
                    Detail::Distant => 0.12,
                    Detail::Horizon => 0.06,
                };
                for k in 0..bed.rows[0] * bed.rows[1] {
                    let across = |i: u32, n: u32, step: f32| (i as f32 - (n - 1) as f32 * 0.5) * step;
                    let x = across(k % bed.rows[0], bed.rows[0], bed.spacing[0]) + r.signed() * bed.stray;
                    let z = across(k / bed.rows[0], bed.rows[1], bed.spacing[1]) + r.signed() * bed.stray;
                    let tall = height * r.range(0.9, 1.08);
                    add_blades(&mut foliage, &mut plain, blades, v3(x, 0.0, z), tall, &lod, share, &mut r, plant.sway);
                }
            }
        }
        foliage_bounds = None;
    }

    vec![(bark, None), (plain, None), (foliage, foliage_bounds)]
}

/// A colour mixed from two of `palette`'s, varied a little in brightness.
pub(crate) fn mix(palette: &[[f32; 3]], r: &mut Rng) -> [f32; 3] {
    let a = palette[(r.next_u64() % palette.len() as u64) as usize];
    let b = palette[(r.next_u64() % palette.len() as u64) as usize];
    let t = r.unit();
    let k = 0.9 + 0.2 * r.unit();
    [0, 1, 2].map(|i| lerp(a[i], b[i], t) * k)
}

fn grow_trunk(trunk: &Trunk, height: f32, r: &mut Rng) -> Branch {
    let segments = ((height / 0.6).ceil() as usize).clamp(4, 18);
    let lean_axis = v3(r.signed(), 0.0, r.signed()).normalize_or(UP);
    let lean = r.unit() * trunk.lean.to_radians();
    let dir = UP.rotate(lean_axis, lean);
    let (wx, wz) = ([r.signed(), r.signed(), r.unit() * 6.3], [r.signed(), r.signed(), r.unit() * 6.3]);
    let mut points = Points::new();
    let mut radii = Points::new();
    let mut sway = Points::new();
    // Sunk a little into the ground (so it stands on a slope), more for a thicker trunk.
    let start = -(trunk.radius * 1.5).min(0.25);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let s = start + (height - start) * t;
        let wobble = |w: [f32; 3]| {
            (w[0] * sin_cos(std::f32::consts::PI * t).0 + w[1] * 0.5 * sin_cos(std::f32::consts::TAU * t + w[2]).0) * t
        };
        let p = dir * s + v3(wobble(wx), 0.0, wobble(wz)) * trunk.wobble;
        points.push(p);
        radii.push(trunk.radius * lerp(1.0, trunk.taper, t.powf(0.9)));
        sway.push(0.12 * t * t);
    }
    Branch { level: 0, length: height - start, points, radii, sway, share: 1.0 }
}

/// `parent`'s branches of `level`, onto `out`.
fn grow_level(level: &Level, depth: usize, parent: &Branch, r: &mut Rng, out: &mut Vec<Branch>) {
    let count = r.range_u32(level.count[0], level.count[1]) as usize;
    out.reserve(count);
    let longest = level.length[1].max(1e-3);
    let whorl_phase = r.unit() * std::f32::consts::TAU;
    for i in 0..count {
        let (t_rel, azimuth) = if level.whorls > 0 {
            let groups = count.div_ceil(level.whorls as usize).max(1);
            let g = i / level.whorls as usize;
            let k = i % level.whorls as usize;
            let t = (g as f32 + 0.5 + r.signed() * 0.12) / groups as f32;
            let a = whorl_phase
                + g as f32 * 0.9
                + k as f32 * std::f32::consts::TAU / level.whorls as f32
                + r.signed() * 0.25;
            (t, a)
        } else {
            let t = (i as f32 + 0.5 + r.signed() * 0.35) / count as f32;
            (t, whorl_phase + i as f32 * 2.399_963 + r.signed() * 0.4)
        };
        let t_rel = t_rel.clamp(0.0, 1.0);
        let t = lerp(level.from, level.to, t_rel);
        let (base, tangent, parent_radius, parent_sway) = parent.at(t);
        // Round the parent: a level side vector and the one above it.
        let side = {
            let s = tangent.cross(UP);
            let (length, direction) = s.length_and_direction_or(UP);
            if length < 1e-3 { tangent.any_perpendicular() } else { direction }
        };
        let over = side.cross(tangent).normalize_or(UP);
        let (sin, cos) = sin_cos(azimuth);
        let mut around = side * cos + over * sin;
        if level.flat > 0.0 {
            // Keep to the sides: squash the part along `over` (up/down relative to the parent).
            let squashed = around - over * (around.dot(over) * level.flat);
            let (length, direction) = squashed.length_and_direction_or(UP);
            if length > 1e-3 {
                around = direction;
            }
        }
        let angle = {
            let low = r.range(level.angle[0], level.angle[1]);
            let high = level.angle_top.map_or(low, |a| r.range(a[0], a[1]));
            lerp(low, high, t_rel).to_radians()
        };
        let (sin, cos) = sin_cos_near(angle);
        let dir = (tangent * cos + around * sin).normalize_or(UP);
        let length =
            r.range(level.length[0], level.length[1]) * profile_at(&level.profile, t_rel) * parent.share.max(0.15);
        if length < 0.04 {
            continue;
        }
        let segments = ((length / 0.45).ceil() as usize).clamp(2, MAX_SECTIONS);
        let start_radius = (parent_radius * level.radius).max(0.004);
        let tip_radius = (start_radius * 0.2).max(0.003);
        // Embedded a little in the parent so the joint has no gap.
        let start = base - dir * (parent_radius * 0.6);
        let bend_axis = dir.any_perpendicular();
        let mut points = Points::new();
        let mut radii = Points::new();
        let mut sway = Points::new();
        let mut kinked = dir;
        let mut p = start;
        let step = length / segments as f32;
        let curve = &section_curves()[segments];
        for (j, &(thin, swing)) in curve.iter().enumerate().take(segments + 1) {
            let s = j as f32 / segments as f32;
            if j > 0 {
                if level.kink > 0.0 {
                    let axis = bend_axis.rotate(kinked, r.unit() * std::f32::consts::TAU);
                    let (sin, cos) = sin_cos_near(r.signed() * level.kink);
                    kinked = kinked.rotate_by(axis, sin, cos).normalize_or(UP);
                }
                p = p + kinked * step;
            }
            let sag = UP * (-level.droop * length * s * s + level.rise * length * s * s * s);
            // Branches do not grow into the ground: low ones run along over it.
            let mut q = p + sag;
            if j > 0 {
                q.y = q.y.max(0.04);
            }
            points.push(q);
            radii.push(lerp(start_radius, tip_radius, thin));
            sway.push(parent_sway + (length / 4.0).min(1.5) * 0.7 * swing);
        }
        let true_length = points.windows(2).map(|w| (w[1] - w[0]).length()).sum::<f32>();
        out.push(Branch { level: depth, points, radii, sway, length: true_length, share: length / longest });
    }
}

/// Branches have 2 to 7 sections.
const MAX_SECTIONS: usize = 7;

/// Per section count, per point `j` (at `s = j / sections`): how far it has thinned
/// (`s^0.8`) and how freely it sways (`s^1.5`). The same powers [`grow_level`] would take per
/// point, taken once: in WebAssembly `powf` is a slow software routine.
fn section_curves() -> &'static [[(f32, f32); MAX_SECTIONS + 1]; MAX_SECTIONS + 1] {
    static CURVES: OnceLock<[[(f32, f32); MAX_SECTIONS + 1]; MAX_SECTIONS + 1]> = OnceLock::new();
    CURVES.get_or_init(|| {
        std::array::from_fn(|segments| {
            std::array::from_fn(|j| {
                let s = j as f32 / segments.max(1) as f32;
                (s.powf(0.8), s.powf(1.5))
            })
        })
    })
}

/// Leaf cards along `branch`.
fn add_cards(
    part: &mut Part,
    leaves: &Leaves,
    branch: &Branch,
    palette: &[[f32; 3]],
    lod: &Lod,
    r: &mut Rng,
    card: &mut u32,
) {
    let span = branch.length * (1.0 - leaves.from);
    let wanted = span * leaves.density * lod.cards;
    // Whole cards, the fraction kept by chance (so sparse levels still get some).
    let mut count = wanted.floor() as usize + usize::from(r.unit() < wanted.fract());
    let tip = leaves.tips && (lod.cards >= 0.99 || r.unit() < lod.cards);
    if tip {
        count += 1;
    }
    let rows = lod.card_rows.min(leaves.rows);
    part.vertices.reserve(count * (rows as usize + 1) * 2);
    part.indices.reserve(count * rows as usize * 6);
    // Each segment's direction and a side square to it (what `Branch::at` and
    // `any_perpendicular` give every card on it), once per segment rather than per card.
    let mut frames = [(UP, UP); MAX_POINTS - 1];
    for (frame, w) in frames.iter_mut().zip(branch.points.windows(2)) {
        let tangent = (w[1] - w[0]).normalize_or(UP);
        *frame = (tangent, tangent.any_perpendicular());
    }
    for k in 0..count {
        let at_tip = tip && k == count - 1;
        let t = if at_tip {
            0.97
        } else {
            let n = count - usize::from(tip);
            leaves.from + (1.0 - leaves.from) * ((k as f32 + 0.5 + r.signed() * 0.4) / n.max(1) as f32)
        };
        let (i, f) = branch.segment(t);
        let base = branch.points[i].lerp(branch.points[i + 1], f);
        let sway = lerp(branch.sway[i], branch.sway[i + 1], f);
        let (tangent, a) = frames[i];
        let azimuth = r.unit() * std::f32::consts::TAU;
        // Some side of the twig, turned round it (square to it, so Rodrigues' last term is 0).
        let around = {
            let (sin, cos) = sin_cos(azimuth);
            a * cos + tangent.cross(a) * sin
        };
        let angle = if at_tip { r.range(0.0, 15.0) } else { r.range(leaves.angle[0], leaves.angle[1]) }.to_radians();
        // `around` is a unit vector square to `tangent`: this is one too.
        let (sin, cos) = sin_cos_near(angle);
        let mut dir = tangent * cos + around * sin;
        // A card leans the way it would hang.
        dir = (dir - UP * (leaves.droop * 0.25)).normalize_or(UP);
        if base.y < 0.02 {
            continue;
        }
        // Near the ground, cards turn up rather than into it.
        let reach = leaves.size[0] * leaves.scale[1] * lod.card_size;
        if base.y + dir.y * reach < 0.02 {
            dir.y = dir.y.abs() * 0.5 + 0.2;
            dir = dir.normalize_or(UP);
        }
        let level_side = dir.cross(UP);
        let level_length = level_side.length();
        let level_side = if level_length > 1e-3 { level_side * (1.0 / level_length) } else { dir.any_perpendicular() };
        let random_side = {
            let s = around.cross(dir).normalize_or(UP);
            let (sin, cos) = sin_cos_near(r.signed() * 1.2);
            s * cos + dir.cross(s) * sin
        };
        let mut side = random_side.lerp(level_side, leaves.flat);
        side = (side - dir * side.dot(dir)).normalize_or(UP);
        let k_size = r.range(leaves.scale[0], leaves.scale[1]);
        let (length, width) = (leaves.size[0] * k_size * lod.card_size, leaves.size[1] * k_size * lod.card_size);
        // A larger card (less detail) is centred where the card it stands for would be, so the
        // crown keeps its outline.
        let back = leaves.size[0] * k_size * (lod.card_size - 1.0) * 0.5;
        let color = mix(palette, r);
        // Rows across the card, its tip sagging.
        let first = part.vertices.len() as u32;
        // Square to each other and unit: their cross product is unit.
        let face = side.cross(dir);
        let seed = (*card % 61) as f32;
        let seed_v = ((*card / 61) % 61) as f32;
        let start = base - dir * (0.02 + back);
        for row in 0..=rows {
            let v = row as f32 / rows as f32;
            let along = start + dir * (length * v) - UP * (leaves.droop * length * v * v);
            for u in [0.0f32, 1.0] {
                part.vertices.push(Vertex {
                    position: (along + side * (width * (u - 0.5))).array(),
                    normal: face.array(),
                    color,
                    occlusion: 1.0,
                    sway: sway + 0.12 * v,
                    params: [u + seed, v + seed_v, leaves.pattern.code()],
                });
            }
        }
        // Never into the ground: a card that would dip below it is lifted onto it.
        let lowest = part.vertices[first as usize..].iter().map(|v| v.position[1]).fold(f32::MAX, min);
        if lowest < 0.0 {
            for v in &mut part.vertices[first as usize..] {
                v.position[1] -= lowest;
            }
        }
        for row in 0..rows {
            let a = first + row * 2;
            part.indices.extend_from_slice(&[a, a + 1, a + 3, a, a + 3, a + 2]);
        }
        *card += 1;
    }
}

/// The crown's ellipsoid: centre and radii of the leaf cards' bounds.
#[derive(Clone, Copy)]
struct Crown {
    centre: V3,
    radii: V3,
    /// `1 / radii`, each.
    inverse: V3,
}

impl Crown {
    /// Position relative to the crown: 0 at its centre, 1 on its surface.
    fn depth(&self, p: V3) -> V3 {
        (p - self.centre).mul_each(self.inverse)
    }
}

/// The crown round leaf cards with these bounds.
fn crown_of((lo, hi): Bounds) -> Crown {
    let (lo, hi) = (v3(lo[0], lo[1], lo[2]), v3(hi[0], hi[1], hi[2]));
    let radii = (hi - lo) * 0.5;
    let radii = v3(radii.x.max(0.2), radii.y.max(0.2), radii.z.max(0.2));
    Crown { centre: (lo + hi) * 0.5, radii, inverse: v3(1.0 / radii.x, 1.0 / radii.y, 1.0 / radii.z) }
}

/// Normals out of the crown (an ellipsoid round all the cards), blended with each card's own
/// facing by `volume`; less sky deep inside the crown and low down. Each card's sway is scaled
/// by the plant's `sway` on the way.
fn shade_crown(part: &mut Part, crown: Crown, volume: f32, sway: f32) {
    let bottom = crown.centre.y - crown.radii.y;
    let inverse = crown.inverse;
    let height = 1.0 / (crown.radii.y * 2.0);
    // The normal is `normalize(lerp(±face, bent, volume))`, with `bent` the outward direction
    // `o / |o|` tipped up (`normalize(o / |o| + 0.35 UP)`). Unnormalised, `bent` is
    // `o + 0.35 |o| UP`; the face is a unit vector, so the blend's length follows from one dot
    // product, and the whole takes three square roots and one division, without a branch.
    let (keep, take) = (1.0 - volume, volume);
    let (square, cross) = (keep * keep + take * take, 2.0 * keep * take);
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    for v in &mut part.vertices {
        let p = v3(v.position[0], v.position[1], v.position[2]);
        let e = crown.depth(p);
        let o = e.mul_each(inverse);
        let o_square = o.dot(o);
        // At the very centre there is no outward: straight up, as `normalize` would give.
        let (o, o_square) = if o_square > 1e-24 { (o, o_square) } else { (UP, 1.0) };
        let o_length = o_square.sqrt();
        let bent = o + UP * (0.35 * o_length);
        let bent_length = (1.1225 * o_square + 0.7 * o_length * o.y).sqrt();
        let face = v3(v.normal[0], v.normal[1], v.normal[2]);
        let facing = face.dot(bent);
        // Turned to face the same way as `bent`.
        let face = face * 1.0f32.copysign(facing);
        let scale = 1.0 / (bent_length * (square * bent_length + cross * facing.abs())).sqrt();
        v.normal = ((face * (keep * bent_length) + bent * take) * scale).array();
        let inside = smooth((e.length() - 0.1) * (1.0 / 0.9));
        let low = smooth((p.y - bottom) * height);
        v.occlusion = lerp(0.3, 1.0, inside) * lerp(0.65, 1.0, low);
        v.sway *= sway;
    }
}

/// A branch as a tube of `sides`, closed to a point at its tip; bark coordinates around and
/// along it; buttresses at the base if `flare`; darker inside the crown and near the ground.
#[allow(clippy::too_many_arguments)]
fn tube(
    part: &mut Part,
    ring: &mut Vec<(f32, f32, f32, f32)>,
    b: &Branch,
    sides: u32,
    color: [f32; 3],
    flare: f32,
    crown: Option<Crown>,
    sway_scale: f32,
) {
    let n = b.points.len();
    if n < 2 {
        return;
    }
    // Frames carried along the polyline (parallel transport), so the tube does not twist.
    let mut tangent = (b.points[1] - b.points[0]).normalize_or(UP);
    let mut normal = {
        let s = tangent.cross(UP);
        let (length, direction) = s.length_and_direction_or(UP);
        if length < 1e-3 { tangent.any_perpendicular() } else { direction }
    };
    let around_scale = b.radii[0] * std::f32::consts::TAU;
    let mut along = 0.0f32;
    let first = part.vertices.len() as u32;
    let lobe_phase = sin_cos(b.points[0].x * 13.7 + b.points[0].z * 7.1).0 * 3.0;
    // Round every ring the same way: each side's angle, its cosine and sine, and how far round
    // it is. Kept in `ring` from tube to tube, as most have as many sides as the one before.
    if ring.len() != sides as usize + 1 {
        ring.clear();
        ring.extend((0..=sides).map(|j| {
            let theta = j as f32 / sides as f32 * std::f32::consts::TAU;
            let (sin, cos) = sin_cos(theta);
            (theta, cos, sin, theta / std::f32::consts::TAU)
        }));
    }
    let ring = &ring[..];
    part.vertices.reserve(n * ring.len());
    part.indices.reserve((n - 1) * sides as usize * 6);
    // Segment `i` (point `i - 1` to `i`): its length and direction, each taken once.
    let segment = |i: usize| (b.points[i] - b.points[i - 1]).length_and_direction_or(UP);
    let mut here = segment(1);
    for i in 0..n {
        if i > 0 {
            let (length, direction) = here;
            along += length;
            let next = if i + 1 < n { segment(i + 1) } else { here };
            let new_tangent = (direction + next.1).normalize_or(UP);
            here = next;
            let (turn, axis) = tangent.cross(new_tangent).length_and_direction_or(UP);
            if turn > 1e-6 {
                // Turned by the angle between the tangents: its cosine is their dot product.
                let cos = tangent.dot(new_tangent).clamp(-1.0, 1.0);
                let sin = ((1.0 - cos as f64) * (1.0 + cos as f64)).sqrt() as f32;
                normal = normal.rotate_by(axis, sin, cos);
            }
            tangent = new_tangent;
        }
        let binormal = tangent.cross(normal).normalize_or(UP);
        let p = b.points[i];
        // The tip closes to a point.
        let radius = if i == n - 1 { b.radii[i] * 0.3 } else { b.radii[i] };
        let ground = smoothstep(-0.2, 0.9, p.y);
        let roots = if flare > 0.0 { flare * (1.0 - smoothstep(0.0, 1.1, p.y)).powi(2) } else { 0.0 };
        let mut occlusion = lerp(0.55, 1.0, ground);
        if let Some(c) = crown {
            occlusion *= lerp(0.35, 1.0, smoothstep(0.25, 1.15, c.depth(p).length()));
        }
        for &(theta, cos, sin, round) in ring {
            let dir = normal * cos + binormal * sin;
            let lobes = if roots > 0.0 {
                let bulge = 0.5 + 0.5 * sin_cos(theta * 5.0 + lobe_phase).1;
                1.0 + roots * (0.45 + 0.55 * bulge * bulge * bulge)
            } else {
                1.0
            };
            part.vertices.push(Vertex {
                position: (p + dir * (radius * lobes)).array(),
                normal: dir.array(),
                color,
                occlusion,
                sway: b.sway[i] * sway_scale,
                params: [round * around_scale, along, 0.0],
            });
        }
    }
    let ring = sides + 1;
    for i in 0..(n as u32 - 1) {
        for j in 0..sides {
            let a = first + i * ring + j;
            let (b0, c, d) = (a + 1, a + ring, a + ring + 1);
            part.indices.extend_from_slice(&[a, b0, c, b0, d, c]);
        }
    }
}

/// A tuft of blades standing at `at`, and stalks with seed heads or ears among them; `share` of
/// them are drawn, each wider for it.
#[allow(clippy::too_many_arguments)]
fn add_blades(
    foliage: &mut Part,
    plain: &mut Part,
    blades: &Blades,
    at: V3,
    height: f32,
    lod: &Lod,
    share: f32,
    r: &mut Rng,
    sway: f32,
) {
    let palette = colors(&blades.colors);
    let full = r.range_u32(blades.count[0], blades.count[1]);
    // Less detail keeps an even share of the same blades (each drawn wider), so the tuft is the
    // same at every distance.
    let planted = blades.planted.is_some();
    let widen = if planted { 1.0 + 0.55 * (1.0 / share - 1.0).min(6.0) } else { 1.0 + (1.0 - share) * 0.8 };
    let rows = match (lod.card_rows >= 2, planted) {
        (true, false) => 4,
        (true, true) => 2,
        (false, false) => 2,
        (false, true) => 1,
    };
    // One in so many, whichever comes first: a tuft in a bed is never left without a blade.
    let start = if planted { 1.0 - share } else { 0.0 };
    let mut heads_rng = r.fork(5);
    let mut ears_rng = r.fork(6);
    for k in 0..full {
        let keep = (k as f32 * share + start).floor() != ((k + 1) as f32 * share + start).floor();
        let a = r.unit() * std::f32::consts::TAU;
        let d = r.unit().sqrt() * blades.radius;
        let base = at + v3(a.cos() * d, -0.05, a.sin() * d);
        let tall = height * r.range(blades.height[0], blades.height[1]);
        let lean = r.unit() * blades.spread.to_radians();
        let out = v3(a.cos(), 0.0, a.sin());
        let dir = UP.rotate(out.cross(UP).normalize_or(UP), -lean);
        let side = out.cross(UP).normalize_or(UP).rotate(UP, r.signed() * 0.8);
        let width = r.range(blades.width[0], blades.width[1]) * widen;
        let color = mix(&palette, r);
        if !keep {
            continue;
        }
        let first = foliage.vertices.len() as u32;
        for row in 0..=rows {
            let v = row as f32 / rows as f32;
            let arch = out * (blades.bend * tall * v * v);
            let p = base + dir * (tall * v) + arch - UP * (blades.bend * tall * 0.35 * v * v * v);
            let normal = (out * 0.6 + UP * 0.8 + side.cross(dir) * 0.2).normalize_or(UP);
            for u in [0.0f32, 1.0] {
                foliage.vertices.push(Vertex {
                    position: (p + side * (width * (u - 0.5))).array(),
                    normal: normal.array(),
                    color,
                    occlusion: lerp(0.45, 1.0, v.sqrt()),
                    sway: v.powf(1.5) * (tall / 1.5).min(1.2) * sway,
                    params: [u + (k % 61) as f32, v + 7.0, Pattern::Blade.code()],
                });
            }
        }
        for row in 0..rows {
            let i = first + row * 2;
            foliage.indices.extend_from_slice(&[i, i + 1, i + 3, i, i + 3, i + 2]);
        }
    }
    if let Some(ears) = &blades.ears {
        add_ears(foliage, ears, blades, at, height, share, &mut ears_rng, sway);
    }
    let Some(heads) = &blades.heads else { return };
    let (head_color, stalk_color) =
        (hex_linear(&heads.color).unwrap_or([0.3; 3]), hex_linear(&heads.stalk).unwrap_or([0.3; 3]));
    let mut ring = Vec::new();
    for _ in 0..heads_rng.range_u32(heads.count[0], heads.count[1]) {
        let a = heads_rng.unit() * std::f32::consts::TAU;
        let d = heads_rng.unit().sqrt() * blades.radius * 0.7;
        let tall = height * heads_rng.range(1.0, 1.25);
        let lean = (heads_rng.unit() * 8.0).to_radians();
        let dir = UP.rotate(v3(a.sin(), 0.0, -a.cos()), lean);
        let base = at + v3(a.cos() * d, -0.05, a.sin() * d);
        let top = base + dir * tall;
        let stalk = Branch {
            level: 0,
            points: Points::of(&[base, base.lerp(top, 0.5), top]),
            radii: Points::of(&[0.007, 0.006, 0.005]),
            sway: Points::of(&[0.0, 0.3 * sway, 0.9 * sway]),
            length: tall,
            share: 1.0,
        };
        tube(plain, &mut ring, &stalk, 3, stalk_color, 0.0, None, 1.0);
        let head_base = top - dir * (heads.length * 1.3);
        let head = Branch {
            level: 0,
            points: Points::of(&[
                head_base,
                head_base + dir * (heads.length * 0.5),
                head_base + dir * heads.length,
                top,
            ]),
            radii: Points::of(&[heads.radius * 0.6, heads.radius, heads.radius * 0.9, 0.004]),
            sway: Points::of(&[0.85 * sway, 0.88 * sway, 0.9 * sway, 0.92 * sway]),
            length: heads.length,
            share: 1.0,
        };
        tube(plain, &mut ring, &head, 5, head_color, 0.0, None, 1.0);
    }
}

/// The ears of a tuft at `at`: each a ribbon of grain bowed over the leaves, lighter and darker along
/// it. Blades, as the leaves are: a renderer clears leaf cards from round what the camera looks at, and
/// ears that went while their leaves stayed would leave a bald ring round whoever walks by.
#[allow(clippy::too_many_arguments)]
fn add_ears(foliage: &mut Part, ears: &Ears, blades: &Blades, at: V3, height: f32, share: f32, r: &mut Rng, sway: f32) {
    let palette = colors(&ears.colors);
    let widen = 1.0 + 0.5 * (1.0 / share.max(0.2) - 1.0);
    let rows = if share >= 0.99 { 3u32 } else { 2 };
    for k in 0..r.range_u32(ears.count[0], ears.count[1]) {
        let a = r.unit() * std::f32::consts::TAU;
        let d = r.unit().sqrt() * blades.radius;
        let (sin, cos) = sin_cos(a);
        let out = v3(cos, 0.0, sin);
        let color = mix(&palette, r);
        let (tall, turn, bow) = (height * r.range(0.86, 1.04), r.signed() * 0.9, ears.droop * r.range(0.75, 1.15));
        let seed = r.below(61) as f32;
        if (k as f32 * share + 1.0 - share).floor() == ((k + 1) as f32 * share + 1.0 - share).floor() {
            continue;
        }
        // From where the spray leaves the blades it bends over, a little more with every step.
        let mut p = at + out * (d + 0.12 * height) + UP * (tall - ears.length * 0.35);
        let side = out.cross(UP).normalize_or(UP).rotate(UP, turn);
        let mut heading = (UP + out * 0.35).normalize_or(UP);
        let ahead = UP.cross(side).normalize_or(out);
        let ahead = if ahead.dot(out) < 0.0 { ahead * -1.0 } else { ahead };
        let first = foliage.vertices.len() as u32;
        let step = ears.length / rows as f32;
        for row in 0..=rows {
            let v = row as f32 / rows as f32;
            if row > 0 {
                heading =
                    (heading - UP * (2.1 * bow / rows as f32) + ahead * (0.5 * bow / rows as f32)).normalize_or(UP);
                p = p + heading * step;
            }
            for u in [0.0f32, 1.0] {
                foliage.vertices.push(Vertex {
                    position: (p + side * (ears.width * widen * (u - 0.5))).array(),
                    normal: (out * 0.5 + UP * 0.85).normalize_or(UP).array(),
                    color: color.map(|c| c * if row % 2 == 0 { 0.78 } else { 1.12 }),
                    occlusion: lerp(0.7, 1.0, (2.0 * v).min(1.0)),
                    sway: (0.75 + 0.35 * v) * (tall / 1.5).min(1.2) * sway,
                    params: [u + seed, v + 7.0, Pattern::Blade.code()],
                });
            }
        }
        for row in 0..rows {
            let i = first + row * 2;
            foliage.indices.extend_from_slice(&[i, i + 1, i + 3, i, i + 3, i + 2]);
        }
    }
}
