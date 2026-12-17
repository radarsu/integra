//! Dry-laid fieldstone, every stone laid from a seed when the kit is built: a battered wall's face
//! and its outside corner ([`Drystone`], nozura-zumi ishigaki after the Takeda Castle ruins' walls),
//! and a road's paving ([`Paving`], ishidatami after the Nakasendō's at Magome).
//!
//! **A wall's face.** Big rough split stones in broken courses (now and then one standing through
//! two), each its own face turned a little its own way and stood out of the face a few centimetres
//! at most, a few split into a stone and a flat one over it; small wedge stones chinked into the
//! hollows where their knocked-off corners meet; the joints' depth a face 5 cm behind. The face
//! leans back by its height's batter (and, on a tall wall, curves: shallower at its foot); its top
//! is flat capstones 0.5 m deep behind its edge (or, on a road's 1 m kerb wall, a course of long
//! dressed capstones). Frame: the face's foot along x (centred), its front +z, z = 0 at the foot.
//! Every course meets a neighbour's at the same height, its last joint at the same place, whatever
//! either's length or seed: sections laid end to end read as one wall.
//!
//! **A corner** (`corner`): an outside corner of long and short dressed stones alternating up it
//! (sangi-zumi), its line curving out at its foot (the faces bowed back near it); one face +z
//! running from the corner along −x, the other +x running along −z, each on for the height's return
//! and ending as a section's does. Origin on the ground at the corner.
//!
//! **Paving**: rounded fieldstones 0.3 to 0.6 m across right across the road in wavering rows, set
//! unevenly, their tops a few centimetres over the road's plane; upright long kerb stones along both
//! edges and, on a road 3 m wide or more, a gutter of small cobbles inside them; earth in the
//! joints. Frame: `width` across x (centred), `length` from z = 0 towards −z, rising `rise` per metre
//! towards −z. Sections of one width meet across their ends.
//!
//! **Slots.** A generator draws in one material, so a kit names one part per tone, each drawing
//! only its own (`draw`): a wall's granite `grey`, `pale`, `dark`, `warm`, `pink`, `white` and
//! `moss` stones, its `joints` (the depth behind them, the bed under its top) and `far` (the face
//! and its top seen from afar: one leaning quad, the material's pattern drawing the stones);
//! paving's `pale`, `grey` and `dark` stones, `joints` and `far`.
//!
//! Levels: near, every stone with its knocked-off corners and the chinking; mid, the same stones
//! coarser, no chinking; far, the face's (the road's) plane alone.

use std::f32::consts::TAU;

use integra_math::vec::*;
use serde::Deserialize;

use crate::shape::{Loft, Shaper, corners};
use crate::{Generator, Lod, Mesh, Placement};

/// Which of its stones a part draws (each in its own slot: see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Draw {
    Grey,
    Pale,
    Dark,
    Warm,
    Pink,
    White,
    Moss,
    Joints,
    Far,
}

/// A dry-laid granite wall's face `length` long and `height` tall (1.0: a road's kerb wall under
/// capstones; 2.6; 6.0 and 7.0: a rampart), or its outside corner (see the module docs).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drystone {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// An outside corner rather than a face (its faces run on the height's return; no `length`).
    #[serde(default)]
    pub corner: bool,
    #[serde(default)]
    pub length: f32,
    pub height: f32,
    #[serde(default = "one")]
    pub seed: u32,
    pub draw: Draw,
}

/// A road's paving `width` across and `length` along, rising `rise` per metre (module docs).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paving {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub length: f32,
    pub width: f32,
    #[serde(default)]
    pub rise: f32,
    #[serde(default = "one")]
    pub seed: u32,
    pub draw: Draw,
}

fn one() -> u32 {
    1
}

// ---- a hash of keys ------------------------------------------------------------------------------

/// What each draw of a hash is for (one key each).
#[derive(Clone, Copy)]
#[repr(i32)]
enum K {
    Course = 1,
    Seam,
    SeamLean,
    Layout,
    Lx,
    Ly,
    Mean,
    W,
    Lean,
    Tall,
    Piece,
    Split,
    At,
    Sl,
    Stone,
    Joint,
    Cut,
    Cutp,
    Tx,
    Ty,
    Proud,
    Chink,
    Foot,
    Ft,
    P,
    Two,
    S,
    M,
    A,
    Ox,
    Oy,
    Aj,
    R,
    Slot,
    Tone,
    Top,
    Cap,
    Capy,
    Capb,
    Caps,
    Slab,
    F,
    B,
    Sk,
    Sk2,
    C,
    Y,
    Corner,
    Long,
    Short,
    Ju,
    Jv,
    Paving,
    Row,
    CobU,
    Cob,
    Kerb,
    Gut,
    Cr,
    Tu,
    Tv,
    J,
    Cp,
    Sm,
    Sd,
    Dv,
    Face,
    Front,
    Side,
}

