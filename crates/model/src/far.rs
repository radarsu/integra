//! A model's **far level of detail**: its triangles simplified for when it is small on screen,
//! over the same vertices (fewer of them used), so it is drawn from the same buffers, skinned the
//! same way and textured with the same maps. Nothing is added but a second list of triangles
//! ([`Far::indices`]); hair cards and cloth are drawn as they are at any distance.
//!
//! The recipe says from how far it is worth drawing (`"far": { "from": 30 }`: metres, on a
//! [`LINES`]-line screen at the game's [`FOV_DEGREES`]° view). Baking simplifies it as far as
//! [`PIXELS`] of a pixel there allows, then measures how far its surface strays from the full
//! mesh's, both ways ([`Far::error`], metres). The renderer draws it wherever that is under
//! [`PIXELS`] of a pixel on screen ([`stands_in`]), so it takes over where the two differ by less
//! than half a pixel and never shows the switch: no band, no fade, nothing to keep from frame to
//! frame.
//!
//! **Simplifying** is quadric edge collapse (Garland and Heckbert): each edge collapses onto one
//! of its ends (no new vertex), in passes, the collapses that move the surface least first, until
//! the next would move it more than allowed. What keeps the far mesh the same creature:
//! - no collapse leaves a point of the surface it folds away farther from the triangles that take
//!   its place than allowed (the quadrics alone average that away);
//! - where texture charts or materials meet (several vertices at one position), a vertex only
//!   slides along that seam, both sides together, so maps and materials stay where they were; no
//!   triangle turns over in its map, and a chart's edge loses only corners that bulge out of it
//!   (cutting one that bends in would sample what lies past it: [`UV_SLACK`]);
//! - an open border only slides along itself, held there harder than the surface is; a
//!   double-sided sheet's back is a surface of its own;
//! - a vertex where more than that meets stays;
//! - a collapse never turns a triangle over, and never merges vertices skinned unlike each other
//!   ([`SKIN_SLACK`]), so the far mesh bends at its joints as the full one does.

use std::collections::HashMap;

use integra_math::vec::closest_on_triangle;
use serde::Deserialize;

use crate::bake::{TEXTURED, Vertex};

/// The screen the recipe's `from` is measured on: its height in pixels...
pub const LINES: f32 = 1080.0;
/// ...and its vertical field of view (the game's).
pub const FOV_DEGREES: f32 = 70.0;
/// The most of a pixel a far level may stray from the full mesh wherever it is drawn.
pub const PIXELS: f32 = 0.5;
/// How far outside its chart (in texture coordinates, 0..1 across the map) a far level's
/// triangle may reach where it cuts across a chart's edge that bends in: about a texel and a
/// half of a 1024 map, what its charts' padding holds.
pub const UV_SLACK: f64 = 1.5 / 1024.0;
/// How unlike two vertices' skinning may be (the share of their weights on different bones,
/// 0..1) for one to collapse onto the other.
pub const SKIN_SLACK: f32 = 0.4;

/// The recipe's `far`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarSpec {
    /// From how far it is drawn simplified, metres (on a [`LINES`]-line screen at [`FOV_DEGREES`]°).
    pub from: f32,
    /// The least share of its strands drawn (from 0.01 to 1), however small it is on screen: a
    /// coat far off drawn as a few strands, each as much wider (the renderer's own least if not
    /// given).
    #[serde(default)]
    pub strands: Option<f32>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

/// A model's far level as its recipe asks for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// See [`FarSpec::from`].
    pub from: f32,
    /// See [`FarSpec::strands`].
    pub strands: Option<f32>,
}

impl Settings {
    pub fn of(spec: &FarSpec) -> Result<Settings, String> {
        if !(spec.from > 0.0 && spec.from.is_finite()) {
            return Err(format!("`far`: `from` must be a distance past 0 m, not {}", spec.from));
        }
        if let Some(s) = spec.strands.filter(|s| !(0.01..=1.0).contains(s)) {
            return Err(format!("`far`: `strands` is a share from 0.01 to 1, not {s}"));
        }
        Ok(Settings { from: spec.from, strands: spec.strands })
    }

    /// How far its surface may stray from the full mesh's (metres): [`PIXELS`] of a pixel at
    /// `from` on the reference screen.
    pub fn tolerance(&self) -> f32 {
        PIXELS * self.from * 2.0 * (FOV_DEGREES.to_radians() * 0.5).tan() / LINES
    }
}

/// A far level: triangles over the model's own vertices, and how far they stray from the full
/// mesh at most.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Far {
    pub indices: Vec<u32>,
    /// Measured (metres, model space): the farthest any point of either surface lies from the
    /// other.
    pub error: f32,
    /// The least share of its strands drawn ([`FarSpec::strands`]).
    pub strands: Option<f32>,
}

/// Whether a far level straying `error` metres (scaled as drawn) stands in for its full mesh at
/// `distance` metres, seen through a camera with `tan_half_fov` and `height` pixels: its error
/// under [`PIXELS`] of a pixel there.
pub fn stands_in(error: f32, distance: f32, tan_half_fov: f32, height: f32) -> bool {
    error * height <= PIXELS * distance * 2.0 * tan_half_fov
}

