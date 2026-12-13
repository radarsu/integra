//! Strand hair: a model's locks kept as a **groom** (guide curves with the width, layering,
//! clumping and colours of each lock) and grown into thousands of individual strands when the
//! model is drawn, the way film and UE5 grooms render hair, instead of textured cards.
//!
//! ```text
//! guides (cards.rs) ──bake──► Groom { locks }  (small: what an asset stores)
//! Groom::strands() ──► Strands { points }      (at load, deterministic: every strand a polyline)
//!   each lock: `count` strands spread across its width and depth, gathered towards the tip by
//!   `clump`, waving by `wave`, tips staggered by `stagger`; shuffled, so any first share of the
//!   strands is an even thinning (level of detail)
//! ```
//!
//! A strand point is 24 bytes ([`StrandPoint`]): its position, colour and width, the hair
//! volume's normal, how far along the strand and how deep in the volume it is, and its bones.
//! The renderer draws every segment between neighbouring points as a thin ribbon facing the eye,
//! about a pixel wide or its true width if wider (solid unless it is a fine tip), and shades it as
//! a fibre. Growing keeps strands just off the skin and under (or over) what the head wears
//! ([`Cover`]); the depth a point carries is from [`Lock::outer`], how much hair lies over it.

use bytemuck::{Pod, Zeroable};
use integra_math::ease::smoothstep;
use integra_math::vec;

use super::cards::{Guide, directions, hair_rng};
use super::cover::{Cover, locate};
use super::strands::Column;
use super::{Hair, Scalp};
use crate::math::V3;

/// Set in [`StrandPoint::info`]`[3]` on the last point of a strand: no segment starts there.
pub const LAST: u8 = 0x80;
/// The widest strand a point can encode (metres): [`StrandPoint::color`]`[3]` is a share of it.
pub const MAX_WIDTH: f32 = 0.001;
/// Points per strand at most.
pub const MAX_POINTS: usize = 24;
/// Steps of [`Strands::lod`].
pub const LOD_STEPS: usize = 64;
/// The most strands one groom grows.
pub const MAX_STRANDS: usize = 120_000;

/// One lock of a groom: a guide curve and how its strands spread around it. Model space.
#[derive(Clone, Debug, PartialEq)]
pub struct Lock {
    /// The centreline, root first.
    pub points: Vec<V3>,
    /// Per point, unit: across the lock (its width) and out of the hair's volume (its depth).
    pub across: Vec<V3>,
    pub out: Vec<V3>,
    /// Width at the root, metres.
    pub width: f32,
    /// 0 keeps the width to the tip .. 1 narrows to a point.
    pub taper: f32,
    /// 0 strands stay spread .. 1 gathered into a point at the tip.
    pub clump: f32,
    /// Depth of the lock as a share of its width: 0 a flat ribbon .. 1 a round bundle.
    pub round: f32,
    /// Waves of single strands, metres at the tip.
    pub wave: f32,
    /// How unevenly the tips end: 0 all at the tip .. 1 some at half the length.
    pub stagger: f32,
    /// Strands in the lock.
    pub count: u16,
    /// 0 against the scalp .. 1 outermost (shading: occlusion and highlights).
    pub depth: f32,
    pub random: f32,
    /// Linear RGB at the root and at the tip.
    pub root: [f32; 3],
    pub tip: [f32; 3],
    /// The bone carrying the root, and the bone the strands blend towards: a head's hair is its
    /// head's, its tips following a secondary bone; a coat's lock is the skin's two strongest
    /// bones under its root.
    pub root_bone: u8,
    pub tip_bone: u8,
    /// The tip bone's weight at the root and at the tip of every strand (eased between from a
    /// tenth of the way along): `[0, 1]` for tips that follow their own bone, both the same for
    /// a coat's lock, which moves as the skin under it does.
    pub blend: [f32; 2],
    /// How the lock meets what the head wears.
    pub pass: Pass,
    /// Per point: how far out in the hair's volume it is, 0 under the most hair .. 1 nothing
    /// over it (from how many locks lie over it at bake): the hair's self-shadowing.
    pub outer: Vec<f32>,
}