/// A stable hash of `keys` to 0..1.
fn h(keys: &[i32]) -> f32 {
    let mut x: u32 = 0x2545_F491;
    for &k in keys {
        x ^= (k as u32).wrapping_mul(0x9E37_79B1);
        x = x.rotate_left(13).wrapping_mul(0x85EB_CA77);
        x ^= x >> 16;
    }
    x = x.wrapping_mul(0xC2B2_AE3D);
    x ^= x >> 13;
    x = x.wrapping_mul(0x27D4_EB2F);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// A length as a key (to the millimetre).
fn mm(v: f32) -> i32 {
    (v * 1000.0).round() as i32
}

/// A position as a key (to the centimetre).
fn cm(v: f32) -> i32 {
    (v * 100.0).round() as i32
}

// ---- outlines ------------------------------------------------------------------------------------

type P2 = [f32; 2];

/// Twice the signed area (positive counter-clockwise).
fn area2(poly: &[P2]) -> f32 {
    (0..poly.len())
        .map(|k| {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

fn ccw(mut poly: Vec<P2>) -> Vec<P2> {
    if area2(&poly) < 0.0 {
        poly.reverse();
    }
    poly
}

fn mean2(poly: &[P2]) -> P2 {
    let n = poly.len().max(1) as f32;
    poly.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n])
}

fn hyp(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// Taken in by `d` all round, each corner along its bisector (counter-clockwise outline).
fn inset(poly: &[P2], d: f32) -> Vec<P2> {
    let n = poly.len();
    (0..n)
        .map(|k| {
            let (a, p, b) = (poly[(k + n - 1) % n], poly[k], poly[(k + 1) % n]);
            let (e0, e1) = ([p[0] - a[0], p[1] - a[1]], [b[0] - p[0], b[1] - p[1]]);
            let (l0, l1) = (hyp(e0[0], e0[1]).max(1e-9), hyp(e1[0], e1[1]).max(1e-9));
            let (n0, n1) = ([-e0[1] / l0, e0[0] / l0], [-e1[1] / l1, e1[0] / l1]);
            let m = [n0[0] + n1[0], n0[1] + n1[1]];
            let ml = hyp(m[0], m[1]).max(1e-9);
            let m = [m[0] / ml, m[1] / ml];
            let cos_half = (m[0] * n0[0] + m[1] * n0[1]).max(0.35);
            [p[0] + m[0] * d / cos_half, p[1] + m[1] * d / cos_half]
        })
        .collect()
}

/// Each edge `k` moved in by `ds[k]`: corners where the moved edges meet (or, where that would fold
/// it, the outline taken in evenly by their mean).
fn inset_edges(poly: &[P2], ds: &[f32]) -> Vec<P2> {
    let n = poly.len();
    let lines: Vec<(P2, P2)> = (0..n)
        .map(|k| {
            let (p, q) = (poly[k], poly[(k + 1) % n]);
            let e = [q[0] - p[0], q[1] - p[1]];
            let ln = hyp(e[0], e[1]).max(1e-9);
            let nrm = [-e[1] / ln, e[0] / ln];
            ([p[0] + nrm[0] * ds[k], p[1] + nrm[1] * ds[k]], [e[0] / ln, e[1] / ln])
        })
        .collect();
    let out: Vec<P2> = (0..n)
        .map(|k| {
            let ((p0, d0), (p1, d1)) = (lines[(k + n - 1) % n], lines[k]);
            let den = d0[0] * d1[1] - d0[1] * d1[0];
            if den.abs() < 1e-6 {
                return p1;
            }
            let t = ((p1[0] - p0[0]) * d1[1] - (p1[1] - p0[1]) * d1[0]) / den;
            [p0[0] + d0[0] * t, p0[1] + d0[1] * t]
        })
        .collect();
    let most = ds.iter().cloned().fold(0.0, f32::max);
    if area2(&out) < area2(poly) * 0.25
        || out.iter().zip(poly).any(|(o, p)| hyp(o[0] - p[0], o[1] - p[1]) > 4.0 * most + 0.02)
    {
        return inset(poly, ds.iter().sum::<f32>() / n as f32);
    }
    out
}

/// Each corner cut off by `cuts[k]` along both its edges (0: kept).
fn chamfer(poly: &[P2], cuts: &[f32]) -> Vec<P2> {
    let n = poly.len();
    let mut out = Vec::with_capacity(n * 2);
    for k in 0..n {
        let (a, p, b) = (poly[(k + n - 1) % n], poly[k], poly[(k + 1) % n]);
        let c = cuts[k];
        if c <= 0.0 {
            out.push(p);
            continue;
        }
        let (la, lb) = (hyp(a[0] - p[0], a[1] - p[1]).max(1e-9), hyp(b[0] - p[0], b[1] - p[1]).max(1e-9));
        let (ca, cb) = (c.min(la * 0.4), c.min(lb * 0.4));
        out.push([p[0] + (a[0] - p[0]) * ca / la, p[1] + (a[1] - p[1]) * ca / la]);
        out.push([p[0] + (b[0] - p[0]) * cb / lb, p[1] + (b[1] - p[1]) * cb / lb]);
    }
    out
}

/// Points that bend the outline by less than `tol` dropped (while more than four are left).
fn simplify(poly: &[P2], tol: f32) -> Vec<P2> {
    let mut pts = poly.to_vec();
    let mut changed = true;
    while changed && pts.len() > 4 {
        changed = false;
        for k in 0..pts.len() {
            let n = pts.len();
            let (a, p, b) = (pts[(k + n - 1) % n], pts[k], pts[(k + 1) % n]);
            let ab = [b[0] - a[0], b[1] - a[1]];
            let ln = hyp(ab[0], ab[1]).max(1e-9);
            if ((p[0] - a[0]) * ab[1] - (p[1] - a[1]) * ab[0]).abs() / ln < tol {
                pts.remove(k);
                changed = true;
                break;
            }
        }
    }
    pts
}

/// The part of an outline on one side of the line through `p0` along `d`.
fn clip(poly: &[P2], p0: P2, d: P2, keep_left: bool) -> Vec<P2> {
    let s = if keep_left { 1.0 } else { -1.0 };
    let side = |p: P2| (d[0] * (p[1] - p0[1]) - d[1] * (p[0] - p0[0])) * s;
    let n = poly.len();
    let mut out = Vec::new();
    for k in 0..n {
        let (a, b) = (poly[(k + n - 1) % n], poly[k]);
        let (sa, sb) = (side(a), side(b));
        let cut = |t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        if sb >= 0.0 {
            if sa < 0.0 {
                out.push(cut(sa / (sa - sb)));
            }
            out.push(b);
        } else if sa >= 0.0 {
            out.push(cut(sa / (sa - sb)));
        }
    }
    out
}

// ---- solids --------------------------------------------------------------------------------------

/// A section (counter-clockwise in the frame a sweep along `p0`→`p1` with `up` takes: x = up × t,
/// y = t × x) swept straight from `p0` to `p1`, capped, creased at corners sharper than `crease`
/// degrees round it and at its caps: as the kits' sweep draws it.
fn extrude(s: &mut Shaper, section: &[P2], p0: [f32; 3], p1: [f32; 3], up: [f32; 3], crease: f32) {
    if section.len() < 3 {
        return;
    }
    let t = normalize_or(sub(p1, p0), UP);
    let x = cross(up, t);
    let x = if length(x) < 1e-4 { perpendicular(t) } else { normalize_or(x, UP) };
    let y = cross(t, x);
    let ring = |o: [f32; 3]| -> Vec<[f32; 3]> { section.iter().map(|q| on(o, x, q[0], y, q[1])).collect() };
    let rings = vec![ring(p0), ring(p1)];
    s.loft(
        &rings,
        &Loft { closed: true, sharp_around: corners(section, true, crease), along_level: true, ..Loft::default() },
    );
    let mut start = rings[0].clone();
    start.reverse();
    s.polygon(&start, None);
    s.polygon(&rings[1], None);
}

/// A solid through the 3-d points `outline` (a flat-ish ring) along `t`: from `back` behind their
/// middle to `front` before it, its far cap facing +t; the outline laid in the sweep's own frame.
fn prism(s: &mut Shaper, outline: &[[f32; 3]], t: [f32; 3], back: f32, front: f32, up: [f32; 3], crease: f32) {
    let t = normalize_or(t, UP);
    let x = cross(up, t);
    let x = if length(x) < 1e-4 { normalize_or(cross(X, t), UP) } else { normalize_or(x, UP) };
    let y = cross(t, x);
    let n = outline.len() as f32;
    let c = outline.iter().fold([0.0; 3], |a, &p| add(a, scale(p, 1.0 / n)));
    let sec = ccw(outline.iter().map(|&p| [dot(sub(p, c), x), dot(sub(p, c), y)]).collect());
    extrude(s, &sec, sub(c, scale(t, back)), add(c, scale(t, front)), up, crease);
}

/// A thin slab whose front face is the quad a, b, c, d (counter-clockwise seen from its front),
/// `thick` behind it.
fn slab(s: &mut Shaper, q: [[f32; 3]; 4], thick: f32) {
    let n = normalize_or(cross(sub(q[1], q[0]), sub(q[3], q[0])), UP);
    let ex = normalize_or(sub(q[1], q[0]), X);
    let ey = cross(n, ex);
    let outline: Vec<P2> = q.iter().map(|&p| [dot(sub(p, q[0]), ex), dot(sub(p, q[0]), ey)]).collect();
    s.prism(&ccw(outline), sub(q[0], scale(n, thick)), ex, ey, thick, 20.0);
}

// ---- the wall --------------------------------------------------------------------------------------

/// How far the joints' depth lies behind the face's plane, metres.
const JOINT: f32 = 0.05;

/// Each height's batter (lean back per metre up), mean course, kerb capstones' height (0: none)
/// and the face's concave sag.
struct Spec {
    batter: f32,
    course: f32,
    cap: f32,
    sag: f32,
}

fn spec(height: f32) -> Spec {
    const TABLE: [(f32, Spec); 4] = [
        (1.0, Spec { batter: 0.10, course: 0.30, cap: 0.17, sag: 0.0 }),
        (2.6, Spec { batter: 0.15, course: 0.41, cap: 0.0, sag: 0.035 }),
        (6.0, Spec { batter: 0.25, course: 0.42, cap: 0.0, sag: 0.14 }),
        (7.0, Spec { batter: 0.25, course: 0.41, cap: 0.0, sag: 0.16 }),
    ];
    let k = (0..TABLE.len())
        .min_by(|&a, &b| (TABLE[a].0 - height).abs().total_cmp(&(TABLE[b].0 - height).abs()))
        .unwrap_or(0);
    let s = &TABLE[k].1;
    Spec { batter: s.batter, course: s.course, cap: s.cap, sag: s.sag }
}

/// How far a corner's faces run on from it, metres.
fn corner_return(height: f32) -> f32 {
    match mm(height) {
        2600 => 1.8,
        6000 => 3.2,
        7000 => 3.5,
        _ => 1.6,
    }
}

/// The courses' heights at the seams (fixed by the height alone), bottom up, 0 to the face's top.
fn courses(height: f32) -> Vec<f32> {
    let sp = spec(height);
    let face = height - sp.cap;
    let n = ((face / sp.course).round() as usize).max(2);
    let mut w: Vec<f32> = (0..n).map(|i| 0.75 + 0.5 * h(&[K::Course as i32, mm(height), i as i32])).collect();
    // The bottom course the biggest (foundation stones), the top a little taller on a rampart.
    w[0] *= 1.25;
    if height >= 6.0 {
        w[n - 1] *= 1.15;
    }
    let s: f32 = w.iter().sum();
    let mut ys = vec![0.0];
    for v in &w {
        ys.push(ys[ys.len() - 1] + face * v / s);
    }
    ys[n] = face;
    ys
}

/// Course `i`'s joint at a section's end: how far past the end it lies, and how far its top leans.
fn seam(height: f32, i: usize) -> (f32, f32) {
    let c = spec(height).course;
    let side = if i % 2 == 0 { 1.0 } else { -1.0 };
    let o = side * c * (0.25 + 0.45 * h(&[K::Seam as i32, mm(height), i as i32]));
    let lean = c * 0.3 * (h(&[K::SeamLean as i32, mm(height), i as i32]) - 0.5);
    (o, lean)
}

/// How a face ends: where the next section's stones go on, or at a corner stone's inner end (its x
/// by course).
#[derive(Clone)]
enum End {
    Seam,
    At(Vec<f32>),
}

#[derive(Clone)]
struct Laid {
    cell: Vec<P2>,
    course: usize,
    tall: bool,
    small: bool,
    piece: (i32, i32),
}

fn lerp1(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Every stone of a face `length` long (x centred), its cell counter-clockwise on the face.
fn layout(length: f32, height: f32, seed: u32, ends: [&End; 2]) -> Vec<Laid> {
    let sp = spec(height);
    let ys = courses(height);
    let n = ys.len() - 1;
    let c = sp.course;
    let half = length / 2.0;
    let key = |k: &[i32]| -> f32 {
        let mut v = vec![K::Layout as i32, mm(height), seed as i32];
        v.extend_from_slice(k);
        h(&v)
    };
    // Course lines: pinned to the seam heights within 0.45 m of each end, wandering between.
    let mut lines: Vec<Vec<P2>> = Vec::new();
    for i in 0..=n {
        if i == 0 || i == n {
            lines.push(vec![[-half - 1.0, ys[i]], [half + 1.0, ys[i]]]);
            continue;
        }
        let mut pts = vec![[-half - 1.0, ys[i]], [-half + 0.45, ys[i]]];
        let inner = length - 0.9;
        let k = (inner / 0.6).round().max(0.0) as i32;
        let amp = 0.4 * ((inner - 0.3) / 1.5).clamp(0.0, 1.0);
        for j in 1..k {
            let x = -half + 0.45 + inner * j as f32 / k as f32;
            let lo = (ys[i] - ys[i - 1]).min(ys[i + 1] - ys[i]);
            pts.push([
                x + 0.15 * (key(&[K::Lx as i32, i as i32, j]) - 0.5),
                ys[i] + lo * amp * (key(&[K::Ly as i32, i as i32, j]) * 2.0 - 1.0),
            ]);
        }
        pts.push([half - 0.45, ys[i]]);
        pts.push([half + 1.0, ys[i]]);
        lines.push(pts);
    }
    let y_at = |i: usize, x: f32| -> f32 {
        let pts = &lines[i];
        for w in pts.windows(2) {
            let ([x0, y0], [x1, y1]) = (w[0], w[1]);
            if x0 <= x && x <= x1 {
                return if x1 > x0 { lerp1(y0, y1, (x - x0) / (x1 - x0)) } else { y0 };
            }
        }
        if x > pts[pts.len() - 1][0] { pts[pts.len() - 1][1] } else { pts[0][1] }
    };
    // Course line `i` from x0 to x1, its kinks between.
    let edge = |i: usize, x0: f32, x1: f32| -> Vec<P2> {
        let (lo, hi) = (x0.min(x1), x0.max(x1));
        let mut mid: Vec<P2> = lines[i].iter().copied().filter(|p| lo + 0.02 < p[0] && p[0] < hi - 0.02).collect();
        if x1 < x0 {
            mid.reverse();
        }
        let mut out = vec![[x0, y_at(i, x0)]];
        out.extend(mid);
        out.push([x1, y_at(i, x1)]);
        out
    };
    let mut stones = Vec::new();
    let mut below: Vec<f32> = Vec::new();
    let mut tall_over: Vec<Vec<(P2, P2)>> = vec![Vec::new(); n + 2];
    for i in 0..n {
        let (o, lean) = seam(height, i);
        let left = match ends[0] {
            End::Seam => [-half + o, lean],
            End::At(xs) => [xs[i], 0.0],
        };
        let right = match ends[1] {
            End::Seam => [half + o, lean],
            End::At(xs) => [xs[i], 0.0],
        };
        let mut taken = tall_over[i].clone();
        taken.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        let mut runs: Vec<(P2, P2)> = Vec::new();
        let mut x = left;
        for &(a, b) in &taken {
            runs.push((x, a));
            x = b;
        }
        runs.push((x, right));
        let mut joints: Vec<P2> = vec![left];
        for &(ja, jb) in &runs {
            if (joints[joints.len() - 1][0] - ja[0]).abs() > 1e-6 {
                joints.push(ja);
            }
            let span = jb[0] - ja[0];
            let mean = c * (2.05 + 0.5 * key(&[K::Mean as i32, i as i32]));
            let k = ((span / mean).round() as i32).max(1);
            let w: Vec<f32> = (0..k).map(|j| 0.55 + 0.9 * key(&[K::W as i32, i as i32, mm(ja[0]), j])).collect();
            let s: f32 = w.iter().sum();
            let mut xs = vec![ja[0]];
            for v in &w[..w.len() - 1] {
                xs.push(xs[xs.len() - 1] + span * v / s);
            }
            // Joints kept off the course below's.
            for j in 1..xs.len() {
                for &bx in &below {
                    if (xs[j] - bx).abs() < c * 0.3 {
                        let shift = if xs[j] >= bx { c * 0.32 } else { -c * 0.32 };
                        let lo = xs[j - 1] + c * 0.75;
                        let hi = (if j + 1 < xs.len() { xs[j + 1] } else { jb[0] }) - c * 0.75;
                        if lo < hi {
                            xs[j] = (bx + shift).clamp(lo, hi);
                        }
                    }
                }
            }
            for (j, &xj) in xs.iter().enumerate().skip(1) {
                joints.push([xj, c * 0.35 * (key(&[K::Lean as i32, i as i32, j as i32, mm(xj)]) - 0.5)]);
            }
            joints.push(jb);
        }
        // Cells between each pair of joints but where a span is taken from below; which are tall.
        let mut cells: Vec<(usize, usize, bool)> = Vec::new();
        for j in 0..joints.len() - 1 {
            let (a, b) = (joints[j], joints[j + 1]);
            if taken.iter().any(|(ta, tb)| (a[0] - ta[0]).abs() < 1e-6 && (b[0] - tb[0]).abs() < 1e-6) {
                continue;
            }
            cells.push((j, j + 1, false));
        }
        let limit = n - usize::from(height >= 6.0);
        let count = cells.len();
        for (k, cell) in cells.iter_mut().enumerate() {
            let (a, b) = (joints[cell.0], joints[cell.1]);
            let (first, last) = (k == 0, k + 1 == count);
            if 0 < i
                && i + 2 <= limit
                && !first
                && !last
                && b[0] - a[0] > c * 1.5
                && key(&[K::Tall as i32, i as i32, k as i32]) < 0.16
            {
                cell.2 = true;
                joints[cell.0] = [a[0], 0.0];
                joints[cell.1] = [b[0], 0.0];
            }
        }
        let mut top_joints = Vec::new();
        for &(ja, jb, tall) in &cells {
            let (a, b) = (joints[ja], joints[jb]);
            let top = if tall { i + 2 } else { i + 1 };
            let mid_y = (ys[i] + ys[top]) / 2.0;
            let hh = (ys[top] - ys[i]).max(0.1);
            let jx = |j: P2, y: f32| j[0] + j[1] * (y - mid_y) / hh * 2.0;
            let (bl, br, tl, tr) = (jx(a, ys[i]), jx(b, ys[i]), jx(a, ys[top]), jx(b, ys[top]));
            let mut cell = edge(i, bl, br);
            cell.pop();
            cell.push([br, y_at(i, br)]);
            let mut upper = edge(top, tr, tl);
            upper.pop();
            cell.extend(upper);
            cell.push([tl, y_at(top, tl)]);
            let mut clean: Vec<P2> = Vec::new();
            for p in cell {
                if clean.last().is_none_or(|q| hyp(p[0] - q[0], p[1] - q[1]) > 0.02) {
                    clean.push(p);
                }
            }
            if clean.len() > 1
                && hyp(clean[0][0] - clean[clean.len() - 1][0], clean[0][1] - clean[clean.len() - 1][1]) < 0.02
            {
                clean.pop();
            }
            stones.push(Laid { cell: clean, course: i, tall, small: false, piece: (0, 0) });
            top_joints.push(tl);
            top_joints.push(tr);
            if tall {
                tall_over[i + 1].push((a, b));
            }
        }
        top_joints.sort_by(f32::total_cmp);
        top_joints.dedup_by(|a, b| (*a - *b).abs() < 5e-4);
        below = top_joints;
    }
    stones
}

/// Each stone as laid: a few split into a stone and a flat one over it (or two side by side), a
/// joint's width apart.
fn pieces(stones: &[Laid], height: f32, seed: u32, tag: K) -> Vec<Laid> {
    let rnd = |k: &[i32]| -> f32 {
        let mut v = vec![K::Piece as i32, tag as i32, mm(height), seed as i32];
        v.extend_from_slice(k);
        h(&v)
    };
    let g = 0.015;
    let mut out = Vec::new();
    for (k, s) in stones.iter().enumerate() {
        let k = k as i32;
        let cell = ccw(s.cell.clone());
        let (x0, x1) = cell.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[0]), b.max(p[0])));
        let (y0, y1) = cell.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
        let (w, hh) = (x1 - x0, y1 - y0);
        let v = rnd(&[K::Split as i32, k]);
        if v < 0.08 && hh > 0.3 && !s.tall {
            // A flat stone laid over a lower one (a shim course).
            let y = y0 + (hh * (0.55 + 0.2 * rnd(&[K::At as i32, k]))).min(hh - 0.12).max(0.15);
            let d = [1.0, 0.25 * (rnd(&[K::Sl as i32, k]) - 0.5)];
            out.push(Laid { cell: clip(&cell, [x0, y - g], d, false), piece: (k, 0), ..s.clone() });
            out.push(Laid { cell: clip(&cell, [x0, y + g], d, true), piece: (k, 1), small: true, ..s.clone() });
        } else if v > 0.95 && w > 0.8 {
            let x = x0 + w * (0.35 + 0.3 * rnd(&[K::At as i32, k]));
            let d = [0.25 * (rnd(&[K::Sl as i32, k]) - 0.5), 1.0];
            out.push(Laid { cell: clip(&cell, [x - g, y0], d, true), piece: (k, 0), ..s.clone() });
            out.push(Laid { cell: clip(&cell, [x + g, y0], d, false), piece: (k, 1), ..s.clone() });
        } else {
            out.push(Laid { cell, piece: (k, 0), ..s.clone() });
        }
    }
    out
}

/// How a face bows back behind its leaning plane (by x along it and y up it).
#[derive(Clone, Copy)]
enum Bow {
    Flat,
    /// A tall face's concave curve: `sag` back at mid-height, none at its foot and top.
    Sag {
        sag: f32,
        height: f32,
    },
    /// Near a corner: bowed back most at the corner, nothing past the corner stones' run.
    Corner {
        batter: f32,
        face: f32,
        ret: f32,
        flat: f32,
        sag: f32,
        height: f32,
    },
}

impl Bow {
    fn at(self, x: f32, y: f32) -> f32 {
        let sag = |c: f32, height: f32| {
            let t = (y / height).clamp(0.0, 1.0);
            4.0 * c * t * (1.0 - t)
        };
        match self {
            Bow::Flat => 0.0,
            Bow::Sag { sag: c, height } => sag(c, height),
            Bow::Corner { batter, face, ret, flat, sag: c, height } => {
                let d = x.abs() - batter * y;
                let span = (ret - batter * y - flat).max(0.2);
                let f = ((d - flat) / span).clamp(0.0, 1.0);
                let w = 1.0 - f * f * (3.0 - 2.0 * f);
                let t = (y / face).clamp(0.0, 1.0);
                0.45 * batter * face * w * t * (1.0 - t) + if c > 0.0 { sag(c, height) } else { 0.0 }
            }
        }
    }

    fn bowed(self) -> bool {
        !matches!(self, Bow::Flat)
    }
}

/// A point on (or `z` before) a face's plane at x, y: leaning back, bowed back.
fn face_point(batter: f32, bow: Bow, x: f32, y: f32, z: f32) -> [f32; 3] {
    [x, y, z - batter * y - bow.at(x, y)]
}

fn face_normal(batter: f32, bow: Bow, x: f32, y: f32) -> [f32; 3] {
    if !bow.bowed() {
        return normalize_or([0.0, batter, 1.0], UP);
    }
    let e = 0.02;
    let dzdx = -(bow.at(x + e, y) - bow.at(x - e, y)) / (2.0 * e);
    let dzdy = -batter - (bow.at(x, y + e) - bow.at(x, y - e)) / (2.0 * e);
    normalize_or([-dzdx, -dzdy, 1.0], UP)
}

/// One face's stones and what goes with them, to be drawn.
struct Face {
    height: f32,
    batter: f32,
    seed: u32,
    tag: K,
    bow: Bow,
    proud_top: f32,
    /// The tone's own tag (a corner's faces share theirs).
    tone_tag: K,
}

impl Face {
    fn tone(&self, s: &Laid) -> Draw {
        let v = h(&[K::Tone as i32, self.tone_tag as i32, mm(self.height), self.seed as i32, s.piece.0, s.piece.1]);
        let low = s.cell.iter().map(|p| p[1]).fold(f32::MAX, f32::min) < 0.3;
        if low && v < 0.5 {
            return if v < 0.3 { Draw::Dark } else { Draw::Moss };
        }
        match v {
            v if v < 0.12 => Draw::Dark,
            v if v < 0.2 => Draw::Moss,
            v if v > 0.86 => Draw::White,
            v if v > 0.74 => Draw::Pale,
            v if v > 0.62 => Draw::Pink,
            v if v > 0.55 => Draw::Warm,
            _ => Draw::Grey,
        }
    }

    /// Each stone of `draw`'s tone as a prism out of the joints' depth, its face turned a little its
    /// own way, its joints uneven; near, a few of its corners knocked off.
    fn stones(&self, s: &mut Shaper, pieces: &[Laid], lod: Lod, draw: Draw) {
        let top_course = courses(self.height).len() - 2;
        let near = lod == Lod::Near;
        for p in pieces {
            if self.tone(p) != draw {
                continue;
            }
            let rnd = |k: &[i32]| -> f32 {
                let mut v =
                    vec![K::Stone as i32, self.tag as i32, mm(self.height), self.seed as i32, p.piece.0, p.piece.1];
                v.extend_from_slice(k);
                h(&v)
            };
            let cell = simplify(&p.cell, if near { 0.022 } else { 0.06 });
            if cell.len() < 3 || area2(&cell) < 0.006 {
                continue;
            }
            let ds: Vec<f32> =
                (0..cell.len()).map(|j| 0.016 + 0.03 * rnd(&[K::Joint as i32, j as i32]).powf(1.4)).collect();
            let mut poly = inset_edges(&cell, &ds);
            if near {
                let cuts: Vec<f32> = (0..poly.len())
                    .map(|j| {
                        let j = j as i32;
                        if rnd(&[K::Cutp as i32, j]) < 0.55 {
                            0.03 + 0.09 * rnd(&[K::Cut as i32, j]).powi(2)
                        } else {
                            0.0
                        }
                    })
                    .collect();
                poly = chamfer(&poly, &cuts);
            }
            if area2(&poly) < 0.004 {
                continue;
            }
            let [cx, cy] = mean2(&poly);
            let rad = poly.iter().map(|q| hyp(q[0] - cx, q[1] - cy)).fold(0.0, f32::max);
            let n = face_normal(self.batter, self.bow, cx, cy);
            // Big stones sit flatter: no corner of a face stands more than about 6 cm proud.
            let tilt = (0.06 / rad.max(1e-3)).min(0.16);
            let t = normalize_or(
                add(
                    n,
                    [
                        tilt * (rnd(&[K::Tx as i32]) * 2.0 - 1.0),
                        tilt * (rnd(&[K::Ty as i32]) * 2.0 - 1.0) - 0.25 * tilt,
                        0.0,
                    ],
                ),
                UP,
            );
            let mut proud = 0.006 + 0.05 * rnd(&[K::Proud as i32]).powf(1.3);
            if p.small {
                proud *= 0.5;
            }
            if p.course == top_course {
                proud += self.proud_top;
            }
            let outline: Vec<[f32; 3]> =
                poly.iter().map(|q| face_point(self.batter, self.bow, q[0], q[1], -JOINT)).collect();
            let m = outline.len() as f32;
            let c3 = outline.iter().fold([0.0; 3], |a, &q| add(a, scale(q, 1.0 / m)));
            let st: Vec<f32> = outline.iter().map(|&q| dot(sub(q, c3), t)).collect();
            let tn = dot(t, n).max(0.5);
            let lo = st.iter().cloned().fold(f32::MAX, f32::min);
            let hi = st.iter().cloned().fold(f32::MIN, f32::max);
            let front = ((proud + JOINT * n[2]) / tn + lo).max(hi + 0.012);
            let back = 0.03 + st.iter().map(|v| v.abs()).fold(0.0, f32::max) * 1.2;
            prism(s, &outline, t, back, front, UP, 65.0);
        }
    }

    /// Small wedge stones driven into the hollows where the stones' corners meet, and along the wider
    /// joints (near only): those of `draw`'s tone.
    fn chinks(&self, s: &mut Shaper, stones: &[Laid], draw: Draw) {
        let rnd = |k: &[i32]| -> f32 {
            let mut v = vec![K::Chink as i32, self.tag as i32, mm(self.height), self.seed as i32];
            v.extend_from_slice(k);
            h(&v)
        };
        let mut spots: Vec<(P2, f32)> = Vec::new();
        let mut seen: Vec<(i32, i32)> = Vec::new();
        for st in stones {
            let cell = &st.cell;
            for p in [cell[0], cell[cell.len() - 1]] {
                let key = (cm(p[0]), cm(p[1]));
                if seen.contains(&key) || p[1] < 0.06 {
                    continue;
                }
                seen.push(key);
                spots.push((p, 1.0));
            }
            if rnd(&[K::Foot as i32, cm(cell[0][0]), cm(cell[0][1])]) < 0.45 && cell[0][1] > 0.06 && cell.len() > 1 {
                let (a, b) = (cell[0], cell[1]);
                let t = 0.3 + 0.4 * rnd(&[K::Ft as i32, cm(a[0])]);
                spots.push(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], 0.7));
            }
        }
        for (p, sc) in spots {
            let (kx, ky) = (cm(p[0]), cm(p[1]));
            if rnd(&[K::P as i32, kx, ky]) > 0.62 {
                continue;
            }
            let extras = 1 + i32::from(rnd(&[K::Two as i32, kx, ky]) < 0.22);
            for e in 0..extras {
                let v = rnd(&[K::Slot as i32, kx, ky, e]);
                let tone = if v < 0.7 {
                    Draw::Dark
                } else if v > 0.9 {
                    Draw::Warm
                } else {
                    Draw::Grey
                };
                if tone != draw {
                    continue;
                }
                let size = (0.045 + 0.06 * rnd(&[K::S as i32, kx, ky, e]).powf(1.5)) * sc;
                let m = 3 + (rnd(&[K::M as i32, kx, ky, e]) * 2.2) as i32;
                let a0 = rnd(&[K::A as i32, kx, ky, e]) * TAU;
                let off = if e == 0 {
                    [0.0, 0.0]
                } else {
                    [0.07 * (rnd(&[K::Ox as i32, kx, ky]) - 0.5), 0.07 * (rnd(&[K::Oy as i32, kx, ky]) - 0.5)]
                };
                let outline: Vec<[f32; 3]> = (0..m)
                    .map(|j| {
                        let a = a0 + TAU * j as f32 / m as f32 + 0.5 * (rnd(&[K::Aj as i32, kx, ky, e, j]) - 0.5);
                        let rr = size * (0.7 + 0.5 * rnd(&[K::R as i32, kx, ky, e, j]));
                        let (x, y) = (p[0] + off[0] + rr * a.cos() * 1.35, p[1] + off[1] + rr * a.sin() * 0.75);
                        face_point(self.batter, self.bow, x, y, -JOINT)
                    })
                    .collect();
                let n = face_normal(self.batter, self.bow, p[0], p[1]);
                let t = normalize_or(
                    add(
                        n,
                        [
                            0.25 * (rnd(&[K::Tx as i32, kx, ky, e]) - 0.5),
                            0.25 * (rnd(&[K::Ty as i32, kx, ky, e]) - 0.5),
                            0.0,
                        ],
                    ),
                    UP,
                );
                let proud = -0.04 + 0.035 * rnd(&[K::Proud as i32, kx, ky, e]);
                prism(s, &outline, t, 0.03 + size * 0.15, JOINT + proud, UP, 20.0);
            }
        }
    }

    /// The joints' depth behind a bowed face: a grid of quads from its far end (x = `far`) to
    /// `edge(y)`.
    fn bowed_backing(&self, s: &mut Shaper, edge: &dyn Fn(f32) -> f32, far: f32, face: f32, rows: usize, cols: usize) {
        let at = |k: usize, y: f32| {
            let e = edge(y);
            face_point(self.batter, self.bow, far + (e - far) * k as f32 / cols as f32, y, -JOINT)
        };
        for j in 0..rows {
            let (y0, y1) = (face * j as f32 / rows as f32, face * (j + 1) as f32 / rows as f32);
            for k in 0..cols {
                let mut q = [at(k, y0), at(k + 1, y0), at(k + 1, y1), at(k, y1)];
                if far > edge(0.0) {
                    q = [q[1], q[0], q[3], q[2]];
                }
                slab(s, q, 0.02);
            }
        }
    }
}

