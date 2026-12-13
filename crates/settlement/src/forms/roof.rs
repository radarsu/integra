//! The roof solver: roofs over a building's footprint as convex slabs a walker stands on and a
//! camera collides with, exactly where they are drawn.
//!
//! A footprint is one or more **wings** ([`Wing`]): rectangles in the building's frame (a
//! building is quarter-turned into the world, so every footprint edge runs along an axis), each
//! with the height its walls stop at and the roof it carries ([`Kind`]). Compound footprints (L,
//! T, U, a courtyard) are wings joined at their sides ([`End`]): a wing whose ridge stays under the
//! wall it meets **abuts** it (its slabs run on to that wall); one as high as the wing it meets
//! runs into its roof in a **valley** (its slabs carry on into the other's until they sink under
//! its slope: one more cut each). This is the rectilinear straight skeleton: with every slope of
//! a wing following the same section, hips are the diagonals of its line rectangle, whatever the
//! curve.
//!
//! Each side of a wing falls along a [`Section`]: a piecewise-linear profile (distance inward from
//! the side's wall line, rise over it), straight, swept (steep at the ridge, flattening into the
//! eaves), bell-cast or round. Every stretch between two of its points is one planar slab per
//! side ([`Hull::CUTS`] bounds it: a slab is its box cut by its top and underside and at most two
//! hips and two valleys), so a curved roof's rules geometry is a few flat slabs that follow the
//! curve, and its presentation draws the smooth surface through the same points ([`Surface`], a
//! hook a style dresses from).
//!
//! A pitched roof rests on its supports whole, or **in bays** ([`Rests`]: a corridor's, between
//! each two posts): every slab, the ridge and a shed's high wall cut across where the bays meet,
//! each bay on its own supports, so a blow breaks the bays it reaches and the rest stand; whole,
//! it is drawn as the one roof it was (`Piece::joined`).
//!
//! Deterministic like the rest of planning: basic float operations and `sqrt` only.

use integra_terrain::num::{max, min};

use crate::dress::{Dress, Dresser};
use crate::forms::{Builder, Cut, ROUND};
use crate::{Hull, Role};

/// `[x0, z0, x1, z1]` in the building's frame.
pub type Rect = [f32; 4];

/// The sides of a rectangle, each its outward way `(x, z)`: front (+z), right (+x), back (-z),
/// left (-x).
pub const SIDES: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]];

/// A rectangle grown by `by` on every side.
pub fn grow(r: Rect, by: f32) -> Rect {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}

/// The corner of `r` between sides `k` and `j`.
pub fn corner(r: Rect, k: usize, j: usize) -> [f32; 2] {
    let (o, q) = (SIDES[k], SIDES[j]);
    [if o[0] + q[0] > 0.0 { r[2] } else { r[0] }, if o[1] + q[1] > 0.0 { r[3] } else { r[1] }]
}

/// Where side `k` of `r` lies along its outward axis.
pub fn side_line(r: Rect, k: usize) -> f32 {
    [r[3], r[2], r[1], r[0]][k]
}

/// A point `(x, z)` on side `k` of `r`, `e` inside it, at `u` along it (x for the front and back,
/// z for the sides).
pub fn on_side(r: Rect, k: usize, e: f32, u: f32) -> [f32; 2] {
    let o = SIDES[k];
    let l = side_line(r, k) - (o[0] + o[1]) * e;
    if o[0] == 0.0 { [u, l] } else { [l, u] }
}

/// The cut keeping side `k`'s part of a roof at its hip with side `j`: upright, through the
/// corner `c` of the line rectangle they meet over.
pub fn hip(c: [f32; 2], k: usize, j: usize) -> Cut {
    let (o, q) = (SIDES[k], SIDES[j]);
    ([c[0], 0.0, c[1]], [q[0] - o[0], 0.0, q[1] - o[1]])
}

/// How a roof's sides fall: a slope's underside, from the wall line (where it is at the walls'
/// top) inward to the ridge, and outward as eaves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Curve {
    /// Straight, at the pitch.
    #[default]
    Straight,
    /// Swept: steep at the ridge, flattening as it comes down, the eaves flatter still (by
    /// `amount`, 0..1, of the pitch).
    Sweep,
    /// Bell-cast: shallow at the ridge, steepening down to the walls, the eaves steeper still.
    Bell,
}

impl Curve {
    const NAMES: [(&str, Curve); 3] = [("straight", Curve::Straight), ("sweep", Curve::Sweep), ("bell", Curve::Bell)];

    pub fn named(name: &str) -> Option<Curve> {
        Curve::NAMES.iter().find(|(k, _)| *k == name).map(|(_, c)| *c)
    }

    pub fn names() -> [&'static str; 3] {
        Curve::NAMES.map(|(k, _)| k)
    }
}

/// One side's profile: points `[e, rise]`, `e` inward from the wall line (negative: over the
/// eaves), `rise` the underside's height over the walls' top there, in order of `e`. Between
/// two points the slope is one planar slab.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub points: Vec<[f32; 2]>,
}

impl Section {
    /// A slope rising at `pitch` over `run` to the ridge, `overhang` past the wall line as
    /// eaves, along `curve` by `amount` in `segments` stretches (the eaves one more).
    pub fn slope(pitch: f32, run: f32, overhang: f32, curve: Curve, amount: f32, segments: u32) -> Section {
        let n = segments.max(1);
        let k = match curve {
            Curve::Straight => 0.0,
            Curve::Sweep => min(max(amount, 0.0), 0.9),
            Curve::Bell => -min(max(amount, 0.0), 0.9),
        };
        let height = pitch * run;
        // The main part rises along `s (1 - k + k s)` of its run; the eaves carry on at its slope
        // at the wall line.
        let mut points = Vec::with_capacity(n as usize + 2);
        if overhang > 1e-3 {
            points.push([-overhang, -overhang * pitch * (1.0 - k)]);
        }
        for i in 0..=n {
            let s = i as f32 / n as f32;
            points.push([run * s, height * s * (1.0 - k + k * s)]);
        }
        Section { points }
    }

    /// A round section (a vault's): a quarter circle from the wall line up to `height` over
    /// `run`, in four stretches.
    pub fn round(run: f32, height: f32) -> Section {
        let points = (0..5)
            .map(|i| {
                let d = ROUND[i];
                [run * (1.0 - d[0]), height * d[1]]
            })
            .collect();
        Section { points }
    }

    /// The underside's rise at `e` (straight on past the ends).
    pub fn rise(&self, e: f32) -> f32 {
        let p = &self.points;
        let k = p.iter().position(|q| q[0] >= e).unwrap_or(p.len() - 1).clamp(1, p.len() - 1);
        let (a, b) = (p[k - 1], p[k]);
        a[1] + (b[1] - a[1]) * (e - a[0]) / (b[0] - a[0])
    }

    /// How far it reaches past the wall line.
    pub fn overhang(&self) -> f32 {
        -min(self.points[0][0], 0.0)
    }