/// The far level `settings` ask of `indices` (triangles over `vertices`), straying no more than
/// their tolerance: simplified with a tighter bound each time the measured error is over it, a
/// few times at most; if none was within it, the last, its error as measured (at most
/// [`FARTHEST`] times the tolerance: past that, nothing is simplified).
pub fn build(vertices: &[Vertex], indices: &[u32], settings: Settings) -> Far {
    let tolerance = settings.tolerance();
    let mut limit = tolerance;
    let mut simplified = Vec::new();
    for _ in 0..TRIES {
        simplified = simplify(vertices, indices, limit);
        if let Some(error) = stray(vertices, indices, &simplified, tolerance) {
            return Far { indices: simplified, error, strands: settings.strands };
        }
        limit *= 0.75;
    }
    match stray(vertices, indices, &simplified, tolerance * FARTHEST) {
        Some(error) => Far { indices: simplified, error, strands: settings.strands },
        None => Far { indices: indices.to_vec(), error: 0.0, strands: settings.strands },
    }
}

/// How many times [`build`] simplifies, each with a tighter bound.
const TRIES: usize = 5;
/// The most a far level built strays, in tolerances, if it strays more than one.
const FARTHEST: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Every edge round it has a triangle on both sides and one vertex has its position.
    Manifold,
    /// On one open border.
    Border,
    /// On one seam: two vertices at its position, each on one side of it.
    Seam,
    /// Anything else: it stays.
    Locked,
}

impl Kind {
    fn edged(self) -> bool {
        matches!(self, Kind::Border | Kind::Seam)
    }
}

/// Whether a vertex of kind `from` may collapse onto one of kind `to` (which keeps its kind).
fn can_collapse(from: Kind, to: Kind) -> bool {
    match from {
        Kind::Manifold => true,
        Kind::Border => matches!(to, Kind::Border | Kind::Locked),
        Kind::Seam => matches!(to, Kind::Seam | Kind::Locked),
        Kind::Locked => false,
    }
}

/// Whether an edge between kinds `a` and `b` surely has a triangle on its other side too (then
/// it is met twice, once each way).
fn has_opposite(a: Kind, b: Kind) -> bool {
    use Kind::*;
    matches!((a, b), (Manifold | Seam, _) | (Border | Locked, Manifold | Seam))
}

const NONE: u32 = u32::MAX;

/// Per vertex, the triangles round it: each as the edge out of it (`next`) and the third
/// corner (`prev`).
struct Adjacency {
    offsets: Vec<u32>,
    next: Vec<u32>,
    prev: Vec<u32>,
}

impl Adjacency {
    /// Of `indices` over `n` vertices, each corner taken through `map` (its position's vertex,
    /// or itself).
    fn new(indices: &[u32], n: usize, map: impl Fn(u32) -> u32) -> Adjacency {
        let mut counts = vec![0u32; n + 1];
        for &i in indices {
            counts[map(i) as usize] += 1;
        }
        let mut offsets = vec![0u32; n + 1];
        for v in 0..n {
            offsets[v + 1] = offsets[v] + counts[v];
        }
        let mut fill = offsets.clone();
        let mut next = vec![0u32; indices.len()];
        let mut prev = vec![0u32; indices.len()];
        for t in indices.as_chunks::<3>().0.iter() {
            let t = [map(t[0]), map(t[1]), map(t[2])];
            for e in 0..3 {
                let v = t[e] as usize;
                let at = fill[v] as usize;
                next[at] = t[(e + 1) % 3];
                prev[at] = t[(e + 2) % 3];
                fill[v] += 1;
            }
        }
        Adjacency { offsets, next, prev }
    }

    fn edges(&self, v: u32) -> std::ops::Range<usize> {
        self.offsets[v as usize] as usize..self.offsets[v as usize + 1] as usize
    }

    fn has_edge(&self, a: u32, b: u32) -> bool {
        self.edges(a).any(|k| self.next[k] == b)
    }
}

/// A symmetric 4×4 quadric (planes' squared distances, weighted) with its total weight.
#[derive(Clone, Copy, Debug, Default)]
struct Quadric {
    a: [f64; 6],
    b: [f64; 3],
    c: f64,
    w: f64,
}

impl Quadric {
    /// The plane through `p` with unit normal `n`, weighted `w`.
    fn plane(n: [f64; 3], p: [f64; 3], w: f64) -> Quadric {
        let d = -(n[0] * p[0] + n[1] * p[1] + n[2] * p[2]);
        Quadric {
            a: [n[0] * n[0], n[1] * n[1], n[2] * n[2], n[0] * n[1], n[0] * n[2], n[1] * n[2]].map(|x| x * w),
            b: [n[0] * d * w, n[1] * d * w, n[2] * d * w],
            c: d * d * w,
            w,
        }
    }