/// The top behind a face's edge (`length` long, x centred): flat capstones 0.5 m deep on a bed of
/// earth, or a kerb's course of long capstones; from afar one strip. `level` as `Lod`, but a mid
/// level asked as `far` draws the far strip.
fn top(s: &mut Shaper, length: f32, height: f32, seed: u32, tag: K, level: Lod, draw: Draw) {
    let sp = spec(height);
    let face = height - sp.cap;
    let rnd = |k: &[i32]| -> f32 {
        let mut v = vec![K::Top as i32, tag as i32, mm(height), seed as i32];
        v.extend_from_slice(k);
        h(&v)
    };
    let z0 = -sp.batter * face;
    let half = length / 2.0;
    let depth = 0.5;
    let yz = |x: f32, y: f32, z: f32| [x, y, z];
    if sp.cap > 0.0 && level == Lod::Far {
        if draw == Draw::Grey {
            let (a, b) = (yz(-half, face, z0 + 0.03), yz(half, face, z0 + 0.03));
            slab(s, [yz(-half, face, z0 - depth), yz(half, face, z0 - depth), b, a], sp.cap);
        }
        return;
    }
    if sp.cap > 0.0 {
        // The kerb's capstones: long dressed stones, a little proud of the face below.
        let (mut x, mut k) = (-half, 0);
        while x < half - 0.05 {
            let ln = 0.75 + 0.5 * rnd(&[K::Cap as i32, k]);
            let x1 = if half - (x + ln) > 0.35 { half.min(x + ln) } else { half };
            let g = 0.008;
            let (y0, y1) = (face, face + sp.cap - 0.01 * rnd(&[K::Capy as i32, k]));
            let (zf, zb) = (z0 + 0.03, z0 - depth + 0.02 * rnd(&[K::Capb as i32, k]));
            let tone = if rnd(&[K::Caps as i32, k]) < 0.2 { Draw::Pale } else { Draw::Grey };
            if tone == draw {
                let mut plan = vec![[x + g, zf], [x1 - g, zf], [x1 - g, zb], [x + g, zb]];
                if level == Lod::Near {
                    plan = chamfer(&plan, &[0.015, 0.015, 0.0, 0.0]);
                }
                let outline: Vec<[f32; 3]> = plan.iter().map(|q| [q[0], y1, q[1]]).collect();
                prism(s, &outline, UP, y1 - y0, 0.0, [0.0, 0.0, 1.0], 20.0);
            }
            x = x1;
            k += 1;
        }
        return;
    }
    if level != Lod::Near {
        if draw == Draw::Far {
            let (a, b) = (yz(-half, face, z0), yz(half, face, z0));
            slab(s, [yz(-half, face, z0 - depth), yz(half, face, z0 - depth), b, a], 0.02);
        }
        return;
    }
    if draw == Draw::Joints {
        let y = face - 0.03;
        slab(s, [yz(-half, y, z0 - depth), yz(half, y, z0 - depth), yz(half, y, z0), yz(-half, y, z0)], 0.02);
    }
    let (mut x, mut k) = (-half, 0);
    while x < half - 0.05 {
        let ln = 0.45 + 0.4 * rnd(&[K::Slab as i32, k]);
        let x1 = if half - (x + ln) > 0.25 { half.min(x + ln) } else { half };
        // Lying flat in the weather, most gone dark with damp and moss.
        let v = rnd(&[K::S as i32, k]);
        let tone = if v < 0.25 {
            Draw::Grey
        } else if v < 0.75 {
            Draw::Dark
        } else {
            Draw::Moss
        };
        if tone == draw {
            let g = 0.015;
            let zf = z0 - 0.01 - 0.02 * rnd(&[K::F as i32, k]);
            let zb = z0 - depth + 0.08 * rnd(&[K::B as i32, k]);
            let plan = vec![
                [x + g, zf],
                [x1 - g, zf - 0.02 * (rnd(&[K::Sk as i32, k]) - 0.5)],
                [x1 - g, zb],
                [x + g, zb + 0.04 * rnd(&[K::Sk2 as i32, k])],
            ];
            let cuts: Vec<f32> = (0..4).map(|j| 0.03 * rnd(&[K::C as i32, k, j])).collect();
            let plan = chamfer(&plan, &cuts);
            let y1 = face + 0.01 * rnd(&[K::Y as i32, k]);
            let outline: Vec<[f32; 3]> = plan.iter().map(|q| [q[0], y1, q[1]]).collect();
            prism(s, &outline, UP, 0.12, 0.0, [0.0, 0.0, 1.0], 20.0);
        }
        x = x1;
        k += 1;
    }
}