/// How a lock meets what the head wears ([`Cover`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// It runs under it: pressed in under it, and near it.
    Under,
    /// It runs over it: kept outside it.
    Over,
    /// It never reaches it (hair above a band that stays above it): left as it is.
    Free,
}

/// A model's hair as strands: what is baked and stored; [`Groom::strands`] grows the strands.
/// A head's hair (from a recipe's `hair`) has a scalp; a beast's coat (carried by its imported
/// mesh, [`super::coat`]) has none: its locks are rooted on the skin and move with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Groom {
    /// The hair's material (roughness, transmission, rim).
    pub material: u8,
    /// The head under the hair (no strand goes inside it); none for a coat.
    pub scalp: Option<Scalp>,
    /// Strand width at the root, metres.
    pub width: f32,
    /// The size (metres) whose height on screen decides how many of the strands are drawn
    /// ([`Strands::detail`]): a head's ([`HEAD_DETAIL`]) for its hair, larger for a beast's coat,
    /// whose fewer strands each stand for many hairs and so are thinned later.
    pub detail: f32,
    /// How far apart a strand's points are (metres): more for a short coat than for long hair.
    pub segment: f32,
    pub locks: Vec<Lock>,
    /// What the head wears over the hair (hair is pressed under it).
    pub cover: Option<Cover>,
}

/// [`Groom::detail`] for a head's hair: its height, metres.
pub const HEAD_DETAIL: f32 = 0.25;
/// [`Groom::segment`] for a head's hair, metres.
pub const HEAD_SEGMENT: f32 = 0.011;

/// One point of a strand, as the renderer reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct StrandPoint {
    /// Model space.
    pub position: [f32; 3],
    /// Linear RGB, square-rooted (precision in the darks), and the width here as a share of
    /// [`MAX_WIDTH`].
    pub color: [u8; 4],
    /// The hair volume's outward normal (octahedral, two bytes); along the strand (0 root .. 255
    /// at its lock's tip); depth in the volume (0 against the scalp .. 255 outermost).
    pub frame: [u8; 4],
    /// Random per strand; the tip bone's weight; the tip bone; the root bone (low 7 bits) with
    /// [`LAST`] on a strand's last point.
    pub info: [u8; 4],
}

/// Grown strands: polylines one after another (a segment joins every point to the next unless
/// the point is a strand's [`LAST`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strands {
    pub points: Vec<StrandPoint>,
    pub count: u32,
    /// `lod[k]`: the points of the first `count * k / LOD_STEPS` strands (`LOD_STEPS + 1`
    /// entries). Strands are shuffled, so drawing only the first share thins the hair evenly.
    pub lod: Vec<u32>,
    /// Its groom's [`Groom::detail`]: the renderer draws all of the strands once this size fills
    /// a third of the screen's height, fewer as it shrinks.
    pub detail: f32,
}

impl Strands {
    /// Points to draw for `share` (0..1) of the strands.
    pub fn points_for(&self, share: f32) -> u32 {
        let k = (share.clamp(0.0, 1.0) * LOD_STEPS as f32).ceil() as usize;
        self.lod.get(k.min(LOD_STEPS)).copied().unwrap_or(self.points.len() as u32)
    }
}

/// How the strands of a kind of lock spread (the columns cards are cut from).
struct Style {
    density: f32,
    clump: f32,
    round: f32,
    stagger: f32,
    wave: f32,
}

fn style(column: Column) -> Style {
    let s = |density, clump, round, stagger, wave| Style { density, clump, round, stagger, wave };
    match column {
        Column::Dense => s(1.0, 0.12, 0.35, 0.25, 0.5),
        Column::Loose => s(0.9, 0.3, 0.45, 0.35, 1.0),
        Column::Clumped => s(0.9, 0.6, 0.5, 0.4, 0.8),
        Column::Spike => s(1.0, 0.92, 1.0, 0.15, 0.4),
        Column::WavyLoose => s(0.9, 0.3, 0.45, 0.35, 2.0),
        Column::WavyClumped => s(0.9, 0.62, 0.5, 0.4, 1.6),
        Column::Scalp => s(1.0, 0.0, 0.2, 0.3, 0.3),
        Column::Flyaway => s(0.18, 0.05, 0.8, 0.5, 4.0),
    }
}