    /// Its run to the ridge.
    pub fn run(&self) -> f32 {
        self.points[self.points.len() - 1][0]
    }

    /// Its rise at the ridge.
    pub fn height(&self) -> f32 {
        self.points[self.points.len() - 1][1]
    }

    /// The stretches between its points, `(from, to)`.
    pub fn bands(&self) -> impl Iterator<Item = ([f32; 2], [f32; 2])> + '_ {
        self.points.windows(2).map(|w| (w[0], w[1]))
    }

    /// Whether it steepens inward (each stretch at least as steep as the one outside it): the
    /// region over it is then convex, and each stretch's plane passes under the rest.
    pub fn steepening(&self) -> bool {
        let mut last = f32::MIN;
        for (a, b) in self.bands() {
            let s = (b[1] - a[1]) / (b[0] - a[0]);
            if s < last - 1e-5 {
                return false;
            }
            last = s;
        }
        true
    }
}

/// What a wing is roofed with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Two slopes up to a ridge along the wing's longer side (or across a join), its ends walled
    /// up under them.
    #[default]
    Gable,
    /// Four slopes meeting at hips.
    Hip,
    /// Hip-and-gable (irimoya): hips low down, a gable set in at their head under the long
    /// slopes, which run on to its verges.
    HipGable,
    /// One slope from the front up to a wall at the back (a lean-to: rising towards a join, if
    /// it has one).
    Shed,
    /// Flat behind a parapet.
    Flat,
    /// A barrel vault along the longer side, its ends walled up under it.
    Vault,
    /// A flat roof with a dome over its middle.
    Dome,
}

impl Kind {
    const NAMES: [(&str, Kind); 7] = [
        ("gable", Kind::Gable),
        ("hip", Kind::Hip),
        ("hip-gable", Kind::HipGable),
        ("shed", Kind::Shed),
        ("flat", Kind::Flat),
        ("vault", Kind::Vault),
        ("dome", Kind::Dome),
    ];

    pub fn named(name: &str) -> Option<Kind> {
        Kind::NAMES.iter().find(|(k, _)| *k == name).map(|(_, c)| *c)
    }

    pub fn names() -> [&'static str; 7] {
        Kind::NAMES.map(|(k, _)| k)
    }

    /// Whether it is pitched (its slopes follow a section).
    pub fn pitched(self) -> bool {
        !matches!(self, Kind::Flat | Kind::Dome)
    }
}

/// How one side of a wing meets what is beside it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum End {
    /// Nothing: eaves, a gable or a parapet.
    #[default]
    Open,
    /// A wall rises past its roof: its slabs run on `reach` past this side to meet it, and it
    /// has no eaves, gable or parapet here.
    Abut(f32),
    /// It runs into the roof of wing `into` (an earlier wing, as high or higher): its slabs carry
    /// on into that one's, kept only over its slope on the side facing this one.
    Valley(usize),
}

/// One wing of a footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wing {
    /// Its walls' outside faces.
    pub rect: Rect,
    /// Where its walls stop (the underside of its roof at the wall line).
    pub top: f32,
    pub kind: Kind,
    /// How each side (front, right, back, left) meets what is beside it.
    pub ends: [End; 4],
    /// How far its roof reaches past each side's wall as eaves (front, right, back, left), at
    /// most its section's overhang (less where a neighbour stands close).
    pub eaves: [f32; 4],
}

/// The shape of a whole roof, the same on every wing of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// Rise over run of a straight slope (a curve's chord).
    pub pitch: f32,
    pub curve: Curve,
    /// How much it curves, 0..1.
    pub amount: f32,
    /// Stretches per slope (the eaves one more): what a curve is made of.
    pub segments: u32,
    /// How far its eaves reach past the walls, at most.
    pub overhang: f32,
    /// Its slabs' thickness, upright.
    pub thick: f32,
    /// How far in from its walls' outside faces the slope's underside meets their top (their
    /// thickness).
    pub rim: f32,
    /// A hip-and-gable's gable: how far up the run, 0..1, its hips stop.
    pub gable_at: f32,
    /// How far its verges reach past a gable.
    pub verge: f32,
    /// A flat roof's parapet over its slab (0: none), and the gap between its crenels (0: a
    /// plain parapet).
    pub parapet: f32,
    pub crenel: f32,
    /// How far a hipped roof's eave corners lift, and how far past the corner they reach (0:
    /// none).
    pub lift: f32,
    pub tip: f32,
    /// A dome's height over its radius.
    pub dome: f32,
    /// Whether a gable's or a vault's ends are walled up under it (not over an open shed).
    pub gables: bool,
}

impl Default for Spec {
    fn default() -> Spec {
        Spec {
            pitch: 0.6,
            curve: Curve::Straight,
            amount: 0.0,
            segments: 1,
            overhang: 0.6,
            thick: 0.3,
            rim: 0.3,
            gable_at: 0.6,
            verge: 0.5,
            parapet: 0.8,
            crenel: 0.0,
            lift: 0.0,
            tip: 0.0,
            dome: 0.8,
            gables: true,
        }
    }
}

/// What a wing's roof rests on: the same supports the length of its ridge, or **bay by bay**,
/// each bay on its own (a corridor's roof on the beams between each two posts). A roof in bays
/// is cut across where they meet, slab, ridge and wall alike, each bay of it resting on that
/// bay's supports and joined to the bay before it ([`crate::Piece::joined`]): whole, it is
/// drawn as the one roof it was; a blow breaks only the bays it reaches, and the rest stand.
#[derive(Clone, Debug, PartialEq)]
pub struct Rests {
    /// Where the bays meet along the ridge, in the building's frame (x where the ridge runs
    /// along x, else z), in order; none: one bay.
    pub joints: Vec<f32>,
    /// What each bay rests on, the lowest along the ridge first: one more than `joints`.
    pub on: Vec<Vec<u16>>,
}

impl Rests {
    /// All of it on `on`.
    pub fn whole(on: &[u16]) -> Rests {
        Rests { joints: Vec::new(), on: vec![on.to_vec()] }
    }

    /// In bays meeting at `joints` (in order), each resting on its own of `on`.
    pub fn bays(joints: Vec<f32>, on: Vec<Vec<u16>>) -> Rests {
        assert_eq!(on.len(), joints.len() + 1, "a bay more than the joints between them");
        assert!(joints.windows(2).all(|w| w[0] < w[1]), "joints in order: {joints:?}");
        Rests { joints, on }
    }

    /// How many bays.
    pub fn count(&self) -> usize {
        self.on.len()
    }

    /// Where bay `i` reaches along the ridge (unbounded at the ends).
    fn span(&self, i: usize) -> [f32; 2] {
        let lo = if i == 0 { f32::MIN } else { self.joints[i - 1] };
        let hi = if i == self.joints.len() { f32::MAX } else { self.joints[i] };
        [lo, hi]
    }