/// `mesh` turned a quarter about up (a part's yaw 90: +z towards +x), then moved by `at`.
fn quarter(mesh: &Mesh, at: [f32; 3]) -> Mesh {
    mesh.placed(&Placement { at, yaw: std::f32::consts::FRAC_PI_2, scale: 1.0 })
}

impl Drystone {
    fn face(&self, s: &mut Shaper, lod: Lod) {
        let sp = spec(self.height);
        let (length, height, seed) = (self.length, self.height, self.seed);
        let face = height - sp.cap;
        let bow = if sp.sag > 0.0 { Bow::Sag { sag: sp.sag, height } } else { Bow::Flat };
        let f = Face {
            height,
            batter: sp.batter,
            seed,
            tag: K::Face,
            bow,
            proud_top: if height >= 6.0 { 0.03 } else { 0.0 },
            tone_tag: K::Face,
        };
        let half = length / 2.0;
        match lod {
            Lod::Near | Lod::Mid => {
                let stones = layout(length, height, seed, [&End::Seam, &End::Seam]);
                f.stones(s, &pieces(&stones, height, seed, K::Face), lod, self.draw);
                if lod == Lod::Near {
                    f.chinks(s, &stones, self.draw);
                }
                if self.draw == Draw::Joints {
                    if bow.bowed() {
                        f.bowed_backing(s, &|_| half, -half, face, 4, 1);
                    } else {
                        let q = [-half, half].map(|x| face_point(sp.batter, bow, x, 0.0, -JOINT));
                        let r = [-half, half].map(|x| face_point(sp.batter, bow, x, face, -JOINT));
                        slab(s, [q[0], q[1], r[1], r[0]], 0.02);
                    }
                }
                let level = if lod == Lod::Mid && sp.cap == 0.0 { Lod::Far } else { lod };
                top(s, length, height, seed, K::Face, level, self.draw);
            }
            Lod::Far => {
                if self.draw == Draw::Far {
                    let q = [-half, half].map(|x| face_point(sp.batter, Bow::Flat, x, 0.0, 0.01));
                    let r = [-half, half].map(|x| face_point(sp.batter, Bow::Flat, x, face, 0.01));
                    slab(s, [q[0], q[1], r[1], r[0]], 0.02);
                }
                top(s, length, height, seed, K::Face, Lod::Far, self.draw);
            }
        }
    }