/// The groom of `hair` from its guides (see [`super::cards::guides`]), pressed under what the
/// head wears (`cover`): each lock passes under it, or over it where it clearly runs outside it
/// (a ponytail falling clear of a band's knot) or its group says `over`. Locks entirely under
/// it (a beard under a mask) are left out. Under a hood (`hooded`) every lock passes under it.
pub(crate) fn from_guides(hair: &Hair, guides: &[Guide], cover: Option<&Cover>, hooded: bool) -> Groom {
    let shell = cover.map(|c| c.shell(&hair.scalp));
    let mut locks: Vec<Lock> = Vec::with_capacity(guides.len());
    for g in guides.iter().filter(|g| g.points.len() >= 2) {
        let mut points = g.points.clone();
        let mut pass = if g.over && !hooded { Pass::Over } else { Pass::Under };
        if let (Some(cover), Some(shell)) = (cover, &shell) {
            let crossing: Vec<(V3, f32, f32)> = points
                .iter()
                .skip(1)
                .filter_map(|&p| {
                    let (d, h) = locate(&hair.scalp, p);
                    cover.raw(d).map(|top| (d, h, top))
                })
                .collect();
            // How far outside the gear the lock runs where it crosses it.
            let clear = crossing.iter().map(|&(_, h, top)| h - top).fold(f32::INFINITY, f32::min);
            // A lock rooted under the gear stays under it; one from elsewhere passes over where
            // it runs well clear of it (a ponytail past a band's knot), and one that never
            // reaches it is free.
            let (root_d, root_h) = locate(&hair.scalp, points[0]);
            let rooted_under = cover.raw(root_d).is_some_and(|top| root_h < top);
            if pass == Pass::Under && !rooted_under {
                if crossing.is_empty() {
                    pass = Pass::Free;
                } else if clear > 0.03 && !hooded {
                    pass = Pass::Over;
                }
            }
            if pass == Pass::Under && points.iter().all(|&p| cover.covers_around(locate(&hair.scalp, p).0, 1)) {
                continue;
            }
            if pass != Pass::Free {
                for p in points.iter_mut().skip(1) {
                    *p = shell.apply(*p, pass == Pass::Over);
                }
            }
        }
        let dirs = directions(&points);
        let shaped = Guide { points: points.clone(), ..g.clone() };
        let across = shaped.across_directions();
        let out: Vec<V3> = (0..points.len())
            .map(|j| {
                let o = match &g.radial {
                    Some(radial) => radial[j],
                    None => across[j].cross(dirs[j]),
                };
                let o = o - dirs[j] * o.dot(dirs[j]);
                if o.length() < 1e-5 { across[j].cross(dirs[j]).normalize() } else { o.normalize() }
            })
            .collect();
        let s = style(g.column);
        let round = if g.cards >= 2 { 1.0 } else { s.round };
        let count =
            (hair.strands_per_lock as f32 * g.density * s.density * (0.75 + 0.5 * round)).round().clamp(1.0, 400.0);
        locks.push(Lock {
            outer: vec![1.0; points.len()],
            points,
            across,
            out,
            width: g.width,
            taper: g.taper,
            clump: s.clump.max(g.clump * 0.7),
            round,
            wave: hair.frizz * 0.006 * s.wave + g.curl * 0.002,
            stagger: (s.stagger + g.messy * 0.3).min(0.8),
            count: count as u16,
            depth: g.depth,
            random: g.random,
            root: g.root,
            tip: g.tip,
            root_bone: hair.bone as u8,
            tip_bone: g.tip_bone as u8,
            blend: if g.tip_bone == hair.bone { [0.0, 0.0] } else { [0.0, 1.0] },
            pass,
        });
    }
    shade(&mut locks);
    Groom {
        material: hair.material,
        scalp: Some(hair.scalp),
        width: hair.strand_width,
        detail: HEAD_DETAIL,
        segment: HEAD_SEGMENT,
        locks,
        cover: cover.cloned(),
    }
}