    fn add(&mut self, o: &Quadric) {
        for k in 0..6 {
            self.a[k] += o.a[k];
        }
        for k in 0..3 {
            self.b[k] += o.b[k];
        }
        self.c += o.c;
        self.w += o.w;
    }

    /// The weighted mean squared distance of `p` from its planes.
    fn error(&self, p: [f64; 3]) -> f64 {
        let [x, y, z] = p;
        let a = &self.a;
        let r = a[0] * x * x
            + a[1] * y * y
            + a[2] * z * z
            + 2.0 * (a[3] * x * y + a[4] * x * z + a[5] * y * z)
            + 2.0 * (self.b[0] * x + self.b[1] * y + self.b[2] * z)
            + self.c;
        if self.w > 0.0 { r.abs() / self.w } else { 0.0 }
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// How unlike two vertices' skinning is: the share of their weight on different bones (0 the
/// same .. 1 none shared).
fn skin_distance(a: &Vertex, b: &Vertex) -> f32 {
    // Per bone either names: a's weight less b's.
    let mut bones = [(0u8, 0i32); 8];
    let mut count = 0;
    let weighted = |v: Vertex, sign: i32| {
        (0..4).filter(move |&k| v.weights[k] > 0).map(move |k| (v.joints[k], sign * v.weights[k] as i32))
    };
    for (joint, w) in weighted(*a, 1).chain(weighted(*b, -1)) {
        match bones[..count].iter_mut().find(|(j, _)| *j == joint) {
            Some(entry) => entry.1 += w,
            None => {
                bones[count] = (joint, w);
                count += 1;
            }
        }
    }
    bones[..count].iter().map(|(_, w)| w.abs()).sum::<i32>() as f32 / (2.0 * 255.0)
}

/// One edge collapse: `from` moves onto `to`.
#[derive(Clone, Copy)]
struct Collapse {
    from: u32,
    to: u32,
    /// Either way (then `error` picks the cheaper).
    both: bool,
    error: f64,
}

/// `indices` simplified while no collapse moves its surface more than about `limit` metres
/// (by its quadrics).
fn simplify(vertices: &[Vertex], indices: &[u32], limit: f32) -> Vec<u32> {
    let n = vertices.len();
    let position = |v: u32| -> [f64; 3] { vertices[v as usize].position.map(f64::from) };
    // Vertices at one position, on one side of the surface: `remap` names the first, `wedge` rings
    // through them all. A double-sided sheet's back (its vertices again, their normals turned
    // over: `imported`) is a surface of its own, simplified as its front is.
    let mut remap = vec![NONE; n];
    let mut wedge: Vec<u32> = (0..n as u32).collect();
    {
        let mut first: HashMap<[u32; 3], [u32; 2]> = HashMap::new();
        let mut used = vec![false; n];
        indices.iter().for_each(|&i| used[i as usize] = true);
        let normal = |v: u32| vertices[v as usize].normal.map(f64::from);
        for v in 0..n as u32 {
            if !used[v as usize] {
                remap[v as usize] = v;
                continue;
            }
            let key = vertices[v as usize].position.map(f32::to_bits);
            let sides = first.entry(key).or_insert([v, NONE]);
            let side =
                usize::from(dot(normal(v), normal(sides[0])) < -0.9 * length(normal(v)) * length(normal(sides[0])));
            if sides[side] == NONE {
                sides[side] = v;
            }
            let r = sides[side];
            remap[v as usize] = r;
            if r != v {
                wedge[v as usize] = wedge[r as usize];
                wedge[r as usize] = v;
            }
        }
    }

    // Kinds, and each edged vertex's open edges out of it (`ahead`) and into it (`behind`).
    let adjacency = Adjacency::new(indices, n, |i| i);
    let positional = Adjacency::new(indices, n, |i| remap[i as usize]);
    let (mut open_in, mut open_out) = (vec![NONE; n], vec![NONE; n]);
    for v in 0..n as u32 {
        for k in adjacency.edges(v) {
            let t = adjacency.next[k];
            if !adjacency.has_edge(t, v) {
                open_in[t as usize] = if open_in[t as usize] == NONE { v } else { t };
                open_out[v as usize] = if open_out[v as usize] == NONE { t } else { v };
            }
        }
    }
    let mut kind = vec![Kind::Locked; n];
    for v in 0..n as u32 {
        let r = remap[v as usize];
        if r != v {
            continue;
        }
        let w = wedge[v as usize];
        let one = |x: u32, of: u32| x != NONE && x != of;
        kind[v as usize] = if w == v {
            let (i, o) = (open_in[v as usize], open_out[v as usize]);
            if i == NONE && o == NONE {
                Kind::Manifold
            } else if one(i, v)
                && one(o, v)
                // Open where it has no other side at all (else it ends a seam).
                && !positional.has_edge(remap[o as usize], v)
                && !positional.has_edge(v, remap[i as usize])
            {
                Kind::Border
            } else {
                Kind::Locked
            }
        } else if wedge[w as usize] == v {
            let (iv, ov, iw, ow) =
                (open_in[v as usize], open_out[v as usize], open_in[w as usize], open_out[w as usize]);
            if one(iv, v)
                && one(ov, v)
                && one(iw, w)
                && one(ow, w)
                && remap[iv as usize] == remap[ow as usize]
                && remap[ov as usize] == remap[iw as usize]
                && remap[iv as usize] != remap[ov as usize]
            {
                Kind::Seam
            } else {
                Kind::Locked
            }
        } else {
            Kind::Locked
        };
    }
    for v in 0..n {
        let r = remap[v] as usize;
        if r != v {
            kind[v] = kind[r];
        }
    }
    let (mut ahead, mut behind) = (vec![NONE; n], vec![NONE; n]);
    for v in 0..n {
        if kind[v].edged() {
            (ahead[v], behind[v]) = (open_out[v], open_in[v]);
        }
    }

    // Quadrics, per position: every triangle's plane, and planes holding borders and seams.
    let mut quadrics = vec![Quadric::default(); n];
    for t in indices.as_chunks::<3>().0.iter() {
        let [p0, p1, p2] = [t[0], t[1], t[2]].map(position);
        let normal = cross(sub(p1, p0), sub(p2, p0));
        let area = length(normal);
        if area <= 0.0 {
            continue;
        }
        let q = Quadric::plane(scale(normal, 1.0 / area), p0, area.sqrt());
        for &i in t {
            quadrics[remap[i as usize] as usize].add(&q);
        }
    }
    for t in indices.as_chunks::<3>().0.iter() {
        for e in 0..3 {
            let (i0, i1, i2) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
            let (k0, k1) = (kind[i0 as usize], kind[i1 as usize]);
            if !k0.edged() && !k1.edged() {
                continue;
            }
            if (k0.edged() && ahead[i0 as usize] != i1) || (k1.edged() && behind[i1 as usize] != i0) {
                continue;
            }
            if has_opposite(k0, k1) && remap[i1 as usize] > remap[i0 as usize] {
                continue;
            }
            let (p0, p1, p2) = (position(i0), position(i1), position(i2));
            let edge = sub(p1, p0);
            let len = length(edge);
            if len <= 0.0 {
                continue;
            }
            let along = scale(edge, 1.0 / len);
            let to = sub(p2, p0);
            let perp = sub(to, scale(along, dot(to, along)));
            let l = length(perp);
            if l <= 0.0 {
                continue;
            }
            let weight = if k0 == Kind::Border || k1 == Kind::Border { 10.0 } else { 1.0 };
            let q = Quadric::plane(scale(perp, 1.0 / l), p0, len * weight);
            quadrics[remap[i0 as usize] as usize].add(&q);
            quadrics[remap[i1 as usize] as usize].add(&q);
        }
    }

    let reach = f64::from(limit);
    let limit = reach * reach;
    // Per position, the positions folded into it so far: each must stay within `reach` of the
    // surface round it.
    let mut folded: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut result = indices.to_vec();
    let mut collapses: Vec<Collapse> = Vec::new();
    let mut moved: Vec<u32> = (0..n as u32).collect();
    let mut locked = vec![false; n];
    loop {
        // Which collapses there are, each the cheaper way where it may go either.
        collapses.clear();
        let along = |a: u32, b: u32| -> bool {
            let (ka, kb) = (kind[a as usize], kind[b as usize]);
            can_collapse(ka, kb)
                && (!ka.edged() || ahead[a as usize] == b || behind[a as usize] == b)
                && skin_distance(&vertices[a as usize], &vertices[b as usize]) <= SKIN_SLACK
        };
        for t in result.as_chunks::<3>().0.iter() {
            for e in 0..3 {
                let (i0, i1) = (t[e], t[(e + 1) % 3]);
                let (r0, r1) = (remap[i0 as usize], remap[i1 as usize]);
                if r0 == r1 {
                    continue;
                }
                let (k0, k1) = (kind[i0 as usize], kind[i1 as usize]);
                if has_opposite(k0, k1) && r1 > r0 {
                    continue;
                }
                let (forth, back) = (along(i0, i1), along(i1, i0));
                if !(forth || back) {
                    continue;
                }
                let (from, to) = if forth { (i0, i1) } else { (i1, i0) };
                collapses.push(Collapse { from, to, both: forth && back, error: 0.0 });
            }
        }
        if collapses.is_empty() {
            break;
        }
        for c in &mut collapses {
            let there = quadrics[remap[c.from as usize] as usize].error(position(c.to));
            let back =
                if c.both { quadrics[remap[c.to as usize] as usize].error(position(c.from)) } else { f64::INFINITY };
            if back < there {
                (c.from, c.to, c.error) = (c.to, c.from, back);
            } else {
                c.error = there;
            }
        }
        collapses.sort_unstable_by(|a, b| a.error.total_cmp(&b.error));
        // Cheapest first, a pass taking about the cheapest quarter (each locks its neighbours), and
        // one more for each refused.
        let mut goal_at = collapses.len() / 4;
        let positional = Adjacency::new(&result, n, |i| remap[i as usize]);
        let indexed = Adjacency::new(&result, n, |i| i);
        moved.iter_mut().enumerate().for_each(|(i, m)| *m = i as u32);
        locked.fill(false);
        let mut done = 0usize;
        for c in &collapses {
            if c.error > limit || (c.error > 1.5 * collapses[goal_at.min(collapses.len() - 1)].error && done > 0) {
                break;
            }
            let (i0, i1) = (c.from, c.to);
            let (r0, r1) = (remap[i0 as usize], remap[i1 as usize]);
            if locked[r0 as usize] || locked[r1 as usize] {
                continue;
            }
            if flips(&positional, vertices, &moved, &remap, r0, r1)
                || strays(&positional, vertices, &moved, &remap, &folded[r0 as usize], r0, r1, reach)
            {
                goal_at += 1;
                continue;
            }
            // Each side of a seam moves with the other.
            let mut sides = [(i0, i1), (NONE, NONE)];
            if kind[i0 as usize] == Kind::Seam {
                let s0 = wedge[i0 as usize];
                let s1 = if ahead[i0 as usize] == i1 { behind[s0 as usize] } else { ahead[s0 as usize] };
                if s0 == i0 || s1 == NONE || remap[s1 as usize] != r1 {
                    goal_at += 1;
                    continue;
                }
                sides[1] = (s0, s1);
            }
            let sides = &sides[..if sides[1].0 == NONE { 1 } else { 2 }];
            if sides.iter().any(|&(from, to)| unmapped(&indexed, vertices, &moved, &ahead, &behind, &kind, from, to)) {
                goal_at += 1;
                continue;
            }
            for &(from, to) in sides {
                moved[from as usize] = to;
            }
            let mut moving = std::mem::take(&mut folded[r0 as usize]);
            moving.push(r0);
            folded[r1 as usize].append(&mut moving);
            locked[r0 as usize] = true;
            locked[r1 as usize] = true;
            done += 1;
        }
        if done == 0 {
            break;
        }
        for v in 0..n {
            let to = moved[v];
            if to != v as u32 && remap[v] == v as u32 {
                let q = quadrics[v];
                quadrics[remap[to as usize] as usize].add(&q);
            }
        }
        for loops in [&mut ahead, &mut behind] {
            for v in 0..n {
                let l = loops[v];
                if l != NONE {
                    let r = moved[l as usize];
                    loops[v] = if r == v as u32 { loops[l as usize] } else { r };
                }
            }
        }
        let mut kept = 0;
        for t in 0..result.len() / 3 {
            let [a, b, c] = [result[t * 3], result[t * 3 + 1], result[t * 3 + 2]].map(|i| moved[i as usize]);
            let [ra, rb, rc] = [a, b, c].map(|i| remap[i as usize]);
            if ra != rb && ra != rc && rb != rc {
                result[kept * 3..kept * 3 + 3].copy_from_slice(&[a, b, c]);
                kept += 1;
            }
        }
        result.truncate(kept * 3);
    }
    result
}

/// Whether moving position `r0` onto `r1` turns over a triangle round `r0` that stays.
fn flips(adjacency: &Adjacency, vertices: &[Vertex], moved: &[u32], remap: &[u32], r0: u32, r1: u32) -> bool {
    let position = |v: u32| -> [f64; 3] { vertices[v as usize].position.map(f64::from) };
    let (p0, p1) = (position(r0), position(r1));
    adjacency.edges(r0).any(|k| {
        let a = remap[moved[adjacency.next[k] as usize] as usize];
        let b = remap[moved[adjacency.prev[k] as usize] as usize];
        if a == r1 || b == r1 || a == b {
            return false;
        }
        let (pa, pb) = (position(a), position(b));
        let eb = sub(pb, pa);
        let before = cross(eb, sub(p0, pa));
        let after = cross(eb, sub(p1, pa));
        dot(before, after) <= 0.25 * length(before) * length(after)
    })
}

/// Whether moving vertex `from` onto `to` (one side of a collapse) spoils its texture: turns a
/// triangle round it over in its map, or, `from` on the edge of its chart (a seam or a border),
/// cuts across the chart's edge where it bends in, taking in what lies past it (another chart,
/// or nothing).
#[allow(clippy::too_many_arguments)]
fn unmapped(
    indexed: &Adjacency,
    vertices: &[Vertex],
    moved: &[u32],
    ahead: &[u32],
    behind: &[u32],
    kind: &[Kind],
    from: u32,
    to: u32,
) -> bool {
    if vertices[from as usize].material & TEXTURED == 0 {
        return false;
    }
    let uv = |v: u32| vertices[v as usize].uv.map(f64::from);
    let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let (u0, u1) = (uv(from), uv(to));
    for k in indexed.edges(from) {
        let (a, b) = (moved[indexed.next[k] as usize], moved[indexed.prev[k] as usize]);
        if a == to || b == to || a == b {
            continue;
        }
        let before = area(u0, uv(a), uv(b));
        if before != 0.0 && area(u1, uv(a), uv(b)) * before.signum() <= 0.0 {
            return true;
        }
    }
    if kind[from as usize].edged() {
        let (p, q) = (behind[from as usize], ahead[from as usize]);
        // The chart lies to the left of its edge where its triangles turn counter-clockwise in the
        // map, to the right where they turn clockwise.
        let Some(side) =
            indexed.edges(from).find(|&k| indexed.next[k] == q).map(|k| area(u0, uv(q), uv(indexed.prev[k])).signum())
        else {
            return true;
        };
        let (up, uq) = (uv(p), uv(q));
        let (d0, d1) = ([u0[0] - up[0], u0[1] - up[1]], [uq[0] - u0[0], uq[1] - u0[1]]);
        let turn = d0[0] * d1[1] - d0[1] * d1[0];
        // Bending in, the new edge (from its other neighbour to `to`) passes this far outside it.
        let other = if to == p { uq } else { up };
        let base = (u1[0] - other[0]).hypot(u1[1] - other[1]);
        if turn * side < 0.0 && turn.abs() > UV_SLACK * base {
            return true;
        }
    }
    false
}

/// Whether moving position `r0` onto `r1` leaves `r0`, or a position folded into it before
/// (`folded`), farther than `reach` from the triangles round `r1` then.
#[allow(clippy::too_many_arguments)]
fn strays(
    adjacency: &Adjacency,
    vertices: &[Vertex],
    moved: &[u32],
    remap: &[u32],
    folded: &[u32],
    r0: u32,
    r1: u32,
    reach: f64,
) -> bool {
    let position = |v: u32| -> [f64; 3] { vertices[v as usize].position.map(f64::from) };
    let p1 = position(r1);
    let mut fan: Vec<[[f64; 3]; 3]> = Vec::with_capacity(16);
    for (around, gone) in [(r0, r1), (r1, r0)] {
        for k in adjacency.edges(around) {
            let a = remap[moved[adjacency.next[k] as usize] as usize];
            let b = remap[moved[adjacency.prev[k] as usize] as usize];
            if a == gone || b == gone || a == b || a == r1 || b == r1 {
                continue;
            }
            fan.push([p1, position(a), position(b)]);
        }
    }
    if fan.is_empty() {
        return true;
    }
    let near = |q: [f64; 3]| fan.iter().any(|t| length(sub(q, closest_on_triangle(q, t[0], t[1], t[2]).0)) <= reach);
    !near(position(r0)) || folded.iter().any(|&o| !near(position(o)))
}

/// The farthest a point of either surface (`full`'s and `far`'s triangles over `vertices`) lies
/// from the other (metres), if under `most`: every vertex of the full mesh against the far one,
/// and the far triangles' centres and longest edges' middles against the full one (its corners
/// are the full mesh's own). None as soon as one lies `most` or farther.
pub fn stray(vertices: &[Vertex], full: &[u32], far: &[u32], most: f32) -> Option<f32> {
    let position = |v: u32| -> [f64; 3] { vertices[v as usize].position.map(f64::from) };
    let most = f64::from(most);
    let mut worst = 0.0f64;
    let on_far = Grid::new(vertices, far);
    let mut seen = vec![false; vertices.len()];
    for &i in full {
        if !std::mem::replace(&mut seen[i as usize], true) {
            worst = worst.max(on_far.distance(position(i), most));
            if worst >= most {
                return None;
            }
        }
    }
    let on_full = Grid::new(vertices, full);
    for t in far.as_chunks::<3>().0.iter() {
        let [a, b, c] = [t[0], t[1], t[2]].map(position);
        let centre = scale([a[0] + b[0] + c[0], a[1] + b[1] + c[1], a[2] + b[2] + c[2]], 1.0 / 3.0);
        let (p, q) = [(a, b), (b, c), (c, a)]
            .into_iter()
            .max_by(|(p, q), (r, s)| length(sub(*p, *q)).total_cmp(&length(sub(*r, *s))))
            .unwrap_or((a, b));
        for sample in [centre, scale([p[0] + q[0], p[1] + q[1], p[2] + q[2]], 0.5)] {
            worst = worst.max(on_full.distance(sample, most));
            if worst >= most {
                return None;
            }
        }
    }
    Some(worst as f32)
}

/// Triangles binned in cubes about as wide as they are long, for the nearest of them to a point.
struct Grid<'a> {
    vertices: &'a [Vertex],
    indices: &'a [u32],
    cell: f64,
    cells: HashMap<u64, Vec<u32>, std::hash::BuildHasherDefault<Packed>>,
}

impl<'a> Grid<'a> {
    fn new(vertices: &'a [Vertex], indices: &'a [u32]) -> Grid<'a> {
        let position = |v: u32| vertices[v as usize].position.map(f64::from);
        let edges: f64 = indices.as_chunks::<3>().0.iter().map(|t| length(sub(position(t[0]), position(t[1])))).sum();
        let cell = (1.5 * edges / (indices.len() / 3).max(1) as f64).max(1e-4);
        let mut cells: HashMap<u64, Vec<u32>, std::hash::BuildHasherDefault<Packed>> = HashMap::default();
        for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
            let ps = [tri[0], tri[1], tri[2]].map(position);
            let bound = |k: usize, f: fn(f64, f64) -> f64, from: f64| {
                (ps.iter().map(|p| p[k]).fold(from, f) / cell).floor() as i32
            };
            let lo: [i32; 3] = std::array::from_fn(|k| bound(k, f64::min, f64::INFINITY));
            let hi: [i32; 3] = std::array::from_fn(|k| bound(k, f64::max, f64::NEG_INFINITY));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        cells.entry(packed([x, y, z])).or_default().push(t as u32);
                    }
                }
            }
        }
        Grid { vertices, indices, cell, cells }
    }

    /// From `p` to the nearest triangle, or `most` if none is nearer: the cubes round `p`'s, ring
    /// after ring, each only if it could hold one nearer than the nearest yet.
    fn distance(&self, p: [f64; 3], most: f64) -> f64 {
        let at = p.map(|x| (x / self.cell).floor() as i32);
        let mut best = most;
        for ring in 0i32.. {
            // Past ring `r`, every cube is at least `r` cubes from `p`.
            if best <= f64::from(ring - 1).max(0.0) * self.cell {
                break;
            }
            for x in -ring..=ring {
                for y in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(y.abs()).max(z.abs()) != ring {
                            continue;
                        }
                        let cube = [at[0] + x, at[1] + y, at[2] + z];
                        let gap = (0..3)
                            .map(|k| {
                                let (lo, hi) = (f64::from(cube[k]) * self.cell, f64::from(cube[k] + 1) * self.cell);
                                (lo - p[k]).max(p[k] - hi).max(0.0)
                            })
                            .fold(0.0, |s, d| s + d * d);
                        if gap >= best * best {
                            continue;
                        }
                        let Some(list) = self.cells.get(&packed(cube)) else { continue };
                        for &t in list {
                            let tri = &self.indices[t as usize * 3..t as usize * 3 + 3];
                            let [a, b, c] =
                                [tri[0], tri[1], tri[2]].map(|v| self.vertices[v as usize].position.map(f64::from));
                            best = best.min(length(sub(p, closest_on_triangle(p, a, b, c).0)));
                        }
                    }
                }
            }
        }
        best
    }
}