    /// The bays reaching into `lo..hi` along the ridge (by more than a sliver).
    fn reached(&self, lo: f32, hi: f32) -> impl Iterator<Item = usize> + '_ {
        (0..self.count()).filter(move |&i| {
            let [a, c] = self.span(i);
            min(hi, c) - max(lo, a) > 1e-3
        })
    }

    /// What everything from `lo` to `hi` along the ridge rests on: the supports of every bay it
    /// reaches (of the nearest, if it reaches none by more than a sliver).
    fn over(&self, lo: f32, hi: f32) -> Vec<u16> {
        if self.count() == 1 {
            return self.on[0].clone();
        }
        let mut bays: Vec<usize> = self.reached(lo, hi).collect();
        if bays.is_empty() {
            let mid = (lo + hi) * 0.5;
            bays.push(self.joints.iter().filter(|&&j| j < mid).count());
        }
        let mut out: Vec<u16> = Vec::new();
        for s in bays.into_iter().flat_map(|i| self.on[i].iter().copied()) {
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// Every support.
    fn all(&self) -> Vec<u16> {
        self.over(f32::MIN, f32::MAX)
    }
}

/// What a roof is drawn in: its covering, its boarded undersides, its gables' faces and the
/// timbers under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Materials {
    pub cover: u16,
    pub under: u16,
    pub wall: u16,
    pub frame: u16,
}

/// One wing's roof, built: its slabs, the side each falls to (`u8::MAX`: a flat or a dome's
/// piece), its caps, its gables and walls, and what its presentation follows.
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub slabs: Vec<(u16, u8)>,
    pub caps: Vec<u16>,
    pub walls: Vec<u16>,
    /// Pieces on top a roof's furnishing may stand on (a flat roof's slab).
    pub deck: Option<(u16, f32)>,
    /// A flat roof's parapets, each with its box in the building's frame.
    pub rails: Vec<(u16, [f32; 3], [f32; 3])>,
}

/// A wing's roof surface as its presentation follows it (a hook it leaves, [`Surface::dress`]
/// its rafters): the line its slopes start from, the walls' top there, each side's section and
/// slabs (`None`: no slope that side), its slabs' thickness.
#[derive(Clone, Debug)]
pub struct Surface {
    pub line: Rect,
    pub top: f32,
    pub kind: Kind,
    pub thick: f32,
    /// Each side's section and its slabs, stretch by stretch of the section, and along a side
    /// cut into bays bay by bay (else one); `u16::MAX`: no slab there.
    pub sides: [Option<(Section, Vec<Vec<u16>>)>; 4],
    /// Along which side's axis each side reaches (from, to) where it is not cut by a hip.
    pub reach: [[f32; 2]; 4],
    /// Where its bays meet along its ridge ([`Rests::joints`]; along a side cut into bays).
    pub joints: Vec<f32>,
    pub frame: u16,
}

impl Surface {
    /// The underside's height over `(x, z)` of side `k`'s slope.
    pub fn under(&self, k: usize, x: f32, z: f32) -> Option<f32> {
        let (s, _) = self.sides[k].as_ref()?;
        let o = SIDES[k];
        let along = if o[0] == 0.0 { z } else { x };
        let e = (side_line(self.line, k) - along) * (o[0] + o[1]);
        Some(self.top + s.rise(e))
    }

    /// The slab of side `k`'s stretch `band` at `u` along the side (`u16::MAX`: none).
    pub fn slab(&self, k: usize, band: usize, u: f32) -> u16 {
        let Some((_, slabs)) = &self.sides[k] else { return u16::MAX };
        let Some(bays) = slabs.get(band) else { return u16::MAX };
        let i = if bays.len() > 1 { self.joints.iter().filter(|&&j| j < u).count() } else { 0 };
        bays.get(i).copied().unwrap_or(u16::MAX)
    }
}

impl Dress for Surface {
    /// Rafters down each slope's underside, one stretch at a time, every metre and a half, each
    /// with the bay of the slab over it.
    fn dress(&self, d: &mut Dresser) {
        let (rafter, depth) = (0.14, 0.05);
        for k in 0..4 {
            let Some((s, _)) = &self.sides[k] else { continue };
            let [u0, u1] = self.reach[k];
            let n = (((u1 - u0) - 0.6) / 1.5).floor().max(1.0) as usize;
            for j in 0..=n {
                let u = u0 + 0.3 + (u1 - u0 - 0.6) * j as f32 / n as f32;
                // A rafter reaches no further up than the hip on its nearer end.
                let hipped = matches!(self.kind, Kind::Hip | Kind::HipGable);
                let along = if k.is_multiple_of(2) { [self.line[0], self.line[2]] } else { [self.line[1], self.line[3]] };
                let limit = if hipped { min(u - along[0], along[1] - u) } else { f32::MAX };
                for (band, (a, b)) in s.bands().enumerate() {
                    let slab = self.slab(k, band, u);
                    if slab == u16::MAX {
                        continue;
                    }
                    let (e0, e1) = (max(a[0], 0.05), min(b[0], limit) - 0.1);
                    if e1 - e0 < 0.3 {
                        continue;
                    }
                    let at = |e: f32| {
                        let p = on_side(self.line, k, e, u);
                        [p[0], self.top + s.rise(e), p[1]]
                    };
                    d.beam(at(e0), at(e1), rafter, depth, self.frame, slab);
                }
            }
        }
    }
}

/// The line rectangle of a wing: where its slopes' undersides meet its walls' top (the walls'
/// inside faces).
pub fn line_of(w: &Wing, spec: &Spec) -> Rect {
    grow(w.rect, -spec.rim)
}

/// Whether a wing's ridge runs along x.
pub fn along_x(w: &Wing) -> bool {
    let joined = |k: usize| w.ends[k] != End::Open;
    // A ridge runs across a join (into what it meets), else along the longer side.
    if joined(1) || joined(3) {
        return true;
    }
    if joined(0) || joined(2) {
        return false;
    }
    w.rect[2] - w.rect[0] >= w.rect[3] - w.rect[1]
}

/// The side a shed's one slope falls to: low at the front (or the side opposite a join), up to
/// the wall across.
fn shed_low(w: &Wing) -> usize {
    (0..4).find(|&k| w.ends[(k + 2) % 4] != End::Open).unwrap_or(0)
}

/// Whether a wing's bays ([`Rests`]) follow each other along x: along its ridge (a shed's
/// along its high wall).
pub fn bays_x(w: &Wing) -> bool {
    if w.kind == Kind::Shed { shed_low(w).is_multiple_of(2) } else { along_x(w) }
}

/// Along the axis a wing's bays follow ([`bays_x`]): the stretch of the box `lo..hi` (in the
/// building's frame).
fn along_bays(bx: bool, lo: [f32; 3], hi: [f32; 3]) -> [f32; 2] {
    if bx { [lo[0], hi[0]] } else { [lo[2], hi[2]] }
}