/// How much hair lies over each lock point (along its outward direction): every other lock's
/// point within `REACH` outwards and about its half-width sideways counts, nearer ones more.
/// [`Lock::outer`] is the light that gets through, `exp(-count)`: a coherent darkening of the
/// inside of the hair's volume that the renderer uses as its self-shadowing.
pub(super) fn shade(locks: &mut [Lock]) {
    use std::collections::HashMap;
    const REACH: f32 = 0.03;
    const CELL: f32 = 0.03;
    let key = |p: V3| ((p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32, (p.z / CELL).floor() as i32);
    let mut grid: HashMap<(i32, i32, i32), Vec<(u32, u32)>> = HashMap::new();
    for (a, l) in locks.iter().enumerate() {
        for (k, &p) in l.points.iter().enumerate() {
            grid.entry(key(p)).or_default().push((a as u32, k as u32));
        }
    }
    let mut outer: Vec<Vec<f32>> = Vec::with_capacity(locks.len());
    for (a, l) in locks.iter().enumerate() {
        let mut values = Vec::with_capacity(l.points.len());
        for (k, &p) in l.points.iter().enumerate() {
            let n = l.out[k];
            let (x, y, z) = key(p);
            let mut count = 0.0f32;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &(b, j) in grid.get(&(x + dx, y + dy, z + dz)).map_or(&[][..], |v| v.as_slice()) {
                            if b as usize == a {
                                continue;
                            }
                            let other = &locks[b as usize];
                            let d = other.points[j as usize] - p;
                            let up = d.dot(n);
                            if !(0.0005..REACH).contains(&up) {
                                continue;
                            }
                            let side = (d - n * up).length();
                            let half = other.width * 0.5 + 0.004;
                            if side < half {
                                // A lock is opaque across its middle, thinner at its edges and
                                // where it has tapered.
                                let t = j as f32 / (other.points.len() - 1).max(1) as f32;
                                let body = (1.0 - other.taper * 0.7 * t) * (1.0 - side / half);
                                count += body * (1.0 - up / REACH) * (0.4 + 0.6 * other.depth);
                            }
                        }
                    }
                }
            }
            values.push((-0.55 * count).exp());
        }
        outer.push(values);
    }
    for (l, o) in locks.iter_mut().zip(outer) {
        l.outer = o;
    }
}

/// Catmull-Rom through `points` (evenly spaced along the curve) at `t` in 0..1.
fn curve(points: &[V3], t: f32) -> V3 {
    let n = points.len();
    let x = t.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (x.floor() as usize).min(n - 2);
    let f = x - i as f32;
    let at = |k: isize| points[k.clamp(0, n as isize - 1) as usize];
    let (p0, p1, p2, p3) = (at(i as isize - 1), at(i as isize), at(i as isize + 1), at(i as isize + 2));
    let (f2, f3) = (f * f, f * f * f);
    (p1 * 2.0 + (p2 - p0) * f + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * f2 + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * f3) * 0.5
}

/// A unit direction along per-point unit vectors at `t`.
fn frame(vectors: &[V3], t: f32) -> V3 {
    let n = vectors.len();
    let x = t.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (x.floor() as usize).min(n - 2);
    let v = vectors[i].lerp(vectors[i + 1], x - i as f32);
    if v.length() < 1e-6 { vectors[i] } else { v.normalize() }
}

/// A per-point value at `t` in 0..1 (linear).
fn scalar(values: &[f32], t: f32) -> f32 {
    let n = values.len();
    if n < 2 {
        return values.first().copied().unwrap_or(1.0);
    }
    let x = t.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (x.floor() as usize).min(n - 2);
    values[i] + (values[i + 1] - values[i]) * (x - i as f32)
}