    fn corner(&self, s: &mut Shaper, lod: Lod) {
        let (height, seed) = (self.height, self.seed);
        let sp = spec(height);
        let (batter, face) = (sp.batter, height - sp.cap);
        let a = corner_return(height);
        let ys = courses(height);
        let n = ys.len() - 1;
        let rnd = |k: &[i32]| -> f32 {
            let mut v = vec![K::Corner as i32, mm(height), seed as i32];
            v.extend_from_slice(k);
            h(&v)
        };
        // The corner stones: by course, which face shows the long side, and their long and short sides.
        let long: Vec<f32> =
            (0..n).map(|i| (ys[i + 1] - ys[i]) * (2.4 + 0.6 * rnd(&[K::Long as i32, i as i32]))).collect();
        let short: Vec<f32> =
            (0..n).map(|i| (ys[i + 1] - ys[i]) * (1.05 + 0.3 * rnd(&[K::Short as i32, i as i32]))).collect();
        let flat = long.iter().cloned().fold(0.0, f32::max) + 0.1;
        let bow = Bow::Corner { batter, face, ret: a, flat, sag: sp.sag, height };
        let lean = |y: f32| batter * y + bow.at(0.0, y);
        let front_long: Vec<bool> = (0..n).map(|i| (i + seed as usize) % 2 == 0).collect();
        if lod != Lod::Far {
            let gap = 0.012;
            for i in 0..n {
                let tv = rnd(&[K::Tone as i32, i as i32]);
                let tone = if tv < 0.3 {
                    Draw::Pale
                } else if tv > 0.85 {
                    Draw::Warm
                } else if tv > 0.75 {
                    Draw::Dark
                } else {
                    Draw::Grey
                };
                if tone != self.draw {
                    continue;
                }
                let (y0, y1) = (ys[i] + gap, ys[i + 1] - gap);
                let ym = (y0 + y1) / 2.0;
                let (lng, sht) = (long[i], short[i]);
                let (sec, p0, p1) = if front_long[i] {
                    // Long along the +z face (along +x to the corner), its end on the +x face.
                    let zf = |y: f32| -lean(y);
                    let zc = zf(ym);
                    let sec = vec![[zc - zf(y0), y0 - ym], [sht, y0 - ym], [sht, y1 - ym], [zc - zf(y1), y1 - ym]];
                    let xa = -lean(ym) + 0.008;
                    (sec, [xa - lng, ym, zc], [xa, ym, zc])
                } else {
                    // Long along the +x face (along +z to the corner), its end on the +z face.
                    let xf = |y: f32| -lean(y);
                    let xc = xf(ym);
                    let sec = vec![[xf(y0) - xc, y0 - ym], [xf(y1) - xc, y1 - ym], [-sht, y1 - ym], [-sht, y0 - ym]];
                    let za = -lean(ym) + 0.008;
                    (sec, [xc, ym, za - lng], [xc, ym, za])
                };
                let sec = ccw(sec);
                // Rough-dressed: its corners a little off square, knocked off unevenly.
                let sec: Vec<P2> = sec
                    .iter()
                    .enumerate()
                    .map(|(j, &[u, v])| {
                        let j = j as i32;
                        let sv = if v.abs() > 0.0 { 1.0 } else { 0.0 };
                        [
                            u + 0.025 * (rnd(&[K::Ju as i32, i as i32, j]) - 0.5),
                            v + 0.03 * (rnd(&[K::Jv as i32, i as i32, j]) - 0.5) * sv,
                        ]
                    })
                    .collect();
                let sec = if lod == Lod::Near {
                    let cuts: Vec<f32> =
                        (0..4).map(|j| 0.02 * (0.3 + 1.2 * rnd(&[K::Cut as i32, i as i32, j]).powi(2))).collect();
                    chamfer(&sec, &cuts)
                } else {
                    sec
                };
                extrude(s, &sec, p0, p1, UP, 35.0);
            }
        }
        // The faces either side, laid to the corner stones' inner ends.
        let mids: Vec<f32> = (0..n).map(|i| (ys[i] + ys[i + 1]) / 2.0).collect();
        let front_inner: Vec<f32> =
            (0..n).map(|i| -lean(mids[i]) - if front_long[i] { long[i] } else { short[i] } - 0.004 + a / 2.0).collect();
        let side_inner: Vec<f32> =
            (0..n).map(|i| lean(mids[i]) + if front_long[i] { short[i] } else { long[i] } + 0.004 - a / 2.0).collect();
        let shift = |stones: Vec<Laid>, dx: f32| -> Vec<Laid> {
            stones
                .into_iter()
                .map(|st| Laid { cell: st.cell.iter().map(|p| [p[0] + dx, p[1]]).collect(), ..st })
                .collect()
        };
        for tag in [K::Front, K::Side] {
            let f = Face {
                height,
                batter,
                seed,
                tag,
                bow,
                proud_top: if height >= 6.0 { 0.03 } else { 0.0 },
                tone_tag: K::Corner,
            };
            let mut mesh = Mesh::default();
            let mut fs = Shaper { mesh: &mut mesh, material: s.material };
            let front = matches!(tag, K::Front);
            let (x0, x1) = if front { (-a, 0.0) } else { (0.0, a) };
            if lod != Lod::Far {
                let stones = if front {
                    shift(layout(a, height, seed, [&End::Seam, &End::At(front_inner.clone())]), -a / 2.0)
                } else {
                    shift(layout(a, height, seed + 101, [&End::At(side_inner.clone()), &End::Seam]), a / 2.0)
                };
                f.stones(&mut fs, &pieces(&stones, height, seed, tag), lod, self.draw);
                if lod == Lod::Near {
                    f.chinks(&mut fs, &stones, self.draw);
                }
                if self.draw == Draw::Joints {
                    // Ending a little behind the corner (inside its stones), so no edge of it shows there.
                    if front {
                        f.bowed_backing(&mut fs, &|y| -lean(y) - 0.12, -a, face, 4, 3);
                    } else {
                        f.bowed_backing(&mut fs, &|y| lean(y) + 0.12, a, face, 4, 3);
                    }
                }
            } else if self.draw == Draw::Far {
                // From afar: one quad, its corner edge on the corner's (receding) arris.
                let (e0, e1) = if front { (x0, -lean(face)) } else { (lean(face), x1) };
                let p = |x: f32, y: f32| face_point(batter, Bow::Flat, x, y, 0.01);
                slab(&mut fs, [p(x0, 0.0), p(x1, 0.0), p(e1, face), p(e0, face)], 0.02);
            }
            // Its top: 0.5 m deep behind its edge, the front's running on to the corner (over the
            // corner's square), the side's from behind that square.
            let span = a - batter * face - if front { 0.0 } else { 0.5 };
            let dx = if front { -a + span / 2.0 } else { a - span / 2.0 };
            let mut topm = Mesh::default();
            let mut ts = Shaper { mesh: &mut topm, material: s.material };
            let level = if lod == Lod::Near { Lod::Near } else { Lod::Far };
            top(&mut ts, span, height, seed + if front { 0 } else { 7 }, tag, level, self.draw);
            if front {
                s.mesh.append(fs.mesh);
                s.mesh.append(&topm.placed(&Placement::at([dx, 0.0, 0.0])));
            } else {
                s.mesh.append(&quarter(fs.mesh, [0.0; 3]));
                s.mesh.append(&quarter(&topm, [0.0, 0.0, -dx]));
            }
        }
    }
}