/// The sections a wing's sides follow (`None`: no slope that side) and their run.
pub fn sections(w: &Wing, spec: &Spec) -> [Option<Section>; 4] {
    let line = line_of(w, spec);
    let (lw, ld) = (line[2] - line[0], line[3] - line[1]);
    let ax = along_x(w);
    let sloped = |run: f32, k: usize| {
        Some(Section::slope(spec.pitch, run, w.eaves[k] + spec.rim, spec.curve, spec.amount, spec.segments))
    };
    match w.kind {
        Kind::Flat | Kind::Dome => [None, None, None, None],
        Kind::Gable | Kind::Vault => {
            let run = if ax { ld * 0.5 } else { lw * 0.5 };
            let s = |k: usize| {
                if w.kind == Kind::Vault {
                    Some(Section::round(run, spec.pitch * run))
                } else {
                    sloped(run, k)
                }
            };
            if ax { [s(0), None, s(2), None] } else { [None, s(1), None, s(3)] }
        }
        Kind::Hip | Kind::HipGable => {
            let run = min(lw, ld) * 0.5;
            [0, 1, 2, 3].map(|k| {
                let mut s = sloped(run, k)?;
                if w.kind == Kind::HipGable {
                    // A point where the hips stop, so no stretch straddles the gables' feet.
                    let e = run * spec.gable_at;
                    if let Some(at) = s.points.iter().position(|p| p[0] > e + 1e-3)
                        && (s.points[at - 1][0] - e).abs() > 1e-3
                    {
                        let rise = s.rise(e);
                        s.points.insert(at, [e, rise]);
                    }
                    Some(s)
                } else if w.ends[k] == End::Open {
                    Some(s)
                } else {
                    None
                }
            })
        }
        Kind::Shed => {
            let low = shed_low(w);
            let run = if low.is_multiple_of(2) { ld } else { lw };
            let mut out = [None, None, None, None];
            out[low] = sloped(run, low);
            out
        }
    }
}

/// Build the roofs of `wings` (in order: a wing joins only earlier ones) after `spec`, resting on
/// `rests[w]` (a pitched roof in bays, bay by bay; a flat one or a dome whole, on all of them).
/// Each wing's roof is its [`Built`], and leaves its [`Surface`] hook.
pub fn roofs(b: &mut Builder, wings: &[Wing], spec: &Spec, m: Materials, rests: &[Rests]) -> Vec<Built> {
    let mut out: Vec<Built> = Vec::with_capacity(wings.len());
    let mut secs: Vec<[Option<Section>; 4]> = Vec::with_capacity(wings.len());
    for (i, w) in wings.iter().enumerate() {
        let s = sections(w, spec);
        let built = match w.kind {
            Kind::Flat => flat(b, w, spec, m, &rests[i].all(), None),
            Kind::Dome => {
                let mut f = flat(b, w, spec, m, &rests[i].all(), None);
                dome_over(b, w, spec, m, &mut f);
                f
            }
            _ => pitched(b, wings, i, &s, &secs, spec, m, &rests[i]),
        };
        secs.push(s);
        out.push(built);
    }
    out
}

/// A cut in the building's frame through `(e, y)` of side `k` of `line`, its plane rising inward
/// at `slope`, the solid kept under it (`up`: over it).
fn plane(line: Rect, k: usize, e: f32, y: f32, slope: f32, up: bool) -> Cut {
    let o = SIDES[k];
    let p = on_side(line, k, e, 0.0);
    let n = [o[0] * slope, 1.0, o[1] * slope];
    let n = if up { n.map(|v| -v) } else { n };
    ([p[0], y, p[1]], n)
}

/// A box in the building's frame over side `k` of `line` from `e0` to `e1` inward, `u0..u1`
/// along it, `y0..y1`.
fn band_box(line: Rect, k: usize, e: [f32; 2], u: [f32; 2], y: [f32; 2]) -> ([f32; 3], [f32; 3]) {
    let (a, c) = (on_side(line, k, e[0], u[0]), on_side(line, k, e[1], u[1]));
    ([min(a[0], c[0]), y[0], min(a[1], c[1])], [max(a[0], c[0]), y[1], max(a[1], c[1])])
}

/// The wing's extent along side `k`'s axis (x for the front and back), with its eaves or
/// joins either end.
fn extent(w: &Wing, spec: &Spec, k: usize, wings: &[Wing], secs: &[[Option<Section>; 4]]) -> [f32; 2] {
    // The two sides at this side's ends: (the lower end's side, the higher's).
    let (lo_side, hi_side) = if k.is_multiple_of(2) { (3usize, 1usize) } else { (2, 0) };
    let r = w.rect;
    let reach = |s: usize| match w.ends[s] {
        End::Open => w.eaves[s],
        End::Abut(by) => by,
        End::Valley(into) => {
            let _ = &wings[into];
            spec.rim + secs[into].iter().flatten().map(Section::run).fold(0.0, f32::max)
        }
    };
    let lo = if k.is_multiple_of(2) { r[0] } else { r[1] };
    let hi = if k.is_multiple_of(2) { r[2] } else { r[3] };
    [lo - reach(lo_side), hi + reach(hi_side)]
}

/// The valley cut keeping what lies over wing `into`'s slope on its side `k` (the one facing the
/// joining wing), sunk a little into it, near the height `at` over its walls' top.
fn valley(into: &Wing, sec: &Section, spec: &Spec, k: usize, at: f32) -> Cut {
    let line = line_of(into, spec);
    // The stretch that rise falls in; its own plane where the section steepens inward (it passes
    // under the rest), else its chord from the wall line.
    let bands: Vec<_> = sec.bands().collect();
    let (a, c) = bands.iter().copied().find(|(_, c)| c[1] >= at).unwrap_or(bands[bands.len() - 1]);
    let (a, c) = if sec.steepening() { (a, c) } else { ([0.0, sec.rise(0.0)], c) };
    let slope = (c[1] - a[1]) / (c[0] - a[0]);
    plane(line, k, a[0], into.top + a[1] + spec.thick - 0.05, slope, true)
}