/// A cube's coordinates in one word (21 bits each).
fn packed(c: [i32; 3]) -> u64 {
    let bits = |x: i32| x as u32 as u64 & 0x1f_ffff;
    bits(c[0]) << 42 | bits(c[1]) << 21 | bits(c[2])
}

/// Hashes a [`packed`] cube by one [`integra_math::random::mix`].
#[derive(Default)]
struct Packed(u64);

impl std::hash::Hasher for Packed {
    fn finish(&self) -> u64 {
        integra_math::random::mix(self.0)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0 << 8 | b as u64;
        }
    }

    fn write_u64(&mut self, x: u64) {
        self.0 = x;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings whose tolerance is `metres`.
    fn within(metres: f32) -> Settings {
        Settings { from: metres / Settings { from: 1.0, strands: None }.tolerance(), strands: None }
    }

    fn vertex(p: [f32; 3], uv: [f32; 2], bone: u8) -> Vertex {
        Vertex {
            position: p,
            normal: [0.0, 1.0, 0.0],
            uv,
            joints: [bone, 0, 0, 0],
            weights: [255, 0, 0, 0],
            ..Vertex::default()
        }
    }

    /// A UV sphere of `rings` × `segments`, its texture seam a meridian (split vertices), its
    /// poles single vertices; the upper half skinned to bone 0, the lower to bone 1 if `two`.
    fn sphere(rings: u32, segments: u32, two: bool) -> (Vec<Vertex>, Vec<u32>) {
        let mut vertices = Vec::new();
        let bone = |y: f32| if two && y < 0.0 { 1 } else { 0 };
        vertices.push(vertex([0.0, 1.0, 0.0], [0.5, 0.0], bone(1.0)));
        for r in 1..rings {
            let theta = std::f32::consts::PI * r as f32 / rings as f32;
            for s in 0..=segments {
                let phi = std::f32::consts::TAU * (s % segments) as f32 / segments as f32;
                let p = [theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()];
                vertices.push(vertex(p, [s as f32 / segments as f32, r as f32 / rings as f32], bone(p[1])));
            }
        }
        vertices.push(vertex([0.0, -1.0, 0.0], [0.5, 1.0], bone(-1.0)));
        let row = segments + 1;
        let at = |r: u32, s: u32| 1 + (r - 1) * row + s;
        let bottom = vertices.len() as u32 - 1;
        let mut indices = Vec::new();
        for s in 0..segments {
            indices.extend([0, at(1, s + 1), at(1, s)]);
            indices.extend([bottom, at(rings - 1, s), at(rings - 1, s + 1)]);
        }
        for r in 1..rings - 1 {
            for s in 0..segments {
                let (a, b, c, d) = (at(r, s), at(r, s + 1), at(r + 1, s), at(r + 1, s + 1));
                indices.extend([a, b, d, a, d, c]);
            }
        }
        (vertices, indices)
    }

    #[test]
    fn a_sphere_simplifies_within_its_tolerance() {
        let (vertices, indices) = sphere(48, 96, false);
        let far = build(&vertices, &indices, within(0.02));
        let (full, simple) = (indices.len() / 3, far.indices.len() / 3);
        assert!(simple * 6 < full, "{full} triangles became {simple}");
        assert!(far.error <= 0.02, "strays {} m", far.error);
        assert!(far.error > 0.0);
        assert!(far.indices.iter().all(|&i| (i as usize) < vertices.len()));
    }

    #[test]
    fn its_seam_stays_where_it_was() {
        // Both sides of the meridian keep their own vertices: every far vertex at the seam's
        // positions is one the seam's own triangles used on that side.
        let (vertices, indices) = sphere(24, 48, false);
        let far = build(&vertices, &indices, within(0.05));
        assert!(far.indices.len() < indices.len() / 4);
        for t in far.indices.as_chunks::<3>().0.iter() {
            let us: Vec<f32> = t.iter().map(|&i| vertices[i as usize].uv[0]).collect();
            // No triangle spans the whole texture (one side of the seam to the other).
            let spread = us.iter().cloned().fold(f32::MIN, f32::max) - us.iter().cloned().fold(f32::MAX, f32::min);
            assert!(spread < 0.75, "a triangle spans the seam: {us:?}");
        }
    }

    #[test]
    fn nothing_merges_across_a_joint() {
        // Two bones meet at the equator: no far triangle joins a vertex of one to one of the other
        // unless the full mesh did.
        let (vertices, indices) = sphere(24, 48, true);
        let far = build(&vertices, &indices, within(0.05));
        assert!(far.indices.len() < indices.len() / 3);
        let bone = |i: u32| vertices[i as usize].joints[0];
        let joined =
            |list: &[u32]| list.as_chunks::<3>().0.iter().filter(|t| t.iter().any(|&i| bone(i) != bone(t[0]))).count();
        assert!(joined(&far.indices) <= joined(&indices), "{} > {}", joined(&far.indices), joined(&indices));
    }

    /// A recipe's `far` is baked into a far level of its surface, every material keeping some of
    /// its own, and an asset keeps it as baked.
    #[test]
    fn a_recipes_far_level_is_baked_and_kept_in_its_asset() {
        let text = r##"{ "name": "pebble", "resolution": 0.01,
          "far": { "from": 40, "strands": 0.02 },
          "bones": [{ "name": "root", "at": [0, 0, 0] }],
          "materials": { "stone": { "color": "#808080" }, "moss": { "color": "#46552a" } },
          "parts": [
            { "name": "body", "bone": "root", "material": "stone", "shape": { "ellipsoid": { "c": [0, 0.2, 0], "r": [0.3, 0.2, 0.25] } } },
            { "name": "knob", "bone": "root", "material": "moss", "blend": 0.04,
              "shape": { "capsule": { "a": [0, 0.3, 0], "b": [0.1, 0.6, 0], "r": 0.08 } } }
          ] }"##;
        let files = crate::FileSet {
            text: |p: &str| (p == "pebble.model.json").then(|| text.to_string()),
            bytes: |_: &str| None,
        };
        let baked = crate::bake_file("pebble.model.json", &files).expect("baked");
        let far = baked.far.as_ref().expect("a far level");
        assert!(far.indices.len() * 4 < baked.indices.len(), "{} of {}", far.indices.len(), baked.indices.len());
        let tolerance = Settings { from: 40.0, strands: None }.tolerance();
        assert!(far.error > 0.0 && far.error <= tolerance, "strays {} of {tolerance}", far.error);
        assert_eq!(far.strands, Some(0.02));
        let materials = |list: &[u32]| {
            let mut m: Vec<u8> = list.iter().map(|&i| baked.vertices[i as usize].material_index()).collect();
            m.sort_unstable();
            m.dedup();
            m
        };
        assert_eq!(materials(&far.indices), materials(&baked.indices), "every material keeps a surface");
        let read = crate::asset::read(&crate::asset::write(&baked, 0, None).expect("written")).expect("read");
        assert_eq!(read.indices, baked.indices);
        let kept = read.far.expect("kept");
        assert_eq!(
            (kept.indices.as_slice(), kept.error, kept.strands),
            (far.indices.as_slice(), far.error, far.strands)
        );
    }

    #[test]
    fn it_takes_over_where_it_strays_under_half_a_pixel() {
        let settings = Settings { from: 30.0, strands: None };
        let tan_half = (FOV_DEGREES.to_radians() * 0.5).tan();
        let error = settings.tolerance();
        assert!(stands_in(error, 30.0, tan_half, LINES));
        assert!(!stands_in(error, 29.0, tan_half, LINES));
        // A taller screen takes it over further off.
        assert!(!stands_in(error, 30.0, tan_half, 2160.0));
    }
}