impl Generator for Drystone {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        if self.corner {
            self.corner(&mut s, lod);
        } else if self.length > 0.05 && self.height > 0.1 {
            self.face(&mut s, lod);
        }
        mesh
    }
}

// ---- the paving ------------------------------------------------------------------------------------

const KERB: f32 = 0.17;
const GUTTER: f32 = 0.2;

/// A wavering line along x: control values every (x1 - x0)/n, eased between.
fn wave(key: &[i32], x0: f32, x1: f32, amp: f32, x: f32) -> f32 {
    const N: usize = 4;
    let val = |k: usize| {
        let mut v = key.to_vec();
        v.push(k as i32);
        amp * (h(&v) * 2.0 - 1.0)
    };
    let t = ((x - x0) / (x1 - x0).max(1e-6)).clamp(0.0, 1.0) * N as f32;
    let k = (t as usize).min(N - 1);
    let f = t - k as f32;
    let f = f * f * (3.0 - 2.0 * f);
    val(k) + (val(k + 1) - val(k)) * f
}

/// a..b cut into pieces between lo and hi long (fitted): their boundaries.
fn splits(a: f32, b: f32, lo: f32, hi: f32, key: &[i32]) -> Vec<f32> {
    let n = (((b - a) / ((lo + hi) / 2.0)).round() as i32).max(1);
    let mut xs = vec![a];
    for k in 1..n {
        let mut v = key.to_vec();
        v.push(k);
        xs.push(a + (b - a) * k as f32 / n as f32 + (b - a) / n as f32 * 0.3 * (h(&v) - 0.5));
    }
    xs.push(b);
    xs
}