#[allow(clippy::too_many_arguments)]
fn pitched(
    b: &mut Builder,
    wings: &[Wing],
    i: usize,
    secs: &[Option<Section>; 4],
    earlier: &[[Option<Section>; 4]],
    spec: &Spec,
    m: Materials,
    rests: &Rests,
) -> Built {
    let w = &wings[i];
    let line = line_of(w, spec);
    let t = spec.thick;
    let hipped = matches!(w.kind, Kind::Hip | Kind::HipGable);
    let mut built = Built::default();
    let mut slabs_by_side: [Vec<Vec<u16>>; 4] = Default::default();
    // Each slab, and how far it reaches along the bays' axis.
    let mut placed: Vec<(u16, [f32; 2])> = Vec::new();
    let mut reach = [[0.0f32; 2]; 4];
    // An irimoya's gables: how far up the run its hips stop.
    let run_all = secs.iter().flatten().map(Section::run).fold(0.0, f32::max);
    let e_gable = if w.kind == Kind::HipGable { run_all * spec.gable_at } else { f32::MAX };
    let ridge_x = along_x(w);
    let bx = bays_x(w);
    for k in 0..4 {
        let Some(s) = &secs[k] else { continue };
        let ext = extent(w, spec, k, wings, earlier);
        // A side along the bays' axis is cut across into them, each slab of it on its bay's
        // supports; another (a hip's end) rests on those of every bay it reaches.
        let cut = rests.count() > 1 && k.is_multiple_of(2) == bx;
        // What its presentation follows: its own extent, not where it runs on into a valley.
        let (lo_side, hi_side) = along_lo_hi(k);
        let own = |s: usize, at: f32, own: f32| if matches!(w.ends[s], End::Valley(_)) { own } else { at };
        let (r_lo, r_hi) = if k.is_multiple_of(2) { (w.rect[0], w.rect[2]) } else { (w.rect[1], w.rect[3]) };
        reach[k] = [own(lo_side, ext[0], r_lo + 0.3), own(hi_side, ext[1], r_hi - 0.3)];
        // The valley cuts where its ends run into another wing's roof.
        let (a_end, b_end) = along_lo_hi(k);
        let mut valleys: Vec<Cut> = Vec::new();
        for end in [a_end, b_end] {
            if let End::Valley(into) = w.ends[end] {
                let facing = (end + 2) % 4;
                if let Some(sec) = &earlier[into][facing] {
                    valleys.push(valley(&wings[into], sec, spec, facing, s.height()));
                }
            }
        }
        for (a, c) in s.bands() {
            let slope = (c[1] - a[1]) / (c[0] - a[0]);
            let mut cuts: Vec<Cut> = vec![
                plane(line, k, a[0], w.top + a[1] + t, slope, false),
                plane(line, k, a[0], w.top + a[1], slope, true),
            ];
            // Where a hipped roof's long side climbs past its gable, it runs between the verges
            // with no hips.
            let over_gable = a[0] >= e_gable - 1e-4;
            let mut u = ext;
            if hipped && !over_gable {
                for (end, nb) in [(a_end, a_end), (b_end, b_end)] {
                    if w.ends[end] == End::Open && secs[nb].is_some() {
                        cuts.push(hip(corner(line, k, nb), k, nb));
                    }
                }
            }
            if over_gable {
                // The gables stand where the hips stop, the verges past them.
                let (lo, hi) = if k.is_multiple_of(2) { (line[0], line[2]) } else { (line[1], line[3]) };
                u = [lo + e_gable - spec.verge, hi - e_gable + spec.verge];
                if (k.is_multiple_of(2)) != ridge_x {
                    slabs_by_side[k].push(vec![u16::MAX]);
                    continue;
                }
            }
            cuts.extend(valleys.iter().copied());
            let y = [w.top + min(a[1], c[1]) - 0.05, w.top + max(a[1], c[1]) + t + 0.05];
            // Bay by bay along a side cut into them, each joined to the one before it.
            let mut row = Vec::new();
            let mut joined = false;
            for bay in 0..if cut { rests.count() } else { 1 } {
                let ub = if cut {
                    let [j0, j1] = rests.span(bay);
                    [max(u[0], j0), min(u[1], j1)]
                } else {
                    u
                };
                let (lo, hi) = band_box(line, k, [a[0], c[0]], ub, y);
                let along = along_bays(bx, lo, hi);
                let hull = if ub[1] - ub[0] > 1e-3 { b.hull(lo, hi, &cuts) } else { None };
                let Some(hull) = hull else {
                    row.push(u16::MAX);
                    joined = false;
                    continue;
                };
                let on = if cut { rests.on[bay].clone() } else { rests.over(along[0], along[1]) };
                let p = b.solid_world(hull, m.cover, m.under, None, Role::Roof, &on, false);
                if joined {
                    b.join(p);
                }
                joined = true;
                built.slabs.push((p, k as u8));
                placed.push((p, along));
                row.push(p);
            }
            slabs_by_side[k].push(row);
        }
    }
    let on: Vec<u16> = built.slabs.iter().map(|s| s.0).collect();
    if on.is_empty() {
        return built;
    }
    // What a cap from `lo` to `hi` along the bays' axis rests on: the slabs it lies on (all of
    // them, for a roof in one bay).
    let under = |lo: f32, hi: f32| -> Vec<u16> {
        if rests.count() == 1 {
            return on.clone();
        }
        let mut out: Vec<u16> = placed.iter().filter(|(_, a)| min(hi, a[1]) - max(lo, a[0]) > 1e-3).map(|(p, _)| *p).collect();
        if out.is_empty() {
            out = on.clone();
        }
        out
    };
    ends(b, w, secs, spec, m, rests, line, e_gable, &mut built);
    caps(b, w, secs, spec, m, line, e_gable, &rests.joints, bx, &under, &mut built);
    if hipped && spec.lift > 0.0 {
        lifted(b, w, secs, spec, m, line, bx, &under, &mut built);
    }
    b.hook(Surface {
        line,
        top: w.top,
        kind: w.kind,
        thick: t,
        sides: [0, 1, 2, 3].map(|k| secs[k].clone().map(|s| (s, slabs_by_side[k].clone()))),
        reach,
        joints: rests.joints.clone(),
        frame: m.frame,
    });
    built
}

/// The sides at the two ends of side `k` (lower along its axis first).
fn along_lo_hi(k: usize) -> (usize, usize) {
    if k.is_multiple_of(2) { (3, 1) } else { (2, 0) }
}