fn length(points: &[V3]) -> f32 {
    points.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// A direction as two bytes on the octahedron ([`vec::octahedral`] quantised).
fn octahedral(v: V3) -> [u8; 2] {
    let [x, y] = vec::octahedral(v.to_array());
    [byte(x * 0.5 + 0.5), byte(y * 0.5 + 0.5)]
}

/// Decode [`octahedral`].
pub fn from_octahedral(b: [u8; 2]) -> V3 {
    V3::from(vec::from_octahedral([b[0] as f32 / 255.0 * 2.0 - 1.0, b[1] as f32 / 255.0 * 2.0 - 1.0]))
}

fn byte(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// One strand to grow: where in its lock, and its own randomness.
struct Seed {
    lock: u32,
    /// Across (-0.5..0.5 of the width) and in depth (-0.5..0.5 of the thickness).
    u: f32,
    v: f32,
    /// Share of the lock's length it reaches, and where it starts (metres from the root: hairs
    /// at a hairline or a parting start a little apart, so it thins out instead of ending in a
    /// line).
    reach: f32,
    start: f32,
    random: f32,
    bright: f32,
    width: f32,
    phase: [f32; 2],
    frequency: f32,
    stray: f32,
}

impl Groom {
    /// Strands in all.
    pub fn strand_count(&self) -> usize {
        self.locks.iter().map(|l| l.count as usize).sum::<usize>().min(MAX_STRANDS)
    }

    /// Grow every strand. Deterministic: the same groom always grows the same strands.
    pub fn strands(&self) -> Strands {
        let mut rng = hair_rng(0x5EED_0000 ^ self.locks.len() as u64);
        let mut seeds = Vec::with_capacity(self.strand_count());
        'locks: for (k, lock) in self.locks.iter().enumerate() {
            let n = lock.count.max(1) as usize;
            for j in 0..n {
                if seeds.len() >= MAX_STRANDS {
                    break 'locks;
                }
                // Stratified across the width, scattered in depth; the outer strands of a lock
                // end sooner, so a lock thins out towards its edges and tip.
                let u = (j as f32 + rng.range(0.1, 0.9)) / n as f32 - 0.5;
                let v = rng.signed() * 0.5;
                let edge = (u.abs() * 2.0).powi(2);
                let short = rng.unit().powf(1.6) * lock.stagger;
                let reach = (1.0 - short * (0.55 + 0.45 * edge)).clamp(0.3, 1.0);
                let r = rng.unit();
                let light = if rng.unit() < 0.04 { 1.12 } else { 1.0 };
                seeds.push(Seed {
                    lock: k as u32,
                    u,
                    v,
                    reach,
                    start: rng.unit().powi(3) * 0.015,
                    random: r,
                    // Strands differ a little; whole locks a little more (coherent variation).
                    bright: (1.0 + rng.signed() * 0.07) * light * (1.0 + (lock.random - 0.5) * 0.14),
                    width: 0.75 + 0.5 * rng.unit(),
                    phase: [rng.range(0.0, std::f32::consts::TAU), rng.range(0.0, std::f32::consts::TAU)],
                    frequency: rng.range(1.2, 3.2),
                    stray: if rng.unit() < 0.03 { rng.range(0.5, 1.0) } else { 0.0 },
                });
            }
        }
        // Shuffle (Fisher-Yates), so every leading share of the strands covers the whole head.
        for i in (1..seeds.len()).rev() {
            let j = ((rng.unit() * (i + 1) as f32) as usize).min(i);
            seeds.swap(i, j);
        }

        let shell = self.scalp.map(|s| 1.0 + 0.0008 / s.r.max_element());
        let cover = self.cover.as_ref().zip(self.scalp.as_ref()).map(|(c, scalp)| c.shell(scalp));
        // A head's hair keeps five points to a strand however short it is (its curls and tapers);
        // a coat's short, straight guard hairs need fewer.
        let least = if self.scalp.is_some() { 5 } else { 3 };
        let mut out = Strands {
            points: Vec::with_capacity(seeds.len() * 14),
            count: seeds.len() as u32,
            lod: Vec::new(),
            detail: self.detail,
        };
        let mut lod = vec![0u32; LOD_STEPS + 1];
        let mut next_step = 1;
        for (index, s) in seeds.iter().enumerate() {
            while next_step <= LOD_STEPS && index >= seeds.len() * next_step / LOD_STEPS {
                lod[next_step] = out.points.len() as u32;
                next_step += 1;
            }
            let lock = &self.locks[s.lock as usize];
            let full = length(&lock.points);
            let begin = (s.start / full.max(1e-3)).min(s.reach * 0.5);
            let total = full * (s.reach - begin);
            let n = ((total / self.segment.max(0.002)).ceil() as usize + 1).clamp(least, MAX_POINTS);
            for p in 0..n {
                let last = p + 1 == n;
                let along = begin + (s.reach - begin) * p as f32 / (n - 1) as f32;
                let centre = curve(&lock.points, along);
                let across = frame(&lock.across, along);
                let outward = frame(&lock.out, along);
                let side = outward.cross(across);
                // The lock narrows (taper) and gathers its strands towards the tip (clump).
                let spread = lock.width
                    * (1.0 - lock.taper * along.powf(1.3)).max(0.06)
                    * (1.0 - lock.clump * 0.88 * smoothstep(0.15, 1.0, along));
                let thickness = spread * (0.15 + 0.85 * lock.round);
                let mut position = centre + across * (s.u * spread) + outward * (s.v * thickness);
                // Single strands wave a little, more towards the tip; strays wander off.
                // (In proportion on short locks: a beard's hairs wave and stray by millimetres.)
                let short = (full / 0.08).min(1.0);
                let wave = (lock.wave * (0.6 + 0.8 * s.random) + s.stray * 0.012) * along.powf(1.4) * short;
                let phase = std::f32::consts::TAU * s.frequency * along;
                position += (side * (phase + s.phase[0]).sin() + outward * (phase * 0.7 + s.phase[1]).sin()) * wave;
                position += outward * (s.stray * 0.006 * along * along * short);
                let position = match &cover {
                    Some(cover) => {
                        let position = cover.keep_out(position);
                        match lock.pass {
                            Pass::Free => position,
                            pass => cover.apply(position, pass == Pass::Over),
                        }
                    }
                    None => match (self.scalp, shell) {
                        (Some(scalp), Some(shell)) => scalp.push_out(position, shell),
                        _ => position,
                    },
                };

                let tint = smoothstep(0.0, 0.55, along);
                let root = smoothstep(0.0, 0.12, along) * 0.1 + 0.9;
                let colour = (0..3).map(|c| {
                    let base = lock.root[c] + (lock.tip[c] - lock.root[c]) * tint;
                    byte((base * s.bright * root).max(0.0).sqrt())
                });
                let colour: Vec<u8> = colour.collect();
                // Hair is finer where it leaves the scalp (a soft hairline) and tapers to a fine
                // point: the last part of a strand narrows to under half its width (the renderer draws what is under a pixel wide as partial coverage,
                // so tips go soft and wispy while the body of the hair stays opaque).
                let thin = (1.0 - 0.55 * smoothstep(0.7, 1.0, p as f32 / (n - 1) as f32))
                    * (0.3 + 0.7 * smoothstep(0.0, (full * 0.2).min(0.012), along * full));
                let width = self.width * s.width * thin;
                let normal = match self.scalp {
                    Some(scalp) => (outward * 0.8 + (position - scalp.c).normalize() * 0.2).normalize(),
                    None => outward,
                };
                let [ox, oy] = octahedral(normal);
                let outer = scalar(&lock.outer, along);
                let depth = (outer * (0.8 + 0.2 * (s.v + 0.5)) * (0.55 + 0.45 * lock.depth)).clamp(0.0, 1.0);
                let [from, to] = lock.blend;
                let weight = from + (to - from) * smoothstep(0.1, 1.0, along);
                out.points.push(StrandPoint {
                    position: position.to_array(),
                    color: [colour[0], colour[1], colour[2], byte(width / MAX_WIDTH)],
                    frame: [ox, oy, byte(along), byte(depth)],
                    info: [
                        byte(s.random),
                        byte(weight),
                        lock.tip_bone,
                        (lock.root_bone & 0x7f) | if last { LAST } else { 0 },
                    ],
                });
            }
        }
        while next_step <= LOD_STEPS {
            lod[next_step] = out.points.len() as u32;
            next_step += 1;
        }
        out.lod = lod;
        out
    }
}