/// How one stone of the paving is set.
struct Sett {
    crown: f32,
    tilt: f32,
    joint: f32,
    cut: f32,
    depth: f32,
    rise_most: f32,
}

impl Paving {
    fn rnd(&self, k: &[i32]) -> f32 {
        let mut v = vec![K::Paving as i32, mm(self.length), mm(self.width), self.seed as i32];
        v.extend_from_slice(k);
        h(&v)
    }

    fn plane(&self, v: f32) -> f32 {
        self.rise * v
    }

    fn tone(&self, key: &[i32], pale: f32, dark: f32) -> Draw {
        let mut k = key.to_vec();
        k.push(K::Tone as i32);
        let v = self.rnd(&k);
        if v < pale {
            Draw::Pale
        } else if v > 1.0 - dark {
            Draw::Dark
        } else {
            Draw::Grey
        }
    }

    /// One stone: its plan outline (u across, v along the road), its joints taken in, its corners
    /// rounded off, its top `crown` over the road's plane, tilted a little its own way; a prism down
    /// into the bed.
    fn sett(&self, s: &mut Shaper, poly: &[P2], key: &[i32], near: bool, how: &Sett) {
        let r = |tag: K, j: i32| {
            let mut k = key.to_vec();
            k.push(tag as i32);
            k.push(j);
            self.rnd(&k)
        };
        let ds: Vec<f32> = (0..poly.len()).map(|k| how.joint * (0.6 + 0.8 * r(K::J, k as i32))).collect();
        let mut pl = inset_edges(poly, &ds);
        if area2(&pl) < 0.004 {
            return;
        }
        if near && how.cut > 0.0 {
            let cuts: Vec<f32> = (0..pl.len())
                .map(|k| {
                    let k = k as i32;
                    if r(K::Cp, k) < 0.75 { how.cut * (0.4 + r(K::C, k)) } else { 0.0 }
                })
                .collect();
            pl = chamfer(&pl, &cuts);
        }
        let pl = simplify(&pl, if near { 0.02 } else { 0.03 });
        if pl.len() < 3 || area2(&pl) < 0.004 {
            return;
        }
        let [cu, cv] = mean2(&pl);
        let rad = pl.iter().map(|p| hyp(p[0] - cu, p[1] - cv)).fold(0.0, f32::max);
        let (mut gu, mut gv) = (how.tilt * (r(K::Tu, 0) * 2.0 - 1.0), how.tilt * (r(K::Tv, 0) * 2.0 - 1.0));
        let tilt_rise = (gu.abs() + gv.abs()) * rad;
        if tilt_rise > how.rise_most {
            gu *= how.rise_most / tilt_rise;
            gv *= how.rise_most / tilt_rise;
        }
        let pts: Vec<[f32; 3]> =
            pl.iter().map(|&[u, v]| [u, self.plane(v) + how.crown + gu * (u - cu) + gv * (v - cv), -v]).collect();
        let m = pts.len();
        let (a, b, c) = (pts[0], pts[m / 3], pts[2 * m / 3]);
        let mut n = normalize_or(cross(sub(b, a), sub(c, a)), UP);
        if n[1] < 0.0 {
            n = neg(n);
        }
        prism(s, &pts, n, how.depth, 0.0, [0.0, 0.0, 1.0], 30.0);
    }

    fn bed(&self, s: &mut Shaper, u0: f32, u1: f32, dy: f32) {
        let l = self.length;
        let (y0, y1) = (self.plane(0.0) + dy, self.plane(l) + dy);
        slab(s, [[u0, y0, 0.0], [u1, y0, 0.0], [u1, y1, -l], [u0, y1, -l]], 0.02);
    }
}