/// The walls under a roof's slopes where it has no slope: a gable's or a vault's ends, a shed's
/// sides and high wall, a hip-and-gable's gables (set in where its hips stop). Each a strip per
/// stretch of the slope over it, cut by that stretch's underside, on the supports of the bays it
/// stands in (a shed's high wall bay by bay, as its slope is).
#[allow(clippy::too_many_arguments)]
fn ends(
    b: &mut Builder,
    w: &Wing,
    secs: &[Option<Section>; 4],
    spec: &Spec,
    m: Materials,
    rests: &Rests,
    line: Rect,
    e_gable: f32,
    built: &mut Built,
) {
    let r = w.rect;
    let rim = spec.rim;
    let ridge_x = along_x(w);
    let bx = bays_x(w);
    for k in 0..4 {
        if w.ends[k] != End::Open {
            continue;
        }
        let gable_face = w.kind == Kind::HipGable;
        if gable_face && (k.is_multiple_of(2)) == ridge_x {
            continue;
        }
        if !gable_face && (secs[k].is_some() || (!spec.gables && w.kind != Kind::Shed)) {
            continue;
        }
        let o = SIDES[k][0] + SIDES[k][1];
        // The wall across this side, from its outside face in (a gable's where its hips stop).
        let at = if gable_face { side_line(line, k) - o * e_gable } else { side_line(r, k) };
        let (lo, hi) = (min(at, at - o * rim), max(at, at - o * rim));
        for j in [(k + 1) % 4, (k + 3) % 4] {
            let Some(s) = &secs[j] else { continue };
            for (a, c) in s.bands() {
                let a0 = if gable_face { max(a[0], e_gable) } else { max(a[0], 0.0) };
                if c[0] - a0 < 1e-3 {
                    continue;
                }
                let slope = (c[1] - a[1]) / (c[0] - a[0]);
                let y0 = w.top + if gable_face { s.rise(e_gable) + spec.thick - 0.05 } else { 0.0 };
                let y1 = w.top + max(a[1], c[1]) + 0.01;
                let (p0, p1) = (on_side(line, j, a0, 0.0), on_side(line, j, c[0], 0.0));
                let (blo, bhi) = if !k.is_multiple_of(2) {
                    ([lo, y0, min(p0[1], p1[1])], [hi, y1, max(p0[1], p1[1])])
                } else {
                    ([min(p0[0], p1[0]), y0, lo], [max(p0[0], p1[0]), y1, hi])
                };
                let under = plane(line, j, a[0], w.top + a[1], slope, false);
                if let Some(h) = b.hull(blo, bhi, &[under]) {
                    let along = along_bays(bx, blo, bhi);
                    built.walls.push(b.solid_world(h, m.wall, m.wall, None, Role::Wall, &rests.over(along[0], along[1]), false));
                }
            }
        }
        // A shed's high wall, up to its slope's top.
        if w.kind == Kind::Shed
            && let Some(s) = &secs[(k + 2) % 4]
        {
            let low = (k + 2) % 4;
            let y1 = w.top + s.height() + spec.thick;
            let (p, q) = s.bands().last().expect("a slope has a stretch");
            let over = plane(line, low, p[0], w.top + p[1] + spec.thick, (q[1] - p[1]) / (q[0] - p[0]), false);
            let (u0, u1) = if k.is_multiple_of(2) { (r[0], r[2]) } else { (r[1], r[3]) };
            let mut joined = false;
            for bay in 0..rests.count() {
                let [j0, j1] = rests.span(bay);
                let (v0, v1) = (max(u0, j0), min(u1, j1));
                let (blo, bhi) =
                    if k.is_multiple_of(2) { ([v0, w.top, lo], [v1, y1, hi]) } else { ([lo, w.top, v0], [hi, y1, v1]) };
                let hull = if v1 - v0 > 1e-3 { b.hull(blo, bhi, &[over]) } else { None };
                let Some(h) = hull else {
                    joined = false;
                    continue;
                };
                let wall = b.solid_world(h, m.wall, m.wall, None, Role::Wall, &rests.on[bay], false);
                if joined {
                    b.join(wall);
                }
                joined = true;
                built.walls.push(wall);
            }
        }
    }
}

/// Caps in the roof's covering: along the ridge (a gable's from verge to verge; bay by bay,
/// cut where they meet at `joints` along the bays' axis, `bays_x`) and down each hip, a stretch at
/// a time, each on the slabs it lies over (`under`, from and to along the bays' axis).
#[allow(clippy::too_many_arguments)]
fn caps(
    b: &mut Builder,
    w: &Wing,
    secs: &[Option<Section>; 4],
    spec: &Spec,
    m: Materials,
    line: Rect,
    e_gable: f32,
    joints: &[f32],
    bays_x: bool,
    under: &dyn Fn(f32, f32) -> Vec<u16>,
    built: &mut Built,
) {
    let t = spec.thick;
    let (cap_w, up, down) = (0.36, 0.16, 0.12);
    let (xm, zm) = ((line[0] + line[2]) * 0.5, (line[1] + line[3]) * 0.5);
    let hipped = matches!(w.kind, Kind::Hip | Kind::HipGable);
    let Some(s) = secs.iter().flatten().next() else { return };
    let ridge = w.top + s.height() + t;
    if w.kind == Kind::Shed {
        return;
    }
    // The ridge.
    let ax = along_x(w);
    let run = s.run();
    let (r0, r1) = {
        let (lo, hi) = if ax { (line[0], line[2]) } else { (line[1], line[3]) };
        let (ka, kb) = if ax { (3usize, 1usize) } else { (2, 0) };
        let end = |k: usize, at: f32, sign: f32| match w.ends[k] {
            End::Open if w.kind == Kind::Hip => at + sign * run,
            End::Open if w.kind == Kind::HipGable => at + sign * (e_gable - spec.verge),
            End::Open => at - sign * (w.eaves[k] + spec.rim),
            End::Abut(by) => at - sign * (by + spec.rim),
            End::Valley(_) => at - sign * spec.rim,
        };
        (end(ka, lo, 1.0), end(kb, hi, -1.0))
    };
    if r1 - r0 > 0.1 {
        // Cut where the bays meet along it, each bay's on that bay's slabs.
        let mut cuts: Vec<f32> = vec![r0];
        cuts.extend(joints.iter().copied().filter(|&j| j > r0 + 1e-3 && j < r1 - 1e-3));
        cuts.push(r1);
        let mut joined = false;
        for c in cuts.windows(2) {
            let (c0, c1) = (c[0], c[1]);
            let (lo, hi) = if ax {
                ([c0, ridge - down, zm - cap_w * 0.5], [c1, ridge + up, zm + cap_w * 0.5])
            } else {
                ([xm - cap_w * 0.5, ridge - down, c0], [xm + cap_w * 0.5, ridge + up, c1])
            };
            let Some(h) = b.hull(lo, hi, &[]) else {
                joined = false;
                continue;
            };
            let along = along_bays(bays_x, lo, hi);
            let cap = b.solid_world(h, m.cover, m.cover, None, Role::Roof, &under(along[0], along[1]), false);
            if joined {
                b.join(cap);
            }
            joined = true;
            built.caps.push(cap);
        }
    }
    if !hipped {
        return;
    }
    // Down each hip: over the diagonal from each corner of the line rectangle, a stretch of
    // the section at a time (the hips of a hip-and-gable stop at its gables).
    for (k, j) in [(0usize, 1usize), (1, 2), (2, 3), (3, 0)] {
        if w.ends[k] != End::Open || w.ends[j] != End::Open {
            continue;
        }
        let c = corner(line, k, j);
        let (o, q) = (SIDES[k], SIDES[j]);
        let stop = if w.kind == Kind::HipGable { e_gable } else { run };
        let reach = min(w.eaves[k], w.eaves[j]) + spec.rim;
        for (a, d) in s.bands() {
            let (e0, e1) = (max(a[0], -reach), min(d[0], stop));
            if e1 - e0 < 0.2 {
                continue;
            }
            let at = |e: f32| [c[0] - (o[0] + q[0]) * e, w.top + s.rise(e) + t, c[1] - (o[1] + q[1]) * e];
            if let Some(h) = hip_cap(b, at(e0), at(e1), cap_w, up, down) {
                let along = along_bays(bays_x, at(e0), at(e1));
                let on = under(min(along[0], along[1]), max(along[0], along[1]));
                built.caps.push(b.solid_world(h, m.cover, m.cover, None, Role::Roof, &on, false));
            }
        }
    }
}

/// A hipped roof's eave corners swept up: a bar over each corner's hip, from the wall line out
/// past the eaves' corner by `tip`, rising `lift` over the eaves there, on the slabs it lies over
/// (`under`, as [`caps`]).
#[allow(clippy::too_many_arguments)]
fn lifted(
    b: &mut Builder,
    w: &Wing,
    secs: &[Option<Section>; 4],
    spec: &Spec,
    m: Materials,
    line: Rect,
    bays_x: bool,
    under: &dyn Fn(f32, f32) -> Vec<u16>,
    built: &mut Built,
) {
    let Some(s) = secs.iter().flatten().next() else { return };
    let t = spec.thick;
    for (k, j) in [(0usize, 1usize), (1, 2), (2, 3), (3, 0)] {
        if w.ends[k] != End::Open || w.ends[j] != End::Open {
            continue;
        }
        let c = corner(line, k, j);
        let (o, q) = (SIDES[k], SIDES[j]);
        let reach = min(w.eaves[k], w.eaves[j]) + spec.rim;
        let foot = [c[0], w.top + s.rise(0.0) + t, c[1]];
        let e = reach + spec.tip;
        let tip = [c[0] + (o[0] + q[0]) * e, w.top + s.rise(-reach) + t + spec.lift, c[1] + (o[1] + q[1]) * e];
        if let Some(h) = hip_cap(b, tip, foot, 0.42, 0.22, t + 0.1) {
            let along = along_bays(bays_x, tip, foot);
            let on = under(min(along[0], along[1]), max(along[0], along[1]));
            built.caps.push(b.solid_world(h, m.cover, m.cover, None, Role::Roof, &on, false));
        }
    }
}

/// A flat roof on a wing: a slab over its walls and, where its sides are open, a parapet `spec`
/// tall (crenellated every `crenel`), each capped by a coping. `deck` overrides the slab's
/// top. Returns the slab as its deck.
pub fn flat(b: &mut Builder, w: &Wing, spec: &Spec, m: Materials, rests: &[u16], deck: Option<f32>) -> Built {
    let r = w.rect;
    let top = w.top;
    let slab_top = deck.unwrap_or(top + spec.thick);
    let lip = |k: usize| if w.ends[k] == End::Open { 0.1 } else { 0.0 };
    let slab = b.piece(
        [r[0] - lip(3), top, r[1] - lip(2)],
        [r[2] + lip(1), slab_top, r[3] + lip(0)],
        m.cover,
        Role::Roof,
        rests,
    );
    let mut built = Built { deck: Some((slab, slab_top)), ..Built::default() };
    if spec.parapet <= 0.0 {
        return built;
    }
    let (py, ph, pt) = (slab_top, spec.parapet, 0.2);
    let cy = py + ph;
    for k in 0..4 {
        if w.ends[k] != End::Open {
            continue;
        }
        // Along the side, from corner to corner (the front and back the whole width).
        let (x0, z0, x1, z1) = (r[0] - lip(3), r[1] - lip(2), r[2] + lip(1), r[3] + lip(0));
        let (lo, hi) = match k {
            0 => ([x0, py, z1 - pt], [x1, cy, z1]),
            2 => ([x0, py, z0], [x1, cy, z0 + pt]),
            1 => ([x1 - pt, py, z0 + pt], [x1, cy, z1 - pt]),
            _ => ([x0, py, z0 + pt], [x0 + pt, cy, z1 - pt]),
        };
        if hi[0] - lo[0] < 0.1 || hi[2] - lo[2] < 0.1 {
            continue;
        }
        let rail = b.piece(lo, hi, m.wall, Role::Rail, &[slab]);
        built.walls.push(rail);
        built.rails.push((rail, lo, hi));
        let co = 0.03;
        b.dress(move |d| d.deco_box([lo[0] - co, cy, lo[2] - co], [hi[0] + co, cy + 0.05, hi[2] + co], m.frame, rail));
        if spec.crenel > 0.0 {
            // Merlons along it, a crenel's gap between them, one at each end.
            let len = if k.is_multiple_of(2) { hi[0] - lo[0] } else { hi[2] - lo[2] };
            let pitch = spec.crenel * 2.0;
            let n = ((len - spec.crenel) / pitch).floor().max(1.0) as usize;
            let gap = (len - spec.crenel * (n as f32 + 1.0)) / n as f32;
            let tall = ph * 0.6;
            for i in 0..=n {
                let s = i as f32 * (spec.crenel + gap);
                let (mlo, mhi) = if k.is_multiple_of(2) {
                    ([lo[0] + s, cy + 0.05, lo[2]], [lo[0] + s + spec.crenel, cy + 0.05 + tall, hi[2]])
                } else {
                    ([lo[0], cy + 0.05, lo[2] + s], [hi[0], cy + 0.05 + tall, lo[2] + s + spec.crenel])
                };
                built.caps.push(b.piece(mlo, mhi, m.wall, Role::Rail, &[rail]));
            }
        }
    }
    built
}

/// A dome over the middle of a flat-roofed wing, on its slab: a drum, then four bands of
/// sixteen facets each, a quarter at a time.
fn dome_over(b: &mut Builder, w: &Wing, spec: &Spec, m: Materials, f: &mut Built) {
    let Some((slab, y0)) = f.deck else { return };
    let r = w.rect;
    let centre = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5];
    let radius = min(r[2] - r[0], r[3] - r[1]) * 0.5 - spec.rim - 0.4;
    if radius < 1.0 {
        return;
    }
    let round = b.round_at(centre);
    let drum = 0.6;
    let mut under = Vec::new();
    for hull in crate::forms::round_prism(b, centre, radius, y0, y0 + drum) {
        under.push(b.solid_world(hull, m.wall, m.wall, round, Role::Wall, &[slab], false));
    }
    f.walls.extend(&under);
    let base = y0 + drum;
    let height = radius * spec.dome;
    let rings: Vec<(f32, f32)> = (0..5).map(|i| (radius * ROUND[i][0], height * ROUND[i][1])).collect();
    let mut last = under;
    for i in 0..4 {
        let ((ra, ya), (rc, yc)) = (rings[i], rings[i + 1]);
        let apex = if rc < 1e-3 { yc } else { ya + (yc - ya) * ra / (ra - rc) };
        let mut band = Vec::new();
        for q in 0..4 {
            let dirs: Vec<[f32; 2]> = (0..5).map(|k| ROUND[(q * 4 + k) % 16]).collect();
            if let Some(h) = frustum(b, centre, &dirs, ra, base + ya, base + apex, base + yc) {
                band.push(b.solid_world(h, m.cover, m.cover, round, Role::Roof, &last, false));
            }
        }
        f.caps.extend(&band);
        last = band;
    }
}