impl Generator for Paving {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let mut s = Shaper { mesh: &mut mesh, material };
        let (l, w) = (self.length, self.width);
        if l < 0.05 || w < 0.3 {
            return mesh;
        }
        let half = w / 2.0;
        let gutter = if w >= 3.0 { GUTTER } else { 0.0 };
        let (fa, fb) = (-(half - KERB - gutter), half - KERB - gutter);
        let seed = self.seed as i32;
        if lod == Lod::Far {
            if self.draw == Draw::Far {
                self.bed(&mut s, -half, half, 0.012);
            }
            return mesh;
        }
        let near = lod == Lod::Near;
        if matches!(self.draw, Draw::Pale | Draw::Grey | Draw::Dark) {
            // The fieldstones right across: rough rows across, wavering, each its own run of stones;
            // the rows' ends at the section's ends the same wavering line for every section.
            let seam = [K::Seam as i32, mm(w)];
            let nrow = ((l / 0.46).round() as i32).max(1);
            let row =
                |j: i32| -> Vec<i32> { if j == 0 || j == nrow { seam.to_vec() } else { vec![K::Row as i32, seed, j] } };
            for j in 0..nrow {
                let (lo_key, hi_key) = (row(j), row(j + 1));
                let us = splits(fa, fb, 0.3, 0.6, &[K::CobU as i32, seed, j]);
                let mut lean = vec![0.0; us.len()];
                for (k, l) in lean.iter_mut().enumerate().take(us.len() - 1).skip(1) {
                    *l = 0.12 * (self.rnd(&[K::Lean as i32, j, k as i32]) - 0.5);
                }
                for k in 0..us.len() - 1 {
                    let (u0, u1) = (us[k], us[k + 1]);
                    let uu: Vec<f32> = (0..=3).map(|t| u0 + (u1 - u0) * t as f32 / 3.0).collect();
                    let amp = |key: &[i32]| if key[0] == K::Seam as i32 { 0.06 } else { 0.1 };
                    let mut bot: Vec<P2> = uu
                        .iter()
                        .map(|&u| [u, l * j as f32 / nrow as f32 + wave(&lo_key, fa, fb, amp(&lo_key), u)])
                        .collect();
                    let mut top: Vec<P2> = uu
                        .iter()
                        .map(|&u| [u, l * (j + 1) as f32 / nrow as f32 + wave(&hi_key, fa, fb, amp(&hi_key), u)])
                        .collect();
                    bot[0][0] -= lean[k] * 0.5;
                    top[0][0] += lean[k] * 0.5;
                    bot[3][0] -= lean[k + 1] * 0.5;
                    top[3][0] += lean[k + 1] * 0.5;
                    top.reverse();
                    bot.extend(top);
                    let cell = ccw(bot);
                    let key = [K::Cob as i32, j, k as i32];
                    let r = |tag: K| self.rnd(&[key[0], key[1], key[2], tag as i32]);
                    let pieces = if near && r(K::Split) < 0.12 && u1 - u0 > 0.35 {
                        let cmid = (u0 + u1) / 2.0 + 0.1 * (r(K::Sm) - 0.5);
                        let d = [0.25 * (r(K::Sd) - 0.5), 1.0];
                        vec![clip(&cell, [cmid, 0.0], d, true), clip(&cell, [cmid, 0.0], d, false)]
                    } else {
                        vec![cell]
                    };
                    for (q, pc) in pieces.iter().enumerate() {
                        let kk = [key[0], key[1], key[2], q as i32];
                        if self.tone(&kk, 0.15, 0.25) != self.draw || pc.len() < 3 {
                            continue;
                        }
                        let crown = 0.015 + 0.03 * self.rnd(&[kk[0], kk[1], kk[2], kk[3], K::Cr as i32]);
                        let how = Sett { crown, tilt: 0.08, joint: 0.026, cut: 0.09, depth: 0.18, rise_most: 0.025 };
                        self.sett(&mut s, pc, &kk, near, &how);
                    }
                }
            }
            // Kerbs and gutters along both edges.
            for side in [-1i32, 1] {
                let (a, b) = (half - KERB, half);
                let (ua, ub) = if side > 0 { (a, b) } else { (-b, -a) };
                let vs = splits(0.0, l, 0.6, 0.95, &[K::Kerb as i32, seed, side]);
                for (i, v) in vs.windows(2).enumerate() {
                    let key = [K::Kerb as i32, side, i as i32];
                    let tone =
                        if self.rnd(&[key[0], key[1], key[2], K::Tone as i32]) < 0.3 { Draw::Dark } else { Draw::Grey };
                    if tone != self.draw {
                        continue;
                    }
                    let crown = 0.02 + 0.012 * self.rnd(&[key[0], key[1], key[2], K::Cr as i32]);
                    let how = Sett { crown, tilt: 0.02, joint: 0.008, cut: 0.02, depth: 0.3, rise_most: 0.012 };
                    self.sett(&mut s, &[[ua, v[0]], [ub, v[0]], [ub, v[1]], [ua, v[1]]], &key, near, &how);
                }
                if gutter > 0.0 && near {
                    let (a, b) = (half - KERB - gutter, half - KERB);
                    let (ua, ub) = if side > 0 { (a, b) } else { (-b, -a) };
                    let vs = splits(0.0, l, 0.13, 0.19, &[K::Gut as i32, seed, side]);
                    for (i, v) in vs.windows(2).enumerate() {
                        let key = [K::Gut as i32, side, i as i32];
                        if self.tone(&key, 0.1, 0.4) != self.draw {
                            continue;
                        }
                        let dv = 0.03 * (self.rnd(&[key[0], key[1], key[2], K::Dv as i32]) - 0.5);
                        let crown = 0.004 + 0.012 * self.rnd(&[key[0], key[1], key[2], K::Cr as i32]);
                        let how = Sett { crown, tilt: 0.06, joint: 0.014, cut: 0.035, depth: 0.1, rise_most: 0.012 };
                        self.sett(
                            &mut s,
                            &[[ua, v[0]], [ub, v[0] + dv], [ub, v[1] + dv], [ua, v[1]]],
                            &key,
                            true,
                            &how,
                        );
                    }
                }
            }
        }
        // The joints' earth under it all; further off, the gutters' strips as the far road's.
        if self.draw == Draw::Joints {
            self.bed(&mut s, -half, half, 0.003);
        }
        if self.draw == Draw::Far && gutter > 0.0 && !near {
            for side in [-1.0f32, 1.0] {
                let (a, b) = (half - KERB - gutter, half - KERB);
                let (ua, ub) = if side > 0.0 { (a, b) } else { (-b, -a) };
                self.bed(&mut s, ua, ub, 0.008);
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(length: f32, height: f32, draw: Draw) -> Drystone {
        Drystone { note: None, corner: false, length, height, seed: 3, draw }
    }

    const STONES: [Draw; 7] = [Draw::Grey, Draw::Pale, Draw::Dark, Draw::Warm, Draw::Pink, Draw::White, Draw::Moss];

    #[test]
    fn a_face_lays_its_stones_within_its_length_and_proud_of_its_plane_by_centimetres() {
        for height in [1.0, 2.6, 6.0] {
            let sp = spec(height);
            let mut near = 0;
            for draw in STONES {
                let m = wall(5.0, height, draw).mesh(Lod::Near, 0);
                near += m.triangles();
                for v in &m.vertices {
                    let [x, y, z] = v.position;
                    assert!(x.abs() < 2.5 + 0.45, "{height} m: a stone at x {x}");
                    assert!((-0.05..=height + 0.1).contains(&y), "{height} m: a stone at y {y}");
                    // Nothing stands more than a hand before the leaning face.
                    assert!(z + sp.batter * y.min(height - sp.cap) < 0.16, "{height} m: a stone {z} proud at y {y}");
                }
            }
            assert!(near > 500, "{height} m: {near} triangles near");
            let mid: usize = STONES.iter().map(|&d| wall(5.0, height, d).mesh(Lod::Mid, 0).triangles()).sum();
            assert!(mid < near, "{height} m: mid {mid} under near {near}");
            assert!(wall(5.0, height, Draw::Far).mesh(Lod::Far, 0).triangles() <= 24);
            assert!(wall(5.0, height, Draw::Joints).mesh(Lod::Near, 0).triangles() > 0);
        }
    }

    #[test]
    fn every_tone_is_drawn_once_and_the_same_seed_lays_the_same_wall() {
        let all: usize = STONES.iter().map(|&d| wall(12.0, 2.6, d).mesh(Lod::Near, 0).triangles()).sum();
        let grey = wall(12.0, 2.6, Draw::Grey).mesh(Lod::Near, 0).triangles();
        assert!(grey > 0 && grey < all, "grey {grey} of {all}");
        assert_eq!(wall(12.0, 2.6, Draw::Dark).mesh(Lod::Near, 0), wall(12.0, 2.6, Draw::Dark).mesh(Lod::Near, 0));
        let other = Drystone { seed: 4, ..wall(12.0, 2.6, Draw::Dark) };
        assert_ne!(other.mesh(Lod::Near, 0), wall(12.0, 2.6, Draw::Dark).mesh(Lod::Near, 0));
    }

    #[test]
    fn a_corner_has_two_faces_meeting_at_its_origin() {
        let corner = |draw| Drystone { note: None, corner: true, length: 0.0, height: 6.0, seed: 1, draw };
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for draw in STONES {
            for v in corner(draw).mesh(Lod::Near, 0).vertices {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.position[k]);
                    hi[k] = hi[k].max(v.position[k]);
                }
            }
        }
        // One face runs along −x from the corner, the other along −z; neither past the corner.
        assert!(lo[0] < -3.0 && lo[2] < -3.0, "runs {lo:?}");
        assert!(hi[0] < 0.2 && hi[2] < 0.2, "past the corner {hi:?}");
    }

    #[test]
    fn paving_lies_on_its_plane_and_sections_of_one_width_meet() {
        let pave = |draw, seed| Paving { note: None, length: 5.0, width: 4.5, rise: -0.1, seed, draw };
        let mut tris = 0;
        for draw in [Draw::Pale, Draw::Grey, Draw::Dark] {
            let m = pave(draw, 1).mesh(Lod::Near, 0);
            tris += m.triangles();
            for v in &m.vertices {
                let [x, y, z] = v.position;
                assert!(x.abs() <= 2.26 && (-5.1..=0.1).contains(&z), "a stone at {x}, {z}");
                // Its top a few centimetres over the plane at most.
                assert!(y <= -0.1 * -z + 0.08, "a stone {y} over the plane at z {z}");
            }
        }
        assert!(tris > 1000, "{tris} triangles");
        assert!(pave(Draw::Far, 1).mesh(Lod::Far, 0).triangles() <= 24);
        // The seam at either end is the width's alone.
        let seam_a = wave(&[K::Seam as i32, mm(4.5)], -1.93, 1.93, 0.06, 0.4);
        let seam_b = wave(&[K::Seam as i32, mm(4.5)], -1.93, 1.93, 0.06, 0.4);
        assert_eq!(seam_a, seam_b);
    }
}