/// A wedge of a cone round `centre` of `radius` at `y0` rising to `apex`, through the arc of
/// `dirs`, cut off at `y1`: its facets' planes are its cuts.
pub fn frustum(b: &Builder, centre: [f32; 2], dirs: &[[f32; 2]], radius: f32, y0: f32, apex: f32, y1: f32) -> Option<Hull> {
    let at = |d: [f32; 2]| [centre[0] + d[0] * radius, centre[1] + d[1] * radius];
    let mut poly = vec![centre];
    poly.extend(dirs.iter().map(|d| at(*d)));
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &poly {
        lo = [min(lo[0], p[0]), min(lo[1], p[1])];
        hi = [max(hi[0], p[0]), max(hi[1], p[1])];
    }
    let mid = {
        let n = poly.len() as f32;
        poly.iter().fold([0.0f32; 2], |c, p| [c[0] + p[0] / n, c[1] + p[1] / n])
    };
    let mut cuts: Vec<Cut> = Vec::new();
    for k in 0..dirs.len() - 1 {
        let (p0, p1) = (at(dirs[k]), at(dirs[k + 1]));
        let a = [p0[0], y0, p0[1]];
        let ab = [p1[0] - p0[0], 0.0, p1[1] - p0[1]];
        let at_ = [centre[0] - p0[0], apex - y0, centre[1] - p0[1]];
        let mut n = [ab[1] * at_[2] - ab[2] * at_[1], ab[2] * at_[0] - ab[0] * at_[2], ab[0] * at_[1] - ab[1] * at_[0]];
        if n[1] < 0.0 {
            n = n.map(|v| -v);
        }
        cuts.push((a, n));
    }
    for (a, c) in [(centre, at(dirs[0])), (at(dirs[dirs.len() - 1]), centre)] {
        if (a[0] - c[0]).abs() < 1e-6 || (a[1] - c[1]).abs() < 1e-6 {
            continue;
        }
        let o = crate::forms::outward(a, c, mid);
        cuts.push(([a[0], y0, a[1]], [o[0], 0.0, o[1]]));
    }
    b.hull([lo[0], y0, lo[1]], [hi[0], min(y1, apex), hi[1]], &cuts)
}

/// A tier of roof round a storey (a pent roof, a pagoda's): four slabs falling along `section`
/// from the line of `inner` (their undersides at `y` there) out past it, meeting at hips. Returns
/// the slabs (front, right, back, left) and leaves their [`Surface`].
pub fn ring(b: &mut Builder, inner: Rect, section: &Section, y: f32, thick: f32, m: Materials, rests: &[u16]) -> Vec<u16> {
    let reach = section.overhang();
    let outer = grow(inner, reach);
    let mut out = Vec::new();
    for k in 0..4 {
        for (a, c) in section.bands() {
            if a[0] >= 0.0 {
                continue;
            }
            let c = if c[0] > 0.0 { [0.0, section.rise(0.0)] } else { c };
            let slope = (c[1] - a[1]) / (c[0] - a[0]);
            let (j0, j1) = ((k + 1) % 4, (k + 3) % 4);
            let cuts = [
                plane(inner, k, a[0], y + a[1] + thick, slope, false),
                plane(inner, k, a[0], y + a[1], slope, true),
                hip(corner(inner, k, j0), k, j0),
                hip(corner(inner, k, j1), k, j1),
            ];
            let u = if k.is_multiple_of(2) { [outer[0], outer[2]] } else { [outer[1], outer[3]] };
            let ys = [y + min(a[1], c[1]) - 0.05, y + max(a[1], c[1]) + thick + 0.05];
            let (lo, hi) = band_box(inner, k, [a[0], c[0] + 0.1], u, ys);
            if let Some(h) = b.hull(lo, hi, &cuts) {
                let p = b.solid_world(h, m.cover, m.under, None, Role::Roof, rests, false);
                out.push(p);
            }
        }
    }
    out
}

/// A hip's cap from `foot` up to `head`, both on the line where two slabs meet, in the
/// building's frame: a bar `width` across standing `up` over that line and reaching `down` into
/// the slabs.
pub fn hip_cap(b: &Builder, foot: [f32; 3], head: [f32; 3], width: f32, up: f32, down: f32) -> Option<Hull> {
    let d = [head[0] - foot[0], head[1] - foot[1], head[2] - foot[2]];
    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if flat < 0.3 {
        return None;
    }
    let side = [-d[2] / flat, 0.0, d[0] / flat];
    // Up across the bar, square to it: (side × d), turned to rise.
    let mut n = [side[1] * d[2] - side[2] * d[1], side[2] * d[0] - side[0] * d[2], side[0] * d[1] - side[1] * d[0]];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n = n.map(|v| v / l);
    if n[1] < 0.0 {
        n = n.map(|v| -v);
    }
    let at = |p: [f32; 3], k: [f32; 3], s: f32| [p[0] + k[0] * s, p[1] + k[1] * s, p[2] + k[2] * s];
    let r = width * 0.5 + up + down;
    let lo = [min(foot[0], head[0]) - r, min(foot[1], head[1]) - r, min(foot[2], head[2]) - r];
    let hi = [max(foot[0], head[0]) + r, max(foot[1], head[1]) + up, max(foot[2], head[2]) + r];
    let neg = |k: [f32; 3]| k.map(|v| -v);
    // Its ends: square across the foot, and no further than the head.
    let along = [d[0] / flat, 0.0, d[2] / flat];
    let cuts = [
        (at(foot, side, width * 0.5), side),
        (at(foot, side, -width * 0.5), neg(side)),
        (at(foot, n, up), n),
        (at(foot, n, -down), neg(n)),
        (foot, neg(along)),
        (head, along),
    ];
    b.hull(lo, hi, &cuts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_section_rises_at_its_pitch_and_a_swept_one_meets_it_at_the_ridge() {
        let s = Section::slope(0.5, 4.0, 1.0, Curve::Straight, 0.0, 3);
        assert!((s.rise(2.0) - 1.0).abs() < 1e-5 && (s.rise(-1.0) + 0.5).abs() < 1e-5);
        let c = Section::slope(0.5, 4.0, 1.0, Curve::Sweep, 0.4, 3);
        assert!((c.height() - 2.0).abs() < 1e-5 && c.rise(0.0).abs() < 1e-6);
        assert!(c.rise(2.0) < 1.0, "a swept slope sags under its chord");
        assert!(c.steepening() && !Section::slope(0.5, 4.0, 1.0, Curve::Bell, 0.4, 3).steepening());
        // The eaves carry on at the main part's slope at the wall line.
        let first = (c.points[2][1] - c.points[1][1]) / (c.points[2][0] - c.points[1][0]);
        let eaves = (c.points[1][1] - c.points[0][1]) / (c.points[1][0] - c.points[0][0]);
        assert!(eaves < first + 1e-5);
    }

    #[test]
    fn a_round_section_climbs_a_quarter_circle() {
        let s = Section::round(3.0, 3.0);
        assert_eq!(s.points.len(), 5);
        assert!((s.height() - 3.0).abs() < 1e-5 && s.rise(0.0).abs() < 1e-6);
    }
}
